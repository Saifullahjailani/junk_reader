"""Steps of the SQL dump parser, tested at the module level: lines go in, Created and
Rows come out, and the issues it notes.

Values are JSON (null for SQL NULL); texts and bytes given exactly are Python literals.
"""

import ast
import io
import itertools
import json
import random
import tracemalloc
from collections.abc import Iterator, Sequence
from dataclasses import dataclass, field
from typing import Any

import pytest
from pytest_bdd import given, parsers, scenarios, then, when

from junk_reader.issues import IssueKind
from junk_reader.readers.sql import parser as sql_parser
from junk_reader.readers.sql.parser import (
    Created,
    Rows,
    SqlParser,
    columns_of,
    declared_encoding,
    unquote,
)
from junk_reader.readers.sql.sql_types import type_of

scenarios("sql_parser")

TAB = "⇥"  # stands for a tab in a docstring, where one can't be seen


@dataclass
class Parsing:
    """A dump, and what parsing it gave."""

    data: bytes = b""
    text: str = ""
    found: list[Rows | Created] = field(default_factory=list)
    notes: list[list[Any]] = field(default_factory=list)
    parser: SqlParser | None = None
    read: int = 0  # characters the parser read, again or not
    lines: Iterator[str] | None = None  # given as they are read, instead of text
    first: int = 0  # characters read when the first rows came
    counted: int = 0  # rows found, when they aren't kept
    peak: int = 0  # bytes of memory parsing took

    def note(
        self,
        kind: IssueKind,
        line: int,
        fix: str,
        before: str,
        after: Sequence[str | None] | None,
    ) -> None:
        self.notes.append(
            [kind.value, line, fix, before, None if after is None else list(after)]
        )

    def rows(self, table: str) -> list[Rows]:
        return [
            each
            for each in self.found
            if isinstance(each, Rows) and each.table == table
        ]


@pytest.fixture
def parsing() -> Parsing:
    return Parsing()


def lines_of(text: str) -> Iterator[str]:
    """As the core reads them: at \\n, \\r or \\r\\n, each with its line end."""
    return iter(io.StringIO(text, newline=""))


def parse(text: str) -> Parsing:
    parsing = Parsing(text=text)
    it_is_parsed(parsing, None)
    return parsing


# Given ----------------------------------------------------------------------------------


@given("the dump:")
def dump_with_text(parsing: Parsing, docstring: str) -> None:
    parsing.text = docstring + "\n"


@given(f"the dump, with {TAB} for a tab:")
def dump_with_tabs(parsing: Parsing, docstring: str) -> None:
    parsing.text = docstring.replace(TAB, "\t") + "\n"


@given(parsers.parse("the dump holding {literal}"))
def dump_holding(parsing: Parsing, literal: str) -> None:
    value = ast.literal_eval(literal)
    if isinstance(value, bytes):
        # As the core gives UTF-8 lines: bytes that aren't UTF-8 stay as surrogates
        parsing.data, parsing.text = value, value.decode(errors="surrogateescape")
    else:
        parsing.data, parsing.text = value.encode(), value


@given(parsers.parse("the INSERT of the row {row}"))
def insert_of_row(parsing: Parsing, row: str) -> None:
    parsing.text = f"INSERT INTO t VALUES {row};\n"


@given(parsers.parse('the dump {literal} in "{encoding}"'))
def dump_encoded(parsing: Parsing, literal: str, encoding: str) -> None:
    parsing.text = ast.literal_eval(literal)
    parsing.data = parsing.text.encode(encoding)


@given("the dump of a _binary string with the bytes A0 to FF and an escaped NUL")
def dump_with_bytes(parsing: Parsing) -> None:
    """As a picture is dumped: bytes that are no UTF-8, beside text that is."""
    start = "SET NAMES utf8mb4;\nINSERT INTO `t` VALUES ('Zoë',_binary '".encode()
    dump_holding(parsing, repr(start + bytes(range(0xA0, 0x100)) + b"\\0');\n"))


@given(parsers.parse("{count:d} lines of {line} after {head}"))
def many_lines(parsing: Parsing, count: int, line: str, head: str) -> None:
    """`line` with {n} for its number."""
    each = ast.literal_eval(line)
    parsing.text = ast.literal_eval(head) + "".join(
        each.format(n=n) for n in range(count)
    )


@given(parsers.parse('an INSERT of {count:d} rows, one a line, its ";" on its last'))
def long_insert(parsing: Parsing, count: int) -> None:
    rows = (f"({n},'name {n}','a note, with (marks) here')" for n in range(count))
    parsing.lines = iter(["INSERT INTO t VALUES\n", *(f"{row},\n" for row in rows)])
    parsing.lines = itertools.chain(parsing.lines, ["(0,'last','x');\n"])


@given(
    parsers.parse(
        "the parser reads ahead {ahead:d} characters and gives up at {most:d}"
    )
)
def parser_limits(monkeypatch: pytest.MonkeyPatch, ahead: int, most: int) -> None:
    monkeypatch.setattr(sql_parser, "READ_AHEAD", ahead)
    monkeypatch.setattr(sql_parser, "MOST_WAITING", most)


