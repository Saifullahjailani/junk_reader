use crate::primitives::Field;

/// Settings that are `None` are detected from the file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReadOptions {
    pub encoding: Option<String>,
    pub delimiter: Option<String>,
    pub quote: Option<char>,
    pub has_header: Option<bool>,
    pub fields: Option<Vec<Field>>,
    pub null_values: Vec<String>,
    pub skip_rows: Option<usize>,
    pub max_rows: Option<usize>,
    pub comment: Option<String>,   // skip lines that start with this
    pub sheet: Option<String>,     // only for Excel files
    pub sql_table: Option<String>, // only for SQL dumps
}
