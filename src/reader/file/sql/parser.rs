use std::borrow::Cow;
use std::collections::VecDeque;

use std::sync::Arc;

use super::change::{Change, Effect, read_change};
use super::copy::CopyFormat;
use super::lexer::{Dialect, Kind, Lexer, Mode, Stop, Token, starts_with};
use super::row::{Row, Start, read_row};
use super::schema::Schema;
use super::statement::{Content, Created, Head, Name, read_copy, read_create, read_insert};
use super::value::{name_text, value_text};
use crate::primitives::{Issue, IssueType, Pointer, Record, Source};
use crate::reader::ReadError;
use crate::reader::file::Parser;
use crate::reader::file::columns::{Columns, Pair, skipped_record};
use crate::reader::file::file_kind::Format;
use crate::reader::file::text::TextReader;

/// How much of the file is used to find out which database wrote it.
const SAMPLE_BYTES: usize = 256 * 1024;
/// How much is read at once.
const READ_BYTES: usize = 64 * 1024;
/// After this much text, a value is not closed but broken.
const MAX_ROW_BYTES: usize = 64 * 1024 * 1024;

/// Words that start a statement without rows.
const STATEMENTS: [&str; 88] = [
    "ACCEPT",
    "ALTER",
    "ANALYZE",
    "ATTACH",
    "BEGIN",
    "CALL",
    "CHANGE",
    "CHECK",
    "CHECKPOINT",
    "CLEAR",
    "CLUSTER",
    "COLUMN",
    "COMMENT",
    "COMMIT",
    "CONNECT",
    "DBCC",
    "DEALLOCATE",
    "DECLARE",
    "DEFINE",
    "DELETE",
    "DENY",
    "DESC",
    "DESCRIBE",
    "DETACH",
    "DISABLE",
    "DISCARD",
    "DO",
    "DROP",
    "ELSE",
    "ENABLE",
    "END",
    "EXEC",
    "EXECUTE",
    "EXIT",
    "EXPLAIN",
    "FLUSH",
    "GO",
    "GRANT",
    "HANDLER",
    "IF",
    "IMPORT",
    "KILL",
    "LISTEN",
    "LOAD",
    "LOCK",
    "MERGE",
    "NOTIFY",
    "OPTIMIZE",
    "PRAGMA",
    "PREPARE",
    "PRINT",
    "PURGE",
    "QUIT",
    "RAISERROR",
    "REASSIGN",
    "REFRESH",
    "REINDEX",
    "RELEASE",
    "RENAME",
    "REPAIR",
    "RESET",
    "RESTORE",
    "REVOKE",
    "ROLLBACK",
    "SAVE",
    "SAVEPOINT",
    "SECURITY",
    "SELECT",
    "SET",
    "SHOW",
    "SPOOL",
    "START",
    "STOP",
    "TABLE",
    "THROW",
    "TRUNCATE",
    "UNDEFINE",
    "UNLOCK",
    "UPDATE",
    "USE",
    "VACUUM",
    "VALUES",
    "VAR",
    "VARIABLE",
    "WAITFOR",
    "WHENEVER",
    "WHILE",
    "WITH",
];

/// Statements that change tables or rows.
const CHANGES: [&str; 9] = [
    "ALTER", "RENAME", "DROP", "TRUNCATE", "UPDATE", "DELETE", "MERGE", "EXEC", "EXECUTE",
];

/// What is being read now.
#[derive(Debug, Clone, PartialEq)]
enum State {
    Outside,
    /// The rows of an INSERT.
    Rows {
        start: Start,
        /// True after VALUES or a comma, when a row must follow.
        expected: bool,
    },
    /// The lines of a COPY.
    Lines(CopyFormat),
}

/// The table of the current statement.
#[derive(Default)]
struct Target {
    /// The text of the statement, because the next one is often the same.
    head: String,
    /// The position in the list of tables. `None` when the user did not ask for it.
    table: Option<usize>,

    /// The columns in this statement. Empty when it does not name them.
    keys: Vec<String>,
    /// New names of columns, for SET name = 'ali'.
    renamed: Vec<(String, String)>,
}

/// A table that the user gets.
struct Found {
    name: Name,
    text: Arc<str>,
    columns: Columns,
}

pub struct SqlParser {
    file: Arc<str>,
    input: TextReader,
    /// Text that was read from the file. Everything before `pos` is done.
    text: String,
    pos: usize,
    line: usize, // the line at `pos`
    fresh: bool, // nothing stands before `pos` on its line
    finished: bool,
    in_text: bool, // inside text that is not SQL
    dialect: Dialect,
    state: State,
    target: Target,
    asked: Option<Name>,
    tables: Vec<Found>,
    /// Tables that are new, or have new names or columns.
    changed: VecDeque<usize>,
    /// The table of the last record.
    current: usize,
    schemas: Vec<Schema>,
    /// Renamed tables: the name in the next statements, and the one that stays.
    renamed: Vec<(Name, Name)>,
    /// Names that a table had before. A new table can take them.
    left: Vec<Name>,
    /// Tables with rows that the user did not ask for.
    others: Vec<Name>,

