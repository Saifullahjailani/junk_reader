"""Hashes of rows: to tell that a second reading, or a resumed one, is the same.

Each is SHA-256 of JSON with its keys sorted, so it is the same on every run, machine
and Python version: no PYTHONHASHSEED and no order of a set or of columns changes it.
"""

import hashlib
import json
from base64 import urlsafe_b64encode
from collections.abc import Sequence
from decimal import Decimal
from typing import Any

_MODULUS = 2**256  # of the sum of rows hashed in any order


class RowHash:
    """Of one cleaned row, the same whatever the column order, and with or without an
    empty column."""

    def __init__(self, columns: Sequence[str]) -> None:
        self._places = sorted((name, place) for place, name in enumerate(columns))

    def digest(self, values: Sequence[str | None], extra: Sequence[str] | None) -> str:
        filled = [
            (name, value)
            for name, place in self._places
            if (value := values[place]) is not None
        ]
        text = json.dumps([filled, extra or []], ensure_ascii=False)
        return hashlib.sha256(text.encode(errors="surrogatepass")).hexdigest()


class RowsHash:
    """Of all rows that came in. `in_order` False: the same in any order.

    In order, each row is hashed with the hash of those before it; in any order, the
    hashes of the rows are summed. Either way `count` and the hash are all there is to
    save, and go_on() takes them up again.
    """

    def __init__(self, *, in_order: bool = True) -> None:
        self.count = 0
        self.in_order = in_order
        self._chain = bytes(32)
        self._sum = 0

    def add(self, row: Any) -> None:
        line = as_line(row)
        if self.in_order:
            self._chain = hashlib.sha256(self._chain + line).digest()
        else:
            alone = int.from_bytes(hashlib.sha256(line).digest())
            self._sum = (self._sum + alone) % _MODULUS
        self.count += 1

    def hexdigest(self) -> str:
        return self._chain.hex() if self.in_order else f"{self._sum:064x}"

    def state(self) -> dict[str, Any]:
        return {"count": self.count, "hash": self.hexdigest()}

    def go_on(self, state: dict[str, Any]) -> None:
        self.count = state["count"]
        if self.in_order:
            self._chain = bytes.fromhex(state["hash"])
        else:
            self._sum = int(state["hash"], 16)


def as_line(row: Any) -> bytes:
    """`row` as one line of JSON, its keys sorted."""
    line = json.dumps(_plain(row), sort_keys=True, ensure_ascii=False)
    # A value may hold surrogates: bytes that are no text, or half of an emoji
    return line.encode(errors="surrogatepass") + b"\n"


def _plain(value: Any) -> Any:
    """What JSON takes, as pydantic's to_jsonable_python gives it in ATLAS: bytes as
    URL-safe base64, a Decimal as its text, anything else unknown as str()."""
    match value:
        case None | bool() | int() | float() | str():
            return value
        case Decimal():
            return str(value)
        case bytes() | bytearray():
            return urlsafe_b64encode(value).decode()
        case list() | tuple():
            return [_plain(each) for each in value]
        case set() | frozenset():
            return sorted((_plain(each) for each in value), key=json.dumps)
        case dict():
            return {str(key): _plain(each) for key, each in value.items()}
        case _:
            return str(value)
