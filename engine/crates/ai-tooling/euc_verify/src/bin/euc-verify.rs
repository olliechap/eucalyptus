//! `euc-verify`: select and run gates, list findings, rerun one, and check budgets and goldens.
//! `euc-verify help` lists the commands. CI and build-system exec it with `--trigger` and
//! `--changed-file`; its exit code is the verdict.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use euc_verify::finding::FindingStatus;
use euc_verify::suite::changed_paths;
use euc_verify::{
    Artefact, BuildRef, ChangedPath, Comparator, FindingStore, FsGoldenStore, GateRegistry,
    GateReport, GateRunner, GoldenKey, GoldenStore, Image, ImpactHints, Principal, TestSuite,
    Trigger, Verdict, VerifyError, VerifySettings,
};

const USAGE: &str = "usage: euc-verify <command> [options]

commands:
  suite   --trigger T [--base REV] [--changed-file PATH]... [--hint PATH]... [--all]
          print the gates a change must pass, with the reason for each, as JSON
  run     the same options; run the suite, write the report and exit 1 if it fails
  findings [--open]   list findings, newest last
  repro ID            rerun the command finding ID carries (exit 1 if it fails again)
  golden proposals            list golden proposals and where they stand
  golden propose KEY --image PNG --task T [--by NAME]
          store PNG as a proposal for KEY on task T; the golden changes only when a person
          approves it in the studio after marking T done
  golden compare KEY --image PNG
          compare PNG with KEY's approved golden (exit 1 when it fails); writes the heatmap
          beside PNG
          KEY is --test T --variant V --platform P [--gpu CLASS] --config C
  golden check-shots --gate G --dir DIR
          compare the screenshots in DIR with gate G's goldens on this machine's platform and
          GPU class (exit 1 when one differs, has no golden or was not taken)
  golden propose-shots --gate G --dir DIR --task T [--by NAME]
          propose every screenshot in DIR that has no golden or differs from it, on task T
  flip A B [--hardware]
          compare two PNGs, or two folders of PNGs by name, with the image compare goldens
          use; exit 1 when one is past verify.golden's limits. For checking that a runner
          class renders the same twice before goldens are pinned to it. --hardware uses the
          hardware adapter limits (verify.golden.hardware_image_*), for the web smoke's golden
          on a GPU (VER-43)
  budgets-sync [--check | --write] [--runner-class C]
          compare verify/baselines/C (default reference) with every landed module's
          Performance budgets table; --write brings the files in line, keeping samples
  instr [--repeat N] [--out FILE] [--bench PACKAGE:TEST:NAME]...
          the instruction-count report (VER-16): build each bench in release and run it
          alone under valgrind's callgrind N times (default 1), printing the instructions per
          measured unit; exit 1 when a bench fails or, with N > 1, its runs differ by more
          than 1%. Without --bench, the covered hot-path benches. A report, not a gate; with
          no valgrind on the host it says n/a and exits 0
  schema  print the gate report's JSON Schema
  help    this text

options:
  --root DIR   the project root (default: found from the current folder)
  --trigger T  self-check, pre-merge, merge-queue, nightly, weekly or release
  --base REV   measure the change from this git revision, and judge it with the gate files
               as they are there
  --changed-file PATH   a changed path, relative to the project root (repeatable); without
               any, the change is read from git
  --all        every gate at the trigger, over the whole workspace
  --only GATE  just this gate (repeatable), whatever the change: for rerunning a few by hand
  --except GATE  leave this gate out of the suite (repeatable): for a pipeline that runs a
               long gate in a step of its own (VER-48)";

#[derive(Default)]
struct Args {
    command: String,
    root: Option<PathBuf>,
    trigger: Option<Trigger>,
    base: Option<String>,
    changed: Vec<String>,
    hints: Vec<String>,
    all: bool,
    only: Vec<String>,
    /// `--except`: gates left out of whatever the other options select (VER-48).
    except: Vec<String>,
    /// `flip --hardware`: the hardware adapter limits (VER-43).
    hardware: bool,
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
            "--only" => args.only.push(value("--only")?),
            "--except" => args.except.push(value("--except")?),
            "--hardware" => args.hardware = true,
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
    let (mut suite, registry) = select(args, root)?;
    for id in &args.except {
        registry.get(&euc_verify::GateId::new(id.as_str()))?;
    }
    if !args.except.is_empty() {
        // Gates another step runs (VER-48): left out of this one's suite and report.
        let kept = |id: &euc_verify::GateId| !args.except.iter().any(|e| e == id.as_str());
        suite.gates.retain(kept);
        suite.reason.retain(|(id, _)| kept(id));
    }
    Ok((suite, registry))
}

