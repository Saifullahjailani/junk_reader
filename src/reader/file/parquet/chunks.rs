use std::ops::Range;
use std::sync::Mutex;

use ::parquet::arrow::arrow_reader::{
    ArrowReaderMetadata, ArrowReaderOptions, ParquetRecordBatchReader,
    ParquetRecordBatchReaderBuilder,
};
use ::parquet::basic::Type;
use ::parquet::errors::Result as ParquetResult;
use ::parquet::file::reader::ChunkReader;
use arrow_array::{Array, StructArray};
use arrow_schema::{DataType, Field, Fields, Schema, TimeUnit};

use super::disk::Disk;
use crate::reader::file::arrow::{Chunk, Chunks, Input, guard};

const BATCH_ROWS: usize = 4096;
/// After a damaged part, reading starts again behind it. When this many parts
/// in a row are damaged, the rest of the group is skipped.
const MAX_DAMAGED: usize = 100;

/// A file has groups of rows, and every group has all the columns.
struct ParquetChunks<T> {
    file: T,
    metadata: ArrowReaderMetadata,
    /// The number and the rows of every group that is left, the last one first.
    groups: Vec<(usize, Range<u64>)>,
    /// Rows that the file should have, but that are in no group.
    missing: Range<u64>,
    /// Reads the rows of the last group. The lock is only here because the
    /// library does not allow two threads to share it.
    batches: Option<Mutex<ParquetRecordBatchReader>>,
    /// How many damaged parts follow each other.
    damaged: usize,
}

pub fn open(input: Input, skip_rows: usize) -> Result<Box<dyn Chunks>, String> {
    Ok(match input {
        Input::File(file) => {
            let disk = Disk::new(file).map_err(|error| error.to_string())?;
            Box::new(ParquetChunks::open(disk, skip_rows)?)
        }
        Input::Bytes(bytes) => Box::new(ParquetChunks::open(bytes::Bytes::from(bytes), skip_rows)?),
    })
}

impl<T: ChunkReader + Clone + 'static> ParquetChunks<T> {
    fn open(file: T, skip_rows: usize) -> Result<Self, String> {
        let metadata = guard(|| load(&file))?;

        let mut groups = Vec::new();
        let mut start = 0_u64;
        for (index, group) in metadata.metadata().row_groups().iter().enumerate() {
            let end = start.saturating_add(group.num_rows().max(0) as u64);
            let rows = start.max(skip_rows as u64)..end;
            if !rows.is_empty() {
                groups.push((index, rows));
            }
            start = end;
        }
        groups.reverse();
        let count = metadata.metadata().file_metadata().num_rows().max(0) as u64;
        Ok(Self {
            file,
            metadata,
            groups,
            missing: start.max(skip_rows as u64)..count,
            batches: None,
            damaged: 0,
        })
    }

    /// Reads the next rows of a group, or none at its end.
    fn read(&mut self, group: usize, rows: &Range<u64>) -> ParquetResult<Option<StructArray>> {
        let batches = match &mut self.batches {
            Some(batches) => batches,
            None => {
                let count = self.metadata.metadata().row_group(group).num_rows();
                let left = rows.end - rows.start;
                let builder = ParquetRecordBatchReaderBuilder::new_with_metadata(
                    self.file.clone(),
                    self.metadata.clone(),
                );
                let batches = builder
                    .with_row_groups(vec![group])
                    .with_offset((count as u64 - left) as usize)
                    .with_batch_size(BATCH_ROWS)
                    .build()?;
                self.batches.insert(Mutex::new(batches))
            }
        };
        let batches = batches.get_mut().unwrap_or_else(|error| error.into_inner());
        Ok(batches.next().transpose()?.map(StructArray::from))
    }
}

