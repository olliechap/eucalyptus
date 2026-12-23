//! Milestone 1 slice of `euc_kernel`: a priority job pool, a fixed tick clock, plugins, and a
//! frame loop that runs phase callbacks.
//!
//! This crate does not depend on `euc_diagnostics`. Diagnostics depends on the kernel instead.
//!
//! [`AppStates`] is the app-level state stack (boot, menu, play, pause) a game defines its own
//! states for.
//!
//! [`pie`] is the game's side of Play in the studio: the `--pie` flags, the control channel
//! over stdin and stdout, and a gate for pause and step.
//!
//! # Splitting work over the pool
//!
//! [`JobSystem::scope`] runs jobs that borrow local data. [`JobSystem::parallel_for`] and
//! [`JobSystem::parallel_chunks_mut`] are built on it. This one draws a CPU frame by bands of
//! rows:
//!
//! ```
//! use euc_kernel::JobSystem;
//!
//! let jobs = JobSystem::new(4);
//! let (width, height) = (320, 180);
//! let mut pixels = vec![0u32; width * height];
//! // Eight rows per job; `offset` is the index of the band's first pixel.
//! jobs.parallel_chunks_mut(&mut pixels, width * 8, |offset, band| {
//!     for (i, px) in band.iter_mut().enumerate() {
//!         let (x, y) = ((offset + i) % width, (offset + i) / width);
//!         *px = 0xff00_0000 | ((x * 255 / width) as u32) << 16 | ((y * 255 / height) as u32) << 8;
//!     }
//! });
//! assert_eq!(pixels[width * height - 1] >> 16 & 0xff, 254);
//! ```
//!
//! In the single-thread deterministic mode the same calls run on the caller's thread.
//!
//! [`code_pin`] records code a holder outside the `World` keeps, so a plugin host can refuse
//! to unmap a library whose code is still held (SCRIPT-31).

#![deny(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod arena;
pub mod code_pin;
mod deque;
mod latency;
pub mod pie;
mod scope;
mod server;
mod settings;
mod states;
mod sync;
mod time_flow;
mod worker;

/// The v2 pool's lock-free parts (KERN-11a): a fixed-capacity Chase-Lev deque of job tokens
/// and the job record arena. Not API: nothing outside the kernel may use them; the `Normal`
/// mode's pool runs on them (KERN-11b). They are reachable here only so
/// the kernel's own loom models (`tests/loom_*.rs`) and its allocation test can drive them.
#[doc(hidden)]
pub mod pool_parts {
    pub use crate::arena::{Arena, LocalFree, RecordState, CHUNK};
    pub use crate::deque::{Deque, Steal, Token};
}

#[cfg(feature = "tools")]
pub use agent_surface::{KernelSurface, SessionKernel};
pub use latency::{
    FramePacingHook, LatencyLog, LatencyMarkers, LatencyPoint, GPU_DONE_DEPTH, LATENCY_SPANS,
};
pub use scope::{Reservation, RowBuffers, Scope, INLINE_JOB_BYTES, MAX_RESERVED_QUEUE_BYTES};
pub use server::{
    LoopClock, ManualLoopClock, ManualTime, ServerRunSummary, SystemLoopClock, TickReport,
};
pub use settings::{kernel_catalogue, kernel_settings, KERNEL_CONFIG_FILE, KERNEL_SETTINGS};
pub use states::{AppStateKind, AppStates};
pub use time_flow::{SlowMotion, TimeFlow, TimeRequest, MAX_FREEZE_S, MAX_GAME_SPEED};

use std::any::Any;
use std::cell::Cell;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use euc_math::{Rng, StreamId};
use euc_memory::MemTag;
use thiserror::Error;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum TaskPriority {
    Critical = 0,
    High = 1,
    Normal = 2,
    Background = 3,
}

#[derive(Clone, Copy, Debug)]
pub struct JobDesc {
    pub name: &'static str,
    pub priority: TaskPriority,
    pub tag: MemTag,
}

