//! GAME-41: REPL-06's spatial relevancy fed from the networked pawns, with no setup of the
//! test's own beyond placing things. Pawns 2 km apart hold neither each other nor the far
//! props; a pawn that sprints into range is held; a `TeamOnly` value reaches only its team.

mod common;
use common::*;
use euc_ecs::{Entity, Without, World};
use euc_gameplay::harness::{wp, GreyboxBuilder};
use euc_gameplay_net::NetPawn;
use euc_math::WorldPos;
use euc_netcode::Predicted;
use euc_physics::WorldTransform;
use euc_replication::{NetReplicate, NetTeam, ReplicationRegistry};

/// The strip the near pawns stand on, and the far one's pad, well clear of the course.
const Z: f64 = -500.0;
const NEAR_X: f64 = -1000.0;
/// The runner starts 165 m from pawn 0, past the 150 m pawn radius.
const RUNNER_X: f64 = NEAR_X + 165.0;
const FAR_X: f64 = 1000.0;
/// The props: one just behind pawn 0 (175 m from the runner), one beside the far pawn.
const NEAR_PROP_X: f64 = NEAR_X - 10.0;
const FAR_PROP_X: f64 = FAR_X - 20.0;

fn floors(world: &mut World) {
    GreyboxBuilder::new()
        .block(
            wp(NEAR_X - 20.0, -1.0, Z - 20.0),
            wp(RUNNER_X + 20.0, 0.0, Z + 20.0),
            900,
        )
        .block(
            wp(FAR_X - 40.0, -1.0, Z - 20.0),
            wp(FAR_X + 20.0, 0.0, Z + 20.0),
            901,
        )
        .spawn(world);
}

/// Pawn 0 near the west end of the strip, pawn 1 (the runner) 165 m east of it facing west,
/// pawn 2 on the far pad, 2 km east of pawn 0.
fn place(i: usize) -> (WorldPos, f32) {
    let west = std::f32::consts::FRAC_PI_2;
    match i {
        0 => (wp(NEAR_X, 0.0, Z), west),
        1 => (wp(RUNNER_X, 0.0, Z), west),
        _ => (wp(FAR_X, 0.0, Z), west),
    }
}

fn prop(world: &mut World, reg: &ReplicationRegistry, x: f64) {
    let e = world.spawn();
    let at = wp(x, 0.5, Z);
    world
        .insert(
            e,
            TestNpc {
                x: x as f32,
                y: 0.5,
                z: Z as f32,
                vx: 0.0,
                vz: 0.0,
            },
        )
        .unwrap();
    world.insert(e, WorldTransform::at(at)).unwrap();
    world
        .insert(
            e,
            NetReplicate {
                class: reg.class("prop").unwrap(),
                template: None,
            },
        )
        .unwrap();
}

fn server(world: &mut World, reg: &ReplicationRegistry, _pawns: &[Entity]) {
    floors(world);
    prop(world, reg, NEAR_PROP_X);
    prop(world, reg, FAR_PROP_X);
}

/// The runner sprints west once the script starts; the others stand.
fn script_for(i: usize, t: u64) -> &'static [&'static str] {
    if i == 1 && t > 0 {
        &["move_forward", "sprint"]
    } else {
        &[]
    }
}

fn far_scene() -> Scene {
    Scene::with(
        3,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            server,
            client: floors,
            place: Some(place),
            script_for: Some(script_for),
            ..Setup::pawn()
        },
    )
}

/// What client `i` holds of the others: the remote pawns' x and the props' x, rounded to metres.
fn held_by(scene: &Scene, i: usize) -> (Vec<i64>, Vec<i64>) {
    let mut w = scene.clients[i].world.lock().unwrap();
    let mut pawns: Vec<i64> = w
        .query_filtered::<&NetPawn, Without<Predicted>>()
        .iter(&w)
        .map(|p| p.x.round() as i64)
        .collect();
    let mut props: Vec<i64> = w
        .query::<&TestNpc>()
        .iter(&w)
        .map(|n| n.x.round() as i64)
        .collect();
    pawns.sort_unstable();
    props.sort_unstable();
    (pawns, props)
}

