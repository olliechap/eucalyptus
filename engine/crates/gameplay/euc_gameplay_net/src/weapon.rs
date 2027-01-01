//! Networked weapons (GAME-38): wire mirrors of a weapon's fire state, the loadout slot a pawn
//! fires, prediction keys, and the ledger that ties a client's predicted fire effects to the
//! server's confirmation or rejection.
//!
//! - A networked weapon is an entity whose `Owner` is its pawn's controller. Its configuration
//!   travels as [`NetWeaponBinding`] (everyone: the pawn, the slot and the def) and
//!   [`NetWeaponSeed`] (its owner only); its fire state as [`NetWeapon`] (its owner only,
//!   predicted). The pawn's [`NetLoadout`] (everyone, predicted) names the slot it fires.
//! - Both sides step an owned weapon in the same prediction system, after the pawn's: the
//!   owner's actions, [`step_weapon`] (a pure function of the weapon's state, the actions and
//!   `shot_rng(seed, shot_seq)`), then the mirrors stored. The server carries the step out with
//!   authority ([`apply_weapon_step`]: traces, damage, projectiles, the reserve, events). A client
//!   never applies damage: on the first prediction of a tick it plays the shot's cosmetic
//!   [`WeaponFired`] events, records them under the shot's [`PredictionKey`] in
//!   [`PredictedEffects`], and queues a [`HitClaim`] for a hitscan shot; a resimulation never
//!   plays them again. A projectile weapon's projectiles are predicted spawns (GAME-39,
//!   `projectile.rs`); a melee swing's start and length are predicted, and its client
//!   shows what it meets where it draws it (GAME-86): a cosmetic `ShotImpact` on the tick's first
//!   prediction. The hits that count are the server's, swept in the world the attacker saw.
//! - A key is confirmed when a server state at or after its tick arrives with no misprediction,
//!   or a resimulation fires it again; it is rejected when a resimulation covering its tick does
//!   not, or the server's state at its tick says the weapon did not fire then. A rejected key's
//!   effects are cancelled with [`PredictedFireCancelled`].
//! - The quantised fields are stored exact, as the pawn's are: the owner gets them exact
//!   (`#[replicated(owner_exact)]`, REPL-25) and every other client on the codec's grid.

use euc_ecs::{Component, Entity, Event, Resource, With, World};
use euc_gameplay::{PawnActions, PawnInput};
use euc_gameplay_weapons::{
    apply_weapon_step_with, hold_fire, look_from_eye, pellet_line_in, reserve_for, run_swing,
    step_weapon, swing_is_open, trace_hitscan_drawn_in, ActiveWeapon, Delivery, DrawnBodies,
    HitscanTrace, HitscanTraces, HitscanView, Launch, RecoilState, Swing, SwingHits, Weapon,
    WeaponEvent, WeaponFired, WeaponId, WeaponLibrary, WeaponState, WeaponStep,
};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{
    ClaimOutbox, FireBucket, HitRejectReason, HitResolved, HitTrace, HitVerdict, LagCompensator,
    Predicted, PredictedComponent, PredictionContext, ServerRecord, ServerStateOutcome,
    ServerStateTick, ShotClaim, ShotView, SpawnKey, ValidationLimits, ViewCheck,
    MAX_CLAIMS_PER_FRAME, MAX_ORIGIN_CM,
};
use euc_physics::{PhysicsWorld, SceneQuery, WorldTransform};
use euc_reflect::Reflect;
use euc_replication::{NetEntity, NetId, Replicated};
use euc_transport::NetCodec;

use crate::late::{LateClaimBook, LateClaimSlot};
use crate::seat_shot::Trigger;

/// The highest weapon slot. Slot 7 of a key's slot byte is reserved for abilities and effects
/// not tied to a weapon.
pub const MAX_WEAPON_SLOT: u8 = 6;
/// The highest pellet index of one tick's shot.
pub const MAX_PELLET: u8 = 31;

/// The key a predicted action is matched by: [`SpawnKey::pack`] of the input tick and a slot
/// byte, `weapon_slot << 5 | pellet` for fire. Scoped per controller, as NETC-14 matches spawn
/// keys per owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PredictionKey(pub u32);

impl PredictionKey {
    /// The key of pellet `pellet` of the shot `weapon_slot` fired on input tick `tick`.
    pub fn shot(tick: u64, weapon_slot: u8, pellet: u8) -> Self {
        debug_assert!(
            weapon_slot <= MAX_WEAPON_SLOT,
            "weapon slot {weapon_slot} past 6"
        );
        debug_assert!(pellet <= MAX_PELLET, "pellet {pellet} past 31");
        Self(SpawnKey::pack(
            tick,
            weapon_slot << 5 | (pellet & MAX_PELLET),
        ))
    }

    /// The low 24 bits of the input tick, the weapon slot and the pellet.
    pub fn unpack(self) -> (u32, u8, u8) {
        let (tick, slot) = SpawnKey::unpack(self.0);
        (tick, slot >> 5, slot & MAX_PELLET)
    }
}

/// A networked weapon's configuration, for everyone: the pawn that carries it, its loadout slot
/// (0 to 6) and its def's id in the `WeaponLibrary` both sides load alike. Set by the server.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetWeaponBinding {
    pub pawn: NetEntity,
    pub slot: u8,
    pub def: u32,
}

impl Component for NetWeaponBinding {}

/// A networked weapon's recoil and spread seed, for its owner only. Set by the server at spawn.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = OwnerOnly)]
pub struct NetWeaponSeed {
    /// The `u64` seed's bits.
    pub seed: i64,
}

impl Component for NetWeaponSeed {}

/// A networked weapon's fire state, for its owner only, predicted. It travels exactly: recoil and
/// bloom are `owner_exact` (REPL-25), and the cooldown travels as its bits. Recoil's range is a
/// power-of-two grid (2^-7°) with zero on it, for a client that does not own the weapon.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = OwnerOnly, owner_exact)]
#[predicted]
pub struct NetWeapon {
    pub reloading: bool,
    pub reload_left: u32,
    pub ammo_in_mag: u16,
    pub shot_seq: u32,
    pub burst_left: u16,
    pub last_fire: bool,
    pub last_aim: bool,
    pub last_reload: bool,
    pub last_use: bool,
    pub last_melee: bool,
    pub cooldown_bits: u32,
    #[net(range = -64.0..=63.992_187_5, bits = 14)]
    #[predict(tolerance = 0.01)]
    pub recoil_pitch: f32,
    #[net(range = -64.0..=63.992_187_5, bits = 14)]
    #[predict(tolerance = 0.01)]
    pub recoil_yaw: f32,
    #[net(range = 0.0..=15.0, bits = 12)]
    #[predict(tolerance = 0.01)]
    pub bloom: f32,
    pub spray_index: u32,
    /// Bit `i` (of the `u64` these are the bits of) is set when the weapon fired on the tick `i`
    /// ticks before this state's: what the server's state says about a client's recent keys
    /// ([`FIRED_HISTORY_TICKS`]). A melee swing's start counts as firing.
    pub fired: i64,
    /// A melee swing in progress: its shot sequence number and the ticks it has run (GAME-39).
    /// Its hit window and the targets it hit are not carried: each side keeps its own.
    pub swinging: bool,
    pub swing_seq: u32,
    pub swing_ticks: u32,
}

impl Component for NetWeapon {}

impl NetWeapon {
    /// The mirror of `w` with the fired bits `fired`, exact.
    pub fn capture(w: &Weapon, fired: i64) -> Self {
        let (reloading, reload_left) = match w.state {
            WeaponState::Idle => (false, 0),
            WeaponState::Reloading { left } => (true, left),
        };
        Self {
            reloading,
            reload_left,
            ammo_in_mag: w.ammo_in_mag,
            shot_seq: w.shot_seq,
            burst_left: w.burst_left,
            last_fire: w.last.fire,
            last_aim: w.last.aim,
            last_reload: w.last.reload,
            last_use: w.last.use_,
            last_melee: w.last.melee,
            cooldown_bits: w.cooldown.to_bits(),
            recoil_pitch: w.recoil.pitch_deg,
            recoil_yaw: w.recoil.yaw_deg,
            bloom: w.recoil.bloom_deg,
            spray_index: w.recoil.spray_index,
            fired,
            swinging: w.swing.is_some(),
            swing_seq: w.swing.map_or(0, |sw| sw.shot_seq),
            swing_ticks: w.swing.map_or(0, |sw| sw.ticks),
        }
    }

    /// The weapon this mirror describes, of `def`, carried by `owner`, seeded with `seed`.
    pub fn load(&self, def: WeaponId, owner: Entity, seed: u64) -> Weapon {
        Weapon {
            def,
            owner,
            state: if self.reloading {
                WeaponState::Reloading {
                    left: self.reload_left,
                }
            } else {
                WeaponState::Idle
            },
            ammo_in_mag: self.ammo_in_mag,
            shot_seq: self.shot_seq,
            cooldown: f32::from_bits(self.cooldown_bits),
            burst_left: self.burst_left,
            last: PawnActions {
                fire: self.last_fire,
                aim: self.last_aim,
                reload: self.last_reload,
                use_: self.last_use,
                melee: self.last_melee,
            },
            recoil: RecoilState {
                pitch_deg: self.recoil_pitch,
                yaw_deg: self.recoil_yaw,
                bloom_deg: self.bloom,
                spray_index: self.spray_index,
            },
            seed,
            swing: self.swinging.then_some(Swing {
                shot_seq: self.swing_seq,
                ticks: self.swing_ticks,
                ..Swing::default()
            }),
        }
    }
}

/// `w` with the hit window and targets of `cached`'s swing when it is the same swing: what the
/// mirror does not carry, kept in the weapon's local cache.
fn keep_swing(mut w: Weapon, cached: Option<&Weapon>) -> Weapon {
    if let (Some(sw), Some(old)) = (w.swing.as_mut(), cached.and_then(|c| c.swing))
        && old.shot_seq == sw.shot_seq
    {
        sw.open = old.open;
        sw.hit = old.hit;
        sw.struck = old.struck;
    }
    w
}

/// The weapon slot a pawn fires, for everyone, predicted: its `ActiveWeapon` is the weapon bound
/// to that slot.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = All)]
#[predicted]
pub struct NetLoadout {
    pub active: u8,
}

impl Component for NetLoadout {}

/// On the server: the pawn and slot a networked weapon belongs to, until and while its
/// [`NetWeaponBinding`] names them (the pawn's `NetEntity` is known once replication sends it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetWeaponOf {
    pub pawn: Entity,
    pub slot: u8,
}

