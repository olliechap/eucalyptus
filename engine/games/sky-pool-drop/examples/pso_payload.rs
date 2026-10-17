//! Writes the PSO payload the package carries, with no GPU:
//! `cargo run -p sky_pool_drop --example pso_payload -- <dir>`. CI gives the folder to
//! `mer-package package --pso`, and the game warms it on first launch
//! (`sky_pool_drop::install`).

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(dir) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: pso_payload <dir>");
        return ExitCode::from(2);
    };
    // A stale blob in an old folder would ship too.
    if std::fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_some()) {
        eprintln!("pso_payload: {} is not empty", dir.display());
        return ExitCode::from(2);
    }
    match sky_pool_drop::install::write_pso_payload(&dir) {
        Ok(manifest) => {
            println!(
                "pso: {} pipelines, {} shaders in {}",
                manifest.records.len(),
                manifest.shaders().len(),
                dir.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("pso_payload: {e}");
            ExitCode::FAILURE
        }
    }
}
