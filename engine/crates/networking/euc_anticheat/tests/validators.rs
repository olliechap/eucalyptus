//! ACHT-04: the validator scheduler, the input validator and the RPC rejection counter, driven
//! through the world resources netcode and replication fill (`ServerInputs`, `RpcRejections`).
//! Nothing here reads a clock; ticks are counted at 60 Hz.

use std::f32::consts::PI;

use euc_anticheat::input_codes::*;
use euc_anticheat::rpc_codes::*;
use euc_anticheat::{
    AntiCheatServer, AntiCheatSettings, CaseBook, InputLimits, InputThresholds, InputValidator,
    InspectCtx, MatchId, RpcRejectionCounter, RpcThresholds, ServerValidator, Severity, SubjectId,
    ViolationEvent, ViolationKind,
};
use euc_ecs::{World, WorldDesc};
use euc_input::{InputFrame, InputFrameFlags, InputSchema};
use euc_netcode::{InputBufferStats, ServerInputs};
use euc_platform::DeviceKind;
use euc_replication::{RpcRejectReason, RpcRejected, RpcRejections};
use euc_transport::ConnectionId;

const HZ: u32 = 60;
const A: ConnectionId = ConnectionId(1);
const B: ConnectionId = ConnectionId(2);
/// A stick turns the view at most 6 rad/s in this mode.
const STICK_CAP: f32 = 6.0;

fn schema() -> InputSchema {
    InputSchema::new(&["fire"], &[("move.x", 12), ("move.y", 12)]).unwrap()
}

fn limits() -> InputLimits {
    InputLimits {
        sticks: vec![("move.x".into(), "move.y".into())],
        max_stick_view_rad_per_s: Some(STICK_CAP),
        ..InputLimits::default()
    }
}

fn input_validator() -> InputValidator {
    InputValidator::new(limits(), InputThresholds::default(), &schema()).unwrap()
}

/// A frame for `tick` from `device`, with the stick at `(x, y)` and the view at `yaw`.
fn frame(tick: u64, device: DeviceKind, (x, y): (f32, f32), yaw: f32) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    f.axes[0] = x;
    f.axes[1] = y;
    f.view.yaw = yaw;
    f.device_kind = device;
    f
}

fn synthesized(tick: u64) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    f.flags = InputFrameFlags(InputFrameFlags::SYNTHESIZED);
    f
}

/// A server world, an anti-cheat with the input validator and the RPC counter, and the tick.
struct Rig {
    world: World,
    ac: AntiCheatServer,
    tick: u64,
    connected: Vec<ConnectionId>,
    stats: Vec<(ConnectionId, InputBufferStats)>,
}

impl Rig {
    fn new() -> Self {
        let mut ac = AntiCheatServer::new(MatchId(7), HZ, 1.0, CaseBook::default());
        ac.register_validator(Box::new(input_validator()));
        ac.register_validator(Box::new(RpcRejectionCounter::new(RpcThresholds::default())));
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(ServerInputs::default());
        Self {
            world,
            ac,
            tick: 0,
            connected: vec![A, B],
            stats: Vec::new(),
        }
    }

    /// One tick with these frames, after netcode's take.
    fn step(&mut self, frames: &[(ConnectionId, InputFrame)]) -> Vec<ViolationEvent> {
        self.tick += 1;
        let inputs = self.world.resource_mut::<ServerInputs>().unwrap();
        inputs.tick = self.tick;
        inputs.by_connection.clear();
        for (conn, f) in frames {
            let mut f = f.clone();
            f.tick = self.tick;
            inputs.by_connection.insert(*conn, f);
        }
        for (conn, s) in &self.stats {
            inputs.stats.insert(*conn, *s);
        }
        self.ac.tick(&self.world, self.tick, &self.connected);
        self.ac.take_events()
    }

    fn rejections(&mut self) -> &mut RpcRejections {
        if self.world.resource::<RpcRejections>().is_none() {
            self.world.insert_resource(RpcRejections::default());
        }
        self.world.resource_mut::<RpcRejections>().unwrap()
    }
}

fn codes(events: &[ViolationEvent]) -> Vec<(u16, Severity)> {
    events.iter().map(|e| (e.detail.code, e.severity)).collect()
}

