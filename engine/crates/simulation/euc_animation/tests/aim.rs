//! Aiming at targets (ANIM-35): `anim.aim` holds each arm's line on its target over whatever
//! the graph plays.

use std::sync::Arc;

use euc_animation::fixture::{biped_cycle, biped_with_arms};
use euc_animation::*;
use euc_ecs::{ChildOf, Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, SimJobs, WorldTransform};

const DT: f32 = 1.0 / 60.0;

const GRAPH: &str = r#"(
    version: 1,
    name: "walker",
    nodes: [(name: "walk", node: Clip((clip: "walk")))],
    root: "walk",
)"#;

/// A pistol: the barrel on from the forearm's line, its muzzle 20 cm out and 6 cm up. The
/// fixture's right hand points along its -X and its left along +X.
fn grip(right: bool) -> AimGrip {
    let out = if right { -1.0 } else { 1.0 };
    AimGrip {
        barrel: Vec3::new(out, 0.0, 0.0),
        top: Vec3::Y,
        muzzle: Vec3::new(out * 0.2, 0.06, 0.0),
    }
}

fn arm(skeleton: &Skeleton, right: bool) -> ArmAim {
    let names = if right {
        ["upperarm_r", "lowerarm_r", "hand_r"]
    } else {
        ["upperarm_l", "lowerarm_l", "hand_l"]
    };
    ArmAim::new(skeleton, names, grip(right)).unwrap()
}

/// Right arm, then left, over a spine and a head.
fn layers(skeleton: &Skeleton) -> AimLayers {
    let head = skeleton.find("head").unwrap();
    AimLayers::new(skeleton, Vec3::Z)
        .unwrap()
        .with_arm(skeleton, arm(skeleton, true))
        .with_arm(skeleton, arm(skeleton, false))
        .with_spine(skeleton, AimSpine::new(skeleton, &["spine"]).unwrap())
        .with_look(HeadLook::new(LookAt::new(head, Vec3::Z, 1.2)))
}

fn skeleton() -> Skeleton {
    Skeleton::from_ir(&biped_with_arms()).unwrap()
}

fn model(pose: &Pose, skeleton: &Skeleton, name: &str) -> Transform {
    let mut all = vec![Transform::IDENTITY; skeleton.len()];
    pose.model_transforms(skeleton, &mut all);
    all[usize::from(skeleton.find(name).unwrap())]
}

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn angle(a: Vec3, b: Vec3) -> f32 {
    a.cross(b).length().atan2(a.dot(b))
}

/// The muzzle and the barrel's direction, in model space.
fn line(pose: &Pose, skeleton: &Skeleton, right: bool) -> (Vec3, Vec3) {
    let hand = model(pose, skeleton, if right { "hand_r" } else { "hand_l" });
    let g = grip(right);
    (
        hand.translation + hand.rotation.rotate(g.muzzle),
        hand.rotation.rotate(g.barrel),
    )
}

/// How far the barrel's line passes from `target`, model space.
fn miss(pose: &Pose, skeleton: &Skeleton, right: bool, target: Vec3) -> f32 {
    let (muzzle, barrel) = line(pose, skeleton, right);
    let to = target - muzzle;
    assert!(to.dot(barrel) > 0.0, "the barrel points away");
    (to - barrel * to.dot(barrel)).length()
}

/// Steps `layers` for `ticks` at the origin and returns the last pose.
fn hold(layers: &mut AimLayers, skeleton: &Skeleton, ticks: usize) -> Pose {
    let mut pose = Pose::rest(skeleton);
    for _ in 0..ticks {
        pose = Pose::rest(skeleton);
        layers
            .step(&mut pose, skeleton, Placement::default(), |_| None, DT)
            .unwrap();
    }
    pose
}

