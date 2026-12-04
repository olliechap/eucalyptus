//! A warm schedule run's allocations are pinned exactly (ECS-33).
//!
//! A parallel wave's kernel jobs allocate nothing (KERN-34): each system of a wave is one kernel
//! job held inline in the queue (`Scope::spawn_inline`), so on a reserved pool a warm wave makes
//! exactly the allocations the same wave makes with no pool.
//!
//! What is left is the ECS's own per-run share, and ECS-33 pins it at `F + P·n` for `n` systems:
//! the plan is cached, the run's lists are reused, the calls are spawned as they are prepared
//! and iteration borrows the claim, so all that remains is the wave's pool (`F`: its table and
//! column lists) and, per system, its prepared call's box and its claim's two lists (`P`).
//! ECS-35 brings both to 0; when it lands these constants become 0.
//!
//! The waves run on job workers, so the test reads the process-wide count, and it runs alone in
//! its binary (`harness = false`).

use std::sync::Arc;

use euc_ecs::{Component, ExecutorMode, Query, World, WorldDesc};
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

/// A parallel wave's pool: its table list and its column list.
const WAVE_FIXED: u64 = 2;
/// Per system in a wave: its prepared call's box and its claim's archetype and column lists.
const WAVE_PER_SYSTEM: u64 = 3;
/// Per system run one at a time (the Deterministic executor): its own pool's two lists, its
/// call's box and its claim's two lists.
const ALONE_PER_SYSTEM: u64 = 5;

fn main() {
    println!("running 1 test (harness = false)");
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
    ];
    let mut report = Vec::new();
    for n in [2, 4, 8] {
        let want = WAVE_FIXED + WAVE_PER_SYSTEM * n as u64;
        let (alone, _) = per_run(n, ExecutorMode::Parallel, None);
        assert_eq!(alone, want, "{n} systems, no pool");
        for (name, workers, mode) in pools {
            let (on_jobs, boxed) = per_run(n, ExecutorMode::Parallel, Some((workers, mode)));
            report.push((n, name, on_jobs));
            assert_eq!(boxed, 0, "{n} systems, {name}: a wave's job went in a box");
            assert_eq!(on_jobs, want, "{n} systems, {name}");
        }
        let (one_by_one, _) = per_run(n, ExecutorMode::Deterministic, None);
        report.push((n, "Deterministic executor", one_by_one));
        assert_eq!(
            one_by_one,
            ALONE_PER_SYSTEM * n as u64,
            "{n} systems, Deterministic executor"
        );
    }
    println!("wave_alloc: allocations a warm run (systems, pool, count): {report:?}");
    println!("test a_warm_runs_allocations_are_pinned ... ok");
}
