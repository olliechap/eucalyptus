//! Surfaces, volumes and pushes on a predicted pawn (GAME-67, GAME-68): a server and an owner
//! that hold the same level mispredict nothing, a server's impulse reaches the owner as a
//! correction, and the motion record does not read any of it as the pawn's own speed.

mod common;

use common::*;
use euc_ecs::{Entity, With, World};
use euc_gameplay::harness::wp;
use euc_gameplay::{
    CharacterMovement, MovementPush, MovementVolume, SurfaceMovement, SurfaceResponse,
};
use euc_gameplay_net::{NetMode, NetPawn, NetSide};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{Predicted, PredictedComponent, Prediction, ServerMotion};
use euc_physics::{Collider, ShapeRef, SurfaceType, WorldTransform};
use euc_replication::ReplicationRegistry;

fn volume(world: &mut World, min: WorldPos, max: WorldPos, volume: MovementVolume) {
    let half = max.relative_to(min) * 0.5;
    let e = world.spawn();
    world
        .insert(e, WorldTransform::at(min.offset(half)))
        .unwrap();
    world
        .insert(e, Collider::sensor(ShapeRef::cuboid(half)))
        .unwrap();
    world.insert(e, volume).unwrap();
}

/// Lane C (z 12, x from 0) with every floor slippery and springy, a river across it and a pad.
fn level(world: &mut World) {
    let mut surfaces = SurfaceMovement::new();
    let slick = SurfaceResponse {
        grip: Some(12.0),
        bounce: 0.6,
        ..SurfaceResponse::default()
    };
    surfaces.set(SurfaceType(0), slick).unwrap();
    world.insert_resource(surfaces);
    volume(
        world,
        wp(1.0, -0.5, -20.0),
        wp(4.0, 1.0, 30.0),
        MovementVolume {
            flow: Vec3::new(0.0, 0.0, -1.5),
            speed: 0.6,
            full_depth_m: 1.2,
            ..MovementVolume::default()
        },
    );
    volume(
        world,
        wp(6.0, 0.0, -20.0),
        wp(7.0, 0.2, 30.0),
        MovementVolume {
            launch: Vec3::new(0.0, 7.0, 0.0),
            ..MovementVolume::default()
        },
    );
}

fn server_level(world: &mut World, _: &ReplicationRegistry, _: &[Entity]) {
    level(world);
}

fn walk(t: u64) -> &'static [&'static str] {
    match t {
        0..200 => &["move_forward"],
        _ => &[],
    }
}

fn idle(_: u64) -> &'static [&'static str] {
    &[]
}

#[test]
fn an_owner_predicts_ice_rivers_pads_and_bounces() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: walk,
            server: server_level,
            client: level,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let start = script_start(&scene);
    scene.frames(400);
    assert_eq!(scene.rollbacks(0), 0, "a clean link mispredicts nothing");
    let shared = scene.shared_ticks(0);
    assert!(shared.len() >= 300, "{} shared ticks", shared.len());
    for (tick, (cp, cm, _), (sp, sm, _)) in &shared {
        assert!(NetPawn::matches(cp, sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
    }
    // The script met all of it: carried downstream, thrown up, and thrown back up on landing.
    let server: Vec<NetPawn> = shared
        .iter()
        .filter(|(tick, ..)| *tick >= start)
        .map(|(_, _, s)| s.0)
        .collect();
    assert!(server.iter().any(|p| p.vz < -0.8), "no river");
    assert!(server.iter().any(|p| p.vy > 6.5), "no launch");
    let bounced = server
        .windows(2)
        .any(|w| w[0].vy < -4.0 && w[1].vy > 3.0 && w[1].mode == NetMode::Falling);
    assert!(bounced, "no bounce");
}

#[test]
fn a_server_impulse_reaches_the_owner_and_a_clients_own_does_nothing() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: idle,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(60);
    let push = MovementPush {
        impulse: Vec3::new(0.0, 5.0, 0.0),
        ..MovementPush::default()
    };
    let own = scene.own_pawn(0).unwrap();
    let up = |scene: &Scene| {
        let w = scene.clients[0].world.lock().unwrap();
        w.get::<NetPawn>(own).unwrap().y
    };
    let rest = up(&scene);
    scene.clients[0]
        .world
        .lock()
        .unwrap()
        .insert(own, push)
        .unwrap();
    scene.frames(20);
    assert_eq!(scene.rollbacks(0), 0);
    assert_eq!(up(&scene), rest);

    let p = scene.pawns[0];
    let stamp = |scene: &Scene| {
        let w = scene.server_world.lock().unwrap();
        w.get::<ServerMotion>(p).unwrap().discontinuity_tick
    };
    let before = stamp(&scene);
    scene.server_world.lock().unwrap().insert(p, push).unwrap();
    let mut top = rest;
    for _ in 0..40 {
        scene.frame();
        top = top.max(up(&scene));
    }
    // 5²/2g is 1.27 m.
    assert!((1.1..1.4).contains(&(top - rest)), "{top} from {rest}");
    assert!(scene.rollbacks(0) >= 1);
    // Stamped for the whole flight, not only the tick of the impulse.
    let flying = stamp(&scene);
    assert!(flying > before.map(|t| t + 20), "{before:?} {flying:?}");
    // Landed: the pawn's motion is its own again.
    scene.frames(60);
    let landed = stamp(&scene);
    scene.frames(10);
    assert_eq!(stamp(&scene), landed);
    for (tick, (cp, _, _), (sp, _, _)) in scene.shared_ticks(0).iter().rev().take(30) {
        assert!(NetPawn::matches(cp, sp), "tick {tick}: {cp:?} {sp:?}");
    }
}

