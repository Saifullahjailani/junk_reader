use super::chunks::VortexChunks;
use crate::primitives::Source;
use crate::reader::ReadError;
use crate::reader::file::arrow::{ArrowParser, open_input};
use crate::reader::file::{Parser, Reader};

pub struct VortexReader;

impl Reader for VortexReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["vortex", "vtx"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        let input = open_input(source, b"VTXF", ReadError::Vortex)?;
        let skip_rows = source.options.skip_rows.unwrap_or(0);
        let chunks = VortexChunks::open(input, skip_rows).map_err(ReadError::Vortex)?;
        Ok(Box::new(ArrowParser::new(source, Box::new(chunks))))
    }
}
