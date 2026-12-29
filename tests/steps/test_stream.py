"""Steps of stream.py, with a reader made for tests: its files hold one record a line.

Each line of a ".rows" file is the JSON of a record's values in table "t", or else:

- "!note": an issue of the file's text
- a line that starts with "#": no record; "#rows" first tells the reader by content

Its option `places` says what place() gives: "again" ({}), "exact" (the line), "none".
"""

import ast
import copy
import dataclasses
import enum
import errno
import gzip
import importlib
import importlib.metadata
import inspect
import json
import random
import tempfile
import threading
import time
import zipfile
from collections.abc import Generator
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any
from unittest import mock

import hypothesis.strategies as st
import pytest
from hypothesis import HealthCheck, settings
from hypothesis import given as holds
from pytest_bdd import given, parsers, scenarios, then, when

import junk_reader
from junk_reader import PLACE_VERSION, IssueKind, Refused, read, read_all
from junk_reader.readers.base import Reader, load_readers, reader
from junk_reader.records import Record
from junk_reader.source import Source
from junk_reader.tables import Tables

scenarios("stream")

CLOSED: list[str] = []  # the files the reader closed, as it closes them

# The built-in readers first: they load only while no reader is registered
load_readers()


@reader("rows")
class RowsReader(Reader):
    label = "rows for tests"
    extensions = (".rows",)

    def __init__(
        self, source: Source, tables: Tables, *, places: str = "again", **common: Any
    ) -> None:
        super().__init__(source, tables, **common)
        self.places = places
        self._line = 0

    @classmethod
    def begins(cls, head: bytes) -> bool:
        return head.startswith(b"#rows")

    def place(self) -> dict[str, Any] | None:
        match self.places:
            case "exact":
                return {"line": self._line}
            case "none":
                return None
            case _:
                return {}

    def read(self) -> Generator[Record]:
        after = (self.resume_from or {}).get("line", 0)
        try:
            with self.source.open() as opened:
                for number, data in enumerate(opened.stream, 1):
                    text = data.decode().rstrip("\r\n")
                    self._line = number
                    if number <= after or not text or text.startswith("#"):
                        continue
                    if text == "!note":
                        self.tables.note(IssueKind.BROKEN, number, "read on", text, [])
                        continue
                    values = json.loads(text)
                    yield Record(self.table, number, values, lambda text=text: text)
        finally:
            CLOSED.append(self.source.path.name)


@reader("listed")
class ListedReader(Reader):
    """A reader whose read() gives a list, not a generator."""

    label = "a list for tests"
    extensions = (".listed",)

    @classmethod
    def begins(cls, head: bytes) -> bool:
        return False

    def read(self) -> Any:
        return [Record(self.table, 1, {"a": "1"}, lambda: "a")]


def rows_of(stream: Any) -> list[tuple[str, int, dict[str, Any]]]:
    return [(row.table, row.line, row.values) for row in stream]


@given(parsers.parse('a gzipped file "{name}" with:'))
def gzipped_file(tmp_path: Path, reading: Any, name: str, docstring: str) -> None:
    reading.path = tmp_path / name
    reading.path.write_bytes(gzip.compress(f"{docstring}\n".encode()))


@given(parsers.parse('a zip file "{name}" holding {members}'))
def zip_file(tmp_path: Path, reading: Any, name: str, members: str) -> None:
    reading.path = tmp_path / name
    with zipfile.ZipFile(reading.path, "w") as packed:
        for member, text in json.loads(members).items():
            packed.writestr(member, text)


@when(parsers.parse("{count:d} rows are read and its place is kept"))
def place_is_kept(reading: Any, count: int) -> None:
    with read(reading.path, **reading.options) as stream:
        reading.first = [next(iter(stream)) for _ in range(count)]
        place = stream.place()
    # As a caller keeps it
    reading.place = None if place is None else json.loads(json.dumps(place))


