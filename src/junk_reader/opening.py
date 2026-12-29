"""Opening a file: through every compression and archive around it, as a stream.

Up to LAYERS layers are taken off, one by one: users.csv.gz, dump.tar.xz, a dump.sql.gz
in a zip. What each is comes from its first bytes, never from its name. Files are read
as streams and never extracted. Zip and tar are read with Python's own modules; 7z, RAR,
CAB, cpio, ar, XAR and LHA with libarchive.

What can't be read is Refused, with the reason: it is never a file that ends early.
Everything that is unpacked is held to a size limit, as files may be bombs.
"""

import bz2
import contextlib
import ctypes
import errno
import gzip
import io
import lzma
import os
import stat
import sys
import tarfile
import zipfile
import zlib
from collections.abc import Callable, Generator, Iterable, Iterator
from contextlib import ExitStack, closing
from dataclasses import dataclass
from enum import StrEnum
from functools import cache, partial
from io import BufferedReader
from pathlib import Path
from typing import Any, BinaryIO, cast

from junk_reader.errors import Refused, shown

if sys.version_info >= (3, 14):
    from compression import zstd
else:
    from backports import zstd

LAYERS = 4  # compressions and archives, one in the other
BUFFER_BYTES = 1 << 20
HEAD = 512  # what tells what a stream is: the "ustar" of a tar is at 257
MAX_LISTED = 10_000  # files of an archive to choose from. Any other can be chosen too
LIST_BYTES = 64 << 20  # read of an archive to list it, where that reads it through
# What is unpacked of a file, at any layer, and gets larger than this many times its
# packed size is a bomb
MAX_RATIO = 400
ALWAYS_FINE = 1 << 28  # up to this size, whatever its ratio
MAX_DIRECTORY = 16 << 20  # of a zip: zipfile holds about 9 times this in memory
# What a decompressor may hold: xz -9 needs 65 MiB, zstd --long 128 MiB
MAX_WINDOW = 1 << 28
# The endings of data files that the built-in readers read; other readers add theirs
DATA_SUFFIXES = (
    *(".csv", ".tsv", ".tab", ".psv", ".txt"),
    *(".json", ".ndjson", ".jsonl", ".xml", ".sql", ".dump", ".pgdump"),
)

ARCHIVE_SUFFIXES = (
    ".zip",
    ".tar",
    ".7z",
    ".rar",
    ".cab",
    ".cpio",
    ".xar",
    ".lha",
    ".lzh",
)
# Files that come with the data, and aren't it: README.txt, LICENSE, CHANGELOG.md
NOTES = {
    *("readme", "read_me", "read-me", "license", "licence", "changelog", "changes"),
    *("copying", "authors", "notice"),
}
_PART_BYTES = 1 << 17  # read at a time by a decompressor of streams one after another


class Archive(StrEnum):
    """A file with files in it."""

    ZIP = "zip"
    TAR = "tar"
    SEVEN_ZIP = "7z"
    RAR = "rar"
    CAB = "cab"
    CPIO = "cpio"
    AR = "ar"
    XAR = "xar"
    LHA = "lha"


_MAGIC = {
    Archive.ZIP: (b"PK\x03\x04", b"PK\x05\x06"),  # the second: an empty one
    Archive.SEVEN_ZIP: (b"7z\xbc\xaf\x27\x1c",),
    Archive.RAR: (b"Rar!\x1a\x07\x00", b"Rar!\x1a\x07\x01\x00"),  # RAR 4 and 5
    Archive.CAB: (b"MSCF\x00\x00\x00\x00",),
    Archive.AR: (b"!<arch>\n",),
    Archive.XAR: (b"xar!\x00\x1c",),
}
_HEX = frozenset(b"0123456789abcdefABCDEF")
_OCTAL = frozenset(b"01234567")

# What zipfile and tarfile raise for a broken file. The file itself is opened outside of
# them: too many open files, say, isn't its fault
_ZIP_ERRORS = (
    zipfile.BadZipFile,
    UnicodeDecodeError,
    NotImplementedError,
    zlib.error,
    lzma.LZMAError,
    EOFError,
    OSError,
)
_TAR_ERRORS = (tarfile.TarError, EOFError, OSError)
MAX_TAR_HEADER = 1 << 20  # of a long name or pax header of a tar
_LONG_HEADERS = (
    *(tarfile.XHDTYPE, tarfile.XGLTYPE, tarfile.SOLARIS_XHDTYPE),
    *(tarfile.GNUTYPE_LONGNAME, tarfile.GNUTYPE_LONGLINK),
)
# How a name that isn't UTF-8 is read: caf\xe9.csv. It can be sent as JSON, and chosen
# again
_NAMES = "backslashreplace"

type _Opener = Callable[[BinaryIO], BinaryIO]
_NO_WAIT = getattr(os, "O_NONBLOCK", 0)  # a FIFO would wait for a writer to open it


# Streams ------------------------------------------------------------------------------


