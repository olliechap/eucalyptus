//! `tilemap_*`: the project's cooked maps (TILE-04). List them, read a map's tile sets and
//! layers, read a rectangle of a layer, paint cells, and validate.
//!
//! It lives here behind the `tools` feature (build README rule 12); `euc_engine_mcp` registers
//! it. A map is a [`TileMapAsset`] saved as RON in a `.tilemap.ron` file under the project root,
//! named by its path from the root (`content/maps/town.tilemap.ron`). Every call reads the file
//! again, so a map changed on disk is what the next call sees. Painting needs `asset.write`:
//! it checks the whole map after the change ([`TileMapAsset::validate`]) and writes the file
//! only when it passes, through a temporary file so a failed write leaves the old map. Each
//! paint returns the cells it changed as they were, so painting them back undoes it. Nothing
//! here draws or needs a GPU.

use std::fs;
use std::path::{Component, Path, PathBuf};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value};

use crate::{TileId, TileMapAsset, EMPTY_TILE};

/// The ending a cooked map's file name has, for these tools.
pub const MAP_SUFFIX: &str = ".tilemap.ron";
/// The folder `tilemap_list` searches, from the project root.
pub const MAPS_DIR: &str = "content";
/// The most cells one `tilemap_read` returns.
pub const MAX_READ_CELLS: u64 = 4096;
/// The most cells one `tilemap_paint` writes.
pub const MAX_PAINT_CELLS: u64 = 65_536;
/// The most changed cells a paint returns as they were; past this, `previous` is cut short.
pub const MAX_PREVIOUS: usize = 4096;
/// The largest map file the tools read (64 MiB).
const MAX_MAP_BYTES: u64 = 64 << 20;
/// The most files `tilemap_list` looks at.
const MAX_LIST_FILES: usize = 4096;

/// The project's cooked maps.
pub struct TilemapSurface {
    root: PathBuf,
}

/// Which kind of layer a name found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerKind {
    /// A tile layer, by index into `map.layers`.
    Tiles(usize),
    /// A value layer, by index into `values`.
    Values(usize),
}

impl LayerKind {
    fn name(self) -> &'static str {
        match self {
            LayerKind::Tiles(_) => "tiles",
            LayerKind::Values(_) => "values",
        }
    }
}

/// A rectangle of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    col: u32,
    row: u32,
    width: u32,
    height: u32,
}

/// One cell to paint: a tile (or `None` for empty) or a value, and a flip.
struct Paint {
    col: i64,
    row: i64,
    tile: Option<u64>,
    flip: u8,
}

