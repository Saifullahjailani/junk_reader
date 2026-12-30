use crate::primitives::{Dialect, Field};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReadOptions {
    pub dialect: Option<Dialect>,
    pub fields: Option<Vec<Field>>,
    pub null_values: Vec<String>,
    pub skip_rows: usize,
    pub max_rows: Option<usize>,
}
