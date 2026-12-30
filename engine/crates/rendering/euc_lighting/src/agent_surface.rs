//! `light_*`: the lights in a headless session, the shadow and GI settings, and the lighting
//! feature's GPU pass timings (LGT-01).
//!
//! It lives here behind the `tools` feature (LGT-13) and reaches sessions through the host's
//! [`SessionAccess`] (MCP-15); `euc_engine_mcp` registers it.
//!
//! `light_list` reads the light components of a session's world. `light_get_settings` gives the
//! lighting settings of a quality tier with the shadow biases. `light_pass_timings` renders a
//! small built-in scene through the lighting feature on this machine's adapter and returns its
//! GPU milliseconds per pass; on a software adapter they say nothing about a frame budget.
//!
//! `light_bake` (LGT-35) is offered only by a surface built [`LightSurface::with_baker`]: the
//! bake lives in `euc_lighting_bake`, a tool crate above this one, which implements
//! [`LightBaker`] over a project and its cook cache.

use std::sync::Arc;

use crate::{
    DirectionalLight, LightCommon, LightDesc, LightMobility, LightingFeature, LightingSettings,
    PointLight, ShadowBias, SkyLight, SpotLight,
};
use euc_agent_surface::session::{session_arg, SessionAccess};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Entity, World};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, QualityTier, Renderer, RendererDesc, View,
    ViewId, SHADOW_CONSTANT_BIAS, SHADOW_SLOPE_BIAS,
};
use euc_rhi::{Device, DeviceType, RhiError};
use serde_json::{json, Value};

/// Most frames `light_pass_timings` renders.
pub const MAX_TIMING_FRAMES: u64 = 30;

/// Bakes a cooked world's cells for `light_bake` (LGT-35). `args` passed the tool's input
/// schema; the value returned is the tool's output.
pub trait LightBaker: Send + Sync {
    fn bake(&self, args: Args<'_>) -> Result<Value, ToolError>;
}

/// `light_bake`'s input schema. A [`LightBaker`] reads these keys.
pub fn light_bake_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "world": { "type": "string", "minLength": 1, "description": "A cooked world folder relative to the project root: <world>.manifest and each payload and cooked mesh it names, as eucalyptus-cook world hlod --out writes them. With more than one world in it, the bake file's `world` picks one." },
            "bake": { "type": "string", "minLength": 1, "description": "The bake file (RON) relative to the project root: the time-of-day keys and each material's bake values, as eucalyptus-cook light bake reads it." },
            "cells": { "type": "array", "items": { "type": "string", "pattern": "^[0-9]+/[0-9]+/[0-9]+/[0-9]+$" }, "maxItems": 4096, "description": "Leaf cells as L/X/Y/S (level, x, y, slab), each with the interiors over or under it; every leaf cell and every interior when left out." },
            "quality": { "enum": ["project", "preview", "standard", "high"], "default": "project", "description": "Rays a probe, samples a lightmap texel and samples a capture texel: `project` keeps the project's values and the bake file's, as eucalyptus-cook light bake bakes." },
            "out": { "type": "string", "minLength": 1, "description": "A folder relative to the project root to write each result to, named as eucalyptus-cook light bake --out names them." },
            "payloads": { "type": "string", "minLength": 1, "description": "A folder relative to the project root to write each cell's and interior's streamed baked lighting payloads to. No manifest lists them; not with `list`." },
            "list": { "type": "boolean", "default": false, "description": "Changes the world folder: writes each cell's and interior's streamed baked lighting payloads into it and lists them in its manifest, so the running world streams them, and removes the files of baked lighting it lists no more. With `cells`, only the baked cells' and interiors' payloads are replaced." }
        },
        "required": ["world", "bake"],
        "additionalProperties": false
    })
}

/// Reads lights, lighting settings and lighting pass timings.
pub struct LightSurface {
    sessions: Arc<dyn SessionAccess>,
    baker: Option<Arc<dyn LightBaker>>,
}

impl LightSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self {
            sessions,
            baker: None,
        }
    }

    /// Also offers `light_bake` (LGT-35), which bakes through `baker`.
    pub fn with_baker(mut self, baker: Arc<dyn LightBaker>) -> Self {
        self.baker = Some(baker);
        self
    }
}

fn tier_arg() -> Value {
    json!({ "enum": ["low", "medium", "high", "ultra", "cinematic"] })
}

