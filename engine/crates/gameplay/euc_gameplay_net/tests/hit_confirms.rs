//! NETC-49: a projectile's impact and a melee swing are confirmed to the shooter as hitscan fire
//! is (NETC-32): a `FireOutcome` from the server once the fire event is judged, through the same
//! relevancy rule and ring, into the shooter's `HitConfirmInbox`. A shooter at z = 1 faces its
//! target across open floor and fires at the target's chest as its client draws it: rockets from
//! 8 m, a sword from 1.5 m. A miss is confirmed too, with no hit.

mod common;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{
    eye_of, look_angles_to, AttributeSet, AttributeSetDef, CombatPlugin, DamageTaker, TagRegistry,
    TagTable,
};
use euc_gameplay_net::{make_networked_weapon, NetPawn, PendingOutcomes};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{FireOutcome, HitConfirmInbox, HitConfirmed, NetcodeConfig, Predicted};
use euc_physics::drawn_transform;
use euc_replication::{NetId, ReplicationRegistry};

/// One rocket every half second, at 30 m/s: about 15 ticks to the target.
const ROCKET: &str = r#"(
    name: "confirm_rocket",
    fire_mode: Auto,
    rpm: 120.0,
    delivery: Projectile(speed_mps: 30.0, gravity_scale: 0.0, radius_m: 0.05, lifetime_s: 1.5),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
)"#;

/// Three pellets a shot, close together.
const SHOTGUN: &str = r#"(
    name: "confirm_shotgun",
    fire_mode: Auto,
    rpm: 120.0,
    delivery: Projectile(speed_mps: 60.0, gravity_scale: 0.0, radius_m: 0.05, lifetime_s: 1.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
    spread: (base_deg: 0.5, per_shot_deg: 0.0, max_deg: 0.5, recovery_deg_per_s: 0.0, aim_multiplier: 1.0),
    pellets: 3,
)"#;

/// A swing a second at most, one a press.
const SWORD: &str = r#"(
    name: "confirm_sword",
    fire_mode: Single,
    rpm: 60.0,
    delivery: Melee(reach_m: 2.0, radius_m: 0.3, swing_secs: 0.5, window_s: (0.1, 0.3)),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1,
    reload_secs: 0.0,
)"#;

const LANE_X: f64 = -18.0;
/// Chest height, on the capsule.
const CHEST_Y: f32 = 1.2;

#[derive(Clone, Copy)]
enum Arm {
    Rocket,
    Shotgun,
    Sword,
}

/// Where the target stands: 8 m off for a projectile, 1.5 m for the sword.
fn target_z(arm: Arm) -> f64 {
    match arm {
        Arm::Sword => 2.5,
        _ => 9.0,
    }
}

fn arsenal_with(world: &mut World, def: &str) {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(WeaponDef::from_ron(def).unwrap(), &tags)
        .unwrap();
}

const HEALTH: &str = r#"(name: "target", attributes: [
    (name: "health", default: 1000.0, min: Some(0.0), max: Some(1000.0))])"#;

fn arm_with(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity], def: &str) {
    arsenal_with(world, def);
    let class = reg.class("weapon").unwrap();
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    let id = euc_gameplay_weapons::WeaponId(0);
    let weapon = world.spawn();
    world
        .insert(weapon, Weapon::new(id, pawns[0], &library).with_seed(0xC0))
        .unwrap();
    world.insert(pawns[0], ActiveWeapon(weapon)).unwrap();
    make_networked_weapon(world, weapon, pawns[0], 0, class).unwrap();
    let set = AttributeSetDef::from_ron(HEALTH).unwrap();
    world.insert(pawns[1], AttributeSet::new(&set)).unwrap();
    world.insert(pawns[1], DamageTaker::default()).unwrap();
}

/// The shooter holds the trigger, released for two ticks a second so a single-fire weapon
/// fires again.
fn script_for(i: usize, t: u64) -> &'static [&'static str] {
    if i == 0 && t >= 20 && t % 60 >= 2 {
        &["fire"]
    } else {
        &[]
    }
}

