//! The `pop_*` surface over this server's sessions (POP-05).

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::{EnvSurface, PopSurface, SessionSurface, Sessions};
use serde_json::{json, Value};

fn registry() -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry
        .register(EnvSurface::new(sessions.clone()))
        .unwrap();
    registry.register(PopSurface::new(sessions)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// On the engine's own sessions: `session_step` runs population, the same calls give the same
/// population in two sessions, and the density reads follow the session's world clock.
#[test]
fn session_step_runs_population_and_density_follows_the_world_clock() {
    let mut registry = registry();
    for _ in 0..2 {
        call(&mut registry, "session_open", json!({})).unwrap();
    }
    // 08:00 on day 1: the morning peak.
    let eight = 8.0 * 3600.0;
    for id in ["s1", "s2"] {
        let err = call(&mut registry, "pop_stats", json!({ "session": id })).unwrap_err();
        assert!(err.to_string().contains("pop_setup"), "{err}");
        call(
            &mut registry,
            "env_setup",
            json!({ "session": id, "game_seconds": eight, "time_scale": 0 }),
        )
        .unwrap();
        call(
            &mut registry,
            "pop_setup",
            json!({ "session": id, "agents": 3000, "seed": 4 }),
        )
        .unwrap();
        call(
            &mut registry,
            "pop_set_sources",
            json!({ "session": id, "sources": [{ "pos": [0, 0, 0] }] }),
        )
        .unwrap();
    }
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s1", "ticks": 240 }),
    )
    .unwrap();
    for _ in 0..2 {
        call(
            &mut registry,
            "session_step",
            json!({ "session": "s2", "ticks": 120 }),
        )
        .unwrap();
    }
    let stats = |registry: &mut Registry, id: &str| {
        call(registry, "pop_stats", json!({ "session": id })).unwrap()
    };
    let (a, b) = (stats(&mut registry, "s1"), stats(&mut registry, "s2"));
    assert_eq!(a, b);
    assert!(a["spawned"].as_u64().unwrap() > 50, "{a}");
    assert_eq!(a["tick"], 240);
    let density = call(
        &mut registry,
        "pop_density",
        json!({ "session": "s1", "pos": [0, 0, 0] }),
    )
    .unwrap();
    assert_eq!(density["inputs"]["hour"], 8.0);
    // The core's 40 a 1,000 m² of 600 m², times the morning peak's 1.5.
    let target = density["target"]["pedestrians"].as_f64().unwrap();
    assert!((target - 36.0).abs() < 1e-3, "{density}");
}
