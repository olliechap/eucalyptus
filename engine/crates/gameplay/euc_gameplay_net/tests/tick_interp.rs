//! REND-17: tick interpolation is drawn only. The scenes here run twice, without and with
//! `TickInterpolationPlugin` on the server (as a listen host installs it) and on every client,
//! and nothing the simulation, prediction or hit registration produces may differ.
//!
//! To run this crate's whole suite with the plugin installed in every scene:
//!
//! ```text
//! EUC_HARNESS_TICK_INTERPOLATION=1 cargo test -p euc_gameplay_net
//! ```

mod common;

use common::*;
use euc_ecs::{With, World};
use euc_gameplay::HitZone;
use euc_gameplay_net::hitreg::*;
use euc_gameplay_net::NetPawn;
use euc_netcode::{HitResolved, HitVerdict, Predicted};
use euc_physics::{drawn_transform, PreviousTransform, TickAlpha, WorldTransform};

/// What a run produced: the server's verdicts, every side's per-tick mirrors, and each client's
/// rollbacks.
#[derive(Debug, PartialEq)]
struct Outcome {
    resolved: Vec<HitResolved>,
    server: Vec<(u64, Vec<PawnRow>)>,
    clients: Vec<Vec<(u64, Vec<PawnRow>)>>,
    rollbacks: Vec<u64>,
}

fn rows(record: &Record) -> Vec<(u64, Vec<PawnRow>)> {
    let record = record.lock().unwrap();
    record.iter().map(|(t, r)| (*t, r.clone())).collect()
}

/// Runs the hit-registration script; every 97 ticks the server shoves every pawn half a metre
/// sideways, as an explosion would, so each client mispredicts and is corrected.
fn outcome(scene: &mut Scene) -> Outcome {
    scene.connect_and_own();
    let (world, pawns) = (
        std::sync::Arc::clone(&scene.server_world),
        scene.pawns.clone(),
    );
    let mut tick = 0u64;
    let run = run_bounded(scene, u64::MAX, || {
        tick += 1;
        if tick.is_multiple_of(97) {
            let mut w = world.lock().unwrap();
            for &pawn in &pawns {
                let mut p = *w.get::<NetPawn>(pawn).unwrap();
                p.z += 0.5;
                w.insert(pawn, p).unwrap();
            }
        }
        false
    });
    assert!(!run.truncated);
    Outcome {
        resolved: run.resolved,
        server: rows(&scene.server_record),
        clients: scene.clients.iter().map(|c| rows(&c.record)).collect(),
        rollbacks: (0..scene.clients.len())
            .map(|i| scene.rollbacks(i))
            .collect(),
    }
}

/// Whether the scene really interpolates: each client's own pawn is tracked and its world has
/// the frame's alpha, and no remote pawn is tracked.
fn interpolating(scene: &Scene) -> bool {
    scene.clients.iter().all(|c| {
        let mut w = c.world.lock().unwrap();
        let own: Vec<_> = w
            .query_filtered::<euc_ecs::Entity, (With<Predicted>, With<NetPawn>)>()
            .iter(&w)
            .collect();
        let remote = remote_pawns(&mut w);
        w.resource::<TickAlpha>().is_some()
            && !own.is_empty()
            && own.iter().all(|&e| w.get::<PreviousTransform>(e).is_some())
            && remote
                .iter()
                .all(|&e| w.get::<PreviousTransform>(e).is_none())
    })
}

fn remote_pawns(w: &mut World) -> Vec<euc_ecs::Entity> {
    w.query_filtered::<euc_ecs::Entity, (With<NetPawn>, euc_ecs::Without<Predicted>)>()
        .iter(w)
        .collect()
}

