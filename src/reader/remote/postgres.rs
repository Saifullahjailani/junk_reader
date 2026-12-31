use std::error::Error;
use std::io;
use std::sync::Mutex;

use ::postgres::config::SslMode;
use ::postgres::{Client, NoTls, SimpleQueryMessage};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::settings::settings;
use super::{Batch, RemoteSource, RemoteTable, tls};
use crate::reader::ReadError;

const TLS_ERROR: &str = "error performing TLS handshake";

/// Reads one table in batches, and never changes anything.
pub struct PostgresReader {
    /// `Client` is not `Sync`, but a Python class needs that. `get_mut()` does
    /// not have to lock. `None` after the last row.
    client: Mutex<Option<Client>>,
    columns: Vec<String>,
}

impl PostgresReader {
    pub fn open(source: &RemoteSource) -> Result<Self, ReadError> {
        let mut client = connect(source)?;

        // All batches come from one transaction, so they show the same moment
        // even if someone changes the table meanwhile. Dates look like 2025-10-13.
        let table = quote(&source.table);
        client
            .batch_execute(&format!(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                 SET LOCAL datestyle = 'ISO';
                 DECLARE junk_rows NO SCROLL CURSOR FOR SELECT * FROM {table}"
            ))
            .map_err(remote_error)?;

        let mut reader = Self {
            client: Mutex::new(Some(client)),
            columns: Vec::new(),
        };
        reader.fetch(0)?; // gives only the columns
        Ok(reader)
    }

    fn fetch(&mut self, size: usize) -> Result<Batch, ReadError> {
        let Some(client) = self.client() else {
            return Ok(Vec::new());
        };
        // This kind of query gives every value as text.
        let messages = client
            .simple_query(&format!("FETCH FORWARD {size} FROM junk_rows"))
            .map_err(remote_error)?;

        let mut rows = Vec::with_capacity(messages.len());
        for message in messages {
            match message {
                // The server sends these with every batch, but they never change.
                SimpleQueryMessage::RowDescription(columns) if self.columns.is_empty() => {
                    let names = columns.iter().map(|column| column.name().to_string());
                    self.columns = names.collect();
                }
                SimpleQueryMessage::Row(row) => {
                    let values = (0..row.len()).map(|index| row.try_get(index));
                    let values = values.map(|value| Ok(value?.map(str::to_string)));
                    rows.push(values.collect::<Result<_, _>>().map_err(remote_error)?);
                }
                _ => {}
            }
        }
        Ok(rows)
    }

    fn client(&mut self) -> &mut Option<Client> {
        // Another thread can only have crashed while it had the client.
        self.client
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
    }
}

impl RemoteTable for PostgresReader {
    fn columns(&self) -> &[String] {
        &self.columns
    }

    fn next_batch(&mut self, size: usize) -> Result<Batch, ReadError> {
        let rows = self.fetch(size)?;
        if rows.len() < size {
            // An open transaction would keep the server from cleaning up.
            *self.client() = None;
        }
        Ok(rows)
    }
}

fn connect(source: &RemoteSource) -> Result<Client, ReadError> {
    let config = settings(source, &source.url)?;
    if config.get_ssl_mode() == SslMode::Disable {
        return config.connect(NoTls).map_err(remote_error);
    }
    let tls = tls::client_config(source.ssl_ca.as_deref())?;
    config
        .connect(MakeRustlsConnect::new(tls))
        .map_err(remote_error)
}

/// Makes a name safe to use in SQL: public.users → "public"."users"
fn quote(name: &str) -> String {
    let parts = name.split('.');
    let parts = parts.map(|part| format!("\"{}\"", part.replace('"', "\"\"")));
    parts.collect::<Vec<_>>().join(".")
}

/// The text of the library is often only "db error", so use the one of the server.
fn remote_error(error: ::postgres::Error) -> ReadError {
    if let Some(error) = error.as_db_error() {
        let message = error.message().to_string();
        // Connection problems, too many connections, and a server that stops.
        return match error.code().code().get(..2) {
            Some("08" | "53" | "57") => ReadError::Connection(message),
            _ => ReadError::Remote(message),
        };
    }

    let text = error.to_string();
    let Some(cause) = error.source() else {
        return match error.is_closed() {
            true => ReadError::Connection(text),
            false => ReadError::Remote(text),
        };
    };
    // For a wrong URL, the cause can hold a part of it, such as the password.
    if cause.is::<io::Error>() || text == TLS_ERROR {
        let cause = cause.to_string();
        let hint = match cause.contains("does not support TLS") {
            true => ", pass ssl=False to connect without SSL",
            false => "",
        };
        return ReadError::Connection(format!("{text}: {cause}{hint}"));
    }
    ReadError::Remote(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_names() {
        for (name, expected) in [
            ("users", r#""users""#),
            ("My Users", r#""My Users""#),
            ("public.users", r#""public"."users""#),
            (r#"a"b"#, r#""a""b""#),
            ("x; DROP TABLE users", r#""x; DROP TABLE users""#),
        ] {
            assert_eq!(quote(name), expected);
        }
    }
}
