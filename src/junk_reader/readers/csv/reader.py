"""CSV, TSV and other delimited text."""

import re
from collections.abc import Generator, Iterator
from contextlib import AbstractContextManager, nullcontext
from typing import Any, get_args

from junk_reader.errors import told_not_a_place
from junk_reader.issues import IssueLog
from junk_reader.readers.base import Reader, reader
from junk_reader.readers.csv.parser import CsvParser, PadBy, refuse_clash
from junk_reader.records import CleanRow
from junk_reader.source import Source
from junk_reader.tables import Tables
from junk_reader.text import Line

NO_QUOTES = "none"
# Names that can be given for characters which are hard to type
_NAMES = {
    "comma": ",",
    "semicolon": ";",
    "tab": "\t",
    "\\t": "\t",
    "pipe": "|",
    "space": " ",
    "colon": ":",
    "backslash": "\\",
    NO_QUOTES: NO_QUOTES,
}
_ONE = re.compile("[^\r\n\x00]")  # any one character that a line can hold
_QUOTE = re.compile(f"{_ONE.pattern}|{NO_QUOTES}")


def _by_name(option: str, value: object, valid: re.Pattern[str]) -> str | None:
    """The character a name stands for; TypeError if it is no character."""
    if value is None:
        return None
    if isinstance(value, str):
        value = _NAMES.get(value.strip().lower(), value)
        if valid.fullmatch(value):
            return value
    raise TypeError(f"{option} must be one character, no line break, not {value!r}")


@reader("csv")
class CsvReader(Reader):
    """What isn't given of how it is written is found in the file.

    So is the header when has_header is None: unknown. `pad_by`: where the values of a
    short row go, "shape" to the columns whose values look like them (an email to the
    emails), "position" to the first columns.
    """

    label = "CSV, TSV and other delimited text"
    extensions = (".csv", ".tsv", ".tab", ".psv", ".txt")
    shown = ("delimiter", "quotechar", "escapechar")

    def __init__(
        self,
        source: Source,
        tables: Tables,
        *,
        delimiter: str | None = None,
        quotechar: str | None = None,  # "none": quotes are text
        escapechar: str | None = None,
        encoding: str | None = None,
        has_header: bool | None = True,
        trim: bool = True,
        pad_by: PadBy = "shape",
        table: str | None = None,
    ) -> None:
        delimiter = _by_name("delimiter", delimiter, _ONE)
        quotechar = _by_name("quotechar", quotechar, _QUOTE)
        escapechar = _by_name("escapechar", escapechar, _ONE)
        if has_header is not None and not isinstance(has_header, bool):
            raise TypeError(
                f"has_header must be True, False or None, not {has_header!r}"
            )
        if not isinstance(trim, bool):
            raise TypeError(f"trim must be True or False, not {trim!r}")
        if pad_by not in get_args(PadBy.__value__):
            raise TypeError(f"pad_by must be 'shape' or 'position', not {pad_by!r}")
        refuse_clash(delimiter, quotechar, escapechar)
        super().__init__(source, tables, encoding=encoding, table=table)
        self._options: dict[str, Any] = {
            "delimiter": delimiter,
            "quote": "" if quotechar == NO_QUOTES else quotechar,
            "escape": escapechar,
            "has_header": has_header,
            "trim": trim,
            "pad_by": pad_by,
        }
        self._rows: CsvParser | None = None

    @classmethod
    def begins(cls, head: bytes) -> bool:
        return False  # any text may be one: it is what a file is when it's nothing else

    def place(self) -> dict[str, Any]:
        if self._rows is None:  # no row was read yet: where it began
            return self.resume_from or {}
        return self._rows.place()

    def read(self) -> Generator[CleanRow]:
        name = self.table
        issues = self.tables.issue_log(name)
        place = self.resume_from
        # The lines after the place, opened only to go on from it
        if place:
            with told_not_a_place():
                line, alone = place["line"], place["alone"]
                if not all(type(each) is int and each >= 0 for each in (line, alone)):
                    raise ValueError("its line is no count")
        after: AbstractContextManager[Iterator[Line]] = (
            self.source.lines(self.encoding, after=place["line"])
            if place
            else nullcontext(iter(()))
        )
        with self.source.lines(self.encoding) as lines, after as later:
            # Going on, the issues of the start were noted when it was first read
            first = IssueLog(name, keep=0) if place else issues
            self._rows = rows = CsvParser(lines, name, first, **self._options)
            self.found |= {
                "delimiter": rows.dialect.delimiter or None,
                "quotechar": rows.dialect.quote or NO_QUOTES,
                "escapechar": rows.dialect.escape or None,
                "has_header": rows.has_header,
            }
            if place:
                with told_not_a_place():
                    rows.go_on(place, later, issues)
            self.tables.declare_clean(name, rows.headers, issues, rows.rows)
            yield from rows.read()
