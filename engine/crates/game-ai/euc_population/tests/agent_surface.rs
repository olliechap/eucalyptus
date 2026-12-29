//! POP-05: the `pop_*` agent surface over a host's sessions.
#![cfg(feature = "tools")]

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_agent_surface::session::{SessionAccess, SessionMut};
use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError, ToolOutput};
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Rng, Vec3, WorldPos};
use euc_population::{
    install_population, send_member, ActivityRef, AgentId, AgentKind, ArchetypeId, ArchetypeRole,
    DensityCurve, DistrictRules, DistrictTable, Errand, NoHooks, PopSurface, PopulationConfig,
    PopulationDriver, PopulationProfile, ViewCone, VirtualAgent, VirtualAgentStore, VirtualPlanner,
    WeightedArchetype, DISTRICT_TABLE_VERSION, POPULATION_PROFILE_VERSION, POP_INVARIANTS,
};
use euc_world::GridDesc;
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

    fn step(&self, id: &str, ticks: u64) {
        self.on(id, |s| s.step_ticks(ticks));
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
        .register(PopSurface::new(host.clone() as Arc<dyn SessionAccess>))
        .unwrap();
    registry
}

fn call_out(registry: &mut Registry, tool: &str, args: Value) -> Result<ToolOutput, ToolError> {
    registry.call(tool, &args, &CallContext::new("test"))
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    call_out(registry, tool, args).map(|out| out.value)
}

fn ok(registry: &mut Registry, tool: &str, args: Value) -> Value {
    call(registry, tool, args.clone()).unwrap_or_else(|err| panic!("{tool} {args}: {err}"))
}

fn values(map: &Value) -> Vec<f64> {
    map["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

#[test]
fn a_session_has_no_population_until_setup() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    for (tool, args) in [
        ("pop_stats", json!({ "session": "s1" })),
        ("pop_density", json!({ "session": "s1", "pos": [0, 0, 0] })),
        ("pop_heatmap", json!({ "session": "s1", "layer": "agents" })),
        ("pop_agent", json!({ "session": "s1", "id": 1 })),
        ("pop_agents", json!({ "session": "s1" })),
        ("pop_set_sources", json!({ "session": "s1", "sources": [] })),
        ("pop_spawn", json!({ "session": "s1", "pos": [0, 0, 0] })),
        ("pop_set_clock", json!({ "session": "s1", "hour": 8 })),
    ] {
        let err = call(&mut reg, tool, args).unwrap_err();
        assert_eq!(err.code(), "not_found", "{tool}: {err}");
        assert!(err.to_string().contains("pop_setup"), "{tool}: {err}");
    }
    let err = call(&mut reg, "pop_stats", json!({ "session": "s9" })).unwrap_err();
    assert_eq!(err.code(), "not_found");
}

#[test]
fn setup_paints_a_city_of_rings_and_spreads_its_agents() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    let out = ok(&mut reg, "pop_setup", json!({ "session": "s1", "seed": 3 }));
    assert_eq!(out["bounds"]["min"], json!([-512.0, 0.0, -512.0]));
    assert_eq!(out["bounds"]["max"], json!([512.0, 0.0, 512.0]));
    assert_eq!(out["tile_m"], 32.0);
    let districts = out["districts"].as_array().unwrap();
    let names: Vec<&str> = districts
        .iter()
        .map(|d| d["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["core", "mixed", "residential", "parkland"]);
    let made = &out["agents"];
    let (peds, cars) = (
        made["pedestrians"].as_u64().unwrap(),
        made["vehicles"].as_u64().unwrap(),
    );
    assert_eq!(peds + cars, 2_000);
    // A quarter drive where they can: the parkland ring, the outer 28 of 64 cells, has no
    // vehicles, so about 0.25 × 36 / 64 of them.
    assert!((220..350).contains(&cars), "{cars}");

    // Once per session.
    let err = call(&mut reg, "pop_setup", json!({ "session": "s1" })).unwrap_err();
    assert!(err.to_string().contains("already has population"), "{err}");

    let stats = ok(&mut reg, "pop_stats", json!({ "session": "s1" }));
    assert_eq!(stats["agents"], 2_000);
    assert_eq!(stats["by_tier"]["Virtual"], 2_000);
    assert_eq!(stats["spawned"], 0);
    assert_eq!(stats["rules"]["tier_distances_m"]["minimal"], 400.0);
    assert_eq!(stats["rules"]["dwell_ticks"], 120);
    // No source: no field.
    assert_eq!(stats["density"]["tiles"], 0);

    // The district layer: the core in the middle, parkland at the edge, nothing outside.
    let map = ok(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "district", "radius_m": 512 }),
    );
    let (w, h) = (
        map["width"].as_u64().unwrap(),
        map["height"].as_u64().unwrap(),
    );
    assert!((32..=33).contains(&w) && w == h, "{w} by {h}");
    let v = values(&map);
    let at = |x: u64, z: u64| v[(z * w + x) as usize];
    assert_eq!(at(w / 2, h / 2), 0.0);
    assert_eq!(at(0, 0), 3.0);
    assert_eq!(map["origin"], json!([-512.0, 0.0, -512.0]));

    // Every agent is somewhere on the agents layer.
    let agents = ok(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "agents", "radius_m": 600 }),
    );
    assert_eq!(agents["sum"], 2_000.0);
    let peds_map = ok(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "pedestrians", "radius_m": 600 }),
    );
    assert_eq!(peds_map["sum"].as_f64().unwrap() as u64, peds);
}

