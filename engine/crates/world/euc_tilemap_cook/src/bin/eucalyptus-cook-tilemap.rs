//! `eucalyptus-cook-tilemap`: the tilemap module's cook commands (TILE-18), run as
//! `eucalyptus-cook tilemap ...` (or directly).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use euc_asset_pipeline::Cooker;
use euc_tilemap::{ChunkOptions, ChunkedMap, TILE_CHUNKS_EXTENSION};
use euc_tilemap_cook::{ImportOptions, MapCooker, MapFormat};

const USAGE: &str = "usage:
  eucalyptus-cook tilemap import --map PATH [--level NAME] [--options FILE]
      [--project DIR] [--content DIR] [--out FILE]
  eucalyptus-cook tilemap chunks --map PATH [--level NAME | --world NAME] [--options FILE]
      [--chunk-cells N] [--min-layer-cells N] [--project DIR] [--content DIR] [--out FILE]

import cooks a Tiled map (.tmx, .tmj) or one --level of an LDtk project (.ldtk) into a
.tilemap.ron map. chunks cooks one into a .tilechunks map that streams, or joins a whole world
into one: every map of a Tiled .world file, or every level of an LDtk project with no --level
(--world names one of several worlds).

PATH is the map's content path. --options is a RON file of the import's marks (tile_flags,
solid, see_through, above, tick_hz). The output goes beside the map unless --out names a file.
Both go through the project's cook cache.";

struct Args {
    project: PathBuf,
    content: Option<PathBuf>,
    map: String,
    level: Option<String>,
    world: Option<String>,
    options: Option<PathBuf>,
    chunks: ChunkOptions,
    out: Option<PathBuf>,
}

fn parse(chunked: bool, rest: &[String]) -> Result<Args, String> {
    let mut args = Args {
        project: PathBuf::from("."),
        content: None,
        map: String::new(),
        level: None,
        world: None,
        options: None,
        chunks: ChunkOptions::default(),
        out: None,
    };
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--project" => args.project = value()?.into(),
            "--content" => args.content = Some(value()?.into()),
            "--map" => args.map = value()?,
            "--level" => args.level = Some(value()?),
            "--options" => args.options = Some(value()?.into()),
            "--out" => args.out = Some(value()?.into()),
            "--world" if chunked => args.world = Some(value()?),
            "--chunk-cells" if chunked => args.chunks.chunk_cells = number(flag, &value()?)?,
            "--min-layer-cells" if chunked => {
                args.chunks.min_layer_cells = number(flag, &value()?)?;
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    if args.map.is_empty() {
        return Err("give the map with --map".into());
    }
    if args.level.is_some() && args.world.is_some() {
        return Err("--level cooks one level and --world a whole world; give one".into());
    }
    args.chunks.validate().map_err(|e| e.to_string())?;
    Ok(args)
}

fn number<T: std::str::FromStr>(flag: &str, value: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("{flag} {value}: not a number it takes"))
}

/// The output's content path: beside the map, named for it and for the level or world it is.
fn beside(args: &Args, extension: &str) -> Result<String, String> {
    let stem = args
        .map
        .rsplit_once('.')
        .map_or(&*args.map, |(stem, _)| stem);
    let part = match args.level.as_ref().or(args.world.as_ref()) {
        None => String::new(),
        Some(name)
            if name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-') =>
        {
            format!("_{name}")
        }
        Some(name) => return Err(format!("{name:?} cannot be in a file name; give --out")),
    };
    Ok(format!("{stem}{part}.{extension}"))
}

fn run(chunked: bool, args: &Args) -> Result<(), String> {
    let content = args
        .content
        .clone()
        .unwrap_or_else(|| args.project.join("content"));
    let options = match &args.options {
        Some(file) => {
            let named = |e: String| format!("{}: {e}", file.display());
            let text = std::fs::read_to_string(file).map_err(|e| named(e.to_string()))?;
            ron::from_str(&text).map_err(|e| named(e.to_string()))?
        }
        None => ImportOptions::default(),
    };
    let out = match &args.out {
        Some(out) => out.clone(),
        None => content.join(beside(
            args,
            if chunked {
                TILE_CHUNKS_EXTENSION
            } else {
                "tilemap.ron"
            },
        )?),
    };
    let cooker = Cooker::new(&args.project, &content).map_err(|e| e.to_string())?;
    if let Some(warning) = cooker.shared_cache_warning() {
        println!("warning: {warning}");
    }
    let runner = cooker.step_runner();
    let maps = MapCooker::new(&runner);
    let read = |path: &str| read_content(&content, path);
    // An LDtk project with no level is a world; a `.world` file always is.
    let world = match MapFormat::from_path(&args.map) {
        Some(MapFormat::World) => true,
        Some(MapFormat::Ldtk) => args.level.is_none(),
        _ => false,
    };
    if args.world.is_some() && !world {
        return Err(format!("{} holds no worlds", args.map));
    }
    let (map, level) = (args.map.as_str(), args.level.as_deref());
    let cooked = match (chunked, world) {
        (true, true) if level.is_none() => {
            maps.cook_world(map, args.world.as_deref(), &options, &args.chunks, &read)
        }
        (true, _) => maps.cook_chunked(map, level, &options, &args.chunks, &read),
        (false, _) => maps.cook(map, level, &options, &read),
    }
    .map_err(|e| e.to_string())?;
    for warning in &cooked.warnings {
        println!("warning: {warning}");
    }
    euc_asset_db::write_atomic(&out, &cooked.bytes)
        .map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "{}: {} bytes{}, {}",
        out.display(),
        cooked.bytes.len(),
        if chunked {
            describe(&cooked.bytes)?
        } else {
            String::new()
        },
        if cooked.cache_hit {
            "from the cache"
        } else {
            "cooked"
        }
    );
    Ok(())
}

/// A chunked map's size and how much of it streams.
fn describe(bytes: &[u8]) -> Result<String, String> {
    let len = ChunkedMap::prefix_len(bytes).map_err(|e| e.to_string())?;
    let map = ChunkedMap::decode(&bytes[..len as usize]).map_err(|e| e.to_string())?;
    let (asset, streamed) = (map.asset(), map.streamed().count());
    Ok(format!(
        ", {}x{} cells, {streamed} of {} layers stream",
        asset.width,
        asset.height,
        asset.map.layers.len() + asset.values.len()
    ))
}

/// A file under the content folder, by content path; never one a link leads out to.
fn read_content(content: &Path, path: &str) -> Result<Vec<u8>, String> {
    let file = euc_io::file_under(content, path)
        .map_err(|e| e.to_string())?
        .ok_or("not a file under the content folder")?;
    std::fs::read(file).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let chunked = match all.first().map(String::as_str) {
        Some("import") => false,
        Some("chunks") => true,
        Some("--help" | "help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(64);
        }
    };
    let args = match parse(chunked, &all[1..]) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(64);
        }
    };
    match run(chunked, &args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
