"""The text of a SQL dump taken apart into rows, never run: `CREATE TABLE`, `INSERT …
VALUES` and `COPY … FROM stdin`, of MySQL, Postgres, SQLite and SQL Server.

Other statements that change rows are an issue (skipped); the rest hold nothing to
keep."""

import codecs
import re
from collections.abc import Generator, Iterable, Iterator
from dataclasses import dataclass, replace
from enum import StrEnum

from junk_reader import tables
from junk_reader.fields import Field
from junk_reader.headers import Names
from junk_reader.issues import MOST_CHARS, IssueKind, Note
from junk_reader.readers.sql.sql_types import bytes_to_text, is_printable, type_of

type Row = list[str | None]

BATCH_ROWS = 1_000  # of an INSERT, given at once
MOST_VALUES = 10_000  # of a row; the rest are kept as they are written, in one value
# Characters: a statement not whole yet is read for its rows each time this many came
READ_AHEAD = 1 << 20
# Characters of one row or statement that still can't be read: it is given up as at the
# dump's end, so a quote that never closes can't take in the whole dump.
MOST_WAITING = 1 << 23
# Lines waiting that are joined into one text: many short ones take more memory than
# their characters do.
JOINED_LINES = 1_000


class Dialect(StrEnum):
    """Whose dump it is. In MySQL's alone a backslash in a string is an escape."""

    MYSQL = "mysql"
    POSTGRES = "postgres"
    SQLITE = "sqlite"
    MSSQL = "mssql"


# What a line that starts a statement, or a comment, says of it: the first to say
# decides.
_SIGNS = {
    Dialect.POSTGRES: r"--\s*PostgreSQL database dump",
    Dialect.MYSQL: r"--\s*(?:MySQL|MariaDB) dump|--\s*phpMyAdmin|/\*!|SET\s+NAMES\b"
    r"|(?:CREATE|DROP|INSERT|REPLACE|LOCK|USE)\b[^`'\"(\[]*`",
    Dialect.SQLITE: r"PRAGMA\s|BEGIN\s+TRANSACTION\b"
    r"|(?:CREATE\s+TABLE|DELETE\s+FROM|INSERT\s+INTO)\s+[\"'\[]?sqlite_sequence\b",
    Dialect.MSSQL: r"GO\s*$|USE\s+\[|(?:INSERT|CREATE\s+TABLE)\s+(?:INTO\s+)?\["
    r"|SET\s+(?:ANSI_\w+|QUOTED_IDENTIFIER|IDENTITY_INSERT|NOCOUNT)\b",
}
_SIGN = {dialect: re.compile(sign, re.IGNORECASE) for dialect, sign in _SIGNS.items()}
# SQLite's: MySQL's has a "_"
_AUTOINCREMENT = re.compile(r"\bAUTOINCREMENT\b", re.IGNORECASE)

# Possessive, and a class takes a run: else the regex engine holds a state per character
_IDENTIFIER = r'(?:`(?:[^`]++|``)++`|"(?:[^"]++|"")++"|\[[^\]]++\]|[\w$]++)'
_QUALIFIED_NAME = rf"({_IDENTIFIER}(?:\s*\.\s*{_IDENTIFIER})*)"
_LAST_NAME = re.compile(rf"(?:{_IDENTIFIER}\s*\.\s*)*(.+)", re.DOTALL)
_QUOTED_NAME = r'`[^`]*`|"[^"]*"|\[[^\]]*\]'  # may hold a "," or a ")"
_COLUMN_LIST = rf"(?:\(((?:{_QUOTED_NAME}|[^)`\"\[]++)*+)\)\s*)?"
_COLUMN = re.compile(rf"(?:{_QUOTED_NAME}|[^,`\"\[]++)++")
_CREATE = re.compile(
    r"CREATE\s+(?:(?:GLOBAL|LOCAL|TEMPORARY|TEMP|UNLOGGED|FOREIGN)\s+)*TABLE\s+"
    rf"(?:IF\s+NOT\s+EXISTS\s+)?{_QUALIFIED_NAME}\s*\(",
    re.IGNORECASE,
)
_INSERT = re.compile(
    r"(?:INSERT|REPLACE)\s+(?:(?:LOW_PRIORITY|DELAYED|HIGH_PRIORITY|IGNORE)\s+)*"
    rf"(?:INTO\s+)?{_QUALIFIED_NAME}\s*{_COLUMN_LIST}"
    r"(?:OVERRIDING\s+(?:SYSTEM|USER)\s+VALUE\s+)?VALUES?\b\s*",
    re.IGNORECASE,
)
_COPY = re.compile(
    rf"COPY\s+{_QUALIFIED_NAME}\s*{_COLUMN_LIST}FROM\s+stdin", re.IGNORECASE
)
# Where a statement starts, also one in a comment that MySQL runs: /*!40101 SET NAMES
# utf8 */.
_SETS = r"(?:^|;)\s*(?:/\*!\d+\s+)?SET\s+"
_SET_NAMES = re.compile(rf"{_SETS}NAMES\s+'?(\w+)", re.IGNORECASE | re.MULTILINE)
_CHARSET = re.compile(r"DEFAULT\s+CHARSET\s*=\s*(\w+)", re.IGNORECASE)
_PG_ENCODING = re.compile(
    rf"{_SETS}client_encoding\s*=\s*'([\w-]+)'", re.IGNORECASE | re.MULTILINE
)
_PG_STRINGS = re.compile(
    r"standard_conforming_strings\s*(?:=|TO)\s*'?(\w+)", re.IGNORECASE
)
# A line of CREATE TABLE that is no column. KEY, INDEX and the like are names too in
# Postgres: they are an index only when columns in parentheses follow (`key varchar(50)`
# is a column).
_NOT_COLUMN = re.compile(
    r"(?:PRIMARY\s+KEY|UNIQUE|CONSTRAINT|FOREIGN\s+KEY|CHECK|LIKE|PERIOD\s+FOR)\b"
    r"|(?:KEY|INDEX|FULLTEXT|SPATIAL|EXCLUDE)\b\s*(?:(?:KEY|INDEX)\b\s*)?"
    rf"(?:{_IDENTIFIER}\s*)?(?:USING\s+\w+\s*)?\(\s*[^\s\d')]",
    re.IGNORECASE,
)


def _string_pattern(quote: str, escapes: bool) -> str:
    """A string in `quote`s, where a doubled quote is one quote; `escapes`: a backslash
    escapes the character after it."""
    inside = rf"[^{quote}\\]+|\\." if escapes else f"[^{quote}]+"
    return f"{quote}((?:{inside}|{quote}{quote})*+){quote}"


