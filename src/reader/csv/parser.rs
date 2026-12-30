use std::{
    collections::VecDeque,
    fs::File,
    io::{self, BufRead, BufReader, Lines},
};

use super::spliter::Spliter;
use crate::primitives::{Dialect, Issue, IssueType, Pointer, Record, Source};
use crate::reader::{Parser, ReadError};

/// A quoted value can continue over this many extra lines.
const MAX_QUOTED_LINES: usize = 100;

pub struct CsvParser {
    table: String,
    dialect: Dialect,
    headers: Vec<String>,
    header_issues: Vec<Issue>,
    lines: Lines<BufReader<File>>,
    pending: VecDeque<String>, // lines to read again
    line: usize,
}

impl CsvParser {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let mut parser = Self {
            table: source.table.clone(),
            dialect: source.options.dialect.clone().unwrap_or_default(),
            headers: Vec::new(),
            header_issues: Vec::new(),
            lines: BufReader::new(File::open(&source.path)?).lines(),
            pending: VecDeque::new(),
            line: 0,
        };

        if parser.dialect.has_header
            && let Some(first) = parser.next()
        {
            let first_line = first?;
            parser.headers = first_line.values;
            parser.header_issues = first_line.issues;
        }

        Ok(parser)
    }
    fn next_line(&mut self) -> Option<io::Result<String>> {
        let line = match self.pending.pop_front() {
            Some(line) => Ok(line),
            None => self.lines.next()?,
        };
        self.line += 1;
        Some(line)
    }
}

impl Parser for CsvParser {
    fn headers(&self) -> &[String] {
        &self.headers
    }

    fn header_issues(&self) -> &[Issue] {
        &self.header_issues
    }
}

impl Iterator for CsvParser {
    type Item = Result<Record, ReadError>;
    fn next(&mut self) -> Option<Self::Item> {
        let first = match self.next_line()? {
            Ok(line) => line,
            Err(error) => return Some(Err(error.into())),
        };
        let ptr = Pointer::new(self.table.clone(), self.line);

        let mut spliter = Spliter::new(&self.dialect);
        spliter.feed(&first);

        // A quoted value can continue on the next lines, up to the limit.
        let mut extra = Vec::new();
        while spliter.in_quotes() && extra.len() < MAX_QUOTED_LINES {
            match self.next_line() {
                Some(Ok(line)) => {
                    spliter.feed("\n");
                    spliter.feed(&line);
                    extra.push(line);
                }
                Some(Err(error)) => return Some(Err(error.into())),
                None => break,
            }
        }

        // The quote never closed: put the lines back and keep the quote as text.
        if spliter.in_quotes() {
            self.line -= extra.len();
            for line in extra.into_iter().rev() {
                self.pending.push_front(line);
            }

            let no_quotes = Dialect {
                quote: None,
                ..self.dialect.clone()
            };
            let mut spliter = Spliter::new(&no_quotes);
            spliter.feed(&first);

            let issue = Issue::new(
                IssueType::QUOTES,
                ptr.clone(),
                "kept quote as text",
                first.clone(),
            );
            return Some(Ok(Record {
                ptr,
                values: spliter.finish(),
                raw: first,
                issues: vec![issue],
            }));
        }

        let mut raw = first;
        for line in extra {
            raw.push('\n');
            raw.push_str(&line);
        }

        Some(Ok(Record {
            ptr,
            values: spliter.finish(),
            raw,
            issues: Vec::new(),
        }))
    }
}
