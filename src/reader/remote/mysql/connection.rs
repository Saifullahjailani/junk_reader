use std::io::{self, BufReader, Read, Write};

use super::value::{Column, Fields};
use crate::reader::ReadError;

/// A connection with or without SSL.
pub trait Stream: Read + Write + Send + Sync {}
impl<T: Read + Write + Send + Sync> Stream for T {}

const QUIT: u8 = 1;
const QUERY: u8 = 3;
/// A longer message is sent in several parts.
const MAX_PART: usize = 0xFF_FFFF;

/// Sends and receives packets: 3 bytes for the length, 1 for the number of the
/// packet, and then the content.
pub struct Connection {
    stream: BufReader<Box<dyn Stream>>,
    number: u8,
    packet: Vec<u8>,
}

impl Connection {
    pub fn new(stream: Box<dyn Stream>, number: u8) -> Self {
        Self {
            stream: BufReader::with_capacity(64 * 1024, stream),
            number,
            packet: Vec::new(),
        }
    }

    /// Gives the next packet, or the error that the server sent.
    pub fn read(&mut self) -> Result<&[u8], ReadError> {
        self.packet.clear();
        loop {
            let mut header = [0; 4];
            self.stream.read_exact(&mut header).map_err(broken)?;
            let [a, b, c, number] = header;
            self.number = number.wrapping_add(1);

            // The length comes from the server, so `take` instead of reserving it all.
            let length = u32::from_le_bytes([a, b, c, 0]) as usize;
            let part = self.stream.by_ref().take(length as u64);
            if { part }.read_to_end(&mut self.packet).map_err(broken)? < length {
                return Err(broken(io::ErrorKind::UnexpectedEof.into()));
            }
            if length < MAX_PART {
                break;
            }
        }
        match self.packet.first() {
            Some(0xFF) => Err(server_error(&self.packet)),
            Some(_) => Ok(&self.packet),
            None => Err(unexpected()),
        }
    }

    /// Only for short content, which is all we send.
    pub fn send(&mut self, content: &[u8]) -> Result<(), ReadError> {
        if content.len() >= MAX_PART {
            return Err(ReadError::Remote("the name is too long".to_string()));
        }
        let mut packet = (content.len() as u32).to_le_bytes();
        packet[3] = self.number;
        self.number = self.number.wrapping_add(1);

        let packet = [&packet, content].concat();
        let stream = self.stream.get_mut();
        stream.write_all(&packet).map_err(broken)?;
        stream.flush().map_err(broken)
    }

    /// Runs SQL that gives no rows.
    pub fn run(&mut self, sql: &str) -> Result<(), ReadError> {
        match self.query(sql)? {
            [0, ..] => Ok(()),
            _ => Err(unexpected()),
        }
    }

    /// Starts a SELECT. After this, `next_row` gives the rows.
    pub fn select(&mut self, sql: &str) -> Result<Vec<Column>, ReadError> {
        // 0 is "no rows", and 0xFB asks for a file of this computer. Never send one.
        let packet = self.query(sql)?;
        if matches!(packet[0], 0 | 0xFB) {
            return Err(unexpected());
        }
        let count = Fields::new(packet).number()?;

        let mut columns = Vec::new();
        for _ in 0..count {
            columns.push(Column::parse(self.read()?)?);
        }
        match is_end(self.read()?) {
            true => Ok(columns),
            false => Err(unexpected()),
        }
    }

    pub fn next_row(&mut self) -> Result<Option<&[u8]>, ReadError> {
        let packet = self.read()?;
        Ok(Some(packet).filter(|packet| !is_end(packet)))
    }

    /// Without this, the server counts it as a broken connection.
    pub fn quit(&mut self) {
        self.number = 0;
        let _ = self.send(&[QUIT]);
    }

    fn query(&mut self, sql: &str) -> Result<&[u8], ReadError> {
        self.number = 0;
        self.send(&[&[QUERY], sql.as_bytes()].concat())?;
        self.read()
    }
}

/// A row can start with 0xFE too, but only when it is much longer.
fn is_end(packet: &[u8]) -> bool {
    packet[0] == 0xFE && packet.len() < 9
}

pub fn broken(error: io::Error) -> ReadError {
    ReadError::Connection(match error.kind() {
        io::ErrorKind::UnexpectedEof => "the server closed the connection".to_string(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => "connection timed out".to_string(),
        _ => error.to_string(),
    })
}

pub fn unexpected() -> ReadError {
    ReadError::Connection("the server sent something unexpected".to_string())
}

/// 0xFF, 2 bytes for the code, sometimes # and 5 letters, and then the message.
fn server_error(packet: &[u8]) -> ReadError {
    let code = match packet {
        [_, a, b, ..] => u16::from_le_bytes([*a, *b]),
        _ => return unexpected(),
    };
    let message = match &packet[3..] {
        [b'#', _, _, _, _, _, message @ ..] => message,
        message => message,
    };
    let message = String::from_utf8_lossy(message).into_owned();
    match code {
        // Too many connections, the server stops, or it ended this connection.
        1040 | 1053 | 1077 | 1079 | 1203 | 1226 | 1927 | 3169 | 4031 => {
            ReadError::Connection(message)
        }
        _ => ReadError::Remote(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives the bytes of a server, and accepts everything we send.
    struct Server(io::Cursor<Vec<u8>>);

    impl Read for Server {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Write for Server {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn connection(packets: &[&[u8]]) -> Connection {
        let mut bytes = Vec::new();
        for packet in packets {
            bytes.extend(&(packet.len() as u32).to_le_bytes()[..3]);
            bytes.push(0);
            bytes.extend(*packet);
        }
        Connection::new(Box::new(Server(io::Cursor::new(bytes))), 0)
    }

    #[test]
    fn joins_the_parts_of_a_long_packet() {
        let part = vec![7; MAX_PART];
        assert_eq!(
            connection(&[&part, &[1, 2]]).read().unwrap().len(),
            MAX_PART + 2
        );
        assert_eq!(connection(&[&part, &[]]).read().unwrap().len(), MAX_PART);
    }

    #[test]
    fn a_closed_connection_is_not_the_end() {
        for bytes in [&[][..], &[5, 0], &[5, 0, 0, 0, 1, 2]] {
            let server = Server(io::Cursor::new(bytes.to_vec()));
            let mut connection = Connection::new(Box::new(server), 0);
            let error = connection.next_row().unwrap_err().to_string();
            assert!(error.contains("closed the connection"), "{error}");
        }
    }

    #[test]
    fn reads_errors_with_and_without_a_state() {
        for (packet, is_connection) in [
            (&b"\xFF\x10\x04Too many"[..], true),
            (b"\xFF\x10\x04#08004Too many", true),
            (b"\xFF\x15\x04#28000Too many", false),
        ] {
            let error = connection(&[packet]).read().unwrap_err();
            assert_eq!(matches!(error, ReadError::Connection(_)), is_connection);
            assert!(error.to_string().ends_with(": Too many"), "{error}");
        }
    }

    #[test]
    fn never_sends_a_file_and_never_crashes() {
        for packets in [
            &[&b"\xFB/etc/passwd"[..]][..],
            &[&[0]],
            &[&[]],
            &[&[0xFF]],
            &[&[0xFC, 1]],
            &[&[1], &[3, 1]],
            &[
                &[1],
                &[0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            ],
        ] {
            assert!(connection(packets).select("SELECT 1").is_err());
        }
    }
}
