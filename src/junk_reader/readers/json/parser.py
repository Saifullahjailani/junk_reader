"""The records of a JSON file, read one by one whatever its size, and whatever is broken
in it.

What the file looks like decides where its records are:

- one object or list after another, as in NDJSON: each is a record
- one list: each of its items
- one object: each list of objects in it is a table of its own, called by its path
  ("data.users"); so is an object whose values are all alike ({"u1": {…}, "u2": {…}}),
  and a list too long to hold as one value. All the rest of it is one row of a table
  called as the file, or more rows when it has more than MOST_REST_VALUES values.
"""

import json
import re
from _json import scanstring
from collections.abc import Generator, Hashable
from decimal import Decimal
from itertools import islice, pairwise
from json.scanner import NUMBER_RE
from typing import Any, Literal, NamedTuple

from junk_reader.errors import Refused
from junk_reader.issues import MOST_CHARS, IssueKind, Note
from junk_reader.records import Record, Twice
from junk_reader.tables import MAX_DEPTH, flatten, rest_name
from junk_reader.text import MOST_LINE_CHARS, Line, trim

LOOK_CHARS = 8_000_000  # at the start, to see what the file looks like
# Of one record. More, and it is taken for a quote or bracket that is never closed
MOST_RECORD_CHARS = MOST_LINE_CHARS
LOOK_LINES = 10
NEAR_END = 12  # "tru" or "\\ud83d\\ud" may go on in what isn't read yet
# Of the text that is used and still kept: a JSONDecodeError counts all its lines
MOST_USED = 1 << 16
# Of a value. A deeper one is kept as its JSON text: tables write it by recursion
MOST_NESTING = 1000
# Of a value that is read at all. Its objects take about 1 KB a level
MOST_DEPTH = 100_000
# Of a list in a document. A longer one is a table, so it isn't held whole
MOST_VALUE_CHARS = 1 << 20
# Of an integer read as int: Python's limit may be as low as 640, and longer is slow
MOST_INT_DIGITS = 640
# Of the row of what is in no table of a document. More go on in another row
MOST_REST_VALUES = 10_000
# Of one object. The keys after them are kept as their JSON text, in one value
MOST_KEYS = 10_000
REST_KEY = "more_keys"

# A comma too many, or too few, is no loss; nor a BOM of files put together
_GAP = re.compile(r"[\s,\ufeff]*")
_FIRST_KEY = re.compile(r'\{\s*("(?:[^"\\]|\\.)*")\s*:')
# From the last line break before it: \s* from each of many would be quadratic
_NEXT_LINE = re.compile(r"[\r\n][^\S\r\n]*(?=[{\[])")
_COLON = re.compile(r"\s*:\s*")
_BRACKET = re.compile(r'"(?:[^"\\]++|\\.)*+"|[{}\[\]]')
_LINE_END = re.compile(r"\r\n?|\n")
_SPACE = re.compile(r"[ \t\n\r]*")
_CONSTANTS = {"null": None, "true": True, "false": False}

# lines: each object or list is a record, one after another
type Format = Literal["auto", "document", "lines"]


class _RestText(str):
    """The keys of an object past MOST_KEYS, as their JSON text."""


def _object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    """A key that is there twice has both values."""
    if rest := pairs[MOST_KEYS:]:
        del pairs[MOST_KEYS:]
        written = (
            f"{json.dumps(key, ensure_ascii=False)}: {_as_text(value)}"
            for key, value in rest
        )
        pairs.append((REST_KEY, _RestText("{" + ", ".join(written) + "}")))
    found = dict(pairs)
    if len(found) == len(pairs):
        return found
    found = {}
    for key, value in pairs:
        _put(found, key, value)
    return found


def _put(values: dict[Any, Any], key: Hashable, value: Any) -> None:
    if key not in values:
        values[key] = value
    elif isinstance(values[key], Twice):
        values[key].append(value)
    else:
        values[key] = Twice([values[key], value])


def _number(text: str) -> Decimal | str:
    """As it is written: 1.10 stays 1.10. One that Decimal can't hold stays text."""
    try:
        return Decimal(text)
    except ArithmeticError:
        return text


def _integer(text: str) -> int | Decimal | str:
    return int(text) if len(text) <= MOST_INT_DIGITS else _number(text)


