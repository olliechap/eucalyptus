//! A headless world on a kernel app: 10,000 fixed ticks with no window, GPU or audio, and the
//! same state hash from the same seed (ECS-01).
//!
//! The world holds 1,000 moving entities in a box. Each tick one system integrates position by
//! velocity, and another despawns the entities that left the box and spawns replacements
//! through deferred commands, so structural changes are part of every run.
//!
//! `determinism` (ignored by default; `xtask ci` runs it) steps two runs in lockstep through
//! verification's determinism checker and names the first tick where they differ (VER-01).

// The older entity lists stay covered until they are removed (ECS-02 deprecates them).
#![allow(deprecated)]

use std::sync::{Arc, Mutex};

use euc_ecs::{Component, Entity, Resource, SystemDesc, World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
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

fn integrate(world: &mut World) {
    let dt = 1.0 / TICK_HZ as f32;
    for entity in world.entities_with_both::<Pos, Vel>() {
        let vel = *world.get::<Vel>(entity).unwrap();
        let pos = world.get_mut::<Pos>(entity).unwrap();
        pos.0 += vel.0 * dt;
        pos.1 += vel.1 * dt;
    }
}

fn respawn_outside(world: &mut World) {
    let outside: Vec<Entity> = world
        .entities_with::<Pos>()
        .into_iter()
        .filter(|entity| {
            let pos = world.get::<Pos>(*entity).unwrap();
            pos.0.abs() > HALF_BOX_M || pos.1.abs() > HALF_BOX_M
        })
        .collect();
    for entity in outside {
        // Structural changes go through the deferred command path, never inside iteration.
        world.defer(move |world| {
            world.despawn(entity).unwrap();
            let spawner = world.resource_mut::<Spawner>().unwrap();
            spawner.respawned += 1;
            let next = spawner.next();
            spawn(world, next);
        });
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
        move |world| {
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
    world.add_system_with(
        SystemDesc {
            name: "headless.integrate",
            reads: &["Vel"],
            writes: &["Pos"],
        },
        integrate,
    );
    world.add_system_after(
        "headless.integrate",
        SystemDesc {
            name: "headless.respawn",
            reads: &["Pos"],
            writes: &[],
        },
        respawn_outside,
    );
    #[cfg(feature = "determinism-fixture")]
    add_fixture(&mut world);
    world
}

/// A kernel app in headless mode whose `Tick` phase runs the world's tick schedule.
struct Headless {
    app: App,
    world: Arc<Mutex<World>>,
}

impl Headless {
    fn new(seed: u64, workers: usize) -> Self {
        let mut app = App::new(AppDesc {
            mode: AppMode::Headless,
            workers: Some(workers),
            tick_rate: TICK_HZ,
            ..AppDesc::default()
        })
        .unwrap();
        let world = Arc::new(Mutex::new(world(seed)));
        let ticked = Arc::clone(&world);
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, "headless.world", move |_| {
                ticked.lock().unwrap().run_fixed_ticks(1);
            });
        Self { app, world }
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
            serde_json::from_str::<Graph>(&json)
                .map(|graph| {
                    let systems = graph.systems.into_iter();
                    systems.map(|system| (system.name, system.writes)).collect()
                })
                .unwrap_or_default()
        }
    }

    struct Source;

    impl SimSource for Source {
        fn name(&self) -> String {
            "euc_ecs headless world (seed 7)".into()
        }

        fn start(&self, workers: usize) -> Result<Box<dyn SimRun>, VerifyError> {
            Ok(Box::new(Headless::new(7, workers)))
        }
    }

    /// Two runs in lockstep for `verify.determinism_smoke_ticks` ticks; a divergence names its
    /// tick and components. `xtask ci` runs this in its determinism step.
    #[test]
    #[ignore = "run by `xtask ci`'s determinism step"]
    fn determinism() {
        let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let settings = VerifySettings::load(&project);
        let check = DeterminismCheck::smoke(&settings);
        let report = check_determinism(&Source, &check).unwrap();
        println!("{}", report.summary());
        assert!(report.passed(), "{}", report.summary());
        assert_eq!(report.ticks_run, settings.determinism_smoke_ticks);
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
