//! The persistent foliage cook (TERR-08): deterministic, seamless across cells, and shaped by
//! its rules.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_terrain::{
    DensityCurve, FoliageCellData, FoliageInstance, FoliagePlacement, FoliageTier, FoliageType,
    RoadProfile, ScatterRule, SplineKind, SplinePoint, SplineRoad, Terrain, TerrainLayerId,
    FOLIAGE_FLAG_PLACED,
};
use euc_terrain_cook::forest::{self, forest_dense};
use euc_terrain_cook::{
    FoliageScatter, RoadCurve, ScatterExclusion, SourceLayer, SourceSet, SourceTile,
    TerrainCookError,
};
use euc_world::{CellId, GridDesc};

fn grid() -> GridDesc {
    GridDesc::default()
}

/// Leaf cell `(dx, dy)` from the world origin, whose near corner is world (128·dx, 128·dy).
fn cell(dx: u32, dy: u32) -> CellId {
    CellId::new(0, 512 + dx, 512 + dy, 0).unwrap()
}

/// `n` × `n` cells of ground `height(x, z)` from the world origin, with optional source
/// layers made by `layers(x, z)`, cooked into a `Terrain`.
fn ground(
    n: u32,
    height: impl Fn(f64, f64) -> f32,
    layers: impl Fn(f64, f64) -> Vec<(TerrainLayerId, u8)>,
    roads: &[RoadCurve],
) -> Terrain {
    let mut tiles = Vec::new();
    for dy in 0..n {
        for dx in 0..n {
            let (x0, z0) = (f64::from(dx) * 128.0, f64::from(dy) * 128.0);
            let mut tile = SourceTile::from_fn(cell(dx, dy), 129, |i, j| {
                height(x0 + i as f64, z0 + j as f64)
            });
            let mut by_layer: Vec<SourceLayer> = Vec::new();
            for j in 0..129 {
                for i in 0..129 {
                    for (id, w) in layers(x0 + i as f64, z0 + j as f64) {
                        let at = by_layer.iter().position(|l| l.id == id).unwrap_or_else(|| {
                            by_layer.push(SourceLayer {
                                id,
                                weights: vec![0; 129 * 129],
                            });
                            by_layer.len() - 1
                        });
                        by_layer[at].weights[j * 129 + i] = w;
                    }
                }
            }
            tile.layers = by_layer;
            tiles.push(tile);
        }
    }
    let mut set = SourceSet::new(grid(), tiles).unwrap();
    set.apply_roads(roads);
    let mut terrain = Terrain::new(grid());
    for tile in set.cook_all().unwrap() {
        terrain.insert_tile(tile).unwrap();
    }
    terrain
}

fn flat(n: u32) -> Terrain {
    ground(n, |_, _| 10.0, |_, _| Vec::new(), &[])
}

fn tree(id: u16, spacing: f32) -> FoliageType {
    FoliageType::new(id, "tree", FoliageTier::Persistent, spacing)
}

/// World X and Z of an instance of `cell`.
fn world_xz(cell: CellId, i: &FoliageInstance) -> (f64, f64) {
    let c = cell.bounds(&grid()).center().0;
    (c.x + f64::from(i.offset[0]), c.z + f64::from(i.offset[2]))
}

fn all_points(cells: &[FoliageCellData]) -> Vec<(f64, f64, u16, u8)> {
    cells
        .iter()
        .flat_map(|d| {
            d.instances.iter().map(move |i| {
                let (x, z) = world_xz(d.cell, i);
                (x, z, i.type_index, i.flags)
            })
        })
        .collect()
}

/// A scatter of two types (spacing 3 m and 1 m) with dense rules.
fn two_types() -> FoliageScatter {
    FoliageScatter::new(
        grid(),
        vec![tree(0, 3.0), tree(1, 1.0)],
        vec![ScatterRule::new(0, 0.2, 1), ScatterRule::new(1, 1.0, 2)],
        77,
    )
    .unwrap()
}

