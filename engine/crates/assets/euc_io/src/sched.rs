//! The IO service: requests with priorities and deadlines, served by IO threads.
//!
//! Five priority levels, earliest deadline first within a level. A request whose deadline is
//! within `io.promote_ms` is promoted one level, once; a request waiting longer than
//! `io.max_wait_ms` is promoted one level each time that passes (up to `Visible`), so
//! background work cannot starve. `io.critical_reserve_pct` of the IO threads are kept free
//! for `Critical` requests, and other requests wait while `io.max_in_flight_mb` of read bytes
//! are still unclaimed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use euc_asset_db::AssetId;

use crate::residency::{ResidencyManager, StreamCategory};
use crate::{IoError, Vfs};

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
}

#[derive(Default)]
struct Counters {
    submitted: AtomicU64,
    completed: AtomicU64,
    failed: AtomicU64,
    cancelled: AtomicU64,
    bytes_read: AtomicU64,
    misses: [AtomicU64; 5],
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
}

impl Default for IoConfig {
    fn default() -> Self {
        Self {
            threads: 4,
            critical_reserve_pct: 25,
            promote: Duration::from_millis(250),
            max_wait: Duration::from_millis(2000),
            max_in_flight_bytes: 512 * 1024 * 1024,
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

struct SchedState {
    ready: ReadyQueue,
    in_flight: usize,
    in_flight_other: usize,
    unclaimed: u64,
    paused: bool,
    shutdown: bool,
    next_seq: u64,
    completions: u64,
}

struct Shared {
    state: Mutex<SchedState>,
    work: Condvar,
    vfs: Arc<Vfs>,
    residency: Arc<ResidencyManager>,
    config: IoConfig,
    stats: Counters,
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
/// caller's thread.
pub struct Io {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Io {
    pub fn new(vfs: Arc<Vfs>, residency: Arc<ResidencyManager>, config: IoConfig) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(SchedState {
                ready: ReadyQueue::new(config.promote, config.max_wait),
                in_flight: 0,
                in_flight_other: 0,
                unclaimed: 0,
                paused: false,
                shutdown: false,
                next_seq: 0,
                completions: 0,
            }),
            work: Condvar::new(),
            vfs,
            residency,
            config,
            stats: Counters::default(),
        });
        let threads = (0..config.threads.max(1))
            .map(|index| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("euc-io-{index}"))
                    .spawn(move || io_thread(&shared))
                    .expect("spawn an IO thread")
            })
            .collect();
        Self { shared, threads }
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
        state
            .ready
            .push(Queued::new(Arc::clone(&cell), request, now));
        drop(state);
        self.shared.stats.submitted.fetch_add(1, Ordering::Relaxed);
        self.shared.work.notify_one();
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
    }

    pub fn stats(&self) -> IoStats {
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
        }
    }
}

