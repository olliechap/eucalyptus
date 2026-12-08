//! The `.mreplay` container, versions 1 and 2 (REPL-09, REPL-41): a header, chunks of zstd
//! blocks, and a trailing index. It names no server or client type, so it can move to a crate of its own if a tool
//! ever needs the container without the runtime.
//!
//! ```text
//! file    = header chunk* [index]
//! header  = "MRPL" version:u16 wire_version:u16 registry_schema_hash:u64 class_table_hash:u64
//!           tick_rate:u16 ring_ticks:u16 chunk_ticks:u32 map:u128 start_tick:u64 replay_id:u128
//!           build_len:u8 build_id:[u8; build_len] [sources]
//! sources = count:u16 (id:u64 name_len:u8 name:[u8; name_len])*   (version 2 only; ids ascending)
//! chunk   = "MRCK" first_tick:u64 tick_count:u32 byte_len:u32 block*      (byte_len of the blocks)
//! block   = raw_len:u32 comp_len:u32 frame:[u8; comp_len]                 (one zstd frame)
//! index   = "MRIX" count:u32 (first_tick:u64 offset:u64)* index_offset:u64 "MRND"
//! ```
//!
//! A recording with a keyframe source (REPL-41) writes version 2, whose header ends with the
//! sources' ids and names; one without writes version 1, which has no `sources`, byte for byte
//! as before. A reader accepts both.
//!
//! Every integer is little-endian. A chunk's blocks decompress to one stream of tick records,
//! cut every [`BLOCK_BYTES`] wherever that falls:
//!
//! ```text
//! tick    = tick:u64 count:u32 message*
//! message = tag:u8 len:u32 bytes:[u8; len]
//! ```
//!
//! A chunk is written whole, after its last tick, so a file cut anywhere holds complete chunks
//! and at most one partial one: [`layout`] finds them by scanning when the index is missing or
//! wrong, and says so.
//!
//! **Writing.** The tick thread only appends bytes to a buffer and hands full buffers to a writer
//! thread, which cuts the blocks, compresses them and writes. The cut points depend only on the
//! stream, so the file's bytes do not depend on when buffers are handed over.
//!
//! **Reading.** [`Cursor`] decompresses one block at a time into a rolling buffer that holds at
//! most one message, so a small hostile file cannot make it allocate more than a block and a
//! message it really contains. A block's stated size is checked against [`MAX_BLOCK_BYTES`] and
//! against its zstd frame's header before the output is allocated.

use std::io::Write;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use euc_compress::{compress_zstd, zstd_frame_content_size, BlockDecoder};

use crate::ReplicationError;

pub(crate) const MAGIC: [u8; 4] = *b"MRPL";
pub(crate) const CHUNK_MAGIC: [u8; 4] = *b"MRCK";
pub(crate) const INDEX_MAGIC: [u8; 4] = *b"MRIX";
pub(crate) const END_MAGIC: [u8; 4] = *b"MRND";

/// The container's version for a recording without keyframe sources. A reader accepts it and
/// `REPLAY_FORMAT_VERSION_HOOKED`, and refuses any other.
pub const REPLAY_FORMAT_VERSION: u16 = 1;
/// The container's version for a recording with keyframe sources (REPL-41): the header names
/// them. The newest this reader accepts.
pub const REPLAY_FORMAT_VERSION_HOOKED: u16 = 2;
/// Where the writer cuts a chunk's stream into blocks.
pub const BLOCK_BYTES: usize = 32 * 1024;
/// The largest block a reader accepts, decompressed.
pub const MAX_BLOCK_BYTES: usize = 64 * 1024;
/// The longest `build_id`, in bytes.
pub const MAX_BUILD_ID_BYTES: usize = 64;
/// The most ticks a chunk holds: ten seconds at 240 Hz.
pub const MAX_CHUNK_TICKS: u32 = 2400;
/// The most messages a tick record holds: a keyframe's `Spawn` for every entity and their
/// snapshots, with room.
pub const MAX_TICK_MESSAGES: u32 = 1 << 22;
/// The longest recorded message: the live channels' limit, which the apply path was written for.
pub const MAX_REPLAY_MESSAGE_BYTES: usize = euc_transport::MAX_MESSAGE_BYTES;
/// zstd level of a live recording.
pub(crate) const LEVEL: u8 = 3;
/// Buffers the tick thread and the writer pass between them at the start. With all of them at
/// the writer, the writer has fallen behind. The writer adds more as it learns the stream's rate,
/// until they hold the recording's headroom in seconds (REPL-36).
const POOL: usize = 8;
/// The most buffers a recording's pool grows to. Each waits in the pool at
/// `BUFFER_BYTES` (REPL-43), so the pool holds at most 64 MiB of capacity; a buffer is handed
/// over once it holds a block, so that is about 32 MiB of raw stream. A buffer the tick thread
/// grew for a large tick, and buffers the writer has not yet written, are the stream's own bytes,
/// at most the headroom's worth before a Stop-mode recording stops.
pub const MAX_POOL_BUFFERS: usize = 1024;
/// The capacity of a buffer in the pool: two blocks, so a tick that ends past one block still
/// fits without growing it.
const BUFFER_BYTES: usize = 2 * BLOCK_BYTES;
/// `repl.replay.headroom_s`' default: how long a stalled sink may hold the writer before the
/// recording stops (REPL-36).
pub const REPLAY_HEADROOM_S: u16 = 5;
/// `repl.replay.headroom_s`' range.
pub const REPLAY_HEADROOM_S_RANGE: std::ops::RangeInclusive<u16> = 1..=60;

/// Buffers that hold `headroom_s` seconds of a stream of `rate` raw bytes a second, plus the
/// one the tick thread is filling: at least [`POOL`], at most [`MAX_POOL_BUFFERS`].
pub(crate) fn pool_for(headroom_s: u16, rate: f64) -> usize {
    let held = (f64::from(headroom_s) * rate / BLOCK_BYTES as f64).ceil();
    let held = if held.is_finite() {
        held as usize
    } else {
        MAX_POOL_BUFFERS
    };
    (held + 1).clamp(POOL, MAX_POOL_BUFFERS)
}

/// Puts `buffer` in the pool, its capacity counted in before the tick thread can take it out.
/// `false`, and the buffer dropped, when the pool is full.
fn put(shared: &Shared, pool: &SyncSender<Vec<u8>>, buffer: Vec<u8>) -> bool {
    let bytes = buffer.capacity() as u64;
    shared.pool_bytes.fetch_add(bytes, Ordering::AcqRel);
    let put = pool.try_send(buffer).is_ok();
    if !put {
        shared.pool_bytes.fetch_sub(bytes, Ordering::AcqRel);
    }
    put
}

const CHUNK_HEADER: usize = 20;
const HEADER_FIXED: usize = 4 + 2 + 2 + 8 + 8 + 2 + 2 + 4 + 16 + 8 + 16 + 1;

fn format(what: &str) -> ReplicationError {
    ReplicationError::ReplayFormat(what.to_string())
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut v = [0u8; 8];
    v.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(v)
}

fn u128_at(b: &[u8], at: usize) -> u128 {
    let mut v = [0u8; 16];
    v.copy_from_slice(&b[at..at + 16]);
    u128::from_le_bytes(v)
}

