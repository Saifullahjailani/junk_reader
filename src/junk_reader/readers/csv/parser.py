"""The rows of a CSV file, each repaired on the fly or dropped, and why."""

import csv
import re
from collections import deque
from collections.abc import Generator, Iterator
from dataclasses import dataclass
from io import StringIO
from itertools import islice
from typing import Any, Literal

from clevercsv import field_size_limit as clever_field_size_limit
from clevercsv.detect import Detector
from clevercsv.dialect import SimpleDialect
from clevercsv.read import reader as clever_reader

from junk_reader import tables
from junk_reader.errors import Refused
from junk_reader.hashing import RowsHash
from junk_reader.headers import Headers
from junk_reader.issues import IssueKind, IssueLog, long_fix, short_fix
from junk_reader.readers.csv.shapes import MOST_COLUMNS, ColumnShapes
from junk_reader.records import CleanRow
from junk_reader.text import MOJIBAKE_FIX, Line, trim, without_mojibake

# The most a C long holds everywhere: on Windows it is 32 bits, and sys.maxsize overflows
csv.field_size_limit(2**31 - 1)

DELIMITERS = (",", ";", "\t", "|", ":")  # clevercsv would split emails at "@"
SAMPLE_LINES = 200  # or fewer, of SAMPLE_MOST characters
SAMPLE_MOST = 1 << 20
SAMPLE_CHARS = 32_000
HEADER_ROWS = 21  # after the header, that tell whether it is one
# Of one row whose quote doesn't close: after so many lines that look like rows, or so
# many characters, the quote is a stray one. Each line counts LINE_CHARS more, for the
# memory it takes while it is kept to be read again
MOST_LINES = 1_000
MOST_CHARS = 8_000_000
LINE_CHARS = 64

UNQUOTED: dict[str, Any] = {"quoting": csv.QUOTE_NONE, "quotechar": None}
BROKEN_QUOTES = "a quote that never closes, or closes too early, kept as text"


# Where the values of a short row go: to the columns that they look like, or the first
# ones
type PadBy = Literal["shape", "position"]


@dataclass(frozen=True)
class Dialect:
    delimiter: str  # "": there is one column
    quote: str = '"'  # "": quotes are text like any other
    escape: str = ""


@dataclass(slots=True)
class Row:
    """One row as the file has it."""

    line: int
    values: list[str]
    raw: str
    fixes: list[tuple[IssueKind, str]]


def find_dialect(
    sample: str,
    delimiter: str | None = None,
    quote: str | None = None,
    escape: str | None = None,
) -> Dialect:
    """What isn't given is found."""
    delimiters = (delimiter,) if delimiter else DELIMITERS
    found = Detector().detect(sample, delimiters=delimiters)
    if delimiter is None:
        delimiter = (found and found.delimiter) or ""
    if quote is None:  # quotes may come after the sample
        quote = (found and found.quotechar) or '"'
    if escape is None:
        escape = (found and found.escapechar) or ""
    refuse_clash(delimiter, quote, escape)
    # A doubled quote is one quote already
    return Dialect(delimiter, quote, "" if escape == quote else escape)


def refuse_clash(delimiter: str | None, quote: str | None, escape: str | None) -> None:
    if delimiter and delimiter in (quote, escape):
        raise Refused("the separator can't also be the quote or the escape character")


def _sample(lines: Iterator[Line]) -> list[Line]:
    sample: list[Line] = []
    chars = 0
    for line in islice(lines, SAMPLE_LINES):
        sample.append(line)
        chars += len(line.text)
        if chars > SAMPLE_MOST:
            break
    return sample


def _joined(lines: list[Line]) -> str:
    """As one text for clevercsv, which fails on the line breaks of old Macs."""
    text = "".join(line.text for line in lines)
    return text.replace("\r\n", "\n").replace("\r", "\n")


def find_header(sample: str, dialect: Dialect) -> bool:
    """Whether the first row is the header: its types or lengths differ from the rest.

    As clevercsv 0.8.5 tells it, which is CPython's csv.Sniffer.has_header: later
    versions vote otherwise. Often wrong when every column is text, as with "name,city".
    """
    simple = SimpleDialect(dialect.delimiter, dialect.quote, dialect.escape)
    # clevercsv keeps its own limit of 128 KiB a value, which a base64 image passes
    old_limit = clever_field_size_limit(len(sample) + 1)
    try:
        return _votes(clever_reader(StringIO(sample), simple)) > 0
    finally:
        clever_field_size_limit(old_limit)


def _votes(rows: Iterator[list[str]]) -> int:
    header = next(rows, [])  # none of a lone escape character
    # Of each column: int, float or complex, or the length of its texts. A column that
    # has more than one tells nothing
    kinds: dict[int, type | int | None] = dict.fromkeys(range(len(header)))
    for row in islice(rows, HEADER_ROWS):
        if len(row) != len(header):
            continue
        for column in list(kinds):
            kind = _kind(row[column])
            if kinds[column] is None:
                kinds[column] = kind
            elif kind != kinds[column]:
                del kinds[column]
    votes = 0
    for column, seen in kinds.items():
        if seen is None:
            votes += 1
        elif isinstance(seen, int):
            votes += 1 if len(header[column]) != seen else -1
        else:
            try:
                seen(header[column])
            except (ValueError, TypeError):
                votes += 1
            else:
                votes -= 1
    return votes


