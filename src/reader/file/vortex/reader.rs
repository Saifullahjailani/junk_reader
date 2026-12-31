use std::fs::File;
use std::io::{self, Read, Seek};

use super::chunks::Input;
use super::parser::VortexParser;
use crate::primitives::Source;
use crate::reader::ReadError;
use crate::reader::file::input::open_file;
use crate::reader::file::{Parser, Reader};

pub struct VortexReader;

const START: &[u8] = b"VTXF";
const GZIP_START: &[u8] = b"\x1f\x8b";

impl Reader for VortexReader {
    fn extensions(&self) -> &'static [&'static str] {
        &["vortex", "vtx"]
    }

    fn open(&self, source: &Source) -> Result<Box<dyn Parser>, ReadError> {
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
                return Err(ReadError::Vortex(error));
            }
            start = bytes.iter().copied().take(4).collect();
            Input::Bytes(bytes)
        } else {
            Input::File(file)
        };
        if start != START {
            let error = "it does not start like one, so it can be another kind of file";
            return Err(ReadError::Vortex(error.to_string()));
        }
        Ok(Box::new(VortexParser::open(input, source)?))
    }
}
