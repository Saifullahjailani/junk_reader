"""Streams tables from real servers into Vortex files. The servers must be empty:

JUNK_POSTGRES_URL=postgres://... JUNK_MYSQL_URL=mysql://... JUNK_MARIADB_URL=mariadb://... \\
    uv run --with "psycopg[binary]" --with "pymysql[rsa]" pytest tests/test_remote_write.py
"""

import os
from urllib.parse import unquote, urlsplit

import pytest

import junk_reader
from junk_reader import RemoteReader

URLS = {name: os.environ.get(f"JUNK_{name.upper()}_URL") for name in ("postgres", "mysql", "mariadb")}


def connect(name):
    if name == "postgres":
        import psycopg  # only needed here

        return psycopg.connect(URLS[name], autocommit=True)

    import pymysql  # only needed here

    parts = urlsplit(URLS[name])
    return pymysql.connect(
        host=parts.hostname,
        port=parts.port,
        user=parts.username,
        password=unquote(parts.password),
        charset="utf8mb4",
        autocommit=True,
    )


class Server:
    def __init__(self, name):
        self.name, self.url, self.connection = name, URLS[name], connect(name)

    def run(self, query):
        with self.connection.cursor() as cursor:
            cursor.execute(query)
            return cursor.fetchall() if cursor.description else []

    def add_users(self, count):
        self.run("CREATE TABLE junk_test.users (id int, name varchar(50))")
        names = ("NULL" if i % 3 == 0 else f"'user {i}'" for i in range(count))
        rows = ", ".join(f"({i}, {name})" for i, name in enumerate(names))
        self.run(f"INSERT INTO junk_test.users VALUES {rows}")

    def stop_readers(self):
        """Closes the connections that are reading a test table."""
        if self.name == "postgres":
            self.run(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity "
                "WHERE pid <> pg_backend_pid() AND query LIKE 'FETCH%junk_rows'"
            )
            return
        query = "SELECT id FROM information_schema.processlist WHERE info LIKE 'SELECT * FROM `junk_test`%'"
        for (number,) in self.run(query):
            self.run(f"KILL {number}")

    def write(self, table, folder, **options):
        return junk_reader.write(RemoteReader(self.url, table, **options), folder)


@pytest.fixture(params=URLS)
def db(request):
    if not URLS[request.param]:
        pytest.skip(f"JUNK_{request.param.upper()}_URL is not set")
    server = Server(request.param)
    clean = "DROP SCHEMA IF EXISTS junk_test" + " CASCADE" * (server.name == "postgres")
    server.run(clean)
    server.run("CREATE SCHEMA junk_test" + " CHARACTER SET utf8mb4" * (server.name != "postgres"))
    yield server
    server.run(clean)
    server.connection.close()


def test_streams_a_table_into_files(db, tmp_path):
    db.add_users(25_000)

    chunks = list(db.write("junk_test.users", tmp_path, batch_size=10_000))

    assert [chunk.path.name for chunk in chunks] == [f"junk_test.users_{i}.vortex" for i in (1, 2, 3)]
    assert all(chunk.issues == [] for chunk in chunks)
    files = [junk_reader.read(chunk.path) for chunk in chunks]
    assert [len(file.rows) for file in files] == [10_000, 10_000, 5_000]
    assert all(file.columns == ["id", "name"] for file in files)
    rows = sorted((int(number), name) for file in files for number, name in file.rows)
    assert rows == [(i, None if i % 3 == 0 else f"user {i}") for i in range(25_000)]


def test_writes_a_file_only_when_asked(db, tmp_path):
    db.add_users(5)
    stream = db.write("junk_test.users", tmp_path, batch_size=2)
    assert list(tmp_path.iterdir()) == []

    path, issues = next(stream)

    assert (list(tmp_path.iterdir()), issues) == ([path], [])
    assert len(list(stream)) == 2
    assert list(stream) == []


@pytest.mark.parametrize("batch_size", [4, 5])
def test_the_last_file_is_never_empty(db, tmp_path, batch_size):
    db.add_users(20)
    paths = [path for path, _ in db.write("junk_test.users", tmp_path, batch_size=batch_size)]
    assert [len(junk_reader.read(path).rows) for path in paths] == [batch_size] * (20 // batch_size)


def test_an_empty_table_keeps_its_columns(db, tmp_path):
    db.run("CREATE TABLE junk_test.users (id int, name varchar(50))")

    [(path, issues)] = db.write("junk_test.users", tmp_path)

    result = junk_reader.read(path)
    assert (result.columns, result.rows, issues) == (["id", "name"], [], [])


def test_values_and_names_with_special_letters(db, tmp_path):
    quote = '"' if db.name == "postgres" else "`"
    table = f"junk_test.{quote}a/b é{quote}"
    db.run(f"CREATE TABLE {table} ({quote}full name{quote} varchar(50), price decimal(10, 2), born date)")
    db.run(f"INSERT INTO {table} VALUES ('é😀 علی', 1.50, '2020-01-02')")

    [(path, _)] = db.write("junk_test.a/b é", tmp_path)

    assert path.name == "junk_test.a_b é_1.vortex"
    result = junk_reader.read(path)
    assert result.columns == ["full name", "price", "born"]
    assert result.rows == [["é😀 علی", "1.50", "2020-01-02"]]


def test_a_broken_connection_keeps_the_files_before_it(db, tmp_path):
    db.run("CREATE TABLE junk_test.big (a text)")
    # Large enough that the server is still sending when it is stopped.
    rows = ", ".join(["(REPEAT('1', 60000))"] * 500)
    db.run(f"INSERT INTO junk_test.big VALUES {rows}")
    stream = db.write("junk_test.big", tmp_path, batch_size=1)
    paths = [next(stream).path]
    db.stop_readers()

    with pytest.raises(ConnectionError):
        for chunk in stream:
            paths.append(chunk.path)

    assert len(paths) < 500
    assert set(paths) == set(tmp_path.iterdir())
    assert all(len(junk_reader.read(path).rows) == 1 for path in paths)
