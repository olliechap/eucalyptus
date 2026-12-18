//! Predicted spawns and despawns (NETC-14): the ECS-10 contract's design.
//!
//! A prediction system spawns through [`PredictionContext::spawn`] with a key gameplay derives
//! (for example from the input tick and an ability slot) for the entity it spawns `by` (the
//! pawn or weapon). On the server that spawns an entity carrying [`SpawnKey`], which replicates,
//! and `by`'s `Owner` or `HostOwned`. On a client it spawns a local predicted entity carrying
//! [`PredictedSpawn`]. When the server's entity with the same key arrives owned by this client,
//! it waits out of prediction until the next `reconcile`, which re-simulates from the tick
//! before the spawn with the server's entity in the copy's place; every later spawn under that
//! key reaches the server's entity. The local entity is then gone: handles to it dangle, and
//! `ReconcileReport::spawns_matched` names both, so presentation moves what it attached in the
//! same frame. (Long term, replication rebinds the server's id to the local entity; NETC-07.)
//!
//! A predicted spawn is never matched by its `Entity`, only by its key. A rollback past it takes
//! it out of prediction, and re-simulation's spawn under its key brings the same entity back
//! (a local spawn re-simulation does not repeat is despawned), so handles, children and effects
//! on it survive corrections. One the server never spawns is despawned when its tick leaves the
//! rewind window.
//!
//! [`PredictionContext::despawn`] despawns at once on the server. On a client it is deferred: the
//! entity loses [`Predicted`], so it leaves prediction queries, and gains [`PredictedDespawn`].
//! The server confirms by despawning it; a server state at or after the despawn tick overrules
//! it, and the entity is predicted again from that state. A rollback to before the despawn tick
//! undoes it. A local predicted spawn despawned this way goes when the tick leaves the window.
//! The entity stays in the world, and other gameplay queries still see it: presentation filters
//! `Without<PredictedDespawn>`.
//!
//! Spawned entities have no physics body from netcode; one a game gives them is the game's to
//! remove with the entity.

use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Resource, World};
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

use euc_replication::Owner;

use crate::predict::{HostOwned, Inputs, Predicted, PredictionContext};

/// The key the owning client predicted a server entity under. The server's
/// [`PredictionContext::spawn`] adds it; register it with replication on both sides.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = All)]
pub struct SpawnKey {
    pub key: u32,
}

impl Component for SpawnKey {}

impl SpawnKey {
    /// The tick bits a key keeps: 24, about 77 hours at 60 Hz. Keys expire within the rewind
    /// window, so the wrap is never ambiguous.
    pub const TICK_BITS: u32 = 24;

    /// A key from an input tick and a slot byte: the tick's low 24 bits above the slot. Gameplay
    /// packs what the slot means (GAME-38: `weapon_slot << 5 | pellet`).
    pub const fn pack(tick: u64, slot: u8) -> u32 {
        ((tick as u32) & ((1 << Self::TICK_BITS) - 1)) << 8 | slot as u32
    }

    /// The low 24 bits of the tick and the slot byte of `key`.
    pub const fn unpack(key: u32) -> (u32, u8) {
        (key >> 8, key as u8)
    }
}

/// A client's predicted spawn that no server entity has matched yet: its key and the tick it
/// was spawned at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PredictedSpawn {
    pub key: u32,
    pub tick: u64,
}

impl Component for PredictedSpawn {}

/// A client's predicted despawn waiting for the server: the tick it was despawned at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PredictedDespawn {
    pub tick: u64,
}

impl Component for PredictedDespawn {}

/// Out of prediction until a spawn under its key reaches it: a server entity whose local copy
/// it is about to replace, or any predicted spawn during re-simulation of the ticks before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unspawned;

impl Component for Unspawned {}

/// On a client's predicted entity: the predicted tick a prediction system gave it its dynamic
/// body at (it spawned the entity, or added a `RigidBody` to it). The first-step rule holds the
/// body out of that tick's step, and a re-simulation that reaches the tick again puts the body
/// back as it was made (NETC-22).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BodyAt {
    pub(crate) tick: u64,
}

