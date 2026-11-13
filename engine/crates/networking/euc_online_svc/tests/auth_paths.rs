//! Authentication fails closed on the real stack, whatever the request path says (#296 review
//! N5, #302 review R1). Raw HTTP/1.1 gRPC-Web requests over `TcpStream`, below the SDK, which
//! can only send the methods' own paths. Two bodies tell "decoded" from "refused first": a
//! frame with the compressed flag and no `grpc-encoding` (a decode attempt answers `Internal`)
//! and a frame declaring 1 GiB (a framing read answers `OutOfRange`). Runs in the default test
//! step: no dev key, the token comes from the store.
#![allow(clippy::disallowed_methods)]

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use common::START_MS;
use euc_online::wire::accounts::{GET_PROFILE, LOGIN};
use euc_online_svc::store::AccountStore;
use euc_online_svc::{serve_grpc, ManualClock, MemoryStore, PlatformIdentity, Platforms};

/// A compressed frame with no `grpc-encoding`: anything that decodes it answers 13.
const COMPRESSED: [u8; 5] = [1, 0, 0, 0, 0];
/// A frame that declares 1 GiB: anything that reads its framing answers 11.
const HUGE: [u8; 5] = [0, 0x40, 0, 0, 0];

/// Request targets that are not exactly `Login`. Each must be refused (16) or unrouted (12)
/// without a token, before anything decodes its body. This list must keep passing when a
/// service is added to the server (ONLN-03 on), whatever the open check becomes.
const NOT_LOGIN: &[&str] = &[
    "/euc.online.v1.Accounts/GetProfile",
    "/euc.online.v1.Accounts/GetProfile/",
    "/euc.online.v1.Accounts/getprofile",
    "/euc.online.v1.Accounts/Login/",
    "/euc.online.v1.Accounts/login",
    "/euc.online.v1.Accounts/%4Cogin",
    "/euc.online.v1.Accounts//Login",
    "/euc.online.v1.Accounts//GetProfile",
    "/euc.online.v1.Accounts/./GetProfile",
    "/euc.online.v1.Accounts/Login/../GetProfile",
    "/euc.online.v1.Accounts/Login;x",
    "/euc.online.v1.Accounts/Nope",
    "/euc.online.v1.Accounts/GetProfile?/euc.online.v1.Accounts/Login",
    "http://127.0.0.1/euc.online.v1.Accounts/GetProfile",
    "/euc.online.v1.accounts/GetProfile",
    "/euc.online.v1.Accounts%2FLogin",
    "//euc.online.v1.Accounts/Login",
    "/euc.online.v1.Accounts",
    "/euc.online.v1.Accounts/",
    "/euc.online.v1.Parties/CreateParty",
    "/euc.online.v1.Ledger/Append",
    "/euc.online.v1.Sessions/CreatePrivateSession",
    "/euc.online.v1.Regions/ListRegions",
    "/euc.online.v1.Regions/ListRegions/",
    "/euc.online.v1.Regions/listregions",
];

/// The services on loopback until the value is dropped, with the store kept for tokens.
struct Served {
    addr: SocketAddr,
    store: Arc<MemoryStore>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Served {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let store = Arc::new(MemoryStore::new());
        let served = store.clone();
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            common::runtime().block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let shutdown = async move {
                    let _ = tokio::task::spawn_blocking(move || stopped.recv()).await;
                };
                serve_grpc(
                    listener,
                    served,
                    Arc::new(ManualClock::at_ms(START_MS)),
                    Platforms::new(),
                    shutdown,
                )
                .await
                .unwrap();
            });
        });
        Self {
            addr,
            store,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    fn token(&self) -> String {
        let login = self
            .store
            .login(
                &PlatformIdentity {
                    platform: "dev".into(),
                    platform_account: "paths".into(),
                },
                START_MS / 1000,
            )
            .unwrap();
        login
            .auth_token
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Sends one raw request and returns the first `grpc-status` in the reply (headers of a
    /// trailers-only reply, or the trailer frame).
    fn status(&self, target: &str, token: Option<&str>, body: &[u8]) -> u32 {
        let mut stream = TcpStream::connect(self.addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let auth = token
            .map(|t| format!("authorization: Bearer {t}\r\n"))
            .unwrap_or_default();
        let head = format!(
            "POST {target} HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-type: application/grpc-web+proto\r\nconnection: close\r\ncontent-length: {}\r\n{auth}\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut reply = Vec::new();
        let _ = stream.read_to_end(&mut reply);
        let text = String::from_utf8_lossy(&reply).to_ascii_lowercase();
        let at = text
            .find("grpc-status:")
            .unwrap_or_else(|| panic!("{target}: no grpc-status in {text:?}"));
        text[at + "grpc-status:".len()..]
            .trim_start()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap()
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

#[test]
fn only_the_exact_login_path_is_open() {
    let served = Served::start();
    for target in NOT_LOGIN {
        for body in [&COMPRESSED, &HUGE] {
            let status = served.status(target, None, body);
            assert!(
                status == 16 || status == 12,
                "{target} with {body:?} answered {status}"
            );
        }
    }
}

#[test]
fn the_discriminating_bodies_do_discriminate() {
    let served = Served::start();
    assert_eq!(served.status(LOGIN, None, &COMPRESSED), 13);
    assert_eq!(served.status(LOGIN, None, &HUGE), 11);
    let token = served.token();
    assert_eq!(served.status(GET_PROFILE, Some(&token), &HUGE), 11);
    assert_eq!(served.status(GET_PROFILE, None, &HUGE), 16);
}
