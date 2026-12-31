use std::ops::Range;
use std::sync::Arc;

use ::vortex::VortexSessionDefault;
use ::vortex::array::VortexSessionExecute;
use ::vortex::arrow::{ArrowSessionExt, ExecuteArrowExt};
use ::vortex::error::{VortexResult, vortex_bail};
use ::vortex::file::{OpenOptionsSessionExt, VortexFile};
use ::vortex::io::runtime::BlockingRuntime;
use ::vortex::io::runtime::current::CurrentThreadRuntime;
use ::vortex::io::session::RuntimeSessionExt;
use ::vortex::session::VortexSession;
use arrow_array::cast::AsArray;
use arrow_array::{Array, ArrayRef, StructArray};
use arrow_schema::{DataType, Field, Fields};
use arrow_select::concat::concat;

use super::disk::Disk;
use crate::reader::file::arrow::{Chunk, Chunks, Input, guard};

/// Reads the rows in the pieces that the file is made of. A damaged piece does
/// not stop the others.
pub struct VortexChunks {
    runtime: CurrentThreadRuntime,
    file: VortexFile,
    /// What one row is, which is an object with the columns in most files.
    row: Field,
    /// The rows of every piece that is left, the last piece first.
    left: Vec<Range<u64>>,
}

impl VortexChunks {
    pub fn open(input: Input, skip_rows: usize) -> Result<Self, String> {
        guard(|| -> VortexResult<Self> {
            // Everything runs on the thread that asks for the next rows.
            let runtime = CurrentThreadRuntime::new();
            let session: VortexSession = <VortexSession as VortexSessionDefault>::default();
            let session = session.with_handle(runtime.handle());

            let options = session.open_options().with_layout_reader_cache();
            let file = match input {
                Input::File(file) => runtime.block_on(options.open_read(Disk(Arc::new(file))))?,
                Input::Bytes(bytes) => options.open_buffer(bytes)?,
            };
            let row = session.arrow().default_arrow_export_field(file.dtype())?;

            let skip = skip_rows as u64;
            let left = file.splits()?.into_iter().rev();
            let left = left.map(|rows| rows.start.max(skip)..rows.end);
            Ok(Self {
                left: left.filter(|rows| !rows.is_empty()).collect(),
                runtime,
                row,
                file,
            })
        })
    }

    fn read(&self, rows: &Range<u64>) -> VortexResult<StructArray> {
        let scan = self.file.scan()?.with_row_range(rows.clone());
        let mut parts: Vec<ArrayRef> = Vec::new();
        for part in self.runtime.block_on_stream(scan.into_array_stream()?) {
            let mut context = self.file.session().create_execution_ctx();
            parts.push(part?.execute_arrow(Some(&self.row), &mut context)?);
        }

        let parts: Vec<&dyn Array> = parts.iter().map(|part| part.as_ref()).collect();
        let array = concat(&parts)?;
        let count = rows.end - rows.start;
        if array.len() as u64 != count {
            vortex_bail!("found {} rows, but expected {count}", array.len());
        }
        Ok(match array.as_struct_opt() {
            Some(table) => table.clone(),
            None => StructArray::try_new(self.columns(), vec![array], None)?,
        })
    }
}

impl Iterator for VortexChunks {
    type Item = Chunk;

    fn next(&mut self) -> Option<Chunk> {
        let rows = self.left.pop()?;
        let columns = guard(|| self.read(&rows));
        Some((rows, columns))
    }
}

impl Chunks for VortexChunks {
    fn columns(&self) -> Fields {
        match self.row.data_type() {
            DataType::Struct(columns) => columns.clone(),
            _ => vec![self.row.clone().with_name("value").with_nullable(true)].into(),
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

    use crate::pipeline;
    use crate::primitives::{Issue, IssueType, ReadOptions, Report, Source, Table};
    use crate::reader::ReadError;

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
