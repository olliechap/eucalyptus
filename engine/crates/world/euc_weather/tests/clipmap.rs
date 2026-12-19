//! WTHR-09: the wetness clipmap, a client render cache of the sheltered surface, and the
//! settings that set its rate.

use std::sync::{Arc, Mutex};

use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode};
use euc_math::{DVec3, WorldPos};
use euc_weather::{
    install_weather, tick_weather, ClimateProfile, EnvError, RegionId, SeasonTable, ShelterMap,
    ShelterMask, SurfaceSample, SurfaceWetness, WeatherGrid, WeatherGridDesc, WeatherKind,
    WeatherOverride, WeatherPlugin, WeatherState, WetnessClipmap, WetnessSettings, WorldClock,
    CLIPMAP_LEVELS, CLIPMAP_SIDE, CLIPMAP_TEXEL_M, RANK_MISSION,
};
use euc_world::{CellId, GridDesc};

const SIDE: i64 = CLIPMAP_SIDE as i64;

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn always_clear() -> ClimateProfile {
    let mut row = [0.0; 8];
    row[WeatherKind::Clear.index()] = 1.0;
    ClimateProfile {
        probabilities: SeasonTable::uniform(row),
        ..ClimateProfile::temperate()
    }
}

fn weather(precip_mm_per_h: f32, temperature_c: f32) -> WeatherState {
    WeatherState {
        precip_mm_per_h,
        temperature_c,
        humidity: if precip_mm_per_h > 0.0 { 0.95 } else { 0.4 },
        cloud_cover: if precip_mm_per_h > 0.0 { 1.0 } else { 0.0 },
        ..WeatherState::of_kind(WeatherKind::Rain, 0.5, temperature_c, 0.9)
    }
}

/// Leaf cell `(dx, dz)` from the world origin of the default world grid.
fn cell(dx: u32, dz: u32) -> CellId {
    CellId::new(0, 512 + dx, 512 + dz, 0).unwrap()
}

/// Cell (0, 0) roofed over x < 32 and pooling half capacity over 64..96; a second cell with
/// half shelter.
fn shelter() -> ShelterMap {
    let mut map = ShelterMap::new(GridDesc::default());
    let mut m = ShelterMask::open(cell(0, 0), 1.0, 128);
    for z in 0..128 {
        for x in 0..128 {
            m.exposure[z * 128 + x] = if x < 32 { 0 } else { 255 };
            m.puddle_capacity[z * 128 + x] = if (64..96).contains(&x) { 128 } else { 255 };
        }
    }
    map.insert(m).unwrap();
    let mut half = ShelterMask::open(cell(1, 1), 1.0, 128);
    half.exposure.fill(128);
    map.insert(half).unwrap();
    map
}

/// A world with a 4 × 4 grid under `state` at 60x, its wetness, `hz` and the shelter, ticked
/// `ticks` times.
fn world(state: WeatherState, hz: u32, ticks: u32) -> World {
    let mut world = World::new(WorldDesc::default());
    let mut grid =
        WeatherGrid::new(WeatherGridDesc::centred(4, 4, 2048, 3), always_clear()).unwrap();
    grid.push_override(WeatherOverride::world(RANK_MISSION, state));
    world.insert_resource(grid);
    world.insert_resource(SurfaceWetness::default());
    world.insert_resource(WetnessSettings {
        refresh_hz: hz,
        server_precise: false,
    });
    world.insert_resource(shelter());
    let mut clock = WorldClock::at(0, 150, 12.0);
    clock.time_scale = 60.0;
    install_weather(&mut world, clock);
    for _ in 0..ticks {
        tick_weather(&mut world, 1.0 / 60.0);
    }
    world
}

/// What a texel of level `level` at world texel `(x, z)` should hold, read from the level's
/// storage.
fn stored(clipmap: &WetnessClipmap, level: usize, x: i64, z: i64) -> [u8; 4] {
    let l = clipmap.level(level).unwrap();
    assert!((l.min_texel[0]..l.min_texel[0] + SIDE).contains(&x));
    assert!((l.min_texel[1]..l.min_texel[1] + SIDE).contains(&z));
    l.texels[(z.rem_euclid(SIDE) * SIDE + x.rem_euclid(SIDE)) as usize]
}

fn centre_of(level: usize, x: i64, z: i64) -> WorldPos {
    let t = CLIPMAP_TEXEL_M[level];
    at((x as f64 + 0.5) * t, (z as f64 + 0.5) * t)
}