impl<T: ChunkReader + Clone + 'static> Iterator for ParquetChunks<T> {
    type Item = Chunk;

    fn next(&mut self) -> Option<Chunk> {
        let Some((group, rows)) = self.groups.pop() else {
            let rows = std::mem::take(&mut self.missing);
            let error = "the rows are missing".to_string();
            return (!rows.is_empty()).then_some((rows, Err(error)));
        };
        let result = guard(|| self.read(group, &rows));
        let left = rows.end - rows.start;
        let (count, columns) = match result {
            Ok(Some(columns)) if columns.len() as u64 <= left && !columns.is_empty() => {
                self.damaged = 0;
                (columns.len() as u64, Ok(columns))
            }
            Ok(_) => (left, Err("the rows are missing".to_string())),
            Err(error) => {
                self.batches = None;
                self.damaged += 1;
                match self.damaged {
                    MAX_DAMAGED.. => (left, Err(error)),
                    _ => (left.min(BATCH_ROWS as u64), Err(error)),
                }
            }
        };

        let end = rows.start + count;
        if end < rows.end {
            self.groups.push((group, end..rows.end));
        } else {
            self.batches = None;
            self.damaged = 0;
        }
        Some((rows.start..end, columns))
    }
}

impl<T: ChunkReader + Clone + 'static> Chunks for ParquetChunks<T> {
    fn columns(&self) -> Fields {
        self.metadata.schema().fields().clone()
    }
}

