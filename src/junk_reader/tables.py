"""The tables of one file: their columns, counts, hashes and issues, kept in memory.
Each record that comes in is cleaned into a Row.

Rows are given back one by one and never kept, so memory holds only what each table
is: its columns, counts, hashes and the issues kept.
"""

import json
from collections import Counter
from collections.abc import Callable, Hashable, Sequence
from dataclasses import asdict, dataclass, field, replace
from decimal import Decimal
from typing import Any

from junk_reader.errors import Refused
from junk_reader.fields import DataType, Field
from junk_reader.hashing import RowHash, RowsHash
from junk_reader.headers import Headers, Names
from junk_reader.issues import Issue, IssueKind, IssueLog, shown
from junk_reader.records import CleanRow, Column, Record, Row, TableSummary, Twice
from junk_reader.text import USUAL, clean_text, trim

MAX_COLUMNS = 2_000  # of a table; the values of more keys are kept in `extra`
MAX_ALL_COLUMNS = 100_000  # of all tables of a file, as for MAX_COLUMNS
MAX_DEPTH = 20  # of nested objects made into columns; deeper ones stay JSON text
MAX_TABLES = 100_000  # of a file; each takes a few KB, and a dump may declare millions

KINDS = {
    "string": DataType.TEXT,
    "integer": DataType.INTEGER,
    "number": DataType.DECIMAL,
    "boolean": DataType.BOOLEAN,
    "object": DataType.OBJECT,
    "list": DataType.LIST,
}


@dataclass(slots=True)
class _Column:
    place: int
    name: str
    declared: Field | None = None  # by a CREATE TABLE, or a CSV header
    kinds: dict[str, None] = field(default_factory=dict)  # seen in it, in that order

    def summary(self, original: str | None) -> Column:
        if self.declared:
            return Column(
                name=self.name,
                original=original,
                type=self.declared.type,
                remote_types=(self.declared.remote_type,),
                nullable=self.declared.nullable,
                primary_key=self.declared.primary_key,
            )
        kinds = set(self.kinds) - {"null"}
        if kinds == {"integer", "number"}:
            data_type = DataType.DECIMAL
        else:
            data_type = KINDS[kinds.pop()] if len(kinds) == 1 else DataType.TEXT
        return Column(self.name, original, data_type, tuple(self.kinds))


class _Table:
    """One table's columns, counts and issues."""

    def __init__(
        self, name: str, keep: int, on_issue: Callable[[Issue], None] | None
    ) -> None:
        self.name = name  # as people see it
        self.columns: dict[Hashable, _Column] = {}
        self.names: list[str] = []  # of the columns, in order
        self.issues = IssueLog(name, keep, on_issue)
        self.read = RowsHash()
        self.headers = Headers()
        self.rows = 0  # given
        self._hash: RowHash | None = None  # made again when a column is added

    def add_column(self, key: Hashable, line: int, declared: Field | None) -> _Column:
        original = _name(key)
        name, problem = self.headers.add(original)
        if problem:
            self.issues.add(IssueKind.HEADER, line, problem, original, [name])
        return self.put_column(
            key, name, replace(declared, name=name) if declared else None
        )

    def put_column(
        self,
        key: Hashable,
        name: str,
        declared: Field | None,
        kinds: dict[str, None] | None = None,
    ) -> _Column:
        column = _Column(len(self.columns), name, declared, kinds or {})
        self.columns[key] = column
        self.names.append(name)
        self._hash = None
        return column

    def row(
        self, line: int, values: Sequence[str | None], extra: Sequence[str] | None
    ) -> Row:
        if self._hash is None:
            self._hash = RowHash(self.names)
        self.rows += 1
        return Row(
            table=self.name,
            line=line,
            values=dict(zip(self.names, values, strict=True)),
            extra=tuple(extra) if extra else None,
            sha256=self._hash.digest(values, extra),
        )

    def state(self, key: str) -> dict[str, Any]:
        return {
            "key": key,
            "name": self.name,
            "rows": self.rows,
            "in_order": self.read.in_order,
            "read": self.read.state(),
            "issues": dict(self.issues.counts),
            "headers": self.headers.as_json(),
            "columns": [
                {
                    "key": key,
                    "kinds": [*column.kinds],
                    "declared": column.declared and asdict(column.declared),
                }
                for key, column in self.columns.items()
            ],
        }

    def go_on(self, state: dict[str, Any]) -> None:
        self.rows = state["rows"]
        self.read = RowsHash(in_order=state["in_order"])
        self.read.go_on(state["read"])
        self.issues.counts.update(state["issues"])
        self.headers.go_on(state["headers"])
        for name, each in zip(self.headers.fixed, state["columns"], strict=True):
            # JSON has no tuples: a path comes back as a list
            key = each["key"]
            declared = each["declared"]
            self.put_column(
                tuple(key) if isinstance(key, list) else key,
                name,
                declared and Field(**{**declared, "type": DataType(declared["type"])}),
                dict.fromkeys(each["kinds"]),
            )

    def summary(self) -> TableSummary:
        return TableSummary(
            name=self.name,
            columns=tuple(
                column.summary(self.headers.originals[column.place])
                for column in self.columns.values()
            ),
            rows_read=self.read.count,
            rows_kept=self.rows,
            issues=dict(self.issues.counts),
            sha256=self.read.hexdigest(),
        )


