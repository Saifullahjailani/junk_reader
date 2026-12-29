"""Steps of the JSON reader: files too large or too many to write out, parts of a few
characters, and what the issues and columns say."""

import ast
import bz2
import contextlib
import gzip
import io
import json
import lzma
import tarfile
import time
import tracemalloc
import zipfile
from collections.abc import Callable
from itertools import islice
from pathlib import Path
from typing import Any
from unittest.mock import patch

import hypothesis

try:
    import libarchive
except (ImportError, OSError, AttributeError, TypeError):  # no system libarchive
    libarchive = None
import pytest
from hypothesis import strategies as st
from pytest_bdd import given, parsers, scenarios, then, when

from junk_reader import Refused, read, tables, text
from junk_reader.readers.json import parser
from junk_reader.readers.json import reader as json_reader

scenarios("json")

IVAN, PETR, OLGA = "Иван", "Пётр Сергеевич", "Ольга"
MILLION = "y" * (1 << 20)
POSTS = [{"t": "a"}, {"t": "b"}]
NDJSON = b'{"id": 1, "name": "alice"}\n{"id": 2, "name": "bob"}\n'


type Reading = Any  # tests/conftest.py's, which a step module doesn't import


def write(path: Path, content: str | bytes) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content.encode() if isinstance(content, str) else content)
    return path


def written(records: list[dict[str, Any]], indent: int | None = None) -> str:
    return "\n".join(json.dumps(record, indent=indent) for record in records)


# Records 1, 2 and 3, as files have them
SHAPES: dict[str, Callable[[], str]] = {
    "indented": lambda: written([{"id": n, "posts": POSTS} for n in (1, 2, 3)], 2),
    "a long string, indented": lambda: written(
        [{"id": 1, "posts": POSTS, "x": MILLION}, {"id": 2}, {"id": 3}], 1
    ),
    "a long string, on one line": lambda: written(
        [{"id": 1, "posts": POSTS, "x": MILLION}, {"id": 2}, {"id": 3}]
    ).replace("\n", ""),
    "long strings after blank lines": lambda: (
        "\n\n" + written([{"id": n, "posts": POSTS, "x": MILLION} for n in (1, 2, 3)])
    ),
    "lines ended by CR": lambda: "\r".join(
        json.dumps({"id": n, "posts": POSTS}) for n in (1, 2, 3)
    ),
    "two lists": lambda: '[{"id": 1},\n{"id": 2}]\n[\n{"id": 3}\n]\n',
    "one list": lambda: '[{"id": 1}, {"id": 2}, {"id": 3}]\n',
}

# The first line of a file whose other lines are records 2 to 51
FIRST_LINES = {
    "an object never closed": '{"id": 1, "posts": [{"t": "a"}, {"t": "b"}]',
    "a comment": "// export",
    "a bracket": "[",
}


def by_libarchive(files: dict[str, bytes], format_name: str) -> bytes:
    if libarchive is None:
        pytest.skip("the system libarchive is not installed")
    parts: list[bytes] = []

    def take(data: Any) -> int:
        parts.append(bytes(data))
        return len(data)

    with libarchive.custom_writer(take, format_name) as archive:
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
    with tarfile.open(fileobj=buffer, mode="w") as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return lzma.compress(buffer.getvalue())


# The file name, and its bytes, of users.ndjson packed so
PACKINGS: dict[str, Callable[[bytes], tuple[str, bytes]]] = {
    "bz2": lambda data: ("users.ndjson.bz2", bz2.compress(data)),
    "zip of gzip": lambda data: (
        "a.zip",
        in_zip({"users.ndjson.gz": gzip.compress(data)}),
    ),
    "tar.xz": lambda data: ("a.tar.xz", in_tar_xz({"backup/users.ndjson": data})),
    "7z": lambda data: ("a.7z", by_libarchive({"users.ndjson": data}, "7zip")),
    "cpio": lambda data: ("a.cpio", by_libarchive({"users.ndjson": data}, "cpio_newc")),
}


@pytest.fixture
def made() -> dict[str, Any]:
    """What a Given built, for a Then to compare with."""
    return {}