# When -----------------------------------------------------------------------------------


@when(parsers.re(r'it is parsed(?: as "(?P<encoding>[^"]+)")?'))
def it_is_parsed(parsing: Parsing, encoding: str | None) -> None:
    parsing.parser = SqlParser(encoding or "utf-8", parsing.note)
    parsing.found = list(parsing.parser.statements(lines_of(parsing.text)))


@when("it is parsed, counting what is read")
def it_is_parsed_counting(parsing: Parsing, monkeypatch: pytest.MonkeyPatch) -> None:
    """How much text the parser reads: each line as it comes, each statement's text as
    it is taken apart, and what it reads again. It grows with the dump's size, not
    with its square."""
    read_line, read_text = SqlParser._read_line, SqlParser._read_text

    def line_counted(self: SqlParser, number: int, line: str) -> Iterator[Rows]:
        parsing.read += len(line)
        return read_line(self, number, line)

    def text_counted(self: SqlParser, number: int) -> Iterator[Rows]:
        parsing.read += sum(map(len, self._pending))
        return read_text(self, number)

    monkeypatch.setattr(SqlParser, "_read_line", line_counted)
    monkeypatch.setattr(SqlParser, "_read_text", text_counted)
    it_is_parsed(parsing, None)


@when("it is parsed, measured")
def it_is_parsed_measured(parsing: Parsing) -> None:
    """The lines are made before, so only what parsing takes is measured."""
    lines = parsing.lines or iter(list(lines_of(parsing.text)))
    read = 0

    def counted() -> Iterator[str]:
        nonlocal read
        for line in lines:
            read += len(line)
            yield line

    parsing.parser = SqlParser("utf-8", parsing.note)
    tracemalloc.start()
    try:
        for found in parsing.parser.statements(counted()):
            if isinstance(found, Rows):
                parsing.first = parsing.first or read
                parsing.counted += len(found.values)
    finally:
        parsing.peak = tracemalloc.get_traced_memory()[1]
        tracemalloc.stop()


# Then -----------------------------------------------------------------------------------


@then(parsers.parse("what is found is {found}"))
def found_is(parsing: Parsing, found: str) -> None:
    """Each Created and Rows in order, as [kind, table, line]."""
    got = [
        ["created" if isinstance(each, Created) else "rows", each.table, each.line]
        for each in parsing.found
    ]
    assert got == json.loads(found)


@then(parsers.parse('the parsed values of "{table}" are {values}'))
def values_are(parsing: Parsing, table: str, values: str) -> None:
    got = [row for rows in parsing.rows(table) for row in rows.values]
    assert got == json.loads(values)


@then(parsers.parse("the parsed values are {tables}"))
def all_values_are(parsing: Parsing, tables: str) -> None:
    got: dict[str, list[list[str | None]]] = {}
    for each in parsing.found:
        if isinstance(each, Rows):
            got.setdefault(each.table, []).extend(each.values)
    assert got == json.loads(tables)


@then(parsers.parse('the parsed columns of "{table}" are {columns}'))
def columns_are(parsing: Parsing, table: str, columns: str) -> None:
    """Of each Rows of the table."""
    assert [rows.columns for rows in parsing.rows(table)] == json.loads(columns)


@then(parsers.parse('the fields of "{table}" are {fields}'))
def fields_are(parsing: Parsing, table: str, fields: str) -> None:
    """Of the table's last CREATE TABLE: [name, type, remote type, nullable, key]."""
    created = [
        each
        for each in parsing.found
        if isinstance(each, Created) and each.table == table
    ]
    assert created, f"no CREATE TABLE {table}"
    got = [
        [each.name, each.type.value, each.remote_type, each.nullable, each.primary_key]
        for each in created[-1].fields
    ]
    assert got == json.loads(fields)


@then(parsers.parse("the notes are {notes}"))
def notes_are(parsing: Parsing, notes: str) -> None:
    """Each as [kind, line, fix, before, after]: after is null when the row is
    dropped."""
    assert parsing.notes == json.loads(notes)


@then(parsers.parse("the kinds of the notes are {kinds}"))
def note_kinds_are(parsing: Parsing, kinds: str) -> None:
    assert [note[0] for note in parsing.notes] == json.loads(kinds)


@then(parsers.parse("the dropped texts hold {parts}"))
def dropped_texts_hold(parsing: Parsing, parts: str) -> None:
    """The befores of the broken and skipped notes, in order, each holding its part."""
    lost = [note[3] for note in parsing.notes if note[0] in ("broken", "skipped")]
    wanted = json.loads(parts)
    assert len(lost) == len(wanted), lost
    for text, part in zip(lost, wanted, strict=True):
        assert part in text