fn tier(name: Option<&str>) -> (QualityTier, &'static str) {
    match name {
        Some("low") => (QualityTier::Low, "low"),
        Some("medium") => (QualityTier::Medium, "medium"),
        Some("ultra") => (QualityTier::Ultra, "ultra"),
        Some("cinematic") => (QualityTier::Cinematic, "cinematic"),
        _ => (QualityTier::High, "high"),
    }
}

fn mobility(m: LightMobility) -> &'static str {
    match m {
        LightMobility::Static => "static",
        LightMobility::Stationary => "stationary",
        LightMobility::Movable => "movable",
    }
}

fn position(world: &World, entity: Entity) -> Value {
    world
        .get::<WorldTransform>(entity)
        .map_or(Value::Null, |t| {
            json!([t.position.0.x, t.position.0.y, t.position.0.z])
        })
}

/// One row per light entity, in entity order: kind, intensity with its unit, mobility and
/// whether it casts shadows (from its `LightCommon`, or the defaults).
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn list(world: &World, limit: usize) -> Vec<Value> {
    let mut rows: Vec<(u64, Value)> = Vec::new();
    let common = |e: Entity| world.get::<LightCommon>(e).copied().unwrap_or_default();
    let row = |e: Entity, kind: &str, intensity: f32, unit: &str| {
        let c = common(e);
        json!({
            "entity": e.agent_id(),
            "kind": kind,
            "intensity": intensity,
            "unit": unit,
            "mobility": mobility(c.mobility),
            "shadows": c.casts_shadows,
            "position": position(world, e)
        })
    };
    for e in world.entities_with::<PointLight>() {
        if let Some(l) = world.get::<PointLight>(e) {
            rows.push((e.to_bits(), row(e, "point", l.intensity_lm, "lm")));
        }
    }
    for e in world.entities_with::<SpotLight>() {
        if let Some(l) = world.get::<SpotLight>(e) {
            rows.push((e.to_bits(), row(e, "spot", l.intensity_lm, "lm")));
        }
    }
    for e in world.entities_with::<DirectionalLight>() {
        if let Some(l) = world.get::<DirectionalLight>(e) {
            rows.push((e.to_bits(), row(e, "directional", l.illuminance_lux, "lx")));
        }
    }
    for e in world.entities_with::<SkyLight>() {
        if let Some(l) = world.get::<SkyLight>(e) {
            rows.push((e.to_bits(), row(e, "sky", l.intensity_scale, "scale")));
        }
    }
    rows.sort_by_key(|(bits, _)| *bits);
    rows.into_iter().take(limit).map(|(_, row)| row).collect()
}

fn settings_json(tier_name: &str, s: &LightingSettings) -> Value {
    let bias = ShadowBias::default();
    json!({
        "tier": tier_name,
        "shadow": {
            "resolution": s.shadow_resolution,
            "cascades": s.cascades,
            "distance_m": s.shadow_distance_m,
            "pcf_samples": s.pcf_samples,
            "local_resolution": s.local_resolution,
            "max_local_lights": s.max_local_lights,
            "receiver_bias_texels": { "constant": bias.constant, "normal": bias.normal },
            "raster_bias": { "constant": SHADOW_CONSTANT_BIAS, "slope_scale": SHADOW_SLOPE_BIAS }
        },
        "gi": {
            "method": format!("{:?}", s.gi_method).to_lowercase(),
            "ao": format!("{:?}", s.ao).to_lowercase(),
            "ao_directions": s.ao_directions,
            "ao_steps": s.ao_steps,
            "ao_radius_m": s.ao_radius_m,
            "screen_rays": s.screen_rays,
            "screen_steps": s.screen_steps,
            "denoise_passes": s.denoise_passes
        },
        "max_lights_per_froxel": s.max_per_froxel
    })
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Renders `frames` frames of a floor, a box, a sun and two shadowed lamps at `settings`, and
/// returns each lighting pass's mean GPU milliseconds over the frames that had timings.
fn pass_timings(
    device: &Device,
    settings: LightingSettings,
    frames: u64,
) -> Result<Vec<(String, f64, u32)>, ToolError> {
    let failed = |err: &dyn std::fmt::Display| ToolError::failed(err.to_string());
    let mut r = Renderer::new(device, RendererDesc::default()).map_err(|e| failed(&e))?;
    let feature = LightingFeature::new();
    let lighting = feature.handle();
    r.add_feature(Box::new(feature)).map_err(|e| failed(&e))?;
    lighting.set_settings(settings);
    let mesh = r
        .scene_mut()
        .meshes_mut()
        .upload(device, &MeshData::cube(0.5))
        .map_err(|e| failed(&e))?;
    let cube = r
        .scene_mut()
        .meshes_mut()
        .single(mesh)
        .map_err(|e| failed(&e))?;
    let material = r.scene_mut().add_material(MaterialParams::default());
    for (center, size) in [
        (at(0.0, -0.5, 0.0), Vec3::new(40.0, 1.0, 40.0)),
        (at(0.0, 0.5, 0.0), Vec3::ONE),
    ] {
        let mut desc = InstanceDesc::new(cube, center);
        desc.scale = size;
        desc.material = material;
        r.scene_mut().spawn(desc).map_err(|e| failed(&e))?;
    }
    lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(-0.4, -1.0, 0.3).normalize_or_zero(), 20_000.0),
    );
    lighting.set_light(2, LightDesc::point(at(2.0, 2.0, 1.0), 2_000.0, 15.0));
    lighting.set_light(3, LightDesc::point(at(-2.0, 2.0, -1.0), 2_000.0, 15.0));
    let view =
        View::perspective(ViewId(0), at(0.0, 6.0, 6.0), 1.0, 128, 128).looking_at(WorldPos::ORIGIN);
    let mut sums: Vec<(String, f64, u32)> = Vec::new();
    for _ in 0..frames {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .map_err(|e| failed(&e))?;
        for (pass, ms) in lighting.pass_timings(device) {
            match sums.iter_mut().find(|(name, _, _)| *name == pass) {
                Some(entry) => {
                    entry.1 += ms;
                    entry.2 += 1;
                }
                None => sums.push((pass, ms, 1)),
            }
        }
    }
    Ok(sums
        .into_iter()
        .map(|(pass, total, n)| (pass, total / f64::from(n), n))
        .collect())
}

