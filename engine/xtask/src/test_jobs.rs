//! `xtask test-jobs` (BUILD-51): what `cargo test` runs, with several test programs at once.
//! Cargo runs its test programs one after another, and with an old validation layer each runs its
//! tests one at a time too (RHI-40), which leaves most of the machine idle. The layer's race is
//! inside one process, so separate programs may run together. `ci --test-jobs <N>` uses this for
//! the pipeline's `affected` test step; without the flag that step is plain `cargo test`.
//!
//! The programs, their folders, arguments and environment are cargo's own: cargo runs each
//! through `xtask test-record`, which writes them down instead of starting the program. A program
//! cargo built as a test and did not hand over fails the step, so none is left out unseen. Doc
//! tests then run through cargo as usual.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};

pub const USAGE: &str = "cargo run -p xtask -- test-jobs <N> [cargo test package options]";

/// Where a run keeps how long each program took, to start the longest first next time.
const TIMES: &str = "ci/test-times.json";
/// The records and outputs of the run in progress, under the target directory.
const WORK: &str = "ci/test-jobs";
/// The hashes of the variables cargo itself was started with, in the record folder.
const INHERITED: &str = "inherited";

/// One test program as cargo would have started it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Program {
    argv: Vec<String>,
    cwd: PathBuf,
    /// The variables cargo set. What it only passed on is left out, so no secret in the caller's
    /// environment is written to disk.
    env: BTreeMap<String, String>,
}

impl Program {
    /// `cwd/argv[0]`, or `argv[0]` when it is absolute.
    fn path(&self) -> PathBuf {
        self.cwd.join(&self.argv[0])
    }

    /// The program's name in [`TIMES`]: its package's folder and its file name without cargo's
    /// hash, which a rebuild changes.
    fn key(&self) -> String {
        let stem = self.path();
        let stem = stem.file_stem().unwrap_or_default().to_string_lossy();
        let name = match stem.rsplit_once('-') {
            Some((name, hash)) if hash.len() == 16 => name,
            _ => &stem,
        };
        let package = self.cwd.file_name().unwrap_or_default().to_string_lossy();
        format!("{package}/{name}")
    }
}

fn variable_hash(name: &OsStr, value: &OsStr) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(name.as_encoded_bytes());
    hasher.update(b"=");
    hasher.update(value.as_encoded_bytes());
    hasher.finalize().to_hex().to_string()
}

/// `xtask test-record <dir> <program> [args]`, the runner cargo starts in a program's place.
pub fn record(args: Vec<String>) -> Result<(), String> {
    let [dir, argv @ ..] = args.as_slice() else {
        return Err("test-record needs a folder and a program".into());
    };
    if argv.is_empty() {
        return Err("test-record needs a program".into());
    }
    let dir = Path::new(dir);
    let inherited = std::fs::read_to_string(dir.join(INHERITED)).map_err(|e| e.to_string())?;
    let inherited: BTreeSet<&str> = inherited.lines().collect();
    let mut env = BTreeMap::new();
    for (name, value) in std::env::vars_os() {
        if inherited.contains(variable_hash(&name, &value).as_str()) {
            continue;
        }
        match (name.into_string(), value.into_string()) {
            (Ok(name), Ok(value)) => env.insert(name, value),
            (name, _) => return Err(format!("the variable {name:?} is not UTF-8")),
        };
    }
    let program = Program {
        argv: argv.to_vec(),
        cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        env,
    };
    let text = serde_json::to_string(&program).map_err(|e| e.to_string())?;
    let name = blake3::hash(argv.join("\0").as_bytes()).to_hex();
    std::fs::write(dir.join(format!("{name}.json")), text).map_err(|e| e.to_string())
}

/// The test programs in `cargo test --no-run --message-format=json…`'s output.
fn built_programs(messages: &str) -> BTreeSet<PathBuf> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["profile"]["test"] == true)
        .filter_map(|m| m["executable"].as_str().map(PathBuf::from))
        .collect()
}

/// Longest first by the last run's times, and before them the programs with no time yet, so that
/// a long program does not start last and run on alone.
fn longest_first(programs: &mut [Program], times: &BTreeMap<String, u64>) {
    programs.sort_by_key(|p| {
        let key = p.key();
        let time = times.get(&key).copied().unwrap_or(u64::MAX);
        (std::cmp::Reverse(time), key)
    });
}

/// Calls `run` on every item, `jobs` at a time, starting them in order.
fn run_all<T: Sync>(items: &[T], jobs: usize, run: impl Fn(usize, &T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(items.len()) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(index) else { break };
                run(index, item);
            });
        }
    });
}

