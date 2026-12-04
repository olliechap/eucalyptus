//! Warp targets (ANIM-09): root motion bent so a window of a montage ends on a target.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose};
use euc_animation::*;
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, SimJobs, WorldTransform};

const DT: f32 = 1.0 / 60.0;

fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let mut a = a % tau;
    if a > std::f32::consts::PI {
        a -= tau;
    } else if a < -std::f32::consts::PI {
        a += tau;
    }
    a
}

/// An authored curve: forward 1.2 m/s, a sideways sway and a hop, turning 0.4 rad/s.
fn authored(k: usize) -> RootMotionDelta {
    let t = k as f32 * DT;
    RootMotionDelta {
        translation_m: [
            0.3 * (3.0 * t).cos() * DT,
            0.8 * (4.0 * t).cos() * DT,
            1.2 * DT,
        ],
        yaw_rad: 0.4 * DT,
    }
}

fn authored_rest(from: usize, to: usize) -> RootMotionDelta {
    (from..to).fold(RootMotionDelta::default(), |acc, k| acc.then(&authored(k)))
}

/// A character in the plane: position and yaw, moved as gameplay moves a pawn.
struct Mover {
    at: Vec3,
    yaw: f32,
}

impl Mover {
    fn apply(&mut self, d: RootMotionDelta) {
        self.at += Quat::from_axis_angle(Vec3::UP, self.yaw).rotate(d.translation());
        self.yaw += d.yaw_rad;
    }

    fn frame(&self, target: Vec3, yaw: f32) -> (Vec3, f32) {
        (
            Quat::from_axis_angle(Vec3::UP, self.yaw)
                .inverse()
                .rotate(target - self.at),
            wrap(yaw - self.yaw),
        )
    }
}

#[test]
fn warp_lands_on_the_target_at_window_end() {
    // A 60-tick window; the authored path ends near (0.4, 0.1, 1.2) turned 0.4 rad.
    let ticks = 60;
    for (target, yaw) in [
        (Vec3::new(0.8, 0.5, 2.0), 1.2),
        (Vec3::new(-0.6, -0.2, 0.7), -0.5),
        (Vec3::new(0.0, 0.0, 1.0), 0.0),
    ] {
        let mut m = Mover {
            at: Vec3::ZERO,
            yaw: 0.0,
        };
        let mut sway = 0.0f32;
        for k in 0..ticks {
            let (t, ty) = m.frame(target, yaw);
            let share = 1.0 / (ticks - k) as f32;
            let d = warp_delta(
                authored(k),
                authored_rest(k + 1, ticks),
                t,
                Some(ty),
                share,
                4.0,
            );
            // Bent, not replaced: no tick moves more than a few times its authored step.
            assert!(d.translation().length() < 0.2, "tick {k}: {d:?}");
            sway = sway.max(d.translation().x.abs());
            m.apply(d);
        }
        assert!(
            (m.at - target).length() < 1e-3,
            "target {target:?}: ended at {:?}",
            m.at
        );
        assert!(wrap(m.yaw - yaw).abs() < 1e-3, "yaw {} for {yaw}", m.yaw);
        assert!(sway > 0.0);
    }
}

#[test]
fn warp_without_a_yaw_keeps_the_authored_turn() {
    let ticks = 30;
    let mut m = Mover {
        at: Vec3::ZERO,
        yaw: 0.0,
    };
    let target = Vec3::new(0.2, 0.0, 0.9);
    for k in 0..ticks {
        let (t, _) = m.frame(target, 0.0);
        let d = warp_delta(
            authored(k),
            authored_rest(k + 1, ticks),
            t,
            None,
            1.0 / (ticks - k) as f32,
            4.0,
        );
        assert_eq!(d.yaw_rad, authored(k).yaw_rad);
        m.apply(d);
    }
    assert!((m.at - target).length() < 1e-3, "{:?}", m.at);
}

