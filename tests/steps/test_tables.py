"""Steps of tables.py, with a reader made for tests: its files hold one record a line.

Each line of a ".records" file is JSON (a number with a point is a Decimal):

- {"table": "t", "values": {...}, "extra": [...], "fixes": [[kind, fix]],
  "flat": true}: a record; "table" is "t" when it isn't given, "flat" flattens the
  values, and {"$twice": [...]} is a Twice
- {"declare": "t", "fields": [{"name", "type", "remote_type", ...}], "in_order": false}
- {"note": [kind, fix, before]}: an issue of the file's text
- {"clean": "c", "headers": [...]}, then {"row": "c", "values": [...], "extra": [...],
  "issue": [kind, fix]}: rows the reader cleans and counts itself, as CSV's
- a line that starts with "#" is no record
"""

import json
import subprocess
import sys
import time
import tracemalloc
from collections.abc import Generator
from decimal import Decimal
from functools import partial
from pathlib import Path
from typing import Any

import pytest
from pytest_bdd import given, parsers, scenarios, then, when

from junk_reader import IssueKind, Refused, issues, read, tables
from junk_reader.fields import DataType, Field
from junk_reader.hashing import RowsHash
from junk_reader.headers import Headers
from junk_reader.issues import IssueLog
from junk_reader.readers.base import Reader, load_readers, reader
from junk_reader.records import CleanRow, Record, Twice
from junk_reader.tables import flatten

scenarios("tables")


def _value(value: dict[str, Any]) -> Any:
    return Twice(value["$twice"]) if set(value) == {"$twice"} else value


# The built-in readers first: they load only while no reader is registered
load_readers()


@reader("records")
class RecordsReader(Reader):
    label = "records for tests"
    extensions = (".records",)

    @classmethod
    def begins(cls, head: bytes) -> bool:
        return False

    def read(self) -> Generator[Record | CleanRow]:
        clean: dict[str, tuple[IssueLog, RowsHash]] = {}
        with self.source.open() as opened:
            for number, data in enumerate(opened.stream, 1):
                text = data.decode(errors="surrogateescape").rstrip("\r\n")
                if text and not text.startswith("#"):
                    yield from self._records(number, text, clean)

    def _records(
        self, number: int, text: str, clean: dict[str, tuple[IssueLog, RowsHash]]
    ) -> Generator[Record | CleanRow]:
        spec = json.loads(text, parse_float=Decimal, object_hook=_value)
        if "declare" in spec:
            fields = [
                Field(**{**each, "type": DataType(each["type"])})
                for each in spec["fields"]
            ]
            in_order = spec.get("in_order", True)
            self.tables.declare(spec["declare"], number, fields, in_order=in_order)
        elif "note" in spec:
            kind, fix, before = spec["note"]
            self.tables.note(IssueKind(kind), number, fix, before, [])
        elif "clean" in spec:
            headers = Headers()
            for each in spec["headers"]:
                headers.add(each)
            clean[spec["clean"]] = log, hashed = (
                self.tables.issue_log(spec["clean"]),
                RowsHash(),
            )
            self.tables.declare_clean(spec["clean"], headers, log, hashed)
        elif "row" in spec:
            log, hashed = clean[spec["row"]]
            hashed.add(spec["values"])
            if "issue" in spec:
                kind, fix = spec["issue"]
                log.add(IssueKind(kind), number, fix, text, spec["values"])
            yield CleanRow(spec["row"], number, spec["values"], spec.get("extra"))
        else:
            values = spec["values"]
            yield Record(
                table=spec.get("table", "t"),
                line=number,
                values=flatten(values) if spec.get("flat") else values,
                raw=lambda: text,
                fixes=[(IssueKind(kind), fix) for kind, fix in spec.get("fixes", [])],
                extra=spec.get("extra"),
            )


def taken(reading: Any, **options: Any) -> None:
    """Read as the shared steps read, keeping each Row whole too."""
    reading.whole = []
    try:
        with read(reading.path, **options) as stream:
            reading.stream = stream
            for row in stream:
                reading.whole.append(row)
                reading.rows.setdefault(row.table, []).append(
                    {"_line": row.line, **row.values}
                )
                reading.extras.setdefault(row.table, []).append(row.extra)
    except Refused as error:
        reading.error = error


