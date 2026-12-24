//! LDtk projects (`.ldtk`, JSON): one level at a time, with its `.ldtkl` file when the project
//! saves levels apart. Tiles and auto-layer layers become tile layers (one per stacking depth),
//! IntGrid layers value layers, entity layers object layers.

use std::collections::BTreeMap;

use euc_tilemap::{
    MapLayer, MapObject, ObjectLayer, ObjectShape, PropertyValue, TileLayer, TileMapAsset, TileSet,
    ValueLayer, EMPTY_TILE, FLIP_X, FLIP_Y,
};
use serde_json::Value;

use crate::props::{json_member, Props};
use crate::{
    check_size, marked, resolve, tile_flags, ImportError, ImportOptions, Imported, MAX_LAYERS,
    MAX_LAYER_CELLS, MAX_MAP_CELLS, MAX_OBJECTS, MAX_TILESETS,
};

/// Deepest stack of tiles on one cell that becomes layers.
const MAX_STACK: usize = 64;

pub(crate) fn parse(path: &str, bytes: &[u8]) -> Result<Value, ImportError> {
    check_size(path, bytes)?;
    let root: Value =
        serde_json::from_slice(bytes).map_err(|e| ImportError::new(path, format!("JSON: {e}")))?;
    if !root.is_object() {
        return Err(ImportError::new(path, "not an LDtk project"));
    }
    Ok(root)
}

/// Every level of the project, across its worlds, in file order.
fn levels(root: &Value) -> Result<Vec<&Value>, String> {
    let mut out: Vec<&Value> = arr(root, "levels")?.iter().collect();
    for world in arr(root, "worlds")? {
        out.extend(arr(world, "levels")?);
    }
    Ok(out)
}

fn find_level<'a>(root: &'a Value, level: &str) -> Result<&'a Value, String> {
    let all = levels(root)?;
    let mut found = all.into_iter().filter(|l| s(l, "identifier") == level);
    let first = found
        .next()
        .ok_or_else(|| format!("the project has no level {level:?}"))?;
    if found.next().is_some() {
        return Err(format!("two levels are called {level:?}"));
    }
    Ok(first)
}

/// The identifiers of every level of an LDtk project, in file order.
pub fn ldtk_levels(bytes: &[u8]) -> Result<Vec<String>, ImportError> {
    let root = parse("project", bytes)?;
    levels(&root)
        .map(|l| l.iter().map(|l| s(l, "identifier").to_string()).collect())
        .map_err(|m| ImportError::new("project", m))
}

pub(crate) fn dependencies(
    path: &str,
    bytes: &[u8],
    level: &str,
) -> Result<Vec<String>, ImportError> {
    let root = parse(path, bytes)?;
    let level = find_level(&root, level).map_err(|m| ImportError::new(path, m))?;
    external(path, level)
        .map(|e| e.into_iter().collect())
        .map_err(|m| ImportError::new(path, m))
}

/// The content path of a level saved apart from its project, if it is.
pub(crate) fn external(path: &str, level: &Value) -> Result<Option<String>, String> {
    let has_layers = matches!(level.get("layerInstances"), Some(Value::Array(_)));
    match level.get("externalRelPath").and_then(Value::as_str) {
        Some(rel) if !has_layers => resolve(path, rel).map(Some),
        _ => Ok(None),
    }
}

/// Imports level `level` of an LDtk project. `files` holds its `.ldtkl` file when
/// [`crate::dependencies`] lists one.
pub fn import_ldtk(
    path: &str,
    bytes: &[u8],
    level: &str,
    files: &BTreeMap<String, Vec<u8>>,
    options: &ImportOptions,
) -> Result<Imported, ImportError> {
    let root = parse(path, bytes)?;
    let entry = find_level(&root, level).map_err(|m| ImportError::new(path, m))?;
    let loaded;
    let level_value = match external(path, entry).map_err(|m| ImportError::new(path, m))? {
        Some(file) => {
            let data = files.get(&file).ok_or_else(|| {
                ImportError::new(path, format!("level file {file} was not given"))
            })?;
            loaded = parse(&file, data)?;
            &loaded
        }
        None => entry,
    };
    let import = || {
        let mut ids = BTreeMap::new();
        number_entities(level_value, 1, &mut ids)?;
        convert(path, &root, level_value, &ids, options)
    };
    import().map_err(|m| ImportError::new(path, m))
}

