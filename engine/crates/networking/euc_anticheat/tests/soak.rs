//! ACHT-04: an honest client on a bursty link sends nothing to review. Ten minutes of netcode's
//! clock controller, input sender and server jitter buffer, in simulated seconds, over the
//! `cross_continent` profile's shape (75 ms each way, 6 ms jitter, burst loss up, 1% loss down)
//! with a 300 ms outage both ways every 20 s: a Wi-Fi stall or a mobile hand-off. Each server tick
//! puts the taken frame and the buffer's counters in `ServerInputs` and runs the anti-cheat on
//! them, as the server loop does. Nothing reads a wall clock.

use euc_anticheat::input_codes::SYNTH_RATE;
use euc_anticheat::{
    AntiCheatServer, CaseBook, InputLimits, InputThresholds, InputValidator, MatchId, Severity,
};
use euc_ecs::{World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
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
            outage: (10.0, 0.3, 20.0),
        }
    }

    fn out(&self, t: f64) -> bool {
        let (at, len, period) = self.outage;
        let phase = t % period;
        phase >= at && phase < at + len
    }

    /// 75 ms, with Normal jitter of σ 6 ms.
    fn one_way(&mut self) -> f64 {
        let n: f64 = (0..12).map(|_| self.rng.f64()).sum::<f64>() - 6.0;
        (0.075 + n * 0.006).max(0.001)
    }

    /// The arrival time of a datagram sent upstream at `t`, or `None` when it is lost.
    fn up(&mut self, t: f64) -> Option<f64> {
        let lost = self.up.lost(&mut self.rng) | self.out(t);
        let at = t + self.one_way();
        (!lost).then_some(at)
    }

    fn down(&mut self, t: f64) -> Option<f64> {
        let lost = self.rng.f64() < 0.01 || self.out(t);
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
}

impl Sim {
    fn new(seed: u64) -> Self {
        let schema = schema();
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
            link: Link::cross_continent_with_outages(seed),
            clock: TickClock::new(60).unwrap(),
            sync: ClockSync::new(ClockSyncConfig::default()).unwrap(),
            history: InputHistory::new(128),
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
        }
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
            let sample = 150.0f32;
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
                self.history.push(play_frame(tick, &self.schema)).unwrap();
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
