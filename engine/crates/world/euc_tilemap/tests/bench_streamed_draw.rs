//! `bench_streamed_draw_1080p`: one frame of a streamed map (TILE-05): `update` with nothing to
//! change, then both `visible_sets` passes, for a 1920 x 1080 view of 16 px tiles over a fully
//! resident map of four streamed layers of 1024 x 1024 cells in chunks of 32. The tilemap
//! spec's budget is a 1 ms target and a 4 ms hard limit; the perf gate judges the samples this
//! records. Run it by hand optimised:
//! `cargo test --release -p euc_tilemap --test bench_streamed_draw -- --ignored --nocapture`.

use euc_math::{Rng, StreamId};
use euc_reflect::settings::SettingValue;
use euc_tilemap::{
    write_chunked, ChunkOptions, ChunkedMap, DrawPass, MapLayer, MemoryChunkSource, PixelRect,
    StreamMargins, StreamedTileMap, TileLayer, TileMapAsset, TileSet, EMPTY_TILE,
    STREAM_MAX_REQUESTS,
};

const SIDE: u32 = 1024;
const VIEW: PixelRect = PixelRect::new(5000, 6000, 1920, 1080);

fn map() -> (StreamedTileMap, MemoryChunkSource, Vec<TileSet>) {
    let mut asset = TileMapAsset::new(16, 16, SIDE, SIDE);
    let mut set = TileSet::new("tiles", "tiles.png", 16, 16, 16, 256);
    set.flags = (0..256).map(|t| t % 3).collect();
    asset.tilesets = vec![set];
    let mut rng = Rng::stream(1, StreamId::from_name("bench_streamed_draw"));
    for (n, order) in [-1i16, 0, 0, 1].into_iter().enumerate() {
        let tiles = (0..SIDE * SIDE)
            .map(|_| {
                // The upper layers are sparse, as detail layers are.
                if n > 1 && rng.range_u32(0..4) != 0 {
                    EMPTY_TILE
                } else {
                    rng.range_u32(0..256) as u16
                }
            })
            .collect();
        let layer = TileLayer::new(SIDE, SIDE, tiles).unwrap();
        asset
            .map
            .push(MapLayer::new(format!("layer{n}"), layer, order));
    }
    let options = ChunkOptions {
        chunk_cells: 32,
        ..ChunkOptions::default()
    };
    let bytes = write_chunked(&asset, &options).unwrap();
    let chunked = ChunkedMap::decode(&bytes).unwrap();
    assert_eq!(chunked.streamed().count(), 4);
    let margins = StreamMargins {
        load_px: 64,
        unload_px: SIDE * 16,
    };
    let mut map = StreamedTileMap::new(chunked, margins).unwrap();
    assert!(map.apply_setting(STREAM_MAX_REQUESTS, &SettingValue::Int(256)));
    let mut source = MemoryChunkSource::new(bytes);
    let all = PixelRect::new(0, 0, SIDE * 16, SIDE * 16);
    for _ in 0..100 {
        map.update(&[all], (0, 0), &mut source);
    }
    let stats = map.stats();
    assert_eq!(stats.resident_chunks, 4 * 32 * 32, "{stats:?}");
    assert_eq!(stats.in_flight, 0);
    (map, source, asset.tilesets)
}

fn frame(map: &mut StreamedTileMap, source: &mut MemoryChunkSource, sets: &[TileSet]) -> usize {
    assert!(map.update(&[VIEW], (0, 0), source).is_empty());
    let below = map.visible_sets(sets, VIEW, (0, 0), 7, DrawPass::Below, Some(1));
    let above = map.visible_sets(sets, VIEW, (0, 0), 7, DrawPass::Above, Some(1));
    below.len() + above.len()
}

#[test]
fn the_bench_map_is_resident_and_draws_every_layer() {
    let (mut map, mut source, sets) = map();
    let drawn = frame(&mut map, &mut source, &sets);
    // 121 x 68 cells a layer under the view: two full layers and two sparse ones.
    let cells = 121 * 68;
    assert!(drawn > 2 * cells && drawn < 4 * cells, "{drawn}");
    assert!(!map.stats().over_budget);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_streamed_draw_1080p() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut map, mut source, sets) = map();
    euc_verify_harness::bench::measure("euc_tilemap::bench_streamed_draw_1080p", || {
        frame(&mut map, &mut source, &sets)
    });
}
