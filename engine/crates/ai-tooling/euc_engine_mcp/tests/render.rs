//! The `render_*` surface over this server's sessions (REND-08): contract tests.

use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_engine_mcp::{RenderSurface, SessionSurface, Sessions};
use euc_renderer::{DebugView, UNBUILT_DEBUG_VIEWS};
use serde_json::{json, Value};

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

fn registry(grants: Grants) -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(grants);
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(RenderSurface::new(sessions)).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    registry
}

/// The tool's result, or `None` on a machine with no GPU adapter.
fn gpu(result: Result<Value, ToolError>) -> Option<Value> {
    match result {
        Ok(out) => Some(out),
        Err(err) if err.to_string().contains("no GPU adapter") => {
            // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
            assert!(!euc_rhi::gpu_required(), "{err}");
            None
        }
        Err(err) => panic!("{err}"),
    }
}

#[test]
fn debug_views_match_the_setting_and_are_set_per_session() {
    let mut registry = registry(Grants::all());
    let listed = call(
        &mut registry,
        "render_debug_views",
        json!({ "session": "s1" }),
    )
    .unwrap();
    assert_eq!(listed["session_view"], "none");
    let views = listed["views"].as_array().unwrap();
    let built: Vec<&str> = views
        .iter()
        .filter(|v| v["built"] == true)
        .map(|v| v["view"].as_str().unwrap())
        .collect();
    let keys: Vec<&str> = DebugView::ALL.iter().map(|v| v.key()).collect();
    assert_eq!(built, keys);

    // Every built view and every one still to come is a choice of `r.debug_view`.
    let settings =
        include_str!("../../../../../docs/game-engine/modules/rendering/renderer.settings.ron");
    let start = settings.find("key: \"r.debug_view\"").unwrap();
    let block = &settings[start..start + settings[start..].find("default:").unwrap()];
    let mut choices: Vec<&str> = block
        .split("value: \"")
        .skip(1)
        .map(|rest| &rest[..rest.find('"').unwrap()])
        .collect();
    let mut ours: Vec<&str> = keys.iter().copied().chain(UNBUILT_DEBUG_VIEWS).collect();
    choices.sort_unstable();
    ours.sort_unstable();
    assert_eq!(ours, choices);

    let set = call(
        &mut registry,
        "render_set_debug_view",
        json!({ "session": "s1", "view": "normals" }),
    )
    .unwrap();
    assert_eq!(set["ok"], true);
    let listed = call(
        &mut registry,
        "render_debug_views",
        json!({ "session": "s1" }),
    )
    .unwrap();
    assert_eq!(listed["session_view"], "normals");

    // A view not built, an unknown one and an unknown session are refused.
    for (view, session) in [("cluster_ids", "s1"), ("sparkles", "s1"), ("albedo", "s9")] {
        let err = call(
            &mut registry,
            "render_set_debug_view",
            json!({ "session": session, "view": view }),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("/view") || err.to_string().contains(session),
            "{err}"
        );
    }
}

