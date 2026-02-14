"""Text: which encoding a file has, its lines, and each value made clean."""

import codecs
import io
import re
from collections.abc import Generator, Iterable
from dataclasses import dataclass, field
from functools import lru_cache
from itertools import chain
from typing import BinaryIO, cast

import chardet

from junk_reader.errors import Refused
from junk_reader.issues import IssueKind

BLOCK_BYTES = 1024 * 1024  # the `most_chars` of readers whose file may be one line
PIECES = 64  # of a large file, spread over it, to find its encoding with
PIECE_BYTES = 256 * 1024
MOST_LINE_CHARS = 1 << 23  # longer ones would fill the memory, as a bomb does
SAMPLE_BYTES = 64 * 1024  # of lines that aren't UTF-8, to find their encoding with
USUAL = "cp1252"  # what a byte that isn't UTF-8 most likely is
CHOICES = 3  # encodings that a person is shown, to choose from
SHOWN_BYTES = 2_000  # of the file, in each of them
LIKELY = (
    *(f"windows-{number}" for number in range(1250, 1259)),
    *("koi8-r", "koi8-u", "gb18030", "big5", "cp932", "euc-jp", "cp949", "cp874"),
)
_SURROGATE = re.compile("[\ud800-\udfff]")
_LINE = re.compile(rb"[^\r\n]+")
_ASCII_BYTES = bytes(range(128))
# Two backslashes, which unicode_escape reads as one: no lone one, which it warns of
_ASCII = bytes(range(128)).replace(b"\\", b"") + b"\\\\"
_WORDS = re.compile(rb"([\s,;|:\"'<>=()]+)")
_SEPARATORS = b"\n\r\t ,;:\"'<>=()"  # without |, which may be half of a character
# Two characters or more. One alone may be two letters of another encoding
_UTF8_WORD = re.compile(
    rb"(?:[\xc2-\xdf][\x80-\xbf]|[\xe0-\xef][\x80-\xbf]{2}|[\xf0-\xf4][\x80-\xbf]{3}){2}"
)
# Those of Chinese, Japanese and Korean, whose characters are two bytes: one or two of
# them often are UTF-8 for Cyrillic ones, so only longer characters tell
_TWO_BYTES = {"gb18030", "big5", "cp932", "euc_jp", "cp949"}

# The longer ones first: UTF-32's mark begins with UTF-16's
BYTE_ORDER_MARKS = (
    (codecs.BOM_UTF32_LE, "utf-32"),
    (codecs.BOM_UTF32_BE, "utf-32"),
    (codecs.BOM_UTF16_LE, "utf-16"),
    (codecs.BOM_UTF16_BE, "utf-16"),
)


@dataclass(frozen=True, slots=True)
class Encoding:
    """`other`: what a line or value that isn't UTF-8 is read as, in a UTF-8 file.
    `chosen`: given by a person, so used for every line as it is."""

    name: str
    other: str = USUAL
    chosen: bool = False

    @property
    def is_wide(self) -> bool:
        """Not read byte by byte as ASCII is: UTF-16, UTF-32, EBCDIC, UTF-7."""
        return not reads_ascii(self.name)


@lru_cache(maxsize=256)
def reads_ascii(name: str) -> bool:
    """Whether `name` is an encoding of text that reads ASCII bytes as ASCII, as UTF-8
    and cp1252 do, and replaces the bytes it can't read."""
    try:
        return (_ASCII + b"\xff").decode(name, "replace").startswith(_ASCII.decode())
    except (LookupError, ValueError):
        return False


@dataclass(slots=True)
class Line:
    """One physical line, its ending kept. `raw` is before any fix, bytes that aren't
    text as surrogates U+DC80..U+DCFF; `text` has no NUL, each fix in `fixes`."""

    number: int
    text: str
    raw: str
    fixes: list[tuple[IssueKind, str]] = field(default_factory=list)


