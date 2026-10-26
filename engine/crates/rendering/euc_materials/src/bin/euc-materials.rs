//! The materials tools, with no GPU.
//!
//! `euc-materials pso-payload --out DIR` writes the PSO payload a game's package carries
//! (`pso_manifest.ron` and `blobs/`) through [`PsoCook`], for `euc-package package --pso DIR`.
//! An installed game warms it on first launch (`euc_package::prewarm`). The payload covers the
//! engine's standard material ([`PsoCook::standard`]); `--material` adds a game's own materials
//! (the RON files `MaterialRuntime::watch_material_file` loads, or a folder of them), each in
//! both cull states, `--include` the WGSL includes they call, and `--shading-model` the ids of
//! the shading models the game registers, which its materials may name. The playtest workflow runs it
//! for every game, with `--material content/materials` when the game has that folder.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use euc_materials::{Material, MaterialSettings, PsoCook, ShadingModelId};

const USAGE: &str = "usage: euc-materials pso-payload --out DIR [--material PATH]... \
     [--include NAME=FILE]... [--shading-model ID]... [--no-standard]

  pso-payload    Write the PSO payload a package carries, with no GPU: the engine's standard
                 material in both cull states, and every --material in both cull states.
  --out DIR      The payload folder. It must be empty or new.
  --material     A material RON file, or a folder whose .ron files are each one.
  --include      A WGSL include a material calls, by the name the material uses.
  --shading-model  The id (1 to 14) of a shading model the game registers, such as 1 for
                 euc_char_render's skin, so materials naming it cook.
  --no-standard  Leave out the engine's standard material.";

enum Error {
    /// The command line is wrong: say so with the usage.
    Usage(String),
    /// The work failed.
    Failed(String),
}

#[derive(Debug, Default)]
struct PayloadArgs {
    out: Option<PathBuf>,
    materials: Vec<PathBuf>,
    includes: Vec<(String, PathBuf)>,
    shading_models: BTreeSet<ShadingModelId>,
    no_standard: bool,
}

fn parse(mut it: impl Iterator<Item = String>) -> Result<PayloadArgs, Error> {
    let mut args = PayloadArgs::default();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .ok_or_else(|| Error::Usage(format!("{name} needs a value")))
        };
        match arg.as_str() {
            "--out" => args.out = Some(PathBuf::from(value("--out")?)),
            "--material" => args.materials.push(PathBuf::from(value("--material")?)),
            "--include" => {
                let text = value("--include")?;
                let (name, file) = text
                    .split_once('=')
                    .filter(|(name, file)| !name.is_empty() && !file.is_empty())
                    .ok_or_else(|| Error::Usage("--include is NAME=FILE".into()))?;
                args.includes.push((name.to_string(), PathBuf::from(file)));
            }
            "--shading-model" => {
                let id = value("--shading-model")?
                    .parse::<u8>()
                    .ok()
                    .filter(|id| (1..=14).contains(id))
                    .ok_or_else(|| Error::Usage("--shading-model is an id from 1 to 14".into()))?;
                args.shading_models.insert(ShadingModelId(id));
            }
            "--no-standard" => args.no_standard = true,
            other => return Err(Error::Usage(format!("unknown argument {other}"))),
        }
    }
    Ok(args)
}

fn read(path: &Path) -> Result<String, Error> {
    std::fs::read_to_string(path).map_err(|e| Error::Failed(format!("{}: {e}", path.display())))
}

/// The material files `path` names: itself, or the `.ron` files in a folder, by name.
fn material_files(path: &Path) -> Result<Vec<PathBuf>, Error> {
    if !path.is_dir() {
        return Ok(vec![path.to_path_buf()]);
    }
    let entries =
        std::fs::read_dir(path).map_err(|e| Error::Failed(format!("{}: {e}", path.display())))?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|file| file.is_file() && file.extension().is_some_and(|ext| ext == "ron"))
        .collect();
    files.sort();
    Ok(files)
}

fn pso_payload(args: PayloadArgs) -> Result<String, Error> {
    let dir = args
        .out
        .ok_or_else(|| Error::Usage("pso-payload needs --out DIR".into()))?;
    // A stale blob in an old folder would ship too.
    if std::fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(Error::Failed(format!("{} is not empty", dir.display())));
    }
    let failed = |e: euc_materials::MaterialError| Error::Failed(e.to_string());
    let mut cook = if args.no_standard {
        PsoCook::new(MaterialSettings::default())
    } else {
        PsoCook::standard(MaterialSettings::default()).map_err(failed)?
    };
    cook.set_shading_models(args.shading_models.clone());
    for (name, file) in &args.includes {
        cook.set_include(name.clone(), read(file)?);
    }
    for path in &args.materials {
        for file in material_files(path)? {
            let material = Material::from_ron(&read(&file)?)
                .map_err(|e| Error::Failed(format!("{}: {e}", file.display())))?;
            cook.add_material_both_sides(material)
                .map_err(|e| Error::Failed(format!("{}: {e}", file.display())))?;
        }
    }
    let manifest = cook.cook(&dir).map_err(failed)?;
    Ok(format!(
        "pso: {} pipelines, {} shaders in {}",
        manifest.records.len(),
        manifest.shaders().len(),
        dir.display()
    ))
}

fn run(mut args: impl Iterator<Item = String>) -> Result<String, Error> {
    match args.next().as_deref() {
        Some("pso-payload") => pso_payload(parse(args)?),
        Some("-h" | "--help") | None => Err(Error::Usage(String::new())),
        Some(other) => Err(Error::Usage(format!("unknown command {other}"))),
    }
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1)) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(Error::Usage(why)) => {
            if why.is_empty() {
                eprintln!("{USAGE}");
            } else {
                eprintln!("euc-materials: {why}\n{USAGE}");
            }
            ExitCode::from(2)
        }
        Err(Error::Failed(why)) => {
            eprintln!("euc-materials: {why}");
            ExitCode::FAILURE
        }
    }
}
