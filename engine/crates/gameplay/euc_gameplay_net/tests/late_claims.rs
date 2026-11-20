//! NETC-25 PR 2: late claims, verdict only, on a networked session.
//!
//! - **Delay equivalence (L12).** On the hit-registration scene (a shooter firing at a
//!   strafing, turning target 8 m away), the shooter's uplink is held back by `k` ticks in short
//!   windows, for every `k` from 1 to `h`, so its frames there run synthesised and their claims
//!   arrive late. Each late verdict is compared with the verdict the same claim gets on time: the
//!   same run again (it is deterministic) with that claim put into the server's inputs on the
//!   shot's own tick. Verdict, trace, rewind, claim and weapon are equal; the damage the target
//!   takes is identical in the two runs, and to the held-back run with late claims switched off.
//! - **Cheats (L11, the #509 review's Q2).** Every claim's class is counted by a model of the
//!   amended Resolution over what the server took and fired, independent of the book, and the
//!   compensator's classes and ACHT-01's `unmatched` must equal it exactly: a client predicting
//!   fire at twice the weapon's rate with half its frames held back, a targeted cheat whose late
//!   frames name its own unclaimed and claimed shots, and a resync inside the window.
//! - **0% loss (L11).** With nothing late, nothing is queued, matched or counted, and every
//!   verdict and damage event is the same as with late claims switched off.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{
    AttributeSet, AttributeSetDef, CombatPlugin, DamageTaker, Damaged, TagRegistry, TagTable,
};
use euc_gameplay_net::hitreg::setup as hitreg_setup;
use euc_gameplay_net::make_networked_weapon;
use euc_gameplay_weapons::{
    ActiveWeapon, Weapon, WeaponDef, WeaponFired, WeaponLibrary, WeaponsPlugin,
};
use euc_kernel::FramePhase;
use euc_netcode::{
    FrameClaims, HitResolved, LagCompensator, LateClaimCounts, ServerInputs, ShotClaim,
    VerdictCounts, NETCODE_TICK_ORDER,
};
use euc_replication::ReplicationRegistry;
use euc_transport::{ConnectionId, JitterModel, LinkModel, LossModel, NetConditioner};

/// One-way latency of the clean link, in ms.
const BASE_MS: f32 = 30.0;
/// The late-claim window at 60 Hz and `netcode.max_rewind_ms` 250.
const H: u64 = 16;

fn clean(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: BASE_MS,
            jitter: JitterModel::None,
            loss: LossModel::Random { p: 0.0 },
            ..LinkModel::default()
        },
        seed,
    )
}

/// Client 0's uplink held back by `k` ticks while `held(frame)`: its frames sent then arrive
/// late, with their claims.
fn hold_back(scene: &Scene, held: bool, k: u64) {
    let mut c = clean(11);
    if held {
        c.upstream.latency_ms = BASE_MS + k as f32 * 1000.0 / 60.0;
    }
    scene.clients[0]
        ._endpoint
        .lock()
        .unwrap()
        .set_conditioner(&c);
}

/// A claim put into the server's inputs on time: the connection, the server tick, the claim.
type Injection = (ConnectionId, u64, ShotClaim);

/// What one run gave: each verdict with the server tick it was sent on, the damage events in
/// order, and client 0's counts.
struct Ran {
    verdicts: Vec<(u64, HitResolved)>,
    /// The server tick each shot was fired on, by weapon (its bits) and shot number.
    fired: BTreeMap<(u64, u32), u64>,
    damage: Vec<String>,
    counts: (VerdictCounts, LateClaimCounts),
}

impl Ran {
    fn late(&self) -> impl Iterator<Item = &(u64, HitResolved)> {
        self.verdicts.iter().filter(|(_, v)| v.late_by_ticks > 0)
    }
}

