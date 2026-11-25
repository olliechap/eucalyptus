//! Network and session events (TELE-04): the registry's golden and vocabularies, the personal
//! data lint on addresses, the reporters' cadence, deltas, consent and aggregation, and an
//! upload to the local ingest that carries no address, port or id.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use euc_reflect::settings::SettingValue;
use euc_telemetry::*;

fn settings(consent: Consent, perf_hz: u32) -> TelemetrySettings {
    TelemetrySettings {
        consent,
        upload: true,
        perf_hz,
        ..TelemetrySettings::default()
    }
}

fn client(consent: Consent, perf_hz: u32) -> TelemetryClient {
    TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        settings(consent, perf_hz),
        BuildId(0xb1),
        SessionId(7),
    )
}

type Props = BTreeMap<String, Prop>;

/// Everything in the ring, as (event name, props by name), oldest first.
fn taken(c: &TelemetryClient) -> Vec<(String, Props)> {
    c.sink()
        .drain(usize::MAX)
        .into_iter()
        .map(|e| {
            let schema = c.registry().schema(e.name).unwrap();
            let props = schema
                .props
                .iter()
                .map(|(n, _)| n.clone())
                .zip(e.props)
                .collect();
            (schema.name.clone(), props)
        })
        .collect()
}

fn int(props: &Props, name: &str) -> i64 {
    match &props[name] {
        Prop::Int(i) => *i,
        other => panic!("{name} is {other:?}"),
    }
}

fn float(props: &Props, name: &str) -> f64 {
    match &props[name] {
        Prop::Float(f) => *f,
        other => panic!("{name} is {other:?}"),
    }
}

fn text<'a>(props: &'a Props, name: &str) -> &'a str {
    match &props[name] {
        Prop::Str(s) => s,
        other => panic!("{name} is {other:?}"),
    }
}

fn link(rtt_ms: f32, up: u64, down: u64, resends: u64) -> LinkSample {
    LinkSample {
        rtt_ms,
        jitter_ms: 2.5,
        loss_pct: 1.5,
        up_bytes: up,
        down_bytes: down,
        resends,
        mtu: 1200,
        up_bytes_per_s: 4_000,
        down_bytes_per_s: 9_000,
    }
}

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/engine_events.json")
}

/// The engine registry as checked in. A change to an event is a change to this file, which a
/// person reviews: `EUC_BLESS=1` rewrites it. A game's dashboards and the ingest's stored rows
/// read props by position, so the next test holds what blessing may not change.
#[test]
fn the_engine_registry_matches_its_golden() {
    let registry = EventRegistry::engine().unwrap();
    let now = serde_json::to_string_pretty(registry.schemas()).unwrap() + "\n";
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        std::fs::create_dir_all(golden().parent().unwrap()).unwrap();
        std::fs::write(golden(), &now).unwrap();
    }
    let kept = std::fs::read_to_string(golden()).unwrap_or_default();
    assert!(
        kept == now,
        "the engine event registry changed; review it and run with EUC_BLESS=1\n{now}"
    );
}

