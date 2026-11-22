//! The gRPC listener over TLS (ONLN-18; reviews/onln18-plan-review.md, C8 to C10 and C19):
//! gRPC and gRPC-Web over TLS, plain binds only on loopback, the per-source cap counted
//! exactly, the pending-handshake cap and the handshake deadline.
#![allow(clippy::disallowed_methods)]

mod common;

use std::future::Future;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use common::START_MS;
use euc_online::{
    grpc_web, CallPoll, GrpcWebEndpoint, Method, OnlineError, OnlineTransport, StatusCode,
};
use euc_online_svc::{
    pending_handshakes, serve_grpc_tls, serve_grpc_with, ManualClock, MemoryStore, Platforms,
    ServeError, ServeLimits,
};
use euc_tls::{self_signed, AsyncTlsClient, AsyncTlsServer, SelfSigned, TlsRoots};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Served {
    addr: SocketAddr,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Served {
    fn start(limits: ServeLimits, cert: &SelfSigned) -> Self {
        let tls = AsyncTlsServer::from_pem(
            cert.cert_pem.as_bytes(),
            cert.key_pem.as_bytes(),
            euc_online_svc::tls::ALPN,
        )
        .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            let rt = common::runtime();
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let shutdown = async move {
                    let _ = tokio::task::spawn_blocking(move || stopped.recv()).await;
                };
                serve_grpc_tls(
                    listener,
                    Arc::new(MemoryStore::new()),
                    Arc::new(ManualClock::at_ms(START_MS)),
                    Platforms::new(),
                    limits,
                    tls,
                    shutdown,
                )
                .await
                .unwrap();
            });
        });
        Self {
            addr,
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn runtime() -> tokio::runtime::Runtime {
    common::runtime()
}

/// A blocking TCP connection to the service from `from` (a loopback address of its own, so
/// tests can be different sources).
fn tcp_from(from: Ipv4Addr, to: SocketAddr) -> TcpStream {
    let tcp = runtime().block_on(async {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(SocketAddr::new(IpAddr::V4(from), 0)).unwrap();
        socket.connect(to).await.unwrap().into_std().unwrap()
    });
    tcp.set_nonblocking(false).unwrap();
    tcp
}

/// Opens TLS from `from` and checks the connection is served (an HTTP/2 SETTINGS frame comes
/// back after the preface), or `Err` with why not.
async fn tls_h2(cert: &SelfSigned, from: Ipv4Addr, to: SocketAddr) -> Result<(), String> {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind(SocketAddr::new(IpAddr::V4(from), 0)).unwrap();
    let tcp = socket.connect(to).await.map_err(|e| e.to_string())?;
    let client = AsyncTlsClient::new(cert.cert_pem.as_bytes(), &[b"h2"]).unwrap();
    let mut tls = tokio::time::timeout(Duration::from_secs(5), client.connect("127.0.0.1", tcp))
        .await
        .map_err(|_| "handshake timed out".to_string())?
        .map_err(|e| e.to_string())?;
    if tls.alpn() != Some(b"h2") {
        return Err("ALPN did not choose h2".into());
    }
    tls.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n")
        .await
        .unwrap();
    tls.write_all(&[0, 0, 0, 4, 0, 0, 0, 0, 0]).await.unwrap();
    let mut head = [0u8; 9];
    tokio::time::timeout(Duration::from_secs(5), tls.read_exact(&mut head))
        .await
        .map_err(|_| "no frame".to_string())?
        .map_err(|e| e.to_string())?;
    if head[3] != 4 {
        return Err(format!("frame type {} is not SETTINGS", head[3]));
    }
    Ok(())
}

/// Whether a raw TCP connection is closed by the server within `within` with nothing sent.
fn closed_within(tcp: &mut TcpStream, within: Duration) -> bool {
    tcp.set_read_timeout(Some(within)).unwrap();
    let mut buf = [0u8; 16];
    match tcp.read(&mut buf) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => e.kind() == std::io::ErrorKind::ConnectionReset,
    }
}

