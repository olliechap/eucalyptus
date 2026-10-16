//! Checkpoint trigger volumes, respawn points and the kill height.

use mer_ecs::{Component, Entity, Event, Resource};
use mer_math::WorldPos;
use mer_physics::serde_math;
use serde::{Deserialize, Serialize};

/// Put on an entity with a sensor `Collider`. A pawn with a [`RespawnPoint`] that enters it
/// respawns here from then on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub id: u32,
    #[serde(with = "serde_math::world_pos")]
    pub respawn: WorldPos,
    pub respawn_yaw: f32,
}

impl Component for Checkpoint {}

/// Where a pawn comes back.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RespawnPoint {
    #[serde(with = "serde_math::world_pos")]
    pub position: WorldPos,
    pub yaw: f32,
    pub checkpoint: Option<u32>,
}

impl Component for RespawnPoint {}

/// Put on a pawn to respawn it at the end of this tick. The respawn system removes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RespawnRequest;

impl Component for RespawnRequest {}

/// Respawn rules for the session.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RespawnRules {
    /// A pawn whose feet drop below this height respawns.
    pub kill_height: f64,
}

impl Default for RespawnRules {
    fn default() -> Self {
        Self {
            kill_height: -100.0,
        }
    }
}

impl Resource for RespawnRules {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckpointReached {
    pub pawn: Entity,
    pub checkpoint: u32,
}

impl Event for CheckpointReached {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Respawned {
    pub pawn: Entity,
    pub checkpoint: Option<u32>,
    /// True when the pawn fell below the kill height, false when it was asked to.
    pub fell: bool,
}

impl Event for Respawned {}
