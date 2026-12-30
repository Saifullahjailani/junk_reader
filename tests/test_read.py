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
