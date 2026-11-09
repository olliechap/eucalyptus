//! ACHT-02 on a networked session: the server's motion record and fire buckets read by
//! anti-cheat's movement, fire-bucket and unmatched-claim validators, ticked with netcode's
//! `ServerInputs::tick` after the world schedule, as a game host runs them.
//!
//! - The soak: 8 bots on `cross_continent`, predicting and rolling back, run the course (sprint,
//!   jump, crouch, slide, ladder, mantle, fall) and fire every weapon, with respawns, warps and
//!   buffs, and raise no `Review` or `Restrict` from movement or fire. Two minutes run in CI; the
//!   ten-minute run is ignored and run in release (the Built note records it). Netcode runs at
//!   60 Hz only until P6, so 128 Hz is covered by `tests/fire_bucket.rs` and the movement
//!   check's unit tests, not by a networked run.
//! - Every outside move is clean; a raw move nobody marks is `Review`, never `Restrict`.
//! - An injected fault that clears the weapon's cooldown is refused, its claims are rejected for
//!   the fire rate, and it reaches `Review`.
//! - A client predicting fire at twice the rate reaches `Review` on its unmatched claims.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use euc_anticheat::{
    AntiCheatServer, CaseBook, CheckCounters, FireRateValidator, MatchId, MovementValidator,
    Severity, UnmatchedClaimValidator, UnmatchedThresholds, ViolationEvent, ViolationKind,
};
use euc_ecs::{Entity, World};
use euc_gameplay::{CombatPlugin, MovementParams, RespawnRequest, TagRegistry, TagTable};
use euc_gameplay_net::{make_networked_weapon, mark_discontinuity, NetPawn, NetWeapon};
use euc_gameplay_weapons::{
    ActiveWeapon, Weapon, WeaponDef, WeaponId, WeaponLibrary, WeaponsPlugin,
};
use euc_kernel::FramePhase;
use euc_netcode::{FireBucket, LagCompensator, ServerInputs, ServerMotion, ServerRecord};
use euc_physics::WorldTransform;
use euc_replication::ReplicationRegistry;
use euc_transport::{ConnectionId, NetConditioner};

const AUTO: &str = r#"(
    name: "ac_auto",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 30,
    reload_secs: 0.5,
    spread: (base_deg: 0.3, per_shot_deg: 0.25, max_deg: 3.0, recovery_deg_per_s: 6.0, aim_multiplier: 0.4),
)"#;

/// The automatic at twice the rate: a client's tampered copy.
const AUTO_FAST: &str = r#"(
    name: "ac_auto",
    fire_mode: Auto,
    rpm: 1200.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 30,
    reload_secs: 0.5,
    spread: (base_deg: 0.3, per_shot_deg: 0.25, max_deg: 3.0, recovery_deg_per_s: 6.0, aim_multiplier: 0.4),
)"#;

const SINGLE: &str = r#"(
    name: "ac_single",
    fire_mode: Single,
    rpm: 300.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 4,
    reload_secs: 0.4,
)"#;

const BURST: &str = r#"(
    name: "ac_burst",
    fire_mode: Burst(count: 3),
    rpm: 900.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 9,
    reload_secs: 0.5,
)"#;

/// A high-rate automatic: 3,600 rpm, a shot every tick at 60 Hz.
const MINIGUN: &str = r#"(
    name: "ac_minigun",
    fire_mode: Auto,
    rpm: 3600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 200,
    reload_secs: 1.0,
)"#;