#[test]
fn density_reads_target_actual_and_error_and_follow_the_pinned_clock() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    ok(
        &mut reg,
        "pop_setup",
        json!({ "session": "s1", "agents": 0 }),
    );
    ok(
        &mut reg,
        "pop_spawn",
        json!({ "session": "s1", "pos": [10, 0, 10], "count": 7 }),
    );
    ok(
        &mut reg,
        "pop_spawn",
        json!({ "session": "s1", "pos": [10, 0, 10], "count": 2, "kind": "Vehicle" }),
    );
    let read = |reg: &mut Registry| {
        ok(
            reg,
            "pop_density",
            json!({ "session": "s1", "pos": [10, 0, 10] }),
        )
    };
    // No world clock: noon on weekday 0, clear.
    let noon = read(&mut reg);
    assert_eq!(noon["district"]["name"], "core");
    assert_eq!(noon["inputs"]["hour"], 12.0);
    assert_eq!(noon["inputs"]["weather"], "Clear");
    assert_eq!(noon["capacity"]["sidewalk_m2"], 600.0);
    // 40 a 1,000 m² of 600 m²; 30 a km of 256 m.
    let ped = noon["target"]["pedestrians"].as_f64().unwrap();
    let car = noon["target"]["vehicles"].as_f64().unwrap();
    assert!((ped - 24.0).abs() < 1e-3, "{ped}");
    assert!((car - 7.68).abs() < 1e-3, "{car}");
    assert_eq!(noon["actual"]["pedestrians"], 7);
    assert_eq!(noon["actual"]["vehicles"], 2);
    assert_eq!(noon["actual"]["live"], 0);
    let err = noon["error"]["pedestrians"].as_f64().unwrap();
    assert!((err - (7.0 - 24.0)).abs() < 1e-3, "{err}");

    // Rush hour, then the small hours, then rain on a Sunday.
    ok(
        &mut reg,
        "pop_set_clock",
        json!({ "session": "s1", "hour": 8 }),
    );
    let rush = read(&mut reg)["target"]["pedestrians"].as_f64().unwrap();
    assert!((rush - 36.0).abs() < 1e-3, "{rush}");
    ok(
        &mut reg,
        "pop_set_clock",
        json!({ "session": "s1", "hour": 3 }),
    );
    let night = read(&mut reg)["target"]["pedestrians"].as_f64().unwrap();
    assert!((night - 4.8).abs() < 1e-3, "{night}");
    let pinned = ok(
        &mut reg,
        "pop_set_clock",
        json!({ "session": "s1", "hour": 12, "weekday": 6, "weather": "Rain" }),
    );
    assert_eq!(pinned["inputs"]["weather"], "Rain");
    let wet = read(&mut reg)["target"]["pedestrians"].as_f64().unwrap();
    assert!((wet - 24.0 * 0.7 * 0.7).abs() < 1e-3, "{wet}");
    ok(
        &mut reg,
        "pop_set_clock",
        json!({ "session": "s1", "clear": true }),
    );
    assert_eq!(read(&mut reg)["target"], noon["target"]);

    // A heatmap's target is the tile's target, and its error is actual minus target.
    let map = ok(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "target_pedestrians", "centre": [10, 0, 10], "radius_m": 64 }),
    );
    let first = (
        map["first_tile"]["x"].as_u64().unwrap(),
        map["first_tile"]["z"].as_u64().unwrap(),
    );
    let w = map["width"].as_u64().unwrap();
    let tile = (
        noon["tile"]["x"].as_u64().unwrap(),
        noon["tile"]["z"].as_u64().unwrap(),
    );
    let i = ((tile.1 - first.1) * w + (tile.0 - first.0)) as usize;
    assert!((values(&map)[i] - ped).abs() < 1e-3);
    let errors = ok(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "error_pedestrians", "centre": [10, 0, 10], "radius_m": 64 }),
    );
    assert!((values(&errors)[i] - (7.0 - ped)).abs() < 1e-3);
    // Capacity layers read the map.
    let lanes = ok(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "lane_m", "centre": [10, 0, 10], "radius_m": 64 }),
    );
    assert_eq!(values(&lanes)[i], 256.0);
}

