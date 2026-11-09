//! Sight-blocking volumes as plain data (GAME-32): gameplay owns the smoke and writes its
//! volumes here each tick, since this crate sits below gameplay. Perception and the EQS
//! line-of-sight test treat a segment as blocked when the volumes' summed optical depth along
//! it reaches [`SightBlockers::blocking_depth`].

use euc_math::{SightVolume, WorldPos};

/// The sight-blocking volumes this tick and the optical depth that blocks sight. Absent, or
/// with no volumes, nothing but colliders blocks sight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SightBlockers {
    /// In a fixed order (gameplay writes them by entity), so the sum is the same everywhere.
    pub volumes: Vec<SightVolume>,
    /// Optical depth at or above which a segment is blocked: −ln(1 − opacity) for the opacity
    /// gameplay's threshold names. Not finite or not above 0 blocks nothing.
    pub blocking_depth: f32,
}

impl euc_ecs::Resource for SightBlockers {}

impl SightBlockers {
    /// The summed optical depth of `from` → `to` through every volume, in order.
    pub fn depth(&self, from: WorldPos, to: WorldPos) -> f32 {
        self.volumes
            .iter()
            .fold(0.0, |tau, v| tau + v.optical_depth(from, to))
    }

    /// Whether the volumes block sight along `from` → `to`.
    pub fn blocks(&self, from: WorldPos, to: WorldPos) -> bool {
        self.blocking_depth.is_finite()
            && self.blocking_depth > 0.0
            && !self.volumes.is_empty()
            && self.depth(from, to) >= self.blocking_depth
    }
}
