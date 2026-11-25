//! The determinism checker on two seeded fixtures: the harness's world, which holds, and a heat
//! world whose many-worker run drifts at tick 37 in one entity's `Heat`.

use euc_ecs::{Component, ExecutorMode, SystemDesc, World, WorldDesc};
use euc_verify::determinism::{check_determinism, DeterminismCheck, EcsSource};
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
    let source = EcsSource {
        name: "fixtures.heat".to_string(),
        build: heat_world,
    };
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
    let source = EcsSource {
        name: "fixtures.seeded".to_string(),
        build: move |workers: usize| {
            let mut world = seeded_world(7, &desc);
            if workers > 1 {
                world.set_executor(ExecutorMode::Parallel);
            }
            world
        },
    };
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

/// ECS-26 (T5): two systems that spawn, in Parallel mode on a job system whose shuffle starts
/// the later job of a two-job wave first (seed 1, the seed `euc_ecs`'s `spawn_order` tests
/// probe), give the ids and the free list a serial run gives, so the checker finds nothing.
/// Without the job system the wave would run inline in wave order and could not fail.
#[euc_test(tags = ["determinism"])]
fn two_spawning_systems_hold_across_worker_counts() {
    let source = EcsSource {
        name: "fixtures.spawners".to_string(),
        build: |workers: usize| {
            let mut world = World::new(WorldDesc::default());
            world.register_reflected::<Born>("Born");
            if workers > 1 {
                world.set_executor(ExecutorMode::Parallel);
                world.set_job_system(std::sync::Arc::new(euc_kernel::JobSystem::with_mode(
                    0,
                    euc_kernel::JobMode::Shuffle { seed: 1 },
                )));
            }
            world.add_fn_system(spawn_left).unwrap();
            world.add_fn_system(spawn_right).unwrap();
            world.add_fn_system(cull).unwrap();
            world
        },
    };
    let check = DeterminismCheck {
        ticks: 60,
        workers: [1, 4],
        ignore: Vec::new(),
    };
    let report = check_determinism(&source, &check).unwrap();
    assert!(report.passed(), "{}", report.summary());
    assert_eq!(report.ticks_run, 60);
}
