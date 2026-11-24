//! TERR-12: the `terrain_*` agent surface over a host's sessions.
#![cfg(feature = "tools")]

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_agent_surface::session::{SessionAccess, SessionMut};
use euc_agent_surface::{
    check_contract, AgentSurface, CallContext, Grants, Permission, Registry, ToolError,
};
use euc_ecs::{World, WorldDesc};
use euc_terrain::{FoliageInstances, Terrain};
use euc_terrain_cook::forest::forest_document;
use euc_terrain_cook::{
    install_document, CaptureRequest, CaptureView, DebugViewCapture, SessionTerrain,
    TerrainSurface, TERRAIN_INVARIANTS,
};
use serde_json::{json, Value};

/// A host that is not `euc_engine_mcp`: sessions that are a world, a tick count and a rate. A
/// tick runs the world's schedule, as the engine's sessions do after the kernel's tick phase.
struct Session {
    id: String,
    world: World,
    tick: u64,
    rate: u32,
}

impl SessionMut for Session {
    fn id(&self) -> &str {
        &self.id
    }
    fn tick(&self) -> u64 {
        self.tick
    }
    fn tick_rate(&self) -> u32 {
        self.rate
    }
    fn step_ticks(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.world.run_schedule();
            self.tick += 1;
        }
    }
    fn step_frame(&mut self, frame_dt: f64) -> u64 {
        let ticks = (frame_dt * f64::from(self.rate)).round() as u64;
        self.step_ticks(ticks);
        ticks
    }
    fn set_tick_rate(&mut self, hz: u32) -> Result<(), ToolError> {
        self.rate = hz;
        Ok(())
    }
    fn state_hash(&self) -> Result<String, ToolError> {
        Ok(String::new())
    }
    fn part(&self, ty: TypeId) -> Option<&dyn Any> {
        (ty == TypeId::of::<World>()).then_some(&self.world as &dyn Any)
    }
    fn part_mut(&mut self, ty: TypeId) -> Option<&mut dyn Any> {
        (ty == TypeId::of::<World>()).then_some(&mut self.world as &mut dyn Any)
    }
    fn insert_part(&mut self, _: Box<dyn Any + Send>) {}
}

struct Host(Mutex<BTreeMap<String, Session>>);

impl Host {
    fn with(ids: &[&str]) -> Arc<Host> {
        let sessions = ids
            .iter()
            .map(|id| {
                let session = Session {
                    id: id.to_string(),
                    world: World::new(WorldDesc::default()),
                    tick: 0,
                    rate: 60,
                };
                (id.to_string(), session)
            })
            .collect();
        Arc::new(Host(Mutex::new(sessions)))
    }

    fn on<R>(&self, id: &str, f: impl FnOnce(&mut Session) -> R) -> R {
        f(self.0.lock().unwrap().get_mut(id).unwrap())
    }
}

impl SessionAccess for Host {
    fn ids(&self) -> Vec<String> {
        self.0.lock().unwrap().keys().cloned().collect()
    }
    fn with_session_dyn(
        &self,
        id: &str,
        f: &mut dyn FnMut(&mut dyn SessionMut) -> Result<(), ToolError>,
    ) -> Result<(), ToolError> {
        match self.0.lock().unwrap().get_mut(id) {
            Some(session) => f(session),
            None => Err(ToolError::not_found(format!("session `{id}`"), "Open: s1.")),
        }
    }
}

