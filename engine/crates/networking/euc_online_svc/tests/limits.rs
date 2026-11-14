//! ONLN-16: per-account read limits on `Parties`, `Social` and `Regions`, and the gRPC server's
//! connection limits (ONLN-02 review, N9).
#![allow(clippy::disallowed_methods)]

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use common::{as_caller, START_MS};
use euc_online::social::{READ_BURST, READ_REFILL_S};
use euc_online::{wire, AccountId};
use euc_online_svc::wire::parties_server::Parties;
use euc_online_svc::wire::social_server::Social;
use euc_online_svc::{
    serve_grpc_with, AccountStore, ManualClock, MemoryStore, PlatformIdentity, Platforms,
    ServeLimits, SocialService,
};
use tonic::Code;

fn account(store: &MemoryStore, name: &str) -> AccountId {
    store
        .login(
            &PlatformIdentity {
                platform: "dev".into(),
                platform_account: name.into(),
            },
            START_MS / 1000,
        )
        .unwrap()
        .profile
        .account
}

/// One read of each kind, in turn, so the bucket is shared by every read.
async fn read(service: &SocialService, caller: AccountId, i: u32) -> Result<(), tonic::Status> {
    match i % 4 {
        0 => service
            .get_party(as_caller(caller, wire::GetPartyRequest {}))
            .await
            .map(drop)
            .or_else(|s| {
                if s.code() == Code::NotFound {
                    Ok(())
                } else {
                    Err(s)
                }
            }),
        1 => service
            .list_invites(as_caller(caller, wire::ListInvitesRequest {}))
            .await
            .map(drop),
        2 => service
            .get_presence(as_caller(
                caller,
                wire::GetPresenceRequest { accounts: vec![] },
            ))
            .await
            .map(drop),
        _ => service
            .list_blocked(as_caller(caller, wire::ListBlockedRequest {}))
            .await
            .map(drop),
    }
}

#[test]
fn a_caller_over_the_read_limit_is_refused_while_another_is_served() {
    let store = Arc::new(MemoryStore::new());
    let clock = ManualClock::at_ms(START_MS);
    let service = SocialService::new(store.clone(), Arc::new(clock.clone()));
    let greedy = account(&store, "greedy");
    let other = account(&store, "other");
    let rt = common::runtime();
    rt.block_on(async {
        for i in 0..READ_BURST {
            read(&service, greedy, i).await.unwrap();
        }
        for i in 0..4 {
            let refused = read(&service, greedy, i).await.unwrap_err();
            assert_eq!(refused.code(), Code::ResourceExhausted, "read {i}");
            assert_eq!(refused.message(), "too many reads");
        }
        // Another account has its own bucket.
        for i in 0..4 {
            read(&service, other, i).await.unwrap();
        }
        // Writes are not reads: the greedy caller can still set its presence.
        service
            .set_presence(as_caller(
                greedy,
                wire::SetPresenceRequest {
                    presence: Some(wire::Presence {
                        state: wire::PresenceState::Online as i32,
                        joinable: false,
                        mode: 0,
                    }),
                },
            ))
            .await
            .unwrap();
        // A read a second comes back.
        clock.advance_s(READ_REFILL_S);
        read(&service, greedy, 0).await.unwrap();
        assert_eq!(
            read(&service, greedy, 1).await.unwrap_err().code(),
            Code::ResourceExhausted
        );
    });
}

/// `ListRegions` is a read too, charged to the same bucket as the social reads.
#[test]
fn list_regions_shares_the_read_bucket() {
    use euc_online::join::{JoinKey, JOIN_KEY_ID};
    use euc_online::{MintConfig, RegionId, SessionHost};
    use euc_online_svc::wire::regions_server::Regions;
    use euc_online_svc::RegionsService;

    let host = SessionHost::new(
        0x4555_435f_4f4e_4c4e,
        euc_transport::Key::derive("read limits", b"connect token"),
        JoinKey::from_bytes(JOIN_KEY_ID, [0x5a; 32]),
        SocketAddr::from(([127, 0, 0, 1], 40_000)),
        RegionId("local".into()),
        30,
        10,
    );
    let store = Arc::new(MemoryStore::new().with_sessions(host, MintConfig::default()));
    let clock = ManualClock::at_ms(START_MS);
    let social = SocialService::new(store.clone(), Arc::new(clock.clone()));
    let regions = RegionsService::new(store.clone(), Arc::new(clock.clone()));
    let caller = account(&store, "regions");
    let other = account(&store, "regions-other");
    let list = |who| {
        let regions = regions.clone();
        async move {
            regions
                .list_regions(as_caller(who, wire::ListRegionsRequest {}))
                .await
        }
    };
    common::runtime().block_on(async {
        for i in 0..READ_BURST - 1 {
            read(&social, caller, i).await.unwrap();
        }
        list(caller).await.unwrap();
        let refused = list(caller).await.unwrap_err();
        assert_eq!(refused.code(), Code::ResourceExhausted);
        assert_eq!(refused.message(), "too many reads");
        assert_eq!(
            read(&social, caller, 0).await.unwrap_err().code(),
            Code::ResourceExhausted
        );
        list(other).await.unwrap();
    });
}

