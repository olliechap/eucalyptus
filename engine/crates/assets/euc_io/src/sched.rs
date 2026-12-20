//! The IO service: requests with priorities and deadlines, served by IO threads.
//!
//! Five priority levels, earliest deadline first within a level. A request whose deadline is
//! within `io.promote_ms` is promoted one level, once; a request waiting longer than
//! `io.max_wait_ms` is promoted one level each time that passes (up to `Visible`), so
//! background work cannot starve. `io.critical_reserve_pct` of the IO threads are kept free
//! for `Critical` requests. A request whose sizes the mount knows from its tables is admitted
//! only when its stored and decoded bytes fit under `io.max_in_flight_mb` with the stored bytes
//! still to decode and the decoded bytes not yet claimed, or when both are 0; other requests
//! wait while that much is held.
//!
//! IO threads only read and check hashes (IO-12). A compressed package read hands its stored
//! blocks to the decode stage: with a job system ([`Io::with_jobs`]) that has workers and is not
//! a shuffle pool, one kernel job per request at the module spec's priority (`Critical` and
//! `Visible` at `High`, the rest at `Background`), which decodes a multi-block level one block a
//! job into one buffer; otherwise the IO thread decodes and `io_thread_decodes` counts it.
//!
//! Byte ranges of one file whose gaps are within `io.coalesce_gap_kb` are served by one device
//! read and split again; a `Critical` read only takes other `Critical` reads with it, so it
//! never waits on bytes it did not ask for. While a read above `Prefetch` is in flight,
//! `Prefetch` and `Background` reads run one at a time and only while they have had at most
//! `io.prefetch_bandwidth_pct` of the bytes read recently.
//!
//! A browser build has no threads, so its service is inline ([`Io::inline`], IO-16): the same
//! admission, coalescing and finishing run on the thread that submits, waits for or resumes a
//! read, which also decodes it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;
use web_time::Instant;

use euc_asset_db::AssetId;
use euc_kernel::{JobDesc, JobMode, JobSystem, TaskPriority};

use crate::residency::{ResidencyManager, StreamCategory};
use crate::sim::{ReadBackend, VfsBackend};
use crate::{IoError, StoredBlocks, StoredRead, Vfs};

/// How urgent a request is. Ordered: `Critical` is highest.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum IoPriority {
    Background,
    Prefetch,
    Near,
    Visible,
    Critical,
}

impl IoPriority {
    pub const ALL: [IoPriority; 5] = [
        IoPriority::Background,
        IoPriority::Prefetch,
        IoPriority::Near,
        IoPriority::Visible,
        IoPriority::Critical,
    ];

    fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            IoPriority::Background => "background",
            IoPriority::Prefetch => "prefetch",
            IoPriority::Near => "near",
            IoPriority::Visible => "visible",
            IoPriority::Critical => "critical",
        }
    }

    fn up(self) -> Self {
        IoPriority::ALL[(self.index() + 1).min(4)]
    }
}

/// When a request is needed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Deadline {
    /// Now: ordered as if due at submission.
    Asap,
    By(Instant),
    /// No deadline: after every request with one, in submission order.
    #[default]
    None,
}

/// What to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IoSource {
    /// One level of an asset, resolved through the mount stack.
    Asset { id: AssetId, level: u8 },
    /// A byte range of an asset's level 0.
    AssetRange { id: AssetId, offset: u64, len: u64 },
    /// A path in the mount stack, optionally a range of it.
    Path {
        path: String,
        offset: u64,
        len: Option<u64>,
    },
}

/// One read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IoRequest {
    pub source: IoSource,
    pub priority: IoPriority,
    pub deadline: Deadline,
    pub category: StreamCategory,
    /// For tracing and attribution.
    pub tag: String,
}

impl IoRequest {
    pub fn path(path: impl Into<String>, priority: IoPriority) -> Self {
        Self {
            source: IoSource::Path {
                path: path.into(),
                offset: 0,
                len: None,
            },
            priority,
            deadline: Deadline::None,
            category: StreamCategory::Misc,
            tag: String::new(),
        }
    }

    pub fn asset(id: AssetId, level: u8, priority: IoPriority) -> Self {
        Self {
            source: IoSource::Asset { id, level },
            priority,
            deadline: Deadline::None,
            category: StreamCategory::Misc,
            tag: String::new(),
        }
    }

    pub fn with_deadline(mut self, deadline: Deadline) -> Self {
        self.deadline = deadline;
        self
    }

    pub fn with_category(mut self, category: StreamCategory) -> Self {
        self.category = category;
        self
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = tag.into();
        self
    }
}

/// Where a request is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestStatus {
    Queued,
    InFlight,
    Done,
    Failed(IoError),
    Cancelled,
}

impl RequestStatus {
    pub fn is_finished(&self) -> bool {
        !matches!(self, RequestStatus::Queued | RequestStatus::InFlight)
    }
}

/// Marks code that may block on IO: loading screens, tools and tests. Gameplay code polls
/// handles instead (IO-D8).
#[derive(Debug)]
pub struct LoadingScope {
    pub reason: String,
}

impl LoadingScope {
    pub fn begin(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

struct CellState {
    status: RequestStatus,
    bytes: Option<Vec<u8>>,
    completion: Option<u64>,
}

struct Cell {
    seq: u64,
    state: Mutex<CellState>,
    done: Condvar,
}

impl Cell {
    fn lock(&self) -> MutexGuard<'_, CellState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// A submitted request. Dropping it cancels a queued request and frees unclaimed bytes.
pub struct RequestHandle {
    cell: Arc<Cell>,
    shared: Arc<Shared>,
}

impl RequestHandle {
    pub fn status(&self) -> RequestStatus {
        self.cell.lock().status.clone()
    }

    /// The order this request finished in, counting from 0, once it has.
    pub fn completion_index(&self) -> Option<u64> {
        self.cell.lock().completion
    }

    /// Changes the priority and deadline of a queued request.
    pub fn reprioritise(&self, priority: IoPriority, deadline: Deadline) {
        let mut state = self.shared.lock();
        if state
            .ready
            .reprioritise(self.cell.seq, priority, deadline, Instant::now())
        {
            self.shared.work.notify_all();
        }
    }

    /// Cancels a queued request. A read already in flight finishes, and its bytes are dropped.
    pub fn cancel(&self) {
        let removed = self.shared.lock().ready.remove(self.cell.seq).is_some();
        let mut cell = self.cell.lock();
        if removed || cell.status == RequestStatus::InFlight {
            cell.status = RequestStatus::Cancelled;
            self.shared.stats.cancelled.fetch_add(1, Ordering::Relaxed);
            self.cell.done.notify_all();
        }
    }

    /// The bytes of a finished request, once.
    pub fn take_bytes(&self) -> Option<Vec<u8>> {
        let bytes = self.cell.lock().bytes.take()?;
        self.shared.release_bytes(bytes.len() as u64);
        Some(bytes)
    }

    /// Blocks until the request finishes. Only inside a [`LoadingScope`].
    pub fn wait(&self, scope: &LoadingScope) -> Result<Vec<u8>, IoError> {
        self.wait_timeout(scope, Duration::MAX)
    }

    /// [`RequestHandle::wait`] with a time limit; `IoError::Timeout` when it passes.
    pub fn wait_timeout(&self, _scope: &LoadingScope, limit: Duration) -> Result<Vec<u8>, IoError> {
        let start = Instant::now();
        if self.shared.inline {
            // No IO thread will finish it: serve what can start here, and fail rather than wait.
            serve_inline(&self.shared);
            if let Some(pending) = self
                .shared
                .lock()
                .parked
                .iter()
                .find(|(item, _)| item.cell.seq == self.cell.seq)
                .map(|(_, err)| err.clone())
            {
                // Its bytes are being fetched: it completes on a later frame's `Io::pump`.
                return Err(pending);
            }
            if !self.cell.lock().status.is_finished() {
                return Err(IoError::Unsupported(
                    "this read cannot start on an inline IO service: it is paused, or io.max_in_flight_mb holds the read"
                        .into(),
                ));
            }
        }
        let mut cell = self.cell.lock();
        while !cell.status.is_finished() {
            let left = limit.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Err(IoError::Timeout);
            }
            cell = self
                .cell
                .done
                .wait_timeout(cell, left.min(Duration::from_secs(3600)))
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        }
        match cell.status.clone() {
            RequestStatus::Done => {
                let bytes = cell.bytes.take().unwrap_or_default();
                drop(cell);
                self.shared.release_bytes(bytes.len() as u64);
                Ok(bytes)
            }
            RequestStatus::Failed(err) => Err(err),
            _ => Err(IoError::Cancelled),
        }
    }
}

impl Drop for RequestHandle {
    fn drop(&mut self) {
        if !self.cell.lock().status.is_finished() {
            self.cancel();
        }
        let _ = self.take_bytes();
    }
}

/// Counters for tools and agents (`io.stats`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IoStats {
    pub submitted: u64,
    pub completed: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub bytes_read: u64,
    /// Requests that finished after their deadline, by original priority.
    pub deadline_misses: [u64; 5],
    pub promotions: u64,
    pub queued: usize,
    pub in_flight: usize,
    /// Read bytes not yet claimed by their requester.
    pub unclaimed_bytes: u64,
    /// Reads the device served: one per request, less those coalesced into another's read.
    pub device_reads: u64,
    /// Requests served by another request's device read.
    pub coalesced: u64,
    /// The share of recently read bytes that `Prefetch` and `Background` reads took beside more
    /// urgent reads, in percent.
    pub prefetch_share_pct: u32,
    /// Stored bytes admitted and not yet decoded.
    pub stored_bytes: u64,
    pub decodes: u64,
    /// Decodes that ran on an IO thread (no job system, or one that cannot take them), or on an
    /// inline service's caller.
    pub io_thread_decodes: u64,
    /// Wall time spent decoding, summed over threads.
    pub decode_ns: u64,
    /// Reads waiting for bytes still being fetched over HTTP (IO-17).
    pub parked: usize,
    /// Bytes asked for over HTTP and not in yet, over every ranged mount (IO-17).
    pub fetch_bytes_in_flight: u64,
    /// Bytes of the range chunks held, over every ranged mount.
    pub fetched_bytes: u64,
    /// The budget for those bytes, summed over ranged mounts with one (IO-21); 0 for none.
    pub fetch_budget: u64,
    /// Chunks dropped to stay within the budget.
    pub fetch_evictions: u64,
}

#[derive(Default)]
struct Counters {
    submitted: AtomicU64,
    completed: AtomicU64,
    failed: AtomicU64,
    cancelled: AtomicU64,
    bytes_read: AtomicU64,
    misses: [AtomicU64; 5],
    device_reads: AtomicU64,
    coalesced: AtomicU64,
    decodes: AtomicU64,
    io_thread_decodes: AtomicU64,
    decode_ns: AtomicU64,
}

/// How many deadline misses [`Io::recent_misses`] keeps.
pub const RECENT_MISSES: usize = 32;

/// A request that finished after its deadline (`io_misses`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadlineMiss {
    pub source: IoSource,
    /// The priority it was submitted at.
    pub priority: IoPriority,
    pub category: StreamCategory,
    pub tag: String,
    /// How long after the deadline it finished.
    pub late: Duration,
}

