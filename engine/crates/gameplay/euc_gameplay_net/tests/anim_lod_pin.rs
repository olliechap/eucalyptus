//! The client's LOD pin on predicted pawns (ANIM-18, re-review of PR #695): the system that
//! pins them runs before `anim.evaluate`, and a game's own pin on a predicted pawn stands. A
//! pawn whose graph prediction steps (`AnimExternalStep`, ANIM-20) is posed at Full whatever
//! its pin; any other predicted pawn evaluates at the rate the game pinned.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::{
    AnimClip, AnimExternalStep, AnimGraph, AnimGraphInstance, AnimLod, AnimLodPin, AnimLodState,
    AnimationPlugin, BoundGraph, Skeleton, EVALUATE,
};
use euc_ecs::{Entity, SystemDesc, With, World};
use euc_gameplay::camera::{CameraMode, CameraView};
use euc_gameplay_net::{NetAnimLibrary, NetPawn, ANIM_LOD_PIN};
use euc_math::{Quat, Vec3};
use euc_netcode::Predicted;
use euc_replication::ReplicationRegistry;

const ROOTED: &str = r#"(
    version: 1,
    name: "rooted",
    nodes: [(name: "step", node: Clip((clip: "step", root_motion: true)))],
    root: "step",
)"#;

fn rooted() -> Arc<BoundGraph> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips: BTreeMap<String, Arc<AnimClip>> = [biped_cycle("step", 1.0, 0.3, 1.0)]
        .iter()
        .map(|c| {
            (
                c.name.clone(),
                Arc::new(AnimClip::from_ir(c, &skel).unwrap()),
            )
        })
        .collect();
    AnimGraph::from_ron(ROOTED)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap()
}

/// The wave of the client's schedule a system runs in.
fn wave_of(world: &World, name: &str) -> usize {
    let graph = world.system_graph_json();
    let waves = &graph[graph.find("\"waves\":").unwrap()..];
    let at = waves
        .find(&format!("\"{name}\""))
        .unwrap_or_else(|| panic!("{name} is not scheduled"));
    waves[..at].matches('[').count()
}

/// Every replicated pawn gets the local root-motion graph; the client's own pawn also gets
/// the game's own pin at Half. No networked animation, so nothing steps the graph but
/// `anim.evaluate`.
fn local_graphs(world: &mut World) {
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(world)
        .collect();
    pawns.sort_by_key(|e| e.to_bits());
    for p in pawns {
        if world.get::<AnimGraphInstance>(p).is_none() {
            let _ = world.insert(p, AnimGraphInstance::new(rooted()));
        }
        if world.get::<Predicted>(p).is_some() && world.get::<AnimLodPin>(p).is_none() {
            let _ = world.insert(p, AnimLodPin(AnimLod::Half));
        }
    }
}

fn local_client(world: &mut World) {
    AnimationPlugin::default().install(world);
    world.add_system_before(
        EVALUATE,
        SystemDesc {
            name: "test.local_graphs",
            reads: &[],
            writes: &[euc_animation::ANIM_ACCESS],
        },
        local_graphs,
    );
    // Graphs land after the LOD pins, last before the evaluation (ECS-12e).
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &[
            euc_gameplay::ANIM_LOD_PIN,
            euc_gameplay_net::ANIM_LOD_PIN,
            "test.local_graphs",
        ],
    );
}

/// A camera 20 m above `pawn`: past `anim.lod_distances_m.full` (8 m), within `half` (25 m).
fn camera_above(scene: &Scene, pawn: Entity) {
    let mut w = scene.clients[0].world.lock().unwrap();
    let e = w.spawn();
    let at = euc_physics::drawn_transform(&w, pawn).unwrap().position;
    w.insert(
        e,
        CameraView {
            position: at.offset(Vec3::new(0.0, 20.0, 0.0)),
            rotation: Quat::IDENTITY,
            fov_deg: 70.0,
            mode: CameraMode::ThirdPerson,
        },
    )
    .unwrap();
}

#[test]
fn the_lod_pin_runs_before_anim_evaluate() {
    let scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            client: local_client,
            ..Setup::pawn()
        },
    );
    let w = scene.clients[0].world.lock().unwrap();
    let (pin, evaluate) = (wave_of(&w, ANIM_LOD_PIN), wave_of(&w, EVALUATE));
    assert!(
        pin < evaluate,
        "the LOD pin in wave {pin}, anim.evaluate in {evaluate}"
    );
}

/// Without networked animation the game's Half pin on the predicted pawn stands, and the pawn
/// evaluates at Half: the engine neither replaces the pin nor removes it.
#[test]
fn a_games_own_pin_on_a_predicted_pawn_stands() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            client: local_client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let own = scene.own_pawn(0).unwrap();
    camera_above(&scene, own);
    for _ in 0..20 {
        scene.frame();
        let w = scene.clients[0].world.lock().unwrap();
        assert!(w.get::<Predicted>(own).is_some());
        assert_eq!(w.get::<AnimLodPin>(own), Some(&AnimLodPin(AnimLod::Half)));
        assert!(w.get::<AnimExternalStep>(own).is_none());
        assert_eq!(
            w.get::<AnimLodState>(own).map(|s| s.lod),
            Some(AnimLod::Half),
            "the game's pin was not applied"
        );
    }
}

fn net_server(world: &mut World, _reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = net_pawn_root_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
}

/// The game's own pin at Half, on the client's pawn once networked animation gave it a graph.
fn pin_half(world: &mut World) {
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, (With<Predicted>, With<AnimGraphInstance>)>()
        .iter(world)
        .collect();
    pawns.sort_by_key(|e| e.to_bits());
    for p in pawns {
        if world.get::<AnimLodPin>(p).is_none() {
            let _ = world.insert(p, AnimLodPin(AnimLod::Half));
        }
    }
}

fn net_client(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![net_pawn_root_graph()]));
    world.add_system_before(
        EVALUATE,
        SystemDesc {
            name: "test.pin_half",
            reads: &[],
            writes: &[euc_animation::ANIM_ACCESS],
        },
        pin_half,
    );
    // The game's pin is the last word before the evaluation (ECS-12e).
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &[
            euc_gameplay_net::ANIM_LOD_PIN,
            euc_gameplay_net::ANIM_FROM_MIRRORS,
            euc_gameplay_net::ANIM_RELEASE,
            euc_gameplay_net::FOLLOW_ANIM,
            euc_gameplay_net::FOLLOW_SEATS,
            "test.pin_half",
        ],
    );
}

/// With networked animation the pawn's graph is stepped by prediction: the game's Half pin
/// still stands, and `anim.evaluate` poses the pawn at Full every tick.
#[test]
fn a_pawn_prediction_steps_is_posed_at_full_under_a_games_pin() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            anim: true,
            script: |_| &[],
            server: net_server,
            client: net_client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(30);
    let own = scene.own_pawn(0).unwrap();
    camera_above(&scene, own);
    for _ in 0..20 {
        scene.frame();
        let w = scene.clients[0].world.lock().unwrap();
        assert!(w.get::<AnimExternalStep>(own).is_some());
        assert_eq!(w.get::<AnimLodPin>(own), Some(&AnimLodPin(AnimLod::Half)));
        assert!(
            w.get::<AnimLodState>(own).is_none(),
            "a pawn prediction steps left Full"
        );
    }
}
