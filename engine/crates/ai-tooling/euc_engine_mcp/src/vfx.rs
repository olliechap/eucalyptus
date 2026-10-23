//! `vfx_*`: effects, their admission and budgets in a session, and captures with the debug
//! views (VFX-02).
//!
//! Effects are the built-in example and the `.mvfx` files in `content/vfx/`, read again on
//! every call. Each session gets an effect world on its first spawn: the CPU side of the
//! runtime, which admits effects against the heap and category budgets, picks their LOD and
//! culls. It does not simulate particles, so an effect holds its budget until it is stopped.
//! `vfx_capture` renders one effect on this machine's GPU with a `vfx.debug_view` overlay.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_pipeline::encode_png;
use euc_math::{DVec3, WorldPos};
use euc_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId};
use euc_rhi::{Device, RhiError};
use euc_vfx::{
    budget_rows, EmitterBounds, SpawnVfx, StopMode, VfxDebugView, VfxFeature, VfxImportance,
    VfxInstanceId, VfxSeed, VfxSettings, VfxState, VfxSystem, VfxWorld, STEP_HZ,
};
use serde_json::{json, Value};

use crate::sessions::{lock, SharedSessions};

/// Where a project keeps its effect files.
pub const VFX_DIR: &str = "content/vfx";
/// Most frames `vfx_capture` renders.
pub const MAX_VFX_FRAMES: u64 = 240;
/// Width and height of a capture.
pub const VFX_VIEW_SIZE: u32 = 128;

/// Effects, their admission and budgets in sessions, and debug-view captures.
pub struct VfxSurface {
    root: PathBuf,
    sessions: SharedSessions,
    worlds: BTreeMap<String, SessionEffects>,
}

/// One session's effect world, with the effects loaded into it by name.
struct SessionEffects {
    world: VfxWorld,
    loaded: BTreeMap<String, euc_vfx::VfxSystemId>,
    spawned: BTreeMap<u64, String>,
}

impl VfxSurface {
    pub fn new(root: &Path, sessions: SharedSessions) -> Self {
        Self {
            root: root.to_path_buf(),
            sessions,
            worlds: BTreeMap::new(),
        }
    }

    /// The example effect, then each effect file, or the error that file gave.
    fn effects(&self) -> Vec<(String, Result<VfxSystem, String>)> {
        let mut out = vec![(
            "built in".to_string(),
            VfxSystem::example().map_err(|e| e.to_string()),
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
            let system = fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| VfxSystem::from_ron(&text).map_err(|e| e.to_string()));
            out.push((rel, system));
        }
        out
    }

