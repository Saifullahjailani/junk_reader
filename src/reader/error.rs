use super::file::Format;
use std::{
    fmt::{self},
    io,
};

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Unsupported(String),
    UnknownEncoding(String),
    NotATable {
        kind: &'static str,
        format: Format,
        path: String,
    },
    EmptyOption(&'static str),
    /// A .gz file is larger than the limit after unpacking.
    TooLarge(String),
    Excel(String),
    Parquet(String),
    Vortex(String),
    /// What a server said, never with the URL, because that holds the password.
    Remote(String),
    /// The URL starts with something else than the servers we know.
    UnknownServer,
    /// The server could not be reached, or the connection broke.
    Connection(String),
    Certificate {
        path: String,
        error: String,
    },
    NoSheet {
        name: String,
        sheets: Vec<String>,
    },
    NoTable {
        name: String,
        tables: Vec<String>,
    },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot read file error: {error}"),
            Self::Unsupported(ext) => write!(f, "unsupported extension: {ext}"),
            Self::UnknownEncoding(name) => write!(f, "unknown encoding: {name}"),
            Self::NotATable { kind, format, path } => {
                write!(f, "this is {kind}, not a {format} file: {path}")
            }
            Self::TooLarge(error) => write!(f, "{error}"),
            Self::EmptyOption(name) => write!(f, "{name} cannot be empty"),
            Self::UnknownServer => {
                write!(
                    f,
                    "the url must start with postgres://, mysql:// or mariadb://"
                )
            }
            Self::Connection(error) => write!(f, "no connection to the server: {error}"),
            Self::Certificate { path, error } => {
                write!(f, "cannot read this certificate file: {error}: {path}")
            }
            Self::Remote(error) => write!(f, "cannot read from the server: {error}"),
            Self::Parquet(error) => write!(f, "cannot read this Parquet file: {error}"),
            Self::Vortex(error) => write!(f, "cannot read this Vortex file: {error}"),
            Self::Excel(error) => write!(f, "cannot read this Excel file: {error}"),
            Self::NoSheet { name, sheets } => {
                let sheets = sheets.join(", ");
                write!(f, "there is no sheet named {name}, only: {sheets}")
            }
            Self::NoTable { name, tables } => {
                let tables = tables.join(", ");
                write!(f, "there is no table named {name}, only: {tables}")
            }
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
        match value.kind() {
            io::ErrorKind::FileTooLarge => Self::TooLarge(value.to_string()),
            _ => Self::Io(value),
        }
    }
}
