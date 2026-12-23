//! ANIM-08 part 2: networked animation in a full session. The server's pawns play
//! `NET_PAWN_GRAPH` from their movement; clients get each pawn's `NetAnim` and
//! `NetAnimGraph` and follow remote pawns from the drawn state. The owner's own pawn is
//! predicted (ANIM-20b): `tests/anim_predict.rs`.

mod common;

use std::sync::Arc;

use common::*;
use euc_animation::{AnimGraphInstance, ParamValue, RootMotionDelta};
use euc_ecs::{Entity, World};
use euc_gameplay::{CharacterMovement, MovementVolume, RootMotion};
use euc_gameplay_net::{NetAnim, NetAnimLibrary};
use euc_math::Vec3;
use euc_physics::{Collider, ShapeRef, WorldTransform};
use euc_replication::ReplicationRegistry;

fn server(world: &mut World, _reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = net_pawn_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
}

fn client(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![net_pawn_graph()]));
}

/// [`server`] with the root-motion pawn graph, whose lunge moves and turns the root.
fn server_root(world: &mut World, _reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = euc_gameplay_net::harness::net_pawn_root_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
}

/// [`server_root`] for a scene without networked animation: the pawns still animate.
fn server_root_plain(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    euc_animation::AnimationPlugin::default().install(world);
    server_root(world, reg, pawns);
}

fn client_root(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![
        euc_gameplay_net::harness::net_pawn_root_graph(),
    ]));
}

fn setup() -> Setup {
    Setup {
        anim: true,
        server,
        client,
        ..Setup::pawn()
    }
}

/// A remote pawn plays what the server plays: it is driven by the state drawn for it, so it
/// passes through the same machine states (crouch, air) and crossfades into each.
#[test]
fn a_remote_pawn_follows_the_servers_states() {
    let mut scene = Scene::with(2, CLEAN, false, setup());
    scene.connect_and_own();
    let pawn = scene.pawns[0];
    let remote = {
        let own = scene.own_pawn(1).unwrap();
        let mut w = scene.clients[1].world.lock().unwrap();
        w.query_filtered::<Entity, euc_ecs::With<NetAnim>>()
            .iter(&w)
            .find(|e| *e != own)
            .unwrap()
    };
    let (mut server_states, mut remote_states) = (Vec::new(), Vec::new());
    let mut faded = 0;
    for _ in 0..SCRIPT {
        scene.frame();
        let s = scene.server_world.lock().unwrap();
        let st = s.get::<AnimGraphInstance>(pawn).unwrap().state(0).unwrap();
        if server_states.last() != Some(&st) {
            server_states.push(st);
        }
        drop(s);
        let w = scene.clients[1].world.lock().unwrap();
        let i = w.get::<AnimGraphInstance>(remote).unwrap();
        assert!(i.is_driven());
        let rt = i.state(0).unwrap();
        if remote_states.last() != Some(&rt) {
            remote_states.push(rt);
            if i.crossfade_weight(0) < 1.0 {
                faded += 1;
            }
        }
    }
    println!("server {server_states:?}, remote {remote_states:?}");
    assert!(server_states.len() >= 4, "{server_states:?}");
    assert_eq!(remote_states, server_states);
    assert_eq!(faded, remote_states.len() - 1);
}

/// R8: networked animation is opt-in, and both ends must opt in: a server that registers it
/// and a client that does not have different replication schemas, and the connection is
/// refused.
#[test]
fn a_connection_is_refused_when_only_the_server_registers_it() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            anim_server_only: true,
            ..setup()
        },
    );
    let why = scene.try_connect_and_own().unwrap_err();
    println!("{why}");
    assert!(scene.conn(0).is_none());
    // Both ends registering it connects.
    let mut scene = Scene::with(1, CLEAN, false, setup());
    scene.try_connect_and_own().unwrap();
}