def issues_of(reading: Reading, table: str) -> list[Any]:
    assert reading.error is None, f"refused: {reading.error}"
    return [each for each in reading.stream.issues if each.table == table]


def read_into(reading: Reading) -> None:
    """As tests/conftest.py's "it is read"."""
    try:
        with read(reading.path) as stream:
            for row in stream:
                values = {"_line": row.line, **row.values}
                reading.rows.setdefault(row.table, []).append(values)
                reading.extras.setdefault(row.table, []).append(row.extra)
            reading.stream = stream
            stream.tables  # noqa: B018 - finishing may refuse an empty file
    except Refused as error:
        reading.error = error


def summary_of(reading: Reading, table: str) -> Any:
    assert reading.error is None, f"refused: {reading.error}"
    return next(each for each in reading.stream.tables if each.name == table)


# Given --------------------------------------------------------------------------------


@given(parsers.parse("lines read in parts of {count:d} characters"))
def parts_of(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(json_reader, "BLOCK_BYTES", count)


@given(parsers.parse("a look at the first {count:d} characters"))
def look_of(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(parser, "LOOK_CHARS", count)


@given(
    parsers.parse(
        "records as long as a line of text may be, which is {count:d} characters here"
    )
)
def records_of_at_most(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    assert parser.MOST_RECORD_CHARS == text.MOST_LINE_CHARS
    monkeypatch.setattr(parser, "MOST_RECORD_CHARS", count)


@given(parsers.parse("rows of the rest of a document of at most {count:d} values"))
def rest_of_at_most(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(parser, "MOST_REST_VALUES", count)


@given(parsers.parse("tables of at most {count:d} columns"))
def most_columns(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(tables, "MAX_COLUMNS", count)


@given(parsers.parse('a file "{name}" in {encoding} holding {literal}'))
def file_in(
    tmp_path: Path, reading: Reading, name: str, encoding: str, literal: str
) -> None:
    text = ast.literal_eval(literal)
    reading.path = write(tmp_path / name, text.encode(encoding))


@given(
    parsers.parse(
        'a file "{name}" holding a number of {count:d} digits, then {literal}'
    )
)
def long_number_first(
    tmp_path: Path, reading: Reading, name: str, count: int, literal: str
) -> None:
    text = f'{{"n": {"1" * count}}}\n{ast.literal_eval(literal)}'
    reading.path = write(tmp_path / name, text)


@given(parsers.parse('a file "{name}" made of {expression}'))
def made_of(tmp_path: Path, reading: Reading, name: str, expression: str) -> None:
    """Text too long to write out, as a Python expression: '[' * 9 + ']' * 9."""
    text = eval(expression, {"__builtins__": {}}, {"range": range})
    reading.path = write(tmp_path / name, text)


@given(parsers.parse('a file "{name}" of records 1, 2 and 3 in {shape}'))
def records_in_shape(tmp_path: Path, reading: Reading, name: str, shape: str) -> None:
    reading.path = write(tmp_path / name, SHAPES[shape]())


@given(parsers.parse('a file "{name}" of records 2 to 51 after {first}'))
def records_after_first(
    tmp_path: Path, reading: Reading, name: str, first: str
) -> None:
    lines = [
        FIRST_LINES[first],
        *(json.dumps({"id": n, "posts": []}) for n in range(2, 52)),
    ]
    reading.path = write(tmp_path / name, "\n".join(lines))


@given(parsers.parse('a file "{name}" of 500 users, quoted and nested'))
def many_users(
    tmp_path: Path, reading: Reading, made: dict[str, Any], name: str
) -> None:
    records = [{"id": n, "text": 'a "quoted", {é} [x]' * (n % 5)} for n in range(500)]
    made["users"] = records
    text = json.dumps({"n": 1, "users": records}, ensure_ascii=False)
    reading.path = write(tmp_path / name, text)


@given(
    parsers.parse('a file "{name}" with a value nested {depth:d} deep in {brackets}')
)
def nested_deep(
    tmp_path: Path,
    reading: Reading,
    made: dict[str, Any],
    *,
    name: str,
    depth: int,
    brackets: str,
) -> None:
    """`brackets`: what opens a level and what closes it, with a space between."""
    start, end = brackets.rsplit(" ", 1)
    deep = start * depth + "1" + end * depth
    made["deep"], made["end"] = deep, end
    text = f'{{"id":1}}\n{{"id":2,"v":{deep}}}\n{{"id":3}}'
    reading.path = write(tmp_path / name, text)


@given(parsers.parse('a file "{name}" of one object nested {depth:d} deep'))
def document_deep(tmp_path: Path, reading: Reading, name: str, depth: int) -> None:
    reading.path = write(tmp_path / name, '{"x":' * depth + "1" + "}" * depth)


@given(parsers.parse('a file "{name}" of {count:d} records, every other one broken'))
def every_other_broken(tmp_path: Path, reading: Reading, name: str, count: int) -> None:
    records = [
        f'{{"id": {n}, "name" "u"}}' if n % 2 else f'{{"id": {n}, "name": "u"}}'
        for n in range(count)
    ]
    reading.path = write(tmp_path / name, f"[{', '.join(records)}]")


class Watched:
    """The JSON decoder, telling where in its text each record it can't read is."""

    def __init__(self, decoder: json.JSONDecoder, failed_at: list[int]) -> None:
        self._decoder = decoder
        self._failed_at = failed_at

    def raw_decode(self, text: str, at: int = 0) -> tuple[Any, int]:
        try:
            return self._decoder.raw_decode(text, at)
        except json.JSONDecodeError:
            self._failed_at.append(at)
            raise


@given("the JSON decoder is watched")
def decoder_watched(monkeypatch: pytest.MonkeyPatch, made: dict[str, Any]) -> None:
    made["failed_at"] = []
    monkeypatch.setattr(parser, "_DECODER", Watched(parser._DECODER, made["failed_at"]))


@given(parsers.parse('a file "{name}" with a note of {size:d} MiB'))
def long_note(tmp_path: Path, reading: Reading, name: str, size: int) -> None:
    long = b"x" * (size << 20)
    reading.path = write(
        tmp_path / name, b'{"id": 1, "note": "' + long + b'"}\n{"id": 2}\n'
    )


@given(parsers.parse('a file "{name}" of {count:d} records after a broken one'))
def after_broken(tmp_path: Path, reading: Reading, name: str, count: int) -> None:
    rest = ", ".join(['{"id": 0}'] * count)
    reading.path = write(tmp_path / name, f'[{{"id": 1}}, oops\n{{"id": 2}}, {rest}]')


@given(parsers.parse('a file "{name}" of {count:d} records before a quote not escaped'))
def quote_not_escaped(tmp_path: Path, reading: Reading, name: str, count: int) -> None:
    good = "".join(f'{{"id": {n}, "about": "{IVAN}"}}, ' for n in range(count))
    bad = '{"id": -1, "about": "о доставке "Спасибо" за всё"}'  # noqa: RUF001
    text = f'[{good}{bad}, {{"id": -2, "about": "x"}}]'
    reading.path = write(tmp_path / name, text)


@given(parsers.parse('a file "{name}" with a name in cp1251 and tags in UTF-8'))
def name_in_cp1251(tmp_path: Path, reading: Reading, name: str) -> None:
    good = json.dumps({"id": 1, "name": PETR}, ensure_ascii=False).encode()
    odd = b'{"id": 2, "name": "%s", "tags": ["%s"]}' % (
        OLGA.encode("cp1251"),
        IVAN.encode(),
    )
    data = good + b"\n" + odd if name.endswith("ndjson") else b"[%s,%s]" % (good, odd)
    reading.path = write(tmp_path / name, data)


@given(parsers.parse('the users of an NDJSON file packed as "{packing}"'))
def packed(tmp_path: Path, reading: Reading, packing: str) -> None:
    name, data = PACKINGS[packing](NDJSON)
    reading.path = write(tmp_path / name, data)


@given(parsers.parse('a file "{name}" of {count:d} records, stored and broken'))
def broken_gzip(tmp_path: Path, reading: Reading, name: str, count: int) -> None:
    """Stored, not deflated: only the CRC at its end says that it is broken."""
    records = ", ".join(f'{{"id": {n}, "name": "name{n}"}}' for n in range(count))
    data = gzip.compress(f"[{records}]".encode(), compresslevel=0)
    changed = data.replace(b'}, {"id": 30000,', b'}x {"id": 30000,')
    assert changed != data
    reading.path = write(tmp_path / name, changed)


# When ---------------------------------------------------------------------------------


@when(parsers.parse("it is read again after {count:d} rows"))
def read_again(reading: Reading, count: int) -> None:
    """Read up to `count` rows, then the rest from the place it was left at."""
    with read(reading.path) as stream:
        for _, _row in zip(range(count), stream, strict=False):
            pass
        place = stream.place()
    with read(reading.path, resume_from=place) as stream:
        for row in stream:
            reading.rows.setdefault(row.table, []).append(
                {"_line": row.line, **row.values}
            )
        reading.stream = stream


@when(parsers.parse("it is read in less than {seconds:d} seconds"))
def read_in_seconds(reading: Reading, seconds: int) -> None:
    start = time.monotonic()
    read_into(reading)
    assert time.monotonic() - start < seconds


@when(parsers.parse("it is read in less than {megabytes:d} MB"))
def read_in_megabytes(reading: Reading, megabytes: int) -> None:
    """Its rows aren't kept: only its tables tell what was read."""
    tracemalloc.start()
    try:
        with read(reading.path) as stream:
            for _ in stream:
                pass
            reading.stream = stream
        peak = tracemalloc.get_traced_memory()[1]
    finally:
        tracemalloc.stop()
    assert peak < megabytes << 20, f"{peak >> 20} MB"


@when("it is read, however deep")
def read_however_deep(reading: Reading) -> None:
    """The traceback of a RecursionError is too deep for pytest to show."""
    is_too_deep = False
    try:
        with read(reading.path) as stream:
            for row in stream:
                reading.rows.setdefault(row.table, []).append(
                    {"_line": row.line, **row.values}
                )
            reading.stream = stream
    except RecursionError:
        is_too_deep = True
    if is_too_deep:
        pytest.fail("RecursionError", pytrace=False)


# Then ---------------------------------------------------------------------------------


@then(parsers.parse('the extras of "{table}" are {extras}'))
def extras_are(reading: Reading, table: str, extras: str) -> None:
    got = [each if each is None else list(each) for each in reading.extras[table]]
    assert got == json.loads(extras)


@then(parsers.parse('the issues of "{table}" are {issues}'))
def issues_are(reading: Reading, table: str, issues: str) -> None:
    got = [[each.kind, each.line, each.fix] for each in issues_of(reading, table)]
    assert got == json.loads(issues)


@then(parsers.parse('the lines and drops of the issues of "{table}" are {wanted}'))
def lines_and_drops(reading: Reading, table: str, wanted: str) -> None:
    got = [[each.line, each.dropped] for each in issues_of(reading, table)]
    assert got == json.loads(wanted)


@then(parsers.parse('issue {number:d} of "{table}" has before {before}'))
def before_is(reading: Reading, number: int, table: str, before: str) -> None:
    assert issues_of(reading, table)[number - 1].before == json.loads(before)


@then(parsers.parse('issue {number:d} of "{table}" has after {after}'))
def after_is(reading: Reading, number: int, table: str, after: str) -> None:
    got = issues_of(reading, table)[number - 1].after
    assert (got if got is None else list(got)) == json.loads(after)


@then(
    parsers.parse(
        'the only issue of "{table}" has "{kept}" in its before, not "{gone}"'
    )
)
def only_before(reading: Reading, table: str, kept: str, gone: str) -> None:
    [issue] = issues_of(reading, table)
    assert kept in issue.before
    assert gone not in issue.before


@then(parsers.parse('"{table}" has {count:d} issues'))
def issue_count(reading: Reading, table: str, count: int) -> None:
    assert len(issues_of(reading, table)) == count


@then(parsers.parse('"{table}" kept {count:d} rows'))
def rows_kept(reading: Reading, table: str, count: int) -> None:
    assert summary_of(reading, table).rows_kept == count


@then(parsers.parse('the column types of "{table}" are {types}'))
def column_types(reading: Reading, table: str, types: str) -> None:
    columns = summary_of(reading, table).columns
    assert {each.name: each.type.value for each in columns} == json.loads(types)


@then(parsers.parse('the kinds seen in "{column}" of "{table}" are {kinds}'))
def kinds_seen(reading: Reading, column: str, table: str, kinds: str) -> None:
    [found] = [
        each for each in summary_of(reading, table).columns if each.name == column
    ]
    assert list(found.remote_types) == json.loads(kinds)


@then(
    parsers.parse(
        'the first {count:d} of the column "{column}" of "{table}" are {values}'
    )
)
def column_starts(
    reading: Reading, count: int, column: str, table: str, values: str
) -> None:
    got = [row.get(column) for row in reading.rows[table]]
    assert got[:count] == json.loads(values)


@then(
    parsers.parse(
        'the column "{column}" of "{table}" is a number of {count:d} digits, then {rest}'
    )
)
def long_number_kept(
    reading: Reading, column: str, table: str, count: int, rest: str
) -> None:
    got = [row.get(column) for row in reading.rows[table]]
    assert got == ["1" * count, *json.loads(rest)]


@then(parsers.parse('the column "{column}" of "{table}" is the names Пётр and Ольга'))
def names_from_two_encodings(reading: Reading, column: str, table: str) -> None:
    assert [row.get(column) for row in reading.rows[table]] == [PETR, OLGA]


@then(parsers.parse('the tags of row 2 of "{table}" are Иван as JSON'))
def tags_in_utf8(reading: Reading, table: str) -> None:
    assert reading.rows[table][1]["tags"] == json.dumps([IVAN], ensure_ascii=False)


@then(
    parsers.parse(
        'the column "{column}" of "{table}" is the numbers {first:d} to {last:d}'
    )
)
def numbers(reading: Reading, column: str, table: str, first: int, last: int) -> None:
    got = [row.get(column) for row in reading.rows[table]]
    assert got == [str(n) for n in range(first, last + 1)]


@then(parsers.parse('the users of "{table}" are all there, as written'))
def users_as_written(reading: Reading, made: dict[str, Any], table: str) -> None:
    rows = reading.rows[table]
    assert [int(row["id"]) for row in rows] == list(range(500))
    for row, record in zip(rows, made["users"], strict=True):
        assert row.get("text") == (record["text"] or None)


@then(parsers.parse('row 2 of "{table}" has the start of the deep value as written'))
def deep_value(reading: Reading, made: dict[str, Any], table: str) -> None:
    deep, end = made["deep"], made["end"]
    [value] = [v for k, v in reading.rows[table][1].items() if k.startswith("v")]
    assert deep.endswith(
        value.replace(" ", "") + end * (deep.count(end) - value.count(end))
    )


@then(parsers.parse('row 1 of "{table}" has a value that begins with {start}'))
def value_begins(reading: Reading, table: str, start: str) -> None:
    values = reading.rows[table][0].values()
    assert any(str(value).startswith(json.loads(start)) for value in values)


@then(
    parsers.parse(
        "no broken record was read more than {count:d} characters into its text"
    )
)
def read_near(made: dict[str, Any], count: int) -> None:
    """A JSONDecodeError counts the lines of all the text before the record."""
    assert made["failed_at"]
    assert max(made["failed_at"]) <= count


@then("every table name can be stored")
def names_can_be_stored(reading: Reading) -> None:
    for each in reading.stream.tables:
        assert "\0" not in each.name
        each.name.encode()


# Any bytes ----------------------------------------------------------------------------

BASES = [
    NDJSON,
    b'[{"id": 1, "a": [1, {"b": 2.50}], "t": "\\u00e9\\n"}, {"id": 2, "id": 3}]',
    b'{"n": 1, "data": {"users": [{"id": 1}, {"id": 2}], "m": {"u1": {"a": 1}, '
    b'"u2": {"a": 2}}}, "tags": ["x", null, true]}',
    b'\xef\xbb\xbf{"a": NaN}\r\n{"a": -Infinity}\r\n[1, 2]\r\n"x"\r\n',
    json.dumps(
        [{"name": IVAN, "deep": [[[{"x": 1}]]]}] * 3, ensure_ascii=False
    ).encode(),
    b'{"n": 1e999999999999999999999, "m": -' + b"9" * 700 + b"}\n" + b"[" * 3000,
]
# What JSON is made of, and what is most often broken in it
PIECES = [
    *(b"{", b"}", b"[", b"]", b'"', b"\\", b",", b":", b"\n", b"\r", b" ", b"\t"),
    *(b"\x00", b"\xff", b"\xc3", b"\xef\xbb\xbf", b"\\ud800", b"NaN", b"-"),
    *(b"1e999999999999999999999", b"9" * 700, b'{"id": ', b"[" * 50, b"]" * 50),
]
OPTIONS = [
    {},
    {"format": "lines"},
    {"format": "document"},
    {"record_path": "data.users"},
    {"record_path": "data.m"},
]


@st.composite
def any_json(draw: st.DrawFn) -> bytes:
    """A JSON file with bytes changed, put in, taken out or cut off."""
    data = bytearray(draw(st.sampled_from(BASES)))
    for _ in range(draw(st.integers(0, 6))):
        at = draw(st.integers(0, len(data)))
        some = draw(st.sampled_from(PIECES) | st.binary(min_size=1, max_size=8))
        match draw(st.sampled_from(["change", "put", "take"])):
            case "change":
                data[at : at + len(some)] = some
            case "put":
                data[at:at] = some
            case "take":
                del data[at : at + len(some)]
    if draw(st.booleans()):
        del data[draw(st.integers(0, len(data))) :]
    return bytes(data)


def read_all(path: Path, **options: Any) -> tuple[list[Any], Any, Any]:
    with read(path, **options) as stream:
        rows = list(stream)
        return rows, stream.tables, stream.issues


@hypothesis.settings(max_examples=400, deadline=None, database=None)
@hypothesis.given(
    data=any_json() | st.binary(max_size=300),
    name=st.sampled_from(["a.json", "a.ndjson"]),
    options=st.sampled_from(OPTIONS),
    part=st.sampled_from([3, 64, 1 << 20]),
)
def test_any_bytes_give_rows_or_refused(
    tmp_path_factory: pytest.TempPathFactory,
    data: bytes,
    name: str,
    options: dict[str, Any],
    part: int,
) -> None:
    path = tmp_path_factory.mktemp("any") / name
    path.write_bytes(data)
    with patch.object(json_reader, "BLOCK_BYTES", part), contextlib.suppress(Refused):
        read_all(path, **options)


@hypothesis.settings(max_examples=200, deadline=None, database=None)
@hypothesis.given(data=any_json(), stop=st.integers(0, 12))
def test_going_on_from_a_place_gives_what_one_reading_does(
    tmp_path_factory: pytest.TempPathFactory, data: bytes, stop: int
) -> None:
    path = tmp_path_factory.mktemp("place") / "a.json"
    path.write_bytes(data)
    try:
        whole = read_all(path)
    except Refused:
        return
    if not whole[0]:
        return
    # Before the last row: a place taken after the end counts its last issues twice
    stop %= len(whole[0])
    with read(path) as stream:
        first = list(islice(stream, stop))
        place = json.loads(json.dumps(stream.place()))
        noted = stream.issues
    rows, tables, issues = read_all(path, resume_from=place)
    assert (first + rows, tables, noted + issues) == whole


def _decoded(decode: Callable[..., Any], decoder: Any, text: str) -> Any:
    try:
        return decode(decoder, text, 0)
    except ValueError:
        return ValueError


@hypothesis.settings(max_examples=400, deadline=None, database=None)
@hypothesis.given(data=any_json(), lenient=st.booleans())
def test_deep_values_are_decoded_as_the_c_decoder_does(
    data: bytes, lenient: bool
) -> None:
    decoder = parser._LENIENT if lenient else parser._DECODER
    text = data.decode(errors="replace").lstrip("\ufeff")
    whole = _decoded(lambda each, at, start: each.raw_decode(at, start), decoder, text)
    assert _decoded(parser._decode_deep, decoder, text) == whole