@contextlib.contextmanager
def _told(what: str, errors: tuple[type[Exception], ...]) -> Generator[None]:
    """These errors, from reading `what`, as a reason for people."""
    try:
        yield
    except errors as error:
        if system := _system_error(error):
            raise system from None
        raise Refused(f"the {what} can't be read: {shown(error)}") from error


def _system_error(error: BaseException | None) -> OSError | None:
    """The error of the system that this one comes of, if any: a disk that fails. Bad
    data gives none, or EINVAL when it says to go before the start of the file."""
    while error is not None:
        if isinstance(error, OSError) and error.errno not in (None, errno.EINVAL):
            return error
        error = error.__cause__ or error.__context__
    return None


def open_file(path: Path) -> BinaryIO:
    """Refused when it is no regular file: a FIFO waits for a writer, and a device such
    as /dev/urandom never ends."""
    file = open(path, "rb", opener=_opener)  # noqa: SIM115 - closed by the caller
    try:
        if not stat.S_ISREG(os.fstat(file.fileno()).st_mode):
            raise Refused("it is not a regular file")
        if _NO_WAIT:
            os.set_blocking(file.fileno(), True)
    except BaseException:
        file.close()
        raise
    return file


def _opener(path: str, flags: int) -> int:
    return os.open(path, flags | _NO_WAIT)


def _most_bytes(packed_bytes: int) -> int:
    return max(ALWAYS_FINE, packed_bytes * MAX_RATIO)


def _libarchive(what: str = "file") -> Any:
    """Imported when needed, as it loads the system's libarchive, which may be missing."""
    try:
        import libarchive  # noqa: PLC0415
    except (ImportError, OSError, AttributeError, TypeError) as error:
        raise Refused(
            f"the {what} can't be read without the libarchive library: install it (on "
            "Debian or Ubuntu, apt install libarchive13), or set LIBARCHIVE to its path "
            f"({error})"
        ) from None
    return libarchive


class _Feed:
    """A stream for libarchive. What reading it raises is kept, to be raised again: in a
    ctypes callback it would be printed, and libarchive given the last bytes again."""

    def __init__(self, stream: BinaryIO) -> None:
        self._stream = stream
        self.error: BaseException | None = None

    def seekable(self) -> bool:
        return False

    def readinto(self, buffer: Any) -> int:
        try:
            data = self._stream.read(len(buffer))
        except BaseException as error:
            self.error = error
            return -1  # libarchive stops at once
        buffer[: len(data)] = data
        return len(data)


@contextlib.contextmanager
def _told_by_libarchive(what: str, feed: _Feed | None = None) -> Generator[None]:
    """Its errors as a reason for people, in its own words, or what the feed raised."""
    archive_error = _libarchive(what).ArchiveError
    try:
        yield
    except archive_error as error:
        if feed is None or feed.error is None:
            message = error.msg
            if isinstance(message, bytes):
                message = message.decode("utf-8", "replace")
            reason = str(message or "").strip().rstrip(".")
            raise Refused(
                f"the {what} can't be read: {reason or 'it is broken or encrypted'}"
            ) from error
    if feed is not None and feed.error is not None:
        raise feed.error


class _ReadThrough(io.RawIOBase):
    """Reads another stream, by _read(). Closing it leaves the other one open."""

    def __init__(self, stream: BinaryIO) -> None:
        self._stream = stream

    def readable(self) -> bool:
        return True

    def readinto(self, buffer: Any) -> int:
        data = self._read(len(buffer))
        buffer[: len(data)] = data
        return len(data)

    def _read(self, size: int) -> bytes:
        return self._stream.read(size)


def _buffered(stream: io.RawIOBase) -> BufferedReader:
    return BufferedReader(stream, BUFFER_BYTES)


class Counted(_ReadThrough):
    """Counts the bytes that were read."""

    def __init__(self, stream: BinaryIO) -> None:
        super().__init__(stream)
        self.count = 0

    def _read(self, size: int) -> bytes:
        data = self._stream.read(size)
        self.count += len(data)
        return data


class Guarded(Counted):
    """What is unpacked. It is refused when it gets too large for its packed size."""

    def __init__(
        self, stream: BinaryIO, packed_bytes: int, what: str = "file in the archive"
    ) -> None:
        super().__init__(stream)
        self._most = _most_bytes(packed_bytes)
        self._what = what

    def _read(self, size: int) -> bytes:
        data = super()._read(size)
        if self.count > self._most:
            raise Refused(f"the {self._what} inflates past the size limit (a bomb?)")
        return data


class _Prefixed(_ReadThrough):
    """Gives the first bytes back, which were read to see what the stream is."""

    def __init__(self, head: bytes, rest: BinaryIO) -> None:
        super().__init__(rest)
        self._head = head

    def _read(self, size: int) -> bytes:
        if not self._head:
            return self._stream.read(size)
        data, self._head = self._head[:size], self._head[size:]
        return data


