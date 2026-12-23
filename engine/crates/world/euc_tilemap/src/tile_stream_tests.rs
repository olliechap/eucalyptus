//! TILE-05: streaming a chunked map around views, drawing and reading what is resident, and a
//! walk whose collision is the same whatever the load timing.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_io::{CategoryUsage, IoPriority, ResidencyManager, StreamCategory};
use euc_math::{Rng, StreamId, Vec2};
use euc_memory::PressureLevel;
use euc_reflect::settings::SettingValue;

use crate::chunked_tests::{options, test_map};
use crate::{
    write_chunked, CellClass, CellClasses, CellGrid, CellRead, ChunkKey, ChunkSource, ChunkedMap,
    ChunkedMapOpen, CollisionWorld, DrawPass, IoChunkReads, LayerRef, MemoryChunkSource, Moved,
    PixelRect, StreamMargins, StreamedRegions, StreamedTileMap, TileLayer, TileMapAsset,
    ValueLayer, ANIMATE, EMPTY_TILE, STREAM_BUDGET_MB, STREAM_MAX_REQUESTS,
};

pub(crate) const MARGINS: StreamMargins = StreamMargins {
    load_px: 32,
    unload_px: 256,
};

pub(crate) fn streamed(
    asset: &TileMapAsset,
    chunk: u16,
    margins: StreamMargins,
) -> (StreamedTileMap, Vec<u8>) {
    let bytes = write_chunked(asset, &options(chunk)).unwrap();
    let map = StreamedTileMap::new(ChunkedMap::decode(&bytes).unwrap(), margins).unwrap();
    (map, bytes)
}

/// The whole map in pixels, with room for the detail layer's offset.
pub(crate) fn everything(asset: &TileMapAsset) -> PixelRect {
    PixelRect::new(
        -64,
        -64,
        asset.width * asset.tile_width + 128,
        asset.height * asset.tile_height + 128,
    )
}

/// Updates until no read is in flight and nothing in the views is missing.
pub(crate) fn settle(
    map: &mut StreamedTileMap,
    views: &[PixelRect],
    origin: (i32, i32),
    source: &mut dyn ChunkSource,
) {
    for _ in 0..10_000 {
        map.update(views, origin, source);
        let stats = map.stats();
        if stats.in_flight == 0 && stats.visible_missing == 0 {
            return;
        }
    }
    panic!("the map never settled: {:?}", map.stats());
}

/// Every key of a map with its file range.
fn keys(map: &ChunkedMap) -> BTreeMap<u64, ChunkKey> {
    let mut out = BTreeMap::new();
    for layer in map.streamed() {
        for cy in 0..layer.chunks.1 {
            for cx in 0..layer.chunks.0 {
                let key = ChunkKey {
                    layer: layer.layer,
                    chunk: (cx, cy),
                };
                let (offset, len) = map.chunk_range(key).unwrap();
                if len > 0 {
                    out.insert(offset, key);
                }
            }
        }
    }
    out
}

#[test]
fn streamed_draw_equals_the_whole_map_when_resident() {
    let asset = test_map(75, 50, 11);
    for chunk in [16, 32] {
        let (mut map, bytes) = streamed(&asset, chunk, MARGINS);
        let mut source = MemoryChunkSource::new(bytes);
        assert!(map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Int(256)));
        settle(&mut map, &[everything(&asset)], (0, 0), &mut source);
        assert!(map.stats().resident_chunks > 0);
        let mut rng = Rng::stream(u64::from(chunk), StreamId::from_name("streamed_draw"));
        for _ in 0..200 {
            let view = PixelRect::new(
                rng.range_u32(0..1400) as i32 - 200,
                rng.range_u32(0..1000) as i32 - 200,
                rng.range_u32(0..640),
                rng.range_u32(0..480),
            );
            let origin = (0, 0);
            let tick = u64::from(rng.range_u32(0..40));
            let flag = [None, Some(1), Some(2)][rng.range_u32(0..3) as usize];
            for pass in [DrawPass::Below, DrawPass::Above] {
                let whole = asset
                    .map
                    .visible_sets(&asset.tilesets, view, origin, tick, pass, flag);
                let part = map.visible_sets(&asset.tilesets, view, origin, tick, pass, flag);
                assert_eq!(part, whole, "{view:?} {pass:?} {flag:?} tick {tick}");
            }
        }
        // Reads match the whole map too.
        for (col, row) in [(0, 0), (45, 20), (74, 49), (75, 0), (-1, 3)] {
            let want = asset.map.layers[2]
                .tiles
                .get(col, row)
                .map_or(CellRead::Outside, CellRead::Cell);
            assert_eq!(map.tile(2, col, row), want);
            let want = asset.values[0]
                .get(col, row)
                .map_or(CellRead::Outside, CellRead::Cell);
            assert_eq!(map.value(0, col, row), want);
        }
        assert_eq!(map.tile(1, 0, 0), CellRead::Cell(1), "a resident layer");
        assert_eq!(map.tile(9, 0, 0), CellRead::Outside);
        let set = &asset.tilesets[0];
        for key in [(0, 0), (2, 1), (4, 3), (-1, 0)] {
            let whole = whole_cells(&asset.values[0], key, (16, 16), 9);
            assert_eq!(map.value_cells(0, key, (16, 16), 9), Some(whole));
            let from_layer = CellGrid::from_layer(&asset.map.layers[2].tiles, set, |f| f as u8);
            let mut want = CellGrid::filled(16, 16, 9);
            for r in 0..16 {
                for c in 0..16 {
                    if let Some(v) = from_layer.get(key.0 * 16 + c, key.1 * 16 + r) {
                        want.set(c, r, v);
                    }
                }
            }
            assert_eq!(
                map.tile_cells(2, set, key, (16, 16), 9, |f| f as u8),
                Some(want)
            );
        }
    }
    // Animation off draws the first frame, as the whole map does.
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let mut source = MemoryChunkSource::new(bytes);
    settle(&mut map, &[everything(&asset)], (0, 0), &mut source);
    let mut still = asset.clone();
    assert!(still.map.apply_setting(ANIMATE, &SettingValue::Bool(false)));
    assert!(map.apply_setting(ANIMATE, &SettingValue::Bool(false)));
    let view = PixelRect::new(0, 0, 1200, 800);
    assert_eq!(
        map.visible_sets(&asset.tilesets, view, (0, 0), 7, DrawPass::Below, None),
        still
            .map
            .visible_sets(&asset.tilesets, view, (0, 0), 7, DrawPass::Below, None)
    );
}

