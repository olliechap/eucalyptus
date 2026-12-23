//! The ECS systems: evaluation after physics, foot probes through physics, palettes in
//! extract, and the same results on any worker count.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose};
use euc_animation::*;
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::{Collider, PhysicsPlugin, PhysicsWorldDesc, ShapeRef, SimJobs, WorldTransform};

const GRAPH: &str = r#"(
    version: 1,
    name: "walker",
    parameters: [(name: "speed", kind: Float(0.0)), (name: "still", kind: Bool(false))],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "walk", node: Clip((clip: "walk", notifies: [(time: 0.1, kind: Footstep("foot_l"))]))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (1.4, "walk")], speed_sync: true)),
        (name: "main", node: Machine("main")),
    ],
    machines: [(
        name: "main",
        default: "moves",
        states: [(name: "moves", node: "moves"), (name: "still", node: "idle")],
        transitions: [
            (from: "moves", to: "still", duration: 0.2, when: [IsTrue("still")]),
            (from: "still", to: "moves", duration: 0.2, when: [IsFalse("still")]),
        ],
    )],
    root: "main",
)"#;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn block(world: &mut World, min: WorldPos, max: WorldPos) {
    let half = max.relative_to(min) * 0.5;
    let e = world.spawn();
    world
        .insert(e, WorldTransform::at(min.offset(half)))
        .unwrap();
    world
        .insert(e, Collider::new(ShapeRef::cuboid(half)))
        .unwrap();
}

struct Scene {
    world: World,
    actors: Vec<Entity>,
}

fn scene(workers: usize, config: AnimConfig) -> Scene {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(workers));
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin { config }.install(&mut world);
    world.insert_resource(PaletteCamera(wp(1.0, 1.6, -3.0)));
    // A floor, and a 12 cm step whose edge is at x = 2.
    block(&mut world, wp(-20.0, -1.0, -20.0), wp(20.0, 0.0, 20.0));
    block(&mut world, wp(2.0, 0.0, -1.0), wp(3.0, 0.12, 1.0));

    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips: BTreeMap<String, Arc<AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 0.0),
    ]
    .iter()
    .map(|c| {
        (
            c.name.clone(),
            Arc::new(AnimClip::from_ir(c, &skel).unwrap()),
        )
    })
    .collect();
    let graph = AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(Arc::clone(&skel), |n| clips.get(n).cloned())
        .unwrap();
    let foot = FootIk::from_names(
        &skel,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )
    .unwrap();
    let mut actors = Vec::new();
    for i in 0..8 {
        let e = world.spawn();
        // Actor 0 stands with its left foot on the step, the rest spread out on the floor.
        let (position, yaw) = if i == 0 {
            (wp(2.0, 0.0, 0.0), 0.0)
        } else {
            (
                wp(-6.0 + i as f64, 0.0, 4.0 + i as f64 * 0.5),
                i as f32 * 0.4,
            )
        };
        world
            .insert(
                e,
                WorldTransform {
                    position,
                    rotation: Quat::from_axis_angle(Vec3::UP, yaw),
                },
            )
            .unwrap();
        world
            .insert(e, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
        world.insert(e, Pose::default()).unwrap();
        world.insert(e, foot.clone()).unwrap();
        actors.push(e);
    }
    Scene { world, actors }
}

/// One tick and one extract. Returns the notify events the tick sent.
fn step(s: &mut Scene, tick: u32) -> usize {
    for (i, e) in s.actors.iter().enumerate() {
        let inst = s.world.get_mut::<AnimGraphInstance>(*e).unwrap();
        if i == 0 {
            inst.set_float("speed", 0.0).unwrap();
            continue;
        }
        let t = tick as f32 / 60.0;
        inst.set_float("speed", 1.0 + (t * (0.3 + i as f32 * 0.1)).sin())
            .unwrap();
        inst.set_bool("still", (tick / 90 + i as u32).is_multiple_of(4))
            .unwrap();
    }
    s.world.run_schedule();
    let events = s.world.read_events::<AnimNotifyEvent>().len();
    let kept: usize = s
        .actors
        .iter()
        .map(|e| s.world.get::<AnimNotifies>(*e).map_or(0, |n| n.0.len()))
        .sum();
    assert_eq!(events, kept);
    s.world.run_label(ScheduleLabel::Extract);
    events
}