@given(parsers.parse("the reader's options {options}"))
@when(parsers.parse("the reader's options {options}"))
def with_options(reading: Any, options: str) -> None:
    reading.options = json.loads(options)


@pytest.fixture(autouse=True)
def no_options(reading: Any) -> None:
    reading.options = {}


@when("the place is of another version")
def another_version(reading: Any) -> None:
    reading.place["version"] = 0


@then(parsers.parse('reading on from a place without "{key}" is a TypeError'))
def place_without_key(reading: Any, key: str) -> None:
    del reading.place[key]
    with pytest.raises(TypeError, match="resume_from needs the keys"):
        read(reading.path, resume_from=reading.place, **reading.options)


@then(parsers.parse("reading on from it changed as {change} is a TypeError"))
def forged_place(reading: Any, change: str) -> None:
    """Changed, with its check made again: a forged place."""
    place = copy.deepcopy(reading.place)
    *path, key = change.split(" = ", maxsplit=1)[0].split(".")
    held = place
    for each in path:
        held = held[int(each) if isinstance(held, list) else each]
    held[int(key) if isinstance(held, list) else key] = json.loads(
        change.split(" = ")[1]
    )
    with read(reading.path, **reading.options) as stream:
        place.pop("check")
        start = stream._head[: place["start"]]
        place["check"] = stream._check(place, start)
    with (
        pytest.raises(TypeError, match="resume_from is not what place"),
        read(reading.path, resume_from=place, **reading.options) as stream,
    ):
        list(stream)


@given(parsers.parse('a file "{name}" of {size:d} random bytes'))
def random_file(tmp_path: Path, reading: Any, name: str, size: int) -> None:
    reading.path = tmp_path / name
    reading.path.write_bytes(random.Random(5).randbytes(size))


@when("the file now holds:")
def file_now_holds(reading: Any, docstring: str) -> None:
    reading.path.write_bytes(f"{docstring}\n".encode())


@when("it is read on from there")
def read_on(reading: Any) -> None:
    try:
        with read(reading.path, resume_from=reading.place, **reading.options) as stream:
            reading.rest = list(stream)
            reading.stream = stream
    except Refused as error:
        reading.error = error


@then("the rows read in two parts are those read at once, and so are the tables")
def two_parts_are_one(reading: Any) -> None:
    assert reading.error is None, reading.error
    with read(reading.path, **reading.options) as stream:
        whole = list(stream)
    assert [*reading.first, *reading.rest] == whole
    assert reading.stream.tables == stream.tables


@then(parsers.parse("the rows read on from there are on lines {lines}"))
def rows_read_on(reading: Any, lines: str) -> None:
    assert reading.error is None, reading.error
    assert [row.line for row in reading.rest] == json.loads(lines)


@then("the place is None")
def place_is_none(reading: Any) -> None:
    assert reading.place is None


@then(parsers.parse('the reader is "{name}"'))
def reader_is(reading: Any, name: str) -> None:
    assert reading.error is None, reading.error
    assert reading.stream.reader.name == name


@then(parsers.parse("it was packed as {compression} and its member is {member}"))
def packed_as(reading: Any, compression: str, member: str) -> None:
    assert reading.error is None, reading.error
    assert reading.stream.compression == json.loads(compression)
    assert reading.stream.member == json.loads(member)


@then(parsers.parse('iterating it to its end is refused with "{text}"'))
def refused_at_the_end(reading: Any, text: str) -> None:
    stream = read(reading.path)
    with stream, pytest.raises(Refused, match=text):
        list(stream)


@when(parsers.parse("{count:d} row is taken and the stream is closed"))
def taken_and_closed(reading: Any, count: int) -> None:
    CLOSED.clear()
    with read(reading.path) as stream:
        reading.first = [next(iter(stream)) for _ in range(count)]
        reading.so_far = [table.name for table in stream.tables]
        assert CLOSED == []


@then(parsers.parse("the reader closed the file, with the tables so far {names}"))
def reader_closed(reading: Any, names: str) -> None:
    assert [reading.path.name] == CLOSED
    assert reading.so_far == json.loads(names)


