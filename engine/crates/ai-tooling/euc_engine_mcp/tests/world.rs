//! The `world_*` surface over this server's sessions (WPART-21).

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::{SessionSurface, Sessions, WorldSurface};
use serde_json::{json, Value};

fn registry() -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(WorldSurface::new(sessions)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// The gate, on the engine's own sessions: `world_run_until` and `session_step` are the same
/// stepping, so the same number of ticks streams the same world.
#[test]
fn run_until_matches_session_step_on_a_real_session() {
    let mut registry = registry();
    for _ in 0..2 {
        call(&mut registry, "session_open", json!({})).unwrap();
    }
    for id in ["s1", "s2"] {
        // A session has no streamed world until it is set up.
        let err = call(&mut registry, "world_grid", json!({ "session": id })).unwrap_err();
        assert!(err.to_string().contains("world_setup"), "{err}");
        call(
            &mut registry,
            "world_setup",
            json!({ "session": id, "read_latency_ticks": 12, "read_jitter_ticks": 6, "seed": 5 }),
        )
        .unwrap();
        call(
            &mut registry,
            "world_drive_source",
            json!({ "session": id, "name": "car", "path": [[-600, 0, 0], [600, 0, 0]], "speed_mps": 50 }),
        )
        .unwrap();
    }
    let run = call(&mut registry, "world_run_until", json!({ "session": "s1" })).unwrap();
    assert_eq!(run["reached"], true);
    let ticks = run["ticks"].as_u64().unwrap();
    assert!(ticks >= 1_440, "{ticks}");
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s2", "ticks": ticks }),
    )
    .unwrap();
    for tool in [
        "world_streaming_stats",
        "world_sources",
        "world_timeline",
        "world_cells",
    ] {
        let read = |registry: &mut Registry, id: &str| {
            call(registry, tool, json!({ "session": id })).unwrap()
        };
        assert_eq!(
            read(&mut registry, "s1"),
            read(&mut registry, "s2"),
            "{tool}"
        );
    }
    let stats = call(
        &mut registry,
        "world_streaming_stats",
        json!({ "session": "s1" }),
    )
    .unwrap();
    assert_eq!(stats["tick"], ticks);
    assert!(stats["live_entities"].as_u64().unwrap() > 0);
    assert!(stats["totals"]["cells_deactivated"].as_u64().unwrap() > 0);
}
