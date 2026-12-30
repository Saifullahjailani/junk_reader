use std::collections::VecDeque;
use std::sync::Arc;

use super::balance::Balance;
use super::line::{Object, Stop, only_closes, parse_line, parse_start};
use super::repair::repair;
use super::wrapper::find_list;
use crate::primitives::{Issue, IssueType, Pointer, Record, Source};
use crate::reader::columns::{Columns, skipped_record};
use crate::reader::file_kind::Format;
use crate::reader::text::{Line, TextReader};
use crate::reader::{Parser, ReadError};

/// An object can be written over this many extra lines.
const MAX_OBJECT_LINES: usize = 1_000;
/// A whole JSON file can be one object.
const MAX_JSON_LINES: usize = usize::MAX;
/// After this much text, an object is not closed but broken.
const MAX_OBJECT_BYTES: usize = 64 * 1024 * 1024;
/// How much of the file is searched for the first object, or for a wrapper.
const SEARCH_BYTES: usize = 1024 * 1024;

pub struct JsonlParser {
    table: Arc<str>,
    text: TextReader,
    comment: Option<String>,
    columns: Columns,
    header_issues: Vec<Issue>,
    /// A line can hold several objects. The number is how many columns were
    /// known when the record was made.
    ready: VecDeque<(usize, Record)>,
    max_object_lines: usize,
    /// The key of the list with the rows, when it is inside another object.
    list_name: Option<String>,
    /// How the file ends, when all rows are in one list: ] or }
    last_symbol: Option<char>,
    done: bool,
}

impl JsonlParser {
    pub fn open(source: &Source, format: Format) -> Result<Self, ReadError> {
        let options = &source.options;
        if options.comment.as_deref() == Some("") {
            return Err(ReadError::EmptyOption("comment"));
        }

        let mut text = TextReader::open(&source.path, options.encoding.as_deref(), format)?;
        for _ in 0..options.skip_rows.unwrap_or(0) {
            if text.next_line().transpose()?.is_none() {
                break;
            }
        }

        let sample = text.peek_bytes(SEARCH_BYTES)?;
        let has_text = sample.iter().any(|line| !line.trim().is_empty());
        if has_text && !sample.iter().any(|line| line.contains('{')) && !is_empty_list(&sample) {
            return Err(ReadError::NotATable {
                kind: "a text file without JSON objects",
                format,
                path: source.path.display().to_string(),
            });
        }

        let wrapped = match format {
            Format::Json => find_list(&sample.join("\n")),
            _ => None,
        };
        let before = match &wrapped {
            Some(list) if list.has_other_values => {
                Some(sample.join("\n")[..list.start].to_string())
            }
            _ => None,
        };

        let starts_with_list = || {
            let mut lines = sample.iter().map(|line| line.trim_start());
            let first = lines.find(|line| !line.is_empty());
            first.is_some_and(|line| line.starts_with('['))
        };
        let last_symbol = match (format, &wrapped) {
            (Format::Json, Some(_)) => Some('}'),
            (Format::Json, None) => starts_with_list().then_some(']'),
            _ => None,
        };

        let table: Arc<str> = source.table.as_str().into();
        let mut header_issues: Vec<Issue> = text.guess_issue(&table).into_iter().collect();
        if let Some(before) = before {
            let ptr = Pointer::new(table.clone(), text.line() + 1);
            let fix = "skipped the values before the list";
            header_issues.push(Issue::new(IssueType::SKIPPED, ptr, fix, before));
        }
        if let Some(list) = &wrapped {
            text.skip_bytes(list.start + 1); // the [ too
        }

        Ok(Self {
            header_issues,
            table,
            text,
            comment: options.comment.clone(),
            columns: Columns::default(),
            ready: VecDeque::new(),
            max_object_lines: match format {
                Format::Json => MAX_JSON_LINES,
                _ => MAX_OBJECT_LINES,
            },
            list_name: wrapped.map(|list| list.name),
            last_symbol,
            done: false,
        })
    }

