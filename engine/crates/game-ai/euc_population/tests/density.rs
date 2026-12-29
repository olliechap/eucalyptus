//! POP-01's gate: the density field over profiles, districts and capacity.

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{ChunkLane, LaneChunk, LaneChunkKey, LaneGraph, LaneKey, LaneKind, LaneSettings};
use euc_population::{
    tile_target, ArchetypeId, ArchetypeRole, CapacityMap, CellCapacity, DensityCurve, DensityField,
    DensityInputs, DensitySource, DistrictId, DistrictMap, DistrictPolygon, DistrictRaster,
    DistrictRules, PopulationProfile, PopulationTables, SpawnTile, TileCapacity, WeatherModifier,
    WeightedArchetype, POPULATION_PROFILE_VERSION,
};
use euc_weather::{Curve24h, WeatherKind, WeatherState, WorldClock};
use euc_world::{CellId, GridDesc};

const BUSY: DistrictId = DistrictId(1);
const QUIET: DistrictId = DistrictId(2);

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn profile(name: &str, ped: f32, veh: f32) -> PopulationProfile {
    let mut hourly = [1.0; 24];
    hourly[2] = 0.0;
    hourly[17] = 4.0;
    PopulationProfile {
        version: POPULATION_PROFILE_VERSION,
        name: name.into(),
        archetypes: vec![
            WeightedArchetype {
                archetype: ArchetypeId(1),
                role: ArchetypeRole::Pedestrian,
                weight: 1.0,
            },
            WeightedArchetype {
                archetype: ArchetypeId(2),
                role: ArchetypeRole::Vehicle,
                weight: 1.0,
            },
        ],
        pedestrians: DensityCurve {
            base: ped,
            hourly: Curve24h { samples: hourly },
        },
        vehicles: DensityCurve::flat(veh),
        parked: DensityCurve::flat(0.0),
        parked_leave_per_h: 0.0,
        weather: vec![WeatherModifier {
            kind: WeatherKind::Storm,
            scale: 0.25,
        }],
        weekday: [1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 0.5],
    }
}

/// Busy: 20 pedestrians per 1,000 m², 30 vehicles per km. Quiet: 5 and 2, at density scale 2.
fn tables() -> PopulationTables {
    let mut quiet = DistrictRules::new(QUIET, "quiet", "suburb");
    quiet.density_scale = 2.0;
    PopulationTables::new(
        vec![profile("core", 20.0, 30.0), profile("suburb", 5.0, 2.0)],
        vec![DistrictRules::new(BUSY, "busy", "core"), quiet],
    )
    .unwrap()
}

fn noon() -> DensityInputs {
    DensityInputs {
        hour: 12.0,
        weekday: 0,
        weather: WeatherKind::Clear,
        scale: 1.0,
    }
}

fn uniform_capacity(grid: GridDesc, sidewalk_m2: f32, lane_m: f32) -> CapacityMap {
    CapacityMap::new(
        grid,
        TileCapacity {
            sidewalk_m2,
            lane_m,
        },
    )
    .unwrap()
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-5 * b.abs().max(1.0)
}

#[test]
fn target_is_density_times_capacity_times_scale() {
    let grid = GridDesc::default();
    let tables = tables();
    let map = DistrictMap::new(grid, BUSY);
    let capacity = uniform_capacity(grid, 500.0, 64.0);
    let tile = SpawnTile::from_world(at(100.0, 100.0), &grid);
    let half = DensityInputs {
        scale: 0.5,
        ..noon()
    };
    let t = tile_target(tile, &half, &tables, &map, &capacity);
    // 20 / 1,000 m² × 500 m² × 0.5, and 30 / km × 0.064 km × 0.5.
    assert!(close(t.pedestrians, 5.0), "{}", t.pedestrians);
    assert!(close(t.vehicles, 0.96), "{}", t.vehicles);
    // 17:00 is four times busier, weekday 5 twice, a storm a quarter: 20 × 4 × 2 × 0.25.
    let rush = DensityInputs {
        hour: 17.0,
        weekday: 5,
        weather: WeatherKind::Storm,
        scale: 1.0,
    };
    let t = tile_target(tile, &rush, &tables, &map, &capacity);
    assert!(close(t.pedestrians, 20.0 * 4.0 * 2.0 * 0.25 * 0.5));
    // 02:00 has no pedestrians; vehicles do not follow the pedestrian curve.
    let night = DensityInputs {
        hour: 2.0,
        ..noon()
    };
    let t = tile_target(tile, &night, &tables, &map, &capacity);
    assert_eq!(t.pedestrians, 0.0);
    assert!(close(t.vehicles, 30.0 * 0.064));
    // The quiet district's own scale doubles its profile.
    let quiet_map = DistrictMap::new(grid, QUIET);
    let t = tile_target(tile, &noon(), &tables, &quiet_map, &capacity);
    assert!(close(t.pedestrians, 5.0 * 2.0 * 0.5));
}

