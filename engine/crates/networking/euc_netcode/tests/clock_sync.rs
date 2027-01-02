//! NETC-01: clock sync over a deterministic link model.
//!
//! The model: the server ticks at exactly 60 Hz (less any ticks a stall drops), the client's
//! `TickClock` advances by 1/240 s frames with `ClockSync::apply` after each, and every input
//! arrives after the uplink delay. The server measures each input's arrival margin (its tick minus
//! the server's fractional tick at arrival) and sends one report per server tick after the
//! downlink delay; the client keeps RFC 6298 smoothed RTT stats. Times are simulated seconds, so
//! nothing here reads a wall clock.

use euc_kernel::TickClock;
use euc_math::{Rng, StreamId};
use euc_netcode::{
    ClockSync, ClockSyncConfig, NetcodeError, PredictedStep, ReportOutcome, ServerTimingReport,
};
use euc_transport::TransportStats;

const FRAME: f64 = 1.0 / 240.0;
const HZ: f64 = 60.0;

/// Round trip, split evenly, in seconds, as a function of time.
type Rtt = Box<dyn Fn(f64) -> f64>;

struct Sim {
    t: f64,
    rtt: Rtt,
    jitter_sigma: f64,
    rng: Rng,
    /// Server stall: from `stall_at`, the server's clock stops for `stall_for` seconds and never
    /// catches up (KERN-10 drops deadlines, never tick numbers).
    stall_at: f64,
    stall_for: f64,
    server_target: f32,
    last_server_tick: u64,
    newest_margin: Option<f32>,
    late: u16,
    last_applied: u64,
    /// Added to the next report's margin once (an outlier).
    spike: Option<f32>,
    inputs: Vec<(f64, u64)>,
    reports: Vec<(f64, ServerTimingReport)>,
    stats: TransportStats,
    has_sample: bool,
    clock: TickClock,
    sync: ClockSync,
    /// Server-measured margins: (arrival time, margin).
    margins: Vec<(f64, f32)>,
    steps: Vec<PredictedStep>,
    /// Per frame: (time, dilation).
    dilations: Vec<(f64, f32)>,
}

impl Sim {
    fn new(nudge: f64, rtt: Rtt) -> Self {
        let mut clock = TickClock::new(60).unwrap();
        clock.set_max_time_scale_nudge(nudge);
        let sync = ClockSync::new(ClockSyncConfig {
            max_nudge: nudge,
            ..ClockSyncConfig::default()
        })
        .unwrap();
        Self {
            t: 0.0,
            rtt,
            jitter_sigma: 0.0,
            rng: Rng::stream(10, StreamId(1)),
            stall_at: f64::INFINITY,
            stall_for: 0.0,
            server_target: 1.0,
            last_server_tick: 0,
            newest_margin: None,
            late: 0,
            last_applied: 0,
            spike: None,
            inputs: Vec::new(),
            reports: Vec::new(),
            stats: TransportStats::default(),
            has_sample: false,
            clock,
            sync,
            margins: Vec::new(),
            steps: Vec::new(),
            dilations: Vec::new(),
        }
    }

    fn server_fraction(&self, t: f64) -> f64 {
        let lost = (t - self.stall_at).clamp(0.0, self.stall_for);
        (t - lost) * HZ
    }

    fn one_way(&mut self, t: f64) -> f64 {
        let base = (self.rtt)(t) / 2.0;
        if self.jitter_sigma == 0.0 {
            return base;
        }
        // Approximately Normal: the sum of 12 uniforms, less 6.
        let n: f64 = (0..12).map(|_| self.rng.f64()).sum::<f64>() - 6.0;
        (base + n * self.jitter_sigma).max(0.001)
    }

