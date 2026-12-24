//! How many device reads a streamed map costs with its chunks laid out row by row, as `MTCH`
//! writes them, against Morton (Z) order (TILE-19). The same camera paths stream the same map
//! through `euc_io` twice, the second time with every chunk's offset moved to where Morton order
//! would put it, and the backend counts the reads after `euc_io` merged near ranges and the
//! bytes they span. For the sizes a joined world reaches (TILE-18) it also counts the frames that
//! drew before a chunk in view had arrived, on `euc_io`'s simulated devices and a logical clock.
//! Everything is counted, nothing timed, so the numbers are the same on every machine. Print the
//! tables with
//! `cargo test --release -p euc_tilemap --test chunk_layout_reads -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_io::{
    Io, IoConfig, IoError, IoSource, ReadBackend, ResidencyManager, SimClock, SimulatedBackend,
    SimulatedDevice, Vfs,
};
use euc_math::{Rng, StreamId};
use euc_tilemap::{
    write_chunked_from, ChunkKey, ChunkSource, ChunkedMap, IoChunkReads, IoChunks, LayerRef,
    MapLayer, PixelRect, StreamMargins, StreamedTileMap, TileLayer, TileMapAsset, TileSet,
    TileStreamStats,
};

const PATH: &str = "map.tilechunks";
/// `io.coalesce_gap_kb`'s default, and the merging of touching ranges only.
const GAPS_KB: [u64; 2] = [256, 0];
const TILE: u32 = 16;
/// Pixels the camera moves in a frame.
const SPEED: i32 = 12;
const FRAMES: usize = 1200;

/// A frame at 60 frames a second, in microseconds.
const FRAME_US: u64 = 16_667;

/// Serves ranges of one file and records each read's length. On a device, each read also says
/// when it ends.
struct Counted {
    bytes: Arc<Vec<u8>>,
    reads: Mutex<Vec<u64>>,
    device: Option<SimulatedBackend>,
    /// The end of the last read of each range: from, to, when.
    ends: Mutex<Vec<(u64, u64, u64)>>,
}

impl ReadBackend for Counted {
    fn read(&self, _: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError> {
        let IoSource::Path { offset, len, .. } = source else {
            return Err(IoError::NotFound("only ranges are read".into()));
        };
        let len = len.unwrap_or(0);
        self.reads.lock().unwrap().push(len);
        if let Some(device) = &self.device {
            let end = device.charge(len);
            self.ends
                .lock()
                .unwrap()
                .push((*offset, *offset + len, end));
        }
        Ok(self.bytes[*offset as usize..(*offset + len) as usize].to_vec())
    }
}

/// Chunks read and not yet handed over: where each is in the file, and its bytes once read.
#[derive(Default)]
struct Held {
    asked: BTreeMap<u32, u64>,
    read: BTreeMap<u32, (u64, Vec<u8>)>,
}

/// Chunk reads with each offset moved to its place in another layout. On a device, a chunk is
/// handed over once the read that brought it has ended.
struct Relaid<'a> {
    inner: IoChunks<'a>,
    moved: &'a BTreeMap<u64, u64>,
    backend: &'a Counted,
    held: &'a mut Held,
}

