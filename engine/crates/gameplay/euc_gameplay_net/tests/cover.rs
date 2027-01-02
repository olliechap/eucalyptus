//! NETC-07: the cover rule over the network. A shooter at z = 1 faces its target 8 m away at
//! z = 9 across open floor, and fires at the target's chest as its client draws it, over a
//! 50 ms link with remote players drawn at least 80 ms back: each shot is rewound about 13
//! ticks. A wall stands to the target's east (the plane x = -16.5). Partway through, the server
//! moves the target 4 m east, behind the wall. A shot processed while the shooter still saw the
//! target in the open, but after the target had been behind the wall for longer than
//! `netcode.cover_grace_ms` (100 ms, 6 ticks), is refused: `Rejected(TargetInCover)` and no
//! damage. With the rule off the same shot hits.

mod common;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{
    eye_of, look_angles_to, AttributeSet, AttributeSetDef, CombatPlugin, DamageSource, DamageTaker,
    Damaged, TagRegistry, TagTable,
};
use euc_gameplay_net::{make_networked_weapon, NetPawn};
use euc_gameplay_weapons::{
    ActiveWeapon, ProjectileShot, ShotImpact, Weapon, WeaponDef, WeaponFired, WeaponLibrary,
    WeaponsPlugin,
};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{
    HitRejectReason, HitResolved, HitVerdict, LagCompensator, NetcodeConfig, Predicted,
};
use euc_physics::{drawn_transform, Collider, ShapeRef, WorldTransform};
use euc_replication::ReplicationRegistry;

const RIFLE: &str = r#"(
    name: "cover_rifle",
    fire_mode: Auto,
    rpm: 300.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
)"#;

/// One rocket every half second, at 30 m/s: about 15 ticks to the target.
const ROCKET: &str = r#"(
    name: "cover_rocket",
    fire_mode: Auto,
    rpm: 120.0,
    delivery: Projectile(speed_mps: 30.0, gravity_scale: 0.0, radius_m: 0.05, lifetime_s: 1.5),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
)"#;

/// A stab every half second whose window is ticks 3 and 4 of its swing.
const BLADE: &str = r#"(
    name: "cover_blade",
    fire_mode: Auto,
    rpm: 120.0,
    delivery: Melee(reach_m: 2.0, radius_m: 0.1, swing_secs: 0.3, window_s: (0.05, 0.08)),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1,
    reload_secs: 0.0,
)"#;

/// The shooter's x, and how far east the target is moved.
const LANE_X: f64 = -18.0;
const MOVE_EAST: f32 = 4.0;
/// Chest height, on the capsule.
const CHEST_Y: f32 = 1.2;

fn place(i: usize) -> (WorldPos, f32) {
    if i == 0 {
        (
            euc_gameplay::harness::wp(LANE_X, 0.0, 1.0),
            std::f32::consts::PI,
        )
    } else {
        (euc_gameplay::harness::wp(LANE_X, 0.0, 9.0), 0.0)
    }
}

/// A swordfighter 1.3 m from its target, beside the same wall.
fn place_close(i: usize) -> (WorldPos, f32) {
    if i == 0 {
        (euc_gameplay::harness::wp(LANE_X, 0.0, 7.7), place(0).1)
    } else {
        place(i)
    }
}

/// A swing goes along the look from the eye, whatever shoulder the camera is over.
fn aim_close(_: &mut World, i: usize) -> Option<(f32, f32)> {
    Some((place(i).1, if i == 0 { -0.3 } else { 0.0 }))
}

/// The shooter holds the trigger; the target stands still.
fn script_for(i: usize, t: u64) -> &'static [&'static str] {
    if i == 0 && t >= 20 {
        &["fire"]
    } else {
        &[]
    }
}

/// A press starts one swing.
fn stabs(i: usize, t: u64) -> &'static [&'static str] {
    if i == 0 && t >= 20 && t % 30 < 2 {
        &["fire"]
    } else {
        &[]
    }
}

/// The shooter looks at its target's chest as drawn; the target keeps its yaw.
fn aim(world: &mut World, i: usize) -> Option<(f32, f32)> {
    if i == 1 {
        return Some((place(1).1, 0.0));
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
    let point = drawn
        .position
        .offset(drawn.rotation.rotate(Vec3::new(0.0, CHEST_Y, 0.0)));
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

/// The wall east of the target: x = -16.5, 3 m high, z 3 to 12. Static, not hit-relevant.
fn wall(world: &mut World) {
    let e = world.spawn();
    world
        .insert(
            e,
            WorldTransform::at(euc_gameplay::harness::wp(-16.5, 1.5, 7.5)),
        )
        .unwrap();
    world
        .insert(e, Collider::new(ShapeRef::cuboid(Vec3::new(0.1, 1.5, 4.5))))
        .unwrap();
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
    wall(world);
}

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
    // The target takes damage.
    let set = AttributeSetDef::from_ron(HEALTH).unwrap();
    world.insert(pawns[1], AttributeSet::new(&set)).unwrap();
    world.insert(pawns[1], DamageTaker::default()).unwrap();
}

const HEALTH: &str = r#"(name: "target", attributes: [
    (name: "health", default: 1000.0, min: Some(0.0), max: Some(1000.0))])"#;

