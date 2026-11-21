//! PHYS-25 PR B's cost (R84 and R76 of `reviews/phys25-prb-measurement-plan-review.md`):
//! `move_and_slide` with the mover against today's controller (`faults::set_mover_off`) on the
//! scenes of `support/phys25_scenes.rs`. `EUC_PHYS25_COST_RUNS` whole runs of each (default 5),
//! the two controllers interleaved; each figure is the median over the runs of the run's mean,
//! p99 or worst per pawn-tick. Per scene it prints the part-queries (the mover) or casts
//! (today) per pawn-tick, the worst 15-tick replay of pawn 0, and R84's bar with its verdict;
//! the test fails when a bar does. Every scene's replay is judged against 2× today's, with no
//! valve (R84(5), R164(1)). Run in release with `--ignored --nocapture --test-threads 1` on a
//! host at a load under 1 (R84(9)); `EUC_PHYS25_COST_ONLY` picks scenes by name, and
//! `EUC_PHYS25_COST_TRACE` prints the mover's part-queries, I1 measurements and I1 screens per
//! pawn-tick by part class (R164(2)).
//!
//! Without `test-faults` (the shipped build, R164(4)) today's controller cannot be switched in:
//! only the mover runs, and only the absolute bars are judged: the open field's mean ≤ 8 µs and
//! part-queries ≤ 4 (today's casts there, from the paired run), the wall's mean ≤ 15 µs.

#[path = "support/phys25_scenes.rs"]
mod phys25_scenes;

use phys25_scenes::{run, scenes, Bar, Tick};