/// After the take and before the world schedule: puts `inject` into the server's inputs on
/// their ticks, and with `off` sets the late-claim window to 0, which switches late claims off.
fn hook(scene: &mut Scene, inject: Vec<Injection>, off: bool) {
    let world = Arc::clone(&scene.server_world);
    let mut by_tick: BTreeMap<u64, Vec<(ConnectionId, ShotClaim)>> = BTreeMap::new();
    for (conn, tick, claim) in inject {
        by_tick.entry(tick).or_default().push((conn, claim));
    }
    scene.server.frame_loop_mut().add_phase_callback(
        FramePhase::Tick,
        NETCODE_TICK_ORDER + 1,
        "test.late_claims",
        move |_| {
            let mut w = world.lock().unwrap();
            let Some(inputs) = w.resource_mut::<ServerInputs>() else {
                return;
            };
            if off {
                inputs.late_claim_ticks = 0;
            }
            for &(conn, claim) in by_tick.get(&inputs.tick).map_or(&[][..], Vec::as_slice) {
                inputs
                    .claims
                    .entry(conn)
                    .or_insert_with(FrameClaims::default)
                    .push(claim);
            }
        },
    );
}

/// Runs `scene` for `frames`, client 0 held back by `k` ticks (none for 0) where `held` says.
fn drive(mut scene: Scene, frames: u64, k: u64, held: impl Fn(u64) -> bool) -> Ran {
    scene.connect_and_own();
    let mut verdicts = Vec::new();
    let mut fired = BTreeMap::new();
    let mut damage = Vec::new();
    for frame in 0..frames {
        if k > 0 {
            hold_back(&scene, held(frame), k);
        }
        scene.frame();
        let w = scene.server_world.lock().unwrap();
        let tick = w.resource::<ServerInputs>().map_or(0, |i| i.tick);
        verdicts.extend(
            w.read_events::<HitResolved>()
                .into_iter()
                .map(|v| (tick, v)),
        );
        for f in w.read_events::<WeaponFired>() {
            fired
                .entry((f.weapon.to_bits(), f.shot_seq))
                .or_insert(tick);
        }
        damage.extend(w.read_events::<Damaged>().iter().map(|d| format!("{d:?}")));
    }
    let conn = scene.conn(0).unwrap();
    let w = scene.server_world.lock().unwrap();
    let stats = w
        .resource::<LagCompensator>()
        .unwrap()
        .connection_stats(conn)
        .unwrap();
    Ran {
        verdicts,
        fired,
        damage,
        counts: (stats.verdicts, stats.late_claims),
    }
}

/// Every 40th frame from 200, three frames held back.
fn windows(frame: u64) -> bool {
    frame >= 200 && (frame - 200) % 40 < 3
}

/// The hit-registration server, with a target that takes damage, so a damage event a late
/// claim caused would show.
fn arm_and_wound(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    euc_gameplay_net::hitreg::arm_server(world, reg, pawns);
    let set = AttributeSetDef::from_ron(HEALTH).unwrap();
    world.insert(pawns[1], AttributeSet::new(&set)).unwrap();
    world.insert(pawns[1], DamageTaker::default()).unwrap();
}

const HEALTH: &str = r#"(name: "target", attributes: [
    (name: "health", default: 1000000.0, min: Some(0.0), max: Some(1000000.0))])"#;

fn hitreg_run(k: u64, inject: Vec<Injection>, off: bool) -> Ran {
    let setup = Setup {
        server: arm_and_wound,
        ..hitreg_setup()
    };
    let mut scene = Scene::with_conditioners(2, |i| clean(11 + i as u64), false, setup);
    hook(&mut scene, inject, off);
    drive(scene, SCRIPT + 60, k, windows)
}