    /// One frame of `dt` seconds on the client (the server and link always move by `dt`).
    fn frame(&mut self, dt: f64) {
        let t0 = self.t;
        self.t += dt;
        let t = self.t;
        // The server takes the inputs that arrived.
        self.inputs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let arrived = self.inputs.partition_point(|(at, _)| *at <= t);
        for (at, tick) in self.inputs.drain(..arrived).collect::<Vec<_>>() {
            let margin = (tick as f64 - self.server_fraction(at)) as f32;
            self.margins.push((at, margin));
            if margin < 0.0 {
                self.late = self.late.wrapping_add(1);
            }
            self.last_applied = self.last_applied.max(tick.min(self.last_server_tick));
            self.newest_margin = Some(margin);
        }
        // One report per server tick crossed.
        let now_tick = self.server_fraction(t).floor() as u64;
        let _ = t0;
        while self.last_server_tick < now_tick {
            self.last_server_tick += 1;
            let margin = self
                .newest_margin
                .take()
                .map(|m| m + self.spike.take().unwrap_or(0.0));
            let report = ServerTimingReport {
                server_tick: self.last_server_tick,
                last_input_tick_applied: self.last_applied.min(self.last_server_tick),
                input_buffer_occupancy_ticks: margin,
                input_buffer_target_ticks: self.server_target,
                inputs_late: self.late,
                inputs_dropped: 0,
                confirms: euc_netcode::HitConfirms::NONE,
                server_ticks_dropped: 0,
            };
            // Through the codec, as the owner slot carries it.
            let mut bytes = Vec::new();
            report.to_bytes(&mut bytes);
            let report = ServerTimingReport::from_bytes(&bytes).unwrap();
            let at = t + self.one_way(t);
            self.reports.push((at, report));
        }
        // The client reads the reports that arrived, with RFC 6298 stats.
        self.reports.sort_by(|a, b| a.0.total_cmp(&b.0));
        let arrived = self.reports.partition_point(|(at, _)| *at <= t);
        for (_, report) in self.reports.drain(..arrived).collect::<Vec<_>>() {
            let sample = ((self.rtt)(t) * 1000.0) as f32;
            if self.has_sample {
                self.stats.rttvar_ms =
                    0.75 * self.stats.rttvar_ms + 0.25 * (self.stats.srtt_ms - sample).abs();
                self.stats.srtt_ms = 0.875 * self.stats.srtt_ms + 0.125 * sample;
            } else {
                self.stats.srtt_ms = sample;
                self.stats.rttvar_ms = sample / 2.0;
                self.has_sample = true;
            }
            self.sync.on_server_report(&report, &self.stats);
        }
        // The client's kernel ticks: one `advance` each, and an input for each predicted tick.
        let ticks = self.clock.advance(dt);
        for _ in 0..ticks {
            let step = self.sync.advance();
            if let PredictedStep::Step { tick } | PredictedStep::Resync { tick } = step {
                let at = t + self.one_way(t);
                self.inputs.push((at, tick));
            }
            self.steps.push(step);
        }
        let scale = self.sync.apply(&mut self.clock);
        self.dilations.push((t, scale as f32));
    }

    fn run_until(&mut self, end: f64) {
        while self.t < end {
            self.frame(FRAME);
        }
    }

    /// Seconds after `from` until every margin from then on is inside `target ± 0.5`.
    fn settled_after(&self, from: f64, target: f32) -> f64 {
        let last_out = self
            .margins
            .iter()
            .filter(|(at, m)| *at >= from && (m - target).abs() > 0.5)
            .map(|(at, _)| *at)
            .fold(from, f64::max);
        last_out - from
    }

    fn steps_since(&self, from_step: usize) -> &[PredictedStep] {
        &self.steps[from_step..]
    }
}

/// Every Step and Resync tick is higher than the one before, and every Step is the one before
/// plus 1.
fn assert_monotonic(steps: &[PredictedStep]) {
    let mut last: Option<u64> = None;
    for step in steps {
        match *step {
            PredictedStep::Step { tick } => {
                if let Some(prev) = last {
                    assert_eq!(tick, prev + 1, "a step skipped or repeated");
                }
                last = Some(tick);
            }
            PredictedStep::Resync { tick } => {
                if let Some(prev) = last {
                    assert!(tick > prev, "a resync went back: {prev} -> {tick}");
                }
                last = Some(tick);
            }
            PredictedStep::Hold => {}
        }
    }
}