_OPTIONS: dict[str, Any] = {
    "object_pairs_hook": _object,
    "parse_float": _number,
    "parse_int": _integer,
    "parse_constant": str,  # NaN and Infinity, which aren't JSON
}
_DECODER = json.JSONDecoder(**_OPTIONS)
# Takes line breaks and tabs in a string, which should be written as \n and \t
_LENIENT = json.JSONDecoder(strict=False, **_OPTIONS)


def _decode(decoder: json.JSONDecoder, text: str, at: int) -> tuple[Any, int]:
    try:
        return decoder.raw_decode(text, at)
    except RecursionError:
        # The C decoder stops at a depth that differs by version and stack size
        return _decode_deep(decoder, text, at)


def _decode_deep(decoder: json.JSONDecoder, text: str, at: int) -> tuple[Any, int]:
    """As raw_decode(), with a list for a stack instead of recursion."""
    # Of each open list or object: its items, whether it is an object, and its key
    open_: list[tuple[list[Any], bool, list[str]]] = []
    while True:
        char = text[at : at + 1]
        if char in ("[", "{"):
            at = _end_of_space(text, at + 1)
            if text[at : at + 1] == ("}" if char == "{" else "]"):
                value: Any = decoder.object_pairs_hook([]) if char == "{" else []
                at += 1
            elif len(open_) == MOST_DEPTH:
                raise RecursionError(f"nested deeper than {MOST_DEPTH}")
            else:
                open_.append(([], char == "{", []))
                at = _next_key(decoder, text, at, open_[-1])
                continue
        elif char == '"':
            value, at = scanstring(text, at + 1, decoder.strict)
        elif number := NUMBER_RE.match(text, at):
            whole, fraction, exponent = number.groups()
            value = (
                decoder.parse_float(whole + (fraction or "") + (exponent or ""))
                if fraction or exponent
                else decoder.parse_int(whole)
            )
            at = number.end()
        else:
            value, at = _constant(decoder, text, at)
        while True:
            if not open_:
                return value, at
            items, is_object, key = open_[-1]
            items.append((key.pop(), value) if is_object else value)
            at = _end_of_space(text, at)
            char = text[at : at + 1]
            if char == ",":
                at = _next_key(decoder, text, _end_of_space(text, at + 1), open_[-1])
                break
            if char != ("}" if is_object else "]"):
                raise json.JSONDecodeError("Expecting ',' delimiter", text, at)
            open_.pop()
            value = decoder.object_pairs_hook(items) if is_object else items
            at += 1


def _next_key(
    decoder: json.JSONDecoder,
    text: str,
    at: int,
    open_: tuple[list[Any], bool, list[str]],
) -> int:
    """After the key and its colon when in an object, else `at`."""
    if not open_[1]:
        return at
    if text[at : at + 1] != '"':
        raise json.JSONDecodeError(
            "Expecting property name enclosed in double quotes", text, at
        )
    key, at = scanstring(text, at + 1, decoder.strict)
    at = _end_of_space(text, at)
    if text[at : at + 1] != ":":
        raise json.JSONDecodeError("Expecting ':' delimiter", text, at)
    open_[2].append(key)
    return _end_of_space(text, at + 1)


def _constant(decoder: json.JSONDecoder, text: str, at: int) -> tuple[Any, int]:
    for name, value in _CONSTANTS.items():
        if text.startswith(name, at):
            return value, at + len(name)
    for name in ("NaN", "Infinity", "-Infinity"):
        if text.startswith(name, at):
            return decoder.parse_constant(name), at + len(name)
    raise json.JSONDecodeError("Expecting value", text, at)


def _end_of_space(text: str, at: int) -> int:
    found = _SPACE.match(text, at)
    return found.end() if found else at


class _Broken(Exception):
    pass


class _Long(Exception):
    """A list in a document that is longer than MOST_VALUE_CHARS."""


_FULL = Record("", 0, {}, str)  # given by _read_object() when its rest is full


class _Value(NamedTuple):
    value: Any
    raw: str
    line: int
    fixes: list[tuple[IssueKind, str]]


