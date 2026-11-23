//! `WaterQuery` over lakes, rivers and the ocean (ENV-02): answers against closed forms,
//! overlap rules, the bed, determinism across runs, worker counts, strict mode and distance
//! from the origin.

use euc_env_water::{
    GerstnerWave, OceanSettings, OceanWaves, OceanWind, RiverPoint, StillWater, Underwater,
    WaterBed, WaterBody, WaterBodyId, WaterBodyKind, WaterError, WaterOverBed, WaterQuery,
    WaterSample, WaterShape, WaterWorld, WaveSpectrum, GRAVITY,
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
