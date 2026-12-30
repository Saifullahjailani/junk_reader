use std::path::PathBuf;

use crate::primitives::ReadOptions;

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub table: String,
    pub path: PathBuf,
    pub options: ReadOptions,
}
