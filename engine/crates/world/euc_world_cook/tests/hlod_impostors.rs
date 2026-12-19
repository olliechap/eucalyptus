//! WPART-20's gates: from the impostor level up an object with an impostor asset is placed in
//! the descriptor and left out of the mesh, at every level, in a fixed order, and through the
//! cache as without it.

use std::collections::BTreeSet;
use std::sync::Arc;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::decode_cooked_mesh;
use euc_ddc::{DerivedDataCache, StepRunner};
use euc_math::{Quat, Rng, StreamId, Vec3};
use euc_world::{
    hlod_origin, CellId, GridDesc, HlodDesc, HlodImpostor, WorldManifest, HLOD_DESC_KIND,
    HLOD_MESH_KIND,
};
use euc_world_cook::{
    build_hlod, HlodBuild, HlodCooker, HlodError, HlodSettings, HlodSource, ManifestBuilder,
    NoHlodMaterials,
};

mod common;
use common::*;

/// The impostor geometry would bake for the house, and for the sphere.
const HOUSE_IMPOSTOR: AssetId = AssetId(7_001);
const SPHERE_IMPOSTOR: AssetId = AssetId(7_002);

fn build(grid: &GridDesc, sources: &[HlodSource], settings: &HlodSettings) -> HlodBuild {
    build_hlod(grid, WORLD, sources, &meshes(), &NoHlodMaterials, settings).unwrap()
}

/// A house with an impostor and a plain box, in two leaf cells of one level 1 cell.
fn pair(grid: &GridDesc) -> Vec<HlodSource> {
    let lib = meshes();
    let mut house = source(grid, &lib, 1, HOUSE, at(10.0, 0.0, 20.0));
    house.impostor = Some(HOUSE_IMPOSTOR);
    house.rotation = Quat::from_axis_angle(Vec3::Y, 0.5);
    house.scale = Vec3::new(1.0, 2.0, 1.0);
    let mut plain = source(grid, &lib, 2, BOX, at(200.0, 3.0, 100.0));
    plain.scale = Vec3::new(4.0, 4.0, 4.0);
    vec![house, plain]
}

/// Where the proxy of `cell` draws its impostors, in world space, with their assets.
fn placed(grid: &GridDesc, desc: &HlodDesc) -> Vec<(AssetId, [f64; 3])> {
    let origin = hlod_origin(desc.cell, grid).0;
    desc.impostors
        .iter()
        .map(|i| {
            (
                i.asset,
                [
                    f64::from(i.position[0]) + origin.x,
                    f64::from(i.position[1]) + origin.y,
                    f64::from(i.position[2]) + origin.z,
                ],
            )
        })
        .collect()
}

/// A town where every house and every second sphere has an impostor.
fn impostor_town(grid: &GridDesc, seed: u64, count: u64) -> Vec<HlodSource> {
    let mut sources = town(grid, &meshes(), seed, count);
    for source in &mut sources {
        source.impostor = match source.mesh {
            HOUSE => Some(HOUSE_IMPOSTOR),
            SPHERE if source.guid % 2 == 0 => Some(SPHERE_IMPOSTOR),
            _ => None,
        };
    }
    sources
}

#[test]
fn below_the_impostor_level_everything_is_merged() {
    let grid = GridDesc::default();
    let built = build(&grid, &pair(&grid), &HlodSettings::default());
    let proxy = built.proxy(cell(1, 256, 256)).unwrap();
    assert!(proxy.desc.impostors.is_empty());
    assert_eq!(proxy.stats.impostors, 0);
    assert_eq!(proxy.desc.triangle_count, 24);
    assert_eq!(proxy.desc.source_count, 2);
}

#[test]
fn from_the_impostor_level_up_an_object_with_an_impostor_is_placed_not_merged() {
    let grid = GridDesc::default();
    let sources = pair(&grid);
    let built = build(&grid, &sources, &HlodSettings::default());
    assert_eq!(built.proxies.len(), 7);
    for proxy in built.proxies.iter().filter(|p| p.cell.level() >= 2) {
        // The house is one impostor, where the house is, turned and scaled as the house is.
        assert_eq!(proxy.desc.impostors.len(), 1, "{}", proxy.cell);
        assert_eq!(proxy.stats.impostors, 1);
        let impostor = proxy.desc.impostors[0];
        assert_eq!(impostor.asset, HOUSE_IMPOSTOR);
        assert_eq!(
            placed(&grid, &proxy.desc),
            [(HOUSE_IMPOSTOR, [10.0, 0.0, 20.0])]
        );
        let turn = sources[0].rotation;
        assert_eq!(impostor.rotation, [turn.x, turn.y, turn.z, turn.w]);
        assert_eq!(impostor.scale, [1.0, 2.0, 1.0]);
        // The mesh is the box alone, and the proxy still stands for both objects.
        assert_eq!(proxy.desc.triangle_count, 12);
        assert_eq!(proxy.desc.source_count, 2);
        let mesh = decode_cooked_mesh(&proxy.mesh).unwrap();
        let origin = hlod_origin(proxy.cell, &grid).0;
        assert!(mesh
            .positions
            .iter()
            .all(|p| (f64::from(p[0]) + origin.x - 200.0).abs() <= 4.0));
        // The bounds hold the house's box as well as the mesh: a 10 x 40 x 10 house turned
        // half a radian reaches about 6.8 m from its centre on the ground.
        let low = f64::from(proxy.desc.bounds_min[0]) + origin.x;
        let high = f64::from(proxy.desc.bounds_max[0]) + origin.x;
        assert!((3.0..3.5).contains(&low), "{low}");
        assert_eq!(high, 204.0);
        assert_eq!(proxy.desc.bounds_min[1], -20.0);
        assert_eq!(proxy.desc.bounds_max[1], 20.0);
    }
}