fn reviews(events: &[ViolationEvent]) -> usize {
    events
        .iter()
        .filter(|e| e.severity >= Severity::Review)
        .count()
}

// ---------- the scheduler ----------

struct Every {
    name: &'static str,
    cadence: u32,
    ran: Vec<u64>,
}

impl ServerValidator for Every {
    fn name(&self) -> &'static str {
        self.name
    }
    fn cadence_ticks(&self) -> u32 {
        self.cadence
    }
    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        self.ran.push(ctx.tick);
        for &c in ctx.connected {
            out.push(ViolationEvent {
                at_tick: ctx.tick,
                subject: SubjectId::Connection(c.0),
                kind: ViolationKind::Input,
                severity: Severity::Info,
                detail: euc_anticheat::ViolationDetail {
                    code: 100 + self.cadence as u16,
                    ..Default::default()
                },
            });
        }
    }
}

#[test]
fn validators_run_on_their_cadence_staggered_in_registration_order() {
    let world = World::new(WorldDesc::default());
    let mut ac = AntiCheatServer::new(MatchId(1), HZ, 0.0, CaseBook::default());
    for (name, cadence) in [("a", 1), ("b", 4), ("c", 4)] {
        ac.register_validator(Box::new(Every {
            name,
            cadence,
            ran: Vec::new(),
        }));
    }
    assert_eq!(ac.validators().collect::<Vec<_>>(), ["a", "b", "c"]);
    let mut ran = Vec::new();
    for tick in 0..8 {
        ran.push(ac.tick(&world, tick, &[B, A]).ran);
    }
    // "b" runs when (tick + 1) % 4 == 0 and "c" when (tick + 2) % 4 == 0.
    assert_eq!(ran, [1, 1, 2, 2, 1, 1, 2, 2]);
    // Events come out validator by validator, connections in id order.
    let events = ac.take_events();
    let first: Vec<_> = events
        .iter()
        .filter(|e| e.at_tick == 2)
        .map(|e| (e.detail.code, e.subject))
        .collect();
    assert_eq!(
        first,
        [
            (101, SubjectId::Connection(1)),
            (101, SubjectId::Connection(2)),
            (104, SubjectId::Connection(1)),
            (104, SubjectId::Connection(2)),
        ]
    );
}

#[test]
fn the_rate_limit_holds_repeats_and_counts_them_but_an_escalation_passes() {
    let mut rig = Rig::new();
    let long = |rig: &Rig| [(A, frame(rig.tick, DeviceKind::Gamepad, (1.0, 1.0), 0.0))];
    let mut all = Vec::new();
    for _ in 0..90 {
        let frames = long(&rig);
        all.extend(rig.step(&frames));
    }
    let stick: Vec<_> = all
        .iter()
        .filter(|e| e.detail.code == STICK_MAGNITUDE)
        .collect();
    // Tick 1: `Info`. Tick 10: the tenth long frame in the window, `Review`, which passes the
    // limit. Tick 70: the next second's first, carrying the 59 held back since tick 10.
    let shape: Vec<_> = stick
        .iter()
        .map(|e| (e.at_tick, e.severity, e.detail.suppressed))
        .collect();
    assert_eq!(
        shape,
        [
            (1, Severity::Info, 0),
            (10, Severity::Review, 8),
            (70, Severity::Review, 59)
        ]
    );
    assert!(rig.ac.live_case_of(SubjectId::Connection(1)).is_some());
    assert!(rig.ac.live_case_of(SubjectId::Connection(2)).is_none());
}

#[test]
fn the_same_inputs_give_the_same_events() {
    let run = || {
        let mut rig = Rig::new();
        let mut out = Vec::new();
        for t in 0..400u64 {
            let a = frame(0, DeviceKind::Gamepad, (1.0, 0.9), t as f32 * 0.5);
            let b = if t % 3 == 0 {
                synthesized(0)
            } else {
                frame(0, DeviceKind::Mouse, (0.5, 0.0), t as f32 * PI)
            };
            out.extend(rig.step(&[(A, a), (B, b)]));
        }
        out
    };
    let (one, two) = (run(), run());
    assert!(!one.is_empty());
    assert_eq!(one, two);
}

// ---------- sticks ----------