fn pack(s: SurfaceSample, snow_cap_m: f32) -> [u8; 4] {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [
        byte(s.wetness),
        byte(s.puddle),
        byte(s.snow_m / snow_cap_m),
        byte(s.mud),
    ]
}

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1)
}

/// Every texel of level 0 against the sheltered sample at its centre.
fn level0_matches(clipmap: &WetnessClipmap, w: &SurfaceWetness, map: &ShelterMap) {
    let l = clipmap.level(0).unwrap();
    let cap = w.model().snow_cap_m;
    for z in l.min_texel[1]..l.min_texel[1] + SIDE {
        for x in l.min_texel[0]..l.min_texel[0] + SIDE {
            let want = pack(w.sample_sheltered(centre_of(0, x, z), map), cap);
            let got = stored(clipmap, 0, x, z);
            assert!(close(got, want), "({x}, {z}): {got:?} against {want:?}");
        }
    }
}

#[test]
fn three_levels_of_256_texels_at_1_4_and_16_m() {
    let clipmap = WetnessClipmap::new();
    assert_eq!(CLIPMAP_LEVELS, 3);
    assert_eq!(CLIPMAP_TEXEL_M, [1.0, 4.0, 16.0]);
    let mut bytes = 0;
    for (i, texel_m) in CLIPMAP_TEXEL_M.into_iter().enumerate() {
        let l = clipmap.level(i).unwrap();
        assert_eq!(l.texel_m, texel_m);
        assert_eq!(l.texels.len(), 256 * 256);
        assert_eq!(l.min_texel, [-128, -128]);
        assert_eq!(l.revision, 0);
        bytes += std::mem::size_of_val(l.texels);
    }
    // About 786 KB: 256 m, 1 km and 4 km across.
    assert_eq!(bytes, 786_432);
    assert!(clipmap.level(3).is_none());
}

#[test]
fn texels_match_the_sheltered_sample() {
    let world = world(weather(5.0, 12.0), 2, 7_200);
    let w = world.resource::<SurfaceWetness>().unwrap();
    let map = world.resource::<ShelterMap>().unwrap();
    let mut clipmap = WetnessClipmap::new();
    clipmap.set_centre(at(60.0, 60.0));
    // Everything is new: all of it is filled whatever the budget.
    assert_eq!(clipmap.refresh(w, Some(map), 0), 768);
    level0_matches(&clipmap, w, map);
    let cap = w.model().snow_cap_m;
    // The roof is dry, the open ground soaked, the half-capacity strip half puddled.
    let roof = stored(&clipmap, 0, 10, 10);
    let open = stored(&clipmap, 0, 40, 10);
    let pooled = stored(&clipmap, 0, 70, 10);
    assert_eq!(roof, [0, 0, 0, 0]);
    assert_eq!(open[0], 255);
    assert!(open[1] > 100, "{open:?}");
    assert!(pooled[1].abs_diff(open[1] / 2) <= 1, "{pooled:?} {open:?}");
    // Levels 1 and 2 read the mask's 4 m and 16 m means: the roof's texels are dry, the open
    // ground's soaked, and ground with no mask is coarse.
    assert_eq!(stored(&clipmap, 1, 2, 2)[0], 0);
    assert_eq!(stored(&clipmap, 1, 12, 2)[0], 255);
    assert_eq!(stored(&clipmap, 2, 1, 0)[0], 0);
    assert_eq!(stored(&clipmap, 2, 2, 0)[0], 255);
    let bare = centre_of(1, -40, -40);
    assert_eq!(map.exposure_at(bare), None);
    assert!(close(
        stored(&clipmap, 1, -40, -40),
        pack(w.sample_coarse(bare), cap)
    ));
    // Half shelter on the second cell, at its mean on level 2.
    let half = stored(&clipmap, 2, 10, 10);
    assert!(half[1] < open[1] && half[1] > 0, "{half:?}");
    // A cell's mask changes (it activated again with a roof over all of it): the rows over
    // it are refreshed first, inside the budget, and nothing else is.
    let mut changed = map.clone();
    let mut roof = ShelterMask::open(cell(0, 0), 1.0, 128);
    roof.exposure.fill(0);
    changed.insert(roof).unwrap();
    // 128 rows of level 0, 32 of level 1 and 8 of level 2 lie over the cell.
    assert_eq!(clipmap.refresh(w, Some(&changed), 168), 168);
    level0_matches(&clipmap, w, &changed);
    assert_eq!(stored(&clipmap, 1, 12, 2)[0], 0);
    assert_eq!(stored(&clipmap, 2, 2, 0)[0], 0);
    // Without a shelter map every texel is the coarse value.
    let mut bare_map = WetnessClipmap::new();
    bare_map.refresh(w, None, 0);
    assert!(close(
        stored(&bare_map, 0, 10, 10),
        pack(w.sample_coarse(centre_of(0, 10, 10)), cap)
    ));
}