fn arsenal(world: &mut World, auto: &str) -> Vec<WeaponId> {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    [auto, SINGLE, BURST, MINIGUN]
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
    let ids = arsenal(world, AUTO);
    let class = reg.class("weapon").unwrap();
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    for (p, &pawn) in pawns.iter().enumerate() {
        // The harness has three slots: odd pawns carry the 3,600 rpm automatic in the first.
        let carried = if p % 2 == 1 {
            [ids[3], ids[1], ids[2]]
        } else {
            [ids[0], ids[1], ids[2]]
        };
        for (slot, id) in carried.iter().enumerate() {
            let weapon = world.spawn();
            let seed = 0xAC02_0000 + (p * 8 + slot) as u64;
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
    arsenal(world, AUTO);
}

fn arm_client_fast(world: &mut World) {
    arsenal(world, AUTO_FAST);
}

/// Anti-cheat on the scene's server: the three ACHT-02 validators, ticked after the world
/// schedule with the tick netcode simulated, and every event they file.
struct Watch {
    counters: Arc<CheckCounters>,
    events: Arc<Mutex<Vec<ViolationEvent>>>,
}

impl Watch {
    fn attach(scene: &mut Scene) -> Self {
        let counters = Arc::new(CheckCounters::default());
        let mut ac = AntiCheatServer::new(MatchId(2), HZ, 1.0, CaseBook::default());
        ac.register_validator(Box::new(MovementValidator::new(
            1.05,
            Arc::clone(&counters),
        )));
        ac.register_validator(Box::new(FireRateValidator::new(Arc::clone(&counters))));
        ac.register_validator(Box::new(UnmatchedClaimValidator::new(
            UnmatchedThresholds::default(),
            Arc::clone(&counters),
        )));
        let events: Arc<Mutex<Vec<ViolationEvent>>> = Arc::default();
        let (world, endpoint, out) = (
            Arc::clone(&scene.server_world),
            Arc::clone(&scene.server_endpoint),
            Arc::clone(&events),
        );
        let mut last = None;
        scene.server.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            10,
            "test.anticheat",
            move |_| {
                let w = world.lock().unwrap();
                let Some(tick) = w.resource::<ServerInputs>().map(|i| i.tick) else {
                    return;
                };
                if last == Some(tick) {
                    return;
                }
                last = Some(tick);
                let conns: Vec<ConnectionId> = endpoint
                    .lock()
                    .unwrap()
                    .connections()
                    .filter(|c| c.is_connected())
                    .map(|c| c.id())
                    .collect();
                ac.tick(&w, tick, &conns);
                out.lock().unwrap().extend(ac.take_events());
            },
        );
        Self { counters, events }
    }

    /// Events of `kind` at `severity` or above.
    fn count(&self, kind: ViolationKind, at_least: Severity) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.kind == kind && e.severity >= at_least)
            .count()
    }

    fn restricts(&self) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.severity == Severity::Restrict)
            .count()
    }

    fn summary(&self) -> String {
        format!(
            "movement excess {} (unowned {}), fire overdraws {}, unmatched reviews {}, events {:?}",
            self.counters.movement_excess(),
            self.counters.movement_excess_unowned(),
            self.counters.fire_overdraw(),
            self.counters.unmatched_reviews(),
            self.events
                .lock()
                .unwrap()
                .iter()
                .take(8)
                .collect::<Vec<_>>()
        )
    }
}

/// Each bot's buttons at script tick `t`, a 600-tick loop staggered by bot: the course
/// (sprint, jump, crouch, crouch-walk, the ladder and the mantle, a jump on top), a slide, and
/// each of its three weapons at its full rate (odd bots carry the 3,600 rpm automatic in the
/// first slot).
fn soak_script(i: usize, t: u64) -> &'static [&'static str] {
    match (t + 37 * i as u64) % 600 {
        0..20 => &["move_forward", "sprint", "fire"],
        20..26 => &["jump"],
        26..70 => &["fire"],
        70..100 => &["crouch"],
        100..130 => &["move_forward", "crouch", "fire"],
        130..400 => &["move_forward"],
        400..406 => &["move_forward", "jump"],
        406..450 => &["aim", "fire"],
        450..460 => &["move_back", "slot_1"],
        460..470 => &["fire"],
        470..474 => &["slot_2"],
        474..478 | 490..494 => &["fire"],
        500..504 => &["slot_0"],
        504..540 => &["fire"],
        544..560 => &["move_forward", "sprint"],
        560..575 => &["move_forward", "sprint", "crouch"],
        575..580 => &["reload"],
        _ => &[],
    }
}

