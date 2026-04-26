"""Where the values of a short row belong, by what they look like.

A row with fewer values than columns often had its empty ones left out:
"ann@example.com" alone, under login, mail and phone, belongs in mail. Each value has a
shape (an email, a date, a number). The rows before it that were whole say which shapes
each column has.
"""

import re
from collections import Counter
from collections.abc import Sequence
from typing import Any

LEAST_ROWS = 5  # whole ones, before the columns are trusted to tell
MOST_ROWS = 10_000  # that are learnt from: more would say the same
# Of a wider table, short rows go to the first columns: each value would try each one
MOST_COLUMNS = 100
GOOD_FIT = 0.5  # of a column's values, how many must have the shape of one put there

_SHAPES = {
    # The lookahead stops at a second "@" or a space at once, not after trying each dot
    "email": re.compile(r"[^@\s]+@(?=[^@\s]*\Z)[^@\s]+\.[^@\s]+"),
    "url": re.compile(r"(?i:https?|ftp)://\S+|(?i:www)\.\S+"),
    "date": re.compile(
        r"\d{4}-\d{1,2}-\d{1,2}(?:[ T].*)?|\d{1,2}[./]\d{1,2}[./]\d{2,4}(?: .*)?"
    ),
    "integer": re.compile(r"[+-]?\d+"),
    "number": re.compile(r"[+-]?(?:\d+[.,]\d*|\d*[.,]\d+)"),
    "phone": re.compile(r"(?=(?:\D*\d){7})\+?[\d\s().\-]+"),
    "word": re.compile(r"\S+"),
}


def shape_of(value: str) -> str:
    value = value.strip()
    if not value:
        return "empty"
    return next(
        (name for name, pattern in _SHAPES.items() if pattern.fullmatch(value)), "text"
    )


class ColumnShapes:
    """The shapes seen in each column, of the rows that had a value for each."""

    def __init__(self, width: int) -> None:
        self._counts: list[Counter[str]] = [Counter() for _ in range(width)]
        self._rows = 0

    def state(self) -> dict[str, Any]:
        return {"rows": self._rows, "counts": [dict(each) for each in self._counts]}

    def go_on(self, state: dict[str, Any]) -> None:
        self._rows = state["rows"]
        self._counts = [Counter(each) for each in state["counts"]]

    def learn(self, values: Sequence[str]) -> None:
        """From a row with a value for each column."""
        if self._rows < MOST_ROWS:
            for counts, value in zip(self._counts, values, strict=True):
                counts[shape_of(value)] += 1
            self._rows += 1

    def place(self, values: Sequence[str]) -> list[int] | None:
        """The column of each value, in their order. None: the first columns, as it
        can't be told, or they fit there."""
        width, count = len(self._counts), len(values)
        if self._rows < LEAST_ROWS or not 0 < count < width:
            return None
        shapes = [shape_of(value) for value in values]
        fits = [
            [counts[shape] / self._rows for counts in self._counts] for shape in shapes
        ]
        places = self._best(fits)
        total = sum(fit[place] for fit, place in zip(fits, places, strict=True))
        if total <= sum(fit[place] for place, fit in enumerate(fits)):
            return None
        if any(fit[place] < GOOD_FIT for fit, place in zip(fits, places, strict=True)):
            return None
        return places

    def _best(self, fits: list[list[float]]) -> list[int]:
        """The places, each after the one before it, that fit best together."""
        width = len(self._counts)
        # best[n][c]: of the first n values, in columns before c. Taken: the last is in
        # c - 1
        best = [[0.0] * (width + 1)]
        taken = [[False] * (width + 1)]
        for fit in fits:
            row, took = [float("-inf")], [False]
            for column in range(width):
                here = best[-1][column] + fit[column]
                took.append(here > row[-1])
                row.append(max(here, row[-1]))
            best.append(row)
            taken.append(took)
        places = []
        column = width
        for took in reversed(taken[1:]):
            while not took[column]:
                column -= 1
            column -= 1
            places.append(column)
        return places[::-1]