/// What the collision cells of region `key` are, from the whole layer.
pub(crate) fn whole_cells(
    layer: &ValueLayer,
    key: (i32, i32),
    chunk: (u32, u32),
    outside: u8,
) -> CellGrid {
    let mut grid = CellGrid::filled(chunk.0, chunk.1, outside);
    for r in 0..chunk.1 as i32 {
        for c in 0..chunk.0 as i32 {
            let cell = (key.0 * chunk.0 as i32 + c, key.1 * chunk.1 as i32 + r);
            if let Some(v) = layer.get(cell.0, cell.1) {
                grid.set(c, r, v);
            }
        }
    }
    grid
}

#[test]
fn missing_chunks_draw_nothing_and_read_not_resident() {
    let asset = test_map(75, 50, 12);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    // Nothing read: the streamed layers draw nothing and the rest draws as it is.
    let mut bare = asset.clone();
    for i in [2, 3] {
        let tiles = &mut bare.map.layers[i].tiles;
        *tiles = TileLayer::filled(tiles.width, tiles.height, EMPTY_TILE);
    }
    let view = PixelRect::new(-20, -20, 1300, 900);
    for pass in [DrawPass::Below, DrawPass::Above] {
        assert_eq!(
            map.visible_sets(&asset.tilesets, view, (0, 0), 3, pass, Some(1)),
            bare.map
                .visible_sets(&asset.tilesets, view, (0, 0), 3, pass, Some(1))
        );
    }
    assert_eq!(map.tile(2, 50, 45), CellRead::NotResident);
    assert_eq!(map.tile(2, 75, 0), CellRead::Outside);
    assert_eq!(map.tile(2, 0, -1), CellRead::Outside);
    assert_eq!(map.value(0, 3, 3), CellRead::NotResident);
    assert_eq!(map.value(1, 3, 3), CellRead::Outside);
    assert_eq!(map.value_cells(0, (0, 0), (16, 16), 9), None);
    // A region wholly off the layer needs no chunk.
    assert_eq!(
        map.value_cells(0, (-3, 0), (16, 16), 9),
        Some(CellGrid::filled(16, 16, 9))
    );
    assert!(!map.ready(PixelRect::new(0, 0, 16, 16), (0, 0)));
    // One view's chunks in: the hole's empty chunks without a read, the rest by reads.
    let mut source = MemoryChunkSource::new(bytes);
    let small = PixelRect::new(0, 0, 300, 300);
    settle(&mut map, &[small], (0, 0), &mut source);
    let hole = ChunkKey {
        layer: LayerRef::Tile(2),
        chunk: (0, 0),
    };
    assert!(map.is_resident(hole));
    assert!(source
        .requested()
        .iter()
        .all(|&(offset, _, _)| keys(map.map()).contains_key(&offset)));
    assert_eq!(map.tile(2, 0, 0), CellRead::Cell(EMPTY_TILE));
    assert_eq!(
        map.tile(2, 17, 10),
        CellRead::Cell(asset.map.layers[2].tiles.get(17, 10).unwrap())
    );
    assert_eq!(map.tile(2, 74, 49), CellRead::NotResident);
    assert!(map.ready(small, (0, 0)));
    assert!(!map.ready(PixelRect::new(0, 0, 1200, 800), (0, 0)));
    // Drawing a wider view shows the resident part only: every draw is in a resident chunk.
    let draws = map.visible_sets(&asset.tilesets, view, (0, 0), 0, DrawPass::Below, None);
    let whole = asset
        .map
        .visible_sets(&asset.tilesets, view, (0, 0), 0, DrawPass::Below, None);
    assert!(draws.len() < whole.len());
    assert!(draws.iter().all(|d| whole.contains(d)));
}

