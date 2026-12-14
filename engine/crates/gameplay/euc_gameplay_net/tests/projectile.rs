//! GAME-39: predicted projectiles and melee swings. The shared scene with a projectile loadout on
//! each pawn: the client spawns its projectiles under the shot's prediction keys, the server's
//! projectiles replace them, and a shot the server never fires leaves none behind.

mod common;

use std::collections::BTreeMap;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{CombatPlugin, TagRegistry, TagTable};
use euc_gameplay_net::{
    make_networked_weapon, NetPawn, NetProjectile, NetProjectileSpec, NetWeapon, NetWeaponBinding,
    NetWeaponError, PredictedFireCancelled,
};
use euc_gameplay_weapons::{
    ActiveWeapon, ProjectileShot, ShotImpact, Weapon, WeaponDef, WeaponFired, WeaponId,
    WeaponLibrary, WeaponsPlugin,
};
use euc_math::{DVec3, Vec3};
use euc_netcode::{
    InterpolationBuffer, InterpolationClock, Predicted, PredictedComponent, SpawnKey,
};
use euc_physics::{drawn_transform, Collider, RigidBody, ShapeRef, WorldTransform};
use euc_replication::{Replicated, ReplicationRegistry};

/// A three-rocket burst, flying straight.
const ROCKETS: &str = r#"(
    name: "test_rockets",
    fire_mode: Burst(count: 3),
    rpm: 600.0,
    delivery: Projectile(speed_mps: 30.0, gravity_scale: 0.0, radius_m: 0.05, lifetime_s: 1.5),
    damage: (base: 40.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 9,
    reload_secs: 0.5,
    recoil: (kicks: [(0.5, 0.1)], noise_deg: 0.1, recovery_deg_per_s: 10.0),
)"#;

/// An eight-pellet shotgun under gravity.
const SHOTGUN: &str = r#"(
    name: "test_shotgun",
    fire_mode: Single,
    rpm: 60.0,
    delivery: Projectile(speed_mps: 40.0, gravity_scale: 1.0, drag: 0.1, lifetime_s: 1.0),
    damage: (base: 8.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 4,
    reload_secs: 0.5,
    spread: (base_deg: 4.0, per_shot_deg: 0.0, max_deg: 4.0, recovery_deg_per_s: 0.0, aim_multiplier: 1.0),
    pellets: 8,
)"#;

const SWORD: &str = r#"(
    name: "test_sword",
    fire_mode: Single,
    rpm: 60.0,
    delivery: Melee(reach_m: 2.0, radius_m: 0.3, swing_secs: 0.5, window_s: (0.1, 0.3)),
    damage: (base: 50.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1,
    reload_secs: 0.0,
)"#;

/// Ten slow pellets that live two seconds: ten live projectiles from one shot.
const SLOW: &str = r#"(
    name: "test_slow",
    fire_mode: Single,
    rpm: 60.0,
    delivery: Projectile(speed_mps: 1.0, gravity_scale: 0.0, lifetime_s: 2.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 4,
    reload_secs: 0.5,
    spread: (base_deg: 2.0, per_shot_deg: 0.0, max_deg: 2.0, recovery_deg_per_s: 0.0, aim_multiplier: 1.0),
    pellets: 10,
)"#;

/// One fast slug: it reaches the ladder ahead of the pawn in a few ticks, inside one round trip.
const SLUG: &str = r#"(
    name: "test_slug",
    fire_mode: Single,
    rpm: 60.0,
    delivery: Projectile(speed_mps: 200.0, gravity_scale: 0.0, lifetime_s: 1.0),
    damage: (base: 20.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 4,
    reload_secs: 0.5,
)"#;

/// An automatic launcher at 600 rounds a minute: a projectile every 6 ticks while held.
const AUTO: &str = r#"(
    name: "test_auto",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Projectile(speed_mps: 30.0, gravity_scale: 0.0, radius_m: 0.05, lifetime_s: 1.0),
    damage: (base: 10.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 30,
    reload_secs: 0.5,
)"#;

const DEFS: [&str; 6] = [ROCKETS, SHOTGUN, SWORD, SLOW, SLUG, AUTO];

/// Weapons, combat and the defs, in the same order on every side so their ids agree.
fn arsenal(world: &mut World) -> Vec<WeaponId> {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    DEFS.iter()
        .map(|text| {
            world
                .resource_mut::<WeaponLibrary>()
                .unwrap()
                .add(WeaponDef::from_ron(text).unwrap(), &tags)
                .unwrap()
        })
        .collect()
}