/// A replay file's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayHeader {
    /// The replication wire version of the recorded messages.
    pub wire_version: u16,
    pub registry_schema_hash: u64,
    pub class_table_hash: u64,
    pub tick_rate: u16,
    /// The server's `repl.ring_ticks`: how far back a delta's baseline may be.
    pub ring_ticks: u16,
    /// Ticks between keyframes.
    pub chunk_ticks: u32,
    /// The map's asset id, as its 128 bits.
    pub map: u128,
    pub start_tick: u64,
    /// Given by the host; opaque. Never derived from an account, a session or an address.
    pub replay_id: u128,
    pub build_id: String,
    /// The keyframe sources the recording wrote, `(id, name)` in ascending id order
    /// (REPL-41). Empty for a version 1 file.
    pub keyframe_sources: Vec<(u64, String)>,
}

impl ReplayHeader {
    /// The version this header is written as: 2 with keyframe sources, else 1.
    pub fn format_version(&self) -> u16 {
        if self.keyframe_sources.is_empty() {
            REPLAY_FORMAT_VERSION
        } else {
            REPLAY_FORMAT_VERSION_HOOKED
        }
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) -> Result<(), ReplicationError> {
        let build = self.build_id.as_bytes();
        if build.len() > MAX_BUILD_ID_BYTES {
            return Err(format("a build id over 64 bytes"));
        }
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&self.format_version().to_le_bytes());
        out.extend_from_slice(&self.wire_version.to_le_bytes());
        out.extend_from_slice(&self.registry_schema_hash.to_le_bytes());
        out.extend_from_slice(&self.class_table_hash.to_le_bytes());
        out.extend_from_slice(&self.tick_rate.to_le_bytes());
        out.extend_from_slice(&self.ring_ticks.to_le_bytes());
        out.extend_from_slice(&self.chunk_ticks.to_le_bytes());
        out.extend_from_slice(&self.map.to_le_bytes());
        out.extend_from_slice(&self.start_tick.to_le_bytes());
        out.extend_from_slice(&self.replay_id.to_le_bytes());
        out.push(build.len() as u8);
        out.extend_from_slice(build);
        if self.keyframe_sources.is_empty() {
            return Ok(());
        }
        let count = u16::try_from(self.keyframe_sources.len())
            .map_err(|_| format("over 65535 keyframe sources"))?;
        out.extend_from_slice(&count.to_le_bytes());
        let mut last = None;
        for (id, name) in &self.keyframe_sources {
            if name.is_empty()
                || name.len() > super::keyframe::MAX_KEYFRAME_HOOK_NAME_BYTES
                || last.is_some_and(|l| *id <= l)
            {
                return Err(format("a keyframe source table out of order or misnamed"));
            }
            last = Some(*id);
            out.extend_from_slice(&id.to_le_bytes());
            out.push(name.len() as u8);
            out.extend_from_slice(name.as_bytes());
        }
        Ok(())
    }

    /// The header and its length. Refuses a wrong magic, a version other than 1 and 2
    /// (`ReplayVersion`), a cut header, a chunk length of zero or over [`MAX_CHUNK_TICKS`], a
    /// build id that is too long or not UTF-8, and in version 2 a source table that is empty,
    /// out of order, cut, not UTF-8, not `module::Name` or whose id is not its name's.
    pub(crate) fn decode(b: &[u8]) -> Result<(Self, usize), ReplicationError> {
        Self::decode_up_to(b, REPLAY_FORMAT_VERSION_HOOKED)
    }

    /// [`Self::decode`] as a reader that knows versions up to `newest` would: `newest` 1 is a
    /// reader from before REPL-41, which refuses a hooked file here, at `open`, by its version.
    pub(crate) fn decode_up_to(b: &[u8], newest: u16) -> Result<(Self, usize), ReplicationError> {
        if b.len() < 6 || b[..4] != MAGIC {
            return Err(format("not a replay file"));
        }
        let version = u16_at(b, 4);
        if version == 0 || version > newest {
            return Err(ReplicationError::ReplayVersion {
                what: "container",
                local: u32::from(newest),
                found: u32::from(version),
            });
        }
        if b.len() < HEADER_FIXED {
            return Err(format("a cut header"));
        }
        let build_len = usize::from(b[HEADER_FIXED - 1]);
        if build_len > MAX_BUILD_ID_BYTES {
            return Err(format("a build id over 64 bytes"));
        }
        let Some(build) = b.get(HEADER_FIXED..HEADER_FIXED + build_len) else {
            return Err(format("a cut header"));
        };
        let build_id = std::str::from_utf8(build)
            .map_err(|_| format("a build id that is not UTF-8"))?
            .to_string();
        let mut at = HEADER_FIXED + build_len;
        let mut keyframe_sources = Vec::new();
        if version >= REPLAY_FORMAT_VERSION_HOOKED {
            let cut = || format("a cut header");
            let count = b.get(at..at + 2).ok_or_else(cut)?;
            let count = u16::from_le_bytes([count[0], count[1]]);
            at += 2;
            if count == 0 {
                return Err(format("a version 2 header with no keyframe source"));
            }
            for _ in 0..count {
                let head = b.get(at..at + 9).ok_or_else(cut)?;
                let id = u64_at(head, 0);
                let len = usize::from(head[8]);
                at += 9;
                let name = b.get(at..at + len).ok_or_else(cut)?;
                at += len;
                let name = std::str::from_utf8(name)
                    .map_err(|_| format("a keyframe source name that is not UTF-8"))?;
                // The `module::Name` rule registration applies (VOX-16), so a name that
                // reaches a log or an error is printable.
                if super::keyframe::check_name(name).is_err() {
                    return Err(format("a keyframe source name that is not `module::Name`"));
                }
                if super::keyframe::keyframe_hook_id(name) != id {
                    return Err(format("a keyframe source whose id is not its name's"));
                }
                if keyframe_sources
                    .last()
                    .is_some_and(|(last, _): &(u64, String)| id <= *last)
                {
                    return Err(format("keyframe sources out of order"));
                }
                keyframe_sources.push((id, name.to_string()));
            }
        }
        let header = ReplayHeader {
            wire_version: u16_at(b, 6),
            registry_schema_hash: u64_at(b, 8),
            class_table_hash: u64_at(b, 16),
            tick_rate: u16_at(b, 24),
            ring_ticks: u16_at(b, 26),
            chunk_ticks: u32_at(b, 28),
            map: u128_at(b, 32),
            start_tick: u64_at(b, 48),
            replay_id: u128_at(b, 56),
            build_id,
            keyframe_sources,
        };
        if header.chunk_ticks == 0 || header.chunk_ticks > MAX_CHUNK_TICKS {
            return Err(format("a chunk length of zero or over 2400 ticks"));
        }
        Ok((header, at))
    }
}

/// What a finished recording wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplayManifest {
    pub replay_id: u128,
    pub start_tick: u64,
    /// From the first recorded tick to the last, inclusive; 0 when nothing was recorded.
    pub duration_ticks: u64,
    /// Tick records written.
    pub ticks: u64,
    pub chunks: u32,
    /// The file's length.
    pub bytes: u64,
    /// The tick records before compression, and the share of them that is keyframe messages.
    pub raw_bytes: u64,
    pub keyframe_raw_bytes: u64,
}

enum Job {
    /// A full buffer, and the ticks recorded when it was handed over, so the writer sizes the
    /// pool from the stream it has been given and not from a tick count read apart from it.
    Data {
        data: Vec<u8>,
        ticks: u64,
    },
    EndChunk {
        first_tick: u64,
        ticks: u32,
    },
    Finish,
}

