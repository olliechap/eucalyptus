//! Pipelines built together on several threads (RHI-52).
//!
//! A client's renderer asks for about a hundred pipelines while it is made, one after another,
//! each compiled in the caller ([`PipelineCache::get_or_create_blocking`]). Inside
//! [`PipelineCache::batch`] those calls only queue their compiles, as they do on a page, and a
//! few threads compile them while the caller goes on. The caller then watches
//! [`PipelineBatch::progress`], so its window keeps answering, and takes the result with
//! [`PipelineBatch::finish`].

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::pipeline::{CacheInner, Job, PipelineCache, PipelineHandle, PipelineStatus};

/// The most threads a batch compiles on. The driver holds locks of its own, so more add little.
const MOST_THREADS: usize = 8;

/// How long [`PipelineBatch::finish`] waits for a pipeline another caller is compiling.
const OTHERS_WAIT: Duration = Duration::from_secs(120);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    /// The batch the calling thread gathers into, with the cache it belongs to.
    static GATHERING: RefCell<Option<(Arc<CacheInner>, Arc<Queue>)>> = const { RefCell::new(None) };
}

/// What a batch's threads share.
#[derive(Default)]
struct Queue {
    state: Mutex<QueueState>,
    changed: Condvar,
}

#[derive(Default)]
struct QueueState {
    jobs: VecDeque<Job>,
    /// Every pipeline asked for, once each time.
    handles: Vec<PipelineHandle>,
    /// No more jobs are coming: a thread leaves when the queue is empty.
    closed: bool,
}

impl Queue {
    /// The next compile; waits for one until the queue is closed.
    fn next(&self) -> Option<Job> {
        let mut state = lock(&self.state);
        loop {
            if let Some(job) = state.jobs.pop_front() {
                return Some(job);
            }
            if state.closed {
                return None;
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn close(&self) {
        lock(&self.state).closed = true;
        self.changed.notify_all();
    }
}

/// The batch `cache` gathers into on this thread, if any.
fn gathering(cache: &Arc<CacheInner>) -> Option<Arc<Queue>> {
    GATHERING.with(|gathering| {
        gathering
            .borrow()
            .as_ref()
            .filter(|(of, _)| Arc::ptr_eq(of, cache))
            .map(|(_, queue)| Arc::clone(queue))
    })
}

/// Whether this thread gathers `cache`'s pipelines into a batch now.
pub(crate) fn is_gathering(cache: &Arc<CacheInner>) -> bool {
    gathering(cache).is_some()
}

/// Queues a blocking request's compile, `job`, on this thread's batch. `false`, with `job` left
/// alone, when there is none.
pub(crate) fn gather(
    cache: &Arc<CacheInner>,
    handle: PipelineHandle,
    job: &mut Option<Job>,
) -> bool {
    let Some(queue) = gathering(cache) else {
        return false;
    };
    let mut state = lock(&queue.state);
    state.handles.push(handle);
    if let Some(job) = job.take() {
        state.jobs.push_back(job);
        drop(state);
        queue.changed.notify_one();
    }
    true
}

/// Pipelines compiling on a batch's threads ([`PipelineCache::batch`]). Dropping it stops the
/// compiles that have not started, which stay `Pending`, and waits for those that have.
#[must_use = "dropping a batch stops its compiles; call finish"]
pub struct PipelineBatch {
    queue: Arc<Queue>,
    threads: Vec<JoinHandle<()>>,
    /// Declared last: the threads hold the cache too, and are joined first, so its last handle
    /// never goes on one of them (MAT-15).
    cache: PipelineCache,
}

impl PipelineCache {
    /// Runs `build`, and compiles the pipelines it asks for with
    /// [`Self::get_or_create_blocking`] from this thread on several threads at once. Those calls
    /// return with the pipeline still `Pending`, as they do on a page, so `build` must take only
    /// `Failed` for an error. Binding one inside `build`, or a [`Self::wait`] for it, waits
    /// until it has compiled.
    ///
    /// Nothing may be drawn with the pipelines before [`PipelineBatch::finish`] has returned, or
    /// [`PipelineBatch::progress`] says they are all done. On a page, and on a machine that
    /// gives no thread, `build` runs as it would without a batch.
    pub fn batch<R>(&self, build: impl FnOnce() -> R) -> (R, PipelineBatch) {
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .saturating_sub(1)
            .clamp(1, MOST_THREADS);
        self.batch_on(threads, build)
    }

    pub(crate) fn batch_on<R>(
        &self,
        threads: usize,
        build: impl FnOnce() -> R,
    ) -> (R, PipelineBatch) {
        /// Puts the outer batch back even if `build` panics.
        struct Restore(Option<(Arc<CacheInner>, Arc<Queue>)>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let outer = self.0.take();
                GATHERING.with(|gathering| *gathering.borrow_mut() = outer);
            }
        }
        let mut batch = PipelineBatch {
            queue: Arc::new(Queue::default()),
            threads: Vec::new(),
            cache: self.clone(),
        };
        let threads = if self.compiles_on_a_page() {
            0
        } else {
            threads
        };
        for _ in 0..threads {
            let (inner, queue) = (Arc::clone(self.inner()), Arc::clone(&batch.queue));
            let spawned = std::thread::Builder::new()
                .name("euc_rhi.batch".into())
                .spawn(move || {
                    // PLAT-20: an overflow on this thread is reported too.
                    let _ = euc_platform::guard_current_thread();
                    while let Some(job) = queue.next() {
                        inner.compile(job, false);
                    }
                });
            match spawned {
                Ok(thread) => batch.threads.push(thread),
                Err(_) => break,
            }
        }
        let built = if batch.threads.is_empty() {
            build()
        } else {
            let mine = (Arc::clone(self.inner()), Arc::clone(&batch.queue));
            let _restore = Restore(GATHERING.with(|g| g.borrow_mut().replace(mine)));
            build()
        };
        batch.queue.close();
        (built, batch)
    }
}

impl PipelineBatch {
    /// How many of the pipelines have finished compiling, ready or failed, and how many there
    /// are.
    pub fn progress(&self) -> (u32, u32) {
        let state = lock(&self.queue.state);
        let pending = state
            .handles
            .iter()
            .filter(|h| self.cache.status(**h) == PipelineStatus::Pending)
            .count();
        let total = state.handles.len();
        ((total - pending) as u32, total as u32)
    }

    /// Whether every pipeline has finished compiling: [`Self::finish`] then returns at once.
    pub fn is_done(&self) -> bool {
        let (done, total) = self.progress();
        done == total
    }

    /// Waits for every pipeline, compiling on this thread too. `Err` with the first that failed,
    /// by its label.
    pub fn finish(mut self) -> Result<(), String> {
        while let Some(job) = self.queue.next() {
            self.cache.inner().compile(job, false);
        }
        self.join();
        let handles = std::mem::take(&mut lock(&self.queue.state).handles);
        for handle in handles {
            // One `build` gave back is nobody's any more.
            if self.cache.released(handle) {
                continue;
            }
            // Another caller, or the cache's own thread, may still be on it.
            if self.cache.wait(handle, OTHERS_WAIT) != PipelineStatus::Ready {
                return Err(format!(
                    "{}: {}",
                    self.cache.label(handle).unwrap_or_default(),
                    self.cache
                        .error(handle)
                        .unwrap_or_else(|| "still compiling".into())
                ));
            }
        }
        Ok(())
    }

    fn join(&mut self) {
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for PipelineBatch {
    fn drop(&mut self) {
        lock(&self.queue.state).jobs.clear();
        self.queue.close();
        self.join();
    }
}
