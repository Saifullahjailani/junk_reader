use super::parser::XmlParser;
use crate::primitives::Source;
use crate::reader::{Parser, ReadError, Reader};

pub struct XmlReader;

impl Reader for XmlReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["xml"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        Ok(Box::new(XmlParser::open(source)?))
    }
}
