//! `euc-script-bindgen --out <dir>`: writes bindgen's files for the engine's script API into
//! `<dir>`. The `script-bindgen` step of `cargo run -p xtask -- codegen` runs it (BUILD-09).
//! The checked-in copy under the crate's `api/` is kept by `tests/api.rs` instead
//! (`EUC_BLESS=1` rewrites it); both are the same bytes.

use std::path::PathBuf;
use std::process::ExitCode;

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
    ExitCode::SUCCESS
}
