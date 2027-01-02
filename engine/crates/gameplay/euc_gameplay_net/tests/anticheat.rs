//! ACHT-02 on a networked session: the server's motion record and fire buckets read by
//! anti-cheat's validators, run by `AntiCheatServerPlugin` in the server loop with the integrity
//! monitor (ACHT-10): every engine validator, ticked with netcode's `ServerInputs::tick` after
//! the world schedule, on a dev server that requires integrity and accepts the clients'
//! `DevNull` attestation.
//!
//! - The soak: 8 bots on `cross_continent`, predicting and rolling back, run the course (sprint,
//!   jump, crouch, slide, ladder, mantle, fall) and fire every weapon, with respawns, warps and
//!   buffs, and raise no `Review` or `Restrict` from movement or fire. Two minutes run in CI; the
//!   ten-minute run is ignored and run in release (the Built note records it). Netcode runs at
//!   60 Hz only until P6, so 128 Hz is covered by `tests/fire_bucket.rs` and the movement
//!   check's unit tests, not by a networked run.
//!   Each bot runs its own strip of the floor behind an end wall, and every discontinuity stamp
//!   must be one of the script's respawns and warps, so the check judged every other tick.
//! - The record is pinned around the step and the respawns; an honest pawn on the course is never
//!   stamped; an owned pawn's respawn sticks; `External` and a moving platform are stamped and
//!   clean.
//! - Every outside move is clean; a raw move nobody marks is `Review`, never `Restrict`.
//! - An injected fault that clears the weapon's cooldown is refused, its claims are rejected for
//!   the fire rate, and it reaches `Review`.
//! - A client predicting fire at twice the rate reaches `Review` on its unmatched claims.
//! - ACHT-05: on the hit-registration scene every confirmed hit carries the server's trace, the
//!   line-of-sight sampler re-traces each one in its rewound view, and none is blocked; the
//!   soak raises no line-of-sight finding.

mod common;

use std::sync::{Arc, Mutex};

use common::ac::{installed, with_anticheat, HEARTBEAT_S};
use common::*;
use euc_anticheat::{
    AntiCheatHandle, CheckCounters, LosStats, Severity, ViolationEvent, ViolationKind,
};
use euc_anticheat_integrity::IntegrityClient;
use euc_ecs::{Entity, World};
use euc_gameplay::{CharacterMovement, MovementMode, CAMERA, LOUDNESS, RESPAWN};
use euc_gameplay::{CombatPlugin, MovementParams, RespawnRequest, TagRegistry, TagTable};
use euc_gameplay_net::{
    make_networked_weapon, mark_discontinuity, mode_code, NetMode, NetPawn, NetWeapon,
    RECORD_BEFORE_RESPAWN, RECORD_MOTION, RESPAWN_MIRRORS,
};
use euc_gameplay_weapons::{
    ActiveWeapon, Weapon, WeaponDef, WeaponId, WeaponLibrary, WeaponsPlugin,
};
use euc_kernel::FramePhase;
use euc_netcode::{FireBucket, LagCompensator, ServerInputs, ServerMotion, ServerRecord};
use euc_physics::{PhysicsWorld, WorldTransform, SYNC_OUT};
use euc_replication::ReplicationRegistry;
use euc_transport::NetConditioner;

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
    los: Arc<Mutex<LosStats>>,
    server: AntiCheatHandle,
    clients: Vec<IntegrityClient>,
}

