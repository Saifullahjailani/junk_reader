use crate::primitives::{Issue, Pointer};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    pub ptr: Pointer,
    pub values: Vec<String>, // empty when the parser skipped the line
    pub raw: String,
    pub issues: Vec<Issue>,
}
