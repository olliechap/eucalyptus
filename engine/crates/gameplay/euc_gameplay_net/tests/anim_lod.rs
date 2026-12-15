//! ANIM-18: a client sets the animation LOD viewer from its active camera, and its predicted
//! pawn evaluates at Full whatever its distance, while a remote pawn as far away drops a rate.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::{
    AnimClip, AnimGraph, AnimGraphInstance, AnimLod, AnimLodPin, AnimLodState, AnimLodViewer,
    AnimationPlugin, BoundGraph, RootMotionDelta, Skeleton,
};
use euc_ecs::{Entity, SystemDesc, With, World};
use euc_gameplay::camera::{CameraMode, CameraRig, CameraView};
use euc_gameplay_net::NetPawn;
use euc_math::{Quat, Vec3};
use euc_netcode::Predicted;
use euc_replication::Owner;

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

/// The game's part on the client: every replicated pawn gets a graph that always makes root
/// motion. Networked animation (`NetAnimPlugin`) is not installed, so only ANIM-18's system
/// pins the predicted pawn.
fn give_graphs(world: &mut World) {
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(world)
        .collect();
    pawns.sort_by_key(|e| e.to_bits());
    for p in pawns {
        if world.get::<AnimGraphInstance>(p).is_none() {
            let _ = world.insert(p, AnimGraphInstance::new(rooted()));
        }
    }
}

fn client(world: &mut World) {
    AnimationPlugin::default().install(world);
    world.add_system_before(
        euc_animation::EVALUATE,
        SystemDesc {
            name: "test.give_graphs",
            reads: &[],
            writes: &[euc_animation::ANIM_ACCESS],
        },
        give_graphs,
    );
    // Graphs land after the LOD pins, last before the evaluation (ECS-12e).
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &[
            euc_gameplay::ANIM_LOD_PIN,
            euc_gameplay_net::ANIM_LOD_PIN,
            "test.give_graphs",
        ],
    );
}

fn still(_: u64) -> &'static [&'static str] {
    &[]
}

#[test]
fn a_predicted_pawn_stays_at_full_while_a_remote_as_far_drops_to_half() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            script: still,
            client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let own = scene.own_pawn(0).unwrap();
    let remote = {
        let mut w = scene.clients[0].world.lock().unwrap();
        w.query_filtered::<Entity, With<NetPawn>>()
            .iter(&w)
            .find(|e| *e != own)
            .unwrap()
    };
    // A camera 20 m above the predicted pawn: past `anim.lod_distances_m.full` (8 m) and within
    // `half` (25 m) for both pawns, which stand 6 m apart.
    let camera = {
        let mut w = scene.clients[0].world.lock().unwrap();
        let e = w.spawn();
        let at = euc_physics::drawn_transform(&w, own).unwrap().position;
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
        e
    };
    let (mut own_moves, mut remote_moves, mut ticks) = (0, 0, 0);
    for _ in 0..40 {
        scene.frame();
        let w = scene.clients[0].world.lock().unwrap();
        assert!(w.get::<Predicted>(own).is_some());
        let viewer = w
            .resource::<AnimLodViewer>()
            .expect("the client sets a viewer");
        assert_eq!(viewer.0, w.get::<CameraView>(camera).unwrap().position);
        let moved = |e: Entity| {
            w.get::<RootMotionDelta>(e)
                .is_some_and(|d| *d != RootMotionDelta::default())
        };
        assert!(
            w.get::<AnimLodState>(own).is_none(),
            "the predicted pawn left Full"
        );
        assert_eq!(
            w.get::<AnimLodState>(remote).map(|s| s.lod),
            Some(AnimLod::Half),
            "the remote pawn is not at Half"
        );
        ticks += 1;
        own_moves += usize::from(moved(own));
        remote_moves += usize::from(moved(remote));
    }
    // The predicted pawn makes its root motion every tick, as the server does; the remote one
    // on every 2nd.
    assert_eq!(
        own_moves, ticks,
        "root motion on {own_moves} of {ticks} ticks"
    );
    assert!(
        remote_moves * 2 <= ticks + 1 && remote_moves * 2 + 1 >= ticks,
        "remote root motion on {remote_moves} of {ticks} ticks"
    );
}

fn view_at(at: euc_math::WorldPos) -> CameraView {
    CameraView {
        position: at,
        rotation: Quat::IDENTITY,
        fov_deg: 70.0,
        mode: CameraMode::ThirdPerson,
    }
}

