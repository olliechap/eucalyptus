mod determinism;
mod filing;
mod layers;
mod plan;
mod provenance;
mod server;
mod sides;

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("check-deps") => check_deps(),
        Some("check-server") => check_server(),
        Some("check-settings") => check_settings(args.next()),
        Some("ci") => ci(),
        Some("determinism") => check_determinism(),
        Some("check-plan") => check_plan(),
        Some("plan") => show_plan(args.collect()),
        Some("package") => package(args.collect()),
        Some("provenance") => verify_provenance(args.collect()),
        Some("repro") => verify(&["repro"], args.collect()),
        Some("budgets-sync") => verify(&["budgets-sync"], args.collect()),
        _ => {
            eprintln!("Usage: cargo run -p xtask -- check-deps");
            eprintln!("       cargo run -p xtask -- check-server");
            eprintln!("       cargo run -p xtask -- check-settings [module]");
            eprintln!("       cargo run -p xtask -- ci");
            eprintln!("       cargo run -p xtask -- determinism");
            eprintln!("       cargo run -p xtask -- check-plan");
            eprintln!("       cargo run -p xtask -- plan [--ready | --json | --file <ID>]");
            eprintln!("       cargo run -p xtask -- provenance verify <range>");
            eprintln!("       cargo run -p xtask -- package --game <crate> --out <dir> --key <file> [options]");
            eprintln!("       cargo run -p xtask -- repro <finding id>");
            eprintln!("       cargo run -p xtask -- budgets-sync [--check | --write]");
            std::process::exit(2);
        }
    }
}

