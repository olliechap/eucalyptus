//! `light_*`: the lights in a headless session, the shadow and GI settings, and the lighting
//! feature's GPU pass timings (LGT-01).
//!
//! `light_list` reads the light components of a session's world. `light_get_settings` gives the
//! lighting settings of a quality tier with the shadow biases. `light_pass_timings` renders a
//! small built-in scene through the lighting feature on this machine's adapter and returns its
//! GPU milliseconds per pass; on a software adapter they say nothing about a frame budget.

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Entity, World};
use euc_lighting::{
    DirectionalLight, LightCommon, LightDesc, LightMobility, LightingFeature, LightingSettings,
    PointLight, ShadowBias, SkyLight, SpotLight,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, QualityTier, Renderer, RendererDesc, View,
    ViewId, SHADOW_CONSTANT_BIAS, SHADOW_SLOPE_BIAS,
};
use euc_rhi::{Device, DeviceType, RhiError};
use serde_json::{json, Value};

use crate::sessions::{entity_id, lock, session_arg, SharedSessions};

/// Most frames `light_pass_timings` renders.
pub const MAX_TIMING_FRAMES: u64 = 30;

/// Reads lights, lighting settings and lighting pass timings.
pub struct LightSurface(pub SharedSessions);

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
            "entity": entity_id(e),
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
        vec![
            ToolDesc::new(
                "light_list",
                "List lights",
                "The light entities in a session's world in entity order: kind (point, spot, directional, sky), intensity and its unit (lumens, lux, or the sky's scale), mobility, whether it casts shadows, and its position when it has a WorldTransform.",
                Permission::WorldRead,
            )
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
            .input(json!({
                "type": "object",
                "properties": {
                    "frames": { "type": "integer", "minimum": 1, "maximum": MAX_TIMING_FRAMES },
                    "tier": tier_arg()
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
            "light_list" => {
                let mut sessions = lock(&self.0);
                let id = args.required_str("session")?;
                let session = sessions.session(id)?;
                let limit = args.u64("limit").unwrap_or(100) as usize;
                json!({ "session": id, "lights": list(&session.world, limit) })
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

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn lights_in_a_session_are_listed_in_entity_order() {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry.register(LightSurface(sessions.clone())).unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        let empty = call(&mut registry, "light_list", json!({ "session": "s1" })).unwrap();
        assert_eq!(empty["lights"], json!([]));
        {
            let mut open = lock(&sessions);
            let world = &mut open.session("s1").unwrap().world;
            let lamp = world.spawn();
            world.insert(lamp, PointLight::default()).unwrap();
            world
                .insert(lamp, WorldTransform::at(at(1.0, 2.0, 3.0)))
                .unwrap();
            world
                .insert(
                    lamp,
                    LightCommon {
                        casts_shadows: false,
                        mobility: LightMobility::Static,
                        ..LightCommon::default()
                    },
                )
                .unwrap();
            let sun = world.spawn();
            world
                .insert(
                    sun,
                    DirectionalLight {
                        illuminance_lux: 50_000.0,
                        ..DirectionalLight::default()
                    },
                )
                .unwrap();
            let sky = world.spawn();
            world.insert(sky, SkyLight::default()).unwrap();
        }
        let listed = call(&mut registry, "light_list", json!({ "session": "s1" })).unwrap();
        let lights = listed["lights"].as_array().unwrap();
        let kinds: Vec<_> = lights.iter().map(|l| l["kind"].clone()).collect();
        assert_eq!(kinds, [json!("point"), json!("directional"), json!("sky")]);
        assert_eq!(lights[0]["unit"], "lm");
        assert_eq!(lights[0]["shadows"], false);
        assert_eq!(lights[0]["mobility"], "static");
        assert_eq!(lights[0]["position"], json!([1.0, 2.0, 3.0]));
        assert_eq!(lights[1]["intensity"], 50_000.0);
        assert_eq!(lights[1]["unit"], "lx");
        assert_eq!(lights[1]["shadows"], true);
        assert!(lights[1]["position"].is_null());
        let one = call(
            &mut registry,
            "light_list",
            json!({ "session": "s1", "limit": 1 }),
        )
        .unwrap();
        assert_eq!(one["lights"].as_array().unwrap().len(), 1);
        let err = call(&mut registry, "light_list", json!({ "session": "s7" })).unwrap_err();
        assert!(err.to_string().contains("s7"), "{err}");
    }

    #[test]
    fn settings_follow_the_tier_and_report_both_biases() {
        let mut registry = Registry::new(Grants::read_only());
        registry
            .register(LightSurface(Sessions::sandbox()))
            .unwrap();
        let high = call(&mut registry, "light_get_settings", json!({})).unwrap();
        assert_eq!(high["tier"], "high");
        assert_eq!(high["shadow"]["cascades"], 4);
        assert_eq!(
            high["shadow"]["raster_bias"]["slope_scale"],
            f64::from(SHADOW_SLOPE_BIAS)
        );
        assert_eq!(high["gi"]["method"], "screen");
        let low = call(
            &mut registry,
            "light_get_settings",
            json!({ "tier": "low" }),
        )
        .unwrap();
        assert_eq!(low["shadow"]["resolution"], 1024);
        assert_eq!(low["gi"]["method"], "baked");
        let err = call(
            &mut registry,
            "light_get_settings",
            json!({ "tier": "extreme" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("tier"), "{err}");
    }

    #[test]
    fn pass_timings_name_the_lighting_passes() {
        let mut registry = Registry::new(Grants::read_only());
        registry
            .register(LightSurface(Sessions::sandbox()))
            .unwrap();
        let out = match call(
            &mut registry,
            "light_pass_timings",
            json!({ "frames": 2, "tier": "low" }),
        ) {
            Ok(out) => out,
            Err(err) if err.to_string().contains("no GPU adapter") => return,
            Err(err) => panic!("{err}"),
        };
        assert_eq!(out["frames"], 2);
        assert!(out["software"].is_boolean());
        assert_eq!(out["tier"], "low");
        let passes = out["passes"].as_array().unwrap();
        if out["timestamps"] == true {
            assert!(!passes.is_empty(), "{out}");
            for pass in passes {
                assert!(pass["mean_ms"].as_f64().unwrap() >= 0.0, "{pass}");
            }
            assert!(
                passes
                    .iter()
                    .any(|p| p["pass"].as_str().unwrap().contains("shadow")),
                "{out}"
            );
        }
        let err = call(&mut registry, "light_pass_timings", json!({ "frames": 99 })).unwrap_err();
        assert!(err.to_string().contains("frames"), "{err}");
    }
}
