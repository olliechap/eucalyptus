//! PHYS-25 PR B's cost (R84 and R76 of `reviews/phys25-prb-measurement-plan-review.md`):
//! `move_and_slide` with the mover against today's controller (`faults::set_mover_off`) on the
//! scenes of `support/phys25_scenes.rs`. `EUC_PHYS25_COST_RUNS` whole runs of each (default 5),
//! the two controllers interleaved; each figure is the median over the runs of the run's mean,
//! p99 or worst per pawn-tick. Per scene it prints the part-queries (the mover) or casts
//! (today) per pawn-tick, the worst 15-tick replay of pawn 0, and R84's bar with its verdict;
//! the test fails when a bar does. Run in release with `--ignored --nocapture --test-threads 1`
//! on a host at a load under 1 (R84(9)); `EUC_PHYS25_COST_ONLY` picks scenes by name.

#[path = "support/phys25_scenes.rs"]
mod phys25_scenes;

use phys25_scenes::{run, scenes, Bar, Tick};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// A run's mean, p99 and worst per pawn-tick (s), its part-queries per pawn-tick, and pawn 0's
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

#[test]
#[ignore = "a measurement"]
fn phys25_cost() {
    let runs: usize = std::env::var("EUC_PHYS25_COST_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let only = std::env::var("EUC_PHYS25_COST_ONLY").ok();
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    println!("load average at the start: {}", load.trim());
    println!(
        "| scene | offset (m) | controller | mean µs | p99 µs | worst µs | part-queries or casts per pawn-tick | worst 15-tick replay, pawn 0 (ms) | bar | verdict |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let mut failed = Vec::new();
    for sc in scenes() {
        if only.as_deref().is_some_and(|o| !sc.name.contains(o)) {
            continue;
        }
        let pawns = sc.feet.len();
        let mut per: [Vec<[f64; 5]>; 2] = Default::default();
        for _ in 0..runs {
            for (k, mover) in [false, true].into_iter().enumerate() {
                let was = euc_physics::faults::set_mover_off(!mover);
                let ticks = run(&sc, 1, || 0);
                euc_physics::faults::set_mover_off(was);
                per[k].push(summary(&ticks, pawns));
            }
        }
        let med = |k: usize, i: usize| median(per[k].iter().map(|r| r[i]).collect());
        let (today, mover) = (
            [0, 1, 2, 3, 4].map(|i| med(0, i)),
            [0, 1, 2, 3, 4].map(|i| med(1, i)),
        );
        let us = |s: f64| s * 1e6;
        let (bar, pass) = match sc.bar {
            Bar::OpenField => (
                format!(
                    "mean ≤ 8 µs; queries ≤ today's {:.2}; replay ≤ 1 ms and ≤ 2× today's",
                    today[3]
                ),
                us(mover[0]) <= 8.0
                    && mover[3] <= today[3]
                    && mover[4] <= 1e-3
                    && mover[4] <= 2.0 * today[4],
            ),
            Bar::Wall => (
                format!(
                    "mean ≤ 15 µs (8 µs target: {}); replay ≤ 1 ms and ≤ 2× today's",
                    if us(mover[0]) <= 8.0 { "met" } else { "not met" }
                ),
                us(mover[0]) <= 15.0 && mover[4] <= 1e-3 && mover[4] <= 2.0 * today[4],
            ),
            Bar::Stress => (
                format!(
                    "mean {:.2}× and p99 {:.2}× today's, each ≤ 2× (valve 3×); replay ≤ 2×; 15 µs {}",
                    mover[0] / today[0],
                    mover[1] / today[1],
                    if us(mover[0]) <= 15.0 { "met" } else { "not met" }
                ),
                mover[0] <= 2.0 * today[0]
                    && mover[1] <= 2.0 * today[1]
                    && mover[4] <= 2.0 * today[4],
            ),
            Bar::Reported => ("reported (R84(7))".to_string(), true),
        };
        for (name, r) in [("today", &today), ("mover", &mover)] {
            println!(
                "| {} | {} | {name} | {:.2} | {:.2} | {:.2} | {:.2} | {:.3} | {} | {} |",
                sc.name,
                sc.off,
                us(r[0]),
                us(r[1]),
                us(r[2]),
                r[3],
                r[4] * 1e3,
                if name == "mover" { bar.as_str() } else { "" },
                match (name, pass) {
                    ("today", _) => "",
                    (_, true) => "pass",
                    _ => "FAIL",
                }
            );
        }
        if !pass {
            failed.push(format!("{} at {} m", sc.name, sc.off));
        }
    }
    println!("\nR84 bars failed: {}", failed.len());
    for f in &failed {
        println!("  FAIL {f}");
    }
    assert!(failed.is_empty(), "{failed:?}");
}
