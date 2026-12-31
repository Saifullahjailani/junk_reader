use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use arrow_array::{Array, StructArray};
use arrow_schema::Fields;

use super::text::column_texts;
use super::{Chunks, guard};
use crate::primitives::{Issue, IssueType, Pointer, Record, Source};
use crate::reader::ReadError;
use crate::reader::file::Parser;
use crate::reader::file::columns::skipped_record;

/// Text needs much more memory than the packed columns, so only a few rows
/// become text at once.
const TEXT_ROWS: usize = 4096;

pub struct ArrowParser {
    table: Arc<str>,
    chunks: Box<dyn Chunks>,
    columns: Fields,
    headers: Vec<String>,

    /// The rows that are not text yet, with the number of the first one. The
    /// next rows are at the end.
    waiting: Vec<(u64, StructArray)>,
    /// If the values of the waiting rows were checked and are good.
    is_checked: bool,
    ready: VecDeque<Record>,
    /// Damaged pieces that follow each other are reported together.
    damaged: Option<(Range<u64>, String)>,
}

impl ArrowParser {
    pub fn new(source: &Source, chunks: Box<dyn Chunks>) -> Self {
        let columns = chunks.columns();
        Self {
            table: source.table.as_str().into(),
            chunks,
            headers: columns.iter().map(|column| column.name().clone()).collect(),
            columns,
            waiting: Vec::new(),
            is_checked: false,
            ready: VecDeque::new(),
            damaged: None,
        }
    }

    /// The first row of the file is line 1.
    fn ptr(&self, row: u64) -> Pointer {
        Pointer::new(self.table.clone(), row as usize + 1)
    }

    /// Turns the next rows into records.
    fn read_rows(&mut self, start: u64, chunk: StructArray) {
        let count = chunk.len().min(TEXT_ROWS);
        let rows = chunk.slice(0, count);
        let end = start + count as u64;
        if count < chunk.len() {
            let rest = chunk.slice(count, chunk.len() - count);
            self.waiting.push((end, rest));
        }

        let texts = guard(|| -> Result<Vec<_>, String> {
            if !self.is_checked {
                check(&rows)?;
            }
            let columns = rows.columns().iter().zip(&self.columns);
            let texts = columns.map(|(column, field)| column_texts(column, field));
            let texts: Result<Vec<_>, _> = texts.collect();
            texts.map_err(|error| error.to_string())
        });
        let mut columns: Vec<_> = match texts {
            Ok(texts) => texts.into_iter().map(Vec::into_iter).collect(),
            Err(error) if count == 1 => return self.add_damage(start..end, error),
            // Halves find the damaged rows, so the others are not lost.
            Err(_) => {
                let half = count / 2;
                self.waiting
                    .push((start + half as u64, rows.slice(half, count - half)));
                self.waiting.push((start, rows.slice(0, half)));
                return;
            }
        };

        self.report_damage();
        for index in 0..count {
            let texts = columns
                .iter_mut()
                .map(|texts| texts.next().unwrap_or_default());
            let mut values: Vec<String> = texts.collect();
            // The columns can still hold something when the whole row is NULL.
            if rows.is_null(index) {
                values.iter_mut().for_each(String::clear);
            }
            self.ready.push_back(Record {
                ptr: self.ptr(start + index as u64),
                values,
                raw: String::new(),
                issues: Vec::new(),
            });
        }
    }

    fn add_damage(&mut self, rows: Range<u64>, error: String) {
        match &mut self.damaged {
            Some((before, _)) if before.end == rows.start => before.end = rows.end,
            _ => {
                self.report_damage();
                self.damaged = Some((rows, error));
            }
        }
    }

    fn report_damage(&mut self) {
        let Some((rows, error)) = self.damaged.take() else {
            return;
        };
        let ptr = self.ptr(rows.start);
        let fix = format!("skipped rows {} to {}", rows.start + 1, rows.end);
        let issue = Issue::new(IssueType::UNREADABLE, ptr.clone(), fix, error);
        self.ready.push_back(skipped_record(ptr, vec![issue]));
    }
}

/// Vortex does not check that texts are valid UTF-8, and using a damaged one
/// can crash the program.
fn check(rows: &StructArray) -> Result<(), String> {
    let checked = rows.to_data().validate_full();
    checked.map_err(|_| "a value is damaged".to_string())
}

impl Parser for ArrowParser {
    fn headers(&self) -> &[String] {
        &self.headers
    }

    fn header_line(&self) -> usize {
        1
    }

    fn header_issues(&self) -> &[Issue] {
        &[]
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        vec![("encoding", "UTF-8".to_string())]
    }
}

impl Iterator for ArrowParser {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(record) = self.ready.pop_front() {
                return Some(Ok(record));
            }
            if let Some((start, chunk)) = self.waiting.pop() {
                self.read_rows(start, chunk);
                continue;
            }
            match self.chunks.next() {
                Some((rows, Ok(chunk))) => {
                    self.is_checked = guard(|| check(&chunk)).is_ok();
                    self.waiting.push((rows.start, chunk));
                }
                Some((rows, Err(error))) => self.add_damage(rows, error),
                None if self.damaged.is_some() => self.report_damage(),
                None => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::file::arrow::Chunk;

    struct OneChunk(Option<StructArray>);

    impl Chunks for OneChunk {
        fn columns(&self) -> Fields {
            self.0.as_ref().unwrap().fields().clone()
        }
    }

    impl Iterator for OneChunk {
        type Item = Chunk;

        fn next(&mut self) -> Option<Chunk> {
            let rows = self.0.take()?;
            Some((0..rows.len() as u64, Ok(rows)))
        }
    }

    #[test]
    fn only_the_row_with_a_damaged_text_is_skipped() {
        let names = (0..5000).map(|id| format!("a name that is long enough {id}"));
        let names: Vec<String> = names.collect();
        let names = arrow_array::StringArray::from(names);
        let (offsets, bytes, _) = names.into_parts();
        let mut bytes = bytes.to_vec();
        bytes[offsets[1234] as usize] = 0xFF;
        // Vortex makes texts like this one from a damaged file.
        let names = unsafe { arrow_array::StringArray::new_unchecked(offsets, bytes.into(), None) };
        let names: arrow_array::ArrayRef = Arc::new(names);
        let rows = arrow_array::RecordBatch::try_from_iter([("name", names)]).unwrap();
        let rows = StructArray::from(rows);

        let source = Source {
            table: "users".to_string(),
            path: Default::default(),
            options: Default::default(),
        };
        let records = ArrowParser::new(&source, Box::new(OneChunk(Some(rows))));
        let records: Vec<Record> = records.map(Result::unwrap).collect();
        assert_eq!(records.len(), 5000);
        let damaged = &records[1234];
        assert_eq!(damaged.issues[0].issue_type, IssueType::UNREADABLE);
        assert_eq!(damaged.issues[0].fix, "skipped rows 1235 to 1235");
        assert_eq!(records.iter().filter(|r| r.issues.is_empty()).count(), 4999);
    }
}
