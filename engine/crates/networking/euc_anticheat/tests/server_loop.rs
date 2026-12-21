//! ACHT-10, the parts that need no network: the `anticheat` channel and its messages, events
//! filed from outside the validators, transport's counters as `Info` evidence, the monitor's
//! PIE rule, and the settings the server loop reads. The loopback runs are in
//! `euc_anticheat_integrity/tests/wire.rs`.

use euc_anticheat::input_codes::{MALFORMED_PACKETS, TRANSPORT_FLOOD};
use euc_anticheat::integrity::{
    anticheat_channels, AcceptedManifests, Attestation, BuildDigest, Heartbeat, IntegrityChannels,
    IntegrityLayoutError, IntegrityMessage, IntegrityMonitor, IntegrityNotice, IntegrityOutcome,
    IntegrityPolicy, IntegrityStamp, MessageError, WireError, ANTICHEAT_CHANNEL,
    INTEGRITY_SCHEMA_NAME, INTEGRITY_SCHEMA_VERSION, KIND_ATTEST, KIND_HEARTBEAT, KIND_NOTICE,
    KIND_POLICY, MAX_INTEGRITY_MESSAGE,
};
use euc_anticheat::{
    AntiCheatServer, AntiCheatServerConfig, AntiCheatSettings, CaseBook, ConnectionTransportStats,
    EngineValidators, InputLimits, InputThresholds, InputValidator, MatchId, Severity, SubjectId,
    TransportEvidence, ViolationDetail, ViolationEvent, ViolationKind, LIVE_SETTING_KEYS,
    RESTART_SETTING_KEYS,
};
use euc_ecs::{World, WorldDesc};
use euc_input::InputSchema;
use euc_reflect::settings::{ModuleSettings, SettingValue, Values};
use euc_transport::{Channel, ChannelLayout, ConnectionId};

const HZ: u32 = 60;
const A: ConnectionId = ConnectionId(1);
const B: ConnectionId = ConnectionId(2);

fn schema() -> InputSchema {
    InputSchema::new(&["fire"], &[("move_x", 8), ("move_y", 8)]).unwrap()
}

// ---------- the channel ----------

#[test]
fn both_ends_add_one_reliable_ordered_channel_and_its_schema() {
    let layout = anticheat_channels(ChannelLayout::builder())
        .build()
        .unwrap();
    let ids = IntegrityChannels::from_layout(&layout).unwrap();
    let desc = layout.get(ids.anticheat).unwrap();
    assert_eq!(desc.name, ANTICHEAT_CHANNEL);
    assert_eq!(desc.kind, Channel::Reliable { ordered: true });
    assert_eq!(
        (INTEGRITY_SCHEMA_NAME, INTEGRITY_SCHEMA_VERSION),
        ("euc.anticheat.integrity", 1)
    );
    assert!(layout
        .schemas()
        .iter()
        .any(|(n, v)| n == INTEGRITY_SCHEMA_NAME && *v == 1));
}

#[test]
fn a_layout_without_the_channel_or_at_another_version_is_refused() {
    let bare = ChannelLayout::builder()
        .channel("other", Channel::Unreliable, 0)
        .build()
        .unwrap();
    assert_eq!(
        IntegrityChannels::from_layout(&bare),
        Err(IntegrityLayoutError::NoChannel)
    );
    let current = anticheat_channels(ChannelLayout::builder())
        .build()
        .unwrap();
    let wrong_kind = ChannelLayout::builder()
        .channel(ANTICHEAT_CHANNEL, Channel::Unreliable, 0)
        .schema(INTEGRITY_SCHEMA_NAME, INTEGRITY_SCHEMA_VERSION)
        .build()
        .unwrap();
    assert_eq!(
        IntegrityChannels::from_layout(&wrong_kind),
        Err(IntegrityLayoutError::Kind)
    );
    let no_schema = ChannelLayout::builder()
        .channel(ANTICHEAT_CHANNEL, Channel::Reliable { ordered: true }, 0)
        .build()
        .unwrap();
    assert_eq!(
        IntegrityChannels::from_layout(&no_schema),
        Err(IntegrityLayoutError::NoSchema)
    );
    // A build at another version has another layout hash, so transport refuses the connect
    // with `LayoutMismatch`; the layout is refused here too.
    let newer = ChannelLayout::builder()
        .channel(ANTICHEAT_CHANNEL, Channel::Reliable { ordered: true }, 0)
        .schema(INTEGRITY_SCHEMA_NAME, 2)
        .build()
        .unwrap();
    assert_ne!(newer.layout_hash(), current.layout_hash());
    assert_ne!(bare.layout_hash(), current.layout_hash());
    assert_eq!(
        IntegrityChannels::from_layout(&newer),
        Err(IntegrityLayoutError::Version(2))
    );
}