impl Watch {
    /// The scene's anti-cheat plugin (`common::ac`): the events it files each server tick.
    fn attach(scene: &mut Scene) -> Self {
        let installed = installed().expect("a scene built with `with_anticheat`");
        let events: Arc<Mutex<Vec<ViolationEvent>>> = Arc::default();
        let (handle, out) = (installed.server.clone(), Arc::clone(&events));
        scene.server.frame_loop_mut().add_phase_callback(
            FramePhase::NetSend,
            50,
            "test.anticheat",
            move |_| out.lock().unwrap().extend(handle.take_events()),
        );
        Self {
            counters: installed.checks.counters,
            events,
            los: installed.checks.los,
            server: installed.server,
            clients: installed.clients,
        }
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

/// One bot a lane on the course's floor, one lane each: A (the vault), B (the tall wall), C (the
/// ladder) and E (the short wall), and the four open strips between and beside them, so no bot
/// stands on another (a pawn carried by another pawn is an outside move). The harness's default
/// line puts pawns past the second off the floor's edge.
fn soak_place(i: usize) -> (euc_math::WorldPos, f32) {
    let z = [0.0, 6.0, 12.0, 18.0, 3.0, 9.0, 15.0, 20.4][i % 8];
    (
        euc_math::WorldPos(euc_math::DVec3::new(0.0, 0.0, z)),
        euc_gameplay::harness::FACE_PLUS_X,
    )
}

/// A wall across the floor's far end, so a bot running the course never walks off it.
fn end_wall(world: &mut World) {
    let wp = |x, y, z| euc_math::WorldPos(euc_math::DVec3::new(x, y, z));
    euc_gameplay::harness::GreyboxBuilder::new()
        .block(wp(36.0, 0.0, -3.0), wp(37.0, 4.0, 21.0), 0)
        .spawn(world);
}

fn soak_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    end_wall(world);
    arm_server(world, reg, pawns);
}

fn soak_client(world: &mut World) {
    end_wall(world);
    arm_client(world);
}

fn soak_scene(clients: usize) -> Scene {
    soak_scene_at(clients, HZ)
}

fn soak_scene_at(clients: usize, tick_hz: u32) -> Scene {
    let mut scene = Scene::with_conditioners(
        clients,
        |_| NetConditioner::profile("cross_continent").unwrap(),
        false,
        with_anticheat(Setup {
            server: soak_server,
            client: soak_client,
            script_for: Some(soak_script),
            place: Some(soak_place),
            tick_hz,
            ..Setup::pawn()
        }),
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
fn soak(scene: &mut Scene, ticks: u64) -> Stamps {
    let n = scene.pawns.len();
    let base = MovementParams::default();
    let mut stamps = Stamps {
        seen: vec![None; n],
        stamped: vec![0; n],
        respawns: vec![0; n],
        warps: vec![0; n],
        pushed: vec![None; n],
        push_m: 0.0,
        push_max_m: 0.0,
        push_ticks: 0,
    };
    for t in 0..ticks {
        scene.frame();
        stamps.read(scene);
        if t % 600 == 599 {
            let mut w = scene.server_world.lock().unwrap();
            for i in 0..n {
                let _ = w.insert(scene.pawns[i], RespawnRequest);
                stamps.respawns[i] += 1;
            }
        }
        if t % 700 == 350 {
            let i = (t / 700) as usize % n;
            shove(scene, pawn(scene, i), 3.0, true);
            stamps.warps[i] += 1;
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
    // Let the last tick's respawns land.
    for _ in 0..3 {
        scene.frame();
        stamps.read(scene);
    }
    stamps
}

/// The discontinuity stamps each soak pawn's record carried, against the outside moves the
/// script caused (no pawn in the soak rides a moving body, takes an impulse or goes External).
struct Stamps {
    seen: Vec<Option<u64>>,
    stamped: Vec<u64>,
    respawns: Vec<u64>,
    warps: Vec<u64>,
    /// Each pawn's running push total (ACHT-11) last tick, and what the pushes added up to: the
    /// metres, the largest in one tick and the pawn-ticks with one (NETC-20 reports them).
    pushed: Vec<Option<euc_math::DVec3>>,
    push_m: f64,
    push_max_m: f64,
    push_ticks: u64,
}

impl Stamps {
    fn read(&mut self, scene: &Scene) {
        let w = scene.server_world.lock().unwrap();
        for (i, &p) in scene.pawns.iter().enumerate() {
            let tick = w.get::<ServerMotion>(p).and_then(|m| m.discontinuity_tick);
            if tick.is_some() && tick != self.seen[i] {
                self.stamped[i] += 1;
                self.seen[i] = tick;
            }
            let pushed = w.get::<ServerMotion>(p).map(|m| m.pushed);
            if let (Some(now), Some(Some(last))) = (pushed, self.pushed.get(i)) {
                let d = ((now.x - last.x).powi(2)
                    + (now.y - last.y).powi(2)
                    + (now.z - last.z).powi(2))
                .sqrt();
                if d > 0.0 {
                    self.push_m += d;
                    self.push_max_m = self.push_max_m.max(d);
                    self.push_ticks += 1;
                }
            }
            self.pushed[i] = pushed;
        }
    }

    /// Every stamp is a respawn or a warp the script made, and every one of them was stamped:
    /// the check judged every other tick.
    fn assert_explained(&self) {
        println!(
            "stamps per pawn {:?}, respawns {:?}, warps {:?}",
            self.stamped, self.respawns, self.warps
        );
        println!(
            "pushes: {:.3} m over {} pawn-ticks, largest {:.4} m",
            self.push_m, self.push_ticks, self.push_max_m
        );
        for i in 0..self.stamped.len() {
            let caused = self.respawns[i] + self.warps[i];
            assert_eq!(self.stamped[i], caused, "pawn {i}: {:?}", self.stamped);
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
    assert_eq!(
        watch.count(ViolationKind::LineOfSight, Severity::Info),
        0,
        "{}",
        watch.summary()
    );
    assert_eq!(watch.restricts(), 0);
    // ACHT-10: the whole engine set ran through the plugin (input, RPC, movement, fire rate,
    // unmatched claims, line of sight) with the integrity monitor, and no honest client has a
    // `Review` of any kind, a case, a notice or a kick.
    let reviews: Vec<ViolationEvent> = watch
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.severity >= Severity::Review)
        .cloned()
        .collect();
    assert!(reviews.is_empty(), "{reviews:?}");
    let validators = watch
        .server
        .server(|ac| (ac.validators().count(), ac.cases().cases().count()))
        .unwrap();
    assert_eq!(validators, (6, 0));
    let wire = watch.server.wire_counts();
    println!(
        "integrity: {wire:?}; monitor {:?}; client heartbeats {:?}",
        watch.server.integrity_counts(),
        watch
            .clients
            .iter()
            .map(|c| c.counts().heartbeats_sent)
            .collect::<Vec<_>>()
    );
    assert_eq!(wire.policies_sent, bots as u64);
    assert_eq!((wire.notices_sent, wire.kicks), (0, 0));
    assert_eq!(watch.server.integrity_counts().connections, bots as u32);
    assert_eq!(watch.server.internal_errors(), 0);
    // Every client attested as a dev build and kept its heartbeat through the run.
    let beats = (ticks / u64::from(hz) / u64::from(HEARTBEAT_S)).saturating_sub(2);
    for c in &watch.clients {
        assert!(c.attested());
        assert!(c.counts().heartbeats_sent >= beats, "{:?}", c.counts());
    }
}

/// The soak's hit counts and, beside them, the views refused as degraded (ACHT-17): a view a
/// static dropped from physics' rewind window would have changed. The soak removes no static,
/// so none is degraded and no claim is judged live for it.
fn report_hits(scene: &Scene) {
    let w = scene.server_world.lock().unwrap();
    let Some(lag) = w.resource::<LagCompensator>() else {
        return;
    };
    let s = lag.stats();
    let v = s.verdicts;
    println!(
        "hits: {} claims ({} confirmed, {} adjusted, {} misses), {} projectile hits, {} unclaimed; \
         views {} built, {} degraded, {} live fallbacks; degraded claims {}",
        v.claims(),
        v.confirmed,
        v.adjusted,
        v.misses,
        v.projectile_hits,
        v.unclaimed,
        s.views,
        s.degraded,
        s.live_fallbacks,
        v.degraded
    );
    assert_eq!((s.degraded, v.degraded), (0, 0), "{s:?}");
}

#[test]
fn a_two_minute_soak_of_eight_bots_is_clean() {
    let mut scene = soak_scene(8);
    let watch = Watch::attach(&mut scene);
    let stamps = soak(&mut scene, 2 * 60 * u64::from(HZ));
    assert_clean(&watch, 2 * 60 * u64::from(HZ), HZ, 8);
    report_hits(&scene);
    let rollbacks: Vec<u64> = (0..scene.clients.len())
        .map(|i| scene.rollbacks(i))
        .collect();
    println!("rollbacks per client {rollbacks:?}");
    stamps.assert_explained();
}

/// The same bots on a server of 30 ticks a second (NETC-64): a longer tick makes nobody a cheat.
#[test]
fn a_two_minute_soak_at_30_hz_is_clean() {
    let mut scene = soak_scene_at(8, 30);
    let watch = Watch::attach(&mut scene);
    let stamps = soak(&mut scene, 2 * 60 * 30);
    assert_clean(&watch, 2 * 60 * 30, 30, 8);
    report_hits(&scene);
    stamps.assert_explained();
}

/// ACHT-05 on honest play: two shooters hitting strafing targets 8 m away over a clean link.
/// Every confirmed or adjusted hit carries a trace whose view lies in the rewind window, ten shots
/// a second is under the every-hit threshold, so the sampler re-traces every one, and none is
/// blocked.
#[test]
fn honest_hits_are_retraced_in_their_view_and_clear() {
    use euc_gameplay_net::hitreg::run;
    use euc_netcode::HitVerdict;
    let mut scene = Scene::with(
        4,
        CLEAN,
        false,
        with_anticheat(euc_gameplay_net::hitreg::setup()),
    );
    let watch = Watch::attach(&mut scene);
    let resolved = run(&mut scene);
    let judged = resolved
        .iter()
        .filter(|r| {
            matches!(
                r.verdict,
                HitVerdict::Confirmed { .. } | HitVerdict::Adjusted { .. }
            )
        })
        .count();
    let traced: Vec<_> = resolved.iter().filter_map(|r| r.trace).collect();
    assert!(judged >= 60, "{judged} judged hits");
    // A judged hit inside the window always has a view and a target.
    assert_eq!(traced.len(), judged);
    let pawns = &scene.pawns;
    assert!(traced
        .iter()
        .all(|t| pawns.contains(&t.shooter) && t.view.tick > 0));
    let s = *watch.los.lock().unwrap();
    println!("line of sight on hitreg: {s:?}");
    assert_eq!(s.traced, traced.len() as u64, "{s:?}");
    assert_eq!(
        (s.checked, s.sampled_out, s.shed),
        (s.traced, 0, 0),
        "{s:?}"
    );
    assert_eq!((s.unviewable, s.blocked), (0, 0), "{s:?}");
    assert_eq!(
        watch.count(ViolationKind::LineOfSight, Severity::Info),
        0,
        "{}",
        watch.summary()
    );
}

/// The person check (delegated): run in release with
/// `cargo test --release -p euc_gameplay_net --test anticheat -- --ignored --nocapture`.
#[test]
#[ignore = "ten minutes of eight networked bots; run in release for the Built note"]
fn a_ten_minute_soak_of_eight_bots_is_clean() {
    let mut scene = soak_scene(8);
    let watch = Watch::attach(&mut scene);
    let stamps = soak(&mut scene, 10 * 60 * u64::from(HZ));
    assert_clean(&watch, 10 * 60 * u64::from(HZ), HZ, 8);
    report_hits(&scene);
    let rollbacks: Vec<u64> = (0..scene.clients.len())
        .map(|i| scene.rollbacks(i))
        .collect();
    println!("rollbacks per client {rollbacks:?}");
    stamps.assert_explained();
}

fn one_bot(client: fn(&mut World), script: fn(u64) -> &'static [&'static str]) -> (Scene, Watch) {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        with_anticheat(Setup {
            script,
            server: arm_server,
            client,
            ..Setup::pawn()
        }),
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
    let before = stamp_of(&scene, p);
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(p, RespawnRequest)
        .unwrap();
    scene.frames(60);
    assert!(stamp_of(&scene, p) > before, "the respawn stamped nothing");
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

fn stamp_of(scene: &Scene, p: Entity) -> Option<u64> {
    scene
        .server_world
        .lock()
        .unwrap()
        .get::<ServerMotion>(p)
        .and_then(|m| m.discontinuity_tick)
}

fn idle(_: u64) -> &'static [&'static str] {
    &[]
}

/// The order the server schedule ran its systems in, last tick.
fn order(scene: &Scene) -> Vec<&'static str> {
    let w = scene.server_world.lock().unwrap();
    w.last_plan().iter().flatten().copied().collect()
}

#[test]
fn the_motion_record_is_pinned_around_the_step_and_the_respawns() {
    let (mut scene, _watch) = one_bot(arm_client, walk);
    scene.frames(3);
    let order = order(&scene);
    let at = |name: &str| {
        order
            .iter()
            .position(|s| *s == name)
            .unwrap_or_else(|| panic!("{name} is not in {order:?}"))
    };
    let pinned = [
        SYNC_OUT,
        RECORD_BEFORE_RESPAWN,
        RESPAWN,
        RESPAWN_MIRRORS,
        RECORD_MOTION,
        LOUDNESS,
        CAMERA,
    ]
    .map(at);
    assert!(pinned.is_sorted(), "{pinned:?} in {order:?}");
    // Nothing runs between the two record systems but the respawns and their mirrors.
    assert_eq!(
        pinned[4] - pinned[1],
        3,
        "{:?}",
        &order[pinned[1]..=pinned[4]]
    );
}

#[test]
fn an_owned_pawn_that_respawns_stays_respawned() {
    // Off the floor's +Z edge: it falls below the kill height and respawns at its spawn.
    let (mut scene, watch) = one_bot(arm_client, idle);
    scene.frames(30);
    let p = pawn(&scene, 0);
    let spawn = scene
        .server_world
        .lock()
        .unwrap()
        .get::<WorldTransform>(p)
        .unwrap()
        .position;
    {
        let mut w = scene.server_world.lock().unwrap();
        let mut n = w.get::<NetPawn>(p).copied().unwrap();
        n.z += 20.0;
        w.insert(p, n).unwrap();
        mark_discontinuity(&mut w, p);
    }
    let mut respawns = 0;
    let mut last = stamp_of(&scene, p);
    for _ in 0..240 {
        scene.frame();
        let now = stamp_of(&scene, p);
        if now != last {
            respawns += 1;
            last = now;
        }
    }
    let feet = scene
        .server_world
        .lock()
        .unwrap()
        .get::<WorldTransform>(p)
        .unwrap()
        .position;
    assert!(
        (feet.0.x - spawn.0.x).abs() < 0.05 && (feet.0.z - spawn.0.z).abs() < 0.05,
        "{feet:?} is not at the spawn {spawn:?}"
    );
    // The warp off the edge and the one respawn.
    assert!(
        respawns <= 2,
        "{respawns} stamps: it respawned again and again"
    );
    assert_eq!(watch.count(ViolationKind::Movement, Severity::Review), 0);
}

#[test]
fn an_honest_pawn_on_the_course_is_never_stamped() {
    // Sprint, jump, crouch, crouch-walk, the ladder, the climb and the mantle, a jump on top.
    let (mut scene, watch) = one_bot(arm_client, held);
    let p = pawn(&scene, 0);
    let mut modes = std::collections::BTreeSet::new();
    for _ in 0..600 {
        scene.frame();
        let m = scene
            .server_world
            .lock()
            .unwrap()
            .get::<ServerMotion>(p)
            .copied()
            .expect("a record");
        assert_eq!(m.discontinuity_tick, None, "stamped at {m:?}");
        modes.insert(m.mode);
    }
    for mode in [
        MovementMode::Walking,
        MovementMode::Sprinting,
        MovementMode::Crouching,
        MovementMode::Falling,
        MovementMode::Ladder,
    ] {
        assert!(
            modes.contains(&mode_code(mode)),
            "{mode:?} not in {modes:?}"
        );
    }
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Info),
        0,
        "{}",
        watch.summary()
    );
}

/// Sets server pawn `p`'s movement mode, in its state and its mirror.
fn set_mode(scene: &Scene, p: Entity, mode: MovementMode) {
    let mut w = scene.server_world.lock().unwrap();
    if let Some(mut m) = w.get::<CharacterMovement>(p).cloned() {
        m.mode = mode;
        w.insert(p, m).unwrap();
    }
    if let Some(mut n) = w.get::<NetPawn>(p).copied() {
        n.mode = NetMode::from(mode);
        w.insert(p, n).unwrap();
    }
}

#[test]
fn an_external_mode_is_stamped_in_and_out_and_clean() {
    let (mut scene, watch) = one_bot(arm_client, idle);
    scene.frames(60);
    let p = pawn(&scene, 0);
    let entered = server_tick(&scene) + 1;
    set_mode(&scene, p, MovementMode::External);
    // Another system drives it: 12 m in a few ticks, none of it marked.
    for _ in 0..4 {
        scene.frame();
        set_mode(&scene, p, MovementMode::External);
        shove(&scene, p, 3.0, false);
    }
    scene.frame();
    let during = stamp_of(&scene, p).expect("stamped while External");
    assert!(during >= entered, "{during} before {entered}");
    // Handed back: the tick it leaves is stamped too, then nothing.
    set_mode(&scene, p, MovementMode::Falling);
    scene.frame();
    let left = stamp_of(&scene, p).unwrap();
    assert!(left > during, "leaving stamped nothing: {left}");
    scene.frames(90);
    assert_eq!(stamp_of(&scene, p), Some(left));
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
}

fn server_tick(scene: &Scene) -> u64 {
    scene
        .server_world
        .lock()
        .unwrap()
        .resource::<ServerInputs>()
        .map_or(0, |i| i.tick)
}

#[test]
fn riding_a_moving_platform_is_stamped_and_clean() {
    let (mut scene, watch) = one_bot(arm_client, idle);
    scene.frames(60);
    let p = pawn(&scene, 0);
    // A kinematic platform beside the pawn, 1 m up, and the pawn warped (marked) onto it.
    let (platform, mut at) = {
        let mut w = scene.server_world.lock().unwrap();
        let feet = w.get::<WorldTransform>(p).unwrap().position;
        let at = feet.offset(euc_math::Vec3::new(0.0, 1.0, 0.0));
        let platform = w.spawn();
        w.insert(platform, WorldTransform::at(at)).unwrap();
        w.insert(
            platform,
            euc_physics::Collider::new(euc_physics::ShapeRef::cuboid(euc_math::Vec3::new(
                2.0, 0.25, 2.0,
            ))),
        )
        .unwrap();
        w.insert(platform, euc_physics::RigidBody::kinematic())
            .unwrap();
        (platform, at)
    };
    {
        let mut w = scene.server_world.lock().unwrap();
        if let Some(mut n) = w.get::<NetPawn>(p).copied() {
            n.y += 1.28;
            w.insert(p, n).unwrap();
        }
        if let Some(mut t) = w.get::<WorldTransform>(p).copied() {
            t.position.0.y += 1.28;
            w.insert(p, t).unwrap();
        }
        mark_discontinuity(&mut w, p);
    }
    scene.frames(60);
    let body = scene
        .server_world
        .lock()
        .unwrap()
        .resource::<PhysicsWorld>()
        .unwrap()
        .body_of(platform);
    let ground = |scene: &Scene| {
        scene
            .server_world
            .lock()
            .unwrap()
            .get::<CharacterMovement>(p)
            .and_then(|m| m.ground_body)
    };
    assert!(
        body.is_some() && ground(&scene) == body,
        "not on the platform"
    );
    let settled = stamp_of(&scene, p);
    // The platform carries it along +X at 9 m/s, above any walking envelope, for a second.
    let mut stamped = 0;
    let mut last = settled;
    for _ in 0..60 {
        at = at.offset(euc_math::Vec3::new(0.15, 0.0, 0.0));
        scene
            .server_world
            .lock()
            .unwrap()
            .insert(platform, WorldTransform::at(at))
            .unwrap();
        scene.frame();
        let now = stamp_of(&scene, p);
        if now != last {
            stamped += 1;
            last = now;
        }
    }
    assert_eq!(ground(&scene), body, "fell off the platform");
    assert!(stamped >= 55, "{stamped} of 60 ticks stamped");
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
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
        with_anticheat(Setup {
            script: spray,
            server: arm_server,
            client: arm_client,
            ..Setup::pawn()
        }),
    );
    scene.connect_and_own();
    let watch = Watch::attach(&mut scene);
    // Three of `anticheat.unmatched_window_s`'s 10 s windows.
    scene.frames(1_900);
    assert_eq!(
        watch.count(ViolationKind::FireRate, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
}

/// Pawns 0 and 1 face each other on one line across the open floor west of the course. Pawn 3
/// faces east on another line and backs west into pawn 2, which sprints east into it. Pawn 4
/// walks east into pawn 5, which stands 0.4 m to its side, so the two meet at an angle.
fn push_place(i: usize) -> (euc_math::WorldPos, f32) {
    let wp = |x, z| euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z));
    let east = euc_gameplay::harness::FACE_PLUS_X;
    let west = east + std::f32::consts::PI;
    match i {
        0 => (wp(-14.0, 10.0), east),
        1 => (wp(-6.0, 10.0), west),
        2 => (wp(-14.0, 4.0), east),
        3 => (wp(-10.0, 4.0), east),
        4 => (wp(-14.0, 16.0), east),
        _ => (wp(-10.0, 16.4), east),
    }
}

/// For 4 s: pawns 0 and 1 walk into each other, pawn 2 sprints and pawn 3 walks back, pawn 4
/// walks and pawn 5 stands. Then all stand.
fn push_script(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0 | 1 | 4, 0..240) => &["move_forward"],
        (2, 0..240) => &["move_forward", "sprint"],
        (3, 0..240) => &["move_back"],
        _ => &[],
    }
}