impl TilemapSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn resolve(&self, relative: &str, pointer: &str) -> Result<PathBuf, ToolError> {
        let lexical_ok = Path::new(relative)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if relative.is_empty() || !lexical_ok {
            return Err(ToolError::invalid(
                pointer,
                "use a path relative to the project root, without `..`",
            ));
        }
        if !relative.ends_with(MAP_SUFFIX) {
            return Err(ToolError::invalid(
                pointer,
                format!("a map's file name ends in `{MAP_SUFFIX}`"),
            ));
        }
        let full = self.root.join(relative);
        let (Ok(real), Ok(root)) = (full.canonicalize(), self.root.canonicalize()) else {
            return Err(ToolError::not_found(
                format!("map `{relative}`"),
                "Maps are `.tilemap.ron` files under the project root; tilemap_list lists them.",
            ));
        };
        if !real.starts_with(&root) {
            return Err(ToolError::invalid(
                pointer,
                "the path leaves the project root",
            ));
        }
        Ok(real)
    }

    fn load(&self, relative: &str) -> Result<(PathBuf, TileMapAsset), ToolError> {
        let path = self.resolve(relative, "/map")?;
        let asset = read_map(&path).map_err(ToolError::failed)?;
        Ok((path, asset))
    }

    fn list(&self) -> Value {
        let mut files = Vec::new();
        let mut stack = vec![self.root.join(MAPS_DIR)];
        let mut seen = 0usize;
        while let Some(dir) = stack.pop() {
            let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .collect();
            entries.sort();
            for path in entries {
                seen += 1;
                if seen > MAX_LIST_FILES {
                    break;
                }
                // `symlink_metadata`: a link is not followed, so a listing never leaves the root.
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.is_dir() {
                    stack.push(path);
                } else if meta.is_file()
                    && path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with(MAP_SUFFIX))
                {
                    files.push(path);
                }
            }
        }
        files.sort();
        let maps: Vec<Value> = files
            .iter()
            .map(|path| {
                let rel = relative_to(&self.root, path);
                match read_map(path) {
                    Ok(map) => json!({
                        "map": rel,
                        "width": map.width,
                        "height": map.height,
                        "tile_size": [map.tile_width, map.tile_height],
                        "layers": map.map.layers.len(),
                        "value_layers": map.values.len(),
                        "object_layers": map.map.objects.len(),
                    }),
                    Err(error) => json!({ "map": rel, "error": error }),
                }
            })
            .collect();
        json!({
            "dir": MAPS_DIR,
            "total": maps.len(),
            "truncated": seen > MAX_LIST_FILES,
            "maps": maps,
        })
    }

    fn info(&self, relative: &str) -> Result<Value, ToolError> {
        let (_, map) = self.load(relative)?;
        let tilesets: Vec<Value> = map
            .tilesets
            .iter()
            .enumerate()
            .map(|(index, set)| {
                json!({
                    "index": index,
                    "name": set.name,
                    "image": set.image,
                    "tiles": set.count,
                    "tile_size": [set.tile_width, set.tile_height],
                    "animations": set.animations.len(),
                })
            })
            .collect();
        let layers: Vec<Value> = map
            .map
            .layers
            .iter()
            .map(|layer| {
                let used = layer
                    .tiles
                    .tiles
                    .iter()
                    .filter(|&&t| t != EMPTY_TILE)
                    .count();
                json!({
                    "name": layer.name,
                    "size": [layer.tiles.width, layer.tiles.height],
                    "order": layer.order,
                    "tileset": layer.tileset,
                    "offset": [layer.offset.0, layer.offset.1],
                    "parallax": [layer.parallax.0, layer.parallax.1],
                    "hidden": layer.hidden,
                    "filled_cells": used,
                    "flipped": !layer.tiles.flips.is_empty(),
                })
            })
            .collect();
        let values: Vec<Value> = map
            .values
            .iter()
            .map(|layer| {
                json!({
                    "name": layer.name,
                    "size": [layer.width, layer.height],
                    "cell_size": [layer.cell_width, layer.cell_height],
                    "offset": [layer.offset.0, layer.offset.1],
                    "hidden": layer.hidden,
                })
            })
            .collect();
        let objects: Vec<Value> = map
            .map
            .objects
            .iter()
            .map(|layer| json!({ "name": layer.name, "objects": layer.objects.len() }))
            .collect();
        Ok(json!({
            "map": relative,
            "version": map.version,
            "width": map.width,
            "height": map.height,
            "tile_size": [map.tile_width, map.tile_height],
            "tilesets": tilesets,
            "layers": layers,
            "value_layers": values,
            "object_layers": objects,
            "properties": map.properties.keys().collect::<Vec<_>>(),
        }))
    }

    fn read(&self, args: &Args<'_>) -> Result<Value, ToolError> {
        let relative = args.required_str("map")?;
        let (_, map) = self.load(relative)?;
        let name = args.required_str("layer")?;
        let kind = find_layer(&map, name)?;
        let (width, height) = layer_size(&map, kind);
        let rect = rect_arg(args, width, height)?;
        let cells = u64::from(rect.width) * u64::from(rect.height);
        if cells > MAX_READ_CELLS {
            return Err(ToolError::invalid(
                "",
                format!(
                    "{}x{} is {cells} cells, more than the {MAX_READ_CELLS} one read returns; give `col`, `row`, `width` and `height` for a smaller rectangle",
                    rect.width, rect.height
                ),
            ));
        }
        let mut rows = Vec::with_capacity(rect.height as usize);
        let mut flips = Vec::new();
        let mut any_flip = false;
        for row in rect.row..rect.row + rect.height {
            let mut line = Vec::with_capacity(rect.width as usize);
            let mut flip_line = Vec::new();
            for col in rect.col..rect.col + rect.width {
                let (c, r) = (col as i32, row as i32);
                match kind {
                    LayerKind::Tiles(i) => {
                        let tiles = &map.map.layers[i].tiles;
                        line.push(tile_json(tiles.get(c, r).unwrap_or(EMPTY_TILE)));
                        let flip = tiles.flip(c, r);
                        any_flip |= flip != 0;
                        flip_line.push(flip);
                    }
                    LayerKind::Values(i) => {
                        line.push(json!(map.values[i].get(c, r).unwrap_or(0)));
                    }
                }
            }
            rows.push(Value::Array(line));
            flips.push(flip_line);
        }
        let mut out = json!({
            "map": relative,
            "layer": name,
            "kind": kind.name(),
            "col": rect.col,
            "row": rect.row,
            "width": rect.width,
            "height": rect.height,
            "rows": rows,
        });
        if any_flip {
            out["flips"] = json!(flips);
        }
        Ok(out)
    }

    fn paint(&self, args: &Args<'_>) -> Result<Value, ToolError> {
        let relative = args.required_str("map")?;
        let (path, mut map) = self.load(relative)?;
        let name = args.required_str("layer")?;
        let kind = find_layer(&map, name)?;
        let (width, height) = layer_size(&map, kind);
        let paints = paint_args(args, kind)?;
        if paints.is_empty() {
            return Err(ToolError::invalid(
                "",
                "give `cells`, `fill` or both: nothing to paint",
            ));
        }
        let mut previous = Vec::new();
        let mut changed = 0u64;
        for (index, paint) in paints.iter().enumerate() {
            let inside = paint.col >= 0
                && paint.row >= 0
                && paint.col < i64::from(width)
                && paint.row < i64::from(height);
            if !inside {
                return Err(ToolError::invalid(
                    format!("/cells/{index}"),
                    format!(
                        "cell {},{} is outside the {width}x{height} layer `{name}`",
                        paint.col, paint.row
                    ),
                ));
            }
            let (c, r) = (paint.col as i32, paint.row as i32);
            let before = match kind {
                LayerKind::Tiles(i) => {
                    let tiles = &mut map.map.layers[i].tiles;
                    let old = (tiles.get(c, r).unwrap_or(EMPTY_TILE), tiles.flip(c, r));
                    let tile = match paint.tile {
                        None => EMPTY_TILE,
                        Some(t) if t < u64::from(EMPTY_TILE) => t as TileId,
                        Some(t) => {
                            return Err(ToolError::invalid(
                                format!("/cells/{index}/tile"),
                                format!("tile {t} is not a tile id; null paints an empty cell"),
                            ))
                        }
                    };
                    tiles.set(c, r, tile);
                    tiles.set_flip(c, r, paint.flip);
                    (old != (tile, paint.flip)).then(
                        || json!({ "col": c, "row": r, "tile": tile_json(old.0), "flip": old.1 }),
                    )
                }
                LayerKind::Values(i) => {
                    let layer = &mut map.values[i];
                    let value = match paint.tile {
                        Some(v) if v <= 255 => v as u8,
                        _ => {
                            return Err(ToolError::invalid(
                                format!("/cells/{index}/tile"),
                                "a value layer's cells hold 0 to 255",
                            ))
                        }
                    };
                    let at = (r as u32 * layer.width + c as u32) as usize;
                    let old = layer.values[at];
                    layer.values[at] = value;
                    (old != value).then(|| json!({ "col": c, "row": r, "tile": old }))
                }
            };
            if let Some(cell) = before {
                changed += 1;
                if previous.len() < MAX_PREVIOUS {
                    previous.push(cell);
                }
            }
        }
        // A tile past its set's count, or a flip table that no longer fits, is refused here and
        // the file is left as it was.
        map.validate()
            .map_err(|err| ToolError::failed(format!("the painted map is not valid: {err}")))?;
        let dry_run = args.bool("dry_run").unwrap_or(false);
        let written = !dry_run && changed > 0;
        if written {
            write_map(&path, &map).map_err(ToolError::failed)?;
        }
        Ok(json!({
            "map": relative,
            "layer": name,
            "kind": kind.name(),
            "painted": paints.len(),
            "changed": changed,
            "written": written,
            "previous": previous,
            "previous_truncated": changed as usize > previous.len(),
        }))
    }

    fn validate(&self, relative: &str) -> Result<Value, ToolError> {
        let path = self.resolve(relative, "/map")?;
        Ok(match read_map(&path) {
            Ok(_) => json!({ "map": relative, "ok": true }),
            Err(error) => json!({ "map": relative, "ok": false, "error": error }),
        })
    }
}