/// Append-only, and not from the golden, so blessing cannot hide a break. Every event that has
/// shipped keeps its place, its consent class and its account flag; its props keep their order
/// and kinds at the front; and each closed value list keeps its values at the front. New props,
/// values and events go after them. Add a row here in the change that ships an event.
#[test]
fn shipped_events_only_ever_grow_at_the_end() {
    use PropKind::{Bool, Float, Int, Str};
    struct Shipped {
        name: &'static str,
        class: EventClass,
        account: bool,
        props: &'static [(&'static str, PropKind)],
        values: &'static [(&'static str, &'static [&'static str])],
    }
    let shipped: [Shipped; 13] = [
        Shipped {
            name: "perf.frame",
            class: EventClass::Perf,
            account: false,
            props: &[
                ("frame_ms", Float),
                ("hitch", Bool),
                ("cell", Int),
                ("tick_us", Int),
                ("down_bytes", Int),
            ],
            values: &[],
        },
        Shipped {
            name: "perf.hitch",
            class: EventClass::Perf,
            account: false,
            props: &[("frame_ms", Float), ("budget_ms", Float), ("cell", Int)],
            values: &[],
        },
        Shipped {
            name: "net.stats",
            class: EventClass::Perf,
            account: false,
            props: &[
                ("rtt_ms", Float),
                ("loss_pct", Float),
                ("down_bytes", Int),
                ("up_bytes", Int),
                ("jitter_ms", Float),
                ("resends", Int),
                ("mtu", Int),
                ("window_ms", Int),
            ],
            values: &[],
        },
        Shipped {
            name: "session.start",
            class: EventClass::Session,
            account: true,
            props: &[("mode", Str)],
            values: &[],
        },
        Shipped {
            name: "session.end",
            class: EventClass::Session,
            account: true,
            props: &[("seconds", Float), ("crashed", Bool)],
            values: &[],
        },
        Shipped {
            name: "crash",
            class: EventClass::Crash,
            account: false,
            props: &[("top_frame", Str), ("frames", Int)],
            values: &[],
        },
        Shipped {
            name: "settings.applied",
            class: EventClass::Session,
            account: false,
            props: &[
                ("preset", Str),
                ("width", Int),
                ("height", Int),
                ("upscaler", Str),
                ("frame_cap", Str),
                ("hdr", Bool),
                ("device_kind", Str),
            ],
            values: &[],
        },
        Shipped {
            name: "net.connect",
            class: EventClass::Session,
            account: false,
            props: &[("handshake_ms", Int), ("mtu", Int)],
            values: &[],
        },
        Shipped {
            name: "net.disconnect",
            class: EventClass::Session,
            account: false,
            props: &[("reason", Str), ("seconds", Float)],
            values: &[(
                "reason",
                &[
                    "timeout",
                    "closed",
                    "removed",
                    "token_expired",
                    "protocol_error",
                    "server_full",
                    "layout_mismatch",
                    "other",
                ],
            )],
        },
        Shipped {
            name: "net.prediction",
            class: EventClass::Perf,
            account: false,
            props: &[
                ("rollbacks", Int),
                ("resimulated", Int),
                ("resyncs", Int),
                ("too_old", Int),
                ("interp_starved_pct", Float),
                ("interp_delay_ms", Float),
                ("window_ms", Int),
            ],
            values: &[],
        },
        Shipped {
            name: "net.server",
            class: EventClass::Perf,
            account: false,
            props: &[
                ("connections", Int),
                ("bots", Int),
                ("rtt_p50_ms", Float),
                ("rtt_p95_ms", Float),
                ("loss_pct", Float),
                ("up_bytes", Int),
                ("down_bytes", Int),
                ("connects", Int),
                ("disconnects", Int),
                ("timeouts", Int),
            ],
            values: &[],
        },
        Shipped {
            name: "online.session",
            class: EventClass::Session,
            account: false,
            props: &[
                ("action", Str),
                ("mode_id", Int),
                ("region", Str),
                ("players", Int),
                ("wait_ms", Int),
            ],
            values: &[("action", &["create", "join", "matched", "leave", "end"])],
        },
        Shipped {
            name: "online.error",
            class: EventClass::Session,
            account: false,
            props: &[
                ("service", Str),
                ("call", Str),
                ("kind", Str),
                ("status", Str),
            ],
            values: &[
                (
                    "service",
                    &[
                        "accounts",
                        "parties",
                        "social",
                        "matchmaker",
                        "sessions",
                        "regions",
                    ],
                ),
                (
                    "call",
                    &[
                        "login",
                        "get_profile",
                        "get_profile_bytes",
                        "put_profile_bytes",
                        "export_account",
                        "delete_account",
                        "create_party",
                        "get_party",
                        "invite_to_party",
                        "list_invites",
                        "accept_invite",
                        "decline_invite",
                        "leave_party",
                        "kick_member",
                        "set_presence",
                        "get_presence",
                        "block",
                        "unblock",
                        "list_blocked",
                        "queue",
                        "accept",
                        "create_private_session",
                        "join_session",
                        "get_session",
                        "end_session",
                        "list_regions",
                    ],
                ),
                (
                    "kind",
                    &[
                        "status",
                        "timeout",
                        "transport",
                        "bad_reply",
                        "not_logged_in",
                        "cancelled",
                    ],
                ),
                (
                    "status",
                    &[
                        "none",
                        "cancelled",
                        "unknown",
                        "invalid_argument",
                        "deadline_exceeded",
                        "not_found",
                        "already_exists",
                        "permission_denied",
                        "resource_exhausted",
                        "failed_precondition",
                        "aborted",
                        "out_of_range",
                        "unimplemented",
                        "internal",
                        "unavailable",
                        "data_loss",
                        "unauthenticated",
                    ],
                ),
            ],
        },
    ];
    let registry = EventRegistry::engine().unwrap();
    let schemas = registry.schemas();
    assert!(
        schemas.len() >= shipped.len(),
        "a shipped event was removed"
    );
    for (i, want) in shipped.iter().enumerate() {
        let schema = &schemas[i];
        let name = want.name;
        assert_eq!(schema.name, name, "event {i} moved");
        assert_eq!(schema.class, want.class, "{name} changed consent class");
        assert_eq!(
            schema.account, want.account,
            "{name}'s account flag changed"
        );
        let head: Vec<(&str, PropKind)> = schema
            .props
            .iter()
            .take(want.props.len())
            .map(|(n, k)| (n.as_str(), *k))
            .collect();
        assert_eq!(head, want.props, "{name}'s shipped props changed");
        for (prop, values) in want.values {
            let now = schema
                .allowed(prop)
                .unwrap_or_else(|| panic!("{name}.{prop} lost its value list"));
            let head: Vec<&str> = now.iter().take(values.len()).map(String::as_str).collect();
            assert_eq!(head, *values, "{name}.{prop}'s shipped values changed");
        }
    }
    // `settings.applied` is fixed at seven by player settings (SET-07).
    assert_eq!(schemas[6].props.len(), 7);
}

