use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use super::element::{has_values, read_row, same_name};
use super::lexer::{Lexer, Token};
use super::rows::{RowTag, Rows, find_more_rows, find_next_list, find_rows};
use crate::primitives::{Issue, IssueType, Pointer, Record, Source};
use crate::reader::ReadError;
use crate::reader::file::Parser;
use crate::reader::file::columns::{Columns, skipped_record};
use crate::reader::file::file_kind::Format;
use crate::reader::file::text::TextReader;

/// How much of the file is used to find the tag with the rows.
const SEARCH_BYTES: usize = 1024 * 1024;
/// How much is used to see if another tag holds rows too.
const LOOK_BYTES: usize = 256 * 1024;
/// How many tags are searched for more rows, so strange files stay fast.
const MAX_LOOKS: usize = 1_000;
/// The same for tags with one name.
const MAX_LOOKS_PER_TAG: usize = 3;
/// How much is read at once.
const READ_BYTES: usize = 64 * 1024;
/// After this much text, a tag is not closed but broken.
const MAX_ROW_BYTES: usize = 64 * 1024 * 1024;

/// A table that the user gets.
struct Found {
    name: Arc<str>,
    columns: Columns,
}

/// A tag that holds rows, and the position of its table after the first row.
struct Tag {
    row: RowTag,
    table: Option<usize>,
}

pub struct XmlParser {
    file: Arc<str>,
    input: TextReader,
    /// Text that was read from the file. Everything before `pos` is done.
    text: String,
    pos: usize,
    line: usize, // the line at `pos`
    finished: bool,
    tags: Vec<Tag>,
    /// The tags around all lists, when there are several.
    around: Vec<String>,
    /// How often a tag was searched for rows.
    looks: HashMap<String, usize>,
    /// The tags around the rows that are open now.
    open: Vec<String>,
    tables: Vec<Found>,
    /// The table of the last record.
    current: usize,
    /// Records from before the first row.
    ready: VecDeque<Record>,
    header_issues: Vec<Issue>,
    issues: Vec<Issue>, // for the next record
}

/// Where a tag ends, counted from `pos`.
struct End {
    length: usize,
    broken: bool,
}

enum Step {
    /// The next thing is a row of this tag.
    Row(usize),
    Skipped(Record),
}

fn table_name(row: &RowTag) -> String {
    let mut names = row.parents.clone();
    names.push(row.name.clone());
    names.join(".")
}

/// What stands at `pos`.
enum Next {
    /// A row of this tag.
    Row(usize),
    /// A tag around the rows.
    Parent {
        name: String,
        has_values: bool,
    },
    /// Another tag, which can have rows inside or next to it.
    Other {
        name: String,
        closed: bool,
        has_attributes: bool,
    },
    Close(String),
    Text,
    Nothing,
}

impl XmlParser {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let options = &source.options;
        let named = match &options.encoding {
            Some(name) => Some(name.clone()),
            None => encoding_in_file(source)?,
        };
        let mut input = TextReader::open(source, named.as_deref(), Format::Xml)?;
        for _ in 0..options.skip_rows.unwrap_or(0) {
            if input.next_line().transpose()?.is_none() {
                break;
            }
        }

        let sample = input.peek_bytes(SEARCH_BYTES)?.join("\n");
        let (tags, around) = match find_rows(&sample) {
            Some(Rows::Tag(row)) => (vec![Tag { row, table: None }], Vec::new()),
            Some(Rows::Lists(around)) => (Vec::new(), around),
            None if sample.trim().is_empty() => (Vec::new(), Vec::new()),
            None => {
                return Err(ReadError::NotATable {
                    kind: "a text file without tags",
                    format: Format::Xml,
                    path: source.path.display().to_string(),
                });
            }
        };

        let file: Arc<str> = source.table.as_str().into();
        let mut parser = Self {
            header_issues: input.guess_issue(&file).into_iter().collect(),
            line: input.line() + 1,
            file,
            input,
            text: String::new(),
            pos: 0,
            finished: false,
            tags,
            around,
            looks: HashMap::new(),
            open: Vec::new(),
            tables: Vec::new(),
            current: 0,
            ready: VecDeque::new(),
            issues: Vec::new(),
        };