/// R2, R8, and ANIM-20b R12: a networked pawn moves by root motion only while prediction steps
/// its graph (an owned pawn with networked animation), where the owner predicts it too. Without
/// networked animation an owned pawn has none, and without an owner (gameplay's movement steps
/// it on the server only) no pawn has any: root motion there would pile up or land on the
/// server alone.
#[test]
fn networked_pawns_move_by_root_motion_only_when_predicted() {
    for anim in [true, false] {
        let mut scene = Scene::with(
            1,
            CLEAN,
            false,
            Setup {
                anim,
                script: |_| &[],
                server: if anim { server_root } else { server_root_plain },
                client: client_root,
                ..setup()
            },
        );
        scene.connect_and_own();
        scene.frames(30);
        let pawn = scene.pawns[0];
        let at = |scene: &Scene| {
            let s = scene.server_world.lock().unwrap();
            s.get::<euc_physics::WorldTransform>(pawn).unwrap().position
        };
        let yaw = |scene: &Scene| {
            let s = scene.server_world.lock().unwrap();
            s.get::<euc_gameplay_net::NetPawn>(pawn).unwrap().yaw
        };
        let lunge = |scene: &mut Scene| {
            let start = at(scene);
            let facing = yaw(scene);
            scene
                .server_world
                .lock()
                .unwrap()
                .get_mut::<AnimGraphInstance>(pawn)
                .unwrap()
                .play_montage("lunge")
                .unwrap();
            let mut lunged = false;
            for _ in 0..40 {
                scene.frame();
                let s = scene.server_world.lock().unwrap();
                // The graph does make root motion.
                lunged |= s.get::<AnimGraphInstance>(pawn).unwrap().root_motion()
                    != RootMotionDelta::default();
                // Gameplay's own root motion path never holds any for a networked pawn.
                let held = s.get::<RootMotion>(pawn).copied().unwrap_or_default();
                assert_eq!(
                    held.displacement,
                    Vec3::ZERO,
                    "anim {anim}: root motion held"
                );
            }
            assert!(lunged, "anim {anim}: the lunge made no root motion");
            (
                at(scene).relative_to(start).length(),
                (yaw(scene) - facing).abs(),
            )
        };
        // Owned: the prediction step moves and turns it, by the lunge only with networked
        // animation. The lunge turns the root by half a radian over its second.
        let (moved, turned) = lunge(&mut scene);
        if anim {
            assert!(moved > 0.5, "anim {anim}: the owned pawn moved {moved} m");
            assert!(
                turned > 0.2,
                "anim {anim}: the owned pawn turned {turned} rad"
            );
        } else {
            assert!(moved < 1e-3, "anim {anim}: the owned pawn moved {moved} m");
            assert!(
                turned < 1e-3,
                "anim {anim}: the owned pawn turned {turned} rad"
            );
        }
        // The owner leaves: gameplay's movement steps it on the server, with no root motion.
        let _ = scene
            .server_world
            .lock()
            .unwrap()
            .remove::<euc_replication::Owner>(pawn);
        scene.frames(30);
        let (moved, turned) = lunge(&mut scene);
        assert!(moved < 1e-3, "anim {anim}: the bot moved {moved} m");
        assert!(turned < 1e-3, "anim {anim}: the bot turned {turned} rad");
    }
}

/// R11 S2: the server evaluates its graphs after the physics step and netcode's pawn step, so
/// a tick's animation reads that tick's movement. ANIM-21 orders every world so (`anim.evaluate`
/// after `physics.sync_out`); this server no longer has an anchor of its own. The schedule's
/// waves are its run order.
#[test]
fn the_server_evaluates_after_the_tick_moves() {
    let scene = Scene::with(1, CLEAN, false, setup());
    let w = scene.server_world.lock().unwrap();
    let graph = w.system_graph_json();
    let waves = &graph[graph.find("\"waves\":").unwrap()..];
    let wave_of = |name: &str| {
        let at = waves
            .find(&format!("\"{name}\""))
            .unwrap_or_else(|| panic!("{name} is not scheduled"));
        waves[..at].matches('[').count()
    };
    let (sync_out, step, params, evaluate) = (
        wave_of(euc_physics::SYNC_OUT),
        wave_of(euc_netcode::SERVER_AFTER),
        wave_of(euc_gameplay_net::ANIM_FROM_MIRRORS),
        wave_of(euc_animation::EVALUATE),
    );
    assert!(
        sync_out < evaluate && step < params && params < evaluate,
        "sync_out {sync_out}, server step {step}, params {params}, evaluate {evaluate}"
    );
}

/// GAME-71: a pawn a river carries stands still to its graph, wherever that graph runs.
#[test]
fn a_carried_pawn_does_not_walk_on_the_spot() {
    fn river(world: &mut World) {
        let e = world.spawn();
        let at = euc_math::WorldPos(euc_math::DVec3::new(0.0, 2.0, 10.0));
        world.insert(e, WorldTransform::at(at)).unwrap();
        let everywhere = ShapeRef::cuboid(Vec3::new(40.0, 5.0, 40.0));
        world.insert(e, Collider::sensor(everywhere)).unwrap();
        world
            .insert(
                e,
                MovementVolume {
                    flow: Vec3::new(1.0, 0.0, 0.0),
                    ..MovementVolume::default()
                },
            )
            .unwrap();
    }
    fn river_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
        server(world, reg, pawns);
        river(world);
    }
    fn river_client(world: &mut World) {
        client(world);
        river(world);
    }
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            server: river_server,
            client: river_client,
            script: |_| &[],
            ..setup()
        },
    );
    scene.connect_and_own();
    scene.frames(120);
    let mut worlds = vec![Arc::clone(&scene.server_world)];
    worlds.extend(scene.clients.iter().map(|c| Arc::clone(&c.world)));
    for world in worlds {
        let mut w = world.lock().unwrap();
        let pawns: Vec<Entity> = w
            .query_filtered::<Entity, euc_ecs::With<AnimGraphInstance>>()
            .iter(&w)
            .collect();
        assert_eq!(pawns.len(), 2);
        for e in pawns {
            let v = w.get::<CharacterMovement>(e).unwrap().velocity;
            assert!((v.x - 1.0).abs() < 0.02, "{v:?}");
            let speed = w.get::<AnimGraphInstance>(e).unwrap().param("speed");
            assert!(
                matches!(speed, Some(ParamValue::Float(s)) if s.abs() < 0.05),
                "{speed:?}"
            );
        }
    }
}