fn check_deps() {
    let root = workspace_root();
    let checks = [
        ("layer check", layers::check_layers(&root)),
        ("side check", sides::check_sides(&root)),
    ];
    let mut failed = false;
    for (name, result) in checks {
        match result {
            Ok(()) => println!("{name} ok"),
            Err(err) => {
                eprintln!("{err}");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}

/// Fails when a shared or server crate links window, GPU, audio-device or gamepad code, or a
/// client or tool crate (README §7.1 rule 5).
fn check_server() {
    match server::check_server(&workspace_root()) {
        Ok(checked) => println!(
            "server check ok: {checked} shared and server crates link no presentation code"
        ),
        Err(err) => {
            eprintln!("{err}");
            eprintln!("server check failed: shared and server crates must build without presentation code");
            std::process::exit(1);
        }
    }
}

/// Runs the headless world twice in lockstep and fails when the runs differ, naming the first
/// divergent tick; then checks the deliberately non-deterministic fixture is caught (VER-01).
fn check_determinism() {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    match determinism::run(&cargo, &workspace_root()) {
        Ok(verdict) => println!("{verdict}"),
        Err(err) => {
            eprintln!("{err}");
            eprintln!("ci: determinism failed");
            std::process::exit(1);
        }
    }
}

/// Runs the engine workflow's checks in its order and stops at the first that fails, so a
/// change can be checked on this machine when CI cannot run. cargo-deny runs when it is
/// installed; without it the licence and source check is skipped and says so.
fn ci() {
    let steps: [(&str, &[&str]); 3] = [
        ("format", &["fmt", "--all", "--", "--check"]),
        (
            "clippy",
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        ),
        ("test", &["test"]),
    ];
    for (name, args) in steps {
        println!("== {name}");
        if !cargo(args) {
            eprintln!("ci: {name} failed");
            std::process::exit(1);
        }
    }
    println!("== determinism");
    check_determinism();
    println!("== layer check");
    check_deps();
    println!("== server check");
    check_server();
    println!("== settings check");
    check_settings(None);
    println!("== build plan check");
    check_plan();
    println!("== cargo deny");
    if cargo_quiet(&["deny", "--version"]) {
        if !cargo(&["deny", "check", "licenses", "sources"]) {
            eprintln!("ci: cargo deny failed");
            std::process::exit(1);
        }
    } else {
        println!("cargo-deny is not installed, so licences and sources were not checked");
        println!("(cargo install cargo-deny --locked)");
    }
    println!("ci ok");
}

/// Runs cargo with these arguments in the workspace and says whether it succeeded.
fn cargo(args: &[&str]) -> bool {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    std::process::Command::new(cargo)
        .args(args)
        .current_dir(workspace_root())
        .status()
        .is_ok_and(|status| status.success())
}

fn cargo_quiet(args: &[&str]) -> bool {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    std::process::Command::new(cargo)
        .args(args)
        .current_dir(workspace_root())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Checks every module's settings file, the rules between them, any saved values and the
/// new-game questions file. With a module name, prints only that module's problems.
fn check_settings(module: Option<String>) {
    let project = workspace_root().join("..");
    let problems = match euc_knowledge::settings::check_project(&project) {
        Ok(problems) => problems,
        Err(err) => {
            eprintln!("could not read the settings: {err}");
            std::process::exit(1);
        }
    };
    let problems: Vec<_> = problems
        .into_iter()
        .filter(|problem| module.as_ref().is_none_or(|name| &problem.module == name))
        .collect();
    for problem in &problems {
        eprintln!("{problem}");
    }
    let catalogue = euc_knowledge::settings::load_catalogue(&project)
        .map(|loaded| loaded.catalogue)
        .unwrap_or_default();
    let live = catalogue.settings().filter(|(_, s)| s.live).count();
    let rules = catalogue.rules().count();
    let answer_sets = euc_knowledge::new_game::NewGame::load(&project)
        .map(|game| euc_knowledge::new_game::combinations(&game.data).len())
        .unwrap_or(0);
    if problems.is_empty() {
        println!(
            "settings check ok: {} settings in {} modules, {live} live, {rules} rules, {answer_sets} new-game answer sets",
            catalogue.len(),
            catalogue.modules().len()
        );
    } else {
        eprintln!("{} settings problems", problems.len());
        std::process::exit(1);
    }
}

/// Reads the work packages in `docs/game-engine/build/` and exits non-zero on any problem.
fn check_plan() {
    let packages = load_plan();
    let problems = plan::check(&packages);
    if problems.is_empty() {
        println!("build plan ok: {} work packages", packages.len());
    } else {
        for problem in &problems {
            eprintln!("{problem}");
        }
        eprintln!("{} build plan problems", problems.len());
        std::process::exit(1);
    }
}

/// Prints the build plan: a summary by milestone, the packages ready to start (`--ready`), or the
/// whole plan as JSON for the Gantt chart (`--json`); or files a board task for a ready package
/// (`--file <ID>`).
fn show_plan(args: Vec<String>) {
    let packages = load_plan();
    match args.first().map(String::as_str) {
        None => print!("{}", plan::summary(&packages)),
        Some("--ready") => {
            for wp in plan::ready(&packages) {
                println!(
                    "{:<10} {:<4} {:<3} {}  ({})",
                    wp.id, wp.milestone, wp.size, wp.title, wp.spec
                );
            }
        }
        Some("--json") => println!("{}", plan::to_json(&packages)),
        Some("--file") => {
            let Some(id) = args.get(1) else {
                eprintln!("usage: cargo run -p xtask -- plan --file <ID>");
                std::process::exit(2);
            };
            let root = workspace_root().join("..");
            let readme = std::fs::read_to_string(root.join(plan::BUILD_DIR).join("README.md"))
                .unwrap_or_default();
            let store = euc_agents::TaskStore::for_project(&root);
            match filing::file_task(&store, &packages, &readme, id, "xtask plan --file") {
                Ok(task) => println!("filed T-{}: {}", task.id, task.title),
                Err(err) => {
                    eprintln!("{err}");
                    std::process::exit(1);
                }
            }
        }
        Some(other) => {
            eprintln!("unknown option {other}; use --ready, --json or --file <ID>");
            std::process::exit(2);
        }
    }
}

/// Lists each commit on a range with its provenance trailers (`Task:`, `Harness:`, `Gates:`).
/// A commit with none is reported as having no provenance; malformed trailers fail.
fn verify_provenance(args: Vec<String>) {
    let [verb, range] = args.as_slice() else {
        eprintln!("usage: cargo run -p xtask -- provenance verify <range>");
        std::process::exit(2);
    };
    if verb != "verify" {
        eprintln!("unknown provenance action {verb}; use verify");
        std::process::exit(2);
    }
    match provenance::verify(&workspace_root(), range) {
        Ok(commits) => {
            let (text, ok) = provenance::report(&commits);
            print!("{text}");
            if !ok {
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn load_plan() -> Vec<plan::WorkPackage> {
    match plan::load(&workspace_root().join("..")) {
        Ok(packages) => packages,
        Err(err) => {
            eprintln!("could not read the build plan: {err}");
            std::process::exit(1);
        }
    }
}

/// Builds the packer in release and runs `euc-package package` with the given arguments, in
/// this folder so relative paths stay as typed. `euc-package help` lists the options.
fn package(mut args: Vec<String>) {
    if !args
        .iter()
        .any(|arg| arg == "--engine" || arg.starts_with("--engine="))
    {
        args.push("--engine".into());
        args.push(workspace_root().display().to_string());
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["run", "-q", "--release", "--manifest-path"])
        .arg(workspace_root().join("Cargo.toml"))
        .args(["-p", "euc_package", "--bin", "euc-package", "--", "package"])
        .args(&args)
        .status();
    match status {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(err) => {
            eprintln!("could not run cargo: {err}");
            std::process::exit(1);
        }
    }
}

/// Runs `euc-verify <command> <args>` from the verification crate, in this folder, and exits
/// with its code. xtask stays light: the verification code builds only when it is asked for.
fn verify(command: &[&str], args: Vec<String>) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["run", "-q", "--manifest-path"])
        .arg(workspace_root().join("Cargo.toml"))
        .args(["-p", "euc_verify", "--bin", "euc-verify", "--"])
        .args(command)
        .args(&args)
        .status();
    match status {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(err) => {
            eprintln!("could not run cargo: {err}");
            std::process::exit(1);
        }
    }
}

fn workspace_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}
