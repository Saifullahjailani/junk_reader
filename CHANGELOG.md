# Changelog

What is in junk_reader, and what is planned. The format follows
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

## Planned

- Read from an open file or from bytes, not only from a path.
- A memory limit inside the 7z and RAR decoders of libarchive. Today only what they
  unpack is limited.
- Places that can't be forged, signed with a key the caller keeps.
- Support for pg_restore older than PostgreSQL 12.
