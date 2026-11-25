//! Animation follows the capsule: movement modes drive a graph's state machine, and root
//! motion from a clip moves the pawn through the movement step.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose};
use euc_animation::*;
use euc_ecs::Entity;
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;

const GRAPH: &str = r#"(
    version: 1,
    name: "pawn",
    parameters: [
        (name: "speed", kind: Float(0.0)),
        (name: "falling", kind: Bool(false)),
        (name: "mode", kind: Int(0)),
    ],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "walk", node: Clip((clip: "walk", notifies: [
            (time: 0.25, kind: Footstep("foot_l")),
            (time: 0.75, kind: Footstep("foot_r")),
        ]))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (1.4, "walk")], speed_sync: true)),
        (name: "fall", node: Clip((clip: "fall"))),
        (name: "land", node: Clip((clip: "land", looping: false, notifies: [(time: 0.0, kind: Cue("land"))]))),
        (name: "main", node: Machine("main")),
    ],
    machines: [(
        name: "main",
        default: "ground",
        states: [(name: "ground", node: "moves"), (name: "air", node: "fall"), (name: "land", node: "land")],
        transitions: [
            (from: "*", to: "air", duration: 0.1, when: [IsTrue("falling")]),
            (from: "air", to: "land", duration: 0.05, when: [IsFalse("falling")]),
            (from: "land", to: "ground", duration: 0.15, when: [Finished]),
        ],
    )],
    root: "main",
)"#;

const ROOTED: &str = r#"(
    version: 1,
    name: "rooted",
    nodes: [(name: "step", node: Clip((clip: "step", root_motion: true)))],
    root: "step",
)"#;

fn graph(text: &str) -> Arc<BoundGraph> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips: BTreeMap<String, Arc<AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.05),
        biped_cycle("walk", 1.0, 0.5, 0.0),
        biped_pose("fall", 1.0, -0.4, 0.8),
        biped_pose("land", 0.25, 0.3, 0.9),
        // One metre forward (the rig's +Z) per second.
        biped_cycle("step", 1.0, 0.3, 1.0),
    ]
    .iter()
    .map(|c| {
        (
            c.name.clone(),
            Arc::new(AnimClip::from_ir(c, &skel).unwrap()),
        )
    })
    .collect();
    AnimGraph::from_ron(text)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap()
}

