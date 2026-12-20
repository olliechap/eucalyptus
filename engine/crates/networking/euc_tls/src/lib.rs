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
//! - **`aead`**: [`PacketAead`], ChaCha20-Poly1305 (RFC 8439) over ring for the transport's
//!   per-packet encryption (TRAN-11). It needs neither rustls nor a verifier, so a server that
//!   takes only this feature links neither.
//! - **`tokio`**: [`AsyncTlsServer`] and [`AsyncTlsClient`] over tokio streams, for the online
//!   services only (ONLN-18). The server's pair can be replaced while it serves; the client
//!   trusts PEM roots only. It links tokio, so no game client or server may turn it on.
//! - **`quic`**: [`QuicServerTls`] for a QUIC server (TLS 1.3 only, the caller's ALPN, no 0-RTT),
//!   [`webtransport_dev_certificate`] (ECDSA P-256, valid under 14 days, with the SHA-256 a
//!   browser pins) and [`QuicClientTls`] with PEM roots for tests (TRAN-35). The QUIC stack takes
//!   a rustls config, so these hand one out through a hidden accessor: only the WebTransport
//!   gateway and `euc_transport_quic` (TRAN-05) may call it. It links no tokio.
//!
//! Every TLS config offers the hybrid post-quantum key exchange X25519MLKEM768 (RFC 10024) first,
//! as a client and as a server, built on ring's provider with its ML-KEM-768 half from RustCrypto
//! `ml-kem` (TRAN-48; reviews/tran48-ruling.md). It is TLS 1.3 only; X25519, P-384 and P-256 stay
//! offered after it. The `aead` feature links no `ml-kem`.
//!
//! Every call of the blocking types blocks. Use it only on an IO thread or a background job (telemetry's upload job),
//! never on the main thread or the sim tick, and set timeouts on the `TcpStream` first. TLS 1.3
//! and 1.2 are offered (1.3 only under `quic`). No rustls type appears in this crate's API, apart
//! from `quic`'s hidden accessors.
//!
//! After [`TlsClient::connect`] returns, the caller may set the `TcpStream` non-blocking
//! ([`TlsStream::tcp`]). `Read` and `Write` then return `WouldBlock` instead of waiting. A `write`
//! that returns `Ok(n)` has taken `n` bytes, which may still be buffered; `Ok(0)` means the buffer
//! is full; `flush` returns `Ok` only once everything has reached the socket. Bytes `write` has
//! taken are never offered again (the online transport, ONLN-11).

#[cfg(not(any(feature = "client", feature = "server", feature = "aead")))]
compile_error!("euc_tls needs the `client`, `server` or `aead` feature");

#[cfg(feature = "aead")]
mod aead;
#[cfg(feature = "tokio")]
mod async_tls;
#[cfg(any(feature = "client", feature = "server"))]
mod kx;
#[cfg(feature = "quic")]
mod quic;
#[cfg(any(feature = "client", feature = "server"))]
mod stream;

#[cfg(feature = "aead")]
pub use aead::{PacketAead, AEAD_KEY_BYTES, AEAD_NONCE_BYTES, AEAD_TAG_BYTES};
#[cfg(feature = "tokio")]
pub use async_tls::{AsyncTlsClient, AsyncTlsServer, AsyncTlsStream, CertInfo};
#[cfg(feature = "quic")]
pub use quic::{
    webtransport_dev_certificate, DevCertificate, QuicClientTls, QuicServerTls, DEV_CERT_VALIDITY,
};
#[cfg(any(feature = "client", feature = "server"))]
pub use stream::*;
