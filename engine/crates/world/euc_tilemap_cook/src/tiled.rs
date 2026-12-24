//! Tiled maps (`.tmx`, `.tmj`) and tile sets (`.tsx`, `.tsj`). Both encodings are read into
//! one model ([`TMap`]), then converted once, so the XML and JSON of a map give the same asset.

use std::collections::{BTreeMap, BTreeSet};

use euc_tilemap::{
    MapLayer, MapObject, ObjectId, ObjectLayer, ObjectShape, TileLayer, TileMapAsset, TileSet,
    EMPTY_TILE, FLIP_DIAGONAL, FLIP_X, FLIP_Y,
};
use serde_json::Value;

use crate::data::{self, Compression};
use crate::props::{self, Props};
use crate::xml::{self, Element};
use crate::{
    animation, check_size, marked, resolve, tile_flags, whole_offset, ImportError, ImportOptions,
    Imported, MapFormat, MAX_LAYERS, MAX_LAYER_CELLS, MAX_MAP_CELLS, MAX_OBJECTS, MAX_TILESETS,
};

const GID_FLIP_X: u32 = 0x8000_0000;
const GID_FLIP_Y: u32 = 0x4000_0000;
const GID_FLIP_DIAGONAL: u32 = 0x2000_0000;
/// Hexagonal maps' 120° rotation bit; refused with the map.
const GID_ROTATE_HEX: u32 = 0x1000_0000;
const GID_MASK: u32 = 0x0fff_ffff;

/// The most chunks one endless layer may hold.
const MAX_CHUNKS: usize = 1 << 16;

// ---------------------------------------------------------------------------------------
// The model both encodings are read into.

struct TMap {
    orientation: String,
    infinite: bool,
    tile_w: u32,
    tile_h: u32,
    width: u32,
    height: u32,
    tilesets: Vec<TSetRef>,
    layers: Vec<TLayer>,
    props: Props,
}

struct TSetRef {
    firstgid: u32,
    /// The external file, resolved to a content path; `None` for a set inside the map.
    source: Option<String>,
    inline: Option<TSet>,
}

#[derive(Default)]
struct TSet {
    name: String,
    /// The content path of the file the set is in, for its image path.
    file: String,
    tile_w: u32,
    tile_h: u32,
    columns: u32,
    count: u32,
    margin: u32,
    spacing: u32,
    image: Option<String>,
    tiles: Vec<TTile>,
}

#[derive(Default)]
struct TTile {
    id: u32,
    class: String,
    props: Props,
    /// (local tile id, milliseconds).
    animation: Vec<(u32, u32)>,
}

#[derive(Default, Clone)]
struct Common {
    name: String,
    class: String,
    offset: (f64, f64),
    parallax: (f64, f64),
    hidden: bool,
    props: Props,
}

enum TLayer {
    Tiles {
        common: Common,
        width: u32,
        height: u32,
        data: TData,
    },
    Objects {
        common: Common,
        objects: Vec<TObject>,
    },
    Group {
        common: Common,
        layers: Vec<TLayer>,
    },
    Image {
        common: Common,
    },
}

enum TData {
    Cells(Vec<u32>),
    /// (x, y, width, height, gids) per chunk, in cells.
    Chunks(Vec<(i32, i32, u32, u32, Vec<u32>)>),
}

#[derive(Clone, Copy, PartialEq)]
enum TShape {
    Rect,
    Ellipse,
    Point,
    Polygon,
    Polyline,
    Text,
}

struct TObject {
    id: u32,
    name: String,
    class: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    rotation: f64,
    gid: Option<u32>,
    shape: TShape,
    points: Vec<(f64, f64)>,
    template: Option<String>,
    props: Props,
}

// ---------------------------------------------------------------------------------------
// Entry points.

pub(crate) fn dependencies(
    format: MapFormat,
    path: &str,
    bytes: &[u8],
) -> Result<Vec<String>, ImportError> {
    let map = read_map(format, path, bytes)?;
    let mut out: Vec<String> = map
        .tilesets
        .iter()
        .filter_map(|s| s.source.clone())
        .collect();
    out.sort();
    out.dedup();
    Ok(out)
}

/// Imports a Tiled map. `files` holds the external tile sets [`crate::dependencies`] lists,
/// by content path.
pub fn import_tiled(
    path: &str,
    bytes: &[u8],
    files: &BTreeMap<String, Vec<u8>>,
    options: &ImportOptions,
) -> Result<Imported, ImportError> {
    import_bounded(path, bytes, files, options).map(|(imported, _)| imported)
}

/// The cells `[x0, y0, x1, y1)` a map covers from its own origin: from (0, 0), or wherever an
/// endless map's chunks are.
pub(crate) type Bounds = [i64; 4];