// ---------- the messages ----------

fn attestation() -> Attestation {
    Attestation {
        stamp: IntegrityStamp::Signed,
        manifest: BuildDigest([1; 32]),
        executable: BuildDigest([2; 32]),
        modules: BuildDigest([3; 32]),
    }
}

fn every_message() -> Vec<IntegrityMessage> {
    vec![
        IntegrityMessage::Attest(attestation()),
        IntegrityMessage::Heartbeat(Heartbeat { seq: 0x0102_0304 }),
        IntegrityMessage::Policy { heartbeat_s: 30 },
        IntegrityMessage::Notice(IntegrityNotice::BuildMismatch),
        IntegrityMessage::Notice(IntegrityNotice::DevRefused),
        IntegrityMessage::Notice(IntegrityNotice::NotAttested),
        IntegrityMessage::Notice(IntegrityNotice::HeartbeatStopped),
    ]
}

#[test]
fn the_message_bytes_are_pinned_and_round_trip() {
    for m in every_message() {
        let bytes = m.encode();
        assert!(bytes.len() <= MAX_INTEGRITY_MESSAGE);
        assert_eq!(IntegrityMessage::decode(&bytes), Ok(m));
    }
    // ACHT-06's bodies, unchanged, behind one kind byte.
    let a = IntegrityMessage::Attest(attestation()).encode();
    assert_eq!(a.len(), 99);
    assert_eq!(a[0], KIND_ATTEST);
    assert_eq!(a[1..], attestation().encode());
    assert_eq!(
        IntegrityMessage::Heartbeat(Heartbeat { seq: 0x0102_0304 }).encode(),
        [KIND_HEARTBEAT, 1, 4, 3, 2, 1]
    );
    assert_eq!(
        IntegrityMessage::Policy { heartbeat_s: 300 }.encode(),
        [KIND_POLICY, 1, 0x2c, 0x01]
    );
    // The notice's reasons are 1 to 4: coarse, and not the monitor's codes.
    let codes: Vec<Vec<u8>> = every_message()[3..].iter().map(|m| m.encode()).collect();
    assert_eq!(
        codes,
        [
            [KIND_NOTICE, 1, 1, 0],
            [KIND_NOTICE, 1, 2, 0],
            [KIND_NOTICE, 1, 3, 0],
            [KIND_NOTICE, 1, 4, 0]
        ]
    );
    assert!(every_message()[..2].iter().all(|m| m.from_client()));
    assert!(every_message()[2..].iter().all(|m| !m.from_client()));
}

#[test]
fn a_decoder_reads_kind_then_version_then_length_and_never_panics() {
    assert_eq!(IntegrityMessage::decode(&[]), Err(MessageError::Kind(None)));
    for kind in [0u8, 5, 6, 0x7f, 0xff] {
        assert_eq!(
            IntegrityMessage::decode(&[kind, 1, 0, 0]),
            Err(MessageError::Kind(Some(kind)))
        );
    }
    // A known kind with no body, or another version, is a version error before a length one.
    for kind in [KIND_ATTEST, KIND_HEARTBEAT, KIND_POLICY, KIND_NOTICE] {
        assert_eq!(
            IntegrityMessage::decode(&[kind]),
            Err(MessageError::Body(WireError::UnsupportedVersion(None)))
        );
        assert_eq!(
            IntegrityMessage::decode(&[kind, 2]),
            Err(MessageError::Body(WireError::UnsupportedVersion(Some(2))))
        );
    }
    assert_eq!(
        IntegrityMessage::decode(&[KIND_POLICY, 1, 30]),
        Err(MessageError::Body(WireError::Length { got: 2, want: 3 }))
    );
    assert_eq!(
        IntegrityMessage::decode(&[KIND_POLICY, 1, 30, 0, 0]),
        Err(MessageError::Body(WireError::Length { got: 4, want: 3 }))
    );
    for code in [0u16, 5, 6, 0xffff] {
        let [lo, hi] = code.to_le_bytes();
        assert_eq!(
            IntegrityMessage::decode(&[KIND_NOTICE, 1, lo, hi]),
            Err(MessageError::NoticeCode(code))
        );
    }
    // Every truncation and every one-byte change of every message: an `Ok` or an `Err`, and a
    // truncation is never read as the message it was cut from.
    for m in every_message() {
        let bytes = m.encode();
        for len in 0..bytes.len() {
            assert!(IntegrityMessage::decode(&bytes[..len]).is_err());
        }
        let mut long = bytes.clone();
        long.push(0);
        assert!(IntegrityMessage::decode(&long).is_err());
        for at in 0..bytes.len() {
            for value in [0u8, 1, 2, 3, 4, 5, 0x80, 0xff] {
                let mut changed = bytes.clone();
                changed[at] = value;
                let _ = IntegrityMessage::decode(&changed);
            }
        }
    }
    // A deterministic spread of arbitrary bytes at every length up to past the longest.
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    for len in 0..=MAX_INTEGRITY_MESSAGE + 3 {
        for _ in 0..64 {
            let bytes: Vec<u8> = (0..len)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (x >> 24) as u8
                })
                .collect();
            let _ = IntegrityMessage::decode(&bytes);
        }
    }
}

