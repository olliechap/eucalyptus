//! `terrain_*`: a session's terrain as an agent surface (TERR-12), built with the `tools`
//! feature. `euc_engine_mcp` registers it.
//!
//! A session has no terrain until one is put in it: `terrain_setup` makes the `forest_dense`
//! test world at a size asked for, or a host installs its own document with
//! [`install_document`]. The session's world then holds the [`TerrainDocument`] (as
//! [`SessionTerrain`]) and what it cooks to, the `Terrain` and `FoliageInstances` resources
//! every other system reads. The write tools apply [`TerrainEdit`]s, undo and redo them and
//! cook the stale region again; the read tools sample the ground, describe tiles and the
//! history, and give the debug views as numbers and lines. A host that can draw gives the
//! surface a [`DebugViewCapture`] ([`TerrainSurface::with_capture`]), and
//! `terrain_capture_debug_view` then returns the drawn level and layer views as a PNG
//! (TERR-24); without one the tool is not listed.
//!
//! The surface lives in the cook crate because editing changes the authored sources, which
//! only the cook reads.

use euc_agent_surface::session::{session_arg, SessionAccess, SessionMut};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_diagnostics::DebugDraw;
use euc_ecs::{Resource, World};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_terrain::{
    draw_tiles, DebugGrid, FoliageInstances, FoliagePlacement, LaneDesc, LaneDirection, LaneKind,
    RoadProfile, SamplePrecision, ScatterRule, SplineKind, SplinePoint, SplineRoad, Terrain,
    TerrainDataView, TerrainLayerId,
};
use euc_world::CellId;
use serde_json::{json, Map, Value};
use std::sync::Arc;

use crate::{
    draw_rule_preview, draw_splines, encode_edits, forest::forest_document, BrushOp, BrushStroke,
    EditReceipt, ErodeRegion, Erosion, PreviewChange, RecookReport, RuleChange, ScatterExclusion,
    StrokeSample, TerrainCookError, TerrainDocument, TerrainEdit,
};

/// The invariants of this namespace (module spec, "Invariants to put in every prompt").
pub const TERRAIN_INVARIANTS: [&str; 7] = [
    "CPU sample at LOD 0, the physics collider and the rendered LOD-0 surface agree within 1 cm.",
    "Ground cover is a pure function of cooked tile data, rule assets and tile seed (no frame \
     time, no camera-dependent RNG).",
    "Tile edges are bit-identical between neighbours (shared edge samples are written once at \
     cook).",
    "Source tiles stay f32; quantisation happens only in the cook.",
    "No per-frame CPU allocation in render features; scatter and VT requests use frame arenas.",
    "Competitive modes never let a quality setting remove foliage that can hide a player \
     (density and distance clamps).",
    "euc_terrain never stores physics or renderer types; it hands over descriptors.",
];

const MAX_POINTS: usize = 1_000;
const MAX_VIEW_POINTS: usize = 4_096;
const MAX_LINES: u64 = 10_000;

/// A session's terrain document, a resource of its world. The world's `Terrain` and
/// `FoliageInstances` are what it last cooked.
pub struct SessionTerrain {
    pub document: TerrainDocument,
}

impl Resource for SessionTerrain {}

/// Puts a host's own document in a session's world and cooks all of it into the world's
/// `Terrain` and `FoliageInstances` (replacing any there). False, and nothing changes, when
/// the world already has a document.
pub fn install_document(
    world: &mut World,
    mut document: TerrainDocument,
) -> Result<bool, TerrainCookError> {
    if world.resource::<SessionTerrain>().is_some() {
        return Ok(false);
    }
    let mut terrain = Terrain::new(*document.grid());
    let mut foliage = FoliageInstances::default();
    document.recook(&mut terrain, &mut foliage)?;
    world.insert_resource(terrain);
    world.insert_resource(foliage);
    world.insert_resource(SessionTerrain { document });
    Ok(true)
}

/// Terrain tools over a host's headless sessions.
pub struct TerrainSurface {
    sessions: Arc<dyn SessionAccess>,
    capture: Option<Arc<dyn DebugViewCapture>>,
}

impl TerrainSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self {
            sessions,
            capture: None,
        }
    }

    /// Draws `terrain_capture_debug_view`'s pictures with `capture`, and lists that tool.
    pub fn with_capture(mut self, capture: Arc<dyn DebugViewCapture>) -> Self {
        self.capture = Some(capture);
        self
    }
}

/// A drawn debug view `terrain_capture_debug_view` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureView {
    /// Each patch in the colour of its level of detail.
    Lod,
    /// The weights of each tile's first three layer slots as red, green and blue.
    Weights,
}

/// The camera and size of a capture. North is -Z, east is +X, up is +Y.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureRequest {
    pub view: CaptureView,
    pub eye: WorldPos,
    pub target: WorldPos,
    pub fov_y_deg: f32,
    pub width: u32,
    pub height: u32,
}

/// What draws a session's terrain for `terrain_capture_debug_view`: the host's renderer. The
/// cook crate links no renderer, so the host that has one (`euc_engine_mcp`, with
/// `euc_terrain_render`) gives it to the surface.
pub trait DebugViewCapture: Send + Sync {
    /// A PNG of `terrain` drawn as `request` asks, or why there is none.
    fn capture(&self, terrain: &Terrain, request: &CaptureRequest) -> Result<Vec<u8>, String>;
}

/// The least and most pixels a side of a capture has.
const CAPTURE_SIDE: std::ops::RangeInclusive<u64> = 16..=1024;

fn capture_request(args: Args<'_>) -> Result<CaptureRequest, ToolError> {
    let view = match args.required_str("view")? {
        "lod" => CaptureView::Lod,
        "weights" => CaptureView::Weights,
        _ => return Err(ToolError::invalid("/view", "expected lod or weights")),
    };
    let point = |key: &str| -> Result<WorldPos, ToolError> {
        let n = numbers(args.get(key), 3, &format!("/{key}"))?;
        Ok(WorldPos(DVec3::new(n[0], n[1], n[2])))
    };
    let (eye, target) = (point("eye")?, point("target")?);
    if eye.relative_to(target).length() < 0.01 {
        return Err(ToolError::invalid(
            "/target",
            "the target is where the eye is",
        ));
    }
    let side = |key: &str| -> Result<u32, ToolError> {
        match args.get(key) {
            None => Ok(512),
            Some(v) => v
                .as_u64()
                .filter(|n| CAPTURE_SIDE.contains(n))
                .map(|n| n as u32)
                .ok_or_else(|| ToolError::invalid(format!("/{key}"), "expected 16 to 1024")),
        }
    };
    let fov_y_deg = match args.get("fov_deg") {
        None => 60.0,
        Some(v) => v
            .as_f64()
            .filter(|d| (5.0..=120.0).contains(d))
            .ok_or_else(|| ToolError::invalid("/fov_deg", "expected 5 to 120"))?
            as f32,
    };
    Ok(CaptureRequest {
        view,
        eye,
        target,
        fov_y_deg,
        width: side("width")?,
        height: side("height")?,
    })
}

fn world_of(session: &mut dyn SessionMut) -> Result<&mut World, ToolError> {
    session.require_mut::<World>("the world", "The host gives every session a world.")
}

fn no_terrain(id: &str) -> ToolError {
    ToolError::not_found(
        format!("a terrain in session `{id}`"),
        "Call terrain_setup on the session first.",
    )
}

fn document_of<'w>(world: &'w World, id: &str) -> Result<&'w TerrainDocument, ToolError> {
    world
        .resource::<SessionTerrain>()
        .map(|s| &s.document)
        .ok_or_else(|| no_terrain(id))
}

fn terrain_of<'w>(world: &'w World, id: &str) -> Result<&'w Terrain, ToolError> {
    world.resource::<Terrain>().ok_or_else(|| no_terrain(id))
}

fn cook_error(err: TerrainCookError) -> ToolError {
    match err {
        TerrainCookError::BadEdit(reason) => ToolError::failed(format!("refused: {reason}")),
        other => ToolError::failed(other.to_string()),
    }
}

/// Cooks the document's stale region into the world's resources.
fn recook(world: &mut World) -> Result<RecookReport, ToolError> {
    let mut terrain = world
        .remove_resource::<Terrain>()
        .ok_or_else(|| ToolError::failed("the session's Terrain resource is gone"))?;
    let mut foliage = world
        .remove_resource::<FoliageInstances>()
        .unwrap_or_default();
    let result = match world.resource_mut::<SessionTerrain>() {
        Some(session) => session.document.recook(&mut terrain, &mut foliage),
        None => Ok(RecookReport::default()),
    };
    world.insert_resource(terrain);
    world.insert_resource(foliage);
    result.map_err(cook_error)
}