/// Gives each pawn the weapons `defs` (indices into [`DEFS`]) in slots 0, 1, 2.
fn arm(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity], defs: [usize; 3]) {
    let ids = arsenal(world);
    let class = reg.class("weapon").unwrap();
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    for (p, &pawn) in pawns.iter().enumerate() {
        for (slot, &d) in defs.iter().enumerate() {
            let weapon = world.spawn();
            let seed = 0xB0A7_0000 + (p * 8 + slot) as u64;
            world
                .insert(weapon, Weapon::new(ids[d], pawn, &library).with_seed(seed))
                .unwrap();
            if slot == 0 {
                world.insert(pawn, ActiveWeapon(weapon)).unwrap();
            }
            make_networked_weapon(world, weapon, pawn, slot as u8, class).unwrap();
        }
    }
}

fn arm_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arm(world, reg, pawns, [0, 1, 2]);
}

/// Only the first pawn armed: the second player's client sees the first's projectiles alone.
fn arm_first_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arm(world, reg, &pawns[..1], [0, 1, 2]);
}

fn arm_server_slug(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arm(world, reg, pawns, [4, 1, 2]);
}

/// Client 0's impacts and cancels this frame.
fn effects(scene: &Scene) -> (Vec<ShotImpact>, Vec<PredictedFireCancelled>) {
    let w = scene.clients[0].world.lock().unwrap();
    (
        w.read_events::<ShotImpact>(),
        w.read_events::<PredictedFireCancelled>(),
    )
}

fn arm_server_auto(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arm(world, reg, pawns, [5, 1, 2]);
}

/// The automatic launcher held for a second from script tick 30: ten shots.
fn hold_fire(t: u64) -> &'static [&'static str] {
    match t {
        30..90 => &["fire"],
        _ => &[],
    }
}

fn arm_server_slow(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arm(world, reg, pawns, [0, 3, 2]);
}

fn arm_client(world: &mut World) {
    arsenal(world);
}

/// A rocket burst, a shotgun shot, then a sword swing.
fn volley(t: u64) -> &'static [&'static str] {
    match t {
        30 => &["fire"],
        60..63 => &["slot_1"],
        70 => &["fire"],
        100..103 => &["slot_2"],
        110 => &["fire"],
        _ => &[],
    }
}

/// [`volley`], then the slot-1 weapon bound at frame 120 (about script tick 110) selected again
/// and fired (REPL-38's T12).
fn volley_rebound(t: u64) -> &'static [&'static str] {
    match t {
        150..153 => &["slot_1"],
        160 | 180 => &["fire"],
        _ => volley(t),
    }
}

/// One rocket burst at script tick 30.
fn one_burst(t: u64) -> &'static [&'static str] {
    match t {
        30 => &["fire"],
        _ => &[],
    }
}

/// The slow weapon's ten pellets at script tick 30.
fn ten_pellets(t: u64) -> &'static [&'static str] {
    match t {
        10..13 => &["slot_1"],
        30 => &["fire"],
        _ => &[],
    }
}

fn armed(
    script: fn(u64) -> &'static [&'static str],
    server: fn(&mut World, &ReplicationRegistry, &[Entity]),
) -> Scene {
    Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script,
            server,
            client: arm_client,
            ..Setup::pawn()
        },
    )
}

fn rollbacks_and_adopted(scene: &Scene) -> (u64, u64) {
    scene.clients[0]
        .netcode
        .inspect(|p, _, _| (p.stats().rollbacks, p.stats().spawns_adopted))
        .unwrap()
}

fn spawn_stats(scene: &Scene) -> (u64, u64) {
    scene.clients[0]
        .netcode
        .inspect(|p, _, _| (p.stats().spawns_confirmed, p.stats().spawns_expired))
        .unwrap()
}

fn last_report(scene: &Scene) -> euc_netcode::ReconcileReport {
    scene.clients[0]
        .netcode
        .inspect(|p, _, _| p.last_report().clone())
        .unwrap()
}

/// Client 0's live predicted projectiles.
fn live_projectiles(world: &mut World) -> usize {
    world
        .query::<(Entity, &NetProjectile)>()
        .iter(world)
        .filter(|(e, _)| world.get::<Predicted>(*e).is_some())
        .count()
}

