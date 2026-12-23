//! How many device reads a streamed map costs with its chunks laid out row by row, as `MTCH`
//! writes them, against Morton (Z) order (TILE-19). The same camera paths stream the same map
//! through `euc_io` twice, the second time with every chunk's offset moved to where Morton order
//! would put it, and the backend counts the reads after `euc_io` merged near ranges and the
//! bytes they span. Everything is counted, nothing timed, so the numbers are the same on every
//! machine. Print the table with
//! `cargo test -p euc_tilemap --test chunk_layout_reads -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_io::{Io, IoConfig, IoError, IoSource, ReadBackend, ResidencyManager, Vfs};
use euc_math::{Rng, StreamId};
use euc_tilemap::{
    write_chunked, ChunkKey, ChunkOptions, ChunkSource, ChunkedMap, IoChunkReads, IoChunks,
    MapLayer, PixelRect, StreamMargins, StreamedTileMap, TileLayer, TileMapAsset, TileSet,
};

const PATH: &str = "map.tilechunks";
/// `io.coalesce_gap_kb`'s default, and the merging of touching ranges only.
const GAPS_KB: [u64; 2] = [256, 0];
const TILE: u32 = 16;
/// Pixels the camera moves in a frame.
const SPEED: i32 = 12;
const FRAMES: usize = 1200;

/// Serves ranges of one file and records each read's length.
struct Counted {
    bytes: Vec<u8>,
    reads: Mutex<Vec<u64>>,
}

impl ReadBackend for Counted {
    fn read(&self, _: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError> {
        let IoSource::Path { offset, len, .. } = source else {
            return Err(IoError::NotFound("only ranges are read".into()));
        };
        let len = len.unwrap_or(0);
        self.reads.lock().unwrap().push(len);
        Ok(self.bytes[*offset as usize..(*offset + len) as usize].to_vec())
    }
}

/// Chunk reads with each offset moved to its place in another layout.
struct Relaid<'a> {
    inner: IoChunks<'a>,
    moved: &'a BTreeMap<u64, u64>,
}

impl ChunkSource for Relaid<'_> {
    fn request(&mut self, id: u32, offset: u64, len: u32, urgent: bool) {
        self.inner.request(id, self.moved[&offset], len, urgent);
    }
    fn cancel(&mut self, id: u32) {
        self.inner.cancel(id);
    }
    fn poll(&mut self, done: &mut Vec<(u32, Result<Vec<u8>, String>)>) {
        self.inner.poll(done);
    }
}

fn morton(x: u32, y: u32) -> u64 {
    (0..32).fold(0, |z, bit| {
        z | u64::from(x >> bit & 1) << (2 * bit) | u64::from(y >> bit & 1) << (2 * bit + 1)
    })
}

/// Every chunk's row-major offset with its offset under Morton order within its layer.
fn morton_offsets(map: &ChunkedMap) -> BTreeMap<u64, u64> {
    let mut out = BTreeMap::new();
    for layer in map.streamed() {
        let mut chunks = Vec::new();
        for cy in 0..layer.chunks.1 {
            for cx in 0..layer.chunks.0 {
                let key = ChunkKey {
                    layer: layer.layer,
                    chunk: (cx, cy),
                };
                chunks.push((morton(cx, cy), map.chunk_range(key).unwrap()));
            }
        }
        let mut at = chunks[0].1 .0;
        chunks.sort();
        for (_, (offset, len)) in chunks {
            out.insert(offset, at);
            at += u64::from(len);
        }
    }
    out
}

/// A map of `w` by `h` cells with one full tile layer. Which tile a cell holds does not matter
/// here, only where its chunk is.
fn chunked(w: u32, h: u32, chunk_cells: u16, flips: bool) -> Vec<u8> {
    let mut asset = TileMapAsset::new(TILE, TILE, w, h);
    asset.tilesets = vec![TileSet::new("t", "t.png", TILE, TILE, 4, 16)];
    let mut tiles = TileLayer::filled(w, h, 1);
    if flips {
        tiles.flips = vec![0; tiles.tiles.len()];
    }
    asset.map.push(MapLayer::new("ground", tiles, 0));
    let options = ChunkOptions {
        chunk_cells,
        min_layer_cells: 1,
    };
    write_chunked(&asset, &options).unwrap()
}

/// The camera's corner each frame: along a row, down a column, along a diagonal, or wandering.
fn path(kind: &str, w: u32, h: u32) -> Vec<(i32, i32)> {
    let (max_x, max_y) = ((w * TILE) as i32 - 1920, (h * TILE) as i32 - 1080);
    let mut rng = Rng::stream(19, StreamId::from_name("chunk_layout"));
    let (mut x, mut y) = match kind {
        "across" => (0, max_y / 2),
        "down" => (max_x / 2, 0),
        "diagonal" => (0, 0),
        _ => (max_x / 2, max_y / 2),
    };
    let (mut dx, mut dy) = match kind {
        "across" => (SPEED, 0),
        "down" => (0, SPEED),
        _ => (SPEED, SPEED),
    };
    let mut out = Vec::new();
    for frame in 0..FRAMES {
        out.push((x, y));
        if kind == "wander" && frame % 60 == 0 {
            let turn = |r: u32| (r as i32 - 1) * SPEED;
            (dx, dy) = (turn(rng.range_u32(0..3)), turn(rng.range_u32(0..3)));
        }
        // Turn back at an edge.
        if x + dx < 0 || x + dx > max_x {
            dx = -dx;
        }
        if y + dy < 0 || y + dy > max_y {
            dy = -dy;
        }
        (x, y) = ((x + dx).clamp(0, max_x), (y + dy).clamp(0, max_y));
    }
    out
}

