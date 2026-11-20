//! NETC-44 (plan ruling H1 to H7): claims around corrections, on a networked session.
//!
//! - **A snap re-sends no claimed shot.** A snap to an older weapon state replays the shot
//!   counter, so the next first-time ticks fire shot numbers the server already fired. The
//!   client's watermark, the server's counter at the newest of the weapon's states, stops their
//!   claims; a stale snap (a burst of old states after newer ones) cannot lower it.
//! - **A corrected misprediction still claims.** A shot the client fired too early is fired again
//!   by the server later, on a tick the client then predicts for the first time: its claim is
//!   made and matched.
//! - **A shot first fired in re-simulation gets no claim.** The server already fired and traced
//!   it and the player never saw it: the ledger flags it, the server counts it unclaimed, and
//!   nothing counts unmatched.
//!
//! Deterministic: conditioner seeds and scripted server-side changes, no sleeps, no wall clock.

mod common;

use std::collections::BTreeMap;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay_net::hitreg::setup as hitreg_setup;
use euc_gameplay_net::{KeyState, LedgerRecord, NetWeapon, NetWeaponOf, PredictedEffects};
use euc_gameplay_weapons::WeaponFired;
use euc_netcode::{HitResolved, LagCompensator, SentInput, VerdictCounts};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

/// One-way latency of the clean link, in ms.
const BASE_MS: f32 = 30.0;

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

/// Client 0's downlink holding back what it sends now by about `ms` or more, past the
/// datagrams after it (`None`: clean again).
fn downlink(scene: &Scene, ms: Option<f32>) {
    let mut c = clean(11);
    if let Some(ms) = ms {
        c.downstream.latency_ms = ms;
        c.downstream.reorder_p = 1.0;
    }
    scene.clients[0]
        ._endpoint
        .lock()
        .unwrap()
        .set_conditioner(&c);
}

/// The server's slot-0 weapon of `pawn`.
fn server_weapon_of(world: &mut World, pawn: Entity) -> Entity {
    world
        .query::<(Entity, &NetWeaponOf)>()
        .iter(world)
        .find(|(_, of)| of.pawn == pawn && of.slot == 0)
        .map(|(e, _)| e)
        .unwrap()
}

/// What one run gave, for client 0.
#[derive(Default)]
struct Ran {
    sent: Vec<SentInput>,
    /// Each shot the server fired on client 0's slot-0 weapon: shot number → tick.
    server_fired: BTreeMap<u32, u64>,
    verdicts: Vec<HitResolved>,
    counts: VerdictCounts,
    record: LedgerRecord,
    suppressed: u64,
    /// Snaps of client 0's prediction (states older than its history, or ahead of it).
    snaps: u64,
    /// Client 0's `WeaponFired` effects, and the ledger's effects count over its shots.
    client_effects: u64,
    /// The ledger's shots at the end: (tick, first shot number, effects, state, resim_first).
    ledger: Vec<(u64, u32, u32, KeyState, bool)>,
}