class _Checked(_ReadThrough):
    """Its errors for broken data are told as a reason."""

    def __init__(
        self, stream: BinaryIO, what: str, errors: tuple[type[Exception], ...]
    ) -> None:
        super().__init__(stream)
        self._what, self._errors = what, errors

    def _read(self, size: int) -> bytes:
        with _told(self._what, self._errors):
            return self._stream.read(size)


class _Streams(io.RawIOBase):
    """Compressed streams one after another, as pbzip2 and `cat a.bz2 b.bz2` make them.
    Python's BZ2File and LZMAFile take a broken one after the first for the end."""

    def __init__(self, stream: BinaryIO, new: Callable[[], Any]) -> None:
        self._stream, self._new = stream, new
        self._unpacker = new()

    def readable(self) -> bool:
        return True

    def readinto(self, buffer: Any) -> int:
        while True:
            data = b""
            if self._unpacker.eof:
                data = self._unpacker.unused_data or self._stream.read(_PART_BYTES)
                # They may be filled up with zeros
                while data and not (data := data.lstrip(b"\0")):
                    data = self._stream.read(_PART_BYTES)
                if not data:
                    return 0
                self._unpacker = self._new()
            elif self._unpacker.needs_input:
                data = self._stream.read(_PART_BYTES)
                if not data:
                    raise EOFError("it ends too early")
            if out := self._unpacker.decompress(data, len(buffer)):
                buffer[: len(out)] = out
                return len(out)


def _unpacked_streams(stream: BinaryIO, new: Callable[[], Any]) -> BinaryIO:
    """`new` makes the decompressor of one stream: bz2.BZ2Decompressor."""
    return cast(BinaryIO, BufferedReader(_Streams(stream, new)))


# libarchive ---------------------------------------------------------------------------


def _format_of(kind: Archive, head: bytes) -> str:
    """What libarchive calls it. Left to guess, it takes plain text for an archive."""
    if kind is Archive.RAR:
        return "rar5" if head.startswith(b"Rar!\x1a\x07\x01") else "rar"
    return "7zip" if kind is Archive.SEVEN_ZIP else kind.value


def _read_with_libarchive(
    source: Path | _Feed, format_name: str, filter_name: str = "none"
) -> Any:
    """A path, in which it can go back and skip, or a stream, read once from its start.
    Compressions are unpacked before, and only by name: else libarchive runs programs
    such as lrzip, found on the PATH, for what it finds in the data."""
    if isinstance(source, Path):
        return _libarchive().file_reader(str(source), format_name, filter_name)
    return _libarchive().stream_reader(source, format_name, filter_name)


def _entries(
    archive: Any, packed_bytes: int, what: str, *, read_through: bool = False
) -> Generator[Any]:
    """Each file in the archive. Passing over one can unpack it: all that are passed over
    are held to the size limit, by their sizes, before they are unpacked.

    `read_through`: what is passed over is read, not skipped.
    """
    most, passed = _most_bytes(packed_bytes), 0
    for entry in archive:
        yield entry
        passed += max(entry.size or 0, 0)
        unpacked = _libarchive().ffi.filter_bytes(archive._pointer, 0)
        if max(passed, unpacked) > most:
            raise Refused(f"the {what} inflates past the size limit (a bomb?)")
        if read_through:
            for _ in entry.get_blocks():
                pass


def _name_of(entry: Any) -> str:
    """As UTF-8, else its bytes as they are, whatever the locale: libarchive-c's
    pathname reads a name in the locale, which turns UTF-8 to mojibake in the C one."""
    pointer = entry._entry_p
    name = _utf8_name()(pointer) or _libarchive().ffi.entry_pathname(pointer)
    return (name or b"").decode("utf-8", _NAMES)


@cache
def _utf8_name() -> Any:
    """archive_entry_pathname_utf8, which libarchive-c leaves out."""
    function = _libarchive().ffi.libarchive.archive_entry_pathname_utf8
    function.argtypes, function.restype = [ctypes.c_void_p], ctypes.c_char_p
    return function


