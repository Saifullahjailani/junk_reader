//! Reads tables from a server, such as a database.

mod mysql;
mod postgres;
mod settings;
mod tls;

use std::path::PathBuf;

use crate::reader::ReadError;

/// Where a table is, and how to log in. This has no `Debug`, so the password
/// is never printed by accident.
#[derive(Default)]
pub struct RemoteSource {
    /// Like postgres://user:password@host:5432/database
    pub url: String,
    /// Can have a schema or database, like public.users
    pub table: String,
    /// These win over the ones in the URL.
    pub user: Option<String>,
    pub password: Option<String>,
    /// `None` uses what the URL says. Without that, SSL is on.
    pub ssl: Option<bool>,
    /// The certificates to trust, for a server that has its own.
    pub ssl_ca: Option<PathBuf>,
}

/// Some rows of a table. `None` is NULL in the database.
pub type Batch = Vec<Vec<Option<String>>>;

/// Every kind of server implements this. It reads one table, and never changes it.
pub trait RemoteTable: Send + Sync {
    fn columns(&self) -> &[String];

    /// Gives at most `size` rows. An empty batch means the end.
    fn next_batch(&mut self, size: usize) -> Result<Batch, ReadError>;
}

/// The start of the URL says which server it is.
pub fn open(source: &RemoteSource) -> Result<Box<dyn RemoteTable>, ReadError> {
    match source.url.split_once("://") {
        Some(("postgres" | "postgresql", _)) => {
            Ok(Box::new(postgres::PostgresReader::open(source)?))
        }
        Some(("mysql" | "mariadb", rest)) => Ok(Box::new(mysql::MysqlReader::open(source, rest)?)),
        _ => Err(ReadError::UnknownServer),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_never_show_the_password() {
        for scheme in ["postgres", "postgresql", "mysql", "mariadb"] {
            for (rest, is_connection) in [
                ("u:secret@127.0.0.1:1/db", true),
                ("u:secret@127.0.0.1:1/db?sslmode=disable", true),
                ("u:secret@h:port/db", false),
                ("u:x@h/db?secret=1", false),
                ("u:secret@h/db?sslmode=secret", false),
                ("u:secret@", false),
            ] {
                let source = RemoteSource {
                    url: format!("{scheme}://{rest}"),
                    table: "users".to_string(),
                    ..Default::default()
                };
                let error = open(&source).err().unwrap();
                assert_eq!(
                    matches!(error, ReadError::Connection(_)),
                    is_connection,
                    "{scheme} {rest} {error}"
                );
                assert!(!error.to_string().contains("secret"), "{error}");
            }
        }
    }
}
