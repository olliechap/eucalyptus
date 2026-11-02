//! The gRPC-Web transport against scripted HTTP/1.1 servers on loopback (ONLN-11). Each server
//! is a `std::net::TcpListener` on a test-owned thread; steps are ordered with channels. There
//! is no tokio, no sleep, no network beyond loopback, and no assertion on elapsed time.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use euc_online::{
    grpc_web, grpc_web_with_resolver, CallId, CallPoll, GrpcWebConnector, GrpcWebDriver,
    GrpcWebEndpoint, GrpcWebTransport, Method, OnlineError, OnlineTransport, StatusCode,
    MAX_QUEUED_CALLS,
};

fn now() -> Instant {
    Instant::now()
}

fn frame(flag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![flag];
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// A tonic-web style reply: chunked, a data frame, then the trailer frame.
fn ok_reply(message: &[u8]) -> Vec<u8> {
    let mut body = frame(0, message);
    body.extend(frame(0x80, b"grpc-status:0\r\n"));
    let mut out = b"HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web+proto\r\ntransfer-encoding: chunked\r\n\r\n".to_vec();
    out.extend_from_slice(format!("{:x}\r\n", body.len()).as_bytes());
    out.extend_from_slice(&body);
    out.extend_from_slice(b"\r\n0\r\n\r\n");
    out
}

/// Reads one request: its head as text and its body.
fn read_request(stream: &mut impl Read) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8(buf).ok()?;
    let length: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))?
        .trim()
        .parse()
        .ok()?;
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).ok()?;
    Some((head, body))
}

/// A plain loopback server running `script` on each accepted connection, in order.
fn server(scripts: Vec<Box<dyn FnOnce(TcpStream) + Send>>) -> (SocketAddr, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        for script in scripts {
            let (stream, _) = listener.accept().unwrap();
            script(stream);
        }
    });
    (addr, handle)
}

fn plain(addr: SocketAddr) -> (GrpcWebTransport, GrpcWebDriver, GrpcWebConnector) {
    grpc_web(GrpcWebEndpoint::plain_loopback("127.0.0.1", addr.port())).unwrap()
}

/// Runs the connector and the driver on this thread until the call is ready, or `limit`.
fn run(
    front: &mut GrpcWebTransport,
    driver: &mut GrpcWebDriver,
    connector: &mut GrpcWebConnector,
    call: CallId,
    limit: Duration,
) -> Result<Vec<u8>, OnlineError> {
    let end = now() + limit;
    loop {
        connector.connect(now());
        driver.drive(now());
        if let CallPoll::Ready(result) = front.poll(call) {
            return result;
        }
        assert!(now() < end, "the call did not finish");
        thread::yield_now();
    }
}

fn start(front: &mut GrpcWebTransport, auth: Option<&[u8]>, message: &[u8]) -> CallId {
    front
        .start(
            Method::Login,
            auth,
            message.to_vec(),
            now() + Duration::from_secs(10),
        )
        .unwrap()
}

#[test]
fn a_reply_in_one_frame_split_across_reads_and_chunks() {
    let (tx, rx) = mpsc::channel();
    let (addr, server) = server(vec![Box::new(move |mut s| {
        let (head, body) = read_request(&mut s).unwrap();
        tx.send((head, body)).unwrap();
        let reply = ok_reply(b"\x0a\x03abc");
        // Split across writes, with nodelay so the client sees separate reads.
        s.set_nodelay(true).unwrap();
        for piece in reply.chunks(7) {
            s.write_all(piece).unwrap();
            s.flush().unwrap();
        }
        let _ = read_request(&mut s);
    })]);
    let (mut front, mut driver, mut connector) = plain(addr);
    let call = start(&mut front, Some(&[0xab, 0xcd]), b"hello");
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        call,
        Duration::from_secs(10),
    );
    assert_eq!(got, Ok(b"\x0a\x03abc".to_vec()));
    let (head, body) = rx.recv().unwrap();
    assert!(head.starts_with("POST /euc.online.v1.Accounts/Login HTTP/1.1\r\n"));
    assert!(head.contains(&format!("host: 127.0.0.1:{}\r\n", addr.port())));
    assert!(head.contains("authorization: Bearer abcd\r\n"));
    assert!(head.contains("grpc-timeout: "));
    assert_eq!(body, frame(0, b"hello"));
    drop(front);
    driver.drive(now());
    server.join().unwrap();
}