#[test]
fn recentring_shifts_whole_texels_and_fills_the_exposed_band() {
    let world = world(weather(5.0, 12.0), 2, 7_200);
    let w = world.resource::<SurfaceWetness>().unwrap();
    let map = world.resource::<ShelterMap>().unwrap();
    let mut clipmap = WetnessClipmap::new();
    clipmap.refresh(w, Some(map), 0);
    let revisions = |c: &WetnessClipmap| [0, 1, 2].map(|i| c.level(i).unwrap().revision);
    let before = revisions(&clipmap);
    // Inside 1/8 of a level: nothing moves and nothing is filled.
    clipmap.set_centre(at(31.9, -20.0));
    assert_eq!(clipmap.level(0).unwrap().min_texel, [-128, -128]);
    assert_eq!(clipmap.refresh(w, Some(map), 0), 0);
    assert_eq!(revisions(&clipmap), before);
    // 40.7 m east: level 0 moves by 40 whole texels, levels 1 and 2 stay.
    clipmap.set_centre(at(40.7, 0.0));
    assert_eq!(clipmap.level(0).unwrap().min_texel, [-88, -128]);
    assert_eq!(clipmap.level(1).unwrap().min_texel, [-128, -128]);
    assert_eq!(clipmap.refresh(w, Some(map), 0), 40);
    let after = revisions(&clipmap);
    assert_eq!(after, [before[0] + 1, before[1], before[2]]);
    level0_matches(&clipmap, w, map);
    // Back west and north at once: rows and columns come in together.
    clipmap.set_centre(at(-50.2, 90.0));
    assert_eq!(clipmap.level(0).unwrap().min_texel, [-179, -38]);
    assert_eq!(clipmap.refresh(w, Some(map), 0), 91 + 90);
    level0_matches(&clipmap, w, map);
    // A position that is not finite is ignored.
    clipmap.set_centre(at(f64::NAN, 0.0));
    assert_eq!(clipmap.level(0).unwrap().min_texel, [-179, -38]);
}

#[test]
fn a_teleport_refills_every_level() {
    let world = world(weather(5.0, 12.0), 2, 7_200);
    let w = world.resource::<SurfaceWetness>().unwrap();
    let map = world.resource::<ShelterMap>().unwrap();
    let mut clipmap = WetnessClipmap::new();
    clipmap.set_centre(at(-30_000.0, 25_000.0));
    clipmap.refresh(w, Some(map), 0);
    // 100 km: past every level's width, so all of each is new.
    clipmap.set_centre(at(70_000.0, 25_000.0));
    for (i, t) in CLIPMAP_TEXEL_M.iter().enumerate() {
        let min = clipmap.level(i).unwrap().min_texel;
        assert_eq!(min[0], (70_000.0 / t) as i64 - 128);
    }
    assert_eq!(clipmap.refresh(w, Some(map), 0), 768);
    // And back over the shelter.
    clipmap.set_centre(at(0.0, 0.0));
    assert_eq!(clipmap.refresh(w, Some(map), 0), 768);
    level0_matches(&clipmap, w, map);
}

#[test]
fn every_texel_refreshes_at_the_wetness_rate() {
    // Dry ground at 2 Hz and 60 ticks a second: 26 rows a tick, every texel in 30 ticks.
    let mut world = world(weather(0.0, 18.0), 2, 60);
    world.insert_resource(WetnessClipmap::new());
    // The first tick fills everything (it is all new) and 26 rows more.
    tick_weather(&mut world, 1.0 / 60.0);
    let dry = |world: &World| {
        let clipmap = world.resource::<WetnessClipmap>().unwrap();
        (0..CLIPMAP_LEVELS)
            .map(|i| {
                clipmap
                    .level(i)
                    .unwrap()
                    .texels
                    .chunks(256)
                    .filter(|row| row.iter().any(|t| t[0] < 200))
                    .count()
            })
            .sum::<usize>()
    };
    assert_eq!(dry(&world), 768);
    // The ground is soaked at once; the clipmap catches up a slice of rows a tick.
    {
        let w = world.resource_mut::<SurfaceWetness>().unwrap();
        for id in 0..16 {
            w.set_region(
                RegionId(id),
                SurfaceSample {
                    wetness: 1.0,
                    ..SurfaceSample::default()
                },
            );
        }
    }
    let revision = world
        .resource::<WetnessClipmap>()
        .unwrap()
        .level(0)
        .unwrap()
        .revision;
    for _ in 0..28 {
        tick_weather(&mut world, 1.0 / 60.0);
    }
    assert_eq!(dry(&world), 768 - 28 * 26);
    for _ in 0..2 {
        tick_weather(&mut world, 1.0 / 60.0);
    }
    assert_eq!(dry(&world), 0);
    let clipmap = world.resource::<WetnessClipmap>().unwrap();
    assert!(clipmap.level(0).unwrap().revision > revision);
    // At 10 Hz, 128 rows a tick: every texel in 6 ticks.
    let mut fast = self::world(weather(0.0, 18.0), 10, 60);
    fast.insert_resource(WetnessClipmap::new());
    tick_weather(&mut fast, 1.0 / 60.0);
    let w = fast.resource_mut::<SurfaceWetness>().unwrap();
    for id in 0..16 {
        w.set_region(
            RegionId(id),
            SurfaceSample {
                wetness: 1.0,
                ..SurfaceSample::default()
            },
        );
    }
    for _ in 0..6 {
        tick_weather(&mut fast, 1.0 / 60.0);
    }
    assert_eq!(dry(&fast), 0);
}

