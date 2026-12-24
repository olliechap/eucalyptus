//! The pipeline cache's backend-neutral half (RHI-05, RHI-25 and MAT-15, moved here by RHI-12a):
//! the table of pipelines and shader modules with their holds, keys and release rule
//! ([`PipelineCore`]), and the background compile thread ([`CompileWorker`]).
//!
//! Each backend glues it to its own objects: `euc_rhi`'s cache to `wgpu` pipelines, with the disk
//! file and a page's error scopes on top; `euc_rhi_vulkan`'s to Vulkan ones. Both therefore share
//! one rule: a pipeline leaves the table only once every hold is released, no unsubmitted list has
//! bound it, and the last submit that did has completed. Not used outside the RHI's backends.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use web_time::Instant;

use crate::pipeline::{
    ContentHash, PipelineCacheStats, PipelineDesc, PipelineHandle, PipelineKey, PipelineStatus,
};

/// Why a pipeline cannot be bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unbound {
    Pending,
    Failed,
    /// Its last hold was released, or the handle is stale.
    Released,
}

struct Entry<P> {
    key: PipelineKey,
    label: String,
    status: PipelineStatus,
    error: Option<String>,
    compiled: Option<P>,
    push_constant_bytes: u32,
    /// Bumped each time the slot is reused.
    generation: u32,
    /// The slot holds no pipeline and is on the free list.
    vacant: bool,
    /// `get_or_create*` calls not yet matched by a `release` (RHI-25).
    holds: u32,
    /// Command lists that bound it and are not yet submitted or dropped.
    recorded: u32,
    /// The last list that noted a bind, so a list notes each pipeline about once.
    last_list: u64,
    /// The newest submit serial whose lists bound it.
    last_serial: u64,
    /// On the released list.
    listed: bool,
    /// The shader modules it counts a reference on.
    shaders: Vec<ContentHash>,
}

/// The live entry a handle names, if its slot was not freed or reused since.
fn live<P>(entries: &[Entry<P>], handle: PipelineHandle) -> Option<&Entry<P>> {
    entries
        .get(handle.index())
        .filter(|e| !e.vacant && e.generation == handle.generation())
}

fn live_mut<P>(entries: &mut [Entry<P>], handle: PipelineHandle) -> Option<&mut Entry<P>> {
    entries
        .get_mut(handle.index())
        .filter(|e| !e.vacant && e.generation == handle.generation())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Identifies command lists for [`PipelineCore::bind`]; 0 is none.
static NEXT_LIST: AtomicU64 = AtomicU64::new(1);

/// A new list's number.
pub fn next_list() -> u64 {
    NEXT_LIST.fetch_add(1, Ordering::Relaxed)
}

/// What [`PipelineCore::collect`] freed.
#[derive(Debug, Default)]
pub struct Freed {
    pub pipelines: usize,
    /// Keys of those that had compiled.
    pub ready_keys: Vec<PipelineKey>,
}

/// The cache's table: pipelines `P` by key and handle, and the shader modules `M` they use.
///
/// Lock order: `released`, `by_key`, `modules`, `entries`, `vacant`.
pub struct PipelineCore<M, P> {
    entries: Mutex<Vec<Entry<P>>>,
    /// Freed slots, reused before the list grows.
    vacant: Mutex<Vec<u32>>,
    by_key: Mutex<HashMap<PipelineKey, PipelineHandle>>,
    /// Shader modules by bytecode, each with the number of live pipelines that use it. The
    /// module is made by the first compile that needs it.
    modules: Mutex<HashMap<ContentHash, (Option<M>, u32)>>,
    /// Pipelines whose last hold was released, until they are freed (RHI-25).
    released: Mutex<Vec<PipelineHandle>>,
    freed: AtomicU64,
    changed: Condvar,
    hits: AtomicU64,
    misses: AtomicU64,
    blocking: AtomicU64,
    background: AtomicU64,
    compile_micros: AtomicU64,
}

impl<M, P> Default for PipelineCore<M, P> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            vacant: Mutex::new(Vec::new()),
            by_key: Mutex::new(HashMap::new()),
            modules: Mutex::new(HashMap::new()),
            released: Mutex::new(Vec::new()),
            freed: AtomicU64::new(0),
            changed: Condvar::new(),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            blocking: AtomicU64::new(0),
            background: AtomicU64::new(0),
            compile_micros: AtomicU64::new(0),
        }
    }
}

