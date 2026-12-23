//! TILE-17: edits to a streamed map: drawn, read and collided with as if the whole map had been
//! edited, kept while their chunks come and go, bounded, saved and restored, and the same
//! whatever the load timing.

use euc_math::{Rng, StreamId};
use euc_reflect::settings::SettingValue;

use crate::chunked_tests::{options, test_map};
use crate::tile_stream_tests::{
    bits, everything, io_over, settle, streamed, walk_map, walk_streamed, walk_whole, whole_cells,
    world_use, WalkEdit, IO_PATH, MAP_ID, MARGINS, TICKS,
};
use crate::{
    write_chunked, CellClasses, CellGrid, CellRead, ChunkKey, ChunkedMap, CollisionWorld, DrawPass,
    IoChunkReads, LayerRef, MemoryChunkSource, PixelRect, StreamedTileMap, TileEdits, TileMapAsset,
    TilemapError, EMPTY_TILE, FLIP_X, STREAM_EDITS_MB,
};

/// One edit: a tile layer's (2 or 3) or the value layer's cell.
#[derive(Clone, Copy, Debug)]
enum Edit {
    Tile(u16, (i32, i32), u16, u8),
    Value((i32, i32), u8),
}

/// `count` seeded edits over a [`test_map`]'s streamed layers, some emptying cells, a third of
/// them in the top-left corner, where the ground's chunks are empty.
fn seeded(asset: &TileMapAsset, seed: u64, count: u32) -> Vec<Edit> {
    let mut rng = Rng::stream(seed, StreamId::from_name("tile_edits"));
    (0..count)
        .map(|n| {
            let (w, h) = match n % 3 {
                0 => (40, 40),
                _ => (asset.width, asset.height),
            };
            let at = (rng.range_u32(0..w) as i32, rng.range_u32(0..h) as i32);
            let layer = rng.range_u32(0..3);
            if layer == 2 {
                return Edit::Value(at, rng.range_u32(0..256) as u8);
            }
            let tile = match rng.range_u32(0..5) {
                0 => EMPTY_TILE,
                _ => rng.range_u32(0..[64, 16][layer as usize]) as u16,
            };
            Edit::Tile(2 + layer as u16, at, tile, rng.range_u32(0..8) as u8)
        })
        .collect()
}

fn edit_streamed(map: &mut StreamedTileMap, edits: &[Edit]) {
    for &edit in edits {
        match edit {
            Edit::Tile(layer, (c, r), tile, flip) => map.set_tile(layer, c, r, tile, flip),
            Edit::Value((c, r), value) => map.set_value(0, c, r, value),
        }
        .unwrap();
    }
}

fn edit_whole(asset: &mut TileMapAsset, edits: &[Edit]) {
    for &edit in edits {
        match edit {
            Edit::Tile(layer, (c, r), tile, flip) => {
                let tiles = &mut asset.map.layers[usize::from(layer)].tiles;
                assert!(tiles.set(c, r, tile) && tiles.set_flip(c, r, flip));
            }
            Edit::Value((c, r), value) => {
                let values = &mut asset.values[0];
                values.values[(r as u32 * values.width + c as u32) as usize] = value;
            }
        }
    }
}