fn late_drawing() -> NetcodeConfig {
    let mut config = NetcodeConfig::default();
    config.interpolation.delay_min_ms = 80.0;
    config
}

fn grace_100() -> NetcodeConfig {
    let mut config = NetcodeConfig::default();
    config.lag_compensation.cover_grace_ms = 100;
    config
}

const LINK: Link = Link {
    latency_ms: 50.0,
    loss: 0.0,
};

fn scene(rockets: bool, cover: bool) -> Scene {
    Scene::with(
        2,
        LINK,
        false,
        Setup {
            script: |_| &[],
            server: if rockets {
                |w, r, p| arm_with(w, r, p, ROCKET)
            } else {
                |w, r, p| arm_with(w, r, p, RIFLE)
            },
            client: if rockets {
                |w| arsenal_with(w, ROCKET)
            } else {
                |w| arsenal_with(w, RIFLE)
            },
            place: Some(place),
            script_for: Some(script_for),
            aim: Some(aim),
            server_netcode: cover.then_some(grace_100 as fn() -> NetcodeConfig),
            client_netcode: Some(late_drawing),
            joins_at_once: None,
            server_workers: None,
            tick_hz: 60,
            client_tick_hz: None,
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
}

/// Moves the server's target `MOVE_EAST` metres east, behind the wall.
fn move_behind_wall(scene: &Scene) {
    let mut w = scene.server_world.lock().unwrap();
    let pawn = scene.pawns[1];
    let mut p = *w.get::<NetPawn>(pawn).unwrap();
    p.x += MOVE_EAST;
    w.insert(pawn, p).unwrap();
}

/// What the server did with the shooter's shots after the move: the verdicts, the damage, and
/// the shot numbers fired.
struct Outcome {
    resolved: Vec<HitResolved>,
    damaged: Vec<Damaged>,
    impacts: Vec<ShotImpact>,
}

/// Waits past the view-time warm-up for a shot or launch on the server (`fired` says which tick
/// it came on), moves the target `lead` ticks before the next one, `period` ticks on, and
/// gathers what follows.
fn run(scene: &mut Scene, fired: fn(&mut World) -> bool, (period, lead): (u64, u64)) -> Outcome {
    scene.connect_and_own();
    let start = script_start(scene);
    until_server_before(scene, start + 90);
    // A shot or launch: the next comes 12 or 30 ticks later.
    let mut first = None;
    for _ in 0..60 {
        scene.frame();
        if fired(&mut scene.server_world.lock().unwrap()) {
            first = Some(server_tick(scene));
            break;
        }
    }
    let first = first.expect("the shooter fired");
    until_server_before(scene, first + period - lead);
    move_behind_wall(scene);
    let mut out = Outcome {
        resolved: Vec::new(),
        damaged: Vec::new(),
        impacts: Vec::new(),
    };
    for _ in 0..60 {
        scene.frame();
        let w = scene.server_world.lock().unwrap();
        out.resolved.extend(w.read_events::<HitResolved>());
        out.damaged.extend(w.read_events::<Damaged>());
        out.impacts.extend(w.read_events::<ShotImpact>());
    }
    out
}

fn fired_hitscan(world: &mut World) -> bool {
    !world.read_events::<WeaponFired>().is_empty()
}

/// A rocket launched this tick: one still at the muzzle.
fn launched(world: &mut World) -> bool {
    world
        .query::<&ProjectileShot>()
        .iter(world)
        .any(|s| s.position.0.z < 2.0)
}

/// A swing started this tick.
fn swung(world: &mut World) -> bool {
    world
        .query::<&Weapon>()
        .iter(world)
        .any(|w| w.swing.is_some_and(|s| s.ticks == 1))
}

fn in_cover(r: &HitResolved) -> bool {
    r.verdict == HitVerdict::Rejected(HitRejectReason::TargetInCover)
}

fn shot_damage(damaged: &[Damaged], shot_seq: u32) -> usize {
    damaged
        .iter()
        .filter(|d| d.source == DamageSource::Weapon { shot_seq })
        .count()
}

#[test]
fn a_hitscan_shot_at_a_target_long_in_cover_is_refused() {
    // The next shot (12 ticks apart) comes 8 ticks after the move: past the 6-tick grace, inside the rewind.
    let mut scene = scene(false, true);
    let out = run(&mut scene, fired_hitscan, (12, 8));
    let refused: Vec<&HitResolved> = out.resolved.iter().filter(|r| in_cover(r)).collect();
    assert_eq!(refused.len(), 1, "{:?}", out.resolved);
    let shot = refused[0].shot_seq;
    assert!(refused[0].claim.target.is_some(), "the client saw a hit");
    assert!(refused[0].rewind_ms > 100.0, "{}", refused[0].rewind_ms);
    assert_eq!(
        shot_damage(&out.damaged, shot),
        0,
        "no damage through cover"
    );
    let w = scene.server_world.lock().unwrap();
    let v = w
        .resource::<LagCompensator>()
        .unwrap()
        .connection_stats(scene.conn(0).unwrap())
        .unwrap()
        .verdicts;
    assert_eq!(v.in_cover, 1, "{v:?}");
    drop(w);
    // With the rule off the same shot hits.
    let mut scene = scene_off(false);
    let out = run(&mut scene, fired_hitscan, (12, 8));
    assert!(!out.resolved.iter().any(in_cover));
    let hit = out
        .resolved
        .iter()
        .find(|r| matches!(r.verdict, HitVerdict::Confirmed { .. }))
        .expect("a confirmed hit after the move");
    assert_eq!(shot_damage(&out.damaged, hit.shot_seq), 1);
}

/// The target is moved while a rocket is in flight, 6 ticks after its launch and about 9 before
/// it lands: the rocket still
/// meets the target where the shooter saw it, but from where the rocket was, the target had
/// been behind the wall for longer than the grace.
#[test]
fn a_rocket_at_a_target_long_in_cover_does_no_damage() {
    let mut scene = scene(true, true);
    let out = run(&mut scene, launched, (30, 24));
    let w = scene.server_world.lock().unwrap();
    let v = w
        .resource::<LagCompensator>()
        .unwrap()
        .connection_stats(scene.conn(0).unwrap())
        .unwrap()
        .verdicts;
    drop(w);
    assert_eq!(v.projectile_in_cover, 1, "{v:?}");
    assert!(
        out.damaged.is_empty(),
        "no damage through cover: {:?}",
        out.damaged
    );
    // The refused impact still lands, and names no target.
    assert!(!out.impacts.is_empty());
    assert!(
        out.impacts.iter().all(|i| i.target.is_none()),
        "{:?}",
        out.impacts
    );
    let mut off = scene_off(true);
    let hit = run(&mut off, launched, (30, 24));
    let w = off.server_world.lock().unwrap();
    let v_off = w
        .resource::<LagCompensator>()
        .unwrap()
        .connection_stats(off.conn(0).unwrap())
        .unwrap()
        .verdicts;
    assert_eq!(v_off.projectile_in_cover, 0, "{v_off:?}");
    assert!(v_off.projectile_hits >= 1, "{v_off:?}");
    assert_eq!(hit.damaged.len(), 1, "with the rule off the rocket damages");
    assert!(hit.impacts.iter().any(|i| i.target.is_some()));
}

/// The target is moved 8 ticks before a swing's window opens: past the grace, inside the rewind.
/// The swing meets the target where the attacker saw it, and does no damage.
#[test]
fn a_swing_at_a_target_long_in_cover_does_no_damage() {
    let blades = |cover: bool| {
        Scene::with(
            2,
            LINK,
            false,
            Setup {
                script: |_| &[],
                server: |w, r, p| arm_with(w, r, p, BLADE),
                client: |w| arsenal_with(w, BLADE),
                place: Some(place_close),
                script_for: Some(stabs),
                aim: Some(aim_close),
                server_netcode: cover.then_some(grace_100 as fn() -> NetcodeConfig),
                client_netcode: Some(late_drawing),
                ..Setup::pawn()
            },
        )
    };
    let out = run(&mut blades(true), swung, (30, 5));
    assert!(out.damaged.is_empty(), "through cover: {:?}", out.damaged);
    assert_eq!(out.impacts.len(), 1, "{:?}", out.impacts);
    assert_eq!(out.impacts[0].target, None);
    assert!(out.impacts[0].hit.entity.is_some());
    let off = run(&mut blades(false), swung, (30, 5));
    assert_eq!(off.damaged.len(), 1, "with the rule off it damages");
}

fn scene_off(rockets: bool) -> Scene {
    scene(rockets, false)
}
