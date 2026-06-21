"""The records of an XML file, read one by one whatever its size, and whatever is broken
in it.

An element that is there more than once is a record, and each kind of them a table,
called by its path ("users.user"); in a record too, when it is there more than
MOST_IN_RECORD times. All the rest of the file is one row of a table called as the
file, or more rows when it has more than MOST_REST_VALUES values. No entity is
expanded, and nothing outside the file is read.
"""

import re
from collections import Counter
from collections.abc import Generator, Hashable, Iterator
from contextlib import suppress
from functools import partial
from html.entities import html5
from typing import Any

from lxml import etree

from junk_reader.errors import Refused
from junk_reader.issues import IssueKind, Note
from junk_reader.records import Record
from junk_reader.tables import MAX_DEPTH, flatten, rest_name
from junk_reader.text import Line

# Of an element in one holder. More are a table, as if chosen: a record can't hold them
MOST_IN_RECORD = 10_000
# Of the row of all the rest of the file. More go on in another row
MOST_REST_VALUES = 10_000
# Of what lxml holds between two tags: a text, a comment, a CDATA section never closed
MOST_TEXT_BYTES = 1 << 25

type Path = tuple[str, ...]
type Element = etree._Element
type Event = tuple[str, Element, int]

_DECLARED = re.compile(rb"""<\?xml[^>]*?encoding\s*=\s*["']([A-Za-z0-9._-]+)["']""")
_CONTROLS = re.compile("[\x00-\x08\x0b\x0c\x0e-\x1f\ufffe\uffff]")
# What begins and ends a CDATA section or a comment
_MARKS = re.compile(r"(<!\[CDATA\[|\]\]>|<!--|-->)")
_ENDS = {"<![CDATA[": "]]>", "<!--": "-->"}
_AND = re.compile(r"&(?:(#\w+|\w+);)?")
_CHARACTER = re.compile(r"#(?:x([0-9a-fA-F]+)|([0-9]+))")
# A "<" that begins no tag: "a < b", "a<b)", "</1>". Non-ASCII may be in a name, a
# tag that is broken after its name is left to lxml, and a cut line may end in a tag
# One class each: alternatives that overlap backtrack without end on a long name
_START = r"[A-Za-z_:\x80-\U0010ffff]"
_NAME = rf"{_START}[\w.:\x80-\U0010ffff-]*"
_LONE_LT = re.compile(rf"<(?!{_NAME}(?:[\s/>=\"']|\Z)|[/!?]|\Z)")
_OWN_ENTITIES = {"amp", "lt", "gt", "quot", "apos"}
# Of the file's own, with their value in it: not those of another file
_DECLARED_ENTITY = re.compile(r"""<!ENTITY\s+([^\s%"'>]+)\s+["']""")


def declared_encoding(start: bytes) -> str | None:
    found = _DECLARED.search(start[:500])
    return found[1].decode() if found else None


