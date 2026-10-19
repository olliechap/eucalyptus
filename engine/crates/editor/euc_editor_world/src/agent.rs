//! The world editor's agent tools, as editor commands: `world_editor.find`, `.place`,
//! `.transform`, `.align`, `.capture`, `.measure` and `.validate`.
//!
//! Registered with the shell's dispatcher ([`register`]), the shell's
//! [`EditorSurface`](euc_editor_core::EditorSurface) serves each one as a tool
//! (`editor_cmd_world_editor_find` and so on), and the studio's palette lists them too, so an
//! agent and a person reach the same result. Each command reads the open level through the
//! [`LEVEL_INDEX`] asset, plans with the same functions the studio's tools use, and changes the
//! level through one [`WorldEdit`]: one transaction, one undo step, staged for review when an
//! agent asks or the project requires it.
//!
//! Reads need `world.read`; `capture` needs `capture`; the rest need `editor.drive`. Region
//! loading, terrain, foliage, splines and procgen arrive with the v2 world editor.

use std::collections::{BTreeMap, BTreeSet};

use euc_agent_surface::Permission;
use euc_editor_core::{
    CommandCtx, CommandDispatcher, CommandError, CommandInfo, CommandSpec, EditorCommand,
    EditorError, TxTarget, Undo,
};
use serde_json::{json, Value as Json};

use crate::actor::{guid_text, parse_guid};
use crate::camera::Camera;
use crate::component::{Collider, Light, LightKind, StaticMesh, COLLIDER, LIGHT, STATIC_MESH};
use crate::document::{WorldDocument, LEVEL_INDEX};
use crate::edit::{self, WorldEdit};
use crate::math::{Quatd, Ray, Vec3d, Xform};
use crate::outliner::OutlinerFilter;
use crate::physics::{LevelPhysics, QueryOptions};
use crate::placement::{self, Anchor, Source};
use crate::viewport::{LevelViewport, LightingPreview, ViewMode, ViewportOptions};

/// Registers every `world_editor.*` command.
pub fn register(dispatcher: &mut CommandDispatcher) -> Result<(), EditorError> {
    dispatcher.register::<Find>()?;
    dispatcher.register::<Place>()?;
    dispatcher.register::<Transform>()?;
    dispatcher.register::<Align>()?;
    dispatcher.register::<Capture>()?;
    dispatcher.register::<Measure>()?;
    dispatcher.register::<Validate>()?;
    Ok(())
}

/// The ids, in the order [`register`] adds them.
pub const COMMANDS: [&str; 7] = [
    Find::ID,
    Place::ID,
    Transform::ID,
    Align::ID,
    Capture::ID,
    Measure::ID,
    Validate::ID,
];

fn bad(reason: impl Into<String>) -> CommandError {
    CommandError::new(reason)
}

/// The open level, rebuilt from its index.
fn level(ctx: &CommandCtx<'_>) -> Result<WorldDocument, CommandError> {
    let value = ctx.read(&TxTarget::asset(LEVEL_INDEX))?;
    WorldDocument::from_index(&value).map_err(|e| bad(format!("no level is open: {e}")))
}

fn guid(json: &Json) -> Result<u64, CommandError> {
    json.as_str()
        .and_then(parse_guid)
        .ok_or_else(|| bad(format!("{json} is not a GUID (16 hex digits)")))
}

fn guids(args: &Json, key: &str) -> Result<Vec<u64>, CommandError> {
    let list = args
        .get(key)
        .and_then(Json::as_array)
        .ok_or_else(|| bad(format!("`{key}` must be a list of GUIDs")))?;
    let out = list.iter().map(guid).collect::<Result<Vec<u64>, _>>()?;
    if out.is_empty() {
        return Err(bad(format!("`{key}` is empty")));
    }
    Ok(out)
}

fn vec3(json: &Json, what: &str) -> Result<[f64; 3], CommandError> {
    let items = json
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or_else(|| bad(format!("`{what}` must be three numbers")))?;
    let mut out = [0.0; 3];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = item
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad(format!("`{what}` must be three numbers")))?;
    }
    Ok(out)
}

fn optional_vec3(args: &Json, key: &str) -> Result<Option<[f64; 3]>, CommandError> {
    args.get(key).map(|v| vec3(v, key)).transpose()
}