impl Drop for Io {
    fn drop(&mut self) {
        {
            let mut state = self.shared.lock();
            state.shutdown = true;
            for item in state.ready.drain() {
                let mut cell = item.cell.lock();
                cell.status = RequestStatus::Cancelled;
                item.cell.done.notify_all();
            }
        }
        self.shared.work.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

fn io_thread(shared: &Shared) {
    loop {
        let item = {
            let mut state = shared.lock();
            loop {
                if state.shutdown {
                    return;
                }
                let now = Instant::now();
                if !state.paused {
                    let reserve = shared.config.critical_reserve();
                    let slots = shared.config.threads.max(1) - reserve;
                    let others_allowed = state.in_flight_other < slots
                        && state.unclaimed < shared.config.max_in_flight_bytes;
                    if let Some(item) = state.ready.pop_next(now, others_allowed) {
                        state.in_flight += 1;
                        if item.level != IoPriority::Critical {
                            state.in_flight_other += 1;
                        }
                        break item;
                    }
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
        {
            let mut cell = item.cell.lock();
            if cell.status == RequestStatus::Queued {
                cell.status = RequestStatus::InFlight;
            }
        }
        let result = read(&shared.vfs, &item.request.source);
        let now = Instant::now();
        let mut state = shared.lock();
        state.in_flight -= 1;
        if item.level != IoPriority::Critical {
            state.in_flight_other -= 1;
        }
        let index = state.completions;
        state.completions += 1;
        let mut cell = item.cell.lock();
        if cell.status == RequestStatus::Cancelled {
            drop(cell);
            drop(state);
            shared.work.notify_all();
            continue;
        }
        cell.completion = Some(index);
        if let Deadline::By(at) = item.request.deadline {
            if now > at {
                shared.stats.misses[item.request.priority.index()].fetch_add(1, Ordering::Relaxed);
            }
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
        drop(cell);
        drop(state);
        shared.work.notify_all();
    }
}

fn read(vfs: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError> {
    match source {
        IoSource::Asset { id, level } => vfs.read_asset(*id, *level),
        IoSource::AssetRange { id, offset, len } => vfs.read_asset_range(*id, *offset, *len),
        IoSource::Path { path, offset, len } => {
            let bytes = vfs.read(path)?;
            let start = (*offset).min(bytes.len() as u64) as usize;
            let end = match len {
                Some(len) => offset.saturating_add(*len).min(bytes.len() as u64) as usize,
                None => bytes.len(),
            };
            if start == 0 && end == bytes.len() {
                Ok(bytes)
            } else {
                Ok(bytes[start..end].to_vec())
            }
        }
    }
}

/// A queued request with its current level.
struct Queued {
    cell: Arc<Cell>,
    request: IoRequest,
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
        if let Deadline::By(at) = item.request.deadline {
            if !item.deadline_promoted {
                self.by_deadline.insert((at, seq));
            }
        }
        if item.level < IoPriority::Visible {
            self.by_age.insert((item.next_aging, seq));
        }
        self.levels[item.level.index()].insert((item.key, seq));
        self.items.insert(seq, item);
    }

    fn remove(&mut self, seq: u64) -> Option<Queued> {
        let item = self.items.remove(&seq)?;
        self.levels[item.level.index()].remove(&(item.key, seq));
        if let Deadline::By(at) = item.request.deadline {
            self.by_deadline.remove(&(at, seq));
        }
        self.by_age.remove(&(item.next_aging, seq));
        Some(item)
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
        if let Some(item) = self.items.get_mut(&seq) {
            if self.by_age.remove(&(item.next_aging, seq)) {
                item.next_aging = aging;
                self.by_age.insert((aging, seq));
            }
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
            if let Some(item) = self.items.get_mut(&seq) {
                if item.level < IoPriority::Visible {
                    item.next_aging = at + self.max_wait;
                    self.by_age.insert((item.next_aging, seq));
                }
            }
        }
    }

    /// The next request to serve: the highest level, then the earliest deadline, then the
    /// oldest. Only `Critical` requests when `others_allowed` is false.
    fn pop_next(&mut self, now: Instant, others_allowed: bool) -> Option<Queued> {
        self.maintain(now);
        let level = (0..5).rev().find(|level| !self.levels[*level].is_empty())?;
        if level != IoPriority::Critical.index() && !others_allowed {
            return None;
        }
        let (_, seq) = *self.levels[level].first()?;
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
        std::iter::from_fn(|| queue.pop_next(now, true).map(|item| item.cell.seq)).collect()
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
        assert!(queue.pop_next(now, false).is_none());
        queue.push(queued(1, IoPriority::Critical, Deadline::None, now));
        assert_eq!(queue.pop_next(now, false).unwrap().cell.seq, 1);
        assert!(queue.reprioritise(0, IoPriority::Critical, Deadline::Asap, now));
        assert_eq!(queue.pop_next(now, false).unwrap().cell.seq, 0);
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
}