fn select(args: &Args, root: &Path) -> Result<(TestSuite, GateRegistry), VerifyError> {
    let trigger = args.trigger.unwrap_or(Trigger::SelfCheck);
    let registry = match &args.base {
        Some(base) => GateRegistry::load_with_base(root, base)?,
        None => GateRegistry::load(root)?,
    };
    if !args.only.is_empty() {
        // Named gates, whatever the change: for a person rerunning a few gates. Their report
        // lists only those gates, so it never stands for the change's whole suite.
        let mut suite = TestSuite::all(trigger, &registry);
        for id in &args.only {
            let id = euc_verify::GateId::new(id.as_str());
            registry.get(&id)?;
            if !suite.gates.contains(&id) {
                return Err(VerifyError::tool(
                    "euc-verify",
                    format!("gate {id} does not run at {}", trigger.as_str()),
                ));
            }
        }
        suite
            .gates
            .retain(|id| args.only.iter().any(|only| only == id.as_str()));
        suite
            .reason
            .retain(|(id, _)| args.only.iter().any(|only| only == id.as_str()));
        return Ok((suite, registry));
    }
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

/// `instr`: the instruction-count report (VER-16).
fn instr_command(args: &Args, root: &Path) -> Result<ExitCode, VerifyError> {
    use euc_verify::instr::{self, InstrBench};
    let mut benches = Vec::new();
    let mut repeat = 1;
    let mut out = None;
    let mut rest = args.rest.iter();
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().unwrap_or_default();
        match arg.as_str() {
            "--bench" => {
                let spec = value();
                let Some(bench) = InstrBench::parse(&spec) else {
                    eprintln!("--bench wants PACKAGE:TEST:NAME, not {spec:?}");
                    return Ok(ExitCode::from(2));
                };
                benches.push(bench);
            }
            "--repeat" => match value().parse::<usize>() {
                Ok(n) if n > 0 => repeat = n,
                _ => {
                    eprintln!("--repeat wants a whole number above 0");
                    return Ok(ExitCode::from(2));
                }
            },
            "--out" => out = Some(PathBuf::from(value())),
            other => {
                eprintln!("instr does not take {other}\n{USAGE}");
                return Ok(ExitCode::from(2));
            }
        }
    }
    if benches.is_empty() {
        benches = instr::covered();
    }
    let report = instr::run(root, &benches, repeat, out.as_deref(), |line| {
        eprintln!("{line}");
    })?;
    match &report.valgrind {
        Some(v) => println!(
            "instructions counted by callgrind ({v}) inside each bench's measured units, \
             warm-up left out; compare with counts from the same valgrind version"
        ),
        None => println!(
            "valgrind is not installed: no instruction counts on this host (they need Linux \
             with valgrind; see VER-16)"
        ),
    }
    for result in &report.results {
        println!("{}", result.line(report.valgrind.as_deref()));
    }
    if report.passed() {
        Ok(ExitCode::SUCCESS)
    } else {
        println!(
            "failed: a bench did not run, or its runs differ by more than {}%",
            instr::REPEAT_TOLERANCE_PCT
        );
        Ok(ExitCode::FAILURE)
    }
}

