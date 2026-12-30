from os import PathLike
from typing import Any

class RowReader:
    def __init__(
        self,
        path: str | PathLike[str],
        delimiter: str = ",",
        has_header: bool = True,
        null_values: list[str] = ...,
        batch_size: int = 10_000,
    ) -> None: ...
    @property
    def columns(self) -> list[str]: ...
    def take_issues(self) -> list[dict[str, Any]]:
        """Return the issues found since the last call."""
    def __iter__(self) -> RowReader: ...
    def __next__(self) -> list[list[str | None]]: ...

def read(
    path: str | PathLike[str],
    delimiter: str = ",",
    has_header: bool = True,
    null_values: list[str] = ...,
) -> dict[str, Any]: ...