/// [`import_tiled`], with the cells the map covers.
pub(crate) fn import_bounded(
    path: &str,
    bytes: &[u8],
    files: &BTreeMap<String, Vec<u8>>,
    options: &ImportOptions,
) -> Result<(Imported, Bounds), ImportError> {
    let format = MapFormat::from_path(path)
        .filter(|f| matches!(f, MapFormat::Tmx | MapFormat::Tmj))
        .or_else(|| sniff(bytes))
        .ok_or_else(|| ImportError::new(path, "not a .tmx or .tmj map"))?;
    let map = read_map(format, path, bytes)?;
    let mut sets = Vec::with_capacity(map.tilesets.len());
    for r in &map.tilesets {
        let set = match (&r.inline, &r.source) {
            (Some(_), _) => None,
            (None, Some(source)) => {
                let file = files.get(source).ok_or_else(|| {
                    ImportError::new(path, format!("tile set {source} was not given"))
                })?;
                check_size(source, file)?;
                Some(read_external_set(source, file).map_err(|m| ImportError::new(source, m))?)
            }
            (None, None) => return Err(ImportError::new(path, "a tile set has no source")),
        };
        sets.push(set);
    }
    let resolved: Vec<(u32, &TSet)> = map
        .tilesets
        .iter()
        .zip(&sets)
        .map(|(r, own)| {
            (
                r.firstgid,
                r.inline.as_ref().or(own.as_ref()).expect("one of them"),
            )
        })
        .collect();
    convert(&map, &resolved, options).map_err(|m| ImportError::new(path, m))
}

fn sniff(bytes: &[u8]) -> Option<MapFormat> {
    match bytes
        .iter()
        .find(|b| !b.is_ascii_whitespace() && **b != 0xef && **b != 0xbb && **b != 0xbf)
    {
        Some(b'<') => Some(MapFormat::Tmx),
        Some(b'{') => Some(MapFormat::Tmj),
        _ => None,
    }
}

fn read_map(format: MapFormat, path: &str, bytes: &[u8]) -> Result<TMap, ImportError> {
    check_size(path, bytes)?;
    let map = match format {
        MapFormat::Tmx => xml::parse(bytes).and_then(|root| map_from_xml(path, &root)),
        MapFormat::Tmj => serde_json::from_slice::<Value>(bytes)
            .map_err(|e| format!("JSON: {e}"))
            .and_then(|root| map_from_json(path, &root)),
        MapFormat::Ldtk | MapFormat::World => Err("not a Tiled map".into()),
    };
    map.map_err(|m| ImportError::new(path, m))
}

fn read_external_set(path: &str, bytes: &[u8]) -> Result<TSet, String> {
    let lower = path.to_ascii_lowercase();
    let json =
        lower.ends_with(".tsj") || lower.ends_with(".json") || sniff(bytes) == Some(MapFormat::Tmj);
    if json {
        let root: Value = serde_json::from_slice(bytes).map_err(|e| format!("JSON: {e}"))?;
        set_from_json(path, &root)
    } else {
        let root = xml::parse(bytes)?;
        if root.name != "tileset" {
            return Err(format!(
                "the root element is <{}>, not <tileset>",
                root.name
            ));
        }
        set_from_xml(path, &root)
    }
}

// ---------------------------------------------------------------------------------------
// XML.

fn num<T: std::str::FromStr>(e: &Element, key: &str, default: Option<T>) -> Result<T, String> {
    match e.attr(key) {
        Some(v) => v
            .trim()
            .parse()
            .map_err(|_| format!("<{}> {key}={v:?} is not a number of the right kind", e.name)),
        None => default.ok_or_else(|| format!("<{}> has no {key}", e.name)),
    }
}

fn float(e: &Element, key: &str, default: f64) -> Result<f64, String> {
    let v: f64 = num(e, key, Some(default))?;
    if !v.is_finite() {
        return Err(format!("<{}> {key} is not finite", e.name));
    }
    Ok(v)
}

fn class_xml(e: &Element) -> String {
    e.attr("class")
        .or_else(|| e.attr("type"))
        .unwrap_or("")
        .to_string()
}

fn map_from_xml(path: &str, root: &Element) -> Result<TMap, String> {
    if root.name != "map" {
        return Err(format!("the root element is <{}>, not <map>", root.name));
    }
    let mut tilesets = Vec::new();
    for t in root.children_named("tileset") {
        if tilesets.len() == MAX_TILESETS {
            return Err(format!("more than {MAX_TILESETS} tile sets"));
        }
        let firstgid = num(t, "firstgid", None)?;
        tilesets.push(match t.attr("source") {
            Some(source) => TSetRef {
                firstgid,
                source: Some(resolve(path, source)?),
                inline: None,
            },
            None => TSetRef {
                firstgid,
                source: None,
                inline: Some(set_from_xml(path, t)?),
            },
        });
    }
    let mut tally = Tally::default();
    Ok(TMap {
        orientation: root.attr("orientation").unwrap_or("orthogonal").to_string(),
        infinite: root.attr("infinite") == Some("1"),
        tile_w: num(root, "tilewidth", None)?,
        tile_h: num(root, "tileheight", None)?,
        width: num(root, "width", None)?,
        height: num(root, "height", None)?,
        tilesets,
        layers: layers_from_xml(root, &mut tally)?,
        props: props::from_xml(root)?,
    })
}

fn set_from_xml(file: &str, t: &Element) -> Result<TSet, String> {
    let mut set = TSet {
        name: t.attr("name").unwrap_or("").to_string(),
        file: file.to_string(),
        tile_w: num(t, "tilewidth", None)?,
        tile_h: num(t, "tileheight", None)?,
        columns: num(t, "columns", Some(0))?,
        count: num(t, "tilecount", Some(0))?,
        margin: num(t, "margin", Some(0))?,
        spacing: num(t, "spacing", Some(0))?,
        image: t
            .child("image")
            .and_then(|i| i.attr("source"))
            .map(str::to_string),
        tiles: Vec::new(),
    };
    for tile in t.children_named("tile") {
        let mut animation = Vec::new();
        if let Some(anim) = tile.child("animation") {
            for frame in anim.children_named("frame") {
                animation.push((num(frame, "tileid", None)?, num(frame, "duration", None)?));
            }
        }
        set.tiles.push(TTile {
            id: num(tile, "id", None)?,
            class: class_xml(tile),
            props: props::from_xml(tile)?,
            animation,
        });
    }
    Ok(set)
}

