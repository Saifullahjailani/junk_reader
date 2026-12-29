# Contributing

Thanks for helping. Bug reports with a small file that shows the problem help the
most: open them at https://github.com/Saifullahjailani/junk_reader/issues. For a security problem, see [SECURITY.md](SECURITY.md) instead.

## Set up

You need [uv](https://docs.astral.sh/uv/) and the libarchive library:

- macOS: the system has one, without lz4. For lz4 too, `brew install libarchive`
  and set `LIBARCHIVE` to `$(brew --prefix libarchive)/lib/libarchive.dylib`
- Debian or Ubuntu: `sudo apt install libarchive13`
- Windows: `conda install -c conda-forge libarchive`, then set `LIBARCHIVE` to the
  path of `archive.dll`

Then:

```bash
git clone https://github.com/Saifullahjailani/junk_reader.git
cd junk_reader
uv sync
```

This makes `.venv` with the package (editable) and the dev tools, at the versions in
`uv.lock`.

## Check your change

```bash
uv run pytest
uv run ruff check .
uv run ruff format --check .
uv run mypy
```

CI runs the same on Linux, macOS and Windows with Python 3.12 to 3.15, and once more
with the newest versions of every dependency that `pyproject.toml` allows.

## The rules of the code

- Never drop a row or a value. A repair keeps the data (in `values` or `extra`) and
  records an `Issue`.
- For bad input, only `junk_reader.Refused` (or `TypeError` for bad options) may
  escape. Never a raw `UnicodeError`, `RecursionError`, `KeyError`, `IndexError` or a
  parser's own error (lxml, clevercsv). Errors of the system (`MemoryError`, an
  `OSError` such as too many open files) pass as they are.
- Memory and time stay bounded on hostile input: no whole-file buffering, no quadratic
  paths, no unbounded growth.
- Check bounds with fixed inputs you make, such as "a 50 MB file stays under N MB of
  memory". Don't compare timings with older versions of the code.
- Least new code. A comment only for a why the code can't show, in one line.
- Plain short sentences in code, comments and docs.

## Write a test

Tests are BDD scenarios with [pytest-bdd](https://pytest-bdd.readthedocs.io/):

- the scenarios: `tests/features/<area>/*.feature`
- their steps: `tests/steps/test_<area>.py`
- steps shared by all areas: `tests/conftest.py`

Most scenarios need no new steps. A file and a few rows are enough:

```gherkin
Scenario: A row with a value too many keeps it in extra
  Given a file "users.csv" with:
    """
    id,name
    1,Ann,extra
    """
  When it is read
  Then the rows of "users" are [{"_line": 2, "id": "1", "name": "Ann"}]
  And the issue counts of "users" are {"long": 1}
```

Look at `tests/conftest.py` for the shared steps. A new step goes in the area's
`tests/steps/test_<area>.py`, or in `conftest.py` when more than one area needs it.

Every bug fix comes with a scenario that fails without the fix. For checks over many
inputs, such as "no input bytes make it crash", a
[Hypothesis](https://hypothesis.readthedocs.io/) property test fits better.

## Add a reader

A reader is a subclass of `junk_reader.Reader`, registered by name. This one reads
lines such as `name=Ann;age=31`, one record each:

```python
from collections.abc import Generator
from typing import Any

from junk_reader import Reader, Record, Source, Tables, reader


@reader("kv")
class KeyValueReader(Reader):
    label = "key=value lines"
    extensions = (".kv",)
    headers_first = False  # a line may have a key the ones before had not

    def __init__(
        self, source: Source, tables: Tables, *, separator: str = ";", **common: Any
    ) -> None:
        super().__init__(source, tables, **common)
        if not (isinstance(separator, str) and len(separator) == 1):
            raise TypeError(f"separator must be one character, not {separator!r}")
        self.separator = separator

    @classmethod
    def begins(cls, head: bytes) -> bool:
        return False  # known by its name alone

    def read(self) -> Generator[Record]:
        with self.source.lines(self.encoding) as lines:
            for line in lines:
                text = line.text.rstrip("\r\n")
                pairs = (each.partition("=") for each in text.split(self.separator))
                values = {key: value for key, _, value in pairs if key}
                yield Record(self.table, line.number, values, lambda raw=line.raw: raw)
```

- `label` names it for people, and `extensions` are the endings of its files.
  `headers_first` is True (the default) when every column is known before the rows.
  `shown` lists options that `found` has too.
- Its options are the keyword-only parameters of its `__init__`. Check them and raise
  `TypeError` when one is wrong. `**common` takes `encoding` and `table`.
- `begins()` says whether the first bytes of a file look like its own. It is used when
  the file's name doesn't tell. It must not raise.
- `read()` is a generator: it gives the records as it reads them, and closes what it
  opens, also when it is closed early. `self.source.lines()` gives each line of the
  unpacked file in its encoding, held to the line limit; `line.raw` is the line as the
  file has it.
- A `Record` has the table, the line, the values by key, and a function that gives
  the row's text for an issue. Values are cleaned, counted and hashed for you.
- `place()` says where to go on after a stop. The default reads again from the start
  and passes over the rows given before.
- For bad input raise only `junk_reader.Refused`. A reader that fails to load is left
  out with a warning, and the others still read.

A reader in this repository goes in `src/junk_reader/readers/<name>/` and in
`_BUILT_IN` of `src/junk_reader/readers/base.py`, with its scenarios in
`tests/features/<name>/`. A reader in your own package is listed under the entry point
group `junk_reader.readers`:

```toml
[project.entry-points."junk_reader.readers"]
toml = "my_package.toml_reader"
```

## Changes

Add a line to the "Unreleased" part of [CHANGELOG.md](CHANGELOG.md) for anything a
user would notice.
