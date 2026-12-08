//! TLS over tokio streams: the `tokio` feature, for the online services only (ONLN-18;
//! reviews/onln18-plan-review.md, C3 to C6).
//!
//! [`AsyncTlsServer`] serves one certificate pair that [`AsyncTlsServer::replace`] swaps after
//! checking it, so a rotated certificate is picked up without a restart. [`AsyncTlsClient`]
//! trusts PEM roots only, never the OS store. Both pass the ring provider explicitly. No rustls,
//! tokio-rustls or webpki type appears here: the streams are [`AsyncTlsStream`].
//!
//! Policy (C4): TLS 1.3 and 1.2 (rustls's ring suites, all ECDHE with AEAD); no early data; no
//! client certificates; no session tickets (rustls's server default), with rustls's default
//! server-side session cache of 256 entries for TLS 1.2 resumption and TLS 1.3's stateful
//! tickets. ALPN is offered as the caller lists it; a client whose list shares nothing with the
//! server's is refused, and a client that offers no ALPN is served. SNI chooses nothing: there is
//! one pair. Nothing here logs, and no error quotes a file's contents.
//!
//! No clock is read here: a handshake's deadline is the caller's (`tokio::time::timeout`).

use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

use crate::stream::{config_error, provider};
use crate::TlsError;

/// What a loaded certificate is, for the operator's log: the leaf's SHA-256 fingerprint and the
/// end of its validity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CertInfo {
    /// SHA-256 of the leaf certificate's DER bytes.
    pub fingerprint: [u8; 32],
    /// The leaf's notAfter, in seconds since the Unix epoch (UTC).
    pub not_after_unix_s: i64,
}

impl CertInfo {
    /// The fingerprint as lowercase hex, colon-free.
    pub fn fingerprint_hex(&self) -> String {
        self.fingerprint
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

/// The pair in service, swapped whole.
struct Pair {
    key: Arc<CertifiedKey>,
    info: CertInfo,
}

/// Hands every handshake the current pair. A poisoned lock still serves the last good pair.
struct Resolver(RwLock<Arc<Pair>>);

impl std::fmt::Debug for Resolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Resolver(..)")
    }
}

impl Resolver {
    fn current(&self) -> Arc<Pair> {
        match self.0.read() {
            Ok(pair) => Arc::clone(&pair),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    fn set(&self, pair: Pair) {
        let pair = Arc::new(pair);
        match self.0.write() {
            Ok(mut slot) => *slot = pair,
            Err(poisoned) => *poisoned.into_inner() = pair,
        }
    }
}

impl ResolvesServerCert for Resolver {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.current().key))
    }
}

/// Parses and checks a pair: the chain holds a leaf, the key parses, and the key is the leaf's
/// (C5). Nothing is swapped here.
fn load_pair(cert_pem: &[u8], key_pem: &[u8]) -> Result<Pair, TlsError> {
    let chain = CertificateDer::pem_slice_iter(cert_pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| TlsError::Config("the certificate PEM does not parse".into()))?;
    let Some(leaf) = chain.first() else {
        return Err(TlsError::Config(
            "the PEM chain holds no certificate".into(),
        ));
    };
    let info = CertInfo {
        fingerprint: sha256(leaf.as_ref()),
        not_after_unix_s: not_after(leaf.as_ref())
            .ok_or_else(|| TlsError::Config("the certificate's validity does not parse".into()))?,
    };
    let mut key = PrivateKeyDer::from_pem_slice(key_pem)
        .map_err(|_| TlsError::Config("the key PEM does not parse".into()))?;
    // ring's signer is built from a borrow, so the DER this parse made is ours to wipe once
    // ring holds the key (ONLN-20); the caller wipes the PEM.
    let signing = rustls::crypto::ring::sign::any_supported_type(&key)
        .map_err(|_| TlsError::Config("the key is not a usable private key".into()));
    zeroize::Zeroize::zeroize(&mut key);
    let signing = signing?;
    let certified = CertifiedKey::new(chain, signing);
    // Strict: an unknown consistency is refused too, unlike rustls's `with_single_cert`.
    certified
        .keys_match()
        .map_err(|_| TlsError::Config("the key does not match the certificate".into()))?;
    Ok(Pair {
        key: Arc::new(certified),
        info,
    })
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

/// A TLS server over tokio streams with one certificate pair that can be replaced.
#[derive(Clone)]
pub struct AsyncTlsServer {
    resolver: Arc<Resolver>,
    acceptor: tokio_rustls::TlsAcceptor,
}

impl std::fmt::Debug for AsyncTlsServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsyncTlsServer")
            .field("cert", &self.info())
            .finish_non_exhaustive()
    }
}

