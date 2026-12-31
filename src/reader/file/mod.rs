mod arrow;
mod columns;
mod csv;
mod excel;
mod file_kind;
mod input;
mod jsonl;
mod one_table;
mod parquet;
mod sql;
mod text;
mod traits;
mod vortex;
mod xml;

pub use csv::CsvReader;
pub use excel::ExcelReader;
pub use file_kind::Format;
pub use input::inner_path;
pub use jsonl::{JsonReader, JsonlReader};
pub use parquet::ParquetReader;
pub use sql::SqlReader;
pub use traits::{Parser, Reader};
pub use vortex::VortexReader;
pub use xml::XmlReader;

use crate::primitives::Source;
use crate::reader::ReadError;

pub fn open(source: &Source) -> Result<Box<dyn Parser>, ReadError> {
    let path = inner_path(&source.path);
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_lowercase();

    let readers: Vec<Box<dyn Reader>> = vec![
        Box::new(CsvReader),
        Box::new(JsonlReader),
        Box::new(JsonReader),
        Box::new(XmlReader),
        Box::new(ExcelReader),
        Box::new(SqlReader),
        Box::new(ParquetReader),
        Box::new(VortexReader),
    ];

    for reader in readers {
        if reader.extensions().contains(&ext.as_str()) {
            return reader.open(source);
        }
    }

    Err(ReadError::Unsupported(ext))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::ReadOptions;

    fn source(path: std::path::PathBuf) -> Source {
        Source {
            table: "users".to_string(),
            path,
            options: ReadOptions::default(),
        }
    }

    #[test]
    fn opens_csv_in_any_case() {
        let path = std::env::temp_dir().join(format!("junk_open_{}.CSV", std::process::id()));
        std::fs::write(&path, "id,name\n1,ali\n").unwrap();

        let parser = open(&source(path.clone())).unwrap();
        std::fs::remove_file(path).unwrap();

        assert_eq!(parser.headers(), ["id", "name"]);
    }

    #[test]
    fn rejects_unknown_extensions() {
        let result = open(&source("users.xyz".into()));
        assert!(matches!(result, Err(ReadError::Unsupported(ext)) if ext == "xyz"));
    }
}
