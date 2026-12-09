//! `xtask cargo-fuzz` (VER-45): the nightly coverage-guided run over `engine/fuzz`. It builds
//! the fuzz workspace with `cargo fuzz` on the nightly its `rust-toolchain.toml` pins, then runs
//! every target in `fuzz_targets/` from its checked-in seeds (`seeds/<target>`) for
//! `verify.cargo_fuzz_seconds`, each input bounded by `verify.fuzz_hang_s`.
//!
//! Each target's corpus is kept between runs outside the repository (`--corpus DIR`, else
//! `EUC_CARGO_FUZZ_CORPUS`, else the user's cache folder), so each night starts from what the
//! last one found. A crash, hang or out-of-memory leaves libFuzzer's reproducer under
//! `engine/target/cargo-fuzz/<target>/` and a line `cargo-fuzz failure: target=… kind=…
//! reproducer=…` with the command that replays it; the run then exits 1, and `gate.cargo_fuzz`
//! files the finding as every failing nightly gate does.
//!
//! A machine without the pinned nightly or `cargo-fuzz` skips the run with a message and exits
//! 0, as the starter check does with no network: a skipped run proves nothing. With `--require`,
//! which `gate.cargo_fuzz` passes, a missing toolchain is an error and the run exits 1, so a
//! machine that cannot fuzz never shows a green nightly (reviews/p4-batch957-965-architect.md,
//! C3).

use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "cargo run -p xtask -- cargo-fuzz [--seconds N] [--target T]... [--corpus DIR] [--fuzz-dir DIR] [--require] [--list]";

/// `verify.cargo_fuzz_seconds`.
pub const SECONDS_KEY: &str = "verify.cargo_fuzz_seconds";
const DEFAULT_SECONDS: u64 = 120;
const DEFAULT_HANG: u64 = 10;
/// Where the corpus goes when neither `--corpus` nor this variable says.
pub const CORPUS_ENV: &str = "EUC_CARGO_FUZZ_CORPUS";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub seconds: Option<u64>,
    pub targets: Vec<String>,
    pub corpus: Option<PathBuf>,
    /// The fuzz workspace; `engine/fuzz` by default. A scratch workspace for checking the
    /// report (a planted crash) is given here.
    pub fuzz_dir: Option<PathBuf>,
    pub list: bool,
    /// A missing pinned nightly or `cargo-fuzz` fails the run instead of skipping it (the gate
    /// passes this; a developer's machine skips).
    pub require: bool,
}

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = |flag: &str| args.next().ok_or(format!("{flag} needs a value"));
            match arg.as_str() {
                "--seconds" => {
                    let v = value("--seconds")?;
                    let n: u64 = v
                        .parse()
                        .map_err(|_| format!("--seconds {v}: not a whole number"))?;
                    out.seconds = Some(n.max(1));
                }
                "--target" => out.targets.push(value("--target")?),
                "--corpus" => out.corpus = Some(PathBuf::from(value("--corpus")?)),
                "--fuzz-dir" => out.fuzz_dir = Some(PathBuf::from(value("--fuzz-dir")?)),
                "--list" => out.list = true,
                "--require" => out.require = true,
                other => return Err(format!("unknown argument {other}\nusage: {USAGE}")),
            }
        }
        Ok(out)
    }
}

/// The toolchain a fuzz workspace's `rust-toolchain.toml` pins (`channel = "…"`).
pub fn pinned_channel(toolchain_toml: &str) -> Option<String> {
    toolchain_toml.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "channel").then(|| value.trim().trim_matches('"').to_string())
    })
}

/// The targets in `<fuzz>/fuzz_targets/*.rs`, sorted.
pub fn targets(fuzz: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(fuzz.join("fuzz_targets"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension()? == "rs").then(|| path.file_stem()?.to_str().map(str::to_string))?
        })
        .collect();
    found.sort();
    found
}

/// The corpus root: `--corpus`, else [`CORPUS_ENV`], else `$XDG_CACHE_HOME/eucalyptus/cargo-fuzz`
/// or `~/.cache/eucalyptus/cargo-fuzz` (`%LOCALAPPDATA%` on Windows). `None` when none of those
/// can be found.
pub fn corpus_root(
    flag: Option<&Path>,
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    if let Some(dir) = flag {
        return Some(dir.to_path_buf());
    }
    let dir = |var: &str| env(var).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = dir(CORPUS_ENV) {
        return Some(dir);
    }
    let cache = dir("XDG_CACHE_HOME")
        .or_else(|| dir("HOME").map(|home| home.join(".cache")))
        .or_else(|| dir("LOCALAPPDATA"))?;
    Some(cache.join("eucalyptus").join("cargo-fuzz"))
}

