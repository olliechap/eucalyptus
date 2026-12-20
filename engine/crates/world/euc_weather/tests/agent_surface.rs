//! WTHR-08: the `env_*` agent surface over a host's sessions.
#![cfg(feature = "tools")]

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_agent_surface::session::{SessionAccess, SessionMut};
use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_ecs::{World, WorldDesc};
use euc_weather::{EnvSurface, WeatherGrid, WorldClock, ENV_INVARIANTS};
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
        .register(EnvSurface::new(host.clone() as Arc<dyn SessionAccess>))
        .unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

fn seconds(host: &Host, id: &str) -> f64 {
    host.on(id, |s| {
        s.world.resource::<WorldClock>().unwrap().game_seconds
    })
}

const NOON_DAY_100: f64 = 99.0 * 86_400.0 + 43_200.0;

#[test]
fn a_session_has_no_weather_until_setup() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    for (tool, args) in [
        ("env_time_get", json!({ "session": "s1" })),
        (
            "env_weather_at",
            json!({ "session": "s1", "pos": [0, 0, 0] }),
        ),
        (
            "env_fast_forward",
            json!({ "session": "s1", "game_seconds": 10 }),
        ),
    ] {
        let err = call(&mut reg, tool, args).unwrap_err();
        assert_eq!(err.code(), "not_found", "{tool}: {err}");
        assert!(err.to_string().contains("env_setup"), "{err}");
    }
    assert!(call(&mut reg, "env_time_get", json!({ "session": "nope" })).is_err());

    let made = call(
        &mut reg,
        "env_setup",
        json!({ "session": "s1", "game_seconds": NOON_DAY_100, "seed": 7, "width": 4, "height": 3 }),
    )
    .unwrap();
    assert_eq!(made["game_seconds"], NOON_DAY_100);
    assert_eq!(made["day_of_year"], 100);
    assert_eq!(made["hour"], 12.0);
    assert_eq!(made["season"], "Spring");
    assert_eq!(made["regions"]["width"], 4);
    assert!(made["sun"]["elevation_deg"].as_f64().unwrap() > 40.0);
    host.on("s1", |s| {
        let grid = s.world.resource::<WeatherGrid>().unwrap();
        assert_eq!((grid.region_count(), grid.desc().seed), (12, 7));
        assert_eq!(grid.now_s(), NOON_DAY_100);
    });
    // Once per session; bad sizes are refused.
    assert!(call(&mut reg, "env_setup", json!({ "session": "s1" })).is_err());
    let other = Host::with(&["s1"]);
    let mut reg2 = registry(&other, Grants::all());
    for bad in [
        json!({ "session": "s1", "width": 0 }),
        json!({ "session": "s1", "width": 1024, "height": 11 }),
        json!({ "session": "s1", "cell_m": 100 }),
        json!({ "session": "s1", "latitude_deg": 120 }),
        json!({ "session": "s1", "time_scale": -1 }),
    ] {
        assert!(call(&mut reg2, "env_setup", bad.clone()).is_err(), "{bad}");
    }
    // A refused setup left nothing behind.
    assert!(call(&mut reg2, "env_time_get", json!({ "session": "s1" })).is_err());
}

#[test]
fn the_clock_reads_and_sets_and_ticks_with_the_session() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    call(
        &mut reg,
        "env_setup",
        json!({ "session": "s1", "time_scale": 60 }),
    )
    .unwrap();
    let start = call(&mut reg, "env_time_get", json!({ "session": "s1" })).unwrap();
    assert_eq!(start["game_seconds"], 0.0);
    assert_eq!(
        (start["time_scale"].as_f64(), start["paused"].as_bool()),
        (Some(60.0), Some(false))
    );
    // The session's own stepping moves the clock: 60 ticks at 60 Hz and 60x is a game minute.
    host.on("s1", |s| s.step_ticks(60));
    let later = call(&mut reg, "env_time_get", json!({ "session": "s1" })).unwrap();
    assert!((later["game_seconds"].as_f64().unwrap() - 60.0).abs() < 1e-9);

    let set = call(
        &mut reg,
        "env_time_set",
        json!({ "session": "s1", "game_seconds": 6.5 * 3600.0, "time_scale": 1, "paused": true }),
    )
    .unwrap();
    assert_eq!(set["hour"], 6.5);
    assert_eq!(set["paused"], true);
    // The weather came along to the new time without a tick.
    host.on("s1", |s| {
        assert_eq!(
            s.world.resource::<WeatherGrid>().unwrap().now_s(),
            6.5 * 3600.0
        );
    });
    host.on("s1", |s| s.step_ticks(120));
    assert_eq!(seconds(&host, "s1"), 6.5 * 3600.0); // paused
                                                    // A change of tick rate is picked up at the next env call.
    call(
        &mut reg,
        "env_time_set",
        json!({ "session": "s1", "paused": false }),
    )
    .unwrap();
    host.on("s1", |s| s.set_tick_rate(30).unwrap());
    call(&mut reg, "env_time_get", json!({ "session": "s1" })).unwrap();
    host.on("s1", |s| s.step_ticks(30));
    assert!((seconds(&host, "s1") - (6.5 * 3600.0 + 1.0)).abs() < 1e-9);
    for bad in [
        json!({ "session": "s1", "game_seconds": -5 }),
        json!({ "session": "s1", "game_seconds": "noon" }),
        json!({ "session": "s1", "time_scale": 5000 }),
    ] {
        assert!(call(&mut reg, "env_time_set", bad).is_err());
    }
}