#[test]
fn a_tile_across_districts_averages_its_four_samples() {
    let grid = GridDesc::default();
    let tables = tables();
    let mut map = DistrictMap::new(grid, BUSY);
    let cell = CellId::from_world(at(0.0, 0.0), 0, &grid);
    // Texel column 0 busy, column 1 quiet: the cell's first tile is half and half.
    let mut raster = DistrictRaster::filled(BUSY);
    for z in 0..8 {
        raster.set(1, z, QUIET);
    }
    map.set_raster(cell, raster).unwrap();
    let capacity = uniform_capacity(grid, 1000.0, 1000.0);
    let min = cell.bounds(&grid).min.0;
    let tile = SpawnTile::from_world(at(min.x + 1.0, min.z + 1.0), &grid);
    let t = tile_target(tile, &noon(), &tables, &map, &capacity);
    // (20 + 20 + 5 × 2 + 5 × 2) / 4 and (30 + 30 + 2 × 2 + 2 × 2) / 4.
    assert!(close(t.pedestrians, 15.0), "{}", t.pedestrians);
    assert!(close(t.vehicles, 17.0), "{}", t.vehicles);
}

#[test]
fn unknown_districts_and_empty_tiles_give_zero() {
    let grid = GridDesc::default();
    let tables = tables();
    let mut map = DistrictMap::new(grid, BUSY);
    // District 99 has no rules: the square around the origin adds nothing.
    map.add_polygon(DistrictPolygon {
        district: DistrictId(99),
        priority: 0,
        points: vec![[-48.0, -48.0], [48.0, -48.0], [48.0, 48.0], [-48.0, 48.0]],
    })
    .unwrap();
    let capacity = uniform_capacity(grid, 800.0, 100.0);
    let unknown = SpawnTile::from_world(at(1.0, 1.0), &grid);
    let t = tile_target(unknown, &noon(), &tables, &map, &capacity);
    assert_eq!((t.pedestrians, t.vehicles), (0.0, 0.0));

    let mut field = DensityField::new();
    let source = DensitySource {
        pos: at(0.0, 0.0),
        radius_m: 40.0,
    };
    field.update(&[source], &noon(), &tables, &map, &capacity);
    let stats = field.stats();
    assert_eq!(stats.samples, stats.tiles * 4);
    assert_eq!(stats.unknown_district_samples, stats.samples);
    assert_eq!((stats.pedestrians, stats.vehicles), (0.0, 0.0));

    // A tile with no capacity is evaluated but samples nothing.
    let empty = uniform_capacity(grid, 0.0, 0.0);
    field.update(
        &[source],
        &noon(),
        &tables,
        &DistrictMap::new(grid, BUSY),
        &empty,
    );
    assert!(field.stats().tiles > 0);
    assert_eq!(field.stats().samples, 0);
    assert!(field
        .targets()
        .iter()
        .all(|t| t.pedestrians == 0.0 && t.vehicles == 0.0));
}

fn sources() -> [DensitySource; 3] {
    [
        DensitySource {
            pos: at(10.0, -7.0),
            radius_m: 150.0,
        },
        DensitySource {
            pos: at(130.5, 40.25),
            radius_m: 100.0,
        },
        DensitySource {
            pos: at(-301.0, 222.0),
            radius_m: 64.3,
        },
    ]
}