fn cell_text(cell: CellId) -> String {
    format!("{}/{}/{}/{}", cell.level(), cell.x(), cell.y(), cell.slab())
}

fn parse_cell(text: &str, pointer: &str) -> Result<CellId, ToolError> {
    let bad = || ToolError::invalid(pointer, "expected a cell as `level/x/y/slab`");
    let parts: Vec<&str> = text.split('/').collect();
    if parts.len() != 4 {
        return Err(bad());
    }
    let level = parts[0].parse::<u8>().map_err(|_| bad())?;
    let x = parts[1].parse::<u32>().map_err(|_| bad())?;
    let y = parts[2].parse::<u32>().map_err(|_| bad())?;
    let slab = parts[3].parse::<u8>().map_err(|_| bad())?;
    CellId::new(level, x, y, slab).ok_or_else(bad)
}

fn numbers(value: Option<&Value>, count: usize, pointer: &str) -> Result<Vec<f64>, ToolError> {
    let what = || ToolError::invalid(pointer, format!("expected {count} finite numbers"));
    let Some(Value::Array(parts)) = value else {
        return Err(what());
    };
    let out: Vec<f64> = parts.iter().filter_map(Value::as_f64).collect();
    if parts.len() != count || out.len() != count || out.iter().any(|n| !n.is_finite()) {
        return Err(what());
    }
    Ok(out)
}

fn parse_pos(value: Option<&Value>, pointer: &str) -> Result<WorldPos, ToolError> {
    let n = numbers(value, 3, pointer)?;
    Ok(WorldPos(DVec3::new(n[0], n[1], n[2])))
}

fn parse_xz(value: Option<&Value>, pointer: &str) -> Result<[f64; 2], ToolError> {
    let n = numbers(value, 2, pointer)?;
    Ok([n[0], n[1]])
}

fn rect(args: Args<'_>) -> Result<([f64; 2], [f64; 2]), ToolError> {
    let min = parse_xz(args.get("min"), "/min")?;
    let max = parse_xz(args.get("max"), "/max")?;
    if min[0] > max[0] || min[1] > max[1] {
        return Err(ToolError::invalid("/max", "min must not be past max"));
    }
    Ok((min, max))
}

fn number(object: &Map<String, Value>, key: &str, pointer: &str) -> Result<Option<f64>, ToolError> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => match value.as_f64() {
            Some(n) if n.is_finite() => Ok(Some(n)),
            _ => Err(ToolError::invalid(
                format!("{pointer}/{key}"),
                "expected a finite number",
            )),
        },
    }
}

fn required_number(
    object: &Map<String, Value>,
    key: &str,
    pointer: &str,
) -> Result<f64, ToolError> {
    number(object, key, pointer)?
        .ok_or_else(|| ToolError::invalid(format!("{pointer}/{key}"), "required"))
}

fn layer_id(value: Option<&Value>, pointer: &str) -> Result<TerrainLayerId, ToolError> {
    value
        .and_then(Value::as_u64)
        .and_then(|v| u16::try_from(v).ok())
        .filter(|v| *v != u16::MAX)
        .map(TerrainLayerId)
        .ok_or_else(|| ToolError::invalid(pointer, "expected a layer id from terrain_info"))
}

fn args_object<'a>(args: Args<'a>) -> &'a Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    args.0
        .as_object()
        .unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

fn receipt_json(receipt: &EditReceipt) -> Value {
    json!({
        "edit": receipt.id.0,
        "kind": receipt.kind,
        "changed_cells": receipt.changed_cells.iter().map(|c| cell_text(*c)).collect::<Vec<_>>(),
        "stale_tiles": receipt.stale_tiles,
        "stale_foliage": receipt.stale_foliage,
    })
}

fn report_json(report: &RecookReport, world: &World) -> Value {
    json!({
        "tiles": report.tiles.iter().map(|c| cell_text(*c)).collect::<Vec<_>>(),
        "foliage": report.foliage.iter().map(|c| cell_text(*c)).collect::<Vec<_>>(),
        "revision": world.resource::<Terrain>().map_or(0, Terrain::revision),
    })
}

/// Applies an edit, cooks again unless `recook` is false, and says what happened.
fn edit(
    world: &mut World,
    id: &str,
    args: Args<'_>,
    edit: TerrainEdit,
) -> Result<Value, ToolError> {
    let session = world
        .resource_mut::<SessionTerrain>()
        .ok_or_else(|| no_terrain(id))?;
    let receipt = session.document.apply(edit).map_err(cook_error)?;
    finish(world, args, &receipt)
}

fn finish(world: &mut World, args: Args<'_>, receipt: &EditReceipt) -> Result<Value, ToolError> {
    let mut out = receipt_json(receipt);
    if args.bool("recook").unwrap_or(true) {
        let report = recook(world)?;
        out["recooked"] = report_json(&report, world);
        out["stale_tiles"] = json!(0);
        out["stale_foliage"] = json!(0);
    } else {
        out["recooked"] = Value::Null;
    }
    Ok(out)
}

fn setup(world: &mut World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    if world.resource::<SessionTerrain>().is_some() {
        return Err(ToolError::failed(format!(
            "session `{id}` already has a terrain; open a new session for another"
        )));
    }
    let side = match args.get("cells_per_side") {
        None => 2,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=4).contains(n))
            .ok_or_else(|| ToolError::invalid("/cells_per_side", "expected 1 to 4"))?
            as u32,
    };
    let mut document = forest_document(side);
    if !args.bool("foliage").unwrap_or(true) {
        let splines: Vec<SplineRoad> = document.splines().cloned().collect();
        document = TerrainDocument::new(
            document.sources().clone(),
            document.layers().to_vec(),
            splines,
            None,
        )
        .map_err(cook_error)?;
    }
    install_document(world, document).map_err(cook_error)?;
    let mut out = info(world, id)?;
    out["created"] = json!(true);
    Ok(out)
}

fn info(world: &World, id: &str) -> Result<Value, ToolError> {
    let document = document_of(world, id)?;
    let terrain = terrain_of(world, id)?;
    let grid = document.grid();
    let cells: Vec<CellId> = document.sources().cells().collect();
    let bounds = cells.iter().fold(None, |acc: Option<[f64; 4]>, cell| {
        let b = cell.bounds(grid);
        let r = [b.min.0.x, b.min.0.z, b.max.0.x, b.max.0.z];
        Some(match acc {
            None => r,
            Some(a) => [
                a[0].min(r[0]),
                a[1].min(r[1]),
                a[2].max(r[2]),
                a[3].max(r[3]),
            ],
        })
    });
    let layers: Vec<Value> = document
        .layers()
        .iter()
        .map(|l| {
            json!({
                "id": l.id.0, "name": l.name, "surface": l.surface,
                "nav_area": format!("{:?}", l.nav_area),
            })
        })
        .collect();
    let splines: Vec<Value> = document.splines().map(spline_json).collect();
    let foliage = document.foliage().map(|f| {
        let instances = world
            .resource::<FoliageInstances>()
            .map_or(0, FoliageInstances::len);
        json!({
            "types": f.types.iter().enumerate().map(|(i, t)| json!({
                "type": i, "name": t.name, "tier": format!("{:?}", t.tier),
                "min_spacing_m": t.min_spacing_m, "collision": format!("{:?}", t.collision),
                "cull_distance_m": t.cull_distance_m,
            })).collect::<Vec<_>>(),
            "rules": f.rules.len(),
            "placements": f.placements.len(),
            "exclusions": f.exclusions.len(),
            "instances": instances,
        })
    });
    Ok(json!({
        "leaf_size_m": grid.leaf_size_m,
        "cells": cells.len(),
        "bounds": bounds.map(|b| json!({ "min": [b[0], b[1]], "max": [b[2], b[3]] })),
        "layers": layers,
        "splines": splines,
        "foliage": foliage,
        "history": { "undo": document.history().len(), "redo": document.redo_list().len() },
        "stale": { "tiles": document.stale_tiles().len(), "foliage": document.stale_foliage().len() },
        "revision": terrain.revision(),
    }))
}

fn spline_json(spline: &SplineRoad) -> Value {
    json!({
        "id": spline.id,
        "kind": kind_name(spline.kind),
        "points": spline.points.iter().map(|p| json!({
            "pos": [p.pos.0.x, p.pos.0.y, p.pos.0.z], "width_m": p.width_m, "bank_rad": p.bank_rad,
        })).collect::<Vec<_>>(),
        "surface_layer": spline.surface_layer.0,
        "shoulder_layer": spline.shoulder_layer.map(|l| l.0),
        "flatten_falloff_m": spline.flatten_falloff_m,
        "priority": spline.priority,
        "lanes": spline.lanes.len(),
    })
}

