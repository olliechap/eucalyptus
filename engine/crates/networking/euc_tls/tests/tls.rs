//! Client and server over loopback with certificates made at test time; nothing is committed.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use euc_tls::{self_signed, TlsClient, TlsError, TlsRoots, TlsServer};

/// A server on loopback that presents `cert` and echoes one message back. Returns its port and
/// the thread, which yields what the server read (None when the handshake failed).
fn echo_server(cert: &euc_tls::SelfSigned) -> (u16, thread::JoinHandle<Option<Vec<u8>>>) {
    let server = TlsServer::from_pem(cert.cert_pem.as_bytes(), cert.key_pem.as_bytes()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut tls = server.accept(tcp).ok()?;
        let mut buf = [0u8; 64];
        let n = tls.read(&mut buf).ok()?;
        tls.write_all(&buf[..n]).ok()?;
        tls.close().ok()?;
        Some(buf[..n].to_vec())
    });
    (port, handle)
}

fn tcp(port: u16) -> TcpStream {
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    tcp.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    tcp
}

#[test]
fn a_pem_root_connects_and_carries_bytes() {
    let cert = self_signed(&["localhost"]).unwrap();
    let (port, server) = echo_server(&cert);
    let client = TlsClient::new(&TlsRoots::Pem(cert.cert_pem.clone().into_bytes())).unwrap();
    let mut tls = client.connect("localhost", tcp(port)).unwrap();
    tls.write_all(b"hello over tls").unwrap();
    let mut back = Vec::new();
    tls.read_to_end(&mut back).unwrap();
    assert_eq!(back, b"hello over tls");
    assert_eq!(server.join().unwrap().unwrap(), b"hello over tls");
}

#[test]
fn an_untrusted_certificate_is_refused_at_connect() {
    let cert = self_signed(&["localhost"]).unwrap();
    let other = self_signed(&["localhost"]).unwrap();
    let (port, server) = echo_server(&cert);
    let client = TlsClient::new(&TlsRoots::Pem(other.cert_pem.into_bytes())).unwrap();
    let err = client.connect("localhost", tcp(port)).unwrap_err();
    assert!(matches!(err, TlsError::Handshake(_)), "{err:?}");
    // The server never read application data.
    assert_eq!(server.join().unwrap(), None);
}

#[test]
fn a_certificate_for_another_name_is_refused() {
    let cert = self_signed(&["ingest.example"]).unwrap();
    let (port, server) = echo_server(&cert);
    let client = TlsClient::new(&TlsRoots::Pem(cert.cert_pem.clone().into_bytes())).unwrap();
    assert!(client.connect("localhost", tcp(port)).is_err());
    assert_eq!(server.join().unwrap(), None);
}

#[test]
fn the_platform_store_does_not_trust_a_self_signed_certificate() {
    let cert = self_signed(&["localhost"]).unwrap();
    let (port, server) = echo_server(&cert);
    let client = TlsClient::new(&TlsRoots::Platform).unwrap();
    assert!(client.connect("localhost", tcp(port)).is_err());
    assert_eq!(server.join().unwrap(), None);
}

#[test]
fn bad_pem_is_a_config_error() {
    assert!(matches!(
        TlsClient::new(&TlsRoots::Pem(b"not a certificate".to_vec())),
        Err(TlsError::Config(_))
    ));
    let cert = self_signed(&["localhost"]).unwrap();
    assert!(TlsServer::from_pem(cert.cert_pem.as_bytes(), b"no key").is_err());
    assert!(TlsServer::from_pem(b"", cert.key_pem.as_bytes()).is_err());
    // Neither the key nor PEM roots are printed.
    assert!(!format!("{cert:?}").contains("PRIVATE"));
    assert!(!format!("{:?}", TlsRoots::Pem(cert.cert_pem.into_bytes())).contains("BEGIN"));
}
