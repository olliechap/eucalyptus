//! `bench_occlusion` (AUD-16): the acoustics job, one round of [`OCCLUSION_RAY_BUDGET`] rays
//! through real physics over a block of city, against the module spec's row (0.20 ms target,
//! 0.40 ms hard limit). Run with `cargo test --release -p euc_audio_world --test bench --
//! --ignored`.

use std::sync::Arc;

use euc_audio::{AcousticQuery, AcousticRay, OcclusionResult, OCCLUSION_RAY_BUDGET};
use euc_audio_world::{PhysicsAcoustics, PhysicsScene, TransmissionTable};
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef, WorldTransform,
};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A 12 × 12 grid of buildings 16 m square and 10 to 40 m tall on 30 m centres, with a wall
/// down every street, and the 64 rays of one round from a listener in the middle to emitters
/// 20 to 80 m away, so most rays cross buildings.
fn city() -> (World, Vec<AcousticRay>) {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    for gx in -6..6i32 {
        for gz in -6..6i32 {
            let height = 10.0 + ((gx * 7 + gz * 13).rem_euclid(4) as f32) * 10.0;
            let (x, z) = (f64::from(gx) * 30.0 + 15.0, f64::from(gz) * 30.0 + 15.0);
            for (centre, half) in [
                (
                    wp(x, f64::from(height) / 2.0, z),
                    Vec3::new(8.0, height / 2.0, 8.0),
                ),
                (wp(x + 15.0, 1.5, z), Vec3::new(0.2, 1.5, 6.0)),
            ] {
                let e = world.spawn();
                world.insert(e, WorldTransform::at(centre)).unwrap();
                world
                    .insert(e, Collider::new(ShapeRef::cuboid(half)))
                    .unwrap();
            }
        }
    }
    world.run_schedule();
    let listener = wp(0.0, 1.7, 0.0);
    let rays = (0..OCCLUSION_RAY_BUDGET)
        .map(|i| {
            let angle = i as f64 * 0.618_034 * std::f64::consts::TAU;
            let distance = 20.0 + (i % 7) as f64 * 10.0;
            AcousticRay {
                from: listener,
                to: wp(
                    angle.cos() * distance,
                    1.0 + (i % 3) as f64,
                    angle.sin() * distance,
                ),
                emitter: None,
            }
        })
        .collect();
    (world, rays)
}

#[test]
#[ignore = "a benchmark"]
#[allow(clippy::disallowed_methods)] // Times the job on the wall clock; not sim code.
fn bench_occlusion() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (world, rays) = city();
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let scene = PhysicsScene::new(
        physics.query(),
        &physics.desc().materials,
        QueryFilter::default(),
        None,
    );
    let mut acoustics = PhysicsAcoustics::new(scene, Arc::new(TransmissionTable::default()), None);
    let mut out = vec![OcclusionResult::CLEAR; rays.len()];
    acoustics.occlusion_batch(&rays, &mut out);
    let blocked = out.iter().filter(|r| r.hits > 0).count();
    assert!(
        blocked * 2 > rays.len(),
        "only {blocked} of {} rays cross a building",
        rays.len()
    );
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let started = std::time::Instant::now();
            for _ in 0..100 {
                acoustics.occlusion_batch(&rays, &mut out);
            }
            started.elapsed().as_secs_f64() * 1e3 / 100.0
        })
        .collect();
    // The spec's row is the audio engine's (`euc_audio::bench_occlusion`); the job it times
    // lives here, beside physics.
    euc_verify_harness::bench::record("euc_audio::bench_occlusion", "ms", &samples);
}
