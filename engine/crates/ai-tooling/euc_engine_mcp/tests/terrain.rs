//! The `terrain_*` surface over this server's sessions (TERR-12), and its debug views drawn
//! as pictures (TERR-24).

use std::sync::Arc;

use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError, ToolOutput};
use euc_asset_pipeline::{decode_png, ImageRgba};
use euc_engine_mcp::{SessionSurface, Sessions, TerrainGpuCapture, TerrainSurface};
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

/// A registry with a session holding the forest test world, one cell a side, bare of foliage;
/// with the server's GPU capture when `capture` is true.
fn forest(capture: bool) -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    let surface = TerrainSurface::new(sessions);
    let surface = if capture {
        surface.with_capture(Arc::new(TerrainGpuCapture))
    } else {
        surface
    };
    registry.register(surface).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    call(
        &mut registry,
        "terrain_setup",
        json!({ "session": "s1", "cells_per_side": 1, "foliage": false }),
    )
    .unwrap();
    registry
}

/// The capture's output and its picture, or `None` on a machine with no GPU adapter.
fn capture(registry: &mut Registry, args: Value) -> Option<(Value, ImageRgba)> {
    let out: ToolOutput = match registry.call(
        "terrain_capture_debug_view",
        &args,
        &CallContext::new("test"),
    ) {
        Ok(out) => out,
        Err(err) if err.to_string().contains("no GPU adapter") => {
            // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
            assert!(!euc_rhi::gpu_required(), "{err}");
            return None;
        }
        Err(err) => panic!("{err}"),
    };
    assert_eq!(out.images.len(), 1);
    assert_eq!(out.images[0].mime, "image/png");
    let image = decode_png(&out.images[0].bytes).expect("a PNG");
    Some((out.value, image))
}

fn ground(image: &ImageRgba) -> usize {
    image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 0 || p[1] > 0 || p[2] > 0)
        .count()
}

/// The level view over the forest's hills shows ground in several levels' colours, at the size
/// asked for, the same bytes each time; the weights view shows the layers' first plane.
#[test]
fn debug_views_are_drawn_as_pictures_of_the_ground() {
    let mut registry = forest(true);
    let lod = json!({
        "session": "s1", "view": "lod", "eye": [64, 110, -10], "target": [64, 66, 64],
        "width": 96, "height": 80
    });
    let Some((value, image)) = capture(&mut registry, lod.clone()) else {
        return;
    };
    assert_eq!((image.width, image.height), (96, 80));
    assert_eq!(value["view"], "lod");
    assert_eq!(value["width"], 96);
    assert!(
        image.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
        "not opaque"
    );
    // The forest's ground is 65 to 75 m high. Looking down over the cell: the lower half of the picture is all ground.
    let half = (image.width * image.height / 2) as usize;
    let lower = ImageRgba {
        width: image.width,
        height: image.height / 2,
        rgba: image.rgba[half * 4..].to_vec(),
    };
    assert_eq!(ground(&lower), half, "the near ground has gaps");
    let colours: std::collections::BTreeSet<[u8; 3]> = image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 0 || p[1] > 0 || p[2] > 0)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    assert!(
        colours.len() >= 2,
        "one level of detail in view: {colours:?}"
    );
    let (_, again) = capture(&mut registry, lod).unwrap();
    assert_eq!(again.rgba, image.rgba);

    let (_, weights) = capture(
        &mut registry,
        json!({ "session": "s1", "view": "weights", "eye": [64, 260, 63], "target": [64, 68, 64], "fov_deg": 30, "width": 64, "height": 64 }),
    )
    .unwrap();
    // From straight above, the cell fills the view, and the layers' weights colour it unlike
    // the level view's single patch colour.
    assert_eq!(ground(&weights), 64 * 64);
    assert_ne!(weights.rgba, image.rgba);
}

/// The tool is listed and drawn only on a host that can draw; it needs `capture`, and its
/// arguments are checked before anything is drawn.
#[test]
fn the_capture_needs_a_drawing_host_and_checks_its_arguments() {
    let mut plain = forest(false);
    let names: Vec<String> = plain.tools().iter().map(|t| t.name.to_string()).collect();
    assert!(names.contains(&"terrain_debug_view".to_string()));
    assert!(!names.contains(&"terrain_capture_debug_view".to_string()));
    let unknown = plain
        .call(
            "terrain_capture_debug_view",
            &json!({ "session": "s1", "view": "lod", "eye": [0, 50, 0], "target": [10, 0, 10] }),
            &CallContext::new("test"),
        )
        .unwrap_err();
    assert_eq!(unknown.code(), "unknown_tool");

    let mut registry = forest(true);
    let tool = registry
        .tools()
        .into_iter()
        .find(|t| t.name == "terrain_capture_debug_view")
        .expect("listed");
    assert_eq!(tool.permission, Permission::Capture);
    for (args, pointer) in [
        (
            json!({ "session": "s1", "view": "height", "eye": [0, 50, 0], "target": [10, 0, 10] }),
            "/view",
        ),
        (
            json!({ "session": "s1", "view": "lod", "eye": [0, 50], "target": [10, 0, 10] }),
            "/eye",
        ),
        (
            json!({ "session": "s1", "view": "lod", "eye": [5, 5, 5], "target": [5, 5, 5] }),
            "/target",
        ),
        (
            json!({ "session": "s1", "view": "lod", "eye": [0, 50, 0], "target": [10, 0, 10], "width": 2048 }),
            "/width",
        ),
        (
            json!({ "session": "s1", "view": "lod", "eye": [0, 50, 0], "target": [10, 0, 10], "fov_deg": 170 }),
            "/fov_deg",
        ),
    ] {
        let err = call(&mut registry, "terrain_capture_debug_view", args).unwrap_err();
        assert!(err.to_string().contains(pointer), "{pointer}: {err}");
    }
}
