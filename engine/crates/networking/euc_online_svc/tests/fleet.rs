//! ONLN-05: fleet allocation in the services, over a fake fleet and, in a `tools` build, a fake
//! Kubernetes API (reviews/onln05-expansion-review.md, R1 to R4 and R10).
//!
//! - A session's first join allocates its server, outside the store's lock, and later joins
//!   reuse it; two first joins at once allocate once.
//! - A join that waits longer than its bound answers `Unavailable` "try again", the allocation
//!   goes on, and the retry gets the stored server.
//! - Every end path (`EndSession`, the party's end, deletion, an idle sweep) releases the server
//!   once, outside the lock, and drops its mint bucket; a session that ends during its
//!   allocation releases the new server.
//! - Allocations are charged to the account first.
//! - `AgonesFleet` speaks only to a loopback API, sends a `Ready`-only selector with the three
//!   annotations, and reads every reply case: allocated, `UnAllocated`, contention, malformed,
//!   refused, timeout, unreachable; and releases by name.
//!
//! The `FakeFleet` tests run on a paused clock, so their waits are virtual time and their
//! assertions about it are exact. The tests over the fake API (real loopback) wait for its
//! requests with a bounded poll whose deadline only guards a hang; no assertion reads the time.
#![allow(clippy::disallowed_methods)]

mod common;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{as_caller, START_MS};
use euc_online::join::{JoinKey, JOIN_KEY_ID};
use euc_online::{id128_to_wire, wire, AccountId, ImageDigest, MintConfig, RegionId, SessionHost};
use euc_online_svc::fleet::{
    AllocationRequest, Fleet, FleetConfig, FleetError, FleetServer, ALLOCATION_BURST, NO_SERVER,
    STARTING, TOO_MANY_ALLOCATIONS,
};
use euc_online_svc::wire::parties_server::Parties;
use euc_online_svc::wire::sessions_server::Sessions;
use euc_online_svc::{
    AccountStore, Clock, ManualClock, MemoryStore, PlatformIdentity, SessionsService,
    SocialService, SocialStore,
};
use tonic::{Code, Status};

/// A fleet that allocates `gs-<n>` at `127.0.0.1:41000+n` after `delay`, or fails.
#[derive(Default)]
struct FakeFleet {
    delay: Duration,
    fail: AtomicBool,
    allocations: AtomicUsize,
    /// When each allocation's delay ended, on the runtime's clock.
    finished: Mutex<Vec<tokio::time::Instant>>,
    released: Mutex<Vec<String>>,
}

/// Yields a task gets on a paused clock to let ready tasks run, without moving the clock.
const SETTLE: usize = 64;

/// A current-thread runtime on a paused clock: time moves only when every task waits on a
/// timer, and then straight to the next one.
fn paused() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap()
}

async fn settle() {
    for _ in 0..SETTLE {
        tokio::task::yield_now().await;
    }
}

#[tonic::async_trait]
impl Fleet for FakeFleet {
    async fn allocate(&self, _request: &AllocationRequest) -> Result<FleetServer, FleetError> {
        let n = self.allocations.fetch_add(1, Ordering::SeqCst) + 1;
        tokio::time::sleep(self.delay).await;
        self.finished
            .lock()
            .unwrap()
            .push(tokio::time::Instant::now());
        if self.fail.load(Ordering::SeqCst) {
            return Err(FleetError::NoReadyServer);
        }
        Ok(FleetServer {
            name: format!("gs-{n}"),
            endpoint: SocketAddr::from(([127, 0, 0, 1], 41_000 + n as u16)),
            image: ImageDigest([7; 32]),
            web_gateway: None,
        })
    }

    async fn release(&self, server: &FleetServer) -> Result<(), FleetError> {
        self.released.lock().unwrap().push(server.name.clone());
        Ok(())
    }
}

impl FakeFleet {
    fn allocations(&self) -> usize {
        self.allocations.load(Ordering::SeqCst)
    }

    fn released(&self) -> Vec<String> {
        self.released.lock().unwrap().clone()
    }

    fn finished(&self) -> Vec<tokio::time::Instant> {
        self.finished.lock().unwrap().clone()
    }
}