class JsonParser:
    """`record_path`: what is at this path is a table, whatever it looks like.
    "data.users"."""

    def __init__(
        self,
        lines: Generator[Line],
        name: str,
        note: Note,
        *,
        is_ndjson: bool = False,
        format: Format = "auto",
        record_path: str | None = None,
    ) -> None:
        self._lines = lines
        self._name = name  # of the file, for the table of what has no name of its own
        self._note = note
        self._is_ndjson = is_ndjson  # as its ending says: one object alone is a record
        # With a path it is a document: one record after another has none
        self._format = "document" if record_path and format == "auto" else format
        self._record_path = record_path
        self._is_found = record_path is None
        self._text = ""  # read, and not all used yet
        self._at = 0
        self._offset = 0  # in all the text, of _text[0]
        # In all the text: how far a broken record was read, and where to go on after
        # a second one that begins before it
        self._reach = 0
        self._skip_to = 0
        self._line = 1  # of what is at _at
        self._has_ended = False
        self._first_key: str | None = None  # of the last record
        self._rest_values = 0  # put in the rest of the document

    def read(self) -> Generator[Record]:
        while len(self._text) < LOOK_CHARS and self._read_more():
            pass
        if not self._peek():
            return
        if self._format == "lines" or (self._format == "auto" and self._is_sequence()):
            yield from self._read_sequence()
        else:
            yield from self._read_documents()
        if not self._is_found:
            raise Refused(f"no records at {self._record_path!r}")

    def _read_documents(self) -> Generator[Record]:
        while start := self._peek():
            if start == "[":
                self._move(self._at + 1)
                yield from self._read_items(self._name)
            elif start == "{":
                yield from self._read_document()
            elif not self._skip_broken("this is no JSON"):
                return
            elif self._text[self._at] == "{":
                # The list it was in seemed to end before it
                yield from self._read_items(self._name)

    # What it looks like ---------------------------------------------------------------

    def _is_sequence(self) -> bool:
        """Whether there is one object or list after another."""
        text, at = self._text, self._at
        if text[at] == "[" and _is_list_of_objects(text, at):
            return False  # its records are in it, also when another list follows
        # Not splitlines(): millions of short lines would each be a string
        ends = islice(_LINE_END.finditer(text, at), LOOK_LINES + 1)
        starts = [found.end() for found in ends]
        if self._is_ndjson and not starts and not self._has_ended:
            return True  # its first line is too long to see whole
        if self._has_ended and len(starts) <= LOOK_LINES:
            starts.append(len(text))  # the last line isn't cut then
        after = [text[start:end].strip() for start, end in pairwise(starts)]
        after = [line for line in after if line]
        whole = sum(line.startswith(("{", "[")) and _is_whole(line) for line in after)
        if whole * 2 > len(after):  # one broken line costs that line only
            return True
        try:
            _, end = _decode(_DECODER, text, at)
        except (ValueError, RecursionError):
            # Its first record is broken. Read as one document, the good ones after it
            # would be dropped with it
            return (
                whole > 0
                and (self._is_ndjson or whole * 2 >= len(after))
                and not _is_lenient(text, at)
            )
        following = text[_end_of_gap(text, end) :][:1]
        if text[at] not in "{[":
            return True
        return following == text[at] or (
            # A document, when it is over several lines
            not following
            and text[at] == "{"
            and self._is_ndjson
            and "\n" not in text[at:end]
        )

    def _is_map(self) -> bool:
        """Whether the object at _at has objects that are alike: {"u1": {…}, "u2":
        {…}}."""
        self._drop_used()
        found = []
        at = self._at + 1
        for _ in range(2):
            try:
                key, at = _decode(_DECODER, self._text, _end_of_gap(self._text, at))
                colon = _COLON.match(self._text, at)
                if not isinstance(key, str) or colon is None:
                    return False
                value, at = _decode(_DECODER, self._text, colon.end())
            except (ValueError, RecursionError):
                return False
            if not isinstance(value, dict) or not value:
                return False
            found.append(value.keys())
        first, second = found
        return len(first & second) * 2 >= max(len(first), len(second))

    # Records --------------------------------------------------------------------------

    def _read_sequence(self) -> Generator[Record]:
        while self._peek():
            try:
                yield self._record(self._name, self._read_value())
            except _Broken as error:
                if not self._skip_broken(str(error), is_by_line=True):
                    return

    def _read_items(self, table: str) -> Generator[Record]:
        """The items of a list, from after its "[" to after its "]"."""
        while (start := self._peek()) != "]":
            if not start:
                self._note_early_end()
                return
            try:
                yield self._record(table, self._read_value())
            except _Broken as error:
                if not self._skip_broken(str(error)):
                    return
        self._move(self._at + 1)

    def _read_document(self) -> Generator[Record]:
        rest: dict[Hashable, Any] = {}
        line = self._line
        tables: set[str] = set()
        name = None  # of the rest, once it is given
        self._rest_values = 0
        try:
            for record in self._read_object((), rest):
                if record is not _FULL:
                    tables.add(record.table)
                    yield record
                    continue
                name = name or rest_name(self._name, tables)
                yield Record(name, line, _shallow(dict(rest)), lambda: "")
                rest.clear()
        except _Broken as error:
            self._skip_broken(str(error), is_all=True)
        if rest:
            name = name or rest_name(self._name, tables)
            yield Record(name, line, _shallow(rest), lambda: "")

    def _read_object(
        self, path: tuple[str, ...], rest: dict[Hashable, Any]
    ) -> Generator[Record]:
        """The tables in the object at _at. What is in none goes into `rest`."""
        is_map = self._is_chosen(path) or (
            not self._is_above_chosen(path) and self._is_map()
        )
        self._move(self._at + 1)
        while (start := self._peek()) != "}":
            if not start:
                self._note_early_end()
                return
            key = self._read_value().value
            if not isinstance(key, str) or self._peek() != ":":
                raise _Broken("a key is missing here")
            self._move(self._at + 1)
            place = (*path, key)
            start = self._peek()
            if is_map:
                found = self._read_value()
                value = found.value
                values: dict[Hashable, Any] = {"_key": key}
                for name, inner in (
                    value if isinstance(value, dict) else {"value": value}
                ).items():
                    _put(values, name, inner)
                found = found._replace(value=values)
                yield self._record(".".join(path) or self._name, found)
            elif start == "{" and len(place) < MAX_DEPTH and not self._starts("{}"):
                yield from self._read_object(place, rest)
            elif start == "[" and (self._is_chosen(place) or self._starts("[{")):
                self._move(self._at + 1)
                yield from self._read_items(".".join(place))
            else:
                try:
                    found = self._read_value(MOST_VALUE_CHARS if start == "[" else None)
                except _Long:
                    self._move(self._at + 1)
                    yield from self._read_items(".".join(place))
                else:
                    _put(rest, place, found.value)
                    self._rest_values += 1
                    if self._rest_values % MOST_REST_VALUES == 0:
                        yield _FULL
        self._move(self._at + 1)

    def _is_above_chosen(self, path: tuple[str, ...]) -> bool:
        start = "".join(f"{key}." for key in path)
        return self._record_path is not None and self._record_path.startswith(start)

    def _is_chosen(self, path: tuple[str, ...]) -> bool:
        is_chosen = ".".join(path) == self._record_path
        self._is_found |= is_chosen
        return is_chosen

    def _record(self, table: str, found: _Value) -> Record:
        values: dict[Hashable, Any]
        match found.value:
            case dict():
                values = flatten(found.value)
                if first := _FIRST_KEY.match(found.raw):
                    self._first_key = first[1]
            case list():
                values = {f"column_{n}": item for n, item in enumerate(found.value, 1)}
            case _:
                values = {"value": found.value}
        values = _shallow(values)
        if any(_has_rest(value) for value in values.values()):
            fix = f"keys past {MOST_KEYS:,} in one object kept as their JSON text"
            found.fixes.append((IssueKind.LONG, f"{fix}, in {REST_KEY}"))
        return Record(table, found.line, values, lambda: found.raw, found.fixes)

    # Text -----------------------------------------------------------------------------

    def _read_more(self) -> bool:
        """Read about as much again, so that a long record isn't begun too many
        times."""
        wanted = max(1_000_000, len(self._text) - self._at)
        parts = [self._text[self._at :]]
        self._offset += self._at
        self._at = 0
        while wanted > 0:
            line = next(self._lines, None)
            if line is None:
                self._has_ended = True
                break
            for kind, fix in line.fixes:
                self._note(kind, line.number, fix, line.raw, ())
            parts.append(line.text)
            wanted -= len(line.text)
        self._text = "".join(parts)
        return len(parts) > 1

    def _drop_used(self) -> None:
        if self._at > MOST_USED:
            self._offset += self._at
            self._text, self._at = self._text[self._at :], 0

    def _move(self, at: int) -> None:
        self._line += self._text.count("\n", self._at, at)
        self._at = at

    def _peek(self) -> str:
        """The next character that isn't white space or a comma. "" at the end."""
        while True:
            self._move(_end_of_gap(self._text, self._at))
            if self._at < len(self._text):
                return self._text[self._at]
            if not self._read_more():
                return ""

    def _starts(self, wanted: str) -> bool:
        """Whether these two characters are next, with or without space between them."""
        while True:
            end = _end_of_gap(self._text, self._at + 1)
            if end < len(self._text):
                return self._text[self._at] + self._text[end] == wanted
            if not self._read_more():
                return False

    def _read_value(self, most: int | None = None) -> _Value:
        """`most`: _Long if it has more characters."""
        fixes: list[tuple[IssueKind, str]] = []
        while True:
            text, at = self._text, self._at
            try:
                value, end = _decode(_DECODER, text, at)
            except json.JSONDecodeError as error:
                if at > MOST_USED:
                    # Else each broken record costs as much as all the text before it
                    self._drop_used()
                    continue
                why = f"{error.msg} (character {error.pos - at})"
                reach = self._offset + error.pos
                if most is not None and error.pos - at > most:
                    raise _Long from None
                is_cut = error.msg.startswith("Unterminated") or (
                    error.pos >= len(text) - NEAR_END
                )
                if is_cut and len(text) - at < MOST_RECORD_CHARS and self._read_more():
                    continue
                try:
                    value, end = _decode(_LENIENT, self._text, self._at)
                except (ValueError, RecursionError):
                    self._broken_at(reach)
                    raise _Broken(why) from None
                text = self._text  # _read_more() cuts it
                fixes = [(IssueKind.BROKEN, "line breaks or tabs in a string, kept")]
            except RecursionError as error:
                # Where it got too deep isn't told: what is read already is all of it
                self._broken_at(self._offset + len(text))
                raise _Broken(str(error)) from None
            except ValueError as error:  # an integer too long for Python
                raise _Broken(str(error)) from None
            if end == len(text) and self._read_more():
                continue  # a number may go on
            if most is not None and end - self._at > most:
                raise _Long
            raw = self._text[self._at : min(end, self._at + MOST_CHARS)]
            found = _Value(value, raw, self._line, fixes)
            self._move(end)
            return found

    def _broken_at(self, reach: int) -> None:
        """A record that begins in one that was broken, and is broken too, is the last
        one tried there: else each costs all the text after it."""
        if self._offset + self._at < self._reach:
            self._skip_to = max(reach, self._reach)
        self._reach = max(reach, self._reach)

    def _skip_broken(
        self, why: str, *, is_by_line: bool = False, is_all: bool = False
    ) -> bool:
        """Go on at the next record: the one after where the brackets of this one
        close, or else one that begins with the same key. False: none is left."""
        line = self._line
        own = _FIRST_KEY.match(self._text, self._at)
        key = self._first_key or (own and own[1])
        pattern = _NEXT_LINE
        if not is_by_line:
            begin = rf"\{{\s*{re.escape(key)}\s*:" if key else r"\{"
            pattern = re.compile(rf"[}}\]\s,](?={begin})")
        before = ""
        left = 0
        skip_to, self._skip_to = self._skip_to, 0
        # Of the record in a list, and in all the text where they were counted to
        depth = None if is_by_line or is_all or self._peek() not in "{[" else 0
        counted = self._offset + self._at
        while True:
            start = max(self._at + 1, skip_to - self._offset)
            found = None if is_all else pattern.search(self._text, start)
            end = found.end() if found else len(self._text)
            is_found = found is not None
            if depth is not None:
                depth, closed = _brackets(
                    self._text, counted - self._offset, end, depth
                )
                counted = self._offset + end
                after = closed and _end_of_gap(self._text, closed)
                if after and start <= after < len(self._text):
                    depth = None
                    if self._text[after] in "{[]":
                        is_found, end = True, after
            if not is_found and not self._has_ended:
                end = max(self._at, end - MOST_CHARS)  # the pattern may be cut here
            if len(before) < MOST_CHARS:
                before += self._text[self._at : end][:MOST_CHARS]
            left += end - self._at
            self._move(end)
            if not is_found and self._read_more():
                continue
            if not is_found:
                left += len(self._text) - self._at
                before += self._text[self._at :][:MOST_CHARS]
                self._move(len(self._text))
            fix = f"{left} characters dropped: {why}"
            self._note(IssueKind.BROKEN, line, fix, before, None)
            return is_found

    def _note_early_end(self) -> None:
        self._note(IssueKind.BROKEN, self._line, "the file ends too early", "", ())