/// The gate: `env_fast_forward` lands on the same `game_seconds`, to the bit, as a live run
/// of the same number of ticks, with the same weather.
#[test]
fn fast_forward_matches_a_live_run() {
    let host = Host::with(&["fast", "live"]);
    let mut reg = registry(&host, Grants::all());
    for id in ["fast", "live"] {
        call(
            &mut reg,
            "env_setup",
            json!({ "session": id, "game_seconds": NOON_DAY_100, "seed": 3 }),
        )
        .unwrap();
        call(
            &mut reg,
            "env_front_spawn",
            json!({ "session": id, "kind": "StormCell", "centre": [-9000, 0, 500], "velocity_m_s": [12, 0, 0] }),
        )
        .unwrap();
    }
    // Six game hours on: at 120x and 60 Hz that is 10,800 ticks, more than one call runs.
    let target = NOON_DAY_100 + 6.0 * 3600.0;
    let first = call(
        &mut reg,
        "env_fast_forward",
        json!({ "session": "fast", "game_seconds": target }),
    )
    .unwrap();
    assert_eq!(first["ticks"], 10_000);
    assert_eq!(first["reached"], false);
    let second = call(
        &mut reg,
        "env_fast_forward",
        json!({ "session": "fast", "game_seconds": target }),
    )
    .unwrap();
    assert_eq!(second["reached"], true);
    let ticks = 10_000 + second["ticks"].as_u64().unwrap();
    assert!((10_799..=10_801).contains(&ticks), "{ticks}");
    let reached = second["game_seconds"].as_f64().unwrap();
    // It stops on the first tick at or past the target.
    assert!(
        reached >= target && reached < target + 2.0 + 1e-6,
        "{reached}"
    );
    assert_eq!(host.on("fast", |s| s.tick), ticks);

    // The live run: the host steps the same number of ticks itself.
    host.on("live", |s| s.step_ticks(ticks));
    assert_eq!(
        seconds(&host, "live").to_bits(),
        seconds(&host, "fast").to_bits()
    );
    assert_eq!(seconds(&host, "fast"), reached);
    for pos in [[0, 0, 0], [-5000, 0, 3000], [7000, 0, -7000]] {
        let weather = |reg: &mut Registry, id: &str| {
            call(reg, "env_weather_at", json!({ "session": id, "pos": pos })).unwrap()
        };
        assert_eq!(weather(&mut reg, "fast"), weather(&mut reg, "live"));
        let ground = |reg: &mut Registry, id: &str| {
            call(
                reg,
                "env_wetness_sample",
                json!({ "session": id, "pos": pos }),
            )
            .unwrap()
        };
        assert_eq!(ground(&mut reg, "fast"), ground(&mut reg, "live"));
        let wind = |reg: &mut Registry, id: &str| {
            call(
                reg,
                "env_wind_sample",
                json!({ "session": id, "pos": pos, "altitude_m": 10 }),
            )
            .unwrap()
        };
        assert_eq!(wind(&mut reg, "fast"), wind(&mut reg, "live"));
    }
    // Already there: no ticks. A cap stops it short. A frozen clock cannot get there.
    let again = call(
        &mut reg,
        "env_fast_forward",
        json!({ "session": "fast", "game_seconds": target }),
    )
    .unwrap();
    assert_eq!(
        (again["ticks"].as_u64(), again["reached"].as_bool()),
        (Some(0), Some(true))
    );
    let capped = call(
        &mut reg,
        "env_fast_forward",
        json!({ "session": "fast", "game_seconds": target + 3600.0, "max_ticks": 5 }),
    )
    .unwrap();
    assert_eq!(
        (capped["ticks"].as_u64(), capped["reached"].as_bool()),
        (Some(5), Some(false))
    );
    call(
        &mut reg,
        "env_time_set",
        json!({ "session": "fast", "time_scale": 0 }),
    )
    .unwrap();
    let frozen = call(
        &mut reg,
        "env_fast_forward",
        json!({ "session": "fast", "game_seconds": target + 86_400.0 }),
    );
    assert!(frozen.unwrap_err().to_string().contains("env_time_set"));
    assert!(call(&mut reg, "env_fast_forward", json!({ "session": "fast" })).is_err());
}