/// The scheduler's settings. [`crate::IoSettings::io_config`] builds one from saved values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoConfig {
    /// IO threads, which is also the number of reads outstanding at once.
    pub threads: usize,
    pub critical_reserve_pct: u32,
    pub promote: Duration,
    pub max_wait: Duration,
    pub max_in_flight_bytes: u64,
    /// Byte ranges of one file this close or closer are read together (`io.coalesce_gap_kb`).
    pub coalesce_gap_bytes: u64,
    /// The most of recent throughput prefetch reads take under contention
    /// (`io.prefetch_bandwidth_pct`).
    pub prefetch_bandwidth_pct: u32,
}

impl Default for IoConfig {
    fn default() -> Self {
        Self {
            threads: 4,
            critical_reserve_pct: 25,
            promote: Duration::from_millis(250),
            max_wait: Duration::from_millis(2000),
            max_in_flight_bytes: 512 * 1024 * 1024,
            coalesce_gap_bytes: 256 * 1024,
            prefetch_bandwidth_pct: 30,
        }
    }
}

impl IoConfig {
    /// Threads kept free for `Critical` requests. At least one thread serves the rest.
    pub fn critical_reserve(&self) -> usize {
        let threads = self.threads.max(1);
        let reserve = (threads * self.critical_reserve_pct as usize).div_ceil(100);
        reserve.min(threads - 1)
    }
}

/// Bytes over which the prefetch share is measured: both counts halve once the total passes it.
const PREFETCH_WINDOW_BYTES: u64 = 32 * 1024 * 1024;

/// Recent bytes read by reads above `Prefetch` and by prefetch reads that ran beside them.
/// Prefetch reads with the device to themselves are not counted.
#[derive(Default)]
struct PrefetchShare {
    prefetch: u64,
    total: u64,
}

impl PrefetchShare {
    fn record(&mut self, bytes: u64, prefetch: bool, contended: bool) {
        if prefetch && !contended {
            return;
        }
        self.total += bytes;
        if prefetch {
            self.prefetch += bytes;
        }
        while self.total > PREFETCH_WINDOW_BYTES {
            self.total /= 2;
            self.prefetch /= 2;
        }
    }

    fn pct(&self) -> u32 {
        match self.total {
            0 => 0,
            total => (self.prefetch * 100 / total) as u32,
        }
    }

    /// Whether another prefetch read may start while more urgent reads are in flight.
    fn allows(&self, limit_pct: u32) -> bool {
        limit_pct >= 100
            || (limit_pct > 0 && self.prefetch * 100 <= u64::from(limit_pct) * self.total)
    }
}

fn is_prefetch(level: IoPriority) -> bool {
    level <= IoPriority::Prefetch
}

struct SchedState {
    ready: ReadyQueue,
    in_flight: usize,
    in_flight_other: usize,
    /// Reads in flight above `Prefetch`, and at or below it.
    in_flight_urgent: usize,
    in_flight_prefetch: usize,
    prefetch: PrefetchShare,
    misses: std::collections::VecDeque<DeadlineMiss>,
    /// Decoded bytes waiting for their requester: charged at admission when the sizes are
    /// known, else when read.
    unclaimed: u64,
    /// Stored bytes admitted and not yet decoded.
    stored: u64,
    /// Requests in the decode stage, so shutdown can cancel them.
    decoding: BTreeMap<u64, Arc<Cell>>,
    /// Reads waiting for a decode job, by class (`High`, then `Background`), each in request
    /// priority order, then admission order.
    stage: [BTreeMap<(std::cmp::Reverse<usize>, u64), Staged>; 2],
    /// Decode jobs outstanding in each class, at most the pool's workers, so a job's `scope`
    /// wait can nest only the other outstanding decode jobs, never the backlog. Each job
    /// decodes one read, so a nested job returns after it.
    stage_jobs: [usize; 2],
    stage_seq: u64,
    paused: bool,
    shutdown: bool,
    next_seq: u64,
    completions: u64,
    /// Reads whose bytes are still being fetched (IO-17), with why: [`Io::pump`] queues them
    /// again. They stay `InFlight`, so a cancel marks them and the pump drops them.
    parked: Vec<(Queued, IoError)>,
}

struct Shared {
    state: Mutex<SchedState>,
    work: Condvar,
    vfs: Arc<Vfs>,
    backend: RwLock<Arc<dyn ReadBackend>>,
    residency: Arc<ResidencyManager>,
    config: IoConfig,
    stats: Counters,
    /// The decode stage's pool ([`Io::with_jobs`]).
    jobs: RwLock<Option<Arc<JobSystem>>>,
    /// No IO threads: reads are served on the caller's thread ([`Io::inline`]).
    inline: bool,
}

/// A read in the decode stage, waiting for a job.
struct Staged {
    items: Vec<Queued>,
    blocks: StoredBlocks,
    lo: Option<u64>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, SchedState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn release_bytes(&self, bytes: u64) {
        let mut state = self.lock();
        state.unclaimed = state.unclaimed.saturating_sub(bytes);
        self.work.notify_all();
    }
}

/// The engine's IO service. Reads run on its own IO threads (README §8.2), never on the
/// caller's thread, except in a browser build, which has no threads ([`Io::inline`]).
pub struct Io {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Io {
    /// An IO service with `config.threads` IO threads. A browser build (wasm32) has no threads
    /// to read on, so there this is [`Io::inline`].
    pub fn new(vfs: Arc<Vfs>, residency: Arc<ResidencyManager>, config: IoConfig) -> Self {
        Self::start(vfs, residency, config, cfg!(target_arch = "wasm32"))
    }

    /// An IO service with no IO threads (IO-16): each read is served on the thread that submits
    /// it, or that waits for or resumes it, with the same priorities, admission, coalescing and
    /// checks as on IO threads, and is decoded there (never on decode jobs). A browser build
    /// (wasm32) reads this way from memory mounts, such as the package it fetched whole. A wait
    /// on a read that cannot start (the service is paused, or `io.max_in_flight_mb` holds it) is
    /// an error rather than a wait nothing would end.
    pub fn inline(vfs: Arc<Vfs>, residency: Arc<ResidencyManager>, config: IoConfig) -> Self {
        Self::start(vfs, residency, config, true)
    }

