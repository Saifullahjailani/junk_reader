mod csv;
mod error;
mod file_kind;
mod jsonl;
mod text;
mod traits;

pub use csv::CsvReader;
pub use error::ReadError;
pub use traits::{Parser, Reader};

use crate::primitives::Source;

pub fn open(source: &Source) -> Result<Box<dyn Parser>, ReadError> {
    let ext = source
        .path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_lowercase();

    let readers: Vec<Box<dyn Reader>> = vec![Box::new(CsvReader)];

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
