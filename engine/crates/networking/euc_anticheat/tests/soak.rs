//! ACHT-04: an honest client on a bursty link sends nothing to review. Ten minutes of netcode's
//! clock controller, input sender and server jitter buffer, in simulated seconds, over the
//! `cross_continent` profile's shape (75 ms each way, 6 ms jitter, burst loss up, 1% loss down)
//! with a 300 ms outage both ways every 20 s: a Wi-Fi stall or a mobile hand-off. Each server tick
//! puts the taken frame and the buffer's counters in `ServerInputs` and runs the anti-cheat on
//! them, as the server loop does. Nothing reads a wall clock.
//!
//! ACHT-24: the same soak with a tap-heavy player over `good_wifi`'s shape and over 1% loss in
//! bursts, where every tap is seen and tap counts raise nothing; a hitching player whose frames
//! hold two presses, who is never sent to review; and a client that forges its counts, who is.

use euc_anticheat::input_codes::{SYNTH_RATE, TAP_OVERFLOW};
use euc_anticheat::{
    AntiCheatServer, CaseBook, InputLimits, InputThresholds, InputValidator, MatchId, Severity,
    ViolationEvent,
};
use euc_ecs::{World, WorldDesc};
use euc_input::{ActionEdge, InputFrame, InputSchema, SubTick};
use euc_kernel::TickClock;
use euc_math::{Rng, StreamId};
use euc_netcode::{
    ClockSync, ClockSyncConfig, InputBufferConfig, InputHistory, InputSender, PredictedStep,
    ServerInputBuffer, ServerInputs, ServerTimingReport, TakenInput,
};
use euc_platform::DeviceKind;
use euc_transport::{ConnectionId, TransportStats};

const FRAME_S: f64 = 1.0 / 240.0;
const HZ: f64 = 60.0;
const CONN: ConnectionId = ConnectionId(1);
/// The mode's stick turn rate, radians per second.
const STICK_CAP: f32 = 4.0;

fn schema() -> InputSchema {
    InputSchema::new(&["fire", "jump"], &[("move.x", 8), ("move.y", 8)]).unwrap()
}

/// Honest play on a pad: the stick sweeps round inside the disc, the view turns at up to 90% of
/// the stick cap, and fire toggles now and then.
fn play_frame(tick: u64, schema: &InputSchema) -> InputFrame {
    let mut f = InputFrame::new(tick, schema.axes().len());
    let t = tick as f32 / HZ as f32;
    let (s, c) = (t * 0.7).sin_cos();
    let r = 0.5 + 0.5 * (t * 0.13).sin().abs();
    f.axes[0] = c * r;
    f.axes[1] = s * r;
    // yaw' = 0.9 cap · cos(0.5 t) stays under the cap.
    f.view.yaw = 0.9 * STICK_CAP / 0.5 * (t * 0.5).sin();
    f.view.pitch = 0.3 * (t * 0.2).sin();
    f.device_kind = DeviceKind::Gamepad;
    f.set_button(0, (tick / 11).is_multiple_of(3));
    f.quantized(schema)
}

/// The tap button: one-tick presses, which the server recovers from the frame's tap counts when
/// their ticks ran synthesised (NETC-33).
const TAP: u8 = 1;

/// What the client does with the tap button.
#[derive(Clone, Copy, PartialEq)]
enum Taps {
    /// Holds it up; the schema marks no taps.
    None,
    /// A one-tick press every this many ticks.
    Every(u64),
    /// [`Taps::Every`] four ticks, and three times a second a frame that holds two presses (the
    /// most its edges can): the first frame after a client hitch gets every press made in it.
    Hitching,
    /// Sends one tick in three, so the others run synthesised, with a count that claims more
    /// presses than they could hold.
    Forged,
}

/// Gilbert-Elliott burst loss.
struct Burst {
    bad: bool,
    p_gb: f64,
    p_bg: f64,
    loss_good: f64,
    loss_bad: f64,
}

