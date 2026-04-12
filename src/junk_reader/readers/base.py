"""Readers: how one kind of file is read. Each is a class, registered by name.

    @reader("csv")
    class CsvReader(Reader):
        label = "CSV, TSV and other delimited text"
        extensions = (".csv", ".tsv")

        def __init__(self, source, tables, *, delimiter: str | None = None, **common):
            super().__init__(source, tables, **common)

        def read(self) -> Generator[Record | CleanRow]: ...

The options of a reader are its keyword-only parameters. Other packages add readers by
the entry point group "junk_reader.readers".
"""

import errno
import inspect
import threading
import warnings
from abc import ABC, abstractmethod
from collections.abc import Callable, Generator
from contextlib import AbstractContextManager, nullcontext
from importlib import import_module
from importlib.metadata import EntryPoint, entry_points
from typing import Any, ClassVar

from junk_reader.opening import plain_name
from junk_reader.records import CleanRow, Record
from junk_reader.source import Source
from junk_reader.tables import Tables

HEAD_BYTES = 4096  # what begins() looks at
_BUILT_IN = (
    "junk_reader.readers.csv.reader",
    "junk_reader.readers.json.reader",
    "junk_reader.readers.xml.reader",
    "junk_reader.readers.sql.reader",
)


class Reader(ABC):
    """Reads one file, record by record. Subclass it and register the subclass with
    @reader("name").

    - `found`: what was found out besides the rows: {"encoding": "utf-8", …}
    - `resume_from`: what place() gave in an earlier reading that didn't end. read()
      then gives the records after it
    """

    name: ClassVar[str]  # set by @reader
    label: ClassVar[str]  # for people: "JSON and NDJSON"
    extensions: ClassVar[tuple[str, ...]]  # (".json", ".ndjson")
    # Options that are in `found` too, so a form can show what was found
    shown: ClassVar[tuple[str, ...]] = ()
    # Every column is known before the rows. False when any record may add one
    headers_first: ClassVar[bool] = True

    def __init__(
        self,
        source: Source,
        tables: Tables,
        *,
        encoding: str | None = None,
        table: str | None = None,
    ) -> None:
        """`encoding`: the file's, found when None. `table`: the name of its table, the
        file's name when None.

        Raises TypeError when `table` or `encoding` is no fit value, and Refused when
        Python has no such encoding.
        """
        if table is not None and not (isinstance(table, str) and 1 <= len(table) <= 63):
            raise TypeError(f"table must be a str of 1 to 63 characters, not {table!r}")
        if encoding is not None and not (
            isinstance(encoding, str)
            and len(encoding) <= 32
            and encoding.isascii()
            and encoding.isprintable()
        ):
            raise TypeError(
                f"encoding must be a name such as 'utf-8', not {encoding!r}"
            )
        self.source = source
        self.tables = tables
        self.found: dict[str, Any] = {}
        self.resume_from: dict[str, Any] | None = None
        self.table = table or source.name
        self.encoding = source.find_encoding(encoding, self.declared_encoding)
        tables.other = self.encoding.other
        self.found["encoding"] = self.encoding.name

    @classmethod
    @abstractmethod
    def begins(cls, head: bytes) -> bool:
        """Whether a file with these first bytes looks like one of its own. The head
        has no UTF-8 BOM and no white space before it. It must not raise."""

    def declared_encoding(self, start: bytes) -> str | None:
        """The encoding the start of the file says it has, or None. Called before the
        subclass's own __init__ has run. It must not raise."""
        return None

    def prepare(self) -> AbstractContextManager[Any]:
        """Entered before read(), and left after the last record. May raise Refused."""
        return nullcontext()

    @abstractmethod
    def read(self) -> Generator[Record | CleanRow]:
        """Every record, as it is read. What it opens is closed, also when the
        generator is closed early. Raises Refused when the file can't be read on."""

    def place(self) -> dict[str, Any] | None:
        """Where it is, right after the last record it gave, as JSON.

        {} (the default): it reads all again on a resume, and the records given before
        are passed over. None: it can't go on at all. It must not raise.
        """
        return {}


