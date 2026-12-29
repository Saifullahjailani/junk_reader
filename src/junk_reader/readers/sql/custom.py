"""Dumps that pg_dump made with -Fc. pg_restore writes them as SQL: it runs nothing."""

import contextlib
import os
import shutil
import subprocess
import sys
import threading
import time
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from io import BufferedReader
from tempfile import TemporaryFile
from typing import IO, BinaryIO, Self, cast

from junk_reader.errors import Refused
from junk_reader.opening import BUFFER_BYTES, Guarded, Opened, open_data, open_file
from junk_reader.source import Source, start_of

MAGIC = b"PGDMP"
OPTIONS = ("--no-owner", "--no-privileges", "-f", "-")
NEEDED = (
    "pg_restore is needed for a custom-format Postgres dump: install the PostgreSQL"
    " client programs and put pg_restore on the PATH"
)
STALL_SECONDS = 600  # a read that waits this long for pg_restore stops it
SAID_BYTES = 4096  # of what pg_restore said, read from its end for the reason


def find_pg_restore() -> str:
    """Its path, from the folders of the PATH only: never the current one, which may
    be where an untrusted dump was unpacked."""
    for folder in os.environ.get("PATH", os.defpath).split(os.pathsep):
        if os.path.isabs(folder):
            found = shutil.which(os.path.join(folder, "pg_restore"))
            if found:
                return found
    raise Refused(NEEDED)


def _end(process: subprocess.Popen[bytes]) -> None:
    """Kills it, and on Windows what it started too, such as the program that a
    pg_restore.cmd runs, which would hold its output open."""
    if sys.platform == "win32" and process.poll() is None:
        root = os.environ.get("SYSTEMROOT", r"C:\Windows")
        taskkill = os.path.join(root, "System32", "taskkill.exe")
        with contextlib.suppress(OSError, subprocess.SubprocessError):
            subprocess.run(
                (taskkill, "/F", "/T", "/PID", str(process.pid)),
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=10,
                check=False,
            )
    process.kill()


@dataclass(frozen=True, kw_only=True)
class CustomDump(Source):
    """Its text is what pg_restore makes of it, anew each time it is opened."""

    dump: BinaryIO  # unpacked. pg_restore goes back and forth in it

    @classmethod
    def of(cls, source: Source) -> Self:
        find_pg_restore()  # before a packed dump is copied for it
        dump: BinaryIO
        with open_data(source.path, source.member, suffixes=source.suffixes) as opened:
            if opened.compression is None:
                dump = open_file(source.path)
            else:
                # Gone once it is closed
                dump = cast(BinaryIO, TemporaryFile())  # noqa: SIM115
                try:
                    shutil.copyfileobj(opened.stream, dump, BUFFER_BYTES)
                except BaseException:
                    dump.close()
                    raise
        return cls(
            source.path, source.member, source.most_bytes, source.suffixes, dump=dump
        )

    @contextmanager
    def open(self) -> Iterator[Opened]:
        command = (find_pg_restore(), *OPTIONS)
        self.dump.seek(0)
        with TemporaryFile() as said:
            try:
                process = subprocess.Popen(
                    command, stdin=self.dump, stdout=subprocess.PIPE, stderr=said
                )
            except FileNotFoundError:  # gone since it was found
                raise Refused(NEEDED) from None
            with process:
                text = _Restored(process, said, os.fstat(self.dump.fileno()).st_size)
                try:
                    opened = Opened(
                        BufferedReader(text, BUFFER_BYTES),
                        None,
                        self.member,
                        None,
                        None,
                        counted=text,
                    )
                    most = self.most_bytes
                    yield opened if most is None else start_of(opened, most)
                finally:
                    _end(process)  # when not all of it was read
                    text.stop()


class _Restored(Guarded):
    """What pg_restore writes, held to the size limit of the dump. Refused at its end if
    that isn't all there is, and when a read waits on it for STALL_SECONDS."""

    def __init__(
        self, process: subprocess.Popen[bytes], said: IO[bytes], dump_bytes: int
    ) -> None:
        super().__init__(
            cast(BinaryIO, process.stdout), dump_bytes, "output of pg_restore"
        )
        self._process, self._said = process, said
        self._waiting: float | None = None  # since when a read waits
        self._stalled = False
        self._done = threading.Event()
        threading.Thread(target=self._watch, daemon=True).start()

    def _watch(self) -> None:
        while not self._done.wait(min(1, STALL_SECONDS)):
            since = self._waiting
            if since is not None and time.monotonic() - since > STALL_SECONDS:
                self._stalled = True
                _end(self._process)
                return

    def stop(self) -> None:
        self._done.set()

    def _read(self, size: int) -> bytes:
        self._waiting = time.monotonic()
        data = super()._read(size)
        code = 0 if data else self._process.wait()
        self._waiting = None
        if self._stalled:
            raise Refused(f"pg_restore wrote nothing for {STALL_SECONDS:g} seconds")
        if code != 0:
            self._said.seek(0, os.SEEK_END)
            self._said.seek(max(0, self._said.tell() - SAID_BYTES))
            lines = self._said.read().decode(errors="replace").splitlines()
            reason = lines[-1] if lines else "it stopped"
            reason = reason.removeprefix("pg_restore: error: ")
            raise Refused(f"pg_restore can't read the dump: {reason}")
        return data
