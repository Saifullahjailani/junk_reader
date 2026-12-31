# junk-reader

Read messy data files in Python without cleaning them first. junk-reader opens CSV, Excel, JSON, JSON Lines, XML, SQL, Parquet and Vortex files, returns clean rows, and tells you what it fixed.

```python
import junk_reader

result = junk_reader.read("users.csv")
print(result.columns, result.rows, result.issues)
```

- **No setup.** The encoding, delimiter, quotes, header and the start of the table are detected.
- **It keeps going.** Short rows, unclosed quotes, broken JSON and cut files do not stop it.
- **Compressed files work too.** `users.csv.gz` is read like `users.csv`, with nothing else to install.
- **You see every fix.** Each problem has a line number, and the original text if there is one.
- **Large files are fine.** Rows can be streamed in batches. In one test, a CSV file with 1,000,000 rows took 0.6 seconds and 30 MB of memory.

**Contents:** [Install](#install) · [Quick start](#quick-start) · [Large files](#large-files) · [File formats](#file-formats) · [Options](#options) · [Issue types](#issue-types) · [Errors](#errors) · [Limits](#limits) · [Development](#development)

## Install

You need Python 3.12 or newer:

```bash
pip install junk-reader
```

Or with [uv](https://docs.astral.sh/uv/):

```bash
uv add junk-reader
```

There are ready-made packages for Linux, macOS and Windows. On other systems `pip` builds it from source, which needs [Rust](https://rustup.rs).

The package is called `junk-reader`, but in Python you write `import junk_reader`.

## Quick start

Save this messy file as `users.csv`. It has a repeated column name, spaces, a blank line, a short row and a long row:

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

result.columns
# ['id', 'name', 'name_2']

for row in result.rows:
    print(row)
# ['1', 'ali', 'Kabul']
# ['2', 'sara', None]
# ['3', 'omar', 'Herat']
```

See what was fixed:

```python
for issue in result.issues:
    print(issue.line, issue.type, issue.fix)
# 1 HEADER renamed column 3 to name_2
# 3 SHORT filled 1 missing
# 4 BLANK skipped
# 5 LONG moved 1 to extra

result.extra
# [Extra(row=2, line=5, values=['x'])]
```

Turn the rows into dictionaries:

```python
users = [dict(zip(result.columns, row)) for row in result.rows]
users[0]
# {'id': '1', 'name': 'ali', 'name_2': 'Kabul'}
```

**Every value is text or `None`.** Numbers and dates are not converted, so `007` stays `007`. Spaces around values and hidden characters are removed, and empty values become `None`. Identical rows are all returned.

### What you get

`read` returns a `ReadResult`. It is a dataclass, so your editor can complete the names:

| Field | What it holds |
|---|---|
| `columns` | the column names of the first table |
| `rows` | the rows of the first table |
| `extra` | values of the first table that had no column, as `Extra` objects with `row` (position in `rows`), `line` and `values` |
| `tables` | all tables, as `Table` objects with `name`, `columns`, `rows` and `extra`. Excel, SQL, JSON and XML files can have several, other files have one. |
| `issues` | the problems found, as `Issue` objects with `type`, `line`, `fix`, `before` (the original text) and `table` (its name) |
| `settings` | how the file was read: `encoding`, `delimiter`, `quote`, `has_header` and `list_name` (where the rows are, in JSON, XML, Excel and SQL). A setting is `None` if the format does not have it. |

If a file looks wrong, check `settings` first. You can then pass the right value as an [option](#options):

```python
result.settings.delimiter
# ';'

result = junk_reader.read("users.csv", delimiter=";", null_values=["Kabul"], max_rows=1)
result.rows
# [['1', 'ali', None]]
```

## Large files

`read` keeps the whole file in memory. For large files use `RowReader`, which gives you one batch of rows at a time:

```python
reader = junk_reader.RowReader("users.csv", batch_size=2)

for batch in reader:
    for row in batch:
        print(row)
    issues = reader.take_issues()
    extra = reader.take_extra()
# ['1', 'ali', 'Kabul']
# ['2', 'sara', None]
# ['3', 'omar', 'Herat']

issues = reader.take_issues()  # found after the last row
```

| `RowReader` has | What it gives |
|---|---|
| `columns` | the columns found so far |
| `table` | the name of the table that the last batch belongs to |
| `settings` | the same as in `ReadResult` |
| `take_issues()`, `take_extra()` | what was found since the last call |

- **Call `take_issues()` and `take_extra()` after each batch.** They also free that memory.
- **Read `columns` after each batch.** JSON, XML and SQL files can get new columns later, at the end of the list. Rows from earlier batches are then shorter. If a file has no header, `columns` is empty until the first batch.
- **Each batch has rows of only one table.** Use `table` to know which one, in Excel, SQL, JSON and XML files.
- `.xlsb`, `.xls` and `.ods` files are loaded completely. All other formats are streamed.

### Save as Vortex files

`write` saves every batch of a `RowReader` as its own [Vortex](#vortex) file. Loop over it, and you get the path and the issues of each file:

```python
reader = junk_reader.RowReader("users.csv", batch_size=2)

for path, issues in junk_reader.write(reader, "chunks"):
    print(path.name, [issue.type for issue in issues])
# users_1.vortex ['HEADER', 'SHORT']
# users_2.vortex ['BLANK', 'LONG']

junk_reader.read("chunks/users_2.vortex").rows
# [['3', 'omar', 'Herat']]
```

- **Nothing is written without the loop.** Each step writes one file, so only a few batches are in memory.
- **The files are named after the table.** Every table counts from 1. Letters that a file name cannot have, such as `/`, become `_`.
- **`batch_size` is the number of rows in a file.** For large files, more rows such as `100_000` are faster and give fewer files.
- **A file is never replaced.** If one exists, you get a `FileExistsError`, so use a new folder for every run.
- The issues are the ones found since the file before. The last file also has those from the end.
- All columns are text. When new columns are found later, only the files after that have them.
- A table without rows gets one empty file with its columns.
- Values that did not fit in a row are not in the files. Call `reader.take_extra()` in the loop to get them.
- An error is raised after the files that were written before it. Issues without a file are in `reader.take_issues()`.
- A `RemoteReader` works too, and has no issues.

### Save to a database

This works for files of any size, because only one batch is in memory:

```python
import sqlite3

db = sqlite3.connect("users.db")
db.execute("CREATE TABLE users (id, name, city)")

for batch in junk_reader.RowReader("users.csv"):
    db.executemany("INSERT INTO users VALUES (?, ?, ?)", batch)
db.commit()

db.execute("SELECT count(*) FROM users").fetchone()
# (3,)
```

### Use it in a Celery task

Send the path to the task, not the rows, and open the file inside the task. The worker must be able to reach that path:

```python
from celery import shared_task

@shared_task
def import_users(path):
    count = 0
    for batch in junk_reader.RowReader(path):
        count += len(batch)  # save the batch here
    return count
```

Other Python threads can run while junk-reader reads the file.

## File formats

The format is chosen by the file ending, and all formats use the same two functions:

| Format | File endings | Tables |
|---|---|---|
| [CSV and text](#csv-and-text) | `.csv`, `.tsv`, `.txt` | one |
| [Excel](#excel) | `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods` | one for each sheet |
| [SQL](#sql) | `.sql` | all tables in the dump |
| [JSON](#json) | `.json` | one for each list of objects |
| [JSON Lines](#json-lines) | `.jsonl`, `.ndjson` | one |
| [XML](#xml) | `.xml` | one for each list of rows |
| [Parquet](#parquet) | `.parquet`, `.pq` | one |
| [Vortex](#vortex) | `.vortex`, `.vtx` | one |

All of them except Excel can also be [compressed](#compressed-files), such as `users.csv.gz`.

### CSV and text

- **The delimiter can be any text**, also with several characters, such as `||`.
- **Title lines and comments above the table are skipped**, and reported as `SKIPPED`.
- **The header is detected.** Without one, the columns are called `column_1`, `column_2` and so on.
- Quotes inside a quoted value can be written as `""` or `\"`.
- A quoted value can continue over at most 100 extra lines, so one missing quote does not hide the rest of the file.

### Excel

```python
result = junk_reader.read("users.xlsx")

for table in result.tables:
    print(table.name, table.columns, len(table.rows))
# Users ['id'] 1
```

- **All sheets are read**, also hidden ones, and each is a table. Empty sheets are left out. Pass `sheet="Users"` to read only one.
- **The table is found in the sheet**, below titles and also when it does not start in column A.
- **Values are text:** dates look like `2025-10-13` or `2025-10-13 12:00:00`, and numbers have at most 15 digits, as in Excel. Other formats are not used, so `15%` is `0.15`.
- Formulas give the value that Excel saved. Errors stay as text, so pass `null_values=["#N/A"]` to remove them.
- Empty cells at the end of a row are normal in Excel, and are not reported. Blank rows between other rows are reported once.
- In merged cells, only the first cell has the value.
- If the sheet is broken in the middle, the rows before that are returned, and an `UNREADABLE` issue says so.
- `.xls` files that hold CSV text are read as CSV. Files with a password raise a `ValueError`.
- With `RowReader`, `.xlsx` and `.xlsm` files are read in batches. The other Excel formats are loaded completely.
- The options `delimiter`, `quote` and `encoding` have no effect.

### SQL

Files ending in `.sql` are dumps or scripts from Postgres, MySQL, MariaDB, SQLite, SQL Server or Oracle. Nothing is executed, and no database is needed:

```python
with open("shop.sql", "w") as file:
    size = file.write("""CREATE TABLE users (id int, name text);
CREATE TABLE orders (id int, user_id int);
INSERT INTO users VALUES (1, 'O''Neil'), (2, NULL);
INSERT INTO orders (id, user_id) VALUES (10, 1);""")

result = junk_reader.read("shop.sql")
for table in result.tables:
    print(table.name, table.columns, table.rows)
# users ['id', 'name'] [['1', "O'Neil"], ['2', None]]
# orders ['id', 'user_id'] [['10', '1']]
```

- **All tables are read**, in the order of their first rows. Tables without rows follow at the end. Pass `table="users"` to read only one.
- **Rows come from** `INSERT`, `REPLACE` and Postgres `COPY ... FROM stdin`. Column names come from the `INSERT`, or from `CREATE TABLE`.
- **New columns are applied**, from `ALTER TABLE ... ADD`. A new column goes at the end when rows were already read.
- **Names never change.** When a statement renames a table or a column, you keep the old name and get a `SKIPPED` issue. Rows that are inserted later with the new name still go to the same table and column. If a new table or column then takes the old name, it gets a number, like `users_2`, and a `HEADER` issue.
- **By design, nothing that loses data is applied.** `DELETE`, `UPDATE`, `TRUNCATE`, `MERGE`, `DROP COLUMN` and `DROP TABLE` are not applied. The rows and columns stay, and a `SKIPPED` issue says which statement it was. It is only reported when the table already has rows, or for `DROP COLUMN`.
- An `INSERT ... SELECT` has no rows in the file, so it is reported as `SKIPPED`. Rows inside functions and triggers are ignored.
- **Values are text.** Escapes such as `\n` are read the way each database writes them. `CAST('5' AS int)`, `'5'::int`, `to_date('...')` and `N'...'` give the text inside, and other expressions, such as `now()`, stay as they are.
- Binary values look like `0x4A4B`, or `\x4a4b` in Postgres.
- **Broken rows are repaired where possible**, and reported as `BROKEN`: missing brackets or commas, and quotes that were not escaped or closed. A broken row does not hide the rows after it.
- **The encoding is detected.** The one that the dump names, such as `SET NAMES latin1`, is used when the file is not UTF-8.
- Only text dumps can be read. Turn a binary Postgres dump into text with `pg_restore -f shop.sql shop.dump`.
- With `RowReader`, dumps are read in batches, so large files need little memory.
- The options `delimiter`, `quote`, `has_header` and `comment` have no effect.

### JSON

Files ending in `.json` are read like JSON Lines, so columns, repairs and issues work the same way. The rows can be written in any of these ways:

| The file holds | Rows |
|---|---|
| `[{"id": 1}, {"id": 2}]` | every object in the list |
| `{"total": 2, "users": [{"id": 1}, {"id": 2}]}` | every object in the list `users` |
| `{"users": [{"id": 1}], "orders": [{"no": 7}]}` | two tables, `users` and `orders` |
| `{"id": 1, "name": "ali"}` | one row |
| one object on each line | every line |

```python
with open("page.json", "w") as file:
    size = file.write('{"total": 2, "data": {"users": [{"id": 1}, {"id": 2}]}}')

result = junk_reader.read("page.json")
result.rows
# [['1'], ['2']]
result.settings.list_name
# 'data.users'
```

- **Every list of objects is a table**, in the order of the file, and `rows` holds the first one. A list inside another object is named with a dot, like `shop.orders`. Values next to the lists are reported as `SKIPPED`.
- **A list inside a row stays in its row**, as JSON text.
- Pass `table="orders"` to read only one list. The end of the name is enough, so this also finds `shop.orders`.
- `settings.list_name` is the name of the first table.
- Large files are read in pieces, even if everything is on one line.
- Lists without objects, like `[[1, "ali"]]`, raise a `ValueError`.

### JSON Lines

Files ending in `.jsonl` or `.ndjson` hold one JSON object on each line. This file, `users.jsonl`, has two broken lines:

```text
{"id": 1, "name": "ali"}
{"id": 2, "city": "Kabul", "tags": ["a", "b"]}
{'id': 3, 'name': 'sara',}
{"id": 4, "name": "om
```

```python
result = junk_reader.read("users.jsonl")

result.columns
# ['id', 'name', 'city', 'tags']

for row in result.rows:
    print(row)
# ['1', 'ali', None, None]
# ['2', None, 'Kabul', '["a", "b"]']
# ['3', 'sara', None, None]
# ['4', 'om', None, None]

for issue in result.issues:
    print(issue.line, issue.type, issue.fix)
# 3 BROKEN read single quotes, removed an extra comma
# 4 BROKEN kept what was left of a cut line
```

- **Columns are collected while reading.** A new key adds a column at the end, and existing columns never move. A row without that key gets `None`, which is not reported as a problem.
- **With `RowReader`, `columns` can grow after every batch.** Rows of earlier batches can be shorter, so use `columns` after the last batch if you need all of them.
- **Lists and objects inside a value stay as JSON text**, in one column.
- **Broken lines are repaired where possible**, and reported as `BROKEN`. Lines without any JSON object are reported as `SKIPPED`.
- An object can be written over several lines, and a list like `[{"id": 1}, {"id": 2}]` is read as rows.
- If a key is in an object twice, the last value is used and the other one goes to `extra`.
- After 2,000 columns, new keys go to `extra`, as `key: value`.
- Lines that start with `#` or `//` are skipped as comments.
- The options `delimiter`, `quote` and `has_header` have no effect.

### XML

In `.xml` files, the tag that is repeated holds the rows. Its attributes and the tags inside it become columns:

```python
with open("users.xml", "w") as file:
    size = file.write("""<users>
  <user id="1"><name>ali</name><price unit="USD">5</price></user>
  <user id="2"><name>sara</user>
  <user id="3"><tag>a</tag><tag>b</tag></user>
</users>""")

result = junk_reader.read("users.xml")
result.columns
# ['id', 'name', 'price', 'price.unit', 'tag']
result.rows
# [['1', 'ali', '5', 'USD', None], ['2', 'sara', None, None, None], ['3', None, None, None, '["a", "b"]']]
result.settings.list_name
# 'users.user'
```

- **Every list of rows is a table**, named after its tags, like `shop.users.user` and `shop.orders.order`. `rows` holds the first one, and `settings.list_name` is its name. Values around the rows are reported as `SKIPPED`.
- Pass `table="order"` to read only one list. The end of the name is enough.
- **Repeated or nested tags inside a row become JSON text**, in one column.
- An attribute of a value gets its own column, such as `price.unit`.
- **Broken rows are repaired where possible**, and reported as `BROKEN`: missing or extra closing tags, attributes without quotes, a `<` in a text, or a file that was cut.
- The encoding in the first line, such as `encoding="windows-1251"`, is used. Otherwise it is detected.
- New columns go at the end, like in JSON Lines. The options `delimiter`, `quote`, `has_header` and `comment` have no effect.

### Parquet

[Parquet](https://parquet.apache.org) files hold packed columns. They are read in batches, with the official library, which is already inside junk-reader:

```python
result = junk_reader.read("users.parquet")
```

- **Values are text**, like in the other formats: dates look like `2025-10-13` or `2025-10-13 12:00:00`, and bytes look like `\x00ff`. Some old programs do not mark their texts as text, so these also look like bytes.
- Lengths of time use the ISO form, so `PT86405S` is 86405 seconds.
- **Lists and objects become JSON text**, in one column.
- `NULL` and empty text both become `None`.
- The first row is line 1. A row where everything is `NULL` is skipped and reported as `BLANK`.
- **Damaged parts are skipped**, and reported as `UNREADABLE` with the numbers of the missing rows. The rows around them are returned, but damage in a shared part can hide a whole group of rows. A file that was cut raises a `ValueError`, because the list of the columns is at its end.
- Many files have no checksums, so some damage cannot be noticed, and gives wrong values.
- A `.parquet.gz` file is unpacked into memory first. Parquet files are already small, so there is no need to compress them.
- Encrypted files are not supported.
- The options `encoding`, `delimiter`, `quote`, `has_header` and `comment` have no effect.

### Vortex

[Vortex](https://vortex.dev) is a newer format like Parquet, and everything above is the same for its files:

```python
result = junk_reader.read("users.vortex")
```

### Compressed files

Add `.gz` to the file ending, and the file is unpacked while it is read. This example makes such a file first:

```python
import gzip

with gzip.open("small.csv.gz", "wt") as file:
    file.write("id,name\n1,ali\n")

result = junk_reader.read("small.csv.gz")
result.tables[0].name, result.rows
# ('small', [['1', 'ali']])
```

- **The name must still show the format**, so `users.csv.gz` works and `users.gz` does not.
- **There is a size limit.** A tiny file can unpack to many GB, so reading stops with a `ValueError` after 1 GB of unpacked data. Change this with `max_unpacked_bytes`. `RowReader` gives you the batches before that first.
- **Cut and damaged files return the rows before the damage**, and an `UNREADABLE` issue at the end. The last row can be incomplete.
- Files that are not compressed have no size limit.
- Excel files inside `.gz` and other compressed files, such as `.zip`, are not supported.

If other people upload the files, use `RowReader` with a lower limit. `read` can need several times more memory than the size of the unpacked file:

```python
reader = junk_reader.RowReader("small.csv.gz", max_unpacked_bytes=100_000_000)
```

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
| `sheet` | `None` | the name of the only Excel sheet to read |
| `table` | `None` | the name of the only table to read from a SQL, JSON or XML file, such as `"users"` or `"public.users"` |
| `max_rows` | `None` | the most rows to return, in each table |
| `max_unpacked_bytes` | `1_000_000_000` | the largest size of a [`.gz` file](#compressed-files) after unpacking. Use `None` for no limit. |
| `batch_size` | `10_000` | rows in each batch (`RowReader` only) |

## Issue types

| Type | What was wrong | What junk-reader does |
|---|---|---|
| `BLANK` | the row has no values | skips it |
| `SHORT` | the row has too few values | fills the rest with `None` |
| `LONG` | the row has too many values | moves them to `extra` |
| `SKIPPED` | a title, a comment or `sep=;` stands above the table, a line starts with the `comment` option, or a part of a JSON, XML or SQL file has no rows or [would remove data or change a name](#sql) | skips it, and `fix` says what it was |
| `HEADER` | a column name is blank or repeated, or the whole header appears again in the file | gives the column a new name, or skips the repeated header |
| `QUOTES` | a quote was never closed, there is text after a closing quote, or whole lines are in quotes like `"1,ali"` | keeps the quote or the text, or removes the quotes around the lines |
| `HIDDEN` | a value or column name has characters that nobody can see, such as a zero-width space | removes them, and turns special spaces into normal ones |
| `BROKEN` | a row is not valid JSON, XML or SQL | repairs it and keeps what it can, and `fix` says how |
| `UNREADABLE` | the rest of an Excel sheet or a `.gz` file is broken, or a part of a Parquet or Vortex file | returns the other rows |
| `ENCODING` | some text is not in the expected encoding | finds the most likely older encoding for it, or replaces the unreadable characters if you chose the encoding |

## Errors

Messy rows never raise an error. A file that cannot be read at all does:

```python
try:
    junk_reader.read("report.pdf")
except FileNotFoundError:
    print("the file does not exist")
except ValueError as error:
    print(error)
# unsupported extension: pdf
```

| Error | When |
|---|---|
| `FileNotFoundError` | there is no file at this path |
| `ValueError` | the file is not supported or does not fit its ending, an option is wrong, a `.gz` file is larger than `max_unpacked_bytes`, or the `sheet` or `table` does not exist. The message says which one it is. |

An empty CSV file is not an error. It gives no columns and no rows.

## Limits

- Detection is a guess from the start of the file. Check `settings`, and pass the option yourself if a guess is wrong.
- PDF files, images and web pages, and files that do not fit their extension, such as a `.csv` file that holds Excel, JSON or XML data, raise a `ValueError` that names what was found. The check looks at the start of the file, so an unusual file type can still slip through.
- `max_unpacked_bytes` does not cover Excel, Parquet and Vortex files. They are compressed inside, so a small one can also need a lot of memory.
- Older encodings, such as Windows-1251 for Russian, are a guess based on the letters. With only a few words it can be wrong, so pass `encoding` if you know it.
- A header is found by comparing the first row with the rows below it. When a file has only words, there may be nothing to compare, and the first row is treated as the header. Pass `has_header=False` if it is not.

## Development

You need [Rust](https://rustup.rs) and [uv](https://docs.astral.sh/uv/). Build the library and install the test tools:

```bash
uv sync
```

Run the Rust tests:

```bash
cargo test
```

On Linux and Windows, use `cargo test --no-default-features`.

Run the Python tests:

```bash
uv run pytest
```

To publish a new version, change it in `pyproject.toml` and `Cargo.toml`, then push a tag such as `v0.2.0`. GitHub runs all tests, and publishes to PyPI only if they pass.

The code is in `src`:

| Path | What it does |
|---|---|
| `reader/file/` | opens files and splits them into records |
| `reader/remote/` | reads tables from servers |
| `writer/` | saves tables as Vortex files |
| `checker.rs` | finds blank, short and long rows, and repeated headers |
| `cleaner.rs` | trims values and finds missing ones |
| `header.rs` | fixes column names |
| `pipeline.rs` | connects all the steps |
| `python.rs` | the Python functions |
| `junk_reader/models.py` | the dataclasses that Python gets |