#[test]
fn a_stick_inside_the_disc_is_never_reported() {
    let mut rig = Rig::new();
    let mut events = Vec::new();
    for t in 0..600u64 {
        let a = t as f32 * 0.1;
        // Full deflection all round the rim, plus the quantisation of a 12-bit axis.
        let f = frame(0, DeviceKind::Gamepad, (a.cos(), a.sin()), 0.0);
        events.extend(rig.step(&[(A, f.quantized(&schema()))]));
    }
    assert!(events.is_empty(), "{events:?}");
}

#[test]
fn a_long_stick_is_counted_and_goes_to_review_only_when_sustained() {
    let mut rig = Rig::new();
    let mut events = Vec::new();
    // A few long frames a second: counted, never `Review`.
    for t in 0..600u64 {
        let stick = if t % 20 == 0 { (1.0, 1.0) } else { (0.5, 0.5) };
        events.extend(rig.step(&[(A, frame(0, DeviceKind::Gamepad, stick, 0.0))]));
    }
    assert!(!events.is_empty());
    assert_eq!(reviews(&events), 0, "{events:?}");
    // Every frame long for a second: `Review`.
    let mut events = Vec::new();
    for _ in 0..60 {
        events.extend(rig.step(&[(A, frame(0, DeviceKind::Gamepad, (1.0, 1.0), 0.0))]));
    }
    assert!(codes(&events).contains(&(STICK_MAGNITUDE, Severity::Review)));
}

/// Coarse stick axes round an honest pair further out than the slack: the allowance comes from
/// the axis bits, so a 6- or 4-bit stick's rim is never reported, and a square-gate corner is.
#[test]
fn a_coarse_stick_on_the_disc_is_never_reported() {
    for bits in [6u8, 4] {
        let schema = InputSchema::new(&["fire"], &[("move.x", bits), ("move.y", bits)]).unwrap();
        let mut ac = AntiCheatServer::new(MatchId(7), HZ, 1.0, CaseBook::default());
        ac.register_validator(Box::new(
            InputValidator::new(limits(), InputThresholds::default(), &schema).unwrap(),
        ));
        let mut rig = Rig::new();
        rig.ac = ac;
        let mut events = Vec::new();
        let mut longest = 0.0f32;
        for t in 0..3600u64 {
            // Round the rim in fine steps, and just inside it.
            let a = t as f32 * (std::f32::consts::TAU / 3600.0);
            let r = if t % 2 == 0 { 1.0 } else { 0.995 };
            let f = frame(0, DeviceKind::Gamepad, (r * a.cos(), r * a.sin()), 0.0);
            let q = f.quantized(&schema);
            longest = longest.max((q.axes[0] * q.axes[0] + q.axes[1] * q.axes[1]).sqrt());
            events.extend(rig.step(&[(A, q)]));
        }
        assert!(
            longest > 1.02,
            "{bits} bits round past the default slack: {longest}"
        );
        assert!(events.is_empty(), "{bits} bits: {events:?}");
        let corner = frame(0, DeviceKind::Gamepad, (1.0, 1.0), 0.0).quantized(&schema);
        assert_eq!(
            codes(&rig.step(&[(A, corner)])),
            [(STICK_MAGNITUDE, Severity::Info)]
        );
    }
}

// ---------- the view ----------

#[test]
fn a_stick_view_over_the_cap_goes_to_review() {
    let mut rig = Rig::new();
    let mut events = Vec::new();
    // Just under the cap: nothing.
    let mut yaw = 0.0;
    for _ in 0..120 {
        yaw += 0.99 * STICK_CAP / HZ as f32;
        events.extend(rig.step(&[(A, frame(0, DeviceKind::Gamepad, (0.0, 0.0), yaw))]));
    }
    assert!(events.is_empty(), "{events:?}");
    // Twice the cap for three ticks: `Review`.
    for _ in 0..3 {
        yaw += 2.0 * STICK_CAP / HZ as f32;
        events.extend(rig.step(&[(A, frame(0, DeviceKind::Gamepad, (0.0, 0.0), yaw))]));
    }
    assert_eq!(
        codes(&events),
        [(VIEW_SPEED, Severity::Info), (VIEW_SPEED, Severity::Review)]
    );
    assert!((events[1].detail.observed - 2.0 * STICK_CAP).abs() < 0.1);
    assert_eq!(events[1].detail.limit, STICK_CAP);
}