#[test]
fn keep_alive_reuses_one_connection_and_close_ends_it() {
    let (addr, server) = server(vec![
        Box::new(|mut s| {
            for message in [&b"one"[..], b"two"] {
                read_request(&mut s).unwrap();
                s.write_all(&ok_reply(message)).unwrap();
            }
            // The third reply says connection: close.
            read_request(&mut s).unwrap();
            let mut reply = ok_reply(b"three");
            let at = reply.windows(2).position(|w| w == b"\r\n").unwrap() + 2;
            reply.splice(at..at, b"connection: close\r\n".iter().copied());
            s.write_all(&reply).unwrap();
        }),
        Box::new(|mut s| {
            read_request(&mut s).unwrap();
            s.write_all(&ok_reply(b"four")).unwrap();
            let _ = read_request(&mut s);
        }),
    ]);
    let (mut front, mut driver, mut connector) = plain(addr);
    for want in [&b"one"[..], b"two", b"three", b"four"] {
        let call = start(&mut front, None, b"x");
        let got = run(
            &mut front,
            &mut driver,
            &mut connector,
            call,
            Duration::from_secs(10),
        );
        assert_eq!(got, Ok(want.to_vec()));
    }
    drop(front);
    driver.drive(now());
    server.join().unwrap();
}

#[test]
fn stale_idle_connection_is_replaced() {
    let (closed_tx, closed_rx) = mpsc::channel();
    let (addr, server) = server(vec![
        Box::new(move |mut s| {
            read_request(&mut s).unwrap();
            s.write_all(&ok_reply(b"first")).unwrap();
            // The server closes the idle connection.
            drop(s);
            closed_tx.send(()).unwrap();
        }),
        Box::new(|mut s| {
            read_request(&mut s).unwrap();
            s.write_all(&ok_reply(b"second")).unwrap();
            let _ = read_request(&mut s);
        }),
    ]);
    let (mut front, mut driver, mut connector) = plain(addr);
    let call = start(&mut front, None, b"x");
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        call,
        Duration::from_secs(10),
    );
    assert_eq!(got, Ok(b"first".to_vec()));
    closed_rx.recv().unwrap();
    // The next call succeeds on a new connection, with no failure.
    let call = start(&mut front, None, b"x");
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        call,
        Duration::from_secs(10),
    );
    assert_eq!(got, Ok(b"second".to_vec()));
    drop(front);
    driver.drive(now());
    server.join().unwrap();
}

#[test]
fn cancel_in_flight_closes_the_connection() {
    let (got_tx, got_rx) = mpsc::channel();
    let (eof_tx, eof_rx) = mpsc::channel();
    let (addr, server) = server(vec![Box::new(move |mut s| {
        read_request(&mut s).unwrap();
        got_tx.send(()).unwrap();
        // The client closes: the read sees the end.
        let mut rest = Vec::new();
        let _ = s.read_to_end(&mut rest);
        eof_tx.send(()).unwrap();
    })]);
    let (mut front, mut driver, mut connector) = plain(addr);
    let call = start(&mut front, None, b"x");
    while got_rx.try_recv().is_err() {
        connector.connect(now());
        driver.drive(now());
        thread::yield_now();
    }
    front.cancel(call);
    driver.drive(now());
    eof_rx.recv().unwrap();
    assert_eq!(
        front.poll(call),
        CallPoll::Ready(Err(OnlineError::Cancelled))
    );
    assert!(!front.wants_drive());
    server.join().unwrap();
}