    fn is_comment(&self, line: &str) -> bool {
        let line = line.trim_start();
        let chosen = self.comment.as_ref().is_some_and(|c| line.starts_with(c));
        // No JSON object can start like this.
        chosen || line.starts_with('#') || line.starts_with("//")
    }

    /// Turns one line, or an object of several lines, into records.
    fn read_line(&mut self, line: Line) -> Result<(), ReadError> {
        let ptr = Pointer::new(self.table.clone(), self.text.line());
        let mut issues: Vec<Issue> = self
            .text
            .line_issue(&self.table, &line)
            .into_iter()
            .collect();

        let skipped = if !line.new_line {
            None
        } else if line.text.trim().is_empty() {
            Some((IssueType::BLANK, "skipped"))
        } else if self.is_comment(&line.text) {
            Some((IssueType::SKIPPED, "skipped comment"))
        } else {
            None
        };
        if let Some((issue_type, fix)) = skipped {
            issues.push(Issue::new(issue_type, ptr.clone(), fix, line.text));
            self.ready.push_back((0, skipped_record(ptr, issues)));
            return Ok(());
        }

        let indent = line.text.len() - line.text.trim_start().len();
        let mut rest = line.text.as_str();
        loop {
            let (mut objects, stop) = parse_start(rest, self.list_name.is_some());
            if self.last_symbol.is_some()
                && let Some((index, end)) = hidden_row(&objects)
            {
                let at = objects[index].at;
                objects.truncate(index);
                self.add_objects(objects, &ptr, &mut issues);
                self.repair(&rest[at..at + end], &ptr, &mut issues);
                rest = &rest[at + end..];
                continue;
            }
            if stop == Stop::End
                && let Some(last) = objects.last()
                && let Some(end) = self.swallowed(&rest[last.at..], last.raw.len())?
            {
                let at = last.at;
                objects.pop();
                self.add_objects(objects, &ptr, &mut issues);
                self.repair(&rest[at..at + end], &ptr, &mut issues);
                rest = &rest[at + end..];
                continue;
            }
            self.add_objects(objects, &ptr, &mut issues);

            let (at, cut) = match stop {
                Stop::End => break,
                Stop::ListEnd(at) => {
                    self.finish_list(&rest[at..])?;
                    break;
                }
                Stop::Broken { at, cut, .. } => (at, cut),
            };
            rest = &rest[at..];

            // Repair only this object when more of them follow.
            if let Some(end) = self.broken_end(rest, cut, line.new_line) {
                self.repair(&rest[..end], &ptr, &mut issues);
                rest = &rest[end..];
                continue;
            }

            let joined = self.join_lines(rest, indent, &mut issues)?;
            let text = joined.as_deref().unwrap_or(rest);
            if let Some(end) = self.swallowed(text, text.len())? {
                self.repair(&text[..end], &ptr, &mut issues);
                self.text.put_back(vec![Line {
                    text: text[end..].to_string(),
                    problem: None,
                    new_line: false,
                }]);
                break;
            }
            match parse_line(text) {
                Ok(objects) => self.add_objects(objects, &ptr, &mut issues),
                Err(_) => self.repair(text, &ptr, &mut issues),
            }
            break;
        }

        if !issues.is_empty() {
            self.ready.push_back((0, skipped_record(ptr, issues)));
        }
        Ok(())
    }

    /// The issues of the line go to its next object.
    fn add_objects(&mut self, objects: Vec<Object>, ptr: &Pointer, issues: &mut Vec<Issue>) {
        for object in objects {
            let issues = std::mem::take(issues);
            let record = self
                .columns
                .record(object.pairs, object.raw, ptr.clone(), issues);
            self.ready.push_back((self.columns.names().len(), record));
        }
    }