def _brackets(text: str, begin: int, end: int, depth: int) -> tuple[int, int | None]:
    """Of a record that is `depth` deep at `begin`: how deep it is at `end`, or where
    before it its brackets close. Its strings may hold brackets."""
    for token in _BRACKET.finditer(text, begin, end):
        if token[0] in "{[":
            depth += 1
        elif token[0] in "}]":
            depth -= 1
            if depth <= 0:
                return 0, token.end()
    return depth, None


def _end_of_gap(text: str, at: int) -> int:
    found = _GAP.match(text, at)
    return found.end() if found else at


def _is_list_of_objects(text: str, at: int) -> bool:
    try:
        value, _ = _decode(_DECODER, text, at)
    except (ValueError, RecursionError):
        return False
    return bool(value) and all(isinstance(item, dict) for item in value)


def _is_lenient(text: str, at: int) -> bool:
    """Whether it is read with line breaks or tabs in a string."""
    try:
        _decode(_LENIENT, text, at)
    except (ValueError, RecursionError):
        return False
    return True


def _shallow(values: dict[Hashable, Any]) -> dict[Hashable, Any]:
    """Each value nested deeper than MOST_NESTING as its JSON text."""
    deep = {
        key
        for key, value in values.items()
        if isinstance(value, dict | list) and _is_too_deep(value)
    }
    if not deep:
        return values
    return {
        key: _as_text(value) if key in deep else value for key, value in values.items()
    }


