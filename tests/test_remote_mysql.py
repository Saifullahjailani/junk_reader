"""These tests need an empty server, and PyMySQL to fill it:

JUNK_MYSQL_URL=mysql://root:... JUNK_MARIADB_URL=mariadb://root:... \\
    uv run --with "pymysql[rsa]" pytest tests/test_remote_mysql.py
"""

import os
import threading
from urllib.parse import unquote, urlsplit

import pytest

from junk_reader import RemoteReader

URLS = {name: os.environ.get(f"JUNK_{name.upper()}_URL") for name in ("mysql", "mariadb")}


class Server:
    def __init__(self, name):
        import pymysql  # only needed here

        self.name, self.url = name, URLS[name]
        self.parts = urlsplit(self.url)
        self.connection = pymysql.connect(
            host=self.parts.hostname,
            port=self.parts.port,
            user=self.parts.username,
            password=unquote(self.parts.password),
            autocommit=True,
        )

    def run(self, *queries):
        with self.connection.cursor() as cursor:
            for query in queries:
                cursor.execute(query)
            return cursor.fetchall()

    def open(self, table, **options):
        return RemoteReader(self.url, table, **options)

    def read(self, table, **options):
        reader = self.open(table, **options)
        return reader.columns, [row for batch in reader for row in batch]


@pytest.fixture(params=URLS)
def db(request):
    if not URLS[request.param]:
        pytest.skip(f"JUNK_{request.param.upper()}_URL is not set")
    server = Server(request.param)
    clean = "DROP DATABASE IF EXISTS junk_test"
    server.run(clean, "CREATE DATABASE junk_test CHARACTER SET latin1")
    yield server
    server.run(clean)
    server.connection.close()


def test_every_value_is_text_or_none(db):
    db.run(
        """CREATE TABLE junk_test.`My Users` (
            id int, `full name` text CHARACTER SET utf8mb4, city varchar(20), price decimal(10, 2),
            born date, at datetime(3), size float, kind enum('a', 'b'), data json,
            ok bit(1), many bit(40), raw varbinary(9), picture longblob, big bigint unsigned
        )""",
        """INSERT INTO junk_test.`My Users` VALUES
            (1, ' é😀 ', 'Köln', 1.50, '2020-01-02', '2020-01-02 03:04:05.678', 1.5, 'b', '{"x": 1}',
             1, 256, x'00ff', 'ab', 18446744073709551615),
            (2, '', '', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '', NULL, NULL)""",
    )
    columns, rows = db.read("junk_test.My Users")

    assert columns[:3] == ["id", "full name", "city"]
    assert rows[0] == [
        *("1", " é😀 ", "Köln", "1.50", "2020-01-02", "2020-01-02 03:04:05.678", "1.5", "b"),
        *('{"x": 1}', "1", "256", "\\x00ff", "\\x6162", "18446744073709551615"),
    ]
    # An empty text is not the same as NULL.
    assert rows[1] == ["2", "", "", *[None] * 8, "\\x", None, None]


