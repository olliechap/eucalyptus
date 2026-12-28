//! TERR-39: the shelter mask cook. Each leaf cell's `"shelter"` payload is a `ShelterMask` of the
//! sky exposure under roofs and crowns and of the puddle capacity of the ground and its roads,
//! cooked as a cached step: the same inputs give the same bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Quat, WorldPos};
use euc_terrain::{
    FoliagePlacement, FoliageTier, FoliageType, ProfilePoint, RoadProfile, SplineKind, SplinePoint,
    SplineRoad, TerrainLayerId,
};
use euc_terrain_cook::{
    FoliageInputs, ShelterCanopy, ShelterConflict, ShelterInputs, ShelterLayer, ShelterMesh,
    ShelterState, SourceSet, SourceTile, TerrainCook, TerrainCookError, TerrainCooker,
    TerrainDocument, TerrainStep,
};
use euc_weather::{ShelterKind, ShelterMap, ShelterMask};
use euc_world::{CellId, CellPayloadKind, DataLayerId, GridDesc};

/// The cell whose minimum corner is world (0, 0).
const X0: u32 = 512;

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, X0 + x, X0 + y, 0).unwrap()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("euc-shelter-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Scratch(dir)
    }

    fn runner(&self) -> StepRunner {
        StepRunner::new(Arc::new(DerivedDataCache::open(&self.0, 1 << 32).unwrap()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `side` by `side` cells whose ground is `height(x, z)`, in world metres.
fn ground(side: u32, height: impl Fn(f64, f64) -> f64) -> SourceSet {
    let mut tiles = Vec::new();
    for y in 0..side {
        for x in 0..side {
            tiles.push(SourceTile::from_fn(cell(x, y), 129, |i, j| {
                height(
                    f64::from(x) * 128.0 + i as f64,
                    f64::from(y) * 128.0 + j as f64,
                ) as f32
            }));
        }
    }
    SourceSet::new(GridDesc::default(), tiles).unwrap()
}

/// A flat roof or floor over `[x0, x1] × [z0, z1]` at height `y`.
fn slab(id: u64, [x0, x1]: [f64; 2], [z0, z1]: [f64; 2], y: f64) -> ShelterMesh {
    let p = |x, z| WorldPos(DVec3::new(x, y, z));
    ShelterMesh {
        id,
        positions: vec![p(x0, z0), p(x1, z0), p(x1, z1), p(x0, z1)],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

fn trees(at: &[(f64, f64, f32)]) -> FoliageInputs {
    FoliageInputs {
        types: vec![
            FoliageType::new(0, "bush", FoliageTier::Persistent, 1.0),
            FoliageType::new(1, "oak", FoliageTier::Persistent, 1.0),
        ],
        rules: Vec::new(),
        seed: 3,
        placements: at
            .iter()
            .map(|&(x, z, scale)| FoliagePlacement {
                type_index: 1,
                position: WorldPos(DVec3::new(x, 0.0, z)),
                rotation: Quat::IDENTITY,
                scale,
            })
            .collect(),
        exclusions: Vec::new(),
    }
}

fn oak(cover: f32) -> ShelterCanopy {
    ShelterCanopy {
        type_index: 1,
        radius_m: 4.0,
        underside_m: 3.0,
        cover,
    }
}

/// A straight road along X at height 0 over the whole of the first cell, 8 m wide, middle z = 64.
fn road(kind: SplineKind, profile: RoadProfile) -> SplineRoad {
    SplineRoad {
        id: 1,
        kind,
        points: [-20.0, 64.0, 150.0]
            .map(|x| SplinePoint {
                pos: WorldPos(DVec3::new(x, 0.0, 64.0)),
                width_m: 8.0,
                bank_rad: 0.0,
            })
            .to_vec(),
        profile,
        lanes: Vec::new(),
        surface_layer: TerrainLayerId(1),
        shoulder_layer: None,
        flatten_falloff_m: 3.0,
        priority: 0,
    }
}

/// A 2.5% camber from the middle down to a kerb 0.15 m high at each edge.
fn cambered() -> RoadProfile {
    let point = |edge: f32, offset_m: f32, height_m: f32| ProfilePoint {
        edge,
        offset_m,
        height_m,
        u: 0.0,
    };
    RoadProfile {
        points: vec![
            point(-1.0, -1.5, 0.15),
            point(-1.0, 0.0, 0.15),
            point(-1.0, 0.0, 0.0),
            point(0.0, 0.0, 0.1),
            point(1.0, 0.0, 0.0),
            point(1.0, 0.0, 0.15),
            point(1.0, 1.5, 0.15),
        ],
        v_length_m: 8.0,
    }
}

fn cook(
    name: &str,
    sources: &SourceSet,
    roads: &[SplineRoad],
    foliage: Option<&FoliageInputs>,
    inputs: &ShelterInputs,
) -> TerrainCook {
    let scratch = Scratch::new(name);
    TerrainCooker::new(sources, roads, foliage, &scratch.runner())
        .unwrap()
        .with_shelter(inputs)
        .unwrap()
        .cook(None)
        .unwrap()
}

fn masks(cook: &TerrainCook) -> BTreeMap<CellId, ShelterMask> {
    cook.shelter
        .iter()
        .map(|(cell, bytes)| {
            let mask = ShelterMask::decode(bytes).unwrap();
            assert_eq!((mask.cell, mask.side, mask.resolution_m), (*cell, 128, 1.0));
            (*cell, mask)
        })
        .collect()
}

fn meshes(meshes: Vec<ShelterMesh>) -> ShelterInputs {
    ShelterInputs {
        meshes,
        ..ShelterInputs::default()
    }
}

/// The exposure and capacity of the metre at `(x, z)` in the first cell.
fn at(mask: &ShelterMask, x: usize, z: usize) -> (u8, u8) {
    (
        mask.exposure[z * 128 + x],
        mask.puddle_capacity[z * 128 + x],
    )
}

#[test]
fn a_roof_is_dry_and_the_ground_beside_it_is_open() {
    let roof = slab(1, [10.0, 20.25], [30.0, 40.5], 5.0);
    let cook = cook(
        "roof",
        &ground(1, |_, _| 0.0),
        &[],
        None,
        &meshes(vec![roof]),
    );
    let mask = masks(&cook).remove(&cell(0, 0)).unwrap();
    for z in 0..128 {
        for x in 0..128 {
            // A quarter of the last column and half of the last row are under it.
            let part = |v: usize, from: usize, to: usize, last: f64| match v {
                v if v >= from && v < to => 1.0,
                v if v == to => last,
                _ => 0.0,
            };
            let under = part(x, 10, 20, 0.25) * part(z, 30, 40, 0.5);
            let want = ((1.0 - under) * 255.0).round() as u8;
            assert_eq!(at(&mask, x, z), (want, 255), "({x}, {z})");
        }
    }
    // Weather takes it as it is, and reads the roof back.
    let mut map = ShelterMap::new(GridDesc::default());
    map.insert(mask).unwrap();
    let read = |x: f64, z: f64| map.exposure_at(WorldPos(DVec3::new(x, 0.0, z)));
    assert_eq!(read(15.0, 35.0), Some(0.0));
    assert_eq!(read(50.0, 35.0), Some(1.0));
}

#[test]
fn only_what_is_overhead_shelters() {
    // The ground is 100 m up; heights are the world's, not the cell's.
    let sources = ground(1, |_, _| 100.0);
    let mut under = slab(4, [60.0, 70.0], [10.0, 20.0], 104.0);
    // The other way round: both faces stop rain.
    under.indices = vec![0, 2, 1, 0, 3, 2];
    let mut wall = slab(5, [80.0, 90.0], [10.0, 20.0], 100.0);
    wall.positions = vec![
        WorldPos(DVec3::new(80.0, 100.0, 15.0)),
        WorldPos(DVec3::new(90.0, 100.0, 15.0)),
        WorldPos(DVec3::new(90.0, 110.0, 15.0)),
        WorldPos(DVec3::new(80.0, 110.0, 15.0)),
    ];
    let cook = cook(
        "overhead",
        &sources,
        &[],
        None,
        &meshes(vec![
            slab(1, [0.0, 10.0], [10.0, 20.0], 100.2),  // a floor
            slab(2, [20.0, 30.0], [10.0, 20.0], 101.9), // a table
            slab(3, [40.0, 50.0], [10.0, 20.0], 50.0),  // a cellar
            under,
            wall,
        ]),
    );
    let mask = masks(&cook).remove(&cell(0, 0)).unwrap();
    for x in [5, 25, 45, 85] {
        assert_eq!(at(&mask, x, 15).0, 255, "{x}");
    }
    assert_eq!(at(&mask, 65, 15).0, 0);
}

#[test]
fn a_roof_of_many_triangles_has_no_gap() {
    // A bumpy roof turned a little, over the corner of four cells, whose vertices fall anywhere.
    let mut roof = slab(1, [0.0, 0.0], [0.0, 0.0], 0.0);
    roof.positions.clear();
    roof.indices.clear();
    let n = 41;
    for j in 0..n {
        for i in 0..n {
            let (u, v) = (f64::from(i) * 1.7 - 34.0, f64::from(j) * 1.7 - 34.0);
            roof.positions.push(WorldPos(DVec3::new(
                128.0 + u * 0.96 - v * 0.28,
                8.0 + f64::from((i * 7 + j * 3) % 5) * 0.3,
                128.0 + u * 0.28 + v * 0.96,
            )));
            if i + 1 < n && j + 1 < n {
                let k = (j * n + i) as u32;
                let n = n as u32;
                roof.indices
                    .extend([k, k + 1, k + n, k + 1, k + n + 1, k + n]);
            }
        }
    }
    let cook = cook(
        "gaps",
        &ground(2, |_, _| 0.0),
        &[],
        None,
        &meshes(vec![roof]),
    );
    let masks = masks(&cook);
    let mut dry = 0;
    for (cell, mask) in &masks {
        for z in 0..128usize {
            for x in 0..128usize {
                let wx = f64::from(cell.x() - X0) * 128.0 + x as f64 + 0.5 - 128.0;
                let wz = f64::from(cell.y() - X0) * 128.0 + z as f64 + 0.5 - 128.0;
                let (u, v) = (wx * 0.96 + wz * 0.28, wz * 0.96 - wx * 0.28);
                if u.abs() < 33.0 && v.abs() < 33.0 {
                    assert_eq!(at(mask, x, z).0, 0, "{cell} ({x}, {z})");
                    dry += 1;
                }
            }
        }
    }
    assert!(dry > 4_000, "{dry}");
}

#[test]
fn crowns_thin_the_rain_and_a_dense_canopy_stops_it() {
    // One tree in the first cell, one across the edge from it in the second, one half as big
    // again, and eight on top of each other.
    let mut at_xz = vec![(30.0, 30.0, 1.0), (130.0, 60.0, 1.0), (30.0, 90.0, 1.5)];
    at_xz.extend((0..8).map(|i| (80.0 + f64::from(i) * 0.1, 100.0, 1.0)));
    let foliage = trees(&at_xz);
    let inputs = ShelterInputs {
        canopies: vec![oak(0.6)],
        ..ShelterInputs::default()
    };
    let cook = cook(
        "crowns",
        &ground(2, |_, _| 0.0),
        &[],
        Some(&foliage),
        &inputs,
    );
    let masks = masks(&cook);
    let mask = &masks[&cell(0, 0)];
    let thin = (0.4f64 * 255.0).round() as u8;
    assert_eq!(at(mask, 30, 30).0, thin);
    assert_eq!(at(mask, 36, 30).0, 255);
    // The tree in the next cell reaches 2 m into this one.
    assert_eq!((at(mask, 126, 60).0, at(mask, 124, 60).0), (thin, 255));
    assert_eq!(at(&masks[&cell(1, 0)], 1, 60).0, thin);
    // 6 m of crown, not 4.
    assert_eq!((at(mask, 35, 90).0, at(mask, 37, 90).0), (thin, 255));
    assert_eq!(at(mask, 80, 100).0, 0);
    // The edge of a crown is a part of a texel.
    let edge: Vec<u8> = (26..35).map(|x| at(mask, x, 33).0).collect();
    assert!(edge.iter().any(|e| *e > thin && *e < 255), "{edge:?}");
    // A type with no canopy shelters nothing.
    let open = ShelterInputs::default();
    let bare = cook_trees("crowns-none", &foliage, &open);
    assert!(bare.shelter.iter().all(|(_, bytes)| {
        let mask = ShelterMask::decode(bytes).unwrap();
        mask.exposure.iter().all(|e| *e == 255)
    }));
    // The foliage payloads are the cells' own, sheltered or not.
    assert_eq!(bare.foliage, cook.foliage);
}

fn cook_trees(name: &str, foliage: &FoliageInputs, inputs: &ShelterInputs) -> TerrainCook {
    cook(name, &ground(2, |_, _| 0.0), &[], Some(foliage), inputs)
}

#[test]
fn slopes_and_humps_shed_and_hollows_pool() {
    let capacity = |name: &str, height: &dyn Fn(f64, f64) -> f64| {
        let cook = cook(
            name,
            &ground(2, height),
            &[],
            None,
            &ShelterInputs::default(),
        );
        masks(&cook)
    };
    // Level ground is the model's own capacity, and a slope loses it by how steep it is, the
    // same up to and across the cells' edge.
    for (slope, want) in [(0.0, 255), (0.05, 128), (0.10, 0), (0.5, 0)] {
        let masks = capacity(&format!("slope-{slope}"), &|x, _| x * slope);
        for (cell, mask) in &masks {
            for z in 0..128 {
                for x in 0..128 {
                    // The world's own edge has nothing to fall to.
                    if cell.x() == X0 && x == 0 {
                        continue;
                    }
                    let got = at(mask, x, z).1;
                    // A cooked height is to the millimetre: 2% of a hollow.
                    assert!(got.abs_diff(want) <= 8, "{slope}: {cell} ({x}, {z}) {got}");
                }
            }
        }
    }
    // The same 4% slope with a long hollow and a long hump in it, 3 cm deep and high.
    let bent = capacity("bent", &|x, z| {
        let across = |middle: f64| 0.03 * (1.0 - ((z - middle) / 2.0).powi(2)).max(0.0);
        x * 0.04 - across(40.5) + across(80.5)
    });
    let mask = &bent[&cell(0, 0)];
    let (hollow, even, hump) = (at(mask, 60, 40).1, at(mask, 60, 60).1, at(mask, 60, 80).1);
    assert!(hollow > even + 30, "{hollow} {even}");
    assert!(hump + 30 < even, "{hump} {even}");
    // A hollow is worth one puddle: a hillside of 25% that curves both ways sheds all the same.
    let steep = capacity("steep", &|x, z| {
        x * 0.25 + ((x - 60.5).powi(2) + (z - 40.5).powi(2)) / 20.0
    });
    assert_eq!(at(&steep[&cell(0, 0)], 60, 40).1, 0);
}

#[test]
fn a_roads_camber_sheds_and_its_gutters_pool() {
    let across = |name: &str, kind: SplineKind, profile: RoadProfile| {
        let cook = cook(
            name,
            &ground(2, |_, _| 0.0),
            &[road(kind, profile)],
            None,
            &ShelterInputs::default(),
        );
        let mask = masks(&cook).remove(&cell(0, 0)).unwrap();
        let row: Vec<u8> = (56..72).map(|z| at(&mask, 40, z).1).collect();
        // The same all along it, up to the edge of the cell.
        assert_eq!(at(&mask, 127, 62).1, row[6]);
        row
    };
    let row = across("camber", SplineKind::Road, cambered());
    // z = 60 to 68 is the carriageway: its crown and both sides shed, the metre by each kerb
    // holds water and the next one some.
    assert!(row[6..10].iter().all(|c| *c == 0), "{row:?}");
    assert_eq!((row[4], row[11]), (255, 255), "{row:?}");
    assert!(
        (1..200).contains(&row[5]) && (1..200).contains(&row[10]),
        "{row:?}"
    );
    // The open ground past the kerbs is level.
    assert_eq!((row[0], row[15]), (255, 255), "{row:?}");
    // A road with no camber pools, and a river's profile is not a surface rain lies on.
    let flat = across("no-camber", SplineKind::Road, RoadProfile::flat(0.0));
    assert!(flat.iter().all(|c| *c == 255), "{flat:?}");
    let river = across("river", SplineKind::River, cambered());
    assert!(river.iter().all(|c| *c == 255), "{river:?}");
}

/// A 3 by 3 world with everything in it.
fn everything() -> (SourceSet, Vec<SplineRoad>, FoliageInputs, ShelterInputs) {
    let sources = ground(3, |x, z| {
        0.02 * x + 0.4 * ((x * 0.11).floor() % 3.0) * ((z * 0.07).floor() % 2.0)
    });
    let foliage = trees(
        &(0..60)
            .map(|i| {
                let i = f64::from(i);
                (
                    (i * 37.3) % 380.0 + 1.0,
                    (i * 71.9) % 380.0 + 1.0,
                    1.0 + (i as f32 % 4.0) * 0.3,
                )
            })
            .collect::<Vec<_>>(),
    );
    let inputs = ShelterInputs {
        canopies: vec![oak(0.7)],
        meshes: (0..12u32)
            .map(|i| {
                let x = 11.3 + f64::from(i) * 29.7;
                slab(u64::from(i), [x, x + 17.9], [x * 0.9, x * 0.9 + 13.1], 30.0)
            })
            .collect(),
        layers: vec![ShelterLayer {
            layer: DataLayerId(7),
            hides: BTreeSet::from([0, 4]),
            meshes: vec![slab(100, [200.0, 210.0], [20.0, 30.0], 30.0)],
        }],
    };
    (
        sources,
        vec![road(SplineKind::Road, cambered())],
        foliage,
        inputs,
    )
}

#[test]
fn the_same_input_gives_the_same_bytes() {
    let (sources, roads, foliage, inputs) = everything();
    let first = cook("same-1", &sources, &roads, Some(&foliage), &inputs);
    assert_eq!(first.shelter.len(), 9);
    assert!(!first.shelter_layers.is_empty());
    // Everything given in another order, on other threads, from an empty cache.
    let mut shuffled = inputs.clone();
    shuffled.meshes.reverse();
    let mut placed = foliage.clone();
    placed.placements.reverse();
    let scratch = Scratch::new("same-2");
    let runner = scratch.runner().with_workers(3);
    let cooker = TerrainCooker::new(&sources, &roads, Some(&placed), &runner)
        .unwrap()
        .with_shelter(&shuffled)
        .unwrap()
        .with_workers(4);
    assert_eq!(cooker.double_cook().unwrap(), vec![]);
    let second = cooker.cook(None).unwrap();
    assert_eq!(second.shelter, first.shelter);
    assert_eq!(second.shelter_layers, first.shelter_layers);
    // Cooking a cell alone gives what cooking the world gives, and only that cell.
    for (at, (cell, bytes)) in first.shelter.iter().enumerate() {
        let scratch = Scratch::new(&format!("same-one-{at}"));
        let one = TerrainCooker::new(&sources, &roads, Some(&foliage), &scratch.runner())
            .unwrap()
            .with_shelter(&inputs)
            .unwrap()
            .cook(Some(&[*cell]))
            .unwrap();
        assert_eq!(one.shelter, vec![(*cell, bytes.clone())]);
        assert!(one.foliage.iter().chain(&one.tiles).all(|(c, _)| c == cell));
    }
}

/// The mask bytes do not change by accident, on any machine: a change here needs a new
/// `TERRAIN_STEP_VERSION` and a reason.
#[test]
fn the_mask_bytes_are_pinned() {
    let (sources, roads, foliage, inputs) = everything();
    let cook = cook("pinned", &sources, &roads, Some(&foliage), &inputs);
    let mut hasher = blake3::Hasher::new();
    for (_, bytes) in &cook.shelter {
        hasher.update(bytes);
    }
    for (_, _, bytes) in &cook.shelter_layers {
        hasher.update(bytes);
    }
    assert_eq!(
        hasher.finalize().to_hex().as_str(),
        "0ebe2529e3c23aadb9f11430889d9eafb98d3a913e3132e8747fb33dd4152555"
    );
}

#[test]
fn a_destroyed_roof_is_a_whole_mask_of_its_layer() {
    let sources = ground(2, |_, _| 0.0);
    let house = |id, x: f64| slab(id, [x, x + 10.0], [10.0, 20.0], 6.0);
    let mut inputs = meshes(vec![house(1, 10.0), house(2, 40.0), house(3, 150.0)]);
    inputs.layers = vec![
        // The first house is gone, but for a corner of its roof.
        ShelterLayer {
            layer: DataLayerId(9),
            hides: BTreeSet::from([1]),
            meshes: vec![slab(0, [10.0, 12.0], [10.0, 12.0], 6.0)],
        },
        // Swapped for one that shelters the same: no mask of its own.
        ShelterLayer {
            layer: DataLayerId(4),
            hides: BTreeSet::from([3]),
            meshes: vec![house(3, 150.0)],
        },
    ];
    let cook = cook("layer", &sources, &[], None, &inputs);
    let own = masks(&cook).remove(&cell(0, 0)).unwrap();
    let [(layer, at_cell, bytes)] = &cook.shelter_layers[..] else {
        panic!("{:?}", cook.shelter_layers.len());
    };
    assert_eq!((*layer, *at_cell), (DataLayerId(9), cell(0, 0)));
    let broken = ShelterMask::decode(bytes).unwrap();
    assert_eq!(
        [(11, 11), (15, 15), (45, 15)].map(|(x, z)| (at(&own, x, z).0, at(&broken, x, z).0)),
        // The corner, the rest of that roof, and the house still standing.
        [(0, 0), (0, 255), (0, 0)]
    );
}

#[test]
fn two_layers_that_each_break_a_roof_show_as_both_broken() {
    // A bowl round the houses, so the capacity plane has something in it too.
    let sources = ground(1, |x, z| ((x - 40.0).powi(2) + (z - 40.0).powi(2)) / 900.0);
    let house = |id, x: f64| slab(id, [x, x + 10.0], [10.0, 20.0], 20.0);
    let broken = |id: u32, hides: &[u64]| ShelterLayer {
        layer: DataLayerId(id),
        hides: hides.iter().copied().collect(),
        meshes: Vec::new(),
    };
    let mut inputs = meshes(vec![house(1, 10.0), house(2, 40.0), house(3, 80.0)]);
    // The third layer is what the first two make together.
    inputs.layers = vec![broken(1, &[1]), broken(2, &[2]), broken(3, &[1, 2])];
    let cook = cook("two-layers", &sources, &[], None, &inputs);
    let c = cell(0, 0);
    let mut kind = ShelterKind::new(GridDesc::default(), false);
    let mut world = World::new(WorldDesc::default());
    kind.on_loaded(c, None, &cook.shelter[0].1, &mut world)
        .unwrap();
    let mut both = None;
    for (layer, _, bytes) in &cook.shelter_layers {
        if layer.0 == 3 {
            both = Some(ShelterMask::decode(bytes).unwrap());
        } else {
            kind.on_loaded(c, Some(*layer), bytes, &mut world).unwrap();
        }
    }
    kind.on_activate(c, &mut world);
    let mut whole = ShelterMap::new(GridDesc::default());
    whole.insert(both.unwrap()).unwrap();
    let map = world.resource::<ShelterMap>().unwrap();
    for (x, z) in (0..128).flat_map(|z| (0..128).map(move |x| (x, z))) {
        let p = WorldPos(DVec3::new(f64::from(x) + 0.5, 0.0, f64::from(z) + 0.5));
        assert_eq!(map.exposure_at(p), whole.exposure_at(p), "{x},{z}");
        assert_eq!(map.capacity_at(p), whole.capacity_at(p), "{x},{z}");
    }
    let exposure = |x| map.exposure_at(WorldPos(DVec3::new(x, 0.0, 15.0)));
    assert_eq!(
        [15.0, 45.0, 85.0].map(exposure),
        [Some(1.0), Some(1.0), Some(0.0)]
    );
}

#[test]
fn an_edit_cooks_again_only_the_masks_it_is_over() {
    let sources = ground(3, |_, _| 0.0);
    let scratch = Scratch::new("edit");
    let runner = scratch.runner();
    let run = |inputs: &ShelterInputs| {
        TerrainCooker::new(&sources, &[], None, &runner)
            .unwrap()
            .with_shelter(inputs)
            .unwrap()
            .cook(None)
            .unwrap()
    };
    let mut inputs = meshes(vec![slab(1, [10.0, 20.0], [10.0, 20.0], 5.0)]);
    assert_eq!(run(&inputs).rebuilt.len(), 18);
    assert_eq!(run(&inputs).rebuilt, vec![]);
    // A bridge over the edge of two cells.
    inputs
        .meshes
        .push(slab(2, [120.0, 140.0], [150.0, 160.0], 7.0));
    assert_eq!(
        run(&inputs).rebuilt,
        vec![
            (TerrainStep::Shelter, cell(0, 1)),
            (TerrainStep::Shelter, cell(1, 1)),
        ]
    );
    // Without shelter there is none, and nothing else is different.
    let plain = TerrainCooker::new(&sources, &[], None, &runner)
        .unwrap()
        .cook(None)
        .unwrap();
    assert!(plain.shelter.is_empty() && plain.shelter_layers.is_empty());
    assert_eq!(plain.tiles, run(&inputs).tiles);
    assert_eq!(plain.rebuilt, vec![]);
}

#[test]
fn inputs_that_are_not_usable_are_refused() {
    let sources = ground(1, |_, _| 0.0);
    let foliage = trees(&[]);
    let scratch = Scratch::new("refused");
    let runner = scratch.runner();
    let refused = |inputs: &ShelterInputs| -> String {
        match TerrainCooker::new(&sources, &[], Some(&foliage), &runner)
            .unwrap()
            .with_shelter(inputs)
        {
            Err(TerrainCookError::Shelter(why)) => why,
            Err(other) => panic!("{other}"),
            Ok(_) => panic!("taken"),
        }
    };
    let good = || slab(1, [0.0, 1.0], [0.0, 1.0], 5.0);
    let mut mesh = good();
    mesh.indices.pop();
    assert!(refused(&meshes(vec![mesh])).contains("whole triangles"));
    let mut mesh = good();
    mesh.indices[0] = 9;
    assert!(refused(&meshes(vec![mesh])).contains("past its positions"));
    let mut mesh = good();
    mesh.positions[1].0.y = f64::NAN;
    assert!(refused(&meshes(vec![mesh])).contains("not a number"));
    assert!(refused(&meshes(vec![good(), good()])).contains("two meshes"));
    let canopies = |canopies: Vec<ShelterCanopy>| ShelterInputs {
        canopies,
        ..ShelterInputs::default()
    };
    assert!(refused(&canopies(vec![oak(1.5)])).contains("cover"));
    assert!(refused(&canopies(vec![oak(0.5), oak(0.5)])).contains("two canopies"));
    let stranger = ShelterCanopy {
        type_index: 2,
        ..oak(0.5)
    };
    assert!(refused(&canopies(vec![stranger])).contains("no foliage type"));
    let endless = ShelterCanopy {
        radius_m: f32::INFINITY,
        ..oak(0.5)
    };
    assert!(refused(&canopies(vec![endless])).contains("size"));
    let state = |hides: &[u64]| ShelterLayer {
        layer: DataLayerId(2),
        hides: hides.iter().copied().collect(),
        meshes: Vec::new(),
    };
    let mut inputs = meshes(vec![good()]);
    inputs.layers = vec![state(&[8])];
    assert!(refused(&inputs).contains("which is no mesh"));
    inputs.layers = vec![state(&[1]), state(&[])];
    assert!(refused(&inputs).contains("two states"));
}

/// TERR-43: two roofs over one spot, each taken away by its own layer, leave it dry in every mask
/// when both are gone, and neither layer has one. The check finds it; houses side by side pass.
#[test]
fn layers_that_do_not_add_up_are_found() {
    let sources = ground(2, |_, _| 0.0);
    let scratch = Scratch::new("conflict");
    let runner = scratch.runner();
    let broken = |id: u32, hides: u64| ShelterLayer {
        layer: DataLayerId(id),
        hides: BTreeSet::from([hides]),
        meshes: Vec::new(),
    };
    let run = |inputs: &ShelterInputs| {
        let plain = || {
            TerrainCooker::new(&sources, &[], None, &runner)
                .unwrap()
                .with_shelter(inputs)
                .unwrap()
        };
        let checked = plain().with_shelter_check(BTreeMap::new());
        let cook = checked.cook(None).unwrap();
        // The check adds nothing to what is written.
        let without = plain().cook(None).unwrap();
        assert_eq!(without.shelter, cook.shelter);
        assert_eq!(without.shelter_layers, cook.shelter_layers);
        assert_eq!(without.shelter_conflicts, []);
        assert_eq!(cook.cached + cook.rebuilt.len() as u32, without.cached + 1);
        (cook.shelter_layers.len(), cook.shelter_conflicts)
    };
    let mut inputs = meshes(vec![
        slab(1, [10.0, 20.0], [10.0, 20.0], 5.0),
        slab(2, [10.0, 20.0], [10.0, 20.0], 9.0),
    ]);
    inputs.layers = vec![broken(7, 1), broken(4, 2)];
    let conflict = ShelterConflict {
        cell: cell(0, 0),
        layers: vec![DataLayerId(4), DataLayerId(7)],
        texels: 100,
    };
    assert_eq!(run(&inputs), (0, vec![conflict]));

    inputs.meshes[1] = slab(2, [40.0, 50.0], [10.0, 20.0], 9.0);
    assert_eq!(run(&inputs), (2, vec![]));
}

/// TERR-43: a document keeps its crowns and states, and gives the cook its inputs with the
/// world's meshes.
#[test]
fn a_document_holds_what_shelters_its_ground() {
    let sources = ground(1, |_, _| 0.0);
    let foliage = trees(&[(60.0, 60.0, 1.0)]);
    let mut doc = TerrainDocument::new(sources, Vec::new(), Vec::new(), Some(foliage)).unwrap();
    let state = |layer: u32, hides: &[u64]| ShelterState {
        layer: DataLayerId(layer),
        hides: hides.iter().copied().collect(),
    };
    doc.set_shelter(vec![oak(0.5)], vec![state(3, &[1])])
        .unwrap();
    let inputs = doc.shelter_inputs([
        (None, slab(1, [10.0, 20.0], [10.0, 20.0], 5.0)),
        (
            Some(DataLayerId(3)),
            slab(2, [10.0, 12.0], [10.0, 20.0], 5.0),
        ),
        (
            Some(DataLayerId(5)),
            slab(3, [30.0, 40.0], [10.0, 20.0], 5.0),
        ),
    ]);
    assert_eq!(inputs.canopies, doc.canopies());
    assert_eq!(inputs.meshes.len(), 1);
    let layers: Vec<_> = inputs
        .layers
        .iter()
        .map(|l| (l.layer.0, l.hides.len(), l.meshes[0].id))
        .collect();
    assert_eq!(layers, [(3, 1, 2), (5, 0, 3)]);
    let scratch = Scratch::new("document");
    let cook = doc
        .cooker(&scratch.runner())
        .unwrap()
        .with_shelter(&inputs)
        .unwrap()
        .cook(None)
        .unwrap();
    assert_eq!(cook.shelter_layers.len(), 2);

    // Refused, and what it held stays.
    for (canopies, states) in [
        (vec![oak(0.5), oak(0.6)], vec![]),
        (
            vec![ShelterCanopy {
                type_index: 2,
                ..oak(0.5)
            }],
            vec![],
        ),
        (vec![], vec![state(1, &[]), state(1, &[2])]),
    ] {
        let err = doc.set_shelter(canopies, states).unwrap_err();
        assert!(matches!(err, TerrainCookError::Shelter(_)), "{err}");
    }
    assert_eq!((doc.canopies().len(), doc.shelter_states().len()), (1, 1));
}
