//! Reading a chunked map's chunks (TILE-05): by byte range through `euc_io`, as virtual
//! textures read their pages, or from bytes in memory. Nothing here waits but
//! [`ChunkedMap::open`], which is for load time only.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_io::{
    Deadline, Io, IoPriority, IoRequest, IoSource, LoadingScope, RequestHandle, RequestStatus,
    StreamCategory,
};
use euc_math::{Rng, StreamId};

use crate::{ChunkedMap, TilemapError};

/// Tag on every chunk read, for the IO trace.
pub const TILE_CHUNK_TAG: &str = "tile.chunk";

/// Where a [`StreamedTileMap`](crate::StreamedTileMap) reads chunks: requests by the map's own
/// ids, cancels and polls. Nothing blocks.
pub trait ChunkSource {
    /// Starts reading `len` bytes at `offset`; `urgent` for a chunk a view shows now.
    fn request(&mut self, id: u32, offset: u64, len: u32, urgent: bool);
    /// Stops a read; its result is never polled.
    fn cancel(&mut self, id: u32);
    /// Pushes the reads that finished since the last poll onto `done`, in id order.
    fn poll(&mut self, done: &mut Vec<(u32, Result<Vec<u8>, String>)>);
}

fn range_request(path: &str, offset: u64, len: u64, priority: IoPriority) -> IoRequest {
    IoRequest {
        source: IoSource::Path {
            path: path.to_string(),
            offset,
            len: Some(len),
        },
        priority,
        deadline: Deadline::Asap,
        category: StreamCategory::World,
        tag: TILE_CHUNK_TAG.to_string(),
    }
}

/// The bytes of a finished read; `None` while it is queued, in flight, or waiting for bytes
/// fetched over HTTP.
fn finished(handle: &RequestHandle) -> Option<Result<Vec<u8>, String>> {
    match handle.status() {
        RequestStatus::Queued | RequestStatus::InFlight => None,
        RequestStatus::Done => Some(
            handle
                .take_bytes()
                .ok_or_else(|| "the read's bytes were taken".to_string()),
        ),
        RequestStatus::Failed(e) => Some(Err(e.to_string())),
        RequestStatus::Cancelled => Some(Err("cancelled".into())),
    }
}

/// The reads of one chunked map's file through `euc_io`: each a range of the path, from a
/// folder, a package or HTTP alike. It holds no [`Io`], since the game's content owns it: pass
/// it each frame with [`IoChunkReads::with`].
pub struct IoChunkReads {
    path: String,
    handles: BTreeMap<u32, RequestHandle>,
}

impl IoChunkReads {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            handles: BTreeMap::new(),
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Reads still in flight.
    pub fn in_flight(&self) -> usize {
        self.handles.len()
    }

    /// A [`ChunkSource`] over `io` for this frame.
    pub fn with<'a>(&'a mut self, io: &'a Io) -> IoChunks<'a> {
        IoChunks { reads: self, io }
    }
}

/// [`IoChunkReads`] with the frame's [`Io`].
pub struct IoChunks<'a> {
    reads: &'a mut IoChunkReads,
    io: &'a Io,
}

impl ChunkSource for IoChunks<'_> {
    fn request(&mut self, id: u32, offset: u64, len: u32, urgent: bool) {
        let priority = if urgent {
            IoPriority::Visible
        } else {
            IoPriority::Near
        };
        let handle = self.io.request(range_request(
            &self.reads.path,
            offset,
            u64::from(len),
            priority,
        ));
        if let Some(old) = self.reads.handles.insert(id, handle) {
            old.cancel();
        }
    }

    fn cancel(&mut self, id: u32) {
        if let Some(handle) = self.reads.handles.remove(&id) {
            handle.cancel();
        }
    }

    fn poll(&mut self, done: &mut Vec<(u32, Result<Vec<u8>, String>)>) {
        let mut ended = Vec::new();
        for (&id, handle) in &self.reads.handles {
            if let Some(result) = finished(handle) {
                ended.push(id);
                done.push((id, result));
            }
        }
        for id in ended {
            self.reads.handles.remove(&id);
        }
    }
}

/// A [`ChunkSource`] over a whole file in memory: for tests, and for maps held whole. Each read
/// finishes on the next poll, or, [`with_delays`](Self::with_delays), after a seeded number of
/// polls.
pub struct MemoryChunkSource {
    bytes: Arc<[u8]>,
    delays: Option<(Rng, u32)>,
    pending: BTreeMap<u32, (u64, u32, u32)>,
    failing: Vec<u64>,
    requested: Vec<(u64, u32, bool)>,
    cancelled: u64,
}

