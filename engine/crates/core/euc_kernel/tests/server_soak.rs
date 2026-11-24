//! `server_tick_soak` (KERN-24): the server tick loop on real time at 128 Hz, measured against
//! the runtime-kernel spec's fixed-step jitter row (tick start spacing on a server, at most
//! 0.2 ms p99, hard limit 0.5 ms). An ignored release bench: its numbers mean something only on
//! the reference machine, which a person runs it on (VER-20):
//!
//! ```text
//! cargo test -p euc_kernel --release --test server_soak -- --ignored --nocapture
//! ```
//!
//! `EUC_SOAK_S` sets how long it runs, in seconds (default 60).

use std::sync::{Arc, Mutex};

use euc_kernel::{App, AppDesc, AppMode, FramePhase, SystemLoopClock, TickReport};

const HZ: u32 = 128;
/// The spec's jitter row: the target and the hard limit, in nanoseconds.
const JITTER_TARGET_NS: u64 = 200_000;
const JITTER_LIMIT_NS: u64 = 500_000;

/// The value at quantile `q` of `values`, sorted in place.
fn quantile(values: &mut [u64], q: f64) -> u64 {
    values.sort_unstable();
    let rank = ((q * values.len() as f64).ceil() as usize).clamp(1, values.len());
    values[rank - 1]
}

#[test]
#[ignore = "a release bench on real time: run it on the reference machine (VER-20)"]
fn server_tick_soak() {
    let seconds: u64 = std::env::var("EUC_SOAK_S")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let mut app = App::new(AppDesc {
        mode: AppMode::Server,
        tick_rate: HZ,
        ..AppDesc::default()
    })
    .unwrap();
    // A light tick: some arithmetic the optimiser keeps, about what an idle server does.
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "soak.work", |ctx| {
            let mut x = ctx.tick.0;
            for i in 0..2_000u64 {
                x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i));
            }
            std::hint::black_box(x);
        });
    let started = std::time::Instant::now();
    let mut clock = SystemLoopClock::new(move || {
        u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX)
    })
    .with_thread_clock(euc_platform::time::thread_cpu_ns);
    let ticks = seconds * u64::from(HZ);
    let reports: Arc<Mutex<Vec<TickReport>>> =
        Arc::new(Mutex::new(Vec::with_capacity(ticks as usize)));
    let (sink, seen) = (Arc::clone(&reports), Arc::clone(&reports));
    let summary = app
        .run_server(
            &mut clock,
            move || seen.lock().unwrap().len() as u64 >= ticks,
            move |r| sink.lock().unwrap().push(*r),
        )
        .unwrap();
    let reports = reports.lock().unwrap();
    let period = 1_000_000_000 / u64::from(HZ);
    let mut jitter: Vec<u64> = reports
        .windows(2)
        .map(|w| (w[1].start_ns - w[0].start_ns).abs_diff(period))
        .collect();
    let mut late: Vec<u64> = reports.iter().map(|r| r.late_ns).collect();
    let p99 = quantile(&mut jitter, 0.99);
    let max = *jitter.last().unwrap();
    let late_p99 = quantile(&mut late, 0.99);
    println!(
        "server_tick_soak: {} ticks at {HZ} Hz; start spacing jitter p99 {p99} ns, max {max} ns \
         (target {JITTER_TARGET_NS} ns, limit {JITTER_LIMIT_NS} ns); lateness p99 {late_p99} ns; \
         busy p99 {} ns ({}), dropped {}, overruns {}",
        summary.ticks,
        summary.p99_busy_ns,
        if reports.iter().all(|r| r.cpu_time) {
            "thread CPU time"
        } else {
            "wall time"
        },
        summary.dropped,
        summary.overruns,
    );
    assert!(
        p99 <= JITTER_LIMIT_NS,
        "tick start jitter p99 {p99} ns is past the spec's hard limit of {JITTER_LIMIT_NS} ns"
    );
}
