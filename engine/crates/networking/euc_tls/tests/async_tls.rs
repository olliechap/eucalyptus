//! The `tokio` feature (ONLN-18; reviews/onln18-plan-review.md, C3 to C5 and C19).

#![cfg(feature = "tokio")]

use euc_tls::{self_signed, AsyncTlsClient, AsyncTlsServer, AsyncTlsStream, SelfSigned, TlsError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const H2: &[u8] = b"h2";
const H1: &[u8] = b"http/1.1";
/// rcgen's default notAfter, 4096-01-01T00:00:00Z.
const RCGEN_NOT_AFTER: i64 = 776_506 * 86_400;

/// Accepts one connection, echoes what it reads until the client closes, and reports what ALPN
/// chose (or the handshake's error).
async fn echo_once(
    server: AsyncTlsServer,
) -> (
    u16,
    tokio::task::JoinHandle<Result<Option<Vec<u8>>, String>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut tls = server.accept(tcp).await.map_err(|e| e.to_string())?;
        let alpn = tls.alpn().map(<[u8]>::to_vec);
        let mut buf = [0u8; 64];
        loop {
            let n = tls.read(&mut buf).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            tls.write_all(&buf[..n]).await.map_err(|e| e.to_string())?;
        }
        Ok(alpn)
    });
    (port, task)
}

async fn connect(
    client: &AsyncTlsClient,
    name: &str,
    port: u16,
) -> Result<AsyncTlsStream, TlsError> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client.connect(name, tcp).await
}

async fn round_trip(tls: &mut AsyncTlsStream) {
    tls.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    tls.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
}

fn server(cert: &SelfSigned) -> AsyncTlsServer {
    AsyncTlsServer::from_pem(cert.cert_pem.as_bytes(), cert.key_pem.as_bytes(), &[H2, H1]).unwrap()
}

fn client(root: &SelfSigned, alpn: &[&[u8]]) -> AsyncTlsClient {
    AsyncTlsClient::new(root.cert_pem.as_bytes(), alpn).unwrap()
}

#[tokio::test]
async fn an_async_round_trip_negotiates_h2_and_reports_the_certificate() {
    let cert = self_signed(&["localhost"]).unwrap();
    let srv = server(&cert);
    let info = srv.info();
    assert_eq!(info.not_after_unix_s, RCGEN_NOT_AFTER);
    assert_eq!(info.fingerprint_hex().len(), 64);
    let (port, task) = echo_once(srv).await;
    let mut tls = connect(&client(&cert, &[H2, H1]), "localhost", port)
        .await
        .unwrap();
    assert_eq!(tls.alpn(), Some(H2));
    // The client sees the leaf the server serves.
    assert_eq!(tls.peer_cert_info(), Some(info));
    round_trip(&mut tls).await;
    tls.shutdown().await.unwrap();
    assert_eq!(task.await.unwrap().unwrap(), Some(H2.to_vec()));
}

#[tokio::test]
async fn an_unknown_root_and_a_wrong_name_each_fail_at_connect() {
    let cert = self_signed(&["localhost"]).unwrap();
    let other = self_signed(&["localhost"]).unwrap();
    let (port, _task) = echo_once(server(&cert)).await;
    let err = connect(&client(&other, &[H2]), "localhost", port)
        .await
        .unwrap_err();
    assert!(matches!(err, TlsError::Handshake(_)), "{err}");

    let (port, _task) = echo_once(server(&cert)).await;
    let err = connect(&client(&cert, &[H2]), "services.example", port)
        .await
        .unwrap_err();
    assert!(matches!(err, TlsError::Handshake(_)), "{err}");
}

/// C11's check: an IP literal is matched against the certificate's IP addresses.
#[tokio::test]
async fn an_ip_name_is_checked_against_the_ip_san() {
    let cert = self_signed(&["127.0.0.1"]).unwrap();
    let (port, task) = echo_once(server(&cert)).await;
    let mut tls = connect(&client(&cert, &[H1]), "127.0.0.1", port)
        .await
        .unwrap();
    round_trip(&mut tls).await;
    tls.shutdown().await.unwrap();
    task.await.unwrap().unwrap();

    let elsewhere = self_signed(&["10.96.0.1"]).unwrap();
    let (port, _task) = echo_once(server(&elsewhere)).await;
    let err = connect(&client(&elsewhere, &[H1]), "127.0.0.1", port)
        .await
        .unwrap_err();
    assert!(matches!(err, TlsError::Handshake(_)), "{err}");
}

#[tokio::test]
async fn alpn_takes_http1_refuses_no_overlap_and_serves_no_alpn() {
    let cert = self_signed(&["localhost"]).unwrap();
    let (port, task) = echo_once(server(&cert)).await;
    let mut tls = connect(&client(&cert, &[H1]), "localhost", port)
        .await
        .unwrap();
    assert_eq!(tls.alpn(), Some(H1));
    round_trip(&mut tls).await;
    tls.shutdown().await.unwrap();
    assert_eq!(task.await.unwrap().unwrap(), Some(H1.to_vec()));

    let (port, task) = echo_once(server(&cert)).await;
    assert!(connect(&client(&cert, &[b"spdy/3"]), "localhost", port)
        .await
        .is_err());
    assert!(
        task.await.unwrap().is_err(),
        "the server refuses a list with no overlap"
    );

    let (port, task) = echo_once(server(&cert)).await;
    let mut tls = connect(&client(&cert, &[]), "localhost", port)
        .await
        .unwrap();
    assert_eq!(tls.alpn(), None);
    round_trip(&mut tls).await;
    tls.shutdown().await.unwrap();
    assert_eq!(task.await.unwrap().unwrap(), None);
}