#[test]
fn an_arm_aims_through_its_target_wherever_it_is_in_reach() {
    let skeleton = skeleton();
    // The model faces +Z, so its right is -X.
    for (x, y, z) in [
        (0.0, 1.4, 10.0),
        (-6.0, 1.4, 1.0),
        (-3.0, 4.0, 3.0),
        (2.0, 0.2, 4.0),
        (-0.4, 1.2, 1.5),
        (-1.0, 0.0, 30.0),
    ] {
        let mut layers = layers(&skeleton);
        layers.arm_mut(0).unwrap().target = AimTarget::Point(wp(x, y, z));
        let pose = hold(&mut layers, &skeleton, 30);
        let target = Vec3::new(x as f32, y as f32, z as f32);
        let off = miss(&pose, &skeleton, true, target);
        assert!(off < 2e-3 * target.length(), "{off} m from {target:?}");
        let aim = &layers.arms()[0];
        assert!(aim.on_target(), "{target:?}: {:?}", aim.error());
        // The weapon is upright: its top has no lean to either side.
        let (_, barrel) = line(&pose, &skeleton, true);
        let hand = model(&pose, &skeleton, "hand_r").rotation;
        assert!(hand.rotate(Vec3::Y).y > 0.0);
        assert!(barrel.cross(hand.rotate(Vec3::Y)).length() > 0.999);
        // The bones keep their lengths and the other arm its animation.
        let at = |n| model(&pose, &skeleton, n).translation;
        assert!(((at("hand_r") - at("lowerarm_r")).length() - 0.3).abs() < 1e-4);
        let left = usize::from(skeleton.find("lowerarm_l").unwrap());
        assert_eq!(pose.rotation[left], Pose::rest(&skeleton).rotation[left]);
        // The elbow hangs below the line from shoulder to hand.
        let mid = (at("upperarm_r") + at("hand_r")) * 0.5;
        assert!(at("lowerarm_r").y < mid.y, "{target:?}");
    }
}

#[test]
fn two_arms_hold_two_targets() {
    let skeleton = skeleton();
    let mut layers = layers(&skeleton);
    let (r, l) = (Vec3::new(-5.0, 1.0, 2.0), Vec3::new(5.0, 2.0, 2.0));
    layers.arm_mut(0).unwrap().target = AimTarget::Point(wp(-5.0, 1.0, 2.0));
    layers.arm_mut(1).unwrap().target = AimTarget::Point(wp(5.0, 2.0, 2.0));
    let pose = hold(&mut layers, &skeleton, 30);
    assert!(miss(&pose, &skeleton, true, r) < 0.01);
    assert!(miss(&pose, &skeleton, false, l) < 0.01);
    // Opposite sides cancel: the chest stays facing ahead.
    let chest = model(&pose, &skeleton, "spine").rotation.rotate(Vec3::Z);
    assert!(chest.x.abs() < 0.01, "{chest:?}");
}

#[test]
fn the_spine_takes_its_share_and_no_more() {
    let skeleton = skeleton();
    let yaw = |degrees: f32, share: f32| {
        let mut layers = layers(&skeleton);
        layers.spine.as_mut().unwrap().share = share;
        let a = degrees.to_radians();
        layers.arm_mut(0).unwrap().target = AimTarget::Direction(Vec3::new(-a.sin(), 0.0, a.cos()));
        let pose = hold(&mut layers, &skeleton, 60);
        assert!(layers.arms()[0].on_target(), "{degrees}");
        let f = model(&pose, &skeleton, "spine").rotation.rotate(Vec3::Z);
        (-f.x).atan2(f.z).to_degrees()
    };
    assert!((yaw(60.0, 0.5) - 30.0).abs() < 0.1);
    assert!((yaw(60.0, 0.0)).abs() < 0.01);
    assert!((yaw(150.0, 0.5) - 50.0).abs() < 0.1, "{}", yaw(150.0, 0.5));
}