#[derive(Default)]
struct Shared {
    failed: AtomicBool,
    error: Mutex<Option<String>>,
    /// Jobs the writer has finished.
    done: AtomicU64,
    /// In Wait mode, the thread that started the recording, the tick thread, which the writer
    /// unparks after returning a buffer and as it ends, so a hand-over wakes at once (REPL-40).
    /// Unset in Stop mode, which never parks.
    waiter: std::sync::OnceLock<std::thread::Thread>,
    /// Buffers in the pool, the writer's additions included, and buffers the writer returned.
    buffers: AtomicU64,
    returned: AtomicU64,
    /// The capacity of the buffers waiting in the pool, in bytes: the writer adds a buffer's as
    /// it puts it in, the tick thread takes it off as it takes the buffer out (REPL-43).
    pool_bytes: AtomicU64,
    /// The buffers the stream's recent rate needs, set by the writer; 0 until it knows. The tick
    /// thread drops idle buffers past it at a hand-over (REPL-43 review).
    want: AtomicU64,
}

impl Shared {
    fn fail(&self, why: String) {
        if let Ok(mut e) = self.error.lock()
            && e.is_none()
        {
            *e = Some(why);
        }
        self.failed.store(true, Ordering::Release);
    }

    fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }
}

/// Unparks the tick thread when dropped, as the writer thread ends (REPL-40).
struct Wake(Arc<Shared>);

impl Drop for Wake {
    fn drop(&mut self) {
        if let Some(t) = self.0.waiter.get() {
            t.unpark();
        }
    }
}

struct Totals {
    chunks: u32,
    bytes: u64,
}

/// The tick thread's side of a recording: appends tick records and hands them to the writer
/// thread. Nothing here compresses or does IO.
pub(crate) struct ChunkWriter {
    buf: Vec<u8>,
    count_at: usize,
    count: u32,
    in_tick: bool,
    tx: Option<SyncSender<Job>>,
    pool: Receiver<Vec<u8>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<Totals>>,
    /// Closed by the writer thread as it ends, so a finish can wait for it with a bound.
    ended: Receiver<()>,
    wait: bool,
    /// Set by a bounded finish: a hand-over then does not wait for a buffer, as in Stop mode.
    bounded: bool,
    stopped: Option<String>,
    /// Jobs handed to the writer.
    sent: u64,
    /// Hand-overs that waited for a buffer.
    waits: u64,
    /// Data buffers handed to the writer, and the most it held at once (REPL-36).
    sent_data: u64,
    high_water: u64,
    headroom_s: u16,
    chunk_first: Option<u64>,
    chunk_ticks: u32,
    replay_id: u128,
    tick_rate: u16,
    start_tick: u64,
    last_tick: Option<u64>,
    first_tick: Option<u64>,
    ticks: u64,
    raw_bytes: u64,
    keyframe_raw_bytes: u64,
}

impl std::fmt::Debug for ChunkWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChunkWriter")
            .field("ticks", &self.ticks)
            .field("stopped", &self.stopped)
            .finish_non_exhaustive()
    }
}

