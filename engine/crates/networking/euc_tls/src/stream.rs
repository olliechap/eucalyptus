//! TLS streams: the `client` and `server` features.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use rustls::crypto::CryptoProvider;

/// Why a TLS step failed.
#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    /// A certificate, key or name could not be read.
    #[error("tls config: {0}")]
    Config(String),
    /// The handshake failed: the peer's certificate was refused, or the protocol broke.
    #[error("tls handshake: {0}")]
    Handshake(String),
    /// The socket failed.
    #[error("tls io: {0}")]
    Io(#[from] std::io::Error),
}

/// The provider every config uses: ring, never aws-lc-rs, with the hybrid post-quantum
/// X25519MLKEM768 first (TRAN-48; reviews/tran48-ruling.md).
///
/// rustls 0.23.48 deprecates ring's provider because ring has no post-quantum key exchange; that
/// now comes from `kx.rs`, on top of ring's X25519. This is the only place the provider is built,
/// so the allowance is held to this call, and it ends with rustls 0.24's `rustls-ring` (TRAN-49).
///
/// The groups are X25519MLKEM768, X25519, P-384, P-256. The hybrid goes first so rustls's
/// default key-share selector sends the hybrid share and an X25519 share taken from it (one
/// X25519 key, no extra round trip to an X25519-only server); X25519 moves ahead of P-384 for
/// that. A server picks by its own rank, which puts the hybrid first. Every config, client and
/// server, TLS over TCP, tokio and QUIC, is built from this, so none can opt out.
pub(crate) fn provider() -> Arc<CryptoProvider> {
    #[allow(deprecated)]
    let mut ring = rustls::crypto::ring::default_provider();
    ring.kx_groups = vec![
        crate::kx::X25519MLKEM768,
        rustls::crypto::ring::kx_group::X25519,
        rustls::crypto::ring::kx_group::SECP384R1,
        rustls::crypto::ring::kx_group::SECP256R1,
    ];
    Arc::new(ring)
}

pub(crate) fn config_error(err: impl std::fmt::Display) -> TlsError {
    TlsError::Config(err.to_string())
}

/// Which certificates a client trusts.
#[derive(Clone, PartialEq, Eq)]
pub enum TlsRoots {
    /// The operating system's trust store, so players behind enterprise or antivirus roots can
    /// still connect and OS updates keep the roots current.
    Platform,
    /// These PEM certificates only: a studio's private CA, or a test's certificate.
    Pem(Vec<u8>),
}

impl std::fmt::Debug for TlsRoots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TlsRoots::Platform => f.write_str("Platform"),
            TlsRoots::Pem(pem) => write!(f, "Pem({} bytes)", pem.len()),
        }
    }
}

/// A client config: reused for every connection.
#[cfg(feature = "client")]
#[derive(Clone)]
pub struct TlsClient {
    config: Arc<rustls::ClientConfig>,
}

#[cfg(feature = "client")]
impl std::fmt::Debug for TlsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsClient").finish_non_exhaustive()
    }
}

#[cfg(feature = "client")]
impl TlsClient {
    /// A client that trusts `roots`. PEM roots must hold at least one certificate.
    pub fn new(roots: &TlsRoots) -> Result<Self, TlsError> {
        let builder = rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(config_error)?;
        let config = match roots {
            TlsRoots::Platform => {
                use rustls_platform_verifier::BuilderVerifierExt;
                builder
                    .with_platform_verifier()
                    .map_err(config_error)?
                    .with_no_client_auth()
            }
            TlsRoots::Pem(pem) => {
                use rustls::pki_types::pem::PemObject;
                let mut store = rustls::RootCertStore::empty();
                for cert in rustls::pki_types::CertificateDer::pem_slice_iter(pem) {
                    store
                        .add(cert.map_err(config_error)?)
                        .map_err(config_error)?;
                }
                if store.is_empty() {
                    return Err(TlsError::Config("the PEM roots hold no certificate".into()));
                }
                builder.with_root_certificates(store).with_no_client_auth()
            }
        };
        Ok(Self {
            config: Arc::new(config),
        })
    }

    /// Opens TLS over `tcp` to the server named `server_name` (a DNS name or an IP address, as
    /// its certificate names it) and finishes the handshake. Blocks; set the stream's timeouts
    /// first.
    pub fn connect(&self, server_name: &str, tcp: TcpStream) -> Result<TlsStream, TlsError> {
        let name = rustls::pki_types::ServerName::try_from(server_name.to_string())
            .map_err(config_error)?;
        let conn =
            rustls::ClientConnection::new(Arc::clone(&self.config), name).map_err(config_error)?;
        let mut stream = rustls::StreamOwned::new(conn, tcp);
        finish_handshake(&mut stream.conn, &mut stream.sock)?;
        Ok(TlsStream(Inner::Client(Box::new(stream))))
    }
}

/// A server config: a certificate chain and its key.
#[cfg(feature = "server")]
#[derive(Clone)]
pub struct TlsServer {
    config: Arc<rustls::ServerConfig>,
}

#[cfg(feature = "server")]
impl std::fmt::Debug for TlsServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsServer").finish_non_exhaustive()
    }
}