impl Ran {
    /// Every slot-0 claim client 0 sent, once per (frame tick, shot byte).
    fn claims(&self) -> Vec<(u64, u8)> {
        let mut out: Vec<(u64, u8)> = self
            .sent
            .iter()
            .flat_map(|s| s.claims.iter())
            .flat_map(|(t, c)| {
                c.as_slice()
                    .iter()
                    .filter(|c| c.slot == 0)
                    .map(move |c| (*t, c.shot))
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Claims sent on a tick after the server had already fired that shot on an earlier tick:
    /// a replay of an old shot number (G5), which the server counts unmatched.
    fn replays(&self) -> Vec<(u64, u8)> {
        let by_byte: BTreeMap<u8, u64> = self
            .server_fired
            .iter()
            .map(|(&seq, &t)| (seq as u8, t))
            .collect();
        self.claims()
            .into_iter()
            .filter(|&(t, b)| by_byte.get(&b).is_some_and(|&fired| fired < t))
            .collect()
    }
}

/// Runs the hit-registration scene (client 0 fires its rifle at client 1, who strafes) for its
/// script, calling `act` before every frame with the frame's number.
fn run(act: impl FnMut(&mut Scene, u64)) -> Ran {
    run_with(hitreg_setup(), act)
}

fn run_with(setup: Setup, mut act: impl FnMut(&mut Scene, u64)) -> Ran {
    let mut scene = Scene::with_conditioners(2, |i| clean(11 + i as u64), false, setup);
    scene.connect_and_own();
    scene.clients[0].netcode.set_send_record(true);
    {
        let mut w = scene.clients[0].world.lock().unwrap();
        w.resource_mut::<PredictedEffects>().unwrap().record = true;
    }
    let shooter = scene.pawns[0];
    let weapon = {
        let mut w = scene.server_world.lock().unwrap();
        server_weapon_of(&mut w, shooter)
    };
    let mut ran = Ran::default();
    let conn = scene.conn(0).unwrap();
    for frame in 0..SCRIPT + 90 {
        act(&mut scene, frame);
        scene.frame();
        {
            let w = scene.server_world.lock().unwrap();
            let tick = server_tick(&scene);
            for f in w.read_events::<WeaponFired>() {
                if f.weapon == weapon {
                    ran.server_fired.entry(f.shot_seq).or_insert(tick);
                }
            }
            ran.verdicts.extend(
                w.read_events::<HitResolved>()
                    .into_iter()
                    .filter(|v| v.shooter == conn),
            );
        }
        let mut w = scene.clients[0].world.lock().unwrap();
        ran.client_effects += w.read_events::<WeaponFired>().len() as u64;
        let record = w.resource_mut::<PredictedEffects>().unwrap().take_record();
        ran.record.resim_first.extend(record.resim_first);
        ran.record.corrections.extend(record.corrections);
    }
    scene.clients[0].netcode.drain_send_record(&mut ran.sent);
    ran.snaps = scene.clients[0]
        .netcode
        .inspect(|p, _, _| {
            let st = p.stats();
            st.too_old + st.ahead
        })
        .unwrap();
    {
        let w = scene.server_world.lock().unwrap();
        ran.counts = w
            .resource::<LagCompensator>()
            .unwrap()
            .connection_stats(conn)
            .unwrap()
            .verdicts;
    }
    let mut w = scene.clients[0].world.lock().unwrap();
    let mine = client_weapon(&mut w, 0);
    let ledger = w.resource::<PredictedEffects>().unwrap();
    ran.suppressed = ledger.claims_suppressed;
    ran.ledger = ledger
        .shots
        .iter()
        .filter(|s| s.weapon == mine)
        .map(|s| (s.tick, s.shot_seq, s.effects, s.state, s.resim_first))
        .collect();
    ran
}

/// The frame client 0's downlink spikes to 400 ms, for two frames: well into the firing.
const SPIKE_FRAME: u64 = 260;

fn spiked() -> Ran {
    run(|scene, frame| {
        if frame == SPIKE_FRAME {
            downlink(scene, Some(400.0));
        } else if frame == SPIKE_FRAME + 2 {
            downlink(scene, None);
        }
    })
}

/// H7 test 1. A 400 ms downlink spike delivers a burst of old states after newer ones: the
/// client snaps to a weapon state older than shots the server already confirmed, and its
/// counter replays. No claim names a shot the server fired earlier, and the server counts
/// nothing unmatched; firing and its effects are untouched.
#[test]
fn a_stale_snap_resends_no_claimed_shot() {
    let ran = spiked();
    eprintln!("DBG snaps {} suppressed {} replays {:?} counts {:?} corrections {:?}", ran.snaps, ran.suppressed, ran.replays(), ran.counts, ran.record.corrections);
    eprintln!("DBG fired {:?}", ran.server_fired.iter().filter(|(s,_)| (19..28).contains(*s)).collect::<Vec<_>>());
    eprintln!("DBG claims {:?}", ran.claims().iter().filter(|(t,_)| (480..560).contains(t)).collect::<Vec<_>>());
    eprintln!("DBG ledger {:?}", ran.ledger.iter().filter(|s| (480..560).contains(&s.0)).collect::<Vec<_>>());
    assert!(ran.snaps > 0, "the spike snapped the client");
    assert!(
        ran.suppressed > 0,
        "the snap replayed shot numbers the server had fired ({} snaps)",
        ran.snaps
    );
    assert_eq!(ran.replays(), Vec::<(u64, u8)>::new(), "replayed claims");
    assert_eq!(ran.counts.unmatched, 0, "{:?}", ran.counts);
    // Suppression touches the claim only: every first-time shot played its effect once.
    let effects: u64 = ran.ledger.iter().map(|s| u64::from(s.2)).sum();
    assert!(
        ran.ledger.iter().all(|s| s.2 <= 1),
        "an effect played twice: {:?}",
        ran.ledger
    );
    assert!(
        effects <= ran.client_effects,
        "{effects} effects in the ledger, {} played",
        ran.client_effects
    );
}

/// H7 test 2. The server's cooldown is stretched just before a shot, so the client fires shot
/// `n` early and the server fires it about half a second later. The correction arrives before
/// the client predicts the server's tick for the first time, so the client claims `n` again
/// there, and that claim is matched and judged on time.
#[test]
fn a_corrected_misprediction_still_claims() {
    let mut stretched: Option<(u64, u32)> = None;
    let ran = run(|scene, frame| {
        if frame < SPIKE_FRAME || stretched.is_some() {
            return;
        }
        let shooter = scene.pawns[0];
        let mut w = scene.server_world.lock().unwrap();
        let e = server_weapon_of(&mut w, shooter);
        let mut net = *w.get::<NetWeapon>(e).unwrap();
        // Two ticks before the server's next shot, which the client has already predicted.
        let left = f32::from_bits(net.cooldown_bits);
        if !(0.0..=2.0 / 60.0).contains(&left) {
            return;
        }
        net.cooldown_bits = 0.6f32.to_bits();
        w.insert(e, net).unwrap();
        stretched = Some((server_tick(scene), net.shot_seq));
    });
    let (at, n) = stretched.unwrap();
    let fired = *ran
        .server_fired
        .get(&n)
        .unwrap_or_else(|| panic!("the server never fired shot {n}"));
    assert!(fired >= at + 30, "shot {n} fired at {fired}, stretched at {at}");
    let ticks: Vec<u64> = ran
        .claims()
        .into_iter()
        .filter(|&(_, b)| b == n as u8)
        .map(|(t, _)| t)
        .collect();
    assert!(
        ticks.len() >= 2 && ticks.contains(&fired),
        "shot {n} claimed at {ticks:?}, fired at {fired}"
    );
    assert!(
        ran.verdicts
            .iter()
            .any(|v| v.shot_seq == n && v.late_by_ticks == 0),
        "no on-time verdict for shot {n}"
    );
    assert_eq!(ran.replays().len(), 0, "{:?}", ran.replays());
}

/// H7 test 3. The server's cooldown is cut just before a shot, so it fires a shot the client
/// predicted no fire for: the client fires it first in the re-simulation that follows the
/// correction. The ledger flags it, the client sends no claim for it, the server counts it
/// unclaimed and nothing unmatched, and the soak's record lists it beside its correction.
#[test]
fn a_shot_first_fired_in_resimulation_gets_no_claim() {
    let mut cut: Option<(u64, u32)> = None;
    let mut base = VerdictCounts::default();
    let ran = run(|scene, frame| {
        if frame < SPIKE_FRAME || cut.is_some() {
            return;
        }
        let shooter = scene.pawns[0];
        let mut w = scene.server_world.lock().unwrap();
        let conn = scene.conn(0).unwrap();
        let e = server_weapon_of(&mut w, shooter);
        // Just after a shot (the rifle fires every 12 ticks), so the client's next predicted
        // shot is further ahead than its lead.
        if f32::from_bits(w.get::<NetWeapon>(e).unwrap().cooldown_bits) < 9.0 / 60.0 {
            return;
        }
        base = w
            .resource::<LagCompensator>()
            .unwrap()
            .connection_stats(conn)
            .unwrap()
            .verdicts;
        let mut net = *w.get::<NetWeapon>(e).unwrap();
        // The server fires three ticks on, after a state that already differs.
        net.cooldown_bits = (2.5f32 / 60.0).to_bits();
        w.insert(e, net).unwrap();
        cut = Some((server_tick(scene), net.shot_seq));
    });
    let (at, n) = cut.unwrap();
    let flagged: Vec<_> = ran.record.resim_first.iter().collect();
    assert!(
        flagged.iter().any(|s| s.shot_seq == n),
        "shot {n} (cut at {at}) not flagged: {flagged:?} {:?}",
        ran.ledger
    );
    for s in &flagged {
        // No claim for a flagged shot, on any tick.
        assert!(
            !ran.claims().iter().any(|&(_, b)| b == s.shot_seq as u8),
            "a claim for flagged shot {}",
            s.shot_seq
        );
        // Each follows a recorded correction of the weapon.
        assert!(
            ran.record
                .corrections
                .iter()
                .any(|&(_, c)| c < s.tick && s.tick <= c + 16),
            "{s:?} after no correction: {:?}",
            ran.record.corrections
        );
    }
    assert!(ran.counts.unclaimed > base.unclaimed, "{:?}", ran.counts);
    assert_eq!(ran.counts.unmatched, 0, "{:?}", ran.counts);
    assert_eq!(ran.replays().len(), 0, "{:?}", ran.replays());
}

/// Client 0's process stalls for `k` frames while the server and the other client run on, then
/// catches up in one long frame, as after a host hitch.
fn stall(scene: &mut Scene, k: u64) {
    for _ in 0..k {
        scene.server.step_frames(1, DT);
        for c in scene.clients.iter_mut().skip(1) {
            c.app.step_frames(1, DT);
        }
        scene.frames_run += 1;
    }
    scene.clients[0].app.step_frames(1, DT * k as f64);
}

#[test]
fn dbg_stalls() {
    for k in [2u64, 3, 4, 6, 8, 12] {
        let ran = run(|scene, frame| {
            if frame == SPIKE_FRAME {
                stall(scene, k);
            }
        });
        eprintln!(
            "DBG k {k} snaps {} suppressed {} replays {:?} unmatched {} unclaimed {} corrections {:?}",
            ran.snaps,
            ran.suppressed,
            ran.replays(),
            ran.counts.unmatched,
            ran.counts.unclaimed,
            ran.record.corrections.iter().map(|c| c.1).collect::<Vec<_>>()
        );
    }
}

fn short_ring() -> euc_netcode::NetcodeConfig {
    let mut c = euc_netcode::NetcodeConfig::default();
    c.prediction.max_rewind_ms = 50;
    c
}

#[test]
fn dbg_short_ring() {
    let setup = Setup { client_netcode: Some(short_ring), ..hitreg_setup() };
    let ran = run_with(setup, |_, _| {});
    eprintln!(
        "DBG ring snaps {} suppressed {} replays {} {:?} unmatched {} unclaimed {} confirmed {}",
        ran.snaps, ran.suppressed, ran.replays().len(), &ran.replays()[..ran.replays().len().min(8)],
        ran.counts.unmatched, ran.counts.unclaimed, ran.counts.confirmed
    );
}
