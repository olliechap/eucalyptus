//! TLS for QUIC servers: the `quic` feature (TRAN-35; reviews/tran35-crate-ruling.md, C3).
//!
//! A QUIC stack takes a whole `rustls::ServerConfig` rather than a stream, so this feature hands
//! one out, built here as every other config is: ring passed explicitly, TLS 1.3 only (QUIC has
//! no other), the caller's ALPN, no client authentication and no 0-RTT. It is for the
//! WebTransport gateway and, later, `euc_transport_quic` (TRAN-05, which adds the client half);
//! no other crate may take a rustls config from here. It links no tokio.

use std::sync::Arc;

use crate::stream::{config_error, provider, KeyDer, TlsError};

/// How long a WebTransport development certificate is valid. Chrome accepts a certificate
/// pinned by `serverCertificateHashes` only if it is ECDSA P-256 and valid for at most 14 days,
/// counted from notBefore; with the few minutes of backdating this stays under.
pub const DEV_CERT_VALIDITY: std::time::Duration = std::time::Duration::from_secs(13 * 86_400);

/// A QUIC server's TLS: a certificate chain and key, for one set of ALPN protocols.
#[derive(Clone)]
pub struct QuicServerTls {
    config: Arc<rustls::ServerConfig>,
}

impl std::fmt::Debug for QuicServerTls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuicServerTls").finish_non_exhaustive()
    }
}

fn alpn_list(alpn: &[&[u8]]) -> Result<Vec<Vec<u8>>, TlsError> {
    if alpn.is_empty() || alpn.iter().any(|p| p.is_empty() || p.len() > 255) {
        return Err(TlsError::Config(
            "QUIC needs at least one ALPN protocol of 1 to 255 bytes".into(),
        ));
    }
    Ok(alpn.iter().map(|p| p.to_vec()).collect())
}

impl QuicServerTls {
    /// A server presenting the PEM chain `cert_pem` (leaf first) with the PEM key `key_pem`,
    /// offering `alpn` (`b"h3"` for WebTransport).
    pub fn from_pem(cert_pem: &[u8], key_pem: &[u8], alpn: &[&[u8]]) -> Result<Self, TlsError> {
        use rustls::pki_types::pem::PemObject;
        let chain = rustls::pki_types::CertificateDer::pem_slice_iter(cert_pem)
            .collect::<Result<Vec<_>, _>>()
            .map_err(config_error)?;
        if chain.is_empty() {
            return Err(TlsError::Config(
                "the PEM chain holds no certificate".into(),
            ));
        }
        // As `TlsServer::from_pem` (ONLN-27): ring's signer is built from a borrow of a DER
        // buffer this crate owns, wiped when it drops at the end of this statement, so the wipe
        // is ours and tested rather than a rustls internal (TRAN-44). The caller wipes the PEM.
        let signing = rustls::crypto::ring::sign::any_supported_type(
            &KeyDer::from_pem_slice(key_pem)
                .map_err(config_error)?
                .borrow(),
        )
        .map_err(config_error)?;
        // What `with_single_cert` checks: a key that does not match the leaf is refused, an
        // unknown consistency is not.
        let certified = rustls::sign::CertifiedKey::new(chain, signing);
        match certified.keys_match() {
            Ok(()) | Err(rustls::Error::InconsistentKeys(rustls::InconsistentKeys::Unknown)) => {}
            Err(err) => return Err(config_error(err)),
        }
        let mut config = rustls::ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(config_error)?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(certified)));
        config.alpn_protocols = alpn_list(alpn)?;
        // No 0-RTT: replayable early data has no place in front of a game server.
        config.max_early_data_size = 0;
        Ok(Self {
            config: Arc::new(config),
        })
    }

    /// The rustls config, for the QUIC stack's own builder. Only the WebTransport gateway and
    /// `euc_transport_quic` call it; everything else uses this crate's own types.
    #[doc(hidden)]
    pub fn rustls_server_config(&self) -> rustls::ServerConfig {
        (*self.config).clone()
    }
}

