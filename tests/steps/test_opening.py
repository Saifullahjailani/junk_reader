"""Steps of opening packed files: compressions, archives, their listing, and Source."""

import ast
import bz2
import contextlib
import errno
import gzip
import io
import json
import lzma
import os
import struct
import subprocess
import sys
import tarfile
import tracemalloc
import zipfile
import zlib
from collections.abc import Callable
from dataclasses import dataclass, field
from functools import cache, partial
from pathlib import Path
from typing import Any, BinaryIO

import hypothesis

try:
    import libarchive
except (ImportError, OSError, AttributeError, TypeError):  # no system libarchive
    libarchive = None
import pytest
from hypothesis import strategies as st
from pytest_bdd import given, parsers, scenarios, then, when

from junk_reader import opening, read, source
from junk_reader.errors import Refused
from junk_reader.opening import (
    Opened,
    archive_members,
    compression_of,
    plain_name,
)
from junk_reader.source import START_BYTES, Source
from junk_reader.text import Encoding

if sys.version_info >= (3, 14):
    from compression import zstd
else:
    from backports import zstd

scenarios("opening")

CSV = b"id,name\n1,alice\n2,bob\n"
NUMBERS = b"id,name\n" + b"".join(b"%d,name%d\n" % (n, n) for n in range(20_000))
JUNK = {"__MACOSX/._users.csv": b"\x00\x05\x16\x07junk", "README": b"read me"}
_FORMATS = {"7z": "7zip", "cpio": "cpio_newc", "ar": "ar_svr4", "xar": "xar"}


def by_libarchive(
    files: dict[str, bytes], format_name: str, filter_name: str = ""
) -> bytes:
    if libarchive is None:
        pytest.skip("the system libarchive is not installed")
    parts: list[bytes] = []

    def write(data: Any) -> int:
        parts.append(bytes(data))
        return len(data)

    try:
        with libarchive.custom_writer(
            write, format_name, filter_name or None
        ) as archive:
            for name, data in files.items():
                archive.add_file_from_memory(name, len(data), data)
    except libarchive.ArchiveError as error:
        # Builds differ: Homebrew's has no xar, some have no lz4
        if "must be set" in str(error) or "not supported" in str(error):
            pytest.skip(f"this libarchive can't write {format_name} {filter_name}")
        raise
    return b"".join(parts)


def by_filter(filter_name: str) -> Callable[[bytes], bytes]:
    """A compressor that only libarchive writes."""
    return lambda data: by_libarchive({"data": data}, "raw", filter_name)


COMPRESSORS: dict[str, tuple[Callable[[bytes], bytes], str]] = {
    "gzip": (gzip.compress, ".gz"),
    "bz2": (bz2.compress, ".bz2"),
    "xz": (lzma.compress, ".xz"),
    "lzma": (partial(lzma.compress, format=lzma.FORMAT_ALONE), ".lzma"),
    "zstd": (zstd.compress, ".zst"),
    "lzip": (by_filter("lzip"), ".lz"),
    "compress": (by_filter("compress"), ".Z"),
}
_BY_SUFFIX = {suffix: compress for compress, suffix in COMPRESSORS.values()}


def in_tar(files: dict[str, bytes], **options: Any) -> bytes:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w", **options) as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


def in_zip(files: dict[str, bytes], method: int = zipfile.ZIP_DEFLATED) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", method) as archive:
        for name, data in files.items():
            archive.writestr(name, data)
    return buffer.getvalue()


def archive(kind: str, files: dict[str, bytes]) -> bytes:
    if kind == "zip":
        return in_zip(files)
    if kind == "tar":
        return in_tar(files)
    return by_libarchive(files, _FORMATS[kind])


def pack_as(name: str, files: dict[str, bytes]) -> bytes:
    """In the archive its name says, then each compression: a.cpio.gz."""
    kind, *suffixes = name.split(".")[1:]
    data = archive(kind, files)
    for suffix in suffixes:
        data = _BY_SUFFIX["." + suffix](data)
    return data


def content(name: str, size: int) -> bytes:
    """Of a file that a table lists: its name, again and again."""
    return ((name + "\n").encode() * size)[:size]


def none_for(text: str) -> str | None:
    return None if text == "none" else text


@dataclass
class Got:
    """What opening or listing a file gave."""

    expected: bytes = b""  # what was packed
    files: dict[str, bytes] = field(default_factory=dict)
    data: bytes | None = None
    first_line: bytes | None = None
    opened: Opened | None = None
    position: int = 0
    listing: dict[str, Any] | None = None
    error: Exception | None = None
    encoding: Encoding | None = None
    lines: list[str] = field(default_factory=list)
    opens: int = 0  # of files, while the system lets only one be open
    watched: list[list[Any]] = field(default_factory=list)
    found_in: tuple[Any, int | None] | None = None
    declared_from: bytes | None = None
    buffer: bytearray = field(default_factory=bytearray)
    guarded: Any = None
    memory: int = 0  # the most that was taken while it was opened