    fn start(
        vfs: Arc<Vfs>,
        residency: Arc<ResidencyManager>,
        config: IoConfig,
        inline: bool,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(SchedState {
                ready: ReadyQueue::new(config.promote, config.max_wait),
                in_flight: 0,
                in_flight_other: 0,
                in_flight_urgent: 0,
                in_flight_prefetch: 0,
                prefetch: PrefetchShare::default(),
                misses: std::collections::VecDeque::new(),
                unclaimed: 0,
                stored: 0,
                decoding: BTreeMap::new(),
                stage: [BTreeMap::new(), BTreeMap::new()],
                stage_jobs: [0, 0],
                parked: Vec::new(),
                stage_seq: 0,
                paused: false,
                shutdown: false,
                next_seq: 0,
                completions: 0,
            }),
            work: Condvar::new(),
            vfs,
            backend: RwLock::new(Arc::new(VfsBackend)),
            residency,
            config,
            stats: Counters::default(),
            jobs: RwLock::new(None),
            inline,
        });
        let count = if inline { 0 } else { config.threads.max(1) };
        let threads = (0..count)
            .map(|index| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("euc-io-{index}"))
                    .spawn(move || {
                        // PLAT-20: an overflow on this thread is reported too.
                        let _ = euc_platform::guard_current_thread();
                        // Streamed payload bytes are `Streaming`'s, in flight and resident
                        // (IO-38): what this thread allocates is charged there, and its counters
                        // reach the totals before it exits, as the kernel's workers' do.
                        euc_memory::with_tag(euc_memory::MemTag::Streaming, || io_thread(&shared));
                        euc_memory::flush_thread_counters();
                    })
                    .expect("spawn an IO thread")
            })
            .collect();
        Self { shared, threads }
    }

    /// Reads through `backend` from now on, such as a [`crate::SimulatedBackend`]. Reads in
    /// flight finish on the old one.
    pub fn with_backend(self, backend: Box<dyn ReadBackend>) -> Self {
        *self
            .shared
            .backend
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = Arc::from(backend);
        self
    }

    /// Decodes package blocks on `jobs` instead of on the IO threads. A pool with no workers, or
    /// a shuffle pool, cannot take them, and the IO threads still decode.
    pub fn with_jobs(self, jobs: Arc<JobSystem>) -> Self {
        *self
            .shared
            .jobs
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(jobs);
        self
    }

    pub fn vfs(&self) -> &Arc<Vfs> {
        &self.shared.vfs
    }

    pub fn residency(&self) -> &Arc<ResidencyManager> {
        &self.shared.residency
    }

    pub fn config(&self) -> IoConfig {
        self.shared.config
    }

    /// Queues a read and returns at once.
    pub fn request(&self, request: IoRequest) -> RequestHandle {
        let sizes = self.shared.vfs.stored_sizes(&request.source);
        let now = Instant::now();
        let mut state = self.shared.lock();
        let seq = state.next_seq;
        state.next_seq += 1;
        let cell = Arc::new(Cell {
            seq,
            state: Mutex::new(CellState {
                status: RequestStatus::Queued,
                bytes: None,
                completion: None,
            }),
            done: Condvar::new(),
        });
        let mut queued = Queued::new(Arc::clone(&cell), request, now);
        queued.sizes = sizes;
        state.ready.push(queued);
        drop(state);
        self.shared.stats.submitted.fetch_add(1, Ordering::Relaxed);
        self.shared.work.notify_one();
        if self.shared.inline {
            serve_inline(&self.shared);
        }
        RequestHandle {
            cell,
            shared: Arc::clone(&self.shared),
        }
    }

    /// Holds queued requests until [`Io::resume`]. Reads in flight finish. For tools and tests.
    pub fn pause(&self) {
        self.shared.lock().paused = true;
    }

    pub fn resume(&self) {
        self.shared.lock().paused = false;
        self.shared.work.notify_all();
        if self.shared.inline {
            serve_inline(&self.shared);
        }
    }

    /// Queues again the reads that were waiting for bytes being fetched over HTTP (IO-17), so
    /// those whose bytes are in now complete; the rest wait again. A browser build calls this
    /// once a frame. Returns how many reads were queued again.
    pub fn pump(&self) -> usize {
        self.shared.vfs.end_fetch_frame();
        let now = Instant::now();
        let mut state = self.shared.lock();
        let parked = std::mem::take(&mut state.parked);
        let mut queued = 0;
        for (mut item, _) in parked {
            {
                let mut cell = item.cell.lock();
                if cell.status == RequestStatus::Cancelled {
                    continue;
                }
                cell.status = RequestStatus::Queued;
            }
            // Its wait so far counts for aging, not again from now.
            item.next_aging = item.next_aging.min(now);
            state.ready.push(item);
            queued += 1;
        }
        drop(state);
        if queued > 0 {
            self.shared.work.notify_all();
            if self.shared.inline {
                serve_inline(&self.shared);
            }
        }
        queued
    }

    pub fn stats(&self) -> IoStats {
        let fetches = self.shared.vfs.fetch_stats();
        let state = self.shared.lock();
        let c = &self.shared.stats;
        IoStats {
            submitted: c.submitted.load(Ordering::Relaxed),
            completed: c.completed.load(Ordering::Relaxed),
            failed: c.failed.load(Ordering::Relaxed),
            cancelled: c.cancelled.load(Ordering::Relaxed),
            bytes_read: c.bytes_read.load(Ordering::Relaxed),
            deadline_misses: std::array::from_fn(|i| c.misses[i].load(Ordering::Relaxed)),
            promotions: state.ready.promotions,
            queued: state.ready.len(),
            in_flight: state.in_flight,
            unclaimed_bytes: state.unclaimed,
            device_reads: c.device_reads.load(Ordering::Relaxed),
            coalesced: c.coalesced.load(Ordering::Relaxed),
            prefetch_share_pct: state.prefetch.pct(),
            stored_bytes: state.stored,
            decodes: c.decodes.load(Ordering::Relaxed),
            io_thread_decodes: c.io_thread_decodes.load(Ordering::Relaxed),
            decode_ns: c.decode_ns.load(Ordering::Relaxed),
            parked: state.parked.len(),
            fetch_bytes_in_flight: fetches.bytes_in_flight,
            fetched_bytes: fetches.bytes_fetched,
            fetch_budget: fetches.bytes_budget,
            fetch_evictions: fetches.evictions,
        }
    }
}

impl Io {
    /// The last [`RECENT_MISSES`] requests that finished after their deadline, oldest first.
    pub fn recent_misses(&self) -> Vec<DeadlineMiss> {
        self.shared.lock().misses.iter().cloned().collect()
    }
}

impl Drop for Io {
    fn drop(&mut self) {
        {
            let mut state = self.shared.lock();
            state.shutdown = true;
            let parked: Vec<Queued> = state.parked.drain(..).map(|(item, _)| item).collect();
            for item in state.ready.drain().into_iter().chain(parked) {
                let mut cell = item.cell.lock();
                cell.status = RequestStatus::Cancelled;
                item.cell.done.notify_all();
            }
            cancel_stage(&self.shared, &mut state);
        }
        self.shared.work.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        // A read the IO threads staged meanwhile. Decode jobs are not waited for: each stops
        // before its next block, and a job that holds the last reference to the pool drops it
        // safely (`JobSystem::drop` never joins its own thread).
        cancel_stage(&self.shared, &mut self.shared.lock());
    }
}

/// Marks every request in the decode stage `Cancelled`, and finishes the ones no job has
/// taken yet, releasing their charges.
fn cancel_stage(shared: &Shared, state: &mut SchedState) {
    for (_, cell) in std::mem::take(&mut state.decoding) {
        cell.lock().status = RequestStatus::Cancelled;
        cell.done.notify_all();
    }
    let now = Instant::now();
    for class in 0..2 {
        for (_, staged) in std::mem::take(&mut state.stage[class]) {
            for item in &staged.items {
                finish(shared, state, item, Err(IoError::Cancelled), now);
            }
        }
    }
}

/// A read admitted from the queue: its lead request, the requests coalesced with it, and
/// whether a read above `Prefetch` was in flight when it started.
struct Admitted {
    lead: Queued,
    group: Vec<Queued>,
    contended: bool,
}

fn io_thread(shared: &Arc<Shared>) {
    loop {
        let admitted = {
            let mut state = shared.lock();
            loop {
                if state.shutdown {
                    return;
                }
                let now = Instant::now();
                if let Some(admitted) = admit_next(shared, &mut state, now) {
                    break admitted;
                }
                let wake = state
                    .ready
                    .next_change()
                    .map(|at| at.saturating_duration_since(now))
                    .unwrap_or(Duration::from_millis(500))
                    .clamp(Duration::from_millis(1), Duration::from_millis(500));
                state = shared
                    .work
                    .wait_timeout(state, wake)
                    .unwrap_or_else(|poison| poison.into_inner())
                    .0;
            }
        };
        serve(shared, admitted);
    }
}