fn fixed(rtt: f64) -> Rtt {
    Box::new(move |_| rtt)
}

fn step_at(at: f64, before: f64, after: f64) -> Rtt {
    Box::new(move |t| if t < at { before } else { after })
}

#[test]
fn connect_converges() {
    for rtt in [0.05, 0.08, 0.15, 0.25] {
        for nudge in [0.02, 0.05] {
            let mut sim = Sim::new(nudge, fixed(rtt));
            sim.run_until(6.0);
            let resyncs = sim
                .steps
                .iter()
                .filter(|s| matches!(s, PredictedStep::Resync { .. }))
                .count();
            assert_eq!(
                resyncs, 1,
                "{rtt} s, nudge {nudge}: connect is the only resync"
            );
            assert_eq!(sim.sync.resyncs(), 0);
            assert_eq!(sim.sync.holds(), 0);
            let first_report = rtt / 2.0 + 1.0 / HZ;
            let settled = sim.settled_after(first_report, 1.0);
            println!("connect at {rtt} s RTT, nudge {nudge}: settled in {settled:.2} s");
            assert!(
                settled <= 2.0,
                "connect at {rtt} s RTT, nudge {nudge} took {settled:.2} s"
            );
            assert_monotonic(&sim.steps);
        }
    }
}

/// An RTT the mode does not support (the lead it needs is past `netcode.max_lead_ms`): the lead
/// stays at the bound and the inputs arrive late, with no resync loop.
#[test]
fn lead_never_passes_max_lead() {
    for rtt in [0.65, 0.7] {
        let mut sim = Sim::new(0.05, fixed(rtt));
        // Connect.
        while !sim
            .steps
            .iter()
            .any(|s| matches!(s, PredictedStep::Resync { .. }))
        {
            sim.frame(FRAME);
        }
        let from = sim.steps.len();
        let bound = 300.0 + 1000.0 / HZ as f32;
        let mut worst = f32::MIN;
        while sim.t < 10.0 {
            sim.frame(FRAME);
            if sim.t >= 2.0 {
                worst = worst.max(sim.sync.lead_ms());
            }
        }
        let steps = sim.steps_since(from);
        let resyncs = steps
            .iter()
            .filter(|s| matches!(s, PredictedStep::Resync { .. }))
            .count();
        let holds = steps.iter().filter(|s| **s == PredictedStep::Hold).count();
        // One correction holds for several ticks in a row: count the runs.
        let runs = steps
            .windows(2)
            .filter(|w| w[0] != PredictedStep::Hold && w[1] == PredictedStep::Hold)
            .count();
        println!("{rtt} s RTT: lead at most {worst:.1} ms, {holds} held ticks in {runs} holds");
        assert_eq!(resyncs, 0, "{rtt} s RTT: no resync after connect");
        assert!(runs <= 1, "{rtt} s RTT: {runs} holds");
        assert!(
            worst <= bound,
            "{rtt} s RTT: lead {worst:.1} ms past {bound:.1} ms"
        );
        assert_monotonic(&sim.steps);
    }
}

const STEP_AT: f64 = 15.0;

