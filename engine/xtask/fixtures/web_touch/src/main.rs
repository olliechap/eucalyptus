//! The touch page for the phone checks (VER-60): `cargo run -p web_touch` natively, or as a page
//! with `cargo run -p xtask -- web --manifest-path engine/xtask/fixtures/web_touch/Cargo.toml
//! --out <dir> --serve` (`--features` off for the canvas-only build). See the crate's docs.

use std::process::ExitCode;

use euc_client::ClientDesc;
use web_touch::{input, Path, TouchPage};

fn main() -> ExitCode {
    let mut desc = ClientDesc::new("Touch page", "web-touch").two_d();
    desc.input = input();
    // A phone held upright is asked to turn; in fullscreen the page holds landscape (PLAT-39).
    desc.lock_landscape = true;
    match euc_client::run(desc, |client| TouchPage::new(client, Path::FIRST)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("web-touch: {e}");
            ExitCode::FAILURE
        }
    }
}
