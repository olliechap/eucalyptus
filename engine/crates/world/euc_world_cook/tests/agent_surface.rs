//! WPART-21: the `world_*` agent surface over a host's sessions.
#![cfg(feature = "tools")]

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_agent_surface::session::{SessionAccess, SessionMut};
use euc_agent_surface::{
    check_contract, AgentSurface, CallContext, Grants, Permission, Registry, ToolError,
};
use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellIo, GridDesc, PartitionRole, PartitionSettings, PayloadRecord,
    ScriptedIo, WorldManifest, WorldPartition, ENTITIES_KIND,
};
use euc_world_cook::{
    install_partition, EntityPayloadBuilder, GeneratedProp, ManifestBuilder, SessionPartition,
    WorldSurface, WORLD_INVARIANTS,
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
        .register(WorldSurface::new(host.clone() as Arc<dyn SessionAccess>))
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

/// A host with one session `s1` that has a generated world and a registry over it.
fn world(setup: Value) -> (Arc<Host>, Registry) {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    let mut args = setup;
    args["session"] = json!("s1");
    ok(&mut reg, "world_setup", args);
    (host, reg)
}

#[test]
fn a_session_has_no_streamed_world_until_setup() {
    let host = Host::with(&["s1", "s2"]);
    let mut reg = registry(&host, Grants::all());
    for (tool, args) in [
        ("world_grid", json!({ "session": "s1" })),
        (
            "world_cell_at",
            json!({ "session": "s1", "pos": [0, 0, 0] }),
        ),
        ("world_streaming_stats", json!({ "session": "s1" })),
        ("world_run_until", json!({ "session": "s1" })),
        (
            "world_drive_source",
            json!({ "session": "s1", "name": "p", "path": [[0, 0, 0]] }),
        ),
    ] {
        let err = call(&mut reg, tool, args).unwrap_err();
        assert_eq!(err.code(), "not_found", "{tool}: {err}");
        assert!(err.to_string().contains("world_setup"), "{err}");
    }
    assert!(call(&mut reg, "world_grid", json!({ "session": "nope" })).is_err());

    let made = ok(&mut reg, "world_setup", json!({ "session": "s1" }));
    assert_eq!(n(&made["cells"]), 256);
    assert_eq!(n(&made["entities"]), 1_024);
    assert_eq!(made["bounds"]["min"], json!([-1024.0, 0.0, -1024.0]));
    assert_eq!(made["bounds"]["max"], json!([1024.0, 8.0, 1024.0]));
    assert_eq!(made["role"], "client");
    assert_eq!(made["load_radius_m"], 384.0);
    assert_eq!(made["lookahead_s"], 4.0);
    assert_eq!(made["layers"], json!([]));
    let grid = ok(&mut reg, "world_grid", json!({ "session": "s1" }));
    assert_eq!(grid["leaf_size_m"], 128.0);
    assert_eq!(n(&grid["cells"]), 256);
    assert_eq!(n(&grid["tick"]), 0);
    assert_eq!(grid["local_origin"], json!([0.0, 0.0, 0.0]));
    assert_eq!(grid["pins"], json!([]));
    // Nothing is loaded: no source, no pin.
    let stats = ok(
        &mut reg,
        "world_streaming_stats",
        json!({ "session": "s1" }),
    );
    assert_eq!(n(&stats["live_entities"]), 0);
    host.on("s1", |s| assert_eq!(s.world.alive_count(), 0));
    // Once per session; bad sizes are refused and leave nothing behind.
    assert!(call(&mut reg, "world_setup", json!({ "session": "s1" })).is_err());
    for bad in [
        json!({ "session": "s2", "cells_per_side": 0 }),
        json!({ "session": "s2", "cells_per_side": 7 }),
        json!({ "session": "s2", "cells_per_side": 66 }),
        json!({ "session": "s2", "entities_per_cell": 65 }),
        json!({ "session": "s2", "role": "host" }),
        json!({ "session": "s2", "load_radius_m": 0 }),
        json!({ "session": "s2", "lookahead_s": 17 }),
        json!({ "session": "s2", "max_resident_cells": 0 }),
    ] {
        assert!(call(&mut reg, "world_setup", bad.clone()).is_err(), "{bad}");
    }
    assert!(call(&mut reg, "world_grid", json!({ "session": "s2" })).is_err());
}

#[test]
fn a_placed_source_loads_the_cells_around_it() {
    let (host, mut reg) = world(json!({ "entities_per_cell": 3, "load_radius_m": 200 }));
    let placed = ok(
        &mut reg,
        "world_drive_source",
        json!({ "session": "s1", "name": "player", "path": [[10, 0, 10]] }),
    );
    assert_eq!(placed["created"], true);
    assert_eq!(placed["driving"], false);
    assert_eq!(placed["pos"], json!([10.0, 0.0, 10.0]));
    // Placing a source steps nothing.
    let before = ok(
        &mut reg,
        "world_streaming_stats",
        json!({ "session": "s1" }),
    );
    assert_eq!(n(&before["tick"]), 0);
    let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
    assert_eq!(run["reached"], true);
    let ticks = n(&run["ticks"]);
    assert!((3..40).contains(&ticks), "{ticks}");
    let now = &run["now"];
    let active = n(&now["cells"]["Active"]);
    assert!(active >= 16, "{now}");
    assert_eq!(n(&now["live_entities"]), active * 3);
    assert_eq!(n(&run["during"]["entities_spawned"]), active * 3);
    assert_eq!(n(&run["during"]["cells_activated"]), active);
    assert_eq!(n(&now["pop_ins_now"]), 0);
    host.on("s1", |s| {
        assert_eq!(s.world.alive_count() as u64, active * 3 + 1);
        assert_eq!(s.tick, ticks);
    });
    // The cells, the cell under the source and the timeline agree.
    let cells = ok(&mut reg, "world_cells", json!({ "session": "s1" }));
    assert_eq!(n(&cells["total"]), active);
    assert_eq!(cells["truncated"], false);
    let first = &cells["cells"][0];
    assert_eq!(first["state"], "Active");
    assert_eq!(first["wanted"], true);
    assert!(n(&first["bytes"]) > 0);
    let under = ok(
        &mut reg,
        "world_cell_at",
        json!({ "session": "s1", "pos": [10, 0, 10] }),
    );
    assert_eq!(under["cell"], "0/512/512/0");
    assert_eq!(under["state"], "Active");
    assert_eq!(under["in_manifest"], true);
    assert_eq!(under["bounds"]["min"][0], 0.0);
    assert_eq!(under["bounds"]["max"][0], 128.0);
    let outside = ok(
        &mut reg,
        "world_cell_at",
        json!({ "session": "s1", "pos": [5000, 0, 0] }),
    );
    assert_eq!(outside["in_manifest"], false);
    assert_eq!(outside["state"], "Unloaded");
    let parent = ok(
        &mut reg,
        "world_cell_at",
        json!({ "session": "s1", "pos": [10, 0, 10], "level": 1 }),
    );
    assert_eq!(parent["cell"], "1/256/256/0");
    // Filters: a box, a state, a limit.
    let boxed = ok(
        &mut reg,
        "world_cells",
        json!({ "session": "s1", "bounds": { "min": [1, 0, 1], "max": [100, 0, 100] } }),
    );
    assert_eq!(n(&boxed["total"]), 1);
    assert_eq!(boxed["cells"][0]["cell"], "0/512/512/0");
    let none = ok(
        &mut reg,
        "world_cells",
        json!({ "session": "s1", "state": "Requested" }),
    );
    assert_eq!(n(&none["total"]), 0);
    let two = ok(
        &mut reg,
        "world_cells",
        json!({ "session": "s1", "limit": 2 }),
    );
    assert_eq!(two["cells"].as_array().unwrap().len(), 2);
    assert_eq!(two["truncated"], true);
    let line = ok(
        &mut reg,
        "world_timeline",
        json!({ "session": "s1", "cell": "0/512/512/0" }),
    );
    let states: Vec<&str> = line["transitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["to"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["Requested", "Loaded", "Activating", "Active"]);
    let all = ok(
        &mut reg,
        "world_timeline",
        json!({ "session": "s1", "last": 5 }),
    );
    assert_eq!(all["transitions"].as_array().unwrap().len(), 5);
    assert_eq!(n(&all["total"]), active * 4);
    assert_eq!(all["truncated"], true);
    assert!(call(
        &mut reg,
        "world_timeline",
        json!({ "session": "s1", "cell": "0/512" })
    )
    .is_err());
    // The stats name the two budgets.
    let stats = ok(
        &mut reg,
        "world_streaming_stats",
        json!({ "session": "s1" }),
    );
    assert_eq!(stats["budgets"][0]["name"], "world.max_resident_cells");
    assert_eq!(stats["budgets"][0]["status"], "Within");
    assert_eq!(
        n(&stats["budgets"][0]["value"]
            .as_f64()
            .map(|v| json!(v as u64))
            .unwrap()),
        active
    );
    assert_eq!(stats["pop_in_cells"], json!([]));
    // The source is listed, standing still, with one look-ahead sample.
    let sources = ok(&mut reg, "world_sources", json!({ "session": "s1" }));
    let source = &sources["sources"][0];
    assert_eq!(source["name"], "player");
    assert_eq!(source["priority"], "Player");
    assert_eq!(source["motion"]["kind"], "static");
    assert_eq!(source["driving"], false);
    assert_eq!(source["predicted_path"].as_array().unwrap().len(), 1);
    // Removing it unloads everything.
    ok(
        &mut reg,
        "world_remove_source",
        json!({ "session": "s1", "name": "player" }),
    );
    assert!(call(
        &mut reg,
        "world_remove_source",
        json!({ "session": "s1", "name": "player" })
    )
    .is_err());
    let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
    assert_eq!(run["reached"], true);
    assert_eq!(n(&run["now"]["live_entities"]), 0);
    assert_eq!(n(&run["during"]["entities_despawned"]), active * 3);
    host.on("s1", |s| assert_eq!(s.world.alive_count(), 0));
}

/// Drives a car 1.8 km east at 60 m/s over a slow disk and returns the run's report.
fn drive(lookahead_s: f64) -> Value {
    let (_, mut reg) = world(json!({
        "cells_per_side": 32, "load_radius_m": 200, "read_latency_ticks": 20,
        "read_jitter_ticks": 10, "seed": 3, "lookahead_s": lookahead_s
    }));
    ok(
        &mut reg,
        "world_drive_source",
        json!({ "session": "s1", "name": "car", "path": [[-900, 0, 10]] }),
    );
    assert_eq!(
        ok(&mut reg, "world_run_until", json!({ "session": "s1" }))["reached"],
        true
    );
    let trip = ok(
        &mut reg,
        "world_drive_source",
        json!({ "session": "s1", "name": "car", "path": [[900, 0, 10]], "speed_mps": 60 }),
    );
    assert_eq!(trip["created"], false);
    assert_eq!(trip["driving"], true);
    assert_eq!(trip["path_m"], 1800.0);
    assert_eq!(n(&trip["ticks"]), 1_800);
    // On its way: moving, with the planner looking ahead of it.
    ok(
        &mut reg,
        "world_run_until",
        json!({ "session": "s1", "max_ticks": 60 }),
    );
    let sources = ok(&mut reg, "world_sources", json!({ "session": "s1" }));
    let car = &sources["sources"][0];
    assert_eq!(car["driving"], true);
    assert_eq!(car["motion"]["kind"], "ground");
    assert_eq!(car["pos"], json!([-840.0, 0.0, 10.0]));
    assert!((car["velocity_m_s"][0].as_f64().unwrap() - 60.0).abs() < 1e-3);
    let ahead = car["predicted_path"].as_array().unwrap().len();
    assert_eq!(ahead > 1, lookahead_s > 0.0, "{ahead}");
    let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
    assert_eq!(run["reached"], true);
    let sources = ok(&mut reg, "world_sources", json!({ "session": "s1" }));
    let car = &sources["sources"][0];
    assert_eq!(car["driving"], false);
    assert_eq!(car["pos"], json!([900.0, 0.0, 10.0]));
    assert_eq!(car["velocity_m_s"], json!([0.0, 0.0, 0.0]));
    run
}

#[test]
fn a_driven_source_pops_in_without_look_ahead_and_not_with_it() {
    let with = drive(4.0);
    assert_eq!(n(&with["during"]["pop_in_events"]), 0, "{with}");
    assert_eq!(n(&with["during"]["hole_cell_ticks"]), 0);
    assert!(n(&with["during"]["deadlines_met"]) > 30, "{with}");
    assert!(n(&with["during"]["cells_activated"]) > 30);
    let without = drive(0.0);
    assert!(n(&without["during"]["pop_in_events"]) > 30, "{without}");
    assert!(n(&without["during"]["pop_in_cell_ticks"]) > n(&without["during"]["pop_in_events"]));
    // The same calls give the same run.
    assert_eq!(drive(4.0), with);
}

#[test]
fn a_pinned_region_loads_with_no_source_and_goes_when_unpinned() {
    let (host, mut reg) = world(json!({ "entities_per_cell": 2, "read_latency_ticks": 5 }));
    let bounds = json!({ "min": [400, 0, 400], "max": [656, 50, 656] });
    let pinned = ok(
        &mut reg,
        "world_load_region",
        json!({ "session": "s1", "bounds": bounds }),
    );
    assert_eq!(n(&pinned["pin"]), 0);
    assert_eq!(pinned["ready"], false);
    let grid = ok(&mut reg, "world_grid", json!({ "session": "s1" }));
    assert_eq!(grid["pins"][0]["pin"], 0);
    assert_eq!(grid["pins"][0]["bounds"]["min"], json!([400.0, 0.0, 400.0]));
    let run = ok(
        &mut reg,
        "world_run_until",
        json!({ "session": "s1", "pin": 0 }),
    );
    assert_eq!(run["reached"], true);
    assert!(n(&run["ticks"]) >= 5);
    // The cells the box touches, and those whose content can reach into it.
    let active = n(&run["now"]["cells"]["Active"]);
    assert!((9..=25).contains(&active), "{active}");
    assert_eq!(n(&run["now"]["live_entities"]), active * 2);
    let inside = ok(
        &mut reg,
        "world_cells",
        json!({ "session": "s1", "bounds": bounds, "state": "Active" }),
    );
    assert!(n(&inside["total"]) >= 9);
    // A pinned cell is not a pop-in: no source is near.
    assert_eq!(n(&run["during"]["pop_in_events"]), 0);
    // A second pin has its own id; an unknown one is refused everywhere.
    let second = ok(
        &mut reg,
        "world_load_region",
        json!({ "session": "s1", "bounds": bounds }),
    );
    assert_eq!(n(&second["pin"]), 1);
    assert_eq!(second["ready"], true);
    assert!(call(
        &mut reg,
        "world_unpin",
        json!({ "session": "s1", "pin": 9 })
    )
    .is_err());
    assert!(call(
        &mut reg,
        "world_run_until",
        json!({ "session": "s1", "pin": 9 })
    )
    .is_err());
    for bad in [
        json!({ "min": [1, 0, 0], "max": [0, 0, 0] }),
        json!({ "min": [0, 0], "max": [0, 0, 0] }),
    ] {
        assert!(call(
            &mut reg,
            "world_load_region",
            json!({ "session": "s1", "bounds": bad })
        )
        .is_err());
    }
    // Both pins go: the region unloads.
    ok(
        &mut reg,
        "world_unpin",
        json!({ "session": "s1", "pin": 0 }),
    );
    let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
    assert_eq!(n(&run["now"]["cells"]["Active"]), active);
    ok(
        &mut reg,
        "world_unpin",
        json!({ "session": "s1", "pin": 1 }),
    );
    let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
    assert_eq!(run["reached"], true);
    assert_eq!(n(&run["now"]["live_entities"]), 0);
    host.on("s1", |s| assert_eq!(s.world.alive_count(), 0));
}

#[test]
fn a_data_layer_switches_on_live_cells() {
    let (_, mut reg) = world(json!({
        "entities_per_cell": 3, "layer_entities_per_cell": 2, "load_radius_m": 200
    }));
    let grid = ok(&mut reg, "world_grid", json!({ "session": "s1" }));
    assert_eq!(grid["layers"][0]["id"], 1);
    assert_eq!(grid["layers"][0]["kind"], "Custom");
    ok(
        &mut reg,
        "world_drive_source",
        json!({ "session": "s1", "name": "player", "path": [[10, 0, 10]] }),
    );
    let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
    let active = n(&run["now"]["cells"]["Active"]);
    let state = grid["layers"][0]["state"].as_str().unwrap().to_string();
    let with_layer = active * 5;
    let without = active * 3;
    let live = n(&run["now"]["live_entities"]);
    assert_eq!(
        live,
        if state == "Active" {
            with_layer
        } else {
            without
        }
    );
    for (to, expect) in [
        ("Inactive", without),
        ("Active", with_layer),
        ("Loaded", without),
        ("Active", with_layer),
    ] {
        let set = ok(
            &mut reg,
            "world_set_layer",
            json!({ "session": "s1", "layer": 1, "state": to }),
        );
        assert_eq!(n(&set["layer"]), 1);
        let run = ok(
            &mut reg,
            "world_run_until",
            json!({ "session": "s1", "max_ticks": 30 }),
        );
        assert_eq!(n(&run["now"]["live_entities"]), expect, "{to}");
        // The cells stayed: only the layer's entities came and went.
        assert_eq!(n(&run["now"]["cells"]["Active"]), active);
        assert_eq!(n(&run["during"]["cells_deactivated"]), 0);
    }
    let err = call(
        &mut reg,
        "world_set_layer",
        json!({ "session": "s1", "layer": 7, "state": "Active" }),
    )
    .unwrap_err();
    assert_eq!(err.code(), "not_found");
}

#[test]
fn a_server_world_keeps_its_origin_and_a_client_moves_it() {
    for (role, expect) in [
        ("client", json!([2000.0, 0.0, 0.0])),
        ("server", json!([0.0, 0.0, 0.0])),
    ] {
        let (_, mut reg) = world(json!({ "cells_per_side": 64, "role": role }));
        ok(
            &mut reg,
            "world_drive_source",
            json!({ "session": "s1", "name": "p", "path": [[2300, 0, -400]] }),
        );
        let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
        let grid = ok(&mut reg, "world_grid", json!({ "session": "s1" }));
        assert_eq!(grid["local_origin"], expect, "{role}");
        assert_eq!(
            n(&run["during"]["origin_shifts"]),
            u64::from(role == "client")
        );
    }
}

/// A host's own partition: four cells built by hand, read through the host's IO.
#[test]
fn a_hosts_own_partition_takes_the_same_tools() {
    let grid = GridDesc::default();
    let centre = grid.cells_per_side(0) / 2;
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(1);
    for (i, (x, y)) in [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().enumerate() {
        let cell = CellId::new(0, centre + x, centre + y, 0).unwrap();
        let mut payload = EntityPayloadBuilder::new();
        payload.add_value(
            i as u64 + 1,
            GeneratedProp::type_info().path,
            &GeneratedProp { serial: i as i32 }.to_value(),
        );
        let bytes = payload.finish().unwrap();
        let asset = AssetId(i as u128 + 1);
        builder.add_payload(
            cell,
            PayloadRecord {
                kind: payload_kind_hash(ENTITIES_KIND),
                layer: None,
                asset,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        io.insert(asset, 0, bytes);
    }
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    let settings = PartitionSettings::defaults(PartitionRole::Client);
    let partition = WorldPartition::with_settings(manifest, &settings).unwrap();
    let host = Host::with(&["s1"]);
    host.on("s1", |s| {
        s.world.register_reflect::<GeneratedProp>();
        let io: Box<dyn CellIo + Send> = Box::new(io);
        assert!(install_partition(&mut s.world, partition, io, s.rate));
        let shared = s.world.resource::<SessionPartition>().unwrap().clone();
        assert_eq!(shared.with(|p| p.manifest().cell_count()), 4);
    });
    let mut reg = registry(&host, Grants::all());
    // It is there already: setup is refused, the tools work.
    assert!(call(&mut reg, "world_setup", json!({ "session": "s1" })).is_err());
    assert_eq!(
        n(&ok(&mut reg, "world_grid", json!({ "session": "s1" }))["cells"]),
        4
    );
    ok(
        &mut reg,
        "world_drive_source",
        json!({ "session": "s1", "name": "p", "path": [[64, 0, 64]] }),
    );
    let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
    assert_eq!(run["reached"], true);
    assert_eq!(n(&run["now"]["live_entities"]), 4);
    // A second install changes nothing.
    host.on("s1", |s| {
        let (manifest, _) = (
            WorldManifest::open(ManifestBuilder::new(grid).finish().unwrap()).unwrap(),
            (),
        );
        let other = WorldPartition::with_settings(manifest, &settings).unwrap();
        let io: Box<dyn CellIo + Send> = Box::new(ScriptedIo::new(2));
        assert!(!install_partition(&mut s.world, other, io, s.rate));
    });
    assert_eq!(
        n(&ok(&mut reg, "world_grid", json!({ "session": "s1" }))["cells"]),
        4
    );
}

#[test]
fn bad_arguments_are_refused_with_the_field() {
    let (_, mut reg) = world(json!({}));
    for (tool, args, pointer) in [
        (
            "world_cell_at",
            json!({ "session": "s1", "pos": [0, 0, 0], "level": 9 }),
            "/level",
        ),
        (
            "world_drive_source",
            json!({ "session": "s1", "name": "p", "path": [[0, 0, 0]], "motion": "swim" }),
            "/motion",
        ),
        (
            "world_drive_source",
            json!({ "session": "s1", "name": "p", "path": [[0, 0, 0]], "priority": "Boss" }),
            "/priority",
        ),
        (
            "world_set_layer",
            json!({ "session": "s1", "layer": 1, "state": "On" }),
            "/state",
        ),
        (
            "world_cells",
            json!({ "session": "s1", "state": "Gone" }),
            "/state",
        ),
    ] {
        let err = call(&mut reg, tool, args.clone()).unwrap_err();
        let text = format!("{err:?} {err}");
        assert!(
            text.contains(pointer) || err.code() == "not_found",
            "{tool} {args}: {text}"
        );
    }
    // A refused drive made no source.
    let sources = ok(&mut reg, "world_sources", json!({ "session": "s1" }));
    assert_eq!(sources["sources"], json!([]));
}

#[test]
fn every_tool_meets_the_contract_and_its_permission() {
    let host = Host::with(&["s1"]);
    let surface = WorldSurface::new(host.clone() as Arc<dyn SessionAccess>);
    let tools = surface.tools();
    assert_eq!(tools.len(), 15);
    for tool in &tools {
        assert_eq!(check_contract(tool), vec![], "{}", tool.name);
        assert!(tool.name.starts_with("world_"));
    }
    assert_eq!(WORLD_INVARIANTS.len(), 7);
    let mut all = registry(&host, Grants::all());
    ok(&mut all, "world_setup", json!({ "session": "s1" }));
    // A reader reads and changes nothing.
    let mut readers = registry(&host, Grants::only([Permission::WorldRead]));
    for tool in [
        "world_grid",
        "world_cells",
        "world_sources",
        "world_streaming_stats",
        "world_timeline",
        "world_portals",
    ] {
        ok(&mut readers, tool, json!({ "session": "s1" }));
    }
    for (tool, args) in [
        (
            "world_drive_source",
            json!({ "session": "s1", "name": "p", "path": [[0, 0, 0]] }),
        ),
        (
            "world_remove_source",
            json!({ "session": "s1", "name": "p" }),
        ),
        (
            "world_load_region",
            json!({ "session": "s1", "bounds": { "min": [0, 0, 0], "max": [1, 1, 1] } }),
        ),
        ("world_unpin", json!({ "session": "s1", "pin": 0 })),
        (
            "world_set_layer",
            json!({ "session": "s1", "layer": 1, "state": "Active" }),
        ),
        (
            "world_set_portal",
            json!({ "session": "s1", "portal": 1, "sealed": true }),
        ),
        ("world_run_until", json!({ "session": "s1" })),
    ] {
        let err = call(&mut readers, tool, args).unwrap_err();
        assert_eq!(err.code(), "permission_denied", "{tool}: {err}");
    }
    // World write alone does not step the session.
    let mut writers = registry(&host, Grants::only([Permission::WorldWrite]));
    ok(
        &mut writers,
        "world_drive_source",
        json!({ "session": "s1", "name": "p", "path": [[0, 0, 0]] }),
    );
    assert!(call(&mut writers, "world_run_until", json!({ "session": "s1" })).is_err());
    let mut managers = registry(&host, Grants::only([Permission::SessionManage]));
    let run = ok(&mut managers, "world_run_until", json!({ "session": "s1" }));
    assert_eq!(run["reached"], true);
}

/// WPART-41: rooms in a generated world, and the tools that list and move their doors.
#[test]
fn portals_are_listed_opened_and_sealed() {
    let (_, mut reg) = world(json!({ "rooms": 4 }));
    let list = |reg: &mut Registry, args: Value| {
        let mut args = args;
        args["session"] = json!("s1");
        call(reg, "world_portals", args)
    };
    let set = |reg: &mut Registry, args: Value| {
        let mut args = args;
        args["session"] = json!("s1");
        call(reg, "world_set_portal", args)
    };
    let all = list(&mut reg, json!({})).unwrap();
    assert_eq!((n(&all["total"]), &all["truncated"]), (4, &json!(false)));
    let ids: Vec<u64> = all["portals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| n(&p["id"]))
        .collect();
    assert_eq!(ids, [1, 2, 3, 4]);
    // The four cells round the origin, a room each.
    let hosts: std::collections::BTreeSet<&str> = all["portals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["host"].as_str().unwrap())
        .collect();
    assert_eq!(
        hosts.into_iter().collect::<Vec<_>>(),
        ["0/511/511/0", "0/511/512/0", "0/512/511/0", "0/512/512/0"]
    );
    assert_eq!(
        all["portals"][0],
        json!({
            "id": 1, "from": 1, "to": null, "kind": "Door", "door": null,
            "centre": [-64.0, 1.1, -67.0], "openness": 0.0, "sealed": false,
            "host": "0/511/511/0", "interior_state": "Unloaded",
        })
    );
    // Filter and limit.
    let one = list(&mut reg, json!({ "interior": 3 })).unwrap();
    assert_eq!(n(&one["total"]), 1);
    assert_eq!(n(&one["portals"][0]["from"]), 3);
    let cut = list(&mut reg, json!({ "limit": 3 })).unwrap();
    assert_eq!(cut["portals"].as_array().unwrap().len(), 3);
    assert_eq!((n(&cut["total"]), &cut["truncated"]), (4, &json!(true)));
    let err = list(&mut reg, json!({ "interior": 9 })).unwrap_err();
    assert_eq!(err.code(), "not_found", "{err}");

    // Set, and read back.
    let row = set(&mut reg, json!({ "portal": 2, "openness": 0.5 })).unwrap();
    assert_eq!(
        (&row["openness"], &row["sealed"]),
        (&json!(0.5), &json!(false))
    );
    let row = set(&mut reg, json!({ "portal": 2, "sealed": true })).unwrap();
    assert_eq!(
        (&row["openness"], &row["sealed"]),
        (&json!(0.5), &json!(true))
    );
    let row = set(
        &mut reg,
        json!({ "portal": 2, "openness": 1, "sealed": false }),
    )
    .unwrap();
    assert_eq!(
        list(&mut reg, json!({ "interior": 2 })).unwrap()["portals"][0],
        row
    );
    assert_eq!(
        (&row["openness"], &row["sealed"]),
        (&json!(1.0), &json!(false))
    );

    // Refusals change nothing.
    for (args, code) in [
        (json!({ "portal": 2 }), "invalid_input"),
        (json!({ "portal": 2, "openness": 1.5 }), "invalid_input"),
        (
            json!({ "portal": 2, "openness": -0.1, "sealed": true }),
            "invalid_input",
        ),
        (json!({ "portal": 9, "openness": 1 }), "not_found"),
    ] {
        let err = set(&mut reg, args.clone()).unwrap_err();
        assert_eq!(err.code(), code, "{args}: {err}");
    }
    assert_eq!(
        list(&mut reg, json!({ "interior": 2 })).unwrap()["portals"][0],
        row
    );
}

/// An `Opening` between two interiors, in a host's own world: it takes `sealed` and no
/// openness, and is listed for both sides.
#[test]
fn an_opening_takes_no_openness() {
    use euc_ecs::EntityGuid;
    use euc_math::{DAabb, DVec3, WorldPos};
    use euc_world::{InteriorId, PortalId, PortalKind, PortalRecord};
    use euc_world_cook::InteriorDesc;

    let at = |x: f64, y: f64, z: f64| WorldPos(DVec3::new(x, y, z));
    let mut builder = ManifestBuilder::new(GridDesc::default());
    for (id, x) in [(1, 10.0), (2, 18.0)] {
        builder.add_interior(InteriorDesc {
            id: InteriorId(id),
            bounds: DAabb {
                min: at(x, 0.0, 10.0),
                max: at(x + 8.0, 3.0, 16.0),
            },
        });
    }
    let door = PortalRecord {
        id: PortalId(1),
        from: InteriorId(1),
        to: None,
        kind: PortalKind::Door,
        flags: 0,
        door: Some(EntityGuid(u64::MAX)),
        centre: at(14.0, 1.0, 10.0),
        normal: [0.0, 0.0, -1.0],
        half_extents: [0.5, 1.0],
    };
    builder.add_portal(door);
    builder.add_portal(PortalRecord {
        id: PortalId(2),
        to: Some(InteriorId(2)),
        kind: PortalKind::Opening,
        door: None,
        centre: at(18.0, 1.0, 13.0),
        normal: [1.0, 0.0, 0.0],
        ..door
    });
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    let partition = WorldPartition::with_settings(
        manifest,
        &PartitionSettings::defaults(PartitionRole::Client),
    )
    .unwrap();
    let host = Host::with(&["s1"]);
    host.on("s1", |s| {
        assert!(install_partition(
            &mut s.world,
            partition,
            Box::new(ScriptedIo::new(1)),
            60
        ));
    });
    let mut reg = registry(&host, Grants::all());
    let all = ok(&mut reg, "world_portals", json!({ "session": "s1" }));
    assert_eq!(all["portals"][0]["door"], json!(u64::MAX.to_string()));
    assert_eq!(all["portals"][1]["kind"], "Opening");
    assert_eq!(all["portals"][1]["to"], 2);
    assert_eq!(all["portals"][1]["openness"], 1.0);
    let far = ok(
        &mut reg,
        "world_portals",
        json!({ "session": "s1", "interior": 2 }),
    );
    assert_eq!(n(&far["total"]), 1);
    assert_eq!(n(&far["portals"][0]["id"]), 2);
    let err = call(
        &mut reg,
        "world_set_portal",
        json!({ "session": "s1", "portal": 2, "openness": 0, "sealed": true }),
    )
    .unwrap_err();
    assert_eq!(err.code(), "invalid_input", "{err}");
    let row = ok(
        &mut reg,
        "world_set_portal",
        json!({ "session": "s1", "portal": 2, "sealed": true }),
    );
    assert_eq!(
        (&row["openness"], &row["sealed"]),
        (&json!(1.0), &json!(true))
    );
}

#[test]
fn a_generated_worlds_rooms_stream_and_settle() {
    let setup = |args: Value| {
        let host = Host::with(&["s1"]);
        let mut reg = registry(&host, Grants::all());
        let mut args = args;
        args["session"] = json!("s1");
        let reply = call(&mut reg, "world_setup", args);
        (reply, reg)
    };
    let (none, _) = setup(json!({}));
    let (zero, mut plain) = setup(json!({ "rooms": 0 }));
    assert_eq!(none, zero, "no rooms leave the reply as it was");
    assert!(none.unwrap().get("rooms").is_none());
    let empty = ok(&mut plain, "world_portals", json!({ "session": "s1" }));
    assert_eq!(n(&empty["total"]), 0);
    // One a cell at most, and 64.
    for bad in [
        json!({ "rooms": 65 }),
        json!({ "cells_per_side": 2, "rooms": 5 }),
    ] {
        assert!(setup(bad.clone()).0.is_err(), "{bad}");
    }
    let (most, _) = setup(json!({ "cells_per_side": 8, "rooms": 64 }));
    assert_eq!(n(&most.unwrap()["rooms"]), 64);

    let (reply, mut reg) = setup(json!({ "rooms": 4 }));
    assert_eq!(n(&reply.unwrap()["rooms"]), 4);
    // Three metres outside the open door of the room round (64, 64), so the source sees in: a
    // room behind a closed one would load too, but the run does not wait for what nobody sees.
    let portals = ok(&mut reg, "world_portals", json!({ "session": "s1" }));
    let door = portals["portals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["host"] == "0/512/512/0")
        .unwrap()["id"]
        .clone();
    ok(
        &mut reg,
        "world_set_portal",
        json!({ "session": "s1", "portal": door, "openness": 1 }),
    );
    ok(
        &mut reg,
        "world_drive_source",
        json!({ "session": "s1", "name": "player", "path": [[64, 1, 58]] }),
    );
    let run = ok(&mut reg, "world_run_until", json!({ "session": "s1" }));
    assert_eq!(run["reached"], true);
    let portals = ok(&mut reg, "world_portals", json!({ "session": "s1" }));
    let states: Vec<(&Value, &Value)> = portals["portals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (&p["host"], &p["interior_state"]))
        .filter(|(_, state)| *state != "Unloaded")
        .collect();
    assert_eq!(states, [(&json!("0/512/512/0"), &json!("Active"))]);
}
