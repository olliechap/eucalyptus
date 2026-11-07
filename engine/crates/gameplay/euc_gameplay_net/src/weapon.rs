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
//!   [`PredictedEffects`], and queues a [`HitClaim`]; a resimulation never plays them again.
//! - A key is confirmed when a server state at or after its tick arrives with no misprediction,
//!   or a resimulation fires it again; it is rejected when a resimulation covering its tick does
//!   not, or the server's state at its tick says the weapon did not fire then. A rejected key's
//!   effects are cancelled with [`PredictedFireCancelled`].
//! - The quantised fields are stored on their codec grid, as the pawn's are (interim until
//!   REPL-25), with zero on each grid.

use std::ops::RangeInclusive;

use euc_ecs::{Component, Entity, Event, Resource, With, World};
use euc_gameplay::{PawnActions, PawnInput};
use euc_gameplay_weapons::{
    apply_weapon_step, reserve_for, shot_line, step_weapon, trace_hitscan, ActiveWeapon, Delivery,
    RecoilState, Weapon, WeaponEvent, WeaponFired, WeaponId, WeaponLibrary, WeaponState,
    WeaponStep,
};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{Predicted, PredictedComponent, PredictionContext, ServerStateTick, SpawnKey};
use euc_reflect::Reflect;
use euc_replication::{NetEntity, NetId, Replicated};
use euc_transport::NetCodec;

use crate::mirror::on_grid;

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

/// Recoil's codec range, degrees: a power-of-two grid (2^-7°) with zero on it, so a recovered
/// weapon's recoil is exactly zero and its spray starts over, as offline.
pub const RECOIL_RANGE: RangeInclusive<f32> = -64.0..=64.0 - 1.0 / 128.0;
/// Bloom's codec range, degrees.
pub const BLOOM_RANGE: RangeInclusive<f32> = 0.0..=15.0;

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

/// A networked weapon's fire state, for its owner only, predicted. Every field but recoil and
/// bloom is exact; the cooldown travels as its bits.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = OwnerOnly)]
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
    /// Bit `i` is set when the weapon fired on the tick `i` ticks before this state's: what the
    /// server's state says about a client's recent keys.
    pub fired: u32,
}

impl Component for NetWeapon {}

fn keep_outside(exact: f32, snapped: f32, range: &RangeInclusive<f32>) -> f32 {
    if range.contains(&exact) {
        snapped
    } else {
        exact
    }
}

impl NetWeapon {
    /// The mirror of `w` with the fired bits `fired`, on the codec's grid; a recoil or bloom
    /// outside its range keeps its exact value.
    pub fn capture(w: &Weapon, fired: u32) -> Self {
        let (reloading, reload_left) = match w.state {
            WeaponState::Idle => (false, 0),
            WeaponState::Reloading { left } => (true, left),
        };
        let exact = Self {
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
        };
        let grid = on_grid(&exact);
        Self {
            recoil_pitch: keep_outside(exact.recoil_pitch, grid.recoil_pitch, &RECOIL_RANGE),
            recoil_yaw: keep_outside(exact.recoil_yaw, grid.recoil_yaw, &RECOIL_RANGE),
            bloom: keep_outside(exact.bloom, grid.bloom, &BLOOM_RANGE),
            ..grid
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
            swing: None,
        }
    }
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
    /// The cosmetic effects played for it: zero for fire first seen in a resimulation, which
    /// plays none.
    pub effects: u32,
    pub state: KeyState,
    seen: bool,
}

/// A client's ledger of predicted fire by key (GAME-38). Effects play only on a tick's first
/// prediction, so a resimulation never replays one and needs no ledger of its own.
#[derive(Clone, Debug, Default)]
pub struct PredictedEffects {
    pub shots: Vec<PredictedShot>,
    resim_from: Option<u64>,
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
}

/// Sent on a client when a predicted shot's key is rejected: presentation stops and removes its
/// muzzle flash, sound, tracer and impact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PredictedFireCancelled {
    pub key: PredictionKey,
    pub weapon: Entity,
    pub effects: u32,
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

/// A client's outgoing hit claims, oldest first, until NETC-06 sends them with the fire input.
/// A claim's standing is its key's, in [`PredictedEffects`].
#[derive(Clone, Debug, Default)]
pub struct HitClaims(pub Vec<HitClaim>);

impl Resource for HitClaims {}

/// How long decided ledger entries are kept, in ticks.
const LEDGER_TICKS: u64 = 512;

fn decide(world: &mut World, shot: &mut PredictedShot, fired: bool) {
    if fired {
        shot.state = KeyState::Confirmed;
    } else {
        shot.state = KeyState::Rejected;
        world.send_event(PredictedFireCancelled {
            key: shot.key,
            weapon: shot.weapon,
            effects: shot.effects,
        });
    }
}

