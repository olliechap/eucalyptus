//! A headless world on a kernel app: 10,000 fixed ticks with no window, GPU or audio, and the
//! same state hash from the same seed (ECS-01).
//!
//! The world holds 1,000 moving entities in a box. Each tick one system integrates position by
//! velocity, a second counts the moving entities, and a third despawns the entities that left
//! the box and spawns replacements through deferred commands, so structural changes are part
//! of every run. All three are function systems, and the first two share a wave.
//!
//! `determinism` (ignored by default; `xtask ci` runs it) steps two runs in lockstep through
//! verification's determinism checker and names the first tick where they differ (VER-01).
//! The first run is serial: the deterministic executor on the calling thread. The second runs
//! the same schedule on the parallel executor with a job pool of N threads, so the wave's two
//! systems run at once. The test fails if the second run's plan has no wave of two systems.

// The older entity lists stay covered until they are removed (ECS-02 deprecates them).
#![allow(deprecated)]

use std::sync::{Arc, Mutex};

#[cfg(feature = "determinism-fixture")]
use euc_ecs::SystemDesc;
use euc_ecs::{
    Commands, Component, Entity, ExecutorMode, Query, ResMut, Resource, World, WorldDesc,
};
use euc_kernel::{App, AppDesc, AppMode, FramePhase, JobSystem, ProfilerHooks, TaskPriority};
use euc_math::{Rng, StreamId};
use serde::{Deserialize, Serialize};

const ENTITIES: usize = 1_000;
const TICK_HZ: u32 = 60;
const HALF_BOX_M: f32 = 50.0;
const MAX_SPEED_M_S: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Pos(f32, f32);
impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Vel(f32, f32);
impl Component for Vel {}

/// Where new entities come from: the seeded stream, and how many replaced one that left.
struct Spawner {
    rng: Rng,
    respawned: u64,
}
impl Resource for Spawner {}

impl Spawner {
    /// The next entity's position in the box and its velocity.
    fn next(&mut self) -> (Pos, Vel) {
        let mut coord = |scale: f32| (self.rng.f32() * 2.0 - 1.0) * scale;
        let pos = Pos(coord(HALF_BOX_M), coord(HALF_BOX_M));
        let vel = Vel(coord(MAX_SPEED_M_S), coord(MAX_SPEED_M_S));
        (pos, vel)
    }
}

fn spawn(world: &mut World, (pos, vel): (Pos, Vel)) {
    let entity = world.spawn();
    world.insert(entity, pos).unwrap();
    world.insert(entity, vel).unwrap();
}

/// What `census` counts each tick. It shares the first wave with `integrate`.
#[derive(Default)]
struct Census {
    runs: u64,
    moving: u64,
}
impl Resource for Census {}

fn integrate(mut bodies: Query<(&mut Pos, &Vel)>) {
    let dt = 1.0 / TICK_HZ as f32;
    for (pos, vel) in bodies.iter_mut() {
        pos.0 += vel.0 * dt;
        pos.1 += vel.1 * dt;
    }
}

/// Reads `Vel` only, so it can run at the same time as `integrate`, which writes `Pos`.
fn census(bodies: Query<&Vel>, mut census: ResMut<Census>) {
    census.runs += 1;
    census.moving += bodies
        .iter()
        .filter(|vel| vel.0 != 0.0 || vel.1 != 0.0)
        .count() as u64;
}

fn respawn_outside(bodies: Query<(Entity, &Pos)>, mut commands: Commands) {
    for (entity, pos) in bodies.iter() {
        if pos.0.abs() > HALF_BOX_M || pos.1.abs() > HALF_BOX_M {
            // Structural changes go through the deferred command path, never inside iteration.
            commands.push(move |world| {
                world.despawn(entity).unwrap();
                let spawner = world.resource_mut::<Spawner>().unwrap();
                spawner.respawned += 1;
                let next = spawner.next();
                spawn(world, next);
            });
        }
    }
}

/// A deliberately non-deterministic system, compiled in only with the test-only
/// `determinism-fixture` feature: each world gets its own number from a process-wide counter
/// and nudges one entity by it on the first tick, so two runs always diverge at tick 1.
#[cfg(feature = "determinism-fixture")]
fn add_fixture(world: &mut World) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static RUNS: AtomicU32 = AtomicU32::new(0);
    let run = RUNS.fetch_add(1, Ordering::Relaxed);
    let mut first = true;
    world.add_system_with(
        SystemDesc {
            name: "fixture.nondeterministic",
            reads: &[],
            writes: &["Pos"],
        },
        move |world: &mut World| {
            if std::mem::take(&mut first) {
                let entity = world.entities_with::<Pos>()[0];
                world.get_mut::<Pos>(entity).unwrap().0 += 0.001 * (run + 1) as f32;
            }
        },
    );
}

