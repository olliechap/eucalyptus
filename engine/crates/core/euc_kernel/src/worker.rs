//! The `Normal` mode on per-worker deques, an injector and the priority sweep (KERN-11b).
//!
//! A `Normal` pool with workers keeps its queued jobs in an [`Arena`] and passes [`Token`]s
//! naming them. Each worker owns one [`Deque`] per [`TaskPriority`]; a job spawned on a worker
//! goes to that worker's deque for its priority, and a job spawned on any other thread, or on a
//! worker whose deque is full, goes to the pool's injector: one lock over one FIFO lane of
//! tokens per priority.
//!
//! Every thread that looks for work runs the same sweep. For each priority from `Critical` to
//! `Background` it pops its own deque (newest first), then steals from the other workers'
//! deques (oldest first) in an order drawn from its own `euc_math::Rng` stream, then takes the
//! injector's lane. The first claim that wins runs. A thread that is not a worker (a caller
//! waiting on a job or a scope) has no deques of its own and only steals and reads the
//! injector. So a `Critical` job never waits behind a lane of `Normal` work, and no two
//! workers meet on one lock unless both have run out of their own work.
//!
//! Wake-ups keep KERN-36's rule. A push into an empty deque, or into an empty injector, wakes
//! one parked worker if one is parked, and a worker that takes a job and sees more wakes the
//! next. A worker parks on the pool's condvar only after it has counted itself idle and looked
//! at every deque and the injector once more; a pusher counts idle workers after its push, with
//! a `SeqCst` fence on both sides, so one of the two always sees the other.
//!
//! The ordered modes (`Deterministic`, `Shuffle`) never come here: they keep their one locked
//! queue of jobs.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::{fence, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use euc_math::{Rng, StreamId};

use crate::arena::Arena;
use crate::deque::{Deque, Steal, Token};
use crate::{hook, lock, Job, Shared};

/// Each worker's deque per priority holds this many tokens; more go to the injector. A deque's
/// buffer is fixed for its life (a thief may be reading it), so `reserve` grows the injector
/// and the arena, not the deques.
pub(crate) const DEQUE_CAPACITY: usize = 256;

const PRIORITIES: usize = 4;

/// The injector: one FIFO lane of tokens per priority, for jobs from threads that are not
/// workers and for jobs a full deque refused.
#[derive(Default)]
pub(crate) struct Injector {
    pub(crate) lanes: [VecDeque<Token>; PRIORITIES],
}

/// A `Normal` pool's work-stealing state.
pub(crate) struct Stealing {
    pub(crate) arena: Arena<Job>,
    /// `deques[worker][priority]`.
    deques: Box<[[Deque; PRIORITIES]]>,
    pub(crate) injector: Mutex<Injector>,
    /// Tokens in the injector, so a sweep skips its lock when it is empty.
    injector_len: AtomicUsize,
    /// Workers counted idle: about to park or parked on the pool's condvar.
    idle: AtomicUsize,
    /// Where a thread that is not a worker starts its steal order.
    outside_start: AtomicUsize,
    /// Tokens taken from another worker's deque: [`crate::JobStats::stolen`].
    pub(crate) stolen: AtomicU64,
    /// Tokens put in the injector: [`crate::JobStats::injected`].
    pub(crate) injected: AtomicU64,
}

thread_local! {
    /// The pool this thread is a worker of (its `Shared`'s address) and its index there, or
    /// `(0, 0)`.
    static WORKER: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    /// The worker's steal-order stream, drawn from its index.
    static STEAL_ORDER: RefCell<Option<Rng>> = const { RefCell::new(None) };
}

impl Stealing {
    pub(crate) fn new(workers: usize) -> Stealing {
        Stealing {
            arena: Arena::new(),
            deques: (0..workers)
                .map(|_| std::array::from_fn(|_| Deque::with_capacity(DEQUE_CAPACITY)))
                .collect(),
            injector: Mutex::new(Injector::default()),
            injector_len: AtomicUsize::new(0),
            idle: AtomicUsize::new(0),
            outside_start: AtomicUsize::new(0),
            stolen: AtomicU64::new(0),
            injected: AtomicU64::new(0),
        }
    }