#[test]
fn an_arm_stops_at_its_limits_or_lowers_past_them() {
    let skeleton = skeleton();
    let across = |release: Option<f32>, degrees: f32| {
        let mut layers = layers(&skeleton);
        layers.spine = None;
        let arm = layers.arm_mut(0).unwrap();
        arm.release = release;
        // To the left, across the body of the right arm.
        let a = degrees.to_radians();
        arm.target = AimTarget::Direction(Vec3::new(a.sin(), 0.0, a.cos()));
        let pose = hold(&mut layers, &skeleton, 60);
        (layers, pose)
    };
    let (layers, pose) = across(None, 120.0);
    assert_eq!(layers.arms()[0].weight(), 1.0);
    assert!(!layers.arms()[0].on_target());
    let elbow_to_hand = model(&pose, &skeleton, "hand_r").translation
        - model(&pose, &skeleton, "upperarm_r").translation;
    let yaw = elbow_to_hand.x.atan2(elbow_to_hand.z).to_degrees();
    assert!((yaw - 55.0).abs() < 0.1, "{yaw}");
    // 65 degrees past the limit of 55 is more than the release: the arm hangs as animated.
    let (layers, pose) = across(Some(0.35), 120.0);
    assert_eq!(layers.arms()[0].weight(), 0.0);
    assert_eq!(
        pose.rotation,
        hold(
            &mut AimLayers::new(&skeleton, Vec3::Z).unwrap(),
            &skeleton,
            1
        )
        .rotation
    );
    // Just past the limit it holds.
    let (layers, _) = across(Some(0.35), 65.0);
    assert_eq!(layers.arms()[0].weight(), 1.0);
}

#[test]
fn a_spine_that_gives_less_lets_the_arm_go_sooner() {
    let skeleton = skeleton();
    let weight = |share: f32, degrees: f32| {
        let mut layers = layers(&skeleton);
        layers.spine.as_mut().unwrap().share = share;
        let a = degrees.to_radians();
        layers.arm_mut(0).unwrap().target = AimTarget::Direction(Vec3::new(-a.sin(), 0.0, a.cos()));
        hold(&mut layers, &skeleton, 60);
        layers.arms()[0].weight()
    };
    // The arm alone turns 110 degrees; a spine that takes half adds its 50.
    assert_eq!(weight(0.0, 120.0), 1.0);
    assert_eq!(weight(0.0, 130.0), 0.0);
    assert_eq!(weight(0.5, 150.0), 1.0);
    assert_eq!(weight(1.0, 150.0), 1.0);
    // Straight behind is past them both.
    assert_eq!(weight(0.5, 179.0), 0.0);
}

#[test]
fn numbers_out_of_range_never_panic() {
    let skeleton = skeleton();
    for bad in [-1.0, f32::NAN, f32::INFINITY] {
        let mut layers = layers(&skeleton);
        layers.arm_mut(0).unwrap().target = AimTarget::Point(wp(-3.0, 3.0, 3.0));
        let spine = layers.spine.as_mut().unwrap();
        (spine.max_yaw, spine.max_pitch) = (bad, bad);
        let pose = hold(&mut layers, &skeleton, 30);
        assert!(pose.rotation.iter().all(|r| r.w.is_finite()), "{bad}");
        layers.spine.as_mut().unwrap().share = bad;
        layers.arm_mut(0).unwrap().limits.outward = bad;
        let mut pose = Pose::rest(&skeleton);
        let _ = layers.step(
            &mut pose,
            &skeleton,
            Placement::default(),
            |_| None,
            1.0 / 60.0,
        );
    }
    // A forearm a tenth of a millimetre long is an error.
    let mut short = skeleton.clone();
    let hand = usize::from(short.find("hand_r").unwrap());
    short.bind_local[hand].translation = Vec3::new(-1e-4, 0.0, 0.0);
    let mut layers = layers(&short);
    layers.arm_mut(0).unwrap().target = AimTarget::Point(wp(-3.0, 3.0, 3.0));
    let mut pose = Pose::rest(&short);
    let step = layers.step(
        &mut pose,
        &short,
        Placement::default(),
        |_| None,
        1.0 / 60.0,
    );
    assert!(step.is_err());
}