/// One hold of `k` ticks: its late verdicts against their on-time twins, and with `off` the same
/// hold with late claims switched off. Returns the delays seen, and whether the hold went past
/// the window (claims counted, none judged).
fn check_delay(k: u64, off: bool) -> (BTreeSet<u32>, bool) {
    let late = hitreg_run(k, Vec::new(), false);
    let rows: Vec<(u64, HitResolved)> = late.late().copied().collect();
    let mut beyond = false;
    if rows.is_empty() && k > H {
        // Past the window: the held claims are counted, not judged.
        let l = late.counts.1;
        assert!(l.expired + l.unmatched + l.duplicate > 0, "k = {k}: {l:?}");
        beyond = true;
    }
    if (4..=H).contains(&k) {
        assert!(!rows.is_empty(), "k = {k}: no late verdict");
    }
    // The same claims, on time on each shot's own tick.
    let shot_tick = |v: &HitResolved| -> u64 {
        *late
            .fired
            .get(&(v.weapon.to_bits(), v.shot_seq))
            .unwrap_or_else(|| panic!("k = {k}: no shot for {v:?}"))
    };
    let inject: Vec<Injection> = rows
        .iter()
        .map(|(_, v)| (v.shooter, shot_tick(v), v.claim))
        .collect();
    let on_time = hitreg_run(k, inject, false);
    assert!(
        !late.damage.is_empty(),
        "k = {k}: the target took no damage"
    );
    assert_eq!(
        late.damage, on_time.damage,
        "k = {k}: damage moved with the claim"
    );
    if off {
        let off = hitreg_run(k, Vec::new(), true);
        assert_eq!(
            late.damage, off.damage,
            "k = {k}: damage moved with late claims"
        );
        assert!(off.late().next().is_none(), "k = {k}: late claims were off");
    }
    let mut delays = BTreeSet::new();
    for (tick, v) in &rows {
        delays.insert(v.late_by_ticks);
        assert!(
            (1..=H).contains(&u64::from(v.late_by_ticks)),
            "k = {k}: {v:?}"
        );
        let shot = shot_tick(v);
        assert!(shot <= *tick, "k = {k}: {v:?}");
        let twin = on_time
            .verdicts
            .iter()
            .find(|(t, o)| *t == shot && o.shot_seq == v.shot_seq && o.shooter == v.shooter)
            .map(|(_, o)| o)
            .unwrap_or_else(|| panic!("k = {k}: no on-time verdict for {v:?}"));
        assert_eq!(twin.late_by_ticks, 0);
        assert_eq!(
            (v.verdict, v.trace, v.rewind_ms, v.claim, v.weapon),
            (
                twin.verdict,
                twin.trace,
                twin.rewind_ms,
                twin.claim,
                twin.weapon
            ),
            "k = {k}, shot {}",
            v.shot_seq
        );
    }
    (delays, beyond)
}

#[test]
fn a_late_verdict_equals_the_same_claim_on_time_at_every_delay() {
    // The input buffer's lead absorbs the first few ticks of hold: a claim held back k ticks
    // is judged about k - 3 ticks late, so k runs past h until no claim is in the window. The
    // holds run four at a time; the run with late claims off is checked at every fourth hold
    // and past the window.
    let ks: Vec<u64> = (1..=H + 4).collect();
    let results: Vec<(BTreeSet<u32>, bool)> = std::thread::scope(|s| {
        let lanes: Vec<_> = (0..4)
            .map(|lane| {
                let ks = &ks;
                s.spawn(move || {
                    ks.iter()
                        .skip(lane)
                        .step_by(4)
                        .map(|&k| check_delay(k, k % 4 == 0 || k > H))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        lanes.into_iter().flat_map(|l| l.join().unwrap()).collect()
    });
    let delays: BTreeSet<u32> = results
        .iter()
        .flat_map(|(d, _)| d.iter().copied())
        .collect();
    println!("late verdicts at delays {delays:?}");
    assert!(results.iter().any(|r| r.1), "no hold went past the window");
    assert!(
        delays.contains(&(H as u32)),
        "late verdicts at delays {delays:?}"
    );
    assert!(
        delays.len() as u64 >= H - 2,
        "late verdicts at delays {delays:?}"
    );
}

#[test]
fn at_zero_loss_late_claims_change_nothing() {
    let on = hitreg_run(0, Vec::new(), false);
    let off = hitreg_run(0, Vec::new(), true);
    assert_eq!(on.counts.1, LateClaimCounts::default());
    assert_eq!(on.counts.0, off.counts.0);
    assert_eq!(on.damage, off.damage);
    let strip = |r: &Ran| -> Vec<String> { r.verdicts.iter().map(|v| format!("{v:?}")).collect() };
    assert_eq!(strip(&on), strip(&off));
}

// ---------- late on purpose ----------

const AUTO: &str = r#"(
    name: "lc_auto",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 200,
    reload_secs: 0.5,
)"#;

/// The automatic at twice the rate: a client's tampered copy.
const AUTO_FAST: &str = r#"(
    name: "lc_auto",
    fire_mode: Auto,
    rpm: 1200.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 200,
    reload_secs: 0.5,
)"#;

fn arsenal(world: &mut World, def: &str) -> euc_gameplay_weapons::WeaponId {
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
        .unwrap()
}

fn arm_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    let id = arsenal(world, AUTO);
    let class = reg.class("weapon").unwrap();
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    for (p, &pawn) in pawns.iter().enumerate() {
        let weapon = world.spawn();
        let seed = 0x1C25_0000 + p as u64;
        world
            .insert(weapon, Weapon::new(id, pawn, &library).with_seed(seed))
            .unwrap();
        world.insert(pawn, ActiveWeapon(weapon)).unwrap();
        make_networked_weapon(world, weapon, pawn, 0, class).unwrap();
    }
}

fn arm_client_fast(world: &mut World) {
    arsenal(world, AUTO_FAST);
}

fn spray(t: u64) -> &'static [&'static str] {
    match t % 100 {
        0..60 => &["fire"],
        _ => &[],
    }
}

