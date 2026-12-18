//! WPART-19's gates: a cook reads unchanged proxies from the cache without reading a mesh, an
//! edit to one building rebuilds only the proxies above it, and the same inputs give the same
//! bytes for any input order and worker count.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use euc_asset_db::{AssetId, ContentHash};
use euc_ddc::{DerivedDataCache, FolderShare, StepRunner};
use euc_math::{Rng, StreamId, Vec3};
use euc_world::{CellId, GridDesc};
use euc_world_cook::{
    build_hlod, HlodCook, HlodCooker, HlodError, HlodMaterialBytes, HlodMeshes, HlodSettings,
    HlodSource, NoHlodMaterials,
};

mod common;
use common::*;

/// The test meshes, counting how often the cook reads one.
struct Library {
    meshes: BTreeMap<AssetId, Vec<u8>>,
    reads: AtomicU32,
}

impl Library {
    fn new() -> Self {
        Self {
            meshes: meshes(),
            reads: AtomicU32::new(0),
        }
    }

    /// Reads since the last call.
    fn take_reads(&self) -> u32 {
        self.reads.swap(0, Ordering::Relaxed)
    }
}

impl HlodMeshes for Library {
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.meshes.cooked_mesh(mesh)
    }
}

/// A scratch folder that is removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-hlod-{name}-{}", std::process::id()));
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

fn cooker<'a>(
    grid: &'a GridDesc,
    library: &'a Library,
    runner: &'a StepRunner,
    settings: HlodSettings,
) -> HlodCooker<'a> {
    HlodCooker {
        grid,
        world: WORLD,
        meshes: library,
        materials: &NoHlodMaterials,
        settings,
        runner,
        workers: 4,
    }
}

/// A budget small enough that the simplifier runs at every level of the test towns.
fn tight() -> HlodSettings {
    HlodSettings {
        max_triangles: 400,
        ..HlodSettings::default()
    }
}

/// The cells above `cell`, up to the top of the grid.
fn ancestors(grid: &GridDesc, cell: CellId) -> BTreeSet<CellId> {
    let mut out = BTreeSet::new();
    let mut up = cell.parent();
    while let Some(cell) = up.filter(|c| grid.contains_cell(*c)) {
        out.insert(cell);
        up = cell.parent();
    }
    out
}

fn cells(cook: &HlodCook) -> BTreeSet<CellId> {
    cook.rebuilt.iter().copied().collect()
}

/// The town with a house in place of every sphere: few enough triangles that no proxy is cut
/// down at the default budget, so any change below a proxy changes its bytes.
fn low_poly(library: &Library, mut sources: Vec<HlodSource>) -> Vec<HlodSource> {
    for source in sources.iter_mut().filter(|s| s.mesh == SPHERE) {
        source.mesh = HOUSE;
        source.mesh_hash = ContentHash::of(&library.meshes[&HOUSE]);
    }
    sources
}

/// The first object of the town that is a house in a leaf cell: the building the tests edit.
fn a_building(sources: &[HlodSource]) -> usize {
    sources
        .iter()
        .position(|s| s.mesh == HOUSE && s.cell.level() == 0)
        .unwrap()
}

#[test]
fn a_second_cook_reads_every_proxy_from_the_cache_and_no_mesh() {
    let grid = GridDesc::default();
    let library = Library::new();
    let scratch = Scratch::new("second");
    let runner = scratch.runner();
    let sources = town(&grid, &library.meshes, 0xCA_C4E, 200);
    let cooker = cooker(&grid, &library, &runner, tight());
    let first = cooker.cook(&sources).unwrap();
    assert!(!first.build.proxies.is_empty());
    assert_eq!(first.cached, 0);
    assert_eq!(first.rebuilt.len(), first.build.proxies.len());
    assert!(first
        .rebuilt
        .windows(2)
        .all(|w| w[0].morton_key() < w[1].morton_key()));
    assert!(library.take_reads() > 0);
    // The cached cook is the plain cook, bit for bit.
    let plain = build_hlod(
        &grid,
        WORLD,
        &sources,
        &library.meshes,
        &NoHlodMaterials,
        &tight(),
    )
    .unwrap();
    assert_eq!(first.build, plain);

    let second = cooker.cook(&sources).unwrap();
    assert_eq!(second.build, first.build);
    assert!(second.rebuilt.is_empty());
    assert_eq!(second.cached as usize, first.build.proxies.len());
    assert_eq!(library.take_reads(), 0);
    // So is a cook from a cache opened again, as the next run of the cook would.
    let reopened = scratch.runner();
    let third = HlodCooker {
        runner: &reopened,
        ..cooker
    }
    .cook(&sources)
    .unwrap();
    assert_eq!(third.build, first.build);
    assert!(third.rebuilt.is_empty());
    assert_eq!(library.take_reads(), 0);
    // Other settings are other proxies.
    let loose = HlodCooker {
        settings: HlodSettings::default(),
        ..cooker
    }
    .cook(&sources)
    .unwrap();
    assert_eq!(loose.cached, 0);
}

