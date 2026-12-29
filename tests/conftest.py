"""Steps every feature shares: a file, reading it, and what came out.

A file's text is given as a docstring, or exactly as a Python literal (str or bytes)
when line endings and bytes matter. Options and expected values are JSON.
"""

import ast
import gzip
import importlib
import json
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest
from pytest_bdd import given, parsers, then, when

from junk_reader import Issue, IssueKind, Refused, TableSummary, read

# Reads a file in a process of its own, to measure all of its memory: also what C code
# and the regex engine take, which tracemalloc doesn't see.
_IN_A_PROCESS = """
import json, resource, sys
import junk_reader
rows, out = {}, {"error": None}
try:
    with junk_reader.read(sys.argv[1], **json.loads(sys.argv[2])) as stream:
        for row in stream:
            if len(rows.setdefault(row.table, [])) < 100:
                values = {k: v and v[:100] for k, v in row.values.items()}
                rows[row.table].append({"_line": row.line, **values})
        tables = stream.tables
    out["tables"] = [
        [t.name[:100], t.rows_read, t.rows_kept, t.issues, t.sha256] for t in tables
    ]
    out["issues"] = [
        [i.table[:100], i.kind, i.line, i.fix[:300], i.before[:300], i.after is None]
        for i in stream.issues
    ]
except junk_reader.Refused as error:
    out["error"] = str(error)
if sys.platform == "darwin":
    out["peak"] = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
else:
    # Linux keeps ru_maxrss across exec, so it holds the parent's; VmHWM starts anew
    with open("/proc/self/status", encoding="ascii") as status:
        kb = next(line for line in status if line.startswith("VmHWM:")).split()[1]
    out["peak"] = int(kb) * 1024
out["rows"] = rows
print(json.dumps(out))
"""


class Reading:
    """What one reading gave."""

    def __init__(self) -> None:
        self.path: Path | None = None
        self.rows: dict[str, list[dict[str, Any]]] = {}
        self.extras: dict[str, list[tuple[str, ...] | None]] = {}
        self.stream: Any = None
        self.error: Exception | None = None
        self.peak = 0  # bytes of memory a process of its own took at most


@pytest.fixture
def reading() -> Reading:
    return Reading()


def write(path: Path, content: str | bytes) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(content, str):
        content = content.encode()
    path.write_bytes(content)
    return path


@given(parsers.parse('a file "{name}" with:'), target_fixture="file")
def file_with_text(tmp_path: Path, reading: Reading, name: str, docstring: str) -> Path:
    reading.path = write(tmp_path / name, docstring + "\n")
    return reading.path


@given(parsers.parse('a file "{name}" holding {literal}'), target_fixture="file")
def file_holding(tmp_path: Path, reading: Reading, name: str, literal: str) -> Path:
    reading.path = write(tmp_path / name, ast.literal_eval(literal))
    return reading.path


def read_into(reading: Reading, **options: Any) -> None:
    assert reading.path is not None, "no file was given"
    reading.error = None
    try:
        with read(reading.path, **options) as stream:
            for row in stream:
                values = {"_line": row.line, **row.values}
                reading.rows.setdefault(row.table, []).append(values)
                reading.extras.setdefault(row.table, []).append(row.extra)
            reading.stream = stream
            stream.tables  # noqa: B018 - finishing may refuse an empty file
    except Refused as error:
        reading.error = error


@when("it is read")
def it_is_read(reading: Reading) -> None:
    read_into(reading)


@when(parsers.parse("it is read with {options}"))
def it_is_read_with(reading: Reading, options: str) -> None:
    read_into(reading, **json.loads(options))


def no_error(reading: Reading) -> None:
    if reading.error is not None:
        raise AssertionError(f"refused: {reading.error}")


@then(parsers.parse('the column "{column}" of "{table}" is {values}'))
def column_is(reading: Reading, column: str, table: str, values: str) -> None:
    no_error(reading)
    rows = reading.rows.get(table, [])
    assert [row.get(column) for row in rows] == json.loads(values)


