//! Network identity, classes, authority, ownership and per-client stats.

use euc_asset_db::AssetId;
use euc_ecs::Component;
use euc_reflect::Reflect;
use euc_transport::{ConnectionId, NetCodec};

/// A replicated component's id on the wire, from `ReplicationRegistryBuilder::finish`. Valid
/// only within one session, under the `schema_hash` it came from; tools and saved data name a
/// component by `Replicated::NAME`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentNetId(u16);

impl ComponentNetId {
    pub(crate) const fn new(index: u16) -> Self {
        Self(index)
    }

    pub const fn index(self) -> u16 {
        self.0
    }
}

/// An entity class's id, from `ReplicationRegistryBuilder::finish`. Valid only within one
/// session, under the `class_table_hash` it came from. It reflects as its index for inspection
/// and in-session snapshots; authored data names a class by `NetClassDesc::name`, resolved with
/// `ReplicationRegistry::class`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Reflect)]
pub struct NetClass(u16);

impl NetClass {
    pub(crate) const fn new(index: u16) -> Self {
        Self(index)
    }

    pub const fn index(self) -> u16 {
        self.0
    }
}

/// Per entity class: radii, rates and base priority. Build one with [`NetClassDesc::new`] and the
/// `with_*` methods, so fields added later break nobody, and register it with
/// [`crate::ReplicationRegistryBuilder::register_class`].
#[derive(Clone, Debug, Reflect)]
#[non_exhaustive]
pub struct NetClassDesc {
    /// `pawn`, `vehicle`, `prop`, `projectile`.
    pub name: String,
    pub relevancy_radius_m: f32,
    pub base_priority: f32,
    /// The staleness guarantee.
    pub min_hz: f32,
    pub max_hz: f32,
    pub dormancy_after_s: f32,
    pub always_relevant_to_owner: bool,
    /// Relevant to every client in [`crate::RelevancyMode::Spatial`], placed or not: game mode
    /// state and team managers, never pawns (REPL-06). Server-only: not in `class_table_hash`
    /// or `export_schema`.
    pub global: bool,
}

impl NetClassDesc {
    /// A class with the spec's `pawn` values for everything but its name and radius: base
    /// priority 1, 1 to 60 Hz, dormant after 2 s, always relevant to its owner.
    pub fn new(name: impl Into<String>, relevancy_radius_m: f32) -> Self {
        Self {
            name: name.into(),
            relevancy_radius_m,
            base_priority: 1.0,
            min_hz: 1.0,
            max_hz: 60.0,
            dormancy_after_s: 2.0,
            always_relevant_to_owner: true,
            global: false,
        }
    }

    pub fn with_base_priority(mut self, v: f32) -> Self {
        self.base_priority = v;
        self
    }

    /// The staleness guarantee (`min_hz`) and the most the class is sent (`max_hz`).
    pub fn with_rates(mut self, min_hz: f32, max_hz: f32) -> Self {
        self.min_hz = min_hz;
        self.max_hz = max_hz;
        self
    }

    pub fn with_dormancy_after_s(mut self, v: f32) -> Self {
        self.dormancy_after_s = v;
        self
    }

    pub fn with_always_relevant_to_owner(mut self, v: bool) -> Self {
        self.always_relevant_to_owner = v;
        self
    }

    /// See [`Self::global`].
    pub fn with_global(mut self, v: bool) -> Self {
        self.global = v;
        self
    }
}

/// An entity's id on the wire: a 22-bit index and a 10-bit generation, as
/// `generation << 22 | index`. The server assigns them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Reflect, NetCodec)]
#[net_entity_ref]
pub struct NetEntity(u32);

impl NetEntity {
    pub const INDEX_BITS: u32 = 22;
    pub const GENERATION_BITS: u32 = 10;
    const INDEX_MASK: u32 = (1 << Self::INDEX_BITS) - 1;

    /// The id a replay recording writes for an entity reference it cannot map (REPL-38): one
    /// the recording does not hold, such as a stale id or one never recorded. It resolves to no
    /// entity on playback. No server, recorder or REPL-18 range ever assigns it: dynamic ids
    /// stay below 2^21, and REPL-18's ranges exclude it.
    pub const UNMAPPED: NetEntity = NetEntity(u32::MAX);

