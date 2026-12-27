//! `eucalyptus-cook-light`: the lighting module's cook commands, run as `eucalyptus-cook light
//! ...` (or directly).
//!
//! ```text
//! eucalyptus-cook light bake --world DIR --bake FILE [--project DIR] [--content DIR]
//!     [--cell L/X/Y/S]... [--out DIR] [--payloads DIR]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  eucalyptus-cook light bake --world DIR --bake FILE [--project DIR] [--content DIR] [--cell L/X/Y/S]... [--out DIR] [--payloads DIR]

bake bakes the leaf cells of the cooked world in DIR (manifest.mwm and its payloads and meshes,
each named by its asset id) through the project's cook cache: per time key of the bake FILE a
probe volume and a lightmap, and the cell's reflection captures. Interiors follow, a lightmap
per time key each. --cell bakes only that cell and the interiors over it (repeat it for more);
--out writes each result there; --payloads writes each cell's and interior's streamed baked
lighting payloads there (the bake FILE's `world` names the world's asset id).";

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    match all.first().map(String::as_str) {
        Some("bake") => {}
        Some("--help" | "help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(64);
        }
    }
    let mut project = PathBuf::from(".");
    let (mut content, mut world, mut bake, mut out) = (None, None, None, None);
    let mut payloads = None;
    let mut cells = Vec::new();
    let mut it = all[1..].iter();
    while let Some(flag) = it.next() {
        let Some(value) = it.next() else {
            eprintln!("{flag} needs a value\n{USAGE}");
            return ExitCode::from(64);
        };
        match flag.as_str() {
            "--project" => project = PathBuf::from(value),
            "--content" => content = Some(PathBuf::from(value)),
            "--world" => world = Some(PathBuf::from(value)),
            "--bake" => bake = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--payloads" => payloads = Some(PathBuf::from(value)),
            "--cell" => match euc_lighting_bake::parse_cell(value) {
                Some(cell) => cells.push(cell),
                None => {
                    eprintln!("--cell {value} is not L/X/Y/S\n{USAGE}");
                    return ExitCode::from(64);
                }
            },
            other => {
                eprintln!("unknown option {other}\n{USAGE}");
                return ExitCode::from(64);
            }
        }
    }
    let (Some(world), Some(bake)) = (world, bake) else {
        eprintln!("bake needs --world DIR and --bake FILE\n{USAGE}");
        return ExitCode::from(64);
    };
    let content = content.unwrap_or_else(|| project.join("content"));
    match euc_lighting_bake::cook_light_bake(
        &project,
        &content,
        &world,
        &bake,
        &cells,
        out.as_deref(),
        payloads.as_deref(),
    ) {
        Ok(report) => {
            for line in report.lines() {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
