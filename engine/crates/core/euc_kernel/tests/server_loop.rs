//! The server tick loop (KERN-10) on injected clocks: nothing here sleeps.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_kernel::{
    App, AppDesc, AppMode, FramePhase, KernelError, LoopClock, ManualLoopClock, SystemLoopClock,
    Tick, TickReport,
};
use euc_math::{Rng, StreamId};

const NS: u64 = 1_000_000_000;

fn app(hz: u32) -> App {
    App::new(AppDesc {
        mode: AppMode::Server,
        tick_rate: hz,
        ..AppDesc::default()
    })
    .unwrap()
}

fn deadline(origin: u64, hz: u32, slot: u64) -> u64 {
    origin + (u128::from(slot) * u128::from(NS) / u128::from(hz)) as u64
}

/// A clock that records every deadline it is asked to sleep to, over a [`ManualLoopClock`].
struct Recording {
    inner: ManualLoopClock,
    sleeps: Vec<u64>,
}

impl Recording {
    fn new(start: u64) -> Self {
        Self {
            inner: ManualLoopClock::new(start),
            sleeps: Vec::new(),
        }
    }
}

impl LoopClock for Recording {
    fn now_ns(&self) -> u64 {
        self.inner.now_ns()
    }
    fn sleep_until(&mut self, deadline_ns: u64) {
        self.sleeps.push(deadline_ns);
        self.inner.sleep_until(deadline_ns);
    }
}

/// Stops after `n` ticks have run.
fn after(n: u64) -> impl FnMut() -> bool {
    let ran = Arc::new(AtomicU64::new(0));
    move || ran.fetch_add(1, Ordering::Relaxed) >= n
}

/// Collects each tick's report.
fn reports() -> (Arc<Mutex<Vec<TickReport>>>, impl FnMut(&TickReport)) {
    let all = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&all);
    (all, move |r: &TickReport| sink.lock().unwrap().push(*r))
}

/// `stop` that is true once `n` reports came in.
fn after_reports(all: &Arc<Mutex<Vec<TickReport>>>, n: usize) -> impl FnMut() -> bool + use<> {
    let all = Arc::clone(all);
    move || all.lock().unwrap().len() >= n
}

#[test]
fn server_loop_runs_phases_in_order() {
    let mut app = app(60);
    let log = Arc::new(Mutex::new(Vec::new()));
    let phases = [
        (FramePhase::NetReceive, "receive"),
        (FramePhase::Tick, "tick"),
        (FramePhase::PostTick, "post"),
        (FramePhase::NetSend, "send"),
        (FramePhase::AgentSync, "agent"),
    ];
    // Registered backwards: the loop orders by phase, not by registration.
    for (phase, name) in phases.iter().rev() {
        let log = Arc::clone(&log);
        let name = *name;
        app.frame_loop_mut()
            .add_phase_callback(*phase, 0, name, move |ctx| {
                log.lock().unwrap().push((ctx.tick, name));
            });
    }
    let (all, on_tick) = reports();
    let mut clock = ManualLoopClock::new(0);
    let summary = app
        .run_server(&mut clock, after_reports(&all, 3), on_tick)
        .unwrap();
    assert_eq!(summary.ticks, 3);
    let log = log.lock().unwrap();
    let want: Vec<(Tick, &str)> = (1..=3)
        .flat_map(|t| phases.iter().map(move |(_, name)| (Tick(t), *name)))
        .collect();
    assert_eq!(*log, want);
    let ticks: Vec<Tick> = all.lock().unwrap().iter().map(|r| r.tick).collect();
    assert_eq!(ticks, [Tick(1), Tick(2), Tick(3)]);
    assert_eq!(
        app.last_step_log(),
        ["receive", "tick", "post", "send", "agent"],
        "the log holds only the last tick"
    );
}