/// Shooters and strafing targets for 660 ticks over a link that loses packets, with every pawn
/// shoved by the server six times, so every client rolls back and is corrected: the verdicts, every tick's state on every side and the rollback
/// counts are the same with tick interpolation installed.
#[test]
fn a_lossy_run_is_the_same_with_tick_interpolation() {
    if tick_interpolation_forced() {
        // Both runs would interpolate: nothing to compare.
        return;
    }
    let link = || Link {
        latency_ms: 40.0,
        loss: 0.05,
    };
    let mut plain = Scene::with(4, link(), false, setup());
    let without = outcome(&mut plain);
    assert!(!interpolating(&plain));
    let mut scene = Scene::with(
        4,
        link(),
        false,
        Setup {
            tick_interpolation: true,
            ..setup()
        },
    );
    let with = outcome(&mut scene);
    assert!(interpolating(&scene));
    assert!(
        with.rollbacks.iter().all(|r| *r >= 5),
        "{:?}",
        with.rollbacks
    );
    assert!(
        with.resolved.len() >= 60,
        "{} verdicts",
        with.resolved.len()
    );
    println!(
        "rollbacks per client {:?}, {} verdicts",
        with.rollbacks,
        with.resolved.len()
    );
    assert_eq!(with, without);
    // GAME-28: the same with every client presenting its camera each frame (the records, a
    // rig on its own pawn, frame presentation): nothing the simulation produces differs.
    let mut scene = Scene::with(
        4,
        link(),
        false,
        Setup {
            frame_presentation: true,
            ..setup()
        },
    );
    let presenting = outcome(&mut scene);
    assert!(interpolating(&scene));
    for c in &scene.clients {
        assert!(
            c.presented.lock().unwrap().len() >= 600,
            "every frame was presented"
        );
    }
    assert_eq!(presenting, without);
}

/// Four frames a tick, so most frames fall between two ticks: a remote pawn is drawn bit for
/// bit as without tick interpolation (it is interpolated in the past already), while the
/// client's own pawn is drawn behind its newest tick; and NETC-20's leading-edge control,
/// which fails on a 3 cm error in the drawn head, confirms every press in the head.
#[test]
fn remote_pawns_and_the_leading_edge_are_untouched() {
    if tick_interpolation_forced() {
        // Both runs would interpolate: nothing to compare.
        return;
    }
    let run_frames = |tick_interpolation: bool| {
        let mut scene = Scene::with(
            2,
            CLEAN,
            false,
            Setup {
                tick_interpolation,
                ..leading_press_setup()
            },
        );
        scene.connect_and_own();
        let mut remote = Vec::new();
        let mut behind = 0u32;
        for _ in 0..SCRIPT + 60 {
            scene.frame();
            // The target's client: it strafes, and it sees the shooter as a remote pawn.
            let mut w = scene.clients[1].world.lock().unwrap();
            for e in remote_pawns(&mut w) {
                remote.push(drawn_transform(&w, e));
            }
            let own = w
                .query_filtered::<euc_ecs::Entity, (With<Predicted>, With<NetPawn>)>()
                .iter(&w)
                .next()
                .unwrap();
            let simulated = *w.get::<WorldTransform>(own).unwrap();
            let offset = w.get::<euc_physics::VisualOffset>(own);
            if drawn_transform(&w, own) != Some(simulated.drawn(offset)) {
                behind += 1;
            }
        }
        (scene, remote, behind)
    };
    let (_, plain, plain_behind) = run_frames(false);
    let (scene, remote, behind) = run_frames(true);
    assert!(interpolating(&scene));
    assert_eq!(plain_behind, 0);
    assert!(
        behind > 100,
        "the own pawn was drawn between ticks on {behind} frames"
    );
    assert!(remote.len() > 600);
    assert_eq!(remote, plain);

    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            tick_interpolation: true,
            ..leading_press_setup()
        },
    );
    let resolved = run(&mut scene);
    let head = HitZone::Head as u8;
    let confirmed = resolved
        .iter()
        .filter(|r| matches!(r.verdict, HitVerdict::Confirmed { zone, .. } if zone == head))
        .count();
    assert!(resolved.len() >= 40, "{} claims", resolved.len());
    assert_eq!(confirmed, resolved.len());
}
