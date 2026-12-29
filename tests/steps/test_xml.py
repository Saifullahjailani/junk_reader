"""Steps of the XML reader: files too large or odd to write out, and what came out of
them besides the rows."""

import ast
import bz2
import contextlib
import gzip
import io
import json
import lzma
import socket
import tarfile
import time
import zipfile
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

from junk_reader import Refused, read
from junk_reader.readers.base import data_suffixes, find_reader, load_readers
from junk_reader.readers.xml import parser as xml_parser
from junk_reader.readers.xml import reader as xml_reader

scenarios("xml")

IVAN, PETR, OLGA = "Иван", "Пётр Сергеевич", "Ольга"
USERS = b"<r><user><name>alice</name></user><user><name>bob</name></user></r>"
NINE = "<r>" + "".join(f"<u><id>{n}</id><n>x{n}</n></u>" for n in range(9)) + "</r>"


def put(reading: Any, path: Path, data: str | bytes) -> None:
    path.write_bytes(data.encode() if isinstance(data, str) else data)
    reading.path = path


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
    with zipfile.ZipFile(buffer, "w") as archive:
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


PACKED = {
    "users.xml.bz2": lambda: bz2.compress(USERS),
    "a.zip": lambda: in_zip({"users.xml.gz": gzip.compress(USERS)}),
    "a.tar.xz": lambda: in_tar_xz({"backup/users.xml": USERS}),
    "a.7z": lambda: by_libarchive({"users.xml": USERS}, "7zip"),
    "a.cpio": lambda: by_libarchive({"users.xml": USERS}, "cpio_newc"),
}


def issues_of(reading: Any, table: str) -> list[Any]:
    assert reading.error is None, f"refused: {reading.error}"
    return [each for each in reading.stream.issues if each.table == table]


def read_into(reading: Any) -> None:
    """As tests/conftest.py's "it is read"."""
    try:
        with read(reading.path) as stream:
            for row in stream:
                values = {"_line": row.line, **row.values}
                reading.rows.setdefault(row.table, []).append(values)
            reading.stream = stream
            stream.tables  # noqa: B018 - finishing may refuse an empty file
    except Refused as error:
        reading.error = error


# Files --------------------------------------------------------------------------------


@given(parsers.parse('a file "{name}" made of {expression}'))
def made_of(tmp_path: Path, reading: Any, name: str, expression: str) -> None:
    """Text too long to write out, as a Python expression: '<a>' * 9."""
    text = eval(expression, {"__builtins__": {}}, {"range": range})
    put(reading, tmp_path / name, text)


@given(
    parsers.parse(
        'a file "{name}" written in cp1252 that says it is in "{encoding}": {text}'
    )
)
def says_encoding(
    tmp_path: Path, reading: Any, name: str, encoding: str, text: str
) -> None:
    declaration = f'<?xml version="1.0" encoding="{encoding}"?>'
    data = (declaration + ast.literal_eval(text)).encode("cp1252")
    put(reading, tmp_path / name, data)


@given(parsers.parse('a file "{name}" that reads a file holding "{held}" by {way}'))
def reads_secret(tmp_path: Path, reading: Any, name: str, held: str, way: str) -> None:
    secret = tmp_path / "secret"
    secret.write_bytes(held.encode())
    dtd = tmp_path / "leak.dtd"
    dtd.write_bytes(f'<!ENTITY leak SYSTEM "{secret.as_uri()}">'.encode())
    doctype = {
        "an external DTD": f'<!DOCTYPE r SYSTEM "{dtd.as_uri()}">',
        "a parameter entity": f'<!DOCTYPE r [<!ENTITY % d SYSTEM "{dtd.as_uri()}"> %d;]>',
        "an XInclude": "",
    }[way]
    include = f'<xi:include href="{secret.as_uri()}" parse="text"/>'
    text = (
        f'{doctype}\n<r xmlns:xi="http://www.w3.org/2001/XInclude">'
        f'<u k="&leak;">&leak;{include}</u><u k="b">c</u></r>'
    )
    put(reading, tmp_path / name, text)


@given(
    parsers.parse('a file "{name}" whose DTD and entities are on a server'),
    target_fixture="server",
)
def on_a_server(tmp_path: Path, reading: Any, name: str) -> socket.socket:
    server = socket.create_server(("127.0.0.1", 0))
    server.setblocking(False)
    url = f"http://127.0.0.1:{server.getsockname()[1]}"
    text = (
        f'<!DOCTYPE r SYSTEM "{url}/r.dtd" [<!ENTITY % p SYSTEM "{url}/p"> %p;'
        f'<!ENTITY n SYSTEM "{url}/n">]>\n<r><u k="&n;">&n;</u><u k="b">c</u></r>'
    )
    put(reading, tmp_path / name, text)
    return server