impl AsyncTlsServer {
    /// A server presenting the PEM chain `cert_pem` (leaf first) with the PEM key `key_pem`,
    /// offering `alpn` in order (for example `[b"h2", b"http/1.1"]`).
    pub fn from_pem(cert_pem: &[u8], key_pem: &[u8], alpn: &[&[u8]]) -> Result<Self, TlsError> {
        let resolver = Arc::new(Resolver(RwLock::new(Arc::new(load_pair(
            cert_pem, key_pem,
        )?))));
        let mut config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(config_error)?
            .with_no_client_auth()
            .with_cert_resolver(Arc::clone(&resolver) as Arc<dyn ResolvesServerCert>);
        config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        config.max_early_data_size = 0;
        Ok(Self {
            resolver,
            acceptor: tokio_rustls::TlsAcceptor::from(Arc::new(config)),
        })
    }

    /// Replaces the pair after parsing both and checking that the key is the leaf's. On any
    /// failure the old pair keeps serving. Handshakes already started keep the pair they began
    /// with.
    pub fn replace(&self, cert_pem: &[u8], key_pem: &[u8]) -> Result<CertInfo, TlsError> {
        let pair = load_pair(cert_pem, key_pem)?;
        let info = pair.info;
        self.resolver.set(pair);
        Ok(info)
    }

    /// The pair in service.
    pub fn info(&self) -> CertInfo {
        self.resolver.current().info
    }

    /// Serves TLS over an accepted connection and finishes the handshake. Put a deadline on it.
    pub async fn accept(&self, tcp: TcpStream) -> Result<AsyncTlsStream, TlsError> {
        let stream = self.acceptor.accept(tcp).await.map_err(handshake_error)?;
        Ok(AsyncTlsStream(Inner::Server(Box::new(stream))))
    }
}

/// A TLS client over tokio streams that trusts PEM roots only.
#[derive(Clone)]
pub struct AsyncTlsClient {
    connector: tokio_rustls::TlsConnector,
}

impl std::fmt::Debug for AsyncTlsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsyncTlsClient").finish_non_exhaustive()
    }
}

impl AsyncTlsClient {
    /// A client that trusts the certificates in `roots_pem` (at least one) and offers `alpn`.
    pub fn new(roots_pem: &[u8], alpn: &[&[u8]]) -> Result<Self, TlsError> {
        let mut store = rustls::RootCertStore::empty();
        for cert in CertificateDer::pem_slice_iter(roots_pem) {
            let cert = cert.map_err(|_| TlsError::Config("the root PEM does not parse".into()))?;
            store
                .add(cert)
                .map_err(|_| TlsError::Config("a root certificate is not usable".into()))?;
        }
        if store.is_empty() {
            return Err(TlsError::Config("the PEM roots hold no certificate".into()));
        }
        let mut config = rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(config_error)?
            .with_root_certificates(store)
            .with_no_client_auth();
        config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        config.enable_early_data = false;
        Ok(Self {
            connector: tokio_rustls::TlsConnector::from(Arc::new(config)),
        })
    }

