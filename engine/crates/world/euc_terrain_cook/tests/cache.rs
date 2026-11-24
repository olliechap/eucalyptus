//! TERR-23: the terrain cook through the derived-data cache. Each cell's tile, far tile and
//! foliage list is a cook step keyed by what it reads: the cached cook gives the in-memory
//! cooks' bytes, a second cook reads everything from the cache without a source tile, and an
//! edit cooks again only what its inputs reach.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, FolderShare, StepRunner};
use euc_math::{DVec3, Quat, WorldPos};
use euc_terrain::{
    FoliageCellData, FoliageInstances, FoliagePlacement, RoadProfile, SplineKind, SplinePoint,
    SplineRoad, Terrain,
};
use euc_terrain_cook::forest::{forest_document, FOREST_FLOOR, FOREST_ROAD};
use euc_terrain_cook::{
    source_tile_hash, BrushOp, BrushStroke, SourceDir, SourceLayer, SourceSet, SourceTile,
    StrokeSample, TerrainCook, TerrainCookError, TerrainCooker, TerrainDocument, TerrainEdit,
    TerrainSources, TerrainStep,
};
use euc_world::{CellId, GridDesc};

/// The forest corner cell: world (0, 0) is its minimum corner.
const X0: u32 = 512;

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, X0 + x, X0 + y, 0).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-terrain-cache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn runner_at(dir: &std::path::Path) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 32).unwrap()))
}

/// The source height nearest `(x, z)`.
fn height_at(sources: &SourceSet, x: f64, z: f64) -> f64 {
    let c = cell((x / 128.0) as u32, (z / 128.0) as u32);
    let tile = sources.tile(c).unwrap();
    let n = usize::from(tile.resolution);
    let s = (n - 1) as f64 / 128.0;
    let i = ((x - f64::from(c.x() - X0) * 128.0) * s).round() as usize;
    let j = ((z - f64::from(c.y() - X0) * 128.0) * s).round() as usize;
    f64::from(tile.heights[j.min(n - 1) * n + i.min(n - 1)])
}

/// A short road in the far corner cell (3, 0), clear of the forest's road.
fn corner_road(sources: &SourceSet, shift_z: f64) -> SplineRoad {
    let points = [(400.0, 30.0), (440.0, 40.0), (480.0, 36.0), (505.0, 50.0)]
        .iter()
        .map(|&(x, z)| {
            let z = z + shift_z;
            SplinePoint {
                pos: WorldPos(DVec3::new(x, height_at(sources, x, z), z)),
                width_m: 5.0,
                bank_rad: 0.0,
            }
        })
        .collect();
    SplineRoad {
        id: 2,
        kind: SplineKind::Path,
        points,
        profile: RoadProfile::flat(0.0),
        lanes: Vec::new(),
        surface_layer: FOREST_ROAD,
        shoulder_layer: None,
        flatten_falloff_m: 3.0,
        priority: 1,
    }
}

/// The forest at `side` cells a side with a hero tile at (2, 1), holes in (1, 2), the
/// forest's road and a second road in the corner, and the forest's foliage if `foliage`.
fn world(side: u32, foliage: bool) -> TerrainDocument {
    let forest = forest_document(side);
    let mut tiles: Vec<SourceTile> = forest
        .sources()
        .cells()
        .map(|c| forest.sources().tile(c).unwrap().clone())
        .collect();
    for tile in &mut tiles {
        if tile.cell == cell(2, 1) {
            // The same ground at four times the samples, read bilinearly.
            let coarse = tile.clone();
            let at = |i: usize, j: usize| coarse.heights[j.min(128) * 129 + i.min(128)];
            *tile = SourceTile::from_fn(tile.cell, 513, |i, j| {
                let (fi, fj) = (i as f32 / 4.0, j as f32 / 4.0);
                let (i0, j0) = (fi.floor() as usize, fj.floor() as usize);
                let (u, v) = (fi - i0 as f32, fj - j0 as f32);
                let top = at(i0, j0) * (1.0 - u) + at(i0 + 1, j0) * u;
                let bottom = at(i0, j0 + 1) * (1.0 - u) + at(i0 + 1, j0 + 1) * u;
                top * (1.0 - v) + bottom * v
            });
            tile.layers = vec![SourceLayer {
                id: FOREST_FLOOR,
                weights: vec![255; 513 * 513],
            }];
        }
        if tile.cell == cell(1, 2) {
            tile.holes = (0..128 * 128)
                .map(|q| (40..60).contains(&(q % 128)) && (30..50).contains(&(q / 128)))
                .collect();
        }
    }
    let sources = SourceSet::new(*forest.grid(), tiles).unwrap();
    let mut splines: Vec<SplineRoad> = forest.splines().cloned().collect();
    if side >= 4 {
        splines.push(corner_road(&sources, 0.0));
    }
    TerrainDocument::new(
        sources,
        forest.layers().to_vec(),
        splines,
        if foliage {
            forest.foliage().cloned()
        } else {
            None
        },
    )
    .unwrap()
}

