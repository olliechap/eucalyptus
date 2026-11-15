//! ONLN-16: per-account read limits on `Parties`, `Social`, `Sessions` and `Regions`, and the
//! gRPC server's connection limits (ONLN-02 review, N9), which are settings.
#![allow(clippy::disallowed_methods)]

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use common::{as_caller, START_MS};
use euc_online::social::{READ_BURST, READ_REFILL_S};
use euc_online::{
    wire, AccountId, Method, INVITES_POLL_INTERVAL, PARTY_POLL_INTERVAL, PRESENCE_POLL_INTERVAL,
};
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

/// Which calls the read bucket charges: every `Method` is in exactly one class, and a new
/// one does not compile until someone puts it in one.
#[derive(Debug, PartialEq)]
enum Class {
    /// Charged to the caller's read bucket (ONLN-16).
    Read,
    /// Not charged here, and why.
    NotCharged(&'static str),
    /// Reached without an auth token.
    Open,
}

fn class(method: Method) -> Class {
    const BUDGET: &str = "an Accounts read: the per-account call budget, ONLN-17";
    const WRITE: &str = "a write: the per-account call budget, ONLN-17";
    const NOT_SERVED: &str = "not served yet";
    match method {
        Method::Login => Class::Open,
        Method::GetParty
        | Method::ListInvites
        | Method::GetPresence
        | Method::ListBlocked
        | Method::ListRegions
        | Method::GetSession => Class::Read,
        Method::GetProfile | Method::GetProfileBytes | Method::ExportAccount => {
            Class::NotCharged(BUDGET)
        }
        Method::PutProfileBytes
        | Method::DeleteAccount
        | Method::CreateParty
        | Method::InviteToParty
        | Method::AcceptInvite
        | Method::DeclineInvite
        | Method::LeaveParty
        | Method::KickMember
        | Method::SetPresence
        | Method::Block
        | Method::Unblock
        | Method::CreatePrivateSession
        | Method::JoinSession
        | Method::EndSession => Class::NotCharged(WRITE),
        Method::Queue | Method::Accept => Class::NotCharged(NOT_SERVED),
    }
}

fn session_store() -> MemoryStore {
    use euc_online::join::{JoinKey, JOIN_KEY_ID};
    use euc_online::{MintConfig, RegionId, SessionHost};
    let host = SessionHost::new(
        0x4555_435f_4f4e_4c4e,
        euc_transport::Key::derive("read limits", b"connect token"),
        JoinKey::from_bytes(JOIN_KEY_ID, [0x5a; 32]),
        SocketAddr::from(([127, 0, 0, 1], 40_000)),
        RegionId("local".into()),
        30,
        10,
    );
    MemoryStore::new().with_sessions(host, MintConfig::default())
}

#[test]
fn every_read_is_charged_and_every_method_is_classed() {
    use euc_online_svc::wire::regions_server::Regions;
    use euc_online_svc::wire::sessions_server::Sessions;
    use euc_online_svc::{RegionsService, SessionsService};

    let store = Arc::new(session_store());
    let clock = ManualClock::at_ms(START_MS);
    let social = SocialService::new(store.clone(), Arc::new(clock.clone()));
    let sessions = SessionsService::new(store.clone(), Arc::new(clock.clone()));
    let regions = RegionsService::new(store.clone(), Arc::new(clock.clone()));
    let caller = account(&store, "closed-list");
    let reads: Vec<Method> = Method::ALL
        .into_iter()
        .filter(|m| class(*m) == Class::Read)
        .collect();
    assert_eq!(reads.len(), 6, "{reads:?}");
    assert_eq!(class(Method::Login), Class::Open);
    common::runtime().block_on(async {
        // Empty the bucket; the clock stands still, so it stays empty.
        for i in 0..READ_BURST {
            read(&social, caller, i).await.unwrap();
        }
        for method in reads {
            let refused = match method {
                Method::GetParty => social
                    .get_party(as_caller(caller, wire::GetPartyRequest {}))
                    .await
                    .map(drop),
                Method::ListInvites => social
                    .list_invites(as_caller(caller, wire::ListInvitesRequest {}))
                    .await
                    .map(drop),
                Method::GetPresence => social
                    .get_presence(as_caller(
                        caller,
                        wire::GetPresenceRequest { accounts: vec![] },
                    ))
                    .await
                    .map(drop),
                Method::ListBlocked => social
                    .list_blocked(as_caller(caller, wire::ListBlockedRequest {}))
                    .await
                    .map(drop),
                Method::ListRegions => regions
                    .list_regions(as_caller(caller, wire::ListRegionsRequest {}))
                    .await
                    .map(drop),
                Method::GetSession => sessions
                    .get_session(as_caller(caller, wire::GetSessionRequest {}))
                    .await
                    .map(drop),
                other => unreachable!("{other:?} is not a read"),
            }
            .unwrap_err();
            assert_eq!(refused.code(), Code::ResourceExhausted, "{method:?}");
            assert_eq!(refused.message(), "too many reads", "{method:?}");
        }
    });
}

/// The read bucket sits above the SDK's own polling: the party, invites and presence polls
/// together read less than the bucket refills. A new poll in the SDK must fit here too.
#[test]
fn the_sdk_poll_cadence_fits_the_read_bucket() {
    let per_s: f64 = [
        PARTY_POLL_INTERVAL,
        INVITES_POLL_INTERVAL,
        PRESENCE_POLL_INTERVAL,
    ]
    .iter()
    .map(|every| 1.0 / every.as_secs_f64())
    .sum();
    assert!((per_s - 0.8).abs() < 1e-9, "{per_s}");
    let refill_per_s = 1.0 / READ_REFILL_S as f64;
    assert!(per_s < refill_per_s, "{per_s} reads/s over {refill_per_s}");
    // A client opening its screens at once (one of each) fits the burst many times over.
    const { assert!(READ_BURST >= 3 * 4) };
}

/// Each connection-limit row in `online-services.settings.ron` reaches `ServeLimits`; a value
/// out of its row's range keeps the default; the constants stay constants.
#[test]
fn the_connection_limits_are_settings() {
    use euc_online_svc::{
        AGE_GRACE, CALLS_PER_CONNECTION, CALL_TIMEOUT_KEY, CALL_TIMEOUT_MAX_S, CONNECTION_AGE_KEY,
        IDLE_TIMEOUT_KEY, MAX_CONNECTIONS_KEY,
    };
    let rows = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/networking/online-services.settings.ron"
    ))
    .unwrap();
    for key in [
        MAX_CONNECTIONS_KEY,
        IDLE_TIMEOUT_KEY,
        CALL_TIMEOUT_KEY,
        CONNECTION_AGE_KEY,
    ] {
        assert!(
            rows.contains(&format!("key: \"{key}\"")),
            "{key} has no row"
        );
    }
    let d = ServeLimits::default();
    assert_eq!(ServeLimits::from_settings(|_| None), d);
    assert_eq!(d.max_connections, 1024);
    assert_eq!(d.idle_timeout, Duration::from_secs(60));
    assert_eq!(d.call_timeout, Duration::from_secs(10));
    assert_eq!(d.max_connection_age, Duration::from_secs(1800));
    let set =
        |key: &'static str, v: i64| ServeLimits::from_settings(move |k| (k == key).then_some(v));
    assert_eq!(set(MAX_CONNECTIONS_KEY, 4096).max_connections, 4096);
    assert_eq!(
        set(IDLE_TIMEOUT_KEY, 120).idle_timeout,
        Duration::from_secs(120)
    );
    assert_eq!(
        set(CALL_TIMEOUT_KEY, 30).call_timeout,
        Duration::from_secs(30)
    );
    assert_eq!(
        set(CONNECTION_AGE_KEY, 600).max_connection_age,
        Duration::from_secs(600)
    );
    // Out of range keeps the default: the idle close stays above the SDK's 30 s.
    for (key, bad) in [
        (MAX_CONNECTIONS_KEY, 15),
        (MAX_CONNECTIONS_KEY, 65_537),
        (IDLE_TIMEOUT_KEY, 30),
        (IDLE_TIMEOUT_KEY, 601),
        (CALL_TIMEOUT_KEY, 0),
        (CALL_TIMEOUT_KEY, CALL_TIMEOUT_MAX_S + 1),
        (CONNECTION_AGE_KEY, 59),
        (CONNECTION_AGE_KEY, 86_401),
    ] {
        assert_eq!(set(key, bad), d, "{key} = {bad}");
    }
    assert!(Duration::from_secs(45) > euc_online::IDLE_CLOSE);
    // The capacity line in the docs: 1,024 slots serve 256 clients on the SDK's 4 connections.
    assert_eq!(euc_online::MAX_CONNECTIONS, 4);
    assert_eq!(d.max_connections / euc_online::MAX_CONNECTIONS, 256);
    // The constants: the grace covers the longest call, whatever the call timeout is set to.
    assert_eq!(d.calls_per_connection, CALLS_PER_CONNECTION);
    assert_eq!(d.max_connection_age_grace, AGE_GRACE);
    assert!(AGE_GRACE >= Duration::from_secs(CALL_TIMEOUT_MAX_S as u64));
    let slow = set(CALL_TIMEOUT_KEY, CALL_TIMEOUT_MAX_S);
    assert_eq!(slow.hard_close_after(), slow.max_connection_age + AGE_GRACE);
    let short_grace = ServeLimits {
        max_connection_age_grace: Duration::from_millis(1),
        ..slow
    };
    assert_eq!(
        short_grace.hard_close_after(),
        slow.max_connection_age + slow.call_timeout
    );
}