/// The squared doubled-pixel distance from a chunk's centre to a view's centre, computed here
/// from the map's geometry.
fn distance(asset: &TileMapAsset, key: ChunkKey, chunk: u32, view: PixelRect) -> i128 {
    let offset = match key.layer {
        LayerRef::Tile(i) => asset.map.layers[usize::from(i)].offset,
        LayerRef::Value(i) => asset.values[usize::from(i)].offset,
    };
    let (w, h) = (asset.width, asset.height);
    let cw = chunk.min(w - key.chunk.0 * chunk);
    let ch = chunk.min(h - key.chunk.1 * chunk);
    let x0 = i128::from(offset.0) + i128::from(key.chunk.0 * chunk * 16);
    let y0 = i128::from(offset.1) + i128::from(key.chunk.1 * chunk * 16);
    let cx = 2 * x0 + i128::from(cw * 16);
    let cy = 2 * y0 + i128::from(ch * 16);
    let vx = 2 * i128::from(view.x) + i128::from(view.w);
    let vy = 2 * i128::from(view.y) + i128::from(view.h);
    (cx - vx).pow(2) + (cy - vy).pow(2)
}

#[test]
fn loads_go_nearest_first_within_max_requests() {
    let asset = test_map(200, 200, 13);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let all = keys(map.map());
    let mut source = MemoryChunkSource::new(bytes).with_delays(5, 3);
    assert!(map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Int(4)));
    // Inside one chunk of 256 px, its margin reaching the chunks around it.
    let view = PixelRect::new(1546, 1546, 230, 230);
    map.update(&[view], (0, 0), &mut source);
    let first: Vec<_> = source.requested().to_vec();
    assert_eq!(first.len(), 4);
    let mut previous = None;
    for &(offset, _, _) in &first {
        let key = all[&offset];
        let d = (distance(&asset, key, 16, view), key);
        assert!(
            previous.is_none_or(|p| p < d),
            "{p:?} then {d:?}",
            p = previous
        );
        previous = Some(d);
    }
    // The three chunks under the view (one a layer) are urgent and nearest.
    let urgent: Vec<bool> = first.iter().map(|r| r.2).collect();
    assert_eq!(urgent, [true, true, true, false]);
    // Every chunk asked for overall comes in distance order within its update, at most four in
    // flight, and the far ones are not urgent.
    let mut asked = first.len();
    let mut any_not_urgent = false;
    for _ in 0..500 {
        map.update(&[view], (0, 0), &mut source);
        assert!(map.stats().in_flight <= 4);
        assert!(source.pending() <= 4);
        any_not_urgent |= source.requested()[asked..].iter().any(|r| !r.2);
        asked = source.requested().len();
    }
    assert!(any_not_urgent);
    assert_eq!(map.stats().visible_missing, 0);
    assert_eq!(map.stats().in_flight, 0);
    // Each chunk was asked for once.
    let mut offsets: Vec<u64> = source.requested().iter().map(|r| r.0).collect();
    offsets.sort();
    offsets.dedup();
    assert_eq!(offsets.len(), source.requested().len());
}

#[test]
fn chunks_past_the_unload_margin_drop_and_their_reads_cancel() {
    let asset = test_map(200, 200, 14);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let mut source = MemoryChunkSource::new(bytes).with_delays(9, 6);
    let here = PixelRect::new(0, 0, 320, 240);
    settle(&mut map, &[here], (0, 0), &mut source);
    let before: Vec<ChunkKey> = keys(map.map())
        .values()
        .copied()
        .filter(|&k| map.is_resident(k))
        .collect();
    assert!(!before.is_empty());
    // A little move inside the unload margin drops nothing.
    let nudged = PixelRect::new(100, 0, 320, 240);
    let changes = map.update(&[nudged], (0, 0), &mut source).clone();
    assert!(changes.dropped.is_empty(), "{changes:?}");
    // Far away: everything goes, in key order, and the reads in flight are cancelled.
    let there = PixelRect::new(2600, 2600, 320, 240);
    map.update(&[there], (0, 0), &mut source);
    assert!(map.stats().in_flight > 0);
    let changes = map.update(&[nudged], (0, 0), &mut source).clone();
    let mut sorted = changes.dropped.clone();
    sorted.sort();
    assert_eq!(changes.dropped, sorted);
    assert!(source.cancelled() > 0, "the far reads were cancelled");
    for _ in 0..3 {
        let changes = map.update(&[there], (0, 0), &mut source).clone();
        for key in &before {
            assert!(!changes.loaded.contains(key));
        }
    }
    for key in &before {
        assert!(!map.is_resident(*key), "{key:?}");
    }
    // An unload margin below the load margin is refused.
    let decoded = map.map().clone();
    assert!(StreamedTileMap::new(
        decoded,
        StreamMargins {
            load_px: 10,
            unload_px: 9
        }
    )
    .is_err());
}

