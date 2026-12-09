//! `vfx_*`: effects, their admission and budgets in a session, and captures with the debug
//! views (VFX-02).
//!
//! It lives here behind the `tools` feature (VFX-16) and reaches sessions through the host's
//! [`SessionAccess`] (MCP-15); `euc_engine_mcp` registers it.
//!
//! Effects are the built-in example and the `.mvfx` files in `content/vfx/` of either version,
//! read again on every call and loaded as graphs, so their user parameters can be set (VFX-18). Each session gets an effect world on its first spawn: the CPU side of the
//! runtime, which admits effects against the heap and category budgets, picks their LOD and
//! culls. It does not simulate particles, so an effect holds its budget until it is stopped.
//! `vfx_capture` renders one effect on this machine's GPU with a `vfx.debug_view` overlay.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{
    budget_rows, EmitterBounds, ParamInfo, SpawnVfx, StopMode, VfxDebugView, VfxFeature,
    VfxImportance, VfxInstanceId, VfxSeed, VfxSettings, VfxState, VfxSystem, VfxWorld, STEP_HZ,
};
use euc_agent_surface::session::SessionAccess;
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_pipeline::encode_png;
use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings};
use euc_math::{DVec3, WorldPos};
use euc_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId};
use euc_rhi::{Device, RhiError};
use euc_vfx_graph::{load_mvfx, ModuleRegistry, ParamType, VfxGraph, VfxParamValue};
use serde_json::{json, Value};

/// Where a project keeps its effect files.
pub const VFX_DIR: &str = "content/vfx";
/// Most frames `vfx_capture` renders.
pub const MAX_VFX_FRAMES: u64 = 240;
/// Width and height of a capture.
pub const VFX_VIEW_SIZE: u32 = 128;

/// Effects, their admission and budgets in sessions, and debug-view captures.
pub struct VfxSurface {
    root: PathBuf,
    sessions: Arc<dyn SessionAccess>,
}

/// One session's effect world, with the effects loaded into it by name: a part of the session,
/// so it is dropped with it.
struct SessionEffects {
    world: VfxWorld,
    loaded: BTreeMap<String, crate::VfxSystemId>,
    spawned: BTreeMap<u64, String>,
}

impl VfxSurface {
    pub fn new(root: &Path, sessions: Arc<dyn SessionAccess>) -> Self {
        Self {
            root: root.to_path_buf(),
            sessions,
        }
    }

