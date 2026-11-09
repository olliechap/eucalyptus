//! ACHT-03's review line, "Margins prevent pop-in at corners", on the networked harness: the
//! server runs anti-cheat's visibility policy over real replication, and client 0 predicts its
//! own eye while it draws client 1's pawn between received states.
//!
//! Three cases, each under `good_wifi` and `cross_continent`:
//! - **the peek**: client 0 strafes at a sprint out from behind a wall's edge toward a pawn
//!   standing past it;
//! - **the sprint-out**: client 1 sprints out from behind a wall across client 0's line of sight;
//! - **the jump-peek**: client 0 jumps behind a 2.4 m crate with a pawn standing beyond it.
//!
//! In each, the target is out of sight before the action: in the peek and the sprint-out the
//! policy hides it (client 0 has no copy), and in the jump-peek the margin already sends it,
//! since a jump from standing could reveal it. Client 0 then holds it with at least two
//! interpolation samples before the first frame in which a ray from its predicted eye to the
//! target's drawn chest or head is clear in its own world. The lead (frames from holding
//! to the first clear ray) is printed for the Built note and must be at least 0.

mod common;

use common::*;
use euc_anticheat::{install_visibility, AntiCheatSettings, VisibilityConfig};
use euc_ecs::{Entity, With, Without, World};
use euc_gameplay::harness::{GreyboxBuilder, FACE_PLUS_X};
use euc_gameplay_net::NetPawn;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_netcode::{InterpolationBuffer, InterpolationClock, Predicted, ServerMotion};
use euc_physics::{drawn_transform, PhysicsWorld, QueryFilter, Ray};
use euc_replication::{NetViews, Owner, ReplicationRegistry};
use euc_transport::ConnectionId;
use euc_transport::NetConditioner;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Facing -Z.
const FACE_MINUS_Z: f32 = 0.0;

// The peek: a wall from z = 8 out across the far side of the floor, 2 m in front of the viewer;
// the viewer stands behind it at z = 12 and strafes to -Z past its edge; the target stands 24 m
// away at z = 14.
fn peek_blocks(world: &mut World) {
    GreyboxBuilder::new()
        .block(wp(-16.0, 0.0, 8.0), wp(-15.0, 3.0, 21.0), 0)
        .spawn(world);
}

fn peek_place(i: usize) -> (WorldPos, f32) {
    match i {
        0 => (wp(-18.0, 0.0, 12.0), FACE_PLUS_X),
        _ => (wp(6.0, 0.0, 14.0), FACE_PLUS_X),
    }
}

fn peek_script(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 90..200) => &["move_left", "sprint"],
        _ => &[],
    }
}

// The sprint-out: the viewer stands at z = 4; a wall at x = -6 hides the target at x = 5,
// z = 16, which sprints to -Z across the viewer's line of sight.
fn sprint_blocks(world: &mut World) {
    GreyboxBuilder::new()
        .block(wp(-6.0, 0.0, 8.0), wp(-5.0, 3.0, 21.0), 0)
        .spawn(world);
}

fn sprint_place(i: usize) -> (WorldPos, f32) {
    match i {
        0 => (wp(-18.0, 0.0, 4.0), FACE_PLUS_X),
        _ => (wp(5.0, 0.0, 16.0), FACE_MINUS_Z),
    }
}

fn sprint_script(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (1, 90..200) => &["move_forward", "sprint"],
        _ => &[],
    }
}

// The jump-peek: a crate 2.4 m tall 2 m in front of the viewer, which a standing eye and the
// margin's rise cannot see over and the top of a jump can; the target stands 24 m away.
fn jump_blocks(world: &mut World) {
    GreyboxBuilder::new()
        .block(wp(-16.0, 0.0, -3.0), wp(-15.0, 2.4, 3.0), 0)
        .spawn(world);
}

fn jump_place(i: usize) -> (WorldPos, f32) {
    match i {
        0 => (wp(-18.0, 0.0, 0.0), FACE_PLUS_X),
        _ => (wp(6.0, 0.0, 0.0), FACE_PLUS_X),
    }
}