fn run(args: Args) -> Result<ExitCode, VerifyError> {
    let root = args.root.clone().unwrap_or_else(find_root);
    // Absolute, so crate paths, findings and report paths line up whatever `--root` was given.
    let root = euc_verify::graph::absolute(&root);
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
            let runner = GateRunner::new(&root, registry, settings)
                .with_findings(store)
                .with_board(euc_agents::TaskStore::for_project(&root));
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
                root.join(euc_verify::runner::RUNS_DIR)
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
            let outcome = euc_verify::repro::repro(&root, &store, id)?;
            if outcome.reproduced() {
                println!("{id} reproduced: the command failed again");
                Ok(ExitCode::FAILURE)
            } else {
                println!("{id} did not reproduce: the command passed");
                Ok(ExitCode::SUCCESS)
            }
        }
        "golden" => golden(&args, &root),
        "flip" => flip_command(&args, &root),
        "budgets-sync" => {
            let write = args.rest.iter().any(|arg| arg == "--write");
            let class = option(&args.rest, "--runner-class")
                .unwrap_or(euc_verify::perf::REFERENCE_CLASS)
                .to_string();
            let settings = VerifySettings::load(&root);
            let rows = euc_verify::budgets::landed_rows(&root)?;
            let report = euc_verify::budgets::budgets_sync(
                &root,
                &rows,
                &class,
                settings.perf_tolerance_pct,
                write,
            )?;
            for path in &report.written {
                println!("wrote {path}");
            }
            for problem in &report.problems {
                println!("{problem}");
            }
            for note in report.limit_notes.iter().chain(&report.target_notes) {
                println!("note: {note}");
            }
            println!(
                "{} budget rows enforced by baselines in {}/{class}, {} measured another way \
                 or not a single number",
                report.enforced,
                euc_verify::perf::BASELINES_DIR,
                report.unenforced.len()
            );
            if report.problems.is_empty() {
                Ok(ExitCode::SUCCESS)
            } else {
                println!("run `cargo run -p xtask -- budgets-sync --write`; verify/baselines is a protected path qa-lead approves");
                Ok(ExitCode::FAILURE)
            }
        }
        "instr" => instr_command(&args, &root),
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

/// The value after `--name` in the command's own arguments.
fn option<'a>(rest: &'a [String], name: &str) -> Option<&'a str> {
    rest.iter()
        .position(|arg| arg == name)
        .and_then(|i| rest.get(i + 1))
        .map(String::as_str)
}