impl ChunkWriter {
    /// Starts the writer thread, which writes the header first. `wait` makes a hand-over wait
    /// for the writer when it has fallen behind (a headless run faster than real time);
    /// otherwise the recording stops.
    ///
    /// The pool starts at eight buffers. In Stop mode, once the stream has run for a second, the
    /// writer adds buffers, on its own thread, until they hold `headroom_s` seconds at the rate measured so
    /// far ([`pool_for`]); the tick thread never allocates for them. A sink that stalls for
    /// less than that keeps the recording; past it the pool runs out and, in Stop mode, the
    /// recording stops once and says so.
    pub fn start(
        header: &ReplayHeader,
        mut out: Box<dyn Write + Send>,
        wait: bool,
        headroom_s: u16,
    ) -> Result<Self, ReplicationError> {
        let mut head = Vec::new();
        header.encode(&mut head)?;
        let (tx, rx) = sync_channel::<Job>(2 * MAX_POOL_BUFFERS + 2);
        let (pool_tx, pool) = sync_channel::<Vec<u8>>(MAX_POOL_BUFFERS);
        let shared = Arc::new(Shared::default());
        for _ in 0..POOL {
            put(&shared, &pool_tx, Vec::with_capacity(BUFFER_BYTES));
        }
        shared.buffers.store(POOL as u64, Ordering::Relaxed);
        let tick_rate = f64::from(header.tick_rate.max(1));
        let (header_tick_rate, header_chunk_ticks) = (header.tick_rate.max(1), header.chunk_ticks);
        // `start` runs on the tick thread; the handle is taken here, before the steady state,
        // so a wait never allocates for it. Only Wait mode parks, so only it is unparked.
        if wait {
            let _ = shared.waiter.set(std::thread::current());
        }
        let theirs = Arc::clone(&shared);
        let (ending, ended) = sync_channel::<()>(1);
        let thread = std::thread::Builder::new()
            .name("euc-replay-writer".into())
            .spawn(move || {
                // Dropped as the thread ends, however it ends.
                let _ending = ending;
                // Wakes a tick thread waiting for a buffer, however this thread ends.
                let _wake = Wake(Arc::clone(&theirs));
                let mut totals = Totals {
                    chunks: 0,
                    bytes: 0,
                };
                let mut write = |bytes: &[u8], totals: &mut Totals| {
                    if theirs.failed.load(Ordering::Acquire) {
                        return;
                    }
                    match out.write_all(bytes) {
                        Ok(()) => totals.bytes += bytes.len() as u64,
                        Err(e) => theirs.fail(format!("write: {e}")),
                    }
                };
                write(&head, &mut totals);
                // The chunk's stream not yet cut, its finished blocks, and the index.
                let mut pending: Vec<u8> = Vec::with_capacity(2 * BLOCK_BYTES);
                let mut blocks: Vec<u8> = Vec::new();
                let mut index: Vec<(u64, u64)> = Vec::new();
                // Raw bytes handed over so far, which with each buffer's tick count sizes the
                // pool by seconds (REPL-36).
                let mut raw = 0u64;
                // `(ticks, raw)` at each hand-over within the last window, oldest first: the
                // rate the pool is sized by is the window's, so a burst (a large keyframe) stops
                // counting once it is a window old and the pool trims back (REPL-43 review). The
                // window holds at least a keyframe interval, so a keyframe's bytes always count.
                let mut seen: std::collections::VecDeque<(u64, u64)> =
                    std::collections::VecDeque::new();
                seen.push_back((0, 0));
                let window = (u64::from(headroom_s) * u64::from(header_tick_rate))
                    .max(u64::from(header_chunk_ticks))
                    .max(1);
                let block = |raw: &[u8], blocks: &mut Vec<u8>| {
                    let at = blocks.len();
                    blocks.extend_from_slice(&(raw.len() as u32).to_le_bytes());
                    blocks.extend_from_slice(&[0; 4]);
                    if let Err(e) = compress_zstd(raw, LEVEL, None, blocks) {
                        theirs.fail(format!("compress: {e}"));
                    }
                    let comp = (blocks.len() - at - 8) as u32;
                    blocks[at + 4..at + 8].copy_from_slice(&comp.to_le_bytes());
                };
                let mut finished = false;
                while let Ok(job) = rx.recv() {
                    let last = matches!(job, Job::Finish);
                    match job {
                        Job::Data { mut data, ticks } => {
                            raw += data.len() as u64;
                            pending.extend_from_slice(&data);
                            let mut cut = 0;
                            while pending.len() - cut >= BLOCK_BYTES {
                                block(&pending[cut..cut + BLOCK_BYTES], &mut blocks);
                                cut += BLOCK_BYTES;
                            }
                            pending.drain(..cut);
                            // Returned at the size the pool was made at, so one large tick
                            // (a big keyframe) does not grow every buffer the pool holds: the
                            // tick thread regrows the one it fills for the next such tick
                            // (REPL-43). The shrink runs here, on the writer's thread.
                            data.clear();
                            data.shrink_to(BUFFER_BYTES);
                            seen.push_back((ticks, raw));
                            while seen.len() > 2 && ticks - seen[1].0 >= window {
                                seen.pop_front();
                            }
                            put(&theirs, &pool_tx, data);
                            theirs.returned.fetch_add(1, Ordering::Release);
                            // Sized by seconds once a second of stream has been seen: more
                            // buffers, made here, never on the tick thread (REPL-36); fewer,
                            // once the window's rate falls, taken out by the tick thread at its
                            // next hand-over (`want`). Wait mode waits for the writer instead,
                            // so its pool stays as it is.
                            let (since, from) = seen[0];
                            let want = (!wait && ticks - since >= tick_rate as u64).then(|| {
                                let rate = (raw - from) as f64 / (ticks - since) as f64 * tick_rate;
                                pool_for(headroom_s, rate) as u64
                            });
                            if let Some(want) = want {
                                theirs.want.store(want, Ordering::Release);
                                while theirs.buffers.load(Ordering::Relaxed) < want
                                    && put(&theirs, &pool_tx, Vec::with_capacity(BUFFER_BYTES))
                                {
                                    theirs.buffers.fetch_add(1, Ordering::Release);
                                }
                            }
                            if let Some(t) = theirs.waiter.get() {
                                t.unpark();
                            }
                        }
                        Job::EndChunk { first_tick, ticks } => {
                            if !pending.is_empty() {
                                block(&pending, &mut blocks);
                                pending.clear();
                            }
                            let Ok(len) = u32::try_from(blocks.len()) else {
                                theirs.fail("a chunk over 4 GB".into());
                                blocks.clear();
                                theirs.done.fetch_add(1, Ordering::Release);
                                continue;
                            };
                            index.push((first_tick, totals.bytes));
                            let mut head = [0u8; CHUNK_HEADER];
                            head[..4].copy_from_slice(&CHUNK_MAGIC);
                            head[4..12].copy_from_slice(&first_tick.to_le_bytes());
                            head[12..16].copy_from_slice(&ticks.to_le_bytes());
                            head[16..20].copy_from_slice(&len.to_le_bytes());
                            write(&head, &mut totals);
                            write(&blocks, &mut totals);
                            blocks.clear();
                            totals.chunks += 1;
                        }
                        Job::Finish => {
                            let at = totals.bytes;
                            let mut tail = Vec::with_capacity(16 * index.len() + 20);
                            tail.extend_from_slice(&INDEX_MAGIC);
                            tail.extend_from_slice(&(index.len() as u32).to_le_bytes());
                            for (tick, offset) in &index {
                                tail.extend_from_slice(&tick.to_le_bytes());
                                tail.extend_from_slice(&offset.to_le_bytes());
                            }
                            tail.extend_from_slice(&at.to_le_bytes());
                            tail.extend_from_slice(&END_MAGIC);
                            write(&tail, &mut totals);
                            finished = true;
                        }
                    }
                    theirs.done.fetch_add(1, Ordering::Release);
                    if last {
                        break;
                    }
                }
                if finished
                    && !theirs.failed.load(Ordering::Acquire)
                    && let Err(e) = out.flush()
                {
                    theirs.fail(format!("flush: {e}"));
                }
                totals
            })
            .map_err(|e| ReplicationError::ReplayIo(format!("no writer thread: {e}")))?;
        Ok(Self {
            buf: Vec::with_capacity(BUFFER_BYTES),
            count_at: 0,
            count: 0,
            in_tick: false,
            tx: Some(tx),
            pool,
            shared,
            thread: Some(thread),
            ended,
            wait,
            bounded: false,
            stopped: None,
            sent: 0,
            waits: 0,
            sent_data: 0,
            high_water: 0,
            headroom_s,
            chunk_first: None,
            chunk_ticks: 0,
            replay_id: header.replay_id,
            tick_rate: header.tick_rate,
            start_tick: header.start_tick,
            last_tick: None,
            first_tick: None,
            ticks: 0,
            raw_bytes: 0,
            keyframe_raw_bytes: 0,
        })
    }

    /// Why the recording stopped, if it has: the writer failed or fell behind.
    pub fn stopped(&self) -> Option<&str> {
        self.stopped.as_deref()
    }

    /// The tick the open chunk started at.
    pub fn chunk_first(&self) -> Option<u64> {
        self.chunk_first
    }

    fn stop(&mut self, why: String) {
        if self.stopped.is_none() {
            tracing::error!(error = %why, "replication stopped recording the replay");
            self.stopped = Some(why);
        }
        // The thread drains what it has and ends; `finish` joins it.
        self.tx = None;
    }

    /// Whether the recording is still running, noticing a writer failure.
    pub fn check(&mut self) -> bool {
        if self.stopped.is_none() && self.shared.failed.load(Ordering::Acquire) {
            let why = self
                .shared
                .error()
                .unwrap_or_else(|| "the writer failed".into());
            self.stop(why);
        }
        self.stopped.is_none()
    }

    /// Starts `tick`'s record; a chunk is opened if none is.
    pub fn begin_tick(&mut self, tick: u64) {
        if self.chunk_first.is_none() {
            self.chunk_first = Some(tick);
            self.chunk_ticks = 0;
        }
        self.first_tick.get_or_insert(tick);
        self.last_tick = Some(tick);
        self.buf.extend_from_slice(&tick.to_le_bytes());
        self.count_at = self.buf.len();
        self.buf.extend_from_slice(&[0; 4]);
        self.count = 0;
        self.in_tick = true;
    }

    /// Appends one message to the open tick. `false`, and nothing written, for a message over
    /// [`MAX_REPLAY_MESSAGE_BYTES`] or past [`MAX_TICK_MESSAGES`].
    pub fn message(&mut self, tag: u8, bytes: &[u8], keyframe: bool) -> bool {
        if !self.in_tick
            || bytes.len() > MAX_REPLAY_MESSAGE_BYTES
            || self.count >= MAX_TICK_MESSAGES
        {
            return false;
        }
        self.buf.push(tag);
        self.buf
            .extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        self.buf.extend_from_slice(bytes);
        self.count += 1;
        if keyframe {
            self.keyframe_raw_bytes += 5 + bytes.len() as u64;
        }
        true
    }

    /// Ends the tick, and hands the buffer over once it holds a block.
    pub fn end_tick(&mut self) {
        if !self.in_tick {
            return;
        }
        self.in_tick = false;
        let at = self.count_at;
        self.buf[at..at + 4].copy_from_slice(&self.count.to_le_bytes());
        self.ticks += 1;
        self.chunk_ticks += 1;
        if self.buf.len() >= BLOCK_BYTES {
            self.hand_over();
        }
    }