impl Burst {
    fn lost(&mut self, rng: &mut Rng) -> bool {
        let flip = if self.bad { self.p_bg } else { self.p_gb };
        if rng.f64() < flip {
            self.bad = !self.bad;
        }
        rng.f64()
            < if self.bad {
                self.loss_bad
            } else {
                self.loss_good
            }
    }
}

struct Link {
    rng: Rng,
    up: Burst,
    down_loss: f64,
    /// Each way: the mean and the jitter's σ, seconds.
    latency: (f64, f64),
    /// Seconds into each period at which the outage starts, its length and the period.
    outage: (f64, f64, f64),
}

impl Link {
    fn cross_continent_with_outages(seed: u64) -> Self {
        Self {
            rng: Rng::stream(seed, StreamId(9)),
            up: Burst {
                bad: false,
                p_gb: 0.01,
                p_bg: 0.3,
                loss_good: 0.002,
                loss_bad: 0.25,
            },
            down_loss: 0.01,
            latency: (0.075, 0.006),
            outage: (10.0, 0.3, 20.0),
        }
    }

    /// The `good_wifi` profile: 10 ms each way, 2 ms jitter, 0.5% independent loss.
    /// The profile's 0.1% duplication is left out: the input buffer ignores a repeated frame.
    fn good_wifi(seed: u64) -> Self {
        Self {
            rng: Rng::stream(seed, StreamId(24)),
            up: Burst {
                bad: false,
                p_gb: 0.0,
                p_bg: 1.0,
                loss_good: 0.005,
                loss_bad: 0.005,
            },
            down_loss: 0.005,
            latency: (0.010, 0.002),
            outage: (f64::INFINITY, 0.0, 1.0),
        }
    }

    /// `good_wifi`'s delay with 1% loss up in bursts of four messages on average: NETC-33's case.
    fn bursty(seed: u64) -> Self {
        Self {
            up: Burst {
                bad: false,
                p_gb: 0.01 / 4.0 / 0.99,
                p_bg: 0.25,
                loss_good: 0.0,
                loss_bad: 1.0,
            },
            ..Self::good_wifi(seed)
        }
    }

    fn out(&self, t: f64) -> bool {
        let (at, len, period) = self.outage;
        let phase = t % period;
        phase >= at && phase < at + len
    }

    /// The mean delay with Normal jitter.
    fn one_way(&mut self) -> f64 {
        let n: f64 = (0..12).map(|_| self.rng.f64()).sum::<f64>() - 6.0;
        let (mean, sigma) = self.latency;
        (mean + n * sigma).max(0.001)
    }

    /// The arrival time of a datagram sent upstream at `t`, or `None` when it is lost.
    fn up(&mut self, t: f64) -> Option<f64> {
        let lost = self.up.lost(&mut self.rng) | self.out(t);
        let at = t + self.one_way();
        (!lost).then_some(at)
    }

    fn down(&mut self, t: f64) -> Option<f64> {
        let lost = self.rng.f64() < self.down_loss || self.out(t);
        let at = t + self.one_way();
        (!lost).then_some(at)
    }
}

struct Sim {
    t: f64,
    link: Link,
    schema: InputSchema,
    clock: TickClock,
    sync: ClockSync,
    history: InputHistory,
    sender: InputSender,
    server: ServerInputBuffer,
    server_tick: u64,
    stats: TransportStats,
    has_sample: bool,
    inputs: Vec<(f64, Vec<u8>)>,
    reports: Vec<(f64, ServerTimingReport)>,
    world: World,
    ac: AntiCheatServer,
    resyncs: usize,
    synthesized: u64,
    taps: Taps,
    /// Taps the client made and presses the game saw go down on the server.
    made: u64,
    seen: u64,
    /// The tap button in the frame the server handed out last.
    down: bool,
    /// The client taps in this span of seconds.
    tapping: (f64, f64),
}