#[cfg(feature = "server")]
impl TlsServer {
    /// A server presenting the PEM certificate chain `cert_pem` (leaf first) with the PEM
    /// private key `key_pem`.
    pub fn from_pem(cert_pem: &[u8], key_pem: &[u8]) -> Result<Self, TlsError> {
        use rustls::pki_types::pem::PemObject;
        let chain = rustls::pki_types::CertificateDer::pem_slice_iter(cert_pem)
            .collect::<Result<Vec<_>, _>>()
            .map_err(config_error)?;
        if chain.is_empty() {
            return Err(TlsError::Config(
                "the PEM chain holds no certificate".into(),
            ));
        }
        // ring's signer is built from a borrow of a DER buffer this crate owns, and the buffer
        // is wiped when it drops at the end of this statement (ONLN-27). rustls's
        // `with_single_cert` wiped its own parsed DER too; this makes the wipe ours, and tested,
        // rather than a rustls internal. Still unwiped: ring's parsed key, held for the config's
        // life; the PEM reader's base64 scratch; rustls's SEC1-to-PKCS#8 wrap for an
        // `EC PRIVATE KEY`; and the caller's PEM.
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
        let config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(config_error)?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(certified)));
        Ok(Self {
            config: Arc::new(config),
        })
    }

    /// Serves TLS over an accepted `tcp` connection and finishes the handshake. Blocks.
    pub fn accept(&self, tcp: TcpStream) -> Result<TlsStream, TlsError> {
        let conn = rustls::ServerConnection::new(Arc::clone(&self.config)).map_err(config_error)?;
        let mut stream = rustls::StreamOwned::new(conn, tcp);
        finish_handshake(&mut stream.conn, &mut stream.sock)?;
        Ok(TlsStream(Inner::Server(Box::new(stream))))
    }
}

/// A private key's DER as parsed from PEM (PKCS#1, SEC1 or PKCS#8, the first such section, as
/// `PrivateKeyDer::from_pem_slice` reads it), in a buffer this crate owns so it can wipe it
/// (ONLN-27). Wiped on drop, through `zeroize`, so the write is not optimised away.
#[cfg(feature = "server")]
pub(crate) struct KeyDer {
    kind: rustls::pki_types::pem::SectionKind,
    der: Vec<u8>,
}

#[cfg(feature = "server")]
impl rustls::pki_types::pem::PemObject for KeyDer {
    fn from_pem(kind: rustls::pki_types::pem::SectionKind, der: Vec<u8>) -> Option<Self> {
        use rustls::pki_types::pem::SectionKind;
        match kind {
            SectionKind::RsaPrivateKey | SectionKind::EcPrivateKey | SectionKind::PrivateKey => {
                #[cfg(test)]
                key_wipe_hook::parsed(&der);
                Some(Self { kind, der })
            }
            _ => None,
        }
    }
}

#[cfg(feature = "server")]
impl KeyDer {
    /// The key, borrowed for ring to build its signer from.
    pub(crate) fn borrow(&self) -> rustls::pki_types::PrivateKeyDer<'_> {
        use rustls::pki_types::pem::SectionKind;
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs1KeyDer, PrivateSec1KeyDer};
        let der = self.der.as_slice();
        match self.kind {
            SectionKind::RsaPrivateKey => PrivateKeyDer::Pkcs1(PrivatePkcs1KeyDer::from(der)),
            SectionKind::EcPrivateKey => PrivateKeyDer::Sec1(PrivateSec1KeyDer::from(der)),
            _ => PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(der)),
        }
    }
}

#[cfg(feature = "server")]
impl Drop for KeyDer {
    fn drop(&mut self) {
        // In place first, so the test hook sees the same buffer, at its full length, wiped.
        zeroize::Zeroize::zeroize(self.der.as_mut_slice());
        #[cfg(test)]
        key_wipe_hook::wiped(&self.der);
        zeroize::Zeroize::zeroize(&mut self.der);
    }
}

/// The test-only hook (ONLN-27): the address and bytes of each key buffer on this thread, when
/// parsed and when wiped, so a test can check the buffer wiped is the buffer parsed.
#[cfg(all(test, feature = "server"))]
pub(crate) mod key_wipe_hook {
    use std::cell::RefCell;

    /// (address, length, every byte zero)
    pub(crate) type Seen = (usize, usize, bool);

    thread_local! {
        static PARSED: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
        static WIPED: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
    }

    fn seen(bytes: &[u8]) -> Seen {
        (
            bytes.as_ptr() as usize,
            bytes.len(),
            bytes.iter().all(|b| *b == 0),
        )
    }

    pub(super) fn parsed(bytes: &[u8]) {
        PARSED.with(|p| p.borrow_mut().push(seen(bytes)));
    }

    pub(super) fn wiped(bytes: &[u8]) {
        WIPED.with(|w| w.borrow_mut().push(seen(bytes)));
    }

    /// What was parsed and what was wiped since the last call.
    pub(crate) fn take() -> (Vec<Seen>, Vec<Seen>) {
        (
            PARSED.with(|p| std::mem::take(&mut *p.borrow_mut())),
            WIPED.with(|w| std::mem::take(&mut *w.borrow_mut())),
        )
    }
}