#[test]
fn the_budget_evicts_the_farthest_unwanted_chunk_and_never_a_wanted_one() {
    let asset = test_map(512, 512, 15);
    let margins = StreamMargins {
        load_px: 0,
        unload_px: 1 << 20,
    };
    let (mut map, bytes) = streamed(&asset, 32, margins);
    let mut source = MemoryChunkSource::new(bytes);
    assert!(map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Int(256)));
    let all = PixelRect::new(0, 0, 512 * 16, 512 * 16);
    settle(&mut map, &[all], (0, 0), &mut source);
    let full = map.stats();
    assert!(full.resident_bytes > 1 << 20, "{full:?}");
    assert!(!full.over_budget);
    // A 1 MB budget and a small view: the farthest chunks outside it go first.
    assert!(map.apply_setting(STREAM_BUDGET_MB, &SettingValue::Int(1)));
    let view = PixelRect::new(100, 100, 640, 480);
    let changes = map.update(&[view], (0, 0), &mut source).clone();
    let stats = map.stats();
    assert!(stats.resident_bytes <= 1 << 20, "{stats:?}");
    assert!(!stats.over_budget);
    assert!(!changes.dropped.is_empty());
    let kept: Vec<ChunkKey> = keys(map.map())
        .values()
        .copied()
        .filter(|&k| map.is_resident(k))
        .collect();
    let nearest_dropped = changes
        .dropped
        .iter()
        .map(|&k| distance(&asset, k, 32, view))
        .min()
        .unwrap();
    for &key in &kept {
        assert!(
            distance(&asset, key, 32, view) <= nearest_dropped,
            "{key:?}"
        );
    }
    assert!(map.ready(view, (0, 0)), "no wanted chunk was dropped");
    // Views wanting more than the budget keep every chunk and say so.
    map.update(&[all], (0, 0), &mut source);
    settle(&mut map, &[all], (0, 0), &mut source);
    let stats = map.stats();
    assert!(stats.over_budget, "{stats:?}");
    assert_eq!(stats.resident_bytes, full.resident_bytes);
    assert!(map.ready(all, (0, 0)));
}

#[test]
fn failed_reads_are_reported_and_retried_after_leaving() {
    let asset = test_map(200, 200, 16);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let key = ChunkKey {
        layer: LayerRef::Tile(2),
        chunk: (5, 5),
    };
    let (offset, len) = map.map().chunk_range(key).unwrap();
    assert!(len > 0);
    let mut source = MemoryChunkSource::new(bytes);
    source.fail_at(offset);
    let view = PixelRect::new(5 * 256, 5 * 256, 256, 256);
    let mut failures = Vec::new();
    for _ in 0..20 {
        failures.extend(map.update(&[view], (0, 0), &mut source).failed.clone());
    }
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(failures[0].0, key);
    assert!(failures[0].1.contains("failed"), "{}", failures[0].1);
    let asked = |s: &MemoryChunkSource| s.requested().iter().filter(|r| r.0 == offset).count();
    assert_eq!(asked(&source), 1, "not asked again while it stays near");
    assert_eq!(map.stats().failed, 1);
    assert_eq!(map.stats().visible_missing, 1);
    assert!(!map.ready(view, (0, 0)));
    // It leaves the load areas, and comes back to be read again.
    source.heal(offset);
    map.update(&[PixelRect::new(0, 2800, 64, 64)], (0, 0), &mut source);
    assert_eq!(map.stats().failed, 0);
    settle(&mut map, &[view], (0, 0), &mut source);
    assert_eq!(asked(&source), 2);
    assert!(map.is_resident(key));
    assert!(map.ready(view, (0, 0)));
    // A read of the wrong length is a failure too.
    let (mut map, _) = streamed(&asset, 16, MARGINS);
    let mut short = MemoryChunkSource::new(vec![0u8; 64]);
    let mut failed = 0;
    for _ in 0..3 {
        failed += map.update(&[view], (0, 0), &mut short).failed.len();
    }
    assert!(failed > 0);
}

