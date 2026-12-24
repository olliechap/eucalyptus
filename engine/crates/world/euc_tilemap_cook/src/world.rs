//! Worlds of maps (TILE-18): every map a Tiled `.world` file lists, or every level of an LDtk
//! world, placed where the world puts it and written as one chunked map. The streamed layers'
//! cells go from the imported maps straight into the file's chunks, so the world's layers may be
//! far larger than one map may import.
//!
//! Maps join by layer: a layer of the world is made of every map's layer with the same name,
//! tile set, order, offset within a cell, hidden flag and properties, in an order that keeps each
//! map's own. A map whose layers come in another order gets layers of its own rather than a
//! wrong draw order.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use euc_tilemap::{
    write_chunked_from, ChunkFill, ChunkOptions, LayerRef, MapLayer, MapObject, ObjectLayer,
    ObjectShape, PropertyValue, TileId, TileLayer, TileMapAsset, TileSet, TilemapError, ValueLayer,
    EMPTY_TILE, WORLD_MAPS_LAYER, WORLD_MAP_KIND,
};
use serde_json::Value;

use crate::ldtk::{arr, external, int, s, uint};
use crate::props::Props;
use crate::{
    check_size, ldtk, props, resolve, tiled, ImportError, ImportOptions, MapFormat, MAX_LAYERS,
    MAX_LAYER_CELLS, MAX_OBJECTS, MAX_TILESETS,
};

/// The most maps one world may place.
pub const MAX_WORLD_MAPS: usize = 1 << 16;
/// The most cells the maps of one world may hold together (512 M), counted as they import: the
/// assembly holds them all, at 2 or 3 bytes a tile cell, beside the file it writes.
pub const MAX_WORLD_CELLS: u64 = 1 << 29;
/// The largest side of a world, in pixels.
const MAX_SIDE_PX: i64 = 1 << 30;

/// A world written as one chunked map, and what the import left out or changed.
#[derive(Clone, Debug, PartialEq)]
pub struct AssembledWorld {
    /// The `.tilechunks` file.
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
}

/// One map where its world puts it.
struct Placed {
    name: String,
    /// The pixels `[x0, y0, x1, y1)` it covers in the world.
    rect: [i64; 4],
    /// Where its own origin is.
    at: (i64, i64),
    depth: i64,
    /// Its object ids are unique across the world.
    asset: TileMapAsset,
}

/// Reads one of a world's files by content path.
type Read<'a> = dyn Fn(&str) -> Result<Vec<u8>, String> + 'a;

/// The other files a world needs, by content path, read through `read`: the maps a `.world` file
/// lists and their tile sets, or an LDtk world's `.ldtkl` files.
pub(crate) fn world_files(
    path: &str,
    bytes: &[u8],
    world: Option<&str>,
    read: &Read<'_>,
) -> Result<BTreeMap<String, Vec<u8>>, ImportError> {
    let mut files = BTreeMap::new();
    let mut take = |file: &str| -> Result<bool, ImportError> {
        if files.contains_key(file) {
            return Ok(false);
        }
        let bytes = read(file).map_err(|m| ImportError::new(file, m))?;
        files.insert(file.to_string(), bytes);
        Ok(true)
    };
    match format_of(path)? {
        MapFormat::Ldtk => {
            let root = ldtk::parse(path, bytes)?;
            for level in ldtk_world(&root, world).map_err(|m| ImportError::new(path, m))? {
                if let Some(file) =
                    external(path, level.value).map_err(|m| ImportError::new(path, m))?
                {
                    take(&file)?;
                }
            }
        }
        _ => {
            let mut maps = Vec::new();
            for map in tiled_world(path, bytes)?.1 {
                if take(&map.path)? {
                    maps.push(map);
                }
            }
            for map in maps {
                let sets = tiled::dependencies(map.format, &map.path, &files[&map.path])?;
                for set in sets {
                    if let Entry::Vacant(file) = files.entry(set) {
                        let bytes =
                            read(file.key()).map_err(|m| ImportError::new(file.key(), m))?;
                        file.insert(bytes);
                    }
                }
            }
        }
    }
    Ok(files)
}

/// The content paths of the maps a Tiled `.world` file lists, in file order.
pub(crate) fn listed_maps(path: &str, bytes: &[u8]) -> Result<Vec<String>, ImportError> {
    let (_, maps) = tiled_world(path, bytes)?;
    Ok(maps.into_iter().map(|m| m.path).collect())
}