/// A self-signed certificate and its key, both PEM.
#[cfg(feature = "server")]
pub struct SelfSigned {
    pub cert_pem: String,
    pub key_pem: String,
}

#[cfg(feature = "server")]
impl std::fmt::Debug for SelfSigned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key is never printed.
        f.debug_struct("SelfSigned").finish_non_exhaustive()
    }
}

/// A fresh self-signed certificate for `names` (DNS names or IP addresses) with a new P-256
/// key, for a dedicated server's ephemeral identity or a test. Nothing is written to disk.
#[cfg(feature = "server")]
pub fn self_signed(names: &[&str]) -> Result<SelfSigned, TlsError> {
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let certified = rcgen::generate_simple_self_signed(names).map_err(config_error)?;
    Ok(SelfSigned {
        cert_pem: certified.cert.pem(),
        key_pem: certified.signing_key.serialize_pem(),
    })
}

/// A local certificate authority for a test or a local cluster (ONLN-18, C16): its own
/// certificate and key, both PEM, from which server certificates are issued. Its subject is
/// the common name it was made with, which [`LocalCa::from_pem`] needs again to issue more.
/// Never a production CA: a studio's deployment brings its own certificates.
#[cfg(feature = "server")]
pub struct LocalCa {
    pub cert_pem: String,
    pub key_pem: String,
    common_name: String,
}

#[cfg(feature = "server")]
impl std::fmt::Debug for LocalCa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key is never printed.
        f.debug_struct("LocalCa")
            .field("common_name", &self.common_name)
            .finish_non_exhaustive()
    }
}

/// How long a [`LocalCa`] is valid: about 90 days (#439 review F4).
#[cfg(feature = "server")]
pub const LOCAL_CA_VALIDITY: std::time::Duration = std::time::Duration::from_secs(90 * 86_400);
/// How long a certificate [`LocalCa::issue`] makes is valid: about 30 days.
#[cfg(feature = "server")]
pub const LOCAL_LEAF_VALIDITY: std::time::Duration = std::time::Duration::from_secs(30 * 86_400);
/// How far back a local certificate's notBefore is set, for clocks a little behind.
#[cfg(feature = "server")]
const LOCAL_BACKDATE: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Sets `params`' validity from a few minutes ago to `valid` from now. Minting reads the wall
/// clock, as any certificate issuer does; nothing else in this crate does.
#[cfg(feature = "server")]
pub(crate) fn bound_validity(params: &mut rcgen::CertificateParams, valid: std::time::Duration) {
    #[allow(clippy::disallowed_methods)]
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let epoch = rcgen::date_time_ymd(1970, 1, 1);
    params.not_before = epoch + now.saturating_sub(LOCAL_BACKDATE);
    params.not_after = epoch + now + valid;
}

#[cfg(feature = "server")]
fn ca_params(common_name: &str) -> Result<rcgen::CertificateParams, TlsError> {
    if common_name.is_empty()
        || !common_name
            .bytes()
            .all(|b| b.is_ascii_graphic() || b == b' ')
    {
        return Err(TlsError::Config(
            "a CA's common name is printable ASCII".into(),
        ));
    }
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).map_err(config_error)?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, common_name);
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Constrained(0));
    params.key_usages = vec![
        rcgen::KeyUsagePurpose::KeyCertSign,
        rcgen::KeyUsagePurpose::CrlSign,
    ];
    Ok(params)
}

#[cfg(feature = "server")]
impl LocalCa {
    /// A new CA named `common_name`, with a new P-256 key, valid for [`LOCAL_CA_VALIDITY`]. It
    /// may issue server certificates only (path length 0).
    pub fn new(common_name: &str) -> Result<Self, TlsError> {
        let mut params = ca_params(common_name)?;
        bound_validity(&mut params, LOCAL_CA_VALIDITY);
        let key = rcgen::KeyPair::generate().map_err(config_error)?;
        let cert = params.self_signed(&key).map_err(config_error)?;
        Ok(Self {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
            common_name: common_name.into(),
        })
    }

    /// The CA made earlier as `common_name`, from its PEM files, to issue more certificates.
    /// A key that is not the certificate's, or another name, is refused here rather than
    /// issuing certificates no client would trust.
    pub fn from_pem(common_name: &str, cert_pem: &str, key_pem: &str) -> Result<Self, TlsError> {
        let ca = Self {
            cert_pem: cert_pem.into(),
            key_pem: key_pem.into(),
            common_name: common_name.into(),
        };
        // Issue a throwaway leaf and check it against the CA's own certificate.
        use rustls::client::danger::ServerCertVerifier;
        use rustls::pki_types::pem::PemObject;
        let probe = ca.issue(&["ca-check.invalid"])?;
        let mut roots = rustls::RootCertStore::empty();
        for der in rustls::pki_types::CertificateDer::pem_slice_iter(cert_pem.as_bytes()) {
            let der = der.map_err(|_| TlsError::Config("the CA's PEM does not parse".into()))?;
            roots
                .add(der)
                .map_err(|_| TlsError::Config("the CA's certificate is not usable".into()))?;
        }
        let leaf = rustls::pki_types::CertificateDer::from_pem_slice(probe.cert_pem.as_bytes())
            .map_err(|_| TlsError::Config("the issued certificate does not parse".into()))?;
        let verifier =
            rustls::client::WebPkiServerVerifier::builder_with_provider(roots.into(), provider())
                .build()
                .map_err(config_error)?;
        let name =
            rustls::pki_types::ServerName::try_from("ca-check.invalid").map_err(config_error)?;
        verifier
            .verify_server_cert(&leaf, &[], &name, &[], rustls::pki_types::UnixTime::now())
            .map_err(|_| {
                TlsError::Config("the CA's key or name does not match its certificate".into())
            })?;
        Ok(ca)
    }

