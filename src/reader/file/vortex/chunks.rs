use std::fs::File;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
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

/// Reads the rows in the pieces that the file is made of. A damaged piece does
/// not stop the others.
pub struct Chunks {
    runtime: CurrentThreadRuntime,
    file: VortexFile,
    /// What one row is, which is an object with the columns in most files.
    row: Field,
    /// The rows of every piece that is left, the last piece first.
    left: Vec<Range<u64>>,
}

/// The numbers of the rows, starting at 0, and their columns or what is wrong.
pub type Chunk = (Range<u64>, Result<StructArray, String>);

pub enum Input {
    File(File),
    /// The content of a .gz file.
    Bytes(Vec<u8>),
}

impl Chunks {
    pub fn open(input: Input, skip_rows: usize) -> Result<Self, String> {
        guard(|| {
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

    pub fn columns(&self) -> Fields {
        match self.row.data_type() {
            DataType::Struct(columns) => columns.clone(),
            _ => vec![self.row.clone().with_name("value").with_nullable(true)].into(),
        }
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

impl Iterator for Chunks {
    type Item = Chunk;

    fn next(&mut self) -> Option<Chunk> {
        let rows = self.left.pop()?;
        let columns = guard(|| self.read(&rows));
        Some((rows, columns))
    }
}

/// The library can panic for a damaged file, which must not stop the program.
pub fn guard<T>(read: impl FnOnce() -> VortexResult<T>) -> Result<T, String> {
    match catch_unwind(AssertUnwindSafe(read)) {
        Ok(Ok(value)) => Ok(value),
        // More lines only say where in the library it happened.
        Ok(Err(error)) => Err(error
            .to_string()
            .lines()
            .next()
            .unwrap_or_default()
            .to_string()),
        Err(_) => Err("the data is damaged".to_string()),
    }
}