#[test]
fn an_edit_to_one_building_rebuilds_only_the_proxies_above_it() {
    let grid = GridDesc::default();
    let library = Library::new();
    let scratch = Scratch::new("edit");
    let runner = scratch.runner();
    let original = low_poly(&library, town(&grid, &library.meshes, 0xED_17, 300));
    let mut sources = original.clone();
    let cooker = cooker(&grid, &library, &runner, HlodSettings::default());
    let before = cooker.cook(&sources).unwrap();
    assert!(before.build.proxies.len() > 40);
    library.take_reads();

    // Make one building taller.
    let edited = a_building(&sources);
    sources[edited].scale = Vec3::new(3.0, 9.0, 3.0);
    let chain = ancestors(&grid, sources[edited].cell);
    assert_eq!(chain.len(), 7);
    let after = cooker.cook(&sources).unwrap();
    assert_eq!(cells(&after), chain);
    assert_eq!(
        after.cached as usize,
        after.build.proxies.len() - chain.len()
    );
    // Only objects that go straight into those seven proxies had their meshes read.
    let direct = sources
        .iter()
        .filter(|s| s.cell.parent().is_some_and(|p| chain.contains(&p)))
        .count() as u32;
    let reads = library.take_reads();
    assert!(
        reads >= 1 && reads <= direct,
        "{reads} reads, {direct} objects"
    );
    // Every proxy off the chain is the bytes it was; every proxy on it changed.
    assert_eq!(after.build.proxies.len(), before.build.proxies.len());
    for (new, old) in after.build.proxies.iter().zip(&before.build.proxies) {
        assert_eq!(new.cell, old.cell);
        assert_eq!(new == old, !chain.contains(&new.cell), "{}", new.cell);
    }
    // And the result is what a cook from nothing gives.
    let plain = build_hlod(
        &grid,
        WORLD,
        &sources,
        &library.meshes,
        &NoHlodMaterials,
        &HlodSettings::default(),
    )
    .unwrap();
    assert_eq!(after.build, plain);

    // Undoing the edit is all cache hits: the old proxies are still there.
    let undone = cooker.cook(&original).unwrap();
    assert!(undone.rebuilt.is_empty());
    assert_eq!(undone.build, before.build);
    assert_eq!(library.take_reads(), 0);
}

#[test]
fn an_edit_under_a_tight_budget_stays_on_its_chain() {
    let grid = GridDesc::default();
    let library = Library::new();
    let scratch = Scratch::new("tight");
    let runner = scratch.runner();
    let mut sources = town(&grid, &library.meshes, 0x71_67, 300);
    let cooker = cooker(&grid, &library, &runner, tight());
    let before = cooker.cook(&sources).unwrap();
    assert!(before
        .build
        .proxies
        .iter()
        .any(|p| p.stats.triangles_in > 400));
    // Move one building a few metres, inside its cell.
    let edited = a_building(&sources);
    let low = sources[edited].cell.bounds(&grid).min.0;
    sources[edited].position = at(low.x + 40.0, 2.0, low.z + 90.0);
    assert_eq!(
        CellId::from_world(sources[edited].position, 0, &grid),
        sources[edited].cell
    );
    let chain = ancestors(&grid, sources[edited].cell);
    let after = cooker.cook(&sources).unwrap();
    // The proxy straight above it is rebuilt, and nothing off the chain is. (A proxy high on
    // the chain is cut down so far that it can come out the same, and the chain stops there.)
    let rebuilt = cells(&after);
    assert!(rebuilt.contains(&sources[edited].cell.parent().unwrap()));
    assert!(rebuilt.is_subset(&chain), "{rebuilt:?}");
    for (new, old) in after.build.proxies.iter().zip(&before.build.proxies) {
        assert!(new == old || chain.contains(&new.cell), "{}", new.cell);
    }
    let plain = build_hlod(
        &grid,
        WORLD,
        &sources,
        &library.meshes,
        &NoHlodMaterials,
        &tight(),
    )
    .unwrap();
    assert_eq!(after.build, plain);
}