#[test]
fn rtt_step_100ms_converges_without_a_jump() {
    let mut times = Vec::new();
    for nudge in [0.02, 0.05] {
        for (before, after) in [(0.05, 0.15), (0.15, 0.05)] {
            // The step comes once the connect lead (which carries 2 x the first rttvar of
            // RFC 6298, R/2) has bled off at either nudge, so this measures only the step.
            let mut sim = Sim::new(nudge, step_at(STEP_AT, before, after));
            sim.run_until(STEP_AT);
            assert!(
                sim.settled_after(STEP_AT - 1.0, 1.0) == 0.0,
                "nudge {nudge}, RTT {before} s: not settled before the step"
            );
            let from = sim.steps.len();
            sim.run_until(STEP_AT + 8.0);
            let settled = sim.settled_after(STEP_AT, 1.0);
            times.push((nudge, before, after, settled));
            assert!(
                settled <= 4.0,
                "nudge {nudge}, {before} -> {after}: {settled:.2} s"
            );
            if nudge == 0.05 {
                assert!(
                    settled <= 2.0,
                    "nudge {nudge}, {before} -> {after}: {settled:.2} s against 2 s"
                );
            }
            for step in sim.steps_since(from) {
                assert!(
                    matches!(step, PredictedStep::Step { .. }),
                    "nudge {nudge}, {before} -> {after}: {step:?} after connect"
                );
            }
            assert_monotonic(&sim.steps);
            for (_, d) in &sim.dilations {
                assert!(
                    (*d as f64 - 1.0).abs() <= nudge + 1e-6,
                    "dilation {d} past {nudge}"
                );
            }
        }
    }
    for (nudge, before, after, settled) in times {
        println!(
            "nudge {nudge}: RTT {} -> {} ms settled in {settled:.2} s",
            before * 1000.0,
            after * 1000.0
        );
    }
}

#[test]
fn client_stall_resyncs_forward() {
    let mut sim = Sim::new(0.05, fixed(0.08));
    sim.run_until(4.0);
    let from = sim.steps.len();
    sim.frame(0.5);
    sim.run_until(8.0);
    let resyncs: Vec<_> = sim
        .steps_since(from)
        .iter()
        .filter(|s| matches!(s, PredictedStep::Resync { .. }))
        .collect();
    assert_eq!(resyncs.len(), 1, "{resyncs:?}");
    assert_monotonic(&sim.steps);
    assert!(sim.settled_after(6.0, 1.0) <= 2.0);

    let mut sim = Sim::new(0.05, fixed(0.08));
    sim.run_until(4.0);
    let from = sim.steps.len();
    sim.frame(0.2);
    sim.run_until(8.0);
    assert!(
        sim.steps_since(from)
            .iter()
            .all(|s| matches!(s, PredictedStep::Step { .. })),
        "a 200 ms stall only dilates"
    );
    assert!(sim.settled_after(6.0, 1.0) <= 2.0);
}

#[test]
fn server_stall_holds_never_goes_back() {
    let mut sim = Sim::new(0.05, fixed(0.08));
    sim.stall_at = 4.0;
    sim.stall_for = 0.5;
    sim.run_until(4.0);
    let from = sim.steps.len();
    sim.run_until(10.0);
    let holds = sim
        .steps_since(from)
        .iter()
        .filter(|s| **s == PredictedStep::Hold)
        .count();
    println!("server stall of 30 ticks: {holds} holds");
    assert!((25..=35).contains(&holds), "{holds} holds");
    assert!(sim
        .steps_since(from)
        .iter()
        .all(|s| !matches!(s, PredictedStep::Resync { .. })));
    assert_monotonic(&sim.steps);
    let settled = sim.settled_after(4.5, 1.0);
    assert!(settled <= 4.0, "{settled:.2} s after the stall");
}

#[test]
fn jitter_stays_in_dead_band() {
    let mut sim = Sim::new(0.05, fixed(0.08));
    sim.jitter_sigma = 0.004;
    sim.run_until(3.0);
    let from = sim.steps.len();
    let frames_from = sim.dilations.len();
    sim.run_until(20.0);
    assert!(sim
        .steps_since(from)
        .iter()
        .all(|s| matches!(s, PredictedStep::Step { .. })));
    let at_one = sim.dilations[frames_from..]
        .iter()
        .filter(|(_, d)| *d == 1.0)
        .count();
    println!(
        "jitter σ = 4 ms: {:.0}% of frames at a scale of 1.0",
        100.0 * at_one as f64 / (sim.dilations.len() - frames_from) as f64
    );
}

