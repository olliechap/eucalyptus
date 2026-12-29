//! `WaterQuery` over lakes, rivers and the ocean (ENV-02): answers against closed forms,
//! overlap rules, the bed, determinism across runs, worker counts, strict mode and distance
//! from the origin.

use euc_env_water::{
    GerstnerWave, OceanCascade, OceanSettings, OceanWaves, OceanWind, RiseKey, RiverPoint,
    RiverRock, StillWater, Underwater, WaterBed, WaterBody, WaterBodyId, WaterBodyKind, WaterError,
    WaterOverBed, WaterQuery, WaterSample, WaterShape, WaterWorld, WaveSpectrum, GRAVITY,
    MAX_RISE_KEYS, MAX_RISE_M,
};
use euc_math::{DAabb, DVec3, OctNormal16, Rng, StreamId, Vec2, Vec3, WorldPos};
use euc_terrain::{
    HeightfieldTile, SplineKind, SplinePoint, SplineRoad, Terrain, TerrainLayerId, TileParts,
};
use euc_weather::{WeatherKind, WeatherState, WindField};
use euc_world::{CellId, GridDesc};

const HZ: u32 = 60;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn square(cx: f64, cz: f64, half: f64, level_m: f64, depth_m: f32) -> WaterShape {
    WaterShape::Lake(StillWater {
        outline: vec![
            [cx - half, cz - half],
            [cx + half, cz - half],
            [cx + half, cz + half],
            [cx - half, cz + half],
        ],
        level_m,
        depth_m,
    })
}

/// A straight river along +X from x = 0 to x = 200, falling 2 m, 20 m wide, 3 m deep and
/// running at 1.5 m/s.
fn straight_river() -> WaterShape {
    let point = |x: f64, y: f64| RiverPoint {
        pos: at(x, y, 0.0),
        width_m: 20.0,
        depth_m: 3.0,
        speed_mps: 1.5,
    };
    WaterShape::River {
        points: vec![point(0.0, 12.0), point(100.0, 11.0), point(200.0, 10.0)],
    }
}

fn wave(
    direction: Vec2,
    wavelength_m: f32,
    amplitude_m: f32,
    chop_m: f32,
    phase: f32,
) -> GerstnerWave {
    GerstnerWave {
        direction,
        wavelength_m,
        amplitude_m,
        chop_m,
        phase_rad: phase,
    }
}

/// A storm sea from the spectrum, steep and from several directions.
fn storm_sea(seed: u64) -> OceanSettings {
    OceanSettings {
        waves: OceanWaves::Spectrum {
            spectrum: WaveSpectrum::Jonswap {
                fetch_km: 300.0,
                peak_enhancement: 3.3,
            },
            wind: OceanWind {
                direction: Vec2::new(0.6, -0.8),
                speed_mps: 18.0,
            },
            count: 16,
            spread: 0.7,
            choppiness: 0.8,
            amplitude_scale: 1.0,
        },
        ..OceanSettings::wind_sea(2.0, seed, OceanWind::CALM)
    }
}

fn ocean_world(settings: OceanSettings) -> WaterWorld {
    let mut world = WaterWorld::new(HZ).unwrap();
    world.set_ocean(settings, 0, 0).unwrap();
    world
        .insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))
        .unwrap();
    world
}

fn random_points(seed: u64, count: usize, half: f64) -> Vec<WorldPos> {
    let mut rng = Rng::stream(seed, StreamId::from_name("euc_env_water.tests.points"));
    (0..count)
        .map(|_| {
            at(
                (rng.f64() * 2.0 - 1.0) * half,
                rng.f64() * 10.0,
                (rng.f64() * 2.0 - 1.0) * half,
            )
        })
        .collect()
}

fn bits(s: &Option<WaterSample>) -> Vec<u64> {
    match s {
        None => vec![u64::MAX],
        Some(s) => vec![
            s.surface_height_m.to_bits(),
            u64::from(s.normal.x.to_bits()),
            u64::from(s.normal.y.to_bits()),
            u64::from(s.normal.z.to_bits()),
            u64::from(s.flow_mps.x.to_bits()),
            u64::from(s.flow_mps.y.to_bits()),
            u64::from(s.flow_mps.z.to_bits()),
            u64::from(s.depth_m.to_bits()),
            u64::from(s.body.map_or(u32::MAX, |b| b.0)),
        ],
    }
}

#[test]
fn a_lake_is_flat_inside_its_outline_and_dry_outside() {
    let mut world = WaterWorld::new(HZ).unwrap();
    // An L-shaped lake: the notch at the top right is dry.
    let lake = WaterShape::Lake(StillWater {
        outline: vec![
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 50.0],
            [50.0, 50.0],
            [50.0, 100.0],
            [0.0, 100.0],
        ],
        level_m: 31.5,
        depth_m: 6.0,
    });
    world.insert(WaterBodyId(7), WaterBody::new(lake)).unwrap();
    let s = world.sample(at(25.0, -100.0, 75.0), 0).unwrap();
    assert_eq!(s.surface_height_m, 31.5);
    assert_eq!(s.normal, Vec3::Y);
    assert_eq!(s.flow_mps, Vec3::ZERO);
    assert_eq!(s.depth_m, 6.0);
    assert_eq!(s.body, Some(WaterBodyId(7)));
    assert!(world.sample(at(75.0, 0.0, 25.0), 9).is_some());
    assert!(
        world.sample(at(75.0, 0.0, 75.0), 0).is_none(),
        "the notch is dry"
    );
    assert!(world.sample(at(-1.0, 0.0, 10.0), 0).is_none());
    assert!(world.sample(at(500.0, 0.0, 500.0), 0).is_none());
    assert_eq!(
        world.body(WaterBodyId(7)).unwrap().kind(),
        WaterBodyKind::Lake
    );
}

#[test]
fn a_river_falls_along_its_course_and_flows_down_it() {
    let mut world = WaterWorld::new(HZ).unwrap();
    world
        .insert(WaterBodyId(3), WaterBody::new(straight_river()))
        .unwrap();
    // On the centre line: the surface falls 1 m per 100 m and the current is full speed,
    // along +X and down the slope.
    let s = world.sample(at(50.0, 0.0, 0.0), 0).unwrap();
    assert!(
        (s.surface_height_m - 11.5).abs() < 1e-3,
        "{}",
        s.surface_height_m
    );
    assert!((s.flow_mps.length() - 1.5).abs() < 1e-3);
    assert!(s.flow_mps.x > 1.49 && s.flow_mps.y < 0.0 && s.flow_mps.z.abs() < 1e-3);
    assert!((s.depth_m - 3.0).abs() < 1e-3);
    // The normal leans downstream by the slope, 0.01.
    assert!(
        (s.normal.x - 0.01).abs() < 1e-3 && s.normal.y > 0.99,
        "{:?}",
        s.normal
    );
    // Halfway to the bank, three quarters of the speed and depth (a parabola across).
    let s = world.sample(at(150.0, 0.0, 5.0), 0).unwrap();
    assert!((s.flow_mps.length() - 1.125).abs() < 1e-3);
    assert!((s.depth_m - 2.25).abs() < 1e-3);
    // Past the banks and the ends, no water.
    assert!(world.sample(at(150.0, 0.0, 10.5), 0).is_none());
    assert!(world.sample(at(-1.0, 0.0, 0.0), 0).is_none());
    assert!(world.sample(at(201.0, 0.0, 0.0), 0).is_none());
    // Still water does not move with time.
    assert_eq!(
        world.sample(at(50.0, 0.0, 3.0), 0),
        world.sample(at(50.0, 0.0, 3.0), 10_000)
    );
}

#[test]
fn a_curved_river_follows_its_spline() {
    // A quarter circle of radius 100 m about the origin, from +X round to +Z.
    let points: Vec<RiverPoint> = (0..=8)
        .map(|i| {
            let a = f64::from(i) / 8.0 * std::f64::consts::FRAC_PI_2;
            RiverPoint {
                pos: at(100.0 * a.cos(), 0.0, 100.0 * a.sin()),
                width_m: 10.0,
                depth_m: 2.0,
                speed_mps: 2.0,
            }
        })
        .collect();
    let mut world = WaterWorld::new(HZ).unwrap();
    world
        .insert(WaterBodyId(1), WaterBody::new(WaterShape::River { points }))
        .unwrap();
    let mut rng = Rng::stream(2, StreamId::from_name("curve"));
    for _ in 0..500 {
        let a = rng.f64() * std::f64::consts::FRAC_PI_2 * 0.9 + 0.05;
        let r = 100.0 + (rng.f64() * 2.0 - 1.0) * 8.0;
        let s = world.sample(at(r * a.cos(), 0.0, r * a.sin()), 0);
        let inside = (r - 100.0).abs() < 4.9;
        let outside = (r - 100.0).abs() > 5.1;
        if inside {
            let s = s.expect("inside the banks");
            // The current runs along the circle, anticlockwise seen from above.
            let tangent = Vec3::new(-a.sin() as f32, 0.0, a.cos() as f32);
            assert!(s.flow_mps.normalize_or_zero().dot(tangent) > 0.999);
        } else if outside {
            assert!(s.is_none(), "r {r}");
        }
    }
}

#[test]
fn a_terrain_river_spline_becomes_a_river() {
    let mut spline = SplineRoad {
        id: 4,
        kind: SplineKind::River,
        points: vec![
            SplinePoint {
                pos: at(0.0, 5.0, 0.0),
                width_m: 12.0,
                bank_rad: 0.0,
            },
            SplinePoint {
                pos: at(0.0, 4.0, 80.0),
                width_m: 16.0,
                bank_rad: 0.0,
            },
        ],
        profile: euc_terrain::RoadProfile::flat(0.0),
        lanes: Vec::new(),
        surface_layer: TerrainLayerId(0),
        shoulder_layer: None,
        flatten_falloff_m: 4.0,
        priority: 0,
    };
    let shape = WaterShape::river_from_spline(&spline, 1.5, 0.8).unwrap();
    let mut world = WaterWorld::new(HZ).unwrap();
    world.insert(WaterBodyId(2), WaterBody::new(shape)).unwrap();
    // The water stands 1.5 m over the spline, which the cook flattens the bed to.
    let s = world.sample(at(0.0, 0.0, 40.0), 0).unwrap();
    assert!(
        (s.surface_height_m - 6.0).abs() < 1e-3,
        "{}",
        s.surface_height_m
    );
    assert!(s.flow_mps.z > 0.79);
    // 14 m wide halfway.
    assert!(world.sample(at(6.9, 0.0, 40.0), 0).is_some());
    assert!(world.sample(at(7.1, 0.0, 40.0), 0).is_none());
    spline.kind = SplineKind::Road;
    assert!(matches!(
        WaterShape::river_from_spline(&spline, 1.5, 0.8),
        Err(WaterError::BadShape(_))
    ));
}

