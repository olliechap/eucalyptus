//! `mer-verify`: select and run gates, list findings, rerun one, and check budgets and goldens.
//! `mer-verify help` lists the commands. CI and build-system exec it with `--trigger` and
//! `--changed-file`; its exit code is the verdict.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use mer_verify::finding::FindingStatus;
use mer_verify::suite::changed_paths;
use mer_verify::{
    BuildRef, ChangedPath, FindingStore, GateRegistry, GateReport, GateRunner, ImpactHints,
    TestSuite, Trigger, Verdict, VerifyError, VerifySettings,
};

const USAGE: &str = "usage: mer-verify <command> [options]

commands:
  suite   --trigger T [--base REV] [--changed-file PATH]... [--hint PATH]... [--all]
          print the gates a change must pass, with the reason for each, as JSON
  run     the same options; run the suite, write the report and exit 1 if it fails
  findings [--open]   list findings, newest last
  repro ID            rerun the command finding ID carries (exit 1 if it fails again)
  schema  print the gate report's JSON Schema
  help    this text

options:
  --root DIR   the project root (default: found from the current folder)
  --trigger T  self-check, pre-merge, merge-queue, nightly, weekly or release
  --base REV   measure the change from this git revision, and judge it with the gate files
               as they are there
  --changed-file PATH   a changed path, relative to the project root (repeatable); without
               any, the change is read from git
  --all        every gate at the trigger, over the whole workspace";

#[derive(Default)]
struct Args {
    command: String,
    root: Option<PathBuf>,
    trigger: Option<Trigger>,
    base: Option<String>,
    changed: Vec<String>,
    hints: Vec<String>,
    all: bool,
    rest: Vec<String>,
}

fn parse(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        command: it.next().unwrap_or_else(|| "help".into()),
        ..Args::default()
    };
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--root" => args.root = Some(PathBuf::from(value("--root")?)),
            "--trigger" => {
                let name = value("--trigger")?;
                args.trigger =
                    Some(Trigger::parse(&name).ok_or(format!("unknown trigger {name}"))?);
            }
            "--base" => args.base = Some(value("--base")?),
            "--changed-file" => args.changed.push(value("--changed-file")?),
            "--hint" => args.hints.push(value("--hint")?),
            "--all" => args.all = true,
            _ => args.rest.push(arg),
        }
    }
    Ok(args)
}

/// The nearest folder at or above the current one that holds `engine/Cargo.toml`.
fn find_root() -> PathBuf {
    let start = std::env::current_dir().unwrap_or_default();
    start
        .ancestors()
        .find(|dir| dir.join("engine/Cargo.toml").is_file() && dir.join("docs").is_dir())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../.."))
}

fn suite(args: &Args, root: &Path) -> Result<(TestSuite, GateRegistry), VerifyError> {
    let trigger = args.trigger.unwrap_or(Trigger::SelfCheck);
    let registry = match &args.base {
        Some(base) => GateRegistry::load_with_base(root, base)?,
        None => GateRegistry::load(root)?,
    };
    if args.all {
        return Ok((TestSuite::all(trigger, &registry), registry));
    }
    let changed: Vec<ChangedPath> = if args.changed.is_empty() {
        changed_paths(root, args.base.as_deref().unwrap_or("HEAD"))?
    } else {
        args.changed
            .iter()
            .map(|path| {
                if root.join(path).exists() {
                    ChangedPath::modified(path.as_str())
                } else {
                    ChangedPath::deleted(path.as_str())
                }
            })
            .collect()
    };
    let hints = ImpactHints {
        paths: args.hints.clone(),
        tests: Vec::new(),
    };
    let mut suite = TestSuite::impacted(&changed, &hints, trigger, &registry);
    if let Some(change) = &mut suite.change {
        change.base = args.base.clone();
    }
    Ok((suite, registry))
}

fn run(args: Args) -> Result<ExitCode, VerifyError> {
    let root = args.root.clone().unwrap_or_else(find_root);
    match args.command.as_str() {
        "suite" => {
            let (suite, _) = suite(&args, &root)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&suite).unwrap_or_default()
            );
            Ok(ExitCode::SUCCESS)
        }
        "run" => {
            let (suite, registry) = suite(&args, &root)?;
            let settings = VerifySettings::load(&root);
            let store = FindingStore::for_project(&root, settings.finding_log_lines)?;
            let runner = GateRunner::new(&root, registry, settings).with_findings(store);
            let report = runner.run(&suite, &BuildRef::current(&root))?;
            for result in &report.results {
                println!(
                    "{:<32} {:?} {}",
                    result.gate.as_str(),
                    result.outcome,
                    result.detail
                );
                for id in &result.findings {
                    println!("    finding {id}: cargo run -p xtask -- repro {id}");
                }
            }
            println!(
                "{} {}: {}",
                report.run_id,
                match report.verdict {
                    Verdict::Pass => "passed",
                    Verdict::Fail => "failed",
                },
                root.join(mer_verify::runner::RUNS_DIR)
                    .join(&report.run_id)
                    .join("report.json")
                    .display()
            );
            Ok(if report.verdict == Verdict::Pass {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        "findings" => {
            let store = FindingStore::for_project(&root, 200)?;
            let open_only = args.rest.iter().any(|arg| arg == "--open");
            for finding in store.list()? {
                if open_only && finding.status != FindingStatus::Open {
                    continue;
                }
                println!(
                    "{} {:?} {:?} x{} {}",
                    finding.id,
                    finding.severity,
                    finding.kind,
                    finding.occurrences,
                    finding.message
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        "repro" => {
            let Some(id) = args.rest.first() else {
                eprintln!("repro needs a finding id\n{USAGE}");
                return Ok(ExitCode::from(2));
            };
            let store = FindingStore::for_project(&root, 200)?;
            if let Some(finding) = store.get(id)? {
                println!("{}: {}", finding.id, finding.message);
                if let Some(repro) = &finding.repro {
                    println!("rerunning: {}", repro.rerun.join(" "));
                }
            }
            let outcome = mer_verify::repro::repro(&root, &store, id)?;
            if outcome.reproduced() {
                println!("{id} reproduced: the command failed again");
                Ok(ExitCode::FAILURE)
            } else {
                println!("{id} did not reproduce: the command passed");
                Ok(ExitCode::SUCCESS)
            }
        }
        "schema" => {
            println!(
                "{}",
                serde_json::to_string_pretty(&GateReport::json_schema()).unwrap_or_default()
            );
            Ok(ExitCode::SUCCESS)
        }
        "help" | "-h" | "--help" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => {
            eprintln!("unknown command {other}\n{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("mer-verify: {err}");
            ExitCode::FAILURE
        }
    }
}
