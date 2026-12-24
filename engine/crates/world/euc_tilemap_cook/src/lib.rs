//! `euc_tilemap_cook`: the tilemap module's cook side. It imports maps made in Tiled (`.tmx`,
//! `.tmj`, with `.tsx` and `.tsj` tile sets) and levels of LDtk projects (`.ldtk`, with
//! `.ldtkl` level files) into `euc_tilemap`'s cooked [`TileMapAsset`] (TILE-03), and runs the
//! import as a cached, double-cookable step through the derived-data cache ([`MapCooker`]).
//! A Tiled `.world` file or a whole LDtk world is joined into one chunked map, larger than one
//! map may be ([`assemble_world`], TILE-18). `eucalyptus-cook tilemap` runs the cooks.
//!
//! The engine reads no property and names no class: which tiles carry which flags, which
//! objects are solid and which layers draw above sprites are the game's **marks**, handed in
//! as [`ImportOptions`]. A mark matches a tile's or object's class (Tiled), an entity's
//! identifier or tag or a tile's enum tag (LDtk), a layer's name or class, or a bool property
//! (field) set true.
//!
//! Import is deterministic: the same files and options give the same bytes on every machine
//! (sorted maps, no clock, rotations through `euc_math::det`). Every size is checked before it
//! is allocated, and a malformed file is an [`ImportError`] that names it, never a panic.

#![forbid(unsafe_code)]

mod cook;
mod data;
mod ldtk;
mod props;
mod tiled;
mod world;
mod xml;

use std::collections::{BTreeMap, BTreeSet};

use euc_tilemap::{TileAnimation, TileId, TileMapAsset};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use cook::{
    CookedMap, MapCooker, CHUNKS_STEP, CHUNKS_STEP_VERSION, IMPORT_STEP, IMPORT_STEP_VERSION,
    WORLD_STEP, WORLD_STEP_VERSION,
};
pub use ldtk::{import_ldtk, ldtk_levels};
pub use tiled::import_tiled;
pub use world::{assemble_world, AssembledWorld, MAX_WORLD_CELLS, MAX_WORLD_MAPS};

/// The largest file the import reads (64 MiB).
pub const MAX_FILE_BYTES: usize = 64 << 20;
/// The most cells one layer may hold (16 M).
pub const MAX_LAYER_CELLS: u64 = 1 << 24;
/// The most cells all of one map's layers may hold together (64 M).
pub const MAX_MAP_CELLS: u64 = 1 << 26;
/// The most layers one map may hold, groups flattened.
pub const MAX_LAYERS: usize = 4096;
/// The most objects one map may hold.
pub const MAX_OBJECTS: usize = 1 << 20;
/// The most tile sets one map may use.
pub const MAX_TILESETS: usize = 256;
/// The most frames one tile's animation may become once its frames are evened out.
pub const MAX_ANIMATION_FRAMES: usize = 1024;

/// The formats the import reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MapFormat {
    /// Tiled's XML map.
    Tmx,
    /// Tiled's JSON map.
    Tmj,
    /// An LDtk project.
    Ldtk,
    /// Tiled's list of maps and where each is in a world (TILE-18).
    World,
}

impl MapFormat {
    /// The format a path's extension names, ignoring case.
    pub fn from_path(path: &str) -> Option<Self> {
        let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
        match ext.as_str() {
            "tmx" => Some(Self::Tmx),
            "tmj" => Some(Self::Tmj),
            "ldtk" => Some(Self::Ldtk),
            "world" => Some(Self::World),
            _ => None,
        }
    }
}

/// The game's marks and the tick rate, the only choices an import takes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportOptions {
    /// Flag bits a tile gets for each mark it carries, ORed together.
    #[serde(default)]
    pub tile_flags: BTreeMap<String, u32>,
    /// Objects carrying any of these marks are solid.
    #[serde(default)]
    pub solid: BTreeSet<String>,
    /// Solid objects carrying any of these marks let rays and sight through.
    #[serde(default)]
    pub see_through: BTreeSet<String>,
    /// Tile layers carrying any of these marks get order 1 and draw above sprites; the rest
    /// get order 0.
    #[serde(default)]
    pub above: BTreeSet<String>,
    /// The game's ticks per second, for turning animation frame durations into ticks.
    #[serde(default = "sixty")]
    pub tick_hz: u32,
}

