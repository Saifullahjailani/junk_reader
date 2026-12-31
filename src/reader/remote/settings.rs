use std::time::Duration;

use ::postgres::Config;
use ::postgres::config::SslMode;

use super::RemoteSource;
use crate::reader::ReadError;

/// How long to wait for the server, when the URL does not say it.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Reads the URL, and adds the settings that were given separately. All servers
/// use this, so the URLs work the same. `url` must start with postgres://
pub fn settings(source: &RemoteSource, url: &str) -> Result<Config, ReadError> {
    // The library does not know these names, but `tls` always checks all of it.
    let url = url.replace("sslmode=verify-full", "sslmode=require");
    let url = url.replace("sslmode=verify-ca", "sslmode=require");
    // The cause of the error can hold a part of the URL, so leave it out.
    let mut config: Config = url
        .parse()
        .map_err(|error: ::postgres::Error| ReadError::Remote(error.to_string()))?;

    if let Some(user) = &source.user {
        config.user(user);
    }
    if let Some(password) = &source.password {
        config.password(password);
    }
    if config.get_connect_timeout().is_none() {
        config.connect_timeout(CONNECT_TIMEOUT);
    }

    // The library would go on without SSL when the server has none. That must be
    // written in the URL, because the password and the rows can be read then.
    match source.ssl {
        Some(true) => config.ssl_mode(SslMode::Require),
        Some(false) => config.ssl_mode(SslMode::Disable),
        None if url.contains("sslmode=prefer") => &mut config,
        None if config.get_ssl_mode() == SslMode::Prefer => config.ssl_mode(SslMode::Require),
        None => &mut config,
    };
    if config.get_ssl_mode() == SslMode::Disable && source.ssl_ca.is_some() {
        let error = "ssl_ca was given, but SSL is turned off";
        return Err(ReadError::Remote(error.to_string()));
    }
    Ok(config)
}