/// C5: a good pair is swapped in for new connections; bad PEM, a key that is not the leaf's and a
/// half-written file each leave the old pair serving; a connection already open keeps working.
#[tokio::test]
async fn replace_swaps_a_good_pair_and_keeps_the_old_one_otherwise() {
    let first = self_signed(&["localhost"]).unwrap();
    let second = self_signed(&["localhost"]).unwrap();
    let srv = server(&first);
    let before = srv.info();

    let (port, task) = echo_once(srv.clone()).await;
    let mut open = connect(&client(&first, &[H2]), "localhost", port)
        .await
        .unwrap();

    let half = &second.cert_pem.as_bytes()[..second.cert_pem.len() / 2];
    for (cert, key, why) in [
        (b"not pem".as_slice(), second.key_pem.as_bytes(), "bad PEM"),
        (
            second.cert_pem.as_bytes(),
            first.key_pem.as_bytes(),
            "a key that is not the leaf's",
        ),
        (
            half,
            second.key_pem.as_bytes(),
            "a half-written certificate",
        ),
        (second.cert_pem.as_bytes(), b"".as_slice(), "an empty key"),
    ] {
        assert!(srv.replace(cert, key).is_err(), "{why}");
        assert_eq!(srv.info(), before, "{why} keeps the old pair");
    }

    let after = srv
        .replace(second.cert_pem.as_bytes(), second.key_pem.as_bytes())
        .unwrap();
    assert_ne!(after.fingerprint, before.fingerprint);
    assert_eq!(srv.info(), after);

    round_trip(&mut open).await;
    open.shutdown().await.unwrap();
    task.await.unwrap().unwrap();

    // New connections see the new pair: only the second root accepts it now.
    let (port, _task) = echo_once(srv.clone()).await;
    assert!(connect(&client(&first, &[H2]), "localhost", port)
        .await
        .is_err());
    let (port, task) = echo_once(srv).await;
    let mut tls = connect(&client(&second, &[H2]), "localhost", port)
        .await
        .unwrap();
    round_trip(&mut tls).await;
    tls.shutdown().await.unwrap();
    task.await.unwrap().unwrap();
}

#[test]
fn a_bad_pair_at_start_is_refused_and_nothing_prints_a_key() {
    let first = self_signed(&["localhost"]).unwrap();
    let second = self_signed(&["localhost"]).unwrap();
    let err = AsyncTlsServer::from_pem(first.cert_pem.as_bytes(), second.key_pem.as_bytes(), &[H2])
        .unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    assert!(AsyncTlsClient::new(b"", &[H2]).is_err());

    let srv = server(&first);
    let shown = format!("{srv:?} {:?}", client(&first, &[H2]));
    assert!(!shown.contains("PRIVATE"), "{shown}");
    let key_body: String = first.key_pem.lines().nth(1).unwrap().into();
    assert!(!shown.contains(&key_body), "{shown}");
    // Errors quote no file contents.
    let err = AsyncTlsServer::from_pem(b"-----BEGIN CERTIFICATE-----\nsecretish\n", b"", &[])
        .unwrap_err();
    assert!(!err.to_string().contains("secretish"), "{err}");
}

/// #439 review F4: a local CA and its leaves expire, about 90 and 30 days from now, and their
/// notBefore is a few minutes back.
#[test]
fn a_local_ca_and_its_leaves_expire() {
    #[allow(clippy::disallowed_methods)]
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let day = 86_400;
    let ca = euc_tls::LocalCa::new("euc expiry test CA").unwrap();
    let leaf = ca.issue(&["127.0.0.1"]).unwrap();
    let not_after = |cert: &str, key: &str| {
        AsyncTlsServer::from_pem(cert.as_bytes(), key.as_bytes(), &[H1])
            .unwrap()
            .info()
            .not_after_unix_s
    };
    let ca_after = not_after(&ca.cert_pem, &ca.key_pem);
    let leaf_after = not_after(&leaf.cert_pem, &leaf.key_pem);
    assert!((ca_after - (now + 90 * day)).abs() < 120, "{ca_after}");
    assert!((leaf_after - (now + 30 * day)).abs() < 120, "{leaf_after}");
    assert!(ca_after < RCGEN_NOT_AFTER && leaf_after < ca_after);
    assert_eq!(
        euc_tls::LOCAL_CA_VALIDITY.as_secs() as i64,
        90 * day,
        "the CA's validity"
    );
    assert_eq!(euc_tls::LOCAL_LEAF_VALIDITY.as_secs() as i64, 30 * day);
    // A leaf is usable now: notBefore is not in the future.
    let client = AsyncTlsClient::new(ca.cert_pem.as_bytes(), &[H1]).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let server =
            AsyncTlsServer::from_pem(leaf.cert_pem.as_bytes(), leaf.key_pem.as_bytes(), &[H1])
                .unwrap();
        let (port, task) = echo_once(server).await;
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let mut tls = client.connect("127.0.0.1", tcp).await.unwrap();
        tls.write_all(b"x").await.unwrap();
        tls.shutdown().await.unwrap();
        let _ = task.await;
    });
}
