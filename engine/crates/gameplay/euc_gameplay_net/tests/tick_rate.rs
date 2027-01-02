//! NETC-64: sessions at 30 ticks a second, and a client that runs at another rate than its server.

mod common;

use common::*;
use euc_gameplay_net::hitreg::HitregScenarios;
use euc_gameplay_net::NetPawn;
use euc_netcode::{HitregRequest, HitregRunner, PredictedComponent};

fn at(tick_hz: u32) -> Setup {
    Setup {
        tick_hz,
        ..Setup::pawn()
    }
}

/// The course at 30 Hz on a clean link: what a client predicts is what the server runs, with no
/// correction, as at 60.
#[test]
fn a_pawn_at_30_hz_predicts_what_the_server_runs() {
    let mut scene = Scene::with(1, CLEAN, false, at(30));
    run_script(&mut scene);
    assert_eq!(scene.rollbacks(0), 0, "a clean link mispredicts nothing");
    let shared = scene.shared_ticks(0);
    assert!(shared.len() as u64 >= SCRIPT, "{}", shared.len());
    for (tick, (cp, cm, _), (sp, sm, _)) in shared {
        assert!(NetPawn::matches(&cp, &sp), "tick {tick}: {cp:?} {sp:?}");
        assert_eq!(cm, sm, "tick {tick}");
    }
    let core = scene.clients[0].replication.lock().unwrap();
    assert_eq!(core.server_tick_rate(), Some(30));
}

/// A round trip of 150 ms, the longest the spec promises, with 2 % loss each way: the clock keeps its
/// lead with no jump, the server makes up few frames, and every server state is inside the client's
/// history. With the history of 60 Hz, 250 ms, none was, and the client snapped to each.
#[test]
fn a_long_lossy_link_at_30_hz_is_reconciled() {
    let link = Link {
        latency_ms: 75.0,
        loss: 0.02,
    };
    let mut scene = Scene::with(2, link, false, at(30));
    scene.connect_and_own();
    scene.frames(150);
    let count = |scene: &Scene, i: usize| {
        let net = &scene.clients[i].netcode;
        let stats = net.inspect(|p, _, _| (p.stats().compared, p.stats().snaps));
        (net.clock_sync().unwrap().resyncs(), stats.unwrap())
    };
    let before = [count(&scene, 0), count(&scene, 1)];
    scene.frames(600);
    for (i, (jumps, (compared, snaps))) in before.into_iter().enumerate() {
        let after = count(&scene, i);
        println!("client {i}: {before:?} {after:?}");
        assert_eq!(after.0, jumps, "client {i} jumped");
        assert_eq!(after.1 .1, snaps, "client {i} snapped");
        assert!(after.1 .0 > compared + 300, "{after:?}");
        let stats = scene
            .server_netcode
            .buffer(scene.conn(i).unwrap())
            .expect("an input buffer")
            .stats;
        assert!(stats.synthesized * 20 < stats.real, "{stats:?}");
    }
}

/// The server and the client refuse each other, by name, and the client keeps the server's rate to
/// come back at. In both directions.
#[test]
fn a_client_at_another_rate_is_refused_and_told_the_servers() {
    for (server, client) in [(30, 60), (60, 30)] {
        let setup = Setup {
            client_tick_hz: Some(client),
            ..at(server)
        };
        let mut scene = Scene::with(1, CLEAN, false, setup);
        scene.try_connect_and_own().unwrap_err();
        assert!(scene.conn(0).is_none(), "it is still connected");
        let core = scene.clients[0].replication.lock().unwrap();
        let differs = core.setting_mismatch().expect("no setting is named");
        assert_eq!(differs.name, "physics.tick_hz");
        assert_eq!(
            (&*differs.local, &*differs.remote),
            (&*client.to_string(), &*server.to_string())
        );
        assert_eq!(core.server_tick_rate(), Some(server as u16));
    }
}

/// Shots at strafing players are judged at the time their shooter saw, on links up to the longest
/// round trip the spec promises: as right as at 60 Hz.
#[test]
fn hits_at_30_hz_are_judged_as_they_were_seen() {
    for profile in ["good_wifi", "cross_continent"] {
        let request = HitregRequest {
            scenario: "strafe_chest".into(),
            profile: profile.into(),
            tick_hz: 30,
            players: 4,
            max_ticks: u64::MAX,
            budget_s: 600.0,
        };
        let report = HitregScenarios::new().run(&request).unwrap();
        println!("{profile}: {report:?}");
        let v = report.verdicts;
        assert!(v.agreement().unwrap() >= 0.99, "{profile}: {v:?}");
        assert!(v.claims() > 20, "{profile}: {v:?}");
        assert!(v.too_old * 20 <= v.claims(), "{profile}: {v:?}");
    }
}
