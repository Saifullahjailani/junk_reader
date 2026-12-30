use std::sync::Arc;

use super::detector::{self, SAMPLE_LINES};
use super::spliter::Spliter;
use crate::primitives::{Dialect, Issue, IssueType, Pointer, Record, Source};
use crate::reader::text::{Line, TextReader};
use crate::reader::{Parser, ReadError};

/// A quoted value can continue over this many extra lines.
const MAX_QUOTED_LINES: usize = 100;

pub struct CsvParser {
    table: Arc<str>,
    dialect: Dialect,
    headers: Vec<String>,
    header_line: usize,
    header_issues: Vec<Issue>,
    text: TextReader,
}

impl CsvParser {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let options = &source.options;
        let mut text = TextReader::open(&source.path, options.encoding.as_deref())?;
        for _ in 0..options.skip_rows {
            match text.next_line() {
                Some(line) => line?,
                None => break,
            };
        }
        let dialect = detector::detect(&text.peek(SAMPLE_LINES)?, options);

        let mut parser = Self {
            table: source.table.as_str().into(),
            dialect,
            headers: Vec::new(),
            header_line: 1,
            header_issues: Vec::new(),
            text,
        };

        if parser.text.guessed() {
            parser.header_issues.push(Issue::new(
                IssueType::ENCODING,
                Pointer::new(parser.table.clone(), 1),
                format!("guessed {} for the whole file", parser.text.encoding()),
                "",
            ));
        }

        // The header is the first line that is not blank.
        while parser.dialect.has_header
            && parser.headers.is_empty()
            && let Some(record) = parser.next()
        {
            let record = record?;
            parser.header_issues.extend(record.issues);

            if record.values.iter().all(|value| value.trim().is_empty()) {
                let issue = Issue::new(IssueType::BLANK, record.ptr, "skipped", record.raw);
                parser.header_issues.push(issue);
            } else {
                parser.header_line = record.ptr.line;
                parser.headers = record.values;
            }
        }

        Ok(parser)
    }

    fn encoding_issue(&self, line: &Line) -> Option<Issue> {
        line.problem.map(|problem| {
            Issue::new(
                IssueType::ENCODING,
                Pointer::new(self.table.clone(), self.text.line()),
                problem,
                line.text.clone(),
            )
        })
    }
}

impl Parser for CsvParser {
    fn headers(&self) -> &[String] {
        &self.headers
    }

    fn header_line(&self) -> usize {
        self.header_line
    }

    fn header_issues(&self) -> &[Issue] {
        &self.header_issues
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        vec![
            ("encoding", self.text.encoding().to_string()),
            ("delimiter", self.dialect.delimiter.clone()),
            ("has_header", self.dialect.has_header.to_string()),
            (
                "quote",
                self.dialect.quote.map(String::from).unwrap_or_default(),
            ),
        ]
    }
}

impl Iterator for CsvParser {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        let first = match self.text.next_line()? {
            Ok(line) => line,
            Err(error) => return Some(Err(error.into())),
        };
        let ptr = Pointer::new(self.table.clone(), self.text.line());
        let mut issues: Vec<Issue> = self.encoding_issue(&first).into_iter().collect();

        let mut spliter = Spliter::new(&self.dialect);
        spliter.feed(&first.text);

        // A quoted value can continue on the next lines, up to the limit.
        let mut extra = Vec::new();
        let mut extra_issues = Vec::new();
        while spliter.in_quotes() && extra.len() < MAX_QUOTED_LINES {
            match self.text.next_line() {
                Some(Ok(line)) => {
                    spliter.feed("\n");
                    spliter.feed(&line.text);
                    extra_issues.extend(self.encoding_issue(&line));
                    extra.push(line);
                }
                Some(Err(error)) => return Some(Err(error.into())),
                None => break,
            }
        }

        // The quote never closed, or it closed at the start of another quoted
        // value, as in 1,"ali and then 3,"omar". Put the lines back and keep the quote as text.
        if spliter.in_quotes() || spliter.broken_quotes {
            self.text.put_back(extra);

            let no_quotes = Dialect {
                quote: None,
                ..self.dialect.clone()
            };
            let mut spliter = Spliter::new(&no_quotes);
            spliter.feed(&first.text);

            issues.push(Issue::new(
                IssueType::QUOTES,
                ptr.clone(),
                "kept quote as text",
                first.text.clone(),
            ));
            return Some(Ok(Record {
                ptr,
                values: spliter.finish(),
                raw: first.text,
                issues,
            }));
        }

        if spliter.text_after_quotes {
            issues.push(Issue::new(
                IssueType::QUOTES,
                ptr.clone(),
                "kept text after quotes",
                first.text.clone(),
            ));
        }

        issues.extend(extra_issues);
        let mut raw = first.text;
        for line in extra {
            raw.push('\n');
            raw.push_str(&line.text);
        }

        Some(Ok(Record {
            ptr,
            values: spliter.finish(),
            raw,
            issues,
        }))
    }
}
