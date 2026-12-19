//! Writes the colour-vision study materials (POST-33) a person needs to run POST-29: sRGB PNGs
//! of the accessibility packet's clips 1, 2 and 5 and a HUD-like panel with the filter off and
//! each correction at 0.25, 0.5 and 1, same/different pairs, and a trial order per type from a
//! stated seed. Everything is made on the CPU through `ColorFilter::apply`; no GPU is needed.
//! See `euc_post::study` for the layout.
//!
//! ```text
//! cargo run --release -p euc_post --example colour_vision_study [-- --out DIR] [--seed N]
//! ```
//!
//! The folder defaults to `engine/target/colour-vision-study`, outside git, and the seed to
//! `euc_post::study::STUDY_SEED` (33). Files already there are overwritten.

use std::path::PathBuf;
use std::process::ExitCode;

use euc_asset_pipeline::encode_png;
use euc_post::study::{materials, Contents, STUDY_SEED};

fn main() -> ExitCode {
    let mut out =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/colour-vision-study");
    let mut seed = STUDY_SEED;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--out", Some(dir)) => out = PathBuf::from(dir),
            ("--seed", Some(n)) => match n.parse() {
                Ok(n) => seed = n,
                Err(_) => {
                    eprintln!("--seed takes a whole number, not {n}");
                    return ExitCode::FAILURE;
                }
            },
            _ => {
                eprintln!("usage: colour_vision_study [--out DIR] [--seed N]");
                return ExitCode::FAILURE;
            }
        }
    }
    let files = materials(seed);
    if let Err(err) = std::fs::create_dir_all(&out) {
        eprintln!("{}: {err}", out.display());
        return ExitCode::FAILURE;
    }
    let out = out.canonicalize().unwrap_or(out);
    let mut images = 0;
    for file in &files {
        let path = out.join(&file.path);
        let bytes = match &file.contents {
            Contents::Image(image) => {
                images += 1;
                match encode_png(image.width, image.height, &image.rgba) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        eprintln!("{}: {err}", file.path);
                        return ExitCode::FAILURE;
                    }
                }
            }
            Contents::Text(text) => text.clone().into_bytes(),
        };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, bytes));
        if let Err(err) = written {
            eprintln!("{}: {err}", path.display());
            return ExitCode::FAILURE;
        }
    }
    println!(
        "wrote {} files ({images} PNGs) to {} with trial-order seed {seed}",
        files.len(),
        out.display()
    );
    ExitCode::SUCCESS
}