/// Gyro aim on a gamepad turns as fast as a wrist: a 180-degree flick in a quarter second, once a
/// second, is only counted, like a mouse. The same turns on the stick go to `Review`.
#[test]
fn a_gyro_flick_on_a_gamepad_never_goes_to_review() {
    for gyro in [true, false] {
        let mut rig = Rig::new();
        let mut events = Vec::new();
        let mut yaw = 0.0f32;
        for t in 0..600u64 {
            if t % 60 < 15 {
                yaw += PI / 15.0;
            }
            let mut f = frame(0, DeviceKind::Gamepad, (0.0, 0.0), yaw);
            let source = if gyro {
                euc_input::LookSource::Gyro
            } else {
                euc_input::LookSource::Stick
            };
            source.mark(&mut f);
            events.extend(rig.step(&[(A, f)]));
        }
        if gyro {
            assert_eq!(reviews(&events), 0, "{events:?}");
        } else {
            assert!(
                reviews(&events) >= 5,
                "the stick is held to its cap: {events:?}"
            );
        }
    }
}

#[test]
fn a_high_sensitivity_mouse_never_goes_to_review() {
    let mut rig = Rig::new();
    let mut events = Vec::new();
    // Half a circle a tick, back and forth, for a minute; then the same on a flick stick.
    for t in 0..3600u64 {
        let yaw = if t % 2 == 0 { 0.0 } else { PI };
        events.extend(rig.step(&[(A, frame(0, DeviceKind::Mouse, (0.0, 0.0), yaw))]));
    }
    assert!(!events.is_empty(), "counted, as a feature");
    assert_eq!(reviews(&events), 0);
    assert!(events.iter().all(|e| e.detail.code == VIEW_SPEED));
    // The rate limit: about one a second, each carrying the ones held back.
    assert!(events.len() <= 61, "{}", events.len());
    let mut flick = Rig::new();
    flick.ac = AntiCheatServer::new(MatchId(7), HZ, 1.0, CaseBook::default());
    let mut lim = limits();
    lim.flick_stick = true;
    flick.ac.register_validator(Box::new(
        InputValidator::new(lim, InputThresholds::default(), &schema()).unwrap(),
    ));
    let mut events = Vec::new();
    for t in 0..600u64 {
        let yaw = if t % 2 == 0 { 0.0 } else { PI };
        events.extend(flick.step(&[(A, frame(0, DeviceKind::Gamepad, (0.0, 0.0), yaw))]));
    }
    assert!(!events.is_empty());
    assert_eq!(reviews(&events), 0, "a flick stick counts as a mouse");
    // A mode with no stick cap: every view check is `Info`.
    let mut open = Rig::new();
    open.ac = AntiCheatServer::new(MatchId(7), HZ, 1.0, CaseBook::default());
    let lim = InputLimits {
        max_stick_view_rad_per_s: None,
        ..limits()
    };
    open.ac.register_validator(Box::new(
        InputValidator::new(lim, InputThresholds::default(), &schema()).unwrap(),
    ));
    let mut events = Vec::new();
    for t in 0..600u64 {
        let yaw = if t % 2 == 0 { 0.0 } else { PI };
        events.extend(open.step(&[(A, frame(0, DeviceKind::Gamepad, (0.0, 0.0), yaw))]));
    }
    assert_eq!(reviews(&events), 0);
}

#[test]
fn a_respawn_a_teleport_a_gap_and_a_synthesised_tick_start_the_view_over() {
    let mut rig = Rig::new();
    let mut events = Vec::new();
    let slow = STICK_CAP / HZ as f32 / 2.0;
    let mut yaw = 0.0;
    let turn =
        |rig: &mut Rig, yaw: f32| rig.step(&[(A, frame(0, DeviceKind::Gamepad, (0.0, 0.0), yaw))]);
    for round in 0..5 {
        for _ in 0..30 {
            yaw += slow;
            events.extend(turn(&mut rig, yaw));
        }
        // Three server-forced half turns, each a different way.
        for _ in 0..3 {
            yaw += PI;
            match round {
                // A respawn or a possession, and an authored warp: gameplay says so.
                0 | 1 => {
                    rig.ac.view_reset(A);
                    events.extend(turn(&mut rig, yaw));
                }
                // A tick with no frame from the client.
                2 => {
                    events.extend(rig.step(&[]));
                    events.extend(turn(&mut rig, yaw));
                }
                // A synthesised tick between two real frames.
                _ => {
                    events.extend(rig.step(&[(A, synthesized(0))]));
                    events.extend(turn(&mut rig, yaw));
                }
            }
            yaw += slow;
            events.extend(turn(&mut rig, yaw));
        }
    }
    assert!(events.is_empty(), "{events:?}");
    // Without a reset the same jumps are reported.
    for _ in 0..3 {
        yaw += PI;
        events.extend(turn(&mut rig, yaw));
    }
    assert!(codes(&events).contains(&(VIEW_SPEED, Severity::Review)));
}

