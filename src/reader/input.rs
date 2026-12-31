use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use flate2::read::MultiGzDecoder;

/// The bytes of a file, already unpacked.
pub type Input = Box<dyn Read + Send + Sync>;

/// Says what was wrong, after a cut or damaged .gz file was read as far as possible.
pub type Damage = Arc<OnceLock<String>>;

/// Every gzip file starts with these bytes.
const GZIP_START: [u8; 2] = [0x1f, 0x8b];

/// Opens a file, and unpacks it while reading if it is a gzip file. The content
/// decides, because a file can have the wrong name.
///
/// A tiny file can unpack to many GB, so reading fails after `limit` bytes.
pub fn open_file(path: &Path, limit: Option<u64>) -> io::Result<(Input, Damage)> {
    let damage = Damage::default();
    let mut file = File::open(path)?;
    let mut start = Vec::new();
    file.by_ref().take(2).read_to_end(&mut start)?;
    file.rewind()?;

    if start == GZIP_START {
        let input = Unpacked {
            input: MultiGzDecoder::new(file),
            limit,
            unpacked: 0,
            error: None,
            damage: damage.clone(),
        };
        return Ok((Box::new(input), damage));
    }
    Ok((Box::new(file), damage))
}

/// "users.csv.gz" → "users.csv", other paths stay the same
pub fn inner_path(path: &Path) -> PathBuf {
    match path.extension() {
        Some(ext) if ext.eq_ignore_ascii_case("gz") => path.with_extension(""),
        _ => path.to_path_buf(),
    }
}

/// Fills the whole buffer when it can. One read of the decoder can give only a
/// few bytes, and the encoding is guessed from the first read.
struct Unpacked {
    input: MultiGzDecoder<File>,
    limit: Option<u64>,
    unpacked: u64,
    /// Given at the next read, after the bytes that were good.
    error: Option<io::Error>,
    damage: Damage,
}

impl Unpacked {
    /// The error for a file that is too large. It comes again at every read, so
    /// the file never looks finished.
    fn check_limit(&self) -> io::Result<()> {
        match self.limit {
            Some(limit) if self.unpacked > limit => Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!(
                    "this file is larger than {limit} bytes after unpacking, \
                     set max_unpacked_bytes to allow more"
                ),
            )),
            _ => Ok(()),
        }
    }
}

impl Read for Unpacked {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        self.check_limit()?;
        if self.damage.get().is_some() {
            return Ok(0);
        }

        let mut filled = 0;
        while filled < out.len() {
            match self.input.read(&mut out[filled..]) {
                Ok(0) => break,
                Ok(count) => filled += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                // Not from the disk, so the packed data is cut or damaged.
                Err(error) if error.raw_os_error().is_none() => {
                    let _ = self.damage.set(error.to_string());
                    break;
                }
                Err(error) if filled == 0 => return Err(error),
                Err(error) => {
                    self.error = Some(error);
                    break;
                }
            }
        }

        let before = self.unpacked;
        self.unpacked += filled as u64;
        // Give the bytes up to the limit first.
        if let Some(limit) = self.limit
            && self.unpacked > limit
        {
            filled = (limit - before) as usize;
            if filled == 0 {
                self.check_limit()?;
            }
        }
        Ok(filled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    fn gzip(text: &str) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(text.as_bytes()).unwrap();
        encoder.finish().unwrap()
    }

    /// Writes the bytes to a file and opens it.
    fn open(name: &str, bytes: &[u8], limit: Option<u64>) -> Input {
        open_with(name, bytes, limit).0
    }

    fn open_with(name: &str, bytes: &[u8], limit: Option<u64>) -> (Input, Damage) {
        let name = format!("junk_input_{}_{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        let input = open_file(&path, limit).unwrap();
        // Windows cannot always remove a file that is still open.
        let _ = std::fs::remove_file(path);
        input
    }

    fn read_all(name: &str, bytes: &[u8]) -> String {
        let mut text = String::new();
        open(name, bytes, None).read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn unpacks_only_gzip_files() {
        assert_eq!(read_all("plain", b"id\n1\n"), "id\n1\n");
        assert_eq!(read_all("empty", b""), "");
        assert_eq!(read_all("short", b"1"), "1");
        assert_eq!(read_all("gzip", &gzip("id\n1\n")), "id\n1\n");
    }

    #[test]
    fn reads_all_parts() {
        let parts = [gzip("id\n1\n"), gzip("2\n")].concat();
        assert_eq!(read_all("parts", &parts), "id\n1\n2\n");
    }

    #[test]
    fn the_first_read_is_full() {
        let parts = [gzip("id\n"), gzip(&"1,ali\n".repeat(50_000))].concat();
        let mut buffer = vec![0; 64 * 1024];
        let count = open("full", &parts, None).read(&mut buffer).unwrap();
        assert_eq!(count, buffer.len());
    }

    #[test]
    fn a_damaged_file_gives_its_good_bytes() {
        let rows = (0..20_000).map(|i| format!("{i},ali {}\n", i * 7));
        let text: String = rows.collect();
        let packed = gzip(&text);
        let half = packed.len() / 2;
        let mut wrong_sum = packed.clone();
        wrong_sum[packed.len() - 8] ^= 1;

        for (bytes, least) in [
            (&packed[..half], 1000),
            (&packed[..packed.len() - 1], text.len()),
            (&wrong_sum[..], text.len()),
            (&packed[..5], 0),
            (&[&packed[..], b"junk"].concat()[..], text.len()),
        ] {
            let (mut input, damage) = open_with("damaged", bytes, None);
            let mut good = Vec::new();
            input.read_to_end(&mut good).unwrap();
            assert!(good.len() >= least && text.as_bytes().starts_with(&good));
            assert!(damage.get().is_some());
            assert_eq!(input.read(&mut [0; 10]).unwrap(), 0); // stays at the end
        }

        let (mut input, damage) = open_with("good", &packed, None);
        input.read_to_end(&mut Vec::new()).unwrap();
        assert!(damage.get().is_none());
    }

    #[test]
    fn stops_at_the_limit() {
        let text = "1,ali\n".repeat(50_000);
        let size = text.len();
        let packed = gzip(&text);
        for limit in [size, size + 1] {
            let mut good = String::new();
            let mut input = open("fits", &packed, Some(limit as u64));
            input.read_to_string(&mut good).unwrap();
            assert_eq!(good.len(), size);
        }

        for limit in [0, 1, 1000, size - 1] {
            let mut good = Vec::new();
            let mut input = open("too_large", &packed, Some(limit as u64));
            for _ in 0..2 {
                let error = input.read_to_end(&mut good).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
            }
            assert_eq!(good, &text.as_bytes()[..limit]);
        }

        // Files that are not packed have no limit.
        let mut plain = open("no_limit", text.as_bytes(), Some(1));
        assert_eq!(plain.read_to_end(&mut Vec::new()).unwrap(), size);
    }

    #[test]
    fn removes_only_gz_from_the_path() {
        for (path, expected) in [
            ("a/users.csv.gz", "a/users.csv"),
            ("USERS.CSV.GZ", "USERS.CSV"),
            ("users.csv", "users.csv"),
            ("users", "users"),
        ] {
            assert_eq!(inner_path(Path::new(path)), Path::new(expected));
        }
    }
}