@pytest.mark.parametrize("count", [0, 1, 9, 10, 11, 25])
def test_batches(db, count):
    db.run("CREATE TABLE junk_test.t (id int, name text)")
    if count:
        db.run(f"INSERT INTO junk_test.t VALUES {', '.join(['(1, 2)'] * count)}")
    reader = db.open("junk_test.t", batch_size=10)

    assert (reader.table, reader.columns) == ("junk_test.t", ["id", "name"])
    sizes = [len(batch) for batch in reader]
    assert sizes == [10] * (count // 10) + [count % 10] * (count % 10 > 0)
    assert list(reader) == []


@pytest.mark.parametrize("length", [250, 251, 65_535, 65_536, 16_777_210, 16_777_216, 17_000_000])
def test_long_values(db, length):
    """The length is written in another way for longer values, and 16 MB needs two packets."""
    db.run("CREATE TABLE junk_test.t (a longtext, b int)", "SET GLOBAL max_allowed_packet = 67108864")
    db.connection.ping()
    db.connection.close()
    db.connection.connect()
    db.run(f"INSERT INTO junk_test.t VALUES (REPEAT('x', {length}), 7)")
    [[text, number]] = db.read("junk_test.t")[1]
    assert (len(text), set(text), number) == (length, {"x"}, "7")


def test_all_batches_show_the_same_moment(db):
    db.run("CREATE TABLE junk_test.t (id int)")
    db.run(f"INSERT INTO junk_test.t VALUES {', '.join(['(1)'] * 5000)}")
    reader = db.open("junk_test.t", batch_size=1)
    next(reader)
    db.run("UPDATE junk_test.t SET id = 2")

    assert {row[0] for batch in reader for row in batch} == {"1"}


def test_the_connection_is_closed_after_the_last_row(db):
    db.run("CREATE TABLE junk_test.t (id int)", "INSERT INTO junk_test.t VALUES (1)")
    reader = db.open("junk_test.t")
    assert list(reader) == [[["1"]]]

    db.run("SET SESSION lock_wait_timeout = 3")
    db.run("DROP TABLE junk_test.t")  # would wait for an open transaction


@pytest.mark.parametrize("table", ["nope", "junk_test.t; DROP TABLE junk_test.t", "t`; DROP TABLE t; -- "])
def test_a_missing_table_and_sql_in_the_name(db, table):
    db.run("CREATE TABLE junk_test.t (id int)")
    with pytest.raises(ValueError, match="cannot read from the server"):
        db.open(table)
    assert db.read("junk_test.t") == (["id"], [])


def test_the_database_can_be_in_the_url(db):
    db.run("CREATE TABLE junk_test.t (id int)")
    url = db.parts._replace(path="/junk_test").geturl()
    assert RemoteReader(url, "t").columns == ["id"]
    with pytest.raises(ValueError, match="Unknown database"):
        RemoteReader(db.parts._replace(path="/nope").geturl(), "t")


def test_a_broken_connection_is_an_error(db):
    db.run("CREATE TABLE junk_test.t (a text)")
    db.run(f"INSERT INTO junk_test.t VALUES {', '.join(['(REPEAT(1, 60000))'] * 500)}")
    reader = db.open("junk_test.t", batch_size=1)
    next(reader)
    query = "SELECT id FROM information_schema.processlist WHERE info LIKE 'SELECT * FROM `junk_test`%'"
    for (number,) in db.run(query):
        db.run(f"KILL {number}")

    with pytest.raises(ConnectionError):
        list(reader)
    with pytest.raises(ConnectionError):  # it must never look like the end of the table
        next(reader)


def test_other_threads_can_run(db):
    db.run("CREATE TABLE junk_test.t (id int)", "INSERT INTO junk_test.t VALUES (1)")
    db.run("CREATE VIEW junk_test.slow AS SELECT id, SLEEP(0.5) AS s FROM junk_test.t")
    done = threading.Event()
    counts = []

    def count():
        number = 0
        while not done.wait(0.01):
            number += 1
        counts.append(number)

    thread = threading.Thread(target=count)
    thread.start()
    assert len(db.read("junk_test.slow")[1]) == 1
    done.set()
    thread.join()
    assert counts[0] > 10


LOGINS = [
    ("mysql", "IDENTIFIED WITH caching_sha2_password BY '{}'"),
    ("mysql", "IDENTIFIED WITH sha256_password BY '{}'"),
    ("mariadb", "IDENTIFIED VIA mysql_native_password USING PASSWORD('{}')"),
    ("mariadb", "IDENTIFIED VIA ed25519 USING PASSWORD('{}')"),
    ("mariadb", "IDENTIFIED VIA parsec USING PASSWORD('{}')"),
]


@pytest.mark.parametrize(("server", "method"), LOGINS)
@pytest.mark.parametrize("password", ["a@b/c?dé", ""])
def test_login_methods(db, server, method, password):
    if db.name != server:
        pytest.skip(f"only for {server}")
    for plugin in ("ed25519", "parsec"):
        if plugin in method:
            db.run(f"INSTALL PLUGIN IF NOT EXISTS {plugin} SONAME 'auth_{plugin}'")
    db.run("CREATE TABLE junk_test.t (id int)", "DROP USER IF EXISTS junk_user")
    db.run(f"CREATE USER junk_user {method.format(password)}")
    db.run("GRANT SELECT ON junk_test.* TO junk_user")
    try:
        # The server remembers the password of the first login, so the second is different.
        for _ in range(2):
            assert db.read("junk_test.t", user="junk_user", password=password) == (["id"], [])
        with pytest.raises(ValueError, match="Access denied") as raised:
            db.open("junk_test.t", user="junk_user", password="wrong-one")
        assert "wrong-one" not in str(raised.value)
        with pytest.raises(ValueError, match="denied"):
            db.open("mysql.user", user="junk_user", password=password)
    finally:
        db.run("DROP USER junk_user")
