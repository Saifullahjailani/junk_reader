from os import PathLike
from typing import Any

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
    ) -> None: ...
    @property
    def columns(self) -> list[str]: ...
    @property
    def settings(self) -> dict[str, str]:
        """How the file is being read: encoding, delimiter, quote and has_header."""
    def take_issues(self) -> list[dict[str, Any]]:
        """Return the issues found since the last call."""
    def take_extra(self) -> list[dict[str, Any]]:
        """Return the extra values found since the last call."""
    def __iter__(self) -> RowReader: ...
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
) -> dict[str, Any]: ...