/// Every target exists in the level.
fn check_targets(doc: &WorldDocument, targets: &[u64]) -> Result<(), CommandError> {
    match targets.iter().find(|g| doc.actor(**g).is_none()) {
        Some(missing) => Err(bad(format!(
            "no actor {} in the open level; world_editor.find lists them",
            guid_text(*missing)
        ))),
        None => Ok(()),
    }
}

/// Runs a planned edit as this command's one transaction.
fn commit(
    ctx: &mut CommandCtx<'_>,
    mut planned: WorldEdit,
    label: &str,
) -> Result<Undo, CommandError> {
    if planned.is_empty() {
        return Err(bad("nothing would change"));
    }
    planned.label = label.to_string();
    planned.execute(ctx)
}

/// World-space bounds: the actor's local bounds through its world transform.
fn world_bounds(doc: &WorldDocument, guid: u64) -> Option<([f64; 3], [f64; 3])> {
    let (lo, hi) = crate::overlay::local_bounds(doc, guid, None)?;
    let world = doc.world_xform(guid);
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for i in 0..8 {
        let corner = Vec3d::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        let p = world.transform_point(corner).to_array();
        for axis in 0..3 {
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    Some((min, max))
}

/// How far below its origin an actor's bottom is, in world metres.
fn bottom(doc: &WorldDocument, guid: u64) -> f64 {
    crate::overlay::local_bounds(doc, guid, None)
        .map_or(0.0, |(lo, _)| -lo.y * doc.world_xform(guid).scale.y)
}

/// The query world without `skip` and their children.
fn physics_without(doc: &WorldDocument, skip: &[u64]) -> Result<LevelPhysics, CommandError> {
    let mut options = QueryOptions::default();
    for g in skip {
        options.skip.insert(*g);
        options.skip.extend(doc.descendants(*g));
    }
    LevelPhysics::build(doc, &options).map_err(|e| bad(e.to_string()))
}

/// `world_editor.find`: actors matching an outliner search.
#[derive(Clone, Debug)]
pub struct Find {
    query: String,
    limit: usize,
    components: bool,
}

impl CommandSpec for Find {
    const ID: &'static str = "world_editor.find";

    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Find actors", "Actors in the open level that match an outliner search: words, and name:, type:, tag: and cell: keys. Each comes with its GUID, name, type, cell, folder, world position and world bounds.")
            .args(json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Outliner search, such as `type:light tag:night lamp`. Empty finds every actor."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 10000},
                    "components": {"type": "boolean", "description": "Also return each actor's components by type, such as its Light, in the form world.edit sets them."}
                },
                "additionalProperties": false
            }))
            .permission(Permission::WorldRead)
            .undo(Undo::ReadOnly)
    }

    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            query: args
                .get("query")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
            limit: args
                .get("limit")
                .and_then(Json::as_u64)
                .unwrap_or(100)
                .clamp(1, 10_000) as usize,
            components: args
                .get("components")
                .and_then(Json::as_bool)
                .unwrap_or(false),
        })
    }
}

impl EditorCommand for Find {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn label(&self) -> String {
        "Find actors".into()
    }

    fn required_permission(&self) -> Permission {
        Permission::WorldRead
    }

    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let doc = level(ctx)?;
        let filter = OutlinerFilter::parse(&self.query);
        let mut found = Vec::new();
        let mut matches = 0usize;
        for actor in doc.actors() {
            let cell = doc.cell_of(actor.guid).folder();
            if !filter.is_empty() && !filter.matches(actor, &cell) {
                continue;
            }
            matches += 1;
            if found.len() >= self.limit {
                continue;
            }
            let bounds =
                world_bounds(&doc, actor.guid).map(|(min, max)| json!({"min": min, "max": max}));
            let mut item = json!({
                "guid": guid_text(actor.guid),
                "name": actor.name,
                "type": actor.type_name(),
                "cell": cell,
                "folder": actor.folder,
                "parent": actor.parent.map(guid_text),
                "prefab": actor.prefab.as_ref().map(|l| l.path.clone()),
                "position": doc.world_xform(actor.guid).position.to_array(),
                "bounds": bounds,
            });
            if self.components {
                item["components"] = edit::actor_to_json(actor)["components"].take();
            }
            found.push(item);
        }
        ctx.set_result(json!({"matches": matches, "actors": found}));
        Ok(Undo::ReadOnly)
    }
}