#[test]
fn predicted_projectiles_match_server_spawns() {
    let mut scene = armed(volley, arm_server);
    scene.connect_and_own();
    let (base, _) = rollbacks_and_adopted(&scene);
    // Each matched spawn is adopted in place (NETC-16): nothing rolls back, and no state ever
    // differs.
    let mut matched = 0;
    for _ in 0..240 {
        scene.frame();
        let r = last_report(&scene);
        assert!(
            r.components_mismatched.is_empty() && r.too_old == 0 && r.ahead == 0,
            "{r:?}"
        );
        assert_eq!(r.rollbacks, 0, "{r:?}");
        matched += r.spawns_matched.len();
    }
    assert_eq!(matched, 11);
    // Three rockets and eight pellets, each matched by its key, none expired unmatched.
    assert_eq!(spawn_stats(&scene), (11, 0));
    assert_eq!(rollbacks_and_adopted(&scene), (base, 11));
    let client = scene.clients[0].projectiles.lock().unwrap().clone();
    let server = scene.server_projectiles.lock().unwrap().clone();
    let mut keys: BTreeMap<u32, u32> = BTreeMap::new();
    for (tick, rows) in &client {
        let Some(srows) = server.get(tick) else {
            continue;
        };
        for (key, c) in rows {
            let s = srows
                .get(key)
                .unwrap_or_else(|| panic!("tick {tick}: key {key:#x} the server has not"));
            assert!(NetProjectile::matches(c, s), "tick {tick}: {c:?} {s:?}");
            *keys.entry(*key).or_default() += 1;
        }
    }
    assert_eq!(keys.len(), 11, "every projectile compared: {keys:?}");
    assert!(keys.values().all(|n| *n >= 10), "{keys:?}");
    let pellets: Vec<u8> = {
        let mut p: Vec<u8> = server
            .values()
            .flat_map(|rows| rows.values().map(|n| n.pellet))
            .collect();
        p.sort_unstable();
        p.dedup();
        p
    };
    assert_eq!(pellets, (0..8).collect::<Vec<u8>>());
    // The weapons, the swing included, match at every shared tick.
    let cw = scene.clients[0].weapons.lock().unwrap().clone();
    let sw = scene.server_weapons.lock().unwrap().clone();
    let mut swung = false;
    for (tick, (c, _)) in &cw {
        let Some((s, _)) = sw.get(tick) else {
            continue;
        };
        if c.len() != 3 || s.len() != 3 {
            continue;
        }
        for (c, s) in c.iter().zip(s) {
            assert!(NetWeapon::matches(c, s), "tick {tick}: {c:?} {s:?}");
        }
        swung |= c[2].swinging;
    }
    assert!(swung, "the sword swung");
    let mut w = scene.server_world.lock().unwrap();
    let sword = server_weapon(&mut w, 2);
    let net = *w.get::<NetWeapon>(sword).unwrap();
    assert_eq!((net.shot_seq, net.swinging), (1, false), "one swing, over");
    drop(w);
    // Nothing is left flying on either side.
    let mut w = scene.clients[0].world.lock().unwrap();
    assert_eq!(live_projectiles(&mut w), 0);
}

/// NETC-16: an automatic projectile weapon at 600 rounds a minute on a clean link. Every
/// spawn is matched and adopted in place, the client never rolls back, and every projectile's
/// flight matches the server's.
#[test]
fn an_automatic_projectile_weapon_never_rolls_back() {
    let mut scene = armed(hold_fire, arm_server_auto);
    scene.connect_and_own();
    let (base, _) = rollbacks_and_adopted(&scene);
    scene.frames(180);
    assert_eq!(spawn_stats(&scene), (10, 0), "ten shots, each matched");
    assert_eq!(rollbacks_and_adopted(&scene), (base, 10));
    let client = scene.clients[0].projectiles.lock().unwrap().clone();
    let server = scene.server_projectiles.lock().unwrap().clone();
    let mut keys: BTreeMap<u32, u32> = BTreeMap::new();
    for (tick, rows) in &client {
        let Some(srows) = server.get(tick) else {
            continue;
        };
        for (key, c) in rows {
            let s = srows
                .get(key)
                .unwrap_or_else(|| panic!("tick {tick}: key {key:#x} the server has not"));
            assert!(NetProjectile::matches(c, s), "tick {tick}: {c:?} {s:?}");
            *keys.entry(*key).or_default() += 1;
        }
    }
    assert_eq!(keys.len(), 10, "every projectile compared: {keys:?}");
    // Every projectile flew on after its adoption, a round trip after its spawn, to its hit on
    // the course 21 ticks out, the same on both sides.
    assert!(keys.values().all(|n| *n >= 20), "{keys:?}");
    let mut w = scene.clients[0].world.lock().unwrap();
    assert_eq!(live_projectiles(&mut w), 0);
}