// ---------- the synthesised share and the buffer counters ----------

#[test]
fn the_synthesised_share_is_counted_once_then_goes_to_review() {
    let mut rig = Rig::new();
    let mut events = Vec::new();
    // Ten seconds honest past the warm-up, then a lag switch: two ticks of every five held.
    for t in 0..2400u64 {
        let f = if t > 900 && t % 5 < 2 {
            synthesized(0)
        } else {
            frame(0, DeviceKind::Mouse, (0.0, 0.0), 0.0)
        };
        events.extend(rig.step(&[(A, f)]));
    }
    let synth: Vec<_> = events
        .iter()
        .filter(|e| e.detail.code == SYNTH_RATE)
        .map(|e| e.severity)
        .collect();
    assert_eq!(synth, [Severity::Info, Severity::Review]);
    let first = events.iter().find(|e| e.detail.code == SYNTH_RATE).unwrap();
    assert!(first.detail.observed > 0.25 && first.detail.observed <= 0.4);
}

#[test]
fn the_connect_burst_is_not_judged() {
    let mut rig = Rig::new();
    let mut events = Vec::new();
    // Four seconds of nothing but synthesised ticks while the client's clock settles.
    for t in 0..1800u64 {
        let f = if t < 240 {
            synthesized(0)
        } else {
            frame(0, DeviceKind::Mouse, (0.0, 0.0), 0.0)
        };
        events.extend(rig.step(&[(A, f)]));
    }
    assert!(events.is_empty(), "{events:?}");
}

fn stats(rig: &mut Rig, f: impl Fn(&mut InputBufferStats)) {
    if rig.stats.is_empty() {
        rig.stats.push((A, InputBufferStats::default()));
    }
    f(&mut rig.stats[0].1);
}

fn idle(rig: &mut Rig, ticks: u64) -> Vec<ViolationEvent> {
    let mut events = Vec::new();
    for _ in 0..ticks {
        events.extend(rig.step(&[(A, frame(0, DeviceKind::Mouse, (0.0, 0.0), 0.0))]));
    }
    events
}

#[test]
fn input_counters_report_floods_drops_and_forged_flags() {
    let mut rig = Rig::new();
    stats(&mut rig, |_| {});
    idle(&mut rig, 1);
    // In the warm-up, frames dropped for running ahead are not judged.
    stats(&mut rig, |s| s.dropped_out_of_window += 50);
    assert!(idle(&mut rig, 400).is_empty());
    // A batch of queued packets after a hitch: inside the allowance.
    stats(&mut rig, |s| s.flooded += 20);
    assert!(idle(&mut rig, 1).is_empty());
    // A flood past it: `Info`.
    stats(&mut rig, |s| s.flooded += 400);
    assert_eq!(codes(&idle(&mut rig, 1)), [(INPUT_FLOOD, Severity::Info)]);
    idle(&mut rig, 120);
    // A few dropped after a hitch: `Info`; a sustained lead: `Review`.
    stats(&mut rig, |s| s.dropped_out_of_window += 3);
    assert_eq!(codes(&idle(&mut rig, 1)), [(INPUT_AHEAD, Severity::Info)]);
    stats(&mut rig, |s| s.dropped_out_of_window += 8);
    assert_eq!(codes(&idle(&mut rig, 1)), [(INPUT_AHEAD, Severity::Review)]);
    idle(&mut rig, 120);
    // After a resync-sized report the lead steps: not judged for the warm-up.
    stats(&mut rig, |s| s.resync_reports += 1);
    idle(&mut rig, 1);
    stats(&mut rig, |s| s.dropped_out_of_window += 30);
    assert!(idle(&mut rig, 200).is_empty());
    // A forged synthesised flag: no honest path sets one.
    stats(&mut rig, |s| s.forged_flags += 1);
    assert_eq!(codes(&idle(&mut rig, 1)), [(FORGED_FLAG, Severity::Review)]);
    // A client-set BOT flag, cleared by netcode: only `Info` (BEH-10, A3).
    idle(&mut rig, 120);
    stats(&mut rig, |s| s.bot_flags += 2);
    assert_eq!(codes(&idle(&mut rig, 1)), [(BOT_FLAG, Severity::Info)]);
}