/// `map` draws, reads and gives collision cells as `asset` does whole, everything resident.
fn assert_same(map: &StreamedTileMap, asset: &TileMapAsset) {
    let mut views = vec![everything(asset)];
    // Views whose edges cut chunks and rows.
    views.extend([(-7, 13), (210, 90), (555, 401)].map(|(x, y)| PixelRect::new(x, y, 333, 222)));
    for view in views {
        for pass in [DrawPass::Below, DrawPass::Above] {
            assert_eq!(
                map.visible_sets(&asset.tilesets, view, (0, 0), 9, pass, Some(1)),
                asset
                    .map
                    .visible_sets(&asset.tilesets, view, (0, 0), 9, pass, Some(1)),
                "{view:?} {pass:?}"
            );
        }
    }
    for row in 0..asset.height as i32 {
        for col in 0..asset.width as i32 {
            for layer in [2, 3] {
                let tile = asset.map.layers[usize::from(layer)].tiles.get(col, row);
                assert_eq!(map.tile(layer, col, row), CellRead::Cell(tile.unwrap()));
            }
            let value = asset.values[0].get(col, row).unwrap();
            assert_eq!(map.value(0, col, row), CellRead::Cell(value));
        }
    }
    let set = &asset.tilesets[0];
    let flags = CellGrid::from_layer(&asset.map.layers[2].tiles, set, |f| f as u8);
    for key in (0..4).flat_map(|y| (0..5).map(move |x| (x, y))) {
        assert_eq!(
            map.value_cells(0, key, (16, 16), 9),
            Some(whole_cells(&asset.values[0], key, (16, 16), 9))
        );
        let mut want = CellGrid::filled(16, 16, 9);
        for (c, r) in (0..16).flat_map(|r| (0..16).map(move |c| (c, r))) {
            if let Some(v) = flags.get(key.0 * 16 + c, key.1 * 16 + r) {
                want.set(c, r, v);
            }
        }
        assert_eq!(
            map.tile_cells(2, set, key, (16, 16), 9, |f| f as u8),
            Some(want)
        );
    }
}

#[test]
fn edits_draw_read_and_collide_as_the_edited_whole_map() {
    let asset = test_map(75, 50, 31);
    for chunk in [16, 32, 256] {
        let (mut map, bytes) = streamed(&asset, chunk, MARGINS);
        let mut source = MemoryChunkSource::new(bytes);
        let mut whole = asset.clone();
        // Half before anything is resident, half after.
        let edits = seeded(&asset, u64::from(chunk), 600);
        let (before, after) = edits.split_at(300);
        edit_streamed(&mut map, before);
        edit_whole(&mut whole, before);
        assert_eq!(map.tile(2, 0, 0), CellRead::NotResident);
        settle(&mut map, &[everything(&asset)], (0, 0), &mut source);
        assert_same(&map, &whole);
        edit_streamed(&mut map, after);
        edit_whole(&mut whole, after);
        assert_same(&map, &whole);
        assert_ne!(whole, asset);
    }
    // A flip on a layer cooked with none.
    let mut plain = test_map(64, 64, 32);
    plain.map.layers[3].tiles.flips.clear();
    let (mut map, bytes) = streamed(&plain, 16, MARGINS);
    let everything = everything(&plain);
    settle(
        &mut map,
        &[everything],
        (0, 0),
        &mut MemoryChunkSource::new(bytes),
    );
    let edit = [Edit::Tile(3, (20, 30), 4, FLIP_X)];
    edit_streamed(&mut map, &edit);
    edit_whole(&mut plain, &edit);
    assert_same(&map, &plain);
}

#[test]
fn edits_survive_eviction_and_read_back() {
    let asset = test_map(200, 200, 33);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let mut source = MemoryChunkSource::new(bytes);
    let here = PixelRect::new(1600, 1600, 320, 320);
    let there = PixelRect::new(0, 0, 64, 64);
    let key = ChunkKey {
        layer: LayerRef::Value(0),
        chunk: (6, 6),
    };
    settle(&mut map, &[here], (0, 0), &mut source);
    let cooked = asset.values[0].get(100, 100).unwrap();
    assert_eq!(map.value(0, 100, 100), CellRead::Cell(cooked));
    map.set_value(0, 100, 100, 200).unwrap();
    map.set_tile(2, 101, 102, 7, 0).unwrap();
    assert_eq!(map.value(0, 100, 100), CellRead::Cell(200));
    for _ in 0..2 {
        // Its chunk goes, and the edit with it from what is drawn and read.
        settle(&mut map, &[there], (0, 0), &mut source);
        assert!(!map.is_resident(key));
        assert_eq!(map.value(0, 100, 100), CellRead::NotResident);
        assert_eq!(map.value_cells(0, (6, 6), (16, 16), 1), None);
        assert_eq!(map.stats().edited_cells, 2);
        // An edit while it is away.
        map.set_value(0, 101, 100, 201).unwrap();
        map.set_tile(2, 101, 102, 7, 0).unwrap();
        // Back: both, over the cooked cells.
        settle(&mut map, &[here], (0, 0), &mut source);
        assert_eq!(map.value(0, 100, 100), CellRead::Cell(200));
        assert_eq!(map.value(0, 101, 100), CellRead::Cell(201));
        assert_eq!(map.tile(2, 101, 102), CellRead::Cell(7));
        let next = asset.values[0].get(102, 100).unwrap();
        assert_eq!(map.value(0, 102, 100), CellRead::Cell(next));
        // Set back for the second round.
        assert_eq!(map.stats().edited_cells, 3);
        map.restore_edits(&{
            let mut saved = map.save_edits();
            saved.layers[1].cells.pop();
            saved
        })
        .unwrap();
        assert_eq!(map.value(0, 101, 100), {
            CellRead::Cell(asset.values[0].get(101, 100).unwrap())
        });
    }
}