fn soak_scene(clients: usize) -> Scene {
    let mut scene = Scene::with_conditioners(
        clients,
        |_| NetConditioner::profile("cross_continent").unwrap(),
        false,
        Setup {
            server: arm_server,
            client: arm_client,
            script_for: Some(soak_script),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene
}

/// The server's pawn `i`.
fn pawn(scene: &Scene, i: usize) -> Entity {
    scene.pawns[i]
}

/// Moves server pawn `pawn` by `dx` metres along +X outside its movement step: its state, its
/// mirror and its transform. With `mark`, the way a game's warp does it.
fn shove(scene: &Scene, pawn: Entity, dx: f32, mark: bool) {
    let mut w = scene.server_world.lock().unwrap();
    if let Some(mut p) = w.get::<NetPawn>(pawn).copied() {
        p.x += dx;
        w.insert(pawn, p).unwrap();
    }
    if let Some(mut t) = w.get::<WorldTransform>(pawn).copied() {
        t.position.0.x += f64::from(dx);
        w.insert(pawn, t).unwrap();
    }
    if mark {
        mark_discontinuity(&mut w, pawn);
    }
}

/// Runs the soak for `ticks` server ticks: every 600 ticks each bot respawns at its point, one
/// is warped every 700, and the first four bots' sprint is buffed by 30% for 400 ticks of
/// every 1,000.
fn soak(scene: &mut Scene, ticks: u64) {
    let n = scene.pawns.len();
    let base = MovementParams::default();
    for t in 0..ticks {
        scene.frame();
        if t % 600 == 599 {
            let mut w = scene.server_world.lock().unwrap();
            for i in 0..n {
                let _ = w.insert(scene.pawns[i], RespawnRequest);
            }
        }
        if t % 700 == 350 {
            shove(scene, pawn(scene, (t / 700) as usize % n), 3.0, true);
        }
        if t % 1000 == 0 || t % 1000 == 400 {
            let buffed = t % 1000 == 0;
            let mut w = scene.server_world.lock().unwrap();
            for i in 0..n.min(4) {
                let mut p = base.clone();
                if buffed {
                    p.sprint_speed *= 1.3;
                }
                let _ = w.insert(scene.pawns[i], p);
            }
        }
    }
}

fn assert_clean(watch: &Watch, ticks: u64, hz: u32, bots: usize) {
    let movement = watch.count(ViolationKind::Movement, Severity::Review);
    let fire = watch.count(ViolationKind::FireRate, Severity::Review);
    println!(
        "soak: {ticks} ticks at {hz} Hz, {bots} bots on cross_continent: {movement} movement and \
         {fire} fire-rate findings at Review or above, {} Restrict; {}",
        watch.restricts(),
        watch.summary()
    );
    assert_eq!(movement, 0, "{}", watch.summary());
    assert_eq!(fire, 0, "{}", watch.summary());
    assert_eq!(watch.restricts(), 0);
}

#[test]
fn a_two_minute_soak_of_eight_bots_is_clean() {
    let mut scene = soak_scene(8);
    let watch = Watch::attach(&mut scene);
    soak(&mut scene, 2 * 60 * u64::from(HZ));
    assert_clean(&watch, 2 * 60 * u64::from(HZ), HZ, 8);
}

/// The person check (delegated): run in release with
/// `cargo test --release -p euc_gameplay_net --test anticheat -- --ignored --nocapture`.
#[test]
#[ignore = "ten minutes of eight networked bots; run in release for the Built note"]
fn a_ten_minute_soak_of_eight_bots_is_clean() {
    let mut scene = soak_scene(8);
    let watch = Watch::attach(&mut scene);
    soak(&mut scene, 10 * 60 * u64::from(HZ));
    assert_clean(&watch, 10 * 60 * u64::from(HZ), HZ, 8);
}

fn one_bot(client: fn(&mut World), script: fn(u64) -> &'static [&'static str]) -> (Scene, Watch) {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script,
            server: arm_server,
            client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let watch = Watch::attach(&mut scene);
    (scene, watch)
}

fn walk(t: u64) -> &'static [&'static str] {
    match t % 200 {
        0..120 => &["move_forward"],
        _ => &["move_back"],
    }
}

#[test]
fn every_outside_move_is_clean_and_an_unmarked_one_is_only_review() {
    let (mut scene, watch) = one_bot(arm_client, walk);
    scene.frames(120);
    let p = pawn(&scene, 0);
    // A respawn, a marked warp and a hit with a damage impulse.
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(p, RespawnRequest)
        .unwrap();
    scene.frames(60);
    shove(&scene, p, 4.0, true);
    scene.frames(60);
    {
        let mut w = scene.server_world.lock().unwrap();
        let before = w.get::<ServerMotion>(p).copied().unwrap();
        w.send_event(euc_gameplay::Damaged {
            target: p,
            instigator: None,
            amount: 1.0,
            damage_type: euc_gameplay::TagId(0),
            hit_zone: euc_gameplay::HitZone::Body,
            impulse: euc_math::Vec3::new(5.0, 0.0, 0.0),
            source: euc_gameplay::DamageSource::Environment,
            health_after: 99.0,
        });
        drop(w);
        scene.frames(2);
        let after = scene
            .server_world
            .lock()
            .unwrap()
            .get::<ServerMotion>(p)
            .copied()
            .unwrap();
        assert!(
            after.discontinuity_tick > before.discontinuity_tick,
            "the impulse stamped nothing: {before:?} then {after:?}"
        );
    }
    scene.frames(60);
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
    // A mod's raw write, unmarked: a case for review, never a restriction.
    shove(&scene, p, 4.0, false);
    scene.frames(30);
    assert!(
        watch.count(ViolationKind::Movement, Severity::Review) > 0,
        "{}",
        watch.summary()
    );
    assert_eq!(watch.restricts(), 0);
}