#[test]
fn the_scatter_is_the_same_bytes_twice_and_in_any_order() {
    let terrain = ground(
        3,
        |x, z| (20.0 + 0.05 * x + 0.02 * z) as f32,
        |_, _| Vec::new(),
        &[],
    );
    let scatter = two_types();
    let a: Vec<Vec<u8>> = scatter
        .cook_all(&terrain)
        .unwrap()
        .iter()
        .map(|d| d.encode())
        .collect();
    let b: Vec<Vec<u8>> = scatter
        .clone()
        .cook_all(&terrain)
        .unwrap()
        .iter()
        .map(|d| d.encode())
        .collect();
    assert_eq!(a, b);
    assert_eq!(a.len(), 9);
    // Cells cooked one at a time, last first, give the same bytes.
    let mut cells = terrain.resident_cells();
    cells.sort();
    for (k, c) in cells.iter().enumerate().rev() {
        assert_eq!(scatter.cook_cell(&terrain, *c).unwrap().encode(), a[k]);
    }
}

#[test]
fn a_cell_cooks_the_same_alone_as_with_the_whole_world() {
    // 5 × 5 cells; the middle cell with only the ground within reach (its 3 × 3 block,
    // since the reach is 21 m) cooks to the same bytes as with the whole world.
    let height = |x: f64, z: f64| (15.0 + 3.0 * ((x * 0.031).sin() + (z * 0.017).cos())) as f32;
    let whole = ground(5, height, |_, _| Vec::new(), &[]);
    let scatter = two_types()
        .with_placements(vec![FoliagePlacement {
            type_index: 0,
            position: WorldPos(DVec3::new(2.5 * 128.0, 12.0, 2.5 * 128.0 + 50.0)),
            rotation: Quat::IDENTITY,
            scale: 1.5,
        }])
        .unwrap();
    assert_eq!(scatter.reach_m(), 21.0);
    let mut alone = Terrain::new(grid());
    for dy in 1..4 {
        for dx in 1..4 {
            alone
                .insert_tile(whole.tile(cell(dx, dy)).unwrap().clone())
                .unwrap();
        }
    }
    let middle = cell(2, 2);
    let a = scatter.cook_cell(&whole, middle).unwrap();
    let b = scatter.cook_cell(&alone, middle).unwrap();
    assert!(a.instances.len() > 2000, "{}", a.instances.len());
    assert_eq!(a.encode(), b.encode());
    // With less than the reach the edge differs: the scatter does look that far.
    let mut cut = Terrain::new(grid());
    cut.insert_tile(whole.tile(middle).unwrap().clone())
        .unwrap();
    assert_ne!(
        scatter.cook_cell(&cut, middle).unwrap().encode(),
        a.encode()
    );
}

#[test]
fn no_two_instances_are_closer_than_their_spacing_even_across_cells() {
    let terrain = flat(3);
    let scatter = two_types();
    let cells = scatter.cook_all(&terrain).unwrap();
    let points = all_points(&cells);
    let spacing = |t: u16| if t == 0 { 3.0 } else { 1.0 };
    // Bucket by 3 m to compare neighbours only.
    let mut buckets = std::collections::BTreeMap::<(i64, i64), Vec<usize>>::new();
    for (k, p) in points.iter().enumerate() {
        buckets
            .entry(((p.0 / 3.0).floor() as i64, (p.1 / 3.0).floor() as i64))
            .or_default()
            .push(k);
    }
    let (mut pairs, mut across) = (0u64, 0u64);
    let mut nearest_ratio = f64::INFINITY;
    for (k, p) in points.iter().enumerate() {
        let (bx, bz) = ((p.0 / 3.0).floor() as i64, (p.1 / 3.0).floor() as i64);
        for dz in -1..=1 {
            for dx in -1..=1 {
                for &o in buckets.get(&(bx + dx, bz + dz)).into_iter().flatten() {
                    if o <= k {
                        continue;
                    }
                    let q = points[o];
                    let d = ((q.0 - p.0).powi(2) + (q.1 - p.1).powi(2)).sqrt();
                    let need = (spacing(p.2) + spacing(q.2)) * 0.5;
                    nearest_ratio = nearest_ratio.min(d / need);
                    pairs += 1;
                    if (p.0 / 128.0).floor() != (q.0 / 128.0).floor()
                        || (p.1 / 128.0).floor() != (q.1 / 128.0).floor()
                    {
                        across += 1;
                    }
                }
            }
        }
    }
    assert!(
        nearest_ratio >= 1.0,
        "a pair at {nearest_ratio} of its spacing"
    );
    assert!(
        pairs > 10_000 && across > 100,
        "{pairs} pairs, {across} across cells"
    );
}