fn common_xml(e: &Element) -> Result<Common, String> {
    Ok(Common {
        name: e.attr("name").unwrap_or("").to_string(),
        class: e.attr("class").unwrap_or("").to_string(),
        offset: (float(e, "offsetx", 0.0)?, float(e, "offsety", 0.0)?),
        parallax: (float(e, "parallaxx", 1.0)?, float(e, "parallaxy", 1.0)?),
        hidden: e.attr("visible") == Some("0"),
        props: props::from_xml(e)?,
    })
}

/// The XML reader limits nesting, so groups need no depth check here.
fn layers_from_xml(parent: &Element, tally: &mut Tally) -> Result<Vec<TLayer>, String> {
    let mut out = Vec::new();
    for e in &parent.children {
        let layer = match e.name.as_str() {
            "layer" => {
                let width: u32 = num(e, "width", None)?;
                let height: u32 = num(e, "height", None)?;
                let data = e.child("data").ok_or("a tile layer has no <data>")?;
                TLayer::Tiles {
                    common: common_xml(e)?,
                    width,
                    height,
                    data: data_from_xml(data, width, height, tally)?,
                }
            }
            "objectgroup" => {
                let mut objects = Vec::new();
                for o in e.children_named("object") {
                    objects.push(object_from_xml(o)?);
                }
                TLayer::Objects {
                    common: common_xml(e)?,
                    objects,
                }
            }
            "group" => TLayer::Group {
                common: common_xml(e)?,
                layers: layers_from_xml(e, tally)?,
            },
            "imagelayer" => TLayer::Image {
                common: common_xml(e)?,
            },
            _ => continue,
        };
        tally.layer()?;
        out.push(layer);
    }
    Ok(out)
}

/// What a map has asked for so far while it is read: layers, and cells across every layer.
#[derive(Default)]
struct Tally {
    layers: usize,
    cells: u64,
}

impl Tally {
    /// Counts `width` × `height` more cells, refusing a layer or a map past its limit.
    fn cells(&mut self, width: u32, height: u32) -> Result<usize, String> {
        let n = u64::from(width) * u64::from(height);
        if n > MAX_LAYER_CELLS {
            return Err(format!(
                "{width}x{height} cells is more than {MAX_LAYER_CELLS}"
            ));
        }
        self.cells += n;
        if self.cells > MAX_MAP_CELLS {
            return Err(format!(
                "the map's layers hold more than {MAX_MAP_CELLS} cells"
            ));
        }
        Ok(n as usize)
    }

    fn layer(&mut self) -> Result<(), String> {
        self.layers += 1;
        if self.layers > MAX_LAYERS {
            return Err(format!("more than {MAX_LAYERS} layers"));
        }
        Ok(())
    }
}

/// The gids of `width` × `height` cells, from a `<data>` or `<chunk>` element.
fn gids_from_xml(
    data: &Element,
    encoding: Option<&str>,
    compression: Option<&str>,
    n: usize,
) -> Result<Vec<u32>, String> {
    match encoding {
        Some("csv") => data::csv(&data.text, n),
        Some("base64") => {
            let raw = data::base64(&data.text)?;
            let bytes = data::decompress(raw, Compression::parse(compression)?, n * 4)?;
            Ok(data::gids_le(&bytes))
        }
        None => {
            let tiles: Vec<&Element> = data.children_named("tile").collect();
            if tiles.len() != n {
                return Err(format!("{} <tile> elements for {n} cells", tiles.len()));
            }
            tiles.iter().map(|t| num(t, "gid", Some(0))).collect()
        }
        Some(other) => Err(format!("encoding {other:?} is not one Tiled writes")),
    }
}

fn data_from_xml(
    data: &Element,
    width: u32,
    height: u32,
    tally: &mut Tally,
) -> Result<TData, String> {
    let encoding = data.attr("encoding");
    let compression = data.attr("compression");
    let chunks: Vec<&Element> = data.children_named("chunk").collect();
    if chunks.is_empty() {
        let n = tally.cells(width, height)?;
        return Ok(TData::Cells(gids_from_xml(data, encoding, compression, n)?));
    }
    if chunks.len() > MAX_CHUNKS {
        return Err(format!("more than {MAX_CHUNKS} chunks"));
    }
    let mut out = Vec::new();
    for c in chunks {
        let (w, h): (u32, u32) = (num(c, "width", None)?, num(c, "height", None)?);
        let gids = gids_from_xml(c, encoding, compression, tally.cells(w, h)?)?;
        out.push((num(c, "x", None)?, num(c, "y", None)?, w, h, gids));
    }
    Ok(TData::Chunks(out))
}

