//! The road conform property test (TERR-07's gate): after roads are applied and the tiles
//! are cooked, the terrain under a road is the road's surface, across its whole banked
//! width, to within a centimetre.

use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_terrain::{
    RoadProfile, SamplePrecision, SplineKind, SplinePoint, SplineRoad, Terrain, TerrainLayerId,
};
use euc_terrain_cook::{RoadCurve, SourceLayer, SourceSet, SourceTile};
use euc_world::{CellId, GridDesc};

const SURFACE: TerrainLayerId = TerrainLayerId(20);
const GRASS: TerrainLayerId = TerrainLayerId(3);

fn grid() -> GridDesc {
    GridDesc::new(128.0, 3, 4, 64.0).unwrap()
}

/// A road of four to seven points that wanders without doubling back: 40 to 90 m between
/// points, up to 7% grade, 5 to 12 m wide, banked up to 0.08 rad.
fn random_road(rng: &mut Rng, id: u32) -> SplineRoad {
    let mut x = rng.f64() * 400.0 - 200.0;
    let mut z = rng.f64() * 400.0 - 200.0;
    let mut y = rng.f64() * 200.0 - 100.0;
    let heading0 = rng.f64() * std::f64::consts::TAU;
    let mut heading = heading0;
    let mut points = Vec::new();
    for _ in 0..rng.range_u32(4..8) {
        points.push(SplinePoint {
            pos: WorldPos(DVec3::new(x, y, z)),
            width_m: 5.0 + rng.f32() * 7.0,
            bank_rad: rng.f32() * 0.16 - 0.08,
        });
        heading = (heading + rng.f64() - 0.5).clamp(heading0 - 1.0, heading0 + 1.0);
        let step = 40.0 + rng.f64() * 50.0;
        x += heading.cos() * step;
        z += heading.sin() * step;
        y += (rng.f64() - 0.5) * 0.14 * step;
    }
    SplineRoad {
        id,
        kind: SplineKind::Road,
        points,
        profile: RoadProfile::flat(0.02),
        lanes: Vec::new(),
        surface_layer: SURFACE,
        shoulder_layer: None,
        flatten_falloff_m: 2.0 + rng.f32() * 6.0,
        priority: 0,
    }
}

/// Bumpy grass-covered ground under and around the road: every cell its bounds touch and
/// the ring around them.
fn ground_for(curve: &RoadCurve, rng: &mut Rng) -> Vec<SourceTile> {
    let g = grid();
    let mut cells = std::collections::BTreeSet::new();
    for cell in g.cell_range(0, curve.bounds()) {
        for dy in -1i64..=1 {
            for dx in -1i64..=1 {
                let (x, y) = (i64::from(cell.x()) + dx, i64::from(cell.y()) + dy);
                if (0..16).contains(&x) && (0..16).contains(&y) {
                    cells.insert(CellId::new(0, x as u32, y as u32, 0).unwrap());
                }
            }
        }
    }
    let base = curve.stations()[0].pos.0.y;
    let (tilt_x, tilt_z) = (rng.f64() * 0.1 - 0.05, rng.f64() * 0.1 - 0.05);
    cells
        .into_iter()
        .map(|cell| {
            let mut tile = SourceTile::from_fn(cell, 129, |i, j| {
                let x = f64::from(cell.x()) * 128.0 + i as f64;
                let z = f64::from(cell.y()) * 128.0 + j as f64;
                (base + (x - 1024.0) * tilt_x + (z - 1024.0) * tilt_z + rng.f64() * 3.0) as f32
            });
            tile.layers.push(SourceLayer {
                id: GRASS,
                weights: vec![255; 129 * 129],
            });
            tile
        })
        .collect()
}