impl Sim {
    fn new(seed: u64) -> Self {
        Self::with(Link::cross_continent_with_outages(seed), Taps::None)
    }

    fn with(link: Link, taps: Taps) -> Self {
        let mut schema = schema();
        let mut history = InputHistory::new(128);
        if taps != Taps::None {
            schema = schema.with_taps(&["jump"]).unwrap();
            // Without the mask the history leaves the counts a forger sets.
            if taps != Taps::Forged {
                history.set_tap_buttons(schema.tap_mask());
            }
        }
        let limits = InputLimits {
            sticks: vec![("move.x".into(), "move.y".into())],
            max_stick_view_rad_per_s: Some(STICK_CAP),
            ..InputLimits::default()
        };
        let mut ac = AntiCheatServer::new(MatchId(3), 60, 1.0, CaseBook::default());
        ac.register_validator(Box::new(
            InputValidator::new(limits, InputThresholds::default(), &schema).unwrap(),
        ));
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(ServerInputs::default());
        Self {
            t: 0.0,
            link,
            clock: TickClock::new(60).unwrap(),
            sync: ClockSync::new(ClockSyncConfig::default()).unwrap(),
            history,
            sender: InputSender::new(3),
            server: ServerInputBuffer::new(InputBufferConfig::default(), &schema).unwrap(),
            schema,
            server_tick: 0,
            stats: TransportStats::default(),
            has_sample: false,
            inputs: Vec::new(),
            reports: Vec::new(),
            world,
            ac,
            resyncs: 0,
            synthesized: 0,
            taps,
            made: 0,
            seen: 0,
            down: false,
            tapping: (0.0, f64::INFINITY),
        }
    }

    /// The client's frame for `tick`, or `None` when a forger leaves it out.
    fn client_frame(&mut self, tick: u64) -> Option<InputFrame> {
        let mut f = play_frame(tick, &self.schema);
        let (from, to) = self.tapping;
        if self.t < from || self.t >= to {
            return Some(f);
        }
        match self.taps {
            Taps::None => {}
            Taps::Every(every) => f.set_button(TAP, tick.is_multiple_of(every)),
            Taps::Hitching if tick.is_multiple_of(20) => {
                f.set_button(TAP, true);
                for at in 0..3u8 {
                    f.edges.push(ActionEdge {
                        button: TAP,
                        pressed: at % 2 == 0,
                        sub_tick: SubTick(at * 60),
                    });
                }
            }
            Taps::Hitching => f.set_button(TAP, tick.is_multiple_of(4)),
            Taps::Forged => {
                if !tick.is_multiple_of(3) {
                    return None;
                }
                f.tap_counts = tick / 3 * 9 % 16;
            }
        }
        self.made += u64::from(f.button(TAP));
        Some(f)
    }

    /// Runs `ticks` server ticks, tapping from 10 s in to 2 s before the end, so every tap has
    /// its time to arrive, and returns the events.
    fn tap_soak(&mut self, ticks: u64) -> Vec<ViolationEvent> {
        self.tapping = (10.0, ticks as f64 / HZ - 2.0);
        while self.server_tick < ticks {
            self.frame();
        }
        self.ac.take_events()
    }

