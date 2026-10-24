//! The `physics_*` surface over this server's sessions (PHYS-01, PHYS-15).

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::{PhysicsSurface, SessionSurface, Sessions};
use serde_json::{json, Value};

fn registry() -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(PhysicsSurface::new(sessions)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

#[test]
fn a_body_falls_onto_the_floor_and_answers_rays() {
    let mut registry = registry();
    call(&mut registry, "session_open", json!({})).unwrap();
    let stats = call(&mut registry, "physics_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(stats["enabled"], false);
    let err = call(
        &mut registry,
        "physics_snapshot",
        json!({ "session": "s1" }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("physics_spawn_test_body"), "{err}");

    call(
        &mut registry,
        "physics_spawn_test_body",
        json!({ "session": "s1", "shape": "box", "size": [20.0, 0.5, 20.0], "at": [0.0, -0.5, 0.0], "kind": "static" }),
    )
    .unwrap();
    let ball = call(
        &mut registry,
        "physics_spawn_test_body",
        json!({ "session": "s1", "shape": "sphere", "size": [0.5, 0.5, 0.5], "at": [0.0, 3.0, 0.0] }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s1", "ticks": 120 }),
    )
    .unwrap();

    let stats = call(&mut registry, "physics_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(stats["enabled"], true);
    assert_eq!(stats["bodies"]["dynamic"], 1);
    assert_eq!(stats["bodies"]["static"], 1);
    assert_eq!(stats["colliders"], 2);
    assert_eq!(stats["tick"], 120);
    assert_eq!(stats["max_active_bodies"], 20_000);

    let snapshot = call(
        &mut registry,
        "physics_snapshot",
        json!({ "session": "s1" }),
    )
    .unwrap();
    assert_eq!(snapshot["hash"], stats["hash"]);
    let bodies = snapshot["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2);
    let dynamic = bodies.iter().find(|b| b["kind"] == "dynamic").unwrap();
    assert_eq!(dynamic["entity"], ball["entity"]);
    let y = dynamic["position"][1].as_f64().unwrap();
    assert!((y - 0.5).abs() < 0.05, "the ball rests on the floor at {y}");

    let hit = call(
        &mut registry,
        "physics_raycast",
        json!({ "session": "s1", "origin": [0.0, 10.0, 0.0], "dir": [0.0, -1.0, 0.0], "max_dist": 50.0 }),
    )
    .unwrap();
    assert_eq!(hit["entity"], ball["entity"]);
    let top = hit["position"][1].as_f64().unwrap();
    assert!((top - 1.0).abs() < 0.05, "{hit}");
    let miss = call(
        &mut registry,
        "physics_raycast",
        json!({ "session": "s1", "origin": [0.0, 10.0, 0.0], "dir": [0.0, 1.0, 0.0], "max_dist": 50.0 }),
    )
    .unwrap();
    assert!(miss.is_null());
    let err = call(
        &mut registry,
        "physics_raycast",
        json!({ "session": "s1", "origin": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 0.0], "max_dist": 1.0 }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("non-zero"), "{err}");
}

#[test]
fn the_same_spawns_and_steps_give_the_same_physics_hash() {
    let run = || {
        let mut registry = registry();
        call(&mut registry, "session_open", json!({})).unwrap();
        for i in 0..4 {
            call(
                &mut registry,
                "physics_spawn_test_body",
                json!({ "session": "s1", "shape": "box", "at": [f64::from(i) * 0.3, 1.0 + f64::from(i) * 1.1, 0.0], "velocity": [1.0, 0.0, 0.0] }),
            )
            .unwrap();
        }
        call(
            &mut registry,
            "session_step",
            json!({ "session": "s1", "ticks": 60 }),
        )
        .unwrap();
        call(
            &mut registry,
            "physics_snapshot",
            json!({ "session": "s1" }),
        )
        .unwrap()
    };
    let (a, b) = (run(), run());
    assert_eq!(a, b);
    assert_eq!(a["tick"], 60);
}

#[test]
fn engine_registry_lists_the_physics_namespace() {
    let root = std::env::temp_dir().join("euc_engine_mcp_physics_namespaces");
    let mut registry = euc_engine_mcp::engine_registry(&root, Grants::all()).unwrap();
    let namespaces = call(&mut registry, "surface_namespaces", json!({})).unwrap();
    let physics = namespaces["namespaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|namespace| namespace["name"] == "physics")
        .expect("physics is listed");
    assert_eq!(physics["tools"], 4);
    // Read-only grants still read and spawn: sessions live in memory.
    let mut read_only = Registry::new(Grants::read_only());
    read_only
        .register(PhysicsSurface::new(Sessions::sandbox()))
        .unwrap();
    let err = call(&mut read_only, "physics_stats", json!({ "session": "s9" })).unwrap_err();
    assert!(err.to_string().contains("session_open"), "{err}");
}