    fn hand_over(&mut self) {
        if self.buf.is_empty() || self.tx.is_none() {
            self.buf.clear();
            return;
        }
        let next = match self.pool.try_recv() {
            Ok(v) => Some(self.took(v)),
            Err(TryRecvError::Empty) if self.wait && !self.bounded => self.wait_for_buffer(),
            Err(_) => None,
        };
        let Some(next) = next else {
            self.buf.clear();
            let why = match self.shared.error() {
                Some(e) => e,
                None => format!(
                    "the writer fell behind: the sink held it past the replay headroom \
                     ({} s, {} buffers)",
                    self.headroom_s,
                    self.pool_buffers()
                ),
            };
            self.stop(why);
            return;
        };
        self.trim();
        self.raw_bytes += self.buf.len() as u64;
        let full = std::mem::replace(&mut self.buf, next);
        let ticks = self.ticks;
        self.send(Job::Data { data: full, ticks });
        self.sent_data += 1;
        let held = self
            .sent_data
            .saturating_sub(self.shared.returned.load(Ordering::Acquire));
        self.high_water = self.high_water.max(held);
    }

    /// Buffers in the pool now: eight, then as many as the headroom needs (REPL-36).
    pub fn pool_buffers(&self) -> u64 {
        self.shared.buffers.load(Ordering::Acquire)
    }

    /// The capacity of the buffers waiting in the pool, in bytes (REPL-43).
    pub fn pool_capacity(&self) -> u64 {
        self.shared.pool_bytes.load(Ordering::Acquire)
    }

    /// Drops idle buffers past what the stream's recent rate needs: after a burst such as a
    /// large keyframe sized the pool up, once it is a window old. Frees, never allocates; at most
    /// [`MAX_POOL_BUFFERS`] at once, and only after a burst.
    fn trim(&mut self) {
        let want = self.shared.want.load(Ordering::Acquire);
        while want > 0 && self.shared.buffers.load(Ordering::Acquire) > want {
            match self.pool.try_recv() {
                Ok(buffer) => {
                    drop(self.took(buffer));
                    self.shared.buffers.fetch_sub(1, Ordering::AcqRel);
                }
                Err(_) => break,
            }
        }
    }

    /// A buffer taken out of the pool, its capacity taken off the pool's.
    fn took(&self, buffer: Vec<u8>) -> Vec<u8> {
        self.shared
            .pool_bytes
            .fetch_sub(buffer.capacity() as u64, Ordering::AcqRel);
        buffer
    }

    /// The most buffers the writer held at once: how close the recording came to stopping.
    pub fn pool_high_water(&self) -> u64 {
        self.high_water
    }

    /// The headroom asked for, in seconds (`repl.replay.headroom_s`).
    pub fn headroom_s(&self) -> u16 {
        self.headroom_s
    }

    /// How long a stalled sink can hold the writer before the recording stops, in milliseconds,
    /// at the raw rate measured so far: the pool's buffers but the one being filled. `None`
    /// before a second of stream has been seen.
    pub fn headroom_ms(&self) -> Option<u64> {
        let rate = self.raw_rate()?;
        let spare = self.pool_buffers().saturating_sub(1) as f64 * BLOCK_BYTES as f64;
        Some((spare / rate * 1000.0) as u64)
    }

    /// Raw bytes a second so far, at the header's tick rate; `None` before a second of ticks.
    fn raw_rate(&self) -> Option<f64> {
        let tick_rate = f64::from(self.tick_rate.max(1));
        (self.ticks as f64 >= tick_rate && self.raw_bytes > 0)
            .then(|| self.raw_bytes as f64 / self.ticks as f64 * tick_rate)
    }

    /// Waits for the writer to return a buffer. Parks rather than blocking in the channel: a
    /// first blocking receive allocates on this thread (the channel's waiter list and the
    /// thread's wait context), and the tick thread allocates nothing once warm (REPL-09). The
    /// writer unparks the thread that started the recording after it returns each buffer
    /// (REPL-40), so the wait ends with the buffer and not on a polling quantum; the 1 ms
    /// timeout bounds a wake that went elsewhere (a hand-over on another thread) or was missed.
    fn wait_for_buffer(&mut self) -> Option<Vec<u8>> {
        self.waits += 1;
        loop {
            match self.pool.try_recv() {
                Ok(v) => return Some(self.took(v)),
                Err(TryRecvError::Empty) => {
                    std::thread::park_timeout(std::time::Duration::from_millis(1));
                }
                Err(TryRecvError::Disconnected) => return None,
            }
        }
    }

    /// Hand-overs that waited for the writer to return a buffer (Wait mode only).
    pub fn waits(&self) -> u64 {
        self.waits
    }

    fn send(&mut self, job: Job) {
        let Some(tx) = &self.tx else {
            return;
        };
        if tx.try_send(job).is_ok() {
            self.sent += 1;
        } else {
            self.stop("the writer is gone".into());
        }
    }

    /// Jobs handed to the writer that it has not finished: 0 when it is idle.
    pub fn pending(&self) -> u64 {
        self.sent
            .saturating_sub(self.shared.done.load(Ordering::Acquire))
    }

    /// Closes the open chunk, if any tick is in it.
    pub fn end_chunk(&mut self) {
        let Some(first_tick) = self.chunk_first.take() else {
            return;
        };
        self.hand_over();
        self.send(Job::EndChunk {
            first_tick,
            ticks: self.chunk_ticks,
        });
        self.chunk_ticks = 0;
    }

    /// Closes the last chunk, writes the index and joins the writer. `Err` with the first
    /// failure when the recording stopped early or the writer failed: the file then holds the
    /// chunks written before it and no index.
    ///
    /// With `limit`, the whole finish takes at most that long (REPL-30): the last chunk's
    /// hand-over does not wait for a free buffer even when the recording waits for its writer
    /// (with none free the recording stops, as in Stop mode), and the writer thread is waited on
    /// for `limit`. A writer still busy then is left to end on its own, and the recording is an
    /// error; its file may lack the index, and still opens.
    pub fn finish_within(
        mut self,
        limit: Option<std::time::Duration>,
    ) -> Result<ReplayManifest, ReplicationError> {
        self.bounded = limit.is_some();
        self.check();
        self.end_chunk();
        if let Some(tx) = self.tx.take() {
            // Room is kept for this: the queue holds two jobs per buffer and two more.
            let _ = tx.send(Job::Finish);
        }
        if let Some(limit) = limit
            && let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = self.ended.recv_timeout(limit)
        {
            // Detached: the thread ends when its write returns.
            drop(self.thread.take());
            return Err(ReplicationError::ReplayIo(format!(
                "the writer did not finish within {} ms",
                limit.as_millis()
            )));
        }
        let totals = self
            .thread
            .take()
            .and_then(|t| t.join().ok())
            .ok_or_else(|| ReplicationError::ReplayIo("the writer thread panicked".into()))?;
        if let Some(why) = self.stopped.take().or_else(|| self.shared.error()) {
            return Err(ReplicationError::ReplayIo(why));
        }
        Ok(ReplayManifest {
            replay_id: self.replay_id,
            start_tick: self.start_tick,
            duration_ticks: match (self.first_tick, self.last_tick) {
                (Some(a), Some(b)) => b - a + 1,
                _ => 0,
            },
            ticks: self.ticks,
            chunks: totals.chunks,
            bytes: totals.bytes,
            raw_bytes: self.raw_bytes,
            keyframe_raw_bytes: self.keyframe_raw_bytes,
        })
    }
}