/// Gives each of a level's entities the next object id from `first`, by its `iid`, so references
/// between numbered entities resolve.
pub(crate) fn number_entities(
    level: &Value,
    first: u32,
    ids: &mut BTreeMap<String, u32>,
) -> Result<(), String> {
    for layer in arr(level, "layerInstances")?.iter().rev() {
        for e in arr(layer, "entityInstances")? {
            let next = ids.len() as u32 + first;
            if ids.len() >= MAX_OBJECTS {
                return Err(format!("more than {MAX_OBJECTS} entities"));
            }
            let iid = s(e, "iid");
            if ids.insert(iid.to_string(), next).is_some() {
                return Err(format!("two entities have the iid {iid:?}"));
            }
        }
    }
    Ok(())
}

pub(crate) fn arr<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err(format!("{key} is not an array")),
    }
}

pub(crate) fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn int(v: &Value, key: &str) -> Result<i64, String> {
    v.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("{key} is missing or not a whole number"))
}

pub(crate) fn uint(v: &Value, key: &str) -> Result<u32, String> {
    u32::try_from(int(v, key)?).map_err(|_| format!("{key} is out of range"))
}

fn real(v: &Value, key: &str, default: f64) -> Result<f64, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(x) => x
            .as_f64()
            .filter(|f| f.is_finite())
            .ok_or_else(|| format!("{key} is not a finite number")),
    }
}

fn pair(v: &Value, key: &str) -> Result<(i64, i64), String> {
    let a = arr(v, key)?;
    match a {
        [x, y] => match (x.as_i64(), y.as_i64()) {
            (Some(x), Some(y)) => Ok((x, y)),
            _ => Err(format!("{key} is not two whole numbers")),
        },
        _ => Err(format!("{key} is not two numbers")),
    }
}

/// One LDtk tile set as the engine's, with its uid.
struct Set {
    uid: i64,
    grid: u32,
    columns: u32,
    padding: u32,
    spacing: u32,
}

