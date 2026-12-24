//! TILE-05: the chunked map format: its writer, reader and refusals.

use std::collections::BTreeMap;

use euc_math::{Rng, StreamId};

use crate::{
    write_chunked, write_chunked_from, ChunkFill, ChunkKey, ChunkOptions, ChunkedMap, LayerRef,
    MapLayer, TileLayer, TileMapAsset, TileSet, TilemapError, ValueLayer, EMPTY_TILE,
    TILE_CHUNKS_VERSION,
};

/// A map of `w` by `h` cells of 16 px: a ground layer with a hole of empty cells, a flipped
/// detail layer, a small layer and a parallax layer that stay in the meta, and a value layer.
pub(crate) fn test_map(w: u32, h: u32, seed: u64) -> TileMapAsset {
    let mut rng = Rng::stream(seed, StreamId::from_name("chunked_tests"));
    let mut asset = TileMapAsset::new(16, 16, w, h);
    let mut set = TileSet::new("ground", "ground.png", 16, 16, 8, 64);
    set.flags = (0..64).map(|t| t % 4).collect();
    set.animations = vec![crate::TileAnimation {
        tile: 5,
        frames: vec![5, 6, 7],
        ticks_per_frame: 4,
    }];
    asset.tilesets = vec![set, TileSet::new("deco", "deco.png", 16, 16, 4, 16)];
    let ground = TileLayer::new(
        w,
        h,
        (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                // A hole of empty chunks in the top-left corner.
                if x < 40 && y < 40 {
                    EMPTY_TILE
                } else {
                    rng.range_u32(0..64) as u16
                }
            })
            .collect(),
    )
    .unwrap();
    asset.map.push(MapLayer::new("ground", ground, 0));
    let mut detail = MapLayer::new("detail", TileLayer::filled(w, h, EMPTY_TILE), 1);
    detail.tileset = 1;
    detail.offset = (8, -16);
    for _ in 0..(w * h / 7) {
        let (x, y) = (rng.range_u32(0..w) as i32, rng.range_u32(0..h) as i32);
        detail.tiles.set(x, y, rng.range_u32(0..16) as u16);
        detail.tiles.set_flip(x, y, rng.range_u32(0..8) as u8);
    }
    asset.map.push(detail);
    asset
        .map
        .push(MapLayer::new("small", TileLayer::filled(4, 4, 1), -1));
    let mut far = MapLayer::new("far", TileLayer::filled(w, h, 2), -2);
    far.parallax = (0.5, 1.0);
    asset.map.push(far);
    asset.values.push(ValueLayer {
        name: "walls".into(),
        width: w,
        height: h,
        cell_width: 16,
        cell_height: 16,
        offset: (0, 0),
        values: (0..w * h)
            .map(|i| u8::from(rng.range_u32(0..5) == 0 && i % w > 2))
            .collect(),
        hidden: false,
        properties: BTreeMap::new(),
    });
    asset.validate().unwrap();
    asset
}

pub(crate) fn options(chunk_cells: u16) -> ChunkOptions {
    ChunkOptions {
        chunk_cells,
        min_layer_cells: 64,
    }
}

#[test]
fn chunked_map_round_trips_to_the_asset() {
    // 75 x 50 is a whole number of no chunk size; the hole spans whole 16 and 32 chunks.
    let asset = test_map(75, 50, 1);
    for chunk in [16, 32, 256] {
        let bytes = write_chunked(&asset, &options(chunk)).unwrap();
        assert_eq!(
            ChunkedMap::load_whole(&bytes).unwrap(),
            asset,
            "chunk {chunk}"
        );
        let map = ChunkedMap::decode(&bytes).unwrap();
        assert_eq!(map.chunk_cells(), u32::from(chunk));
        let streamed: Vec<_> = map.streamed().map(|l| l.layer).collect();
        // ground is layer 1 and detail layer 3 in draw order (far -2, small -1, ground 0,
        // detail 1).
        assert_eq!(
            streamed,
            [LayerRef::Tile(2), LayerRef::Tile(3), LayerRef::Value(0)]
        );
        let detail = map.streamed_layer(LayerRef::Tile(3)).unwrap();
        assert!(detail.flips);
        let c = u32::from(chunk);
        assert_eq!(detail.chunks, (75u32.div_ceil(c), 50u32.div_ceil(c)));
        // The edge chunk is clipped.
        let last = (detail.chunks.0 - 1, detail.chunks.1 - 1);
        assert_eq!(
            detail.chunk_size(c, last),
            Some((75 - last.0 * c, 50 - last.1 * c))
        );
    }
    // A map whose streamed layers have no flips and are all one value.
    let mut plain = test_map(64, 64, 2);
    plain.map.layers[3].tiles.flips.clear();
    let bytes = write_chunked(&plain, &options(16)).unwrap();
    assert_eq!(ChunkedMap::load_whole(&bytes).unwrap(), plain);
}