#[test]
fn adding_and_removing_an_object_rebuilds_its_chain() {
    let grid = GridDesc::default();
    let library = Library::new();
    let scratch = Scratch::new("add");
    let runner = scratch.runner();
    let mut sources = low_poly(&library, town(&grid, &library.meshes, 0x0ADD, 150));
    let cooker = cooker(&grid, &library, &runner, HlodSettings::default());
    cooker.cook(&sources).unwrap();
    // A new house 20 km from the town: the seven proxies above it are new, and that is all.
    let mut added = source(
        &grid,
        &library.meshes,
        9_000,
        HOUSE,
        at(20_000.0, 0.0, 20_000.0),
    );
    added.scale = Vec3::new(2.0, 2.0, 2.0);
    let chain = ancestors(&grid, added.cell);
    sources.push(added);
    let with = cooker.cook(&sources).unwrap();
    assert_eq!(cells(&with), chain);
    assert!(chain.iter().all(|c| with.build.proxy(*c).is_some()));
    // Removing a building of the town rebuilds the proxies above its cell that still have
    // content, up to the top, and no other.
    let removed = sources.remove(a_building(&sources));
    let chain = ancestors(&grid, removed.cell);
    let without = cooker.cook(&sources).unwrap();
    let rebuilt = cells(&without);
    assert!(rebuilt.is_subset(&chain), "{rebuilt:?}");
    assert!(rebuilt.contains(chain.iter().max().unwrap()));
    let plain = build_hlod(
        &grid,
        WORLD,
        &sources,
        &library.meshes,
        &NoHlodMaterials,
        &HlodSettings::default(),
    )
    .unwrap();
    assert_eq!(without.build, plain);
}

#[test]
fn a_changed_mesh_rebuilds_the_proxies_above_every_object_that_uses_it() {
    let grid = GridDesc::default();
    let mut library = Library::new();
    let scratch = Scratch::new("mesh");
    let runner = scratch.runner();
    let mut sources = town(&grid, &library.meshes, 0x3E_54, 120);
    let settings = HlodSettings {
        max_triangles: 1_000_000,
        min_size_ratio: 0.0,
        ..HlodSettings::default()
    };
    let before = cooker(&grid, &library, &runner, settings)
        .cook(&sources)
        .unwrap();
    // The house is cooked again with another shape.
    let recooked = cook(&box_mesh([4.0, 12.0, 6.0], true));
    library.meshes.insert(HOUSE, recooked.clone());
    // An object that still names the old bytes is refused: proxies never mix two cooks.
    let house = sources.iter().find(|s| s.mesh == HOUSE).unwrap().clone();
    let err = cooker(&grid, &library, &runner, HlodSettings::default())
        .cook(std::slice::from_ref(&house))
        .unwrap_err();
    assert!(matches!(err, HlodError::Step { .. }), "{err}");
    let mut expected = BTreeSet::new();
    for source in sources.iter_mut().filter(|s| s.mesh == HOUSE) {
        source.mesh_hash = ContentHash::of(&recooked);
        expected.extend(ancestors(&grid, source.cell));
    }
    let after = cooker(&grid, &library, &runner, settings)
        .cook(&sources)
        .unwrap();
    assert_eq!(cells(&after), expected);
    assert!(after.cached > 0);
    assert_ne!(after.build, before.build);
}