/// An inline service's reads (IO-16): serves queued reads on this thread until none can start.
fn serve_inline(shared: &Arc<Shared>) {
    loop {
        let admitted = {
            let mut state = shared.lock();
            if state.shutdown {
                return;
            }
            admit_next(shared, &mut state, Instant::now())
        };
        match admitted {
            Some(admitted) => serve(shared, admitted),
            None => return,
        }
    }
}

/// Takes the next read that may start now off the queue, charged and marked in flight; `None`
/// when the service is paused or nothing may start.
fn admit_next(shared: &Shared, state: &mut SchedState, now: Instant) -> Option<Admitted> {
    if state.paused {
        return None;
    }
    let config = &shared.config;
    let reserve = config.critical_reserve();
    let slots = config.threads.max(1) - reserve;
    let others_allowed = state.in_flight_other < slots;
    let prefetch_allowed = state.in_flight_urgent == 0
        || config.prefetch_bandwidth_pct >= 100
        || (state.in_flight_prefetch == 0 && state.prefetch.allows(config.prefetch_bandwidth_pct));
    let held = state.stored + state.unclaimed;
    let max = config.max_in_flight_bytes;
    // IO-05 ruling 2: a request with known sizes runs when they fit with what is held, or alone;
    // one without runs while less than the limit is held. A coalesced group is admitted as one
    // read: its lead is checked, and its neighbours are charged with it.
    let admit = |item: &Queued| match item.sizes {
        Some((stored, decoded)) => {
            held.saturating_add(stored).saturating_add(decoded) <= max || held == 0
        }
        None => held < max,
    };
    let mut lead = state
        .ready
        .pop_admitted(now, others_allowed, prefetch_allowed, admit)?;
    let mut group = state
        .ready
        .take_neighbours(&lead, config.coalesce_gap_bytes);
    // Charged and marked in flight in the critical section that admitted them, so another IO
    // thread sees the charge before it decides, and no reader sees a charged request still
    // `Queued`: `cancel` keys on `InFlight` once a request has left the queue.
    for item in std::iter::once(&mut lead).chain(group.iter_mut()) {
        if let Some((stored, decoded)) = item.sizes {
            state.stored += stored;
            state.unclaimed += decoded;
            item.charged = (stored, decoded);
        }
        let mut cell = item.cell.lock();
        if cell.status == RequestStatus::Queued {
            cell.status = RequestStatus::InFlight;
        }
    }
    let contended = state.in_flight_urgent > 0;
    state.in_flight += 1;
    if lead.level != IoPriority::Critical {
        state.in_flight_other += 1;
    }
    if is_prefetch(lead.level) {
        state.in_flight_prefetch += 1;
    } else {
        state.in_flight_urgent += 1;
    }
    Some(Admitted {
        lead,
        group,
        contended,
    })
}

/// Reads an admitted read through the backend, then finishes its requests, or hands its blocks
/// to the decode stage. An inline service decodes on this thread.
fn serve(shared: &Arc<Shared>, admitted: Admitted) {
    let Admitted {
        lead,
        mut group,
        contended,
    } = admitted;
    let level = lead.level;
    let mut items = vec![lead];
    items.append(&mut group);
    let backend = Arc::clone(
        &shared
            .backend
            .read()
            .unwrap_or_else(|poison| poison.into_inner()),
    );
    shared.stats.device_reads.fetch_add(1, Ordering::Relaxed);
    shared
        .stats
        .coalesced
        .fetch_add(items.len() as u64 - 1, Ordering::Relaxed);
    let merged = merged_source(&items);
    let read = match &merged {
        None => backend.read_stored(&shared.vfs, &items[0].request.source),
        Some((source, _)) => backend.read_stored(&shared.vfs, source),
    };
    let lo = merged.map(|(_, lo)| lo);
    let read_bytes = match &read {
        Ok(StoredRead::Ready(bytes)) => bytes.len() as u64,
        Ok(StoredRead::Blocks(blocks)) => blocks.stored_len(),
        Err(_) => 0,
    };
    let jobs = if shared.inline {
        None
    } else {
        decode_pool(shared)
    };
    let mut state = shared.lock();
    state.in_flight -= 1;
    if level != IoPriority::Critical {
        state.in_flight_other -= 1;
    }
    if is_prefetch(level) {
        state.in_flight_prefetch -= 1;
    } else {
        state.in_flight_urgent -= 1;
    }
    state
        .prefetch
        .record(read_bytes, is_prefetch(level), contended);
    if let Err(err @ IoError::Pending { .. }) = &read {
        // Bytes still being fetched (IO-17): park the reads; `pump` queues them again. The
        // charge comes back, and is taken again when they are admitted again.
        for mut item in items {
            let (stored, decoded) = item.charged;
            state.stored = state.stored.saturating_sub(stored);
            state.unclaimed = state.unclaimed.saturating_sub(decoded);
            item.charged = (0, 0);
            state.parked.push((item, err.clone()));
        }
        drop(state);
        shared.work.notify_all();
        return;
    }
    let blocks = match read {
        Ok(StoredRead::Blocks(blocks)) => blocks,
        ready => {
            let now = Instant::now();
            let read = ready.map(|read| match read {
                StoredRead::Ready(bytes) => bytes,
                StoredRead::Blocks(_) => unreachable!("matched above"),
            });
            for (item, result) in items.iter().zip(split_group(&items, read, lo)) {
                finish(shared, &mut state, item, result, now);
            }
            drop(state);
            shared.work.notify_all();
            return;
        }
    };
    match jobs {
        Some(jobs) => {
            // The decode stage: this thread goes back to reading. A job is spawned only
            // while the class has fewer than the pool's workers; the others take this read
            // from the queue when they are free.
            for item in &items {
                state.decoding.insert(item.cell.seq, Arc::clone(&item.cell));
            }
            let priority = decode_priority(level);
            let class = decode_class(priority);
            let key = (std::cmp::Reverse(level.index()), state.stage_seq);
            state.stage_seq += 1;
            state.stage[class].insert(key, Staged { items, blocks, lo });
            let spawn = state.stage_jobs[class] < jobs.worker_count();
            if spawn {
                state.stage_jobs[class] += 1;
            }
            drop(state);
            shared.work.notify_all();
            if spawn {
                spawn_decode_job(StageSlot::new(shared, class), &jobs);
            }
        }
        None => {
            drop(state);
            shared
                .stats
                .io_thread_decodes
                .fetch_add(1, Ordering::Relaxed);
            decode_and_finish(shared, items, blocks, lo, None);
        }
    }
}

const DECODE_REQUEST_JOB: JobDesc = JobDesc {
    name: "euc.io.decode",
    priority: TaskPriority::Background,
    // The decoded bytes are streamed payload: `Streaming`'s, wherever they are freed (IO-38).
    tag: euc_memory::MemTag::Streaming,
};

/// The module spec's Threading mapping: `Critical` and `Visible` decode at `High`, `Near`,
/// `Prefetch` and `Background` at `Background`, the streaming class.
fn decode_priority(level: IoPriority) -> TaskPriority {
    if level >= IoPriority::Visible {
        TaskPriority::High
    } else {
        TaskPriority::Background
    }
}

/// The stage class of a decode priority: 0 for `High`, 1 for `Background`.
fn decode_class(priority: TaskPriority) -> usize {
    usize::from(priority != TaskPriority::High)
}

/// The decode stage's pool, when it can take jobs nobody waits for.
fn decode_pool(shared: &Shared) -> Option<Arc<JobSystem>> {
    let jobs = shared
        .jobs
        .read()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()?;
    stage_takes_jobs(jobs.worker_count(), jobs.mode()).then_some(jobs)
}

/// Whether a pool can run the decode stage: it has workers and runs jobs nobody waits for, in
/// the normal mode. A shuffle pool runs a job only when something waits on it; a deterministic
/// pool runs a job spawned inside a job on the spot, so each successor would nest inside its
/// parent, and it runs one job at a time anyway.
fn stage_takes_jobs(workers: usize, mode: JobMode) -> bool {
    workers > 0 && matches!(mode, JobMode::Normal)
}

/// A decode job's place in its class's count. Made before the job is spawned and moved into
/// it, so a job dropped without running still gives its place back.
struct StageSlot {
    shared: Arc<Shared>,
    class: usize,
    /// The place passed to a successor, or already given back.
    released: bool,
}

impl StageSlot {
    fn new(shared: &Arc<Shared>, class: usize) -> Self {
        Self {
            shared: Arc::clone(shared),
            class,
            released: false,
        }
    }
}

impl Drop for StageSlot {
    fn drop(&mut self) {
        if !self.released {
            let mut state = self.shared.lock();
            state.stage_jobs[self.class] = state.stage_jobs[self.class].saturating_sub(1);
            drop(state);
            self.shared.work.notify_all();
        }
    }
}