    /// A server certificate for `names` (DNS names or IP addresses), with a new P-256 key,
    /// signed by this CA, valid for [`LOCAL_LEAF_VALIDITY`]. Nothing is written to disk.
    pub fn issue(&self, names: &[&str]) -> Result<SelfSigned, TlsError> {
        let ca_key = rcgen::KeyPair::from_pem(&self.key_pem)
            .map_err(|_| TlsError::Config("the CA's key PEM does not parse".into()))?;
        let issuer = rcgen::Issuer::new(ca_params(&self.common_name)?, ca_key);
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        let mut params = rcgen::CertificateParams::new(names).map_err(config_error)?;
        params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;
        bound_validity(&mut params, LOCAL_LEAF_VALIDITY);
        let key = rcgen::KeyPair::generate().map_err(config_error)?;
        let cert = params.signed_by(&key, &issuer).map_err(config_error)?;
        Ok(SelfSigned {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
        })
    }
}

fn finish_handshake<C, D>(conn: &mut C, sock: &mut TcpStream) -> Result<(), TlsError>
where
    C: std::ops::DerefMut<Target = rustls::ConnectionCommon<D>>,
{
    while conn.is_handshaking() {
        conn.complete_io(sock).map_err(|err| {
            if err.kind() == std::io::ErrorKind::InvalidData {
                TlsError::Handshake(err.to_string())
            } else {
                TlsError::Io(err)
            }
        })?;
    }
    // Send what the handshake left queued (the client's Finished, a server's tickets).
    while conn.wants_write() {
        conn.write_tls(sock)?;
    }
    Ok(())
}

enum Inner {
    #[cfg(feature = "client")]
    Client(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
    #[cfg(feature = "server")]
    Server(Box<rustls::StreamOwned<rustls::ServerConnection, TcpStream>>),
}

/// An open TLS stream, client or server side. `Read` and `Write` block as the `TcpStream` does.
pub struct TlsStream(Inner);

impl std::fmt::Debug for TlsStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsStream").finish_non_exhaustive()
    }
}

impl TlsStream {
    /// The TCP stream underneath, for timeouts and addresses.
    pub fn tcp(&self) -> &TcpStream {
        match &self.0 {
            #[cfg(feature = "client")]
            Inner::Client(s) => &s.sock,
            #[cfg(feature = "server")]
            Inner::Server(s) => &s.sock,
        }
    }

    /// Sends TLS close_notify, so the peer reads a clean end of stream.
    pub fn close(&mut self) -> Result<(), TlsError> {
        match &mut self.0 {
            #[cfg(feature = "client")]
            Inner::Client(s) => {
                s.conn.send_close_notify();
                s.flush()?;
            }
            #[cfg(feature = "server")]
            Inner::Server(s) => {
                s.conn.send_close_notify();
                s.flush()?;
            }
        }
        Ok(())
    }
}

impl Read for TlsStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match &mut self.0 {
            #[cfg(feature = "client")]
            Inner::Client(s) => s.read(buf),
            #[cfg(feature = "server")]
            Inner::Server(s) => s.read(buf),
        }
    }
}