#[test]
fn an_edit_that_leaves_a_proxy_as_it_was_stops_there() {
    let grid = GridDesc::default();
    let library = Library::new();
    let scratch = Scratch::new("stop");
    let runner = scratch.runner();
    let mut sources = town(&grid, &library.meshes, 0x57_09, 100);
    // A box too small for any proxy, beside the first building.
    let near = sources[a_building(&sources)].clone();
    let mut pebble = source(&grid, &library.meshes, 7_000, BOX, near.position);
    pebble.scale = Vec3::new(0.2, 0.2, 0.2);
    assert_eq!(pebble.cell, near.cell);
    sources.push(pebble);
    let cooker = cooker(&grid, &library, &runner, tight());
    let before = cooker.cook(&sources).unwrap();
    let parent = near.cell.parent().unwrap();
    assert!(before.build.proxy(parent).unwrap().stats.skipped_small >= 1);
    // Turn the pebble over. The proxy above it is cooked again and comes out the same bytes,
    // so nothing above that has a new input.
    let last = sources.len() - 1;
    sources[last].scale = Vec3::new(0.2, 0.3, 0.2);
    let after = cooker.cook(&sources).unwrap();
    assert_eq!(after.rebuilt, [parent]);
    assert_eq!(after.build, before.build);
}

#[test]
fn the_cached_cook_is_bit_identical_for_any_input_order_and_worker_count() {
    let grid = GridDesc::default();
    let library = Library::new();
    let mut sources = town(&grid, &library.meshes, 0x0B17, 160);
    let expected = build_hlod(
        &grid,
        WORLD,
        &sources,
        &library.meshes,
        &NoHlodMaterials,
        &tight(),
    )
    .unwrap();
    assert!(expected.proxies.iter().any(|p| p.stats.triangles_in > 400));
    let mut rng = Rng::stream(0x0D_E2, StreamId(5));
    for (round, workers) in [1usize, 2, 3, 8, 64].into_iter().enumerate() {
        for i in (1..sources.len()).rev() {
            sources.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
        }
        // A cache of its own each time, so every proxy is cooked, on `workers` threads.
        let scratch = Scratch::new(&format!("order-{round}"));
        let runner = scratch.runner().with_workers(workers);
        let cook = HlodCooker {
            workers,
            ..cooker(&grid, &library, &runner, tight())
        }
        .cook(&sources)
        .unwrap();
        assert_eq!(cook.cached, 0);
        assert_eq!(cook.build, expected, "{workers} workers");
    }
}

#[test]
fn every_proxy_step_double_cooks_to_the_same_bytes() {
    let grid = GridDesc::default();
    let library = Library::new();
    let sources = town(&grid, &library.meshes, 0xD0_0B1E, 120);
    let scratch = Scratch::new("double");
    let runner = scratch.runner().with_workers(8);
    let cooker = cooker(&grid, &library, &runner, tight());
    // The determinism job: every step, cooked twice past the cache.
    assert_eq!(cooker.double_cook(&sources).unwrap(), []);
    let steps = runner.stats().verified;
    assert!(steps >= 7, "{steps}");
    assert_eq!(runner.stats().mismatches, 0);

    // The cook's own sample at 100%: every miss is cooked twice, and every hit is cooked again
    // and compared with the cache's entry.
    let scratch = Scratch::new("sample");
    let sampled = scratch.runner().with_verify_pct(100);
    let cooker = HlodCooker {
        runner: &sampled,
        ..cooker
    };
    let first = cooker.cook(&sources).unwrap();
    assert_eq!(first.verified as usize, first.rebuilt.len());
    let second = cooker.cook(&sources).unwrap();
    assert!(second.rebuilt.is_empty());
    assert_eq!(second.verified, second.cached);
    assert_eq!(sampled.stats().mismatches, 0);
}

#[test]
fn a_shared_cache_serves_another_machine_of_the_same_kind() {
    let grid = GridDesc::default();
    let library = Library::new();
    let sources = town(&grid, &library.meshes, 0x54_A2E, 100);
    let share = Scratch::new("share");
    std::fs::create_dir_all(&share.0).unwrap();
    let machine = |name: &str, write: bool, host: &[u8]| {
        let scratch = Scratch::new(name);
        let ddc = DerivedDataCache::open(&scratch.0, 1 << 30)
            .unwrap()
            .with_shared(Arc::new(FolderShare::open(&share.0, true).unwrap()), write);
        (StepRunner::new(Arc::new(ddc)).with_host_tag(host), scratch)
    };
    let (farm, _farm_dir) = machine("share-farm", true, b"x86_64-linux aa");
    let cooked = cooker(&grid, &library, &farm, tight())
        .cook(&sources)
        .unwrap();
    library.take_reads();
    // A developer's machine of the same kind, with an empty local cache: all hits, no mesh.
    let (desk, _desk_dir) = machine("share-desk", false, b"x86_64-linux aa");
    let read = cooker(&grid, &library, &desk, tight())
        .cook(&sources)
        .unwrap();
    assert!(read.rebuilt.is_empty());
    assert_eq!(read.build, cooked.build);
    assert_eq!(library.take_reads(), 0);
    assert_eq!(
        desk.ddc().stats().shared_hits as usize,
        cooked.rebuilt.len()
    );
    // Another kind of host does not take those proxies: the step is keyed per host.
    let (other, _other_dir) = machine("share-other", false, b"aarch64-macos bb");
    let own = cooker(&grid, &library, &other, tight())
        .cook(&sources)
        .unwrap();
    assert_eq!(own.cached, 0);
    assert_eq!(own.build, cooked.build);
}

