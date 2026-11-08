//! GAME-38: predicted fire. The shared scene with a three-weapon loadout on each pawn (an
//! automatic, a single-shot and a burst weapon, all hitscan with no ammo item): the client
//! predicts its fire, reloads, recoil and slot swaps, and ties its cosmetic effects to the
//! server's verdict by prediction key.

mod common;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{CombatPlugin, TagRegistry, TagTable};
use euc_gameplay_net::{
    make_networked_weapon, HitClaims, KeyState, NetPawn, NetWeapon, PredictedEffects, PredictionKey,
};
use euc_gameplay_weapons::{
    ActiveWeapon, Weapon, WeaponDef, WeaponId, WeaponLibrary, WeaponsPlugin,
};
use euc_netcode::{LagCompensator, PredictedComponent};
use euc_replication::ReplicationRegistry;

const AUTO: &str = r#"(
    name: "test_auto",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 10.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 8,
    reload_secs: 0.5,
    recoil: (kicks: [(0.6, 0.0), (0.7, 0.1), (0.5, -0.2)], noise_deg: 0.1, recovery_deg_per_s: 12.0),
    spread: (base_deg: 0.3, per_shot_deg: 0.25, max_deg: 3.0, recovery_deg_per_s: 6.0, aim_multiplier: 0.4),
)"#;

const SINGLE: &str = r#"(
    name: "test_single",
    fire_mode: Single,
    rpm: 300.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 30.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 4,
    reload_secs: 0.4,
    recoil: (kicks: [(1.5, 0.0)], noise_deg: 0.2, recovery_deg_per_s: 20.0),
)"#;

const BURST: &str = r#"(
    name: "test_burst",
    fire_mode: Burst(count: 3),
    rpm: 900.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 12.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 9,
    reload_secs: 0.5,
    recoil: (kicks: [(0.4, 0.05)], noise_deg: 0.05, recovery_deg_per_s: 10.0),
    spread: (base_deg: 0.2, per_shot_deg: 0.3, max_deg: 2.0, recovery_deg_per_s: 5.0, aim_multiplier: 0.5),
)"#;

/// Weapons, combat and the three defs, in the same order on every side so their ids agree.
fn arsenal(world: &mut World) -> Vec<WeaponId> {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    [AUTO, SINGLE, BURST]
        .iter()
        .map(|text| {
            world
                .resource_mut::<WeaponLibrary>()
                .unwrap()
                .add(WeaponDef::from_ron(text).unwrap(), &tags)
                .unwrap()
        })
        .collect()
}

fn arm_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    let ids = arsenal(world);
    let class = reg.class("weapon").unwrap();
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    for (p, &pawn) in pawns.iter().enumerate() {
        for (slot, id) in ids.iter().enumerate() {
            let weapon = world.spawn();
            let seed = 0x5EED_0000 + (p * 8 + slot) as u64;
            world
                .insert(weapon, Weapon::new(*id, pawn, &library).with_seed(seed))
                .unwrap();
            if slot == 0 {
                world.insert(pawn, ActiveWeapon(weapon)).unwrap();
            }
            make_networked_weapon(world, weapon, pawn, slot as u8, class).unwrap();
        }
    }
}

fn arm_client(world: &mut World) {
    arsenal(world);
}

/// Fires the automatic, reloads it, swaps to the single-shot and fires three times, swaps to
/// the burst weapon and fires two bursts and reloads, then swaps back and sprays while aiming.
fn fire_script(t: u64) -> &'static [&'static str] {
    match t {
        0..60 => &["fire"],
        80..83 => &["reload"],
        140..143 => &["slot_1"],
        150..152 | 165..167 | 180..182 => &["fire"],
        200..203 => &["slot_2"],
        210..212 | 240..242 => &["fire"],
        260..263 => &["reload"],
        320..323 => &["slot_0"],
        330..420 => &["fire", "aim"],
        _ => &[],
    }
}

/// One press of the automatic's trigger at script tick 30.
fn one_shot(t: u64) -> &'static [&'static str] {
    match t {
        30 => &["fire"],
        _ => &[],
    }
}

fn armed(script: fn(u64) -> &'static [&'static str]) -> Scene {
    Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script,
            server: arm_server,
            client: arm_client,
            ..Setup::pawn()
        },
    )
}