impl ChunkSource for Relaid<'_> {
    fn request(&mut self, id: u32, offset: u64, len: u32, urgent: bool) {
        self.held.asked.insert(id, self.moved[&offset]);
        self.inner.request(id, self.moved[&offset], len, urgent);
    }
    fn cancel(&mut self, id: u32) {
        self.held.asked.remove(&id);
        self.held.read.remove(&id);
        self.inner.cancel(id);
    }
    fn poll(&mut self, done: &mut Vec<(u32, Result<Vec<u8>, String>)>) {
        let Some(device) = &self.backend.device else {
            return self.inner.poll(done);
        };
        let mut read = Vec::new();
        self.inner.poll(&mut read);
        let ends = self.backend.ends.lock().unwrap();
        for (id, bytes) in read {
            let at = self.held.asked.remove(&id).unwrap();
            let within = |r: &&(u64, u64, u64)| (r.0..r.1).contains(&at);
            let end = ends.iter().rev().find(within).unwrap().2;
            self.held.read.insert(id, (end, bytes.unwrap()));
        }
        let now = device.clock().now_us();
        for (id, (_, bytes)) in self.held.read.extract_if(.., |_, r| r.0 <= now) {
            done.push((id, Ok(bytes)));
        }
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

/// A map of `layers` full tile layers of `w` by `h` cells. Which tile a cell holds does not
/// matter here, only where its chunk is.
fn chunked(w: u32, h: u32, chunk_cells: u16, flips: bool, layers: u16) -> Vec<u8> {
    let mut asset = TileMapAsset::new(TILE, TILE, w, h);
    asset.tilesets = vec![TileSet::new("t", "t.png", TILE, TILE, 4, 16)];
    let mut tiles = TileLayer::filled(0, 0, 1);
    (tiles.width, tiles.height) = (w, h);
    for _ in 0..layers {
        asset.map.push(MapLayer::new("ground", tiles.clone(), 0));
    }
    let streamed: Vec<_> = (0..layers).map(|i| (LayerRef::Tile(i), flips)).collect();
    write_chunked_from(&asset, &streamed, chunk_cells, &mut |chunk| {
        chunk.tiles.fill(1);
        Ok(())
    })
    .unwrap()
}

/// The camera's corner each frame, `speed` pixels at a time: along a row, down a column, along a diagonal, or wandering.
fn path(kind: &str, w: u32, h: u32, speed: i32) -> Vec<(i32, i32)> {
    let (max_x, max_y) = ((w * TILE) as i32 - 1920, (h * TILE) as i32 - 1080);
    let mut rng = Rng::stream(19, StreamId::from_name("chunk_layout"));
    let (mut x, mut y) = match kind {
        "across" => (0, max_y / 2),
        "down" => (max_x / 2, 0),
        "diagonal" => (0, 0),
        _ => (max_x / 2, max_y / 2),
    };
    let (mut dx, mut dy) = match kind {
        "across" => (speed, 0),
        "down" => (0, speed),
        _ => (speed, speed),
    };
    let mut out = Vec::new();
    for frame in 0..FRAMES {
        out.push((x, y));
        if kind == "wander" && frame % 60 == 0 {
            let turn = |r: u32| (r as i32 - 1) * speed;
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

fn stream(
    bytes: &Arc<Vec<u8>>,
    moved: &BTreeMap<u64, u64>,
    gap_kb: u64,
    path: &[(i32, i32)],
) -> Cost {
    let (stats, cost, _) = run(bytes, moved, gap_kb, path, None);
    assert_eq!((stats.failed, stats.visible_missing), (0, 0), "{stats:?}");
    cost
}

/// Streams a map along `path`, a frame a step, on a device or on one that takes no time. Gives
/// the last stats, the cost, and the frames after the first second that drew without a chunk in
/// view.
fn run(
    bytes: &Arc<Vec<u8>>,
    moved: &BTreeMap<u64, u64>,
    gap_kb: u64,
    path: &[(i32, i32)],
    device: Option<SimulatedDevice>,
) -> (TileStreamStats, Cost, usize) {
    let clock = Arc::new(SimClock::new());
    let backend = Arc::new(Counted {
        bytes: Arc::clone(bytes),
        reads: Mutex::new(Vec::new()),
        device: device.map(|d| SimulatedBackend::new(d, Arc::clone(&clock))),
        ends: Mutex::new(Vec::new()),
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
    let mut held = Held::default();
    let mut late = 0;
    for (frame, &(x, y)) in path.iter().enumerate() {
        // A frame's requests queue together, then are served.
        io.pause();
        let mut source = Relaid {
            inner: reads.with(&io),
            moved,
            backend: &backend,
            held: &mut held,
        };
        map.update(&[PixelRect::new(x, y, 1920, 1080)], (0, 0), &mut source);
        io.resume();
        late += usize::from(frame >= 60 && map.stats().visible_missing > 0);
        clock.advance(FRAME_US);
    }
    let served = backend.reads.lock().unwrap();
    let cost = Cost {
        reads: served.len() as u64,
        bytes: served.iter().sum(),
    };
    (map.stats(), cost, late)
}

/// Every chunk's row-major offset with itself, and with its offset under Morton order.
fn layouts(bytes: &[u8]) -> [BTreeMap<u64, u64>; 2] {
    let len = ChunkedMap::prefix_len(bytes).unwrap() as usize;
    let morton = morton_offsets(&ChunkedMap::decode(&bytes[..len]).unwrap());
    [morton.keys().map(|&at| (at, at)).collect(), morton]
}

/// The cost of row-major and of Morton order over the four paths.
fn compare((w, h, chunk, flips): (u32, u32, u16, bool), gap: u64) -> [Cost; 2] {
    let bytes = Arc::new(chunked(w, h, chunk, flips, 1));
    let [rows, morton] = layouts(&bytes);
    let mut line = format!("{w}x{h} chunk {chunk} flips {flips} gap {gap:3} KB:");
    let mut totals = [Cost::default(); 2];
    for kind in ["across", "down", "diagonal", "wander"] {
        let path = path(kind, w, h, SPEED);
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
        // Past the import's 16 M cells (TILE-18).
        (8192, 8192, 32, false),
        (16384, 4096, 32, false),
        (16384, 16384, 32, false),
        (16384, 16384, 64, false),
        (32768, 2048, 32, false),
        (8192, 8192, 32, true),
    ] {
        for gap in GAPS_KB {
            compare(map, gap);
        }
    }
}

/// The devices whose reads could arrive late, slowest first.
const DEVICES: [&str; 3] = ["hdd", "network_devkit", "sata_ssd"];

/// Frames drawn without a chunk in view over the four paths, row by row and in Morton order.
fn late(bytes: &Arc<Vec<u8>>, (w, h): (u32, u32), speed: i32, device: &str) -> [usize; 2] {
    let device = SimulatedDevice::preset(device);
    layouts(bytes).map(|layout| {
        ["across", "down", "diagonal", "wander"]
            .iter()
            .map(|kind| run(bytes, &layout, GAPS_KB[0], &path(kind, w, h, speed), device).2)
            .sum()
    })
}

/// TILE-18: across a layer whose rows of chunks are too long to merge, no read arrives late row by
/// row at the table's camera speed, on a hard disk or over a network. So `MTCH` keeps its order.
#[test]
fn a_wide_worlds_reads_arrive_in_time_row_by_row() {
    let (w, h) = (16384, 1024);
    let bytes = Arc::new(chunked(w, h, 32, false, 1));
    for device in ["hdd", "network_devkit"] {
        assert_eq!(late(&bytes, (w, h), SPEED, device)[0], 0, "{device}");
    }
}

/// The second table in TILE-18's build spec: late frames of 4,560.
#[test]
#[ignore = "prints the whole table: run it with --release -- --ignored --nocapture"]
fn late_reads_table() {
    for (w, h, chunk, layers) in [
        (4096, 4096, 32, 4),
        (8192, 8192, 32, 4),
        (16384, 16384, 32, 1),
        (16384, 4096, 32, 4),
        (16384, 4096, 64, 4),
    ] {
        let bytes = Arc::new(chunked(w, h, chunk, false, layers));
        for speed in [SPEED, 24, 48, 96] {
            let mut line = format!("{w}x{h} chunk {chunk} layers {layers} at {speed} px:");
            for device in DEVICES {
                let [rows, morton] = late(&bytes, (w, h), speed, device);
                line += &format!(" {device} {rows}/{morton}");
            }
            println!("{line}");
        }
    }
}