#[test]
fn only_setting_the_debug_view_needs_world_write() {
    let mut registry = registry(Grants::only([
        Permission::SessionManage,
        Permission::WorldRead,
        Permission::Capture,
    ]));
    let err = call(
        &mut registry,
        "render_set_debug_view",
        json!({ "session": "s1", "view": "albedo" }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("world.write"), "{err}");
    call(&mut registry, "render_debug_views", json!({})).unwrap();
    let tools = registry.tools();
    for tool in [
        "render_debug_views",
        "render_set_debug_view",
        "render_capture_frame",
        "render_graph_dump",
        "render_pass_timings",
    ] {
        let desc = tools.iter().find(|t| t.name == tool).unwrap();
        let writes = desc.permission == Permission::WorldWrite;
        assert_eq!(writes, tool == "render_set_debug_view", "{tool}");
    }
}

#[test]
fn capture_returns_a_png_and_its_sidecar() {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(RenderSurface::new(sessions)).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    call(
        &mut registry,
        "render_set_debug_view",
        json!({ "session": "s1", "view": "albedo" }),
    )
    .unwrap();
    let out = match registry.call(
        "render_capture_frame",
        &json!({ "session": "s1", "width": 64, "height": 48 }),
        &CallContext::new("test"),
    ) {
        Ok(out) => out,
        Err(err) if err.to_string().contains("no GPU adapter") => {
            // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
            assert!(!euc_rhi::gpu_required(), "{err}");
            return;
        }
        Err(err) => panic!("{err}"),
    };
    let sidecar = &out.value["sidecar"];
    assert_eq!(sidecar["view"]["width"], 64);
    assert_eq!(sidecar["view"]["height"], 48);
    assert_eq!(sidecar["debug_view"], "albedo");
    assert_eq!(sidecar["format"], "png");
    for key in ["frame", "jitter", "exposure", "build", "adapter"] {
        assert!(!sidecar[key].is_null(), "{key}: {sidecar}");
    }
    assert_eq!(out.images.len(), 1);
    assert_eq!(out.images[0].mime, "image/png");
    assert_eq!(&out.images[0].bytes[1..4], b"PNG");
}

#[test]
fn graph_dump_shows_the_debug_pass_and_timings_name_passes() {
    let mut registry = registry(Grants::all());
    let Some(lit) = gpu(call(
        &mut registry,
        "render_graph_dump",
        json!({ "session": "s1" }),
    )) else {
        return;
    };
    let graph = &lit["graph"];
    assert!(graph["frame"].is_u64());
    assert!(graph["resources"].is_array(), "{graph}");
    let names = |graph: &Value| -> Vec<String> {
        graph["passes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["culled"] == false)
            .map(|p| p["name"].as_str().unwrap().to_string())
            .collect()
    };
    for pass in graph["passes"].as_array().unwrap() {
        for key in [
            "name", "point", "inputs", "outputs", "barriers", "gpu_us", "measured",
        ] {
            assert!(!pass[key].is_null(), "{key}: {pass}");
        }
    }
    assert!(names(graph).iter().any(|p| p == "view0/renderer.lighting"));
    assert!(!names(graph).iter().any(|p| p == "view0/renderer.debug"));

    call(
        &mut registry,
        "render_set_debug_view",
        json!({ "session": "s1", "view": "mip_level" }),
    )
    .unwrap();
    let debug = call(
        &mut registry,
        "render_graph_dump",
        json!({ "session": "s1" }),
    )
    .unwrap();
    assert_eq!(debug["debug_view"], "mip_level");
    let passes = names(&debug["graph"]);
    assert!(
        passes.iter().any(|p| p == "view0/renderer.debug"),
        "{passes:?}"
    );
    assert!(
        passes.iter().any(|p| p == "view0/renderer.mip_level"),
        "{passes:?}"
    );

    let timed = call(
        &mut registry,
        "render_pass_timings",
        json!({ "session": "s1", "frames": 3 }),
    )
    .unwrap();
    assert_eq!(timed["frames"], 3);
    let passes = timed["passes"].as_array().unwrap();
    if timed["timestamps"] == true {
        assert!(
            passes
                .iter()
                .any(|p| p["pass"] == "view0/renderer.mip_level"),
            "{timed}"
        );
        for pass in passes {
            let (mean, p99) = (
                pass["gpu_ms_mean"].as_f64().unwrap(),
                pass["gpu_ms_p99"].as_f64().unwrap(),
            );
            assert!(mean >= 0.0 && p99 >= 0.0, "{pass}");
            assert_eq!(pass["frames"], 3);
        }
        assert!(debug["graph"]["passes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["measured"] == true));
    }
    let err = call(
        &mut registry,
        "render_pass_timings",
        json!({ "session": "s1", "frames": 999 }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("frames"), "{err}");
}

/// REND-55: the rendering tools draw on one device across calls, and each call's renderer and
/// scene give back what they made, so the device holds after five calls what it held after one.
#[test]
fn rendering_calls_share_one_device_and_leave_nothing_behind() {
    let sessions = Sessions::sandbox();
    let surface = RenderSurface::new(sessions.clone());
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions)).unwrap();
    registry.register(surface.clone()).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    let held = |device: &euc_rhi::Device| {
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (
            device.labelled_bytes(""),
            m.textures,
            m.buffers,
            m.views,
            m.samplers,
            m.bind_groups,
        )
    };
    let mut first = None;
    for round in 0..5 {
        for (tool, args) in [
            (
                "render_capture_frame",
                json!({ "session": "s1", "width": 64, "height": 48 }),
            ),
            ("render_graph_dump", json!({ "session": "s1" })),
            (
                "render_pass_timings",
                json!({ "session": "s1", "frames": 2 }),
            ),
        ] {
            if gpu(call(&mut registry, tool, args)).is_none() {
                return;
            }
        }
        let device = surface.device().expect("the tools' device");
        let now = held(&device);
        match first {
            None => first = Some(now),
            Some(f) => assert_eq!(now, f, "round {round} left GPU memory behind"),
        }
    }
}