        // The name of the first table is needed now.
        while let Some(step) = parser.step()? {
            match step {
                Step::Skipped(record) => parser.ready.push_back(record),
                Step::Row(tag) => {
                    parser.find_table(tag);
                    break;
                }
            }
        }
        if parser.tables.is_empty() {
            let name = parser.tags.first().map(|tag| table_name(&tag.row).into());
            parser.tables.push(Found {
                name: name.unwrap_or_else(|| parser.file.clone()),
                columns: Columns::default(),
            });
        }
        Ok(parser)
    }

    /// Finds the table of a tag, or adds it.
    fn find_table(&mut self, tag: usize) -> usize {
        let tag = &mut self.tags[tag];
        *tag.table.get_or_insert_with(|| {
            self.tables.push(Found {
                name: table_name(&tag.row).into(),
                columns: Columns::default(),
            });
            self.tables.len() - 1
        })
    }

    /// Reads more of the file. False at the end.
    fn fill(&mut self) -> Result<bool, ReadError> {
        self.text.drain(..self.pos);
        self.pos = 0;

        // Read more every time, so a very long row is not searched too often.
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
        Ok(!self.finished || !self.text.is_empty())
    }

    /// True when the text will not get longer.
    fn at_end(&self) -> bool {
        self.finished || self.text.len() - self.pos > MAX_ROW_BYTES
    }

    fn ptr(&self) -> Pointer {
        Pointer::new(self.file.clone(), self.line)
    }

    /// Moves forward, and counts the lines.
    fn advance(&mut self, bytes: usize) {
        let done = &self.text.as_bytes()[self.pos..self.pos + bytes];
        self.line += done.iter().filter(|b| **b == b'\n').count();
        self.pos += bytes;
    }

    /// Finds the end of the tag at `pos`, with everything inside it. `tag` is
    /// given for a row.
    fn find_end(&mut self, tag: Option<usize>) -> Result<End, ReadError> {
        let mut at = 0;
        let mut broken = false;
        let mut open: Vec<(usize, usize)> = Vec::new(); // the names, as places in the text
        let mut next_row = None;

        loop {
            let at_end = self.at_end();
            let rest = &self.text[self.pos..];
            let mut lexer = Lexer::new(rest, at, at_end);
            let Some(token) = lexer.next() else {
                if !at_end {
                    self.fill()?;
                    continue;
                }
                break;
            };

            let start = at;
            at = lexer.pos();
            match token {
                Token::Open { name, closed, .. } => {
                    if start > 0
                        && let Some(row) = self.row_named(name, tag)
                    {
                        // Rows are never inside each other in this file, so the
                        // closing tag is missing.
                        if open.len() == 1 && !row.nested {
                            return Ok(End {
                                length: start,
                                broken: true,
                            });
                        }
                        next_row = next_row.or(Some(start));
                    }
                    if !closed {
                        open.push((start + 1, start + 1 + name.len()));
                    }
                }
                Token::Close(name) => {
                    let is_open = |(from, to): &(usize, usize)| same_name(&rest[*from..*to], name);
                    if let Some(index) = open.iter().rposition(is_open) {
                        broken |= index + 1 < open.len();
                        open.truncate(index);
                    } else if self.open.iter().any(|parent| same_name(parent, name)) {
                        // </users> before </user>
                        let length = next_row.unwrap_or_else(|| self.cut_row(start, tag));
                        return Ok(End {
                            length,
                            broken: true,
                        });
                    } else {
                        broken = true;
                        if open.len() == 1 && self.row_named(name, tag).is_some() {
                            open.clear(); // <usr>...</user>
                        }
                    }
                }
                Token::Stray | Token::Unclosed | Token::Cut => broken = true,
                Token::Text(_) | Token::Raw(_) | Token::Nothing => {}
            }
            if open.is_empty() {
                return Ok(End { length: at, broken });
            }
        }

        // The file ended first. A row that was never closed must not hide the
        // rows after it.
        let length = self.text.len() - self.pos;
        Ok(End {
            length: next_row.unwrap_or_else(|| self.cut_row(length, tag)),
            broken: true,
        })
    }

    /// The last row of a list was never closed, so it can hold the next list.
    /// Gives the length without that list.
    fn cut_row(&self, length: usize, tag: Option<usize>) -> usize {
        let table = tag.and_then(|tag| self.tags[tag].table);
        let columns = table.map(|table| self.tables[table].columns.names());
        let Some(columns) = columns.filter(|columns| !columns.is_empty()) else {
            return length; // the first row, so this can be one of its values
        };
        let row = &self.text[self.pos..self.pos + length];
        let is_column = |name: &str| columns.iter().any(|column| column == name);
        find_next_list(row, is_column).unwrap_or(length)
    }

    /// The row with this name at this place in the file. Inside a row, only
    /// another row of the same list counts.
    fn row_named(&self, name: &str, tag: Option<usize>) -> Option<&RowTag> {
        let tags = match tag {
            Some(tag) => &self.tags[tag..=tag],
            None => &self.tags[..],
        };
        let mut rows = tags.iter().map(|tag| &tag.row);
        rows.find(|row| row.name == name && row.parents == self.open)
    }

    /// True for a tag around rows.
    fn is_parent(&self, name: &str) -> bool {
        let depth = self.open.len();
        let mut paths = self.tags.iter().map(|tag| &tag.row.parents);
        let fits = |path: &Vec<String>| {
            path.get(depth).is_some_and(|parent| parent == name) && path[..depth] == self.open
        };
        paths.any(fits) || fits(&self.around)
    }

    /// Searches a tag for rows that are not known yet. True when it has some.
    fn find_more(&mut self, name: &str) -> Result<bool, ReadError> {
        let mut path = self.open.join(".");
        path.push('.');
        path.push_str(name);
        if self.looks.values().sum::<usize>() >= MAX_LOOKS {
            return Ok(false);
        }
        let looks = self.looks.entry(path).or_default();
        *looks += 1;
        if *looks > MAX_LOOKS_PER_TAG {
            return Ok(false);
        }

        while !self.at_end() && self.text.len() - self.pos < LOOK_BYTES {
            self.fill()?;
        }
        let rest = &self.text[self.pos..];
        let sample = &rest[..rest.floor_char_boundary(LOOK_BYTES)];
        let is_row = |name: &str| self.row_named(name, None).is_some();
        let Some(row) = find_more_rows(sample, &self.open, is_row) else {
            return Ok(false);
        };
        self.tags.push(Tag { row, table: None });
        Ok(true)
    }

    fn look(&self) -> Option<(Next, usize)> {
        let rest = &self.text[self.pos..];
        let mut lexer = Lexer::new(rest, 0, self.at_end());
        let next = match lexer.next()? {
            Token::Open {
                name,
                attributes,
                closed,
            } => {
                let is_row = |tag: &Tag| tag.row.name == name && tag.row.parents == self.open;
                if let Some(tag) = self.tags.iter().position(is_row) {
                    Next::Row(tag)
                } else if !closed && self.is_parent(name) {
                    Next::Parent {
                        name: name.to_string(),
                        has_values: has_values(attributes),
                    }
                } else {
                    Next::Other {
                        name: name.to_string(),
                        closed,
                        has_attributes: !attributes.trim().is_empty(),
                    }
                }
            }
            Token::Close(name) => Next::Close(name.to_string()),
            Token::Text(text) if text.trim().is_empty() => Next::Nothing,
            Token::Text(_) | Token::Raw(_) | Token::Stray | Token::Unclosed | Token::Cut => {
                Next::Text
            }
            Token::Nothing => Next::Nothing,
        };
        Some((next, lexer.pos()))
    }

    /// Reads until the next record. `None` at the end of the file.
    fn next_record(&mut self) -> Result<Option<Record>, ReadError> {
        if let Some(record) = self.ready.pop_front() {
            return Ok(Some(record));
        }
        Ok(match self.step()? {
            Some(Step::Row(tag)) => Some(self.read_row(tag)?),
            Some(Step::Skipped(record)) => Some(record),
            None => None,
        })
    }

    /// Goes to the next row, or skips something else.
    fn step(&mut self) -> Result<Option<Step>, ReadError> {
        loop {
            let Some((next, length)) = self.look() else {
                if self.finished {
                    let issues = std::mem::take(&mut self.issues);
                    let ptr = self.ptr();
                    return Ok(
                        (!issues.is_empty()).then(|| Step::Skipped(skipped_record(ptr, issues)))
                    );
                }
                self.fill()?;
                continue;
            };

            match next {
                Next::Row(tag) => return Ok(Some(Step::Row(tag))),
                Next::Nothing => self.advance(length),
                Next::Parent { name, has_values } => {
                    self.open.push(name);
                    if has_values {
                        let fix = "skipped the values around the rows";
                        return Ok(Some(Step::Skipped(self.skip(length, fix))));
                    }
                    self.advance(length);
                }
                Next::Close(name) => {
                    let found = self.open.iter().rposition(|open| same_name(open, &name));
                    let Some(index) = found else {
                        return Ok(Some(Step::Skipped(
                            self.skip(length, "skipped an extra closing tag"),
                        )));
                    };
                    self.open.truncate(index);
                    self.advance(length);
                }
                Next::Text => {
                    let fix = "skipped text outside the rows";
                    return Ok(Some(Step::Skipped(self.skip(length, fix))));
                }
                Next::Other {
                    name,
                    closed,
                    has_attributes,
                } => {
                    // Only a value, like <page>1</page>, holds no rows.
                    let has_parts = has_attributes || !closed && self.has_tags(length)?;
                    if has_parts && self.find_more(&name)? {
                        continue;
                    }
                    let end = self.find_end(None)?;
                    let (pairs, _) = read_row(&self.text[self.pos..self.pos + end.length]);
                    if end.broken || pairs.iter().any(|(_, value)| !value.trim().is_empty()) {
                        let fix = "skipped the values around the rows";
                        return Ok(Some(Step::Skipped(self.skip(end.length, fix))));
                    }
                    self.advance(end.length);
                }
            }
        }
    }

    /// True when another tag is opened before this one is closed.
    fn has_tags(&mut self, start: usize) -> Result<bool, ReadError> {
        let mut at = start;
        loop {
            let at_end = self.at_end();
            let mut lexer = Lexer::new(&self.text[self.pos..], at, at_end);
            match lexer.next() {
                Some(Token::Open { .. }) => return Ok(true),
                Some(Token::Close(_)) => return Ok(false),
                Some(_) => at = lexer.pos(),
                None if at_end => return Ok(false),
                None => {
                    self.fill()?;
                }
            }
        }
    }

    fn skip(&mut self, mut length: usize, fix: &str) -> Record {
        // The issue names the line where the text is, not the empty one before.
        let text = &self.text[self.pos..self.pos + length];
        let spaces = text.len() - text.trim_start().len();
        self.advance(spaces);
        length -= spaces;

        let ptr = self.ptr();
        let before = self.text[self.pos..self.pos + length].trim();
        let mut issues = std::mem::take(&mut self.issues);
        issues.push(Issue::new(IssueType::SKIPPED, ptr.clone(), fix, before));
        self.advance(length);
        skipped_record(ptr, issues)
    }

    fn read_row(&mut self, tag: usize) -> Result<Record, ReadError> {
        let end = self.find_end(Some(tag))?;
        self.current = self.find_table(tag);
        let table = &mut self.tables[self.current];
        let ptr = Pointer::new(table.name.clone(), self.line);
        let raw = self.text[self.pos..self.pos + end.length].trim_end();
        let (pairs, fixes) = read_row(raw);

        let mut issues = std::mem::take(&mut self.issues);
        if !fixes.is_empty() {
            let fix = fixes.join(", ");
            issues.push(Issue::new(IssueType::BROKEN, ptr.clone(), fix, raw));
        }
        let record = table.columns.record(pairs, raw, ptr, issues);
        self.advance(end.length);
        Ok(record)
    }
}