#[test]
fn queued_call_past_its_deadline_is_never_sent() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (mut front, mut driver, mut connector) = plain(addr);
    let t0 = now();
    let call = front
        .start(
            Method::Login,
            None,
            b"x".to_vec(),
            t0 + Duration::from_millis(1),
        )
        .unwrap();
    // The driver runs only after the deadline: the call is forgotten, nothing connects.
    driver.drive(t0 + Duration::from_secs(1));
    assert!(!front.wants_connect());
    assert!(!connector.connect(t0 + Duration::from_secs(1)));
    assert_eq!(
        front.poll(call),
        CallPoll::Ready(Err(OnlineError::Cancelled))
    );
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err(), "nothing connected");
}

#[test]
fn a_reply_that_arrived_in_time_survives_a_late_poll() {
    let (addr, server) = server(vec![Box::new(|mut s| {
        read_request(&mut s).unwrap();
        s.write_all(&ok_reply(b"kept")).unwrap();
        let _ = read_request(&mut s);
    })]);
    let (mut front, mut driver, mut connector) = plain(addr);
    let deadline = now() + Duration::from_secs(10);
    let call = front
        .start(Method::Login, None, b"x".to_vec(), deadline)
        .unwrap();
    // Drive until the reply is in, without polling.
    while !front.is_ready(call) {
        assert!(now() < deadline, "no reply");
        connector.connect(now());
        driver.drive(now());
        thread::yield_now();
    }
    // A drive past the deadline, inside the linger, keeps it; past the linger, it is gone.
    driver.drive(deadline + Duration::from_secs(1));
    assert_eq!(front.poll(call), CallPoll::Ready(Ok(b"kept".to_vec())));
    let again = start(&mut front, None, b"y");
    let late = now() + Duration::from_secs(10) + euc_online::REPLY_LINGER + Duration::from_secs(1);
    driver.drive(late);
    assert_eq!(
        front.poll(again),
        CallPoll::Ready(Err(OnlineError::Cancelled))
    );
    drop(front);
    driver.drive(now());
    server.join().unwrap();
}

#[test]
fn http_status_without_grpc_status_maps() {
    let (addr, server) = server(vec![Box::new(|mut s| {
        read_request(&mut s).unwrap();
        s.write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 4\r\n\r\nbusy")
            .unwrap();
        let _ = read_request(&mut s);
    })]);
    let (mut front, mut driver, mut connector) = plain(addr);
    let call = start(&mut front, None, b"x");
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        call,
        Duration::from_secs(10),
    );
    assert_eq!(
        got,
        Err(OnlineError::Status {
            code: StatusCode::Unavailable,
            message: "HTTP 503".into()
        })
    );
    drop(front);
    driver.drive(now());
    server.join().unwrap();
}

#[test]
fn limits_at_start() {
    let (mut front, _driver, _connector) =
        grpc_web(GrpcWebEndpoint::plain_loopback("localhost", 9)).unwrap();
    let deadline = now() + Duration::from_secs(10);
    let too_big = vec![0u8; euc_online::grpc_web::MAX_MESSAGE_BYTES + 1];
    assert!(matches!(
        front.start(Method::Login, None, too_big, deadline),
        Err(OnlineError::Transport(_))
    ));
    let long_token = vec![1u8; euc_online::grpc_web::MAX_AUTH_BYTES + 1];
    assert!(matches!(
        front.start(Method::Login, Some(&long_token), Vec::new(), deadline),
        Err(OnlineError::Transport(_))
    ));
    for _ in 0..MAX_QUEUED_CALLS {
        front
            .start(Method::Login, None, Vec::new(), deadline)
            .unwrap();
    }
    assert!(matches!(
        front.start(Method::Login, None, Vec::new(), deadline),
        Err(OnlineError::Transport(_))
    ));
}

