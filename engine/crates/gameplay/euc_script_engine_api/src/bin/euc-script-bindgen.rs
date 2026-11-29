//! `euc-script-bindgen --out <dir>`: writes bindgen's files for the engine's script API into
//! `<dir>`. The `script-bindgen` step of `cargo run -p xtask -- codegen` runs it (BUILD-09).
//! The checked-in copy under the crate's `api/` is kept by `tests/api.rs` instead
//! (`EUC_BLESS=1` rewrites it); both are the same bytes.
//!
//! It also builds the engine's own graph set (SCRIPT-24) into `<dir>/graphs`, through a step
//! cache at `<dir>/.ddc` so an unchanged graph is not emitted again, and runs the set's
//! shipping check on the checked-in module (`tests/graphs/`, kept by `tests/graphs.rs`).

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [flag, dir] = args.as_slice() else {
        eprintln!("usage: euc-script-bindgen --out <dir>");
        return ExitCode::from(2);
    };
    if flag != "--out" {
        eprintln!("usage: euc-script-bindgen --out <dir>");
        return ExitCode::from(2);
    }
    let dir = PathBuf::from(dir);
    let generated = euc_script_engine_api::generate();
    if let Err(e) = generated.write(&dir) {
        eprintln!("euc-script-bindgen: cannot write {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    println!(
        "euc-script-bindgen: wrote {} files to {}",
        generated.files().len(),
        dir.display()
    );
    match graphs(&dir) {
        Ok(line) => {
            println!("euc-script-bindgen: {line}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("euc-script-bindgen: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Builds the engine's graph set into `<dir>/graphs` and checks the checked-in copy.
fn graphs(dir: &std::path::Path) -> Result<String, String> {
    let ddc = DerivedDataCache::open(&dir.join(".ddc"), 1 << 28)
        .map_err(|e| format!("graph cache: {e}"))?;
    let build = euc_script_engine_api::build_engine_graphs(&StepRunner::new(Arc::new(ddc)))?;
    let out = dir.join("graphs");
    build
        .generated
        .write(&out)
        .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    let set = euc_script_engine_api::engine_graph_set()?;
    let fresh = set.check_shipping().map_err(|e| e.to_string())?;
    Ok(format!(
        "wrote {} graphs to {} ({} emitted, the rest cached); the checked-in {fresh} are fresh",
        build.graphs.len(),
        out.display(),
        build.emitted()
    ))
}