def together(tmp_path: Path, reading: Any, *, telling: bool) -> None:
    reading.given, reading.done, reading.refused = [], [], []

    def refused(path: Path, error: Exception) -> None:
        reading.refused.append([path.name, str(error)])

    try:
        for path, row in read_all(
            sorted(tmp_path.iterdir()),
            on_done=lambda stream: reading.done.append(stream.source.path.name),
            on_refused=refused if telling else None,
        ):
            reading.given.append([path.name, row.line])
    except Refused as error:
        reading.error = error


@when("all files are read together")
def all_together(tmp_path: Path, reading: Any) -> None:
    together(tmp_path, reading, telling=True)


@when("all files are read together, a refused one raising")
def all_together_raising(tmp_path: Path, reading: Any) -> None:
    together(tmp_path, reading, telling=False)


@then(parsers.parse("the files and lines given are {given}"))
def given_are(reading: Any, given: str) -> None:
    assert reading.given == json.loads(given)


@then(parsers.parse("the files done are {done}"))
def done_are(reading: Any, done: str) -> None:
    assert reading.done == json.loads(done)


@then(parsers.parse("the files refused are {refused}"))
def refused_are(reading: Any, refused: str) -> None:
    assert reading.refused == json.loads(refused)


@then(parsers.parse('"{table}" read {came:d} rows and kept {kept:d}'))
def rows_read_and_kept(reading: Any, table: str, came: int, kept: int) -> None:
    assert reading.error is None, reading.error
    (summary,) = [each for each in reading.stream.tables if each.name == table]
    assert (summary.rows_read, summary.rows_kept) == (came, kept)


@then("it went on from the place")
def went_on(reading: Any) -> None:
    assert reading.error is None, reading.error
    assert reading.stream.goes_on


@then("it did not go on from the place, which is of a version that isn't PLACE_VERSION")
def did_not_go_on(reading: Any) -> None:
    assert reading.error is None, reading.error
    assert not reading.stream.goes_on
    assert reading.place["version"] != PLACE_VERSION


@then(parsers.parse("the stream {state} cut"))
def stream_cut(reading: Any, state: str) -> None:
    assert reading.error is None, reading.error
    assert reading.stream.is_cut is (state == "is")


class _Broken:
    """An entry point whose module fails as it is loaded."""

    name, value = "broken", "broken_package.reader:Reader"

    def __init__(self, error: BaseException) -> None:
        self.error = error

    def load(self) -> None:
        raise self.error


@given(parsers.parse("a reader of another package that fails to load with {error}"))
def failing_plugins(monkeypatch: pytest.MonkeyPatch, error: str) -> None:
    raised = eval(error, {"errno": errno})
    monkeypatch.setattr("junk_reader.readers.base._loaded", False)
    monkeypatch.setattr(
        "junk_reader.readers.base.entry_points", lambda group: [_Broken(raised)]
    )


@then(parsers.parse('loading the readers warns "{text}", and the others are there'))
def warns_and_loads(text: str) -> None:
    with pytest.warns(RuntimeWarning, match=text):
        assert {"csv", "json", "xml", "sql", "rows"} <= set(load_readers())


@then(parsers.parse("loading the readers fails each time with {kind}"))
def fails_each_time(kind: str) -> None:
    for _ in range(2):
        with pytest.raises(eval(kind)):
            load_readers()


