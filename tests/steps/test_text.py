"""Steps of text.py, headers.py and hashing.py, tested module by module.

Values are Python literals, so bytes, surrogates and None can be written; "x" * 70 is
a run of 70 x, and texts can be added with +.
"""

import ast
import io
import json
import os
import re
import string
import subprocess
import sys
import time
import tracemalloc
import warnings
from itertools import product
from typing import Any

import hypothesis.strategies as st
import pytest
from hypothesis import given as holds
from hypothesis import settings
from pytest_bdd import given, parsers, scenarios, then, when

from junk_reader import Refused, text
from junk_reader.hashing import RowHash, RowsHash
from junk_reader.headers import Headers, free_name, latinize
from junk_reader.issues import shown
from junk_reader.text import (
    Encoding,
    clean_text,
    encoding_choices,
    find_encoding,
    likely_encodings,
    read_lines,
    trim,
    with_declared,
    without_mojibake,
)

scenarios("text")


def literal(written: str) -> Any:
    return _value(ast.parse(written, mode="eval").body)


def _value(node: ast.expr) -> Any:
    match node:
        case ast.BinOp(left=left, op=ast.Mult(), right=right):
            return _value(left) * _value(right)
        case ast.BinOp(left=left, op=ast.Add(), right=right):
            return _value(left) + _value(right)
        case ast.List(elts=elements):
            return [_value(each) for each in elements]
        case _:
            return ast.literal_eval(node)


class CountedFile(io.BytesIO):
    """Counts the bytes read of it."""

    taken = 0

    def read(self, size: int | None = -1, /) -> bytes:
        data = super().read(size)
        self.taken += len(data)
        return data


class Texts:
    def __init__(self) -> None:
        self.data = b""
        self.file: CountedFile | None = None
        self.encoding: Encoding | None = None
        self.lines: list[text.Line] = []
        self.error: Exception | None = None
        self.result: Any = None
        self.fixes: list[tuple[str, str]] = []
        self.headers = Headers()
        self.problems: list[str | None] = []
        self.columns: list[str] = []
        self.hashes: list[tuple[int, str]] = []


@pytest.fixture
def texts() -> Texts:
    return Texts()


# Files and encodings


@given(
    parsers.re(
        r'the text (?P<written>".*") in "(?P<name>[\w-]+)"(?:, (?P<times>\d+) times)?$'
    )
)
def the_text(texts: Texts, written: str, name: str, times: str | None) -> None:
    texts.data += literal(written).encode(name) * int(times or 1)


@given(parsers.re(r"the bytes (?P<written>b[\"'].*)$"))
def the_bytes(texts: Texts, written: str) -> None:
    texts.data += literal(written)


@given(parsers.parse("pieces of {size:d} bytes, {count:d} of them"))
def small_pieces(monkeypatch: pytest.MonkeyPatch, size: int, count: int) -> None:
    monkeypatch.setattr(text, "PIECE_BYTES", size)
    monkeypatch.setattr(text, "PIECES", count)


@given(parsers.parse("lines of at most {count:d} characters"))
def short_lines(monkeypatch: pytest.MonkeyPatch, count: int) -> None:
    monkeypatch.setattr(text, "MOST_LINE_CHARS", count)


@given(parsers.parse('the encoding "{name}" with other "{other}" was found'))
def encoding_found(texts: Texts, name: str, other: str) -> None:
    texts.encoding = Encoding(name, other)


@when("its encoding is found")
@when("its encoding is found from its start")
def encoding_is_found(texts: Texts) -> None:
    texts.file = CountedFile(texts.data)
    texts.encoding = find_encoding(texts.file)


@when("its encoding is found with its size")
def encoding_is_found_with_size(texts: Texts) -> None:
    texts.file = CountedFile(texts.data)
    texts.encoding = find_encoding(texts.file, len(texts.data))


@when(parsers.parse('it declares "{declared}"'))
def it_declares(texts: Texts, declared: str) -> None:
    assert texts.encoding is not None
    with warnings.catch_warnings():
        warnings.simplefilter("error")  # as Python 3.17 refuses a name not in ASCII
        texts.encoding = with_declared(texts.encoding, declared)


@when("the choices of encodings are made")
def choices_are_made(texts: Texts) -> None:
    texts.result = encoding_choices(texts.data, find_encoding(io.BytesIO(texts.data)))