fn object_from_xml(o: &Element) -> Result<TObject, String> {
    let points = |e: &Element| -> Result<Vec<(f64, f64)>, String> {
        let raw = e.attr("points").ok_or("a polygon has no points")?;
        raw.split_whitespace()
            .map(|pair| {
                let (x, y) = pair.split_once(',').ok_or("a point is not x,y")?;
                let p = |v: &str| {
                    v.parse::<f64>()
                        .ok()
                        .filter(|f| f.is_finite())
                        .ok_or_else(|| format!("point {pair:?} is not a number"))
                };
                Ok((p(x)?, p(y)?))
            })
            .collect()
    };
    let (shape, pts) = if o.child("ellipse").is_some() {
        (TShape::Ellipse, Vec::new())
    } else if o.child("point").is_some() {
        (TShape::Point, Vec::new())
    } else if let Some(p) = o.child("polygon") {
        (TShape::Polygon, points(p)?)
    } else if let Some(p) = o.child("polyline") {
        (TShape::Polyline, points(p)?)
    } else if o.child("text").is_some() {
        (TShape::Text, Vec::new())
    } else {
        (TShape::Rect, Vec::new())
    };
    Ok(TObject {
        id: num(o, "id", Some(0))?,
        name: o.attr("name").unwrap_or("").to_string(),
        class: class_xml(o),
        x: float(o, "x", 0.0)?,
        y: float(o, "y", 0.0)?,
        width: float(o, "width", 0.0)?,
        height: float(o, "height", 0.0)?,
        rotation: float(o, "rotation", 0.0)?,
        gid: o.attr("gid").map(|_| num(o, "gid", None)).transpose()?,
        shape,
        points: pts,
        template: o.attr("template").map(str::to_string),
        props: props::from_xml(o)?,
    })
}

// ---------------------------------------------------------------------------------------
// JSON.

fn jnum<T: TryFrom<u64> + TryFrom<i64>>(
    v: &Value,
    key: &str,
    default: Option<T>,
) -> Result<T, String> {
    match v.get(key) {
        None | Some(Value::Null) => default.ok_or_else(|| format!("{key} is missing")),
        Some(x) => {
            let bad = || format!("{key} = {x} is not a whole number of the right size");
            if let Some(u) = x.as_u64() {
                T::try_from(u).map_err(|_| bad())
            } else if let Some(i) = x.as_i64() {
                T::try_from(i).map_err(|_| bad())
            } else {
                Err(bad())
            }
        }
    }
}

fn jfloat(v: &Value, key: &str, default: f64) -> Result<f64, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(x) => x
            .as_f64()
            .filter(|f| f.is_finite())
            .ok_or_else(|| format!("{key} = {x} is not a finite number")),
    }
}

fn jstr<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn jarr<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err(format!("{key} is not an array")),
    }
}

fn class_json(v: &Value) -> String {
    let class = jstr(v, "class");
    if class.is_empty() {
        jstr(v, "type")
    } else {
        class
    }
    .to_string()
}

fn map_from_json(path: &str, root: &Value) -> Result<TMap, String> {
    if !root.is_object() || (root.get("type").is_some() && jstr(root, "type") != "map") {
        return Err("not a Tiled JSON map".into());
    }
    let mut tilesets = Vec::new();
    for t in jarr(root, "tilesets")? {
        if tilesets.len() == MAX_TILESETS {
            return Err(format!("more than {MAX_TILESETS} tile sets"));
        }
        let firstgid = jnum(t, "firstgid", None)?;
        tilesets.push(match t.get("source").and_then(Value::as_str) {
            Some(source) => TSetRef {
                firstgid,
                source: Some(resolve(path, source)?),
                inline: None,
            },
            None => TSetRef {
                firstgid,
                source: None,
                inline: Some(set_from_json(path, t)?),
            },
        });
    }
    let mut tally = Tally::default();
    Ok(TMap {
        orientation: match jstr(root, "orientation") {
            "" => "orthogonal",
            o => o,
        }
        .to_string(),
        infinite: root
            .get("infinite")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        tile_w: jnum(root, "tilewidth", None)?,
        tile_h: jnum(root, "tileheight", None)?,
        width: jnum(root, "width", None)?,
        height: jnum(root, "height", None)?,
        tilesets,
        layers: layers_from_json(root, &mut tally, 0)?,
        props: props::from_json(root)?,
    })
}

fn set_from_json(file: &str, t: &Value) -> Result<TSet, String> {
    let mut set = TSet {
        name: jstr(t, "name").to_string(),
        file: file.to_string(),
        tile_w: jnum(t, "tilewidth", None)?,
        tile_h: jnum(t, "tileheight", None)?,
        columns: jnum(t, "columns", Some(0))?,
        count: jnum(t, "tilecount", Some(0))?,
        margin: jnum(t, "margin", Some(0))?,
        spacing: jnum(t, "spacing", Some(0))?,
        image: t.get("image").and_then(Value::as_str).map(str::to_string),
        tiles: Vec::new(),
    };
    for tile in jarr(t, "tiles")? {
        let mut animation = Vec::new();
        for frame in jarr(tile, "animation")? {
            animation.push((jnum(frame, "tileid", None)?, jnum(frame, "duration", None)?));
        }
        set.tiles.push(TTile {
            id: jnum(tile, "id", None)?,
            class: class_json(tile),
            props: props::from_json(tile)?,
            animation,
        });
    }
    Ok(set)
}

fn common_json(v: &Value) -> Result<Common, String> {
    Ok(Common {
        name: jstr(v, "name").to_string(),
        class: jstr(v, "class").to_string(),
        offset: (jfloat(v, "offsetx", 0.0)?, jfloat(v, "offsety", 0.0)?),
        parallax: (jfloat(v, "parallaxx", 1.0)?, jfloat(v, "parallaxy", 1.0)?),
        hidden: v.get("visible").and_then(Value::as_bool) == Some(false),
        props: props::from_json(v)?,
    })
}