/// Bursts of a second on the automatic, each pressed again so an empty magazine reloads.
fn spray(t: u64) -> &'static [&'static str] {
    match t % 100 {
        0..60 => &["fire"],
        _ => &[],
    }
}

#[test]
fn a_server_fault_that_skips_the_cooldown_is_refused_and_reviewed() {
    let (mut scene, watch) = one_bot(arm_client, spray);
    // The fault, in the shared weapon step (a mod, say): the cooldown cleared before every tick's
    // step, on the server and on the predicting client alike.
    let worlds = std::iter::once((&mut scene.server, Arc::clone(&scene.server_world))).chain(
        scene
            .clients
            .iter_mut()
            .map(|c| (&mut c.app, Arc::clone(&c.world))),
    );
    for (app, world) in worlds {
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, -5, "test.fault", move |_| {
                let mut w = world.lock().unwrap();
                let weapons: Vec<Entity> = w
                    .query::<(Entity, &NetWeapon)>()
                    .iter(&w)
                    .map(|(e, _)| e)
                    .collect();
                for e in weapons {
                    if let Some(mut n) = w.get::<NetWeapon>(e).copied() {
                        n.cooldown_bits = 0f32.to_bits();
                        w.insert(e, n).unwrap();
                    }
                }
            });
    }
    scene.frames(300);
    assert!(watch.counters.fire_overdraw() > 0, "{}", watch.summary());
    assert!(
        watch.count(ViolationKind::FireRate, Severity::Review) > 0,
        "{}",
        watch.summary()
    );
    assert_eq!(watch.restricts(), 0);
    // The overdrawn shots were refused: the shots the server let through stay within the
    // automatic's rate (10 a second for the 5 s run, plus the bucket's 2).
    let w = scene.server_world.lock().unwrap();
    let record = w.resource::<ServerRecord>().unwrap();
    for &weapon in record.weapons() {
        let b = w.get::<FireBucket>(weapon).unwrap();
        let fired = b.spent() - b.overdrawn();
        assert!(
            fired <= 2 + 50 + 1,
            "{fired} shots of {} went through",
            b.spent()
        );
    }
    assert!(
        record
            .weapons()
            .iter()
            .any(|&e| w.get::<FireBucket>(e).is_some_and(|b| b.overdrawn() > 0)),
        "no shot was refused"
    );
    // The client claimed hits on refused shots: netcode rejected them for the fire rate.
    let rejected = w
        .resource::<LagCompensator>()
        .unwrap()
        .stats()
        .verdicts
        .fire_rate;
    assert!(rejected > 0, "no claim was refused for the fire rate");
}

#[test]
fn a_client_predicting_twice_the_rate_reaches_review() {
    let (mut scene, watch) = one_bot(arm_client_fast, spray);
    scene.frames(900);
    assert!(
        watch.count(ViolationKind::FireRate, Severity::Review) > 0,
        "{}",
        watch.summary()
    );
    assert_eq!(watch.restricts(), 0);
    assert_eq!(
        watch.counters.fire_overdraw(),
        0,
        "the server's own fire stayed in rate"
    );
}

#[test]
fn an_honest_client_on_cross_continent_stays_below_review() {
    let mut scene = Scene::with_conditioners(
        1,
        |_| NetConditioner::profile("cross_continent").unwrap(),
        false,
        Setup {
            script: spray,
            server: arm_server,
            client: arm_client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let watch = Watch::attach(&mut scene);
    scene.frames(900);
    assert_eq!(
        watch.count(ViolationKind::FireRate, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
}
