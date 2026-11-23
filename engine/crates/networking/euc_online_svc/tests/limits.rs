//! ONLN-16 and ONLN-17: per-account read, write and export budgets, and the
//! gRPC server's connection limits (ONLN-02 review, N9), which are settings.
#![allow(clippy::disallowed_methods)]

mod common;

use std::future::Future;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use common::{as_caller, START_MS};
use euc_online::social::{
    EXPORT_BURST, EXPORT_REFILL_S, READ_BURST, READ_REFILL_S, WRITE_BURST, WRITE_REFILL_S,
};
use euc_online::{
    wire, AccountId, Budget, Method, INVITES_POLL_INTERVAL, PARTY_POLL_INTERVAL,
    PRESENCE_POLL_INTERVAL, PRESENCE_REFRESH_INTERVAL,
};
use euc_online_svc::wire::parties_server::Parties;
use euc_online_svc::wire::social_server::Social;
use euc_online_svc::{
    serve_grpc_with, AccountStore, Authenticator, Clock, ManualClock, MemoryStore,
    PlatformIdentity, Platforms, ServeLimits, SocialService, CHARGED_IN_HANDLER,
};
use tonic::codegen::http;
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

/// Which bucket charges each call (ONLN-16, ONLN-17): every `Method` is in exactly one class,
/// and a new one does not compile until someone puts it in one. The class names the bucket and,
/// for a read, where it is charged.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Class {
    /// Charged to the read bucket by its handler, under the read's lock (ONLN-16).
    ReadInHandler,
    /// Charged to the read bucket by the authenticator (ONLN-17).
    Read,
    /// Charged to the write bucket by the authenticator (ONLN-17).
    Write,
    /// Charged to the export bucket by the authenticator (ONLN-17).
    Export,
    /// Reached without an auth token, and charged to no account.
    Open,
}

fn class(method: Method) -> Class {
    match method {
        Method::Login => Class::Open,
        Method::GetParty
        | Method::ListInvites
        | Method::GetPresence
        | Method::ListBlocked
        | Method::ListRegions
        | Method::GetSession => Class::ReadInHandler,
        Method::GetProfile | Method::GetProfileBytes => Class::Read,
        Method::ExportAccount => Class::Export,
        // `Queue` and `Accept` are not served yet; the authenticator charges them as writes.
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
        | Method::Queue
        | Method::Accept
        | Method::CreatePrivateSession
        | Method::JoinSession
        | Method::EndSession => Class::Write,
    }
}

/// The closed list agrees with the engine's: each method's `budget()` names the list's bucket,
/// and the authenticator leaves exactly the handler-charged reads to their handlers.
#[test]
fn the_closed_list_names_every_methods_bucket() {
    for method in Method::ALL {
        let budget = match class(method) {
            Class::ReadInHandler | Class::Read => Budget::Read,
            Class::Write => Budget::Write,
            Class::Export => Budget::Export,
            Class::Open => Budget::Open,
        };
        assert_eq!(method.budget(), budget, "{method:?}");
        assert_eq!(
            CHARGED_IN_HANDLER.contains(&method),
            class(method) == Class::ReadInHandler,
            "{method:?}"
        );
        assert_eq!(Method::from_path(method.path()), Some(method));
    }
    assert_eq!(Method::from_path("/euc.online.v1.Nothing/Here"), None);
}

/// A signed-in account and the `authorization` value for it.
fn signed_in(store: &MemoryStore, name: &str, now_s: u64) -> (AccountId, String) {
    let login = store
        .login(
            &PlatformIdentity {
                platform: "dev".into(),
                platform_account: name.into(),
            },
            now_s,
        )
        .unwrap();
    let hex: String = login
        .auth_token
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    (login.profile.account, format!("Bearer {hex}"))
}

/// One call to `path` through the authenticator, as the server would make it.
fn admit(auth: &Authenticator, bearer: &str, path: &str) -> Result<(), tonic::Status> {
    let mut request = http::Request::builder()
        .uri(path)
        .header(http::header::AUTHORIZATION, bearer)
        .body(())
        .unwrap();
    auth.check(&mut request, &[Method::Login.path()])
}