#[test]
fn saved_edits_restore_and_replace() {
    let mut asset = test_map(75, 50, 34);
    let edits = seeded(&asset, 34, 500);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    edit_streamed(&mut map, &edits);
    let saved = map.save_edits();
    let cells: usize = saved.layers.iter().map(|l| l.cells.len()).sum();
    assert_eq!(cells, map.stats().edited_cells);
    assert!(cells > 300);
    // Through a file, into another map cut in other chunks.
    let text = ron::to_string(&saved).unwrap();
    let read: TileEdits = ron::from_str(&text).unwrap();
    assert_eq!(read, saved);
    let (mut other, other_bytes) = streamed(&asset, 32, MARGINS);
    // Edits of its own, resident and not, which the save does not hold: they go.
    other.set_value(0, 74, 49, 77).unwrap();
    let mut source = MemoryChunkSource::new(other_bytes);
    settle(&mut other, &[everything(&asset)], (0, 0), &mut source);
    other.set_tile(2, 60, 45, 3, 5).unwrap();
    other.restore_edits(&read).unwrap();
    assert_eq!(other.save_edits(), saved);
    edit_whole(&mut asset, &edits);
    assert_same(&other, &asset);
    // The same final cells in another order save the same.
    let mut again = StreamedTileMap::new(ChunkedMap::decode(&bytes).unwrap(), MARGINS).unwrap();
    for layer in saved.layers.iter().rev() {
        for &(col, row, cell, flip) in layer.cells.iter().rev() {
            let (col, row) = (col as i32, row as i32);
            match layer.layer {
                LayerRef::Tile(i) => again.set_tile(i, col, row, cell, flip),
                LayerRef::Value(i) => again.set_value(i, col, row, cell as u8),
            }
            .unwrap();
        }
    }
    assert_eq!(again.save_edits(), saved);
    // No edits: the cooked map again.
    other.restore_edits(&TileEdits::default()).unwrap();
    assert_eq!(other.stats().edit_bytes, 0);
    assert_eq!(other.save_edits(), TileEdits::default());
    assert_same(&other, &test_map(75, 50, 34));
}

