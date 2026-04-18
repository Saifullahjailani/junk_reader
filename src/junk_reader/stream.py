"""Reading files as streams of rows: the API of junk_reader.

with junk_reader.read("dump.sql.gz") as stream:
    for row in stream:
        save(row.table, row.line, row.values)
stream.tables  # what each table holds, and its counts of issues
stream.issues  # the first issues of each kind, with the row before and after
"""

import hashlib
from collections.abc import Callable, Generator, Iterable, Iterator
from contextlib import ExitStack, closing
from pathlib import Path
from types import TracebackType
from typing import Any, Self

from junk_reader.errors import Refused, shown, told_not_a_place
from junk_reader.hashing import as_line
from junk_reader.issues import Issue
from junk_reader.readers.base import (
    HEAD_BYTES,
    Reader,
    data_suffixes,
    find_reader,
    load_readers,
)
from junk_reader.records import CleanRow, Record, Row, TableSummary
from junk_reader.source import Source
from junk_reader.tables import Tables

PLACE_VERSION = 2  # of what place() gives: a different one is read again from the start
PLACE_KEYS = frozenset({"version", "records", "reader", "tables", "start", "check"})


class Stream:
    """The rows of one file, as they are read. Made by read(), which tells what it
    raises. Iterate it once; close it, or use it in a `with`, so the file is closed
    also when it is left early.

    Each stream holds its own state: streams may be read in parallel threads, but one
    stream is read by one thread at a time.
    """

    reader: Reader
    """The reader that reads the file."""
    source: Source
    """The file, and which member of an archive is read."""
    found: dict[str, Any]
    """What the reader found out: {"encoding": "utf-8", "delimiter": ";"}."""
    compression: str | None
    """How the file was packed, the layers outside in: "gzip", "zip+gzip". None when
    it was not."""
    member: str | None
    """The file read in an archive; None when it is no archive."""
    is_cut: bool
    """Only the start was read (most_bytes) and the file goes on. Its last row may be
    half of one, and a Refused may come of the cut."""
    goes_on: bool
    """It goes on from `resume_from`. False when it reads from the start, also when
    `resume_from` was given but is of another PLACE_VERSION: the rows given before
    then come again."""

    def __init__(
        self,
        path: Path,
        *,
        member: str | None,
        reader: str | None,
        most_bytes: int | None,
        resume_from: dict[str, Any] | None,
        keep: int,
        on_issue: Callable[[Issue], None] | None,
        options: dict[str, Any],
    ) -> None:
        """See read()."""
        if isinstance(keep, bool) or not isinstance(keep, int) or keep < 0:
            raise TypeError(f"keep must be an int of 0 or more, not {keep!r}")
        if on_issue is not None and not callable(on_issue):
            raise TypeError(f"on_issue must be a function, not {on_issue!r}")
        if resume_from is not None and not isinstance(resume_from, dict):
            raise TypeError("resume_from must be what Stream.place() gave, or None")
        if member is not None and not isinstance(member, str):
            raise TypeError(f"member must be a str, not {member!r}")
        readers = load_readers()
        if reader is not None and (
            not isinstance(reader, str) or reader not in readers
        ):
            known = ", ".join(sorted(readers))
            raise TypeError(f"unknown reader {reader!r}: the readers are {known}")
        suffixes = data_suffixes()
        with Source(path, member, most_bytes, suffixes).open() as opened:
            self._head = opened.stream.read(HEAD_BYTES)
        self.compression, self.member = opened.compression, opened.member
        if member is not None and opened.member is None:
            raise Refused(f"it is no archive, so it has no file {shown(repr(member))}")
        self.is_cut = opened.is_cut
        name = reader or find_reader(opened.member or path.name, self._head)
        cls = readers.get(name)
        if cls is None:
            known = ", ".join(sorted(readers))
            raise Refused(f"unknown reader {name!r}: the readers are {known}")
        # The member chosen now, so that each opening reads the same one
        self.source = Source(path, opened.chosen, most_bytes, suffixes)
        self._identity = [name, opened.chosen, options]
        # Of another version, or none: read from the start
        saved = (
            resume_from
            if resume_from and resume_from.get("version") == PLACE_VERSION
            else None
        )
        # Checked before the reader is made, which may already hold a temp copy
        if saved and not saved.keys() >= PLACE_KEYS:
            raise TypeError(f"resume_from needs the keys {sorted(PLACE_KEYS)}")
        if saved and not self._is_own(saved):
            raise Refused(
                "resume_from is not a place of this file read this way: it was changed,"
                " or the file, its reader or options differ. Read without it"
            )
        if saved and not (
            _is_count(saved["records"]) and isinstance(saved["reader"], dict)
        ):
            raise TypeError("resume_from is not what place() gave")
        self._tables = Tables(keep=keep, on_issue=on_issue)
        self.reader = cls(self.source, self._tables, **options)
        if reader is None and name == "csv" and _is_binary(self._head, self.reader):
            raise Refused(
                "it looks like no text, but a binary file such as an image or a"
                ' spreadsheet: give reader="csv" to read it as text all the same'
            )
        self.found = self.reader.found
        self.goes_on = saved is not None
        self.reader.resume_from = saved and saved["reader"]
        # A reader that can't go on from its place reads all again, and the records
        # given before are passed over
        self._passed = saved["records"] if saved and saved["reader"] == {} else 0
        self._count = 0  # of records the reader gave
        self._summaries: list[TableSummary] | None = None
        self._open = ExitStack()
        try:
            self._open.enter_context(self.reader.prepare())
            if saved:
                with told_not_a_place():
                    self._tables.go_on(saved["tables"])
            given = self.reader.read()
            if not isinstance(given, Generator):
                raise TypeError(f"read() of the reader {name!r} must be a generator")
            records = self._open.enter_context(closing(given))
        except BaseException:
            self._open.close()
            raise
        self._rows = self._each(records)

    def __iter__(self) -> Iterator[Row]:
        """The rows, as they are read: once.

        Raises Refused when the file can't be read on, or has fewer rows than when the
        place given as `resume_from` was taken. Errors of the system pass as they are.
        """
        return self._rows

    def _each(self, records: Iterator[Record | CleanRow]) -> Generator[Row]:
        tables = self._tables
        try:
            tables.is_passing = self._passed > 0
            for count, record in enumerate(records, 1):
                self._count = count
                if count <= self._passed:
                    # Notes made after the last passed record are new
                    tables.is_passing = count < self._passed
                    continue
                row = tables.add(record)
                if row is not None:
                    yield row
            if tables.is_passing:
                raise Refused(
                    "it has fewer rows than when it was read before: read it again"
                    " without resume_from"
                )
            self._summaries = tables.finish()
        finally:
            self._open.close()

    def place(self) -> dict[str, Any] | None:
        """Where it is, right after the last row given, as JSON: given to read() as
        `resume_from`, it goes on from there. None when it can't. Never raises."""
        where = self.reader.place()
        if where is None:
            return None
        place = {
            "version": PLACE_VERSION,
            "records": self._count,
            "reader": where,
            "tables": self._tables.state(),
            "start": len(self._head),
        }
        return place | {"check": self._check(place, self._head)}

    def _check(self, place: dict[str, Any], start: bytes) -> str:
        """Of the place, and of the file and how it is read: its start, reader, member
        and options. Against mistakes, not against a place forged on purpose."""
        return hashlib.sha256(as_line([place, *self._identity]) + start).hexdigest()

    def _is_own(self, saved: dict[str, Any]) -> bool:
        """Whether `saved` is as place() gave it, for this file read this way. The start
        of the file that it checks may have grown since: rows added at the end."""
        place = {key: value for key, value in saved.items() if key != "check"}
        start = place["start"]
        if not isinstance(start, int) or not 0 <= start <= len(self._head):
            return False
        try:
            return bool(self._check(place, self._head[:start]) == saved["check"])
        except (RecursionError, ValueError):  # too deep, or a number too long for text
            return False

    @property
    def tables(self) -> list[TableSummary]:
        """Every table, once all rows are read; before, those so far. Never raises."""
        if self._summaries is not None:
            return self._summaries
        return self._tables.finish() if self._tables.headers else []

    @property
    def issues(self) -> list[Issue]:
        """The first issues of each kind in each table, but those taken. Never
        raises."""
        return self._tables.issues

    def take_issues(self) -> list[Issue]:
        """The issues kept since the last take, which are then let go, so that memory
        doesn't grow with them. Counts and `keep` go on as if they were still there.
        Never raises."""
        return self._tables.take_issues()

    @property
    def headers(self) -> dict[str, list[dict[str, Any]]]:
        """The columns of each table so far: {table: [{"original", "fixed"}]}. Never
        raises."""
        return self._tables.headers

    def close(self) -> None:
        """Close the file, also when not all rows were read. Closing twice is nothing.
        Only errors of the system are raised."""
        self._rows.close()
        self._open.close()

    def __enter__(self) -> Self:
        """The stream, closed at the end of the `with`."""
        return self

    def __exit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        trace: TracebackType | None,
    ) -> None:
        """Closes the stream, as close() does."""
        self.close()


