//! The `vfx_*` surface over this server's sessions (VFX-02, VFX-16).

use std::fs;
use std::path::PathBuf;

use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_engine_mcp::{SessionSurface, Sessions, VfxSurface};
use euc_rhi::Device;
use euc_vfx::VFX_DIR;
use serde_json::{json, Value};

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
fn spawn_sets_user_parameters() {
    let (mut reg, root) = setup("params", Grants::all());
    fs::write(
        root.join(VFX_DIR).join("volume.mvfx"),
        euc_vfx::EXAMPLE_VOLUME_EFFECT,
    )
    .unwrap();
    let listed = call(&mut reg, "vfx_list_effects", json!({})).unwrap();
    let volume = listed["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "volume.example")
        .unwrap()
        .clone();
    assert_eq!(volume["params"][0]["name"], "volume_extent");
    assert_eq!(volume["params"][0]["type"], "vec3");
    assert_eq!(volume["params"][0]["settable"], true);
    assert_eq!(listed["effects"][0]["params"], json!([]));

    let session = open(&mut reg);
    let spawned = call(
        &mut reg,
        "vfx_spawn",
        json!({ "session": session, "effect": "volume.example", "params": {"volume_extent": [2.0, 1.0, 3.0]} }),
    )
    .unwrap();
    assert_eq!(spawned["state"], "running");
    assert_eq!(spawned["params"]["volume_extent"], json!([2.0, 1.0, 3.0]));
    // Unknown names and wrong shapes are refused, naming the parameter.
    for params in [
        json!({"nope": 1.0}),
        json!({"volume_extent": 1.0}),
        json!({"volume_extent": [1.0, 2.0]}),
    ] {
        let err = call(
            &mut reg,
            "vfx_spawn",
            json!({ "session": session, "effect": "volume.example", "params": params }),
        )
        .unwrap_err();
        assert!(format!("{err:?}").contains("/params/"), "{err:?}");
    }
}

#[test]
fn a_capture_is_a_png_of_the_debug_view() {
    if Device::headless_for_test().is_none() {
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