// ---------- events filed from outside the validators ----------

fn integrity_event(subject: SubjectId, tick: u64, code: u16, severity: Severity) -> ViolationEvent {
    ViolationEvent {
        at_tick: tick,
        subject,
        kind: ViolationKind::Integrity,
        severity,
        detail: ViolationDetail {
            code,
            observed: 0.0,
            limit: 0.0,
            suppressed: 0,
        },
    }
}

#[test]
fn a_filed_event_takes_the_validators_path_and_the_hosts_match() {
    let first = MatchId(11);
    let mut ac = AntiCheatServer::new(first, HZ, 1.0, CaseBook::default());
    assert_eq!(ac.match_id(), first);
    assert_eq!(ac.event_interval_ticks(), 60);
    let a = SubjectId::Connection(A.0);
    let report = ac.file(integrity_event(a, 10, 2, Severity::Review), 10);
    assert_eq!((report.events, report.cases), (1, 1));
    // The same event again inside the interval is held back, and counted on the next.
    let report = ac.file(integrity_event(a, 20, 2, Severity::Review), 20);
    assert_eq!((report.events, report.suppressed), (0, 1));
    let report = ac.file(integrity_event(a, 80, 2, Severity::Review), 80);
    assert_eq!(report.events, 1);
    let events = ac.take_events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].detail.suppressed, 1);
    assert!(ac.cases().cases().all(|c| c.match_id == first));

    // The host starts another match: the next case is filed under it.
    let second = MatchId(12);
    ac.begin_match(second);
    let b = SubjectId::Connection(B.0);
    ac.file(integrity_event(b, 90, 3, Severity::Review), 90);
    assert_eq!(ac.live_case_of(b), ac.cases().live_case_of(second, b));
    assert!(ac.live_case_of(b).is_some());
    assert!(ac.cases().live_case_of(first, b).is_none());

    // A server seat's event goes to the seat tally, never a case or the events (BEH-10).
    let seat = ConnectionId::local_seat(0, 1);
    let cases = ac.cases().cases().count();
    let report = ac.file(
        integrity_event(SubjectId::Connection(seat.0), 100, 5, Severity::Review),
        100,
    );
    assert_eq!((report.seat, report.events, report.cases), (1, 0, 0));
    assert_eq!(
        ac.seat_tally()
            .count(ViolationKind::Integrity, 5, Severity::Review),
        1
    );
    assert_eq!(ac.cases().cases().count(), cases);
    assert!(ac.take_events().iter().all(|e| e.subject == b));
}

// ---------- transport's counters ----------

struct Rig {
    world: World,
    ac: AntiCheatServer,
    tick: u64,
}

impl Rig {
    fn new() -> Self {
        // The scheduler's own rate limit is a tick, so only the validator's pacing shows.
        let mut ac = AntiCheatServer::new(MatchId(7), HZ, 0.0, CaseBook::default());
        ac.register_validator(Box::new(
            InputValidator::new(
                InputLimits::default(),
                InputThresholds::default(),
                &schema(),
            )
            .unwrap(),
        ));
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(ConnectionTransportStats::default());
        Self { world, ac, tick: 0 }
    }

    fn grow(&mut self, conn: ConnectionId, drops: u64, malformed: u64) {
        let stats = self
            .world
            .resource_mut::<ConnectionTransportStats>()
            .unwrap();
        let e = stats.by_connection.entry(conn).or_default();
        e.rate_limited_drops += drops;
        e.malformed_packets += malformed;
    }