#[test]
fn one_late_spike_barely_moves_dilation() {
    let mut sim = Sim::new(0.05, fixed(0.08));
    sim.run_until(5.0);
    let frames_from = sim.dilations.len();
    let base = sim.dilations[frames_from - 1].1;
    sim.spike = Some(-6.0);
    sim.run_until(6.0);
    let worst = sim.dilations[frames_from..]
        .iter()
        .map(|(_, d)| (d - base).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 0.005, "one spike moved the dilation by {worst}");
}

#[test]
fn target_follows_the_server() {
    let mut sim = Sim::new(0.05, fixed(0.08));
    sim.run_until(4.0);
    sim.server_target = 2.5;
    sim.run_until(10.0);
    let settled = sim.settled_after(4.0, 2.5);
    assert!(settled <= 3.0, "{settled:.2} s to follow the target");
}

#[test]
fn dilation_never_leaves_the_bound() {
    let weird = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -5.0,
        1e30,
        -1e30,
        3.0,
    ];
    for nudge in [0.0, 0.02, 0.05] {
        let mut rng = Rng::stream(7, StreamId(2));
        let mut clock = TickClock::new(60).unwrap();
        clock.set_max_time_scale_nudge(nudge);
        let mut sync = ClockSync::new(ClockSyncConfig {
            max_nudge: nudge,
            ..ClockSyncConfig::default()
        })
        .unwrap();
        let mut tick = 0u64;
        for _ in 0..1_000 {
            tick += u64::from(rng.range_u32(0..4));
            let pick = |rng: &mut Rng| weird[rng.range_u32(0..weird.len() as u32) as usize];
            let report = ServerTimingReport {
                server_tick: if rng.chance(0.01) { u64::MAX } else { tick },
                last_input_tick_applied: tick.saturating_sub(u64::from(rng.range_u32(0..5))),
                input_buffer_occupancy_ticks: if rng.chance(0.2) {
                    None
                } else if rng.chance(0.2) {
                    Some(pick(&mut rng))
                } else {
                    Some(rng.f32() * 40.0 - 20.0)
                },
                input_buffer_target_ticks: if rng.chance(0.2) {
                    pick(&mut rng)
                } else {
                    rng.f32() * 4.0
                },
                inputs_late: rng.next_u32() as u16,
                inputs_dropped: rng.next_u32() as u16,
                confirms: euc_netcode::HitConfirms::NONE,
                server_ticks_dropped: 0,
            };
            let stats = TransportStats {
                srtt_ms: if rng.chance(0.2) {
                    pick(&mut rng)
                } else {
                    rng.f32() * 400.0
                },
                rttvar_ms: if rng.chance(0.2) {
                    pick(&mut rng)
                } else {
                    rng.f32() * 100.0
                },
                ..TransportStats::default()
            };
            sync.on_server_report(&report, &stats);
            for _ in 0..rng.range_u32(0..6) {
                sync.advance();
                let scale = sync.apply(&mut clock);
                assert!(scale.is_finite());
                assert!((scale - 1.0).abs() <= nudge + 1e-12, "{scale} past {nudge}");
                let d = sync.time_dilation();
                assert!(d.is_finite() && (f64::from(d) - 1.0).abs() <= nudge + 1e-6);
                assert!(sync.lead_ms().is_finite() || !sync.is_synced());
            }
        }
    }
}

#[test]
fn same_inputs_same_outputs() {
    let run = || {
        let mut sim = Sim::new(0.05, step_at(4.0, 0.05, 0.15));
        sim.jitter_sigma = 0.004;
        sim.run_until(10.0);
        (
            sim.steps,
            sim.dilations
                .iter()
                .map(|(t, d)| (t.to_bits(), d.to_bits()))
                .collect::<Vec<_>>(),
        )
    };
    assert!(run() == run(), "two runs differ");
}