    /// The example effect, then each effect file, or the error that file gave.
    fn effects(&self) -> Vec<(String, Result<VfxGraph, String>)> {
        let registry = ModuleRegistry::builtin();
        let mut out = vec![(
            "built in".to_string(),
            VfxSystem::example()
                .map(|s| VfxGraph::from_v1(&s))
                .map_err(|e| e.to_string()),
        )];
        let mut files: Vec<PathBuf> = fs::read_dir(self.root.join(VFX_DIR))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "mvfx"))
            .collect();
        files.sort();
        for path in files {
            let rel = path
                .strip_prefix(&self.root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let graph = fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| load_mvfx(&text, &registry).map_err(|e| e.to_string()));
            out.push((rel, graph));
        }
        out
    }

    fn effect(&self, name: &str) -> Result<VfxGraph, ToolError> {
        self.effects()
            .into_iter()
            .find_map(|(_, s)| s.ok().filter(|s| s.name == name))
            .ok_or_else(|| {
                ToolError::not_found(
                    format!("effect {name}"),
                    "vfx_list_effects lists the effects and the files that do not load.",
                )
            })
    }

    /// Runs `f` on the session's effect world, made on first use.
    fn with_effects<R>(
        &self,
        session: &str,
        f: impl FnOnce(&mut SessionEffects) -> Result<R, ToolError>,
    ) -> Result<R, ToolError> {
        self.sessions.with_session(session, |session| {
            f(session.get_or_insert_with(|| SessionEffects {
                world: VfxWorld::new(VfxSettings::default()),
                loaded: BTreeMap::new(),
                spawned: BTreeMap::new(),
            }))
        })
    }

    fn list_effects(&self) -> Value {
        let mut effects = Vec::new();
        let mut errors = Vec::new();
        for (source, graph) in self.effects() {
            let loaded = graph.and_then(|g| {
                let compiled = g
                    .compile(&ModuleRegistry::builtin())
                    .map_err(|e| e.to_string())?;
                let mut world = VfxWorld::new(VfxSettings::default());
                let id = world.load_graph(&g).map_err(|e| e.to_string())?;
                Ok((compiled, world.params_of(id)))
            });
            match loaded {
                Ok((compiled, params)) => effects.push(json!({
                    "name": compiled.name,
                    "source": source,
                    "params": params.iter().map(|p| json!({
                        "name": p.name,
                        "type": format!("{:?}", p.default.ty()).to_lowercase(),
                        "default": p.default,
                        "settable": p.settable
                    })).collect::<Vec<_>>(),
                    "category": format!("{:?}", compiled.category).to_lowercase(),
                    "bounds_m": compiled.bounds_m,
                    "emitters": compiled.emitters.iter().map(|e| {
                        let (min, max) = e.local_bounds();
                        json!({
                            "name": e.name,
                            "max_particles": e.max_particles,
                            "rate_per_s": e.rate_per_s,
                            "bursts": e.bursts.iter().map(|(step, count)| json!({
                                "at_s": *step as f64 / STEP_HZ as f64,
                                "count": count
                            })).collect::<Vec<_>>(),
                            "max_life_s": e.max_life_steps as f64 / STEP_HZ as f64,
                            "bounds": { "min": min, "max": max }
                        })
                    }).collect::<Vec<_>>()
                })),
                Err(error) => errors.push(json!({ "source": source, "error": error })),
            }
        }
        json!({ "dir": VFX_DIR, "effects": effects, "errors": errors })
    }

    fn spawn(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let session = args.required_str("session")?;
        let name = args.required_str("effect")?;
        let position = match args.get("position") {
            None => DVec3::new(0.0, 0.0, 0.0),
            Some(Value::Array(v)) if v.len() == 3 && v.iter().all(Value::is_number) => {
                let c: Vec<f64> = v.iter().filter_map(Value::as_f64).collect();
                DVec3::new(c[0], c[1], c[2])
            }
            Some(_) => return Err(ToolError::invalid("/position", "three numbers")),
        };
        let importance = match args.str("importance") {
            None | Some("normal") => VfxImportance::Normal,
            Some("local_player") => VfxImportance::LocalPlayer,
            Some("critical") => VfxImportance::Critical,
            Some(_) => {
                return Err(ToolError::invalid(
                    "/importance",
                    "normal, local_player or critical",
                ))
            }
        };
        let seed = VfxSeed(args.u64("seed").unwrap_or(1));
        let given = match args.get("params") {
            None => serde_json::Map::new(),
            Some(Value::Object(map)) => map.clone(),
            Some(_) => {
                return Err(ToolError::invalid(
                    "/params",
                    "an object of parameter values",
                ))
            }
        };
        let graph = self.effect(name)?;
        self.with_effects(session, |effects| {
            let id = match effects.loaded.get(name) {
                Some(id) => *id,
                None => {
                    let id = effects
                        .world
                        .load_graph(&graph)
                        .map_err(|e| ToolError::failed(e.to_string()))?;
                    effects.loaded.insert(name.to_string(), id);
                    id
                }
            };
            let mut spawn = SpawnVfx::new(id, WorldPos(position), seed);
            spawn.importance = importance;
            let params = effects.world.params_of(id);
            for (key, value) in &given {
                let info = params.iter().find(|p| p.name == *key).ok_or_else(|| {
                    ToolError::invalid(
                        format!("/params/{key}"),
                        "a user parameter of the effect: vfx_list_effects lists them",
                    )
                })?;
                spawn = spawn.with_param(info.id, param_value(info, value, key)?);
            }
            let instance = effects
                .world
                .spawn(spawn)
                .map_err(|e| ToolError::failed(e.to_string()))?;
            effects.spawned.insert(instance.to_bits(), name.to_string());
            let info = effects.world.instance(instance);
            Ok(json!({
                "session": session,
                "instance": instance.to_bits(),
                "effect": name,
                "params": given,
                "state": info.as_ref().map(|i| state(i.state)),
                "lod": info.as_ref().map(|i| i.lod),
                "capacity": info.map(|i| i.capacity).unwrap_or_default(),
                "next": "vfx_get_budgets shows what the session's effects use; vfx_stop frees one."
            }))
        })
    }

    fn stop(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let session = args.required_str("session")?;
        let bits = args.required_u64("instance")?;
        self.with_effects(session, |effects| {
            let id = VfxInstanceId::from_bits(bits);
            let running = effects
                .world
                .instance(id)
                .is_some_and(|i| i.state == VfxState::Running);
            if !running {
                return Err(ToolError::not_found(
                    format!("running effect {bits}"),
                    "vfx_list_active lists the session's running effects.",
                ));
            }
            effects.world.stop(id, StopMode::Immediate);
            Ok(json!({
                "session": session,
                "instance": bits,
                "state": effects.world.instance(id).map(|i| state(i.state))
            }))
        })
    }

    fn list_active(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let session = args.required_str("session")?;
        self.with_effects(session, |effects| {
            let bounds = effects.world.emitter_bounds();
            let mut active = Vec::new();
            for (bits, name) in &effects.spawned {
                let id = VfxInstanceId::from_bits(*bits);
                let Some(info) = effects.world.instance(id) else {
                    continue;
                };
                if info.state != VfxState::Running {
                    continue;
                }
                let emitters: Vec<Value> = bounds
                    .iter()
                    .filter(|b| b.instance == id)
                    .map(bounds_json)
                    .collect();
                active.push(json!({
                    "instance": bits,
                    "effect": name,
                    "lod": info.lod,
                    "capacity": info.capacity,
                    "emitters": emitters
                }));
            }
            Ok(json!({ "session": session, "active": active }))
        })
    }

    fn budgets(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let session = args.required_str("session")?;
        self.with_effects(session, |effects| {
            let stats = effects.world.stats();
            let budgets = effects.world.budgets();
            Ok(json!({
                "session": session,
                "running": stats.running,
                "lod1": stats.lod1,
                "culled": stats.culled,
                "tier_scale": budgets.tier_scale,
                "rows": budget_rows(&stats, &budgets).iter().map(|row| json!({
                    "name": row.name,
                    "used": row.used,
                    "budget": row.budget,
                    "fraction": row.fraction()
                })).collect::<Vec<_>>()
            }))
        })
    }

    fn capture(&self, args: Args<'_>) -> Result<ToolOutput, ToolError> {
        let view_name = args.str("view").unwrap_or("off");
        let view = VfxDebugView::from_setting(view_name).ok_or_else(|| {
            ToolError::invalid("/view", "off, overdraw, emitter_bounds or budgets")
        })?;
        let graph = match args.str("effect") {
            Some(name) => self.effect(name)?,
            None => VfxSystem::example()
                .map(|s| VfxGraph::from_v1(&s))
                .map_err(|e| ToolError::failed(e.to_string()))?,
        };
        let frames = args.u64("frames").unwrap_or(30).clamp(1, MAX_VFX_FRAMES);
        let seed = VfxSeed(args.u64("seed").unwrap_or(1));
        let device = match Device::headless() {
            Ok(device) => device,
            Err(RhiError::NoAdapter) => {
                return Err(ToolError::failed(
                    "this machine has no GPU adapter, so there is nothing to render",
                ))
            }
            Err(err) => return Err(ToolError::failed(err.to_string())),
        };
        let failed = |err: &dyn std::fmt::Display| ToolError::failed(err.to_string());
        let mut r = Renderer::new(&device, RendererDesc::default()).map_err(|e| failed(&e))?;
        // Sprites draw through the material system's particle domain.
        let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
            .map_err(|e| failed(&e))?
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .map_err(|e| failed(&e))?;
        let feature = VfxFeature::new(runtime.clone());
        let vfx = feature.vfx();
        r.add_feature(Box::new(feature)).map_err(|e| failed(&e))?;
        // The previews show each sprite's own material, not the fallback.
        if let Ok(mut runtime) = runtime.lock() {
            runtime.wait_idle(std::time::Duration::from_secs(300));
        }
        vfx.set_debug_view(view);
        let id = vfx.load_graph(&graph).map_err(|e| failed(&e))?;
        vfx.spawn(SpawnVfx::new(id, WorldPos::ORIGIN, seed))
            .map_err(|e| failed(&e))?;
        // Far enough back to hold the authored bounds.
        let distance = (graph.bounds_m.max(0.5) as f64 * 2.5).max(2.0);
        let camera = View::perspective(
            ViewId(0),
            WorldPos(DVec3::new(0.0, distance * 0.3, distance)),
            1.0,
            VFX_VIEW_SIZE,
            VFX_VIEW_SIZE,
        )
        .looking_at(WorldPos::ORIGIN);
        for frame in 1..=frames {
            r.render(&FrameInput {
                views: std::slice::from_ref(&camera),
                time: frame as f32 / STEP_HZ as f32,
            })
            .map_err(|e| failed(&e))?;
        }
        let data = r.capture(ViewId(0)).map_err(|e| failed(&e))?;
        let rgba = data
            .to_rgba8()
            .ok_or_else(|| ToolError::failed("the capture has no 8-bit texels"))?;
        let png = encode_png(data.width, data.height, &rgba).map_err(|e| failed(&e))?;
        let stats = vfx.stats();
        Ok(ToolOutput::new(json!({
            "effect": graph.name,
            "view": view.key(),
            "frames": frames,
            "seconds": frames as f64 / STEP_HZ as f64,
            "width": data.width,
            "height": data.height,
            "running": stats.running,
            "pages_used": stats.pages_used,
            "emitters": vfx.emitter_bounds().iter().map(bounds_json).collect::<Vec<_>>()
        }))
        .with_image(Image::png(png)))
    }
}