/// One chunk's place in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChunkAt {
    pub first_tick: u64,
    pub ticks: u32,
    /// Its blocks.
    pub start: usize,
    pub end: usize,
}

/// A file's header and chunks.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub header: ReplayHeader,
    pub chunks: Vec<ChunkAt>,
    /// The index was missing or wrong and the chunks were found by scanning: the file was cut
    /// (a crash) or damaged, and holds the complete chunks before that point.
    pub recovered: bool,
}

/// The chunk header at `at`, if one is there and its blocks end at or before `limit`.
fn chunk_at(b: &[u8], at: usize, limit: usize) -> Option<(ChunkAt, usize)> {
    let head = b.get(at..at.checked_add(CHUNK_HEADER)?)?;
    if head[..4] != CHUNK_MAGIC {
        return None;
    }
    let ticks = u32_at(head, 12);
    let len = u32_at(head, 16) as usize;
    let start = at + CHUNK_HEADER;
    let end = start.checked_add(len)?;
    if ticks == 0 || ticks > MAX_CHUNK_TICKS || end > limit {
        return None;
    }
    Some((
        ChunkAt {
            first_tick: u64_at(head, 4),
            ticks,
            start,
            end,
        },
        end,
    ))
}

/// The chunks the index names, when the trailer and every entry check out against the chunk
/// headers: entries in tick order, each at the end of the one before, the last ending at the
/// index.
fn indexed(b: &[u8], body: usize) -> Option<Vec<ChunkAt>> {
    let tail = b.len().checked_sub(12)?;
    if b[tail + 8..] != END_MAGIC {
        return None;
    }
    let at = usize::try_from(u64_at(b, tail)).ok()?;
    if at < body || at.checked_add(8)? > tail || b[at..at + 4] != INDEX_MAGIC {
        return None;
    }
    let count = u32_at(b, at + 4) as usize;
    if count.checked_mul(16)? != tail - at - 8 {
        return None;
    }
    let mut chunks = Vec::with_capacity(count);
    let mut expect = body;
    let mut last: Option<u64> = None;
    for k in 0..count {
        let e = at + 8 + 16 * k;
        let tick = u64_at(b, e);
        let offset = usize::try_from(u64_at(b, e + 8)).ok()?;
        if offset != expect {
            return None;
        }
        let (chunk, end) = chunk_at(b, offset, at)?;
        if chunk.first_tick != tick || last.is_some_and(|l| tick <= l) {
            return None;
        }
        // File values: a chunk that would run past `u64::MAX` is not an index this reader
        // trusts, so the scan reads the file instead.
        last = Some(tick.checked_add(u64::from(chunk.ticks) - 1)?);
        expect = end;
        chunks.push(chunk);
    }
    (expect == at).then_some(chunks)
}

/// The complete chunks from `body` on, in tick order, stopping at the first thing that is not
/// one. Bounded by the file's length: every step passes at least a chunk header.
fn scanned(b: &[u8], body: usize) -> Vec<ChunkAt> {
    let mut chunks = Vec::new();
    let mut at = body;
    let mut last: Option<u64> = None;
    while let Some((chunk, end)) = chunk_at(b, at, b.len()) {
        if last.is_some_and(|l| chunk.first_tick <= l) {
            break;
        }
        last = Some(chunk.first_tick.saturating_add(u64::from(chunk.ticks) - 1));
        chunks.push(chunk);
        at = end;
    }
    chunks
}

/// Reads a file's header and finds its chunks: by the index, or by scanning when the index is
/// missing or does not match the chunks.
pub(crate) fn layout(b: &[u8]) -> Result<Layout, ReplicationError> {
    let (header, body) = ReplayHeader::decode(b)?;
    Ok(match indexed(b, body) {
        Some(chunks) => Layout {
            header,
            chunks,
            recovered: false,
        },
        None => Layout {
            header,
            chunks: scanned(b, body),
            recovered: true,
        },
    })
}

/// A read position in one chunk's stream.
#[derive(Debug, Default)]
pub(crate) struct Cursor {
    /// The blocks not yet read.
    pos: usize,
    end: usize,
    /// Decompressed bytes; `at` is the read position.
    buf: Vec<u8>,
    at: usize,
    first_tick: u64,
    ticks_left: u32,
    msgs_left: u32,
    last_tick: Option<u64>,
}

impl Cursor {
    pub fn open(&mut self, chunk: &ChunkAt) {
        self.pos = chunk.start;
        self.end = chunk.end;
        self.buf.clear();
        self.at = 0;
        self.first_tick = chunk.first_tick;
        self.ticks_left = chunk.ticks;
        self.msgs_left = 0;
        self.last_tick = None;
    }

    /// Makes `need` bytes readable at `at`, decompressing blocks as needed.
    fn fill(
        &mut self,
        file: &[u8],
        decoder: &mut BlockDecoder,
        need: usize,
    ) -> Result<(), ReplicationError> {
        while self.buf.len() - self.at < need {
            if self.at > 0 {
                self.buf.drain(..self.at);
                self.at = 0;
            }
            if self.end - self.pos < 8 {
                return Err(format("a chunk that ends inside a record"));
            }
            let raw = u32_at(file, self.pos) as usize;
            let comp = u32_at(file, self.pos + 4) as usize;
            if raw == 0 || raw > MAX_BLOCK_BYTES {
                return Err(format("a block of zero bytes or over 64 KB"));
            }
            if comp > self.end - self.pos - 8 {
                return Err(format("a block longer than its chunk"));
            }
            let frame = &file[self.pos + 8..self.pos + 8 + comp];
            // The frame's own header must state the same size, before anything is allocated.
            let stated = zstd_frame_content_size(frame)
                .map_err(|e| ReplicationError::ReplayFormat(format!("a bad block: {e}")))?;
            if stated != raw as u64 {
                return Err(format("a block whose frame states another size"));
            }
            let old = self.buf.len();
            self.buf.resize(old + raw, 0);
            if let Err(e) = decoder.decompress_zstd(frame, &mut self.buf[old..], None) {
                self.buf.truncate(old);
                return Err(ReplicationError::ReplayFormat(format!("a bad block: {e}")));
            }
            self.pos += 8 + comp;
        }
        Ok(())
    }

    /// The next tick record's tick, or `None` at the chunk's end. The record's messages must be
    /// read (or skipped) with [`Self::next_message`] before the next call. Refuses a first tick
    /// other than the chunk's, ticks out of order, more than [`MAX_TICK_MESSAGES`] messages, and
    /// bytes after the last tick.
    pub fn next_tick(
        &mut self,
        file: &[u8],
        decoder: &mut BlockDecoder,
    ) -> Result<Option<u64>, ReplicationError> {
        while self.msgs_left > 0 {
            self.next_message(file, decoder)?;
        }
        if self.ticks_left == 0 {
            if self.pos != self.end || self.at != self.buf.len() {
                return Err(format("bytes after a chunk's last tick"));
            }
            return Ok(None);
        }
        self.fill(file, decoder, 12)?;
        let tick = u64_at(&self.buf, self.at);
        let count = u32_at(&self.buf, self.at + 8);
        self.at += 12;
        let in_order = match self.last_tick {
            None => tick == self.first_tick,
            Some(last) => tick > last,
        };
        if !in_order {
            return Err(format("ticks out of order"));
        }
        if count > MAX_TICK_MESSAGES {
            return Err(format("a tick with too many messages"));
        }
        self.last_tick = Some(tick);
        self.ticks_left -= 1;
        self.msgs_left = count;
        Ok(Some(tick))
    }