#[test]
fn warp_beyond_max_scale_still_lands() {
    // The authored path covers 0.1 m; the target is 1 m away, beyond a 2x stretch.
    let step = RootMotionDelta {
        translation_m: [0.0, 0.0, 0.1 / 20.0],
        yaw_rad: 0.0,
    };
    let mut m = Mover {
        at: Vec3::ZERO,
        yaw: 0.0,
    };
    let target = Vec3::new(0.0, 0.0, 1.0);
    for k in 0..20 {
        let (t, _) = m.frame(target, 0.0);
        let rest = (k + 1..20).fold(RootMotionDelta::default(), |a, _| a.then(&step));
        m.apply(warp_delta(step, rest, t, None, 1.0 / (20 - k) as f32, 2.0));
    }
    assert!((m.at - target).length() < 1e-4, "{:?}", m.at);
}

// ----- In a world -----

const GRAPH: &str = r#"(
    version: 1,
    name: "vaulter",
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "body", node: Slot(name: "full", input: "idle")),
    ],
    root: "body",
    montages: [
        (name: "vault", clip: "vault", slot: "full", blend_in: 0.1, blend_out: 0.1,
         root_motion: true),
    ],
)"#;

fn graph() -> Arc<BoundGraph> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips: Vec<Arc<AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("vault", 1.0, 0.3, 1.0),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, &skel).unwrap()))
    .collect();
    AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(skel, |n| clips.iter().find(|c| c.name == n).cloned())
        .unwrap()
}

fn world(workers: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(workers));
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin::default().install(&mut world);
    world
}

fn spawn(world: &mut World, yaw: f32) -> Entity {
    let e = world.spawn();
    world
        .insert(
            e,
            WorldTransform {
                position: WorldPos(DVec3::new(2.0, 0.0, -1.0)),
                rotation: Quat::from_axis_angle(Vec3::UP, yaw),
            },
        )
        .unwrap();
    let mut instance = AnimGraphInstance::new(graph());
    instance.play_montage("vault").unwrap();
    world.insert(e, instance).unwrap();
    world.insert(e, Pose::default()).unwrap();
    e
}

/// Applies an entity's root motion to its transform, as `gameplay.root_motion` and movement do.
fn apply_root_motion(world: &mut World, e: Entity, yaw: &mut f32) {
    let d = world.get::<RootMotionDelta>(e).copied().unwrap_or_default();
    let placement = placement_of(world, e);
    let t = world.get_mut::<WorldTransform>(e).unwrap();
    t.position = t
        .position
        .offset(placement.rotation.rotate(d.translation()));
    *yaw += d.yaw_rad;
    t.rotation = Quat::from_axis_angle(Vec3::UP, *yaw);
}

/// Runs the vault with `warp` (or none) for 70 ticks, applying root motion each tick; returns
/// the transform after each tick.
fn run(workers: usize, warp: Option<MotionWarp>) -> Vec<WorldTransform> {
    let mut w = world(workers);
    let mut yaw = 0.3;
    let e = spawn(&mut w, yaw);
    if let Some(warp) = warp {
        w.insert(e, warp).unwrap();
    }
    let mut out = Vec::new();
    for _ in 0..70 {
        w.run_schedule();
        apply_root_motion(&mut w, e, &mut yaw);
        if w.get::<MotionWarp>(e)
            .is_some_and(|m| m.is_done(w.get::<AnimGraphInstance>(e).unwrap()))
        {
            w.remove::<MotionWarp>(e).unwrap();
        }
        out.push(*w.get::<WorldTransform>(e).unwrap());
    }
    out
}

fn target() -> MotionWarp {
    // 1.3 m ahead and 0.3 m to the side of the start, turned 0.5 rad from its facing.
    let start = Placement::new(
        WorldPos(DVec3::new(2.0, 0.0, -1.0)),
        Quat::from_axis_angle(Vec3::UP, 0.3),
    );
    MotionWarp::new(
        "vault",
        [0.1, 0.8],
        WarpTarget {
            position: start.to_world(Vec3::new(0.3, 0.0, 1.3)),
            yaw: Some(0.8),
        },
    )
}

