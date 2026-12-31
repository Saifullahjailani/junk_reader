//! Saves tables as Vortex files, one file for every chunk of rows.

mod error;
mod vortex;

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub use error::WriteError;
use vortex::VortexFormat;

type Row = Vec<Option<String>>;

/// Tables can take turns in a file. Their rows wait until a chunk is full, but
/// together they never have more than this many chunks in memory.
const MAX_WAITING_CHUNKS: usize = 8;
/// Most systems allow 255 bytes, and the number and the ending follow.
const MAX_NAME_BYTES: usize = 200;

struct TableFiles {
    /// The table name, without letters that a file name cannot have.
    name: String,
    columns: Vec<String>,
    waiting: Vec<Row>,
    chunks: usize,
}

pub struct ChunkWriter {
    folder: PathBuf,
    chunk_rows: usize,
    format: VortexFormat,
    /// A table has the same position here as in the reader.
    tables: Vec<Option<TableFiles>>,
    /// The files that were written since the last call of `take_written`.
    written: Vec<PathBuf>,
}

impl ChunkWriter {
    /// Makes the folder if it does not exist.
    pub fn new(folder: PathBuf, chunk_rows: usize) -> Result<Self, WriteError> {
        fs::create_dir_all(&folder).map_err(|error| WriteError::io(error, &folder))?;
        Ok(Self {
            folder,
            chunk_rows,
            format: VortexFormat::new(),
            tables: Vec::new(),
            written: Vec::new(),
        })
    }

    pub fn has_written(&self) -> bool {
        !self.written.is_empty()
    }

    pub fn take_written(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.written)
    }

    /// Adds rows to a table, and writes the chunks that are full. The columns
    /// are all that are known so far, so rows can be shorter.
    pub fn add(
        &mut self,
        table: usize,
        name: &str,
        columns: Vec<String>,
        rows: Vec<Row>,
    ) -> Result<(), WriteError> {
        if self.tables.len() <= table {
            self.tables.resize_with(table + 1, || None);
        }
        if self.tables[table].is_none() {
            self.tables[table] = Some(TableFiles {
                name: self.free_name(name),
                columns: Vec::new(),
                waiting: Vec::new(),
                chunks: 0,
            });
        }
        if let Some(files) = &mut self.tables[table] {
            files.columns = columns;
            files.waiting.extend(rows);
        }

        while self.waiting(table) >= self.chunk_rows {
            self.write_chunk(table)?;
        }
        let all: usize = (0..self.tables.len())
            .map(|table| self.waiting(table))
            .sum();
        if all > self.chunk_rows.saturating_mul(MAX_WAITING_CHUNKS) {
            let largest = (0..self.tables.len()).max_by_key(|table| self.waiting(*table));
            self.write_chunk(largest.unwrap_or(table))?;
        }
        Ok(())
    }

    /// Writes the rows that are left. A table without rows gets one empty
    /// chunk, so its columns are not lost.
    pub fn finish(&mut self) -> Result<(), WriteError> {
        for table in 0..self.tables.len() {
            let is_new = |files: &TableFiles| files.chunks == 0 && !files.columns.is_empty();
            if self.waiting(table) > 0 || self.tables[table].as_ref().is_some_and(is_new) {
                self.write_chunk(table)?;
            }
        }
        Ok(())
    }

    fn waiting(&self, table: usize) -> usize {
        self.tables[table]
            .as_ref()
            .map_or(0, |files| files.waiting.len())
    }

    fn write_chunk(&mut self, table: usize) -> Result<(), WriteError> {
        let Some(files) = &mut self.tables[table] else {
            return Ok(());
        };
        let count = files.waiting.len().min(self.chunk_rows);
        let rows: Vec<Row> = files.waiting.drain(..count).collect();
        files.chunks += 1;
        let name = format!("{}_{}.vortex", files.name, files.chunks);
        let bytes = self.format.to_bytes(&files.columns, &rows)?;
        let path = self.folder.join(name);
        save(&path, &bytes)?;
        self.written.push(path);
        Ok(())
    }

    /// Two tables such as `a/b` and `a_b` must not get the same files. Some
    /// systems see no difference between small and capital letters.
    fn free_name(&self, table: &str) -> String {
        let name = safe_name(table);
        let is_free = |name: &str| {
            let mut taken = self.tables.iter().flatten();
            !taken.any(|files| files.name.to_lowercase() == name.to_lowercase())
        };
        if is_free(&name) {
            return name;
        }
        let mut names = (2..).map(|number| format!("{name}_{number}"));
        names.find(|name| is_free(name)).unwrap_or(name)
    }
}