/// Converts one level, its entities numbered by `ids`.
pub(crate) fn convert(
    path: &str,
    root: &Value,
    level: &Value,
    ids: &BTreeMap<String, u32>,
    options: &ImportOptions,
) -> Result<Imported, String> {
    let mut warnings = Vec::new();
    let layers = arr(level, "layerInstances")?;
    if layers.len() > MAX_LAYERS {
        return Err(format!("more than {MAX_LAYERS} layers"));
    }
    // The map's grid is the first tile layer's (else the first layer's).
    let tile_layer = |l: &&Value| {
        matches!(s(l, "__type"), "Tiles" | "AutoLayer" | "IntGrid") && {
            !arr(l, "gridTiles").unwrap_or(&[]).is_empty()
                || !arr(l, "autoLayerTiles").unwrap_or(&[]).is_empty()
        }
    };
    let grid = layers
        .iter()
        .find(tile_layer)
        .or(layers.first())
        .map(|l| uint(l, "__gridSize"))
        .transpose()?
        .unwrap_or(16);
    if grid == 0 {
        return Err("a layer's grid size is 0".into());
    }
    let (px_w, px_h) = (uint(level, "pxWid")?, uint(level, "pxHei")?);
    let mut asset = TileMapAsset::new(grid, grid, px_w.div_ceil(grid), px_h.div_ceil(grid));
    for field in arr(level, "fieldInstances")? {
        json_member(
            s(field, "__identifier"),
            field.get("__value").unwrap_or(&Value::Null),
            0,
            &mut asset.properties,
        )?;
    }

    // Tile sets the level uses, in the order the project defines them.
    let defs = root.get("defs").ok_or("the project has no defs")?;
    let used: Vec<i64> = layers
        .iter()
        .filter_map(|l| l.get("__tilesetDefUid").and_then(Value::as_i64))
        .collect();
    let mut sets = Vec::new();
    for t in arr(defs, "tilesets")? {
        let uid = int(t, "uid")?;
        if !used.contains(&uid) {
            continue;
        }
        if sets.len() == MAX_TILESETS {
            return Err(format!("more than {MAX_TILESETS} tile sets"));
        }
        let rel = t
            .get("relPath")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("tile set {:?} has no image", s(t, "identifier")))?;
        let size = uint(t, "tileGridSize")?;
        let (padding, spacing) = (
            uint(t, "padding").unwrap_or(0),
            uint(t, "spacing").unwrap_or(0),
        );
        let (w, h) = (uint(t, "pxWid")?, uint(t, "pxHei")?);
        if size == 0 {
            return Err(format!("tile set {:?} has a grid of 0", s(t, "identifier")));
        }
        let fit = |px: u32| (px.saturating_sub(2 * padding) + spacing) / (size + spacing);
        let (columns, rows) = (fit(w).max(1), fit(h));
        let count = columns
            .checked_mul(rows)
            .filter(|&c| c < u32::from(EMPTY_TILE));
        let count =
            count.ok_or_else(|| format!("tile set {:?} has too many tiles", s(t, "identifier")))?;
        let mut set = TileSet::new(
            s(t, "identifier"),
            resolve(path, rel)?,
            size,
            size,
            columns,
            count,
        );
        set.margin = padding;
        set.spacing = spacing;
        let mut flags = BTreeMap::new();
        for tag in arr(t, "enumTags")? {
            let value = s(tag, "enumValueId");
            let bits = tile_flags(options, [value], &Props::new());
            if bits == 0 {
                continue;
            }
            for id in arr(tag, "tileIds")? {
                let id = id
                    .as_u64()
                    .filter(|&i| i < u64::from(count))
                    .ok_or_else(|| format!("enum tag {value:?} names tile {id}, past the set"))?;
                *flags.entry(id as u32).or_insert(0u32) |= bits;
            }
        }
        if let Some((&last, _)) = flags.iter().next_back() {
            set.flags = vec![0; last as usize + 1];
            for (id, bits) in flags {
                set.flags[id as usize] = bits;
            }
        }
        sets.push((
            Set {
                uid,
                grid: size,
                columns,
                padding,
                spacing,
            },
            set,
        ));
    }
    let set_index = |uid: i64| sets.iter().position(|(s, _)| s.uid == uid);

    // Every value and tile layer made counts against the map's cells, so stacked tiles cannot
    // multiply a level's size.
    let mut made = 0u64;
    let mut budget = |cells: u64| -> Result<(), String> {
        made += cells;
        if made > MAX_MAP_CELLS {
            return Err(format!(
                "the level's layers hold more than {MAX_MAP_CELLS} cells"
            ));
        }
        Ok(())
    };
    // LDtk lists the top layer first; the engine pushes from the bottom.
    for layer in layers.iter().rev() {
        let name = s(layer, "__identifier").to_string();
        let kind = s(layer, "__type");
        let hidden = layer.get("visible").and_then(Value::as_bool) == Some(false);
        let size = uint(layer, "__gridSize")?;
        let (cw, ch) = (uint(layer, "__cWid")?, uint(layer, "__cHei")?);
        let cells = u64::from(cw) * u64::from(ch);
        if cells > MAX_LAYER_CELLS {
            return Err(format!(
                "layer {name}: {cw}x{ch} cells is more than {MAX_LAYER_CELLS}"
            ));
        }
        let offset = crate::whole_offset(
            &name,
            real(layer, "__pxTotalOffsetX", 0.0)?,
            real(layer, "__pxTotalOffsetY", 0.0)?,
            &mut warnings,
        )?;
        let above = i16::from(marked(&options.above, [name.as_str()], &Props::new()));
        if kind == "IntGrid" {
            budget(cells)?;
            let csv = arr(layer, "intGridCsv")?;
            if csv.len() as u64 != cells {
                return Err(format!(
                    "layer {name}: {} values for {cells} cells",
                    csv.len()
                ));
            }
            let values = csv
                .iter()
                .map(|v| {
                    v.as_u64()
                        .and_then(|v| u8::try_from(v).ok())
                        .ok_or_else(|| format!("layer {name}: value {v} is not 0 to 255"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            asset.values.push(ValueLayer {
                name: name.clone(),
                width: cw,
                height: ch,
                cell_width: size,
                cell_height: size,
                offset,
                values,
                hidden,
                properties: BTreeMap::new(),
            });
        }
        if matches!(kind, "Tiles" | "AutoLayer" | "IntGrid") {
            let tiles: Vec<&Value> = arr(layer, "gridTiles")?
                .iter()
                .chain(arr(layer, "autoLayerTiles")?)
                .collect();
            if tiles.is_empty() {
                continue;
            }
            let uid = layer
                .get("__tilesetDefUid")
                .and_then(Value::as_i64)
                .ok_or_else(|| format!("layer {name} has tiles but no tile set"))?;
            let index = set_index(uid)
                .ok_or_else(|| format!("layer {name}'s tile set {uid} is not defined"))?;
            let set = &sets[index].0;
            if size != grid || set.grid != size {
                return Err(format!(
                    "layer {name}: tiles of {} px on a {size} px layer of a {grid} px map; one grid is imported",
                    set.grid
                ));
            }
            let mut stack: Vec<TileLayer> = Vec::new();
            let mut depth = vec![0u8; cells as usize];
            let mut off_grid = 0usize;
            for t in tiles {
                let (px, py) = pair(t, "px")?;
                let g = i64::from(size);
                if px < 0
                    || py < 0
                    || px % g != 0
                    || py % g != 0
                    || px / g >= i64::from(cw)
                    || py / g >= i64::from(ch)
                {
                    off_grid += 1;
                    continue;
                }
                let (col, row) = ((px / g) as i32, (py / g) as i32);
                let id = match t.get("t").and_then(Value::as_u64) {
                    Some(id) => id,
                    None => {
                        let (sx, sy) = pair(t, "src")?;
                        let step = i64::from(set.grid + set.spacing);
                        let (sx, sy) = (sx - i64::from(set.padding), sy - i64::from(set.padding));
                        if sx < 0 || sy < 0 || sx % step != 0 || sy % step != 0 {
                            return Err(format!(
                                "layer {name}: tile source ({sx}, {sy}) is off its set's grid"
                            ));
                        }
                        (sy / step * i64::from(set.columns) + sx / step) as u64
                    }
                };
                let count = sets[index].1.count;
                if id >= u64::from(count) {
                    return Err(format!(
                        "layer {name}: tile {id} is past the {count} of its set"
                    ));
                }
                let f = t.get("f").and_then(Value::as_u64).unwrap_or(0);
                let flip =
                    (if f & 1 != 0 { FLIP_X } else { 0 }) | (if f & 2 != 0 { FLIP_Y } else { 0 });
                let cell = (row as u32 * cw + col as u32) as usize;
                let d = usize::from(depth[cell]);
                if d >= MAX_STACK {
                    return Err(format!(
                        "layer {name}: more than {MAX_STACK} tiles on one cell"
                    ));
                }
                depth[cell] += 1;
                if d == stack.len() {
                    budget(cells)?;
                    stack.push(TileLayer::filled(cw, ch, EMPTY_TILE));
                }
                stack[d].set(col, row, id as u16);
                stack[d].set_flip(col, row, flip);
            }
            if off_grid > 0 {
                warnings.push(format!(
                    "layer {name}: {off_grid} tiles off the grid are not imported"
                ));
            }
            for tiles in stack {
                let mut out = MapLayer::new(name.clone(), tiles, above);
                out.tileset = index as u16;
                out.offset = offset;
                out.hidden = hidden;
                asset.map.push(out);
            }
        }
        if kind == "Entities" {
            let mut out = ObjectLayer::new(name.clone(), 0);
            out.hidden = hidden;
            for e in arr(layer, "entityInstances")? {
                out.objects.push(entity(e, offset, ids, options)?);
            }
            asset.map.push_objects(out);
        }
    }
    asset.tilesets = sets.into_iter().map(|(_, set)| set).collect();
    asset.validate().map_err(|e| e.to_string())?;
    Ok(Imported { asset, warnings })
}

fn entity(
    e: &Value,
    offset: (i32, i32),
    ids: &BTreeMap<String, u32>,
    options: &ImportOptions,
) -> Result<MapObject, String> {
    let iid = s(e, "iid");
    let kind = s(e, "__identifier");
    let (px, py) = pair(e, "px")?;
    let (w, h) = (real(e, "width", 0.0)?, real(e, "height", 0.0)?);
    let pivot = arr(e, "__pivot")?;
    let (pvx, pvy) = match pivot {
        [x, y] => (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)),
        _ => (0.0, 0.0),
    };
    // LDtk's position is the pivot; the engine anchors at the box's top-left corner.
    let x = px as f64 + f64::from(offset.0) - pvx * w;
    let y = py as f64 + f64::from(offset.1) - pvy * h;
    let shape = if w > 0.0 && h > 0.0 {
        ObjectShape::Rect {
            width: w as f32,
            height: h as f32,
        }
    } else {
        ObjectShape::Point
    };
    let id = ids.get(iid).copied().ok_or("an entity has no iid")?;
    let mut object = MapObject::new(id, kind, x as f32, y as f32, shape);
    object.name = iid.to_string();
    for field in arr(e, "fieldInstances")? {
        let key = s(field, "__identifier");
        let ty = s(field, "__type");
        let value = field.get("__value").unwrap_or(&Value::Null);
        field_value(key, ty, value, ids, &mut object.properties)?;
    }
    let tags: Vec<&str> = arr(e, "__tags")?.iter().filter_map(Value::as_str).collect();
    let names = || std::iter::once(kind).chain(tags.iter().copied());
    object.solid = !matches!(object.shape, ObjectShape::Point)
        && marked(&options.solid, names(), &object.properties);
    object.blocks_rays =
        !(object.solid && marked(&options.see_through, names(), &object.properties));
    object.validate().map_err(|e| e.to_string())?;
    Ok(object)
}

/// One field: references to entities in this level become object ids, points `key.x` and
/// `key.y`, arrays `key.0`, `key.1`, …, the rest as `json_member` reads them.
fn field_value(
    key: &str,
    ty: &str,
    value: &Value,
    ids: &BTreeMap<String, u32>,
    out: &mut Props,
) -> Result<(), String> {
    if let Some(inner) = ty.strip_prefix("Array<").and_then(|t| t.strip_suffix('>')) {
        for (i, item) in value
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .enumerate()
        {
            field_value(&format!("{key}.{i}"), inner, item, ids, out)?;
        }
        return Ok(());
    }
    match ty {
        "EntityRef" => {
            if let Some(target) = value.get("entityIid").and_then(Value::as_str) {
                let v = match ids.get(target) {
                    Some(&id) => PropertyValue::Object(id),
                    None => PropertyValue::Text(target.to_string()),
                };
                out.insert(key.to_string(), v);
            }
        }
        "Point" => {
            if !value.is_null() {
                out.insert(format!("{key}.x"), PropertyValue::Int(int(value, "cx")?));
                out.insert(format!("{key}.y"), PropertyValue::Int(int(value, "cy")?));
            }
        }
        "Tile" => {
            if let Some(uid) = value.get("tilesetUid").and_then(Value::as_i64) {
                out.insert(format!("{key}.tileset"), PropertyValue::Int(uid));
                for k in ["x", "y", "w", "h"] {
                    out.insert(format!("{key}.{k}"), PropertyValue::Int(int(value, k)?));
                }
            }
        }
        _ => json_member(key, value, 0, out)?,
    }
    Ok(())
}
