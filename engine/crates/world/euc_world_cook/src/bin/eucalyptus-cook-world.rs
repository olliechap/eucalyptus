//! `eucalyptus-cook-world`: the world partition's cook commands, run as `eucalyptus-cook
//! world ...` (or directly).
//!
//! ```text
//! eucalyptus-cook world hlod --world FILE [--project DIR] [--content DIR] [--out DIR]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  eucalyptus-cook world hlod --world FILE [--project DIR] [--content DIR] [--out DIR]

hlod cooks the HLOD proxies of the world FILE describes through the project's cook cache,
reports the steps it cooked again and why, and with --out writes the world's folder: each
proxy, the static meshes and colliders of its cells, the cooked meshes they use, and
<world>.manifest, which lists them. The world.hlod_* settings come from
DIR/config/world-partition.ron.

Two commands add to that folder, and a new hlod run leaves out what they added, so run them
again after it, in this order:
  eucalyptus-cook world hlod
  eucalyptus-cook terrain shelter
  eucalyptus-cook light bake --list";

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    match all.first().map(String::as_str) {
        Some("hlod") => {}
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
    let mut content = None;
    let mut world = None;
    let mut out = None;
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
            "--out" => out = Some(PathBuf::from(value)),
            other => {
                eprintln!("unknown option {other}\n{USAGE}");
                return ExitCode::from(64);
            }
        }
    }
    let Some(world) = world else {
        eprintln!("hlod needs --world FILE\n{USAGE}");
        return ExitCode::from(64);
    };
    let content = content.unwrap_or_else(|| project.join("content"));
    let cooked = euc_world_cook::HlodSettings::load(&project).and_then(|settings| {
        euc_world_cook::cook_world_hlod(&project, &content, &world, out.as_deref(), &settings)
    });
    match cooked {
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