#[test]
fn the_ground_under_a_road_is_the_road_surface_to_a_centimetre() {
    let mut rng = Rng::stream(0x7E44_0701, StreamId::from_name("road_conform"));
    let mut probes = 0;
    let mut worst = 0.0f64;
    for case in 0..24 {
        let curve = RoadCurve::new(random_road(&mut rng, case)).unwrap();
        let mut set = SourceSet::new(grid(), ground_for(&curve, &mut rng)).unwrap();
        let changed = set.apply_roads(std::slice::from_ref(&curve));
        assert!(!changed.is_empty());
        let mut terrain = Terrain::new(grid());
        for tile in set.cook_all().unwrap() {
            terrain.insert_tile(tile).unwrap();
        }

        let stations = curve.stations();
        for _ in 0..400 {
            // A point on a random segment of the centre line, a random distance to one side,
            // anywhere across the road's width.
            let k = rng.range_u32(4..stations.len() as u32 - 5) as usize;
            let (a, b) = (&stations[k], &stations[k + 1]);
            let u = rng.f64();
            let mix = |x: f64, y: f64| x + (y - x) * u;
            let half_width = mix(a.half_width_m, b.half_width_m);
            let lateral = (rng.f64() * 2.0 - 1.0) * half_width;
            let (ex, ez) = (b.pos.0.x - a.pos.0.x, b.pos.0.z - a.pos.0.z);
            let len = (ex * ex + ez * ez).sqrt();
            // To the right of travel on the ground plane.
            let (rx, rz) = (-ez / len, ex / len);
            let pos = WorldPos(DVec3::new(
                mix(a.pos.0.x, b.pos.0.x) + rx * lateral,
                0.0,
                mix(a.pos.0.z, b.pos.0.z) + rz * lateral,
            ));
            let want = mix(a.pos.0.y, b.pos.0.y) - lateral * mix(a.tan_bank, b.tan_bank);

            let sample = terrain.sample(pos);
            assert_eq!(sample.precision, SamplePrecision::Tile);
            let error = (sample.height_m - want).abs();
            worst = worst.max(error);
            assert!(
                error <= 0.01,
                "case {case}: {error} m off at segment {k}, {lateral} m from the centre"
            );
            // The centre line itself, and the paint well inside the road.
            if lateral.abs() <= half_width - 1.5 {
                assert_eq!(sample.layer, Some(SURFACE), "case {case} segment {k}");
            }
            probes += 1;
        }
        // Exactly on the centre line, at stations (away from the ends, where the ground
        // blends back over the last metres).
        for station in stations[4..stations.len() - 5].iter().step_by(7) {
            let sample = terrain.sample(station.pos);
            assert!(
                (sample.height_m - station.pos.0.y).abs() <= 0.01,
                "case {case}"
            );
        }
    }
    assert_eq!(probes, 24 * 400);
    // The bound is not vacuous: errors are real (quantisation, 1 m samples) but small.
    assert!(worst > 1e-5, "{worst}");
}

#[test]
fn applying_roads_twice_gives_the_same_tiles_and_far_ground_is_untouched() {
    let mut rng = Rng::stream(0x7E44_0702, StreamId::from_name("road_conform"));
    let curve = RoadCurve::new(random_road(&mut rng, 1)).unwrap();
    let sources = ground_for(&curve, &mut rng);
    let mut first = SourceSet::new(grid(), sources.clone()).unwrap();
    let mut second = SourceSet::new(grid(), sources.clone()).unwrap();
    let changed = first.apply_roads(std::slice::from_ref(&curve));
    assert_eq!(second.apply_roads(std::slice::from_ref(&curve)), changed);
    let reach = curve.reach_m() + 1.0;
    for source in &sources {
        let (a, b) = (
            first.tile(source.cell).unwrap(),
            second.tile(source.cell).unwrap(),
        );
        assert_eq!(a, b);
        assert_eq!(
            changed.contains(&source.cell),
            a != source,
            "{}",
            source.cell
        );
        // Every sample further than the road's reach from all its stations is as it was.
        for j in (0..129).step_by(3) {
            for i in (0..129).step_by(3) {
                let x = (f64::from(source.cell.x()) - 8.0) * 128.0 + i as f64;
                let z = (f64::from(source.cell.y()) - 8.0) * 128.0 + j as f64;
                let near = curve.stations().iter().any(|s| {
                    let (dx, dz) = (s.pos.0.x - x, s.pos.0.z - z);
                    dx * dx + dz * dz <= (reach + 0.5) * (reach + 0.5)
                });
                if !near {
                    assert_eq!(a.heights[j * 129 + i], source.heights[j * 129 + i]);
                    assert_eq!(a.layers[0].weights[j * 129 + i], 255);
                }
            }
        }
    }
    // Cooking the changed cells one at a time gives the bytes of cooking everything.
    let all = first.cook_all().unwrap();
    for cell in changed {
        let alone = first.cook(cell).unwrap();
        let from_all = all.iter().find(|t| t.cell() == cell).unwrap();
        assert_eq!(alone.encode(), from_all.encode());
    }
}
