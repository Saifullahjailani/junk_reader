import gzip
import signal

import pytest

import junk_reader
from junk_reader import RowReader


def read_folder(folder):
    return {path.name: junk_reader.read(path).rows for path in folder.iterdir()}


def write_all(reader, folder):
    """Writes all files, and returns all issues."""
    return [issue for _, issues in junk_reader.write(reader, folder) for issue in issues]


def test_writes_every_batch_as_a_file(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id, name\n1,ali\n\n2\n3,omar,extra\n")
    reader = RowReader(path, batch_size=2)

    issues = write_all(reader, tmp_path / "new" / "out")

    assert read_folder(tmp_path / "new" / "out") == {
        "users_1.vortex": [["1", "ali"], ["2", None]],
        "users_2.vortex": [["3", "omar"]],
    }
    assert junk_reader.read(tmp_path / "new" / "out" / "users_2.vortex").columns == ["id", "name"]
    assert [(issue.type, issue.line) for issue in issues] == [("BLANK", 3), ("SHORT", 4), ("LONG", 5)]
    assert [extra.values for extra in reader.take_extra()] == [["extra"]]
    assert reader.take_issues() == []


def test_every_table_has_its_own_numbers(tmp_path):
    path = tmp_path / "dump.sql"
    path.write_text(
        "CREATE TABLE empty (id int, name text);\n"
        + "".join(f"INSERT INTO a (id) VALUES ({i});\nINSERT INTO b (id) VALUES ({i});\n" for i in range(5))
    )

    write_all(RowReader(path, batch_size=3), tmp_path / "out")

    files = read_folder(tmp_path / "out")
    assert files == {
        "a_1.vortex": [["0"], ["1"], ["2"]],
        "a_2.vortex": [["3"], ["4"]],
        "b_1.vortex": [["0"], ["1"], ["2"]],
        "b_2.vortex": [["3"], ["4"]],
        "empty_1.vortex": [],
    }
    assert junk_reader.read(tmp_path / "out" / "empty_1.vortex").columns == ["id", "name"]


def test_later_chunks_can_have_more_columns(tmp_path):
    path = tmp_path / "users.jsonl"
    path.write_text('{"id": 1}\n{"id": 2}\n{"id": 3, "name": "ali"}\n')

    write_all(RowReader(path, batch_size=2), tmp_path / "out")

    assert junk_reader.read(tmp_path / "out" / "users_1.vortex").columns == ["id"]
    last = junk_reader.read(tmp_path / "out" / "users_2.vortex")
    assert (last.columns, last.rows) == (["id", "name"], [["3", "ali"]])


def test_starts_after_the_batches_that_were_read(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n2\n3\n")
    reader = RowReader(path, batch_size=2)
    next(reader)

    write_all(reader, tmp_path / "out")

    assert read_folder(tmp_path / "out") == {"users_1.vortex": [["3"]]}
    assert write_all(reader, tmp_path / "nothing") == []
    assert read_folder(tmp_path / "nothing") == {}


def test_never_replaces_a_file(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n")
    write_all(RowReader(path), tmp_path)
    path.write_text("id\n2\n")

    with pytest.raises(FileExistsError, match="users_1.vortex"):
        write_all(RowReader(path), tmp_path)

    assert junk_reader.read(tmp_path / "users_1.vortex").rows == [["1"]]


def test_issues_are_returned_before_an_error(tmp_path):
    path = tmp_path / "users.csv.gz"
    path.write_bytes(gzip.compress(b"id,name\n1\n" + b"2,ali\n" * 200_000))
    chunks = junk_reader.write(
        RowReader(path, batch_size=1000, max_unpacked_bytes=500_000), tmp_path / "out"
    )

    path, issues = next(chunks)
    assert len(junk_reader.read(path).rows) == 1000
    assert [issue.type for issue in issues] == ["SHORT"]
    with pytest.raises(ValueError, match="max_unpacked_bytes"):
        list(chunks)


def test_wrong_arguments(tmp_path):
    with pytest.raises(TypeError):
        write_all("users.csv", tmp_path)
    path = tmp_path / "users.csv"
    path.write_text("id\n1\n")
    with pytest.raises(FileExistsError):
        write_all(RowReader(path), path)  # a file, not a folder


@pytest.mark.skipif(not hasattr(signal, "setitimer"), reason="needs setitimer")
def test_can_be_stopped(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n" + "1,ali\n" * 1_000_000)

    def stop(*_):
        raise TimeoutError("stopped")

    before = signal.signal(signal.SIGALRM, stop)
    signal.setitimer(signal.ITIMER_REAL, 0.05)
    try:
        with pytest.raises(TimeoutError, match="stopped"):
            write_all(RowReader(path, batch_size=1000), tmp_path / "out")
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, before)
    assert len(list((tmp_path / "out").iterdir())) < 1000


def test_writes_one_chunk_at_a_time(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id,name\n1\n2,a\n\n3\n4,b\n\n")
    out = tmp_path / "out"

    stream = junk_reader.write(RowReader(path, batch_size=2), out)

    first = next(stream)
    assert first.path == out / "users_1.vortex"
    assert [path.name for path in out.iterdir()] == ["users_1.vortex"]
    assert [(issue.type, issue.line) for issue in first.issues] == [("SHORT", 2)]

    path, issues = next(stream)
    assert junk_reader.read(path).rows == [["3", None], ["4", "b"]]
    # The blank line at the end is found after the last row.
    assert [(issue.type, issue.line) for issue in issues] == [("BLANK", 4), ("SHORT", 5), ("BLANK", 7)]
    assert list(stream) == []


def test_tables_that_take_turns(tmp_path):
    path = tmp_path / "dump.sql"
    path.write_text(
        "CREATE TABLE empty (id int);\n"
        + "".join(f"INSERT INTO {'ab'[i % 2]} (id, x) VALUES ({i}, 1), ({i});\n" for i in range(50))
    )
    result = junk_reader.read(path)
    assert result.issues

    for size in [1, 3, 7, 100]:
        out = tmp_path / str(size)
        chunks = list(junk_reader.write(RowReader(path, batch_size=size), out))

        assert [issue for chunk in chunks for issue in chunk.issues] == result.issues
        assert len({chunk.path for chunk in chunks}) == len(chunks)
        assert {chunk.path for chunk in chunks} == set(out.iterdir())
        rows = {"empty": [], "a": [], "b": []}
        for chunk in chunks:
            rows[chunk.path.stem.split("_")[0]] += junk_reader.read(chunk.path).rows
        assert rows == {table.name: table.rows for table in result.tables}


@pytest.mark.parametrize("limit", [500_000, 500_001, 503_000, 506_000])
def test_raises_after_the_good_chunks(tmp_path, limit):
    path = tmp_path / "users.csv.gz"
    path.write_bytes(gzip.compress(b"id,name\n" + b"2,ali\n" * 200_000))
    stream = junk_reader.write(RowReader(path, batch_size=1000, max_unpacked_bytes=limit), tmp_path / "out")

    paths = []
    with pytest.raises(ValueError, match="max_unpacked_bytes"):
        for chunk in stream:
            paths.append(chunk.path)

    assert paths
    assert set(paths) == set((tmp_path / "out").iterdir())
    assert list(stream) == []


def test_reports_a_cut_file_with_the_last_chunk(tmp_path):
    path = tmp_path / "users.csv.gz"
    path.write_bytes(gzip.compress(b"id,name\n1,ali\n2,sara\n")[:-6])

    chunks = list(junk_reader.write(RowReader(path, batch_size=1), tmp_path / "out"))

    assert [[issue.type for issue in chunk.issues] for chunk in chunks] == [[], ["UNREADABLE"]]


def test_without_any_chunk(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("\n\n\n")
    reader = RowReader(path)

    assert list(junk_reader.write(reader, tmp_path / "out")) == []
    assert reader.take_issues() == junk_reader.read(path).issues


def test_lets_the_reader_be_used(tmp_path):
    path = tmp_path / "users.csv"
    path.write_text("id\n1,x\n2\n3,y\n")
    reader = RowReader(path, batch_size=1, has_header=True)

    extra = []
    for _ in junk_reader.write(reader, tmp_path / "out"):
        extra.append([extra.values for extra in reader.take_extra()])

    assert extra == [[["x"]], [], [["y"]]]
    with pytest.raises(TypeError):
        junk_reader.write("users.csv", tmp_path)