/// ONLN-17: a caller over its budget gets `ResourceExhausted` on each class, with the class's
/// one message, while another account is served; each class runs dry on its own; the
/// handler-charged reads are charged there as reads, and `Login` is not charged.
#[test]
fn a_caller_over_each_budget_is_refused_while_another_is_served() {
    let store = Arc::new(session_store());
    let clock = ManualClock::at_ms(START_MS);
    let auth = Authenticator::new(store.clone(), Arc::new(clock.clone()));
    let (_, mut greedy) = signed_in(&store, "greedy", clock.now_s());
    let (_, mut other) = signed_in(&store, "other", clock.now_s());
    for (method, burst, refill_s, message) in [
        (
            Method::GetProfile,
            READ_BURST,
            READ_REFILL_S,
            "too many reads",
        ),
        (
            Method::PutProfileBytes,
            WRITE_BURST,
            WRITE_REFILL_S,
            "too many writes",
        ),
        (
            Method::ExportAccount,
            EXPORT_BURST,
            EXPORT_REFILL_S,
            "too many exports",
        ),
    ] {
        // Every method of the class shares the bucket.
        let members: Vec<Method> = Method::ALL
            .into_iter()
            .filter(|m| class(*m) == class(method))
            .collect();
        for i in 0..burst {
            let m = members[i as usize % members.len()];
            admit(&auth, &greedy, m.path()).unwrap_or_else(|s| panic!("{m:?}: {s:?}"));
        }
        for m in &members {
            let refused = admit(&auth, &greedy, m.path()).unwrap_err();
            assert_eq!(refused.code(), Code::ResourceExhausted, "{m:?}");
            assert_eq!(refused.message(), message, "{m:?}");
        }
        // Another account has its own bucket.
        admit(&auth, &other, method.path()).unwrap();
        // One comes back after the refill.
        clock.advance_s(refill_s);
        // Sign in again, in case the wait outlived the token: the bucket is the account's.
        (_, greedy) = signed_in(&store, "greedy", clock.now_s());
        (_, other) = signed_in(&store, "other", clock.now_s());
        admit(&auth, &greedy, method.path()).unwrap();
        assert_eq!(
            admit(&auth, &greedy, method.path()).unwrap_err().code(),
            Code::ResourceExhausted
        );
    }
    // The clock has moved on, so start a fresh account: the classes are separate buckets.
    let (_, fresh) = signed_in(&store, "fresh", clock.now_s());
    for _ in 0..WRITE_BURST {
        admit(&auth, &fresh, Method::SetPresence.path()).unwrap();
    }
    admit(&auth, &fresh, Method::GetProfile.path()).unwrap();
    admit(&auth, &fresh, Method::ExportAccount.path()).unwrap();
    // A path that names no method is charged as a write: it fails closed.
    assert_eq!(
        admit(&auth, &fresh, "/euc.online.v1.Nothing/Here")
            .unwrap_err()
            .code(),
        Code::ResourceExhausted
    );
    // The handler-charged reads are charged at the authenticator too, before their bodies are
    // decoded (review S1): with one read spent above, the bucket holds READ_BURST - 1 more.
    for i in 1..READ_BURST {
        let m = CHARGED_IN_HANDLER[i as usize % CHARGED_IN_HANDLER.len()];
        admit(&auth, &fresh, m.path()).unwrap_or_else(|s| panic!("{m:?}: {s:?}"));
    }
    for m in CHARGED_IN_HANDLER {
        assert_eq!(
            admit(&auth, &fresh, m.path()).unwrap_err().code(),
            Code::ResourceExhausted,
            "{m:?}"
        );
    }
    // `Login` is open: no account, no bucket.
    for _ in 0..WRITE_BURST * 2 {
        admit(&auth, "", Method::Login.path()).unwrap();
    }
}

