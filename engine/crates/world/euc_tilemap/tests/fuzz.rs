//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::collections::BTreeMap;

use euc_memory::CountingAllocator;
use euc_tilemap::{
    write_chunked, ChunkOptions, ChunkSource, ChunkedMap, DrawPass, MapLayer, MapObject,
    MemoryChunkSource, ObjectLayer, ObjectShape, PixelRect, PropertyValue, StreamMargins,
    StreamedTileMap, TileLayer, TileMapAsset, TileSet, ValueLayer, EMPTY_TILE, FLIP_X,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn sheet(name: &str) -> TileSet {
    TileSet::new(name, format!("{name}.png"), 8, 8, 4, 8)
}

/// A map with two tile sets, two tile layers (one flipped), an object layer and a value layer.
fn rich_map() -> TileMapAsset {
    let mut asset = TileMapAsset::new(8, 8, 2, 1);
    asset.tilesets = vec![sheet("a"), sheet("b")];
    let mut ground = MapLayer::new(
        "ground",
        TileLayer::new(2, 1, vec![1, EMPTY_TILE]).unwrap(),
        0,
    );
    ground
        .properties
        .insert("depth".into(), PropertyValue::Float(0.5));
    asset.map.push(ground);
    let mut second = MapLayer::new("top", TileLayer::filled(2, 1, EMPTY_TILE), 1);
    second.tileset = 1;
    second.tiles.set(1, 0, 7);
    second.tiles.set_flip(1, 0, FLIP_X);
    asset.map.push(second);
    let mut objects = ObjectLayer::new("things", 0);
    objects.objects.push(MapObject::new(
        4,
        "marker",
        1.0,
        2.0,
        ObjectShape::Tile {
            set: 1,
            tile: 3,
            flip: 0,
            width: 8.0,
            height: 8.0,
        },
    ));
    objects.objects.push(MapObject::new(
        5,
        "wall",
        0.0,
        0.0,
        ObjectShape::Polygon {
            points: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)],
        },
    ));
    asset.map.push_objects(objects);
    asset.values.push(ValueLayer {
        name: "walls".into(),
        width: 2,
        height: 1,
        cell_width: 8,
        cell_height: 8,
        offset: (0, 0),
        values: vec![0, 3],
        hidden: false,
        properties: BTreeMap::new(),
    });
    asset
        .properties
        .insert("title".into(), PropertyValue::Text("x".into()));
    asset
}

fn read_map(bytes: &[u8]) -> Result<TileMapAsset, String> {
    let text = std::str::from_utf8(bytes).map_err(|err| err.to_string())?;
    TileMapAsset::from_ron(text).map_err(|err| err.to_string())
}

fn read_set(bytes: &[u8]) -> Result<TileSet, String> {
    let text = std::str::from_utf8(bytes).map_err(|err| err.to_string())?;
    TileSet::from_ron(text).map_err(|err| err.to_string())
}

/// A chunked map (TILE-05): every layer of the rich map streamed, in chunks of 16 cells.
fn chunked_seed() -> Vec<u8> {
    let mut asset = rich_map();
    asset.width = 40;
    asset.height = 20;
    let mut ground = TileLayer::filled(40, 20, EMPTY_TILE);
    for i in 0..400 {
        ground.set(i % 40, i / 40 + 5, (i % 8) as u16);
        ground.set_flip(i % 40, i / 40 + 5, (i % 8) as u8);
    }
    asset.map.layers[0].tiles = ground;
    asset.values[0].width = 40;
    asset.values[0].height = 20;
    asset.values[0].values = (0..800).map(|i| (i % 5) as u8).collect();
    let options = ChunkOptions {
        chunk_cells: 16,
        min_layer_cells: 2,
    };
    write_chunked(&asset, &options).unwrap()
}

/// What a game does with a chunked map: reads its prefix, streams it whole and draws it.
fn read_chunks(bytes: &[u8]) {
    let Ok(len) = ChunkedMap::prefix_len(bytes) else {
        return;
    };
    let Some(prefix) = bytes.get(..len as usize) else {
        return;
    };
    let Ok(map) = ChunkedMap::decode(prefix) else {
        return;
    };
    // Only small maps are filled in whole: an empty chunk takes no bytes, so a map's cells
    // are not bounded by its file's length (the import's limits bound them).
    let cells: u64 = map
        .streamed()
        .map(|l| u64::from(l.width) * u64::from(l.height))
        .sum();
    if cells > 1 << 16 {
        return;
    }
    if let Ok(asset) = ChunkedMap::load_whole(bytes) {
        assert!(asset.validate().is_ok());
    }
    let margins = StreamMargins {
        load_px: 0,
        unload_px: 0,
    };
    let Ok(mut streamed) = StreamedTileMap::new(map, margins) else {
        return;
    };
    let view = PixelRect::new(-8, -8, 400, 400);
    let mut source = MemoryChunkSource::new(bytes.to_vec());
    for _ in 0..3 {
        streamed.update(&[view], (0, 0), &mut source as &mut dyn ChunkSource);
    }
    let sets = streamed.map().asset().tilesets.clone();
    for pass in [DrawPass::Below, DrawPass::Above] {
        let _ = streamed.visible_sets(&sets, view, (0, 0), 3, pass, Some(1));
    }
    let _ = streamed.value_cells(0, (0, 0), (16, 16), 1);
}

#[test]
fn fuzz_decoders() {
    let maps = vec![
        TileMapAsset::new(16, 16, 0, 0).to_ron().into_bytes(),
        rich_map().to_ron().into_bytes(),
    ];
    let mut animated = sheet("anim");
    animated.flags = vec![0, 1, 3];
    animated.margin = 1;
    animated.spacing = 2;
    let sets: Vec<Vec<u8>> = [sheet("a"), animated]
        .iter()
        .map(|set| ron::to_string(set).unwrap().into_bytes())
        .collect();
    for seed in &maps {
        assert!(read_map(seed).is_ok());
    }
    for seed in &sets {
        assert!(read_set(seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("tilemap_asset", maps, |bytes| {
            round_trip(bytes, read_map, |map| map.to_ron().into_bytes());
            // What a game does with a loaded map: draws a view of it and reads its grids.
            if let Ok(map) = read_map(bytes) {
                let view = PixelRect::new(-8, -8, 64, 64);
                for pass in [DrawPass::Below, DrawPass::Above] {
                    let _ = map
                        .map
                        .visible_sets(&map.tilesets, view, (0, 0), 3, pass, Some(1));
                }
                for value in &map.values {
                    let _ = value.to_cell_grid();
                }
            }
        }))
        .target(Target::new("tilemap_tileset", sets, |bytes| {
            round_trip(bytes, read_set, |set| {
                ron::to_string(set).unwrap().into_bytes()
            });
            if let Ok(set) = read_set(bytes) {
                for tile in [0, 1, 7, u16::MAX] {
                    let _ = (set.source_rect(tile), set.flags(tile));
                }
            }
        }))
        .target(Target::new(
            "tilemap_chunks",
            vec![chunked_seed()],
            read_chunks,
        ))
        .run_or_panic();
}