@then(parsers.parse("a parsed value is {value}"))
def a_value_is(parsing: Parsing, value: str) -> None:
    """In some row of some table."""
    wanted = json.loads(value)
    rows = (
        row for each in parsing.found if isinstance(each, Rows) for row in each.values
    )
    assert any(wanted in row for row in rows)


@then(parsers.parse("the parser reads at most {times:d} times as much as the dump has"))
def reads_at_most(parsing: Parsing, times: int) -> None:
    assert parsing.read <= times * len(parsing.text), parsing.read / len(parsing.text)


@then(parsers.parse("the first rows came before {count:d} characters were read"))
def first_rows_came(parsing: Parsing, count: int) -> None:
    assert 0 < parsing.first < count, parsing.first


@then(parsers.parse("parsing took at most {size:d} MB"))
def parsing_took(parsing: Parsing, size: int) -> None:
    assert parsing.peak <= size * 1000 * 1000, parsing.peak


@then(parsers.parse("{count:d} rows are found"))
def rows_found(parsing: Parsing, count: int) -> None:
    assert parsing.counted == count


@then(parsers.parse("there are {count:d} notes"))
def notes_counted(parsing: Parsing, count: int) -> None:
    assert len(parsing.notes) == count


@then("there are no notes")
def no_notes(parsing: Parsing) -> None:
    assert parsing.notes == []


@then(parsers.parse("the dialect is {dialect}"))
def dialect_is(parsing: Parsing, dialect: str) -> None:
    assert parsing.parser is not None
    assert parsing.parser.dialect == json.loads(dialect)


@then(parsers.parse("a backslash in a string {does} an escape"))
def backslash_is(parsing: Parsing, does: str) -> None:
    assert parsing.parser is not None
    assert parsing.parser.backslash is {"is": True, "is not": False}[does]


@then(parsers.parse("the dump declares {encoding}"))
def dump_declares(parsing: Parsing, encoding: str) -> None:
    assert declared_encoding(parsing.data) == json.loads(encoding)


@then(parsers.parse("the last name of {name} is {last}"))
def last_name_is(name: str, last: str) -> None:
    assert unquote(ast.literal_eval(name)) == ast.literal_eval(last)


@then(parsers.parse("the column list {text} is {columns}"))
def column_list_is(text: str, columns: str) -> None:
    assert columns_of(ast.literal_eval(text)) == json.loads(columns)


@then(parsers.parse('the type "{remote}" is {kind}'))
def type_is(remote: str, kind: str) -> None:
    assert type_of(remote).value == kind


@then(parsers.parse("the COPY line {line} is {row}"))
def copy_line_is(line: str, row: str) -> None:
    assert SqlParser.copy_row(ast.literal_eval(line)) == json.loads(row)


@then(
    parsers.parse(
        'the rows of {count:d} INSERTs without ";" come one by one, each by the line '
        "after its own"
    )
)
def rows_come_as_read(count: int) -> None:
    read = 0

    def lines() -> Iterator[str]:
        nonlocal read
        for read in range(1, count + 1):
            yield f"INSERT [dbo].[t] ([id]) VALUES ({read})\n"

    parser = SqlParser("utf-8", lambda *_: None)
    found = 0
    for found, rows in enumerate(parser.statements(lines()), 1):
        assert isinstance(rows, Rows)
        assert rows.values == [[str(found)]]
        assert read <= found + 1
    assert found == count


@then(
    parsers.parse(
        "random texts of seed {seed:d} come out as they were, as INSERTs and as COPY"
    )
)
def texts_come_out(seed: int) -> None:
    chooser = random.Random(seed)
    parts = ["a", "'", '"', "\\", ";", "\n", ",", "(", ")", "),(", " -- ", "/*", "*/"]
    parts += ["\\.", "NULL", "INSERT INTO t VALUES (1);\n", ";\n", "\t", "ж"]
    rows = [
        [f"x{''.join(chooser.choices(parts, k=chooser.randint(1, 6)))}x" for _ in "abc"]
        for _ in range(chooser.randint(1, 12))
    ]

    def inserted(value: str) -> str:
        value = value.replace("\\", "\\\\")
        return f"'{value.replace("'", chooser.choice(["''", "\\'"]))}'"

    def copied(value: str) -> str:
        return value.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t")

    dump = "INSERT INTO t (a,b,c) VALUES "
    for row in rows:
        ended = chooser.choice([";\n", "; ", "; -- it's\n", "\n;\n"])
        between = chooser.choice([",", ",\n", f"{ended}INSERT INTO t (a,b,c) VALUES "])
        dump += f"({', '.join(map(inserted, row))}){between}"
    inserts = parse(dump)
    assert [row for each in inserts.rows("t") for row in each.values] == rows, dump
    assert inserts.notes == []

    lines = "".join("\t".join(map(copied, row)) + "\n" for row in rows)
    copy = parse(f"COPY t (a,b,c) FROM stdin;\n{lines}\\.\n")
    assert [row for each in copy.rows("t") for row in each.values] == rows
    assert copy.notes == []
