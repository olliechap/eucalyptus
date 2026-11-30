//! The determinism checker on seeded fixtures: the harness's world, which holds; a heat world
//! whose many-worker run drifts at tick 37 in one entity's `Heat`; and worlds whose systems
//! share a wave, run on the job system the checker gives them (VER-30).

use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use euc_ecs::{Component, ExecutorMode, Resource, SystemDesc, World, WorldDesc};
use euc_verify::determinism::{check_determinism, DeterminismCheck, EcsJobs, EcsSource, SimRun};
use euc_verify::{BuildRef, FindingKind, FindingStore, VerifySettings};
use euc_verify_harness::euc_test;
use euc_verify_harness::fixtures::{seeded_world, SyntheticWorldDesc};
use serde::{Deserialize, Serialize};

const DIVERGES_AT: u64 = 37;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Heat(f32);
impl Component for Heat {}

/// Ten entities cooling toward 1.0. With more than one worker, entity 3 picks up a rounding
/// difference at tick 37, as a reduction summed in thread order would.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn heat_world(workers: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Heat>("Heat");
    if workers > 1 {
        world.set_executor(ExecutorMode::Parallel);
    }
    for i in 0..10 {
        let entity = world.spawn();
        let _ = world.insert(entity, Heat(i as f32 * 10.0));
    }
    let mut tick = 0u64;
    world.add_system_with(
        SystemDesc {
            name: "fixtures.cool",
            reads: &["Heat"],
            writes: &["Heat"],
        },
        move |world| {
            tick += 1;
            for entity in world.entities_with::<Heat>() {
                let Some(Heat(value)) = world.get::<Heat>(entity).cloned() else {
                    continue;
                };
                let mut next = value * 0.9 + 0.1;
                if workers > 1 && tick == DIVERGES_AT && entity.index() == 3 {
                    next += 1e-4;
                }
                let _ = world.insert(entity, Heat(next));
            }
        },
    );
    world
}