def find_encoding(file: BinaryIO, size: int | None = None) -> Encoding:
    """By the BOM, the zeros of UTF-16, and else by how many words are UTF-8.

    From pieces all over the file when its `size` is given, else from its start. That
    is enough: read_lines() reads each line that is UTF-8 as such, whatever this says.
    """
    most = PIECES * PIECE_BYTES
    is_large = size is not None and size > most
    data = file.read(PIECE_BYTES if is_large else most)
    for mark, name in BYTE_ORDER_MARKS:
        if data.startswith(mark):
            return Encoding(name)
    if wide := _without_mark(data[:4096]):
        return Encoding(wide)
    pieces: Iterable[bytes] = [_whole_words(data) if len(data) == most else data]
    if is_large and size is not None:
        step = (size - PIECE_BYTES) // (PIECES - 1)
        later = (_read_at(file, number * step) for number in range(1, PIECES))
        pieces = map(_whole_words, chain([data], later))

    utf8 = others = 0  # characters, not lines: a file may be one line
    sample = bytearray()
    # Counted by lengths: a list or match of each character would take far more memory
    for piece in pieces:
        for found in _LINE.finditer(piece):
            line = found[0]
            if line.isascii():
                continue
            valid = line.decode(errors="ignore")
            bad = len(line) - len(valid.encode())
            others += bad
            utf8 += len(valid) - (len(line) - len(line.translate(None, _ASCII_BYTES)))
            if bad and len(sample) < SAMPLE_BYTES:
                sample.extend(line[:SAMPLE_BYTES] + b"\n")

    other = _guess(bytes(sample)) if sample else USUAL
    return Encoding(other if others > utf8 else "utf-8", other)


def _read_at(file: BinaryIO, at: int) -> bytes:
    file.seek(at)
    return file.read(PIECE_BYTES)


def _whole_words(piece: bytes) -> bytes:
    """Without what is cut at its two ends: half a character looks like no UTF-8."""
    starts = [at for each in _SEPARATORS if (at := piece.find(each)) >= 0]
    return piece[min(starts) : max(map(piece.rfind, _SEPARATORS))] if starts else b""


def _without_mark(start: bytes) -> str | None:
    """UTF-16 without a byte order mark: every other byte is mostly 0."""
    if len(start) < 8:
        return None
    half = len(start) // 2
    if start[1::2].count(0) > half * 0.6 and start[::2].count(0) < half * 0.1:
        return "utf-16-le"
    if start[::2].count(0) > half * 0.6 and start[1::2].count(0) < half * 0.1:
        return "utf-16-be"
    return None


def with_declared(found: Encoding, declared: str | None) -> Encoding:
    """What the file says it is (XML prolog, SET NAMES), where finding was a guess."""
    if not declared or not declared.isascii() or found.is_wide:
        return found
    try:
        name = codecs.lookup(declared).name
    except (LookupError, ValueError):
        return found
    if not reads_ascii(name):
        return found  # it was written in ASCII, so it is in no such encoding
    if name == "iso8859-1":
        name = USUAL  # the same, with more characters
    if found.name == "utf-8":
        # Lines that aren't may come where no piece was taken
        is_known = found.other != USUAL or name == "utf-8"
        return found if is_known else Encoding("utf-8", name)
    if name == "utf-8":  # the bytes that aren't may be pictures in a dump
        return Encoding(name, found.other)
    return Encoding(name, name)