    /// Sizes the arena for `depth` queued jobs on `workers` workers and the injector's lanes for
    /// `depth` tokens each, so a pool kept within its reservation queues without allocating.
    pub(crate) fn reserve(&self, depth: usize) {
        self.arena.reserve(depth + self.deques.len());
        let mut injector = lock(&self.injector);
        for lane in &mut injector.lanes {
            lane.reserve(depth.saturating_sub(lane.len()));
        }
    }

    /// Whether any deque or the injector holds a token.
    fn has_work(&self) -> bool {
        self.injector_len.load(Ordering::SeqCst) > 0
            || self
                .deques
                .iter()
                .flatten()
                .any(|deque| deque.len_hint() > 0)
    }
}

impl Shared {
    fn stealing(&self) -> &Stealing {
        self.steal.as_ref().expect("a Normal pool with workers")
    }

    /// This thread's index if it is a worker of this pool.
    fn worker_index(&self) -> Option<usize> {
        let (key, index) = WORKER.get();
        (key == self.key()).then_some(index)
    }

    /// Wakes one parked worker if any is counted idle. The fence pairs with the one a worker
    /// runs after counting itself idle: either this sees its count, or it sees this push.
    fn wake_one(&self) {
        fence(Ordering::SeqCst);
        if self.stealing().idle.load(Ordering::SeqCst) > 0 {
            // Under the lock the worker parks with, so the notice cannot fall between its last
            // look and its wait.
            let _queue = lock(&self.queue);
            self.work.notify_one();
        }
    }

    /// Queues `job` (`Normal` mode, workers running): on this thread's deque for its priority
    /// if this is one of the pool's workers and the deque has room, else in the injector.
    pub(crate) fn push_job(&self, job: Job) {
        let stealing = self.stealing();
        let priority = job.priority as usize;
        let token = stealing.arena.alloc(job);
        if let Some(index) = self.worker_index() {
            let deque = &stealing.deques[index][priority];
            let was_empty = deque.len_hint() == 0;
            match deque.push(token) {
                Ok(()) => {
                    if was_empty {
                        self.wake_one();
                    }
                    return;
                }
                Err(token) => return self.inject(&[(token, priority)]),
            }
        }
        self.inject(&[(token, priority)]);
    }

    /// Queues `count` jobs from `make`. From a worker each goes to its deque (the overflow to
    /// the injector), waking one parked worker if the first push found the deque empty; the
    /// workers that take them wake the rest. From any other thread they go to the injector
    /// under one lock, waking at most one parked worker a job (KERN-36).
    pub(crate) fn push_batch(&self, count: usize, make: &mut dyn FnMut(usize) -> Job) {
        let stealing = self.stealing();
        if let Some(index) = self.worker_index() {
            let mut woke = false;
            for i in 0..count {
                let job = make(i);
                let priority = job.priority as usize;
                let token = stealing.arena.alloc(job);
                let deque = &stealing.deques[index][priority];
                let was_empty = deque.len_hint() == 0;
                match deque.push(token) {
                    Ok(()) => {
                        if was_empty && !woke {
                            woke = true;
                            self.wake_one();
                        }
                    }
                    Err(token) => self.inject(&[(token, priority)]),
                }
            }
            return;
        }
        let mut injector = lock(&stealing.injector);
        for i in 0..count {
            let job = make(i);
            let priority = job.priority as usize;
            injector.lanes[priority].push_back(stealing.arena.alloc(job));
        }
        stealing.injector_len.fetch_add(count, Ordering::SeqCst);
        stealing.injected.fetch_add(count as u64, Ordering::Relaxed);
        drop(injector);
        fence(Ordering::SeqCst);
        let idle = stealing.idle.load(Ordering::SeqCst).min(count);
        if idle > 0 {
            let _queue = lock(&self.queue);
            for _ in 0..idle {
                self.work.notify_one();
            }
        }
    }