/// A QUIC client's TLS that trusts PEM roots only: for tests of a QUIC server until TRAN-05
/// adds the client half with the OS store and pinning.
#[derive(Clone)]
pub struct QuicClientTls {
    config: Arc<rustls::ClientConfig>,
}

impl std::fmt::Debug for QuicClientTls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuicClientTls").finish_non_exhaustive()
    }
}

impl QuicClientTls {
    /// A client that trusts only the PEM certificates `roots_pem`, offering `alpn`.
    pub fn from_pem_roots(roots_pem: &[u8], alpn: &[&[u8]]) -> Result<Self, TlsError> {
        use rustls::pki_types::pem::PemObject;
        let mut store = rustls::RootCertStore::empty();
        for cert in rustls::pki_types::CertificateDer::pem_slice_iter(roots_pem) {
            store
                .add(cert.map_err(config_error)?)
                .map_err(config_error)?;
        }
        if store.is_empty() {
            return Err(TlsError::Config("the PEM roots hold no certificate".into()));
        }
        let mut config = rustls::ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(config_error)?
            .with_root_certificates(store)
            .with_no_client_auth();
        config.alpn_protocols = alpn_list(alpn)?;
        config.enable_early_data = false;
        Ok(Self {
            config: Arc::new(config),
        })
    }

    /// The rustls config, for a QUIC stack's client builder in tests.
    #[doc(hidden)]
    pub fn rustls_client_config(&self) -> rustls::ClientConfig {
        (*self.config).clone()
    }
}

/// A development certificate for a WebTransport gateway, and the SHA-256 of its DER that a
/// browser pins in `serverCertificateHashes`.
pub struct DevCertificate {
    pub cert_pem: String,
    pub key_pem: String,
    pub sha256: [u8; 32],
}

impl std::fmt::Debug for DevCertificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key is never printed.
        f.debug_struct("DevCertificate")
            .field("sha256", &self.sha256)
            .finish_non_exhaustive()
    }
}

