//! Population members: identity, tier, and the record a virtual agent keeps (module spec, API
//! sketch "Identity and tiers" and "Virtual agents"; POP-03).

use euc_math::{mix64, WorldPos};
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::{AgentKind, ArchetypeId};

/// Stable identity of a population member across tiers, saves and network. The caller chooses
/// it: the spawn manager hands ids out, and schedules regenerate non-notable agents with the
/// same ids from seeds (POP-D5). Not `Reflect`: reflection has no `u64` yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AgentId(pub u64);

/// How a member is represented (module spec, Fidelity tiers): an entity with a full, reduced
/// or scripted brain, or a record only.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub enum PopTier {
    Active,
    Reduced,
    Minimal,
    Virtual,
}

/// What an agent is doing or heading to: an entry of a game's (or schedules', POP-08) activity
/// tables. The engine never interprets it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub struct ActivityRef(pub u32);

impl ActivityRef {
    /// No activity.
    pub const NONE: ActivityRef = ActivityRef(u32::MAX);
}

/// Bits of state the simulation and later packages key on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect)]
pub struct VirtualFlags(pub u8);

impl VirtualFlags {
    /// The player dealt with it: never discarded, only virtualised (consistency rule).
    pub const NOTABLE: u8 = 1;
    /// A service unit on duty (dispatch, POP-07).
    pub const ON_DUTY: u8 = 1 << 1;
    /// Part of an active incident (POP-07).
    pub const IN_INCIDENT: u8 = 1 << 2;
    /// A parked vehicle (parking, POP-17).
    pub const PARKED: u8 = 1 << 3;
    /// Made by [`crate::TrafficDensity`]; its record goes when its car does, unless it is notable.
    pub const MADE: u8 = 1 << 4;
    /// Its car stands in the street where this trip ends.
    pub const STOPS: u8 = 1 << 5;

    pub const fn contains(self, bits: u8) -> bool {
        self.0 & bits == bits
    }

    #[must_use]
    pub const fn with(self, bits: u8) -> VirtualFlags {
        VirtualFlags(self.0 | bits)
    }

    #[must_use]
    pub const fn without(self, bits: u8) -> VirtualFlags {
        VirtualFlags(self.0 & !bits)
    }
}

/// Members made by [`crate::TrafficDensity`] are numbered from here. A game's own ids stay below.
pub const MADE_IDS: u64 = 1 << 48;

/// A route shared through the store's [`crate::RouteCache`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Reflect)]
pub struct RouteId(pub u32);

/// What a virtual agent is doing over time. Times are fixed-tick numbers, so where an agent is
/// at any tick follows exactly from the record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VirtualMotion {
    /// At its activity until `until_tick`.
    Dwell { until_tick: u64 },
    /// On its way from `from` to `to`, leaving at `depart_tick` and arriving at `arrive_tick`,
    /// then dwelling `dwell_ticks` there. With a route it follows the route's points by time;
    /// without one it goes straight.
    Travel {
        from: WorldPos,
        to: WorldPos,
        depart_tick: u64,
        arrive_tick: u64,
        dwell_ticks: u64,
        route: Option<RouteId>,
    },
}

/// The logical view of one virtual agent; the store keeps it as columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VirtualAgent {
    pub id: AgentId,
    pub kind: AgentKind,
    pub archetype: ArchetypeId,
    /// Appearance and schedule seed: [`agent_seed`] of the world seed and the id, never an
    /// entity id (ids change; known trap).
    pub seed: u64,
    pub tier: PopTier,
    pub flags: VirtualFlags,
    /// Where it was at its last step: where it dwells, or a point on its trip.
    pub pos: WorldPos,
    /// What it is doing, or heading to while it travels.
    pub activity: ActivityRef,
    /// How many errands it has started; with the seed it picks the agent's random stream.
    pub cursor: u32,
    pub motion: VirtualMotion,
}

impl VirtualAgent {
    /// A virtual agent dwelling at `pos` until `until_tick`, its seed from the world seed.
    pub fn new(
        id: AgentId,
        kind: AgentKind,
        archetype: ArchetypeId,
        world_seed: u64,
        pos: WorldPos,
        activity: ActivityRef,
        until_tick: u64,
    ) -> Self {
        Self {
            id,
            kind,
            archetype,
            seed: agent_seed(world_seed, id),
            tier: PopTier::Virtual,
            flags: VirtualFlags::default(),
            pos,
            activity,
            cursor: 0,
            motion: VirtualMotion::Dwell { until_tick },
        }
    }

    pub fn is_notable(&self) -> bool {
        self.flags.contains(VirtualFlags::NOTABLE)
    }

    /// Whether its record goes with its car: it was made to fill a street, and nobody has had to
    /// do with it since.
    pub(crate) fn is_passing(&self) -> bool {
        const KEPT: u8 = VirtualFlags::NOTABLE | VirtualFlags::ON_DUTY | VirtualFlags::IN_INCIDENT;
        self.flags.contains(VirtualFlags::MADE) && self.flags.0 & KEPT == 0
    }
}

/// An agent's seed: the world seed and the id mixed, so it does not depend on when or in what
/// order agents were made (module spec, Virtual simulation: Determinism).
pub fn agent_seed(world_seed: u64, id: AgentId) -> u64 {
    mix64(mix64(world_seed ^ 0x706f_705f_6167_656e) ^ id.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_depend_on_world_and_id_only() {
        assert_eq!(agent_seed(1, AgentId(2)), agent_seed(1, AgentId(2)));
        assert_ne!(agent_seed(1, AgentId(2)), agent_seed(1, AgentId(3)));
        assert_ne!(agent_seed(1, AgentId(2)), agent_seed(2, AgentId(2)));
        let flags = VirtualFlags::default().with(VirtualFlags::NOTABLE);
        assert!(flags.contains(VirtualFlags::NOTABLE));
        assert!(!flags.contains(VirtualFlags::PARKED));
    }
}