/// Imports every map of a world and writes them as one chunked map: the maps of a Tiled `.world`
/// file, or the levels of LDtk world `world` (`None` for a project with one). `files` holds the
/// maps and levels the world names and the maps' tile sets.
///
/// The map's top-left corner is the world's; [`WORLD_MAPS_LAYER`] lists the maps and says where
/// that corner is in the world's pixels. Two maps may overlap, but not fill the same cell of the
/// same layer.
pub fn assemble_world(
    path: &str,
    bytes: &[u8],
    world: Option<&str>,
    files: &BTreeMap<String, Vec<u8>>,
    options: &ImportOptions,
    chunks: &ChunkOptions,
) -> Result<AssembledWorld, ImportError> {
    let whole = |m: String| ImportError::new(path, m);
    chunks.validate().map_err(|e| whole(e.to_string()))?;
    let mut warnings = Vec::new();
    let (properties, placed) = match format_of(path)? {
        MapFormat::Ldtk => (
            Props::new(),
            place_ldtk(path, bytes, world, files, options, &mut warnings)?,
        ),
        _ => {
            if world.is_some() {
                return Err(whole("a .world file has one world, with no name".into()));
            }
            place_tiled(path, bytes, files, options, &mut warnings)?
        }
    };
    let bytes = join(properties, placed, chunks, &mut warnings).map_err(whole)?;
    Ok(AssembledWorld { bytes, warnings })
}

fn format_of(path: &str) -> Result<MapFormat, ImportError> {
    MapFormat::from_path(path)
        .filter(|f| matches!(f, MapFormat::World | MapFormat::Ldtk))
        .ok_or_else(|| ImportError::new(path, "not a .world or .ldtk file"))
}

fn file<'a>(
    path: &str,
    name: &str,
    files: &'a BTreeMap<String, Vec<u8>>,
) -> Result<&'a [u8], ImportError> {
    files
        .get(name)
        .map(Vec::as_slice)
        .ok_or_else(|| ImportError::new(path, format!("file {name} was not given")))
}

/// Cells and objects of the maps imported so far, against the world's limits.
#[derive(Default)]
struct Tally {
    cells: u64,
    objects: usize,
}