_QUOTES = "'\""
_STRINGS = {
    (quote, escapes): re.compile(_string_pattern(quote, escapes), re.DOTALL)
    for quote in _QUOTES
    for escapes in (True, False)
}
# What a "," or a ";" doesn't count in: strings, quoted names and comments.
_OPENING = r"(?:(?<!\w)|(?<=\b[bBxXnNeE]))['\"`]|(?<!\S)(?:--|#\s)|/\*"
_PASSED_OVER = {
    escapes: re.compile(
        f"{_string_pattern("'", escapes)}|{_string_pattern('"', escapes)}"
        r"|`[^`]*`|(?:--|#)[^\r\n]*|/\*.*?\*/",
        re.DOTALL,
    )
    for escapes in (True, False)
}
_PART_MARK = re.compile(rf"[,()\[\];]|{_OPENING}")
_STATEMENT_MARK = re.compile(rf";|{_OPENING}")
# /*!40101 … */ is run by MySQL
_COMMENT = r"/\*(?!!).*?\*/|(?:--|#)[^\r\n]*(?:\r\n?|\n|$)"
_GAP = re.compile(rf"(?:\s+|{_COMMENT})*+", re.DOTALL)
_STATEMENT_GAP = re.compile(rf"(?:[\s;]+|{_COMMENT})*+", re.DOTALL)
# _binary'…', _utf8mb4'…', X'…', E'…', N'…', and _binary 0x…
_PREFIX = re.compile(r"(_\w+)\s*(?='|0x)|([xXeEnN])(?=')")
_WORD = re.compile(r"[^\s,;()\[\]]+")  # a number, NULL, or a text without quotes
_AFTER_STRING = re.compile(r"::|COLLATE\b", re.IGNORECASE)  # '2020-01-01'::date
# 'a' || 'b': an expression, kept as it is written.
_OPERATOR = re.compile(r"\|\||[+-]\s*INTERVAL\b|AT\s+TIME\s+ZONE\b", re.IGNORECASE)
_CAST = re.compile(
    r"(NULL|TRUE|FALSE|[-+]?\d[\d.eE+-]*)\s*::\s*[a-z_\"].*", re.IGNORECASE | re.DOTALL
)
# The quote that ends a value with one inside that isn't escaped: 'O'Brien'.
_CLOSING_QUOTE = {quote: re.compile(rf"{quote}(?=\s*[,)])") for quote in _QUOTES}
_NAME = re.compile(_IDENTIFIER)
_PRIMARY_KEY = re.compile(
    rf"(?:CONSTRAINT\s+{_IDENTIFIER}\s+)?PRIMARY\s+KEY\b[^(]*\((.*)\)",
    re.IGNORECASE | re.DOTALL,
)
_USE = re.compile(rf"USE\s+({_IDENTIFIER})\s*\Z", re.IGNORECASE)
_CHANGES = re.compile(
    r"(?:INSERT|REPLACE|UPDATE|DELETE|MERGE|LOAD\s+DATA|BULK\s+INSERT|COPY|WITH)\b",
    re.IGNORECASE,
)
# The table of a statement that changes rows
_CHANGED = re.compile(
    r"(?:UPDATE(?:\s+(?:LOW_PRIORITY|IGNORE|ONLY))*|DELETE\s+(?:(?:LOW_PRIORITY|QUICK"
    r"|IGNORE)\s+)*FROM(?:\s+ONLY)?|(?:MERGE|INSERT|REPLACE)(?:\s+INTO)?|COPY"
    r"|BULK\s+INSERT|LOAD\s+DATA\b[^;]*?\bINTO\s+TABLE)"
    rf"\s+{_QUALIFIED_NAME}",
    re.IGNORECASE,
)
_SQLITE_OWN = re.compile(r"DELETE\s+FROM\s+[\"'\[]?sqlite_sequence\b", re.IGNORECASE)
# What may follow a column's type in a CREATE TABLE
_AFTER_TYPE = re.compile(
    r"\b(?:NOT\s+NULL|NULL|DEFAULT|PRIMARY|UNIQUE|REFERENCES|CHECK|CONSTRAINT|COLLATE"
    r"|CHARACTER\s+SET|CHARSET|COMMENT|GENERATED|AS|AUTO_INCREMENT|AUTOINCREMENT|IDENTITY"
    r"|ON\s+UPDATE|KEY|INVISIBLE|VISIBLE|SPARSE|ROWGUIDCOL|ENCODE|STORAGE)\b",
    re.IGNORECASE,
)
_AFTER_ROWS = re.compile(r";|/\*|[^\W\d]")
_ROWS_CLAUSE = re.compile(r"(?:ON|AS|RETURNING)\b", re.IGNORECASE)  # ON CONFLICT
_NEXT_ROW = re.compile(r"\)\s*,\s*(?=\()")
_NEXT_STATEMENT = re.compile(
    r"[\r\n](?=[ \t]*(?:INSERT|REPLACE|COPY|CREATE)\s)", re.IGNORECASE
)
_NEXT_CREATE = re.compile(r"[ \t]*CREATE\s", re.IGNORECASE)
# A statement that may hold lines that start others: a function's body
_HOLDS_STATEMENTS = re.compile(
    r"(?:CREATE|ALTER)\s+(?:OR\s+(?:REPLACE|ALTER)\s+)?(?:DEFINER\s*=\s*\S+\s+)?"
    r"(?:PROC|PROCEDURE|FUNCTION|TRIGGER|RULE|EVENT|VIEW)\b|(?:DO|BEGIN|DECLARE|IF)\b",
    re.IGNORECASE,
)
_LINE_END = re.compile(r"\r\n?|\n")  # as the lines are read
_GO_LINE = re.compile(r"^\s*GO\b", re.IGNORECASE | re.MULTILINE)
# In a row, also the line that starts the next statement: a row still open there never
# ends, and looking on to the dump's end for each such row would be slow.
_ROW_PART_MARK = re.compile(
    f"{_PART_MARK.pattern}|{_NEXT_STATEMENT.pattern}", re.IGNORECASE
)
_MYSQL_ESCAPES = {
    "0": "\x00",
    "b": "\b",
    "n": "\n",
    "r": "\r",
    "t": "\t",
    "Z": "\x1a",
    "\\": "\\",
    "'": "'",
    '"': '"',
    "%": "\\%",
    "_": "\\_",
}
_ESCAPED = {quote: re.compile(rf"\\(.)|{quote}{quote}", re.DOTALL) for quote in _QUOTES}
_COPY_ESCAPE = re.compile(r"\\(N|\\|t|n|r|b|f|v|[0-7]{1,3}|x[0-9a-fA-F]{1,2})")
_COPY_ESCAPES = {
    "\\": "\\",
    "t": "\t",
    "n": "\n",
    "r": "\r",
    "b": "\b",
    "f": "\f",
    "v": "\v",
    "N": "\\N",
}
# SQL Server ends a batch with a line that says GO, and no statement needs a ";" there:
# one ends where the next line starts another. A procedure's own statements go on to the
# GO.
_GO = re.compile(r"\s*GO(?:\s+\d+)?\s*$", re.IGNORECASE)
_STARTS = re.compile(
    r"\s*(?:ALTER|BEGIN|COMMIT|CREATE|DECLARE|DELETE|DROP|EXEC|EXECUTE|GRANT|IF|INSERT|MERGE"
    r"|PRINT|SET|TRUNCATE|UPDATE|USE)\b",
    re.IGNORECASE,
)
_ROUTINE = re.compile(
    r"\s*(?:CREATE|ALTER)\s+(?:OR\s+ALTER\s+)?(?:PROC|PROCEDURE|FUNCTION|TRIGGER|VIEW)\b",
    re.IGNORECASE,
)
# MySQL's client ends statements with another mark after it, in the dumps of routines
_DELIMITER = re.compile(r"\s*DELIMITER\s+(\S+)", re.IGNORECASE)
_UNTIL_GO = "\nGO"  # what a routine waits for: no line holds it, so only _GO ends one
# How sqlite3's .dump writes a line break in a string: replace('a\nb','\n',char(10)),
# around another for "\r"; since 3.50, unistr('a\u000ab').
_SQLITE_REPLACE = re.compile(
    r"(?:replace\()++'((?:[^']|'')*+)'((?:,'[^']+',char\(\d+\)\))++)", re.IGNORECASE
)
_SQLITE_REPLACED = re.compile(r",'([^']+)',char\((\d+)\)\)", re.IGNORECASE)
_SQLITE_UNISTR = re.compile(r"unistr\('((?:[^']|'')*+)'\)", re.IGNORECASE)
_UNISTR_ESCAPE = re.compile(
    r"\\(?:(\\)|u?([0-9a-f]{4})|\+([0-9a-f]{6})|U([0-9a-f]{8}))", re.IGNORECASE
)
# By their Python names, where those are others.
_MYSQL_CHARSETS = {
    "utf8mb4": "utf-8",
    "utf8mb3": "utf-8",
    "latin1": "cp1252",
    "latin5": "cp1254",
    "greek": "iso8859-7",
    "hebrew": "iso8859-8",
    "koi8r": "koi8-r",
    "koi8u": "koi8-u",
    "sjis": "cp932",
    "ujis": "euc-jp",
    "euckr": "euc-kr",
}
_PG_CHARSETS = {
    "win": "cp1251",
    "win866": "cp866",
    "win874": "cp874",
    **{f"win{page}": f"cp{page}" for page in range(1250, 1259)},
    "latin5": "iso8859-9",
    "koi8r": "koi8-r",
    "koi8u": "koi8-u",
    "euc_cn": "gb2312",
}


