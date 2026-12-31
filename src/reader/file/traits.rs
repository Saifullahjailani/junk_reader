use std::sync::Arc;

use crate::primitives::*;
use crate::reader::ReadError;

pub trait Reader {
    fn extensions(&self) -> &'static [&'static str];
    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError>;
}

/// A file can hold several tables. A new one starts with a record that belongs
/// to it, and everything below except `settings` is about the table of the last record.
pub trait Parser: Iterator<Item = Result<Record, ReadError>> + Send + Sync {
    /// Can grow while the file is being read, but the first names never change.
    fn headers(&self) -> &[String];
    /// The line where the header was found.
    fn header_line(&self) -> usize;
    fn header_issues(&self) -> &[Issue];

    /// The position of the table, starting at 0.
    fn table(&self) -> usize {
        0
    }
    /// `None` when the file name is the only name.
    fn table_name(&self) -> Option<Arc<str>> {
        None
    }
    /// False when no other table can follow.
    fn more_tables(&self) -> bool {
        false
    }

    /// The last line and what was wrong, when the rest of the file could not be
    /// read. Known after the last record.
    fn damage(&self) -> Option<(usize, &str)> {
        None
    }

    /// How the file is being read, such as its encoding.
    fn settings(&self) -> Vec<(&'static str, String)>;
}