#[test]
fn the_token_never_appears_in_a_debug_or_an_error() {
    let canary = b"\xc4\x4a\x12\x77canary-token";
    let (mut front, driver, connector) =
        grpc_web(GrpcWebEndpoint::plain_loopback("127.0.0.1", 9)).unwrap();
    let call = start(&mut front, Some(canary), b"x");
    for text in [
        format!("{front:?}"),
        format!("{driver:?}"),
        format!("{connector:?}"),
        format!("{:?}", front.poll(call)),
    ] {
        assert!(!text.contains("canary"), "{text}");
        assert!(!text.contains("c44a1277"), "{text}");
    }
}

// ---- TLS ---------------------------------------------------------------------------------

struct TlsFixture {
    server: euc_tls::TlsServer,
    roots: euc_tls::TlsRoots,
}

fn tls_fixture() -> TlsFixture {
    let cert = euc_tls::self_signed(&["localhost"]).unwrap();
    TlsFixture {
        server: euc_tls::TlsServer::from_pem(cert.cert_pem.as_bytes(), cert.key_pem.as_bytes())
            .unwrap(),
        roots: euc_tls::TlsRoots::Pem(cert.cert_pem.into_bytes()),
    }
}

fn tls_front(
    addr: SocketAddr,
    roots: euc_tls::TlsRoots,
) -> (GrpcWebTransport, GrpcWebDriver, GrpcWebConnector) {
    grpc_web_with_resolver(
        GrpcWebEndpoint::tls("localhost", addr.port(), roots),
        Box::new(move |_, _| Ok(vec![addr])),
    )
    .unwrap()
}

#[test]
fn large_request_over_tls() {
    let fixture = tls_fixture();
    let tls = fixture.server.clone();
    let (addr, server) = server(vec![Box::new(move |s| {
        let mut s = tls.accept(s).unwrap();
        let (_, body) = read_request(&mut s).unwrap();
        // A 1 MiB request: rustls takes it in partial writes and the flush loop.
        assert_eq!(body.len(), 5 + 1024 * 1024);
        assert!(body[5..].iter().all(|&b| b == 0x5a));
        s.write_all(&ok_reply(b"big ok")).unwrap();
        s.flush().unwrap();
        let _ = read_request(&mut s);
    })]);
    let (mut front, mut driver, mut connector) = tls_front(addr, fixture.roots);
    let call = start(&mut front, None, &vec![0x5a; 1024 * 1024]);
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        call,
        Duration::from_secs(20),
    );
    assert_eq!(got, Ok(b"big ok".to_vec()));
    drop(front);
    driver.drive(now());
    server.join().unwrap();
}

#[test]
fn truncation_without_close_notify_is_an_error() {
    let fixture = tls_fixture();
    let tls = fixture.server.clone();
    let (addr, server) = server(vec![Box::new(move |s| {
        let mut s = tls.accept(s).unwrap();
        read_request(&mut s).unwrap();
        // A close-delimited reply, then TCP closes with no close_notify.
        let mut reply = b"HTTP/1.1 200 OK\r\ncontent-type: application/grpc-web\r\n\r\n".to_vec();
        reply.extend(frame(0, b"x"));
        reply.extend(frame(0x80, b"grpc-status:0\r\n"));
        s.write_all(&reply).unwrap();
        s.flush().unwrap();
        s.tcp().shutdown(std::net::Shutdown::Both).unwrap();
    })]);
    let (mut front, mut driver, mut connector) = tls_front(addr, fixture.roots);
    let call = start(&mut front, None, b"x");
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        call,
        Duration::from_secs(10),
    );
    assert_eq!(
        got,
        Err(OnlineError::Transport(
            "the connection closed mid-response".into()
        ))
    );
    server.join().unwrap();
}

#[test]
fn a_certificate_for_another_name_fails_in_the_connector() {
    let fixture = tls_fixture();
    let other = tls_fixture();
    let tls = fixture.server.clone();
    let (addr, server) = server(vec![Box::new(move |s| {
        let _ = tls.accept(s);
    })]);
    // The client trusts another certificate.
    let (mut front, mut driver, mut connector) = tls_front(addr, other.roots);
    let call = start(&mut front, None, b"x");
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        call,
        Duration::from_secs(10),
    );
    assert!(
        matches!(&got, Err(OnlineError::Transport(text)) if text.starts_with("tls: ")),
        "{got:?}"
    );
    server.join().unwrap();
}

