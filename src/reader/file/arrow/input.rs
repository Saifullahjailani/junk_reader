use std::fs::File;
use std::io::{self, Read, Seek};

use crate::primitives::Source;
use crate::reader::ReadError;
use crate::reader::file::input::open_file;

const GZIP_START: &[u8] = b"\x1f\x8b";

pub enum Input {
    File(File),
    /// The content of a .gz file.
    Bytes(Vec<u8>),
}

/// Opens a file that must start with these bytes.
pub fn open_input(
    source: &Source,
    expected: &[u8],
    to_error: fn(String) -> ReadError,
) -> Result<Input, ReadError> {
    let path = &source.path;
    let with_path =
        |error: io::Error| io::Error::new(error.kind(), format!("{error}: {}", path.display()));
    let mut file = File::open(path).map_err(with_path)?;
    let mut start = Vec::new();
    file.by_ref().take(4).read_to_end(&mut start)?;
    file.rewind()?;

    let input = if start.starts_with(GZIP_START) {
        // The list of the columns is at the end, so all of it is needed.
        let (mut unpacked, damage) = open_file(path, source.options.max_unpacked_bytes)?;
        let mut bytes = Vec::new();
        unpacked.read_to_end(&mut bytes)?;
        if let Some(error) = damage.get() {
            let error = format!("the .gz file is cut or damaged ({error})");
            return Err(to_error(error));
        }
        start = bytes.iter().copied().take(4).collect();
        Input::Bytes(bytes)
    } else {
        Input::File(file)
    };
    if start != expected {
        let error = "it does not start like one, so it can be another kind of file";
        return Err(to_error(error.to_string()));
    }
    Ok(input)
}
