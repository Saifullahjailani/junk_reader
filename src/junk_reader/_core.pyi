from os import PathLike
from typing import Any

def read(
    path: str | PathLike[str],
    delimiter: str = ",",
    has_header: bool = True,
    null_values: list[str] = ...,
) -> dict[str, Any]: ...