/// The services on loopback with `limits`, until the value is dropped.
struct Served {
    addr: SocketAddr,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Served {
    fn start(limits: ServeLimits) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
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

    /// A connection that has sent one complete HTTP/1.1 request and read its reply's head,
    /// so the server has accepted and served it; with when it connected and when the reply's
    /// head arrived (its last activity: the rest of the reply was sent with it).
    fn open(&self) -> (TcpStream, Instant, Instant) {
        let connected = Instant::now();
        let mut tcp = TcpStream::connect(self.addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        tcp.write_all(PROBE).unwrap();
        let mut head = [0u8; 12];
        tcp.read_exact(&mut head).unwrap();
        let replied = Instant::now();
        assert_eq!(
            &head[..9],
            b"HTTP/1.1 ",
            "{}",
            String::from_utf8_lossy(&head)
        );
        drain(&mut tcp);
        (tcp, connected, replied)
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

/// A gRPC-Web call to an unknown path with no token: the authenticator answers it at once.
const PROBE: &[u8] = b"POST /x.Y/Z HTTP/1.1\r\nhost: localhost\r\ncontent-type: application/grpc-web+proto\r\ncontent-length: 0\r\n\r\n";

/// Reads what the server has sent so far, without waiting for more.
fn drain(tcp: &mut TcpStream) {
    tcp.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let mut buf = [0u8; 4096];
    while let Ok(n) = tcp.read(&mut buf) {
        if n == 0 {
            break;
        }
    }
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
}

/// Whether the server closed `tcp`: a read sees end of stream or a reset within `within`.
fn closed_within(tcp: &mut TcpStream, within: Duration) -> bool {
    tcp.set_read_timeout(Some(within)).unwrap();
    let mut buf = [0u8; 64];
    match tcp.read(&mut buf) {
        Ok(0) => true,
        Ok(_) => false,
        Err(err) => matches!(
            err.kind(),
            std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
        ),
    }
}

#[test]
fn more_connections_than_the_limit_are_refused() {
    let served = Served::start(ServeLimits {
        max_connections: 2,
        ..ServeLimits::default()
    });
    let (first, ..) = served.open();
    let (second, ..) = served.open();
    // The third is accepted by the kernel and closed by the server before it reads a byte.
    let mut third = TcpStream::connect(served.addr).unwrap();
    let _ = third.write_all(PROBE);
    assert!(closed_within(&mut third, Duration::from_secs(5)));
    // A slot comes back when a connection closes.
    drop(first);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut again = TcpStream::connect(served.addr).unwrap();
        again
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let _ = again.write_all(PROBE);
        let mut head = [0u8; 9];
        if again.read_exact(&mut head).is_ok() && &head == b"HTTP/1.1 " {
            break;
        }
        assert!(Instant::now() < deadline, "the slot never came back");
        thread::sleep(Duration::from_millis(20));
    }
    drop(second);
}

#[test]
fn an_idle_connection_is_closed() {
    let served = Served::start(ServeLimits {
        idle_timeout: Duration::from_millis(300),
        ..ServeLimits::default()
    });
    let (mut idle, _, replied) = served.open();
    assert!(closed_within(&mut idle, Duration::from_secs(5)));
    let took = replied.elapsed();
    assert!(
        took >= Duration::from_millis(250),
        "closed after {took:?} idle"
    );
}

#[test]
fn a_connection_past_its_age_is_closed() {
    let served = Served::start(ServeLimits {
        max_connection_age: Duration::from_millis(300),
        max_connection_age_grace: Duration::from_millis(100),
        ..ServeLimits::default()
    });
    // Busy, so the idle timeout plays no part: a request every 50 ms until it is closed.
    let (mut busy, opened, _) = served.open();
    loop {
        assert!(
            opened.elapsed() < Duration::from_secs(5),
            "a connection outlived its age"
        );
        if busy.write_all(PROBE).is_err() || closed_within(&mut busy, Duration::from_millis(50)) {
            break;
        }
    }
    assert!(opened.elapsed() >= Duration::from_millis(250));
}