fn limits() -> ServeLimits {
    ServeLimits {
        max_connections: 16,
        max_connections_per_source: 16,
        ..ServeLimits::default()
    }
}

#[test]
fn grpc_over_tls_negotiates_h2_and_is_served() {
    let cert = self_signed(&["127.0.0.1"]).unwrap();
    let served = Served::start(limits(), &cert);
    runtime()
        .block_on(tls_h2(&cert, Ipv4Addr::LOCALHOST, served.addr))
        .unwrap();
}

/// The SDK's gRPC-Web transport (ONLN-11) over TLS, checked against the service's certificate:
/// a call with no token reaches the service and is refused as unauthenticated.
#[test]
fn grpc_web_over_tls_reaches_the_service() {
    let cert = self_signed(&["127.0.0.1"]).unwrap();
    let served = Served::start(limits(), &cert);
    let endpoint = GrpcWebEndpoint::tls(
        "127.0.0.1",
        served.addr.port(),
        TlsRoots::Pem(cert.cert_pem.clone().into_bytes()),
    );
    let (mut front, mut driver, mut connector) = grpc_web(endpoint).unwrap();
    let give_up = Instant::now() + Duration::from_secs(20);
    let call = front
        .start(Method::GetProfile, None, Vec::new(), give_up)
        .unwrap();
    loop {
        connector.connect(Instant::now());
        driver.drive(Instant::now());
        match front.poll(call) {
            CallPoll::Pending => assert!(Instant::now() < give_up, "the call hung"),
            CallPoll::Ready(Err(OnlineError::Status { code, .. })) => {
                assert_eq!(code, StatusCode::Unauthenticated);
                break;
            }
            CallPoll::Ready(other) => panic!("{other:?}"),
        }
        thread::yield_now();
    }
}

#[test]
fn a_plain_client_on_the_tls_port_gets_no_http() {
    let cert = self_signed(&["127.0.0.1"]).unwrap();
    let served = Served::start(limits(), &cert);
    let mut tcp = TcpStream::connect(served.addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    tcp.write_all(b"POST /euc.online.v1.Accounts/GetProfile HTTP/1.1\r\nhost: x\r\n\r\n")
        .unwrap();
    let mut reply = Vec::new();
    let _ = tcp.read_to_end(&mut reply);
    assert!(!reply.starts_with(b"HTTP/"), "{reply:?}");
}

#[test]
fn a_plain_bind_off_loopback_and_a_cap_above_the_total_are_refused() {
    let rt = runtime();
    rt.block_on(async {
        let serve = |limits: ServeLimits, bind: &'static str| async move {
            let listener = tokio::net::TcpListener::bind(bind).await.unwrap();
            serve_grpc_with(
                listener,
                Arc::new(MemoryStore::new()),
                Arc::new(ManualClock::at_ms(START_MS)),
                Platforms::new(),
                limits,
                std::future::ready(()),
            )
            .await
        };
        let err = serve(limits(), "0.0.0.0:0").await.unwrap_err();
        assert!(matches!(err, ServeError::PlainNotLoopback(_)), "{err}");
        let over = ServeLimits {
            max_connections: 16,
            max_connections_per_source: 17,
            ..ServeLimits::default()
        };
        let err = serve(over, "127.0.0.1:0").await.unwrap_err();
        assert!(
            matches!(err, ServeError::PerSourceOverTotal { .. }),
            "{err}"
        );
    });
}