#[test]
fn old_reports_are_ignored() {
    let mut sync = ClockSync::new(ClockSyncConfig::default()).unwrap();
    let stats = TransportStats {
        srtt_ms: 50.0,
        rttvar_ms: 5.0,
        ..TransportStats::default()
    };
    let report = |tick| ServerTimingReport {
        server_tick: tick,
        last_input_tick_applied: tick,
        input_buffer_occupancy_ticks: Some(1.0),
        input_buffer_target_ticks: 1.0,
        inputs_late: 0,
        inputs_dropped: 0,
        confirms: euc_netcode::HitConfirms::NONE,
        server_ticks_dropped: 0,
    };
    assert!(!sync.is_synced());
    assert_eq!(sync.advance(), PredictedStep::Hold, "no report yet");
    assert_eq!(
        sync.on_server_report(&report(100), &stats),
        ReportOutcome::Applied
    );
    assert!(matches!(sync.advance(), PredictedStep::Resync { .. }));
    assert!(sync.is_synced());
    assert_eq!(
        sync.on_server_report(&report(100), &stats),
        ReportOutcome::Ignored
    );
    assert_eq!(
        sync.on_server_report(&report(99), &stats),
        ReportOutcome::Ignored
    );
    assert_eq!(
        sync.on_server_report(&report(101), &stats),
        ReportOutcome::Applied
    );
    let mut bad = report(102);
    bad.last_input_tick_applied = 103;
    assert_eq!(sync.on_server_report(&bad, &stats), ReportOutcome::Ignored);
}

/// TRAN-24 follow-up: a round trip from the handshake alone (exact, or an upper bound after a
/// resend) is not used until a data sample: the connect is from the server's tick, as before
/// the seed.
#[test]
fn a_handshake_round_trip_alone_is_not_used() {
    let report = |tick| ServerTimingReport {
        server_tick: tick,
        last_input_tick_applied: tick,
        input_buffer_occupancy_ticks: Some(1.0),
        input_buffer_target_ticks: 1.0,
        inputs_late: 0,
        inputs_dropped: 0,
        confirms: euc_netcode::HitConfirms::NONE,
        server_ticks_dropped: 0,
    };
    let connect = |stats: &TransportStats| {
        let mut sync = ClockSync::new(ClockSyncConfig::default()).unwrap();
        assert_eq!(
            sync.on_server_report(&report(100), stats),
            ReportOutcome::Applied
        );
        match sync.advance() {
            PredictedStep::Resync { tick } => tick,
            other => panic!("{other:?}"),
        }
    };
    let seeded = TransportStats {
        srtt_ms: 400.0,
        rttvar_ms: 150.0,
        rtt_handshake_only: true,
        ..TransportStats::default()
    };
    let none = TransportStats::default();
    assert_eq!(connect(&seeded), connect(&none), "as with no round trip");
    let data = TransportStats {
        srtt_ms: 400.0,
        rttvar_ms: 150.0,
        ..TransportStats::default()
    };
    assert!(
        connect(&data) > connect(&none) + 10,
        "a data sample is used"
    );
}

#[test]
fn only_30_and_60_hz() {
    let at = |tick_hz| {
        ClockSync::new(ClockSyncConfig {
            tick_hz,
            ..ClockSyncConfig::default()
        })
    };
    for hz in [0, 20, 128] {
        assert!(matches!(at(hz), Err(NetcodeError::UnsupportedTickRate(h)) if h == hz));
    }
    for hz in euc_netcode::TICK_RATES {
        assert!(at(hz).is_ok(), "{hz} Hz");
    }
}

