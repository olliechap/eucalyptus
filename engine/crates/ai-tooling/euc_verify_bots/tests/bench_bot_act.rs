//! `bench_bot_act` (VER-11): `PlaytestBot::act` for the scripted and the explorer bot, the
//! verification spec's budget row (50 µs target and hard limit, `verify.bot_act_budget_us`).
//! The limit is per call, so the bench times every `act` on a map of over 2,000 cells, after the
//! explorer has archived most of it, and records each batch's 99.9th percentile; the perf gate
//! (`gate.perf`) judges those samples under `euc_verify::bench_bot_act`. Run it optimised by hand
//! with `cargo test --release -p euc_verify_bots --test bench_bot_act -- --ignored --nocapture`.
//! When the median of a bot's batch percentiles is over the project's budget, as the gate judges
//! a hard limit, that is a hard-limit finding and the bench fails with it; one noisy batch is not.

use std::time::Instant;

use euc_verify_bots::fixture::FixtureMap;
use euc_verify_bots::{
    BotScript, BotSettings, BotWorld, ExplorerBot, FindingDraft, FindingKind, PlaytestBot,
    ScriptedBot, Waypoint,
};

/// Acts per sample; each sample is the batch's 99.9th percentile.
const ACTS: usize = 2_000;
/// Ticks played before timing, so the explorer's archive is full.
const WARM_TICKS: u64 = 60_000;
/// The open room's inside, in cells.
const WIDTH: usize = 60;
const DEPTH: usize = 40;

fn open_room() -> String {
    let wall = "#".repeat(WIDTH + 2);
    let mut rows = vec![wall.clone()];
    for z in 0..DEPTH {
        let start = if z == 0 { "S" } else { "." };
        rows.push(format!("#{start}{}#", ".".repeat(WIDTH - 1)));
    }
    rows.push(wall);
    rows.join("\n")
}

fn tick(world: &mut FixtureMap, bot: &mut dyn PlaytestBot) -> f64 {
    let obs = world.observe(0);
    let tick = world.tick();
    // Wall time measures act; it never steers play.
    #[allow(clippy::disallowed_methods)]
    let started = Instant::now();
    let frame = std::hint::black_box(bot.act(&obs, tick));
    // The same wall-time measurement.
    #[allow(clippy::disallowed_methods)]
    let us = started.elapsed().as_secs_f64() * 1e6;
    if bot.wants_snapshot()
        && let Some(id) = world.snapshot()
    {
        bot.snapshot_taken(id);
    }
    world.step(&[(0, frame)]).unwrap();
    if let Some(id) = bot.wants_restore()
        && !world.restore(id)
    {
        bot.restore_failed(id);
    }
    us
}

/// The 99.9th percentile of each batch of [`ACTS`] acts, in microseconds.
fn tail_us(bot: &mut dyn PlaytestBot) -> Vec<f64> {
    let mut world = FixtureMap::parse(&open_room());
    bot.reset(1, &world.setup());
    for _ in 0..WARM_TICKS {
        tick(&mut world, bot);
    }
    (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let mut batch: Vec<f64> = (0..ACTS).map(|_| tick(&mut world, bot)).collect();
            batch.sort_by(f64::total_cmp);
            batch[(ACTS * 999 / 1000).min(ACTS - 1)]
        })
        .collect()
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_bot_act() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let budget_us = BotSettings::default().bot_act_budget_us as f64;
    let lap = BotScript {
        name: "lap".into(),
        waypoints: [[58.5, 1.5], [58.5, 38.5], [1.5, 38.5], [1.5, 1.5]]
            .into_iter()
            .map(|[x, z]| Waypoint {
                at: [x, 0.0, z],
                radius: 0.3,
                wait_ticks: 0,
            })
            .collect(),
        looped: true,
    };
    let mut findings: Vec<FindingDraft> = Vec::new();
    let mut all = Vec::new();
    for (kind, mut bot) in [
        (
            "scripted",
            Box::new(ScriptedBot::new(lap)) as Box<dyn PlaytestBot>,
        ),
        ("explorer", Box::new(ExplorerBot::new())),
    ] {
        let samples = tail_us(bot.as_mut());
        let mut sorted = samples.clone();
        sorted.sort_by(f64::total_cmp);
        let median = sorted[sorted.len() / 2];
        let worst = sorted[sorted.len() - 1];
        println!(
            "{kind}: 99.9th percentile per act, median {median:.3} µs over batches, worst {worst:.3} µs"
        );
        if median > budget_us {
            findings.push(FindingDraft::new(
                FindingKind::PerfRegression,
                format!("{kind} bot's act takes {median:.1} µs at the 99.9th percentile (median of batches), over the {budget_us} µs hard limit"),
                vec!["bench_bot_act".into(), kind.into()],
            ));
        }
        all.extend(samples);
    }
    euc_verify_harness::bench::record("euc_verify::bench_bot_act", "µs", &all);
    assert!(findings.is_empty(), "{findings:?}");
}