#[test]
fn overlapping_bodies_go_by_priority_then_surface_then_id() {
    let mut world = ocean_world(OceanSettings::calm(0.0));
    // A river running into the sea, and a lake on high ground over the sea's plane.
    world
        .insert(WaterBodyId(5), WaterBody::new(straight_river()))
        .unwrap();
    world
        .insert(
            WaterBodyId(6),
            WaterBody::new(square(500.0, 500.0, 50.0, 40.0, 4.0)),
        )
        .unwrap();
    let body = |x, z| world.sample(at(x, 0.0, z), 0).and_then(|s| s.body);
    assert_eq!(
        body(50.0, 0.0),
        Some(WaterBodyId(5)),
        "the river over the sea"
    );
    assert_eq!(body(500.0, 500.0), Some(WaterBodyId(6)));
    assert_eq!(body(-300.0, 0.0), Some(WaterBodyId(1)), "open sea");
    // Two lakes of one priority: the higher surface wins; at one height, the greater id.
    let mut world = WaterWorld::new(HZ).unwrap();
    for (id, level) in [(10, 3.0), (11, 5.0), (12, 5.0)] {
        world
            .insert(
                WaterBodyId(id),
                WaterBody::new(square(0.0, 0.0, 10.0, level, 1.0)),
            )
            .unwrap();
    }
    assert_eq!(
        world.sample(at(0.0, 0.0, 0.0), 0).unwrap().body,
        Some(WaterBodyId(12))
    );
    // A priority above beats a higher surface.
    let mut low = WaterBody::new(square(0.0, 0.0, 10.0, 1.0, 1.0));
    low.priority = 9;
    world.insert(WaterBodyId(13), low).unwrap();
    assert_eq!(
        world.sample(at(0.0, 0.0, 0.0), 0).unwrap().body,
        Some(WaterBodyId(13))
    );
}

#[test]
fn bodies_are_inserted_removed_and_listed() {
    let mut world = WaterWorld::new(HZ).unwrap();
    let lake = WaterBody::new(square(0.0, 0.0, 10.0, 1.0, 1.0));
    world.insert(WaterBodyId(2), lake.clone()).unwrap();
    assert_eq!(
        world.insert(WaterBodyId(2), lake.clone()),
        Err(WaterError::DuplicateBody(WaterBodyId(2)))
    );
    world
        .insert(
            WaterBodyId(1),
            WaterBody::new(square(1_000.0, 0.0, 10.0, 1.0, 1.0)),
        )
        .unwrap();
    let ids: Vec<_> = world.bodies().map(|(id, _)| id).collect();
    assert_eq!(ids, [WaterBodyId(1), WaterBodyId(2)]);
    let mut found = Vec::new();
    let near = DAabb::from_center_half_extents(at(0.0, 0.0, 0.0), DVec3::new(20.0, 20.0, 20.0));
    world.bodies_in(&near, &mut found);
    assert_eq!(found, [WaterBodyId(2)]);
    assert_eq!(world.remove(WaterBodyId(2)), Some(lake));
    assert!(world.sample(at(0.0, 0.0, 0.0), 0).is_none());
    assert!(world.remove(WaterBodyId(2)).is_none());
    // Shapes that cannot be sampled are refused.
    let bad = WaterShape::Lake(StillWater {
        outline: vec![[0.0, 0.0], [1.0, 0.0]],
        level_m: 0.0,
        depth_m: 1.0,
    });
    assert!(world.insert(WaterBodyId(9), WaterBody::new(bad)).is_err());
    let doubled = RiverPoint {
        pos: at(0.0, 0.0, 0.0),
        width_m: 4.0,
        depth_m: 1.0,
        speed_mps: 1.0,
    };
    let bad = WaterShape::River {
        points: vec![doubled, doubled],
    };
    assert!(world.insert(WaterBodyId(9), WaterBody::new(bad)).is_err());
    assert_eq!(WaterWorld::new(0).err(), Some(WaterError::BadTickRate));
}

#[test]
fn has_water_rejects_what_holds_none() {
    let mut world = WaterWorld::new(HZ).unwrap();
    let box_at = |x: f64, y: f64, z: f64, h: f64| {
        DAabb::from_center_half_extents(at(x, y, z), DVec3::new(h, h, h))
    };
    assert!(!world.has_water(&box_at(0.0, 0.0, 0.0, 1.0e6)));
    world
        .insert(
            WaterBodyId(1),
            WaterBody::new(square(0.0, 0.0, 10.0, 20.0, 5.0)),
        )
        .unwrap();
    assert!(world.has_water(&box_at(0.0, 20.0, 0.0, 1.0)));
    assert!(
        !world.has_water(&box_at(0.0, 30.0, 0.0, 1.0)),
        "above the lake"
    );
    assert!(
        !world.has_water(&box_at(100.0, 20.0, 0.0, 1.0)),
        "beside it"
    );
    assert!(
        world.has_water(&box_at(0.0, 0.0, 0.0, 1.0e6)),
        "a box over many cells"
    );
    for h in [1.0e17, 1.0e20, 1.0e300] {
        assert!(world.has_water(&box_at(0.0, 0.0, 0.0, h)), "{h}");
        let beside = at(2.0 * h, 0.0, 0.0);
        let far = DAabb::from_center_half_extents(beside, DVec3::new(0.5 * h, h, h));
        assert!(!world.has_water(&far), "{h}");
    }
    // The ocean's highest crest bounds it from above.
    let mut world = ocean_world(storm_sea(1));
    let crest = 2.0
        + world
            .ocean()
            .waves()
            .unwrap()
            .iter()
            .map(|w| f64::from(w.amplitude_m))
            .sum::<f64>();
    assert!(world.has_water(&box_at(5_000.0, crest - 1.0, 0.0, 0.5)));
    assert!(!world.has_water(&box_at(5_000.0, crest + 1.0, 0.0, 0.5)));
    world.set_ocean(OceanSettings::calm(0.0), 100, 0).unwrap();
    // The previous sea is remembered, so its crests still count.
    assert!(world.has_water(&box_at(5_000.0, crest - 1.0, 0.0, 0.5)));
}

#[test]
fn the_ocean_matches_its_waves_closed_form() {
    // One sine wave along +Z on a sea at 2 m: h = 2 + A cos(k z - w t + phase), within the
    // evaluator's stated bound of 1e-6 * (1 m + A) (ENV-20).
    let settings = OceanSettings {
        waves: OceanWaves::Waves(vec![wave(Vec2::Y, 64.0, 0.75, 0.0, 1.0)]),
        ..OceanSettings::calm(2.0)
    };
    let world = ocean_world(settings);
    let k = std::f64::consts::TAU / 64.0;
    let w = (GRAVITY * k).sqrt();
    for tick in [0_u64, 17, 6_000, 1_000_000] {
        let t = tick as f64 / f64::from(HZ);
        for z in [-300.0, 0.0, 13.0, 4_000.0] {
            let s = world.sample(at(55.0, 0.0, z), tick).unwrap();
            let expect = 2.0 + 0.75 * (k * z - w * t + f64::from(1.0_f32)).cos();
            assert!((s.surface_height_m - expect).abs() <= 1e-6 * 1.75);
            assert_eq!(s.depth_m, f32::INFINITY);
        }
    }
}

#[test]
fn choppy_waves_sharpen_crests_and_keep_the_mean_level() {
    // The same wave with and without chop: the crest stands at the same height (Gerstner
    // waves move water sideways, not up), and over a wavelength the chopped surface spends
    // longer in the trough.
    let make = |chop| {
        ocean_world(OceanSettings {
            waves: OceanWaves::Waves(vec![wave(Vec2::X, 40.0, 1.0, chop, 0.0)]),
            ..OceanSettings::calm(0.0)
        })
    };
    let (sine, gerstner) = (make(0.0), make(4.0));
    let heights = |world: &WaterWorld| -> Vec<f64> {
        (0..400)
            .map(|i| {
                world
                    .sample(at(f64::from(i) * 0.1, 0.0, 0.0), 0)
                    .unwrap()
                    .surface_height_m
            })
            .collect()
    };
    let (a, b) = (heights(&sine), heights(&gerstner));
    let max = |v: &[f64]| v.iter().copied().fold(f64::MIN, f64::max);
    assert!((max(&a) - max(&b)).abs() < 1e-3);
    let below = |v: &[f64]| v.iter().filter(|h| **h < 0.0).count();
    assert!(below(&b) > below(&a) + 20, "{} {}", below(&b), below(&a));
}

#[test]
fn the_normal_is_the_surface_gradient_and_the_flow_its_rate() {
    let world = ocean_world(storm_sea(5));
    let tick = 4_321;
    let h = |x: f64, z: f64, tick| world.sample(at(x, 0.0, z), tick).unwrap().surface_height_m;
    let e = 0.01;
    for p in random_points(9, 200, 500.0) {
        let (x, z) = (p.0.x, p.0.z);
        let s = world.sample(p, tick).unwrap();
        let dx = (h(x + e, z, tick) - h(x - e, z, tick)) / (2.0 * e);
        let dz = (h(x, z + e, tick) - h(x, z - e, tick)) / (2.0 * e);
        let expect = Vec3::new(-dx as f32, 1.0, -dz as f32).normalize_or_zero();
        assert!(
            (s.normal - expect).length() < 2e-3,
            "{:?} {:?}",
            s.normal,
            expect
        );
        // The flow is the water's velocity; at a fixed point the surface rises at
        // w - u * dh/dx - v * dh/dz (the surface moves with the water).
        let rate = (h(x, z, tick + 1) - h(x, z, tick - 1)) * f64::from(HZ) / 2.0;
        let v = s.flow_mps;
        let expect = f64::from(v.y) - f64::from(v.x) * dx - f64::from(v.z) * dz;
        assert!(
            (rate - expect).abs() < 0.02 + 0.02 * expect.abs(),
            "{rate} {expect}"
        );
    }
}