fn stroke(op: BrushOp, samples: &[(f64, f64)], radius_m: f32, strength: f32) -> TerrainEdit {
    TerrainEdit::Stroke(BrushStroke {
        op,
        samples: samples
            .iter()
            .map(|&(x, z)| StrokeSample {
                x,
                z,
                pressure: 1.0,
            })
            .collect(),
        radius_m,
        falloff: 0.5,
        strength,
    })
}

/// Checks a cook against the in-memory cooks: tiles with the roads applied, far tiles of
/// the sources as authored, and foliage scattered on the whole cooked world.
fn assert_matches_in_memory(doc: &TerrainDocument, cook: &TerrainCook, far_levels: u8) {
    let tiles = doc.cook_all_tiles().unwrap();
    let want: Vec<(CellId, Vec<u8>)> = tiles.iter().map(|t| (t.cell(), t.encode())).collect();
    assert_eq!(cook.tiles.len(), want.len());
    for (got, want) in cook.tiles.iter().zip(&want) {
        assert!(got == want, "tile {}", want.0);
    }
    let mut far = Vec::new();
    for level in 1..=far_levels {
        far.extend(
            doc.sources()
                .cook_far(level)
                .unwrap()
                .into_iter()
                .map(|t| (t.cell(), t.encode())),
        );
    }
    assert_eq!(cook.far.len(), far.len());
    for (got, want) in cook.far.iter().zip(&far) {
        assert!(got == want, "far tile {}", want.0);
    }
    if let Some(scatter) = doc.foliage_scatter().unwrap() {
        let mut terrain = Terrain::new(*doc.grid());
        for tile in tiles {
            terrain.insert_tile(tile).unwrap();
        }
        let whole: BTreeMap<CellId, FoliageCellData> = scatter
            .cook_all(&terrain)
            .unwrap()
            .into_iter()
            .map(|d| (d.cell, d))
            .collect();
        assert_eq!(cook.foliage.len(), doc.sources().cells().count());
        for (c, bytes) in &cook.foliage {
            let got = FoliageCellData::decode(bytes).unwrap();
            let want = whole.get(c).map_or(&[][..], |d| d.instances.as_slice());
            assert!(got.instances == want, "foliage {c}");
        }
    } else {
        assert!(cook.foliage.is_empty());
    }
}

fn rebuilt(cook: &TerrainCook, kind: TerrainStep) -> BTreeSet<CellId> {
    cook.rebuilt
        .iter()
        .filter(|(k, _)| *k == kind)
        .map(|(_, c)| *c)
        .collect()
}

/// A [`TerrainSources`] that counts the tiles fetched from it.
struct Counting<'a> {
    inner: &'a dyn TerrainSources,
    fetched: AtomicUsize,
}

impl<'a> Counting<'a> {
    fn new(inner: &'a dyn TerrainSources) -> Self {
        Counting {
            inner,
            fetched: AtomicUsize::new(0),
        }
    }
}

impl TerrainSources for Counting<'_> {
    fn grid(&self) -> GridDesc {
        self.inner.grid()
    }
    fn cells(&self) -> Vec<CellId> {
        self.inner.cells()
    }
    fn tile_hash(&self, cell: CellId) -> Option<[u8; 32]> {
        self.inner.tile_hash(cell)
    }
    fn tile(&self, cell: CellId) -> Result<Cow<'_, SourceTile>, TerrainCookError> {
        self.fetched.fetch_add(1, Ordering::Relaxed);
        self.inner.tile(cell)
    }
}

