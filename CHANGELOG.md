# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `junk_reader.read()`: rows from one file as a stream, with every issue on the way.
  Nothing is lost: a value that can't be read as it is gets fixed and noted, and a
  row that can't be parsed is reported with its text.
- `junk_reader.read_all()`: many files as one stream.
- Readers for CSV and other delimited text, JSON and NDJSON, XML, and MySQL and
  Postgres dumps (plain SQL, and `pg_dump -Fc` through `pg_restore`).
- The reader is found by the file's name, then by its first bytes. The encoding,
  delimiter, quotes and header are found when not given.
- Files packed in gzip, bz2, xz, lzma, zstd, lzip, lz4 or `.Z`, and in zip, tar, 7z,
  rar, cab, cpio, ar, xar or lha, up to 4 layers deep.
- Issues by table and kind, with the row as the file has it and as it is kept.
  `on_issue` for each as it happens, and `take_issues()` for flat memory in long
  runs.
- `stream.place()` and `resume_from=` to go on after a stop.
- `most_bytes=` to read a preview of the start of a file.
- `junk_reader.Reader` and `@junk_reader.reader` for your own readers, also from other
  packages through the entry point group `junk_reader.readers`.
- Limits for files from people you don't trust, listed in the README: what is
  unpacked (400 times the packed size, or 256 MiB), lines (8,388,608 characters),
  columns (2,000 a table, 100,000 a file), keys of a JSON object and values of a SQL
  row (10,000 each, the rest kept in one value), XML text between tags (32 MiB), zip
  lists (16 MiB) and tar headers (1 MiB).
- Files that are no text, archives with no data file, and paths that are no regular
  file are refused with a message that says what to do.
- A reader of another package that fails to load is left out with a warning.
- `junk_reader.Tables` and `junk_reader.__version__`.
- Type hints (`py.typed`).
- Support for Python 3.12 to 3.15 on Linux, macOS and Windows. Without the system
  libarchive, junk_reader still imports, and only the formats that need it are
  refused.

### Differences from ATLAS

junk_reader was ported from the readers of ATLAS. Where they differ, it is for safety,
bounded memory or not losing data.

Opening files:

- What is unpacked is held to 400 times the file's size on disk, or 256 MiB if more
  (ATLAS: 1 GiB). This holds at every layer: each compression, zip, tar and
  libarchive member, and the output of pg_restore. ATLAS held only files read out of
  a zip or libarchive archive.
- Files libarchive passes over count together against the same limit.
- zstd may use a window of 256 MiB at most (ATLAS: 2 GiB), and xz and lzma 256 MiB of
  memory. Files that need more are refused.
- A zip whose list of files is over 16 MiB is refused, and so is a tar long name or pax
  header over 1 MiB.
- A name given twice in a zip is its first file. ATLAS read the last one.
- A zip or 7z with no data file is refused, naming a file to give as `member`. ATLAS
  read the largest file. `member` for a file that is no archive is refused.
- Files that look binary are refused when CSV is only the fallback.
- FIFOs and devices are refused.
- libarchive never runs outside programs. lz4 and lzip are refused when it lacks their
  library.
- In a 7z, files before the chosen one are read through instead of skipped, to get
  around a bug of libarchive 3.7.
- An `OSError` with a real errno (such as EIO) from bz2, tar or zip reading passes as
  it is, instead of `Refused`.
- Without the system libarchive, junk_reader imports. ATLAS failed at import.

Text and encodings:

- A line is at most 8,388,608 characters (ATLAS: 134,217,728). Longer lines are
  refused.
- An encoding the file declares (an XML prolog, SET NAMES) is used only when it reads
  ASCII as ASCII and takes "replace". ATLAS took any name Python knew.
- A chosen `utf-16` or `utf-32` without a BOM is read as little-endian on every Python
  version.
- Chosen encodings that are not ASCII-compatible (EBCDIC, UTF-7) are split at their
  own line ends, not at byte 0x0A.
- Lone surrogates from a chosen codec (utf-7, unicode_escape) become U+FFFD, with an
  issue.
- NUL removal and mojibake repair are `unreadable` and `encoding` issues. ATLAS made
  them silently.
- The `encoding` option must be printable ASCII of at most 32 characters.

Tables, columns and issues:

- A table has at most 2,000 columns and a file 100,000. The values of the rest go to
  `extra`, with one `header` issue.