/// How a [`JobSystem`] orders its jobs (module spec item 16).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JobMode {
    /// Workers take jobs as they come, most urgent lane first.
    #[default]
    Normal,
    /// Jobs end in one order that depends only on the order the caller spawned them, at any
    /// worker count. Jobs run one at a time in spawn order, priorities ignored, and a job
    /// spawned from inside a job runs there and then. `single_thread` runs every job on the
    /// thread that spawns it, with no workers.
    Deterministic { single_thread: bool },
    /// Jobs wait in one queue and run on the threads that wait for them, in an order drawn
    /// from `seed`: any legal order, the same one for the same seed. It has no workers, and
    /// a job nobody waits for runs when the job system drops.
    Shuffle { seed: u64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JobStats {
    pub submitted: u64,
    pub completed: u64,
    pub panicked: u64,
    /// [`Scope::spawn`] calls whose closure did not fit the job's inline slot (more than
    /// [`INLINE_JOB_BYTES`] bytes, or aligned to more than 16) and went in a box (KERN-34). The
    /// zero-allocation tests assert it stays 0, so a capture that grows past the slot fails a
    /// test.
    pub boxed_spawns: u64,
    /// Jobs a worker took from another worker's deque (KERN-11b). Always 0 outside the
    /// `Normal` mode.
    pub stolen: u64,
    /// Jobs queued in the injector: spawned from a thread that is not one of the pool's
    /// workers, or refused by a full deque (KERN-11b). Always 0 outside the `Normal` mode.
    pub injected: u64,
}

/// What a profiler sees of the job system. Every method does nothing by default, so an
/// implementation overrides only what it records. Install one with [`JobSystem::set_profiler`];
/// with none installed each job costs one relaxed atomic load.
///
/// A hook should not panic. The pool calls the job, wait and park hooks in the middle of its own
/// bookkeeping, so it catches a panic in any of them and carries on: the panic hook has printed
/// the message by then, and the job still runs, its waiters still hear of it and the worker
/// lives. A panic in `frame_mark`, `zone_begin` or `zone_end` reaches the caller of
/// [`JobSystem::frame_mark`] or [`JobSystem::zone`] as usual.
pub trait ProfilerHooks: Send + Sync + 'static {
    /// A job starts on this thread (a worker, or a thread that helps while it waits).
    fn job_begin(&self, _name: &'static str, _priority: TaskPriority) {}
    /// The job that last began on this thread ended, panicking or not.
    fn job_end(&self, _name: &'static str) {}
    /// This thread starts waiting on a job or a scope.
    fn wait_begin(&self) {}
    fn wait_end(&self) {}
    /// A worker found no work and sleeps.
    fn park(&self) {}
    /// A sleeping worker woke.
    fn unpark(&self) {}
    /// A frame began.
    fn frame_mark(&self, _frame: u64) {}
    /// A named zone of work opened on this thread ([`JobSystem::zone`]).
    fn zone_begin(&self, _name: &'static str) {}
    /// The zone that last opened on this thread closed.
    fn zone_end(&self, _name: &'static str) {}
}

/// An open profiler zone; it closes when dropped. From [`JobSystem::zone`].
///
/// A zone closes the zone last opened on the thread that drops it, so it stays on the thread
/// that opened it: it is neither `Send` nor `Sync` (KERN-25).
///
/// ```compile_fail
/// let jobs = euc_kernel::JobSystem::new(0);
/// let zone = jobs.zone("work");
/// std::thread::spawn(move || drop(zone));
/// ```
#[must_use = "a zone closes when it is dropped"]
pub struct Zone {
    name: &'static str,
    hooks: Option<Arc<dyn ProfilerHooks>>,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Drop for Zone {
    fn drop(&mut self) {
        if let Some(hooks) = &self.hooks {
            hooks.zone_end(self.name);
        }
    }
}

/// The installed profiler, if any. `installed` lets the no-profiler path skip the lock.
#[derive(Default)]
struct Profiler {
    installed: AtomicBool,
    hooks: RwLock<Option<Arc<dyn ProfilerHooks>>>,
}

impl Profiler {
    fn get(&self) -> Option<Arc<dyn ProfilerHooks>> {
        if !self.installed.load(Ordering::Relaxed) {
            return None;
        }
        self.hooks
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, hooks: Option<Arc<dyn ProfilerHooks>>) {
        let installed = hooks.is_some();
        *self.hooks.write().unwrap_or_else(PoisonError::into_inner) = hooks;
        self.installed.store(installed, Ordering::Relaxed);
    }
}

/// Calls one profiler hook and stops a panic in it here. A hook is a caller's code behind a safe
/// trait, and the pool calls it where an unwind would drop a job unrun, end a worker or leave a
/// wait early (see the SAFETY comment in `Scope::spawn`).
fn hook(call: impl FnOnce()) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(call)) {
        discard(payload);
    }
}

/// Drops a panic payload where nothing may unwind. A payload's own `Drop` can panic; that
/// second payload is leaked instead of dropped.
fn discard(payload: Box<dyn Any + Send>) {
    if let Err(second) = catch_unwind(AssertUnwindSafe(move || drop(payload))) {
        std::mem::forget(second);
    }
}

/// Calls `wait_end` when a wait ends, including by a panic. Neither hook can unwind out of it.
struct WaitSpan(Option<Arc<dyn ProfilerHooks>>);

impl WaitSpan {
    fn begin(shared: &Shared) -> Self {
        let hooks = shared.profiler.get();
        if let Some(hooks) = &hooks {
            hook(|| hooks.wait_begin());
        }
        Self(hooks)
    }
}

impl Drop for WaitSpan {
    fn drop(&mut self) {
        // The hooks move into the call, so dropping the last reference to them is guarded too.
        if let Some(hooks) = self.0.take() {
            hook(move || hooks.wait_end());
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Pending,
    Done,
    Panicked,
}

struct Completion {
    name: &'static str,
    status: Mutex<Status>,
    cv: Condvar,
}

impl Completion {
    fn status(&self) -> Status {
        *lock(&self.status)
    }

    fn finish(&self, status: Status) {
        *lock(&self.status) = status;
        self.cv.notify_all();
    }
}

/// Completion handle for one job.
#[derive(Clone)]
pub struct JobHandle {
    completion: Arc<Completion>,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for JobHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobHandle")
            .field("name", &self.completion.name)
            .field("status", &self.completion.status())
            .finish()
    }
}

impl JobHandle {
    pub fn is_done(&self) -> bool {
        self.completion.status() != Status::Pending
    }

    pub fn panicked(&self) -> bool {
        self.completion.status() == Status::Panicked
    }

    /// Block until the job ends. While it waits, this thread runs queued jobs, so a job that
    /// waits on another job cannot starve the pool.
    ///
    /// # Panics
    ///
    /// Panics if the job panicked. The worker that ran it survives.
    pub fn wait(&self) {
        // A wait on a job that has already ended is not a wait to the profiler.
        let _span = (!self.is_done()).then(|| WaitSpan::begin(&self.shared));
        loop {
            match self.completion.status() {
                Status::Done => return,
                Status::Panicked => panic!("job `{}` panicked", self.completion.name),
                Status::Pending => {}
            }
            if self.shared.help() {
                continue;
            }
            let status = lock(&self.completion.status);
            if *status == Status::Pending {
                // Short timeout: new queued work does not signal this condvar.
                let _ = self
                    .completion
                    .cv
                    .wait_timeout(status, Duration::from_micros(200));
            }
        }
    }
}

/// What a queued job runs.
enum Work {
    /// A closure in a box: [`JobSystem::spawn`], and [`Scope::spawn`] for a closure too large
    /// for the inline slot.
    Boxed(Box<dyn FnOnce() + Send>),
    /// A scoped closure held in the job itself, with no box (KERN-34): [`Scope::spawn`].
    Inline(scope::InlineJob),
    /// One part of a batch ([`JobSystem::parallel_for`], [`JobSystem::parallel_chunks_mut`]),
    /// which allocates nothing (KERN-31).
    Part(scope::Part),
}

struct Job {
    work: Work,
    name: &'static str,
    priority: TaskPriority,
    /// What the job's allocations are charged to: it runs under `euc_memory::with_tag` of its
    /// [`JobDesc::tag`] (KERN-37).
    tag: MemTag,
    /// The handle's completion, for a job [`JobSystem::spawn`] made. Scoped jobs have none:
    /// their scope counts them.
    completion: Option<Arc<Completion>>,
}

impl Job {
    /// Runs the job and tells its waiters. It never unwinds and never drops the job unrun,
    /// whatever the job or a profiler hook does: scoped jobs rely on both (see the SAFETY
    /// comment in `Scope::spawn`), and a worker that unwound out of here would end.
    fn run(self, shared: &Shared) {
        let name = self.name;
        let priority = self.priority;
        let hooks = shared.profiler.get();
        if let Some(hooks) = &hooks {
            hook(|| hooks.job_begin(name, priority));
        }
        let work = self.work;
        // The tag is restored on the way out, and nothing in here unwinds.
        let status = euc_memory::with_tag(self.tag, || match work {
            Work::Boxed(run) => match catch_unwind(AssertUnwindSafe(run)) {
                Ok(()) => Status::Done,
                Err(payload) => {
                    shared.panicked.fetch_add(1, Ordering::Relaxed);
                    discard(payload);
                    Status::Panicked
                }
            },
            // A part catches its own panic and hands it to its scope.
            Work::Part(part) => {
                part.run(shared);
                Status::Done
            }
            // So does an inline scoped job.
            Work::Inline(job) => {
                job.run(shared, name);
                Status::Done
            }
        });
        // Before `finish`, so a waiter that returns has seen the job end. The hooks move into
        // the call, so dropping the last reference to them is guarded too.
        if let Some(hooks) = hooks {
            hook(move || hooks.job_end(name));
        }
        shared.completed.fetch_add(1, Ordering::Relaxed);
        if let Some(completion) = self.completion {
            completion.finish(status);
        }
    }
}

/// One FIFO lane per [`TaskPriority`]. Workers always take from the most urgent lane first.
/// The ordered modes use only the `Normal` lane.
#[derive(Default)]
struct Queue {
    lanes: [VecDeque<Job>; 4],
    /// [`JobMode::Shuffle`] draws each next job from here.
    shuffle: Option<Rng>,
    shutdown: bool,
    /// Workers parked on [`Shared::work`]. A job queued while none is parked wakes no one: every
    /// awake worker looks at the queue before it parks (KERN-36).
    parked: usize,
}

impl Queue {
    fn pop(&mut self) -> Option<Job> {
        if let Some(rng) = &mut self.shuffle {
            let lane = &mut self.lanes[TaskPriority::Normal as usize];
            let len = u32::try_from(lane.len()).unwrap_or(u32::MAX);
            let index = rng.range_u32(0..len) as usize;
            return lane.remove(index);
        }
        self.lanes.iter_mut().find_map(VecDeque::pop_front)
    }

    fn is_empty(&self) -> bool {
        self.lanes.iter().all(VecDeque::is_empty)
    }
}

#[derive(Default)]
struct Shared {
    mode: JobMode,
    queue: Mutex<Queue>,
    work: Condvar,
    /// In [`JobMode::Deterministic`], held by the one thread running jobs.
    turn: Mutex<()>,
    submitted: AtomicU64,
    completed: AtomicU64,
    panicked: AtomicU64,
    /// Scoped spawns that fell back to a box (KERN-34): [`JobStats::boxed_spawns`].
    boxed_spawns: AtomicU64,
    profiler: Profiler,
    /// Scope states [`JobSystem::scope`] reuses, at most [`scope::SCOPE_STATES_KEPT`] (KERN-31).
    scope_states: Mutex<Vec<Arc<scope::ScopeState>>>,
    /// Workers that have started running their loop: past the standard library's own thread
    /// start, which allocates ([`JobSystem::reserve`] waits for all of them).
    started: AtomicUsize,
    /// The largest `queue_depth` and `scope_states` asked of [`JobSystem::reserve`] (BEH-23).
    reserved_depth: AtomicUsize,
    reserved_states: AtomicUsize,
    /// How many times a scope's caller looks before it parks ([`scope::scope_spin_rounds`]):
    /// 0 with no workers or one CPU, where spinning only holds up the threads it waits for.
    spin_rounds: usize,
    /// The `Normal` mode's deques, injector and job arena, when the pool has workers
    /// (KERN-11b). The ordered modes keep their jobs in `queue`.
    steal: Option<worker::Stealing>,
}

thread_local! {
    /// The address of the job system whose turn this thread holds, or 0.
    static TURN: Cell<usize> = const { Cell::new(0) };
}

impl Shared {
    fn key(&self) -> usize {
        std::ptr::from_ref(self).addr()
    }

    fn holds_turn(&self) -> bool {
        TURN.get() == self.key()
    }

    /// Runs the next queued job on this thread, if there is one. In deterministic mode the job
    /// runs under the turn, so only one runs at a time and they leave the queue in spawn order.
    fn help(&self) -> bool {
        if self.steal.is_some() {
            return self.run_stolen();
        }
        if !matches!(self.mode, JobMode::Deterministic { .. }) || self.holds_turn() {
            return self.run_next();
        }
        let _turn = lock(&self.turn);
        let outer = TURN.replace(self.key());
        let ran = self.run_next();
        TURN.set(outer);
        ran
    }

    fn run_next(&self) -> bool {
        // Bind first so the queue lock is released before the job runs.
        let (job, wake) = {
            let mut queue = lock(&self.queue);
            let job = queue.pop();
            (job, !queue.is_empty() && queue.parked > 0)
        };
        // Jobs are left and a worker is parked: wake it to take the next (KERN-36). Whoever
        // queues into an empty queue wakes the first, so a queued job always has an awake
        // thread that will take it or wake one that does.
        if wake {
            self.work.notify_one();
        }
        job.map(|job| job.run(self)).is_some()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this build can start threads. A browser build runs on the page's one thread (KERN-32).
const THREADS: bool = !cfg!(target_family = "wasm");

/// The workers a pool of `mode` starts when `requested` are asked for.
fn pool_workers(requested: usize, mode: JobMode, threads: bool) -> usize {
    match mode {
        _ if !threads => 0,
        JobMode::Normal
        | JobMode::Deterministic {
            single_thread: false,
        } => requested,
        JobMode::Deterministic {
            single_thread: true,
        }
        | JobMode::Shuffle { .. } => 0,
    }
}

/// A fixed pool of worker threads. With zero workers every job runs inline on the caller.
pub struct JobSystem {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl JobSystem {
    pub fn new(workers: usize) -> Self {
        Self::with_mode(workers, JobMode::Normal)
    }

    /// A pool ordered by `mode`. The single-threaded deterministic mode and the shuffle mode
    /// start no workers, whatever `workers` says, and neither does a browser build (wasm32),
    /// which has only the page's thread: its jobs run inline, in spawn order.
    pub fn with_mode(workers: usize, mode: JobMode) -> Self {
        let workers = pool_workers(workers, mode, THREADS);
        let shuffle = match mode {
            JobMode::Shuffle { seed } => {
                Some(Rng::stream(seed, StreamId::from_name("euc.kernel.shuffle")))
            }
            _ => None,
        };
        let shared = Arc::new(Shared {
            mode,
            queue: Mutex::new(Queue {
                shuffle,
                ..Queue::default()
            }),
            scope_states: Mutex::new(Vec::with_capacity(scope::SCOPE_STATES_KEPT)),
            spin_rounds: scope::scope_spin_rounds(
                workers,
                std::thread::available_parallelism().map_or(1, usize::from),
            ),
            steal: (mode == JobMode::Normal && workers > 0).then(|| worker::Stealing::new(workers)),
            ..Shared::default()
        });
        let workers = (0..workers)
            .map(|index| {
                let shared = Arc::clone(&shared);
                // Guarded, so a stack overflow in a job writes a crash report naming the
                // worker (KERN-42).
                euc_platform::spawn_guarded(
                    std::thread::Builder::new().name(format!("euc-worker-{index}")),
                    move || {
                        shared.started.fetch_add(1, Ordering::Release);
                        if shared.steal.is_some() {
                            worker::worker_loop(&shared, index);
                        } else {
                            worker_loop(&shared);
                        }
                        // What the tagged allocator counted on this thread reaches the totals
                        // before it exits (MEM-10).
                        euc_memory::flush_thread_counters();
                    },
                )
                .expect("spawn job worker")
            })
            .collect();
        Self { shared, workers }
    }

    pub fn worker_count(&self) -> usize {
        self.workers.len()
    }

    pub fn mode(&self) -> JobMode {
        self.shared.mode
    }

    pub fn spawn(&self, desc: JobDesc, job: impl FnOnce() + Send + 'static) -> JobHandle {
        self.submit(desc, Box::new(job))
    }

    fn submit(&self, desc: JobDesc, run: Box<dyn FnOnce() + Send>) -> JobHandle {
        let completion = Arc::new(Completion {
            name: desc.name,
            status: Mutex::new(Status::Pending),
            cv: Condvar::new(),
        });
        self.enqueue(Job {
            work: Work::Boxed(run),
            name: desc.name,
            priority: desc.priority,
            tag: desc.tag,
            completion: Some(Arc::clone(&completion)),
        });
        JobHandle {
            completion,
            shared: Arc::clone(&self.shared),
        }
    }

    /// Runs `job` now or queues it, as the mode says. Queuing allocates only when a lane grows
    /// past the most it has held.
    fn enqueue(&self, job: Job) {
        self.shared.submitted.fetch_add(1, Ordering::Relaxed);
        let (inline, lane) = match self.shared.mode {
            JobMode::Normal => (self.workers.is_empty(), job.priority),
            JobMode::Deterministic { .. } => (
                self.workers.is_empty() || self.shared.holds_turn(),
                TaskPriority::Normal,
            ),
            JobMode::Shuffle { .. } => (false, TaskPriority::Normal),
        };
        if inline {
            job.run(&self.shared);
        } else if self.shared.steal.is_some() {
            // On this worker's deque, or in the injector (KERN-11b).
            self.shared.push_job(job);
        } else {
            // Only a job queued into an empty queue wakes a worker; the worker that takes a job
            // and leaves more wakes the next (`run_next`), so a burst of spawns costs its caller
            // one wake-up, not one a job (KERN-36).
            let wake = {
                let mut queue = lock(&self.shared.queue);
                let was_empty = queue.is_empty();
                queue.lanes[lane as usize].push_back(job);
                was_empty && queue.parked > 0
            };
            if wake {
                self.shared.work.notify_one();
            }
        }
    }

    /// Queues `count` jobs from `make` as [`JobSystem::enqueue`] would, one after another. On a
    /// pool of workers in the `Normal` mode it takes the queue's lock once for all of them and
    /// wakes at most one parked worker a job (KERN-36); the ordered modes and a pool with no
    /// workers queue or run each in turn, so their orders do not change.
    fn enqueue_batch(&self, count: usize, mut make: impl FnMut(usize) -> Job) {
        if !matches!(self.shared.mode, JobMode::Normal) || self.workers.is_empty() {
            for index in 0..count {
                self.enqueue(make(index));
            }
            return;
        }
        self.shared
            .submitted
            .fetch_add(count as u64, Ordering::Relaxed);
        if self.shared.steal.is_some() {
            // On this worker's deque, or in the injector under one lock (KERN-11b).
            self.shared.push_batch(count, &mut make);
            return;
        }
        let wake = {
            let mut queue = lock(&self.shared.queue);
            for index in 0..count {
                let job = make(index);
                queue.lanes[job.priority as usize].push_back(job);
            }
            queue.parked.min(count)
        };
        for _ in 0..wake {
            self.shared.work.notify_one();
        }
    }

    /// Installs `hooks` for every job that starts from now on, replacing any installed before.
    pub fn set_profiler(&self, hooks: Arc<dyn ProfilerHooks>) {
        self.shared.profiler.set(Some(hooks));
    }

    /// Removes the installed profiler.
    pub fn clear_profiler(&self) {
        self.shared.profiler.set(None);
    }

    pub fn profiler(&self) -> Option<Arc<dyn ProfilerHooks>> {
        self.shared.profiler.get()
    }

    /// Opens a zone named `name` on this thread until the returned guard drops, for spans of
    /// work that are not one job. Without a profiler it does nothing and allocates nothing.
    pub fn zone(&self, name: &'static str) -> Zone {
        let hooks = self.shared.profiler.get();
        if let Some(hooks) = &hooks {
            hooks.zone_begin(name);
        }
        Zone {
            name,
            hooks,
            _not_send: std::marker::PhantomData,
        }
    }

    /// Tells the installed profiler a frame began.
    pub fn frame_mark(&self, frame: u64) {
        if let Some(hooks) = self.shared.profiler.get() {
            hooks.frame_mark(frame);
        }
    }

    pub fn stats(&self) -> JobStats {
        JobStats {
            submitted: self.shared.submitted.load(Ordering::Relaxed),
            completed: self.shared.completed.load(Ordering::Relaxed),
            panicked: self.shared.panicked.load(Ordering::Relaxed),
            boxed_spawns: self.shared.boxed_spawns.load(Ordering::Relaxed),
            stolen: self
                .shared
                .steal
                .as_ref()
                .map_or(0, |s| s.stolen.load(Ordering::Relaxed)),
            injected: self
                .shared
                .steal
                .as_ref()
                .map_or(0, |s| s.injected.load(Ordering::Relaxed)),
        }
    }

    /// Run `f` over owned chunks. `deterministic` keeps chunk order on the caller.
    /// Otherwise each chunk is a job and the results are concatenated in chunk order.
    pub fn for_each_chunk<T, R, F>(
        &self,
        mut items: Vec<T>,
        chunk: usize,
        deterministic: bool,
        f: F,
    ) -> Vec<R>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: Fn(Vec<T>) -> Vec<R> + Send + Sync + 'static,
    {
        let chunk = chunk.max(1);
        let mut parts = Vec::new();
        while !items.is_empty() {
            let take = chunk.min(items.len());
            parts.push(items.drain(..take).collect::<Vec<_>>());
        }
        if deterministic || self.workers.is_empty() {
            return parts.into_iter().flat_map(f).collect();
        }
        let f = Arc::new(f);
        let slots = Arc::new(Mutex::new(
            std::iter::repeat_with(|| None)
                .take(parts.len())
                .collect::<Vec<Option<Vec<R>>>>(),
        ));
        let handles: Vec<JobHandle> = parts
            .into_iter()
            .enumerate()
            .map(|(index, part)| {
                let f = Arc::clone(&f);
                let slots = Arc::clone(&slots);
                self.spawn(
                    JobDesc {
                        name: "euc.kernel.for_each_chunk",
                        priority: TaskPriority::Normal,
                        tag: MemTag::Kernel,
                    },
                    move || {
                        let value = f(part);
                        lock(&slots)[index] = Some(value);
                    },
                )
            })
            .collect();
        for handle in &handles {
            handle.wait();
        }
        let mut slots = lock(&slots);
        slots.drain(..).flatten().flatten().collect()
    }
}

fn worker_loop(shared: &Shared) {
    loop {
        {
            let mut queue = lock(&shared.queue);
            while queue.is_empty() {
                if queue.shutdown {
                    return;
                }
                // A panic in either hook must not end the worker: queued jobs need it.
                let hooks = shared.profiler.get();
                if let Some(hooks) = &hooks {
                    hook(|| hooks.park());
                }
                queue.parked += 1;
                queue = shared
                    .work
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
                queue.parked -= 1;
                if let Some(hooks) = hooks {
                    hook(move || hooks.unpark());
                }
            }
        }
        // Another thread may take the job first; then this one looks again.
        shared.help();
    }
}

impl Drop for JobSystem {
    /// Finishes every queued job, then joins the workers. Dropped on one of its own workers (a
    /// job held the last reference), it joins none of them: joining its own thread would fail,
    /// and in the deterministic mode this worker holds the turn another may be waiting for.
    /// Each worker keeps its own reference to the queue, finishes its job, finds the queue shut
    /// down and ends on its own.
    fn drop(&mut self) {
        lock(&self.shared.queue).shutdown = true;
        self.shared.work.notify_all();
        // With no workers (shuffle mode) the queue drains here.
        while self.shared.help() {}
        let current = std::thread::current().id();
        if self.workers.iter().any(|h| h.thread().id() == current) {
            self.workers.clear();
            return;
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
        // A job a worker ran last may have queued more on its way out: run what is left.
        while self.shared.help() {}
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Tick(pub u64);

/// A point between ticks: `tick` plus `fraction` in `[0, 1)`. The canonical view time for
/// interpolation and lag compensation.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug, Default)]
pub struct TickTime {
    pub tick: u64,
    pub fraction: f32,
}

impl TickTime {
    pub const fn new(tick: u64, fraction: f32) -> Self {
        Self { tick, fraction }
    }

    /// The time as fractional ticks, for differences and interpolation.
    pub fn as_ticks_f64(self) -> f64 {
        self.tick as f64 + f64::from(self.fraction)
    }

    /// The time from fractional ticks. Negative or non-finite input gives tick 0.
    pub fn from_ticks_f64(ticks: f64) -> Self {
        if !ticks.is_finite() || ticks <= 0.0 {
            return Self::default();
        }
        let tick = ticks.floor();
        Self {
            tick: tick as u64,
            fraction: ((ticks - tick) as f32).clamp(0.0, 0.999_999_94),
        }
    }

    /// This time moved back by `ticks` (saturating at tick 0), as lag compensation rewinds.
    pub fn rewound(self, ticks: f64) -> Self {
        Self::from_ticks_f64(self.as_ticks_f64() - ticks)
    }
}

/// The default bound on [`TickClock::nudge_time_scale`]: 5% either way, the default of
/// `kernel.max_time_scale_nudge`.
pub const DEFAULT_MAX_TIME_SCALE_NUDGE: f64 = 0.05;

/// The largest nudge bound `kernel.max_time_scale_nudge` allows.
pub const MAX_TIME_SCALE_NUDGE_LIMIT: f64 = 0.05;

/// The most fixed ticks one [`TickClock::advance`] call produces by default, the default of
/// `kernel.max_catchup_ticks`. Time beyond this is dropped, so a long stall (a breakpoint, a slow
/// load) cannot snowball into ever longer catch-up frames.
pub const MAX_TICKS_PER_ADVANCE: u32 = 8;

/// The largest catch-up bound `kernel.max_catchup_ticks` allows.
pub const MAX_CATCHUP_TICKS_LIMIT: u32 = 16;

#[derive(Clone, Debug)]
pub struct TickClock {
    rate: u32,
    tick: u64,
    accumulator: f64,
    alpha: f32,
    time_scale: f64,
    max_nudge: f64,
    max_catchup: u32,
    max_frame_dt: f64,
    dropped: u64,
}

impl TickClock {
    pub fn new(hz: u32) -> Result<Self, KernelError> {
        check_rate(hz)?;
        Ok(Self {
            rate: hz,
            tick: 0,
            accumulator: 0.0,
            alpha: 0.0,
            time_scale: 1.0,
            max_nudge: DEFAULT_MAX_TIME_SCALE_NUDGE,
            max_catchup: MAX_TICKS_PER_ADVANCE,
            max_frame_dt: f64::INFINITY,
            dropped: 0,
        })
    }

    /// Sets the most ticks one [`advance`](Self::advance) produces (1 to 16, the
    /// `kernel.max_catchup_ticks` range).
    pub fn set_max_catchup_ticks(&mut self, max: u32) {
        self.max_catchup = max.clamp(1, MAX_CATCHUP_TICKS_LIMIT);
    }

    /// Sets the longest frame [`advance`](Self::advance) takes in, in seconds
    /// (`kernel.max_frame_dt`). Frame time beyond it is dropped and counted. A new clock has no
    /// bound; a value that is not positive removes it.
    pub fn set_max_frame_dt(&mut self, max: f64) {
        self.max_frame_dt = if max > 0.0 { max } else { f64::INFINITY };
    }

    /// The current tick plus the accumulator fraction (the render interpolation point).
    pub fn now(&self) -> TickTime {
        TickTime {
            tick: self.tick,
            fraction: self.alpha,
        }
    }

    /// Sets the tick time scale for clock sync, clamped to `1 ± max_time_scale_nudge`. Only
    /// tick time changes; frame time and the render clock do not. Non-finite input resets 1.0.
    pub fn nudge_time_scale(&mut self, scale: f64) {
        self.time_scale = if scale.is_finite() {
            scale.clamp(1.0 - self.max_nudge, 1.0 + self.max_nudge)
        } else {
            1.0
        };
    }

    /// Sets the nudge bound (0 to 0.05, the `kernel.max_time_scale_nudge` range). Servers use 0.
    pub fn set_max_time_scale_nudge(&mut self, max: f64) {
        self.max_nudge = if max.is_finite() {
            max.clamp(0.0, MAX_TIME_SCALE_NUDGE_LIMIT)
        } else {
            0.0
        };
        self.nudge_time_scale(self.time_scale);
    }

    pub fn tick(&self) -> Tick {
        Tick(self.tick)
    }

    pub fn tick_rate(&self) -> u32 {
        self.rate
    }

    pub fn tick_dt(&self) -> f64 {
        self.time_scale / f64::from(self.rate)
    }

    /// Render interpolation factor between the last two ticks, in `[0, 1)`.
    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    pub fn time_scale(&self) -> f64 {
        self.time_scale
    }

    /// Ticks skipped because a frame fell more than [`MAX_TICKS_PER_ADVANCE`] behind, and the
    /// deadlines [`App::run_server`] dropped after a stall.
    pub fn dropped_ticks(&self) -> u64 {
        self.dropped
    }

    pub fn set_tick_rate(&mut self, hz: u32) -> Result<(), KernelError> {
        check_rate(hz)?;
        self.rate = hz;
        Ok(())
    }

    /// Advance by one frame of wall time. Returns how many fixed ticks elapsed.
    pub fn advance(&mut self, frame_dt: f64) -> u32 {
        let dt = if frame_dt.is_finite() {
            frame_dt.max(0.0)
        } else {
            0.0
        };
        let step = 1.0 / f64::from(self.rate);
        if dt > self.max_frame_dt {
            self.dropped += ((dt - self.max_frame_dt) * self.time_scale / step) as u64;
        }
        self.accumulator += dt.min(self.max_frame_dt) * self.time_scale;
        let mut produced = 0;
        while self.accumulator >= step && produced < self.max_catchup {
            self.accumulator -= step;
            self.tick += 1;
            produced += 1;
        }
        if self.accumulator >= step {
            self.dropped += (self.accumulator / step) as u64;
            self.accumulator %= step;
        }
        self.alpha = (self.accumulator / step) as f32;
        produced
    }

    /// Advance exactly one tick, leaving the accumulator alone. Used for headless stepping.
    pub fn step(&mut self) -> Tick {
        self.tick += 1;
        Tick(self.tick)
    }
}

fn check_rate(hz: u32) -> Result<(), KernelError> {
    if (10..=240).contains(&hz) {
        Ok(())
    } else {
        Err(KernelError::BadTickRate(hz))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PacedFrame {
    pub dt: f64,
    pub sleep_secs: f64,
}

/// A wall-clock stopwatch for profiling and for budgets reported to people. The kernel owns
/// real time, so code that runs on the fixed tick (where `Instant::now` is linted against)
/// measures through this instead. Never feed its reading into simulation state.
#[derive(Clone, Copy, Debug)]
pub struct Stopwatch {
    start: web_time::Instant,
}

impl Stopwatch {
    pub fn start() -> Self {
        Self {
            start: web_time::Instant::now(),
        }
    }

    /// Wall time since [`Stopwatch::start`].
    pub fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
}

/// Variable render pacing. The caller supplies time so tests do not sleep.
#[derive(Clone, Debug)]
pub struct FramePacer {
    target_dt: f64,
    max_dt: f64,
    last: Option<f64>,
}

impl FramePacer {
    pub fn new(hz: f64) -> Self {
        let hz = if hz < 1.0 { 1.0 } else { hz };
        Self {
            target_dt: 1.0 / hz,
            max_dt: f64::INFINITY,
            last: None,
        }
    }

    pub fn target_dt(&self) -> f64 {
        self.target_dt
    }

    /// The longest `dt` [`pace`](Self::pace) reports, so a stall (a breakpoint, a long load)
    /// does not throw the game forward. Unlimited by default.
    pub fn set_max_dt(&mut self, max: f64) {
        self.max_dt = max.max(0.0);
    }

    /// Forgets the last frame, so the next one reports the target `dt`, as the first does.
    pub fn restart(&mut self) {
        self.last = None;
    }

    /// When the next frame is due, in the caller's seconds: one target `dt` after the last.
    /// `None` before the first frame.
    pub fn next_due(&self) -> Option<f64> {
        self.last.map(|last| last + self.target_dt)
    }

    pub fn pace(&mut self, now_secs: f64) -> PacedFrame {
        let dt = match self.last {
            Some(last) => (now_secs - last).max(0.0),
            None => self.target_dt,
        };
        self.last = Some(now_secs);
        PacedFrame {
            dt: dt.min(self.max_dt),
            sleep_secs: (self.target_dt - dt).max(0.0),
        }
    }
}

/// The player's frame pacing row: `vsync`, `frame_cap`, `unlimited` or `low_latency`.
pub const PACING_KEY: &str = "kernel.pacing";
/// The frame cap's rate in Hz; 0 follows the display.
pub const PACING_HZ_KEY: &str = "kernel.pacing_hz";

/// When a windowed game starts each frame (`kernel.pacing`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pacing {
    /// As soon as the display takes one: the swapchain's present mode paces the frames.
    Vsync,
    /// At most this many frames a second, waiting between them.
    FrameCap(f64),
    /// As fast as frames finish.
    Unlimited,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTime {
    pub frame: u64,
    pub dt: f64,
}

/// Frame phases in the order they run. `Tick` runs once per fixed tick the clock produced,
/// so it can run zero or several times in one frame. Every other phase runs once per frame.
///
/// The network phases bracket simulation: `NetReceive` drains transport before the first tick
/// (inputs and snapshots are fresh for simulation), `PostTick` runs once after the frame's
/// ticks (replication builds packets there), and `NetSend` flushes transport after it.
///
/// `AgentSync` comes after the frame's ticks and sends and before `Extract`: the engine MCP's
/// sync lane runs agents' queued world-touching calls there, with the world at a tick boundary
/// and within a time budget (engine-mcp EMCP-D2). It is off the network path, so a slow call
/// never delays a send.
///
/// `LateLatch` runs last before `Extract`: input re-samples look there and applies it to the
/// local camera only, so a view reaches the frame without waiting for a tick. It is on the
/// input-to-photon path, so it is `Critical`, and the app marks [`LatencyPoint::LateLatch`] as
/// it starts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum FramePhase {
    PumpOs,
    InputSample,
    NetReceive,
    Tick,
    PostTick,
    NetSend,
    AgentSync,
    LateLatch,
    Extract,
    Present,
}

impl FramePhase {
    pub const ALL: [FramePhase; 10] = [
        FramePhase::PumpOs,
        FramePhase::InputSample,
        FramePhase::NetReceive,
        FramePhase::Tick,
        FramePhase::PostTick,
        FramePhase::NetSend,
        FramePhase::AgentSync,
        FramePhase::LateLatch,
        FramePhase::Extract,
        FramePhase::Present,
    ];

    /// The job priority work in this phase runs at. Input and network phases are on the
    /// input-to-photon and receive-to-send paths, so they are `Critical`; simulation is `High`.
    pub const fn priority(self) -> TaskPriority {
        match self {
            FramePhase::InputSample
            | FramePhase::NetReceive
            | FramePhase::NetSend
            | FramePhase::LateLatch => TaskPriority::Critical,
            FramePhase::Tick | FramePhase::PostTick => TaskPriority::High,
            FramePhase::PumpOs
            | FramePhase::AgentSync
            | FramePhase::Extract
            | FramePhase::Present => TaskPriority::Normal,
        }
    }

    /// The phase's zone name for hang reports (`euc_platform::mark_zone`, PLAT-22).
    pub const fn zone(self) -> &'static str {
        match self {
            FramePhase::PumpOs => "kernel.pump_os",
            FramePhase::InputSample => "kernel.input_sample",
            FramePhase::NetReceive => "kernel.net_receive",
            FramePhase::Tick => "kernel.tick",
            FramePhase::PostTick => "kernel.post_tick",
            FramePhase::NetSend => "kernel.net_send",
            FramePhase::AgentSync => "kernel.agent_sync",
            FramePhase::LateLatch => "kernel.late_latch",
            FramePhase::Extract => "kernel.extract",
            FramePhase::Present => "kernel.present",
        }
    }

    /// True for the phases whose delay adds directly to input or network latency.
    pub const fn is_latency_critical(self) -> bool {
        matches!(self.priority(), TaskPriority::Critical)
    }
}

/// A job description for latency-critical work in `phase`, at that phase's priority.
pub const fn phase_job(name: &'static str, phase: FramePhase, tag: MemTag) -> JobDesc {
    JobDesc {
        name,
        priority: phase.priority(),
        tag,
    }
}

pub struct PhaseContext<'a> {
    pub phase: FramePhase,
    /// For `Tick`, the tick being simulated. For other phases, the latest tick.
    pub tick: Tick,
    pub frame: &'a FrameTime,
    pub clock: &'a TickClock,
    pub ticks_this_frame: u32,
    requests: &'a mut ClockRequests,
    time_requests: &'a mut Vec<TimeRequest>,
}

impl PhaseContext<'_> {
    /// Asks for the tick clock's time scale to be `scale` (clock sync's nudge). [`App`] applies
    /// it through [`TickClock::nudge_time_scale`] after the phase, so it is clamped there and
    /// takes effect at the next frame's `advance`; of several requests in a frame, the last one
    /// wins.
    pub fn request_time_scale_nudge(&mut self, scale: f64) {
        self.requests.nudge = Some(scale);
    }

    /// Asks for a change to how fast the game runs: slow motion, a hit stop, a speed (KERN-52).
    /// [`App`] applies it to its [`TimeFlow`] after the phase, in the order asked, and the next
    /// [`App::step_frames`] runs its ticks by it. A host that steps the app itself with
    /// [`App::step_ticks`], as a windowed game does, advances its own flow: there, change the
    /// client's `time_flow`, since this app's is never advanced.
    pub fn request_time(&mut self, request: TimeRequest) {
        self.time_requests.push(request);
    }
}

/// Changes to the tick clock that phase callbacks ask for, which [`App`] applies after each
/// phase. Callbacks see the clock read-only, so the clock keeps one owner. Only the time-scale
/// nudge exists; any later clock request (a server's tick rate on connect, a pause) goes here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClockRequests {
    nudge: Option<f64>,
}

impl ClockRequests {
    /// The time scale asked for and not yet applied.
    pub fn pending_nudge(&self) -> Option<f64> {
        self.nudge
    }
}

pub type PhaseFn = Box<dyn FnMut(&mut PhaseContext<'_>) + Send>;

struct PhaseCallback {
    phase: FramePhase,
    order: i32,
    name: &'static str,
    run: PhaseFn,
}

/// Phase callbacks, kept sorted by phase then `order`. Equal keys keep insertion order.
#[derive(Default)]
pub struct FrameLoop {
    callbacks: Vec<PhaseCallback>,
    requests: ClockRequests,
    /// Asked of the app's [`TimeFlow`] and not yet applied; its room is kept.
    time_requests: Vec<TimeRequest>,
    frame: u64,
    ran: Vec<&'static str>,
    latency: LatencyLog,
}

impl FrameLoop {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_phase_callback(
        &mut self,
        phase: FramePhase,
        order: i32,
        name: &'static str,
        run: impl FnMut(&mut PhaseContext<'_>) + Send + 'static,
    ) {
        self.callbacks.push(PhaseCallback {
            phase,
            order,
            name,
            run: Box::new(run),
        });
        self.callbacks
            .sort_by_key(|callback| (callback.phase, callback.order));
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Records a latency marker for the frame at `t_ns`, from the caller's clock.
    pub fn mark(&mut self, p: LatencyPoint, t_ns: u64) {
        self.latency.mark(p, t_ns);
    }

    /// The last finished frame's latency markers.
    pub fn last_markers(&self) -> &LatencyMarkers {
        self.latency.last()
    }

    /// The latency log, for [`LatencyLog::mark_gpu_done`] and the frame being marked.
    pub fn latency_mut(&mut self) -> &mut LatencyLog {
        &mut self.latency
    }

    /// Registers the frame-pacing hook (the RHI's low-latency provider): it sees every latency
    /// marker, and [`App::step_frames`] lets it hold each frame's start before any phase runs.
    pub fn set_pacing_hook(&mut self, hook: Option<Arc<dyn FramePacingHook>>) {
        self.latency.set_pacing_hook(hook);
    }

    /// Registered callbacks in run order, as `(phase, name)`.
    pub fn callbacks(&self) -> impl Iterator<Item = (FramePhase, &'static str)> + '_ {
        self.callbacks
            .iter()
            .map(|callback| (callback.phase, callback.name))
    }

    fn run_phase(
        &mut self,
        phase: FramePhase,
        tick: Tick,
        frame: &FrameTime,
        clock: &TickClock,
        ticks: u32,
    ) {
        for callback in self.callbacks.iter_mut().filter(|c| c.phase == phase) {
            let mut ctx = PhaseContext {
                phase,
                tick,
                frame,
                clock,
                ticks_this_frame: ticks,
                requests: &mut self.requests,
                time_requests: &mut self.time_requests,
            };
            (callback.run)(&mut ctx);
            self.ran.push(callback.name);
        }
    }
}

pub trait EnginePlugin: Send + Sync {
    fn name(&self) -> &'static str;
    fn dependencies(&self) -> &'static [&'static str] {
        &[]
    }
    /// Whether the plugin opens a window, drives the GPU or plays through an audio device.
    /// [`App::add_plugin`] refuses such a plugin when the app's mode does not present.
    fn needs_presentation(&self) -> bool {
        false
    }
    fn build(&self, app: &mut App);
    /// The plugin's shutdown hook (item 15, KERN-27): what [`App::shutdown`] runs when the app
    /// exits, in reverse plugin order, once. `add_plugin` only borrows a plugin, so it takes the
    /// hook when the plugin is added, after `build`; the hook owns what it needs (the plugin's
    /// shared state). It is given the time left of [`SHUTDOWN_LIMIT`] and should not run past
    /// it. `None`, the default, has nothing to do.
    fn shutdown(&self) -> Option<ShutdownHook> {
        None
    }
}

/// A plugin's shutdown hook ([`EnginePlugin::shutdown`]): the app, and how long is left of
/// [`SHUTDOWN_LIMIT`].
pub type ShutdownHook = Box<dyn FnOnce(&mut App, std::time::Duration) + Send>;

/// The spec's hard limit on an app's shutdown (item 15): every plugin's hook shares it.
pub const SHUTDOWN_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

/// What an [`App`] runs as, and so whether it may present (window, GPU, audio device).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    /// A game client with a window.
    Windowed,
    /// The studio.
    Editor,
    /// No window: agents, tools and offline runs.
    Headless,
    /// A dedicated server.
    Server,
    /// Automated tests.
    Test,
}

impl AppMode {
    /// True for the modes that may open a window, a GPU device or an audio device.
    pub fn presents(self) -> bool {
        matches!(self, AppMode::Windowed | AppMode::Editor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppDesc {
    pub mode: AppMode,
    /// Worker threads. `None` uses the core count minus 2 (`kernel.workers` = 0).
    pub workers: Option<usize>,
    pub tick_rate: u32,
    pub max_catchup_ticks: u32,
    /// The longest frame the tick clock takes in, in seconds.
    pub max_frame_dt: f64,
    pub max_time_scale_nudge: f64,
    pub job_mode: JobMode,
    /// A server tick's busy-time budget, in milliseconds (`kernel.server_tick_budget_ms`).
    /// [`App::run_server`] reports ticks over it; it never cuts a tick short.
    pub server_tick_budget_ms: f64,
    /// `plat.crash_handler`: whether the client's `start_crash_handling` (`euc_client`) installs the crash hook and
    /// the hang watchdog.
    pub crash_handler: CrashHandler,
    /// `plat.hang_timeout_s`: how long the frame or tick loop may miss its heartbeat before
    /// the watchdog writes a hang report. The game keeps running.
    pub hang_timeout_s: u32,
}

/// `plat.crash_handler`'s choices. The platform's handler runs in the process today; until a
/// separate crash process exists (the platform spec's phase 2), `OutOfProcess` installs the
/// same in-process handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashHandler {
    OutOfProcess,
    InProcess,
    Off,
}

/// A hang watchdog's two calls, as the frame and tick loops make them (PLAT-22): `check_in`
/// once per frame or networked tick, `mark_zone` with each phase's [`FramePhase::zone`] before it
/// runs. A game's binary builds it over `euc_platform::Watchdog::check_in` and
/// `euc_platform::mark_zone`; neither may allocate once warm, since the loops do not.
#[derive(Clone)]
pub struct Heartbeat {
    pub check_in: Arc<dyn Fn() + Send + Sync>,
    pub mark_zone: fn(&'static str),
}

/// `plat.hang_timeout_s`' default and range.
pub const DEFAULT_HANG_TIMEOUT_S: u32 = 10;
pub const HANG_TIMEOUT_S_RANGE: std::ops::RangeInclusive<i64> = 1..=300;

impl Default for AppDesc {
    fn default() -> Self {
        Self {
            mode: AppMode::Headless,
            workers: Some(0),
            tick_rate: 120,
            max_catchup_ticks: MAX_TICKS_PER_ADVANCE,
            max_frame_dt: 0.25,
            max_time_scale_nudge: DEFAULT_MAX_TIME_SCALE_NUDGE,
            job_mode: JobMode::Normal,
            server_tick_budget_ms: DEFAULT_SERVER_TICK_BUDGET_MS,
            crash_handler: CrashHandler::OutOfProcess,
            hang_timeout_s: DEFAULT_HANG_TIMEOUT_S,
        }
    }
}

/// `kernel.server_tick_budget_ms`' default: the roadmap's P3 server budget at 60 Hz.
pub const DEFAULT_SERVER_TICK_BUDGET_MS: f64 = 3.0;
/// `kernel.server_tick_budget_ms`' range: 100 ms is one tick at 10 Hz, the slowest rate.
pub const SERVER_TICK_BUDGET_MS_RANGE: std::ops::RangeInclusive<f64> = 0.5..=100.0;

impl AppDesc {
    /// A headless app's description from resolved settings: `kernel.workers`,
    /// `kernel.tick_rate`, `kernel.max_catchup_ticks`, `kernel.max_frame_dt`,
    /// `kernel.max_time_scale_nudge`, `kernel.server_tick_budget_ms`, `kernel.deterministic`,
    /// `kernel.shuffle_seed`, `plat.crash_handler` and `plat.hang_timeout_s`. A key that is
    /// missing keeps its default; one of the wrong type or out of range is an error.
    /// A shuffle seed above 0 picks the shuffle mode, which is a kind of deterministic mode.
    pub fn from_settings(values: &euc_reflect::settings::Resolved) -> Result<Self, KernelError> {
        use euc_reflect::settings::SettingValue;
        fn int(
            values: &euc_reflect::settings::Resolved,
            key: &'static str,
            range: std::ops::RangeInclusive<i64>,
        ) -> Result<Option<i64>, KernelError> {
            match values.get(key) {
                None => Ok(None),
                Some(SettingValue::Int(v)) if range.contains(v) => Ok(Some(*v)),
                Some(value) => Err(KernelError::BadSetting {
                    key,
                    value: value.to_json().to_string(),
                }),
            }
        }
        fn float(
            values: &euc_reflect::settings::Resolved,
            key: &'static str,
            range: std::ops::RangeInclusive<f64>,
        ) -> Result<Option<f64>, KernelError> {
            match values.get(key).map(|value| (value, value.as_f64())) {
                None => Ok(None),
                Some((_, Some(v))) if range.contains(&v) => Ok(Some(v)),
                Some((value, _)) => Err(KernelError::BadSetting {
                    key,
                    value: value.to_json().to_string(),
                }),
            }
        }
        let mut desc = Self::default();
        if let Some(workers) = int(values, "kernel.workers", 0..=256)? {
            desc.workers = (workers > 0).then_some(workers as usize);
        }
        if let Some(hz) = int(values, "kernel.tick_rate", 0..=i64::from(u32::MAX))? {
            desc.tick_rate = hz as u32;
            check_rate(desc.tick_rate)?;
        }
        if let Some(max) = int(
            values,
            "kernel.max_catchup_ticks",
            1..=i64::from(MAX_CATCHUP_TICKS_LIMIT),
        )? {
            desc.max_catchup_ticks = max as u32;
        }
        if let Some(max) = float(values, "kernel.max_frame_dt", 0.01..=1.0)? {
            desc.max_frame_dt = max;
        }
        if let Some(max) = float(
            values,
            "kernel.max_time_scale_nudge",
            0.0..=MAX_TIME_SCALE_NUDGE_LIMIT,
        )? {
            desc.max_time_scale_nudge = max;
        }
        if let Some(budget) = float(
            values,
            "kernel.server_tick_budget_ms",
            SERVER_TICK_BUDGET_MS_RANGE,
        )? {
            desc.server_tick_budget_ms = budget;
        }
        let deterministic = match values.get("kernel.deterministic") {
            None => false,
            Some(SettingValue::Bool(on)) => *on,
            Some(value) => {
                return Err(KernelError::BadSetting {
                    key: "kernel.deterministic",
                    value: value.to_json().to_string(),
                })
            }
        };
        desc.read_crash_settings(values)?;
        let seed = int(values, "kernel.shuffle_seed", 0..=i64::from(u32::MAX))?.unwrap_or(0);
        desc.job_mode = if seed > 0 {
            JobMode::Shuffle { seed: seed as u64 }
        } else if deterministic {
            JobMode::Deterministic {
                single_thread: false,
            }
        } else {
            JobMode::Normal
        };
        Ok(desc)
    }

    /// Reads `plat.crash_handler` and `plat.hang_timeout_s` from `values` into this
    /// description (PLAT-22): a missing key keeps the current value, one of the wrong type or
    /// out of range is an error. [`Self::from_settings`] calls it, and
    /// [`Self::from_game_config`] with the game's `config/platform.ron`.
    pub fn read_crash_settings(
        &mut self,
        values: &euc_reflect::settings::Resolved,
    ) -> Result<(), KernelError> {
        use euc_reflect::settings::SettingValue;
        match values.get("plat.hang_timeout_s") {
            None => {}
            Some(SettingValue::Int(v)) if HANG_TIMEOUT_S_RANGE.contains(v) => {
                self.hang_timeout_s = *v as u32;
            }
            Some(value) => {
                return Err(KernelError::BadSetting {
                    key: "plat.hang_timeout_s",
                    value: value.to_json().to_string(),
                });
            }
        }
        match values.get("plat.crash_handler") {
            None => {}
            Some(SettingValue::Text(choice)) if choice == "out_of_process" => {
                self.crash_handler = CrashHandler::OutOfProcess;
            }
            Some(SettingValue::Text(choice)) if choice == "in_process" => {
                self.crash_handler = CrashHandler::InProcess;
            }
            Some(SettingValue::Text(choice)) if choice == "off" => {
                self.crash_handler = CrashHandler::Off;
            }
            Some(value) => {
                return Err(KernelError::BadSetting {
                    key: "plat.crash_handler",
                    value: value.to_json().to_string(),
                });
            }
        }
        Ok(())
    }
}

pub struct App {
    mode: AppMode,
    /// The job pool: the app's own, or one it shares with the rest of the process
    /// ([`App::with_jobs`], KERN-15).
    jobs: Arc<JobSystem>,
    clock: TickClock,
    /// How fast the game runs in [`App::step_frames`] (KERN-52).
    time_flow: TimeFlow,
    frames: FrameLoop,
    plugins: Vec<&'static str>,
    latency_clock: Option<LatencyClock>,
    server_tick_budget_ns: u64,
    /// Plugins' shutdown hooks, in plugin order; [`App::shutdown`] empties it.
    shutdown_hooks: Vec<(&'static str, ShutdownHook)>,
    crash_handler: CrashHandler,
    hang_timeout_s: u32,
    /// The hang watchdog's heartbeat, once [`App::set_heartbeat`] gave one: every frame and
    /// server tick checks in, and every phase marks its zone (PLAT-22).
    heartbeat: Option<Heartbeat>,
}

impl Drop for App {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.shutdown();
        }
    }
}

/// Where [`App::step_frames`] gets the time for its sim latency markers.
pub type LatencyClock = Arc<dyn Fn() -> u64 + Send + Sync>;

impl App {
    /// An app with its own job pool: `kernel.workers` workers (by default the CPU's threads
    /// less two) in `desc.job_mode`.
    pub fn new(desc: AppDesc) -> Result<Self, KernelError> {
        let workers = desc.workers.unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .saturating_sub(2)
        });
        Self::with_jobs(desc, Arc::new(JobSystem::with_mode(workers, desc.job_mode)))
    }

    /// An app over a job pool the process already runs (KERN-15), so a windowed game's
    /// simulation, its content's decode and its client share one set of workers. The pool
    /// drains when its last owner drops, not with the app.
    ///
    /// `desc.job_mode`, and `desc.workers` when set, must be what the pool already runs:
    /// an app asked to be deterministic on a pool that is not, or on a different worker count,
    /// is refused with [`KernelError::JobPoolMismatch`] rather than run on the pool as it is
    /// (KERN-41).
    pub fn with_jobs(desc: AppDesc, jobs: Arc<JobSystem>) -> Result<Self, KernelError> {
        let workers_match = desc
            .workers
            .is_none_or(|n| pool_workers(n, desc.job_mode, THREADS) == jobs.worker_count());
        if desc.job_mode != jobs.mode() || !workers_match {
            return Err(KernelError::JobPoolMismatch {
                asked_mode: desc.job_mode,
                asked_workers: desc.workers,
                pool_mode: jobs.mode(),
                pool_workers: jobs.worker_count(),
            });
        }
        let mut clock = TickClock::new(desc.tick_rate)?;
        clock.set_max_catchup_ticks(desc.max_catchup_ticks);
        clock.set_max_frame_dt(desc.max_frame_dt);
        clock.set_max_time_scale_nudge(desc.max_time_scale_nudge);
        Ok(Self {
            mode: desc.mode,
            jobs,
            clock,
            time_flow: TimeFlow::new(),
            frames: FrameLoop::new(),
            plugins: Vec::new(),
            latency_clock: None,
            server_tick_budget_ns: (desc.server_tick_budget_ms.max(0.0) * 1e6) as u64,
            shutdown_hooks: Vec::new(),
            crash_handler: desc.crash_handler,
            hang_timeout_s: desc.hang_timeout_s,
            heartbeat: None,
        })
    }

    /// `plat.crash_handler` and `plat.hang_timeout_s` as the app was made with: what a game's
    /// binary reads to install the platform's crash hook and start its watchdog, which it then
    /// hands over with [`Self::set_heartbeat`] (PLAT-22). The kernel takes no platform types.
    pub fn crash_settings(&self) -> (CrashHandler, u32) {
        (self.crash_handler, self.hang_timeout_s)
    }

    /// Gives the frame and tick loops a hang watchdog's heartbeat, or takes it away.
    pub fn set_heartbeat(&mut self, heartbeat: Option<Heartbeat>) {
        self.heartbeat = heartbeat;
    }

    /// The heartbeat, once per frame or server tick.
    fn check_in(&self) {
        if let Some(heartbeat) = &self.heartbeat {
            (heartbeat.check_in)();
        }
    }

    /// Marks the phase about to run as this thread's zone, when a watchdog watches.
    fn mark_phase(&self, phase: FramePhase) {
        if let Some(heartbeat) = &self.heartbeat {
            (heartbeat.mark_zone)(phase.zone());
        }
    }

    /// Add a plugin after its dependencies. Each plugin name may be added once, and a plugin
    /// that needs presentation is refused unless the mode [presents](AppMode::presents).
    pub fn add_plugin(&mut self, plugin: &dyn EnginePlugin) -> Result<(), KernelError> {
        if self.plugins.contains(&plugin.name()) {
            return Err(KernelError::DuplicatePlugin(plugin.name()));
        }
        if plugin.needs_presentation() && !self.mode.presents() {
            return Err(KernelError::PresentationInHeadless {
                plugin: plugin.name(),
                mode: self.mode,
            });
        }
        if let Some(missing) = plugin
            .dependencies()
            .iter()
            .find(|dep| !self.plugins.contains(dep))
        {
            return Err(KernelError::MissingPlugin {
                missing,
                by: plugin.name(),
            });
        }
        plugin.build(self);
        self.plugins.push(plugin.name());
        if let Some(hook) = plugin.shutdown() {
            self.shutdown_hooks.push((plugin.name(), hook));
        }
        Ok(())
    }

    /// Shuts the app down (item 15, KERN-27): runs every plugin's shutdown hook once, in
    /// reverse plugin order, each given what is left of [`SHUTDOWN_LIMIT`] (zero once it has
    /// passed: a hook then finishes what it can without waiting). Returns the plugins whose
    /// hooks ran, in the order they ran; a second call runs none. Dropping an app that was not
    /// shut down shuts it down, except while a panic unwinds, when only the plugins' own drops
    /// run. The job pool drains when the app drops.
    pub fn shutdown(&mut self) -> Vec<&'static str> {
        let watch = Stopwatch::start();
        let mut ran = Vec::new();
        while let Some((name, hook)) = self.shutdown_hooks.pop() {
            let left = SHUTDOWN_LIMIT.saturating_sub(watch.elapsed());
            hook(self, left);
            ran.push(name);
        }
        ran
    }

    pub fn jobs(&self) -> &JobSystem {
        &self.jobs
    }

    /// The job pool as a shared handle, for a simulation resource (`euc_physics::SimJobs`) or
    /// content that runs on the same workers (KERN-15).
    pub fn shared_jobs(&self) -> &Arc<JobSystem> {
        &self.jobs
    }

    pub fn clock(&self) -> &TickClock {
        &self.clock
    }

    pub fn mode(&self) -> AppMode {
        self.mode
    }

    pub fn plugins(&self) -> &[&'static str] {
        &self.plugins
    }

    pub fn frame_loop(&self) -> &FrameLoop {
        &self.frames
    }

    pub fn frame_loop_mut(&mut self) -> &mut FrameLoop {
        &mut self.frames
    }

    /// Applies what the last phase's callbacks asked of the clock ([`ClockRequests`]).
    fn apply_clock_requests(&mut self) {
        if let Some(scale) = self.frames.requests.nudge.take() {
            self.clock.nudge_time_scale(scale);
        }
        for request in self.frames.time_requests.drain(..) {
            self.time_flow.apply(request);
        }
    }

    /// How fast the game runs (KERN-52).
    pub fn time_flow(&self) -> &TimeFlow {
        &self.time_flow
    }

    /// Slows, freezes or speeds up the game ([`TimeFlow`]), from outside its phases; a phase
    /// callback asks with [`PhaseContext::request_time`].
    pub fn time_flow_mut(&mut self) -> &mut TimeFlow {
        &mut self.time_flow
    }

    /// Run `n` frames of `frame_dt` real seconds each through every phase. The app's
    /// [`TimeFlow`] says how much game time a frame gives the tick clock; [`FrameTime::dt`]
    /// stays the real time, which cameras and the interface move by.
    pub fn step_frames(&mut self, n: u32, frame_dt: f64) {
        self.frames.ran.clear();
        for _ in 0..n {
            // Input is sampled in the frame's phases, so the pacing hook holds the frame here.
            self.frames.latency.pace();
            self.check_in();
            let first = self.clock.tick().0;
            let ticks = self.clock.advance(self.time_flow.advance(frame_dt));
            self.frames.frame += 1;
            self.jobs.frame_mark(self.frames.frame);
            let frame = FrameTime {
                frame: self.frames.frame,
                dt: frame_dt,
            };
            for phase in FramePhase::ALL {
                self.mark_phase(phase);
                if phase == FramePhase::Tick {
                    if let Some(clock) = &self.latency_clock {
                        self.frames.mark(LatencyPoint::SimStart, clock());
                    }
                    for offset in 1..=u64::from(ticks) {
                        let tick = Tick(first + offset);
                        self.frames
                            .run_phase(phase, tick, &frame, &self.clock, ticks);
                        self.apply_clock_requests();
                    }
                    if let Some(clock) = &self.latency_clock {
                        self.frames.mark(LatencyPoint::SimEnd, clock());
                    }
                } else {
                    if phase == FramePhase::LateLatch
                        && let Some(clock) = &self.latency_clock
                    {
                        self.frames.mark(LatencyPoint::LateLatch, clock());
                    }
                    let tick = self.clock.tick();
                    self.frames
                        .run_phase(phase, tick, &frame, &self.clock, ticks);
                    self.apply_clock_requests();
                }
            }
        }
    }

    /// Gives [`step_frames`](Self::step_frames) a clock in nanoseconds, so each frame marks
    /// [`LatencyPoint::SimStart`] and [`LatencyPoint::SimEnd`] around its ticks. The kernel
    /// reads no clock of its own; the client passes `euc_platform::now_ns`, a test its own.
    pub fn set_latency_clock(&mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) {
        self.latency_clock = Some(Arc::new(clock));
    }

    /// Run `n` fixed ticks through the `Tick` phase only. For tests, servers, and agents.
    pub fn step_ticks(&mut self, n: u32) {
        self.frames.ran.clear();
        let frame = FrameTime {
            frame: self.frames.frame,
            dt: 0.0,
        };
        for _ in 0..n {
            let tick = self.clock.step();
            self.frames
                .run_phase(FramePhase::Tick, tick, &frame, &self.clock, 1);
            self.apply_clock_requests();
        }
    }

    /// Run `n` fixed ticks of a server or headless networked loop. Each tick runs
    /// `NetReceive`, `Tick`, `PostTick`, `NetSend` and `AgentSync` in that order, so inputs
    /// received before the tick are simulated, its results are sent straight after, and agents'
    /// calls see the world between ticks.
    pub fn step_net_ticks(&mut self, n: u32) {
        self.frames.ran.clear();
        for _ in 0..n {
            self.net_tick();
        }
    }

    /// One networked tick: the clock's `step`, `frame += 1`, and the five phases with the
    /// fixed `dt`. Shared by [`App::step_net_ticks`] and [`App::run_server`].
    fn net_tick(&mut self) -> Tick {
        self.check_in();
        let tick = self.clock.step();
        self.frames.frame += 1;
        let frame = FrameTime {
            frame: self.frames.frame,
            dt: self.clock.tick_dt(),
        };
        for phase in [
            FramePhase::NetReceive,
            FramePhase::Tick,
            FramePhase::PostTick,
            FramePhase::NetSend,
            FramePhase::AgentSync,
        ] {
            self.mark_phase(phase);
            self.frames.run_phase(phase, tick, &frame, &self.clock, 1);
            self.apply_clock_requests();
        }
        tick
    }

    /// Runs the server tick loop on `clock` until `stop` returns true (KERN-10).
    ///
    /// Tick slot *s* is due at `origin + ⌊s × 10⁹ / hz⌋`, where `origin` is the first clock
    /// reading, so deadlines never drift. Before each tick the loop sleeps to the next deadline,
    /// or runs at once when it has passed. After a stall it runs at most
    /// `kernel.max_catchup_ticks` ticks back to back and drops the older deadlines, staying on
    /// the original grid; drops count in each [`TickReport`], the summary and
    /// [`TickClock::dropped_ticks`]. Each tick runs `NetReceive`, `Tick`, `PostTick`, `NetSend`
    /// and `AgentSync` with the fixed `dt`, at time scale 1 (the nudge bound is set to 0), and
    /// phase callbacks never see wall time. `on_tick` gets the tick's report after `AgentSync`.
    /// [`App::last_step_log`] holds the last tick's callbacks, and nothing allocates per tick.
    ///
    /// `stop` is checked before the first tick and before every sleep, so stopping takes at
    /// most one period plus one tick. The kernel installs no signal handler: a server binary
    /// maps SIGTERM to the flag its `stop` reads, and runs any final flush after this returns.
    /// A second call continues the tick numbers. Presenting apps (`Windowed`, `Editor`) are
    /// refused; `Server`, `Headless` and `Test` run.
    pub fn run_server(
        &mut self,
        clock: &mut impl LoopClock,
        mut stop: impl FnMut() -> bool,
        mut on_tick: impl FnMut(&TickReport),
    ) -> Result<ServerRunSummary, KernelError> {
        if self.mode.presents() {
            return Err(KernelError::ServerLoopInPresentingApp { mode: self.mode });
        }
        self.clock.set_max_time_scale_nudge(0.0);
        let hz = self.clock.tick_rate();
        let max_catchup = u64::from(self.clock.max_catchup);
        let budget_ns = self.server_tick_budget_ns;
        let mut summary = ServerRunSummary::new();
        // The process's memory frame is the server's tick (KERN-37): claimed for the run and
        // ended once a tick, so refusals age by ticks. When another owner holds it (a second
        // app in the process), the run goes without, as a second client does. Released when
        // the run returns.
        let memory_frame = euc_memory::MemorySystem::claim_frame();
        let mut last = clock.now_ns();
        let origin = last;
        let mut latch = |reading: u64| {
            last = last.max(reading);
            last
        };
        let mut next_slot = 0u64;
        while !stop() {
            let mut due_at = server::deadline(origin, hz, next_slot);
            let mut now = latch(clock.now_ns());
            if now < due_at {
                clock.sleep_until(due_at);
                now = latch(clock.now_ns());
                if now < due_at {
                    continue;
                }
            }
            let due = server::last_due_slot(origin, hz, now)
                .saturating_sub(next_slot)
                .saturating_add(1);
            let dropped = due.saturating_sub(max_catchup);
            if dropped > 0 {
                next_slot = next_slot.saturating_add(dropped);
                due_at = server::deadline(origin, hz, next_slot);
                self.clock.dropped = self.clock.dropped.saturating_add(dropped);
            }
            self.frames.ran.clear();
            let cpu_start = clock.thread_cpu_ns();
            let tick = self.net_tick();
            let wall_ns = latch(clock.now_ns()).saturating_sub(now);
            let cpu_ns = cpu_start
                .zip(clock.thread_cpu_ns())
                .map(|(start, end)| end.saturating_sub(start));
            let busy_ns = cpu_ns.unwrap_or(wall_ns);
            next_slot = next_slot.saturating_add(1);
            let report = TickReport {
                tick,
                start_ns: now,
                late_ns: now.saturating_sub(due_at),
                busy_ns,
                wall_ns,
                cpu_time: cpu_ns.is_some(),
                dropped,
                overran: server::longer_than_period(wall_ns, hz),
                over_budget: busy_ns > budget_ns,
            };
            if let Some(owner) = &memory_frame {
                owner.end_frame();
            }
            summary.record(&report);
            on_tick(&report);
        }
        drop(memory_frame);
        Ok(summary.finish())
    }

    /// The tick clock, for clock sync's time-scale nudges.
    pub fn clock_mut(&mut self) -> &mut TickClock {
        &mut self.clock
    }

    /// Names of the callbacks the last `step_frames` or `step_ticks` call ran, in order.
    pub fn last_step_log(&self) -> &[&'static str] {
        &self.frames.ran
    }
}

#[derive(Debug, Error)]
pub enum KernelError {
    #[error("tick rate {0} Hz unsupported (allowed 10..=240)")]
    BadTickRate(u32),
    #[error("plugin {0} was already added")]
    DuplicatePlugin(&'static str),
    #[error("missing plugin dependency {missing} required by {by}")]
    MissingPlugin {
        missing: &'static str,
        by: &'static str,
    },
    #[error(
        "plugin {plugin} needs a window, GPU or audio device, which a {mode:?} app does not have"
    )]
    PresentationInHeadless { plugin: &'static str, mode: AppMode },
    #[error("the server tick loop cannot run in a presenting app ({mode:?})")]
    ServerLoopInPresentingApp { mode: AppMode },
    #[error("setting {key} = {value} is the wrong type or out of range")]
    BadSetting { key: &'static str, value: String },
    #[error(
        "the app asked for {asked_mode:?} jobs on {asked_workers:?} workers, but the shared pool \
         runs {pool_mode:?} on {pool_workers}"
    )]
    JobPoolMismatch {
        asked_mode: JobMode,
        asked_workers: Option<usize>,
        pool_mode: JobMode,
        pool_workers: usize,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn desc(priority: TaskPriority) -> JobDesc {
        JobDesc {
            name: "euc.kernel.test",
            priority,
            tag: MemTag::Kernel,
        }
    }

    // Natively and, in node, on wasm32 by `xtask wasm-test` (BUILD-33).
    #[cfg_attr(not(target_family = "wasm"), test)]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn a_build_without_threads_starts_no_workers() {
        let modes = [
            JobMode::Normal,
            JobMode::Deterministic {
                single_thread: false,
            },
            JobMode::Deterministic {
                single_thread: true,
            },
            JobMode::Shuffle { seed: 7 },
        ];
        for mode in modes {
            assert_eq!(pool_workers(4, mode, false), 0, "{mode:?}");
        }
        assert_eq!(pool_workers(4, JobMode::Normal, true), 4);
        assert_eq!(pool_workers(4, modes[1], true), 4);
        assert_eq!(pool_workers(4, modes[2], true), 0);
        assert_eq!(pool_workers(4, modes[3], true), 0);
    }

    // Run in node by `xtask wasm-test` (BUILD-33).
    #[cfg(target_family = "wasm")]
    #[wasm_bindgen_test::wasm_bindgen_test]
    fn a_browser_pool_has_no_workers() {
        let jobs = JobSystem::with_mode(4, JobMode::Normal);
        assert_eq!(jobs.worker_count(), 0);
        let ran = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&ran);
        jobs.spawn(desc(TaskPriority::Normal), move || {
            counted.fetch_add(1, Ordering::SeqCst);
        })
        .wait();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_apps_time_flow_sets_how_many_ticks_a_frame_runs() {
        let ticks = |ask: Option<TimeRequest>, frames: u32| {
            let mut app = App::new(AppDesc {
                tick_rate: 60,
                ..AppDesc::default()
            })
            .unwrap();
            let mut ask = ask;
            app.frame_loop_mut()
                .add_phase_callback(FramePhase::Tick, 0, "game.ask", move |ctx| {
                    if let Some(request) = ask.take() {
                        ctx.request_time(request);
                    }
                });
            app.step_frames(frames, 1.0 / 60.0 + 1e-6);
            (app.clock().tick().0, app.clock().dropped_ticks())
        };
        assert_eq!(ticks(None, 61), (61, 0));
        let half = TimeRequest::Speed {
            speed: 0.5,
            ease_s: 0.0,
        };
        // Asked for in the first frame's tick, it holds from the second frame.
        assert_eq!(ticks(Some(half), 61), (31, 0));
        // Twelve frames of freeze: twelve ticks fewer, and none counted as dropped.
        let freeze = TimeRequest::Freeze { secs: 0.2 };
        assert_eq!(ticks(Some(freeze), 61), (49, 0));
    }

    #[test]
    fn a_job_can_drop_the_last_reference_to_its_pool() {
        drop_the_pool_from_a_job(JobSystem::new(2));
        // The worker that drops it holds the deterministic turn: joining the others could wait
        // for a worker that waits for that turn.
        for _ in 0..20 {
            drop_the_pool_from_a_job(JobSystem::with_mode(
                2,
                JobMode::Deterministic {
                    single_thread: false,
                },
            ));
        }
    }

    fn drop_the_pool_from_a_job(jobs: JobSystem) {
        let jobs = Arc::new(jobs);
        let (go, wait_go) = std::sync::mpsc::channel::<()>();
        let (done, wait_done) = std::sync::mpsc::channel::<()>();
        let held = Arc::clone(&jobs);
        let dropper = jobs.spawn(desc(TaskPriority::High), move || {
            wait_go.recv().unwrap();
            // The last reference: the pool drops on this worker.
            drop(held);
            done.send(()).unwrap();
        });
        let ran = Arc::new(AtomicUsize::new(0));
        let queued: Vec<JobHandle> = (0..3)
            .map(|_| {
                let ran = Arc::clone(&ran);
                jobs.spawn(desc(TaskPriority::Normal), move || {
                    ran.fetch_add(1, Ordering::SeqCst);
                })
            })
            .collect();
        drop(jobs);
        go.send(()).unwrap();
        wait_done.recv().unwrap();
        dropper.wait();
        assert!(!dropper.panicked());
        queued.iter().for_each(JobHandle::wait);
        assert_eq!(ran.load(Ordering::SeqCst), 3, "the queued jobs still ran");
    }

    #[test]
    fn jobs_run_on_a_pool() {
        let jobs = JobSystem::new(2);
        let counter = Arc::new(AtomicUsize::new(0));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let counter = Arc::clone(&counter);
                jobs.spawn(desc(TaskPriority::Normal), move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                })
            })
            .collect();
        for handle in &handles {
            handle.wait();
        }
        assert_eq!(counter.load(Ordering::SeqCst), 8);
        assert_eq!(jobs.stats().completed, 8);
    }

    #[test]
    fn a_panicking_job_reaches_the_waiter_and_the_pool_survives() {
        let jobs = JobSystem::new(1);
        let bad = jobs.spawn(desc(TaskPriority::Normal), || panic!("boom"));
        let waited = catch_unwind(AssertUnwindSafe(|| bad.wait()));
        assert!(waited.is_err());
        assert!(bad.panicked());
        let good = jobs.spawn(desc(TaskPriority::Normal), || {});
        good.wait();
        assert_eq!(jobs.stats().panicked, 1);
        assert_eq!(jobs.stats().completed, 2);
    }

    /// Counts every hook call.
    #[derive(Default)]
    struct Counting {
        begins: AtomicUsize,
        ends: AtomicUsize,
        waits: AtomicUsize,
        frames: Mutex<Vec<u64>>,
        zones: Mutex<Vec<String>>,
    }

    impl ProfilerHooks for Counting {
        fn job_begin(&self, name: &'static str, priority: TaskPriority) {
            assert_eq!((name, priority), ("euc.kernel.test", TaskPriority::High));
            self.begins.fetch_add(1, Ordering::SeqCst);
        }
        fn job_end(&self, _name: &'static str) {
            self.ends.fetch_add(1, Ordering::SeqCst);
        }
        fn wait_begin(&self) {
            self.waits.fetch_add(1, Ordering::SeqCst);
        }
        fn frame_mark(&self, frame: u64) {
            lock(&self.frames).push(frame);
        }
        fn zone_begin(&self, name: &'static str) {
            lock(&self.zones).push(format!("+{name}"));
        }
        fn zone_end(&self, name: &'static str) {
            lock(&self.zones).push(format!("-{name}"));
        }
    }

    #[test]
    fn zones_open_and_close_on_drop() {
        let jobs = JobSystem::new(0);
        drop(jobs.zone("euc.kernel.unseen"));
        let hooks = Arc::new(Counting::default());
        jobs.set_profiler(hooks.clone());
        {
            let _outer = jobs.zone("euc.kernel.outer");
            let _inner = jobs.zone("euc.kernel.inner");
        }
        assert_eq!(
            *lock(&hooks.zones),
            [
                "+euc.kernel.outer",
                "+euc.kernel.inner",
                "-euc.kernel.inner",
                "-euc.kernel.outer"
            ]
        );
    }

    #[test]
    fn hooks_see_every_job() {
        for workers in [0, 2] {
            let jobs = JobSystem::new(workers);
            let hooks = Arc::new(Counting::default());
            jobs.set_profiler(hooks.clone());
            let handles: Vec<_> = (0..64)
                .map(|_| jobs.spawn(desc(TaskPriority::High), || {}))
                .collect();
            for handle in &handles {
                handle.wait();
            }
            assert_eq!(hooks.begins.load(Ordering::SeqCst), 64, "{workers} workers");
            assert_eq!(hooks.ends.load(Ordering::SeqCst), 64, "{workers} workers");
            jobs.clear_profiler();
            jobs.spawn(desc(TaskPriority::High), || {}).wait();
            assert_eq!(hooks.begins.load(Ordering::SeqCst), 64);
        }
        let mut app = App::new(AppDesc::default()).unwrap();
        let hooks = Arc::new(Counting::default());
        app.jobs().set_profiler(hooks.clone());
        app.step_frames(3, 1.0 / 60.0);
        assert_eq!(*lock(&hooks.frames), [1, 2, 3]);
    }

    #[test]
    fn no_hooks_installed_is_default() {
        let jobs = JobSystem::new(1);
        assert!(jobs.profiler().is_none());
        jobs.spawn(desc(TaskPriority::Normal), || {}).wait();
        jobs.frame_mark(1);
        assert_eq!(jobs.stats().completed, 1);
    }

    #[test]
    fn urgent_lanes_run_first() {
        let mut queue = Queue::default();
        let order = Arc::new(Mutex::new(Vec::new()));
        for (priority, label) in [
            (TaskPriority::Background, "background"),
            (TaskPriority::Normal, "normal"),
            (TaskPriority::Critical, "critical"),
        ] {
            let order = Arc::clone(&order);
            queue.lanes[priority as usize].push_back(Job {
                work: Work::Boxed(Box::new(move || lock(&order).push(label))),
                name: label,
                priority,
                tag: MemTag::Kernel,
                completion: None,
            });
        }
        let shared = Shared::default();
        while let Some(job) = queue.pop() {
            job.run(&shared);
        }
        assert_eq!(*lock(&order), ["critical", "normal", "background"]);
    }

    #[test]
    fn nested_waits_do_not_deadlock_a_one_worker_pool() {
        let jobs = Arc::new(JobSystem::new(1));
        let inner_pool = Arc::clone(&jobs);
        let outer = jobs.spawn(desc(TaskPriority::Normal), move || {
            let inner = inner_pool.spawn(desc(TaskPriority::Normal), || {});
            inner.wait();
        });
        outer.wait();
        assert!(outer.is_done());
    }

    /// Spawns 24 jobs at mixed priorities, each spawning and waiting on three more, and returns
    /// the job ids in the order the jobs ended.
    fn completion_order(jobs: JobSystem) -> Vec<u32> {
        completion_order_on(&Arc::new(jobs))
    }

    fn completion_order_on(jobs: &Arc<JobSystem>) -> Vec<u32> {
        let order = Arc::new(Mutex::new(Vec::new()));
        let priorities = [
            TaskPriority::Background,
            TaskPriority::Normal,
            TaskPriority::Critical,
            TaskPriority::High,
        ];
        let handles: Vec<JobHandle> = (0..24u32)
            .map(|id| {
                let (pool, order) = (Arc::clone(jobs), Arc::clone(&order));
                jobs.spawn(desc(priorities[id as usize % 4]), move || {
                    let children: Vec<JobHandle> = (1..=3)
                        .map(|k| {
                            let order = Arc::clone(&order);
                            pool.spawn(desc(TaskPriority::Normal), move || {
                                lock(&order).push(id * 10 + k);
                            })
                        })
                        .collect();
                    children.iter().for_each(JobHandle::wait);
                    lock(&order).push(id * 10);
                })
            })
            .collect();
        handles.iter().for_each(JobHandle::wait);
        // Edition 2024 drops the guard before `order`, so the tail can lock it.
        lock(&order).clone()
    }

    #[test]
    fn deterministic_mode_same_order_any_worker_count() {
        let mode = JobMode::Deterministic {
            single_thread: false,
        };
        let one = completion_order(JobSystem::with_mode(1, mode));
        assert_eq!(one.len(), 24 * 4);
        for _ in 0..10 {
            let pool = JobSystem::with_mode(8, mode);
            assert_eq!(pool.worker_count(), 8);
            assert_eq!(pool.mode(), mode);
            assert_eq!(completion_order(pool), one);
        }
        let single = JobSystem::with_mode(
            8,
            JobMode::Deterministic {
                single_thread: true,
            },
        );
        assert_eq!(single.worker_count(), 0);
        assert_eq!(completion_order(single), one);
    }

    /// KERN-41 (the #935 post-merge review, F1 and F2): an app on a shared pool gets the pool
    /// it asked for or an error, and a deterministic app's jobs end in the same order while
    /// another thread spawns decode jobs on the same pool.
    #[test]
    fn a_deterministic_app_on_a_shared_pool_keeps_its_order_under_decode_traffic() {
        let mode = JobMode::Deterministic {
            single_thread: false,
        };
        let app_desc = |job_mode, workers| AppDesc {
            job_mode,
            workers,
            ..AppDesc::default()
        };
        let normal = Arc::new(JobSystem::with_mode(3, JobMode::Normal));
        for (job_mode, workers) in [(mode, None), (JobMode::Normal, Some(2))] {
            match App::with_jobs(app_desc(job_mode, workers), Arc::clone(&normal)) {
                Err(KernelError::JobPoolMismatch {
                    pool_mode,
                    pool_workers,
                    ..
                }) => assert_eq!((pool_mode, pool_workers), (JobMode::Normal, 3)),
                Err(other) => panic!("{other}"),
                Ok(_) => panic!("{job_mode:?} on {workers:?} workers ran on a Normal pool of 3"),
            }
        }
        assert!(App::with_jobs(app_desc(JobMode::Normal, Some(3)), normal).is_ok());

        let baseline = completion_order(JobSystem::with_mode(3, mode));
        let shared = Arc::new(JobSystem::with_mode(3, mode));
        let app = App::with_jobs(app_desc(mode, Some(3)), Arc::clone(&shared)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let decoded = Arc::new(AtomicUsize::new(0));
        let decoder = {
            let (pool, stop, decoded) =
                (Arc::clone(&shared), Arc::clone(&stop), Arc::clone(&decoded));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    let decoded = Arc::clone(&decoded);
                    // A content decode: some work, then done, on the app's workers.
                    pool.spawn(desc(TaskPriority::Background), move || {
                        let mut h = 0u64;
                        for i in 0..2_000u64 {
                            h = h.wrapping_mul(31).wrapping_add(i);
                        }
                        std::hint::black_box(h);
                        decoded.fetch_add(1, Ordering::Relaxed);
                    })
                    .wait();
                }
            })
        };
        while decoded.load(Ordering::Relaxed) == 0 {
            std::thread::yield_now();
        }
        let before = decoded.load(Ordering::Relaxed);
        // At least 10 runs, and on until 20 decode jobs have run among them.
        let mut runs = 0;
        while runs < 10 || decoded.load(Ordering::Relaxed) - before < 20 {
            assert_eq!(
                completion_order_on(app.shared_jobs()),
                baseline,
                "run {runs}"
            );
            runs += 1;
            assert!(runs < 100_000, "the decode jobs never ran");
        }
        stop.store(true, Ordering::Release);
        decoder.join().unwrap();
    }

    #[test]
    fn shuffle_same_seed_same_order() {
        let first = completion_order(JobSystem::with_mode(8, JobMode::Shuffle { seed: 7 }));
        let again = completion_order(JobSystem::with_mode(8, JobMode::Shuffle { seed: 7 }));
        assert_eq!(first, again);
        let mut sorted = first.clone();
        sorted.sort_unstable();
        let mut expected: Vec<u32> = (0..24)
            .flat_map(|id| (0..4).map(move |k| id * 10 + k))
            .collect();
        expected.sort_unstable();
        assert_eq!(sorted, expected, "every job ran once");
    }

    #[test]
    fn shuffle_different_seed_different_order() {
        let ordered = completion_order(JobSystem::with_mode(
            1,
            JobMode::Deterministic {
                single_thread: true,
            },
        ));
        let a = completion_order(JobSystem::with_mode(0, JobMode::Shuffle { seed: 1 }));
        let b = completion_order(JobSystem::with_mode(0, JobMode::Shuffle { seed: 2 }));
        assert_ne!(a, b);
        assert_ne!(a, ordered);
        // Each parent still ends after its own children: the order is shuffled but legal.
        for order in [&a, &b] {
            for id in 0..24 {
                let at = |v: u32| order.iter().position(|&x| x == v).unwrap();
                assert!((1..=3).all(|k| at(id * 10 + k) < at(id * 10)));
            }
        }
    }

    #[test]
    fn shuffle_runs_unwaited_jobs_on_drop() {
        let ran = Arc::new(AtomicU64::new(0));
        let jobs = JobSystem::with_mode(4, JobMode::Shuffle { seed: 3 });
        for _ in 0..5 {
            let ran = Arc::clone(&ran);
            jobs.spawn(desc(TaskPriority::Normal), move || {
                ran.fetch_add(1, Ordering::Relaxed);
            });
        }
        assert_eq!(ran.load(Ordering::Relaxed), 0, "nothing ran before a wait");
        drop(jobs);
        assert_eq!(ran.load(Ordering::Relaxed), 5);
    }

    #[test]
    fn scopes_work_in_every_mode() {
        for mode in [
            JobMode::Normal,
            JobMode::Deterministic {
                single_thread: false,
            },
            JobMode::Deterministic {
                single_thread: true,
            },
            JobMode::Shuffle { seed: 9 },
        ] {
            let jobs = JobSystem::with_mode(4, mode);
            let mut sums = [0u64; 4];
            jobs.scope(|scope| {
                for (i, sum) in sums.iter_mut().enumerate() {
                    scope.spawn(desc(TaskPriority::Normal), move || *sum = i as u64 + 1);
                }
            });
            assert_eq!(sums, [1, 2, 3, 4], "{mode:?}");
        }
    }

    #[test]
    fn tick_clock_is_fixed_at_120_hz() {
        let mut clock = TickClock::new(120).unwrap();
        assert_eq!(clock.advance(1.0 / 240.0), 0);
        assert!((0.0..1.0).contains(&clock.alpha()));
        assert_eq!(clock.advance(1.0 / 240.0), 1);
        assert_eq!(clock.tick(), Tick(1));
        assert_eq!(clock.advance(1.0 / 60.0), 2);
        assert_eq!(clock.tick(), Tick(3));
        assert!(TickClock::new(1).is_err());
    }

    #[test]
    fn a_long_stall_drops_ticks_instead_of_snowballing() {
        // 64 Hz keeps every step exact in binary floating point.
        let mut clock = TickClock::new(64).unwrap();
        assert_eq!(clock.advance(2.0), MAX_TICKS_PER_ADVANCE);
        assert_eq!(
            clock.dropped_ticks(),
            128 - u64::from(MAX_TICKS_PER_ADVANCE)
        );
        assert_eq!(clock.alpha(), 0.0);
        assert_eq!(clock.advance(1.0 / 64.0), 1);
        assert_eq!(clock.advance(f64::INFINITY), 0);
        assert_eq!(clock.advance(f64::NAN), 0);
    }

    /// Resolved kernel settings. `widen` replaces text in the kernel's settings file first, so
    /// a test can let through a value the real catalogue would refuse.
    fn kernel_settings_with(
        widen: (&str, &str),
        saved: &[(&str, euc_reflect::settings::SettingValue)],
    ) -> euc_reflect::settings::Resolved {
        use euc_reflect::settings::{Catalogue, ModuleSettings, Values};
        let text = include_str!(
            "../../../../../docs/game-engine/modules/core/runtime-kernel.settings.ron"
        );
        let module = ModuleSettings::from_ron(&text.replace(widen.0, widen.1)).unwrap();
        let mut values = Values::new();
        for (key, value) in saved {
            values.set(*key, value.clone());
        }
        Catalogue::new(vec![module]).resolve(&values, None)
    }

    fn kernel_settings(
        saved: &[(&str, euc_reflect::settings::SettingValue)],
    ) -> euc_reflect::settings::Resolved {
        kernel_settings_with(("kernel.", "kernel."), saved)
    }

    #[test]
    fn app_desc_from_settings_uses_rows() {
        use euc_reflect::settings::SettingValue::{Bool, Float, Int};
        let defaults = AppDesc::from_settings(&kernel_settings(&[])).unwrap();
        assert_eq!(
            defaults.workers, None,
            "0 workers means the core count minus 2"
        );
        assert_eq!(defaults.tick_rate, 120);
        assert_eq!(defaults.max_catchup_ticks, 8);
        assert_eq!(defaults.max_frame_dt, 0.25);
        assert_eq!(defaults.max_time_scale_nudge, 0.05);
        assert_eq!(defaults.job_mode, JobMode::Normal);

        let desc = AppDesc::from_settings(&kernel_settings(&[
            ("kernel.workers", Int(3)),
            ("kernel.tick_rate", Int(60)),
            ("kernel.max_catchup_ticks", Int(4)),
            ("kernel.max_frame_dt", Float(0.5)),
            ("kernel.max_time_scale_nudge", Float(0.0)),
            ("kernel.deterministic", Bool(true)),
        ]))
        .unwrap();
        assert_eq!(desc.workers, Some(3));
        assert_eq!((desc.tick_rate, desc.max_catchup_ticks), (60, 4));
        assert_eq!((desc.max_frame_dt, desc.max_time_scale_nudge), (0.5, 0.0));
        assert_eq!(
            desc.job_mode,
            JobMode::Deterministic {
                single_thread: false
            }
        );

        let mut app = App::new(desc).unwrap();
        assert_eq!(app.jobs().worker_count(), 3);
        assert_eq!(app.jobs().mode(), desc.job_mode);
        assert_eq!(app.clock().tick_rate(), 60);
        // Half a second of frame time at 60 Hz is 30 ticks, of which four run.
        assert_eq!(app.clock_mut().advance(2.0), 4);
        assert_eq!(app.clock().dropped_ticks(), 120 - 4);
        app.clock_mut().nudge_time_scale(1.5);
        assert_eq!(
            app.clock().time_scale(),
            1.0,
            "a zero nudge bound holds the scale"
        );

        let shuffled = AppDesc::from_settings(&kernel_settings(&[
            ("kernel.deterministic", Bool(true)),
            ("kernel.shuffle_seed", Int(42)),
        ]))
        .unwrap();
        assert_eq!(shuffled.job_mode, JobMode::Shuffle { seed: 42 });
    }

    #[test]
    fn app_desc_rejects_zero_tick_rate() {
        use euc_reflect::settings::SettingValue::Int;
        // Resolving puts an out-of-range saved value back to its default, so widen the row to
        // reach `from_settings` with a 0 Hz tick rate.
        let resolved = kernel_settings_with(
            (
                "kind: Int(min: 10, max: 240)",
                "kind: Int(min: 0, max: 240)",
            ),
            &[("kernel.tick_rate", Int(0))],
        );
        assert_eq!(resolved.get("kernel.tick_rate"), Some(&Int(0)));
        assert!(matches!(
            AppDesc::from_settings(&resolved),
            Err(KernelError::BadTickRate(0))
        ));
        let resolved = kernel_settings_with(
            ("kind: Int(min: 1, max: 16)", "kind: Int(min: 0, max: 16)"),
            &[("kernel.max_catchup_ticks", Int(0))],
        );
        assert!(matches!(
            AppDesc::from_settings(&resolved),
            Err(KernelError::BadSetting {
                key: "kernel.max_catchup_ticks",
                ..
            })
        ));
    }

    /// Resolved kernel and platform settings, for the PLAT-22 keys.
    fn kernel_and_platform_settings(
        saved: &[(&str, euc_reflect::settings::SettingValue)],
    ) -> euc_reflect::settings::Resolved {
        use euc_reflect::settings::{Catalogue, ModuleSettings, Values};
        let kernel = ModuleSettings::from_ron(include_str!(
            "../../../../../docs/game-engine/modules/core/runtime-kernel.settings.ron"
        ))
        .unwrap();
        let platform = ModuleSettings::from_ron(include_str!(
            "../../../../../docs/game-engine/modules/core/platform.settings.ron"
        ))
        .unwrap();
        let mut values = Values::new();
        for (key, value) in saved {
            values.set(*key, value.clone());
        }
        Catalogue::new(vec![kernel, platform]).resolve(&values, None)
    }

    #[test]
    fn app_desc_reads_the_crash_settings() {
        use euc_reflect::settings::SettingValue::{Int, Text};
        let defaults = AppDesc::from_settings(&kernel_and_platform_settings(&[])).unwrap();
        assert_eq!(defaults.crash_handler, CrashHandler::OutOfProcess);
        assert_eq!(defaults.hang_timeout_s, 10);
        assert_eq!(AppDesc::default().hang_timeout_s, DEFAULT_HANG_TIMEOUT_S);
        let desc = AppDesc::from_settings(&kernel_and_platform_settings(&[
            ("plat.crash_handler", Text("off".into())),
            ("plat.hang_timeout_s", Int(30)),
        ]))
        .unwrap();
        assert_eq!(desc.crash_handler, CrashHandler::Off);
        assert_eq!(desc.hang_timeout_s, 30);
        let in_process = AppDesc::from_settings(&kernel_and_platform_settings(&[(
            "plat.crash_handler",
            Text("in_process".into()),
        )]))
        .unwrap();
        assert_eq!(in_process.crash_handler, CrashHandler::InProcess);

        let app = App::new(desc).unwrap();
        assert_eq!(app.crash_settings(), (CrashHandler::Off, 30));
    }

    #[test]
    fn frames_and_net_ticks_check_in_with_the_watchdog() {
        static ZONES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
        let beats = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&beats);
        let mut app = App::new(AppDesc::default()).unwrap();
        app.set_heartbeat(Some(Heartbeat {
            check_in: Arc::new(move || {
                counted.fetch_add(1, Ordering::Relaxed);
            }),
            mark_zone: |zone| ZONES.lock().unwrap().push(zone),
        }));
        app.step_frames(2, 1.0 / 120.0);
        assert_eq!(beats.load(Ordering::Relaxed), 2, "one beat a frame");
        let zones = std::mem::take(&mut *ZONES.lock().unwrap());
        let one_frame: Vec<&str> = FramePhase::ALL.iter().map(|phase| phase.zone()).collect();
        assert_eq!(zones, [one_frame.clone(), one_frame].concat());
        app.step_net_ticks(3);
        assert_eq!(
            beats.load(Ordering::Relaxed),
            5,
            "one beat a networked tick"
        );
        let zones = std::mem::take(&mut *ZONES.lock().unwrap());
        assert_eq!(zones.len(), 15, "five phases a networked tick");
        assert_eq!(zones[0], "kernel.net_receive");
        app.set_heartbeat(None);
        app.step_frames(1, 1.0 / 120.0);
        assert_eq!(beats.load(Ordering::Relaxed), 5);
    }

    #[test]
    fn app_desc_reads_server_tick_budget() {
        use euc_reflect::settings::SettingValue::Float;
        let defaults = AppDesc::from_settings(&kernel_settings(&[])).unwrap();
        assert_eq!(defaults.server_tick_budget_ms, 3.0);
        assert_eq!(AppDesc::default().server_tick_budget_ms, 3.0);
        let desc = AppDesc::from_settings(&kernel_settings(&[(
            "kernel.server_tick_budget_ms",
            Float(12.0),
        )]))
        .unwrap();
        assert_eq!(desc.server_tick_budget_ms, 12.0);
        // Resolving puts an out-of-range value back to its default, so widen the row to reach
        // `from_settings` with one.
        for bad in [0.1, 200.0] {
            let resolved = kernel_settings_with(
                (
                    "kind: Float(min: 0.5, max: 100)",
                    "kind: Float(min: 0, max: 1000)",
                ),
                &[("kernel.server_tick_budget_ms", Float(bad))],
            );
            assert_eq!(
                resolved.get("kernel.server_tick_budget_ms"),
                Some(&Float(bad))
            );
            assert!(
                matches!(
                    AppDesc::from_settings(&resolved),
                    Err(KernelError::BadSetting {
                        key: "kernel.server_tick_budget_ms",
                        ..
                    })
                ),
                "{bad}"
            );
        }
    }

    /// A nudge asked for in `NetReceive` is applied after the phase, clamped by the kernel, and
    /// changes the next frame's `advance`, not the current one's (NETC-13).
    #[test]
    fn a_requested_nudge_applies_after_the_phase_and_is_clamped() {
        let mut app = App::new(AppDesc::default()).unwrap();
        let ask = Arc::new(Mutex::new(None::<f64>));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (a, sn) = (Arc::clone(&ask), Arc::clone(&seen));
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            0,
            "test.nudge",
            move |ctx| {
                if let Some(scale) = a.lock().unwrap().take() {
                    ctx.request_time_scale_nudge(scale);
                    ctx.request_time_scale_nudge(scale);
                }
            },
        );
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, "test.scale", move |ctx| {
                sn.lock().unwrap().push(ctx.clock.time_scale())
            });
        let dt = 1.0 / f64::from(app.clock().tick_rate());
        app.step_frames(1, dt);
        let before = app.clock().tick().0;
        // Asked in this frame's `NetReceive`: this frame's ticks were already counted at 1.0.
        *ask.lock().unwrap() = Some(1.5);
        app.step_frames(1, dt);
        assert_eq!(app.clock().tick().0, before + 1);
        let bound = 1.0 + DEFAULT_MAX_TIME_SCALE_NUDGE;
        assert_eq!(app.clock().time_scale(), bound, "clamped");
        assert_eq!(seen.lock().unwrap().last().copied(), Some(bound));
        assert_eq!(
            app.frame_loop().requests.pending_nudge(),
            None,
            "applied once"
        );
        // At 1.05 the clock runs fast: 20 frames of one tick's time make 21 ticks.
        app.step_frames(20, dt);
        assert_eq!(app.clock().tick().0, before + 1 + 21);
        *ask.lock().unwrap() = Some(f64::NAN);
        app.step_frames(1, dt);
        assert_eq!(app.clock().time_scale(), 1.0, "a non-finite request resets");
    }

    #[test]
    fn step_frames_marks_the_sim_from_the_given_clock() {
        let mut app = App::new(AppDesc::default()).unwrap();
        app.step_frames(1, 1.0 / 120.0);
        assert_eq!(
            app.frame_loop().last_markers().frame,
            0,
            "no clock, no markers"
        );
        let now = Arc::new(AtomicU64::new(0));
        let clock = Arc::clone(&now);
        app.set_latency_clock(move || clock.fetch_add(500, Ordering::Relaxed));
        app.frame_loop_mut().mark(LatencyPoint::InputSample, 0);
        now.store(1_000, Ordering::Relaxed);
        app.step_frames(1, 1.0 / 120.0);
        app.frame_loop_mut().mark(LatencyPoint::RenderSubmit, 3_000);
        app.frame_loop_mut().mark(LatencyPoint::Present, 4_000);
        let last = *app.frame_loop().last_markers();
        assert_eq!(last.get(LatencyPoint::SimStart), Some(1_000));
        assert_eq!(last.get(LatencyPoint::SimEnd), Some(1_500));
        assert_eq!(last.get(LatencyPoint::LateLatch), Some(2_000));
        assert_eq!(
            last.between(LatencyPoint::InputSample, LatencyPoint::Present),
            Some(4_000)
        );
    }

    struct NamedPlugin(&'static str, &'static [&'static str]);
    impl EnginePlugin for NamedPlugin {
        fn name(&self) -> &'static str {
            self.0
        }
        fn dependencies(&self) -> &'static [&'static str] {
            self.1
        }
        fn build(&self, app: &mut App) {
            app.frame_loop_mut()
                .add_phase_callback(FramePhase::Tick, 0, self.0, |_| {});
        }
    }

    struct PresentingPlugin;
    impl EnginePlugin for PresentingPlugin {
        fn name(&self) -> &'static str {
            "window"
        }
        fn needs_presentation(&self) -> bool {
            true
        }
        fn build(&self, _app: &mut App) {}
    }

    fn app_in(mode: AppMode) -> App {
        App::new(AppDesc {
            mode,
            ..AppDesc::default()
        })
        .unwrap()
    }

    #[test]
    fn server_app_refuses_presentation_plugin() {
        for mode in [AppMode::Server, AppMode::Headless, AppMode::Test] {
            let mut app = app_in(mode);
            assert!(matches!(
                app.add_plugin(&PresentingPlugin),
                Err(KernelError::PresentationInHeadless { plugin: "window", mode: m }) if m == mode
            ));
            assert!(app.plugins().is_empty());
        }
    }

    #[test]
    fn headless_app_accepts_sim_plugin() {
        for mode in [AppMode::Server, AppMode::Headless, AppMode::Test] {
            let mut app = app_in(mode);
            app.add_plugin(&NamedPlugin("sim", &[])).unwrap();
            assert_eq!(app.plugins(), &["sim"]);
        }
    }

    #[test]
    fn windowed_app_accepts_presentation_plugin() {
        for mode in [AppMode::Windowed, AppMode::Editor] {
            assert!(mode.presents());
            let mut app = app_in(mode);
            app.add_plugin(&PresentingPlugin).unwrap();
            app.add_plugin(&NamedPlugin("sim", &[])).unwrap();
            assert_eq!(app.plugins(), &["window", "sim"]);
        }
        assert!(!AppMode::Server.presents());
    }

    /// A plugin whose shutdown hook logs its name and the time it was given.
    struct ClosingPlugin(&'static str, Arc<Mutex<Vec<(&'static str, Duration)>>>);
    impl EnginePlugin for ClosingPlugin {
        fn name(&self) -> &'static str {
            self.0
        }
        fn build(&self, _app: &mut App) {}
        fn shutdown(&self) -> Option<ShutdownHook> {
            let (name, log) = (self.0, Arc::clone(&self.1));
            Some(Box::new(move |app: &mut App, left| {
                assert!(app.plugins().contains(&name));
                log.lock().unwrap().push((name, left));
            }))
        }
    }

    /// KERN-27: plugins see `shutdown` once, in reverse plugin order, on a normal exit, whether
    /// the app is shut down or dropped; a panic's unwind runs none.
    #[test]
    fn plugins_shut_down_once_in_reverse_order() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&ClosingPlugin("first", Arc::clone(&log)))
            .unwrap();
        app.add_plugin(&NamedPlugin("quiet", &[])).unwrap();
        app.add_plugin(&ClosingPlugin("second", Arc::clone(&log)))
            .unwrap();
        app.step_frames(1, 1.0 / 120.0);
        assert!(log.lock().unwrap().is_empty());
        assert_eq!(app.shutdown(), vec!["second", "first"]);
        assert!(app.shutdown().is_empty(), "a second shutdown runs nothing");
        drop(app);
        let names: Vec<_> = log.lock().unwrap().iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["second", "first"]);
        assert!(log
            .lock()
            .unwrap()
            .iter()
            .all(|(_, left)| *left <= SHUTDOWN_LIMIT));

        // Dropped without a shutdown: the drop runs the hooks.
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&ClosingPlugin("a", Arc::clone(&log)))
            .unwrap();
        app.add_plugin(&ClosingPlugin("b", Arc::clone(&log)))
            .unwrap();
        drop(app);
        let names: Vec<_> = log.lock().unwrap().iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["b", "a"]);

        // A panic that drops the app runs no hook.
        let log = Arc::new(Mutex::new(Vec::new()));
        let hooks = Arc::clone(&log);
        let unwound = std::panic::catch_unwind(AssertUnwindSafe(move || {
            let mut app = App::new(AppDesc::default()).unwrap();
            app.add_plugin(&ClosingPlugin("a", hooks)).unwrap();
            panic!("the session failed");
        }));
        assert!(unwound.is_err());
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn plugins_respect_dependencies_and_frames_step() {
        let mut app = App::new(AppDesc::default()).unwrap();
        assert!(matches!(
            app.add_plugin(&NamedPlugin("render", &["kernel"])),
            Err(KernelError::MissingPlugin {
                missing: "kernel",
                ..
            })
        ));
        app.add_plugin(&NamedPlugin("kernel", &[])).unwrap();
        app.add_plugin(&NamedPlugin("render", &["kernel"])).unwrap();
        assert!(matches!(
            app.add_plugin(&NamedPlugin("kernel", &[])),
            Err(KernelError::DuplicatePlugin("kernel"))
        ));
        app.step_frames(1, 1.0 / 120.0);
        assert_eq!(app.clock().tick(), Tick(1));
        assert_eq!(app.last_step_log(), &["kernel", "render"]);
        app.step_ticks(3);
        assert_eq!(app.clock().tick(), Tick(4));
        assert_eq!(app.last_step_log().len(), 6);
    }

    #[test]
    fn tick_callbacks_run_once_per_tick_and_other_phases_once_per_frame() {
        let mut app = App::new(AppDesc::default()).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for phase in [
            FramePhase::Present,
            FramePhase::Tick,
            FramePhase::InputSample,
        ] {
            let seen = Arc::clone(&seen);
            app.frame_loop_mut()
                .add_phase_callback(phase, 0, "probe", move |ctx| {
                    lock(&seen).push((ctx.phase, ctx.tick.0));
                });
        }
        app.step_frames(1, 3.0 / 120.0);
        assert_eq!(
            *lock(&seen),
            [
                (FramePhase::InputSample, 3),
                (FramePhase::Tick, 1),
                (FramePhase::Tick, 2),
                (FramePhase::Tick, 3),
                (FramePhase::Present, 3),
            ]
        );
    }

    #[test]
    fn network_phases_bracket_the_ticks() {
        let mut app = App::new(AppDesc {
            tick_rate: 60,
            ..AppDesc::default()
        })
        .unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for phase in FramePhase::ALL {
            let seen = Arc::clone(&seen);
            app.frame_loop_mut()
                .add_phase_callback(phase, 0, "probe", move |ctx| {
                    lock(&seen).push(ctx.phase);
                });
        }
        app.step_frames(1, 2.0 / 60.0);
        assert_eq!(
            *lock(&seen),
            [
                FramePhase::PumpOs,
                FramePhase::InputSample,
                FramePhase::NetReceive,
                FramePhase::Tick,
                FramePhase::Tick,
                FramePhase::PostTick,
                FramePhase::NetSend,
                FramePhase::AgentSync,
                FramePhase::LateLatch,
                FramePhase::Extract,
                FramePhase::Present,
            ]
        );
        lock(&seen).clear();
        app.step_net_ticks(2);
        assert_eq!(app.clock().tick(), Tick(4));
        assert_eq!(lock(&seen).len(), 10);
        assert_eq!(lock(&seen)[0], FramePhase::NetReceive);
        assert_eq!(lock(&seen)[3], FramePhase::NetSend);
        assert!(FramePhase::NetReceive.is_latency_critical());
        assert!(FramePhase::InputSample.is_latency_critical());
        assert!(!FramePhase::Tick.is_latency_critical());
        assert_eq!(
            phase_job("net.poll", FramePhase::NetReceive, MemTag::Kernel).priority,
            TaskPriority::Critical
        );
    }

    #[test]
    fn tick_time_and_nudges_are_bounded() {
        let mut clock = TickClock::new(64).unwrap();
        clock.advance(1.5 / 64.0);
        assert_eq!(clock.now(), TickTime::new(1, 0.5));
        assert_eq!(TickTime::new(10, 0.25).rewound(2.5), TickTime::new(7, 0.75));
        assert_eq!(TickTime::new(1, 0.0).rewound(5.0), TickTime::default());
        clock.nudge_time_scale(1.5);
        assert!((clock.time_scale() - (1.0 + DEFAULT_MAX_TIME_SCALE_NUDGE)).abs() < 1e-12);
        clock.nudge_time_scale(f64::NAN);
        assert_eq!(clock.time_scale(), 1.0);
        clock.set_max_time_scale_nudge(0.0);
        clock.nudge_time_scale(0.9);
        assert_eq!(clock.time_scale(), 1.0);
        clock.set_max_time_scale_nudge(1.0);
        clock.nudge_time_scale(0.5);
        assert!((clock.time_scale() - (1.0 - MAX_TIME_SCALE_NUDGE_LIMIT)).abs() < 1e-12);
    }

    #[test]
    fn frame_pacer_reports_dt_and_slack() {
        let mut pacer = FramePacer::new(120.0);
        let first = pacer.pace(1.0);
        assert!((first.dt - (1.0 / 120.0)).abs() < 1e-9);
        assert_eq!(first.sleep_secs, 0.0);
        let early = pacer.pace(1.0 + (1.0 / 240.0));
        assert!(early.sleep_secs > 0.0);
        let late = pacer.pace(1.0 + (1.0 / 240.0) + (1.0 / 60.0));
        assert_eq!(late.sleep_secs, 0.0);
        assert!(late.dt > pacer.target_dt());
    }

    #[test]
    fn pacer_caps_frame_dt() {
        let mut pacer = FramePacer::new(60.0);
        pacer.set_max_dt(0.1);
        assert_eq!(pacer.next_due(), None);
        pacer.pace(10.0);
        assert!((pacer.next_due().unwrap() - (10.0 + 1.0 / 60.0)).abs() < 1e-12);
        let stalled = pacer.pace(12.5);
        assert_eq!(stalled.dt, 0.1, "a 2.5 s stall reports the cap");
        let next = pacer.pace(12.5 + 1.0 / 60.0);
        assert!((next.dt - 1.0 / 60.0).abs() < 1e-9);
        pacer.restart();
        assert!(
            (pacer.pace(99.0).dt - 1.0 / 60.0).abs() < 1e-12,
            "a restart starts afresh"
        );
    }

    #[test]
    fn chunked_jobs_keep_order() {
        let jobs = JobSystem::new(2);
        let inline = jobs.for_each_chunk(vec![1, 2, 3, 4], 2, true, |chunk| {
            chunk.into_iter().map(|n| n + 1).collect()
        });
        let parallel = jobs.for_each_chunk(vec![1, 2, 3, 4], 2, false, |chunk| {
            chunk.into_iter().map(|n| n + 1).collect()
        });
        assert_eq!(inline, vec![2, 3, 4, 5]);
        assert_eq!(parallel, inline);
    }
}