    /// Opens TLS over `tcp` to the server `server` and finishes the handshake. `server` is the
    /// name its certificate must carry: an IP literal is checked against the certificate's IP
    /// addresses, a DNS name against its DNS names. Put a deadline on it.
    pub async fn connect(&self, server: &str, tcp: TcpStream) -> Result<AsyncTlsStream, TlsError> {
        let name = ServerName::try_from(server.to_string()).map_err(|_| {
            TlsError::Config("the server name is neither an IP nor a DNS name".into())
        })?;
        let stream = self
            .connector
            .connect(name, tcp)
            .await
            .map_err(handshake_error)?;
        Ok(AsyncTlsStream(Inner::Client(Box::new(stream))))
    }
}

fn handshake_error(err: std::io::Error) -> TlsError {
    if err.kind() == std::io::ErrorKind::InvalidData {
        TlsError::Handshake(err.to_string())
    } else {
        TlsError::Io(err)
    }
}

enum Inner {
    Client(Box<tokio_rustls::client::TlsStream<TcpStream>>),
    Server(Box<tokio_rustls::server::TlsStream<TcpStream>>),
}

/// An open TLS stream over tokio, client or server side.
///
/// Nothing in this API hands out a rustls, tokio-rustls or webpki type (C3). These are the
/// public surface:
///
/// ```
/// fn surface(s: &euc_tls::AsyncTlsStream, srv: &euc_tls::AsyncTlsServer) {
///     let _: &tokio::net::TcpStream = s.tcp();
///     let _: Option<&[u8]> = s.alpn();
///     let _: euc_tls::CertInfo = srv.info();
/// }
/// ```
///
/// and none of these compile:
///
/// ```compile_fail
/// let _ = euc_tls::rustls::ServerConfig::builder();
/// ```
/// ```compile_fail
/// fn inner(s: euc_tls::AsyncTlsStream) { let _ = s.into_inner(); }
/// ```
/// ```compile_fail
/// fn inner(s: &euc_tls::AsyncTlsStream) { let _ = s.get_ref(); }
/// ```
/// ```compile_fail
/// fn config(s: &euc_tls::AsyncTlsServer) { let _ = s.config(); }
/// ```
/// ```compile_fail
/// fn connection(s: &euc_tls::AsyncTlsStream) { let _ = s.connection(); }
/// ```
pub struct AsyncTlsStream(Inner);

impl std::fmt::Debug for AsyncTlsStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsyncTlsStream").finish_non_exhaustive()
    }
}

impl AsyncTlsStream {
    /// The TCP stream underneath, for addresses.
    pub fn tcp(&self) -> &TcpStream {
        match &self.0 {
            Inner::Client(s) => s.get_ref().0,
            Inner::Server(s) => s.get_ref().0,
        }
    }

    /// The protocol ALPN chose, if any.
    pub fn alpn(&self) -> Option<&[u8]> {
        match &self.0 {
            Inner::Client(s) => s.get_ref().1.alpn_protocol(),
            Inner::Server(s) => s.get_ref().1.alpn_protocol(),
        }
    }

    /// On a client stream, the server's leaf certificate as [`CertInfo`] (its SHA-256
    /// fingerprint and notAfter), which the handshake already verified; `None` on a server
    /// stream, which asks for no client certificate.
    pub fn peer_cert_info(&self) -> Option<CertInfo> {
        let Inner::Client(s) = &self.0 else {
            return None;
        };
        let leaf = s.get_ref().1.peer_certificates()?.first()?;
        Some(CertInfo {
            fingerprint: sha256(leaf.as_ref()),
            not_after_unix_s: not_after(leaf.as_ref())?,
        })
    }
}

