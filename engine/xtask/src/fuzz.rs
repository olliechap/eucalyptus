//! `xtask fuzz` (VER-07): the nightly fuzz run. Every crate with a `tests/fuzz.rs` runs its
//! targets (`euc_verify_harness::fuzz`) in release with overflow checks on, for
//! `verify.fuzz_seconds` a target, from a seed that changes each day and is printed, so each
//! night tries new inputs and any night's run reproduces with `--seed`.
//!
//! A failing input leaves a reproducer file and a line `fuzz failure: target=… seed=… case=…`,
//! which this command collects. An input that asks for more memory than the machine grants
//! aborts its process before the harness can report it; the crate is then run again from the
//! same seed with `EUC_FUZZ_TRACE`, which writes each input to disk before it runs, so the input
//! that aborted is left in `target/fuzz/<crate>/<target>.bin`.

use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "cargo run -p xtask -- fuzz [--seconds N] [--seed S] [--crate C]... [--target T] [--hang S] [--list]";

/// `verify.fuzz_seconds` and `verify.fuzz_hang_s`.
pub const SECONDS_KEY: &str = "verify.fuzz_seconds";
pub const HANG_KEY: &str = "verify.fuzz_hang_s";
const DEFAULT_SECONDS: u64 = 30;
const DEFAULT_HANG: u64 = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FuzzArgs {
    pub seconds: Option<u64>,
    pub seed: Option<u64>,
    pub crates: Vec<String>,
    pub target: Option<String>,
    pub hang: Option<u64>,
    pub list: bool,
}

fn number(flag: &str, value: Option<String>) -> Result<u64, String> {
    let value = value.ok_or_else(|| format!("{flag} needs a value"))?;
    let parsed = match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => value.parse(),
    };
    parsed.map_err(|_| format!("{flag} {value}: not a whole number"))
}

impl FuzzArgs {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--seconds" => out.seconds = Some(number("--seconds", args.next())?.max(1)),
                "--seed" => out.seed = Some(number("--seed", args.next())?),
                "--hang" => out.hang = Some(number("--hang", args.next())?.max(1)),
                "--crate" | "-p" => out.crates.push(args.next().ok_or("--crate needs a value")?),
                "--target" => out.target = Some(args.next().ok_or("--target needs a value")?),
                "--list" => out.list = true,
                other => return Err(format!("unknown argument {other}\nusage: {USAGE}")),
            }
        }
        Ok(out)
    }
}