/// `world_editor.place`: new actors from an asset, at given transforms.
#[derive(Clone, Debug)]
pub struct Place {
    asset: String,
    transforms: Vec<Xform>,
    on_surface: bool,
    align_to_normal: bool,
    parent: Option<u64>,
}

fn xform_arg(json: &Json) -> Result<Xform, CommandError> {
    let position = vec3(
        json.get("position")
            .ok_or_else(|| bad("each transform needs a `position`"))?,
        "position",
    )?;
    let rotation = optional_vec3(json, "rotation")?.unwrap_or([0.0; 3]);
    let scale = optional_vec3(json, "scale")?.unwrap_or([1.0; 3]);
    Ok(Xform {
        position: Vec3d::from_array(position),
        rotation: Quatd::from_euler_deg(rotation),
        scale: Vec3d::from_array(scale),
    })
}

impl CommandSpec for Place {
    const ID: &'static str = "world_editor.place";

    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Place actors", "Places actors from an asset at world transforms, in one undo step, and selects them. `asset` is a mesh path (.gltf or .glb), a prefab path (.prefab.ron), box, sphere, cylinder, capsule, plane, point_light, spot_light, sun or marker:<kind>. Mode `surface` drops each onto what is below its position.")
            .args(json!({
                "type": "object",
                "properties": {
                    "asset": {"type": "string"},
                    "transforms": {"type": "array", "minItems": 1, "maxItems": 10000, "items": {"type": "object", "properties": {
                        "position": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                        "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Degrees about X, Y and Z."},
                        "scale": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}
                    }, "required": ["position"]}},
                    "mode": {"type": "string", "enum": ["as_given", "surface"]},
                    "align_to_normal": {"type": "boolean"},
                    "parent": {"type": "string"}
                },
                "required": ["asset", "transforms"],
                "additionalProperties": false
            }))
    }

    fn from_args(args: &Json) -> Result<Self, CommandError> {
        let asset = args
            .get("asset")
            .and_then(Json::as_str)
            .ok_or_else(|| bad("`asset` is required"))?
            .to_string();
        let transforms = args
            .get("transforms")
            .and_then(Json::as_array)
            .ok_or_else(|| bad("`transforms` must be a list"))?
            .iter()
            .map(xform_arg)
            .collect::<Result<Vec<_>, _>>()?;
        if transforms.is_empty() || transforms.len() > 10_000 {
            return Err(bad("place 1 to 10000 actors at a time"));
        }
        let on_surface = match args.get("mode").and_then(Json::as_str) {
            None | Some("as_given") => false,
            Some("surface") => true,
            Some(other) => return Err(bad(format!("mode `{other}` is not as_given or surface"))),
        };
        Ok(Self {
            asset,
            transforms,
            on_surface,
            align_to_normal: args
                .get("align_to_normal")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            parent: args.get("parent").map(guid).transpose()?,
        })
    }
}

impl EditorCommand for Place {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn label(&self) -> String {
        format!("Place {}", self.asset)
    }

    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let doc = level(ctx)?;
        let source = Source::parse(&self.asset).ok_or_else(|| {
            bad(format!(
                "`{}` is not a mesh, prefab, primitive, light or marker",
                self.asset
            ))
        })?;
        if let Source::Mesh(path) | Source::Prefab(path) = &source {
            if !doc.root.join(path).is_file()
                && ctx.read(&TxTarget::asset(path.as_str()))? == euc_reflect::Value::Unit
            {
                return Err(bad(format!("{path} is not in the project")));
            }
        }
        if let Some(parent) = self.parent {
            check_targets(&doc, &[parent])?;
        }
        let physics = if self.on_surface {
            Some(physics_without(&doc, &[])?)
        } else {
            None
        };
        let lift = source.lift(&doc);
        let parent_world = self.parent.map_or(Xform::IDENTITY, |p| doc.world_xform(p));
        let mut planned = WorldEdit::new(self.label());
        for at in &self.transforms {
            let mut world = *at;
            if let Some(physics) = &physics {
                let from = at.position + Vec3d::new(0.0, 0.01, 0.0);
                let hit = physics
                    .raycast(&Ray::new(from, Vec3d::new(0.0, -1.0, 0.0)), 1.0e5)
                    .ok_or_else(|| {
                        bad(format!(
                            "nothing is below {:?} to rest on",
                            at.position.to_array()
                        ))
                    })?;
                let yaw = at.rotation.to_euler_deg()[1];
                let rest =
                    placement::rest_on(hit.position, hit.normal, lift, self.align_to_normal, yaw);
                world.position = rest.position;
                world.rotation = rest.rotation;
            }
            let mut one =
                placement::place_at(&doc, &source, &world).map_err(|e| bad(e.to_string()))?;
            if let Some(parent) = self.parent {
                for actor in one.spawn.iter_mut().filter(|a| a.parent.is_none()) {
                    actor.parent = Some(parent);
                    let local = parent_world.relative(&actor.local_xform());
                    actor.components.insert(
                        crate::component::TRANSFORM.into(),
                        crate::component::Transform::from_xform(&local, None).to_value(),
                    );
                }
            }
            planned.spawn.append(&mut one.spawn);
        }
        let placed: Vec<u64> = planned
            .spawn
            .iter()
            .filter(|a| a.member.is_none())
            .map(|a| a.guid)
            .collect();
        planned.select = Some(placed.clone());
        let undo = commit(ctx, planned, &self.label())?;
        ctx.set_result(
            json!({"entities": placed.iter().map(|g| guid_text(*g)).collect::<Vec<_>>()}),
        );
        Ok(undo)
    }
}

