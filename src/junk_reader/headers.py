"""Column names a database takes, beside how the file has them."""

import re
import unicodedata
from collections.abc import Collection, Mapping, Sequence
from typing import Any

from unidecode import unidecode

from junk_reader.issues import shown
from junk_reader.text import USUAL, clean_text

MOST_CHARS = 63  # of a column name, as Postgres takes them

_NEW_WORD = re.compile(r"(?<=[a-z0-9])(?=[A-Z])")  # userName, userID
_OTHERS = re.compile(r"[^a-z0-9]+")


def latinize(name: str) -> str:
    """ "Prénom Client" is "prenom_client"; never starts with "_" or a digit. "" when
    nothing is left."""
    name = clean_text(name, USUAL)[0] or ""
    latin = unidecode(unicodedata.normalize("NFKC", name))
    fixed = _OTHERS.sub("_", _NEW_WORD.sub("_", latin).lower()).strip("_")
    if fixed[:1].isdigit():
        fixed = f"c_{fixed}"
    return fixed[:MOST_CHARS].rstrip("_")


def free_name(name: str, taken: Collection[str], most: int | None = None) -> str:
    """`name`, or else name_2, name_3, …; cut so it has at most `most` characters."""
    return Names(taken, most).free(name)


class Names:
    """Names given so far. free() gives a new one, quickly also for many alike: each
    number is tried once for all names cut to the same stem."""

    def __init__(self, taken: Collection[str] = (), most: int | None = None) -> None:
        self.taken = set(taken)
        self._most = most
        self._next: dict[str, int] = {}  # of each stem, the lowest number maybe free

    def free(self, name: str) -> str:
        """`name`, or else name_2, name_3, … cut to at most `most` characters; then
        taken."""
        number, free = 1, name[: self._most]
        while free in self.taken:
            number += 1
            end = f"_{number}"
            stem = name[: self._most and self._most - len(end)]
            if (known := self._next.get(stem, 0)) > number:
                number = known - 1
                continue
            free = f"{stem}{end}"
            self._next[stem] = number + 1
        self.taken.add(free)
        return free


class Headers:
    """The columns of one table: as the file has them, and fixed."""

    def __init__(self) -> None:
        self.fixed: list[str] = []
        self.originals: list[str | None] = []
        # Kept free: DuckDB adds these columns when it reads Parquet files
        self._names = Names({"file_row_number", "file_index"}, MOST_CHARS)

    def add(self, original: str | None) -> tuple[str, str | None]:
        """Its fixed name, and what was wrong with the original (an issue's fix text).

        None: the file has no header, which is nothing wrong.
        """
        latin = latinize(original or "")
        base = latin or f"column_{len(self.fixed) + 1}"
        name = self._names.free(base)
        self.fixed.append(name)
        self.originals.append(None if original is None else shown(original))
        if original is None:
            return name, None
        if not latin:
            return name, f"column {len(self.fixed)} has no name, now {name}"
        if name != base:
            return name, f"one more column {base}, now {name}"
        return name, None

    def as_json(self) -> list[dict[str, Any]]:
        """[{"original": …, "fixed": …}]"""
        return [
            {"original": original, "fixed": fixed}
            for original, fixed in zip(self.originals, self.fixed, strict=True)
        ]

    def go_on(self, saved: Sequence[Mapping[str, Any]]) -> None:
        """As as_json() gave them, to go on after a resume."""
        self.fixed = [str(column["fixed"]) for column in saved]
        self.originals = [column["original"] for column in saved]
        self._names.taken.update(self.fixed)