fn sixty() -> u32 {
    60
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            tile_flags: BTreeMap::new(),
            solid: BTreeSet::new(),
            see_through: BTreeSet::new(),
            above: BTreeSet::new(),
            tick_hz: sixty(),
        }
    }
}

impl ImportOptions {
    /// The options as RON, for a cook step's key.
    pub fn to_ron(&self) -> String {
        ron::to_string(self).unwrap_or_default()
    }
}

/// An imported map and what the import left out or changed, for the cook report.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub asset: TileMapAsset,
    pub warnings: Vec<String>,
}

/// A map that could not be imported: which file, and why.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("{path}: {message}")]
pub struct ImportError {
    pub path: String,
    pub message: String,
}

impl ImportError {
    pub(crate) fn new(path: &str, message: impl Into<String>) -> Self {
        Self {
            path: path.to_string(),
            message: message.into(),
        }
    }
}

/// The other files a map needs, as content paths: a Tiled map's external tile sets, or the
/// `.ldtkl` file of an LDtk level saved apart from its project (`level` names it). A `.world`
/// file's are the maps it lists, whose own files are theirs to name.
pub fn dependencies(
    format: MapFormat,
    path: &str,
    bytes: &[u8],
    level: Option<&str>,
) -> Result<Vec<String>, ImportError> {
    check_size(path, bytes)?;
    match format {
        MapFormat::Tmx | MapFormat::Tmj => tiled::dependencies(format, path, bytes),
        MapFormat::World => world::listed_maps(path, bytes),
        MapFormat::Ldtk => {
            let level =
                level.ok_or_else(|| ImportError::new(path, "an LDtk import names a level"))?;
            ldtk::dependencies(path, bytes, level)
        }
    }
}

pub(crate) fn check_size(path: &str, bytes: &[u8]) -> Result<(), ImportError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(ImportError::new(
            path,
            format!("{} bytes is more than {MAX_FILE_BYTES}", bytes.len()),
        ));
    }
    Ok(())
}

/// Resolves `relative`, as written in the file at content path `base`, to a content path:
/// `/` separators, `.` and `..` folded away. A path that is absolute or leaves the content
/// root is refused.
pub(crate) fn resolve(base: &str, relative: &str) -> Result<String, String> {
    let relative = relative.replace('\\', "/");
    if relative.starts_with('/')
        || relative.as_bytes().get(1) == Some(&b':')
        || relative.contains("://")
    {
        return Err(format!("{relative:?} is not a relative path"));
    }
    let mut parts: Vec<&str> = base.split('/').collect();
    parts.pop();
    parts.retain(|p| !p.is_empty() && *p != ".");
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(format!("{relative:?} leaves the content root"));
                }
            }
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        return Err(format!("{relative:?} names no file"));
    }
    Ok(parts.join("/"))
}

/// Whether something with these names (class, identifier, tags) and bool properties carries
/// any of `marks`.
pub(crate) fn marked<'a>(
    marks: &BTreeSet<String>,
    names: impl IntoIterator<Item = &'a str>,
    props: &BTreeMap<String, euc_tilemap::PropertyValue>,
) -> bool {
    if marks.is_empty() {
        return false;
    }
    names
        .into_iter()
        .any(|n| !n.is_empty() && marks.contains(n))
        || marks
            .iter()
            .any(|m| props.get(m) == Some(&euc_tilemap::PropertyValue::Bool(true)))
}

/// The flag bits the game's marks give a tile.
pub(crate) fn tile_flags<'a>(
    options: &ImportOptions,
    names: impl IntoIterator<Item = &'a str> + Clone,
    props: &BTreeMap<String, euc_tilemap::PropertyValue>,
) -> u32 {
    options
        .tile_flags
        .iter()
        .filter(|(mark, _)| {
            names.clone().into_iter().any(|n| n == mark.as_str())
                || props.get(mark.as_str()) == Some(&euc_tilemap::PropertyValue::Bool(true))
        })
        .fold(0, |bits, (_, b)| bits | b)
}