    fn step(&mut self, ticks: u64) -> Vec<ViolationEvent> {
        let mut out = Vec::new();
        for _ in 0..ticks {
            self.tick += 1;
            self.ac.tick(&self.world, self.tick, &[A, B]);
            out.extend(self.ac.take_events());
        }
        out
    }
}

fn shape(events: &[ViolationEvent]) -> Vec<(u32, u16, Severity, f32)> {
    events
        .iter()
        .map(|e| {
            let SubjectId::Connection(c) = e.subject else {
                panic!("an account subject")
            };
            assert_eq!(e.kind, ViolationKind::Input);
            (c, e.detail.code, e.severity, e.detail.observed)
        })
        .collect()
}

#[test]
fn transport_counts_are_reported_as_the_delta_once_an_interval() {
    let mut rig = Rig::new();
    // The first sight of a connection is its baseline: counts from before are not a delta.
    rig.grow(A, 1000, 1000);
    rig.grow(B, 0, 0);
    assert!(rig.step(5).is_empty());
    // One dropped datagram is reported: there is no threshold.
    rig.grow(A, 1, 0);
    assert_eq!(
        shape(&rig.step(1)),
        [(A.0, TRANSPORT_FLOOD, Severity::Info, 1.0)]
    );
    // Growth inside the interval waits, and is reported whole when the interval is out.
    for _ in 0..30 {
        rig.grow(A, 10, 0);
        assert!(rig.step(1).is_empty());
    }
    let events = rig.step(60);
    assert_eq!(
        shape(&events),
        [(A.0, TRANSPORT_FLOOD, Severity::Info, 300.0)]
    );
    assert_eq!(events[0].at_tick, 5 + 1 + 60, "an interval after the last");
    // The two counts are separate codes, per connection, in connection order.
    rig.step(60);
    rig.grow(B, 0, 7);
    rig.grow(A, 3, 2);
    assert_eq!(
        shape(&rig.step(1)),
        [
            (A.0, TRANSPORT_FLOOD, Severity::Info, 3.0),
            (A.0, MALFORMED_PACKETS, Severity::Info, 2.0),
            (B.0, MALFORMED_PACKETS, Severity::Info, 7.0)
        ]
    );
    // Nothing new, nothing reported.
    assert!(rig.step(600).is_empty());
}

#[test]
fn transport_counts_never_reach_review_whatever_their_size() {
    // Unauthenticated evidence (TRAN-17): the datagrams were never opened, so an on-path
    // spoofer can raise these for any player.
    let mut rig = Rig::new();
    rig.grow(A, 0, 0);
    rig.step(1);
    let mut events = Vec::new();
    for _ in 0..3600 {
        rig.grow(A, 1_000_000, 1_000_000);
        events.extend(rig.step(1));
    }
    // An hour's worth of floods at a minute's ticks: one event per code per second.
    assert_eq!(events.len(), 2 * 60);
    assert!(events.iter().all(|e| e.severity == Severity::Info));
    assert!(events
        .iter()
        .all(|e| matches!(e.detail.code, TRANSPORT_FLOOD | MALFORMED_PACKETS)));
    assert!(!ViolationKind::Input.auto_restrictable());
    // `Info` opens no case and asks for nothing.
    assert_eq!(rig.ac.cases().cases().count(), 0);
    assert_eq!((TRANSPORT_FLOOD, MALFORMED_PACKETS), (8, 9));
}

#[test]
fn a_connection_that_leaves_leaves_no_transport_baseline() {
    let mut rig = Rig::new();
    rig.grow(A, 5, 0);
    rig.step(1);
    // A leaves; a reused id starts from its own first sight.
    rig.tick += 1;
    rig.ac.tick(&rig.world, rig.tick, &[B]);
    rig.world
        .resource_mut::<ConnectionTransportStats>()
        .unwrap()
        .by_connection
        .insert(
            A,
            TransportEvidence {
                rate_limited_drops: 2,
                malformed_packets: 0,
            },
        );
    assert!(rig.step(120).is_empty());
}

// ---------- the monitor's PIE rule ----------

fn dev() -> Attestation {
    Attestation {
        stamp: IntegrityStamp::Dev,
        manifest: BuildDigest::MISSING,
        executable: BuildDigest::MISSING,
        modules: BuildDigest::MISSING,
    }
}

fn required() -> IntegrityPolicy {
    let mut policy = IntegrityPolicy::default();
    policy.required = true;
    policy
}

