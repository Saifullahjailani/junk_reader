use std::collections::VecDeque;
use std::fs::File;
use std::sync::Arc;

use super::sheet::{SheetRow, SheetRows, open_workbook, sheet_names};
use super::table::{Table, find_table};
use crate::primitives::{Issue, IssueType, Pointer, ReadOptions, Record, Source};
use crate::reader::ReadError;
use crate::reader::file::Parser;
use crate::reader::file::columns::skipped_record;

/// How many rows are used to find the table and its header.
const SAMPLE_ROWS: usize = 100;

pub struct ExcelParser {
    options: ReadOptions,
    first_sheet: String,
    /// How many sheets with values were found.
    count: usize,
    table: Arc<str>, // the name of the sheet

    rows: SheetRows,
    pending: VecDeque<SheetRow>, // rows that were read to find the table
    failed: Option<String>,
    found: Table,
    headers: Vec<String>,
    header_line: usize,
    header_issues: Vec<Issue>,
    last_line: usize,
    ready: VecDeque<Record>,
}

impl ExcelParser {
    pub fn open(source: &Source, file: File) -> Result<Self, ReadError> {
        let options = &source.options;
        if options.comment.as_deref() == Some("") {
            return Err(ReadError::EmptyOption("comment"));
        }

        let workbook = open_workbook(file)?;
        let names = sheet_names(&workbook, options.sheet.as_deref())?;
        let first_sheet = names.first().cloned().unwrap_or_default();
        let mut parser = Self {
            options: options.clone(),
            table: first_sheet.as_str().into(),
            first_sheet,
            count: 0,
            rows: SheetRows::start(workbook, names)?,
            pending: VecDeque::new(),
            failed: None,
            headers: Vec::new(),
            header_line: 1,
            header_issues: Vec::new(),
            last_line: 0,
            ready: VecDeque::new(),
            found: find_table(&[], false, None, &[]),
        };
        if parser.next_sheet() {
            parser.first_sheet = parser.table.to_string();
        }
        Ok(parser)
    }

    /// Goes to the next sheet with values, and finds its table.
    fn next_sheet(&mut self) -> bool {
        let skip = self.options.skip_rows.unwrap_or(0);
        loop {
            let Some(name) = self.rows.next_sheet() else {
                return false;
            };
            while self.pending.len() < SAMPLE_ROWS && self.failed.is_none() {
                match self.rows.next() {
                    Some(Ok(row)) if row.line > skip => self.pending.push_back(row),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => self.failed = Some(error),
                    None => break,
                }
            }
            if !self.pending.is_empty() || self.failed.is_some() {
                self.table = name.into();
                break;
            }
        }

        self.count += 1;
        self.found = find_table(
            self.pending.make_contiguous(),
            self.options.skip_rows.is_none(),
            self.options.has_header,
            &self.options.null_values,
        );
        self.headers.clear();
        self.header_line = 1;
        self.header_issues.clear();
        self.last_line = skip;
        for _ in 0..self.found.above {
            let Some(row) = self.pending.pop_front() else {
                break;
            };
            let blank = self.blank_rows(row.line);
            self.header_issues.extend(blank);
            let fix = "skipped above the table";
            let issue = self.issue(IssueType::SKIPPED, row.line, fix, &raw_text(&row.cells));
            self.header_issues.push(issue);
        }
        if self.found.has_header {
            self.read_header();
        }
        true
    }

    fn read_header(&mut self) {
        // The comments above the header are not the header.
        while let Some(row) = self.pending.pop_front() {
            let blank = self.blank_rows(row.line);
            self.header_issues.extend(blank);
            if let Some(issue) = self.comment_issue(&row) {
                self.header_issues.push(issue);
                continue;
            }

            self.header_line = row.line;
            self.headers = self.table_cells(row.cells);
            // Values beside the table are not column names.
            self.headers.truncate(self.found.width);
            return;
        }
    }

    fn ptr(&self, line: usize) -> Pointer {
        Pointer::new(self.table.clone(), line)
    }

