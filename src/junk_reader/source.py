"""One file to read: where it is, which member of an archive, and how much of it."""

import codecs
import io
import sys
from collections.abc import Callable, Generator, Iterator
from contextlib import contextmanager
from dataclasses import dataclass, replace
from functools import cached_property
from pathlib import Path, PurePosixPath
from typing import Any

from junk_reader.errors import Refused
from junk_reader.opening import DATA_SUFFIXES, Opened, open_data, open_file, plain_name
from junk_reader.text import Encoding, Line, find_encoding, read_lines, with_declared

START_BYTES = 1 << 20  # what declared_encoding() and the readers' begins() look at
# Codecs of text that no file is in: they take no "replace", or make rows of nothing
_NOT_FOR_FILES = frozenset({"idna", "punycode", "undefined"})


@dataclass(frozen=True, slots=False)
class Source:
    """The file a reader reads.

    - `member`: the file in an archive; None picks the largest data file
    - `most_bytes`: read only the start, for a preview
    - `suffixes`: the endings of data files, to choose a member by: data_suffixes()

    Raises TypeError when `most_bytes` is no int of 1 or more.
    """

    path: Path
    member: str | None = None
    most_bytes: int | None = None
    suffixes: tuple[str, ...] = DATA_SUFFIXES

    def __post_init__(self) -> None:
        most = self.most_bytes
        # Less would read all of an unpacked file into memory
        if most is not None and not (
            isinstance(most, int)
            and not isinstance(most, bool)
            and 1 <= most <= sys.maxsize
        ):
            raise TypeError(f"most_bytes must be an int of at least 1, not {most!r}")

    @cached_property
    def file_name(self) -> str:
        """Of the data: "users.csv" for dump.zip with data/users.csv.gz in it.

        Raises Refused when the file can't be opened as asked.
        """
        with open_data(self.path, self.member, suffixes=self.suffixes) as opened:
            name = opened.member or self.path.name
        return plain_name(PurePosixPath(name).name) or name

    @property
    def name(self) -> str:
        """file_name without its ending: the name of its table. "2023.Users.CSV" is
        "2023.Users". Raises as file_name does."""
        return PurePosixPath(self.file_name).stem

    @contextmanager
    def open(self) -> Iterator[Opened]:
        """The data unpacked, as a binary stream in `opened.stream`, closed at the end
        of the `with`. Raises Refused when it can't be opened as asked."""
        with open_data(self.path, self.member, suffixes=self.suffixes) as opened:
            most = self.most_bytes
            yield opened if most is None else start_of(opened, most)

    def find_encoding(
        self, chosen: str | None, declared: Callable[[bytes], str | None]
    ) -> Encoding:
        """The chosen one, or else found in the data, with what the start of it
        declares. Raises Refused when Python doesn't know the chosen one, or the file
        can't be opened."""
        if chosen:
            if "\0" in chosen:  # codecs takes it for a bad argument, not a name
                raise Refused(f"unknown encoding: {chosen!r}")
            try:
                name = codecs.lookup(chosen).name
                if name in _NOT_FOR_FILES:
                    raise Refused(f"{chosen!r} is not an encoding of files")
                "".encode(chosen)
            except LookupError as error:
                raise Refused(str(error)) from None
            return Encoding(name, chosen=True)
        with self.open() as opened:
            # A packed file, or the start of one, can only be read from its start
            if self.most_bytes or opened.compression or opened.total is None:
                found = find_encoding(opened.stream)
            else:
                with open_file(self.path) as file:
                    found = find_encoding(file, opened.total)
        with self.open() as opened:
            return with_declared(found, declared(opened.stream.read(START_BYTES)))

    @contextmanager
    def lines(self, encoding: Encoding, **options: Any) -> Iterator[Generator[Line]]:
        """read_lines() over the unpacked data; `options` are read_lines()'s. Raises
        Refused when the file can't be opened, or a line is too long."""
        with self.open() as opened:
            yield read_lines(opened.stream, encoding, **options)


def start_of(opened: Opened, most_bytes: int) -> Opened:
    """The first `most_bytes`, without half a character at the end."""
    data = opened.stream.read(most_bytes)
    is_cut = len(data) == most_bytes and bool(opened.stream.read(1))
    if is_cut:
        # Half a character would make the file seem to be no UTF-8. A whole one of 2 or
        # 3 bytes at the end goes too, which a preview can miss
        half = next(
            (size for size in (1, 2, 3) if size <= len(data) and data[-size] >= 0xC0), 0
        )
        data = data[: len(data) - half]
    return replace(opened, stream=io.BufferedReader(io.BytesIO(data)), is_cut=is_cut)
