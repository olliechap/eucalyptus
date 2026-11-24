//! LOD update rates (ANIM-07): reduced-rate characters evaluate on their turn with the time
//! owed, blend in between, lose no notifies, and pick their rate by distance to the viewer.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, walker};
use euc_animation::*;
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_physics::WorldTransform;

fn wp(x: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, 0.0))
}

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    AnimationPlugin {
        config: AnimConfig {
            deterministic: true,
            ..AnimConfig::default()
        },
    }
    .install(&mut world);
    world
}

fn walker_at(world: &mut World, x: f64, pin: Option<AnimLod>) -> Entity {
    let (graph, _) = walker();
    let e = world.spawn();
    world.insert(e, WorldTransform::at(wp(x))).unwrap();
    let mut instance = AnimGraphInstance::new(graph);
    instance.set_float("speed", 1.2).unwrap();
    world.insert(e, instance).unwrap();
    world.insert(e, Pose::default()).unwrap();
    if let Some(lod) = pin {
        world.insert(e, AnimLodPin(lod)).unwrap();
    }
    e
}

fn quat_dot(a: euc_math::Quat, b: euc_math::Quat) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w
}

fn close(a: &Pose, b: &Pose, eps: f32) -> bool {
    a.len() == b.len()
        && (0..a.len()).all(|j| {
            let (x, y) = (a.local(j), b.local(j));
            (x.translation - y.translation).length() < eps
                && (quat_dot(x.rotation, y.rotation).abs() - 1.0).abs() < eps
        })
}

/// Runs `ticks` ticks of one walker at `lod` beside one at full rate in its own world, and
/// returns each tick's poses, the reduced one's `since`, and the notifies each sent.
fn run(lod: AnimLod, ticks: usize) -> (Vec<Pose>, Vec<Pose>, Vec<u32>, usize, usize) {
    let (mut full_w, mut lod_w) = (world(), world());
    let full = walker_at(&mut full_w, 0.0, Some(AnimLod::Full));
    let low = walker_at(&mut lod_w, 0.0, Some(lod));
    let (mut a, mut b, mut since) = (Vec::new(), Vec::new(), Vec::new());
    let (mut full_notes, mut lod_notes) = (0, 0);
    for _ in 0..ticks {
        full_w.run_schedule();
        lod_w.run_schedule();
        full_notes += full_w.read_events::<AnimNotifyEvent>().len();
        lod_notes += lod_w.read_events::<AnimNotifyEvent>().len();
        a.push(full_w.get::<Pose>(full).unwrap().clone());
        b.push(lod_w.get::<Pose>(low).unwrap().clone());
        since.push(lod_w.get::<AnimLodState>(low).unwrap().since);
    }
    (a, b, since, full_notes, lod_notes)
}

#[test]
fn lod_rate_interpolates() {
    for (lod, period) in [(AnimLod::Half, 2usize), (AnimLod::Quarter, 4)] {
        let ticks = 64;
        let (full, low, since, full_notes, lod_notes) = run(lod, ticks);
        // It evaluates once a period, after the first tick.
        let evaluated = since.iter().filter(|s| **s == 0).count();
        assert!(
            (ticks / period..=ticks / period + 1).contains(&evaluated),
            "{lod:?}: {evaluated}"
        );
        assert_eq!(full_notes, lod_notes, "{lod:?}: no footstep is lost");
        for t in period * 2..ticks {
            let s = since[t] as usize;
            let last = t - s; // the tick it last evaluated
            let mut want = full[last - period].clone();
            want.blend_toward(&full[last], (s + 1) as f32 / period as f32);
            assert!(close(&low[t], &want, 1e-3), "{lod:?} tick {t}, since {s}");
            if s + 1 == period {
                // The last tick of a period shows the latest evaluation itself: the full-rate
                // pose from `period - 1` ticks ago, so graph time has not drifted.
                assert!(close(&low[t], &full[last], 1e-4), "{lod:?} tick {t}");
            }
        }
        // Moving: interpolated poses are not just held.
        assert!(!close(&low[ticks - 1], &low[ticks - 2], 1e-5), "{lod:?}");
    }
}

