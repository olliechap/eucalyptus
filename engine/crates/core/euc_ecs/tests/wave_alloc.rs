//! A warm schedule run allocates nothing (ECS-35).
//!
//! A parallel wave's kernel jobs allocate nothing (KERN-34): each system of a wave is one kernel
//! job held inline in the queue (`Scope::spawn_inline`), so on a reserved pool a warm wave makes
//! exactly the allocations the same wave makes with no pool.
//!
//! ECS-33 cached the plan, reused the run's lists, spawned each system as it was prepared and
//! made iteration borrow the claim, which left `2 + 3·n` a parallel wave of `n` systems and `5·n`
//! one system at a time: the pool's table and column lists, and per system its prepared call's
//! box and its claim's two lists. ECS-35 removes those: the pool's lists live in the world, each
//! query's claim lists in its own state, each system's prepared run in lists it owns (all reused
//! through an in-place `collect` of an empty `Vec`), and the job holds the system and its
//! prepared slot, with no box. So a warm run makes 0, in every pool mode and in both executors.
//!
//! The waves run on job workers, so the test reads the process-wide count, and it runs alone in
//! its binary (`harness = false`).

use std::sync::Arc;

use euc_ecs::{
    Commands, Component, Entity, ExecutorMode, Local, Query, Res, ResMut, Resource, ScheduleLabel,
    SystemSet, With, World, WorldDesc,
};
use euc_kernel::{JobMode, JobSystem, Reservation};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

macro_rules! wave_system {
    ($c:ident, $f:ident) => {
        #[derive(Clone, Copy)]
        struct $c(u32);
        impl Component for $c {}
        fn $f(mut q: Query<&mut $c>) {
            for v in q.iter_mut() {
                v.0 = v.0.wrapping_add(1);
            }
        }
    };
}

wave_system!(C0, s0);
wave_system!(C1, s1);
wave_system!(C2, s2);
wave_system!(C3, s3);
wave_system!(C4, s4);
wave_system!(C5, s5);
wave_system!(C6, s6);
wave_system!(C7, s7);

/// Stored sparse, and written by [`sparse_writer`].
#[derive(Clone, Copy)]
struct Mark(u32);
impl Component for Mark {}

struct Total(u64);
impl Resource for Total {}

struct Step(u32);
impl Resource for Step {}

/// Writes a sparse component across many rows (its slot list is the query's own, ECS-35), and
/// takes a resource, a `Local` and `Commands` it does not use.
fn sparse_writer(
    mut marks: Query<(Entity, &mut Mark)>,
    step: Res<Step>,
    mut seen: Local<u64>,
    _commands: Commands,
) {
    for (_, mark) in marks.iter_mut() {
        mark.0 = mark.0.wrapping_add(step.0);
        *seen += 1;
    }
}

/// Reads two table components with a filter and writes a resource; it shares a wave with
/// [`sparse_writer`].
fn table_reader(rows: Query<(&C0, Option<&C1>), With<C2>>, mut total: ResMut<Total>) {
    for (c0, c1) in rows.iter() {
        total.0 += u64::from(c0.0) + u64::from(c1.map_or(0, |c| c.0));
    }
}

/// A world whose wave is [`sparse_writer`] and [`table_reader`], over two archetypes.
fn mixed_world(mode: ExecutorMode, pool: Option<(usize, JobMode)>) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_component::<Mark>("wave_alloc::Mark", true);
    for i in 0..200u32 {
        let e = world.spawn();
        world.insert(e, C0(i)).unwrap();
        world.insert(e, C2(i)).unwrap();
        if i % 2 == 0 {
            world.insert(e, C1(i)).unwrap();
        }
        if i % 3 == 0 {
            world.insert(e, Mark(i)).unwrap();
        }
    }
    world.insert_resource(Total(0));
    world.insert_resource(Step(1));
    world.add_fn_system(sparse_writer).unwrap();
    world.add_fn_system(table_reader).unwrap();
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

/// Allocations of each of 20 warm runs of [`mixed_world`].
fn mixed_per_run(mode: ExecutorMode, pool: Option<(usize, JobMode)>) -> Vec<u64> {
    let mut world = mixed_world(mode, pool);
    for _ in 0..5 {
        world.run_schedule();
    }
    if mode == ExecutorMode::Parallel {
        assert_eq!(world.last_plan().len(), 1, "both systems share one wave");
    }
    (0..20)
        .map(|_| {
            let before = GLOBAL.report().allocations;
            world.run_schedule();
            GLOBAL.report().allocations - before
        })
        .collect()
}

/// A world whose one wave runs the first `n` of eight systems, each over its own component, on
/// a reserved pool of `workers` in `mode`, or with no pool.
fn world(
    n: usize,
    mode: ExecutorMode,
    pool: Option<(usize, JobMode)>,
) -> (World, Option<Arc<JobSystem>>) {
    let mut world = World::new(WorldDesc::default());
    for _ in 0..64 {
        let e = world.spawn();
        world.insert(e, C0(0)).unwrap();
        world.insert(e, C1(0)).unwrap();
        world.insert(e, C2(0)).unwrap();
        world.insert(e, C3(0)).unwrap();
        world.insert(e, C4(0)).unwrap();
        world.insert(e, C5(0)).unwrap();
        world.insert(e, C6(0)).unwrap();
        world.insert(e, C7(0)).unwrap();
    }
    let adders: [fn(&mut World); 8] = [
        |w| w.add_fn_system(s0).unwrap(),
        |w| w.add_fn_system(s1).unwrap(),
        |w| w.add_fn_system(s2).unwrap(),
        |w| w.add_fn_system(s3).unwrap(),
        |w| w.add_fn_system(s4).unwrap(),
        |w| w.add_fn_system(s5).unwrap(),
        |w| w.add_fn_system(s6).unwrap(),
        |w| w.add_fn_system(s7).unwrap(),
    ];
    for add in &adders[..n] {
        add(&mut world);
    }
    world.set_executor(mode);
    let jobs = pool.map(|(workers, mode)| {
        let jobs = Arc::new(JobSystem::with_mode(workers, mode));
        jobs.reserve(Reservation {
            queue_depth: 16,
            scope_states: 2,
        });
        world.set_job_system(Arc::clone(&jobs));
        jobs
    });
    (world, jobs)
}