/// Device reads and the bytes they span.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cost {
    reads: u64,
    bytes: u64,
}

impl std::ops::AddAssign for Cost {
    fn add_assign(&mut self, other: Self) {
        self.reads += other.reads;
        self.bytes += other.bytes;
    }
}

fn stream(bytes: &[u8], moved: &BTreeMap<u64, u64>, gap_kb: u64, path: &[(i32, i32)]) -> Cost {
    let backend = Arc::new(Counted {
        bytes: bytes.to_vec(),
        reads: Mutex::new(Vec::new()),
    });
    let config = IoConfig {
        coalesce_gap_bytes: gap_kb * 1024,
        ..IoConfig::default()
    };
    // Inline: no threads, so which reads are queued together never varies.
    let io = Io::inline(
        Arc::new(Vfs::new()),
        Arc::new(ResidencyManager::new([1 << 30; 7])),
        config,
    )
    .with_backend(Box::new(Arc::clone(&backend)));
    let margins = StreamMargins {
        load_px: 256,
        unload_px: 768,
    };
    let mut map = StreamedTileMap::new(ChunkedMap::decode(bytes).unwrap(), margins).unwrap();
    let mut reads = IoChunkReads::new(PATH);
    for &(x, y) in path {
        // A frame's requests queue together, then are served.
        io.pause();
        let mut source = Relaid {
            inner: reads.with(&io),
            moved,
        };
        map.update(&[PixelRect::new(x, y, 1920, 1080)], (0, 0), &mut source);
        io.resume();
    }
    let stats = map.stats();
    assert_eq!((stats.failed, stats.visible_missing), (0, 0), "{stats:?}");
    let served = backend.reads.lock().unwrap();
    Cost {
        reads: served.len() as u64,
        bytes: served.iter().sum(),
    }
}

/// The cost of row-major and of Morton order over the four paths.
fn compare((w, h, chunk, flips): (u32, u32, u16, bool), gap: u64) -> [Cost; 2] {
    let bytes = chunked(w, h, chunk, flips);
    let morton = morton_offsets(&ChunkedMap::decode(&bytes).unwrap());
    let rows: BTreeMap<u64, u64> = morton.keys().map(|&at| (at, at)).collect();
    let mut line = format!("{w}x{h} chunk {chunk} flips {flips} gap {gap:3} KB:");
    let mut totals = [Cost::default(); 2];
    for kind in ["across", "down", "diagonal", "wander"] {
        let path = path(kind, w, h);
        let got = [&rows, &morton].map(|m| stream(&bytes, m, gap, &path));
        line += &format!(" {kind} {}/{}", got[0].reads, got[1].reads);
        totals[0] += got[0];
        totals[1] += got[1];
    }
    println!(
        "{line}; all {}/{} reads, {:.1}/{:.1} MB",
        totals[0].reads,
        totals[1].reads,
        totals[0].bytes as f64 / 1e6,
        totals[1].bytes as f64 / 1e6
    );
    totals
}

/// Why the layout is row by row: it costs fewer reads than Morton order while a row of chunks
/// fits in the merge gap, and with no merging across gaps at all.
#[test]
fn row_major_costs_fewer_reads_than_morton() {
    for map in [(1024, 1024, 32, false), (2048, 2048, 32, true)] {
        for gap in GAPS_KB {
            let [rows, morton] = compare(map, gap);
            assert!(rows.reads < morton.reads, "{map:?} gap {gap}");
        }
    }
}

/// Its limit: past the merge gap, the rows of chunks under a view no longer merge, and Morton
/// order would cost fewer reads.
#[test]
fn a_row_wider_than_the_merge_gap_costs_more_reads_than_morton() {
    let wide = (8192, 512, 32, false);
    let [rows, morton] = compare(wide, GAPS_KB[0]);
    assert!(rows.reads > morton.reads, "{rows:?} {morton:?}");
    let [rows, morton] = compare(wide, GAPS_KB[1]);
    assert!(rows.reads < morton.reads, "{rows:?} {morton:?}");
}

/// The table in TILE-19's build spec.
#[test]
#[ignore = "prints the whole table: run it with -- --ignored --nocapture"]
fn chunk_layout_table() {
    for map in [
        (512, 512, 32, false),
        (1024, 1024, 32, false),
        (2048, 2048, 32, false),
        (4096, 4096, 32, false),
        (2048, 2048, 32, true),
        (4096, 4096, 32, true),
        (1024, 8192, 32, false),
        (8192, 1024, 32, false),
        (4096, 4096, 16, false),
        (4096, 4096, 64, false),
    ] {
        for gap in GAPS_KB {
            compare(map, gap);
        }
    }
}