@then("once they load, every reader is there")
def all_there(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("junk_reader.readers.base.entry_points", lambda group: [])
    assert {"csv", "json", "xml", "sql", "rows"} <= set(load_readers())


@then(
    parsers.parse(
        '"{name}" is a module, with the decorator and the base class of the package'
    )
)
def module_not_hidden(name: str) -> None:
    module = importlib.import_module(name)
    assert inspect.ismodule(module)
    assert module.reader is junk_reader.reader
    assert module.Reader is junk_reader.Reader
    with mock.patch(f"{name}.HEAD_BYTES", 1):
        assert module.HEAD_BYTES == 1


@then("junk_reader.__version__ is the version of the installed package")
def version_installed() -> None:
    assert junk_reader.__version__ == importlib.metadata.version("junk-reader")


@then("every public name of junk_reader is in __all__, and __all__ has no other")
def all_complete() -> None:
    public = {
        name
        for name, value in vars(junk_reader).items()
        if not name.startswith("_") and not inspect.ismodule(value)
    }
    assert public == set(junk_reader.__all__)


@then("every name in __all__ is told of in the package's docstring")
def all_told() -> None:
    told = junk_reader.__doc__ or ""
    assert [name for name in junk_reader.__all__ if name not in told] == []


@then("every attribute of Stream has a docstring of its own")
def stream_attributes_documented() -> None:
    [cls] = ast.parse(inspect.getsource(junk_reader.Stream)).body
    assert isinstance(cls, ast.ClassDef)
    body = cls.body
    attributes = [
        each.target.id
        for each, after in zip(body, [*body[1:], None], strict=True)
        if isinstance(each, ast.AnnAssign) and isinstance(each.target, ast.Name)
        if not (
            isinstance(after, ast.Expr)
            and isinstance(after.value, ast.Constant)
            and isinstance(after.value.value, str)
        )
    ]
    assert attributes == []


@when(parsers.parse("it is read with {options}, its issues taken after each row"))
def issues_taken(reading: Any, options: str) -> None:
    reading.taken = []
    with read(reading.path, **json.loads(options)) as stream:
        for _row in stream:
            reading.taken.append(
                [[each.line, each.kind.value] for each in stream.take_issues()]
            )
        reading.stream = stream


@then(parsers.parse("the issues taken are {taken}"))
def taken_are(reading: Any, taken: str) -> None:
    assert reading.taken == json.loads(taken)


@then("there are no issues left")
def none_left(reading: Any) -> None:
    assert reading.stream.issues == []


@when(parsers.parse("the file now holds {literal}"))
def file_now_holds_literal(reading: Any, literal: str) -> None:
    reading.path.write_bytes(_literal(literal).encode())


def _literal(written: str) -> Any:
    """A Python literal, where "x" * 3 and "a" + "b" may be written too."""
    node = ast.parse(written, mode="eval").body
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add | ast.Mult):
        left, right = (
            _literal(ast.unparse(node.left)),
            _literal(ast.unparse(node.right)),
        )
        return left + right if isinstance(node.op, ast.Add) else left * right
    return ast.literal_eval(node)


@given(parsers.parse('a file "{name}" holding {literal}'), target_fixture="file")
def file_holding(tmp_path: Path, reading: Any, name: str, literal: str) -> Path:
    reading.path = tmp_path / name
    reading.path.write_bytes(_literal(literal).encode())
    return reading.path


@when(parsers.parse("the place is changed: {change}"))
def place_changed(reading: Any, change: str) -> None:
    reading.place.update(json.loads(change))


@when(parsers.parse("the place counts records with a number of {digits:d} digits"))
def place_long_number(reading: Any, digits: int) -> None:
    reading.place["records"] = 10 ** (digits - 1)


@when(parsers.parse("the reader's part of the place is nested {depth:d} deep"))
def place_nested(reading: Any, depth: int) -> None:
    nested: Any = {}
    for _ in range(depth):
        nested = {"x": nested}
    reading.place["reader"] = nested


# Readers loaded by many threads


@given("a reader of another package that takes a while to load")
def slow_plugin(monkeypatch: pytest.MonkeyPatch) -> None:
    module = importlib.import_module("junk_reader.readers.base")

    class Slow:
        def load(self) -> None:
            time.sleep(0.3)

            @reader("late")
            class Late(RowsReader):
                extensions = (".late",)

    monkeypatch.setattr(module, "READERS", dict(module.READERS))
    monkeypatch.setattr(module, "_loaded", False)
    monkeypatch.setattr(module, "entry_points", lambda group: [Slow()])


