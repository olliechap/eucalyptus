//! The `anim_*` surface over this server's sessions (ANIM-02, ANIM-15).

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::{AnimSurface, EcsSurface, SessionSurface, Sessions};
use serde_json::{json, Value};

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

fn registry() -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(EcsSurface(sessions.clone())).unwrap();
    registry.register(AnimSurface::new(sessions)).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    registry
}

#[test]
fn params_drive_the_graph_and_state_reads_back() {
    let mut registry = registry();
    let spawned = call(&mut registry, "anim_spawn_demo", json!({ "session": "s1" })).unwrap();
    assert_eq!(spawned["installed_systems"], true);
    let entity = spawned["entity"].as_str().unwrap().to_string();
    assert_eq!(spawned["state"]["graph"], "walker");
    assert_eq!(spawned["state"]["machines"][0]["state"], "moves");

    let listed = call(&mut registry, "anim_list", json!({ "session": "s1" })).unwrap();
    assert_eq!(listed["entities"][0]["entity"], entity.as_str());

    let set = call(
        &mut registry,
        "anim_set_param",
        json!({ "session": "s1", "entity": entity, "name": "still", "value": true }),
    )
    .unwrap();
    assert_eq!(
        set["params"][1]["value"],
        json!({ "variant": "Bool", "payload": { "0": true } })
    );
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s1", "ticks": 3 }),
    )
    .unwrap();
    let state = call(
        &mut registry,
        "anim_get_state",
        json!({ "session": "s1", "entity": entity }),
    )
    .unwrap();
    assert_eq!(state["machines"][0]["state"], "still");
    assert!(state["machines"][0]["crossfade"].as_f64().unwrap() < 1.0);

    let wrong = call(
        &mut registry,
        "anim_set_param",
        json!({ "session": "s1", "entity": entity, "name": "speed", "value": "fast" }),
    )
    .unwrap_err();
    assert!(wrong.to_string().contains("a number"), "{wrong}");
    let missing = call(
        &mut registry,
        "anim_set_param",
        json!({ "session": "s1", "entity": entity, "name": "jump", "value": true }),
    )
    .unwrap_err();
    assert!(missing.to_string().contains("speed, still"), "{missing}");
    let plain = call(&mut registry, "ecs_spawn", json!({ "session": "s1" })).unwrap();
    let err = call(
        &mut registry,
        "anim_get_state",
        json!({ "session": "s1", "entity": plain["entity"] }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("anim_list"), "{err}");
}

#[test]
fn pose_dump_and_debug_lines_follow_the_skeleton() {
    let mut registry = registry();
    let spawned = call(
        &mut registry,
        "anim_spawn_demo",
        json!({ "session": "s1", "position": [2.0, 0.0, 0.0] }),
    )
    .unwrap();
    let entity = spawned["entity"].as_str().unwrap().to_string();
    call(
        &mut registry,
        "anim_set_param",
        json!({ "session": "s1", "entity": entity, "name": "speed", "value": 1.4 }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s1", "ticks": 10 }),
    )
    .unwrap();
    let pose = call(
        &mut registry,
        "anim_dump_pose",
        json!({ "session": "s1", "entity": entity }),
    )
    .unwrap();
    let joints = pose["joints"].as_array().unwrap();
    assert_eq!(joints.len(), 10);
    assert_eq!(joints[0]["joint"], "root");
    assert!(joints[0]["parent"].is_null());
    assert_eq!(joints[2]["parent"], "pelvis");
    assert_eq!(pose["pose_hash"].as_str().unwrap().len(), 16);
    let again = call(
        &mut registry,
        "anim_dump_pose",
        json!({ "session": "s1", "entity": entity }),
    )
    .unwrap();
    assert_eq!(again["palette_hash"], pose["palette_hash"]);

    let lines = call(
        &mut registry,
        "anim_debug_lines",
        json!({ "session": "s1", "entity": entity }),
    )
    .unwrap();
    let bones = lines["skeleton"].as_array().unwrap();
    assert_eq!(bones.len(), 9);
    // The demo stands at x = 2: its bones are drawn there.
    let x = bones[0][0][0].as_f64().unwrap();
    assert!((x - 2.0).abs() < 0.5, "{x}");
    assert_eq!(
        lines["ik_goals"],
        json!([]),
        "no physics, so nothing to plant on"
    );
}