#[test]
fn sources_bring_agents_alive_out_of_view_and_send_them_back() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    ok(
        &mut reg,
        "pop_setup",
        json!({ "session": "s1", "cells_per_side": 16, "agents": 4000, "seed": 5 }),
    );
    let forward = [0.0, 0.0, -1.0];
    ok(
        &mut reg,
        "pop_set_sources",
        json!({ "session": "s1", "sources": [{ "pos": [0, 0, 0], "forward": forward, "fov_deg": 90 }] }),
    );
    host.step("s1", 30);
    let stats = ok(&mut reg, "pop_stats", json!({ "session": "s1" }));
    let spawned = stats["spawned"].as_u64().unwrap();
    assert!(spawned > 100, "{stats}");
    assert_eq!(stats["live_entities"].as_u64().unwrap(), spawned);
    assert!(stats["density"]["tiles"].as_u64().unwrap() > 400);
    assert!(stats["density"]["target_pedestrians"].as_f64().unwrap() > 0.0);
    assert_eq!(
        stats["sources"][0]["view"]["half_angle_deg"]
            .as_f64()
            .unwrap()
            .round(),
        55.0
    );

    // Every live member is within the Minimal distance, past the minimum spawn distance and,
    // having come alive this run, out of the camera's view.
    let cone = ViewCone::from_fov(Vec3::new(0.0, 0.0, -1.0), 90f32.to_radians(), 2000.0);
    let mut live = 0;
    for tier in ["Active", "Reduced", "Minimal"] {
        let list = ok(
            &mut reg,
            "pop_agents",
            json!({ "session": "s1", "tier": tier, "limit": 1000 }),
        );
        for row in list["agents"].as_array().unwrap() {
            let p: Vec<f64> = row["pos"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            let d = (p[0] * p[0] + p[2] * p[2]).sqrt();
            assert!((25.0..=400.0 * 1.2).contains(&d), "{row}");
            let at = WorldPos(DVec3::new(p[0], p[1], p[2]));
            assert!(!cone.sees(WorldPos::ORIGIN, at), "{row} came alive in view");
            live += 1;
        }
    }
    assert_eq!(live, spawned);
    let live_map = ok(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "live", "radius_m": 1024 }),
    );
    assert_eq!(live_map["sum"].as_f64().unwrap() as u64, spawned);

    // One of them, through pop_agent: its entity and tier agree.
    let one = ok(
        &mut reg,
        "pop_agents",
        json!({ "session": "s1", "tier": "Minimal", "limit": 1 }),
    )["agents"][0]["id"]
        .as_u64()
        .unwrap();
    let a = ok(&mut reg, "pop_agent", json!({ "session": "s1", "id": one }));
    assert_eq!(a["tier"], "Minimal");
    assert!(a["entity"].is_u64());

    // The source leaves: after the dwell everyone goes back, keeping their ids.
    ok(
        &mut reg,
        "pop_set_sources",
        json!({ "session": "s1", "sources": [{ "pos": [20000, 0, 0] }] }),
    );
    host.step("s1", 400);
    let stats = ok(&mut reg, "pop_stats", json!({ "session": "s1" }));
    assert_eq!(stats["spawned"], 0, "{stats}");
    assert_eq!(stats["agents"], 4000);
    let a = ok(&mut reg, "pop_agent", json!({ "session": "s1", "id": one }));
    assert_eq!(a["tier"], "Virtual");
    assert!(a["entity"].is_null());
    assert_eq!(a["id"], one);
}

