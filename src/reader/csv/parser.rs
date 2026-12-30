use std::sync::Arc;

use super::detector::{self, SAMPLE_LINES};
use super::spliter::Spliter;
use super::table_start;
use crate::primitives::{Dialect, Issue, IssueType, Pointer, ReadOptions, Record, Source};
use crate::reader::text::{Line, TextReader};
use crate::reader::{Parser, ReadError};

/// A quoted value can continue over this many extra lines.
const MAX_QUOTED_LINES: usize = 100;

pub struct CsvParser {
    table: Arc<str>,
    dialect: Dialect,
    headers: Vec<String>,
    header_line: usize,
    comment: Option<String>,
    quoted_lines: bool, // whole lines are in quotes, like "1,ali"
    header_issues: Vec<Issue>,
    text: TextReader,
}

impl CsvParser {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let options = &source.options;
        if options.delimiter.as_deref() == Some("") {
            return Err(ReadError::EmptyOption("delimiter"));
        }
        if options.comment.as_deref() == Some("") {
            return Err(ReadError::EmptyOption("comment"));
        }

        let mut text = TextReader::open(&source.path, options.encoding.as_deref())?;
        let mut delimiter = options.delimiter.clone();
        let mut skipped = Vec::new();

        match options.skip_rows {
            Some(count) => {
                for _ in 0..count {
                    match text.next_line() {
                        Some(line) => line?,
                        None => break,
                    };
                }
            }
            None => {
                if let Some(first) = text.peek(1)?.first()
                    && let Some(named) = table_start::named_delimiter(first)
                {
                    delimiter.get_or_insert(named.to_string());
                    skipped.extend(text.next_line().transpose()?.map(|line| (1, line)));
                }

                let options = ReadOptions {
                    delimiter: delimiter.clone(),
                    ..options.clone()
                };
                let sample = text.peek(SAMPLE_LINES)?;
                let above = if detector::open_quoted_lines(&sample, &options).is_some() {
                    0
                } else {
                    let dialect = detector::detect(&sample, &options);
                    table_start::find(&sample, &dialect, &options.null_values)
                };
                for _ in 0..above {
                    let line = text.next_line().transpose()?;
                    skipped.extend(line.map(|line| (text.line(), line)));
                }
            }
        }

        let options = &ReadOptions {
            delimiter,
            ..options.clone()
        };
        let sample = text.peek(SAMPLE_LINES)?;
        let opened = detector::open_quoted_lines(&sample, options);
        let dialect = match &opened {
            Some(lines) => {
                let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
                let options = ReadOptions {
                    quote: options.quote.or(detector::detect(&sample, options).quote),
                    ..options.clone()
                };
                detector::detect(&lines, &options)
            }
            None => detector::detect(&sample, options),
        };
        let quoted_lines = opened.is_some();

        let mut parser = Self {
            table: source.table.as_str().into(),
            dialect,
            headers: Vec::new(),
            header_line: 1,
            comment: options.comment.clone(),
            quoted_lines,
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

        if parser.quoted_lines {
            parser.header_issues.push(Issue::new(
                IssueType::QUOTES,
                Pointer::new(parser.table.clone(), parser.text.line() + 1),
                "removed quotes around whole lines",
                "",
            ));
        }

        for (number, line) in skipped {
            let values = line.text.replace(&parser.dialect.delimiter, "");
            let issue_type = if values.trim().is_empty() {
                IssueType::BLANK
            } else {
                IssueType::SKIPPED
            };
            parser.header_issues.push(Issue::new(
                issue_type,
                Pointer::new(parser.table.clone(), number),
                "skipped above the table",
                line.text,
            ));
        }

        // The header is the first line that is not blank.
        while parser.dialect.has_header
            && parser.headers.is_empty()
            && let Some(record) = parser.next()
        {
            let record = record?;
            parser.header_issues.extend(record.issues);

            if record.values.is_empty() {
                continue; // a comment
            }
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
        line.problem.as_ref().map(|problem| {
            Issue::new(
                IssueType::ENCODING,
                Pointer::new(self.table.clone(), self.text.line()),
                problem.as_str(),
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

        if let Some(comment) = &self.comment
            && first.text.trim_start().starts_with(comment)
        {
            issues.push(Issue::new(
                IssueType::SKIPPED,
                ptr.clone(),
                "skipped comment",
                first.text.clone(),
            ));
            return Some(Ok(Record {
                ptr,
                values: Vec::new(),
                raw: first.text,
                issues,
            }));
        }

        let mut spliter = Spliter::new(&self.dialect);
        spliter.feed(&first.text);
        let starts_quoted = spliter.in_quotes() || spliter.after_quotes;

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

        let text_after_quotes = spliter.text_after_quotes;
        let mut values = spliter.finish();
        if self.quoted_lines && starts_quoted && !text_after_quotes && values.len() == 1 {
            let mut inside = Spliter::new(&self.dialect);
            inside.feed(&values[0]);
            if !inside.in_quotes() && !inside.broken_quotes {
                values = inside.finish();
            }
        }

        Some(Ok(Record {
            ptr,
            values,
            raw,
            issues,
        }))
    }
}