/// What one target's libFuzzer run said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetOutcome {
    /// Inputs run (libFuzzer's last `#N` count, or `Done N runs`).
    pub runs: u64,
    /// `crash`, `timeout`, `oom`, `leak` or `failure` when libFuzzer stopped on an input.
    pub kind: Option<String>,
    /// The files libFuzzer wrote the failing input to.
    pub reproducers: Vec<String>,
}

/// Reads libFuzzer's output.
pub fn parse_output(text: &str) -> TargetOutcome {
    let mut out = TargetOutcome::default();
    for line in text.lines() {
        let line = line.trim();
        let first_number =
            |rest: &str| -> Option<u64> { rest.split_whitespace().next()?.parse().ok() };
        if let Some(n) = line.strip_prefix("Done ").and_then(first_number) {
            out.runs = n;
        } else if let Some(n) = line.strip_prefix('#').and_then(first_number) {
            out.runs = out.runs.max(n);
        }
        if line.contains("ERROR: libFuzzer: timeout") {
            out.kind = Some("timeout".into());
        } else if line.contains("ERROR: libFuzzer: out-of-memory") {
            out.kind = Some("oom".into());
        } else if line.contains("ERROR: LeakSanitizer") {
            out.kind.get_or_insert_with(|| "leak".into());
        } else if line.contains("ERROR: libFuzzer: deadly signal")
            || line.contains("ERROR: AddressSanitizer")
            || line.contains("ERROR: libFuzzer: fuzz target exited")
        {
            out.kind.get_or_insert_with(|| "crash".into());
        }
        if let Some((_, path)) = line.split_once("Test unit written to ") {
            let path = path.trim().to_string();
            if !out.reproducers.contains(&path) {
                out.reproducers.push(path);
            }
        }
    }
    if out.kind.is_none() && !out.reproducers.is_empty() {
        out.kind = Some("failure".into());
    }
    out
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

/// `cargo +<channel>` through rustup's proxy, run in `dir`, with the outer cargo's toolchain
/// choice taken out of the environment.
fn cargo_on(channel: &str, dir: &Path) -> Command {
    let mut command = Command::new("cargo");
    command
        .current_dir(dir)
        .arg(format!("+{channel}"))
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("CARGO")
        .env_remove("RUSTC")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR");
    command
}

fn succeeds(command: &mut Command) -> bool {
    command
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Runs the targets; returns the process exit code.
pub fn cargo_fuzz(engine: &Path, args: &Args) -> Result<i32, String> {
    let engine = &std::fs::canonicalize(engine).unwrap_or_else(|_| engine.to_path_buf());
    let project = engine.join("..");
    let fuzz = args.fuzz_dir.clone().unwrap_or_else(|| engine.join("fuzz"));
    let all = targets(&fuzz);
    if args.list {
        for target in &all {
            println!("{target}");
        }
        return Ok(0);
    }
    if all.is_empty() {
        return Err(format!("{} has no fuzz_targets/*.rs", fuzz.display()));
    }
    for target in &args.targets {
        if !all.contains(target) {
            return Err(format!("{target} is not a target in {}", fuzz.display()));
        }
    }
    let run: Vec<String> = if args.targets.is_empty() {
        all
    } else {
        args.targets.clone()
    };
    let toolchain = std::fs::read_to_string(fuzz.join("rust-toolchain.toml"))
        .map_err(|err| format!("{}/rust-toolchain.toml: {err}", fuzz.display()))?;
    let channel = pinned_channel(&toolchain)
        .ok_or_else(|| format!("{}/rust-toolchain.toml names no channel", fuzz.display()))?;
    let require = args.require;
    let skip = |why: String| {
        if require {
            return Err(format!(
                "cargo-fuzz: cannot run, {why}; --require makes that a failure"
            ));
        }
        println!("cargo-fuzz: skipped, {why}. A skipped run proves nothing");
        Ok(0)
    };
    if !succeeds(cargo_on(&channel, &fuzz).args(["--version"])) {
        return skip(format!(
            "the pinned toolchain {channel} is not installed (rustup toolchain install {channel} \
             --profile minimal)"
        ));
    }
    if !succeeds(cargo_on(&channel, &fuzz).args(["fuzz", "--version"])) {
        return skip("cargo-fuzz is not installed (cargo install cargo-fuzz --locked)".into());
    }
    let Some(corpus) = corpus_root(args.corpus.as_deref(), |var| std::env::var_os(var)) else {
        return Err(format!(
            "no corpus folder: pass --corpus DIR or set {CORPUS_ENV}"
        ));
    };
    let seconds = args
        .seconds
        .unwrap_or_else(|| setting(&project, SECONDS_KEY, DEFAULT_SECONDS));
    let hang = setting(&project, crate::fuzz::HANG_KEY, DEFAULT_HANG);
    let artifacts = engine.join("target").join("cargo-fuzz");
    println!(
        "cargo-fuzz: {} targets in {}, {seconds} s each, hang after {hang} s, on {channel}; \
         corpus {}; reproducers under {}",
        run.len(),
        fuzz.display(),
        corpus.display(),
        artifacts.display()
    );
    // One build of every target first, so a build failure is told apart from a crash.
    let build = cargo_on(&channel, &fuzz)
        .args(["fuzz", "build", "--debug-assertions"])
        .output()
        .map_err(|err| format!("could not run cargo fuzz build: {err}"))?;
    if !build.status.success() {
        return Err(format!(
            "cargo fuzz build failed\n{}",
            tail(&String::from_utf8_lossy(&build.stderr), 40)
        ));
    }
    let mut failures = Vec::new();
    let mut rows = Vec::new();
    for target in &run {
        let kept = corpus.join(target);
        let left = artifacts.join(target);
        for dir in [&kept, &left] {
            std::fs::create_dir_all(dir)
                .map_err(|err| format!("could not make {}: {err}", dir.display()))?;
        }
        let mut command = cargo_on(&channel, &fuzz);
        command
            .args(["fuzz", "run", "--debug-assertions", target])
            .arg(&kept);
        let seeds = fuzz.join("seeds").join(target);
        if seeds.is_dir() {
            // Read, never written: new inputs go to the first folder, the kept corpus.
            command.arg(&seeds);
        }
        command
            .arg("--")
            .arg(format!("-max_total_time={seconds}"))
            .arg(format!("-timeout={hang}"))
            .arg(format!("-artifact_prefix={}/", left.display()));
        let out = command
            .output()
            .map_err(|err| format!("could not run cargo fuzz for {target}: {err}"))?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        std::fs::write(left.join("last-run.log"), &text)
            .map_err(|err| format!("could not write {target}'s log: {err}"))?;
        let outcome = parse_output(&text);
        rows.push((target.clone(), outcome.runs, out.status.success()));
        if out.status.success() && outcome.kind.is_none() {
            continue;
        }
        let kind = outcome.kind.clone().unwrap_or_else(|| "failure".into());
        match outcome.reproducers.first() {
            Some(reproducer) => failures.push(format!(
                "cargo-fuzz failure: target={target} kind={kind} reproducer={reproducer} \
                 (replay: cd {} && cargo fuzz run --debug-assertions {target} {reproducer})\n{}",
                fuzz.display(),
                tail(&text, 30)
            )),
            None => failures.push(format!(
                "cargo-fuzz failure: target={target} kind={kind} with no reproducer (log: {})\n{}",
                left.join("last-run.log").display(),
                tail(&text, 30)
            )),
        }
    }
    println!("{:<32} {:>14} {:>6}", "target", "runs", "ok");
    for (target, runs, ok) in &rows {
        println!(
            "{target:<32} {runs:>14} {:>6}",
            if *ok { "yes" } else { "no" }
        );
    }
    if failures.is_empty() {
        println!("cargo-fuzz ok: {} targets", rows.len());
        Ok(0)
    } else {
        for failure in &failures {
            eprintln!("{failure}");
        }
        eprintln!("cargo-fuzz: {} failure(s)", failures.len());
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_parse() {
        let args = Args::parse(
            [
                "--seconds",
                "5",
                "--target",
                "a",
                "--target",
                "b",
                "--corpus",
                "/c",
                "--fuzz-dir",
                "/f",
            ]
            .map(String::from)
            .to_vec(),
        )
        .unwrap();
        assert_eq!(args.seconds, Some(5));
        assert_eq!(args.targets, ["a", "b"]);
        assert_eq!(args.corpus.as_deref(), Some(Path::new("/c")));
        assert_eq!(args.fuzz_dir.as_deref(), Some(Path::new("/f")));
        assert!(!args.list);
        assert!(!args.require);
        assert!(Args::parse(vec!["--list".into()]).unwrap().list);
        assert!(Args::parse(vec!["--require".into()]).unwrap().require);
        assert_eq!(
            Args::parse(vec!["--seconds".into(), "0".into()])
                .unwrap()
                .seconds,
            Some(1)
        );
        assert!(Args::parse(vec!["--bogus".into()]).is_err());
        assert!(Args::parse(vec!["--seconds".into(), "x".into()]).is_err());
        assert!(Args::parse(vec!["--target".into()]).is_err());
    }

    #[test]
    fn the_pinned_channel_is_read() {
        let toml =
            "# a comment\n[toolchain]\nchannel = \"nightly-2026-10-01\"\nprofile = \"minimal\"\n";
        assert_eq!(pinned_channel(toml).as_deref(), Some("nightly-2026-10-01"));
        assert_eq!(pinned_channel("[toolchain]\n"), None);
    }

    #[test]
    fn the_engine_fuzz_workspace_is_read() {
        let fuzz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fuzz");
        let found = targets(&fuzz);
        assert!(
            found.iter().any(|t| t == "voxel_page_assembly"),
            "{found:?}"
        );
        assert!(found.iter().any(|t| t == "server_rpc"), "{found:?}");
        assert!(found.windows(2).all(|w| w[0] < w[1]));
        let toml = std::fs::read_to_string(fuzz.join("rust-toolchain.toml")).unwrap();
        assert!(pinned_channel(&toml).unwrap().starts_with("nightly-"));
        assert!(targets(Path::new("/no/such/folder")).is_empty());
    }

    #[test]
    fn the_corpus_is_kept_outside_the_repository() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |var: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == var)
                    .map(|(_, v)| std::ffi::OsString::from(v))
            }
        };
        assert_eq!(
            corpus_root(Some(Path::new("/flag")), env(&[(CORPUS_ENV, "/env")])),
            Some(PathBuf::from("/flag"))
        );
        assert_eq!(
            corpus_root(None, env(&[(CORPUS_ENV, "/env"), ("HOME", "/h")])),
            Some(PathBuf::from("/env"))
        );
        assert_eq!(
            corpus_root(None, env(&[("XDG_CACHE_HOME", "/x"), ("HOME", "/h")])),
            Some(PathBuf::from("/x/eucalyptus/cargo-fuzz"))
        );
        assert_eq!(
            corpus_root(None, env(&[(CORPUS_ENV, ""), ("HOME", "/h")])),
            Some(PathBuf::from("/h/.cache/eucalyptus/cargo-fuzz"))
        );
        assert_eq!(
            corpus_root(None, env(&[("LOCALAPPDATA", "/l")])),
            Some(PathBuf::from("/l/eucalyptus/cargo-fuzz"))
        );
        assert_eq!(corpus_root(None, env(&[])), None);
    }

    #[test]
    fn libfuzzers_report_is_read() {
        let clean = "\
INFO: Seed: 1234
#2\tINITED cov: 80 ft: 81 corp: 5/120b exec/s: 0 rss: 40Mb
#131072\tpulse  cov: 152 ft: 400 corp: 169/9Kb lim: 4096 exec/s: 65536 rss: 60Mb
Done 132423331 runs in 601 second(s)
";
        assert_eq!(
            parse_output(clean),
            TargetOutcome {
                runs: 132_423_331,
                kind: None,
                reproducers: vec![]
            }
        );
        let crash = "\
#1024\tNEW    cov: 90 ft: 95 corp: 7/200b
thread '<unnamed>' panicked at fuzz_targets/x.rs:5:9:
planted
==1234== ERROR: libFuzzer: deadly signal
MS: 1 ChangeByte-; base unit: 0
artifact_prefix='/t/x/'; Test unit written to /t/x/crash-da39a3ee
Base64: AAEC
";
        let out = parse_output(crash);
        assert_eq!(out.runs, 1024);
        assert_eq!(out.kind.as_deref(), Some("crash"));
        assert_eq!(out.reproducers, ["/t/x/crash-da39a3ee"]);
        let hang = "==9== ERROR: libFuzzer: timeout after 10 seconds\n\
                    artifact_prefix='/t/'; Test unit written to /t/timeout-ab\n";
        assert_eq!(parse_output(hang).kind.as_deref(), Some("timeout"));
        let oom = "==9== ERROR: libFuzzer: out-of-memory (malloc(4294967296))\n";
        assert_eq!(parse_output(oom).kind.as_deref(), Some("oom"));
        let unnamed = "artifact_prefix='/t/'; Test unit written to /t/slow-unit-1\n";
        assert_eq!(parse_output(unnamed).kind.as_deref(), Some("failure"));
    }
}