#[test]
fn ready_holds_until_every_chunk_under_the_area_is_resident() {
    let asset = test_map(200, 200, 17);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let mut source = MemoryChunkSource::new(bytes).with_delays(17, 5);
    let area = PixelRect::new(600, 600, 700, 500);
    let mut updates = 0;
    while !map.ready(area, (0, 0)) {
        // Until it is ready, some chunk a region there needs is missing.
        let missing = (2..5).flat_map(|y| (2..5).map(move |x| (x, y))).any(|key| {
            map.value_cells(0, key, (16, 16), 1).is_none()
                || map
                    .tile_cells(2, &asset.tilesets[0], key, (16, 16), 1, |f| f as u8)
                    .is_none()
        });
        assert!(missing || updates == 0 || !map.ready(area, (0, 0)));
        map.update(&[area], (0, 0), &mut source);
        updates += 1;
        assert!(updates < 1000);
    }
    assert!(updates > 1, "the delays held it");
    // Ready: every region under the area reads, as from the whole map.
    for y in 3..5 {
        for x in 3..5 {
            assert_eq!(
                map.value_cells(0, (x, y), (16, 16), 1),
                Some(whole_cells(&asset.values[0], (x, y), (16, 16), 1))
            );
        }
    }
}

#[test]
fn streamed_settings_apply() {
    let asset = test_map(40, 40, 18);
    let (mut map, _) = streamed(&asset, 16, MARGINS);
    assert_eq!(map.stats().budget_bytes, 32 << 20);
    assert!(map.apply_setting(STREAM_BUDGET_MB, &SettingValue::Int(64)));
    assert_eq!(map.stats().budget_bytes, 64 << 20);
    assert!(!map.apply_setting(STREAM_BUDGET_MB, &SettingValue::Int(0)));
    assert!(!map.apply_setting(STREAM_BUDGET_MB, &SettingValue::Int(4097)));
    assert!(!map.apply_setting(STREAM_BUDGET_MB, &SettingValue::Float(2.0)));
    assert!(map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Int(1)));
    assert!(map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Int(256)));
    assert!(!map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Int(257)));
    assert!(!map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Bool(true)));
    assert!(map.apply_setting(ANIMATE, &SettingValue::Bool(false)));
    assert!(!map.map().asset().map.animate);
    assert!(!map.apply_setting("tile.other", &SettingValue::Int(1)));
    assert_eq!(map.stats().budget_bytes, 64 << 20);
    // One read at a time.
    assert!(map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Int(1)));
    let mut source = MemoryChunkSource::new(vec![0u8; 0]).with_delays(1, 10);
    map.update(&[PixelRect::new(0, 0, 640, 640)], (0, 0), &mut source);
    assert_eq!(map.stats().in_flight, 1);
}

