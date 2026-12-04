//! A function system's `Query` iterates with no allocation (ECS-33, invariant 5): `iter`,
//! `iter_mut`, `get` and `get_mut`, over table and sparse components and a join of both, in a
//! parallel wave on a job pool, in a wave with no pool, and one system at a time (the
//! Deterministic executor). Each system counts only its own iteration, on its own thread, so the
//! run's claim (ECS-35's share, pinned in `wave_alloc.rs`) is not in the count.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use euc_ecs::{Component, Entity, ExecutorMode, Query, Res, Resource, World, WorldDesc};
use euc_kernel::{JobMode, JobSystem, Reservation};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Allocations made inside the systems' iterations, and the rows they saw.
static MADE: AtomicU64 = AtomicU64::new(0);
static ROWS: AtomicU64 = AtomicU64::new(0);
/// Iterations that allocated on a thread where an earlier iteration had already allocated.
static AGAIN: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// How many of this thread's iterations allocated.
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

#[derive(Clone, Copy)]
struct Hp(i32);
impl Component for Hp {}

/// Stored sparse.
#[derive(Clone, Copy)]
struct Shield(i32);
impl Component for Shield {}

#[derive(Clone, Copy)]
struct Speed(i32);
impl Component for Speed {}

struct Targets(Vec<Entity>);
impl Resource for Targets {}

/// Runs `iterate` on this thread, adding what it allocated and the rows it saw.
fn count(iterate: impl FnOnce() -> u64) {
    let (rows, made) = GLOBAL.measure(iterate);
    MADE.fetch_add(made, Ordering::Relaxed);
    ROWS.fetch_add(rows, Ordering::Relaxed);
    if made > 0 {
        let before = ALLOCATED.with(|n| n.replace(n.get() + 1));
        if before > 0 {
            AGAIN.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Writes table and sparse components: `iter_mut` over each and the join, and `get_mut`.
fn writer(mut hp: Query<&mut Hp>, mut shield: Query<&mut Shield>, targets: Res<Targets>) {
    count(|| {
        let mut rows = 0;
        for h in hp.iter_mut() {
            h.0 = h.0.wrapping_add(1);
            rows += 1;
        }
        for s in shield.iter_mut() {
            s.0 = s.0.wrapping_add(1);
            rows += 1;
        }
        for target in &targets.0 {
            if let Some(h) = hp.get_mut(*target) {
                h.0 = h.0.wrapping_sub(1);
                rows += 1;
            }
            if let Some(s) = shield.get_mut(*target) {
                s.0 = s.0.wrapping_sub(1);
                rows += 1;
            }
        }
        rows
    });
}

/// Reads: `iter` over a table component and `get`. It shares a wave with [`writer`].
fn reader(speed: Query<&Speed>, targets: Res<Targets>) {
    count(|| {
        let mut rows = 0;
        for s in speed.iter() {
            rows += u64::from(s.0 >= 0);
        }
        for target in &targets.0 {
            rows += u64::from(speed.get(*target).is_some());
        }
        rows
    });
}

/// A join of a table and a sparse component, writing the table side. It reads what [`writer`]
/// writes, so the two run in waves of one, through the one-system path.
fn joiner(mut q: Query<(&mut Speed, &Shield)>) {
    count(|| {
        let mut rows = 0;
        for (speed, shield) in q.iter_mut() {
            speed.0 = speed.0.wrapping_add(shield.0 & 1);
            rows += 1;
        }
        rows
    });
}

fn world(mode: ExecutorMode, pool: Option<(usize, JobMode)>, joined: bool) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_component::<Hp>("param_iter::Hp", false);
    world.register_component::<Shield>("param_iter::Shield", true);
    world.register_component::<Speed>("param_iter::Speed", false);
    let mut targets = Vec::new();
    for i in 0..300 {
        let e = world.spawn();
        world.insert(e, Hp(i)).unwrap();
        world.insert(e, Speed(i)).unwrap();
        if i % 3 == 0 {
            world.insert(e, Shield(i)).unwrap();
        }
        if i % 7 == 0 {
            targets.push(e);
        }
    }
    world.insert_resource(Targets(targets));
    world.add_fn_system(writer).unwrap();
    if joined {
        world.add_fn_system(joiner).unwrap();
    } else {
        world.add_fn_system(reader).unwrap();
    }
    world.set_executor(mode);
    if let Some((workers, job_mode)) = pool {
        let jobs = Arc::new(JobSystem::with_mode(workers, job_mode));
        jobs.reserve(Reservation {
            queue_depth: 16,
            scope_states: 2,
        });
        world.set_job_system(jobs);
    }
    world
}

#[test]
fn a_systems_query_iterates_with_no_allocation() {
    let cases = [
        (
            "parallel, 3 workers",
            ExecutorMode::Parallel,
            Some((3, JobMode::Normal)),
        ),
        ("parallel, no pool", ExecutorMode::Parallel, None),
        ("deterministic executor", ExecutorMode::Deterministic, None),
    ];
    for (name, mode, pool) in cases {
        for joined in [false, true] {
            let mut world = world(mode, pool, joined);
            for _ in 0..5 {
                world.run_schedule();
            }
            if mode == ExecutorMode::Parallel && !joined {
                assert_eq!(
                    world.last_plan().len(),
                    1,
                    "{name}: both systems in one wave"
                );
            }
            // A sparse `&mut T` iteration takes its slot list from a per-thread pool (ECS-25),
            // which fills once per thread. On a job pool a system lands on whichever thread is
            // free, so a worker may run it for the first time in any window and fill its pool
            // then. What is pinned is that no thread's iteration allocates twice: a fill is
            // once per thread, and an allocation every few dozen runs fails. With no pool
            // everything runs on this thread, which the warm-up filled, so every window must be
            // clean.
            let mut made = Vec::new();
            for _ in 0..10 {
                MADE.store(0, Ordering::Relaxed);
                ROWS.store(0, Ordering::Relaxed);
                for _ in 0..20 {
                    world.run_schedule();
                }
                assert!(
                    ROWS.load(Ordering::Relaxed) > 0,
                    "{name}: the queries saw rows"
                );
                made.push(MADE.load(Ordering::Relaxed));
            }
            assert_eq!(
                AGAIN.load(Ordering::Relaxed),
                0,
                "{name}, joined {joined}: a thread's iteration allocated after its first fill, \
                 by window: {made:?}"
            );
            if pool.is_none() {
                assert!(
                    made.iter().all(|n| *n == 0),
                    "{name}, joined {joined}: a query's iteration allocated, by window: {made:?}"
                );
            }
        }
    }
}
