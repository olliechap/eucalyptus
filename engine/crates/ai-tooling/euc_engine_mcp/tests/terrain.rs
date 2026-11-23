//! The `terrain_*` surface over this server's sessions (TERR-12).

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::{SessionSurface, Sessions, TerrainSurface};
use serde_json::{json, Value};

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// On the engine's own sessions: the same edits give the same ground in two sessions, and a
/// session's terrain survives its steps.
#[test]
fn edits_on_the_servers_sessions_are_deterministic_and_survive_steps() {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(TerrainSurface::new(sessions)).unwrap();
    let mut heights = Vec::new();
    for id in ["s1", "s2"] {
        call(&mut registry, "session_open", json!({})).unwrap();
        call(
            &mut registry,
            "terrain_setup",
            json!({ "session": id, "cells_per_side": 1, "foliage": false }),
        )
        .unwrap();
        call(
            &mut registry,
            "terrain_stroke",
            json!({ "session": id, "op": "smooth", "samples": [[30, 30], [60, 40]], "radius_m": 12, "strength": 0.8 }),
        )
        .unwrap();
        call(
            &mut registry,
            "session_step",
            json!({ "session": id, "ticks": 10 }),
        )
        .unwrap();
        let view = call(
            &mut registry,
            "terrain_debug_view",
            json!({ "session": id, "view": "height", "min": [0, 0], "max": [128, 128], "spacing_m": 8 }),
        )
        .unwrap();
        heights.push(view["values"].clone());
    }
    assert_eq!(heights[0], heights[1]);
    assert_eq!(heights[0].as_array().unwrap().len(), 256);
}