/// A tile animation from frames of (tile, milliseconds): each duration becomes whole ticks at
/// `tick_hz` (at least one), and frames are repeated so one `ticks_per_frame` fits them all.
pub(crate) fn animation(
    tile: TileId,
    frames: &[(TileId, u32)],
    tick_hz: u32,
) -> Result<TileAnimation, String> {
    if frames.is_empty() {
        return Err(format!("tile {tile} animates with no frames"));
    }
    let ticks: Vec<u64> = frames
        .iter()
        .map(|&(_, ms)| ((u64::from(ms) * u64::from(tick_hz) + 500) / 1000).max(1))
        .collect();
    let step = ticks.iter().copied().fold(0, gcd);
    let total: u64 = ticks.iter().map(|t| t / step).sum();
    if total > MAX_ANIMATION_FRAMES as u64 || step > u64::from(u32::MAX) {
        return Err(format!(
            "tile {tile}'s animation needs {total} even frames, more than {MAX_ANIMATION_FRAMES}"
        ));
    }
    let mut out = Vec::with_capacity(total as usize);
    for (&(frame, _), &t) in frames.iter().zip(&ticks) {
        for _ in 0..t / step {
            out.push(frame);
        }
    }
    Ok(TileAnimation {
        tile,
        frames: out,
        ticks_per_frame: step as u32,
    })
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Rounds a pixel offset to whole pixels, warning when it had a fraction.
pub(crate) fn whole_offset(
    name: &str,
    x: f64,
    y: f64,
    warnings: &mut Vec<String>,
) -> Result<(i32, i32), String> {
    let round = |v: f64| -> Result<i32, String> {
        let r = v.round();
        if !r.is_finite() || r.abs() > f64::from(1 << 30) {
            return Err(format!("layer {name}: offset {v} is out of range"));
        }
        Ok(r as i32)
    };
    let out = (round(x)?, round(y)?);
    if f64::from(out.0) != x || f64::from(out.1) != y {
        warnings.push(format!(
            "layer {name}: offset ({x}, {y}) rounded to whole pixels ({}, {})",
            out.0, out.1
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_resolve_inside_the_root() {
        assert_eq!(
            resolve("maps/a.tmx", "tiles.tsx").unwrap(),
            "maps/tiles.tsx"
        );
        assert_eq!(
            resolve("maps/a.tmx", "../art/./t.png").unwrap(),
            "art/t.png"
        );
        assert_eq!(resolve("a.tmx", "sub\\t.png").unwrap(), "sub/t.png");
        assert!(resolve("maps/a.tmx", "../../t.png").is_err());
        assert!(resolve("maps/a.tmx", "/etc/t.png").is_err());
        assert!(resolve("maps/a.tmx", "C:/t.png").is_err());
        assert!(resolve("maps/a.tmx", "..").is_err());
    }

    #[test]
    fn uneven_frames_repeat_to_one_step() {
        let anim = animation(0, &[(1, 100), (2, 50), (3, 17)], 60).unwrap();
        // 100 ms is 6 ticks, 50 is 3, 17 is 1: steps of 1 tick.
        assert_eq!(anim.ticks_per_frame, 1);
        assert_eq!(anim.frames.len(), 10);
        let even = animation(0, &[(1, 100), (2, 200)], 60).unwrap();
        assert_eq!((even.ticks_per_frame, even.frames), (6, vec![1, 2, 2]));
        assert!(animation(0, &[(1, 100_000), (2, 1)], 60).is_err());
        assert!(animation(0, &[], 60).is_err());
    }

    #[test]
    fn formats_come_from_extensions() {
        assert_eq!(MapFormat::from_path("a/b.TMX"), Some(MapFormat::Tmx));
        assert_eq!(MapFormat::from_path("b.tmj"), Some(MapFormat::Tmj));
        assert_eq!(MapFormat::from_path("w.ldtk"), Some(MapFormat::Ldtk));
        assert_eq!(MapFormat::from_path("a.world"), Some(MapFormat::World));
        assert_eq!(MapFormat::from_path("b.tsx"), None);
    }
}