#[test]
fn the_descriptor_limit_is_checked() {
    use euc_online_svc::check_descriptors;
    let limits = "Limit                     Soft Limit           Hard Limit           Units     \n\
                  Max cpu time              unlimited            unlimited            seconds   \n\
                  Max open files            1024                 524288               files     \n";
    let err = check_descriptors(1024, limits).expect("1,024 + 64 is over 1,024");
    assert_eq!(
        err.to_string(),
        "online.max_connections needs 1088 file descriptors, but the soft limit is 1024: \
         raise it (ulimit -n 1088) or lower online.max_connections"
    );
    assert!(check_descriptors(960, limits).is_none());
    assert!(check_descriptors(961, limits).is_some());
    // No such line: nothing to check.
    assert!(check_descriptors(65_536, "").is_none());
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
        // After a failed assertion a connection the test meant to end may still be open, and
        // the server waits for it at shutdown: leave the thread, so the failure is reported.
        if thread::panicking() {
            return;
        }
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
        max_connections_per_source: 2,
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
    let idle = Duration::from_millis(300);
    let served = Served::start(ServeLimits {
        idle_timeout: idle,
        ..ServeLimits::default()
    });
    let mut tcp = TcpStream::connect(served.addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    // The server's last activity is its reply, which comes after the request is written: the
    // close comes at least the idle time after this.
    let sent = Instant::now();
    tcp.write_all(PROBE).unwrap();
    let mut head = [0u8; 9];
    tcp.read_exact(&mut head).unwrap();
    assert_eq!(&head, b"HTTP/1.1 ");
    drain(&mut tcp);
    assert!(closed_within(&mut tcp, Duration::from_secs(5)));
    let took = sent.elapsed();
    assert!(took >= idle, "closed {took:?} after the request");
}

/// A request to `Login` with an empty body, which the server must read before it answers: the
/// head and the body can be sent apart.
fn login_head() -> Vec<u8> {
    format!(
        "POST {} HTTP/1.1\r\nhost: localhost\r\ncontent-type: application/grpc-web+proto\r\n\
         content-length: 5\r\n\r\n",
        euc_online::wire::accounts::LOGIN
    )
    .into_bytes()
}

/// One empty message in a gRPC-Web frame.
const EMPTY_FRAME: [u8; 5] = [0; 5];

/// Whether a new connection is served (its slot is free) within `within`.
fn served_within(addr: SocketAddr, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    loop {
        let mut tcp = TcpStream::connect(addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let _ = tcp.write_all(PROBE);
        let mut head = [0u8; 9];
        if tcp.read_exact(&mut head).is_ok() && &head == b"HTTP/1.1 " {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// A connection whose peer sends pipelined requests and never reads a reply, through a small
/// receive buffer, so the server's writes stall. Its writer runs on its own thread until the
/// server cuts it.
fn never_reads(addr: SocketAddr) -> Instant {
    let tcp = common::runtime().block_on(async {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(4096).unwrap();
        socket.connect(addr).await.unwrap().into_std().unwrap()
    });
    tcp.set_nonblocking(false).unwrap();
    let opened = Instant::now();
    let mut writer = tcp;
    thread::spawn(move || {
        let many = PROBE.repeat(64);
        while writer.write_all(&many).is_ok() {}
    });
    opened
}

#[test]
fn a_request_sent_just_before_the_age_gets_its_whole_reply() {
    let age = Duration::from_millis(500);
    let served = Served::start(ServeLimits {
        max_connection_age: age,
        max_connection_age_grace: Duration::from_secs(5),
        ..ServeLimits::default()
    });
    let mut tcp = TcpStream::connect(served.addr).unwrap();
    let opened = Instant::now();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    // The head at once, the body a second after the age: the call is in flight at the age,
    // with a wide margin either side however loaded the machine is.
    tcp.write_all(&login_head()).unwrap();
    thread::sleep(age + Duration::from_secs(1));
    assert!(opened.elapsed() > age);
    tcp.write_all(&EMPTY_FRAME).unwrap();
    // The whole reply, then a clean close: the connection was shut down gracefully.
    let mut reply = Vec::new();
    tcp.read_to_end(&mut reply)
        .expect("a clean end of stream, not a reset");
    let text = String::from_utf8_lossy(&reply);
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(text.contains("grpc-status"), "{text}");
    assert!(
        text.to_ascii_lowercase().contains("connection: close"),
        "{text}"
    );
}

#[test]
fn a_connection_whose_peer_stops_reading_is_gone_by_its_age_and_grace() {
    let limits = ServeLimits {
        max_connections: 1,
        max_connections_per_source: 1,
        call_timeout: Duration::from_millis(200),
        max_connection_age: Duration::from_millis(1000),
        max_connection_age_grace: Duration::from_millis(500),
        // Long, so only the age plays a part.
        idle_timeout: Duration::from_secs(60),
        ..ServeLimits::default()
    };
    let hard = limits.hard_close_after();
    let served = Served::start(limits);
    let opened = never_reads(served.addr);
    // It holds the only slot before its age.
    thread::sleep(Duration::from_millis(300));
    assert!(
        !served_within(served.addr, Duration::ZERO),
        "the slot was free"
    );
    // And gives it back by its age and grace.
    assert!(
        served_within(
            served.addr,
            hard + Duration::from_secs(3) - opened.elapsed()
        ),
        "the slot never came back"
    );
    let took = opened.elapsed();
    assert!(took >= limits.max_connection_age, "back after {took:?}");
    assert!(took <= hard + Duration::from_secs(3), "back after {took:?}");
}

#[test]
fn a_write_the_peer_never_takes_closes_after_the_idle_time() {
    let idle = Duration::from_millis(400);
    let served = Served::start(ServeLimits {
        max_connections: 1,
        max_connections_per_source: 1,
        idle_timeout: idle,
        ..ServeLimits::default()
    });
    let opened = never_reads(served.addr);
    thread::sleep(Duration::from_millis(150));
    assert!(
        !served_within(served.addr, Duration::ZERO),
        "the slot was free"
    );
    // The connection's age is 30 minutes: only the stalled write can end it.
    assert!(
        served_within(served.addr, Duration::from_secs(10)),
        "the slot never came back"
    );
    assert!(opened.elapsed() >= idle);
}

#[test]
fn a_busy_connection_past_its_age_is_closed() {
    let served = Served::start(ServeLimits {
        max_connection_age: Duration::from_millis(300),
        max_connection_age_grace: Duration::from_millis(100),
        call_timeout: Duration::from_millis(100),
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