/// ACHT-24: tap counts past what a run could hold. One is `Info` however many presses it
/// claims; `anticheat.tap_strikes` of them in the strike window go to `Review`, and the window
/// starts over after it.
#[test]
fn repeated_tap_overflow_goes_to_review() {
    let mut rig = Rig::new();
    stats(&mut rig, |_| {});
    idle(&mut rig, 1);
    // Fifteen presses in one frame: one strike.
    stats(&mut rig, |s| s.tap_overflow += 15);
    let events = idle(&mut rig, 1);
    assert_eq!(codes(&events), [(TAP_OVERFLOW, Severity::Info)]);
    assert_eq!(
        (events[0].detail.observed, events[0].detail.limit),
        (1.0, 3.0)
    );
    // One every 61 ticks never adds up.
    for _ in 0..10 {
        idle(&mut rig, 60);
        stats(&mut rig, |s| s.tap_overflow += 15);
        assert_eq!(codes(&idle(&mut rig, 1)), [(TAP_OVERFLOW, Severity::Info)]);
    }
    idle(&mut rig, 120);
    // Three in a second: the third goes to review. The second is held by the rate limit.
    let mut events = Vec::new();
    for _ in 0..3 {
        stats(&mut rig, |s| s.tap_overflow += 1);
        events.extend(idle(&mut rig, 5));
    }
    assert_eq!(
        codes(&events),
        [
            (TAP_OVERFLOW, Severity::Info),
            (TAP_OVERFLOW, Severity::Review)
        ]
    );
    assert_eq!(events[1].detail.observed, 3.0);
}

// ---------- RPCs ----------

fn reject(rig: &mut Rig, n: usize, reason: RpcRejectReason, disconnected: bool) {
    let r = rig.rejections();
    for _ in 0..n {
        r.record(RpcRejected {
            from: A,
            rpc: "game::Chat",
            reason,
            disconnected,
        });
    }
}

#[test]
fn rpc_rates_come_from_the_totals_not_the_list() {
    let mut rig = Rig::new();
    // A few refusals: under the strikes.
    reject(&mut rig, 3, RpcRejectReason::RateLimited, false);
    assert!(idle(&mut rig, 1).is_empty());
    // Forty in a tick, more than the sixteen the list keeps.
    reject(&mut rig, 40, RpcRejectReason::RateLimited, false);
    let events = idle(&mut rig, 1);
    assert_eq!(codes(&events), [(RPC_RATE, Severity::Info)]);
    assert_eq!(events[0].detail.observed, 43.0);
    reject(
        &mut rig,
        1,
        RpcRejectReason::Invalid("slot 3 is empty"),
        false,
    );
    assert_eq!(codes(&idle(&mut rig, 1)), [(RPC_INVALID, Severity::Info)]);
    // A protocol error: the client is gone, and a bad build makes the same; `Info`.
    reject(&mut rig, 1, RpcRejectReason::Malformed, true);
    assert_eq!(codes(&idle(&mut rig, 1)), [(RPC_PROTOCOL, Severity::Info)]);
}

#[test]
fn an_rpc_event_carries_no_payload() {
    let mut rig = Rig::new();
    // A chat flood: the text never leaves the RPC's inbox.
    let text = "meet me behind the bins at 9";
    reject(&mut rig, 30, RpcRejectReason::RateLimited, false);
    reject(&mut rig, 1, RpcRejectReason::Invalid("chat refused"), false);
    let events = idle(&mut rig, 1);
    assert_eq!(events.len(), 2);
    for e in &events {
        let debug = format!("{e:?}");
        let ron = ron::to_string(e).unwrap();
        for form in [&debug, &ron] {
            assert!(!form.contains(text));
            assert!(!form.contains("Chat"), "no RPC name: {form}");
            assert!(!form.contains("chat refused"), "no reason text: {form}");
            assert!(!form.contains("127.0.0.1"));
        }
    }
    let rejected = format!("{:?}", rig.rejections());
    assert!(!rejected.contains(text));
}

