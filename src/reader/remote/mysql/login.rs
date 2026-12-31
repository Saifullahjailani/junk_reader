use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ::postgres::Config;
use ::postgres::config::{Host, SslMode};
use mysql_common::auth::plugins::{AuthProc, ChallengeResponsePlugin, Context};
use mysql_common::constants::CapabilityFlags;
use mysql_common::io::ParseBuf;
use mysql_common::packets::{AuthPlugin, HandshakePacket};
use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};
use socket2::{SockRef, TcpKeepalive};

use super::connection::{Connection, broken, unexpected};
use crate::reader::ReadError;
use crate::reader::remote::tls;

const MAX_PACKET: u32 = 1 << 30;
/// utf8mb4_general_ci, which all versions know.
const CHARACTER_SET: u8 = 45;
/// To notice a server that disappeared. Other systems wait for 2 hours.
const KEEPALIVE: Duration = Duration::from_secs(60);

const OLD_METHOD: &str = "this user has a login method that is too old and not safe";

/// Connects, turns on SSL and logs in.
pub fn login(config: &Config, ssl_ca: Option<&Path>) -> Result<Connection, ReadError> {
    let (host, port) = address(config)?;
    let tcp = connect(host, port, config.get_connect_timeout().copied())?;
    // The connection takes `tcp`, but the timeout is only for the login.
    let socket = tcp.try_clone().map_err(broken)?;

    let mut plain = Connection::new(Box::new(tcp.try_clone().map_err(broken)?), 0);
    let greeting: HandshakePacket = ParseBuf(plain.read()?)
        .parse(())
        .map_err(|_| unexpected())?;
    let greeting = greeting.into_owned();

    let mut flags = CapabilityFlags::CLIENT_PROTOCOL_41
        | CapabilityFlags::CLIENT_SECURE_CONNECTION
        | CapabilityFlags::CLIENT_LONG_PASSWORD
        | CapabilityFlags::CLIENT_TRANSACTIONS
        | CapabilityFlags::CLIENT_PLUGIN_AUTH;
    let database = config.get_dbname().unwrap_or_default();
    if !database.is_empty() {
        flags |= CapabilityFlags::CLIENT_CONNECT_WITH_DB;
    }

    let server_has_ssl = greeting
        .capabilities()
        .contains(CapabilityFlags::CLIENT_SSL);
    let has_ssl = match config.get_ssl_mode() {
        SslMode::Disable => false,
        SslMode::Prefer => server_has_ssl,
        _ if !server_has_ssl => {
            let error = "the server has no SSL, pass ssl=False to connect without SSL";
            return Err(ReadError::Connection(error.to_string()));
        }
        _ => true,
    };
    let mut connection = plain;
    if has_ssl {
        flags |= CapabilityFlags::CLIENT_SSL;
        connection.send(&answer_start(flags))?;
        // Whatever came before SSL is forgotten here, because anyone could have sent it.
        connection = Connection::new(Box::new(secure(tcp, host, ssl_ca)?), 2);
    }

    // The server asks for another method when the user has one.
    let method = match greeting.auth_plugin() {
        Some(AuthPlugin::CachingSha2Password) => AuthPlugin::CachingSha2Password,
        _ => AuthPlugin::MysqlNativePassword,
    };
    let secrets = Secrets {
        password: config.get_password().unwrap_or_default(),
        nonce: greeting.nonce(),
        has_ssl,
    };
    let mut login = Login::new(&method, secrets)?;

    let proof = login.first_answer()?;
    let mut answer = answer_start(flags);
    answer.extend(config.get_user().unwrap_or_default().bytes());
    answer.push(0);
    answer.push(proof.len() as u8); // 0, 20 or 32
    answer.extend(proof);
    if !database.is_empty() {
        answer.extend(database.bytes());
        answer.push(0);
    }
    answer.extend(method.as_bytes());
    answer.push(0);
    connection.send(&answer)?;
    login.finish(&mut connection)?;

    socket.set_read_timeout(None).map_err(broken)?;
    socket.set_write_timeout(None).map_err(broken)?;
    Ok(connection)
}

fn address(config: &Config) -> Result<(&str, u16), ReadError> {
    let port = config.get_ports().first().copied().unwrap_or(3306);
    match config.get_hosts() {
        [Host::Tcp(host)] => Ok((host, port)),
        _ => Err(failed("the url needs one host")),
    }
}

fn connect(host: &str, port: u16, timeout: Option<Duration>) -> Result<TcpStream, ReadError> {
    let wrong =
        |error: io::Error| ReadError::Connection(format!("error connecting to server: {error}"));
    // One name can have several addresses, such as ::1 and 127.0.0.1
    let mut last = io::Error::other("the host has no address");
    for address in (host, port).to_socket_addrs().map_err(wrong)? {
        let tcp = match timeout {
            Some(timeout) => TcpStream::connect_timeout(&address, timeout),
            None => TcpStream::connect(address),
        };
        match tcp {
            Ok(tcp) => {
                tcp.set_nodelay(true).map_err(wrong)?;
                tcp.set_read_timeout(timeout).map_err(wrong)?;
                tcp.set_write_timeout(timeout).map_err(wrong)?;
                let keepalive = TcpKeepalive::new().with_time(KEEPALIVE);
                SockRef::from(&tcp)
                    .set_tcp_keepalive(&keepalive)
                    .map_err(wrong)?;
                return Ok(tcp);
            }
            Err(error) => last = error,
        }
    }
    Err(wrong(last))
}

