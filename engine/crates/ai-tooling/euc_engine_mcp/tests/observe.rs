//! A player's pawn moved by injected input, and `session_observe`, the bots' view (VER-11).

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::{EcsSurface, InputSurface, SessionSurface, Sessions};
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
    registry.register(InputSurface::new(sessions)).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    registry
}

fn spawn(registry: &mut Registry, components: Value) -> String {
    let spawned = call(
        registry,
        "ecs_spawn",
        json!({ "session": "s1", "components": components }),
    )
    .unwrap();
    spawned["entity"].as_str().unwrap().to_string()
}

#[test]
fn a_pawn_moves_with_its_players_input_and_observes_the_world() {
    let mut registry = registry();
    spawn(
        &mut registry,
        json!({ "Pawn": { "player": 1 }, "Transform": {}, "Velocity": {} }),
    );
    let near = spawn(
        &mut registry,
        json!({ "Name": "crate", "Transform": { "translation": [3, 0, 0] }, "Velocity": { "linear": [0, 0, 2] } }),
    );
    spawn(
        &mut registry,
        json!({ "Name": "far tower", "Transform": { "translation": [500, 0, 0] } }),
    );
    spawn(
        &mut registry,
        json!({ "Objective": { "id": "reach.door", "target": [10, 0, 0], "reachable": true } }),
    );

    // Full stick along +X for a second at the default 4 m/s.
    call(
        &mut registry,
        "input_inject",
        json!({ "session": "s1", "player": 1, "actions": { "sandbox.move": [1.0, 0.0] } }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s1", "ticks": 60 }),
    )
    .unwrap();

    let seen = call(
        &mut registry,
        "session_observe",
        json!({ "session": "s1", "player": 1 }),
    )
    .unwrap();
    assert_eq!(seen["tick"], 60);
    let x = seen["pose"][0].as_f64().unwrap();
    assert!((x - 4.0).abs() < 0.05, "{seen}");
    assert_eq!(seen["velocity"], json!([4.0, 0.0, 0.0]));
    // The crate is in sight, the tower is past the radius.
    let visible = seen["visible"].as_array().unwrap();
    assert_eq!(visible.len(), 1, "{seen}");
    assert_eq!(visible[0]["entity"], json!(near));
    assert_eq!(visible[0]["kind"], "crate");
    assert_eq!(seen["objectives"][0]["id"], "reach.door");
    assert_eq!(seen["objectives"][0]["reachable"], true);
    // Bots get no privileged fields unless asked as an oracle.
    assert!(seen.get("oracle").is_none());

    let oracle = call(
        &mut registry,
        "session_observe",
        json!({ "session": "s1", "player": 1, "oracle": true }),
    )
    .unwrap();
    let bodies = oracle["oracle"]["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{oracle}");
    assert_eq!(bodies[0][1], 2.0);

    // Player 0 has no pawn, and the call says how to make one.
    let missing = call(
        &mut registry,
        "session_observe",
        json!({ "session": "s1", "player": 0 }),
    )
    .unwrap_err();
    assert!(matches!(missing, ToolError::NotFound { .. }), "{missing}");
}

#[test]
fn a_restore_puts_the_pawn_back_and_input_follows_the_tick() {
    let mut registry = registry();
    spawn(
        &mut registry,
        json!({ "Pawn": {}, "Transform": {}, "Velocity": {} }),
    );
    let snap = call(
        &mut registry,
        "session_snapshot",
        json!({ "session": "s1" }),
    )
    .unwrap();
    call(
        &mut registry,
        "input_inject",
        json!({ "session": "s1", "actions": { "sandbox.move": [0.0, 1.0] }, "ticks": 30 }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s1", "ticks": 30 }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_restore",
        json!({ "session": "s1", "snapshot": snap["snapshot"] }),
    )
    .unwrap();
    // Back at tick 0, the frames queued for ticks 0 to 29 are replaced: now along -X.
    call(
        &mut registry,
        "input_inject",
        json!({ "session": "s1", "actions": { "sandbox.move": [-1.0, 0.0] }, "ticks": 30 }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s1", "ticks": 30 }),
    )
    .unwrap();
    let seen = call(&mut registry, "session_observe", json!({ "session": "s1" })).unwrap();
    let pose = &seen["pose"];
    assert!((pose[0].as_f64().unwrap() + 2.0).abs() < 0.05, "{seen}");
    assert!(pose[2].as_f64().unwrap().abs() < 1e-6, "{seen}");
}
