use std::borrow::Cow;

use encoding_rs::{Encoding, UTF_8};

/// Finds the encoding that a dump names itself, such as SET NAMES latin1.
pub fn declared(sample: &[u8]) -> Option<&'static Encoding> {
    let text = String::from_utf8_lossy(sample).to_ascii_lowercase();

    ["set names", "client_encoding", "\\encoding"]
        .iter()
        .flat_map(|word| text.match_indices(word).map(|(at, word)| at + word.len()))
        .find_map(|at| {
            let start = |c: char| c.is_whitespace() || matches!(c, '=' | '\'' | '"');
            let rest = text[at..].trim_start_matches(start);
            let rest = rest.strip_prefix("to ").unwrap_or(rest);
            let rest = rest.trim_start_matches(start);
            let is_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
            let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
            find(&rest[..end])
        })
        .filter(|encoding| encoding.is_ascii_compatible() && *encoding != UTF_8)
}

/// Databases have their own names for some encodings.
fn find(name: &str) -> Option<&'static Encoding> {
    let label = match name {
        "ujis" | "eucjpms" | "euc_jp" => "euc-jp",
        "cp932" | "sjis" => "shift_jis",
        "euckr" | "euc_kr" | "uhc" => "euc-kr",
        "gb2312" | "euc_cn" => "gbk",
        "koi8r" | "koi8" => "koi8-r",
        "koi8u" => "koi8-u",
        "latin7" | "win1257" => "windows-1257",
        "latin9" => "iso-8859-15",
        "hebrew" => "iso-8859-8",
        "greek" => "iso-8859-7",
        "tis620" | "win874" => "windows-874",
        _ => {
            let number = name.strip_prefix("win").filter(|n| n.starts_with("125"));
            return match number {
                Some(number) => Encoding::for_label(format!("windows-{number}").as_bytes()),
                None => Encoding::for_label(name.as_bytes()),
            };
        }
    };
    Encoding::for_label(label.as_bytes())
}

const MARKER: &[u8] = b"_binary '";

/// mysqldump writes images and other binary values as raw bytes. They are not
/// text in any encoding, so they become 0x4A.. before the text is decoded.
#[derive(Default)]
pub struct BinaryValues {
    inside: bool,
    escaped: bool,
}

impl BinaryValues {
    /// A long line comes in pieces, so a value can continue in the next one.
    pub fn convert<'a>(&mut self, bytes: &'a [u8], new_line: bool) -> Cow<'a, [u8]> {
        if new_line {
            *self = Self::default();
        }
        if !self.inside && find_marker(bytes).is_none() {
            return Cow::Borrowed(bytes);
        }

        let mut out = Vec::with_capacity(bytes.len() * 2);
        let mut at = 0;
        while at < bytes.len() {
            if !self.inside {
                let Some(start) = find_marker(&bytes[at..]) else {
                    out.extend_from_slice(&bytes[at..]);
                    break;
                };
                out.extend_from_slice(&bytes[at..at + start]);
                out.extend_from_slice(b"0x");
                at += start + MARKER.len();
                self.inside = true;
                continue;
            }

            let byte = bytes[at];
            at += 1;
            let value = if std::mem::take(&mut self.escaped) {
                match byte {
                    b'0' => 0,
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'b' => 8,
                    b'Z' => 26,
                    other => other,
                }
            } else if byte == b'\\' {
                self.escaped = true;
                continue;
            } else if byte == b'\'' && bytes.get(at) == Some(&b'\'') {
                at += 1;
                byte
            } else if byte == b'\'' {
                self.inside = false;
                continue;
            } else {
                byte
            };
            const DIGITS: &[u8] = b"0123456789ABCDEF";
            out.push(DIGITS[usize::from(value >> 4)]);
            out.push(DIGITS[usize::from(value & 15)]);
        }
        Cow::Owned(out)
    }
}

fn find_marker(bytes: &[u8]) -> Option<usize> {
    let mut from = 0;
    while let Some(step) = bytes[from..].iter().position(|b| *b == b'_') {
        let at = from + step;
        let starts_value = at == 0 || matches!(bytes[at - 1], b'(' | b',' | b' ');
        if starts_value && bytes[at..].starts_with(MARKER) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_encoding_in_a_dump() {
        let name = |text: &str| declared(text.as_bytes()).map(|e| e.name());
        assert_eq!(name("SET NAMES latin1;"), Some("windows-1252"));
        assert_eq!(
            name("SET client_encoding = 'WIN1251';"),
            Some("windows-1251")
        );
        assert_eq!(name("SET client_encoding TO 'SJIS';"), Some("Shift_JIS"));
        assert_eq!(name("/*!50503 SET NAMES utf8mb4 */;"), None);
        assert_eq!(name("SET client_encoding = 'SQL_ASCII';"), None);
    }

    #[test]
    fn binary_values_become_hex() {
        let mut values = BinaryValues::default();
        let line = b"(1,_binary '\xFF\\0\\'a',2),(2,_binary '\x01,";
        assert_eq!(
            values.convert(line, true).as_ref(),
            b"(1,0xFF002761,2),(2,0x012C"
        );
        assert_eq!(values.convert(b"\x02','x')", false).as_ref(), b"02,'x')");
        assert_eq!(values.convert(b"(3,'x')", true).as_ref(), b"(3,'x')");
    }
}
