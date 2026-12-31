use super::parser::XmlParser;
use crate::primitives::Source;
use crate::reader::one_table::OneTable;
use crate::reader::{Parser, ReadError, Reader};

pub struct XmlReader;

impl Reader for XmlReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["xml"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        let parser = XmlParser::open(source)?;
        Ok(match &source.options.table {
            Some(table) => Box::new(OneTable::open(parser, table)?),
            None => Box::new(parser),
        })
    }
}