impl AsyncRead for AsyncTlsStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match &mut self.get_mut().0 {
            Inner::Client(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
            Inner::Server(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for AsyncTlsStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match &mut self.get_mut().0 {
            Inner::Client(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
            Inner::Server(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match &mut self.get_mut().0 {
            Inner::Client(s) => Pin::new(s.as_mut()).poll_flush(cx),
            Inner::Server(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match &mut self.get_mut().0 {
            Inner::Client(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
            Inner::Server(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

/// The notAfter of an X.509 certificate's DER, in Unix seconds: Certificate ::= SEQUENCE {
/// tbsCertificate SEQUENCE { [0] version OPTIONAL, serialNumber, signature, issuer, validity
/// SEQUENCE { notBefore, notAfter }, ... }, ... }. `None` if the bytes are not that shape.
fn not_after(der: &[u8]) -> Option<i64> {
    let (cert, _) = der_take(der, 0x30)?;
    let (mut tbs, _) = der_take(cert, 0x30)?;
    if tbs.first() == Some(&0xa0) {
        tbs = der_take(tbs, 0xa0)?.1;
    }
    let tbs = der_take(tbs, 0x02)?.1; // serialNumber
    let tbs = der_take(tbs, 0x30)?.1; // signature
    let tbs = der_take(tbs, 0x30)?.1; // issuer
    let (validity, _) = der_take(tbs, 0x30)?;
    let rest = der_skip_time(validity)?; // notBefore
    der_time(rest)
}

/// One DER element with tag `tag` at the front of `bytes`: its contents and what follows.
fn der_take(bytes: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (&first, rest) = bytes.split_first()?;
    if first != tag {
        return None;
    }
    let (&len0, mut rest) = rest.split_first()?;
    let len = if len0 < 0x80 {
        usize::from(len0)
    } else {
        let n = usize::from(len0 & 0x7f);
        if n == 0 || n > 4 || rest.len() < n {
            return None;
        }
        let mut len = 0usize;
        for &b in &rest[..n] {
            len = (len << 8) | usize::from(b);
        }
        rest = &rest[n..];
        len
    };
    (rest.len() >= len).then(|| rest.split_at(len))
}

fn der_skip_time(bytes: &[u8]) -> Option<&[u8]> {
    der_take(bytes, 0x17)
        .or_else(|| der_take(bytes, 0x18))
        .map(|(_, rest)| rest)
}

/// UTCTime (YYMMDDHHMMSSZ, 1950 to 2049) or GeneralizedTime (YYYYMMDDHHMMSSZ).
fn der_time(bytes: &[u8]) -> Option<i64> {
    let (digits, year) = if let Some((t, _)) = der_take(bytes, 0x17) {
        let yy = two(t, 0)?;
        (t.get(2..)?, if yy >= 50 { 1900 + yy } else { 2000 + yy })
    } else {
        let (t, _) = der_take(bytes, 0x18)?;
        (t.get(4..)?, two(t, 0)? * 100 + two(t, 2)?)
    };
    if digits.len() != 11 || digits[10] != b'Z' {
        return None;
    }
    let (month, day) = (two(digits, 0)?, two(digits, 2)?);
    let (hour, minute, second) = (two(digits, 4)?, two(digits, 6)?, two(digits, 8)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn two(bytes: &[u8], at: usize) -> Option<i64> {
    let pair = bytes.get(at..at + 2)?;
    if !pair.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(i64::from(pair[0] - b'0') * 10 + i64::from(pair[1] - b'0'))
}

/// Days from 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_days_match_known_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2026, 11, 15), 20_772);
        assert_eq!(days_from_civil(4096, 1, 1), 776_506);
    }

    #[test]
    fn der_times_parse_both_forms() {
        // UTCTime 2026-11-15 12:00:00Z and GeneralizedTime 4096-01-01 00:00:00Z.
        let utc = [&[0x17u8, 13][..], b"261115120000Z"].concat();
        assert_eq!(der_time(&utc), Some(20_772 * 86_400 + 12 * 3_600));
        let general = [&[0x18u8, 15][..], b"40960101000000Z"].concat();
        assert_eq!(der_time(&general), Some(776_506 * 86_400));
        let bad = [&[0x17u8, 13][..], b"261315120000Z"].concat();
        assert_eq!(der_time(&bad), None, "month 13");
        assert_eq!(der_time(&[0x17, 2, b'2', b'6']), None);
    }
}