/// PR #630 review S1: a call that its handler refuses before charging (a bad id, here) is
/// still charged, because the authenticator charges it before the body is read. The review's
/// probe: 300 `GetPresence` calls with a 3-byte id each, through the authenticator and the
/// handler. Before the fix all 300 were `InvalidArgument` and the bucket stayed full.
#[test]
fn a_call_refused_in_its_handler_is_still_charged() {
    let store = Arc::new(session_store());
    let clock = ManualClock::at_ms(START_MS);
    let auth = Authenticator::new(store.clone(), Arc::new(clock.clone()));
    let social = SocialService::new(store.clone(), Arc::new(clock.clone()));
    let (_, bearer) = signed_in(&store, "probe", clock.now_s());
    let call = |accounts: Vec<Vec<u8>>| {
        let mut request = http::Request::builder()
            .uri(Method::GetPresence.path())
            .header(http::header::AUTHORIZATION, &bearer)
            .body(wire::GetPresenceRequest { accounts })
            .unwrap();
        auth.check(&mut request, &[Method::Login.path()])?;
        common::runtime()
            .block_on(social.get_presence(tonic::Request::from_http(request)))
            .map(drop)
    };
    let codes: Vec<Code> = (0..300)
        .map(|_| call(vec![vec![1, 2, 3]]).unwrap_err().code())
        .collect();
    let bad = codes
        .iter()
        .filter(|c| **c == Code::InvalidArgument)
        .count();
    assert_eq!(bad, READ_BURST as usize, "{codes:?}");
    assert!(codes[bad..].iter().all(|c| *c == Code::ResourceExhausted));
    // The bucket is empty: a good read is refused as well, not served.
    assert_eq!(call(vec![]).unwrap_err().code(), Code::ResourceExhausted);
    // A good read through both is charged once, not twice.
    clock.advance_s(READ_REFILL_S * u64::from(READ_BURST));
    let (_, again) = signed_in(&store, "probe", clock.now_s());
    let mut served = 0;
    while {
        let mut request = http::Request::builder()
            .uri(Method::GetPresence.path())
            .header(http::header::AUTHORIZATION, &again)
            .body(wire::GetPresenceRequest { accounts: vec![] })
            .unwrap();
        auth.check(&mut request, &[Method::Login.path()]).is_ok()
            && common::runtime()
                .block_on(social.get_presence(tonic::Request::from_http(request)))
                .is_ok()
    } {
        served += 1;
    }
    assert_eq!(served, READ_BURST);
}

/// PR #630 review S1, through the served stack: a `GetPresence` whose body fails to decode
/// is charged at the authenticator before tonic decodes it, so the bucket runs dry.
#[test]
fn a_body_that_fails_to_decode_is_still_charged() {
    use tonic::codegen::Service;
    let store = Arc::new(session_store());
    let clock = ManualClock::at_ms(START_MS);
    let (_, bearer) = signed_in(&store, "garbage", clock.now_s());
    let mut social = euc_online_svc::social(store.clone(), Arc::new(clock.clone()));
    // One gRPC frame whose 3 bytes are not a protobuf message (field 31, wire type 7).
    let frame = vec![0, 0, 0, 0, 3, 0xff, 0xff, 0xff];
    let codes: Vec<String> = common::runtime().block_on(async {
        let mut codes = Vec::new();
        for _ in 0..READ_BURST + 5 {
            let request = http::Request::builder()
                .method("POST")
                .uri(Method::GetPresence.path())
                .header(http::header::AUTHORIZATION, &bearer)
                .header(http::header::CONTENT_TYPE, "application/grpc")
                .body(tonic::body::Body::new(axum::body::Body::from(
                    frame.clone(),
                )))
                .unwrap();
            let response = social.call(request).await.unwrap();
            // A refusal before the handler is a trailers-only response: the status is a header.
            let code = response
                .headers()
                .get("grpc-status")
                .map(|v| v.to_str().unwrap().to_string());
            codes.push(code.unwrap_or_default());
        }
        codes
    });
    let exhausted = (Code::ResourceExhausted as i32).to_string();
    let refused = codes.iter().filter(|c| **c != exhausted).count();
    assert_eq!(refused, READ_BURST as usize, "{codes:?}");
    assert!(
        codes[..refused].iter().all(|c| !c.is_empty() && *c != "0"),
        "{codes:?}"
    );
}

/// The SDK's only steady write, its presence refresh, sits far under the write refill.
#[test]
fn the_sdk_presence_refresh_fits_the_write_bucket() {
    let per_s = 1.0 / PRESENCE_REFRESH_INTERVAL.as_secs_f64();
    let refill_per_s = 1.0 / WRITE_REFILL_S as f64;
    assert!(
        per_s * 10.0 < refill_per_s,
        "{per_s} writes/s against {refill_per_s}"
    );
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
fn every_handler_read_is_charged_in_its_handler() {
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
        .filter(|m| class(*m) == Class::ReadInHandler)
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

// The connection limits run on a paused clock (rule 11). The server and its clients share one
// current-thread runtime whose clock starts paused. A blocking task held for the whole test
// stops tokio moving the clock on by itself while the runtime waits on sockets, so only
// `tokio::time::advance` moves it. Every timer the server uses (`LimitedConn`'s idle, stalled
// write and hard deadlines, tonic's age and call timeout, the accept backoff) is tokio's, so each
// fires at an exact instant of that clock. The clients are non-blocking sockets used from the
// same thread. A wait for the server yields to the runtime until a condition holds; its only
// bound is a guard against a hang, and nothing is asserted on real time.

/// How long a wait for the server may take in real time before the test fails as hung.
const HANG: Duration = Duration::from_secs(10);

/// The runtime turns [`settle`] gives the server at one instant of the paused clock.
const SETTLE: usize = 64;

/// Turns in a row in which the server takes no bytes, before [`never_reads`] counts it stalled.
const QUIET: usize = 64;

/// One millisecond of the paused clock: the timers' resolution.
const MS: Duration = Duration::from_millis(1);

/// Runs `test` on a current-thread runtime whose clock moves only when the test advances it.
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
    let deadline = Instant::now() + HANG;
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < deadline, "{what}");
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

/// What a read that does not wait finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Nothing,
    Bytes,
    End,
    Reset,
}

