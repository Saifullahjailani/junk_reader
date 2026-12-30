use std::sync::Arc;

use super::element::{has_values, read_row, same_name};
use super::lexer::{Lexer, Token};
use super::rows::{RowTag, find_row_tag};
use crate::primitives::{Issue, IssueType, Pointer, Record, Source};
use crate::reader::columns::{Columns, skipped_record};
use crate::reader::file_kind::Format;
use crate::reader::text::TextReader;
use crate::reader::{Parser, ReadError};

/// How much of the file is used to find the tag with the rows.
const SEARCH_BYTES: usize = 1024 * 1024;
/// How much is read at once.
const READ_BYTES: usize = 64 * 1024;
/// After this much text, a tag is not closed but broken.
const MAX_ROW_BYTES: usize = 64 * 1024 * 1024;

pub struct XmlParser {
    table: Arc<str>,
    input: TextReader,
    /// Text that was read from the file. Everything before `pos` is done.
    text: String,
    pos: usize,
    line: usize, // the line at `pos`
    finished: bool,
    row: RowTag,
    /// The tags around the rows that are open now.
    open: Vec<String>,
    columns: Columns,
    header_issues: Vec<Issue>,
    issues: Vec<Issue>, // for the next record
}

/// Where a tag ends, counted from `pos`.
struct End {
    length: usize,
    broken: bool,
}

/// What stands at `pos`.
enum Next {
    Row,
    /// A tag around the rows.
    Parent {
        name: String,
        has_values: bool,
    },
    /// A tag that is not a part of any row.
    Other,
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
        let mut input = TextReader::open(&source.path, named.as_deref(), Format::Xml)?;
        for _ in 0..options.skip_rows.unwrap_or(0) {
            if input.next_line().transpose()?.is_none() {
                break;
            }
        }

        let sample = input.peek_bytes(SEARCH_BYTES)?.join("\n");
        let row = match find_row_tag(&sample) {
            Some(row) => row,
            None if sample.trim().is_empty() => RowTag {
                parents: Vec::new(),
                name: String::new(),
                nested: false,
            },
            None => {
                return Err(ReadError::NotATable {
                    kind: "a text file without tags",
                    format: Format::Xml,
                    path: source.path.display().to_string(),
                });
            }
        };

        let table: Arc<str> = source.table.as_str().into();
        Ok(Self {
            header_issues: input.guess_issue(&table).into_iter().collect(),
            line: input.line() + 1,
            table,
            input,
            text: String::new(),
            pos: 0,
            finished: false,
            row,
            open: Vec::new(),
            columns: Columns::default(),
            issues: Vec::new(),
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
                    self.issues
                        .extend(self.input.line_issue(&self.table, &line));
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
        Pointer::new(self.table.clone(), self.line)
    }

    /// Moves forward, and counts the lines.
    fn advance(&mut self, bytes: usize) {
        let done = &self.text.as_bytes()[self.pos..self.pos + bytes];
        self.line += done.iter().filter(|b| **b == b'\n').count();
        self.pos += bytes;
    }

    /// Finds the end of the tag at `pos`, with everything inside it.
    fn find_end(&mut self) -> Result<End, ReadError> {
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
                    if start > 0 && name == self.row.name {
                        // Rows are never inside each other in this file, so the
                        // closing tag is missing.
                        if open.len() == 1 && !self.row.nested {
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
                        return Ok(End {
                            length: next_row.unwrap_or(start),
                            broken: true,
                        });
                    } else {
                        broken = true;
                        if open.len() == 1 && name == self.row.name {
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
        Ok(End {
            length: next_row.unwrap_or(self.text.len() - self.pos),
            broken: true,
        })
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
                let depth = self.open.len();
                if depth == self.row.parents.len() && name == self.row.name {
                    Next::Row
                } else if !closed && self.row.parents.get(depth).is_some_and(|p| p == name) {
                    Next::Parent {
                        name: name.to_string(),
                        has_values: has_values(attributes),
                    }
                } else {
                    Next::Other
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
        loop {
            let Some((next, length)) = self.look() else {
                if self.finished {
                    let issues = std::mem::take(&mut self.issues);
                    let ptr = self.ptr();
                    return Ok((!issues.is_empty()).then(|| skipped_record(ptr, issues)));
                }
                self.fill()?;
                continue;
            };

            match next {
                Next::Row => return self.read_row().map(Some),
                Next::Nothing => self.advance(length),
                Next::Parent { name, has_values } => {
                    self.open.push(name);
                    if has_values {
                        return Ok(Some(
                            self.skip(length, "skipped the values around the rows"),
                        ));
                    }
                    self.advance(length);
                }
                Next::Close(name) => {
                    let found = self.open.iter().rposition(|open| same_name(open, &name));
                    let Some(index) = found else {
                        return Ok(Some(self.skip(length, "skipped an extra closing tag")));
                    };
                    self.open.truncate(index);
                    self.advance(length);
                }
                Next::Text => return Ok(Some(self.skip(length, "skipped text outside the rows"))),
                Next::Other => {
                    let end = self.find_end()?;
                    let (pairs, _) = read_row(&self.text[self.pos..self.pos + end.length]);
                    if end.broken || pairs.iter().any(|(_, value)| !value.trim().is_empty()) {
                        let fix = "skipped the values around the rows";
                        return Ok(Some(self.skip(end.length, fix)));
                    }
                    self.advance(end.length);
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

    fn read_row(&mut self) -> Result<Record, ReadError> {
        let end = self.find_end()?;
        let ptr = self.ptr();
        let raw = self.text[self.pos..self.pos + end.length].trim_end();
        let (pairs, fixes) = read_row(raw);

        let mut issues = std::mem::take(&mut self.issues);
        if !fixes.is_empty() {
            let fix = fixes.join(", ");
            issues.push(Issue::new(IssueType::BROKEN, ptr.clone(), fix, raw));
        }
        let record = self.columns.record(pairs, raw, ptr, issues);
        self.advance(end.length);
        Ok(record)
    }
}

/// Reads encoding="..." from the first line of the file.
fn encoding_in_file(source: &Source) -> Result<Option<String>, ReadError> {
    use std::io::Read;

    let mut start = Vec::new();
    if let Ok(file) = std::fs::File::open(&source.path) {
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
        self.columns.names()
    }

    fn header_line(&self) -> usize {
        1
    }

    fn header_issues(&self) -> &[Issue] {
        &self.header_issues
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        let mut names: Vec<&str> = self.row.parents.iter().map(String::as_str).collect();
        names.push(&self.row.name);
        vec![
            ("encoding", self.input.encoding().to_string()),
            ("list_name", names.join(".")),
        ]
    }
}

impl Iterator for XmlParser {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_record().transpose()
    }
}
