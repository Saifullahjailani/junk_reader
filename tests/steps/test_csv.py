"""Steps of the CSV reader, read end to end through junk_reader.read().

A file "made of" a Python expression may add texts with +, repeat them with *, encode
or decode them (.encode("cp1251")), and repeat a row for each n with
rows("{n},b\\n", 0, 1499), counting both ends in.
"""

import ast
import bz2
import gzip
import io
import json
import lzma
import re
import tarfile
import time
import tracemalloc
import zipfile
from contextlib import suppress
from pathlib import Path
from typing import Any

try:
    import libarchive
except (ImportError, OSError, AttributeError, TypeError):  # no system libarchive
    libarchive = None
import pytest
from hypothesis import HealthCheck, settings
from hypothesis import given as holds
from hypothesis import strategies as st
from pytest_bdd import given, parsers, scenarios, then, when

from junk_reader import Refused, read, text
from junk_reader.readers.csv import parser

scenarios("csv")

IVAN, PETR, OLGA = "Иван", "Пётр Сергеевич", "Ольга"


def literal(written: str) -> Any:
    return _value(ast.parse(written, mode="eval").body)


def _value(node: ast.expr) -> Any:
    match node:
        case ast.BinOp(left=left, op=ast.Mult(), right=right):
            return _value(left) * _value(right)
        case ast.BinOp(left=left, op=ast.Add(), right=right):
            return _value(left) + _value(right)
        case ast.List(elts=elements):
            return [_value(each) for each in elements]
        case ast.Call(func=ast.Name(id="rows"), args=[template, first, last]):
            each = _value(template)
            numbers = range(_value(first), _value(last) + 1)
            return "".join(each.replace("{n}", str(n)) for n in numbers)
        case ast.Call(
            func=ast.Attribute(value=value, attr="encode" | "decode" as how), args=args
        ):
            return getattr(_value(value), how)(*map(_value, args))
        case _:
            return ast.literal_eval(node)


def put(reading: Any, path: Path, data: str | bytes) -> None:
    path.write_bytes(data.encode() if isinstance(data, str) else data)
    reading.path = path


# Files ---------------------------------------------------------------------------------


@given(parsers.parse('a file "{name}" made of {written}'))
def file_made_of(tmp_path: Path, reading: Any, name: str, written: str) -> None:
    put(reading, tmp_path / name, literal(written))


@given(parsers.parse("pieces of {size:d} bytes, {count:d} of them"))
def small_pieces(monkeypatch: pytest.MonkeyPatch, size: int, count: int) -> None:
    monkeypatch.setattr(text, "PIECE_BYTES", size)
    monkeypatch.setattr(text, "PIECES", count)


