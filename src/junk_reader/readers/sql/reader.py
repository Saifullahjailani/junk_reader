"""SQL dumps of MySQL, Postgres, SQLite or SQL Server, with all their tables. Never
run."""

import json
from collections.abc import Generator, Iterable, Sequence
from contextlib import AbstractContextManager, closing, nullcontext
from functools import partial
from typing import Any

from junk_reader.errors import Refused, shown
from junk_reader.issues import IssueKind, long_fix, short_fix
from junk_reader.readers.base import Reader, reader
from junk_reader.readers.sql.custom import MAGIC, CustomDump
from junk_reader.readers.sql.parser import Created, Rows, SqlParser, declared_encoding
from junk_reader.records import Record
from junk_reader.source import Source
from junk_reader.tables import Tables
from junk_reader.text import Line

MOST_TABLES = 1_000  # names in only_tables
SHOWN_TABLES = 20  # named when none of those asked for is there


@reader("sql")
class SqlReader(Reader):
    label = "SQL dump (MySQL, Postgres, SQLite, SQL Server)"
    extensions = (".sql", ".dump", ".pgdump")

    def __init__(
        self,
        source: Source,
        tables: Tables,
        *,
        only_tables: list[str] | None = None,
        encoding: str | None = None,
    ) -> None:
        """`only_tables`: the names of those to read; empty or None: all of them."""
        if only_tables is not None:
            # As ATLAS's list[str]: a str would be read one letter at a time
            if not isinstance(only_tables, list | tuple | set | frozenset) or not all(
                isinstance(name, str) and name for name in only_tables
            ):
                raise TypeError("only_tables must be a list of table names")
            if len(only_tables) > MOST_TABLES:
                raise TypeError(f"only_tables must have at most {MOST_TABLES:,} names")
        with source.open() as opened:
            is_custom = opened.stream.read(len(MAGIC)) == MAGIC
        if is_custom:
            source = CustomDump.of(source)
        try:
            super().__init__(source, tables, encoding=encoding)
        except BaseException:
            if isinstance(source, CustomDump):
                source.dump.close()
            raise
        self._choice = TableChoice(list(only_tables or ()) or None)

    @classmethod
    def begins(cls, head: bytes) -> bool:
        if head.startswith(MAGIC):
            return True
        text = head.upper()
        # Those may have SQL in their texts
        is_other = text[:1] in (b"[", b"{", b"<")
        return not is_other and (b"INSERT INTO" in text or b"CREATE TABLE" in text)

    def declared_encoding(self, start: bytes) -> str | None:
        return declared_encoding(start)

    def prepare(self) -> AbstractContextManager[Any]:
        # The copy of a custom dump is let go once all is read
        if isinstance(self.source, CustomDump):
            return closing(self.source.dump)
        return nullcontext()

    def read(self) -> Generator[Record]:
        tables, choice = self.tables, self._choice

        def note(
            kind: IssueKind,
            line: int,
            fix: str,
            before: str,
            after: Sequence[str | None] | None,
        ) -> None:
            """Of the table it is about, when the parser knows it; else of the last."""
            if parser.table is not None:
                if not choice.has(parser.table):
                    return
                tables.declare(parser.table, line, [])
            tables.note(kind, line, fix, before, after)

        parser = SqlParser(self.encoding.name, note)
        with self.source.lines(self.encoding, keep_bytes=True) as lines:
            yield from read_dump(parser, lines, self.tables, self._choice)
        self.found["dialect"] = parser.dialect or "unknown"
        self.found |= self._choice.tell()


class TableChoice:
    """Which tables are read, by name: "public.users" or "users". None: all of them."""

    def __init__(self, names: list[str] | None = None) -> None:
        self._names = names
        self._tables: dict[str, bool] = {}  # each in the dump, and whether it is read

    def has(self, table: str) -> bool:
        if table not in self._tables:
            names = self._names
            is_read = names is None or any(_is_called(table, name) for name in names)
            self._tables[table] = is_read
        return self._tables[table]

    def tell(self) -> dict[str, list[str]]:
        """What was asked for and isn't there, and what is there and wasn't asked
        for."""
        if self._names is None:
            return {}
        left_out = [table for table, is_read in self._tables.items() if not is_read]
        if len(left_out) == len(self._tables):
            there = ", ".join(map(shown, left_out[:SHOWN_TABLES])) or "none"
            asked = " or ".join(map(shown, self._names[:SHOWN_TABLES]))
            more = " or more" if len(self._names) > SHOWN_TABLES else ""
            raise Refused(f"the dump has no table {asked}{more}. It has: {there}")
        missing = [
            name
            for name in self._names
            if not any(_is_called(table, name) for table in self._tables)
        ]
        return {"missing": missing, "left_out": left_out}


def _is_called(table: str, name: str) -> bool:
    return table == name or table.endswith(f".{name}")


def read_dump(
    parser: SqlParser, lines: Iterable[Line], tables: Tables, choice: TableChoice
) -> Generator[Record]:
    """The rows. A CREATE TABLE gives `tables` its columns at once."""

    def texts() -> Generator[str]:
        for line in lines:
            for kind, fix in line.fixes:
                tables.note(kind, line.number, fix, line.raw, ())
            yield line.text

    for found in parser.statements(texts()):
        if not choice.has(found.table):
            continue
        if isinstance(found, Created):
            tables.declare(found.table, found.line, found.fields)
        else:
            yield from _records(found)


def _records(rows: Rows) -> Generator[Record]:
    width = len(rows.columns)
    for row in rows.values:
        record = Record(
            rows.table,
            rows.line,
            dict(zip(rows.columns, row, strict=False)),
            partial(json.dumps, row, ensure_ascii=False),
        )
        if missing := width - len(row):
            if missing > 0:
                record.fixes.append((IssueKind.SHORT, short_fix(missing)))
            else:
                record.extra = [value or "" for value in row[width:]]
                record.fixes.append((IssueKind.LONG, long_fix(-missing)))
        yield record