/// ACHT-11: the character controller's depenetration moves a pawn out of a pawn it touches
/// inside its own step. BEH-10's bot fill soak found it (`reviews/beh10-pr407-review.md`, 2.4);
/// without the record's push the sprint into a pawn walking back reads 5.6 m/s against 4.2.
#[test]
fn pawns_pushing_pawns_are_clean() {
    let mut scene = Scene::with(
        6,
        CLEAN,
        false,
        with_anticheat(Setup {
            server: arm_server,
            client: arm_client,
            place: Some(push_place),
            script_for: Some(push_script),
            ..Setup::pawn()
        }),
    );
    scene.connect_and_own();
    let watch = Watch::attach(&mut scene);
    scene.frames(360);
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
}

/// ACHT-11: a push out of level geometry stays the pawn's own motion. A block dropped onto a
/// standing pawn's side overlaps it by 0.3 m; its steps pop it out. The record explains none of
/// it, so the pop is judged: a check that subtracted every depenetration would read it clean.
#[test]
fn a_pop_out_of_level_geometry_is_the_pawns_own_motion() {
    let (mut scene, watch) = one_bot(arm_client, |_| &[]);
    scene.frames(120);
    let p = pawn(&scene, 0);
    let (before, feet) = {
        let w = scene.server_world.lock().unwrap();
        (
            w.get::<ServerMotion>(p).copied().unwrap(),
            w.get::<WorldTransform>(p).unwrap().position,
        )
    };
    assert_eq!(watch.count(ViolationKind::Movement, Severity::Review), 0);
    {
        // The pawn's radius is 0.35 m; the block's west face 0.3 m inside it.
        let wp = |x, y, z| euc_math::WorldPos(euc_math::DVec3::new(x, y, z));
        let (x, z) = (feet.0.x, feet.0.z);
        let mut w = scene.server_world.lock().unwrap();
        euc_gameplay::harness::GreyboxBuilder::new()
            .block(wp(x + 0.05, 0.0, z - 1.0), wp(x + 1.0, 2.5, z + 1.0), 0)
            .spawn(&mut w);
    }
    scene.frames(30);
    let w = scene.server_world.lock().unwrap();
    let after = w.get::<ServerMotion>(p).copied().unwrap();
    assert!(
        after.feet.0.x < before.feet.0.x - 0.2,
        "the block pushed nothing: {before:?} then {after:?}"
    );
    assert_eq!(
        after.pushed, before.pushed,
        "a wall's push is not another pawn's"
    );
    assert!(
        watch.count(ViolationKind::Movement, Severity::Review) > 0,
        "the pop was explained away: {}",
        watch.summary()
    );
}