fn kind_name(kind: SplineKind) -> &'static str {
    match kind {
        SplineKind::Road => "road",
        SplineKind::River => "river",
        SplineKind::Path => "path",
        SplineKind::Rail => "rail",
    }
}

fn sample(world: &World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    let terrain = terrain_of(world, id)?;
    let Some(Value::Array(points)) = args.get("points") else {
        return Err(ToolError::invalid(
            "/points",
            "expected a list of [x, y, z]",
        ));
    };
    if points.is_empty() || points.len() > MAX_POINTS {
        return Err(ToolError::invalid("/points", "expected 1 to 1,000 points"));
    }
    let mut out = Vec::with_capacity(points.len());
    for (at, point) in points.iter().enumerate() {
        let pos = parse_pos(Some(point), &format!("/points/{at}"))?;
        let s = terrain.sample(pos);
        let precision = match s.precision {
            SamplePrecision::Tile => json!("tile"),
            SamplePrecision::Hlod(spacing) => json!({ "hlod_spacing_m": spacing }),
            SamplePrecision::Missing => json!("missing"),
        };
        out.push(json!({
            "height_m": s.height_m,
            "normal": [s.normal.x, s.normal.y, s.normal.z],
            "layer": s.layer.map(|l| l.0),
            "surface": terrain.surface_at(pos),
            "hole": s.hole,
            "precision": precision,
        }));
    }
    Ok(Value::Array(out))
}

fn tile_info(world: &World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    let terrain = terrain_of(world, id)?;
    let document = document_of(world, id)?;
    let cell = match (args.str("cell"), args.get("pos")) {
        (Some(text), _) => parse_cell(text, "/cell")?,
        (None, Some(pos)) => CellId::from_world(parse_pos(Some(pos), "/pos")?, 0, terrain.grid()),
        (None, None) => return Err(ToolError::invalid("/cell", "give a cell or a pos")),
    };
    let source = document.sources().tile(cell);
    let mut out = json!({
        "cell": cell_text(cell),
        "has_source": source.is_some(),
        "source_layers": source.map(|s| s.layers.iter().map(|l| l.id.0).collect::<Vec<_>>()),
        "stale": document.stale_tiles().contains(&cell),
        "resident": false,
    });
    if let Some(tile) = terrain.tile(cell) {
        let q = tile.quads_per_side();
        let mut holes = 0u32;
        for qz in 0..q {
            for qx in 0..q {
                holes += u32::from(tile.is_hole(qx, qz));
            }
        }
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for j in 0..tile.resolution() {
            for i in 0..tile.resolution() {
                let h = tile.height(i, j).unwrap_or(0.0);
                lo = lo.min(h);
                hi = hi.max(h);
            }
        }
        out["resident"] = json!(true);
        out["resolution"] = json!(tile.resolution());
        out["spacing_m"] = json!(tile.spacing_m());
        out["layers"] = json!(tile.layer_ids().iter().map(|l| l.0).collect::<Vec<_>>());
        out["holes"] = json!(holes);
        out["height_m"] = json!({ "min": lo, "max": hi });
        out["height_step_m"] = json!(tile.height_scale_m());
        out["bytes"] = json!(tile.encode().len());
        out["revision"] = json!(terrain.tile_revision(cell));
    }
    Ok(out)
}

fn stroke(world: &mut World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    let object = args_object(args);
    let op = match args.required_str("op")? {
        "raise" => BrushOp::Raise,
        "lower" => BrushOp::Lower,
        "smooth" => BrushOp::Smooth,
        "flatten" => BrushOp::Flatten {
            height_m: required_number(object, "height_m", "")? as f32,
        },
        "paint" => BrushOp::Paint {
            layer: layer_id(args.get("layer"), "/layer")?,
        },
        "hole" => BrushOp::Hole { cut: true },
        "fill" => BrushOp::Hole { cut: false },
        "erode" => BrushOp::Erode(erosion(args)?),
        _ => {
            return Err(ToolError::invalid(
                "/op",
                "expected raise, lower, smooth, flatten, paint, hole, fill or erode",
            ))
        }
    };
    let Some(Value::Array(points)) = args.get("samples") else {
        return Err(ToolError::invalid(
            "/samples",
            "expected a list of [x, z] or [x, z, pressure]",
        ));
    };
    let mut samples = Vec::with_capacity(points.len());
    for (at, point) in points.iter().enumerate() {
        let pointer = format!("/samples/{at}");
        let n = match point.as_array().map(Vec::len) {
            Some(3) => numbers(Some(point), 3, &pointer)?,
            _ => numbers(Some(point), 2, &pointer)?,
        };
        samples.push(StrokeSample {
            x: n[0],
            z: n[1],
            pressure: n.get(2).copied().unwrap_or(1.0) as f32,
        });
    }
    let stroke = BrushStroke {
        op,
        samples,
        radius_m: required_number(object, "radius_m", "")? as f32,
        falloff: number(object, "falloff", "")?.unwrap_or(0.5) as f32,
        strength: required_number(object, "strength", "")? as f32,
    };
    edit(world, id, args, TerrainEdit::Stroke(stroke))
}

/// An erosion's kind and parameters from `erosion`, `iterations`, `talus_slope` and
/// `rain_m_per_s` (TERR-25). The document checks their ranges.
fn erosion(args: Args<'_>) -> Result<Erosion, ToolError> {
    let object = args_object(args);
    let iterations = match args.get("iterations") {
        None => 32,
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or_else(|| ToolError::invalid("/iterations", "expected 1 to 256"))?,
    };
    match args
        .get("erosion")
        .map_or(Some("thermal"), Value::as_str)
        .unwrap_or("")
    {
        "thermal" => Ok(Erosion::Thermal {
            iterations,
            talus_slope: number(object, "talus_slope", "")?.unwrap_or(1.0) as f32,
        }),
        "hydraulic" => Ok(Erosion::Hydraulic {
            iterations,
            rain_m_per_s: number(object, "rain_m_per_s", "")?.unwrap_or(0.01) as f32,
        }),
        _ => Err(ToolError::invalid(
            "/erosion",
            "expected thermal or hydraulic",
        )),
    }
}

fn parse_spline(value: Option<&Value>) -> Result<SplineRoad, ToolError> {
    let pointer = "/spline";
    let Some(Value::Object(object)) = value else {
        return Err(ToolError::invalid(pointer, "expected a spline object"));
    };
    let id = object
        .get("id")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ToolError::invalid("/spline/id", "expected an id from 0"))?;
    let kind = match object.get("kind").and_then(Value::as_str).unwrap_or("road") {
        "road" => SplineKind::Road,
        "river" => SplineKind::River,
        "path" => SplineKind::Path,
        "rail" => SplineKind::Rail,
        _ => {
            return Err(ToolError::invalid(
                "/spline/kind",
                "expected road, river, path or rail",
            ))
        }
    };
    let Some(Value::Array(list)) = object.get("points") else {
        return Err(ToolError::invalid(
            "/spline/points",
            "expected a list of points",
        ));
    };
    let mut points = Vec::with_capacity(list.len());
    for (at, point) in list.iter().enumerate() {
        let pointer = format!("/spline/points/{at}");
        let Some(p) = point.as_object() else {
            return Err(ToolError::invalid(
                pointer,
                "expected { pos, width_m, bank_rad? }",
            ));
        };
        points.push(SplinePoint {
            pos: parse_pos(p.get("pos"), &format!("{pointer}/pos"))?,
            width_m: required_number(p, "width_m", &pointer)? as f32,
            bank_rad: number(p, "bank_rad", &pointer)?.unwrap_or(0.0) as f32,
        });
    }
    let mut lanes = Vec::new();
    if let Some(list) = object.get("lanes") {
        let Some(list) = list.as_array() else {
            return Err(ToolError::invalid(
                "/spline/lanes",
                "expected a list of lanes",
            ));
        };
        for (at, lane) in list.iter().enumerate() {
            let pointer = format!("/spline/lanes/{at}");
            let Some(l) = lane.as_object() else {
                return Err(ToolError::invalid(pointer, "expected a lane object"));
            };
            let direction = match l
                .get("direction")
                .and_then(Value::as_str)
                .unwrap_or("forward")
            {
                "forward" => LaneDirection::Forward,
                "backward" => LaneDirection::Backward,
                "both" => LaneDirection::Both,
                _ => {
                    return Err(ToolError::invalid(
                        format!("{pointer}/direction"),
                        "expected forward, backward or both",
                    ))
                }
            };
            let kind = match l.get("kind").and_then(Value::as_str).unwrap_or("car") {
                "car" => LaneKind::Car,
                "bus" => LaneKind::Bus,
                "bike" => LaneKind::Bike,
                "tram" => LaneKind::Tram,
                "rail" => LaneKind::Rail,
                "sidewalk" => LaneKind::Sidewalk,
                "parking" => LaneKind::Parking,
                _ => {
                    return Err(ToolError::invalid(
                        format!("{pointer}/kind"),
                        "expected car, bus, bike, tram, rail, sidewalk or parking",
                    ))
                }
            };
            lanes.push(LaneDesc {
                offset_m: required_number(l, "offset_m", &pointer)? as f32,
                width_m: required_number(l, "width_m", &pointer)? as f32,
                direction,
                speed_limit_mps: number(l, "speed_limit_mps", &pointer)?.unwrap_or(13.9) as f32,
                kind,
            });
        }
    }
    let shoulder_layer = match object.get("shoulder_layer") {
        None | Some(Value::Null) => None,
        value => Some(layer_id(value, "/spline/shoulder_layer")?),
    };
    Ok(SplineRoad {
        id,
        kind,
        points,
        profile: RoadProfile::flat(number(object, "lift_m", pointer)?.unwrap_or(0.0) as f32),
        lanes,
        surface_layer: layer_id(object.get("surface_layer"), "/spline/surface_layer")?,
        shoulder_layer,
        flatten_falloff_m: number(object, "flatten_falloff_m", pointer)?.unwrap_or(4.0) as f32,
        priority: match object.get("priority") {
            None => 0,
            Some(v) => v
                .as_i64()
                .and_then(|p| i16::try_from(p).ok())
                .ok_or_else(|| {
                    ToolError::invalid("/spline/priority", "expected -32768 to 32767")
                })?,
        },
    })
}

