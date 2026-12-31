from os import PathLike

from junk_reader.models import Extra, Issue, ReadResult, Settings

class RowReader:
    def __init__(
        self,
        path: str | PathLike[str],
        delimiter: str | None = None,
        has_header: bool | None = None,
        null_values: list[str] = ...,
        batch_size: int = 10_000,
        encoding: str | None = None,
        skip_rows: int | None = None,
        max_rows: int | None = None,
        quote: str | None = None,
        comment: str | None = None,
        sheet: str | None = None,
        table: str | None = None,
        max_unpacked_bytes: int | None = 1_000_000_000,
    ) -> None: ...
    @property
    def table(self) -> str:
        """The name of the table that the last batch belongs to."""
    @property
    def columns(self) -> list[str]:
        """The columns of this table found so far. New ones can follow at the end."""
    @property
    def settings(self) -> Settings:
        """How the file is being read, such as its encoding."""
    def take_issues(self) -> list[Issue]:
        """Return the issues found since the last call."""
    def take_extra(self) -> list[Extra]:
        """Return the extra values found since the last call."""
    def __iter__(self) -> RowReader: ...
    def __next__(self) -> list[list[str | None]]: ...

class RemoteReader:
    """Read one table from PostgreSQL, MySQL or MariaDB, without changing anything."""

    def __init__(
        self,
        url: str,
        table: str,
        *,
        batch_size: int = 10_000,
        user: str | None = None,
        password: str | None = None,
        ssl: bool | None = None,
        ssl_ca: str | PathLike[str] | None = None,
    ) -> None: ...
    @property
    def table(self) -> str: ...
    @property
    def columns(self) -> list[str]: ...
    def __iter__(self) -> RemoteReader: ...
    def __next__(self) -> list[list[str | None]]: ...

def read(
    path: str | PathLike[str],
    delimiter: str | None = None,
    has_header: bool | None = None,
    null_values: list[str] = ...,
    encoding: str | None = None,
    skip_rows: int | None = None,
    max_rows: int | None = None,
    quote: str | None = None,
    comment: str | None = None,
    sheet: str | None = None,
    table: str | None = None,
    max_unpacked_bytes: int | None = 1_000_000_000,
) -> ReadResult:
    """Read a whole file. Use RowReader for very large files."""