@when(parsers.parse("{count:d} threads load the readers at once"))
def threads_load(reading: Any, count: int) -> None:
    reading.loaded = []

    def load() -> None:
        reading.loaded.append(set(load_readers()))

    threads = [threading.Thread(target=load) for _ in range(count)]
    for thread in threads:
        thread.start()
        time.sleep(0.05)
    for thread in threads:
        thread.join()


@then("each thread has every reader, that one too")
def each_has_all(reading: Any) -> None:
    assert len(reading.loaded) == 4
    for each in reading.loaded:
        assert {"csv", "json", "xml", "sql", "rows", "late"} <= each


# Streams read in parallel


@given("files of every kind")
def every_kind(tmp_path: Path, reading: Any) -> None:
    people = "".join(f"{n},José {n},Köln\n" for n in range(2000))
    (tmp_path / "a.csv").write_bytes(f"id,name,city\n{people}".encode("cp1252"))
    (tmp_path / "b.csv").write_bytes(
        f"id;name;city\n{people}".replace(",", ";").encode()
    )
    records = (json.dumps({"id": n, "a": {"b": [n, " x "]}}) for n in range(2000))
    (tmp_path / "c.ndjson").write_bytes(("\n".join(records) + "\nbroken\n").encode())
    users = "".join(f"<u><id>{n}</id><n>é{n}</n></u>" for n in range(2000))
    (tmp_path / "d.xml").write_bytes(f"<r>{users}</r>".encode())
    values = ", ".join(f"({n}, 'é{n}')" for n in range(2000))
    sql = f"CREATE TABLE t (id int, n text);\nINSERT INTO t VALUES {values};\n"
    (tmp_path / "e.sql").write_bytes(sql.encode())
    reading.files = sorted(tmp_path.iterdir())


def _all_of(path: Path) -> tuple[Any, ...]:
    with read(path) as stream:
        rows = [
            (row.table, row.line, row.values, row.extra, row.sha256) for row in stream
        ]
    return rows, stream.tables, stream.issues, stream.found


@when(parsers.parse("they are read by {count:d} threads at once, {times:d} times each"))
def read_in_threads(reading: Any, count: int, times: int) -> None:
    with ThreadPoolExecutor(count) as threads:
        reading.parallel = list(threads.map(_all_of, reading.files * times))


@then("each reading is as the reading of that file alone")
def as_alone(reading: Any) -> None:
    alone = {path: _all_of(path) for path in reading.files}
    times = len(reading.parallel) // len(reading.files)
    assert reading.parallel == [alone[path] for path in reading.files * times]


# The public API


@then("every public name and method has a docstring and type hints")
def all_documented() -> None:
    missing = []
    for name in sorted(set(junk_reader.__all__) - {"PLACE_VERSION"}):
        thing = getattr(junk_reader, name)
        if not (thing.__doc__ or "").strip():
            missing.append(name)
        if not inspect.isclass(thing):
            missing += _undocumented(name, thing)
            continue
        if issubclass(thing, enum.Enum):
            continue
        for key, each in vars(thing).items():
            is_made = key == "__init__" and dataclasses.is_dataclass(thing)
            if (key.startswith("_") and key not in _DUNDERS) or is_made:
                continue
            member = each.fget if isinstance(each, property) else each
            member = getattr(member, "__func__", member)
            if inspect.isfunction(member):
                missing += _undocumented(f"{name}.{key}", member)
    assert missing == []


_DUNDERS = {"__init__", "__iter__", "__enter__", "__exit__"}


def _undocumented(name: str, thing: Any) -> list[str]:
    if not inspect.isfunction(thing):
        return []  # READERS
    found = []
    if not (thing.__doc__ or "").strip():
        found.append(f"{name}: no docstring")
    signature = inspect.signature(thing)
    hints = [*signature.parameters.values()][1 if "." in name else 0 :]
    if signature.return_annotation is inspect.Signature.empty or any(
        each.annotation is inspect.Parameter.empty for each in hints
    ):
        found.append(f"{name}: no type hints")
    return found