- A file with more than 100,000 tables is refused.
- Issue texts say "extra", not "_extra". An issue's `after` is cut to 10,000
  characters in all.
- Sets in hashed rows are sorted. ATLAS hashed them in their order of iteration.
- junk_reader does not raise `sys.setrecursionlimit` at import.

Going on after a stop:

- `PLACE_VERSION` is 2. A place has the keys `start` and `check`. A changed place, or
  one of another file, reader, member or options, is refused. ATLAS used any place as
  given.
- The "fewer rows" message says to read again without `resume_from`.

CSV:

- A quoted value over many lines is read ahead at most about 8 million characters
  (ATLAS: 64 million). A longer one is taken for a stray quote: its lines become rows
  with a `quotes` issue, and no text is lost.
- After a stray quote, the lines its read-ahead covered are read alone. A quote opened
  on one of them that would close on a later line is kept as text with a `quotes`
  issue.
- With `pad_by="shape"`, tables wider than 100 columns put the values of a short row
  in the first columns.
- The first sample (for the dialect and `has_header=None`) is 200 lines or about 1
  million characters, whichever comes first.
- CR, LF and NUL as `delimiter`, `quotechar` or `escapechar` are a `TypeError`.
- `place()` has a new key, `alone`.

JSON:

- A record is at most 8,388,608 characters (ATLAS: 1,073,741,824). A longer one is
  dropped with a `broken` issue.
- An object with more than 10,000 keys keeps the rest as JSON text in `more_keys`.
- A list longer than 1,048,576 characters in a document becomes a table named by its
  path.
- Values nested deeper than the C decoder goes are kept as rows, up to 100,000
  levels, on every Python version. ATLAS dropped them as broken.
- Integers over 640 digits are Decimal. Numbers Decimal can't hold stay text. ATLAS
  dropped the record.
- "(character N)" in a `broken` issue counts from the start of the record.
- Only `\r`, `\n` and `\r\n` end the first lines when telling NDJSON apart.
- A BOM between files put together is passed over instead of dropping the record.
- The rest of a document comes in rows of at most 10,000 values.

XML:

- Entities are never expanded, in text or attributes. Undefined and external ones are
  kept as written, with one issue that counts them.
- An attribute given twice keeps both values (`["1", "2"]`). ATLAS kept the first
  value twice.
- More than 32 MiB of text between two tags is refused.
- With no `record_tag`, an element there more than 10,000 times in one parent becomes
  a table of its own.
- The rest of a document comes in rows of at most 10,000 values.
- A BOM between roots put together is passed over.

SQL:

- An INSERT's rows come in batches of 1,000 as it is read. Made-up column names (with
  no CREATE TABLE) come from the widest row of the first batch.
- A row with more than 10,000 values keeps the rest as written, in one value.
- Issues go to the table of the statement that caused them. Those of tables outside
  `only_tables` are not kept. A table whose rows were all broken shows with 0 rows.
- A row or statement that still can't be read at 8,388,608 characters is dropped as
  `broken`, and reading goes on after it. ATLAS waited for the end of the file.
- A statement that is stuck is tried again only after it grows by 1/8, or doubles once
  it is over 1 million characters.
- An unterminated junk statement before a new statement line is dropped as `broken`,
  and the next INSERT is read. A string followed by junk whose closing quote comes
  after the next statement is kept as written.
- DELIMITER blocks are read whole as routines: an INSERT or UPDATE in a trigger is no
  row and no issue.
- A column name given twice is renamed `name_2`, with a `header` issue. ATLAS crashed
  or lost values.
- A lone `\r` and `\r\n` count as line ends.
- pg_restore is taken only from absolute folders of `PATH`, and looked for before a
  packed dump is unpacked. It is stopped after 600 seconds with no output, and only
  the last 4 KB of what it says is read.
- `only_tables` must be a list, tuple or set of names. The "no table" message names at
  most 20.

Options, errors and API:

- An unknown reader is a `TypeError` that lists the readers (ATLAS: `Refused`).
- `keep` must be an int of 0 or more, `on_issue` a function, and `resume_from` a dict,
  else `TypeError`.
- A reader of another package that fails to load is left out with a warning. In ATLAS
  every read then failed.
- The registry is `junk_reader.readers.base`, not `junk_reader.reader`.
- chardet and clevercsv have no upper bound. Newer ones may guess other code pages or
  dialects than ATLAS did.