#[test]
fn field_covers_every_tile_within_range_once() {
    let grid = GridDesc::default();
    let tables = tables();
    let map = DistrictMap::new(grid, BUSY);
    let capacity = uniform_capacity(grid, 100.0, 50.0);
    let mut field = DensityField::new();
    let sources = sources();
    field.update(&sources, &noon(), &tables, &map, &capacity);

    let mut expected = Vec::new();
    let lo = SpawnTile::from_world(at(-600.0, -600.0), &grid);
    let hi = SpawnTile::from_world(at(600.0, 600.0), &grid);
    for z in lo.z..=hi.z {
        for x in lo.x..=hi.x {
            let tile = SpawnTile { z, x };
            let c = tile.center(&grid).0;
            let near = sources.iter().any(|s| {
                let (dx, dz) = (c.x - s.pos.0.x, c.z - s.pos.0.z);
                (dx * dx + dz * dz).sqrt() <= s.radius_m
            });
            if near {
                expected.push(tile);
            }
        }
    }
    let got: Vec<SpawnTile> = field.targets().iter().map(|t| t.tile).collect();
    assert_eq!(got, expected);
    assert_eq!(field.stats().tiles as usize, expected.len());
    // About 69, 31 and 13 tiles of 32 m in the three circles; the first two overlap.
    assert!(expected.len() > 80, "{}", expected.len());
    for t in field.targets() {
        assert_eq!(field.target(t.tile), Some(t));
    }
    assert_eq!(field.target(SpawnTile { z: 0, x: 0 }), None);

    // Non-finite sources add nothing; an empty update empties the field.
    let bad = [
        DensitySource {
            pos: at(f64::NAN, 0.0),
            radius_m: 100.0,
        },
        DensitySource {
            pos: at(0.0, 0.0),
            radius_m: f64::INFINITY,
        },
    ];
    field.update(&bad, &noon(), &tables, &map, &capacity);
    assert!(field.targets().is_empty());
    // A huge radius is clamped, not walked.
    let huge = DensitySource {
        pos: at(0.0, 0.0),
        radius_m: 1.0e9,
    };
    field.update(&[huge], &noon(), &tables, &map, &capacity);
    let side = (2.0 * euc_population::MAX_SOURCE_RADIUS_M / 32.0) as usize + 2;
    assert!(field.targets().len() <= side * side);
}

#[test]
fn field_order_does_not_depend_on_source_order() {
    let grid = GridDesc::default();
    let tables = tables();
    let mut map = DistrictMap::new(grid, BUSY);
    map.add_polygon(DistrictPolygon {
        district: QUIET,
        priority: 0,
        points: vec![[0.0, 0.0], [200.0, 30.0], [90.0, 170.0]],
    })
    .unwrap();
    let capacity = uniform_capacity(grid, 300.0, 90.0);
    let [a, b, c] = sources();
    let mut first = DensityField::new();
    first.update(&[a, b, c], &noon(), &tables, &map, &capacity);
    for order in [[c, b, a], [b, a, c], [a, c, b]] {
        let mut other = DensityField::new();
        other.update(&order, &noon(), &tables, &map, &capacity);
        assert_eq!(other.targets(), first.targets());
        assert_eq!(other.stats(), first.stats());
    }
    // Twice the same source changes nothing.
    let mut doubled = DensityField::new();
    doubled.update(&[a, b, c, a, b], &noon(), &tables, &map, &capacity);
    assert_eq!(doubled.targets(), first.targets());
}

#[test]
fn field_matches_tile_target() {
    let grid = GridDesc::default();
    let tables = tables();
    let mut map = DistrictMap::new(grid, BUSY);
    let cell = CellId::from_world(at(100.0, 100.0), 0, &grid);
    let mut raster = DistrictRaster::filled(QUIET);
    raster.set(3, 3, DistrictId(42));
    raster.set(4, 5, BUSY);
    map.set_raster(cell, raster).unwrap();
    let mut capacity = uniform_capacity(grid, 250.0, 70.0);
    let mut cell_cap = CellCapacity::uniform(TileCapacity {
        sidewalk_m2: 900.0,
        lane_m: 12.0,
    });
    cell_cap.tiles[5].lane_m = 333.0;
    capacity.set_cell(cell, cell_cap).unwrap();
    let inputs = DensityInputs {
        hour: 16.4,
        weekday: 6,
        weather: WeatherKind::Storm,
        scale: 0.8,
    };
    let mut field = DensityField::new();
    field.update(&sources(), &inputs, &tables, &map, &capacity);
    assert!(field.stats().unknown_district_samples > 0);
    for t in field.targets() {
        assert_eq!(*t, tile_target(t.tile, &inputs, &tables, &map, &capacity));
    }
}

