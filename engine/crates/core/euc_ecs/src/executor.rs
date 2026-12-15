//! The ready-queue executor (ECS-12d).
//!
//! In [`crate::ExecutorMode::Parallel`] the plan cuts its order into segments at every system
//! that takes the whole world. Within a segment each function system waits only for the
//! systems it must follow: its ordering predecessors and the earlier systems in the order whose
//! access conflicts with its own (ECS-32's rule, as edges). A system starts as soon as the last
//! of those has finished, not when a whole wave has.
//!
//! The planner's edges, not timing, decide what may overlap. Change ticks are fixed in schedule
//! order before a segment starts, and the sync point applies in schedule order, so the world a
//! run leaves is the world Deterministic mode leaves, whatever order the jobs finish in.
//!
//! A segment's run keeps one state behind a [`Mutex`]: each system's slot (its body and its
//! prepared run), how many predecessors each still waits for, and a queue of systems ready to
//! spawn. A job takes its slot out under the lock, runs the system unlocked, and under the lock
//! gives its claim back (ECS-12c), puts its slot back, and claims the parameters of each
//! successor that reaches zero, in schedule order, queueing it. Queued systems are spawned with
//! no lock held, by one thread at a time (`draining`), so a pool that runs a job inline on the
//! spawning thread neither deadlocks on the lock nor recurses once a system.

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard, PoisonError};

use euc_kernel::{JobDesc, JobSystem, Scope};
use euc_memory::MemTag;

use crate::system::{Pool, PoolParts, Prepared};
use crate::{named_panic, query, WaveSlot, World};

/// One step of a parallel plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// A system that takes the whole world (or a function system alone between two such),
    /// run on the calling thread.
    Alone(usize),
    /// A run of function systems: an index into [`ReadyPlan::segments`].
    Segment(usize),
}

/// A segment's systems and edges, built at plan time.
#[derive(Default)]
pub(crate) struct Segment {
    /// Global system indices, in schedule order.
    pub(crate) systems: Vec<usize>,
    /// Per system, how many systems in the segment it waits for.
    pub(crate) waiting: Vec<u32>,
    /// Per system, where its successors start in `succs`; one more entry closes the last.
    succ_at: Vec<u32>,
    /// Successors by local index, each system's in schedule order.
    succs: Vec<u32>,
}

impl Segment {
    fn successors(&self, local: usize) -> &[u32] {
        &self.succs[self.succ_at[local] as usize..self.succ_at[local + 1] as usize]
    }
}

/// A parallel plan's steps and segments. Empty for Deterministic mode.
#[derive(Default)]
pub(crate) struct ReadyPlan {
    pub(crate) steps: Vec<Step>,
    pub(crate) segments: Vec<Segment>,
}

/// The planner's view of the schedule that [`ReadyPlan::build`] needs.
pub(crate) trait Edges {
    /// Whether system `index` is a function system with declared access.
    fn function_system(&self, index: usize) -> bool;
    /// Whether systems `a` and `b` conflict (either order).
    fn conflict(&self, a: usize, b: usize) -> bool;
    /// The graph's node count.
    fn nodes(&self) -> usize;
    /// The graph node of system `index`.
    fn node_of(&self, index: usize) -> Option<usize>;
    /// The direct predecessors of `node`.
    fn preds(&self, node: usize) -> &[usize];
    /// The system a node is, if it is one in the run's order (a run-set member).
    fn member(&self, node: usize) -> Option<usize>;
}

impl ReadyPlan {
    /// Cuts `order` (a topological order) into steps and gives each segment its edges.
    pub(crate) fn build(edges: &impl Edges, order: &[usize]) -> ReadyPlan {
        let mut plan = ReadyPlan::default();
        let mut run: Vec<usize> = Vec::new();
        // Where each system sits in its segment, while that segment is built.
        let mut local_of: Vec<Option<usize>> = Vec::new();
        let mut close = |run: &mut Vec<usize>, plan: &mut ReadyPlan| match run.len() {
            0 => {}
            1 => {
                plan.steps.push(Step::Alone(run[0]));
                run.clear();
            }
            _ => {
                let segment = Self::segment(edges, std::mem::take(run), &mut local_of);
                plan.steps.push(Step::Segment(plan.segments.len()));
                plan.segments.push(segment);
            }
        };
        for &index in order {
            if edges.function_system(index) {
                run.push(index);
            } else {
                close(&mut run, &mut plan);
                plan.steps.push(Step::Alone(index));
            }
        }
        close(&mut run, &mut plan);
        plan
    }