/// The registry's closed lists are exactly what the reporters can write, both ways: a value
/// the code can emit is declared, and nothing is declared that the code cannot emit.
#[test]
fn the_closed_vocabularies_are_the_reporters_enums() {
    let registry = EventRegistry::engine().unwrap();
    let allowed = |event: &str, prop: &str| -> Vec<String> {
        let schema = registry.schema(registry.id(event).unwrap()).unwrap();
        let mut v = schema.allowed(prop).unwrap().to_vec();
        v.sort();
        v
    };
    let sorted = |mut v: Vec<&str>| {
        v.sort_unstable();
        v.dedup();
        v.into_iter().map(String::from).collect::<Vec<_>>()
    };
    assert_eq!(
        allowed("net.disconnect", "reason"),
        sorted(DisconnectCode::ALL.iter().map(|c| c.as_str()).collect())
    );
    assert_eq!(
        allowed("online.session", "action"),
        sorted(SessionAction::ALL.iter().map(|c| c.as_str()).collect())
    );
    assert_eq!(
        allowed("online.error", "call"),
        sorted(OnlineCall::ALL.iter().map(|c| c.as_str()).collect())
    );
    assert_eq!(
        allowed("online.error", "call").len(),
        26,
        "no two calls share a name"
    );
    assert_eq!(
        allowed("online.error", "service"),
        sorted(
            OnlineCall::ALL
                .iter()
                .map(|c| c.service().as_str())
                .collect()
        )
    );
    assert_eq!(
        allowed("online.error", "status"),
        sorted(OnlineStatus::ALL.iter().map(|c| c.as_str()).collect())
    );
    let failures = [
        OnlineFailure::Status(OnlineStatus::Unavailable),
        OnlineFailure::Timeout,
        OnlineFailure::Transport,
        OnlineFailure::BadReply,
        OnlineFailure::NotLoggedIn,
        OnlineFailure::Cancelled,
    ];
    assert_eq!(
        allowed("online.error", "kind"),
        sorted(failures.iter().map(|f| f.kind()).collect())
    );
    // Every gRPC code has a status, and an unknown one is `unknown`, never a number.
    for code in 0..=16 {
        assert!(OnlineStatus::ALL.contains(&OnlineStatus::from_grpc(code)));
    }
    assert_eq!(OnlineStatus::from_grpc(2), OnlineStatus::Unknown);
    assert_eq!(OnlineStatus::from_grpc(99), OnlineStatus::Unknown);
    // `region` is the one string a caller supplies, and it is not a closed list.
    let session = registry
        .schema(registry.id("online.session").unwrap())
        .unwrap();
    assert!(session.allowed("region").is_none());
    assert!(!session.account, "a session event names no account");
}

const ADDRESSES: [&str; 12] = [
    "203.0.113.9",
    "203.0.113.9:7777",
    "10.0.0.1:65535",
    "2001:db8::1",
    "[2001:db8::1]",
    "[2001:db8::1]:7777",
    "fe80::1%eth0",
    "[fe80::1%eth0]:7777",
    "::ffff:203.0.113.9",
    "[::ffff:203.0.113.9]:7777",
    "::1",
    "[::1]:40000",
];

const NOT_ADDRESSES: [&str; 8] = [
    "eu-west",
    "1.2.3",
    "12:30",
    "1.99.0:beta",
    "refresh_minus_3",
    "g::h",
    "taau",
    "matched",
];

