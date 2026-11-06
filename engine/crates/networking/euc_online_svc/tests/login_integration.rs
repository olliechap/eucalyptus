//! The login integration (ONLN-02): the SDK over ONLN-11's `GrpcWebTransport` against the real
//! accounts service, served by tonic with gRPC-Web on `127.0.0.1:0`, and the accounts contract
//! suite run through that path. The service runs on a runtime this test owns, on its own thread;
//! the SDK polls on the test thread and nothing sleeps. The server's clock is a `ManualClock`.
#![cfg(feature = "tools")]
#![allow(clippy::disallowed_methods)]

mod common;

use std::net::{SocketAddr, TcpListener};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Instant;

use common::START_MS;
use euc_online::contract::{self, Harness};
use euc_online::dev::{sign_in_token, DevKey};
use euc_online::{
    grpc_web, CallPoll, GrpcWebConnector, GrpcWebDriver, GrpcWebEndpoint, GrpcWebTransport, Method,
    OnlineClient, OnlineError, OnlineTransport, PlatformToken, StatusCode,
};
use euc_online_svc::{
    serve_grpc, Clock, DevAuth, ManualClock, MemoryStore, Platforms, SocialStore,
};

/// The accounts service on loopback until the value is dropped.
struct Service {
    addr: SocketAddr,
    clock: ManualClock,
    store: Arc<MemoryStore>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Service {
    fn start(key: &DevKey) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let platforms = Platforms::new().with(Arc::new(DevAuth::new(key.clone())));
        let (stop, stopped) = mpsc::channel::<()>();
        let clock = ManualClock::at_ms(START_MS);
        let server_clock = clock.clone();
        let store = Arc::new(MemoryStore::new());
        let served = store.clone();
        let thread = thread::spawn(move || {
            let rt = common::runtime();
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let shutdown = async move {
                    let _ = tokio::task::spawn_blocking(move || stopped.recv()).await;
                };
                serve_grpc(
                    listener,
                    served,
                    Arc::new(server_clock),
                    platforms,
                    shutdown,
                )
                .await
                .unwrap();
            });
        });
        Self {
            addr,
            clock,
            store,
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The contract's harness over the real path: each client has its own transport, driven and
/// connected on the test thread.
struct Real {
    service: Service,
    key: DevKey,
    other: DevKey,
    io: Vec<(GrpcWebDriver, GrpcWebConnector)>,
}

impl Harness for Real {
    type Transport = GrpcWebTransport;

    fn client(&mut self) -> OnlineClient<GrpcWebTransport> {
        let endpoint = GrpcWebEndpoint::plain_loopback("127.0.0.1", self.service.addr.port());
        let (front, driver, connector) = grpc_web(endpoint).unwrap();
        self.io.push((driver, connector));
        OnlineClient::new(front)
    }

    fn token(&mut self, name: &str) -> PlatformToken {
        PlatformToken {
            platform: "dev".into(),
            token: sign_in_token(&self.key, name, self.service.clock.now_s() + 60).unwrap(),
        }
    }

    fn foreign_token(&mut self, name: &str) -> Option<PlatformToken> {
        Some(PlatformToken {
            platform: "dev".into(),
            token: sign_in_token(&self.other, name, self.service.clock.now_s() + 60).unwrap(),
        })
    }

    fn pump(&mut self, _client: &mut OnlineClient<GrpcWebTransport>) {
        for (driver, connector) in &mut self.io {
            connector.connect(Instant::now());
            driver.drive(Instant::now());
        }
    }

    fn advance(&mut self, secs: u64) {
        self.service.clock.advance_s(secs);
    }

    fn set_party_cap(&mut self, cap: u32) {
        self.service.store.set_party_cap(cap).unwrap();
    }

    fn set_residency_region(&mut self, region: &str) {
        self.service.store.set_residency_region(region).unwrap();
    }
}

fn real() -> Real {
    let key = DevKey::generate().unwrap();
    Real {
        service: Service::start(&key),
        key,
        other: DevKey::generate().unwrap(),
        io: Vec::new(),
    }
}

#[test]
fn login_through_the_sdk_and_grpc_web() {
    let mut h = real();
    let mut client = h.client();
    let token = h.token("integration-player");
    let call = client.login(token).unwrap();
    let profile = contract::wait(&mut h, &mut client, call).unwrap();
    assert_eq!(profile.name, "integration-player");
    assert!(client.is_logged_in());
    assert_eq!(client.account(), Some(profile.account));
    assert_ne!(client.telemetry_id().map(|id| id.0), Some(0));
    assert!(client.telemetry_id().is_some());
    let call = client.get_profile().unwrap();
    assert_eq!(contract::wait(&mut h, &mut client, call).unwrap(), profile);
}

#[test]
fn the_contract_holds_against_the_service() {
    let mut h = real();
    contract::run_all(&mut h);
}

impl Real {
    /// One call straight on a gRPC-Web transport, below the SDK: any method, any auth, any
    /// body. Returns the status code, or `None` for OK.
    fn raw(&mut self, method: Method, auth: Option<&[u8]>, body: Vec<u8>) -> Option<StatusCode> {
        let endpoint = GrpcWebEndpoint::plain_loopback("127.0.0.1", self.service.addr.port());
        let (mut front, mut driver, mut connector) = grpc_web(endpoint).unwrap();
        let give_up = Instant::now() + std::time::Duration::from_secs(20);
        let call = front.start(method, auth, body, give_up).unwrap();
        loop {
            connector.connect(Instant::now());
            driver.drive(Instant::now());
            match front.poll(call) {
                CallPoll::Pending => assert!(Instant::now() < give_up, "{method:?} hung"),
                CallPoll::Ready(Ok(_)) => return None,
                CallPoll::Ready(Err(OnlineError::Status { code, .. })) => return Some(code),
                CallPoll::Ready(Err(err)) => panic!("{method:?}: {err}"),
            }
            std::thread::yield_now();
        }
    }
}

/// The service fails closed (#296 review, N5): every served method that needs a login,
/// called with no token, an unknown token or a malformed one, and with an empty body, one that
/// would not decode, or one over `PROFILE_BYTES_MAX` (but under the 128 KiB decode limit), is
/// `Unauthenticated`, so nothing is decoded for an anonymous caller.
#[test]
fn every_served_method_without_a_live_token_is_unauthenticated() {
    let mut h = real();
    let unknown = [7u8; 32];
    for method in Method::ALL {
        if !method.needs_login() || contract::NOT_YET_SERVED.contains(&method) {
            continue;
        }
        for auth in [None, Some(&unknown[..]), Some(&b"short"[..])] {
            for body in [Vec::new(), vec![0xff; 16], vec![0; 100 * 1024]] {
                assert_eq!(
                    h.raw(method, auth, body),
                    Some(StatusCode::Unauthenticated),
                    "{method:?}"
                );
            }
        }
    }
}

/// A request body that does not decode is `InvalidArgument`, never `Internal` (#296 review,
/// N1), with or without a token.
#[test]
fn an_undecodable_request_is_invalid_argument() {
    let mut h = real();
    // A truncated varint and a field with a reserved wire type.
    for body in [vec![0x08, 0xff], vec![0x0f, 0x01]] {
        assert_eq!(
            h.raw(Method::Login, None, body.clone()),
            Some(StatusCode::InvalidArgument)
        );
    }
    let login = euc_online::wire::LoginRequest {
        platform: "dev".into(),
        token: h.token("undecodable").token,
    };
    let auth = raw_login(&mut h, login);
    // One method of each service.
    for method in [
        Method::PutProfileBytes,
        Method::InviteToParty,
        Method::SetPresence,
    ] {
        assert_eq!(
            h.raw(method, Some(&auth), vec![0x08, 0xff]),
            Some(StatusCode::InvalidArgument),
            "{method:?}"
        );
    }
}

/// `Parties` and `Social` decode at most `MAX_SOCIAL_DECODE_BYTES` (16 KiB): under it a request
/// reaches the handler, over it tonic cuts it off as `OutOfRange` (#303 review, R1).
#[test]
fn social_requests_over_16_kib_are_cut_off() {
    use euc_online_svc::MAX_SOCIAL_DECODE_BYTES;
    use prost::Message;
    let mut h = real();
    let login = euc_online::wire::LoginRequest {
        platform: "dev".into(),
        token: h.token("decode-limit").token,
    };
    let auth = raw_login(&mut h, login);
    let presence = |n: usize| {
        euc_online::wire::GetPresenceRequest {
            accounts: (0..n as u128).map(|i| i.to_le_bytes().to_vec()).collect(),
        }
        .encode_to_vec()
    };
    let (ok, many, over) = (presence(64), presence(800), presence(1000));
    assert!(many.len() < MAX_SOCIAL_DECODE_BYTES && over.len() > MAX_SOCIAL_DECODE_BYTES);
    assert_eq!(h.raw(Method::GetPresence, Some(&auth), ok), None);
    assert_eq!(
        h.raw(Method::GetPresence, Some(&auth), many),
        Some(StatusCode::InvalidArgument)
    );
    assert_eq!(
        h.raw(Method::GetPresence, Some(&auth), over),
        Some(StatusCode::OutOfRange)
    );
    let invite = euc_online::wire::InviteToPartyRequest {
        account: vec![1; 20 * 1024],
    }
    .encode_to_vec();
    assert!(invite.len() > MAX_SOCIAL_DECODE_BYTES);
    assert_eq!(
        h.raw(Method::InviteToParty, Some(&auth), invite),
        Some(StatusCode::OutOfRange)
    );
}

/// Logs in on the raw path and returns the auth token.
fn raw_login(h: &mut Real, login: euc_online::wire::LoginRequest) -> Vec<u8> {
    use prost::Message;
    let endpoint = GrpcWebEndpoint::plain_loopback("127.0.0.1", h.service.addr.port());
    let (mut front, mut driver, mut connector) = grpc_web(endpoint).unwrap();
    let give_up = Instant::now() + std::time::Duration::from_secs(20);
    let call = front
        .start(Method::Login, None, login.encode_to_vec(), give_up)
        .unwrap();
    loop {
        connector.connect(Instant::now());
        driver.drive(Instant::now());
        if let CallPoll::Ready(reply) = front.poll(call) {
            return euc_online::wire::LoginResponse::decode(&reply.unwrap()[..])
                .unwrap()
                .auth_token;
        }
        assert!(Instant::now() < give_up, "login hung");
        std::thread::yield_now();
    }
}

/// Each method in the contract's not-yet-served list is `Unimplemented` on the service today,
/// for a signed-in caller (#296 review, N6). A WP that serves one fails here until it moves the
/// method into the contract's checked arm.
#[test]
fn the_methods_not_yet_served_are_unimplemented() {
    let mut h = real();
    let login = euc_online::wire::LoginRequest {
        platform: "dev".into(),
        token: h.token("unserved").token,
    };
    let auth = raw_login(&mut h, login);
    for method in contract::NOT_YET_SERVED {
        assert_eq!(
            h.raw(method, Some(&auth), Vec::new()),
            Some(StatusCode::Unimplemented),
            "{method:?}"
        );
    }
}

/// From login through `TelemetryClient::set_account` to a loopback ingest (ONLN-13): the region
/// the service gave the account is the one its uploads are stored under, not defaulted; an
/// invalid region pauses uploads and sends nothing.
#[test]
fn the_login_region_reaches_telemetry_uploads() {
    use euc_telemetry::{
        BuildId, Consent, EventRegistry, HttpTransport, IngestConfig, IngestServer, Prop,
        RegionPolicies, RegionPolicy, SessionId, SymbolIndex, TelemetryClient, TelemetryError,
        TelemetrySettings, Uploader,
    };
    let entry = |region: &str| RegionPolicy {
        region: region.into(),
        crash_retention_days: 1,
        event_retention_days: 1,
        approved_by: "test fixture".into(),
        approved_on: "2026-11-06".into(),
        document: "test fixture".into(),
        crashes_without_consent: false,
    };
    let policies =
        RegionPolicies::new("test-game", vec![entry("test-home"), entry("test-eu")]).unwrap();
    let ingest = IngestServer::start_with(IngestConfig::new(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
        policies,
        "test-game",
        &["test-home", "test-eu"],
        "test-home",
    ))
    .unwrap();
    let telemetry_client = || {
        let mut t = TelemetryClient::new(
            EventRegistry::engine().unwrap(),
            TelemetrySettings {
                consent: Consent::Full,
                upload: true,
                ..TelemetrySettings::default()
            },
            BuildId(0xb1),
            SessionId(1),
        );
        t.set_uploader(Uploader::new(
            Box::new(HttpTransport::loopback(ingest.addr()).unwrap()),
            None,
        ));
        t
    };
    let start = |t: &TelemetryClient| {
        assert!(t
            .emit(
                "session.start",
                0.0,
                &[("mode", Prop::Str("mission".into()))]
            )
            .unwrap());
    };

    let mut h = real();
    h.set_residency_region("test-eu");
    let mut online = h.client();
    let token = h.token("region-upload");
    let call = online.login(token).unwrap();
    contract::wait(&mut h, &mut online, call).unwrap();

    // The documented call on `OnlineClient::residency_region`.
    let mut telemetry = telemetry_client();
    let account = online.telemetry_id().map(|t| euc_telemetry::AccountId(t.0));
    let region = online.residency_region().unwrap_or("");
    telemetry.set_account(account, region).unwrap();
    start(&telemetry);
    let report = telemetry.tick(100.0, |_, _| Ok(())).upload.unwrap();
    assert_eq!(report.batches_sent, 1);
    let store = ingest.store();
    let eu = store.region("test-eu");
    assert_eq!(eu.events.len(), 1);
    assert_eq!(eu.defaulted, 0);
    assert!(store.region("test-home").events.is_empty());

    // An invalid region, as a broken service could send: uploads pause and nothing is sent.
    let mut paused = telemetry_client();
    assert!(matches!(
        paused.set_account(account, "EU West"),
        Err(TelemetryError::BadRegion(_))
    ));
    start(&paused);
    assert!(paused.tick(100.0, |_, _| Ok(())).upload.is_none());
    let store = ingest.store();
    assert_eq!(store.region("test-eu").events.len(), 1);
    assert!(store.region("test-home").events.is_empty());
}