def read(
    path: str | Path,
    *,
    member: str | None = None,
    reader: str | None = None,
    most_bytes: int | None = None,
    resume_from: dict[str, Any] | None = None,
    keep: int = 1_000,
    on_issue: Callable[[Issue], None] | None = None,
    **options: Any,
) -> Stream:
    """A stream of the rows of one file.

    - `member`: the file to read in an archive; None picks the largest data file
    - `reader`: "csv", "json", "xml" or "sql"; None finds it by name, then by content
    - `most_bytes`: read only the start, for a preview (see Stream.is_cut)
    - `resume_from`: what place() gave before (see Stream.goes_on). It must be of
      the same file, reader, member and options, else it is refused. The file may
      have grown at its end
    - `keep`: issues kept of each kind in each table; all are counted
    - `on_issue`: given every issue that is kept, as it happens
    - `options`: the reader's own: delimiter="," for CSV, record_tag="user" for XML

    Raises Refused when the file can't be read as asked, TypeError for an option the
    reader doesn't have or a wrong value of one, a most_bytes under 1, or a
    resume_from that isn't a place. Errors of the system pass as they are, such as
    FileNotFoundError when there is no file at `path`.
    """
    return Stream(
        Path(path),
        member=member,
        reader=reader,
        most_bytes=most_bytes,
        resume_from=resume_from,
        keep=keep,
        on_issue=on_issue,
        options=options,
    )