def unquote(name: str) -> str:
    """The last part of a name, out of its quotes: users for `shop`.`users`."""
    found = _LAST_NAME.match(name.strip())
    last = found.group(1) if found else name
    closing = {"`": "`", '"': '"', "[": "]"}.get(last[:1])
    if closing is None or len(last) < 2 or last[-1] != closing:
        return last
    return last[1:-1].replace(closing * 2, closing)


def _field(name: str, rest: str) -> Field:
    """A column of a CREATE TABLE, whose definition after its name is `rest`."""
    rest = re.sub(r"/\*.*?\*/|--[^\r\n]*", " ", rest, flags=re.DOTALL)
    found = _AFTER_TYPE.search(rest)
    remote = " ".join(rest[: found.start() if found else None].split())
    plain = remote.replace("[", "").replace("]", "")
    if not remote.endswith("[]"):
        remote = plain  # SQL Server's [nvarchar](50)
    is_key = bool(re.search(r"\bPRIMARY\s+KEY\b", rest, re.IGNORECASE))
    return Field(
        name=name,
        type=type_of(remote),
        remote_type=remote or "text",
        nullable=not (is_key or re.search(r"\bNOT\s+NULL\b", rest, re.IGNORECASE)),
        primary_key=is_key,
    )


def _key_names(columns: str) -> Generator[str]:
    """Of a PRIMARY KEY: [Id] ASC, `name`(10)."""
    for column in _COLUMN.findall(columns):
        if name := _NAME.match(column.strip()):
            yield unquote(name.group(0)).lower()


def _as_key(field: Field) -> Field:
    return replace(field, primary_key=True, nullable=False)


def declared_encoding(start: bytes) -> str | None:
    """The encoding the start of a dump says it is in, by its Python name: of its text
    (SET NAMES, client_encoding), or else of its tables (DEFAULT CHARSET)."""
    text = start.decode("latin-1")
    found, names = _PG_ENCODING.search(text), _PG_CHARSETS
    if found is None:
        found = _SET_NAMES.search(text) or _CHARSET.search(text)
        names = _MYSQL_CHARSETS
    if found is None:
        return None
    name = found.group(1).lower()
    try:
        name = codecs.lookup(names.get(name, name)).name
    except LookupError:  # SQL_ASCII, binary
        return None
    # MySQL's latin1 is also what a dump says when nobody chose: it may be any other
    return None if name == "cp1252" else name


def columns_of(text: str) -> list[str]:
    return [unquote(column) for column in _COLUMN.findall(text) if column.strip()]


def _unescaped(escape: re.Match[str]) -> str:
    """A backslash escape, or a doubled quote: both in one pass, so neither undoes the
    other."""
    char = escape.group(1)
    return escape.group(0)[0] if char is None else _MYSQL_ESCAPES.get(char, char)


def _copy_unescaped(escape: re.Match[str]) -> str:
    code = escape.group(1)
    if code in _COPY_ESCAPES:
        return _COPY_ESCAPES[code]
    return chr(int(code[1:], 16) if code[0] == "x" else int(code, 8))


