use std::{fmt, sync::Arc};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pointer {
    pub table: Arc<str>, // one name, shared by every row
    pub line: usize,
}

impl Pointer {
    pub fn new(table: impl Into<Arc<str>>, line: usize) -> Self {
        Self {
            table: table.into(),
            line,
        }
    }
}

impl fmt::Display for Pointer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.table, self.line)
    }
}
