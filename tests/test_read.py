import threading
import time

import pytest

import junk_reader


def test_reads_a_messy_file(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id, name ,city\n1," Ali, B ",x\n\n2\n3,NULL,y,extra\n')

    result = junk_reader.read(path, null_values=["NULL"])

    assert result["columns"] == ["id", "name", "city"]
    assert result["rows"] == [
        ["1", "Ali, B", "x"],
        ["2", None, None],
        ["3", None, "y"],
    ]
    assert [issue["type"] for issue in result["issues"]] == ["BLANK", "SHORT", "LONG"]


def test_long_delimiter(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id||name\n1||a|b\n")

    result = junk_reader.read(path, delimiter="||")

    assert result["rows"] == [["1", "a|b"]]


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
    assert [issue["type"] for issue in reader.take_issues()] == ["BLANK", "SHORT"]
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

    assert result["rows"] == [["1", "two\nlines"], ["2", "ok"]]
    assert result["issues"] == []


def test_unclosed_quote_keeps_the_other_rows(tmp_path):
    path = tmp_path / "users.csv"
    rows = "".join(f"{i},ok\n" for i in range(2, 300))
    path.write_text('id,note\n1,"oops\n' + rows + '300,"end\n')

    result = junk_reader.read(path)

    assert len(result["rows"]) == 300
    assert result["rows"][0] == ["1", '"oops']
    assert [(i["type"], i["line"]) for i in result["issues"]] == [
        ("QUOTES", 2),
        ("QUOTES", 301),
    ]


def test_repeated_and_blank_headers(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,email,email,\n1,a,b,c\n")

    result = junk_reader.read(path)

    assert result["columns"] == ["id", "email", "email_2", "column_4"]
    assert [issue["type"] for issue in result["issues"]] == ["HEADER", "HEADER"]


def test_unclosed_quote_in_header(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,"name\n1,ali\n')

    result = junk_reader.read(path)

    assert result["columns"] == ["id", '"name']
    assert result["rows"] == [["1", "ali"]]
    assert [issue["type"] for issue in result["issues"]] == ["QUOTES"]


def test_one_bad_line_is_reported(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(b"id,name\n1,Jos\xe9\n2,Zo\xc3\xab\n")

    result = junk_reader.read(path)

    assert result["settings"]["encoding"] == "UTF-8"
    assert result["rows"] == [["1", "José"], ["2", "Zoë"]]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [("ENCODING", 2)]


def test_bad_line_far_into_a_file(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(b"id,name\n" + b"1,ali\n" * 20_000 + b"2,Jos\xe9\n")

    result = junk_reader.read(path)

    assert result["rows"][-1] == ["2", "José"]
    assert ("ENCODING", 20_002) in [(i["type"], i["line"]) for i in result["issues"]]


def test_old_encoding_is_guessed_and_reported_once(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes("id,name\n1,José\n2,Zoë\n3,“hi”\n".encode("cp1252"))

    result = junk_reader.read(path)

    assert result["settings"]["encoding"] == "windows-1252"
    assert result["rows"] == [["1", "José"], ["2", "Zoë"], ["3", "“hi”"]]
    assert [issue["type"] for issue in result["issues"]] == ["ENCODING"]


@pytest.mark.parametrize("encoding", ["utf-8-sig", "utf-16", "utf-16-le", "utf-16-be"])
def test_other_unicode_encodings(tmp_path, encoding):
    path = tmp_path / "users.csv"
    path.write_bytes("id,name\r\n1,José\r\n2,名前\r\n".encode(encoding))

    result = junk_reader.read(path)

    assert result["columns"] == ["id", "name"]
    assert result["rows"] == [["1", "José"], ["2", "名前"]]
    assert result["issues"] == []


def test_chosen_encoding(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes("id,name\n1,名前\n".encode("shift_jis"))

    result = junk_reader.read(path, encoding="shift_jis")

    assert result["rows"] == [["1", "名前"]]
    assert result["issues"] == []

    with pytest.raises(ValueError):
        junk_reader.read(path, encoding="nonsense")


def test_bad_encoding_with_quotes(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(b'id,note\n1,"two\nJos\xe9"\n2,"oops\n3,Jos\xe9\n4,Zo\xc3\xab\xc3\xab\n')

    result = junk_reader.read(path)

    assert result["rows"] == [
        ["1", "two\nJosé"],
        ["2", '"oops'],
        ["3", "José"],
        ["4", "Zoëë"],
    ]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [
        ("ENCODING", 3),
        ("QUOTES", 4),
        ("ENCODING", 5),
    ]


@pytest.mark.parametrize("delimiter", [",", ";", "\t", "|", "||"])
def test_delimiter_is_detected(tmp_path, delimiter):
    path = tmp_path / "users.csv"
    path.write_text(f"id{delimiter}name\n1{delimiter}ali\n")

    reader = junk_reader.RowReader(path)

    assert reader.settings["delimiter"] == delimiter
    assert list(reader) == [[["1", "ali"]]]


def test_skip_rows(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("Sales, report, 2026, final\n\nid;name\n1;ali\n")

    result = junk_reader.read(path, skip_rows=2)

    assert result["settings"]["delimiter"] == ";"
    assert result["columns"] == ["id", "name"]
    assert result["rows"] == [["1", "ali"]]


def test_skip_more_rows_than_the_file_has(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\n")

    result = junk_reader.read(path, skip_rows=50)

    assert result["columns"] == []
    assert result["rows"] == []


def test_max_rows(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n2\n3\n")

    assert junk_reader.read(path, max_rows=2)["rows"] == [["1"], ["2"]]
    assert junk_reader.read(path, max_rows=0)["rows"] == []
    assert len(junk_reader.read(path, max_rows=99)["rows"]) == 3

    reader = junk_reader.RowReader(path, batch_size=2, max_rows=3)
    assert [len(batch) for batch in reader] == [2, 1]


def test_extra_values(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\n\n2,sara,x,y\n")

    result = junk_reader.read(path)

    assert result["rows"] == [["1", "ali"], ["2", "sara"]]
    assert result["extra"] == [{"row": 1, "line": 4, "values": ["x", "y"]}]


def test_extra_values_in_batches(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n2,x\n3\n4,y\n")

    reader = junk_reader.RowReader(path, batch_size=2)

    next(reader)
    assert reader.take_extra() == [{"row": 1, "line": 3, "values": ["x"]}]
    next(reader)
    assert reader.take_extra() == [{"row": 3, "line": 5, "values": ["y"]}]
    assert reader.take_extra() == []


def test_missing_header_is_detected(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("1,ali\n2,sara\n")

    result = junk_reader.read(path)

    assert result["settings"]["has_header"] == "false"
    assert result["columns"] == ["column_1", "column_2"]
    assert result["rows"] == [["1", "ali"], ["2", "sara"]]


def test_chosen_header_wins(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("1,ali\n2,sara\n")

    result = junk_reader.read(path, has_header=True)

    assert result["settings"]["has_header"] == "true"
    assert result["columns"] == ["1", "ali"]
    assert result["rows"] == [["2", "sara"]]


@pytest.mark.parametrize("blank", ["", "  ", ",", ",\n\n"])
def test_blank_lines_above_the_header(tmp_path, blank):
    path = tmp_path / "users.csv"
    path.write_text(f"{blank}\nid,name\n1,ali\n")

    result = junk_reader.read(path)

    assert result["columns"] == ["id", "name"]
    assert result["rows"] == [["1", "ali"]]
    assert {issue["type"] for issue in result["issues"]} == {"BLANK"}


def test_blank_line_above_data_without_a_header(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("\n1,ali\n2,sara\n")

    result = junk_reader.read(path)

    assert result["settings"]["has_header"] == "false"
    assert result["rows"] == [["1", "ali"], ["2", "sara"]]


def test_header_issues_have_the_right_line(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("Report\n\nid,id\n1,2\n")

    result = junk_reader.read(path, skip_rows=1)

    assert result["columns"] == ["id", "id_2"]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [
        ("BLANK", 2),
        ("HEADER", 3),
    ]


def test_decimal_commas(tmp_path):
    path = tmp_path / "prices.csv"
    path.write_text("ali;2,50\nsara;3,75\n")

    result = junk_reader.read(path)

    assert result["settings"]["delimiter"] == ";"
    assert result["rows"] == [["ali", "2,50"], ["sara", "3,75"]]


def test_header_is_compared_with_the_rows_below(tmp_path):
    path = tmp_path / "countries.csv"

    path.write_text("country,city\nAF,Kabul\nIR,Tehran\nUS,Boston\n")
    assert junk_reader.read(path)["columns"] == ["country", "city"]

    path.write_text("AF,Kabul\nIR,Tehran\nUS,Boston\nDE,Berlin\n")
    result = junk_reader.read(path)
    assert result["columns"] == ["column_1", "column_2"]
    assert len(result["rows"]) == 4

@pytest.mark.parametrize("name", ["users.tsv", "users.txt", "users.TSV"])
def test_other_text_files(tmp_path, name):
    path = tmp_path / name
    path.write_text("id\tname\n1\tali, omar\n2\tsara\n")

    result = junk_reader.read(path)

    assert result["settings"]["delimiter"] == "\t"
    assert result["columns"] == ["id", "name"]
    assert result["rows"] == [["1", "ali, omar"], ["2", "sara"]]


def test_bad_quote_does_not_swallow_rows(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,name\n1,"ali\n2,sara\n3,"omar"\n4,zoe\n')

    result = junk_reader.read(path)

    assert result["rows"] == [["1", '"ali'], ["2", "sara"], ["3", "omar"], ["4", "zoe"]]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [("QUOTES", 2)]


def test_good_value_over_two_lines_next_to_text_after_quotes(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,note,name\n1,"two\nlines" ,"ali" x\n')

    result = junk_reader.read(path)

    assert result["rows"] == [["1", "two\nlines", "ali x"]]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [("QUOTES", 2)]


@pytest.mark.parametrize("encoding", ["utf-8", "utf-16"])
def test_old_mac_line_endings(tmp_path, encoding):
    path = tmp_path / "users.csv"
    path.write_bytes("id,name\r1,José\r\r2,sara\r".encode(encoding))

    result = junk_reader.read(path)

    assert result["columns"] == ["id", "name"]
    assert result["rows"] == [["1", "José"], ["2", "sara"]]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [("BLANK", 3)]


def test_repeated_header_is_skipped(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\nid,name\n2,sara\n")

    result = junk_reader.read(path)

    assert result["rows"] == [["1", "ali"], ["2", "sara"]]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [("HEADER", 3)]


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

    assert result["settings"]["delimiter"] == ";"
    assert result["columns"] == ["id", "name", "city"]
    assert result["rows"] == [["1", "ali", "Kabul"], ["2", "sara", "Herat"]]

    # Every skipped line is reported, with its line number.
    lines = above.splitlines()
    assert [i["line"] for i in result["issues"]] == list(range(1, len(lines) + 1))
    assert [i["before"] for i in result["issues"]] == lines
    assert {i["type"] for i in result["issues"]} <= {"SKIPPED", "BLANK"}


def test_skip_rows_zero_keeps_every_line(tmp_path):
    path = tmp_path / "sales.csv"
    path.write_text("Sales report\nid,name\n1,ali\n")

    result = junk_reader.read(path, skip_rows=0)

    assert result["columns"] == ["Sales report"]
    assert len(result["rows"]) == 2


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

    assert result["rows"] == [["1", None], ["2", None], ["3", "null"]]


def test_backslash_quotes_and_spaces_before_quotes(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text(
        "id,note,path\n"
        '1,"a \\"b\\", c","C:\\files\\"\n'
        '2, "x, y",z\n'
        '3,"say \\"hi\\"\nbye",z\n'
    )

    result = junk_reader.read(path)

    assert result["rows"] == [
        ["1", 'a "b", c', "C:\\files\\"],
        ["2", "x, y", "z"],
        ["3", 'say "hi"\nbye', "z"],
    ]
    assert result["issues"] == []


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
    assert junk_reader.read(path)["settings"]["quote"] == '"'

    result = junk_reader.read(path, quote="'")
    assert result["settings"]["quote"] == "'"
    assert result["rows"] == [["1", "ali, omar"], ["2", "sara"]]

    reader = junk_reader.RowReader(path, quote="'")
    assert list(reader) == [result["rows"]]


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

    assert result["columns"] == ["id", "name"]
    assert result["rows"] == [
        ["1", "ali"],
        ["2", "ali omar"],
        ["3", "می\u200cرود"],
        ["4", "ab"],
        ["5", "sara"],
    ]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [
        ("HIDDEN", 1),
        ("HIDDEN", 2),
        ("HIDDEN", 3),
        ("HIDDEN", 5),
    ]


def test_identical_rows_are_all_returned(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1,ali\n1,ali\n2,sara\n1,ali\n")

    result = junk_reader.read(path)

    assert result["rows"] == [["1", "ali"], ["1", "ali"], ["2", "sara"], ["1", "ali"]]
    assert result["issues"] == []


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

    assert result["rows"] == [["1", name], ["2", name]]
    assert [issue["type"] for issue in result["issues"]] == ["ENCODING"]


def test_russian_lines_in_a_utf8_file(tmp_path):
    path = tmp_path / "users.csv"
    path.write_bytes(
        ("id,name\n" + "1,Žofie Dvořáková Růžičková\n" * 5).encode()
        + "2,Андрей\n3,Наталья\n".encode("windows-1251")
    )

    result = junk_reader.read(path)

    assert [row[1] for row in result["rows"]][5:] == ["Андрей", "Наталья"]
    assert {issue["fix"] for issue in result["issues"]} == {"read as windows-1251"}


def test_comments_do_not_hide_the_table(tmp_path):
    path = tmp_path / "users.tsv"
    path.write_text("id\tname\n# a, b\n# c, d\n# e, f\n1\tali\n2\tsara\n")

    result = junk_reader.read(path)

    assert result["settings"]["delimiter"] == "\t"
    assert result["columns"] == ["id", "name"]


def test_comment_lines_are_skipped(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text('id,note\n1,a\n# old, rows\n  # b\n2,"two\n# lines"\n"#3",c\n')

    result = junk_reader.read(path, comment="#")

    assert result["columns"] == ["id", "note"]
    assert result["rows"] == [["1", "a"], ["2", "two\n# lines"], ["#3", "c"]]
    assert [(i["type"], i["line"], i["before"]) for i in result["issues"]] == [
        ("SKIPPED", 3, "# old, rows"),
        ("SKIPPED", 4, "  # b"),
    ]


def test_comments_are_rows_by_default(tmp_path):
    path = tmp_path / "orders.csv"
    path.write_text("order,name\n#1001,ali\n#1002,sara\n")

    result = junk_reader.read(path)

    assert result["rows"] == [["#1001", "ali"], ["#1002", "sara"]]
    assert result["issues"] == []


@pytest.mark.parametrize("skip_rows", [None, 0])
@pytest.mark.parametrize("comment", ["//", "--"])
def test_other_comments_above_the_header(tmp_path, comment, skip_rows):
    path = tmp_path / "users.csv"
    path.write_text(f"{comment} by ali, May\nid,name\n{comment} x\n1,ali\n2,sara\n")

    result = junk_reader.read(path, comment=comment, skip_rows=skip_rows, max_rows=1)

    assert result["columns"] == ["id", "name"]
    assert result["rows"] == [["1", "ali"]]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [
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

    assert result["rows"] == [['{"id": 1}', "ali"], ['{"id": 2}', "sara"]]


@pytest.mark.parametrize("header", ['"id,name,note"', "id,name,note"])
def test_whole_lines_in_quotes(tmp_path, header):
    path = tmp_path / "users.csv"
    path.write_text(
        f'{header}\n"1,ali,x"\n\n"2,""Smith, John"",y"\n"3,""two\nlines"",z"\n"4,omar"\n"5,sara,x"\n'
    )

    result = junk_reader.read(path)

    assert result["columns"] == ["id", "name", "note"]
    assert result["rows"] == [
        ["1", "ali", "x"],
        ["2", "Smith, John", "y"],
        ["3", "two\nlines", "z"],
        ["4", "omar", None],
        ["5", "sara", "x"],
    ]
    assert [(i["type"], i["line"]) for i in result["issues"]] == [
        ("QUOTES", 1),
        ("BLANK", 3),
        ("SHORT", 7),
    ]


def test_quoted_text_in_one_column_is_not_split(tmp_path):
    path = tmp_path / "cities.csv"
    path.write_text('"city"\n"Kabul,AF"\n"Paris,FR"\n')

    result = junk_reader.read(path)

    assert result["rows"] == [["Kabul,AF"], ["Paris,FR"]]
    assert result["issues"] == []


@pytest.mark.parametrize("skip_rows", [None, 1])
def test_line_breaks_in_values_do_not_hide_the_table(tmp_path, skip_rows):
    path = tmp_path / "users.csv"
    path.write_text(
        "My users\nid\taddress\tname\n"
        '1\t"Street 5\n\nKabul"\tSmith, John\n'
        '2\t"Street 6\nHerat"\tDoe, Jane\n'
    )

    result = junk_reader.read(path, skip_rows=skip_rows)

    assert result["settings"]["delimiter"] == "\t"
    assert result["columns"] == ["id", "address", "name"]
    assert result["rows"] == [
        ["1", "Street 5\n\nKabul", "Smith, John"],
        ["2", "Street 6\nHerat", "Doe, Jane"],
    ]