READERS: dict[str, type[Reader]] = {}
_loaded = False  # READERS may already hold readers registered before loading
# Re-entrant: a plugin may call load_readers() while it is loaded
_loading = threading.RLock()


def reader[R: type[Reader]](name: str) -> Callable[[R], R]:
    """A decorator that registers a Reader by what it reads: "csv", "json", …

    Gives the class as it is. Raises TypeError when the class is no Reader, has no
    read(), is registered already or by another name, or has an option that isn't
    keyword-only.
    """

    def register(cls: R) -> R:
        if not (isinstance(cls, type) and issubclass(cls, Reader)):
            raise TypeError(f"reader {name!r} is not a Reader")
        if inspect.isabstract(cls):
            raise TypeError(f"reader {name!r} has no read()")
        if "name" in vars(cls):
            raise TypeError(f"reader {name!r} has a name already: make a subclass")
        if name in READERS:
            raise TypeError(f"reader {name!r} is registered twice")
        for each in options(cls):
            if each.kind is not inspect.Parameter.KEYWORD_ONLY:
                raise TypeError(f"{cls.__name__}: {each.name!r} must come after a *")
        cls.name = name
        READERS[name] = cls
        return cls

    return register


def options(cls: type[Reader]) -> list[inspect.Parameter]:
    """The options of a reader: the parameters of __init__ after source and tables."""
    parameters = list(inspect.signature(cls.__init__).parameters.values())[3:]
    return [
        each for each in parameters if each.kind is not inspect.Parameter.VAR_KEYWORD
    ]


def load_readers() -> dict[str, type[Reader]]:
    """Every reader by name: those built in, and those of other packages, loaded once.

    A package that fails to load is left out, with a warning that names it, so that
    one broken package doesn't stop every reading. Errors of the system pass as they
    are, and the next call tries again.
    """
    global _loaded  # noqa: PLW0603 - loaded once per process
    with _loading:  # other threads wait until all are loaded
        if not _loaded:
            _loaded = True  # before: a plugin may call it while it is loaded
            try:
                for module in _BUILT_IN:
                    import_module(module)
                for point in entry_points(group="junk_reader.readers"):
                    _load(point)
            except BaseException:
                # Else the next call would go on without the readers not loaded
                _loaded = False
                raise
    return READERS


def _load(point: EntryPoint) -> None:
    try:
        point.load()
    except Exception as error:
        if isinstance(error, MemoryError) or _system_error(error):
            raise
        warnings.warn(
            f"the reader {point.name!r} ({point.value}) was left out, as it failed to"
            f" load: {error!r}",
            RuntimeWarning,
            stacklevel=4,
        )


def _system_error(error: BaseException) -> bool:
    """A disk that fails or no file handles left, not a package that is broken."""
    return isinstance(error, OSError) and error.errno in (
        errno.EMFILE,
        errno.ENFILE,
        errno.ENOMEM,
        errno.EIO,
    )


def data_suffixes() -> tuple[str, ...]:
    """Every ending that files of data have: (".csv", ".json", …)."""
    readers = list(load_readers().values())
    return tuple(each for cls in readers for each in cls.extensions)


def find_reader(file_name: str, head: bytes) -> str:
    """The name of the reader for a file: by its ending, else by its first bytes;
    "csv" when nothing else fits. Raises only what load_readers() raises."""
    # A copy: another thread may register a reader meanwhile
    readers = list(load_readers().items())
    lowered = plain_name(file_name).lower()
    for name, cls in readers:
        if lowered.endswith(cls.extensions):
            return name
    start = head[:HEAD_BYTES].removeprefix(b"\xef\xbb\xbf").lstrip()
    for name, cls in readers:
        if name != "csv" and cls.begins(start):
            return name
    return "csv"