fn place_foliage(world: &mut World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    let Some(Value::Array(list)) = args.get("placements") else {
        return Err(ToolError::invalid(
            "/placements",
            "expected a list of placements",
        ));
    };
    let mut placements = Vec::with_capacity(list.len());
    for (at, item) in list.iter().enumerate() {
        let pointer = format!("/placements/{at}");
        let Some(p) = item.as_object() else {
            return Err(ToolError::invalid(
                pointer,
                "expected { type, pos, yaw_deg?, scale? }",
            ));
        };
        let type_index = p
            .get("type")
            .and_then(Value::as_u64)
            .and_then(|v| u16::try_from(v).ok())
            .ok_or_else(|| {
                ToolError::invalid(format!("{pointer}/type"), "expected a type index")
            })?;
        let yaw = number(p, "yaw_deg", &pointer)?.unwrap_or(0.0) as f32;
        placements.push(FoliagePlacement {
            type_index,
            position: parse_pos(p.get("pos"), &format!("{pointer}/pos"))?,
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), yaw.to_radians()),
            scale: number(p, "scale", &pointer)?.unwrap_or(1.0) as f32,
        });
    }
    edit(world, id, args, TerrainEdit::PlaceFoliage(placements))
}

fn history(world: &World, id: &str) -> Result<Value, ToolError> {
    let document = document_of(world, id)?;
    let row = |(edit_id, edit): (crate::EditId, &TerrainEdit)| json!({ "edit": edit_id.0, "kind": edit.kind(), "summary": summary(edit) });
    Ok(json!({
        "undo": document.history().map(row).collect::<Vec<_>>(),
        "redo": document.redo_list().map(row).collect::<Vec<_>>(),
        "log_bytes": encode_edits(document.history().map(|(_, e)| e)).len(),
    }))
}

fn summary(edit: &TerrainEdit) -> String {
    match edit {
        TerrainEdit::Stroke(s) => format!(
            "{:?} with a {} m brush, {} samples",
            s.op,
            s.radius_m,
            s.samples.len()
        ),
        TerrainEdit::PlaceSpline(s) => {
            format!(
                "{} {} through {} points",
                kind_name(s.kind),
                s.id,
                s.points.len()
            )
        }
        TerrainEdit::RemoveSpline { id } => format!("spline {id} removed"),
        TerrainEdit::PlaceFoliage(p) => format!("{} instances placed", p.len()),
        TerrainEdit::EraseFoliage(z) => format!(
            "foliage erased from [{}, {}] to [{}, {}]",
            z.min[0], z.min[1], z.max[0], z.max[1]
        ),
        TerrainEdit::Erode(e) => format!(
            "{:?} erosion from [{}, {}] to [{}, {}] at strength {}",
            e.erosion, e.min[0], e.min[1], e.max[0], e.max[1], e.strength
        ),
    }
}

fn debug_view(world: &World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    let terrain = terrain_of(world, id)?;
    let (min, max) = rect(args)?;
    let spacing = match args.get("spacing_m") {
        None => 4.0,
        Some(v) => v
            .as_f64()
            .filter(|s| (0.25..=1024.0).contains(s))
            .ok_or_else(|| ToolError::invalid("/spacing_m", "expected 0.25 to 1024"))?,
    };
    let view = match args.required_str("view")? {
        "height" => TerrainDataView::Height,
        "slope" => TerrainDataView::Slope,
        "layer" => TerrainDataView::Layer,
        "weight" => TerrainDataView::Weight(layer_id(args.get("layer"), "/layer")?),
        "surface" => TerrainDataView::Surface,
        "holes" => TerrainDataView::Holes,
        "density" => TerrainDataView::Density(match args.get("type") {
            None => None,
            Some(v) => Some(
                v.as_u64()
                    .and_then(|t| u16::try_from(t).ok())
                    .ok_or_else(|| ToolError::invalid("/type", "expected a type index"))?,
            ),
        }),
        _ => {
            return Err(ToolError::invalid(
                "/view",
                "expected height, slope, layer, weight, surface, holes or density",
            ))
        }
    };
    let grid = DebugGrid::over(min, max, spacing)
        .filter(|g| g.len() <= MAX_VIEW_POINTS)
        .ok_or_else(|| {
            ToolError::invalid(
                "/spacing_m",
                "the grid would have more than 4,096 points: use a larger spacing or a smaller box",
            )
        })?;
    let mut values = Vec::new();
    terrain.debug_grid(
        view,
        &grid,
        world.resource::<FoliageInstances>(),
        &mut values,
    );
    let known: Vec<f32> = values.iter().copied().filter(|v| !v.is_nan()).collect();
    let stats = (!known.is_empty()).then(|| {
        let lo = known.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = known.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mean = known.iter().map(|v| f64::from(*v)).sum::<f64>() / known.len() as f64;
        json!({ "min": lo, "max": hi, "mean": mean, "known": known.len() })
    });
    Ok(json!({
        "view": args.required_str("view")?,
        "min": grid.min,
        "spacing_m": grid.spacing_m,
        "columns": grid.columns,
        "rows": grid.rows,
        "values": values.iter().map(|v| if v.is_nan() { Value::Null } else { json!(v) }).collect::<Vec<_>>(),
        "stats": stats,
    }))
}

impl TerrainSurface {
    fn capture_debug_view(&self, id: &str, args: Args<'_>) -> Result<ToolOutput, ToolError> {
        let capture = self.capture.clone().ok_or_else(|| ToolError::UnknownTool {
            name: "terrain_capture_debug_view".into(),
            hint: "This host draws no pictures: terrain_debug_view gives the views as numbers."
                .into(),
        })?;
        let request = capture_request(args)?;
        let png = self.sessions.with_session(id, |session| {
            let world = world_of(session)?;
            let terrain = terrain_of(world, id)?;
            capture
                .capture(terrain, &request)
                .map_err(ToolError::failed)
        })?;
        let view = match request.view {
            CaptureView::Lod => "lod",
            CaptureView::Weights => "weights",
        };
        Ok(ToolOutput::new(json!({
            "view": view,
            "eye": [request.eye.0.x, request.eye.0.y, request.eye.0.z],
            "target": [request.target.0.x, request.target.0.y, request.target.0.z],
            "fov_deg": request.fov_y_deg,
            "width": request.width,
            "height": request.height,
            "png": "sent as an image",
        }))
        .with_image(Image::png(png)))
    }
}