fn run(workers: usize, deterministic: bool, ticks: u32) -> (u64, usize) {
    let mut s = scene(
        workers,
        AnimConfig {
            deterministic,
            ..AnimConfig::default()
        },
    );
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut notes = 0;
    for tick in 0..ticks {
        notes += step(&mut s, tick);
        for e in &s.actors {
            let pose = s.world.get::<Pose>(*e).unwrap().hash();
            let palette = s.world.get::<SkinningPalette>(*e).unwrap().hash();
            h = (h ^ pose ^ palette.rotate_left(17)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    (h, notes)
}

#[test]
fn replays_match_across_worker_counts() {
    let base = run(0, true, 400);
    assert!(base.1 > 10, "notifies: {}", base.1);
    for workers in [1, 2, 4] {
        for deterministic in [true, false] {
            assert_eq!(run(workers, deterministic, 400), base, "{workers} workers");
        }
    }
}

#[test]
fn feet_land_on_the_step_and_palettes_are_written_in_extract() {
    let mut s = scene(2, AnimConfig::default());
    for tick in 0..120 {
        step(&mut s, tick);
    }
    let stats = s.world.resource::<AnimStats>().unwrap().clone();
    assert_eq!(stats.evaluated, 8);
    assert_eq!(stats.errors, 0, "{:?}", stats.last_error);
    assert_eq!(stats.ik_solves, 16);

    let actor = s.actors[0];
    let skel = Skeleton::from_ir(&biped()).unwrap();
    let pose = s.world.get::<Pose>(actor).unwrap();
    let mut model = vec![Transform::IDENTITY; skel.len()];
    pose.model_transforms(&skel, &mut model);
    let ankle = |n: &str| model[skel.find(n).unwrap() as usize].translation;
    assert!(
        (ankle("foot_l").y - 0.17).abs() < 2e-3,
        "left {:?}",
        ankle("foot_l")
    );
    assert!(
        (ankle("foot_r").y - 0.05).abs() < 2e-3,
        "right {:?}",
        ankle("foot_r")
    );
    let ik = s.world.get::<FootIk>(actor).unwrap();
    assert!((ik.offsets[0] - 0.12).abs() < 1e-3 && ik.offsets[1].abs() < 1e-3);

    // The palette is the pose at the capsule, relative to the camera.
    let palette = s.world.get::<SkinningPalette>(actor).unwrap();
    assert_eq!(palette.current.len(), skel.len());
    assert!(palette.is_finite());
    let mut want = SkinningPalette::default();
    pose.write_palette(
        &skel,
        Placement::new(wp(2.0, 0.0, 0.0), Quat::IDENTITY),
        wp(1.0, 1.6, -3.0),
        &mut want,
    );
    assert_eq!(palette.current, want.current);
    // Walking actors publish a root motion delta (zero: their clips are in place).
    assert_eq!(
        s.world.get::<RootMotionDelta>(s.actors[3]).copied(),
        Some(RootMotionDelta::default())
    );
}

#[test]
fn the_ik_budget_limits_solves_in_entity_order() {
    let mut s = scene(
        0,
        AnimConfig {
            ik_budget_per_tick: 5,
            ..AnimConfig::default()
        },
    );
    step(&mut s, 0);
    assert_eq!(s.world.resource::<AnimStats>().unwrap().ik_solves, 4);
    // An actor without a pose gets one.
    let mut s = scene(0, AnimConfig::default());
    s.world.remove::<Pose>(s.actors[1]).unwrap();
    step(&mut s, 0);
    assert!(s.world.get::<Pose>(s.actors[1]).is_some());
}

/// The pose's hash as a system ordered after `anim.evaluate` saw it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SeenAfter(u64);

impl euc_ecs::Resource for SeenAfter {}

#[test]
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn feet_stay_on_a_narrow_beam_through_physics() {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(0));
    // Added before the plugin, still after its evaluation.
    world.insert_resource(SeenAfter::default());
    world.add_system_after(
        EVALUATE,
        euc_ecs::SystemDesc {
            name: "test.after_evaluate",
            reads: &[ANIM_ACCESS],
            writes: &[],
        },
        |world| {
            let e = world.entities_with::<FootIk>()[0];
            let hash = world.get::<Pose>(e).unwrap().hash();
            world.insert_resource(SeenAfter(hash));
        },
    );
    // It reads the evaluated pose before the mounts and sockets move anything (ECS-12e), and
    // after `anim.motion_match` (ANIM-10), which sits between the evaluation and the mounts.
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &[
            EVALUATE,
            euc_animation::MOTION_MATCH,
            "test.after_evaluate",
            euc_animation::MOUNTS,
        ],
    );
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin::default().install(&mut world);
    // A floor, and 30 cm over it a beam 10 cm wide along Z: narrower than the 20 cm stance.
    block(&mut world, wp(-20.0, -1.0, -20.0), wp(20.0, 0.0, 20.0));
    block(&mut world, wp(-0.05, 0.0, -3.0), wp(0.05, 0.3, 3.0));
    let skel = Arc::new(Skeleton::from_ir(&euc_animation::fixture::biped_with_balls()).unwrap());
    let idle = Arc::new(AnimClip::from_ir(&biped_pose("idle", 2.0, 0.0, 0.0), &skel).unwrap());
    let graph = AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(Arc::clone(&skel), |_| Some(Arc::clone(&idle)))
        .unwrap();
    let mut foot = FootIk::from_names(
        &skel,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )
    .unwrap()
    .with_balls(&skel, ["ball_l", "ball_r"])
    .unwrap();
    foot.settings.sole = Some(SoleClamp::default());
    let actor = world.spawn();
    world
        .insert(actor, WorldTransform::at(wp(0.0, 0.3, 0.0)))
        .unwrap();
    world
        .insert(actor, AnimGraphInstance::new(Arc::clone(&graph)))
        .unwrap();
    world.insert(actor, Pose::default()).unwrap();
    world.insert(actor, foot).unwrap();
    let ankles = |world: &World| {
        let pose = world.get::<Pose>(actor).unwrap();
        let mut model = vec![Transform::IDENTITY; skel.len()];
        pose.model_transforms(&skel, &mut model);
        ["foot_l", "foot_r", "ball_l", "ball_r"]
            .map(|n| model[skel.find(n).unwrap() as usize].translation)
    };
    // Without the support the probes miss the beam and find the floor: the feet go down off
    // its sides and the pelvis follows.
    for _ in 0..30 {
        world.run_schedule();
    }
    let [left, right, ..] = ankles(&world);
    assert!(left.y < -0.2 && right.y < -0.2, "{left:?} {right:?}");
    assert!(left.x > 0.09, "{left:?}");
    // Seen after evaluation: this tick's pose.
    assert_eq!(
        world.resource::<SeenAfter>().unwrap().0,
        world.get::<Pose>(actor).unwrap().hash()
    );
    // With the beam as the support (2 cm in from its edges) the feet come in over its top.
    world.get_mut::<FootIk>(actor).unwrap().support =
        Some(FootSupport::new(wp(0.0, 0.3, 0.0), Vec3::Z, 0.03));
    for _ in 0..60 {
        world.run_schedule();
    }
    let ik = world.get::<FootIk>(actor).unwrap();
    assert_eq!(ik.support_weight, 1.0);
    assert!(
        ik.offsets.iter().all(|o| o.abs() < 1e-3),
        "{:?}",
        ik.offsets
    );
    for p in ankles(&world) {
        assert!(p.x.abs() <= 0.03 + 1e-3, "{p:?} is off the beam");
        assert!(p.y >= -1e-3, "{p:?} is in the beam");
    }
    assert_eq!(world.resource::<AnimStats>().unwrap().errors, 0);
}

#[test]
fn foot_probes_batched_match_single() {
    let mut s = scene(2, AnimConfig::default());
    step(&mut s, 0);
    let physics = s.world.resource::<euc_physics::PhysicsWorld>().unwrap();
    let query = physics.query();
    let down = Vec3::new(0.0, -1.0, 0.0);
    let solids = euc_physics::QueryFilter::default();
    let mut short = solids;
    short.solids = false;
    // Rays over the floor, the step and nothing, under two filters, interleaved.
    let mut requests = Vec::new();
    for i in 0..12 {
        let origin = wp(-3.0 + i as f64 * 0.5, 0.5, 0.0);
        let filter = if i % 3 == 0 { short } else { solids };
        requests.push((euc_physics::Ray::new(origin, down, 1.0), filter));
    }
    requests.push((
        euc_physics::Ray::new(wp(0.0, 0.5, 0.0), Vec3::UP, 1.0),
        solids,
    ));
    let jobs = euc_kernel::JobSystem::new(2);
    let batched = cast_foot_probes(&query, &jobs, &requests);
    let single: Vec<_> = requests
        .iter()
        .map(|(ray, filter)| query.raycast(ray, filter))
        .collect();
    assert_eq!(batched, single);
    assert!(
        batched.iter().filter(|h| h.is_some()).count() >= 7,
        "{batched:?}"
    );
    assert!(batched[0].is_none(), "the sensor-only filter hits no solid");
    assert!(cast_foot_probes(&query, &jobs, &[]).is_empty());
}

/// An `AnimGraphReload` swaps every actor's graph on the next tick boundary. An edit that
/// leaves the behaviour alone gives the same poses as a world that never reloaded.
#[test]
fn graph_reload_swaps_between_ticks() {
    let config = AnimConfig::default();
    let (mut a, mut b) = (scene(1, config), scene(1, config));
    let skel = Arc::clone(
        &b.world
            .get::<AnimGraphInstance>(b.actors[0])
            .unwrap()
            .graph()
            .skeleton,
    );
    let clips: BTreeMap<String, Arc<AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 0.0),
    ]
    .iter()
    .map(|c| {
        (
            c.name.clone(),
            Arc::new(AnimClip::from_ir(c, &skel).unwrap()),
        )
    })
    .collect();
    let edited = GRAPH.replacen(
        "parameters: [",
        r#"parameters: [(name: "lean", kind: Float(0.0)), "#,
        1,
    );
    let edited = AnimGraph::from_ron(&edited)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap();
    for tick in 0..120 {
        if tick == 45 {
            for e in &b.actors {
                b.world
                    .insert(*e, AnimGraphReload(Arc::clone(&edited)))
                    .unwrap();
            }
        }
        step(&mut a, tick);
        step(&mut b, tick);
        let reloads = b.world.resource::<AnimStats>().unwrap().hot_reloads;
        assert_eq!(reloads, if tick == 45 { 8 } else { 0 }, "tick {tick}");
        for (ea, eb) in a.actors.iter().zip(&b.actors) {
            assert_eq!(
                a.world.get::<Pose>(*ea).unwrap().hash(),
                b.world.get::<Pose>(*eb).unwrap().hash(),
                "tick {tick}"
            );
        }
    }
    for e in &b.actors {
        let inst = b.world.get::<AnimGraphInstance>(*e).unwrap();
        assert_eq!(inst.graph().hash, edited.hash);
        assert!(b.world.get::<AnimGraphReload>(*e).is_none());
        assert_eq!(
            b.world.get::<AnimHotReloaded>(*e).unwrap().0,
            HotReloadReport {
                nodes_kept: 4,
                ..HotReloadReport::default()
            }
        );
    }
}