class _LibarchiveStream(io.RawIOBase):
    """One file in an archive that libarchive reads, or what is in a compressed stream
    (the format "raw"). The archive is open until this is closed."""

    def __init__(
        self,
        source: Path | BinaryIO,
        wanted: str | None,
        format_name: str,
        what: str,
        *,
        packed_bytes: int = 0,
        suffixes: tuple[str, ...] = DATA_SUFFIXES,
        filter_name: str = "none",
    ) -> None:
        self._stack = ExitStack()
        self._feed = None if isinstance(source, Path) else _Feed(source)
        self._what = what
        self._left = b""
        try:
            with _told_by_libarchive(what, self._feed):
                archive = self._stack.enter_context(
                    _read_with_libarchive(
                        self._feed or cast(Path, source), format_name, filter_name
                    )
                )
                self._find(archive, wanted, format_name, packed_bytes, suffixes)
        except BaseException:
            self._stack.close()
            raise

    def _find(
        self,
        archive: Any,
        wanted: str | None,
        format_name: str,
        packed_bytes: int,
        suffixes: tuple[str, ...],
    ) -> None:
        # libarchive 3.7 fails to read on after it skips a file of n MiB in a 7z
        read_through = format_name == "7zip"
        for entry in _entries(
            archive, packed_bytes, self._what, read_through=read_through
        ):
            name = _name_of(entry)
            if format_name == "raw" or (
                entry.isfile and _is_wanted(name, wanted, suffixes)
            ):
                self.name: str = name
                self.size: int | None = entry.size
                self._blocks: Iterator[bytes] = iter(entry.get_blocks())
                return
        if wanted is not None:
            raise Refused(f"no file {shown(repr(wanted))} in the {self._what}")
        raise Refused(
            f"the {self._what} holds no data file junk-reader knows by its name"
        )

    def readable(self) -> bool:
        return True

    def readinto(self, buffer: Any) -> int:
        with _told_by_libarchive(self._what, self._feed):
            while not self._left:
                block = next(self._blocks, None)
                if block is None:
                    return 0
                self._left = block
        size = min(len(buffer), len(self._left))
        buffer[:size] = self._left[:size]
        self._left = self._left[size:]
        return size

    def close(self) -> None:
        self._stack.close()
        super().close()


def _unpacked_by_libarchive(stream: BinaryIO, what: str, filter_name: str) -> BinaryIO:
    """For a compressor that Python has no module for."""
    unpacked = _LibarchiveStream(stream, None, "raw", what, filter_name=filter_name)
    return cast(BinaryIO, unpacked)


def _files_by_libarchive(
    source: Path | BinaryIO, format_name: str, what: str, packed_bytes: int
) -> Generator[tuple[str, int, int]]:
    """Each file: its name, its size, and how far into the archive it was met. A path
    may be compressed, and is taken off by libarchive; a stream is not."""
    feed = None if isinstance(source, Path) else _Feed(source)
    filter_name = "none" if feed else "all"
    with (
        _told_by_libarchive(what, feed),
        _read_with_libarchive(
            feed or cast(Path, source), format_name, filter_name
        ) as archive,
    ):
        for entry in _entries(archive, packed_bytes, what):
            if entry.isfile:
                yield _name_of(entry), entry.size or 0, archive.bytes_read


# Compressors --------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class _Compressor:
    name: str
    magic: tuple[bytes, ...]
    suffixes: tuple[str, ...]  # what it adds to a name: users.csv.gz is a users.csv
    open: _Opener
    errors: tuple[
        type[Exception], ...
    ]  # what its stream raises when the data is broken


_COMPRESSORS: dict[str, _Compressor] = {}


def _compressor(
    name: str,
    *,
    magic: tuple[bytes, ...],
    suffixes: tuple[str, ...],
    errors: tuple[type[Exception], ...] = (),
) -> Callable[[_Opener], _Opener]:
    def register(opener: _Opener) -> _Opener:
        _COMPRESSORS[name] = _Compressor(name, magic, suffixes, opener, errors)
        return opener

    return register


@_compressor(
    "gzip",
    magic=(b"\x1f\x8b",),
    suffixes=(".gz", ".tgz"),
    # Any other OSError isn't the file's fault
    errors=(gzip.BadGzipFile, EOFError, zlib.error),
)
def _open_gzip(stream: BinaryIO) -> BinaryIO:
    return cast(BinaryIO, gzip.GzipFile(fileobj=stream, mode="rb"))


@_compressor(
    "bz2",
    magic=(b"BZh",),
    suffixes=(".bz2", ".tbz2", ".tbz"),
    errors=(OSError, EOFError),
)
def _open_bz2(stream: BinaryIO) -> BinaryIO:
    return _unpacked_streams(stream, bz2.BZ2Decompressor)


@_compressor(
    "xz",
    magic=(b"\xfd7zXZ\x00",),
    suffixes=(".xz", ".txz"),
    errors=(lzma.LZMAError, EOFError),
)
def _open_xz(stream: BinaryIO) -> BinaryIO:
    return _unpacked_streams(
        stream, partial(lzma.LZMADecompressor, memlimit=MAX_WINDOW)
    )


# How a .lzma file starts: its properties (0x5d, the usual ones), then the size of its
# dictionary, 64 KB or 1 to 64 MB. No text starts so
_LZMA_SIZES = (1 << 16, *(1 << power for power in range(20, 27)))


@_compressor(
    "lzma",
    magic=tuple(b"\x5d" + size.to_bytes(4, "little") for size in _LZMA_SIZES),
    suffixes=(".lzma", ".tlzma"),
    errors=(lzma.LZMAError, EOFError),
)
def _open_lzma(stream: BinaryIO) -> BinaryIO:
    """The format from before xz."""
    return _unpacked_streams(
        stream, partial(lzma.LZMADecompressor, lzma.FORMAT_ALONE, MAX_WINDOW)
    )