    header_issues: Vec<Issue>,
    issues: Vec<Issue>, // for the next record
}

impl SqlParser {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let options = &source.options;
        let mut input = TextReader::open(source, options.encoding.as_deref(), Format::Sql)?;
        for _ in 0..options.skip_rows.unwrap_or(0) {
            if input.next_line().transpose()?.is_none() {
                break;
            }
        }
        let sample = input.peek_bytes(SAMPLE_BYTES)?.join("\n");
        let is_empty = sample.trim().is_empty();

        let file: Arc<str> = source.table.as_str().into();
        let mut parser = Self {
            header_issues: input.guess_issue(&file).into_iter().collect(),
            line: input.line() + 1,
            file,
            input,
            text: String::new(),
            pos: 0,
            fresh: true,
            finished: false,
            in_text: false,
            dialect: Dialect::detect(&sample),
            state: State::Outside,
            target: Target::default(),
            asked: options.table.as_deref().map(Name::from_option),
            tables: Vec::new(),
            changed: VecDeque::new(),
            current: 0,

            schemas: Vec::new(),
            renamed: Vec::new(),
            left: Vec::new(),
            others: Vec::new(),
            issues: Vec::new(),
        };

        // The first table is needed to know the columns.
        while parser.tables.is_empty()
            && let Some(record) = parser.next_record()?
        {
            parser.header_issues.extend(record.issues);
        }
        if parser.tables.is_empty() && !is_empty {
            return Err(parser.no_table(source));
        }
        Ok(parser)
    }

    fn no_table(&self, source: &Source) -> ReadError {
        let mut tables: Vec<String> = self.others.iter().map(Name::to_string).collect();
        for schema in &self.schemas {
            if !self.others.iter().any(|table| table.same(&schema.table)) {
                tables.push(schema.table.to_string());
            }
        }
        match &self.asked {
            Some(name) if !tables.is_empty() => ReadError::NoTable {
                name: name.to_string(),
                tables,
            },
            _ => ReadError::NotATable {
                kind: "a text file without SQL tables",
                format: Format::Sql,
                path: source.path.display().to_string(),
            },
        }
    }

    /// The name that a table keeps, even if the file gave it a new one.
    fn old_name(&self, name: &Name) -> Name {
        let renamed = self.renamed.iter().find(|(new, _)| new.same(name));
        renamed.map_or(name, |(_, old)| old).clone()
    }

    fn is_asked(&self, table: &Name) -> bool {
        self.asked.as_ref().is_none_or(|asked| asked.same(table))
    }

    /// Finds a table, or adds it with the columns that are known.
    fn find_table(&mut self, name: Name, keys: &[String]) -> usize {
        if let Some(index) = self.tables.iter().position(|table| table.name.same(&name)) {
            return index;
        }

        // Adding the columns now keeps them in the order of the table.
        let mut columns = Columns::default();
        let schema = self.schemas.iter().find(|s| s.table.same(&name));
        let schema = schema.filter(|schema| !schema.partial);
        let names = schema.map_or(keys, |schema| &schema.columns).iter();
        let pairs = names.map(|name| (Cow::Borrowed(name.as_str()), Cow::Borrowed("")));
        columns.place(pairs.collect());

        self.tables.push(Found {
            text: name.to_string().into(),
            name,
            columns,
        });
        let index = self.tables.len() - 1;
        self.changed.push_back(index);
        index
    }

    /// Finds a table that has no rows in the file.
    fn find_empty_table(&mut self) -> bool {
        let is_new = |schema: &&Schema| {
            let known = |table: &Found| table.name.same(&schema.table);
            !schema.partial && self.is_asked(&schema.table) && !self.tables.iter().any(known)
        };
        let Some(name) = self.schemas.iter().find(is_new).map(|s| s.table.clone()) else {
            return false;
        };
        self.find_table(name, &[]);
        true
    }

    /// Reads more of the file.
    fn fill(&mut self) -> Result<(), ReadError> {
        self.text.drain(..self.pos);
        self.pos = 0;

        // Read more every time, so a very long value is not searched too often.
        let wanted = self.text.len() + self.text.len().max(READ_BYTES);
        while self.text.len() < wanted && !self.finished {
            match self.input.next_line().transpose()? {
                Some(line) => {
                    self.issues.extend(self.input.line_issue(&self.file, &line));
                    self.text.push_str(&line.text);
                    if self.input.line_ended() {
                        self.text.push('\n');
                    }
                }
                None => self.finished = true,
            }
        }
        Ok(())
    }

    /// True when the text will not get longer.
    fn at_end(&self) -> bool {
        self.finished || self.text.len() - self.pos > MAX_ROW_BYTES
    }

    /// Runs `read` at `pos`, and reads more of the file until it is enough.
    /// `None` at the end of the file.
    fn read<T>(
        &mut self,
        mode: Mode,
        read: impl Fn(Lexer) -> Result<T, Stop>,
    ) -> Result<Option<T>, ReadError> {
        loop {
            let lexer = Lexer {
                text: &self.text[self.pos..],
                pos: 0,
                at_end: self.at_end(),
                fresh: self.fresh,
                dialect: self.dialect,
                mode,
            };
            match read(lexer) {
                Ok(found) => return Ok(Some(found)),
                Err(Stop::End) => return Ok(None),
                Err(Stop::More) => self.fill()?,
            }
        }
    }

    /// Goes to the next token, and gives it without moving past it.
    fn token(&mut self, mode: Mode) -> Result<Option<Token>, ReadError> {
        let Some(mut token) = self.read(mode, |lexer| lexer.peek())? else {
            self.advance(self.text.len() - self.pos);
            return Ok(None);
        };
        let start = token.start;
        self.advance(start);
        self.fresh = token.fresh;
        token.start = 0;
        token.end -= start;
        token.inner = (token.inner.0 - start, token.inner.1 - start);
        Ok(Some(token))
    }

    fn rest(&self) -> &str {
        &self.text[self.pos..]
    }

    fn ptr(&self) -> Pointer {
        let table = self.target.table.filter(|_| self.state != State::Outside);
        let name = table.map_or(&self.file, |table| &self.tables[table].text);
        Pointer::new(name.clone(), self.line)
    }

    /// Moves forward, and counts the lines.
    fn advance(&mut self, bytes: usize) {
        let done = &self.text.as_bytes()[self.pos..self.pos + bytes];
        self.line += done.iter().filter(|b| **b == b'\n').count();
        self.pos += bytes;
        self.fresh = false;
    }

    /// Skips the rest of the line, and gives it.
    fn skip_line(&mut self) -> Result<String, ReadError> {
        while !self.rest().contains('\n') && !self.at_end() {
            self.fill()?;
        }
        let length = self.rest().find('\n').unwrap_or(self.rest().len());
        let line = self.rest()[..length].to_string();
        self.advance((length + 1).min(self.rest().len()));
        self.fresh = true;
        Ok(line)
    }

    /// Reads until the next record. `None` at the end of the file.
    fn next_record(&mut self) -> Result<Option<Record>, ReadError> {
        loop {
            if let Some(table) = self.changed.pop_front() {
                self.current = table;
                let issues = std::mem::take(&mut self.issues);
                return Ok(Some(skipped_record(self.ptr(), issues)));
            }
            let (found, more) = match self.state.clone() {
                State::Outside => (None, self.next_statement()?),
                State::Rows { start, expected } => (self.next_row(start, expected)?, true),
                State::Lines(format) => (self.next_line(&format)?, true),
            };
            if found.is_some() {
                self.current = self.target.table.unwrap_or(self.current);
                return Ok(found);
            }
            if !more {
                if self.find_empty_table() {
                    continue;
                }
                let issues = std::mem::take(&mut self.issues);
                return Ok((!issues.is_empty()).then(|| skipped_record(self.ptr(), issues)));
            }
        }
    }

    /// Reads the start of a statement. False at the end of the file.
    fn next_statement(&mut self) -> Result<bool, ReadError> {
        let Some(token) = self.token(Mode::Statement)? else {
            return Ok(false);
        };
        let is = |words: &[&str]| token.is_word(self.rest(), words);

        // Lines for the program that loads the dump, not for the database.
        if token.fresh && (token.is('\\') || is(&["REM", "REMARK", "PROMPT"])) {
            self.skip_line()?;
        } else if token.fresh && is(&["DELIMITER"]) {
            self.skip_routines()?;
        } else if is(&["INSERT", "REPLACE", "INTO"]) {
            self.start_insert()?;
        } else if is(&["COPY"]) {
            let head = self.read(Mode::Statement, read_copy)?;
            self.start_rows(head, State::Outside)?;
        } else if is(&["CREATE"]) {
            match self.read(Mode::Statement, read_create)? {
                Some(Created::Table(schema)) => {
                    if schema.broken && self.is_asked(&schema.table) {
                        let before = schema.table.to_string();
                        let fix = "kept what was left of a broken CREATE TABLE";
                        self.issue(IssueType::BROKEN, fix, &before);
                    }
                    self.add_schema(schema);
                    self.skip_statement(Mode::Statement)?;
                }
                Some(Created::Routine) => self.skip_statement(Mode::Routine)?,
                _ => self.skip_statement(Mode::Statement)?,
            }
        } else if is(&CHANGES) {
            self.change()?;
            self.skip_statement(Mode::Statement)?;
        } else if is(&STATEMENTS) {
            self.skip_statement(Mode::Statement)?;
        } else if token.is(';') || token.is('/') {
            self.advance(token.end);
            return Ok(true);
        } else if token.fresh && ['.', ':', '@'].iter().any(|c| self.rest().starts_with(*c)) {
            self.skip_line()?; // like .mode in SQLite, and @file in Oracle
        } else {
            // Broken text can be many lines, so it is only reported once.
            if !self.in_text {
                let end = self.rest().find('\n').unwrap_or(self.rest().len());
                let before = self.rest()[..end].to_string();
                self.issue(IssueType::SKIPPED, "skipped text that is not SQL", &before);
            }
            self.in_text = true;
            self.skip_statement(Mode::Statement)?;
            return Ok(true);
        }
        self.in_text = false;
        Ok(true)
    }

    /// Keeps the columns of a new table. The same table can be made twice.
    fn add_schema(&mut self, mut schema: Schema) {
        let written = schema.table.clone();
        let left = self.left.iter().position(|left| left.same(&written));
        schema.table = self.old_name(&written);
        if let Some(left) = left
            && !self.renamed.iter().any(|(new, _)| new.same(&written))
        {
            // The renamed table keeps this name, so the new one needs another.
            self.left.remove(left);
            let is_taken = |name: &Name| {
                self.tables.iter().any(|table| table.name.same(name))
                    || self.schemas.iter().any(|schema| schema.table.same(name))
            };
            let mut names = (2..).map(|number| written.numbered(number));
            schema.table = names.find(|name| !is_taken(name)).unwrap_or_default();
            if self.is_asked(&schema.table) {
                let new = &schema.table;
                let fix =
                    format!("named this table {new}, because a renamed table is still {written}");
                self.report(None, IssueType::HEADER, fix);
            }
            self.renamed.push((written, schema.table.clone()));
        }
        let old = self
            .schemas
            .iter()
            .position(|old| old.table.same(&schema.table));
        let Some(old) = old else {
            self.schemas.push(schema);
            return;
        };
        if schema.if_missing {
            return;
        }
        self.target = Target::default();
        self.schemas[old] = schema;
        let schema = &mut self.schemas[old];
        let is_same = |table: &Found| table.name.same(&schema.table);
        let Some(index) = self.tables.iter().position(is_same) else {
            return;
        };

        // The rows of the first table stay, so both have their columns here.
        let columns = &mut self.tables[index].columns;
        for (name, column) in &mut schema.now {
            *column = same_column(columns, &[], name);
            columns.add(column);
        }
        schema.columns = columns.names().to_vec();
        schema.changed = true;
        self.changed.push_back(index);
    }

    /// Applies the changes that keep all data, and reports the others.
    fn change(&mut self) -> Result<(), ReadError> {
        let Some(effect) = self.read(Mode::Statement, read_change)? else {
            return Ok(()); // the file was cut here
        };
        match effect {
            Effect::Nothing => {}
            Effect::Unknown(what) => {
                if !self.tables.is_empty() {
                    self.not_applied(None, what);
                }
            }
            Effect::Rows(what, tables) => {
                for name in tables {
                    let name = self.old_name(&name);
                    let found = self.tables.iter().position(|table| table.name.same(&name));
                    let is_known = self.others.iter().any(|other| other.same(&name))
                        || self.schemas.iter().any(|schema| schema.table.same(&name))
                        || name.is_internal();
                    // UPDATE u ... FROM users u: the table has another name here.
                    let is_alias = !is_known && !self.tables.is_empty() && what != "DROP TABLE";
                    if found.is_some() || is_alias {
                        self.not_applied(found, what);
                    }
                }
            }
            Effect::Tables(tables) => {
                for (name, changes) in tables {
                    for change in changes {
                        self.change_table(&name, change);
                    }
                }
            }
        }
        Ok(())
    }

    fn not_applied(&mut self, table: Option<usize>, what: &str) {
        let fix = format!("did not apply {what}, by design, so no data is lost");
        self.report(table, IssueType::SKIPPED, fix);
    }

    /// Reports the statement that starts here.
    fn report(&mut self, table: Option<usize>, issue_type: IssueType, fix: String) {
        let name = table.map_or(&self.file, |table| &self.tables[table].text);
        let ptr = Pointer::new(name.clone(), self.line);
        let line = self.rest().lines().next().unwrap_or_default().trim_end();
        self.issues.push(Issue::new(issue_type, ptr, fix, line));
    }

    /// The next statements use the new name, but the rows still go to the old one.
    fn rename_table(&mut self, name: &Name, new: &Name) {
        let old = self.old_name(name);
        let new = name.renamed(new);
        if new == *name {
            return;
        }
        self.renamed
            .retain(|(now, _)| !now.same(name) && !now.same(&new));
        self.left.retain(|left| !left.same(&new));
        self.left.push(name.clone());
        self.renamed.push((new.clone(), old.clone()));
        self.target = Target::default(); // the next INSERT can mean another table

        if self.is_asked(&old) {
            let found = self.tables.iter().position(|table| table.name.same(&old));
            let fix = format!(
                "did not rename table {old} to {new}, by design: new rows still go to {old}"
            );
            self.report(found, IssueType::SKIPPED, fix);
        }
    }

    fn change_table(&mut self, name: &Name, change: Change) {
        if let Change::RenameTable(new) = &change {
            return self.rename_table(name, new);
        }
        let name = &self.old_name(name);
        if !self.is_asked(name) {
            return;
        }
        let found = self.tables.iter().position(|table| table.name.same(name));
        let known = self
            .schemas
            .iter()
            .position(|schema| schema.table.same(name));
        let schema = match (known, found) {
            (Some(known), _) => known,
            (None, Some(found)) => {
                // Without CREATE TABLE, the rows say which columns there are.
                let table = &self.tables[found];
                let columns = table.columns.names().to_vec();
                self.schemas
                    .push(Schema::new(table.name.clone(), columns, false, false));
                self.schemas.len() - 1
            }
            (None, None) => {
                let mut schema = Schema::new(name.clone(), Vec::new(), false, false);
                schema.partial = true;
                self.schemas.push(schema);
                self.schemas.len() - 1
            }
        };

        self.target = Target::default(); // the next INSERT can mean other columns
        let schema = &mut self.schemas[schema];
        match change {
            Change::Add(_, _) if schema.partial => {}
            Change::Add(name, place) => {
                schema.add(&name, place.as_ref());
                let column = schema.column(&name).unwrap_or(&name).to_string();
                if let Some(found) = found {
                    let columns = &mut self.tables[found].columns;
                    columns.add(&same_column(columns, &[], &column));
                }
                if column.to_lowercase() != name.to_lowercase() {
                    let fix = format!(
                        "named this column {column}, because a renamed column is still {name}"
                    );
                    self.report(found, IssueType::HEADER, fix);
                }
            }
            Change::Rename(from, to) => {
                if let Some(old) = schema.rename(&from, &to) {
                    let fix = format!(
                        "did not rename column {old} to {to}, by design: new values still go to {old}"
                    );
                    self.report(found, IssueType::SKIPPED, fix);
                }
            }
            Change::Move(column, place) => schema.move_column(&column, &place),
            Change::RenameTable(_) => {} // done above
            Change::DropColumn(column) => {
                schema.forget(&column);
                self.not_applied(found, &format!("DROP COLUMN {column}"));
            }
            Change::Rows(what) => {
                if found.is_some() {
                    self.not_applied(found, what);
                }
            }
        }
        self.changed.extend(found);
    }

    fn start_insert(&mut self) -> Result<(), ReadError> {
        let first = State::Rows {
            start: Start::Bracket,
            expected: true,
        };
        // Most dumps repeat the same start for every row.
        let head = &self.target.head;
        if !head.is_empty() && self.rest().starts_with(head) {
            self.advance(head.len());
            self.state = first;
            return Ok(());
        }
        let head = self.read(Mode::Statement, read_insert)?;
        self.start_rows(head, first)
    }

    fn start_rows(&mut self, head: Option<Head>, first: State) -> Result<(), ReadError> {
        let Some(mut head) = head else {
            let left = self.rest().len(); // the file was cut here
            self.advance(left);
            return Ok(());
        };
        if head.content == Content::Many {
            self.advance(head.length);
            return Ok(());
        }

        head.table = self.old_name(&head.table);
        let wanted = self.is_asked(&head.table);
        if head.content == Content::Elsewhere {
            if wanted {
                let fix = "skipped a statement without its rows";
                let before = self.rest()[..head.length].to_string();
                self.issue(IssueType::SKIPPED, fix, &before);
            }
            self.advance(head.length);
            return self.skip_statement(Mode::Statement);
        }

        if wanted && head.broken {
            let before = self.rest()[..head.length].trim_end().to_string();
            let fix = "ignored the broken column names of a statement";
            self.issue(IssueType::BROKEN, fix, &before);
        }
        // The names that the columns have in the result.
        let schema = self
            .schemas
            .iter()
            .find(|schema| schema.table.same(&head.table));
        let schema = schema.filter(|schema| schema.changed);
        let renamed = schema.map_or(Vec::new(), |schema| schema.now.clone());
        let is_full = schema.is_some_and(|schema| !schema.partial);
        let old_names = |columns: &Columns| -> Vec<String> {
            let names = head.columns.iter();
            names
                .map(|key| same_column(columns, &renamed, key))
                .collect()
        };
        let first_names = old_names(&Columns::default());

        let table = wanted.then(|| self.find_table(head.table.clone(), &first_names));
        if !wanted && !self.others.iter().any(|other| other.same(&head.table)) {
            self.others.push(head.table.clone());
        }

        let keys = match table {
            None => Vec::new(),
            // The order of the columns is not the one that the user gets.
            Some(_) if is_full && head.columns.is_empty() => {
                renamed.iter().map(|(_, column)| column.clone()).collect()
            }
            Some(table) => old_names(&self.tables[table].columns),
        };
        self.target = Target {
            head: match head.content {
                Content::Values => self.rest()[..head.length].to_string(),
                _ => String::new(),
            },
            table,
            keys,
            renamed,
        };
        self.advance(head.length);
        self.state = match head.content {
            Content::Set => State::Rows {
                start: Start::Set,
                expected: true,
            },
            Content::Lines(format) => {
                self.fresh = true;
                if format.header {
                    self.skip_line()?;
                }
                State::Lines(format)
            }
            _ => first,
        };
        Ok(())
    }

    fn issue(&mut self, issue_type: IssueType, fix: &str, before: &str) {
        let issue = Issue::new(issue_type, self.ptr(), fix, before);
        self.issues.push(issue);
    }

    /// Skips the functions between DELIMITER ;; and DELIMITER ;
    fn skip_routines(&mut self) -> Result<(), ReadError> {
        let first = self.skip_line()?;
        let is_normal = |line: &str| {
            let mark = line.trim()["DELIMITER".len()..].trim();
            mark.is_empty() || mark == ";"
        };
        if is_normal(&first) {
            return Ok(());
        }
        while !self.rest().is_empty() || !self.finished {
            let line = self.skip_line()?;
            if starts_with(line.trim_start(), "DELIMITER") && is_normal(&line) {
                return Ok(());
            }
        }
        self.issue(
            IssueType::SKIPPED,
            "skipped the rest after a DELIMITER line",
            &first,
        );
        Ok(())
    }

    /// Skips a statement without rows.
    fn skip_statement(&mut self, mode: Mode) -> Result<(), ReadError> {
        self.state = State::Outside;
        let mut first = true;
        let mut brackets = 0;
        let mut blocks = 0; // BEGIN ... END
        let mut after_end = false;
        let mut is_with = false;
        let mut is_clause = false; // ON DELETE and ON DUPLICATE KEY UPDATE

        while let Some(token) = self.token(mode)? {
            let is = |words: &[&str]| token.is_word(self.rest(), words);
            let alone = token.fresh
                && self.rest()[token.end..]
                    .trim_start_matches([' ', '\r'])
                    .starts_with('\n');
            // WITH old AS (SELECT ...) DELETE FROM users
            if !first && (token.fresh || is_with && brackets == 0 && blocks == 0) {
                // SQL Server needs no semicolon, and Oracle ends with a slash.
                let is_end = alone && (is(&["GO"]) || token.is('/'));
                let is_next = mode == Mode::Statement
                    && (is(&["INSERT"])
                        || brackets == 0 && is(&["REPLACE", "COPY", "CREATE", "WITH"])
                        || brackets == 0 && !is_clause && is(&CHANGES));
                if is_end || is_next {
                    self.advance(if is_end { token.end } else { 0 });
                    self.fresh |= is_next;
                    return Ok(());
                }
            }
            is_with |= first && is(&["WITH"]);
            first = false;
            is_clause = is(&[
                "ON", "KEY", "DO", "THEN", "FOR", "OR", "AFTER", "BEFORE", "OF", "SET", "GRANT",
            ]) || token.is(',');

            match token.kind {
                Kind::Symbol('(') => brackets += 1,
                Kind::Symbol(')') if brackets > 0 => brackets -= 1,
                Kind::Symbol(';') if blocks == 0 => {
                    self.advance(token.end);
                    return Ok(());
                }
                Kind::Word if mode == Mode::Routine => {
                    if after_end && is(&["IF", "LOOP", "WHILE", "REPEAT", "FOR"]) {
                        blocks += 1; // END IF closes no block
                    } else if !after_end && is(&["BEGIN", "CASE"]) {
                        blocks += 1;
                    } else if is(&["END"]) && blocks > 0 {
                        blocks -= 1;
                    }
                }
                _ => {}
            }
            after_end = is(&["END"]);
            self.advance(token.end);
        }
        Ok(())
    }

    /// Reads the next row of an INSERT, or finds its end.
    fn next_row(&mut self, start: Start, expected: bool) -> Result<Option<Record>, ReadError> {
        let Some(token) = self.token(Mode::Values)? else {
            self.state = State::Outside;
            return Ok(None);
        };
        let is = |words: &[&str]| token.is_word(self.rest(), words);
        let is_value = matches!(token.kind, Kind::Text(_) | Kind::Number) || is(&["NULL"]);

        let start = if start == Start::Set && expected && token.kind != Kind::Symbol(';') {
            Start::Set
        } else if token.is('(') {
            Start::Bracket
        } else if expected && is_value {
            Start::NoBracket
        } else {
            match token.kind {
                Kind::Symbol(',') => {
                    self.advance(token.end);
                    self.state = State::Rows {
                        start,
                        expected: true,
                    };
                }
                Kind::Symbol(';') => {
                    let next = |mut lexer: Lexer| {
                        lexer.next()?;
                        lexer.peek()
                    };
                    let next = self.read(Mode::Values, next)?;
                    // (1, 'ali'); (2, 'sara')
                    if next.is_some_and(|next| next.is('(') || next.is(',')) {
                        if self.target.table.is_some() {
                            self.issue(
                                IssueType::BROKEN,
                                "removed a semicolon between the rows",
                                ";",
                            );
                        }
                    } else {
                        self.state = State::Outside;
                    }
                    self.advance(token.end);
                }
                Kind::Word if expected && is(&["ROW"]) => self.advance(token.end),
                Kind::Word if is(&["INSERT", "INTO", "GO", "CREATE", "COPY"]) => {
                    self.state = State::Outside;
                }
                // ON DUPLICATE KEY UPDATE ..., RETURNING id
                Kind::Word if token.fresh || is(&["ON", "AS", "RETURNING", "SELECT"]) => {
                    let is_tail = is(&["ON", "AS", "RETURNING"]);
                    self.state = State::Outside;
                    if is_tail {
                        self.skip_statement(Mode::Statement)?;
                    }
                }
                _ => {
                    if self.target.table.is_some() {
                        let before = self.rest()[..token.end].to_string();
                        self.issue(IssueType::BROKEN, "skipped text between the rows", &before);
                    }
                    self.advance(token.end);
                }
            }
            return Ok(None);
        };

        let Some(row) = self.read(Mode::Values, |lexer| read_row(lexer, start))? else {
            self.state = State::Outside;
            return Ok(None);
        };
        self.state = State::Rows {
            start: if start == Start::Set {
                Start::Set
            } else {
                Start::Bracket
            },
            expected: false,
        };
        let record = self
            .target
            .table
            .map(|table| self.make_record(table, &row, start));
        self.advance(row.length.max(1).min(self.rest().len()));
        Ok(record)
    }

    fn make_record(&mut self, table: usize, row: &Row, start: Start) -> Record {
        let ptr = self.ptr();
        let rest = &self.text[self.pos..];
        let raw = rest[..row.length].trim_end();
        let mut issues = std::mem::take(&mut self.issues);
        if !row.fixes.is_empty() {
            let fix = row.fixes.join(", ");
            issues.push(Issue::new(IssueType::BROKEN, ptr.clone(), fix, raw));
        }

        let dialect = self.dialect;
        let columns = &mut self.tables[table].columns;
        if start == Start::Set {
            let pairs: Vec<Pair> = row
                .values
                .iter()
                .map(|value| {
                    let part = &rest[value.start..value.end];
                    let (name, text) = split_set(part, dialect);
                    (
                        Cow::Owned(same_column(columns, &self.target.renamed, &name)),
                        Cow::Owned(text),
                    )
                })
                .collect();
            return columns.record(pairs, raw, ptr, issues);
        }

        let values = row
            .values
            .iter()
            .map(|value| value_text(rest, value, dialect));
        make_record(
            columns,
            &self.target.keys,
            values.collect(),
            raw,
            ptr,
            issues,
        )
    }

    /// Reads the next line of a COPY, or finds its end.
    fn next_line(&mut self, format: &CopyFormat) -> Result<Option<Record>, ReadError> {
        let length = loop {
            if let Some(length) = format.row_length(self.rest(), self.at_end()) {
                break length;
            }
            self.fill()?;
        };
        let rest = &self.text[self.pos..];
        let raw = &rest[..length];
        let size = (length + 1).min(rest.len());

        if raw == "\\." || size == 0 {
            if size == 0 && self.target.table.is_some() {
                self.issue(IssueType::BROKEN, "the end of the rows is missing", "");
            }
            self.advance(size);
            self.fresh = true;
            self.state = State::Outside;
            return Ok(None);
        }

        let width = match self.target.keys.len() {
            0 => self
                .target
                .table
                .map_or(0, |t| self.tables[t].columns.names().len()),
            keys => keys,
        };
        // Without the line \. at the end, the next statements look like rows.
        let words = [
            "COPY ",
            "INSERT INTO ",
            "CREATE ",
            "ALTER ",
            "SET ",
            "SELECT ",
            "-- ",
        ];
        if width > 1
            && !raw.contains(&format.delimiter)
            && words.iter().any(|word| starts_with(raw, word))
        {
            if self.target.table.is_some() {
                self.issue(IssueType::BROKEN, "added the missing end of the rows", "");
            }
            self.fresh = true;
            self.state = State::Outside;
            return Ok(None);
        }

        let ptr = self.ptr();
        let rest = &self.text[self.pos..];
        let raw = &rest[..length];
        let record = self.target.table.map(|table| {
            let columns = &mut self.tables[table].columns;
            let values = format.values(raw).into_iter().map(Cow::Owned).collect();
            let issues = std::mem::take(&mut self.issues);
            make_record(columns, &self.target.keys, values, raw, ptr, issues)
        });
        self.advance(size);
        Ok(record)
    }
}

