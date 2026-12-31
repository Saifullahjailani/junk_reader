use super::parser::SqlParser;
use crate::primitives::Source;
use crate::reader::ReadError;
use crate::reader::file::{Parser, Reader};

pub struct SqlReader;

impl Reader for SqlReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["sql"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        Ok(Box::new(SqlParser::open(source)?))
    }
}
