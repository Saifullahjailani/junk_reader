"""JSON and NDJSON files."""

from collections.abc import Generator
from typing import get_args

from junk_reader.readers.base import Reader, reader
from junk_reader.readers.json.parser import Format, JsonParser
from junk_reader.records import Record
from junk_reader.source import Source
from junk_reader.tables import Tables
from junk_reader.text import BLOCK_BYTES


@reader("json")
class JsonReader(Reader):
    """`format`: document, the lists in it are its tables; lines, each object or list
    is a record, one after another. `record_path`: the path of a list or object that
    is a table: "data.users"."""

    label = "JSON and NDJSON"
    extensions = (".json", ".ndjson", ".jsonl")
    headers_first = False  # any record may have a new key

    def __init__(
        self,
        source: Source,
        tables: Tables,
        *,
        format: Format = "auto",
        record_path: str | None = None,
        encoding: str | None = None,
        table: str | None = None,
    ) -> None:
        if format not in get_args(Format.__value__):
            raise TypeError("format must be auto, document or lines")
        if record_path is not None and not (
            isinstance(record_path, str) and 1 <= len(record_path) <= 300
        ):
            raise TypeError(
                'record_path must be a str of 1 to 300 characters such as "data.users",'
                f" not {record_path!r}"
            )
        super().__init__(source, tables, encoding=encoding, table=table)
        self._format: Format = format
        self._record_path = record_path

    @classmethod
    def begins(cls, head: bytes) -> bool:
        return head.startswith((b"[", b"{"))

    def read(self) -> Generator[Record]:
        is_ndjson = self.source.file_name.lower().endswith((".ndjson", ".jsonl"))
        with self.source.lines(
            self.encoding, most_chars=BLOCK_BYTES, keep_bytes=True
        ) as lines:
            yield from JsonParser(
                lines,
                self.table,
                self.tables.note,
                is_ndjson=is_ndjson,
                format=self._format,
                record_path=self._record_path,
            ).read()
