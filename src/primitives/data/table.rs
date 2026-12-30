use crate::primitives::{CleanRow, Column};

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<CleanRow>,
}

impl Table {
    pub fn new(name: impl Into<String>, columns: Vec<Column>) -> Self {
        Self {
            name: name.into(),
            columns,
            rows: Vec::new(),
        }
    }

    pub fn add_row(&mut self, row: CleanRow) -> Result<(), CleanRow> {
        if row.values.len() != self.columns.len() {
            return Err(row);
        }
        self.rows.push(row);
        Ok(())
    }
}