@given(parsers.parse("lines come in parts of at most {count:d} characters"))
def parts_of(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(xml_reader, "BLOCK_BYTES", count)


@given(parsers.parse("rows of the rest of the file of at most {count:d} values"))
def rest_of_at_most(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(xml_parser, "MOST_REST_VALUES", count)


@given(parsers.parse("records that hold an element at most {count:d} times"))
def records_hold_at_most(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(xml_parser, "MOST_IN_RECORD", count)


@given(parsers.parse('the users packed as "{name}"'))
def users_packed(tmp_path: Path, reading: Any, name: str) -> None:
    put(reading, tmp_path / name, PACKED[name]())


@given(parsers.parse('a file "{name}" of {count:d} records, one a line'))
def records_one_a_line(tmp_path: Path, reading: Any, name: str, count: int) -> None:
    users = "".join(f"<u><n>{n}</n></u>\n" for n in range(count))
    put(reading, tmp_path / name, f"<r>\n{users}</r>")


@given(parsers.parse('a file "{name}" whose records begin 8 MB in'))
def records_begin_late(tmp_path: Path, reading: Any, name: str) -> None:
    users = "".join(f"<user><n>{'x' * 1_000}</n></user>" for _ in range(8_100))
    orders = "<order><id>1</id></order><order><id>2</id></order>"
    text = f"<db><users>{users}</users><orders>{orders}</orders></db>"
    put(reading, tmp_path / name, text)


@given(parsers.parse('a file "{name}" with a text of {size:d} MiB'))
def large_text(tmp_path: Path, reading: Any, name: str, size: int) -> None:
    photo = "A" * (size << 20)
    text = f"<r><u><id>1</id><p>{photo}</p></u><u><id>2</id></u></r>"
    put(reading, tmp_path / name, text)


@given(
    parsers.parse(
        'a file "{name}" whose entities grow in an attribute, of doctype {doctype}'
    )
)
def entities_grow(tmp_path: Path, reading: Any, name: str, doctype: str) -> None:
    grow = "".join(f'<!ENTITY e{n} "{f"&e{n - 1};" * 30}">' for n in range(1, 10))
    entities = f'<!ENTITY e0 "{"a" * 40}">{grow}'
    text = f'<!DOCTYPE {doctype} [{entities}]><r><u k="&e9;"/><u k="1"/></r>'
    put(reading, tmp_path / name, text)


@given(parsers.parse('a file "{name}" with elements {depth:d} deep in a record'))
def very_deep(tmp_path: Path, reading: Any, name: str, depth: int) -> None:
    deep = "<d>" * depth + "t" + "</d>" * depth
    put(reading, tmp_path / name, f"<r><u><id>1</id>{deep}</u></r>")


@given(
    parsers.parse(
        'a file "{name}" with an entity, and elements {depth:d} deep in a record'
    )
)
def deep_with_entity(tmp_path: Path, reading: Any, name: str, depth: int) -> None:
    deep = "<d>" * depth + "t" + "</d>" * depth
    text = f'<!DOCTYPE r [<!ENTITY a "b">]>\n<r><u><id>1</id>{deep}</u></r>'
    put(reading, tmp_path / name, text)


@given(
    parsers.parse('a file "{name}" with entities of its own and of the file "secret"')
)
def entities_and_secret(tmp_path: Path, reading: Any, name: str) -> None:
    secret = tmp_path / "secret"
    secret.write_bytes(b"secret")
    text = (
        f'<!DOCTYPE r [<!ENTITY a "aaaa"><!ENTITY f SYSTEM "{secret.as_uri()}">]>\n'
        "<r><u>&a;</u><u>&f;</u></r>"
    )
    put(reading, tmp_path / name, text)


@given(parsers.parse('a file "{name}" of {count:d} people'))
def people(tmp_path: Path, reading: Any, name: str, count: int) -> None:
    persons = "".join(
        f"<person><id>{n}</id><name>Zoë {n}</name></person>\n" for n in range(count)
    )
    put(reading, tmp_path / name, f"<people>\n{persons}</people>\n")


@given(parsers.parse('a file "{name}" of 9 records'))
def nine_records(tmp_path: Path, reading: Any, name: str) -> None:
    put(reading, tmp_path / name, NINE)


@given(parsers.parse('a file "{name}" written in "{encoding}": {text}'))
def file_in(tmp_path: Path, reading: Any, name: str, encoding: str, text: str) -> None:
    put(reading, tmp_path / name, ast.literal_eval(text).encode(encoding))


@given(
    parsers.parse('a file "{name}" of Ж and Ё, declared and written in "{encoding}"')
)
def declared_in(tmp_path: Path, reading: Any, name: str, encoding: str) -> None:
    text = f'<?xml version="1.0" encoding="{encoding}"?>\n<r><u>Ж</u><u>Ё</u></r>'
    put(reading, tmp_path / name, text.encode(encoding))


@given(parsers.parse('a UTF-8 file "{name}" of users, the second named in cp1251'))
def one_name_in_cp1251(tmp_path: Path, reading: Any, name: str) -> None:
    names = [PETR.encode(), OLGA.encode("cp1251"), IVAN.encode()]
    users = b"".join(b"<user><name>%s</name></user>" % each for each in names)
    text = b'<?xml version="1.0" encoding="UTF-8"?>\n<users>' + users + b"</users>"
    put(reading, tmp_path / name, text)


# Reading ------------------------------------------------------------------------------


@when(parsers.parse("it is read in less than {seconds:d} seconds"))
def read_in_seconds(reading: Any, seconds: int) -> None:
    start = time.monotonic()
    read_into(reading)
    assert time.monotonic() - start < seconds


@when(parsers.parse("it is read {count:d} rows at a time, going on from its place"))
def read_in_parts(reading: Any, count: int) -> None:
    """As a reading that is stopped and started again does."""
    place = None
    reading.parts = []
    while True:
        with read(reading.path, resume_from=place) as stream:
            taken = list(islice(stream, count))
            reading.parts.extend(taken)
            # As a caller keeps it
            place = json.loads(json.dumps(stream.place()))
        if len(taken) < count:
            break
    reading.stream = stream


# Results ------------------------------------------------------------------------------


@then(parsers.parse('the issues of "{table}" are {issues}'))
def issues_are(reading: Any, table: str, issues: str) -> None:
    got = [[each.line, each.kind.value, each.fix] for each in issues_of(reading, table)]
    assert got == json.loads(issues)


@then(parsers.parse('the issues of "{table}" in full are {issues}'))
def issues_in_full(reading: Any, table: str, issues: str) -> None:
    got = [
        [
            each.line,
            each.kind.value,
            each.fix,
            each.before,
            None if each.after is None else list(each.after),
        ]
        for each in issues_of(reading, table)
    ]
    assert got == json.loads(issues)


@then(parsers.parse('the issue lines of "{table}" are {lines}'))
def issue_lines(reading: Any, table: str, lines: str) -> None:
    assert [each.line for each in issues_of(reading, table)] == json.loads(lines)


@then(parsers.parse('an issue of "{table}" is {issue}'))
def an_issue(reading: Any, table: str, issue: str) -> None:
    got = [[each.line, each.kind.value, each.fix] for each in issues_of(reading, table)]
    assert json.loads(issue) in got


@then("the server was never called")
def never_called(server: socket.socket) -> None:
    with server, pytest.raises(BlockingIOError):
        server.accept()


@then(parsers.parse('nothing that is kept holds "{text}"'))
def kept_lacks(reading: Any, text: str) -> None:
    assert reading.error is None, f"refused: {reading.error}"
    for rows in reading.rows.values():
        for row in rows:
            assert all(text not in str(value) for value in row.values())


@then(parsers.parse('"{table}" kept {count:d} rows'))
def rows_kept(reading: Any, table: str, count: int) -> None:
    assert reading.error is None, f"refused: {reading.error}"
    (summary,) = [each for each in reading.stream.tables if each.name == table]
    assert summary.rows_kept == count


@then(
    parsers.parse(
        'the column "{column}" of "{table}" counts from 0 to {last:d}, the last on line {line:d}'
    )
)
def column_counts(reading: Any, column: str, table: str, last: int, line: int) -> None:
    rows = reading.rows[table]
    assert [int(row[column]) for row in rows] == list(range(last + 1))
    assert rows[-1]["_line"] == line


@then(
    parsers.parse(
        'the value "{column}" of the first row of "{table}" is {size:d} MiB of "{letter}"'
    )
)
def value_of_size(
    reading: Any, column: str, table: str, size: int, letter: str
) -> None:
    assert reading.rows[table][0][column] == letter * (size << 20)


@then(parsers.parse('a value of the rows of "{table}" holds "{text}"'))
def value_holds(reading: Any, table: str, text: str) -> None:
    rows = reading.rows[table]
    assert any(text in str(value) for row in rows for value in row.values())


@then(parsers.parse('the values of "{table}" are {values}'))
def values_are(reading: Any, table: str, values: str) -> None:
    rows = reading.rows[table]
    got = [[value for key, value in row.items() if key != "_line"] for row in rows]
    assert got == json.loads(values)


@then(parsers.parse("all that is kept holds {texts}"))
def kept_holds(reading: Any, texts: str) -> None:
    assert reading.error is None, f"refused: {reading.error}"
    found = " ".join(
        str(value)
        for rows in reading.rows.values()
        for row in rows
        for key, value in row.items()
        if key != "_line"
    )
    assert all(each in found for each in json.loads(texts))


@then("the rows, tables and issues are those read at once")
def parts_are_one(reading: Any) -> None:
    with read(reading.path) as stream:
        whole = list(stream)
    assert reading.parts == whole
    assert reading.stream.tables == stream.tables
    assert reading.stream.issues == stream.issues


@then(
    parsers.parse(
        "every preview of it from half its size shows whole records, of columns {columns}"
    )
)
def previews(reading: Any, columns: str) -> None:
    """A record that is cut is left out."""
    size = reading.path.stat().st_size
    for most in range(size // 2, size + 1):
        with read(reading.path, most_bytes=most) as stream:
            rows = [[*row.values.values()] for row in stream]
            (table,) = stream.tables
        assert [column.name for column in table.columns] == json.loads(columns)
        assert len(rows) > 1
        assert rows == [[str(n), f"x{n}"] for n in range(len(rows))]
    assert len(rows) == 9


@then(parsers.parse('the reader of "{name}" that begins with {head} is "{expected}"'))
def reader_by_head(name: str, head: str, expected: str) -> None:
    assert find_reader(name, json.loads(head).encode()) == expected


@then(parsers.parse('there is a reader "{name}" of "{suffix}" files'))
def reader_of(name: str, suffix: str) -> None:
    assert name in load_readers()
    assert suffix in data_suffixes()


# Any bytes ----------------------------------------------------------------------------

BASES = [
    USERS,
    NINE.encode(),
    b'<?xml version="1.0" encoding="windows-1251"?>\n<!DOCTYPE r [<!ENTITY a "x">]>\n'
    b'<r xmlns:p="urn:p"><p:u id="1" p:k="&a;"><n>&a; \xc6</n><!-- c --></p:u>\n'
    b"<p:u id='2'><n><![CDATA[a < b & c]]></n><?pi x?></p:u></r>\n",
    b"<db><users><user><n>1</n></user><user><n>2</n></user></users>\n"
    b"<orders><order><id>1</id></order><order><id>2</id></order></orders></db>",
    "<r><u>Tom & J&nbsp;x</u><u>a < b</u><u>Ж</u></r><r><u>3</u></r>".encode(),
    b'<r><i s="<![CDATA[&#xD800;">1</i><i s="&#xD800;<!--">2</i></r>',
]
# What XML is made of, and what is most often broken in it
PIECES = [
    *(b"<", b">", b"</", b"/>", b"&", b";", b"&nbsp;", b"&zz;", b"&#xD800;", b"&#0;"),
    *(b"<!--", b"-->", b"<![CDATA[", b"]]>", b'"', b"'", b"=", b"\n", b"\r"),
    *(b"\x00", b"\x01", b"\xff", b"\xc3", b"\xef\xbb\xbf", b"<?pi x?>", b"<u>"),
    *(b'<!DOCTYPE r [<!ENTITY a "&#38;#60;">]>', b'<!ENTITY b SYSTEM "/etc/passwd">'),
    *(
        b"<" + "é".encode() * 30,
        b"<d>" * 300,
        b'<?xml version="1.0" encoding="utf-16"?>',
    ),
]


@st.composite
def any_xml(draw: st.DrawFn) -> bytes:
    """An XML file with bytes changed, put in, taken out or cut off."""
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
    data=any_xml() | st.binary(max_size=300).map(lambda data: b"<" + data),
    options=st.sampled_from([{}, {"record_tag": "u"}, {"most_bytes": 60}]),
    part=st.sampled_from([5, 64, 1 << 20]),
)
def test_any_bytes_give_rows_or_refused(
    tmp_path_factory: pytest.TempPathFactory,
    data: bytes,
    options: dict[str, Any],
    part: int,
) -> None:
    path = tmp_path_factory.mktemp("any") / "a.xml"
    path.write_bytes(data)
    with patch.object(xml_reader, "BLOCK_BYTES", part), contextlib.suppress(Refused):
        read_all(path, **options)


@hypothesis.settings(max_examples=200, deadline=None, database=None)
@hypothesis.given(data=any_xml(), stop=st.integers(0, 12))
def test_going_on_from_a_place_gives_what_one_reading_does(
    tmp_path_factory: pytest.TempPathFactory, data: bytes, stop: int
) -> None:
    path = tmp_path_factory.mktemp("place") / "a.xml"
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