@when("the likely encodings are told")
def likely_are_told(texts: Texts) -> None:
    texts.result = likely_encodings(texts.data)


@then(parsers.re(r'the encoding is "(?P<name>[\w-]+)"$'))
def encoding_is(texts: Texts, name: str) -> None:
    assert texts.encoding is not None
    assert texts.encoding.name == name


@then(parsers.parse('the encoding is "{name}" with other "{other}"'))
def encoding_with_other_is(texts: Texts, name: str, other: str) -> None:
    assert texts.encoding == Encoding(name, other)


@then(parsers.parse("at most {count:d} bytes were read"))
def bytes_read(texts: Texts, count: int) -> None:
    assert texts.file is not None
    assert texts.file.taken <= count


# Lines


def lines_read(texts: Texts, options: dict[str, Any]) -> None:
    encoding = texts.encoding or find_encoding(io.BytesIO(texts.data))
    if "name" in options:
        encoding = Encoding(
            options.pop("name"),
            options.pop("other", text.USUAL),
            options.pop("chosen", False),
        )
    texts.encoding = encoding
    try:
        texts.lines = list(read_lines(io.BytesIO(texts.data), encoding, **options))
    except Refused as error:
        texts.error = error


@when("its lines are read")
def lines_are_read(texts: Texts) -> None:
    lines_read(texts, {})


@when(parsers.parse("its lines are read with {options}"))
def lines_are_read_with(texts: Texts, options: str) -> None:
    lines_read(texts, json.loads(options))


def no_error(texts: Texts) -> None:
    if texts.error is not None:
        raise AssertionError(f"refused: {texts.error}")


@then(parsers.parse("the lines are {written}"))
def lines_are(texts: Texts, written: str) -> None:
    no_error(texts)
    assert [[line.number, line.text] for line in texts.lines] == literal(written)


@then("no line has a fix")
def no_fixes(texts: Texts) -> None:
    no_error(texts)
    assert [line.fixes for line in texts.lines if line.fixes] == []


@then(parsers.parse("line {number:d} has the fixes {written}"))
def line_fixes(texts: Texts, number: int, written: str) -> None:
    no_error(texts)
    line = next(line for line in texts.lines if line.number == number)
    assert [[kind.value, fix] for kind, fix in line.fixes] == literal(written)


@then(parsers.parse("line {number:d} is shown as {written}"))
def line_shown(texts: Texts, number: int, written: str) -> None:
    no_error(texts)
    line = next(line for line in texts.lines if line.number == number)
    assert shown(line.raw) == literal(written)


@then(parsers.parse("line {number:d} reads {written}"))
def line_reads(texts: Texts, number: int, written: str) -> None:
    no_error(texts)
    line = next(line for line in texts.lines if line.number == number)
    assert line.text == literal(written)


@then(parsers.parse('reading the lines is refused with "{message}"'))
def lines_refused(texts: Texts, message: str) -> None:
    assert texts.error is not None, "it was not refused"
    assert message in str(texts.error)


# Values


@when(parsers.re(r'the value (?P<written>.+) is cleaned as "(?P<other>[\w-]+)"$'))
def value_is_cleaned(texts: Texts, written: str, other: str) -> None:
    texts.result, fixes = clean_text(literal(written), other)
    texts.fixes = [(kind.value, fix) for kind, fix in fixes]


@when(parsers.re(r"the value (?P<written>.+) is trimmed$"))
def value_is_trimmed(texts: Texts, written: str) -> None:
    texts.result = trim(literal(written))


@when(parsers.re(r"the mojibake is taken out of (?P<written>[\"'].*[\"'])$"))
def mojibake_out(texts: Texts, written: str) -> None:
    texts.result = without_mojibake(literal(written))


@when(
    parsers.re(r"the mojibake is taken out of (?P<written>.+) misread as (?P<name>.+)$")
)
def mojibake_out_misread(texts: Texts, written: str, name: str) -> None:
    texts.result = without_mojibake(literal(written).encode().decode(name))


@then(parsers.parse("the result is {written}"))
def result_is(texts: Texts, written: str) -> None:
    assert texts.result == literal(written)


@then(parsers.parse("the result starts with {written}"))
def result_starts_with(texts: Texts, written: str) -> None:
    assert texts.result.startswith(literal(written))