    fn issue(&self, issue_type: IssueType, line: usize, fix: &str, before: &str) -> Issue {
        Issue::new(issue_type, self.ptr(line), fix, before)
    }

    /// Reports the blank rows before `line` once, and not every one of them.
    fn blank_rows(&mut self, line: usize) -> Option<Issue> {
        let first = self.last_line + 1;
        self.last_line = line;
        let fix = match line.saturating_sub(first) {
            0 => return None,
            1 => "skipped".to_string(),
            count => format!("skipped {count} blank rows"),
        };
        Some(self.issue(IssueType::BLANK, first, &fix, ""))
    }

    fn comment_issue(&self, row: &SheetRow) -> Option<Issue> {
        let comment = self.options.comment.as_ref()?;
        let first = row.cells.iter().find(|cell| !cell.trim().is_empty())?;
        first.trim_start().starts_with(comment).then(|| {
            let raw = raw_text(&row.cells);
            self.issue(IssueType::SKIPPED, row.line, "skipped comment", &raw)
        })
    }

    /// The cells of the table. Excel does not store empty cells at the end, so
    /// a short row is normal. Values outside the table follow at the end.
    fn table_cells(&self, mut cells: Vec<String>) -> Vec<String> {
        let start = self.found.first_column.min(cells.len());
        let mut outside: Vec<String> = cells.drain(..start).collect();
        if cells.len() > self.found.width {
            outside.extend(cells.drain(self.found.width..));
        }
        cells.resize(self.found.width, String::new());
        cells.extend(outside.into_iter().filter(|cell| !cell.trim().is_empty()));
        cells
    }

    fn read_row(&mut self, row: SheetRow) {
        if let Some(issue) = self.blank_rows(row.line) {
            let record = skipped_record(issue.ptr.clone(), vec![issue]);
            self.ready.push_back(record);
        }

        let ptr = self.ptr(row.line);
        if let Some(issue) = self.comment_issue(&row) {
            self.ready.push_back(skipped_record(ptr, vec![issue]));
            return;
        }
        let raw = raw_text(&row.cells);
        self.ready.push_back(Record {
            ptr,
            values: self.table_cells(row.cells),
            raw,
            issues: Vec::new(),
        });
    }
}

/// The row as text, like when you copy it from Excel.
fn raw_text(cells: &[String]) -> String {
    cells.join("\t")
}

impl Parser for ExcelParser {
    fn headers(&self) -> &[String] {
        &self.headers
    }

    fn header_line(&self) -> usize {
        self.header_line
    }

    fn header_issues(&self) -> &[Issue] {
        &self.header_issues
    }

    fn table(&self) -> usize {
        self.count.saturating_sub(1)
    }

    fn table_name(&self) -> Option<Arc<str>> {
        Some(self.table.clone())
    }

    fn more_tables(&self) -> bool {
        self.rows.sheets_left > 0
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        vec![
            ("encoding", "UTF-8".to_string()),
            ("has_header", self.found.has_header.to_string()),
            ("list_name", self.first_sheet.clone()),
        ]
    }
}

impl Iterator for ExcelParser {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(record) = self.ready.pop_front() {
                return Some(Ok(record));
            }
            if let Some(row) = self.pending.pop_front() {
                self.read_row(row);
                continue;
            }

            let error = match self.failed.take() {
                Some(error) => error,
                None => match self.rows.next() {
                    None => {
                        if !self.next_sheet() {
                            return None;
                        }
                        // This record starts the new table.
                        return Some(Ok(skipped_record(self.ptr(1), Vec::new())));
                    }
                    Some(Ok(row)) => {
                        self.read_row(row);
                        continue;
                    }
                    Some(Err(error)) => error,
                },
            };
            // Keep the rows that could be read.
            let line = self.last_line + 1;
            let fix = "stopped, because the rest of the sheet is broken";
            let issue = self.issue(IssueType::UNREADABLE, line, fix, &error);
            return Some(Ok(skipped_record(self.ptr(line), vec![issue])));
        }
    }
}