#[test]
fn server_loop_sleeps_to_each_deadline() {
    for hz in [60, 120, 128] {
        let mut app = app(hz);
        let origin = 5 * NS;
        let mut clock = Recording::new(origin);
        let (all, on_tick) = reports();
        app.run_server(&mut clock, after_reports(&all, 1_000), on_tick)
            .unwrap();
        // Slot 0 is due at once; every later slot is slept to.
        assert_eq!(clock.sleeps.len(), 999, "{hz} Hz");
        for (k, at) in clock.sleeps.iter().enumerate() {
            assert_eq!(
                *at,
                deadline(origin, hz, k as u64 + 1),
                "{hz} Hz slot {}",
                k + 1
            );
        }
        assert!(clock.sleeps.windows(2).all(|w| w[0] < w[1]));
        if hz == 60 {
            assert_eq!(
                clock.sleeps[59],
                origin + NS,
                "tick 60 at 60 Hz is due at 1 s"
            );
        }
        let all = all.lock().unwrap();
        assert!(all.iter().all(|r| r.late_ns == 0 && r.dropped == 0));
    }
}

#[test]
fn overrun_reported() {
    let hz = 60;
    let mut app = app(hz);
    let mut clock = Recording::new(0);
    let time = clock.inner.handle();
    let period = NS / u64::from(hz);
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "slow", move |ctx| {
            if ctx.tick == Tick(2) {
                time.advance(period + period / 2);
            }
        });
    let (all, on_tick) = reports();
    app.run_server(&mut clock, after_reports(&all, 4), on_tick)
        .unwrap();
    let all = all.lock().unwrap();
    assert!(!all[0].overran);
    assert!(all[1].overran, "{:?}", all[1]);
    assert_eq!(all[1].busy_ns, period + period / 2);
    assert!(all[2].late_ns > 0, "the next tick starts at once, late");
    assert_eq!(all[2].start_ns, all[1].start_ns + all[1].busy_ns);
    assert!(
        clock.sleeps.windows(2).all(|w| w[0] < w[1]),
        "no sleep goes back"
    );
}

#[test]
fn a_long_stall_drops_ticks_instead_of_spiralling() {
    let hz = 128;
    let period = 7_812_500;
    assert_eq!(u64::from(hz) * period, NS, "a whole period at 128 Hz");
    let mut app = App::new(AppDesc {
        mode: AppMode::Server,
        tick_rate: hz,
        max_catchup_ticks: 8,
        ..AppDesc::default()
    })
    .unwrap();
    let mut clock = Recording::new(0);
    let time = clock.inner.handle();
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "stall", move |ctx| {
            if ctx.tick == Tick(3) {
                time.advance(20 * period);
            }
        });
    let (all, on_tick) = reports();
    let summary = app
        .run_server(&mut clock, after_reports(&all, 12), on_tick)
        .unwrap();
    let all = all.lock().unwrap();
    // Tick 3 ran in slot 2 and ended at slot 22's deadline: slots 3 to 22 are due, 20 of them.
    assert_eq!(all[3].dropped, 12, "{:?}", all[3]);
    let back_to_back: Vec<u64> = all[3..11].iter().map(|r| r.start_ns).collect();
    assert!(
        back_to_back.iter().all(|at| *at == 22 * period),
        "{back_to_back:?}"
    );
    assert!(all[3..11].iter().skip(1).all(|r| r.dropped == 0));
    assert_eq!(summary.dropped, 12);
    assert_eq!(app.clock().dropped_ticks(), 12);
    // Slots 15 to 22 ran; slot 23 is the next, on the original grid.
    assert_eq!(all[11].start_ns, 23 * period);
    assert_eq!(all[11].late_ns, 0);
    assert!(clock.sleeps.contains(&(23 * period)));
}