fn jump_script(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 90..96) | (0, 150..156) => &["jump"],
        _ => &[],
    }
}

fn install(world: &mut World, reg: &ReplicationRegistry) {
    install_visibility(
        world,
        reg,
        &AntiCheatSettings::default(),
        VisibilityConfig::default(),
    )
    .unwrap();
}

fn peek_server(world: &mut World, reg: &ReplicationRegistry, _: &[Entity]) {
    peek_blocks(world);
    install(world, reg);
}
fn sprint_server(world: &mut World, reg: &ReplicationRegistry, _: &[Entity]) {
    sprint_blocks(world);
    install(world, reg);
}
fn jump_server(world: &mut World, reg: &ReplicationRegistry, _: &[Entity]) {
    jump_blocks(world);
    install(world, reg);
}

struct Case {
    name: &'static str,
    server: fn(&mut World, &ReplicationRegistry, &[Entity]),
    client: fn(&mut World),
    place: fn(usize) -> (WorldPos, f32),
    script: fn(usize, u64) -> &'static [&'static str],
    /// Whether the policy hides the target before the action. A target a jump could reveal is
    /// kept from the start: the margin's rise is the jump's whole apex once the client's lead is
    /// a quarter of a second, longer than the climb's first ~0.86 m takes.
    hidden_first: bool,
}

const CASES: [Case; 3] = [
    Case {
        name: "peek",
        server: peek_server,
        client: peek_blocks,
        place: peek_place,
        script: peek_script,
        hidden_first: true,
    },
    Case {
        name: "sprint-out",
        server: sprint_server,
        client: sprint_blocks,
        place: sprint_place,
        script: sprint_script,
        hidden_first: true,
    },
    Case {
        name: "jump-peek",
        server: jump_server,
        client: jump_blocks,
        place: jump_place,
        script: jump_script,
        hidden_first: false,
    },
];

/// Client 0's view of the target this frame: whether it has the target's entity at all, whether
/// it holds it with two samples, and whether a ray from its predicted eye to the target's drawn
/// chest or head is clear.
fn look(world: &mut World) -> (bool, bool, bool) {
    let own = world
        .query_filtered::<Entity, (With<NetPawn>, With<Predicted>)>()
        .iter(world)
        .next();
    let remote = world
        .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
        .iter(world)
        .next();
    let (Some(own), Some(remote)) = (own, remote) else {
        return (remote.is_some(), false, false);
    };
    let held = world
        .get::<InterpolationBuffer<NetPawn>>(remote)
        .is_some_and(|b| b.len() >= 2);
    let (Some(eye), Some(drawn), Some(physics)) = (
        euc_gameplay::eye_of(world, own),
        drawn_transform(world, remote),
        world.resource::<PhysicsWorld>(),
    ) else {
        return (true, held, false);
    };
    let query = physics.query();
    let filter = QueryFilter::default().skip_rewound();
    let clear = [1.2f64, 1.6].iter().any(|h| {
        let to = DVec3::new(
            drawn.position.0.x,
            drawn.position.0.y + h,
            drawn.position.0.z,
        );
        let d = DVec3::new(to.x - eye.0.x, to.y - eye.0.y, to.z - eye.0.z);
        let len = d.length();
        let dir = Vec3::new((d.x / len) as f32, (d.y / len) as f32, (d.z / len) as f32);
        query
            .raycast(&Ray::new(eye, dir, len as f32), &filter)
            .is_none_or(|hit| f64::from(hit.distance) >= len - 0.01)
    });
    (true, held, clear)
}

/// One case's leads: on client 0 (frames from holding the target with two samples to its first
/// clear ray) and on the server (ticks from the target first relevant to client 0 to the server
/// tick of that ray), with client 0's interpolation delay and smoothed RTT then.
struct Leads {
    client_frames: i64,
    server_ms: f64,
    interp_ms: f64,
    srtt_ms: f64,
}

