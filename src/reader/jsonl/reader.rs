use super::parser::JsonlParser;
use crate::primitives::Source;
use crate::reader::file_kind::Format;
use crate::reader::{Parser, ReadError, Reader};

pub struct JsonlReader;

impl Reader for JsonlReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["jsonl", "ndjson"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        Ok(Box::new(JsonlParser::open(source, Format::JsonLines)?))
    }
}

/// Works like `JsonlReader`, but the rows can also be inside a wrapper object.
pub struct JsonReader;

impl Reader for JsonReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["json"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        Ok(Box::new(JsonlParser::open(source, Format::Json)?))
    }
}