    fn repair(&mut self, text: &str, ptr: &Pointer, issues: &mut Vec<Issue>) {
        let repaired = repair(text);
        let (issue_type, fix) = if repaired.objects.is_empty() {
            (
                IssueType::SKIPPED,
                "skipped, no JSON object found".to_string(),
            )
        } else {
            (IssueType::BROKEN, repaired.fixes.join(", "))
        };
        issues.push(Issue::new(issue_type, ptr.clone(), fix, text));

        if repaired.objects.is_empty() {
            let issues = std::mem::take(issues);
            self.ready
                .push_back((0, skipped_record(ptr.clone(), issues)));
        }
        self.add_objects(repaired.objects, ptr, issues);
    }

    /// Finds where a broken object ends, when another object follows on the
    /// same line. `None` when all of the text belongs together.
    fn broken_end(&self, text: &str, cut: bool, new_line: bool) -> Option<usize> {
        let in_list = self.list_name.is_some();

        if !text.starts_with('{') {
            // Something else between the objects, like {"id": 1}, null, {"id": 2}
            let end = text.find('{').filter(|_| in_list || !new_line)?;
            if !text[..end].contains(['"', ':']) {
                return Some(end);
            }
            return next_object(text, self.columns.names().first()?);
        }

        if let Some(end) = Balance::first_end(text) {
            let after = text[end..].trim_start_matches([',', '[', ']', ' ', '\t', '\n', '\r']);
            return (in_list || after.starts_with('{')).then_some(end);
        }
        if cut && !Balance::start(text).is_confused() {
            return None; // the rest is on the next line
        }
        next_object(text, first_key(text)?)
    }

    /// An object without its closing bracket takes all rows after it, up to
    /// the end of the file. Then this gives the place of the next row.
    fn swallowed(&mut self, text: &str, length: usize) -> Result<Option<usize>, ReadError> {
        let Some(last_symbol) = self.last_symbol else {
            return Ok(None);
        };
        // When the file was cut, the last row is just not complete.
        if !text.trim_end().ends_with(last_symbol) || !only_closes(&text[length..]) {
            return Ok(None);
        }
        let next = first_key(text).and_then(|key| next_object(&text[..length], key));
        if next.is_none() {
            return Ok(None);
        }
        let after = self.text.peek_bytes(100)?;
        let at_end = after.iter().all(|line| only_closes(line));
        Ok(next.filter(|_| at_end))
    }

    /// Everything after the list belongs to the wrapper, not to the rows.
    fn finish_list(&mut self, after: &str) -> Result<(), ReadError> {
        self.done = true;
        let mut text = after.to_string();
        loop {
            if !text.trim_matches(['}', ']', ' ', '\t', '\r']).is_empty() && text.trim() != "," {
                let ptr = Pointer::new(self.table.clone(), self.text.line());
                let fix = "skipped the values after the list";
                let issue = Issue::new(IssueType::SKIPPED, ptr.clone(), fix, text);
                self.ready.push_back((0, skipped_record(ptr, vec![issue])));
                return Ok(());
            }
            match self.text.next_line().transpose()? {
                Some(line) => text = line.text,
                None => return Ok(()),
            }
        }
    }

