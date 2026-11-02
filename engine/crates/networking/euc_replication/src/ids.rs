//! Network identity, classes, authority, ownership and per-client stats.

use euc_asset_db::AssetId;
use euc_ecs::Component;
use euc_reflect::Reflect;
use euc_transport::{ConnectionId, NetCodec};

/// A replicated component's id on the wire. The registry (REPL-02) hands these out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentNetId(u16);

impl ComponentNetId {
    #[allow(dead_code)] // The registry (REPL-02) makes these.
    pub(crate) const fn new(index: u16) -> Self {
        Self(index)
    }

    pub const fn index(self) -> u16 {
        self.0
    }
}

/// An entity class's id. The registry (REPL-02) hands these out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Reflect)]
pub struct NetClass(u16);

impl NetClass {
    #[allow(dead_code)] // The registry (REPL-02) makes these.
    pub(crate) const fn new(index: u16) -> Self {
        Self(index)
    }

    pub const fn index(self) -> u16 {
        self.0
    }
}

/// Per entity class: radii, rates and base priority.
#[derive(Clone, Debug, Reflect)]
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
}

/// An entity's id on the wire: a 22-bit index and a 10-bit generation, as
/// `generation << 22 | index`. The server assigns them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Reflect, NetCodec)]
pub struct NetEntity(u32);

impl NetEntity {
    pub const INDEX_BITS: u32 = 22;
    pub const GENERATION_BITS: u32 = 10;
    const INDEX_MASK: u32 = (1 << Self::INDEX_BITS) - 1;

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

/// The connection that controls an entity (its input source, and who gets owner-only data).
/// Immutable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub struct Owner(pub ConnectionId);

impl Component for Owner {
    const MUTABLE: bool = false;
}

/// Bytes sent for one class or component, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
pub struct ByteCount {
    pub name: String,
    pub bytes: u32,
}

/// One client's replication numbers, built when a tool asks for them, never per tick.
#[derive(Clone, Debug, Default, Reflect)]
#[non_exhaustive]
pub struct ClientReplicationStats {
    pub relevant_entities: u32,
    pub sent_entities_per_s: f32,
    pub bytes_per_s: u32,
    pub bytes_by_class: Vec<ByteCount>,
    pub bytes_by_component: Vec<ByteCount>,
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