fn splines(doc: &TerrainDocument) -> Vec<SplineRoad> {
    doc.splines().cloned().collect()
}

#[test]
fn the_cached_cook_equals_the_in_memory_cooks_on_any_worker_count() {
    let doc = world(4, true);
    let mut first: Option<TerrainCook> = None;
    for workers in [1, 2, 7] {
        let dir = scratch(&format!("workers-{workers}"));
        let runner = runner_at(&dir);
        let cook = doc
            .cooker(&runner)
            .unwrap()
            .with_far_levels(2)
            .with_workers(workers)
            .cook(None)
            .unwrap();
        assert_eq!(cook.cached, 0);
        match &first {
            None => {
                assert_matches_in_memory(&doc, &cook, 2);
                // 16 tiles, 4 + 1 far sources and far tiles, 16 foliage lists.
                assert_eq!(cook.rebuilt.len(), 16 + 2 * 5 + 16);
                first = Some(cook);
            }
            Some(first) => assert!(cook == *first, "{workers} workers"),
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn every_step_double_cooks_to_the_same_bytes() {
    let doc = world(3, true);
    let dir = scratch("double");
    let runner = runner_at(&dir).with_workers(3);
    let cooker = doc.cooker(&runner).unwrap().with_far_levels(1);
    assert_eq!(cooker.double_cook().unwrap(), vec![]);
    // The cook's own sample at 100%, on misses and then on hits.
    let sampled = StepRunner::new(Arc::new(
        DerivedDataCache::open(&scratch("double-sampled"), 1 << 32).unwrap(),
    ))
    .with_verify_pct(100)
    .with_workers(2);
    let cooker = doc.cooker(&sampled).unwrap().with_far_levels(1);
    for hits in [false, true] {
        let cook = cooker.cook(None).unwrap();
        let steps = cook.rebuilt.len() as u32 + cook.cached;
        assert_eq!(cook.verified, steps);
        assert_eq!(cook.cached == steps, hits);
    }
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(scratch("double-sampled"));
}

#[test]
fn a_second_cook_reads_everything_from_the_cache_and_no_source() {
    let doc = world(4, true);
    let dir = scratch("second");
    let roads = splines(&doc);
    let first = {
        let runner = runner_at(&dir);
        TerrainCooker::new(doc.sources(), &roads, doc.foliage(), &runner)
            .unwrap()
            .with_far_levels(2)
            .cook(None)
            .unwrap()
    };
    // A reopened cache, as the next run of the cook sees it.
    let runner = runner_at(&dir);
    let counting = Counting::new(doc.sources());
    let second = TerrainCooker::new(&counting, &roads, doc.foliage(), &runner)
        .unwrap()
        .with_far_levels(2)
        .cook(None)
        .unwrap();
    assert!(second.rebuilt.is_empty(), "{:?}", second.rebuilt);
    assert_eq!(second.cached, first.rebuilt.len() as u32);
    assert_eq!(counting.fetched.load(Ordering::Relaxed), 0);
    assert_eq!(
        (&second.tiles, &second.far, &second.foliage),
        (&first.tiles, &first.far, &first.foliage)
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_shared_cache_serves_a_second_machine() {
    let doc = world(3, true);
    let share = scratch("share");
    std::fs::create_dir_all(&share).unwrap();
    let machine = |name: &str, write: bool| {
        let ddc = DerivedDataCache::open(&scratch(name), 1 << 32)
            .unwrap()
            .with_shared(Arc::new(FolderShare::open(&share, true).unwrap()), write);
        StepRunner::new(Arc::new(ddc))
    };
    let farm = machine("share-farm", true);
    let cooked = doc
        .cooker(&farm)
        .unwrap()
        .with_far_levels(1)
        .cook(None)
        .unwrap();
    // A clean checkout on another machine: an empty local cache, the shared one behind it.
    let desk = machine("share-desk", false);
    let counting = Counting::new(doc.sources());
    let read = TerrainCooker::new(&counting, &splines(&doc), doc.foliage(), &desk)
        .unwrap()
        .with_far_levels(1)
        .cook(None)
        .unwrap();
    assert!(read.rebuilt.is_empty());
    assert_eq!(counting.fetched.load(Ordering::Relaxed), 0);
    assert_eq!(desk.ddc().stats().shared_hits, u64::from(read.cached));
    assert!(read.tiles == cooked.tiles && read.far == cooked.far && read.foliage == cooked.foliage);
    for dir in [share, scratch("share-farm"), scratch("share-desk")] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn source_files_on_disk_give_the_same_keys_and_bytes_as_the_document() {
    let doc = world(3, true);
    let files = scratch("dir-files");
    doc.save(&files).unwrap();
    let dir = scratch("dir-cache");
    let runner = runner_at(&dir);
    let roads = splines(&doc);
    let from_memory = doc.cooker(&runner).unwrap().cook(None).unwrap();
    let on_disk = SourceDir::open(&files, *doc.grid()).unwrap();
    assert_eq!(
        TerrainSources::cells(&on_disk),
        TerrainSources::cells(doc.sources())
    );
    for c in doc.sources().cells() {
        assert_eq!(
            on_disk.tile_hash(c),
            Some(source_tile_hash(doc.sources().tile(c).unwrap()))
        );
    }
    let from_disk = TerrainCooker::new(&on_disk, &roads, doc.foliage(), &runner)
        .unwrap()
        .cook(None)
        .unwrap();
    assert!(from_disk.rebuilt.is_empty());
    assert!(from_disk.tiles == from_memory.tiles && from_disk.foliage == from_memory.foliage);
    // Cooked from the files alone, into an empty cache: the same bytes.
    let fresh = scratch("dir-fresh");
    let runner = runner_at(&fresh);
    let cold = TerrainCooker::new(&on_disk, &roads, doc.foliage(), &runner)
        .unwrap()
        .with_workers(3)
        .cook(None)
        .unwrap();
    assert!(cold.tiles == from_memory.tiles && cold.foliage == from_memory.foliage);
    // A save stamps every meta with the stroke hash; the keys do not move with it.
    let mut edited = doc.clone();
    let tree = FoliagePlacement {
        type_index: 0,
        position: WorldPos(DVec3::new(60.0, height_at(doc.sources(), 60.0, 60.0), 60.0)),
        rotation: Quat::IDENTITY,
        scale: 1.0,
    };
    edited.apply(TerrainEdit::PlaceFoliage(vec![tree])).unwrap();
    assert!(edited.stroke_hash().is_some());
    edited.save(&files).unwrap();
    let on_disk = SourceDir::open(&files, *doc.grid()).unwrap();
    let runner = runner_at(&dir);
    let again = TerrainCooker::new(&on_disk, &roads, doc.foliage(), &runner)
        .unwrap()
        .cook(None)
        .unwrap();
    assert!(again.rebuilt.is_empty(), "{:?}", again.rebuilt);
    for d in [files, dir, fresh] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn a_stroke_in_a_corner_cooks_again_only_what_it_reaches() {
    let mut doc = world(4, true);
    let dir = scratch("stroke");
    let runner = runner_at(&dir);
    let before = doc
        .cooker(&runner)
        .unwrap()
        .with_far_levels(2)
        .cook(None)
        .unwrap();
    let receipt = doc
        .apply(stroke(
            BrushOp::Raise,
            &[(20.0, 20.0), (40.0, 30.0)],
            10.0,
            3.0,
        ))
        .unwrap();
    assert_eq!(receipt.changed_cells, vec![cell(0, 0)]);
    let after = doc
        .cooker(&runner)
        .unwrap()
        .with_far_levels(2)
        .cook(None)
        .unwrap();
    assert_matches_in_memory(&doc, &after, 2);
    // Exactly the tiles within two cells of the changed one: the tile key holds nothing
    // farther away.
    let tiles = rebuilt(&after, TerrainStep::Tile);
    let near: BTreeSet<CellId> = (0..3)
        .flat_map(|y| (0..3).map(move |x| cell(x, y)))
        .collect();
    assert_eq!(tiles, near);
    assert!(tiles.iter().all(|c| doc.stale_tiles().contains(c)));
    // The far sources over the corner: level 1 (256, 256) and the level-2 cell over it.
    let far_sources = rebuilt(&after, TerrainStep::FarSource);
    assert!(far_sources.contains(&CellId::new(1, 256, 256, 0).unwrap()));
    assert!(!far_sources.contains(&CellId::new(1, 257, 257, 0).unwrap()));
    // Foliage only where the stale document says, and not everywhere.
    let foliage = rebuilt(&after, TerrainStep::Foliage);
    assert!(!foliage.is_empty() && foliage.len() < 16);
    assert!(foliage.iter().all(|c| doc.stale_foliage().contains(c)));
    // Undoing the stroke is all hits, with the bytes from before.
    doc.undo().unwrap();
    let undone = doc
        .cooker(&runner)
        .unwrap()
        .with_far_levels(2)
        .cook(None)
        .unwrap();
    assert!(undone.rebuilt.is_empty(), "{:?}", undone.rebuilt);
    assert!(undone.tiles == before.tiles && undone.far == before.far);
    assert!(undone.foliage == before.foliage);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn moving_a_road_cooks_again_only_what_its_footprints_reach() {
    let mut doc = world(4, false);
    let dir = scratch("road");
    let runner = runner_at(&dir);
    doc.cooker(&runner).unwrap().cook(None).unwrap();
    let moved = corner_road(doc.sources(), 12.0);
    doc.apply(TerrainEdit::PlaceSpline(moved)).unwrap();
    let after = doc.cooker(&runner).unwrap().cook(None).unwrap();
    assert_matches_in_memory(&doc, &after, 0);
    let tiles = rebuilt(&after, TerrainStep::Tile);
    assert!(!tiles.is_empty() && tiles.len() < 16, "{tiles:?}");
    assert!(tiles.contains(&cell(3, 0)) && !tiles.contains(&cell(0, 3)));
    assert!(tiles.iter().all(|c| doc.stale_tiles().contains(c)));
    // Removing it gives back the ground cooked without it.
    doc.apply(TerrainEdit::RemoveSpline { id: 2 }).unwrap();
    let removed = doc.cooker(&runner).unwrap().cook(None).unwrap();
    assert_matches_in_memory(&doc, &removed, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_placement_cooks_again_only_the_foliage_near_it() {
    let mut doc = world(4, true);
    let dir = scratch("placement");
    let runner = runner_at(&dir);
    doc.cooker(&runner).unwrap().cook(None).unwrap();
    let tree = FoliagePlacement {
        type_index: 1,
        position: WorldPos(DVec3::new(
            300.0,
            height_at(doc.sources(), 300.0, 300.0),
            300.0,
        )),
        rotation: Quat::IDENTITY,
        scale: 1.5,
    };
    doc.apply(TerrainEdit::PlaceFoliage(vec![tree])).unwrap();
    let after = doc.cooker(&runner).unwrap().cook(None).unwrap();
    assert_matches_in_memory(&doc, &after, 0);
    assert!(after
        .rebuilt
        .iter()
        .all(|(k, _)| *k == TerrainStep::Foliage));
    let foliage = rebuilt(&after, TerrainStep::Foliage);
    assert!(
        foliage.contains(&cell(2, 2)) && foliage.len() < 16,
        "{foliage:?}"
    );
    assert!(foliage.iter().all(|c| doc.stale_foliage().contains(c)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_region_cook_gives_the_whole_cooks_bytes_for_its_cells() {
    let doc = world(4, true);
    let whole_dir = scratch("region-whole");
    let whole = doc
        .cooker(&runner_at(&whole_dir))
        .unwrap()
        .with_far_levels(2)
        .cook(None)
        .unwrap();
    let dir = scratch("region");
    let runner = runner_at(&dir);
    let region = [cell(1, 1), cell(3, 2)];
    let part = doc
        .cooker(&runner)
        .unwrap()
        .with_far_levels(2)
        .cook(Some(&region))
        .unwrap();
    let pick = |list: &[(CellId, Vec<u8>)]| -> Vec<(CellId, Vec<u8>)> {
        list.iter()
            .filter(|(c, _)| region.contains(c))
            .cloned()
            .collect()
    };
    assert_eq!(part.tiles, pick(&whole.tiles));
    assert_eq!(part.foliage, pick(&whole.foliage));
    assert_eq!(
        part.far, whole.far,
        "every far cell is within three of the region"
    );
    // Cells outside the grid are refused; cells with no source are left out.
    assert!(doc
        .cooker(&runner)
        .unwrap()
        .cook(Some(&[CellId::new(1, 0, 0, 0).unwrap()]))
        .is_err());
    let empty = doc
        .cooker(&runner)
        .unwrap()
        .cook(Some(&[CellId::new(0, 0, 0, 0).unwrap()]))
        .unwrap();
    assert!(empty.tiles.is_empty() && empty.foliage.is_empty() && empty.far.is_empty());
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(whole_dir);
}

#[test]
fn recook_cached_gives_what_recook_gives() {
    let mut plain = world(3, true);
    let mut cached = plain.clone();
    let dir = scratch("recook");
    let runner = runner_at(&dir);
    let (mut t1, mut f1) = (Terrain::new(*plain.grid()), FoliageInstances::default());
    let (mut t2, mut f2) = (Terrain::new(*plain.grid()), FoliageInstances::default());
    plain.recook(&mut t1, &mut f1).unwrap();
    let first = cached.recook_cached(&runner, &mut t2, &mut f2).unwrap();
    assert_eq!(first.cached, 0);
    let edits = [
        stroke(BrushOp::Lower, &[(150.0, 200.0)], 12.0, 2.0),
        stroke(BrushOp::Hole { cut: true }, &[(300.0, 60.0)], 3.0, 1.0),
        TerrainEdit::EraseFoliage(euc_terrain_cook::ScatterExclusion {
            min: [200.0, 200.0],
            max: [240.0, 230.0],
        }),
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        plain.apply(edit.clone()).unwrap();
        cached.apply(edit).unwrap();
        plain.recook(&mut t1, &mut f1).unwrap();
        let cook = cached.recook_cached(&runner, &mut t2, &mut f2).unwrap();
        assert!(cached.stale_tiles().is_empty() && cached.stale_foliage().is_empty());
        // In a 3×3 world a stroke reaches every tile; an erase reaches foliage only.
        if index == 2 {
            assert!(cook.rebuilt.iter().all(|(k, _)| *k == TerrainStep::Foliage));
            assert!(cook.cached > 0);
        }
        for c in plain.sources().cells() {
            assert_eq!(t1.tile(c).unwrap().encode(), t2.tile(c).unwrap().encode());
            assert_eq!(f1.cell(c), f2.cell(c));
        }
    }
    // Nothing stale: nothing to cook.
    assert_eq!(
        cached.recook_cached(&runner, &mut t2, &mut f2).unwrap(),
        TerrainCook::default()
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A source whose tile changed after its hash was taken.
struct Changed<'a>(&'a SourceSet);

impl TerrainSources for Changed<'_> {
    fn grid(&self) -> GridDesc {
        *self.0.grid()
    }
    fn cells(&self) -> Vec<CellId> {
        self.0.cells().collect()
    }
    fn tile_hash(&self, cell: CellId) -> Option<[u8; 32]> {
        self.0.tile(cell).map(source_tile_hash)
    }
    fn tile(&self, cell: CellId) -> Result<Cow<'_, SourceTile>, TerrainCookError> {
        let mut tile = self.0.tile(cell).unwrap().clone();
        tile.heights[100] += 1.0;
        Ok(Cow::Owned(tile))
    }
}

#[test]
fn a_source_that_changed_under_its_hash_fails_its_step_and_caches_nothing() {
    let grid = GridDesc::default();
    let tile = SourceTile::from_fn(cell(0, 0), 129, |i, j| (i + j) as f32 * 0.1);
    let set = SourceSet::new(grid, vec![tile]).unwrap();
    let dir = scratch("changed");
    let runner = runner_at(&dir);
    let changed = Changed(&set);
    let err = TerrainCooker::new(&changed, &[], None, &runner)
        .unwrap()
        .cook(None)
        .unwrap_err();
    assert!(
        matches!(&err, TerrainCookError::Step { cell: c, reason } if *c == cell(0, 0) && reason.contains("changed")),
        "{err}"
    );
    assert_eq!(runner.ddc().stats().puts, 0);
    // The honest source cooks.
    let cook = TerrainCooker::new(&set, &[], None, &runner)
        .unwrap()
        .cook(None)
        .unwrap();
    assert_eq!(cook.tiles[0].1, set.cook(cell(0, 0)).unwrap().encode());
    // Far levels past the grid's top are refused.
    assert!(TerrainCooker::new(&set, &[], None, &runner)
        .unwrap()
        .with_far_levels(8)
        .cook(None)
        .is_err());
    let _ = std::fs::remove_dir_all(dir);
}
