use ::vortex::VortexSessionDefault;
use ::vortex::array::IntoArray;
use ::vortex::array::arrays::{StructArray, VarBinViewArray};
use ::vortex::array::validity::Validity;
use ::vortex::error::VortexResult;
use ::vortex::file::WriteOptionsSessionExt;
use ::vortex::io::runtime::BlockingRuntime;
use ::vortex::io::runtime::current::CurrentThreadRuntime;
use ::vortex::io::session::RuntimeSessionExt;
use ::vortex::session::VortexSession;

use super::{Row, WriteError};

pub struct VortexFormat {
    runtime: CurrentThreadRuntime,
    session: VortexSession,
}

impl VortexFormat {
    pub fn new() -> Self {
        // Everything runs on the thread that writes.
        let runtime = CurrentThreadRuntime::new();
        let session = <VortexSession as VortexSessionDefault>::default();
        let session = session.with_handle(runtime.handle());
        Self { runtime, session }
    }

    /// Makes a file where every column is text that can be NULL.
    pub fn to_bytes(&self, columns: &[String], rows: &[Row]) -> Result<Vec<u8>, WriteError> {
        let result = self.make_file(columns, rows);
        result.map_err(|error| WriteError::Vortex(error.to_string()))
    }

    fn make_file(&self, columns: &[String], rows: &[Row]) -> VortexResult<Vec<u8>> {
        let names = columns.iter().map(String::as_str).collect();
        let values = (0..columns.len()).map(|column| {
            // Columns that were found later are missing in the rows before.
            let texts = rows.iter().map(|row| row.get(column)?.as_deref());
            VarBinViewArray::from_iter_nullable_str(texts).into_array()
        });
        let values: Vec<_> = values.collect();
        let table = StructArray::try_new(names, values, rows.len(), Validity::NonNullable)?;

        let mut bytes = Vec::new();
        let write = self.session.write_options();
        let stream = table.into_array().to_array_stream();
        self.runtime.block_on(write.write(&mut bytes, stream))?;
        Ok(bytes)
    }
}
