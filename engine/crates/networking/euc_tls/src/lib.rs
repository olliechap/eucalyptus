//! TLS for every module (TELE-03; reviews/p3b-crates-tran04-decision.md): `rustls` with the
//! `ring` provider, always passed explicitly, never a process-wide default.
//!
//! - **`client`** (default): [`TlsClient`] checks servers against [`TlsRoots`]: the OS trust
//!   store through `rustls-platform-verifier` (Windows CryptoAPI, macOS Security.framework, the
//!   system certificates on Linux), or PEM roots for a studio's own CA and for tests.
//!   [`TlsClient::connect`] wraps a `TcpStream` and finishes the handshake before it returns, so a
//!   bad certificate fails there.
//! - **`server`**: [`TlsServer`] from a PEM certificate chain and key, and [`self_signed`]
//!   certificates through `rcgen`.
//!
//! Every call blocks. Use it only on an IO thread or a background job (telemetry's upload job),
//! never on the main thread or the sim tick, and set timeouts on the `TcpStream` first. TLS 1.3
//! and 1.2 are offered. No rustls type appears in this crate's API.
//!
//! After [`TlsClient::connect`] returns, the caller may set the `TcpStream` non-blocking
//! ([`TlsStream::tcp`]). `Read` and `Write` then return `WouldBlock` instead of waiting. A `write`
//! that returns `Ok(n)` has taken `n` bytes, which may still be buffered; `Ok(0)` means the buffer
//! is full; `flush` returns `Ok` only once everything has reached the socket. Bytes `write` has
//! taken are never offered again (the online transport, ONLN-11).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use rustls::crypto::CryptoProvider;

#[cfg(not(any(feature = "client", feature = "server")))]
compile_error!("euc_tls needs the `client` or the `server` feature");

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

/// The provider every config uses: ring, never aws-lc-rs.
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn config_error(err: impl std::fmt::Display) -> TlsError {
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
        let key =
            rustls::pki_types::PrivateKeyDer::from_pem_slice(key_pem).map_err(config_error)?;
        let config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(config_error)?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(config_error)?;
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
