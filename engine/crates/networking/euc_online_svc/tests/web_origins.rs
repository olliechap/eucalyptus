//! The services' CORS rules on the real stack (ONLN-26): raw HTTP/1.1 requests over
//! `TcpStream`, as a browser sends them, to the services on loopback. A preflight from a listed
//! origin is allowed; any other is refused with no CORS header; a call from a listed origin is
//! served and its reply exposes its status; a call from another origin is refused before the
//! authenticator; a call without `origin` (the native SDK) is served as before; and with no
//! origins listed, the default, browser access is off.
#![allow(clippy::disallowed_methods)]

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use common::START_MS;
use euc_online::wire::accounts::GET_PROFILE;
use euc_online_svc::{
    serve_grpc_with, ManualClock, MemoryStore, Platforms, ServeLimits, WebOrigins,
};

const GAME: &str = "https://game.example.com";

/// The services on loopback until the value is dropped.
struct Served {
    addr: SocketAddr,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Served {
    fn start(origins: WebOrigins) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            common::runtime().block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let shutdown = async move {
                    let _ = tokio::task::spawn_blocking(move || stopped.recv()).await;
                };
                let limits = ServeLimits {
                    web_origins: origins,
                    ..ServeLimits::default()
                };
                serve_grpc_with(
                    listener,
                    Arc::new(MemoryStore::new()),
                    Arc::new(ManualClock::at_ms(START_MS)),
                    Platforms::new(),
                    limits,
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

    /// Sends one raw request and returns the reply's head, lowercased.
    fn send(&self, head: &str, body: &[u8]) -> String {
        let mut stream = TcpStream::connect(self.addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut reply = Vec::new();
        let _ = stream.read_to_end(&mut reply);
        String::from_utf8_lossy(&reply).to_ascii_lowercase()
    }

    fn preflight(&self, origin: &str, method: &str) -> String {
        self.send(
            &format!(
                "OPTIONS {GET_PROFILE} HTTP/1.1\r\nhost: 127.0.0.1\r\norigin: {origin}\r\n\
                 access-control-request-method: {method}\r\n\
                 access-control-request-headers: content-type, grpc-timeout, x-grpc-web, authorization\r\n\
                 connection: close\r\n\r\n"
            ),
            b"",
        )
    }

    /// A `GetProfile` with no token: the authenticator answers 16 when the call reaches it.
    fn call(&self, origin: Option<&str>) -> String {
        let origin = origin
            .map(|o| format!("origin: {o}\r\n"))
            .unwrap_or_default();
        let body = [0u8, 0, 0, 0, 0];
        self.send(
            &format!(
                "POST {GET_PROFILE} HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-type: application/grpc-web+proto\r\n\
                 x-grpc-web: 1\r\n{origin}connection: close\r\ncontent-length: {}\r\n\r\n",
                body.len()
            ),
            &body,
        )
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

fn status_line(reply: &str) -> &str {
    reply.lines().next().unwrap_or_default()
}

fn grpc_status(reply: &str) -> u32 {
    let at = reply
        .find("grpc-status:")
        .unwrap_or_else(|| panic!("no grpc-status in {reply:?}"));
    reply[at + "grpc-status:".len()..]
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

#[test]
fn a_listed_origin_passes_its_preflight_and_reads_its_status() {
    let served = Served::start(WebOrigins::parse(GAME).unwrap());

    let ok = served.preflight(GAME, "POST");
    assert!(status_line(&ok).starts_with("http/1.1 204"), "{ok}");
    assert!(
        ok.contains(&format!("access-control-allow-origin: {GAME}\r\n")),
        "{ok}"
    );
    assert!(
        ok.contains("access-control-allow-methods: post\r\n"),
        "{ok}"
    );
    assert!(
        ok.contains("access-control-allow-headers: content-type, x-grpc-web, grpc-timeout, authorization, x-user-agent\r\n"),
        "{ok}"
    );
    assert!(!ok.contains("access-control-allow-credentials"), "{ok}");

    let call = served.call(Some(GAME));
    assert_eq!(grpc_status(&call), 16, "reached the authenticator: {call}");
    assert!(
        call.contains(&format!("access-control-allow-origin: {GAME}\r\n")),
        "{call}"
    );
    assert!(
        call.contains("access-control-expose-headers: grpc-status, grpc-message\r\n"),
        "{call}"
    );

    let native = served.call(None);
    assert_eq!(grpc_status(&native), 16, "{native}");
    assert!(!native.contains("access-control-"), "{native}");
}

#[test]
fn any_other_origin_is_refused_before_the_services() {
    let served = Served::start(WebOrigins::parse(GAME).unwrap());
    for (origin, method) in [
        ("https://evil.example.com", "POST"),
        ("https://game.example.com.evil.test", "POST"),
        ("null", "POST"),
        (GAME, "GET"),
    ] {
        let refused = served.preflight(origin, method);
        assert!(
            status_line(&refused).starts_with("http/1.1 403"),
            "{origin}: {refused}"
        );
        assert!(!refused.contains("access-control-"), "{origin}: {refused}");
    }
    let call = served.call(Some("https://evil.example.com"));
    assert_eq!(
        grpc_status(&call),
        7,
        "refused before the authenticator: {call}"
    );
    assert!(!call.contains("access-control-"), "{call}");
}

#[test]
fn with_no_origins_listed_browser_access_is_off() {
    let served = Served::start(WebOrigins::none());
    let refused = served.preflight(GAME, "POST");
    assert!(
        status_line(&refused).starts_with("http/1.1 403"),
        "{refused}"
    );
    assert_eq!(grpc_status(&served.call(Some(GAME))), 7);
    assert_eq!(grpc_status(&served.call(None)), 16);
}