    /// Finds the rest of an object that is written over several lines.
    /// Gives `None` when the first line was only cut.
    fn join_lines(
        &mut self,
        first: &str,
        indent: usize,
        issues: &mut Vec<Issue>,
    ) -> Result<Option<String>, ReadError> {
        let mut balance = Balance::start(first);
        if !balance.is_open() {
            return Ok(None);
        }

        let mut joined = first.to_string();
        let mut used = Vec::new();
        let mut found_issues = Vec::new();
        let mut complete = false;

        while !complete && used.len() < self.max_object_lines && joined.len() < MAX_OBJECT_BYTES {
            let Some(line) = self.text.next_line().transpose()? else {
                complete = !used.is_empty(); // the file was cut, so keep what is left
                break;
            };
            if line.new_line && balance.is_cut_by(&line.text, indent) {
                self.text.put_back(vec![line]);
                break;
            }

            found_issues.extend(self.text.line_issue(&self.table, &line));
            let end = balance.feed(&line.text);
            if line.new_line {
                joined.push('\n');
            } else if balance.is_confused() {
                used.push((line, end));
                break; // a quote is missing, so the end cannot be found
            }
            joined.push_str(&line.text[..end.unwrap_or(line.text.len())]);
            complete = end.is_some();
            used.push((line, end));
        }

        // Never hide a good object inside a broken one.
        let hides_object = || {
            let mut lines = used.iter().map(|(line, _)| line.text.trim());
            lines.any(|line| line.starts_with('{') && parse_line(line).is_ok_and(|o| !o.is_empty()))
        };
        let in_pieces = used.iter().any(|(line, _)| !line.new_line);
        if !complete || (!in_pieces && parse_line(&joined).is_err() && hides_object()) {
            let lines = used.into_iter().map(|(line, _)| line).collect();
            self.text.put_back(lines);
            return Ok(None);
        }

        // In "}, {" the next object starts on the same line.
        if let Some((line, Some(end))) = used.pop() {
            let rest = line.text[end..].to_string();
            if rest.trim().is_empty() {
                // nothing is left
            } else if rest.contains('{') || !line.new_line || self.list_name.is_some() {
                self.text.put_back(vec![Line {
                    text: rest,
                    problem: None,
                    new_line: line.new_line,
                }]);
            } else if !rest.trim_matches([',', ']', ' ', '\t', '\r']).is_empty() {
                joined.push_str(&rest);
            }
        }

        issues.extend(found_issues);
        Ok(Some(joined))
    }
}

/// The first key of an object, even when its quotes are missing.
fn first_key(text: &str) -> Option<&str> {
    let inside = text.strip_prefix('{')?;
    let key = inside.trim_start().trim_start_matches(['"', '\'']);
    let end = key.find(['"', '\'', ':', ',', '}'])?;
    Some(key[..end].trim()).filter(|key| !key.is_empty())
}

/// Finds the next row in "}, {". An object with another first key can be a
/// value inside the broken row, so it does not count.
fn next_object(text: &str, key: &str) -> Option<usize> {
    let mut starts = text.match_indices('{').map(|(index, _)| index);
    starts.find(|start| {
        let before = text[..*start].trim_end();
        before.ends_with([',', '}']) && first_key(&text[*start..]) == Some(key)
    })
}

/// An open quote can hide the next rows inside a value. Gives the object
/// where that happened, and where the next row starts in it.
fn hidden_row(objects: &[Object]) -> Option<(usize, usize)> {
    objects.iter().enumerate().find_map(|(index, object)| {
        let next = next_object(object.raw, first_key(object.raw)?)?;
        let broken = Balance::first_end(object.raw).is_none();
        broken.then_some((index, next))
    })
}

/// Files like [] have no rows, but they are fine.
fn is_empty_list(lines: &[&str]) -> bool {
    lines
        .iter()
        .all(|line| line.trim_matches(['[', ']', ' ', '\t', '\r']).is_empty())
}

impl Parser for JsonlParser {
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
        let mut settings = vec![("encoding", self.text.encoding().to_string())];
        if let Some(name) = &self.list_name {
            settings.push(("list_name", name.clone()));
        }
        settings
    }
}

impl Iterator for JsonlParser {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((width, mut record)) = self.ready.pop_front() {
                // A later object on the same line can have added columns.
                let missing = self.columns.names().len() - width;
                if missing > 0 && !record.values.is_empty() {
                    let empty = std::iter::repeat_n(String::new(), missing);
                    record.values.splice(width..width, empty);
                }
                return Some(Ok(record));
            }
            if self.done {
                return None;
            }
            let result = match self.text.next_line()? {
                Ok(line) => self.read_line(line),
                Err(error) => Err(error.into()),
            };
            if let Err(error) = result {
                return Some(Err(error));
            }
        }
    }
}
