use std::{
    borrow::Cow,
    collections::VecDeque,
    io::{self, BufRead, BufReader, Read},
    sync::Arc,
};

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{CoderResult, Decoder, Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

use crate::primitives::{Issue, IssueType, Pointer, Source};
use crate::reader::ReadError;

use super::{
    file_kind::{Format, binary_kind, text_kind},
    input::{Damage, Input, open_file},
    sql::encoding::{BinaryValues, declared},
};

/// How much of the file is used to guess the encoding.
const SAMPLE_BYTES: usize = 64 * 1024;
/// JSON files can hold everything on one line, so longer lines come in pieces.
const PIECE_BYTES: u64 = 64 * 1024;

pub struct Line {
    pub text: String,
    /// What was wrong with the encoding of this line, if anything.
    pub problem: Option<String>,
    /// False when this is the next piece of a very long line.
    pub new_line: bool,
}

/// Reads any text file line by line, and turns it into UTF-8.
pub struct TextReader {
    input: Box<dyn BufRead + Send + Sync>,
    encoding: &'static Encoding,
    guessed: bool,
    /// The encoding that an SQL dump names itself.
    declared: Option<&'static Encoding>,
    binary_values: Option<BinaryValues>, // only in SQL dumps
    old_text: EncodingDetector,          // learns from every line that is not UTF-8
    pending: VecDeque<Line>,             // lines to read again
    line: usize,
    line_end: u8,
    piece: u64, // the longest text that is read at once
    inside_line: bool,
    damage: Damage,
}

impl TextReader {
    /// Detects the encoding when `encoding` is `None`.
    pub fn open(
        source: &Source,
        encoding: Option<&str>,
        format: Format,
    ) -> Result<Self, ReadError> {
        let path = &source.path;
        let chosen = match encoding {
            Some(name) => Some(
                Encoding::for_label(name.as_bytes())
                    .ok_or_else(|| ReadError::UnknownEncoding(name.to_string()))?,
            ),
            None => None,
        };

        let with_path =
            |error: io::Error| io::Error::new(error.kind(), format!("{error}: {}", path.display()));
        let (file, damage) =
            open_file(path, source.options.max_unpacked_bytes).map_err(with_path)?;
        let mut file = BufReader::with_capacity(SAMPLE_BYTES, file);
        let sample = file.fill_buf().map_err(with_path)?;

        let not_a_table = |kind| ReadError::NotATable {
            kind,
            format,
            path: path.display().to_string(),
        };

        let is_sql = format == Format::Sql;
        let without_binary = match is_sql {
            true => BinaryValues::default().convert(sample, true),
            false => Cow::Borrowed(sample),
        };
        let declared = is_sql.then(|| declared(sample)).flatten();

        let mut old_text = EncodingDetector::new(Iso2022JpDetection::Deny);
        for line in without_binary.split(|b| matches!(b, b'\n' | b'\r')) {
            if std::str::from_utf8(line).is_err() {
                old_text.feed(line, false);
                old_text.feed(b"\n", false);
            }
        }

        // Some files start with invisible bytes that name their encoding.
        let marker = Encoding::for_bom(sample);
        let (encoding, guessed) = match (marker, chosen) {
            (Some((encoding, _)), _) => (encoding, false),
            (None, Some(encoding)) => (encoding, false),
            (None, None) => match (detect(&without_binary), declared) {
                (Some(encoding), _) => (encoding, false),
                (None, Some(encoding)) => (encoding, false),
                (None, None) => (old_encoding(&old_text), true),
            },
        };
        // UTF-16 has many zero bytes, so it would look like a binary file.
        if encoding.is_ascii_compatible()
            && let Some(kind) = binary_kind(&without_binary, format)
        {
            return Err(not_a_table(kind));
        }
        drop(without_binary);
        file.consume(marker.map_or(0, |(_, length)| length));

        // Encodings such as UTF-16 must be converted before looking for line breaks.
        let mut input: Box<dyn BufRead + Send + Sync> = if encoding.is_ascii_compatible() {
            Box::new(file)
        } else {
            Box::new(BufReader::new(Transcoder {
                input: file,
                decoder: encoding.new_decoder_without_bom_handling(),
                done: false,
            }))
        };

        let start = input.fill_buf()?;
        if let Some(kind) = text_kind(start, format) {
            return Err(not_a_table(kind));
        }
        let line_end = detect_line_end(start);

        Ok(Self {
            input,
            encoding,
            guessed,
            declared,
            binary_values: is_sql.then(BinaryValues::default),
            old_text,
            pending: VecDeque::new(),
            line: 0,
            line_end,
            piece: if format == Format::Csv {
                u64::MAX
            } else {
                PIECE_BYTES
            },
            inside_line: false,
            damage,
        })
    }

    pub fn encoding(&self) -> &'static str {
        self.encoding.name()
    }

    /// The last line and what was wrong, when a .gz file could not be unpacked
    /// to its end.
    pub fn damage(&self) -> Option<(usize, &str)> {
        let damage = self.damage.get()?;
        Some((self.line.max(1), damage))
    }

    /// Says that the encoding of the whole file is a guess.
    pub fn guess_issue(&self, table: &Arc<str>) -> Option<Issue> {
        self.guessed.then(|| {
            let fix = format!("guessed {} for the whole file", self.encoding());
            let ptr = Pointer::new(table.clone(), 1);
            Issue::new(IssueType::ENCODING, ptr, fix, "")
        })
    }

    /// Says what was wrong with the encoding of the last line.
    pub fn line_issue(&self, table: &Arc<str>, line: &Line) -> Option<Issue> {
        line.problem.as_ref().map(|problem| {
            let ptr = Pointer::new(table.clone(), self.line);
            Issue::new(
                IssueType::ENCODING,
                ptr,
                problem.as_str(),
                line.text.clone(),
            )
        })
    }

    /// False when the next text belongs to the same line.
    pub fn line_ended(&self) -> bool {
        match self.pending.front() {
            Some(line) => line.new_line,
            None => !self.inside_line,
        }
    }

    /// The number of the last line that was read.
    pub fn line(&self) -> usize {
        self.line
    }

    pub fn next_line(&mut self) -> Option<io::Result<Line>> {
        let line = match self.pending.pop_front() {
            Some(line) => line,
            None => match self.read_line() {
                Ok(line) => line?,
                Err(error) => return Some(Err(error)),
            },
        };
        self.line += usize::from(line.new_line);
        Some(Ok(line))
    }

    /// Puts lines back, so they are read again.
    pub fn put_back(&mut self, lines: Vec<Line>) {
        self.line -= lines.iter().filter(|line| line.new_line).count();
        for line in lines.into_iter().rev() {
            self.pending.push_front(line);
        }
    }

    /// Looks at the next lines without moving forward.
    pub fn peek(&mut self, count: usize) -> io::Result<Vec<&str>> {
        while self.pending.len() < count {
            match self.read_line()? {
                Some(line) => self.pending.push_back(line),
                None => break,
            }
        }
        Ok(self
            .pending
            .iter()
            .take(count)
            .map(|line| line.text.as_str())
            .collect())
    }

    /// Looks at the next lines, until they have about this many bytes.
    pub fn peek_bytes(&mut self, bytes: usize) -> io::Result<Vec<&str>> {
        let mut found: usize = self.pending.iter().map(|line| line.text.len() + 1).sum();
        while found < bytes {
            let Some(line) = self.read_line()? else {
                break;
            };
            found += line.text.len() + 1;
            self.pending.push_back(line);
        }
        Ok(self.pending.iter().map(|line| line.text.as_str()).collect())
    }

    /// Reads one line from the file. Gives `None` at the end.
    fn read_line(&mut self) -> io::Result<Option<Line>> {
        let mut bytes = Vec::new();
        let mut start = (&mut self.input).take(self.piece);
        if start.read_until(self.line_end, &mut bytes)? == 0 {
            return Ok(None);
        }
        if bytes.len() as u64 == self.piece && !bytes.ends_with(&[self.line_end]) {
            self.finish_piece(&mut bytes)?;
        }

        let new_line = !self.inside_line;
        self.inside_line = !bytes.ends_with(&[self.line_end]);

        if bytes.ends_with(&[self.line_end]) {
            bytes.pop();
            if bytes.ends_with(b"\r") {
                bytes.pop();
            }
        }

        if let Some(values) = &mut self.binary_values
            && let Cow::Owned(changed) = values.convert(&bytes, new_line)
        {
            bytes = changed;
        }
        let (text, problem) = self.decode(bytes);
        Ok(Some(Line {
            text,
            problem,
            new_line,
        }))
    }

    /// Ends a piece after a comma or a tag, because no letter in any encoding is
    /// cut in half there.
    fn finish_piece(&mut self, bytes: &mut Vec<u8>) -> io::Result<()> {
        loop {
            let next = self.input.fill_buf()?;
            let end = next
                .iter()
                .position(|b| matches!(*b, b',' | b'>') || *b == self.line_end);
            let length = end.map_or(next.len(), |end| end + 1);
            bytes.extend_from_slice(&next[..length]);
            self.input.consume(length);
            if end.is_some() || length == 0 {
                return Ok(());
            }
        }
    }

    /// Gives the text, and what was wrong with its encoding.
    fn decode(&mut self, bytes: Vec<u8>) -> (String, Option<String>) {
        let is_utf8 = self.encoding == UTF_8 || !self.encoding.is_ascii_compatible();

        // The user chose another encoding: always use it.
        if !is_utf8 && !self.guessed {
            let (text, bad) = self.encoding.decode_without_bom_handling(&bytes);
            let problem = bad.then(|| "replaced unreadable characters".to_string());
            return (text.into_owned(), problem);
        }

        match String::from_utf8(bytes) {
            Ok(text) => (text, None),
            Err(error) => {
                let bytes = error.as_bytes();
                // The file was cut in the middle of the last letter. The other
                // letters show that the text is UTF-8.
                let place = error.utf8_error();
                let is_cut = place.error_len().is_none();
                if is_utf8 && is_cut && !bytes[..place.valid_up_to()].is_ascii() {
                    let problem = "replaced unreadable characters".to_string();
                    let text = String::from_utf8_lossy(bytes).into_owned();
                    return (text, Some(problem));
                }
                if self.binary_values.is_some()
                    && let Some(text) = mostly_utf8(bytes)
                {
                    let problem = "replaced unreadable characters".to_string();
                    return (text, Some(problem));
                }
                let encoding = if self.guessed {
                    self.encoding
                } else if let Some(encoding) = self.declared {
                    encoding
                } else {
                    self.old_text.feed(bytes, false);
                    self.old_text.feed(b"\n", false);
                    old_encoding(&self.old_text)
                };

                let (text, bad) = encoding.decode_without_bom_handling(bytes);
                let problem = (is_utf8 || bad).then(|| format!("read as {}", encoding.name()));
                (text.into_owned(), problem)
            }
        }
    }
}