impl Write for TlsStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match &mut self.0 {
            #[cfg(feature = "client")]
            Inner::Client(s) => s.write(buf),
            #[cfg(feature = "server")]
            Inner::Server(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match &mut self.0 {
            #[cfg(feature = "client")]
            Inner::Client(s) => s.flush(),
            #[cfg(feature = "server")]
            Inner::Server(s) => s.flush(),
        }
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn the_blocking_server_wipes_the_key_buffer_it_parsed() {
        // A fresh test-only key from rcgen; nothing is read from or written to disk.
        let cert = self_signed(&["localhost"]).unwrap();
        key_wipe_hook::take();
        let server = TlsServer::from_pem(cert.cert_pem.as_bytes(), cert.key_pem.as_bytes());
        assert!(server.is_ok(), "the server builds from the pair");
        let (parsed, wiped) = key_wipe_hook::take();
        assert_eq!(parsed.len(), 1, "one key section parsed");
        let (addr, len, zero) = parsed[0];
        assert!(len > 0 && !zero, "the parsed key held its bytes");
        assert_eq!(wiped, [(addr, len, true)], "the same buffer, wiped in full");
    }

    #[test]
    fn a_key_ring_refuses_is_wiped_too() {
        // PKCS#8 framing around non-zero bytes that are not a key (the ASCII text
        // "fake-key-not-a-key"): parsed, refused by ring, still wiped.
        let cert = self_signed(&["localhost"]).unwrap();
        let not_a_key =
            b"-----BEGIN PRIVATE KEY-----\nZmFrZS1rZXktbm90LWEta2V5\n-----END PRIVATE KEY-----\n";
        key_wipe_hook::take();
        assert!(TlsServer::from_pem(cert.cert_pem.as_bytes(), not_a_key).is_err());
        let (parsed, wiped) = key_wipe_hook::take();
        assert_eq!(parsed.len(), 1, "one key section parsed");
        let (addr, len, zero) = parsed[0];
        assert!(len > 0 && !zero, "the parsed bytes were not zero");
        assert_eq!(wiped, [(addr, len, true)], "the same buffer, wiped in full");
    }

    #[test]
    fn a_key_for_another_certificate_is_refused() {
        let cert = self_signed(&["localhost"]).unwrap();
        let other = self_signed(&["localhost"]).unwrap();
        let err = TlsServer::from_pem(cert.cert_pem.as_bytes(), other.key_pem.as_bytes());
        // The mismatch itself, not a parse failure, as with_single_cert refused it.
        let mismatch = config_error(rustls::Error::InconsistentKeys(
            rustls::InconsistentKeys::KeyMismatch,
        ))
        .to_string();
        assert!(
            matches!(&err, Err(e) if e.to_string() == mismatch),
            "{err:?}"
        );
        let (_, wiped) = key_wipe_hook::take();
        assert!(!wiped.is_empty() && wiped.iter().all(|(_, _, zero)| *zero));
    }
}

/// TRAN-48: handshakes with the hybrid X25519MLKEM768 against peers offering other groups and
/// versions, in memory (no sockets), as `quic.rs`'s tests drive rustls.
#[cfg(all(test, feature = "client", feature = "server"))]
mod kx_handshakes {
    use super::*;
    use rustls::crypto::SupportedKxGroup;
    use rustls::pki_types::pem::PemObject;
    use rustls::{HandshakeKind, NamedGroup, SupportedProtocolVersion};

    use crate::kx::X25519MLKEM768;
    use rustls::crypto::ring::kx_group::{SECP256R1, SECP384R1, X25519};

    const TLS13: &[&SupportedProtocolVersion] = &[&rustls::version::TLS13];
    const TLS12: &[&SupportedProtocolVersion] = &[&rustls::version::TLS12];
    const BOTH: &[&SupportedProtocolVersion] = &[&rustls::version::TLS13, &rustls::version::TLS12];