#[test]
fn rejected_shot_projectiles_expire() {
    let mut scene = armed(one_burst, arm_server_slug);
    scene.connect_and_own();
    let fire = script_start(&scene) + 30;
    // The client fires its slug and sees it hit the ladder a few ticks later. Only then does the
    // server, behind the client by its lead and still before the shot's tick, empty the slug gun:
    // the shot is rejected after its impact played.
    let (mut impacts, mut cancels) = (Vec::new(), Vec::new());
    for _ in 0..600 {
        if !impacts.is_empty() {
            break;
        }
        scene.frame();
        let (i, c) = effects(&scene);
        impacts.extend(i);
        cancels.extend(c);
    }
    assert_eq!(impacts.len(), 1, "the slug hit: {impacts:?}");
    assert!(
        server_tick(&scene) + 2 < fire,
        "the server is still before the shot"
    );
    {
        let mut w = scene.server_world.lock().unwrap();
        let e = server_weapon(&mut w, 0);
        let mut net = *w.get::<NetWeapon>(e).unwrap();
        net.ammo_in_mag = 0;
        w.insert(e, net).unwrap();
    }
    // The server's state takes the shot back: the slug never returns, and the cancel covers its
    // impact.
    let mut most = 0;
    let mut gone_at = None;
    for f in 0..150 {
        scene.frame();
        let (i, c) = effects(&scene);
        impacts.extend(i);
        cancels.extend(c);
        let live = live_projectiles(&mut scene.clients[0].world.lock().unwrap());
        most = most.max(live);
        if (most > 0 || !impacts.is_empty()) && live == 0 && gone_at.is_none() {
            gone_at = Some(f);
        }
        if gone_at.is_some() {
            assert_eq!(live, 0, "a projectile reappeared at frame {f}");
        }
    }
    assert!(gone_at.is_some(), "the slug never went");
    assert_eq!(
        impacts.len(),
        1,
        "the slug hit once, never again: {impacts:?}"
    );
    let hit = impacts[0];
    assert!(
        cancels.iter().any(|c| c.weapon == hit.weapon
            && (c.shot_seq..c.shot_seq + c.shots).contains(&hit.shot_seq)),
        "the cancel covers the impact: {cancels:?} {hit:?}"
    );
    assert!(scene.rollbacks(0) >= 1, "the empty launcher mispredicted");
    let client = scene.clients[0].projectiles.lock().unwrap().clone();
    let server = scene.server_projectiles.lock().unwrap().clone();
    assert!(
        server.values().all(BTreeMap::is_empty),
        "the server never launched"
    );
    // In the client's final history no tick has a projectile.
    assert!(client.values().all(BTreeMap::is_empty), "{client:?}");
    assert_eq!(spawn_stats(&scene).0, 0, "nothing matched");
    let mut w = scene.clients[0].world.lock().unwrap();
    assert_eq!(live_projectiles(&mut w), 0);
    let flying = w
        .query::<(Entity, &ProjectileShot)>()
        .iter(&w)
        .filter(|(e, _)| w.get::<euc_netcode::PredictedDespawn>(*e).is_none())
        .count();
    assert_eq!(flying, 0, "every local spawn is gone");
}