#[test]
fn a_proxy_of_impostors_alone_has_no_mesh() {
    let grid = GridDesc::default();
    let house = pair(&grid).remove(0);
    let built = build(
        &grid,
        std::slice::from_ref(&house),
        &HlodSettings::default(),
    );
    assert_eq!(built.proxies.len(), 7);
    let mut manifest = ManifestBuilder::new(grid);
    built.add_to_manifest(&mut manifest);
    let manifest = WorldManifest::open(manifest.finish().unwrap()).unwrap();
    for proxy in &built.proxies {
        let record = manifest.find(proxy.cell).unwrap();
        let kinds: Vec<u64> = manifest.payloads(&record).map(|p| p.kind).collect();
        let deps: Vec<AssetId> = manifest.dependencies(&record).collect();
        if proxy.cell.level() == 1 {
            // Merged: a mesh and a descriptor, and the house's materials.
            assert_eq!(proxy.desc.triangle_count, 12);
            assert_eq!(kinds.len(), 2);
            assert_eq!(deps, [ROOF, WALLS]);
            continue;
        }
        assert!(proxy.mesh.is_empty());
        assert_eq!(proxy.desc.mesh, AssetId::NONE);
        assert_eq!(proxy.desc.triangle_count, 0);
        assert!(proxy.desc.materials.is_empty());
        assert_eq!(proxy.desc.impostors.len(), 1);
        assert_eq!(proxy.desc.source_count, 1);
        assert_eq!(HlodDesc::decode(&proxy.desc_bytes).unwrap(), proxy.desc);
        // The manifest lists the descriptor alone, and the impostor asset to load with it.
        assert_eq!(kinds, [HLOD_DESC_KIND]);
        assert!(!kinds.contains(&HLOD_MESH_KIND));
        assert_eq!(deps, [HOUSE_IMPOSTOR]);
        assert_eq!((record.min_y, record.max_y), (-20.0, 20.0));
    }
}

#[test]
fn the_impostor_level_is_a_setting() {
    let grid = GridDesc::default();
    let sources = pair(&grid);
    let at_level = |level: u8| {
        let settings = HlodSettings {
            impostor_level: level,
            ..HlodSettings::default()
        };
        build(&grid, &sources, &settings)
    };
    for level in [1u8, 2, 3, 5, 7] {
        let built = at_level(level);
        for proxy in &built.proxies {
            let expected = usize::from(proxy.cell.level() >= level);
            assert_eq!(
                proxy.desc.impostors.len(),
                expected,
                "{level} {}",
                proxy.cell
            );
            assert_eq!(proxy.desc.triangle_count, 24 - 12 * expected as u32);
        }
    }
    // Above the top of the grid: never. The proxies are those of a world with no impostors.
    let mut none = sources.clone();
    none[0].impostor = None;
    assert_eq!(at_level(8), build(&grid, &none, &HlodSettings::default()));
    assert_eq!(at_level(200), at_level(8));
    // Level 0 has no proxies to draw impostors in.
    let zero = HlodSettings {
        impostor_level: 0,
        ..HlodSettings::default()
    };
    let err = build_hlod(&grid, WORLD, &sources, &meshes(), &NoHlodMaterials, &zero).unwrap_err();
    assert!(matches!(err, HlodError::BadSettings(_)), "{err}");
    // An impostor must be an asset.
    let mut bad = sources;
    bad[0].impostor = Some(AssetId::NONE);
    let err = build_hlod(
        &grid,
        WORLD,
        &bad,
        &meshes(),
        &NoHlodMaterials,
        &HlodSettings::default(),
    )
    .unwrap_err();
    assert!(matches!(err, HlodError::Mesh { guid: 1, .. }), "{err}");
}