#[test]
fn the_same_water_gives_the_same_bits() {
    // Two worlds built alike, a million samples' worth of ticks and places: identical bits.
    let points = random_points(1, 10_000, 2_000.0);
    let a = ocean_world(storm_sea(42));
    let b = ocean_world(storm_sea(42));
    let mut out_a = vec![None; points.len()];
    let mut out_b = vec![None; points.len()];
    for tick in (0..100).map(|t| t * 997) {
        a.sample_batch(&points, tick, &mut out_a);
        b.sample_batch(&points, tick, &mut out_b);
        for (x, y) in out_a.iter().zip(&out_b) {
            assert_eq!(bits(x), bits(y));
        }
    }
    // The batch is the single sample.
    for (p, s) in points.iter().zip(&out_a) {
        assert_eq!(bits(&a.sample(*p, 99 * 997)), bits(s));
    }
    // Another seed is another sea.
    let c = ocean_world(storm_sea(43));
    assert_ne!(
        c.sample(points[0], 0).unwrap().surface_height_m,
        a.sample(points[0], 0).unwrap().surface_height_m
    );
}

#[test]
fn the_answer_does_not_depend_on_workers_or_strict_mode() {
    let world = ocean_world(storm_sea(3));
    let points = random_points(2, 4_096, 800.0);
    let mut serial = vec![None; points.len()];
    world.sample_batch(&points, 777, &mut serial);
    for workers in [2, 3, 8] {
        let mut parallel = vec![None; points.len()];
        let chunk = points.len().div_ceil(workers);
        std::thread::scope(|scope| {
            for (p, out) in points.chunks(chunk).zip(parallel.chunks_mut(chunk)) {
                let world = &world;
                scope.spawn(move || world.sample_batch(p, 777, out));
            }
        });
        for (x, y) in serial.iter().zip(&parallel) {
            assert_eq!(bits(x), bits(y));
        }
    }
    // The model uses the deterministic transcendentals whatever the process chose.
    let before = euc_math::det::is_strict();
    euc_math::det::set_strict(!before);
    let mut flipped = vec![None; points.len()];
    world.sample_batch(&points, 777, &mut flipped);
    euc_math::det::set_strict(before);
    for (x, y) in serial.iter().zip(&flipped) {
        assert_eq!(bits(x), bits(y));
    }
}

#[test]
fn the_sea_far_from_the_origin_is_the_sea_at_it() {
    // Waves whose wavelengths divide 90 km repeat there exactly; the answer 90 km out
    // matches the answer at the origin.
    let settings = OceanSettings {
        waves: OceanWaves::Waves(vec![
            wave(Vec2::X, 100.0, 1.2, 4.0, 0.3),
            wave(Vec2::X, 37.5, 0.4, 1.0, 2.0),
            wave(Vec2::X, 9.0, 0.1, 0.1, 4.0),
        ]),
        ..OceanSettings::calm(0.0)
    };
    let world = ocean_world(settings);
    for tick in [0, 1_000, 50_000] {
        for x in [0.0, 3.3, 27.0, 61.9] {
            let near = world.sample(at(x, 0.0, 5.0), tick).unwrap();
            let far = world.sample(at(x + 90_000.0, 0.0, 5.0), tick).unwrap();
            assert!((near.surface_height_m - far.surface_height_m).abs() <= 1e-4);
            assert!((near.normal - far.normal).length() <= 1e-4);
        }
    }
}

#[test]
fn a_change_of_sea_blends_over_its_ticks() {
    let mut world = ocean_world(OceanSettings::calm(0.0));
    let p = at(12.0, 0.0, -7.0);
    let rough = storm_sea(8);
    let target = ocean_world(rough.clone())
        .sample(p, 1_100)
        .unwrap()
        .surface_height_m;
    world.set_ocean(rough, 1_000, 200).unwrap();
    // Before the change, the calm sea, also for ticks a rollback reads again.
    assert_eq!(world.sample(p, 999).unwrap().surface_height_m, 0.0);
    // Halfway, half of each.
    let mid = world.sample(p, 1_100).unwrap().surface_height_m;
    assert!((mid - target * 0.5).abs() < 1e-9, "{mid} {target}");
    // After, the new sea.
    let after = ocean_world(storm_sea(8)).sample(p, 1_300);
    assert_eq!(world.sample(p, 1_300), after);
}

#[test]
fn the_weather_raises_the_sea() {
    let wind = WindField::default();
    let clear = WeatherState::default();
    let storm = WeatherState::of_kind(WeatherKind::Storm, 1.0, 15.0, 0.5);
    let calm = OceanWind::from_weather(&wind, &clear, 0.0);
    let rough = OceanWind::from_weather(&wind, &storm, 0.0);
    let (direction, speed) = wind.prevailing(0.0);
    assert!((calm.speed_mps - speed).abs() < 1e-6);
    assert!((rough.speed_mps - speed * WeatherKind::Storm.wind_factor()).abs() < 1e-5);
    assert!((calm.direction.x - direction.x).abs() < 1e-6);
    let energy = |wind| -> f32 {
        OceanSettings::wind_sea(0.0, 1, wind)
            .waves()
            .unwrap()
            .iter()
            .map(|w| w.amplitude_m * w.amplitude_m)
            .sum()
    };
    assert!(energy(rough) > energy(calm) * 4.0);
    assert_eq!(
        energy(OceanWind::from_weather(&WindField::calm(), &storm, 0.0)),
        0.0
    );
}

/// A bed that slopes up along +X from 10 m deep at x = 0, out of the water at x = 100.
struct Slope;

impl WaterBed for Slope {
    fn bed_height_m(&self, pos: WorldPos) -> Option<f64> {
        (pos.0.z >= 0.0).then_some(-10.0 + pos.0.x * 0.1)
    }
}

#[test]
fn the_bed_sets_the_depth_and_the_shore() {
    let world = ocean_world(OceanSettings::calm(0.0));
    let water = WaterOverBed::new(&world, &Slope);
    let s = water.sample(at(30.0, 0.0, 5.0), 0).unwrap();
    assert!((s.depth_m - 7.0).abs() < 1e-5);
    assert!(water.sample(at(100.0, 0.0, 5.0), 0).is_none(), "the shore");
    assert!(water.sample(at(150.0, 0.0, 5.0), 0).is_none(), "dry land");
    // Where the bed is unknown, the water's own answer.
    assert_eq!(
        water.sample(at(150.0, 0.0, -5.0), 0).unwrap().depth_m,
        f32::INFINITY
    );
    let points = [
        at(30.0, 0.0, 5.0),
        at(150.0, 0.0, 5.0),
        at(150.0, 0.0, -5.0),
    ];
    let mut out = [None; 3];
    water.sample_batch(&points, 0, &mut out);
    for (p, s) in points.iter().zip(&out) {
        assert_eq!(*s, water.sample(*p, 0));
    }
    // Through a trait object, as vehicles take it.
    let q: &dyn WaterQuery = &water;
    assert!(q.sample(at(30.0, 0.0, 5.0), 0).is_some());
}

#[test]
fn terrain_is_a_bed() {
    // One 128 m cell of ground rising along X; a lake over it at 1 m.
    let grid = GridDesc::new(128.0, 3, 4, 64.0).unwrap();
    let mut terrain = Terrain::new(grid);
    let n = 129usize;
    let tile = HeightfieldTile::new(TileParts {
        cell: CellId::new(0, 0, 0, 0).unwrap(),
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: -6,
        height_offset_steps: 0,
        heights: (0..n * n).map(|i| ((i % n) * 4) as u16).collect(),
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights: vec![[0; 4]; 2 * n * n],
        layer_ids: vec![TerrainLayerId(0)],
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![0; 128 * 128],
    })
    .unwrap();
    terrain.insert_tile(tile).unwrap();
    let min = CellId::new(0, 0, 0, 0).unwrap().bounds(&grid).min.0;
    let mut world = WaterWorld::new(HZ).unwrap();
    world
        .insert(
            WaterBodyId(1),
            WaterBody::new(square(min.x + 64.0, min.z + 64.0, 64.0, 1.0, 9.0)),
        )
        .unwrap();
    let water = WaterOverBed::new(&world, &terrain);
    let p = at(min.x + 4.0, 0.0, min.z + 64.0);
    let ground = terrain.sample(p).height_m;
    assert!(ground > 0.1 && ground < 1.0, "{ground}");
    let s = water.sample(p, 0).unwrap();
    assert!((f64::from(s.depth_m) - (1.0 - ground)).abs() < 1e-5);
    let high = at(min.x + 100.0, 0.0, min.z + 64.0);
    assert!(
        water.sample(high, 0).is_none(),
        "the ground is above the lake"
    );
    // Off the resident tile the bed is unknown.
    assert_eq!(
        terrain.bed_height_m(at(min.x - 10.0, 0.0, min.z + 64.0)),
        None
    );
}

#[test]
fn underwater_is_the_depth_below_the_surface() {
    let world = ocean_world(OceanSettings::calm(3.0));
    assert_eq!(
        Underwater::at(&world, at(0.0, 1.0, 0.0), 0),
        Some(Underwater { depth_m: 2.0 })
    );
    assert_eq!(Underwater::at(&world, at(0.0, 4.0, 0.0), 0), None);
    let empty = WaterWorld::new(HZ).unwrap();
    assert_eq!(Underwater::at(&empty, at(0.0, -100.0, 0.0), 0), None);
}

// A water level the game can move (ENV-37).

const SEA: WaterBodyId = WaterBodyId(1);
const LAKE: WaterBodyId = WaterBodyId(2);
const RIVER: WaterBodyId = WaterBodyId(3);
const POOL: WaterBodyId = WaterBodyId(4);

fn corners(cx: f64, cz: f64, half: f64) -> Vec<[f64; 2]> {
    vec![
        [cx - half, cz - half],
        [cx + half, cz - half],
        [cx + half, cz + half],
        [cx - half, cz + half],
    ]
}

/// A stormy sea, the straight river, a lake at 1.3 m that is 3 m deep, and a pool.
fn mixed_world() -> WaterWorld {
    let mut world = ocean_world(storm_sea(5));
    world
        .insert(LAKE, WaterBody::lake(corners(0.0, 500.0, 60.0), 1.3, 3.0))
        .unwrap();
    world
        .insert(RIVER, WaterBody::new(straight_river()))
        .unwrap();
    world
        .insert(POOL, WaterBody::pool(corners(0.0, -300.0, 8.0), -0.7, 1.5))
        .unwrap();
    world
}

