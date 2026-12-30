use std::{
    fmt::{self},
    io,
};

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Unsupported(String),
    UnknownEncoding(String),
    NotATable { kind: &'static str, path: String },
    EmptyOption(&'static str),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot read file error: {error}"),
            Self::Unsupported(ext) => write!(f, "unsupported extension: {ext}"),
            Self::UnknownEncoding(name) => write!(f, "unknown encoding: {name}"),
            Self::NotATable { kind, path } => write!(f, "this is {kind}, not a CSV file: {path}"),
            Self::EmptyOption(name) => write!(f, "{name} cannot be empty"),
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ReadError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