#[test]
fn the_same_calls_give_the_same_population() {
    let host = Host::with(&["s1", "s2"]);
    let mut reg = registry(&host, Grants::all());
    for id in ["s1", "s2"] {
        ok(
            &mut reg,
            "pop_setup",
            json!({ "session": id, "agents": 3000, "seed": 9, "vehicle_share": 0.4 }),
        );
        ok(
            &mut reg,
            "pop_spawn",
            json!({ "session": id, "pos": [-200, 0, 100], "count": 40, "radius_m": 50 }),
        );
        ok(
            &mut reg,
            "pop_set_sources",
            json!({ "session": id, "sources": [{ "pos": [100, 0, 0] }] }),
        );
    }
    host.step("s1", 900);
    host.step("s2", 600);
    host.step("s2", 300);
    let read = |reg: &mut Registry, id: &str| {
        let mut stats = ok(reg, "pop_stats", json!({ "session": id }));
        let map = ok(
            reg,
            "pop_heatmap",
            json!({ "session": id, "layer": "agents", "radius_m": 600 }),
        );
        let agent = ok(reg, "pop_agent", json!({ "session": id, "id": 17 }));
        stats["sources"] = Value::Null;
        (stats, map["values"].clone(), agent)
    };
    let one = read(&mut reg, "s1");
    let two = read(&mut reg, "s2");
    assert_eq!(one, two);
    // And they moved: errands ran.
    assert!(one.0["travelling"].as_u64().unwrap() > 0, "{}", one.0);
}

#[test]
fn spawned_agents_take_ids_after_the_last_and_read_back() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    ok(
        &mut reg,
        "pop_setup",
        json!({ "session": "s1", "agents": 10 }),
    );
    let out = ok(
        &mut reg,
        "pop_spawn",
        json!({ "session": "s1", "pos": [100, 0, -100], "count": 5, "radius_m": 30, "notable": true, "dwell_s": 10 }),
    );
    assert_eq!(out["first_id"], 11);
    assert_eq!(out["last_id"], 15);
    assert_eq!(out["agents"], 15);
    let a = ok(&mut reg, "pop_agent", json!({ "session": "s1", "id": 13 }));
    assert_eq!(a["kind"], "Pedestrian");
    assert_eq!(a["flags"]["notable"], true);
    assert_eq!(a["motion"]["dwell"]["until_tick"], 600);
    // The core's profile picks pedestrian archetype 1 or 2.
    let archetype = a["archetype"].as_u64().unwrap();
    assert!(archetype == 1 || archetype == 2, "{a}");
    let p: Vec<f64> = a["pos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(((p[0] - 100.0).powi(2) + (p[2] + 100.0).powi(2)).sqrt() <= 30.0);
    let near = ok(
        &mut reg,
        "pop_agents",
        json!({ "session": "s1", "centre": [100, 0, -100], "radius_m": 31 }),
    );
    let ids: Vec<u64> = near["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_u64().unwrap())
        .filter(|id| *id > 10)
        .collect();
    assert_eq!(ids, [11, 12, 13, 14, 15]);
    let limited = ok(
        &mut reg,
        "pop_agents",
        json!({ "session": "s1", "limit": 3 }),
    );
    assert_eq!(limited["total"], 15);
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["agents"].as_array().unwrap().len(), 3);
    let err = call(&mut reg, "pop_agent", json!({ "session": "s1", "id": 99 })).unwrap_err();
    assert_eq!(err.code(), "not_found");
}