def rest_name(name: str, tables: set[str]) -> str:
    """Of the table of what is in no other: as the file, unless one of its tables
    is."""
    while name in tables:
        name += "_document"
    return name


class Tables:
    """The tables of one file. A reader declares their columns and notes issues here;
    the stream adds each record and gives back its Row.

    - `other`: what a value that isn't UTF-8 is read as
    - `keep`: issues kept of each kind in each table
    - `on_issue`: given every issue that is kept, as it happens
    """

    def __init__(
        self,
        *,
        other: str = USUAL,
        keep: int = 1_000,
        on_issue: Callable[[Issue], None] | None = None,
    ) -> None:
        """No tables yet. Never raises."""
        self.other = other
        # True while records that an earlier reading gave are passed over on a resume:
        # declare() and note() do nothing then
        self.is_passing = False
        self.column_count = 0  # of all tables: a higher one means new headers
        self._keep = keep
        self._on_issue = on_issue
        self._tables: dict[str, _Table] = {}  # by the name the reader gives
        self._shown: dict[str, str] = {}  # the name people see, of each
        self._names = Names()  # of those
        self._last: _Table | None = None
        # Issues from before the first table: the first `keep` of each kind, and counts
        self._early: list[tuple[Any, ...]] = []
        self._early_counts: Counter[IssueKind] = Counter()

    def issue_log(self, name: str) -> IssueLog:
        """A log for the table `name`, for a reader that notes its own issues (CSV).
        Never raises."""
        return IssueLog(self._shown_name(name), self._keep, self._on_issue)

    def declare(
        self, name: str, line: int, fields: Sequence[Field], *, in_order: bool = True
    ) -> None:
        """Columns known before the rows (CREATE TABLE). `in_order` False: the rows
        hash the same in any order. Columns past MAX_COLUMNS are noted, and their
        values go to extra. Raises Refused past MAX_TABLES tables."""
        if self.is_passing:
            return
        table = self._table(name)
        if not in_order and not table.read.count:
            table.read = RowsHash(in_order=False)
        new = [each for each in fields if each.name not in table.columns]
        room = self._room(table)
        for declared in new[:room]:
            table.add_column(declared.name, line, declared)
            self.column_count += 1
        if past := [each.name for each in new[room:]]:
            fix = f"{len(past)} columns past {self._limit(table)}: their values go to extra"
            table.issues.add(IssueKind.HEADER, line, fix, ", ".join(past), [])

    def declare_clean(
        self, name: str, headers: Headers, issues: IssueLog, read: RowsHash
    ) -> None:
        """A table whose rows come as CleanRow: counted, hashed and noted by the reader.
        Of a table that goes on, they get what it has so far. Raises Refused past
        MAX_TABLES tables."""
        known = self._tables.get(name)
        if known:
            issues.counts = known.issues.counts
            issues.kept.clear()
            read.go_on(known.read.state())
        table = self._table(name)
        table.headers, table.issues, table.read = headers, issues, read
        if known:
            return
        for column in headers.fixed:
            declared = Field(name=column, type=DataType.TEXT, remote_type="text")
            table.put_column(column, column, declared)
            self.column_count += 1

    def note(
        self,
        kind: IssueKind,
        line: int,
        fix: str,
        before: str,
        after: Sequence[str | None] | None,
    ) -> None:
        """An issue of the last table a record went to, or of the first one to come.
        Never raises."""
        if self.is_passing:
            return
        if self._last is None:
            self._early_counts[kind] += 1
            if self._early_counts[kind] <= self._keep:
                self._early.append((kind, line, fix, before, after))
        else:
            self._last.issues.add(kind, line, fix, before, after)

    def add(self, record: Record | CleanRow) -> Row | None:
        """The row as it is kept; None when it is dropped (blank). Raises Refused past
        MAX_TABLES tables."""
        table = self._table(record.table)
        if isinstance(record, CleanRow):
            return table.row(record.line, record.values, record.extra)
        table.read.add(
            [
                # As text: to hash it, it may not be as deep as a file may have it
                [
                    _name(key),
                    to_text(value) if isinstance(value, list | dict) else value,
                ]
                for key, value in record.values.items()
            ]
        )
        done: Counter[tuple[IssueKind, str]] = Counter()
        values: list[str | None] = [None] * len(table.columns)
        rest: list[str] = []
        for key, value in record.values.items():
            text = to_text(value, trimmed=True)
            if text is not None:
                if isinstance(value, Twice):
                    done[IssueKind.REPEATED, "given more than once, all kept"] += 1
                text, fixes = clean_text(text, self.other)
                done.update(fixes)
            column = table.columns.get(key)
            if column is None:
                if not self._room(table):
                    if text is not None:
                        name = shown(_name(key))
                        rest.append(json.dumps({name: text}, ensure_ascii=False))
                    continue
                column = table.add_column(key, record.line, None)
                self.column_count += 1
                values.append(None)
            values[column.place] = text
            column.kinds[kind_of(value)] = None

        extra = record.extra or []
        if rest:
            fix = f"{len(rest)} keys past {self._limit(table)}, kept in extra"
            record.fixes.append((IssueKind.LONG, fix))
        if not any(value is not None for value in (*values, *extra, *rest)):
            table.issues.add(
                IssueKind.BLANK, record.line, "dropped", record.raw(), None
            )
            return None
        cleaned = []
        for value in extra:
            text, found = clean_text(value, self.other)
            cleaned.append(text or "")
            done.update(found)
        extra = cleaned + rest
        fixes = [
            (kind, fix if count == 1 else f"{fix} ({count} values)")
            for (kind, fix), count in done.items()
        ]
        for kind, fix in [*record.fixes, *fixes]:
            table.issues.add(kind, record.line, fix, record.raw(), [*values, *extra])
        return table.row(record.line, values, extra)

    def finish(self) -> list[TableSummary]:
        """A summary of every table. Raises Refused("there are no rows in it") when
        there is no table at all."""
        if not self._tables:
            raise Refused("there are no rows in it")
        return [table.summary() for table in self._tables.values()]

    @property
    def headers(self) -> dict[str, list[dict[str, Any]]]:
        """The columns of each table known so far: {table: [{"original", "fixed"}]}.
        Never raises."""
        return {table.name: table.headers.as_json() for table in self._tables.values()}

    @property
    def issues(self) -> list[Issue]:
        """The issues kept, of every table. Never raises."""
        return [issue for table in self._tables.values() for issue in table.issues.kept]

    def take_issues(self) -> list[Issue]:
        """Those kept, of every table, which are then let go. The counts stay, and so
        does the limit of those kept: an issue past it is still not kept. Never
        raises."""
        taken = self.issues
        for table in self._tables.values():
            table.issues.kept.clear()
        return taken

    def state(self) -> dict[str, Any]:
        """JSON of all that is needed to go on after the last row given. Never
        raises."""
        last = next(
            (key for key, table in self._tables.items() if table is self._last), None
        )
        return {
            "last": last,
            "tables": [table.state(key) for key, table in self._tables.items()],
        }

    def go_on(self, state: dict[str, Any]) -> None:
        """Go on from what state() gave, and only that: Stream checks it first."""
        for each in state["tables"]:
            table = _Table(each["name"], self._keep, self._on_issue)
            table.go_on(each)
            self._tables[each["key"]] = table
            self._shown[each["key"]] = each["name"]
            self._names.taken.add(each["name"])
            self.column_count += len(table.columns)
        if state["last"] is not None:
            self._last = self._tables[state["last"]]

    def _room(self, table: _Table) -> int:
        """Of new columns in `table`."""
        most = MAX_COLUMNS - len(table.columns)
        return max(0, min(most, MAX_ALL_COLUMNS - self.column_count))

    def _limit(self, table: _Table) -> str:
        """The one that `table` is at."""
        if len(table.columns) >= MAX_COLUMNS:
            return f"{MAX_COLUMNS:,} columns"
        return f"{MAX_ALL_COLUMNS:,} columns in the file"

    def _shown_name(self, name: str) -> str:
        """As people see it: two names may be shown as the same one."""
        kept = self._shown.get(name)
        if kept is None:
            kept = self._names.free(shown(name))
            self._shown[name] = kept
        return kept

    def _table(self, name: str) -> _Table:
        table = self._tables.get(name)
        if table is None:
            if len(self._tables) >= MAX_TABLES:
                raise Refused(f"it has more than {MAX_TABLES:,} tables")
            table = _Table(self._shown_name(name), self._keep, self._on_issue)
            self._tables[name] = table
        self._last = table
        for issue in self._early:
            table.issues.add(*issue)
        for kind, count in self._early_counts.items():
            table.issues.counts[kind.value] += max(0, count - self._keep)
        self._early.clear()
        self._early_counts.clear()
        return table