fn registry(host: &Arc<Host>, grants: Grants) -> Registry {
    let mut registry = Registry::new(grants);
    registry
        .register(TerrainSurface::new(host.clone() as Arc<dyn SessionAccess>))
        .unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

fn ok(registry: &mut Registry, tool: &str, args: Value) -> Value {
    call(registry, tool, args.clone()).unwrap_or_else(|err| panic!("{tool} {args}: {err}"))
}

fn n(value: &Value) -> u64 {
    value
        .as_u64()
        .unwrap_or_else(|| panic!("not a count: {value}"))
}

/// A host with one session `s1` that has a terrain, and a registry over it.
fn terrain(setup: Value) -> (Arc<Host>, Registry) {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    let mut args = setup;
    args["session"] = json!("s1");
    ok(&mut reg, "terrain_setup", args);
    (host, reg)
}

fn height(reg: &mut Registry, x: f64, z: f64) -> f64 {
    let out = ok(
        reg,
        "terrain_sample",
        json!({ "session": "s1", "points": [[x, 0, z]] }),
    );
    out[0]["height_m"].as_f64().unwrap()
}

#[test]
fn nothing_works_before_setup_and_setup_gives_the_forest() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    let err = call(&mut reg, "terrain_info", json!({ "session": "s1" })).unwrap_err();
    assert!(err.to_string().contains("terrain_setup"), "{err}");
    let out = ok(
        &mut reg,
        "terrain_setup",
        json!({ "session": "s1", "cells_per_side": 2 }),
    );
    assert_eq!(out["created"], true);
    assert_eq!(out["cells"], 4);
    assert_eq!(out["layers"].as_array().unwrap().len(), 4);
    assert_eq!(out["splines"][0]["id"], 1);
    assert_eq!(out["stale"], json!({ "tiles": 0, "foliage": 0 }));
    assert!(n(&out["foliage"]["instances"]) > 1000, "{out}");
    // The world holds what other systems read.
    host.on("s1", |s| {
        assert_eq!(s.world.resource::<Terrain>().unwrap().tile_count(), 4);
        assert!(!s.world.resource::<FoliageInstances>().unwrap().is_empty());
        assert!(s.world.resource::<SessionTerrain>().is_some());
    });
    let again = call(&mut reg, "terrain_setup", json!({ "session": "s1" })).unwrap_err();
    assert!(again.to_string().contains("already"), "{again}");
    let bare = terrain(json!({ "foliage": false, "cells_per_side": 1 })).1;
    let mut bare = bare;
    let out = ok(&mut bare, "terrain_info", json!({ "session": "s1" }));
    assert_eq!(out["foliage"], Value::Null);
}

#[test]
fn a_stroke_changes_the_ground_and_undo_and_redo_follow() {
    let (_, mut reg) = terrain(json!({ "foliage": false }));
    let h0 = height(&mut reg, 64.0, 64.0);
    let out = ok(
        &mut reg,
        "terrain_stroke",
        json!({ "session": "s1", "op": "raise", "samples": [[64, 64]], "radius_m": 10, "strength": 4 }),
    );
    assert_eq!(out["edit"], 1);
    assert_eq!(out["changed_cells"], json!(["0/512/512/0"]));
    assert!(!out["recooked"]["tiles"].as_array().unwrap().is_empty());
    let h1 = height(&mut reg, 64.0, 64.0);
    assert!((h1 - h0 - 4.0).abs() < 0.01, "{h0} {h1}");
    // Without recook the cooked ground waits for terrain_recook.
    let out = ok(
        &mut reg,
        "terrain_stroke",
        json!({ "session": "s1", "op": "flatten", "height_m": 0, "samples": [[64, 64, 1.0]], "radius_m": 4, "strength": 1, "falloff": 0, "recook": false }),
    );
    assert_eq!(out["recooked"], Value::Null);
    assert!(n(&out["stale_tiles"]) > 0);
    assert_eq!(height(&mut reg, 64.0, 64.0), h1);
    let info = ok(&mut reg, "terrain_info", json!({ "session": "s1" }));
    assert!(n(&info["stale"]["tiles"]) > 0);
    let cooked = ok(&mut reg, "terrain_recook", json!({ "session": "s1" }));
    assert!(!cooked["tiles"].as_array().unwrap().is_empty());
    assert!(height(&mut reg, 64.0, 64.0).abs() < 0.01);
    let history = ok(&mut reg, "terrain_history", json!({ "session": "s1" }));
    assert_eq!(history["undo"].as_array().unwrap().len(), 2);
    assert_eq!(history["undo"][1]["kind"], "stroke");
    assert!(n(&history["log_bytes"]) > 6);
    ok(&mut reg, "terrain_undo", json!({ "session": "s1" }));
    assert_eq!(height(&mut reg, 64.0, 64.0), h1);
    ok(&mut reg, "terrain_undo", json!({ "session": "s1" }));
    assert_eq!(height(&mut reg, 64.0, 64.0), h0);
    let err = call(&mut reg, "terrain_undo", json!({ "session": "s1" })).unwrap_err();
    assert!(err.to_string().contains("nothing to undo"), "{err}");
    ok(&mut reg, "terrain_redo", json!({ "session": "s1" }));
    assert_eq!(height(&mut reg, 64.0, 64.0), h1);
    let history = ok(&mut reg, "terrain_history", json!({ "session": "s1" }));
    assert_eq!(history["redo"].as_array().unwrap().len(), 1);
}

