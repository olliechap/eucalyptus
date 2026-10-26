//! `bench_bot_act` (VER-11): one `PlaytestBot::act` for the scripted and the explorer bot, the
//! verification spec's budget row (50 µs target and hard limit, `verify.bot_act_budget_us`).
//! The perf gate (`gate.perf`) judges the samples this records under `euc_verify::bench_bot_act`;
//! run it optimised by hand with
//! `cargo test --release -p euc_verify_bots --test bench_bot_act -- --ignored --nocapture`.
//! A median over the project's budget is a hard-limit finding, and the bench fails with it.

use std::time::Instant;

use euc_verify_bots::fixture::FixtureMap;
use euc_verify_bots::{
    BotScript, BotSettings, BotWorld, ExplorerBot, FindingDraft, FindingKind, PlaytestBot,
    ScriptedBot, Waypoint,
};

/// Acts timed per sample, so one sample is long enough to time.
const ACTS: u32 = 2_000;

const ROOM: &str = "
    ############
    #S.........#
    #..........#
    #..........#
    ############
";

/// Microseconds per `act`, one sample per batch of [`ACTS`], with the world stepping between.
#[allow(clippy::disallowed_methods)]
fn per_act_us(bot: &mut dyn PlaytestBot) -> Vec<f64> {
    let mut world = FixtureMap::parse(ROOM);
    bot.reset(1, &world.setup());
    (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..ACTS {
                let obs = world.observe(0);
                let tick = world.tick();
                let started = Instant::now();
                let frame = std::hint::black_box(bot.act(&obs, tick));
                spent += started.elapsed().as_secs_f64();
                world.step(&[(0, frame)]).unwrap();
            }
            spent * 1e6 / f64::from(ACTS)
        })
        .collect()
}

fn median(samples: &[f64]) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_bot_act() {
    let budget_us = BotSettings::default().bot_act_budget_us as f64;
    let lap = BotScript {
        name: "lap".into(),
        waypoints: [[10.5, 1.5], [10.5, 3.5], [1.5, 3.5], [1.5, 1.5]]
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
        let samples = per_act_us(bot.as_mut());
        let m = median(&samples);
        println!("{kind}: median {m:.3} µs per act");
        if m > budget_us {
            findings.push(FindingDraft::new(
                FindingKind::PerfRegression,
                format!("{kind} bot's act takes {m:.1} µs, over the {budget_us} µs hard limit"),
                vec!["bench_bot_act".into(), kind.into()],
            ));
        }
        all.extend(samples);
    }
    euc_verify_harness::bench::record("euc_verify::bench_bot_act", "µs", &all);
    assert!(findings.is_empty(), "{findings:?}");
}