    fn frame(&mut self) {
        self.t += FRAME_S;
        let t = self.t;
        // The server: each tick polls the arrivals (stamped with the poll's tick, as transport
        // does), takes the tick, runs anti-cheat and reports.
        while (self.server_tick + 1) as f64 / HZ <= t {
            self.server_tick += 1;
            let tick = self.server_tick;
            let now = tick as f64 / HZ;
            self.inputs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let n = self.inputs.partition_point(|(at, _)| *at <= now);
            for (_, bytes) in self.inputs.drain(..n).collect::<Vec<_>>() {
                self.server.receive(&bytes, tick as f64, tick);
            }
            let taken = self.server.take(tick).unwrap();
            if matches!(taken, TakenInput::Synthesized(_)) {
                self.synthesized += 1;
            }
            let down = taken.frame().button(TAP);
            self.seen += u64::from(down && !self.down);
            self.down = down;
            let inputs = self.world.resource_mut::<ServerInputs>().unwrap();
            inputs.tick = tick;
            inputs.by_connection.insert(CONN, taken.frame().clone());
            let report = self.server.timing_report(tick);
            inputs.stats.insert(CONN, *self.server.stats());
            self.ac.tick(&self.world, tick, &[CONN]);
            if let Some(at) = self.link.down(now) {
                self.reports.push((at, report));
            }
        }
        // The client: reports with RFC 6298 stats, then its kernel ticks.
        self.reports.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = self.reports.partition_point(|(at, _)| *at <= t);
        for (_, report) in self.reports.drain(..n).collect::<Vec<_>>() {
            let sample = (self.link.latency.0 * 2000.0) as f32;
            if self.has_sample {
                self.stats.rttvar_ms =
                    0.75 * self.stats.rttvar_ms + 0.25 * (self.stats.srtt_ms - sample).abs();
                self.stats.srtt_ms = 0.875 * self.stats.srtt_ms + 0.125 * sample;
            } else {
                self.stats.srtt_ms = sample;
                self.stats.rttvar_ms = sample / 2.0;
                self.has_sample = true;
            }
            self.stats.loss_ratio = 0.02;
            self.sync.on_server_report(&report, &self.stats);
            self.history.ack_through(report.last_input_tick_applied);
        }
        let ticks = self.clock.advance(FRAME_S);
        for _ in 0..ticks {
            let step = self.sync.advance();
            if matches!(step, PredictedStep::Resync { .. }) {
                self.resyncs += 1;
            }
            if let PredictedStep::Step { tick } | PredictedStep::Resync { tick } = step {
                let Some(frame) = self.client_frame(tick) else {
                    continue;
                };
                self.history.push(frame).unwrap();
                let mut bytes = Vec::new();
                self.sender
                    .encode(&self.history, &self.stats, &self.schema, &mut bytes)
                    .unwrap();
                if let Some(at) = self.link.up(t) {
                    self.inputs.push((at, bytes));
                }
            }
        }
        self.sync.apply(&mut self.clock);
    }
}

#[test]
fn a_bursty_honest_link_sends_nothing_to_review_in_ten_minutes() {
    for seed in [1, 2] {
        let mut sim = Sim::new(seed);
        while sim.t < 600.0 {
            sim.frame();
        }
        let events = sim.ac.take_events();
        let reviews: Vec<_> = events
            .iter()
            .filter(|e| e.severity >= Severity::Review)
            .collect();
        let stats = *sim.server.stats();
        let synth_events = events
            .iter()
            .filter(|e| e.detail.code == SYNTH_RATE)
            .count();
        println!(
            "seed {seed}: {} ticks, {} synthesised ({:.2}%), longest streak {}, {} late, {} \
             resync-sized reports, {} client resyncs, {} events ({} synthesised-share)",
            sim.server_tick,
            sim.synthesized,
            100.0 * sim.synthesized as f64 / sim.server_tick as f64,
            stats.longest_synthesized_streak,
            stats.late,
            stats.resync_reports,
            sim.resyncs,
            events.len(),
            synth_events,
        );
        // The outages did happen and the link did lose ticks.
        assert!(sim.synthesized >= 30 * 10, "{}", sim.synthesized);
        assert!(reviews.is_empty(), "seed {seed}: {reviews:?}");
    }
}

fn taps_reported(events: &[ViolationEvent]) -> (usize, usize) {
    let of = |severity| {
        events
            .iter()
            .filter(|e| e.detail.code == TAP_OVERFLOW && e.severity == severity)
            .count()
    };
    (of(Severity::Info), of(Severity::Review))
}