@pytest.fixture
def got() -> Got:
    return Got()


def put(reading: Any, path: Path, data: bytes) -> None:
    path.write_bytes(data)
    reading.path = path


def no_error(got: Got) -> None:
    if got.error is not None:
        raise AssertionError(f"failed: {got.error!r}")


# Files --------------------------------------------------------------------------------


def packed(layers: str, data: bytes = CSV) -> tuple[str, bytes]:
    """users.csv in each layer, the innermost last: every archive has junk too."""
    name = "users.csv"
    for layer in reversed([] if layers == "none" else layers.split("+")):
        if layer in COMPRESSORS:
            compress, suffix = COMPRESSORS[layer]
            name, data = name + suffix, compress(data)
        else:
            name, data = f"users.{layer}", archive(layer, {**JUNK, name: data})
    return name, data


@given(parsers.re(r'users\.csv packed as "(?P<layers>[^"]+)"'))
def users_packed(tmp_path: Path, reading: Any, got: Got, layers: str) -> None:
    name, data = packed(layers)
    put(reading, tmp_path / name, data)
    got.expected = CSV


@given(parsers.parse('the numbers packed as "{layers}"'))
def numbers_packed(tmp_path: Path, reading: Any, got: Got, layers: str) -> None:
    name, data = packed(layers, NUMBERS)
    put(reading, tmp_path / name, data)
    got.expected = NUMBERS


@given(parsers.parse('1 MiB of zeros packed as "{layers}"'))
def zeros_packed(tmp_path: Path, reading: Any, layers: str) -> None:
    name, data = packed(layers, bytes(1 << 20))
    put(reading, tmp_path / name, data)


@given(parsers.parse('1 MiB of zeros before users.csv in "{name}"'))
def zeros_before(tmp_path: Path, reading: Any, name: str) -> None:
    files = {"zeros.bin": bytes(1 << 20), "users.csv": CSV}
    put(reading, tmp_path / name, pack_as(name, files))


@given(parsers.parse('{count:d} empty files before users.csv in "{name}"'))
def empty_before(tmp_path: Path, reading: Any, count: int, name: str) -> None:
    files = {f"{each}.bin": b"" for each in range(count)} | {"users.csv": CSV}
    put(reading, tmp_path / name, pack_as(name, files))


@given(
    parsers.parse('a tar.gz whose first header is a "{kind}" record of {size:d} MiB')
)
def tar_long_header(tmp_path: Path, reading: Any, kind: str, size: int) -> None:
    """A long name, or pax data, before users.csv: tarfile would read it whole."""
    head = tarfile.TarInfo("././@LongLink")
    head.size, head.type = size << 20, kind.encode()
    record = b"a" * (size << 20)
    if kind == "x":  # one pax record: "<length> path=aaa...\n"
        body = b" path=" + b"a" * ((size << 20) - 16) + b"\n"
        record = (str(len(body) + 8).encode().rjust(8, b"0") + body).ljust(size << 20)
    data = head.tobuf(format=tarfile.USTAR_FORMAT) + record + in_tar({"users.csv": CSV})
    put(reading, tmp_path / "a.tar.gz", gzip.compress(data))


@given(parsers.parse('programs on the PATH named "{names}", that note when they run'))
def noting_programs(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, names: str
) -> None:
    if sys.platform == "win32":
        pytest.skip("no shell scripts as programs here")
    folder = tmp_path / "bin"
    folder.mkdir()
    for name in names.split(","):
        program = folder / name
        program.write_bytes(
            f'#!/bin/sh\necho {name} >> "{tmp_path}/ran"\nexit 1\n'.encode()
        )
        program.chmod(0o755)
    monkeypatch.setenv("PATH", str(folder), prepend=os.pathsep)


@then("none of them ran")
def none_ran(tmp_path: Path) -> None:
    assert not (tmp_path / "ran").exists(), (tmp_path / "ran").read_bytes()


@given(parsers.parse('libarchive has only "{libraries}"'))
def libarchive_has(monkeypatch: pytest.MonkeyPatch, libraries: str) -> None:
    monkeypatch.setattr(opening, "_built_with", lambda what: f"libarchive {libraries}")


@given(parsers.parse('"{name}" gzipped from {size:d} MiB of zeros'))
def gzipped_zeros(tmp_path: Path, reading: Any, name: str, size: int) -> None:
    reading.path = tmp_path / name
    with gzip.open(reading.path, "wb") as packed:
        for _ in range(size):
            packed.write(bytes(1 << 20))


