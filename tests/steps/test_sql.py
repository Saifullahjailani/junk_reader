"""Steps of SQL dumps: what each server writes, the rows, encodings and pg_dump -Fc."""

import ast
import bz2
import contextlib
import gzip
import io
import json
import lzma
import os
import random
import sys
import tarfile
import time
import tracemalloc
import zipfile
from collections.abc import Generator
from pathlib import Path
from typing import Any
from unittest import mock

import hypothesis.strategies as st

try:
    import libarchive
except (ImportError, OSError, AttributeError, TypeError):  # no system libarchive
    libarchive = None
import pytest
from hypothesis import given as holds
from hypothesis import settings
from pytest_bdd import given, parsers, scenarios, then, when

from junk_reader import Refused, read
from junk_reader.readers.sql import custom
from junk_reader.readers.sql import parser as sql_parser
from junk_reader.readers.sql.parser import Rows, SqlParser
from junk_reader.source import Source

scenarios("sql")

USERS = b"INSERT INTO `users` (`id`, `name`) VALUES (1,'alice'),(2,'bob');\n"
CUSTOM_SQL = """SET client_encoding = 'UTF8';
CREATE TABLE public.users (id integer, name text);
COPY public.users (id, name) FROM stdin;
1\tAda
2\tZoë
\\.
"""
# How each fake pg_restore starts: `here` is where dump.sql is
FAKE_START = """import os, sys, time
from pathlib import Path
here = Path(__file__).parent
out, err = sys.stdout.buffer, sys.stderr.buffer
"""
WRITES_SQL = 'out.write((here / "dump.sql").read_bytes())\n'
DUMP = b"PGDMP\x01\x0e\x00 the rest"
# Parts of random texts: every mark that means something in SQL
PARTS = ["a", "'", '"', "\\", ";", "\n", ",", "(", ")", "),(", " -- ", "/*", "*/"]
PARTS += ["\\.", "NULL", "INSERT INTO t VALUES (1);\n", ";\n", "\t", "ж"]


def lost_texts(stream: Any) -> list[str]:
    """What was dropped as broken, or skipped, in the order it came."""
    return [each.before for each in stream.issues if each.kind in ("broken", "skipped")]


def values_of(rows: list[dict[str, Any]]) -> list[list[Any]]:
    return [
        [value for key, value in row.items() if key != "_line" and value is not None]
        for row in rows
    ]


# Files --------------------------------------------------------------------------------


@given(parsers.parse('a file "{name}" with "{mark}" as a tab:'))
def file_with_tabs(tmp_path: Path, reading: Any, name: str, mark: str, docstring: str):
    reading.path = tmp_path / name
    reading.path.write_bytes(f"{docstring.replace(mark, '\t')}\n".encode())


@given(parsers.parse('a "{encoding}" file "{name}" holding {literal}'))
def file_in_encoding(
    tmp_path: Path, reading: Any, encoding: str, name: str, literal: str
) -> None:
    reading.path = tmp_path / name
    reading.path.write_bytes(ast.literal_eval(literal).encode(encoding))


@given(
    parsers.parse('a dump in "{encoding}" that says "{says}" and has the text "{text}"')
)
def dump_that_says(
    tmp_path: Path, reading: Any, encoding: str, says: str, text: str
) -> None:
    reading.path = tmp_path / "t.sql"
    dump = f"{says}\nINSERT INTO t VALUES (1,'{text}');\n"
    reading.path.write_bytes(dump.encode(encoding))


@given('a file "t.sql" with a _binary value of the bytes A0 to FF and \\0')
def file_with_bytes(tmp_path: Path, reading: Any) -> None:
    reading.path = tmp_path / "t.sql"
    reading.path.write_bytes(
        "SET NAMES utf8mb4;\nINSERT INTO `t` VALUES ('Zoë',_binary '".encode()
        + bytes(range(0xA0, 0x100))
        + b"\\0');\n"
    )


@given('a file "forum.sql" whose names are in cp1251 and the rest in UTF-8')
def forum(tmp_path: Path, reading: Any) -> None:
    rows = [
        ("Пётр Сергеевич", "Модератор", "Zürich"),
        ("Ольга", "Новичок", "Riga"),
        ("Иван", "Гость", "Kraków"),
    ]
    values = b",".join(
        b"('%s','%s','%s')" % (name.encode("cp1251"), title.encode(), city.encode())
        for name, title, city in rows
    )
    reading.path = tmp_path / "forum.sql"
    reading.path.write_bytes(
        b"SET NAMES utf8mb4;\nINSERT INTO m (name, title, city) VALUES "
        + values
        + b";\n"
    )