#[test]
fn a_montage_warps_onto_a_world_target() {
    let warp = target();
    let plain = run(0, None);
    let warped = run(0, Some(warp.clone()));
    // Before the window the warp changes nothing.
    for k in 0..5 {
        assert_eq!(plain[k], warped[k], "tick {k}");
    }
    // At the window's end (clip time 0.8 s, tick 48) the entity stands on the target.
    let at = warped[47];
    let err = at.position.relative_to(warp.target.position).length();
    assert!(err < 1e-3, "{err} m off: {:?}", at.position);
    let q = Quat::from_axis_angle(Vec3::UP, 0.8);
    let dot =
        (q.x * at.rotation.x + q.y * at.rotation.y + q.z * at.rotation.z + q.w * at.rotation.w)
            .abs();
    assert!(dot > 1.0 - 1e-6, "rotation {:?}", at.rotation);
    // Unwarped, the vault would have ended elsewhere.
    assert!(
        plain[47]
            .position
            .relative_to(warp.target.position)
            .length()
            > 0.2
    );
}

#[test]
fn warp_is_deterministic_across_worker_counts() {
    let one = run(0, Some(target()));
    let four = run(4, Some(target()));
    same(&one, &four);
}

#[test]
fn a_warp_on_another_montage_or_outside_its_window_changes_nothing() {
    let plain = run(0, None);
    let other = run(
        0,
        Some(MotionWarp::new("nope", [0.0, 1.0], target().target)),
    );
    same(&plain, &other);
    let late = run(
        0,
        Some(MotionWarp::new("vault", [2.0, 3.0], target().target)),
    );
    same(&plain, &late);
}

fn same(a: &[WorldTransform], b: &[WorldTransform]) {
    for (k, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x, y, "tick {k}");
    }
}

/// ANIM-26: the logic half of a tick takes the same warp (`advance_logic_warped`, the step a
/// predicted pawn's graph takes), with the target put in the frame the tick starts in. Driven
/// by hand, applying each tick's delta as gameplay does, it lands on the target at the window's
/// end; with no warp it is `advance_logic` bit for bit.
#[test]
fn the_logic_step_warps_onto_a_target() {
    let warp = target();
    let start = WorldPos(DVec3::new(2.0, 0.0, -1.0));
    let step = |warped: bool| {
        let mut instance = AnimGraphInstance::new(graph());
        instance.play_montage("vault").unwrap();
        let montage = instance.graph().montage_index("vault").unwrap();
        let (mut at, mut yaw) = (start, 0.3f32);
        let mut notifies = Vec::new();
        let mut deltas = Vec::new();
        let mut landed = None;
        for _ in 0..70 {
            let placement = Placement::new(at, Quat::from_axis_angle(Vec3::UP, yaw));
            let (target, target_yaw) = warp.target.in_frame(placement, yaw);
            let ws = WarpStep {
                montage,
                window_s: warp.window_s,
                target,
                target_yaw,
                max_scale: warp.max_scale,
            };
            let live = warped && !ws.is_done(&instance);
            let d = instance.advance_logic_warped(DT, &mut notifies, live.then_some(&ws));
            at = at.offset(placement.rotation.rotate(d.translation()));
            yaw += d.yaw_rad;
            if live && ws.is_done(&instance) && landed.is_none() {
                landed = Some((at, yaw));
            }
            deltas.push(d);
        }
        (deltas, landed)
    };
    let (warped, landed) = step(true);
    let (at, yaw) = landed.expect("the window ended");
    let err = at.relative_to(warp.target.position).length();
    assert!(err < 1e-3, "{err} m off");
    assert!(wrap(yaw - 0.8).abs() < 1e-3, "yaw {yaw}");
    let (plain, _) = step(false);
    let mut instance = AnimGraphInstance::new(graph());
    instance.play_montage("vault").unwrap();
    let mut notifies = Vec::new();
    for (k, d) in plain.iter().enumerate() {
        assert_eq!(*d, instance.advance_logic(DT, &mut notifies), "tick {k}");
    }
    assert_ne!(warped, plain);
}