impl Component for NetWeaponOf {}

/// Where a predicted shot's key stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyState {
    /// Played, and not yet confirmed or rejected.
    Pending,
    Confirmed,
    /// The server did not fire it: its effects were cancelled.
    Rejected,
}

/// One tick's predicted fire of one weapon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PredictedShot {
    pub key: PredictionKey,
    pub weapon: Entity,
    pub tick: u64,
    /// The first shot's sequence number.
    pub shot_seq: u32,
    /// The shots fired that tick in the timeline that last fired it.
    pub shots: u32,
    /// The cosmetic effects played for it: zero for fire first seen in a resimulation, which
    /// plays none.
    pub effects: u32,
    pub state: KeyState,
    /// First fired in a resimulation: the tick's first prediction did not fire it. It gets no
    /// claim, by design (NETC-44, H1): the server already fired and traced it, and the player
    /// never saw it.
    pub resim_first: bool,
    seen: bool,
    /// Already listed in the soak's record ([`PredictedEffects::take_record`]).
    recorded: bool,
}

/// A client's ledger of predicted fire by key (GAME-38). Effects play only on a tick's first
/// prediction, so a resimulation never replays one and needs no ledger of its own.
///
/// Keys are decided from the server's state, at the first prediction after `reconcile` used a new
/// state of the weapon ([`ServerStateTick`]): every pending key at or before that state's tick is
/// confirmed when the state matched the prediction, and otherwise decided by the server's
/// [`NetWeapon::fired`] bit for its tick (or, past those bits, by the server's `shot_seq`). A key
/// after it that a resimulation did not fire again is rejected; one it did stays pending.
///
/// It also stops a claim being sent twice for one shot (NETC-44, H9): a too-old snap writes an
/// older weapon state in without re-simulating, so the shot counter replays numbers the client
/// already fired and claimed. No first-time claim is made for a number a key of the same weapon
/// on another tick already covers, unless that key was rejected ([`Self::claim_allowed`]). The
/// keys are kept [`LEDGER_TICKS`], far past any snap's depth.
#[derive(Clone, Debug, Default)]
pub struct PredictedEffects {
    pub shots: Vec<PredictedShot>,
    resim_from: Option<u64>,
    /// The newest server state each weapon's keys were decided against.
    decided: Vec<(Entity, ServerStateTick)>,
    /// First-time claims not made because another key already fired their shot number.
    pub claims_suppressed: u64,
    /// Whether the soak's record is kept ([`Self::take_record`]); off, nothing is listed.
    pub record: bool,
    record_resim_first: Vec<ResimFirstShot>,
    record_corrections: Vec<(Entity, u64)>,
}

/// A shot first fired in a resimulation that the server's state then confirmed, for the soak's
/// `resim_first` row (NETC-44, H4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResimFirstShot {
    pub weapon: Entity,
    pub tick: u64,
    /// The first shot's sequence number, and the shots fired that tick.
    pub shot_seq: u32,
    pub shots: u32,
}

/// What the soak's record lists between two takes, at most this many of each.
const RECORD_CAP: usize = 256;

/// The soak's record of a client's ledger since the last take ([`PredictedEffects::take_record`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LedgerRecord {
    pub resim_first: Vec<ResimFirstShot>,
    /// Each state of a weapon that did not match the prediction (a correction or a snap): the
    /// weapon and the state's tick.
    pub corrections: Vec<(Entity, u64)>,
}

impl Resource for PredictedEffects {}

impl PredictedEffects {
    /// The newest entry for `key` of `weapon`.
    pub fn get(&self, weapon: Entity, key: PredictionKey) -> Option<&PredictedShot> {
        self.shots
            .iter()
            .rev()
            .find(|s| s.weapon == weapon && s.key == key)
    }

    pub fn count(&self, state: KeyState) -> usize {
        self.shots.iter().filter(|s| s.state == state).count()
    }

    /// Whether a first-time claim of `weapon`'s shot `shot_seq`, fired on `tick`, is made: not
    /// when a key of the weapon on another tick, not rejected, already fired that number (a
    /// replay after a too-old snap), which counts it as suppressed. A key the server's state
    /// rejected leaves its numbers free, so a mispredicted shot fired again on the server's tick
    /// still claims. The one case it can cost a claim: a misprediction's key still undecided
    /// when a too-old snap fires its number again, whose first claim the server already counted
    /// unmatched.
    pub fn claim_allowed(&mut self, weapon: Entity, tick: u64, shot_seq: u32) -> bool {
        let claimed = self.shots.iter().any(|s| {
            s.weapon == weapon
                && s.tick != tick
                && s.state != KeyState::Rejected
                && shot_seq.wrapping_sub(s.shot_seq) < s.shots
        });
        if claimed {
            self.claims_suppressed += 1;
        }
        !claimed
    }

    /// Drops `weapon`'s confirmed keys at or before `tick` whose numbers reach `server_seq`, the
    /// server's counter at `tick`: a counter below a number the server confirmed by then means it
    /// started again on this entity (a respawn or reinit), so those keys no longer name its shots
    /// and must not hold back the new ones' claims.
    fn forget_reset(&mut self, weapon: Entity, tick: u64, server_seq: u32) {
        self.shots.retain(|s| {
            s.weapon != weapon
                || s.state != KeyState::Confirmed
                || s.tick > tick
                || seq_after(server_seq, s.shot_seq.wrapping_add(s.shots).wrapping_sub(1))
        });
    }

    /// The soak's record since the last take (with [`Self::record`] on).
    pub fn take_record(&mut self) -> LedgerRecord {
        LedgerRecord {
            resim_first: std::mem::take(&mut self.record_resim_first),
            corrections: std::mem::take(&mut self.record_corrections),
        }
    }
}

/// Sent on a client when a predicted shot's key is rejected: presentation stops and removes its
/// muzzle flash, sound, tracer and impact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PredictedFireCancelled {
    pub key: PredictionKey,
    pub weapon: Entity,
    pub effects: u32,
    /// The key's first shot sequence number and its shot count: presentation cancels the
    /// `WeaponFired`, `ShotImpact` and `ProjectileExpired` effects whose `(weapon, shot_seq)` falls in
    /// `shot_seq..shot_seq + shots` (GAME-39: a projectile can hit before its shot is rejected).
    pub shot_seq: u32,
    pub shots: u32,
}

impl Event for PredictedFireCancelled {}

/// A client's claim that a predicted shot hit, for the server's lag compensation (NETC-06) to
/// validate and turn into damage. It carries the shot's key and sequence number; the server
/// re-traces, so a claim never applies damage by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitClaim {
    pub key: PredictionKey,
    pub weapon: Entity,
    pub tick: u64,
    pub shot_seq: u32,
    pub origin: WorldPos,
    pub dir: Vec3,
    /// What the client's trace hit, if anything.
    pub target: Option<Entity>,
}

/// A client's outgoing hit claims, oldest first, until NETC-06 sends them with the fire input
/// and drains it. A claim's standing is its key's, in [`PredictedEffects`]; claims older than
/// [`LEDGER_TICKS`] are dropped, so it stays bounded while nothing sends them.
#[derive(Clone, Debug, Default)]
pub struct HitClaims(pub Vec<HitClaim>);

impl Resource for HitClaims {}

/// How long ledger entries and hit claims are kept, in ticks. A key still pending after this long
/// (no server state of its weapon arrived) is rejected.
///
/// It is also the window [`PredictedEffects::claim_allowed`] covers (NETC-44, H11). A too-old
/// snap replays the numbers fired between the state's tick and the client's: the client's lead
/// (`netcode.max_lead_ms`, at most 1 s) plus the state's age when it arrived, which a live
/// connection bounds by `net.timeout_s` (10 s by default; #553 P3). At 60 Hz, the only tick rate
/// accepted, 720 ticks is 12 s, so every replay is covered at the default timeout; a game that
/// raises the timeout past 11 s can see a replayed claim after a state gap that long, counted
/// unmatched, as before.
pub const LEDGER_TICKS: u64 = 720;
const _: () = assert!(
    LEDGER_TICKS * 1000 / 60 >= 1000 + 10_000,
    "H11: the replay window covers the lead and the default connection timeout"
);

/// The ticks [`NetWeapon::fired`] remembers. The client's prediction history must fit in it
/// ([`GameplayNetPlugin::check_prediction`](crate::GameplayNetPlugin::check_prediction)).
pub const FIRED_HISTORY_TICKS: u64 = 64;

fn decide(world: &mut World, shot: &mut PredictedShot, fired: bool) {
    if fired {
        shot.state = KeyState::Confirmed;
    } else {
        shot.state = KeyState::Rejected;
        if shot.effects > 0 {
            world.send_event(PredictedFireCancelled {
                key: shot.key,
                weapon: shot.weapon,
                effects: shot.effects,
                shot_seq: shot.shot_seq,
                shots: shot.shots,
            });
        }
    }
}