/// A client's ledger work at the start of a tick's weapon step: a resimulation opens or closes,
/// and keys the server's states have passed are confirmed.
fn ledger_begin(world: &mut World, tick: u64, first_time: bool) {
    let Some(mut ledger) = world.remove_resource::<PredictedEffects>() else {
        return;
    };
    if !first_time && ledger.resim_from.is_none() {
        // A rollback restored the tick before this one, with the server's state for each
        // entity it corrected there.
        let from = tick.saturating_sub(1);
        ledger.resim_from = Some(from);
        for shot in ledger
            .shots
            .iter_mut()
            .filter(|s| s.state == KeyState::Pending)
        {
            if shot.tick > from {
                shot.seen = false;
                continue;
            }
            let at = world.get::<ServerStateTick>(shot.weapon).map(|t| t.0);
            if at == Some(from) && from - shot.tick < 32 {
                let bits = world.get::<NetWeapon>(shot.weapon).map_or(0, |n| n.fired);
                decide(world, shot, bits >> (from - shot.tick) & 1 == 1);
            }
        }
    }
    if first_time {
        if let Some(from) = ledger.resim_from.take() {
            for shot in ledger
                .shots
                .iter_mut()
                .filter(|s| s.state == KeyState::Pending && s.tick > from)
            {
                let seen = shot.seen;
                decide(world, shot, seen);
            }
        }
        for shot in ledger
            .shots
            .iter_mut()
            .filter(|s| s.state == KeyState::Pending)
        {
            if world
                .get::<ServerStateTick>(shot.weapon)
                .is_some_and(|t| t.0 >= shot.tick)
            {
                shot.state = KeyState::Confirmed;
            }
        }
        ledger
            .shots
            .retain(|s| s.state == KeyState::Pending || s.tick + LEDGER_TICKS > tick);
    }
    world.insert_resource(ledger);
}

