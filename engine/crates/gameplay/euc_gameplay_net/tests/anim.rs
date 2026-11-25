//! ANIM-08 part 2: networked animation in a full session. The server's pawns play
//! `NET_PAWN_GRAPH` from their movement; clients get each pawn's `NetAnim` and
//! `NetAnimGraph`, follow remote pawns from the drawn state and check their own pawn's
//! prediction against the server's state at the entity's state tick.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use euc_animation::{AnimGraphInstance, RootMotionDelta};
use euc_ecs::{Entity, World};
use euc_gameplay::RootMotion;
use euc_gameplay_net::{NetAnim, NetAnimLibrary, NetAnimRing, NetAnimStats};
use euc_math::Vec3;
use euc_netcode::ServerStateTick;
use euc_replication::ReplicationRegistry;

fn server(world: &mut World, _reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = net_pawn_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
}

/// [`server`] for a scene without networked animation: the pawns still animate.
fn server_plain(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    euc_animation::AnimationPlugin::default().install(world);
    server(world, reg, pawns);
}

fn client(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![net_pawn_graph()]));
}

fn setup() -> Setup {
    Setup {
        anim: true,
        server,
        client,
        ..Setup::pawn()
    }
}

/// The server's `NetAnim` for `pawn` at each tick it simulated.
#[derive(Default)]
struct ServerLog(BTreeMap<u64, NetAnim>);

impl ServerLog {
    fn sample(&mut self, scene: &Scene, pawn: Entity) {
        let tick = server_tick(scene);
        let w = scene.server_world.lock().unwrap();
        if let Some(n) = w.get::<NetAnim>(pawn) {
            self.0.insert(tick, *n);
        }
    }
}

fn stats(world: &World) -> NetAnimStats {
    world
        .resource::<NetAnimStats>()
        .copied()
        .unwrap_or_default()
}

/// R7: replication sends an entity whole, so the `NetAnim` a client holds for its own pawn is
/// the server's at the entity's state tick, under loss and a budget too tight for every
/// entity every tick. If it were ever older, the owner would compare it with the wrong tick
/// and the mirror would need its tick byte.
#[test]
fn net_anim_shares_its_entitys_state_tick() {
    let mut scene = Scene::with(
        3,
        Link {
            latency_ms: 60.0,
            loss: 0.1,
        },
        false,
        setup(),
    );
    scene.connect_and_own();
    scene.replication.lock().unwrap().set_budget_kbps(12, 16);
    let pawn = scene.pawns[0];
    let own = scene.own_pawn(0).unwrap();
    let mut log = ServerLog::default();
    let mut held = Vec::new();
    for _ in 0..SCRIPT + 60 {
        scene.frame();
        log.sample(&scene, pawn);
        let w = scene.clients[0].world.lock().unwrap();
        if let (Some(n), Some(t)) = (w.get::<NetAnim>(own), w.get::<ServerStateTick>(own)) {
            held.push((t.tick, *n));
        }
    }
    let mut compared = 0;
    let mut distinct = std::collections::BTreeSet::new();
    let mut gaps = 0u64;
    let mut last = None;
    for (tick, n) in &held {
        if let Some(s) = log.0.get(tick) {
            assert_eq!(
                s, n,
                "the client's NetAnim is not the server's at state tick {tick}"
            );
            compared += 1;
            distinct.insert(format!("{n:?}"));
        }
        if let Some(l) = last
            && *tick > l + 1
        {
            gaps += tick - l - 1;
        }
        last = Some(*tick);
    }
    println!(
        "{compared} frames compared, {} distinct states, {gaps} state ticks skipped, \
         under loss and a tight budget",
        distinct.len()
    );
    // Each owner restores its animation once as it starts, and otherwise only where its
    // movement was mispredicted: a replay reads the movement as re-simulated.
    for i in 0..3 {
        let anim = stats(&scene.clients[i].world.lock().unwrap());
        let rollbacks = scene.rollbacks(i);
        println!("client {i}: {anim:?}, {rollbacks} movement rollbacks");
        assert!(anim.owner_checked > 600, "client {i}: {anim:?}");
        assert!(
            anim.owner_restores <= rollbacks + 1,
            "client {i}: {anim:?}, {rollbacks} rollbacks"
        );
    }
    assert!(compared > 400, "{compared} compared");
    assert!(distinct.len() > 50, "{} distinct", distinct.len());
    // The budget and the loss did skip state ticks: the check ran where staleness would show.
    assert!(gaps > 20, "{gaps} skipped");
}