@_compressor(
    "zstd",
    # Or a frame to be skipped, as pzstd writes one first
    magic=(
        b"\x28\xb5\x2f\xfd",
        *(bytes([n]) + b"\x2a\x4d\x18" for n in range(0x50, 0x60)),
    ),
    suffixes=(".zst", ".tzst"),
    errors=(zstd.ZstdError, EOFError),
)
def _open_zstd(stream: BinaryIO) -> BinaryIO:
    window: dict[int, int] = {
        zstd.DecompressionParameter.window_log_max: MAX_WINDOW.bit_length() - 1
    }
    return cast(BinaryIO, zstd.ZstdFile(stream, options=window))


@_compressor("lzip", magic=(b"LZIP",), suffixes=(".lz", ".tlz"))
def _open_lzip(stream: BinaryIO) -> BinaryIO:
    _refuse_program("lzip file", "liblzma")
    return _unpacked_by_libarchive(stream, "lzip file", "lzip")


@_compressor("lz4", magic=(b"\x04\x22\x4d\x18",), suffixes=(".lz4", ".tlz4"))
def _open_lz4(stream: BinaryIO) -> BinaryIO:
    _refuse_program("lz4 file", "liblz4")
    return _unpacked_by_libarchive(stream, "lz4 file", "lz4")


# What libarchive takes these compressions off with. Without it, it runs a program
_LIBRARIES = {
    "gzip": "zlib",
    "bz2": "bz2lib",
    "xz": "liblzma",
    "lzma": "liblzma",
    "lzip": "liblzma",
    "zstd": "libzstd",
    "lz4": "liblz4",
}


def _takes_off(layers: list[str], what: str) -> bool:
    """Whether libarchive has a library of its own for each of these compressions."""
    built = _built_with(what)
    return all(_LIBRARIES.get(each, "") in built for each in layers)


def _refuse_program(what: str, library: str) -> None:
    """A libarchive without `library` runs a program of that name found on the PATH,
    which may be anyone's."""
    if library not in _built_with(what):
        raise Refused(
            f"the {what} can't be read: this libarchive has no {library}, and"
            " junk-reader runs no program to unpack it"
        )


@cache
def _built_with(what: str) -> str:
    """The libraries libarchive has: "libarchive 3.7.4 zlib/1.2.12 liblzma/5.4.3"."""
    details = getattr(_libarchive(what).ffi.libarchive, "archive_version_details", None)
    if details is None:  # before libarchive 3.3: what it has can't be known
        return ""
    details.restype = ctypes.c_char_p
    return bytes(details() or b"").decode(errors="replace")


@_compressor("compress", magic=(b"\x1f\x9d",), suffixes=(".z", ".taz"))
def _open_compress(stream: BinaryIO) -> BinaryIO:
    return _unpacked_by_libarchive(stream, ".Z file", "compress")


_PACKED_SUFFIXES = (
    *ARCHIVE_SUFFIXES,
    *(suffix for known in _COMPRESSORS.values() for suffix in known.suffixes),
)


# What a file is -----------------------------------------------------------------------


def _compressor_of(head: bytes) -> str | None:
    """The longest match wins: one format may start as another does."""
    found = [
        (len(prefix), known.name)
        for known in _COMPRESSORS.values()
        for prefix in known.magic
        if head.startswith(prefix)
    ]
    return max(found)[1] if found else None


def _kind_of(head: bytes) -> str | None:
    """The compressor or archive that a stream with these first bytes is."""
    if kind := _compressor_of(head):
        return kind
    for archive, magic in _MAGIC.items():
        if head.startswith(magic):
            return archive
    if head[257:262] == b"ustar":
        return Archive.TAR
    if _is_cpio(head):
        return Archive.CPIO
    return Archive.LHA if _is_lha(head) else None


def _is_cpio(head: bytes) -> bool:
    """By all of its header: a CSV of numbers can begin with 070701."""
    if head[:6] in (b"070701", b"070702"):
        return len(head) >= 110 and set(head[6:110]) <= _HEX
    return head[:6] == b"070707" and len(head) >= 76 and set(head[6:76]) <= _OCTAL


def _is_lha(head: bytes) -> bool:
    """By its method, as "-lh5-", and the level of its header, a byte no text has."""
    return (
        len(head) >= 22
        and head[2:4] == b"-l"
        and head[4] in b"hz"
        and head[5] in b"01234567dsz"
        and head[6:7] == b"-"
        and head[20] <= 3
    )


def compression_of(path: Path) -> str | None:
    """The outer layer, by the first bytes: "gzip", "zip", or None."""
    with open_file(path) as file:
        return _kind_of(file.read(HEAD))


# Names --------------------------------------------------------------------------------


def plain_name(name: str) -> str:
    """Without the endings of archives and compressions: "users.csv.gz" is "users.csv"."""
    while ending := next(
        (each for each in _PACKED_SUFFIXES if name.lower().endswith(each)), None
    ):
        name = name[: -len(ending)]
    return name