/// ACHT-12's scene: a wall along +X whose face looks along +Z, at z = -0.37, a pawn's radius
/// and skin south of pawn 0's line.
fn wall_lane(world: &mut World) {
    let wp = |x, y, z| euc_math::WorldPos(euc_math::DVec3::new(x, y, z));
    let face = -0.37;
    euc_gameplay::harness::GreyboxBuilder::new()
        .block(wp(-16.0, 0.0, face - 1.0), wp(-4.0, 2.5, face), 0)
        .spawn(world);
}

fn wall_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    wall_lane(world);
    arm_server(world, reg, pawns);
}

fn wall_client(world: &mut World) {
    wall_lane(world);
    arm_client(world);
}

/// Pawn 0 walks +X along the wall from x = -14; the others stand north of its line, each a
/// little inside it, so pawn 0 squeezes between each and the wall.
fn wall_place(i: usize) -> (euc_math::WorldPos, f32) {
    let wp = |x, z| euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z));
    let off = 0.69;
    match i {
        0 => (wp(-14.0, 0.0), euc_gameplay::harness::FACE_PLUS_X),
        _ => (
            wp(-13.0 + 1.5 * i as f64, off),
            euc_gameplay::harness::FACE_PLUS_X,
        ),
    }
}

fn wall_script(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 0..160) => &["move_forward"],
        _ => &[],
    }
}

/// ACHT-12: an honest pawn squeezing along a wall past pawns that stand a little inside its
/// line. The controller before PHYS-25 PR B (`faults::set_mover_off`, `EUC_PHYSICS_BEFORE=phys25`)
/// pushes it out of each pawn, at a slant, and the wall pushes it back in the same step;
/// reporting the whole push out of the pawn left the wall's push back, and the slide along the
/// wall, in its own motion (the 16-client net soak's six findings). The pinch is 1 cm narrower
/// than the pawn: today's cast passed into that overlap. The mover keeps pawns solid at
/// skin − τ, so pawn 0 stops at the first pawn, clean (R86 of
/// `reviews/phys25-prb-measurement-plan-review.md`); the push coverage is
/// [`a_pawn_overlapped_against_a_wall_walks_out_clean`]'s.
#[test]
fn a_pawn_squeezing_between_pawns_and_a_wall_is_clean() {
    let end = |static_last_off: bool, pair_off: bool, mover_off: bool| {
        let was_static_last = euc_physics::faults::set_static_last_off(static_last_off);
        let was_pair = euc_physics::faults::set_capsule_pair_off(pair_off);
        let was_mover = euc_physics::faults::set_mover_off(mover_off);
        let mut scene = Scene::with(
            4,
            CLEAN,
            false,
            with_anticheat(Setup {
                server: wall_server,
                client: wall_client,
                place: Some(wall_place),
                script_for: Some(wall_script),
                ..Setup::pawn()
            }),
        );
        scene.connect_and_own();
        let watch = Watch::attach(&mut scene);
        let p = pawn(&scene, 0);
        scene.frames(240);
        euc_physics::faults::set_static_last_off(was_static_last);
        euc_physics::faults::set_capsule_pair_off(was_pair);
        euc_physics::faults::set_mover_off(was_mover);
        let w = scene.server_world.lock().unwrap();
        let end = w.get::<ServerMotion>(p).copied().unwrap();
        let first = w.get::<ServerMotion>(pawn(&scene, 1)).copied().unwrap();
        drop(w);
        (watch, (end, first))
    };
    let _ = euc_physics::take_mover_counters();
    let (watch, (now, first)) = end(false, false, false);
    let counters = euc_physics::take_mover_counters();
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
    // R86: it stops at or beyond skin − τ of the first pawn, with no push out of the wall on any
    // tick, on the server or in any client's prediction (the floor re-seats pawns whose height
    // is under the skin, which the 2⁻¹⁰ m wire grid did before REPL-25, with or without the
    // mover).
    let shape = euc_physics::CharacterShape::default();
    let (x1, z1) = (first.feet.0.x, first.feet.0.z);
    let gap = (now.feet.0.x - x1).hypot(now.feet.0.z - z1) - 2.0 * f64::from(shape.radius);
    assert!(
        gap >= f64::from(shape.skin) - 1e-4 - 1e-6,
        "end gap {gap} to the first pawn at {first:?}"
    );
    assert_eq!(counters.steep_static_pushes, 0, "{counters:?}");
    // The mover: pawn 0 stops at the first pawn, at the skin, with no overlap to push out of.
    // REPL-25 took the mirrors off the wire grid, which moved every end here off it; before it
    // (-11.7041015625, 0.0), and below (-3.4365234375, 0.0) and (-3.4248046875, 0.0).
    assert_eq!(
        (now.feet.0.x, now.feet.0.z),
        (-11.705670356750488, 1.0029103947317708e-7),
        "{now:?}"
    );
    // The controller before PR B, bit for bit (R86): ACHT-12 changed only what is reported;
    // PHYS-21 resolves the wall last, so the pawn ends each pinch outside the wall and squeezes
    // past all three 0.8 cm less far than before PHYS-21 and PHYS-22.
    let (watch, (before, _)) = end(false, false, true);
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
    assert_eq!(
        (before.feet.0.x, before.feet.0.z),
        (-3.3971102237701416, 2.1875163724871527e-7),
        "{before:?}"
    );
    let (_, (before, _)) = end(true, true, true);
    assert_eq!(
        (before.feet.0.x, before.feet.0.z),
        (-3.3886501789093018, 1.8253534506129654e-7),
        "{before:?}"
    );
}