impl MemoryChunkSource {
    pub fn new(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self {
            bytes: bytes.into(),
            delays: None,
            pending: BTreeMap::new(),
            failing: Vec::new(),
            requested: Vec::new(),
            cancelled: 0,
        }
    }

    /// Each read waits 0 to `max_polls` polls more, drawn from `seed`.
    pub fn with_delays(mut self, seed: u64, max_polls: u32) -> Self {
        let rng = Rng::stream(seed, StreamId::from_name("euc_tilemap.memory_chunks"));
        self.delays = Some((rng, max_polls));
        self
    }

    /// Reads at `offset` fail from now on.
    pub fn fail_at(&mut self, offset: u64) {
        self.failing.push(offset);
    }

    /// Reads at `offset` succeed again.
    pub fn heal(&mut self, offset: u64) {
        self.failing.retain(|&o| o != offset);
    }

    /// Every read requested, in order: offset, length and whether it was urgent.
    pub fn requested(&self) -> &[(u64, u32, bool)] {
        &self.requested
    }

    /// Reads cancelled so far.
    pub fn cancelled(&self) -> u64 {
        self.cancelled
    }

    /// Reads requested and not yet polled.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }
}

impl ChunkSource for MemoryChunkSource {
    fn request(&mut self, id: u32, offset: u64, len: u32, urgent: bool) {
        let wait = match &mut self.delays {
            Some((rng, max)) => rng.range_u32(0..max.saturating_add(1)),
            None => 0,
        };
        self.requested.push((offset, len, urgent));
        self.pending.insert(id, (offset, len, wait));
    }

    fn cancel(&mut self, id: u32) {
        if self.pending.remove(&id).is_some() {
            self.cancelled += 1;
        }
    }

    fn poll(&mut self, done: &mut Vec<(u32, Result<Vec<u8>, String>)>) {
        let mut ended = Vec::new();
        for (&id, (offset, len, wait)) in &mut self.pending {
            if *wait > 0 {
                *wait -= 1;
                continue;
            }
            ended.push(id);
            let read = if self.failing.contains(offset) {
                Err(format!("the read at {offset} failed"))
            } else {
                offset
                    .checked_add(u64::from(*len))
                    .filter(|&end| end <= self.bytes.len() as u64)
                    .map(|end| self.bytes[*offset as usize..end as usize].to_vec())
                    .ok_or_else(|| format!("{len} bytes at {offset} run past the end"))
            };
            done.push((id, read));
        }
        for id in ended {
            self.pending.remove(&id);
        }
    }
}

/// The two reads that open a chunked map through `euc_io`: its header, then its header, meta
/// and tables. Nothing waits.
pub struct ChunkedMapOpen {
    path: String,
    header: Option<RequestHandle>,
    prefix: Option<RequestHandle>,
}

impl ChunkedMapOpen {
    /// Starts reading the header.
    pub fn start(io: &Io, path: &str) -> Self {
        let header = io.request(range_request(
            path,
            0,
            ChunkedMap::HEADER_BYTES as u64,
            IoPriority::Critical,
        ));
        Self {
            path: path.to_string(),
            header: Some(header),
            prefix: None,
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// The map's meta and tables once read; `None` while reads are in flight.
    pub fn poll(&mut self, io: &Io) -> Option<Result<ChunkedMap, TilemapError>> {
        if let Some(header) = &self.header {
            let bytes = finished(header)?;
            self.header = None;
            let len = match bytes
                .map_err(|e| TilemapError::Chunks(format!("{}: {e}", self.path)))
                .and_then(|b| ChunkedMap::prefix_len(&b))
            {
                Ok(len) => len,
                Err(e) => return Some(Err(e)),
            };
            self.prefix = Some(io.request(range_request(&self.path, 0, len, IoPriority::Critical)));
        }
        let prefix = self.prefix.as_ref()?;
        let bytes = finished(prefix)?;
        self.prefix = None;
        Some(
            bytes
                .map_err(|e| TilemapError::Chunks(format!("{}: {e}", self.path)))
                .and_then(|b| ChunkedMap::decode(&b)),
        )
    }
}

impl ChunkedMap {
    /// Reads the meta and tables of the chunked map at `path` through `io`, waiting for both
    /// reads. Load time only: a frame polls a [`ChunkedMapOpen`] instead.
    pub fn open(io: &Io, path: &str) -> Result<Self, TilemapError> {
        let scope = LoadingScope::begin(format!("tile chunks {path}"));
        let read = |offset: u64, len: u64| {
            io.request(range_request(path, offset, len, IoPriority::Critical))
                .wait(&scope)
                .map_err(|e| TilemapError::Chunks(format!("{path}: {e}")))
        };
        let header = read(0, Self::HEADER_BYTES as u64)?;
        let len = Self::prefix_len(&header)?;
        Self::decode(&read(0, len)?)
    }
}
