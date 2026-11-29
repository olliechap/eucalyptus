//! `euc-script-graphs check <graphs.ron>...`: the shipping check of graph sets (SCRIPT-24).
//! Each manifest's graphs must have modules emitted from their current sources at this
//! engine's back end version (`GraphSet::check_shipping`); it needs no game code. `xtask build
//! --profile <shipping>` and `xtask package --game` run it for the manifests a crate declares
//! in `[package.metadata.euc] script_graphs`.

use std::path::Path;
use std::process::ExitCode;

use euc_script_bindgen::GraphSet;

const USAGE: &str = "usage: euc-script-graphs check <graphs.ron>...";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, manifests)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if command != "check" || manifests.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut failed = false;
    let mut graphs = 0;
    for manifest in manifests {
        match GraphSet::load(Path::new(manifest))
            .and_then(|set| set.check_shipping().map_err(|err| err.to_string()))
        {
            Ok(count) => graphs += count,
            Err(err) => {
                eprintln!("{err}");
                failed = true;
            }
        }
    }
    if failed {
        return ExitCode::FAILURE;
    }
    let sets = manifests.len();
    println!(
        "graphs ok: {graphs} compiled graphs in {sets} graph {} are fresh",
        if sets == 1 { "set" } else { "sets" }
    );
    ExitCode::SUCCESS
}
