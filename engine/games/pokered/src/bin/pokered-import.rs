//! `pokered-import SOURCE OUT [--zip FILE]`: makes the data pack from a local clone of the
//! pret/pokered disassembly. SOURCE is the clone; OUT is the pack folder to write (replaced if
//! it exists). With `--zip` it also zips the pack. Keep both outside this repository.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: pokered-import SOURCE OUT [--zip FILE]";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut positional = Vec::new();
    let mut zip: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--zip" => match args.next() {
                Some(path) => zip = Some(PathBuf::from(path)),
                None => {
                    eprintln!("--zip needs a file\n{USAGE}");
                    return ExitCode::from(2);
                }
            },
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            _ => positional.push(PathBuf::from(arg)),
        }
    }
    let [source, out] = positional.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match pokered::import::import(source, out) {
        Ok(report) => {
            println!(
                "pack {}: {} maps, {} tilesets, {} texts, {} species, {} moves, {} trainer classes, {} dex entries, {} sprites, {} sounds, {} files",
                out.display(),
                report.maps,
                report.tilesets,
                report.texts,
                report.species,
                report.moves,
                report.trainers,
                report.dex,
                report.sprites,
                report.sounds,
                report.files
            );
            for warning in &report.warnings {
                println!("warning: {warning}");
            }
        }
        Err(e) => {
            eprintln!("pokered-import: {e}");
            return ExitCode::FAILURE;
        }
    }
    if let Some(zip) = zip {
        match pokered::import::zip_pack(out, &zip) {
            Ok(n) => println!("zip {}: {n} files", zip.display()),
            Err(e) => {
                eprintln!("pokered-import: zip: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