/// Points in every body of [`mixed_world`], on their banks and beside them.
fn mixed_points() -> Vec<WorldPos> {
    let mut points = random_points(37, 100, 700.0);
    for p in random_points(38, 60, 1.0) {
        points.push(at(100.0 + p.0.x * 105.0, 0.0, p.0.z * 11.0));
        points.push(at(p.0.x * 65.0, 0.0, 500.0 + p.0.z * 65.0));
        points.push(at(p.0.x * 9.0, 0.0, -300.0 + p.0.z * 9.0));
    }
    points
}

/// The bits at a tick, asked one by one and in a batch, which must agree.
fn read(world: &WaterWorld, points: &[WorldPos], tick: u64) -> Vec<Vec<u64>> {
    let mut out = vec![None; points.len()];
    world.sample_batch(points, tick, &mut out);
    let batch: Vec<_> = out.iter().map(bits).collect();
    let single: Vec<_> = points
        .iter()
        .map(|p| bits(&world.sample(*p, tick)))
        .collect();
    assert_eq!(batch, single, "tick {tick}");
    batch
}

#[test]
fn an_unmoved_body_gives_the_same_bits() {
    let points = mixed_points();
    let still = mixed_world();
    let mut moved = mixed_world();
    // Authored heights and flows of -0.0 keep their sign too.
    let zero = WaterBodyId(9);
    let far = at(3_000.0, 0.0, 3_000.0);
    moved
        .insert(
            zero,
            WaterBody::lake(corners(3_000.0, 3_000.0, 5.0), -0.0, 0.0),
        )
        .unwrap();
    let authored = bits(&moved.sample(far, 0));
    for id in [LAKE, RIVER, POOL, zero] {
        moved.set_rise(id, 2.7, 100, 33).unwrap();
        moved.set_rise(id, -0.4, 120, 0).unwrap();
        moved.set_rise(id, 0.0, 150, 77).unwrap();
        assert_eq!(moved.rise_keys(id).len(), 3);
    }
    for tick in [0, 50, 100, 228, 1_000, 1 << 40] {
        assert_eq!(read(&still, &points, tick), read(&moved, &points, tick));
        assert_eq!(bits(&moved.sample(far, tick)), authored);
    }
    assert_ne!(read(&still, &points, 130), read(&moved, &points, 130));
    // Back by its level, and with its keys taken away.
    moved.set_level(LAKE, 9.0, 2_000, 10).unwrap();
    moved.set_level(LAKE, 1.3, 2_100, 10).unwrap();
    assert_eq!(read(&still, &points, 2_111), read(&moved, &points, 2_111));
    moved.set_rise_keys(RIVER, &[]).unwrap();
    for tick in [101, 121] {
        let p = [at(50.0, 0.0, 3.0)];
        assert_eq!(read(&still, &p, tick), read(&moved, &p, tick));
    }
}

#[test]
fn a_level_moves_in_a_straight_line() {
    let mut world = mixed_world();
    // As docs/guide/water.md has it: to 3 m over 20 seconds.
    let (from, over) = (1_000_u64, 20 * HZ);
    world.set_level(LAKE, 3.0, from, over).unwrap();
    let middle = at(0.0, 0.0, 500.0);
    let rise = 3.0 - 1.3;
    let end = from + u64::from(over);
    for tick in from - 5..end + 5 {
        let into = tick.clamp(from, end) - from;
        let expect = rise * (into as f64 / f64::from(over));
        assert_eq!(world.rise_m(LAKE, tick, 0.0), Some(expect), "tick {tick}");
        let s = world.sample(middle, tick).unwrap();
        assert_eq!(s.surface_height_m, 1.3 + expect);
        assert_eq!(s.depth_m, (3.0 + expect) as f32);
        assert_eq!(s.normal, Vec3::Y);
        // The speed of the tick that ended here.
        let speed = if tick > from && tick <= end {
            (rise / 20.0) as f32
        } else {
            0.0
        };
        assert_eq!((s.flow_mps.x, s.flow_mps.z), (0.0, 0.0));
        assert!((s.flow_mps.y - speed).abs() <= 1e-7, "{}", s.flow_mps.y);
        // Between two ticks, their mix.
        let next = world.rise_m(LAKE, tick + 1, 0.0).unwrap();
        for alpha in [0.25, 0.5, 0.9] {
            let mixed = world.rise_m(LAKE, tick, alpha).unwrap();
            assert!((mixed - (expect + (next - expect) * alpha)).abs() <= 1e-12);
        }
        for (alpha, clamped) in [
            (1.0, next),
            (7.0, next),
            (f64::INFINITY, next),
            (-3.0, expect),
            (f64::NAN, expect),
        ] {
            assert_eq!(world.rise_m(LAKE, tick, alpha), Some(clamped));
        }
    }
    let last = world.sample(middle, end).unwrap().surface_height_m;
    assert!((last - 3.0).abs() <= 1e-12);
    assert_eq!(world.rise_m(LAKE, u64::MAX, 1.0), Some(rise));
    // A river rises whole: its slope and its current along the ground stay.
    let still = mixed_world();
    world.set_rise(RIVER, 1.5, 10, 30).unwrap();
    let p = at(60.0, 0.0, 4.0);
    let (a, b) = (still.sample(p, 25).unwrap(), world.sample(p, 25).unwrap());
    assert_eq!(b.surface_height_m, a.surface_height_m + 0.75);
    assert_eq!(b.normal, a.normal);
    assert_eq!((b.flow_mps.x, b.flow_mps.z), (a.flow_mps.x, a.flow_mps.z));
    assert!((b.flow_mps.y - a.flow_mps.y - 3.0).abs() <= 1e-6);
    assert!((b.depth_m - a.depth_m - 0.75).abs() <= 1e-6);
}

#[test]
fn a_move_at_once_is_there_at_its_tick() {
    let mut world = mixed_world();
    let p = at(0.0, 0.0, 500.0);
    world.set_rise(LAKE, 0.5, 40, 0).unwrap();
    let height = |world: &WaterWorld, tick| world.sample(p, tick).unwrap().surface_height_m;
    assert_eq!(height(&world, 39), 1.3);
    assert_eq!(height(&world, 40), 1.8);
    // It moved in one tick, so it has that speed for one tick, and never an infinite one.
    let flow = |world: &WaterWorld, tick| world.sample(p, tick).unwrap().flow_mps.y;
    assert_eq!([39, 40, 41].map(|t| flow(&world, t)), [0.0, 30.0, 0.0]);
    // At tick 0 there is no tick before.
    world.set_rise(LAKE, 0.25, 0, 0).unwrap();
    assert_eq!(
        world.rise_keys(LAKE),
        [RiseKey {
            from_tick: 0,
            from_m: 0.25,
            to_tick: 0,
            to_m: 0.25
        }]
    );
    assert_eq!((height(&world, 0), flow(&world, 0)), (1.55, 0.0));
    // Twice at one tick: the last call holds, and the tick before still reads the same.
    world.set_rise(LAKE, 1.0, 90, 0).unwrap();
    world.set_rise(LAKE, 2.0, 90, 0).unwrap();
    assert_eq!(world.rise_m(LAKE, 89, 0.0), Some(0.25));
    assert_eq!(world.rise_m(LAKE, 90, 0.0), Some(2.0));
}

/// A game's calls at one tick: every body on its own path, some at once, some over a time that
/// the next tick's call cuts short.
fn drive(world: &mut WaterWorld, tick: u64) {
    let wobble = |k: u64| ((tick * k) % 97) as f64 * 0.013 - 0.3;
    world.set_level(LAKE, 1.0 + wobble(31), tick, 1).unwrap();
    world.set_rise(RIVER, wobble(17), tick, 45).unwrap();
    world.set_rise(POOL, wobble(5), tick, 0).unwrap();
}

#[test]
fn a_rollback_reads_what_it_read() {
    let points = mixed_points();
    let mut world = mixed_world();
    let mut seen = Vec::new();
    for tick in 0..1_000 {
        drive(&mut world, tick);
        if tick >= 900 {
            seen.push((tick, read(&world, &points, tick)));
        }
    }
    for id in [LAKE, RIVER, POOL] {
        assert_eq!(world.rise_keys(id).len(), MAX_RISE_KEYS);
    }
    // More than the last 64, read again, and then replayed with the same calls.
    for (tick, before) in &seen {
        assert_eq!(&read(&world, &points, *tick), before, "tick {tick}");
    }
    for (tick, before) in &seen[36..] {
        drive(&mut world, *tick);
        assert_eq!(&read(&world, &points, *tick), before, "tick {tick}");
    }
}

#[test]
fn a_move_never_changes_a_tick_before_it() {
    // Long moves cut short at any point, whose fractions do not come out even.
    let points = [
        at(0.0, 0.0, 500.0),
        at(60.0, 0.0, 4.0),
        at(0.0, 0.0, -300.0),
    ];
    let mut rng = Rng::stream(37, StreamId::from_name("euc_env_water.tests.cuts"));
    for big in [0, 1 << 53, u64::MAX / 2] {
        let mut world = mixed_world();
        let mut now = big + 400;
        for _ in 0..200 {
            let ticks = now - 125..now;
            let before: Vec<_> = ticks.clone().map(|t| read(&world, &points, t)).collect();
            for id in [LAKE, RIVER, POOL] {
                let rise = rng.f64() * 2.0 - 0.7;
                let over = (rng.f64() * 700.0) as u32;
                world.set_rise(id, rise, now, over).unwrap();
                let keys = world.rise_keys(id);
                assert!(keys.len() <= MAX_RISE_KEYS);
                assert!(keys.windows(2).all(|k| k[0].from_tick < k[1].from_tick));
                let end = now + u64::from(over);
                assert_eq!(world.rise_m(id, end, 0.0), Some(rise));
            }
            for (tick, before) in ticks.zip(&before) {
                assert_eq!(&read(&world, &points, tick), before, "{tick} of {now}");
            }
            now += 1 + (rng.f64() * 300.0) as u64;
        }
    }
}

/// Every tick's rise at three points of its way to the next, and what a sample reads there.
fn line_bits(world: &WaterWorld, ticks: std::ops::Range<u64>) -> Vec<(u64, Vec<u64>)> {
    let middle = at(0.0, 0.0, 500.0);
    ticks
        .map(|tick| {
            let mut read = bits(&world.sample(middle, tick));
            for alpha in [0.0, 0.37, 1.0] {
                read.push(world.rise_m(LAKE, tick, alpha).unwrap().to_bits());
            }
            (tick, read)
        })
        .collect()
}

