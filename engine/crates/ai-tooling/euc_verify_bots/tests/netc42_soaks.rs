//! NETC-42's comparator soaks (ruling (a) of
//! `reviews/p4-architect-questions-2026-12-15-ruling.md`): the deterministic gate soak with the
//! client's prediction colliding with remote pawns led (the shipped behaviour), at their newest
//! pose (before NETC-42), out of prediction (option (c)), or led and swept against statics only.
//!
//! Ignored: each is a full soak. Run one with
//! `EUC_NETC42_MODE=led|newest|out|statics EUC_NETC42_SECONDS=600 EUC_NETC42_SEED=1
//! cargo test --release -p euc_verify_bots --test netc42_soaks -- --ignored --nocapture`;
//! it prints the summary, with the NETC-42 class line, and the row as JSON.

use euc_netcode::{faults, ProxyLeadMode};
use euc_verify_bots::net_soak::{project_root, run, SoakBudgets, SoakConfig};

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
#[ignore = "a full soak; see the module"]
fn netc42_comparator_soak() {
    let mode = match std::env::var("EUC_NETC42_MODE").as_deref() {
        Ok("newest") => ProxyLeadMode::Newest,
        Ok("out") => ProxyLeadMode::Out,
        Ok("statics") => ProxyLeadMode::LedStaticsOnly,
        _ => ProxyLeadMode::Led,
    };
    let seconds = env_u64("EUC_NETC42_SECONDS", 60);
    let seed = env_u64("EUC_NETC42_SEED", 1);
    faults::set_proxy_lead(mode);
    let budgets = SoakBudgets::from_specs(&project_root()).expect("the specs' budget rows");
    let report = run(&SoakConfig::gate(16, seconds, seed), &budgets);
    faults::set_proxy_lead(ProxyLeadMode::Led);
    println!("NETC-42 mode {mode:?}, {seconds} s, seed {seed}");
    println!("{}", report.summary());
    println!(
        "NETC-42 row: {}",
        serde_json::to_string(&report.netc42).expect("the row as JSON")
    );
}