/// A client's record of one tick's fire of `weapon` under `key`.
fn ledger_fire(
    world: &mut World,
    weapon: Entity,
    key: PredictionKey,
    tick: u64,
    shot_seq: u32,
    effects: u32,
    first_time: bool,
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
        // Fired again in a resimulation: confirmed when the resimulation closes.
        shot.seen = true;
        return;
    }
    ledger.shots.push(PredictedShot {
        key,
        weapon,
        tick,
        shot_seq,
        effects,
        state: if first_time {
            KeyState::Pending
        } else {
            // First seen in a resimulation, which plays no effects.
            KeyState::Confirmed
        },
        seen: true,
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

/// The weapon entity bound to `slot` of `pawn`, on the server (from [`NetWeaponOf`]) or a client
/// (from [`NetWeaponBinding`]).
fn weapon_in_slot(world: &mut World, pawn: Entity, slot: u8) -> Option<Entity> {
    let mut found: Option<Entity> = world
        .query::<(Entity, &NetWeaponOf)>()
        .iter(world)
        .filter(|(_, of)| of.pawn == pawn && of.slot == slot)
        .map(|(e, _)| e)
        .min_by_key(|e| e.to_bits());
    if found.is_none() {
        let net = world.get::<NetId>(pawn).map(|id| id.0)?;
        found = world
            .query::<(Entity, &NetWeaponBinding)>()
            .iter(world)
            .filter(|(_, b)| b.pawn == net && b.slot == slot)
            .map(|(e, _)| e)
            .min_by_key(|e| e.to_bits());
    }
    found
}

/// `gameplay_net.weapons`: each predicted pawn's slot from its owner's held slot buttons, then
/// each predicted weapon's tick (see the module docs).
pub(crate) fn step_weapons(
    world: &mut World,
    cx: &PredictionContext<'_>,
    slot_buttons: &[(u8, u8)],
    server: bool,
) {
    let Some(library) = world.resource::<WeaponLibrary>().cloned() else {
        return;
    };
    let clock = world
        .resource::<euc_gameplay::GameplayClock>()
        .copied()
        .unwrap_or_default();
    if !server {
        ledger_begin(world, cx.tick, cx.first_time_predicted);
    }
    // Slot swaps: a held slot button selects its slot.
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, (With<Predicted>, With<NetLoadout>)>()
        .iter(world)
        .collect();
    pawns.sort_unstable_by_key(|e| e.to_bits());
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
        if let Some(weapon) = weapon_in_slot(world, pawn, loadout.active)
            && world.get::<ActiveWeapon>(pawn) != Some(&ActiveWeapon(weapon))
        {
            let _ = world.insert(pawn, ActiveWeapon(weapon));
        }
    }
    let mut weapons: Vec<Entity> = world
        .query_filtered::<Entity, (With<Predicted>, With<NetWeapon>)>()
        .iter(world)
        .collect();
    weapons.sort_unstable_by_key(|e| e.to_bits());
    let mut step = WeaponStep::default();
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
            None => pawn_of(world, binding.pawn),
        };
        let Some(pawn) = pawn else {
            continue;
        };
        let id = WeaponId(binding.def);
        let Some(def) = library.get(id).cloned() else {
            continue;
        };
        let mut w = net.load(id, pawn, seed.seed as u64);
        let active = world
            .get::<NetLoadout>(pawn)
            .is_some_and(|l| l.active == binding.slot);
        let actions = if active {
            world
                .get::<PawnInput>(pawn)
                .map(|i| i.0.actions)
                .unwrap_or_default()
        } else {
            PawnActions::default()
        };
        let reserve = reserve_for(world, pawn, &def);
        step_weapon(&mut w, &def, actions, reserve, &clock, &mut step);
        let fired = net.fired << 1 | u32::from(!step.shots.is_empty());
        if server {
            apply_weapon_step(world, e, &mut w, &library, &step);
        } else {
            predict_fire(world, e, &w, &def, &step, binding.slot, cx);
        }
        let stored = NetWeapon::capture(&w, fired);
        let _ = world.insert(e, stored);
        let w = stored.load(id, pawn, seed.seed as u64);
        let _ = world.insert(e, w);
        let _ = world.insert(
            pawn,
            euc_gameplay::ViewKick {
                pitch_deg: w.recoil.pitch_deg,
                yaw_deg: w.recoil.yaw_deg,
            },
        );
    }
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
    let Some(first_shot) = step.shots.first() else {
        return;
    };
    let key = PredictionKey::shot(cx.tick, slot, 0);
    let mut effects = 0;
    if first {
        for shot in &step.shots {
            let Some((origin, dir)) = shot_line(world, w, shot) else {
                continue;
            };
            let hit = match def.delivery {
                Delivery::Hitscan { range_m } => {
                    trace_hitscan(world, w.owner, origin, dir, range_m)
                }
                _ => None,
            };
            world.send_event(WeaponFired {
                weapon: e,
                owner: w.owner,
                shot_seq: shot.shot_seq,
                origin,
                dir,
                hit,
            });
            effects += 1;
            if let Some(claims) = world.resource_mut::<HitClaims>() {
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
    ledger_fire(world, e, key, cx.tick, first_shot.shot_seq, effects, first);
}

/// Makes `weapon` (a ranged [`Weapon`] carried by the networked `pawn`) a networked weapon in
/// `slot` (0 to 6), of replication class `class`, on the server: its seed and fire state
/// mirrored, and the pawn given a [`NetLoadout`] (its `ActiveWeapon`'s slot) if it has none. Its
/// `Owner` follows the pawn's from `gameplay_net.hand_over`. A melee weapon is refused: its
/// swing is not predicted yet.
pub fn make_networked_weapon(
    world: &mut World,
    weapon: Entity,
    pawn: Entity,
    slot: u8,
    class: euc_replication::NetClass,
) -> Option<()> {
    if slot > MAX_WEAPON_SLOT {
        return None;
    }
    let w = world.get::<Weapon>(weapon).copied()?;
    let library = world.resource::<WeaponLibrary>()?;
    if matches!(library.get(w.def)?.delivery, Delivery::Melee { .. }) {
        return None;
    }
    world.insert(weapon, NetWeaponOf { pawn, slot }).ok()?;
    world
        .insert(
            weapon,
            NetWeaponSeed {
                seed: w.seed as i64,
            },
        )
        .ok()?;
    world.insert(weapon, NetWeapon::capture(&w, 0)).ok()?;
    if world.get::<ActiveWeapon>(pawn) == Some(&ActiveWeapon(weapon))
        || world.get::<NetLoadout>(pawn).is_none()
    {
        world.insert(pawn, NetLoadout { active: slot }).ok()?;
    }
    world
        .insert(
            weapon,
            euc_replication::NetReplicate {
                class,
                template: None,
            },
        )
        .ok()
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
    let Some(library) = world.resource::<WeaponLibrary>().cloned() else {
        return;
    };
    let mut weapons: Vec<(Entity, NetWeaponBinding)> = world
        .query::<(Entity, &NetWeaponBinding)>()
        .iter(world)
        .map(|(e, b)| (e, *b))
        .collect();
    weapons.sort_unstable_by_key(|(e, _)| e.to_bits());
    for (e, binding) in weapons {
        if world.get::<Weapon>(e).is_some() {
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
            None => Weapon::new(id, pawn, &library).with_seed(seed),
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
    for pawn in pawns {
        let Some(active) = world.get::<NetLoadout>(pawn).map(|l| l.active) else {
            continue;
        };
        if let Some(weapon) = weapon_in_slot(world, pawn, active)
            && world.get::<ActiveWeapon>(pawn) != Some(&ActiveWeapon(weapon))
        {
            let _ = world.insert(pawn, ActiveWeapon(weapon));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!((net.recoil_yaw - 1.3).abs() < 0.004);
        assert_eq!(on_grid(&net).recoil_yaw, net.recoil_yaw);
    }
}
