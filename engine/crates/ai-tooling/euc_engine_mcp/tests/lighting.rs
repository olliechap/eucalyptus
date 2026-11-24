//! The `light_*` surface over this server's sessions (LGT-01, LGT-13).

use std::sync::Arc;

use euc_agent_surface::session::SessionAccess;
use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_ecs::World;
use euc_engine_mcp::{LightSurface, SessionSurface, Sessions};
use euc_lighting::{DirectionalLight, LightCommon, LightMobility, PointLight, SkyLight};
use euc_math::{DVec3, WorldPos};
use euc_physics::WorldTransform;
use euc_renderer::SHADOW_SLOPE_BIAS;
use serde_json::{json, Value};

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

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
    registry
        .register(LightSurface::new(sessions.clone()))
        .unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    let empty = call(&mut registry, "light_list", json!({ "session": "s1" })).unwrap();
    assert_eq!(empty["lights"], json!([]));
    let access: Arc<dyn SessionAccess> = sessions.clone();
    access
        .with_session("s1", |session| {
            let world = session.get_mut::<World>().unwrap();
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
            Ok(())
        })
        .unwrap();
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
        .register(LightSurface::new(Sessions::sandbox()))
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
        .register(LightSurface::new(Sessions::sandbox()))
        .unwrap();
    let out = match call(
        &mut registry,
        "light_pass_timings",
        json!({ "frames": 2, "tier": "low" }),
    ) {
        Ok(out) => out,
        Err(err) if err.to_string().contains("no GPU adapter") => {
            // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
            assert!(!euc_rhi::gpu_required(), "{err}");
            return;
        }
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