class _Parser:
    """lxml, which reads on after most errors. It begins anew when one ends the
    document."""

    def __init__(
        self, *, is_safe: bool, entities: set[str], ends_all: bool = True
    ) -> None:
        # Without the limits, entities in attributes could grow without end
        self._is_safe = is_safe
        self._entities = entities  # that the file declares: kept as they are written
        self._ends_all = ends_all  # also the elements that the end of the file cuts
        self._end: str | None = None  # of the CDATA or comment the text is in
        self._root: str | None = None
        self._has_ended = False
        self._depth = 0
        self.was_cut = False  # by a stray end tag
        self._unread = 0  # bytes given to lxml since its last event: it holds them
        self._begin(1)

    def _begin(self, line: int) -> None:
        self._before = line - 1  # lines that were read by another one
        self._parser = etree.XMLPullParser(
            events=("start", "end"),
            recover=True,
            encoding="utf-8",  # whatever it says: it is decoded already
            resolve_entities=False,
            no_network=True,
            load_dtd=False,
            huge_tree=self._is_safe,
        )
        self._errors = 0
        self._has_ended = False
        self._depth = 0

    def read(self, lines: Iterator[Line], note: Note) -> Generator[Event]:
        """Each element as it starts and ends, and the line it starts on."""
        number = 1
        for line in lines:
            number = line.number
            text = self._repair(line)
            for kind, fix in line.fixes:
                note(kind, number, fix, line.raw, ())
            if self._has_ended:
                if not text.strip():
                    continue
                self._begin(number)
                if self._root and not re.match(
                    rf"[\s\ufeff]*<(\?xml|!|{re.escape(self._root)}\b)", text
                ):
                    # Its root was ended by a stray end tag: put it back
                    self._parser.feed(f"<{self._root}>".encode())
                    self.was_cut = True
            data = text.encode(errors="replace")
            with suppress(etree.XMLSyntaxError):  # in the error log as well
                self._parser.feed(data)
            self._unread += len(data)
            yield from self._events(number)
            if self._unread > MOST_TEXT_BYTES:
                raise Refused(
                    f"line {number} has more than {MOST_TEXT_BYTES:,} bytes between two"
                    " tags"
                )
            self._note_errors(note, line)
        if not self._has_ended:
            note(IssueKind.BROKEN, number, "the file ends too early", "", ())
            if not self._ends_all:
                return
        with suppress(etree.XMLSyntaxError):
            self._parser.close()
        yield from self._events(number)

    def _events(self, number: int) -> Generator[Event]:
        for event, element in self._parser.read_events():
            self._unread = 0
            if event == "start":
                self._depth += 1
                if self._depth == 1 and self._root is None:
                    self._root = _local(element.tag)
            else:
                self._depth -= 1
                self._has_ended = self._depth == 0
            line = self._before + (element.sourceline or number - self._before)
            yield event, element, line

    def _note_errors(self, note: Note, line: Line) -> None:
        errors = self._parser.feed_error_log
        for error in list(errors)[self._errors :]:
            note(
                IssueKind.BROKEN, line.number, f"read on: {error.message}", line.raw, ()
            )
        self._errors = len(errors)

    def _repair(self, line: Line) -> str:
        """What would make lxml leave something out: a "&" alone, &nbsp;, control
        characters, a "<" that begins no tag, &#xD800;."""
        text, count = _CONTROLS.subn("", line.text)
        if count:
            fix = f"{count} control characters removed"
            line.fixes.append((IssueKind.BROKEN, fix))
        if (
            self._end is None
            and "&" not in text
            and "<!" not in text
            and not _LONE_LT.search(text)
        ):
            return text
        repaired = surrogates = lone = undefined = 0

        def replace(found: re.Match[str]) -> str:
            nonlocal repaired, surrogates, undefined
            name = found[1]
            if name and (character := _CHARACTER.fullmatch(name)):
                hexadecimal, decimal = character.groups()
                code = int(hexadecimal, 16) if hexadecimal else int(decimal)
                if not 0xD800 <= code <= 0xDFFF:
                    return found[0]
                # lxml would make text that can't be decoded of it
                surrogates += 1
                return f"&amp;{name};"
            if name and (name[0] == "#" or name in _OWN_ENTITIES):
                return found[0]
            if name in self._entities:
                # As it is written: lxml counts each use towards a limit that would stop
                # it, and would expand it in an attribute
                return f"&amp;{name};"
            if name and f"{name};" not in html5:
                # lxml would drop it from an attribute
                undefined += 1
                return f"&amp;{name};"
            repaired += 1
            return html5[f"{name};"].replace("&", "&amp;") if name else "&amp;"

        parts = _MARKS.split(text)
        for index, part in enumerate(parts):
            if self._end is None and part in _ENDS:
                self._end = _ENDS[part]
            elif part == self._end:
                self._end = None
            elif self._end != "]]>" and index % 2 == 0:
                # A "&" in a comment as well, as ATLAS does
                repaired_part = _AND.sub(replace, part)
                if self._end is None:
                    # One alone stops lxml for good, and all after it is lost
                    repaired_part, found = _LONE_LT.subn("&lt;", repaired_part)
                    lone += found
                parts[index] = repaired_part
        if repaired:
            fix = f'{repaired} "&" that are no XML read as they are meant'
            line.fixes.append((IssueKind.BROKEN, fix))
        if surrogates:
            fix = f"{surrogates} references to no character kept as they are written"
            line.fixes.append((IssueKind.BROKEN, fix))
        if lone:
            fix = f'{lone} "<" that begin no tag read as text'
            line.fixes.append((IssueKind.BROKEN, fix))
        if undefined:
            fix = f"{undefined} entities not defined kept as they are written"
            line.fixes.append((IssueKind.BROKEN, fix))
        return "".join(parts)


