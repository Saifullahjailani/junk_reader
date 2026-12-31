"""What junk-reader returns."""

from dataclasses import dataclass
from pathlib import Path
from typing import Literal, NamedTuple

IssueType = Literal[
    "BLANK",
    "HEADER",
    "HIDDEN",
    "SHORT",
    "LONG",
    "QUOTES",
    "ENCODING",
    "UNREADABLE",
    "BROKEN",
    "SKIPPED",
]


@dataclass(slots=True)
class Issue:
    """A problem that was found in the file."""

    type: IssueType
    line: int
    fix: str
    before: str
    """The original text."""
    table: str = ""
    """The name of the table, or of the file if it is not about one table."""


@dataclass(slots=True)
class Extra:
    """Values that did not fit in the columns of a row."""

    row: int
    """The position in the returned rows, starting at 0."""
    line: int
    values: list[str]


@dataclass(slots=True)
class Settings:
    """How the file was read. Settings that a format does not have are `None`."""

    encoding: str
    delimiter: str | None = None
    quote: str | None = None
    has_header: bool | None = None
    list_name: str | None = None
    """Where the rows are, for JSON like {"users": [...]}, XML, Excel sheets and SQL tables."""


@dataclass(slots=True)
class Table:
    """One table of a file, such as an Excel sheet."""

    name: str
    columns: list[str]
    rows: list[list[str | None]]
    extra: list[Extra]


@dataclass(slots=True)
class ReadResult:
    """Everything that `read` found in a file."""

    tables: list[Table]
    """SQL dumps and Excel files can have several. Other files have one."""
    settings: Settings
    issues: list[Issue]

    @property
    def columns(self) -> list[str]:
        """The columns of the first table."""
        return self.tables[0].columns

    @property
    def rows(self) -> list[list[str | None]]:
        """The rows of the first table."""
        return self.tables[0].rows

    @property
    def extra(self) -> list[Extra]:
        """The extra values of the first table."""
        return self.tables[0].extra


class Chunk(NamedTuple):
    """A file that `write` saved."""

    path: Path
    issues: list[Issue]
    """The issues found since the last chunk."""