@given(
    parsers.parse(
        'a file "{name}" in cp1250 with {count:d} ASCII rows before one of "{text}"'
    )
)
def ascii_at_first(
    tmp_path: Path, reading: Any, name: str, count: int, text: str
) -> None:
    reading.path = tmp_path / name
    rows = b"INSERT INTO t VALUES (1,'a');\n" * count
    last = f"INSERT INTO t VALUES (2,'{text}');\n".encode("cp1250")
    reading.path.write_bytes(b"SET NAMES cp1250;\n" + rows + last)


def by_libarchive(name: str, data: bytes, format_name: str) -> bytes:
    if libarchive is None:
        pytest.skip("the system libarchive is not installed")
    parts: list[bytes] = []

    def write(chunk: Any) -> int:
        parts.append(bytes(chunk))
        return len(chunk)

    with libarchive.custom_writer(write, format_name) as archive:
        archive.add_file_from_memory(name, len(data), data)
    return b"".join(parts)


def packed(packing: str) -> tuple[bytes, str]:
    """USERS packed, and the name of the file it is in."""
    if packing == "bz2":
        return bz2.compress(USERS), "dump.sql.bz2"
    buffer = io.BytesIO()
    if packing == "zip+gz":
        with zipfile.ZipFile(buffer, "w") as archive:
            archive.writestr("dump.sql.gz", gzip.compress(USERS))
        return buffer.getvalue(), "a.zip"
    if packing == "tar.xz":
        with tarfile.open(fileobj=buffer, mode="w") as archive:
            info = tarfile.TarInfo("backup/dump.sql")
            info.size = len(USERS)
            archive.addfile(info, io.BytesIO(USERS))
        return lzma.compress(buffer.getvalue()), "a.tar.xz"
    format_name = {"7z": "7zip", "cpio": "cpio_newc"}[packing]
    return by_libarchive("dump.sql", USERS, format_name), f"a.{packing}"


@given(parsers.parse('a dump of users packed as "{packing}"'))
def packed_dump(tmp_path: Path, reading: Any, packing: str) -> None:
    data, name = packed(packing)
    reading.path = tmp_path / name
    reading.path.write_bytes(data)


# pg_restore ---------------------------------------------------------------------------


def put_pg_restore(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, script: str, cmd_out: str = ""
) -> None:
    """A pg_restore first on the PATH, that runs this Python, next to dump.sql. On
    Windows a .cmd runs it, with `cmd_out` after its command."""
    (tmp_path / "dump.sql").write_bytes(CUSTOM_SQL.encode())
    code = tmp_path / "pg_restore.py"
    code.write_bytes((FAKE_START + script).encode())
    folder = tmp_path / "bin"
    folder.mkdir()
    if sys.platform == "win32":
        launcher = f'@"{sys.executable}" "{code}" %*{cmd_out}\r\n'
        (folder / "pg_restore.cmd").write_bytes(launcher.encode())
    else:
        program = folder / "pg_restore"
        launcher = f'#!/bin/sh\nexec "{sys.executable}" "{code}" "$@"\n'
        program.write_bytes(launcher.encode())
        program.chmod(0o755)
    monkeypatch.setenv("PATH", str(folder), prepend=os.pathsep)