/// An address, with or without a port, zone or brackets, is refused where an event is built
/// and where ingest reads one; version numbers and times are not mistaken for one.
#[test]
fn an_address_is_refused_at_build_and_at_ingest() {
    let registry = EventRegistry::engine().unwrap();
    for bad in ADDRESSES {
        assert!(looks_personal_value(bad), "{bad} passed the lint");
        // `region` is free text to the lint, and `mode` is too.
        let built = registry.event(
            "session.start",
            0.0,
            SessionId(1),
            None,
            BuildId(1),
            &[("mode", Prop::Str(bad.into()))],
        );
        assert!(
            matches!(built, Err(TelemetryError::Personal { .. })),
            "{bad} was built into an event"
        );
        let wire = serde_json::json!({
            "name": "online.session", "time_s": 0.0, "session": 1, "build": BuildId(1).to_string(),
            "props": {"action": "join", "mode_id": 1, "region": bad, "players": 2, "wait_ms": 0},
        });
        assert!(
            matches!(
                registry.from_json(&wire),
                Err(TelemetryError::Personal { .. })
            ),
            "ingest read {bad}"
        );
    }
    for fine in NOT_ADDRESSES {
        assert!(
            !looks_personal_value(fine),
            "{fine} was taken for an address"
        );
    }
}

/// A value outside a prop's declared list is refused at build and at ingest, so a code prop
/// cannot carry an id or a message.
#[test]
fn a_value_off_the_declared_list_is_refused() {
    let registry = EventRegistry::engine().unwrap();
    let build = |reason: &str| {
        registry.event(
            "net.disconnect",
            0.0,
            SessionId(1),
            None,
            BuildId(1),
            &[
                ("reason", Prop::Str(reason.into())),
                ("seconds", Prop::Float(1.0)),
            ],
        )
    };
    assert!(build("timeout").is_ok());
    for bad in ["kicked", "banned", "Timeout", "conn 0x51a2", ""] {
        assert!(
            matches!(build(bad), Err(TelemetryError::BadProps { .. })),
            "{bad:?} was accepted"
        );
    }
    let wire = |status: &str| {
        serde_json::json!({
            "name": "online.error", "time_s": 0.0, "session": 1, "build": BuildId(1).to_string(),
            "props": {"service": "sessions", "call": "join_session", "kind": "status",
                      "status": status},
        })
    };
    assert!(registry.from_json(&wire("not_found")).is_ok());
    assert!(registry.from_json(&wire("session 9f31 not found")).is_err());
    // A registry cannot declare values for a prop it does not have, or for a number.
    for bad in [
        r#"[(name: "g.a", owner: "game", class: Gameplay, props: [("n", Int)], values: [("n", ["1"])])]"#,
        r#"[(name: "g.a", owner: "game", class: Gameplay, props: [("s", Str)], values: [("t", ["a"])])]"#,
        r#"[(name: "g.a", owner: "game", class: Gameplay, props: [("s", Str)], values: [("s", [])])]"#,
        r#"[(name: "g.a", owner: "game", class: Gameplay, props: [("s", Str)], values: [("s", ["203.0.113.9"])])]"#,
    ] {
        let mut r = EventRegistry::engine().unwrap();
        assert!(r.extend(bad).is_err(), "{bad}");
    }
}