/// Reads what has arrived on `tcp` into `into`, without waiting.
fn read_now(mut tcp: &TcpStream, into: &mut Vec<u8>) -> Seen {
    let mut buf = [0u8; 4096];
    match tcp.read(&mut buf) {
        Ok(0) => Seen::End,
        Ok(n) => {
            into.extend_from_slice(&buf[..n]);
            Seen::Bytes
        }
        Err(err) if err.kind() == ErrorKind::WouldBlock => Seen::Nothing,
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
            ) =>
        {
            Seen::Reset
        }
        Err(err) => panic!("{err}"),
    }
}

/// Whether the server has closed `tcp`, reading and dropping what has arrived first.
fn is_closed(tcp: &TcpStream) -> bool {
    is_closed_into(tcp, &mut Vec::new())
}

/// A non-blocking connection to `addr`.
fn connect(addr: SocketAddr) -> TcpStream {
    let tcp = TcpStream::connect(addr).unwrap();
    tcp.set_nonblocking(true).unwrap();
    tcp
}

/// A non-blocking connection to `addr` from the loopback address `source`, which the server
/// counts as a source of its own.
async fn connect_from(addr: SocketAddr, source: Ipv4Addr) -> TcpStream {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind(SocketAddr::from((source, 0))).unwrap();
    let tcp = socket.connect(addr).await.unwrap().into_std().unwrap();
    tcp.set_nonblocking(true).unwrap();
    tcp
}

/// Writes all of `bytes`, yielding while the socket is full.
async fn send(mut tcp: &TcpStream, bytes: &[u8]) {
    let mut at = 0;
    wait_for("the server took nothing", || loop {
        match tcp.write(&bytes[at..]) {
            Ok(n) => {
                at += n;
                if at == bytes.len() {
                    return Some(());
                }
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => return None,
            Err(err) => panic!("{err}"),
        }
    })
    .await;
}

/// Reads until a reply's head has arrived, then what came with it; what was read.
async fn reply(tcp: &TcpStream) -> Vec<u8> {
    let mut got = Vec::new();
    wait_for("no reply", || match read_now(tcp, &mut got) {
        Seen::End | Seen::Reset => panic!("closed before a reply: {got:?}"),
        _ if got.len() >= 9 => Some(()),
        _ => None,
    })
    .await;
    settle().await;
    let _ = is_closed_into(tcp, &mut got);
    assert!(
        got.starts_with(b"HTTP/1.1 "),
        "{}",
        String::from_utf8_lossy(&got)
    );
    got
}

/// [`is_closed`], keeping what was read in `into`.
fn is_closed_into(tcp: &TcpStream, into: &mut Vec<u8>) -> bool {
    loop {
        match read_now(tcp, into) {
            Seen::Bytes => {}
            Seen::Nothing => return false,
            Seen::End | Seen::Reset => return true,
        }
    }
}

/// Reads until the server closes `tcp`: what was read, and whether the close was a clean end
/// of stream rather than a reset.
async fn read_to_close(tcp: &TcpStream) -> (Vec<u8>, bool) {
    let mut got = Vec::new();
    let clean = wait_for("never closed", || match read_now(tcp, &mut got) {
        Seen::End => Some(true),
        Seen::Reset => Some(false),
        Seen::Nothing | Seen::Bytes => None,
    })
    .await;
    (got, clean)
}

/// Whether a new connection is served: true when its reply comes, false when the server closes
/// it first because no slot was free.
async fn served(addr: SocketAddr) -> bool {
    served_on(connect(addr)).await
}

/// [`served`], for a connection already made.
async fn served_on(mut tcp: TcpStream) -> bool {
    // Small enough for the socket's buffer: written whole, or refused with the connection.
    let _ = tcp.write(PROBE);
    let mut got = Vec::new();
    wait_for("neither served nor closed", || {
        let seen = read_now(&tcp, &mut got);
        if got.len() >= 9 {
            Some(got.starts_with(b"HTTP/1.1 "))
        } else {
            matches!(seen, Seen::End | Seen::Reset).then_some(false)
        }
    })
    .await
}

/// Waits until a new connection is served (a slot is free), at this instant of the paused
/// clock.
async fn until_served(addr: SocketAddr, what: &str) {
    let deadline = Instant::now() + HANG;
    while !served(addr).await {
        assert!(Instant::now() < deadline, "{what}");
        tokio::task::yield_now().await;
    }
}

/// The services on loopback with `limits`, on the paused runtime, until the value is dropped.
struct Served {
    addr: SocketAddr,
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl Served {
    async fn start(limits: ServeLimits) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            serve_grpc_with(
                listener,
                Arc::new(MemoryStore::new()),
                Arc::new(ManualClock::at_ms(START_MS)),
                Platforms::new(),
                limits,
                async move {
                    let _ = stopped.await;
                },
            )
            .await
            .unwrap();
        });
        Self { addr, _stop: stop }
    }

    /// A connection that has sent one complete HTTP/1.1 request and read its whole reply, so
    /// the server has accepted and served it: its last activity is now.
    async fn open(&self) -> TcpStream {
        self.open_on(connect(self.addr)).await
    }

    /// [`Served::open`], for a connection already made.
    async fn open_on(&self, tcp: TcpStream) -> TcpStream {
        send(&tcp, PROBE).await;
        reply(&tcp).await;
        tcp
    }
}