#[test]
fn weather_fronts_and_overrides_are_set_through_the_tools() {
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    call(
        &mut reg,
        "env_setup",
        json!({ "session": "s1", "game_seconds": NOON_DAY_100, "time_scale": 1 }),
    )
    .unwrap();
    let here = json!([1024, 0, 1024]);
    let at = call(
        &mut reg,
        "env_weather_at",
        json!({ "session": "s1", "pos": here }),
    )
    .unwrap();
    let region = at["region"].as_u64().unwrap();
    assert_eq!(region, 4 * 8 + 4);
    assert_eq!(
        (at["fronts"].as_u64(), at["overrides"].as_u64()),
        (Some(0), Some(0))
    );

    // Set the region and its neighbours: the point reads it back.
    let set = call(
        &mut reg,
        "env_weather_set",
        json!({ "session": "s1", "region": region, "state": { "kind": "Rain", "intensity": 0.5, "precip_mm_per_h": 9.0 } }),
    )
    .unwrap();
    assert_eq!(set["state"]["kind"], "Rain");
    assert_eq!(set["state"]["precip_mm_per_h"], 9.0);
    for bad in [
        json!({ "session": "s1", "region": 64, "state": { "kind": "Rain" } }),
        json!({ "session": "s1", "region": 1, "state": { "kind": "Hail" } }),
        json!({ "session": "s1", "region": 1, "state": { "kind": "Rain", "intensity": "lots" } }),
        json!({ "session": "s1", "region": 1 }),
    ] {
        assert!(
            call(&mut reg, "env_weather_set", bad.clone()).is_err(),
            "{bad}"
        );
    }

    // An override beats it; the higher rank shows; popping restores.
    let mission = call(
        &mut reg,
        "env_override_push",
        json!({ "session": "s1", "rank": 20, "state": { "kind": "Fog", "intensity": 1.0 } }),
    )
    .unwrap();
    let cinematic = call(
        &mut reg,
        "env_override_push",
        json!({ "session": "s1", "region": region, "state": { "kind": "Snow", "temperature_c": -7.0 } }),
    )
    .unwrap();
    assert_eq!(cinematic["rank"], 30);
    let shown = |reg: &mut Registry, pos: Value| {
        call(
            reg,
            "env_weather_at",
            json!({ "session": "s1", "pos": pos }),
        )
        .unwrap()
    };
    let region_centre = json!([1024.0, 0, 1024.0]);
    assert_eq!(shown(&mut reg, region_centre.clone())["kind"], "Snow");
    assert_eq!(
        shown(&mut reg, region_centre.clone())["temperature_c"],
        -7.0
    );
    assert_eq!(shown(&mut reg, json!([-7000, 0, -7000]))["kind"], "Fog");
    call(
        &mut reg,
        "env_override_pop",
        json!({ "session": "s1", "override_id": cinematic["override_id"] }),
    )
    .unwrap();
    assert_eq!(shown(&mut reg, region_centre.clone())["kind"], "Fog");
    let popped = call(
        &mut reg,
        "env_override_pop",
        json!({ "session": "s1", "override_id": mission["override_id"] }),
    )
    .unwrap();
    assert_eq!(popped["overrides"], 0);
    assert_eq!(shown(&mut reg, region_centre.clone())["kind"], "Rain");
    assert!(call(
        &mut reg,
        "env_override_pop",
        json!({ "session": "s1", "override_id": 99 })
    )
    .is_err());
    assert!(call(
        &mut reg,
        "env_override_push",
        json!({ "session": "s1", "rank": 99999, "state": { "kind": "Fog" } })
    )
    .is_err());

    // A front: spawned, it builds as the session steps, and the wind under it picks up.
    let wind = |reg: &mut Registry| {
        call(
            reg,
            "env_wind_sample",
            json!({ "session": "s1", "pos": [-6000, 0, -6000], "altitude_m": 10 }),
        )
        .unwrap()
    };
    let calm = wind(&mut reg);
    let front = call(
        &mut reg,
        "env_front_spawn",
        json!({ "session": "s1", "kind": "StormCell", "centre": [-6000, 0, -6000], "velocity_m_s": [0, 0, 0], "radius_m": 2000 }),
    )
    .unwrap();
    assert_eq!(front["radius_m"], 2000.0);
    // The schema refuses a radius outside the range before the tool runs.
    assert!(call(
        &mut reg,
        "env_front_spawn",
        json!({ "session": "s1", "kind": "Warm", "centre": [0, 0, 0], "radius_m": 100 })
    )
    .is_err());
    assert_eq!(front["fronts"], 1);
    call(
        &mut reg,
        "env_time_set",
        json!({ "session": "s1", "time_scale": 60 }),
    )
    .unwrap();
    host.on("s1", |s| s.step_ticks(1_200)); // 20 game minutes
    let under = shown(&mut reg, json!([-6000, 0, -6000]));
    assert!(under["precip_mm_per_h"].as_f64().unwrap() > 5.0, "{under}");
    assert_eq!(under["fronts"], 1);
    let ground = call(
        &mut reg,
        "env_wetness_sample",
        json!({ "session": "s1", "pos": [-6000, 0, -6000], "coarse": true }),
    )
    .unwrap();
    assert!(ground["wetness"].as_f64().unwrap() > 0.5, "{ground}");
    assert_eq!(ground["exposure"], 1.0);
    let stormy = wind(&mut reg);
    assert!(
        stormy["prevailing"]["speed_m_s"].as_f64().unwrap() > 0.0
            && stormy["speed_m_s"].as_f64().is_some()
            && calm["speed_m_s"].as_f64().is_some()
    );
    // The wind is a pure function: the same time asked twice is the same answer.
    let fixed =
        json!({ "session": "s1", "pos": [10, 0, 20], "altitude_m": 30, "t_game_s": 5000.5 });
    assert_eq!(
        call(&mut reg, "env_wind_sample", fixed.clone()).unwrap(),
        call(&mut reg, "env_wind_sample", fixed).unwrap()
    );
    // With no velocity a front rides the prevailing wind, one and a half times as fast.
    let riding = call(
        &mut reg,
        "env_front_spawn",
        json!({ "session": "s1", "kind": "Warm", "centre": [0, 0, 0] }),
    )
    .unwrap();
    let v = riding["velocity_m_s"].as_array().unwrap();
    let speed = (v[0].as_f64().unwrap().powi(2) + v[2].as_f64().unwrap().powi(2)).sqrt();
    let prevailing = wind(&mut reg)["prevailing"]["speed_m_s"].as_f64().unwrap();
    assert!(
        (speed - prevailing * 1.5).abs() < 0.2,
        "{speed} vs {prevailing}"
    );
    for bad in [
        json!({ "session": "s1", "kind": "Tornado", "centre": [0, 0, 0] }),
        json!({ "session": "s1", "kind": "Warm", "centre": [0, 0] }),
        json!({ "session": "s1", "kind": "Warm" }),
    ] {
        assert!(call(&mut reg, "env_front_spawn", bad).is_err());
    }
    assert!(call(
        &mut reg,
        "env_weather_at",
        json!({ "session": "s1", "pos": "here" })
    )
    .is_err());
}