@given(parsers.parse("a zip whose list of files is {size:d} MiB, of one file"))
def zip_of_listing(tmp_path: Path, reading: Any, size: int) -> None:
    """Every name in the list is of the same file, so the list is all there is."""
    data = b"a,b\n1,2\n"
    sizes = (zlib.crc32(data), len(data), len(data))
    local = struct.pack("<4s5H3L2H", b"PK\x03\x04", 20, 0, 0, 0, 0, *sizes, 5, 0)
    entries = [
        struct.pack(
            "<4s6H3L5H2L",
            b"PK\x01\x02",
            20,
            20,
            0,
            0,
            0,
            0,
            *sizes,
            11,
            0,
            0,
            0,
            0,
            0,
            0,
        )
        + b"%07d.csv" % each
        for each in range((size << 20) // 57 + 1)
    ]
    listing = b"".join(entries)
    count = min(len(entries), 0xFFFF)
    end = struct.pack(
        "<4s4H2LH", b"PK\x05\x06", 0, 0, count, count, len(listing), 39, 0
    )
    reading.path = tmp_path / "a.zip"
    reading.path.write_bytes(local + b"d.csv" + data + listing + end)


@given(parsers.parse("a tar holding one file named {expression}"))
def tar_with_name(tmp_path: Path, reading: Any, expression: str) -> None:
    packed = io.BytesIO()
    with tarfile.open(fileobj=packed, mode="w", format=tarfile.GNU_FORMAT) as tar:
        info = tarfile.TarInfo(eval(expression))
        info.size = 1
        tar.addfile(info, io.BytesIO(b"1"))
    reading.path = tmp_path / "a.tar"
    reading.path.write_bytes(packed.getvalue())


@given(parsers.parse('"{name}" is {what}'))
def special_file(tmp_path: Path, reading: Any, name: str, what: str) -> None:
    reading.path = tmp_path / name
    if what == "a FIFO nobody writes to":
        if not hasattr(os, "mkfifo"):
            pytest.skip("Windows has no FIFO in its files")
        os.mkfifo(reading.path)
    elif sys.platform == "win32":
        reading.path = Path("NUL")  # no /dev/zero there, nor links without privilege
    else:
        reading.path.symlink_to(Path("/dev/zero"))


@given(parsers.parse("a tar holding a sparse users.csv of {size:d} MiB"))
def sparse_tar(tmp_path: Path, reading: Any, size: int) -> None:
    """Its one byte of data is at the end: the rest is a hole, read as zeros."""
    real = size << 20
    info = tarfile.TarInfo("GNUSparseFile.0/users.csv")
    info.size = 1
    info.pax_headers = {
        "GNU.sparse.size": str(real),
        "GNU.sparse.map": f"{real - 1},1",
        "GNU.sparse.name": "users.csv",
    }
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w", format=tarfile.PAX_FORMAT) as tar:
        tar.addfile(info, io.BytesIO(b"x"))
    put(reading, tmp_path / "a.tar", buffer.getvalue())


@given("a tar holding links and a device named users.csv, and then data.csv")
def tar_of_links(tmp_path: Path, reading: Any) -> None:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as tar:
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.CHRTYPE):
            info = tarfile.TarInfo("users.csv")
            info.type, info.linkname = kind, "/etc/passwd"
            tar.addfile(info)
        info = tarfile.TarInfo("data.csv")
        info.size = len(CSV)
        tar.addfile(info, io.BytesIO(CSV))
    put(reading, tmp_path / "a.tar", buffer.getvalue())


_WINDOWED: dict[str, Callable[[bytes, int], bytes]] = {
    "xz": lambda data, size: lzma.compress(
        data, filters=[{"id": lzma.FILTER_LZMA2, "dict_size": size}]
    ),
    "lzma": lambda data, size: lzma.compress(
        data,
        format=lzma.FORMAT_ALONE,
        filters=[{"id": lzma.FILTER_LZMA1, "dict_size": size}],
    ),
    "zstd": lambda data, size: zstd_written(
        data, {zstd.CompressionParameter.window_log: size.bit_length() - 1}
    ),
}


@given(parsers.parse('the numbers packed as "{kind}" with a window of {size:d} MiB'))
def numbers_windowed(tmp_path: Path, reading: Any, kind: str, size: int) -> None:
    put(reading, tmp_path / "users.csv.packed", _WINDOWED[kind](NUMBERS, size << 20))


@given(parsers.parse('a zip holding "{name}" twice, the first one larger'))
def zip_twice(tmp_path: Path, reading: Any, name: str) -> None:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr(name, b"id\n1\n2\n")
        with pytest.warns(UserWarning, match="Duplicate name"):
            archive.writestr(name, b"id\n9\n")
    put(reading, tmp_path / "a.zip", buffer.getvalue())


@given(parsers.parse('users.csv packed as "{layers}" in "{name}"'))
def users_packed_in(
    tmp_path: Path, reading: Any, got: Got, layers: str, name: str
) -> None:
    put(reading, tmp_path / name, packed(layers)[1])
    got.expected = CSV


