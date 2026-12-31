use super::connection::unexpected;
use crate::reader::ReadError;

/// The number of the character set that means "bytes".
const BINARY: u16 = 63;
const BIT: u8 = 16;
/// VARCHAR, all kinds of BLOB, VAR_STRING, STRING and GEOMETRY.
const TEXT_OR_BYTES: [u8; 8] = [15, 249, 250, 251, 252, 253, 254, 255];

pub struct Column {
    pub name: String,
    character_set: u16,
    kind: u8,
}

impl Column {
    pub fn parse(packet: &[u8]) -> Result<Self, ReadError> {
        let mut fields = Fields::new(packet);
        for _ in ["catalog", "database", "alias of the table", "table"] {
            fields.text()?;
        }
        let name = String::from_utf8_lossy(fields.text()?).into_owned();
        let _original_name = fields.text()?;
        let _length_of_the_rest = fields.number()?;
        let [a, b, _, _, _, _, kind] = *fields.take(7)? else {
            return Err(unexpected());
        };
        Ok(Self {
            name,
            character_set: u16::from_le_bytes([a, b]),
            kind,
        })
    }

    /// The server already sends numbers and dates as text. Bytes that are no text
    /// become \x00ff, like in PostgreSQL.
    pub fn to_text(&self, value: &[u8]) -> String {
        if self.kind == BIT && value.len() <= 8 {
            let number = value
                .iter()
                .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
            return number.to_string();
        }
        let is_bytes = self.character_set == BINARY && TEXT_OR_BYTES.contains(&self.kind);
        match std::str::from_utf8(value) {
            Ok(text) if !is_bytes => text.to_string(),
            _ => hex(value),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(2 + bytes.len() * 2);
    text.push_str("\\x");
    for byte in bytes {
        text.push(DIGITS[usize::from(byte >> 4)] as char);
        text.push(DIGITS[usize::from(byte & 15)] as char);
    }
    text
}

/// Reads the values in a packet, one after the other.
pub struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Fields<'a> {
    pub fn new(packet: &'a [u8]) -> Self {
        Self { rest: packet }
    }

    pub fn take(&mut self, length: usize) -> Result<&'a [u8], ReadError> {
        let (taken, rest) = self.rest.split_at_checked(length).ok_or_else(unexpected)?;
        self.rest = rest;
        Ok(taken)
    }

    /// Small numbers are 1 byte. The others say first how many bytes they have.
    pub fn number(&mut self) -> Result<usize, ReadError> {
        let length = match self.take(1)?[0] {
            small @ 0..=0xFA => return Ok(small.into()),
            0xFC => 2,
            0xFD => 3,
            0xFE => 8,
            _ => return Err(unexpected()),
        };
        let mut bytes = [0; 8];
        bytes[..length].copy_from_slice(self.take(length)?);
        usize::try_from(u64::from_le_bytes(bytes)).map_err(|_| unexpected())
    }

    pub fn text(&mut self) -> Result<&'a [u8], ReadError> {
        let length = self.number()?;
        self.take(length)
    }

    pub fn text_or_null(&mut self) -> Result<Option<&'a [u8]>, ReadError> {
        if self.rest.first() == Some(&0xFB) {
            self.rest = &self.rest[1..];
            return Ok(None);
        }
        self.text().map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_text() {
        const UTF8: u16 = 45;
        for (kind, character_set, value, expected) in [
            (253, UTF8, "é".as_bytes(), "é"),
            (253, UTF8, b"a\xFF", "\\x61ff"),
            (253, BINARY, b"ab", "\\x6162"),
            (252, BINARY, b"", "\\x"),
            (3, BINARY, b"42", "42"),
            (245, BINARY, b"{}", "{}"), // JSON
            (BIT, BINARY, b"\x01", "1"),
            (BIT, BINARY, b"\x01\x00", "256"),
        ] {
            let name = String::new();
            let column = Column {
                name,
                character_set,
                kind,
            };
            assert_eq!(column.to_text(value), expected);
        }
    }

    #[test]
    fn reads_values_and_null() {
        let long = [&[0xFC, 0x2C, 1][..], &[b'x'; 300]].concat();
        let packet = [&b"\x02ab\xFB\x00"[..], &long].concat();
        let mut fields = Fields::new(&packet);

        assert_eq!(fields.text_or_null().unwrap(), Some(&b"ab"[..]));
        assert_eq!(fields.text_or_null().unwrap(), None);
        assert_eq!(fields.text_or_null().unwrap(), Some(&b""[..]));
        assert_eq!(fields.text_or_null().unwrap().unwrap().len(), 300);
        assert!(fields.text_or_null().is_err());
    }
}