def _is_junk(name: str) -> bool:
    """What macOS and Windows leave in archives."""
    *folders, base = name.split("/")
    return (
        "__MACOSX" in folders
        or base.startswith("._")
        or base in ("", ".DS_Store", "Thumbs.db", "desktop.ini")
    )


def _is_data(name: str, suffixes: tuple[str, ...]) -> bool:
    """Whether a file has a name as data has: users.csv or dump.sql.gz, no README.txt."""
    if _is_junk(name):
        return False
    base = plain_name(name).rsplit("/", 1)[-1].lower()
    return base.endswith(suffixes) and base.split(".", 1)[0] not in NOTES


def _choose(files: Iterable[tuple[str, int]], suffixes: tuple[str, ...]) -> str:
    """The file to read when nobody chose one: the largest with the name of data, or
    else the largest if it is packed. Refused, naming the largest, when none of these,
    as a tar is."""
    largest: dict[bool, tuple[int, str]] = {}  # by whether it is data
    for name, size in files:
        if _is_junk(name):
            continue
        is_data = _is_data(name, suffixes)
        if is_data not in largest or size > largest[is_data][0]:
            largest[is_data] = (size, name)
    if not largest:
        raise Refused("the archive holds no files")
    packed = largest.get(False, (0, ""))[1]
    if True not in largest and not packed.lower().endswith(_PACKED_SUFFIXES):
        raise Refused(
            "the archive holds no data file junk-reader knows by its name; choose one "
            f"({shown(largest[False][1])})"
        )
    return largest[True][1] if True in largest else packed


def _is_wanted(name: str, wanted: str | None, suffixes: tuple[str, ...]) -> bool:
    """In an archive that is read once, and can't go back: the first data file will do."""
    return _is_data(name, suffixes) if wanted is None else name == wanted


# Reading ------------------------------------------------------------------------------


@dataclass(slots=True)
class Opened:
    """The data of a file, unpacked.

    - `compression`: the layers outside in: "zip+gzip", None for plain data
    - `member`: the file in the innermost archive; `chosen`: in the first archive
    - `total`: what position() counts up to, when it is known
    - `counted`: what position() reads its count from
    """

    stream: BufferedReader
    compression: str | None
    member: str | None
    chosen: str | None
    total: int | None
    is_cut: bool = False
    counted: Counted | None = None

    def position(self) -> int:
        """Bytes of the file read so far, to tell how far it is."""
        return 0 if self.counted is None else self.counted.count


def _peek(stream: BinaryIO) -> tuple[bytes, BufferedReader]:
    head = b""
    while len(head) < HEAD and (more := stream.read(HEAD - len(head))):
        head += more
    return head, _buffered(_Prefixed(head, stream))


def _unpack(
    stream: BinaryIO, layers: list[str], keep: list[Any], packed_bytes: int
) -> tuple[bytes, Archive | None, BufferedReader]:
    """The stream out of every compressor it is in, and which archive it then is, if
    any. `packed_bytes`: the size of the file, that each may unpack MAX_RATIO times.

    Each compressor is added to `layers`. Every stream made is added to `keep`: one that
    nothing holds would close what is under it.
    """
    while len(layers) < LAYERS:
        head, peeked = _peek(stream)
        keep.append(peeked)
        kind = _kind_of(head)
        if kind is None or kind in Archive:
            return head, Archive(kind) if kind else None, peeked
        layers.append(kind)
        known = _COMPRESSORS[kind]
        unpacked = known.open(cast(BinaryIO, peeked))
        keep.append(unpacked)
        checked = _Checked(unpacked, f"{kind} file", known.errors)
        stream = cast(
            BinaryIO, Guarded(cast(BinaryIO, checked), packed_bytes, f"{kind} file")
        )
    head, peeked = _peek(stream)
    keep.append(peeked)
    if kind := _kind_of(head):
        raise Refused(f"it is packed more than {LAYERS} times: there is a {kind} in it")
    return head, None, peeked


def _close(streams: list[Any]) -> None:
    for each in reversed(streams):
        with contextlib.suppress(Exception):  # they may be broken
            each.close()


def _refuse_unseekable(kind: Archive, outer: list[str]) -> None:
    """What these hold is listed at their end, and a stream can't go there first."""
    if kind in (Archive.ZIP, Archive.SEVEN_ZIP) and outer:
        raise Refused(
            f"a {kind} inside a compressed file or another archive can't be read as a "
            "stream: unpack the outer layer first"
        )


@contextlib.contextmanager
def open_data(
    path: Path, member: str | None = None, *, suffixes: tuple[str, ...] = DATA_SUFFIXES
) -> Iterator[Opened]:
    """Every stream it opens is closed when it is left, also on an error.

    `member`: the file to read in the first archive; None chooses the largest data file.
    `suffixes`: the endings of data files, to choose by.

    Raises Refused for data that can't be read: broken, encrypted, a bomb, packed more
    than LAYERS times. Errors of the system pass as they are.
    """
    streams: list[Any] = []
    try:
        yield _Opening(path, streams, suffixes).open(member)
    finally:
        _close(streams)


