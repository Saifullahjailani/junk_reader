"""What was wrong with the rows of a table, and how each was fixed."""

import re
from collections import Counter
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from enum import StrEnum

MOST_CHARS = 10_000  # of a row or a value, kept to show it
_HALVES = re.compile("[\ud800-\udc7f\udd00-\udfff]")  # surrogates that are not bytes


class IssueKind(StrEnum):
    """What was wrong: each kind is counted on its own."""

    BLANK = "blank"  # the row has nothing: dropped
    HEADER = "header"  # a column with no name of its own, or a name given twice
    SHORT = "short"  # fewer values than columns
    LONG = "long"  # more values than columns: the rest is in `extra`
    QUOTES = "quotes"  # a quote that never closes, or closes too early
    ENCODING = "encoding"  # a line or value in another encoding than the file's
    UNREADABLE = "unreadable"  # bytes that are no text, replaced by U+FFFD
    BROKEN = "broken"  # JSON, XML or SQL that isn't valid: read on after it
    REPEATED = "repeated"  # the same key twice in one JSON object: all kept
    SKIPPED = "skipped"  # SQL that changes rows (UPDATE, DELETE): never run


@dataclass(frozen=True, slots=True)
class Issue:
    """One problem in one table.

    - `before`: the row as the file has it, made printable by shown()
    - `after`: the row as it is kept, cut to MOST_CHARS characters as `before` is; None
      when it is dropped; empty when the problem was fixed in the file's text before it
      became rows
    """

    table: str
    kind: IssueKind
    line: int
    fix: str
    before: str
    after: tuple[str | None, ...] | None

    @property
    def dropped(self) -> bool:
        """Whether the row is not kept as a row: `after` is None. Never raises."""
        return self.after is None


# What IssueLog.add() takes, for the parsers that note issues themselves
type Note = Callable[[IssueKind, int, str, str, Sequence[str | None] | None], None]


class IssueLog:
    """Counts every issue of one table, and keeps the first `keep` of each kind.

    Every issue that is kept is also given to `on_issue` as it happens.
    """

    def __init__(
        self,
        table: str,
        keep: int = 1_000,
        on_issue: Callable[[Issue], None] | None = None,
    ) -> None:
        self.table = table
        self.counts: Counter[str] = Counter()
        self.kept: list[Issue] = []
        self._keep = keep
        self._on_issue = on_issue

    def add(
        self,
        kind: IssueKind,
        line: int,
        fix: str,
        before: str,
        after: Sequence[str | None] | None,
    ) -> None:
        """`after` is the row as it is kept, None when it is dropped."""
        self.counts[kind.value] += 1
        if self.counts[kind.value] > self._keep:
            return
        issue = Issue(
            table=self.table,
            kind=kind,
            line=line,
            fix=fix,
            before=shown(before),
            after=None if after is None else _cut(after),
        )
        self.kept.append(issue)
        if self._on_issue is not None:
            self._on_issue(issue)


def _cut(after: Sequence[str | None]) -> tuple[str | None, ...]:
    """The first values of a row, MOST_CHARS characters of them at most, as before has.
    Each counts one at least: a row may have millions of empty ones."""
    kept: list[str | None] = []
    left = MOST_CHARS
    for value in after:
        if left <= 0:
            break
        kept.append(value and value[:left])
        left -= max(1, len(kept[-1] or ""))
    return tuple(kept)


def shown(raw: str) -> str:
    """Printable text of a row: bytes that aren't text are written as \\xNN, a NUL as
    \\x00, and half an emoji (as JSON may have it) as \\udXXX."""
    halves = _HALVES.sub(lambda half: f"\\u{ord(half[0]):x}", raw[:MOST_CHARS])
    text = halves.encode(errors="surrogateescape")
    return text.decode(errors="backslashreplace").replace("\x00", "\\x00")


def short_fix(missing: int) -> str:
    return f"{missing} missing values left empty"


def long_fix(extra: int) -> str:
    return f"{extra} values more than columns, kept in extra"