@given(parsers.parse('an archive "{name}" holding:'))
def archive_holding(
    tmp_path: Path, reading: Any, got: Got, name: str, datatable: list[list[str]]
) -> None:
    """Each file is in the archive, or in the one in it named in the column "in"."""
    header, *rows = datatable
    inner: dict[str, dict[str, bytes]] = {}
    for row in rows:
        cells = dict(zip(header, row, strict=True))
        data = content(cells["name"], int(cells["size"]))
        inner.setdefault(cells.get("in", ""), {})[cells["name"]] = data
    files = inner.pop("", {})
    files.update({each: pack_as(each, held) for each, held in inner.items()})
    got.files = files | {k: v for held in inner.values() for k, v in held.items()}
    put(reading, tmp_path / name, pack_as(name, files))


@given(parsers.parse("two {kind} streams one after another"))
def two_streams(tmp_path: Path, reading: Any, got: Got, kind: str) -> None:
    compress = COMPRESSORS[kind][0]
    put(reading, tmp_path / "users.csv.packed", compress(NUMBERS) + compress(CSV))
    got.expected = NUMBERS + CSV


@given(parsers.parse("a {kind} stream and then 1024 zero bytes"))
def stream_and_zeros(tmp_path: Path, reading: Any, got: Got, kind: str) -> None:
    compress = COMPRESSORS[kind][0]
    put(reading, tmp_path / "users.csv.packed", compress(NUMBERS) + bytes(1024))
    got.expected = NUMBERS


@given(parsers.parse("a {kind} stream and then a broken one"))
def stream_and_broken(tmp_path: Path, reading: Any, kind: str) -> None:
    compress = COMPRESSORS[kind][0]
    second = compress(CSV)
    put(
        reading,
        tmp_path / "users.csv.packed",
        compress(NUMBERS) + second[:1] + b"\0" + second[2:],
    )


def zstd_written(data: bytes, options: dict[Any, int]) -> bytes:
    written = io.BytesIO()
    with zstd.ZstdFile(written, "w", options=options) as out:
        out.write(data)  # no size in its header
    return written.getvalue()


def skippable(data: bytes) -> bytes:
    return b"\x50\x2a\x4d\x18" + len(data).to_bytes(4, "little") + data


_ZSTD: dict[str, Callable[[], tuple[bytes, bytes]]] = {
    "with no size in its header": lambda: (
        zstd_written(NUMBERS, {zstd.CompressionParameter.checksum_flag: 1}),
        NUMBERS,
    ),
    "with a long window": lambda: (
        zstd_written(
            CSV,
            {
                zstd.CompressionParameter.window_log: 28,
                zstd.CompressionParameter.enable_long_distance_matching: 1,
            },
        ),
        CSV,
    ),
    "as 1 MiB of zeros": lambda: (zstd.compress(bytes(1 << 20)), bytes(1 << 20)),
    "as a frame, one to skip and a frame": lambda: (
        zstd.compress(CSV) + skippable(b"notes") + zstd.compress(NUMBERS),
        CSV + NUMBERS,
    ),
    "after a frame to skip": lambda: (skippable(b"abcd") + zstd.compress(CSV), CSV),
    "as nothing": lambda: (zstd.compress(b""), b""),
}


@given(parsers.parse("users written by zstd {how}"))
def zstd_how(tmp_path: Path, reading: Any, got: Got, how: str) -> None:
    data, got.expected = _ZSTD[how]()
    put(reading, tmp_path / "users.csv.zst", data)