/// Runs one program to its end with its output in `log`, then prints the output in one piece.
fn run_program(program: &Program, log: &Path, print: &Mutex<()>) -> Result<bool, String> {
    let out = std::fs::File::create(log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let status = Command::new(program.path())
        .args(&program.argv[1..])
        .current_dir(&program.cwd)
        .envs(&program.env)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .status()
        .map_err(|e| format!("could not start {}: {e}", program.path().display()))?;
    let output = std::fs::read(log).unwrap_or_default();
    let _ = std::fs::remove_file(log);
    let _printing = print.lock();
    println!(
        "     Running {} ({})\n{}",
        program.key(),
        program.path().display(),
        String::from_utf8_lossy(&output)
    );
    if !status.success() {
        println!("test-jobs: {} failed ({status})", program.key());
    }
    Ok(status.success())
}

/// The host's target triple, whose runner cargo reads.
fn host() -> Result<String, String> {
    let out = Command::new("rustc")
        .arg("-vV")
        .output()
        .map_err(|e| format!("rustc: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_string))
        .ok_or_else(|| "rustc -vV names no host".to_string())
}

/// Runs what `cargo test <packages>` would, `jobs` programs at a time.
pub fn run(root: &Path, target: &Path, args: Vec<String>) -> Result<(), String> {
    let Some((jobs, packages)) = args.split_first() else {
        return Err(format!("usage: {USAGE}"));
    };
    let jobs = parse_jobs(jobs)?;
    // Before the build, which may replace this program's file.
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let cargo_test = || {
        let mut command = Command::new(&cargo);
        command.current_dir(root).arg("test").args(packages);
        command
    };

    // Everything `cargo test` builds, examples too, and the programs it would run.
    let built = cargo_test()
        .args(["--no-run", "--message-format=json-render-diagnostics"])
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cargo test --no-run: {e}"))?;
    if !built.status.success() {
        return Err("the tests did not build".into());
    }
    let built = built_programs(&String::from_utf8_lossy(&built.stdout));

    let work = target.join(WORK);
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let inherited: Vec<String> = std::env::vars_os()
        .map(|(name, value)| variable_hash(&name, &value))
        .collect();
    std::fs::write(work.join(INHERITED), inherited.join("\n")).map_err(|e| e.to_string())?;
    let runner = serde_json::to_string(&[
        exe.to_string_lossy().as_ref(),
        "test-record",
        work.to_string_lossy().as_ref(),
    ])
    .map_err(|e| e.to_string())?;
    let recorded = cargo_test()
        .args(["--tests", "--config"])
        .arg(format!("target.{}.runner={runner}", host()?))
        .output()
        .map_err(|e| format!("cargo test: {e}"))?;
    if !recorded.status.success() {
        let why = String::from_utf8_lossy(&recorded.stderr);
        return Err(format!("cargo could not list the test programs:\n{why}"));
    }
    let mut programs = Vec::new();
    for entry in std::fs::read_dir(&work).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            programs.push(serde_json::from_str::<Program>(&text).map_err(|e| e.to_string())?);
        }
    }
    let listed: BTreeSet<PathBuf> = programs.iter().map(Program::path).collect();
    if listed != built {
        let differ: Vec<_> = listed.symmetric_difference(&built).collect();
        return Err(format!(
            "the programs to run are not the ones cargo test built: {differ:?}"
        ));
    }

    let times_path = target.join(TIMES);
    let mut times: BTreeMap<String, u64> = std::fs::read_to_string(&times_path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    longest_first(&mut programs, &times);
    println!("test-jobs: {} programs, {jobs} at once", programs.len());
    let print = Mutex::new(());
    let results = Mutex::new(Vec::new());
    run_all(&programs, jobs, |index, program| {
        let started = Instant::now();
        let result = run_program(program, &work.join(format!("{index}.log")), &print);
        let ms = started.elapsed().as_millis() as u64;
        results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((program.key(), ms, result));
    });
    let results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut failed = Vec::new();
    for (key, ms, result) in results {
        match result {
            Ok(true) => {
                times.insert(key, ms);
            }
            Ok(false) => failed.push(key),
            Err(err) => failed.push(err),
        }
    }
    if let Ok(text) = serde_json::to_string_pretty(&times) {
        let _ = std::fs::write(&times_path, text);
    }
    let _ = std::fs::remove_dir_all(&work);
    if !failed.is_empty() {
        return Err(format!("{} failed: {}", failed.len(), failed.join(", ")));
    }
    let doc = cargo_test()
        .arg("--doc")
        .status()
        .map_err(|e| format!("cargo test --doc: {e}"))?;
    if !doc.success() {
        return Err("the doc tests failed".into());
    }
    Ok(())
}

/// A number of programs to run at once: 1 or more.
pub fn parse_jobs(text: &str) -> Result<usize, String> {
    match text.parse::<usize>() {
        Ok(jobs) if jobs > 0 => Ok(jobs),
        _ => Err(format!(
            "{text} is not a number of test programs to run at once"
        )),
    }
}

/// The arguments of the `xtask` command that runs a pipeline's cargo step with `jobs` programs
/// at once, when the step is `cargo test` with nothing but packages chosen; any other step runs
/// as it is written.
pub fn step_args(cargo_args: &[String], jobs: usize) -> Option<Vec<String>> {
    let (first, packages) = cargo_args.split_first()?;
    let only_packages = packages
        .chunks(2)
        .all(|pair| matches!(pair, [flag, _] if flag == "-p"));
    if first != "test" || !only_packages {
        return None;
    }
    let mut args = vec!["test-jobs".to_string(), jobs.to_string()];
    args.extend(packages.iter().cloned());
    Some(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(cwd: &str, name: &str) -> Program {
        Program {
            argv: vec![format!("/t/debug/deps/{name}")],
            cwd: cwd.into(),
            env: BTreeMap::new(),
        }
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn only_a_whole_cargo_test_step_runs_side_by_side() {
        assert_eq!(
            step_args(&strings(&["test"]), 4),
            Some(strings(&["test-jobs", "4"]))
        );
        assert_eq!(
            step_args(&strings(&["test", "-p", "a", "-p", "b"]), 2),
            Some(strings(&["test-jobs", "2", "-p", "a", "-p", "b"]))
        );
        for other in [
            &["clippy", "--workspace"][..],
            &["test", "--release"],
            &["test", "-p", "a", "--test", "b"],
            &["test", "-p", "a", "--", "--ignored"],
            &["test", "-p"],
        ] {
            assert_eq!(step_args(&strings(other), 4), None, "{other:?}");
        }
    }

    #[test]
    fn the_number_of_programs_is_one_or_more() {
        assert_eq!(parse_jobs("4"), Ok(4));
        assert!(parse_jobs("0").is_err());
        assert!(parse_jobs("-p").is_err());
    }

    #[test]
    fn a_programs_name_survives_a_rebuild() {
        let a = program("/e/crates/euc_x", "gpu-0123456789abcdef");
        let b = program("/e/crates/euc_x", "gpu-fedcba9876543210");
        assert_eq!(a.key(), "euc_x/gpu");
        assert_eq!(a.key(), b.key());
        assert_ne!(
            a.key(),
            program("/e/crates/euc_y", "gpu-0123456789abcdef").key()
        );
    }

    #[test]
    fn unknown_programs_then_the_longest_start_first() {
        let mut programs = vec![
            program("/e/x", "short"),
            program("/e/x", "long"),
            program("/e/x", "new"),
        ];
        let times = BTreeMap::from([("x/short".to_string(), 5), ("x/long".to_string(), 900)]);
        longest_first(&mut programs, &times);
        let keys: Vec<_> = programs.iter().map(Program::key).collect();
        assert_eq!(keys, ["x/new", "x/long", "x/short"]);
    }

    #[test]
    fn every_program_runs_once_and_no_more_than_the_limit_at_a_time() {
        let items: Vec<usize> = (0..40).collect();
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let seen = Mutex::new(Vec::new());
        run_all(&items, 3, |_, item| {
            most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::yield_now();
            seen.lock().unwrap().push(*item);
            now.fetch_sub(1, Ordering::SeqCst);
        });
        let mut seen = seen.into_inner().unwrap();
        seen.sort();
        assert_eq!(seen, items);
        assert!(most.into_inner() <= 3);
    }

    #[test]
    fn only_test_programs_are_read_from_cargos_messages() {
        let messages = r#"{"reason":"compiler-artifact","profile":{"test":true},"executable":"/t/a"}
{"reason":"compiler-artifact","profile":{"test":false},"executable":"/t/example"}
{"reason":"compiler-artifact","profile":{"test":true},"executable":null}
{"reason":"build-finished","success":true}"#;
        assert_eq!(built_programs(messages), BTreeSet::from(["/t/a".into()]));
    }
}