#[test]
fn writing_is_deterministic_and_empty_chunks_take_no_bytes() {
    let asset = test_map(75, 50, 3);
    let a = write_chunked(&asset, &options(16)).unwrap();
    assert_eq!(a, write_chunked(&asset.clone(), &options(16)).unwrap());
    let map = ChunkedMap::decode(&a).unwrap();
    // The ground's top-left 2 x 2 chunks of 16 are the hole.
    for chunk in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let key = ChunkKey {
            layer: LayerRef::Tile(2),
            chunk,
        };
        assert_eq!(map.chunk_range(key).unwrap().1, 0, "{chunk:?}");
    }
    let full = map
        .chunk_range(ChunkKey {
            layer: LayerRef::Tile(2),
            chunk: (3, 0),
        })
        .unwrap();
    assert_eq!(full.1, 16 * 16 * 2);
    // The value layer's chunk of 16 x 16 cells is a byte a cell; the flipped layer three.
    let detail = map
        .chunk_range(ChunkKey {
            layer: LayerRef::Tile(3),
            chunk: (4, 3),
        })
        .unwrap();
    assert_eq!(detail.1, (75 - 64) * (50 - 48) * 3);
    assert_eq!(
        map.chunk_range(ChunkKey {
            layer: LayerRef::Tile(2),
            chunk: (5, 0),
        }),
        None,
        "past the layer's chunks"
    );
    // Chunks sit side by side in table order, right after the tables.
    let mut at = ChunkedMap::prefix_len(&a).unwrap();
    for layer in map.streamed() {
        for cy in 0..layer.chunks.1 {
            for cx in 0..layer.chunks.0 {
                let (offset, len) = map
                    .chunk_range(ChunkKey {
                        layer: layer.layer,
                        chunk: (cx, cy),
                    })
                    .unwrap();
                if len > 0 {
                    assert_eq!(offset, at);
                    at += u64::from(len);
                }
            }
        }
    }
    assert_eq!(at, a.len() as u64);
    assert_eq!(map.data_end(), at);
    // An empty map with no layers to stream writes just its meta.
    let empty = TileMapAsset::new(8, 8, 0, 0);
    let bytes = write_chunked(&empty, &ChunkOptions::default()).unwrap();
    assert_eq!(ChunkedMap::load_whole(&bytes).unwrap(), empty);
    assert!(write_chunked(
        &empty,
        &ChunkOptions {
            chunk_cells: 24,
            min_layer_cells: 0
        }
    )
    .is_err());
}

#[test]
fn small_and_parallax_layers_stay_in_the_meta() {
    let asset = test_map(75, 50, 4);
    let bytes = write_chunked(&asset, &options(32)).unwrap();
    let map = ChunkedMap::decode(&bytes).unwrap();
    let meta = map.asset();
    let by_name = |name: &str| meta.map.layer(name).unwrap();
    assert_eq!(
        by_name("small").tiles,
        asset.map.layer("small").unwrap().tiles
    );
    assert_eq!(by_name("far").tiles, asset.map.layer("far").unwrap().tiles);
    assert!(by_name("ground").tiles.tiles.is_empty());
    assert_eq!(
        (
            by_name("ground").tiles.width,
            by_name("ground").tiles.height
        ),
        (75, 50)
    );
    assert!(meta.values[0].values.is_empty());
    assert_eq!(meta.tilesets, asset.tilesets);
    // With the default threshold of 65,536 cells, nothing this small streams.
    let bytes = write_chunked(&asset, &ChunkOptions::default()).unwrap();
    let map = ChunkedMap::decode(&bytes).unwrap();
    assert_eq!(map.streamed().count(), 0);
    assert_eq!(map.asset(), &asset);
    // A value layer whose cells are not the map's tiles stays too.
    let mut coarse = asset.clone();
    coarse.values[0].cell_width = 32;
    let map = ChunkedMap::decode(&write_chunked(&coarse, &options(16)).unwrap()).unwrap();
    assert!(map.streamed_layer(LayerRef::Value(0)).is_none());
    assert_eq!(map.asset().values, coarse.values);
}