/// The lane D crossing's case: its start, its yaw, and whether it sprints.
static SEAM_CASE: std::sync::Mutex<(f64, f64, f32, bool)> =
    std::sync::Mutex::new((0.0, -5.0, std::f32::consts::PI, false));

fn seam_place(_: usize) -> (euc_math::WorldPos, f32) {
    let (x, z, yaw, _) = *SEAM_CASE.lock().unwrap();
    (euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z)), yaw)
}

fn seam_script(_: usize, t: u64) -> &'static [&'static str] {
    let sprint = SEAM_CASE.lock().unwrap().3;
    match (t, sprint) {
        (0..20, _) => &[],
        (_, false) => &["move_forward"],
        (_, true) => &["move_forward", "sprint"],
    }
}

/// R79(9) of `reviews/phys25-prb-measurement-plan-review.md`, the PHYS-25 WP's scripted seam
/// crossing: lane D's floor meets the course's main floor flush at z = −3 (two cuboids). A pawn
/// walks and sprints across the seam at 0°, ±30° and ±60° to its normal, and slides along it
/// with its feet on the seam. On the server, every tick: no vertical displacement over 1e-4 m,
/// no horizontal speed lost over 1% against the steady speed before the seam, no static push at
/// the seam (none across it, none steep, and none over 2⁻¹⁰ m), and no movement `Review`. The
/// floor's re-seat is expected and allowed: a static push straight up of about 0.00047 m every
/// tick, on flat floor as much as at the seam, which the wire grid's 2⁻¹⁰ m rounding left before
/// REPL-25 and which the test still allows.
#[test]
fn crossing_lane_ds_floor_seam_is_smooth_and_clean() {
    use std::f32::consts::{FRAC_PI_2, PI};
    let yaws = [0.0f32, 30.0, -30.0, 60.0, -60.0];
    let mut cases: Vec<(String, (f64, f64, f32, bool))> = Vec::new();
    for sprint in [false, true] {
        for d in yaws {
            // Facing +Z is a yaw of π; the start is 2 m before the seam along the heading.
            let yaw = PI + d.to_radians();
            cases.push((
                format!("across at {d}°, sprint {sprint}"),
                (0.0, -5.0, yaw, sprint),
            ));
        }
        cases.push((
            format!("along the seam, sprint {sprint}"),
            (-12.0, -3.0, -FRAC_PI_2, sprint),
        ));
    }
    for (name, case) in cases {
        *SEAM_CASE.lock().unwrap() = case;
        let mut scene = Scene::with(
            1,
            CLEAN,
            false,
            with_anticheat(Setup {
                server: arm_server,
                client: arm_client,
                place: Some(seam_place),
                script_for: Some(seam_script),
                ..Setup::pawn()
            }),
        );
        scene.connect_and_own();
        let watch = Watch::attach(&mut scene);
        let p = pawn(&scene, 0);
        let mut track: Vec<(euc_math::DVec3, euc_math::Vec3, euc_math::Vec3)> = Vec::new();
        for _ in 0..140 {
            scene.frames(1);
            let w = scene.server_world.lock().unwrap();
            let m = w.get::<ServerMotion>(p).copied().unwrap();
            let c = w.get::<CharacterMovement>(p).unwrap();
            if track.last().is_none_or(|l| l.0 != m.feet.0) || track.len() < 2 {
                track.push((m.feet.0, c.static_pushed_out, c.steep_pushed_out));
            }
        }
        assert_eq!(
            watch.count(ViolationKind::Movement, Severity::Review),
            0,
            "{name}: {}",
            watch.summary()
        );
        let speed = |i: usize| {
            let (a, b) = (track[i - 1].0, track[i].0);
            (b.x - a.x).hypot(b.z - a.z)
        };
        let seam = -3.0;
        let near = |z: f64| (z - seam).abs() < 0.6;
        // The steady speed: the moving ticks before the seam's neighbourhood, after the start.
        let moving: Vec<usize> = (1..track.len()).filter(|&i| speed(i) > 1e-3).collect();
        assert!(moving.len() > 30, "{name}: {} moving ticks", moving.len());
        let steady = speed(
            moving[moving.len() / 4]
                .max(moving[0] + 20)
                .min(*moving.last().unwrap()),
        );
        let (mut worst_dy, mut worst_loss, mut pushes) = (0.0f64, 0.0f64, 0u32);
        let along = name.starts_with("along");
        for &i in &moving[moving.len() / 4..] {
            let (a, b) = (track[i - 1].0, track[i].0);
            if along || near(a.z) || near(b.z) {
                worst_dy = worst_dy.max((b.y - a.y).abs());
                worst_loss = worst_loss.max(1.0 - speed(i) / steady);
                // The floor re-seats a pose under the skin (the 2⁻¹⁰ m wire grid's, before REPL-25)
                // on every tick on or off the seam; anything across, steep or larger is the seam's.
                let (st, steep) = (track[i].1, track[i].2);
                pushes += u32::from(
                    st.x.hypot(st.z) > 1e-6 || st.y > 1.0 / 1024.0 || steep != euc_math::Vec3::ZERO,
                );
            }
        }
        let crossed = track.iter().any(|t| t.0.z > seam + 0.5) && track[0].0.z < seam - 0.5;
        println!(
            "{name}: steady {steady:.6} m/tick, worst |dy| {worst_dy:.3e} m, worst speed loss {:.4}%, ticks with a static push at the seam other than the floor re-seating {pushes}, crossed {crossed}",
            worst_loss * 100.0
        );
        assert!(along || crossed, "{name}: never crossed the seam");
        assert!(worst_dy <= 1e-4, "{name}: vertical displacement {worst_dy}");
        assert!(worst_loss <= 0.01, "{name}: speed loss {worst_loss}");
        assert_eq!(pushes, 0, "{name}: a static push at the seam");
    }
}

/// R91, R101 and R103: pawn 0 against the wall, overlapped where it stands, as a correction
/// would leave it. Layout 0: a pawn abreast 1 cm inside it; layout 1: abreast 3 cm inside;
/// layout 2: abreast 1 cm, and two more 3 cm inside behind it, straight and at a slant;
/// layout 3: pawn 0 1 cm inside the wall's skin and a pawn abreast 1 cm inside it, held by a
/// second wall so pawn 0's step pushes it into the first. Pawn 0 walks out along the wall.
static OVERLAP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static OVERLAP_SCENES: Mutex<()> = Mutex::new(());