    fn segment(
        edges: &impl Edges,
        systems: Vec<usize>,
        local_of: &mut Vec<Option<usize>>,
    ) -> Segment {
        let n = systems.len();
        let max_index = systems.iter().copied().max().unwrap_or(0);
        local_of.clear();
        local_of.resize(max_index + 1, None);
        for (local, &index) in systems.iter().enumerate() {
            local_of[index] = Some(local);
        }
        let words = n.div_ceil(64);
        // Per system, every system in the segment it already follows through the edges so far,
        // so an edge another path implies is left out.
        let mut ancestors = vec![0u64; n * words];
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut seen = vec![usize::MAX; edges.nodes()];
        let mut stack = Vec::new();
        let mut direct = Vec::new();
        for local in 0..n {
            // Ordering predecessors in this segment: through set nodes and systems left out
            // of the run, down to the systems that are in it. A system in an earlier step has
            // finished already.
            direct.clear();
            if let Some(node) = edges.node_of(systems[local]) {
                stack.extend_from_slice(edges.preds(node));
                while let Some(node) = stack.pop() {
                    if seen[node] == local {
                        continue;
                    }
                    seen[node] = local;
                    match edges.member(node) {
                        Some(index) if local_of.get(index).copied().flatten().is_some() => {
                            direct.push(local_of[index].expect("checked"));
                        }
                        // A system in an earlier step: finished before this segment starts.
                        Some(_) => {}
                        None => stack.extend_from_slice(edges.preds(node)),
                    }
                }
            }
            direct.sort_unstable();
            direct.dedup();
            // Latest first, so an edge an earlier one implies is skipped.
            let candidates = direct.iter().rev().copied().collect::<Vec<_>>();
            let conflicts = (0..local)
                .rev()
                .filter(|&earlier| edges.conflict(systems[earlier], systems[local]));
            for earlier in candidates.into_iter().chain(conflicts) {
                let (row, from) = (local * words, earlier * words);
                if ancestors[row + earlier / 64] & (1 << (earlier % 64)) != 0 {
                    continue;
                }
                preds[local].push(earlier);
                ancestors[row + earlier / 64] |= 1 << (earlier % 64);
                for word in 0..words {
                    let inherited = ancestors[from + word];
                    ancestors[row + word] |= inherited;
                }
            }
        }
        let mut succ_count = vec![0u32; n];
        for list in &preds {
            for &earlier in list {
                succ_count[earlier] += 1;
            }
        }
        let mut succ_at = Vec::with_capacity(n + 1);
        let mut at = 0u32;
        for count in &succ_count {
            succ_at.push(at);
            at += count;
        }
        succ_at.push(at);
        let mut succs = vec![0u32; at as usize];
        let mut fill: Vec<u32> = succ_at[..n].to_vec();
        // In schedule order: `local` rises, so each list ends up ascending.
        for (local, list) in preds.iter().enumerate() {
            for &earlier in list {
                succs[fill[earlier] as usize] = local as u32;
                fill[earlier] += 1;
            }
        }
        Segment {
            systems,
            waiting: preds.iter().map(|list| list.len() as u32).collect(),
            succ_at,
            succs,
        }
    }
}

/// A segment run's shared state; every field is read and written under the lock.
struct State<'s, 'p, 'w> {
    parts: &'p PoolParts<'w>,
    slots: &'s mut [WaveSlot],
    prepared: &'s mut [Option<Prepared<'p, 'w>>],
    waiting: &'s mut [u32],
    /// Systems claimed and ready to spawn, in the order they became ready; `head` is the next.
    queue: &'s mut Vec<u32>,
    head: usize,
    /// A thread is spawning the queue.
    draining: bool,
    /// A system panicked: nothing more starts.
    stopped: bool,
}

impl State<'_, '_, '_> {
    /// Claims system `local`'s parameters and queues it.
    fn ready(&mut self, local: usize) {
        let slot = &mut self.slots[local];
        let body = slot
            .body
            .as_mut()
            .expect("a slot's body is in place until it runs");
        let mut pool = Pool::new(self.parts);
        self.prepared[local] = Some(
            body.prepare(&mut pool, slot.tick)
                .expect("a segment holds only function systems"),
        );
        self.queue.push(local as u32);
    }
}

struct Ready<'s, 'p, 'w> {
    state: Mutex<State<'s, 'p, 'w>>,
    segment: &'s Segment,
}