/// Whether `a` is after `b` in wrapping shot order.
fn seq_after(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

/// Decides `weapon`'s pending keys at or before the server state `st`, at the first prediction of
/// `tick`. The weapon's `NetWeapon` in the world is the server's at `st.tick` after a snap, and
/// otherwise the newest prediction (`tick - 1`), which holds the server's state up to `st.tick`.
fn decide_by_state(
    world: &mut World,
    ledger: &mut PredictedEffects,
    weapon: Entity,
    st: ServerStateTick,
    tick: u64,
) {
    let Some(net) = world.get::<NetWeapon>(weapon).copied() else {
        return;
    };
    let at = match st.outcome {
        ServerStateOutcome::Snapped => st.tick,
        _ => tick.saturating_sub(1),
    };
    // The server's shot_seq at st.tick: the world's, less the shots predicted after it.
    let later: u32 = ledger
        .shots
        .iter()
        .filter(|s| s.weapon == weapon && s.tick > st.tick && s.tick <= at)
        .filter(|s| s.state != KeyState::Rejected && s.seen)
        .map(|s| s.shots)
        .sum();
    let server_seq = net.shot_seq.wrapping_sub(later);
    ledger.forget_reset(weapon, st.tick, server_seq);
    if ledger.record
        && st.outcome != ServerStateOutcome::Matched
        && ledger.record_corrections.len() < RECORD_CAP
    {
        ledger.record_corrections.push((weapon, st.tick));
    }
    for shot in ledger
        .shots
        .iter_mut()
        .filter(|s| s.weapon == weapon && s.state == KeyState::Pending && s.tick <= st.tick)
    {
        let fired = match st.outcome {
            // The prediction equalled the server's state, `fired` and `shot_seq` included.
            ServerStateOutcome::Matched => true,
            _ => {
                let back = at.saturating_sub(shot.tick);
                if back < FIRED_HISTORY_TICKS {
                    (net.fired as u64) >> back & 1 == 1
                } else {
                    seq_after(server_seq, shot.shot_seq)
                }
            }
        };
        decide(world, shot, fired);
    }
}

/// A client's ledger work at the start of a tick's weapon step: a resimulation opens or closes,
/// and keys are decided from the server's states. Also bounds the ledger and the hit claims.
fn ledger_begin(world: &mut World, tick: u64, first_time: bool) {
    let Some(mut ledger) = world.remove_resource::<PredictedEffects>() else {
        return;
    };
    if !first_time && ledger.resim_from.is_none() {
        // A rollback restored the tick before this one; what a resimulation fires after it is
        // noted again.
        let from = tick.saturating_sub(1);
        ledger.resim_from = Some(from);
        for shot in ledger
            .shots
            .iter_mut()
            .filter(|s| s.state == KeyState::Pending && s.tick > from)
        {
            shot.seen = false;
        }
    }
    if first_time {
        // The server's word first: it overrides what a resimulation fired.
        let mut weapons: Vec<Entity> = ledger
            .shots
            .iter()
            .filter(|s| s.state == KeyState::Pending)
            .map(|s| s.weapon)
            .collect();
        weapons.sort_unstable_by_key(|e| e.to_bits());
        weapons.dedup();
        for weapon in weapons {
            if world.get::<NetWeapon>(weapon).is_none() {
                // The weapon is gone: nothing will confirm its keys.
                for shot in ledger
                    .shots
                    .iter_mut()
                    .filter(|s| s.weapon == weapon && s.state == KeyState::Pending)
                {
                    decide(world, shot, false);
                }
                continue;
            }
            let Some(st) = world.get::<ServerStateTick>(weapon).copied() else {
                continue;
            };
            let fresh = ledger
                .decided
                .iter()
                .find(|(e, _)| *e == weapon)
                .is_none_or(|(_, last)| *last != st);
            if fresh {
                decide_by_state(world, &mut ledger, weapon, st, tick);
                match ledger.decided.iter_mut().find(|(e, _)| *e == weapon) {
                    Some(last) => last.1 = st,
                    None => ledger.decided.push((weapon, st)),
                }
            }
        }
        if let Some(from) = ledger.resim_from.take() {
            for shot in ledger
                .shots
                .iter_mut()
                .filter(|s| s.state == KeyState::Pending && s.tick > from && !s.seen)
            {
                decide(world, shot, false);
            }
        }
        for shot in ledger
            .shots
            .iter_mut()
            .filter(|s| s.state == KeyState::Pending && s.tick + LEDGER_TICKS <= tick)
        {
            decide(world, shot, false);
        }
        if ledger.record {
            let PredictedEffects {
                shots,
                record_resim_first,
                ..
            } = &mut ledger;
            for shot in shots
                .iter_mut()
                .filter(|s| s.resim_first && !s.recorded && s.state == KeyState::Confirmed)
            {
                shot.recorded = true;
                if record_resim_first.len() < RECORD_CAP {
                    record_resim_first.push(ResimFirstShot {
                        weapon: shot.weapon,
                        tick: shot.tick,
                        shot_seq: shot.shot_seq,
                        shots: shot.shots,
                    });
                }
            }
        }
        ledger.shots.retain(|s| s.tick + LEDGER_TICKS > tick);
        let live: Vec<Entity> = ledger.shots.iter().map(|s| s.weapon).collect();
        ledger.decided.retain(|(e, _)| live.contains(e));
        if let Some(claims) = world.resource_mut::<HitClaims>() {
            claims.0.retain(|c| c.tick + LEDGER_TICKS > tick);
        }
    }
    world.insert_resource(ledger);
}

/// A client's record of one tick's fire of `weapon` under `key`: `shots` shots from `shot_seq`,
/// and the effects played (none in a resimulation).
fn ledger_fire(
    world: &mut World,
    weapon: Entity,
    key: PredictionKey,
    tick: u64,
    (shot_seq, shots): (u32, u32),
    effects: u32,
) {
    let Some(ledger) = world.resource_mut::<PredictedEffects>() else {
        return;
    };
    if let Some(shot) = ledger
        .shots
        .iter_mut()
        .rev()
        .find(|s| s.weapon == weapon && s.key == key && s.tick == tick)
    {
        // Fired again in a resimulation: still pending until the server's state decides it.
        shot.seen = true;
        shot.shot_seq = shot_seq;
        shot.shots = shots;
        return;
    }
    ledger.shots.push(PredictedShot {
        key,
        weapon,
        tick,
        shot_seq,
        shots,
        effects,
        state: KeyState::Pending,
        resim_first: ledger.resim_from.is_some(),
        seen: true,
        recorded: false,
    });
}

/// The pawn `net` names in this world: the entity carrying `NetId(net)`.
fn pawn_of(world: &mut World, net: NetEntity) -> Option<Entity> {
    world
        .query::<(Entity, &NetId)>()
        .iter(world)
        .find(|(_, id)| id.0 == net)
        .map(|(e, _)| e)
}

/// The pawn `weapon` belongs to on a client: its `Weapon`'s owner while that is still the pawn
/// `net` names, else the entity found by its id.
fn pawn_of_weapon(world: &mut World, weapon: Entity, net: NetEntity) -> Option<Entity> {
    let owner = world.get::<Weapon>(weapon).map(|w| w.owner);
    owner
        .filter(|&o| world.get::<NetId>(o).is_some_and(|id| id.0 == net))
        .or_else(|| pawn_of(world, net))
}

/// Every weapon by its pawn and slot, read once for a tick's look-ups (GAME-85): a look-up of its
/// own for each pawn grows with the square of the players.
#[derive(Default)]
struct WeaponSlots {
    /// On the server, from [`NetWeaponOf`]: (pawn, slot, weapon).
    owned: Vec<(u64, u8, Entity)>,
    /// From [`NetWeaponBinding`].
    bound: Vec<(NetEntity, u8, Entity)>,
}

/// Only its room is kept between ticks: [`WeaponSlots::of`] fills it afresh.
impl Resource for WeaponSlots {}

impl WeaponSlots {
    /// Out of the world, filled from it. Put back with `insert_resource`, for its lists' room.
    fn of(world: &mut World) -> Self {
        let Self {
            mut owned,
            mut bound,
        } = world.remove_resource::<Self>().unwrap_or_default();
        owned.clear();
        owned.extend(
            world
                .query::<(Entity, &NetWeaponOf)>()
                .iter(world)
                .map(|(e, of)| (of.pawn.to_bits(), of.slot, e)),
        );
        owned.sort_unstable_by_key(|(pawn, slot, e)| (*pawn, *slot, e.to_bits()));
        bound.clear();
        bound.extend(
            world
                .query::<(Entity, &NetWeaponBinding)>()
                .iter(world)
                .map(|(e, b)| (b.pawn, b.slot, e)),
        );
        bound.sort_unstable_by_key(|(pawn, slot, e)| (*pawn, *slot, e.to_bits()));
        Self { owned, bound }
    }

    /// The weapon entity bound to `slot` of `pawn`, on the server or a client; the first by its
    /// bits when there are several.
    fn get(&self, world: &World, pawn: Entity, slot: u8) -> Option<Entity> {
        let key = (pawn.to_bits(), slot);
        let i = self.owned.partition_point(|(p, s, _)| (*p, *s) < key);
        if let Some((p, s, e)) = self.owned.get(i)
            && (*p, *s) == key
        {
            return Some(*e);
        }
        let key = (world.get::<NetId>(pawn)?.0, slot);
        let i = self.bound.partition_point(|(p, s, _)| (*p, *s) < key);
        let (p, s, e) = self.bound.get(i)?;
        ((*p, *s) == key).then_some(*e)
    }
}

/// `gameplay_net.weapons`: each predicted pawn's slot from its owner's held slot buttons, then
/// each predicted weapon's tick (see the module docs).
pub(crate) fn step_weapons(
    world: &mut World,
    cx: &PredictionContext<'_>,
    slot_buttons: &[(u8, u8)],
    server: bool,
) {
    // Taken out and put back, so no tick clones it.
    let Some(library) = world.remove_resource::<WeaponLibrary>() else {
        return;
    };
    step_weapons_with(world, cx, slot_buttons, server, &library);
    world.insert_resource(library);
}

/// Whole ticks `secs` spans at `tick_dt` seconds a tick, rounded up.
fn ticks_for(secs: f32, tick_dt: f32) -> u64 {
    if tick_dt > 0.0 {
        (secs.max(0.0) / tick_dt).ceil() as u64
    } else {
        0
    }
}

fn step_weapons_with(
    world: &mut World,
    cx: &PredictionContext<'_>,
    slot_buttons: &[(u8, u8)],
    server: bool,
    library: &WeaponLibrary,
) {
    let clock = world
        .resource::<euc_gameplay::GameplayClock>()
        .copied()
        .unwrap_or_default();
    if server {
        // Fire events never judged leave the confirm book (#709 review S1).
        crate::outcome::expire(world, cx.tick);
    } else {
        ledger_begin(world, cx.tick, cx.first_time_predicted);
    }
    // Slot swaps: a held slot button selects its slot.
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, (With<Predicted>, With<NetLoadout>)>()
        .iter(world)
        .collect();
    pawns.sort_unstable_by_key(|e| e.to_bits());
    let slots = WeaponSlots::of(world);
    for &pawn in &pawns {
        let Some(mut loadout) = world.get::<NetLoadout>(pawn).copied() else {
            continue;
        };
        if let Some(frame) = cx.input(world, pawn) {
            for &(slot, button) in slot_buttons {
                if frame.button(button) {
                    loadout.active = slot;
                }
            }
        }
        if world.get::<NetLoadout>(pawn) != Some(&loadout) {
            let _ = world.insert(pawn, loadout);
        }
        if let Some(weapon) = slots.get(world, pawn, loadout.active)
            && world.get::<ActiveWeapon>(pawn) != Some(&ActiveWeapon(weapon))
        {
            let _ = world.insert(pawn, ActiveWeapon(weapon));
        }
    }
    world.insert_resource(slots);
    let mut weapons: Vec<Entity> = world
        .query_filtered::<Entity, (With<Predicted>, With<NetWeapon>)>()
        .iter(world)
        .collect();
    weapons.sort_unstable_by_key(|e| e.to_bits());
    let mut step = WeaponStep::default();
    // On the server, late claims (NETC-25 PR 2): each client-owned pawn's book.
    let mut late = server.then(|| {
        let mut book = LateClaimSlot::take(world);
        book.begin(world, cx.server_inputs(), &pawns, cx.tick);
        book
    });
    // On the server, which of each pawn's claims this tick matched a shot.
    let mut matched: std::collections::BTreeMap<u64, [bool; MAX_CLAIMS_PER_FRAME]> =
        std::collections::BTreeMap::new();
    for e in weapons {
        let (Some(net), Some(binding), Some(seed)) = (
            world.get::<NetWeapon>(e).copied(),
            world.get::<NetWeaponBinding>(e).copied(),
            world.get::<NetWeaponSeed>(e).copied(),
        ) else {
            continue;
        };
        let pawn = match world.get::<NetWeaponOf>(e) {
            Some(of) => Some(of.pawn),
            None => pawn_of_weapon(world, e, binding.pawn),
        };
        let Some(pawn) = pawn else {
            continue;
        };
        let id = WeaponId(binding.def);
        let Some(def) = library.get(id) else {
            continue;
        };
        let mut w = keep_swing(net.load(id, pawn, seed.seed as u64), world.get::<Weapon>(e));
        let active = world
            .get::<NetLoadout>(pawn)
            .is_some_and(|l| l.active == binding.slot);
        let mut actions = if active {
            world
                .get::<PawnInput>(pawn)
                .map(|i| i.0.actions)
                .unwrap_or_default()
        } else {
            PawnActions::default()
        };
        // From a seat it is fired where whoever sits there sees it, if at all (GAME-78).
        let mut from = None;
        let wants = actions.fire || actions.aim || w.burst_left > 0;
        match crate::seat_shot::take_seat(world, cx, pawn, server, (def, active, wants)) {
            Trigger::OnFoot => {}
            Trigger::Held => hold_fire(&mut w, &mut actions),
            Trigger::Seated(seat) => from = Some(seat),
        }
        let reserve = reserve_for(world, pawn, def);
        step_weapon(&mut w, def, actions, reserve, &clock, &mut step);
        let mut server_shot: Option<ShotView> = None;
        let mut rewound_view = false;
        let fire = !step.shots.is_empty() || step.swing_started.is_some();
        let fired = ((net.fired as u64) << 1 | u64::from(fire)) as i64;
        let projectiles = matches!(def.delivery, Delivery::Projectile { .. });
        if server {
            let launch = if projectiles {
                Launch::Caller
            } else {
                Launch::Spawn
            };
            let hitscan = matches!(def.delivery, Delivery::Hitscan { .. });
            // Projectiles aim in the shooter's view too (NETC-07), and a swing is swept in it
            // while its window is open (GAME-86).
            let swings = w
                .swing
                .is_some_and(|sw| swing_is_open(world, &def.delivery, pawn, &sw));
            let (view, shot) = if swings {
                server_hitscan_view(world, pawn, cx, Rewinds::Swing)
            } else if step.shots.is_empty() {
                (None, None)
            } else if hitscan {
                server_hitscan_view(world, pawn, cx, Rewinds::Hitscan)
            } else if projectiles {
                server_hitscan_view(world, pawn, cx, Rewinds::Projectile)
            } else {
                (None, None)
            };
            server_shot = shot;
            // The weapon's fire bucket (ACHT-02): a shot that overdraws it is the server's own
            // fault, refused here so it does no damage, and its claim is rejected below.
            let overdrawn = spend_fire(world, e, binding.def, &step, cx.tick);
            if !overdrawn.is_empty() {
                step.shots.retain(|s| !overdrawn.contains(&s.shot_seq));
            }
            let rewound = view.is_some();
            if let Some(view) = view {
                world.insert_resource(view);
            }
            // A client's shots are traced on the record, to judge its hit claims.
            let judge = hitscan && !step.shots.is_empty() && client_owner(world, pawn).is_some();
            if judge {
                world.insert_resource(HitscanTraces::default());
            }
            // A client's swing is judged as it runs (NETC-49): its damaging sweeps are read from
            // the impacts it sent, which the world's events show a tick later.
            let melee_by = matches!(def.delivery, Delivery::Melee { .. })
                .then(|| client_owner(world, pawn))
                .flatten();
            if melee_by.is_some()
                && let Some(seq) = crate::outcome::open_swing_of(world, e)
            {
                crate::outcome::swing_hits_from_impacts(world, (e, seq));
                crate::outcome::send_swing(world, e, cx.tick, true);
            }
            if let (Some(conn), Some(seq), Delivery::Melee { swing_secs, .. }) =
                (melee_by, step.swing_started, def.delivery)
            {
                let length = ticks_for(swing_secs, clock.tick_dt);
                crate::outcome::open_swing(world, (e, conn, binding.slot), (seq, length), cx.tick);
            }
            apply_weapon_step_with(world, e, &mut w, library, &step, launch);
            rewound_view = rewound;
            if melee_by.is_some() && w.swing.is_none() {
                crate::outcome::swing_ended(world, e);
            }
            if judge {
                let traces = world.remove_resource::<HitscanTraces>().unwrap_or_default();
                send_fire_outcome(world, (e, pawn, binding.slot), &step, cx.tick, &traces.0);
                let used = matched.entry(pawn.to_bits()).or_default();
                judge_claims(
                    world,
                    cx,
                    (e, pawn, binding.slot),
                    &traces.0,
                    shot,
                    used,
                    late.as_deref_mut(),
                );
            }
            if !overdrawn.is_empty() {
                let used = matched.entry(pawn.to_bits()).or_default();
                reject_overdrawn(
                    world,
                    cx,
                    (e, pawn, binding.slot),
                    &overdrawn,
                    used,
                    late.as_deref_mut(),
                );
            }
        } else {
            predict_fire(world, e, &w, def, &step, binding.slot, cx);
            // What the swing meets is shown at once, where it is drawn; whom it hurts is the
            // server's to say (GAME-86).
            if let Some(swing) = w.swing {
                let shown =
                    cx.first_time_predicted && swing_is_open(world, &def.delivery, pawn, &swing);
                let drawn = shown.then(|| DrawnBodies::of(world, pawn));
                let hits = drawn
                    .as_ref()
                    .map_or(SwingHits::Unswept, SwingHits::Cosmetic);
                w.swing = run_swing(world, library, (id, e, pawn), swing, hits);
            }
        }
        if projectiles && !step.shots.is_empty() {
            // The server's projectile class (ACHT-03), else the weapon's.
            let class = world
                .resource::<crate::projectile::NetProjectileClass>()
                .map(|c| c.0)
                .or_else(|| {
                    world
                        .get::<euc_replication::NetReplicate>(e)
                        .map(|r| r.class)
                })
                .filter(|_| server);
            // How far a client's projectile is rewound for its whole flight (NETC-07): from the
            // newest recorded tick when it steps (after this tick's physics) back to the view.
            let rewind = server_shot
                .filter(ShotView::rewinds)
                .filter(|_| client_owner(world, pawn).is_some())
                .map(|s| (cx.tick as f64 - s.view.as_ticks_f64()).max(0.0));
            let drawn = (!server).then(|| DrawnBodies::of(world, pawn));
            let launched = crate::projectile::launch_projectiles(
                world,
                cx,
                (e, &w),
                (&step, binding.slot),
                library,
                (class, rewind, drawn.as_ref()),
            );
            // A client's projectile fire event is judged as its projectiles land (NETC-49).
            if server
                && let Some(conn) = client_owner(world, pawn)
                && let (Some(first), Some(last)) = (step.shots.first(), step.shots.last())
                && let Delivery::Projectile { lifetime_s, .. } = def.delivery
            {
                let lifetime = ticks_for(lifetime_s, clock.tick_dt);
                crate::outcome::open_projectiles(
                    world,
                    (e, conn, binding.slot),
                    (first.shot_seq, last.shot_seq),
                    (launched, lifetime),
                    cx.tick,
                );
            }
        }
        if rewound_view {
            world.remove_resource::<HitscanView>();
        }
        if let Some(seat) = from {
            seat.leave(world, pawn);
        }
        let stored = NetWeapon::capture(&w, fired);
        let _ = world.insert(e, stored);
        let w = keep_swing(stored.load(id, pawn, seed.seed as u64), Some(&w));
        let _ = world.insert(e, w);
        let _ = world.insert(
            pawn,
            euc_gameplay::ViewKick {
                pitch_deg: w.recoil.pitch_deg,
                yaw_deg: w.recoil.yaw_deg,
            },
        );
    }
    if server {
        count_unmatched(world, cx, &pawns, &matched);
    }
    if let Some(mut late) = late {
        late.settle(world, cx.server_inputs(), cx.tick);
        LateClaimSlot::put(world, late);
    }
}

/// Spends `weapon`'s [`FireBucket`] once per shot of `step` at server tick `tick`, against the
/// fire limits of weapon def `def`, and returns the shot numbers that overdrew it. A weapon with
/// no limits is not judged (the match start reports the gap), but its shot is noted.
fn spend_fire(
    world: &mut World,
    weapon: Entity,
    def: u32,
    step: &WeaponStep,
    tick: u64,
) -> Vec<u32> {
    if step.shots.is_empty() {
        return Vec::new();
    }
    let limits = world
        .resource::<ValidationLimits>()
        .and_then(|l| Some((*l.fire(def)?, l.tick_hz())));
    let mut bucket = world.get::<FireBucket>(weapon).copied().unwrap_or_default();
    let mut over = Vec::new();
    match limits {
        Some((limits, hz)) => {
            for s in &step.shots {
                if !bucket.spend(&limits, tick, hz) {
                    over.push(s.shot_seq);
                }
            }
        }
        // No limits to judge against: the shot is still noted, so the shooter is heard
        // (ACHT-03).
        None => bucket.note_shot(tick),
    }
    let _ = world.insert(weapon, bucket);
    match world.resource_mut::<ServerRecord>() {
        Some(index) => index.add_weapon(weapon),
        None => {
            let mut index = ServerRecord::default();
            index.add_weapon(weapon);
            world.insert_resource(index);
        }
    }
    over
}

/// Rejects a client's claims on shots that overdrew their weapon's bucket
/// (`HitRejectReason::FireRate`): the shot was refused, so the claim is judged and counted, not
/// left unmatched.
fn reject_overdrawn(
    world: &mut World,
    cx: &PredictionContext<'_>,
    (weapon, pawn, slot): (Entity, Entity, u8),
    overdrawn: &[u32],
    used: &mut [bool; MAX_CLAIMS_PER_FRAME],
    mut late: Option<&mut LateClaimBook>,
) {
    let Some(conn) = client_owner(world, pawn) else {
        return;
    };
    let claims = cx.hit_claims(world, pawn);
    let Some(mut lag) = world.remove_resource::<LagCompensator>() else {
        return;
    };
    for &seq in overdrawn {
        let found = claims
            .iter()
            .enumerate()
            .find(|(i, c)| !used[*i] && c.slot == slot && c.shot == seq as u8);
        // A late claim on an overdrawn shot is `Rejected(FireRate)` too (NETC-25 PR 2).
        if let Some(late) = late.as_deref_mut() {
            let kind = Some(crate::late::Kind::Overdrawn);
            late.fired(conn, cx.tick, (weapon, slot, seq), found.is_some(), kind);
        }
        let Some((i, claim)) = found else {
            continue;
        };
        used[i] = true;
        let verdict = HitVerdict::Rejected(HitRejectReason::FireRate);
        lag.note_verdict(conn, &verdict, ViewCheck::Accepted);
        world.send_event(HitResolved {
            shooter: conn,
            weapon,
            shot_seq: seq,
            claim: *claim,
            verdict,
            rewind_ms: 0.0,
            late_by_ticks: 0,
            trace: None,
        });
    }
    world.insert_resource(lag);
}

/// The connection of the remote client that owns `pawn`: its `Owner`, unless that is one of the
/// server's own seats (BEH-10). A seat's bot sends no view time and no claims, so its shots are
/// the server's live trace, as for a pawn no client owns, with no live-fallback count, and it is
/// never judged for claims.
pub(crate) fn client_owner(world: &World, pawn: Entity) -> Option<euc_transport::ConnectionId> {
    world
        .get::<euc_replication::Owner>(pawn)
        .map(|o| o.0)
        .filter(|c| !c.is_local_seat())
}

/// The server's count of each client's claims this tick that matched no shot it fired.
fn count_unmatched(
    world: &mut World,
    cx: &PredictionContext<'_>,
    pawns: &[Entity],
    matched: &std::collections::BTreeMap<u64, [bool; MAX_CLAIMS_PER_FRAME]>,
) {
    let Some(mut lag) = world.remove_resource::<LagCompensator>() else {
        return;
    };
    for &pawn in pawns {
        let claims = cx.hit_claims(world, pawn).len();
        if claims == 0 {
            continue;
        }
        let Some(conn) = client_owner(world, pawn) else {
            continue;
        };
        let used = matched
            .get(&pawn.to_bits())
            .map_or(0, |u| u[..claims].iter().filter(|&&m| m).count());
        if claims > used {
            lag.note_unmatched(conn, (claims - used) as u64);
        }
    }
    world.insert_resource(lag);
}

/// What a server rewinds the world for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rewinds {
    Hitscan,
    Projectile,
    /// One tick of an open swing. The swing's start, not each of these ticks, is its shot.
    Swing,
}