@given(parsers.parse("rows of quotes over lines of at most {count:d} characters"))
def short_quotes(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(parser, "MOST_CHARS", count)


@given(parsers.parse("lines of at most {count:d} characters"))
def short_lines(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(text, "MOST_LINE_CHARS", count)


def by_libarchive(files: dict[str, bytes], format_name: str) -> bytes:
    if libarchive is None:
        pytest.skip("the system libarchive is not installed")
    parts: list[bytes] = []

    def write(data: Any) -> int:
        parts.append(bytes(data))
        return len(data)

    with libarchive.custom_writer(write, format_name) as archive:
        for name, data in files.items():
            archive.add_file_from_memory(name, len(data), data)
    return b"".join(parts)


def in_zip(files: dict[str, bytes]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, data in files.items():
            archive.writestr(name, data)
    return buffer.getvalue()


def in_tar_xz(files: dict[str, bytes]) -> bytes:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:xz") as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


@given(parsers.parse('it is packed as "{how}"'))
def packed_as(reading: Any, how: str) -> None:
    """Packs the file in a compression or an archive."""
    path: Path = reading.path
    name, data = path.name, path.read_bytes()
    path.unlink()
    packings = {
        "none": lambda: (name, data),
        "gzip": lambda: (f"{name}.gz", gzip.compress(data)),
        "bz2": lambda: (f"{name}.bz2", bz2.compress(data)),
        "xz": lambda: (f"{name}.xz", lzma.compress(data)),
        "zip+gzip": lambda: ("a.zip", in_zip({f"{name}.gz": gzip.compress(data)})),
        "tar.xz": lambda: ("a.tar.xz", in_tar_xz({f"backup/{name}": data})),
        "7z": lambda: ("a.7z", by_libarchive({name: data}, "7zip")),
        "cpio": lambda: ("a.cpio", by_libarchive({name: data}, "cpio_newc")),
    }
    packed_name, packed = packings[how]()
    put(reading, path.parent / packed_name, packed)


@given(parsers.parse('a zip "{name}" of the files {files}'))
def zip_of(tmp_path: Path, reading: Any, name: str, files: str) -> None:
    held = {member: data.encode() for member, data in json.loads(files).items()}
    put(reading, tmp_path / name, in_zip(held))


@given(
    parsers.parse('a file "{name}" of people with names in cp1251 and notes in UTF-8')
)
def names_and_notes(tmp_path: Path, reading: Any, name: str) -> None:
    lines = [
        b"%d,%s,%s" % (n, each.encode("cp1251"), f"Заметка №{n}".encode())
        for n, each in enumerate([IVAN, PETR, OLGA] * 4, 1)
    ]
    put(reading, tmp_path / name, b"id,name,note\n" + b"\n".join(lines) + b"\n")


@given(
    parsers.parse('a cp1251 file "{name}" of users, every fifth about Ольга in UTF-8')
)
def users_about_olga(tmp_path: Path, reading: Any, name: str) -> None:
    lines = [
        b"%d;%s;%s"
        % (
            n,
            f"Пользователь номер {n}".encode("cp1251"),
            OLGA.encode() if n % 5 == 0 else b"-",
        )
        for n in range(1, 41)
    ]
    put(reading, tmp_path / name, b"id;name;about\r\n" + b"\r\n".join(lines))


OPEN_QUOTES = {5: '"open', 20: '"fine"', 30: '"two\nlines"', 41: '"open too'}


@given(
    parsers.parse('a file "{name}" of rows 2 to 59, four of whose names have quotes')
)
def rows_with_quotes(tmp_path: Path, reading: Any, name: str) -> None:
    rows = "".join(f"{n},{OPEN_QUOTES.get(n, 'x')},y\n" for n in range(2, 60))
    put(reading, tmp_path / name, f"id,name,note\n{rows}")


@given(parsers.parse("the reader's options {options}"))
def with_options(reading: Any, options: str) -> None:
    reading.options = json.loads(options)


@pytest.fixture(autouse=True)
def no_options(reading: Any) -> None:
    reading.options = {}


# Reading in two parts ------------------------------------------------------------------


def stream_of(reading: Any, **options: Any) -> tuple[Any, list[Any]]:
    """A stream and the issues given to on_issue, as they come."""
    told: list[Any] = []
    stream = read(reading.path, on_issue=told.append, **reading.options, **options)
    return stream, told


@when(parsers.parse("{count:d} rows are read and its place is kept"))
def place_is_kept(reading: Any, count: int) -> None:
    stream, reading.told = stream_of(reading)
    with stream:
        rows = iter(stream)
        reading.first = [next(rows) for _ in range(count)]
        reading.first_issues = list(stream.issues)
        place = stream.place()
    reading.place = json.loads(json.dumps(place))  # as a caller keeps it


@when("it is read on from there")
def read_on(reading: Any) -> None:
    try:
        stream, told = stream_of(reading, resume_from=reading.place)
        with stream:
            reading.place_at_first = stream.place()
            reading.rest = list(stream)
            reading.place_at_end = stream.place()
            reading.stream = stream
        reading.told += told
    except Refused as error:
        reading.error = error


@then("the rows read in two parts are those read at once, and so are the tables")
def two_parts_are_one(reading: Any) -> None:
    assert reading.error is None, reading.error
    stream, told = stream_of(reading)
    with stream:
        whole = list(stream)
    assert [*reading.first, *reading.rest] == whole
    assert reading.stream.tables == stream.tables
    assert [*reading.first_issues, *reading.stream.issues] == stream.issues
    assert reading.told == told


@then(parsers.parse("the rows read on from there are on lines {lines}"))
def rows_read_on(reading: Any, lines: str) -> None:
    assert reading.error is None, reading.error
    assert [row.line for row in reading.rest] == json.loads(lines)


@then(
    parsers.parse(
        "the rows read on from there are on lines {lines} + rows from {a:d} to {b:d}"
    )
)
def rows_read_on_and_more(reading: Any, lines: str, a: int, b: int) -> None:
    assert reading.error is None, reading.error
    wanted = json.loads(lines) + list(range(a, b + 1))
    assert [row.line for row in reading.rest] == wanted


@then(parsers.parse("the place is at line {line:d}"))
def place_at(reading: Any, line: int) -> None:
    assert reading.place["reader"]["line"] == line


@then(
    "before its first row, the stream read on from there is at the place it went on from"
)
def place_at_first(reading: Any) -> None:
    assert reading.place_at_first["reader"] == reading.place["reader"]
    assert reading.place_at_first["records"] == 0


@then(parsers.parse("at its end, the stream read on from there is at line {line:d}"))
def place_at_end(reading: Any, line: int) -> None:
    assert reading.place_at_end["reader"]["line"] == line


@then(parsers.parse("the place is to read all again, passing over {count:d} rows"))
def place_again(reading: Any, count: int) -> None:
    assert (reading.place["reader"], reading.place["records"]) == ({}, count)


# What came out -------------------------------------------------------------------------


def no_error(reading: Any) -> None:
    if reading.error is not None:
        raise AssertionError(f"refused: {reading.error}")


def summary(reading: Any, table: str) -> Any:
    no_error(reading)
    return next(each for each in reading.stream.tables if each.name == table)


@then(parsers.parse('the columns of "{table}" are {names}'))
def columns_are(reading: Any, table: str, names: str) -> None:
    columns = [column.name for column in summary(reading, table).columns]
    assert columns == json.loads(names)


@then(parsers.parse('the headers of "{table}" are {headers}'))
def headers_are(reading: Any, table: str, headers: str) -> None:
    no_error(reading)
    assert reading.stream.headers[table] == json.loads(headers)


@then(parsers.parse('"{table}" read {came:d} rows and kept {kept:d}'))
def rows_read_and_kept(reading: Any, table: str, came: int, kept: int) -> None:
    each = summary(reading, table)
    assert (each.rows_read, each.rows_kept) == (came, kept)


@then(parsers.parse('the extras of "{table}" are {extras}'))
def extras_are(reading: Any, table: str, extras: str) -> None:
    no_error(reading)
    got = [None if each is None else list(each) for each in reading.extras[table]]
    assert got == json.loads(extras)


@then(parsers.parse('the values of "{column}" in "{table}" are made of {written}'))
def values_made_of(reading: Any, column: str, table: str, written: str) -> None:
    no_error(reading)
    assert [row.get(column) for row in reading.rows[table]] == literal(written)


@then(parsers.parse('the issues of "{table}" are {issues}'))
def issues_are(reading: Any, table: str, issues: str) -> None:
    no_error(reading)
    got = [
        [each.line, each.kind, each.fix]
        for each in reading.stream.issues
        if each.table == table
    ]
    assert got == json.loads(issues)


@then(parsers.parse('the issues of "{table}" dropped {dropped}'))
def issues_dropped(reading: Any, table: str, dropped: str) -> None:
    no_error(reading)
    got = [each.dropped for each in reading.stream.issues if each.table == table]
    assert got == json.loads(dropped)


@then(parsers.parse('the "{kind}" issue on line {line:d} had {before} and has {after}'))
def issue_before_after(
    reading: Any, kind: str, line: int, before: str, after: str
) -> None:
    no_error(reading)
    issue = next(
        each for each in reading.stream.issues if (each.kind, each.line) == (kind, line)
    )
    wanted = json.loads(after)
    assert issue.before == json.loads(before)
    assert issue.after == (None if wanted is None else tuple(wanted))


@then(parsers.parse("{count:d} issues are kept"))
def issues_kept(reading: Any, count: int) -> None:
    no_error(reading)
    assert len(reading.stream.issues) == count


@then("reading it again with the options found gives the same rows")
def same_with_found(reading: Any) -> None:
    no_error(reading)
    found = reading.stream.found
    shown = ("delimiter", "quotechar", "escapechar", "has_header")
    with read(reading.path, **{key: found[key] for key in shown}) as again:
        rows = [{"_line": row.line, **row.values} for row in again]
    assert rows == [row for each in reading.rows.values() for row in each]


def read_counting(reading: Any) -> None:
    """As "it is read", keeping the tables but no rows, which would take memory."""
    with read(reading.path, **reading.options) as stream:
        reading.lines = [row.line for row in stream]
    reading.stream = stream


@when(parsers.parse("it is read in less than {seconds:d} seconds"))
def read_quickly(reading: Any, seconds: int) -> None:
    start = time.perf_counter()
    read_counting(reading)
    assert time.perf_counter() - start < seconds


@when(parsers.parse("it is read in less than {megabytes:d} MB"))
def read_in_memory(reading: Any, megabytes: int) -> None:
    tracemalloc.start()
    try:
        read_counting(reading)
        peak = tracemalloc.get_traced_memory()[1]
    finally:
        tracemalloc.stop()
    assert peak < megabytes << 20, f"{peak >> 20} MB"


@then(parsers.parse("its rows are on lines {lines}"))
def rows_on_lines(reading: Any, lines: str) -> None:
    assert reading.lines == literal(lines)


@then(parsers.parse('the value {index:d} of "{column}" in "{table}" is {value}'))
def value_at(reading: Any, index: int, column: str, table: str, value: str) -> None:
    no_error(reading)
    assert reading.rows[table][index].get(column) == json.loads(value)


@then(parsers.parse('the rows of "{table}" end with {rows}'))
def rows_end_with(reading: Any, table: str, rows: str) -> None:
    no_error(reading)
    wanted = json.loads(rows)
    got = [
        {key: value for key, value in row.items() if value is not None}
        for row in reading.rows[table][-len(wanted) :]
    ]
    assert got == wanted


@then(parsers.parse('each row of "{table}" is kept, the quotes that close taken off'))
def quotes_taken_off(reading: Any, table: str) -> None:
    no_error(reading)
    rows = reading.rows[table]
    wanted = OPEN_QUOTES | {20: "fine", 30: "two\nlines"}
    assert [row["id"] for row in rows] == [str(n) for n in range(2, 60)]
    assert [row["name"] for row in rows] == [wanted.get(n, "x") for n in range(2, 60)]
    assert [row["_line"] for row in rows] == [n + (n > 30) for n in range(2, 60)]


# Properties of any file ----------------------------------------------------------------

PIECES = ["a", "b1", "x@y.co", "2026-01-01", " ", '"', '""', "'", "\\", "é", "\x00"]
PIECES += ['"\n', '",', ',"', "\\\n"]
SEPARATORS = [",", ";", "\t", "|", ":"]
ENDS = ["\n", "\r\n", "\r"]
csv_like = st.lists(st.sampled_from(PIECES + SEPARATORS + ENDS), max_size=60).map(
    "".join
)
one_character = st.characters(exclude_characters="\r\n\x00")
options = st.fixed_dictionaries(
    {},
    optional={
        "has_header": st.sampled_from([True, False, None]),
        "pad_by": st.sampled_from(["shape", "position"]),
        "delimiter": st.sampled_from([*SEPARATORS, '"']) | one_character,
        "quotechar": st.sampled_from(['"', "'", "none", ","]) | one_character,
        "escapechar": st.sampled_from(["\\", "/", '"']) | one_character,
    },
)
PROPERTY = settings(
    max_examples=300, deadline=None, suppress_health_check=[HealthCheck.too_slow]
)


@pytest.fixture(scope="module")
def scratch(tmp_path_factory: pytest.TempPathFactory) -> Path:
    return tmp_path_factory.mktemp("csv") / "t.csv"


def read_all_of(path: Path, **chosen: Any) -> tuple[list[Any], Any]:
    with read(path, reader="csv", **chosen) as stream:
        rows = list(stream)
        stream.tables  # noqa: B018 - finishing may refuse
    return rows, stream


@PROPERTY
@holds(
    data=st.one_of(st.binary(max_size=300), csv_like.map(str.encode)), chosen=options
)
def test_any_bytes_give_rows_or_are_refused(
    scratch: Path, data: bytes, chosen: dict[str, Any]
) -> None:
    scratch.write_bytes(data)
    with suppress(Refused):
        read_all_of(scratch, **chosen)


def _bare(text: str, gone: str) -> str:
    return "".join(char for char in text if char not in gone and not char.isspace())


@PROPERTY
@holds(text=csv_like, chosen=options)
def test_every_cell_is_kept(scratch: Path, text: str, chosen: dict[str, Any]) -> None:
    text = text.replace("é", "e").replace("\x00", "")
    scratch.write_bytes(text.encode())
    try:
        rows, stream = read_all_of(scratch, **chosen)
    except Refused:
        return
    found = stream.found
    gone = (found["quotechar"] if found["quotechar"] != "none" else "") + (
        found["escapechar"] or ""
    )
    kept = [
        *(each["original"] or "" for each in stream.headers["t"]),
        *(value or "" for row in rows for value in row.values.values()),
        *(value for row in rows for value in row.extra or ()),
    ]
    joined = "\x01".join(_bare(value, gone) for value in kept)
    delimiter = found["delimiter"]
    for line in re.split("\r\n|\r|\n", text):
        for cell in line.split(delimiter) if delimiter else [line]:
            assert _bare(cell, gone) in joined, (cell, kept)


TRICKY = (
    "\nlogin;mail;Mail\n\n"
    + "".join(f"user{n};u{n}@example.org;+1 202 555 01{n}\n" for n in range(10, 16))
    + 'ann@example.com\n\n  \nbob;"two\nlines";x;y\nlogin;mail;Mail\n'
    + 'carl;"never closed;z\n4;b;c\r5;"a";"b"\r\n6;x";"y;"z\n7;\\;q\n'
    + "".join(f'{n};a";b;"c\n' for n in range(8, 14))
    + '9;"x;q\n2;a";b;"c\nd";e\n'
    + "dan\xe9;d\n"
)


@settings(max_examples=40, deadline=None)
@holds(
    head=st.integers(0, len(TRICKY)),
    extra=csv_like,
    chosen=options.filter(lambda each: "delimiter" not in each),
)
def test_going_on_after_any_row_gives_the_rows_of_one_reading(
    scratch: Path, head: int, extra: str, chosen: dict[str, Any]
) -> None:
    scratch.write_bytes((TRICKY[:head] + extra + TRICKY[head:]).encode())
    try:
        whole, stream = read_all_of(scratch, **chosen)
    except Refused:
        return
    for count in range(len(whole) + 1):
        with read(scratch, reader="csv", **chosen) as first:
            rows = iter(first)
            taken = [next(rows) for _ in range(count)]
            place = json.loads(json.dumps(first.place()))
        rest, again = read_all_of(scratch, resume_from=place, **chosen)
        assert [*taken, *rest] == whole, count
        assert again.tables == stream.tables, count