# Many files as one stream


@when("all files are read together, and a Refused is thrown in at the first row")
def thrown_in(tmp_path: Path, reading: Any) -> None:
    CLOSED.clear()
    reading.refused = []
    rows = read_all(
        sorted(tmp_path.iterdir()),
        on_refused=lambda path, error: reading.refused.append([path.name, str(error)]),
    )
    next(rows)
    try:
        rows.throw(Refused("by the caller"))
    except Refused as error:
        reading.error = error


@then("the Refused comes back out")
def comes_back(reading: Any) -> None:
    assert str(reading.error) == "by the caller"


@when("all files are read together, and left after the first row")
def left_early(tmp_path: Path) -> None:
    CLOSED.clear()
    rows = read_all(sorted(tmp_path.iterdir()))
    next(rows)
    rows.close()


@then(parsers.parse('the reader closed "{name}"'))
def closed(name: str) -> None:
    assert [name] == CLOSED


# Properties


_SEEDS = [
    b"a,b\n1,2\n",
    b'[{"a": "x", "b": {"c": [1]}}]',
    b"<r><u><a>1</a></u></r>",
    b"CREATE TABLE t (a text);\nINSERT INTO t VALUES ('x');\n",
    b"\xef\xbb\xbfa;b\r\n\xe9;\x00\r",
]


@settings(max_examples=150, deadline=None)
@holds(
    st.sampled_from(_SEEDS),
    st.binary(max_size=200),
    st.integers(0, 60),
    st.sampled_from(["csv", "json", "xml", "sql"]),
    st.sampled_from([None, "utf-8", "cp1252", "utf-16", "utf-32", "cp037", "utf-7"]),
)
def test_any_bytes_are_read_or_refused(
    seed: bytes, junk: bytes, at: int, kind: str, encoding: str | None
) -> None:
    data = seed[:at] + junk + seed[at:]
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / f"x.{kind}"
        path.write_bytes(data)
        try:
            with read(path, encoding=encoding) as stream:
                for _row in stream:
                    pass
                stream.tables  # noqa: B018 - finishing may refuse an empty file
        except Refused:
            pass


_JSON = st.recursive(
    st.none() | st.booleans() | st.integers() | st.text(max_size=5),
    lambda inner: (
        st.lists(inner, max_size=3)
        | st.dictionaries(st.text(max_size=3), inner, max_size=3)
    ),
    max_leaves=10,
)


@pytest.fixture(scope="module")
def a_place(tmp_path_factory: pytest.TempPathFactory) -> tuple[Path, dict[str, Any]]:
    path = tmp_path_factory.mktemp("place") / "t.csv"
    path.write_bytes(b"a,b\n1,2\n3,4\n5,6\n")
    with read(path) as stream:
        next(iter(stream))
        return path, json.loads(json.dumps(stream.place()))


@settings(
    max_examples=200,
    deadline=None,
    suppress_health_check=[HealthCheck.function_scoped_fixture],
)
@holds(st.lists(st.text(max_size=8), min_size=1, max_size=4), _JSON)
def test_a_changed_place_is_a_type_error_or_refused(
    a_place: tuple[Path, dict[str, Any]], path_in: list[str], value: Any
) -> None:
    path, place = a_place
    changed = json.loads(json.dumps(place))
    inner = changed
    for key in path_in[:-1]:
        inner = inner.setdefault(key, {}) if isinstance(inner, dict) else inner
    if isinstance(inner, dict):
        inner[path_in[-1]] = value
    try:
        with read(path, resume_from=changed) as stream:
            rows = [row.values for row in stream]
    except (TypeError, Refused):
        return
    # Read from the start, or went on as the place said
    whole = [{"a": "1", "b": "2"}, {"a": "3", "b": "4"}, {"a": "5", "b": "6"}]
    assert rows == (whole[1:] if stream.goes_on else whole)
