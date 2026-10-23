//! What a brain knows about others: memory records from perception. Brains read only these,
//! never another entity's true state.

use euc_ecs::{Component, Entity};
use euc_math::{Vec3, WorldPos};

/// How a target was last sensed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SenseKind {
    #[default]
    Sight,
    Hearing,
    Damage,
    /// Told by the squad.
    Squad,
}

/// How aware an observer is of a target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Awareness {
    #[default]
    Unaware,
    Suspicious,
    Alerted,
    Combat,
}

/// What an observer remembers of one target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetMemory {
    pub target: Entity,
    pub last_pos: WorldPos,
    pub last_vel: Vec3,
    pub last_seen_tick: u64,
    /// 0 to 1: how much the record is still trusted.
    pub confidence: f32,
    /// The awareness meter, 0 to 1.
    pub meter: f32,
    pub awareness: Awareness,
    pub sense: SenseKind,
    /// Whether it is in sight this tick.
    pub visible: bool,
}

/// An observer's memory, ordered by target.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerceptionMemory {
    pub records: Vec<TargetMemory>,
}

impl Component for PerceptionMemory {}

impl PerceptionMemory {
    pub fn known_targets(&self) -> impl Iterator<Item = &TargetMemory> {
        self.records.iter()
    }

    pub fn last_known(&self, target: Entity) -> Option<&TargetMemory> {
        self.records.iter().find(|r| r.target == target)
    }

    pub fn awareness(&self, target: Entity) -> Awareness {
        self.last_known(target)
            .map_or(Awareness::Unaware, |r| r.awareness)
    }

    /// The most aware, then most confident, then nearest-in-order record at `level` or above.
    pub fn most_threatening(&self, level: Awareness) -> Option<&TargetMemory> {
        self.records
            .iter()
            .filter(|r| r.awareness >= level)
            .max_by(|a, b| {
                a.awareness
                    .cmp(&b.awareness)
                    .then(a.confidence.total_cmp(&b.confidence))
                    .then(b.target.to_bits().cmp(&a.target.to_bits()))
            })
    }
}