/// Layout 3's second wall: a 2 m block north of the partner, its face at the partner's skin,
/// so the partner cannot give way and pawn 0's own step pushes it into the south wall.
fn overlap_lane(world: &mut World) {
    wall_lane(world);
    if OVERLAP.load(std::sync::atomic::Ordering::SeqCst) == 3 {
        let wp = |x, y, z| euc_math::WorldPos(euc_math::DVec3::new(x, y, z));
        let face = 0.68 + 0.37;
        euc_gameplay::harness::GreyboxBuilder::new()
            .block(wp(-15.0, 0.0, face), wp(-13.0, 2.5, face + 1.0), 0)
            .spawn(world);
    }
}

fn overlap_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    overlap_lane(world);
    arm_server(world, reg, pawns);
}

fn overlap_client(world: &mut World) {
    overlap_lane(world);
    arm_client(world);
}

fn overlap_place(i: usize) -> (euc_math::WorldPos, f32) {
    let wp = |x, z| euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z));
    let face = euc_gameplay::harness::FACE_PLUS_X;
    // Centre distances for 1 and 3 cm inside two radii, 0.70 m.
    let slant = |dx: f64, d: f64| (d * d - dx * dx).sqrt();
    match (OVERLAP.load(std::sync::atomic::Ordering::SeqCst), i) {
        (3, 0) => (wp(-14.0, -0.01), face),
        (3, 1) => (wp(-14.0, 0.68), face),
        (_, 0) => (wp(-14.0, 0.0), face),
        (1, 1) => (wp(-14.0, 0.67), face),
        (0 | 2, 1) => (wp(-14.0, 0.69), face),
        (2, 2) => (wp(-14.3, slant(0.3, 0.67)), face),
        (2, _) => (wp(-14.67, 0.0), face),
        // Layouts 0, 1 and 3 have one overlapping pawn; the rest stand well away.
        (_, i) => (wp(-14.0 - 3.0 * i as f64, 6.0), face),
    }
}

fn overlap_script(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 0..120) => &["move_forward"],
        _ => &[],
    }
}

/// R91, R101 to R104: the push a correction leaves is credited by ACHT-12's rule. In each
/// layout pawn 0 starts overlapped against the wall and walks out along it, with no `Review`,
/// and ends at its pinned position. Each partner takes a push of at least 1 mm; pawn 0 does in
/// layouts 2 and 3 (in layouts 0 and 1 its push is under the rule's 1e-6 m cutoff, so its credit
/// is not exercised there, R104). The credit rule only reports (R102): with the merged rule
/// (`set_wall_credit_off`) every pawn ends bit for bit where it did, and in layout 3 the two
/// rules credit pawn 0 differently and the rule's pass found the wall opposing its push.
/// Half again the walk on top (a raw write each step) is caught.
#[test]
fn a_pawn_overlapped_against_a_wall_walks_out_clean() {
    let _scenes = OVERLAP_SCENES.lock().unwrap_or_else(|e| e.into_inner());
    let run = |gain: f32, credit_off: bool| {
        let was = euc_physics::faults::set_wall_credit_off(credit_off);
        let mut scene = Scene::with(
            4,
            CLEAN,
            false,
            with_anticheat(Setup {
                server: overlap_server,
                client: overlap_client,
                place: Some(overlap_place),
                script_for: Some(overlap_script),
                ..Setup::pawn()
            }),
        );
        scene.connect_and_own();
        let watch = Watch::attach(&mut scene);
        let p = pawn(&scene, 0);
        let extra = gain * MovementParams::default().walk_speed / 60.0;
        let mut pushed = [0.0f64; 4];
        let _ = euc_physics::faults::take_credit_opposed();
        for _ in 0..180 {
            scene.frame();
            let mut w = scene.server_world.lock().unwrap();
            for (k, got) in pushed.iter_mut().enumerate() {
                if let Some(m) = w.get::<ServerMotion>(pawn(&scene, k)) {
                    *got = got.max(m.pushed.length());
                }
            }
            if extra > 0.0
                && let Some(mut n) = w.get::<NetPawn>(p).copied()
            {
                n.x += extra;
                w.insert(p, n).unwrap();
            }
        }
        euc_physics::faults::set_wall_credit_off(was);
        let opposed = euc_physics::faults::take_credit_opposed();
        let w = scene.server_world.lock().unwrap();
        let end = w.get::<ServerMotion>(p).copied().unwrap();
        let ends: Vec<_> = (0..4)
            .map(|k| w.get::<ServerMotion>(pawn(&scene, k)).map(|m| m.feet))
            .collect();
        (watch, pushed, end, ends, opposed)
    };
    // Pawn 0's end in each layout, and how many pawns overlap it. REPL-25 took the mirrors off
    // the wire grid; before it the ends were -6.0576171875, -6.0576171875, -6.0166015625 and
    // -6.033203125, each with z 0.
    let pins = [
        ((-6.02604866027832, 3.4855327157856664e-7), 2),
        ((-6.02604866027832, 3.4855327157856664e-7), 2),
        ((-5.984856605529785, 3.9325698253378505e-7), 4),
        ((-6.002703666687012, 3.6418691706785467e-7), 2),
    ];
    for (layout, &(pin, overlapping)) in pins.iter().enumerate() {
        OVERLAP.store(layout, std::sync::atomic::Ordering::SeqCst);
        let (watch, pushed, end, ends, opposed) = run(0.0, false);
        assert_eq!(
            watch.count(ViolationKind::Movement, Severity::Review),
            0,
            "layout {layout}: {}",
            watch.summary()
        );
        // The partners have no wall, so their credit is their push: each at least 1 mm.
        // Pawn 0's push, against the wall, is credited only along it, so its own `c` is
        // checked through the rule's opposed branch below (layout 3).
        for (k, got) in pushed.iter().enumerate().take(overlapping).skip(1) {
            assert!(
                *got >= 1e-3,
                "layout {layout}: pawn {k} took a push of {got} m"
            );
        }
        assert_eq!(
            (end.feet.0.x, end.feet.0.z),
            pin,
            "layout {layout}: {end:?}"
        );
        let (watch, merged, _, merged_ends, _) = run(0.0, true);
        assert_eq!(
            watch.count(ViolationKind::Movement, Severity::Review),
            0,
            "layout {layout}, the merged rule: {}",
            watch.summary()
        );
        assert_eq!(
            ends, merged_ends,
            "layout {layout}: the merged rule moved a pawn"
        );
        if layout == 3 {
            assert!(
                opposed.0 > 0 && opposed.1 >= 1e-3,
                "layout 3: the opposed branch ran {} times, its longest push {} m",
                opposed.0,
                opposed.1
            );
            assert_ne!(
                pushed[0], merged[0],
                "layout 3: the rules credit pawn 0 alike"
            );
        }
        let (watch, _, _, _, _) = run(0.5, false);
        assert!(
            watch.count(ViolationKind::Movement, Severity::Review) > 0,
            "layout {layout}: the gain: {}",
            watch.summary()
        );
    }
}

/// The abuse cases' geometry (ACHT-12's C4), chosen before a scene is built: 0 to 2 a pawn held
/// against a wall by a colluding pawn, running along the wall, back towards the pusher's side
/// along the wall (straight at the pusher it cannot move) and diagonally into the wall; 3 the
/// pair in a corner, running out along one wall; 4 and 5 the pusher off the axes (PHYS-22), 25°
/// and 60° west of north, the held pawn running along the wall and diagonally into it.
/// The scene setup functions read it, so the tests that set it hold `ABUSE_SCENES` while their
/// scenes run: test threads run in parallel.
static ABUSE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static ABUSE_SCENES: Mutex<()> = Mutex::new(());

fn abuse_case() -> usize {
    ABUSE.load(std::sync::atomic::Ordering::SeqCst)
}

/// The steepest walkable slope (the default limit is 50°): case 6's ramp under pawn 0.
const RAMP_DEG: f32 = 49.0;

/// Where case 6's ramp surface meets the floor: it rises towards +X from x = RAMP_FOOT.
const RAMP_FOOT: f64 = -11.0;

/// The height of case 6's ramp surface at `x`.
fn ramp_height(x: f64) -> f64 {
    (x - RAMP_FOOT) * f64::from(RAMP_DEG).to_radians().tan()
}