impl<M: Clone, P: Clone> PipelineCore<M, P> {
    /// The pipeline of `desc`, with one more hold; for a new one also the job that compiles it.
    /// `missed` runs for a new key. `gather` makes the job, or says why there is none: the
    /// pipeline is then `Failed` with that message. Neither may use the core.
    pub fn lookup_or_insert<J>(
        &self,
        desc: &PipelineDesc,
        missed: impl FnOnce(PipelineKey),
        gather: impl FnOnce(PipelineHandle) -> Result<J, String>,
    ) -> (PipelineHandle, Option<J>) {
        let key = desc.key();
        let mut by_key = lock(&self.by_key);
        if let Some(handle) = by_key.get(&key).copied() {
            self.hits.fetch_add(1, Ordering::Relaxed);
            // `by_key` names only live entries: `collect` removes a key under this lock.
            if let Some(entry) = live_mut(&mut lock(&self.entries), handle) {
                entry.holds = entry.holds.saturating_add(1);
            }
            return (handle, None);
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        missed(key);
        let shaders: Vec<ContentHash> = desc.stages().iter().map(|s| s.bytecode).collect();
        {
            let mut modules = lock(&self.modules);
            for hash in &shaders {
                modules.entry(*hash).or_insert((None, 0)).1 += 1;
            }
        }
        let mut entries = lock(&self.entries);
        let reused = lock(&self.vacant).pop();
        let (index, generation) = match reused {
            Some(index) => (index, entries[index as usize].generation.wrapping_add(1)),
            None => (entries.len() as u32, 0),
        };
        let handle = PipelineHandle::new(index, generation);
        let mut entry = Entry {
            key,
            label: desc.label().to_string(),
            status: PipelineStatus::Pending,
            error: None,
            compiled: None,
            push_constant_bytes: desc.push_constant_bytes(),
            generation,
            vacant: false,
            holds: 1,
            recorded: 0,
            last_list: 0,
            last_serial: 0,
            listed: false,
            shaders,
        };
        let job = match gather(handle) {
            Ok(job) => Some(job),
            Err(message) => {
                entry.status = PipelineStatus::Failed;
                entry.error = Some(message);
                None
            }
        };
        match reused {
            Some(index) => entries[index as usize] = entry,
            None => entries.push(entry),
        }
        by_key.insert(key, handle);
        (handle, job)
    }

    /// Gives back one hold. `false` for a stale handle, or one with no holds left.
    pub fn release(&self, handle: PipelineHandle) -> bool {
        let list = {
            let mut entries = lock(&self.entries);
            let Some(entry) = live_mut(&mut entries, handle).filter(|e| e.holds > 0) else {
                return false;
            };
            entry.holds -= 1;
            let list = entry.holds == 0 && !entry.listed;
            entry.listed |= list;
            list
        };
        if list {
            lock(&self.released).push(handle);
        }
        true
    }

    /// Waits until the pipeline leaves `Pending` or `timeout` passes.
    pub fn wait(&self, handle: PipelineHandle, timeout: Duration) -> PipelineStatus {
        let deadline = Instant::now() + timeout;
        let mut entries = lock(&self.entries);
        loop {
            let status = live(&entries, handle)
                .filter(|entry| entry.holds > 0)
                .map_or(PipelineStatus::Failed, |entry| entry.status);
            let now = Instant::now();
            if status != PipelineStatus::Pending || now >= deadline {
                return status;
            }
            entries = self
                .changed
                .wait_timeout(entries, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// A released or stale handle is `Failed`.
    pub fn status(&self, handle: PipelineHandle) -> PipelineStatus {
        live(&lock(&self.entries), handle)
            .filter(|e| e.holds > 0)
            .map_or(PipelineStatus::Failed, |e| e.status)
    }

    /// Whether `handle`'s last hold was given back, or it is stale.
    pub fn released(&self, handle: PipelineHandle) -> bool {
        live(&lock(&self.entries), handle).is_none_or(|e| e.holds == 0)
    }

    /// Why a pipeline failed; for a released one, that it was released.
    pub fn error(&self, handle: PipelineHandle) -> Option<String> {
        match live(&lock(&self.entries), handle) {
            Some(e) if e.holds > 0 => e.error.clone(),
            _ => Some("pipeline released".into()),
        }
    }

    /// The key, until the pipeline is freed.
    pub fn key(&self, handle: PipelineHandle) -> Option<PipelineKey> {
        live(&lock(&self.entries), handle).map(|e| e.key)
    }

    /// The label, until the pipeline is freed.
    pub fn label(&self, handle: PipelineHandle) -> Option<String> {
        live(&lock(&self.entries), handle).map(|e| e.label.clone())
    }

    /// The table's counters; a backend adds its own.
    pub fn stats(&self) -> PipelineCacheStats {
        let mut stats = PipelineCacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            blocking_compiles: self.blocking.load(Ordering::Relaxed),
            background_compiles: self.background.load(Ordering::Relaxed),
            compile_micros: self.compile_micros.load(Ordering::Relaxed),
            freed: self.freed.load(Ordering::Relaxed),
            ..PipelineCacheStats::default()
        };
        stats.shader_modules = lock(&self.modules)
            .values()
            .filter(|(module, _)| module.is_some())
            .count() as u32;
        for entry in lock(&self.entries).iter().filter(|e| !e.vacant) {
            stats.entries += 1;
            stats.released += u32::from(entry.holds == 0);
            match entry.status {
                PipelineStatus::Pending => stats.pending += 1,
                PipelineStatus::Ready => stats.ready += 1,
                PipelineStatus::Failed => stats.failed += 1,
            }
        }
        stats
    }

    /// The pipeline to bind and its push-constant bytes, noted once in `noted` for the list
    /// numbered `list` ([`next_list`]; 0 notes every time), so it is not freed before
    /// [`Self::settle`] and the list's submit.
    pub fn bind(
        &self,
        handle: PipelineHandle,
        list: u64,
        noted: &mut Vec<PipelineHandle>,
    ) -> Result<(P, u32), Unbound> {
        let mut entries = lock(&self.entries);
        let entry = live_mut(&mut entries, handle)
            .filter(|e| e.holds > 0)
            .ok_or(Unbound::Released)?;
        match (&entry.compiled, entry.status) {
            (Some(compiled), PipelineStatus::Ready) => {
                if entry.last_list != list || list == 0 {
                    entry.last_list = list;
                    entry.recorded += 1;
                    noted.push(handle);
                }
                Ok((compiled.clone(), entry.push_constant_bytes))
            }
            (_, PipelineStatus::Pending) => Err(Unbound::Pending),
            _ => Err(Unbound::Failed),
        }
    }

    /// Settles a list's notes: no unsubmitted list holds them any more, and with a `serial` they
    /// wait for that submit.
    pub fn settle(&self, noted: &[PipelineHandle], serial: Option<u64>) {
        let mut entries = lock(&self.entries);
        for handle in noted {
            // A noted entry cannot be freed while `recorded` counts the note, so it is live.
            if let Some(entry) = live_mut(&mut entries, *handle) {
                entry.recorded = entry.recorded.saturating_sub(1);
                if let Some(serial) = serial {
                    entry.last_serial = entry.last_serial.max(serial);
                }
            }
        }
    }

    /// Frees released pipelines with no unsubmitted list noting them and whose last submit
    /// has completed. A pipeline taken back by `lookup_or_insert` since leaves the list. What is
    /// freed is dropped with no lock held.
    pub fn collect(&self, completed: u64) -> Freed {
        let mut freed = Freed::default();
        let mut released = lock(&self.released);
        if released.is_empty() {
            return freed;
        }
        let mut by_key = lock(&self.by_key);
        let mut entries = lock(&self.entries);
        let mut shaders = Vec::new();
        let mut vacated = Vec::new();
        let mut dropped = Vec::new();
        released.retain(|handle| {
            let Some(entry) = live_mut(&mut entries, *handle) else {
                return false;
            };
            if entry.holds > 0 {
                entry.listed = false;
                return false;
            }
            if entry.recorded > 0 || entry.last_serial > completed {
                return true;
            }
            if by_key.get(&entry.key) == Some(handle) {
                by_key.remove(&entry.key);
            }
            if entry.status == PipelineStatus::Ready {
                freed.ready_keys.push(entry.key);
            }
            shaders.append(&mut entry.shaders);
            entry.vacant = true;
            entry.listed = false;
            dropped.extend(entry.compiled.take());
            entry.error = None;
            entry.label = String::new();
            vacated.push(handle.index() as u32);
            false
        });
        drop(entries);
        drop(by_key);
        drop(released);
        freed.pipelines = vacated.len();
        lock(&self.vacant).extend(vacated);
        let mut modules_dropped = Vec::new();
        {
            let mut modules = lock(&self.modules);
            for hash in shaders {
                if let Some((_, refs)) = modules.get_mut(&hash) {
                    *refs = refs.saturating_sub(1);
                    if *refs == 0 {
                        modules_dropped.extend(modules.remove(&hash));
                    }
                }
            }
        }
        self.freed
            .fetch_add(freed.pipelines as u64, Ordering::Relaxed);
        freed
    }

    /// The module for `hash`, if a compile made it and a live pipeline still uses it.
    pub fn module(&self, hash: ContentHash) -> Option<M> {
        lock(&self.modules).get(&hash)?.0.clone()
    }

    /// Keeps the module a compile made while a live pipeline counts a reference on it; one whose
    /// pipelines were all freed is not kept.
    pub fn keep_module(&self, hash: ContentHash, module: &M) {
        if let Some((slot, _)) = lock(&self.modules).get_mut(&hash) {
            *slot = Some(module.clone());
        }
    }

    /// Counts a compile and its time.
    pub fn count_compile(&self, blocking: bool, took: Duration) {
        self.compile_micros
            .fetch_add(took.as_micros() as u64, Ordering::Relaxed);
        let counter = if blocking {
            &self.blocking
        } else {
            &self.background
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    /// A compile's result: `Ready`, or `Failed` with its message. Wakes every waiter. The key of
    /// one that is ready; one released and freed while it compiled is gone, and its result is
    /// dropped.
    pub fn finish(&self, handle: PipelineHandle, result: Result<P, String>) -> Option<PipelineKey> {
        let mut ready = None;
        if let Some(entry) = live_mut(&mut lock(&self.entries), handle) {
            match result {
                Ok(compiled) => {
                    entry.status = PipelineStatus::Ready;
                    entry.compiled = Some(compiled);
                    ready = Some(entry.key);
                }
                Err(error) => {
                    entry.status = PipelineStatus::Failed;
                    entry.error = Some(error);
                }
            }
        }
        self.changed.notify_all();
        ready
    }

    /// The keys of every live pipeline that is ready.
    pub fn ready_keys(&self) -> Vec<PipelineKey> {
        lock(&self.entries)
            .iter()
            .filter(|entry| !entry.vacant && entry.status == PipelineStatus::Ready)
            .map(|entry| entry.key)
            .collect()
    }

    /// Takes every pipeline and module out, at the device's teardown: none can be bound again.
    pub fn clear(&self) -> (Vec<P>, Vec<M>) {
        lock(&self.by_key).clear();
        let modules = lock(&self.modules)
            .drain()
            .filter_map(|(_, (module, _))| module)
            .collect();
        let mut entries = lock(&self.entries);
        let pipelines = entries
            .iter_mut()
            .filter_map(|entry| {
                entry.status = PipelineStatus::Failed;
                entry.compiled.take()
            })
            .collect();
        (pipelines, modules)
    }
}

/// The background compile thread, `euc_rhi.pso`, held by the cache's handles and never by the
/// thread (MAT-15): `J` must hold no handle to the cache.
pub struct CompileWorker<J> {
    thread: Mutex<Option<WorkerThread<J>>>,
    /// Set by [`Self::shutdown`]: no thread is started again, and new pipelines compile in the
    /// caller.
    closed: AtomicBool,
}

struct WorkerThread<J> {
    sender: mpsc::Sender<Box<J>>,
    handle: std::thread::JoinHandle<()>,
    flags: Arc<WorkerFlags>,
}

/// What the compile thread and its owners share.
#[derive(Default)]
pub(crate) struct WorkerFlags {
    /// Asks the thread to stop after the compile in flight.
    pub stop: AtomicBool,
    /// A compile is running.
    pub busy: AtomicBool,
    /// The thread has left its loop.
    pub exited: AtomicBool,
}

impl<J> Default for CompileWorker<J> {
    fn default() -> Self {
        Self {
            thread: Mutex::new(None),
            closed: AtomicBool::new(false),
        }
    }
}

impl<J: Send + 'static> CompileWorker<J> {
    /// Queues `job`, starting the thread if there is none. The thread hands each job to the
    /// `compile` of the call that started it, until that returns `false` (the cache is gone).
    /// Gives the job back when no thread can take it.
    pub fn send(
        &self,
        job: Box<J>,
        compile: impl FnMut(J) -> bool + Send + 'static,
    ) -> Result<(), Box<J>> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(job);
        }
        let mut thread = lock(&self.thread);
        if thread.is_none() {
            let (sender, receiver) = mpsc::channel::<Box<J>>();
            let flags = Arc::new(WorkerFlags::default());
            let seen = Arc::clone(&flags);
            let mut compile = compile;
            let spawned = std::thread::Builder::new()
                .name("euc_rhi.pso".into())
                .spawn(move || {
                    // PLAT-20: an overflow on this thread is reported too.
                    let _ = euc_platform::guard_current_thread();
                    while let Ok(job) = receiver.recv() {
                        if seen.stop.load(Ordering::SeqCst) {
                            break;
                        }
                        seen.busy.store(true, Ordering::SeqCst);
                        let more = compile(*job);
                        seen.busy.store(false, Ordering::SeqCst);
                        if !more {
                            break;
                        }
                    }
                    seen.exited.store(true, Ordering::SeqCst);
                });
            let Ok(handle) = spawned else {
                return Err(job);
            };
            *thread = Some(WorkerThread {
                sender,
                handle,
                flags,
            });
        }
        match thread.as_ref() {
            Some(worker) => worker.sender.send(job).map_err(|err| err.0),
            None => Err(job),
        }
    }
}

impl<J> CompileWorker<J> {
    /// Stops and joins the compile thread: it finishes the compile in flight and leaves the
    /// queued ones `Pending`. No lock is held across the join, since a compile takes the
    /// cache's locks. Called again, it does nothing.
    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let taken = lock(&self.thread).take();
        let Some(WorkerThread {
            sender,
            handle,
            flags,
        }) = taken
        else {
            return;
        };
        flags.stop.store(true, Ordering::SeqCst);
        drop(sender);
        // The thread holds no handle, so the last one never drops on it.
        debug_assert_ne!(handle.thread().id(), std::thread::current().id());
        if handle.thread().id() == std::thread::current().id() {
            return;
        }
        if flags.busy.load(Ordering::SeqCst) {
            tracing::debug!(
                target: "euc.rhi",
                "pipeline cache shutting down: waiting for the compile in flight"
            );
        }
        let _ = handle.join();
    }

    /// The compile thread's flags, while it runs.
    #[cfg(test)]
    pub(crate) fn flags(&self) -> Option<Arc<WorkerFlags>> {
        lock(&self.thread).as_ref().map(|t| Arc::clone(&t.flags))
    }
}

impl<J> Drop for CompileWorker<J> {
    fn drop(&mut self) {
        self.shutdown();
    }
}