#[test]
fn an_arm_rises_swings_and_lowers_without_a_jump() {
    let skeleton = skeleton();
    let mut layers = layers(&skeleton);
    let mut last: Option<Vec3> = None;
    let mut fastest = 0.0f32;
    let mut run = |layers: &mut AimLayers, target: AimTarget, ticks: usize| {
        layers.arm_mut(0).unwrap().target = target;
        let mut pose = Pose::rest(&skeleton);
        for _ in 0..ticks {
            pose = hold(layers, &skeleton, 1);
            let (_, barrel) = line(&pose, &skeleton, true);
            if let Some(last) = last {
                fastest = fastest.max(angle(last, barrel));
            }
            last = Some(barrel);
        }
        pose
    };
    run(&mut layers, AimTarget::None, 2);
    run(&mut layers, AimTarget::Point(wp(-4.0, 1.5, 4.0)), 4);
    let rising = layers.arms()[0].weight();
    assert!(rising > 0.1 && rising < 0.9, "{rising}");
    run(&mut layers, AimTarget::Point(wp(-4.0, 1.5, 4.0)), 30);
    // From one target to one on the other side: about 90 degrees at 15 rad/s is 6 ticks.
    run(&mut layers, AimTarget::Point(wp(4.0, 1.5, 6.0)), 3);
    assert!(!layers.arms()[0].on_target());
    run(&mut layers, AimTarget::Point(wp(4.0, 1.5, 6.0)), 10);
    assert!(layers.arms()[0].on_target());
    let pose = run(&mut layers, AimTarget::None, 30);
    assert_eq!(layers.arms()[0].weight(), 0.0);
    assert_eq!(pose, Pose::rest(&skeleton));
    // Raising from a hanging arm is the quickest part: 90 degrees or so in 9 ticks, eased.
    assert!(fastest < 0.45, "{fastest} rad in a tick");
}

#[test]
fn a_body_that_turns_leaves_the_aim_where_it_was() {
    let skeleton = skeleton();
    let mut layers = layers(&skeleton);
    let target = wp(0.0, 1.5, 8.0);
    layers.arm_mut(0).unwrap().target = AimTarget::Point(target);
    layers.arm_mut(1).unwrap().target = AimTarget::Point(target);
    for tick in 0..60 {
        // The body snaps 80 degrees round and back, as a pawn that changes direction does.
        let yaw: f32 = if tick % 20 < 10 { 0.0 } else { 1.4 };
        let placement = Placement::new(wp(0.0, 0.0, 0.0), Quat::from_axis_angle(Vec3::Y, yaw));
        let mut pose = Pose::rest(&skeleton);
        layers
            .step(&mut pose, &skeleton, placement, |_| None, DT)
            .unwrap();
        if tick > 12 {
            // The body turns left, so the target is on the right arm's side.
            let off = miss(&pose, &skeleton, true, placement.to_model(target));
            assert!(off < 0.02, "tick {tick}: {off} m");
        }
    }
}

#[test]
fn the_head_looks_and_returns() {
    let skeleton = skeleton();
    let mut layers = layers(&skeleton);
    layers.look.as_mut().unwrap().target = AimTarget::Point(wp(-3.0, 1.6, 3.0));
    let pose = hold(&mut layers, &skeleton, 60);
    let head = model(&pose, &skeleton, "head");
    let to = Vec3::new(-3.0, 1.6, 3.0) - head.translation;
    assert!(angle(head.rotation.rotate(Vec3::Z), to) < 1e-3);
    layers.look.as_mut().unwrap().target = AimTarget::None;
    assert_eq!(hold(&mut layers, &skeleton, 30), Pose::rest(&skeleton));
}

