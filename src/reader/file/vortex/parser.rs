use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use ::vortex::error::{VortexResult, vortex_bail};
use arrow_array::{Array, StructArray};
use arrow_schema::Fields;

use super::chunks::{Chunks, Input, guard};
use super::text::column_texts;
use crate::primitives::{Issue, IssueType, Pointer, Record, Source};
use crate::reader::ReadError;
use crate::reader::file::Parser;
use crate::reader::file::columns::skipped_record;

/// Text needs much more memory than the packed columns, so only a few rows
/// become text at once.
const TEXT_ROWS: usize = 4096;

pub struct VortexParser {
    table: Arc<str>,
    chunks: Chunks,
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

impl VortexParser {
    pub fn open(input: Input, source: &Source) -> Result<Self, ReadError> {
        let skip_rows = source.options.skip_rows.unwrap_or(0);
        let chunks = Chunks::open(input, skip_rows).map_err(ReadError::Vortex)?;
        let columns = chunks.columns();
        Ok(Self {
            table: source.table.as_str().into(),
            chunks,
            headers: columns.iter().map(|column| column.name().clone()).collect(),
            columns,
            waiting: Vec::new(),
            is_checked: false,
            ready: VecDeque::new(),
            damaged: None,
        })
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

        let texts = guard(|| {
            if !self.is_checked {
                check(&rows)?;
            }
            let columns = rows.columns().iter().zip(&self.columns);
            let texts = columns.map(|(column, field)| column_texts(column, field));
            Ok(texts.collect::<Result<Vec<_>, _>>()?)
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

/// The library does not check that texts are valid UTF-8, and using a damaged
/// one can crash the program.
fn check(rows: &StructArray) -> VortexResult<()> {
    if rows.to_data().validate_full().is_err() {
        vortex_bail!("a value is damaged");
    }
    Ok(())
}

impl Parser for VortexParser {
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

impl Iterator for VortexParser {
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
    use std::path::PathBuf;

    use ::vortex::VortexSessionDefault;
    use ::vortex::array::ArrayRef;
    use ::vortex::array::IntoArray;
    use ::vortex::array::arrays::{PrimitiveArray, StructArray, VarBinViewArray};
    use ::vortex::array::validity::Validity;
    use ::vortex::file::WriteOptionsSessionExt;
    use ::vortex::io::runtime::BlockingRuntime;
    use ::vortex::io::runtime::current::CurrentThreadRuntime;
    use ::vortex::io::session::RuntimeSessionExt;
    use ::vortex::session::VortexSession;

    use super::*;
    use crate::pipeline;
    use crate::primitives::{ReadOptions, Report, Table};

    fn write(array: ArrayRef) -> Vec<u8> {
        let runtime = CurrentThreadRuntime::new();
        let session = <VortexSession as VortexSessionDefault>::default();
        let session = session.with_handle(runtime.handle());
        let mut bytes = Vec::new();
        let write = session.write_options();
        runtime
            .block_on(write.write(&mut bytes, array.to_array_stream()))
            .unwrap();
        bytes
    }

    fn users(count: i64) -> ArrayRef {
        let ids = PrimitiveArray::from_iter(0..count).into_array();
        let names = (0..count).map(|id| (id % 3 > 0).then(|| format!("ali {}", id * 7919 % 9973)));
        let names = VarBinViewArray::from_iter_nullable_str(names).into_array();
        StructArray::from_fields(&[("id", ids), ("name", names)])
            .unwrap()
            .into_array()
    }

    fn read(name: &str, bytes: &[u8], options: ReadOptions) -> Result<(Table, Report), ReadError> {
        let name = format!("junk_{name}_{}.vortex", std::process::id());
        let path: PathBuf = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        let table = "users".to_string();
        let source = Source {
            table,
            path: path.clone(),
            options,
        };
        let result = pipeline::read(&source);
        let _ = std::fs::remove_file(path);
        result.map(|(mut tables, report)| (tables.remove(0), report))
    }

    #[test]
    fn reads_all_rows_in_order() {
        for count in [0, 1, 4096, 4097, 100_000] {
            let bytes = write(users(count));
            let (table, report) = read("all", &bytes, ReadOptions::default()).unwrap();
            let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
            assert_eq!(names, ["id", "name"]);
            assert_eq!(table.rows.len(), count as usize);
            assert!(report.issues.is_empty());
            for (id, row) in table.rows.iter().enumerate() {
                assert_eq!(row.values[0], Some(id.to_string()));
                assert_eq!(row.values[1].is_none(), id % 3 == 0);
            }
        }
    }

    #[test]
    fn skips_and_limits_rows() {
        let options = ReadOptions {
            skip_rows: Some(9_000),
            max_rows: Some(2),
            ..Default::default()
        };
        let (table, _) = read("skip", &write(users(20_000)), options).unwrap();
        let ids: Vec<_> = table
            .rows
            .iter()
            .map(|row| row.values[0].as_deref())
            .collect();
        assert_eq!(ids, [Some("9000"), Some("9001")]);
        assert_eq!(table.rows[0].ptr.line, 9_001);

        let options = ReadOptions {
            skip_rows: Some(50),
            ..Default::default()
        };
        assert!(
            read("skip_all", &write(users(50)), options)
                .unwrap()
                .0
                .rows
                .is_empty()
        );
    }

    #[test]
    fn a_single_list_is_one_column() {
        let list = PrimitiveArray::from_iter(5..8_i32).into_array();
        let (table, _) = read("list", &write(list), ReadOptions::default()).unwrap();
        assert_eq!(table.columns[0].name, "value");
        assert_eq!(table.rows[2].values, [Some("7".to_string())]);
    }

    #[test]
    fn a_row_can_be_null() {
        let ids = PrimitiveArray::from_iter(0..3_i32).into_array();
        let validity = Validity::from_iter([true, false, true]);
        let rows = StructArray::try_new(["id"].into(), vec![ids], 3, validity).unwrap();
        let (table, report) = read("null", &write(rows.into_array()), Default::default()).unwrap();
        assert_eq!(table.rows.len(), 2);
        assert_eq!(report.issues[0].issue_type, IssueType::BLANK);
        assert_eq!(report.issues[0].ptr.line, 2);
    }

    #[test]
    fn damaged_pieces_are_reported_and_the_others_returned() {
        let good = write(users(200_000));
        let mut found = 0;
        for part in 1..20 {
            let mut bytes = good.clone();
            let start = bytes.len() * part / 20;
            bytes[start..start + 200].fill(0xFF);
            let Ok((table, report)) = read("damaged", &bytes, Default::default()) else {
                continue;
            };
            let mut skipped = 0;
            for issue in &report.issues {
                if issue.issue_type != IssueType::UNREADABLE {
                    continue;
                }
                let numbers = issue.fix.strip_prefix("skipped rows ").unwrap();
                let (first, last) = numbers.split_once(" to ").unwrap();
                assert_eq!(first, issue.ptr.line.to_string());
                skipped += last.parse::<usize>().unwrap() + 1 - issue.ptr.line;
            }
            assert_eq!(table.rows.len() + skipped, 200_000);
            found += usize::from(skipped > 0 && !table.rows.is_empty());
        }
        assert!(found > 0);
    }

    #[test]
    fn only_the_row_with_a_damaged_text_is_skipped() {
        let names = (0..5000).map(|id| format!("a name that is long enough {id}"));
        let names: Vec<String> = names.collect();
        let names = arrow_array::StringArray::from(names);
        let (offsets, bytes, _) = names.into_parts();
        let mut bytes = bytes.to_vec();
        bytes[offsets[1234] as usize] = 0xFF;
        // The library makes texts like this one from a damaged file.
        let names = unsafe { arrow_array::StringArray::new_unchecked(offsets, bytes.into(), None) };
        let names: arrow_array::ArrayRef = Arc::new(names);
        let rows = arrow_array::RecordBatch::try_from_iter([("name", names)]).unwrap();
        let rows = arrow_array::StructArray::from(rows);

        let bytes = write(users(1));
        let path = std::env::temp_dir().join(format!("junk_text_{}.vortex", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let table = "users".to_string();
        let source = Source {
            table,
            path: path.clone(),
            options: Default::default(),
        };
        let input = Input::File(std::fs::File::open(&path).unwrap());
        let mut parser = VortexParser::open(input, &source).unwrap();
        let _ = std::fs::remove_file(path);
        assert_eq!(parser.by_ref().count(), 1);

        parser.columns = rows.fields().clone();
        parser.is_checked = false;
        parser.waiting.push((0, rows));
        let records: Vec<Record> = parser.map(Result::unwrap).collect();
        assert_eq!(records.len(), 5000);
        let damaged = &records[1234];
        assert_eq!(damaged.issues[0].issue_type, IssueType::UNREADABLE);
        assert_eq!(damaged.issues[0].fix, "skipped rows 1235 to 1235");
        assert_eq!(records.iter().filter(|r| r.issues.is_empty()).count(), 4999);
    }

    #[test]
    fn a_damaged_text_does_not_crash() {
        let good = write(users(5000));
        let mut found = 0;
        // The text is packed, but the pieces it is made of are in the file.
        for start in (0..good.len()).filter(|start| good[*start..].starts_with(b"ali")) {
            let mut bytes = good.clone();
            bytes[start] = 0xC1;
            let (table, report) = read("text", &bytes, Default::default()).unwrap();
            let is_damaged = |issue: &&Issue| issue.before == "a value is damaged";
            found += report.issues.iter().filter(is_damaged).count();
            let texts = table.rows.iter().filter_map(|row| row.values[1].as_deref());
            assert!(texts.map(|text| text.chars().count()).sum::<usize>() < 100_000);
        }
        assert!(found > 0);
    }

    #[test]
    fn rejects_other_and_cut_files() {
        let good = write(users(1000));
        for bytes in [
            &b""[..],
            b"id,name\n1,ali\n",
            &good[..good.len() / 2],
            b"VTXF",
        ] {
            let result = read("other", bytes, Default::default());
            assert!(matches!(result, Err(ReadError::Vortex(_))));
        }
    }
}
