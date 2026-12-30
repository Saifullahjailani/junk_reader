use std::fmt;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pointer {
    pub table: String,
    pub line: usize,
}

impl Pointer {
    pub fn new(table: impl Into<String>, line: usize) -> Self {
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