/// Makes a call with `at_tick`, and asserts that no tick before it changes. An `alpha` above 0
/// reads the next tick too, so the last tick before the call is compared at `alpha` 0 alone.
fn assert_keeps_the_past(world: &mut WaterWorld, at_tick: u64, call: impl Fn(&mut WaterWorld)) {
    let past = |world: &WaterWorld| {
        let mut read = line_bits(world, 0..at_tick);
        let last = &mut read.last_mut().unwrap().1;
        last.truncate(last.len() - 2);
        read
    };
    let before = past(world);
    call(world);
    for (before, after) in before.iter().zip(&past(world)) {
        assert_eq!(before, after, "a call at {at_tick}");
    }
}

#[test]
fn a_call_far_ahead_keeps_the_line_that_runs() {
    // A lake rises 10 m over 3,600 ticks. At tick 200 a call is made for a later tick.
    for (ahead, over) in [60, 127, 200, 900]
        .into_iter()
        .flat_map(|ahead| [0, 1, 60, 5_000].map(|over| (ahead, over)))
    {
        let mut world = mixed_world();
        world.set_rise(LAKE, 10.0, 0, 3_600).unwrap();
        let at_tick = 200 + ahead;
        assert_keeps_the_past(&mut world, at_tick, |world| {
            world.set_rise(LAKE, 3.0, at_tick, over).unwrap();
        });
        assert_eq!(world.rise_m(LAKE, 200, 0.0), Some(10.0 * (200.0 / 3_600.0)));
        let end = at_tick + u64::from(over);
        assert_eq!(world.rise_m(LAKE, end, 0.0), Some(3.0));
    }
}

#[test]
fn cutting_a_planned_leg_keeps_the_ones_before_it() {
    // Three legs planned at once, then the later ones cut, each at several places.
    for (third, second, over) in [(2_900, 1_700, 60), (2_101, 1_001, 0), (3_899, 1_999, 777)] {
        let mut world = mixed_world();
        world.set_rise(LAKE, 7.3, 100, 900).unwrap();
        world.set_rise(LAKE, -1.9, 1_000, 1_000).unwrap();
        world.set_rise(LAKE, 4.1, 2_100, 1_800).unwrap();
        for at_tick in [third, second] {
            assert_keeps_the_past(&mut world, at_tick, |world| {
                world.set_rise(LAKE, 0.7, at_tick, over).unwrap();
            });
        }
        // The leg that runs is cut last.
        assert_keeps_the_past(&mut world, 613, |world| {
            world.set_rise(LAKE, 2.2, 613, over).unwrap();
        });
        assert_eq!(world.rise_m(LAKE, 10_000, 0.0), Some(2.2));
    }
}

#[test]
fn two_calls_at_one_tick_keep_the_past() {
    // At once to 1 m, and from there on to 3 m: the ticks before still read the authored level.
    for over in [0, 1, 120] {
        let mut world = mixed_world();
        world.set_rise(LAKE, 1.0, 90, 0).unwrap();
        for _ in 0..2 {
            assert_keeps_the_past(&mut world, 90, |world| {
                world.set_rise(LAKE, 3.0, 90, over).unwrap();
            });
            assert_eq!(world.rise_m(LAKE, 89, 0.0), Some(0.0));
            let there = if over == 0 { 3.0 } else { 1.0 };
            assert_eq!(world.rise_m(LAKE, 90, 0.0), Some(there));
        }
    }
}

#[test]
fn a_call_every_tick_keeps_126_ticks() {
    for over in [0, 1, 45] {
        let mut world = mixed_world();
        let mut read: Vec<(u64, Vec<u64>)> = Vec::new();
        for tick in 0..400 {
            if tick >= 126 {
                let past = tick as usize - 126;
                let mut now = line_bits(&world, tick - 126..tick);
                now.iter_mut().for_each(|(_, bits)| bits.truncate(10));
                assert_eq!(now, read[past..], "over {over}, before tick {tick}");
            }
            let rise = ((tick * 31) % 97) as f64 * 0.013 - 0.3;
            world.set_rise(LAKE, rise, tick, over).unwrap();
            let mut now = line_bits(&world, tick..tick + 1).remove(0);
            now.1.truncate(10);
            read.push(now);
        }
    }
}

#[test]
fn a_move_before_the_keys_drops_them() {
    let mut world = mixed_world();
    world.set_rise(LAKE, 1.0, 500, 100).unwrap();
    world.set_rise(LAKE, 2.0, 700, 0).unwrap();
    // Before every key the lake stood as authored, so the move starts there.
    world.set_rise(LAKE, 0.5, 200, 50).unwrap();
    let key = |from_tick, from_m, to_tick, to_m| RiseKey {
        from_tick,
        from_m,
        to_tick,
        to_m,
    };
    assert_eq!(world.rise_keys(LAKE), [key(200, 0.0, 250, 0.5)]);
    assert_eq!(world.rise_m(LAKE, 10_000, 0.0), Some(0.5));
    // Once the oldest keys have gone, a tick before the rest holds what the oldest one kept
    // starts from.
    for tick in 0..300 {
        world.set_rise(POOL, 1.0 + tick as f64, tick, 0).unwrap();
    }
    let first = world.rise_keys(POOL)[0];
    assert_eq!(first, key(172, 172.0, 172, 173.0));
    assert_eq!(world.rise_m(POOL, 3, 0.0), Some(172.0));
    world.set_rise(POOL, 0.0, 3, 10).unwrap();
    assert_eq!(world.rise_keys(POOL), [key(3, 172.0, 13, 0.0)]);
}

#[test]
fn a_late_joiner_agrees() {
    let points = mixed_points();
    let mut server = mixed_world();
    for tick in 0..300 {
        drive(&mut server, tick);
    }
    server.set_level(LAKE, 4.0, 310, 1_000).unwrap();
    server.set_rise(RIVER, -1.0, 305, 77).unwrap();
    let mut joined = mixed_world();
    // It had moves of its own: they are replaced.
    joined.set_rise(LAKE, 77.0, 5, 5).unwrap();
    for id in [LAKE, RIVER, POOL] {
        joined.set_rise_keys(id, server.rise_keys(id)).unwrap();
        assert_eq!(joined.rise_keys(id), server.rise_keys(id));
    }
    let agree = |a: &WaterWorld, b: &WaterWorld| {
        for tick in (150..400).chain([1_000, 1_310, 5_000]) {
            assert_eq!(read(a, &points, tick), read(b, &points, tick));
        }
    };
    agree(&server, &joined);
    // And after the same later call.
    for world in [&mut server, &mut joined] {
        world.set_level(LAKE, 0.0, 399, 120).unwrap();
    }
    agree(&server, &joined);
    // A body that streams out and in again takes its keys back.
    let keys = server.rise_keys(LAKE).to_vec();
    let body = server.remove(LAKE).unwrap();
    server.insert(LAKE, body).unwrap();
    assert!(server.rise_keys(LAKE).is_empty());
    server.set_rise_keys(LAKE, &keys).unwrap();
    agree(&server, &joined);
}

#[test]
fn a_drained_body_is_dry() {
    let mut world = WaterWorld::new(HZ).unwrap();
    world
        .insert(LAKE, WaterBody::lake(corners(0.0, 500.0, 60.0), 1.0, 3.0))
        .unwrap();
    // A pond in the lake's bed, lower and of a lesser priority: it shows once the lake is gone.
    let mut pond = WaterBody::lake(corners(0.0, 500.0, 5.0), -1.5, 1.0);
    pond.priority = 0;
    world.insert(WaterBodyId(8), pond).unwrap();
    world
        .insert(RIVER, WaterBody::new(straight_river()))
        .unwrap();
    // Down 6 m in 60 ticks: 3 m at tick 30, where the depth is 0.
    world.set_level(LAKE, -5.0, 0, 60).unwrap();
    let side = at(30.0, 0.0, 500.0);
    let s = world.sample(side, 29).unwrap();
    assert!((s.depth_m - 0.1).abs() < 1e-6 && (s.flow_mps.y + 6.0).abs() < 1e-5);
    for tick in [30, 31, 60, 9_999] {
        assert_eq!(world.sample(side, tick), None, "tick {tick}");
    }
    let middle = at(0.0, 0.0, 500.0);
    assert_eq!(world.sample(middle, 29).unwrap().body, Some(LAKE));
    let pond = world.sample(middle, 30).unwrap();
    assert_eq!((pond.body, pond.depth_m), (Some(WaterBodyId(8)), 1.0));
    // Filled again, it is back.
    world.set_level(LAKE, 1.0, 100, 60).unwrap();
    assert_eq!(world.sample(side, 160).unwrap().depth_m, 3.0);

    // The river is 3 m deep on its centre line and 10 m to each bank, a parabola: fallen by
    // 1.92 m it is dry from sqrt(1 - 0.64) = 0.6 of the way out.
    world.set_rise(RIVER, -1.92, 0, 0).unwrap();
    for z in [-9.9, -6.05, 6.05, 10.0] {
        assert_eq!(world.sample(at(77.0, 0.0, z), 5), None, "z {z}");
    }
    for z in [-5.95, 0.0, 5.95] {
        assert!(world.sample(at(77.0, 0.0, z), 5).unwrap().depth_m > 0.0);
    }
    let s = world.sample(at(77.0, 0.0, 0.0), 5).unwrap();
    assert!((s.depth_m - 1.08).abs() < 1e-5);
    world.set_rise(RIVER, -3.5, 10, 0).unwrap();
    assert_eq!(world.sample(at(77.0, 0.0, 0.0), 10), None);
}