#[test]
fn bad_edits_and_saves_are_refused_and_change_nothing() {
    let asset = test_map(75, 50, 35);
    let (mut map, _) = streamed(&asset, 16, MARGINS);
    map.set_tile(3, 5, 6, 15, 7).unwrap();
    map.set_value(0, 1, 2, 255).unwrap();
    let kept = map.save_edits();
    let bad = [
        map.set_tile(2, 75, 0, 1, 0),
        map.set_tile(2, 0, 50, 1, 0),
        map.set_tile(2, -1, 0, 1, 0),
        map.set_tile(2, 0, i32::MIN, 1, 0),
        map.set_value(0, i32::MAX, 0, 1),
        // Past its layer's set: 64 tiles on layer 2, 16 on layer 3.
        map.set_tile(2, 0, 0, 64, 0),
        map.set_tile(3, 0, 0, 16, 0),
        map.set_tile(2, 0, 0, 1, 8),
        // The layers in the meta, and none.
        map.set_tile(0, 0, 0, 1, 0),
        map.set_tile(1, 0, 0, 1, 0),
        map.set_tile(9, 0, 0, 1, 0),
        map.set_value(1, 0, 0, 1),
    ];
    for (i, result) in bad.into_iter().enumerate() {
        assert!(matches!(result, Err(TilemapError::Edit(_))), "{i}");
    }
    assert_eq!(map.save_edits(), kept);

    type Damage = fn(&mut TileEdits);
    let damages: [Damage; 11] = [
        |e| e.layers[0].width += 1,
        |e| e.layers[1].height -= 1,
        |e| e.layers.swap(0, 1),
        |e| e.layers[1] = e.layers[0].clone(),
        |e| e.layers[0].layer = LayerRef::Tile(1),
        |e| e.layers[0].cells[0].0 = 75,
        |e| e.layers[0].cells[0].1 = u32::MAX,
        |e| e.layers[0].cells[0].2 = 16,
        |e| e.layers[0].cells[0].3 = 8,
        |e| e.layers[1].cells[0].2 = 256,
        |e| {
            let cell = e.layers[1].cells[0];
            e.layers[1].cells.push(cell);
        },
    ];
    for (i, damage) in damages.into_iter().enumerate() {
        let mut saved = kept.clone();
        damage(&mut saved);
        let result = map.restore_edits(&saved);
        assert!(matches!(result, Err(TilemapError::Edit(_))), "{i}");
        assert_eq!(map.save_edits(), kept, "{i}");
    }
}

#[test]
fn edits_stop_at_their_memory_limit_whatever_is_resident() {
    let asset = test_map(512, 512, 36);
    let (mut away, bytes) = streamed(&asset, 32, MARGINS);
    let (mut held, _) = streamed(&asset, 32, MARGINS);
    let mut source = MemoryChunkSource::new(bytes);
    settle(&mut held, &[everything(&asset)], (0, 0), &mut source);
    assert_eq!(away.stats().edit_limit_bytes, 16 << 20);
    assert!(!away.apply_setting(STREAM_EDITS_MB, &SettingValue::Int(0)));
    assert!(!away.apply_setting(STREAM_EDITS_MB, &SettingValue::Int(1025)));
    let mut taken = Vec::new();
    for map in [&mut away, &mut held] {
        assert!(map.apply_setting(STREAM_EDITS_MB, &SettingValue::Int(1)));
        let mut results = Vec::new();
        for i in 0..70_000 {
            results.push(map.set_value(0, i % 512, i / 512, 9).is_ok());
        }
        let stats = map.stats();
        assert_eq!(stats.edit_limit_bytes, 1 << 20);
        assert!(stats.edit_bytes <= 1 << 20, "{stats:?}");
        assert!(stats.edit_bytes > (1 << 20) - 16 - 128, "{stats:?}");
        assert_eq!(stats.edited_cells, results.iter().filter(|&&ok| ok).count());
        assert!(!results[69_999]);
        // A cell edited already still takes edits; a lower limit drops none.
        map.set_value(0, 0, 0, 3).unwrap();
        assert_eq!(map.stats().edited_cells, stats.edited_cells);
        taken.push(results);
    }
    assert_eq!(taken[0], taken[1]);
    assert_eq!(away.save_edits(), held.save_edits());
    // A save past the limit is refused whole.
    let saved = held.save_edits();
    let (mut small, _) = streamed(&asset, 32, MARGINS);
    small.restore_edits(&saved).unwrap();
    assert!(small.apply_setting(STREAM_EDITS_MB, &SettingValue::Int(1)));
    small.restore_edits(&saved).unwrap();
    let mut more = saved.clone();
    more.layers[0].cells.push((511, 511, 1, 0));
    more.layers[0].cells.push((511, 512, 1, 0));
    assert!(small.restore_edits(&more).is_err());
    assert_eq!(small.save_edits(), saved);
}