/// A relative move: position, rotation (degrees) and scale factors, each optional.
type Delta = (Option<[f64; 3]>, Option<[f64; 3]>, Option<[f64; 3]>);

/// `world_editor.transform`: moves, turns and scales actors.
#[derive(Clone, Debug)]
pub struct Transform {
    targets: Vec<u64>,
    position: Option<[f64; 3]>,
    rotation: Option<[f64; 3]>,
    scale: Option<[f64; 3]>,
    delta: Option<Delta>,
    local: bool,
    snap: Option<f64>,
}

impl CommandSpec for Transform {
    const ID: &'static str = "world_editor.transform";

    fn info() -> CommandInfo {
        let v3 =
            json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
        CommandInfo::new(Self::ID, "Transform actors", "Sets world position, rotation (degrees) or scale, or moves by a `delta` in world or the actor's own (`local`) axes, in one undo step. `snap` rounds positions to a grid in metres. A child moves with its parent, so naming both moves the child once.")
            .args(json!({
                "type": "object",
                "properties": {
                    "targets": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                    "position": v3, "rotation": v3, "scale": v3,
                    "delta": {"type": "object", "properties": {"position": v3, "rotation": v3, "scale": v3}, "additionalProperties": false},
                    "space": {"type": "string", "enum": ["world", "local"]},
                    "snap": {"type": "number", "exclusiveMinimum": 0}
                },
                "required": ["targets"],
                "additionalProperties": false
            }))
    }

    fn from_args(args: &Json) -> Result<Self, CommandError> {
        let delta = match args.get("delta") {
            Some(d) => Some((
                optional_vec3(d, "position")?,
                optional_vec3(d, "rotation")?,
                optional_vec3(d, "scale")?,
            )),
            None => None,
        };
        let out = Self {
            targets: guids(args, "targets")?,
            position: optional_vec3(args, "position")?,
            rotation: optional_vec3(args, "rotation")?,
            scale: optional_vec3(args, "scale")?,
            delta,
            local: match args.get("space").and_then(Json::as_str) {
                None | Some("world") => false,
                Some("local") => true,
                Some(other) => return Err(bad(format!("space `{other}` is not world or local"))),
            },
            snap: args.get("snap").and_then(Json::as_f64).filter(|s| *s > 0.0),
        };
        if out.position.is_none()
            && out.rotation.is_none()
            && out.scale.is_none()
            && out.delta.is_none()
        {
            return Err(bad("give position, rotation, scale or delta"));
        }
        Ok(out)
    }
}

