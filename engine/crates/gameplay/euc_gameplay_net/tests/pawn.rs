//! GAME-13: a networked pawn. One server and one or two clients, each its own `App` with the
//! transport, replication and netcode plugins, stepped frame by frame over the loopback link, as
//! NETC-13's plugin tests run them. Every world has gameplay and the standard traversal course;
//! the server's pawns are gameplay pawns made networked, and each client predicts its own.

mod common;

use common::*;
use euc_ecs::{Entity, With, Without, World};
use euc_gameplay::camera::CameraRig;
use euc_gameplay::{CharacterMovement, ExternalStep, MovementMode, MovementParams};
use euc_gameplay_net::{
    NetAimStance, NetMode, NetMovementParams, NetPawn, NetPawnMotion, NetPawnRig,
};
use euc_netcode::{InterpolationBuffer, InterpolationClock, Predicted, PredictedComponent};
use euc_physics::{drawn_transform, WorldTransform};
use euc_replication::Owner;

#[test]
fn pawn_prediction_is_consistent() {
    let mut scene = Scene::new(1, CLEAN, false);
    run_script(&mut scene);
    // The pawn went up the ladder and onto the platform: the script exercised the course.
    let top = scene
        .server_record
        .lock()
        .unwrap()
        .values()
        .filter_map(|rows| rows.first())
        .map(|r| r.0.y)
        .fold(f32::MIN, f32::max);
    assert!(top > 2.9, "the pawn reached the platform: top {top}");
    let modes: Vec<NetMode> = scene
        .server_record
        .lock()
        .unwrap()
        .values()
        .filter_map(|rows| rows.first())
        .map(|r| r.0.mode)
        .collect();
    for mode in [
        NetMode::Sprinting,
        NetMode::Falling,
        NetMode::Crouching,
        NetMode::Ladder,
        NetMode::Mantling,
        NetMode::Walking,
    ] {
        assert!(
            modes.contains(&mode),
            "the script never reached {mode:?}: {modes:?}"
        );
    }
    assert!(
        scene
            .server_record
            .lock()
            .unwrap()
            .values()
            .filter_map(|rows| rows.first())
            .any(|r| r.0.crouched),
        "the pawn crouched"
    );
    assert_eq!(scene.rollbacks(0), 0, "a clean link mispredicts nothing");
    let shared = scene.shared_ticks(0);
    assert!(
        shared.len() as u64 >= SCRIPT,
        "{} shared ticks",
        shared.len()
    );
    for (tick, (cp, cm, ca), (sp, sm, sa)) in shared {
        assert!(NetPawn::matches(&cp, &sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
        assert!(NetAimStance::matches(&ca, &sa), "tick {tick}");
    }
}

#[test]
fn a_lossy_link_converges_once_input_stops() {
    let mut scene = Scene::new(
        1,
        Link {
            latency_ms: 50.0,
            loss: 0.05,
        },
        false,
    );
    run_script(&mut scene);
    let shared = scene.shared_ticks(0);
    let last: Vec<_> = shared.iter().rev().take(20).collect();
    assert_eq!(last.len(), 20);
    for (tick, (cp, cm, ca), (sp, sm, sa)) in last {
        assert!(NetPawn::matches(cp, sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
        assert!(NetAimStance::matches(ca, sa), "tick {tick}");
    }
}

#[test]
fn a_server_push_corrects_the_pawn() {
    let mut scene = Scene::new(1, CLEAN, false);
    scene.connect_and_own();
    scene.frames(20);
    assert_eq!(scene.rollbacks(0), 0);
    // The server shoves the pawn sideways, as a hit or an explosion would.
    {
        let mut w = scene.server_world.lock().unwrap();
        let mut p = *w.get::<NetPawn>(scene.pawns[0]).unwrap();
        p.z += 0.5;
        w.insert(scene.pawns[0], p).unwrap();
    }
    scene.frames(SCRIPT);
    assert!(scene.rollbacks(0) >= 1, "the push mispredicted");
    let shared = scene.shared_ticks(0);
    for (tick, (cp, cm, _), (sp, sm, _)) in shared.iter().rev().take(60) {
        assert!(NetPawn::matches(cp, sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
    }
}

#[test]
fn shake_never_reaches_predicted_state() {
    let run = |shake: bool| {
        let mut scene = Scene::new(1, CLEAN, shake);
        scene.connect_and_own();
        // A camera on the client's pawn.
        let pawn = scene.own_pawn(0).unwrap();
        {
            let mut w = scene.clients[0].world.lock().unwrap();
            let cam = w.spawn();
            w.insert(
                cam,
                CameraRig {
                    target: Some(pawn),
                    ..CameraRig::default()
                },
            )
            .unwrap();
        }
        for f in 0..SCRIPT {
            if shake && f % 15 == 0 {
                scene.clients[0].world.lock().unwrap().send_event(Boom);
            }
            scene.frame();
        }
        if shake {
            let w = scene.clients[0].world.lock().unwrap();
            let rig = w.get::<CameraRig>(cam_of(&w)).unwrap();
            assert!(!rig.shakes.is_empty(), "the camera shook");
        }
        scene.clients[0].record.lock().unwrap().clone()
    };
    let plain = run(false);
    let shaken = run(true);
    assert!(plain.len() as u64 >= SCRIPT / 2);
    assert_eq!(plain.len(), shaken.len());
    for ((ta, a), (tb, b)) in plain.iter().zip(shaken.iter()) {
        assert_eq!(ta, tb);
        // Bit for bit: shake is cosmetic.
        assert_eq!(a, b, "tick {ta}");
    }
}

#[test]
fn remote_pawn_sees_no_owner_only_state() {
    let mut scene = Scene::new(2, CLEAN, false);
    run_script(&mut scene);
    let mut w = scene.clients[1].world.lock().unwrap();
    let all: Vec<Entity> = w
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(&w)
        .collect();
    assert_eq!(all.len(), 2, "both pawns replicated");
    let remote: Vec<Entity> = all
        .iter()
        .copied()
        .filter(|e| w.get::<Predicted>(*e).is_none())
        .collect();
    let own: Vec<Entity> = all
        .iter()
        .copied()
        .filter(|e| w.get::<Predicted>(*e).is_some())
        .collect();
    assert_eq!((remote.len(), own.len()), (1, 1));
    let r = remote[0];
    assert!(w.get::<NetAimStance>(r).is_some());
    assert!(w.get::<NetPawnRig>(r).is_some());
    assert!(
        w.get::<NetPawnMotion>(r).is_none(),
        "owner-only state reached another client"
    );
    assert!(w.get::<NetPawnMotion>(own[0]).is_some());
    // At rest after the script, the proxy stands where the server's pawn does.
    let at = w.get::<euc_physics::WorldTransform>(r).unwrap().position;
    let net = *w.get::<NetPawn>(r).unwrap();
    assert_eq!(at, net.feet());
}

/// The pawn client `i` does not predict: another player's.
fn remote_pawn(world: &mut World) -> Entity {
    world
        .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
        .iter(world)
        .next()
        .unwrap()
}

/// The jump height the params test changes to: well above the default 1.1 m.
const HIGH_JUMP: f32 = 2.4;

#[test]
fn a_params_change_reaches_the_owner_and_other_clients() {
    let mut scene = Scene::new(2, CLEAN, false);
    scene.connect_and_own();
    assert_eq!(scene.rollbacks(0), 0);
    let start = script_start(&scene);
    // The script jumps at its tick 20: the server's state at that tick is the first stepped
    // with the new params, and the owner has already predicted it with the old ones.
    let change = start + 20;
    until_server_before(&mut scene, change);
    let lead = scene.clients[0].netcode.newest_tick().unwrap();
    assert!(lead > change, "the owner predicted the jump first: {lead}");
    let (remote, since) = {
        let mut w = scene.clients[1].world.lock().unwrap();
        let r = remote_pawn(&mut w);
        assert_eq!(
            w.get::<MovementParams>(r).map(|p| p.jump_height),
            Some(MovementParams::default().jump_height)
        );
        (r, w.advance_change_tick())
    };
    let ground = {
        let mut w = scene.server_world.lock().unwrap();
        let e = scene.pawns[0];
        let mut params = w.get::<MovementParams>(e).unwrap().clone();
        params.jump_height = HIGH_JUMP;
        w.insert(e, params).unwrap();
        w.get::<NetPawn>(e).unwrap().y
    };
    scene.frames(SCRIPT);
    // The server jumped higher with the new params.
    let top = scene
        .server_record
        .lock()
        .unwrap()
        .range(change..change + 60)
        .filter_map(|(_, rows)| rows.first())
        .map(|r| r.0.y)
        .fold(f32::MIN, f32::max);
    assert!(
        top - ground > MovementParams::default().jump_height + 0.5,
        "the server did not jump higher: {ground} to {top}"
    );
    // The owner corrected once, and matches the server from the change on: the tick of the
    // change is the server's state it rolled back to, and every tick after it re-simulated.
    assert_eq!(scene.rollbacks(0), 1, "one correction");
    let shared: Vec<_> = scene
        .shared_ticks(0)
        .into_iter()
        .filter(|(tick, _, _)| *tick > change)
        .collect();
    assert!(
        shared.len() as u64 >= SCRIPT - 60,
        "{} shared ticks",
        shared.len()
    );
    for (tick, (cp, cm, ca), (sp, sm, sa)) in shared {
        assert!(NetPawn::matches(&cp, &sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
        assert!(NetAimStance::matches(&ca, &sa), "tick {tick}");
    }
    // Both clients' copies hold the new params.
    let own = scene.own_pawn(0).unwrap();
    let w = scene.clients[0].world.lock().unwrap();
    assert_eq!(w.get::<MovementParams>(own).unwrap().jump_height, HIGH_JUMP);
    drop(w);
    let w = scene.clients[1].world.lock().unwrap();
    assert!(w.changed::<NetMovementParams>(remote, since));
    assert_eq!(
        w.get::<MovementParams>(remote).unwrap().jump_height,
        HIGH_JUMP
    );
}

#[test]
fn params_that_never_change_are_sent_once() {
    let mut scene = Scene::new(2, CLEAN, false);
    scene.connect_and_own();
    let (remote, since) = {
        let mut w = scene.clients[1].world.lock().unwrap();
        let r = remote_pawn(&mut w);
        assert_eq!(
            w.get::<NetMovementParams>(r),
            Some(&NetMovementParams::capture(&MovementParams::default())),
            "the params arrived with the pawn"
        );
        (r, w.advance_change_tick())
    };
    let server_since = scene.server_world.lock().unwrap().advance_change_tick();
    // The whole script: running, jumping, crouching, the ladder and the mantle.
    scene.frames(SCRIPT + 60);
    let w = scene.server_world.lock().unwrap();
    for &e in &scene.pawns {
        assert!(
            !w.changed::<NetMovementParams>(e, server_since),
            "the server wrote unchanged params"
        );
    }
    drop(w);
    let w = scene.clients[1].world.lock().unwrap();
    assert!(
        !w.changed::<NetMovementParams>(remote, since),
        "unchanged params reached the client again"
    );
}

/// Lifts the server's pawn `i` three metres off the ground, falling.
fn lift(scene: &Scene, i: usize) -> f64 {
    let mut w = scene.server_world.lock().unwrap();
    let e = scene.pawns[i];
    let mut t = *w.get::<euc_physics::WorldTransform>(e).unwrap();
    let ground = t.position.0.y;
    t.position.0.y += 3.0;
    w.insert(e, t).unwrap();
    let mut m = w.get::<CharacterMovement>(e).unwrap().clone();
    m.grounded = false;
    m.mode = MovementMode::Falling;
    w.insert(e, m).unwrap();
    ground
}

fn server_pawn(scene: &Scene, i: usize) -> (NetPawn, bool) {
    let w = scene.server_world.lock().unwrap();
    let e = scene.pawns[i];
    (
        *w.get::<NetPawn>(e).unwrap(),
        w.get::<ExternalStep>(e).is_some(),
    )
}

#[test]
fn a_pawn_with_no_owner_is_stepped_by_gameplay() {
    let mut scene = Scene::new(1, CLEAN, false);
    // Before anyone owns it, gameplay steps it: it falls, and its mirror follows.
    let (_, external) = server_pawn(&scene, 0);
    assert!(!external, "an unowned pawn is left to prediction");
    let ground = lift(&scene, 0);
    scene.frames(90);
    let (pawn, _) = server_pawn(&scene, 0);
    assert!(
        (f64::from(pawn.y) - ground).abs() < 0.05 && pawn.grounded,
        "the unowned pawn did not fall: {pawn:?}, ground {ground}"
    );
    // Owned, prediction steps it.
    scene.connect_and_own();
    assert!(
        server_pawn(&scene, 0).1,
        "an owned pawn is stepped by prediction"
    );
    // Its owner gone, gameplay steps it again: it falls, and the client follows it.
    {
        let mut w = scene.server_world.lock().unwrap();
        w.remove::<Owner>(scene.pawns[0]).unwrap();
    }
    scene.frames(2);
    assert!(
        !server_pawn(&scene, 0).1,
        "a pawn that lost its owner stays external"
    );
    let ground = lift(&scene, 0);
    scene.frames(90);
    let (pawn, _) = server_pawn(&scene, 0);
    assert!(
        (f64::from(pawn.y) - ground).abs() < 0.05 && pawn.grounded,
        "the pawn froze when its owner left: {pawn:?}, ground {ground}"
    );
    let mut w = scene.clients[0].world.lock().unwrap();
    let seen: Vec<NetPawn> = w
        .query_filtered::<&NetPawn, Without<Predicted>>()
        .iter(&w)
        .copied()
        .collect();
    // It does not own the pawn, so it holds the server's value on the codec's grid (REPL-25).
    assert_eq!(
        seen,
        vec![wire(&pawn)],
        "the client follows the unowned pawn"
    );
}

/// `value` after the shared (quantised) codec, as a client that does not own it gets it.
fn wire<T: euc_transport::NetCodec>(value: &T) -> T {
    let mut buf = [0u8; 256];
    let mut w = euc_transport::BitWriter::new(&mut buf);
    value.encode(&mut w).unwrap();
    let used = w.finish();
    T::decode(&mut euc_transport::BitReader::new(&buf[..used])).unwrap()
}

#[test]
fn the_gameplay_crates_stay_net_free() {
    for krate in [
        "euc_gameplay",
        "euc_gameplay_weapons",
        "euc_gameplay_camera",
    ] {
        let path = format!("{}/../{krate}/Cargo.toml", env!("CARGO_MANIFEST_DIR"));
        let toml = std::fs::read_to_string(&path).unwrap();
        for net in [
            "euc_netcode",
            "euc_replication",
            "euc_transport",
            "euc_gameplay_net",
        ] {
            assert!(!toml.contains(net), "{krate} depends on {net}");
        }
    }
}

/// The one camera rig in a client's world.
fn cam_of(world: &World) -> Entity {
    #[allow(deprecated)]
    world.entities_with::<CameraRig>()[0]
}

/// NETC-05: another player's pawn is drawn between its received states, at the client's render
/// time: its drawn feet follow the server's path at that fractional tick, behind its
/// `WorldTransform` (the newest state) while it moves.
#[test]
fn a_remote_pawn_is_drawn_at_render_time() {
    let mut scene = Scene::new(2, CLEAN, false);
    scene.connect_and_own();
    let remote = remote_pawn(&mut scene.clients[1].world.lock().unwrap());
    let mut checked = 0;
    let mut behind = 0;
    for _ in 0..SCRIPT {
        scene.frame();
        let (rt, drawn, newest) = {
            let w = scene.clients[1].world.lock().unwrap();
            let Some(rt) = w.resource::<InterpolationClock>().unwrap().render_tick() else {
                continue;
            };
            assert!(w.get::<InterpolationBuffer<NetPawn>>(remote).is_some());
            let drawn = drawn_transform(&w, remote).unwrap().position.0;
            let newest = w.get::<WorldTransform>(remote).unwrap().position.0;
            (rt, drawn, newest)
        };
        let server = scene.server_record.lock().unwrap();
        let (lo, hi) = (rt.floor() as u64, rt.ceil() as u64);
        let (Some(a), Some(b)) = (
            server.get(&lo).and_then(|r| r.first()),
            server.get(&hi).and_then(|r| r.first()),
        ) else {
            continue;
        };
        let t = (rt - rt.floor()) as f32;
        let at = |p: f32, q: f32| f64::from(p + (q - p) * t);
        let (x, y, z) = (at(a.0.x, b.0.x), at(a.0.y, b.0.y), at(a.0.z, b.0.z));
        let off = ((drawn.x - x).powi(2) + (drawn.y - y).powi(2) + (drawn.z - z).powi(2)).sqrt();
        assert!(
            off < 0.02,
            "tick {rt}: drawn {drawn:?}, server ({x}, {y}, {z})"
        );
        checked += 1;
        let lag = ((newest.x - drawn.x).powi(2) + (newest.z - drawn.z).powi(2)).sqrt();
        behind += usize::from(lag > 0.01);
    }
    assert!(checked > 500, "{checked}");
    assert!(
        behind > 100,
        "drawn behind the newest state while moving: {behind}"
    );
}

/// Client 0's prediction totals.
fn prediction_stats(scene: &Scene) -> euc_netcode::PredictionStats {
    scene.clients[0]
        .netcode
        .inspect(|p, _, _| p.stats().clone())
        .unwrap()
}

/// NETC-41: the server respawns and then warps a predicted pawn under 1% loss. Its owner takes
/// each as a teleport (its `NetTeleport` stamp changed): no correction, rollback or snap is
/// counted for either, the pawn is drawn at the new place with no smoothing offset, and the
/// next misprediction, a push the server does not mark, is still counted. The teleports'
/// re-simulated ticks are counted (ruling A6).
#[test]
fn server_teleports_are_accepted_not_corrected() {
    let mut scene = Scene::new(
        1,
        Link {
            latency_ms: 50.0,
            loss: 0.01,
        },
        false,
    );
    scene.connect_and_own();
    scene.frames(120);
    let pawn = scene.pawns[0];
    let before = prediction_stats(&scene);
    let feet = |scene: &Scene| {
        let w = scene.server_world.lock().unwrap();
        w.get::<WorldTransform>(pawn).unwrap().position
    };
    // A respawn about 20 m away, at the open floor's far corner.
    {
        let at = feet(&scene);
        let mut w = scene.server_world.lock().unwrap();
        let point = euc_math::WorldPos(euc_math::DVec3::new(-16.0, at.0.y, 20.0));
        w.insert(
            pawn,
            euc_gameplay::RespawnPoint {
                position: point,
                yaw: 0.0,
                checkpoint: None,
            },
        )
        .unwrap();
        w.insert(pawn, euc_gameplay::RespawnRequest).unwrap();
    }
    scene.frames(90);
    let after_respawn = feet(&scene);
    // A marked warp 30 m along the floor.
    {
        let mut w = scene.server_world.lock().unwrap();
        let mut p = *w.get::<NetPawn>(pawn).unwrap();
        p.x += 30.0;
        w.insert(pawn, p).unwrap();
        let mut t = *w.get::<WorldTransform>(pawn).unwrap();
        t.position.0.x += 30.0;
        w.insert(pawn, t).unwrap();
        euc_netcode::mark_teleport(&mut w, pawn);
    }
    scene.frames(90);
    let after = prediction_stats(&scene);
    assert_eq!(after.teleports - before.teleports, 2, "{after:?}");
    assert_eq!(after.rollbacks, before.rollbacks, "{after:?}");
    assert_eq!(after.snaps, before.snaps, "{after:?}");
    // A teleport still re-simulates, and counts its ticks (ruling A6); none landed as a snap.
    assert!(
        after.ticks_resimulated > before.ticks_resimulated,
        "{after:?}"
    );
    assert_eq!(after.teleport_snaps, before.teleport_snaps, "{after:?}");
    assert!(
        (feet(&scene).0.x - after_respawn.0.x) > 25.0,
        "the warp moved the pawn: {after_respawn:?} then {:?}",
        feet(&scene)
    );
    // The client's pawn is where the server's is, drawn with no offset left over.
    {
        let own = scene.own_pawn(0).unwrap();
        let w = scene.clients[0].world.lock().unwrap();
        let t = w.get::<WorldTransform>(own).unwrap();
        assert!((t.position.0.x - feet(&scene).0.x).abs() < 1.0, "{t:?}");
        if let Some(o) = w.get::<euc_netcode::NetVisualOffset>(own) {
            assert!(o.translation.length() < 0.01, "{o:?}");
        }
    }
    // An unmarked push is a misprediction, counted as one.
    {
        let mut w = scene.server_world.lock().unwrap();
        let mut p = *w.get::<NetPawn>(pawn).unwrap();
        p.x += 0.5;
        w.insert(pawn, p).unwrap();
    }
    scene.frames(60);
    let last = prediction_stats(&scene);
    assert!(last.rollbacks > after.rollbacks, "{last:?}");
    assert_eq!(last.teleports, after.teleports, "{last:?}");
}

/// NETC-26: another player's pawn respawns about 20 m away on a lossy link. Client 1 draws it
/// by snapshot interpolation: no drawn frame lies between the two places (it is drawn at its old
/// place until render time reaches the respawn, then at the new one). On that frame, and only
/// on it, everything that keeps motion history cuts once (ruling A11): a lagged rig following
/// it, the motion vectors (`drawn_snaps` changes) and its animation's skinning palette (its
/// `snaps` follows, so the joints carry no motion across the cut).
#[test]
fn a_remote_teleport_is_drawn_as_a_cut() {
    // Four frames a tick, so render time falls between states.
    let mut scene = Scene::with(
        2,
        Link {
            latency_ms: 50.0,
            loss: 0.01,
        },
        false,
        Setup {
            frames_per_tick: 4,
            // The rigs move every frame, so the lagged rig can cut on the frame of the jump.
            frame_presentation: true,
            anim: true,
            server: |w, _, pawns| {
                let graph = euc_gameplay_net::harness::net_pawn_root_graph();
                for p in pawns {
                    w.insert(*p, euc_animation::AnimGraphInstance::new(graph.clone()))
                        .unwrap();
                }
            },
            client: |w| {
                w.insert_resource(euc_gameplay_net::NetAnimLibrary(vec![
                    euc_gameplay_net::harness::net_pawn_root_graph(),
                ]));
            },
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(120);
    let pawn = scene.pawns[0];
    let (remote, cam) = {
        let mut w = scene.clients[1].world.lock().unwrap();
        let remote = remote_pawn(&mut w);
        let cam = w.spawn();
        let mut rig = CameraRig {
            target: Some(remote),
            ..CameraRig::default()
        };
        rig.params.rotation_lag = 0.2;
        w.insert(cam, rig).unwrap();
        (remote, cam)
    };
    scene.frames(30);
    // The harness runs no `Extract`; animation writes its palette there, once a drawn frame.
    let extract = |scene: &Scene| {
        scene.clients[1]
            .world
            .lock()
            .unwrap()
            .run_label(euc_ecs::ScheduleLabel::Extract);
    };
    extract(&scene);
    // The rig's cuts, the remote's `drawn_snaps` (what motion vectors read) and its palette's
    // `snaps` (what animation's motion history reads).
    let counts = |scene: &Scene| {
        let w = scene.clients[1].world.lock().unwrap();
        (
            w.get::<CameraRig>(cam).unwrap().cuts,
            euc_physics::drawn_snaps(&w, remote),
            w.get::<euc_animation::SkinningPalette>(remote)
                .expect("the remote pawn is skinned")
                .snaps,
        )
    };
    let before = counts(&scene);
    let (old, new) = {
        let mut w = scene.server_world.lock().unwrap();
        let old = w.get::<WorldTransform>(pawn).unwrap().position.0;
        let new = euc_math::DVec3::new(-16.0, old.y, 20.0);
        w.insert(
            pawn,
            euc_gameplay::RespawnPoint {
                position: euc_math::WorldPos(new),
                yaw: 0.0,
                checkpoint: None,
            },
        )
        .unwrap();
        w.insert(pawn, euc_gameplay::RespawnRequest).unwrap();
        (old, new)
    };
    let flat =
        |a: euc_math::DVec3, b: euc_math::DVec3| ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt();
    assert!(flat(old, new) > 15.0);
    // Frame to frame, the drawn pawn walks (well under a metre a frame) except for one jump
    // the whole way across: no frame is drawn part way.
    let drawn = |scene: &Scene| {
        let w = scene.clients[1].world.lock().unwrap();
        drawn_transform(&w, remote).unwrap().position.0
    };
    // Where the rig frames from.
    let framed = |scene: &Scene| {
        let w = scene.clients[1].world.lock().unwrap();
        w.get::<euc_gameplay::camera::CameraView>(cam)
            .unwrap()
            .position
            .0
    };
    let mut last = drawn(&scene);
    let mut last_framed = framed(&scene);
    let mut last_counts = before;
    let (mut jumps, mut partial, mut cut_frames) = (Vec::new(), Vec::new(), Vec::new());
    let (mut rig_jumps, mut rig_cut_frames) = (Vec::new(), Vec::new());
    for f in 0..90 * 4 {
        // One server tick in four client frames, client 1's checked after each of its own.
        if f % 4 == 0 {
            scene.server.step_frames(1, DT);
            for _ in 0..4 {
                scene.clients[0].app.step_frames(1, DT / 4.0);
            }
        }
        scene.clients[1].app.step_frames(1, DT / 4.0);
        extract(&scene);
        let now = drawn(&scene);
        let step = flat(last, now);
        if step > 15.0 {
            jumps.push(f);
            assert!(flat(now, new) < 2.0, "frame {f}: jumped to {now:?}");
        } else if step > 1.0 {
            partial.push((f, step));
        }
        last = now;
        let view = framed(&scene);
        if flat(last_framed, view) > 15.0 {
            rig_jumps.push(f);
        }
        last_framed = view;
        let c = counts(&scene);
        if (c.1, c.2) != (last_counts.1, last_counts.2) {
            cut_frames.push((f, c));
        }
        if c.0 != last_counts.0 {
            rig_cut_frames.push(f);
        }
        last_counts = c;
    }
    assert_eq!(jumps.len(), 1, "drawn as one jump");
    assert!(partial.is_empty(), "drawn part way: {partial:?}");
    // Each cut once, all three on the frame of the jump.
    let after = counts(&scene);
    assert_eq!(after.0.wrapping_sub(before.0), 1, "the rig cut once");
    assert_eq!(after.1.wrapping_sub(before.1), 1, "motion vectors cut once");
    assert_eq!(after.2.wrapping_sub(before.2), 1, "animation cut once");
    // Motion vectors and animation cut on the frame that draws the jump.
    assert_eq!(cut_frames.len(), 1, "{cut_frames:?}");
    assert_eq!(cut_frames[0].0, jumps[0], "{cut_frames:?} {jumps:?}");
    // The rig frames the new place once and cuts once. It frames at `LateLatch`, before the
    // frame's `Extract` draws the remote and moves the count, from the remote's transform as the
    // frame's tick left it: that tick may already have moved it to its newest state, so the rig
    // can frame the jump a frame before the count it reads moves. It then cuts on the next
    // frame (a known ordering limit, reported with ruling A11's review).
    assert_eq!(rig_jumps.len(), 1, "{rig_jumps:?}");
    assert_eq!(rig_cut_frames.len(), 1, "{rig_cut_frames:?}");
    assert!(
        (rig_jumps[0]..=rig_jumps[0] + 1).contains(&rig_cut_frames[0]),
        "{rig_cut_frames:?} {rig_jumps:?}"
    );
}

/// Respawns server pawn `i` at `(x, z)` on the floor's height, as the NETC-41 tests do.
fn respawn_at(scene: &Scene, i: usize, x: f64, z: f64) {
    let pawn = scene.pawns[i];
    let mut w = scene.server_world.lock().unwrap();
    let y = w.get::<WorldTransform>(pawn).unwrap().position.0.y;
    w.insert(
        pawn,
        euc_gameplay::RespawnPoint {
            position: euc_math::WorldPos(euc_math::DVec3::new(x, y.max(0.0), z)),
            yaw: 0.0,
            checkpoint: None,
        },
    )
    .unwrap();
    w.insert(pawn, euc_gameplay::RespawnRequest).unwrap();
}

/// The server's teleport stamp on pawn `i`.
fn server_stamp(scene: &Scene, i: usize) -> euc_netcode::NetTeleport {
    let w = scene.server_world.lock().unwrap();
    *w.get::<euc_netcode::NetTeleport>(scene.pawns[i]).unwrap()
}

/// NETC-41, ruling A1: `mark_teleport` lives in netcode, bumps the stamp at most once a tick
/// however often it is called, marks a pawn's motion record discontinuous, and does nothing for
/// an entity with no stamp but give it one.
#[test]
fn mark_teleport_bumps_once_a_tick_and_marks_the_discontinuity() {
    let mut scene = Scene::new(1, CLEAN, false);
    scene.connect_and_own();
    scene.frames(30);
    let pawn = scene.pawns[0];
    let before = server_stamp(&scene, 0);
    {
        let mut w = scene.server_world.lock().unwrap();
        assert!(w.get::<euc_netcode::ServerMotion>(pawn).is_some());
        euc_netcode::mark_teleport(&mut w, pawn);
        euc_netcode::mark_teleport(&mut w, pawn);
        euc_netcode::mark_teleport(&mut w, pawn);
        let now = *w.get::<euc_netcode::NetTeleport>(pawn).unwrap();
        assert_eq!(now.seq, before.seq.wrapping_add(1), "{before:?} {now:?}");
        assert!(w.get::<euc_netcode::MotionDiscontinuity>(pawn).is_some());
    }
    scene.frames(1);
    let after = server_stamp(&scene, 0);
    {
        let w = scene.server_world.lock().unwrap();
        // The record read the marker and stamped the move, and the marker went.
        assert!(w.get::<euc_netcode::MotionDiscontinuity>(pawn).is_none());
        let motion = w.get::<euc_netcode::ServerMotion>(pawn).unwrap();
        assert_eq!(motion.discontinuity_tick, Some(motion.tick), "{motion:?}");
    }
    assert_eq!(after.seq, before.seq.wrapping_add(1));
    // The next tick may bump again.
    {
        let mut w = scene.server_world.lock().unwrap();
        euc_netcode::mark_teleport(&mut w, pawn);
    }
    assert_eq!(server_stamp(&scene, 0).seq, before.seq.wrapping_add(2));
}

/// The far floor the re-entry test sends pawn 0 to: 1 km east of the course, past the 150 m pawn
/// radius.
const FAR_X: f64 = 1000.0;
const FAR_Z: f64 = 0.0;

fn far_floor(world: &mut World) {
    euc_gameplay::harness::GreyboxBuilder::new()
        .block(
            euc_gameplay::harness::wp(FAR_X - 30.0, -1.0, FAR_Z - 30.0),
            euc_gameplay::harness::wp(FAR_X + 30.0, 0.0, FAR_Z + 30.0),
            900,
        )
        .spawn(world);
}

/// Client `i`'s view of server pawn `j` when it does not predict it: the remote entity, by net
/// id.
fn remote_of(scene: &Scene, i: usize, j: usize) -> Option<Entity> {
    let net = scene
        .replication
        .lock()
        .unwrap()
        .net_entity(scene.pawns[j])?;
    let mut w = scene.clients[i].world.lock().unwrap();
    let e = w
        .query_filtered::<(Entity, &euc_replication::NetId), Without<Predicted>>()
        .iter(&w)
        .find(|(_, id)| id.0 == net)
        .map(|(e, _)| e)?;
    Some(e)
}

/// Client `i`'s cut count for server pawn `j` drawn remote, and the teleports its reconcile
/// counted.
fn cuts_and_teleports(scene: &Scene, i: usize, j: usize) -> (Option<u32>, u64) {
    let cuts = remote_of(scene, i, j).map(|e| {
        let w = scene.clients[i].world.lock().unwrap();
        euc_physics::drawn_snaps(&w, e)
    });
    let teleports = scene.clients[i]
        .netcode
        .inspect(|p, _, _| p.stats().teleports)
        .unwrap();
    (cuts, teleports)
}

/// NETC-41, ruling A5: the first stamp a client sees for an entity is a baseline. Client 1 joins
/// after both pawns teleported three times: it counts no teleport for its own pawn and draws no
/// cut for the other, then counts the next of each. Pawn 0 then leaves client 1's relevancy,
/// teleports three times out of it and comes back with a changed stamp: the re-entered entity
/// draws no cut, and the next teleport in view cuts once.
#[test]
fn first_stamps_are_baselines_at_a_late_join_and_a_re_entry() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            server: |w, _, _| far_floor(w),
            client: far_floor,
            ..Setup::pawn()
        },
    );
    // Only the server and client 0 run: client 1 has not joined.
    let step_without_1 = |scene: &mut Scene, n: u64| {
        for _ in 0..n {
            scene.server.step_frames(1, DT);
            scene.clients[0].app.step_frames(1, DT);
        }
    };
    for _ in 0..400 {
        if scene.conn(0).is_some()
            && scene.clients[0]
                .netcode
                .clock_sync()
                .is_some_and(|s| s.is_synced())
        {
            break;
        }
        step_without_1(&mut scene, 1);
    }
    let conn0 = scene.conn(0).expect("client 0 connected");
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(scene.pawns[0], euc_replication::Owner(conn0))
        .unwrap();
    step_without_1(&mut scene, 60);
    let start = [server_stamp(&scene, 0), server_stamp(&scene, 1)];
    for k in 0..3 {
        respawn_at(&scene, 0, -16.0 + 4.0 * f64::from(k), 20.0);
        respawn_at(&scene, 1, -16.0 + 4.0 * f64::from(k), 14.0);
        step_without_1(&mut scene, 30);
    }
    assert_eq!(server_stamp(&scene, 0).seq, start[0].seq.wrapping_add(3));
    assert_eq!(server_stamp(&scene, 1).seq, start[1].seq.wrapping_add(3));
    // Client 1 joins and takes its pawn.
    for _ in 0..400 {
        if scene.conn(1).is_some() && scene.synced() {
            break;
        }
        scene.frames(1);
    }
    let conn1 = scene.conn(1).expect("client 1 connected");
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(scene.pawns[1], euc_replication::Owner(conn1))
        .unwrap();
    for _ in 0..200 {
        if scene.own_pawn(1).is_some() && remote_of(&scene, 1, 0).is_some() {
            break;
        }
        scene.frames(1);
    }
    scene.frames(60);
    assert_eq!(
        cuts_and_teleports(&scene, 1, 0),
        (Some(0), 0),
        "a late joiner's first stamps are baselines"
    );
    // The next teleport of each counts once.
    respawn_at(&scene, 0, 0.0, 20.0);
    respawn_at(&scene, 1, 4.0, 14.0);
    scene.frames(60);
    assert_eq!(cuts_and_teleports(&scene, 1, 0), (Some(1), 1));
    // Pawn 0 leaves client 1's relevancy for the far floor, teleports three times there and
    // comes back.
    respawn_at(&scene, 0, FAR_X, FAR_Z);
    // Past replication's 2 s despawn grace.
    scene.frames(180);
    assert_eq!(remote_of(&scene, 1, 0), None, "pawn 0 left relevancy");
    for k in 0..3 {
        respawn_at(&scene, 0, FAR_X + 4.0 * f64::from(k), FAR_Z + 4.0);
        scene.frames(30);
    }
    assert_eq!(remote_of(&scene, 1, 0), None);
    respawn_at(&scene, 0, -8.0, 20.0);
    scene.frames(60);
    let back = remote_of(&scene, 1, 0).expect("pawn 0 re-entered relevancy");
    let (cuts, teleports) = cuts_and_teleports(&scene, 1, 0);
    assert_eq!(
        cuts,
        Some(0),
        "a re-entered entity's first stamp is a baseline"
    );
    assert_eq!(teleports, 1, "client 1's own pawn did not teleport");
    respawn_at(&scene, 0, 0.0, 20.0);
    scene.frames(60);
    assert_eq!(remote_of(&scene, 1, 0), Some(back));
    assert_eq!(cuts_and_teleports(&scene, 1, 0).0, Some(1));
}
