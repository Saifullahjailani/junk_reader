use std::fs::File;
use std::io::{self, Read, Seek};

use super::parser::ExcelParser;
use crate::primitives::Source;
use crate::reader::ReadError;
use crate::reader::file::csv::CsvReader;
use crate::reader::file::file_kind::Format;
use crate::reader::file::{Parser, Reader};

pub struct ExcelReader;

impl Reader for ExcelReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["xlsx", "xlsm", "xlsb", "xls", "ods"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        let path = &source.path;
        let with_path =
            |error: io::Error| io::Error::new(error.kind(), format!("{error}: {}", path.display()));
        let mut file = File::open(path).map_err(with_path)?;

        let mut start = Vec::new();
        file.by_ref().take(4).read_to_end(&mut start)?;
        file.rewind()?;
        let is_excel = start.starts_with(b"PK") || start.starts_with(b"\xD0\xCF\x11\xE0");
        if is_excel {
            return Ok(Box::new(ExcelParser::open(source, file)?));
        }

        // Many programs export CSV text, but name the file .xls
        CsvReader.open(source).map_err(|error| match error {
            ReadError::NotATable { kind, path, .. } => ReadError::NotATable {
                kind,
                format: Format::Excel,
                path,
            },
            error => error,
        })
    }
}