impl EditorCommand for Transform {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn label(&self) -> String {
        format!("Transform {} actors", self.targets.len())
    }

    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let doc = level(ctx)?;
        check_targets(&doc, &self.targets)?;
        let mut items = Vec::new();
        for g in edit::roots_of(&doc, &self.targets) {
            let mut world = doc.world_xform(g);
            if let Some(p) = self.position {
                world.position = Vec3d::from_array(p);
            }
            if let Some(r) = self.rotation {
                world.rotation = Quatd::from_euler_deg(r);
            }
            if let Some(s) = self.scale {
                world.scale = Vec3d::from_array(s);
            }
            if let Some((dp, dr, ds)) = self.delta {
                if let Some(dp) = dp {
                    let d = Vec3d::from_array(dp);
                    world.position += if self.local {
                        world.rotation.rotate(d)
                    } else {
                        d
                    };
                }
                if let Some(dr) = dr {
                    let q = Quatd::from_euler_deg(dr);
                    world.rotation = if self.local {
                        world.rotation * q
                    } else {
                        q * world.rotation
                    };
                }
                if let Some(ds) = ds {
                    world.scale = Vec3d::new(
                        world.scale.x * ds[0],
                        world.scale.y * ds[1],
                        world.scale.z * ds[2],
                    );
                }
            }
            if let Some(step) = self.snap {
                let p = world.position.to_array().map(|v| (v / step).round() * step);
                world.position = Vec3d::from_array(p);
            }
            items.push((g, world));
        }
        let planned = edit::set_world_transforms(&doc, &self.label(), &items);
        let undo = commit(ctx, planned, &self.label())?;
        ctx.set_result(
            json!({"moved": items.iter().map(|(g, _)| guid_text(*g)).collect::<Vec<_>>()}),
        );
        Ok(undo)
    }
}

/// `world_editor.align`: drop to floor, line up, space out, or turn to the surface.
#[derive(Clone, Debug)]
pub struct Align {
    targets: Vec<u64>,
    op: String,
    axis: usize,
    anchor: Anchor,
}

impl CommandSpec for Align {
    const ID: &'static str = "world_editor.align";

    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Align actors", "One undo step. `drop_to_floor` moves each straight down onto what is below it; `align` lines their origins up on `axis` at the `anchor` (min, centre, max or first); `distribute` spaces them evenly between the outermost two on `axis`; `align_normal` turns each so its up follows the surface below, keeping its heading.")
            .args(json!({
                "type": "object",
                "properties": {
                    "targets": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                    "op": {"type": "string", "enum": ["drop_to_floor", "align", "distribute", "align_normal"]},
                    "axis": {"type": "string", "enum": ["x", "y", "z"]},
                    "anchor": {"type": "string", "enum": ["min", "centre", "max", "first"]}
                },
                "required": ["targets", "op"],
                "additionalProperties": false
            }))
    }

    fn from_args(args: &Json) -> Result<Self, CommandError> {
        let op = args
            .get("op")
            .and_then(Json::as_str)
            .ok_or_else(|| bad("`op` is required"))?
            .to_string();
        if !["drop_to_floor", "align", "distribute", "align_normal"].contains(&op.as_str()) {
            return Err(bad(format!(
                "op `{op}` is not drop_to_floor, align, distribute or align_normal"
            )));
        }
        let axis = match args.get("axis").and_then(Json::as_str).unwrap_or("x") {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            other => return Err(bad(format!("axis `{other}` is not x, y or z"))),
        };
        let anchor_text = args.get("anchor").and_then(Json::as_str).unwrap_or("min");
        let anchor = match Anchor::parse(anchor_text) {
            Some(Anchor::Distribute) | None => {
                return Err(bad(format!(
                    "anchor `{anchor_text}` is not min, centre, max or first"
                )))
            }
            Some(anchor) => anchor,
        };
        Ok(Self {
            targets: guids(args, "targets")?,
            anchor: if op == "distribute" {
                Anchor::Distribute
            } else {
                anchor
            },
            op,
            axis,
        })
    }
}

impl EditorCommand for Align {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn label(&self) -> String {
        match self.op.as_str() {
            "drop_to_floor" => "Drop to floor".into(),
            "distribute" => "Space evenly".into(),
            "align_normal" => "Align to surface".into(),
            _ => "Align".into(),
        }
    }

    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let doc = level(ctx)?;
        check_targets(&doc, &self.targets)?;
        let planned = match self.op.as_str() {
            "drop_to_floor" => {
                let physics = physics_without(&doc, &self.targets)?;
                let bottoms: BTreeMap<u64, f64> = self
                    .targets
                    .iter()
                    .map(|g| (*g, bottom(&doc, *g)))
                    .collect();
                placement::drop_to_floor(&doc, &physics, &self.targets, &bottoms)
            }
            "align_normal" => {
                let physics = physics_without(&doc, &self.targets)?;
                let mut items = Vec::new();
                for g in edit::roots_of(&doc, &self.targets) {
                    let mut world = doc.world_xform(g);
                    let from = world.position + Vec3d::new(0.0, 0.01, 0.0);
                    let Some(hit) =
                        physics.raycast(&Ray::new(from, Vec3d::new(0.0, -1.0, 0.0)), 1.0e5)
                    else {
                        continue;
                    };
                    let yaw = world.rotation.to_euler_deg()[1];
                    world.rotation =
                        placement::rest_on(hit.position, hit.normal, 0.0, true, yaw).rotation;
                    items.push((g, world));
                }
                edit::set_world_transforms(&doc, &self.label(), &items)
            }
            _ => {
                if self.targets.len() < 2 {
                    return Err(bad("align and distribute need two or more targets"));
                }
                placement::align(&doc, &self.targets, self.axis, self.anchor)
            }
        };
        let moved: Vec<String> = planned
            .set
            .iter()
            .map(|(g, _, _)| guid_text(*g))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if planned.is_empty() {
            ctx.set_result(json!({"moved": []}));
            return Ok(Undo::ReadOnly);
        }
        let undo = commit(ctx, planned, &self.label())?;
        ctx.set_result(json!({"moved": moved}));
        Ok(undo)
    }
}

