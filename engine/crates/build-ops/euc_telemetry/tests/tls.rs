//! HTTPS upload (TELE-03): a local TLS ingest with a certificate made at test time (none is
//! committed) terminates TLS and forwards each request to the plain local ingest server, the way
//! an ingress does.

#![cfg(feature = "https")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use euc_reflect::settings::SettingValue;
use euc_telemetry::*;
use euc_tls::{self_signed, SelfSigned, TlsServer};

/// A TLS front for `ingest`. Counts TLS connections attempted and requests forwarded.
struct TlsIngest {
    addr: SocketAddr,
    connections: Arc<AtomicUsize>,
    forwarded: Arc<AtomicUsize>,
}

impl TlsIngest {
    fn start(cert: &SelfSigned, ingest: SocketAddr) -> Self {
        let server =
            TlsServer::from_pem(cert.cert_pem.as_bytes(), cert.key_pem.as_bytes()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let forwarded = Arc::new(AtomicUsize::new(0));
        let (c, f) = (Arc::clone(&connections), Arc::clone(&forwarded));
        thread::spawn(move || {
            for tcp in listener.incoming() {
                let Ok(tcp) = tcp else { continue };
                c.fetch_add(1, Ordering::SeqCst);
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
                let Ok(mut tls) = server.accept(tcp) else {
                    continue;
                };
                let Some(request) = read_request(&mut tls) else {
                    continue;
                };
                let mut plain = TcpStream::connect(ingest).unwrap();
                plain.write_all(&request).unwrap();
                let mut response = Vec::new();
                plain.read_to_end(&mut response).unwrap();
                f.fetch_add(1, Ordering::SeqCst);
                let _ = tls.write_all(&response);
                let _ = tls.close();
            }
        });
        Self {
            addr,
            connections,
            forwarded,
        }
    }
}

/// One HTTP request: the head and its `Content-Length` body.
fn read_request(stream: &mut impl Read) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = std::str::from_utf8(&raw[..end]).ok()?.to_ascii_lowercase();
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            if raw.len() >= end + 4 + len {
                return Some(raw);
            }
        }
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
    }
}

fn ingest() -> IngestServer {
    IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap()
}

fn client(transport: HttpsTransport, consent: Consent, spool: Option<Spool>) -> TelemetryClient {
    let mut c = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        TelemetrySettings {
            consent,
            upload: true,
            ..TelemetrySettings::default()
        },
        BuildId(0xb1),
        SessionId(1),
    );
    c.set_uploader(Uploader::new(Box::new(transport), spool));
    c
}

fn ok(_: &str, _: &SettingValue) -> Result<(), String> {
    Ok(())
}

fn emit(c: &TelemetryClient) {
    c.emit(
        "session.start",
        0.0,
        &[("mode", Prop::Str("mission".into()))],
    )
    .unwrap();
}

#[test]
fn upload_over_tls() {
    let server = ingest();
    let cert = self_signed(&["localhost"]).unwrap();
    let front = TlsIngest::start(&cert, server.addr());
    let roots = TlsRoots::Pem(cert.cert_pem.clone().into_bytes());
    // By address, and by host name resolved on each send.
    for transport in [
        HttpsTransport::to_addr(front.addr, "localhost", &roots).unwrap(),
        HttpsTransport::new("localhost", front.addr.port(), &roots).unwrap(),
    ] {
        let before = server.store().events().len();
        let mut c = client(transport, Consent::Full, None);
        emit(&c);
        let report = c.tick(100.0, ok);
        assert_eq!(report.upload.unwrap().events_sent, 1);
        assert_eq!(server.store().events().len(), before + 1);
    }
    assert_eq!(front.forwarded.load(Ordering::SeqCst), 2);
    assert_eq!(server.store().rejected, 0);
}

#[test]
fn bad_certificate_refused() {
    let server = ingest();
    let cert = self_signed(&["localhost"]).unwrap();
    let front = TlsIngest::start(&cert, server.addr());
    let spool_dir =
        std::env::temp_dir().join(format!("euc-telemetry-tls-spool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&spool_dir);
    // Trusting another certificate, and the right certificate under another name.
    let other = self_signed(&["localhost"]).unwrap();
    let wrong_root = TlsRoots::Pem(other.cert_pem.into_bytes());
    let right_root = TlsRoots::Pem(cert.cert_pem.clone().into_bytes());
    for transport in [
        HttpsTransport::to_addr(front.addr, "localhost", &wrong_root).unwrap(),
        HttpsTransport::to_addr(front.addr, "ingest.example", &right_root).unwrap(),
        // The OS trust store does not hold a test's self-signed certificate.
        HttpsTransport::to_addr(front.addr, "localhost", &TlsRoots::Platform).unwrap(),
    ] {
        let spool = Spool::open(&spool_dir, 16).unwrap();
        let mut c = client(transport, Consent::Full, Some(spool));
        emit(&c);
        let _ = c.tick(100.0, ok);
    }
    // Each attempt reached the TLS front and was refused in the handshake: no request was
    // forwarded, nothing reached ingest, and the batches wait in the spool.
    assert_eq!(front.connections.load(Ordering::SeqCst), 3);
    assert_eq!(front.forwarded.load(Ordering::SeqCst), 0);
    assert_eq!(server.store().requests, 0);
    assert_eq!(Spool::open(&spool_dir, 16).unwrap().pending().len(), 3);
    let _ = std::fs::remove_dir_all(&spool_dir);
}

#[test]
fn consent_is_checked_before_a_tls_connection_opens() {
    let server = ingest();
    let cert = self_signed(&["localhost"]).unwrap();
    let front = TlsIngest::start(&cert, server.addr());
    let roots = TlsRoots::Pem(cert.cert_pem.into_bytes());
    let mut c = client(
        HttpsTransport::to_addr(front.addr, "localhost", &roots).unwrap(),
        Consent::None,
        None,
    );
    emit(&c);
    let _ = c.tick(100.0, ok);
    assert_eq!(front.connections.load(Ordering::SeqCst), 0);
    assert_eq!(server.store().requests, 0);
}