@given("a pg_restore that writes the dump as SQL")
def pg_restore(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    given = '(here / "given").write_bytes(sys.stdin.buffer.read())\n'
    put_pg_restore(tmp_path, monkeypatch, given + WRITES_SQL)


@given(
    parsers.parse('a pg_restore that writes the dump as SQL, then fails with "{why}"')
)
def failing_pg_restore(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, why: str
) -> None:
    fails = f'err.write(b"one\\npg_restore: error: {why}\\n")\nsys.exit(1)\n'
    put_pg_restore(tmp_path, monkeypatch, WRITES_SQL + fails)


@given("no pg_restore")
def no_pg_restore(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, reading: Any
) -> None:
    empty = tmp_path / "empty"
    empty.mkdir()
    monkeypatch.setenv("PATH", str(empty))
    reading.copies = []
    monkeypatch.setattr(custom, "TemporaryFile", lambda: reading.copies.append(1))


@then("nothing was unpacked for pg_restore")
def nothing_unpacked(reading: Any) -> None:
    assert reading.copies == []


@given('a pg_restore in the current folder, which is on the PATH as "."')
def pg_restore_here(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    put_pg_restore(tmp_path, monkeypatch, WRITES_SQL)
    monkeypatch.chdir(tmp_path / "bin")
    monkeypatch.setenv("PATH", os.curdir)


@given("a pg_restore that writes rows without end")
def endless_pg_restore(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    script = """(here / "pid").write_bytes(b"%d" % os.getpid())
out.write(b"COPY t (a) FROM stdin;\\n")
while True:
    out.write(b"1\\n" * 4096)
"""
    put_pg_restore(tmp_path, monkeypatch, script)


@given(parsers.parse("a pg_restore that writes nothing for {seconds:d} seconds"))
def silent_pg_restore(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, seconds: int
) -> None:
    # Else the Python that the .cmd runs would hold the pipe once the .cmd is killed
    put_pg_restore(tmp_path, monkeypatch, f"time.sleep({seconds})\n", " >NUL")


@given(parsers.parse("reads wait at most {seconds:g} seconds for pg_restore"))
def stall_seconds(monkeypatch: pytest.MonkeyPatch, seconds: float) -> None:
    monkeypatch.setattr(custom, "STALL_SECONDS", seconds)


@given(parsers.parse('a pg_restore that says {size:d} MB, then fails with "{why}"'))
def talking_pg_restore(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, size: int, why: str
) -> None:
    said = f'err.write(b"a warning\\n" * {size * 100_000})\n'
    fails = f'err.write(b"pg_restore: error: {why}\\n")\nsys.exit(1)\n'
    put_pg_restore(tmp_path, monkeypatch, said + fails)


@given(parsers.parse('a custom dump "{name}", {packing}'))
def custom_dump(tmp_path: Path, reading: Any, name: str, packing: str) -> None:
    reading.path = tmp_path / name
    reading.path.write_bytes(gzip.compress(DUMP) if packing == "gzipped" else DUMP)


@when("one row is read and the stream is closed")
def one_row_read(reading: Any) -> None:
    with read(reading.path) as stream:
        next(iter(stream))


@when("it is read, measured")
def read_measured(reading: Any) -> None:
    """Its peak memory and its time."""
    start = time.monotonic()
    tracemalloc.start()
    try:
        with read(reading.path) as stream:
            for _ in stream:
                pass
            stream.tables  # noqa: B018 - finishing may refuse
    except Refused as error:
        reading.error = error
    finally:
        reading.peak = tracemalloc.get_traced_memory()[1]
        tracemalloc.stop()
        reading.seconds = time.monotonic() - start


@when("what pg_restore writes is read, measured")
def restored_measured(reading: Any) -> None:
    """Of the custom dump alone, without finding its encoding."""
    dump = custom.CustomDump.of(Source(reading.path))
    tracemalloc.start()
    try:
        with dump.open() as opened:
            opened.stream.read()
    except Refused as error:
        reading.error = error
    finally:
        reading.peak = tracemalloc.get_traced_memory()[1]
        tracemalloc.stop()
        dump.dump.close()


@then(parsers.parse("reading took at most {size:d} MB"))
def took_at_most(reading: Any, size: int) -> None:
    assert reading.peak <= size * 1000 * 1000, reading.peak


@then(parsers.parse("reading took less than {seconds:d} seconds"))
def took_less_than(reading: Any, seconds: int) -> None:
    assert reading.seconds < seconds, reading.seconds


@then("pg_restore has stopped")
def pg_restore_stopped(tmp_path: Path) -> None:
    if sys.platform == "win32":
        pytest.skip("a .cmd stands for pg_restore, and killing it leaves its Python")
    pid = int((tmp_path / "pid").read_bytes())
    with pytest.raises(ProcessLookupError):
        os.kill(pid, 0)


@then("pg_restore was given the dump unpacked, from its start")
def pg_restore_was_given(tmp_path: Path) -> None:
    assert (tmp_path / "given").read_bytes() == DUMP


# Streaming ----------------------------------------------------------------------------


class Parsed:
    def __init__(self) -> None:
        self.count = 0  # lines to parse
        self.line = ""
        self.read: list[int] = []  # lines read when each row came


@pytest.fixture
def parsed() -> Parsed:
    return Parsed()


@given(parsers.parse('{count:d} lines of "{line}" without ;'))
def lines_without_end(parsed: Parsed, count: int, line: str) -> None:
    parsed.count, parsed.line = count, line


@when("they are parsed")
def they_are_parsed(parsed: Parsed) -> None:
    taken = 0

    def lines() -> Generator[str]:
        nonlocal taken
        for taken in range(1, parsed.count + 1):
            yield parsed.line.format(n=taken) + "\n"

    for number, rows in enumerate(SqlParser("utf-8", print).statements(lines()), 1):
        assert isinstance(rows, Rows)
        assert rows.values == [[str(number)]]
        parsed.read.append(taken)


@then("row n comes with at most n + 1 lines read")
def rows_come_early(parsed: Parsed) -> None:
    assert len(parsed.read) == parsed.count
    assert all(read <= n + 1 for n, read in enumerate(parsed.read, 1))


# Random texts -------------------------------------------------------------------------


class Random:
    def __init__(self) -> None:
        self.dumps: list[tuple[list[list[str]], str, str]] = []  # rows, INSERTs, COPY
        self.got: list[tuple[list[list[Any]], list[list[Any]], list[str]]] = []


@pytest.fixture
def randomly() -> Random:
    return Random()


def random_dump(seed: int) -> tuple[list[list[str]], str, str]:
    chooser = random.Random(seed)
    rows = [
        # Without spaces around them, which are trimmed
        [f"x{''.join(chooser.choices(PARTS, k=chooser.randint(1, 6)))}x" for _ in "abc"]
        for _ in range(chooser.randint(1, 12))
    ]

    def inserted(value: str) -> str:
        value = value.replace("\\", "\\\\")
        return f"'{value.replace("'", chooser.choice(["''", "\\'"]))}'"

    def copied(value: str) -> str:
        return value.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t")

    inserts = "INSERT INTO t (a,b,c) VALUES "
    for row in rows:
        ended = chooser.choice([";\n", "; ", "; -- it's\n", "\n;\n"])
        between = chooser.choice([",", ",\n", f"{ended}INSERT INTO t (a,b,c) VALUES "])
        inserts += f"({', '.join(map(inserted, row))}){between}"
    lines = "".join("\t".join(map(copied, row)) + "\n" for row in rows)
    return rows, inserts, f"COPY t (a,b,c) FROM stdin;\n{lines}\\.\n"


def dumped(path: Path, text: str) -> tuple[list[list[Any]], list[str]]:
    """The values of t, and what was lost."""
    path.write_bytes(text.encode())
    with read(path) as stream:
        rows = [{"_line": row.line, **row.values} for row in stream if row.table == "t"]
        return values_of(rows), lost_texts(stream)


@given(parsers.parse("{count:d} dumps of random texts, each as INSERTs and as COPY"))
def random_dumps(randomly: Random, count: int) -> None:
    randomly.dumps = [random_dump(seed) for seed in range(count)]


@when("each is read")
def each_is_read(tmp_path: Path, randomly: Random) -> None:
    path = tmp_path / "dump.sql"
    for _, inserts, copy in randomly.dumps:
        by_insert, lost = dumped(path, inserts)
        by_copy, lost_too = dumped(path, copy)
        randomly.got.append((by_insert, by_copy, lost + lost_too))


@then("each text comes out as it was, and nothing is lost")
def texts_as_they_were(randomly: Random) -> None:
    assert len(randomly.got) == len(randomly.dumps)
    for seed, ((rows, _, _), (by_insert, by_copy, lost)) in enumerate(
        zip(randomly.dumps, randomly.got, strict=True)
    ):
        assert (by_insert, by_copy, lost) == (rows, rows, []), f"seed {seed}"


# Options ------------------------------------------------------------------------------


@when(parsers.parse("{count:d} names are given as only_tables"))
def too_many_names(reading: Any, count: int) -> None:
    with pytest.raises(TypeError) as error:
        read(reading.path, only_tables=[f"t{n}" for n in range(count)])
    reading.error = error.value


@when(parsers.parse("only_tables is {literal}"))
def only_tables_is(reading: Any, literal: str) -> None:
    # Refused before anything is read, not once the whole dump has been
    if literal.startswith("iter("):
        given = iter(ast.literal_eval(literal.removeprefix("iter(")[:-1]))
    else:
        given = ast.literal_eval(literal)
    with pytest.raises(TypeError) as error:
        read(reading.path, only_tables=given)
    reading.error = error.value


@then(parsers.parse('the reader says "{text}"'))
def reader_says(reading: Any, text: str) -> None:
    assert str(reading.error) == text


# What came out ------------------------------------------------------------------------


@then(parsers.parse('the columns of "{table}" are:'))
def columns_are(reading: Any, table: str, datatable: list[list[str]]) -> None:
    assert reading.error is None, reading.error
    summary = next(each for each in reading.stream.tables if each.name == table)
    got = [
        [
            column.name,
            str(column.type),
            ", ".join(column.remote_types),
            str(column.nullable),
            str(column.primary_key),
        ]
        for column in summary.columns
    ]
    assert got == datatable[1:]


@then(parsers.parse('the column names of "{table}" are {names}'))
def column_names_are(reading: Any, table: str, names: str) -> None:
    assert reading.error is None, reading.error
    summary = next(each for each in reading.stream.tables if each.name == table)
    assert [column.name for column in summary.columns] == json.loads(names)


@then(parsers.parse('the table "{table}" keeps {count:d} rows'))
def table_keeps(reading: Any, table: str, count: int) -> None:
    assert reading.error is None, reading.error
    summary = next(each for each in reading.stream.tables if each.name == table)
    assert summary.rows_kept == count


@then(parsers.parse('the values of "{table}" are {values}'))
def values_are(reading: Any, table: str, values: str) -> None:
    assert reading.error is None, reading.error
    assert values_of(reading.rows.get(table, [])) == json.loads(values)


@then(parsers.parse('the extras of "{table}" are {extras}'))
def extras_are(reading: Any, table: str, extras: str) -> None:
    assert reading.error is None, reading.error
    got = [each and list(each) for each in reading.extras.get(table, [])]
    assert got == json.loads(extras)


@then(parsers.parse('the first row of "{table}" has the value "{value}"'))
def first_row_has(reading: Any, table: str, value: str) -> None:
    assert reading.error is None, reading.error
    assert value in reading.rows[table][0].values()


@then(parsers.parse('some row has the value "{value}"'))
def some_row_has(reading: Any, value: str) -> None:
    assert reading.error is None, reading.error
    assert any(value in row.values() for rows in reading.rows.values() for row in rows)


@then(parsers.parse('the last value of "{column}" of "{table}" is "{value}"'))
def last_value_is(reading: Any, column: str, table: str, value: str) -> None:
    assert reading.error is None, reading.error
    assert reading.rows[table][-1][column] == value


@then("nothing is lost")
def nothing_lost(reading: Any) -> None:
    assert reading.error is None, reading.error
    assert lost_texts(reading.stream) == []


@then(parsers.parse("the texts lost are {texts}"))
def texts_lost_are(reading: Any, texts: str) -> None:
    assert reading.error is None, reading.error
    assert lost_texts(reading.stream) == json.loads(texts)


@then(parsers.parse("the texts lost hold {parts}"))
def texts_lost_hold(reading: Any, parts: str) -> None:
    assert reading.error is None, reading.error
    lost = lost_texts(reading.stream)
    for text, part in zip(lost, json.loads(parts), strict=True):
        assert part in text


@then(parsers.parse('the "{kind}" issue of "{table}" {how} "{text}" and is {state}'))
def issue_is(
    reading: Any, *, kind: str, table: str, how: str, text: str, state: str
) -> None:
    assert reading.error is None, reading.error
    issue = next(
        each
        for each in reading.stream.issues
        if each.kind == kind and each.table == table
    )
    if how == "was":
        assert issue.before == text
    else:
        assert text in issue.before
    assert issue.dropped is (state == "dropped")


# Any bytes -------------------------------------------------------------------------------

# What SQL dumps are made of, and what breaks them
SQL_PARTS = [
    *("INSERT INTO t VALUES ", "INSERT INTO `a`.`b` (`x`, y) VALUES ", "REPLACE t "),
    *("INSERT [dbo].[t] ([a]) VALUES ", "CREATE TABLE t (a int, b text", "COPY t "),
    *("COPY t (a, b) FROM stdin;\n", "\\.\n", "\\N", "\t", "(", ")", "),(", ",", ";"),
    *("'", '"', "`", "[", "]", "\\", "''", "\\'", "x'ff'", "0xFF", "N'", "E'"),
    *("_binary ", "b'01'", "X'0A'"),
    *("$$", "--", " -- c\n", "#", "/*", "*/", "/*!40101 ", "\n", "\r\n", "\r", "GO\n"),
    *("DELIMITER ;;\n", "DELIMITER ;\n", ";;", "USE [x]\n", "USE `y`;\n", "PRAGMA a;"),
    *("SET NAMES latin1;", "SET standard_conforming_strings = off;", "1", "NULL"),
    *("replace('a\\nb','\\n',char(10))", "unistr('\\0041')", "ON CONFLICT "),
    *("é", "\x00"),
    *("BEGIN TRANSACTION;", "UPDATE t SET a=1", "::int", " || ", "ARRAY['a']", "now()"),
    *("CREATE PROCEDURE p AS\n", "\ufeff", "\udcff", "\u2028"),
]


SQL_TEXT = st.lists(st.sampled_from(SQL_PARTS) | st.characters(), max_size=80).map(
    "".join
)


@st.composite
def sql_bytes(draw: st.DrawFn) -> bytes:
    """SQL-like text in some encoding, its bytes changed at random places."""
    text = "".join(draw(st.lists(st.sampled_from(SQL_PARTS), max_size=60)))
    encoding = draw(st.sampled_from(["utf-8", "utf-16", "cp1251", "latin-1"]))
    errors = "surrogateescape" if encoding == "utf-8" else "replace"
    data = bytearray(text.encode(encoding, errors))
    for _ in range(draw(st.integers(0, 4))):
        at = draw(st.integers(0, len(data)))
        data[at:at] = draw(st.binary(max_size=4))
    if data and draw(st.booleans()):
        del data[draw(st.integers(0, len(data) - 1))]
    return bytes(data)


@settings(max_examples=600, deadline=None, database=None)
@holds(
    data=sql_bytes() | st.binary(max_size=300),
    only=st.sampled_from([None, [], ["t"], ["a.b", "x"]]),
)
def test_any_sql_bytes_give_rows_or_refused(
    tmp_path_factory: pytest.TempPathFactory, data: bytes, only: list[str] | None
) -> None:
    path = tmp_path_factory.mktemp("sql") / "dump.sql"
    path.write_bytes(data)
    with contextlib.suppress(Refused), read(path, only_tables=only) as stream:
        for row in stream:
            values = row.values.values()
            assert all(value is None or isinstance(value, str) for value in values)
        stream.tables  # noqa: B018 - finishing may refuse


@settings(max_examples=600, deadline=None, database=None)
@holds(text=SQL_TEXT)
def test_any_text_gives_rows_and_never_raises(text: str) -> None:
    parser = SqlParser("utf-8", lambda *_: None)
    for found in parser.statements(io.StringIO(text, newline="")):
        if isinstance(found, Rows):
            assert found.values
            assert all(isinstance(row, list) for row in found.values)


def parsed_all(text: str) -> tuple[list[Any], list[Any]]:
    """What is found, row by row, and the notes."""
    notes: list[Any] = []
    parser = SqlParser("utf-8", lambda *note: notes.append(note[:4]))
    found: list[Any] = []
    for each in parser.statements(io.StringIO(text, newline="")):
        if isinstance(each, Rows):
            found += [(each.table, each.line, each.columns, row) for row in each.values]
        else:
            found.append((each.table, each.line, each.fields))
    return found, notes


@settings(max_examples=600, deadline=None, database=None)
@holds(text=SQL_TEXT)
def test_reading_as_lines_come_gives_what_reading_at_the_end_does(text: str) -> None:
    whole = parsed_all(text)
    with mock.patch.object(sql_parser, "READ_AHEAD", 1):  # a try at every line
        assert parsed_all(text) == whole