/// The server's view for a client's hitscan shots on `tick` (NETC-06): the world rewound to the
/// view time its input carried, as the lag compensator checked it (clamped, estimated, or held
/// at the window's oldest tick), with that check. `None` (the live world) for a pawn no client
/// owns (the host's, a bot's, a server seat's), and, counted as a live fallback, before the connection's view
/// times have warmed up or when no rewound view could be built. A view refused as degraded
/// (ACHT-17) returns the shot with `ViewCheck::Degraded`.
fn server_hitscan_view(
    world: &mut World,
    pawn: Entity,
    cx: &PredictionContext<'_>,
    rewinds: Rewinds,
) -> (Option<HitscanView>, Option<ShotView>) {
    let Some(conn) = client_owner(world, pawn) else {
        return (None, None);
    };
    let Some(mut lag) = world.remove_resource::<LagCompensator>() else {
        return (None, None);
    };
    let shot = cx.shot_view(world, pawn);
    if let Some(shot) = &shot
        && rewinds != Rewinds::Swing
    {
        lag.note_shot(conn, shot);
    }
    // NETC-19: a scenario run times the rewound view; wall time that only its report reads.
    #[cfg(feature = "tools")]
    #[allow(clippy::disallowed_methods)]
    let timed = world
        .resource::<crate::hitreg::RewindTimings>()
        .map(|_| std::time::Instant::now());
    let mut shot = shot;
    let view = match shot.filter(ShotView::rewinds) {
        Some(s) => match world.resource::<PhysicsWorld>() {
            Some(physics) => match lag.view_at(physics, cx.tick, s.view) {
                Ok(v) => Some(v),
                // ACHT-17: a view that would miss a static dropped from physics' window is not
                // judged through: the shot traces the live world, and its claim is counted as
                // degraded, out of agreement.
                Err(euc_netcode::NetcodeError::DegradedView { .. }) => {
                    shot = Some(s.degraded());
                    None
                }
                Err(_) => None,
            },
            None => None,
        },
        None => None,
    };
    let view = view.map(|v| HitscanView {
        owner: pawn,
        query: Some(SceneQuery::clone(&v)),
        cover: None,
    });
    if view.is_none() && rewinds != Rewinds::Swing {
        lag.note_live_fallback();
    }
    #[cfg(feature = "tools")]
    if let (Some(started), true) = (timed, view.is_some())
        && let Some(timings) = world.resource_mut::<crate::hitreg::RewindTimings>()
    {
        // A tools-only wall-time measurement of the rewind; it never steers the simulation.
        #[allow(clippy::disallowed_methods)]
        timings.push(started.elapsed().as_nanos() as u64);
    }
    // The cover rule, for a shot or a swing rewound further than the grace (NETC-07).
    let back = shot
        .filter(ShotView::rewinds)
        .map(|s| cx.tick as f64 - 1.0 - s.view.as_ticks_f64());
    let covers = rewinds != Rewinds::Projectile && back.is_some_and(|b| lag.cover_applies(b));
    world.insert_resource(lag);
    let view = view.map(|mut v| {
        if covers {
            v.cover = crate::cover::cover_now(world).map(crate::cover::cover_test);
        }
        v
    });
    (view, shot)
}