@then(parsers.parse("the result has {written}"))
def result_has(texts: Texts, written: str) -> None:
    assert literal(written) in texts.result


@then(parsers.parse("the fixes are {written}"))
def fixes_are(texts: Texts, written: str) -> None:
    assert [list(each) for each in texts.fixes] == literal(written)


# Headers


@when(parsers.parse("the name {written} is latinized"))
def name_is_latinized(texts: Texts, written: str) -> None:
    texts.result = latinize(literal(written))


@when(parsers.parse("a free name is made of {written} beside {taken}"))
def free_name_made(texts: Texts, written: str, taken: str) -> None:
    texts.result = free_name(literal(written), set(literal(taken)))


@when(
    parsers.parse("a free name of at most {most:d} is made of {written} beside {taken}")
)
def free_name_made_short(texts: Texts, most: int, written: str, taken: str) -> None:
    texts.result = free_name(literal(written), set(literal(taken)), most)


@when(parsers.parse("the columns {written} are added"))
def columns_are_added(texts: Texts, written: str) -> None:
    texts.problems = [texts.headers.add(each)[1] for each in literal(written)]


@when("the headers go on in new ones, as JSON saved them")
def headers_go_on(texts: Texts) -> None:
    saved = json.loads(json.dumps(texts.headers.as_json()))
    texts.headers = Headers()
    texts.headers.go_on(saved)


@then(parsers.parse("the fixed names are {written}"))
def fixed_names(texts: Texts, written: str) -> None:
    assert texts.headers.fixed == literal(written)


@then(parsers.parse("the originals are {written}"))
def originals(texts: Texts, written: str) -> None:
    assert [each["original"] for each in texts.headers.as_json()] == literal(written)


@then(parsers.parse("the problems are {written}"))
def problems(texts: Texts, written: str) -> None:
    assert texts.problems == literal(written)


# Hashes


@when(
    parsers.re(r"the rows (?P<written>.+) are hashed (?P<order>in order|in any order)$")
)
def rows_are_hashed(texts: Texts, written: str, order: str) -> None:
    hashed = RowsHash(in_order=order == "in order")
    for row in literal(written):
        hashed.add(row)
    texts.hashes.append((hashed.count, hashed.hexdigest()))


@when(parsers.parse("the rows {first} are hashed {order}, and {then} after going on"))
def rows_hashed_going_on(texts: Texts, first: str, order: str, then: str) -> None:
    in_order = order == "in order"
    before = RowsHash(in_order=in_order)
    for row in literal(first):
        before.add(row)
    hashed = RowsHash(in_order=in_order)
    hashed.go_on(json.loads(json.dumps(before.state())))
    for row in literal(then):
        hashed.add(row)
    texts.hashes.append((hashed.count, hashed.hexdigest()))


@given(parsers.parse("the columns of the table are {written}"))
@when(parsers.parse("the columns of the table are {written}"))
def the_columns(texts: Texts, written: str) -> None:
    texts.columns = literal(written)


@when(parsers.parse("the row {written} is hashed with the extra {extra}"))
def row_is_hashed(texts: Texts, written: str, extra: str) -> None:
    digest = RowHash(texts.columns).digest(literal(written), literal(extra))
    texts.hashes.append((1, digest))


@then("the hashes are the same")
def hashes_same(texts: Texts) -> None:
    assert len(set(texts.hashes)) == 1, texts.hashes


@then("the first two hashes are the same, and the third differs")
def first_two_same(texts: Texts) -> None:
    first, second, third = texts.hashes
    assert first == second != third


@then("the hashes all differ")
def hashes_differ(texts: Texts) -> None:
    assert len(set(texts.hashes)) == len(texts.hashes), texts.hashes


@then(parsers.parse("the counts are {written}"))
def counts_are(texts: Texts, written: str) -> None:
    assert [count for count, _ in texts.hashes] == literal(written)


@then(parsers.parse('the hash is "{digest}"'))
def hash_is(texts: Texts, digest: str) -> None:
    assert texts.hashes[-1][1] == digest