fn host() -> SessionHost {
    SessionHost::new(
        0x4555_435f_4f4e_4c4e,
        euc_transport::Key::derive("fleet", b"connect token"),
        JoinKey::from_bytes(JOIN_KEY_ID, [0x5a; 32]),
        SocketAddr::from(([127, 0, 0, 1], 40_000)),
        RegionId("local".into()),
        30,
        10,
    )
}

struct Fx {
    store: Arc<MemoryStore>,
    clock: ManualClock,
    social: SocialService,
    sessions: SessionsService,
    fleet: Arc<FakeFleet>,
}

fn fx(delay: Duration, join_wait: Duration) -> Fx {
    let fleet = Arc::new(FakeFleet {
        delay,
        ..FakeFleet::default()
    });
    let store = Arc::new(
        MemoryStore::new()
            .with_sessions(host(), MintConfig::default())
            .with_fleet(fleet.clone()),
    );
    let clock = ManualClock::at_ms(START_MS);
    Fx {
        social: SocialService::new(store.clone(), Arc::new(clock.clone())),
        sessions: SessionsService::new(store.clone(), Arc::new(clock.clone())).with_fleet_config(
            FleetConfig {
                allocation_timeout: Duration::from_secs(2),
                join_wait,
            },
        ),
        store,
        clock,
        fleet,
    }
}

impl Fx {
    fn account(&self, name: &str) -> AccountId {
        self.store
            .login(
                &PlatformIdentity {
                    platform: "dev".into(),
                    platform_account: name.into(),
                },
                self.clock.now_s(),
            )
            .unwrap()
            .profile
            .account
    }

    /// A party led by `lead` with `members`, and its private session's id.
    async fn session(&self, lead: AccountId, members: &[AccountId]) -> Vec<u8> {
        let party = self
            .social
            .create_party(as_caller(lead, wire::CreatePartyRequest {}))
            .await
            .unwrap()
            .into_inner()
            .party;
        for m in members {
            self.social
                .invite_to_party(as_caller(
                    lead,
                    wire::InviteToPartyRequest {
                        account: id128_to_wire(m.0),
                    },
                ))
                .await
                .unwrap();
            self.social
                .accept_invite(as_caller(
                    *m,
                    wire::AcceptInviteRequest {
                        party: party.clone(),
                    },
                ))
                .await
                .unwrap();
        }
        self.create(lead).await
    }

    async fn create(&self, lead: AccountId) -> Vec<u8> {
        self.sessions
            .create_private_session(as_caller(
                lead,
                wire::CreatePrivateSessionRequest {
                    mode: 1,
                    region: String::new(),
                },
            ))
            .await
            .unwrap()
            .into_inner()
            .session
            .unwrap()
            .id
    }

    async fn join(&self, caller: AccountId, id: &[u8]) -> Result<wire::ServerAllocation, Status> {
        self.sessions
            .join_session(as_caller(
                caller,
                wire::JoinSessionRequest {
                    session: id.to_vec(),
                    ..Default::default()
                },
            ))
            .await
            .map(|r| r.into_inner())
    }

    async fn end(&self, lead: AccountId) {
        self.sessions
            .end_session(as_caller(lead, wire::EndSessionRequest {}))
            .await
            .unwrap();
    }

    /// Lets the release tasks run, then says what the fleet released.
    async fn settle(&self) -> Vec<String> {
        self.sessions.release_ended();
        settle().await;
        self.fleet.released()
    }
}

fn endpoint(a: &wire::ServerAllocation) -> String {
    a.endpoint.clone()
}

fn starting(err: &Status) -> bool {
    err.code() == Code::Unavailable && err.message() == STARTING
}

#[test]
fn the_first_join_allocates_and_later_joins_reuse_the_server() {
    let f = fx(Duration::ZERO, Duration::from_secs(2));
    let lead = f.account("lead");
    paused().block_on(async {
        let id = f.session(lead, &[]).await;
        let first = f.join(lead, &id).await.unwrap();
        let again = f.join(lead, &id).await.unwrap();
        assert_eq!(endpoint(&first), "127.0.0.1:41001");
        assert_eq!(endpoint(&again), endpoint(&first));
        assert_eq!(first.image, vec![7; 32]);
        assert_eq!(f.fleet.allocations(), 1);
        assert_eq!(f.store.placements_len(), 1);
        assert_eq!(f.store.server_buckets(), 1);
    });
}