/// `net.stats` and `net.prediction` leave once per `1 / telemetry.perf_hz` seconds whatever
/// the frame rate, each over the window since the last, with counts as deltas and gauges as
/// they stand.
#[test]
fn a_client_samples_at_perf_hz_with_deltas_over_the_window() {
    for (perf_hz, expect) in [(1u32, 3usize), (4, 12)] {
        let c = client(Consent::Full, perf_hz);
        let mut r = NetReporter::new();
        r.connecting(0.0);
        assert_eq!(r.connected(&c, 0.0, 1200), Ok(true));
        // 3 s at 120 frames a second; the link sends 50 bytes a frame.
        for frame in 0..=360u64 {
            let now = frame as f64 / 120.0;
            if !r.due(&c, now) {
                continue;
            }
            let l = link(40.0, frame * 50, frame * 100, frame / 60);
            let p = PredictionSample {
                rollbacks: frame / 30,
                resimulated: frame / 10,
                resyncs: 0,
                too_old: 0,
                interp_frames: frame,
                interp_starved: frame / 2,
                interp_delay_ms: 66.0,
            };
            r.sample(&c, now, &l, Some(&p));
        }
        let events = taken(&c);
        let stats: Vec<&Props> = events
            .iter()
            .filter(|(n, _)| n == "net.stats")
            .map(|(_, p)| p)
            .collect();
        let prediction: Vec<&Props> = events
            .iter()
            .filter(|(n, _)| n == "net.prediction")
            .map(|(_, p)| p)
            .collect();
        assert_eq!(
            (stats.len(), prediction.len()),
            (expect, expect),
            "perf_hz {perf_hz}"
        );
        let frames = 120 / u64::from(perf_hz);
        for s in &stats {
            assert_eq!(int(s, "window_ms"), 1000 / i64::from(perf_hz));
            assert_eq!(
                int(s, "up_bytes") as u64,
                frames * 50,
                "a delta, not a total"
            );
            assert_eq!(int(s, "down_bytes") as u64, frames * 100);
            assert_eq!(int(s, "mtu"), 1200);
            assert_eq!(float(s, "rtt_ms"), 40.0);
            assert_eq!(float(s, "jitter_ms"), 2.5);
            assert_eq!(
                float(s, "loss_pct"),
                1.5,
                "transport's own 5 s figure, as it stands"
            );
        }
        assert_eq!(stats.iter().map(|s| int(s, "resends")).sum::<i64>(), 6);
        for p in &prediction {
            assert_eq!(int(p, "window_ms"), 1000 / i64::from(perf_hz));
            assert_eq!(int(p, "rollbacks") as u64, frames / 30);
            assert_eq!(int(p, "resimulated") as u64, frames / 10);
            assert_eq!(float(p, "interp_starved_pct"), 50.0);
            assert_eq!(float(p, "interp_delay_ms"), 66.0);
        }
    }
}

/// Without prediction (a spectator, a menu connection) only the link is reported.
#[test]
fn a_client_that_does_not_predict_reports_only_its_link() {
    let c = client(Consent::Full, 1);
    let mut r = NetReporter::new();
    for t in 0..3 {
        r.sample(&c, f64::from(t), &link(20.0, 0, 0, 0), None);
    }
    let names: Vec<String> = taken(&c).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["net.stats", "net.stats"]);
}

/// A connection's own events: the handshake is measured, the disconnect says how long it
/// lasted, and after a reconnect the counters start again without a negative or doubled delta.
#[test]
fn connect_disconnect_and_a_reconnect_keep_their_counts_straight() {
    let c = client(Consent::Full, 1);
    let mut r = NetReporter::new();
    r.connecting(10.0);
    r.connected(&c, 10.25, 1200).unwrap();
    r.sample(&c, 10.25, &link(30.0, 100, 100, 0), None);
    r.sample(&c, 11.25, &link(30.0, 5_100, 9_100, 3), None);
    r.disconnected(&c, 70.25, DisconnectCode::Timeout).unwrap();
    // The new connection's totals start below the old one's.
    r.connecting(71.0);
    r.connected(&c, 71.5, 1400).unwrap();
    r.sample(&c, 71.5, &link(30.0, 40, 60, 0), None);
    r.sample(&c, 72.5, &link(30.0, 240, 660, 1), None);
    r.disconnected(&c, 80.0, DisconnectCode::Closed).unwrap();
    // Never connected: refused at the door.
    r.connecting(81.0);
    r.disconnected(&c, 81.5, DisconnectCode::ServerFull)
        .unwrap();
    let events = taken(&c);
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "net.connect",
            "net.stats",
            "net.disconnect",
            "net.connect",
            "net.stats",
            "net.disconnect",
            "net.disconnect"
        ]
    );
    assert_eq!(int(&events[0].1, "handshake_ms"), 250);
    assert_eq!(int(&events[0].1, "mtu"), 1200);
    assert_eq!(
        (int(&events[1].1, "up_bytes"), int(&events[1].1, "resends")),
        (5_000, 3)
    );
    assert_eq!(text(&events[2].1, "reason"), "timeout");
    assert_eq!(float(&events[2].1, "seconds"), 60.0);
    assert_eq!(int(&events[3].1, "handshake_ms"), 500);
    assert_eq!(int(&events[3].1, "mtu"), 1400);
    assert_eq!(
        (
            int(&events[4].1, "up_bytes"),
            int(&events[4].1, "down_bytes"),
            int(&events[4].1, "resends")
        ),
        (200, 600, 1),
        "the first window after a reconnect starts at the new connection's totals"
    );
    assert_eq!(text(&events[5].1, "reason"), "closed");
    assert_eq!(text(&events[6].1, "reason"), "server_full");
    assert_eq!(float(&events[6].1, "seconds"), 0.0);
    // Totals that fall mid-window (a link replaced without a connect call) count from zero.
    let mut r = NetReporter::new();
    r.sample(&c, 0.0, &link(1.0, 900, 900, 9), None);
    r.sample(&c, 1.0, &link(1.0, 30, 40, 2), None);
    let events = taken(&c);
    assert_eq!(
        (
            int(&events[0].1, "up_bytes"),
            int(&events[0].1, "down_bytes"),
            int(&events[0].1, "resends")
        ),
        (30, 40, 2)
    );
}