@when(
    parsers.parse("its encoding is found with its size, in less than {megabytes:d} MB")
)
def encoding_found_in_memory(texts: Texts, megabytes: int) -> None:
    tracemalloc.start()
    try:
        encoding_is_found_with_size(texts)
        peak = tracemalloc.get_traced_memory()[1]
    finally:
        tracemalloc.stop()
    assert peak < megabytes << 20, f"{peak >> 20} MB"


@when(
    parsers.re(
        r"the rows (?P<written>.+) are hashed in order, with (?P<seeds>\d+) hash seeds$"
    )
)
def rows_hashed_with_seeds(texts: Texts, written: str, seeds: str) -> None:
    code = "import ast, sys; from junk_reader.hashing import RowsHash; h = RowsHash()\n"
    code += "rows = ast.literal_eval(sys.stdin.buffer.read().decode())\n"
    code += "for row in rows: h.add(row)\nprint(h.hexdigest())"
    for seed in range(int(seeds)):
        environment = {**os.environ, "PYTHONHASHSEED": str(seed)}
        done = subprocess.run(
            [sys.executable, "-c", code],
            input=written,  # an argument holds only what the locale can encode
            env=environment,
            capture_output=True,
            encoding="utf-8",
            errors="replace",
            check=True,
        )
        texts.hashes.append((1, done.stdout.strip()))


@when(
    parsers.parse(
        '{count:d} columns "{name}" are added, in less than {seconds:d} seconds'
    )
)
def many_columns_added(texts: Texts, count: int, name: str, seconds: int) -> None:
    start = time.monotonic()
    for _ in range(count):
        texts.headers.add(name)
    assert time.monotonic() - start < seconds


@when(
    parsers.parse(
        "{count:d} long names alike are added {times:d} times each, "
        "in less than {seconds:d} seconds"
    )
)
def long_names_added(texts: Texts, count: int, times: int, seconds: int) -> None:
    ends = ["".join(pair) for pair in product(string.ascii_lowercase, repeat=2)]
    start = time.monotonic()
    for _ in range(times):
        for end in ends[:count]:
            texts.headers.add("x" * 61 + end)
    assert time.monotonic() - start < seconds


@then(parsers.parse("every fixed name is its own, and none is longer than {most:d}"))
def names_all_different(texts: Texts, most: int) -> None:
    assert len(set(texts.headers.fixed)) == len(texts.headers.fixed)
    assert max(map(len, texts.headers.fixed)) <= most


@then(parsers.parse('the last fixed name is "{name}"'))
def last_fixed_name(texts: Texts, name: str) -> None:
    assert texts.headers.fixed[-1] == name


@then(
    parsers.parse(
        "no part has more than {most:d} characters, and together they are all of it"
    )
)
def parts_bounded(texts: Texts, most: int) -> None:
    no_error(texts)
    assert max(len(line.raw) for line in texts.lines) <= most
    whole = "".join(line.raw for line in texts.lines)
    assert whole.encode(errors="surrogateescape") == texts.data


# Properties

_ENDINGS = re.compile(r"\r\n|\r|\n")


@settings(max_examples=500, deadline=None)
@holds(
    st.lists(st.sampled_from([b"a", b"\r", b"\n", b"\xff", b"\xc3\xa9", b"\x00"]))
    | st.binary(max_size=60).map(lambda data: [data]),
    st.sampled_from([-1, 1, 2, 3, 4, 7]),
)
def test_lines_keep_every_byte_and_count_each_ending_once(
    pieces: list[bytes], most: int
) -> None:
    data = b"".join(pieces).removeprefix(b"\xef\xbb\xbf")
    lines = list(
        read_lines(
            io.BytesIO(data), Encoding("utf-8"), most_chars=most, keep_bytes=True
        )
    )
    whole = "".join(line.raw for line in lines)
    assert whole.encode(errors="surrogateescape") == data
    before = ""
    for line in lines:
        assert line.number == 1 + len(_ENDINGS.findall(before))
        before += line.raw


@settings(max_examples=500, deadline=None)
@holds(st.text(max_size=40), st.sampled_from([text.USUAL, *text.LIKELY]))
def test_any_text_is_cleaned_shown_named_and_hashed(value: str, other: str) -> None:
    clean_text(value, other)
    shown(value)
    latinize(value)
    Headers().add(value)
    assert len(RowHash(["a"]).digest([value], [value])) == 64
    RowsHash().add([value, {value: {value}}])