_DAMAGES: dict[str, Callable[[bytes], bytes]] = {
    "with a byte flipped at 40": lambda data: (
        data[:40] + bytes([data[40] ^ 0xFF]) + data[41:]
    ),
    "cut in half": lambda data: data[: len(data) // 2],
    "without its last 3 bytes": lambda data: data[:-3],
}


@given(parsers.parse('the numbers packed as "{kind}", {damage}'))
def numbers_damaged(tmp_path: Path, reading: Any, kind: str, damage: str) -> None:
    data = COMPRESSORS[kind][0](NUMBERS)
    put(reading, tmp_path / "users.csv", _DAMAGES[damage](data))


@given("the CSV in a stored gzip with a wrong CRC")
def gzip_wrong_crc(tmp_path: Path, reading: Any) -> None:
    data = bytearray(gzip.compress(CSV, compresslevel=0))
    struct.pack_into("<I", data, len(data) - 8, 0xDEADBEEF)
    put(reading, tmp_path / "users.csv.gz", bytes(data))


def zip_broken(how: str) -> bytes:
    whole = in_zip({"users.csv": CSV})
    central = whole.find(b"PK\x01\x02")
    data = bytearray(whole)
    if how == "cut at 60 bytes":  # its directory is cut off
        return whole[:60]
    if how == "with method 99":  # a method that Python doesn't have
        struct.pack_into("<H", data, 8, 99)
        struct.pack_into("<H", data, central + 10, 99)
    elif how == "marked as encrypted":
        data[6] |= 1
        data[central + 8] |= 1
    elif how == "stored with a wrong CRC":
        data = bytearray(in_zip({"users.csv": CSV}, zipfile.ZIP_STORED))
        struct.pack_into("<I", data, 14, 0xDEADBEEF)
        struct.pack_into("<I", data, data.find(b"PK\x01\x02") + 16, 0xDEADBEEF)
    elif how == "with a packed size that lies":
        struct.pack_into("<I", data, central + 20, 0x7FFFFFFF)
    elif how == "with a size that lies":
        struct.pack_into("<I", data, central + 24, 5)
    elif how == "with a name said to be UTF-8":  # and it isn't
        data = bytearray(in_zip({"caf_.csv": CSV}).replace(b"caf_", b"caf\xe9"))
        data[7] |= 0x08
        data[data.find(b"PK\x01\x02") + 9] |= 0x08
    return bytes(data)


@given(parsers.parse("a zip of users.csv {how}"))
def zip_of_users(tmp_path: Path, reading: Any, how: str) -> None:
    put(reading, tmp_path / "a.zip", zip_broken(how))


@given(parsers.parse("a tar of users.csv {how}"))
def tar_of_users(tmp_path: Path, reading: Any, how: str) -> None:
    if how == "with its sum zeroed":
        data = bytearray(in_tar({"users.csv": CSV}))
        data[148:156] = b"0000000\x00"  # the checksum of its first header
    else:
        data = bytearray(in_tar({"users.csv": CSV * 100})[:700])
    put(reading, tmp_path / "a.tar", bytes(data))


@given(
    parsers.parse(
        'a file "{name}" that starts with {head} and then {zeros:d} zero bytes'
    )
)
def file_with_head(
    tmp_path: Path, reading: Any, name: str, head: str, zeros: int
) -> None:
    put(reading, tmp_path / name, ast.literal_eval(head) + bytes(zeros))


@given("a 7z of users.csv cut at 40 bytes")
def seven_zip_cut(tmp_path: Path, reading: Any) -> None:
    put(reading, tmp_path / "users.7z", archive("7z", {"users.csv": CSV * 50})[:40])


@given("a 7z holding a broken users.csv.gz")
def seven_zip_broken_gzip(tmp_path: Path, reading: Any) -> None:
    broken = bytearray(gzip.compress(CSV * 100))
    broken[40] ^= 0xFF
    put(reading, tmp_path / "a.7z", archive("7z", {"users.csv.gz": bytes(broken)}))


@given(parsers.parse('an archive "{name}" holding 1 MiB of zeros'))
def zip_bomb(tmp_path: Path, reading: Any, name: str) -> None:
    put(reading, tmp_path / name, in_zip({"zeros.csv": bytes(1 << 20)}))


def cpio_entry(name: bytes, data: bytes, mode: int = 0o100644) -> bytes:
    """By hand: libarchive writes names as UTF-8 only."""
    fields = (0, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name) + 1, 0)
    header = b"070701" + b"".join(b"%08X" % each for each in fields) + name + b"\x00"
    header += b"\x00" * (-len(header) % 4)
    return header + data + b"\x00" * (-len(data) % 4)


@given("a cpio whose names are no UTF-8")
def cpio_not_utf8(tmp_path: Path, reading: Any) -> None:
    if libarchive is None:
        pytest.skip("the system libarchive is not installed")
    if sys.platform == "win32":
        pytest.skip("libarchive on Windows reads such names in a system code page")
    data = (
        cpio_entry(b"caf\xe9.csv", b"x\n")
        + cpio_entry(b"caf\xe8.csv", CSV)
        + cpio_entry(b"TRAILER!!!", b"", 0)
    )
    put(reading, tmp_path / "a.cpio", data)


@given(parsers.parse('a latin-1 tar holding "{name}"'))
def latin1_tar(tmp_path: Path, reading: Any, name: str) -> None:
    data = in_tar({name: CSV}, format=tarfile.USTAR_FORMAT, encoding="latin-1")
    put(reading, tmp_path / "a.tar", data)


# What may be, and what is watched -----------------------------------------------------