/// "ID" and "id" are the same column in SQL.
fn same_column(columns: &Columns, renamed: &[(String, String)], key: &str) -> String {
    let lower = key.to_lowercase();
    if let Some((_, column)) = renamed.iter().find(|(now, _)| now.to_lowercase() == lower) {
        return column.clone();
    }
    let names = columns.names();
    let exact = names.iter().find(|name| *name == key);
    let same = || {
        let key = key.to_lowercase();
        names.iter().find(|name| name.to_lowercase() == key)
    };
    exact.or_else(same).map_or(key, String::as_str).to_string()
}

/// Splits name =  'ali'.
fn split_set(part: &str, dialect: Dialect) -> (String, String) {
    let mut lexer = Lexer {
        text: part,
        pos: 0,
        at_end: true,
        fresh: false,
        dialect,
        mode: Mode::Statement,
    };
    let mut name = String::new();
    while let Ok(token) = lexer.next() {
        if token.is('=') {
            break;
        }
        name = name_text(part, &token);
    }
    let text = format!("({})", &part[lexer.pos..]);
    let lexer = Lexer {
        text: &text,
        pos: 0,
        mode: Mode::Values,
        ..lexer
    };
    let value = read_row(lexer, Start::Bracket).ok();
    let value = value.and_then(|row| Some(value_text(&text, row.values.first()?, dialect).into()));
    (name, value.unwrap_or_default())
}

