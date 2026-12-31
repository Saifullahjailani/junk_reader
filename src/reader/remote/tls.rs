use std::path::Path;
use std::sync::Arc;

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};

use crate::reader::ReadError;

/// Checks that the server is the right one. Without `ca`, it needs a certificate
/// that web browsers trust too.
pub fn client_config(ca: Option<&Path>) -> Result<ClientConfig, ReadError> {
    #[allow(deprecated)] // the other library needs cmake to build
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|error| ReadError::Connection(error.to_string()))?;

    let config = match ca {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|error| {
                std::io::Error::new(error.kind(), format!("{error}: {}", path.display()))
            })?;
            let verifier =
                Verifier::new(&bytes, provider).map_err(|error| ReadError::Certificate {
                    path: path.display().to_string(),
                    error,
                })?;
            config
                .dangerous() // only means that the check is our own
                .with_custom_certificate_verifier(Arc::new(verifier))
        }
        None => {
            let roots = webpki_roots::TLS_SERVER_ROOTS.iter().cloned();
            config.with_root_certificates(roots.collect::<RootCertStore>())
        }
    };
    Ok(config.with_no_client_auth())
}

/// Accepts a server that shows exactly one of the given certificates, or one
/// that is signed by them and has the right host name.
///
/// The normal check refuses most self-signed certificates, because they are made
/// for signing others. The exact one is safe: the server must also prove that it
/// has the private key, which `verify_tls12_signature` and `verify_tls13_signature` check.
#[derive(Debug)]
struct Verifier {
    given: Vec<CertificateDer<'static>>,
    normal: Arc<WebPkiServerVerifier>,
}

impl Verifier {
    fn new(pem: &[u8], provider: Arc<CryptoProvider>) -> Result<Self, String> {
        let given = CertificateDer::pem_slice_iter(pem).collect::<Result<Vec<_>, _>>();
        let given = given.map_err(|error| error.to_string())?;
        if given.is_empty() {
            return Err("no certificate found".to_string());
        }

        let mut roots = RootCertStore::empty();
        for certificate in &given {
            let added = roots.add(certificate.clone());
            added.map_err(|error| error.to_string())?;
        }
        let normal = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider);
        let normal = normal.build().map_err(|error| error.to_string())?;
        Ok(Self { given, normal })
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if self.given.iter().any(|given| given == end_entity) {
            return Ok(ServerCertVerified::assertion());
        }
        self.normal
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.normal.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.normal.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.normal.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Certificates without their private keys, valid for 100 years.
    const CA: &[u8] = include_bytes!("test_certs/ca.crt");
    const SIGNED: &[u8] = include_bytes!("test_certs/signed_by_ca.crt");
    const SELF_SIGNED: &[u8] = include_bytes!("test_certs/self_signed.crt");
    const OTHER: &[u8] = include_bytes!("test_certs/other_self_signed.crt");

    #[test]
    fn accepts_only_the_right_server() {
        for (given, shown, host, is_right) in [
            (SELF_SIGNED, SELF_SIGNED, "localhost", true),
            (SELF_SIGNED, SELF_SIGNED, "db.example.com", true), // the exact one
            (SELF_SIGNED, OTHER, "localhost", false),
            (SELF_SIGNED, SIGNED, "localhost", false),
            (&[SELF_SIGNED, OTHER].concat(), OTHER, "localhost", true),
            (CA, SIGNED, "localhost", true),
            (CA, SIGNED, "db.example.com", false),
            (CA, SELF_SIGNED, "localhost", false),
        ] {
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let verifier = Verifier::new(given, provider).unwrap();
            let shown = CertificateDer::from_pem_slice(shown).unwrap();
            let host = ServerName::try_from(host).unwrap();
            let result = verifier.verify_server_cert(&shown, &[], &host, &[], UnixTime::now());
            assert_eq!(result.is_ok(), is_right, "{host:?} {result:?}");
        }
    }
}