#[euc_test(tags = ["determinism"])]
fn a_divergence_names_its_tick_component_entity_and_system() {
    let source = EcsSource::new("fixtures.heat", heat_world);
    let check = DeterminismCheck {
        ticks: 100,
        workers: [1, 4],
        ignore: Vec::new(),
    };
    let report = check_determinism(&source, &check).unwrap();
    let divergence = report.divergence.clone().expect("the fixture diverges");
    assert_eq!(divergence.tick, DIVERGES_AT);
    assert_eq!(report.ticks_run, DIVERGES_AT);
    assert_eq!(divergence.components.len(), 1);
    assert_eq!(divergence.components[0].component, "Heat");
    assert_eq!(divergence.components[0].differing, 1);
    assert_eq!(divergence.components[0].entities[0].entity, 3);
    assert_eq!(divergence.systems, ["fixtures.cool"]);

    let draft = report.finding().unwrap();
    assert_eq!(draft.kind, FindingKind::Nondeterminism);
    assert!(draft.message.contains("tick 37"), "{}", draft.message);
    assert!(draft.message.contains("Heat"), "{}", draft.message);

    let dir = std::env::temp_dir().join(format!("euc_verify_determinism_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut store = FindingStore::open(&dir, 200).unwrap();
    let (finding, _) = store.record(draft, &BuildRef::default()).unwrap();
    assert!(finding.message.contains("tick 37") && finding.message.contains("Heat"));
    let again = check_determinism(&source, &check)
        .unwrap()
        .finding()
        .unwrap();
    let (repeat, _) = store.record(again, &BuildRef::default()).unwrap();
    assert_eq!(repeat.id, finding.id, "the same divergence is one finding");
    assert_eq!(repeat.occurrences, 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[euc_test(tags = ["determinism"])]
fn the_seeded_fixture_world_holds_over_the_smoke_ticks() {
    let desc = SyntheticWorldDesc {
        entities: 200,
        ..SyntheticWorldDesc::default()
    };
    let source = EcsSource::new("fixtures.seeded", move |workers: usize| {
        let mut world = seeded_world(7, &desc);
        if workers > 1 {
            world.set_executor(ExecutorMode::Parallel);
        }
        world
    });
    let mut check = DeterminismCheck::smoke(&VerifySettings::default());
    check.ticks = 120;
    let report = check_determinism(&source, &check).unwrap();
    assert!(report.passed(), "{}", report.summary());
    assert_eq!(report.ticks_run, 120);
    assert!(report.finding().is_none());
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Born(u8, u32);
impl Component for Born {}

fn spawn_left(mut commands: euc_ecs::SpawnCommands) {
    for k in 0..3 {
        let entity = commands.spawn();
        commands.insert(entity, Born(0, k));
    }
}

fn spawn_right(mut commands: euc_ecs::SpawnCommands) {
    for k in 0..2 {
        commands.spawn_with(move |world, entity| {
            let _ = world.insert(entity, Born(1, k));
        });
    }
}

fn cull(mut commands: euc_ecs::Commands, born: euc_ecs::Query<(euc_ecs::Entity, &Born)>) {
    for (entity, born) in born.iter() {
        if born.1 == 0 {
            commands.despawn(entity);
        }
    }
}

/// ECS-26 (T5): two systems that spawn, in Parallel mode on the checker's shuffling job system
/// that starts the later job of a two-job wave first (seed 1, the seed `euc_ecs`'s
/// `spawn_order` tests probe), give the ids and the free list a serial run gives, so the
/// checker finds nothing. Without a job system the wave would run inline in wave order and
/// could not fail.
#[euc_test(tags = ["determinism"])]
fn two_spawning_systems_hold_across_worker_counts() {
    let source = EcsSource::new("fixtures.spawners", |workers: usize| {
        let mut world = World::new(WorldDesc::default());
        world.register_reflected::<Born>("Born");
        if workers > 1 {
            world.set_executor(ExecutorMode::Parallel);
        }
        world.add_fn_system(spawn_left).unwrap();
        world.add_fn_system(spawn_right).unwrap();
        world.add_fn_system(cull).unwrap();
        world
    })
    .with_jobs(EcsJobs::Shuffle { seed: 1 });
    let check = DeterminismCheck {
        ticks: 60,
        workers: [1, 4],
        ignore: Vec::new(),
    };
    let report = check_determinism(&source, &check).unwrap();
    assert!(report.passed(), "{}", report.summary());
    assert_eq!(report.ticks_run, 60);
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Canvas;
impl Component for Canvas {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Paint(u8);
impl Component for Paint {}

/// Which painter started when, and on which thread, in one run. Both painters only read it, so
/// it does not split their wave.
#[derive(Clone, Default)]
struct Starts(Arc<Mutex<Vec<(&'static str, ThreadId)>>>);
impl Resource for Starts {}

impl Starts {
    fn log(&self, name: &'static str) {
        self.0
            .lock()
            .unwrap()
            .push((name, std::thread::current().id()));
    }

    fn names(&self) -> Vec<&'static str> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|(name, _)| *name)
            .collect()
    }

    fn threads(&self) -> Vec<ThreadId> {
        self.0.lock().unwrap().iter().map(|(_, id)| *id).collect()
    }
}

/// Paints every canvas 1. It shares a wave with [`paint_second`]: neither declares a write.
fn paint_first(
    mut commands: euc_ecs::Commands,
    canvases: euc_ecs::Query<(euc_ecs::Entity, &Canvas)>,
    starts: euc_ecs::Res<Starts>,
) {
    starts.log("paint_first");
    for (entity, _) in canvases.iter() {
        commands.insert(entity, Paint(1));
    }
}

/// Paints every canvas 2. Its commands apply after [`paint_first`]'s only because the sync
/// point applies a wave in schedule order (ECS-26): finish order would let either win.
fn paint_second(
    mut commands: euc_ecs::Commands,
    canvases: euc_ecs::Query<(euc_ecs::Entity, &Canvas)>,
    starts: euc_ecs::Res<Starts>,
) {
    starts.log("paint_second");
    for (entity, _) in canvases.iter() {
        commands.insert(entity, Paint(2));
    }
}

/// The painters' world: four canvases, Parallel with more than one worker. Each run's
/// [`Starts`] is kept in `runs`, as `(workers, starts)`.
fn painters(workers: usize, runs: &Mutex<Vec<(usize, Starts)>>) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Canvas>("Canvas");
    world.register_reflected::<Paint>("Paint");
    if workers > 1 {
        world.set_executor(ExecutorMode::Parallel);
    }
    for _ in 0..4 {
        let entity = world.spawn();
        let _ = world.insert(entity, Canvas);
    }
    let starts = Starts::default();
    world.insert_resource(starts.clone());
    runs.lock().unwrap().push((workers, starts));
    world.add_fn_system(paint_first).unwrap();
    world.add_fn_system(paint_second).unwrap();
    world
}

/// The first Shuffle seed whose pool starts `paint_second` before `paint_first`.
fn later_first_seed() -> u64 {
    (0..64)
        .find(|&seed| {
            let runs = Mutex::new(Vec::new());
            let source = EcsSource::new("probe", |workers| painters(workers, &runs))
                .with_jobs(EcsJobs::Shuffle { seed });
            let mut run = source.start_ecs(2);
            run.step().unwrap();
            let starts = runs.lock().unwrap()[0].1.names();
            starts == ["paint_second", "paint_first"]
        })
        .expect("a seed in 0..64 starts the later painter first")
}

/// VER-30: the checker gives a Parallel world a shuffling pool that starts the wave's later
/// painter first, so the two painters' commands reach the sync point in the wrong order every
/// tick, and only the schedule-order sort in `World::execute` keeps the result the serial
/// run's. With that sort removed this diverges at tick 1 in `Paint` (the mutation in VER-30's
/// Built paragraph).
#[euc_test(tags = ["determinism"])]
fn a_wave_order_dependence_holds_on_the_checkers_shuffled_jobs() {
    let seed = later_first_seed();
    let runs = Mutex::new(Vec::new());
    let source = EcsSource::new("fixtures.painters", |workers| painters(workers, &runs))
        .with_jobs(EcsJobs::Shuffle { seed });
    let check = DeterminismCheck {
        ticks: 60,
        workers: [1, 4],
        ignore: Vec::new(),
    };
    let report = check_determinism(&source, &check).unwrap();
    assert!(report.passed(), "{}", report.summary());
    assert_eq!(report.ticks_run, 60);

    let started = runs.lock().unwrap().clone();
    assert_eq!(started.len(), 2, "one run per worker count");
    let (serial, shuffled) = (started[0].1.names(), started[1].1.names());
    assert_eq!(serial.len(), 120);
    assert!(
        serial
            .chunks(2)
            .all(|tick| tick == ["paint_first", "paint_second"]),
        "the serial run paints in schedule order"
    );
    // The pool draws each wave's order from its seeded stream, so the probed seed fixes the
    // first tick's order; later ticks take later draws, the same on every run.
    assert_eq!(
        shuffled[..2],
        ["paint_second", "paint_first"],
        "the shuffled run starts the later painter first on the first tick"
    );
    let later_first = shuffled
        .chunks(2)
        .filter(|tick| *tick == ["paint_second", "paint_first"])
        .count();
    assert!(
        (1..60).contains(&later_first),
        "the shuffle draws both orders over 60 ticks: {later_first} later-first"
    );
    let run = source.start_ecs(4);
    assert!(
        run.jobs.is_some(),
        "a Parallel build gets the checker's pool"
    );
    assert_eq!(
        run.jobs.as_ref().unwrap().mode(),
        euc_kernel::JobMode::Shuffle { seed }
    );
    let mut run = run;
    run.step().unwrap();
    assert_eq!(
        run.world.last_plan(),
        [vec!["paint_first", "paint_second"]],
        "the painters share one wave"
    );
    assert_eq!(run.jobs.as_ref().unwrap().stats().completed, 2);
}

/// VER-30: by default the checker gives a Parallel world a pool of the run's worker count, so
/// its waves run as jobs on real threads, and a wave whose commands the sort orders holds
/// whatever order they finish in.
#[euc_test(tags = ["determinism"])]
fn the_checker_runs_a_parallel_world_on_threads() {
    let runs = Mutex::new(Vec::new());
    let source = EcsSource::new("fixtures.painters", |workers| painters(workers, &runs));
    assert_eq!(source.jobs, EcsJobs::Threads);
    let check = DeterminismCheck {
        ticks: 200,
        workers: [1, 4],
        ignore: Vec::new(),
    };
    let report = check_determinism(&source, &check).unwrap();
    assert!(report.passed(), "{}", report.summary());

    let caller = std::thread::current().id();
    let runs_now = runs.lock().unwrap();
    assert!(
        runs_now[0].1.threads().iter().all(|id| *id == caller),
        "the serial run gets no pool and runs on the checker's thread"
    );
    let threads = runs_now[1].1.threads();
    assert_eq!(threads.len(), 400);
    assert!(
        threads.iter().any(|id| *id != caller),
        "the {}-worker run ran every system on the checker's thread",
        check.workers[1]
    );
    drop(runs_now);

    let serial = source.start_ecs(1);
    assert!(serial.jobs.is_none(), "a Deterministic build gets no pool");
    let mut parallel = source.start_ecs(4);
    let jobs = parallel.jobs.clone().expect("a Parallel build gets a pool");
    assert_eq!(jobs.worker_count(), 4);
    assert_eq!(jobs.mode(), euc_kernel::JobMode::Normal);
    for _ in 0..3 {
        parallel.step().unwrap();
    }
    assert_eq!(
        jobs.stats().completed,
        6,
        "each painter ran as a job each tick"
    );
}

/// VER-30: `FromBuild` leaves the world's job system to its build: here none, so the Parallel
/// executor runs the wave inline on the caller, in wave order.
#[euc_test(tags = ["determinism"])]
fn from_build_leaves_the_world_as_built() {
    let runs = Mutex::new(Vec::new());
    let source = EcsSource::new("fixtures.painters", |workers| painters(workers, &runs))
        .with_jobs(EcsJobs::FromBuild);
    let mut run = source.start_ecs(4);
    assert!(run.jobs.is_none());
    run.step().unwrap();
    let caller = std::thread::current().id();
    let runs = runs.lock().unwrap();
    assert_eq!(runs[0].1.names(), ["paint_first", "paint_second"]);
    assert!(runs[0].1.threads().iter().all(|id| *id == caller));
}
