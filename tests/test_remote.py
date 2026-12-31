"""The tests with a server need an empty database, and psycopg to fill it:

JUNK_POSTGRES_URL=postgres://... uv run --with "psycopg[binary]" pytest tests/test_remote.py
"""

import os
import threading

import pytest

import junk_reader
from junk_reader import RemoteReader

URL = os.environ.get("JUNK_POSTGRES_URL")


@pytest.mark.parametrize(
    ("url", "options", "error", "message"),
    [
        ("oracle://u:secret@h/db", {}, ValueError, "must start with postgres://"),
        ("postgres://u:secret@h:port/db", {}, ValueError, "invalid connection string"),
        ("postgres://u:secret@127.0.0.1:1/db", {}, ConnectionError, "no connection to the server"),
        ("postgres://u:secret@127.0.0.1:1/db", {"batch_size": 0}, ValueError, "at least 1"),
        ("postgres://u:secret@h/db", {"ssl_ca": "no.crt"}, FileNotFoundError, "no.crt"),
        ("postgres://u:secret@h/db", {"ssl_ca": __file__}, ValueError, "no certificate found"),
        ("postgres://u:secret@h/db", {"ssl": False, "ssl_ca": "a.crt"}, ValueError, "SSL is turned off"),
        ("postgres://u:secret@h/db?sslmode=disable", {"ssl_ca": "a.crt"}, ValueError, "turned off"),
    ],
)
def test_errors_without_a_server(url, options, error, message):
    with pytest.raises(error, match=message) as raised:
        RemoteReader(url, "users", **options)
    assert "secret" not in str(raised.value)


@pytest.fixture
def db():
    if not URL:
        pytest.skip("JUNK_POSTGRES_URL is not set")
    import psycopg  # only needed here

    with psycopg.connect(URL, autocommit=True) as connection:
        connection.execute("DROP SCHEMA IF EXISTS junk_test CASCADE; CREATE SCHEMA junk_test")
        yield connection
        connection.execute("DROP SCHEMA junk_test CASCADE")


def read_all(table, **options):
    reader = RemoteReader(URL, table, **options)
    return reader.columns, [row for batch in reader for row in batch]


def test_every_value_is_text_or_none(db):
    db.execute("""
        CREATE TABLE junk_test."My Users" (
            id int, "full name" text, ok bool, price numeric(10, 2), born date,
            at timestamptz, tags text[], data jsonb, raw bytea
        )""")
    db.execute("""
        INSERT INTO junk_test."My Users" VALUES
        (1, ' é😀 ', true, 1.50, '2020-01-02', '2020-01-02 03:04:05+00', '{a,b}', '{"x": 1}', '\\x00ff'),
        (2, '', false, NULL, NULL, NULL, NULL, NULL, NULL)""")
    columns, rows = read_all("junk_test.My Users")

    assert columns == ["id", "full name", "ok", "price", "born", "at", "tags", "data", "raw"]
    first = rows[0]
    assert first[:5] == ["1", " é😀 ", "t", "1.50", "2020-01-02"]
    assert first[5].startswith("2020-01-0")
    assert first[6:] == ["{a,b}", '{"x": 1}', "\\x00ff"]
    # An empty text is not the same as NULL.
    assert rows[1] == ["2", "", "f", None, None, None, None, None, None]