fn drive_everything(c: &TelemetryClient) -> usize {
    let mut r = NetReporter::new();
    r.connecting(0.0);
    let _ = r.connected(c, 0.1, 1200);
    let p = PredictionSample::default();
    let mut kept = 0;
    for t in 0..4 {
        kept += r.sample(c, f64::from(t), &link(20.0, 0, 0, 0), Some(&p));
    }
    let _ = NetReporter::session(
        c,
        4.0,
        &SessionEvent {
            action: SessionAction::Matched,
            mode_id: 3,
            region: "eu-west",
            players: 8,
            wait_ms: 4_200,
        },
    );
    let _ = NetReporter::online_error(c, 4.0, OnlineCall::Queue, OnlineFailure::Timeout);
    let _ = r.disconnected(c, 5.0, DisconnectCode::Closed);
    let mut s = ServerNetReporter::new();
    s.connected();
    kept += usize::from(s.report(c, 5.0, [link(20.0, 0, 0, 0)], 2));
    kept
}

/// Unasked, declined and crash-only consent keep nothing; full consent keeps all of it; and
/// lowering consent afterwards drops what the ring held.
#[test]
fn nothing_is_kept_without_full_consent() {
    for consent in [Consent::Unasked, Consent::None, Consent::Crashes] {
        let c = client(consent, 1);
        assert_eq!(drive_everything(&c), 0, "{consent:?}");
        assert!(c.sink().is_empty(), "{consent:?} kept a network event");
    }
    // Upload switched off overrides the player's consent.
    let mut off = client(Consent::Full, 1);
    off.apply_settings(TelemetrySettings {
        upload: false,
        ..settings(Consent::Full, 1)
    });
    assert_eq!(drive_everything(&off), 0);
    assert!(off.sink().is_empty());

    let mut c = client(Consent::Full, 1);
    assert_eq!(
        drive_everything(&c),
        7,
        "3 windows of stats and prediction, 1 server"
    );
    assert_eq!(
        c.sink().len(),
        11,
        "and connect, session, error, disconnect"
    );
    c.apply_settings(settings(Consent::Crashes, 1));
    assert!(
        c.sink().is_empty(),
        "lowering consent purges network events"
    );
}

/// A window never covers time the player had not consented to: withdrawing consent drops the
/// open window, and giving it again starts a new one.
#[test]
fn a_window_never_covers_time_without_consent() {
    let mut c = client(Consent::Full, 1);
    let mut r = NetReporter::new();
    r.sample(&c, 0.0, &link(20.0, 0, 0, 0), None);
    c.apply_settings(settings(Consent::None, 1));
    r.sample(&c, 1.0, &link(20.0, 10_000, 0, 0), None);
    r.sample(&c, 5.0, &link(20.0, 50_000, 0, 0), None);
    c.apply_settings(settings(Consent::Full, 1));
    r.sample(&c, 6.0, &link(20.0, 60_000, 0, 0), None);
    assert!(
        c.sink().is_empty(),
        "the first consented sample only starts the window"
    );
    r.sample(&c, 7.0, &link(20.0, 61_000, 0, 0), None);
    let events = taken(&c);
    assert_eq!(events.len(), 1);
    assert_eq!(int(&events[0].1, "up_bytes"), 1_000);
    assert_eq!(int(&events[0].1, "window_ms"), 1_000);
}

