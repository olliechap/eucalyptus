//! NETC-25 PR 2: late claims, verdict only, on a networked session.
//!
//! - **Delay equivalence (L12).** On the hit-registration scene (a shooter firing at a
//!   strafing, turning target 8 m away), the shooter's uplink is held back by `k` ticks in short
//!   windows, for every `k` from 1 to `h`, so its frames there run synthesised and their claims
//!   arrive late. Each late verdict is compared with the verdict the same claim gets on time: the
//!   same run again (it is deterministic) with that claim put into the server's inputs on the
//!   shot's own tick. Verdict, trace, rewind, claim and weapon are equal; the damage the target
//!   takes is identical in the two runs, and to the held-back run with late claims switched off.
//! - **Late on purpose (L11).** A client predicting fire at twice the weapon's rate sends claims
//!   for shots the server never fires. Held back in half of its frames, so those claims arrive
//!   late, it gets an ACHT-01 unmatched share no lower than the same client on time: a late
//!   claim that matches nothing counts as one on time does.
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

/// The share of claims that matched no shot the server fired (ACHT-01's signal).
fn unmatched_share(v: &VerdictCounts) -> f64 {
    v.unmatched as f64 / (v.claims() + v.unmatched).max(1) as f64
}

fn cheat_run(held: fn(u64) -> bool, k: u64) -> Ran {
    let scene = Scene::with_conditioners(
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
    drive(scene, 900, k, held)
}

#[test]
fn withholding_the_frames_with_extra_claims_gains_nothing_against_acht_01() {
    let on_time = cheat_run(|_| false, 0);
    // Half its frames held back by 6 ticks, in runs of 4: those claims all arrive late.
    let withheld = cheat_run(|f| f % 8 < 4, 6);
    let (a, b) = (on_time.counts.0, withheld.counts.0);
    let late = withheld.counts.1;
    println!("on time {a:?}\nwithheld {b:?}\nlate {late:?}");
    assert!(a.unmatched > 0, "{a:?}");
    assert!(late.unmatched > 0, "no late claim was unmatched: {late:?}");
    let (sa, sb) = (unmatched_share(&a), unmatched_share(&b));
    assert!(
        sb >= sa * 0.95,
        "withheld share {sb:.3} below on time {sa:.3}"
    );
    // No late verdict improved agreement: every agreeing one is in `late.agreed` only.
    assert!(late.agreed <= late.matched);
}