/// One bad letter must not change the good ones, because a line of an SQL dump
/// can hold thousands of rows. `None` when the text is in an older encoding.
fn mostly_utf8(bytes: &[u8]) -> Option<String> {
    let mut good = 0;
    let mut bad = 0;
    for chunk in bytes.utf8_chunks() {
        good += chunk.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += usize::from(!chunk.invalid().is_empty());
    }
    (good > bad).then(|| String::from_utf8_lossy(bytes).into_owned())
}

/// Old Mac files end their lines with `\r` and have no `\n` at all.
fn detect_line_end(sample: &[u8]) -> u8 {
    // A `\r` at the very end can be the first half of `\r\n`.
    let before_last = &sample[..sample.len().saturating_sub(1)];
    if before_last.contains(&b'\r') && !sample.contains(&b'\n') {
        b'\r'
    } else {
        b'\n'
    }
}

/// Guesses which older encoding was used, such as windows-1251 for Russian.
fn old_encoding(detector: &EncodingDetector) -> &'static Encoding {
    let encoding = detector.guess(None, Utf8Detection::Deny);
    if encoding.is_ascii_compatible() {
        encoding
    } else {
        WINDOWS_1252
    }
}

/// Guesses the encoding from the start of a file. `None` means an older one.
fn detect(sample: &[u8]) -> Option<&'static Encoding> {
    // UTF-16 stores plain letters as two bytes, and one of them is zero.
    let half = sample.len() / 2;
    let zeros = |start: usize| {
        sample
            .iter()
            .skip(start)
            .step_by(2)
            .filter(|b| **b == 0)
            .count()
    };
    let (even, odd) = (zeros(0), zeros(1));
    if odd * 2 > half && even * 10 < half {
        return Some(UTF_16LE);
    }
    if even * 2 > half && odd * 10 < half {
        return Some(UTF_16BE);
    }

    // The sample can stop in the middle of a character, so end it at a line break.
    let end = sample
        .iter()
        .rposition(|b| matches!(b, b'\n' | b'\r'))
        .unwrap_or(sample.len());

    let mut good = 0;
    let mut bad = 0;
    for chunk in sample[..end].utf8_chunks() {
        good += chunk.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += usize::from(!chunk.invalid().is_empty());
    }

    (bad <= good).then_some(UTF_8)
}