#[test]
fn an_unknown_transport_is_refused_before_anything_is_allocated() {
    let f = fx(Duration::ZERO, Duration::from_secs(2));
    let lead = f.account("lead");
    paused().block_on(async {
        let id = f.session(lead, &[]).await;
        let err = f
            .sessions
            .join_session(as_caller(
                lead,
                wire::JoinSessionRequest {
                    session: id.clone(),
                    transport: 7,
                },
            ))
            .await
            .unwrap_err();
        assert_eq!(err.code(), Code::InvalidArgument);
        assert_eq!(err.message(), euc_online::session::UNKNOWN_TRANSPORT);
        assert_eq!(f.fleet.allocations(), 0);
        assert_eq!(f.store.placements_len(), 0);
    });
}

#[test]
fn two_first_joins_allocate_once() {
    let f = fx(Duration::from_millis(150), Duration::from_secs(2));
    let lead = f.account("lead");
    let other = f.account("other");
    paused().block_on(async {
        let id = f.session(lead, &[other]).await;
        let (a, b) = tokio::join!(f.join(lead, &id), f.join(other, &id));
        assert_eq!(endpoint(&a.unwrap()), endpoint(&b.unwrap()));
        assert_eq!(f.fleet.allocations(), 1);
    });
}

#[test]
fn an_allocation_past_the_callers_wait_is_kept_for_the_retry() {
    let f = fx(Duration::from_millis(300), Duration::from_millis(50));
    let lead = f.account("lead");
    paused().block_on(async {
        let id = f.session(lead, &[]).await;
        let t0 = tokio::time::Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let err = f.join(lead, &id).await.unwrap_err();
        assert!(starting(&err), "{err:?}");
        // The caller waited its 50 ms and no longer.
        assert_eq!(tokio::time::Instant::now(), ms(50));
        // Still running: another join waits on it and does not start a second.
        assert!(starting(&f.join(lead, &id).await.unwrap_err()));
        assert_eq!(tokio::time::Instant::now(), ms(100));
        assert_eq!(f.fleet.allocations(), 1);
        // The allocation ends at the fleet's 300 ms and its server is stored then: a join at
        // that instant gets it without waiting.
        tokio::time::sleep_until(ms(300)).await;
        settle().await;
        assert_eq!(f.fleet.finished(), [ms(300)]);
        let joined = f.join(lead, &id).await.unwrap();
        assert_eq!(tokio::time::Instant::now(), ms(300));
        assert_eq!(endpoint(&joined), "127.0.0.1:41001");
        assert_eq!(f.fleet.allocations(), 1);
        assert!(f.fleet.released().is_empty());
    });
}

#[test]
fn ending_during_allocation_releases_the_server() {
    let f = fx(Duration::from_millis(200), Duration::from_millis(20));
    let lead = f.account("lead");
    paused().block_on(async {
        let id = f.session(lead, &[]).await;
        let t0 = tokio::time::Instant::now();
        assert!(starting(&f.join(lead, &id).await.unwrap_err()));
        // The join's first look is at once and its next one a poll later, past its 20 ms.
        assert_eq!(tokio::time::Instant::now(), t0 + Duration::from_millis(50));
        f.end(lead).await;
        assert!(f.fleet.released().is_empty());
        // The allocation ends at 200 ms into a session that is gone: its server is released.
        tokio::time::sleep_until(t0 + Duration::from_millis(200)).await;
        settle().await;
        assert_eq!(f.fleet.finished(), [t0 + Duration::from_millis(200)]);
        assert_eq!(f.fleet.released(), ["gs-1"]);
        assert_eq!(f.store.placements_len(), 0);
        assert_eq!(f.store.server_buckets(), 0);
        // Nothing more to release.
        assert_eq!(f.settle().await, ["gs-1"]);
    });
}

