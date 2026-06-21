"""XML files."""

from collections.abc import Generator, Iterator
from contextlib import contextmanager

from junk_reader.errors import Refused
from junk_reader.readers.base import Reader, reader
from junk_reader.readers.xml.parser import XmlParser, declared_encoding
from junk_reader.records import CleanRow, Record
from junk_reader.source import Source
from junk_reader.tables import Tables
from junk_reader.text import BLOCK_BYTES


@contextmanager
def _told_unreadable() -> Iterator[None]:
    """lxml makes text of a reference to no character that _repair() took to be in a
    CDATA section, and then can't read it."""
    try:
        yield
    except UnicodeDecodeError as error:
        raise Refused(f"it holds text that can't be read: {error.reason}") from None


@reader("xml")
class XmlReader(Reader):
    """`record_tag`: the name of the elements that are rows ("user"). None: those that
    are there more than once."""

    label = "XML"
    extensions = (".xml",)
    headers_first = False  # any record may have a new element

    def __init__(
        self,
        source: Source,
        tables: Tables,
        *,
        record_tag: str | None = None,
        encoding: str | None = None,
        table: str | None = None,
    ) -> None:
        if record_tag is not None and not (
            isinstance(record_tag, str) and 1 <= len(record_tag) <= 200
        ):
            raise TypeError(
                f"record_tag must be a str of 1 to 200 characters, not {record_tag!r}"
            )
        super().__init__(source, tables, encoding=encoding, table=table)
        self._record_tag = record_tag

    @classmethod
    def begins(cls, head: bytes) -> bool:
        return head.startswith(b"<")

    def declared_encoding(self, start: bytes) -> str | None:
        return declared_encoding(start)

    def read(self) -> Generator[Record | CleanRow]:
        source = self.source
        with (
            source.lines(self.encoding, most_chars=BLOCK_BYTES) as start,
            source.lines(self.encoding, most_chars=BLOCK_BYTES) as lines,
            _told_unreadable(),
        ):
            yield from XmlParser(
                start,
                lines,
                self.table,
                self.tables.note,
                record_tag=self._record_tag,
                is_start=source.most_bytes is not None,
            ).read()