@given(parsers.parse("tables have at most {count:d} columns"))
def at_most_columns(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(tables, "MAX_COLUMNS", count)


@given(parsers.parse("objects are made columns {count:d} deep at most"))
def at_most_deep(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(tables, "MAX_DEPTH", count)


@when("its rows are taken")
def rows_are_taken(reading: Any) -> None:
    taken(reading)


@when(parsers.parse("its rows are taken with {options}"))
def rows_are_taken_with(reading: Any, options: str) -> None:
    taken(reading, **json.loads(options))


@when("its rows are taken telling each issue")
def rows_are_taken_telling(reading: Any) -> None:
    reading.told = []
    taken(reading, keep=2, on_issue=reading.told.append)


@then(parsers.parse('the keys of "{table}" are {keys}'))
def keys_are(reading: Any, table: str, keys: str) -> None:
    assert reading.error is None, reading.error
    assert [[*row] for row in reading.rows[table]] == json.loads(keys)


@then(parsers.parse('the extras of "{table}" are {extras}'))
def extras_are(reading: Any, table: str, extras: str) -> None:
    assert reading.error is None, reading.error
    got = [None if each is None else [*each] for each in reading.extras[table]]
    assert got == json.loads(extras)


@then(parsers.parse("the issues are {issues}"))
def issues_are(reading: Any, issues: str) -> None:
    assert reading.error is None, reading.error
    got = [
        [each.table, each.kind.value, each.line, each.fix]
        for each in reading.stream.issues
    ]
    assert got == json.loads(issues)


@then(parsers.parse("an issue on line {line:d} was {before} and is {after}"))
def issue_on_line(reading: Any, line: int, before: str, after: str) -> None:
    expected = json.loads(after)
    issue = (json.loads(before), None if expected is None else tuple(expected))
    on_line = [each for each in reading.stream.issues if each.line == line]
    assert issue in [(each.before, each.after) for each in on_line]
    assert all(each.dropped is (each.after is None) for each in on_line)


@then(parsers.parse('the columns of "{table}" are {columns}'))
def columns_are(reading: Any, table: str, columns: str) -> None:
    assert reading.error is None, reading.error
    (summary,) = [each for each in reading.stream.tables if each.name == table]
    got = [
        [
            each.name,
            each.original,
            each.type.value,
            [*each.remote_types],
            each.nullable,
            each.primary_key,
        ]
        for each in summary.columns
    ]
    assert got == json.loads(columns)


@then(parsers.parse('"{table}" read {came:d} rows and kept {kept:d}'))
def rows_read_and_kept(reading: Any, table: str, came: int, kept: int) -> None:
    assert reading.error is None, reading.error
    (summary,) = [each for each in reading.stream.tables if each.name == table]
    assert (summary.rows_read, summary.rows_kept) == (came, kept)


@then(parsers.parse("rows {one:d} and {other:d} hash {how}"))
def rows_hash(reading: Any, one: int, other: int, how: str) -> None:
    hashes = [row.sha256 for row in reading.whole]
    assert all(len(each) == 64 for each in hashes)
    assert (hashes[one - 1] == hashes[other - 1]) is (how == "the same")


@then(parsers.parse('the tables "{one}" and "{other}" hash {how}'))
def tables_hash(reading: Any, one: str, other: str, how: str) -> None:
    hashes = {each.name: each.sha256 for each in reading.stream.tables}
    assert (hashes[one] == hashes[other]) is (how == "the same")


@then(parsers.parse("{count:d} issues are kept and {told:d} told"))
def issues_kept_and_told(reading: Any, count: int, told: int) -> None:
    assert len(reading.stream.issues) == count
    assert len(reading.told) == told
    assert reading.told == reading.stream.issues


@then(parsers.parse("the headers are {headers}"))
def headers_are(reading: Any, headers: str) -> None:
    assert reading.stream.headers == json.loads(headers)


def test_flatten_keeps_lists_and_empty_objects() -> None:
    nested = {"a": {"b": {"c": 1}, "d": []}, "e": {}}
    assert flatten(nested) == {("a", "b", "c"): 1, ("a", "d"): [], ("e",): {}}


def test_the_test_reader_is_found(tmp_path: Path) -> None:
    path = tmp_path / "x.records"
    path.write_bytes(b'{"values": {"a": 1}}\n')
    with read(path) as stream:
        assert [row.values for row in stream] == [{"a": "1"}]
        assert stream.reader.name == "records"


@given(parsers.parse("Python's recursion limit is {limit:d}"))
def recursion_limit(request: pytest.FixtureRequest, limit: int) -> None:
    request.addfinalizer(partial(sys.setrecursionlimit, sys.getrecursionlimit()))
    sys.setrecursionlimit(limit)


@then("importing junk_reader leaves Python's recursion limit as it is")
def limit_left_alone() -> None:
    code = "import sys; a = sys.getrecursionlimit(); import junk_reader; "
    code += "assert sys.getrecursionlimit() == a"
    subprocess.run([sys.executable, "-c", code], check=True)


@given(parsers.parse("files have at most {count:d} tables"))
def at_most_tables(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(tables, "MAX_TABLES", count)


@given(parsers.parse("names are shown cut to {count:d} characters"))
def shown_cut(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(issues, "MOST_CHARS", count)


@given(
    parsers.parse('a file "{name}" of {count:d} tables named "x" * {size:d} + a number')
)
def many_tables(tmp_path: Path, reading: Any, name: str, count: int, size: int) -> None:
    lines = (
        json.dumps({"table": "x" * size + str(number), "values": {"a": 1}})
        for number in range(count)
    )
    reading.path = tmp_path / name
    reading.path.write_bytes(("\n".join(lines) + "\n").encode())


@given(
    parsers.parse(
        'a file "{name}" of {count:d} notes of {size:d} characters, then a row'
    )
)
def many_notes(tmp_path: Path, reading: Any, name: str, count: int, size: int) -> None:
    note = json.dumps({"note": ["broken", "read on", "y" * size]})
    text = f"{note}\n" * count + '{"values": {"a": 1}}\n'
    reading.path = tmp_path / name
    reading.path.write_bytes(text.encode())


@when(parsers.parse("it is read in less than {seconds:d} seconds"))
def read_in_seconds(reading: Any, seconds: int) -> None:
    start = time.monotonic()
    taken(reading)
    assert time.monotonic() - start < seconds


@when(parsers.parse("it is read with {options} in less than {megabytes:d} MB"))
def read_in_megabytes(reading: Any, options: str, megabytes: int) -> None:
    tracemalloc.start()
    try:
        taken(reading, **json.loads(options))
        peak = tracemalloc.get_traced_memory()[1]
    finally:
        tracemalloc.stop()
    assert peak < megabytes << 20, f"{peak >> 20} MB"


@then(parsers.parse('the tables are named "x" * {size:d}, then with _2 to _{last:d}'))
def tables_named(reading: Any, size: int, last: int) -> None:
    assert reading.error is None, reading.error
    names = [each.name for each in reading.stream.tables]
    assert names == ["x" * size] + [f"{'x' * size}_{n}" for n in range(2, last + 1)]


@then(parsers.parse("{count:d} issues are kept"))
def issues_kept(reading: Any, count: int) -> None:
    assert len(reading.stream.issues) == count


def _deep(depth: int) -> tuple[str, str]:
    return "[" * depth + '"{}"' + "]" * depth, '{"k": ' * depth + "1" + "}" * depth


@given(parsers.parse('a file "{name}" of a list and an object, each {depth:d} deep'))
def deep_values(tmp_path: Path, reading: Any, name: str, depth: int) -> None:
    listed, nested = _deep(depth)
    reading.depth = depth
    reading.path = tmp_path / name
    reading.path.write_bytes(
        f'{{"values": {{"a": {listed.format(" x ")}, "o": {nested}}}}}\n'.encode()
    )


@then("the list and the object are kept as their JSON, texts trimmed")
def deep_kept(reading: Any) -> None:
    assert reading.error is None, reading.error
    listed, nested = _deep(reading.depth)
    assert reading.rows["t"] == [{"_line": 1, "a": listed.format("x"), "o": nested}]