@pytest.mark.parametrize("count", [0, 1, 9, 10, 11, 25])
def test_batches(db, count):
    db.execute("CREATE TABLE junk_test.t (id int, name text)")
    db.execute(f"INSERT INTO junk_test.t SELECT i, 'ali' FROM generate_series(1, {count}) i")
    reader = RemoteReader(URL, "junk_test.t", batch_size=10)

    assert (reader.table, reader.columns) == ("junk_test.t", ["id", "name"])
    sizes = [len(batch) for batch in reader]
    assert sizes == [10] * (count // 10) + [count % 10] * (count % 10 > 0)
    assert list(reader) == []


def test_all_batches_show_the_same_moment(db):
    db.execute("CREATE TABLE junk_test.t (id int); INSERT INTO junk_test.t VALUES (1), (2), (3)")
    reader = RemoteReader(URL, "junk_test.t", batch_size=1)
    assert next(reader) == [["1"]]
    db.execute("DELETE FROM junk_test.t; INSERT INTO junk_test.t VALUES (9)")

    assert [row for batch in reader for row in batch] == [["2"], ["3"]]


def test_the_connection_is_closed_after_the_last_row(db):
    db.execute("CREATE TABLE junk_test.t (id int); INSERT INTO junk_test.t VALUES (1)")
    reader = RemoteReader(URL, "junk_test.t")
    assert list(reader) == [[["1"]]]

    db.execute("SET lock_timeout = '3s'")
    db.execute("DROP TABLE junk_test.t")  # would wait for an open transaction


@pytest.mark.parametrize("table", ["nope", "junk_test.t; DROP TABLE junk_test.t", 't"; DROP TABLE t; --'])
def test_a_missing_table_and_sql_in_the_name(db, table):
    db.execute("CREATE TABLE junk_test.t (id int)")
    with pytest.raises(ValueError, match="cannot read from the server"):
        RemoteReader(URL, table)
    assert read_all("junk_test.t") == (["id"], [])


def test_a_broken_connection_is_an_error(db):
    db.execute("CREATE TABLE junk_test.t AS SELECT generate_series(1, 100) AS id")
    reader = RemoteReader(URL, "junk_test.t", batch_size=10)
    next(reader)
    db.execute("""
        SELECT pg_terminate_backend(pid) FROM pg_stat_activity
        WHERE query LIKE 'FETCH%junk_rows' AND pid <> pg_backend_pid()""")

    for _ in range(2):  # it must never look like the end of the table
        with pytest.raises(ConnectionError):
            next(reader)


def test_other_threads_can_run(db):
    db.execute("CREATE VIEW junk_test.slow AS SELECT 1 AS id FROM pg_sleep(0.5)")
    done = threading.Event()
    counts = []

    def count():
        number = 0
        while not done.wait(0.01):
            number += 1
        counts.append(number)

    thread = threading.Thread(target=count)
    thread.start()
    read_all("junk_test.slow")
    done.set()
    thread.join()
    assert counts[0] > 10


def test_user_and_password_as_options(db):
    # The special characters do not have to be written as %40 here.
    db.execute("DROP ROLE IF EXISTS junk_user; CREATE ROLE junk_user LOGIN PASSWORD 'a@b/c?d'")
    db.execute("CREATE TABLE junk_test.t (id int); GRANT USAGE ON SCHEMA junk_test TO junk_user")
    try:
        with pytest.raises(ValueError, match="permission denied"):
            read_all("junk_test.t", user="junk_user", password="a@b/c?d")
        db.execute("GRANT SELECT ON junk_test.t TO junk_user")
        assert read_all("junk_test.t", user="junk_user", password="a@b/c?d") == (["id"], [])
        with pytest.raises(ValueError, match="password") as raised:
            read_all("junk_test.t", user="junk_user", password="wrong-one")
        assert "wrong-one" not in str(raised.value)
    finally:
        db.execute("DROP OWNED BY junk_user; DROP ROLE junk_user")


def test_ssl_on_and_off(db):
    """The test server has no SSL."""
    db.execute("CREATE TABLE junk_test.t (id int)")
    url = URL.split("?")[0]

    for with_ssl, options in [(url, {}), (url, {"ssl": True}), (URL, {"ssl": True})]:
        with pytest.raises(ConnectionError, match="pass ssl=False to connect without SSL"):
            RemoteReader(with_ssl, "junk_test.t", **options)
    for without, options in [(url, {"ssl": False}), (URL, {}), (url + "?sslmode=require", {"ssl": False})]:
        assert RemoteReader(without, "junk_test.t", **options).columns == ["id"]


def test_the_class_is_public():
    assert "RemoteReader" in junk_reader.__all__


def test_write_saves_every_batch(db, tmp_path):
    db.execute("CREATE TABLE junk_test.users (id int, name text)")
    db.execute("INSERT INTO junk_test.users SELECT i, nullif('u' || i, 'u5') FROM generate_series(1, 5) i")
    db.execute("CREATE TABLE junk_test.empty (id int)")

    stream = junk_reader.write(RemoteReader(URL, "junk_test.users", batch_size=2), tmp_path)
    chunks = [(path.name, issues) for path, issues in stream]
    assert chunks == [(f"junk_test.users_{i}.vortex", []) for i in (1, 2, 3)]
    assert len(list(junk_reader.write(RemoteReader(URL, "junk_test.empty"), tmp_path))) == 1

    files = {path.name: junk_reader.read(path) for path in tmp_path.iterdir()}
    assert {name: len(result.rows) for name, result in files.items()} == {
        "junk_test.users_1.vortex": 2,
        "junk_test.users_2.vortex": 2,
        "junk_test.users_3.vortex": 1,
        "junk_test.empty_1.vortex": 0,
    }
    assert files["junk_test.users_3.vortex"].rows == [["5", None]]
    assert files["junk_test.empty_1.vortex"].columns == ["id"]