/// `online.session`: the wait is reported only for a match, and a region that is not a region
/// id is refused, so the field cannot carry an address or anything else.
#[test]
fn a_session_event_carries_a_region_id_and_no_wait_unless_matched() {
    let c = client(Consent::Full, 1);
    let event = |action, region| SessionEvent {
        action,
        mode_id: 2,
        region,
        players: 4,
        wait_ms: 3_000,
    };
    assert_eq!(
        NetReporter::session(&c, 0.0, &event(SessionAction::Matched, "eu-west")),
        Ok(true)
    );
    assert_eq!(
        NetReporter::session(&c, 0.0, &event(SessionAction::Join, "eu-west")),
        Ok(true)
    );
    for bad in [
        "",
        "EU West",
        "203.0.113.9:7777",
        "eu-west/7f3a",
        "sess_01HZX",
    ] {
        assert_eq!(
            NetReporter::session(&c, 0.0, &event(SessionAction::Join, bad)),
            Err(TelemetryError::BadRegion(bad.to_string())),
        );
    }
    let events = taken(&c);
    assert_eq!(events.len(), 2);
    assert_eq!(text(&events[0].1, "action"), "matched");
    assert_eq!(int(&events[0].1, "wait_ms"), 3_000);
    assert_eq!(text(&events[1].1, "region"), "eu-west");
    assert_eq!(int(&events[1].1, "wait_ms"), 0);
    assert_eq!(
        (int(&events[1].1, "mode_id"), int(&events[1].1, "players")),
        (2, 4)
    );
}

#[test]
fn an_online_error_is_codes_only() {
    let c = client(Consent::Full, 1);
    NetReporter::online_error(
        &c,
        0.0,
        OnlineCall::JoinSession,
        OnlineFailure::Status(OnlineStatus::NotFound),
    )
    .unwrap();
    NetReporter::online_error(&c, 0.0, OnlineCall::Login, OnlineFailure::Transport).unwrap();
    let events = taken(&c);
    let row = |p: &Props| {
        [
            text(p, "service").to_string(),
            text(p, "call").to_string(),
            text(p, "kind").to_string(),
            text(p, "status").to_string(),
        ]
    };
    assert_eq!(
        row(&events[0].1),
        ["sessions", "join_session", "status", "not_found"]
    );
    assert_eq!(
        row(&events[1].1),
        ["accounts", "login", "transport", "none"]
    );
}

fn server_report(rtts: &[f32], bots: u32) -> Props {
    let c = client(Consent::Full, 1);
    let mut s = ServerNetReporter::new();
    assert!(s.report(&c, 0.0, rtts.iter().map(|r| link(*r, 0, 0, 0)), bots));
    taken(&c).remove(0).1
}

/// `net.server` is one row for every link: nearest-rank percentiles, the mean loss, summed
/// rates, and nothing per connection.
#[test]
fn a_server_reports_its_links_together() {
    // 1..=20 ms, shuffled: p50 is the 10th value and p95 the 19th.
    let rtts: Vec<f32> = (0..20).map(|i| ((i * 7) % 20 + 1) as f32).collect();
    let p = server_report(&rtts, 0);
    assert_eq!(int(&p, "connections"), 20);
    assert_eq!(
        (float(&p, "rtt_p50_ms"), float(&p, "rtt_p95_ms")),
        (10.0, 19.0)
    );
    assert_eq!(float(&p, "loss_pct"), 1.5);
    assert_eq!(
        (int(&p, "up_bytes"), int(&p, "down_bytes")),
        (80_000, 180_000)
    );
    // 5 links: p50 is the 3rd and p95 the 5th.
    let p = server_report(&[50.0, 10.0, 40.0, 20.0, 30.0], 0);
    assert_eq!(
        (float(&p, "rtt_p50_ms"), float(&p, "rtt_p95_ms")),
        (30.0, 50.0)
    );
    // Under five connections every per-link figure would be one player's own: reported as 0
    // (TELE-17: the loss and the byte sums too, not only the percentiles).
    for n in 0..MIN_PERCENTILE_CONNECTIONS {
        let p = server_report(&vec![33.0; n], 0);
        assert_eq!(int(&p, "connections"), n as i64);
        assert_eq!(
            (float(&p, "rtt_p50_ms"), float(&p, "rtt_p95_ms")),
            (0.0, 0.0),
            "{n}"
        );
        assert_eq!(float(&p, "loss_pct"), 0.0, "{n}");
        assert_eq!((int(&p, "up_bytes"), int(&p, "down_bytes")), (0, 0), "{n}");
    }
    let empty = server_report(&[], 0);
    assert_eq!(float(&empty, "loss_pct"), 0.0, "no links is 0, not NaN");
}

/// Five clients and twelve bots: the bots are counted and are in no player figure.
#[test]
fn bots_are_counted_apart_from_players() {
    let p = server_report(&[20.0, 30.0, 40.0, 50.0, 60.0], 12);
    assert_eq!((int(&p, "connections"), int(&p, "bots")), (5, 12));
    assert_eq!(
        int(&p, "up_bytes"),
        20_000,
        "five links' bytes, not seventeen"
    );
    assert_eq!(float(&p, "loss_pct"), 1.5);
}