fn layers_from_json(
    parent: &Value,
    tally: &mut Tally,
    depth: usize,
) -> Result<Vec<TLayer>, String> {
    if depth > 64 {
        return Err("groups nest too deep".into());
    }
    let mut out = Vec::new();
    for v in jarr(parent, "layers")? {
        let layer = match jstr(v, "type") {
            "tilelayer" => {
                let width: u32 = jnum(v, "width", None)?;
                let height: u32 = jnum(v, "height", None)?;
                let encoding = v.get("encoding").and_then(Value::as_str);
                let compression = v.get("compression").and_then(Value::as_str);
                let data = if v.get("chunks").is_some() {
                    let chunks = jarr(v, "chunks")?;
                    if chunks.len() > MAX_CHUNKS {
                        return Err(format!("more than {MAX_CHUNKS} chunks"));
                    }
                    let mut out = Vec::new();
                    for c in chunks {
                        let (w, h): (u32, u32) =
                            (jnum(c, "width", None)?, jnum(c, "height", None)?);
                        let gids = gids_from_json(c, encoding, compression, tally.cells(w, h)?)?;
                        out.push((jnum(c, "x", None)?, jnum(c, "y", None)?, w, h, gids));
                    }
                    TData::Chunks(out)
                } else {
                    TData::Cells(gids_from_json(
                        v,
                        encoding,
                        compression,
                        tally.cells(width, height)?,
                    )?)
                };
                TLayer::Tiles {
                    common: common_json(v)?,
                    width,
                    height,
                    data,
                }
            }
            "objectgroup" => {
                let objects = jarr(v, "objects")?
                    .iter()
                    .map(object_from_json)
                    .collect::<Result<_, _>>()?;
                TLayer::Objects {
                    common: common_json(v)?,
                    objects,
                }
            }
            "group" => TLayer::Group {
                common: common_json(v)?,
                layers: layers_from_json(v, tally, depth + 1)?,
            },
            "imagelayer" => TLayer::Image {
                common: common_json(v)?,
            },
            other => return Err(format!("layer type {other:?} is not one Tiled writes")),
        };
        tally.layer()?;
        out.push(layer);
    }
    Ok(out)
}

fn gids_from_json(
    v: &Value,
    encoding: Option<&str>,
    compression: Option<&str>,
    n: usize,
) -> Result<Vec<u32>, String> {
    match (encoding.unwrap_or("csv"), v.get("data")) {
        ("csv", Some(Value::Array(items))) => {
            if items.len() != n {
                return Err(format!("{} cells of data for {n}", items.len()));
            }
            items
                .iter()
                .map(|g| {
                    g.as_u64()
                        .and_then(|g| u32::try_from(g).ok())
                        .ok_or_else(|| format!("{g} is not a tile"))
                })
                .collect()
        }
        ("base64", Some(Value::String(text))) => {
            let raw = data::base64(text)?;
            let bytes = data::decompress(raw, Compression::parse(compression)?, n * 4)?;
            Ok(data::gids_le(&bytes))
        }
        (e, _) => Err(format!(
            "tile data in encoding {e:?} is missing or not of that encoding"
        )),
    }
}

fn object_from_json(o: &Value) -> Result<TObject, String> {
    let points = |key: &str| -> Result<Vec<(f64, f64)>, String> {
        jarr(o, key)?
            .iter()
            .map(|p| Ok((jfloat(p, "x", f64::NAN)?, jfloat(p, "y", f64::NAN)?)))
            .collect::<Result<Vec<_>, String>>()
            .and_then(|pts| {
                if pts.iter().all(|p| p.0.is_finite() && p.1.is_finite()) {
                    Ok(pts)
                } else {
                    Err(format!("a {key} point is missing x or y"))
                }
            })
    };
    let flag = |key: &str| o.get(key).and_then(Value::as_bool) == Some(true);
    let (shape, pts) = if flag("ellipse") {
        (TShape::Ellipse, Vec::new())
    } else if flag("point") {
        (TShape::Point, Vec::new())
    } else if o.get("polygon").is_some() {
        (TShape::Polygon, points("polygon")?)
    } else if o.get("polyline").is_some() {
        (TShape::Polyline, points("polyline")?)
    } else if o.get("text").is_some() {
        (TShape::Text, Vec::new())
    } else {
        (TShape::Rect, Vec::new())
    };
    Ok(TObject {
        id: jnum(o, "id", Some(0))?,
        name: jstr(o, "name").to_string(),
        class: class_json(o),
        x: jfloat(o, "x", 0.0)?,
        y: jfloat(o, "y", 0.0)?,
        width: jfloat(o, "width", 0.0)?,
        height: jfloat(o, "height", 0.0)?,
        rotation: jfloat(o, "rotation", 0.0)?,
        gid: match o.get("gid") {
            None | Some(Value::Null) => None,
            Some(_) => Some(jnum(o, "gid", None)?),
        },
        shape,
        points: pts,
        template: o
            .get("template")
            .and_then(Value::as_str)
            .map(str::to_string),
        props: props::from_json(o)?,
    })
}

// ---------------------------------------------------------------------------------------
// Conversion.

/// A cell's tile: set index, local tile, flips; or empty.
type Cell = Option<(u16, u16, u8)>;

struct Sets<'a> {
    /// (firstgid, index in the asset's sets or None for an image collection, set).
    ranges: Vec<(u32, Option<u16>, &'a TSet)>,
}