/// A gRPC-Web call to an unknown path with no token: the authenticator answers it at once.
const PROBE: &[u8] = b"POST /x.Y/Z HTTP/1.1\r\nhost: localhost\r\ncontent-type: application/grpc-web+proto\r\ncontent-length: 0\r\n\r\n";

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

/// A connection whose peer sends pipelined requests and never reads a reply, through a small
/// receive buffer, so the server's writes stall. It returns once the server has taken none of
/// its bytes for [`QUIET`] turns in a row, all at this instant of the paused clock; the
/// connection stays open while the value lives.
async fn never_reads(addr: SocketAddr) -> TcpStream {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    let mut tcp = socket.connect(addr).await.unwrap().into_std().unwrap();
    tcp.set_nonblocking(true).unwrap();
    // One unbroken stream of requests, however the writes split it.
    let many = PROBE.repeat(64);
    let mut at = 0;
    let mut quiet = 0;
    let deadline = Instant::now() + HANG;
    while quiet < QUIET {
        match tcp.write(&many[at..]) {
            Ok(n) => {
                at = (at + n) % many.len();
                quiet = 0;
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                quiet += 1;
                tokio::task::yield_now().await;
            }
            Err(err) => panic!("{err}"),
        }
        assert!(
            Instant::now() < deadline,
            "the server never stopped taking bytes"
        );
    }
    tcp
}

#[test]
fn more_connections_than_the_limit_are_refused() {
    on_paused_clock(|| async {
        let served = Served::start(ServeLimits {
            max_connections: 2,
            max_connections_per_source: 2,
            ..ServeLimits::default()
        })
        .await;
        let first = served.open().await;
        let second = served.open().await;
        // The third is accepted by the kernel and closed by the server before it reads a byte.
        assert!(!self::served(served.addr).await, "a third was served");
        // A slot comes back when a connection closes.
        drop(first);
        until_served(served.addr, "the slot never came back").await;
        drop(second);
    });
}

/// The total cap holds for connections from different sources, each under its source's cap.
/// Linux routes all of `127.0.0.0/8` to loopback; other systems may not.
#[cfg(target_os = "linux")]
#[test]
fn more_connections_than_the_limit_are_refused_across_sources() {
    on_paused_clock(|| async {
        let served = Served::start(ServeLimits {
            max_connections: 2,
            max_connections_per_source: 2,
            ..ServeLimits::default()
        })
        .await;
        let from = |last| Ipv4Addr::new(127, 0, 0, last);
        let first = served
            .open_on(connect_from(served.addr, from(1)).await)
            .await;
        let second = served
            .open_on(connect_from(served.addr, from(2)).await)
            .await;
        let third = connect_from(served.addr, from(3)).await;
        assert!(!served_on(third).await, "a third source was served");
        drop(first);
        let deadline = Instant::now() + HANG;
        while !served_on(connect_from(served.addr, from(3)).await).await {
            assert!(Instant::now() < deadline, "the slot never came back");
            tokio::task::yield_now().await;
        }
        drop(second);
    });
}