#[cfg(feature = "tools")]
#[test]
fn only_a_dev_stamped_connection_is_spared_a_stopped_heartbeat() {
    let mut policy = required();
    policy.accept_dev = true;
    let window = policy.window_ms();
    let a = SubjectId::Connection(A.0);
    let b = SubjectId::Connection(B.0);
    let mut monitor = IntegrityMonitor::new(policy, AcceptedManifests::new());
    monitor.connect(a, 0);
    monitor.connect(b, 0);
    let v = monitor.attest(a, &dev(), 1, 0).unwrap();
    assert_eq!(
        (v.outcome, v.disconnect),
        (IntegrityOutcome::DevAccepted, false)
    );
    // A stops beating (a debugger); B never attests.
    let found = monitor.poll(2, window);
    assert_eq!(found.len(), 2);
    let stopped = found.iter().find(|v| v.subject == a).unwrap();
    assert_eq!(stopped.outcome, IntegrityOutcome::HeartbeatStopped);
    assert_eq!(stopped.stamp, Some(IntegrityStamp::Dev));
    assert!(!stopped.disconnect, "a paused dev client is not kicked");
    // The stop is still an `Info` event.
    assert_eq!(stopped.event.as_ref().unwrap().severity, Severity::Info);
    let silent = found.iter().find(|v| v.subject == b).unwrap();
    assert_eq!(silent.outcome, IntegrityOutcome::NotAttested);
    assert!(silent.disconnect, "skipping the attestation is not spared");
}

#[test]
fn a_server_that_does_not_accept_dev_spares_nobody() {
    // `accept_dev` is off (and absent without `tools`): the dev build is refused at once, and
    // its stopped heartbeat disconnects too.
    let policy = required();
    let window = policy.window_ms();
    let a = SubjectId::Connection(A.0);
    let mut monitor = IntegrityMonitor::new(policy, AcceptedManifests::new());
    monitor.connect(a, 0);
    let v = monitor.attest(a, &dev(), 1, 0).unwrap();
    assert_eq!(
        (v.outcome, v.disconnect),
        (IntegrityOutcome::DevRefused, true)
    );
    let found = monitor.poll(2, window);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].outcome, IntegrityOutcome::HeartbeatStopped);
    assert_eq!(found[0].stamp, Some(IntegrityStamp::Dev));
    assert!(found[0].disconnect);
}

// ---------- settings ----------

fn settings_file() -> ModuleSettings {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/networking/anti-cheat.settings.ron"
    );
    ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_keys_the_server_loop_reads_are_the_live_rows() {
    let module = settings_file();
    let mut live: Vec<&str> = module
        .settings
        .iter()
        .filter(|s| s.live)
        .map(|s| s.key.as_str())
        .collect();
    let mut read = LIVE_SETTING_KEYS.to_vec();
    live.sort_unstable();
    read.sort_unstable();
    assert_eq!(live, read);
    // Every key is read once at plugin build, so the catalogue marks each `restart`: a change
    // in a running server does nothing until the next start.
    let mut restart: Vec<&str> = module
        .settings
        .iter()
        .filter(|s| s.restart)
        .map(|s| s.key.as_str())
        .collect();
    restart.sort_unstable();
    let mut fixed = RESTART_SETTING_KEYS.to_vec();
    fixed.sort_unstable();
    assert_eq!(restart, fixed);
    assert_eq!(restart, read);
    // The visibility keys wait for a loop that installs the policy.
    assert!(module
        .settings
        .iter()
        .filter(|s| s.key.starts_with("anticheat.visibility_"))
        .all(|s| !s.live));
}

/// What the server loop built from the values: the plugin's config (the integrity policy, the
/// scheduler's interval and the case policy are taken from it as they are) and the engine
/// validators, as `register_engine_validators` builds them.
#[derive(Debug, PartialEq)]
struct Reached {
    movement_slack: f64,
    los: (u32, u32),
    model_threshold: f32,
    auto_restrict: bool,
    integrity_required: bool,
    heartbeat_s: u32,
    window_ms: u64,
    event_interval_ticks: u64,
    input: InputThresholds,
    rpc: (f32, u32),
    unmatched: (f32, f32),
}