#[test]
fn has_water_is_never_false_where_a_sample_finds_some() {
    let mut rng = Rng::stream(37, StreamId::from_name("euc_env_water.tests.bounds"));
    let points = mixed_points();
    let mut found = Vec::new();
    for round in 0..40 {
        // No sea, whose answer would cover for the others.
        let mut world = mixed_world();
        world.remove(SEA).unwrap();
        let mut now = 0;
        for _ in 0..12 {
            for id in [LAKE, RIVER, POOL] {
                let rise = rng.f64() * 8.0 - 4.0;
                let over = (rng.f64() * 50.0) as u32;
                world.set_rise(id, rise, now, over).unwrap();
            }
            now += (rng.f64() * 60.0) as u64;
        }
        let mut wet = 0;
        for tick in (0..now + 80).step_by(7) {
            for p in &points {
                let Some(s) = world.sample(*p, tick) else {
                    continue;
                };
                wet += 1;
                // A box of no size, on the surface.
                let place = at(p.0.x, s.surface_height_m, p.0.z);
                let there = DAabb::from_center_half_extents(place, DVec3::new(0.0, 0.0, 0.0));
                assert!(world.has_water(&there), "round {round}, tick {tick}, {s:?}");
                world.bodies_in(&there, &mut found);
                assert!(found.contains(&s.body.unwrap()));
            }
        }
        assert!(wet > 1_000);
    }
    // And it still rejects: above the highest key, and at the old level once the keys are gone.
    let mut world = WaterWorld::new(HZ).unwrap();
    world
        .insert(LAKE, WaterBody::lake(corners(0.0, 0.0, 10.0), 20.0, 5.0))
        .unwrap();
    let level = |y| DAabb::from_center_half_extents(at(0.0, y, 0.0), DVec3::new(1.0, 0.5, 1.0));
    world.set_level(LAKE, 40.0, 100, 60).unwrap();
    assert!(world.has_water(&level(40.0)) && world.has_water(&level(20.0)));
    assert!(!world.has_water(&level(41.0)) && !world.has_water(&level(14.0)));
    world.set_level(LAKE, 10.0, 0, 0).unwrap();
    assert!(!world.has_water(&level(20.0)), "drained at every tick kept");
    world.set_rise_keys(LAKE, &[]).unwrap();
    assert!(world.has_water(&level(20.0)) && !world.has_water(&level(40.0)));
}

#[test]
fn the_bounds_follow_a_line_cut_short() {
    let mut world = WaterWorld::new(HZ).unwrap();
    world
        .insert(LAKE, WaterBody::lake(corners(0.0, 0.0, 10.0), 20.0, 5.0))
        .unwrap();
    let level = |y| DAabb::from_center_half_extents(at(0.0, y, 0.0), DVec3::new(1.0, 0.5, 1.0));
    world.set_level(LAKE, 40.0, 100, 60).unwrap();
    // Cut short half way: the level it was on its way to is never reached.
    world.set_level(LAKE, 20.0, 130, 60).unwrap();
    assert!(world.has_water(&level(29.0)) && !world.has_water(&level(31.0)));
    // Drawn between two ticks, it is inside its bounds too.
    let mut found = Vec::new();
    for (tick, alpha) in (90..200).flat_map(|t| [0.0, 0.3, 1.0].map(|a| (t, a))) {
        let drawn = world.still_surfaces(tick, alpha).next().unwrap().level_m;
        let there = DAabb::from_center_half_extents(at(0.0, drawn, 0.0), DVec3::new(0.0, 0.0, 0.0));
        assert!(world.has_water(&there), "tick {tick}, alpha {alpha}");
        world.bodies_in(&there, &mut found);
        assert_eq!(found, [LAKE]);
    }
}

#[test]
fn moves_that_cannot_be_made_are_refused() {
    let mut world = mixed_world();
    world.set_rise(LAKE, 1.0, 10, 20).unwrap();
    let kept = world.rise_keys(LAKE).to_vec();
    let nobody = WaterBodyId(99);
    let line = |from_tick, from_m, to_tick, to_m| RiseKey {
        from_tick,
        from_m,
        to_tick,
        to_m,
    };
    let key = |tick, rise_m| line(tick, rise_m, tick, rise_m);
    let unknown = Err(WaterError::UnknownBody(nobody));
    assert_eq!(world.set_rise(nobody, 1.0, 0, 0), unknown);
    assert_eq!(world.set_level(nobody, 1.0, 0, 0), unknown);
    assert_eq!(world.set_rise_keys(nobody, &[]), unknown);
    let sea = Err(WaterError::CannotMove(SEA));
    assert_eq!(world.set_rise(SEA, 1.0, 0, 0), sea);
    assert_eq!(world.set_level(SEA, 1.0, 0, 0), sea);
    assert_eq!(world.set_rise_keys(SEA, &[key(0, 1.0)]), sea);
    assert_eq!(
        world.set_level(RIVER, 1.0, 0, 0),
        Err(WaterError::CannotMove(RIVER))
    );
    for id in [nobody, SEA] {
        assert_eq!(world.rise_m(id, 0, 0.0), None);
        assert!(world.rise_keys(id).is_empty());
    }
    let bad = Err(WaterError::BadRise);
    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, MAX_RISE_M * 1.1] {
        assert_eq!(world.set_rise(LAKE, number, 15, 5), bad);
        assert_eq!(world.set_level(LAKE, number, 15, 5), bad);
        assert_eq!(world.set_rise_keys(LAKE, &[line(0, number, 9, 1.0)]), bad);
        assert_eq!(world.set_rise_keys(LAKE, &[line(0, 1.0, 9, number)]), bad);
    }
    // An end past the last tick; keys out of order, twice at a tick, ending before they begin,
    // and too many.
    assert_eq!(world.set_rise(LAKE, 2.0, u64::MAX - 1, 2), bad);
    assert_eq!(world.set_rise_keys(LAKE, &[key(5, 0.0), key(4, 1.0)]), bad);
    assert_eq!(world.set_rise_keys(LAKE, &[key(5, 0.0), key(5, 1.0)]), bad);
    assert_eq!(world.set_rise_keys(LAKE, &[line(5, 0.0, 4, 1.0)]), bad);
    let many: Vec<_> = (0..=MAX_RISE_KEYS as u64).map(|t| key(t, 0.1)).collect();
    assert_eq!(world.set_rise_keys(LAKE, &many), bad);
    // Nothing changed, and the most there may be are taken.
    assert_eq!(world.rise_keys(LAKE), kept);
    assert_eq!(world.rise_m(LAKE, 20, 0.0), Some(0.5));
    assert_eq!(world.set_rise_keys(LAKE, &many[1..]), Ok(()));
    // The last ticks there are.
    assert_eq!(world.set_rise(LAKE, 2.0, u64::MAX - 1, 1), Ok(()));
    assert_eq!(world.rise_m(LAKE, u64::MAX, 1.0), Some(2.0));
}

#[test]
fn the_still_surfaces_are_what_a_sample_reads() {
    let world = mixed_world();
    let still = |world: &WaterWorld, tick, alpha| -> Vec<_> {
        world.still_surfaces(tick, alpha).collect::<Vec<_>>()
    };
    // The lakes and pools alone, by id.
    let kinds: Vec<_> = still(&world, 0, 0.0)
        .iter()
        .map(|s| (s.id, s.kind))
        .collect();
    let want: Vec<_> = world
        .bodies()
        .filter(|(_, b)| matches!(b.kind(), WaterBodyKind::Lake | WaterBodyKind::Pool))
        .map(|(id, b)| (id, b.kind()))
        .collect();
    assert!(!want.is_empty());
    assert_eq!(kinds, want);

    let mut world = WaterWorld::new(HZ).unwrap();
    let outline = corners(0.0, 0.0, 10.0);
    world
        .insert(LAKE, WaterBody::lake(outline.clone(), 1.3, 3.0))
        .unwrap();
    let first = still(&world, 0, 0.0).remove(0);
    assert_eq!(first.outline.as_ref(), outline.as_slice());
    world.set_level(LAKE, 2.0, 100, 7).unwrap();
    for tick in 95..115 {
        let s = still(&world, tick, 0.0).remove(0);
        let sampled = world.sample(at(1.0, 0.0, 1.0), tick).unwrap();
        assert_eq!(s.level_m.to_bits(), sampled.surface_height_m.to_bits());
        assert!(std::sync::Arc::ptr_eq(&s.outline, &first.outline));
        let next = still(&world, tick + 1, 0.0).remove(0).level_m;
        let half = still(&world, tick, 0.5).remove(0).level_m;
        assert!((half - 0.5 * (s.level_m + next)).abs() < 1e-12);
        assert_eq!(still(&world, tick, 7.0).remove(0).level_m, next);
    }
    // Drained: gone from the tick `sample` says so, and back once it is filled.
    world.set_level(LAKE, -5.0, 200, 60).unwrap();
    for tick in 195..270 {
        let wet = world.sample(at(1.0, 0.0, 1.0), tick).is_some();
        assert_eq!(still(&world, tick, 0.0).len(), usize::from(wet), "{tick}");
    }
    assert!(still(&world, 270, 0.0).is_empty());
    world.set_level(LAKE, 1.0, 300, 60).unwrap();
    assert_eq!(still(&world, 360, 0.0).len(), 1);
}

#[test]
fn the_river_surfaces_are_what_a_sample_reads() {
    const RIVER: WaterBodyId = WaterBodyId(3);
    let mut world = mixed_world();
    let count = |world: &WaterWorld| {
        let rivers = world.bodies();
        rivers
            .filter(|(_, b)| b.kind() == WaterBodyKind::River)
            .count()
    };
    assert_eq!(world.river_surfaces(0, 0.0).count(), count(&world));

    world = WaterWorld::new(HZ).unwrap();
    world
        .insert(RIVER, WaterBody::new(straight_river()))
        .unwrap();
    let first = world.river_surfaces(0, 0.0).next().unwrap();
    assert_eq!((first.id, first.priority, first.rise_m), (RIVER, 2, 0.0));
    let ends = [first.sections[0], first.sections[first.sections.len() - 1]];
    assert_eq!(ends.map(|s| [s.x, s.y]), [[0.0, 12.0], [200.0, 10.0]]);
    assert_eq!(ends[0].half_width_m, 10.0);
    world.set_rise(RIVER, 1.5, 100, 7).unwrap();
    for tick in 95..115 {
        let s = world.river_surfaces(tick, 0.0).next().unwrap();
        assert!(std::sync::Arc::ptr_eq(&s.sections, &first.sections));
        // On the first section the centre line has that section's height and depth.
        let section = &s.sections[0];
        let sampled = world.sample(at(section.x, 0.0, section.z), tick).unwrap();
        assert_eq!(section.y + s.rise_m, sampled.surface_height_m);
        let next = world.river_surfaces(tick + 1, 0.0).next().unwrap().rise_m;
        let half = world.river_surfaces(tick, 0.5).next().unwrap().rise_m;
        assert!((half - 0.5 * (s.rise_m + next)).abs() < 1e-12);
    }
    // Gone from the tick no sample finds any of it: 3 m deep on its centre line.
    world.set_rise(RIVER, -5.0, 200, 60).unwrap();
    for tick in 195..270 {
        let wet = world.sample(at(50.0, 0.0, 0.0), tick).is_some();
        let drawn = world.river_surfaces(tick, 0.0).count();
        assert_eq!(drawn, usize::from(wet), "{tick}");
    }
}

