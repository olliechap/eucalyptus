//! NETC-25 PR 2, L7: a steady server tick allocates nothing in the late-claim book, and what
//! the book costs for 150 clients, in two phases.
//!
//! - **Matching.** Every client fires one shot a tick and runs synthesised in short runs; each
//!   synthesised frame's claim comes in late, 2 to 9 ticks after its tick, and is matched and
//!   judged. The only allocations are the verdicts' events, one box each in the ECS's event
//!   queue, as for an on-time verdict.
//! - **Full queues** (the review's Q3). Every client runs synthesised, fires 5 shots a tick (its
//!   records at their cap of `4·(h + 1)`, the oldest let go), and hands over two late frames each
//!   tick with 4 forged claims each that never match, so its queue sits at its cap of `4·h` and lets
//!   its oldest go, classified, every tick. Nothing is allocated at all.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts. The cost printed is of the build it runs in; the
//! figures the docs quote are from `--release`.

use euc_gameplay_net::LateClaimProbe;
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

const CLIENTS: usize = 150;
const H: u64 = 16;

/// Client `i` runs synthesised for 3 ticks in every 20, offset by `i`.
fn synth(i: usize, t: u64) -> bool {
    (t + i as u64) % 20 < 3
}

/// Its late frame this tick: the synthesised tick `2 + i % 8` ticks back.
fn late(i: usize, t: u64) -> Option<u64> {
    let d = 2 + (i as u64 % 8);
    let at = t.checked_sub(d)?;
    (at > 0 && synth(i, at)).then_some(at)
}

/// Runs `warm` ticks, then `ticks` measured ones: (allocations, verdicts, mean, worst).
#[allow(clippy::disallowed_methods)] // a wall clock for the cost, in a test only
fn measure(
    probe: &mut LateClaimProbe,
    synth: impl Fn(usize, u64) -> bool,
    late: impl Fn(usize, u64) -> Option<u64>,
    warm: u64,
    ticks: u64,
) -> (u64, u64, f64, f64) {
    let mut t = 1;
    let mut step = |probe: &mut LateClaimProbe| {
        probe.prepare(|i| synth(i, t), |i| late(i, t));
        let start = std::time::Instant::now();
        let before = allocations();
        probe.run();
        let used = allocations() - before;
        let took = start.elapsed();
        let sent = probe.finish();
        t += 1;
        (used, sent as u64, took)
    };
    // The first ticks make each client's book and size the event queues.
    for _ in 0..warm {
        step(probe);
    }
    let (mut used, mut sent) = (0, 0);
    let mut elapsed = std::time::Duration::ZERO;
    let mut worst = std::time::Duration::ZERO;
    for _ in 0..ticks {
        let (u, s, took) = step(probe);
        used += u;
        sent += s;
        elapsed += took;
        worst = worst.max(took);
    }
    (
        used,
        sent,
        elapsed.as_secs_f64() * 1e6 / ticks as f64,
        worst.as_secs_f64() * 1e6,
    )
}

fn main() {
    let build = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let ticks = 1200;
    let mut probe = LateClaimProbe::new(CLIENTS, H);
    let (used, sent, mean, worst) = measure(&mut probe, synth, late, 200, ticks);
    let counts = probe.counts();
    assert!(sent > 0, "no late verdict: {counts:?}");
    assert_eq!(
        used, sent,
        "a steady tick allocated {used} times for {sent} verdicts"
    );
    assert_eq!(
        counts.expired + counts.unmatched + counts.duplicate + counts.overflow,
        0,
        "{counts:?}"
    );
    println!(
        "late_alloc matching: {CLIENTS} clients, {ticks} ticks, {sent} late verdicts; the book allocated nothing beyond one event per verdict; book {mean:.1} µs a tick on average, {worst:.1} µs at worst ({build} build)"
    );

    // At the records' cap (5 shots a tick) and at one shot a tick, a fire rate a weapon can have.
    for shots in [5, 1] {
        let mut probe = LateClaimProbe::new(CLIENTS, H);
        probe.worst_case(shots, 4);
        let (used, sent, mean, worst) = measure(&mut probe, |_, _| true, |_, _| None, 200, ticks);
        let counts = probe.counts();
        assert_eq!(sent, 0, "a forged claim got a verdict: {counts:?}");
        assert!(counts.overflow > 0, "the queues never filled: {counts:?}");
        assert_eq!(used, 0, "a full-queue tick allocated {used} times");
        println!(
            "late_alloc full queues: {CLIENTS} clients, {ticks} ticks, {shots} shots and 8 forged late claims a client a tick; {} let go by full queues ({} unmatched); the book allocated nothing; book {mean:.1} µs a tick on average, {worst:.1} µs at worst ({build} build)",
            counts.overflow, counts.unmatched
        );
    }
}