fn golden(args: &Args, root: &Path) -> Result<ExitCode, VerifyError> {
    use euc_verify::golden::NoTasksDone;
    let rest = &args.rest;
    let settings = VerifySettings::load(root);
    // The command line never approves, so it needs no task board.
    let store = FsGoldenStore::new(root, NoTasksDone).with_settings(settings);
    let key = || -> Result<GoldenKey, VerifyError> {
        let need = |name: &str| {
            option(rest, name)
                .map(str::to_string)
                .ok_or_else(|| VerifyError::Golden(format!("{name} is required")))
        };
        let key = GoldenKey {
            test: need("--test")?,
            variant: need("--variant")?,
            platform: need("--platform")?,
            gpu_class: option(rest, "--gpu").map(str::to_string),
            build_config: need("--config")?,
        };
        key.validate()?;
        Ok(key)
    };
    let image = || -> Result<(PathBuf, Image), VerifyError> {
        let path = PathBuf::from(
            option(rest, "--image")
                .ok_or_else(|| VerifyError::Golden("--image is required".into()))?,
        );
        let image = Image::load_png(&path)?;
        Ok((path, image))
    };
    match rest.first().map(String::as_str) {
        Some("proposals") => {
            for proposal in store.proposals()? {
                println!(
                    "{} {} task {} by {} {:?}",
                    proposal.id,
                    proposal.key.label(),
                    proposal.task,
                    proposal.proposed_by.name(),
                    proposal.status
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Some("propose") => {
            let key = key()?;
            let (_, image) = image()?;
            let task = option(rest, "--task")
                .ok_or_else(|| VerifyError::Golden("--task is required".into()))?;
            let by = Principal::Agent(option(rest, "--by").unwrap_or("euc-verify").to_string());
            let id = store.propose(&key, &Artefact::Image(image), &by, task)?;
            println!(
                "{id}: proposed for {} on task {task}; {}",
                key.label(),
                store.proposal_dir(&id)?.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        Some("compare") => {
            let key = key()?;
            let (path, image) = image()?;
            let actual = Artefact::Image(image);
            let comparison =
                store.compare(&key, &actual, &Comparator::image(&settings, Vec::new()))?;
            if let Some(heatmap) = &comparison.heatmap {
                let out = path.with_extension("heatmap.png");
                heatmap.save_png(&out)?;
                println!("heatmap: {}", out.display());
            }
            println!(
                "{}: {}",
                if comparison.passed {
                    "passed"
                } else {
                    "failed"
                },
                comparison.detail
            );
            Ok(if comparison.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Some(command @ ("check-shots" | "propose-shots")) => {
            let gate_id = option(rest, "--gate")
                .ok_or_else(|| VerifyError::Golden("--gate is required".into()))?;
            let dir = PathBuf::from(
                option(rest, "--dir")
                    .ok_or_else(|| VerifyError::Golden("--dir is required".into()))?,
            );
            let registry = GateRegistry::load(root)?;
            let gate = registry.get(&euc_verify::GateId::new(gate_id))?;
            let shots = gate.shots.as_ref().ok_or_else(|| {
                VerifyError::Golden(format!("gate {gate_id} compares no screenshots"))
            })?;
            let gpu = euc_verify::shots::machine_gpu_class().ok_or_else(|| {
                VerifyError::Golden(format!(
                    "no GPU adapter names this machine's GPU class; set {}",
                    euc_verify::golden::GPU_CLASS_ENV
                ))
            })?;
            let comparator = euc_verify::shots::shot_comparator(&settings, gate);
            let evidence = dir.join("compare");
            let report = euc_verify::shots::compare_shots(
                &store,
                shots,
                &dir,
                &gpu,
                &comparator,
                Some(&evidence),
            )?;
            for result in &report.results {
                println!(
                    "{} {}: {}",
                    if result.comparison.passed {
                        "match"
                    } else if result.comparison.golden.is_none() {
                        "new  "
                    } else {
                        "DIFF "
                    },
                    result.name,
                    result.comparison.detail
                );
            }
            println!("{}", report.summary());
            if command == "check-shots" {
                return Ok(if report.passed() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                });
            }
            let task = option(rest, "--task")
                .ok_or_else(|| VerifyError::Golden("--task is required".into()))?;
            let by = Principal::Agent(option(rest, "--by").unwrap_or("euc-verify").to_string());
            let proposed = euc_verify::shots::propose_shots(&store, &report, shots, &by, task)?;
            for (name, id) in &proposed {
                println!("{id}: proposed {name} on task {task}");
            }
            println!(
                "{} proposals in {}; a person approves them once task {task} is done",
                proposed.len(),
                store.proposals_dir().display()
            );
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprintln!(
                "golden needs proposals, propose, compare, check-shots or propose-shots\n{USAGE}"
            );
            Ok(ExitCode::from(2))
        }
    }
}

/// `flip A B`: two PNGs, or the PNGs two folders share by name.
fn flip_command(args: &Args, root: &Path) -> Result<ExitCode, VerifyError> {
    let [a, b] = args.rest.as_slice() else {
        eprintln!("flip needs two PNGs or two folders\n{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let (a, b) = (PathBuf::from(a), PathBuf::from(b));
    let pairs: Vec<(String, PathBuf, PathBuf)> = if a.is_dir() {
        let mut names: Vec<String> = std::fs::read_dir(&a)
            .map_err(|err| VerifyError::io(&a, err))?
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".png") && b.join(name).is_file())
            .collect();
        names.sort();
        names
            .into_iter()
            .map(|name| (name.clone(), a.join(&name), b.join(&name)))
            .collect()
    } else {
        vec![(a.display().to_string(), a.clone(), b.clone())]
    };
    if pairs.is_empty() {
        eprintln!("no PNGs in both folders");
        return Ok(ExitCode::FAILURE);
    }
    let settings = VerifySettings::load(root);
    let (mean_max, p99_max) = if args.hardware {
        (
            settings.hardware_image_mean_max,
            settings.hardware_image_p99_max,
        )
    } else {
        (settings.image_mean_max, settings.image_p99_max)
    };
    let mut failed = 0;
    for (name, a, b) in &pairs {
        let result = euc_verify::flip(
            &Image::load_png(a)?,
            &Image::load_png(b)?,
            euc_verify::image::DEFAULT_PPD,
            &[],
        )?;
        let passed = f64::from(result.mean) <= mean_max && f64::from(result.p99) <= p99_max;
        if !passed {
            failed += 1;
        }
        println!(
            "{} {name}: mean {:.4}, p99 {:.4}, max {:.4}",
            if passed { "within" } else { "PAST  " },
            result.mean,
            result.p99,
            result.max
        );
    }
    println!(
        "{} of {} within mean {} and p99 {}",
        pairs.len() - failed,
        pairs.len(),
        mean_max,
        p99_max
    );
    Ok(if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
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
            eprintln!("euc-verify: {err}");
            ExitCode::FAILURE
        }
    }
}