#[test]
fn an_idle_connection_is_closed() {
    let idle = Duration::from_millis(300);
    on_paused_clock(|| async {
        let served = Served::start(ServeLimits {
            idle_timeout: idle,
            ..ServeLimits::default()
        })
        .await;
        // The server's last activity is its reply, at this instant.
        let tcp = served.open().await;
        advance(idle - MS).await;
        assert!(!is_closed(&tcp), "closed before its idle time");
        advance(2 * MS).await;
        wait_for("open past its idle time", || is_closed(&tcp).then_some(())).await;
    });
}

#[test]
fn a_request_sent_just_before_the_age_gets_its_whole_reply() {
    let age = Duration::from_millis(500);
    on_paused_clock(|| async {
        let served = Served::start(ServeLimits {
            max_connection_age: age,
            max_connection_age_grace: Duration::from_secs(5),
            ..ServeLimits::default()
        })
        .await;
        // Served once, so the server has the connection; then a call's head, with its body
        // held back past the age: the call is in flight at the age.
        let tcp = served.open().await;
        send(&tcp, &login_head()).await;
        settle().await;
        advance(age + Duration::from_millis(100)).await;
        assert!(!is_closed(&tcp), "closed at its age with a call in flight");
        send(&tcp, &EMPTY_FRAME).await;
        // The whole reply, then a clean close: the connection was shut down gracefully.
        let (reply, clean) = read_to_close(&tcp).await;
        let text = String::from_utf8_lossy(&reply);
        assert!(clean, "a reset, not a clean end of stream: {text}");
        assert!(text.starts_with("HTTP/1.1 200"), "{text}");
        assert!(text.contains("grpc-status"), "{text}");
        assert!(
            text.to_ascii_lowercase().contains("connection: close"),
            "{text}"
        );
    });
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
    let age = limits.max_connection_age;
    let hard = limits.hard_close_after();
    assert_eq!(hard, Duration::from_millis(1500));
    on_paused_clock(|| async {
        let served = Served::start(limits).await;
        let _stalled = never_reads(served.addr).await;
        // It holds the only slot before its age, at its age (a graceful close cannot finish
        // while its writes are stalled), and until its grace is up.
        assert!(!self::served(served.addr).await, "the slot was free");
        advance(age).await;
        assert!(!self::served(served.addr).await, "free at its age");
        advance(hard - age - MS).await;
        assert!(
            !self::served(served.addr).await,
            "free before its grace was up"
        );
        // And gives it back at its age and grace.
        advance(2 * MS).await;
        until_served(served.addr, "the slot never came back").await;
    });
}

#[test]
fn a_write_the_peer_never_takes_closes_after_the_idle_time() {
    let idle = Duration::from_millis(400);
    on_paused_clock(|| async {
        let served = Served::start(ServeLimits {
            max_connections: 1,
            max_connections_per_source: 1,
            idle_timeout: idle,
            ..ServeLimits::default()
        })
        .await;
        // The server's writes stall now. Its age is 30 minutes: only the stalled write can end
        // it.
        let _stalled = never_reads(served.addr).await;
        assert!(!self::served(served.addr).await, "the slot was free");
        advance(idle - MS).await;
        assert!(
            !self::served(served.addr).await,
            "free before the idle time"
        );
        advance(2 * MS).await;
        until_served(served.addr, "the slot never came back").await;
    });
}

#[test]
fn a_busy_connection_past_its_age_is_closed() {
    let age = Duration::from_millis(300);
    on_paused_clock(|| async {
        let served = Served::start(ServeLimits {
            max_connection_age: age,
            max_connection_age_grace: Duration::from_millis(100),
            call_timeout: Duration::from_millis(100),
            ..ServeLimits::default()
        })
        .await;
        // Busy, so the idle timeout plays no part: a request every 50 ms up to its age.
        let busy = served.open().await;
        let step = Duration::from_millis(50);
        let mut at = Duration::ZERO;
        while at + step < age {
            advance(step).await;
            at += step;
            send(&busy, PROBE).await;
            reply(&busy).await;
        }
        advance(age - at - MS).await;
        assert!(!is_closed(&busy), "closed before its age");
        advance(2 * MS).await;
        wait_for("open past its age", || is_closed(&busy).then_some(())).await;
    });
}