/// What a hitscan hit on `hit` counts as for a hit claim: the replicated entity it hit (a
/// hit-zone collider's owner) and the zone. `None` for the world, or anything not replicated.
/// Whether the entity takes damage is the server's business: a client's copy has no
/// `DamageTaker`.
pub(crate) fn claim_target(world: &World, hit: Option<Entity>) -> Option<(NetEntity, u8)> {
    let hit = hit?;
    let (owner, zone) = match world.get::<euc_gameplay::HitZoneCollider>(hit) {
        Some(z) => (z.owner, z.zone),
        None => (hit, euc_gameplay::HitZone::Body),
    };
    Some((world.get::<NetId>(owner)?.0, zone as u8))
}

/// How good a hit a zone is, for a hit confirm's best zone (NETC-32): a head first.
pub(crate) fn zone_rank(zone: u8) -> u8 {
    use euc_gameplay::HitZone;
    match zone {
        z if z == HitZone::Head as u8 => 4,
        z if z == HitZone::Torso as u8 => 3,
        z if z == HitZone::Body as u8 => 2,
        z if z == HitZone::Arm as u8 => 1,
        _ => 0,
    }
}

/// The server's word on a client's fire event (NETC-32): weapon `weapon`'s shots this tick,
/// with each pellet whose damage the server's own trace applied (a replicated target hit and
/// not refused by cover). Netcode turns it into the shooter's hit confirm.
fn send_fire_outcome(
    world: &mut World,
    (weapon, pawn, slot): (Entity, Entity, u8),
    step: &WeaponStep,
    tick: u64,
    traces: &[HitscanTrace],
) {
    let (Some(conn), Some(first)) = (client_owner(world, pawn), step.shots.first()) else {
        return;
    };
    let mut hits = euc_netcode::FireHits::default();
    for t in traces.iter().filter(|t| t.weapon == weapon && !t.covered) {
        if let Some((target, zone)) = claim_target(world, t.hit.and_then(|h| h.entity)) {
            let _ = hits.push(euc_netcode::FireHit {
                target,
                zone,
                rank: zone_rank(zone),
            });
        }
    }
    world.send_event(euc_netcode::FireOutcome {
        shooter: conn,
        slot,
        first_seq: first.shot_seq,
        tick,
        hits,
    });
}

/// A shot's origin less its shooter's position, as a claim carries it.
fn claim_origin(world: &World, pawn: Entity, origin: WorldPos) -> Option<[i16; 3]> {
    let feet = world.get::<WorldTransform>(pawn)?.position;
    let d = origin.relative_to(feet);
    Some(ShotClaim::origin_from_m([d.x, d.y, d.z]))
}