#[test]
fn every_proxy_places_each_impostor_object_below_it_once() {
    let grid = GridDesc::default();
    let sources = impostor_town(&grid, 0x1A90, 300);
    let settings = HlodSettings {
        min_size_ratio: 0.0,
        ..HlodSettings::default()
    };
    let built = build(&grid, &sources, &settings);
    assert!(built.proxies.iter().any(|p| p.cell.level() == 7));
    for proxy in &built.proxies {
        let below: Vec<&HlodSource> = sources
            .iter()
            .filter(|s| is_ancestor(proxy.cell, s.cell))
            .collect();
        assert_eq!(proxy.desc.source_count as usize, below.len());
        let mut expected: Vec<(AssetId, [f64; 3])> = below
            .iter()
            .filter(|_| proxy.cell.level() >= 2)
            .filter_map(|s| {
                let p = s.position.0;
                Some((s.impostor?, [p.x, p.y, p.z]))
            })
            .collect();
        let by_place = |a: &(AssetId, [f64; 3]), b: &(AssetId, [f64; 3])| {
            a.0.cmp(&b.0).then(a.1[0].total_cmp(&b.1[0]))
        };
        expected.sort_by(by_place);
        let mut got = placed(&grid, &proxy.desc);
        got.sort_by(by_place);
        assert_eq!(got.len(), expected.len(), "{}", proxy.cell);
        // Each where its object is, to the precision of f32 from the cell centre (a
        // millimetre at 8 km).
        for (got, expected) in got.iter().zip(&expected) {
            assert_eq!(got.0, expected.0);
            assert!(
                (0..3).all(|axis| (got.1[axis] - expected.1[axis]).abs() < 0.005),
                "{} {got:?} {expected:?}",
                proxy.cell
            );
        }
        // In the descriptor's order, which its reader checks.
        assert!(proxy
            .desc
            .impostors
            .windows(2)
            .all(|w| w[0].order(&w[1]).is_le()));
        assert_eq!(HlodDesc::decode(&proxy.desc_bytes).unwrap(), proxy.desc);
        // The mesh holds no more than the objects that are not impostors here.
        let merged: u32 = below
            .iter()
            .filter(|s| proxy.cell.level() < 2 || s.impostor.is_none())
            .map(|s| if s.mesh == SPHERE { 2304 } else { 12 })
            .sum();
        assert!(proxy.stats.triangles_in <= merged, "{}", proxy.cell);
        assert_eq!(merged == 0, proxy.mesh.is_empty());
    }
}

#[test]
fn small_objects_are_left_out_as_impostors_too() {
    let grid = GridDesc::default();
    let lib = meshes();
    // Placed in a level 1 cell, so it first enters a proxy at level 2, where the floor is 4 m.
    let mut small = source(&grid, &lib, 1, BOX, at(10.0, 0.0, 10.0));
    small.cell = cell(1, 256, 256);
    small.impostor = Some(HOUSE_IMPOSTOR);
    small.scale = Vec3::new(1.5, 1.5, 1.5);
    assert!(build(
        &grid,
        std::slice::from_ref(&small),
        &HlodSettings::default()
    )
    .proxies
    .is_empty());
    small.scale = Vec3::new(2.5, 2.5, 2.5);
    let built = build(
        &grid,
        std::slice::from_ref(&small),
        &HlodSettings::default(),
    );
    assert_eq!(built.proxies.len(), 6);
    assert!(built
        .proxies
        .iter()
        .all(|p| p.mesh.is_empty() && p.desc.impostors.len() == 1));
}

#[test]
fn impostors_do_not_depend_on_the_order_of_the_sources() {
    let grid = GridDesc::default();
    let mut sources = impostor_town(&grid, 0x0D3A, 150);
    let settings = HlodSettings {
        max_triangles: 300,
        ..HlodSettings::default()
    };
    let expected = build(&grid, &sources, &settings);
    assert!(expected.proxies.iter().any(|p| p.desc.impostors.len() > 20));
    let mut rng = Rng::stream(0x5AFE, StreamId(4));
    for _ in 0..8 {
        for i in (1..sources.len()).rev() {
            sources.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
        }
        assert_eq!(build(&grid, &sources, &settings), expected);
    }
}