class _Opening:
    def __init__(
        self, path: Path, streams: list[Any], suffixes: tuple[str, ...]
    ) -> None:
        self._path = path
        self._streams = streams  # every one that is opened, to be closed
        self._suffixes = suffixes
        self._counted = Counted(self._open_file())
        self._size = path.stat().st_size
        self._total: int | None = self._size

    def _open_file(self) -> BinaryIO:
        file = open_file(self._path)
        self._streams.append(file)
        return file

    def open(self, wanted: str | None) -> Opened:
        stream: BufferedReader = _buffered(self._counted)
        layers: list[str] = []
        name: str | None = None
        chosen: str | None = None
        while True:
            head, kind, stream = _unpack(
                cast(BinaryIO, stream), layers, self._streams, self._size
            )
            if kind is None:
                break
            _refuse_unseekable(kind, layers)
            is_first = chosen is None
            layers.append(kind)
            if kind is Archive.ZIP:
                name, stream = self._open_zip(wanted)
            elif kind is Archive.TAR:
                name, stream = self._open_tar(stream, wanted, chosen)
            else:
                # The first one is read from the file, where libarchive can go back. It
                # takes the compressors around it off itself, if it has their libraries
                is_path = is_first and _takes_off(layers[:-1], f"{kind} archive")
                source = self._path if is_path else cast(BinaryIO, stream)
                name, stream = self._open_other(
                    source, wanted, kind, _format_of(kind, head)
                )
            self._streams.append(stream)
            chosen = chosen or name
            wanted = None
        return Opened(
            stream,
            "+".join(layers) or None,
            name,
            chosen,
            self._total,
            counted=self._counted,
        )

    def _open_zip(self, wanted: str | None) -> tuple[str, BufferedReader]:
        """Read from the file itself, in which zipfile can go back."""
        file = self._open_file()
        with _told("zip file", _ZIP_ERRORS):
            archive = _zip(file)
            self._streams.append(archive)
            files: dict[str, zipfile.ZipInfo] = {}
            for each in archive.infolist():
                if not each.is_dir():  # a name given twice is its first file, as in tar
                    files.setdefault(each.filename, each)
            if not files:
                raise Refused("the zip file is empty")
            if wanted is None:
                wanted = _choose(
                    ((name, each.file_size) for name, each in files.items()),
                    self._suffixes,
                )
            if wanted not in files:
                raise Refused(f"no file {shown(repr(wanted))} in the archive")
            info = files[wanted]
            if info.flag_bits & 0x1:
                raise Refused(
                    f"the zip file can't be read: {shown(info.filename)} in it is encrypted"
                )
            member = archive.open(info)
        self._streams.append(member)
        checked = _Checked(cast(BinaryIO, member), "zip file", _ZIP_ERRORS)
        return info.filename, self._count(
            Guarded(cast(BinaryIO, checked), info.compress_size), info.file_size
        )

    def _open_tar(
        self, stream: BufferedReader, wanted: str | None, inside: str | None
    ) -> tuple[str, BufferedReader]:
        with _told("tar archive", _TAR_ERRORS):
            # Closed with the others, in the end
            tar = _tar(stream)
            self._streams.append(tar)
            name, member = _find_in_tar(tar, wanted, inside, self._suffixes)
        self._streams.append(member)
        checked = _Checked(member, "tar archive", _TAR_ERRORS)
        # A sparse file has holes that come out as zeros
        return name, _buffered(Guarded(cast(BinaryIO, checked), self._size))

    def _open_other(
        self,
        source: Path | BinaryIO,
        wanted: str | None,
        kind: Archive,
        format_name: str,
    ) -> tuple[str, BufferedReader]:
        what = f"{kind} archive"
        if wanted is None and isinstance(source, Path):  # it can be read twice
            files = _files_by_libarchive(source, format_name, what, self._size)
            with closing(files):
                wanted = _choose(
                    ((name, size) for name, size, _ in files), self._suffixes
                )
        member = _LibarchiveStream(
            source,
            wanted,
            format_name,
            what,
            packed_bytes=self._size,
            suffixes=self._suffixes,
            filter_name="all" if isinstance(source, Path) else "none",
        )
        self._streams.append(member)
        guarded = Guarded(cast(BinaryIO, member), self._size)
        if isinstance(source, Path):
            return member.name, self._count(guarded, member.size)
        return member.name, _buffered(guarded)

    def _count(self, stream: Counted, total: int | None) -> BufferedReader:
        """The file isn't read through the first counter: count what comes out of it."""
        self._counted, self._total = stream, total
        return _buffered(stream)


def _zip(file: BinaryIO) -> zipfile.ZipFile:
    """Refused when it lists more files than zipfile can hold in memory."""
    end = zipfile._EndRecData(file)  # type: ignore[attr-defined]
    if end and end[zipfile._ECD_SIZE] > MAX_DIRECTORY:  # type: ignore[attr-defined]
        raise Refused(
            "the zip file lists too many files: their list is larger than "
            f"{MAX_DIRECTORY >> 20} MiB"
        )
    return zipfile.ZipFile(file)


