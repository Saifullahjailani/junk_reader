use std::collections::VecDeque;
use std::sync::Arc;

use super::balance::Balance;
use super::line::{Object, Stop, only_closes, parse_line, parse_start};
use super::repair::repair;
use super::wrapper::{Step, Wrapper, is_wrapped};
use crate::primitives::{Issue, IssueType, Pointer, Record, Source};
use crate::reader::ReadError;
use crate::reader::file::Parser;
use crate::reader::file::columns::{Columns, skipped_record};
use crate::reader::file::file_kind::Format;
use crate::reader::file::text::{Line, TextReader};

/// An object can be written over this many extra lines.
const MAX_OBJECT_LINES: usize = 1_000;
/// A whole JSON file can be one object.
const MAX_JSON_LINES: usize = usize::MAX;
/// After this much text, an object is not closed but broken.
const MAX_OBJECT_BYTES: usize = 64 * 1024 * 1024;
/// Skipped text can be very long, and an issue keeps only the start of it.
const MAX_SKIPPED_BYTES: usize = 1024 * 1024;
/// How many places in a broken row are tried as the end of its list.
const MAX_LIST_ENDS: usize = 20;
/// How much is read to see if a list is over.
const PEEK_BYTES: usize = 64 * 1024;
/// How much of the file is searched for the first object, or for a wrapper.
const SEARCH_BYTES: usize = 1024 * 1024;

/// A list with rows.
struct Found {
    name: Arc<str>,
    columns: Columns,
}

pub struct JsonlParser {
    file: Arc<str>,
    text: TextReader,
    comment: Option<String>,
    tables: Vec<Found>,
    /// The table of the last record.
    current: usize,
    header_issues: Vec<Issue>,
    /// A line can hold several objects. The number is how many columns were
    /// known when the record was made.
    ready: VecDeque<(usize, Record)>,
    max_object_lines: usize,
    /// The object around the lists with the rows, if there is one.
    wrapper: Option<Wrapper>,
    /// The text after a list that just ended.
    after_list: Option<String>,
    /// The last row was broken and took a ] so the list can be over.
    can_be_over: bool,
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

        let mut text = TextReader::open(source, options.encoding.as_deref(), format)?;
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

        let wrapped = format == Format::Json && is_wrapped(&sample.join("\n"));

        let starts_with_list = || {
            let mut lines = sample.iter().map(|line| line.trim_start());
            let first = lines.find(|line| !line.is_empty());
            first.is_some_and(|line| line.starts_with('['))
        };
        let last_symbol = match (format, wrapped) {
            (Format::Json, true) => Some('}'),
            (Format::Json, false) => starts_with_list().then_some(']'),
            _ => None,
        };

