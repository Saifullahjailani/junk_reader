use std::fs::File;
use std::io::{self, BufReader, Read};
use std::sync::Arc;

use ::parquet::errors::{ParquetError, Result};
use ::parquet::file::reader::{ChunkReader, Length};
use ::vortex::io::std_file::read_exact_at;
use bytes::Bytes;

/// Gives the library the parts of a file that it asks for. Its own way shares
/// one position in the file, which goes wrong in programs that fork, such as
/// Celery.
#[derive(Clone)]
pub struct Disk {
    file: Arc<File>,
    size: u64,
}

/// Reads a file from a position to its end.
pub struct From {
    disk: Disk,
    position: u64,
}

impl Disk {
    pub fn new(file: File) -> io::Result<Self> {
        let size = file.metadata()?.len();
        let file = Arc::new(file);
        Ok(Self { file, size })
    }
}

impl Read for From {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.disk.size.saturating_sub(self.position);
        let count = left.min(buffer.len() as u64) as usize;
        read_exact_at(&self.disk.file, &mut buffer[..count], self.position)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl Length for Disk {
    fn len(&self) -> u64 {
        self.size
    }
}

impl ChunkReader for Disk {
    type T = BufReader<From>;

    fn get_read(&self, start: u64) -> Result<Self::T> {
        let disk = self.clone();
        Ok(BufReader::new(From {
            disk,
            position: start,
        }))
    }

    fn get_bytes(&self, start: u64, length: usize) -> Result<Bytes> {
        // A damaged file can ask for more than there is.
        if start.saturating_add(length as u64) > self.size {
            let error = "a part of the file is missing".to_string();
            return Err(ParquetError::EOF(error));
        }
        let mut buffer = vec![0; length];
        read_exact_at(&self.file, &mut buffer, start)?;
        Ok(buffer.into())
    }
}