/// What the server's inputs and events showed on one tick, for client 0, recorded outside the
/// code under test: whether the frame was taken real, the buffer's resync count, the on-time
/// claims' shot bytes, and the late claims handed over (their tick, shot bytes and `repeat`).
#[derive(Debug, Default)]
struct TickIn {
    tick: u64,
    real: bool,
    resyncs: u64,
    ontime: usize,
    late: Vec<(u64, Vec<u8>, bool)>,
}

/// The run as seen from outside the book: each tick's inputs, the shots the server fired by
/// tick (`WeaponFired`), and the shots an on-time claim got a verdict for (`HitResolved` with
/// `late_by_ticks` 0).
#[derive(Debug, Default)]
struct Obs {
    ticks: Vec<TickIn>,
    fired: BTreeMap<u64, Vec<u32>>,
    ontime_verdicts: BTreeSet<u32>,
    /// The tick the test bumped the resync count on, if it did.
    resynced: Option<u64>,
}

/// A cheat's forged late frames for the tick: (the frame's tick, its claims' shot bytes), handed
/// to the server as the buffer hands a late frame's claims over.
type Forge = fn(u64, &Obs) -> Vec<(u64, Vec<u8>)>;

/// The amended Resolution's classes, counted independently (Q2): a model of the rules over the
/// recorded inputs and events, with no use of the book or the compensator's counters.
#[derive(Debug, Default, PartialEq, Eq)]
struct Expected {
    matched: u64,
    expired: u64,
    late_unmatched: u64,
    duplicate: u64,
    ontime_unmatched: u64,
    /// Late claims whose on-time twin would be unmatched (no shot with that byte fired on their
    /// own tick), and of those, how many the model counts `unmatched`, matched under the
    /// run-start rule (a shot fired after `T`, up to the first real tick), and `expired`.
    forged: u64,
    forged_unmatched: u64,
    forged_matched: u64,
    forged_expired: u64,
    /// Queued claims a clear classified.
    cleared: u64,
}