#[test]
fn owned_projectiles_never_starve() {
    let mut scene = armed(ten_pellets, arm_server_slow);
    scene.connect_and_own();
    let fire = script_start(&scene) + 30;
    until_server_before(&mut scene, fire + 10);
    scene.clients[0].receipts.lock().unwrap().clear();
    let from = server_tick(&scene);
    scene.frames(60);
    let to = server_tick(&scene);
    let receipts = scene.clients[0].receipts.lock().unwrap().clone();
    let mut by_entity: BTreeMap<(u64, &str), Vec<u64>> = BTreeMap::new();
    for (tick, e, name) in receipts {
        if tick > from + 5 && tick + 5 < to {
            by_entity.entry((e.to_bits(), name)).or_default().push(tick);
        }
    }
    let projectiles: Vec<&Vec<u64>> = by_entity
        .iter()
        .filter(|((_, n), _)| *n == NetProjectileSpec::NAME)
        .map(|(_, t)| t)
        .collect();
    let weapons: Vec<&Vec<u64>> = by_entity
        .iter()
        .filter(|((_, n), _)| *n == NetWeaponBinding::NAME)
        .map(|(_, t)| t)
        .collect();
    assert_eq!(projectiles.len(), 10, "ten live projectiles");
    assert_eq!(weapons.len(), 3, "three weapons");
    let gaps = |ticks: &Vec<u64>| {
        let mut t = ticks.clone();
        t.sort_unstable();
        t.dedup();
        t.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(u64::MAX)
    };
    // A projectile moves every tick: each of its states reaches the owner.
    for t in &projectiles {
        assert_eq!(gaps(t), 1, "{t:?}");
    }
    // An unchanged weapon takes its turn under REPL-24's cap of 8 owned entries a tick.
    for t in &weapons {
        assert!(gaps(t) <= 2, "{t:?}");
    }
    let mut w = scene.clients[0].world.lock().unwrap();
    assert_eq!(live_projectiles(&mut w), 10);
}

#[test]
fn too_many_pellets_a_tick_are_refused() {
    let mut world = World::new(euc_ecs::WorldDesc::default());
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(&mut world);
    WeaponsPlugin.install(&mut world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    // 20 pellets at 3600 rpm: two shots a tick at 60 Hz, 40 projectiles.
    let mut def = WeaponDef::from_ron(SLOW).unwrap();
    def.pellets = 20;
    def.rpm = 3600.0;
    let id = world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(def, &tags)
        .unwrap();
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    let pawn = world.spawn();
    let weapon = world.spawn();
    world
        .insert(weapon, Weapon::new(id, pawn, &library))
        .unwrap();
    let mut b = ReplicationRegistry::builder();
    b.register_class(euc_replication::NetClassDesc::new("weapon", 150.0))
        .unwrap();
    let reg = b.finish(&mut world).unwrap();
    let class = reg.class("weapon").unwrap();
    assert_eq!(
        make_networked_weapon(&mut world, weapon, pawn, 0, class),
        Err(NetWeaponError::Pellets(40))
    );
}

#[test]
fn impacts_play_once_across_resimulation() {
    let mut scene = armed(one_burst, arm_server);
    scene.connect_and_own();
    let fire = script_start(&scene) + 30;
    // The rockets reach the ladder about 20 ticks after each shot. The server shoves the pawn
    // before the first one lands, so the client re-simulates over its impact.
    until_server_before(&mut scene, fire + 15);
    {
        let mut w = scene.server_world.lock().unwrap();
        let pawn = scene.pawns[0];
        let mut p = *w.get::<NetPawn>(pawn).unwrap();
        p.z += 0.5;
        w.insert(pawn, p).unwrap();
    }
    let mut impacts = Vec::new();
    for _ in 0..120 {
        scene.frame();
        impacts.extend(effects(&scene).0);
    }
    assert!(scene.rollbacks(0) >= 1, "the shove mispredicted");
    let weapon = client_weapon(&mut scene.clients[0].world.lock().unwrap(), 0);
    let mut seqs: Vec<u32> = impacts
        .iter()
        .filter(|i| i.weapon == weapon)
        .map(|i| i.shot_seq)
        .collect();
    seqs.sort_unstable();
    assert_eq!(seqs, vec![0, 1, 2], "each rocket's impact played once");
}

/// NETC-05: another player's projectiles reach a client with nothing stepping them; each gets a
/// `WorldTransform` at its newest state and is drawn between its received states at the client's
/// render time, on the server's flight path.
#[test]
fn another_players_projectiles_are_drawn_at_render_time() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            script: volley,
            server: arm_first_server,
            client: arm_client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let mut checked = 0;
    let mut keys = std::collections::BTreeSet::new();
    for _ in 0..240 {
        scene.frame();
        let (rt, drawn) = {
            let mut w = scene.clients[1].world.lock().unwrap();
            let Some(rt) = w.resource::<InterpolationClock>().unwrap().render_tick() else {
                continue;
            };
            let remote: Vec<(Entity, u32)> = w
                .query::<(Entity, &NetProjectile, &SpawnKey)>()
                .iter(&w)
                .filter(|(e, _, _)| w.get::<Predicted>(*e).is_none())
                .map(|(e, _, k)| (e, k.key))
                .collect();
            let drawn: Vec<(u32, DVec3)> = remote
                .into_iter()
                .filter(|(e, _)| w.get::<InterpolationBuffer<NetProjectile>>(*e).is_some())
                .filter_map(|(e, k)| Some((k, drawn_transform(&w, e)?.position.0)))
                .collect();
            (rt, drawn)
        };
        let server = scene.server_projectiles.lock().unwrap();
        let (lo, hi) = (rt.floor() as u64, rt.ceil() as u64);
        for (key, at) in drawn {
            let (Some(a), Some(b)) = (
                server.get(&lo).and_then(|r| r.get(&key)),
                server.get(&hi).and_then(|r| r.get(&key)),
            ) else {
                continue;
            };
            let t = (rt - rt.floor()) as f32;
            let lerp = |p: f32, q: f32| f64::from(p + (q - p) * t);
            let (x, y, z) = (lerp(a.x, b.x), lerp(a.y, b.y), lerp(a.z, b.z));
            let off = ((at.x - x).powi(2) + (at.y - y).powi(2) + (at.z - z).powi(2)).sqrt();
            assert!(
                off < 0.05,
                "key {key} at {rt}: drawn {at:?}, server ({x}, {y}, {z})"
            );
            keys.insert(key);
            checked += 1;
        }
    }
    assert!(checked > 50, "{checked} samples of {keys:?}");
    assert!(keys.len() >= 3, "{keys:?}");
}