fn relative_to(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// A map at `path`, a canonical path (no links left in it), read only if it is a regular file
/// of at most [`MAX_MAP_BYTES`] (TILE-13, as VOX-15's `read_regular`). The type and size are
/// checked on the opened handle, so the check and the read are of the same file. On unix the
/// open neither follows a link (`O_NOFOLLOW`) nor waits for a FIFO's writer (`O_NONBLOCK`), so a
/// FIFO is opened without blocking and refused by the handle check.
fn read_map(path: &Path) -> Result<TileMapAsset, String> {
    use std::io::Read;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let not_regular = || "the map is not a regular file".to_string();
    let too_large =
        || format!("the file is more than the {MAX_MAP_BYTES} bytes these tools read");
    let file = match options.open(path) {
        Ok(file) => file,
        // A link where the canonical path had none: it was swapped after the path resolved.
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(not_regular()),
        Err(e) => return Err(e.to_string()),
    };
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() {
        return Err(not_regular());
    }
    if meta.len() > MAX_MAP_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    // Still bounded: the file may grow after the check.
    file.take(MAX_MAP_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_MAP_BYTES {
        return Err(too_large());
    }
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    TileMapAsset::from_ron(&text).map_err(|e| e.to_string())
}

/// Writes `map` to `path` through a temp file beside it, created new (and, on unix, without
/// following a link), so a name already there, a link or not, is refused, never followed or
/// truncated (TILE-13). The temp file is removed if the write or the rename fails.
fn write_map(path: &Path, map: &TileMapAsset) -> Result<(), String> {
    use std::io::Write;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options
        .open(&temp)
        .map_err(|e| format!("the temp file {}: {e}", temp.display()))?;
    let written = file
        .write_all(map.to_ron().as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    written
        .and_then(|()| fs::rename(&temp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&temp);
            e.to_string()
        })
}

fn tile_json(tile: TileId) -> Value {
    if tile == EMPTY_TILE {
        Value::Null
    } else {
        json!(tile)
    }
}

fn find_layer(map: &TileMapAsset, name: &str) -> Result<LayerKind, ToolError> {
    if let Some(i) = map.map.layers.iter().position(|l| l.name == name) {
        return Ok(LayerKind::Tiles(i));
    }
    if let Some(i) = map.values.iter().position(|l| l.name == name) {
        return Ok(LayerKind::Values(i));
    }
    let names: Vec<&str> = map
        .map
        .layers
        .iter()
        .map(|l| l.name.as_str())
        .chain(map.values.iter().map(|l| l.name.as_str()))
        .collect();
    Err(ToolError::not_found(
        format!("layer `{name}`"),
        format!("the map's tile and value layers are: {}", names.join(", ")),
    ))
}

fn layer_size(map: &TileMapAsset, kind: LayerKind) -> (u32, u32) {
    match kind {
        LayerKind::Tiles(i) => {
            let t = &map.map.layers[i].tiles;
            (t.width, t.height)
        }
        LayerKind::Values(i) => (map.values[i].width, map.values[i].height),
    }
}

/// The rectangle `col`, `row`, `width`, `height` name, clipped to the layer; the whole layer
/// when none is given.
fn rect_arg(args: &Args<'_>, width: u32, height: u32) -> Result<Rect, ToolError> {
    let col = args.u64("col").unwrap_or(0);
    let row = args.u64("row").unwrap_or(0);
    if col >= u64::from(width.max(1)) || row >= u64::from(height.max(1)) {
        return Err(ToolError::invalid(
            "",
            format!("{col},{row} is outside the {width}x{height} layer"),
        ));
    }
    let w = args
        .u64("width")
        .unwrap_or(u64::from(width))
        .min(u64::from(width) - col);
    let h = args
        .u64("height")
        .unwrap_or(u64::from(height))
        .min(u64::from(height) - row);
    Ok(Rect {
        col: col as u32,
        row: row as u32,
        width: w as u32,
        height: h as u32,
    })
}

fn paint_args(args: &Args<'_>, kind: LayerKind) -> Result<Vec<Paint>, ToolError> {
    let mut out = Vec::new();
    let flip_of = |value: &Value, pointer: String| -> Result<u8, ToolError> {
        match value.get("flip") {
            None => Ok(0),
            Some(_) if matches!(kind, LayerKind::Values(_)) => Err(ToolError::invalid(
                pointer,
                "a value layer's cells have no flip",
            )),
            Some(flip) => flip
                .as_u64()
                .filter(|f| *f <= 7)
                .map(|f| f as u8)
                .ok_or_else(|| ToolError::invalid(pointer, "flip is 0 to 7")),
        }
    };
    let tile_of = |value: &Value, pointer: String| -> Result<Option<u64>, ToolError> {
        match value.get("tile") {
            Some(Value::Null) => Ok(None),
            Some(tile) => tile
                .as_u64()
                .map(Some)
                .ok_or_else(|| ToolError::invalid(pointer, "a tile id, or null for empty")),
            None => Err(ToolError::invalid(pointer, "`tile` is required")),
        }
    };
    if let Some(cells) = args.get("cells") {
        let cells = cells
            .as_array()
            .ok_or_else(|| ToolError::invalid("/cells", "an array of {col, row, tile}"))?;
        for (i, cell) in cells.iter().enumerate() {
            let at = format!("/cells/{i}");
            let col = cell.get("col").and_then(Value::as_i64);
            let row = cell.get("row").and_then(Value::as_i64);
            let (Some(col), Some(row)) = (col, row) else {
                return Err(ToolError::invalid(at, "each cell has `col` and `row`"));
            };
            out.push(Paint {
                col,
                row,
                tile: tile_of(cell, format!("{at}/tile"))?,
                flip: flip_of(cell, format!("{at}/flip"))?,
            });
        }
    }
    if let Some(fill) = args.get("fill") {
        let n = |key: &str| fill.get(key).and_then(Value::as_u64);
        let (Some(col), Some(row), Some(w), Some(h)) =
            (n("col"), n("row"), n("width"), n("height"))
        else {
            return Err(ToolError::invalid(
                "/fill",
                "a fill has `col`, `row`, `width`, `height` and `tile`",
            ));
        };
        let tile = tile_of(fill, "/fill/tile".into())?;
        let flip = flip_of(fill, "/fill/flip".into())?;
        if w.saturating_mul(h).saturating_add(out.len() as u64) > MAX_PAINT_CELLS {
            return Err(ToolError::invalid(
                "/fill",
                format!("one paint writes at most {MAX_PAINT_CELLS} cells"),
            ));
        }
        for r in row..row.saturating_add(h) {
            for c in col..col.saturating_add(w) {
                out.push(Paint {
                    col: c.min(i64::MAX as u64) as i64,
                    row: r.min(i64::MAX as u64) as i64,
                    tile,
                    flip,
                });
            }
        }
    }
    if out.len() as u64 > MAX_PAINT_CELLS {
        return Err(ToolError::invalid(
            "/cells",
            format!("one paint writes at most {MAX_PAINT_CELLS} cells"),
        ));
    }
    Ok(out)
}

impl AgentSurface for TilemapSurface {
    fn namespace(&self) -> &'static str {
        "tilemap"
    }

    fn summary(&self) -> &'static str {
        "The project's cooked 2D maps (.tilemap.ron): list them, read tile sets, layers and cells, paint tile and value layers, and validate."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let map = json!({ "type": "string", "minLength": 1, "description": "A map's path from the project root, ending in .tilemap.ron." });
        let layer = json!({ "type": "string", "minLength": 1, "description": "A tile layer's or value layer's name." });
        let cell = json!({ "type": "integer", "minimum": 0 });
        let tile = json!({ "type": ["integer", "null"], "minimum": 0, "maximum": 65534, "description": "A tile id in the layer's tile set, null for an empty cell; on a value layer, 0 to 255." });
        let flip = json!({ "type": "integer", "minimum": 0, "maximum": 7, "description": "1 flips x, 2 flips y, 4 swaps the diagonal." });
        vec![
            ToolDesc::new(
                "tilemap_list",
                "List maps",
                "Every .tilemap.ron file under content/, with its size in cells, tile size and layer counts, or why it does not load.",
                Permission::AssetRead,
            )
            .output(json!({"type": "object", "properties": {"dir": {"type": "string"}, "total": {"type": "integer"}, "truncated": {"type": "boolean"}, "maps": {"type": "array"}}, "required": ["dir", "total", "truncated", "maps"]}))
            .input(json!({ "type": "object", "properties": {}, "additionalProperties": false })),
            ToolDesc::new(
                "tilemap_info",
                "Describe a map",
                "A map's grid, its tile sets (index, name, image, tile count, tile size), its tile layers (size, draw order, tile set, offset, parallax, hidden, filled cells), value layers, object layers and property names.",
                Permission::AssetRead,
            )
            .output(json!({"type": "object", "properties": {"map": {"type": "string"}, "version": {"type": "integer"}, "width": {"type": "integer"}, "height": {"type": "integer"}, "tile_size": {"type": "array"}, "tilesets": {"type": "array"}, "layers": {"type": "array"}, "value_layers": {"type": "array"}, "object_layers": {"type": "array"}, "properties": {"type": "array"}}, "required": ["map", "width", "height", "tile_size", "tilesets", "layers", "value_layers", "object_layers"]}))
            .example("A town map", json!({ "map": "content/maps/town.tilemap.ron" }))
            .input(json!({
                "type": "object",
                "properties": { "map": map },
                "required": ["map"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "tilemap_read",
                "Read a layer's cells",
                "A rectangle of a tile or value layer, row by row from its top-left cell: tile ids (null for empty) and, when any is flipped, their flips; or values. At most 4096 cells; the whole layer when no rectangle is given and it fits.",
                Permission::AssetRead,
            )
            .output(json!({"type": "object", "properties": {"map": {"type": "string"}, "layer": {"type": "string"}, "kind": {"enum": ["tiles", "values"]}, "col": {"type": "integer"}, "row": {"type": "integer"}, "width": {"type": "integer"}, "height": {"type": "integer"}, "rows": {"type": "array"}, "flips": {"type": "array"}}, "required": ["map", "layer", "kind", "col", "row", "width", "height", "rows"]}))
            .example("The top-left 16 by 16 of the ground", json!({ "map": "content/maps/town.tilemap.ron", "layer": "ground", "col": 0, "row": 0, "width": 16, "height": 16 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "map": map,
                    "layer": layer,
                    "col": cell,
                    "row": cell,
                    "width": { "type": "integer", "minimum": 1 },
                    "height": { "type": "integer", "minimum": 1 }
                },
                "required": ["map", "layer"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "tilemap_paint",
                "Paint cells",
                "Paints cells of a tile or value layer, one by one (`cells`) or a rectangle (`fill`), at most 65,536 a call, checks the whole map and saves it. Returns the changed cells as they were, so painting them back undoes it. `dry_run` checks without saving.",
                Permission::AssetWrite,
            )
            .output(json!({"type": "object", "properties": {"map": {"type": "string"}, "layer": {"type": "string"}, "kind": {"enum": ["tiles", "values"]}, "painted": {"type": "integer"}, "changed": {"type": "integer"}, "written": {"type": "boolean"}, "previous": {"type": "array"}, "previous_truncated": {"type": "boolean"}}, "required": ["map", "layer", "kind", "painted", "changed", "written", "previous", "previous_truncated"]}))
            .example("Paint a path of two tiles", json!({ "map": "content/maps/town.tilemap.ron", "layer": "ground", "cells": [{ "col": 3, "row": 4, "tile": 12 }, { "col": 4, "row": 4, "tile": 12 }] }))
            .example("Clear a rectangle", json!({ "map": "content/maps/town.tilemap.ron", "layer": "decor", "fill": { "col": 0, "row": 0, "width": 4, "height": 2, "tile": null }, "dry_run": true }))
            .input(json!({
                "type": "object",
                "properties": {
                    "map": map,
                    "layer": layer,
                    "cells": {
                        "type": "array",
                        "maxItems": MAX_PAINT_CELLS,
                        "items": {
                            "type": "object",
                            "properties": { "col": cell, "row": cell, "tile": tile, "flip": flip },
                            "required": ["col", "row", "tile"],
                            "additionalProperties": false
                        }
                    },
                    "fill": {
                        "type": "object",
                        "properties": {
                            "col": cell,
                            "row": cell,
                            "width": { "type": "integer", "minimum": 1 },
                            "height": { "type": "integer", "minimum": 1 },
                            "tile": tile,
                            "flip": flip
                        },
                        "required": ["col", "row", "width", "height", "tile"],
                        "additionalProperties": false
                    },
                    "dry_run": { "type": "boolean" }
                },
                "required": ["map", "layer"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "tilemap_validate",
                "Validate a map",
                "Loads a map and checks every tile set, layer and object as the game would: ok, or the first problem.",
                Permission::AssetRead,
            )
            .output(json!({"type": "object", "properties": {"map": {"type": "string"}, "ok": {"type": "boolean"}, "error": {"type": "string"}}, "required": ["map", "ok"]}))
            .example("Check the town map", json!({ "map": "content/maps/town.tilemap.ron" }))
            .input(json!({
                "type": "object",
                "properties": { "map": map },
                "required": ["map"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "tilemap_list" => self.list(),
            "tilemap_info" => self.info(args.required_str("map")?)?,
            "tilemap_read" => self.read(&args)?,
            "tilemap_paint" => self.paint(&args)?,
            "tilemap_validate" => self.validate(args.required_str("map")?)?,
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
#[path = "agent_surface_tests.rs"]
mod tests;