/// The decode priority of a stage class.
fn class_priority(class: usize) -> TaskPriority {
    if class == 0 {
        TaskPriority::High
    } else {
        TaskPriority::Background
    }
}

fn spawn_decode_job(slot: StageSlot, pool: &Arc<JobSystem>) {
    let job_pool = Arc::clone(pool);
    pool.spawn(
        JobDesc {
            priority: class_priority(slot.class),
            ..DECODE_REQUEST_JOB
        },
        move || decode_job(slot, job_pool),
    );
}

/// One decode job: decodes its class's next staged read, then hands its place to a successor
/// at the back of the lane while reads wait, or gives it back. One read a job, so a job run
/// inside another's `scope` wait returns after one read, and `High` work queued meanwhile is
/// picked up first.
fn decode_job(mut slot: StageSlot, pool: Arc<JobSystem>) {
    let class = slot.class;
    let staged = slot.shared.lock().stage[class].pop_first().map(|(_, s)| s);
    if let Some(staged) = staged {
        decode_and_finish(
            &slot.shared,
            staged.items,
            staged.blocks,
            staged.lo,
            Some((&pool, class_priority(class))),
        );
    }
    let hand_on = {
        let mut state = slot.shared.lock();
        let more = !state.stage[class].is_empty() && !state.shutdown;
        if !more {
            state.stage_jobs[class] = state.stage_jobs[class].saturating_sub(1);
        }
        more
    };
    slot.released = true;
    if hand_on {
        spawn_decode_job(StageSlot::new(&slot.shared, class), &pool);
    } else {
        slot.shared.work.notify_all();
    }
}

/// Decodes a read's blocks once, cuts each request's part and finishes them. A request
/// cancelled meanwhile stops the decode before its next block when it is the group's only one.
fn decode_and_finish(
    shared: &Shared,
    items: Vec<Queued>,
    blocks: StoredBlocks,
    lo: Option<u64>,
    jobs: Option<(&JobSystem, TaskPriority)>,
) {
    let cancelled = || {
        items
            .iter()
            .all(|item| item.cell.lock().status == RequestStatus::Cancelled)
    };
    let start = Instant::now();
    let result = blocks.decode_on(jobs, &cancelled);
    let now = Instant::now();
    shared.stats.decodes.fetch_add(1, Ordering::Relaxed);
    shared.stats.decode_ns.fetch_add(
        u64::try_from((now - start).as_nanos()).unwrap_or(u64::MAX),
        Ordering::Relaxed,
    );
    let mut state = shared.lock();
    for item in &items {
        state.decoding.remove(&item.cell.seq);
    }
    for (item, result) in items.iter().zip(split_group(&items, result, lo)) {
        finish(shared, &mut state, item, result, now);
    }
    drop(state);
    shared.work.notify_all();
}

/// Each request's part of one read: the whole read for a request read alone, its range of the
/// union for a coalesced group starting at `lo`.
fn split_group(
    items: &[Queued],
    read: Result<Vec<u8>, IoError>,
    lo: Option<u64>,
) -> Vec<Result<Vec<u8>, IoError>> {
    let Some(lo) = lo else {
        return vec![read];
    };
    items
        .iter()
        .map(|item| match &read {
            Ok(bytes) => {
                let (_, start, end) = byte_range(&item.request.source).expect("a coalesced range");
                let clamp = |at: u64| ((at - lo) as usize).min(bytes.len());
                Ok(bytes[clamp(start)..clamp(end)].to_vec())
            }
            Err(err) => Err(err.clone()),
        })
        .collect()
}

/// Hands a finished read to its request, and releases what admission charged: the stored
/// bytes now, the decoded bytes when the requester claims them (or now, when it never will).
fn finish(
    shared: &Shared,
    state: &mut SchedState,
    item: &Queued,
    result: Result<Vec<u8>, IoError>,
    now: Instant,
) {
    let (stored, decoded) = item.charged;
    state.stored = state.stored.saturating_sub(stored);
    state.unclaimed = state.unclaimed.saturating_sub(decoded);
    let index = state.completions;
    state.completions += 1;
    let mut cell = item.cell.lock();
    if cell.status == RequestStatus::Cancelled {
        return;
    }
    cell.completion = Some(index);
    if let Deadline::By(at) = item.request.deadline
        && now > at
    {
        shared.stats.misses[item.request.priority.index()].fetch_add(1, Ordering::Relaxed);
        if state.misses.len() == RECENT_MISSES {
            state.misses.pop_front();
        }
        state.misses.push_back(DeadlineMiss {
            source: item.request.source.clone(),
            priority: item.request.priority,
            category: item.request.category,
            tag: item.request.tag.clone(),
            late: now - at,
        });
    }
    match result {
        Ok(bytes) => {
            let len = bytes.len() as u64;
            state.unclaimed += len;
            shared.stats.bytes_read.fetch_add(len, Ordering::Relaxed);
            shared.stats.completed.fetch_add(1, Ordering::Relaxed);
            if let IoSource::Asset { id, level } = item.request.source {
                shared.residency.admit(
                    id,
                    item.request.category,
                    level,
                    len,
                    item.request.priority,
                );
            }
            cell.bytes = Some(bytes);
            cell.status = RequestStatus::Done;
        }
        Err(err) => {
            shared.stats.failed.fetch_add(1, Ordering::Relaxed);
            cell.status = RequestStatus::Failed(err);
        }
    }
    item.cell.done.notify_all();
}

/// The file a byte range is read from.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum RangeFile {
    Path(String),
    Asset(AssetId),
}

/// The file and `[start, end)` of a request that reads a byte range; whole reads have none.
fn byte_range(source: &IoSource) -> Option<(RangeFile, u64, u64)> {
    match source {
        IoSource::AssetRange { id, offset, len } => {
            Some((RangeFile::Asset(*id), *offset, offset.saturating_add(*len)))
        }
        IoSource::Path {
            path,
            offset,
            len: Some(len),
        } => Some((
            RangeFile::Path(path.clone()),
            *offset,
            offset.saturating_add(*len),
        )),
        _ => None,
    }
}

/// One read covering every request of a coalesced group, and where it starts. `None` for a
/// request read alone.
fn merged_source(items: &[Queued]) -> Option<(IoSource, u64)> {
    if items.len() < 2 {
        return None;
    }
    let ranges: Vec<_> = items
        .iter()
        .map(|item| byte_range(&item.request.source))
        .collect::<Option<_>>()?;
    let lo = ranges.iter().map(|r| r.1).min()?;
    let hi = ranges.iter().map(|r| r.2).max()?;
    let source = match &ranges[0].0 {
        RangeFile::Asset(id) => IoSource::AssetRange {
            id: *id,
            offset: lo,
            len: hi - lo,
        },
        RangeFile::Path(path) => IoSource::Path {
            path: path.clone(),
            offset: lo,
            len: Some(hi - lo),
        },
    };
    Some((source, lo))
}

/// A queued request with its current level.
struct Queued {
    cell: Arc<Cell>,
    request: IoRequest,
    /// Stored and decoded bytes from the mount's tables, when it knows them.
    sizes: Option<(u64, u64)>,
    /// What admission charged: stored bytes, then decoded bytes.
    charged: (u64, u64),
    level: IoPriority,
    key: (u8, Instant),
    deadline_promoted: bool,
    next_aging: Instant,
}

impl Queued {
    fn new(cell: Arc<Cell>, request: IoRequest, now: Instant) -> Self {
        let level = request.priority;
        let key = deadline_key(request.deadline, now);
        Self {
            cell,
            request,
            sizes: None,
            charged: (0, 0),
            level,
            key,
            deadline_promoted: false,
            next_aging: now,
        }
    }
}

fn deadline_key(deadline: Deadline, now: Instant) -> (u8, Instant) {
    match deadline {
        Deadline::Asap => (0, now),
        Deadline::By(at) => (0, at),
        Deadline::None => (1, now),
    }
}

/// The ready queue: one EDF set per level, plus indexes for promotion and aging. Every
/// operation is O(log n).
struct ReadyQueue {
    promote: Duration,
    max_wait: Duration,
    items: BTreeMap<u64, Queued>,
    levels: [BTreeSet<((u8, Instant), u64)>; 5],
    /// Requests with a deadline not yet promoted for it.
    by_deadline: BTreeSet<(Instant, u64)>,
    /// When each request next ages.
    by_age: BTreeSet<(Instant, u64)>,
    /// Queued byte-range reads by file, by start offset.
    ranges: BTreeMap<RangeFile, BTreeSet<(u64, u64)>>,
    promotions: u64,
}

impl ReadyQueue {
    fn new(promote: Duration, max_wait: Duration) -> Self {
        Self {
            promote,
            max_wait,
            items: BTreeMap::new(),
            levels: Default::default(),
            by_deadline: BTreeSet::new(),
            by_age: BTreeSet::new(),
            ranges: BTreeMap::new(),
            promotions: 0,
        }
    }