#[test]
fn io_chunk_reads_read_ranges_through_euc_io() {
    use euc_io::{DirMount, Io, IoConfig, MemoryMount, Vfs};

    let asset = test_map(75, 50, 19);
    let bytes = write_chunked(&asset, &options(16)).unwrap();
    let decoded = ChunkedMap::decode(&bytes).unwrap();
    let dir = std::env::temp_dir().join(format!("euc_tilemap-chunks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(dir.join("maps/world.tilechunks"), &bytes).unwrap();
    let memory = Arc::new(MemoryMount::new("mem"));
    memory.insert("maps/world.tilechunks", bytes.clone());
    let path = "maps/world.tilechunks";
    for on_disk in [false, true] {
        for threads in [0, 2] {
            let vfs = Arc::new(Vfs::new());
            if on_disk {
                vfs.mount(Box::new(DirMount::new(&dir)), 0);
            } else {
                vfs.mount(Box::new(Arc::clone(&memory)), 0);
            }
            let residency = Arc::new(ResidencyManager::new([1 << 24; 7]));
            let config = IoConfig {
                threads: threads.max(1),
                ..IoConfig::default()
            };
            let io = if threads == 0 {
                Io::inline(vfs, residency, config)
            } else {
                Io::new(vfs, residency, config)
            };
            assert_eq!(ChunkedMap::open(&io, path).unwrap(), decoded);
            let mut open = ChunkedMapOpen::start(&io, path);
            let opened = loop {
                if let Some(result) = open.poll(&io) {
                    break result.unwrap();
                }
                std::thread::yield_now();
            };
            assert_eq!(opened, decoded);
            assert!(ChunkedMap::open(&io, "maps/none.tilechunks").is_err());

            let mut map = StreamedTileMap::new(opened, MARGINS).unwrap();
            let mut reads = IoChunkReads::new(path);
            let view = everything(&asset);
            let mut rounds = 0;
            loop {
                map.update(&[view], (0, 0), &mut reads.with(&io));
                let stats = map.stats();
                assert_eq!(stats.failed, 0);
                if stats.in_flight == 0 && stats.visible_missing == 0 {
                    break;
                }
                rounds += 1;
                assert!(rounds < 1_000_000, "{stats:?}");
                std::thread::yield_now();
            }
            assert_eq!(reads.in_flight(), 0);
            for pass in [DrawPass::Below, DrawPass::Above] {
                assert_eq!(
                    map.visible_sets(&asset.tilesets, view, (0, 0), 5, pass, Some(1)),
                    asset
                        .map
                        .visible_sets(&asset.tilesets, view, (0, 0), 5, pass, Some(1))
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 256 x 256 map of 16 px cells whose value layer has walls in a pattern, cut in chunks of
/// 16 cells and streamed.
pub(crate) fn walk_map() -> TileMapAsset {
    let (w, h) = (256u32, 256u32);
    let mut asset = TileMapAsset::new(16, 16, w, h);
    asset.values.push(ValueLayer {
        name: "walls".into(),
        width: w,
        height: h,
        cell_width: 16,
        cell_height: 16,
        offset: (0, 0),
        values: (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                u8::from((x % 23 == 0 && y % 17 > 8) || (y % 29 == 0 && x % 19 > 9))
            })
            .collect(),
        hidden: false,
        properties: BTreeMap::new(),
    });
    asset
}

pub(crate) const TICKS: u32 = 600;
const SPEED: f32 = 0.3;
const LOAD_M: f32 = 12.0;
const REGION: f32 = 16.0;

fn walk_world() -> (CollisionWorld, StreamedRegions) {
    let mut classes = CellClasses::new();
    classes.set(0, CellClass::OPEN);
    let world = CollisionWorld::new(classes, 1.0, (16, 16), 1);
    let regions = StreamedRegions::new(&world, LOAD_M, LOAD_M + 8.0).unwrap();
    (world, regions)
}

fn step(tick: u32, rng: &mut Rng, heading: &mut Vec2) -> Vec2 {
    if tick.is_multiple_of(40) {
        let a = rng.f32() * std::f32::consts::TAU;
        *heading = Vec2::new(euc_math::det::cos(a), euc_math::det::sin(a));
    }
    *heading * SPEED
}

/// The pixels a tick can read: every region within the load radius plus the tick's move,
/// snapped out to whole regions.
fn hold_area(pos: Vec2) -> PixelRect {
    let reach = LOAD_M + SPEED;
    let lo = |v: f32| ((v - reach) / REGION).floor() as i32 * REGION as i32;
    let hi = |v: f32| ((v + reach) / REGION).floor() as i32 * REGION as i32 + REGION as i32;
    let (x0, y0, x1, y1) = (lo(pos.x), lo(pos.y), hi(pos.x), hi(pos.y));
    PixelRect::new(
        x0 * 16,
        y0 * 16,
        ((x1 - x0) * 16) as u32,
        ((y1 - y0) * 16) as u32,
    )
}

/// The final world's cells by loaded region.
pub(crate) type Cells = Vec<((i32, i32), Vec<u8>)>;
/// Every tick's move, and the final world's cells.
pub(crate) type Walk = (Vec<Moved>, Cells);

fn final_cells(world: &CollisionWorld, regions: &StreamedRegions) -> Cells {
    regions
        .grid()
        .loaded()
        .map(|key| {
            assert!(world.has_chunk(key));
            let cells = (0..16)
                .flat_map(|r| (0..16).map(move |c| (key.0 * 16 + c, key.1 * 16 + r)))
                .map(|cell| world.value(cell))
                .collect();
            (key, cells)
        })
        .collect()
}

/// A wall value written to a cell before a tick: the tick, the cell and the value (TILE-17).
pub(crate) type WalkEdit = (u32, (i32, i32), u8);

/// The walk under the hold rule, reading chunks from `source`, with `edits` made to the map
/// and to the regions already laid out.
pub(crate) fn walk_streamed(
    bytes: &[u8],
    source: &mut MemoryChunkSource,
    edits: &[WalkEdit],
) -> Walk {
    let mut map = StreamedTileMap::new(
        ChunkedMap::decode(bytes).unwrap(),
        StreamMargins {
            load_px: 64,
            unload_px: 384,
        },
    )
    .unwrap();
    let (mut world, mut regions) = walk_world();
    let mut rng = Rng::stream(5, StreamId::from_name("walk"));
    let mut heading = Vec2::ZERO;
    let mut pos = Vec2::new(100.5, 100.5);
    let mut moves = Vec::new();
    let mut tick = 0;
    let mut frames = 0;
    let mut held = 0;
    while tick < TICKS {
        frames += 1;
        assert!(frames < 50 * TICKS, "the walk never finished");
        let area = hold_area(pos);
        let camera = PixelRect::new(
            (pos.x * 16.0) as i32 - 160,
            (pos.y * 16.0) as i32 - 90,
            320,
            180,
        );
        map.update(&[area, camera], (0, 0), source);
        if !map.ready(area, (0, 0)) {
            held += 1;
            continue;
        }
        for &(_, cell, value) in edits.iter().filter(|e| e.0 == tick) {
            map.set_value(0, cell.0, cell.1, value).unwrap();
            world.set_cell(cell, value);
        }
        regions.update(
            &mut world,
            pos,
            |load| {
                let cells = map
                    .value_cells(0, load.key(), load.world().chunk_cells(), 1)
                    .expect("the tick was held until its chunks were in");
                load.set_cells(cells).unwrap();
            },
            |_| {},
        );
        let moved = world.move_circle(pos, 0.3, step(tick, &mut rng, &mut heading));
        pos = moved.pos;
        moves.push(moved);
        tick += 1;
    }
    assert!(held > 0 || source.pending() == 0);
    (moves, final_cells(&world, &regions))
}

/// The same walk fed from the whole map, with nothing to wait for.
pub(crate) fn walk_whole(asset: &TileMapAsset, edits: &[WalkEdit]) -> Walk {
    let mut walls = asset.values[0].clone();
    let (mut world, mut regions) = walk_world();
    let mut rng = Rng::stream(5, StreamId::from_name("walk"));
    let mut heading = Vec2::ZERO;
    let mut pos = Vec2::new(100.5, 100.5);
    let mut moves = Vec::new();
    for tick in 0..TICKS {
        for &(_, cell, value) in edits.iter().filter(|e| e.0 == tick) {
            walls.values[(cell.1 * walls.width as i32 + cell.0) as usize] = value;
            world.set_cell(cell, value);
        }
        regions.update(
            &mut world,
            pos,
            |load| {
                let chunk = load.world().chunk_cells();
                load.set_cells(whole_cells(&walls, load.key(), chunk, 1))
                    .unwrap();
            },
            |_| {},
        );
        let moved = world.move_circle(pos, 0.3, step(tick, &mut rng, &mut heading));
        pos = moved.pos;
        moves.push(moved);
    }
    (moves, final_cells(&world, &regions))
}

pub(crate) fn bits(walk: &Walk) -> (Vec<[u32; 5]>, &Cells) {
    let moves = walk
        .0
        .iter()
        .map(|m| {
            let n = m.normal.unwrap_or(Vec2::splat(f32::NAN));
            [
                m.pos.x.to_bits(),
                m.pos.y.to_bits(),
                u32::from(m.blocked),
                n.x.to_bits(),
                n.y.to_bits(),
            ]
        })
        .collect();
    (moves, &walk.1)
}

#[test]
fn a_walk_is_the_same_whatever_the_load_timing() {
    let asset = walk_map();
    let bytes = write_chunked(&asset, &options(16)).unwrap();
    let whole = walk_whole(&asset, &[]);
    assert!(whole.0.iter().any(|m| m.blocked), "the walk meets walls");
    let start = whole.0[0].pos;
    let end = whole.0.last().unwrap().pos;
    assert!(
        (end - start).length() > 10.0,
        "the walk goes somewhere: {start:?} to {end:?}"
    );
    let instant = walk_streamed(&bytes, &mut MemoryChunkSource::new(bytes.clone()), &[]);
    let slow = walk_streamed(
        &bytes,
        &mut MemoryChunkSource::new(bytes.clone()).with_delays(1, 4),
        &[],
    );
    let slower = walk_streamed(
        &bytes,
        &mut MemoryChunkSource::new(bytes.clone()).with_delays(2, 12),
        &[],
    );
    assert_eq!(bits(&instant), bits(&whole));
    assert_eq!(bits(&slow), bits(&whole));
    assert_eq!(bits(&slower), bits(&whole));
}

/// An IO service over `bytes` at [`IO_PATH`], with `world` bytes of `World` budget.
pub(crate) fn io_over(bytes: Vec<u8>, world: u64) -> euc_io::Io {
    use euc_io::{Io, IoConfig, MemoryMount, Vfs};
    let mount = Arc::new(MemoryMount::new("mem"));
    mount.insert(IO_PATH, bytes);
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(mount), 0);
    let mut budgets = [1 << 24; 7];
    budgets[StreamCategory::World as usize] = world;
    let residency = Arc::new(ResidencyManager::new(budgets));
    Io::inline(vfs, residency, IoConfig::default())
}

pub(crate) const IO_PATH: &str = "maps/world.tilechunks";
pub(crate) const MAP_ID: AssetId = AssetId(19);

pub(crate) fn world_use(residency: &ResidencyManager) -> CategoryUsage {
    let usage = residency.usage();
    usage[StreamCategory::World as usize].clone()
}

/// TILE-19: the map's resident bytes are one pinned `World` entry, right after every update,
/// where the IO overlay and `io_residency` read them.
#[test]
fn resident_chunks_are_charged_to_the_residency() {
    let asset = test_map(200, 200, 19);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let io = io_over(bytes, 1 << 20);
    let mut reads = IoChunkReads::new(IO_PATH);
    let near = PixelRect::new(1000, 1000, 640, 360);
    settle(&mut map, &[near], (0, 0), &mut reads.with(&io));
    assert_eq!(
        world_use(io.residency()).items,
        0,
        "not charged until asked"
    );
    // Charged late, it counts what is already resident.
    map.charge_to(io.residency(), MAP_ID);
    let first = map.stats().resident_bytes;
    assert!(first > 0);
    assert_eq!(world_use(io.residency()).used, first);

    let mut seen = std::collections::BTreeSet::new();
    let (mut loads, mut drops) = (0, 0);
    for step in 0..60 {
        // Out past the unload margin and back.
        let x = 1000 + 40 * (30 - (step - 30i32).abs());
        let changes = map.update(
            &[PixelRect::new(x, 1000, 640, 360)],
            (0, 0),
            &mut reads.with(&io),
        );
        loads += changes.loaded.len();
        drops += changes.dropped.len();
        let bytes = map.stats().resident_bytes;
        seen.insert(bytes);
        let used = world_use(io.residency());
        assert_eq!(
            (used.used, used.pinned_bytes, used.items),
            (bytes, bytes, 1),
            "step {step}"
        );
    }
    assert!(loads > 0 && drops > 0, "{loads} loaded, {drops} dropped");
    assert!(seen.len() > 1, "the bytes changed as it moved: {seen:?}");

    // What `io_residency` and the overlay list.
    let residents = io.residency().residents(Some(StreamCategory::World), 10);
    assert_eq!(residents.len(), 1);
    assert_eq!(
        (residents[0].id, residents[0].bytes, residents[0].pinned),
        (MAP_ID, map.stats().resident_bytes, true)
    );
    let page = euc_io::IoOverlay::from_io(&io);
    let row = page
        .categories
        .iter()
        .find(|c| c.category == StreamCategory::World)
        .unwrap();
    assert_eq!((row.used, row.items), (map.stats().resident_bytes, 1));

    // Nothing in view: an entry of no bytes. Dropped: no entry.
    map.update(&[], (0, 0), &mut reads.with(&io));
    let empty = world_use(io.residency());
    assert_eq!((empty.used, empty.items), (0, 1));
    drop(map);
    assert_eq!(world_use(io.residency()).items, 0);
}

/// TILE-19: past its budget or under memory pressure the residency evicts what it may, never
/// the map, whose own rules stay the only ones that drop a chunk.
#[test]
fn the_residency_never_evicts_a_streamed_map() {
    let asset = test_map(200, 200, 20);
    let view = PixelRect::new(1000, 1000, 640, 360);
    let alone = {
        let (mut map, bytes) = streamed(&asset, 16, MARGINS);
        settle(
            &mut map,
            &[view],
            (0, 0),
            &mut MemoryChunkSource::new(bytes),
        );
        map.stats()
    };
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let io = io_over(bytes, 1024);
    let residency = io.residency();
    let other = AssetId(7);
    residency.admit(other, StreamCategory::World, 0, 1000, IoPriority::Near);
    let mut reads = IoChunkReads::new(IO_PATH);
    map.charge_to(residency, MAP_ID);
    assert!(residency.is_resident(other), "an empty map takes no room");
    settle(&mut map, &[view], (0, 0), &mut reads.with(&io));
    assert_eq!(map.stats(), alone, "charging changes nothing it streams");
    assert!(!residency.is_resident(other), "its bytes count");
    assert_eq!(residency.report().over_budget(), [StreamCategory::World]);
    residency.on_memory_pressure(PressureLevel::Critical);
    residency.set_budget(StreamCategory::World, 0);
    assert_eq!(world_use(residency).used, alone.resident_bytes);
    let evicted: Vec<AssetId> = residency.take_evictions().iter().map(|e| e.id).collect();
    assert_eq!(evicted, [other]);

    // Charged elsewhere, or again under another id, it leaves no entry behind.
    let elsewhere = Arc::new(ResidencyManager::new([1 << 24; 7]));
    map.charge_to(&elsewhere, MAP_ID);
    assert_eq!(world_use(residency).items, 0);
    map.charge_to(&elsewhere, AssetId(20));
    map.charge_to(&elsewhere, AssetId(20));
    assert_eq!(world_use(&elsewhere).items, 1);
    assert_eq!(world_use(&elsewhere).used, alone.resident_bytes);
    // The id is an ordinary one again: the floor went with the charge.
    drop(map);
    elsewhere.admit(AssetId(20), StreamCategory::World, 0, 10, IoPriority::Near);
    assert_eq!(elsewhere.on_memory_pressure(PressureLevel::Critical), 10);
}