/// Whether today's controller can run beside the mover in this binary.
const PAIRED: bool = cfg!(feature = "test-faults");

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
    let trace = std::env::var("EUC_PHYS25_COST_TRACE").is_ok();
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    println!("load average at the start: {}", load.trim());
    println!(
        "| scene | offset (m) | controller | mean µs | p99 µs | worst µs | part-queries or casts per pawn-tick | worst 15-tick replay, pawn 0 (ms) | replay against today's | bar | verdict |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    let mut failed = Vec::new();
    for sc in scenes() {
        if only.as_deref().is_some_and(|o| !sc.name.contains(o)) {
            continue;
        }
        let pawns = sc.feet.len();
        let mut per: [Vec<[f64; 5]>; 2] = Default::default();
        let mut by_class = [[0u64; 3]; 6];
        let mut by_step = [[0u64; 4]; 7];
        let mut pawn_ticks = 0u64;
        for _ in 0..runs {
            for (k, mover) in [false, true].into_iter().enumerate() {
                if !PAIRED && !mover {
                    continue;
                }
                #[cfg(feature = "test-faults")]
                let was = euc_physics::faults::set_mover_off(!mover);
                let ticks = run(&sc, 1, || 0);
                #[cfg(feature = "test-faults")]
                euc_physics::faults::set_mover_off(was);
                if mover {
                    pawn_ticks += ticks.len() as u64;
                    for t in &ticks {
                        for (a, b) in by_step.iter_mut().zip(t.c.by_step) {
                            for (x, y) in a.iter_mut().zip(b) {
                                *x += y;
                            }
                        }
                        for (a, b) in by_class.iter_mut().zip(t.c.by_class) {
                            for (x, y) in a.iter_mut().zip(b) {
                                *x += y;
                            }
                        }
                    }
                }
                per[k].push(summary(&ticks, pawns));
            }
        }
        if trace {
            let names = [
                "cuboid",
                "hull",
                "triangle",
                "field triangle",
                "capsule",
                "other",
            ];
            let per_pt = |v: u64| v as f64 / pawn_ticks as f64;
            let cells: Vec<String> = names
                .iter()
                .zip(by_class)
                .filter(|(_, c)| c.iter().any(|&v| v > 0))
                .map(|(n, c)| {
                    format!(
                        "{n}: queries {:.2}, measured {:.2}, screened {:.2}",
                        per_pt(c[0]),
                        per_pt(c[1]),
                        per_pt(c[2])
                    )
                })
                .collect();
            println!(
                "trace, {} at {} m, per pawn-tick: {}",
                sc.name,
                sc.off,
                cells.join("; ")
            );
            // Addendum 22 (b): the queries by the controller's step and by phase.
            let steps = [
                "move",
                "step-up raise",
                "step-up across",
                "step-up descent",
                "was_grounded probe",
                "snap",
                "ground probe",
            ];
            let cells: Vec<String> = steps
                .iter()
                .zip(by_step)
                .filter(|(_, c)| c.iter().any(|&v| v > 0))
                .map(|(n, c)| {
                    format!(
                        "{n}: t = 0 {:.2}, bounded {:.2}, placement {:.2}, final check {:.2}",
                        per_pt(c[0]),
                        per_pt(c[1]),
                        per_pt(c[2]),
                        per_pt(c[3])
                    )
                })
                .collect();
            println!(
                "trace by step, {} at {} m, queries per pawn-tick: {}",
                sc.name,
                sc.off,
                cells.join("; ")
            );
        }
        if !PAIRED {
            let mover = [0, 1, 2, 3, 4].map(|i| median(per[1].iter().map(|r| r[i]).collect()));
            let us = |s: f64| s * 1e6;
            let (bar, pass) = match sc.bar {
                Bar::OpenField => (
                    "mean ≤ 8 µs; part-queries ≤ 4".to_string(),
                    us(mover[0]) <= 8.0 && mover[3] <= 4.0,
                ),
                Bar::Wall => ("mean ≤ 15 µs".to_string(), us(mover[0]) <= 15.0),
                _ => ("reported".to_string(), true),
            };
            println!(
                "| {} | {} | mover (shipped) | {:.2} | {:.2} | {:.2} | {:.2} | {:.3} | | {bar} | {} |",
                sc.name,
                sc.off,
                us(mover[0]),
                us(mover[1]),
                us(mover[2]),
                mover[3],
                mover[4] * 1e3,
                if pass { "pass" } else { "FAIL" }
            );
            if !pass {
                failed.push(format!("{} at {} m", sc.name, sc.off));
            }
            continue;
        }
        let med = |k: usize, i: usize| median(per[k].iter().map(|r| r[i]).collect());
        let (today, mover) = (
            [0, 1, 2, 3, 4].map(|i| med(0, i)),
            [0, 1, 2, 3, 4].map(|i| med(1, i)),
        );
        let us = |s: f64| s * 1e6;
        let replay = mover[4] / today[4];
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
                    "mean {:.2}× and p99 {:.2}× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs {}",
                    mover[0] / today[0],
                    mover[1] / today[1],
                    if us(mover[0]) <= 15.0 { "met" } else { "not met" }
                ),
                mover[0] <= 2.0 * today[0]
                    && mover[1] <= 2.0 * today[1]
                    && mover[4] <= 2.0 * today[4],
            ),
            Bar::Reported => (
                "reported (R84(7)); replay ≤ 2× today's".to_string(),
                replay <= 2.0,
            ),
        };
        for (name, r) in [("today", &today), ("mover", &mover)] {
            println!(
                "| {} | {} | {name} | {:.2} | {:.2} | {:.2} | {:.2} | {:.3} | {} | {} | {} |",
                sc.name,
                sc.off,
                us(r[0]),
                us(r[1]),
                us(r[2]),
                r[3],
                r[4] * 1e3,
                if name == "mover" {
                    format!("{replay:.2}×")
                } else {
                    String::new()
                },
                if name == "mover" { bar.as_str() } else { "" },
                match (name, pass) {
                    ("today", _) => "",
                    (_, true) => "pass",
                    _ => "FAIL",
                }
            );
        }
        // R167: each run's own ratio beside the median of 5; a row is judged on its median.
        let range = |i: usize| {
            let r: Vec<f64> = per[1]
                .iter()
                .zip(&per[0])
                .map(|(m, t)| m[i] / t[i])
                .collect();
            let lo = r.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = r.iter().copied().fold(0.0, f64::max);
            format!("{lo:.2}–{hi:.2}×")
        };
        println!(
            "ratio per run, {} at {} m: mean {}, p99 {}, replay {}",
            sc.name,
            sc.off,
            range(0),
            range(1),
            range(4)
        );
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