/// Reads encoding="..." from the first line of the file.
fn encoding_in_file(source: &Source) -> Result<Option<String>, ReadError> {
    use std::io::Read;

    let mut start = Vec::new();
    if let Ok((file, _)) =
        crate::reader::file::input::open_file(&source.path, source.options.max_unpacked_bytes)
    {
        file.take(200).read_to_end(&mut start)?;
    }
    let start = String::from_utf8_lossy(&start);
    let Some((first, _)) = start.split_once("?>") else {
        return Ok(None);
    };
    let name = first.split_once("encoding").and_then(|(_, after)| {
        let after = after.trim_start().strip_prefix('=')?.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        after[1..].split_once(quote).map(|(name, _)| name)
    });

    // This text could be read, so the file is not UTF-16. Unknown names and
    // UTF-8 are left to the normal detection.
    let encoding = name.and_then(|name| encoding_rs::Encoding::for_label(name.as_bytes()));
    Ok(encoding
        .filter(|e| e.is_ascii_compatible() && *e != encoding_rs::UTF_8)
        .map(|e| e.name().to_string()))
}

impl Parser for XmlParser {
    /// Grows while the file is being read.
    fn headers(&self) -> &[String] {
        self.tables[self.current].columns.names()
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
        Some(self.tables[self.current].name.clone())
    }

    fn more_tables(&self) -> bool {
        true
    }

    fn damage(&self) -> Option<(usize, &str)> {
        self.input.damage()
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        vec![
            ("encoding", self.input.encoding().to_string()),
            ("list_name", self.tables[0].name.to_string()),
        ]
    }
}

impl Iterator for XmlParser {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_record().transpose()
    }
}
