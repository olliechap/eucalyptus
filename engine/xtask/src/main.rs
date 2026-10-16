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
        _ => {
            eprintln!("Usage: cargo run -p xtask -- check-deps");
            eprintln!("       cargo run -p xtask -- check-settings [module]");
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

fn workspace_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}
