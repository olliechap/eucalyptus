//! The determinism checker on seeded fixtures: the harness's world, which holds; a heat world
//! whose many-worker run drifts at tick 37 in one entity's `Heat`; and worlds whose systems
//! share a wave, run on the job system the checker gives them (VER-30).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::Duration;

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
        // The pair this test is about: ECS-26 gives their ids in schedule order in both modes,
        // so nothing orders them on purpose (ECS-12e would refuse them otherwise).
        world.allow_ambiguity("spawn_left", "spawn_right");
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
struct Starts {
    log: Arc<Mutex<Vec<(&'static str, ThreadId)>>>,
    /// When set, each system that logs a start waits for a second one (VER-69).
    pairs: Option<Arc<Pairs>>,
}
impl Resource for Starts {}

/// Holds each arrival until its pair is complete: the first and second, the third and fourth,
/// and so on. Two systems of one wave that meet here are both running at once, so they are on
/// two threads whatever the scheduler does.
#[derive(Default)]
struct Pairs {
    arrived: Mutex<u64>,
    complete: Condvar,
    /// A wait gave up: the wave's systems never ran at the same time.
    alone: AtomicBool,
}

impl Pairs {
    /// Far past any scheduling delay. It only bounds a run whose systems cannot overlap, which
    /// then fails.
    const GIVE_UP: Duration = Duration::from_secs(60);

    fn meet(&self) {
        let mut arrived = self.arrived.lock().unwrap();
        *arrived += 1;
        let pair = arrived.next_multiple_of(2);
        if *arrived == pair {
            self.complete.notify_all();
            return;
        }
        // Once one pair has failed the test has too: do not wait again for each later one.
        if self.alone.load(Ordering::Relaxed) {
            return;
        }
        let (_arrived, wait) = self
            .complete
            .wait_timeout_while(arrived, Self::GIVE_UP, |arrived| *arrived < pair)
            .unwrap();
        if wait.timed_out() {
            self.alone.store(true, Ordering::Relaxed);
        }
    }
}

/// Each run's [`Starts`], as `(workers, starts)`, in the order the runs began.
type Runs = Mutex<Vec<(usize, Starts)>>;

impl Starts {
    fn log(&self, name: &'static str) {
        self.log
            .lock()
            .unwrap()
            .push((name, std::thread::current().id()));
        if let Some(pairs) = &self.pairs {
            pairs.meet();
        }
    }

    fn names(&self) -> Vec<&'static str> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|(name, _)| *name)
            .collect()
    }

