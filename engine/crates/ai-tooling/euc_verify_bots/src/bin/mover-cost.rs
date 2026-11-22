//! PHYS-25 PR B (R164(4) of `reviews/phys25-prb-measurement-plan-review.md`): the character
//! mover's cost and warm allocations on the shipped build. `euc_physics`'s own tests build it
//! with `test-faults` (its dev-dependency on itself), so the shipped measurement lives in this
//! binary, built with `cargo build --release -p euc_verify_bots --bin mover-cost`.
//!
//! It runs the cost bench's scenes (`euc_physics/tests/support/phys25_scenes.rs`) with the mover
//! alone: per scene, the warm moves' allocations (a run in a fresh world, then the same run
//! counted), then `EUC_PHYS25_COST_RUNS` timed runs (default 5). It prints each scene's median
//! mean, p99 and worst per pawn-tick, part-queries per pawn-tick and pawn 0's worst 15-tick
//! replay, and judges R84's absolute bars: no warm allocation anywhere, the open field's mean
//! ≤ 8 µs with at most 4 part-queries a pawn-tick (today's casts there), and the wall's mean
//! ≤ 15 µs. The ratio bars need today's controller beside the mover, which only the
//! `test-faults` build has: `euc_physics`'s `phys25_cost` test. Run it on a host at a load
//! under 1; the exit status is 1 when a bar fails, or when `euc_physics::TEST_FAULTS` says the
//! build has `test-faults` (R172(1)).

#[path = "../../../../simulation/euc_physics/tests/support/phys25_scenes.rs"]
mod phys25_scenes;

use euc_memory::CountingAllocator;
use phys25_scenes::{run, scenes, Bar, Tick};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// A run's mean, p99 and worst per pawn-tick (s), part-queries per pawn-tick, and pawn 0's
/// worst 15 consecutive ticks (s).
fn summary(ticks: &[Tick], pawns: usize) -> [f64; 5] {
    let mut t: Vec<f64> = ticks.iter().map(|k| k.secs).collect();
    let own: Vec<f64> = t.iter().step_by(pawns).copied().collect();
    let replay = own
        .windows(15.min(own.len()))
        .map(|w| w.iter().sum::<f64>())
        .fold(0.0, f64::max);
    t.sort_by(f64::total_cmp);
    let n = t.len();
    let mean = t.iter().sum::<f64>() / n as f64;
    let p99 = t[((n as f64 * 0.99).ceil() as usize).clamp(1, n) - 1];
    let q = ticks.iter().map(|k| k.queries).sum::<u64>() as f64 / n as f64;
    [mean, p99, t[n - 1], q, replay]
}

fn main() {
    let runs: usize = std::env::var("EUC_PHYS25_COST_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    // R172(1): a dependency that turns `test-faults` on must fail loudly, not measure the
    // wrong build.
    println!("euc_physics::TEST_FAULTS = {}", euc_physics::TEST_FAULTS);
    if euc_physics::TEST_FAULTS {
        eprintln!("euc_physics was built with test-faults: this is not the shipped build");
        std::process::exit(1);
    }
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    println!("load average at the start: {}", load.trim());
    println!("| scene | offset (m) | warm allocations | mean µs | p99 µs | worst µs | part-queries per pawn-tick | worst 15-tick replay, pawn 0 (ms) | bar | verdict |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let mut failed = Vec::new();
    for sc in scenes() {
        let pawns = sc.feet.len();
        let _ = run(&sc, 1, || 0);
        let allocations: u64 = run(&sc, 1, || GLOBAL.report().allocations)
            .iter()
            .map(|t| t.probed)
            .sum();
        let per: Vec<[f64; 5]> = (0..runs)
            .map(|_| summary(&run(&sc, 1, || 0), pawns))
            .collect();
        let m = [0, 1, 2, 3, 4].map(|i| median(per.iter().map(|r| r[i]).collect()));
        let us = |s: f64| s * 1e6;
        let (bar, pass) = match sc.bar {
            Bar::OpenField => (
                "0 allocations; mean ≤ 8 µs; part-queries ≤ 4",
                us(m[0]) <= 8.0 && m[3] <= 4.0,
            ),
            Bar::Wall => ("0 allocations; mean ≤ 15 µs", us(m[0]) <= 15.0),
            _ => ("0 allocations", true),
        };
        let pass = pass && allocations == 0;
        println!(
            "| {} | {} | {allocations} | {:.2} | {:.2} | {:.2} | {:.2} | {:.3} | {bar} | {} |",
            sc.name,
            sc.off,
            us(m[0]),
            us(m[1]),
            us(m[2]),
            m[3],
            m[4] * 1e3,
            if pass { "pass" } else { "FAIL" }
        );
        if !pass {
            failed.push(format!("{} at {} m", sc.name, sc.off));
        }
    }
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    println!("load average at the end: {}", load.trim());
    println!("\nbars failed: {}", failed.len());
    for f in &failed {
        println!("  FAIL {f}");
    }
    if !failed.is_empty() {
        std::process::exit(1);
    }
}