#[test]
fn predicted_fire_matches_the_server() {
    let mut scene = armed(fire_script);
    scene.connect_and_own();
    scene.frames(SCRIPT + 60);
    assert_eq!(scene.rollbacks(0), 0, "a clean link mispredicts nothing");
    let client = scene.clients[0].weapons.lock().unwrap().clone();
    let server = scene.server_weapons.lock().unwrap().clone();
    let mut shared = 0;
    for (tick, (cw, cl)) in &client {
        let Some((sw, sl)) = server.get(tick) else {
            continue;
        };
        if cw.len() != 3 {
            continue;
        }
        shared += 1;
        assert_eq!(cw.len(), sw.len(), "tick {tick}");
        for (c, s) in cw.iter().zip(sw) {
            assert!(NetWeapon::matches(c, s), "tick {tick}: {c:?} {s:?}");
            assert_eq!(
                (c.ammo_in_mag, c.shot_seq, c.reloading),
                (s.ammo_in_mag, s.shot_seq, s.reloading),
                "tick {tick}"
            );
        }
        assert_eq!(cl, sl, "tick {tick}");
    }
    assert!(shared as u64 >= SCRIPT, "{shared} shared ticks");
    // The script exercised every weapon, both reloads and every slot.
    let rows: Vec<&(Vec<NetWeapon>, _)> = server.values().filter(|r| r.0.len() == 3).collect();
    let shots: Vec<u32> = (0..3)
        .map(|i| rows.iter().map(|r| r.0[i].shot_seq).max().unwrap())
        .collect();
    assert!(
        shots[0] >= 16 && shots[1] == 3 && shots[2] >= 6,
        "shots per slot {shots:?}"
    );
    assert!(rows.iter().any(|r| r.0[0].reloading) && rows.iter().any(|r| r.0[2].reloading));
    assert!(
        rows.iter().any(|r| r.0[0].recoil_pitch > 1.0),
        "recoil built up"
    );
    for slot in 0..3 {
        assert!(rows
            .iter()
            .any(|r| r.1 == vec![euc_gameplay_net::NetLoadout { active: slot }]));
    }
    // Every predicted shot was confirmed, and played its effects once.
    let w = scene.clients[0].world.lock().unwrap();
    let ledger = w.resource::<PredictedEffects>().unwrap();
    assert_eq!(ledger.count(KeyState::Rejected), 0);
    assert_eq!(ledger.count(KeyState::Pending), 0);
    // Decided entries are kept for 512 ticks; each kept one is one shot that played once.
    assert!(!ledger.shots.is_empty());
    assert!(ledger
        .shots
        .iter()
        .all(|s| s.effects == 1 && s.state == KeyState::Confirmed));
    // Claims are kept as long: one per kept shot, each for a confirmed key.
    let claims = w.resource::<HitClaims>().unwrap();
    assert_eq!(claims.0.len(), ledger.shots.len(), "a claim per shot");
    assert!(claims
        .0
        .iter()
        .all(|c| ledger.get(c.weapon, c.key).map(|s| s.state) == Some(KeyState::Confirmed)));
}

#[test]
fn rejected_fire_rolls_back_ammo_and_effects() {
    let mut scene = armed(one_shot);
    scene.connect_and_own();
    let fire = script_start(&scene) + 30;
    // The server empties the magazine two ticks before the client's shot reaches it.
    until_server_before(&mut scene, fire - 2);
    {
        let mut w = scene.server_world.lock().unwrap();
        let e = server_weapon(&mut w, 0);
        let mut net = *w.get::<NetWeapon>(e).unwrap();
        net.ammo_in_mag = 0;
        w.insert(e, net).unwrap();
    }
    scene.frames(90);
    assert!(scene.rollbacks(0) >= 1, "the empty magazine mispredicted");
    // The client's weapon is the server's again: the shot never happened (the dry pull then
    // started a reload on both sides).
    let server_net = {
        let mut w = scene.server_world.lock().unwrap();
        let e = server_weapon(&mut w, 0);
        *w.get::<NetWeapon>(e).unwrap()
    };
    assert_eq!(server_net.shot_seq, 0, "the server never fired");
    let mut w = scene.clients[0].world.lock().unwrap();
    let weapon = client_weapon(&mut w, 0);
    let client_net = *w.get::<NetWeapon>(weapon).unwrap();
    assert!(
        NetWeapon::matches(&client_net, &server_net),
        "{client_net:?} {server_net:?}"
    );
    let cached = w.get::<Weapon>(weapon).unwrap();
    assert_eq!(
        (cached.ammo_in_mag, cached.shot_seq),
        (server_net.ammo_in_mag, 0)
    );
    let key = PredictionKey::shot(fire, 0, 0);
    let ledger = w.resource::<PredictedEffects>().unwrap();
    let shot = ledger.get(weapon, key).expect("the shot was predicted");
    assert_eq!(shot.state, KeyState::Rejected);
    assert_eq!(
        shot.effects, 1,
        "its effects played once, then were cancelled"
    );
    let claims = w.resource::<HitClaims>().unwrap();
    assert!(claims.0.iter().all(|c| c.key == key));
    assert!(
        claims
            .0
            .iter()
            .all(|c| ledger.get(c.weapon, c.key).map(|s| s.state) != Some(KeyState::Confirmed)),
        "no hit claim is confirmed"
    );
}