/// The owner predicts its own animation: with the server running the same graph from the same
/// movement, its state at each checked tick is the server's, and it restores only when the
/// server did something it did not predict (here a montage only the server plays), after which
/// it agrees again.
#[test]
fn the_owner_predicts_and_restores_a_server_only_montage() {
    let mut scene = Scene::with(1, CLEAN, false, setup());
    scene.connect_and_own();
    let pawn = scene.pawns[0];
    let own = scene.own_pawn(0).unwrap();
    scene.frames(200);
    let before = stats(&scene.clients[0].world.lock().unwrap());
    println!("before the montage: {before:?}");
    assert!(before.owner_checked > 100, "{before:?}");
    // Once, at most, when its instance starts: it is made when the graph's identity arrives,
    // after the server's started playing.
    assert!(before.owner_restores <= 1, "{before:?}");
    scene
        .server_world
        .lock()
        .unwrap()
        .get_mut::<AnimGraphInstance>(pawn)
        .unwrap()
        .play_montage("wave")
        .unwrap();
    let mut log = ServerLog::default();
    for _ in 0..200 {
        scene.frame();
        log.sample(&scene, pawn);
    }
    let w = scene.clients[0].world.lock().unwrap();
    let after = stats(&w);
    println!("after: {after:?}");
    assert!(after.owner_restores >= 1, "{after:?}");
    // Restored once or twice for the montage, not every tick it played.
    assert!(after.owner_restores <= 4, "{after:?}");
    // And it agrees again: its predictions for the last ticks the server confirmed are the
    // server's.
    let ring = w.get::<NetAnimRing>(own).unwrap();
    let confirmed = w.get::<ServerStateTick>(own).unwrap().tick;
    let mut agreed = 0;
    for t in confirmed - 30..=confirmed {
        if let (Some(mine), Some(theirs)) = (ring.at(t), log.0.get(&t)) {
            assert_eq!(*mine, theirs.state(), "tick {t}");
            agreed += 1;
        }
    }
    assert!(agreed > 20, "{agreed} compared");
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

/// R2, R8: networked pawns have no root motion, with or without networked animation. While a
/// pawn has an owner its prediction step ignores root motion, which would otherwise pile up
/// and land on the pawn at once when the owner leaves; without an owner, gameplay's movement
/// would apply it on the server only.
#[test]
fn networked_pawns_have_no_root_motion() {
    for anim in [true, false] {
        let mut scene = Scene::with(
            1,
            CLEAN,
            false,
            Setup {
                anim,
                script: |_| &[],
                server: if anim { server } else { server_plain },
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
        let lunge = |scene: &mut Scene| {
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
                // The graph does make root motion; it is dropped before it is applied.
                lunged |= s.get::<AnimGraphInstance>(pawn).unwrap().root_motion()
                    != RootMotionDelta::default();
                let held = s.get::<RootMotion>(pawn).copied().unwrap_or_default();
                assert_eq!(
                    held.displacement,
                    Vec3::ZERO,
                    "anim {anim}: root motion held"
                );
            }
            assert!(lunged, "anim {anim}: the lunge made no root motion");
        };
        // Owned: the prediction step moves it.
        lunge(&mut scene);
        // The owner leaves: gameplay's movement steps it on the server.
        let _ = scene
            .server_world
            .lock()
            .unwrap()
            .remove::<euc_replication::Owner>(pawn);
        scene.frames(10);
        let start = at(&scene);
        lunge(&mut scene);
        let moved = at(&scene).relative_to(start).length();
        assert!(moved < 1e-3, "anim {anim}: the pawn moved {moved} m");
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
