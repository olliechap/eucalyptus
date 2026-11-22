//! The `ai_*` surface over this server's sessions (BEH-09, BEH-19).

use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_engine_mcp::{AiSurface, PhysicsSurface, SessionSurface, Sessions};
use serde_json::{json, Value};

/// The engine's neutral soldier brain.
const COMBAT_BRAIN: &str = include_str!("../../../game-ai/euc_behavior/examples/combat.brain.ron");

fn registry() -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry
        .register(PhysicsSurface::new(sessions.clone()))
        .unwrap();
    registry.register(AiSurface::new(sessions)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// Floor, two soldiers in a squad facing +X, and a target 15 m out.
fn scene(r: &mut Registry) -> (String, String, String, String) {
    call(r, "session_open", json!({})).unwrap();
    call(
        r,
        "physics_spawn_test_body",
        json!({ "session": "s1", "shape": "box", "size": [30.0, 0.5, 30.0], "at": [0.0, -0.5, 0.0], "kind": "static" }),
    )
    .unwrap();
    let spawn = |r: &mut Registry, z: f64| {
        call(
            r,
            "ai_spawn_brain",
            json!({ "session": "s1", "asset": "example_soldier", "at": [0.0, 0.0, z], "look": [1.0, 0.0, 0.0] }),
        )
        .unwrap()["entity"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (a, b) = (spawn(r, -1.0), spawn(r, 1.0));
    let squad = call(
        r,
        "ai_make_squad",
        json!({ "session": "s1", "members": [a, b] }),
    )
    .unwrap()["squad"]
        .as_str()
        .unwrap()
        .to_string();
    let target = call(
        r,
        "ai_spawn_target",
        json!({ "session": "s1", "at": [15.0, 0.0, 0.0] }),
    )
    .unwrap()["entity"]
        .as_str()
        .unwrap()
        .to_string();
    (a, b, squad, target)
}

#[test]
fn brains_list_inspect_and_trace() {
    let mut r = registry();
    let (a, b, squad, target) = scene(&mut r);
    let listed = call(&mut r, "ai_list_brains", json!({ "session": "s1" })).unwrap();
    assert_eq!(listed["total"], 2);
    assert_eq!(listed["brains"][0]["entity"], a.as_str());
    assert_eq!(listed["brains"][0]["asset"], "example_soldier");
    assert_eq!(listed["brains"][0]["squad"], squad.as_str());

    let traced = call(
        &mut r,
        "ai_trace",
        json!({ "session": "s1", "entity": a, "ticks": 90 }),
    )
    .unwrap();
    let records = traced["records"].as_array().unwrap();
    assert_eq!(records.len(), 90, "one record a think");
    assert!(
        records
            .iter()
            .any(|rec| rec["transitions"] == json!([["calm", "combat"]])),
        "{traced}"
    );
    assert!(records.iter().any(|rec| rec["token"] == true));
    let inspected = call(
        &mut r,
        "ai_inspect",
        json!({ "session": "s1", "entity": a }),
    )
    .unwrap();
    assert_eq!(inspected["state"], "combat");
    assert_eq!(inspected["traced"], false, "tracing went back off");
    assert_eq!(inspected["blackboard"][0]["key"], "attack_token");
    assert_eq!(inspected["squad"], squad.as_str());
    assert_eq!(inspected["role"], "Leader");

    let info = call(
        &mut r,
        "ai_squad_info",
        json!({ "session": "s1", "squad": squad }),
    )
    .unwrap();
    assert_eq!(info["members"].as_array().unwrap().len(), 2);
    assert_eq!(info["members"][1]["entity"], b.as_str());
    assert_eq!(info["tokens"][0]["target"], target.as_str());
    assert_eq!(info["tokens"][0]["holders"].as_array().unwrap().len(), 2);

    let stats = call(&mut r, "ai_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(stats["brains"], 2);
    assert_eq!(stats["in_combat"], 2);
    assert!(
        stats["perception"]["candidates"].as_u64().unwrap() >= 1,
        "{stats}"
    );
}

#[test]
fn the_same_trace_twice() {
    let run = || {
        let mut r = registry();
        let (a, ..) = scene(&mut r);
        call(
            &mut r,
            "ai_trace",
            json!({ "session": "s1", "entity": a, "ticks": 120 }),
        )
        .unwrap()["records"]
            .clone()
    };
    assert_eq!(run(), run());
}

/// A brain already traced to the cap (3,600 records, oldest dropped first): `ai_trace` still
/// returns one record a think for the ticks it steps, and only those (batch18-ruling-b B2).
#[test]
fn a_full_trace_still_gives_the_window() {
    let mut r = registry();
    call(&mut r, "session_open", json!({})).unwrap();
    let a = call(
        &mut r,
        "ai_spawn_brain",
        json!({ "session": "s1", "asset": "example_soldier", "at": [0.0, 0.0, 0.0], "trace": true }),
    )
    .unwrap()["entity"]
        .as_str()
        .unwrap()
        .to_string();
    let ticks = |traced: &Value| -> Vec<u64> {
        traced["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rec| rec["tick"].as_u64().unwrap())
            .collect()
    };
    let window = |r: &mut Registry, n: u64| {
        call(
            r,
            "ai_trace",
            json!({ "session": "s1", "entity": a, "ticks": n }),
        )
        .unwrap()
    };
    let filled = ticks(&window(&mut r, 3000));
    assert_eq!(filled.len(), 3000);
    // 3,000 already traced and 1,000 more: the trace drops 400 of the old ones.
    let next = ticks(&window(&mut r, 1000));
    let first = filled.last().unwrap() + 1;
    assert_eq!(next, (first..first + 1000).collect::<Vec<_>>());
    // The trace is full now: a window still holds its own ticks.
    let last = ticks(&window(&mut r, 90));
    let first = next.last().unwrap() + 1;
    assert_eq!(last, (first..first + 90).collect::<Vec<_>>());
    let inspected = call(
        &mut r,
        "ai_inspect",
        json!({ "session": "s1", "entity": a }),
    )
    .unwrap();
    assert_eq!(inspected["traced"], true, "tracing stays on when it was on");
}

#[test]
fn blackboard_stimuli_and_validation() {
    let mut r = registry();
    call(&mut r, "session_open", json!({})).unwrap();
    let guard = call(
        &mut r,
        "ai_spawn_brain",
        json!({ "session": "s1", "asset": "example_guard" }),
    )
    .unwrap()["entity"]
        .as_str()
        .unwrap()
        .to_string();
    call(
        &mut r,
        "session_step",
        json!({ "session": "s1", "ticks": 2 }),
    )
    .unwrap();
    let state = |r: &mut Registry| {
        call(r, "ai_inspect", json!({ "session": "s1", "entity": guard })).unwrap()["state"].clone()
    };
    assert_eq!(state(&mut r), "calm/idle");
    call(
        &mut r,
        "ai_set_blackboard",
        json!({ "session": "s1", "entity": guard, "key": "alert", "value": true }),
    )
    .unwrap();
    call(
        &mut r,
        "session_step",
        json!({ "session": "s1", "ticks": 1 }),
    )
    .unwrap();
    assert_eq!(state(&mut r), "alert/search");
    let err = call(
        &mut r,
        "ai_set_blackboard",
        json!({ "session": "s1", "entity": guard, "key": "nope", "value": 1 }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("alert, searched, calm"), "{err}");
    let err = call(
        &mut r,
        "ai_set_blackboard",
        json!({ "session": "s1", "entity": guard, "key": "searched", "value": "x" }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("type"), "{err}");
    call(
        &mut r,
        "ai_emit_stimulus",
        json!({ "session": "s1", "kind": "gunshot", "pos": [3.0, 0.0, 0.0] }),
    )
    .unwrap();
    let err = call(
        &mut r,
        "ai_inspect",
        json!({ "session": "s1", "entity": "99v1" }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("99v1"), "{err}");

    let ok = call(
        &mut r,
        "ai_validate_asset",
        json!({ "asset": COMBAT_BRAIN }),
    )
    .unwrap();
    assert_eq!(ok["ok"], true, "{ok}");
    assert_eq!(ok["name"], "example_soldier");
    let bad = call(
        &mut r,
        "ai_validate_asset",
        json!({ "asset": "(version: 1, name: \"x\", blackboard: [], trees: [(\"t\", Task(name: \"no_such_task\"))], machine: None)" }),
    )
    .unwrap();
    assert_eq!(bad["ok"], false);
    assert!(
        bad["issues"][0]["message"]
            .as_str()
            .unwrap()
            .contains("no_such_task"),
        "{bad}"
    );
}

#[test]
fn reading_needs_world_read_and_driving_needs_world_write() {
    let sessions = Sessions::sandbox();
    let mut r = Registry::new(Grants::only([
        Permission::SessionManage,
        Permission::WorldRead,
    ]));
    r.register(SessionSurface(sessions.clone())).unwrap();
    r.register(AiSurface::new(sessions)).unwrap();
    call(&mut r, "session_open", json!({})).unwrap();
    call(&mut r, "ai_stats", json!({ "session": "s1" })).unwrap();
    let err = call(
        &mut r,
        "ai_spawn_brain",
        json!({ "session": "s1", "asset": "example_guard" }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("world.write"), "{err}");
}