/// Runs one case under `profile`.
fn run(case: &Case, profile: &str) -> Leads {
    let mut scene = Scene::with_conditioners(
        2,
        |_| NetConditioner::profile(profile).unwrap(),
        false,
        Setup {
            server: case.server,
            client: case.client,
            place: Some(case.place),
            script_for: Some(case.script),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let start = script_start(&scene);
    let (viewer, target) = {
        let w = scene.server_world.lock().unwrap();
        (w.get::<Owner>(scene.pawns[0]).unwrap().0, scene.pawns[1])
    };
    let net = scene
        .replication
        .lock()
        .unwrap()
        .net_entity(target)
        .unwrap();
    let mut hidden_before = false;
    let mut held_from: Option<u64> = None;
    let mut relevant_from: Option<u64> = None;
    let mut first_clear: Option<(u64, bool, u64, f64, f64)> = None;
    for frame in 0..420u64 {
        scene.frame();
        let tick = scene
            .server_world
            .lock()
            .unwrap()
            .resource::<euc_netcode::ServerInputs>()
            .map_or(0, |i| i.tick);
        let t = tick.saturating_sub(start);
        let relevant = scene.replication.lock().unwrap().is_relevant(viewer, net);
        let (present, held, clear) = look(&mut scene.clients[0].world.lock().unwrap());
        // Before the action, once the views have settled, the standing eye has no clear ray.
        // A hidden target is absent from client 0 (a client never receives an entity the
        // policy drops); a target the action could reveal is already there.
        if (60..90).contains(&t) {
            assert_eq!(
                present, !case.hidden_first,
                "{} on {profile}: client 0 has the target {present} at tick {t}",
                case.name
            );
            hidden_before = !clear;
        }
        if t < 60 {
            continue;
        }
        match (relevant, relevant_from) {
            (true, None) => relevant_from = Some(tick),
            (false, Some(_)) if first_clear.is_none() => relevant_from = None,
            _ => {}
        }
        match (held, held_from) {
            (true, None) => held_from = Some(frame),
            (false, Some(_)) if first_clear.is_none() => held_from = None,
            _ => {}
        }
        if clear && first_clear.is_none() {
            let client = &scene.clients[0];
            let interp = client
                .world
                .lock()
                .unwrap()
                .resource::<InterpolationClock>()
                .map_or(0.0, |c| f64::from(c.delay_ms()));
            let srtt = client
                ._endpoint
                .lock()
                .unwrap()
                .connections()
                .next()
                .map_or(0.0, |c| f64::from(c.stats().srtt_ms));
            first_clear = Some((frame, held, tick, interp, srtt));
        }
    }
    assert!(
        hidden_before,
        "{} on {profile}: the target was in sight before the action",
        case.name
    );
    let (clear_at, held_then, clear_tick, interp_ms, srtt_ms) = first_clear.unwrap_or_else(|| {
        panic!(
            "{} on {profile}: the target never came into sight",
            case.name
        )
    });
    assert!(
        held_then,
        "{} on {profile}: in sight at frame {clear_at} but not held",
        case.name
    );
    let client_frames = clear_at as i64 - held_from.unwrap() as i64;
    let server_ms =
        clear_tick.saturating_sub(relevant_from.unwrap()) as f64 * 1000.0 / f64::from(HZ);
    let ms = |frames: i64| frames as f64 * 1000.0 / f64::from(HZ);
    if case.hidden_first {
        println!(
            "{} on {profile}: client lead {client_frames} frames ({:.0} ms); server lead \
             {server_ms:.0} ms against interp {interp_ms:.0} ms + srtt {srtt_ms:.0} ms",
            case.name,
            ms(client_frames)
        );
    } else {
        println!(
            "{} on {profile}: kept throughout by the rise margin (in sight {:.0} ms after the \
             script's first jump frame)",
            case.name,
            ms(client_frames)
        );
    }
    Leads {
        client_frames,
        server_ms,
        interp_ms,
        srtt_ms,
    }
}

#[test]
fn margins_prevent_pop_in_at_corners() {
    let mut smallest = i64::MAX;
    for profile in ["good_wifi", "cross_continent"] {
        for case in &CASES {
            let l = run(case, profile);
            assert!(
                l.client_frames >= 0,
                "{} on {profile}: lead {}",
                case.name,
                l.client_frames
            );
            if case.hidden_first {
                // Sent at least an interpolation delay and a round trip before it is seen.
                assert!(
                    l.server_ms >= l.interp_ms + l.srtt_ms,
                    "{} on {profile}: server lead {} ms under interp {} + srtt {}",
                    case.name,
                    l.server_ms,
                    l.interp_ms,
                    l.srtt_ms
                );
                smallest = smallest.min(l.client_frames);
            }
        }
    }
    println!("smallest client lead of a hidden target: {smallest} frames");
}

fn third_person_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    install(world, reg);
    world
        .insert(
            pawns[0],
            euc_gameplay_net::NetViewKind::ThirdPerson {
                follow_distance_m: 4.0,
            },
        )
        .unwrap();
}

/// A third-person pawn's client views from the centre of its camera's boom: the follow distance
/// behind the eye along the look. Its record carries the shoulder offset, which the policy adds
/// to its sideways margin on both sides, so either shoulder and a swap are covered.
#[test]
fn a_third_person_view_is_the_boom_centre_and_its_shoulder_widens_the_margin() {
    let mut scene = Scene::with_conditioners(
        2,
        |_| NetConditioner::profile("lan").unwrap(),
        false,
        Setup {
            server: third_person_server,
            place: Some(peek_place),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    for _ in 0..30 {
        scene.frame();
    }
    let mut world = scene.server_world.lock().unwrap();
    let mut pawns: Vec<(Entity, ConnectionId)> = world
        .query::<(Entity, &Owner)>()
        .iter(&world)
        .map(|(e, o)| (e, o.0))
        .collect();
    pawns.retain(|(e, _)| world.get::<NetPawn>(*e).is_some());
    pawns.sort_unstable_by_key(|(e, _)| e.to_bits());
    let views = world.resource::<NetViews>().unwrap();
    for (i, &(pawn, conn)) in pawns.iter().enumerate() {
        let eye = euc_gameplay::eye_of(&world, pawn).unwrap();
        let view = views.view(conn).unwrap();
        let d = DVec3::new(
            view.position.0.x - eye.0.x,
            view.position.0.y - eye.0.y,
            view.position.0.z - eye.0.z,
        );
        let side = world.get::<ServerMotion>(pawn).unwrap().view_side_m;
        if world.get::<euc_gameplay_net::NetViewKind>(pawn).is_none() {
            assert!(
                d.length() < 1e-6,
                "pawn {i}: a first-person view is the eye"
            );
            assert_eq!(side, 0.0, "pawn {i}: no shoulder in first person");
            continue;
        }
        let look = view.direction;
        let back = -(d.x * f64::from(look.x) + d.y * f64::from(look.y) + d.z * f64::from(look.z));
        assert!(
            (back - 4.0).abs() < 1e-3,
            "pawn {i}: {back} m behind the eye"
        );
        assert!(
            (d.length() - 4.0).abs() < 1e-3,
            "pawn {i}: on the boom's centre line"
        );
        let shoulder = world
            .get::<euc_gameplay::AimRig>(pawn)
            .map_or(0.0, |r| r.shoulder_offset.abs());
        assert_eq!(side, shoulder, "pawn {i}: the shoulder in the record");
    }
    assert!(pawns
        .iter()
        .any(|&(p, _)| world.get::<euc_gameplay_net::NetViewKind>(p).is_some()));
}

/// A straight, slow projectile: two seconds of flight, 60 m.
const SHELL: &str = r#"(
    name: "test_shell",
    fire_mode: Single,
    rpm: 60.0,
    delivery: Projectile(speed_mps: 30.0, gravity_scale: 0.0, lifetime_s: 2.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 4,
    reload_secs: 0.5,
)"#;

fn shell_arsenal(world: &mut World) -> euc_gameplay_weapons::WeaponId {
    let table = euc_gameplay::TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(euc_gameplay::TagRegistry::from_table(&table).unwrap());
    euc_gameplay::CombatPlugin.install(world);
    euc_gameplay_weapons::WeaponsPlugin.install(world);
    let tags = world
        .resource::<euc_gameplay::TagRegistry>()
        .unwrap()
        .clone();
    world
        .resource_mut::<euc_gameplay_weapons::WeaponLibrary>()
        .unwrap()
        .add(
            euc_gameplay_weapons::WeaponDef::from_ron(SHELL).unwrap(),
            &tags,
        )
        .unwrap()
}

/// Client 1's pawn armed with the shell; the policy on.
fn shell_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    let id = shell_arsenal(world);
    let library = world
        .resource::<euc_gameplay_weapons::WeaponLibrary>()
        .unwrap()
        .clone();
    let weapon = world.spawn();
    world
        .insert(
            weapon,
            euc_gameplay_weapons::Weapon::new(id, pawns[1], &library).with_seed(7),
        )
        .unwrap();
    world
        .insert(pawns[1], euc_gameplay_weapons::ActiveWeapon(weapon))
        .unwrap();
    euc_gameplay_net::make_networked_weapon(
        world,
        weapon,
        pawns[1],
        0,
        reg.class("weapon").unwrap(),
    )
    .unwrap();
    install(world, reg);
}

fn shell_server_walled(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    shell_wall(world);
    shell_server(world, reg, pawns);
}

/// A wall 3 m tall across the whole floor between the two pawns.
fn shell_wall(world: &mut World) {
    GreyboxBuilder::new()
        .block(wp(-6.0, 0.0, -3.0), wp(-5.0, 3.0, 21.0), 0)
        .spawn(world);
}

fn shell_client(world: &mut World) {
    shell_arsenal(world);
}

fn shell_client_walled(world: &mut World) {
    shell_wall(world);
    shell_client(world);
}

fn shell_place(i: usize) -> (WorldPos, f32) {
    match i {
        0 => (wp(-18.0, 0.0, 0.0), FACE_PLUS_X),
        _ => (wp(20.0, 0.0, 0.0), FACE_PLUS_X),
    }
}

/// Client 1 fires once, away from client 0.
fn shell_script(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (1, 30) => &["fire"],
        _ => &[],
    }
}

/// The frames on which client 0 held a copy of client 1's projectile.
fn shell_frames(walled: bool) -> usize {
    let mut scene = Scene::with_conditioners(
        2,
        |_| NetConditioner::profile("good_wifi").unwrap(),
        false,
        Setup {
            server: if walled {
                shell_server_walled
            } else {
                shell_server
            },
            client: if walled {
                shell_client_walled
            } else {
                shell_client
            },
            place: Some(shell_place),
            script_for: Some(shell_script),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let mut fired = false;
    let mut frames = 0;
    for _ in 0..240 {
        scene.frame();
        {
            let mut w = scene.server_world.lock().unwrap();
            fired |= w
                .query::<(Entity, &euc_gameplay_net::NetProjectile)>()
                .iter(&w)
                .next()
                .is_some();
        }
        let mut w = scene.clients[0].world.lock().unwrap();
        if w.query::<(Entity, &euc_gameplay_net::NetProjectile)>()
            .iter(&w)
            .next()
            .is_some()
        {
            frames += 1;
        }
    }
    assert!(fired, "the server fired no projectile");
    frames
}

/// F1 of the ACHT-03 review: projectiles are judged by their own class. A projectile fired away
/// from client 0 behind a wall never reaches it; with no wall it does.
#[test]
fn a_projectile_behind_a_wall_never_reaches_the_client() {
    assert_eq!(
        shell_frames(true),
        0,
        "a hidden projectile reached client 0"
    );
    assert!(
        shell_frames(false) > 30,
        "an open projectile never reached client 0"
    );
}