def read_all(
    paths: Iterable[str | Path],
    *,
    on_done: Callable[[Stream], None] | None = None,
    on_refused: Callable[[Path, Exception], None] | None = None,
    **options: Any,
) -> Iterator[tuple[Path, Row]]:
    """One stream over many files, each read as read() reads it.

    - `on_done`: given each stream once all its rows are given, for its tables and issues
    - `on_refused`: given a file that is refused, and the stream goes on with the next;
      without it the Refused is raised

    Gives (path, row) for each row. Raises what read() raises, and what iterating a
    Stream raises; a Refused only when there is no `on_refused`.
    """
    for each in paths:
        path = Path(each)
        is_given = False  # a Refused thrown in where a row is given is not the file's
        try:
            with read(path, **options) as stream:
                for row in stream:
                    is_given = True
                    yield path, row
                    is_given = False
        except Refused as error:
            if on_refused is None or is_given:
                raise
            on_refused(path, error)
            continue
        if on_done is not None:
            on_done(stream)


def _is_count(value: object) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and value >= 0


# Bytes that text has none of: C0 controls but NUL, which pads some old exports, tab,
# line ends, form feed and ESC
_NOT_TEXT = bytes(set(range(1, 32)) - set(b"\t\n\v\f\r\x1a\x1b") | {127})


def _is_binary(head: bytes, reader: Reader) -> bool:
    """When a twentieth of its start is bytes that no text has, as in random bytes or
    an image. A start too short to tell is text."""
    if reader.encoding.is_wide or len(head) < 256:
        return False
    return len(head) - len(head.translate(None, _NOT_TEXT)) > len(head) // 20