/// The shooter looks at its target's chest as drawn, or, to miss, well to its side.
fn aim_at(world: &mut World, i: usize, miss: bool) -> Option<(f32, f32)> {
    if i == 1 {
        return Some((0.0, 0.0));
    }
    let own = world
        .query_filtered::<Entity, (euc_ecs::With<Predicted>, euc_ecs::With<NetPawn>)>()
        .iter(world)
        .next()?;
    let target = world
        .query_filtered::<Entity, (euc_ecs::With<NetPawn>, euc_ecs::Without<Predicted>)>()
        .iter(world)
        .next()?;
    let drawn = drawn_transform(world, target)?;
    let side = if miss { 6.0 } else { 0.0 };
    let point = drawn
        .position
        .offset(drawn.rotation.rotate(Vec3::new(side, CHEST_Y, 0.0)));
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

fn late_drawing() -> NetcodeConfig {
    let mut config = NetcodeConfig::default();
    config.interpolation.delay_min_ms = 80.0;
    config
}

macro_rules! scene_for {
    ($def:expr, $z:expr, $miss:expr) => {{
        fn place(i: usize) -> (WorldPos, f32) {
            if i == 0 {
                (
                    euc_gameplay::harness::wp(LANE_X, 0.0, 1.0),
                    std::f32::consts::PI,
                )
            } else {
                (euc_gameplay::harness::wp(LANE_X, 0.0, $z), 0.0)
            }
        }
        Scene::with(
            2,
            Link {
                latency_ms: 50.0,
                loss: 0.0,
            },
            false,
            Setup {
                script: |_| &[],
                server: |w, r, p| arm_with(w, r, p, $def),
                client: |w| arsenal_with(w, $def),
                place: Some(place),
                script_for: Some(script_for),
                aim: Some(|w, i| aim_at(w, i, $miss)),
                server_netcode: None,
                joins_at_once: None,
                server_workers: None,
                tick_hz: 60,
                client_tick_hz: None,
                client_netcode: Some(late_drawing),
                frames_per_tick: 1,
                press_views: false,
                press_ignored: false,
                tick_interpolation: false,
                frame_presentation: false,
                camera: None,
                channels: None,
                server_plugins: None,
                client_plugins: None,
                anim: false,
                anim_server_only: false,
                anim_predict: None,
                before_anim_predict: None,
                client_on_other_step: false,
                vehicles: false,
                backs: false,
                host_script: None,
                before_predict: None,
            },
        )
    }};
}

fn scene(arm: Arm, miss: bool) -> Scene {
    match (arm, miss) {
        (Arm::Rocket, false) => scene_for!(ROCKET, 9.0, false),
        (Arm::Rocket, true) => scene_for!(ROCKET, 9.0, true),
        (Arm::Shotgun, _) => scene_for!(SHOTGUN, 9.0, false),
        (Arm::Sword, false) => scene_for!(SWORD, 2.5, false),
        (Arm::Sword, true) => scene_for!(SWORD, 2.5, true),
    }
}

/// What the server judged and the shooter's client was told over `frames` frames.
struct Seen {
    outcomes: Vec<FireOutcome>,
    confirms: Vec<HitConfirmed>,
    target: euc_replication::NetEntity,
}

fn run(arm: Arm, miss: bool, frames: usize) -> (Scene, Seen) {
    assert_eq!(target_z(arm) > 3.0, !matches!(arm, Arm::Sword));
    let mut scene = scene(arm, miss);
    scene.connect_and_own();
    let start = script_start(&scene);
    until_server_before(&mut scene, start + 90);
    let target = {
        let w = scene.server_world.lock().unwrap();
        w.get::<NetId>(scene.pawns[1]).unwrap().0
    };
    let mut seen = Seen {
        outcomes: Vec::new(),
        confirms: Vec::new(),
        target,
    };
    for _ in 0..frames {
        scene.frame();
        seen.outcomes.extend(
            scene
                .server_world
                .lock()
                .unwrap()
                .read_events::<FireOutcome>(),
        );
        let mut w = scene.clients[0].world.lock().unwrap();
        if let Some(inbox) = w.resource_mut::<HitConfirmInbox>() {
            seen.confirms.extend(inbox.drain());
        }
    }
    seen.outcomes.dedup();
    (scene, seen)
}

fn pending(scene: &Scene) -> usize {
    scene
        .server_world
        .lock()
        .unwrap()
        .resource::<PendingOutcomes>()
        .map_or(0, |p| p.len())
}

#[test]
fn a_rocket_hit_is_confirmed_to_its_shooter() {
    let (scene, seen) = run(Arm::Rocket, false, 120);
    // About four rockets fired in two seconds, each judged when it lands, about 15 ticks out.
    assert!(seen.outcomes.len() >= 3, "{:?}", seen.outcomes);
    for o in &seen.outcomes {
        assert_eq!(o.shooter, scene.conn(0).unwrap());
        let hits: Vec<_> = o.hits.iter().collect();
        assert_eq!(hits.len(), 1, "{o:?}");
        assert_eq!(hits[0].target, seen.target);
    }
    let hits: Vec<&HitConfirmed> = seen.confirms.iter().filter(|c| c.hits > 0).collect();
    assert!(hits.len() >= 3, "{:?}", seen.confirms);
    assert!(hits
        .iter()
        .all(|c| c.slot == 0 && c.hits == 1 && c.zone.is_some()));
    // Each confirm reaches the client once, however often it is repeated.
    let mut shots: Vec<u8> = seen.confirms.iter().map(|c| c.shot).collect();
    let n = shots.len();
    shots.sort_unstable();
    shots.dedup();
    assert_eq!(shots.len(), n, "{:?}", seen.confirms);
    // A rocket still in flight leaves at most its own event open.
    assert!(pending(&scene) <= 1, "{}", pending(&scene));
}

#[test]
fn a_rocket_that_misses_is_confirmed_with_no_hit() {
    let (_, seen) = run(Arm::Rocket, true, 120);
    assert!(seen.outcomes.len() >= 3, "{:?}", seen.outcomes);
    assert!(seen.outcomes.iter().all(|o| o.hits.is_empty()));
    assert!(seen.confirms.len() >= 3, "{:?}", seen.confirms);
    assert!(seen
        .confirms
        .iter()
        .all(|c| c.hits == 0 && c.zone.is_none()));
}

#[test]
fn a_shotguns_pellets_are_confirmed_once_for_their_shot() {
    let (_, seen) = run(Arm::Shotgun, false, 120);
    assert!(seen.outcomes.len() >= 3, "{:?}", seen.outcomes);
    // One outcome a shot, sent when its last pellet lands, counting every pellet that hit.
    for o in &seen.outcomes {
        assert_eq!(o.hits.len(), 3, "{o:?}");
    }
    let hits: Vec<&HitConfirmed> = seen.confirms.iter().filter(|c| c.hits > 0).collect();
    assert!(hits.len() >= 3, "{:?}", seen.confirms);
    assert!(hits.iter().all(|c| c.hits == 3), "{:?}", seen.confirms);
}

#[test]
fn a_sword_hit_is_confirmed_when_the_swing_ends() {
    let (scene, seen) = run(Arm::Sword, false, 150);
    // A swing a second, for 0.5 s each.
    assert!(seen.outcomes.len() >= 2, "{:?}", seen.outcomes);
    for o in &seen.outcomes {
        assert_eq!(o.shooter, scene.conn(0).unwrap());
        let hits: Vec<_> = o.hits.iter().collect();
        assert_eq!(hits.len(), 1, "each target once a swing: {o:?}");
        assert_eq!(hits[0].target, seen.target);
    }
    let hits: Vec<&HitConfirmed> = seen.confirms.iter().filter(|c| c.hits > 0).collect();
    assert!(hits.len() >= 2, "{:?}", seen.confirms);
    assert!(hits.iter().all(|c| c.hits == 1 && c.zone.is_some()));
}

#[test]
fn a_sword_swung_at_air_is_confirmed_with_no_hit() {
    let (_, seen) = run(Arm::Sword, true, 150);
    assert!(seen.outcomes.len() >= 2, "{:?}", seen.outcomes);
    assert!(seen.outcomes.iter().all(|o| o.hits.is_empty()));
    assert!(
        seen.confirms.iter().all(|c| c.hits == 0),
        "{:?}",
        seen.confirms
    );
    assert!(seen.confirms.len() >= 2, "{:?}", seen.confirms);
}