    /// The open tick's next message: its tag and its bytes in [`Self::bytes`]. `None` when the
    /// tick has no more. Refuses a message over [`MAX_REPLAY_MESSAGE_BYTES`].
    pub fn next_message(
        &mut self,
        file: &[u8],
        decoder: &mut BlockDecoder,
    ) -> Result<Option<(u8, Range<usize>)>, ReplicationError> {
        if self.msgs_left == 0 {
            return Ok(None);
        }
        self.fill(file, decoder, 5)?;
        let tag = self.buf[self.at];
        let len = u32_at(&self.buf, self.at + 1) as usize;
        if len > MAX_REPLAY_MESSAGE_BYTES {
            return Err(format("a message over the live limit"));
        }
        self.fill(file, decoder, 5 + len)?;
        let start = self.at + 5;
        self.at = start + len;
        self.msgs_left -= 1;
        Ok(Some((tag, start..start + len)))
    }

    /// The buffer [`Self::next_message`]'s range is into.
    pub fn bytes(&self, range: Range<usize>) -> &[u8] {
        &self.buf[range]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Condvar;
    use std::time::Duration;

    /// A sink that blocks every write while it is shut.
    #[derive(Clone, Default)]
    struct Gated(Arc<(Mutex<bool>, Condvar)>);

    impl Gated {
        fn shut(&self, shut: bool) {
            *self.0 .0.lock().unwrap() = shut;
            self.0 .1.notify_all();
        }
    }

    impl Write for Gated {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let (shut, open) = &*self.0;
            let _guard = open.wait_while(shut.lock().unwrap(), |shut| *shut).unwrap();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// REPL-30: a bounded finish is bounded as a whole. With the writer stuck and every
    /// buffer handed to it, the last chunk's hand-over in Wait mode does not wait for a buffer.
    #[test]
    fn a_bounded_finish_does_not_wait_for_a_buffer() {
        let header = ReplayHeader {
            wire_version: 1,
            registry_schema_hash: 0,
            class_table_hash: 0,
            tick_rate: 60,
            ring_ticks: 64,
            chunk_ticks: 1,
            map: 0,
            start_tick: 0,
            replay_id: 7,
            build_id: String::new(),
            keyframe_sources: Vec::new(),
        };
        let sink = Gated::default();
        sink.shut(true);
        let mut writer =
            ChunkWriter::start(&header, Box::new(sink.clone()), true, REPLAY_HEADROOM_S).unwrap();
        // One chunk per buffer: each end_chunk takes a spare from the pool, and the stuck
        // writer returns none.
        for tick in 0..POOL as u64 {
            writer.begin_tick(tick);
            assert!(writer.message(1, &[0; 16], false));
            writer.end_tick();
            writer.end_chunk();
        }
        assert!(writer.pool.try_recv().is_err(), "the pool is drained");
        writer.begin_tick(POOL as u64);
        assert!(writer.message(1, &[0; 16], false));
        writer.end_tick();
        let finished = writer.finish_within(Some(Duration::from_millis(50)));
        match finished {
            Err(ReplicationError::ReplayIo(why)) => {
                assert!(why.contains("did not finish within 50 ms"), "{why}")
            }
            other => panic!("{other:?}"),
        }
        sink.shut(false);
    }

    fn header_at_60() -> ReplayHeader {
        ReplayHeader {
            wire_version: 1,
            registry_schema_hash: 0,
            class_table_hash: 0,
            tick_rate: 60,
            ring_ticks: 64,
            chunk_ticks: 60,
            map: 0,
            start_tick: 0,
            replay_id: 9,
            build_id: String::new(),
            keyframe_sources: Vec::new(),
        }
    }

    /// REPL-41 R1: a header without sources is version 1, byte for byte; with them, version 2
    /// with the table, which reads back, and which a reader of version 1 refuses at the header
    /// by its version, not later as an unknown message.
    #[test]
    fn a_header_with_keyframe_sources_is_version_2_and_a_version_1_reader_refuses_it() {
        let plain = header_at_60();
        let mut v1 = Vec::new();
        plain.encode(&mut v1).unwrap();
        assert_eq!(u16_at(&v1, 4), 1);
        assert_eq!(v1.len(), HEADER_FIXED);
        assert_eq!(
            ReplayHeader::decode(&v1).unwrap(),
            (plain.clone(), v1.len())
        );

        let mut hooked = plain.clone();
        let names = ["test::Alpha", "test::Beta"];
        hooked.keyframe_sources = names
            .iter()
            .map(|n| (super::super::keyframe::keyframe_hook_id(n), n.to_string()))
            .collect();
        hooked.keyframe_sources.sort();
        let mut v2 = Vec::new();
        hooked.encode(&mut v2).unwrap();
        assert_eq!(u16_at(&v2, 4), 2);
        assert_eq!(v2[..4], v1[..4]);
        assert_eq!(
            v2[6..HEADER_FIXED],
            v1[6..HEADER_FIXED],
            "the version 1 fields unchanged"
        );
        assert_eq!(v2.len(), HEADER_FIXED + 2 + 2 * 9 + 11 + 10);
        assert_eq!(
            ReplayHeader::decode(&v2).unwrap(),
            (hooked.clone(), v2.len())
        );
        match ReplayHeader::decode_up_to(&v2, 1) {
            Err(ReplicationError::ReplayVersion {
                what: "container",
                local: 1,
                found: 2,
            }) => {}
            other => panic!("{other:?}"),
        }

        // A table out of order, misnamed, empty or cut is refused.
        let refused = |bytes: &[u8], what: &str| match ReplayHeader::decode(bytes) {
            Err(ReplicationError::ReplayFormat(why)) => assert!(why.contains(what), "{why}"),
            other => panic!("{what}: {other:?}"),
        };
        let mut wrong_id = v2.clone();
        wrong_id[HEADER_FIXED + 2] ^= 1;
        refused(&wrong_id, "whose id is not its name's");
        let mut empty = v1.clone();
        empty[4] = 2;
        empty.extend_from_slice(&0u16.to_le_bytes());
        refused(&empty, "no keyframe source");
        refused(&v2[..v2.len() - 1], "a cut header");
        let mut swapped = hooked.clone();
        swapped.keyframe_sources.reverse();
        assert!(swapped.encode(&mut Vec::new()).is_err(), "out of order");
    }

    /// VOX-16: a version 2 header whose source name is not `module::Name` (one segment, an
    /// empty segment, or a control character) is refused, even when its id is the name's, so a
    /// name that reaches a log or an error is printable.
    #[test]
    fn a_header_source_name_that_is_not_module_name_is_refused() {
        let v1 = {
            let mut v1 = Vec::new();
            header_at_60().encode(&mut v1).unwrap();
            v1
        };
        let with_name = |name: &str| {
            let mut b = v1.clone();
            b[4] = 2;
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&super::super::keyframe::keyframe_hook_id(name).to_le_bytes());
            b.push(name.len() as u8);
            b.extend_from_slice(name.as_bytes());
            b
        };
        let good = with_name("test::Alpha");
        assert_eq!(ReplayHeader::decode(&good).unwrap().1, good.len());
        for bad in [
            "Alpha",
            "test::",
            "::Alpha",
            "test::::Alpha",
            "test::Al\x1bpha",
            "a::\n",
        ] {
            match ReplayHeader::decode(&with_name(bad)) {
                Err(ReplicationError::ReplayFormat(why)) => {
                    assert!(why.contains("not `module::Name`"), "{bad:?}: {why}")
                }
                other => panic!("{bad:?}: {other:?}"),
            }
        }
    }

    /// One tick of about 4 KB of stream: 60 of them are about 241 KB a second.
    fn tick_of_4k(writer: &mut ChunkWriter, tick: u64) {
        writer.begin_tick(tick);
        assert!(writer.message(1, &[tick as u8; 4000], false));
        writer.end_tick();
    }

    /// Two seconds at the open sink, chunk by chunk, letting the writer catch up after each
    /// block as it would between real ticks, so it sizes its pool. Returns the next tick.
    fn warm(writer: &mut ChunkWriter) -> u64 {
        let catch_up = |writer: &ChunkWriter| {
            for _ in 0..5_000 {
                if writer.pending() == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(writer.pending(), 0, "the writer caught up");
        };
        for tick in 0..120 {
            tick_of_4k(writer, tick);
            if tick % 60 == 59 {
                writer.end_chunk();
            }
            catch_up(writer);
        }
        assert!(writer.check(), "{:?}", writer.stopped());
        120
    }

    #[test]
    fn the_pool_is_sized_by_seconds_of_the_measured_stream() {
        assert_eq!(pool_for(5, 0.0), POOL, "no stream yet: the starting pool");
        assert_eq!(pool_for(3, 241_020.0), 24);
        assert_eq!(pool_for(60, 1e12), MAX_POOL_BUFFERS);
        assert_eq!(pool_for(60, f64::INFINITY), MAX_POOL_BUFFERS);
    }

    /// REPL-43: one keyframe tick of 4 MiB, then a steady stream of about 64 KiB/s for 10 s at
    /// the default 5 s headroom. Throughout, the buffers waiting in the pool hold at most
    /// `BUFFER_BYTES` each; before, every buffer came back, and every new one was made, at the
    /// keyframe's size (2.7 GB in 641 buffers). Once the keyframe is a window (5 s) old the pool
    /// is trimmed back to what the steady stream needs, 11 buffers, so it holds at most 11 ×
    /// 64 KiB; before the review's fix it kept the 641 buffers the keyframe's burst sized it to.
    #[test]
    fn one_large_keyframe_does_not_grow_the_pool_s_buffers() {
        let sink = Gated::default();
        let mut writer =
            ChunkWriter::start(&header_at_60(), Box::new(sink), false, REPLAY_HEADROOM_S).unwrap();
        let idle = |writer: &ChunkWriter| {
            for _ in 0..5_000 {
                if writer.pending() == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(writer.pending(), 0, "the writer caught up");
        };
        let message = vec![7u8; MAX_REPLAY_MESSAGE_BYTES];
        writer.begin_tick(0);
        for _ in 0..(4 << 20) / MAX_REPLAY_MESSAGE_BYTES {
            assert!(writer.message(1, &message, true));
        }
        writer.end_tick();
        idle(&writer);
        let within = |writer: &ChunkWriter| {
            let bound = writer.pool_buffers() * BUFFER_BYTES as u64;
            let held = writer.pool_capacity();
            assert!(
                held <= bound,
                "the pool holds {held} bytes, over {bound} for {} buffers",
                writer.pool_buffers()
            );
            held
        };
        // 64 KiB a second at 60 Hz: 1092 bytes a tick, 17 of them the record's framing (the
        // tick and count, 12 bytes, and the message's tag and length, 5).
        let mut most = 0;
        for tick in 1..=600 {
            writer.begin_tick(tick);
            assert!(writer.message(1, &[tick as u8; 1075], false));
            writer.end_tick();
            if tick % 60 == 0 {
                writer.end_chunk();
            }
            idle(&writer);
            most = most.max(writer.pool_buffers());
            within(&writer);
        }
        assert!(writer.check(), "{:?}", writer.stopped());
        assert!(
            most > 100,
            "the keyframe's burst sized the pool up: {most} buffers"
        );
        let steady = pool_for(REPLAY_HEADROOM_S, 65_520.0) as u64;
        assert_eq!(steady, 11);
        assert_eq!(
            writer.pool_buffers(),
            steady,
            "trimmed back to the steady need"
        );
        let held = within(&writer);
        assert!(held > 0, "the buffers came back");
        assert!(held <= steady * BUFFER_BYTES as u64, "{held} bytes");
        writer.finish_within(None).unwrap();
    }

    /// Waits until the writer has returned the closed chunk's buffer and is held writing the
    /// chunk, its one job left, so the stall starts at the same point on every run (REPL-44).
    fn stuck(writer: &ChunkWriter) {
        for _ in 0..5_000 {
            if writer.pending() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(writer.pending(), 1, "the writer is held on the chunk");
    }

    /// REPL-36: in Stop mode, with ticks paced at 60 Hz by the tick count (the test's clock),
    /// a sink stalled for less than the 3 s headroom keeps the recording; one stalled past it
    /// stops the recording once and says why.
    #[test]
    fn a_stall_inside_the_headroom_keeps_recording_and_one_past_it_stops_once() {
        // Inside: two seconds of stall.
        let sink = Gated::default();
        let mut writer =
            ChunkWriter::start(&header_at_60(), Box::new(sink.clone()), false, 3).unwrap();
        let mut tick = warm(&mut writer);
        assert_eq!(writer.pool_buffers(), 24, "3 s at about 241 KB/s");
        let headroom = writer.headroom_ms().unwrap();
        assert!((3_000..3_600).contains(&headroom), "{headroom} ms");
        sink.shut(true);
        // `warm` closed its last chunk, so a tick opens one for the writer to stall on.
        tick_of_4k(&mut writer, tick);
        tick += 1;
        writer.end_chunk(); // The writer stalls writing this chunk.
        stuck(&writer);
        for _ in 0..120 {
            tick_of_4k(&mut writer, tick);
            tick += 1;
        }
        assert!(writer.check(), "a 2 s stall: {:?}", writer.stopped());
        assert!(
            writer.pool_high_water() >= 12,
            "{}",
            writer.pool_high_water()
        );
        sink.shut(false);
        writer.end_chunk();
        let manifest = writer.finish_within(None).unwrap();
        assert_eq!(manifest.ticks, tick);

        // Past it: five seconds of stall.
        let sink = Gated::default();
        let mut writer =
            ChunkWriter::start(&header_at_60(), Box::new(sink.clone()), false, 3).unwrap();
        let mut first = warm(&mut writer);
        sink.shut(true);
        tick_of_4k(&mut writer, first);
        first += 1;
        writer.end_chunk();
        stuck(&writer);
        let mut stopped_at = None;
        for tick in first..first + 300 {
            tick_of_4k(&mut writer, tick);
            if stopped_at.is_none() && !writer.check() {
                stopped_at = Some(tick);
            }
        }
        let stopped_at = stopped_at.expect("a 5 s stall stops the recording");
        assert!(
            (120 + 120..120 + 240).contains(&stopped_at),
            "it stopped about 3 s into the stall: tick {stopped_at}"
        );
        let why = writer.stopped().unwrap().to_string();
        assert!(
            why.contains("past the replay headroom (3 s, 24 buffers)"),
            "{why}"
        );
        assert!(!writer.check());
        assert_eq!(writer.stopped(), Some(why.as_str()), "it stopped once");
        sink.shut(false);
        assert!(writer.finish_within(None).is_err());
    }
}