#[test]
fn deadline_during_handshake() {
    // A listener that accepts and never speaks TLS.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        let (_s, _) = listener.accept().unwrap();
        let _ = done_rx.recv();
    });
    let fixture = tls_fixture();
    let (mut front, mut driver, mut connector) = tls_front(addr, fixture.roots);
    let call = front
        .start(
            Method::Login,
            None,
            b"x".to_vec(),
            now() + Duration::from_millis(300),
        )
        .unwrap();
    driver.drive(now());
    // The handshake times out at the deadline; the open fails.
    assert!(connector.connect(now()));
    driver.drive(now());
    match front.poll(call) {
        CallPoll::Ready(Err(OnlineError::Transport(text))) => assert!(text.starts_with("tls: ")),
        other => panic!("{other:?}"),
    }
    done_tx.send(()).unwrap();
    server.join().unwrap();
}

#[test]
fn slow_lookup_does_not_fail_later_calls() {
    // A slow lookup outlasts call A's deadline. Call B, started meanwhile with time to spare,
    // must not fail with A's open: it stays queued and completes on the next open.
    let fixture = tls_fixture();
    let tls = fixture.server.clone();
    let (addr, server) = server(vec![Box::new(move |s| {
        let mut s = tls.accept(s).unwrap();
        read_request(&mut s).unwrap();
        s.write_all(&ok_reply(b"b ok")).unwrap();
        s.flush().unwrap();
        let _ = read_request(&mut s);
    })]);
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let mut gate = Some((entered_tx, release_rx));
    let (mut front, mut driver, mut connector) = grpc_web_with_resolver(
        GrpcWebEndpoint::tls("localhost", addr.port(), fixture.roots),
        Box::new(move |_, _| {
            if let Some((entered, release)) = gate.take() {
                entered.send(()).unwrap();
                release.recv().unwrap();
            }
            Ok(vec![addr])
        }),
    )
    .unwrap();
    let a_deadline = now() + Duration::from_millis(200);
    let a = front
        .start(Method::Login, None, b"a".to_vec(), a_deadline)
        .unwrap();
    driver.drive(now());
    assert!(front.wants_connect());
    let connecting = thread::spawn(move || {
        connector.connect(now());
        connector
    });
    entered_rx.recv().unwrap();
    // A's deadline passes during the lookup and the driver forgets A.
    while now() <= a_deadline {
        thread::yield_now();
    }
    driver.drive(now());
    assert_eq!(front.poll(a), CallPoll::Ready(Err(OnlineError::Cancelled)));
    let b = start(&mut front, None, b"b");
    driver.drive(now());
    release_tx.send(()).unwrap();
    let mut connector = connecting.join().unwrap();
    driver.drive(now());
    assert!(
        matches!(front.poll(b), CallPoll::Pending),
        "B is still waiting"
    );
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        b,
        Duration::from_secs(10),
    );
    assert_eq!(got, Ok(b"b ok".to_vec()));
    drop(front);
    driver.drive(now());
    server.join().unwrap();
}