/// Table names come from the file, so one like `../users` must stay in the folder.
fn safe_name(table: &str) -> String {
    let is_bad = |letter: char| letter.is_control() || r#"/\:*?"<>|"#.contains(letter);
    let mut name = table.trim().replace(is_bad, "_");
    name.truncate(name.floor_char_boundary(MAX_NAME_BYTES));
    match name.is_empty() {
        true => "table".to_string(),
        false => name,
    }
}

/// Never replaces a file, because chunks of an older run would be mixed with
/// the new ones.
fn save(path: &Path, bytes: &[u8]) -> Result<(), WriteError> {
    let to_error = |error| WriteError::io(error, path);
    let mut file = File::create_new(path).map_err(to_error)?;
    file.write_all(bytes).map_err(|error| {
        // Half a file cannot be read.
        let _ = fs::remove_file(path);
        to_error(error)
    })
}

#[cfg(test)]
mod tests {
    use super::ChunkWriter;
    use super::safe_name;

    fn rows(count: usize) -> Vec<Vec<Option<String>>> {
        (0..count).map(|id| vec![Some(id.to_string())]).collect()
    }

    /// Adds rows to tables, and gives the names of the files.
    fn files(test: &str, chunk_rows: usize, parts: &[(usize, &str, usize)]) -> Vec<String> {
        let folder = std::env::temp_dir().join(format!("junk_{test}_{}", std::process::id()));
        let mut writer = ChunkWriter::new(folder.clone(), chunk_rows).unwrap();
        for (table, name, count) in parts {
            let columns = vec!["id".to_string()];
            writer.add(*table, name, columns, rows(*count)).unwrap();
        }
        writer.finish().unwrap();

        let files = std::fs::read_dir(&folder).unwrap();
        let mut names: Vec<String> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        std::fs::remove_dir_all(folder).unwrap();
        names
    }

    #[test]
    fn tables_that_take_turns_fill_their_chunks() {
        let parts: Vec<_> = (0..40).map(|n| (n % 2, ["a", "b"][n % 2], 1)).collect();
        let expected = ["a_1.vortex", "a_2.vortex", "b_1.vortex", "b_2.vortex"];
        assert_eq!(files("turns", 10, &parts), expected);
    }

    #[test]
    fn many_waiting_tables_are_written_early() {
        let names: Vec<String> = (0..30).map(|n| format!("t{n}")).collect();
        let mut parts: Vec<_> = (0..30).map(|n| (n, names[n].as_str(), 9)).collect();
        parts.extend((0..30).map(|n| (n, names[n].as_str(), 9)));
        let written = files("many", 10, &parts);
        assert!(written.len() >= 60);
    }

    #[test]
    fn every_table_gets_its_own_files() {
        let parts = [(0, "a/b", 1), (1, "a_b", 1), (2, "A_B", 1), (3, "../x", 0)];
        let expected = [
            ".._x_1.vortex",
            "A_B_3_1.vortex",
            "a_b_1.vortex",
            "a_b_2_1.vortex",
        ];
        assert_eq!(files("names", 10, &parts), expected);
    }

    #[test]
    fn makes_safe_names() {
        assert_eq!(safe_name("../a\\b:c\n"), ".._a_b_c");
        assert_eq!(safe_name("  "), "table");
        assert_eq!(safe_name(&"é".repeat(150)).len(), 200);
    }
}