/// C10: one source holds at most its cap, counted exactly: another source is served while it
/// is full, and a slot comes back when one of its connections closes.
#[test]
fn the_per_source_cap_counts_exactly_and_gives_slots_back() {
    let cert = self_signed(&["127.0.0.1"]).unwrap();
    let served = Served::start(
        ServeLimits {
            max_connections: 16,
            max_connections_per_source: 2,
            ..ServeLimits::default()
        },
        &cert,
    );
    let one = Ipv4Addr::new(127, 0, 0, 1);
    let two = Ipv4Addr::new(127, 0, 0, 2);
    let rt = runtime();
    // Two raw connections hold the source's two slots (a handshake under way counts).
    let held: Vec<TcpStream> = (0..2).map(|_| tcp_from(one, served.addr)).collect();
    let mut third = tcp_from(one, served.addr);
    assert!(
        closed_within(&mut third, Duration::from_secs(2)),
        "a third from one source is closed"
    );
    rt.block_on(tls_h2(&cert, two, served.addr))
        .expect("another source is served while the first is full");
    drop(held);
    let give_up = Instant::now() + Duration::from_secs(5);
    loop {
        match rt.block_on(tls_h2(&cert, one, served.addr)) {
            Ok(()) => break,
            Err(err) => assert!(Instant::now() < give_up, "no slot came back: {err}"),
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// C9: a handshake that never starts is closed at the deadline, and accept keeps serving others
/// meanwhile. On a paused clock: open one tick before the deadline, closed one tick after it.
#[test]
fn a_stalled_handshake_is_closed_at_the_deadline_while_others_are_served() {
    let cert = self_signed(&["127.0.0.1"]).unwrap();
    let deadline = Duration::from_millis(600);
    on_paused_clock(|| async move {
        let addr = serve_paused(
            ServeLimits {
                tls_handshake_timeout: deadline,
                ..limits()
            },
            &cert,
        )
        .await;
        let stalled = connect_from(addr, Ipv4Addr::LOCALHOST).await;
        // Accepted in order, so the stalled connection's deadline is running once this is served.
        tls_h2(&cert, Ipv4Addr::new(127, 0, 0, 3), addr)
            .await
            .expect("served while a handshake stalls");
        settle().await;
        assert!(!is_closed(&stalled), "closed with no time gone by");
        advance(deadline - MS).await;
        assert!(!is_closed(&stalled), "closed before the deadline");
        advance(2 * MS).await;
        wait_for("not closed at the deadline", || {
            is_closed(&stalled).then_some(())
        })
        .await;
    });
}

/// The pending-handshake cap: past it a connection is closed before any TLS byte is read.
#[test]
fn the_pending_handshake_cap_is_enforced() {
    let cert = self_signed(&["127.0.0.1"]).unwrap();
    let limits = ServeLimits {
        max_connections: 4,
        max_connections_per_source: 1,
        tls_handshake_timeout: Duration::from_secs(10),
        ..ServeLimits::default()
    };
    assert_eq!(pending_handshakes(&limits), 2);
    on_paused_clock(|| async move {
        let addr = serve_paused(limits, &cert).await;
        // The paused clock does not move, so neither held handshake can time out. The server
        // accepts in order, so both hold a pending slot before it reaches the third.
        let mut held = Vec::new();
        for d in [1u8, 2] {
            held.push(connect_from(addr, Ipv4Addr::new(127, 0, 0, d)).await);
        }
        let third = connect_from(addr, Ipv4Addr::new(127, 0, 0, 3)).await;
        wait_for("not closed over the pending cap", || {
            is_closed(&third).then_some(())
        })
        .await;
        settle().await;
        for tcp in &held {
            assert!(!is_closed(tcp), "a held handshake under the cap was closed");
        }
    });
}

/// Starts the TLS listener on the current (paused) runtime and gives its address.
async fn serve_paused(limits: ServeLimits, cert: &SelfSigned) -> SocketAddr {
    let tls = AsyncTlsServer::from_pem(
        cert.cert_pem.as_bytes(),
        cert.key_pem.as_bytes(),
        euc_online_svc::tls::ALPN,
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        serve_grpc_tls(
            listener,
            Arc::new(MemoryStore::new()),
            Arc::new(ManualClock::at_ms(START_MS)),
            Platforms::new(),
            limits,
            tls,
            std::future::pending::<()>(),
        )
        .await
        .unwrap();
    });
    addr
}

/// Stops a hung test; never a measure of the service's timing.
const HANG: Duration = Duration::from_secs(10);
/// Turns of the runtime that let the server act at one instant of the paused clock.
const SETTLE: usize = 64;
/// One tick of the timer wheel.
const MS: Duration = Duration::from_millis(1);

/// Runs `test` on a current-thread runtime whose clock moves only by [`advance`].
fn on_paused_clock<F: Future<Output = ()>>(test: impl FnOnce() -> F) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap();
    rt.block_on(async {
        let _held = HoldClock::new();
        test().await;
    });
}

/// A blocking task that runs until this is dropped. While one runs, a current-thread runtime
/// does not move its paused clock on by itself.
struct HoldClock(#[allow(dead_code)] mpsc::Sender<()>);

impl HoldClock {
    fn new() -> Self {
        let (release, released) = mpsc::channel::<()>();
        drop(tokio::task::spawn_blocking(move || {
            let _ = released.recv();
        }));
        Self(release)
    }
}

/// Yields to the runtime until `ready` gives a value. The real-time bound only stops a hang.
async fn wait_for<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let give_up = Instant::now() + HANG;
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < give_up, "{what}");
        tokio::task::yield_now().await;
    }
}