/// A file the replay writer fills.
#[derive(Clone, Default)]
struct ReplayFile(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for ReplayFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// REPL-38 (T12): a recorded and replayed duel in which the first pawn's slot-1 weapon is
/// dropped and a new one, of a def no other weapon has, bound in its slot and fired, while client
/// 0's `Despawn`s are refused, so the new weapon's recorder id is not the server's. On playback,
/// at every tick, every weapon's `NetWeaponBinding::pawn` reaches a pawn, each of the two pawns
/// holds slots 0, 1 and 2, every projectile's `NetProjectileSpec::shooter` reaches a weapon of
/// its def, and every projectile of the new def reaches the new weapon: the references in the
/// payloads are the file's own ids, as the entities are.
#[test]
fn a_replayed_duel_binds_weapons_and_projectiles_to_the_same_entities() {
    use euc_replication::{
        ReplayDesc, ReplayReader, ReplaySource, ReplicationChannels, ReplicationClient, WhenBehind,
    };
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            script: volley_rebound,
            server: arm_server,
            client: arm_client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let file = ReplayFile::default();
    let mut desc = ReplayDesc::new(38);
    desc.when_behind = WhenBehind::Wait;
    desc.chunk_ticks = Some(60);
    scene
        .replication
        .lock()
        .unwrap()
        .start_replay(desc, Box::new(file.clone()))
        .unwrap();
    let mut rebound = None;
    for frame in 0..360 {
        scene.frame();
        if frame == 90 {
            // Client 0 refuses `Despawn`s for 60 sends: the server holds the indices of the
            // projectiles that end meanwhile, the recorder frees them, so the weapon bound at 120
            // gets a recorder id that is not the server's.
            use euc_replication::faults::{inject, FaultKind, SendFault};
            inject(
                scene.conn(0).unwrap(),
                FaultKind::Despawn,
                SendFault::Blocked,
                60,
            );
        }
        if frame == 120 {
            // Drop the first pawn's slot-1 weapon and bind a new one in its slot, of a def no
            // other weapon in the duel has, so its projectiles name it alone.
            let mut w = scene.server_world.lock().unwrap();
            let pawn = scene.pawns[0];
            let old = w
                .query::<(euc_ecs::Entity, &euc_gameplay_net::NetWeaponOf)>()
                .iter(&w)
                .find(|(_, of)| of.pawn == pawn && of.slot == 1)
                .map(|(e, _)| e)
                .unwrap();
            let library = w.resource::<WeaponLibrary>().unwrap().clone();
            let slug = library.id("test_slug").unwrap();
            let weapon = Weapon::new(slug, pawn, &library).with_seed(0xB0A7_00FF);
            w.despawn(old).unwrap();
            let class = scene
                .replication
                .lock()
                .unwrap()
                .registry()
                .class("weapon")
                .unwrap();
            let new = w.spawn();
            w.insert(new, weapon).unwrap();
            make_networked_weapon(&mut w, new, pawn, 1, class).unwrap();
            rebound = Some((new, slug));
        }
    }
    let (new, slug) = rebound.unwrap();
    let server_id = scene.replication.lock().unwrap().net_entity(new).unwrap();
    euc_replication::faults::clear();
    scene
        .replication
        .lock()
        .unwrap()
        .finish_replay()
        .unwrap()
        .unwrap();
    let bytes = file.0.lock().unwrap().clone();

    let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    let registry = registry_with(&mut world, false);
    let channels = ReplicationChannels::from_layout(&layout()).unwrap();
    let mut client = ReplicationClient::new(std::sync::Arc::clone(&registry), channels);
    let mut reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry).unwrap();
    let first = reader.keyframes().next().unwrap();
    assert_eq!(reader.seek(&mut client, &mut world, first).unwrap(), first);
    let (mut bindings, mut shots, mut new_shots) = (0u64, 0u64, 0u64);
    let slot_1 = |client: &ReplicationClient, world: &euc_ecs::World| {
        client
            .map()
            .iter()
            .filter(|(_, e)| {
                world
                    .get::<NetWeaponBinding>(*e)
                    .is_some_and(|b| b.slot == 1)
            })
            .map(|(net, _)| net)
            .collect::<Vec<_>>()
    };
    let first_slot_1 = slot_1(&client, &world);
    let mut new_id = None;
    loop {
        let map = client.map();
        let mut slots: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
        for (_, e) in map.iter() {
            if let Some(b) = world.get::<NetWeaponBinding>(e) {
                let pawn = map.entity(b.pawn).unwrap_or_else(|| {
                    panic!(
                        "tick {:?}: a weapon's pawn {:?} is not held",
                        reader.tick(),
                        b.pawn
                    )
                });
                assert!(world.get::<euc_gameplay_net::NetPawn>(pawn).is_some());
                slots.entry(pawn.to_bits()).or_default().push(b.slot);
                bindings += 1;
            }
            if let Some(spec) = world.get::<NetProjectileSpec>(e) {
                let shooter = map.entity(spec.shooter).unwrap_or_else(|| {
                    panic!(
                        "tick {:?}: a projectile's weapon is not held",
                        reader.tick()
                    )
                });
                let b = world.get::<NetWeaponBinding>(shooter).unwrap();
                assert_eq!(b.def, spec.def, "a projectile reached another weapon");
                shots += 1;
                // The new weapon's def is its own: every projectile of that def names it, the
                // slot-1 weapon that was not held at the first tick.
                if spec.def == slug.0 {
                    assert!(
                        b.slot == 1 && !first_slot_1.contains(&spec.shooter),
                        "tick {:?}: a projectile of the new weapon reached another weapon",
                        reader.tick()
                    );
                    assert_eq!(
                        *new_id.get_or_insert(spec.shooter),
                        spec.shooter,
                        "the new weapon's projectiles name two entities"
                    );
                    new_shots += 1;
                }
            }
        }
        // Both pawns are held, and each holds slots 0, 1 and 2 once.
        assert_eq!(slots.len(), 2, "tick {:?}: {slots:?}", reader.tick());
        for (pawn, mut s) in slots {
            s.sort_unstable();
            assert_eq!(s, [0, 1, 2], "tick {:?}: pawn {pawn:?}", reader.tick());
        }
        if reader.step_into(&mut client, &mut world, 1).unwrap() == 0 {
            break;
        }
    }
    // Not vacuous: the new weapon's recorded id is not the server's, and it fired.
    let recorded = slot_1(&client, &world)
        .into_iter()
        .find(|net| !first_slot_1.contains(net));
    println!(
        "{bindings} bindings and {shots} projectile references resolved, {new_shots} to the new \
         weapon, which is {server_id:?} on the server and {recorded:?} in the file"
    );
    assert!(recorded.is_some_and(|r| r != server_id));
    assert!(new_shots > 0, "the new weapon did not fire");
    assert_eq!(
        new_id, recorded,
        "the new weapon's projectiles named another weapon"
    );
    assert!(bindings > 1_000 && shots > 0);
}