    /// Our provider with other groups: the peer a test needs.
    fn with_groups(groups: &[&'static dyn SupportedKxGroup]) -> Arc<CryptoProvider> {
        let mut peer = (*provider()).clone();
        peer.kx_groups = groups.to_vec();
        Arc::new(peer)
    }

    struct Pki {
        cert: SelfSigned,
    }

    impl Pki {
        fn new() -> Self {
            Self {
                cert: self_signed(&["localhost"]).unwrap(),
            }
        }

        fn our_client(&self) -> Arc<rustls::ClientConfig> {
            TlsClient::new(&TlsRoots::Pem(self.cert.cert_pem.clone().into_bytes()))
                .unwrap()
                .config
        }

        fn our_server(&self) -> Arc<rustls::ServerConfig> {
            TlsServer::from_pem(self.cert.cert_pem.as_bytes(), self.cert.key_pem.as_bytes())
                .unwrap()
                .config
        }

        fn chain(&self) -> Vec<rustls::pki_types::CertificateDer<'static>> {
            rustls::pki_types::CertificateDer::pem_slice_iter(self.cert.cert_pem.as_bytes())
                .collect::<Result<_, _>>()
                .unwrap()
        }

        fn peer_client_config(
            &self,
            groups: &[&'static dyn SupportedKxGroup],
            versions: &[&'static SupportedProtocolVersion],
        ) -> rustls::ClientConfig {
            let mut roots = rustls::RootCertStore::empty();
            for cert in self.chain() {
                roots.add(cert).unwrap();
            }
            rustls::ClientConfig::builder_with_provider(with_groups(groups))
                .with_protocol_versions(versions)
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth()
        }

        fn peer_client(
            &self,
            groups: &[&'static dyn SupportedKxGroup],
            versions: &[&'static SupportedProtocolVersion],
        ) -> Arc<rustls::ClientConfig> {
            Arc::new(self.peer_client_config(groups, versions))
        }

        fn peer_server_config(
            &self,
            groups: &[&'static dyn SupportedKxGroup],
            versions: &[&'static SupportedProtocolVersion],
        ) -> rustls::ServerConfig {
            let key =
                rustls::pki_types::PrivateKeyDer::from_pem_slice(self.cert.key_pem.as_bytes())
                    .unwrap();
            rustls::ServerConfig::builder_with_provider(with_groups(groups))
                .with_protocol_versions(versions)
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(self.chain(), key)
                .unwrap()
        }

        fn peer_server(
            &self,
            groups: &[&'static dyn SupportedKxGroup],
            versions: &[&'static SupportedProtocolVersion],
        ) -> Arc<rustls::ServerConfig> {
            Arc::new(self.peer_server_config(groups, versions))
        }
    }

    #[derive(Debug, PartialEq)]
    struct Outcome {
        group: NamedGroup,
        server_group: NamedGroup,
        kind: HandshakeKind,
        version: rustls::ProtocolVersion,
    }

    /// Runs a TLS handshake between two configs in memory.
    fn handshake(
        client: Arc<rustls::ClientConfig>,
        server: Arc<rustls::ServerConfig>,
    ) -> Result<Outcome, rustls::Error> {
        let mut c = rustls::ClientConnection::new(
            client,
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
        )?;
        let mut s = rustls::ServerConnection::new(server)?;
        for _ in 0..16 {
            let mut buf = Vec::new();
            c.write_tls(&mut buf).unwrap();
            if !buf.is_empty() {
                s.read_tls(&mut &buf[..]).unwrap();
                s.process_new_packets()?;
            }
            let mut buf = Vec::new();
            s.write_tls(&mut buf).unwrap();
            if !buf.is_empty() {
                c.read_tls(&mut &buf[..]).unwrap();
                c.process_new_packets()?;
            }
            if !c.is_handshaking() && !s.is_handshaking() {
                return Ok(Outcome {
                    group: c.negotiated_key_exchange_group().unwrap().name(),
                    server_group: s.negotiated_key_exchange_group().unwrap().name(),
                    kind: c.handshake_kind().unwrap(),
                    version: c.protocol_version().unwrap(),
                });
            }
        }
        panic!("the handshake did not finish");
    }

    fn assert_outcome(outcome: Outcome, group: NamedGroup, kind: HandshakeKind) {
        assert_eq!(outcome.group, group, "{outcome:?}");
        assert_eq!(outcome.server_group, group, "{outcome:?}");
        assert_eq!(outcome.kind, kind, "{outcome:?}");
        assert_eq!(
            outcome.version,
            rustls::ProtocolVersion::TLSv1_3,
            "{outcome:?}"
        );
    }

    #[test]
    fn the_provider_offers_the_hybrid_first_then_x25519() {
        let names: Vec<_> = provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(
            names,
            [
                NamedGroup::X25519MLKEM768,
                NamedGroup::X25519,
                NamedGroup::secp384r1,
                NamedGroup::secp256r1
            ]
        );
    }

    #[test]
    fn both_sides_ours_agree_on_the_hybrid_with_no_retry() {
        let pki = Pki::new();
        let outcome = handshake(pki.our_client(), pki.our_server()).unwrap();
        assert_outcome(outcome, NamedGroup::X25519MLKEM768, HandshakeKind::Full);
    }

    #[test]
    fn a_hybrid_only_peer_negotiates_the_hybrid_both_ways() {
        let pki = Pki::new();
        let outcome = handshake(pki.our_client(), pki.peer_server(&[X25519MLKEM768], BOTH));
        assert_outcome(
            outcome.unwrap(),
            NamedGroup::X25519MLKEM768,
            HandshakeKind::Full,
        );
        let outcome = handshake(pki.peer_client(&[X25519MLKEM768], BOTH), pki.our_server());
        assert_outcome(
            outcome.unwrap(),
            NamedGroup::X25519MLKEM768,
            HandshakeKind::Full,
        );
    }

    /// No HelloRetryRequest against an X25519-only server: our client's X25519 share is the
    /// one taken from the hybrid's.
    #[test]
    fn an_x25519_only_peer_negotiates_x25519_both_ways() {
        let pki = Pki::new();
        let outcome = handshake(pki.our_client(), pki.peer_server(&[X25519], BOTH));
        assert_outcome(outcome.unwrap(), NamedGroup::X25519, HandshakeKind::Full);
        let outcome = handshake(pki.peer_client(&[X25519], BOTH), pki.our_server());
        assert_outcome(outcome.unwrap(), NamedGroup::X25519, HandshakeKind::Full);
    }

    #[test]
    fn a_server_without_the_hybrid_or_x25519_takes_one_retry() {
        let pki = Pki::new();
        let outcome = handshake(pki.our_client(), pki.peer_server(&[SECP256R1], BOTH));
        assert_outcome(
            outcome.unwrap(),
            NamedGroup::secp256r1,
            HandshakeKind::FullWithHelloRetryRequest,
        );
        let outcome = handshake(pki.our_client(), pki.peer_server(&[SECP384R1], BOTH));
        assert_outcome(
            outcome.unwrap(),
            NamedGroup::secp384r1,
            HandshakeKind::FullWithHelloRetryRequest,
        );
    }

    /// Sends only an X25519 share while still listing the hybrid as supported.
    #[derive(Debug)]
    struct OnlyX25519Share;

    impl rustls::client::KeyShareSelector for OnlyX25519Share {
        fn select_key_shares(
            &self,
            _hint: Option<usize>,
            supported: &[&'static dyn SupportedKxGroup],
        ) -> rustls::client::KeyShareSelection {
            let mut selection = rustls::client::KeyShareSelection::new();
            if let Some(i) = supported
                .iter()
                .position(|g| g.name() == NamedGroup::X25519)
            {
                selection.insert(i);
            }
            selection
        }
    }

    /// Downgrade resistance, the reverse case: a client that supports the hybrid but sent only
    /// an X25519 share is asked to retry with the hybrid.
    #[test]
    fn our_server_retries_a_client_that_sent_only_x25519_onto_the_hybrid() {
        let pki = Pki::new();
        let mut client = pki.peer_client_config(&[X25519MLKEM768, X25519], BOTH);
        client.kx_selector = &OnlyX25519Share;
        let outcome = handshake(Arc::new(client), pki.our_server()).unwrap();
        assert_outcome(
            outcome,
            NamedGroup::X25519MLKEM768,
            HandshakeKind::FullWithHelloRetryRequest,
        );
    }

    /// TLS 1.2 has no hybrid: both ways, a classical ECDHE group, even though both sides list
    /// the hybrid.
    #[test]
    fn a_tls12_only_peer_never_gets_the_hybrid() {
        let pki = Pki::new();
        let ours = provider().kx_groups.clone();
        for outcome in [
            handshake(pki.our_client(), pki.peer_server(&ours, TLS12)).unwrap(),
            handshake(pki.peer_client(&ours, TLS12), pki.our_server()).unwrap(),
        ] {
            assert_eq!(
                outcome.version,
                rustls::ProtocolVersion::TLSv1_2,
                "{outcome:?}"
            );
            assert_eq!(outcome.group, outcome.server_group, "{outcome:?}");
            assert!(
                [
                    NamedGroup::X25519,
                    NamedGroup::secp384r1,
                    NamedGroup::secp256r1
                ]
                .contains(&outcome.group),
                "{outcome:?}"
            );
        }
    }

    /// Finds the 0x11EC entry in a ClientHello record's key_share extension and drops its last
    /// byte, fixing every enclosing length, so the record still parses.
    fn truncate_hybrid_share(record: &[u8]) -> Vec<u8> {
        fn be16(b: &[u8], at: usize) -> usize {
            usize::from(u16::from_be_bytes([b[at], b[at + 1]]))
        }
        fn dec16(b: &mut [u8], at: usize) {
            let v = u16::from_be_bytes([b[at], b[at + 1]]) - 1;
            b[at..at + 2].copy_from_slice(&v.to_be_bytes());
        }
        let mut b = record.to_vec();
        assert_eq!(b[0], 22, "a handshake record");
        assert_eq!(b[5], 1, "a ClientHello");
        // Record header (5), handshake header (4), version (2), random (32).
        let mut at = 5 + 4 + 2 + 32;
        at += 1 + usize::from(b[at]); // session id
        at += 2 + be16(&b, at); // cipher suites
        at += 1 + usize::from(b[at]); // compression methods
        let extensions_len_at = at;
        let end = at + 2 + be16(&b, at);
        at += 2;
        while at < end {
            let (kind, len) = (be16(&b, at), be16(&b, at + 2));
            if kind == 0x0033 {
                let shares_len_at = at + 4;
                let mut entry = at + 6;
                while entry < at + 4 + len {
                    let (group, share_len) = (be16(&b, entry), be16(&b, entry + 2));
                    if group == 0x11EC {
                        assert_eq!(share_len, crate::kx::CLIENT_SHARE_LEN);
                        b.remove(entry + 4 + share_len - 1);
                        dec16(&mut b, entry + 2);
                        dec16(&mut b, shares_len_at);
                        dec16(&mut b, at + 2);
                        dec16(&mut b, extensions_len_at);
                        // The 24-bit handshake length, then the record length.
                        let hs = u32::from_be_bytes([0, b[6], b[7], b[8]]) - 1;
                        b[6..9].copy_from_slice(&hs.to_be_bytes()[1..]);
                        dec16(&mut b, 3);
                        return b;
                    }
                    entry += 4 + share_len;
                }
            }
            at += 4 + len;
        }
        panic!("no X25519MLKEM768 key share in the ClientHello");
    }

    /// Module rule 2 through a real `ServerConnection`: a ClientHello whose hybrid share is one
    /// byte short ends in a handshake error, not a panic.
    #[test]
    fn a_client_hello_with_a_truncated_hybrid_share_is_refused() {
        let pki = Pki::new();
        let mut c = rustls::ClientConnection::new(
            pki.our_client(),
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
        )
        .unwrap();
        let mut hello = Vec::new();
        c.write_tls(&mut hello).unwrap();
        let truncated = truncate_hybrid_share(&hello);
        assert_eq!(truncated.len(), hello.len() - 1);

        // The untouched hello is accepted, so the refusal below is the truncation's.
        let mut s = rustls::ServerConnection::new(pki.our_server()).unwrap();
        s.read_tls(&mut &hello[..]).unwrap();
        s.process_new_packets().unwrap();

        let mut s = rustls::ServerConnection::new(pki.our_server()).unwrap();
        s.read_tls(&mut &truncated[..]).unwrap();
        let err = s.process_new_packets().unwrap_err();
        assert!(
            matches!(
                err,
                rustls::Error::PeerMisbehaved(rustls::PeerMisbehaved::InvalidKeyShare)
            ),
            "{err:?}"
        );
    }

    /// Steps a QUIC handshake: everything `send` has to write, each piece read by `recv` in the
    /// packet space it was written in. `space` is `send`'s current write space.
    #[cfg(feature = "quic")]
    fn quic_step(
        send: &mut rustls::quic::Connection,
        space: &mut rustls::quic::Space,
        recv: &mut rustls::quic::Connection,
    ) -> Result<(), rustls::Error> {
        use rustls::quic::{KeyChange, Space};
        loop {
            let mut buf = Vec::new();
            let change = send.write_hs(&mut buf);
            if !buf.is_empty() {
                recv.read_hs_in_space(&buf, *space)?;
            }
            match change {
                Some(KeyChange::Handshake { .. }) => *space = Space::Handshake,
                Some(KeyChange::OneRtt { .. }) => *space = Space::ApplicationData,
                None if buf.is_empty() => return Ok(()),
                None => {}
            }
        }
    }

    #[cfg(feature = "quic")]
    fn quic_handshake(
        client: rustls::ClientConfig,
        server: rustls::ServerConfig,
    ) -> Result<(NamedGroup, NamedGroup, HandshakeKind), rustls::Error> {
        use rustls::quic::{ClientConnection, Connection, ServerConnection, Space, Version};
        let mut c = Connection::Client(ClientConnection::new(
            Arc::new(client),
            Version::V1,
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            b"client params".to_vec(),
        )?);
        let mut s = Connection::Server(ServerConnection::new(
            Arc::new(server),
            Version::V1,
            b"server params".to_vec(),
        )?);
        let (mut c_space, mut s_space) = (Space::Initial, Space::Initial);
        for _ in 0..16 {
            quic_step(&mut c, &mut c_space, &mut s)?;
            quic_step(&mut s, &mut s_space, &mut c)?;
            if !c.is_handshaking() && !s.is_handshaking() {
                let kind = match &c {
                    Connection::Client(c) => c.handshake_kind().unwrap(),
                    Connection::Server(_) => unreachable!(),
                };
                return Ok((
                    c.negotiated_key_exchange_group().unwrap().name(),
                    s.negotiated_key_exchange_group().unwrap().name(),
                    kind,
                ));
            }
        }
        panic!("the QUIC handshake did not finish");
    }

    /// The gateway's `QuicServerTls` and the test `QuicClientTls` take the hybrid too.
    #[cfg(feature = "quic")]
    #[test]
    fn the_quic_configs_negotiate_the_hybrid_with_a_hybrid_only_peer() {
        use crate::quic::{QuicClientTls, QuicServerTls};
        let pki = Pki::new();
        let alpn: &[&[u8]] = &[b"h3"];
        let quic_server = QuicServerTls::from_pem(
            pki.cert.cert_pem.as_bytes(),
            pki.cert.key_pem.as_bytes(),
            alpn,
        )
        .unwrap()
        .rustls_server_config();
        let quic_client = QuicClientTls::from_pem_roots(pki.cert.cert_pem.as_bytes(), alpn)
            .unwrap()
            .rustls_client_config();

        let mut peer_client = pki.peer_client_config(&[X25519MLKEM768], TLS13);
        peer_client.alpn_protocols = vec![b"h3".to_vec()];
        let mut peer_server = pki.peer_server_config(&[X25519MLKEM768], TLS13);
        peer_server.alpn_protocols = vec![b"h3".to_vec()];
        peer_server.max_early_data_size = 0;

        let hybrid = (
            NamedGroup::X25519MLKEM768,
            NamedGroup::X25519MLKEM768,
            HandshakeKind::Full,
        );
        assert_eq!(quic_handshake(peer_client, quic_server).unwrap(), hybrid);
        assert_eq!(quic_handshake(quic_client, peer_server).unwrap(), hybrid);
    }

    /// Interop with an independent implementation (BoringSSL at Cloudflare): proves the share
    /// and secret order. Needs the network, so it is not part of ci:
    /// `cargo test -p euc_tls --lib -- --ignored --nocapture interop`.
    #[test]
    #[ignore = "needs the network"]
    fn interop_cloudflare_negotiates_the_hybrid() {
        use rustls_platform_verifier::BuilderVerifierExt;
        let config = rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_platform_verifier()
            .unwrap()
            .with_no_client_auth();
        let host = "cloudflare.com";
        let tcp = TcpStream::connect((host, 443)).unwrap();
        tcp.set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        let conn = rustls::ClientConnection::new(
            Arc::new(config),
            rustls::pki_types::ServerName::try_from(host).unwrap(),
        )
        .unwrap();
        let mut stream = rustls::StreamOwned::new(conn, tcp);
        stream
            .write_all(b"HEAD / HTTP/1.1\r\nHost: cloudflare.com\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut head = [0u8; 64];
        let n = stream.read(&mut head).unwrap();
        let group = stream.conn.negotiated_key_exchange_group().unwrap().name();
        println!(
            "{host}: {:?}, {group:?}, {:?}, first line {:?}",
            stream.conn.protocol_version(),
            stream.conn.handshake_kind(),
            String::from_utf8_lossy(&head[..n]).lines().next()
        );
        assert_eq!(group, NamedGroup::X25519MLKEM768);
    }
}
