//! Gameplay's networked declarations (GAME-13): the wire mirrors of a pawn's state, and one
//! registration that runs the same pawn step on the server and in each client's prediction.
//!
//! `euc_gameplay` and `euc_gameplay_weapons` stay free of networking; this crate depends on
//! them, never the other way, and never on `euc_gameplay_camera`, so camera shake and other
//! cosmetic layers cannot reach predicted state.
//!
//! How a networked pawn runs:
//! - On the server, the game spawns a pawn as usual (`spawn_player`) and calls
//!   [`make_networked`] with its replication class, then gives it an `Owner`. Its mirrors
//!   ([`NetPawn`], [`NetPawnMotion`], [`NetAimStance`], [`NetPawnRig`]) are now its state, and
//!   `ExternalStep` keeps `gameplay.movement` off it.
//! - [`GameplayNetPlugin::register`] adds the predicted mirrors and the `gameplay_net.pawn`
//!   step to the `Prediction` both sides' netcode plugins take, so the server steps owned pawns
//!   with their owners' input and each client predicts its own. The step loads the mirrors into
//!   `CharacterMovement` and `AimStance` (probing the ground body again), advances the stance,
//!   runs `step_movement` and stores the result back, with the pawn's transform, movement and
//!   `PawnInput` as caches the rest of gameplay reads.
//! - On a client, `gameplay_net.follow_pawns` gives each replicated pawn its gameplay
//!   components the first time, applies its eye and aim rig, and moves each pawn it does not
//!   predict to its newest server state. So `eye_of` and the aim solve read, through those
//!   caches, only `NetPawn`, `NetAimStance` and `NetPawnRig`, which is what NETC-06 rewinds.
//!
//! The server stays authoritative: clients only predict, and every outcome comes from the
//! server's state.

mod mirror;
mod plugin;

pub use mirror::{
    load_movement, on_grid, NetAimStance, NetMode, NetPawn, NetPawnMotion, NetPawnRig, NetShoulder,
};
pub use plugin::{
    make_networked, GameplayNetPlugin, NetIntent, NetPawnParams, NetSide, FOLLOW_PAWNS, HAND_OVER,
    PAWN_STEP, PUBLISH_RIGS,
};
