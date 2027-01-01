//! GAME-86: a melee swing in the attacker's view. An attacker swings at two runners, one behind
//! the other, who run from side to side in front of it while its client draws them about a tenth
//! of a second late over a 50 ms link. On every swing the server hits whoever the attacker's
//! client showed it hitting, up to the weapon's `max_targets`, and the client shows it before the
//! server has judged it.

mod common;

use std::collections::BTreeMap;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{
    eye_of, look_angles, AttributeSet, AttributeSetDef, CombatPlugin, DamageTaker, Damaged,
    TagRegistry, TagTable,
};
use euc_gameplay_net::{make_networked_weapon, NetPawn};
use euc_gameplay_weapons::{
    ActiveWeapon, ShotImpact, Weapon, WeaponDef, WeaponId, WeaponLibrary, WeaponsPlugin,
};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{NetcodeConfig, Predicted};
use euc_physics::{drawn_transform, Collider, ShapeRef, WorldTransform};
use euc_replication::{NetEntity, NetId, ReplicationRegistry};

/// A stab: its window is two ticks, so a runner can't cross it by running on.
fn blade(max_targets: u8) -> String {
    format!(
        r#"(
    name: "blade",
    fire_mode: Single,
    rpm: 120.0,
    delivery: Melee(reach_m: 2.0, radius_m: 0.1, swing_secs: 0.3, window_s: (0.1, 0.13),
        max_targets: {max_targets}),
    damage: (base: 1.0, damage_type: "Damage.Blade", falloff: [], impulse: 0.0),
    mag_size: 1,
    reload_secs: 0.0,
)"#
    )
}

const HEALTH: &str = r#"(name: "target", attributes: [
    (name: "health", default: 1000.0, min: Some(0.0), max: Some(1000.0))])"#;

const LANE_X: f64 = -18.0;
const CHEST_Y: f32 = 1.2;

fn place(i: usize) -> (WorldPos, f32) {
    let at = |z| euc_gameplay::harness::wp(LANE_X, 0.0, z);
    match i {
        0 => (at(1.0), std::f32::consts::PI),
        1 => (at(2.3), std::f32::consts::FRAC_PI_2),
        _ => (at(3.1), std::f32::consts::FRAC_PI_2),
    }
}

/// The attacker swings every 37 ticks, out of step with the runners, who never stop.
fn script_for(i: usize, t: u64) -> &'static [&'static str] {
    match i {
        0 if t >= 20 && t.is_multiple_of(37) => &["fire"],
        0 => &[],
        _ => &["move_forward"],
    }
}

/// How far to each side of the lane a runner turns back.
const TURN_M: f32 = 0.5;

/// The attacker keeps its blade on the nearer runner as drawn. A runner turns back at each side.
fn aim(world: &mut World, i: usize) -> Option<(f32, f32)> {
    let own = world
        .query_filtered::<Entity, (euc_ecs::With<Predicted>, euc_ecs::With<NetPawn>)>()
        .iter(world)
        .next()?;
    if i > 0 {
        let pawn = world.get::<NetPawn>(own)?;
        let x = pawn.x - LANE_X as f32;
        let east = x < -TURN_M || (x < TURN_M && pawn.vx >= 0.0);
        let yaw = std::f32::consts::FRAC_PI_2;
        return Some((if east { -yaw } else { yaw }, 0.0));
    }
    let eye = eye_of(world, own)?;
    let near = world
        .query_filtered::<Entity, (euc_ecs::With<NetPawn>, euc_ecs::Without<Predicted>)>()
        .iter(world)
        .filter_map(|e| drawn_transform(world, e))
        .min_by(|a, b| {
            let d = |t: &WorldTransform| t.position.relative_to(eye).length();
            d(a).total_cmp(&d(b))
        })?;
    let chest = near.position.offset(Vec3::new(0.0, CHEST_Y, 0.0));
    // A swing goes along the look from the eye, whatever shoulder the camera is over.
    Some(look_angles(chest.relative_to(eye).normalize_or_zero()))
}