impl AgentSurface for LightSurface {
    fn namespace(&self) -> &'static str {
        "light"
    }

    fn summary(&self) -> &'static str {
        "Lights in a headless session, the shadow and GI settings of a quality tier, and the lighting feature's GPU pass timings on this machine."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let mut tools = vec![
            ToolDesc::new(
                "light_list",
                "List lights",
                "The light entities in a session's world in entity order: kind (point, spot, directional, sky), intensity and its unit (lumens, lux, or the sky's scale), mobility, whether it casts shadows, and its position when it has a WorldTransform.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"lights": {"type": "array"}, "session": {"type": "string"}}, "required": ["lights", "session"]}))
            .example("Lights in a session", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000 }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "light_get_settings",
                "Read shadow and GI settings",
                "The lighting settings a quality tier gives (default high): sun and lamp shadow resolution, cascades, distance and filtering, the receiver and raster shadow biases, and the GI and AO methods with their sample counts.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"gi": {"type": "object", "properties": {"ao": {"type": "string"}, "ao_directions": {"type": "integer"}, "ao_radius_m": {"type": "number"}, "ao_steps": {"type": "integer"}, "denoise_passes": {"type": "integer"}, "method": {"type": "string"}, "screen_rays": {"type": "integer"}, "screen_steps": {"type": "integer"}}}, "max_lights_per_froxel": {"type": "integer"}, "shadow": {"type": "object", "properties": {"cascades": {"type": "integer"}, "distance_m": {"type": "number"}, "local_resolution": {"type": "integer"}, "max_local_lights": {"type": "integer"}, "pcf_samples": {"type": "integer"}, "raster_bias": {"type": "object", "properties": {"constant": {"type": "integer"}, "slope_scale": {"type": "number"}}}, "receiver_bias_texels": {"type": "object", "properties": {"constant": {"type": "number"}, "normal": {"type": "number"}}}, "resolution": {"type": "integer"}}}, "tier": {"type": "string"}}, "required": ["gi", "max_lights_per_froxel", "shadow", "tier"]}))
            .input(json!({
                "type": "object",
                "properties": { "tier": tier_arg() },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "light_pass_timings",
                "Lighting pass timings",
                "Renders a built-in scene (a floor, a box, a sun and two lamps) through the lighting feature for a number of frames (default 4) at a quality tier, on this machine's GPU, and returns each pass's mean GPU milliseconds. Software adapters time a CPU rasteriser, not a frame budget. Fails without an adapter; passes are empty without timestamp support.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"adapter": {"type": "string"}, "frames": {"type": "integer"}, "passes": {"type": "array", "items": {"type": "object", "properties": {"frames": {"type": "integer"}, "mean_ms": {"type": "number"}, "pass": {"type": "string"}}}}, "software": {"type": "boolean"}, "tier": {"type": "string"}, "timestamps": {"type": "boolean"}}, "required": ["adapter", "frames", "passes", "software", "tier", "timestamps"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "frames": { "type": "integer", "minimum": 1, "maximum": MAX_TIMING_FRAMES },
                    "tier": tier_arg()
                },
                "additionalProperties": false
            })),
        ];
        if self.baker.is_some() {
            tools.push(
                ToolDesc::new(
                    "light_bake",
                    "Bake a cooked world's lighting",
                    "Bakes leaf cells of a cooked world in the project through its cook cache, as eucalyptus-cook light bake does: per time-of-day key a probe volume and a lightmap, and the cell's reflection captures; then per interior probes and a lightmap of its own a key. The same bytes on any machine and worker count. A quality preset sets the rays a probe and the samples a lightmap texel and a capture texel. Returns, per cell and per interior, what it baked and how many of its steps came from the cache; `steps` counts both, and `interiors` is left out when there are none. With `list`, also how many payloads the world's manifest now lists from this bake and how many old files were removed. Runs to the end before it returns.",
                    Permission::AssetWrite,
                )
                .example(
                    "Bake one cell for a quick look",
                    json!({"world": "cooked/world", "bake": "config/bake.ron", "cells": ["0/1/8/0"], "quality": "preview"}),
                )
                .output(json!({"type": "object", "properties": {"quality": {"type": "string"}, "cells": {"type": "array", "items": {"type": "object", "properties": {"cell": {"type": "string"}, "probe_volumes": {"type": "integer"}, "lightmaps": {"type": "integer"}, "captures": {"type": "integer"}, "steps": {"type": "integer"}, "cache_hits": {"type": "integer"}, "mismatches": {"type": "integer"}}, "required": ["cell", "probe_volumes", "lightmaps", "captures", "steps", "cache_hits", "mismatches"]}}, "interiors": {"type": "array", "items": {"type": "object", "properties": {"interior": {"type": "integer"}, "probe_volumes": {"type": "integer"}, "lightmaps": {"type": "integer"}, "steps": {"type": "integer"}, "cache_hits": {"type": "integer"}, "mismatches": {"type": "integer"}}, "required": ["interior", "probe_volumes", "lightmaps", "steps", "cache_hits", "mismatches"]}}, "steps": {"type": "integer"}, "cache_hits": {"type": "integer"}, "listed": {"type": "integer"}, "removed": {"type": "integer"}}, "required": ["quality", "cells", "steps", "cache_hits"]}))
                .input(light_bake_input()),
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
        let value = match tool {
            "light_list" => {
                let id = args.required_str("session")?;
                let limit = args.u64("limit").unwrap_or(100) as usize;
                let lights = self.sessions.with_session(id, |session| {
                    let world = session.require_mut::<World>("the world", "Open a session.")?;
                    Ok(list(world, limit))
                })?;
                json!({ "session": id, "lights": lights })
            }
            "light_get_settings" => {
                let (tier, name) = tier(args.str("tier"));
                settings_json(name, &LightingSettings::for_tier(tier))
            }
            "light_pass_timings" => {
                let frames = args.u64("frames").unwrap_or(4).clamp(1, MAX_TIMING_FRAMES);
                let (tier, name) = tier(args.str("tier"));
                let device = match Device::headless() {
                    Ok(device) => device,
                    Err(RhiError::NoAdapter) => {
                        return Err(ToolError::failed(
                            "this machine has no GPU adapter, so there is nothing to time",
                        ))
                    }
                    Err(err) => return Err(ToolError::failed(err.to_string())),
                };
                let passes = pass_timings(&device, LightingSettings::for_tier(tier), frames)?;
                let info = device.info();
                json!({
                    "adapter": info.name,
                    "software": info.device_type == DeviceType::Cpu,
                    "timestamps": device.caps().timestamps,
                    "tier": name,
                    "frames": frames,
                    "passes": passes
                        .iter()
                        .map(|(pass, ms, n)| json!({ "pass": pass, "mean_ms": ms, "frames": n }))
                        .collect::<Vec<_>>()
                })
            }
            "light_bake" => match &self.baker {
                Some(baker) => baker.bake(args)?,
                None => return Err(ToolError::failed("`light_bake` is not offered here")),
            },
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}
