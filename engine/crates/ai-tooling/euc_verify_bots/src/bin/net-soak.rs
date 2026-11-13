//! `net-soak`: the deterministic net soak as a command (VER-05), behind
//! `cargo run -p xtask -- soak net`.
//!
//! Runs [`euc_verify_bots::net_soak::run`] with the specs' budgets, prints a screen of text,
//! writes the report as JSON (at most 1 MB, overwritten each run) and exits 1 when the run
//! fails.

use std::path::PathBuf;
use std::process::ExitCode;

use euc_verify_bots::net_soak::{project_root, run, SoakBudgets, SoakConfig};

/// The report may not grow past this.
const REPORT_CAP: usize = 1_000_000;

const USAGE: &str =
    "usage: net-soak [--minutes N | --seconds N] [--clients 1..=32] [--seed S] [--out FILE]";

struct Args {
    seconds: u64,
    clients: usize,
    seed: u64,
    out: PathBuf,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args {
        seconds: 600,
        clients: 16,
        seed: 1,
        out: project_root().join("engine/target/soak/net_soak.json"),
    };
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let number = || {
            value
                .parse::<u64>()
                .map_err(|_| format!("{flag} takes a whole number, not `{value}`"))
        };
        match flag.as_str() {
            "--minutes" => parsed.seconds = number()?.saturating_mul(60),
            "--seconds" => parsed.seconds = number()?,
            "--clients" => parsed.clients = number()? as usize,
            "--seed" => parsed.seed = number()?,
            "--out" => parsed.out = PathBuf::from(&value),
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    if !(1..=32).contains(&parsed.clients) {
        return Err("--clients must be from 1 to 32".into());
    }
    if !(1..=36_000).contains(&parsed.seconds) {
        return Err("the run must be from 1 second to 600 minutes".into());
    }
    Ok(parsed)
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let budgets = match SoakBudgets::from_specs(&project_root()) {
        Ok(budgets) => budgets,
        Err(err) => {
            eprintln!("the specs' budget rows did not read: {err}");
            return ExitCode::from(2);
        }
    };
    let report = run(
        &SoakConfig {
            // The nightly form: any shot the server never fired fails the run.
            strict_unfired: true,
            ..SoakConfig::gate(args.clients, args.seconds, args.seed)
        },
        &budgets,
    );
    print!("{}", report.summary());
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) if text.len() <= REPORT_CAP => text,
        Ok(text) => {
            eprintln!(
                "the report is {} bytes, over {REPORT_CAP}: not written",
                text.len()
            );
            return ExitCode::from(1);
        }
        Err(err) => {
            eprintln!("the report did not serialise: {err}");
            return ExitCode::from(1);
        }
    };
    if let Some(dir) = args.out.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match std::fs::write(&args.out, text) {
        Ok(()) => println!("report: {}", args.out.display()),
        Err(err) => {
            eprintln!("{}: {err}", args.out.display());
            return ExitCode::from(1);
        }
    }
    if report.passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