class _TarInfo(tarfile.TarInfo):
    """Refuses a long name or pax header past MAX_TAR_HEADER: tarfile reads it whole."""

    def _proc_member(self, tar: tarfile.TarFile) -> tarfile.TarInfo:
        if self.type in _LONG_HEADERS and self.size > MAX_TAR_HEADER:
            raise Refused(
                f"the tar archive can't be read: a header of {self.size:,} bytes"
            )
        return super()._proc_member(tar)  # type: ignore[misc, no-any-return]


def _tar(stream: BufferedReader) -> tarfile.TarFile:
    """Read once, from its start."""
    return tarfile.open(
        fileobj=stream, mode="r|", encoding="utf-8", errors=_NAMES, tarinfo=_TarInfo
    )


def _members(tar: tarfile.TarFile) -> Generator[tarfile.TarInfo]:
    """Each one, without keeping them all as tarfile does: there may be millions."""
    while (member := tar.next()) is not None:
        tar.members.clear()  # type: ignore[attr-defined]
        yield member


def _find_in_tar(
    tar: tarfile.TarFile,
    wanted: str | None,
    inside: str | None,
    suffixes: tuple[str, ...],
) -> tuple[str, BinaryIO]:
    """A stream can't go back to the largest file: it is the first data file, or none.

    `inside`: the file of the first archive that this tar is.
    """
    other: str | None = None
    for member in _members(tar):
        if not member.isfile():
            continue
        if _is_wanted(member.name, wanted, suffixes):
            return member.name, cast(BinaryIO, tar.extractfile(member))
        if other is None and not _is_junk(member.name):
            other = member.name
    if wanted is not None:
        raise Refused(f"no file {shown(repr(wanted))} in the archive")
    if other is None:
        raise Refused("the archive holds no files")
    if inside is not None:  # only files of the first archive can be chosen
        raise Refused(
            f"{shown(inside)} holds no data file junk-reader knows by its name: unpack it to "
            f"choose one ({shown(other)})"
        )
    raise Refused(
        "the archive holds no data file junk-reader knows by its name; choose one "
        f"({shown(other)})"
    )


# Listing ------------------------------------------------------------------------------


def archive_members(
    path: Path, *, suffixes: tuple[str, ...] = DATA_SUFFIXES
) -> dict[str, Any] | None:
    """{"files": [{"name", "size", "data"}], "complete": bool}; None if no archive.

    "complete" is False when there may be more: at most MAX_LISTED are listed, and of an
    archive that has to be read through, those that begin in its first LIST_BYTES.
    """
    streams: list[Any] = []
    try:
        file = open_file(path)
        streams.append(file)
        counted = Counted(file)
        layers: list[str] = []
        head, kind, stream = _unpack(
            cast(BinaryIO, _buffered(counted)), layers, streams, path.stat().st_size
        )
        if kind is None:
            return None
        _refuse_unseekable(kind, layers)
        if kind is Archive.ZIP:
            with open_file(path) as again:
                return _listing(_zip_files(again), None, suffixes)
        if kind is Archive.TAR:
            return _listing(_tar_files(stream, counted), LIST_BYTES, suffixes)
        what = f"{kind} archive"
        source = path if _takes_off(layers, what) else cast(BinaryIO, stream)
        size = path.stat().st_size
        files = _files_by_libarchive(source, _format_of(kind, head), what, size)
        return _listing(files, LIST_BYTES if layers else None, suffixes)
    finally:
        _close(streams)


def _zip_files(file: BinaryIO) -> Generator[tuple[str, int, int]]:
    with _told("zip file", _ZIP_ERRORS), _zip(file) as archive:
        for each in archive.infolist():
            if not each.is_dir():
                yield each.filename, each.file_size, 0


def _tar_files(
    stream: BufferedReader, counted: Counted
) -> Generator[tuple[str, int, int]]:
    with (
        _told("tar archive", _TAR_ERRORS),
        _tar(stream) as tar,
    ):
        for member in _members(tar):
            if member.isfile():
                yield member.name, member.size, counted.count


def _listing(
    files: Generator[tuple[str, int, int]],
    most_bytes: int | None,
    suffixes: tuple[str, ...],
) -> dict[str, Any]:
    """Those that aren't junk. Each comes with how far into the archive it was met."""
    listed: list[dict[str, Any]] = []
    with closing(files):
        for name, size, met_at in files:
            if not _is_junk(name):
                if len(listed) == MAX_LISTED:
                    return {"files": listed, "complete": False}
                listed.append(
                    {"name": name, "size": size, "data": _is_data(name, suffixes)}
                )
            if most_bytes is not None and met_at > most_bytes:
                return {"files": listed, "complete": False}
    return {"files": listed, "complete": True}