#[test]
fn a_float_drifts_down_the_river() {
    // 200 m of a bend that starts 20 m in radius and opens by 10 m a turn, so that the river, 6 m
    // wide, never meets itself.
    let mut points = Vec::new();
    let (mut turn, mut run) = (0.0f64, 0.0f64);
    let radius = |turn: f64| 20.0 + 10.0 * turn / std::f64::consts::TAU;
    while run <= 210.0 {
        let r = radius(turn);
        points.push(RiverPoint {
            pos: at(r * turn.cos(), 0.0, r * turn.sin()),
            width_m: 6.0,
            depth_m: 2.0,
            speed_mps: 2.0,
        });
        turn += 4.0 / r;
        run += 4.0;
    }
    let mut world = WaterWorld::new(HZ).unwrap();
    world
        .insert(WaterBodyId(1), WaterBody::new(WaterShape::River { points }))
        .unwrap();
    let river = world.river_surfaces(0, 0.0).next().unwrap();
    // How far off the centre line a point is, and how far down it.
    let place = |x: f64, z: f64| {
        let (mut best, mut before) = ((f64::INFINITY, 0.0), 0.0);
        for pair in river.sections.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (ex, ez) = (b.x - a.x, b.z - a.z);
            let long = ex.hypot(ez);
            let u = (((x - a.x) * ex + (z - a.z) * ez) / (long * long)).clamp(0.0, 1.0);
            let off = (a.x + ex * u - x).hypot(a.z + ez * u - z);
            if off < best.0 {
                best = (off, before + u * long);
            }
            before += long;
        }
        best
    };
    let drift = || {
        let (mut x, mut z) = (river.sections[1].x, river.sections[1].z);
        let began = place(x, z).1;
        let (mut summed, mut gone, mut worst) = (0.0f64, 0.0f64, 0.0f64);
        let mut bits = Vec::new();
        for tick in 0.. {
            let s = world.sample(at(x, 0.0, z), tick).expect("never ashore");
            let step = s.flow_mps * (1.0 / HZ as f32);
            summed += f64::from(s.flow_mps.length()) / f64::from(HZ);
            let before = [x, z];
            x += f64::from(step.x);
            z += f64::from(step.z);
            gone += (x - before[0]).hypot(z - before[1]);
            let (off, down) = place(x, z);
            worst = worst.max(off);
            bits.extend([x.to_bits(), z.to_bits()]);
            if down - began >= 200.0 {
                println!(
                    "{tick} ticks: {worst:.3} m off the line, {gone:.3} m gone, {summed:.3} m \
                     summed, {:.3} m of the line",
                    down - began
                );
                break;
            }
        }
        assert!(worst <= 0.25, "{worst} m off its line");
        assert!((gone / summed - 1.0).abs() <= 1e-3, "{gone} for {summed}");
        bits
    };
    assert_eq!(drift(), drift());
}

// ----- rocks (ENV-41) -----

/// 200 m of river along +X, 20 m wide, 1.5 m/s on its centre line, with `rocks`.
fn rocky(rocks: &[(f64, f64, f32)]) -> WaterWorld {
    let mut world = WaterWorld::new(HZ).unwrap();
    let id = WaterBodyId(1);
    world.insert(id, WaterBody::new(straight_river())).unwrap();
    let rock = |&(x, z, radius_m): &(f64, f64, f32)| RiverRock { x, z, radius_m };
    let rocks: Vec<_> = rocks.iter().map(rock).collect();
    world.set_rocks(id, &rocks).unwrap();
    assert_eq!(world.rocks(id), rocks);
    world
}

fn flow(world: &WaterWorld, x: f64, z: f64) -> Vec3 {
    world
        .sample(at(x, 0.0, z), 0)
        .expect("in the river")
        .flow_mps
}

/// The length over the ground.
fn pace(flow: Vec3) -> f64 {
    f64::from(flow.x).hypot(f64::from(flow.z))
}

#[test]
fn no_rocks_no_change() {
    let plain = {
        let mut world = WaterWorld::new(HZ).unwrap();
        world
            .insert(WaterBodyId(1), WaterBody::new(straight_river()))
            .unwrap();
        world
    };
    let mut taken = rocky(&[(100.0, 0.0, 2.0)]);
    taken.set_rocks(WaterBodyId(1), &[]).unwrap();
    let far = rocky(&[(20.0, 0.0, 1.0)]);
    let mut rng = Rng::stream(41, StreamId::from_name("env41.points"));
    for i in 0..10_000 {
        let p = at(200.0 * rng.f64(), 0.0, 24.0 * rng.f64() - 12.0);
        let want = bits(&plain.sample(p, i));
        assert_eq!(want, bits(&rocky(&[]).sample(p, i)));
        assert_eq!(want, bits(&taken.sample(p, i)));
        // Nor where a rock does not reach.
        let near = (p.0.x - 20.0).hypot(p.0.z) < 4.0 || (p.0.x - 23.0).abs() < 3.0;
        assert!(near || want == bits(&far.sample(p, i)), "{p:?}");
    }
}

#[test]
fn nothing_flows_through_a_rock() {
    let plain = rocky(&[]);
    // Off the centre line and across a joint of the sections, at three sizes.
    for (x, z, a) in [(61.3, 0.0, 1.0f32), (61.3, 4.0, 0.2), (100.1, -3.0, 5.0)] {
        let world = rocky(&[(x, z, a)]);
        let a = f64::from(a);
        for i in 0..720 {
            let (sin, cos) = (f64::from(i) * 0.5).to_radians().sin_cos();
            // Just outside, where rounding cannot put the point in.
            let r = a * (1.0 + 1e-9);
            let (px, pz) = (x + r * cos, z + r * sin);
            let v = flow(&world, px, pz);
            let through = f64::from(v.x) * cos + f64::from(v.z) * sin;
            let u = pace(flow(&plain, px, pz));
            assert!(through.abs() <= 1e-5 * u, "{through} of {u} at {i}");
        }
        for i in 0..=100 {
            for j in 0..=100 {
                let off = |k: i32| (f64::from(k) / 50.0 - 1.0) * 5.0 * a;
                let (px, pz) = (x + off(i), z + off(j));
                if pz.abs() > 9.99 {
                    continue;
                }
                let v = pace(flow(&world, px, pz));
                assert!(v <= 2.001 * pace(flow(&plain, px, pz)), "{v}");
                assert!(off(i).hypot(off(j)) > 0.999 * a || v == 0.0);
            }
        }
    }
    // Two of a metre, a metre apart.
    let pair = [(60.0, -1.5, 1.0), (60.0, 1.5, 1.0)];
    let world = rocky(&pair);
    let mut most = 0.0f64;
    for (x, z, _) in pair {
        for i in 0..720 {
            let (sin, cos) = (f64::from(i) * 0.5).to_radians().sin_cos();
            let (px, pz) = (x + (1.0 + 1e-9) * cos, z + (1.0 + 1e-9) * sin);
            let v = flow(&world, px, pz);
            let through = f64::from(v.x) * cos + f64::from(v.z) * sin;
            most = most.max(through.abs() / pace(flow(&plain, px, pz)));
        }
    }
    println!("a metre apart, {most:.3} of the current runs through an edge");
    assert!(most <= 0.25, "{most}");
}

#[test]
fn the_current_has_no_jump() {
    let (plain, world) = (rocky(&[]), rocky(&[(100.0, 1.0, 1.0)]));
    let mut rng = Rng::stream(42, StreamId::from_name("env41.lines"));
    let mut most = 0.0f64;
    for _ in 0..1_000 {
        let (x, z) = (92.0 + 18.0 * rng.f64(), 12.0 * rng.f64() - 5.0);
        let (sin, cos) = (std::f64::consts::TAU * rng.f64()).sin_cos();
        let mut before: Option<Vec3> = None;
        for i in 0..400 {
            let (px, pz) = (x + 0.01 * f64::from(i) * cos, z + 0.01 * f64::from(i) * sin);
            if (px - 100.0).hypot(pz - 1.0) < 1.0 {
                before = None;
                continue;
            }
            if pz.abs() > 9.99 {
                break;
            }
            let v = flow(&world, px, pz);
            if let Some(b) = before {
                most = most.max(pace(v - b) / pace(flow(&plain, px, 0.0)));
            }
            before = Some(v);
        }
    }
    println!("the most the current changes in 1 cm: {most:.4} of itself");
    assert!(most <= 0.03, "{most}");
}

#[test]
fn rocks_change_only_the_flow() {
    // One on a bank, one on a joint, one past the river's end.
    let world = rocky(&[(50.0, 9.5, 2.0), (100.0, 0.0, 3.0), (203.0, 1.0, 2.0)]);
    let mut plain = rocky(&[]);
    let mut world = world;
    let mut changed = 0;
    for rise in [0.0, 0.4, -1.0] {
        for w in [&mut world, &mut plain] {
            w.set_rise(WaterBodyId(1), rise, 100, 60).unwrap();
        }
        let mut rng = Rng::stream(43, StreamId::from_name("env41.points"));
        for _ in 0..4_000 {
            let p = at(200.0 * rng.f64(), 0.0, 22.0 * rng.f64() - 11.0);
            let [with, none] = [&world, &plain].map(|w| w.sample(p, 130));
            changed += u32::from(with != none);
            let same = |s: Option<WaterSample>| {
                s.map(|s| WaterSample {
                    flow_mps: Vec3::ZERO,
                    ..s
                })
            };
            assert_eq!(bits(&same(with)), bits(&same(none)));
        }
    }
    assert!(changed > 1_000, "{changed}");
    // A batch says the same.
    let points: Vec<_> = (0..200)
        .map(|i| at(95.0 + 0.1 * f64::from(i), 0.0, 1.0))
        .collect();
    let mut out = vec![None; points.len()];
    world.sample_batch(&points, 130, &mut out);
    for (p, got) in points.iter().zip(&out) {
        assert_eq!(bits(got), bits(&world.sample(*p, 130)));
    }
}

#[test]
fn a_float_goes_round() {
    let world = rocky(&[(100.0, 0.0, 1.0)]);
    let mut late = Vec::new();
    let mut nearest = f64::INFINITY;
    for i in 0..31 {
        let (mut x, mut z) = (90.0, (f64::from(i) - 15.0) * 0.1);
        let mut passed = None;
        for step in 0..400 {
            let v = flow(&world, x, z);
            x += f64::from(v.x) / 20.0;
            z += f64::from(v.z) / 20.0;
            nearest = nearest.min((x - 100.0).hypot(z));
            if x > 107.0 {
                passed = Some(f64::from(step) / 20.0);
                break;
            }
        }
        if passed.is_none() {
            late.push(i);
        }
    }
    println!("none nearer than {nearest:.3} radii; not past in 20 s: {late:?}");
    assert!(nearest >= 0.98, "{nearest}");
    assert_eq!(late, [15], "only the one that starts dead centre is held");
}