fn debug_lines(world: &World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    let terrain = terrain_of(world, id)?;
    let document = document_of(world, id)?;
    let (min, max) = rect(args)?;
    let limit = match args.get("limit") {
        None => 2_000,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_LINES).contains(n))
            .ok_or_else(|| ToolError::invalid("/limit", "expected 1 to 10000"))?,
    } as usize;
    let origin = WorldPos(DVec3::new(min[0], 0.0, min[1]));
    let mut draw = DebugDraw::new();
    let mut counts = Map::new();
    if args.bool("tiles").unwrap_or(true) {
        let holes = args.bool("holes").unwrap_or(true);
        let n = draw_tiles(terrain, min, max, holes, origin, &mut draw);
        counts.insert("tiles".into(), json!(n));
    }
    if args.bool("splines").unwrap_or(true) {
        let roads = document.road_curves().map_err(cook_error)?;
        let near: Vec<_> = roads
            .into_iter()
            .filter(|r| {
                let b = r.bounds();
                b.max.0.x >= min[0]
                    && b.min.0.x <= max[0]
                    && b.max.0.z >= min[1]
                    && b.min.0.z <= max[1]
            })
            .collect();
        counts.insert(
            "splines".into(),
            json!(draw_splines(&near, origin, &mut draw)),
        );
    }
    let lines = draw.lines();
    let r = |v: f32| f64::from((v * 1000.0).round()) / 1000.0;
    Ok(json!({
        "origin": [origin.0.x, origin.0.y, origin.0.z],
        "counts": counts,
        "total": lines.len(),
        "truncated": lines.len() > limit,
        "lines": lines.iter().take(limit).map(|l| json!([r(l.a.x), r(l.a.y), r(l.a.z), r(l.b.x), r(l.b.y), r(l.b.z)])).collect::<Vec<_>>(),
    }))
}

/// Most instances `terrain_foliage_preview` returns.
const MAX_PREVIEW_INSTANCES: usize = 4096;

fn parse_curve(
    value: Option<&Value>,
    pointer: &str,
) -> Result<euc_terrain::DensityCurve, ToolError> {
    let Some(value) = value else {
        return Ok(euc_terrain::DensityCurve::one());
    };
    let points = value
        .as_array()
        .ok_or_else(|| ToolError::invalid(pointer, "expected [[x, y], ...]"))?
        .iter()
        .map(|p| {
            let n = numbers(Some(p), 2, pointer)?;
            Ok([n[0] as f32, n[1] as f32])
        })
        .collect::<Result<Vec<_>, ToolError>>()?;
    euc_terrain::DensityCurve::new(points).map_err(|e| ToolError::invalid(pointer, e.to_string()))
}

/// A scatter rule from a tool's JSON.
fn parse_rule(value: Option<&Value>) -> Result<ScatterRule, ToolError> {
    let at = |key: &str| format!("/rule/{key}");
    let rule = value
        .and_then(Value::as_object)
        .ok_or_else(|| ToolError::invalid("/rule", "expected a rule object"))?;
    let type_index = rule
        .get("type")
        .and_then(Value::as_u64)
        .and_then(|v| u16::try_from(v).ok())
        .ok_or_else(|| ToolError::invalid(at("type"), "expected a foliage type index"))?;
    let density = rule
        .get("density")
        .and_then(Value::as_f64)
        .ok_or_else(|| ToolError::invalid(at("density"), "expected instances per m²"))?;
    let seed = rule
        .get("seed")
        .and_then(Value::as_u64)
        .ok_or_else(|| ToolError::invalid(at("seed"), "expected an integer seed"))?;
    let mut out = ScatterRule::new(type_index, density as f32, seed);
    out.slope_deg = parse_curve(rule.get("slope_deg"), &at("slope_deg"))?;
    out.altitude_m = parse_curve(rule.get("altitude_m"), &at("altitude_m"))?;
    if let Some(layers) = rule.get("layers") {
        let layers = layers
            .as_array()
            .ok_or_else(|| ToolError::invalid(at("layers"), "expected a list"))?;
        for l in layers {
            let id = l
                .get("layer")
                .and_then(Value::as_u64)
                .and_then(|v| u8::try_from(v).ok())
                .ok_or_else(|| ToolError::invalid(at("layers"), "expected a layer id"))?;
            let curve = parse_curve(l.get("curve"), &at("layers"))?;
            out.layer_weights.push((TerrainLayerId(id.into()), curve));
        }
    }
    if let Some(spline) = rule.get("spline") {
        let kind = match spline.get("kind").and_then(Value::as_str) {
            Some("road") => SplineKind::Road,
            Some("river") => SplineKind::River,
            Some("path") => SplineKind::Path,
            Some("rail") => SplineKind::Rail,
            _ => {
                return Err(ToolError::invalid(
                    at("spline/kind"),
                    "expected road, river, path or rail",
                ))
            }
        };
        out.spline_distance = Some((kind, parse_curve(spline.get("curve"), &at("spline/curve"))?));
    }
    if let Some(noise) = rule.get("noise") {
        out.noise = Some(euc_terrain::ScatterNoise {
            seed: noise.get("seed").and_then(Value::as_u64).unwrap_or(0),
            scale_m: noise
                .get("scale_m")
                .and_then(Value::as_f64)
                .ok_or_else(|| ToolError::invalid(at("noise/scale_m"), "expected metres"))?
                as f32,
            curve: parse_curve(noise.get("curve"), &at("noise/curve"))?,
        });
    }
    out.validate()
        .map_err(|e| ToolError::invalid("/rule", e.to_string()))?;
    Ok(out)
}

fn foliage_preview(world: &World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    let terrain = terrain_of(world, id)?;
    let document = document_of(world, id)?;
    let (min, max) = rect(args)?;
    let index = |key: &str| {
        args.u64(key)
            .map(|v| v as usize)
            .ok_or_else(|| ToolError::invalid(format!("/{key}"), "expected a rule index"))
    };
    let change = match args.required_str("change")? {
        "add" => RuleChange::Add(parse_rule(args.get("rule"))?),
        "replace" => RuleChange::Replace {
            index: index("index")?,
            rule: parse_rule(args.get("rule"))?,
        },
        "remove" => RuleChange::Remove {
            index: index("index")?,
        },
        _ => {
            return Err(ToolError::invalid(
                "/change",
                "expected add, replace or remove",
            ))
        }
    };
    let preview = document
        .preview_rule(terrain, &change, min, max)
        .map_err(cook_error)?;
    let r = |v: f64| (v * 1000.0).round() / 1000.0;
    let name = |c: PreviewChange| match c {
        PreviewChange::Kept => "kept",
        PreviewChange::Added => "added",
        PreviewChange::Removed => "removed",
    };
    let mut out = json!({
        "cells": preview.cells.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
        "by_type": preview.by_type.iter().map(|(t, (b, a))| json!({ "type": t, "before": b, "after": a })).collect::<Vec<_>>(),
        "kept": preview.count(PreviewChange::Kept),
        "added": preview.count(PreviewChange::Added),
        "removed": preview.count(PreviewChange::Removed),
        "truncated": preview.instances.len() > MAX_PREVIEW_INSTANCES,
        "instances": preview.instances.iter().take(MAX_PREVIEW_INSTANCES).map(|i| json!({
            "type": i.type_index,
            "pos": [r(i.position.0.x), r(i.position.0.y), r(i.position.0.z)],
            "scale": r(f64::from(i.scale)),
            "change": name(i.change),
        })).collect::<Vec<_>>(),
    });
    if args.bool("lines").unwrap_or(false) {
        let origin = WorldPos(DVec3::new(min[0], 0.0, min[1]));
        let mut draw = DebugDraw::new();
        draw_rule_preview(&preview, origin, &mut draw);
        let lines = draw.lines();
        let r = |v: f32| f64::from((v * 1000.0).round()) / 1000.0;
        out["origin"] = json!([origin.0.x, origin.0.y, origin.0.z]);
        out["lines_truncated"] = json!(lines.len() > MAX_LINES as usize);
        out["lines"] = json!(lines
            .iter()
            .take(MAX_LINES as usize)
            .map(|l| json!([r(l.a.x), r(l.a.y), r(l.a.z), r(l.b.x), r(l.b.y), r(l.b.z)]))
            .collect::<Vec<_>>());
    }
    Ok(out)
}