#[test]
fn reads_need_world_read_writes_world_write_and_fast_forward_session_manage() {
    let host = Host::with(&["s1"]);
    call(
        &mut registry(&host, Grants::all()),
        "env_setup",
        json!({ "session": "s1" }),
    )
    .unwrap();
    let mut readers = registry(&host, Grants::only([Permission::WorldRead]));
    call(&mut readers, "env_time_get", json!({ "session": "s1" })).unwrap();
    call(
        &mut readers,
        "env_weather_at",
        json!({ "session": "s1", "pos": [0, 0, 0] }),
    )
    .unwrap();
    call(
        &mut readers,
        "env_wind_sample",
        json!({ "session": "s1", "pos": [0, 0, 0] }),
    )
    .unwrap();
    call(
        &mut readers,
        "env_wetness_sample",
        json!({ "session": "s1", "pos": [0, 0, 0] }),
    )
    .unwrap();
    for (tool, args) in [
        ("env_time_set", json!({ "session": "s1", "paused": true })),
        (
            "env_weather_set",
            json!({ "session": "s1", "region": 0, "state": { "kind": "Rain" } }),
        ),
        (
            "env_front_spawn",
            json!({ "session": "s1", "kind": "Warm", "centre": [0, 0, 0] }),
        ),
        (
            "env_override_push",
            json!({ "session": "s1", "state": { "kind": "Fog" } }),
        ),
        (
            "env_fast_forward",
            json!({ "session": "s1", "game_seconds": 100 }),
        ),
    ] {
        assert!(call(&mut readers, tool, args).is_err(), "{tool}");
    }
    // World write alone does not step the session.
    let mut writers = registry(&host, Grants::only([Permission::WorldWrite]));
    call(
        &mut writers,
        "env_time_set",
        json!({ "session": "s1", "paused": false }),
    )
    .unwrap();
    assert!(call(
        &mut writers,
        "env_fast_forward",
        json!({ "session": "s1", "game_seconds": 100 })
    )
    .is_err());
    let mut managers = registry(&host, Grants::only([Permission::SessionManage]));
    call(
        &mut managers,
        "env_fast_forward",
        json!({ "session": "s1", "game_seconds": 100 }),
    )
    .unwrap();
    assert!(seconds(&host, "s1") >= 100.0);
    assert_eq!(ENV_INVARIANTS.len(), 7);
}

