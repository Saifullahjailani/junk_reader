use std::fmt;
use std::io;
use std::path::Path;

use crate::reader::ReadError;

#[derive(Debug)]
pub enum WriteError {
    /// The rows could not be read.
    Read(ReadError),
    /// A file could not be written.
    Io(io::Error),
    Vortex(String),
}

impl WriteError {
    pub fn io(error: io::Error, path: &Path) -> Self {
        let text = format!("{error}: {}", path.display());
        Self::Io(io::Error::new(error.kind(), text))
    }
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(f, "{error}"),
            Self::Io(error) => write!(f, "cannot write file error: {error}"),
            Self::Vortex(error) => write!(f, "cannot write a Vortex file: {error}"),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<ReadError> for WriteError {
    fn from(error: ReadError) -> Self {
        Self::Read(error)
    }
}