/// A link's name, how to make it from a seed, and how many seeds to run.
type LinkRow = (&'static str, fn(u64) -> Link, u64);

/// ACHT-24's soak row: an honest player who taps 5 or 10 times a second for 40,000 ticks loses no
/// tap and raises nothing at all, on `good_wifi` and at 1% loss in bursts.
///
/// At 15 taps a second a link that goes quiet for a third of a second leaves five presses to
/// recover, and netcode drops those still waiting after 16 ticks as stale (NETC-33): that row
/// may lose one press in a soak with a run that long, and still raises nothing.
#[test]
fn a_tap_heavy_player_loses_no_tap_and_raises_nothing() {
    let links: [LinkRow; 2] = [
        ("good_wifi", Link::good_wifi, 1),
        ("bursty 1%", Link::bursty, 4),
    ];
    let mut recovered = 0;
    for (name, link, seeds) in links {
        for (every, seed) in [11, 6, 4]
            .into_iter()
            .flat_map(|every| (1..=seeds).map(move |seed| (every, seed)))
        {
            let mut sim = Sim::with(link(seed), Taps::Every(every));
            let events = sim.tap_soak(40_000);
            let stats = *sim.server.stats();
            let lost = sim.made as i64 - sim.seen as i64;
            println!(
                "ACHT-24 {name}, a tap every {every} ticks, seed {seed}: {} ticks, {} synthesised \
                 (longest run {}), {lost} of {} taps lost, {} recovered, {} overflowed, {} events",
                sim.server_tick,
                sim.synthesized,
                stats.longest_synthesized_streak,
                sim.made,
                stats.recovered_taps,
                stats.tap_overflow,
                events.len(),
            );
            assert!(sim.made > 3_000);
            let allowed = i64::from(every == 4 && stats.longest_synthesized_streak > 16);
            assert!(
                (0..=allowed).contains(&lost),
                "{name} {every} seed {seed}: {lost} lost, {allowed} allowed"
            );
            assert_eq!(stats.tap_overflow, 0);
            assert!(events.is_empty(), "{name} {every} seed {seed}: {events:?}");
            recovered += stats.recovered_taps;
        }
    }
    assert!(recovered > 50, "{recovered}: the loss never hit a tap");
}

/// ACHT-24: an honest hitch can overflow (its presses are all in one frame, and that frame's own
/// tick can be the one that ran synthesised), but not often enough for review, even with three
/// hitches a second on a link that loses bursts.
#[test]
fn a_hitching_player_is_never_sent_to_review_for_taps() {
    let mut overflowed = 0;
    for seed in 1..=4 {
        let mut sim = Sim::with(Link::bursty(seed), Taps::Hitching);
        let events = sim.tap_soak(40_000);
        let (info, review) = taps_reported(&events);
        println!(
            "ACHT-24 hitching, bursty 1%, seed {seed}: {} overflowed, {info} Info, {review} Review",
            sim.server.stats().tap_overflow
        );
        assert_eq!(review, 0, "seed {seed}");
        overflowed += info;
    }
    assert!(
        overflowed > 0,
        "no hitch overflowed: the test proves nothing"
    );
}

/// ACHT-24: a client that keeps claiming more presses than its missing ticks could hold goes to
/// review within a second, and is applied no more than the clamp.
#[test]
fn forged_tap_counts_go_to_review() {
    let mut sim = Sim::with(Link::good_wifi(1), Taps::Forged);
    let events = sim.tap_soak(1_200);
    let first = events
        .iter()
        .find(|e| e.detail.code == TAP_OVERFLOW && e.severity == Severity::Review)
        .expect("a review");
    assert!((600..690).contains(&first.at_tick), "{first:?}");
    assert!(sim.server.stats().tap_overflow > 1_000);
    // At most one press for each run of two missing ticks.
    assert!(sim.server.stats().recovered_taps <= 1_200 / 3);
}
