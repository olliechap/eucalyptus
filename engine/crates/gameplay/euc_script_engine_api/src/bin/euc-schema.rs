//! `euc-schema --out <dir>`: writes the engine registry's schema export (REFL-18) into `<dir>`
//! as `registry.json`, with one `<crate>.registry.json` per crate that registers script API
//! items (reflection item 14). `cargo run -p xtask -- schema` and the `schema` step of
//! `xtask codegen` run it (REFL-23). The output is sorted and canonical: two runs give the same
//! bytes.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [flag, dir] = args.as_slice() else {
        eprintln!("usage: euc-schema --out <dir>");
        return ExitCode::from(2);
    };
    if flag != "--out" {
        eprintln!("usage: euc-schema --out <dir>");
        return ExitCode::from(2);
    }
    let dir = PathBuf::from(dir);
    let files = euc_script_engine_api::schema_files();
    if let Err(e) = euc_script_engine_api::write_files(&dir, &files) {
        eprintln!("euc-schema: cannot write {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    println!(
        "euc-schema: wrote {} files to {}",
        files.len(),
        dir.display()
    );
    ExitCode::SUCCESS
}