fn unit(rng: &mut Rng) -> f64 {
    f64::from(rng.next_u32()) / 4_294_967_296.0
}

/// Even-odd, written independently of the crate's.
fn inside(points: &[[f64; 2]], x: f64, z: f64) -> bool {
    let mut crossings = 0;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        if (a[1] > z) != (b[1] > z) {
            let t = (z - a[1]) / (b[1] - a[1]);
            if x < a[0] + t * (b[0] - a[0]) {
                crossings += 1;
            }
        }
    }
    crossings % 2 == 1
}

#[test]
fn polygon_lookup_matches_a_brute_force_scan() {
    let grid = GridDesc::default();
    let mut rng = Rng::stream(0x90901, StreamId::from_name("pop01.polygons"));
    let mut map = DistrictMap::new(grid, DistrictId(0));
    // Rasters under part of the area, so misses fall through to them.
    let mut painted = std::collections::BTreeSet::new();
    for cell in grid.cell_range(
        0,
        euc_math::DAabb {
            min: at(-1000.0, -1000.0),
            max: at(0.0, 1000.0),
        },
    ) {
        map.set_raster(cell, DistrictRaster::filled(DistrictId(500)))
            .unwrap();
        painted.insert(cell);
    }
    // Star-shaped polygons from 5 m to 6 km across, so they bucket at every level from 0 to 6
    // and straddle cell edges.
    let mut polygons = Vec::new();
    for n in 0..120u16 {
        let size = 5.0 * 1200f64.powf(unit(&mut rng));
        let (cx, cz) = (
            unit(&mut rng) * 8000.0 - 4000.0,
            unit(&mut rng) * 8000.0 - 4000.0,
        );
        let corners = 3 + (rng.next_u32() % 9) as usize;
        let points: Vec<[f64; 2]> = (0..corners)
            .map(|i| {
                let angle =
                    (i as f64 + unit(&mut rng) * 0.8) / corners as f64 * std::f64::consts::TAU;
                let r = size * 0.5 * (0.3 + 0.7 * unit(&mut rng));
                [cx + r * angle.cos(), cz + r * angle.sin()]
            })
            .collect();
        let polygon = DistrictPolygon {
            district: DistrictId(n + 1),
            priority: (rng.next_u32() % 4) as i32,
            points,
        };
        let id = map.add_polygon(polygon.clone()).unwrap();
        polygons.push((id, polygon));
    }
    // Remove every tenth so stale buckets would show.
    for (id, _) in polygons.iter().step_by(10) {
        assert!(map.remove_polygon(*id));
    }
    let live: Vec<_> = polygons
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 10 != 0)
        .map(|(_, p)| p)
        .collect();
    let mut hits = 0;
    for _ in 0..10_000 {
        let (x, z) = (
            unit(&mut rng) * 9000.0 - 4500.0,
            unit(&mut rng) * 9000.0 - 4500.0,
        );
        let best = live
            .iter()
            .filter(|(_, p)| inside(&p.points, x, z))
            .max_by_key(|(id, p)| (p.priority, *id));
        let expected = match best {
            Some((_, p)) => {
                hits += 1;
                p.district
            }
            None if painted.contains(&CellId::from_world(at(x, z), 0, &grid)) => DistrictId(500),
            None => DistrictId(0),
        };
        assert_eq!(map.district_at(at(x, z)), expected, "at ({x}, {z})");
    }
    assert!(hits > 1000, "only {hits} points fell in a polygon");
}