#[test]
fn front_never_waits_for_a_blocked_connector() {
    // One connection is open and serving; the connector then stalls on a handshake on
    // another thread, while start, poll and cancel return and drive completes a call.
    let fixture = tls_fixture();
    let tls = fixture.server.clone();
    let (accepted_tx, accepted_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        let mut s = tls.accept(s).unwrap();
        read_request(&mut s).unwrap();
        s.write_all(&ok_reply(b"first")).unwrap();
        s.flush().unwrap();
        // Call `a` arrives on the open connection and waits for its reply, so call `b`
        // needs an open; the second connection is accepted and its handshake stalls.
        read_request(&mut s).unwrap();
        let (_stalled, _) = listener.accept().unwrap();
        accepted_tx.send(()).unwrap();
        go_rx.recv().unwrap();
        s.write_all(&ok_reply(b"second")).unwrap();
        s.flush().unwrap();
        let _ = release_rx.recv();
        let _ = read_request(&mut s);
    });
    let (mut front, mut driver, mut connector) = tls_front(addr, fixture.roots);
    let call = start(&mut front, None, b"x");
    let got = run(
        &mut front,
        &mut driver,
        &mut connector,
        call,
        Duration::from_secs(10),
    );
    assert_eq!(got, Ok(b"first".to_vec()));
    // Two calls: one takes the idle connection, the other needs an open.
    let a = start(&mut front, None, b"a");
    let b = front
        .start(
            Method::Login,
            None,
            b"b".to_vec(),
            now() + Duration::from_secs(2),
        )
        .unwrap();
    driver.drive(now());
    assert!(front.wants_connect());
    let connecting = thread::spawn(move || {
        connector.connect(now());
        connector
    });
    accepted_rx.recv().unwrap();
    // The connector is in its handshake. The front answers at once.
    assert!(matches!(front.poll(b), CallPoll::Pending));
    let c = start(&mut front, None, b"c");
    front.cancel(c);
    go_tx.send(()).unwrap();
    let end = now() + Duration::from_secs(10);
    let got = loop {
        driver.drive(now());
        if let CallPoll::Ready(result) = front.poll(a) {
            break result;
        }
        assert!(now() < end);
        thread::yield_now();
    };
    assert_eq!(got, Ok(b"second".to_vec()));
    release_tx.send(()).unwrap();
    let _connector = connecting.join().unwrap();
    drop(front);
    driver.drive(now());
    server.join().unwrap();
}

#[test]
fn drives_on_background_jobs() {
    use euc_kernel::{JobDesc, JobSystem, TaskPriority};
    const IO_JOB: JobDesc = JobDesc {
        name: "test.online.io",
        priority: TaskPriority::Background,
        tag: euc_memory::MemTag::Untagged,
    };
    let (addr, server) = server(vec![Box::new(|mut s| {
        read_request(&mut s).unwrap();
        s.write_all(&ok_reply(b"from a job")).unwrap();
        let _ = read_request(&mut s);
    })]);
    let jobs = JobSystem::new(2);
    let (mut front, driver, connector) = plain(addr);
    let call = start(&mut front, None, b"x");
    // The owner pattern: at most one job of each kind; each hands its handle back.
    let mut driver = Some(driver);
    let mut connector = Some(connector);
    let (driver_tx, driver_rx) = mpsc::channel();
    let (connector_tx, connector_rx) = mpsc::channel();
    let mut driver_job = None;
    let mut connector_job = None;
    let end = now() + Duration::from_secs(10);
    let got = loop {
        if let Ok(d) = driver_rx.try_recv() {
            driver = Some(d);
            driver_job = None;
        }
        if let Ok(c) = connector_rx.try_recv() {
            connector = Some(c);
            connector_job = None;
        }
        if front.wants_drive()
            && driver_job.is_none()
            && let Some(mut d) = driver.take()
        {
            let tx = driver_tx.clone();
            driver_job = Some(jobs.spawn(IO_JOB, move || {
                d.drive(now());
                tx.send(d).unwrap();
            }));
        }
        if front.wants_connect()
            && connector_job.is_none()
            && let Some(mut c) = connector.take()
        {
            let tx = connector_tx.clone();
            connector_job = Some(jobs.spawn(IO_JOB, move || {
                c.connect(now());
                tx.send(c).unwrap();
            }));
        }
        if let CallPoll::Ready(result) = front.poll(call) {
            break result;
        }
        assert!(now() < end, "no reply");
        thread::yield_now();
    };
    assert_eq!(got, Ok(b"from a job".to_vec()));
    if let Some(job) = driver_job {
        job.wait();
    }
    if let Some(job) = connector_job {
        job.wait();
    }
    drop(front);
    let mut d = driver.or_else(|| driver_rx.try_recv().ok()).unwrap();
    d.drive(now());
    server.join().unwrap();
}
