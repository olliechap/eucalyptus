//! The `nav_*` surface over this server's sessions (NAV-03, NAV-13).

use std::path::{Path, PathBuf};

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::{NavSurface, PhysicsSurface, SessionSurface, Sessions};
use euc_knowledge::settings::{config_dir, load_catalogue, save_value};
use euc_knowledge::MODULES_DIR;
use euc_nav::NavSettings;
use euc_reflect::settings::{Scope, SettingValue};
use serde_json::{json, Value};

/// A project holding navigation's settings catalogue, with `values` saved in its config.
fn project(name: &str, values: &[(&str, SettingValue)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("euc_nav_mcp_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let modules = root.join(MODULES_DIR).join("game-ai");
    std::fs::create_dir_all(&modules).unwrap();
    let spec = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join(MODULES_DIR)
        .join("game-ai/navigation.settings.ron");
    std::fs::copy(spec, modules.join("navigation.settings.ron")).unwrap();
    let catalogue = load_catalogue(&root).unwrap().catalogue;
    let config = root.join(config_dir(Scope::Project, None).unwrap());
    for (key, value) in values {
        save_value(&config, &catalogue, key, Some(value.clone())).unwrap();
    }
    root
}

fn registry(root: &Path) -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry
        .register(PhysicsSurface::new(sessions.clone()))
        .unwrap();
    registry.register(NavSurface::new(root, sessions)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// A 40 by 20 m floor with a wall across its middle that leaves a gap at the north end.
fn level(registry: &mut Registry) {
    for (size, at) in [
        ([20.0, 0.5, 10.0], [20.0, -0.5, 10.0]),
        ([0.5, 2.0, 7.0], [20.0, 2.0, 7.0]),
    ] {
        call(
            registry,
            "physics_spawn_test_body",
            json!({ "session": "s1", "shape": "box", "size": size, "at": at, "kind": "static" }),
        )
        .unwrap();
    }
    call(
        registry,
        "session_step",
        json!({ "session": "s1", "ticks": 1 }),
    )
    .unwrap();
}

#[test]
fn bake_then_path_around_a_wall() {
    let root = project("path", &[]);
    let mut registry = registry(&root);
    call(&mut registry, "session_open", json!({})).unwrap();
    level(&mut registry);
    let err = call(&mut registry, "nav_validate", json!({ "session": "s1" })).unwrap_err();
    assert!(err.to_string().contains("nav_bake"), "{err}");

    let baked = call(
        &mut registry,
        "nav_bake",
        json!({ "session": "s1", "min": [-1.0, -2.0, -1.0], "max": [41.0, 6.0, 21.0] }),
    )
    .unwrap();
    assert_eq!(baked["triangles"], 24, "two boxes of twelve triangles");
    assert!(baked["polys"].as_u64().unwrap() > 0, "{baked}");
    assert_eq!(
        baked["partition"], "watershed",
        "bakes use the cook partition"
    );
    assert_eq!(baked["tile_size_m"], 32.0);

    let checked = call(&mut registry, "nav_validate", json!({ "session": "s1" })).unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["polys"], baked["polys"]);

    let tiles = call(&mut registry, "nav_dump_tiles", json!({ "session": "s1" })).unwrap();
    assert_eq!(
        tiles["tiles"].as_array().unwrap().len() as u64,
        baked["tiles"]
    );
    assert!(tiles["components"].as_u64().unwrap() >= 1, "{tiles}");

    let path = call(
        &mut registry,
        "nav_find_path",
        json!({ "session": "s1", "from": [5.0, 0.0, 5.0], "to": [35.0, 0.0, 5.0] }),
    )
    .unwrap();
    assert_eq!(path["status"], "complete", "{path}");
    assert_eq!(
        path["slice_max_nodes"],
        NavSettings::default().slice_max_nodes
    );
    let waypoints = path["waypoints"].as_array().unwrap();
    assert!(waypoints.len() >= 3, "the path turns at the wall: {path}");
    let north = waypoints
        .iter()
        .any(|w| w["pos"][2].as_f64().unwrap() > 13.5);
    assert!(
        north,
        "the path goes through the gap at the north end: {path}"
    );
    assert!(path["cost"].as_f64().unwrap() > 30.0);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn project_settings_reach_the_bake_and_the_queries() {
    let root = project(
        "settings",
        &[
            ("nav.tile_size_m", SettingValue::Int(16)),
            ("nav.slice_max_nodes", SettingValue::Int(64)),
        ],
    );
    let mut registry = registry(&root);
    call(&mut registry, "session_open", json!({})).unwrap();
    level(&mut registry);
    let baked = call(
        &mut registry,
        "nav_bake",
        json!({ "session": "s1", "min": [-1.0, -2.0, -1.0], "max": [41.0, 6.0, 21.0] }),
    )
    .unwrap();
    assert_eq!(baked["tile_size_m"], 16.0);
    assert!(baked["tiles"].as_u64().unwrap() >= 6, "{baked}");
    let checked = call(&mut registry, "nav_validate", json!({ "session": "s1" })).unwrap();
    assert_eq!(checked["ok"], true, "tile borders stitch: {checked}");
    let path = call(
        &mut registry,
        "nav_find_path",
        json!({ "session": "s1", "from": [5.0, 0.0, 5.0], "to": [35.0, 0.0, 5.0] }),
    )
    .unwrap();
    assert_eq!(path["status"], "complete", "{path}");
    assert_eq!(path["slice_max_nodes"], 64);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn bake_needs_physics_and_valid_bounds() {
    let mut registry = registry(Path::new("/nonexistent"));
    call(&mut registry, "session_open", json!({})).unwrap();
    let args = json!({ "session": "s1", "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0] });
    let err = call(&mut registry, "nav_bake", args).unwrap_err();
    assert!(err.to_string().contains("physics_spawn_test_body"), "{err}");
    level(&mut registry);
    let err = call(
        &mut registry,
        "nav_bake",
        json!({ "session": "s1", "min": [5.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0] }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("max above min"), "{err}");
}