/// ACHT-20: how far along the shot from the shooter's eye a long barrel's tip would be, and the
/// thin wall ahead of the feet: past the capsule (radius 0.35 m), short of that muzzle.
const MUZZLE_AHEAD: f32 = 0.9;
const WALL_AHEAD: f32 = 0.45;

/// The slug in slot 0, and a one-sided trimesh wall (no inside, no thickness) `WALL_AHEAD`
/// metres in front of the shooter's feet, across its line of fire, on the server only.
fn arm_server_slug_at_wall(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arm_server_slug(world, reg, pawns);
    let feet = world.get::<WorldTransform>(pawns[0]).unwrap().position;
    let wall = world.spawn();
    world
        .insert(
            wall,
            WorldTransform::at(feet.offset(Vec3::new(WALL_AHEAD, 0.0, 0.0))),
        )
        .unwrap();
    world.insert(wall, RigidBody::fixed()).unwrap();
    world
        .insert(
            wall,
            Collider::new(ShapeRef::TriMesh {
                vertices: vec![
                    Vec3::new(0.0, 0.0, -2.0),
                    Vec3::new(0.0, 3.0, -2.0),
                    Vec3::new(0.0, 3.0, 2.0),
                    Vec3::new(0.0, 0.0, 2.0),
                ],
                indices: vec![[0, 1, 2], [0, 2, 3]],
            }),
        )
        .unwrap();
    world.insert_resource(Wall(wall, feet.0.x + f64::from(WALL_AHEAD)));
}

