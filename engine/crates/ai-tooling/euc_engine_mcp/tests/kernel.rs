//! The `kernel_*` surface over this server's sessions (KERN-09, KERN-14).

use euc_agent_surface::{AgentSurface, CallContext, Grants, Permission, Registry, ToolError};
use euc_engine_mcp::{EcsSurface, KernelSurface, SessionSurface, Sessions, TICK_HZ};
use serde_json::{json, Value};

fn registry(grants: Grants) -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(grants);
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(EcsSurface(sessions.clone())).unwrap();
    registry.register(KernelSurface::new(sessions)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// An open session with one entity moving at 6 m/s along x.
fn moving() -> Registry {
    let mut registry = registry(Grants::all());
    call(&mut registry, "session_open", json!({})).unwrap();
    call(
        &mut registry,
        "ecs_spawn",
        json!({ "session": "s1", "components": { "Transform": {}, "Velocity": { "linear": [6.0, 0.0, 0.0] } } }),
    )
    .unwrap();
    registry
}

fn x(registry: &mut Registry) -> f64 {
    let found = call(
        registry,
        "ecs_query",
        json!({ "session": "s1", "with": ["Transform"] }),
    )
    .unwrap();
    found["entities"][0]["components"]["Transform"]["translation"][0]
        .as_f64()
        .unwrap()
}

#[test]
fn status_reports_a_paused_deterministic_headless_kernel() {
    let mut registry = moving();
    let status = call(&mut registry, "kernel_status", json!({ "session": "s1" })).unwrap();
    assert_eq!(status["mode"], "headless");
    assert_eq!(status["tick_rate"], TICK_HZ);
    assert_eq!(status["tick"], 0);
    assert_eq!(status["frame"], 0);
    assert_eq!(status["paused"], true);
    assert_eq!(status["deterministic"], true);
    assert_eq!(status["time_scale"], 1.0);
    let plugins = call(&mut registry, "kernel_plugins", json!({ "session": "s1" })).unwrap();
    assert_eq!(plugins["plugins"], json!([]));
    let jobs = call(
        &mut registry,
        "kernel_job_stats",
        json!({ "session": "s1" }),
    )
    .unwrap();
    assert_eq!(jobs["panicked"], 0);
    assert_eq!(jobs["submitted"], jobs["completed"]);
}

#[test]
fn step_ticks_matches_session_step() {
    let mut stepped = moving();
    let by_kernel = call(
        &mut stepped,
        "kernel_step_ticks",
        json!({ "session": "s1", "count": 30 }),
    )
    .unwrap();
    let mut other = moving();
    let by_session = call(
        &mut other,
        "session_step",
        json!({ "session": "s1", "ticks": 30 }),
    )
    .unwrap();
    assert_eq!(by_kernel["tick"], 30);
    assert_eq!(by_kernel["hash"], by_session["hash"]);
    assert!(
        (x(&mut stepped) - 3.0).abs() < 1e-4,
        "half a second at 6 m/s"
    );
}

#[test]
fn paused_frames_run_no_ticks_and_resumed_frames_do() {
    let mut registry = moving();
    let paused = call(
        &mut registry,
        "kernel_step_frames",
        json!({ "session": "s1", "count": 10 }),
    )
    .unwrap();
    assert_eq!(paused["frame"], 10);
    assert_eq!(paused["ticks_run"], 0);
    assert_eq!(x(&mut registry), 0.0);
    let resumed = call(&mut registry, "kernel_resume", json!({ "session": "s1" })).unwrap();
    assert_eq!(resumed["paused"], false);
    let running = call(
        &mut registry,
        "kernel_step_frames",
        json!({ "session": "s1", "count": 60, "frame_dt": 1.0 / 30.0 }),
    )
    .unwrap();
    assert_eq!(running["frame"], 70);
    assert_eq!(running["ticks_run"], 120, "two 60 Hz ticks a 30 Hz frame");
    assert_eq!(running["tick"], 120);
    let latency = call(&mut registry, "kernel_latency", json!({ "session": "s1" })).unwrap();
    assert!(latency["frame"].as_u64().unwrap() > 0);
    assert!(latency["points_ns"].get("SimStart").is_some());
    assert!(latency["spans_us"]
        .get("euc.kernel.latency.sim_us")
        .is_some());
    let paused = call(&mut registry, "kernel_pause", json!({ "session": "s1" })).unwrap();
    assert_eq!(paused["tick"], 120);
    assert_eq!(paused["paused"], true);
}

#[test]
fn tick_rate_and_time_scale_change_how_far_frames_go() {
    let mut registry = moving();
    call(&mut registry, "kernel_resume", json!({ "session": "s1" })).unwrap();
    let set = call(
        &mut registry,
        "kernel_set_tick_rate",
        json!({ "session": "s1", "hz": 120 }),
    )
    .unwrap();
    assert_eq!(set["ok"], true);
    call(
        &mut registry,
        "kernel_set_time_scale",
        json!({ "session": "s1", "scale": 0.5 }),
    )
    .unwrap();
    let ran = call(
        &mut registry,
        "kernel_step_frames",
        json!({ "session": "s1", "count": 60 }),
    )
    .unwrap();
    assert_eq!(
        ran["ticks_run"], 60,
        "one second at half speed is 60 ticks of 120 Hz"
    );
    assert!(
        (x(&mut registry) - 3.0).abs() < 1e-3,
        "half a second of game time"
    );
    let status = call(&mut registry, "kernel_status", json!({ "session": "s1" })).unwrap();
    assert_eq!(status["tick_rate"], 120);
    assert_eq!(status["time_scale"], 0.5);
    for (tool, args) in [
        ("kernel_set_tick_rate", json!({ "session": "s1", "hz": 5 })),
        (
            "kernel_set_time_scale",
            json!({ "session": "s1", "scale": 20.0 }),
        ),
    ] {
        assert!(
            call(&mut registry, tool, args).is_err(),
            "{tool} out of range"
        );
    }
}

#[test]
fn mutating_tools_need_session_manage() {
    let surface = KernelSurface::new(Sessions::sandbox());
    for tool in surface.tools() {
        let reads = matches!(
            tool.name,
            "kernel_status" | "kernel_job_stats" | "kernel_latency" | "kernel_plugins"
        );
        let wanted = if reads {
            Permission::WorldRead
        } else {
            Permission::SessionManage
        };
        assert_eq!(tool.permission, wanted, "{}", tool.name);
    }
    let mut reader = registry(Grants::only([Permission::WorldRead]));
    assert!(call(&mut reader, "kernel_pause", json!({ "session": "s1" })).is_err());
}

#[test]
fn unknown_sessions_are_not_found() {
    let mut registry = registry(Grants::all());
    let err = call(&mut registry, "kernel_status", json!({ "session": "s9" })).unwrap_err();
    assert!(err.to_string().contains("s9"), "{err}");
}

#[test]
fn engine_registry_lists_the_kernel_namespace() {
    let root = std::env::temp_dir().join("euc_engine_mcp_kernel_namespaces");
    let mut registry = euc_engine_mcp::engine_registry(&root, Grants::all()).unwrap();
    let namespaces = registry
        .call("surface_namespaces", &json!({}), &CallContext::new("test"))
        .unwrap();
    let kernel = namespaces.value["namespaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|namespace| namespace["name"] == "kernel")
        .expect("kernel is listed");
    assert_eq!(kernel["tools"], 10);
}