fn quiet_profile(name: &str) -> PopulationProfile {
    PopulationProfile {
        version: POPULATION_PROFILE_VERSION,
        name: name.into(),
        archetypes: vec![WeightedArchetype {
            archetype: ArchetypeId(77),
            role: ArchetypeRole::Pedestrian,
            weight: 1.0,
        }],
        pedestrians: DensityCurve::flat(10.0),
        ..PopulationProfile::default()
    }
}

#[test]
fn a_games_tables_paint_the_city() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    let table = DistrictTable {
        version: DISTRICT_TABLE_VERSION,
        districts: vec![
            DistrictRules::new(euc_population::DistrictId(5), "plaza", "a"),
            DistrictRules::new(euc_population::DistrictId(9), "suburb", "b"),
        ],
    };
    let out = ok(
        &mut reg,
        "pop_setup",
        json!({
            "session": "s1",
            "agents": 100,
            "profiles": [quiet_profile("a").to_ron().unwrap(), quiet_profile("b").to_ron().unwrap()],
            "districts": table.to_ron().unwrap(),
        }),
    );
    assert_eq!(out["districts"][0]["name"], "plaza");
    assert_eq!(out["agents"]["vehicles"], 0);
    let d = ok(
        &mut reg,
        "pop_density",
        json!({ "session": "s1", "pos": [0, 0, 0] }),
    );
    assert_eq!(d["district"]["id"], 5);
    assert_eq!(d["district"]["profile"], "a");
    // 10 a 1,000 m² of 400 m².
    assert!((d["target"]["pedestrians"].as_f64().unwrap() - 4.0).abs() < 1e-3);
    let edge = ok(
        &mut reg,
        "pop_density",
        json!({ "session": "s1", "pos": [-500, 0, -500] }),
    );
    assert_eq!(edge["district"]["id"], 9);
    let a = ok(&mut reg, "pop_agent", json!({ "session": "s1", "id": 1 }));
    assert_eq!(a["archetype"], 77);

    // Both or neither, and tables that check.
    let host = Host::with(&["s2"]);
    let mut reg = registry(&host, Grants::all());
    let err = call(
        &mut reg,
        "pop_setup",
        json!({ "session": "s2", "profiles": [] }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("/profiles"), "{err}");
    let err = call(
        &mut reg,
        "pop_setup",
        json!({ "session": "s2", "profiles": ["(nope)"], "districts": table.to_ron().unwrap() }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("/profiles/0"), "{err}");
    let err = call(
        &mut reg,
        "pop_setup",
        json!({ "session": "s2", "profiles": [quiet_profile("a").to_ron().unwrap()], "districts": table.to_ron().unwrap() }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("/districts"), "{err}");
}

/// Stays where it is.
struct Stay;

impl VirtualPlanner for Stay {
    fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
        Errand {
            activity: agent.activity,
            destination: agent.pos,
            dwell_s: 1000.0,
        }
    }
}

#[test]
fn a_hosts_own_population_takes_the_same_tools() {
    let host = Host::with(&["s1"]);
    host.on("s1", |s| {
        install_population(
            &mut s.world,
            GridDesc::default(),
            PopulationConfig::default(),
            PopulationDriver::new(Stay, NoHooks),
        )
        .unwrap();
        let store = s.world.resource_mut::<VirtualAgentStore>().unwrap();
        for id in 1..=3 {
            store
                .insert(VirtualAgent::new(
                    AgentId(id),
                    AgentKind::Vehicle,
                    ArchetypeId(4),
                    1,
                    WorldPos(DVec3::new(id as f64 * 10.0, 0.0, 0.0)),
                    ActivityRef(2),
                    0,
                ))
                .unwrap();
        }
        s.tick = 50;
    });
    let mut reg = registry(&host, Grants::all());
    let stats = ok(&mut reg, "pop_stats", json!({ "session": "s1" }));
    assert_eq!(stats["agents"], 3);
    assert_eq!(stats["by_kind"]["Vehicle"], 3);
    assert_eq!(stats["tick"], 50);
    assert!(stats["density"].is_null());
    let a = ok(&mut reg, "pop_agent", json!({ "session": "s1", "id": 2 }));
    assert_eq!(a["pos"], json!([20.0, 0.0, 0.0]));
    assert_eq!(a["activity"], 2);
    // Density needs tables this host did not add.
    let err = call(
        &mut reg,
        "pop_density",
        json!({ "session": "s1", "pos": [0, 0, 0] }),
    )
    .unwrap_err();
    assert_eq!(err.code(), "not_found");
    assert!(err.to_string().contains("PopulationTables"), "{err}");
    let counts = ok(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "vehicles", "radius_m": 64 }),
    );
    assert_eq!(counts["sum"], 3.0);
}