fn expect(obs: &Obs, h: u64) -> Expected {
    #[derive(Clone, Copy)]
    struct Shot {
        tick: u64,
        byte: u8,
        claimed: bool,
        record_run: Option<u64>,
        expired: bool,
    }
    #[derive(Clone, Copy)]
    struct Rec {
        tick: u64,
        run_start: u64,
        seq: u32,
    }
    let mut e = Expected::default();
    let mut shots: Vec<Shot> = Vec::new();
    let mut recs: Vec<Rec> = Vec::new();
    // Queued: (tick, byte, forged).
    let mut queue: Vec<(u64, u8, bool)> = Vec::new();
    let mut run: Option<u64> = None;
    let mut resyncs: Option<u64> = None;
    let forged_at = |t: u64, b: u8| {
        !obs.fired
            .get(&t)
            .is_some_and(|v| v.iter().any(|&s| s as u8 == b))
    };
    fn classify(shots: &mut [Shot], t: u64, b: u8, h: u64) -> bool {
        let found = shots
            .iter_mut()
            .filter(|s| {
                s.byte == b
                    && !s.claimed
                    && !s.expired
                    && s.record_run.is_some_and(|r| r <= t)
                    && t <= s.tick
                    && s.tick <= t + h
            })
            .min_by_key(|s| s.tick);
        match found {
            Some(s) => {
                s.expired = true;
                true
            }
            None => false,
        }
    }
    let count = |e: &mut Expected, expired: bool, forged: bool| {
        if expired {
            e.expired += 1;
        } else {
            e.late_unmatched += 1;
        }
        if forged {
            if expired {
                e.forged_expired += 1;
            } else {
                e.forged_unmatched += 1;
            }
        }
    };
    let candidate = |recs: &[Rec], from: usize, t: u64, b: u8| {
        recs.iter()
            .enumerate()
            .skip(from)
            .filter(|(_, r)| r.seq as u8 == b && r.run_start <= t && t <= r.tick && r.tick <= t + h)
            .min_by_key(|(i, r)| (r.tick, *i))
            .map(|(i, _)| i)
    };
    for ti in &obs.ticks {
        let t = ti.tick;
        // A resync clears the book: its queue is classified first.
        if resyncs.is_some_and(|r| r != ti.resyncs) {
            for (qt, b, forged) in queue.drain(..) {
                let x = classify(&mut shots, qt, b, h);
                count(&mut e, x, forged);
                e.cleared += 1;
            }
            shots.clear();
            recs.clear();
            run = None;
        }
        resyncs = Some(ti.resyncs);
        let eligible = if ti.real { run } else { Some(run.unwrap_or(t)) };
        let from = recs.len();
        for &seq in obs.fired.get(&t).map_or(&[][..], Vec::as_slice) {
            let claimed = obs.ontime_verdicts.contains(&seq);
            let record_run = eligible.filter(|_| !claimed);
            shots.push(Shot {
                tick: t,
                byte: seq as u8,
                claimed,
                record_run,
                expired: false,
            });
            if let Some(run_start) = record_run {
                recs.push(Rec {
                    tick: t,
                    run_start,
                    seq,
                });
            }
        }
        let matched = |shots: &mut Vec<Shot>, r: Rec| {
            if let Some(s) = shots
                .iter_mut()
                .find(|s| s.tick == r.tick && s.byte == r.seq as u8)
            {
                s.claimed = true;
            }
        };
        let mut i = 0;
        while i < queue.len() {
            let (qt, b, forged) = queue[i];
            if let Some(r) = candidate(&recs, from, qt, b) {
                let r = recs.remove(r);
                matched(&mut shots, r);
                queue.remove(i);
                e.matched += 1;
                if forged {
                    e.forged_matched += 1;
                }
            } else {
                i += 1;
            }
        }
        e.ontime_unmatched += ti.ontime as u64;
        for (lt, bytes, repeat) in &ti.late {
            for &b in bytes {
                let forged = forged_at(*lt, b);
                if forged {
                    e.forged += 1;
                }
                if *repeat {
                    e.duplicate += 1;
                } else if t > lt + h {
                    let x = classify(&mut shots, *lt, b, h);
                    count(&mut e, x, forged);
                } else if let Some(r) = candidate(&recs, 0, *lt, b) {
                    let r = recs.remove(r);
                    matched(&mut shots, r);
                    e.matched += 1;
                    if forged {
                        e.forged_matched += 1;
                    }
                } else {
                    queue.push((*lt, b, forged));
                }
            }
        }
        let mut i = 0;
        while i < queue.len() {
            let (qt, b, forged) = queue[i];
            if t >= qt + h {
                queue.remove(i);
                let x = classify(&mut shots, qt, b, h);
                count(&mut e, x, forged);
            } else {
                i += 1;
            }
        }
        recs.retain(|r| t < r.tick + h);
        run = eligible.filter(|_| !ti.real);
    }
    // On time, a claim with no verdict is unmatched.
    let ontime_verdicts = obs.ontime_verdicts.len() as u64;
    e.ontime_unmatched = e.ontime_unmatched.saturating_sub(ontime_verdicts);
    e
}