def _unistr_unescaped(escape: re.Match[str]) -> str:
    code = escape.group(escape.lastindex or 0)
    return code if code == "\\" else chr(int(code, 16))


def _sqlite_string(text: str, position: int) -> tuple[str, int] | None:
    """The string that a call of replace() or unistr() at `position` makes, and where it
    ends."""
    if call := _SQLITE_UNISTR.match(text, position):
        written = call.group(1).replace("''", "'")
        return _UNISTR_ESCAPE.sub(_unistr_unescaped, written), call.end()
    if call := _SQLITE_REPLACE.match(text, position):
        value = call.group(1).replace("''", "'")
        for mark, code in _SQLITE_REPLACED.findall(call.group(2)):
            value = value.replace(mark, chr(int(code)))
        return value, call.end()
    return None


def _unquoted(written: str) -> str | None:
    """A value that is no string: None for NULL, a number without its cast
    (1::bigint)."""
    if cast := _CAST.fullmatch(written):
        written = cast.group(1)
    return None if written.upper() == "NULL" else written


def _lines(text: str, first: int, start: int = 0) -> Generator[tuple[int, str]]:
    """The lines of `text` from `start`, each with its end, numbered from `first`."""
    while start < len(text):
        end = _line_end(text, start)
        yield first, text[start:end]
        first, start = first + 1, end


def _line_end(text: str, start: int) -> int:
    """After the end of the line at `start`."""
    found = _LINE_END.search(text, start)
    return found.end() if found else len(text)


def _breaks(text: str, start: int = 0, end: int | None = None) -> int:
    """The line ends in `text` from `start` to `end`, as the lines are read."""
    return (
        text.count("\n", start, end)
        + text.count("\r", start, end)
        - text.count("\r\n", start, end)
    )


def _first_line(number: int, text: str) -> int:
    """Of `text`, whose last line is line `number`."""
    return number - _breaks(text) + text.endswith(("\n", "\r"))


class _Unfinished(Exception):
    """What is read goes on in a line to come: the next one with `until` in it."""

    def __init__(self, until: str) -> None:
        self.until = until


class _Broken(Exception):
    """A row that can't be read: its INSERT's `;` is at `end`. `never_ends`: it is
    still open where the next statement starts, at `end`."""

    def __init__(self, end: int, *, never_ends: bool = False) -> None:
        self.end = end
        self.never_ends = never_ends


class _NeverEnds(Exception):
    """A row from `start` still open where the next statement starts, or where the
    INSERT's next row does when `in_rows`, at `end`."""

    def __init__(self, start: int, end: int, *, in_rows: bool) -> None:
        self.start, self.end, self.in_rows = start, end, in_rows


class _Ahead:
    """The first match of a pattern at or after a place in one text, which is searched
    again only once that place has passed it: each broken row of a long INSERT would
    otherwise search on to its end."""

    def __init__(self, pattern: re.Pattern[str]) -> None:
        self._pattern = pattern
        self._text: str | None = None
        self._at = 0
        self._found: re.Match[str] | None = None

    def search(self, text: str, position: int) -> re.Match[str] | None:
        found = self._found
        if (
            text is not self._text
            or position < self._at
            or (found is not None and found.start() < position)
        ):
            found = self._pattern.search(text, position)
            self._text, self._at, self._found = text, position, found
        return found

    def forget(self) -> None:
        self._text = self._found = None


@dataclass(frozen=True, slots=True)
class Created:
    """A table and its columns, by a CREATE TABLE."""

    table: str
    line: int
    fields: list[Field]


@dataclass(frozen=True, slots=True)
class Rows:
    """Rows of an INSERT, or the one of a line of a COPY."""

    table: str  # with its schema or database, when the dump names it: "public.users"
    columns: list[str]
    line: int  # where the statement starts, or the COPY's line
    # With more or fewer values than columns, when the dump has them so
    values: list[Row]