// ---------- the connection lifecycle ----------

#[test]
fn a_connection_that_leaves_leaves_no_state() {
    let mut v = input_validator();
    let mut rpc = RpcRejectionCounter::new(RpcThresholds::default());
    let mut world = World::new(WorldDesc::default());
    let mut inputs = ServerInputs::default();
    for c in [A, B] {
        inputs
            .by_connection
            .insert(c, frame(1, DeviceKind::Gamepad, (1.0, 1.0), 0.0));
        inputs.stats.insert(c, InputBufferStats::default());
    }
    world.insert_resource(inputs);
    let mut r = RpcRejections::default();
    for c in [A, B] {
        r.record(RpcRejected {
            from: c,
            rpc: "game::Chat",
            reason: RpcRejectReason::RateLimited,
            disconnected: false,
        });
    }
    world.insert_resource(r);
    let mut out = Vec::new();
    let both = [A, B];
    let ctx = InspectCtx::new(&world, 1, HZ, &both, &[], &[]);
    v.inspect(&ctx, &mut out);
    rpc.inspect(&ctx, &mut out);
    assert_eq!((v.connections(), rpc.connections()), (2, 2));
    let ctx = InspectCtx::new(&world, 2, HZ, &[B], &[A], &[]);
    v.inspect(&ctx, &mut out);
    rpc.inspect(&ctx, &mut out);
    assert_eq!((v.connections(), rpc.connections()), (1, 1));
    let ctx = InspectCtx::new(&world, 3, HZ, &[], &[B], &[]);
    v.inspect(&ctx, &mut out);
    rpc.inspect(&ctx, &mut out);
    assert_eq!((v.connections(), rpc.connections()), (0, 0));

    // The scheduler's rate limit forgets them too.
    let mut rig = Rig::new();
    for _ in 0..3 {
        let f = frame(0, DeviceKind::Gamepad, (1.0, 1.0), 0.0);
        rig.step(&[(A, f.clone()), (B, f)]);
    }
    assert_eq!(rig.ac.rate_limit_entries(), 2);
    rig.connected = vec![B];
    rig.step(&[(B, frame(0, DeviceKind::Gamepad, (1.0, 1.0), 0.0))]);
    assert_eq!(rig.ac.rate_limit_entries(), 1);
    rig.connected.clear();
    rig.step(&[]);
    assert_eq!(rig.ac.rate_limit_entries(), 0);
}

// ---------- settings ----------

#[test]
fn the_thresholds_are_the_settings_rows() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/networking/anti-cheat.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let keys: Vec<String> = module.settings.iter().map(|s| s.key.clone()).collect();
    let catalogue = Catalogue::new(vec![module]);
    let resolved = catalogue.resolve(&Values::new(), None);
    // The defaults in code are the rows' defaults.
    let mut values = Values::new();
    for key in &keys {
        values.set(key.clone(), resolved.get(key).unwrap().clone());
    }
    assert_eq!(
        AntiCheatSettings::from_values(&values),
        AntiCheatSettings::default()
    );
    for key in [
        "anticheat.event_interval_s",
        "anticheat.strike_window_s",
        "anticheat.view_strikes",
        "anticheat.stick_slack",
        "anticheat.stick_count",
        "anticheat.ahead_count",
        "anticheat.tap_strikes",
        "anticheat.flood_allowance",
        "anticheat.max_synth_ratio",
        "anticheat.synth_window_s",
        "anticheat.warmup_s",
        "anticheat.rpc_rate_strikes",
    ] {
        let s = catalogue.setting(key).unwrap_or_else(|| panic!("{key}"));
        // Live since the server loop reads them (ACHT-10): `tests/server_loop.rs` shows each
        // one reaching its reader.
        assert!(s.live, "{key} is read by the server loop");
    }
    assert_eq!(
        InputThresholds::default(),
        AntiCheatSettings::default().input_thresholds()
    );
}