def flatten(value: dict[Hashable, Any]) -> dict[Hashable, Any]:
    """Nested dicts become tuple paths: {"a": {"b": 1}} is {("a", "b"): 1}. Lists stay
    lists, and an empty dict stays a value."""
    flat: dict[Hashable, Any] = {}

    def add(values: dict[Hashable, Any], path: tuple[Hashable, ...]) -> None:
        for key, inner in values.items():
            place = (*path, key)
            if isinstance(inner, dict) and inner and len(place) < MAX_DEPTH:
                add(inner, place)
            else:
                flat[place] = inner

    add(value, ())
    return flat


def to_text(value: Any, *, trimmed: bool = False) -> str | None:
    """A value as it is kept: every column is text. `trimmed`: the texts in a list or
    object without the spaces around them; clean_text() does a text alone."""
    if value is None or isinstance(value, str):
        return value
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int | Decimal):
        return str(value)
    return _as_json(value, trimmed=trimmed)


def kind_of(value: Any) -> str:
    """What a value is, as JSON names it. Anything else, a float too, is a list."""
    match value:
        case None:
            return "null"
        case str():
            return "string"
        case bool():
            return "boolean"
        case int():
            return "integer"
        case Decimal():
            return "number"
        case dict():
            return "object"
        case _:
            return "list"


