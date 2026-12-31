pub mod checker;
pub mod cleaner;
pub mod header;
pub mod hidden;
pub mod pipeline;
pub mod primitives;
pub mod python;
pub mod reader;
pub mod writer;
use pyo3::prelude::*;

/// A Python module implemented in Rust. The name of this module must match
/// the `lib.name` setting in the `Cargo.toml`, else Python will not be able to
/// import the module.
#[pymodule]
mod _core {
    #[pymodule_export]
    use crate::python::{RemoteReader, RowReader, WriteStream, read, write};
}