impl Sets<'_> {
    fn cell(&self, gid: u32) -> Result<Cell, String> {
        if gid & GID_ROTATE_HEX != 0 {
            return Err("a tile carries the hexagonal rotation bit".into());
        }
        let id = gid & GID_MASK;
        if id == 0 {
            return Ok(None);
        }
        let mut flip = 0;
        if gid & GID_FLIP_X != 0 {
            flip |= FLIP_X;
        }
        if gid & GID_FLIP_Y != 0 {
            flip |= FLIP_Y;
        }
        if gid & GID_FLIP_DIAGONAL != 0 {
            flip |= FLIP_DIAGONAL;
        }
        let (first, index, set) = self
            .ranges
            .iter()
            .rev()
            .find(|(first, _, _)| *first <= id)
            .ok_or_else(|| format!("tile {id} is in no tile set"))?;
        let local = id - first;
        let index = index.ok_or_else(|| {
            format!(
                "tile {id} is in image-collection tile set {:?}, which is not imported",
                set.name
            )
        })?;
        if local >= set.count {
            return Err(format!(
                "tile {id} is past the {} of tile set {:?}",
                set.count, set.name
            ));
        }
        Ok(Some((index, local as u16, flip)))
    }
}

fn convert(
    map: &TMap,
    sets: &[(u32, &TSet)],
    options: &ImportOptions,
) -> Result<(Imported, Bounds), String> {
    if map.orientation != "orthogonal" {
        return Err(format!(
            "{} maps are not imported; only orthogonal ones",
            map.orientation
        ));
    }
    if map.tile_w == 0 || map.tile_h == 0 {
        return Err("the map's tile size must be above 0".into());
    }
    let mut warnings = Vec::new();
    let mut asset = TileMapAsset::new(map.tile_w, map.tile_h, map.width, map.height);
    asset.properties = map.props.clone();

    // Tile sets, in firstgid order.
    let mut order: Vec<usize> = (0..sets.len()).collect();
    order.sort_by_key(|&i| sets[i].0);
    let mut ranges = Vec::new();
    for i in order {
        let (first, set) = sets[i];
        if first == 0 {
            return Err("a tile set's firstgid is 0".into());
        }
        if set.image.is_none() {
            warnings.push(format!(
                "tile set {:?} is an image collection and is not imported",
                set.name
            ));
            ranges.push((first, None, set));
            continue;
        }
        let index = asset.tilesets.len() as u16;
        asset.tilesets.push(tile_set(set, options)?);
        ranges.push((first, Some(index), set));
    }
    let sets = Sets { ranges };

    let mut ids = BTreeSet::new();
    let mut pending = Vec::new();
    let mut bounds: Option<(i64, i64, i64, i64)> = None;
    let mut objects_seen = 0usize;
    // The cells of the layers made, so splitting by set cannot multiply a map's size.
    let mut made = Tally::default();
    flatten(
        &map.layers,
        &Common {
            parallax: (1.0, 1.0),
            ..Common::default()
        },
        &[],
        &mut |layer, common, chain| -> Result<(), String> {
            match layer {
                TLayer::Tiles {
                    width,
                    height,
                    data,
                    ..
                } => {
                    let above = marked(
                        &options.above,
                        chain.iter().map(String::as_str),
                        &common.props,
                    );
                    let (cells, w, h, origin) = gather(*width, *height, data)?;
                    if map.infinite || matches!(data, TData::Chunks(_)) {
                        let (x0, y0) = (i64::from(origin.0), i64::from(origin.1));
                        let b = (x0, y0, x0 + i64::from(w), y0 + i64::from(h));
                        bounds = Some(match bounds {
                            None => b,
                            Some(o) => (o.0.min(b.0), o.1.min(b.1), o.2.max(b.2), o.3.max(b.3)),
                        });
                    }
                    let offset = whole_offset(
                        &common.name,
                        common.offset.0 + f64::from(origin.0) * f64::from(map.tile_w),
                        common.offset.1 + f64::from(origin.1) * f64::from(map.tile_h),
                        &mut warnings,
                    )?;
                    for layer in tile_layers(&sets, &cells, w, h, &mut made)? {
                        let mut out = MapLayer::new(common.name.clone(), layer.1, i16::from(above));
                        out.tileset = layer.0;
                        out.offset = offset;
                        out.parallax = (common.parallax.0 as f32, common.parallax.1 as f32);
                        out.hidden = common.hidden;
                        out.properties = common.props.clone();
                        asset.map.push(out);
                    }
                }
                TLayer::Objects { objects, .. } => {
                    let mut out = ObjectLayer::new(common.name.clone(), 0);
                    out.hidden = common.hidden;
                    out.properties = common.props.clone();
                    let offset = (common.offset.0, common.offset.1);
                    for o in objects {
                        if let Some(object) =
                            object(o, offset, &sets, &asset.tilesets, options, &mut warnings)?
                        {
                            if object.id != 0 && !ids.insert(object.id) {
                                return Err(format!("object id {} is used twice", object.id));
                            }
                            out.objects.push(object);
                        }
                        objects_seen += 1;
                        if objects_seen > MAX_OBJECTS {
                            return Err(format!("more than {MAX_OBJECTS} objects"));
                        }
                    }
                    pending.push(out);
                }
                TLayer::Image { .. } => {
                    warnings.push(format!("image layer {:?} is not imported", common.name));
                }
                TLayer::Group { .. } => {}
            }
            Ok(())
        },
    )?;
    // Objects Tiled saved without an id get the next free ones, in layer and object order.
    let mut next = ids.iter().next_back().map_or(1, |m| m.saturating_add(1));
    for mut layer in pending {
        for o in &mut layer.objects {
            if o.id == 0 {
                o.id = next;
                next = next.saturating_add(1);
            }
        }
        asset.map.push_objects(layer);
    }
    let mut covers = [0, 0, i64::from(map.width), i64::from(map.height)];
    if let (true, Some((x0, y0, x1, y1))) = (map.infinite, bounds) {
        covers = [x0, y0, x1, y1];
        // An endless map's size is the bounds of its layers' chunks.
        asset.width = u32::try_from(x1 - x0).unwrap_or(u32::MAX);
        asset.height = u32::try_from(y1 - y0).unwrap_or(u32::MAX);
    }
    asset.validate().map_err(|e| e.to_string())?;
    Ok((Imported { asset, warnings }, covers))
}