def _is_too_deep(value: Any) -> bool:
    todo = [(value, 1)]
    while todo:
        inner, depth = todo.pop()
        if isinstance(inner, dict):
            inner = inner.values()
        elif not isinstance(inner, list):
            continue
        if depth > MOST_NESTING:
            return True
        todo.extend((each, depth + 1) for each in inner)
    return False


class _Written(str):
    """Text that _as_text() has made already."""


def _as_text(value: Any) -> str:
    """As tables writes a list or object, texts trimmed, but without recursion."""
    parts: list[str] = []
    todo: list[Any] = [value]
    while todo:
        inner = todo.pop()
        if isinstance(inner, _Written):
            parts.append(inner)
        elif isinstance(inner, dict | list):
            is_dict = isinstance(inner, dict)
            items = (
                list(inner.items())
                if isinstance(inner, dict)
                else list(enumerate(inner))
            )
            parts.append("{" if is_dict else "[")
            todo.append(_Written("}" if is_dict else "]"))
            # Last first: what is taken last is written first
            for place, (key, each) in reversed(list(enumerate(items))):
                todo.append(trim(each) if isinstance(each, str) else each)
                if is_dict:
                    todo.append(_Written(f"{json.dumps(key, ensure_ascii=False)}: "))
                if place:
                    todo.append(_Written(", "))
        elif isinstance(inner, Decimal):
            parts.append(str(inner))
        else:
            parts.append(json.dumps(inner, ensure_ascii=False))
    return "".join(parts)


def _has_rest(value: Any) -> bool:
    if isinstance(value, Twice):
        return any(isinstance(each, _RestText) for each in value)
    return isinstance(value, _RestText)


def _is_whole(line: str) -> bool:
    try:
        return _decode(_DECODER, line, 0)[1] == len(line)
    except (ValueError, RecursionError):
        return False