/// Gives the server [`SETTLE`] turns at this instant of the paused clock.
async fn settle() {
    for _ in 0..SETTLE {
        tokio::task::yield_now().await;
    }
}

/// Moves the paused clock on by `by`, then lets the server act on it.
async fn advance(by: Duration) {
    tokio::time::advance(by).await;
    settle().await;
}

/// A non-blocking connection to `addr` from the loopback address `from`.
async fn connect_from(addr: SocketAddr, from: Ipv4Addr) -> TcpStream {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind(SocketAddr::new(IpAddr::V4(from), 0)).unwrap();
    let tcp = socket.connect(addr).await.unwrap().into_std().unwrap();
    tcp.set_nonblocking(true).unwrap();
    tcp
}

/// Whether the server has closed `tcp`, reading and dropping what has arrived, without waiting.
fn is_closed(mut tcp: &TcpStream) -> bool {
    let mut buf = [0u8; 4096];
    loop {
        match tcp.read(&mut buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => return false,
            Err(err)
                if matches!(
                    err.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                ) =>
            {
                return true
            }
            Err(err) => panic!("{err}"),
        }
    }
}

#[test]
fn pending_handshakes_is_half_the_total_never_below_the_per_source_cap() {
    let at = |max, per| {
        pending_handshakes(&ServeLimits {
            max_connections: max,
            max_connections_per_source: per,
            ..ServeLimits::default()
        })
    };
    assert_eq!(at(1024, 256), 512);
    assert_eq!(at(1024, 700), 700);
    assert_eq!(at(16, 1), 8);
}

/// C8: the health port may stay plain on any address because it serves `/healthz` and nothing
/// else: no gRPC route answers there.
#[test]
fn the_health_port_serves_only_healthz() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = mpsc::channel::<()>();
    let thread = thread::spawn(move || {
        runtime().block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            euc_online_svc::serve_health(listener, false, async move {
                let _ = tokio::task::spawn_blocking(move || stopped.recv()).await;
            })
            .await
            .unwrap();
        });
    });
    let get = |path: &str, method: &str| -> String {
        let mut tcp = TcpStream::connect(addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(
            tcp,
            "{method} {path} HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: 0\r\n\r\n"
        )
        .unwrap();
        let mut reply = String::new();
        let _ = tcp.read_to_string(&mut reply);
        reply
    };
    let ok = get("/healthz", "GET");
    assert!(ok.starts_with("HTTP/1.1 200") && ok.ends_with("ok"), "{ok}");
    for path in [
        "/",
        "/metrics",
        "/euc.online.v1.Accounts/Login",
        "/euc.online.v1.Sessions/JoinSession",
    ] {
        for method in ["GET", "POST"] {
            let reply = get(path, method);
            assert!(
                reply.starts_with("HTTP/1.1 404"),
                "{method} {path}: {reply}"
            );
        }
    }
    drop(stop);
    thread.join().unwrap();
}