/// A headless world with [`ENTITIES`] entities from `seed`.
fn world(seed: u64) -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Pos>("Pos");
    world.register_reflected::<Vel>("Vel");
    let mut spawner = Spawner {
        rng: Rng::stream(seed, StreamId(1)),
        respawned: 0,
    };
    for _ in 0..ENTITIES {
        let next = spawner.next();
        spawn(&mut world, next);
    }
    world.insert_resource(spawner);
    world.insert_resource(Census::default());
    world.add_fn_system(integrate).unwrap();
    world.add_fn_system(census).unwrap();
    world.add_fn_system(respawn_outside).unwrap();
    #[cfg(feature = "determinism-fixture")]
    add_fixture(&mut world);
    world
}

/// A kernel app in headless mode whose `Tick` phase runs the world's tick schedule.
struct Headless {
    app: App,
    world: Arc<Mutex<World>>,
    /// The jobs the run's pool started, by name; empty for a serial run.
    jobs: Arc<JobCounts>,
}

/// Counts the jobs a pool starts, by name, so a test can see which systems really ran on it.
#[derive(Default)]
struct JobCounts(Mutex<std::collections::BTreeMap<&'static str, u64>>);

impl JobCounts {
    fn of(&self, name: &str) -> u64 {
        self.0.lock().unwrap().get(name).copied().unwrap_or(0)
    }
}

impl ProfilerHooks for JobCounts {
    fn job_begin(&self, name: &'static str, _priority: TaskPriority) {
        *self.0.lock().unwrap().entry(name).or_default() += 1;
    }
}

impl Headless {
    /// With `workers` of 0 or 1 the world runs its schedule serially on the calling thread
    /// (the deterministic executor). With more it runs the same schedule on the parallel
    /// executor, each wave's systems at once on a pool of `workers` threads.
    fn new(seed: u64, workers: usize) -> Self {
        let mut app = App::new(AppDesc {
            mode: AppMode::Headless,
            workers: Some(workers),
            tick_rate: TICK_HZ,
            ..AppDesc::default()
        })
        .unwrap();
        let mut world = world(seed);
        let jobs = Arc::new(JobCounts::default());
        if workers > 1 {
            world.set_executor(ExecutorMode::Parallel);
            let pool = JobSystem::new(workers);
            pool.set_profiler(jobs.clone());
            world.set_job_system(Arc::new(pool));
        }
        let world = Arc::new(Mutex::new(world));
        let ticked = Arc::clone(&world);
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, "headless.world", move |_| {
                ticked.lock().unwrap().run_fixed_ticks(1);
            });
        Self { app, world, jobs }
    }

    fn run(&mut self, ticks: u32) {
        self.app.step_ticks(ticks);
    }

    /// blake3 of the world's binary snapshot.
    fn hash(&self) -> blake3::Hash {
        blake3::hash(&self.world.lock().unwrap().snapshot_binary().unwrap())
    }
}

fn run_hash(seed: u64, ticks: u32) -> blake3::Hash {
    let mut run = Headless::new(seed, 0);
    run.run(ticks);
    run.hash()
}

#[test]
fn headless_world_runs_ten_thousand_ticks() {
    let mut run = Headless::new(7, 0);
    run.run(10_000);
    assert_eq!(run.app.clock().tick().0, 10_000);
    let world = run.world.lock().unwrap();
    assert_eq!(world.alive_count(), ENTITIES);
    // Entities left the box and were replaced, so structural changes were exercised.
    assert!(world.resource::<Spawner>().unwrap().respawned > 100);
    assert_eq!(world.resource::<Census>().unwrap().runs, 10_000);
    // The older entity lists agree with the queries the systems use.
    assert_eq!(world.entities_with::<Pos>().len(), ENTITIES);
    assert_eq!(world.entities_with_both::<Pos, Vel>().len(), ENTITIES);
}

#[test]
fn same_seed_same_hash() {
    assert_eq!(run_hash(7, 10_000), run_hash(7, 10_000));
}

#[test]
fn different_seed_different_hash() {
    assert_ne!(run_hash(7, 10_000), run_hash(8, 10_000));
}

mod determinism {
    use super::*;
    use euc_ecs::IntoSystem;
    use euc_verify::determinism::{
        check_determinism, DeterminismCheck, SimRun, SimSource, SimState,
    };
    use euc_verify::{VerifyError, VerifySettings};

    impl SimRun for Headless {
        fn step(&mut self) -> Result<(), VerifyError> {
            self.run(1);
            Ok(())
        }

        fn state(&self) -> Result<SimState, VerifyError> {
            let text = self
                .world
                .lock()
                .unwrap()
                .snapshot_ron()
                .map_err(|err| VerifyError::Session(err.to_string()))?;
            SimState::from_snapshot_ron(&text)
        }