/// Converts a whole file to UTF-8 while it is being read.
struct Transcoder {
    input: BufReader<Input>,
    decoder: Decoder,
    done: bool,
}

impl Read for Transcoder {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while !self.done {
            let bytes = self.input.fill_buf()?;
            let last = bytes.is_empty();
            let (result, read, written, _) = self.decoder.decode_to_utf8(bytes, out, last);
            self.input.consume(read);
            self.done = last && result == CoderResult::InputEmpty;

            if written > 0 {
                return Ok(written);
            }
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_encodings() {
        let utf16le: Vec<u8> = "id,name\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let utf16be: Vec<u8> = "id,name\n"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();

        assert_eq!(detect(b""), Some(UTF_8));
        assert_eq!(detect(b"id,name\n1,ali\n"), Some(UTF_8));
        assert_eq!(detect("1,José\n".as_bytes()), Some(UTF_8));
        assert_eq!(detect(b"1,Jos\xe9\n"), None);
        assert_eq!(detect(&utf16le), Some(UTF_16LE));
        assert_eq!(detect(&utf16be), Some(UTF_16BE));
    }

    #[test]
    fn detects_line_ends() {
        assert_eq!(detect_line_end(b"id\r1\r2"), b'\r');
        assert_eq!(detect_line_end(b"id\n1\n"), b'\n');
        assert_eq!(detect_line_end(b"id\r\n1\r\n"), b'\n');
        assert_eq!(detect_line_end(b"id\r"), b'\n');
        assert_eq!(detect_line_end(b""), b'\n');
    }

    #[test]
    fn one_bad_line_does_not_change_the_encoding() {
        assert_eq!(detect(b"Zo\xc3\xab\nJos\xc3\xa9\nJos\xe9\n"), Some(UTF_8));
    }
}