fn make_record(
    columns: &mut Columns,
    keys: &[String],
    mut values: Vec<Cow<str>>,
    raw: &str,
    ptr: Pointer,
    mut issues: Vec<Issue>,
) -> Record {
    if keys.is_empty() {
        // Nothing names the columns, so they are counted.
        if columns.names().is_empty() {
            let names = (1..=values.len()).map(|n| Cow::Owned(format!("column_{n}")));
            columns.place(names.map(|name| (name, Cow::Borrowed(""))).collect());
        }
        if values.is_empty() {
            return columns.record(Vec::new(), raw, ptr, issues);
        }
        return Record {
            ptr,
            values: values.into_iter().map(Cow::into_owned).collect(),
            raw: raw.to_string(),
            issues,
        };
    }

    if values.len() < keys.len() && !values.is_empty() {
        let fix = format!("filled {} missing", keys.len() - values.len());
        issues.push(Issue::new(IssueType::SHORT, ptr.clone(), fix, raw));
    }
    let extra = values.split_off(values.len().min(keys.len()));
    let names = keys.iter().map(|key| Cow::Borrowed(key.as_str()));
    let mut record = columns.record(names.zip(values).collect(), raw, ptr, issues);
    record.values.extend(extra.into_iter().map(Cow::into_owned));
    record
}

impl Parser for SqlParser {
    /// Grows when another INSERT names more columns.
    fn headers(&self) -> &[String] {
        let table = self.tables.get(self.current);
        table.map_or(&[], |table| table.columns.names())
    }

    fn header_line(&self) -> usize {
        1
    }

    fn header_issues(&self) -> &[Issue] {
        match self.current {
            0 => &self.header_issues,
            _ => &[],
        }
    }

    fn table(&self) -> usize {
        self.current
    }

    fn table_name(&self) -> Option<Arc<str>> {
        let table = self.tables.get(self.current);
        table.map(|table| table.text.clone())
    }

    fn more_tables(&self) -> bool {
        self.asked.is_none()
    }

    fn damage(&self) -> Option<(usize, &str)> {
        self.input.damage()
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        let first = self.tables.first();
        vec![
            ("encoding", self.input.encoding().to_string()),
            (
                "list_name",
                first.map_or(String::new(), |t| t.text.to_string()),
            ),
        ]
    }
}

impl Iterator for SqlParser {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_record().transpose()
    }
}