impl Component for BodyAt {}

/// Whether replication's registry holds [`SpawnKey`], and how often a prediction system spawned
/// under a key without it. Netcode's plugins insert it; without `SpawnKey` in the registry the
/// server's entity reaches its client with no key, never matches the client's copy, and is
/// predicted apart from it (NETC-22).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpawnKeyCheck {
    /// `SpawnKey` is registered with replication on this side.
    pub registered: bool,
    /// Calls to [`PredictionContext::spawn`] made while it was not. The first logs an error.
    pub unregistered_spawns: u64,
}

impl Resource for SpawnKeyCheck {}

impl SpawnKeyCheck {
    /// Counts a keyed spawn; logs an error on the first one made without the registration.
    fn note(world: &mut World) {
        if let Some(check) = world.resource_mut::<SpawnKeyCheck>()
            && !check.registered
        {
            if check.unregistered_spawns == 0 {
                tracing::error!(
                    "netcode: a prediction system spawned under a key, but `SpawnKey` is not \
                     registered with replication: no server entity will match its client's copy"
                );
            }
            check.unregistered_spawns += 1;
        }
    }
}

/// The keys a server entity matched on this client, with their spawn ticks, while those ticks
/// are in the rewind window.
#[derive(Default, Debug)]
pub(crate) struct SpawnLedger {
    pub(crate) confirmed: BTreeMap<u32, u64>,
    /// The entities `PredictionContext::spawn` returned in the tick being predicted: their
    /// bodies are made in that tick and first stepped in the next (NETC-22).
    pub(crate) spawned_now: Vec<Entity>,
}

impl Resource for SpawnLedger {}

/// Entities holding `T`, with it, in entity order.
pub(crate) fn with<T: Component + Copy>(world: &mut World) -> Vec<(Entity, T)> {
    let mut out: Vec<(Entity, T)> = world
        .query::<(Entity, &T)>()
        .iter(world)
        .map(|(e, t)| (e, *t))
        .collect();
    out.sort_unstable_by_key(|(e, _)| e.to_bits());
    out
}

/// The server entity on this client under `key`: owned (predicted, or held back during
/// re-simulation) and not a local copy.
pub(crate) fn server_entity(world: &mut World, key: u32) -> Option<Entity> {
    with::<SpawnKey>(world)
        .into_iter()
        .filter(|(e, k)| {
            k.key == key
                && world.get::<PredictedSpawn>(*e).is_none()
                && (world.get::<Predicted>(*e).is_some() || world.get::<Unspawned>(*e).is_some())
        })
        .map(|(e, _)| e)
        .next()
}

/// The owner an entity carries on the server: its connection, or the host.
fn owner_of(world: &World, e: Entity) -> (Option<Owner>, bool) {
    (
        world.get::<Owner>(e).copied(),
        world.get::<HostOwned>(e).is_some(),
    )
}