#[test]
fn the_prefix_reads_in_two_steps() {
    let asset = test_map(75, 50, 5);
    let bytes = write_chunked(&asset, &options(16)).unwrap();
    let header = &bytes[..ChunkedMap::HEADER_BYTES];
    let len = ChunkedMap::prefix_len(header).unwrap() as usize;
    assert!(len < bytes.len());
    let map = ChunkedMap::decode(&bytes[..len]).unwrap();
    assert_eq!(map, ChunkedMap::decode(&bytes).unwrap());
    // One byte short of the tables is refused, as is a short header.
    assert!(ChunkedMap::decode(&bytes[..len - 1]).is_err());
    assert!(ChunkedMap::prefix_len(&bytes[..31]).is_err());
    // The whole file needs its chunks too.
    assert!(ChunkedMap::load_whole(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn newer_versions_are_refused() {
    let bytes = write_chunked(&test_map(40, 40, 6), &options(16)).unwrap();
    let mut newer = bytes.clone();
    newer[4..6].copy_from_slice(&(TILE_CHUNKS_VERSION + 1).to_le_bytes());
    let err = ChunkedMap::prefix_len(&newer).unwrap_err();
    assert!(err.to_string().contains("newer"), "{err}");
    assert!(ChunkedMap::decode(&newer).is_err());
    assert!(ChunkedMap::load_whole(&newer).is_err());
    let mut zero = bytes.clone();
    zero[4..6].copy_from_slice(&0u16.to_le_bytes());
    assert!(ChunkedMap::decode(&zero).is_err());
    // A newer meta inside a current file is refused as the asset is.
    let mut asset = test_map(40, 40, 6);
    asset.version += 1;
    let text = asset.to_ron();
    let mut meta_newer = bytes.clone();
    let meta_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let old = std::str::from_utf8(&bytes[32..32 + meta_len]).unwrap();
    let swapped = old.replacen("version:1", "version:2", 1);
    assert_ne!(swapped, old, "{}", &text[..40]);
    meta_newer[32..32 + meta_len].copy_from_slice(swapped.as_bytes());
    let err = ChunkedMap::decode(&meta_newer).unwrap_err();
    assert!(err.to_string().contains("newer"), "{err}");
}

/// Writes `value` at `at` in a copy of `bytes`.
fn poke(bytes: &[u8], at: usize, value: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[at..at + value.len()].copy_from_slice(value);
    out
}

#[test]
fn hostile_headers_and_tables_are_refused() {
    let asset = test_map(75, 50, 7);
    let bytes = write_chunked(&asset, &options(16)).unwrap();
    let meta_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let layers_at = 32 + meta_len;
    let table_at = layers_at + 3 * 16;
    let refused = |b: &[u8], why: &str| {
        let err = ChunkedMap::load_whole(b).unwrap_err();
        assert!(
            matches!(err, TilemapError::Chunks(_) | TilemapError::Layer(_)),
            "{why}: {err}"
        );
    };
    refused(&poke(&bytes, 0, b"MTCX"), "magic");
    refused(
        &poke(&bytes, 6, &24u16.to_le_bytes()),
        "chunk size not a power of two",
    );
    refused(
        &poke(&bytes, 6, &512u16.to_le_bytes()),
        "chunk size past 256",
    );
    refused(
        &poke(&bytes, 6, &32u16.to_le_bytes()),
        "chunk size another than written",
    );
    refused(&poke(&bytes, 8, &u32::MAX.to_le_bytes()), "huge meta");
    refused(
        &poke(&bytes, 12, &u32::MAX.to_le_bytes()),
        "huge layer count",
    );
    refused(
        &poke(&bytes, 16, &u32::MAX.to_le_bytes()),
        "huge chunk count",
    );
    refused(&poke(&bytes, 16, &1u32.to_le_bytes()), "too few chunks");
    refused(&poke(&bytes, 31, &[1]), "reserved bytes");
    refused(&poke(&bytes, layers_at, &[2]), "layer kind");
    refused(&poke(&bytes, layers_at + 1, &[2]), "layer flags");
    refused(
        &poke(&bytes, layers_at + 4, &76u32.to_le_bytes()),
        "layer width",
    );
    refused(
        &poke(&bytes, layers_at + 2, &3u16.to_le_bytes()),
        "layer repeated",
    );
    refused(
        &poke(&bytes, layers_at + 2, &9u16.to_le_bytes()),
        "no such layer",
    );
    refused(
        &poke(&bytes, layers_at + 2, &0u16.to_le_bytes()),
        "a parallax layer",
    );
    refused(
        &poke(&bytes, layers_at + 12, &1u32.to_le_bytes()),
        "first entry",
    );
    // The first chunk of the ground is empty; the fourth holds tiles.
    let fourth = table_at + 3 * 12;
    refused(
        &poke(&bytes, fourth + 8, &7u32.to_le_bytes()),
        "wrong chunk length",
    );
    refused(
        &poke(&bytes, fourth, &0u64.to_le_bytes()),
        "chunk over the tables",
    );
    refused(
        &poke(&bytes, fourth, &u64::MAX.to_le_bytes()),
        "offset overflow",
    );
    refused(
        &poke(&bytes, fourth, &(bytes.len() as u64).to_le_bytes()),
        "past the end",
    );
    let fifth = fourth + 12;
    let first_offset = &bytes[fourth..fourth + 8];
    refused(&poke(&bytes, fifth, first_offset), "overlapping chunks");
    // A tile past its set inside a chunk.
    let data = u64::from_le_bytes(bytes[fourth..fourth + 8].try_into().unwrap()) as usize;
    refused(
        &poke(&bytes, data, &200u16.to_le_bytes()),
        "tile past the set",
    );
    // Seeded damage never panics, and every result that loads validates.
    let mut rng = Rng::stream(7, StreamId::from_name("hostile_chunks"));
    for _ in 0..3000 {
        let mut b = bytes.clone();
        for _ in 0..=rng.range_u32(0..4) {
            let at = if rng.range_u32(0..2) == 0 {
                rng.range_u32(0..(table_at + 600) as u32) as usize
            } else {
                rng.range_u32(0..b.len() as u32) as usize
            };
            b[at] = rng.next_u32() as u8;
        }
        if rng.range_u32(0..8) == 0 {
            b.truncate(rng.range_u32(0..b.len() as u32) as usize);
        }
        if let Ok(asset) = ChunkedMap::load_whole(&b) {
            asset.validate().unwrap();
        }
        let _ = ChunkedMap::decode(&b);
    }
}

/// `asset` with the cells of its streamed layers taken out, and which they are.
fn emptied(asset: &TileMapAsset, written: &[u8]) -> (TileMapAsset, Vec<(LayerRef, bool)>) {
    let map = ChunkedMap::decode(written).unwrap();
    let streamed = map.streamed().map(|l| (l.layer, l.flips)).collect();
    assert_eq!(map.asset().map.layers.len(), asset.map.layers.len());
    (map.asset().clone(), streamed)
}

/// TILE-18: a map whose cells are given a chunk at a time is the file the whole map writes.
#[test]
fn cells_given_a_chunk_at_a_time_write_the_same_file() {
    let asset = test_map(75, 50, 8);
    let bytes = write_chunked(&asset, &options(16)).unwrap();
    let (meta, streamed) = emptied(&asset, &bytes);
    assert_eq!(streamed.len(), 3);
    let mut asked = 0;
    let given = write_chunked_from(&meta, &streamed, 16, &mut |chunk| {
        asked += 1;
        let ((x0, y0), (w, h)) = (chunk.at, chunk.size);
        for i in 0..w * h {
            let (x, y) = ((x0 + i % w) as i32, (y0 + i / w) as i32);
            let i = i as usize;
            match chunk.layer {
                LayerRef::Tile(l) => {
                    let tiles = &asset.map.layers[usize::from(l)].tiles;
                    chunk.tiles[i] = tiles.get(x, y).unwrap();
                    if let Some(flip) = chunk.flips.get_mut(i) {
                        *flip = tiles.flip(x, y);
                    }
                }
                LayerRef::Value(l) => {
                    chunk.values[i] = asset.values[usize::from(l)].get(x, y).unwrap();
                }
            }
        }
        Ok(())
    });
    assert_eq!(given.unwrap(), bytes);
    assert_eq!(
        asked,
        3 * 5 * 4,
        "every chunk of every streamed layer, once"
    );
}

/// TILE-18: what the writer is given is checked as the reader checks it.
#[test]
fn bad_chunk_cells_and_layers_are_refused() {
    let asset = test_map(75, 50, 9);
    let bytes = write_chunked(&asset, &options(16)).unwrap();
    let (meta, streamed) = emptied(&asset, &bytes);
    let refused = |streamed: &[(LayerRef, bool)], fill: &mut dyn FnMut(ChunkFill<'_>), why| {
        let err = write_chunked_from(&meta, streamed, 16, &mut |chunk| {
            fill(chunk);
            Ok(())
        });
        let err = err.unwrap_err().to_string();
        assert!(err.contains(why), "{why}: {err}");
    };
    let empty = &mut |_: ChunkFill<'_>| {};
    let backwards: Vec<_> = streamed.iter().rev().copied().collect();
    refused(&backwards, empty, "out of order");
    refused(&streamed[1..], empty, "0 tiles");
    let flipped_value = [streamed[0], streamed[1], (streamed[2].0, true)];
    refused(&flipped_value, empty, "cannot stream");
    let tile = &mut |c: ChunkFill<'_>| {
        if let Some(t) = c.tiles.last_mut() {
            *t = 64;
        }
    };
    refused(&streamed, tile, "past the 64");
    let flip = &mut |c: ChunkFill<'_>| {
        if let Some(f) = c.flips.last_mut() {
            *f = 8;
        }
    };
    refused(&streamed, flip, "flip 8");
}

/// A map of one streamed layer of `w` by `h` cells of `tile` px, every chunk empty.
fn empty_layer(w: u32, h: u32, tile: u32) -> Result<Vec<u8>, TilemapError> {
    let mut asset = TileMapAsset::new(tile, tile, w, h);
    let mut tiles = TileLayer::filled(0, 0, EMPTY_TILE);
    (tiles.width, tiles.height) = (w, h);
    asset.map.push(MapLayer::new("wide", tiles, 0));
    write_chunked_from(&asset, &[(LayerRef::Tile(0), false)], 256, &mut |_| Ok(()))
}

/// TILE-18: a streamed layer may pass the import's 16 M cells, up to 1 G and what the draw's
/// pixels hold; a layer version 1 took before is still taken, however wide its tiles.
#[test]
fn streamed_layers_have_their_own_size_limits() {
    let past = empty_layer(5000, 5000, 16).unwrap();
    assert_eq!(ChunkedMap::decode(&past).unwrap().streamed().count(), 1);
    let err = ChunkedMap::load_whole(&past).unwrap_err();
    assert!(err.to_string().contains("too large to hold whole"), "{err}");
    let err = empty_layer(40_000, 40_000, 16).unwrap_err();
    assert!(err.to_string().contains("1600000000 cells"), "{err}");
    let err = empty_layer(17 << 20, 1, 128).unwrap_err();
    assert!(err.to_string().contains("pixels"), "{err}");
    let before = empty_layer(1 << 24, 1, 128).unwrap();
    assert!(ChunkedMap::decode(&before).is_ok());

    // The reader has the same limits: the table and the meta agree on a layer past them.
    let meta_len = u32::from_le_bytes(past[8..12].try_into().unwrap()) as usize;
    let text = std::str::from_utf8(&past[32..32 + meta_len]).unwrap();
    let wider = text
        .replace("width:5000", "width:9999")
        .replace("height:5000", "height:999999");
    let mut hostile = past[..32].to_vec();
    hostile[8..12].copy_from_slice(&(wider.len() as u32).to_le_bytes());
    hostile.extend_from_slice(wider.as_bytes());
    hostile.extend_from_slice(&past[32 + meta_len..]);
    let layer = 32 + wider.len();
    let hostile = poke(&hostile, layer + 4, &9999u32.to_le_bytes());
    let hostile = poke(&hostile, layer + 8, &999_999u32.to_le_bytes());
    let err = ChunkedMap::decode(&hostile).unwrap_err();
    assert!(err.to_string().contains("more than 1073741824"), "{err}");
}