/// The server's verdicts on a client's hit claims for one weapon's firing step (NETC-06): each
/// shot's first pellet as the server traced it, against the claim with its slot and shot number
/// in the tick's input, judged once (a frame resent for loss arrives in the buffer once, and a
/// claim matches one shot). A shot with no claim is counted, with no event. Damage was already
/// applied from the server's own trace.
fn judge_claims(
    world: &mut World,
    cx: &PredictionContext<'_>,
    (weapon, pawn, slot): (Entity, Entity, u8),
    traces: &[HitscanTrace],
    shot: Option<ShotView>,
    used: &mut [bool; MAX_CLAIMS_PER_FRAME],
    mut late: Option<&mut LateClaimBook>,
) {
    let Some(conn) = client_owner(world, pawn) else {
        return;
    };
    let claims = cx.hit_claims(world, pawn);
    let Some(mut lag) = world.remove_resource::<LagCompensator>() else {
        return;
    };
    let tolerance = lag.config().claim_origin_tolerance_cm;
    let hz = f64::from(lag.config().tick_hz.max(1));
    let check = shot.map_or(ViewCheck::Missing, |s| s.check);
    // From the newest recorded tick (the one before this) back to the view.
    let rewind_ms = shot.filter(ShotView::rewinds).map_or(0.0, |s| {
        ((cx.tick as f64 - 1.0 - s.view.as_ticks_f64()).max(0.0) * 1000.0 / hz) as f32
    });
    // The time the shots' rewound view stood at, for anti-cheat's re-trace (ACHT-05).
    let view_time = shot.filter(ShotView::rewinds).and_then(|s| {
        let physics = world.resource::<PhysicsWorld>()?;
        LagCompensator::rewound_time(physics, cx.tick, s.view)
    });
    let layers = euc_gameplay_weapons::bullet_filter().layers;
    let through = crate::seat_shot::through(world, pawn);
    let crowded = through.is_none();
    if crowded {
        lag.note_untraced();
    }
    let through = through.unwrap_or_default();
    for t in traces
        .iter()
        .filter(|t| t.weapon == weapon && t.pellet == 0)
    {
        let found = claims
            .iter()
            .enumerate()
            .find(|(i, c)| !used[*i] && c.slot == slot && c.shot == t.shot_seq as u8);
        let server = claim_target(world, t.hit.and_then(|h| h.entity));
        // A shooter with no position cannot be checked: its claim's origin is refused.
        let origin_cm = claim_origin(world, pawn, t.origin).unwrap_or([MAX_ORIGIN_CM; 3]);
        // The trace a confirmed hit carries, where the trace hit an entity in a rewound view.
        let hit_trace = match (view_time.filter(|_| !crowded), t.hit) {
            (
                Some(view),
                Some(euc_gameplay_weapons::ShotHit {
                    position,
                    entity: Some(target),
                    ..
                }),
            ) => Some(HitTrace {
                view,
                origin: t.origin,
                end: position,
                shooter: pawn,
                // The pawn, for a hit on one of its hit zones.
                target: world
                    .get::<euc_gameplay::HitZoneCollider>(target)
                    .map_or(target, |z| z.owner),
                through,
                layers,
            }),
            _ => None,
        };
        let Some((i, claim)) = found else {
            lag.note_unclaimed_shot(conn, cx.tick, t.shot_seq, server.is_some());
            // Everything the on-time verdict would read, for a late claim (NETC-25 PR 2).
            if let Some(late) = late.as_deref_mut() {
                let stored = crate::late::Stored {
                    server,
                    origin_cm,
                    check,
                    covered: t.covered,
                    rewind_ms,
                    tolerance_cm: tolerance,
                    trace: hit_trace,
                };
                let kind = Some(crate::late::Kind::Traced(stored));
                late.fired(conn, cx.tick, (weapon, slot, t.shot_seq), false, kind);
            }
            continue;
        };
        used[i] = true;
        if let Some(late) = late.as_deref_mut() {
            late.fired(conn, cx.tick, (weapon, slot, t.shot_seq), true, None);
        }
        let verdict = if t.covered {
            HitVerdict::Rejected(HitRejectReason::TargetInCover)
        } else {
            HitVerdict::judge(claim, server, origin_cm, check, tolerance)
        };
        lag.note_verdict(conn, &verdict, check);
        let judged = matches!(
            verdict,
            HitVerdict::Confirmed { .. } | HitVerdict::Adjusted { .. }
        );
        let trace = hit_trace.filter(|_| judged);
        world.send_event(HitResolved {
            shooter: conn,
            weapon,
            shot_seq: t.shot_seq,
            claim: *claim,
            verdict,
            rewind_ms,
            late_by_ticks: 0,
            trace,
        });
    }
    world.insert_resource(lag);
}

/// A client's side of one weapon tick: on the tick's first prediction, the shots' cosmetic
/// events, their ledger entry and hit claims; in a resimulation, only the ledger's note that the
/// key fired again. No damage, reserve or projectile.
fn predict_fire(
    world: &mut World,
    e: Entity,
    w: &Weapon,
    def: &euc_gameplay_weapons::WeaponDef,
    step: &WeaponStep,
    slot: u8,
    cx: &PredictionContext<'_>,
) {
    let first = cx.first_time_predicted;
    if first {
        if step.reload_started {
            world.send_event(WeaponEvent::ReloadStarted { weapon: e });
        }
        if step.reloaded.is_some() {
            world.send_event(WeaponEvent::Reloaded {
                weapon: e,
                ammo_in_mag: w.ammo_in_mag,
            });
        }
        if step.dry_fire {
            world.send_event(WeaponEvent::DryFire { weapon: e });
        }
    }
    let key = PredictionKey::shot(cx.tick, slot, 0);
    if let Some(seq) = step.swing_started {
        // A swing's start is its shot: one cosmetic effect under its key, no claim.
        let mut effects = 0;
        if first && let Some((origin, dir)) = look_from_eye(world, w.owner) {
            world.send_event(WeaponFired {
                weapon: e,
                owner: w.owner,
                shot_seq: seq,
                origin,
                dir,
                hit: None,
            });
            effects = 1;
        }
        ledger_fire(world, e, key, cx.tick, (seq, 1), effects);
        return;
    }
    let Some(first_shot) = step.shots.first() else {
        return;
    };
    let mut effects = 0;
    if first {
        // What the player sees: remote targets at their drawn poses, for the aim's target point
        // and the trace (NETC-06).
        let hitscan = matches!(def.delivery, Delivery::Hitscan { .. });
        let drawn = if hitscan {
            DrawnBodies::of(world, w.owner)
        } else {
            DrawnBodies::default()
        };
        for shot in &step.shots {
            let Some((origin, dir)) = pellet_line_in(world, w, shot, 0, hitscan.then_some(&drawn))
            else {
                continue;
            };
            let hit = match def.delivery {
                Delivery::Hitscan { range_m } => {
                    trace_hitscan_drawn_in(world, w.owner, &drawn, origin, dir, range_m)
                }
                _ => None,
            };
            if hitscan
                && let Some(origin_cm) = claim_origin(world, w.owner, origin)
                && claim_allowed(world, e, cx.tick, shot.shot_seq)
            {
                let target = claim_target(world, hit.and_then(|h| h.entity));
                let claim = ShotClaim {
                    slot,
                    shot: shot.shot_seq as u8,
                    target: target.map(|(t, _)| t),
                    zone: target.map_or(0, |(_, z)| z),
                    origin_cm,
                };
                if let Some(out) = world.resource_mut::<ClaimOutbox>() {
                    out.push(claim);
                }
            }
            world.send_event(WeaponFired {
                weapon: e,
                owner: w.owner,
                shot_seq: shot.shot_seq,
                origin,
                dir,
                hit,
            });
            effects += 1;
            // A hitscan shot's claim; a projectile's hit is its own (NETC-07).
            if matches!(def.delivery, Delivery::Hitscan { .. })
                && let Some(claims) = world.resource_mut::<HitClaims>()
            {
                claims.0.push(HitClaim {
                    key,
                    weapon: e,
                    tick: cx.tick,
                    shot_seq: shot.shot_seq,
                    origin,
                    dir,
                    target: hit.and_then(|h| h.entity),
                });
            }
        }
    }
    let shots = step.shots.len() as u32;
    ledger_fire(
        world,
        e,
        key,
        cx.tick,
        (first_shot.shot_seq, shots),
        effects,
    );
}

/// Whether a first-time claim of `weapon`'s shot on `tick` is made (NETC-44, H9): yes without a
/// ledger.
fn claim_allowed(world: &mut World, weapon: Entity, tick: u64, shot_seq: u32) -> bool {
    world
        .resource_mut::<PredictedEffects>()
        .is_none_or(|l| l.claim_allowed(weapon, tick, shot_seq))
}

/// Why [`make_networked_weapon`] refused a weapon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetWeaponError {
    /// The slot is past [`MAX_WEAPON_SLOT`].
    Slot(u8),
    /// The entity has no `Weapon`, or the world no `WeaponLibrary` holding its def.
    NoWeapon,
    /// More projectiles in one tick than a key's 5 pellet bits hold: pellets times the shots
    /// one tick can fire is past 32.
    Pellets(u32),
    /// The world refused a component (the entity is gone).
    Insert,
}

impl std::fmt::Display for NetWeaponError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Slot(slot) => write!(f, "weapon slot {slot} is past {MAX_WEAPON_SLOT}"),
            Self::NoWeapon => f.write_str("not a weapon with a def in the WeaponLibrary"),
            Self::Pellets(n) => write!(
                f,
                "{n} projectiles in one tick, past the {} a tick's keys hold",
                u32::from(MAX_PELLET) + 1
            ),
            Self::Insert => f.write_str("the weapon entity refused a component"),
        }
    }
}

impl std::error::Error for NetWeaponError {}

/// Makes `weapon` (a [`Weapon`] carried by the networked `pawn`) a networked weapon in `slot`
/// (0 to 6), of replication class `class`, on the server: its seed and fire state mirrored, and
/// the pawn given a [`NetLoadout`] (its `ActiveWeapon`'s slot) if it has none. Its `Owner`
/// follows the pawn's from `gameplay_net.hand_over`. A projectile weapon whose pellets in one
/// tick could pass 32 is refused with [`NetWeaponError::Pellets`]: each needs its own key.
pub fn make_networked_weapon(
    world: &mut World,
    weapon: Entity,
    pawn: Entity,
    slot: u8,
    class: euc_replication::NetClass,
) -> Result<(), NetWeaponError> {
    if slot > MAX_WEAPON_SLOT {
        return Err(NetWeaponError::Slot(slot));
    }
    let w = world
        .get::<Weapon>(weapon)
        .copied()
        .ok_or(NetWeaponError::NoWeapon)?;
    let def = world
        .resource::<WeaponLibrary>()
        .and_then(|l| l.get(w.def))
        .ok_or(NetWeaponError::NoWeapon)?;
    if let Delivery::Projectile { .. } = def.delivery {
        let dt = world
            .resource::<euc_gameplay::GameplayClock>()
            .copied()
            .unwrap_or_default()
            .tick_dt;
        // The shots one tick can fire: one, plus one per whole interval the tick spans.
        let per_tick = (dt / def.shot_interval()).floor() as u32 + 1;
        let n = per_tick.saturating_mul(u32::from(def.pellets.max(1)));
        if n > u32::from(MAX_PELLET) + 1 {
            return Err(NetWeaponError::Pellets(n));
        }
    }
    let ins = |r: Result<(), euc_ecs::EcsError>| r.map_err(|_| NetWeaponError::Insert);
    ins(world.insert(weapon, NetWeaponOf { pawn, slot }))?;
    ins(world.insert(
        weapon,
        NetWeaponSeed {
            seed: w.seed as i64,
        },
    ))?;
    ins(world.insert(weapon, NetWeapon::capture(&w, 0)))?;
    // Hidden with its carrier from the first send (REPL-26); `publish_interest` keeps it on
    // `Weapon::owner` after.
    ins(world.insert(weapon, euc_replication::NetRelevancyParent(w.owner)))?;
    if world.get::<ActiveWeapon>(pawn) == Some(&ActiveWeapon(weapon))
        || world.get::<NetLoadout>(pawn).is_none()
    {
        ins(world.insert(pawn, NetLoadout { active: slot }))?;
    }
    ins(world.insert(
        weapon,
        euc_replication::NetReplicate {
            class,
            template: None,
        },
    ))
}

