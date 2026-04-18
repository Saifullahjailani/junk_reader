"""Read rows from messy CSV, JSON, XML and SQL dumps, packed or not, as a stream, and
tell every issue on the way.

Reading:

- read(): a Stream of the rows of one file
- read_all(): the rows of many files, as one stream
- Stream: the rows of one file, with its tables, issues and place
- Row: one row of a table, as a Stream gives it
- TableSummary, Column: what a table holds once it is read
- Issue, IssueKind: what was wrong in a row, and how it was fixed
- DataType: what a column holds
- Refused: the error a file that can't be read raises
- PLACE_VERSION: the version of what Stream.place() gives

Your own reader:

- Reader: the base class of a reader
- reader(): the decorator that registers a Reader by name
- READERS: every registered Reader, by name
- load_readers(): loads the built-in readers and those of other packages
- find_reader(): the name of the reader for a file
- Source: the file a reader reads
- Tables: where a reader declares columns and notes issues
- Record, CleanRow: what a reader gives
- Field: a column a reader declares

__version__ is the version of the installed package.
"""

import importlib.metadata

from junk_reader.errors import Refused
from junk_reader.fields import DataType, Field
from junk_reader.issues import Issue, IssueKind
from junk_reader.readers.base import READERS, Reader, find_reader, load_readers, reader
from junk_reader.records import CleanRow, Column, Record, Row, TableSummary
from junk_reader.source import Source
from junk_reader.stream import PLACE_VERSION, Stream, read, read_all
from junk_reader.tables import Tables

try:
    __version__ = importlib.metadata.version("junk-reader")
except importlib.metadata.PackageNotFoundError:  # a copy of the source, not installed
    __version__ = "0+unknown"

__all__ = [
    "PLACE_VERSION",
    "READERS",
    "CleanRow",
    "Column",
    "DataType",
    "Field",
    "Issue",
    "IssueKind",
    "Reader",
    "Record",
    "Refused",
    "Row",
    "Source",
    "Stream",
    "TableSummary",
    "Tables",
    "find_reader",
    "load_readers",
    "read",
    "read_all",
    "reader",
]