    fn len(&self) -> usize {
        self.items.len()
    }

    fn push(&mut self, mut item: Queued) {
        let seq = item.cell.seq;
        let submitted = item.key.1;
        item.next_aging = submitted + self.max_wait;
        if let Deadline::By(at) = item.request.deadline
            && !item.deadline_promoted
        {
            self.by_deadline.insert((at, seq));
        }
        if item.level < IoPriority::Visible {
            self.by_age.insert((item.next_aging, seq));
        }
        self.levels[item.level.index()].insert((item.key, seq));
        if let Some((file, start, _)) = byte_range(&item.request.source) {
            self.ranges.entry(file).or_default().insert((start, seq));
        }
        self.items.insert(seq, item);
    }

    fn remove(&mut self, seq: u64) -> Option<Queued> {
        let item = self.items.remove(&seq)?;
        self.levels[item.level.index()].remove(&(item.key, seq));
        if let Deadline::By(at) = item.request.deadline {
            self.by_deadline.remove(&(at, seq));
        }
        self.by_age.remove(&(item.next_aging, seq));
        if let Some((file, start, _)) = byte_range(&item.request.source)
            && let Some(set) = self.ranges.get_mut(&file)
        {
            set.remove(&(start, seq));
            if set.is_empty() {
                self.ranges.remove(&file);
            }
        }
        Some(item)
    }

    /// Takes the queued ranges of `lead`'s file that lie within `gap` bytes of it, or of a
    /// range already taken, so one read serves them all. A `Critical` lead takes only other
    /// `Critical` reads, so coalescing never makes it wait on bytes it did not ask for.
    fn take_neighbours(&mut self, lead: &Queued, gap: u64) -> Vec<Queued> {
        let Some((file, mut lo, mut hi)) = byte_range(&lead.request.source) else {
            return Vec::new();
        };
        let critical = lead.level == IoPriority::Critical;
        let mut taken = Vec::new();
        while let Some(set) = self.ranges.get(&file) {
            let next = set.iter().find_map(|&(start, seq)| {
                let item = self.items.get(&seq)?;
                let (_, _, end) = byte_range(&item.request.source)?;
                let near = start <= hi.saturating_add(gap) && end.saturating_add(gap) >= lo;
                let eligible = !critical || item.level == IoPriority::Critical;
                (near && eligible).then_some((seq, start, end))
            });
            let Some((seq, start, end)) = next else {
                break;
            };
            lo = lo.min(start);
            hi = hi.max(end);
            taken.extend(self.remove(seq));
        }
        taken
    }

    fn reprioritise(
        &mut self,
        seq: u64,
        priority: IoPriority,
        deadline: Deadline,
        now: Instant,
    ) -> bool {
        let Some(mut item) = self.remove(seq) else {
            return false;
        };
        item.request.priority = priority;
        item.request.deadline = deadline;
        item.level = priority;
        item.deadline_promoted = false;
        if deadline != Deadline::None {
            item.key = deadline_key(deadline, now);
        }
        let aging = item.next_aging;
        self.push(item);
        // Keep the original aging clock.
        if let Some(item) = self.items.get_mut(&seq)
            && self.by_age.remove(&(item.next_aging, seq))
        {
            item.next_aging = aging;
            self.by_age.insert((aging, seq));
        }
        true
    }

    fn promote(&mut self, seq: u64) {
        let Some(item) = self.items.get_mut(&seq) else {
            return;
        };
        let up = item.level.up();
        if up == item.level {
            return;
        }
        self.levels[item.level.index()].remove(&(item.key, seq));
        item.level = up;
        self.levels[up.index()].insert((item.key, seq));
        self.promotions += 1;
    }

    /// Applies promotion and aging that are due at `now`.
    fn maintain(&mut self, now: Instant) {
        while let Some(&(at, seq)) = self.by_deadline.first() {
            if at > now + self.promote {
                break;
            }
            self.by_deadline.pop_first();
            if let Some(item) = self.items.get_mut(&seq) {
                item.deadline_promoted = true;
            }
            self.promote(seq);
        }
        while let Some(&(at, seq)) = self.by_age.first() {
            if at > now {
                break;
            }
            self.by_age.pop_first();
            self.promote(seq);
            if let Some(item) = self.items.get_mut(&seq)
                && item.level < IoPriority::Visible
            {
                item.next_aging = at + self.max_wait;
                self.by_age.insert((item.next_aging, seq));
            }
        }
    }

    /// The next request to serve: the highest level, then the earliest deadline, then the
    /// oldest. Only `Critical` requests when `others_allowed` is false, and none at or below
    /// `Prefetch` when `prefetch_allowed` is false.
    #[cfg(test)]
    fn pop_next(
        &mut self,
        now: Instant,
        others_allowed: bool,
        prefetch_allowed: bool,
    ) -> Option<Queued> {
        self.pop_admitted(now, others_allowed, prefetch_allowed, |_| true)
    }

    /// [`ReadyQueue::pop_next`] that also leaves a request that is not `Critical` queued when
    /// `admit` refuses it.
    fn pop_admitted(
        &mut self,
        now: Instant,
        others_allowed: bool,
        prefetch_allowed: bool,
        admit: impl Fn(&Queued) -> bool,
    ) -> Option<Queued> {
        self.maintain(now);
        let level = (0..5).rev().find(|level| !self.levels[*level].is_empty())?;
        if level != IoPriority::Critical.index() && !others_allowed {
            return None;
        }
        if level <= IoPriority::Prefetch.index() && !prefetch_allowed {
            return None;
        }
        let (_, seq) = *self.levels[level].first()?;
        if level != IoPriority::Critical.index() && !admit(self.items.get(&seq)?) {
            return None;
        }
        self.remove(seq)
    }