/// `world_editor.capture`: a PNG of the level from a camera, rendered on the GPU.
#[derive(Clone, Debug)]
pub struct Capture {
    camera: Option<(Vec3d, Vec3d)>,
    mode: ViewMode,
    size: [u32; 2],
    preview: LightingPreview,
}

impl CommandSpec for Capture {
    const ID: &'static str = "world_editor.capture";

    fn info() -> CommandInfo {
        let v3 =
            json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
        CommandInfo::new(Self::ID, "Capture the level", "Renders the open level to a PNG (base64 in `png_base64`) from `camera` {position, target}, or framing the whole level. `view_mode` is lit, unlit, wireframe or collision; `hour` and `night` preview the lighting without changing the level. Needs a GPU adapter.")
            .args(json!({
                "type": "object",
                "properties": {
                    "camera": {"type": "object", "properties": {"position": v3, "target": v3}, "required": ["position", "target"], "additionalProperties": false},
                    "view_mode": {"type": "string", "enum": ["lit", "unlit", "wireframe", "collision"]},
                    "size": {"type": "array", "items": {"type": "integer", "minimum": 16, "maximum": 2048}, "minItems": 2, "maxItems": 2},
                    "hour": {"type": "number", "minimum": 0, "maximum": 24},
                    "night": {"type": "boolean"}
                },
                "additionalProperties": false
            }))
            .permission(Permission::Capture)
            .undo(Undo::ReadOnly)
    }

    fn from_args(args: &Json) -> Result<Self, CommandError> {
        let camera = match args.get("camera") {
            Some(c) => Some((
                Vec3d::from_array(vec3(
                    c.get("position").unwrap_or(&Json::Null),
                    "camera.position",
                )?),
                Vec3d::from_array(vec3(
                    c.get("target").unwrap_or(&Json::Null),
                    "camera.target",
                )?),
            )),
            None => None,
        };
        let mode_text = args
            .get("view_mode")
            .and_then(Json::as_str)
            .unwrap_or("lit");
        let mode = ViewMode::parse(mode_text).ok_or_else(|| {
            bad(format!(
                "view_mode `{mode_text}` is not lit, unlit, wireframe or collision"
            ))
        })?;
        let size = match args.get("size").and_then(Json::as_array) {
            Some(s) if s.len() == 2 => {
                let w = s[0]
                    .as_u64()
                    .ok_or_else(|| bad("`size` must be two whole numbers"))?;
                let h = s[1]
                    .as_u64()
                    .ok_or_else(|| bad("`size` must be two whole numbers"))?;
                [w.clamp(16, 2048) as u32, h.clamp(16, 2048) as u32]
            }
            Some(_) => return Err(bad("`size` must be [width, height]")),
            None => [640, 400],
        };
        Ok(Self {
            camera,
            mode,
            size,
            preview: LightingPreview {
                hour: args
                    .get("hour")
                    .and_then(Json::as_f64)
                    .map(|h| h.clamp(0.0, 24.0)),
                night: args.get("night").and_then(Json::as_bool).unwrap_or(false),
            },
        })
    }
}

impl EditorCommand for Capture {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn label(&self) -> String {
        "Capture the level".into()
    }