/// The south wall at z = -0.37 and, in the corner case, an east wall at x = -9.63; in case 6 a
/// ramp at [`RAMP_DEG`] rising along the wall from x = [`RAMP_FOOT`], and the wall 12 m tall.
fn abuse_walls(world: &mut World) {
    let wp = |x, y, z| euc_math::WorldPos(euc_math::DVec3::new(x, y, z));
    let mut b = euc_gameplay::harness::GreyboxBuilder::new().block(
        wp(-16.0, 0.0, -1.37),
        wp(-4.0, 2.5, -0.37),
        0,
    );
    if abuse_case() == 3 {
        b = b.block(wp(-9.63, 0.0, -1.37), wp(-8.63, 2.5, 4.0), 0);
    }
    if abuse_case() == 6 {
        b = b.block(wp(-16.0, 2.5, -1.37), wp(-4.0, 12.0, -0.37), 0);
    }
    b.spawn(world);
    if abuse_case() == 6 {
        // Turned about +Z so its top face's normal is (-sin, cos, 0): the surface rises towards
        // +X, along the wall. Half 0.5 m thick, so its centre is half that below the surface.
        let a = RAMP_DEG.to_radians();
        let (mid, half) = (-7.5, 7.0 / f64::from(a.cos()) / 2.0);
        let ramp = world.spawn();
        let centre = wp(
            mid + 0.5 * f64::from(a.sin()),
            ramp_height(mid) - 0.5 * f64::from(a.cos()),
            0.0,
        );
        world
            .insert(
                ramp,
                WorldTransform {
                    position: centre,
                    rotation: euc_math::Quat::from_axis_angle(
                        euc_math::Vec3::new(0.0, 0.0, 1.0),
                        a,
                    ),
                },
            )
            .unwrap();
        world
            .insert(
                ramp,
                euc_physics::Collider::new(euc_physics::ShapeRef::cuboid(euc_math::Vec3::new(
                    half as f32,
                    0.5,
                    3.0,
                ))),
            )
            .unwrap();
    }
}

fn abuse_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    abuse_walls(world);
    arm_server(world, reg, pawns);
}

fn abuse_client(world: &mut World) {
    abuse_walls(world);
    arm_client(world);
}

/// The way the held pawn runs in each case.
fn abuse_dir() -> euc_math::Vec3 {
    let s = std::f32::consts::FRAC_1_SQRT_2;
    match abuse_case() {
        0 => euc_math::Vec3::new(1.0, 0.0, 0.0),
        1 => euc_math::Vec3::new(-1.0, 0.0, 0.0),
        2 | 5 => euc_math::Vec3::new(s, 0.0, -s),
        4 => euc_math::Vec3::new(1.0, 0.0, 0.0),
        // Up case 6's ramp, along its surface: a gain across alone would sink into the ramp
        // and the controller would push it back out.
        6 => {
            let a = RAMP_DEG.to_radians();
            euc_math::Vec3::new(a.cos(), a.sin(), 0.0)
        }
        _ => euc_math::Vec3::new(-1.0, 0.0, 0.0),
    }
}

/// Pawn 0 against the wall (in the corner, against both). Pawn 1 a hair inside it, walking
/// into it: from the north, or from the north-west at a slant when pawn 0 runs west, back
/// along the wall under the push, and in the corner.
///
/// Cases 0 to 3 place pawn 1 on an axis or at 45° from pawn 0: until PHYS-22 capsule-capsule
/// push normals at other offsets were rotated. Cases 4 and 5 are PHYS-22's oblique pushers.
fn abuse_place(i: usize) -> (euc_math::WorldPos, f32) {
    let wp = |x, z| euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z));
    let d = abuse_dir();
    let face = (-d.x).atan2(-d.z);
    let south_east = -std::f32::consts::FRAC_PI_4;
    match (abuse_case(), i) {
        // On the ramp: the capsule's sphere touches the surface, so its feet stand
        // r / cos(a) - r above the surface's height under its centre.
        // Pawn 1 a hair inside pawn 0 to its north-west, running up the ramp and into the
        // wall at once, so it keeps pressing pawn 0 into the wall as both climb.
        (6, i) => {
            let (r, a) = (0.35f64, f64::from(RAMP_DEG).to_radians());
            let (x, z) = if i == 0 { (-10.0, 0.0) } else { (-10.2, 0.66) };
            let mut at = wp(x, z);
            at.0.y = ramp_height(x) + r / a.cos() - r + 0.01;
            (at, if i == 0 { face } else { (-0.9f32).atan2(0.436) })
        }
        (_, 0) => (wp(-10.0, 0.0), face),
        (1 | 3, _) => (wp(-10.49, 0.49), south_east),
        (c @ (4 | 5), _) => {
            // 0.69 m from pawn 0 (a hair inside it), turned to face it.
            let a = if c == 4 { 25f64 } else { 60f64 }.to_radians();
            let (x, z) = (-0.69 * a.sin(), 0.69 * a.cos());
            (wp(-10.0 + x, z), (x as f32).atan2(z as f32))
        }
        _ => (wp(-10.0, 0.69), 0.0),
    }
}

fn abuse_script(_: usize, t: u64) -> &'static [&'static str] {
    match t {
        0..200 => &["move_forward"],
        _ => &[],
    }
}

/// Case 6 without the speed gain is clean: the abuse case's finding is the gain, not the ramp.
#[test]
fn held_against_a_wall_on_the_steepest_walkable_slope_is_clean() {
    let _scenes = ABUSE_SCENES.lock().unwrap_or_else(|e| e.into_inner());
    ABUSE.store(6, std::sync::atomic::Ordering::SeqCst);
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        with_anticheat(Setup {
            server: abuse_server,
            client: abuse_client,
            place: Some(abuse_place),
            script_for: Some(abuse_script),
            ..Setup::pawn()
        }),
    );
    scene.connect_and_own();
    let watch = Watch::attach(&mut scene);
    for _ in 0..180 {
        scene.frame();
    }
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Review),
        0,
        "{}",
        watch.summary()
    );
}

/// ACHT-12's abuse cases: the credit for a push may now point along a wall, so a pawn held
/// against a wall by a colluding pawn and moved half again faster than its walk (a raw write
/// on top of its step, the way a server fault or a mod would) is still caught, whichever way
/// it runs: along the wall, back under the push, diagonally into the wall, and out of a corner,
/// with the pusher on an axis and off it; and (case 6) standing on the steepest walkable slope
/// rising into the wall, whose push enters the credit rule's final-check allowance.
#[test]
fn a_speed_gain_while_held_against_a_wall_is_still_caught() {
    let _scenes = ABUSE_SCENES.lock().unwrap_or_else(|e| e.into_inner());
    for case in 0..7 {
        ABUSE.store(case, std::sync::atomic::Ordering::SeqCst);
        let mut scene = Scene::with(
            2,
            CLEAN,
            false,
            with_anticheat(Setup {
                server: abuse_server,
                client: abuse_client,
                place: Some(abuse_place),
                script_for: Some(abuse_script),
                ..Setup::pawn()
            }),
        );
        scene.connect_and_own();
        let watch = Watch::attach(&mut scene);
        let (p, d) = (pawn(&scene, 0), abuse_dir());
        // Half the walk again, 2 m/s, on top of each step: 6 m/s against a 4.2 ceiling. Up
        // case 6's ramp the walk itself is slower and the gain along the surface is only
        // cos 49° of it across, so there it is two walks, 8 m/s (5.2 m/s across).
        let gain = if case == 6 { 2.0 } else { 0.5 };
        let extra = gain * MovementParams::default().walk_speed / 60.0;
        for _ in 0..180 {
            scene.frame();
            let mut w = scene.server_world.lock().unwrap();
            if let Some(mut n) = w.get::<NetPawn>(p).copied() {
                n.x += d.x * extra;
                n.y += d.y * extra;
                n.z += d.z * extra;
                w.insert(p, n).unwrap();
            }
            if let Some(mut t) = w.get::<WorldTransform>(p).copied() {
                t.position.0.x += f64::from(d.x * extra);
                t.position.0.y += f64::from(d.y * extra);
                t.position.0.z += f64::from(d.z * extra);
                w.insert(p, t).unwrap();
            }
        }
        let pushed = scene
            .server_world
            .lock()
            .unwrap()
            .get::<ServerMotion>(p)
            .map(|m| m.pushed);
        assert!(
            watch.count(ViolationKind::Movement, Severity::Review) > 0,
            "case {case}: the gain went unseen (pushed {pushed:?}): {}",
            watch.summary()
        );
    }
}