/// WTHR-09: where the session's world has a shelter map, the sample is the sheltered one;
/// `coarse` still reads the per-region values.
#[test]
fn wetness_sample_reads_the_shelter_when_there_is_one() {
    use euc_weather::{ShelterMap, ShelterMask};
    use euc_world::{CellId, GridDesc};
    let host = Host::with(&["s1"]);
    let mut reg = registry(&host, Grants::all());
    call(&mut reg, "env_setup", json!({ "session": "s1" })).unwrap();
    call(
        &mut reg,
        "env_override_push",
        json!({ "session": "s1", "state": { "kind": "Rain", "precip_mm_per_h": 8.0 } }),
    )
    .unwrap();
    call(
        &mut reg,
        "env_time_set",
        json!({ "session": "s1", "time_scale": 60 }),
    )
    .unwrap();
    let sample = |reg: &mut Registry, pos: [f64; 3], coarse: bool| {
        call(
            reg,
            "env_wetness_sample",
            json!({ "session": "s1", "pos": pos, "coarse": coarse }),
        )
        .unwrap()
    };
    // No map: the sheltered read is the coarse one.
    host.on("s1", |s| s.step_ticks(1_800)); // half a game hour
    assert_eq!(
        sample(&mut reg, [10.0, 0.0, 10.0], false),
        sample(&mut reg, [10.0, 0.0, 10.0], true)
    );
    // A roof over the leaf cell at the origin; the ground under it stays dry from now on.
    host.on("s1", |s| {
        let mut map = ShelterMap::new(GridDesc::default());
        let mut roof = ShelterMask::open(CellId::new(0, 512, 512, 0).unwrap(), 1.0, 128);
        roof.exposure.fill(0);
        map.insert(roof).unwrap();
        s.world.insert_resource(map);
    });
    host.on("s1", |s| s.step_ticks(60));
    let under = sample(&mut reg, [10.0, 0.0, 10.0], false);
    let coarse = sample(&mut reg, [10.0, 0.0, 10.0], true);
    let open = sample(&mut reg, [-10.0, 0.0, 10.0], false);
    assert_eq!(under["exposure"], 0.0);
    assert!(
        under["wetness"].as_f64().unwrap() < coarse["wetness"].as_f64().unwrap(),
        "{under} {coarse}"
    );
    assert!(coarse["wetness"].as_f64().unwrap() > 0.5, "{coarse}");
    assert_eq!(coarse["exposure"], 1.0);
    assert_eq!(open, sample(&mut reg, [-10.0, 0.0, 10.0], true));
}