#[test]
fn rocks_that_cannot_be_are_refused() {
    let mut world = rocky(&[(100.0, 0.0, 1.0)]);
    let id = WaterBodyId(1);
    world
        .insert(
            WaterBodyId(2),
            WaterBody::new(square(500.0, 0.0, 9.0, 0.0, 2.0)),
        )
        .unwrap();
    let rock = |x: f64, radius_m: f32| RiverRock {
        x,
        z: 0.0,
        radius_m,
    };
    let ok = [rock(10.0, 1.0)];
    assert_eq!(
        world.set_rocks(WaterBodyId(2), &ok),
        Err(WaterError::NotARiver(WaterBodyId(2)))
    );
    assert_eq!(
        world.set_rocks(WaterBodyId(3), &ok),
        Err(WaterError::UnknownBody(WaterBodyId(3)))
    );
    let bad: [Vec<RiverRock>; 6] = [
        vec![rock(f64::NAN, 1.0)],
        vec![rock(1.0, f32::NAN)],
        vec![rock(1.0, 0.1)],
        vec![rock(1.0, 21.0)],
        (0..65).map(|i| rock(3.0 * f64::from(i), 0.2)).collect(),
        (0..9)
            .map(|i| rock(50.0 + 0.1 * f64::from(i), 1.0))
            .collect(),
    ];
    for rocks in bad {
        let got = world.set_rocks(id, &rocks);
        assert!(matches!(got, Err(WaterError::BadRocks(_))), "{got:?}");
        assert_eq!(world.rocks(id), [rock(100.0, 1.0)], "it keeps those it had");
    }
    // Eight at one place, and sixty-four down the river.
    let eight: Vec<_> = (0..8)
        .map(|i| rock(50.0 + 0.1 * f64::from(i), 1.0))
        .collect();
    world.set_rocks(id, &eight).unwrap();
    let many: Vec<_> = (0..64).map(|i| rock(3.0 * f64::from(i), 0.5)).collect();
    world.set_rocks(id, &many).unwrap();
    let placed = &world.river_surfaces(0, 0.0).next().unwrap().rocks;
    assert_eq!(placed.len(), 64);
    assert!(placed.iter().all(|p| p.downstream == [1.0, 0.0]));
    world.remove(id);
    assert!(world.rocks(id).is_empty());
}

/// The index misses no section that a rock changes, in bends too: every rock put to every section
/// changes nothing more.
#[test]
fn no_rock_ends_at_a_line() {
    let points = [
        (0.0, 0.0),
        (18.0, 3.0),
        (24.0, 20.0),
        (8.0, 34.0),
        (20.0, 60.0),
    ];
    let points = points.map(|(x, z)| RiverPoint {
        pos: at(x, 0.0, z),
        width_m: 9.0,
        depth_m: 1.0,
        speed_mps: 1.5,
    });
    let mut world = WaterWorld::new(HZ).unwrap();
    let id = WaterBodyId(1);
    let shape = WaterShape::River {
        points: points.to_vec(),
    };
    world.insert(id, WaterBody::new(shape)).unwrap();
    let mut plain = WaterWorld::new(HZ).unwrap();
    plain.insert(id, world.body(id).unwrap().clone()).unwrap();
    let mut rng = Rng::stream(44, StreamId::from_name("env41.bends"));
    let (mut inside, mut behind) = (0, 0);
    for _ in 0..200 {
        let rock = RiverRock {
            x: 30.0 * rng.f64() - 2.0,
            z: 60.0 * rng.f64(),
            radius_m: 0.3 + 2.0 * rng.f32(),
        };
        world.set_rocks(id, &[rock]).unwrap();
        for _ in 0..200 {
            let a = f64::from(rock.radius_m);
            let off = |r: &mut Rng| (2.0 * r.f64() - 1.0) * 3.9 * a;
            let (dx, dz) = (off(&mut rng), off(&mut rng));
            let p = at(rock.x + dx, 0.0, rock.z + dz);
            let r = dx.hypot(dz);
            let (Some(with), Some(none)) = (world.sample(p, 0), plain.sample(p, 0)) else {
                continue;
            };
            if r < 3.8 * a && pace(none.flow_mps) > 0.05 {
                inside += 1;
                assert_ne!(with.flow_mps, none.flow_mps, "{rock:?} at {p:?}");
            }
        }
        // And down its slack, which is longer.
        let river = world.river_surfaces(0, 0.0).next().unwrap();
        let [tx, tz] = river.rocks[0].downstream;
        for _ in 0..50 {
            let a = f64::from(rock.radius_m);
            let along = a * (3.8 + 1.8 * rng.f64());
            let across = a * (1.6 * rng.f64() - 0.8);
            let p = at(
                rock.x + tx * along + tz * across,
                0.0,
                rock.z + tz * along - tx * across,
            );
            let (Some(with), Some(none)) = (world.sample(p, 0), plain.sample(p, 0)) else {
                continue;
            };
            if pace(none.flow_mps) > 0.05 {
                behind += 1;
                assert_ne!(with.flow_mps, none.flow_mps, "behind {rock:?} at {p:?}");
            }
        }
    }
    assert!(behind > 1_000, "{behind}");
    assert!(inside > 2_000, "{inside}");
}

// ----- the wind sea's cascade (ENV-33) -----

/// [`storm_sea`] with its short waves in a grid of `res`.
fn cascade_sea(seed: u64, res: u32) -> OceanSettings {
    OceanSettings {
        cascade: Some(OceanCascade { res }),
        ..storm_sea(seed)
    }
}

/// A tick that was prepared reads what one that was not does, in and out of a change of sea, one
/// point at a time and in a batch, and however many ticks were prepared since.
#[test]
fn a_cold_tick_is_a_prepared_one() {
    let make = || {
        let mut world = ocean_world(cascade_sea(1, 64));
        world.set_ocean(cascade_sea(2, 32), 100, 40).unwrap();
        world
    };
    let cold = make();
    let mut warm = make();
    let points = random_points(8, 40, 3_000.0);
    for tick in 60..180 {
        warm.prepare(tick);
        warm.prepare(tick);
        // A rollback of 20 ticks, one of 50, and now.
        for asked in [tick, tick - 20, tick - 50] {
            let mut out = vec![None; points.len()];
            warm.sample_batch(&points, asked, &mut out);
            assert_eq!(
                out.iter().map(bits).collect::<Vec<_>>(),
                read(&cold, &points, asked)[..points.len()],
                "{asked} at {tick}"
            );
        }
        assert_eq!(warm.ocean_surface(tick, 0.0), cold.ocean_surface(tick, 0.0));
    }
    // Between ticks the renderer's grid is made at its own time, and at 1 is the next tick's.
    let next = warm.ocean_surface(170, 1.0);
    assert_eq!(next, warm.ocean_surface(171, 0.0));
    assert_ne!(next, warm.ocean_surface(170, 0.5));
}

#[test]
fn the_cascade_takes_the_place_of_its_waves() {
    for (seed, res) in [(1, 32), (2, 64), (3, 128), (4, 256)] {
        let (with, without) = (cascade_sea(seed, res), storm_sea(seed));
        let shortest = 1_000.0 / res as f32;
        let kept: Vec<_> = (without.waves().unwrap().into_iter())
            .filter(|w| !(shortest..=62.5).contains(&w.wavelength_m))
            .collect();
        assert_eq!(with.waves().unwrap(), kept, "the rest keep their bits");
        assert!(kept.len() < without.waves().unwrap().len());
        // As much sea by its variance, over a square 4 km a side.
        let [with, without] = [with, without].map(ocean_world);
        let points = random_points(seed, 20_000, 2_000.0);
        let mut out = vec![None; points.len()];
        let mut variance = |world: &WaterWorld| {
            let mut sum = 0.0;
            for tick in [0, 40_000, 90_000, 200_000] {
                world.sample_batch(&points, tick, &mut out);
                let top = world.ocean_surface(tick, 0.0).unwrap().now;
                let reach = top.cascade.map_or(0.0, |c| c.reach_m)
                    + top
                        .waves
                        .iter()
                        .map(|w| f64::from(w.amplitude_m))
                        .sum::<f64>();
                for s in &out {
                    let height = s.unwrap().surface_height_m - top.sea_level_m;
                    assert!(height.abs() <= reach);
                    sum += height * height;
                }
            }
            sum
        };
        let share = variance(&with) / variance(&without);
        println!("{res}: {share:.3} of the variance of the sea summed directly");
        assert!((share - 1.0).abs() <= 0.05, "{share}");
    }
}

#[test]
fn a_cascade_needs_a_wind_sea_and_a_size() {
    let mut world = WaterWorld::new(HZ).unwrap();
    for res in [0, 16, 48, 63, 512] {
        let got = world.set_ocean(cascade_sea(1, res), 0, 0);
        assert!(matches!(got, Err(WaterError::BadOcean(_))), "{res}");
    }
    let by_hand = OceanSettings {
        cascade: Some(OceanCascade { res: 64 }),
        ..OceanSettings::calm(0.0)
    };
    assert!(world.set_ocean(by_hand, 0, 0).is_err());
    // With no wind there is nothing to carry.
    let still = OceanSettings {
        cascade: Some(OceanCascade { res: 64 }),
        ..OceanSettings::wind_sea(1.0, 3, OceanWind::CALM)
    };
    let still = ocean_world(still);
    assert_eq!(still.ocean_surface(9, 0.0).unwrap().now.cascade, None);
    let s = still.sample(at(3.0, 0.0, 4.0), 9).unwrap();
    assert_eq!((s.surface_height_m, s.normal), (1.0, Vec3::Y));
}

/// What says where water may be covers the crests of the grid too.
#[test]
fn the_bounds_reach_the_cascades_crests() {
    let world = ocean_world(cascade_sea(6, 64));
    let points = random_points(6, 20_000, 2_000.0);
    let mut out = vec![None; points.len()];
    world.sample_batch(&points, 777, &mut out);
    let top = out.iter().flatten().map(|s| s.surface_height_m);
    let top = top.fold(f64::MIN, f64::max);
    let bounds = DAabb {
        min: at(-1.0, top, -1.0),
        max: at(1.0, top + 1.0, 1.0),
    };
    assert!(world.has_water(&bounds));
}