    fn required_permission(&self) -> Permission {
        Permission::Capture
    }

    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let doc = level(ctx)?;
        let camera = match self.camera {
            Some((position, target)) => Camera::looking_at(position, target),
            None => {
                let mut camera = Camera::default();
                let (centre, radius) = level_sphere(&doc);
                camera.focus(centre, radius);
                camera
            }
        };
        let mut viewport = LevelViewport::headless(doc.root.clone())
            .map_err(|e| bad(format!("cannot capture without a GPU adapter: {e}")))?;
        let options = ViewportOptions {
            mode: self.mode,
            preview: self.preview,
            ..ViewportOptions::default()
        };
        viewport.sync(&doc, &options);
        let render = |viewport: &mut LevelViewport| {
            viewport
                .render(&camera, self.size[0], self.size[1], self.mode)
                .map_err(|e| bad(e.to_string()))
        };
        let mut frame = render(&mut viewport)?;
        for _ in 0..8 {
            if !viewport.settling() {
                break;
            }
            frame = render(&mut viewport)?;
        }
        let png = euc_asset_pipeline::encode_png(frame.width, frame.height, &frame.rgba)
            .map_err(|e| bad(e.to_string()))?;
        let lit = viewport.lit_by();
        ctx.set_result(json!({
            "width": frame.width,
            "height": frame.height,
            "mime": "image/png",
            "png_base64": base64(&png),
            "view_mode": self.mode.key(),
            "sun_lux": lit.sun.map(|(_, lux)| lux),
            "lamps": lit.lamps,
            "problems": viewport.problems,
        }));
        Ok(Undo::ReadOnly)
    }
}

/// The centre and radius of a sphere around every actor's origin.
fn level_sphere(doc: &WorldDocument) -> (Vec3d, f64) {
    let points: Vec<Vec3d> = doc
        .actors()
        .map(|a| doc.world_xform(a.guid).position)
        .collect();
    if points.is_empty() {
        return (Vec3d::ZERO, 5.0);
    }
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &points {
        for (axis, v) in p.to_array().into_iter().enumerate() {
            lo[axis] = lo[axis].min(v);
            hi[axis] = hi[axis].max(v);
        }
    }
    let centre = Vec3d::new(
        (lo[0] + hi[0]) / 2.0,
        (lo[1] + hi[1]) / 2.0,
        (lo[2] + hi[2]) / 2.0,
    );
    let radius = points
        .iter()
        .map(|p| p.distance(centre))
        .fold(1.0, f64::max);
    (centre, radius)
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `world_editor.measure`: the distance between two actors or points.
#[derive(Clone, Debug)]
pub struct Measure {
    from: Json,
    to: Json,
}

impl CommandSpec for Measure {
    const ID: &'static str = "world_editor.measure";

    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Measure", "The straight-line distance in metres between two actors' origins (GUIDs) or world points ([x, y, z]), with the difference along each axis and across the ground. Distances along terrain arrive with terrain.")
            .args(json!({
                "type": "object",
                "properties": {
                    "from": {}, "to": {},
                    "mode": {"type": "string", "enum": ["distance", "path_on_terrain"]}
                },
                "required": ["from", "to"],
                "additionalProperties": false
            }))
            .permission(Permission::WorldRead)
            .undo(Undo::ReadOnly)
    }

    fn from_args(args: &Json) -> Result<Self, CommandError> {
        if args.get("mode").and_then(Json::as_str) == Some("path_on_terrain") {
            return Err(bad(
                "levels have no terrain yet; measure with mode `distance`",
            ));
        }
        Ok(Self {
            from: args
                .get("from")
                .cloned()
                .ok_or_else(|| bad("`from` is required"))?,
            to: args
                .get("to")
                .cloned()
                .ok_or_else(|| bad("`to` is required"))?,
        })
    }
}

impl EditorCommand for Measure {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn label(&self) -> String {
        "Measure".into()
    }

    fn required_permission(&self) -> Permission {
        Permission::WorldRead
    }

    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let doc = level(ctx)?;
        let point = |json: &Json, what: &str| -> Result<Vec3d, CommandError> {
            if json.is_string() {
                let g = guid(json)?;
                check_targets(&doc, &[g])?;
                Ok(doc.world_xform(g).position)
            } else {
                Ok(Vec3d::from_array(vec3(json, what)?))
            }
        };
        let a = point(&self.from, "from")?;
        let b = point(&self.to, "to")?;
        let d = b - a;
        ctx.set_result(json!({
            "metres": a.distance(b),
            "delta": d.to_array(),
            "ground_metres": d.x.hypot(d.z),
        }));
        Ok(Undo::ReadOnly)
    }
}