/// The cheat's run: client 0 fires at twice its weapon's rate, so most of its claims name shots
/// the server never fires; its uplink is held back by `k` ticks where `held(frame)`; `forge`
/// adds forged late frames; `resync_at` bumps the buffer's resync count on that server tick.
fn cheat_run(
    held: fn(u64) -> bool,
    k: u64,
    forge: Option<Forge>,
    resync_at: Option<u64>,
) -> (Ran, Obs) {
    let mut scene = Scene::with_conditioners(
        1,
        |_| clean(11),
        false,
        Setup {
            script: spray,
            server: arm_server,
            client: arm_client_fast,
            ..Setup::pawn()
        },
    );
    let obs = Arc::new(std::sync::Mutex::new(Obs::default()));
    let world = Arc::clone(&scene.server_world);
    let seen = Arc::clone(&obs);
    // Observed and forged from the first frame after the client owns its pawn.
    let on = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let on_hook = Arc::clone(&on);
    scene.server.frame_loop_mut().add_phase_callback(
        FramePhase::Tick,
        NETCODE_TICK_ORDER + 2,
        "test.late_claims.observe",
        move |_| {
            if !on_hook.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let mut w = world.lock().unwrap();
            let Some(inputs) = w.resource_mut::<ServerInputs>() else {
                return;
            };
            let tick = inputs.tick;
            let Some((&conn, timing)) = inputs.timing.iter().next() else {
                return;
            };
            let real = timing.real && timing.tick == tick;
            let mut o = seen.lock().unwrap();
            if let Some(forge) = forge {
                for (at, bytes) in forge(tick, &o) {
                    let mut claims = FrameClaims::default();
                    for b in bytes {
                        claims.push(ShotClaim {
                            slot: 0,
                            shot: b,
                            target: None,
                            zone: 0,
                            origin_cm: [0, 0, 150],
                        });
                    }
                    inputs
                        .late_claims
                        .entry(conn)
                        .or_default()
                        .push(euc_netcode::LateClaims {
                            tick: at,
                            claims,
                            repeat: false,
                        });
                }
            }
            // The first tick from `resync_at` on that follows a tick with late claims handed
            // over, so some are queued when it comes.
            let after_late = o.ticks.last().is_some_and(|t| !t.late.is_empty());
            if o.resynced.is_none()
                && resync_at.is_some_and(|r| tick >= r)
                && after_late
                && let Some(st) = inputs.stats.get_mut(&conn)
            {
                st.resync_reports += 1;
                o.resynced = Some(tick);
            }
            let resyncs = inputs.stats.get(&conn).map_or(0, |s| s.resync_reports);
            let ontime = inputs.claims.get(&conn).map_or(0, |c| c.as_slice().len());
            let late = inputs
                .late_claims
                .get(&conn)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .map(|l| {
                    (
                        l.tick,
                        l.claims.as_slice().iter().map(|c| c.shot).collect(),
                        l.repeat,
                    )
                })
                .collect();
            o.ticks.push(TickIn {
                tick,
                real,
                resyncs,
                ontime,
                late,
            });
        },
    );
    scene.connect_and_own();
    on.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut fired = BTreeMap::new();
    let mut verdicts = Vec::new();
    for frame in 0..900 {
        if k > 0 {
            hold_back(&scene, held(frame), k);
        }
        scene.frame();
        let w = scene.server_world.lock().unwrap();
        let tick = w.resource::<ServerInputs>().map_or(0, |i| i.tick);
        let mut o = obs.lock().unwrap();
        for f in w.read_events::<WeaponFired>() {
            fired
                .entry((f.weapon.to_bits(), f.shot_seq))
                .or_insert(tick);
            o.fired.entry(tick).or_default().push(f.shot_seq);
        }
        for v in w.read_events::<HitResolved>() {
            if v.late_by_ticks == 0 {
                o.ontime_verdicts.insert(v.shot_seq);
            }
            verdicts.push((tick, v));
        }
    }
    let conn = scene.conn(0).unwrap();
    let w = scene.server_world.lock().unwrap();
    let stats = w
        .resource::<LagCompensator>()
        .unwrap()
        .connection_stats(conn)
        .unwrap();
    let ran = Ran {
        verdicts,
        fired,
        damage: Vec::new(),
        counts: (stats.verdicts, stats.late_claims),
    };
    drop(w);
    let obs = std::mem::take(&mut *obs.lock().unwrap());
    (ran, obs)
}

/// The compensator's counts equal the independent model's, class by class.
fn assert_counts_as_modelled(name: &str, ran: &Ran, e: &Expected) {
    let (v, l) = ran.counts;
    println!("{name}: model {e:?}\n  verdicts {v:?}\n  late {l:?}");
    assert_eq!(
        (l.matched, l.expired, l.unmatched, l.duplicate),
        (e.matched, e.expired, e.late_unmatched, e.duplicate),
        "{name}: late classes"
    );
    assert_eq!(
        v.unmatched,
        e.ontime_unmatched + e.late_unmatched,
        "{name}: ACHT-01's unmatched"
    );
}