#[test]
fn density_is_finite_and_never_negative() {
    let grid = GridDesc::default();
    let tables = tables();
    let mut map = DistrictMap::new(grid, BUSY);
    map.add_polygon(DistrictPolygon {
        district: QUIET,
        priority: 1,
        points: vec![[-50.0, -50.0], [60.0, -40.0], [0.0, 70.0]],
    })
    .unwrap();
    let capacity = uniform_capacity(grid, 1024.0, 500.0);
    let mut rng = Rng::stream(0x90902, StreamId::from_name("pop01.inputs"));
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -3.0, 1.0e30];
    let mut field = DensityField::new();
    for i in 0..1000 {
        let seconds = unit(&mut rng) * 1.0e9;
        let clock = WorldClock::new(seconds, 120.0);
        let kind = WeatherKind::ALL[(rng.next_u32() % 8) as usize];
        let weather = WeatherState::of_kind(kind, unit(&mut rng) as f32, 15.0, 0.5);
        let scale = if i % 7 == 0 {
            odd[(i / 7) % odd.len()]
        } else {
            (unit(&mut rng) * 3.0) as f32
        };
        let mut inputs = DensityInputs::from_clock(&clock, &weather, scale);
        if i % 11 == 0 {
            inputs.hour = odd[(i / 11) % odd.len()];
            inputs.weekday = (rng.next_u32() % 256) as u8;
        }
        field.update(
            &[DensitySource {
                pos: at(0.0, 0.0),
                radius_m: 80.0,
            }],
            &inputs,
            &tables,
            &map,
            &capacity,
        );
        assert!(!field.targets().is_empty());
        for t in field.targets() {
            for v in [t.pedestrians, t.vehicles] {
                assert!(v.is_finite() && v >= 0.0, "{v} at {inputs:?}");
            }
        }
    }
}

#[test]
fn lanes_give_their_length() {
    let lane = |road: u32, kind, points: Vec<Vec3>| ChunkLane {
        key: LaneKey {
            road,
            lane: 0,
            reverse: false,
        },
        kind,
        width_m: 3.0,
        speed_limit_mps: 10.0,
        s_entry_m: 0.0,
        s_exit_m: 100.0,
        points,
        left: None,
        right: None,
    };
    let straight =
        |z: f32, from: f32, to: f32| vec![Vec3::new(from, 0.0, z), Vec3::new(to, 0.0, z)];
    let mut lanes = LaneGraph::new(LaneSettings::default());
    lanes
        .insert_chunk(LaneChunk {
            key: LaneChunkKey(1),
            origin: at(0.0, 0.0),
            lanes: vec![
                // 22 m in the first tile and 41.5 m past it.
                lane(1, LaneKind::Car, straight(4.0, 10.0, 73.5)),
                lane(2, LaneKind::Bus, straight(8.0, 0.0, 20.0)),
                lane(3, LaneKind::Bike, straight(12.0, 0.0, 30.0)),
                lane(4, LaneKind::Sidewalk, straight(16.0, 0.0, 10.0)),
            ],
            connectors: Vec::new(),
            junctions: Vec::new(),
        })
        .unwrap();
    let mut map = CapacityMap::new(GridDesc::default(), TileCapacity::default()).unwrap();
    let elsewhere = CellId::from_world(at(1_000.0, 0.0), 0, map.grid());
    let had = TileCapacity {
        sidewalk_m2: 7.0,
        lane_m: 7.0,
    };
    map.set_cell(elsewhere, CellCapacity::uniform(had)).unwrap();
    map.set_lanes(&lanes).unwrap();
    let tile = |x: f64| map.tile(SpawnTile::from_world(at(x, 4.0), map.grid()));
    let is = |a: f32, b: f32| assert!((a - b).abs() <= 1.0, "{a} for {b}");
    is(tile(1.0).lane_m, 42.0);
    is(tile(33.0).lane_m, 32.0);
    is(tile(65.0).lane_m, 9.5);
    let sum: f32 = [1.0, 33.0, 65.0].map(|x| tile(x).lane_m).iter().sum();
    assert!((sum - 83.5).abs() < 0.08, "{sum}");
    assert!((tile(1.0).sidewalk_m2 - 30.0).abs() < 0.03);
    assert_eq!(tile(1_001.0), had, "no lane touches it");
}