/// Allocations of one warm `run_schedule`, the same in each of 20 counted runs, and the pool's
/// boxed spawns.
fn per_run(n: usize, mode: ExecutorMode, pool: Option<(usize, JobMode)>) -> (u64, u64) {
    let (mut world, jobs) = world(n, mode, pool);
    for _ in 0..5 {
        world.run_schedule();
    }
    if mode == ExecutorMode::Parallel {
        assert_eq!(world.last_plan().len(), 1, "{n} systems share one wave");
        assert_eq!(world.last_plan()[0].len(), n);
    } else {
        assert_eq!(world.last_plan().len(), n, "one system a wave");
    }
    let mut counts = Vec::new();
    for _ in 0..20 {
        let before = GLOBAL.report().allocations;
        world.run_schedule();
        counts.push(GLOBAL.report().allocations - before);
    }
    let first = counts[0];
    assert!(
        counts.iter().all(|c| *c == first),
        "{n} systems, {pool:?}: warm runs allocate the same: {counts:?}"
    );
    (first, jobs.map_or(0, |jobs| jobs.stats().boxed_spawns))
}

/// Allocations of each of 20 warm `run_set` runs over half of eight systems (ECS-12b).
fn run_set_per_run(mode: ExecutorMode, pool: Option<(usize, JobMode)>) -> Vec<u64> {
    const HALF: SystemSet = SystemSet::new("half");
    let (mut world, _jobs) = world(8, mode, pool);
    world.run_schedule();
    let names: Vec<&'static str> = world.last_plan().iter().flatten().copied().collect();
    for name in names.iter().step_by(2) {
        world.add_to_set(ScheduleLabel::Tick, name, HALF);
    }
    for _ in 0..5 {
        world.run_set(ScheduleLabel::Tick, HALF);
    }
    let ran: usize = world.last_plan().iter().map(Vec::len).sum();
    assert_eq!(ran, 4, "{mode:?}: the set's four members");
    (0..20)
        .map(|_| {
            let before = GLOBAL.report().allocations;
            world.run_set(ScheduleLabel::Tick, HALF);
            GLOBAL.report().allocations - before
        })
        .collect()
}

fn main() {
    println!("running 2 tests (harness = false)");
    let pools = [
        ("0 workers", 0, JobMode::Normal),
        ("3 workers", 3, JobMode::Normal),
        (
            "deterministic, 3 workers",
            3,
            JobMode::Deterministic {
                single_thread: false,
            },
        ),
        // The #932 review (C1): the two modes that run every job on the calling thread.
        (
            "deterministic, single thread",
            0,
            JobMode::Deterministic {
                single_thread: true,
            },
        ),
        ("shuffle", 0, JobMode::Shuffle { seed: 7 }),
    ];
    let mut report = Vec::new();
    for n in [2, 4, 8] {
        let (alone, _) = per_run(n, ExecutorMode::Parallel, None);
        report.push((n, "no pool", alone));
        assert_eq!(alone, 0, "{n} systems, no pool");
        for (name, workers, mode) in pools {
            let (on_jobs, boxed) = per_run(n, ExecutorMode::Parallel, Some((workers, mode)));
            report.push((n, name, on_jobs));
            assert_eq!(boxed, 0, "{n} systems, {name}: a wave's job went in a box");
            assert_eq!(on_jobs, 0, "{n} systems, {name}");
        }
        let (one_by_one, _) = per_run(n, ExecutorMode::Deterministic, None);
        report.push((n, "Deterministic executor", one_by_one));
        assert_eq!(one_by_one, 0, "{n} systems, Deterministic executor");
    }
    // Sparse writes, resources, a filter, `Local` and `Commands`: still 0 on every run, on
    // whichever thread each system lands.
    let mut cases = vec![
        ("mixed, no pool", ExecutorMode::Parallel, None),
        (
            "mixed, Deterministic executor",
            ExecutorMode::Deterministic,
            None,
        ),
    ];
    for (name, workers, mode) in pools {
        cases.push((name, ExecutorMode::Parallel, Some((workers, mode))));
    }
    for (name, mode, pool) in cases {
        let counts = mixed_per_run(mode, pool);
        assert!(
            counts.iter().all(|c| *c == 0),
            "{name}: a warm run allocated: {counts:?}"
        );
    }
    println!("wave_alloc: allocations a warm run (systems, pool, count): {report:?}");
    println!("test a_warm_run_allocates_nothing ... ok");
    let mut set_cases = vec![
        ("run_set, no pool", ExecutorMode::Parallel, None),
        (
            "run_set, Deterministic executor",
            ExecutorMode::Deterministic,
            None,
        ),
    ];
    for (name, workers, mode) in pools {
        set_cases.push((name, ExecutorMode::Parallel, Some((workers, mode))));
    }
    for (name, mode, pool) in set_cases {
        let counts = run_set_per_run(mode, pool);
        assert!(
            counts.iter().all(|c| *c == 0),
            "{name}: a warm run_set allocated: {counts:?}"
        );
    }
    println!("test run_set_allocates_nothing_warm ... ok");
}
