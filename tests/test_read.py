import dataclasses
import gzip
import json
import os
import subprocess
import sys
import threading
import time
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape

import pytest

import junk_reader
from junk_reader import Extra, Issue, Settings


def test_reads_a_messy_file(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id, name ,city\n1," Ali, B ",x\n\n2\n3,NULL,y,extra\n')

    result = junk_reader.read(path, null_values=["NULL"])

    assert result.columns == ["id", "name", "city"]
    assert result.rows == [
        ["1", "Ali, B", "x"],
        ["2", None, None],
        ["3", None, "y"],
    ]
    assert [issue.type for issue in result.issues] == ["BLANK", "SHORT", "LONG"]


def test_long_delimiter(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id||name\n1||a|b\n")

    result = junk_reader.read(path, delimiter="||")

    assert result.rows == [["1", "a|b"]]


def test_missing_file():
    with pytest.raises(FileNotFoundError):
        junk_reader.read("missing.csv")


def test_unknown_extension():
    with pytest.raises(ValueError):
        junk_reader.read("users.xyz")


def test_reads_in_batches(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\n\n2\n3,sara\n")

    reader = junk_reader.RowReader(path, batch_size=2)

    assert reader.columns == ["id", "name"]
    assert list(reader) == [[["1", "ali"], ["2", None]], [["3", "sara"]]]
    assert [issue.type for issue in reader.take_issues()] == ["BLANK", "SHORT"]
    assert reader.take_issues() == []


def test_batch_size_must_be_positive(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n")

    with pytest.raises(ValueError):
        junk_reader.RowReader(path, batch_size=0)

def test_quoted_value_over_two_lines(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,note\n1,"two\nlines"\n2,ok\n')

    result = junk_reader.read(path)

    assert result.rows == [["1", "two\nlines"], ["2", "ok"]]
    assert result.issues == []


def test_unclosed_quote_keeps_the_other_rows(tmp_path):
    path = tmp_path / "users.csv"
    rows = "".join(f"{i},ok\n" for i in range(2, 300))
    path.write_text('id,note\n1,"oops\n' + rows + '300,"end\n')

    result = junk_reader.read(path)

    assert len(result.rows) == 300
    assert result.rows[0] == ["1", '"oops']
    assert [(i.type, i.line) for i in result.issues] == [
        ("QUOTES", 2),
        ("QUOTES", 301),
    ]


def test_repeated_and_blank_headers(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,email,email,\n1,a,b,c\n")

    result = junk_reader.read(path)

    assert result.columns == ["id", "email", "email_2", "column_4"]
    assert [issue.type for issue in result.issues] == ["HEADER", "HEADER"]


def test_unclosed_quote_in_header(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,"name\n1,ali\n')

    result = junk_reader.read(path)

    assert result.columns == ["id", '"name']
    assert result.rows == [["1", "ali"]]
    assert [issue.type for issue in result.issues] == ["QUOTES"]


def test_one_bad_line_is_reported(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(b"id,name\n1,Jos\xe9\n2,Zo\xc3\xab\n")

    result = junk_reader.read(path)

    assert result.settings.encoding == "UTF-8"
    assert result.rows == [["1", "José"], ["2", "Zoë"]]
    assert [(i.type, i.line) for i in result.issues] == [("ENCODING", 2)]


def test_bad_line_far_into_a_file(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(b"id,name\n" + b"1,ali\n" * 20_000 + b"2,Jos\xe9\n")

    result = junk_reader.read(path)

    assert result.rows[-1] == ["2", "José"]
    assert ("ENCODING", 20_002) in [(i.type, i.line) for i in result.issues]


def test_old_encoding_is_guessed_and_reported_once(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes("id,name\n1,José\n2,Zoë\n3,“hi”\n".encode("cp1252"))

    result = junk_reader.read(path)

    assert result.settings.encoding == "windows-1252"
    assert result.rows == [["1", "José"], ["2", "Zoë"], ["3", "“hi”"]]
    assert [issue.type for issue in result.issues] == ["ENCODING"]


@pytest.mark.parametrize("encoding", ["utf-8-sig", "utf-16", "utf-16-le", "utf-16-be"])
def test_other_unicode_encodings(tmp_path, encoding):
    path = tmp_path / "users.csv"
    path.write_bytes("id,name\r\n1,José\r\n2,名前\r\n".encode(encoding))

    result = junk_reader.read(path)

    assert result.columns == ["id", "name"]
    assert result.rows == [["1", "José"], ["2", "名前"]]
    assert result.issues == []


def test_chosen_encoding(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes("id,name\n1,名前\n".encode("shift_jis"))

    result = junk_reader.read(path, encoding="shift_jis")

    assert result.rows == [["1", "名前"]]
    assert result.issues == []

    with pytest.raises(ValueError):
        junk_reader.read(path, encoding="nonsense")


def test_bad_encoding_with_quotes(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(b'id,note\n1,"two\nJos\xe9"\n2,"oops\n3,Jos\xe9\n4,Zo\xc3\xab\xc3\xab\n')

    result = junk_reader.read(path)

    assert result.rows == [
        ["1", "two\nJosé"],
        ["2", '"oops'],
        ["3", "José"],
        ["4", "Zoëë"],
    ]
    assert [(i.type, i.line) for i in result.issues] == [
        ("ENCODING", 3),
        ("QUOTES", 4),
        ("ENCODING", 5),
    ]


@pytest.mark.parametrize("delimiter", [",", ";", "\t", "|", "||"])
def test_delimiter_is_detected(tmp_path, delimiter):
    path = tmp_path / "users.csv"
    path.write_text(f"id{delimiter}name\n1{delimiter}ali\n")

    reader = junk_reader.RowReader(path)

    assert reader.settings.delimiter == delimiter
    assert list(reader) == [[["1", "ali"]]]


def test_skip_rows(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("Sales, report, 2026, final\n\nid;name\n1;ali\n")

    result = junk_reader.read(path, skip_rows=2)

    assert result.settings.delimiter == ";"
    assert result.columns == ["id", "name"]
    assert result.rows == [["1", "ali"]]


def test_skip_more_rows_than_the_file_has(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\n")

    result = junk_reader.read(path, skip_rows=50)

    assert result.columns == []
    assert result.rows == []


def test_max_rows(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n2\n3\n")

    assert junk_reader.read(path, max_rows=2).rows == [["1"], ["2"]]
    assert junk_reader.read(path, max_rows=0).rows == []
    assert len(junk_reader.read(path, max_rows=99).rows) == 3

    reader = junk_reader.RowReader(path, batch_size=2, max_rows=3)
    assert [len(batch) for batch in reader] == [2, 1]


def test_extra_values(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\n\n2,sara,x,y\n")

    result = junk_reader.read(path)

    assert result.rows == [["1", "ali"], ["2", "sara"]]
    assert result.extra == [Extra(row=1, line=4, values=["x", "y"])]


def test_extra_values_in_batches(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n2,x\n3\n4,y\n")

    reader = junk_reader.RowReader(path, batch_size=2)

    next(reader)
    assert reader.take_extra() == [Extra(row=1, line=3, values=["x"])]
    next(reader)
    assert reader.take_extra() == [Extra(row=3, line=5, values=["y"])]
    assert reader.take_extra() == []


def test_missing_header_is_detected(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("1,ali\n2,sara\n")

    result = junk_reader.read(path)

    assert result.settings.has_header is False
    assert result.columns == ["column_1", "column_2"]
    assert result.rows == [["1", "ali"], ["2", "sara"]]


def test_chosen_header_wins(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("1,ali\n2,sara\n")

    result = junk_reader.read(path, has_header=True)

    assert result.settings.has_header is True
    assert result.columns == ["1", "ali"]
    assert result.rows == [["2", "sara"]]


@pytest.mark.parametrize("blank", ["", "  ", ",", ",\n\n"])
def test_blank_lines_above_the_header(tmp_path, blank):
    path = tmp_path / "users.csv"
    path.write_text(f"{blank}\nid,name\n1,ali\n")

    result = junk_reader.read(path)

    assert result.columns == ["id", "name"]
    assert result.rows == [["1", "ali"]]
    assert {issue.type for issue in result.issues} == {"BLANK"}


def test_blank_line_above_data_without_a_header(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("\n1,ali\n2,sara\n")

    result = junk_reader.read(path)

    assert result.settings.has_header is False
    assert result.rows == [["1", "ali"], ["2", "sara"]]


def test_header_issues_have_the_right_line(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("Report\n\nid,id\n1,2\n")

    result = junk_reader.read(path, skip_rows=1)

    assert result.columns == ["id", "id_2"]
    assert [(i.type, i.line) for i in result.issues] == [
        ("BLANK", 2),
        ("HEADER", 3),
    ]


def test_decimal_commas(tmp_path):
    path = tmp_path / "prices.csv"
    path.write_text("ali;2,50\nsara;3,75\n")

    result = junk_reader.read(path)

    assert result.settings.delimiter == ";"
    assert result.rows == [["ali", "2,50"], ["sara", "3,75"]]


def test_header_is_compared_with_the_rows_below(tmp_path):
    path = tmp_path / "countries.csv"

    path.write_text("country,city\nAF,Kabul\nIR,Tehran\nUS,Boston\n")
    assert junk_reader.read(path).columns == ["country", "city"]

    path.write_text("AF,Kabul\nIR,Tehran\nUS,Boston\nDE,Berlin\n")
    result = junk_reader.read(path)
    assert result.columns == ["column_1", "column_2"]
    assert len(result.rows) == 4

@pytest.mark.parametrize("name", ["users.tsv", "users.txt", "users.TSV"])
def test_other_text_files(tmp_path, name):
    path = tmp_path / name
    path.write_text("id\tname\n1\tali, omar\n2\tsara\n")

    result = junk_reader.read(path)

    assert result.settings.delimiter == "\t"
    assert result.columns == ["id", "name"]
    assert result.rows == [["1", "ali, omar"], ["2", "sara"]]


def test_bad_quote_does_not_swallow_rows(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,name\n1,"ali\n2,sara\n3,"omar"\n4,zoe\n')

    result = junk_reader.read(path)

    assert result.rows == [["1", '"ali'], ["2", "sara"], ["3", "omar"], ["4", "zoe"]]
    assert [(i.type, i.line) for i in result.issues] == [("QUOTES", 2)]


def test_good_value_over_two_lines_next_to_text_after_quotes(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,note,name\n1,"two\nlines" ,"ali" x\n')

    result = junk_reader.read(path)

    assert result.rows == [["1", "two\nlines", "ali x"]]
    assert [(i.type, i.line) for i in result.issues] == [("QUOTES", 2)]


@pytest.mark.parametrize("encoding", ["utf-8", "utf-16"])
def test_old_mac_line_endings(tmp_path, encoding):
    path = tmp_path / "users.csv"
    path.write_bytes("id,name\r1,José\r\r2,sara\r".encode(encoding))

    result = junk_reader.read(path)

    assert result.columns == ["id", "name"]
    assert result.rows == [["1", "José"], ["2", "sara"]]
    assert [(i.type, i.line) for i in result.issues] == [("BLANK", 3)]


def test_repeated_header_is_skipped(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\nid,name\n2,sara\n")

    result = junk_reader.read(path)

    assert result.rows == [["1", "ali"], ["2", "sara"]]
    assert [(i.type, i.line) for i in result.issues] == [("HEADER", 3)]


@pytest.mark.parametrize(
    "above",
    [
        "Sales report\n",
        "Sales report\nMay 2026\n\n",
        "Sales, May, 2026\n\n",
        "Sales report;;\n;;\n",
        "# made by ali\n# May\n",
        "sep=;\n",
        "sep=;\nSales report\n",
    ],
)
def test_lines_above_the_table_are_skipped(tmp_path, above):
    path = tmp_path / "sales.csv"
    path.write_text(above + "id;name;city\n1;ali;Kabul\n2;sara;Herat\n")

    result = junk_reader.read(path)

    assert result.settings.delimiter == ";"
    assert result.columns == ["id", "name", "city"]
    assert result.rows == [["1", "ali", "Kabul"], ["2", "sara", "Herat"]]

    # Every skipped line is reported, with its line number.
    lines = above.splitlines()
    assert [i.line for i in result.issues] == list(range(1, len(lines) + 1))
    assert [i.before for i in result.issues] == lines
    assert {i.type for i in result.issues} <= {"SKIPPED", "BLANK"}


def test_skip_rows_zero_keeps_every_line(tmp_path):
    path = tmp_path / "sales.csv"
    path.write_text("Sales report\nid,name\n1,ali\n")

    result = junk_reader.read(path, skip_rows=0)

    assert result.columns == ["Sales report"]
    assert len(result.rows) == 2


def test_errors_say_what_is_wrong(tmp_path):
    with pytest.raises(FileNotFoundError, match="missing.csv"):
        junk_reader.read(tmp_path / "missing.csv")

    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\n")
    with pytest.raises(ValueError, match="delimiter cannot be empty"):
        junk_reader.read(path, delimiter="")


def test_spaces_in_null_values_are_ignored(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,NULL\n2, NULL \n3,null\n")

    result = junk_reader.read(path, null_values=["NULL "])

    assert result.rows == [["1", None], ["2", None], ["3", "null"]]


def test_backslash_quotes_and_spaces_before_quotes(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text(
        "id,note,path\n"
        '1,"a \\"b\\", c","C:\\files\\"\n'
        '2, "x, y",z\n'
        '3,"say \\"hi\\"\nbye",z\n'
    )

    result = junk_reader.read(path)

    assert result.rows == [
        ["1", 'a "b", c', "C:\\files\\"],
        ["2", "x, y", "z"],
        ["3", 'say "hi"\nbye', "z"],
    ]
    assert result.issues == []


@pytest.mark.parametrize(
    "read", [junk_reader.read, lambda path: list(junk_reader.RowReader(path))]
)
def test_other_threads_can_run(tmp_path, read):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n" + "".join(f"{i},user {i}\n" for i in range(200_000)))

    ticks = 0
    done = threading.Event()

    def count():
        nonlocal ticks
        while not done.is_set():
            ticks += 1
            time.sleep(0.001)

    thread = threading.Thread(target=count)
    thread.start()
    read(path)
    done.set()
    thread.join()

    assert ticks > 10


def test_chosen_quote(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,'ali, omar'\n2,sara\n")

    # One quoted value is not enough to detect a single quote.
    assert junk_reader.read(path).settings.quote == '"'

    result = junk_reader.read(path, quote="'")
    assert result.settings.quote == "'"
    assert result.rows == [["1", "ali, omar"], ["2", "sara"]]

    reader = junk_reader.RowReader(path, quote="'")
    assert list(reader) == [result.rows]


def test_quote_must_be_one_character(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n")

    for quote in ["", "''"]:
        with pytest.raises(ValueError):
            junk_reader.read(path, quote=quote)


def test_hidden_characters_are_removed(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text(
        "id,na\u200bme\n1,ali\u200b\n2,ali\u00a0omar\n3,می\u200cرود\n4,a\0b\n5, sara \n",
        encoding="utf-8",
    )

    result = junk_reader.read(path)

    assert result.columns == ["id", "name"]
    assert result.rows == [
        ["1", "ali"],
        ["2", "ali omar"],
        ["3", "می\u200cرود"],
        ["4", "ab"],
        ["5", "sara"],
    ]
    assert [(i.type, i.line) for i in result.issues] == [
        ("HIDDEN", 1),
        ("HIDDEN", 2),
        ("HIDDEN", 3),
        ("HIDDEN", 5),
    ]


def test_identical_rows_are_all_returned(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\n1,ali\n2,sara\n1,ali\n")

    result = junk_reader.read(path)

    assert result.rows == [["1", "ali"], ["1", "ali"], ["2", "sara"], ["1", "ali"]]
    assert result.issues == []


@pytest.mark.parametrize(
    ("encoding", "name"),
    [
        ("windows-1251", "Андрей Сергеевич Иванов"),
        ("windows-1252", "José Müller Peña"),
        ("shift_jis", "山田太郎さんの名前"),
        ("windows-1256", "محمد عبدالله الأحمد"),
    ],
)
def test_old_encodings_are_detected(tmp_path, encoding, name):
    path = tmp_path / "users.csv"
    path.write_bytes(f"id,name\n1,{name}\n2,{name}\n".encode(encoding))

    result = junk_reader.read(path)

    assert result.rows == [["1", name], ["2", name]]
    assert [issue.type for issue in result.issues] == ["ENCODING"]


def test_russian_lines_in_a_utf8_file(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(
        ("id,name\n" + "1,Žofie Dvořáková Růžičková\n" * 5).encode()
        + "2,Андрей\n3,Наталья\n".encode("windows-1251")
    )

    result = junk_reader.read(path)

    assert [row[1] for row in result.rows][5:] == ["Андрей", "Наталья"]
    assert {issue.fix for issue in result.issues} == {"read as windows-1251"}


def test_comments_do_not_hide_the_table(tmp_path):
    path = tmp_path / "users.tsv"
    path.write_text("id\tname\n# a, b\n# c, d\n# e, f\n1\tali\n2\tsara\n")

    result = junk_reader.read(path)

    assert result.settings.delimiter == "\t"
    assert result.columns == ["id", "name"]


def test_comment_lines_are_skipped(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,note\n1,a\n# old, rows\n  # b\n2,"two\n# lines"\n"#3",c\n')

    result = junk_reader.read(path, comment="#")

    assert result.columns == ["id", "note"]
    assert result.rows == [["1", "a"], ["2", "two\n# lines"], ["#3", "c"]]
    assert [(i.type, i.line, i.before) for i in result.issues] == [
        ("SKIPPED", 3, "# old, rows"),
        ("SKIPPED", 4, "  # b"),
    ]


def test_comments_are_rows_by_default(tmp_path):
    path = tmp_path / "orders.csv"
    path.write_text("order,name\n#1001,ali\n#1002,sara\n")

    result = junk_reader.read(path)

    assert result.rows == [["#1001", "ali"], ["#1002", "sara"]]
    assert result.issues == []


@pytest.mark.parametrize("skip_rows", [None, 0])
@pytest.mark.parametrize("comment", ["//", "--"])
def test_other_comments_above_the_header(tmp_path, comment, skip_rows):
    path = tmp_path / "users.csv"
    path.write_text(f"{comment} by ali, May\nid,name\n{comment} x\n1,ali\n2,sara\n")

    result = junk_reader.read(path, comment=comment, skip_rows=skip_rows, max_rows=1)

    assert result.columns == ["id", "name"]
    assert result.rows == [["1", "ali"]]
    assert [(i.type, i.line) for i in result.issues] == [
        ("SKIPPED", 1),
        ("SKIPPED", 3),
    ]


def test_comment_cannot_be_empty(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n")

    with pytest.raises(ValueError, match="comment cannot be empty"):
        junk_reader.read(path, comment="")


@pytest.mark.parametrize(
    ("data", "kind"),
    [
        (b"PK\x03\x04\x14\x00\x06\x00", "an Excel or zip file"),
        (b"\x89PNG\r\n\x1a\n\x00\x00", "an image"),
        (bytes(range(256)) * 10, "a binary file"),
        (b"<html><body></body></html>\n", "a web page"),
        (b'[{"id": 1, "name": "ali"}]\n', "a JSON file"),
        ('{"id": 1}\n{"id": 2}\n'.encode("utf-16"), "a JSON file"),
    ],
)
@pytest.mark.parametrize("read", [junk_reader.read, junk_reader.RowReader])
def test_other_files_are_rejected(tmp_path, read, data, kind):
    path = tmp_path / "users.csv"
    path.write_bytes(data)

    with pytest.raises(ValueError, match=f"this is {kind}, not a CSV file: .*users.csv"):
        read(path)


def test_json_inside_a_table_is_fine(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('{"id": 1};ali\n{"id": 2};sara\n')

    result = junk_reader.read(path, delimiter=";", has_header=False)

    assert result.rows == [['{"id": 1}', "ali"], ['{"id": 2}', "sara"]]


@pytest.mark.parametrize("header", ['"id,name,note"', "id,name,note"])
def test_whole_lines_in_quotes(tmp_path, header):
    path = tmp_path / "users.csv"
    path.write_text(
        f'{header}\n"1,ali,x"\n\n"2,""Smith, John"",y"\n"3,""two\nlines"",z"\n"4,omar"\n"5,sara,x"\n'
    )

    result = junk_reader.read(path)

    assert result.columns == ["id", "name", "note"]
    assert result.rows == [
        ["1", "ali", "x"],
        ["2", "Smith, John", "y"],
        ["3", "two\nlines", "z"],
        ["4", "omar", None],
        ["5", "sara", "x"],
    ]
    assert [(i.type, i.line) for i in result.issues] == [
        ("QUOTES", 1),
        ("BLANK", 3),
        ("SHORT", 7),
    ]


def test_quoted_text_in_one_column_is_not_split(tmp_path):
    path = tmp_path / "cities.csv"
    path.write_text('"city"\n"Kabul,AF"\n"Paris,FR"\n')

    result = junk_reader.read(path)

    assert result.rows == [["Kabul,AF"], ["Paris,FR"]]
    assert result.issues == []


@pytest.mark.parametrize("skip_rows", [None, 1])
def test_line_breaks_in_values_do_not_hide_the_table(tmp_path, skip_rows):
    path = tmp_path / "users.csv"
    path.write_text(
        "My users\nid\taddress\tname\n"
        '1\t"Street 5\n\nKabul"\tSmith, John\n'
        '2\t"Street 6\nHerat"\tDoe, Jane\n'
    )

    result = junk_reader.read(path, skip_rows=skip_rows)

    assert result.settings.delimiter == "\t"
    assert result.columns == ["id", "address", "name"]
    assert result.rows == [
        ["1", "Street 5\n\nKabul", "Smith, John"],
        ["2", "Street 6\nHerat", "Doe, Jane"],
    ]


def read_jsonl(tmp_path, text, **options):
    path = tmp_path / "users.jsonl"
    path.write_bytes(text if isinstance(text, bytes) else text.encode())
    return junk_reader.read(path, **options)


def test_jsonl_columns_grow(tmp_path):
    result = read_jsonl(
        tmp_path,
        '{"id": 1, "name": "ali"}\n{"city": "Kabul", "id": 2}\n{"id": null, "name": "\\u00e9"}\n',
    )

    assert result.columns == ["id", "name", "city"]
    assert result.rows == [
        ["1", "ali", None],
        ["2", None, "Kabul"],
        [None, "é", None],
    ]
    assert result.issues == []
    assert result.settings == Settings(encoding="UTF-8")


def test_jsonl_batches_can_add_columns(tmp_path):
    path = tmp_path / "users.ndjson"
    path.write_text('{"a": 1}\n{"b": 2}\n{"c": 3}\n')

    reader = junk_reader.RowReader(path, batch_size=2)

    assert next(reader) == [["1", None], [None, "2"]]
    assert reader.columns == ["a", "b"]
    assert next(reader) == [[None, None, "3"]]
    assert reader.columns == ["a", "b", "c"]


def test_broken_jsonl_lines_do_not_stop(tmp_path):
    result = read_jsonl(
        tmp_path,
        '{"id": 1}\nhello\n\n{"id": 2, "name": "om\n{\'id\': 3}\n# old\n{"id": 4}\n',
    )

    assert result.rows == [["1", None], ["2", "om"], ["3", None], ["4", None]]
    assert [(i.type, i.line) for i in result.issues] == [
        ("SKIPPED", 2),
        ("BLANK", 3),
        ("BROKEN", 4),
        ("BROKEN", 5),
        ("SKIPPED", 6),
    ]
    assert result.issues[2].before == '{"id": 2, "name": "om'


@pytest.mark.parametrize("indent", [None, 2])
@pytest.mark.parametrize("newline", ["\n", "\r\n"])
def test_json_lists_and_long_objects(tmp_path, indent, newline):
    people = [{"id": 1, "tags": [{"a": 1}, {"a": "}"}]}, {"id": 2, "tags": []}]
    text = json.dumps(people, indent=indent).replace("\n", newline)
    result = read_jsonl(tmp_path, text)

    assert [row[0] for row in result.rows] == ["1", "2"]
    assert [json.loads(row[1]) for row in result.rows] == [p["tags"] for p in people]
    assert result.issues == []


def test_objects_that_start_on_the_last_line_of_another(tmp_path):
    result = read_jsonl(tmp_path, '[{\n  "id": 1\n}, {\n  "id": 2\n}, {\n  "id": 3,\n}]\n')

    assert result.rows == [["1"], ["2"], ["3"]]
    assert [(i.type, i.line) for i in result.issues] == [("BROKEN", 5)]


def test_a_cut_list_does_not_hide_the_next_rows(tmp_path):
    result = read_jsonl(tmp_path, '{"id": 1, "tags": ["a",\n{"id": 2}\n{"id": 3}\n')

    assert [row[0] for row in result.rows] == ["1", "2", "3"]
    assert [i.line for i in result.issues] == [1]


def test_repeated_and_empty_keys(tmp_path):
    result = read_jsonl(tmp_path, '{"id": 1, "id": 2, "": "x"}\n')

    assert result.columns == ["id", "column_2"]
    assert result.rows == [["2", "x"]]
    assert result.extra == [Extra(row=0, line=1, values=["id: 1"])]
    assert [i.type for i in result.issues] == ["HEADER", "LONG"]


def test_jsonl_options(tmp_path):
    text = '{"x": 0}\n{"id": "N/A"}\n-- note\n{"id": 1}\n{"id": 2}\n'
    options = {"skip_rows": 1, "null_values": ["N/A"], "comment": "--", "max_rows": 2}
    result = read_jsonl(tmp_path, text, **options)

    assert result.columns == ["id"]
    assert result.rows == [[None], ["1"]]
    assert [i.type for i in result.issues] == ["SKIPPED"]


@pytest.mark.parametrize("encoding", ["utf-8-sig", "utf-16", "windows-1251"])
def test_jsonl_encodings(tmp_path, encoding):
    name = "Андрей Сергеевич Иванов"
    text = f'{{"id": 1, "name": "{name}"}}\n{{"id": 2, "name": "{name}"}}\n'
    result = read_jsonl(tmp_path, text.encode(encoding))

    assert result.rows == [["1", name], ["2", name]]


def test_other_files_are_not_jsonl(tmp_path):
    with pytest.raises(ValueError, match="without JSON objects, not a JSON Lines file"):
        read_jsonl(tmp_path, "id,name\n1,ali\n")
    with pytest.raises(ValueError, match="this is a web page"):
        read_jsonl(tmp_path, "<html></html>")
    for text in ["", "\n\n", "[]", "[\n]\n"]:
        assert read_jsonl(tmp_path, text).rows == []


def test_columns_found_later_on_the_same_line(tmp_path):
    result = read_jsonl(tmp_path, '[{"a": 1, "a": 2}, {"a": 3, "b": 4}]')

    assert result.rows == [["2", None], ["3", "4"]]
    assert result.extra == [Extra(row=0, line=1, values=["a: 1"])]
    assert [i.type for i in result.issues] == ["LONG"]


def test_results_are_dataclasses(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id;name\n1\n2;sara;x\n3;omar\n")
    result = junk_reader.read(path)

    assert isinstance(result, junk_reader.ReadResult)
    assert result.settings == Settings("UTF-8", delimiter=";", quote='"', has_header=True)
    assert result.issues[0] == Issue(type="SHORT", line=2, fix="filled 1 missing", before="1", table="users")
    assert dataclasses.asdict(result)["tables"][0]["extra"] == [{"row": 1, "line": 3, "values": ["x"]}]

    reader = junk_reader.RowReader(path)
    list(reader)
    assert reader.settings == result.settings
    assert reader.take_issues() == result.issues
    assert reader.take_extra() == result.extra


def read_json(tmp_path, text, **options):
    path = tmp_path / "users.json"
    path.write_bytes(text if isinstance(text, bytes) else text.encode())
    return junk_reader.read(path, **options)


@pytest.mark.parametrize("indent", [None, 2])
def test_json_list_inside_an_object(tmp_path, indent):
    data = {
        "total": 2,
        "links": [{"a": 1}],
        "data": {"users": [{"id": 1, "tags": [{"b": 1}]}, {"id": 2, "name": "sara"}]},
        "next": {"page": 2},
    }
    result = read_json(tmp_path, json.dumps(data, indent=indent))

    assert result.tables[1].columns == ["id", "tags", "name"]
    assert [row[0] for row in result.tables[1].rows] == ["1", "2"]
    assert [(t.name, len(t.rows)) for t in result.tables] == [("links", 1), ("data.users", 2)]
    assert result.settings == Settings("UTF-8", list_name="links")
    assert [(i.type, i.fix) for i in result.issues] == [
        ("SKIPPED", "skipped the values before the list"),
        ("SKIPPED", "skipped the values after the list"),
    ]


def test_json_with_several_lists(tmp_path):
    text = """{
  "users": [{"id": 1, "orders": [{"id": 7}]}, {"id": 2}],
  "empty": [], "note": null,
  "shop": {"caf\\u00e9s": [{"no": 5}], "open": true, "users": [{"id": 3}]},
  "users": [
    {"id": 4, "city": "Kabul"}
  ]
}"""
    result = read_json(tmp_path, text)

    assert tables(result) == {
        "users": (
            ["id", "orders", "city"],
            [["1", '[{"id": 7}]', None], ["2", None, None], ["4", None, "Kabul"]],
        ),
        "shop.cafés": (["no"], [["5"]]),
        "shop.users": (["id"], [["3"]]),
    }
    assert [(i.type, i.line, i.fix) for i in result.issues] == [
        ("SKIPPED", 4, "skipped the values between the lists")
    ]

    assert [t.name for t in read_json(tmp_path, text, table="cafés").tables] == ["shop.cafés"]
    assert [t.name for t in read_json(tmp_path, text, table="users").tables] == ["users", "shop.users"]
    only = read_json(tmp_path, text, table="shop.users")
    assert (only.rows, only.settings.list_name) == ([["3"]], "shop.users")
    with pytest.raises(ValueError, match="no table named x, only: users, shop.cafés, shop.users"):
        read_json(tmp_path, text, table="x")

    reader = junk_reader.RowReader(tmp_path / "users.json", batch_size=10)
    assert [(reader.table, len(batch)) for batch in reader] == [
        ("users", 2),
        ("shop.cafés", 1),
        ("shop.users", 1),
        ("users", 1),
    ]


@pytest.mark.parametrize("indent", [None, 2])
def test_a_later_json_list_is_found_in_a_large_file(tmp_path, indent):
    # Only the start of a file is used to see how it is built.
    users = [{"id": i, "name": "ali " * 10} for i in range(30_000)]
    data = {"users": users, "pages": list(range(200_000)), "orders": [{"no": 1}, {"no": 2}]}
    result = read_json(tmp_path, json.dumps(data, indent=indent))

    assert [(t.name, len(t.rows)) for t in result.tables] == [("users", 30_000), ("orders", 2)]
    assert [i.type for i in result.issues] == ["SKIPPED"]


@pytest.mark.parametrize("end", ['{"id": 2, "tags": [1', '{"id": 2, "name": "x', '{"id": 2, "a": {"b": 1', '{"id": 2'])
def test_a_cut_last_row_does_not_take_the_next_list(tmp_path, end):
    orders = ", ".join(f'{{"no": {i}, "x": "y"}}' for i in range(3000))
    result = read_json(
        tmp_path, f'{{"a": {{"users": [{{"id": 1}}, {end}], "n": 5}}, "orders": [{orders}]}}'
    )

    assert [(t.name, len(t.rows)) for t in result.tables] == [("a.users", 2), ("orders", 3000)]
    assert "BROKEN" in {i.type for i in result.issues}


@pytest.mark.parametrize(
    "text",
    [
        '[{"id": 1}, {"id": 2}]',
        '{"id": 1}\n{"id": 2}\n',
        '{"users": [{"id": 1}, {"id": 2}]}',
        '{"users": [\n  {"id": 1},\n  {"id": 2}\n]\n}\n',
    ],
)
def test_json_shapes(tmp_path, text):
    result = read_json(tmp_path, text)

    assert result.rows == [["1"], ["2"]]
    assert result.issues == []


def test_one_json_object_is_one_row(tmp_path):
    data = {"id": 1, "tags": ["a"], "more": {f"k{i}": i for i in range(2000)}}
    result = read_json(tmp_path, json.dumps(data, indent=2))

    assert result.columns == ["id", "tags", "more"]
    assert len(result.rows) == 1
    assert json.loads(result.rows[0][2]) == data["more"]
    assert result.issues == []


@pytest.mark.parametrize("encoding", ["utf-8", "utf-16", "gb18030"])
def test_long_json_lines_are_read_in_pieces(tmp_path, encoding):
    rows = [{"id": i, "name": "名前, {x}", "tags": [{"id": i}] * 3} for i in range(5000)]
    rows[2500]["name"] = "long, " * 50_000
    text = json.dumps({"users": rows}, ensure_ascii=False)
    options = {"encoding": "gb18030"} if encoding == "gb18030" else {}
    result = read_json(tmp_path, text.encode(encoding), **options)

    assert [row[0] for row in result.rows] == [str(i) for i in range(5000)]
    assert [row[1] for row in result.rows] == [r["name"].strip() for r in rows]
    assert result.issues == []


@pytest.mark.parametrize(
    "broken",
    ['{"id": 2, "name": "om}', '{"id": 2, "name": "om",}', "{'id': 2}", '{"id": 2 "x": [1}'],
)
def test_a_broken_object_does_not_hurt_the_others(tmp_path, broken):
    good = ", ".join(f'{{"id": {i}, "name": "ali"}}' for i in range(3, 9000))
    result = read_json(tmp_path, f'[{{"id": 1}}, {broken}, {good}]')

    ids = [row[0] for row in result.rows]
    assert ids == [str(i) for i in range(1, 9000)]
    assert [(i.type, i.before) for i in result.issues][0][0] == "BROKEN"
    assert len(result.issues) == 1
    assert len(result.issues[0].before) < 100


def test_json_without_objects(tmp_path):
    with pytest.raises(ValueError, match="without JSON objects, not a JSON file"):
        read_json(tmp_path, '[["id", "name"], [1, "ali"]]')
    assert read_json(tmp_path, "[]").rows == []


@pytest.mark.parametrize("start, end", [("[", "]"), ('{"users": [', "]}"), ('{"a": {"b": [', "]}}")])
@pytest.mark.parametrize(
    "broken",
    ['{"id": 2, "tags": [1', '{"id": 2, "tags": {"a": 1', "{'id': 2, 'tags': ']]'}", '{"id": 2, "a":} []'],
)
def test_a_missing_bracket_does_not_take_the_next_rows(tmp_path, start, end, broken):
    good = ", ".join(f'{{"id": {i}, "tags": [{{"id": 7}}]}}' for i in range(3, 6000))
    result = read_json(tmp_path, f'{start}{{"id": 1}}, {broken}, {good}{end}')

    assert [row[0] for row in result.rows] == [str(i) for i in range(1, 6000)]
    assert {i.type for i in result.issues} <= {"BROKEN", "SKIPPED"}
    assert "BROKEN" in {i.type for i in result.issues}


def test_a_cut_json_file_keeps_its_last_row(tmp_path):
    result = read_json(tmp_path, '[{"id": 1}, {"id": 2, "items": [{"id": 5}, {"id": 6}, {"id": 7')

    assert [row[0] for row in result.rows] == ["1", "2"]
    assert [i.type for i in result.issues] == ["BROKEN"]


def test_an_open_quote_does_not_hide_rows(tmp_path):
    result = read_json(
        tmp_path,
        '[{"id": 1, "a": {"b": "x}}, {"id": 2, "a": {"b": "y"}}, {"id": 3, "a": "} z"}]',
    )

    assert [row[0] for row in result.rows] == ["1", "2", "3"]
    assert [i.type for i in result.issues] == ["BROKEN"]


def read_xml(tmp_path, text, **options):
    path = tmp_path / "users.xml"
    path.write_bytes(text if isinstance(text, bytes) else text.encode())
    return junk_reader.read(path, **options)


def test_xml_rows(tmp_path):
    result = read_xml(
        tmp_path,
        """<?xml version="1.0" encoding="UTF-8"?>
<!-- all users -->
<users>
  <user id="1"><name>A &amp; B</name><price unit="USD">5</price></user>
  <user id="2"><city>Kabul</city><tag>a</tag><tag>b</tag></user>
  <user id="3"><name><![CDATA[<x>]]></name><at><no>5</no></at></user>
</users>
""",
    )

    assert result.columns == ["id", "name", "price", "price.unit", "city", "tag", "at"]
    assert result.rows == [
        ["1", "A & B", "5", "USD", None, None, None],
        ["2", None, None, None, "Kabul", '["a", "b"]', None],
        ["3", "<x>", None, None, None, None, '{"no": "5"}'],
    ]
    assert result.settings == Settings("UTF-8", list_name="users.user")
    assert result.issues == []


def test_xml_with_several_lists(tmp_path):
    text = """<shop>
  <page>1</page>
  <users><user id="1"/><user id="2"><tag>a</tag><tag>b</tag></user></users>
  <info><date>today</date></info>
  <order><no>7</no></order>
  <order><no>8</no></order>
  <old><items><item><no>9</no></item></items></old>
  <users><user id="3"/></users>
</shop>"""
    result = read_xml(tmp_path, text)

    assert tables(result) == {
        "shop.users.user": (["id", "tag"], [["1", None], ["2", '["a", "b"]'], ["3", None]]),
        "shop.order": (["no"], [["7"], ["8"]]),
        "shop.old.items.item": (["no"], [["9"]]),
    }
    assert [(i.type, i.line) for i in result.issues] == [("SKIPPED", 2), ("SKIPPED", 4)]
    assert [t.name for t in read_xml(tmp_path, text, table="order").tables] == ["shop.order"]
    with pytest.raises(ValueError, match="no table named orders, only: shop.users.user"):
        read_xml(tmp_path, text, table="orders")


def test_a_later_xml_list_is_found_in_a_large_file(tmp_path):
    users = "".join(f"<user><id>{i}</id><note>{'ali ' * 10}</note></user>\n" for i in range(30_000))
    orders = "<orders><order><no>1</no></order><order><no>2</no></order></orders>"
    result = read_xml(tmp_path, f"<shop><users>{users}</users>{orders}</shop>")

    assert [(t.name, len(t.rows)) for t in result.tables] == [
        ("shop.users.user", 30_000),
        ("shop.orders.order", 2),
    ]
    assert result.issues == []


def test_messy_xml_does_not_stop(tmp_path):
    result = read_xml(
        tmp_path,
        """<users total="5">
<user><id>1</id><name>ali</user>
<user><id>2</id><name>a < b & c</name></user>
oops
<user id=3><Name>x</name></user>
</b>
<user><id>4</id>
<user><id>5</id></user>
<user><id>6</id><name>om""",
    )

    ids = [row[result.columns.index("id")] for row in result.rows]
    assert ids == ["1", "2", "3", "4", "5", "6"]
    assert [(i.type, i.line) for i in result.issues] == [
        ("SKIPPED", 1),
        ("BROKEN", 2),
        ("BROKEN", 3),
        ("SKIPPED", 4),
        ("BROKEN", 5),
        ("SKIPPED", 6),
        ("BROKEN", 7),
        ("BROKEN", 9),
    ]


@pytest.mark.parametrize("name", ["windows-1251", "utf-16", "utf-8", "shift_jis", None])
def test_xml_encodings(tmp_path, name):
    text = "名前" if name == "shift_jis" else "Андрей"
    first = f'<?xml version="1.0" encoding="{name}"?>' if name else ""
    row = f"<user><name>{text}</name></user>"
    data = f"{first}<users>{row}{row}</users>".encode(name or "windows-1251")
    result = read_xml(tmp_path, data)

    assert result.rows == [[text], [text]]


def test_xml_on_one_long_line(tmp_path):
    rows = "".join(f"<user><id>{i}</id><note>a, b &gt; c</note></user>" for i in range(20_000))
    path = tmp_path / "users.xml"
    path.write_text(f"<data><page>1</page><users>{rows}</users></data>")
    reader = junk_reader.RowReader(path)

    ids = [row[0] for batch in reader for row in batch]
    assert ids == [str(i) for i in range(20_000)]
    assert [i.type for i in reader.take_issues()] == ["SKIPPED"]


def test_files_that_are_not_xml(tmp_path):
    with pytest.raises(ValueError, match="without tags, not an? XML file"):
        read_xml(tmp_path, "id,name\n1,ali\n")
    with pytest.raises(ValueError, match="this is a web page"):
        read_xml(tmp_path, "<!DOCTYPE html><html></html>")
    assert read_xml(tmp_path, "").rows == []


@pytest.mark.parametrize("end", ["", "</usr>"])
def test_the_first_xml_row_can_be_broken(tmp_path, end):
    rows = "".join(f"<user><id>{i}</id></user>" for i in range(2, 50))
    result = read_xml(tmp_path, f"<users><user><id>1</id>{end}{rows}</users>")

    assert [row[0] for row in result.rows] == [str(i) for i in range(1, 50)]
    assert [i.type for i in result.issues] == ["BROKEN"]


def test_rows_inside_rows_stay_together(tmp_path):
    tree = "<cat><name>a</name><cat><name>b</name></cat></cat>"
    result = read_xml(tmp_path, f"<cats>{tree}{tree}</cats>")

    assert result.rows == [["a", '{"name": "b"}']] * 2
    assert result.issues == []


DATE, DATE_TIME, HOURS = 1, 2, 3  # the styles in styles.xml


def write_xlsx(path, sheets, hidden=()):
    """Writes a small Excel file. A cell is a text, a number, a bool or (number, style)."""

    def cell(name, value):
        if value is None:
            return ""
        if isinstance(value, bool):
            return f'<c r="{name}" t="b"><v>{int(value)}</v></c>'
        if isinstance(value, tuple):
            return f'<c r="{name}" s="{value[1]}"><v>{value[0]}</v></c>'
        if isinstance(value, str):
            return f'<c r="{name}" t="inlineStr"><is><t>{escape(value)}</t></is></c>'
        return f'<c r="{name}"><v>{value}</v></c>'

    def sheet(rows):
        lines = []
        for number, row in enumerate(rows, 1):
            cells = "".join(cell(f"{chr(65 + i)}{number}", v) for i, v in enumerate(row))
            lines.append(f'<row r="{number}">{cells}</row>' if cells else "")
        return f'<worksheet xmlns="{main}"><sheetData>{"".join(lines)}</sheetData></worksheet>'

    main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    package = "http://schemas.openxmlformats.org/package/2006/relationships"
    names, links = "", ""
    for number, name in enumerate(sheets, 1):
        state = ' state="hidden"' if name in hidden else ""
        names += f'<sheet name="{name}" sheetId="{number}"{state} r:id="r{number}"/>'
        links += f'<Relationship Id="r{number}" Type="{office}/worksheet" Target="worksheets/sheet{number}.xml"/>'
    links += f'<Relationship Id="s" Type="{office}/styles" Target="styles.xml"/>'
    styles = "".join(f'<xf numFmtId="{number}"/>' for number in [0, 14, 22, 46])

    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as file:
        file.writestr(
            "_rels/.rels",
            f'<Relationships xmlns="{package}"><Relationship Id="w" Type="{office}/officeDocument" Target="xl/workbook.xml"/></Relationships>',
        )
        file.writestr("[Content_Types].xml", "<Types/>")
        file.writestr(
            "xl/workbook.xml",
            f'<workbook xmlns="{main}" xmlns:r="{office}"><sheets>{names}</sheets></workbook>',
        )
        file.writestr(
            "xl/_rels/workbook.xml.rels",
            f'<Relationships xmlns="{package}">{links}</Relationships>',
        )
        file.writestr(
            "xl/styles.xml", f'<styleSheet xmlns="{main}"><cellXfs>{styles}</cellXfs></styleSheet>'
        )
        for number, rows in enumerate(sheets.values(), 1):
            file.writestr(f"xl/worksheets/sheet{number}.xml", sheet(rows))


def read_excel(tmp_path, rows, **options):
    path = tmp_path / "users.xlsx"
    write_xlsx(path, rows if isinstance(rows, dict) else {"Users": rows})
    return junk_reader.read(path, **options)


def test_excel_values_are_text(tmp_path):
    result = read_excel(
        tmp_path,
        [
            ["id", "name", "price", "ok", "born", "seen", "hours"],
            [1, " ali ", 2.5, True, (45943, DATE), (45943.5, DATE_TIME), (1.5, HOURS)],
            [2, None, 0.30000000000000004, False],
        ],
    )

    assert result.columns == ["id", "name", "price", "ok", "born", "seen", "hours"]
    assert result.rows == [
        ["1", "ali", "2.5", "true", "2025-10-13", "2025-10-13 12:00:00", "36:00:00"],
        ["2", None, "0.3", "false", None, None, None],
    ]
    assert result.settings == Settings("UTF-8", has_header=True, list_name="Users")
    assert result.issues == []


def test_messy_excel_sheet(tmp_path):
    result = read_excel(
        tmp_path,
        [
            ["Sales report"],
            [],
            [None, "id", "name", "name"],
            [None, 1, "ali", "Kabul"],
            [],
            [],
            [None, 2, "sara", "Herat", None, "note"],
            [None, "id", "name", "name"],
            [None, 3, "omar"],
        ],
    )

    assert result.columns == ["id", "name", "name_2"]
    assert result.rows == [["1", "ali", "Kabul"], ["2", "sara", "Herat"], ["3", "omar", None]]
    assert result.extra == [Extra(row=1, line=7, values=["note"])]
    assert [(i.type, i.line, i.fix) for i in result.issues] == [
        ("SKIPPED", 1, "skipped above the table"),
        ("BLANK", 2, "skipped"),
        ("HEADER", 3, "renamed column 3 to name_2"),
        ("BLANK", 5, "skipped 2 blank rows"),
        ("LONG", 7, "moved 1 to extra"),
        ("HEADER", 8, "skipped repeated header"),
    ]


def test_excel_sheets(tmp_path):
    path = tmp_path / "users.xlsx"
    sheets = {"Old": [["a"], ["x"]], "Empty": [], "Users": [["id"], [1]], "Notes": [["b"], ["y"]]}
    write_xlsx(path, sheets, hidden=["Old"])

    result = junk_reader.read(path)
    assert tables(result) == {
        "Old": (["a"], [["x"]]),
        "Users": (["id"], [["1"]]),
        "Notes": (["b"], [["y"]]),
    }
    assert result.settings.list_name == "Old"
    assert result.issues == []

    reader = junk_reader.RowReader(path)
    assert [(reader.table, batch) for batch in reader] == [
        ("Old", [["x"]]),
        ("Users", [["1"]]),
        ("Notes", [["y"]]),
    ]

    result = junk_reader.read(path, sheet="Old")
    assert (result.columns, result.rows, result.issues) == (["a"], [["x"]], [])

    with pytest.raises(ValueError, match="no sheet named X, only: Old, Empty, Users, Notes"):
        junk_reader.read(path, sheet="X")


def test_excel_options(tmp_path):
    rows = [["x", "y"], ["id", "name"], ["# old", "x"], [1, "N/A"], [2, "sara"], [3, "omar"]]
    options = {"skip_rows": 1, "comment": "#", "null_values": ["N/A"], "max_rows": 2}
    result = read_excel(tmp_path, rows, **options)

    assert result.columns == ["id", "name"]
    assert result.rows == [["1", None], ["2", "sara"]]

    result = read_excel(tmp_path, [[1, "ali"], [2, "sara"]])
    assert result.columns == ["column_1", "column_2"]
    assert len(result.rows) == 2


def test_large_excel_files_come_in_batches(tmp_path):
    path = tmp_path / "users.xlsx"
    write_xlsx(path, {"Users": [["id", "name"]] + [[i, f"ali {i}"] for i in range(5000)]})
    reader = junk_reader.RowReader(path, batch_size=2000)

    assert [len(batch) for batch in reader] == [2000, 2000, 1000]
    # Stopping early must not wait for the rest of the file.
    next(junk_reader.RowReader(path, batch_size=1))


def test_a_broken_excel_sheet_keeps_its_first_rows(tmp_path):
    path = tmp_path / "users.xlsx"
    write_xlsx(path, {"Users": [["id", "name"]] + [[i, "ali"] for i in range(1000)]})
    broken = tmp_path / "broken.xlsx"
    with zipfile.ZipFile(path) as old, zipfile.ZipFile(broken, "w") as new:
        for name in old.namelist():
            data = old.read(name)
            new.writestr(name, data[: len(data) // 2] if "sheet1" in name else data)
    result = junk_reader.read(broken)

    assert 400 < len(result.rows) < 600
    assert [i.type for i in result.issues] == ["UNREADABLE"]


def test_files_that_only_look_like_excel(tmp_path):
    path = tmp_path / "users.xls"
    path.write_text("id\tname\n1\tali\n")
    assert junk_reader.read(path).rows == [["1", "ali"]]

    path.write_text("<html><table></table></html>")
    with pytest.raises(ValueError, match="this is a web page, not an? Excel file"):
        junk_reader.read(path)

    path = tmp_path / "users.xlsx"
    path.write_bytes(b"PK\x03\x04 broken")
    with pytest.raises(ValueError, match="cannot read this Excel file"):
        junk_reader.read(path)


def read_sql(tmp_path, text, encoding="utf-8", **options):
    path = tmp_path / "dump.sql"
    path.write_bytes(text if isinstance(text, bytes) else text.encode(encoding))
    return junk_reader.read(path, **options)


def tables(result):
    return {table.name: (table.columns, table.rows) for table in result.tables}


def test_mysql_dump(tmp_path):
    result = read_sql(
        tmp_path,
        r"""-- MySQL dump 10.13  Distrib 8.0.36, for Linux (x86_64)
/*!40101 SET NAMES utf8mb4 */;
DROP TABLE IF EXISTS `users`;
CREATE TABLE `users` (
  `id` int NOT NULL AUTO_INCREMENT,
  `full name` varchar(255) DEFAULT NULL COMMENT 'first, last; it''s',
  `photo` blob,
  PRIMARY KEY (`id`),
  KEY `by_name` (`full name`)
) ENGINE=InnoDB AUTO_INCREMENT=4 DEFAULT CHARSET=utf8mb4;
LOCK TABLES `users` WRITE;
/*!40000 ALTER TABLE `users` DISABLE KEYS */;
INSERT INTO `users` VALUES (1,'it\'s (a),(b); \"x\"\nline',_binary '<photo>'),(2,NULL,NULL);
INSERT INTO `users` VALUES (3,'café',0xFF);
UNLOCK TABLES;
DELIMITER ;;
/*!50003 CREATE*/ /*!50003 TRIGGER t BEFORE INSERT ON `users` FOR EACH ROW BEGIN
  INSERT INTO `log` VALUES (NEW.id); END */;;
DELIMITER ;
CREATE TABLE `empty` (`a` int, `b` int);
CREATE TABLE `orders` (`id` int, `user_id` int);
INSERT INTO `orders` (`id`, `user_id`) VALUES (10,1) ON DUPLICATE KEY UPDATE id=1;
""".encode().replace(b"<photo>", b"\xff\\0\\'\xfe"),
    )

    assert tables(result) == {
        "users": (
            ["id", "full name", "photo"],
            [
                ["1", 'it\'s (a),(b); "x"\nline', "0xFF0027FE"],
                ["2", None, None],
                ["3", "café", "0xFF"],
            ],
        ),
        "orders": (["id", "user_id"], [["10", "1"]]),
        "empty": (["a", "b"], []),
    }
    assert result.settings == Settings("UTF-8", list_name="users")
    assert result.issues == []


def test_postgres_dump(tmp_path):
    result = read_sql(
        tmp_path,
        r"""--
-- PostgreSQL database dump
--
\restrict abc'def
SET client_encoding = 'UTF8';
SELECT pg_catalog.set_config('search_path', '', false);
CREATE FUNCTION public.f() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO public.log VALUES ('it''s');
END;
$$;
CREATE TABLE public.users (
    id integer NOT NULL,
    name character varying(20) DEFAULT 'a,b'::character varying,
    path text,
    CONSTRAINT positive CHECK ((id > 0))
);
CREATE TABLE public."Orders" (id integer, note text);
COPY public.users (id, name, path) FROM stdin;
1	it's\ta tab	C:\\new
2	\N	
\.

INSERT INTO public."Orders" VALUES (1, 'C:\new'), (2, E'a\nb'::text) RETURNING id;
""",
    )

    assert tables(result) == {
        "public.users": (
            ["id", "name", "path"],
            [["1", "it's\ta tab", "C:\\new"], ["2", None, None]],
        ),
        "public.Orders": (["id", "note"], [["1", "C:\\new"], ["2", "a\nb"]]),
    }
    assert result.issues == []


def test_sql_server_script(tmp_path):
    text = """USE [shop]
GO
SET ANSI_NULLS ON
GO
CREATE TABLE [dbo].[Users]([Id] [int] IDENTITY(1,1) NOT NULL, [Full Name] [nvarchar](50) NULL,
 CONSTRAINT [PK] PRIMARY KEY CLUSTERED ([Id] ASC)) ON [PRIMARY]
GO
SET IDENTITY_INSERT [dbo].[Users] ON
INSERT [dbo].[Users] ([Id], [Full Name]) VALUES (1, N'O''Neil سلام')
GO
INSERT [dbo].[Users] ([Id], [Full Name]) VALUES (CAST(2 AS Decimal(10, 0)), NULL)
GO
CREATE PROCEDURE p AS BEGIN
INSERT INTO [dbo].[Log] VALUES (1)
END
GO
"""
    result = read_sql(tmp_path, "\ufeff" + text.replace("\n", "\r\n"), "utf-16-le")

    assert tables(result) == {
        "dbo.Users": (["Id", "Full Name"], [["1", "O'Neil سلام"], ["2", None]])
    }
    assert result.settings.encoding == "UTF-16LE"
    assert result.issues == []


def test_sqlite_and_oracle_dumps(tmp_path):
    result = read_sql(
        tmp_path,
        r"""PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE users(id INTEGER PRIMARY KEY, "note" TEXT);
INSERT INTO users VALUES(1,replace('a\nb','\n',char(10)));
CREATE TRIGGER t AFTER INSERT ON users BEGIN
INSERT INTO log VALUES(new.id);
END;
INSERT INTO users VALUES(2,X'4A4B');
COMMIT;
""",
    )
    assert tables(result) == {"users": (["id", "note"], [["1", "a\nb"], ["2", "0x4A4B"]])}

    result = read_sql(
        tmp_path,
        """REM INSERTING into SHOP.USERS
SET DEFINE OFF;
Insert into SHOP.USERS (ID,BORN) values (1,to_date('2020-01-02','YYYY-MM-DD'));
INSERT ALL
  INTO SHOP.USERS (ID, BORN) VALUES (2, NULL)
  INTO SHOP.ITEMS (ID) VALUES (7)
SELECT * FROM dual;
""",
    )
    assert tables(result) == {
        "SHOP.USERS": (["ID", "BORN"], [["1", "2020-01-02"], ["2", None]]),
        "SHOP.ITEMS": (["ID"], [["7"]]),
    }
    assert result.issues == []


def test_messy_sql(tmp_path):
    result = read_sql(
        tmp_path,
        """mysqldump: [Warning] Using a password is insecure
INSERT INTO users (id, name, city) VALUES
(1, 'it's me', 'Kabul'),
(2, 'ali, 'Herat'),
(3, 'sara', 'Kabul',
(4, 'omar'),,
(5, 'zia', 'Kabul', 'x')
INSERT INTO users (id, email) VALUES (6, 'a@b.c'));
INSERT INTO users SET id = 7, name = 'x=1';
INSERT INTO users SELECT * FROM old;
INSERT INTO users (ID, NAME) VALUES (8, 'cut""",
    )

    assert result.columns == ["id", "name", "city", "email"]
    assert [row[0] for row in result.rows] == ["1", "2", "3", "4", "5", "6", "7", "8"]
    assert result.rows[0] == ["1", "it's me", "Kabul", None]
    assert result.rows[5] == ["6", None, None, "a@b.c"]
    assert result.rows[6] == ["7", "x=1", None, None]
    assert result.rows[7] == ["8", "cut", None, None]
    assert result.extra == [Extra(row=4, line=7, values=["x"])]
    assert {issue.table for issue in result.issues} == {"users", "dump"}
    assert [i.line for i in result.issues if i.type == "SKIPPED"] == [1, 10]


def test_nothing_in_a_dump_is_lost_silently(tmp_path):
    result = read_sql(
        tmp_path,
        """CREATE TABLE a (id int, name text);
COPY a (id; name) FROM stdin;
1\tali
\\.
INSRT INTO a VALUES (2, 'sara');
INSERT INTO a VALUES (3; 'omar'); (4, 'zia');
INSERT INTO a VALUES (5,N)ULL),(6,NULL);
COPY b (id) FROM stdin
5
""",
    )

    assert tables(result) == {
        "a": (["id", "name"], [["1", "ali"], ["3", "omar"], ["4", "zia"], ["5", "N"], ["6", None]]),
        "b": (["id"], [["5"]]),
    }
    assert [(i.type, i.line, i.fix) for i in result.issues] == [
        ("BROKEN", 2, "ignored the broken column names of a statement"),
        ("SKIPPED", 5, "skipped text that is not SQL"),
        ("BROKEN", 6, "read a semicolon as a comma"),
        ("BROKEN", 6, "removed a semicolon between the rows"),
        ("BROKEN", 7, "skipped text between the rows"),
        ("BROKEN", 7, "skipped text between the rows"),
        ("BROKEN", 10, "the end of the rows is missing"),
    ]


def test_sql_encodings(tmp_path):
    def names(text, written_as, **options):
        result = read_sql(tmp_path, text.encode(written_as), **options)
        return [row[0] for row in result.rows], result.settings.encoding

    insert = "INSERT INTO t (name) VALUES ('{}');\n"
    russian = "SET client_encoding = 'WIN1251';\n" + insert.format("Привет")
    assert names(russian, "cp1251") == (["Привет"], "windows-1251")
    chinese = "SET NAMES gbk;\n" + insert.format("联通")
    assert names(chinese, "gbk") == (["联通"], "GBK")
    # The dump says latin1, but it was saved as UTF-8.
    assert names("SET NAMES latin1;\n" + insert.format("café"), "utf-8") == (["café"], "UTF-8")
    assert names(insert.format("Привет"), "cp866", encoding="cp866") == (["Привет"], "IBM866")


def test_sql_options_and_errors(tmp_path):
    text = "INSERT INTO a VALUES (1),(2),(3);\nINSERT INTO s.b VALUES (4),(5),(6);\n"
    result = read_sql(tmp_path, text, max_rows=2)
    assert tables(result) == {
        "a": (["column_1"], [["1"], ["2"]]),
        "s.b": (["column_1"], [["4"], ["5"]]),
    }
    assert list(tables(read_sql(tmp_path, text, table="B"))) == ["s.b"]
    with pytest.raises(ValueError, match="no table named c, only: a, s.b"):
        read_sql(tmp_path, text, table="c")
    with pytest.raises(ValueError, match="without SQL tables"):
        read_sql(tmp_path, "hello, this is a letter")
    with pytest.raises(ValueError, match="binary Postgres dump"):
        read_sql(tmp_path, b"PGDMP\x01\x0e\x00")
    assert read_sql(tmp_path, "").rows == []


def test_batches_have_rows_of_one_table(tmp_path):
    path = tmp_path / "dump.sql"
    path.write_text(
        "INSERT INTO a (id) VALUES (1),(2),(3);\nINSERT INTO b (x, y) VALUES (4,5),(6,7,8);\n"
    )
    reader = junk_reader.RowReader(path, batch_size=2)

    found = [(reader.table, reader.columns, batch, reader.take_extra()) for batch in reader]
    assert found == [
        ("a", ["id"], [["1"], ["2"]], []),
        ("a", ["id"], [["3"]], []),
        ("b", ["x", "y"], [["4", "5"], ["6", "7"]], [Extra(row=1, line=2, values=["8"])]),
    ]


def test_new_names_are_reported_but_the_old_ones_stay(tmp_path):
    result = read_sql(
        tmp_path,
        """-- MySQL dump 10.13
CREATE TABLE users (id int, name text);
ALTER TABLE users ADD COLUMN city text AFTER id, ADD CONSTRAINT x UNIQUE (id);
INSERT INTO users VALUES (1, 'Kabul', 'ali');
ALTER TABLE users RENAME COLUMN name TO full_name;
ALTER TABLE users ADD born date FIRST;
INSERT INTO users VALUES ('2020-01-01', 2, 'Herat', 'sara');
INSERT INTO users (FULL_NAME, id) VALUES ('omar', 3);
INSERT INTO users SET full_name = 'zia', id = 4;
ALTER TABLE users RENAME TO people;
INSERT INTO people (id, full_name) VALUES (5, 'noor');
ALTER TABLE people CHANGE full_name label text;
RENAME TABLE people TO persons;
INSERT INTO persons (label, id) VALUES ('amir', 6);
INSERT INTO users (name, id) VALUES ('old', 7);
""",
    )

    assert tables(result) == {
        "users": (
            ["id", "city", "name", "born"],
            [
                ["1", "Kabul", "ali", None],
                ["2", "Herat", "sara", "2020-01-01"],
                ["3", None, "omar", None],
                ["4", None, "zia", None],
                ["5", None, "noor", None],
                ["6", None, "amir", None],
                ["7", None, "old", None],
            ],
        )
    }
    column = "did not rename column name to {}, by design: new values still go to name"
    table = "did not rename table users to {}, by design: new rows still go to users"
    assert [(i.type, i.line, i.table, i.fix) for i in result.issues] == [
        ("SKIPPED", 5, "users", column.format("full_name")),
        ("SKIPPED", 10, "users", table.format("people")),
        ("SKIPPED", 12, "users", column.format("label")),
        ("SKIPPED", 13, "users", table.format("persons")),
    ]
    assert result.issues[1].before == "ALTER TABLE users RENAME TO people;"

    reader = junk_reader.RowReader(tmp_path / "dump.sql", batch_size=2)
    assert {(reader.table, len(batch)) for batch in reader} == {("users", 2), ("users", 1)}
    assert reader.columns == ["id", "city", "name", "born"]


@pytest.mark.parametrize("create", ["CREATE TABLE users (id int, name text);", ""])
def test_a_rename_before_the_first_row_keeps_the_old_name(tmp_path, create):
    result = read_sql(
        tmp_path,
        f"""{create}
ALTER TABLE users RENAME COLUMN name TO label;
EXEC sp_rename 'users', 'people';
INSERT INTO people (id, label) VALUES (1, 'ali');
INSERT INTO people (label, id) VALUES ('sara', 2);
""",
    )

    assert tables(result) == {"users": (["id", "name"], [["1", "ali"], ["2", "sara"]])}
    assert [i.type for i in result.issues] == ["SKIPPED", "SKIPPED"]


def test_tables_that_swap_their_names(tmp_path):
    result = read_sql(
        tmp_path,
        """INSERT INTO a (x) VALUES (1);
INSERT INTO b (y) VALUES (2);
RENAME TABLE a TO tmp, b TO a, tmp TO b;
INSERT INTO a (y) VALUES (3);
INSERT INTO b (x) VALUES (4);
""",
    )

    assert tables(result) == {"a": (["x"], [["1"], ["4"]]), "b": (["y"], [["2"], ["3"]])}
    assert len(result.issues) == 3


def test_statements_that_remove_data_are_only_reported(tmp_path):
    result = read_sql(
        tmp_path,
        """DROP TABLE IF EXISTS users;
DELETE FROM users;
CREATE TABLE users (id int, old text, name text);
INSERT INTO users VALUES (1, 'x', 'ali'), (2, 'y', 'sara');
ALTER TABLE users DROP COLUMN old;
INSERT INTO users VALUES (3, 'omar');
UPDATE users SET name = 'zia' WHERE id = 1;
DELETE FROM users WHERE id = 2;
TRUNCATE TABLE users
UPDATE u SET id = 5 FROM users u
WITH a AS (SELECT 1) DELETE FROM users;
DROP TABLE users;
CREATE TABLE users (name text, id int);
INSERT INTO users VALUES ('noor', 4);
""",
    )

    assert tables(result) == {
        "users": (
            ["id", "old", "name"],
            [["1", "x", "ali"], ["2", "y", "sara"], ["3", None, "omar"], ["4", None, "noor"]],
        )
    }
    by_design = "did not apply {}, by design, so no data is lost"
    assert [(i.type, i.line, i.fix) for i in result.issues] == [
        ("SKIPPED", line, by_design.format(what))
        for line, what in [
            (5, "DROP COLUMN old"),
            (7, "UPDATE"),
            (8, "DELETE"),
            (9, "TRUNCATE"),
            (10, "UPDATE"),
            (11, "DELETE"),
            (12, "DROP TABLE"),
        ]
    ]
    assert result.issues[2].before == "DELETE FROM users WHERE id = 2;"
    assert result.issues[2].table == "users"


def test_a_new_name_never_mixes_columns_or_tables(tmp_path):
    result = read_sql(
        tmp_path,
        """CREATE TABLE a (id int, name text, full_name text);
INSERT INTO a VALUES (1, 'x', 'ali');
ALTER TABLE a DROP COLUMN name;
ALTER TABLE a RENAME COLUMN full_name TO name;
INSERT INTO a (id, name) VALUES (2, 'sara');
CREATE TABLE b (id int);
INSERT INTO b VALUES (3);
DROP TABLE a;
ALTER TABLE b RENAME TO a;
INSERT INTO a VALUES (4);
""",
    )

    assert tables(result) == {
        "a": (["id", "name", "full_name"], [["1", "x", "ali"], ["2", None, "sara"]]),
        "b": (["id"], [["3"], ["4"]]),
    }
    assert len(result.issues) == 4


def test_a_new_table_or_column_can_take_a_name_that_is_still_used(tmp_path):
    result = read_sql(
        tmp_path,
        """CREATE TABLE a (id int, name text);
INSERT INTO a VALUES (1, 'ali');
ALTER TABLE a RENAME COLUMN name TO old_name;
ALTER TABLE a ADD name text;
INSERT INTO a VALUES (2, 'sara', 'new');
ALTER TABLE a RENAME TO a_old;
CREATE TABLE a (no int);
INSERT INTO a VALUES (5);
INSERT INTO a_old (id, name, old_name) VALUES (3, 'x', 'y');
""",
    )

    assert tables(result) == {
        "a": (["id", "name", "name_2"], [["1", "ali", None], ["2", "sara", "new"], ["3", "y", "x"]]),
        "a_2": (["no"], [["5"]]),
    }
    assert [i.type for i in result.issues] == ["SKIPPED", "HEADER", "SKIPPED", "HEADER"]


@pytest.mark.parametrize(
    ("name", "data", "table", "rows"),
    [
        ("users.csv.gz", b"id,name\n1,ali\n", "users", [["1", "ali"]]),
        ("USERS.CSV.GZ", b"id,name\n1,ali\n", "USERS", [["1", "ali"]]),
        ("users.tsv.gz", "id\tname\n1\tعلی\n".encode("utf-16"), "users", [["1", "علی"]]),
        ("a.json.gz", b'{"users": [{"id": 1}]}', "users", [["1"]]),
        ("a.jsonl.gz", b'{"id": 1}\n{"id": 2}\n', "a", [["1"], ["2"]]),
        ("a.sql.gz", b"INSERT INTO users (id) VALUES (1);", "users", [["1"]]),
        (
            "a.xml.gz",
            '<?xml version="1.0" encoding="windows-1251"?><a><b><n>Иван</n></b><b><n>Я</n></b></a>'.encode(
                "windows-1251"
            ),
            "a.b",
            [["Иван"], ["Я"]],
        ),
    ],
)
def test_gzip_files(tmp_path, name, data, table, rows):
    path = tmp_path / name
    path.write_bytes(gzip.compress(data))
    result = junk_reader.read(path)

    assert [(t.name, t.rows) for t in result.tables] == [(table, rows)]
    assert result.issues == []


def test_gzip_with_several_parts(tmp_path):
    path = tmp_path / "users.csv.gz"
    path.write_bytes(gzip.compress(b"id,name\n1,ali\n") + gzip.compress(b"2,sara\n"))

    assert junk_reader.read(path).rows == [["1", "ali"], ["2", "sara"]]


GOOD_ROWS = [[str(i), f"ali {i * 7919 % 10_007}"] for i in range(20_000)]


@pytest.mark.parametrize(
    ("name", "data"),
    [
        ("a.csv.gz", "id,name\n" + "".join(f"{i},{n}\n" for i, n in GOOD_ROWS)),
        ("a.jsonl.gz", "".join(f'{{"id": {i}, "name": "{n}"}}\n' for i, n in GOOD_ROWS)),
        ("a.json.gz", "[" + ",\n".join(f'{{"id": {i}, "name": "{n}"}}' for i, n in GOOD_ROWS) + "]"),
        ("a.sql.gz", "".join(f"INSERT INTO a (id, name) VALUES ({i}, '{n}');\n" for i, n in GOOD_ROWS)),
        (
            "a.xml.gz",
            "<a>" + "".join(f"<b><id>{i}</id><name>{n}</name></b>\n" for i, n in GOOD_ROWS) + "</a>",
        ),
    ],
)
def test_a_cut_gzip_file_returns_its_good_rows(tmp_path, name, data):
    path = tmp_path / name
    packed = gzip.compress(data.encode())
    path.write_bytes(packed[: len(packed) // 2])
    result = junk_reader.read(path)

    # Only the last row can be wrong, because it was cut too.
    count = len(result.rows)
    assert 5000 < count < 20_000
    assert result.rows[:-1] == GOOD_ROWS[: count - 1]
    issue = result.issues[-1]
    assert (issue.type, issue.table) == ("UNREADABLE", "a")
    assert "the last one can be incomplete" in issue.fix
    assert [i.type for i in result.issues].count("UNREADABLE") == 1

    reader = junk_reader.RowReader(path, batch_size=1000)
    assert sum(len(batch) for batch in reader) == count
    assert [i.type for i in reader.take_issues()].count("UNREADABLE") == 1

    # The last bytes are only a check of the data, so all rows are there.
    path.write_bytes(packed[:-3])
    result = junk_reader.read(path)
    assert (result.rows, [i.type for i in result.issues]) == (GOOD_ROWS, ["UNREADABLE"])


@pytest.mark.parametrize("packed", [True, False])
def test_a_cut_inside_a_letter_does_not_change_the_other_rows(tmp_path, packed):
    text = '[{"name": "José"}, {"name": "علی"}, {"name": "Zoé'.encode()[:-1]
    data = gzip.compress(text)[:-8] if packed else text
    path = tmp_path / ("a.json.gz" if packed else "a.json")
    path.write_bytes(data)
    result = junk_reader.read(path)

    assert result.rows[:2] == [["José"], ["علی"]]
    assert result.rows[2][0].startswith("Zo")
    assert "ENCODING" in [i.type for i in result.issues]


def test_a_gzip_file_without_any_good_row(tmp_path):
    path = tmp_path / "users.csv.gz"
    path.write_bytes(gzip.compress(b"id,name\n1,ali\n")[:8])
    result = junk_reader.read(path)

    assert result.rows == []
    assert [(i.type, i.line) for i in result.issues] == [("UNREADABLE", 1)]


@pytest.mark.parametrize("ext", ["json", "jsonl"])
@pytest.mark.parametrize("junk", ["é", "é{", "“id”: 1", "é]", "😀}"])
def test_json_with_a_special_letter_outside_a_row(tmp_path, ext, junk):
    path = tmp_path / f"a.{ext}"
    path.write_text(f'{{"id": 1}}\n{junk}\n{{"id": 2}}\n', encoding="utf-8")

    rows = junk_reader.read(path).rows
    assert (rows[0][0], rows[-1][0]) == ("1", "2")


def test_a_gzip_file_that_is_too_large(tmp_path):
    data = b"id,name\n" + b"1,ali\n" * 100_000
    path = tmp_path / "users.csv.gz"
    path.write_bytes(gzip.compress(data))
    message = "larger than 300000 bytes after unpacking, set max_unpacked_bytes"

    with pytest.raises(ValueError, match=message):
        junk_reader.read(path, max_unpacked_bytes=300_000)
    for limit in (len(data), None):
        assert len(junk_reader.read(path, max_unpacked_bytes=limit).rows) == 100_000

    # The rows before the limit still come, but the file never looks complete.
    reader = junk_reader.RowReader(path, batch_size=1000, max_unpacked_bytes=300_000)
    count = 0
    with pytest.raises(ValueError, match=message):
        for batch in reader:
            count += len(batch)
    assert 40_000 < count < 50_000

    plain = tmp_path / "users.csv"
    plain.write_bytes(data)
    assert len(junk_reader.read(plain, max_unpacked_bytes=1).rows) == 100_000


@pytest.mark.parametrize(
    ("name", "start", "row"),
    [
        ("a.json.gz", b"[", b'{"id": 1},\n'),
        ("a.jsonl.gz", b"", b'{"id": 1}\n'),
        ("a.sql.gz", b"", b"INSERT INTO a VALUES (1);\n"),
        ("a.xml.gz", b"<a>", b"<b><id>1</id></b>\n"),
    ],
)
def test_the_unpacked_limit_works_in_every_format(tmp_path, name, start, row):
    path = tmp_path / name
    path.write_bytes(gzip.compress(start + row * 20_000))

    for limit in (0, 100, 150_000):
        with pytest.raises(ValueError, match=f"larger than {limit} bytes"):
            junk_reader.read(path, max_unpacked_bytes=limit)


def test_the_content_decides_if_a_file_is_packed(tmp_path):
    packed = tmp_path / "users.csv"
    packed.write_bytes(gzip.compress(b"id,name\n1,ali\n"))
    plain = tmp_path / "plain.csv.gz"
    plain.write_bytes(b"id,name\n1,ali\n")

    assert junk_reader.read(packed).rows == junk_reader.read(plain).rows == [["1", "ali"]]


# Written with the official Python library, one column for each kind of value.
VORTEX_FILE = Path(__file__).parent / "data" / "types.vortex"
# Written with pyarrow, with the same values as the Vortex file and four more columns.
PARQUET_FILE = Path(__file__).parent / "data" / "types.parquet"


def test_vortex():
    result = junk_reader.read(VORTEX_FILE)

    assert result.tables[0].name == "types"
    first, second, third = (dict(zip(result.columns, row)) for row in result.rows)
    assert first == {
        "id": "1",
        "name": "é😀",
        "ok": "true",
        "price": "1.50",
        "f": "1.5",
        "f32": "0.1",
        "u": "18446744073709551615",
        "born": "2020-01-02",
        "at": "2020-01-02 03:04:05.678",
        "tz": "2020-01-02 04:04:05.678+01:00",
        "time": "01:02:03",
        "raw": "\\x00ff",
        "tags": '["a", "q\\"\\n"]',
        "person": '{"a": 1, "b": {"c": 2.10}}',
        "none": None,
        "dates": '["2020-01-02", null]',
        "cat": "x",
    }
    assert second["name"] is None
    assert second["raw"] == "\\x"
    assert second["tags"] == "[]"
    assert second["person"] == '{"a": null, "b": null}'
    assert [name for name, value in third.items() if value] == ["id", "f", "cat"]
    assert result.settings == Settings(encoding="UTF-8")
    assert result.issues == []


PACKED_FILES = pytest.mark.parametrize("file", [VORTEX_FILE, PARQUET_FILE])


@PACKED_FILES
def test_packed_columns_in_batches(file):
    reader = junk_reader.RowReader(file, batch_size=2)

    assert [[row[0] for row in batch] for batch in reader] == [["1", "2"], ["3"]]


@PACKED_FILES
def test_packed_columns_in_gzip(tmp_path, file):
    path = tmp_path / (file.name + ".gz")
    path.write_bytes(gzip.compress(file.read_bytes()))

    assert junk_reader.read(path).rows == junk_reader.read(file).rows
    with pytest.raises(ValueError, match="max_unpacked_bytes"):
        junk_reader.read(path, max_unpacked_bytes=1000)

    path.write_bytes(path.read_bytes()[:-500])
    with pytest.raises(ValueError, match="cut or damaged"):
        junk_reader.read(path)


def test_vortex_with_a_wrong_name(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(VORTEX_FILE.read_bytes())
    with pytest.raises(ValueError, match="a Vortex file"):
        junk_reader.read(path)

    path = tmp_path / "users.vortex"
    path.write_text("id,name\n1,ali\n")
    with pytest.raises(ValueError, match="another kind of file"):
        junk_reader.read(path)
    with pytest.raises(FileNotFoundError):
        junk_reader.read(tmp_path / "missing.vortex")


@pytest.mark.skipif(not hasattr(os, "fork"), reason="needs fork")
@PACKED_FILES
def test_packed_columns_after_fork(file):
    junk_reader.read(file)
    code = (
        "import os, sys, junk_reader\n"
        "reader = junk_reader.RowReader(sys.argv[1], batch_size=1)\n"
        "next(reader)\n"
        "child = os.fork()\n"
        "rows = len(list(reader)) + len(junk_reader.read(sys.argv[1]).rows)\n"
        "if child == 0: os._exit(rows)\n"
        "assert (os.waitstatus_to_exitcode(os.waitpid(child, 0)[1]), rows) == (5, 5)\n"
    )
    subprocess.run([sys.executable, "-c", code, file], check=True, timeout=30)



def test_parquet():
    result = junk_reader.read(PARQUET_FILE)
    vortex = junk_reader.read(VORTEX_FILE)

    count = len(vortex.columns)
    assert result.columns == [*vortex.columns, "map", "uid", "nano", "span"]
    assert [row[:count] for row in result.rows] == vortex.rows
    assert [row[count:] for row in result.rows] == [
        [
            '[{"key": "k", "value": 1}]',
            "00010203-0405-0607-0809-0a0b0c0d0e0f",
            "1970-01-01 00:00:00.000000001",
            "PT86405S",
        ],
        ["[]", "00000000-0000-0000-0000-000000000000", "1970-01-01 00:00:00", "P0D"],
        [None, None, None, None],
    ]
    assert result.settings == Settings(encoding="UTF-8")
    assert result.issues == []


def test_old_times_in_parquet():
    result = junk_reader.read(PARQUET_FILE.with_name("old_times.parquet"))

    assert [row[0] for row in result.rows] == [
        "0001-01-01 00:00:00",
        "2020-01-02 03:04:05.678",
        "9999-12-31 23:59:59",
    ]


def test_parquet_with_a_wrong_name(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(PARQUET_FILE.read_bytes())
    with pytest.raises(ValueError, match="a Parquet file"):
        junk_reader.read(path)

    path.write_text("PAR1,PAR2\n1,2\n")
    assert junk_reader.read(path).columns == ["PAR1", "PAR2"]
