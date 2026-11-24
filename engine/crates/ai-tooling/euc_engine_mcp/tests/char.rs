//! The `char_*` surface over this server's sessions (CHAR-06). The expected responses are
//! written out in full here: they are the tools' goldens.

use std::sync::Arc;

use euc_agent_surface::session::SessionAccess;
use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_char_render::{CharacterMeshId, CharacterPose, SkinnedCharacter, CHAR_VIEW_SIZE};
use euc_ecs::World;
use euc_engine_mcp::{CharSurface, SessionSurface, Sessions, SharedSessions};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_renderer::MaterialId;
use serde_json::{json, Value};

fn setup(grants: Grants) -> (Registry, SharedSessions) {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(grants);
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry
        .register(CharSurface::new(sessions.clone()))
        .unwrap();
    (registry, sessions)
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

#[test]
fn characters_in_a_session_are_listed_in_entity_order() {
    let (mut registry, sessions) = setup(Grants::all());
    call(&mut registry, "session_open", json!({})).unwrap();
    let empty = call(&mut registry, "char_list", json!({ "session": "s1" })).unwrap();
    assert_eq!(empty, json!({ "session": "s1", "characters": [] }));
    let access: Arc<dyn SessionAccess> = sessions.clone();
    let (hero, extra) = access
        .with_session("s1", |session| {
            let world = session.get_mut::<World>().unwrap();
            let hero = world.spawn();
            world
                .insert(
                    hero,
                    SkinnedCharacter::new(CharacterMeshId(0), MaterialId(1)),
                )
                .unwrap();
            world
                .insert(
                    hero,
                    WorldTransform::at(WorldPos(DVec3::new(1.0, 0.0, -2.0))),
                )
                .unwrap();
            world
                .insert(
                    hero,
                    CharacterPose {
                        rows: vec![[0.0; 12]; 3],
                    },
                )
                .unwrap();
            let extra = world.spawn();
            world
                .insert(
                    extra,
                    SkinnedCharacter {
                        scale: Vec3::new(2.0, 2.0, 2.0),
                        cast_shadow: false,
                        fade: 0.5,
                        ..SkinnedCharacter::new(CharacterMeshId(4), MaterialId(1))
                    },
                )
                .unwrap();
            Ok((hero.to_bits(), extra.to_bits()))
        })
        .unwrap();
    let out = call(&mut registry, "char_list", json!({ "session": "s1" })).unwrap();
    assert_eq!(
        out,
        json!({
            "session": "s1",
            "characters": [
                {
                    "entity": hero, "mesh": 0, "position": [1.0, 0.0, -2.0],
                    "scale": [1.0, 1.0, 1.0], "fade": 0.0, "cast_shadow": true,
                    "joints": 3, "lod": "full"
                },
                {
                    "entity": extra, "mesh": 4, "position": null,
                    "scale": [2.0, 2.0, 2.0], "fade": 0.5, "cast_shadow": false,
                    "joints": 0, "lod": "full"
                }
            ]
        })
    );
    let one = call(
        &mut registry,
        "char_list",
        json!({ "session": "s1", "limit": 1 }),
    )
    .unwrap();
    assert_eq!(one["characters"].as_array().unwrap().len(), 1);
    let missing = call(&mut registry, "char_list", json!({ "session": "s9" })).unwrap_err();
    assert!(missing.to_string().contains("s9"), "{missing}");
}

#[test]
fn tools_declare_their_permissions() {
    let (registry, _) = setup(Grants::all());
    let tools = registry.tools();
    let permission = |name: &str| {
        tools
            .iter()
            .find(|t| t.name == name)
            .map(|t| t.permission)
            .unwrap()
    };
    assert_eq!(permission("char_list"), Permission::WorldRead);
    assert_eq!(permission("char_capture"), Permission::Capture);
    // A client granted only world reads may list but not capture.
    let (mut world_read, _) = setup(Grants::only([Permission::WorldRead]));
    assert!(call(&mut world_read, "char_capture", json!({})).is_err());
}

#[test]
fn the_capture_shows_dual_quaternions_keeping_the_twisted_arm() {
    let (mut registry, _) = setup(Grants::all());
    let out = match call(&mut registry, "char_capture", json!({ "twist_deg": 170 })) {
        Ok(out) => out,
        Err(e) if e.to_string().contains("no GPU adapter") => {
            // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
            assert!(!euc_rhi::gpu_required(), "{e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let linear = out["arms"][0]["middle_ring_ratio"].as_f64().unwrap();
    let dq = out["arms"][1]["middle_ring_ratio"].as_f64().unwrap();
    assert!(linear < 0.75, "{linear}");
    assert!((dq - 1.0).abs() < 0.01, "{dq}");
    assert_eq!(
        json!({
            "twist_deg": out["twist_deg"],
            "width": out["width"],
            "height": out["height"],
            "methods": out["methods"],
            "arm_methods": [out["arms"][0]["method"], out["arms"][1]["method"]],
            "drawn": out["drawn"],
            "characters": out["characters"],
            "skinned_vertices": out["skinned_vertices"]
        }),
        json!({
            "twist_deg": 170.0,
            "width": CHAR_VIEW_SIZE,
            "height": CHAR_VIEW_SIZE,
            "methods": ["linear", "dualquat"],
            "arm_methods": ["linear", "dualquat"],
            "drawn": [{ "view": 0, "characters": 2 }],
            "characters": 2,
            "skinned_vertices": 264
        })
    );
}
