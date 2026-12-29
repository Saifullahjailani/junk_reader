# junk-reader

[![CI](https://github.com/Saifullahjailani/junk_reader/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/Saifullahjailani/junk_reader/actions/workflows/ci.yml)
[![Python](https://img.shields.io/badge/python-3.12%20%7C%203.13%20%7C%203.14%20%7C%203.15-blue)](https://github.com/Saifullahjailani/junk_reader/blob/master/pyproject.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](https://github.com/Saifullahjailani/junk_reader/blob/master/LICENSE)

Read rows from messy CSV, JSON, XML and SQL dumps, packed or not, as a stream, and
tell every issue on the way. Nothing is lost: a value that can't be read as it is
gets fixed and noted, and a row that can't be parsed is reported with its text.

It is made for files from people you don't trust: memory and time stay bounded, and a
file that can't be read raises one error with a message for people.

## Install

You need Python 3.12 or newer.

```bash
pip install junk-reader
```

That is all you need for CSV, JSON, XML and plain SQL dumps, packed in gzip, bz2, xz,
lzma or zstd, or in zip or tar. Two system programs add more:

- **libarchive** (the C library) reads 7z, rar, cab, cpio, ar, xar and lha archives,
  and the lzip, lz4 and `.Z` compressions.
  - Debian or Ubuntu: `sudo apt install libarchive13`
  - macOS: the system has one, without lz4. For lz4, `brew install libarchive` and set
    `LIBARCHIVE` to the path of its `libarchive.dylib`.
  - Windows: `conda install -c conda-forge libarchive`, then set `LIBARCHIVE` to the
    path of `archive.dll`.

  Without it, junk-reader still works, and only these formats are refused. A
  libarchive built without lz4 or lzma support refuses lz4 or lzip files: junk-reader
  never lets it run an outside program instead.
- **pg_restore** (from the PostgreSQL client programs) reads Postgres custom dumps
  (`pg_dump -Fc`). It is looked for only in the absolute folders of `PATH`.

## Quick start

```python
import junk_reader

with junk_reader.read("export.csv.gz") as stream:
    for row in stream:
        print(row.table, row.line, row.values, row.extra)

for table in stream.tables:
    print(table.name, table.rows_read, table.rows_kept, table.issues)
for issue in stream.issues:
    print(issue.kind, issue.line, issue.fix, issue.before, issue.after)
```

For a file with `Prénom Client;Âge` on its first line, in cp1252, the rows are
`{"prenom_client": "Ann", "age": "31"}` and so on, and `stream.found` is
`{"encoding": "cp1252", "delimiter": ";", ...}`.

`read()` takes a path (a `str` or `os.PathLike`), not an open file. The reader is found
by the file's name, then by its first bytes. Give it, or its options, when you know
better:

```python
junk_reader.read("data.txt", reader="csv", delimiter=";", has_header=False)
junk_reader.read("users.json", record_path="data.users")
junk_reader.read("feed.xml", record_tag="item")
junk_reader.read("dump.sql", only_tables=["users", "orders"])
junk_reader.read("backup.zip", member="data/users.csv")
junk_reader.read("big.csv", most_bytes=1 << 20)  # a preview of the start
```

## read() options

| option | default | what it does |
|---|---|---|
| `member` | `None` | the file to read in an archive (see below) |
| `reader` | `None` | `"csv"`, `"json"`, `"xml"`, `"sql"` or your own; `None` finds it |
| `most_bytes` | `None` | read only this many bytes of the unpacked data, for a preview |
| `resume_from` | `None` | what `stream.place()` gave before, to go on from there |
| `keep` | `1000` | issues kept of each kind in each table; all are counted |
| `on_issue` | `None` | a function given each kept issue as it happens |
| `encoding` | `None` | the file's encoding, such as `"cp1251"`; `None` finds it |
| `table` | `None` | the name (1 to 63 characters) of the table of rows with no name of their own; `None` is the file's name. Not for SQL, whose dump names its tables |

The readers' own options:

| reader | files | option | default | what it does |
|---|---|---|---|---|
| `csv` | .csv .tsv .tab .psv .txt | `delimiter` | `None` | one character, or `"comma"`, `"semicolon"`, `"tab"`, `"pipe"`, `"space"`, `"colon"`; `None` finds it |
| | | `quotechar` | `None` | one character, or `"none"` when quotes are text; `None` finds it |
| | | `escapechar` | `None` | one character; `None` finds it |
| | | `has_header` | `True` | `False` names the columns `column_1`, ...; `None` finds out |
| | | `trim` | `True` | take the white space off around each value |
| | | `pad_by` | `"shape"` | where the values of a short row go: `"shape"` to the columns they look like (an email to the emails), `"position"` to the first columns |
| `json` | .json .ndjson .jsonl | `format` | `"auto"` | `"document"`: the lists in it are its tables. `"lines"`: each object or list is a record |
| | | `record_path` | `None` | the path of a list or object that is a table: `"data.users"` |
| `xml` | .xml | `record_tag` | `None` | the name of the elements that are rows; `None`: those that are there more than once |
| `sql` | .sql .dump .pgdump | `only_tables` | `None` | a list of at most 1,000 tables to read, as `"users"` or `"public.users"`; `None` reads all |

A wrong option, or a wrong value of one, raises `TypeError` before anything is read.

### Packed files and archives

What a file is packed in comes from its first bytes, never from its name. It may be
packed in gzip, bz2, xz, lzma, zstd, lzip, lz4 or `.Z`, and in zip, tar, 7z, rar, cab,
cpio, ar, xar or lha, up to 4 layers deep, such as a `dump.sql.gz` in a zip. Nothing is
written to disk, except a packed Postgres custom dump, which is copied to a temporary
file for pg_restore.

Without `member`, a zip or another archive on the outside gives its largest data file
(one whose name ends in a reader's extension, and that is no README or LICENSE). A
tar, or an archive in another archive, is read once from its start, so it gives its
first data file. A name given twice in a zip is its first file. An archive with no
data file is refused, and the message names a file to give as `member`. `member` given
for a file that is no archive is refused too. A zip or 7z inside a compression or
another archive is refused: unpack the outer layer first.

## Rows

A stream gives `junk_reader.Row`:

- `table`: the table's name. CSV: the file's name. JSON and XML: the path of the
  records (`"data.users"`, `"users.user"`), and the file's name for the rest of the
  file. SQL: as the dump names it
- `line`: where the row starts in the unpacked file, from 1
- `values`: every column the table has so far, by a name a database takes
  (`"Prénom Client"` is `prenom_client`, at most 63 characters, a name given twice is
  `name_2`). Each value is text, or `None` when empty. A column found later is missing
  from the rows given before it
- `extra`: values that have no column, or `None`
- `sha256`: of the values and extra, the same whatever the column order

JSON objects inside a record become columns by their path (`address_city`), up to 20
levels. Lists and deeper values stay JSON text. `true` is `"true"`, numbers keep their
text (`"1.50"`).

## Stream

`read()` gives a `junk_reader.Stream`. Iterate it once. Close it, or use it in a
`with`, so the file is closed also when you stop early.

| attribute or method | what it is |
|---|---|
| `for row in stream` | the rows, as they are read |
| `found` | what was found out, such as `{"encoding": "cp1252", "delimiter": ";"}`. It fills in as the file is read |
| `compression` | the layers, outside in: `"gzip"`, `"zip+gzip"`; `None` for a plain file |
| `member` | the file read in an archive; `None` when it is no archive |
| `is_cut` | `most_bytes` cut the file, so the last row may be cut too |
| `goes_on` | it goes on from `resume_from` (see below) |
| `tables` | a `TableSummary` of each table; before the end, those so far |
| `issues` | the issues kept, but those taken |
| `take_issues()` | the issues kept since the last take, which are then let go |
| `headers` | each table's columns: `{table: [{"original": ..., "fixed": ...}]}` |
| `place()` | where it is, as JSON, for `resume_from`; `None` when it can't go on |
| `close()` | close the file; closing twice is nothing |
| `reader`, `source` | the reader and the file it reads |

For SQL, `found` also has `"dialect"` (`"mysql"`, `"postgres"`, `"sqlite"`,
`"mssql"` or `"unknown"`), and with
`only_tables` it has `"missing"` (asked for, not there) and `"left_out"` (there, not
asked for).

A `TableSummary` has `name`, `columns`, `rows_read` (blank ones included),
`rows_kept`, `issues` (the count of each kind) and `sha256` (of the rows read, to
tell that a second reading is the same). Each `Column` has `name`, `original` (as the
file has it), `type` (a `DataType`: `text`, `integer`, `decimal`, `boolean`,
`datetime`, `binary`, `object`, `list`), `remote_types` (the dump's own type, such as
`"varchar(255)"`, or the JSON kinds seen), `nullable` and `primary_key`.

## Issues

Each `junk_reader.Issue` has:

- `table`, `kind`, `line`
- `fix`: how it was fixed, in words
- `before`: the row as the file has it, with its line ends, made printable
- `after`: the row as it is kept, `None` when it was dropped, empty when the fix was
  made in the text before it became rows
- `dropped`: `after is None`

`before` and `after` are cut to 10,000 characters. All issues are counted. The first
`keep` (1,000) of each kind in each table are kept; past it they are only counted.

| kind | when |
|---|---|
| `blank` | a row with nothing in it: dropped |
| `header` | a column with no name, a name given twice, or columns past the limit |
| `short` / `long` | fewer or more values than columns: the rest is in `extra` |
| `quotes` | a quote that never closes, or closes too early: kept as text |
| `encoding` | a line or value in another encoding than the file's, or UTF-8 read as cp1252 and repaired |
| `unreadable` | bytes that are no text, replaced by U+FFFD; NUL characters removed |
| `broken` | JSON, XML or SQL that isn't valid: read on after it |
| `repeated` | the same key twice in one JSON object: all kept |
| `skipped` | SQL that changes rows (UPDATE, DELETE): never run |

To have each kept issue as it happens, pass `on_issue`:

```python
log = []
with junk_reader.read("dump.sql", on_issue=log.append) as stream:
    for row in stream:
        ...
```

In a long run, call `stream.take_issues()` now and then: it gives the issues kept
since the last take and lets them go, so memory stays flat. Counts and the `keep`
limit go on as before.

## Errors

- `junk_reader.Refused` (a `ValueError`): the file can't be read as asked. The message
  says why, in words for people. It can come from `read()` or while iterating.
- `TypeError`: a wrong option, or a `resume_from` that `place()` never gave.
- Errors of the system pass as they are: `FileNotFoundError`, `MemoryError`, an
  `OSError` such as too many open files.

Nothing else comes out for any input bytes. If it does, see [SECURITY.md](SECURITY.md).

## Go on after a stop

`stream.place()` says where the stream is, right after the last row it gave, as JSON.
Save it with your rows, and give it back to go on from there:

```python
with junk_reader.read("export.csv") as stream:
    for row in stream:
        save(row)
        if time_to_commit():
            commit(stream.place())

with junk_reader.read("export.csv", resume_from=saved_place) as stream:
    for row in stream:  # the rows after it
        ...
```

CSV goes on at the line. The others read again from the start and pass over the rows
they gave before. Counts, issues and hashes come out the same as one reading. The
file may have grown at its end since.

- A place of another `PLACE_VERSION` (an older junk-reader) is not used: the stream
  reads from the start, `stream.goes_on` is False, and you drop the rows saved before.
- A place of another file, reader, member or options, or one that was changed, is
  refused.
- A dict of this `PLACE_VERSION` that `place()` never gave (keys or values missing
  or wrong) is a `TypeError`.

A place is checked against mistakes, not against a place forged on purpose: keep it
where only you can write, as you keep the rows. It grows with the columns and tables,
so take it when you commit a batch of rows, not after every row.

## Previews

`most_bytes=` reads only the start of the unpacked data. `stream.is_cut` says whether
the file goes on past it. The last row may then be half of one, and the cut may add
a `broken` issue ("the file ends too early") or, rarely, a `Refused`.

```python
with junk_reader.read("big.csv", most_bytes=1 << 20) as stream:
    first = [row.values for row in stream]
    print(stream.found, stream.is_cut)
```

## Many files as one stream

`read_all()` reads each path as `read()` does, with the same options, and gives
`(path, row)`:

```python
for path, row in junk_reader.read_all(
    paths, on_done=save_tables, on_refused=log_refused
):
    ...
```

`on_done(stream)` is called once a file's rows are all given, for its tables and
issues. `on_refused(path, error)` is called for a file that is refused, and the next
file is read. Without `on_refused`, the `Refused` is raised.

## Threads

Each stream holds its own state, so streams may be read in parallel threads. One
stream is read by one thread at a time.

## Limits on hostile input

Past these limits a file is refused, or the data is kept in another form with an
issue. Nothing is dropped without an issue.

| limit | past it |
|---|---|
| each layer unpacked (a compression, an archive member, pg_restore's output): 400 times the file's size on disk, or 256 MiB if more | refused (a bomb?) |
| files libarchive passes over before the one read: the same limit, together | refused |
| 4 layers of compression and archives | refused |
| memory of an xz, lzma or zstd decoder: 256 MiB | refused |
| a zip whose list of files is over 16 MiB, a tar name or pax header over 1 MiB | refused |
| a path that is no regular file (a FIFO, a device) | refused |
| a start that looks binary, when CSV is only the fallback | refused; give `reader="csv"` to read it anyway |
| a line of 8,388,608 characters | refused |
| a CSV quoted value over many lines: about 8 million characters | taken for a stray quote: its lines are rows, with a `quotes` issue |
| a JSON record of 8,388,608 characters | dropped, with a `broken` issue |
| a SQL row or statement that still can't be read at 8,388,608 characters | dropped, with a `broken` issue, and read on |
| 2,000 columns in a table, 100,000 in a file | the values go to `extra`, with a `header` issue |
| 100,000 tables in a file | refused |
| 10,000 keys in one JSON object | the rest kept as JSON text in `more_keys`, with an issue |
| 10,000 values in one SQL row | the rest kept as written, in one value, with an issue |
| JSON values nested deeper than 1,000 levels | kept as JSON text |
| a JSON list in a document over 1,048,576 characters | a table of its own, named by its path |
| an XML element there more than 10,000 times in one parent, with no `record_tag` | a table of its own |
| the rest of a JSON or XML document | given in rows of at most 10,000 values |
| 32 MiB of XML text between two tags | refused |
| pg_restore writes nothing for 600 seconds | stopped, and refused |

XML entities are never expanded, and nothing outside the file is read: an entity is
kept as written (`&name;`), with an issue, so a file can't grow by its own entities.
SQL is never run. Archive members are never written to disk, and their paths are never
followed.

## Your own reader

Subclass `junk_reader.Reader`, register it with `@junk_reader.reader("name")`, and list
its module under the entry point group `junk_reader.readers` of your package:

```toml
[project.entry-points."junk_reader.readers"]
kv = "my_package.kv_reader"
```

Its options are the keyword-only parameters of its `__init__`. It is registered by the
name given to `@reader`, whatever the entry point is called. One that fails to load is
left out with a `RuntimeWarning`, and the others still read. `junk_reader.READERS` has
every reader by name, and `junk_reader.find_reader(name, head)` says which one a file
gets. See [CONTRIBUTING.md](CONTRIBUTING.md#add-a-reader) for a whole example.

## Develop

See [CONTRIBUTING.md](CONTRIBUTING.md). In short:

```bash
uv sync
uv run pytest
```

## License

MIT. See [LICENSE](LICENSE).