        let file: Arc<str> = source.table.as_str().into();
        let mut parser = Self {
            header_issues: text.guess_issue(&file).into_iter().collect(),
            tables: Vec::new(),
            current: 0,
            text,
            comment: options.comment.clone(),
            ready: VecDeque::new(),
            max_object_lines: match format {
                Format::Json => MAX_JSON_LINES,
                _ => MAX_OBJECT_LINES,
            },
            wrapper: wrapped.then(Wrapper::default),
            after_list: None,
            can_be_over: false,
            last_symbol,
            done: false,
            file,
        };
        if wrapped {
            // The name of the first list is needed now.
            parser.find_list(String::new())?;
            for (_, record) in parser.ready.drain(..) {
                parser.header_issues.extend(record.issues);
            }
        }
        if parser.tables.is_empty() {
            parser.tables.push(Found {
                name: parser.file.clone(),
                columns: Columns::default(),
            });
        }
        Ok(parser)
    }

    fn columns(&self) -> &Columns {
        &self.tables[self.current].columns
    }

    fn table(&self) -> &Arc<str> {
        &self.tables[self.current].name
    }

    /// Goes to the next list with rows. `text` is what was read after the last one.
    fn find_list(&mut self, mut text: String) -> Result<(), ReadError> {
        let Some(mut wrapper) = self.wrapper.take() else {
            self.done = true;
            return Ok(());
        };
        let mut issues = Vec::new();
        let mut skipped = String::new();
        let mut line = 0;
        let mut at_end = false;

        let name = loop {
            let too_long = text.len() > MAX_OBJECT_BYTES;
            let (mut length, step) = wrapper.step(&text, at_end || too_long);
            if step == Step::Broken {
                length += wrapper.recover(&text[length..]);
            }

            let needs_more = step == Step::More;
            let name = match step {
                Step::List(name) => Some(name),
                _ => None,
            };
            let done = &text[..length - usize::from(name.is_some())]; // without the [
            if skipped.trim().is_empty() {
                skipped.clear();
                let spaces = done.len() - done.trim_start().len();
                line = self.text.line() - text[spaces..].matches('\n').count();
            }
            if skipped.len() < MAX_SKIPPED_BYTES {
                skipped.push_str(done);
                cut_at_letter(&mut skipped, MAX_SKIPPED_BYTES);
            }
            text.drain(..length);
            if name.is_some() {
                break name;
            }
            if !needs_more {
                continue;
            }
            if at_end {
                break None;
            }

            // Read more every time, so a long value is not searched too often.
            let wanted = text.len() * 2;
            loop {
                let Some(next) = self.text.next_line().transpose()? else {
                    at_end = true;
                    break;
                };
                issues.extend(self.text.line_issue(&self.file, &next));
                if next.new_line && self.text.line() > 1 {
                    text.push('\n');
                }
                text.push_str(&next.text);
                if text.len() > wanted {
                    break;
                }
            }
        };

        let ptr = Pointer::new(self.file.clone(), line.max(1));
        if std::mem::take(&mut wrapper.has_values) {
            let fix = match (&name, self.tables.is_empty()) {
                (Some(_), true) => "skipped the values before the list",
                (Some(_), false) => "skipped the values between the lists",
                (None, _) => "skipped the values after the list",
            };
            issues.push(Issue::new(IssueType::SKIPPED, ptr.clone(), fix, skipped));
        }
        let Some(name) = name else {
            self.done = true;
            if !issues.is_empty() {
                self.ready.push_back((0, skipped_record(ptr, issues)));
            }
            return Ok(());
        };

        // The rest is the start of the list.
        let lines = text.split('\n').enumerate().map(|(index, text)| Line {
            text: text.to_string(),
            problem: None,
            new_line: index > 0,
        });
        self.text.put_back(lines.collect());
        self.wrapper = Some(wrapper);

        let known = self.tables.iter().position(|table| *table.name == *name);
        self.current = known.unwrap_or(self.tables.len());
        if known.is_none() {
            self.tables.push(Found {
                name: name.into(),
                columns: Columns::default(),
            });
        }
        // This record starts the table, even if all of its rows are broken.
        self.ready.push_back((0, skipped_record(ptr, issues)));
        Ok(())
    }

    fn is_comment(&self, line: &str) -> bool {
        let line = line.trim_start();
        let chosen = self.comment.as_ref().is_some_and(|c| line.starts_with(c));
        // No JSON object can start like this.
        chosen || line.starts_with('#') || line.starts_with("//")
    }

    /// Turns one line, or an object of several lines, into records.
    fn read_line(&mut self, line: Line) -> Result<(), ReadError> {
        let ptr = Pointer::new(self.table().clone(), self.text.line());
        let mut issues: Vec<Issue> = self
            .text
            .line_issue(self.table(), &line)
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
            if std::mem::take(&mut self.can_be_over) && self.is_over(rest)? {
                self.after_list = Some(rest.to_string());
                break;
            }
            let (mut objects, stop) = parse_start(rest, self.wrapper.is_some());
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
            // After an object comes , or ] but never a key of the wrapper. Then a
            // bracket is missing, and the last object holds what comes after it.
            let at_key = match stop {
                Stop::Broken { at, .. } if self.wrapper.is_some() => {
                    rest[at..].starts_with(['"', '}'])
                }
                _ => false,
            };
            if let Some(last) = objects.last()
                && (at_key
                    || stop == Stop::End
                        && self
                            .last_symbol
                            .is_some_and(|last| rest.trim_end().ends_with(last))
                        && self.is_swallowed(&rest[last.at + last.raw.len()..])?)
                && let Some(end) = self.row_end(last.raw, &rest[last.at..])?
            {
                let at = last.at;
                objects.pop();
                self.add_objects(objects, &ptr, &mut issues);
                rest = &rest[at..];
                self.repair(&rest[..end.at], &ptr, &mut issues);
                if end.of_list {
                    self.after_list = Some(rest[end.at + 1..].to_string());
                    break;
                }
                rest = &rest[end.at..];
                continue;
            }
            self.add_objects(objects, &ptr, &mut issues);

            let (at, cut) = match stop {
                Stop::End => break,
                Stop::ListEnd(at) if self.row_follows(&rest[at..])? => {
                    rest = &rest[at..];
                    continue;
                }
                Stop::ListEnd(at) => {
                    self.after_list = Some(rest[at..].to_string());
                    break;
                }
                Stop::Broken { at, cut, .. } => (at, cut),
            };
            rest = &rest[at..];

            // Repair only this object when more of them follow.
            let row_end = self.broken_end(rest, cut, line.new_line);
            let row = &rest[..row_end.unwrap_or(rest.len())];
            if !is_complete(rest)
                && let Some(end) = self.row_end(row, rest)?
                && end.of_list
            {
                self.repair(&rest[..end.at], &ptr, &mut issues);
                self.after_list = Some(rest[end.at + 1..].to_string());
                break;
            }
            if let Some(end) = row_end {
                self.repair(&rest[..end], &ptr, &mut issues);
                rest = &rest[end..];
                continue;
            }

            let joined = self.join_lines(rest, indent, &mut issues)?;
            let text = joined.as_deref().unwrap_or(rest);
            let ends_well = self
                .last_symbol
                .is_some_and(|last| text.trim_end().ends_with(last));
            let swallowed = ends_well && self.is_swallowed("")?;
            let broken = joined.is_some() && !is_complete(text) && parse_line(text).is_err();
            if (swallowed || broken)
                && let Some(end) = self.row_end(text, text)?
                && (swallowed || end.of_list)
            {
                self.repair(&text[..end.at], &ptr, &mut issues);
                if end.of_list {
                    self.after_list = Some(text[end.at + 1..].to_string());
                    break;
                }
                self.text.put_back(vec![Line {
                    text: text[end.at..].to_string(),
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
            let columns = &mut self.tables[self.current].columns;
            let record = columns.record(object.pairs, object.raw, ptr.clone(), issues);
            self.ready.push_back((columns.names().len(), record));
        }
    }

    /// A broken last row can hold the end of its list, and the lists after it.
    /// Gives the place of the ] in `row`, which is the start of `rest`.
    fn list_end(&mut self, row: &str, rest: &str) -> Result<Option<usize>, ReadError> {
        let Some(wrapper) = self.wrapper.as_ref() else {
            return Ok(None);
        };
        let ends = row.match_indices(']').filter(|(index, _)| {
            let after = rest[index + 1..].trim_start();
            let next = after.trim_start_matches(['}', ',', ' ', '\t', '\r', '\n']);
            after.starts_with([',', '}']) && (next.is_empty() || next.starts_with('"'))
        });
        let mut following = None;
        for (index, _) in ends.take(MAX_LIST_ENDS) {
            let mut after = rest[index + 1..].to_string();
            cut_at_letter(&mut after, PEEK_BYTES);
            if after.len() < PEEK_BYTES {
                let following = match &following {
                    Some(text) => text,
                    None => following.insert(self.text.peek_bytes(PEEK_BYTES)?.join("\n")),
                };
                after.push('\n');
                after.push_str(following);
            }
            // Without anything after the list, it does not matter where it ends.
            let is_last = only_closes(&after);
            if !is_last && wrapper.goes_on(&after) {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    /// True when `rest` is not a part of the list any more.
    fn is_over(&mut self, rest: &str) -> Result<bool, ReadError> {
        let next = rest.trim_start_matches([',', ' ', '\t', '\r']);
        let Some(wrapper) = self.wrapper.as_ref() else {
            return Ok(false);
        };
        if !next.starts_with(['"', '}']) {
            self.can_be_over = next.is_empty(); // see the next line
            return Ok(false);
        }
        let after = self.text.peek_bytes(PEEK_BYTES)?.join("\n");
        Ok(wrapper.goes_on(&format!("{next}\n{after}")))
    }

    fn repair(&mut self, text: &str, ptr: &Pointer, issues: &mut Vec<Issue>) {
        self.can_be_over = self.wrapper.is_some() && text.trim_end().ends_with(']');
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
        let in_list = self.wrapper.is_some();

        if !text.starts_with('{') {
            // Something else between the objects, like {"id": 1}, null, {"id": 2}
            let end = text.find('{').filter(|_| in_list || !new_line)?;
            if !text[..end].contains(['"', ':']) {
                return Some(end);
            }
            return next_object(text, self.columns().names().first()?);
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

    /// An object without its closing bracket takes everything after it, up to
    /// the end of the file. `after` is the text after such an object.
    fn is_swallowed(&mut self, after: &str) -> Result<bool, ReadError> {
        // When the file was cut, the last row is just not complete.
        Ok(self.last_symbol.is_some()
            && only_closes(after)
            && self
                .text
                .peek_bytes(100)?
                .iter()
                .all(|line| only_closes(line)))
    }

    /// True for }, { after a ] which was a part of a broken row.
    fn row_follows(&mut self, after: &str) -> Result<bool, ReadError> {
        let is_row = |text: &str| {
            let next = text.trim_start_matches(['}', ' ', '\t', '\r', '\n']);
            let next = next.strip_prefix(',').map(str::trim_start);
            next.is_some_and(|next| next.starts_with('{'))
        };
        let end = after.find('"').unwrap_or(after.len());
        if after[..end].contains('{') {
            return Ok(is_row(after));
        }
        let following = self.text.peek_bytes(100)?.join("\n");
        Ok(end == after.len() && is_row(&format!("{after}\n{following}")))
    }

    /// Finds where a broken row really ends: at the next row, or at the end of
    /// the list. `row` is the start of `rest`.
    fn row_end(&mut self, row: &str, rest: &str) -> Result<Option<RowEnd>, ReadError> {
        let next = first_key(row).and_then(|key| next_object(row, key));
        let list = self.list_end(&row[..next.unwrap_or(row.len())], rest)?;
        Ok(match (list, next) {
            (Some(at), _) => Some(RowEnd { at, of_list: true }),
            (None, Some(at)) => Some(RowEnd { at, of_list: false }),
            (None, None) => None,
        })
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

            found_issues.extend(self.text.line_issue(self.table(), &line));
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
            } else if rest.contains('{') || !line.new_line || self.wrapper.is_some() {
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

/// Where a broken row ends in its text.
struct RowEnd {
    at: usize,
    /// The list ends here too, with a ]
    of_list: bool,
}

/// True when all brackets of the object belong together, and the next row or
/// the end of the list follows.
fn is_complete(text: &str) -> bool {
    Balance::matching_end(text).is_some_and(|end| {
        let after = text[end..].trim_start();
        let after = after.strip_prefix(',').unwrap_or(after).trim_start();
        after.is_empty() || after.starts_with(['{', ']'])
    })
}

fn cut_at_letter(text: &mut String, length: usize) {
    if text.len() > length {
        text.truncate(text.floor_char_boundary(length));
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
        self.columns().names()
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
        Some(self.table().clone())
    }

    fn more_tables(&self) -> bool {
        self.wrapper.is_some()
    }

    fn damage(&self) -> Option<(usize, &str)> {
        self.text.damage()
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        let mut settings = vec![("encoding", self.text.encoding().to_string())];
        if self.wrapper.is_some() {
            settings.push(("list_name", self.tables[0].name.to_string()));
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
                let missing = self.columns().names().len() - width;
                if missing > 0 && !record.values.is_empty() {
                    let empty = std::iter::repeat_n(String::new(), missing);
                    record.values.splice(width..width, empty);
                }
                return Some(Ok(record));
            }
            if let Some(after) = self.after_list.take() {
                if let Err(error) = self.find_list(after) {
                    return Some(Err(error));
                }
                continue;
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
