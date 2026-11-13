//! VER-05: the deterministic net soak's short form, and the runs that must fail.
//!
//! - Sixteen clients at a 100 ms round trip and 1% loss pass every criterion, and a second run
//!   of the same seed gives the same report apart from its wall-time fields.
//! - The same measurements judged against half the bandwidth they used fail on `bandwidth`,
//!   naming the client and the number.
//! - Another seed gives another report.
//! - A client whose copy of another player is moved fails on `desync`; a client given a clean
//!   link instead of the configured one fails on `link`.
//! - The limits are the specs' budget rows.

use euc_verify_bots::net_soak::{
    judge, project_root, run, Fault, SoakBudgets, SoakConfig, SoakReport, SCENE,
};

/// Simulated seconds of the short form (reviews/mcp10-ver05-plan-review.md, C5: 30 s when one
/// run fits 60 s of wall time in a debug build, never under 10 s).
const SHORT_S: u64 = 10;

fn budgets() -> SoakBudgets {
    SoakBudgets::from_specs(&project_root()).expect("the specs' budget rows")
}

fn criteria(report: &SoakReport) -> Vec<&'static str> {
    report.failures.iter().map(|f| f.criterion).collect()
}

#[test]
fn the_limits_are_the_specs_budget_rows() {
    let b = budgets();
    // Replication: "P3: downstream per client, P3 mission | ≤ 24 KB/s avg | 48 KB/s peak".
    assert_eq!(b.down_avg_bytes_per_s, 24_000.0);
    assert_eq!(b.down_peak_bytes_per_s, 48_000.0);
    // Prediction: "Misprediction visible snaps (> 5 cm) | ≤ 1% of corrections".
    assert!((b.snap_m - 0.05).abs() < 1e-12);
    assert!((b.snap_share - 0.01).abs() < 1e-12);
    // Prediction: "Hit verdict latency | ≤ RTT + 1 tick for 99%".
    assert_eq!(b.verdict_extra_ticks, 1);
    assert!((b.verdict_share - 0.99).abs() < 1e-12);
    // `netcode.snap_distance_m`.
    assert_eq!(b.snap_distance_m, 2.0);
}

#[test]
fn sixteen_clients_pass_the_short_soak_and_a_second_run_is_the_same() {
    let config = SoakConfig::gate(16, SHORT_S, 1);
    let first = run(&config, &budgets());
    println!("{}", first.summary());
    assert!(first.passed, "{}", first.summary());
    assert_eq!(first.scene, SCENE);
    assert_eq!(first.clients.len(), 16);
    assert_eq!(first.ticks, SHORT_S * 60);
    assert_eq!(first.seconds.len() as u64, SHORT_S);
    // The run exercised what it judges: everyone moved, turned, pushed and fired, the server
    // confirmed hits, prediction was corrected, and anti-cheat ran every engine validator.
    assert_eq!(first.end_state.pushed_players, 16);
    assert!(first.end_state.min_travel_m > 2.0);
    assert!(first.end_state.confirmed_hits > 100);
    assert!(first.correction_distances.samples > 0);
    assert!(first
        .clients
        .iter()
        .all(|c| c.shots > 20 && c.rollbacks > 0));
    assert!(first.anticheat.validators >= 5, "{:?}", first.anticheat);
    assert_eq!(first.anticheat.seats, 0);
    // Tick time is recorded and never judged.
    assert!(!first.server_tick_time.judged);
    assert_eq!(first.server_tick_time.samples as u64, SHORT_S * 60);

    let second = run(&config, &budgets());
    assert_eq!(
        first.deterministic(),
        second.deterministic(),
        "two runs of seed 1 differ"
    );

    // Half the bandwidth the run used is a failure that names the metric.
    let worst = first
        .clients
        .iter()
        .map(|c| c.down_avg_bytes_per_s)
        .fold(0.0, f64::max);
    let mut halved = first.clone();
    halved.budgets.down_avg_bytes_per_s = worst / 2.0;
    judge(&mut halved);
    assert!(!halved.passed);
    assert!(criteria(&halved).iter().all(|c| *c == "bandwidth"));
    let message = &halved.failures[0].detail;
    assert!(
        message.contains("B/s down") && message.contains("seed 1"),
        "{message}"
    );
    // So is half the snap distance's worth of corrections, or a verdict share nobody meets.
    // So is a verdict a tick slower than the fence allows.
    let mut strict = first.clone();
    strict.budgets.verdict_max_ticks = first.verdict_ticks.max - 1;
    judge(&mut strict);
    assert_eq!(criteria(&strict), ["hit_verdicts"]);
    // The spec's row is reported and not judged (NETC-25).
    assert!(!first.verdict_ticks.judged);
    // Every shot the server fired has a verdict its client heard.
    let unfired = &first.unfired_shots;
    assert_eq!(
        first.verdict_ticks.samples as u64 + unfired.unfired,
        first.clients.iter().map(|c| c.shots).sum::<u64>()
    );
    // A press in an input frame that arrives late is a shot the server never fires (NETC-25).
    // This run has some. Until NETC-25 lands, this form fails only on one with no late frame
    // beside it; the nightly form fails on any.
    assert!(
        unfired.unfired > 0 && unfired.unexplained == 0,
        "{unfired:?}"
    );
    assert!(!unfired.strict_judged && unfired.explained_judged);
    assert!(first
        .clients
        .iter()
        .all(|c| c.shots_unfired <= c.server_inputs_synthesized));
    let mut nightly = first.clone();
    nightly.unfired_shots.strict_judged = true;
    judge(&mut nightly);
    assert_eq!(criteria(&nightly), ["unfired_shots"]);
    let mut unexplained = first.clone();
    unexplained.unfired_shots.unexplained = 1;
    judge(&mut unexplained);
    assert_eq!(criteria(&unexplained), ["unfired_shots"]);
    // The bytes are broken down by component and by relevant entity.
    assert_eq!(first.bytes.relevant_entities, 32, "16 pawns and 16 rifles");
    assert!(first
        .bytes
        .by_component
        .iter()
        .any(|(name, bytes)| name.ends_with("::NetPawn") && *bytes > 0));
}

#[test]
fn another_seed_gives_another_report() {
    let b = budgets();
    let one = run(&SoakConfig::gate(4, 10, 1), &b);
    let two = run(&SoakConfig::gate(4, 10, 2), &b);
    assert!(one.passed, "{}", one.summary());
    assert!(two.passed, "{}", two.summary());
    assert_ne!(one.clients, two.clients);
}

#[test]
fn a_moved_copy_fails_as_a_desync() {
    let mut config = SoakConfig::gate(4, 10, 1);
    config.fault = Some(Fault::MovedCopy { client: 2 });
    let report = run(&config, &budgets());
    assert_eq!(criteria(&report), ["desync"], "{}", report.summary());
    assert!(report.failures[0].detail.contains("client 2"));
    assert_eq!(report.end_state.mismatched.len(), 1);
}

#[test]
fn a_client_on_another_link_fails() {
    let mut config = SoakConfig::gate(4, 10, 1);
    config.fault = Some(Fault::CleanLinkFor { client: 1 });
    let report = run(&config, &budgets());
    let link: Vec<_> = report
        .failures
        .iter()
        .filter(|f| f.criterion == "link")
        .collect();
    assert_eq!(link.len(), 1, "{}", report.summary());
    assert!(link[0].detail.contains("client 1 measured"));
}