/// The server's half of `gameplay_net.hand_over` for weapons: a weapon's `Owner` and `HostOwned`
/// follow its pawn's, and its `ExternalStep` its own ownership, its mirrors captured when it
/// gains it.
pub(crate) fn hand_over_weapons(world: &mut World) {
    let mut weapons: Vec<(Entity, NetWeaponOf)> = world
        .query::<(Entity, &NetWeaponOf)>()
        .iter(world)
        .map(|(e, of)| (e, *of))
        .collect();
    weapons.sort_unstable_by_key(|(e, _)| e.to_bits());
    for (e, of) in weapons {
        let owner = world.get::<euc_replication::Owner>(of.pawn).copied();
        if world.get::<euc_replication::Owner>(e).copied() != owner {
            match owner {
                Some(o) => {
                    let _ = world.insert(e, o);
                }
                None => {
                    let _ = world.remove::<euc_replication::Owner>(e);
                }
            }
        }
        let host = world.get::<euc_netcode::HostOwned>(of.pawn).is_some();
        if host != world.get::<euc_netcode::HostOwned>(e).is_some() {
            if host {
                let _ = world.insert(e, euc_netcode::HostOwned);
            } else {
                let _ = world.remove::<euc_netcode::HostOwned>(e);
            }
        }
        let owned = owner.is_some() || host;
        let external = world.get::<euc_gameplay::ExternalStep>(e).is_some();
        if owned && !external {
            if let Some(w) = world.get::<Weapon>(e).copied() {
                let _ = world.insert(e, NetWeapon::capture(&w, 0));
            }
            if let Some(slot) = active_slot(world, of.pawn) {
                let _ = world.insert(of.pawn, NetLoadout { active: slot });
            }
            let _ = world.insert(e, euc_gameplay::ExternalStep);
        } else if !owned && external {
            let _ = world.remove::<euc_gameplay::ExternalStep>(e);
        }
    }
}

/// The slot of `pawn`'s `ActiveWeapon`, on the server.
fn active_slot(world: &World, pawn: Entity) -> Option<u8> {
    let weapon = world.get::<ActiveWeapon>(pawn)?.0;
    world.get::<NetWeaponOf>(weapon).map(|of| of.slot)
}

/// The server's weapon publishing: each weapon's binding once its pawn has a `NetEntity`, and an
/// unowned pawn's `NetLoadout` from its `ActiveWeapon`.
pub(crate) fn publish_weapons(world: &mut World) {
    let mut weapons: Vec<(Entity, NetWeaponOf)> = world
        .query::<(Entity, &NetWeaponOf)>()
        .iter(world)
        .map(|(e, of)| (e, *of))
        .collect();
    weapons.sort_unstable_by_key(|(e, _)| e.to_bits());
    for (e, of) in weapons {
        let (Some(net), Some(w)) = (
            world.get::<NetId>(of.pawn).map(|id| id.0),
            world.get::<Weapon>(e).copied(),
        ) else {
            continue;
        };
        let binding = NetWeaponBinding {
            pawn: net,
            slot: of.slot,
            def: w.def.0,
        };
        if world.get::<NetWeaponBinding>(e) != Some(&binding) {
            let _ = world.insert(e, binding);
        }
        if world.get::<euc_gameplay::ExternalStep>(e).is_none()
            && let Some(slot) = active_slot(world, of.pawn)
            && world.get::<NetLoadout>(of.pawn).map(|l| l.active) != Some(slot)
        {
            let _ = world.insert(of.pawn, NetLoadout { active: slot });
        }
    }
}

/// A client's weapon following: a replicated weapon gets its `Weapon` (from its mirrors and the
/// library) and `ExternalStep` once its pawn is here, and a pawn it does not predict gets the
/// `ActiveWeapon` its `NetLoadout` names.
pub(crate) fn follow_weapons(world: &mut World) {
    let Some(library) = world.remove_resource::<WeaponLibrary>() else {
        return;
    };
    follow_weapons_with(world, &library);
    world.insert_resource(library);
}