    /// When promotion or aging next changes the order.
    fn next_change(&self) -> Option<Instant> {
        let deadline = self
            .by_deadline
            .first()
            .map(|(at, _)| at.checked_sub(self.promote).unwrap_or(*at));
        let age = self.by_age.first().map(|(at, _)| *at);
        match (deadline, age) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn drain(&mut self) -> Vec<Queued> {
        let seqs: Vec<u64> = self.items.keys().copied().collect();
        seqs.into_iter()
            .filter_map(|seq| self.remove(seq))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryMount;
    use std::sync::PoisonError;

    fn queued(seq: u64, priority: IoPriority, deadline: Deadline, now: Instant) -> Queued {
        let cell = Arc::new(Cell {
            seq,
            state: Mutex::new(CellState {
                status: RequestStatus::Queued,
                bytes: None,
                completion: None,
            }),
            done: Condvar::new(),
        });
        Queued::new(
            cell,
            IoRequest::path(format!("{seq}"), priority).with_deadline(deadline),
            now,
        )
    }

    fn order(queue: &mut ReadyQueue, now: Instant) -> Vec<u64> {
        std::iter::from_fn(|| queue.pop_next(now, true, true).map(|item| item.cell.seq)).collect()
    }

    #[test]
    fn the_decode_stage_skips_pools_that_cannot_take_jobs() {
        assert!(!stage_takes_jobs(4, JobMode::Shuffle { seed: 1 }));
        assert!(!stage_takes_jobs(0, JobMode::Normal));
        assert!(stage_takes_jobs(4, JobMode::Normal));
        assert!(!stage_takes_jobs(
            3,
            JobMode::Deterministic {
                single_thread: false
            }
        ));
    }

    #[test]
    fn levels_then_earliest_deadline_then_submission_order() {
        let now = Instant::now();
        let mut queue = ReadyQueue::new(Duration::from_millis(250), Duration::from_secs(2));
        let later = now + Duration::from_secs(10);
        let sooner = now + Duration::from_secs(5);
        queue.push(queued(0, IoPriority::Near, Deadline::None, now));
        queue.push(queued(1, IoPriority::Near, Deadline::By(later), now));
        queue.push(queued(2, IoPriority::Near, Deadline::By(sooner), now));
        queue.push(queued(3, IoPriority::Background, Deadline::Asap, now));
        queue.push(queued(4, IoPriority::Critical, Deadline::None, now));
        queue.push(queued(5, IoPriority::Near, Deadline::None, now));
        assert_eq!(order(&mut queue, now), [4, 2, 1, 0, 5, 3]);
    }

    #[test]
    fn close_deadlines_promote_once_and_waiting_requests_age() {
        let now = Instant::now();
        let mut queue = ReadyQueue::new(Duration::from_millis(250), Duration::from_secs(2));
        queue.push(queued(0, IoPriority::Near, Deadline::None, now));
        queue.push(queued(
            1,
            IoPriority::Prefetch,
            Deadline::By(now + Duration::from_millis(100)),
            now,
        ));
        assert_eq!(
            order(&mut queue, now),
            [1, 0],
            "promoted to Near, earlier deadline"
        );
        assert_eq!(queue.promotions, 1);

        queue.push(queued(2, IoPriority::Visible, Deadline::None, now));
        queue.push(queued(3, IoPriority::Background, Deadline::None, now));
        let much_later = now + Duration::from_secs(7);
        // 3 waited 7 s and aged three times, Background to Visible. Equal keys keep
        // submission order.
        assert_eq!(order(&mut queue, much_later), [2, 3]);
        queue.push(queued(4, IoPriority::Background, Deadline::None, now));
        queue.push(queued(5, IoPriority::Prefetch, Deadline::None, much_later));
        assert_eq!(
            order(&mut queue, much_later),
            [4, 5],
            "old background work overtakes new prefetch"
        );
    }

    #[test]
    fn critical_only_when_others_are_held_back() {
        let now = Instant::now();
        let mut queue = ReadyQueue::new(Duration::from_millis(250), Duration::from_secs(2));
        queue.push(queued(0, IoPriority::Visible, Deadline::None, now));
        assert!(queue.pop_next(now, false, true).is_none());
        queue.push(queued(1, IoPriority::Critical, Deadline::None, now));
        assert_eq!(queue.pop_next(now, false, true).unwrap().cell.seq, 1);
        assert!(queue.reprioritise(0, IoPriority::Critical, Deadline::Asap, now));
        assert_eq!(queue.pop_next(now, false, true).unwrap().cell.seq, 0);
        assert!(queue.remove(0).is_none());
        let config = IoConfig::default();
        assert_eq!(config.critical_reserve(), 1);
        assert_eq!(
            IoConfig {
                threads: 1,
                ..config
            }
            .critical_reserve(),
            0,
            "one thread still serves everything"
        );
    }

    fn service(threads: usize) -> (Io, Arc<MemoryMount>) {
        let vfs = Arc::new(Vfs::new());
        let mount = Arc::new(MemoryMount::new("test"));
        vfs.mount(Box::new(Arc::clone(&mount)), crate::priority::TEST);
        let io = Io::new(
            vfs,
            Arc::new(ResidencyManager::new([1 << 20; 7])),
            IoConfig {
                threads,
                ..IoConfig::default()
            },
        );
        (io, mount)
    }

    #[test]
    fn io_threads_serve_requests_in_priority_order() {
        let (io, mount) = service(1);
        for n in 0..6 {
            mount.insert(format!("f{n}"), vec![n as u8; 10]);
        }
        io.pause();
        let handles: Vec<RequestHandle> = [
            IoPriority::Background,
            IoPriority::Near,
            IoPriority::Critical,
            IoPriority::Prefetch,
            IoPriority::Visible,
        ]
        .iter()
        .enumerate()
        .map(|(n, priority)| io.request(IoRequest::path(format!("f{n}"), *priority)))
        .collect();
        let missing = io.request(IoRequest::path("nope", IoPriority::Background));
        let cancelled = io.request(IoRequest::path("f5", IoPriority::Critical));
        cancelled.cancel();
        assert_eq!(cancelled.status(), RequestStatus::Cancelled);
        assert_eq!(io.stats().queued, 6);
        io.resume();
        let scope = LoadingScope::begin("test");
        for (n, handle) in handles.iter().enumerate() {
            assert_eq!(handle.wait(&scope).unwrap(), vec![n as u8; 10]);
        }
        assert!(matches!(missing.wait(&scope), Err(IoError::NotFound(_))));
        let finished: Vec<u64> = handles
            .iter()
            .map(|handle| handle.completion_index().unwrap())
            .collect();
        assert_eq!(finished, [4, 2, 0, 3, 1]);
        let stats = io.stats();
        assert_eq!(stats.completed, 5);
        assert_eq!(stats.failed, 1);
        assert_eq!(stats.cancelled, 1);
        assert_eq!(stats.bytes_read, 50);
        assert_eq!(stats.unclaimed_bytes, 0, "wait claims the bytes");
    }

    #[test]
    fn unclaimed_bytes_hold_back_all_but_critical() {
        let vfs = Arc::new(Vfs::new());
        let mount = Arc::new(MemoryMount::new("test"));
        mount.insert("big", vec![0u8; 100]);
        mount.insert("small", vec![1u8; 1]);
        vfs.mount(Box::new(Arc::clone(&mount)), 0);
        let io = Io::new(
            vfs,
            Arc::new(ResidencyManager::default()),
            IoConfig {
                threads: 2,
                max_in_flight_bytes: 50,
                ..IoConfig::default()
            },
        );
        let scope = LoadingScope::begin("test");
        let big = io.request(IoRequest::path("big", IoPriority::Near));
        while !big.status().is_finished() {
            std::thread::yield_now();
        }
        let held = io.request(IoRequest::path("small", IoPriority::Near));
        let critical = io.request(IoRequest::path("small", IoPriority::Critical));
        assert_eq!(critical.wait(&scope).unwrap(), [1]);
        assert_eq!(
            held.wait_timeout(&scope, Duration::from_millis(50)),
            Err(IoError::Timeout)
        );
        assert_eq!(big.take_bytes().unwrap().len(), 100);
        assert_eq!(held.wait(&scope).unwrap(), [1]);
    }

    #[test]
    fn asset_reads_are_admitted_to_residency_and_misses_are_counted() {
        let (io, _mount) = service(2);
        let scope = LoadingScope::begin("test");
        let id = AssetId(42);
        let late = io.request(
            IoRequest::asset(id, 0, IoPriority::Visible)
                .with_deadline(Deadline::By(Instant::now()))
                .with_category(StreamCategory::Textures),
        );
        assert!(matches!(late.wait(&scope), Err(IoError::AssetNotFound(_))));
        assert_eq!(io.stats().deadline_misses[IoPriority::Visible.index()], 1);
        let vfs = io.vfs();
        let mount = MemoryMount::new("assets");
        mount.insert_asset(id, 0, vec![7u8; 64]);
        vfs.mount(Box::new(mount), 1);
        let ok = io.request(
            IoRequest::asset(id, 0, IoPriority::Visible).with_category(StreamCategory::Textures),
        );
        assert_eq!(ok.wait(&scope).unwrap().len(), 64);
        let usage = io.residency().usage();
        assert_eq!(usage[0].used, 64);
        let range = io.request(IoRequest {
            source: IoSource::AssetRange {
                id,
                offset: 60,
                len: 4,
            },
            ..IoRequest::asset(id, 0, IoPriority::Near)
        });
        assert_eq!(range.wait(&scope).unwrap(), [7, 7, 7, 7]);
        let ranged_path = io.request(IoRequest {
            source: IoSource::Path {
                path: "missing".into(),
                offset: 0,
                len: Some(1),
            },
            ..IoRequest::path("x", IoPriority::Near)
        });
        assert!(ranged_path.wait(&scope).is_err());
    }

    /// Records every device read.
    struct Recording {
        reads: Mutex<Vec<IoSource>>,
    }

    impl Recording {
        fn reads(&self) -> Vec<IoSource> {
            self.reads.lock().unwrap().clone()
        }
    }

    impl ReadBackend for Recording {
        fn read(&self, vfs: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError> {
            self.reads.lock().unwrap().push(source.clone());
            VfsBackend.read(vfs, source)
        }
    }

    fn recorded(config: IoConfig) -> (Io, Arc<MemoryMount>, Arc<Recording>) {
        let backend = Arc::new(Recording {
            reads: Mutex::new(Vec::new()),
        });
        let (io, mount) = io_over(config, Box::new(Arc::clone(&backend)));
        (io, mount, backend)
    }

    fn io_over(config: IoConfig, backend: Box<dyn ReadBackend>) -> (Io, Arc<MemoryMount>) {
        let vfs = Arc::new(Vfs::new());
        let mount = Arc::new(MemoryMount::new("test"));
        vfs.mount(Box::new(Arc::clone(&mount)), crate::priority::TEST);
        let io = Io::new(vfs, Arc::new(ResidencyManager::new([1 << 30; 7])), config)
            .with_backend(backend);
        (io, mount)
    }

    /// Holds each visible read (`v<n>`) in flight until the test releases it, and counts the
    /// reads that start. Prefetch reads (`p<n>`) finish at once. The test waits on what has
    /// started, never on time.
    #[derive(Default)]
    struct Gated {
        state: Mutex<GateState>,
        changed: Condvar,
    }

    #[derive(Default)]
    struct GateState {
        visible_started: usize,
        prefetch_started: usize,
        /// Visible reads `v0` to `v<released - 1>` may finish.
        released: usize,
    }

    impl Gated {
        fn wait_until(
            &self,
            done: impl Fn(&GateState) -> bool,
        ) -> std::sync::MutexGuard<'_, GateState> {
            let mut state = self.lock();
            while !done(&state) {
                state = self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            state
        }

        fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
            self.state.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn release(&self, count: usize) {
            self.lock().released = count;
            self.changed.notify_all();
        }
    }

    /// Releases every held read when dropped, so a failed assert ends the test instead of
    /// leaving `Io`'s drop waiting on a read that is never released.
    struct ReleaseAll(Arc<Gated>);

    impl Drop for ReleaseAll {
        fn drop(&mut self) {
            self.0.release(usize::MAX);
        }
    }

    impl ReadBackend for Gated {
        fn read(&self, vfs: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError> {
            let name = match source {
                IoSource::Path { path, .. } => path.as_str(),
                _ => "",
            };
            {
                let mut state = self.lock();
                if let Some(n) = name.strip_prefix('v') {
                    let n: usize = n.parse().unwrap();
                    state.visible_started += 1;
                    self.changed.notify_all();
                    while state.released <= n {
                        state = self
                            .changed
                            .wait(state)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                } else {
                    state.prefetch_started += 1;
                    self.changed.notify_all();
                }
            }
            VfsBackend.read(vfs, source)
        }
    }

    fn range(path: &str, offset: u64, len: u64, priority: IoPriority) -> IoRequest {
        IoRequest {
            source: IoSource::Path {
                path: path.into(),
                offset,
                len: Some(len),
            },
            ..IoRequest::path(path, priority)
        }
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn adjacent_reads_coalesce() {
        let config = IoConfig {
            threads: 1,
            ..IoConfig::default()
        };
        let (io, mount, backend) = recorded(config);
        let data = pattern(64 * 1024);
        mount.insert("pack", data.clone());
        mount.insert("other", vec![9; 10]);
        io.pause();
        let ranges = [(0, 4096), (4096, 4096), (9192, 2000), (64 * 1024 - 10, 100)];
        let handles: Vec<_> = ranges
            .iter()
            .map(|&(offset, len)| io.request(range("pack", offset, len, IoPriority::Near)))
            .collect();
        let whole = io.request(IoRequest::path("other", IoPriority::Near));
        io.resume();
        let scope = LoadingScope::begin("test");
        for (handle, &(offset, len)) in handles.iter().zip(&ranges) {
            let end = (offset + len).min(data.len() as u64) as usize;
            assert_eq!(handle.wait(&scope).unwrap(), data[offset as usize..end]);
        }
        assert_eq!(whole.wait(&scope).unwrap(), [9; 10]);
        assert_eq!(
            backend.reads(),
            [
                IoSource::Path {
                    path: "pack".into(),
                    offset: 0,
                    len: Some(64 * 1024 + 90),
                },
                IoSource::Path {
                    path: "other".into(),
                    offset: 0,
                    len: None,
                },
            ],
            "four ranges with small gaps are one read; a whole-file read is its own"
        );
        let stats = io.stats();
        assert_eq!((stats.device_reads, stats.coalesced), (2, 3));
        assert_eq!(stats.completed, 5);
    }

    #[test]
    fn gap_over_limit_does_not_coalesce() {
        let config = IoConfig {
            threads: 1,
            coalesce_gap_bytes: 1024,
            ..IoConfig::default()
        };
        let (io, mount, backend) = recorded(config);
        mount.insert("pack", pattern(16 * 1024));
        io.pause();
        let near = io.request(range("pack", 0, 100, IoPriority::Near));
        let within = io.request(range("pack", 100 + 1024, 100, IoPriority::Near));
        let far = io.request(range("pack", 8192, 100, IoPriority::Near));
        io.resume();
        let scope = LoadingScope::begin("test");
        for handle in [&near, &within, &far] {
            assert_eq!(handle.wait(&scope).unwrap().len(), 100);
        }
        let reads = backend.reads();
        assert_eq!(reads.len(), 2, "{reads:?}");
        assert!(matches!(
            reads[0],
            IoSource::Path {
                offset: 0,
                len: Some(1224),
                ..
            }
        ));
        assert!(matches!(
            reads[1],
            IoSource::Path {
                offset: 8192,
                len: Some(100),
                ..
            }
        ));
        // With no gap allowed, only touching ranges merge.
        let config = IoConfig {
            threads: 1,
            coalesce_gap_bytes: 0,
            ..IoConfig::default()
        };
        let (io, mount, backend) = recorded(config);
        mount.insert("pack", pattern(1024));
        io.pause();
        let handles = [(0, 10), (10, 10), (21, 10)]
            .map(|(offset, len)| io.request(range("pack", offset, len, IoPriority::Near)));
        io.resume();
        for handle in &handles {
            handle.wait(&scope).unwrap();
        }
        assert_eq!(backend.reads().len(), 2);
    }

    #[test]
    fn critical_read_is_not_widened_by_lower_reads() {
        let config = IoConfig {
            threads: 1,
            ..IoConfig::default()
        };
        let (io, mount, backend) = recorded(config);
        let data = pattern(4096);
        mount.insert("pack", data.clone());
        io.pause();
        let near = io.request(range("pack", 0, 1000, IoPriority::Near));
        let first = io.request(range("pack", 1000, 1000, IoPriority::Critical));
        let second = io.request(range("pack", 2000, 1000, IoPriority::Critical));
        io.resume();
        let scope = LoadingScope::begin("test");
        assert_eq!(first.wait(&scope).unwrap(), data[1000..2000]);
        assert_eq!(second.wait(&scope).unwrap(), data[2000..3000]);
        assert_eq!(near.wait(&scope).unwrap(), data[..1000]);
        assert_eq!(
            backend.reads(),
            [
                IoSource::Path {
                    path: "pack".into(),
                    offset: 1000,
                    len: Some(2000),
                },
                IoSource::Path {
                    path: "pack".into(),
                    offset: 0,
                    len: Some(1000),
                },
            ],
            "the critical reads go together and the near read after them"
        );
        assert_eq!(second.completion_index(), Some(1));
        assert_eq!(near.completion_index(), Some(2));
    }

    #[test]
    fn prefetch_capped_under_contention() {
        const KIB64: usize = 64 * 1024;
        const VISIBLE: usize = 60;
        const PREFETCH: usize = 200;
        let config = IoConfig {
            threads: 4,
            prefetch_bandwidth_pct: 25,
            // Aging off: a prefetch read waiting past `max_wait` would rise to `Near` and pass
            // the cap, which would put the wall clock back into the result.
            max_wait: Duration::from_secs(24 * 60 * 60),
            ..IoConfig::default()
        };
        let backend = Arc::new(Gated::default());
        let (io, mount) = io_over(config, Box::new(Arc::clone(&backend)));
        let _release = ReleaseAll(Arc::clone(&backend));
        for n in 0..PREFETCH {
            mount.insert(format!("p{n}"), vec![1; KIB64]);
        }
        for n in 0..VISIBLE {
            mount.insert(format!("v{n}"), vec![2; KIB64]);
        }
        let scope = LoadingScope::begin("test");
        // The first visible read is admitted before any prefetch, since the highest level goes
        // first, and from then on one visible read is always in flight: every prefetch read
        // below runs beside the stream.
        io.pause();
        let prefetch: Vec<_> = (0..PREFETCH)
            .map(|n| io.request(IoRequest::path(format!("p{n}"), IoPriority::Prefetch)))
            .collect();
        let mut held = io.request(IoRequest::path("v0", IoPriority::Visible));
        io.resume();
        for done in 0..VISIBLE - 1 {
            // With `done` visible reads finished, all 64 KiB, a prefetch read starts while
            // prefetch has at most 25% of the bytes: `p * 100 <= 25 * (done + p)`. It stops one
            // read past that share and starts again only when a visible read finishes.
            let cap = done / 3 + 1;
            let started = backend
                .wait_until(|s| s.prefetch_started >= cap)
                .prefetch_started;
            assert_eq!(started, cap, "with {done} visible reads done");
            // The next visible read is in flight before this one finishes.
            let next = io.request(IoRequest::path(
                format!("v{}", done + 1),
                IoPriority::Visible,
            ));
            drop(backend.wait_until(|s| s.visible_started == done + 2));
            let after = backend.lock().prefetch_started;
            assert_eq!(after, cap);
            backend.release(done + 1);
            assert_eq!(held.wait(&scope).unwrap().len(), KIB64);
            held = next;
        }
        let contended = backend.lock().prefetch_started;
        let share = contended as f64 / (contended + VISIBLE - 1) as f64;
        // Uncapped, the two idle threads would read prefetch as fast as it finishes.
        assert!(
            share <= 0.26,
            "prefetch had {:.0}% of the reads beside the stream",
            share * 100.0
        );
        backend.release(VISIBLE);
        assert_eq!(held.wait(&scope).unwrap().len(), KIB64);
        for handle in &prefetch {
            assert_eq!(
                handle.wait(&scope).unwrap().len(),
                KIB64,
                "prefetch never starves"
            );
        }
    }
}
