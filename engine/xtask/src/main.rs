mod layers;

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("check-deps") => {
            let root = workspace_root();
            match layers::check_layers(&root) {
                Ok(()) => println!("layer check ok"),
                Err(err) => {
                    eprintln!("{err}");
                    std::process::exit(1);
                }
            }
        }
        Some("check-settings") => check_settings(args.next()),
        Some("package") => package(args.collect()),
        Some("repro") => verify(&["repro"], args.collect()),
        Some("budgets-sync") => verify(&["budgets-sync"], args.collect()),
        _ => {
            eprintln!("Usage: cargo run -p xtask -- check-deps");
            eprintln!("       cargo run -p xtask -- check-settings [module]");
            eprintln!("       cargo run -p xtask -- package --game <crate> --out <dir> --key <file> [options]");
            eprintln!("       cargo run -p xtask -- repro <finding id>");
            eprintln!("       cargo run -p xtask -- budgets-sync [--check | --write]");
            eprintln!("Open the studio with: cargo run -p mer_editor");
            std::process::exit(2);
        }
    }
}

/// Checks every module's settings file, the rules between them, any saved values and the
/// new-game questions file. With a module name, prints only that module's problems.
fn check_settings(module: Option<String>) {
    let project = workspace_root().join("..");
    let problems = match mer_knowledge::settings::check_project(&project) {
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
    let catalogue = mer_knowledge::settings::load_catalogue(&project)
        .map(|loaded| loaded.catalogue)
        .unwrap_or_default();
    let live = catalogue.settings().filter(|(_, s)| s.live).count();
    let rules = catalogue.rules().count();
    let answer_sets = mer_knowledge::new_game::NewGame::load(&project)
        .map(|game| mer_knowledge::new_game::combinations(&game.data).len())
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

/// Builds the packer in release and runs `mer-package package` with the given arguments, in
/// this folder so relative paths stay as typed. `mer-package help` lists the options.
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
        .args(["-p", "mer_package", "--bin", "mer-package", "--", "package"])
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

/// Runs `mer-verify <command> <args>` from the verification crate, in this folder, and exits
/// with its code. xtask stays light: the verification code builds only when it is asked for.
fn verify(command: &[&str], args: Vec<String>) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["run", "-q", "--manifest-path"])
        .arg(workspace_root().join("Cargo.toml"))
        .args(["-p", "mer_verify", "--bin", "mer-verify", "--"])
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
