use std::sync::Arc;

use super::ReadError;
use crate::primitives::*;

pub trait Reader {
    fn extensions(&self) -> &'static [&'static str];
    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError>;
}

/// A file can hold several tables. A new one starts with a record that belongs
/// to it, and everything below except `settings` is about the table of the last record.
pub trait Parser: Iterator<Item = Result<Record, ReadError>> + Send + Sync {
    /// Can grow while the file is being read, but no column ever moves. A record
    /// without values can come after a new name.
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

    /// How the file is being read, such as its encoding.
    fn settings(&self) -> Vec<(&'static str, String)>;
}