#[test]
fn every_slot_is_run_or_dropped_once() {
    let hz = 60;
    let max_catchup = 8u64;
    let mut app = App::new(AppDesc {
        mode: AppMode::Server,
        tick_rate: hz,
        max_catchup_ticks: max_catchup as u32,
        ..AppDesc::default()
    })
    .unwrap();
    let origin = 1_000;
    let mut clock = Recording::new(origin);
    let time = clock.inner.handle();
    let period = NS / u64::from(hz);
    let mut rng = Rng::stream(0x005e_7e10, StreamId(10));
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "busy", move |_| {
            let roll = rng.next_u32() % 100;
            let busy = if roll < 3 {
                // A stall of up to 30 periods.
                period * u64::from(1 + rng.next_u32() % 30)
            } else if roll < 15 {
                period + u64::from(rng.next_u32()) % period
            } else {
                u64::from(rng.next_u32()) % (period / 2)
            };
            time.advance(busy);
        });
    let (all, on_tick) = reports();
    let summary = app
        .run_server(&mut clock, after_reports(&all, 5_000), on_tick)
        .unwrap();
    let all = all.lock().unwrap();
    let grid = |at: u64| {
        let slot = ((u128::from(at - origin) * u128::from(hz)).div_ceil(u128::from(NS))) as u64;
        deadline(origin, hz, slot) == at
    };
    assert!(
        clock.sleeps.iter().all(|at| grid(*at)),
        "sleeps stay on the grid"
    );
    for r in all.iter() {
        assert!(r.late_ns < max_catchup * period + period, "{r:?}");
        assert!(
            grid(r.start_ns - r.late_ns),
            "{r:?}: its deadline is on the grid"
        );
    }
    // The slot after the last one run is the next deadline past the end.
    let last = all.last().unwrap();
    let end = last.start_ns + last.busy_ns;
    let slots_run_or_dropped = summary.ticks + summary.dropped;
    let next = deadline(origin, hz, slots_run_or_dropped);
    assert!(
        deadline(origin, hz, slots_run_or_dropped - 1) <= last.start_ns,
        "the last slot run was due"
    );
    assert!(
        next > last.start_ns,
        "no slot after the last one run was due when it started ({next} vs {end})"
    );
    assert_eq!(summary.ticks, 5_000);
    assert_eq!(app.clock().dropped_ticks(), summary.dropped);
    assert!(summary.dropped > 0 && summary.overruns > 0);
}

/// A clock whose readings come from a list, stepping back where the list does.
struct Scripted {
    readings: Vec<u64>,
    at: std::cell::Cell<usize>,
    sleeps: Vec<u64>,
}

impl LoopClock for Scripted {
    fn now_ns(&self) -> u64 {
        let i = self.at.get();
        self.at.set(i + 1);
        self.readings[i.min(self.readings.len() - 1)]
    }
    fn sleep_until(&mut self, deadline_ns: u64) {
        self.sleeps.push(deadline_ns);
    }
}

#[test]
fn a_clock_that_goes_backwards_is_latched() {
    let p = NS / 100;
    let mut clock = Scripted {
        // Origin, then each tick's start and end; some readings step back.
        readings: vec![
            10 * p,
            10 * p,
            9 * p,
            11 * p,
            3 * p,
            12 * p,
            12 * p + 5,
            0,
            0,
            14 * p,
            14 * p + 7,
        ],
        at: std::cell::Cell::new(0),
        sleeps: Vec::new(),
    };
    let mut app = app(100);
    let (all, on_tick) = reports();
    app.run_server(&mut clock, after_reports(&all, 4), on_tick)
        .unwrap();
    let all = all.lock().unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.windows(2).all(|w| w[0].start_ns <= w[1].start_ns));
    assert!(
        clock.sleeps.windows(2).all(|w| w[0] <= w[1]),
        "{:?}",
        clock.sleeps
    );
    for r in all.iter() {
        assert!(r.late_ns < NS && r.busy_ns < NS, "{r:?}");
    }
}

#[test]
fn a_clock_near_u64_max_does_not_panic() {
    let hz = 120;
    let mut clock = ManualLoopClock::new(u64::MAX - 3 * (NS / u64::from(hz)));
    let mut app = app(hz);
    let (all, on_tick) = reports();
    let summary = app
        .run_server(&mut clock, after_reports(&all, 10), on_tick)
        .unwrap();
    assert_eq!(summary.ticks, 10);
    assert_eq!(clock.now_ns(), u64::MAX);
}

#[test]
fn stop_is_checked_every_tick() {
    let mut app = app(60);
    let mut clock = Recording::new(0);
    let summary = app.run_server(&mut clock, || true, |_| {}).unwrap();
    assert_eq!(summary.ticks, 0);
    assert!(clock.sleeps.is_empty(), "no tick and no sleep");
    assert_eq!(app.clock().tick(), Tick(0));

    let summary = app.run_server(&mut clock, after(5), |_| {}).unwrap();
    assert_eq!(summary.ticks, 5);
}