#[test]
fn density_follows_the_rule_on_flat_ground() {
    let terrain = flat(2);
    for density in [0.01f32, 0.05] {
        let scatter = FoliageScatter::new(
            grid(),
            vec![tree(0, 0.5)],
            vec![ScatterRule::new(0, density, 9)],
            3,
        )
        .unwrap();
        let count: usize = scatter
            .cook_all(&terrain)
            .unwrap()
            .iter()
            .map(|d| d.instances.len())
            .sum();
        let want = f64::from(density) * 4.0 * 128.0 * 128.0;
        let ratio = count as f64 / want;
        assert!(
            (0.93..=1.07).contains(&ratio),
            "{density}: {count} of {want}"
        );
    }
    // Zero density places nothing.
    let none = FoliageScatter::new(
        grid(),
        vec![tree(0, 1.0)],
        vec![ScatterRule::new(0, 0.0, 1)],
        3,
    )
    .unwrap();
    assert!(none.cook_all(&terrain).unwrap().is_empty());
}

#[test]
fn slope_altitude_and_layer_curves_shape_where_instances_grow() {
    const MOSS: TerrainLayerId = TerrainLayerId(4);
    const SAND: TerrainLayerId = TerrainLayerId(5);
    // X < 128: flat at 10 m. X ≥ 128: a ramp rising 1 m a metre (45°) along X. Moss where
    // Z < 64 in each cell, sand elsewhere.
    let height = |x: f64, _z: f64| {
        if x < 128.0 {
            10.0
        } else {
            (10.0 + (x - 128.0)) as f32
        }
    };
    let layers = |_x: f64, z: f64| {
        if z.rem_euclid(128.0) < 64.0 {
            vec![(MOSS, 255)]
        } else {
            vec![(SAND, 255)]
        }
    };
    let terrain = ground(2, height, layers, &[]);
    let cook = |rule: ScatterRule| {
        let scatter = FoliageScatter::new(grid(), vec![tree(0, 1.0)], vec![rule], 5).unwrap();
        all_points(&scatter.cook_all(&terrain).unwrap())
    };
    // Slope: none steeper than 30°.
    let flat_only = cook(ScatterRule {
        slope_deg: DensityCurve::falling(20.0, 30.0).unwrap(),
        ..ScatterRule::new(0, 0.3, 1)
    });
    assert!(flat_only.len() > 5_000);
    assert!(
        flat_only.iter().all(|p| p.0 < 129.0),
        "a tree on the 45° ramp"
    );
    // Altitude: none above 60 m (the ramp passes 60 m at X = 178).
    let low = cook(ScatterRule {
        altitude_m: DensityCurve::falling(59.0, 60.0).unwrap(),
        ..ScatterRule::new(0, 0.3, 1)
    });
    assert!(low.iter().all(|p| p.0 < 178.5));
    assert!(low.iter().any(|p| p.0 > 170.0 && p.0 < 177.0));
    // Layers: on moss only, never on sand. Weights blend over the metre between samples, so
    // the moss reaches 0.4 of the way to the next sand sample (z 63.4) and from 0.4 of the way
    // back from the next cell's first moss sample (z 127.4).
    let moss = cook(ScatterRule {
        layer_weights: vec![(MOSS, DensityCurve::rising(0.4, 0.6).unwrap())],
        ..ScatterRule::new(0, 0.3, 1)
    });
    assert!(moss.len() > 5_000);
    let wrong: Vec<_> = moss
        .iter()
        .filter(|p| {
            let z = p.1.rem_euclid(128.0);
            !(z < 63.61 || z > 127.39)
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
    // A layer the ground does not have gives nothing.
    let rock = cook(ScatterRule {
        layer_weights: vec![(TerrainLayerId(9), DensityCurve::rising(0.0, 0.1).unwrap())],
        ..ScatterRule::new(0, 0.3, 1)
    });
    assert!(rock.is_empty());
}

fn road(z: f64) -> RoadCurve {
    RoadCurve::new(SplineRoad {
        id: 1,
        kind: SplineKind::Road,
        points: [10.0, 128.0, 246.0]
            .into_iter()
            .map(|x| SplinePoint {
                pos: WorldPos(DVec3::new(x, 10.0, z)),
                width_m: 6.0,
                bank_rad: 0.0,
            })
            .collect(),
        profile: RoadProfile::flat(0.0),
        lanes: Vec::new(),
        surface_layer: TerrainLayerId(3),
        shoulder_layer: None,
        flatten_falloff_m: 3.0,
        priority: 0,
    })
    .unwrap()
}

#[test]
fn no_instance_grows_on_a_road_in_a_hole_or_in_an_exclusion_zone() {
    let roads = [road(100.0)];
    let mut terrain = ground(2, |_, _| 10.0, |_, _| Vec::new(), &roads);
    // Cut a hole over cell (1, 1)'s quads 10..20 by re-cooking that tile with holes.
    let mut parts = terrain.tile(cell(1, 1)).unwrap().clone().into_parts();
    for qz in 10..20 {
        for qx in 10..20 {
            let bit = qz * 128 + qx;
            parts.holes[bit / 8] |= 1 << (bit % 8);
        }
    }
    terrain
        .insert_tile(euc_terrain::HeightfieldTile::new(parts).unwrap())
        .unwrap();
    let scatter = FoliageScatter::new(
        grid(),
        vec![tree(0, 1.0)],
        vec![ScatterRule {
            spline_distance: Some((SplineKind::Road, DensityCurve::rising(2.0, 2.01).unwrap())),
            ..ScatterRule::new(0, 0.5, 1)
        }],
        8,
    )
    .unwrap()
    .with_roads(&roads)
    .with_exclusions(vec![ScatterExclusion {
        min: [30.0, 30.0],
        max: [60.0, 50.0],
    }]);
    let points = all_points(&scatter.cook_all(&terrain).unwrap());
    assert!(points.len() > 15_000, "{}", points.len());
    // The road is 6 m wide along z = 100: nothing within 5 m of its centre (3 m half width,
    // 2 m clearance, less a quarter metre for the stations) between its ends at x = 10 and
    // x = 246.
    assert!(points
        .iter()
        .all(|p| (p.1 - 100.0).abs() >= 4.75 || p.0 < 7.0 || p.0 > 249.0));
    assert!(points.iter().any(|p| (p.1 - 100.0).abs() < 5.5));
    assert!(points
        .iter()
        .all(|p| !(p.0 >= 30.0 && p.0 <= 60.0 && p.1 >= 30.0 && p.1 <= 50.0)));
    assert!(points
        .iter()
        .all(|p| !(p.0 >= 138.0 && p.0 < 148.0 && p.1 >= 138.0 && p.1 < 148.0)));
    // A spline kind with no splines is far from everything.
    let rivers = FoliageScatter::new(
        grid(),
        vec![tree(0, 1.0)],
        vec![ScatterRule {
            spline_distance: Some((SplineKind::River, DensityCurve::rising(2.0, 3.0).unwrap())),
            ..ScatterRule::new(0, 0.5, 1)
        }],
        8,
    )
    .unwrap()
    .with_roads(&roads);
    assert!(all_points(&rivers.cook_all(&terrain).unwrap())
        .iter()
        .any(|p| (p.1 - 100.0).abs() < 3.0));
}

#[test]
fn hand_placements_are_kept_and_clear_their_spacing() {
    let terrain = flat(1);
    let at = |x: f64, z: f64| WorldPos(DVec3::new(x, 12.5, z));
    let rotation = Quat::from_axis_angle(Vec3::Y, 0.7);
    let placements = vec![
        FoliagePlacement {
            type_index: 0,
            position: at(40.0, 40.0),
            rotation,
            scale: 3.0,
        },
        // Two placed within each other's spacing are both kept.
        FoliagePlacement {
            type_index: 0,
            position: at(80.0, 80.0),
            rotation: Quat::IDENTITY,
            scale: 1.0,
        },
        FoliagePlacement {
            type_index: 0,
            position: at(81.0, 80.0),
            rotation: Quat::IDENTITY,
            scale: 1.0,
        },
        // Outside every cell with ground: kept by no cell.
        FoliagePlacement {
            type_index: 0,
            position: at(-500.0, 0.0),
            rotation: Quat::IDENTITY,
            scale: 1.0,
        },
    ];
    let scatter = FoliageScatter::new(
        grid(),
        vec![tree(0, 6.0), tree(1, 1.0)],
        vec![ScatterRule::new(1, 1.0, 1)],
        1,
    )
    .unwrap()
    .with_placements(placements)
    .unwrap();
    let data = scatter.cook_cell(&terrain, cell(0, 0)).unwrap();
    let placed: Vec<_> = data
        .instances
        .iter()
        .filter(|i| i.flags == FOLIAGE_FLAG_PLACED)
        .collect();
    assert_eq!(placed.len(), 3);
    let first = placed
        .iter()
        .find(|i| world_xz(cell(0, 0), i) == (40.0, 40.0))
        .unwrap();
    assert_eq!(first.offset[1], 12.5);
    assert!((first.scale() / 3.0 - 1.0).abs() < 0.012);
    let r = first.rotation();
    assert!(
        (r.x * rotation.x + r.y * rotation.y + r.z * rotation.z + r.w * rotation.w).abs() > 0.9999
    );
    // Scattered instances (spacing 1) keep (6 + 1) / 2 m from every placed one.
    for i in data.instances.iter().filter(|i| i.flags == 0) {
        let (x, z) = world_xz(cell(0, 0), i);
        for (px, pz) in [(40.0, 40.0), (80.0, 80.0), (81.0, 80.0)] {
            assert!(((x - px).powi(2) + (z - pz).powi(2)).sqrt() >= 3.5);
        }
    }
    assert!(data.instances.iter().filter(|i| i.flags == 0).count() > 5_000);
}

#[test]
fn instances_sit_on_the_cooked_ground_and_follow_their_type() {
    // A 30° slope along X, so the normal leans away from +X.
    let rise = 30f64.to_radians().tan();
    let terrain = ground(1, |x, _| (5.0 + rise * x) as f32, |_, _| Vec::new(), &[]);
    let types = vec![
        FoliageType {
            scale_range: (0.5, 2.0),
            ..tree(0, 2.0)
        },
        FoliageType {
            align_to_normal: 1.0,
            ..tree(1, 2.0)
        },
    ];
    let scatter = FoliageScatter::new(
        grid(),
        types,
        vec![ScatterRule::new(0, 0.1, 1), ScatterRule::new(1, 0.1, 2)],
        4,
    )
    .unwrap();
    let data = scatter.cook_cell(&terrain, cell(0, 0)).unwrap();
    let normal = Vec3::new(-rise as f32, 1.0, 0.0).normalize_or_zero();
    let (mut small, mut large) = (0, 0);
    for i in &data.instances {
        let (x, z) = world_xz(cell(0, 0), i);
        let s = terrain.sample(WorldPos(DVec3::new(x, 0.0, z)));
        // The offset is f32 metres from the cell's centre, so the sample is a few micrometres
        // off along the slope.
        assert!((f64::from(i.offset[1]) - s.height_m).abs() < 1e-4);
        let up = i.rotation().rotate(Vec3::Y);
        if i.type_index == 0 {
            assert!((up - Vec3::Y).length() < 4e-3, "{up:?}");
            assert!((0.49..=2.03).contains(&i.scale()));
            small += usize::from(i.scale() < 0.8);
            large += usize::from(i.scale() > 1.7);
        } else {
            assert!((up - normal).length() < 4e-3, "{up:?}");
            assert!((i.scale() - 1.0).abs() < 1e-6);
        }
    }
    assert!(small > 100 && large > 100, "{small} small, {large} large");
}

#[test]
fn instances_are_sorted_by_type_then_morton_order() {
    let terrain = flat(1);
    let data = two_types().cook_cell(&terrain, cell(0, 0)).unwrap();
    let morton = |i: &FoliageInstance| {
        let f = |v: f32| (((f64::from(v) + 64.0) / 128.0 * 65536.0).floor() as u64).min(65535);
        let (x, z) = (f(i.offset[0]), f(i.offset[2]));
        (0..16).fold(0u64, |m, b| {
            m | ((x >> b & 1) << (2 * b)) | ((z >> b & 1) << (2 * b + 1))
        })
    };
    let keys: Vec<(u16, u64)> = data
        .instances
        .iter()
        .map(|i| (i.type_index, morton(i)))
        .collect();
    assert!(keys.windows(2).all(|w| w[0] <= w[1]));
    assert!(keys.iter().any(|k| k.0 == 0) && keys.iter().any(|k| k.0 == 1));
    // The payload's reader accepts the order.
    assert_eq!(FoliageCellData::decode(&data.encode()).unwrap(), data);
}

#[test]
fn ground_cover_rules_are_not_cooked() {
    let terrain = flat(1);
    let scatter = FoliageScatter::new(
        grid(),
        vec![
            FoliageType::new(0, "grass", FoliageTier::GroundCover, 0.25),
            tree(1, 4.0),
        ],
        vec![ScatterRule::new(0, 10.0, 1), ScatterRule::new(1, 0.02, 2)],
        1,
    )
    .unwrap();
    // The grass's spacing does not widen the reach either.
    assert_eq!(scatter.reach_m(), 28.0);
    let data = scatter.cook_cell(&terrain, cell(0, 0)).unwrap();
    assert!(!data.instances.is_empty());
    assert!(data.instances.iter().all(|i| i.type_index == 1));
}

#[test]
fn bad_rules_and_placements_are_refused() {
    let foliage = |r: Result<FoliageScatter, TerrainCookError>| {
        matches!(r, Err(TerrainCookError::Foliage(_)))
    };
    assert!(foliage(FoliageScatter::new(
        grid(),
        vec![tree(0, 1.0)],
        vec![ScatterRule::new(1, 0.1, 1)],
        0
    )));
    assert!(foliage(FoliageScatter::new(
        grid(),
        vec![tree(0, 1.0)],
        vec![ScatterRule::new(0, -1.0, 1)],
        0
    )));
    assert!(foliage(FoliageScatter::new(
        grid(),
        vec![tree(0, 100.0)],
        vec![],
        0
    )));
    let ok = || FoliageScatter::new(grid(), vec![tree(0, 1.0)], vec![], 0).unwrap();
    let place = |type_index, x: f64, scale| FoliagePlacement {
        type_index,
        position: WorldPos(DVec3::new(x, 0.0, 0.0)),
        rotation: Quat::IDENTITY,
        scale,
    };
    assert!(foliage(ok().with_placements(vec![place(3, 0.0, 1.0)])));
    assert!(foliage(ok().with_placements(vec![place(0, f64::NAN, 1.0)])));
    assert!(foliage(ok().with_placements(vec![place(0, 0.0, 40.0)])));
    assert!(ok().with_placements(vec![place(0, 0.0, 2.0)]).is_ok());
    // A cell that is not a leaf of the grid.
    let terrain = flat(1);
    assert!(matches!(
        ok().cook_cell(&terrain, CellId::new(1, 256, 256, 0).unwrap()),
        Err(TerrainCookError::BadGrid(_))
    ));
}

#[test]
fn forest_dense_cells_hold_about_eight_thousand_instances() {
    let forest = forest_dense(3);
    let cells = forest.cook_foliage().unwrap();
    assert_eq!(cells.len(), 9);
    let counts: Vec<usize> = cells.iter().map(|d| d.instances.len()).collect();
    let total: usize = counts.iter().sum();
    let mean = total / 9;
    println!("forest_dense 3 × 3: {counts:?}, mean {mean}");
    assert!((6_000..=10_000).contains(&mean), "mean {mean} a cell");
    // Every persistent type grows, grass is not cooked, the landmark is placed.
    for t in [
        forest::CONIFER,
        forest::BROADLEAF,
        forest::BUSH,
        forest::FERN,
        forest::ROCK,
    ] {
        assert!(
            cells
                .iter()
                .any(|d| d.instances.iter().any(|i| i.type_index == t)),
            "type {t}"
        );
    }
    assert!(cells
        .iter()
        .all(|d| d.instances.iter().all(|i| i.type_index != forest::GRASS)));
    assert_eq!(
        cells
            .iter()
            .flat_map(|d| &d.instances)
            .filter(|i| i.flags == FOLIAGE_FLAG_PLACED)
            .count(),
        1
    );
    // A dense cell's payload is about the spec's 160 KB.
    let bytes = cells[4].encode().len();
    assert!((120_000..=200_000).contains(&bytes), "{bytes} bytes");
}

/// The spec's 4 km² world: at least 2M instances. Run in release:
/// `cargo test --release -p euc_terrain_cook --test foliage_scatter -- --ignored --nocapture`.
#[test]
#[ignore]
// The wall clock only times the run for the printout; it never reaches the cooked bytes.
#[allow(clippy::disallowed_methods)]
fn forest_dense_whole_world() {
    let start = std::time::Instant::now();
    let forest = forest_dense(forest::FOREST_DENSE_CELLS_PER_SIDE);
    let built = start.elapsed();
    let cells = forest.cook_foliage().unwrap();
    let cooked = start.elapsed() - built;
    let total: usize = cells.iter().map(|d| d.instances.len()).sum();
    let bytes: usize = cells.iter().map(|d| d.encode().len()).sum();
    println!(
        "forest_dense {0} × {0}: {total} instances in {1} cells, {bytes} bytes of MTFL; \
         ground {built:.2?}, foliage cook {cooked:.2?} ({2:.1} ms a cell)",
        forest::FOREST_DENSE_CELLS_PER_SIDE,
        cells.len(),
        cooked.as_secs_f64() * 1000.0 / cells.len() as f64,
    );
    assert!(total >= 2_000_000, "{total} instances");
}

#[test]
fn a_table_out_of_place_is_refused() {
    let refused = |types| {
        FoliageScatter::new(grid(), types, vec![], 0)
            .unwrap_err()
            .to_string()
    };
    let moved = refused(vec![tree(1, 1.0), tree(0, 1.0)]);
    assert!(moved.contains("has id 1 and is at place 0"), "{moved}");
    let gap = refused(vec![tree(0, 1.0), tree(2, 1.0)]);
    assert!(gap.contains("has id 2 and is at place 1"), "{gap}");
}
