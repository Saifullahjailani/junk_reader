# junk-reader

Reads messy CSV files in Python, cleans the rows, and tells you what was wrong. It is written in Rust and can read very large files in batches.

- Detects the encoding, delimiter, quote character and header.
- Finds the table below title lines and comments.
- Keeps going when a file has short rows, long rows, unclosed quotes or badly encoded text.
- Reports each problem it finds, with the line number and the original text.

## Install

junk-reader is not on PyPI yet, so you build it from source. You need [Rust](https://rustup.rs), [uv](https://docs.astral.sh/uv/) and Python 3.12 or newer.

To use it in another project:

```bash
uv add /path/to/junk-reader
```

## Quick start

Save this as `users.csv`:

```text
id;name;name
1; ali ;Kabul
2;sara

3;omar;Herat;x
```

Then read it:

```python
import junk_reader

result = junk_reader.read("users.csv")

result["columns"]
# ['id', 'name', 'name_2']

result["rows"]
# [['1', 'ali', 'Kabul'], ['2', 'sara', None], ['3', 'omar', 'Herat']]

for issue in result["issues"]:
    print(issue["line"], issue["type"], issue["fix"])
# 1 HEADER renamed column 3 to name_2
# 3 SHORT filled 1 missing
# 4 BLANK skipped
# 5 LONG moved 1 to extra
```

`read` returns a dictionary:

| Key | What it holds |
|---|---|
| `columns` | the column names |
| `rows` | the cleaned rows |
| `extra` | values that did not fit in the columns, with their `row`, `line` and `values` |
| `settings` | how the file was read: `encoding`, `delimiter`, `quote` and `has_header` |
| `issues` | the problems found, with their `type`, `line`, `fix` and `before` (the original text) |

Every value is text or `None`. Spaces around values and hidden characters are removed, and empty values become `None`. junk-reader does not convert numbers or dates.

## Large files

`read` keeps the whole file in memory. For large files, use `RowReader`, which gives you the rows in batches:

```python
reader = junk_reader.RowReader("users.csv", batch_size=2)

for batch in reader:
    print(len(batch), "rows")
    issues = reader.take_issues()
    extra = reader.take_extra()
# 2 rows
# 1 rows
```

Call `take_issues()` and `take_extra()` after each batch. They return what was found since the last call, and free that memory.

`RowReader` also has `columns` and `settings`. If the file has no header, `columns` is empty until the first batch has been read.

Memory use does not grow with the size of the file. Identical rows are all returned, and are not reported as a problem.

## Options

Both `read` and `RowReader` accept these. Settings that you leave as `None` are detected from the file.

| Option | Default | What it does |
|---|---|---|
| `delimiter` | `None` | the text between values, such as `";"` or `"\|\|"` |
| `quote` | `None` | the character around quoted values, such as `"'"` |
| `has_header` | `None` | whether the first row holds the column names |
| `encoding` | `None` | such as `"utf-8"`, `"utf-16le"` or `"shift_jis"` |
| `null_values` | `[]` | texts that mean "missing", such as `["NULL", "N/A"]`. `NULL` does not match `null`. |
| `skip_rows` | `None` | how many lines to ignore at the top of the file. By default, title and comment lines above the table are found and skipped. Use `0` to keep them. |
| `comment` | `None` | skip every line that starts with this text, such as `"#"`. By default, only comments above the table are skipped. |
| `max_rows` | `None` | the most rows to return |
| `batch_size` | `10_000` | rows in each batch (`RowReader` only) |

```python
result = junk_reader.read("users.csv", delimiter=";", null_values=["Kabul"], max_rows=1)
result["rows"]
# [['1', 'ali', None]]
```

## Issue types

| Type | What was wrong | What junk-reader does |
|---|---|---|
| `BLANK` | the row has no values | skips it |
| `SHORT` | the row has too few values | fills the rest with `None` |
| `LONG` | the row has too many values | moves them to `extra` |
| `SKIPPED` | a title, a comment or `sep=;` stands above the table, or a line starts with the `comment` option | skips the line |
| `HEADER` | a column name is blank or repeated, or the whole header appears again in the file | gives the column a new name, or skips the repeated header |
| `QUOTES` | a quote was never closed, there is text after a closing quote, or whole lines are in quotes like `"1,ali"` | keeps the quote or the text, or removes the quotes around the lines |
| `HIDDEN` | a value or column name has characters that nobody can see, such as a zero-width space | removes them, and turns special spaces into normal ones |
| `ENCODING` | some text is not in the expected encoding | finds the most likely older encoding for it, or replaces the unreadable characters if you chose the encoding |

## Limits

- Only files ending in `.csv`, `.tsv` or `.txt` are supported.
- Detection is a guess from the start of the file. Check `settings`, and pass the option yourself if a guess is wrong.
- Files that are not tables, such as Excel, PDF, images, web pages, XML and JSON, raise a `ValueError` that names what was found. The check looks at the start of the file, so an unusual file type can still slip through.
- Older encodings, such as Windows-1251 for Russian, are a guess based on the letters. With only a few words it can be wrong, so pass `encoding` if you know it.
- A header is found by comparing the first row with the rows below it. When a file has only words, there may be nothing to compare, and the first row is treated as the header. Pass `has_header=False` if it is not.
- Quotes inside a quoted value can be written as `""` or `\"`.
- A quoted value can continue over at most 100 extra lines.

## Development

```bash
uv sync
cargo test
uv run pytest
```

The code is in `src`:

| Path | What it does |
|---|---|
| `reader/` | opens files and splits them into records |
| `checker.rs` | finds blank, short and long rows, and repeated headers |
| `cleaner.rs` | trims values and finds missing ones |
| `header.rs` | fixes column names |
| `pipeline.rs` | connects all the steps |
| `python.rs` | the Python functions |