#[test]
fn a_failed_step_names_its_cell_and_caches_nothing() {
    let grid = GridDesc::default();
    let library = Library::new();
    let scratch = Scratch::new("fail");
    let runner = scratch.runner();
    let cooker = cooker(&grid, &library, &runner, tight());
    let good = source(&grid, &library.meshes, 1, HOUSE, at(10.0, 0.0, 20.0));
    let parent = good.cell.parent().unwrap();
    let mut stale = good.clone();
    stale.mesh_hash = ContentHash::of(b"an older cook");
    let err = cooker.cook(std::slice::from_ref(&stale)).unwrap_err();
    assert!(
        matches!(&err, HlodError::Step { cell, reason } if *cell == parent && reason.contains("not the bytes")),
        "{err}"
    );
    assert_eq!(runner.ddc().stats().puts, 0);
    // What the plain cook checks before any step is still checked first.
    assert_eq!(
        cooker.cook(&[good.clone(), good.clone()]).unwrap_err(),
        HlodError::DuplicateGuid(1)
    );
    let bad = HlodCooker {
        settings: HlodSettings {
            max_triangles: 0,
            ..HlodSettings::default()
        },
        ..cooker
    };
    assert!(matches!(
        bad.cook(std::slice::from_ref(&good)).unwrap_err(),
        HlodError::BadSettings(_)
    ));
    // The good object cooks, and an empty world is an empty cook.
    assert_eq!(
        cooker
            .cook(std::slice::from_ref(&good))
            .unwrap()
            .rebuilt
            .len(),
        7
    );
    assert_eq!(cooker.cook(&[]).unwrap(), HlodCook::default());
}

// --- WPART-16: the same gates with baked material atlases on ---

/// A grid of four levels: leaves of 128 m up to level 3 cells of 1 km.
fn atlas_grid() -> GridDesc {
    GridDesc::new(128.0, 4, 6, 64.0).unwrap()
}

fn with_atlas() -> HlodSettings {
    HlodSettings {
        atlas_px: 64,
        ..HlodSettings::default()
    }
}

