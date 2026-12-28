//! `eucalyptus-cook-terrain`: terrain's cook commands (TERR-43), run as `eucalyptus-cook terrain
//! ...` (or directly).

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  eucalyptus-cook terrain shelter --world FILE --terrain FILE --out DIR [--project DIR] [--content DIR]

shelter cooks where rain falls and stands: the shelter mask of each terrain cell and of each data
layer that changes one, under the static meshes of the world FILE and the tree crowns, layer states
and roads of the terrain FILE, through the project's cook cache. It writes them to DIR and lists
them in the world's manifest there, which `eucalyptus-cook world hlod --out DIR` wrote: run it after
that command, each time. It warns where data layers that are active together would leave a wrong mask.";

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    match all.first().map(String::as_str) {
        Some("shelter") => {}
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
    let (mut content, mut world, mut terrain, mut out) = (None, None, None, None);
    let mut it = all[1..].iter();
    while let Some(flag) = it.next() {
        let Some(value) = it.next().map(PathBuf::from) else {
            eprintln!("{flag} needs a value\n{USAGE}");
            return ExitCode::from(64);
        };
        match flag.as_str() {
            "--project" => project = value,
            "--content" => content = Some(value),
            "--world" => world = Some(value),
            "--terrain" => terrain = Some(value),
            "--out" => out = Some(value),
            other => {
                eprintln!("unknown option {other}\n{USAGE}");
                return ExitCode::from(64);
            }
        }
    }
    let (Some(world), Some(terrain), Some(out)) = (world, terrain, out) else {
        eprintln!("shelter needs --world FILE, --terrain FILE and --out DIR\n{USAGE}");
        return ExitCode::from(64);
    };
    let content = content.unwrap_or_else(|| project.join("content"));
    match euc_terrain_cook::cook_terrain_shelter(&project, &content, &world, &terrain, &out) {
        Ok(report) => {
            for line in report.lines() {
                println!("{line}");
            }
            for warning in report.warnings() {
                eprintln!("{warning}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