/// What [`flatten`] hands each leaf layer.
type Visit<'a> = dyn FnMut(&TLayer, &Common, &[String]) -> Result<(), String> + 'a;

/// A layer's gids as one rectangle: gids, width, height and the top-left cell.
type Gathered = (Vec<u32>, u32, u32, (i32, i32));

/// Walks layers depth first, handing each leaf its merged common data and the names and
/// classes of it and its groups (for marks). Groups add offsets, multiply parallax, hide their
/// children and pass their properties down, the child's winning.
fn flatten(
    layers: &[TLayer],
    parent: &Common,
    chain: &[String],
    visit: &mut Visit<'_>,
) -> Result<(), String> {
    for layer in layers {
        let own = match layer {
            TLayer::Tiles { common, .. }
            | TLayer::Objects { common, .. }
            | TLayer::Group { common, .. }
            | TLayer::Image { common } => common,
        };
        let mut props = parent.props.clone();
        props.extend(own.props.iter().map(|(k, v)| (k.clone(), v.clone())));
        let merged = Common {
            name: if parent.name.is_empty() {
                own.name.clone()
            } else {
                format!("{}/{}", parent.name, own.name)
            },
            class: own.class.clone(),
            offset: (
                parent.offset.0 + own.offset.0,
                parent.offset.1 + own.offset.1,
            ),
            parallax: (
                parent.parallax.0 * own.parallax.0,
                parent.parallax.1 * own.parallax.1,
            ),
            hidden: parent.hidden || own.hidden,
            props,
        };
        let mut names = chain.to_vec();
        names.push(own.name.clone());
        names.push(own.class.clone());
        match layer {
            TLayer::Group { layers, .. } => flatten(layers, &merged, &names, visit)?,
            _ => visit(layer, &merged, &names)?,
        }
    }
    Ok(())
}

/// A layer's gids as one rectangle: (gids, width, height, top-left cell).
fn gather(width: u32, height: u32, data: &TData) -> Result<Gathered, String> {
    match data {
        TData::Cells(gids) => Ok((gids.clone(), width, height, (0, 0))),
        TData::Chunks(chunks) => {
            if chunks.is_empty() {
                return Ok((Vec::new(), 0, 0, (0, 0)));
            }
            let mut b = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
            for (x, y, w, h, _) in chunks {
                let (x, y) = (i64::from(*x), i64::from(*y));
                b = (
                    b.0.min(x),
                    b.1.min(y),
                    b.2.max(x + i64::from(*w)),
                    b.3.max(y + i64::from(*h)),
                );
            }
            let (w, h) = (b.2 - b.0, b.3 - b.1);
            if w <= 0 || h <= 0 || w as u64 * h as u64 > MAX_LAYER_CELLS {
                return Err(format!(
                    "chunks span {w}x{h} cells, more than {MAX_LAYER_CELLS}"
                ));
            }
            let (w, h) = (w as u32, h as u32);
            let mut out = vec![0u32; (w * h) as usize];
            for (x, y, cw, _, gids) in chunks {
                let (dx, dy) = ((i64::from(*x) - b.0) as u32, (i64::from(*y) - b.1) as u32);
                for (i, &g) in gids.iter().enumerate() {
                    let (cx, cy) = (i as u32 % cw, i as u32 / cw);
                    out[((dy + cy) * w + dx + cx) as usize] = g;
                }
            }
            let origin = (
                i32::try_from(b.0).map_err(|_| "chunk position out of range")?,
                i32::try_from(b.1).map_err(|_| "chunk position out of range")?,
            );
            Ok((out, w, h, origin))
        }
    }
}

/// One tile layer per tile set the gids use, in set order; one empty layer when none.
fn tile_layers(
    sets: &Sets<'_>,
    gids: &[u32],
    w: u32,
    h: u32,
    made: &mut Tally,
) -> Result<Vec<(u16, TileLayer)>, String> {
    let mut cells = Vec::with_capacity(gids.len());
    let mut used = BTreeSet::new();
    for &g in gids {
        let cell = sets.cell(g)?;
        if let Some((set, _, _)) = cell {
            used.insert(set);
        }
        cells.push(cell);
    }
    if used.is_empty() {
        made.cells(w, h)?;
        return Ok(vec![(0, TileLayer::filled(w, h, EMPTY_TILE))]);
    }
    let mut out = Vec::new();
    for set in used {
        made.cells(w, h)?;
        let mut layer = TileLayer::filled(w, h, EMPTY_TILE);
        for (i, cell) in cells.iter().enumerate() {
            if let Some((s, tile, flip)) = *cell
                && s == set
            {
                let (col, row) = ((i as u32 % w) as i32, (i as u32 / w) as i32);
                layer.set(col, row, tile);
                layer.set_flip(col, row, flip);
            }
        }
        out.push((set, layer));
    }
    Ok(out)
}

