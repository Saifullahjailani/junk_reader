use super::chunks;
use crate::primitives::Source;
use crate::reader::ReadError;
use crate::reader::file::arrow::{ArrowParser, open_input};
use crate::reader::file::{Parser, Reader};

pub struct ParquetReader;

impl Reader for ParquetReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["parquet", "pq"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        let input = open_input(source, b"PAR1", ReadError::Parquet)?;
        let skip_rows = source.options.skip_rows.unwrap_or(0);
        let chunks = chunks::open(input, skip_rows).map_err(ReadError::Parquet)?;
        Ok(Box::new(ArrowParser::new(source, chunks)))
    }
}