fn load<T: ChunkReader>(file: &T) -> ParquetResult<ArrowReaderMetadata> {
    // Many files also have the column types of the program that wrote them. They
    // are not needed, so damaged ones are left out.
    let options = ArrowReaderOptions::new();
    let without = options.clone().with_skip_arrow_metadata(true);
    let (options, loaded) = match ArrowReaderMetadata::load(file, options.clone()) {
        Ok(loaded) => (options, loaded),
        Err(_) => (without.clone(), ArrowReaderMetadata::load(file, without)?),
    };

    // Old programs, such as Spark, write times that count nanoseconds, and years
    // before 1677 or after 2262 would become other dates.
    let kinds = loaded.parquet_schema().root_schema().get_fields();
    let columns = loaded.schema().fields().iter().zip(kinds);
    let is_old = |kind: &::parquet::schema::types::Type| {
        kind.is_primitive() && kind.get_physical_type() == Type::INT96
    };
    if !kinds.iter().any(|kind| is_old(kind)) {
        return Ok(loaded);
    }
    let columns = columns.map(|(column, kind)| match column.data_type() {
        DataType::Timestamp(_, zone) if is_old(kind) => {
            let kind = DataType::Timestamp(TimeUnit::Microsecond, zone.clone());
            Field::clone(column).with_data_type(kind)
        }
        _ => Field::clone(column),
    });
    let schema = Schema::new(columns.collect::<Vec<_>>());
    ArrowReaderMetadata::try_new(
        loaded.metadata().clone(),
        options.with_schema(schema.into()),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ::parquet::arrow::ArrowWriter;
    use ::parquet::file::properties::WriterProperties;
    use ::parquet::file::reader::{FileReader, SerializedFileReader};
    use arrow_array::{ArrayRef, Int64Array, RecordBatch, StringArray};

    use super::ParquetChunks;
    use crate::pipeline;
    use crate::primitives::{IssueType, ReadOptions, Report, Source, Table};
    use crate::reader::ReadError;

    fn users(count: i64, group_rows: usize) -> Vec<u8> {
        let ids: ArrayRef = Arc::new(Int64Array::from_iter_values(0..count));
        let name = |id: i64| (id % 3 > 0).then(|| format!("ali {}", id * 7919 % 99_991));
        let names: ArrayRef = Arc::new(StringArray::from_iter((0..count).map(name)));
        let rows = RecordBatch::try_from_iter([("id", ids), ("name", names)]).unwrap();

        // Without a dictionary, a page does not need the others.
        let options = WriterProperties::builder()
            .set_dictionary_enabled(false)
            .set_max_row_group_row_count(Some(group_rows));
        let mut bytes = Vec::new();
        let options = Some(options.build());
        let mut writer = ArrowWriter::try_new(&mut bytes, rows.schema(), options).unwrap();
        writer.write(&rows).unwrap();
        writer.close().unwrap();
        bytes
    }

    fn read(name: &str, bytes: &[u8], options: ReadOptions) -> Result<(Table, Report), ReadError> {
        let name = format!("junk_{name}_{}.parquet", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        let source = Source {
            table: "users".to_string(),
            path: path.clone(),
            options,
        };
        let result = pipeline::read(&source);
        let _ = std::fs::remove_file(path);
        result.map(|(mut tables, report)| (tables.remove(0), report))
    }

    /// Checks that every row has the right number, and counts the skipped ones.
    fn skipped_rows(table: &Table, report: &Report) -> usize {
        for row in &table.rows {
            assert_eq!(row.values[0], Some((row.ptr.line - 1).to_string()));
        }
        let mut skipped = 0;
        for issue in &report.issues {
            assert_eq!(issue.issue_type, IssueType::UNREADABLE);
            let last = issue.fix.rsplit(' ').next().unwrap();
            skipped += last.parse::<usize>().unwrap() + 1 - issue.ptr.line;
        }
        skipped
    }

    #[test]
    fn reads_all_groups_in_order() {
        for (count, group_rows) in [(0, 10), (1, 10), (4096, 4096), (50_000, 7000)] {
            let bytes = users(count, group_rows);
            let (table, report) = read("all", &bytes, Default::default()).unwrap();
            assert_eq!(table.columns.len(), 2);
            assert_eq!(table.rows.len(), count as usize);
            assert_eq!(skipped_rows(&table, &report), 0);
        }
    }

    #[test]
    fn skips_and_limits_rows() {
        let bytes = users(20_000, 7000);
        for skip in [6_999, 7_000, 7_001, 19_999, 20_000] {
            let options = ReadOptions {
                skip_rows: Some(skip),
                max_rows: Some(2),
                ..Default::default()
            };
            let (table, report) = read("skip", &bytes, options).unwrap();
            assert_eq!(table.rows.len(), 2.min(20_000 - skip));
            assert_eq!(skipped_rows(&table, &report), 0);
            assert!(table.rows.first().is_none_or(|r| r.ptr.line == skip + 1));
        }
    }

    #[test]
    fn reading_goes_on_after_a_damaged_part() {
        let good = users(200_000, 100_000);
        let file = SerializedFileReader::new(bytes::Bytes::from(good.clone())).unwrap();
        let (start, size) = file.metadata().row_group(0).column(1).byte_range();
        let mut found = 0;
        for part in 1..10 {
            let mut bytes = good.clone();
            let start = (start + size * part / 10) as usize;
            bytes[start..start + 100].fill(0xFF);
            let (table, report) = read("damaged", &bytes, Default::default()).unwrap();
            let skipped = skipped_rows(&table, &report);
            assert_eq!(table.rows.len() + skipped, 200_000);
            assert!(table.rows.len() >= 100_000);
            // More of the damaged group is returned than only the other group.
            found += usize::from(skipped > 0 && table.rows.len() > 100_000);
        }
        assert!(found > 0);
    }

    #[test]
    fn rows_without_a_group_are_reported() {
        let bytes = bytes::Bytes::from(users(30, 10));
        let mut chunks = ParquetChunks::open(bytes, 0).unwrap();
        chunks.groups.remove(0);
        chunks.missing.start = 20;
        let chunks: Vec<_> = chunks
            .map(|(rows, columns)| (rows, columns.is_ok()))
            .collect();
        assert_eq!(chunks, [(0..10, true), (10..20, true), (20..30, false)]);
    }

    #[test]
    fn rejects_other_and_cut_files() {
        let good = users(1000, 1000);
        for bytes in [
            &b""[..],
            b"id,name\n1,ali\n",
            &good[..good.len() / 2],
            b"PAR1",
        ] {
            let result = read("other", bytes, Default::default());
            assert!(matches!(result, Err(ReadError::Parquet(_))));
        }
    }
}