fn follow_weapons_with(world: &mut World, library: &WeaponLibrary) {
    let mut weapons: Vec<(Entity, NetWeaponBinding)> = world
        .query::<(Entity, &NetWeaponBinding)>()
        .iter(world)
        .map(|(e, b)| (e, *b))
        .collect();
    weapons.sort_unstable_by_key(|(e, _)| e.to_bits());
    for (e, binding) in weapons {
        if world.get::<Weapon>(e).is_some() {
            // A replicated weapon is never stepped by `gameplay.weapons` on a client. A rollback
            // to a tick from before the weapon arrived restores its carried `ExternalStep` as
            // absent, which would let the offline step fire it (GAME-41: in spatial relevancy a
            // weapon can arrive inside the rewind window).
            if world.get::<euc_gameplay::ExternalStep>(e).is_none() {
                let _ = world.insert(e, euc_gameplay::ExternalStep);
            }
            continue;
        }
        let Some(pawn) = pawn_of(world, binding.pawn) else {
            continue;
        };
        let id = WeaponId(binding.def);
        if library.get(id).is_none() {
            continue;
        }
        let seed = world.get::<NetWeaponSeed>(e).map_or(0, |s| s.seed as u64);
        let w = match world.get::<NetWeapon>(e) {
            Some(net) => net.load(id, pawn, seed),
            None => Weapon::new(id, pawn, library).with_seed(seed),
        };
        let _ = world.insert(e, w);
        let _ = world.insert(e, euc_gameplay::ExternalStep);
    }
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, With<NetLoadout>>()
        .iter(world)
        .filter(|e| world.get::<Predicted>(*e).is_none())
        .collect();
    pawns.sort_unstable_by_key(|e| e.to_bits());
    let slots = WeaponSlots::of(world);
    for pawn in pawns {
        let Some(active) = world.get::<NetLoadout>(pawn).map(|l| l.active) else {
            continue;
        };
        if let Some(weapon) = slots.get(world, pawn, active)
            && world.get::<ActiveWeapon>(pawn) != Some(&ActiveWeapon(weapon))
        {
            let _ = world.insert(pawn, ActiveWeapon(weapon));
        }
    }
    world.insert_resource(slots);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::RangeInclusive;

    #[test]
    fn a_shot_key_packs_its_tick_slot_and_pellet() {
        let key = PredictionKey::shot(1_000_123, 6, 31);
        assert_eq!(key.unpack(), (1_000_123, 6, 31));
        assert_eq!(key.0, SpawnKey::pack(1_000_123, 6 << 5 | 31));
        assert_eq!(PredictionKey::shot(5, 2, 0).unpack(), (5, 2, 0));
        assert_ne!(PredictionKey::shot(5, 2, 0), PredictionKey::shot(5, 1, 0));
    }

    #[test]
    #[should_panic(expected = "weapon slot")]
    #[cfg(debug_assertions)]
    fn slot_seven_is_reserved() {
        let _ = PredictionKey::shot(1, 7, 0);
    }

    #[test]
    fn zero_recoil_stays_zero_and_a_weapon_round_trips() {
        let lib = WeaponLibrary::new();
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let mut w = Weapon::new(WeaponId(0), world.spawn(), &lib).with_seed(9);
        w.ammo_in_mag = 12;
        w.shot_seq = 40;
        w.cooldown = -0.003;
        w.recoil.spray_index = 3;
        let net = NetWeapon::capture(&w, 0b101);
        assert_eq!(
            (net.recoil_pitch, net.recoil_yaw, net.bloom),
            (0.0, 0.0, 0.0)
        );
        let back = net.load(w.def, w.owner, 9);
        assert_eq!(back, w);
        w.recoil.pitch_deg = 70.0;
        w.recoil.yaw_deg = 1.3;
        let net = NetWeapon::capture(&w, 0);
        assert_eq!(net.recoil_pitch, 70.0, "out of range stays exact");
        assert_eq!(net.recoil_yaw, 1.3, "stored exact (REPL-25)");
    }

    /// A key of `weapon` on `tick` for shots `seq..seq + shots`, in `state`.
    fn key(weapon: Entity, tick: u64, seq: u32, shots: u32, state: KeyState) -> PredictedShot {
        PredictedShot {
            key: PredictionKey::shot(tick, 0, 0),
            weapon,
            tick,
            shot_seq: seq,
            shots,
            effects: 1,
            state,
            resim_first: false,
            seen: true,
            recorded: false,
        }
    }

    fn two_weapons() -> (Entity, Entity) {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        (world.spawn(), world.spawn())
    }

    /// H9: a pending or confirmed key of the weapon on another tick holds its number back; a
    /// rejected one, another weapon's, or one on the claim's own tick does not.
    #[test]
    fn a_fired_number_is_claimed_once() {
        let (a, b) = two_weapons();
        for state in [KeyState::Pending, KeyState::Confirmed] {
            let mut l = PredictedEffects::default();
            l.shots.push(key(a, 10, 5, 1, state));
            assert!(!l.claim_allowed(a, 14, 5), "{state:?}");
            assert_eq!(l.claims_suppressed, 1);
            assert!(l.claim_allowed(a, 10, 5), "{state:?}: the key's own tick");
            assert!(l.claim_allowed(a, 14, 6), "{state:?}: the next number");
            assert!(l.claim_allowed(b, 14, 5), "{state:?}: another weapon");
            assert_eq!(l.claims_suppressed, 1);
        }
        let mut l = PredictedEffects::default();
        l.shots.push(key(a, 10, 5, 1, KeyState::Rejected));
        assert!(
            l.claim_allowed(a, 14, 5),
            "a rejected key leaves its number free"
        );
        assert_eq!(l.claims_suppressed, 0);
    }

    /// H9: a key of several shots covers every number it fired, across the wrap too.
    #[test]
    fn a_multi_shot_key_covers_its_range() {
        let (a, _) = two_weapons();
        let mut l = PredictedEffects::default();
        l.shots.push(key(a, 10, 5, 3, KeyState::Pending));
        l.shots.push(key(a, 20, u32::MAX, 2, KeyState::Confirmed));
        let allowed: Vec<u32> = [3, 4, 5, 6, 7, 8, u32::MAX - 1, u32::MAX, 0, 1]
            .into_iter()
            .filter(|&n| l.claim_allowed(a, 30, n))
            .collect();
        assert_eq!(allowed, vec![3, 4, 8, u32::MAX - 1, 1]);
        assert_eq!(l.claims_suppressed, 5);
    }

    /// H9: a server counter below a number it confirmed at or before its tick means the counter
    /// started again; those keys go, so the new shots claim. A key after the state's tick, or
    /// one still pending, stays.
    #[test]
    fn a_reset_counter_frees_the_confirmed_numbers() {
        let (a, b) = two_weapons();
        let mut l = PredictedEffects::default();
        l.shots.push(key(a, 10, 5, 2, KeyState::Confirmed));
        l.shots.push(key(a, 12, 7, 1, KeyState::Pending));
        l.shots.push(key(a, 30, 9, 1, KeyState::Confirmed));
        l.shots.push(key(b, 10, 5, 1, KeyState::Confirmed));
        // The counter past every confirmed number: nothing goes.
        l.forget_reset(a, 20, 8);
        assert_eq!(l.shots.len(), 4);
        // Reset to 0 at tick 20: the confirmed key at tick 10 goes, the rest stay.
        l.forget_reset(a, 20, 0);
        let left: Vec<(Entity, u64)> = l.shots.iter().map(|s| (s.weapon, s.tick)).collect();
        assert_eq!(left, vec![(a, 12), (a, 30), (b, 10)]);
        assert!(l.claim_allowed(a, 21, 5));
        assert!(l.claim_allowed(a, 21, 6));
        assert!(!l.claim_allowed(b, 21, 5));
    }

    /// A client world with the ledger, the claims and one weapon.
    fn ledger_world() -> (World, Entity) {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        world.insert_resource(PredictedEffects::default());
        world.insert_resource(HitClaims::default());
        let weapon = world.spawn();
        let w = Weapon::new(WeaponId(0), weapon, &WeaponLibrary::new());
        world.insert(weapon, NetWeapon::capture(&w, 0)).unwrap();
        (world, weapon)
    }

    /// Predicts tick `tick` for the first time, firing `weapon` once at `seq` when `fire`.
    fn predict(world: &mut World, weapon: Entity, tick: u64, fire: Option<u32>) {
        ledger_begin(world, tick, true);
        if let Some(seq) = fire {
            ledger_fire(
                world,
                weapon,
                PredictionKey::shot(tick, 0, 0),
                tick,
                (seq, 1),
                1,
            );
        }
    }

    /// Re-simulates `ticks` after a rollback, firing `weapon` again at the ticks in `refire`.
    fn resimulate(world: &mut World, weapon: Entity, ticks: RangeInclusive<u64>, refire: &[u64]) {
        for t in ticks {
            ledger_begin(world, t, false);
            if refire.contains(&t) {
                ledger_fire(world, weapon, PredictionKey::shot(t, 0, 0), t, (5, 1), 0);
            }
        }
    }

    /// The weapon's state in the world after a reconcile: `fired` bits and `shot_seq`, used as
    /// `outcome` at `tick`.
    fn server_state(
        world: &mut World,
        weapon: Entity,
        fired: u64,
        shot_seq: u32,
        tick: u64,
        outcome: ServerStateOutcome,
    ) {
        let mut net = *world.get::<NetWeapon>(weapon).unwrap();
        net.fired = fired as i64;
        net.shot_seq = shot_seq;
        world.insert(weapon, net).unwrap();
        world
            .insert(weapon, ServerStateTick { tick, outcome })
            .unwrap();
    }

    fn state_of(world: &World, weapon: Entity, tick: u64) -> KeyState {
        world
            .resource::<PredictedEffects>()
            .unwrap()
            .get(weapon, PredictionKey::shot(tick, 0, 0))
            .unwrap()
            .state
    }

    #[test]
    fn rejected_fire_decided_by_server_bits() {
        // Two runs: the shot at tick 100, at or before the restored tick 102, is decided by the
        // server's bit for tick 100 (4 back from the newest tick, 104), either way.
        for (bit, want) in [(false, KeyState::Rejected), (true, KeyState::Confirmed)] {
            let (mut world, weapon) = ledger_world();
            predict(&mut world, weapon, 100, Some(5));
            for t in 101..=104 {
                predict(&mut world, weapon, t, None);
            }
            // The weapon mispredicted at 102: restored there and re-simulated to 104.
            resimulate(&mut world, weapon, 103..=104, &[]);
            let fired = if bit { 1 << 4 } else { 0 };
            server_state(
                &mut world,
                weapon,
                fired,
                6,
                102,
                ServerStateOutcome::Corrected,
            );
            predict(&mut world, weapon, 105, None);
            assert_eq!(state_of(&world, weapon, 100), want, "bit {bit}");
        }
    }

    #[test]
    fn rejection_survives_an_earlier_pawn_correction() {
        let (mut world, weapon) = ledger_world();
        for t in 100..=110 {
            predict(&mut world, weapon, t, (t == 105).then_some(5));
        }
        // The pawn mispredicted at 103, before the weapon's state at 107: the rollback restores
        // 103, and the resimulation, from the client's stale weapon state, fires 105 again. The
        // server's weapon state written at 107 says 105 never fired (bit 5 back from 110 clear).
        resimulate(&mut world, weapon, 104..=110, &[105]);
        server_state(&mut world, weapon, 0, 5, 107, ServerStateOutcome::Corrected);
        predict(&mut world, weapon, 111, None);
        // An empty schedule run makes this run's events readable.
        world.run_schedule();
        assert_eq!(state_of(&world, weapon, 105), KeyState::Rejected);
        assert_eq!(
            world.read_events::<PredictedFireCancelled>().len(),
            1,
            "its effect was cancelled"
        );
    }

    #[test]
    fn a_match_confirms_and_a_snap_reads_its_own_tick() {
        let (mut world, weapon) = ledger_world();
        predict(&mut world, weapon, 50, Some(1));
        for t in 51..=60 {
            predict(&mut world, weapon, t, None);
        }
        // A state that matched the prediction confirms without reading a bit.
        server_state(&mut world, weapon, 0, 2, 55, ServerStateOutcome::Matched);
        predict(&mut world, weapon, 61, None);
        assert_eq!(state_of(&world, weapon, 50), KeyState::Confirmed);
        // A snap leaves the world at the state's own tick, 72: bit 2 back is 70, bit 1 is 71.
        predict(&mut world, weapon, 70, Some(2));
        predict(&mut world, weapon, 71, Some(3));
        server_state(
            &mut world,
            weapon,
            0b100,
            3,
            72,
            ServerStateOutcome::Snapped,
        );
        predict(&mut world, weapon, 73, None);
        assert_eq!(state_of(&world, weapon, 70), KeyState::Confirmed);
        assert_eq!(state_of(&world, weapon, 71), KeyState::Rejected);
    }

    #[test]
    fn past_the_bits_the_server_shot_seq_decides() {
        for (server_seq, want) in [(3, KeyState::Rejected), (4, KeyState::Confirmed)] {
            let (mut world, weapon) = ledger_world();
            predict(&mut world, weapon, 10, Some(3));
            // A snapped state 90 ticks on: tick 10 is past the 64 bits.
            server_state(
                &mut world,
                weapon,
                u64::MAX,
                server_seq,
                100,
                ServerStateOutcome::Snapped,
            );
            predict(&mut world, weapon, 101, None);
            assert_eq!(
                state_of(&world, weapon, 10),
                want,
                "server shot_seq {server_seq}"
            );
        }
    }

    #[test]
    fn a_gone_weapon_and_a_stale_key_are_decided() {
        let (mut world, weapon) = ledger_world();
        predict(&mut world, weapon, 1, Some(0));
        world.remove::<NetWeapon>(weapon).unwrap();
        predict(&mut world, weapon, 2, None);
        assert_eq!(state_of(&world, weapon, 1), KeyState::Rejected);
        let (mut world, weapon) = ledger_world();
        predict(&mut world, weapon, 1, Some(0));
        // No state of the weapon ever arrives.
        predict(&mut world, weapon, 1 + LEDGER_TICKS, None);
        world.run_schedule();
        let ledger = world.resource::<PredictedEffects>().unwrap();
        assert!(ledger.shots.is_empty(), "decided and dropped");
        assert_eq!(world.read_events::<PredictedFireCancelled>().len(), 1);
    }

    #[test]
    fn ten_minutes_of_fire_keep_the_ledger_and_claims_bounded() {
        let (mut world, weapon) = ledger_world();
        let mut seq = 0;
        for t in 0..60 * 60 * 10 {
            let fire = (t % 6 == 0).then(|| {
                seq += 1;
                seq
            });
            predict(&mut world, weapon, t, fire);
            if fire.is_some() {
                let claim = HitClaim {
                    key: PredictionKey::shot(t, 0, 0),
                    weapon,
                    tick: t,
                    shot_seq: seq,
                    origin: WorldPos::default(),
                    dir: Vec3::ZERO,
                    target: None,
                };
                world.resource_mut::<HitClaims>().unwrap().0.push(claim);
            }
            if t % 10 == 0 && t > 3 {
                server_state(
                    &mut world,
                    weapon,
                    0,
                    seq,
                    t - 3,
                    ServerStateOutcome::Matched,
                );
            }
        }
        let bound = (LEDGER_TICKS / 6 + 1) as usize;
        assert!(world.resource::<PredictedEffects>().unwrap().shots.len() <= bound);
        assert!(world.resource::<HitClaims>().unwrap().0.len() <= bound);
    }

    #[test]
    fn the_history_fits_128_hz_at_250_ms() {
        let config = |tick_hz, max_rewind_ms| euc_netcode::PredictionConfig {
            tick_hz,
            max_rewind_ms,
            ..euc_netcode::PredictionConfig::default()
        };
        assert_eq!(config(128, 250).ring_ticks(), 33);
        assert!(crate::GameplayNetPlugin::check_prediction(&config(128, 250)).is_ok());
        assert!(crate::GameplayNetPlugin::check_prediction(&config(60, 250)).is_ok());
        assert!(crate::GameplayNetPlugin::check_prediction(&config(128, 600)).is_err());
    }
}