/// Resolved settings from the module's own settings file with each `(from, to)` of `widen`
/// replaced, so a test can let through a value the real catalogue would refuse, and `saved`
/// on top.
fn resolved_with(
    widen: &[(&str, &str)],
    saved: &[(&str, euc_reflect::settings::SettingValue)],
) -> euc_reflect::settings::Resolved {
    use euc_reflect::settings::{Catalogue, ModuleSettings, Values};
    let mut text =
        include_str!("../../../../../docs/game-engine/modules/world/time-weather.settings.ron")
            .to_string();
    for (from, to) in widen {
        assert!(text.contains(from), "{from}");
        text = text.replace(from, to);
    }
    let module = ModuleSettings::from_ron(&text).unwrap();
    let mut values = Values::new();
    for (key, value) in saved {
        values.set(*key, value.clone());
    }
    Catalogue::new(vec![module]).resolve(&values, None)
}

#[test]
fn wetness_settings_read_and_refuse_bad_values() {
    use euc_reflect::settings::SettingValue::{Bool, Int};
    // The file's defaults are the code's.
    assert_eq!(
        WetnessSettings::from_settings(&resolved_with(&[], &[])).unwrap(),
        WetnessSettings::default()
    );
    assert_eq!(
        WetnessSettings::default(),
        WetnessSettings {
            refresh_hz: 2,
            server_precise: false
        }
    );
    let set = resolved_with(
        &[],
        &[
            ("env.wetness_hz", Int(5)),
            ("env.server_precise_wetness", Bool(true)),
        ],
    );
    assert_eq!(
        WetnessSettings::from_settings(&set).unwrap(),
        WetnessSettings {
            refresh_hz: 5,
            server_precise: true
        }
    );
    // The plugin inserts the game's values; values already in the world win.
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(&WeatherPlugin::from_settings(Arc::clone(&world), &set).unwrap())
        .unwrap();
    assert_eq!(
        world
            .lock()
            .unwrap()
            .resource::<WetnessSettings>()
            .unwrap()
            .refresh_hz,
        5
    );
    let mut bare = World::new(WorldDesc::default());
    install_weather(&mut bare, WorldClock::default());
    assert_eq!(
        bare.resource::<WetnessSettings>().copied(),
        Some(WetnessSettings::default())
    );
    // Values the catalogue would refuse, let through by a widened file, are errors here.
    let widen = [
        (
            "kind: Int(min: 1, max: 10),\n            default: 2,",
            "kind: Int(min: -5, max: 50),\n            default: 2,",
        ),
        (
            "kind: Toggle,\n            default: false,\n            scope: Game,\n            cost: [Cpu],",
            "kind: Int(min: 0, max: 5),\n            default: 0,\n            scope: Game,\n            cost: [Cpu],",
        ),
    ];
    for (key, bad) in [
        ("env.wetness_hz", Int(0)),
        ("env.wetness_hz", Int(11)),
        ("env.server_precise_wetness", Int(1)),
    ] {
        let values = resolved_with(&widen, &[(key, bad.clone())]);
        assert_eq!(values.get(key), Some(&bad));
        match WetnessSettings::from_settings(&values) {
            Err(EnvError::BadSetting { key: k, .. }) => assert_eq!(k, key),
            other => panic!("{key}: {other:?}"),
        }
        assert!(WeatherPlugin::from_settings(Arc::clone(&world), &values).is_err());
    }
}
