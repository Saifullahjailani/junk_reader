# Changelog

What is in junk-reader. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.3.0] - 2026-12-31

### Added

- JSON and XML files return all their lists, each as a table. A list inside a row
  stays in its row, as JSON text.
- `table=` also picks one list from a JSON or XML file.
- `RemoteReader` reads a table from PostgreSQL, MySQL or MariaDB in batches, without
  changing anything. SSL is on unless you turn it off.
- `write` saves every batch of a reader as its own Vortex file, one at a time, and gives
  the path and issues of each.
- Parquet files (`.parquet` and `.pq`) and Vortex files (`.vortex` and `.vtx`), read in
  batches. Damaged parts are skipped and reported, and the other rows are returned.
- Compressed files such as `users.csv.gz`, for all formats except Excel. A cut or
  damaged file returns the rows before the damage, with an `UNREADABLE` issue.
- `max_unpacked_bytes=` limits the size of a `.gz` file after unpacking. The default
  is 1 GB, and `None` means no limit.

### Changed

- `rows` holds the first list of a JSON or XML file. Before, it was the longest one.
- SQL files: a renamed table or column keeps its old name, and the rename is reported
  as `SKIPPED`. Later rows still go to the same table and column.

### Fixed

- `RowReader` needed more and more memory on macOS for files with very many issues.
- A file that was cut in the middle of a letter such as `é` could be read with the
  wrong encoding, if everything was on one line.

## [0.2.0] - 2026-12-30

junk-reader is written again in Rust. **The Python functions are not the same as in
0.1.0**, so code for 0.1.0 needs changes. Pin `junk-reader==0.1.0` to keep the old one.

### Added

- Excel files: `.xlsx`, `.xlsm`, `.xlsb`, `.xls` and `.ods`, with all sheets.
- `RowReader`, which gives the rows in batches.
- SQL dumps and scripts from SQLite, SQL Server and Oracle.
- Broken JSON, XML and SQL is repaired where possible, and reported as `BROKEN`.
- Windows wheels.

### Changed

- `read()` returns a `ReadResult` with all rows. Use `RowReader` for a stream.
- Every value is text or `None`.
- There are no Python dependencies.

### Removed

- Packed files and archives, such as gzip, zip and 7z, and `pg_dump -Fc` files.
- `read_all()`, `resume_from=`, `on_issue`, `most_bytes=`, `Refused`, and your own
  readers with `Reader` and `@reader`.
- The limits for files from people you don't trust that 0.1.0 listed.

## [0.1.0] - 2026-12-29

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
- Support for Python 3.12 to 3.15 on Linux and macOS. Without the system
  libarchive, junk-reader still imports, and only the formats that need it are
  refused.
