//! What brains ask their pawns to do. Behaviour writes [`BrainActions`]; gameplay turns them into
//! the same controller input a player's device makes, under the game's rules. Behaviour never
//! moves a transform or changes health itself.

use euc_ecs::{Component, Entity, Event};
use euc_math::WorldPos;

/// A brain's requests this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BrainActions {
    /// Walk toward this point.
    pub move_to: Option<WorldPos>,
    /// Stop within this distance of `move_to`.
    pub arrive_m: f32,
    /// Face and aim at this point.
    pub look_at: Option<WorldPos>,
    pub fire: bool,
    pub aim: bool,
    pub reload: bool,
    /// Use what the pawn focuses.
    pub use_: bool,
    pub crouch: bool,
    pub sprint: bool,
    pub jump: bool,
    /// How much of the weapon's recoil to pull against while aiming, 0 to 1, as a player's hand
    /// does.
    pub recoil_comp: f32,
    /// Calls the police (BEH-11): `ai.decide` sends a [`crate::CallPolice`] when a think turns it
    /// on. Gameplay ignores it.
    pub call_police: bool,
}

impl Component for BrainActions {}

/// What happened to a request, reported by gameplay for the brain's next think.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionResult {
    Reached,
    Blocked,
    Fired,
    OutOfAmmo,
    Reloaded,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActionOutcome {
    pub entity: Entity,
    pub result: ActionResult,
}

impl Event for ActionOutcome {}