class SqlParser:
    """Takes a dump's text apart into Rows. What can't be read is an issue, with its
    text, and reading goes on after it."""

    def __init__(self, encoding: str, note: Note) -> None:
        self.encoding = encoding
        self._note = note
        # None: nothing has told yet; read as MySQL's
        self.dialect: Dialect | None = None
        self.table: str | None = None  # of the statement being read, for its issues
        self.backslash = True  # whether one in a string is an escape
        # Each table's columns, as CREATE TABLE gave them
        self.columns: dict[str, list[str]] = {}
        self._qualified: dict[str, list[str]] = {}  # the same, by public.users
        self._created: list[Created] = []  # not given yet
        self._database = ""  # of the last USE: a dump may have several
        self._delimiter = ";"  # what ends a statement, as DELIMITER said
        self._copying: tuple[str, list[str]] | None = None  # a COPY's table, columns
        self._unique: tuple[list[str], list[str]] = ([], [])  # the last names made so
        self._line = 0  # of the statement being read
        # Lines of a statement that isn't whole yet, the line it starts on, and what the
        # next line worth a try has in it.
        self._pending: list[str] = []
        self._start = 0
        self._until = ";"
        self._size = 0  # characters in _pending
        self._joined = 0  # of _pending: those that are joined lines
        self._due = False  # a line had _until in it since the last try
        self._floor = 0  # what has to wait before a try, after one that read nothing
        self._stuck = False  # the last try read none of what waits
        self._ahead = READ_AHEAD  # what may wait before a try without _until
        self._cut = False  # the text read may go on: decide nothing by where it ends
        self._fed = 0  # characters given to read
        self._give_up_at = 0  # of _fed: giving up again needs as many more
        self._closing = {quote: _Ahead(_CLOSING_QUOTE[quote]) for quote in _QUOTES}
        self._next_statement = _Ahead(_NEXT_STATEMENT)
        self._again = False  # lines were read again, at the dump's end
        # Of the last CREATE TABLE: its columns past MAX_COLUMNS, where they begin and end
        self._past_columns = (0, 0, 0)

    # Whose dump it is -----------------------------------------------------------------

    def _decide(self, dialect: Dialect) -> None:
        self.dialect, self.backslash = dialect, dialect is Dialect.MYSQL

    def _look(self, line: str) -> None:
        """Decide by a line that starts a statement or a comment, when it says."""
        for dialect, sign in _SIGN.items():
            if sign.match(line):
                self._decide(dialect)
                return

    # Statements -----------------------------------------------------------------------

    def statements(self, lines: Iterable[str]) -> Generator[Rows | Created]:
        """Each table, the rows of each INSERT, and of each line of each COPY."""
        for found in self._statements(lines):
            yield from self._take_created()
            yield found
        yield from self._take_created()

    def _take_created(self) -> list[Created]:
        created, self._created = self._created, []
        return created

    def _statements(self, lines: Iterable[str]) -> Generator[Rows]:
        numbered: Iterator[tuple[int, str]] = enumerate(lines, 1)
        number = 0
        while True:
            for number, line in numbered:
                self._fed += len(line)
                yield from self._read_line(number, line)
            # The last one may have no ";", and lines read again leave one too
            self._again = True
            while self._again:
                self._again = False
                yield from self._read_pending(number)
            rest = self._given_up(number)
            if not rest:
                return
            numbered = _lines(rest, _first_line(number, rest))

    def _read_line(self, number: int, line: str) -> Generator[Rows]:
        if self._copying is not None:
            if line.rstrip("\r\n") == "\\.":
                self._copying = None
            else:
                yield self._placed(*self._copying, [self.copy_row(line)], number)
            return
        if self._pending and self._ends_before(line) and self._size >= self._floor:
            yield from self._read_unended(number - 1)
        if not self._pending:
            stripped = line.lstrip()
            if self.dialect is None:
                self._look(stripped)
            if not stripped or stripped.startswith(("--", "#")) or _GO.match(line):
                return
            if stripped.startswith("\\"):  # psql's \connect or \restrict, no ";"
                return
            if delimiter := _DELIMITER.match(line):
                self._delimiter = delimiter.group(1)
                return
            routine = self.dialect is Dialect.MSSQL and _ROUTINE.match(line)
            self._start = number
            self._until = _UNTIL_GO if routine else self._delimiter
        self._pending.append(line)
        self._size += len(line)
        if len(self._pending) - self._joined >= JOINED_LINES:
            self._pending[self._joined :] = ["".join(self._pending[self._joined :])]
            self._joined += 1
        self._due = self._due or self._until in line
        if self._size >= self._floor:
            if self._due:
                yield from self._read_pending(number)
            elif self._size >= self._ahead:
                yield from self._read_pending(number, cut=True)
        is_stuck = self._stuck and self._size >= MOST_WAITING
        if is_stuck and self._fed >= self._give_up_at:
            self._give_up_at = self._fed + MOST_WAITING
            yield from self._read_again(self._given_up(number), number)

    def _ends_before(self, line: str) -> bool:
        """Whether `line` may end the statement before it, which has no ";" (SQL
        Server's)."""
        if self.dialect in (Dialect.MYSQL, Dialect.POSTGRES) or self._until not in (
            ";",
            _UNTIL_GO,
        ):
            return False  # what it waits for is the end of a string or a comment
        if _GO.match(line):
            if self.dialect is None:
                self._decide(Dialect.MSSQL)
            return True
        starts = (
            self.dialect is Dialect.MSSQL and self._until == ";" and _STARTS.match(line)
        )
        return bool(starts)

    def _read_unended(self, number: int) -> Generator[Rows]:
        """The statement waiting, whose last line is `number`, if it is whole without a
        ";"."""
        yield from self._read_pending(number)
        if not self._pending or self._until != ";":
            return
        text = "".join(self._pending)
        if insert := _INSERT.match(text):
            if insert.end() < len(text):
                return  # in the middle of a row
        else:
            create = _CREATE.match(text)
            if create and not self._created_fields(text, create.end()):
                return  # in the middle of its columns
            self._line = self._start
            self._read_other(text)
        self._take()

    def _take(self) -> str:
        """The text waiting, which waits no more."""
        text, self._pending = "".join(self._pending), []
        self._size = self._floor = self._joined = 0
        self._stuck = False
        self._due, self._ahead = False, READ_AHEAD
        return text

    def _read_pending(self, number: int, *, cut: bool = False) -> Generator[Rows]:
        """Each statement of the lines waiting, the last of them line `number`. One not
        whole yet waits for more, the rows read of it already given. `cut`: more of the
        last statement may come."""
        self._cut = cut
        try:
            yield from self._read_text(number)
        finally:  # what was searched ahead holds the text
            self._cut = False
            for ahead in (*self._closing.values(), self._next_statement):
                ahead.forget()

    def _read_text(self, number: int) -> Generator[Rows]:
        text = self._take()
        if text and self._until in (_UNTIL_GO, self._delimiter) and self._until != ";":
            # A routine, read whole. An INSERT ends at the mark, not at a ";" in it
            self._line, until, body = self._start, self._until, text.rstrip()
            if self._cut:
                self._wait(text, until, len(text))
                return
            if not (_INSERT.match(body) and body.endswith(until)):
                self._read_other(text)
                return
            text = body.removesuffix(until) + ";"
        position = read = 0
        # Counted from the last one: rows read before may have been taken out of the
        # text.
        line = _first_line(number, text)
        self._line = self._start
        while True:
            try:
                position = self._past_gap(text, position, _STATEMENT_GAP)
                if position == len(text):
                    return
                line += _breaks(text, read, position)
                read = position
                if position:
                    self._line = line
                if match := _INSERT.match(text, position):
                    done = yield from self._inserted(text, match, number, line)
                    if done is None:
                        return
                    position, until = done
                    if until:
                        unread = match.start() == 0 and position == match.end()
                        rest = text if unread else match.group(0) + text[position:]
                        self._wait(rest, until, len(text))
                        return
                elif match := _COPY.match(text, position):
                    self._copying = self._named(match)
                    self._decide(Dialect.POSTGRES)
                    # More than its own line when a quote that never closed had taken it
                    # in
                    end = _line_end(text, match.end())
                    first = self._line + _breaks(text, position, end)
                    for at, each in _lines(text, first, end):
                        yield from self._read_line(at, each)
                    return
                else:
                    position = self._end_of_statement(text, position)
                    if following := self._swallowed(text, read, position):
                        # A line without its ";" before it: the rows are not lost
                        why = "a statement without its end"
                        self._dropped(why, self._line, text, read, following)
                        position = following
                        continue
                    self._read_other(text[read:position])
            except _Unfinished as unfinished:
                # A comment that isn't whole, or a statement.
                self._line = (
                    line + _breaks(text, read, position) if position else self._start
                )
                self._wait(text[position:], unfinished.until, len(text))
                return

    def _inserted(
        self, text: str, insert: re.Match[str], number: int, line: int
    ) -> Generator[Rows, None, tuple[int, str] | None]:
        """The rows of `insert`, which starts on line `line` of `text`, and where
        reading them stopped and what it waits for there. None when the lines after a
        row that never ends were read again."""
        self.table = self._full_name(insert.group(1))
        table, names = self._named(insert)
        begin = at = insert.end()
        while True:
            try:
                return (yield from self._rows(text, begin, table, names))
            except _NeverEnds as never:
                # As _given_up does at the dump's end: the rows before it, then it
                why = "a row starts here and never ends"
                self._dropped(why, self._line, text, never.start, never.end)
                head = insert.group(0) if never.in_rows else ""
                following = text[never.end : _line_end(text, never.end)]
                if self._reads_lines(head + following):
                    yield from self._read_again(head + text[never.end :], number)
                    return None
                if not never.in_rows:
                    return never.end, ""
                # Its next row on, as an INSERT of its own, numbered as _statements would
                line += _breaks(text, at, never.end)
                at = begin = never.end
                self._line = line - _breaks(head)

    def _read_again(self, rest: str, number: int) -> Generator[Rows]:
        """The lines of `rest`, which ends with line `number`, as _statements reads
        those after what never ended."""
        self._again = True
        for at, line in _lines(rest, _first_line(number, rest)):
            yield from self._read_line(at, line)

    def _reads_lines(self, rest: str) -> bool:
        """Whether the lines of `rest`, after a row that never ends, are read as lines:
        SQL Server's, where a line that starts a statement ends the one before. Its
        first line tells the dialect, as when it is read again at the dump's end."""
        if self.dialect is None:
            self._look(rest[: _line_end(rest, 0)].lstrip())
        return self.dialect is Dialect.MSSQL

    def _wait(self, text: str, until: str, read: int) -> None:
        """`text` waits for a line with `until`. `read`: the length of the text it is
        the rest of; none of that was read when `text` is as long."""
        self._pending, self._start, self._until = [text], self._line, until
        self._size, self._due, self._ahead = len(text), False, len(text) + READ_AHEAD
        self._joined, self._stuck = 1, len(text) >= read
        # Each try reads it all again: tries as it grows by a part of itself take a time
        # that grows with it, not with its square. Doubling makes fewer copies of it
        more = len(text) if len(text) >= MOST_WAITING // 8 else len(text) // 8
        self._floor = len(text) + more if self._stuck and not self._cut else 0

    def _given_up(self, number: int) -> str:
        """At the dump's end, or once MOST_WAITING characters can't be read, what never
        ended is an issue. The text after it, from the next row or statement on, to be
        read again: a quote never closed had taken it all in. `number`: the last line
        read."""
        text, self._line = self._take(), self._start
        if not text:
            return ""
        insert = _INSERT.match(text)
        if insert is None:
            return self._never_ended(text, number)
        self.table = self._full_name(insert.group(1))
        begin = insert.end()
        if begin == len(text) or _ROWS_CLAUSE.match(text, begin):
            return ""  # every row was read: only its ";" is missing
        row, following = (
            _NEXT_ROW.search(text, begin),
            _NEXT_STATEMENT.search(text, begin),
        )
        ends = [match.end() for match in (row, following) if match]
        end = min(ends, default=len(text))
        self._dropped("a row starts here and never ends", self._line, text, begin, end)
        in_the_insert = row is not None and row.end() == end
        return (insert.group(0) if in_the_insert else "") + text[end:]

    def _never_ended(self, text: str, number: int) -> str:
        """Statements that never end, each read to where the next one starts. The text
        after them, to be read again.

        A CREATE that follows is read here and not by reading all the rest again,
        which for many of them takes a time that grows with their count squared. That
        is only where reading the rest again would come to the same: it has no ";" or
        GO, the CREATE starts outside its strings and comments, and the dialect stays.
        """
        spans = self._spans(text)
        dialect = (self.dialect, self.backslash)
        breaks = number - _first_line(number, text)
        start = seen = inside = 0
        while True:
            following = _NEXT_STATEMENT.search(text, start)
            end = following.end() if following else len(text)
            self._read_other(text[start:end])
            if spans is None or end == len(text) or not _NEXT_CREATE.match(text, end):
                return text[end:]
            while inside < len(spans) and spans[inside][1] < end:
                inside += 1
            if inside < len(spans) and spans[inside][0] < end:
                return text[end:]  # read again from in a string, as _statements does
            # Its first line, as _statements would number it
            seen += _breaks(text, start, end)
            self._line = number - breaks + seen
            if self.dialect is None:
                self._look(text[end : _line_end(text, end)].lstrip())
            if (self.dialect, self.backslash) != dialect:
                return text[end:]
            start = self._past_gap(text, end, _STATEMENT_GAP)

    def _spans(self, text: str) -> list[tuple[int, int]] | None:
        """Where the strings, quoted names and comments of `text` start and end, when
        it has no ";" or GO, all of them close, and no line of it is read as a COPY's;
        None otherwise."""
        if self.dialect is Dialect.MSSQL or self._copying is not None or ";" in text:
            return None
        if self.dialect in (None, Dialect.SQLITE) and _GO_LINE.search(text):
            return None
        spans: list[tuple[int, int]] = []
        position = 0
        while mark := _STATEMENT_MARK.search(text, position):
            try:
                position = self._past(text, mark.start())
            except _Unfinished:
                return None
            spans.append((mark.start(), position))
        return spans

    def _swallowed(self, text: str, start: int, end: int) -> int | None:
        """Where an INSERT, COPY or CREATE starts a line of the statement from `start`
        to `end`, outside its strings and comments: one that holds no others."""
        following = _NEXT_STATEMENT.search(text, start, end)
        if following is None or _HOLDS_STATEMENTS.match(text, start):
            return None
        position = start
        while mark := _STATEMENT_MARK.search(text, position, following.start()):
            if mark.group(0) == ";":
                return None
            try:
                position = self._past(text, mark.start())
            except _Unfinished:
                return None
        return following.end() if position <= following.start() else None

    def _read_other(self, statement: str) -> None:
        """A statement with no rows: what it tells of those to come, or an issue."""
        head, self.table = statement[:300], None
        if match := _CREATE.match(statement):
            table = self.table = self._full_name(match.group(1))
            fields = self._created_fields(statement, match.end())
            names = self._made_unique([field.name for field in fields])
            fields = [
                replace(field, name=name)
                for field, name in zip(fields, names, strict=True)
            ]
            self._qualified[table] = self.columns[unquote(match.group(1))] = names
            self._created.append(Created(table, self._line, fields))
            count, first, end = self._past_columns
            if count:
                most = tables.MAX_COLUMNS
                fix = f"{count} columns past {most:,} columns: their values go to extra"
                self._note(IssueKind.HEADER, self._line, fix, statement[first:end], [])
            if self.dialect is None and _AUTOINCREMENT.search(statement):
                self._decide(Dialect.SQLITE)
        elif match := _USE.match(statement):
            self._database = unquote(match.group(1))
        elif _SET_NAMES.search(head):
            return  # declared_encoding
        elif _PG_ENCODING.search(head):
            self._decide(Dialect.POSTGRES)
        elif match := _PG_STRINGS.search(head):
            self._decide(Dialect.POSTGRES)
            self.backslash = match.group(1).lower() == "off"
        elif match := _INSERT.match(statement):
            self.table = self._full_name(match.group(1))
            self._dropped("rows that can't be read", self._line, statement)
        elif _CHANGES.match(statement) and not _SQLITE_OWN.match(statement):
            if changed := _CHANGED.match(head):
                self.table = self._full_name(changed.group(1))
            fix = "never run, so what it changes is not in the rows"
            self._note(IssueKind.SKIPPED, self._line, fix, statement, None)

    def _created_fields(self, text: str, position: int) -> list[Field]:
        """The columns of a CREATE TABLE, from after its "(". None of them when it can't
        be read to its end: values under column_1, column_2 are better than a wrong
        name."""
        fields: list[Field] = []
        keys: set[str] = set()
        self._past_columns = (0, 0, 0)
        try:
            while True:
                begin = self._past_gap(text, position)
                end = self._end_of_part(text, begin, in_row=False)
                match = _NAME.match(text, begin, end)
                if key := _PRIMARY_KEY.match(text, begin, end):
                    keys.update(_key_names(key.group(1)))
                elif match and not _NOT_COLUMN.match(text, begin):
                    if len(fields) < tables.MAX_COLUMNS:
                        name = unquote(match.group(0))
                        fields.append(_field(name, text[match.end() : end]))
                    else:  # only counted: millions would fill the memory
                        count, first, _ = self._past_columns
                        self._past_columns = (count + 1, first or begin, end)
                if text[end] == ")":
                    return [
                        _as_key(field) if field.name.lower() in keys else field
                        for field in fields
                    ]
                position = end + 1
        except (_Unfinished, _Broken):
            return []

    def _dropped(
        self, why: str, line: int, text: str, start: int = 0, end: int | None = None
    ) -> None:
        """`text` from `start` to `end`, as much of it as an issue keeps."""
        end = start + MOST_CHARS if end is None else min(end, start + MOST_CHARS)
        self._note(IssueKind.BROKEN, line, f"dropped: {why}", text[start:end], None)

    def _full_name(self, name: str) -> str:
        """A name with its schema or database, however it is quoted: public.users."""
        parts = [unquote(part) for part in re.findall(_IDENTIFIER, name)]
        # In MySQL the first of two names is the database, in SQL Server the schema
        most = 2 if self.dialect is Dialect.MSSQL else 1
        if self._database and len(parts) <= most and parts[0] != self._database:
            parts.insert(0, self._database)
        return ".".join(parts)

    # Where rows go --------------------------------------------------------------------

    def _named(self, match: re.Match[str]) -> tuple[str, list[str]]:
        """The table of an INSERT or a COPY, and the columns it lists or CREATE TABLE
        gave."""
        table = self._full_name(match.group(1))
        created = self._qualified.get(table) or self.columns.get(
            unquote(match.group(1)), []
        )
        # An INSERT may write them in another case than the CREATE TABLE
        by_lower = {name.lower(): name for name in created}
        listed = [
            name if name in created else by_lower.get(name.lower(), name)
            for name in columns_of(match.group(2) or "")
        ]
        return table, self._made_unique(listed) if listed else created

    def _made_unique(self, names: list[str]) -> list[str]:
        """Names given twice made unique, each an issue: a row keeps both values."""
        if len(set(names)) == len(names):
            return names
        if self._unique[0] == names:  # the same INSERT read again, or the next one
            return self._unique[1]
        taken, unique = Names(), []
        for name in names:
            unique.append(free := taken.free(name))
            if free != name:
                fix = f"one more column {name}, now {free}"
                self._note(IssueKind.HEADER, self._line, fix, name, ())
        self._unique = (names, unique)
        return unique

    def _placed(self, table: str, names: list[str], rows: list[Row], line: int) -> Rows:
        if not names:  # nothing names them: numbered, as many as the widest row has
            made_up = [f"column_{i + 1}" for i in range(max(1, *map(len, rows)))]
            names = self._qualified[table] = self._qualified.get(table) or made_up
        return Rows(table, names, line, rows)

    # The rows of an INSERT ------------------------------------------------------------

    def _rows(
        self, text: str, position: int, table: str, names: list[str]
    ) -> Generator[Rows, None, tuple[int, str]]:
        """The rows `(…), (…)` from `position`, of `table`, a batch at a time. Where
        reading them stopped, and what it waits for there ("": nothing, there are no
        more)."""
        rows: list[Row] = []
        try:
            while (position := self._past_gap(text, position)) < len(text):
                if len(rows) == BATCH_ROWS:
                    yield self._placed(table, names, rows, self._line)
                    rows = []
                if text[position] == ",":
                    position += 1
                elif _AFTER_ROWS.match(text, position):
                    if _ROWS_CLAUSE.match(text, position):
                        position = self._end_of_statement(text, position)
                    until = ""
                    break
                else:
                    try:
                        row, position = self._row(text, position)
                        rows.append(row)
                    except _Broken as broken:
                        if broken.never_ends:
                            if rows:
                                yield self._placed(table, names, rows, self._line)
                            raise self._never_ends(text, position) from None
                        following = _NEXT_ROW.search(text, position, broken.end)
                        end = following.end() if following else broken.end
                        why = "a row that can't be read"
                        self._dropped(why, self._line, text, position, end)
                        position = end
            else:
                position, until = len(text), ";"
        except _Unfinished as unfinished:
            until = unfinished.until
        if rows:
            yield self._placed(table, names, rows, self._line)
        return position, until

    def _never_ends(self, text: str, start: int) -> _NeverEnds:
        """The row at `start`, which never ends, to where _given_up drops one at the
        dump's end: the next row, or the next statement's line, in a string or not."""
        statement = self._next_statement.search(text, start)
        end = statement.end() if statement else len(text)
        row = _NEXT_ROW.search(text, start, end)
        return _NeverEnds(start, row.end() if row else end, in_rows=bool(row))

    def _row(self, text: str, position: int) -> tuple[Row, int]:
        """The row `(…)` at `position`, and where it ends."""
        if text[position] != "(":
            raise _Broken(self._end_of_statement(text, position))
        row: Row = []
        rest = 0  # where the values past MOST_VALUES begin
        position = self._within(text, position + 1)
        while text[position] != ")":
            if len(row) == MOST_VALUES and not rest:
                rest = position
            value = None  # nothing between two commas
            if text[position] != ",":
                value, position = self._value(text, position)
            if not rest:
                row.append(value)
            if text[position] == ",":
                position = self._within(text, position + 1)
        if rest:
            row.append(text[rest:position])
            fix = f"values past {MOST_VALUES:,} kept as they are written, in one value"
            self._note(IssueKind.LONG, self._line, fix, text[rest:position], ())
        return row, position + 1

    def _value(self, text: str, position: int) -> tuple[str | None, int]:
        """The value at `position`, and the "," or ")" after it: what a string holds,
        None for NULL, anything else (a number, NOW()) as it is written."""
        prefix, begin = "", position
        if text[position] in "_xXeEnN" and (match := _PREFIX.match(text, position)):
            prefix, begin = (match.group(1) or match.group(2)).lower(), match.end()
        if text[begin] in _QUOTES:
            string = self._string(text, begin, prefix)
            if string is not None:
                return string
            begin = position
        elif self.dialect is Dialect.SQLITE and (made := _sqlite_string(text, begin)):
            end = self._within(text, made[1])
            if text[end] in ",)":
                return made[0], end
        elif word := _WORD.match(text, begin):
            end = self._within(text, word.end())
            if text[end] in ",)":
                return _unquoted(word.group(0)), end
        end = self._end_of_part(text, begin)
        return _unquoted(text[begin:end].strip()), end

    def _string(self, text: str, position: int, prefix: str) -> tuple[str, int] | None:
        """The string at `position`, and the "," or ")" after it; None when it is only
        the start of something longer ('a' || 'b')."""
        quote, escapes = text[position], self.backslash or prefix == "e"
        match = _STRINGS[quote, escapes].match(text, position)
        if match is None:
            raise _Unfinished(quote)
        value = match.group(1)
        end = self._within(text, match.end())
        if text[end] == ";":
            raise _Broken(end)
        if text[end] not in ",)":
            if _AFTER_STRING.match(text, end):
                end = self._end_of_part(text, end)
            elif _OPERATOR.match(text, end):
                return None
            else:
                following = self._next_statement.search(text, position + 1)
                stop = following.start() if following else len(text)
                if stop < end:
                    # A string that holds the next statement is none: it never closes
                    before = text.rfind(";", position, stop + 1)
                    raise _Broken(stop if before < 0 else before)
                closing = self._closing[quote].search(text, end)
                if closing is None or closing.start() > stop:
                    if self._cut and not following:
                        raise _Unfinished(";")  # its closing quote may be in what comes
                    return None
                value = text[position + 1 : closing.start()]
                fix = "a quote in a value that isn't escaped, kept"
                self._note(IssueKind.QUOTES, self._line, fix, value, ())
                end = self._within(text, closing.end())
        if escapes:
            value = _ESCAPED[quote].sub(_unescaped, value)
        else:
            value = value.replace(quote * 2, quote)
        if prefix == "x":
            value = f"0x{value.lower()}"
        elif prefix == "_binary" and not (value.isascii() and is_printable(value)):
            value = self._binary(value)
        return value, end

    def _binary(self, value: str) -> str:
        """A _binary'…' string: its bytes, as text when they're UTF-8 text, else as
        hex."""
        try:
            data = value.encode(self.encoding, "surrogateescape")
        except UnicodeEncodeError:  # not from these bytes: written as text in the dump
            return value
        return bytes_to_text(data)

    # Finding where things end ---------------------------------------------------------

    def _past_gap(self, text: str, position: int, gap: re.Pattern[str] = _GAP) -> int:
        """After the spaces and comments at `position`."""
        found = gap.match(text, position)
        assert found is not None  # it may match nothing
        end = found.end()
        if text.startswith("/*", end) and not text.startswith("/*!", end):
            raise _Unfinished("*/")
        return end

    def _within(self, text: str, position: int) -> int:
        """_past_gap inside a row, where more has to follow."""
        position = self._past_gap(text, position)
        if position == len(text):
            raise _Unfinished(";")
        return position

    def _end_of_part(self, text: str, position: int, *, in_row: bool = True) -> int:
        """The "," or ")" that ends a value or a column at `position`: not one in a
        string, a comment or brackets of its own."""
        depth = 0
        marks = _ROW_PART_MARK if in_row else _PART_MARK
        while mark := marks.search(text, position):
            char = mark.group(0)
            if char in "\r\n":
                raise _Broken(mark.end(), never_ends=True)
            if depth == 0 and char in ",)":
                return mark.start()
            if char == ";":
                raise _Broken(mark.start())
            if char in "([":
                depth += 1
            elif char in ")]":
                depth = max(0, depth - 1)
            position = mark.end() if char in ",()[]" else self._past(text, mark.start())
        raise _Unfinished(";")

    def _end_of_statement(self, text: str, position: int) -> int:
        """The ";" that ends the statement at `position`, not one in a string or a
        comment. The first one at all when a quote doesn't close by the line's end (a
        function's body)."""
        begin = position
        while mark := _STATEMENT_MARK.search(text, position):
            if mark.group(0) == ";":
                return mark.start()
            try:
                position = self._past(text, mark.start())
            except _Unfinished:
                if not self._cut and text.rstrip().endswith(";"):
                    return text.index(";", begin)
                break
        raise _Unfinished(";")

    def _past(self, text: str, position: int) -> int:
        """After the string, the quoted name or the comment that starts at
        `position`."""
        found = _PASSED_OVER[self.backslash].match(text, position)
        if found is None:
            raise _Unfinished("*/" if text[position] == "/" else text[position])
        return found.end()

    # The lines of a COPY --------------------------------------------------------------

    @staticmethod
    def copy_row(line: str) -> Row:
        out: Row = []
        for field in line.rstrip("\n").rstrip("\r").split("\t"):
            if field == "\\N":
                out.append(None)
                continue
            out.append(
                _COPY_ESCAPE.sub(_copy_unescaped, field) if "\\" in field else field
            )
        return out