fn tile_set(set: &TSet, options: &ImportOptions) -> Result<TileSet, String> {
    let image = resolve(&set.file, set.image.as_deref().unwrap_or_default())?;
    let columns = if set.columns > 0 { set.columns } else { 1 };
    // The tile count sizes the flag table below, so it is held to what a `TileId` can name
    // before anything is reserved for it, as the LDtk importer does (TERR-30).
    if set.count > u32::from(EMPTY_TILE) {
        return Err(format!(
            "tile set {:?} has {} tiles, more than a TileId holds",
            set.name, set.count
        ));
    }
    if set.tiles.len() > set.count as usize {
        return Err(format!(
            "tile set {:?} describes more tiles than it has",
            set.name
        ));
    }
    let mut out = TileSet::new(
        set.name.clone(),
        image,
        set.tile_w,
        set.tile_h,
        columns,
        set.count,
    );
    out.margin = set.margin;
    out.spacing = set.spacing;
    let mut flags = BTreeMap::new();
    for tile in &set.tiles {
        if tile.id >= set.count {
            return Err(format!(
                "tile set {:?} describes tile {} of {}",
                set.name, tile.id, set.count
            ));
        }
        let bits = tile_flags(options, [tile.class.as_str()], &tile.props);
        if bits != 0 {
            flags.insert(tile.id, bits);
        }
        if !tile.animation.is_empty() {
            let frames = tile
                .animation
                .iter()
                .map(|&(t, ms)| {
                    if t >= set.count {
                        Err(format!(
                            "tile {} animates through tile {t}, past the set",
                            tile.id
                        ))
                    } else {
                        Ok((t as u16, ms))
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            out.animations
                .push(animation(tile.id as u16, &frames, options.tick_hz)?);
        }
    }
    if let Some((&last, _)) = flags.iter().next_back() {
        out.flags = vec![0; last as usize + 1];
        for (id, bits) in flags {
            out.flags[id as usize] = bits;
        }
    }
    out.animations.sort_by_key(|a| a.tile);
    out.validate().map_err(|e| e.to_string())?;
    Ok(out)
}

fn object(
    o: &TObject,
    offset: (f64, f64),
    sets: &Sets<'_>,
    tilesets: &[TileSet],
    options: &ImportOptions,
    warnings: &mut Vec<String>,
) -> Result<Option<MapObject>, String> {
    if let Some(template) = &o.template {
        return Err(format!(
            "object {} uses template {template:?}; templates are not imported yet",
            o.id
        ));
    }
    let f = |v: f64| v as f32;
    let (mut x, mut y) = (o.x + offset.0, o.y + offset.1);
    let rotation = o.rotation * (std::f64::consts::PI / 180.0);
    let shape = match (o.gid, o.shape) {
        (Some(gid), _) => {
            let Some((set, tile, flip)) = sets.cell(gid)? else {
                return Err(format!(
                    "object {} is a tile object of the empty tile",
                    o.id
                ));
            };
            let t = &tilesets[usize::from(set)];
            let (w, h) = if o.width > 0.0 || o.height > 0.0 {
                (o.width, o.height)
            } else {
                (f64::from(t.tile_width), f64::from(t.tile_height))
            };
            // Tiled anchors a tile object at its bottom-left corner; move it to the top-left
            // through the rotation.
            if rotation == 0.0 {
                y -= h;
            } else {
                let r = rotation as f32;
                let (sin, cos) = (euc_math::det::sin(r), euc_math::det::cos(r));
                x += h * f64::from(sin);
                y -= h * f64::from(cos);
            }
            ObjectShape::Tile {
                set,
                tile,
                flip,
                width: f(w),
                height: f(h),
            }
        }
        (None, TShape::Text) => {
            warnings.push(format!("text object {} is not imported", o.id));
            return Ok(None);
        }
        (None, TShape::Point) => ObjectShape::Point,
        (None, TShape::Rect) => ObjectShape::Rect {
            width: f(o.width),
            height: f(o.height),
        },
        (None, TShape::Ellipse) => ObjectShape::Ellipse {
            width: f(o.width),
            height: f(o.height),
        },
        (None, TShape::Polygon) => ObjectShape::Polygon {
            points: o.points.iter().map(|p| (f(p.0), f(p.1))).collect(),
        },
        (None, TShape::Polyline) => ObjectShape::Polyline {
            points: o.points.iter().map(|p| (f(p.0), f(p.1))).collect(),
        },
    };
    let id: ObjectId = o.id;
    let mut object = MapObject::new(id, o.class.clone(), f(x), f(y), shape);
    object.name = o.name.clone();
    object.rotation = rotation as f32;
    object.properties = o.props.clone();
    let names = [o.class.as_str()];
    object.solid = !matches!(
        object.shape,
        ObjectShape::Point | ObjectShape::Polyline { .. }
    ) && marked(&options.solid, names, &o.props);
    object.blocks_rays = !(object.solid && marked(&options.see_through, names, &o.props));
    object.validate().map_err(|e| e.to_string())?;
    Ok(Some(object))
}