/// `world_editor.validate`: problems in the open level, each with a suggested fix.
#[derive(Clone, Debug, Default)]
pub struct Validate;

impl CommandSpec for Validate {
    const ID: &'static str = "world_editor.validate";

    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Check the level", "Problems in the open level: files that did not load, missing mesh and prefab files, parents and prefab roots that are not in the level, zero scales and sizes, and lights with negative brightness or no range. Each comes with its actor and a suggested fix.")
            .permission(Permission::WorldRead)
            .undo(Undo::ReadOnly)
    }

    fn from_args(_args: &Json) -> Result<Self, CommandError> {
        Ok(Self)
    }
}

impl EditorCommand for Validate {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn label(&self) -> String {
        "Check the level".into()
    }

    fn required_permission(&self) -> Permission {
        Permission::WorldRead
    }

    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let doc = level(ctx)?;
        let mut problems: Vec<Json> = doc
            .problems
            .iter()
            .map(|p| json!({"problem": p, "fix": "Open the file named and correct it, or delete it."}))
            .collect();
        let mut push = |guid: u64, problem: String, fix: &str| {
            problems.push(json!({"problem": problem, "target": guid_text(guid), "fix": fix}));
        };
        for actor in doc.actors() {
            let name = &actor.name;
            if let Some(parent) = actor.parent.filter(|p| doc.actor(*p).is_none()) {
                push(
                    actor.guid,
                    format!("{name}'s parent {} is not in the level", guid_text(parent)),
                    "Move it to the top level, or restore its parent.",
                );
            }
            if let Some(member) = actor.member.filter(|m| doc.actor(m.root).is_none()) {
                push(
                    actor.guid,
                    format!(
                        "{name} is a part of prefab instance {}, which is not in the level",
                        guid_text(member.root)
                    ),
                    "Delete the part, or restore the instance.",
                );
            }
            if let Some(link) = &actor.prefab {
                let held = ctx.read(&TxTarget::asset(link.path.as_str()))?;
                if held == euc_reflect::Value::Unit {
                    push(
                        actor.guid,
                        format!("{name}'s prefab {} is missing", link.path),
                        "Break the instance, or restore the prefab file.",
                    );
                }
            }
            let world = doc.world_xform(actor.guid);
            if world.scale.to_array().iter().any(|s| s.abs() < 1e-9) {
                push(
                    actor.guid,
                    format!("{name} has a zero scale"),
                    "Set each scale to a number other than 0.",
                );
            }
            if let Some(mesh) = actor
                .component(STATIC_MESH)
                .and_then(StaticMesh::from_value)
            {
                if !mesh.asset.is_empty() && !doc.root.join(&mesh.asset).is_file() {
                    push(
                        actor.guid,
                        format!("{name}'s mesh file {} is missing", mesh.asset),
                        "Pick a mesh that is in the project.",
                    );
                }
                // A plane is flat in Y.
                let flat = mesh.shape == crate::component::MeshShape::Plane;
                let sizes = [
                    mesh.size[0],
                    if flat { 1.0 } else { mesh.size[1] },
                    mesh.size[2],
                ];
                if mesh.asset.is_empty() && sizes.iter().any(|s| *s <= 0.0) {
                    push(
                        actor.guid,
                        format!("{name}'s shape has a size of 0 or less"),
                        "Give each size a positive number of metres.",
                    );
                }
            }
            if let Some(collider) = actor.component(COLLIDER).and_then(Collider::from_value) {
                if collider.size.iter().any(|s| *s <= 0.0) {
                    push(
                        actor.guid,
                        format!("{name}'s collider has a size of 0 or less"),
                        "Give each collider size a positive number of metres.",
                    );
                }
            }
            if let Some(light) = actor.component(LIGHT).and_then(Light::from_value) {
                if light.intensity < 0.0 {
                    push(
                        actor.guid,
                        format!("{name} has a negative brightness"),
                        "Set its intensity to 0 or more.",
                    );
                }
                if light.kind != LightKind::Directional && light.range <= 0.0 {
                    push(
                        actor.guid,
                        format!("{name} reaches no distance"),
                        "Give it a range above 0 metres.",
                    );
                }
            }
        }
        ctx.set_result(json!({"problems": problems}));
        Ok(Undo::ReadOnly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