#[test]
fn a_heatmap_comes_as_a_png_when_asked() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    ok(&mut reg, "pop_setup", json!({ "session": "s1" }));
    let out = call_out(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "target_vehicles", "radius_m": 512, "png": true }),
    )
    .unwrap();
    assert_eq!(out.value["png"], true);
    assert_eq!(out.images.len(), 1);
    let png = &out.images[0];
    assert_eq!(png.mime, "image/png");
    assert_eq!(&png.bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png.bytes[12..16], b"IHDR");
    let side = |at: usize| u32::from_be_bytes(png.bytes[at..at + 4].try_into().unwrap());
    let w = out.value["width"].as_u64().unwrap() as u32;
    let scale = side(16) / w;
    assert!(scale >= 1 && side(16) == w * scale && side(20) % scale == 0);
    // Grey, 8 bits; the stored image is every row with its filter byte.
    assert_eq!(&png.bytes[24..26], &[8, 0]);
    assert!(png.bytes.len() as u32 > side(16) * side(20));
    let plain = call_out(
        &mut reg,
        "pop_heatmap",
        json!({ "session": "s1", "layer": "target_vehicles" }),
    )
    .unwrap();
    assert!(plain.images.is_empty());
}

#[test]
fn bad_arguments_name_their_field() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    ok(
        &mut reg,
        "pop_setup",
        json!({ "session": "s1", "agents": 5 }),
    );
    for (tool, args, field) in [
        (
            "pop_heatmap",
            json!({ "session": "s1", "layer": "agents", "radius_m": 4096 }),
            "/radius_m",
        ),
        (
            "pop_set_sources",
            json!({ "session": "s1", "sources": [{ "pos": [0, 0, 0], "forward": [0, 0, 0] }] }),
            "/sources/0/forward",
        ),
        (
            "pop_spawn",
            json!({ "session": "s1", "pos": [0, 0, 0], "archetype": 1_u64 << 40 }),
            "/archetype",
        ),
    ] {
        let err = call(&mut reg, tool, args).unwrap_err();
        assert!(err.to_string().contains(field), "{tool}: {err}");
    }
    // The schema refuses the rest before the handler runs.
    for (tool, args) in [
        ("pop_heatmap", json!({ "session": "s1", "layer": "nope" })),
        ("pop_density", json!({ "session": "s1", "pos": "here" })),
        (
            "pop_set_clock",
            json!({ "session": "s1", "weather": "Hail" }),
        ),
        (
            "pop_spawn",
            json!({ "session": "s1", "pos": [0, 0, 0], "count": 0 }),
        ),
        (
            "pop_setup",
            json!({ "session": "s1", "cells_per_side": 65 }),
        ),
    ] {
        assert!(call(&mut reg, tool, args.clone()).is_err(), "{tool} {args}");
    }
}