#[test]
fn edits_are_charged_to_the_residency() {
    let asset = test_map(200, 200, 37);
    let (mut map, bytes) = streamed(&asset, 16, MARGINS);
    let io = io_over(bytes, 1 << 20);
    let mut reads = IoChunkReads::new(IO_PATH);
    let view = PixelRect::new(1000, 1000, 640, 360);
    // Charged late, it counts the edits already made.
    map.set_value(0, 3, 3, 1).unwrap();
    map.charge_to(io.residency(), MAP_ID);
    assert_eq!(world_use(io.residency()).used, 16 + 128);
    settle(&mut map, &[view], (0, 0), &mut reads.with(&io));
    let resident = map.stats().resident_bytes;
    edit_streamed(&mut map, &seeded(&asset, 37, 200));
    map.update(&[view], (0, 0), &mut reads.with(&io));
    let stats = map.stats();
    assert_eq!(stats.resident_bytes, resident, "edits are not chunk bytes");
    assert!(stats.edit_bytes > 200 * 16);
    let used = world_use(io.residency());
    assert_eq!(
        (used.used, used.pinned_bytes, used.items),
        (resident + stats.edit_bytes, resident + stats.edit_bytes, 1)
    );
    // Every chunk gone, the edits stay charged; restored away, nothing is.
    map.update(&[], (0, 0), &mut reads.with(&io));
    assert_eq!(world_use(io.residency()).used, stats.edit_bytes);
    map.restore_edits(&TileEdits::default()).unwrap();
    map.update(&[], (0, 0), &mut reads.with(&io));
    assert_eq!(world_use(io.residency()).used, 0);
}

#[test]
fn a_loaded_collision_chunk_takes_a_cell() {
    let mut world = CollisionWorld::new(CellClasses::new(), 1.0, (4, 4), 1);
    world
        .insert_chunk((-1, 0), CellGrid::filled(4, 4, 0))
        .unwrap();
    assert!(world.set_cell((-1, 3), 5));
    assert_eq!(world.value((-1, 3)), 5);
    assert_eq!(world.value((-2, 3)), 0);
    // A chunk not loaded keeps nothing.
    assert!(!world.set_cell((0, 3), 5));
    assert!(!world.has_chunk((0, 0)));
    assert_eq!(world.value((0, 3)), 1);
}

#[test]
fn an_edited_walk_is_the_same_whatever_the_load_timing() {
    let asset = walk_map();
    let bytes = write_chunked(&asset, &options(16)).unwrap();
    let plain = walk_whole(&asset, &[]);
    // Every few ticks, a strip of walls or of floor near where the unedited walk is, in regions
    // laid out and not yet; and one cell anywhere, mostly in chunks far from resident.
    let mut rng = Rng::stream(17, StreamId::from_name("walk_edits"));
    let mut edits: Vec<WalkEdit> = Vec::new();
    for tick in (0..TICKS).step_by(6) {
        let pos = plain.0[tick as usize].pos;
        let mut near = |v: f32| (v as i32 + rng.range_u32(0..31) as i32 - 15).clamp(0, 250);
        let (col, row) = (near(pos.x), near(pos.y));
        let value = rng.range_u32(0..2) as u8;
        edits.extend((0..5).map(|i| (tick, (col + i, row), value)));
        let far = (rng.range_u32(0..256) as i32, rng.range_u32(0..256) as i32);
        edits.push((tick, far, 1));
    }
    let whole = walk_whole(&asset, &edits);
    assert_ne!(bits(&whole).0, bits(&plain).0, "the walk meets the edits");
    let instant = &mut MemoryChunkSource::new(bytes.clone());
    assert_eq!(bits(&walk_streamed(&bytes, instant, &edits)), bits(&whole));
    for (seed, delay) in [(1, 4), (2, 12)] {
        let slow = &mut MemoryChunkSource::new(bytes.clone()).with_delays(seed, delay);
        assert_eq!(bits(&walk_streamed(&bytes, slow, &edits)), bits(&whole));
    }
}