#[test]
fn rates_follow_the_viewer_and_pins() {
    let mut w = world();
    let near = walker_at(&mut w, 5.0, None);
    let mid = walker_at(&mut w, 15.0, None);
    let far = walker_at(&mut w, 50.0, None);
    let very_far = walker_at(&mut w, 300.0, None);
    let pinned = walker_at(&mut w, 300.0, Some(AnimLod::Full));
    // No viewer, as on a server: everything at full rate, every tick.
    w.run_schedule();
    let stats = w.resource::<AnimStats>().unwrap().clone();
    assert_eq!(
        (stats.lods, stats.evaluated, stats.interpolated),
        ([5, 0, 0, 0], 5, 0)
    );

    w.insert_resource(AnimLodViewer(wp(0.0)));
    let mut interpolated = 0;
    for _ in 0..8 {
        w.run_schedule();
        let stats = w.resource::<AnimStats>().unwrap().clone();
        // A graph never drops below Quarter, and the pin wins over distance.
        assert_eq!(stats.lods, [2, 1, 2, 0]);
        interpolated += stats.interpolated;
    }
    // Each evaluates at once, then on its turn: Half 4 or 5 of the 8 ticks, a Quarter 2 or 3.
    assert!((13..=16).contains(&interpolated), "{interpolated}");
    for e in [near, pinned] {
        assert!(w.get::<AnimLodState>(e).is_none());
    }
    for (e, lod) in [
        (mid, AnimLod::Half),
        (far, AnimLod::Quarter),
        (very_far, AnimLod::Quarter),
    ] {
        assert_eq!(w.get::<AnimLodState>(e).unwrap().lod, lod);
    }

    // Walking back in: full rate again, with the time it was owed.
    let phase_before = w
        .get::<AnimGraphInstance>(far)
        .unwrap()
        .node_phase("walk")
        .unwrap();
    let owed = w.get::<AnimLodState>(far).unwrap().pending_dt;
    w.insert(far, WorldTransform::at(wp(2.0))).unwrap();
    w.run_schedule();
    assert!(w.get::<AnimLodState>(far).is_none());
    let phase = w
        .get::<AnimGraphInstance>(far)
        .unwrap()
        .node_phase("walk")
        .unwrap();
    let pinned_phase = w
        .get::<AnimGraphInstance>(pinned)
        .unwrap()
        .node_phase("walk")
        .unwrap();
    assert!(
        (phase - pinned_phase).abs() < 1e-4,
        "{phase} vs {pinned_phase}"
    );
    assert!(owed > 0.0 || phase != phase_before);
}

#[test]
fn distances_come_from_settings() {
    use euc_reflect::settings::SettingValue;
    let mut config = AnimConfig::default();
    config.apply_from(|key| match key {
        "anim.lod_distances_m.full" => Some(SettingValue::Int(4)),
        "anim.lod_distances_m.half" => Some(SettingValue::Int(10)),
        "anim.lod_distances_m.quarter" => Some(SettingValue::Int(40)),
        _ => None,
    });
    let lod = config.lod;
    assert_eq!(
        [5.0, 12.0, 39.0, 41.0].map(|d| lod.lod_at(d)),
        [
            AnimLod::Half,
            AnimLod::Quarter,
            AnimLod::Quarter,
            AnimLod::PhaseOnly
        ]
    );
    let defaults = AnimLodDistances::default();
    assert_eq!(defaults.lod_at(8.0), AnimLod::Full);
    assert_eq!(defaults.lod_at(80.5), AnimLod::PhaseOnly);
}

fn walk_clip() -> Arc<AnimClip> {
    let skel = Skeleton::from_ir(&biped()).unwrap();
    Arc::new(AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), &skel).unwrap())
}

#[test]
fn phase_only_crowds_advance_without_a_graph() {
    let mut w = world();
    let clip = walk_clip();
    let crowd: Vec<Entity> = (0..3)
        .map(|i| {
            let e = w.spawn();
            w.insert(e, PhaseOnly::new(Arc::clone(&clip), 0.25 * i as f32, 1.0))
                .unwrap();
            e
        })
        .collect();
    for _ in 0..30 {
        w.run_schedule();
    }
    let stats = w.resource::<AnimStats>().unwrap().clone();
    assert_eq!((stats.lods[3], stats.evaluated), (3, 0));
    for (i, e) in crowd.iter().enumerate() {
        let p = w.get::<PhaseOnly>(*e).unwrap().phase;
        let want = (0.25 * i as f32 + 0.5).rem_euclid(1.0);
        assert!(
            (p - want).abs().min(1.0 - (p - want).abs()) < 1e-4,
            "{i}: {p} vs {want}"
        );
    }
}

/// The PhaseOnly precursor of `bench_phase_only`: 1,000 pedestrians' phases, one tick.
#[test]
#[ignore = "a benchmark"]
fn bench_phase_only() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let clip = walk_clip();
    let mut crowd: Vec<PhaseOnly> = (0..1000)
        .map(|i| {
            PhaseOnly::new(
                Arc::clone(&clip),
                (i as f32 * 0.37).fract(),
                0.8 + (i % 5) as f32 * 0.1,
            )
        })
        .collect();
    euc_verify_harness::bench::measure(
        concat!(env!("CARGO_PKG_NAME"), "::bench_phase_only"),
        || advance_phase_only(&mut crowd, 1.0 / 60.0),
    );
}