#[test]
fn reads_need_world_read_and_writes_world_write() {
    let host = Host::with(&["s1"]);
    ok(
        &mut registry(&host, Grants::all()),
        "pop_setup",
        json!({ "session": "s1", "agents": 20 }),
    );
    let mut readers = registry(&host, Grants::only([Permission::WorldRead]));
    for (tool, args) in [
        ("pop_stats", json!({ "session": "s1" })),
        ("pop_density", json!({ "session": "s1", "pos": [0, 0, 0] })),
        ("pop_heatmap", json!({ "session": "s1", "layer": "agents" })),
        ("pop_agent", json!({ "session": "s1", "id": 1 })),
        ("pop_agents", json!({ "session": "s1" })),
    ] {
        ok(&mut readers, tool, args);
    }
    for (tool, args) in [
        ("pop_setup", json!({ "session": "s1" })),
        ("pop_set_sources", json!({ "session": "s1", "sources": [] })),
        ("pop_spawn", json!({ "session": "s1", "pos": [0, 0, 0] })),
        ("pop_set_clock", json!({ "session": "s1", "hour": 1 })),
    ] {
        let err = call(&mut readers, tool, args).unwrap_err();
        assert_eq!(err.code(), "permission_denied", "{tool}: {err}");
    }
    let mut writers = registry(&host, Grants::only([Permission::WorldWrite]));
    ok(
        &mut writers,
        "pop_set_sources",
        json!({ "session": "s1", "sources": [] }),
    );
    assert!(call(&mut writers, "pop_stats", json!({ "session": "s1" })).is_err());
    assert_eq!(POP_INVARIANTS.len(), 6);
}

#[test]
fn an_agent_shows_its_trip() {
    let mut town = town::Town::new(roads::cross(300.0).graph(), town::anywhere(), NoHooks);
    town.sources(town::everywhere(0.0, 0.0));
    town.add(town::record(0, 1, town::at(-250.0, 1.75), 1));
    town.populate();
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    let mut look = |town: &mut town::Town| {
        host.on("s1", |s| std::mem::swap(&mut s.world, &mut town.world));
        let args = json!({ "session": "s1", "id": 0, "at_tick": 0 });
        let agent = ok(&mut reg, "pop_agent", args);
        host.on("s1", |s| std::mem::swap(&mut s.world, &mut town.world));
        agent["trip"].clone()
    };
    assert!(look(&mut town).is_null());
    let errand = Errand {
        activity: ActivityRef(2),
        destination: town::at(-6.0, 100.0),
        dwell_s: 3.0,
    };
    send_member(&mut town.world, AgentId(0), errand, true).unwrap();
    // It waits for a plan first.
    while look(&mut town)["junctions_left"].is_null() {
        town.populate();
        assert!(town.tick < 30);
    }
    let mut trip = json!({
        "to": [-6.0, 0.0, 100.0], "stops": true, "junctions_left": 1, "stands": false,
        "at_kerb": false
    });
    assert_eq!(look(&mut town), trip);
    let mut ticks = 0;
    while look(&mut town)["stands"] == false {
        town.populate();
        ticks += 1;
        assert!(ticks < 60 * town::HZ, "it does not come");
    }
    trip["junctions_left"] = json!(0);
    trip["stands"] = json!(true);
    assert_eq!(look(&mut town), trip);
    for _ in 0..4 * town::HZ {
        town.populate();
    }
    assert!(look(&mut town).is_null());
}
