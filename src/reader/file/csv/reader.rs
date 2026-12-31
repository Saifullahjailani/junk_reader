use super::parser::CsvParser;
use crate::primitives::Source;
use crate::reader::ReadError;
use crate::reader::file::{Parser, Reader};

pub struct CsvReader;

impl Reader for CsvReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["csv", "tsv", "txt"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
        Ok(Box::new(CsvParser::open(source)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::{Pointer, ReadOptions, Record};

    fn source(path: std::path::PathBuf) -> Source {
        Source {
            table: "users".to_string(),
            path,
            options: ReadOptions::default(),
        }
    }

    #[test]
    fn reads_headers_and_records() {
        let path = std::env::temp_dir().join(format!("junk_reader_{}.csv", std::process::id()));
        std::fs::write(&path, "id,name\n1,ali\n2\n").unwrap();

        let parser = CsvReader.open(&source(path.clone())).unwrap();
        let headers = parser.headers().to_vec();
        let records: Vec<Record> = parser.map(|record| record.unwrap()).collect();
        std::fs::remove_file(path).unwrap();

        assert_eq!(headers, ["id", "name"]);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].ptr, Pointer::new("users", 2));
        assert_eq!(records[0].values, ["1", "ali"]);
        assert_eq!(records[0].raw, "1,ali");
        assert_eq!(records[1].values, ["2"]);
    }

    #[test]
    fn missing_file_is_an_error() {
        let result = CsvReader.open(&source("does_not_exist.csv".into()));
        assert!(matches!(result, Err(ReadError::Io(_))));
    }
}
