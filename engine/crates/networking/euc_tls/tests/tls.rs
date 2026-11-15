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

/// C16: a local CA issues leaves a client trusting only the CA accepts, by DNS name and by IP;
/// a second leaf from the CA reloaded from its PEM is trusted too; another CA's roots refuse
/// them; and a CA reloaded under another name or with another key is refused.
#[test]
fn a_local_ca_issues_leaves_its_root_trusts() {
    let ca = euc_tls::LocalCa::new("euc local test CA").unwrap();
    let roots = TlsRoots::Pem(ca.cert_pem.clone().into_bytes());
    let client = TlsClient::new(&roots).unwrap();
    let leaf = ca.issue(&["services.example", "127.0.0.1"]).unwrap();
    for name in ["services.example", "127.0.0.1"] {
        let (port, server) = echo_server(&leaf);
        let mut tls = client.connect(name, tcp(port)).unwrap();
        tls.write_all(b"ca").unwrap();
        let mut back = Vec::new();
        tls.read_to_end(&mut back).unwrap();
        assert_eq!(back, b"ca", "{name}");
        server.join().unwrap().unwrap();
    }
    // A CA reloaded from its files issues leaves the same root trusts.
    let again = euc_tls::LocalCa::from_pem("euc local test CA", &ca.cert_pem, &ca.key_pem).unwrap();
    let second = again.issue(&["services.example"]).unwrap();
    let (port, server) = echo_server(&second);
    client
        .connect("services.example", tcp(port))
        .unwrap()
        .close()
        .unwrap();
    let _ = server.join();

    let other = euc_tls::LocalCa::new("euc local test CA").unwrap();
    let stranger = TlsClient::new(&TlsRoots::Pem(other.cert_pem.clone().into_bytes())).unwrap();
    let (port, server) = echo_server(&leaf);
    let err = stranger.connect("services.example", tcp(port)).unwrap_err();
    assert!(matches!(err, TlsError::Handshake(_)), "{err:?}");
    assert_eq!(server.join().unwrap(), None);

    let wrong_name = euc_tls::LocalCa::from_pem("another CA", &ca.cert_pem, &ca.key_pem);
    assert!(wrong_name.is_err());
    let wrong_key = euc_tls::LocalCa::from_pem("euc local test CA", &ca.cert_pem, &other.key_pem);
    assert!(wrong_key.is_err());
    let shown = format!("{ca:?}");
    assert!(!shown.contains("PRIVATE") && !shown.contains(ca.key_pem.lines().nth(1).unwrap()));
    assert!(euc_tls::LocalCa::new("").is_err());
}