def _kind(value: str) -> type | int:
    for kind in (int, float, complex):
        try:
            kind(value)
        except (ValueError, OverflowError):
            continue
        return kind
    return len(value)


class CsvParser:
    """Reads the header at once, and the rows of table `name` with read()."""

    def __init__(
        self,
        lines: Iterator[Line],
        name: str,
        issues: IssueLog,
        *,
        delimiter: str | None = None,
        quote: str | None = None,
        escape: str | None = None,
        has_header: bool | None = True,  # None: unknown, so it is found
        trim: bool = True,
        pad_by: PadBy = "shape",
    ) -> None:
        self._source = lines
        self._name = name
        self._again: deque[Line] = deque()  # lines to be read once more
        self._line = 0  # the number of the last one that was taken
        # Lines a stray quote read on over, read alone: else each would read them again
        self._alone_until = 0
        self._issues = issues
        self._width: int | None = None
        self._trims = trim
        self.rows = RowsHash()  # as they are in the file
        self.headers = Headers()

        sample = _sample(lines)
        self._again.extend(sample)
        text = _joined(sample)
        if len(text) > SAMPLE_CHARS:  # whole lines only
            end = text.rfind("\n", 0, SAMPLE_CHARS) + 1
            text = text[: end or SAMPLE_CHARS]
        self.dialect = find_dialect(text, delimiter, quote, escape)
        self._format: dict[str, Any] = {
            "delimiter": self.dialect.delimiter or "\x00",  # none is left in the text
            "escapechar": self.dialect.escape or None,
        }
        self._quoted: dict[str, Any] = (
            {"quotechar": self.dialect.quote} if self.dialect.quote else UNQUOTED
        )

        special = re.escape(self.dialect.delimiter + self.dialect.quote) + r"\r\n"
        escape = re.escape(self.dialect.escape)
        # An escape character that escapes nothing is text: C:\Users
        self._escapes = (
            re.compile(f"({escape})([{escape}{special}]?)") if escape else None
        )

        self._raw_rows = self._read()
        first = next((row for row in self._raw_rows if self._has_values(row)), None)
        if first is None:
            raise Refused("there are no rows in it")
        if has_header is None:
            rest = [line for line in sample if line.number >= first.line]
            # All of the sample may be blank lines: then look at what follows them
            if not rest:
                rest = _sample(self._source)
                self._again.extend(rest)
                rest.insert(0, Line(first.line, first.raw, first.raw))
            has_header = find_header(_joined(rest), self.dialect)
        self.has_header = has_header
        self._header = [value.strip() for value in first.values] if has_header else None
        self.columns = self._name_columns(first, has_header)
        self._width = len(self.columns)
        is_narrow = self._width <= MOST_COLUMNS
        self._shapes = (
            ColumnShapes(self._width) if pad_by == "shape" and is_narrow else None
        )
        self._first: Row | None = None
        if has_header:
            self._log_fixes(first, self.columns)
        else:
            self._first = first

    def place(self) -> dict[str, Any]:
        """Where it is after a row: its lines, and what it has learnt from them."""
        line = self._again[0].number - 1 if self._again else self._line
        shapes = self._shapes and self._shapes.state()
        return {"line": line, "alone": self._alone_until, "shapes": shapes}

    def go_on(
        self, place: dict[str, Any], lines: Iterator[Line], issues: IssueLog
    ) -> None:
        """`lines`: those after the place. The start of the file was read as ever, for the
        header and how it is written; `issues` are noted from here on, not those of the
        start, which were noted before."""
        self._source, self._first, self._issues = lines, None, issues
        self._again.clear()
        self._line, self._alone_until = place["line"], place["alone"]
        if self._shapes:
            self._shapes.go_on(place["shapes"])

    def read(self) -> Generator[CleanRow]:
        if self._first is not None:
            yield from self._clean(self._first)
        for row in self._raw_rows:
            if self._has_values(row):
                yield from self._clean(row)

    def _has_values(self, row: Row) -> bool:
        if any(value.strip() for value in row.values):
            return True
        self.rows.add(row.values)
        self._issues.add(IssueKind.BLANK, row.line, "dropped", row.raw, None)
        return False

    def _clean(self, row: Row) -> Generator[CleanRow]:
        self.rows.add(row.values)
        if self._header and [value.strip() for value in row.values] == self._header:
            fix = "the header once more, dropped"
            self._issues.add(IssueKind.HEADER, row.line, fix, row.raw, None)
            return

        width = len(self.columns)
        repaired = [without_mojibake(value) for value in row.values]
        if count := sum(map(str.__ne__, repaired, row.values)):
            fix = MOJIBAKE_FIX if count == 1 else f"{MOJIBAKE_FIX} ({count} values)"
            row.fixes.append((IssueKind.ENCODING, fix))
        row.values = repaired
        if self._trims:
            row.values = [trim(value) for value in row.values]
        values: list[str | None] = [value or None for value in row.values[:width]]
        if missing := width - len(values):
            fix = short_fix(missing)
            places = self._shapes.place(row.values) if self._shapes else None
            if places:
                by_place = dict(zip(places, values, strict=True))
                values = [by_place.get(place) for place in range(width)]
                fix += ", the others put in the columns they look like"
            else:
                values += [None] * missing
            row.fixes.append((IssueKind.SHORT, fix))
        elif self._shapes and len(row.values) == width:
            self._shapes.learn(row.values)
        clean = CleanRow(self._name, row.line, values)
        if any(row.values[width:]):
            clean.extra = row.values[width:]
            row.fixes.append((IssueKind.LONG, long_fix(len(clean.extra))))
        if row.fixes:
            self._log_fixes(row, [*values, *(clean.extra or ())])
        yield clean

    def _log_fixes(self, row: Row, after: list[str] | list[str | None]) -> None:
        for kind, fix in row.fixes:
            self._issues.add(kind, row.line, fix, row.raw, after)

    def _name_columns(self, row: Row, has_header: bool) -> list[str]:
        most = tables.MAX_COLUMNS
        for value in row.values[:most]:
            _, problem = self.headers.add(value if has_header else None)
            if problem:
                row.fixes.append((IssueKind.HEADER, problem))
        if (past := len(row.values) - most) > 0:
            fix = f"{past} columns past {most:,} columns: their values go to extra"
            row.fixes.append((IssueKind.HEADER, fix))
        return self.headers.fixed

    # The file's own rows --------------------------------------------------------------

    def _next(self) -> Line | None:
        line = self._again.popleft() if self._again else next(self._source, None)
        if line:
            self._line = line.number
        return line

    def _read(self) -> Generator[Row]:
        delimiter, quote, escape = (
            self.dialect.delimiter,
            self.dialect.quote,
            self.dialect.escape,
        )
        while (line := self._next()) is not None:
            text = line.text
            if (quote and quote in text) or (escape and escape in text):
                yield self._read_quoted(line)
                continue
            text = text.rstrip("\r\n")
            values = text.split(delimiter) if delimiter else [text]
            yield Row(line.number, values, line.raw, line.fixes)

    def _read_quoted(self, first: Line) -> Row:
        """A row with quotes, which may go on over several lines."""
        taken = [first]

        def texts() -> Generator[str]:
            yield self._keep_text(first.text)
            chars = len(first.text)
            if first.number <= self._alone_until:
                return
            while chars < MOST_CHARS and (line := self._next()) is not None:
                taken.append(line)
                chars += len(line.text) + LINE_CHARS
                if len(taken) == MOST_LINES and self._look_like_rows(taken):
                    return
                yield self._keep_text(line.text)

        values: list[str] | None
        try:
            rows = csv.reader(texts(), strict=True, **self._quoted, **self._format)
            values = next(rows)
        except csv.Error:
            values = None
        if values is not None and len(taken) > 1 and len(values) != self._width:
            # Two stray quotes may look like one value over the lines between them
            alone = self._read_alone(first.text)
            if len(alone) == self._width:
                values = None

        if values is None:
            self._again.extendleft(reversed(taken[1:]))
            self._alone_until = max(self._alone_until, taken[-1].number - 1)
            first.fixes.append((IssueKind.QUOTES, BROKEN_QUOTES))
            alone = self._read_alone(first.text)
            return Row(first.number, alone, first.raw, first.fixes)
        raw = "".join(line.raw for line in taken)
        fixes = [fix for line in taken for fix in line.fixes]
        return Row(first.number, values, raw, fixes)

    def _look_like_rows(self, lines: list[Line]) -> bool:
        if self._width is None:
            return True
        separators = self._width - 1
        delimiter = self.dialect.delimiter or "\x00"
        alike = sum(line.text.count(delimiter) == separators for line in lines)
        return alike * 2 > len(lines)

    def _keep_text(self, text: str) -> str:
        """csv.reader takes every escape character off, also one that escapes nothing:
        that one is doubled."""
        if not self._escapes:
            return text
        return self._escapes.sub(lambda m: m[1] + (m[2] or m[1]), text)

    def _read_alone(self, text: str) -> list[str]:
        """One line with broken quotes: as wide as the header, if it can be."""
        quote = self.dialect.quote
        text = self._keep_text(text)
        as_text = next(csv.reader([text], **UNQUOTED, **self._format))
        as_text = [
            value[1:-1].replace(quote * 2, quote)
            if len(value) > 1 and value[0] == value[-1] == quote
            else value
            for value in as_text
        ]
        if len(as_text) == self._width:
            return as_text
        lenient = next(csv.reader([text], **self._quoted, **self._format))
        return lenient if len(lenient) == self._width else as_text