#[test]
fn run_server_twice_continues_ticks() {
    let mut app = app(60);
    let mut clock = ManualLoopClock::new(0);
    let (first, on_tick) = reports();
    app.run_server(&mut clock, after_reports(&first, 3), on_tick)
        .unwrap();
    let (second, on_tick) = reports();
    app.run_server(&mut clock, after_reports(&second, 3), on_tick)
        .unwrap();
    let ticks: Vec<Tick> = second.lock().unwrap().iter().map(|r| r.tick).collect();
    assert_eq!(ticks, [Tick(4), Tick(5), Tick(6)]);
    assert_eq!(app.frame_loop().frame(), 6);
}

#[test]
fn run_server_refuses_a_presenting_app() {
    for mode in [AppMode::Windowed, AppMode::Editor] {
        let mut app = App::new(AppDesc {
            mode,
            ..AppDesc::default()
        })
        .unwrap();
        let result = app.run_server(&mut ManualLoopClock::new(0), after(1), |_| {});
        assert!(
            matches!(result, Err(KernelError::ServerLoopInPresentingApp { mode: m }) if m == mode),
            "{mode:?}"
        );
    }
    for mode in [AppMode::Server, AppMode::Headless, AppMode::Test] {
        let mut app = App::new(AppDesc {
            mode,
            ..AppDesc::default()
        })
        .unwrap();
        let summary = app
            .run_server(&mut ManualLoopClock::new(0), after(2), |_| {})
            .unwrap();
        assert_eq!(summary.ticks, 2, "{mode:?}");
    }
}

/// The `(tick, frame, dt)` each phase saw over `n` ticks, with `busy` driving wall time.
fn sim_log(seed: u64, stalls: bool) -> Vec<(Tick, u64, u64)> {
    let hz = 60;
    let mut app = app(hz);
    app.clock_mut().nudge_time_scale(1.02);
    let mut clock = ManualLoopClock::new(seed * 1_000);
    let time = clock.handle();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut rng = Rng::stream(seed, StreamId(11));
    let period = NS / u64::from(hz);
    for phase in [
        FramePhase::NetReceive,
        FramePhase::Tick,
        FramePhase::AgentSync,
    ] {
        let log = Arc::clone(&log);
        app.frame_loop_mut()
            .add_phase_callback(phase, 0, "probe", move |ctx| {
                log.lock()
                    .unwrap()
                    .push((ctx.tick, ctx.frame.frame, ctx.frame.dt.to_bits()));
            });
    }
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 1, "busy", move |_| {
            let stall = stalls && rng.next_u32().is_multiple_of(20);
            time.advance(if stall {
                period * 25
            } else {
                u64::from(rng.next_u32()) % period
            });
        });
    app.run_server(&mut clock, after(300), |_| {}).unwrap();
    log.lock().unwrap().clone()
}

#[test]
fn server_sim_does_not_see_wall_time() {
    let a = sim_log(1, false);
    let b = sim_log(2, true);
    assert_eq!(a.len(), 900);
    assert_eq!(a, b, "timing never reaches the phases");
    assert!(
        a.iter().all(|(_, _, dt)| f64::from_bits(*dt) == 1.0 / 60.0),
        "servers tick at scale 1"
    );
}

#[test]
fn p99_covers_the_whole_run() {
    for (slow, near) in [(200u64, 10_000_000u64), (50, 1_000_000)] {
        let hz = 60;
        let mut app = app(hz);
        let mut clock = ManualLoopClock::new(0);
        let time = clock.handle();
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, "busy", move |ctx| {
                // The slow ticks come first, in the first seconds of the run.
                time.advance(if ctx.tick.0 <= slow {
                    10_000_000
                } else {
                    1_000_000
                });
            });
        let summary = app.run_server(&mut clock, after(10_000), |_| {}).unwrap();
        assert_eq!(summary.ticks, 10_000);
        assert_eq!(summary.max_busy_ns, 10_000_000);
        assert!(summary.p99_busy_ns <= summary.max_busy_ns);
        assert!(
            summary.p99_busy_ns >= near && summary.p99_busy_ns <= near + near / 16,
            "{slow} slow ticks: p99 {} not within 6.25% over {near}",
            summary.p99_busy_ns
        );
        assert_eq!(summary.p99_busy_ns, summary.busy_percentile(0.99));
    }
}