impl Tally {
    fn add(&mut self, asset: &TileMapAsset) -> Result<(), String> {
        let tiles = asset.map.layers.iter().map(|l| l.tiles.tiles.len());
        let values = asset.values.iter().map(|v| v.values.len());
        self.cells += tiles.chain(values).sum::<usize>() as u64;
        if self.cells > MAX_WORLD_CELLS {
            return Err(format!(
                "the world's maps hold more than {MAX_WORLD_CELLS} cells"
            ));
        }
        let objects = asset.map.objects.iter().map(|l| l.objects.len());
        self.objects += objects.sum::<usize>();
        if self.objects > MAX_OBJECTS {
            return Err(format!("the world holds more than {MAX_OBJECTS} objects"));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// Tiled.

/// A map a `.world` file lists.
struct Listed {
    path: String,
    format: MapFormat,
    at: (i64, i64),
}

fn tiled_world(path: &str, bytes: &[u8]) -> Result<(Props, Vec<Listed>), ImportError> {
    check_size(path, bytes)?;
    let read = || -> Result<(Props, Vec<Listed>), String> {
        let root: Value = serde_json::from_slice(bytes).map_err(|e| format!("JSON: {e}"))?;
        if !root.is_object() || (root.get("type").is_some() && s(&root, "type") != "world") {
            return Err("not a Tiled world".into());
        }
        if !arr(&root, "patterns")?.is_empty() {
            return Err(
                "the world finds its maps by file name patterns, which are not imported; list \
                 them under \"maps\""
                    .into(),
            );
        }
        let entries = arr(&root, "maps")?;
        check_maps(entries.len())?;
        let mut out = Vec::with_capacity(entries.len());
        for entry in entries {
            let name = s(entry, "fileName");
            let format = MapFormat::from_path(name)
                .filter(|f| matches!(f, MapFormat::Tmx | MapFormat::Tmj))
                .ok_or_else(|| format!("map {name:?} is not a .tmx or .tmj file"))?;
            out.push(Listed {
                path: resolve(path, name)?,
                format,
                at: (int(entry, "x")?, int(entry, "y")?),
            });
        }
        Ok((props::from_json(&root)?, out))
    };
    read().map_err(|m| ImportError::new(path, m))
}

fn check_maps(count: usize) -> Result<(), String> {
    match count {
        0 => Err("the world has no maps".into()),
        n if n > MAX_WORLD_MAPS => Err(format!("{n} maps is more than {MAX_WORLD_MAPS}")),
        _ => Ok(()),
    }
}

fn place_tiled(
    path: &str,
    bytes: &[u8],
    files: &BTreeMap<String, Vec<u8>>,
    options: &ImportOptions,
    warnings: &mut Vec<String>,
) -> Result<(Props, Vec<Placed>), ImportError> {
    let (properties, maps) = tiled_world(path, bytes)?;
    // The maps' own rectangles take the first ids.
    let mut next = maps.len() as u32 + 1;
    let mut tally = Tally::default();
    let mut out = Vec::with_capacity(maps.len());
    for map in maps {
        let bytes = file(path, &map.path, files)?;
        let (mut imported, b) = tiled::import_bounded(&map.path, bytes, files, options)?;
        let asset = &mut imported.asset;
        tally
            .add(asset)
            .map_err(|m| ImportError::new(&map.path, m))?;
        renumber(asset, &mut next);
        warnings.extend(
            imported
                .warnings
                .iter()
                .map(|w| format!("{}: {w}", map.path)),
        );
        let (tw, th) = (i64::from(asset.tile_width), i64::from(asset.tile_height));
        let rect = placed_rect(
            map.at,
            [
                b[0].saturating_mul(tw),
                b[1].saturating_mul(th),
                b[2].saturating_mul(tw),
                b[3].saturating_mul(th),
            ],
        )
        .map_err(|m| ImportError::new(&map.path, m))?;
        out.push(Placed {
            name: map.path,
            rect,
            at: map.at,
            depth: 0,
            asset: imported.asset,
        });
    }
    Ok((properties, out))
}

/// Moves a map's rectangle to `at`, refusing one too far away for the sums that follow.
fn placed_rect(at: (i64, i64), r: [i64; 4]) -> Result<[i64; 4], String> {
    let far = |v: i64| !(-MAX_SIDE_PX..=MAX_SIDE_PX).contains(&v);
    if far(at.0) || far(at.1) || r.iter().any(|&v| far(v)) {
        return Err(format!(
            "placed at ({}, {}), more than {MAX_SIDE_PX} pixels away or across",
            at.0, at.1
        ));
    }
    Ok([at.0 + r[0], at.1 + r[1], at.0 + r[2], at.1 + r[3]])
}

/// Gives a map's objects ids from `next` on, and its references with them. A reference to an
/// object that did not import becomes 0, which Tiled writes for none.
fn renumber(asset: &mut TileMapAsset, next: &mut u32) {
    let mut ids = BTreeMap::new();
    for object in asset.map.objects.iter_mut().flat_map(|l| &mut l.objects) {
        ids.insert(object.id, *next);
        object.id = *next;
        *next += 1;
    }
    let fix = |props: &mut Props| {
        for value in props.values_mut() {
            if let PropertyValue::Object(id) = value {
                *id = ids.get(id).copied().unwrap_or(0);
            }
        }
    };
    fix(&mut asset.properties);
    for layer in &mut asset.map.layers {
        fix(&mut layer.properties);
    }
    for layer in &mut asset.map.objects {
        fix(&mut layer.properties);
        for object in &mut layer.objects {
            fix(&mut object.properties);
        }
    }
}

// ---------------------------------------------------------------------------------------
// LDtk.

/// A level of an LDtk world and where the world's layout puts it.
struct Level<'a> {
    value: &'a Value,
    at: (i64, i64),
}

/// The levels of `world`, or of the only world a project has.
fn ldtk_world<'a>(root: &'a Value, world: Option<&str>) -> Result<Vec<Level<'a>>, String> {
    let worlds = arr(root, "worlds")?;
    let holder = match world {
        Some(name) => worlds
            .iter()
            .find(|w| s(w, "identifier") == name)
            .ok_or_else(|| format!("the project has no world {name:?}"))?,
        None => match worlds {
            [] => root,
            [one] => one,
            _ => {
                let names: Vec<&str> = worlds.iter().map(|w| s(w, "identifier")).collect();
                return Err(format!(
                    "the project has several worlds; name one of {}",
                    names.join(", ")
                ));
            }
        },
    };
    let levels = arr(holder, "levels")?;
    check_maps(levels.len())?;
    let layout = s(holder, "worldLayout");
    // A linear layout writes no positions: each level follows the one before it.
    let mut along = 0i64;
    levels
        .iter()
        .map(|value| {
            let at = match layout {
                "LinearHorizontal" => (along, 0),
                "LinearVertical" => (0, along),
                _ => (int(value, "worldX")?, int(value, "worldY")?),
            };
            let side = if layout == "LinearVertical" {
                "pxHei"
            } else {
                "pxWid"
            };
            along += i64::from(uint(value, side)?);
            Ok(Level { value, at })
        })
        .collect()
}