fn reached(values: &Values) -> Reached {
    let config =
        AntiCheatServerConfig::from_values(MatchId(1), HZ, values, AcceptedManifests::new());
    let v = EngineValidators::from_settings(&config.settings, &schema(), InputLimits::default())
        .unwrap();
    let policy = IntegrityPolicy::from_settings(&config.settings);
    let ac = AntiCheatServer::new(
        config.match_id,
        config.tick_rate,
        config.settings.event_interval_s,
        CaseBook::default(),
    );
    Reached {
        movement_slack: v.movement.slack(),
        los: v.los.sampling(),
        model_threshold: config.cases.policy().model_threshold,
        auto_restrict: config.cases.policy().auto_restrict,
        integrity_required: policy.required,
        heartbeat_s: policy.heartbeat_s,
        window_ms: policy.window_ms(),
        event_interval_ticks: ac.event_interval_ticks(),
        input: *v.input.thresholds(),
        rpc: (
            v.rpc.thresholds().strike_window_s,
            v.rpc.thresholds().rate_strikes,
        ),
        unmatched: (
            v.unmatched.thresholds().window_s,
            v.unmatched.thresholds().share,
        ),
    }
}

#[test]
fn every_live_key_reaches_what_reads_it() {
    let base = reached(&Values::new());
    let d = AntiCheatSettings::default();
    assert_eq!(base.movement_slack, f64::from(d.movement_slack));
    assert_eq!(base.heartbeat_s, 30);
    assert_eq!(base.window_ms, 60_000);
    let float = SettingValue::Float;
    let int = SettingValue::Int;
    // Each key changed alone, and the one place the change must show.
    type Check = fn(&Reached) -> bool;
    let cases: [(&str, SettingValue, Check); 21] = [
        ("anticheat.movement_slack", float(1.2), |r| {
            (r.movement_slack - 1.2).abs() < 1e-6
        }),
        ("anticheat.los_sample_n", int(1), |r| r.los.0 == 1),
        ("anticheat.los_max_per_tick", int(99), |r| r.los.1 == 99),
        ("anticheat.model_threshold", float(0.5), |r| {
            r.model_threshold == 0.5
        }),
        (
            "anticheat.integrity_required",
            SettingValue::Bool(true),
            |r| r.integrity_required,
        ),
        ("anticheat.heartbeat_s", int(10), |r| {
            r.heartbeat_s == 10 && r.window_ms == 20_000
        }),
        ("anticheat.auto_restrict", SettingValue::Bool(false), |r| {
            !r.auto_restrict
        }),
        ("anticheat.event_interval_s", float(2.0), |r| {
            r.event_interval_ticks == 120 && r.input.event_interval_s == 2.0
        }),
        ("anticheat.strike_window_s", float(3.0), |r| {
            r.input.strike_window_s == 3.0 && r.rpc.0 == 3.0
        }),
        ("anticheat.view_strikes", int(9), |r| {
            r.input.view_strikes == 9
        }),
        ("anticheat.stick_slack", float(0.1), |r| {
            r.input.stick_slack == 0.1
        }),
        ("anticheat.stick_count", int(77), |r| {
            r.input.stick_count == 77
        }),
        ("anticheat.ahead_count", int(78), |r| {
            r.input.ahead_count == 78
        }),
        ("anticheat.tap_strikes", int(7), |r| {
            r.input.tap_strikes == 7
        }),
        ("anticheat.flood_allowance", int(79), |r| {
            r.input.flood_allowance == 79
        }),
        ("anticheat.max_synth_ratio", float(0.5), |r| {
            r.input.max_synth_ratio == 0.5
        }),
        ("anticheat.synth_window_s", float(4.0), |r| {
            r.input.synth_window_s == 4.0
        }),
        ("anticheat.warmup_s", float(9.0), |r| {
            r.input.warmup_s == 9.0
        }),
        ("anticheat.rpc_rate_strikes", int(42), |r| r.rpc.1 == 42),
        ("anticheat.unmatched_window_s", float(20.0), |r| {
            r.unmatched.0 == 20.0
        }),
        ("anticheat.unmatched_share", float(0.6), |r| {
            r.unmatched.1 == 0.6
        }),
    ];
    let mut covered: Vec<&str> = cases.iter().map(|c| c.0).collect();
    covered.sort_unstable();
    let mut live = LIVE_SETTING_KEYS.to_vec();
    live.sort_unstable();
    assert_eq!(covered, live, "a case for every live key");
    let module = settings_file();
    for (key, value, check) in cases {
        // The value is one the row accepts.
        let row = module.settings.iter().find(|s| s.key == key).unwrap();
        let value = row
            .kind
            .accept(&value)
            .unwrap_or_else(|e| panic!("{key}: {e}"));
        let mut values = Values::new();
        values.set(key, value);
        let got = reached(&values);
        assert!(!check(&base), "{key}: the default already passes");
        assert!(check(&got), "{key} did not reach its reader: {got:?}");
    }
}