/// N4: the rig that follows the predicted pawn is the viewer, ahead of a camera earlier in
/// entity order; a game's own pin is never taken over or removed; the crate's pin goes when
/// prediction stops; and with no camera the viewer goes.
#[test]
fn the_viewer_follows_the_predicted_pawns_rig_and_pins_come_and_go_with_prediction() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            script: still,
            client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let own = scene.own_pawn(0).unwrap();
    let other = scene.own_pawn(1).unwrap();
    // On client 0: a bare camera first, then a rig that follows the predicted pawn.
    let (fallback, rig) = {
        let mut w = scene.clients[0].world.lock().unwrap();
        let fallback = w.spawn();
        w.insert(
            fallback,
            view_at(euc_math::WorldPos::ORIGIN.offset(Vec3::new(500.0, 500.0, 500.0))),
        )
        .unwrap();
        let rig = w.spawn();
        let at = euc_physics::drawn_transform(&w, own).unwrap().position;
        w.insert(
            rig,
            CameraRig {
                target: Some(own),
                ..CameraRig::default()
            },
        )
        .unwrap();
        w.insert(rig, view_at(at)).unwrap();
        assert!(fallback.to_bits() < rig.to_bits());
        (fallback, rig)
    };
    // On client 1: the game pins its own predicted pawn at Half over the crate's pin.
    scene.frames(2);
    {
        let mut w = scene.clients[1].world.lock().unwrap();
        assert_eq!(w.get::<AnimLodPin>(other), Some(&AnimLodPin(AnimLod::Full)));
        w.insert(other, AnimLodPin(AnimLod::Half)).unwrap();
    }
    scene.frames(4);
    {
        let w = scene.clients[0].world.lock().unwrap();
        let viewer = w.resource::<AnimLodViewer>().expect("a viewer").0;
        assert_eq!(viewer, w.get::<CameraView>(rig).unwrap().position);
        assert_ne!(viewer, w.get::<CameraView>(fallback).unwrap().position);
        assert_eq!(w.get::<AnimLodPin>(own), Some(&AnimLodPin(AnimLod::Full)));
        let w1 = scene.clients[1].world.lock().unwrap();
        assert_eq!(
            w1.get::<AnimLodPin>(other),
            Some(&AnimLodPin(AnimLod::Half))
        );
    }
    // The server takes both pawns from their owners: prediction stops on both clients.
    {
        let mut w = scene.server_world.lock().unwrap();
        for &p in &scene.pawns {
            w.remove::<Owner>(p).unwrap();
        }
    }
    scene.frames(10);
    {
        let w = scene.clients[0].world.lock().unwrap();
        assert!(w.get::<Predicted>(own).is_none(), "client 0 still predicts");
        assert!(w.get::<AnimLodPin>(own).is_none(), "the crate's pin stayed");
        // The rig still follows the pawn, now remote; with no predicted pawn it is the
        // first camera in entity order.
        let viewer = w.resource::<AnimLodViewer>().expect("a viewer").0;
        assert_eq!(viewer, w.get::<CameraView>(fallback).unwrap().position);
        let w1 = scene.clients[1].world.lock().unwrap();
        assert!(
            w1.get::<Predicted>(other).is_none(),
            "client 1 still predicts"
        );
        assert_eq!(
            w1.get::<AnimLodPin>(other),
            Some(&AnimLodPin(AnimLod::Half)),
            "the game's pin was removed"
        );
    }
    // No camera: no viewer.
    {
        let mut w = scene.clients[0].world.lock().unwrap();
        w.despawn(fallback).unwrap();
        w.despawn(rig).unwrap();
    }
    scene.frame();
    let w = scene.clients[0].world.lock().unwrap();
    assert!(w.resource::<AnimLodViewer>().is_none(), "the viewer stayed");
}

/// ANIM-22 changed this contract: an offline world (no `GameplayNetPlugin`) gets a viewer from
/// its camera, as `GameplayPlugin` gives every world a `CameraLodViewer`, and its simulation
/// still cannot depend on where the camera is: a pawn `gameplay.movement` steps is pinned at
/// Full and makes its root motion every tick, 20 m from the camera.
#[test]
fn an_offline_world_with_a_camera_gets_a_viewer_and_pins_its_pawns() {
    let (mut world, course) = game_world(None);
    AnimationPlugin::default().install(&mut world);
    let (_, pawn) = euc_gameplay::spawn_player(
        &mut world,
        euc_gameplay::PlayerId(1),
        euc_gameplay::ControllerKind::Bot,
        euc_gameplay::MovementParams::default(),
        course.ladder,
        0.0,
    )
    .unwrap();
    world
        .insert(pawn, AnimGraphInstance::new(rooted()))
        .unwrap();
    let rig = world.spawn();
    world.insert(rig, CameraRig::default()).unwrap();
    let at = course.ladder.offset(Vec3::new(0.0, 20.0, 0.0));
    world.insert(rig, view_at(at)).unwrap();
    assert!(world.resource::<euc_gameplay::CameraLodViewer>().is_some());
    let mut moves = 0;
    for _ in 0..12 {
        world.run_schedule();
        assert_eq!(
            world.resource::<AnimLodViewer>().map(|v| v.0),
            Some(world.get::<CameraView>(rig).unwrap().position),
            "the offline world has no viewer at its camera"
        );
        assert_eq!(
            world.get::<AnimLodPin>(pawn),
            Some(&AnimLodPin(AnimLod::Full))
        );
        assert!(
            world.get::<AnimLodState>(pawn).is_none(),
            "the pawn left Full"
        );
        moves += usize::from(
            world
                .get::<RootMotionDelta>(pawn)
                .is_some_and(|d| *d != RootMotionDelta::default()),
        );
    }
    assert_eq!(moves, 12, "root motion on {moves} of 12 ticks");
}