fn secure(
    mut tcp: TcpStream,
    host: &str,
    ca: Option<&Path>,
) -> Result<StreamOwned<ClientConnection, TcpStream>, ReadError> {
    let wrong =
        |error: String| ReadError::Connection(format!("error performing TLS handshake: {error}"));
    let config = Arc::new(tls::client_config(ca)?);
    let name = ServerName::try_from(host.to_string()).map_err(|error| wrong(error.to_string()))?;
    let mut tls = ClientConnection::new(config, name).map_err(|error| wrong(error.to_string()))?;
    while tls.is_handshaking() {
        tls.complete_io(&mut tcp)
            .map_err(|error| wrong(error.to_string()))?;
    }
    Ok(StreamOwned::new(tls, tcp))
}

/// The first 32 bytes of the answer, which also ask for SSL when sent alone.
fn answer_start(flags: CapabilityFlags) -> Vec<u8> {
    let mut start = flags.bits().to_le_bytes().to_vec();
    start.extend(MAX_PACKET.to_le_bytes());
    start.push(CHARACTER_SET);
    start.extend([0; 23]);
    start
}

/// One login method. The library does the calculations.
struct Login<'a> {
    method: AuthProc,
    secrets: Secrets<'a>,
}

struct Secrets<'a> {
    password: &'a [u8],
    /// Random bytes of the server, so that the answer is different every time.
    nonce: Vec<u8>,
    has_ssl: bool,
}

impl Context for &Secrets<'_> {
    fn pass(&self) -> &[u8] {
        self.password
    }
    fn is_ipc_transport(&self) -> bool {
        false
    }
    fn is_tls_transport(&self) -> bool {
        self.has_ssl
    }
    fn scramble(&self) -> &[u8] {
        &self.nonce
    }
    fn server_key_pem(&self) -> Option<&[u8]> {
        None // the server sends it when it is needed
    }
}

impl<'a> Login<'a> {
    fn new(method: &AuthPlugin, secrets: Secrets<'a>) -> Result<Self, ReadError> {
        match method {
            AuthPlugin::MysqlClearPassword if !secrets.has_ssl => {
                let error = "this user needs SSL, because the password is sent as it is";
                return Err(failed(error));
            }
            AuthPlugin::MysqlOldPassword => return Err(failed(OLD_METHOD)),
            _ => {}
        }
        let method = AuthProc::init(method).map_err(|_| {
            let name = String::from_utf8_lossy(method.as_bytes());
            failed(&format!("the login method {name} is not supported"))
        })?;
        Ok(Self { method, secrets })
    }

    fn first_answer(&mut self) -> Result<Vec<u8>, ReadError> {
        let nonce = self.secrets.nonce.clone();
        Ok(self.answer(&nonce)?.unwrap_or_default())
    }

    fn answer(&mut self, question: &[u8]) -> Result<Option<Vec<u8>>, ReadError> {
        let response = self.method.run(&self.secrets, question);
        // The error could say something about the password, so leave it out.
        let response = response.map_err(|_| unexpected())?;
        Ok(response.data().map(<[u8]>::to_vec))
    }

    fn finish(mut self, connection: &mut Connection) -> Result<(), ReadError> {
        // The longest method needs 4 steps, so a server cannot keep us here.
        for _ in 0..10 {
            let packet = connection.read()?.to_vec();
            let answer = match &packet[..] {
                [0, ..] => return Ok(()),
                [0xFE, request @ ..] => {
                    self = self.switch(request)?;
                    Some(self.first_answer()?)
                }
                [1, question @ ..] => self.answer(question)?,
                // The first versions of MariaDB with this method do not send the 1.
                question if matches!(self.method, AuthProc::Parsec(_)) => self.answer(question)?,
                _ => return Err(unexpected()),
            };
            if let Some(answer) = answer {
                connection.send(&answer)?;
            }
        }
        Err(unexpected())
    }

    /// The server wants another method: its name, 0, and new random bytes.
    fn switch(self, request: &[u8]) -> Result<Self, ReadError> {
        let end = request.iter().position(|byte| *byte == 0);
        let end = end.ok_or_else(|| failed(OLD_METHOD))?;
        let method = AuthPlugin::from_bytes(&request[..end]);

        // Some servers add a 0 at the end.
        let length = match method {
            AuthPlugin::Ed25519 | AuthPlugin::Parsec => 32,
            _ => 20,
        };
        let nonce = request[end + 1..].iter().copied().take(length).collect();
        Self::new(
            &method,
            Secrets {
                nonce,
                ..self.secrets
            },
        )
    }
}

fn failed(error: &str) -> ReadError {
    ReadError::Remote(error.to_string())
}