def read_lines(
    file: BinaryIO,
    encoding: Encoding,
    *,
    most_chars: int = -1,
    keep_bytes: bool = False,
    after: int = 0,
) -> Generator[Line]:
    """Every line, as it is read.

    - `most_chars` > 0: a line longer than that comes in parts with the same number
    - `keep_bytes`: bytes that aren't UTF-8 stay surrogates, for clean_text() to read
      value by value
    - `after`: lines up to this number are read but not given
    """
    if encoding.is_wide:
        name = encoding.name
        if name in ("utf-16", "utf-32"):
            # Python 3.15 refuses these without a byte order mark: little-endian then
            buffered = (
                file
                if isinstance(file, io.BufferedReader)
                else io.BufferedReader(cast(io.RawIOBase, file))
            )
            marks = tuple(mark for mark, each in BYTE_ORDER_MARKS if each == name)
            name = name if buffered.peek(4).startswith(marks) else f"{name}-le"
            file = buffered
        text = io.TextIOWrapper(file, name, errors="replace", newline="")
    else:
        # Bytes that aren't UTF-8 stay in the text as surrogates, for _decode()
        text = io.TextIOWrapper(file, "utf-8", errors="surrogateescape", newline="")
    keep_bytes = keep_bytes and encoding.name == "utf-8" and not encoding.chosen
    number = 1
    is_first = True
    carry = ""  # read to see whether a part's "\r" is half of a "\r\n"
    while raw := carry or text.readline(
        most_chars if most_chars > 0 else MOST_LINE_CHARS
    ):
        carry = ""
        if most_chars < 0 and len(raw) == MOST_LINE_CHARS:
            raise Refused(f"line {number} has more than {MOST_LINE_CHARS:,} characters")
        if most_chars > 0:
            is_cut = len(raw) == 1 or len(raw) >= most_chars
            # The rest of its character is in the next part, as GB 18030 and others have
            for _ in range(3):
                if not "\udc80" <= raw[-1] <= "\udcff" or not (
                    more := text.readline(1)
                ):
                    break
                raw += more
                is_cut = True
            if raw.endswith("\r") and is_cut:
                more = text.readline(1)
                raw, carry = (raw + more, "") if more == "\n" else (raw, more)
        if is_first:
            raw = raw.removeprefix("\ufeff")
            is_first = False
        this = number
        if raw.endswith(("\n", "\r")):
            number += 1
        # Read but not decoded, which is quick
        if this <= after:
            continue
        line = Line(this, raw, raw)
        if not raw.isascii() and not keep_bytes:
            _decode(line, encoding)
        if "\x00" in line.text:
            line.text = line.text.replace("\x00", "")
            line.fixes.append((IssueKind.UNREADABLE, NUL_FIX))
        yield line


def _decode(line: Line, encoding: Encoding) -> None:
    if encoding.is_wide:
        line.text = _without_halves(line.text)
        if "�" in line.text:
            _note_unreadable(line, encoding.name)
        return

    data = line.raw.encode(errors="surrogateescape")
    if not encoding.chosen and _is_utf8(data):
        if encoding.name != "utf-8":
            fix = f"read as utf-8, not as {encoding.name}"
            line.fixes.append((IssueKind.ENCODING, fix))
        return

    name = encoding.name
    if name == "utf-8" and not encoding.chosen:
        name = encoding.other
        line.fixes.append((IssueKind.ENCODING, f"read as {name}, not as utf-8"))
        line.text = _decode_words(data, name, is_mostly_utf8=True)
    elif not encoding.chosen and _UTF8_WORD.search(data):
        line.text = _decode_words(data, name, is_mostly_utf8=False)
        if line.text != data.decode(name, errors="replace"):
            fix = f"some words read as utf-8, not as {name}"
            line.fixes.append((IssueKind.ENCODING, fix))
    else:
        line.text = _without_halves(data.decode(name, errors="replace"))
    if "�" in line.text:
        _note_unreadable(line, name)
    elif not line.fixes:
        line.raw = line.text  # nothing was wrong with it


def _without_halves(text: str) -> str:
    """Half an emoji, as utf-7 or unicode_escape may make it, is no text either."""
    return _SURROGATE.sub("\ufffd", text) if not text.isascii() else text


def _decode_words(data: bytes, name: str, *, is_mostly_utf8: bool) -> str:
    """A line with words in UTF-8 and others in `name`, as a table has whose columns
    differ."""
    texts: list[str] = []
    rest: list[bytes] = []  # in `name`

    def read_rest() -> None:
        # All at once: what looks like a separator may be half of a character
        texts.append(b"".join(rest).decode(name, errors="replace"))
        rest.clear()

    for part in _WORDS.split(data):
        if not part.isascii() and _is_utf8(part):
            text = part.decode()
            if name in _TWO_BYTES:
                is_meant = max(text) > "\u07ff"
            else:
                is_meant = is_mostly_utf8 or _UTF8_WORD.search(part) is not None
            if is_meant:
                read_rest()
                texts.append(text)
                continue
        rest.append(part)
    read_rest()
    return "".join(texts)


def _note_unreadable(line: Line, name: str) -> None:
    count = line.text.count("�")
    fix = f"{count} characters that are no {name} replaced by �"
    line.fixes.append((IssueKind.UNREADABLE, fix))


def _is_utf8(data: bytes) -> bool:
    try:
        data.decode()
    except UnicodeDecodeError:
        return False
    return True