fn arsenal(world: &mut World, max_targets: u8) {
    let table = TagTable {
        tags: vec!["Damage.Blade".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(WeaponDef::from_ron(&blade(max_targets)).unwrap(), &tags)
        .unwrap();
}

fn arm(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity], max_targets: u8) {
    arsenal(world, max_targets);
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    let weapon = world.spawn();
    world
        .insert(weapon, Weapon::new(WeaponId(0), pawns[0], &library))
        .unwrap();
    world.insert(pawns[0], ActiveWeapon(weapon)).unwrap();
    make_networked_weapon(world, weapon, pawns[0], 0, reg.class("weapon").unwrap()).unwrap();
    let set = AttributeSetDef::from_ron(HEALTH).unwrap();
    for &p in &pawns[1..] {
        world.insert(p, AttributeSet::new(&set)).unwrap();
        world.insert(p, DamageTaker::default()).unwrap();
    }
}

/// A thin wall between the attacker and the runners.
fn wall(world: &mut World) {
    let e = world.spawn();
    let at = euc_gameplay::harness::wp(LANE_X, 1.5, 1.6);
    world.insert(e, WorldTransform::at(at)).unwrap();
    let shape = ShapeRef::cuboid(Vec3::new(3.0, 1.5, 0.02));
    world.insert(e, Collider::new(shape)).unwrap();
}

fn setup() -> Setup {
    Setup {
        script: |_| &[],
        place: Some(place),
        script_for: Some(script_for),
        aim: Some(aim),
        client_netcode: Some(|| {
            let mut config = NetcodeConfig::default();
            config.interpolation.delay_min_ms = 80.0;
            config
        }),
        ..Setup::pawn()
    }
}

/// Whom each swing hit, in order, with the frame of its first impact.
type Hits = BTreeMap<u32, (usize, Vec<Option<NetEntity>>)>;

struct Seen {
    server: Hits,
    client: Hits,
    /// The runners, nearer first.
    runners: [NetEntity; 2],
    damaged_on_client: usize,
}

/// Every impact `world` shows this frame that it had not at the last one.
fn note(world: &mut World, frame: usize, server: bool, hits: &mut Hits) {
    for s in world.read_events::<ShotImpact>() {
        // A client can't tell who takes damage, so its impact names only what was met.
        assert!(server || s.target.is_none(), "{s:?}");
        let who = if server { s.target } else { s.hit.entity };
        let who = who.and_then(|e| world.get::<NetId>(e)).map(|n| n.0);
        hits.entry(s.shot_seq)
            .or_insert((frame, Vec::new()))
            .1
            .push(who);
    }
}

fn run(setup: Setup) -> Seen {
    let link = Link {
        latency_ms: 50.0,
        loss: 0.0,
    };
    let mut scene = Scene::with(3, link, false, setup);
    scene.connect_and_own();
    // Past the view-time warm-up.
    scene.frames(90);
    let runners = {
        let w = scene.server_world.lock().unwrap();
        [1, 2].map(|i| w.get::<NetId>(scene.pawns[i]).unwrap().0)
    };
    let mut seen = Seen {
        server: Hits::new(),
        client: Hits::new(),
        runners,
        damaged_on_client: 0,
    };
    for frame in 0..400 {
        scene.frame();
        let mut w = scene.server_world.lock().unwrap();
        note(&mut w, frame, true, &mut seen.server);
        drop(w);
        let mut w = scene.clients[0].world.lock().unwrap();
        note(&mut w, frame, false, &mut seen.client);
        seen.damaged_on_client += w.read_events::<Damaged>().len();
    }
    // A swing one side had not reached yet at either end.
    let both = |a: &Hits, b: &Hits| -> Hits {
        a.iter()
            .filter(|(s, _)| b.contains_key(s) && **s > *a.keys().next().unwrap())
            .map(|(s, h)| (*s, h.clone()))
            .collect()
    };
    println!("server {:?}\nclient {:?}", seen.server, seen.client);
    let (server, client) = (
        both(&seen.server, &seen.client),
        both(&seen.client, &seen.server),
    );
    assert!(server.len() >= 8, "{server:?}");
    (seen.server, seen.client) = (server, client);
    seen
}

/// Both sides agree on every swing, and the client shows its hits before the server has them.
fn agrees(seen: &Seen) {
    for (shot, (at, hits)) in &seen.client {
        let (judged, server) = &seen.server[shot];
        assert_eq!(hits, server, "swing {shot}");
        assert!(
            at < judged,
            "swing {shot} shown at {at}, judged at {judged}"
        );
    }
    assert_eq!(seen.damaged_on_client, 0, "the server alone hurts");
}

#[test]
fn a_swing_hits_everybody_the_attacker_saw_it_meet() {
    let seen = run(Setup {
        server: |w, r, p| arm(w, r, p, 4),
        client: |w| arsenal(w, 4),
        ..setup()
    });
    agrees(&seen);
    let [near, far] = seen.runners.map(Some);
    let all = || seen.server.values().map(|(_, hits)| hits);
    assert!(all().all(|h| h[0] == near), "{:?}", seen.server);
    assert!(
        all().filter(|h| ***h == [near, far]).count() >= 3,
        "{:?}",
        seen.server
    );
}

#[test]
fn a_stab_for_one_stops_in_the_nearer() {
    let seen = run(Setup {
        server: |w, r, p| arm(w, r, p, 1),
        client: |w| arsenal(w, 1),
        ..setup()
    });
    agrees(&seen);
    let near = Some(seen.runners[0]);
    assert!(
        seen.server.values().all(|(_, h)| *h == [near]),
        "{:?}",
        seen.server
    );
}

#[test]
fn a_wall_stops_a_swing_and_is_struck_once() {
    let seen = run(Setup {
        server: |w, r, p| {
            arm(w, r, p, 4);
            wall(w);
        },
        client: |w| {
            arsenal(w, 4);
            wall(w);
        },
        ..setup()
    });
    agrees(&seen);
    assert!(
        seen.server.values().all(|(_, h)| *h == [None]),
        "{:?}",
        seen.server
    );
}