#[test]
fn a_failed_allocation_answers_no_server_and_the_next_join_tries_again() {
    let f = fx(Duration::ZERO, Duration::from_secs(2));
    let lead = f.account("lead");
    f.fleet.fail.store(true, Ordering::SeqCst);
    paused().block_on(async {
        let id = f.session(lead, &[]).await;
        let err = f.join(lead, &id).await.unwrap_err();
        assert_eq!(err.code(), Code::Unavailable);
        assert_eq!(err.message(), NO_SERVER);
        assert_eq!(f.fleet.allocations(), 1);
        assert_eq!(f.store.placements_len(), 0);
        f.fleet.fail.store(false, Ordering::SeqCst);
        f.join(lead, &id).await.unwrap();
        assert_eq!(f.fleet.allocations(), 2);
    });
}

/// Each way a session ends releases its server exactly once, and its mint bucket goes too.
#[test]
fn every_end_path_releases_the_server_once() {
    for path in ["end_session", "party_end", "deletion", "idle_sweep"] {
        let f = fx(Duration::ZERO, Duration::from_secs(2));
        let lead = f.account("lead");
        paused().block_on(async {
            let id = f.session(lead, &[]).await;
            f.join(lead, &id).await.unwrap();
            assert_eq!(f.store.server_buckets(), 1, "{path}");
            match path {
                "end_session" => f.end(lead).await,
                "party_end" => {
                    f.social
                        .leave_party(as_caller(lead, wire::LeavePartyRequest {}))
                        .await
                        .unwrap();
                }
                "deletion" => f.store.delete(lead, f.clock.now_s()).unwrap(),
                _ => {
                    f.clock.advance_s(euc_online::social::PARTY_IDLE_S + 1);
                    f.store.sweep(f.clock.now_s()).unwrap();
                }
            }
            assert_eq!(f.settle().await, ["gs-1"], "{path}");
            assert_eq!(f.settle().await, ["gs-1"], "{path}: released twice");
            assert_eq!(f.store.placements_len(), 0, "{path}");
            assert_eq!(f.store.server_buckets(), 0, "{path}");
        });
    }
}

#[test]
fn allocations_are_charged_to_the_account_first() {
    let f = fx(Duration::ZERO, Duration::from_secs(2));
    let lead = f.account("lead");
    let other = f.account("other");
    paused().block_on(async {
        for _ in 0..ALLOCATION_BURST {
            let id = f.session_or_create(lead).await;
            f.join(lead, &id).await.unwrap();
            f.end(lead).await;
        }
        let id = f.create(lead).await;
        let err = f.join(lead, &id).await.unwrap_err();
        assert_eq!(err.code(), Code::ResourceExhausted);
        assert_eq!(err.message(), TOO_MANY_ALLOCATIONS);
        assert_eq!(f.fleet.allocations() as u64, ALLOCATION_BURST);
        // Another account has its own bucket.
        let id = f.session(other, &[]).await;
        f.join(other, &id).await.unwrap();
    });
}

impl Fx {
    /// The caller's session: a new party's on the first call, then a new session in it.
    async fn session_or_create(&self, lead: AccountId) -> Vec<u8> {
        let has_party = self
            .social
            .get_party(as_caller(lead, wire::GetPartyRequest {}))
            .await
            .is_ok();
        if has_party {
            self.create(lead).await
        } else {
            self.session(lead, &[]).await
        }
    }
}

#[cfg(feature = "tools")]
mod agones {
    use super::*;
    use common::runtime;
    use euc_online::{id128_from_wire, SessionId};
    use std::time::Instant;

    /// A guard against a hang only: no assertion compares a time with it.
    const HANG: Duration = Duration::from_secs(10);

    /// The session id in a `ServerAllocation`'s session, for the annotation checks.
    fn session_id(bytes: &[u8]) -> SessionId {
        SessionId(id128_from_wire(bytes, "session").unwrap())
    }
    use common::fake_api::{allocated, state, FakeApi, Reply};
    use euc_online_svc::fleet::{
        AgonesFleet, FLEET_LABEL, JOIN_KEY_ANNOTATION, JOIN_KEY_ID_ANNOTATION, REGION_LABEL,
        SESSION_ANNOTATION,
    };