def _guess(sample: bytes) -> str:
    """Best with many names. Czech and Turkish ones may still be taken for others."""
    found = _likely(sample)
    best = next(iter(found), USUAL)
    if found.get(USUAL, 0) >= found.get(best, 0) / 2:
        return USUAL  # Western names look much like others: the most usual one wins
    return best


def _likely(sample: bytes) -> dict[str, float]:
    """Each encoding that may be meant, by its confidence, the likeliest first."""
    # Only the words that tell something: names and cities aren't the prose it expects.
    # And not those that are UTF-8, in a file with both
    words = b" ".join(word for word in _WORDS.split(sample) if not _is_utf8(word))
    if not words:
        return {}
    found = [
        (codecs.lookup(result["encoding"]).name, result["confidence"])
        for result in chardet.detect_all(words, include_encodings=LIKELY)
        if result["encoding"]
    ]
    return dict(sorted(found, key=lambda each: each[1], reverse=True))


def likely_encodings(sample: bytes) -> list[str]:
    """The encodings that the words of `sample` which aren't UTF-8 most likely have, the
    likeliest first."""
    return list(_likely(sample))


def encoding_choices(start: bytes, found: Encoding) -> list[dict[str, str]]:
    """Up to 3 encodings a person may choose, each with a preview."""
    names = [found.name]
    if not found.is_wide:
        names += ["utf-8", *_likely(start[:SAMPLE_BYTES]), USUAL]
    return [
        {"encoding": name, "preview": _shown_in(name, start[:SHOWN_BYTES])}
        for name in [*dict.fromkeys(names)][:CHOICES]
    ]


def _shown_in(encoding: str, data: bytes) -> str:
    # Not data.decode(): the last character may be cut
    text = codecs.getincrementaldecoder(encoding)("replace").decode(data)
    return text.removeprefix("\ufeff")


NUL_FIX = "NUL characters removed"
MOJIBAKE_FIX = "utf-8 that was read as cp1252 read as utf-8"
# What the first byte of a UTF-8 character looks like when it was read as cp1252
_WRONGLY_READ = re.compile("[Â-ô]")
_CP1252 = {
    bytes([byte]).decode("cp1252", errors="replace"): byte for byte in range(0x80, 0xA0)
}
_CP1252.pop("�", None)


def without_mojibake(value: str) -> str:
    """ "cafÃ©" is "café"; text that is right stays as it is."""
    if value.isascii() or not _WRONGLY_READ.search(value):
        return value
    data = bytearray()
    for character in value:
        byte = _CP1252.get(character, ord(character))
        if byte > 0xFF:
            return value
        data.append(byte)
    try:
        return data.decode()
    except UnicodeDecodeError:
        return value


# Also the ones that can't be seen, as web pages and Excel leave them
_SPACES = "".join(filter(str.isspace, map(chr, range(0x3001)))) + "\u200b\u2060\ufeff"


def trim(value: str) -> str:
    """Without the white space around it, NBSP and zero-width ones included."""
    return value.strip(_SPACES)


def clean_text(
    value: str, other: str
) -> tuple[str | None, list[tuple[IssueKind, str]]]:
    """Without NUL, bytes read as `other`, mojibake repaired, trimmed; None if empty."""
    fixes: list[tuple[IssueKind, str]] = []
    if "\x00" in value:
        value = value.replace("\x00", "")
        fixes.append((IssueKind.UNREADABLE, NUL_FIX))
    if value.isascii():
        return trim(value) or None, fixes
    if _SURROGATE.search(value):
        try:
            data = value.encode(errors="surrogateescape")
            count = value.count("�")
            value = _decode_words(data, other, is_mostly_utf8=True)
            fixes.append((IssueKind.ENCODING, f"read as {other}, not as utf-8"))
            if value.count("�") > count:
                fix = f"characters that are no {other} replaced by �"
                fixes.append((IssueKind.UNREADABLE, fix))
        except UnicodeError:  # or half of an emoji: "\\ud83d" with nothing after it
            value = _SURROGATE.sub("\ufffd", value)
            fixes.append(
                (IssueKind.UNREADABLE, "unreadable characters replaced by \ufffd")
            )
    repaired = without_mojibake(value)
    if repaired != value:
        fixes.append((IssueKind.ENCODING, MOJIBAKE_FIX))
    return trim(repaired) or None, fixes