#[test]
fn over_budget_follows_the_setting() {
    for (budget_ms, want) in [(3.0, 1), (0.5, 3)] {
        let mut app = App::new(AppDesc {
            mode: AppMode::Server,
            tick_rate: 60,
            server_tick_budget_ms: budget_ms,
            ..AppDesc::default()
        })
        .unwrap();
        let mut clock = ManualLoopClock::new(0);
        let time = clock.handle();
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, "busy", move |ctx| {
                // 1 ms, 2 ms and 4 ms.
                time.advance(1_000_000 << (ctx.tick.0 - 1));
            });
        let (all, on_tick) = reports();
        let summary = app
            .run_server(&mut clock, after_reports(&all, 3), on_tick)
            .unwrap();
        assert_eq!(summary.over_budget, want, "{budget_ms} ms");
        let flags: Vec<bool> = all.lock().unwrap().iter().map(|r| r.over_budget).collect();
        assert_eq!(flags.iter().filter(|f| **f).count() as u64, want);
        assert!(flags[2], "4 ms is over either budget");
    }
}

#[test]
fn system_clock_returns_at_once_past_the_deadline() {
    let now = Arc::new(AtomicU64::new(10 * NS));
    let reads = Arc::clone(&now);
    let mut clock = SystemLoopClock::new(move || reads.load(Ordering::Relaxed));
    // `now` is at or past each deadline, so `sleep_until` returns on its first reading. No
    // wall-clock threshold here (rule 11).
    clock.sleep_until(5 * NS);
    clock.sleep_until(10 * NS);
    assert_eq!(clock.now_ns(), 10 * NS);
    now.store(20 * NS, Ordering::Relaxed);
    assert_eq!(clock.now_ns(), 20 * NS);
}

/// KERN-24: with a thread clock, a tick's busy time is the thread CPU time it used, and its
/// wall time is still on the loop's clock: a tick preempted for half a period is not busy for
/// it, and overrunning the period is judged on wall time.
#[test]
fn busy_time_is_thread_cpu_time_when_the_clock_has_one() {
    let hz = 60;
    let period = NS / u64::from(hz);
    let mut clock = ManualLoopClock::new(0).with_thread_clock();
    let (wall, cpu) = (clock.handle(), clock.thread_handle().unwrap());
    let mut server = app(hz);
    server
        .frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "work", move |ctx| {
            // Every tick uses 1 ms of CPU; tick 2 is also preempted for most of a period.
            cpu.advance(1_000_000);
            wall.advance(1_000_000);
            if ctx.tick == Tick(2) {
                wall.advance(period);
            }
        });
    let (all, on_tick) = reports();
    server
        .run_server(&mut clock, after_reports(&all, 3), on_tick)
        .unwrap();
    let all = all.lock().unwrap();
    for r in all.iter() {
        assert!(r.cpu_time, "{r:?}");
        assert_eq!(r.busy_ns, 1_000_000, "{r:?}");
    }
    assert_eq!(all[0].wall_ns, 1_000_000);
    assert_eq!(all[1].wall_ns, 1_000_000 + period);
    assert!(all[1].overran, "wall time past the period: {:?}", all[1]);
    assert!(!all[1].over_budget, "1 ms of CPU is inside the 3 ms budget");

    // Without a thread clock, busy time is the wall time.
    let mut clock = ManualLoopClock::new(0);
    let wall = clock.handle();
    let mut server = app(hz);
    server
        .frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "work", move |_| wall.advance(2_000));
    let (all, on_tick) = reports();
    server
        .run_server(&mut clock, after_reports(&all, 2), on_tick)
        .unwrap();
    for r in all.lock().unwrap().iter() {
        assert!(!r.cpu_time);
        assert_eq!((r.busy_ns, r.wall_ns), (2_000, 2_000));
    }
}

#[test]
fn system_clock_reads_the_thread_clock_it_is_given() {
    let cpu = Arc::new(AtomicU64::new(7));
    let reads = Arc::clone(&cpu);
    let clock = SystemLoopClock::new(|| 0);
    assert_eq!(clock.thread_cpu_ns(), None);
    let clock = clock.with_thread_clock(move || Some(reads.load(Ordering::Relaxed)));
    assert_eq!(clock.thread_cpu_ns(), Some(7));
    cpu.store(9, Ordering::Relaxed);
    assert_eq!(clock.thread_cpu_ns(), Some(9));
}
