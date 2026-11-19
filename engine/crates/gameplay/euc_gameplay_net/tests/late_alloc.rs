//! NETC-25 PR 2, L7: a steady server tick allocates nothing in the late-claim book, and what
//! the book costs for 150 clients. Every client fires one shot a tick and runs synthesised in
//! short runs; each synthesised frame's claim comes in late, 2 to 9 ticks after its tick, and is
//! matched and judged. The only allocations are the verdicts' events, one box each in the ECS's
//! event queue, as for an on-time verdict. Its own test binary without libtest's harness, so
//! nothing else allocates on another thread while the counting allocator counts.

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

#[allow(clippy::disallowed_methods)] // a wall clock for the cost, in a test only
fn main() {
    let mut probe = LateClaimProbe::new(CLIENTS, H);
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
    for _ in 0..200 {
        step(&mut probe);
    }
    let (mut used, mut sent) = (0, 0);
    let mut elapsed = std::time::Duration::ZERO;
    let mut worst = std::time::Duration::ZERO;
    let ticks = 1200;
    for _ in 0..ticks {
        let (u, s, took) = step(&mut probe);
        used += u;
        sent += s;
        elapsed += took;
        worst = worst.max(took);
    }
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
        "late_alloc: {CLIENTS} clients, {ticks} ticks, {sent} late verdicts; the book allocated nothing beyond one event per verdict; book {:.1} µs a tick on average, {:.1} µs at worst (this build)",
        elapsed.as_secs_f64() * 1e6 / ticks as f64,
        worst.as_secs_f64() * 1e6
    );
}
