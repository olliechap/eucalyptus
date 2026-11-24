//! The module spec's performance budgets as perf-gate benchmarks.
//!
//! Each `bench_*` test is ignored; the perf gate runs them in release with `--ignored bench_` and
//! judges the samples `euc_verify_harness::bench` logs against `verify/baselines/` and the spec's
//! hard limits. Nothing here asserts a time. A smoke run of each fixture runs inside `cargo test`.

use euc_input::{InputFrame, InputSchema};
use euc_netcode::{InputBufferConfig, InputHistory, InputSender, ServerInputBuffer};
use euc_transport::TransportStats;
use euc_verify_harness::bench::measure;

mod interp_fixture;

const CLIENTS: usize = 150;

fn schema() -> InputSchema {
    let buttons = [
        "fire", "aim", "jump", "crouch", "sprint", "reload", "use", "melee", "grenade", "next",
        "prev", "ping",
    ];
    InputSchema::new(&buttons, &[("move_x", 8), ("move_y", 8)]).unwrap()
}

fn frame(tick: u64, client: usize, schema: &InputSchema) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    let t = tick as f32 + client as f32;
    f.view.yaw = (t * 0.013).sin() * 3.0;
    f.view.pitch = (t * 0.007).cos() * 0.5;
    f.axes[0] = (t * 0.05).sin();
    f.axes[1] = 1.0;
    f.set_button(0, (tick / 7).is_multiple_of(3));
    f.quantized(schema)
}

/// 150 clients' buffers and, per client, the 6-frame message for each of the next ticks.
struct Fixture {
    buffers: Vec<ServerInputBuffer>,
    /// messages[tick % len][client]
    messages: Vec<Vec<Vec<u8>>>,
    tick: u64,
}

impl Fixture {
    fn new(ticks: usize) -> Self {
        let schema = schema();
        let sender = InputSender::new(6);
        let mut messages = vec![Vec::with_capacity(CLIENTS); ticks];
        for client in 0..CLIENTS {
            let mut history = InputHistory::new(64);
            for (i, row) in messages.iter_mut().enumerate() {
                // From tick 1, frames 2 ticks ahead of the tick they arrive in, acked 5 behind.
                let tick = i as u64 + 1;
                history.push(frame(tick, client, &schema)).unwrap();
                history.ack_through(tick.saturating_sub(6));
                let mut out = Vec::new();
                sender
                    .encode(&history, &TransportStats::default(), &schema, &mut out)
                    .unwrap();
                row.push(out);
            }
        }
        let buffers = (0..CLIENTS)
            .map(|_| ServerInputBuffer::new(InputBufferConfig::default(), &schema).unwrap())
            .collect();
        Self {
            buffers,
            messages,
            tick: 1,
        }
    }

    /// One server tick: each client's message received, the tick taken, the report built.
    fn tick(&mut self) {
        // Row i carries ticks up to i + 1; at server tick t the client is 2 ticks ahead.
        let row = &self.messages[(self.tick as usize + 1) % self.messages.len()];
        let mut applied = 0u64;
        for (buffer, bytes) in self.buffers.iter_mut().zip(row) {
            buffer.receive(bytes, self.tick as f64 + 0.5, self.tick);
            let taken = buffer.take(self.tick).unwrap();
            applied += taken.frame().tick;
            let report = buffer.timing_report(self.tick);
            applied += report.last_input_tick_applied;
        }
        std::hint::black_box(applied);
        self.tick += 1;
    }
}

#[test]
fn input_buffer_fixture_smoke() {
    let mut f = Fixture::new(64);
    for _ in 0..200 {
        f.tick();
    }
    // The rows repeat every 64 ticks, so after the first lap the frames are behind the window;
    // the first lap is all real, and the fixture keeps exercising receive, take and report.
    assert!(f.buffers.iter().all(|b| b.stats().real >= 60));
}

/// Module spec, Performance budgets: "Server input buffer handling, 150 clients", ≤ 0.05 ms per
/// tick (hard 0.1 ms). One 6-frame message per client, one take and one report.
#[test]
#[ignore = "a benchmark"]
fn bench_input_buffer_150() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut f = Fixture::new(4096);
    // Past the first 64 ticks, so no tick from the start is still waiting for a late frame.
    for _ in 0..100 {
        f.tick();
    }
    measure("euc_netcode::bench_input_buffer_150", || f.tick());
}

#[test]
fn interp_fixture_smoke() {
    let mut f = interp_fixture::Fixture::new(450);
    for _ in 0..30 {
        f.frame();
    }
    let clock = f
        .world
        .resource::<euc_netcode::InterpolationClock>()
        .unwrap();
    let stats = clock.stats();
    assert_eq!(stats.starved_frames, 0, "{stats:?}");
    assert_eq!(stats.samples, 450 * 90);
    assert_eq!(stats.extrapolated, 0);
    assert!(f
        .entities
        .iter()
        .all(|&e| f.world.get::<euc_physics::VisualOffset>(e).is_some()));
}

/// Module spec, Performance budgets: "Client interpolation of 150 remote pawns + 300
/// vehicles/props per frame", ≤ 0.15 ms (hard 0.3 ms). One frame: the clock steps, a state for
/// each of the 450 entities goes into its buffer, and each is sampled and drawn.
#[test]
#[ignore = "a benchmark"]
fn bench_interp_450() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut f = interp_fixture::Fixture::new(450);
    measure("euc_netcode::bench_interp_450", || f.frame());
}

#[test]
fn interp_extrapolating_fixture_smoke() {
    let mut f = interp_fixture::Fixture::extrapolating(450);
    let before = f
        .world
        .resource::<euc_netcode::InterpolationClock>()
        .unwrap()
        .stats();
    for _ in 0..10 {
        f.frame();
    }
    let s = f
        .world
        .resource::<euc_netcode::InterpolationClock>()
        .unwrap()
        .stats();
    // Every sample ran on; each frame swept its budget and held the rest.
    assert_eq!(s.extrapolated - before.extrapolated, 450 * 10, "{s:?}");
    let budget = u64::from(euc_netcode::MAX_EXTRAPOLATION_SWEEPS);
    assert_eq!(s.sweeps - before.sweeps, budget * 10, "{s:?}");
    assert_eq!(
        s.sweeps_over_budget - before.sweeps_over_budget,
        (450 - budget) * 10
    );
}

/// NETC-46's worst case, reported beside the line above: all 450 entities extrapolating every
/// frame, with colliders over a static floor, so each frame casts its full budget of
/// [`euc_netcode::MAX_EXTRAPOLATION_SWEEPS`] sweeps and holds the rest. The 0.15 ms budget is
/// for the steady line; this one is reported with its cost.
#[test]
#[ignore = "a benchmark"]
fn bench_interp_extrapolating_450() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut f = interp_fixture::Fixture::extrapolating(450);
    measure("euc_netcode::bench_interp_extrapolating_450", || f.frame());
}

/// NETC-17: the same 450 entities registered interpolated-only, as doors, props and NPCs that
/// nothing predicts are; reported apart so the line above stays comparable with NETC-05's.
#[test]
#[ignore = "a benchmark"]
fn bench_interp_only_450() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut f = interp_fixture::Fixture::registered(450, true);
    measure("euc_netcode::bench_interp_only_450", || f.frame());
}