        /// Each system and the components it writes, so a divergence names its suspects.
        fn writers(&self) -> Vec<(String, Vec<String>)> {
            #[derive(Deserialize)]
            struct Graph {
                systems: Vec<System>,
            }
            #[derive(Deserialize)]
            struct System {
                name: String,
                writes: Vec<String>,
            }
            let json = self.world.lock().unwrap().system_graph_json();
            let mut writers: Vec<(String, Vec<String>)> = serde_json::from_str::<Graph>(&json)
                .map(|graph| {
                    let systems = graph.systems.into_iter();
                    systems.map(|system| (system.name, system.writes)).collect()
                })
                .unwrap_or_default();
            // The graph lists a function system with no writes, because its access comes
            // from its parameters. Ask the functions themselves.
            for (name, writes) in function_system_writes() {
                match writers.iter_mut().find(|(known, _)| *known == name) {
                    Some((_, known)) => *known = writes,
                    None => writers.push((name, writes)),
                }
            }
            writers
        }
    }

    /// What each of the world's function systems writes, components and resources, by the
    /// short names snapshots use.
    fn function_system_writes() -> Vec<(String, Vec<String>)> {
        fn of<M>(system: impl IntoSystem<M>) -> (String, Vec<String>) {
            let system = system.into_system();
            let short = |name: &str| name.rsplit("::").next().unwrap_or(name).to_string();
            let writes = system.access().map_or_else(Vec::new, |access| {
                let names = access.writes().chain(access.resource_writes());
                names.map(short).collect()
            });
            (system.name().to_string(), writes)
        }
        vec![of(integrate), of(census), of(respawn_outside)]
    }

    /// What [`Source`] keeps of a run: its worker count, its world and its pool's job counts.
    type Started = (usize, Arc<Mutex<World>>, Arc<JobCounts>);

    /// Starts the runs, and keeps each run's worker count, world and job counts so the test
    /// can look at the schedule the run really used and the jobs its pool really ran.
    #[derive(Default)]
    struct Source {
        started: Mutex<Vec<Started>>,
    }

    impl SimSource for Source {
        fn name(&self) -> String {
            "euc_ecs headless world (seed 7)".into()
        }

        fn start(&self, workers: usize) -> Result<Box<dyn SimRun>, VerifyError> {
            let run = Headless::new(7, workers);
            self.started.lock().unwrap().push((
                workers,
                Arc::clone(&run.world),
                Arc::clone(&run.jobs),
            ));
            Ok(Box::new(run))
        }
    }

    /// Two runs in lockstep for `verify.determinism_smoke_ticks` ticks, one serial and one on
    /// the parallel executor with N threads; a divergence names its tick and components.
    /// `xtask ci` runs this in its determinism step.
    #[test]
    #[ignore = "run by `xtask ci`'s determinism step"]
    fn determinism() {
        let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let settings = VerifySettings::load(&project);
        let check = DeterminismCheck::smoke(&settings);
        let source = Source::default();
        let report = check_determinism(&source, &check).unwrap();
        println!("{}", report.summary());
        assert!(report.passed(), "{}", report.summary());
        assert_eq!(report.ticks_run, settings.determinism_smoke_ticks);

        // The comparison means something only if the second run really ran systems at once:
        // more than one worker, the parallel executor, a wave of two or more systems, and that
        // wave's systems run as jobs on the run's pool.
        let started = source.started.lock().unwrap();
        let workers: Vec<usize> = started.iter().map(|(workers, ..)| *workers).collect();
        assert_eq!(workers.len(), 2, "one run per worker count: {workers:?}");
        assert_eq!(workers[0], 1, "the first run is the serial one");
        assert!(workers[1] > 1, "the second run has {} worker", workers[1]);
        let serial = started[0].1.lock().unwrap();
        let parallel = started[1].1.lock().unwrap();
        assert_eq!(serial.executor(), ExecutorMode::Deterministic);
        assert_eq!(parallel.executor(), ExecutorMode::Parallel);
        let widest = parallel.last_plan().iter().map(Vec::len).max().unwrap_or(0);
        assert!(
            widest >= 2,
            "the {}-worker run had no wave of two or more systems, so nothing ran at once: {:?}",
            workers[1],
            parallel.last_plan()
        );
        assert_eq!(parallel.last_plan()[0], ["integrate", "census"]);
        // Without the pool the parallel executor runs each wave on the calling thread, one
        // system after another, and both runs are serial again (the done sweep's A3).
        let ticks = report.ticks_run;
        for system in ["integrate", "census"] {
            assert_eq!(started[0].2.of(system), 0, "the serial run has no pool");
            assert_eq!(
                started[1].2.of(system),
                ticks,
                "`{system}` ran as a job on the {}-thread pool once a tick",
                workers[1]
            );
        }
        println!(
            "second run: parallel executor, {} threads, waves {:?}",
            workers[1],
            parallel.last_plan()
        );
    }
}

#[test]
fn resources_can_be_taken_out() {
    #[derive(Debug, PartialEq)]
    struct Score(u32);
    impl Resource for Score {}
    let mut world = World::new(WorldDesc::default());
    assert_eq!(world.remove_resource::<Score>(), None);
    world.insert_resource(Score(7));
    assert_eq!(world.remove_resource::<Score>(), Some(Score(7)));
    assert!(world.resource::<Score>().is_none());
}