/// Once a second whatever the tick rate, with the connects, disconnects and timeouts since the
/// last report; a server emits no event about one connection.
#[test]
fn a_server_reports_once_a_second_and_never_per_connection() {
    let c = client(Consent::Full, 30);
    let mut s = ServerNetReporter::new();
    let links = || (0..6).map(|i| link(10.0 + i as f32, 0, 0, 0));
    for tick in 0..=180u32 {
        let now = f64::from(tick) / 60.0;
        if tick == 10 || tick == 20 || tick == 100 {
            s.connected();
        }
        if tick == 30 {
            s.disconnected(DisconnectCode::Timeout);
        }
        if tick == 110 {
            s.disconnected(DisconnectCode::Removed);
        }
        if s.due(now) {
            s.report(&c, now, links(), 0);
        } else {
            assert!(!s.report(&c, now, links(), 0), "nothing between reports");
        }
    }
    let events = taken(&c);
    assert!(
        events.iter().all(|(n, _)| n == "net.server"),
        "only the aggregate"
    );
    let counts: Vec<(i64, i64, i64)> = events
        .iter()
        .map(|(_, p)| {
            (
                int(p, "connects"),
                int(p, "disconnects"),
                int(p, "timeouts"),
            )
        })
        .collect();
    assert_eq!(counts, [(0, 0, 0), (2, 1, 1), (1, 1, 0), (0, 0, 0)]);
}

fn ok(_: &str, _: &SettingValue) -> Result<(), String> {
    Ok(())
}

/// Every network and session event, uploaded to the local ingest: what is stored has exactly
/// the registry's props and no address, port, id or free text anywhere in it.
#[test]
fn what_reaches_ingest_has_no_address_or_id() {
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let mut c = client(Consent::Full, 1);
    c.set_uploader(Uploader::new(
        Box::new(HttpTransport::loopback(server.addr()).unwrap()),
        None,
    ));
    assert_eq!(drive_everything(&c), 7);
    let upload = c.tick(100.0, ok).upload.unwrap();
    assert_eq!((upload.events_sent, upload.refused), (11, 0));
    let store = server.store();
    assert_eq!((store.events().len(), store.rejected), (11, 0));
    let registry = EventRegistry::engine().unwrap();
    for e in store.events() {
        let schema = registry.schema(e.name).unwrap();
        assert!(e.account.is_none(), "{} carries an account", schema.name);
        assert_eq!(e.session, SessionId(7), "telemetry's own session id");
        assert_eq!(e.props.len(), schema.props.len());
        for ((name, _), value) in schema.props.iter().zip(&e.props) {
            assert!(!looks_personal_name(name), "{}.{name}", schema.name);
            for banned in [
                "addr",
                "port",
                "ip",
                "conn",
                "client",
                "ticket",
                "session_id",
                "id",
            ] {
                assert!(
                    name != banned && !name.ends_with(&format!("_{banned}")) || name == "mode_id",
                    "{}.{name} names an address or an id",
                    schema.name
                );
            }
            if let Prop::Str(s) = value {
                let listed = schema
                    .allowed(name)
                    .is_some_and(|a| a.iter().any(|v| v == s));
                assert!(
                    listed || (name == "region" && valid_region(s)),
                    "{}.{name} = {s:?} is free text",
                    schema.name
                );
            }
        }
    }
}

/// TELE-04's R4, left for the wiring (TELE-17): a dedicated server's telemetry session id is
/// random per process run, the same all run, and never the online session id, which reaches a
/// server as anti-cheat's match id; `net.server` carries no id of its own.
#[test]
fn a_servers_session_is_its_runs_and_never_the_online_session() {
    let run = SessionId::for_this_run();
    assert_eq!(SessionId::for_this_run(), run, "one id for the whole run");
    // An online session id as the services hand one to a server.
    let online_session: u64 = 0x5e55_1011_0000_0042;
    assert_ne!(run.0, online_session);
    let server = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        settings(Consent::Full, 1),
        BuildId(0xb1),
        run,
    );
    let mut reporter = ServerNetReporter::new();
    let rtts = [10.0, 20.0, 30.0, 40.0, 50.0];
    assert!(reporter.report(&server, 0.0, rtts.iter().map(|r| link(*r, 0, 0, 0)), 0));
    let events = server.sink().drain(usize::MAX);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].session, run);
    for prop in &events[0].props {
        if let Prop::Int(v) = prop {
            assert_ne!(*v as u64, online_session);
            assert_ne!(*v as u64, run.0, "no event repeats the session in a prop");
        }
    }
}
