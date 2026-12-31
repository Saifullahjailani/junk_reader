//! What the formats with packed columns share. Their libraries give the
//! columns as Arrow arrays, and this turns them into rows of text.

mod input;
mod parser;
mod text;

use std::fmt::Display;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use arrow_array::StructArray;
use arrow_schema::Fields;

pub use input::{Input, open_input};
pub use parser::ArrowParser;

/// The numbers of the rows, starting at 0, and their columns or what is wrong.
pub type Chunk = (Range<u64>, Result<StructArray, String>);

/// Gives the rows of a file in pieces. A damaged piece does not stop the others.
pub trait Chunks: Iterator<Item = Chunk> + Send + Sync {
    fn columns(&self) -> Fields;
}

/// A library can panic for a damaged file, which must not stop the program.
pub fn guard<T, E: Display>(read: impl FnOnce() -> Result<T, E>) -> Result<T, String> {
    match catch_unwind(AssertUnwindSafe(read)) {
        Ok(Ok(value)) => Ok(value),
        // More lines only say where in the library it happened.
        Ok(Err(error)) => {
            let error = error.to_string();
            Err(error.lines().next().unwrap_or_default().to_string())
        }
        Err(_) => Err("the data is damaged".to_string()),
    }
}