class _Written(str):
    """Text that _as_json() has made already."""


def _as_json(value: Any, *, trimmed: bool) -> str:
    """As json.dumps() writes it, but numbers stay as they are (1.10). Without
    recursion: JSON may nest values deeper than Python can call."""
    parts: list[str] = []
    todo: list[Any] = [value]
    while todo:
        each = todo.pop()
        if isinstance(each, _Written):
            parts.append(each)
        elif isinstance(each, list | dict):
            is_dict = isinstance(each, dict)
            items = list(each.items() if isinstance(each, dict) else enumerate(each))
            parts.append("{" if is_dict else "[")
            todo.append(_Written("}" if is_dict else "]"))
            # The last first: what is taken last is written first
            for place in range(len(items) - 1, -1, -1):
                key, item = items[place]
                todo.append(trim(item) if trimmed and isinstance(item, str) else item)
                if is_dict:
                    todo.append(_Written(f"{json.dumps(key, ensure_ascii=False)}: "))
                if place:
                    todo.append(_Written(", "))
        elif isinstance(each, Decimal):
            parts.append(str(each))
        else:
            parts.append(json.dumps(each, ensure_ascii=False))
    return "".join(parts)


def _name(key: Hashable) -> str:
    return ".".join(key) if isinstance(key, tuple) else str(key)
