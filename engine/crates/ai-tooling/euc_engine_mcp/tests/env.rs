//! The `env_*` surface over this server's sessions (WTHR-08).

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::{EnvSurface, SessionSurface, Sessions};
use serde_json::{json, Value};

fn registry() -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(EnvSurface::new(sessions)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// The gate, on the engine's own sessions: `env_fast_forward` and `session_step` are the same
/// stepping, so the same number of ticks lands on the same `game_seconds` and weather.
#[test]
fn fast_forward_matches_session_step_on_a_real_session() {
    let mut registry = registry();
    for _ in 0..2 {
        call(&mut registry, "session_open", json!({})).unwrap();
    }
    let noon = 99.0 * 86_400.0 + 43_200.0;
    for id in ["s1", "s2"] {
        // A session has no weather until it is set up.
        let err = call(&mut registry, "env_time_get", json!({ "session": id })).unwrap_err();
        assert!(err.to_string().contains("env_setup"), "{err}");
        call(
            &mut registry,
            "env_setup",
            json!({ "session": id, "game_seconds": noon, "seed": 11 }),
        )
        .unwrap();
        call(
            &mut registry,
            "env_front_spawn",
            json!({ "session": id, "kind": "StormCell", "centre": [-6000, 0, 0], "velocity_m_s": [10, 0, 0] }),
        )
        .unwrap();
    }
    let target = noon + 3_600.0;
    let fast = call(
        &mut registry,
        "env_fast_forward",
        json!({ "session": "s1", "game_seconds": target }),
    )
    .unwrap();
    assert_eq!(fast["reached"], true);
    let ticks = fast["ticks"].as_u64().unwrap();
    assert!(ticks > 1_000 && ticks < 10_000, "{ticks}");
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s2", "ticks": ticks }),
    )
    .unwrap();
    let time = |registry: &mut Registry, id: &str| {
        call(registry, "env_time_get", json!({ "session": id })).unwrap()
    };
    let (a, b) = (time(&mut registry, "s1"), time(&mut registry, "s2"));
    assert_eq!(a, b);
    assert_eq!(a["game_seconds"], fast["game_seconds"]);
    assert!(a["game_seconds"].as_f64().unwrap() >= target);
    for pos in [[0, 0, 0], [-4000, 0, 1000]] {
        for tool in ["env_weather_at", "env_wetness_sample", "env_wind_sample"] {
            let read = |registry: &mut Registry, id: &str| {
                call(registry, tool, json!({ "session": id, "pos": pos })).unwrap()
            };
            assert_eq!(
                read(&mut registry, "s1"),
                read(&mut registry, "s2"),
                "{tool}"
            );
        }
    }
    // The front rained on the ground it crossed.
    let ground = call(
        &mut registry,
        "env_wetness_sample",
        json!({ "session": "s1", "pos": [-4000, 0, 0] }),
    )
    .unwrap();
    assert!(ground["wetness"].as_f64().unwrap() > 0.0, "{ground}");
}