class XmlParser:
    """Reads the file twice: all of it, to see what it looks like, and then again for
    its records.

    - `record_tag`: the elements with this name are records, however often they are
      there
    - `is_start`: the file goes on, so an element that has no end yet is left out
    """

    def __init__(
        self,
        start: Iterator[Line],
        lines: Iterator[Line],
        name: str,
        note: Note,
        *,
        record_tag: str | None = None,
        is_start: bool = False,
    ) -> None:
        self._lines = lines
        self._name = name
        self._note = note
        self._record_tag = record_tag
        self._is_start = is_start
        self._is_safe = True
        self._entities: set[str] = set()
        self._holders: set[Path] = set()  # elements that records are in
        self._single: set[Path] = set()  # elements there is one of, in a holder
        self._known: dict[str, Path] = {}
        self._look(start)

    def _look(self, lines: Iterator[Line]) -> None:
        most: dict[Path, int] = {}
        path: list[str] = []
        inside: list[Counter[str]] = [Counter()]

        def start() -> Generator[Line]:
            for line in lines:
                if "<!ENTITY" in line.text:
                    self._is_safe = False
                    self._entities.update(_DECLARED_ENTITY.findall(line.text))
                yield line

        parser = _Parser(is_safe=True, entities=self._entities)
        for event, element, _ in parser.read(start(), lambda *_: None):
            if event == "start":
                tag = _local(element.tag)
                inside[-1][tag] += 1
                path.append(tag)
                place = tuple(path)
                most[place] = max(most.get(place, 0), inside[-1][tag])
                inside.append(Counter())
            elif path:
                path.pop()
                inside.pop()
                _forget(element)

        chosen = {place for place in most if place[-1] == self._record_tag}
        if self._record_tag and not chosen:
            raise Refused(f"no <{self._record_tag}> elements found in it")
        if not self._record_tag:
            chosen = {place for place, count in most.items() if count > MOST_IN_RECORD}
        repeated = {place for place, count in most.items() if count > 1 and place[1:]}
        if chosen:
            # What holds them is no record then: its own values go with the rest
            holders = {place[:end] for place in chosen for end in range(1, len(place))}
            repeated = (repeated - holders) | {place for place in chosen if place[1:]}
        before = {place[:end] for place in repeated for end in range(1, len(place))}
        self._holders = {place[:1] for place in most}
        for place in sorted(most, key=len):
            if place[:-1] not in self._holders or place in repeated:
                continue
            if place in before:
                self._holders.add(place)
            elif len(place) > 1:
                self._single.add(place)
        # For an element whose holder was ended by a stray end tag. Not one that is in
        # more than one holder: which of them it was in can't be known
        held = [place for place in repeated if place[:-1] in self._holders]
        times = Counter(place[-1] for place in held)
        self._known = {place[-1]: place for place in held if times[place[-1]] == 1}

    def read(self) -> Generator[Record]:
        path: list[str] = []
        rest: dict[Hashable, Any] = {}
        kept = 0  # values in the rest
        rest_table = None  # once a row of it is given
        tables: set[str] = set()
        parser = _Parser(
            is_safe=self._is_safe, entities=self._entities, ends_all=not self._is_start
        )
        for event, element, line in parser.read(self._lines, self._note):
            if event == "start":
                path.append(_local(element.tag))
                continue
            place = tuple(path)
            path.pop()
            if place in self._holders:
                kept += _put_at(rest, place[1:], _own_values(element))
            elif place[:-1] in self._holders:
                value = to_value(element)
                is_moved = parser.was_cut and place[-1] in self._known
                if place in self._single and not is_moved:
                    kept += _put_at(rest, place[1:-1], {place[-1]: value})
                else:
                    known = self._known.get(place[-1], place) if is_moved else place
                    name = ".".join(known[1:])
                    tables.add(name)
                    values = value if isinstance(value, dict) else {"value": value}
                    # Made before the element is cleared, when the row has an issue
                    yield Record(name, line, flatten(values), partial(_raw, element))
            else:
                continue  # it is in a record, which isn't whole yet
            for text in _forget(element):
                kept += _put_at(rest, place[1:-1], {"#text": text})
            if kept >= MOST_REST_VALUES:
                rest_table = rest_table or rest_name(self._name, tables)
                yield Record(rest_table, 1, flatten(rest), lambda: "")
                rest, kept = {}, 0
        if rest:
            rest_table = rest_table or rest_name(self._name, tables)
            yield Record(rest_table, 1, flatten(rest), lambda: "")


