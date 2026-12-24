//! How long a pawn can stay under water (GAME-69).
//!
//! [`Breath`] is a component on a pawn that needs to breathe; a pawn without one never runs out.
//! It is counted by `gameplay.respawn`, after the tick's movement and respawns. The engine only counts: what
//! happens at zero (damage, a forced rise, nothing) is the game's, which reads
//! [`Breath::is_out`]. Nothing is sent: a server and an owner that both hold a `Breath` count
//! from the same predicted movement, and the server's is the one that decides.

use euc_ecs::{Component, Entity, World};
use euc_physics::PhysicsWorld;
use serde::{Deserialize, Serialize};

use crate::{CharacterMovement, MovementParams, Respawned};

/// The share of standing height the mouth is at.
const MOUTH: f32 = 0.88;

/// A pawn's breath, in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Breath {
    pub max_s: f32,
    pub left_s: f32,
    /// Seconds of breath regained for each second with the mouth out of the water.
    pub regain: f32,
}

impl Default for Breath {
    fn default() -> Self {
        Self::full(20.0)
    }
}

impl Component for Breath {}

impl Breath {
    /// A full breath of `max_s` seconds, regained in a quarter of the time.
    pub fn full(max_s: f32) -> Self {
        Self {
            max_s,
            left_s: max_s,
            regain: 4.0,
        }
    }

    pub fn is_out(&self) -> bool {
        self.left_s <= 0.0
    }

    /// One tick with the mouth under water or out of it.
    pub fn step(&mut self, under: bool, dt: f32) {
        let change = if under { -dt } else { self.regain * dt };
        self.left_s = (self.left_s + change).min(self.max_s).max(0.0);
    }
}

pub(crate) fn breath(world: &mut World) {
    let dt = world
        .resource::<PhysicsWorld>()
        .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
    let mut pawns: Vec<Entity> = world
        .query::<(Entity, &Breath)>()
        .iter(world)
        .map(|(e, _)| e)
        .collect();
    if pawns.is_empty() {
        return;
    }
    pawns.sort_unstable_by_key(|e| e.to_bits());
    let respawned: Vec<Entity> = world
        .read_events::<Respawned>()
        .iter()
        .map(|r| r.pawn)
        .collect();
    for pawn in pawns {
        let height = world.get::<MovementParams>(pawn).map_or_else(
            || MovementParams::default().standing_height(),
            |p| p.standing_height(),
        );
        let under = world
            .get::<CharacterMovement>(pawn)
            .is_some_and(|m| m.water_depth > height * MOUTH);
        if let Some(b) = world.get_mut::<Breath>(pawn) {
            if respawned.contains(&pawn) {
                b.left_s = b.max_s;
            }
            b.step(under, dt);
        }
    }
}
