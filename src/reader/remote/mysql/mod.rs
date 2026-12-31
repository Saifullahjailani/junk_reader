//! MySQL and MariaDB speak the same protocol, so one reader is enough for both.

mod connection;
mod login;
mod value;

use super::settings::settings;
use super::{Batch, RemoteSource, RemoteTable};
use crate::reader::ReadError;
use connection::Connection;
use value::{Column, Fields};

pub struct MysqlReader {
    state: State,
    columns: Vec<Column>,
    names: Vec<String>,
}

enum State {
    Reading(Connection),
    Done,
    /// The server waits for us after an error, so reading again would never end.
    Broken,
}

impl MysqlReader {
    /// `rest` is the URL without mysql://
    pub fn open(source: &RemoteSource, rest: &str) -> Result<Self, ReadError> {
        let config = settings(source, &format!("postgres://{}", with_port(rest)))?;
        let mut connection = login::login(&config, source.ssl_ca.as_deref())?;

        connection.run("SET NAMES utf8mb4")?;
        // The server sends the rows while we read them. It would hang up when the
        // caller works on one batch for longer than this, which is 60 s normally.
        connection.run("SET SESSION net_write_timeout = 86400")?;
        connection.run("START TRANSACTION READ ONLY")?;

        let columns = connection.select(&format!("SELECT * FROM {}", quote(&source.table)))?;
        Ok(Self {
            names: columns.iter().map(|column| column.name.clone()).collect(),
            columns,
            state: State::Reading(connection),
        })
    }

    fn read(&mut self, size: usize) -> Result<Batch, ReadError> {
        let mut rows = Vec::new();
        while rows.len() < size {
            let State::Reading(connection) = &mut self.state else {
                break;
            };
            let Some(packet) = connection.next_row()? else {
                connection.quit();
                self.state = State::Done;
                break;
            };
            let mut fields = Fields::new(packet);
            let values = self.columns.iter().map(|column| {
                let value = fields.text_or_null()?;
                Ok(value.map(|value| column.to_text(value)))
            });
            rows.push(values.collect::<Result<_, ReadError>>()?);
        }
        Ok(rows)
    }
}

impl RemoteTable for MysqlReader {
    fn columns(&self) -> &[String] {
        &self.names
    }

    fn next_batch(&mut self, size: usize) -> Result<Batch, ReadError> {
        if matches!(self.state, State::Broken) {
            let error = "reading stopped at an earlier error";
            return Err(ReadError::Connection(error.to_string()));
        }
        let rows = self.read(size);
        if rows.is_err() {
            self.state = State::Broken;
        }
        rows
    }
}

/// The settings are read by the PostgreSQL library, which would add its own port.
fn with_port(rest: &str) -> String {
    let start = rest.find('@').map_or(0, |index| index + 1);
    let length = rest[start..].find(['/', '?']);
    let end = length.map_or(rest.len(), |length| start + length);

    // An address like [::1] has colons too.
    let host = &rest[start..end];
    let after_address = host.rsplit(']').next().unwrap_or(host);
    match host.is_empty() || after_address.contains(':') {
        true => rest.to_string(),
        false => format!("{}:3306{}", &rest[..end], &rest[end..]),
    }
}

/// Makes a name safe to use in SQL: shop.users → `shop`.`users`
fn quote(name: &str) -> String {
    let parts = name.split('.');
    let parts = parts.map(|part| format!("`{}`", part.replace('`', "``")));
    parts.collect::<Vec<_>>().join(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_the_port() {
        for (url, expected) in [
            ("u:p@h/db", "u:p@h:3306/db"),
            ("u:p@h:1/db", "u:p@h:1/db"),
            ("u:p@h", "u:p@h:3306"),
            ("h?sslmode=disable", "h:3306?sslmode=disable"),
            ("u@[::1]/db", "u@[::1]:3306/db"),
            ("u@[::1]:1/db", "u@[::1]:1/db"),
            ("u:p@/db", "u:p@/db"),
        ] {
            assert_eq!(with_port(url), expected);
        }
    }

    #[test]
    fn quotes_names() {
        for (name, expected) in [
            ("users", "`users`"),
            ("shop.My Users", "`shop`.`My Users`"),
            ("a`b", "`a``b`"),
            ("x; DROP TABLE users", "`x; DROP TABLE users`"),
        ] {
            assert_eq!(quote(name), expected);
        }
    }
}