fn place_ldtk(
    path: &str,
    bytes: &[u8],
    world: Option<&str>,
    files: &BTreeMap<String, Vec<u8>>,
    options: &ImportOptions,
    warnings: &mut Vec<String>,
) -> Result<Vec<Placed>, ImportError> {
    let here = |m: String| ImportError::new(path, m);
    let root = ldtk::parse(path, bytes)?;
    let levels = ldtk_world(&root, world).map_err(here)?;
    // A level saved apart is read when it is needed and dropped again: one may be large.
    let load = |level: &Value| -> Result<Option<Value>, ImportError> {
        match external(path, level).map_err(here)? {
            Some(name) => ldtk::parse(&name, file(path, &name, files)?).map(Some),
            None => Ok(None),
        }
    };
    // Every entity is numbered first, after the levels' own rectangles, so a reference to
    // another level's entity resolves.
    let mut ids = BTreeMap::new();
    for level in &levels {
        let loaded = load(level.value)?;
        let value = loaded.as_ref().unwrap_or(level.value);
        ldtk::number_entities(value, levels.len() as u32 + 1, &mut ids).map_err(here)?;
    }
    let mut tally = Tally::default();
    let mut out = Vec::with_capacity(levels.len());
    for level in &levels {
        let name = s(level.value, "identifier");
        let inside = |m: String| here(format!("level {name}: {m}"));
        let loaded = load(level.value)?;
        let value = loaded.as_ref().unwrap_or(level.value);
        let imported = ldtk::convert(path, &root, value, &ids, options).map_err(inside)?;
        tally.add(&imported.asset).map_err(inside)?;
        warnings.extend(
            imported
                .warnings
                .iter()
                .map(|w| format!("level {name}: {w}")),
        );
        let size = |key| uint(level.value, key).map(i64::from).map_err(inside);
        let rect = placed_rect(level.at, [0, 0, size("pxWid")?, size("pxHei")?]).map_err(inside)?;
        out.push(Placed {
            name: name.to_string(),
            rect,
            at: level.at,
            depth: match level.value.get("worldDepth") {
                None | Some(Value::Null) => 0,
                Some(_) => int(level.value, "worldDepth").map_err(inside)?,
            },
            asset: imported.asset,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Joining.

/// One map's cells in a layer of the world: tiles and their flips, or values.
struct Part {
    /// The map, by its place in the world's list.
    map: usize,
    /// The part's top-left cell in the world's layer.
    at: (u32, u32),
    size: (u32, u32),
    tiles: Vec<TileId>,
    flips: Vec<u8>,
    values: Vec<u8>,
}

/// A layer of the world: a map's layer without its cells, and every part it is made of.
struct Joined<L> {
    layer: L,
    parts: Vec<Part>,
}

/// Puts `part` in the first layer after `last` that `same` accepts, or in a new one right after
/// `last`; returns that layer's place. Taking one map's layers in turn so keeps their order.
fn place<L>(
    out: &mut Vec<Joined<L>>,
    last: Option<usize>,
    layer: L,
    part: Option<Part>,
    same: impl Fn(&Joined<L>, &L) -> bool,
) -> usize {
    let from = last.map_or(0, |i| i + 1);
    let found = out[from..].iter().position(|j| same(j, &layer));
    let at = found.map_or(from, |i| from + i);
    if found.is_none() {
        let parts = Vec::new();
        out.insert(at, Joined { layer, parts });
    }
    out[at].parts.extend(part);
    at
}

/// The world's grid and corner, for turning a layer's place into cells.
struct Frame {
    /// The corner of the world in its own pixels.
    origin: (i64, i64),
    /// The world's size in pixels.
    size: (i64, i64),
}

/// Where a layer goes: the offset its world layer has, its size in cells, and the first cell.
struct Spot {
    offset: (i32, i32),
    size: (u32, u32),
    at: (u32, u32),
}

impl Frame {
    /// The world layer of `cell`-pixel cells that a layer with its corner at `px` (world pixels)
    /// falls on the grid of.
    fn spot(&self, px: (i64, i64), cell: (u32, u32)) -> Spot {
        let axis = |px: i64, origin: i64, cell: u32, size: i64| {
            let (cell, from) = (i64::from(cell), px - origin);
            let rem = from.rem_euclid(cell);
            let across = (size - rem).max(0) as u64;
            (
                rem as i32,
                across.div_ceil(cell as u64) as u32,
                from.div_euclid(cell) as u32,
            )
        };
        let x = axis(px.0, self.origin.0, cell.0, self.size.0);
        let y = axis(px.1, self.origin.1, cell.1, self.size.1);
        Spot {
            offset: (x.0, y.0),
            size: (x.1, y.1),
            at: (x.2, y.2),
        }
    }
}

fn no_parallax(layer: &MapLayer) -> bool {
    layer.parallax == (1.0, 1.0)
}

/// The world's grid: the first map's with tile layers, which every such map must share, else the
/// first map's.
fn grid(maps: &[Placed]) -> Result<(u32, u32), String> {
    let size = |m: &Placed| (m.asset.tile_width, m.asset.tile_height);
    let mut tiled = maps.iter().filter(|m| !m.asset.map.layers.is_empty());
    let Some(first) = tiled.next() else {
        return Ok(size(&maps[0]));
    };
    match tiled.find(|m| size(m) != size(first)) {
        Some(other) => Err(format!(
            "map {} has {}x{} tiles and map {} {}x{}; a world has one grid",
            first.name,
            size(first).0,
            size(first).1,
            other.name,
            size(other).0,
            size(other).1
        )),
        None => Ok(size(first)),
    }
}

/// The rectangle of every map and of every layer that joins the world's, grown from the maps'
/// corner by whole tiles, so a map on the grid of the world's corner stays on it.
fn frame(maps: &[Placed], tile: (u32, u32)) -> Result<Frame, String> {
    let mut r = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    let mut grow = |b: [i64; 4]| {
        r = [
            r[0].min(b[0]),
            r[1].min(b[1]),
            r[2].max(b[2]),
            r[3].max(b[3]),
        ];
    };
    for map in maps {
        grow(map.rect);
    }
    let corner = (r[0], r[1]);
    let mut grow = |b: [i64; 4]| {
        r = [
            r[0].min(b[0]),
            r[1].min(b[1]),
            r[2].max(b[2]),
            r[3].max(b[3]),
        ];
    };
    for map in maps {
        let mut layer = |offset: (i32, i32), size: (u32, u32), cell: (u32, u32)| {
            if size.0 > 0 && size.1 > 0 {
                let x = map.at.0 + i64::from(offset.0);
                let y = map.at.1 + i64::from(offset.1);
                let (w, h) = (
                    i64::from(size.0) * i64::from(cell.0),
                    i64::from(size.1) * i64::from(cell.1),
                );
                grow([x, y, x.saturating_add(w), y.saturating_add(h)]);
            }
        };
        for l in map.asset.map.layers.iter().filter(|l| no_parallax(l)) {
            layer(l.offset, (l.tiles.width, l.tiles.height), tile);
        }
        for v in &map.asset.values {
            layer(v.offset, (v.width, v.height), (v.cell_width, v.cell_height));
        }
    }
    let whole =
        |out: i64, tile: u32| (out as u64).div_ceil(u64::from(tile)) as i64 * i64::from(tile);
    let origin = (
        corner.0 - whole(corner.0 - r[0], tile.0),
        corner.1 - whole(corner.1 - r[1], tile.1),
    );
    let size = (r[2] - origin.0, r[3] - origin.1);
    if size.0 > MAX_SIDE_PX || size.1 > MAX_SIDE_PX {
        return Err(format!(
            "the world is {}x{} pixels, more than {MAX_SIDE_PX} on a side",
            size.0, size.1
        ));
    }
    Ok(Frame { origin, size })
}

/// The maps' tile sets as the world's: equal ones once, in the order the maps use them.
#[derive(Default)]
struct Sets {
    sets: Vec<TileSet>,
    by_name: BTreeMap<String, Vec<u16>>,
}

impl Sets {
    fn index(&mut self, set: TileSet) -> Result<u16, String> {
        let named = self.by_name.entry(set.name.clone()).or_default();
        if let Some(&i) = named.iter().find(|&&i| self.sets[usize::from(i)] == set) {
            return Ok(i);
        }
        if self.sets.len() == MAX_TILESETS {
            return Err(format!("more than {MAX_TILESETS} tile sets"));
        }
        let index = self.sets.len() as u16;
        named.push(index);
        self.sets.push(set);
        Ok(index)
    }
}

/// The property that tells an LDtk depth other than 0 apart, on what comes from it.
const DEPTH: &str = "world_depth";

fn with_depth(mut props: Props, depth: i64) -> Props {
    if depth != 0 {
        props.insert(DEPTH.to_string(), PropertyValue::Int(depth));
    }
    props
}

fn join(
    properties: Props,
    mut maps: Vec<Placed>,
    chunks: &ChunkOptions,
    warnings: &mut Vec<String>,
) -> Result<Vec<u8>, String> {
    let tile = grid(&maps)?;
    let frame = frame(&maps, tile)?;
    let mut world = TileMapAsset::new(
        tile.0,
        tile.1,
        (frame.size.0 as u64).div_ceil(u64::from(tile.0)) as u32,
        (frame.size.1 as u64).div_ceil(u64::from(tile.1)) as u32,
    );
    world.properties = properties;
    let mut listing = ObjectLayer::new(WORLD_MAPS_LAYER, 0);
    listing.properties = Props::from([
        ("x".to_string(), PropertyValue::Int(frame.origin.0)),
        ("y".to_string(), PropertyValue::Int(frame.origin.1)),
    ]);

    let mut sets = Sets::default();
    // The world's layers by draw order, then by depth.
    let mut tiles: BTreeMap<(i16, i64), Vec<Joined<MapLayer>>> = BTreeMap::new();
    let mut values: BTreeMap<i64, Vec<Joined<ValueLayer>>> = BTreeMap::new();
    let mut objects: BTreeMap<(i16, i64), Vec<Joined<ObjectLayer>>> = BTreeMap::new();
    let mut names = Vec::with_capacity(maps.len());
    for (index, map) in maps.iter_mut().enumerate() {
        let depth = map.depth;
        let at = (map.at.0 - frame.origin.0, map.at.1 - frame.origin.1);
        listing
            .objects
            .push(map_object(index, map, frame.origin, depth));
        names.push(std::mem::take(&mut map.name));

        let mut set_of = Vec::with_capacity(map.asset.tilesets.len());
        for set in std::mem::take(&mut map.asset.tilesets) {
            set_of.push(sets.index(set)?);
        }
        if at.0.rem_euclid(i64::from(tile.0)) != 0 || at.1.rem_euclid(i64::from(tile.1)) != 0 {
            warnings.push(format!(
                "{}: not on the tile grid of the world's corner, so its layers stay apart from \
                 the other maps'",
                names[index]
            ));
        }
        let mut last = BTreeMap::new();
        for mut layer in std::mem::take(&mut map.asset.map.layers) {
            let block = (layer.order, depth);
            let out = tiles.entry(block).or_default();
            let last = last.entry(block).or_insert(None);
            layer.tileset = set_of
                .get(usize::from(layer.tileset))
                .copied()
                .unwrap_or_default();
            layer.properties = with_depth(layer.properties, depth);
            let cells = std::mem::replace(&mut layer.tiles, TileLayer::filled(0, 0, EMPTY_TILE));
            if !no_parallax(&layer) {
                // It moves against the view, so it stays this map's own, placed where it looks
                // as it did when the map's corner was the view's origin.
                let along = |o: i32, at: i64, p: f32| {
                    o.saturating_add((at as f64 * f64::from(p)).round() as i32)
                };
                layer.offset = (
                    along(layer.offset.0, at.0, layer.parallax.0),
                    along(layer.offset.1, at.1, layer.parallax.1),
                );
                (layer.tiles.width, layer.tiles.height) = (cells.width, cells.height);
                let part = tile_part(index, (0, 0), cells);
                *last = Some(place(out, *last, layer, Some(part), |_, _| false));
                continue;
            }
            let px = (
                map.at.0 + i64::from(layer.offset.0),
                map.at.1 + i64::from(layer.offset.1),
            );
            let spot = frame.spot(px, tile);
            layer.offset = spot.offset;
            (layer.tiles.width, layer.tiles.height) = spot.size;
            let holds = cells.tiles.iter().any(|&t| t != EMPTY_TILE);
            if !holds && out.iter().any(|j| j.layer.name == layer.name) {
                continue; // nothing to add, and its set is only the import's default
            }
            let part = holds.then(|| tile_part(index, spot.at, cells));
            let set = layer.tileset;
            let to = place(out, *last, layer, part, |a, b| {
                let (parts, a) = (&a.parts, &a.layer);
                (&a.name, a.offset, a.hidden, &a.properties)
                    == (&b.name, b.offset, b.hidden, &b.properties)
                    && (a.tileset == b.tileset || parts.is_empty())
                    && no_parallax(a)
            });
            out[to].layer.tileset = set;
            *last = Some(to);
        }

        let out = values.entry(depth).or_default();
        let mut last = None;
        for mut layer in std::mem::take(&mut map.asset.values) {
            let px = (
                map.at.0 + i64::from(layer.offset.0),
                map.at.1 + i64::from(layer.offset.1),
            );
            let spot = frame.spot(px, (layer.cell_width, layer.cell_height));
            let whole = (layer.width, layer.height);
            layer.offset = spot.offset;
            (layer.width, layer.height) = spot.size;
            layer.properties = with_depth(layer.properties, depth);
            let part = Part {
                map: index,
                at: spot.at,
                size: whole,
                tiles: Vec::new(),
                flips: Vec::new(),
                values: std::mem::take(&mut layer.values),
            };
            last = Some(place(out, last, layer, Some(part), |a, b| a.layer == *b));
        }

        let mut last = BTreeMap::new();
        for mut layer in std::mem::take(&mut map.asset.map.objects) {
            let block = (layer.order, depth);
            layer.properties = with_depth(layer.properties, depth);
            let mut moved = std::mem::take(&mut layer.objects);
            for object in &mut moved {
                object.x = (f64::from(object.x) + at.0 as f64) as f32;
                object.y = (f64::from(object.y) + at.1 as f64) as f32;
                if let ObjectShape::Tile { set, .. } = &mut object.shape {
                    *set = set_of.get(usize::from(*set)).copied().unwrap_or_default();
                }
            }
            let last = last.entry(block).or_insert(None);
            let out = objects.entry(block).or_default();
            let to = place(out, *last, layer, None, |a, b| {
                let a = &a.layer;
                (&a.name, a.hidden, &a.properties) == (&b.name, b.hidden, &b.properties)
            });
            out[to].layer.objects.append(&mut moved);
            *last = Some(to);
        }
    }
    drop(maps);
    world.tilesets = sets.sets;
    world.map.push_objects(listing);
    for joined in objects.into_values().flatten() {
        world.map.push_objects(joined.layer);
    }

    write(
        world,
        tiles.into_values().flatten().collect(),
        values.into_values().flatten().collect(),
        chunks,
        &names,
    )
}

fn tile_part(map: usize, at: (u32, u32), cells: TileLayer) -> Part {
    Part {
        map,
        at,
        size: (cells.width, cells.height),
        tiles: cells.tiles,
        flips: cells.flips,
        values: Vec::new(),
    }
}

/// Map `index` as a rectangle on [`WORLD_MAPS_LAYER`], its id one past its index.
fn map_object(index: usize, map: &mut Placed, origin: (i64, i64), depth: i64) -> MapObject {
    let [x0, y0, x1, y1] = map.rect;
    let mut object = MapObject::new(
        index as u32 + 1,
        WORLD_MAP_KIND,
        (x0 - origin.0) as f32,
        (y0 - origin.1) as f32,
        ObjectShape::Rect {
            width: (x1 - x0) as f32,
            height: (y1 - y0) as f32,
        },
    );
    object.name = map.name.clone();
    object.properties = with_depth(std::mem::take(&mut map.asset.properties), depth);
    object
}

/// A layer's parts, and which of them each chunk of it meets.
struct Source {
    name: String,
    parts: Vec<Part>,
    by_chunk: BTreeMap<(u32, u32), Vec<u32>>,
}

impl Source {
    fn new(name: &str, parts: Vec<Part>, chunk: u32) -> Self {
        let mut by_chunk: BTreeMap<(u32, u32), Vec<u32>> = BTreeMap::new();
        for (i, p) in parts.iter().enumerate() {
            if p.size.0 == 0 || p.size.1 == 0 {
                continue;
            }
            for cy in p.at.1 / chunk..=(p.at.1 + p.size.1 - 1) / chunk {
                for cx in p.at.0 / chunk..=(p.at.0 + p.size.0 - 1) / chunk {
                    by_chunk.entry((cx, cy)).or_default().push(i as u32);
                }
            }
        }
        Self {
            name: name.to_string(),
            parts,
            by_chunk,
        }
    }

    /// Fills `out` from the parts `which` names; a cell two maps fill is refused.
    fn fill(&self, which: &[u32], out: ChunkFill<'_>, names: &[String]) -> Result<(), String> {
        for part in which.iter().map(|&i| &self.parts[i as usize]) {
            let (x0, x1) = (
                part.at.0.max(out.at.0),
                (part.at.0 + part.size.0).min(out.at.0 + out.size.0),
            );
            let (y0, y1) = (
                part.at.1.max(out.at.1),
                (part.at.1 + part.size.1).min(out.at.1 + out.size.1),
            );
            for y in y0..y1 {
                for x in x0..x1 {
                    let from =
                        (y - part.at.1) as usize * part.size.0 as usize + (x - part.at.0) as usize;
                    let to = ((y - out.at.1) * out.size.0 + x - out.at.0) as usize;
                    let filled = match out.layer {
                        LayerRef::Tile(_) => {
                            let tile = part.tiles[from];
                            if tile == EMPTY_TILE {
                                continue;
                            }
                            if let Some(&flip) = part.flips.get(from) {
                                out.flips[to] = flip;
                            }
                            std::mem::replace(&mut out.tiles[to], tile) != EMPTY_TILE
                        }
                        LayerRef::Value(_) => {
                            let value = part.values[from];
                            if value == 0 {
                                continue;
                            }
                            std::mem::replace(&mut out.values[to], value) != 0
                        }
                    };
                    if filled {
                        return Err(format!(
                            "map {} fills cell ({x}, {y}) of the world's layer {}, which another \
                             map already fills",
                            names[part.map], self.name
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// The whole layer, for one that does not stream.
    fn whole(
        &self,
        layer: LayerRef,
        size: (u32, u32),
        flips: bool,
        names: &[String],
    ) -> Result<(TileLayer, Vec<u8>), String> {
        let cells = size.0 as usize * size.1 as usize;
        let is_tile = matches!(layer, LayerRef::Tile(_));
        let mut tiles = vec![EMPTY_TILE; if is_tile { cells } else { 0 }];
        let mut flip = vec![0; if flips { cells } else { 0 }];
        let mut values = vec![0; if is_tile { 0 } else { cells }];
        let all: Vec<u32> = (0..self.parts.len() as u32).collect();
        let out = ChunkFill {
            layer,
            at: (0, 0),
            size,
            tiles: &mut tiles,
            flips: &mut flip,
            values: &mut values,
        };
        self.fill(&all, out, names)?;
        let tiles = TileLayer {
            width: size.0,
            height: size.1,
            tiles,
            flips: flip,
        };
        Ok((tiles, values))
    }
}

/// Whether a layer of `size` cells that `can` stream does; one that does not is counted against
/// what the meta may hold.
fn streams(
    name: &str,
    size: (u32, u32),
    can: bool,
    min: u32,
    kept: &mut u64,
) -> Result<bool, String> {
    let cells = u64::from(size.0) * u64::from(size.1);
    if can && cells >= u64::from(min) {
        return Ok(true);
    }
    *kept += cells;
    if *kept > MAX_LAYER_CELLS {
        return Err(format!(
            "layer {name} ({}x{} cells) does not stream, and the layers that do not hold more \
             than {MAX_LAYER_CELLS} cells together",
            size.0, size.1
        ));
    }
    Ok(false)
}

/// Fills in the layers that stay whole, and writes the file with the rest in chunks.
fn write(
    mut world: TileMapAsset,
    tiles: Vec<Joined<MapLayer>>,
    values: Vec<Joined<ValueLayer>>,
    chunks: &ChunkOptions,
    names: &[String],
) -> Result<Vec<u8>, String> {
    let count = tiles.len() + values.len();
    if count > MAX_LAYERS {
        return Err(format!(
            "the maps' layers join into {count} layers, more than {MAX_LAYERS}"
        ));
    }
    let (chunk, min) = (u32::from(chunks.chunk_cells), chunks.min_layer_cells);
    let mut kept = 0u64;
    let mut streamed = Vec::new();
    let mut sources = BTreeMap::new();
    // Pushed in draw order, so a layer's place here is its index in the map.
    for (i, joined) in tiles.into_iter().enumerate() {
        let (mut layer, key) = (joined.layer, LayerRef::Tile(i as u16));
        let size = (layer.tiles.width, layer.tiles.height);
        let flips = joined.parts.iter().any(|p| !p.flips.is_empty());
        let source = Source::new(&layer.name, joined.parts, chunk);
        if streams(&layer.name, size, no_parallax(&layer), min, &mut kept)? {
            streamed.push((key, flips));
            sources.insert(key, source);
        } else {
            layer.tiles = source.whole(key, size, flips, names)?.0;
        }
        world.map.push(layer);
    }
    for (i, joined) in values.into_iter().enumerate() {
        let (mut layer, key) = (joined.layer, LayerRef::Value(i as u16));
        let size = (layer.width, layer.height);
        let can = (layer.cell_width, layer.cell_height) == (world.tile_width, world.tile_height);
        let source = Source::new(&layer.name, joined.parts, chunk);
        if streams(&layer.name, size, can, min, &mut kept)? {
            streamed.push((key, false));
            sources.insert(key, source);
        } else {
            layer.values = source.whole(key, size, false, names)?.1;
        }
        world.values.push(layer);
    }
    let mut fill = |out: ChunkFill<'_>| {
        let source = &sources[&out.layer];
        match source.by_chunk.get(&(out.at.0 / chunk, out.at.1 / chunk)) {
            Some(which) => source.fill(which, out, names).map_err(TilemapError::Chunks),
            None => Ok(()),
        }
    };
    write_chunked_from(&world, &streamed, chunks.chunk_cells, &mut fill).map_err(|e| e.to_string())
}