#[test]
fn effects_play_once_across_resimulation() {
    let mut scene = armed(one_shot);
    scene.connect_and_own();
    let fire = script_start(&scene) + 30;
    // The server shoves the pawn just before the shot, so the client resimulates over it.
    until_server_before(&mut scene, fire - 2);
    {
        let mut w = scene.server_world.lock().unwrap();
        let pawn = scene.pawns[0];
        let mut p = *w.get::<NetPawn>(pawn).unwrap();
        p.z += 0.5;
        w.insert(pawn, p).unwrap();
    }
    scene.frames(90);
    assert!(scene.rollbacks(0) >= 1, "the shove mispredicted");
    let mut w = scene.clients[0].world.lock().unwrap();
    let weapon = client_weapon(&mut w, 0);
    let key = PredictionKey::shot(fire, 0, 0);
    let ledger = w.resource::<PredictedEffects>().unwrap();
    let entries: Vec<_> = ledger
        .shots
        .iter()
        .filter(|s| s.weapon == weapon && s.key == key)
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].state, KeyState::Confirmed);
    assert_eq!(
        entries[0].effects, 1,
        "a resimulation never replays an effect"
    );
    assert_eq!(w.resource::<HitClaims>().unwrap().0.len(), 1);
    let server = scene.server_world.lock().unwrap();
    let mut server = server;
    let e = server_weapon(&mut server, 0);
    assert_eq!(
        server.get::<NetWeapon>(e).unwrap().shot_seq,
        1,
        "the server fired once"
    );
}

#[test]
fn the_server_traces_client_shots_where_the_client_saw_them() {
    let mut scene = armed(fire_script);
    scene.connect_and_own();
    scene.frames(SCRIPT + 60);
    // The client sends each frame's view lag: its tick less the server tick it drew.
    let (lags, render) = scene.clients[0]
        .netcode
        .inspect(|_, world, history| {
            let newest = history.newest_tick().unwrap();
            let lags: Vec<f64> = (newest - 60..=newest)
                .map(|t| f64::from(history.view_lag(t).expect("a view lag")) / 16.0)
                .collect();
            let render = world
                .resource::<euc_netcode::InterpolationClock>()
                .and_then(|c| c.render_tick())
                .unwrap();
            (lags, (newest, render))
        })
        .unwrap();
    let (newest, render_tick) = render;
    let last = *lags.last().unwrap();
    // The newest frame's tick less the render tick when it was made; a frame since that ran no
    // tick (the clock holding back) has moved render time on by up to a tick.
    let now = newest as f64 - render_tick;
    assert!(
        last >= now - 1.0 / 32.0 && last <= now + 1.0 + 1.0 / 32.0,
        "the newest frame's lag {last} against its tick {newest} less the render tick {render_tick}"
    );
    let client_mean = lags.iter().sum::<f64>() / lags.len() as f64;
    // The server checked them and traced every one of the client's shots in a rewound view.
    let conn = scene.conn(0).unwrap();
    let w = scene.server_world.lock().unwrap();
    let lc = w.resource::<LagCompensator>().unwrap();
    let s = lc.stats();
    let (mean, _, samples) = lc.lag_estimate(conn).unwrap();
    assert!(samples > 500, "{samples} view times");
    assert!(
        (mean - client_mean).abs() < 0.5,
        "server lag {mean} vs client {client_mean}"
    );
    // An honest client sits under the ceiling the server measures for it.
    let c = lc.connection_stats(conn).unwrap();
    eprintln!("lag {mean:.2}, ceiling {:.2}, {c:?}", c.ceiling_ticks);
    assert!(
        mean < c.ceiling_ticks - 1.0,
        "lag {mean} ceiling {}",
        c.ceiling_ticks
    );
    assert!(c.shots >= 25 && c.synthesized_shots == 0, "{c:?}");
    // Every shot carried its claim, and the server's own trace agreed with each.
    let v = c.verdicts;
    assert_eq!(v.unclaimed, 0, "{v:?}");
    assert!(v.claims() >= 25, "{v:?}");
    assert_eq!(v.agreement(), Some(1.0), "{v:?}");
    // The pawn's capsule is recorded every tick (one hit-relevant collider here).
    let rewind = w
        .resource::<euc_physics::PhysicsWorld>()
        .unwrap()
        .rewind()
        .unwrap()
        .stats();
    eprintln!("{rewind:?}");
    assert_eq!((rewind.slots, rewind.colliders, rewind.dropped), (33, 1, 0));
    // 16 automatic shots, 3 single shots and 2 bursts of 3, each its own firing step.
    assert!(s.views >= 25, "{s:?}");
    assert_eq!(
        (s.live_fallbacks, s.ceiling_clamped, s.clamped, s.too_old),
        (0, 0, 0, 0),
        "{s:?}"
    );
}

#[test]
fn a_client_that_stops_sending_view_times_is_still_rewound() {
    let mut scene = armed(fire_script);
    scene.connect_and_own();
    // Warmed up before the script fires; then the client sends no view time with any frame.
    scene.clients[0]
        .world
        .lock()
        .unwrap()
        .remove_resource::<euc_netcode::InterpolationClock>()
        .expect("the client's render clock");
    scene.frames(SCRIPT + 60);
    let conn = scene.conn(0).unwrap();
    let w = scene.server_world.lock().unwrap();
    let lc = w.resource::<LagCompensator>().unwrap();
    let s = lc.stats();
    let c = lc.connection_stats(conn).unwrap();
    assert!(c.missing > SCRIPT, "{c:?}");
    // Every firing step traced in a view at the connection's average lag, none live.
    assert!(s.views >= 25, "{s:?}");
    assert_eq!(s.live_fallbacks, 0, "{s:?}");
}