@then(parsers.parse('the rows of "{table}" are {rows}'))
def rows_are(reading: Reading, table: str, rows: str) -> None:
    no_error(reading)
    got = [
        {key: value for key, value in row.items() if value is not None}
        for row in reading.rows.get(table, [])
    ]
    assert got == json.loads(rows)


@then(parsers.parse("the tables are {names}"))
def tables_are(reading: Reading, names: str) -> None:
    no_error(reading)
    assert [table.name for table in reading.stream.tables] == json.loads(names)


@then(parsers.parse('the issue counts of "{table}" are {counts}'))
def issue_counts_are(reading: Reading, table: str, counts: str) -> None:
    no_error(reading)
    summary = next(each for each in reading.stream.tables if each.name == table)
    assert summary.issues == json.loads(counts)


@then("there are no issues")
def no_issues(reading: Reading) -> None:
    no_error(reading)
    assert all(not table.issues for table in reading.stream.tables)
    assert reading.stream.issues == []


@then(parsers.parse('found "{key}" is {value}'))
def found_is(reading: Reading, key: str, value: str) -> None:
    no_error(reading)
    assert reading.stream.found[key] == json.loads(value)


@then(parsers.parse("reading it with {options} is a TypeError"))
def type_error(reading: Reading, options: str) -> None:
    with pytest.raises(TypeError):
        read(reading.path, **json.loads(options))


@then(parsers.parse('reading is refused with "{text}"'))
def refused_with(reading: Reading, text: str) -> None:
    assert reading.error is not None, "it was not refused"
    assert text in str(reading.error)


@then("reading was not refused")
def not_refused(reading: Reading) -> None:
    assert reading.error is None, reading.error


@then(parsers.parse("the reason has at most {count:d} characters"))
def reason_is_short(reading: Reading, count: int) -> None:
    assert reading.error is not None, "it was not refused"
    assert len(str(reading.error)) <= count


@given(parsers.parse('a file "{name}" gzipped from {expression}'))
def file_gzipped(tmp_path: Path, reading: Reading, name: str, expression: str) -> None:
    """Text too long to write out, as a Python expression, packed small."""
    text = eval(expression, {"__builtins__": {}}, {"range": range, "str": str})
    data = text.encode() if isinstance(text, str) else text
    reading.path = write(tmp_path / name, gzip.compress(data, 9))


@when("it is read in a process of its own")
def read_in_a_process(reading: Reading) -> None:
    run_in_a_process(reading, {})


@when(parsers.parse("it is read in a process of its own with {options}"))
def read_in_a_process_with(reading: Reading, options: str) -> None:
    run_in_a_process(reading, json.loads(options))


def run_in_a_process(reading: Reading, options: dict[str, Any]) -> None:
    if sys.platform == "win32":
        pytest.skip("Windows has no peak memory of a process to read")
    assert reading.path is not None, "no file was given"
    done = subprocess.run(
        [sys.executable, "-c", _IN_A_PROCESS, str(reading.path), json.dumps(options)],
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        timeout=300,
        check=False,
    )
    assert done.returncode == 0, done.stderr[-3000:]
    out = json.loads(done.stdout)
    reading.peak = out["peak"]
    reading.rows = out["rows"]
    if out["error"] is not None:
        reading.error = Refused(out["error"])
        return
    tables = [
        TableSummary(name, (), came, kept, issues, sha)
        for name, came, kept, issues, sha in out["tables"]
    ]
    issues = [
        Issue(table, IssueKind(kind), line, fix, before, None if dropped else ())
        for table, kind, line, fix, before, dropped in out["issues"]
    ]
    reading.stream = SimpleNamespace(tables=tables, issues=issues, found={})


@then(parsers.parse("that process took at most {megabytes:d} MB"))
def process_took(reading: Reading, megabytes: int) -> None:
    assert reading.peak <= megabytes << 20, f"{reading.peak >> 20} MB"


@given(parsers.parse("the limit {name} is {value:d}"))
def limit_is(monkeypatch: pytest.MonkeyPatch, name: str, value: int) -> None:
    """A limit of junk_reader made small, by its module and name."""
    module, _, attribute = name.rpartition(".")
    monkeypatch.setattr(
        importlib.import_module(f"junk_reader.{module}"), attribute, value
    )
