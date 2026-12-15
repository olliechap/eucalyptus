//! `euc-cvar-export --out <dir> [--root <repository>]`: writes the engine's cvar registry into
//! `<dir>/cvars.json` (REFL-23). Every module declares its settings once in
//! `<module>.settings.ron`, and a setting's key is its cvar name, so the registry is that
//! catalogue (`Catalogue::cvar_export`): name, type, default, range, doc and the owning module,
//! in name order. `--root` is the repository holding `docs/game-engine/modules/`; it defaults
//! to the one this tool was built from. The `cvars` step of `xtask codegen` runs it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use euc_reflect::settings::files::load_catalogue;

const USAGE: &str = "usage: euc-cvar-export --out <dir> [--root <repository>]";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (mut out, mut root) = (None, None);
    while let Some(flag) = args.next() {
        match (flag.as_str(), args.next()) {
            ("--out", Some(dir)) => out = Some(PathBuf::from(dir)),
            ("--root", Some(dir)) => root = Some(PathBuf::from(dir)),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(out) = out else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    // engine/crates/gameplay/euc_script_engine_api -> the repository.
    let root = root.unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.."));
    let loaded = match load_catalogue(&root) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!(
                "euc-cvar-export: cannot read the settings under {}: {e}",
                root.display()
            );
            return ExitCode::FAILURE;
        }
    };
    if let Some(problem) = loaded.problems.first() {
        eprintln!(
            "euc-cvar-export: {}: {} (`cargo run -p xtask -- check-settings` lists them all)",
            problem.module, problem.message
        );
        return ExitCode::FAILURE;
    }
    let files = [(
        euc_script_engine_api::CVARS_FILE.to_string(),
        loaded.catalogue.cvar_export(),
    )];
    if let Err(e) = euc_script_engine_api::write_files(&out, &files) {
        eprintln!("euc-cvar-export: cannot write {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    println!(
        "euc-cvar-export: wrote {} cvars to {}",
        loaded.catalogue.len(),
        out.join(euc_script_engine_api::CVARS_FILE).display()
    );
    ExitCode::SUCCESS
}