#[test]
fn withholding_the_frames_with_extra_claims_gains_nothing_against_acht_01() {
    let (on_time, obs_on) = cheat_run(|_| false, 0, None, None);
    // Half its frames held back by 6 ticks, in runs of 4: those claims all arrive late.
    let (withheld, obs_w) = cheat_run(|f| f % 8 < 4, 6, None, None);
    let (eo, ew) = (expect(&obs_on, H), expect(&obs_w, H));
    assert_counts_as_modelled("on time", &on_time, &eo);
    assert_counts_as_modelled("withheld", &withheld, &ew);
    assert!(eo.ontime_unmatched > 0, "{eo:?}");
    assert!(ew.forged > 0, "no forged claim arrived late: {ew:?}");
    // Every forged late claim is unmatched, or matched under the run-start rule (judged, never
    // neutral by a class of its own); none is `expired` or `duplicate`.
    assert_eq!(ew.forged, ew.forged_unmatched + ew.forged_matched, "{ew:?}");
    assert_eq!(ew.forged_expired, 0, "{ew:?}");
    // No late verdict improved agreement: every agreeing one is in `late.agreed` only.
    let late = withheld.counts.1;
    assert!(late.agreed <= late.matched);
}

/// Forged late frames past the window naming the client's own unclaimed shots, four times each,
/// and frames inside the window naming shots already claimed on time.
fn targeted(tick: u64, obs: &Obs) -> Vec<(u64, Vec<u8>)> {
    let mut out = Vec::new();
    // A synthesised tick h + 2 back, and an unclaimed shot fired from it to h after: one claim
    // for it would be `expired`; four, sent past the window.
    let back = tick.saturating_sub(H + 2);
    let synth = obs.ticks.iter().any(|t| t.tick == back && !t.real);
    if synth {
        let unclaimed = (back..=back + H)
            .flat_map(|t| obs.fired.get(&t).into_iter().flatten())
            .find(|s| !obs.ontime_verdicts.contains(s));
        if let Some(&s) = unclaimed {
            out.push((back, vec![s as u8; 4]));
        }
    }
    // A synthesised tick 3 back: claims naming every shot claimed on time within h of it.
    let near = tick.saturating_sub(3);
    if obs.ticks.iter().any(|t| t.tick == near && !t.real) {
        let claimed: Vec<u8> = (near.saturating_sub(H)..=near + H)
            .flat_map(|t| obs.fired.get(&t).into_iter().flatten())
            .filter(|s| obs.ontime_verdicts.contains(s))
            .map(|&s| s as u8)
            .take(4)
            .collect();
        if !claimed.is_empty() {
            out.push((near, claimed));
        }
    }
    out
}

#[test]
fn a_cheat_naming_its_own_shots_in_late_frames_gains_nothing() {
    let (ran, obs) = cheat_run(|f| f % 8 < 4, 6, Some(targeted), None);
    let e = expect(&obs, H);
    assert_counts_as_modelled("targeted", &ran, &e);
    let l = ran.counts.1;
    // Each unclaimed shot takes one `expired` at most; nothing is `duplicate`.
    assert!(e.expired > 0 && e.late_unmatched > 3 * e.expired, "{e:?}");
    assert_eq!(l.duplicate, 0, "{l:?}");
}

/// Forged claims for a synthesised tick, inside the window, naming no shot.
fn forged_inside(tick: u64, obs: &Obs) -> Vec<(u64, Vec<u8>)> {
    let at = tick.saturating_sub(2);
    if obs.ticks.iter().any(|t| t.tick == at && !t.real) && tick.is_multiple_of(7) {
        vec![(at, vec![0xEE, 0xEF])]
    } else {
        Vec::new()
    }
}

#[test]
fn a_resync_inside_the_window_counts_the_queued_claims() {
    // Forged claims queue, then the buffer counts a resync: the book is cleared, and every
    // queued claim is counted, unmatched, before it goes.
    let resync = 230;
    let (ran, obs) = cheat_run(|f| f % 8 < 4, 6, Some(forged_inside), Some(resync));
    let e = expect(&obs, H);
    assert!(obs.resynced.is_some(), "the resync was not made");
    assert_counts_as_modelled("resync", &ran, &e);
    let changed = obs
        .ticks
        .windows(2)
        .filter(|w| w[0].resyncs != w[1].resyncs)
        .count();
    assert!(changed >= 1, "no resync was seen");
    assert!(e.cleared > 0, "no claim was queued at the resync: {e:?}");
}