    fn threads(&self) -> Vec<ThreadId> {
        self.log.lock().unwrap().iter().map(|(_, id)| *id).collect()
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

/// Four canvases, Parallel with more than one worker, and no systems. Each run's [`Starts`] is
/// kept in `runs`, as `(workers, starts)`.
fn canvases(workers: usize, runs: &Runs) -> World {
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
    world
}

/// The painters' world: the canvases with both painters.
fn painters(workers: usize, runs: &Runs) -> World {
    let mut world = canvases(workers, runs);
    world.add_fn_system(paint_first).unwrap();
    world.add_fn_system(paint_second).unwrap();
    world
}

/// Counts ticks. Two systems that write it cannot share a wave.
#[derive(Default)]
struct Tally(u64);
impl Resource for Tally {}

/// First in the schedule: writes the tally, so `stamp_late` waits a wave for it.
fn stamp_early(mut tally: euc_ecs::ResMut<Tally>, starts: euc_ecs::Res<Starts>) {
    starts.log("stamp_early");
    tally.0 += 1;
}

/// Second: writes the tally after `stamp_early`, so the Parallel executor packs it into the
/// second wave, and paints every canvas 2.
fn stamp_late(
    mut commands: euc_ecs::Commands,
    mut tally: euc_ecs::ResMut<Tally>,
    canvases: euc_ecs::Query<(euc_ecs::Entity, &Canvas)>,
    starts: euc_ecs::Res<Starts>,
) {
    starts.log("stamp_late");
    tally.0 += 1;
    for (entity, _) in canvases.iter() {
        commands.insert(entity, Paint(2));
    }
}

/// Third: conflicts with neither, so the Parallel executor packs it into the first wave beside
/// `stamp_early`, ahead of `stamp_late`, and paints every canvas 3. In schedule order its
/// paint lands last.
fn stamp_last(
    mut commands: euc_ecs::Commands,
    canvases: euc_ecs::Query<(euc_ecs::Entity, &Canvas)>,
    starts: euc_ecs::Res<Starts>,
) {
    starts.log("stamp_last");
    for (entity, _) in canvases.iter() {
        commands.insert(entity, Paint(3));
    }
}

/// The stampers' world: the painters' canvases with the three stampers instead.
fn stampers(workers: usize, runs: &Runs) -> World {
    let mut world = canvases(workers, runs);
    world.insert_resource(Tally::default());
    world.add_fn_system(stamp_early).unwrap();
    world.add_fn_system(stamp_late).unwrap();
    world.add_fn_system(stamp_last).unwrap();
    // Left to their schedule order on purpose: the test is about how that order holds.
    world.allow_ambiguity("stamp_early", "stamp_late");
    world
}

/// The first Shuffle seed in `0..64` whose pool, on `build`'s world, starts the systems of the
/// first tick in the order `want`.
fn probe_seed(build: fn(usize, &Runs) -> World, want: &[&str]) -> u64 {
    (0..64)
        .find(|&seed| {
            let runs = Mutex::new(Vec::new());
            let source = EcsSource::new("probe", |workers| build(workers, &runs))
                .with_jobs(EcsJobs::Shuffle { seed });
            let mut run = source.start_ecs(2);
            run.step().unwrap();
            let names = runs.lock().unwrap()[0].1.names();
            names == want
        })
        .unwrap_or_else(|| panic!("no seed in 0..64 starts {want:?}"))
}

/// VER-30: a wave order that matters. The Parallel executor packs `stamp_last` into the first
/// wave, ahead of `stamp_late`, and runs that wave on the checker's shuffling pool with a seed
/// probed to start `stamp_last` before `stamp_early`. Only the schedule-order sort in
/// `World::execute` makes `stamp_last`'s paint land after `stamp_late`'s, as in the serial run;
/// with that sort removed this diverges at tick 1 in `Paint` (the mutation in VER-30's Built
/// paragraph).
#[euc_test(tags = ["determinism"])]
fn a_packed_wave_order_holds_on_the_checkers_shuffled_jobs() {
    let seed = probe_seed(stampers, &["stamp_last", "stamp_early", "stamp_late"]);
    let runs = Mutex::new(Vec::new());
    let source = EcsSource::new("fixtures.stampers", |workers| stampers(workers, &runs))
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
    assert_eq!(serial[..3], ["stamp_early", "stamp_late", "stamp_last"]);
    assert_eq!(
        shuffled[..3],
        ["stamp_last", "stamp_early", "stamp_late"],
        "the shuffled run starts the packed later system first on the first tick"
    );

    let mut run = source.start_ecs(4);
    let jobs = run
        .jobs
        .clone()
        .expect("a Parallel build gets the checker's pool");
    assert_eq!(jobs.mode(), euc_kernel::JobMode::Shuffle { seed });
    run.step().unwrap();
    assert_eq!(
        run.world.last_plan(),
        [vec!["stamp_early", "stamp_last"], vec!["stamp_late"]],
        "the executor packs the last system ahead of the second"
    );
    // The ready queue (ECS-12d) runs the whole segment as jobs, the packed wave's two systems
    // and the one after them; the waves stay the plan's diagnostic view.
    assert_eq!(
        jobs.stats().completed,
        3,
        "the segment's three systems ran as jobs"
    );
    let mut query = run.world.query::<&Paint>();
    let paint: Vec<Paint> = query.iter(&run.world).cloned().collect();
    assert_eq!(
        paint,
        vec![Paint(3); 4],
        "schedule order: the last paint wins"
    );
}

/// Who went first in this tick's race; `reset` empties it between ticks.
#[derive(Clone, Default)]
struct Grid(Arc<Mutex<Vec<&'static str>>>);
impl Resource for Grid {}

/// Paints every canvas with how many racers started ahead of it this tick: a dependence on
/// start order that no declared access shows, so it shares a wave with `racer_b`.
fn racer_a(
    mut commands: euc_ecs::Commands,
    canvases: euc_ecs::Query<(euc_ecs::Entity, &Canvas)>,
    grid: euc_ecs::Res<Grid>,
    starts: euc_ecs::Res<Starts>,
) {
    starts.log("racer_a");
    let ahead = {
        let mut grid = grid.0.lock().unwrap();
        grid.push("racer_a");
        grid.len() as u8 - 1
    };
    for (entity, _) in canvases.iter() {
        commands.insert(entity, Paint(ahead));
    }
}

fn racer_b(grid: euc_ecs::Res<Grid>, starts: euc_ecs::Res<Starts>) {
    starts.log("racer_b");
    grid.0.lock().unwrap().push("racer_b");
}

fn reset(grid: euc_ecs::ResMut<Grid>) {
    grid.0.lock().unwrap().clear();
}

/// The racers' world: the canvases with the two racers and the reset.
fn racers(workers: usize, runs: &Runs) -> World {
    let mut world = canvases(workers, runs);
    world.insert_resource(Grid::default());
    world.add_fn_system(racer_a).unwrap();
    world.add_fn_system(racer_b).unwrap();
    world.add_fn_system(reset).unwrap();
    // The hidden race the checker must catch: left unordered on purpose.
    world.allow_ambiguity("racer_a", "reset");
    world.allow_ambiguity("racer_b", "reset");
    world
}

/// VER-30: a hidden start-order dependence is caught because the checker runs the Parallel
/// world's waves as jobs. On its shuffling pool, at a seed probed to start `racer_b` first,
/// the comparison diverges at tick 1 in `Paint`; with the world left as built (no pool, so the
/// wave runs inline in wave order, as every `EcsSource` world did before VER-30) it holds.
#[euc_test(tags = ["determinism"])]
fn a_start_order_dependence_fails_only_on_the_checkers_jobs() {
    let seed = probe_seed(racers, &["racer_b", "racer_a"]);
    let check = DeterminismCheck {
        ticks: 60,
        workers: [1, 4],
        ignore: Vec::new(),
    };
    let runs = Mutex::new(Vec::new());
    let shuffled = EcsSource::new("fixtures.racers", |workers| racers(workers, &runs))
        .with_jobs(EcsJobs::Shuffle { seed });
    let report = check_determinism(&shuffled, &check).unwrap();
    let divergence = report
        .divergence
        .clone()
        .expect("the shuffled run diverges");
    assert_eq!(divergence.tick, 1, "{}", report.summary());
    assert_eq!(divergence.components.len(), 1);
    assert_eq!(divergence.components[0].component, "Paint");

    let inline = EcsSource::new("fixtures.racers", |workers| racers(workers, &runs))
        .with_jobs(EcsJobs::FromBuild);
    let report = check_determinism(&inline, &check).unwrap();
    assert!(report.passed(), "{}", report.summary());
}

/// VER-30: by default the checker gives a Parallel world a pool of the run's worker count, so
/// its waves run as jobs on real threads, and a wave whose commands the sort orders holds
/// whatever order they finish in. The thread that steps the world helps run its jobs, so on a
/// busy machine it could take every one (VER-69): here each tick's two painters wait for each
/// other, so both run at once, on two threads.
#[euc_test(tags = ["determinism"])]
fn the_checker_runs_a_parallel_world_on_threads() {
    let runs = Mutex::new(Vec::new());
    let pairs = Arc::new(Pairs::default());
    let source = EcsSource::new("fixtures.painters", |workers| {
        let mut world = painters(workers, &runs);
        if workers > 1 {
            world.resource_mut::<Starts>().unwrap().pairs = Some(Arc::clone(&pairs));
        }
        world
    });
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
        !pairs.alone.load(Ordering::Relaxed),
        "the {}-worker run never ran a wave's two systems at once",
        check.workers[1]
    );
    for (tick, pair) in threads.as_chunks::<2>().0.iter().enumerate() {
        assert_ne!(pair[0], pair[1], "tick {tick}: both painters on one thread");
    }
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
    // Counted when queued: a scoped job is counted as completed only after its scope may have
    // returned, so that count can still be one behind here (VER-69).
    assert_eq!(
        jobs.stats().submitted,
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