/// The crates under `engine/crates` with a `tests/fuzz.rs`, sorted.
pub fn fuzz_crates(engine: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(groups) = std::fs::read_dir(engine.join("crates")) else {
        return found;
    };
    for group in groups.flatten() {
        let Ok(crates) = std::fs::read_dir(group.path()) else {
            continue;
        };
        for krate in crates.flatten() {
            // The harness's own tests are `tests/fuzzer.rs`, not targets.
            if krate.path().join("tests/fuzz.rs").is_file() {
                found.push(krate.file_name().to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    found
}

/// The default seed: the day number since 1970 (UTC), so each night differs and a night is easy
/// to name again.
pub fn day_seed(seconds_since_epoch: u64) -> u64 {
    seconds_since_epoch / 86_400
}

/// A whole-number setting as the project at `project` resolves it, or `default`.
fn setting(project: &Path, key: &str, default: u64) -> u64 {
    use euc_knowledge::settings::{load_catalogue, load_values, PROJECT_CONFIG_DIR};
    let Ok(loaded) = load_catalogue(project) else {
        return default;
    };
    let (saved, _) = load_values(&project.join(PROJECT_CONFIG_DIR), &loaded.catalogue);
    loaded
        .catalogue
        .resolve(&saved, None)
        .get(key)
        .and_then(|value| value.as_f64())
        .filter(|v| v.is_finite() && *v >= 1.0)
        .map_or(default, |v| v as u64)
}

/// What one crate's run printed: per-target counts and failure lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrateOutcome {
    /// (target, inputs, milliseconds).
    pub targets: Vec<(String, u64, u64)>,
    /// Each `fuzz failure:` line, as printed.
    pub failures: Vec<String>,
    /// The process died without a report (an abort or a signal).
    pub aborted: bool,
}

/// Reads the harness's lines out of a crate's output.
pub fn parse_output(text: &str) -> CrateOutcome {
    let mut out = CrateOutcome::default();
    for line in text.lines() {
        // libtest can print `test fuzz_decoders ... ` on the same line as the first report.
        let line = match line
            .find("fuzz target ")
            .or_else(|| line.find("fuzz failure: "))
        {
            Some(at) => &line[at..],
            None => line.trim(),
        };
        if let Some(rest) = line.strip_prefix("fuzz target ") {
            // `<name>: <n> inputs in <ms> ms[, FAILED]`
            let Some((name, tail)) = rest.split_once(": ") else {
                continue;
            };
            let mut words = tail.split_whitespace();
            let inputs = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
            let ms = words.nth(2).and_then(|w| w.parse().ok()).unwrap_or(0);
            if !out.targets.iter().any(|(n, _, _)| n == name) {
                out.targets.push((name.to_string(), inputs, ms));
            }
        } else if line.starts_with("fuzz failure: ") && !out.failures.iter().any(|f| f == line) {
            out.failures.push(line.to_string());
        } else if line.contains("SIGABRT")
            || line.contains("SIGKILL")
            || line.contains("SIGSEGV")
            || line.starts_with("memory allocation of")
        {
            out.aborted = true;
        }
    }
    out
}

fn cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

struct Plan {
    seed: u64,
    seconds: u64,
    hang: u64,
    target: Option<String>,
}

fn run_crate(
    engine: &Path,
    krate: &str,
    plan: &Plan,
    trace: Option<&Path>,
) -> Result<String, String> {
    let mut command = Command::new(cargo());
    command
        .current_dir(engine)
        .args([
            "test",
            "--release",
            "--config",
            "profile.release.overflow-checks=true",
            "-p",
        ])
        .arg(krate)
        .args(["--test", "fuzz", "--", "--nocapture", "--test-threads=1"])
        .env("EUC_FUZZ_SEED", plan.seed.to_string())
        .env("EUC_FUZZ_SECONDS", plan.seconds.to_string())
        .env("EUC_FUZZ_HANG_S", plan.hang.to_string())
        .env_remove("EUC_FUZZ_CASES")
        .env_remove("EUC_FUZZ_REPLAY");
    match &plan.target {
        Some(t) => command.env("EUC_FUZZ_TARGET", t),
        None => command.env_remove("EUC_FUZZ_TARGET"),
    };
    match trace {
        Some(dir) => command.env("EUC_FUZZ_TRACE", dir),
        None => command.env_remove("EUC_FUZZ_TRACE"),
    };
    let out = command
        .output()
        .map_err(|err| format!("could not run cargo for {krate}: {err}"))?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    if !out.status.success() && !text.contains("fuzz ") && !text.contains("SIG") {
        // Neither a report nor a signal: a build failure.
        return Err(format!("{krate}: cargo test failed\n{text}"));
    }
    Ok(text)
}

/// Runs the fuzz targets; returns the process exit code.
pub fn fuzz(engine: &Path, args: &FuzzArgs) -> Result<i32, String> {
    let project = engine.join("..");
    let all = fuzz_crates(engine);
    if args.list {
        for krate in &all {
            println!("{krate}");
        }
        return Ok(0);
    }
    let crates: Vec<String> = if args.crates.is_empty() {
        all
    } else {
        for krate in &args.crates {
            if !all.contains(krate) {
                return Err(format!("{krate} has no tests/fuzz.rs"));
            }
        }
        args.crates.clone()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let plan = Plan {
        seed: args.seed.unwrap_or_else(|| day_seed(now)),
        seconds: args
            .seconds
            .unwrap_or_else(|| setting(&project, SECONDS_KEY, DEFAULT_SECONDS)),
        hang: args
            .hang
            .unwrap_or_else(|| setting(&project, HANG_KEY, DEFAULT_HANG)),
        target: args.target.clone(),
    };
    println!(
        "fuzz: {} crates, {} s a target, seed {} (rerun with --seed {}), hang after {} s",
        crates.len(),
        plan.seconds,
        plan.seed,
        plan.seed,
        plan.hang
    );
    let mut failures = Vec::new();
    let mut rows = Vec::new();
    for krate in &crates {
        let text = run_crate(engine, krate, &plan, None)?;
        let mut outcome = parse_output(&text);
        if outcome.aborted && outcome.failures.is_empty() {
            let dir = trace_dir(engine, krate);
            println!(
                "{krate}: the run aborted; running seed {} again, tracing inputs to {}",
                plan.seed,
                dir.display()
            );
            let _ = std::fs::remove_dir_all(&dir);
            let again = run_crate(engine, krate, &plan, Some(&dir))?;
            let traced = parse_output(&again);
            outcome.failures.extend(traced.failures);
            outcome.failures.push(format!(
                "fuzz failure: crate={krate} seed={} kind=abort reproducer={} (the target of the last \
                 file written there aborted the process; the output follows)\n{}",
                plan.seed,
                dir.display(),
                tail(&again, 30)
            ));
        }
        if outcome.targets.is_empty() && outcome.failures.is_empty() && plan.target.is_none() {
            outcome.failures.push(format!(
                "fuzz failure: crate={krate} printed no fuzz targets\n{}",
                tail(&text, 30)
            ));
        }
        for (target, inputs, ms) in &outcome.targets {
            rows.push((krate.clone(), target.clone(), *inputs, *ms));
        }
        failures.extend(outcome.failures);
    }
    println!(
        "{:<24} {:<32} {:>12} {:>9}",
        "crate", "target", "inputs", "ms"
    );
    for (krate, target, inputs, ms) in &rows {
        println!("{krate:<24} {target:<32} {inputs:>12} {ms:>9}");
    }
    let total: u64 = rows.iter().map(|r| r.2).sum();
    println!(
        "fuzz: {} targets, {total} inputs, seed {}",
        rows.len(),
        plan.seed
    );
    if failures.is_empty() {
        println!("fuzz ok");
        Ok(0)
    } else {
        for failure in &failures {
            eprintln!("{failure}");
        }
        eprintln!("fuzz: {} failure(s); seed {}", failures.len(), plan.seed);
        Ok(1)
    }
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Where a crate's traced inputs go (for the docs and tests).
pub fn trace_dir(engine: &Path, krate: &str) -> PathBuf {
    engine.join("target").join("fuzz").join(krate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_parse() {
        let args = FuzzArgs::parse(
            [
                "--seconds",
                "5",
                "--seed",
                "0x10",
                "--crate",
                "a",
                "-p",
                "b",
                "--target",
                "t",
            ]
            .map(String::from)
            .to_vec(),
        )
        .unwrap();
        assert_eq!(args.seconds, Some(5));
        assert_eq!(args.seed, Some(16));
        assert_eq!(args.crates, ["a", "b"]);
        assert_eq!(args.target.as_deref(), Some("t"));
        assert!(FuzzArgs::parse(vec!["--bogus".into()]).is_err());
        assert!(FuzzArgs::parse(vec!["--seconds".into(), "x".into()]).is_err());
    }

    #[test]
    fn the_default_seed_is_the_day_number() {
        assert_eq!(day_seed(0), 0);
        assert_eq!(day_seed(86_399), 0);
        assert_eq!(day_seed(86_400 * 20_000 + 5), 20_000);
    }

    #[test]
    fn the_report_lines_are_read() {
        let text = "\
running 1 test
test fuzz_decoders ... fuzz target terrain_edit_log: 300000 inputs in 3401 ms
fuzz target mesh: 12 inputs in 5 ms, FAILED

fuzz failure: target=mesh seed=0x10 case=11 kind=panic len=40 reproducer=/x/seed-10-case-11.bin
  panicked: index out of bounds
fuzz failure: target=mesh seed=0x10 case=11 kind=panic len=40 reproducer=/x/seed-10-case-11.bin
test fuzz_decoders ... FAILED
";
        let out = parse_output(text);
        assert_eq!(
            out.targets,
            [
                ("terrain_edit_log".to_string(), 300_000, 3401),
                ("mesh".to_string(), 12, 5)
            ]
        );
        assert_eq!(out.failures.len(), 1, "a repeated line counts once");
        assert!(!out.aborted);
        let aborted = parse_output(
            "memory allocation of 17179869184 bytes failed\nerror: test failed (signal: 6, SIGABRT: process abort signal)",
        );
        assert!(aborted.aborted);
    }

    #[test]
    fn the_crates_with_fuzz_targets_are_found() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let crates = fuzz_crates(&engine);
        assert!(crates.iter().any(|c| c == "euc_terrain_cook"), "{crates:?}");
        assert!(crates.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(
            trace_dir(&engine, "x"),
            engine.join("target").join("fuzz").join("x")
        );
    }
}
