use super::ReadError;
use crate::primitives::*;

pub trait Reader {
    fn extensions(&self) -> &'static [&'static str];
    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError>;
}

pub trait Parser: Iterator<Item = Result<Record, ReadError>> + Send + Sync {
    fn headers(&self) -> &[String];
    /// The line where the header was found.
    fn header_line(&self) -> usize;
    fn header_issues(&self) -> &[Issue];

    /// How the file is being read, such as its encoding.
    fn settings(&self) -> Vec<(&'static str, String)>;
}