@given(parsers.parse("at most {count:d} files are listed"))
def most_listed(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(opening, "MAX_LISTED", count)


@given(parsers.parse("listing reads through at most {size:d} bytes"))
def list_bytes(monkeypatch: pytest.MonkeyPatch, size: int) -> None:
    monkeypatch.setattr(opening, "LIST_BYTES", size)


@given(
    parsers.parse("a file in an archive may be only {ratio:d} times its packed size")
)
def only_ratio(monkeypatch: pytest.MonkeyPatch, ratio: int) -> None:
    monkeypatch.setattr(opening, "ALWAYS_FINE", 0)
    monkeypatch.setattr(opening, "MAX_RATIO", ratio)


@given(
    parsers.parse("a file in an archive that may give {most:d} of its {size:d} bytes")
)
def guarded_file(got: Got, most: int, size: int) -> None:
    got.guarded = opening.Guarded(io.BytesIO(b"x" * size), 0)
    got.guarded._most = most


@given(parsers.parse("what is unpacked may be only {ratio:d} times its packed size"))
def only_ratio_unpacked(monkeypatch: pytest.MonkeyPatch, ratio: int) -> None:
    only_ratio(monkeypatch, ratio)


@given(parsers.parse("a decompressor may hold only {size:d} MiB"))
def small_window(monkeypatch: pytest.MonkeyPatch, size: int) -> None:
    monkeypatch.setattr(opening, "MAX_WINDOW", size << 20)


@given(parsers.parse("a zip may list its files in at most {size:d} bytes"))
def small_directory(monkeypatch: pytest.MonkeyPatch, size: int) -> None:
    monkeypatch.setattr(opening, "MAX_DIRECTORY", size)


@given("libarchive can't be loaded")
def no_libarchive(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setitem(sys.modules, "libarchive", None)


class _FailingFile:
    """A file on a disk that fails after its first read."""

    def __init__(self, file: BinaryIO) -> None:
        self._file = file
        self._reads = 0

    def read(self, size: int = -1) -> bytes:
        self._reads += 1
        if self._reads > 1:
            raise OSError(errno.EIO, "Input/output error")
        return self._file.read(size)

    def __getattr__(self, name: str) -> Any:
        return getattr(self._file, name)


def opening_with(monkeypatch: pytest.MonkeyPatch, open_file: Callable) -> None:
    """Files are opened by it, wherever junk_reader opens one."""
    for module in (opening, source):
        monkeypatch.setattr(module, "open_file", open_file)


@given("reading a file fails after its first read")
def failing_disk(monkeypatch: pytest.MonkeyPatch) -> None:
    really_open = opening.open_file
    opening_with(monkeypatch, lambda path: _FailingFile(really_open(path)))


@given("the system can open only one file at a time")
def one_open_file(monkeypatch: pytest.MonkeyPatch, got: Got) -> None:
    really_open = opening.open_file

    def open_one(path: Path) -> Any:
        got.opens += 1
        if got.opens > 1:
            raise OSError(errno.EMFILE, "Too many open files")
        return really_open(path)

    opening_with(monkeypatch, open_one)


@given("every stream it opens is watched")
def streams_watched(monkeypatch: pytest.MonkeyPatch, got: Got) -> None:
    class Watched(opening._Opening):
        def __init__(self, path: Path, streams: list[Any], suffixes: Any) -> None:
            got.watched.append(streams)
            super().__init__(path, streams, suffixes)

    monkeypatch.setattr(opening, "_Opening", Watched)


@given("finding an encoding is watched")
def encoding_watched(monkeypatch: pytest.MonkeyPatch, got: Got) -> None:
    def find(file: BinaryIO, size: int | None = None) -> Encoding:
        got.found_in = (file, size)
        return Encoding("utf-8")

    monkeypatch.setattr(source, "find_encoding", find)
    monkeypatch.setattr(source, "with_declared", lambda found, declared: found)


# Doing --------------------------------------------------------------------------------


def opened_into(
    got: Got, path: Path, member: str | None = None, **options: Any
) -> None:
    got.error = got.data = got.opened = None
    got.opens = 0
    try:
        with Source(path, member, **options).open() as opened:
            got.first_line = opened.stream.readline()
            got.data = got.first_line + opened.stream.read()
            got.opened = opened
            got.position = opened.position()
    except (Refused, OSError) as error:
        got.error = error


@when("it is opened")
def it_is_opened(reading: Any, got: Got) -> None:
    opened_into(got, reading.path)


@when(parsers.parse('"{member}" in it is opened'))
def member_is_opened(reading: Any, got: Got, member: str) -> None:
    opened_into(got, reading.path, member)


@when(parsers.parse("its first {most:d} bytes are opened"))
def start_is_opened(reading: Any, got: Got, most: int) -> None:
    opened_into(got, reading.path, most_bytes=most)


@when("it is opened, watching memory")
def opened_watching_memory(reading: Any, got: Got) -> None:
    tracemalloc.start()
    try:
        opened_into(got, reading.path)
        got.memory = tracemalloc.get_traced_memory()[1]
    finally:
        tracemalloc.stop()


@when("it is listed")
def it_is_listed(reading: Any, got: Got) -> None:
    got.error = got.listing = None
    got.opens = 0
    try:
        got.listing = archive_members(reading.path)
    except (Refused, OSError) as error:
        got.error = error


@when(parsers.parse("{size:d} bytes of it are read into an empty buffer"))
def read_into_buffer(got: Got, size: int) -> None:
    got.buffer = bytearray(size)
    try:
        got.guarded.readinto(got.buffer)
    except Refused as error:
        got.error = error


@when(parsers.parse('its encoding is found with "{chosen}" chosen'))
def encoding_chosen(reading: Any, got: Got, chosen: str) -> None:
    try:
        got.encoding = Source(reading.path).find_encoding(chosen, lambda start: None)
    except Refused as error:
        got.error = error


@when(parsers.parse("its encoding is found with the Python string {literal} chosen"))
def encoding_chosen_literal(reading: Any, got: Got, literal: str) -> None:
    encoding_chosen(reading, got, ast.literal_eval(literal))


def declared(got: Got, start: bytes) -> str | None:
    got.declared_from = start
    return None


@when(parsers.re(r"its encoding is found(?:, of its first (?P<most>\d+) bytes)?"))
def encoding_found(reading: Any, got: Got, most: str | None) -> None:
    file = Source(reading.path, most_bytes=int(most) if most else None)
    got.encoding = file.find_encoding(None, partial(declared, got))


# What came out ------------------------------------------------------------------------


@then("the data is what was packed")
def data_is_packed(got: Got) -> None:
    no_error(got)
    assert got.data == got.expected


@then("the data is the CSV")
def data_is_csv(got: Got) -> None:
    no_error(got)
    assert got.data == CSV


@then(parsers.parse('the data is that of "{name}"'))
def data_is_of(got: Got, name: str) -> None:
    no_error(got)
    assert got.data == got.files[name]


@then("the data is the file's bytes")
def data_is_file(reading: Any, got: Got) -> None:
    no_error(got)
    assert got.data == reading.path.read_bytes()


@then(parsers.re(r'the data is (?P<literal>b".*")'))
def data_is(got: Got, literal: str) -> None:
    no_error(got)
    assert got.data == ast.literal_eval(literal)


@then(parsers.parse('its first line is "{line}"'))
def first_line_is(got: Got, line: str) -> None:
    assert got.opened is not None
    assert isinstance(got.opened.stream, io.BufferedReader)
    assert got.first_line == line.encode() + b"\n"


@then(parsers.parse('the compression is "{layers}"'))
def compression_is(got: Got, layers: str) -> None:
    no_error(got)
    assert got.opened is not None
    assert got.opened.compression == none_for(layers)


@then(parsers.parse('the member is "{member}"'))
def member_is(got: Got, member: str) -> None:
    no_error(got)
    assert got.opened is not None
    assert got.opened.member == none_for(member)


@then(parsers.parse('the chosen file is "{chosen}"'))
def chosen_is(got: Got, chosen: str) -> None:
    no_error(got)
    assert got.opened is not None
    assert got.opened.chosen == none_for(chosen)


@then("all of the file is read")
def all_read(got: Got) -> None:
    assert got.opened is not None
    assert got.position == got.opened.total


@then(parsers.parse("the preview is {cut}"))
def is_cut(got: Got, cut: str) -> None:
    no_error(got)
    assert got.opened is not None
    assert got.opened.is_cut is (cut == "cut")


@then(parsers.parse('its outer layer is "{outer}"'))
def outer_is(reading: Any, outer: str) -> None:
    assert compression_of(reading.path) == none_for(outer)


@then(parsers.parse('it is refused with "{text}"'))
def refused_with(got: Got, text: str) -> None:
    assert isinstance(got.error, Refused), f"not refused: {got.error!r}"
    assert text in str(got.error)


@then(parsers.parse('it fails with the system\'s error "{text}"'))
def system_error(got: Got, text: str) -> None:
    assert isinstance(got.error, OSError), f"not the system's error: {got.error!r}"
    assert text in str(got.error)


@then(parsers.parse("at most {size:d} MB of memory was taken"))
def memory_taken(got: Got, size: int) -> None:
    assert got.memory <= size * 1_000_000, got.memory


@then("junk_reader reads a gzip file where libarchive can't be loaded")
def reads_without_libarchive(tmp_path: Path) -> None:
    path = tmp_path / "users.csv.gz"
    path.write_bytes(gzip.compress(CSV))
    code = "import sys, junk_reader\nwith junk_reader.read(sys.argv[1]) as s: print(len(list(s)))"
    done = subprocess.run(
        [sys.executable, "-c", code, str(path)],
        env={**os.environ, "LIBARCHIVE": str(tmp_path / "missing")},
        capture_output=True,
        check=False,
    )
    assert done.stdout.strip() == b"2", done.stderr


@then("the buffer is still empty")
def buffer_empty(got: Got) -> None:
    assert got.buffer == bytearray(len(got.buffer))


@then("every stream it opened is closed")
def all_closed(got: Got) -> None:
    [streams] = got.watched
    assert len(streams) > 1
    assert all(each.closed for each in streams if hasattr(each, "closed"))


@then("it is no archive")
def no_archive(got: Got) -> None:
    no_error(got)
    assert got.listing is None


@then(parsers.parse("the listed files are {files}"))
def listed_files(got: Got, files: str) -> None:
    no_error(got)
    assert got.listing is not None
    assert got.listing["files"] == json.loads(files)


@then(parsers.parse("the listed names are {names}"))
def listed_names(got: Got, names: str) -> None:
    no_error(got)
    assert got.listing is not None
    assert [each["name"] for each in got.listing["files"]] == json.loads(names)


@then(parsers.parse("the listed data flags are {flags}"))
def listed_flags(got: Got, flags: str) -> None:
    no_error(got)
    assert got.listing is not None
    assert {each["name"]: each["data"] for each in got.listing["files"]} == json.loads(
        flags
    )


@then(parsers.parse("the listing is {complete}"))
def listing_complete(got: Got, complete: str) -> None:
    no_error(got)
    assert got.listing is not None
    assert got.listing["complete"] is (complete == "complete")


@then(parsers.parse('the plain name of "{name}" is "{plain}"'))
def plain_name_is(name: str, plain: str) -> None:
    assert plain_name(name) == plain


@then(parsers.parse('its file name is "{name}"'))
def file_name_is(reading: Any, name: str) -> None:
    assert Source(reading.path).file_name == name


@then(parsers.parse('its name is "{name}"'))
def name_is(reading: Any, name: str) -> None:
    assert Source(reading.path).name == name


@then(parsers.parse('the file name of its member "{member}" is "{name}"'))
def member_file_name_is(reading: Any, member: str, name: str) -> None:
    assert Source(reading.path, member).file_name == name


@then(parsers.parse('the encoding is "{name}", as chosen'))
def encoding_is(got: Got, name: str) -> None:
    no_error(got)
    assert got.encoding == Encoding(name, chosen=True)


@then(parsers.parse("it was found in {where}"))
def found_in(reading: Any, got: Got, where: str) -> None:
    assert got.found_in is not None
    file, size = got.found_in
    if where == "the file, with its size":
        assert (file.name, size) == (str(reading.path), reading.path.stat().st_size)
    else:
        assert not hasattr(file, "name")
        assert size is None


@then("what the start declares was found in the start of the data")
def declared_in_start(got: Got) -> None:
    assert got.declared_from
    assert CSV[:START_BYTES].startswith(got.declared_from)


@when("its lines are read in the encoding found")
def lines_read(reading: Any, got: Got) -> None:
    file = Source(reading.path)
    got.encoding = file.find_encoding(None, lambda start: None)
    with file.lines(got.encoding) as lines:
        got.lines = [line.text for line in lines]


@then(parsers.parse('the encoding found is "{name}"'))
def encoding_found_is(got: Got, name: str) -> None:
    assert got.encoding is not None
    assert (got.encoding.name, got.encoding.chosen) == (name, False)


@then(parsers.parse("the lines are {lines}"))
def lines_are(got: Got, lines: str) -> None:
    assert got.lines == json.loads(lines)


# Any bytes ----------------------------------------------------------------------------


@cache
def _bases() -> dict[str, bytes]:
    """Made when first drawn. Those this libarchive can't write are left out."""
    makers: dict[str, Callable[[], bytes]] = {
        **{name: partial(compress, CSV) for name, (compress, _) in COMPRESSORS.items()},
        **{
            kind: partial(archive, kind, {**JUNK, "users.csv": CSV})
            for kind in ("zip", "tar", *_FORMATS)
        },
        "zip of bz2": partial(in_zip, {"users.csv": CSV}, zipfile.ZIP_BZIP2),
        "zip+cpio": lambda: packed("zip+cpio")[1],
        "gzip+tar+gzip": lambda: packed("gzip+tar+gzip")[1],
        "cpio.gz": partial(pack_as, "a.cpio.gz", {"users.csv": CSV}),
    }
    bases = {}
    for name, make in makers.items():
        with contextlib.suppress(pytest.skip.Exception):
            bases[name] = make()
    return bases


@st.composite
def any_bytes(draw: st.DrawFn) -> bytes:
    """An archive with bytes changed, put in, taken out or cut off."""
    bases = _bases()
    data = bytearray(bases[draw(st.sampled_from(sorted(bases)))])
    for _ in range(draw(st.integers(0, 4))):
        at = draw(st.integers(0, len(data)))
        some = draw(st.binary(min_size=1, max_size=8))
        match draw(st.sampled_from(["change", "put", "take"])):
            case "change":
                data[at : at + len(some)] = some
            case "put":
                data[at:at] = some
            case "take":
                del data[at : at + len(some)]
    if draw(st.booleans()):
        del data[draw(st.integers(0, len(data))) :]
    return bytes(data)


@hypothesis.settings(max_examples=300, deadline=None, database=None)
@hypothesis.given(
    data=any_bytes()
    | st.binary(max_size=600)
    | st.deferred(lambda: st.sampled_from(list(_bases().values())))
)
def test_any_bytes_give_rows_or_refused(
    tmp_path_factory: pytest.TempPathFactory, data: bytes
) -> None:
    path = tmp_path_factory.mktemp("any") / "file"
    path.write_bytes(data)
    with contextlib.suppress(Refused):
        opening.archive_members(path)
    with contextlib.suppress(Refused), read(path) as stream:
        for _ in stream:
            pass
        stream.tables  # noqa: B018 - finishing may refuse