    const IMAGE: ImageDigest = ImageDigest([9; 32]);

    fn agones(api: &FakeApi, timeout: Duration) -> AgonesFleet {
        AgonesFleet::new(&api.base(), "euc", "euc-fleet", IMAGE, timeout).unwrap()
    }

    fn request(session: u128) -> AllocationRequest {
        AllocationRequest {
            session: SessionId(session),
            region: RegionId("eu-1".into()),
            join_key: host().session_join_key(SessionId(session)),
        }
    }

    #[test]
    fn agones_fleet_refuses_non_loopback() {
        for base in [
            "http://10.0.0.1:8001",
            "https://127.0.0.1:8001",
            "http://kubernetes.default",
            "http://0.0.0.0:8001",
        ] {
            let err = AgonesFleet::new(base, "euc", "euc-fleet", IMAGE, Duration::from_secs(1))
                .err()
                .unwrap();
            assert_eq!(err, FleetError::NotLoopback, "{base}");
        }
    }

    #[test]
    fn an_allocation_asks_for_a_ready_server_with_the_sessions_key() {
        let api = FakeApi::start(vec![allocated("euc-fleet-x7k2p", "172.18.0.2", 7654)]);
        let fleet = agones(&api, Duration::from_secs(2));
        let session = 0x0123_4567_89ab_cdef_0011_2233_4455_6677u128;
        let server = runtime()
            .block_on(fleet.allocate(&request(session)))
            .unwrap();
        assert_eq!(server.name, "euc-fleet-x7k2p");
        assert_eq!(server.endpoint, "172.18.0.2:7654".parse().unwrap());
        assert_eq!(server.image, IMAGE);
        assert!(!format!("{server:?}").contains("172.18"));
        let got = api.received();
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].line,
            "POST /apis/allocation.agones.dev/v1/namespaces/euc/gameserverallocations HTTP/1.1"
        );
        let body: serde_json::Value = serde_json::from_slice(&got[0].body).unwrap();
        let selectors = body["spec"]["selectors"].as_array().unwrap();
        assert_eq!(selectors.len(), 1);
        assert_eq!(selectors[0]["gameServerState"], "Ready");
        assert_eq!(selectors[0]["matchLabels"][FLEET_LABEL], "euc-fleet");
        assert_eq!(selectors[0]["matchLabels"][REGION_LABEL], "eu-1");
        let notes = body["spec"]["metadata"]["annotations"].as_object().unwrap();
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert_eq!(
            notes[SESSION_ANNOTATION],
            "0123456789abcdef0011223344556677"
        );
        assert_eq!(notes[JOIN_KEY_ID_ANNOTATION], JOIN_KEY_ID.to_string());
        let key = notes[JOIN_KEY_ANNOTATION].as_str().unwrap();
        assert_eq!(key.len(), 64);
        assert!(key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert_eq!(
            key,
            host().session_join_key(SessionId(session)).annotation_hex()
        );
        // The master join key is not in the request.
        let master: String = [0x5au8; 32].iter().map(|b| format!("{b:02x}")).collect();
        assert!(!String::from_utf8_lossy(&got[0].body).contains(&master));
        // The kubectl proxy mode has no bearer token to send (ONLN-18, C12).
        assert!(
            !got[0].head.to_ascii_lowercase().contains("authorization"),
            "{}",
            got[0].head
        );
    }

    /// ONLN-20: the allocation's body, which holds the session's key, is written into one
    /// buffer that never grew, so no copy of the key is left in one it outgrew.
    #[test]
    fn the_allocation_body_is_one_buffer_that_never_grew() {
        let api = FakeApi::start(vec![]);
        let fleet = agones(&api, Duration::from_millis(800));
        let body = fleet.allocation_body(&request(0x0123_4567)).unwrap();
        assert_eq!(body.capacity(), 4096);
        assert!(body.len() < 1024, "{}", body.len());
        let key = host()
            .session_join_key(SessionId(0x0123_4567))
            .annotation_hex();
        assert!(String::from_utf8_lossy(&body).contains(&key));
    }

    #[test]
    fn every_reply_case_is_read() {
        let rt = runtime();
        let case = |replies: Vec<Reply>| {
            let api = FakeApi::start(replies);
            let fleet = agones(&api, Duration::from_millis(800));
            let out = rt.block_on(fleet.allocate(&request(1)));
            (out, api.received().len())
        };
        assert_eq!(
            case(vec![state("UnAllocated")]).0,
            Err(FleetError::NoReadyServer)
        );
        // An unknown state is not allocated.
        assert_eq!(case(vec![state("Weird")]).0, Err(FleetError::NoReadyServer));
        // Contention is asked again.
        let (out, asked) = case(vec![
            state("Contention"),
            state("Contention"),
            allocated("gs-a", "10.0.0.9", 7000),
        ]);
        assert_eq!(out.unwrap().name, "gs-a");
        assert_eq!(asked, 3);
        // Contention until the timeout.
        let (out, _) = case(vec![state("Contention"); 100]);
        assert_eq!(out, Err(FleetError::Timeout));
        for bad in [
            "not json",
            "{}",
            r#"{"status":{"state":"Allocated"}}"#,
            r#"{"status":{"state":"Allocated","gameServerName":"gs","address":"node.example","ports":[{"port":7}]}}"#,
            r#"{"status":{"state":"Allocated","gameServerName":"gs","address":"10.0.0.1","ports":[]}}"#,
            r#"{"status":{"state":"Allocated","gameServerName":"gs","address":"10.0.0.1","ports":[{"port":70000}]}}"#,
            r#"{"status":{"state":"Allocated","gameServerName":"../x","address":"10.0.0.1","ports":[{"port":7}]}}"#,
        ] {
            let (out, _) = case(vec![Reply::Json(201, bad.into())]);
            assert_eq!(out, Err(FleetError::Malformed), "{bad}");
        }
        // ONLN-31: ports by name. The port named "gateway" is the gateway sidecar's, in either
        // order; a server without one has no gateway, and a malformed one is refused.
        for ports in [
            r#"[{"name":"game","port":7001},{"name":"gateway","port":7443}]"#,
            r#"[{"name":"gateway","port":7443},{"name":"game","port":7001}]"#,
        ] {
            let body = format!(
                r#"{{"status":{{"state":"Allocated","gameServerName":"gs-w","address":"10.0.0.1","ports":{ports}}}}}"#
            );
            let (out, _) = case(vec![Reply::Json(201, body)]);
            let server = out.unwrap();
            assert_eq!(server.endpoint, "10.0.0.1:7001".parse().unwrap(), "{ports}");
            assert_eq!(
                server.web_gateway.as_deref(),
                Some("https://10.0.0.1:7443/play")
            );
            assert!(euc_online::valid_web_gateway(
                server.web_gateway.as_deref().unwrap()
            ));
        }
        let (out, _) = case(vec![Reply::Json(
            201,
            r#"{"status":{"state":"Allocated","gameServerName":"gs-v6","address":"fd00::1","ports":[{"name":"game","port":7001},{"name":"gateway","port":7443}]}}"#.into(),
        )]);
        assert_eq!(
            out.unwrap().web_gateway.as_deref(),
            Some("https://[fd00::1]:7443/play")
        );
        let (out, _) = case(vec![allocated("gs-u", "10.0.0.2", 7002)]);
        assert_eq!(out.unwrap().web_gateway, None);
        for bad in [
            r#"{"status":{"state":"Allocated","gameServerName":"gs","address":"10.0.0.1","ports":[{"name":"game","port":7},{"name":"gateway","port":0}]}}"#,
            r#"{"status":{"state":"Allocated","gameServerName":"gs","address":"10.0.0.1","ports":[{"name":"game","port":7},{"name":"gateway"}]}}"#,
            // One port, and it is the gateway's: not the game's.
            r#"{"status":{"state":"Allocated","gameServerName":"gs","address":"10.0.0.1","ports":[{"name":"gateway","port":7443}]}}"#,
            // Two ports and none named game: never the first port.
            r#"{"status":{"state":"Allocated","gameServerName":"gs","address":"10.0.0.1","ports":[{"name":"gateway","port":7443},{"name":"other","port":7001}]}}"#,
        ] {
            let (out, _) = case(vec![Reply::Json(201, bad.into())]);
            assert_eq!(out, Err(FleetError::Malformed), "{bad}");
        }
        let (out, _) = case(vec![Reply::Json(
            403,
            r#"{"message":"secret detail"}"#.into(),
        )]);
        assert_eq!(out, Err(FleetError::Refused));
        assert!(!FleetError::Refused.to_string().contains("secret"));
        // A reply that never comes ends at the fleet's own deadline.
        let (out, _) = case(vec![Reply::Hang(Duration::from_secs(3))]);
        assert_eq!(out, Err(FleetError::Timeout));
        // Nothing listening.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let fleet =
            AgonesFleet::new(&base, "euc", "euc-fleet", IMAGE, Duration::from_secs(1)).unwrap();
        assert_eq!(
            rt.block_on(fleet.allocate(&request(1))),
            Err(FleetError::Unreachable)
        );
    }

    #[test]
    fn a_release_deletes_the_game_server_by_name() {
        let rt = runtime();
        let server = FleetServer {
            name: "euc-fleet-x7k2p".into(),
            endpoint: "10.0.0.1:7".parse().unwrap(),
            image: IMAGE,
            web_gateway: None,
        };
        for (status, ok) in [(200, true), (404, true), (500, false)] {
            let api = FakeApi::start(vec![Reply::Json(status, "{}".into())]);
            let out = rt.block_on(agones(&api, Duration::from_secs(1)).release(&server));
            assert_eq!(out.is_ok(), ok, "{status}");
            assert_eq!(
                api.received()[0].line,
                "DELETE /apis/agones.dev/v1/namespaces/euc/gameservers/euc-fleet-x7k2p HTTP/1.1"
            );
        }
        // A name that is not an object name never reaches a path.
        let api = FakeApi::start(vec![]);
        let bad = FleetServer {
            name: "x/../../secrets".into(),
            ..server
        };
        assert_eq!(
            rt.block_on(agones(&api, Duration::from_secs(1)).release(&bad)),
            Err(FleetError::Malformed)
        );
        assert!(api.received().is_empty());
    }

    /// The services over `AgonesFleet` and the fake API: the join's allocation carries that
    /// session's key, and the release names the server.
    #[test]
    fn the_services_allocate_and_release_through_the_api() {
        let api = FakeApi::start(vec![
            allocated("gs-one", "172.18.0.2", 7001),
            Reply::Json(200, "{}".into()),
        ]);
        let fleet = Arc::new(agones(&api, Duration::from_secs(2)));
        let store = Arc::new(
            MemoryStore::new()
                .with_sessions(host(), MintConfig::default())
                .with_fleet(fleet),
        );
        let clock = ManualClock::at_ms(START_MS);
        let f = Fx {
            social: SocialService::new(store.clone(), Arc::new(clock.clone())),
            sessions: SessionsService::new(store.clone(), Arc::new(clock.clone())),
            store,
            clock,
            fleet: Arc::new(FakeFleet::default()),
        };
        let lead = f.account("lead");
        runtime().block_on(async {
            let id = f.session(lead, &[]).await;
            let joined = f.join(lead, &id).await.unwrap();
            assert_eq!(joined.endpoint, "172.18.0.2:7001");
            assert_eq!(joined.image, vec![9; 32]);
            f.end(lead).await;
            f.sessions.release_ended();
            // The release runs on its own task: wait until the API has had it.
            let deadline = Instant::now() + HANG;
            while api.received().len() < 2 {
                assert!(
                    Instant::now() < deadline,
                    "the release never reached the API"
                );
                tokio::task::yield_now().await;
            }
            let got = api.received();
            assert_eq!(got.len(), 2);
            let body: serde_json::Value = serde_json::from_slice(&got[0].body).unwrap();
            let key = &body["spec"]["metadata"]["annotations"][JOIN_KEY_ANNOTATION];
            assert_eq!(
                key.as_str().unwrap(),
                host().session_join_key(session_id(&id)).annotation_hex()
            );
            assert!(got[1].line.starts_with("DELETE "));
            assert!(got[1].line.contains("/gameservers/gs-one "));
        });
    }
}
