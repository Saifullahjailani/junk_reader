use crate::primitives::{Issue, Pointer};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    pub ptr: Pointer,
    pub values: Vec<String>,
    pub raw: String,
    pub issues: Vec<Issue>,
}