    /// `None` when `index` needs more than 22 bits or `generation` more than 10.
    pub const fn new(index: u32, generation: u16) -> Option<NetEntity> {
        if index >> Self::INDEX_BITS != 0 || (generation as u32) >> Self::GENERATION_BITS != 0 {
            return None;
        }
        Some(NetEntity((generation as u32) << Self::INDEX_BITS | index))
    }

    pub const fn index(self) -> u32 {
        self.0 & Self::INDEX_MASK
    }

    pub const fn generation(self) -> u16 {
        (self.0 >> Self::INDEX_BITS) as u16
    }

    pub const fn to_bits(self) -> u32 {
        self.0
    }

    /// Every `u32` is a valid `NetEntity`.
    pub const fn from_bits(bits: u32) -> NetEntity {
        NetEntity(bits)
    }
}

/// Added to an entity on the server to replicate it. Immutable: change it by inserting a new
/// one.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct NetReplicate {
    pub class: NetClass,
    /// The entity template a client spawns from; `None` spawns an empty entity.
    pub template: Option<AssetId>,
}

impl Component for NetReplicate {
    const MUTABLE: bool = false;
}

/// An entity's network id, on both sides once replication assigns it. Immutable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub struct NetId(pub NetEntity);

impl Component for NetId {
    const MUTABLE: bool = false;
}

/// A mesh shard's id (P7).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ShardId(pub u32);

/// Who simulates an entity. It changes only on the server, by insert. Immutable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum Authority {
    Server,
    Shard(ShardId),
}

impl Component for Authority {
    const MUTABLE: bool = false;
}

/// Added to an entity on the server so that it enters every client's view with a `Spawn` on
/// `events` in the send it becomes relevant, never paced through the catch-up path by a mass
/// enter (REPL-31). Netcode adds it with a predicted spawn's `SpawnKey`, whose client is waiting
/// to match it; a game adds it to anything a client must see the moment it is relevant. Read
/// when the entity gets its NetEntity. Server-side only; not replicated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub struct EnterPromptly;

impl Component for EnterPromptly {
    const MUTABLE: bool = false;
}

/// The connection that controls an entity (its input source, and who gets owner-only data).
/// Immutable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub struct Owner(pub ConnectionId);

impl Component for Owner {
    const MUTABLE: bool = false;
}

/// A scheduled ownership change, server-side: [`crate::ReplicationCommandsExt::set_owner`]
/// inserts it, and the server core applies it in `receive` of the first tick at or after
/// `at_tick`, before that tick's simulation, then removes it. Immutable; a later `set_owner`
/// replaces it. A raw `Owner` write leaves it in place. Not reflected (reflection has no `u64`);
/// registered as `euc_replication::OwnerChange`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerChange {
    pub owner: Option<ConnectionId>,
    pub at_tick: u64,
}

impl Component for OwnerChange {
    const MUTABLE: bool = false;
}

/// Bytes sent for one class or component, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
pub struct ByteCount {
    pub name: String,
    pub bytes: u32,
}

/// Snapshot bytes a second sent to one client for one entity (REPL-37).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub struct EntityBytes {
    pub net: NetEntity,
    pub bytes: u32,
}

/// How many entities [`ClientReplicationStats::bytes_by_entity_top20`] lists.
pub const TOP_ENTITIES: usize = 20;

/// One client's replication numbers, built when a tool asks for them, never per tick.
#[derive(Clone, Debug, Default, Reflect)]
#[non_exhaustive]
pub struct ClientReplicationStats {
    pub relevant_entities: u32,
    pub sent_entities_per_s: f32,
    pub bytes_per_s: u32,
    pub bytes_by_class: Vec<ByteCount>,
    pub bytes_by_component: Vec<ByteCount>,
    /// The [`TOP_ENTITIES`] entities with the most snapshot bytes a second, largest first, then
    /// by entity (REPL-37). An entity's count restarts when its id is reused. Kept only in
    /// `tools` builds, where it costs 16 bytes a client for each entity index up to the highest
    /// one sent to that client; empty without `tools`.
    pub bytes_by_entity_top20: Vec<EntityBytes>,
    pub mean_staleness_ms: f32,
    /// The fraction of sends that hit the byte budget.
    pub budget_saturation: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_ids_report_their_index() {
        assert_eq!(ComponentNetId::new(7).index(), 7);
        assert_eq!(NetClass::new(9).index(), 9);
    }
}