/// Atlas houses in a few leaf cells spread over the grid: the odd ones roofed with the
/// checker, the even ones with paint alone.
fn atlas_town(
    grid: &GridDesc,
    lib: &BTreeMap<AssetId, Vec<u8>>,
    materials: &BTreeMap<AssetId, HlodMaterialBytes>,
) -> Vec<HlodSource> {
    let mut out = Vec::new();
    for (guid, (x, z)) in [
        (8.0, 8.0),
        (264.0, 8.0),
        (520.0, 264.0),
        (-248.0, -248.0),
        (1032.0, 8.0),
        (8.0, 1032.0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut house = atlas_source(grid, lib, materials, guid as u64 + 1, at(x, 0.0, z));
        if guid % 2 == 0 {
            house.materials = vec![WALL_PAINT, WALL_PAINT];
            house.material_hashes = vec![materials[&WALL_PAINT].content_hash(); 2];
        }
        out.push(house);
    }
    out
}

#[test]
fn an_edit_to_one_building_rebuilds_only_the_proxies_above_it_with_atlases_on() {
    let grid = atlas_grid();
    let (lib, materials) = (atlas_meshes(), atlas_materials());
    let scratch = Scratch::new("atlas-edit");
    let runner = scratch.runner();
    let mut sources = atlas_town(&grid, &lib, &materials);
    let cooker = HlodCooker {
        grid: &grid,
        world: WORLD,
        meshes: &lib,
        materials: &materials,
        settings: with_atlas(),
        runner: &runner,
        workers: 4,
    };
    let before = cooker.cook(&sources).unwrap();
    assert!(before.build.proxies.iter().all(|p| !p.atlas.is_empty()));
    sources[0].scale = Vec3::new(1.0, 1.5, 1.0);
    let chain = ancestors(&grid, sources[0].cell);
    assert_eq!(chain.len(), 3);
    let after = cooker.cook(&sources).unwrap();
    assert_eq!(cells(&after), chain);
    for (new, old) in after.build.proxies.iter().zip(&before.build.proxies) {
        assert_eq!(new == old, !chain.contains(&new.cell), "{}", new.cell);
    }
    let plain = build_hlod(&grid, WORLD, &sources, &lib, &materials, &with_atlas()).unwrap();
    assert_eq!(after.build, plain);
}

#[test]
fn a_changed_texture_rebuilds_the_proxies_above_every_object_that_uses_it() {
    let grid = atlas_grid();
    let lib = atlas_meshes();
    let mut materials = atlas_materials();
    let scratch = Scratch::new("atlas-texture");
    let runner = scratch.runner();
    let sources = atlas_town(&grid, &lib, &materials);
    let cook = |materials: &BTreeMap<AssetId, HlodMaterialBytes>, sources: &[HlodSource]| {
        HlodCooker {
            grid: &grid,
            world: WORLD,
            meshes: &lib,
            materials,
            settings: with_atlas(),
            runner: &runner,
            workers: 2,
        }
        .cook(sources)
        .unwrap()
    };
    let before = cook(&materials, &sources);
    // The checker is painted again: its texture's bytes, and so the roof's hash, change.
    let mut checker = checker_material();
    let (_, texture) = &mut checker.textures[0];
    let repainted = {
        let mut cooked = euc_asset_pipeline::CookedTexture::decode(texture).unwrap();
        for texel in cooked.mips[0].chunks_mut(4) {
            texel[0] = 255 - texel[0];
        }
        cooked.encode()
    };
    *texture = repainted;
    materials.insert(CHECKER_ROOF, checker);
    let mut edited = sources.clone();
    for source in &mut edited {
        for (material, hash) in source.materials.iter().zip(&mut source.material_hashes) {
            if *material == CHECKER_ROOF {
                *hash = materials[&CHECKER_ROOF].content_hash();
            }
        }
    }
    let users: Vec<&HlodSource> = edited
        .iter()
        .filter(|s| s.materials.contains(&CHECKER_ROOF))
        .collect();
    assert_eq!(users.len(), 3);
    let expected: BTreeSet<CellId> = users
        .iter()
        .flat_map(|s| ancestors(&grid, s.cell))
        .collect();
    let after = cook(&materials, &edited);
    assert_eq!(cells(&after), expected);
    for (new, old) in after.build.proxies.iter().zip(&before.build.proxies) {
        assert_eq!(
            new.atlas == old.atlas,
            !expected.contains(&new.cell),
            "{}",
            new.cell
        );
    }
    // The old hashes against the new bytes are refused, not baked.
    let stale = HlodCooker {
        grid: &grid,
        world: WORLD,
        meshes: &lib,
        materials: &materials,
        settings: HlodSettings {
            max_triangles: 1234,
            ..with_atlas()
        },
        runner: &runner,
        workers: 1,
    }
    .cook(&sources)
    .unwrap_err();
    assert!(matches!(stale, HlodError::Step { .. }), "{stale}");
}

#[test]
fn every_atlas_step_double_cooks_to_the_same_bytes() {
    let grid = atlas_grid();
    let (lib, materials) = (atlas_meshes(), atlas_materials());
    let scratch = Scratch::new("atlas-double");
    let runner = scratch.runner();
    let sources = atlas_town(&grid, &lib, &materials);
    let cooker = HlodCooker {
        grid: &grid,
        world: WORLD,
        meshes: &lib,
        materials: &materials,
        settings: with_atlas(),
        runner: &runner,
        workers: 3,
    };
    assert_eq!(cooker.double_cook(&sources).unwrap(), Vec::<CellId>::new());
    let cooked = cooker.cook(&sources).unwrap();
    assert!(cooked.build.proxies.iter().all(|p| !p.atlas.is_empty()));
    // A second cook is all cache hits, with every atlas as it was.
    let again = cooker.cook(&sources).unwrap();
    assert!(again.rebuilt.is_empty());
    assert_eq!(again.build, cooked.build);
}
