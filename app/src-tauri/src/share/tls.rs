//! This device's key and self-signed certificate, and TLS which accepts only the certificate that was approved
//! (development/share.md). There is no certificate authority and no names: the certificate itself is compared.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, SignatureScheme};
use serde_json::{Map, Value};
use std::sync::Arc;

/// The name asked of the other side. Nothing is checked against it.
pub const NAME: &str = "pinohub";

#[derive(Clone)]
pub struct Identity {
    pub cert: Vec<u8>,
    key: Vec<u8>,
}

impl Identity {
    /// The one kept in `share`, or a new one which is put there (then: `true`).
    pub fn of(share: &mut Map<String, Value>) -> Result<(Identity, bool), String> {
        let read = |name: &str| BASE64.decode(share.get(name)?.as_str()?).ok();
        if let (Some(cert), Some(key)) = (read("cert"), read("key")) {
            return Ok((Identity { cert, key }, false));
        }
        let made = Identity::make()?;
        share.insert("cert".into(), BASE64.encode(&made.cert).into());
        share.insert("key".into(), BASE64.encode(&made.key).into());
        Ok((made, true))
    }

    fn make() -> Result<Identity, String> {
        let key = rcgen::KeyPair::generate().map_err(|e| e.to_string())?;
        let cert = rcgen::CertificateParams::new(vec![NAME.to_owned()])
            .and_then(|params| params.self_signed(&key))
            .map_err(|e| e.to_string())?;
        Ok(Identity {
            cert: cert.der().to_vec(),
            key: key.serialize_der(),
        })
    }
}

/// Accepts the one certificate. The handshake's signature is still checked: without that, anyone who has seen the
/// certificate could answer with it.
#[derive(Debug)]
struct Pinned {
    cert: Vec<u8>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if end_entity.as_ref() == self.cert.as_slice() {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// ring, as the rest of Pinohub: aws-lc-rs would need a C build of its own. rustls calls it deprecated because it
/// has no post-quantum key exchange; this connection runs inside the tailnet's WireGuard.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// For a connection to the device whose certificate is `theirs`, showing `me`'s.
pub fn client(me: &Identity, theirs: &[u8]) -> Result<ClientConfig, String> {
    let provider = provider();
    let pinned = Pinned {
        cert: theirs.to_vec(),
        provider: provider.clone(),
    };
    ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(pinned))
        .with_client_auth_cert(
            vec![CertificateDer::from(me.cert.clone())],
            PrivatePkcs8KeyDer::from(me.key.clone()).into(),
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::ServerConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::{TlsAcceptor, TlsConnector};

    async fn talk(server: &Identity, pinned: &[u8]) -> Result<String, String> {
        let config = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(server.cert.clone())],
                PrivatePkcs8KeyDer::from(server.key.clone()).into(),
            )
            .unwrap();
        let (near, far) = tokio::io::duplex(16 * 1024);
        let answering = tokio::spawn(async move {
            let mut stream = TlsAcceptor::from(Arc::new(config)).accept(far).await?;
            stream.write_all(b"hello").await?;
            stream.shutdown().await
        });
        let (me, _) = Identity::of(&mut Map::new()).unwrap();
        let connector = TlsConnector::from(Arc::new(client(&me, pinned)?));
        let name = ServerName::try_from(NAME).unwrap();
        let mut stream = connector
            .connect(name, near)
            .await
            .map_err(|e| e.to_string())?;
        let mut said = String::new();
        stream
            .read_to_string(&mut said)
            .await
            .map_err(|e| e.to_string())?;
        answering.await.unwrap().map_err(|e| e.to_string())?;
        Ok(said)
    }

    #[tokio::test]
    async fn only_the_approved_certificate_is_accepted() {
        let (server, made) = Identity::of(&mut Map::new()).unwrap();
        assert!(made);
        assert_eq!(talk(&server, &server.cert).await.unwrap(), "hello");
        let (other, _) = Identity::of(&mut Map::new()).unwrap();
        assert!(talk(&server, &other.cert).await.is_err());
    }

    #[test]
    fn the_identity_stays() {
        let mut share = Map::new();
        let (first, _) = Identity::of(&mut share).unwrap();
        let (again, made) = Identity::of(&mut share).unwrap();
        assert!(!made);
        assert_eq!(first.cert, again.cert);
        assert_eq!(first.key, again.key);
    }
}