fn server_x(scene: &Scene, i: usize) -> f64 {
    let w = scene.server_world.lock().unwrap();
    w.get::<NetPawn>(scene.pawns[i])
        .map_or(f64::NAN, |p| f64::from(p.x))
}

#[test]
fn far_pawns_and_props_are_held_only_in_range() {
    let mut scene = far_scene();
    scene.connect_and_own();
    let start = script_start(&scene);
    until_server_before(&mut scene, start + 1);
    scene.frames(30);
    let (near, far) = (NEAR_PROP_X as i64, FAR_PROP_X as i64);
    // 165 m and 2 km apart: each holds only the prop beside it.
    assert!(
        server_x(&scene, 1) - NEAR_X > 150.0,
        "the runner set off early"
    );
    assert_eq!(held_by(&scene, 0), (vec![], vec![near]));
    assert_eq!(held_by(&scene, 1), (vec![], vec![]));
    assert_eq!(held_by(&scene, 2), (vec![], vec![far]));
    // The runner sprints west into range of pawn 0 and its prop.
    let mut ticks = 0;
    while server_x(&scene, 1) - NEAR_X > 100.0 {
        scene.frame();
        ticks += 1;
        assert!(ticks < 900, "the runner did not close in");
    }
    scene.frames(30);
    let (pawns0, props0) = held_by(&scene, 0);
    assert_eq!(pawns0.len(), 1, "pawn 0 does not hold the runner");
    assert!((pawns0[0] as f64 - NEAR_X) < 100.0);
    assert_eq!(props0, vec![near]);
    let (pawns1, props1) = held_by(&scene, 1);
    assert_eq!(
        pawns1,
        vec![NEAR_X as i64],
        "the runner does not hold pawn 0"
    );
    assert_eq!(props1, vec![near]);
    // The far pawn still holds nothing near, and nothing near holds it.
    assert_eq!(held_by(&scene, 2), (vec![], vec![far]));
}

/// Pawns 0 and 1 on team 1, pawn 2 on team 2, each wearing a badge, all within range.
fn team_server(world: &mut World, _reg: &ReplicationRegistry, pawns: &[Entity]) {
    for (i, &pawn) in pawns.iter().enumerate() {
        let team = if i < 2 { 1 } else { 2 };
        world.insert(pawn, NetTeam(team)).unwrap();
        world
            .insert(
                pawn,
                TeamBadge {
                    value: 100 + i as u32,
                },
            )
            .unwrap();
    }
}

/// The badges client `i` holds on other pawns.
fn badges_seen(scene: &Scene, i: usize) -> Vec<u32> {
    let mut w = scene.clients[i].world.lock().unwrap();
    let mut seen: Vec<u32> = w
        .query_filtered::<&TeamBadge, Without<Predicted>>()
        .iter(&w)
        .map(|b| b.value)
        .collect();
    seen.sort_unstable();
    seen
}

fn remote_pawns(scene: &Scene, i: usize) -> usize {
    let mut w = scene.clients[i].world.lock().unwrap();
    w.query_filtered::<&NetPawn, Without<Predicted>>()
        .iter(&w)
        .count()
}

#[test]
fn a_team_only_value_reaches_only_the_pawns_team() {
    let mut scene = Scene::with(
        3,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            server: team_server,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let start = script_start(&scene);
    until_server_before(&mut scene, start + 1);
    scene.frames(30);
    for i in 0..3 {
        assert_eq!(remote_pawns(&scene, i), 2, "client {i} holds every pawn");
    }
    assert_eq!(badges_seen(&scene, 0), vec![101]);
    assert_eq!(badges_seen(&scene, 1), vec![100]);
    assert_eq!(badges_seen(&scene, 2), Vec::<u32>::new());
}