    /// Puts tokens in the injector, waking one parked worker if it was empty.
    fn inject(&self, tokens: &[(Token, usize)]) {
        let stealing = self.stealing();
        let was_empty = {
            let mut injector = lock(&stealing.injector);
            for &(token, priority) in tokens {
                injector.lanes[priority].push_back(token);
            }
            stealing
                .injector_len
                .fetch_add(tokens.len(), Ordering::SeqCst)
                == 0
        };
        stealing
            .injected
            .fetch_add(tokens.len() as u64, Ordering::Relaxed);
        if was_empty {
            self.wake_one();
        }
    }

    /// Where this thread starts its steal order among `n` workers.
    fn steal_start(&self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let drawn = STEAL_ORDER.with_borrow_mut(|rng| {
            rng.as_mut()
                .map(|rng| rng.range_u32(0..u32::try_from(n).unwrap_or(u32::MAX)) as usize)
        });
        drawn.unwrap_or_else(|| {
            self.stealing()
                .outside_start
                .fetch_add(1, Ordering::Relaxed)
                % n
        })
    }

    /// The sweep: for each priority, most urgent first, this thread's own deque, then the other
    /// workers' deques from a drawn start, then the injector's lane. Returns the first token
    /// taken and whether more work was in sight where it was found.
    fn sweep(&self) -> Option<(Token, bool)> {
        let stealing = self.stealing();
        let me = self.worker_index();
        let n = stealing.deques.len();
        let start = self.steal_start(n);
        for priority in 0..PRIORITIES {
            if let Some(index) = me {
                let own = &stealing.deques[index][priority];
                if let Some(token) = own.pop() {
                    return Some((token, own.len_hint() > 0));
                }
            }
            for k in 0..n {
                let victim = (start + k) % n;
                if Some(victim) == me {
                    continue;
                }
                let deque = &stealing.deques[victim][priority];
                loop {
                    match deque.steal() {
                        Steal::Taken(token) => {
                            stealing.stolen.fetch_add(1, Ordering::Relaxed);
                            return Some((token, deque.len_hint() > 0));
                        }
                        Steal::Retry => continue,
                        Steal::Empty => break,
                    }
                }
            }
            if stealing.injector_len.load(Ordering::SeqCst) > 0 {
                let mut injector = lock(&stealing.injector);
                if let Some(token) = injector.lanes[priority].pop_front() {
                    let left = stealing.injector_len.fetch_sub(1, Ordering::SeqCst) - 1;
                    return Some((token, left > 0));
                }
            }
        }
        None
    }

    /// Runs one job the sweep finds. Returns whether it ran one.
    pub(crate) fn run_stolen(&self) -> bool {
        let Some((token, more)) = self.sweep() else {
            return false;
        };
        let stealing = self.stealing();
        // Every token sits in one place and one sweep takes it, so the claim wins; a stale
        // token would claim nothing and run nothing.
        let Some(job) = stealing.arena.claim(token) else {
            return false;
        };
        stealing.arena.release(token);
        // Work is left where this was found and a worker is parked: wake it to take the next.
        if more {
            self.wake_one();
        }
        job.run(self);
        true
    }
}

/// The loop of worker `index` of a `Normal` pool: run what the sweep finds, and park when it
/// finds nothing. It ends once the pool is shut down and no work is left anywhere.
pub(crate) fn worker_loop(shared: &Shared, index: usize) {
    WORKER.set((shared.key(), index));
    STEAL_ORDER.set(Some(Rng::stream(
        index as u64,
        StreamId::from_name("euc.kernel.steal_order"),
    )));
    let stealing = shared.stealing();
    loop {
        if shared.run_stolen() {
            continue;
        }
        let mut queue = lock(&shared.queue);
        stealing.idle.fetch_add(1, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        if stealing.has_work() {
            stealing.idle.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        if queue.shutdown {
            stealing.idle.fetch_sub(1, Ordering::SeqCst);
            break;
        }
        // A panic in either hook must not end the worker: queued jobs need it.
        let hooks = shared.profiler.get();
        if let Some(hooks) = &hooks {
            hook(|| hooks.park());
        }
        queue = shared
            .work
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner);
        stealing.idle.fetch_sub(1, Ordering::SeqCst);
        drop(queue);
        if let Some(hooks) = hooks {
            hook(move || hooks.unpark());
        }
    }
    WORKER.set((0, 0));
    STEAL_ORDER.set(None);
}