impl<'s, 'p, 'w> Ready<'s, 'p, 'w> {
    fn lock(&self) -> MutexGuard<'_, State<'s, 'p, 'w>> {
        // A panic under the lock (a claim the planner should have ruled out) leaves the state
        // whole: each step that can panic runs before the fields it would leave half-done.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs `segment`'s systems, whose slots are in `slots` with their bodies updated, on `jobs`,
/// or on this thread in schedule order with none. A slot's `done` says its run returned.
pub(crate) fn run_segment(
    world: &mut World,
    segment: &Segment,
    slots: &mut [WaveSlot],
    waiting: &mut Vec<u32>,
    queue: &mut Vec<u32>,
    jobs: Option<&JobSystem>,
) {
    let mut parts = PoolParts::new(world);
    let mut prepared: Vec<Option<Prepared<'_, '_>>> = query::recycle(parts.prepared_slots());
    prepared.resize_with(slots.len(), || None);
    {
        let outcome = catch_unwind(AssertUnwindSafe(|| match jobs {
            Some(jobs) => run_on(jobs, &parts, segment, slots, &mut prepared, waiting, queue),
            None => {
                let mut pool = Pool::new(&parts);
                for (slot, place) in slots.iter_mut().zip(prepared.iter_mut()) {
                    let body = slot.body.as_mut().expect("in place");
                    let run = body
                        .prepare(&mut pool, slot.tick)
                        .expect("a segment holds only function systems");
                    let start = euc_kernel::Stopwatch::start();
                    let mut run = named_panic(slot.name, || body.run_prepared(run));
                    slot.nanos = start.elapsed().as_nanos();
                    slot.done = true;
                    pool.give_back(&mut run);
                    body.close(run);
                    *place = None;
                }
            }
        }));
        // A system claimed and never started (a run before it panicked) gives its claim back
        // and its lists to its system.
        let mut pool = Pool::new(&parts);
        for (slot, place) in slots.iter_mut().zip(prepared.iter_mut()) {
            if let Some(mut run) = place.take() {
                pool.give_back(&mut run);
                if let Some(body) = slot.body.as_mut() {
                    body.close(run);
                }
            }
        }
        if let Err(payload) = outcome {
            let back = query::recycle(prepared);
            parts.keep_prepared_slots(back);
            resume_unwind(payload);
        }
    }
    let back = query::recycle(prepared);
    parts.keep_prepared_slots(back);
}

fn run_on<'p, 'w>(
    jobs: &JobSystem,
    parts: &'p PoolParts<'w>,
    segment: &Segment,
    slots: &mut [WaveSlot],
    prepared: &mut [Option<Prepared<'p, 'w>>],
    waiting: &mut Vec<u32>,
    queue: &mut Vec<u32>,
) {
    waiting.clear();
    waiting.extend_from_slice(&segment.waiting);
    queue.clear();
    queue.reserve(segment.systems.len());
    let ready = Ready {
        state: Mutex::new(State {
            parts,
            slots,
            prepared,
            waiting,
            queue,
            head: 0,
            draining: true,
            stopped: false,
        }),
        segment,
    };
    jobs.scope(|scope| {
        {
            let mut state = ready.lock();
            for local in 0..segment.systems.len() {
                if state.waiting[local] == 0 {
                    state.ready(local);
                }
            }
        }
        drain(scope, &ready);
    });
}

/// Spawns what the queue holds, then gives up draining once it is empty. Only the thread that
/// set `draining` calls it.
fn drain<'scope, 'env, 's, 'p, 'w>(
    scope: &'scope Scope<'scope, 'env>,
    ready: &'scope Ready<'s, 'p, 'w>,
) {
    loop {
        let next = {
            let mut state = ready.lock();
            if state.stopped || state.head == state.queue.len() {
                state.draining = false;
                None
            } else {
                let local = state.queue[state.head] as usize;
                state.head += 1;
                let slot = &state.slots[local];
                Some((local, slot.name, slot.priority))
            }
        };
        let Some((local, name, priority)) = next else {
            return;
        };
        let desc = JobDesc {
            name,
            priority,
            tag: MemTag::Ecs,
        };
        // Never boxed: the capture is two references and an index, checked against the
        // kernel's inline job slot at compile time (KERN-34).
        scope.spawn_inline(desc, move || run_one(scope, ready, local));
    }
}

/// One system's job: run it unlocked, then release its successors.
fn run_one<'scope, 'env, 's, 'p, 'w>(
    scope: &'scope Scope<'scope, 'env>,
    ready: &'scope Ready<'s, 'p, 'w>,
    local: usize,
) {
    let (mut body, run, name) = {
        let mut state = ready.lock();
        let state = &mut *state;
        let slot = &mut state.slots[local];
        (
            slot.body.take().expect("a ready slot's body is in place"),
            state.prepared[local]
                .take()
                .expect("claimed before it was queued"),
            slot.name,
        )
    };
    let start = euc_kernel::Stopwatch::start();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        named_panic(name, || body.run_prepared(run))
    }));
    let nanos = start.elapsed().as_nanos();
    let drain_now = {
        let mut guard = ready.lock();
        let state = &mut *guard;
        let ran = match outcome {
            Ok(mut run) => {
                Pool::new(state.parts).give_back(&mut run);
                body.close(run);
                None
            }
            Err(payload) => {
                state.stopped = true;
                Some(payload)
            }
        };
        let slot = &mut state.slots[local];
        // Back in place whatever happened, so the world gets every body back (ECS-26).
        slot.body = Some(body);
        slot.nanos = nanos;
        match ran {
            Some(payload) => Err(payload),
            None => {
                slot.done = true;
                if !state.stopped {
                    for &next in ready.segment.successors(local) {
                        let next = next as usize;
                        state.waiting[next] -= 1;
                        if state.waiting[next] == 0 {
                            state.ready(next);
                        }
                    }
                }
                let start = !state.draining && !state.stopped && state.head < state.queue.len();
                if start {
                    state.draining = true;
                }
                Ok(start)
            }
        }
    };
    // The lock is released: the kernel resumes the panic in the scope's caller once the
    // running jobs finish.
    let drain_now = drain_now.unwrap_or_else(|payload| resume_unwind(payload));
    if drain_now {
        drain(scope, ready);
    }
}
