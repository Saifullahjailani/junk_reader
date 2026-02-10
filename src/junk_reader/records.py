"""What readers give, and what a stream gives back."""

from collections.abc import Callable, Hashable, Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any

from junk_reader.fields import DataType
from junk_reader.issues import IssueKind


class Twice(list[Any]):
    """The values of a key that one JSON object has more than once: all are kept."""


@dataclass(slots=True)
class Record:
    """One row as a reader finds it, before it is cleaned.

    - `values`: by key. A tuple key is a path: ("address", "city") is "address.city".
      A value is None, str, bool, int, Decimal, list, dict or Twice
    - `raw`: the row's text in the file, only made when an issue needs it
    - `fixes`: what the reader already fixed in it, noted when it is kept
    - `extra`: values that have no column
    """

    table: str
    line: int
    values: Mapping[Hashable, Any]
    raw: Callable[[], str]
    fixes: list[tuple[IssueKind, str]] = field(default_factory=list)
    extra: list[str] | None = None


@dataclass(slots=True)
class CleanRow:
    """A row the reader has already cleaned, counted and hashed itself (CSV): one value
    for each column of a table given to Tables.declare_clean()."""

    table: str
    line: int
    values: Sequence[str | None]
    extra: list[str] | None = None


@dataclass(frozen=True, slots=True)
class Row:
    """One row of a table, as the stream gives it.

    - `values`: every column the table has so far, by its fixed name, in order. None
      is empty. A column found later is missing from rows given before it
    - `extra`: values that have no column; None when there are none
    - `sha256`: of the values and extra, the same whatever the column order
    """

    table: str
    line: int
    values: dict[str, str | None]
    extra: tuple[str, ...] | None
    sha256: str


@dataclass(frozen=True, slots=True)
class Column:
    """A column of a table.

    - `name`: fixed so a database takes it: "address_city"
    - `original`: as the file has it, None when it has no header
    - `remote_types`: of a SQL dump, its own type ("varchar(255)"); of JSON or XML, the
      kinds of value seen, in the order they came ("string", "null")
    """

    name: str
    original: str | None
    type: DataType
    remote_types: tuple[str, ...]
    nullable: bool = True
    primary_key: bool = False


@dataclass(frozen=True, slots=True)
class TableSummary:
    """A table once it is read.

    - `rows_read`: rows that came in, blank ones included
    - `rows_kept`: rows that were given
    - `issues`: the count of every kind
    - `sha256`: of the rows read, to tell that a second reading is the same
    """

    name: str
    columns: tuple[Column, ...]
    rows_read: int
    rows_kept: int
    issues: dict[str, int]
    sha256: str