def to_value(element: Element, depth: int = 1) -> Any:
    """Its attributes, its children by name, and its text. Only text: the text
    itself."""
    if depth >= MAX_DEPTH:
        return _raw(element)
    values = _attributes(element)
    for child in element:
        if isinstance(child.tag, str):
            _put(values, _local(child.tag), to_value(child, depth + 1))
    text = "".join([element.text or "", *map(_after, element)]).strip()
    if not values:
        return text or None
    if text:
        values["#text"] = text
    return values


def _attributes(element: Element) -> dict[str, Any]:
    values: dict[str, Any] = {}
    # attrib.items() looks each value up by its name: quadratic in their number
    for value in element.xpath("@*"):
        _put(values, f"@{_local(value.attrname)}", str(value))
    return values


def _own_values(element: Element) -> dict[str, Any]:
    values = _attributes(element)
    for text in _texts([element.text, *map(_after, element)]):
        _put(values, "#text", text)
    return values


def _after(child: Element) -> str:
    """The text after it, and a &name; as it is written."""
    own = child.text if child.tag is etree.Entity else None
    return f"{own or ''}{child.tail or ''}"


def _texts(found: list[str | None]) -> list[str]:
    return [text for each in found if (text := (each or "").strip())]


def _put(values: dict[Any, Any], name: str, value: Any) -> None:
    """An element that is there more than once becomes a list."""
    if name not in values:
        values[name] = value
    elif isinstance(values[name], list):
        values[name].append(value)
    else:
        values[name] = [values[name], value]


def _put_at(values: dict[Any, Any], path: Path, new: dict[str, Any]) -> int:
    """How many values it put."""
    if not new:
        return 0
    for name in path:
        inner = values.setdefault(name, {})
        if not isinstance(inner, dict):
            inner = values[name] = {"#text": inner}
        values = inner
    for name, value in new.items():
        _put(values, name, value)
    return len(new)


def _local(tag: Any) -> str:
    """Without its namespace. Comments and the like have no name."""
    return tag.rpartition("}")[2] if isinstance(tag, str) else ""


def _raw(element: Element) -> str:
    """Bytes that are no UTF-8 as surrogates, as shown() writes them."""
    data = etree.tostring(element, encoding="utf-8", with_tail=False)
    return str(data.decode("utf-8", "surrogateescape"))


def _forget(element: Element) -> list[str]:
    """Free its memory, and that of those before it. Returns the text between those."""
    element.clear(keep_tail=True)  # what is after it may not be read yet
    parent = element.getparent()
    if parent is None:
        return []
    found = [parent.text]
    parent.text = None
    while element.getprevious() is not None:
        found.append(_after(parent[0]))
        del parent[0]
    return _texts(found)