#[test]
fn splines_paint_their_layer_and_go_away_again() {
    let (_, mut reg) = terrain(json!({ "foliage": false }));
    let layer_at = |reg: &mut Registry| {
        let out = ok(
            reg,
            "terrain_sample",
            json!({ "session": "s1", "points": [[128, 0, 40]] }),
        );
        out[0]["layer"].clone()
    };
    assert_ne!(layer_at(&mut reg), json!(3));
    let y = height(&mut reg, 128.0, 40.0);
    ok(
        &mut reg,
        "terrain_spline_place",
        json!({ "session": "s1", "spline": { "id": 7, "points": [
            { "pos": [20, y, 40], "width_m": 6 }, { "pos": [128, y, 40], "width_m": 6 }, { "pos": [236, y, 40], "width_m": 6 }
        ], "surface_layer": 3, "lanes": [{ "offset_m": 1.5, "width_m": 3 }] } }),
    );
    assert_eq!(layer_at(&mut reg), json!(3));
    let info = ok(&mut reg, "terrain_info", json!({ "session": "s1" }));
    assert_eq!(info["splines"].as_array().unwrap().len(), 2);
    let lines = ok(
        &mut reg,
        "terrain_debug_lines",
        json!({ "session": "s1", "min": [0, 30], "max": [256, 50], "tiles": false }),
    );
    assert!(n(&lines["counts"]["splines"]) > 0);
    ok(
        &mut reg,
        "terrain_spline_remove",
        json!({ "session": "s1", "id": 7 }),
    );
    assert_ne!(layer_at(&mut reg), json!(3));
    let err = call(
        &mut reg,
        "terrain_spline_remove",
        json!({ "session": "s1", "id": 7 }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("no spline"), "{err}");
}

#[test]
fn foliage_edits_and_the_density_view() {
    let (_, mut reg) = terrain(json!({}));
    let density = |reg: &mut Registry| {
        let out = ok(
            reg,
            "terrain_debug_view",
            json!({ "session": "s1", "view": "density", "min": [100, 100], "max": [140, 140], "spacing_m": 40 }),
        );
        out["values"][0].as_f64().unwrap()
    };
    assert!(density(&mut reg) > 0.0);
    let out = ok(
        &mut reg,
        "terrain_foliage_erase",
        json!({ "session": "s1", "min": [100, 100], "max": [140, 140] }),
    );
    assert_eq!(out["kind"], "erase_foliage");
    assert_eq!(density(&mut reg), 0.0);
    ok(
        &mut reg,
        "terrain_foliage_place",
        json!({ "session": "s1", "placements": [{ "type": 1, "pos": [120, 70, 120], "yaw_deg": 45, "scale": 2 }] }),
    );
    let one = density(&mut reg);
    assert!((one - 1.0 / 1600.0).abs() < 1e-9, "{one}");
    let typed = ok(
        &mut reg,
        "terrain_debug_view",
        json!({ "session": "s1", "view": "density", "type": 0, "min": [100, 100], "max": [140, 140], "spacing_m": 40 }),
    );
    assert_eq!(typed["values"][0], 0.0);
    ok(&mut reg, "terrain_undo", json!({ "session": "s1" }));
    ok(&mut reg, "terrain_undo", json!({ "session": "s1" }));
    assert!(density(&mut reg) > 0.0);
}

#[test]
fn debug_views_and_tile_info_read_the_ground() {
    let (_, mut reg) = terrain(json!({ "foliage": false }));
    let view = ok(
        &mut reg,
        "terrain_debug_view",
        json!({ "session": "s1", "view": "height", "min": [-64, 0], "max": [64, 64], "spacing_m": 16 }),
    );
    assert_eq!(
        (view["columns"].clone(), view["rows"].clone()),
        (json!(8), json!(4))
    );
    let values = view["values"].as_array().unwrap();
    assert_eq!(values.len(), 32);
    assert!(values[0].is_null(), "west of the forest");
    assert!(values[7].as_f64().unwrap() > 20.0);
    assert_eq!(view["stats"]["known"], 16);
    for v in ["slope", "layer", "surface", "holes"] {
        ok(
            &mut reg,
            "terrain_debug_view",
            json!({ "session": "s1", "view": v, "min": [0, 0], "max": [64, 64] }),
        );
    }
    ok(
        &mut reg,
        "terrain_debug_view",
        json!({ "session": "s1", "view": "weight", "layer": 0, "min": [0, 0], "max": [64, 64] }),
    );
    let lines = ok(
        &mut reg,
        "terrain_debug_lines",
        json!({ "session": "s1", "min": [0, 0], "max": [10, 10], "splines": false, "limit": 10 }),
    );
    assert_eq!(lines["counts"]["tiles"], 64);
    assert_eq!(lines["truncated"], true);
    assert_eq!(lines["lines"].as_array().unwrap().len(), 10);
    let tile = ok(
        &mut reg,
        "terrain_tile_info",
        json!({ "session": "s1", "pos": [10, 0, 10] }),
    );
    assert_eq!(tile["cell"], "0/512/512/0");
    assert_eq!(tile["resident"], true);
    assert_eq!(tile["resolution"], 129);
    assert_eq!(tile["holes"], 0);
    ok(
        &mut reg,
        "terrain_stroke",
        json!({ "session": "s1", "op": "hole", "samples": [[10, 10]], "radius_m": 2, "strength": 1 }),
    );
    let tile = ok(
        &mut reg,
        "terrain_tile_info",
        json!({ "session": "s1", "cell": "0/512/512/0" }),
    );
    assert!(n(&tile["holes"]) > 5);
    let out = ok(
        &mut reg,
        "terrain_sample",
        json!({ "session": "s1", "points": [[10, 0, 10], [-500, 0, 0]] }),
    );
    assert_eq!(out[0]["hole"], true);
    assert_eq!(out[1]["precision"], "missing");
}

#[test]
fn bad_arguments_name_their_field() {
    let (_, mut reg) = terrain(json!({ "foliage": false, "cells_per_side": 1 }));
    for (tool, args, field) in [
        (
            "terrain_stroke",
            json!({ "op": "paint", "samples": [[0, 0]], "radius_m": 4, "strength": 1 }),
            "/layer",
        ),
        (
            "terrain_stroke",
            json!({ "op": "flatten", "samples": [[0, 0]], "radius_m": 4, "strength": 1 }),
            "/height_m",
        ),
        ("terrain_tile_info", json!({ "cell": "0/1/2" }), "/cell"),
        ("terrain_tile_info", json!({}), "/cell"),
        (
            "terrain_debug_view",
            json!({ "view": "height", "min": [0, 0], "max": [1000, 1000], "spacing_m": 1 }),
            "/spacing_m",
        ),
        (
            "terrain_debug_view",
            json!({ "view": "height", "min": [10, 0], "max": [0, 10] }),
            "/max",
        ),
        (
            "terrain_spline_place",
            json!({ "spline": { "id": 3, "points": [{ "pos": [0, 0], "width_m": 4 }, { "pos": [9, 0, 0], "width_m": 4 }], "surface_layer": 3 } }),
            "/spline/points/0/pos",
        ),
        (
            "terrain_foliage_place",
            json!({ "placements": [{ "type": 70000, "pos": [0, 0, 0] }] }),
            "/placements/0/type",
        ),
    ] {
        let mut args = args;
        args["session"] = json!("s1");
        let err = call(&mut reg, tool, args.clone()).unwrap_err();
        assert!(err.to_string().contains(field), "{tool} {args}: {err}");
    }
    // A paint of a layer not in the table is refused by the document.
    let err = call(
        &mut reg,
        "terrain_stroke",
        json!({ "session": "s1", "op": "paint", "layer": 9, "samples": [[0, 0]], "radius_m": 4, "strength": 1 }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("layer table"), "{err}");
    let err = call(
        &mut reg,
        "terrain_foliage_place",
        json!({ "session": "s1", "placements": [{ "type": 0, "pos": [0, 0, 0] }] }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("no persistent foliage"), "{err}");
}

#[test]
fn a_host_installs_its_own_document() {
    let host = Host::with(&["s1"]);
    host.on("s1", |s| {
        assert!(install_document(&mut s.world, forest_document(1)).unwrap());
        assert!(!install_document(&mut s.world, forest_document(1)).unwrap());
    });
    let mut reg = registry(&host, Grants::all());
    let out = ok(&mut reg, "terrain_info", json!({ "session": "s1" }));
    assert_eq!(out["cells"], 1);
}

#[test]
fn every_tool_meets_the_contract_and_its_permission() {
    let host = Host::with(&["s1"]);
    let surface = TerrainSurface::new(host.clone() as Arc<dyn SessionAccess>);
    let tools = surface.tools();
    assert_eq!(tools.len(), 17);
    for tool in &tools {
        assert_eq!(check_contract(tool), vec![], "{}", tool.name);
        assert!(tool.name.starts_with("terrain_"));
    }
    assert_eq!(TERRAIN_INVARIANTS.len(), 7);
    let mut all = registry(&host, Grants::all());
    ok(
        &mut all,
        "terrain_setup",
        json!({ "session": "s1", "cells_per_side": 1, "foliage": false }),
    );
    let mut readers = registry(&host, Grants::only([Permission::WorldRead]));
    for tool in ["terrain_info", "terrain_history"] {
        ok(&mut readers, tool, json!({ "session": "s1" }));
    }
    for (tool, args) in [
        (
            "terrain_stroke",
            json!({ "session": "s1", "op": "raise", "samples": [[1, 1]], "radius_m": 2, "strength": 1 }),
        ),
        ("terrain_undo", json!({ "session": "s1" })),
        ("terrain_recook", json!({ "session": "s1" })),
        ("terrain_spline_remove", json!({ "session": "s1", "id": 1 })),
    ] {
        let err = call(&mut readers, tool, args).unwrap_err();
        assert!(
            matches!(err, ToolError::PermissionDenied { .. }),
            "{tool}: {err}"
        );
    }
    for tool in &tools {
        let reads = matches!(
            tool.name,
            "terrain_info"
                | "terrain_sample"
                | "terrain_tile_info"
                | "terrain_history"
                | "terrain_debug_view"
                | "terrain_debug_lines"
                | "terrain_foliage_preview"
        );
        let expect = if reads {
            Permission::WorldRead
        } else {
            Permission::WorldWrite
        };
        assert_eq!(tool.permission, expect, "{}", tool.name);
    }
}

/// TERR-25's tools: a region erosion and an erode stroke weather the ground, are undoable and
/// land in the history; bad parameters name their field or are refused by the document.
#[test]
fn erosion_weathers_the_ground_and_undoes() {
    let (_, mut reg) = terrain(json!({ "cells_per_side": 1, "foliage": false }));
    // A spike to erode.
    ok(
        &mut reg,
        "terrain_stroke",
        json!({ "session": "s1", "op": "raise", "samples": [[64, 40]], "radius_m": 3, "strength": 30, "falloff": 0 }),
    );
    let spike = height(&mut reg, 64.0, 40.0);
    let out = ok(
        &mut reg,
        "terrain_erode",
        json!({ "session": "s1", "min": [40, 16], "max": [88, 64], "erosion": "thermal", "talus_slope": 0.5, "iterations": 128 }),
    );
    assert_eq!(out["edit"], 2);
    let settled = height(&mut reg, 64.0, 40.0);
    assert!(settled < spike - 5.0, "{spike} {settled}");
    // Nothing outside the rectangle moves.
    let far = height(&mut reg, 20.0, 100.0);
    let history = ok(&mut reg, "terrain_history", json!({ "session": "s1" }));
    assert_eq!(history["undo"][1]["kind"], "erode");
    ok(&mut reg, "terrain_undo", json!({ "session": "s1" }));
    assert_eq!(height(&mut reg, 64.0, 40.0), spike);
    assert_eq!(height(&mut reg, 20.0, 100.0), far);

    let out = ok(
        &mut reg,
        "terrain_stroke",
        json!({ "session": "s1", "op": "erode", "erosion": "hydraulic", "rain_m_per_s": 0.05, "iterations": 64, "samples": [[64, 40]], "radius_m": 20, "strength": 1 }),
    );
    assert!(!out["changed_cells"].as_array().unwrap().is_empty());
    assert_ne!(height(&mut reg, 64.0, 40.0), spike);

    for (args, pointer) in [
        (
            json!({ "session": "s1", "min": [0, 0], "max": [8, 8], "erosion": "wind" }),
            "/erosion",
        ),
        (
            json!({ "session": "s1", "min": [0, 0], "max": [8, 8], "iterations": 70000 }),
            "/iterations",
        ),
        (
            json!({ "session": "s1", "min": [0, 0], "max": [8, 8], "strength": "all" }),
            "/strength",
        ),
    ] {
        let err = call(&mut reg, "terrain_erode", args).unwrap_err();
        assert!(err.to_string().contains(pointer), "{pointer}: {err}");
    }
    for args in [
        json!({ "session": "s1", "min": [0, 0], "max": [8, 8], "iterations": 0 }),
        json!({ "session": "s1", "min": [0, 0], "max": [8, 8], "talus_slope": 20 }),
        json!({ "session": "s1", "min": [0, 0], "max": [8, 8], "strength": 2 }),
    ] {
        assert!(
            call(&mut reg, "terrain_erode", args.clone()).is_err(),
            "{args}"
        );
    }
}

/// Draws nothing: a one-pixel PNG-shaped answer, and the requests it was given.
#[derive(Default)]
struct StubCapture(Mutex<Vec<CaptureRequest>>);

impl DebugViewCapture for StubCapture {
    fn capture(&self, terrain: &Terrain, request: &CaptureRequest) -> Result<Vec<u8>, String> {
        assert!(terrain.tile_count() > 0);
        self.0.lock().unwrap().push(*request);
        Ok(b"\x89PNG stub".to_vec())
    }
}

/// TERR-24: with a host's capture the surface lists `terrain_capture_debug_view` under
/// `capture`, passes the camera through and returns the host's PNG as an image.
#[test]
fn a_hosts_capture_draws_the_debug_views() {
    let host = Host::with(&["s1"]);
    let stub = Arc::new(StubCapture::default());
    let surface = TerrainSurface::new(host.clone() as Arc<dyn SessionAccess>)
        .with_capture(stub.clone() as Arc<dyn DebugViewCapture>);
    let tools = surface.tools();
    assert_eq!(tools.len(), 18);
    let tool = tools
        .iter()
        .find(|t| t.name == "terrain_capture_debug_view")
        .unwrap();
    assert_eq!(check_contract(tool), vec![]);
    assert_eq!(tool.permission, Permission::Capture);
    let mut reg = Registry::new(Grants::all());
    reg.register(surface).unwrap();
    let args = json!({ "session": "s1", "view": "weights", "eye": [10, 200, 10], "target": [64, 70, 64], "width": 64 });
    let err = call(&mut reg, "terrain_capture_debug_view", args.clone()).unwrap_err();
    assert!(err.to_string().contains("terrain_setup"), "{err}");
    ok(
        &mut reg,
        "terrain_setup",
        json!({ "session": "s1", "cells_per_side": 1, "foliage": false }),
    );
    let out = reg
        .call(
            "terrain_capture_debug_view",
            &args,
            &CallContext::new("test"),
        )
        .unwrap();
    assert_eq!(out.images.len(), 1);
    assert_eq!(out.images[0].bytes, b"\x89PNG stub");
    assert_eq!(out.value["view"], "weights");
    assert_eq!(
        (out.value["width"].as_u64(), out.value["height"].as_u64()),
        (Some(64), Some(512))
    );
    let seen = stub.0.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].view, CaptureView::Weights);
    assert_eq!(seen[0].eye.0.y, 200.0);
    assert_eq!(seen[0].fov_y_deg, 60.0);
    // Reading the views needs capture, not world.read.
    let mut readers = Registry::new(Grants::only([Permission::WorldRead]));
    readers
        .register(
            TerrainSurface::new(host.clone() as Arc<dyn SessionAccess>)
                .with_capture(stub as Arc<dyn DebugViewCapture>),
        )
        .unwrap();
    let err = call(&mut readers, "terrain_capture_debug_view", args).unwrap_err();
    assert!(matches!(err, ToolError::PermissionDenied { .. }), "{err}");
}

#[test]
fn a_rule_preview_changes_nothing_and_counts_add_up() {
    let (_, mut reg) = terrain(json!({}));
    let history = ok(&mut reg, "terrain_history", json!({ "session": "s1" }));
    let out = ok(
        &mut reg,
        "terrain_foliage_preview",
        json!({
            "session": "s1", "min": [100, 100], "max": [160, 160], "change": "add", "lines": true,
            "rule": { "type": 0, "density": 0.5, "seed": 99, "slope_deg": [[0, 1], [60, 0]],
                "spline": { "kind": "road", "curve": [[0, 0], [10, 1]] },
                "noise": { "seed": 3, "scale_m": 50, "curve": [[-1, 0.5], [1, 1]] } }
        }),
    );
    let (kept, added, removed) = (n(&out["kept"]), n(&out["added"]), n(&out["removed"]));
    let sum = |key: &str| {
        out["by_type"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| n(&t[key]))
            .sum::<u64>()
    };
    assert!(added > 0, "{out}");
    assert_eq!(kept + removed, sum("before"));
    assert_eq!(kept + added, sum("after"));
    assert_eq!(
        out["instances"].as_array().unwrap().len() as u64,
        kept + added + removed
    );
    assert_eq!(
        out["lines"].as_array().unwrap().len() as u64,
        kept + 2 * (added + removed)
    );
    // Removing the first rule; the document is as it was.
    let gone = ok(
        &mut reg,
        "terrain_foliage_preview",
        json!({ "session": "s1", "min": [100, 100], "max": [160, 160], "change": "remove", "index": 0 }),
    );
    assert!(n(&gone["removed"]) > 0);
    assert!(gone.get("lines").is_none());
    assert_eq!(
        ok(&mut reg, "terrain_history", json!({ "session": "s1" })),
        history
    );
    // Bad arguments name their field.
    let err = call(
        &mut reg,
        "terrain_foliage_preview",
        json!({ "session": "s1", "min": [100, 100], "max": [160, 160], "change": "add", "rule": { "type": 1, "density": -1, "seed": 1 } }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("rule"), "{err}");
    assert!(call(
        &mut reg,
        "terrain_foliage_preview",
        json!({ "session": "s1", "min": [100, 100], "max": [160, 160], "change": "replace", "index": 99, "rule": { "type": 1, "density": 0.1, "seed": 1 } }),
    )
    .is_err());
}