/// A wind that swings with the tick and grows along the lane, set for every tick simulated.
fn wind(p: &mut Prediction, _: NetSide) {
    p.add_system("test.wind", |world, cx| {
        let pawns: Vec<Entity> = world
            .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
            .iter(world)
            .collect();
        for e in pawns {
            let along = world.get::<NetPawn>(e).unwrap().feet().0.x as f32;
            let mut push = world.get::<MovementPush>(e).copied().unwrap_or_default();
            // The impulse stays: it is the server's to set.
            let gust = euc_math::det::sin(cx.tick as f32 * 0.2);
            push.flow = Vec3::new(0.0, 0.0, gust * (1.0 + 0.1 * along));
            world.insert(e, push).unwrap();
        }
    });
}

#[test]
fn a_wind_set_for_each_tick_is_predicted_through_a_rollback() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: walk,
            before_predict: Some(wind),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(60);
    assert_eq!(scene.rollbacks(0), 0, "the wind itself is predicted");
    let p = scene.pawns[0];
    {
        let mut w = scene.server_world.lock().unwrap();
        let mut push = *w.get::<MovementPush>(p).unwrap();
        push.impulse = Vec3::new(0.0, 4.0, 0.0);
        w.insert(p, push).unwrap();
    }
    scene.frames(60);
    // One for the impulse, and the ticks it re-simulated had the wind they first had.
    assert_eq!(scene.rollbacks(0), 1);
    let shared = scene.shared_ticks(0);
    for (tick, (cp, _, _), (sp, _, _)) in shared.iter().rev().take(40) {
        assert!(NetPawn::matches(cp, sp), "tick {tick}: {cp:?} {sp:?}");
    }
    assert!(shared.iter().any(|(_, _, s)| s.0.vz.abs() > 0.8), "no wind");
}

/// Deep water over the lane from x = 3 on, with a current.
fn sea(world: &mut World) {
    volume(
        world,
        wp(3.0, -1.0, -20.0),
        wp(60.0, 3.0, 30.0),
        MovementVolume {
            swim: true,
            flow: Vec3::new(0.0, 0.0, -0.5),
            ..MovementVolume::default()
        },
    );
}

fn server_sea(world: &mut World, _: &ReplicationRegistry, _: &[Entity]) {
    sea(world);
}

fn swim(t: u64) -> &'static [&'static str] {
    match t {
        0..150 => &["move_forward"],
        150..210 => &["move_forward", "crouch"],
        210..260 => &["jump"],
        _ => &[],
    }
}

#[test]
fn an_owner_predicts_swimming_diving_and_a_level_throw() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            script: swim,
            server: server_sea,
            client: sea,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let start = script_start(&scene);
    scene.frames(300);
    assert_eq!(scene.rollbacks(0), 0, "a clean link mispredicts nothing");
    let modes: Vec<NetMode> = scene
        .shared_ticks(0)
        .iter()
        .filter(|(tick, ..)| *tick >= start)
        .map(|(_, c, s)| {
            assert_eq!(c.0.mode, s.0.mode);
            s.0.mode
        })
        .collect();
    assert!(modes.contains(&NetMode::Swimming) && modes.contains(&NetMode::Diving));
    // The other client takes the current off a pawn it does not predict.
    {
        let own = scene.own_pawn(1).unwrap();
        let mut w = scene.clients[1].world.lock().unwrap();
        let carried: Vec<Vec3> = w
            .query::<(Entity, &CharacterMovement)>()
            .iter(&w)
            .filter(|(e, _)| *e != own)
            .map(|(_, m)| m.carried)
            .collect();
        assert_eq!(carried, [Vec3::new(0.0, 0.0, -0.5)]);
    }
    // A level throw from the server: one correction, then the owner predicts the rest of it.
    let push = MovementPush {
        impulse: Vec3::new(6.0, 0.0, 0.0),
        ..MovementPush::default()
    };
    let p = scene.pawns[0];
    scene.server_world.lock().unwrap().insert(p, push).unwrap();
    scene.frames(60);
    assert_eq!(scene.rollbacks(0), 1);
}