/// The server's thin wall and its x.
#[derive(Clone, Copy)]
struct Wall(Entity, f64);

impl euc_ecs::Resource for Wall {}

/// ACHT-20: the server launches a projectile from the shooter's eye, never from a muzzle, so a
/// barrel clipped through a thin wall cannot put the spawn point past it: the slug, 3.3 m a
/// tick, is stopped at the wall on the server, which no sweep would catch from the muzzle.
#[test]
fn a_projectile_from_a_muzzle_through_a_thin_wall_is_stopped_at_the_wall() {
    let mut scene = armed(one_burst, arm_server_slug_at_wall);
    scene.connect_and_own();
    let fire = script_start(&scene) + 30;
    until_server_before(&mut scene, fire);
    let (wall, wall_x, feet_x) = {
        let w = scene.server_world.lock().unwrap();
        let feet = w.get::<WorldTransform>(scene.pawns[0]).unwrap().position;
        let Wall(wall, x) = *w.resource::<Wall>().unwrap();
        (wall, x, feet.0.x)
    };
    let mut impacts = Vec::new();
    let mut fired = Vec::new();
    for _ in 0..60 {
        scene.frame();
        let mut w = scene.server_world.lock().unwrap();
        impacts.extend(w.read_events::<ShotImpact>());
        fired.extend(w.read_events::<WeaponFired>());
        for s in w.query::<&ProjectileShot>().iter(&w) {
            assert!(
                s.position.0.x <= wall_x,
                "a server projectile at x {} is past the wall at {wall_x}",
                s.position.0.x
            );
        }
    }
    // The server launched it from the eye (the over-the-shoulder aim turns the line toward
    // what the camera sees on the wall), with the would-be muzzle on that line past the wall.
    assert_eq!(fired.len(), 1, "one shot on the server: {fired:?}");
    let (origin, dir) = (fired[0].origin.0, fired[0].dir);
    assert!((origin.x - feet_x).abs() < 1e-3, "from the eye: {origin:?}");
    let muzzle_x = origin.x + f64::from(dir.x * MUZZLE_AHEAD);
    assert!(
        origin.x < wall_x && muzzle_x > wall_x,
        "the wall ({wall_x}) is between the eye ({}) and the would-be muzzle ({muzzle_x})",
        origin.x
    );
    assert_eq!(impacts.len(), 1, "one impact on the server: {impacts:?}");
    assert_eq!(impacts[0].hit.entity, Some(wall), "the slug hit the wall");
    let at = impacts[0].hit.position.0.x;
    assert!(
        (at - wall_x).abs() < 0.1,
        "the slug stopped at the wall ({wall_x}), not at {at}"
    );
    let mut w = scene.server_world.lock().unwrap();
    assert_eq!(
        w.query::<&ProjectileShot>().iter(&w).count(),
        0,
        "spent on the wall"
    );
}