fn vec_schema(n: usize, description: &str) -> Value {
    json!({
        "type": "array", "items": { "type": "number" }, "minItems": n, "maxItems": n,
        "description": description
    })
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

fn erosion_kind() -> Value {
    json!({ "enum": ["thermal", "hydraulic"], "description": "How erode weathers the ground. Default thermal." })
}

fn iterations() -> Value {
    json!({ "type": "integer", "minimum": 1, "maximum": crate::MAX_EROSION_ITERATIONS, "description": "Erosion steps. Default 32." })
}

fn talus_slope() -> Value {
    json!({ "type": "number", "minimum": 0, "maximum": crate::MAX_TALUS_SLOPE, "description": "Thermal: the steepest ground that holds, rise over run. Default 1." })
}

fn rain() -> Value {
    json!({ "type": "number", "minimum": 0, "maximum": crate::MAX_RAIN_M_PER_S, "description": "Hydraulic: metres of rain a second. Default 0.01." })
}

fn recook_arg() -> Value {
    json!({ "type": "boolean", "description": "Cook the stale region again after the edit, so the read tools see it. Default true." })
}

impl AgentSurface for TerrainSurface {
    fn namespace(&self) -> &'static str {
        "terrain"
    }

    fn summary(&self) -> &'static str {
        "A session's terrain as an editable document: sculpt, paint and cut holes with brush strokes, place and remove road splines, place and erase foliage, undo and redo, cook the edited region again, and read the ground, tiles, history and debug views."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let session = || json!({ "session": session_arg() });
        let with = |extra: Value| {
            let mut props = session();
            if let (Some(p), Value::Object(extra)) = (props.as_object_mut(), extra) {
                p.extend(extra);
            }
            props
        };
        let min = || vec_schema(2, "The near corner [x, z] on the ground, in world metres.");
        let max = || vec_schema(2, "The far corner [x, z] on the ground, in world metres.");
        let mut tools = vec![
            ToolDesc::new(
                "terrain_setup",
                "Give a session a terrain",
                "Puts the engine's forest test world in a session as an editable terrain document and cooks it: rolling hills of 128 m cells from the world origin towards +X and +Z, four layers (forest floor 0, rock 1, meadow 2, road 3), a road along X through the middle (spline 1), and persistent foliage (five tree, bush and rock types and a grass) unless foliage is false. The session's world then holds the Terrain and FoliageInstances resources other systems read. Call it once per session before the other terrain_* tools. Returns what terrain_info returns.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"bounds": {"type": "object", "properties": {"max": {"type": "array", "items": {"type": "number"}}, "min": {"type": "array", "items": {"type": "number"}}}}, "cells": {"type": "integer"}, "created": {"type": "boolean"}, "foliage": {"type": ["object", "null"], "properties": {"exclusions": {"type": "integer"}, "instances": {"type": "integer"}, "placements": {"type": "integer"}, "rules": {"type": "integer"}, "types": {"type": "array", "items": {"type": "object", "properties": {"collision": {"type": "string"}, "cull_distance_m": {"type": "number"}, "min_spacing_m": {"type": "number"}, "name": {"type": "string"}, "tier": {"type": "string"}, "type": {"type": "integer"}}}}}}, "history": {"type": "object", "properties": {"redo": {"type": "integer"}, "undo": {"type": "integer"}}}, "layers": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "integer"}, "name": {"type": "string"}, "nav_area": {"type": "string"}, "surface": {"type": "integer"}}}}, "leaf_size_m": {"type": "number"}, "revision": {"type": "integer"}, "splines": {"type": "array", "items": {"type": "object", "properties": {"flatten_falloff_m": {"type": "number"}, "id": {"type": "integer"}, "kind": {"type": "string"}, "lanes": {"type": "integer"}, "points": {"type": "array", "items": {"type": "object"}}, "priority": {"type": "integer"}, "shoulder_layer": {}, "surface_layer": {"type": "integer"}}}}, "stale": {"type": "object", "properties": {"foliage": {"type": "integer"}, "tiles": {"type": "integer"}}}}, "required": ["bounds", "cells", "created", "foliage", "history", "layers", "leaf_size_m", "revision", "splines", "stale"]}))
            .example("A 2 x 2 cell forest", json!({ "session": "s1" }))
            .example("Bare ground, 3 x 3 cells", json!({ "session": "s1", "cells_per_side": 3, "foliage": false }))
            .input(object(
                with(json!({
                    "cells_per_side": { "type": "integer", "minimum": 1, "maximum": 4, "description": "Cells along each side. Default 2 (256 m)." },
                    "foliage": { "type": "boolean", "description": "Cook persistent foliage. Default true." }
                })),
                &["session"],
            )),
            ToolDesc::new(
                "terrain_info",
                "Describe the session's terrain",
                "Returns the cells and their bounds, the layer table, the splines, the foliage types with the counts of rules, hand placements, exclusions and cooked instances, the undo and redo depths, how many tiles and foliage lists are stale, and the Terrain resource's revision.",
                Permission::WorldRead,
            )
            .example("The terrain of s1", json!({ "session": "s1" }))
            .input(object(session(), &["session"])),
            ToolDesc::new(
                "terrain_sample",
                "Sample the ground",
                "Samples the cooked ground under each point (its y is ignored): height, normal, the dominant layer, its surface type, whether the quad is a hole, and what was read (a tile, a far heightfield or nothing).",
                Permission::WorldRead,
            )
            .example("Two points", json!({ "session": "s1", "points": [[10, 0, 10], [200, 0, 64]] }))
            .input(object(
                with(json!({
                    "points": { "type": "array", "minItems": 1, "maxItems": MAX_POINTS, "items": vec_schema(3, "A world position [x, y, z] in metres.") }
                })),
                &["session", "points"],
            )),
            ToolDesc::new(
                "terrain_tile_info",
                "Describe one tile",
                "Describes the tile of a leaf cell, given as level/x/y/slab or by a position in it: its source layers and whether it is stale, and when resident its resolution, layers, holes, height range and step, payload bytes and revision.",
                Permission::WorldRead,
            )
            .example("The tile at a position", json!({ "session": "s1", "pos": [10, 0, 10] }))
            .input(object(
                with(json!({
                    "cell": { "type": "string", "description": "A leaf cell as level/x/y/slab." },
                    "pos": vec_schema(3, "A world position [x, y, z] in the cell.")
                })),
                &["session"],
            )),
            ToolDesc::new(
                "terrain_stroke",
                "Apply a brush stroke",
                "Applies a brush stroke to the source tiles as one undoable edit: raise or lower (strength in metres a dab), smooth, flatten to height_m, paint a layer, cut holes or fill them, or erode (strength 0 to 1). Erode weathers the stroke's footprint once, as terrain_erode does a rectangle, each point weighed by its strongest dab. The brush dabs at each sample in turn; a dab weighs 1 inside radius_m x (1 - falloff) and falls to 0 at radius_m, times strength and the sample's pressure. A paint that would put a ninth layer in a tile is refused. Then cooks the stale region again unless recook is false.",
                Permission::WorldWrite,
            )
            .example("Raise a hill", json!({ "session": "s1", "op": "raise", "samples": [[64, 64]], "radius_m": 20, "strength": 5 }))
            .example("Paint meadow along a line", json!({ "session": "s1", "op": "paint", "layer": 2, "samples": [[20, 20, 1.0], [40, 20, 0.5]], "radius_m": 8, "strength": 1 }))
            .example("Rain on a slope", json!({ "session": "s1", "op": "erode", "erosion": "hydraulic", "iterations": 64, "samples": [[40, 40], [60, 50]], "radius_m": 16, "strength": 1 }))
            .input(object(
                with(json!({
                    "op": { "enum": ["raise", "lower", "smooth", "flatten", "paint", "hole", "fill", "erode"] },
                    "samples": { "type": "array", "minItems": 1, "maxItems": crate::MAX_STROKE_SAMPLES, "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 3, "description": "A dab [x, z] or [x, z, pressure 0 to 1] in world metres." } },
                    "radius_m": { "type": "number", "exclusiveMinimum": 0, "maximum": crate::MAX_BRUSH_RADIUS_M },
                    "falloff": { "type": "number", "minimum": 0, "maximum": 1, "description": "0 is a hard edge, 1 falls off from the centre. Default 0.5." },
                    "strength": { "type": "number", "minimum": 0, "maximum": crate::MAX_RAISE_PER_DAB_M },
                    "height_m": { "type": "number", "description": "The height flatten moves the ground towards." },
                    "layer": { "type": "integer", "minimum": 0, "description": "The layer paint paints, from terrain_info." },
                    "erosion": erosion_kind(),
                    "iterations": iterations(),
                    "talus_slope": talus_slope(),
                    "rain_m_per_s": rain(),
                    "recook": recook_arg()
                })),
                &["session", "op", "samples", "radius_m", "strength"],
            )),
            ToolDesc::new(
                "terrain_spline_place",
                "Place a road, river, path or rail spline",
                "Adds a spline, or replaces the one with its id, as one undoable edit. A road flattens the ground to its banked surface and paints surface_layer under it and shoulder_layer beside it; a path only paints. Control points carry their own heights: read them with terrain_sample. Then cooks the stale region again unless recook is false.",
                Permission::WorldWrite,
            )
            .example("A track across the forest", json!({ "session": "s1", "spline": { "id": 7, "kind": "road", "points": [{ "pos": [20, 70, 30], "width_m": 5 }, { "pos": [120, 72, 90], "width_m": 5 }, { "pos": [220, 70, 120], "width_m": 5 }], "surface_layer": 3 } }))
            .input(object(
                with(json!({
                    "spline": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "integer", "minimum": 0 },
                            "kind": { "enum": ["road", "river", "path", "rail"] },
                            "points": { "type": "array", "minItems": 2, "maxItems": euc_terrain::MAX_SPLINE_POINTS, "items": {
                                "type": "object",
                                "properties": {
                                    "pos": vec_schema(3, "A control point [x, y, z] in world metres."),
                                    "width_m": { "type": "number", "exclusiveMinimum": 0 },
                                    "bank_rad": { "type": "number" }
                                },
                                "required": ["pos", "width_m"],
                                "additionalProperties": false
                            } },
                            "surface_layer": { "type": "integer", "minimum": 0 },
                            "shoulder_layer": { "type": ["integer", "null"], "minimum": 0 },
                            "flatten_falloff_m": { "type": "number", "minimum": 0, "description": "Default 4." },
                            "priority": { "type": "integer", "description": "The greater wins where splines overlap. Default 0." },
                            "lift_m": { "type": "number", "description": "Metres the road mesh sits above the ground. Default 0." },
                            "lanes": { "type": "array", "items": {
                                "type": "object",
                                "properties": {
                                    "offset_m": { "type": "number" },
                                    "width_m": { "type": "number" },
                                    "direction": { "enum": ["forward", "backward", "both"] },
                                    "speed_limit_mps": { "type": "number" },
                                    "kind": { "enum": ["car", "bus", "bike", "tram", "rail", "sidewalk", "parking"] }
                                },
                                "required": ["offset_m", "width_m"],
                                "additionalProperties": false
                            } }
                        },
                        "required": ["id", "points", "surface_layer"],
                        "additionalProperties": false
                    },
                    "recook": recook_arg()
                })),
                &["session", "spline"],
            )),
            ToolDesc::new(
                "terrain_spline_remove",
                "Remove a spline",
                "Removes the spline with an id as one undoable edit; the ground under it comes back as authored. Then cooks the stale region again unless recook is false.",
                Permission::WorldWrite,
            )
            .example("Remove the forest road", json!({ "session": "s1", "id": 1 }))
            .input(object(
                with(json!({ "id": { "type": "integer", "minimum": 0 }, "recook": recook_arg() })),
                &["session", "id"],
            )),
            ToolDesc::new(
                "terrain_foliage_place",
                "Place foliage by hand",
                "Adds hand placements of persistent foliage types as one undoable edit. A placement is kept as given and never thinned; scattered instances near it make room. Then cooks the stale foliage again unless recook is false.",
                Permission::WorldWrite,
            )
            .example("A tree on a hill", json!({ "session": "s1", "placements": [{ "type": 1, "pos": [64, 80, 64], "yaw_deg": 30, "scale": 1.5 }] }))
            .input(object(
                with(json!({
                    "placements": { "type": "array", "minItems": 1, "maxItems": crate::MAX_EDIT_PLACEMENTS, "items": {
                        "type": "object",
                        "properties": {
                            "type": { "type": "integer", "minimum": 0, "description": "A foliage type index from terrain_info." },
                            "pos": vec_schema(3, "World position [x, y, z] in metres."),
                            "yaw_deg": { "type": "number" },
                            "scale": { "type": "number", "minimum": 0.0625, "maximum": 15.9, "description": "Default 1." }
                        },
                        "required": ["type", "pos"],
                        "additionalProperties": false
                    } },
                    "recook": recook_arg()
                })),
                &["session", "placements"],
            )),
            ToolDesc::new(
                "terrain_foliage_erase",
                "Erase foliage from a rectangle",
                "Removes the hand placements inside a rectangle on the ground and keeps scattered foliage out of it, as one undoable edit. Then cooks the stale foliage again unless recook is false.",
                Permission::WorldWrite,
            )
            .example("Clear a 20 m square", json!({ "session": "s1", "min": [100, 100], "max": [120, 120] }))
            .input(object(
                with(json!({ "min": min(), "max": max(), "recook": recook_arg() })),
                &["session", "min", "max"],
            )),
            ToolDesc::new(
                "terrain_erode",
                "Weather a rectangle of ground",
                "Erodes the source tiles over a rectangle as one undoable edit: thermal (ground steeper than talus_slope, rise over run, slides until it holds) or hydraulic (rain runs downhill, picks up soil where it runs fast and drops it where it slows). Nothing crosses the rectangle's edge, so material is kept and nothing outside it moves. Each sample moves strength of the way from where it was to where the erosion took it. At most 1,025 x 1,025 lattice points. Then cooks the stale region again unless recook is false.",
                Permission::WorldWrite,
            )
            .example("Let a hillside settle", json!({ "session": "s1", "min": [0, 0], "max": [64, 64], "erosion": "thermal", "talus_slope": 0.6, "iterations": 64 }))
            .example("Light rain over a cell", json!({ "session": "s1", "min": [0, 0], "max": [128, 128], "erosion": "hydraulic", "rain_m_per_s": 0.005, "strength": 0.5 }))
            .input(object(
                with(json!({
                    "min": min(),
                    "max": max(),
                    "erosion": erosion_kind(),
                    "iterations": iterations(),
                    "talus_slope": talus_slope(),
                    "rain_m_per_s": rain(),
                    "strength": { "type": "number", "minimum": 0, "maximum": 1, "description": "Default 1." },
                    "recook": recook_arg()
                })),
                &["session", "min", "max"],
            )),
            ToolDesc::new(
                "terrain_foliage_preview",
                "Preview a scatter rule change",
                "Shows the persistent foliage a change to the scatter rules would give in a rectangle (at most 16 leaf cells), against what the rules give now, without changing anything: add a rule, replace rule index with a rule, or remove rule index. Both sides are the cook's own lists from the session's cooked ground, so other rules' instances that make or lose room show too. Returns the counts by type before and after, each instance in the rectangle (at most 4,096) as kept, added or removed, and with lines the debug lines: + added, x removed, a tick kept. Rule indices and fields are terrain_info's.",
                Permission::WorldRead,
            )
            .example("Thin birches near the road", json!({ "session": "s1", "min": [64, 64], "max": [192, 192], "change": "add", "rule": { "type": 1, "density": 0.01, "seed": 7, "spline": { "kind": "road", "curve": [[0, 1], [20, 0]] } } }))
            .input(object(
                with(json!({
                    "min": min(),
                    "max": max(),
                    "change": { "enum": ["add", "replace", "remove"] },
                    "index": { "type": "integer", "minimum": 0, "description": "The rule replaced or removed." },
                    "rule": {
                        "type": "object",
                        "description": "The rule added or put in: a density times every curve's factor. A curve is [[x, y], ...] with x ascending and y 0 to 1, at most 16 points.",
                        "properties": {
                            "type": { "type": "integer", "minimum": 0, "description": "A foliage type index." },
                            "density": { "type": "number", "minimum": 0, "description": "Instances per m² where every factor is 1, before spacing thins them." },
                            "seed": { "type": "integer", "minimum": 0, "description": "The rule's own random stream; two rules of one type need different seeds." },
                            "slope_deg": { "type": "array", "description": "Factor by slope in degrees." },
                            "altitude_m": { "type": "array", "description": "Factor by height in metres." },
                            "layers": { "type": "array", "items": { "type": "object", "properties": { "layer": { "type": "integer", "minimum": 0 }, "curve": { "type": "array" } }, "required": ["layer", "curve"], "additionalProperties": false }, "description": "Factor by layer weight: the greatest over the list." },
                            "spline": { "type": "object", "properties": { "kind": { "enum": ["road", "river", "path", "rail"] }, "curve": { "type": "array" } }, "required": ["kind", "curve"], "additionalProperties": false, "description": "Factor by distance in metres to the nearest spline edge of a kind." },
                            "noise": { "type": "object", "properties": { "seed": { "type": "integer", "minimum": 0 }, "scale_m": { "type": "number" }, "curve": { "type": "array" } }, "required": ["scale_m", "curve"], "additionalProperties": false }
                        },
                        "required": ["type", "density", "seed"],
                        "additionalProperties": false
                    },
                    "lines": { "type": "boolean", "description": "Return the debug lines too. Default false." }
                })),
                &["session", "min", "max", "change"],
            )),
            ToolDesc::new(
                "terrain_undo",
                "Undo the newest edit",
                "Undoes the newest edit, putting back exactly what it changed, and moves it to the redo list. Then cooks the stale region again unless recook is false. Fails when there is nothing to undo.",
                Permission::WorldWrite,
            )
            .example("Undo", json!({ "session": "s1" }))
            .input(object(with(json!({ "recook": recook_arg() })), &["session"])),
            ToolDesc::new(
                "terrain_redo",
                "Redo the edit undone last",
                "Applies again the edit undone last. A new edit clears the redo list. Then cooks the stale region again unless recook is false. Fails when there is nothing to redo.",
                Permission::WorldWrite,
            )
            .example("Redo", json!({ "session": "s1" }))
            .input(object(with(json!({ "recook": recook_arg() })), &["session"])),
            ToolDesc::new(
                "terrain_history",
                "List the edits",
                "Lists the edits that can be undone, oldest first, and those that can be redone, next first, each with its number, kind and a summary, and the size of the history as an edit log.",
                Permission::WorldRead,
            )
            .example("The history of s1", json!({ "session": "s1" }))
            .input(object(session(), &["session"])),
            ToolDesc::new(
                "terrain_recook",
                "Cook the stale region again",
                "Cooks again the tiles and foliage lists the edits made stale (or every one with all), into the session's Terrain and FoliageInstances. Returns the cells cooked and the new revision.",
                Permission::WorldWrite,
            )
            .example("Cook what is stale", json!({ "session": "s1" }))
            .input(object(
                with(json!({ "all": { "type": "boolean", "description": "Cook every tile and foliage list. Default false." } })),
                &["session"],
            )),
            ToolDesc::new(
                "terrain_debug_view",
                "Read a debug view as numbers",
                "Reads a debug view on a grid of points over a rectangle (at most 4,096 points): height (m), slope (degrees), layer (the dominant layer's id), weight (one layer's weight, 0 to 1), surface (the dominant layer's surface type), holes (1 or 0), or density (persistent foliage instances per m², of one type or all). Values run row by row along Z, each point a square's centre; null where no tile is resident. Returns the grid, the values and their min, max and mean.",
                Permission::WorldRead,
            )
            .example("Heights every 8 m", json!({ "session": "s1", "view": "height", "min": [0, 0], "max": [256, 256], "spacing_m": 8 }))
            .example("Tree density", json!({ "session": "s1", "view": "density", "type": 0, "min": [0, 0], "max": [128, 128], "spacing_m": 16 }))
            .input(object(
                with(json!({
                    "view": { "enum": ["height", "slope", "layer", "weight", "surface", "holes", "density"] },
                    "min": min(),
                    "max": max(),
                    "spacing_m": { "type": "number", "minimum": 0.25, "maximum": 1024, "description": "Default 4." },
                    "layer": { "type": "integer", "minimum": 0, "description": "The layer of the weight view." },
                    "type": { "type": "integer", "minimum": 0, "description": "Only this foliage type in the density view." }
                })),
                &["session", "view", "min", "max"],
            )),
            ToolDesc::new(
                "terrain_debug_lines",
                "Read the debug lines",
                "Draws the debug lines over a rectangle, as a studio overlay would: each resident tile's outline along its surface, a cross over each hole, and each spline's centre line and edges. Lines are [ax, ay, az, bx, by, bz] in metres from origin (the rectangle's near corner at height 0).",
                Permission::WorldRead,
            )
            .example("Lines over one cell", json!({ "session": "s1", "min": [0, 0], "max": [128, 128], "limit": 500 }))
            .input(object(
                with(json!({
                    "min": min(),
                    "max": max(),
                    "tiles": { "type": "boolean", "description": "Tile outlines. Default true." },
                    "holes": { "type": "boolean", "description": "Hole crosses. Default true." },
                    "splines": { "type": "boolean", "description": "Spline lines. Default true." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LINES, "description": "Most lines returned. Default 2000." }
                })),
                &["session", "min", "max"],
            )),
        ];
        if self.capture.is_some() {
            let point = |what: &str| vec_schema(3, what);
            tools.push(
                ToolDesc::new(
                    "terrain_capture_debug_view",
                    "Draw a debug view as a picture",
                    "Draws the session's cooked terrain offscreen from a camera, with a debug view in place of the ground's colour, and returns it as a PNG: lod (each patch in the colour of its level of detail, around the eye) or weights (the weights of each tile's first three layer slots as red, green and blue). Only the ground is drawn, unlit; black where there is none. Needs a GPU adapter on the host. Returns the view, the camera and the size, with the picture as an image.",
                    Permission::Capture,
                )
                .example("The levels of detail over the forest", json!({ "session": "s1", "view": "lod", "eye": [128, 250, -60], "target": [128, 70, 128] }))
                .example("Layer weights from straight above", json!({ "session": "s1", "view": "weights", "eye": [128, 400, 127], "target": [128, 70, 128], "width": 256, "height": 256 }))
                .input(object(
                    with(json!({
                        "view": { "enum": ["lod", "weights"] },
                        "eye": point("Where the camera is [x, y, z], in world metres."),
                        "target": point("The point it looks at [x, y, z], in world metres."),
                        "fov_deg": { "type": "number", "minimum": 5, "maximum": 120, "description": "Vertical field of view in degrees. Default 60." },
                        "width": { "type": "integer", "minimum": 16, "maximum": 1024, "description": "Pixels. Default 512." },
                        "height": { "type": "integer", "minimum": 16, "maximum": 1024, "description": "Pixels. Default 512." }
                    })),
                    &["session", "view", "eye", "target"],
                )),
            );
        }
        tools
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let id = args.required_str("session")?.to_string();
        if tool == "terrain_capture_debug_view" {
            return self.capture_debug_view(&id, args);
        }
        let value = self.sessions.with_session(&id, |session| {
            let world = world_of(session)?;
            match tool {
                "terrain_setup" => setup(world, &id, args),
                "terrain_info" => info(world, &id),
                "terrain_sample" => sample(world, &id, args),
                "terrain_tile_info" => tile_info(world, &id, args),
                "terrain_stroke" => stroke(world, &id, args),
                "terrain_spline_place" => {
                    let spline = parse_spline(args.get("spline"))?;
                    edit(world, &id, args, TerrainEdit::PlaceSpline(spline))
                }
                "terrain_spline_remove" => {
                    let spline = args
                        .u64("id")
                        .and_then(|v| u32::try_from(v).ok())
                        .ok_or_else(|| ToolError::invalid("/id", "expected a spline id"))?;
                    edit(world, &id, args, TerrainEdit::RemoveSpline { id: spline })
                }
                "terrain_foliage_place" => place_foliage(world, &id, args),
                "terrain_erode" => {
                    let (min, max) = rect(args)?;
                    let strength = match args_object(args).get("strength") {
                        None => 1.0,
                        Some(v) => v
                            .as_f64()
                            .ok_or_else(|| ToolError::invalid("/strength", "expected 0 to 1"))?,
                    };
                    let region = ErodeRegion {
                        min,
                        max,
                        erosion: erosion(args)?,
                        strength: strength as f32,
                    };
                    edit(world, &id, args, TerrainEdit::Erode(region))
                }
                "terrain_foliage_erase" => {
                    let (min, max) = rect(args)?;
                    edit(
                        world,
                        &id,
                        args,
                        TerrainEdit::EraseFoliage(ScatterExclusion { min, max }),
                    )
                }
                "terrain_undo" => {
                    let session = world
                        .resource_mut::<SessionTerrain>()
                        .ok_or_else(|| no_terrain(&id))?;
                    let receipt = session
                        .document
                        .undo()
                        .ok_or_else(|| ToolError::failed("there is nothing to undo"))?;
                    finish(world, args, &receipt)
                }
                "terrain_redo" => {
                    let session = world
                        .resource_mut::<SessionTerrain>()
                        .ok_or_else(|| no_terrain(&id))?;
                    let receipt = session
                        .document
                        .redo()
                        .map_err(cook_error)?
                        .ok_or_else(|| ToolError::failed("there is nothing to redo"))?;
                    finish(world, args, &receipt)
                }
                "terrain_history" => history(world, &id),
                "terrain_recook" => {
                    let session = world
                        .resource_mut::<SessionTerrain>()
                        .ok_or_else(|| no_terrain(&id))?;
                    if args.bool("all").unwrap_or(false) {
                        session.document.mark_all_stale();
                    }
                    let report = recook(world)?;
                    Ok(report_json(&report, world))
                }
                "terrain_debug_view" => debug_view(world, &id, args),
                "terrain_debug_lines" => debug_lines(world, &id, args),
                "terrain_foliage_preview" => foliage_preview(world, &id, args),
                _ => Err(ToolError::not_found(
                    format!("tool `{tool}`"),
                    "surface_describe lists the terrain_* tools.",
                )),
            }
        })?;
        Ok(ToolOutput::new(value))
    }
}