impl PredictionContext<'_> {
    /// Spawns the entity a prediction system predicts under `key`, for `by` (the pawn or weapon
    /// whose owner predicts it). The key is unique per owner within the rewind window.
    ///
    /// On the server: a new entity with [`SpawnKey`] and `by`'s `Owner` or `HostOwned`, which
    /// the owner's client matches; a second live entity with the same owner and key is refused
    /// (`None`, with a warning). On a client: the server's entity under the key when it is here,
    /// else the local predicted spawn under it (the same entity across rollbacks), else a new
    /// one with [`Predicted`] and [`PredictedSpawn`]. `None` on a client when the server's entity
    /// under a matched key is gone. The caller sets its components either way, so re-simulation
    /// reproduces them.
    pub fn spawn(&self, world: &mut World, by: Entity, key: u32) -> Option<Entity> {
        SpawnKeyCheck::note(world);
        if let Inputs::Server { .. } = self.inputs {
            let owner = owner_of(world, by);
            let taken = with::<SpawnKey>(world)
                .into_iter()
                .any(|(e, k)| k.key == key && owner_of(world, e) == owner);
            if taken {
                tracing::warn!(
                    "netcode: a second spawn under key {key} for the same owner was refused"
                );
                return None;
            }
            let e = world.spawn();
            let _ = world.insert(e, SpawnKey { key });
            // A keyed spawn enters every view on `events`, never paced by a mass enter: its
            // client is waiting to match it (REPL-31).
            let _ = world.insert(e, euc_replication::EnterPromptly);
            // An owned spawn is predicted from its spawn tick, as the client's copy is, so the
            // systems after the spawning one step it on both sides alike (NETC-16).
            match owner {
                (Some(o), _) => {
                    let _ = world.insert(e, o);
                    let _ = world.insert(e, Predicted);
                }
                (None, true) => {
                    let _ = world.insert(e, HostOwned);
                    let _ = world.insert(e, Predicted);
                }
                (None, false) => {}
            }
            return Some(e);
        }
        let confirmed = world
            .resource::<SpawnLedger>()
            .is_some_and(|l| l.confirmed.contains_key(&key));
        if let Some(e) = server_entity(world, key) {
            if world.get::<Unspawned>(e).is_some() {
                let _ = world.remove::<Unspawned>(e);
                let _ = world.insert(e, Predicted);
            }
            if !confirmed {
                ledger(world).confirmed.insert(key, self.tick);
            }
            ledger(world).spawned_now.push(e);
            return Some(e);
        }
        if confirmed {
            return None;
        }
        if let Some((e, _)) = with::<PredictedSpawn>(world)
            .into_iter()
            .find(|(_, s)| s.key == key)
        {
            // Back from a rollback: the same entity, spawned again at this tick.
            if world.get::<Unspawned>(e).is_some() {
                let _ = world.remove::<Unspawned>(e);
                let _ = world.insert(e, Predicted);
                let _ = world.insert(
                    e,
                    PredictedSpawn {
                        key,
                        tick: self.tick,
                    },
                );
            }
            ledger(world).spawned_now.push(e);
            return Some(e);
        }
        let e = world.spawn();
        let _ = world.insert(e, Predicted);
        let _ = world.insert(
            e,
            PredictedSpawn {
                key,
                tick: self.tick,
            },
        );
        ledger(world).spawned_now.push(e);
        Some(e)
    }

    /// Despawns `entity`: at once on the server; deferred on a client (see the module docs).
    pub fn despawn(&self, world: &mut World, entity: Entity) {
        if let Inputs::Server { .. } = self.inputs {
            let _ = world.despawn(entity);
            return;
        }
        if world.get::<Predicted>(entity).is_some() {
            let _ = world.remove::<Predicted>(entity);
            let _ = world.insert(entity, PredictedDespawn { tick: self.tick });
        }
    }
}

pub(crate) fn ledger(world: &mut World) -> &mut SpawnLedger {
    if world.resource::<SpawnLedger>().is_none() {
        world.insert_resource(SpawnLedger::default());
    }
    world.resource_mut::<SpawnLedger>().expect("inserted above")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_key_pack_round_trips() {
        for (tick, slot) in [
            (0u64, 0u8),
            (1, 0xFF),
            (12_345, 0b0010_0011),
            (0xFF_FFFF, 7),
        ] {
            let key = SpawnKey::pack(tick, slot);
            assert_eq!(SpawnKey::unpack(key), (tick as u32, slot));
        }
        // The tick wraps at 24 bits; the slot never spills into it.
        assert_eq!(SpawnKey::pack(1 << 24, 3), SpawnKey::pack(0, 3));
        assert_eq!(SpawnKey::unpack(SpawnKey::pack(0x0100_0005, 9)), (5, 9));
        assert_ne!(SpawnKey::pack(5, 0), SpawnKey::pack(4, 0xFF));
    }
}