fn animated(workers: usize, text: &str) -> (TraversalHarness, Entity) {
    let (mut h, _) =
        TraversalHarness::on_course(workers, MovementParams::default(), |c| c.vault).unwrap();
    // Pawns spawn falling; let this one land before it gets a graph.
    for _ in 0..30 {
        if h.movement().is_some_and(|m| m.grounded) {
            break;
        }
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    assert!(h.movement().is_some_and(|m| m.grounded));
    AnimationPlugin::default().install(&mut h.world);
    let pawn = h.pawn;
    let g = graph(text);
    let foot = FootIk::from_names(
        &g.skeleton,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )
    .unwrap();
    h.world.insert(pawn, AnimGraphInstance::new(g)).unwrap();
    h.world.insert(pawn, Pose::default()).unwrap();
    h.world.insert(pawn, foot).unwrap();
    // The fixture rig faces +Z; pawns face -Z.
    h.world
        .insert(pawn, ModelFacing(std::f32::consts::PI))
        .unwrap();
    (h, pawn)
}

struct Run {
    states: Vec<String>,
    footsteps: usize,
    lands: usize,
    pose_hash: u64,
}

fn walk_then_jump(workers: usize) -> Run {
    let (mut h, pawn) = animated(workers, GRAPH);
    let mut states: Vec<String> = Vec::new();
    let (mut footsteps, mut lands) = (0, 0);
    let fwd = MoveIntent::forward_at(FACE_PLUS_X);
    let script: Vec<MoveIntent> = (0..200)
        .map(|t| match t {
            0..=9 => MoveIntent::idle_at(FACE_PLUS_X),
            90 => fwd.with_jump(),
            _ => fwd,
        })
        .collect();
    for intent in script {
        h.step(intent);
        let inst = h.world.get::<AnimGraphInstance>(pawn).unwrap();
        let state = inst.state_name("main").unwrap().to_string();
        if states.last() != Some(&state) {
            states.push(state);
        }
        for n in &h.world.get::<AnimNotifies>(pawn).unwrap().0 {
            match n {
                AnimNotify::Footstep { .. } => footsteps += 1,
                AnimNotify::Generic { id } if *id == AnimNotify::cue_id("land") => lands += 1,
                _ => {}
            }
        }
    }
    let pose_hash = h.world.get::<Pose>(pawn).unwrap().hash();
    Run {
        states,
        footsteps,
        lands,
        pose_hash,
    }
}

#[test]
fn a_jump_drives_the_state_machine_through_air_and_landing() {
    let run = walk_then_jump(0);
    assert_eq!(
        run.states,
        ["ground", "air", "land", "ground"],
        "{:?}",
        run.states
    );
    assert_eq!(run.lands, 1);
    assert!(run.footsteps >= 4, "footsteps {}", run.footsteps);
    // The same run on four workers.
    let again = walk_then_jump(4);
    assert_eq!(again.states, run.states);
    assert_eq!(again.pose_hash, run.pose_hash);
    assert_eq!((again.footsteps, again.lands), (run.footsteps, run.lands));
}

#[test]
fn feet_are_planted_while_grounded_and_released_in_the_air() {
    let (mut h, pawn) = animated(0, GRAPH);
    for _ in 0..30 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    let ik = h.world.get::<FootIk>(pawn).unwrap();
    assert_eq!(ik.weight, 1.0);
    // Flat floor: both feet and the pelvis move by the same small amount, the capsule's
    // skin gap above the floor.
    assert!(
        ik.offsets
            .iter()
            .all(|o| (o - ik.offsets[0]).abs() < 1e-4 && o.abs() < 0.05),
        "{:?}",
        ik.offsets
    );
    h.step(MoveIntent::idle_at(FACE_PLUS_X).with_jump());
    h.step(MoveIntent::idle_at(FACE_PLUS_X));
    assert_eq!(h.movement().unwrap().mode, MovementMode::Falling);
    assert_eq!(h.world.get::<FootIk>(pawn).unwrap().weight, 0.0);
    let palette = h.world.get::<SkinningPalette>(pawn);
    assert!(
        palette.is_none(),
        "palettes are written in extract, not on the tick"
    );
}

#[test]
fn root_motion_moves_the_pawn_through_the_movement_step() {
    let (mut h, pawn) = animated(0, ROOTED);
    for _ in 0..5 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    let start = h.position();
    for _ in 0..60 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    let moved = h.position().relative_to(start);
    // The rig's forward is the pawn's forward, which faces +X: about 1 m in a second.
    assert!((moved.x - 1.0).abs() < 0.05, "moved {moved:?}");
    assert!(moved.z.abs() < 1e-3, "moved {moved:?}");
    // The clip's root stays on the capsule.
    let pose = h.world.get::<Pose>(pawn).unwrap();
    assert!(pose.translation[0].length() < 1e-6);
}

/// ANIM-21: gameplay writes graph parameters and the graph evaluates after the tick's movement
/// and physics, whatever order the plugins were installed in. The schedule's waves are its run
/// order, under both executors (ECS-32: a parallel wave never runs a system before its
/// predecessors).
#[test]
fn animation_runs_after_physics_sync_out() {
    let in_waves = |world: &euc_ecs::World| {
        let graph = world.system_graph_json();
        let waves = &graph[graph.find("\"waves\":").unwrap()..];
        let wave_of = |name: &str| {
            let at = waves
                .find(&format!("\"{name}\""))
                .unwrap_or_else(|| panic!("{name} is not scheduled"));
            waves[..at].matches('[').count()
        };
        let (movement, sync_out, params, evaluate) = (
            wave_of(MOVEMENT),
            wave_of(euc_physics::SYNC_OUT),
            wave_of(anim::ANIM_PARAMS),
            wave_of(EVALUATE),
        );
        assert!(
            movement < sync_out && sync_out < params && params < evaluate,
            "movement {movement}, sync_out {sync_out}, params {params}, evaluate {evaluate}"
        );
    };
    let order = |world: &mut euc_ecs::World| {
        for mode in [
            euc_ecs::ExecutorMode::Deterministic,
            euc_ecs::ExecutorMode::Parallel,
        ] {
            world.set_executor(mode);
            in_waves(world);
        }
    };
    // Animation installed last, as the harness does.
    let (mut h, _) = animated(0, GRAPH);
    order(&mut h.world);
    // A system added later between the step and sync out, as netcode's server step is.
    h.world.add_system_between(
        euc_physics::STEP,
        euc_physics::SYNC_OUT,
        euc_ecs::SystemDesc {
            name: "test.after_step",
            reads: &[],
            writes: &[],
        },
        |_| {},
    );
    order(&mut h.world);
    // Animation installed first, before physics and gameplay.
    let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    AnimationPlugin::default().install(&mut world);
    euc_physics::PhysicsPlugin::new(euc_physics::PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    GameplayPlugin::default().install(&mut world).unwrap();
    order(&mut world);
}

/// ANIM-21: a pawn that starts walking on tick T has a non-zero `speed` in the graph that
/// evaluates on tick T.
#[test]
fn a_pawn_that_starts_walking_has_speed_on_that_tick() {
    let (mut h, pawn) = animated(0, GRAPH);
    for _ in 0..10 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    let speed = |h: &TraversalHarness| match h
        .world
        .get::<AnimGraphInstance>(pawn)
        .unwrap()
        .param("speed")
    {
        Some(ParamValue::Float(v)) => v,
        other => panic!("speed {other:?}"),
    };
    assert_eq!(speed(&h), 0.0);
    h.step(MoveIntent::forward_at(FACE_PLUS_X));
    let v = h.movement().unwrap().velocity;
    let moving = (v.x * v.x + v.z * v.z).sqrt();
    assert!(moving > 0.0, "the pawn did not start moving");
    assert_eq!(speed(&h), moving);
}
