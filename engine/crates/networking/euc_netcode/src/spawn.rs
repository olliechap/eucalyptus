//! Predicted spawns and despawns (NETC-14): the ECS-10 contract's design.
//!
//! A prediction system spawns through [`PredictionContext::spawn`] with a key gameplay derives
//! (for example from the input tick and an ability slot). On the server that spawns an entity
//! carrying [`SpawnKey`], which replicates. On a client it spawns a local predicted entity
//! carrying [`PredictedSpawn`], until the server's entity with the same key arrives owned by this
//! client: the client then re-simulates from the tick before the spawn with the server's entity
//! in its place, and every later spawn under that key reaches the server's entity. A predicted
//! spawn is never matched by its `Entity`: a rollback past it despawns it, and re-simulation
//! spawns it again under its key. One the server never spawns is despawned when its tick leaves
//! the rewind window.
//!
//! [`PredictionContext::despawn`] despawns at once on the server. On a client it is deferred: the
//! entity loses [`Predicted`], so it leaves prediction queries, and gains [`PredictedDespawn`].
//! The server confirms by despawning it; a server state at or after the despawn tick overrules
//! it, and the entity is predicted again from that state. A rollback to before the despawn tick
//! undoes it. A local predicted spawn despawned this way goes when the tick leaves the window.
//!
//! Spawned entities have no physics body from netcode; one a game gives them is the game's to
//! remove with the entity.

use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Resource, World};
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

use crate::predict::{Inputs, Predicted, PredictionContext};

/// The key the owning client predicted a server entity under. The server's
/// [`PredictionContext::spawn`] adds it; register it with replication on both sides.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = All)]
pub struct SpawnKey {
    pub key: u32,
}

impl Component for SpawnKey {}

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

/// A server entity matched by key, during re-simulation of the ticks before its spawn: out of
/// prediction until the spawn reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unspawned;

impl Component for Unspawned {}

/// The keys a server entity matched on this client, with their spawn ticks, while those ticks
/// are in the rewind window.
#[derive(Default, Debug)]
pub(crate) struct SpawnLedger {
    pub(crate) confirmed: BTreeMap<u32, u64>,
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

impl PredictionContext<'_> {
    /// Spawns the entity a prediction system predicts under `key`, unique per owning client
    /// within the rewind window. On the server: a new entity with [`SpawnKey`]. On a client: the
    /// server's entity under the key when it is here, else this tick's local predicted spawn
    /// under it, else a new one with [`Predicted`] and [`PredictedSpawn`]. `None` on a client
    /// when the server's entity under a matched key is gone. The caller sets its components
    /// either way, so re-simulation reproduces them.
    pub fn spawn(&self, world: &mut World, key: u32) -> Option<Entity> {
        if let Inputs::Server { .. } = self.inputs {
            let e = world.spawn();
            let _ = world.insert(e, SpawnKey { key });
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
            return Some(e);
        }
        if confirmed {
            return None;
        }
        if let Some((e, _)) = with::<PredictedSpawn>(world)
            .into_iter()
            .find(|(_, s)| s.key == key)
        {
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
