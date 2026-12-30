use super::ReadError;
use crate::primitives::*;

pub trait Reader {
    fn extensions(&self) -> &'static [&'static str];
    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError>;
}

pub trait Parser: Iterator<Item = Result<Record, ReadError>> {
    fn headers(&self) -> &[String];
}