fn state(state: VfxState) -> &'static str {
    match state {
        VfxState::Running => "running",
        VfxState::Culled => "culled",
        VfxState::Finished => "finished",
    }
}

fn bounds_json(b: &EmitterBounds) -> Value {
    let v = |p: WorldPos| [p.0.x, p.0.y, p.0.z];
    json!({
        "emitter": b.emitter,
        "min": v(b.min),
        "max": v(b.max),
        "declared_m": b.declared_m
    })
}

impl AgentSurface for VfxSurface {
    fn namespace(&self) -> &'static str {
        "vfx"
    }

    fn summary(&self) -> &'static str {
        "Effects and their emitters' bounds, effects admitted in a session against the heap and category budgets, and captures of an effect with a debug view."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let session = json!({ "type": "string", "minLength": 1 });
        let instance = json!({ "type": "integer", "minimum": 0 });
        vec![
            ToolDesc::new(
                "vfx_list_effects",
                "List effects",
                "The built-in example effect and the .mvfx files in content/vfx/: each effect's category, authored bounds, user parameters (type, default, and whether vfx_spawn can set it) and emitters with their particle caps, spawn schedule, longest life and bounds, and the files that do not load.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"dir": {"type": "string"}, "effects": {"type": "array", "items": {"type": "object", "properties": {"bounds_m": {"type": "number"}, "category": {"type": "string"}, "emitters": {"type": "array", "items": {"type": "object"}}, "name": {"type": "string"}, "params": {"type": "array"}, "source": {"type": "string"}}}}, "errors": {"type": "array"}}, "required": ["dir", "effects", "errors"]})),
            ToolDesc::new(
                "vfx_spawn",
                "Spawn an effect in a session",
                "Admits an effect into the session's effect world at a position (default the origin) with a seed, importance and values for its settable user parameters: it starts at LOD 0, at LOD 1 over budget, or is culled. The world does not simulate particles, so the effect holds its budget until vfx_stop.",
                Permission::WorldWrite,
            )
            .example("A spark burst", serde_json::json!({"session": "s1", "effect": "sparks"}))
            .example(
                "An effect fitted to a box",
                serde_json::json!({"session": "s1", "effect": "volume.example", "params": {"volume_extent": [2.0, 1.0, 3.0]}}),
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session,
                    "effect": { "type": "string", "minLength": 1 },
                    "position": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "seed": { "type": "integer", "minimum": 0 },
                    "importance": { "enum": ["normal", "local_player", "critical"] },
                    "params": {
                        "type": "object",
                        "additionalProperties": {
                            "anyOf": [
                                { "type": "number" },
                                { "type": "boolean" },
                                { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 4 }
                            ]
                        }
                    }
                },
                "required": ["session", "effect"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "vfx_stop",
                "Stop an effect",
                "Removes a running effect from the session's effect world and frees its pages and budget.",
                Permission::WorldWrite,
            )
            .example("Stop an effect", serde_json::json!({"session": "s1", "instance": 0}))
            .input(json!({
                "type": "object",
                "properties": { "session": session, "instance": instance },
                "required": ["session", "instance"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "vfx_list_active",
                "List running effects",
                "The session's running effects with their LOD, capacity per emitter and each emitter's bounds in world space.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"active": {"type": "array"}, "session": {"type": "string"}}, "required": ["active", "session"]}))
            .example("Running effects", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": { "session": session },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "vfx_get_budgets",
                "Read effect budgets",
                "The session's heap pages and each capped category's particles against their budgets, as the budgets debug view draws them, with running, LOD 1 and culled counts.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"culled": {"type": "integer"}, "lod1": {"type": "integer"}, "rows": {"type": "array", "items": {"type": "object", "properties": {"budget": {"type": "integer"}, "fraction": {"type": "number"}, "name": {"type": "string"}, "used": {"type": "integer"}}}}, "running": {"type": "integer"}, "session": {"type": "string"}, "tier_scale": {"type": "number"}}, "required": ["culled", "lod1", "rows", "running", "session", "tier_scale"]}))
            .example("Particle budgets", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": { "session": session },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "vfx_capture",
                "Capture an effect",
                "Renders an effect (default the built-in example) at the origin for a number of 60 Hz frames (default 30) on this machine's GPU with a vfx.debug_view overlay (off, overdraw, emitter_bounds or budgets) and returns the last frame as a PNG, with its emitters' bounds.",
                Permission::Capture,
            )
            .output(serde_json::json!({"type": "object", "properties": {"effect": {"type": "string"}, "emitters": {"type": "array", "items": {"type": "object", "properties": {"declared_m": {"type": "number"}, "emitter": {"type": "string"}, "max": {"type": "array", "items": {"type": "number"}}, "min": {"type": "array", "items": {"type": "number"}}}}}, "frames": {"type": "integer"}, "height": {"type": "integer"}, "pages_used": {"type": "integer"}, "running": {"type": "integer"}, "seconds": {"type": "number"}, "view": {"type": "string"}, "width": {"type": "integer"}}, "required": ["effect", "emitters", "frames", "height", "pages_used", "running", "seconds", "view", "width"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "effect": { "type": "string", "minLength": 1 },
                    "view": { "enum": ["off", "overdraw", "emitter_bounds", "budgets"] },
                    "frames": { "type": "integer", "minimum": 1, "maximum": MAX_VFX_FRAMES },
                    "seed": { "type": "integer", "minimum": 0 }
                },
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
            "vfx_list_effects" => self.list_effects(),
            "vfx_spawn" => self.spawn(args)?,
            "vfx_stop" => self.stop(args)?,
            "vfx_list_active" => self.list_active(args)?,
            "vfx_get_budgets" => self.budgets(args)?,
            "vfx_capture" => return self.capture(args),
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

/// A tool's JSON value as the value of user parameter `info`: a number for a float or an
/// integer, a boolean, three numbers for a vec3 and four for a colour.
fn param_value(info: &ParamInfo, value: &Value, key: &str) -> Result<VfxParamValue, ToolError> {
    let at = format!("/params/{key}");
    let numbers = |n: usize| -> Option<Vec<f32>> {
        let a = value.as_array().filter(|a| a.len() == n)?;
        a.iter().map(|v| v.as_f64().map(|v| v as f32)).collect()
    };
    let v = match info.default.ty() {
        ParamType::Float => value.as_f64().map(|v| VfxParamValue::Float(v as f32)),
        ParamType::Int => value
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .map(VfxParamValue::Int),
        ParamType::Bool => value.as_bool().map(VfxParamValue::Bool),
        ParamType::Vec3 => numbers(3).map(|v| VfxParamValue::Vec3([v[0], v[1], v[2]])),
        ParamType::Color => numbers(4).map(|v| VfxParamValue::Color([v[0], v[1], v[2], v[3]])),
        _ => {
            return Err(ToolError::invalid(
                &at,
                "a parameter that can be set: this one is fixed when the effect loads",
            ))
        }
    };
    v.ok_or_else(|| {
        ToolError::invalid(
            &at,
            format!("a {}", format!("{:?}", info.default.ty()).to_lowercase()),
        )
    })
}