#[test]
fn an_off_hand_holds_the_aimed_weapon() {
    let mut skeleton = skeleton();
    skeleton
        .apply_rig(
            &SkeletonRig::from_ron(
                r#"(sockets: [(name: "fore_grip", joint: "hand_r", translation: (-0.12, 0.0, 0.0))])"#,
            )
            .unwrap(),
        )
        .unwrap();
    let hand = ["upperarm_l", "lowerarm_l", "hand_l"];
    let grip = HandIk::from_names(&skeleton, hand, "fore_grip", Vec3::new(0.0, -1.0, 0.0)).unwrap();
    let mut layers = AimLayers::new(&skeleton, Vec3::Z)
        .unwrap()
        .with_arm(&skeleton, arm(&skeleton, true))
        .with_hold(grip.clone());
    let a = layers.arm_mut(0).unwrap();
    a.extension = 0.6;
    a.target = AimTarget::Point(wp(1.0, 1.4, 10.0));
    let pose = hold(&mut layers, &skeleton, 30);
    let at = grip.target(&pose, &skeleton).unwrap().translation;
    let held = model(&pose, &skeleton, "hand_l").translation;
    assert!((at - held).length() < 2e-3, "{at:?} {held:?}");
    let mut back = pose.clone();
    layers.restore(&mut back);
    assert_eq!(back, Pose::rest(&skeleton));
}

#[test]
fn bad_rigs_and_targets_are_refused_or_ignored() {
    let skeleton = skeleton();
    let names = ["upperarm_r", "lowerarm_r", "hand_r"];
    assert!(ArmAim::new(
        &skeleton,
        ["upperarm_r", "hand_r", "lowerarm_r"],
        grip(true)
    )
    .is_err());
    assert!(ArmAim::new(&skeleton, ["nope", "lowerarm_r", "hand_r"], grip(true)).is_err());
    let flat = AimGrip {
        top: Vec3::new(-2.0, 0.0, 0.0),
        ..grip(true)
    };
    assert!(ArmAim::new(&skeleton, names, flat).is_err());
    assert!(AimSpine::new(&skeleton, &[]).is_err());
    assert!(AimLayers::new(&skeleton, Vec3::Y).is_err());
    for target in [
        AimTarget::Direction(Vec3::ZERO),
        AimTarget::Direction(Vec3::new(f32::NAN, 0.0, 1.0)),
        AimTarget::Point(wp(f64::INFINITY, 0.0, 0.0)),
    ] {
        let mut layers = layers(&skeleton);
        layers.arm_mut(0).unwrap().target = target;
        layers.look.as_mut().unwrap().target = target;
        assert_eq!(hold(&mut layers, &skeleton, 5), Pose::rest(&skeleton));
    }
}

fn graph() -> Arc<BoundGraph> {
    let skel = Arc::new(skeleton());
    let walk = Arc::new(AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), &skel).unwrap());
    AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(skel, |_| Some(Arc::clone(&walk)))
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