/// A fresh self-signed ECDSA P-256 certificate for `names` (DNS names or IP addresses), valid
/// for [`DEV_CERT_VALIDITY`], as Chrome requires of a pinned certificate. For development
/// gateways only: a deployment brings its own certificate through [`QuicServerTls::from_pem`].
/// Nothing is written to disk.
pub fn webtransport_dev_certificate(names: &[&str]) -> Result<DevCertificate, TlsError> {
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let mut params = rcgen::CertificateParams::new(names).map_err(config_error)?;
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    crate::stream::bound_validity(&mut params, DEV_CERT_VALIDITY);
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(config_error)?;
    let cert = params.self_signed(&key).map_err(config_error)?;
    let digest = ring::digest::digest(&ring::digest::SHA256, cert.der());
    let mut sha256 = [0u8; 32];
    sha256.copy_from_slice(digest.as_ref());
    Ok(DevCertificate {
        cert_pem: cert.pem(),
        key_pem: key.serialize_pem(),
        sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::key_wipe_hook;

    #[test]
    fn the_quic_server_wipes_the_key_buffer_it_parsed() {
        // A fresh development key; nothing is read from or written to disk (TRAN-44).
        let dev = webtransport_dev_certificate(&["localhost"]).unwrap();
        key_wipe_hook::take();
        let server =
            QuicServerTls::from_pem(dev.cert_pem.as_bytes(), dev.key_pem.as_bytes(), &[b"h3"]);
        assert!(server.is_ok(), "the server builds from the pair");
        let (parsed, wiped) = key_wipe_hook::take();
        assert_eq!(parsed.len(), 1, "one key section parsed");
        let (addr, len, zero) = parsed[0];
        assert!(len > 0 && !zero, "the parsed key held its bytes");
        assert_eq!(wiped, [(addr, len, true)], "the same buffer, wiped in full");
        let config = server.unwrap().rustls_server_config();
        assert_eq!(config.alpn_protocols, [b"h3".to_vec()]);
        assert_eq!(config.max_early_data_size, 0);
    }

    #[test]
    fn a_quic_key_for_another_certificate_is_refused_and_wiped() {
        let dev = webtransport_dev_certificate(&["localhost"]).unwrap();
        let other = webtransport_dev_certificate(&["localhost"]).unwrap();
        key_wipe_hook::take();
        let err =
            QuicServerTls::from_pem(dev.cert_pem.as_bytes(), other.key_pem.as_bytes(), &[b"h3"]);
        let mismatch = config_error(rustls::Error::InconsistentKeys(
            rustls::InconsistentKeys::KeyMismatch,
        ))
        .to_string();
        assert!(
            matches!(&err, Err(e) if e.to_string() == mismatch),
            "{err:?}"
        );
        let (parsed, wiped) = key_wipe_hook::take();
        assert_eq!(parsed.len(), 1);
        assert_eq!(wiped, [(parsed[0].0, parsed[0].1, true)]);
    }

    #[test]
    fn a_dev_certificate_is_p256_short_lived_and_hashed() {
        use rustls::pki_types::pem::PemObject;
        let dev = webtransport_dev_certificate(&["localhost", "127.0.0.1"]).unwrap();
        let der =
            rustls::pki_types::CertificateDer::from_pem_slice(dev.cert_pem.as_bytes()).unwrap();
        let digest = ring::digest::digest(&ring::digest::SHA256, &der);
        assert_eq!(digest.as_ref(), &dev.sha256);
        // ecdsa-with-SHA256 (1.2.840.10045.4.3.2) and the P-256 curve (1.2.840.10045.3.1.7).
        let has = |oid: &[u8]| der.windows(oid.len()).any(|w| w == oid);
        assert!(has(&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02]));
        assert!(has(&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07]));
        assert!(
            DEV_CERT_VALIDITY + std::time::Duration::from_secs(5 * 60)
                < std::time::Duration::from_secs(14 * 86_400)
        );
        assert!(!format!("{dev:?}").contains("PRIVATE"));
        QuicServerTls::from_pem(dev.cert_pem.as_bytes(), dev.key_pem.as_bytes(), &[b"h3"]).unwrap();
    }

    #[test]
    fn the_server_config_is_tls13_only_with_alpn_and_no_early_data() {
        let dev = webtransport_dev_certificate(&["localhost"]).unwrap();
        let tls =
            QuicServerTls::from_pem(dev.cert_pem.as_bytes(), dev.key_pem.as_bytes(), &[b"h3"])
                .unwrap();
        let config = tls.rustls_server_config();
        assert_eq!(config.alpn_protocols, vec![b"h3".to_vec()]);
        assert_eq!(config.max_early_data_size, 0);
        assert!(config
            .crypto_provider()
            .cipher_suites
            .iter()
            .any(|s| s.tls13().is_some()));
        // Only TLS 1.3 is offered: a TLS 1.2-only client finds no common version.
        let client = rustls::ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS12])
            .unwrap()
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth();
        let mut c = rustls::ClientConnection::new(
            Arc::new(client),
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
        )
        .unwrap();
        let mut s = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut hello = Vec::new();
        c.write_tls(&mut hello).unwrap();
        let mut rd = &hello[..];
        s.read_tls(&mut rd).unwrap();
        assert!(s.process_new_packets().is_err());
    }

    #[test]
    fn empty_alpn_and_empty_pem_are_config_errors() {
        let dev = webtransport_dev_certificate(&["localhost"]).unwrap();
        assert!(
            QuicServerTls::from_pem(dev.cert_pem.as_bytes(), dev.key_pem.as_bytes(), &[]).is_err()
        );
        assert!(QuicServerTls::from_pem(b"", dev.key_pem.as_bytes(), &[b"h3"]).is_err());
        assert!(QuicClientTls::from_pem_roots(b"", &[b"h3"]).is_err());
        assert!(QuicClientTls::from_pem_roots(dev.cert_pem.as_bytes(), &[b""]).is_err());
        let client = QuicClientTls::from_pem_roots(dev.cert_pem.as_bytes(), &[b"h3"]).unwrap();
        assert!(!client.rustls_client_config().enable_early_data);
    }
}
