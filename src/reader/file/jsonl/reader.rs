use super::parser::JsonlParser;
use crate::primitives::Source;
use crate::reader::ReadError;
use crate::reader::file::file_kind::Format;
use crate::reader::file::one_table::OneTable;
use crate::reader::file::{Parser, Reader};

pub struct JsonlReader;

impl Reader for JsonlReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["jsonl", "ndjson"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        Ok(Box::new(JsonlParser::open(source, Format::JsonLines)?))
    }
}

/// Works like `JsonlReader`, but the rows can also be in lists inside another object.
pub struct JsonReader;

impl Reader for JsonReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["json"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        let parser = JsonlParser::open(source, Format::Json)?;
        Ok(match &source.options.table {
            Some(table) => Box::new(OneTable::open(parser, table)?),
            None => Box::new(parser),
        })
    }
}