#[test]
fn apply_reports_the_kernels_scale() {
    let mut clock = TickClock::new(60).unwrap();
    clock.set_max_time_scale_nudge(0.02);
    let mut sync = ClockSync::new(ClockSyncConfig {
        max_nudge: 0.05,
        ..ClockSyncConfig::default()
    })
    .unwrap();
    let stats = TransportStats {
        srtt_ms: 50.0,
        rttvar_ms: 5.0,
        ..TransportStats::default()
    };
    let report = |tick, margin| ServerTimingReport {
        server_tick: tick,
        last_input_tick_applied: tick,
        input_buffer_occupancy_ticks: Some(margin),
        input_buffer_target_ticks: 1.0,
        inputs_late: 0,
        inputs_dropped: 0,
        confirms: euc_netcode::HitConfirms::NONE,
        server_ticks_dropped: 0,
    };
    sync.on_server_report(&report(100, 1.0), &stats);
    sync.advance();
    // Inputs arrive 2 ticks late: the controller wants 1 + 0.05 (saturated).
    for tick in 110..120 {
        sync.on_server_report(&report(tick, -1.5), &stats);
    }
    let took = sync.apply(&mut clock);
    assert_eq!(took, 1.02);
    assert_eq!(sync.time_dilation(), 1.02);
}

/// NETC-54: a report whose dropped-tick count moved holds the predicted tick for the ticks the
/// server dropped, at once, however the margins stand; counted apart from resyncs. A count that
/// wraps is read with `wrapping_sub`, the first report's is only a baseline, and a client whose
/// lead is already at its target (its own frames stalled too) holds no further than it.
#[test]
fn dropped_server_ticks_are_held_out_of_the_lead_at_once() {
    let stats = TransportStats {
        srtt_ms: 50.0,
        rttvar_ms: 5.0,
        ..TransportStats::default()
    };
    let report = |tick, dropped| ServerTimingReport {
        server_tick: tick,
        last_input_tick_applied: tick,
        input_buffer_occupancy_ticks: Some(1.0),
        input_buffer_target_ticks: 1.0,
        inputs_late: 0,
        inputs_dropped: 0,
        confirms: euc_netcode::HitConfirms::NONE,
        server_ticks_dropped: dropped,
    };
    // Synced and steady at the lead target, with a count that starts near the wrap.
    let base = u16::MAX - 2;
    let steady = || {
        let mut sync = ClockSync::new(ClockSyncConfig::default()).unwrap();
        sync.on_server_report(&report(100, base), &stats);
        assert!(matches!(sync.advance(), PredictedStep::Resync { .. }));
        for tick in 101..160 {
            sync.on_server_report(&report(tick, base), &stats);
            assert!(matches!(sync.advance(), PredictedStep::Step { .. }));
        }
        assert_eq!(
            sync.server_ticks_dropped(),
            0,
            "the first count is a baseline"
        );
        sync
    };
    // The server stalls for 14 ticks and runs 8: its tick moves 8 for 14 of the client's.
    let mut sync = steady();
    for _ in 0..14 {
        assert!(matches!(sync.advance(), PredictedStep::Step { .. }));
    }
    let before = sync.predicted_tick();
    sync.on_server_report(&report(167, base.wrapping_add(6)), &stats);
    assert_eq!(sync.server_ticks_dropped(), 6);
    let steps: Vec<_> = (0..8).map(|_| sync.advance()).collect();
    assert_eq!(&steps[..6], &[PredictedStep::Hold; 6], "{steps:?}");
    assert_eq!(steps[6], PredictedStep::Step { tick: before + 1 });
    assert_eq!(sync.server_drop_holds(), 6);
    assert_eq!(sync.holds(), 6);
    assert_eq!(sync.resyncs(), 0, "not a resync");

    // The same drop when the client's own frames dropped the same ticks: its lead never grew,
    // so it holds nothing.
    let mut sync = steady();
    for _ in 0..8 {
        assert!(matches!(sync.advance(), PredictedStep::Step { .. }));
    }
    sync.on_server_report(&report(167, base.wrapping_add(6)), &stats);
    assert_eq!(sync.server_ticks_dropped(), 6);
    assert!(matches!(sync.advance(), PredictedStep::Step { .. }));
    assert_eq!(sync.server_drop_holds(), 0);
}