/// A scratch cache folder that is removed when the test ends.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-hlod-imp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn runner(&self) -> StepRunner {
        StepRunner::new(Arc::new(DerivedDataCache::open(&self.0, 1 << 30).unwrap()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ancestors(grid: &GridDesc, cell: CellId) -> BTreeSet<CellId> {
    let mut out = BTreeSet::new();
    let mut up = cell.parent();
    while let Some(cell) = up.filter(|c| grid.contains_cell(*c)) {
        out.insert(cell);
        up = cell.parent();
    }
    out
}

#[test]
fn the_cached_cook_places_the_same_impostors_and_rebuilds_only_the_chain_above_an_edit() {
    let grid = GridDesc::default();
    let lib = meshes();
    let mut sources = impostor_town(&grid, 0xC0DE, 200);
    // Houses instead of spheres, so no proxy is cut down and every edit shows in every level.
    for object in sources.iter_mut().filter(|s| s.mesh == SPHERE) {
        object.mesh = HOUSE;
        object.mesh_hash = ContentHash::of(&lib[&HOUSE]);
    }
    let scratch = Scratch::new("chain");
    let runner = scratch.runner().with_workers(4);
    let cooker = HlodCooker {
        grid: &grid,
        world: WORLD,
        meshes: &lib,
        materials: &NoHlodMaterials,
        settings: HlodSettings::default(),
        runner: &runner,
        workers: 4,
    };
    let first = cooker.cook(&sources).unwrap();
    assert_eq!(
        first.build,
        build(&grid, &sources, &HlodSettings::default())
    );
    assert_eq!(first.cached, 0);
    // A level 1 cell with a house under it is cooked twice: shown, and for its parent.
    let level_1 = first.build.proxies.iter().filter(|p| p.cell.level() == 1);
    let steps = runner.stats().cooked as usize;
    assert!(steps > first.build.proxies.len());
    assert!(steps <= first.build.proxies.len() + level_1.count());
    let again = cooker.cook(&sources).unwrap();
    assert!(again.rebuilt.is_empty());
    assert_eq!(again.cached as usize, steps);
    assert_eq!(again.build, first.build);
    assert_eq!(cooker.double_cook(&sources).unwrap(), []);

    // Give one plain box in a leaf cell an impostor: the proxies above it change, no other.
    let edited = sources
        .iter()
        .position(|s| s.impostor.is_none() && s.cell.level() == 0)
        .unwrap();
    sources[edited].impostor = Some(SPHERE_IMPOSTOR);
    let chain = ancestors(&grid, sources[edited].cell);
    let after = cooker.cook(&sources).unwrap();
    let rebuilt: BTreeSet<CellId> = after.rebuilt.iter().copied().collect();
    assert_eq!(rebuilt, chain);
    assert_eq!(
        after.build,
        build(&grid, &sources, &HlodSettings::default())
    );
    for (new, old) in after.build.proxies.iter().zip(&first.build.proxies) {
        // The level 1 proxy that is shown merges the box either way; from level 2 up the box
        // is now an impostor.
        let changed = chain.contains(&new.cell) && new.cell.level() >= 2;
        assert_eq!(new != old, changed, "{}", new.cell);
    }

    // Moving the impostor level keeps what it does not change: at level 3, the level 1
    // proxies that are shown are the same steps as before.
    let moved = HlodCooker {
        settings: HlodSettings {
            impostor_level: 3,
            ..HlodSettings::default()
        },
        ..cooker
    }
    .cook(&sources)
    .unwrap();
    assert!(moved.cached > 0);
    assert!(moved.rebuilt.iter().any(|c| c.level() == 2));
    let shown_impostors = |build: &HlodBuild, level: u8| -> usize {
        build
            .proxies
            .iter()
            .filter(|p| p.cell.level() == level)
            .map(|p| p.desc.impostors.len())
            .sum()
    };
    assert_eq!(shown_impostors(&moved.build, 2), 0);
    assert!(shown_impostors(&moved.build, 3) > 0);
    assert_eq!(
        shown_impostors(&moved.build, 3),
        shown_impostors(&after.build, 3)
    );
}

#[test]
fn an_impostor_keeps_its_place_through_every_level() {
    let grid = GridDesc::default();
    let lib = meshes();
    // Far from the origin, off the cell centres, so every level's shift is exercised.
    let mut house = source(&grid, &lib, 1, HOUSE, at(-41_234.5, 17.25, 52_001.75));
    house.impostor = Some(HOUSE_IMPOSTOR);
    let built = build(
        &grid,
        std::slice::from_ref(&house),
        &HlodSettings::default(),
    );
    let mut levels = 0;
    for proxy in built.proxies.iter().filter(|p| p.cell.level() >= 2) {
        let got = placed(&grid, &proxy.desc);
        assert_eq!(got.len(), 1);
        let p = got[0].1;
        let cell_size = grid.cell_size_m(proxy.cell.level());
        // f32 from the cell centre: a millimetre at 8 km.
        let slack = cell_size * 1.0e-7 + 1.0e-4;
        assert!((p[0] + 41_234.5).abs() <= slack, "{} {}", proxy.cell, p[0]);
        assert_eq!(p[1], 17.25);
        assert!((p[2] - 52_001.75).abs() <= slack, "{} {}", proxy.cell, p[2]);
        let _: HlodImpostor = proxy.desc.impostors[0];
        levels += 1;
    }
    assert_eq!(levels, 6);
}