/// ANIM-22 B2: a server world, dedicated or listen, never gets a viewer, even with a camera in
/// it, and `euc_gameplay`'s offline pins stand down there.
#[test]
fn a_server_world_with_a_camera_gets_no_viewer() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: still,
            client,
            server: |world, _, _| AnimationPlugin::default().install(world),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let npc = {
        let mut w = scene.server_world.lock().unwrap();
        let rig = w.spawn();
        w.insert(rig, CameraRig::default()).unwrap();
        w.insert(
            rig,
            view_at(euc_math::WorldPos::ORIGIN.offset(Vec3::new(0.0, 20.0, 0.0))),
        )
        .unwrap();
        // A character with a hit zone, which an offline world would pin at Full.
        let npc = w.spawn();
        w.insert(
            npc,
            euc_physics::WorldTransform::at(euc_math::WorldPos::ORIGIN),
        )
        .unwrap();
        w.insert(npc, AnimGraphInstance::new(rooted())).unwrap();
        let zone = w.spawn();
        w.insert(
            zone,
            euc_gameplay::HitZoneCollider {
                owner: npc,
                zone: euc_gameplay::HitZone::Head,
            },
        )
        .unwrap();
        npc
    };
    scene.frames(6);
    let w = scene.server_world.lock().unwrap();
    assert!(
        w.get::<AnimLodPin>(npc).is_none(),
        "the server pinned a character"
    );
    assert!(w.resource::<euc_gameplay::NetworkedAnimLod>().is_some());
    assert!(w.resource::<euc_gameplay::CameraLodViewer>().is_none());
    assert!(w.resource::<AnimLodViewer>().is_none());
    for &p in &scene.pawns {
        assert!(w.get::<AnimLodPin>(p).is_none(), "the server pinned a pawn");
    }
    let c = scene.clients[0].world.lock().unwrap();
    assert!(c.resource::<euc_gameplay::CameraLodViewer>().is_some());
}

/// GAME-56: a server world with `GameplayNetPlugin` installed before `GameplayPlugin` never
/// gets a viewer either: `GameplayPlugin` gives a world already marked networked no
/// `CameraLodViewer`, so nothing writes an `AnimLodViewer` from its camera, and the offline pins
/// stand down.
#[test]
fn a_server_world_that_installs_gameplay_net_first_gets_no_viewer() {
    let mut world = World::new(euc_ecs::WorldDesc::default());
    euc_physics::PhysicsPlugin::new(physics_desc())
        .install(&mut world)
        .unwrap();
    plugin(euc_gameplay_net::NetSide::Server).install(&mut world);
    let params = euc_gameplay::MovementParams::default();
    let (builder, course) = euc_gameplay::harness::standard_course(&params);
    euc_gameplay::GameplayPlugin {
        respawn: euc_gameplay::RespawnRules {
            kill_height: course.kill_height,
        },
    }
    .install(&mut world)
    .unwrap();
    AnimationPlugin::default().install(&mut world);
    builder.spawn(&mut world);
    assert!(world.resource::<euc_gameplay::NetworkedAnimLod>().is_some());
    assert!(
        world.resource::<euc_gameplay::CameraLodViewer>().is_none(),
        "GameplayPlugin gave a networked server a viewer"
    );
    let (_, pawn) = euc_gameplay::spawn_player(
        &mut world,
        euc_gameplay::PlayerId(1),
        euc_gameplay::ControllerKind::Bot,
        params,
        course.ladder,
        0.0,
    )
    .unwrap();
    world
        .insert(pawn, AnimGraphInstance::new(rooted()))
        .unwrap();
    let rig = world.spawn();
    world.insert(rig, CameraRig::default()).unwrap();
    world
        .insert(
            rig,
            view_at(course.ladder.offset(Vec3::new(0.0, 20.0, 0.0))),
        )
        .unwrap();
    for _ in 0..6 {
        world.run_schedule();
    }
    assert!(world.resource::<euc_gameplay::CameraLodViewer>().is_none());
    assert!(
        world.resource::<AnimLodViewer>().is_none(),
        "the server wrote a viewer from its camera"
    );
    assert!(
        world.get::<AnimLodPin>(pawn).is_none(),
        "the offline pins did not stand down"
    );
}