fn spawn(world: &mut World, graph: &Arc<BoundGraph>, aim: Option<AimLayers>) -> Entity {
    let e = world.spawn();
    world
        .insert(e, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    world
        .insert(e, AnimGraphInstance::new(Arc::clone(graph)))
        .unwrap();
    world.insert(e, Pose::default()).unwrap();
    if let Some(aim) = aim {
        world.insert(e, aim).unwrap();
    }
    e
}

#[test]
fn the_system_follows_an_entity_and_the_weapon_follows_the_hand() {
    let graph = graph();
    let run = |workers| {
        let mut w = world(workers);
        let enemy = w.spawn();
        let mut aim = layers(&graph.skeleton);
        aim.arm_mut(0).unwrap().target = AimTarget::Entity {
            entity: enemy,
            offset: Vec3::new(0.0, 1.2, 0.0),
        };
        w.insert(enemy, WorldTransform::at(wp(-2.0, 0.0, 6.0)))
            .unwrap();
        let e = spawn(&mut w, &graph, Some(aim));
        let muzzle = w.spawn();
        w.insert(muzzle, ChildOf(e)).unwrap();
        let hand = graph.skeleton.find("hand_r").unwrap();
        w.insert(
            muzzle,
            SocketFollower {
                attach: SocketAttach::Joint(hand),
                offset: Transform {
                    translation: grip(true).muzzle,
                    ..Transform::IDENTITY
                },
            },
        )
        .unwrap();
        for tick in 0..90 {
            let at = wp(-2.0 + f64::from(tick) * 0.04, 0.0, 6.0);
            w.insert(enemy, WorldTransform::at(at)).unwrap();
            w.run_schedule();
            if tick > 20 {
                // The follower is on this tick's aimed hand: its barrel runs through the enemy.
                let g = *w.get::<WorldTransform>(muzzle).unwrap();
                let to = at.offset(Vec3::new(0.0, 1.2, 0.0)).relative_to(g.position);
                let barrel = g.rotation.rotate(grip(true).barrel);
                assert!(angle(barrel, to) < 0.005, "tick {tick}");
                assert!(w.get::<AimLayers>(e).unwrap().arms()[0].on_target());
            }
        }
        assert_eq!(w.resource::<AnimStats>().unwrap().aim_errors, 0);
        w.despawn(enemy).unwrap();
        for _ in 0..30 {
            w.run_schedule();
        }
        assert_eq!(w.get::<AimLayers>(e).unwrap().arms()[0].weight(), 0.0);
        w.get::<Pose>(e).unwrap().hash()
    };
    assert_eq!(run(0), run(3));
}

#[test]
fn a_reduced_rate_never_blends_the_aim_into_the_animation() {
    let graph = graph();
    let mut w = world(0);
    let plain = spawn(&mut w, &graph, None);
    let mut aim = layers(&graph.skeleton);
    aim.arm_mut(0).unwrap().target = AimTarget::Direction(Vec3::new(-1.0, 0.0, 1.0));
    let aimed = spawn(&mut w, &graph, Some(aim));
    for e in [plain, aimed] {
        w.insert(e, AnimLodPin(AnimLod::Quarter)).unwrap();
    }
    for tick in 0..60 {
        w.run_schedule();
        // The two take their turns on different ticks, so compare what never moves in the clip.
        let mut pose = w.get::<Pose>(aimed).unwrap().clone();
        let f = model(&pose, &graph.skeleton, "spine")
            .rotation
            .rotate(Vec3::Z);
        if tick > 20 {
            let yaw = (-f.x).atan2(f.z).to_degrees();
            assert!((yaw - 22.5).abs() < 0.1, "tick {tick}: {yaw}");
        }
        w.get::<AimLayers>(aimed)
            .unwrap()
            .clone()
            .restore(&mut pose);
        let spine = usize::from(graph.skeleton.find("spine").unwrap());
        let still = w.get::<Pose>(plain).unwrap().rotation[spine];
        let q = pose.rotation[spine];
        let dot = q.x * still.x + q.y * still.y + q.z * still.z + q.w * still.w;
        assert!(dot.abs() > 1.0 - 1e-6, "tick {tick}");
    }
}

#[test]
fn a_skeleton_the_layers_were_not_made_for_is_an_error_and_keeps_its_pose() {
    let graph = graph();
    let other = Skeleton::from_ir(&euc_animation::fixture::biped()).unwrap();
    let mut w = world(0);
    let e = spawn(
        &mut w,
        &graph,
        Some(AimLayers::new(&other, Vec3::Z).unwrap()),
    );
    let plain = spawn(&mut w, &graph, None);
    w.run_schedule();
    assert_eq!(w.resource::<AnimStats>().unwrap().aim_errors, 1);
    assert_eq!(w.get::<Pose>(e), w.get::<Pose>(plain));
}