/// GAME-69: steps under still water are climbed further in a tick than a swimmer moves.
#[test]
fn swimming_up_steps_out_of_the_water_is_clean() {
    fn pool(world: &mut World) {
        let wp = |x, y, z| euc_math::WorldPos(euc_math::DVec3::new(x, y, z));
        let mut steps = euc_gameplay::harness::GreyboxBuilder::new();
        for i in 0..5 {
            let i = f64::from(i);
            steps = steps.block(wp(3.0 + i, 0.0, -2.0), wp(9.0, 0.4 * (i + 1.0), 14.0), 0);
        }
        steps.spawn(world);
        let e = world.spawn();
        world
            .insert(e, WorldTransform::at(wp(0.0, 0.0, 6.0)))
            .unwrap();
        let water = euc_physics::ShapeRef::cuboid(euc_math::Vec3::new(20.0, 2.0, 20.0));
        world
            .insert(e, euc_physics::Collider::sensor(water))
            .unwrap();
        let swim = euc_gameplay::MovementVolume {
            swim: true,
            ..Default::default()
        };
        world.insert(e, swim).unwrap();
    }
    fn server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
        arm_server(world, reg, pawns);
        pool(world);
    }
    fn client(world: &mut World) {
        arm_client(world);
        pool(world);
    }
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        with_anticheat(Setup {
            script: |_| &["move_forward"],
            server,
            client,
            ..Setup::pawn()
        }),
    );
    scene.connect_and_own();
    let watch = Watch::attach(&mut scene);
    let p = pawn(&scene, 0);
    let (mut swam, mut stamped) = (false, false);
    for _ in 0..400 {
        scene.frame();
        let w = scene.server_world.lock().unwrap();
        let m = w.get::<ServerMotion>(p).copied().unwrap();
        swam |= m.mode == mode_code(MovementMode::Swimming);
        stamped |= swam && m.discontinuity_tick.is_some();
    }
    let depth = {
        let w = scene.server_world.lock().unwrap();
        w.get::<CharacterMovement>(p).unwrap().water_depth
    };
    assert!(swam && stamped && depth < 1.17, "{swam} {stamped} {depth}");
    assert_eq!(
        watch.count(ViolationKind::Movement, Severity::Info),
        0,
        "{}",
        watch.summary()
    );
}

/// `arm_server` with every pawn meeting the others by `C` (`MovementParams::contact_other`, PHYS-37).
fn contacts_server<const C: u32>(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    contacts_lane(world);
    arm_server(world, reg, pawns);
    for &pawn in pawns {
        let params = MovementParams {
            contact_same: C,
            contact_other: C,
            ..world
                .get::<MovementParams>(pawn)
                .cloned()
                .unwrap_or_default()
        };
        world.insert(pawn, params).unwrap();
    }
}

fn contacts_client(world: &mut World) {
    contacts_lane(world);
    arm_client(world);
}

/// [`wall_lane`], and north of it a corner open to the south-west: walls with faces at x = 10 and z = 30.
fn contacts_lane(world: &mut World) {
    let wp = |x, y, z| euc_math::WorldPos(euc_math::DVec3::new(x, y, z));
    wall_lane(world);
    euc_gameplay::harness::GreyboxBuilder::new()
        .block(wp(-14.0, -1.0, 19.0), wp(-3.0, 0.0, 31.0), 0)
        .block(wp(-5.0, 0.0, 19.0), wp(-4.0, 2.5, 30.0), 0)
        .block(wp(-14.0, 0.0, 30.0), wp(-4.0, 2.5, 31.0), 0)
        .spawn(world);
}

/// 16 pawns in a grid south-west of the corner, all facing it.
fn crowd_place(i: usize) -> (euc_math::WorldPos, f32) {
    let (a, b) = ((i % 4) as f64, (i / 4) as f64);
    let at = euc_math::DVec3::new(-6.0 - 0.85 * a, 0.0, 29.0 - 0.85 * b);
    let north_east = euc_gameplay::harness::FACE_PLUS_X - std::f32::consts::FRAC_PI_4;
    (euc_math::WorldPos(at), north_east)
}

fn crowd_script(_: usize, t: u64) -> &'static [&'static str] {
    match t {
        0..180 => &["move_forward"],
        _ => &[],
    }
}

fn since(now: euc_math::DVec3, before: euc_math::DVec3) -> f64 {
    let d = [now.x - before.x, now.y - before.y, now.z - before.z];
    d.iter().map(|c| c * c).sum::<f64>().sqrt()
}

/// The movement reviews of `n` pawns that meet by `C`, and the most the server credited one with being pushed in a
/// tick. `gain` adds that share of a walk to pawn 0 each tick, by a raw write.
fn contacts_run<const C: u32>(
    n: usize,
    place: fn(usize) -> (euc_math::WorldPos, f32),
    script: fn(usize, u64) -> &'static [&'static str],
    gain: f32,
) -> (usize, f64, String) {
    let mut scene = Scene::with(
        n,
        CLEAN,
        false,
        with_anticheat(Setup {
            server: contacts_server::<C>,
            client: contacts_client,
            place: Some(place),
            script_for: Some(script),
            ..Setup::pawn()
        }),
    );
    scene.connect_and_own();
    let watch = Watch::attach(&mut scene);
    let extra = gain * MovementParams::default().walk_speed / 60.0;
    let mut pushed = 0.0f64;
    // The record's `pushed` is a running total.
    let mut before = vec![None; n];
    // The crowd is pressed together within a second; the others meet within two.
    for _ in 0..if n > 6 { 75 } else { 150 } {
        scene.frame();
        let mut w = scene.server_world.lock().unwrap();
        for (k, before) in before.iter_mut().enumerate() {
            if let Some(m) = w.get::<ServerMotion>(pawn(&scene, k)) {
                if let Some((tick, total)) = *before
                    && m.tick > tick
                {
                    let ticks = (m.tick - tick) as f64;
                    pushed = pushed.max(since(m.pushed, total) / ticks);
                }
                *before = Some((m.tick, m.pushed));
            }
        }
        if extra > 0.0
            && let Some(mut net) = w.get::<NetPawn>(pawn(&scene, 0)).copied()
        {
            net.x += extra;
            w.insert(pawn(&scene, 0), net).unwrap();
        }
    }
    let reviews = watch.count(ViolationKind::Movement, Severity::Review);
    (reviews, pushed, watch.summary())
}

/// PHYS-37: pawns that are soft to each other, or walk through each other, raise no movement review where solid ones
/// raise none: meeting head-on and at an angle, along a wall, and 16 pressed into a corner. What a soft pawn is
/// credited with is within the 1.5 m/s the server pushes it.
#[test]
fn soft_and_pass_through_pawns_are_clean() {
    fn each<const C: u32>(most: f64) {
        for (name, n, place, script) in [
            (
                "push",
                6,
                push_place as fn(usize) -> _,
                push_script as fn(usize, u64) -> _,
            ),
            ("wall", 4, wall_place, wall_script),
            ("crowd", 16, crowd_place, crowd_script),
        ] {
            let (reviews, pushed, summary) = contacts_run::<C>(n, place, script, 0.0);
            assert_eq!(reviews, 0, "{name}, contacts {C}: {summary}");
            assert!(pushed <= most, "{name}, contacts {C}: {pushed} m");
            if most > 0.0 {
                assert!(
                    pushed > 1e-3,
                    "{name}, contacts {C}: no push seen, {pushed} m"
                );
            }
        }
    }
    each::<1>(1.5 / 60.0 + 1e-5);
    each::<2>(0.0);
}

/// PHYS-37: a soft push explains no more than itself: half a walk on top is caught, along a wall and among soft pawns.
#[test]
fn speed_among_soft_pawns_is_still_caught() {
    let (reviews, _, summary) = contacts_run::<1>(4, wall_place, wall_script, 0.5);
    assert!(reviews > 0, "{summary}");
}