    fn effect(&self, name: &str) -> Result<VfxSystem, ToolError> {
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

    /// The session's effect world, made on first use. Worlds of closed sessions are dropped.
    fn world(&mut self, session: &str) -> Result<&mut SessionEffects, ToolError> {
        {
            let mut sessions = lock(&self.sessions);
            sessions.session(session)?;
            let open: Vec<String> = self
                .worlds
                .keys()
                .filter(|id| sessions.session(id).is_ok())
                .cloned()
                .collect();
            self.worlds.retain(|id, _| open.contains(id));
        }
        Ok(self
            .worlds
            .entry(session.to_string())
            .or_insert_with(|| SessionEffects {
                world: VfxWorld::new(VfxSettings::default()),
                loaded: BTreeMap::new(),
                spawned: BTreeMap::new(),
            }))
    }

    fn list_effects(&self) -> Value {
        let mut effects = Vec::new();
        let mut errors = Vec::new();
        for (source, system) in self.effects() {
            match system.and_then(|s| s.compile().map_err(|e| e.to_string())) {
                Ok(compiled) => effects.push(json!({
                    "name": compiled.name,
                    "source": source,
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

    fn spawn(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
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
        let system = self.effect(name)?;
        let effects = self.world(session)?;
        let id = match effects.loaded.get(name) {
            Some(id) => *id,
            None => {
                let id = effects
                    .world
                    .load(&system)
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                effects.loaded.insert(name.to_string(), id);
                id
            }
        };
        let mut spawn = SpawnVfx::new(id, WorldPos(position), seed);
        spawn.importance = importance;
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
            "state": info.as_ref().map(|i| state(i.state)),
            "lod": info.as_ref().map(|i| i.lod),
            "capacity": info.map(|i| i.capacity).unwrap_or_default(),
            "next": "vfx_get_budgets shows what the session's effects use; vfx_stop frees one."
        }))
    }

    fn stop(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let session = args.required_str("session")?;
        let bits = args.required_u64("instance")?;
        let effects = self.world(session)?;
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
    }

    fn list_active(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let session = args.required_str("session")?;
        let effects = self.world(session)?;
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
    }

    fn budgets(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let session = args.required_str("session")?;
        let effects = self.world(session)?;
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
    }

    fn capture(&self, args: Args<'_>) -> Result<ToolOutput, ToolError> {
        let view_name = args.str("view").unwrap_or("off");
        let view = VfxDebugView::from_setting(view_name).ok_or_else(|| {
            ToolError::invalid("/view", "off, overdraw, emitter_bounds or budgets")
        })?;
        let system = match args.str("effect") {
            Some(name) => self.effect(name)?,
            None => VfxSystem::example().map_err(|e| ToolError::failed(e.to_string()))?,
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
        let feature = VfxFeature::new();
        let vfx = feature.vfx();
        r.add_feature(Box::new(feature)).map_err(|e| failed(&e))?;
        vfx.set_debug_view(view);
        let id = vfx.load(&system).map_err(|e| failed(&e))?;
        vfx.spawn(SpawnVfx::new(id, WorldPos::ORIGIN, seed))
            .map_err(|e| failed(&e))?;
        // Far enough back to hold the authored bounds.
        let distance = (system.bounds_m.max(0.5) as f64 * 2.5).max(2.0);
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
            "effect": system.name,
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
                "The built-in example effect and the .mvfx files in content/vfx/: each effect's category, authored bounds and emitters with their particle caps, spawn schedule, longest life and bounds, and the files that do not load.",
                Permission::AssetRead,
            ),
            ToolDesc::new(
                "vfx_spawn",
                "Spawn an effect in a session",
                "Admits an effect into the session's effect world at a position (default the origin) with a seed and importance: it starts at LOD 0, at LOD 1 over budget, or is culled. The world does not simulate particles, so the effect holds its budget until vfx_stop.",
                Permission::WorldWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session,
                    "effect": { "type": "string", "minLength": 1 },
                    "position": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "seed": { "type": "integer", "minimum": 0 },
                    "importance": { "enum": ["normal", "local_player", "critical"] }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSurface, Sessions};
    use euc_agent_surface::{Grants, Registry};

    const SPARKS: &str = "(version: 1, name: \"sparks\", category: Impacts, bounds_m: 1.0, \
        emitters: [(name: \"e\", max_particles: 4096, modules: [SpawnBurst(at_s: 0.0, count: \
        64), Lifetime(min_s: 0.5, max_s: 1.0), ShapeSphere(radius_m: 0.1)])])";

    fn setup(name: &str, grants: Grants) -> (Registry, PathBuf) {
        let root = std::env::temp_dir().join(format!("euc_vfx_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(VFX_DIR)).unwrap();
        fs::write(root.join(VFX_DIR).join("sparks.mvfx"), SPARKS).unwrap();
        fs::write(root.join(VFX_DIR).join("broken.mvfx"), "(version: 9)").unwrap();
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(grants);
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry.register(VfxSurface::new(&root, sessions)).unwrap();
        (registry, root)
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    fn open(registry: &mut Registry) -> String {
        call(registry, "session_open", json!({})).unwrap()["session"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn effects_are_listed_from_the_project() {
        let (mut reg, _) = setup("list", Grants::read_only());
        let out = call(&mut reg, "vfx_list_effects", json!({})).unwrap();
        let names: Vec<&str> = out["effects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["example_fountain", "sparks"]);
        assert_eq!(out["errors"].as_array().unwrap().len(), 1);
        let sparks = &out["effects"][1];
        assert_eq!(sparks["category"], "impacts");
        assert_eq!(sparks["emitters"][0]["bursts"][0]["count"], 64);
    }

    #[test]
    fn spawns_hold_budget_until_stopped_and_need_world_write() {
        let (mut reg, _) = setup("spawn", Grants::all());
        let session = open(&mut reg);
        let spawned = call(
            &mut reg,
            "vfx_spawn",
            json!({ "session": session, "effect": "sparks", "position": [1, 2, 3] }),
        )
        .unwrap();
        assert_eq!(spawned["state"], "running");
        assert_eq!(spawned["lod"], 0);
        let instance = spawned["instance"].as_u64().unwrap();
        let active = call(&mut reg, "vfx_list_active", json!({ "session": session })).unwrap();
        assert_eq!(active["active"][0]["instance"], instance);
        let emitter = &active["active"][0]["emitters"][0];
        assert!(emitter["min"][1].as_f64().unwrap() < 2.0);
        let budgets = call(&mut reg, "vfx_get_budgets", json!({ "session": session })).unwrap();
        let rows = budgets["rows"].as_array().unwrap();
        let impacts = rows.iter().find(|r| r["name"] == "impacts").unwrap();
        assert_eq!(impacts["used"], 4096);
        call(
            &mut reg,
            "vfx_stop",
            json!({ "session": session, "instance": instance }),
        )
        .unwrap();
        let budgets = call(&mut reg, "vfx_get_budgets", json!({ "session": session })).unwrap();
        let rows = budgets["rows"].as_array().unwrap();
        assert_eq!(
            rows.iter().find(|r| r["name"] == "impacts").unwrap()["used"],
            0
        );
        assert!(call(
            &mut reg,
            "vfx_stop",
            json!({ "session": session, "instance": instance })
        )
        .is_err());
        assert!(call(
            &mut reg,
            "vfx_spawn",
            json!({ "session": "nope", "effect": "sparks" })
        )
        .is_err());
        assert!(call(
            &mut reg,
            "vfx_spawn",
            json!({ "session": session, "effect": "missing" })
        )
        .is_err());

        let (mut readers, _) = setup(
            "spawn_ro",
            Grants::only([Permission::SessionManage, Permission::WorldRead]),
        );
        let session = open(&mut readers);
        let denied = call(
            &mut readers,
            "vfx_spawn",
            json!({ "session": session, "effect": "sparks" }),
        );
        assert!(denied.is_err());
    }

    #[test]
    fn a_capture_is_a_png_of_the_debug_view() {
        if Device::headless().is_err() {
            return;
        }
        let (mut reg, _) = setup("capture", Grants::all());
        let out = reg
            .call(
                "vfx_capture",
                &json!({ "view": "emitter_bounds", "frames": 3 }),
                &CallContext::new("test"),
            )
            .unwrap();
        assert_eq!(out.value["view"], "emitter_bounds");
        assert_eq!(out.value["running"], 1);
        assert!(!out.value["emitters"].as_array().unwrap().is_empty());
        assert_eq!(&out.images[0].bytes[..4], b"\x89PNG");
        assert!(call(&mut reg, "vfx_capture", json!({ "view": "lens" })).is_err());
    }
}
