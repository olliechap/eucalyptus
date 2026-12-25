//! Errors (vehicles spec, Public API sketch).

use euc_asset_db::AssetId;
use euc_ecs::Entity;

/// What can go wrong with a vehicle description or a vehicle.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum VehicleError {
    /// The description cannot be simulated. The text names the field and what is wrong with it.
    #[error("invalid vehicle description: {0}")]
    InvalidDesc(String),
    /// Compact net state that was packed for a different description.
    #[error("net state does not match description layout")]
    NetStateMismatch,
    /// No [`crate::VehicleModel`] is loaded under this id.
    #[error("no vehicle model is loaded for asset {0}")]
    UnknownModel(AssetId),
    /// A vehicle was asked to start somewhere that is not a number, or not turned by a unit
    /// rotation.
    #[error("invalid vehicle spawn: {0}")]
    InvalidSpawn(String),
    /// A surface grip table that cannot be used. The text says why.
    #[error("invalid surface grip table: {0}")]
    InvalidSurfaces(String),
    /// A [`crate::KinematicPath`] that cannot be followed. The text says why.
    #[error("invalid kinematic path: {0}")]
    InvalidPath(&'static str),
    /// The entity is not a vehicle, its fidelity gives it no body, or no tick has made it one.
    #[error("vehicle {0:?} has no chassis body")]
    NoChassis(Entity),
    /// The plugin was installed on a world without physics.
    #[error("install PhysicsPlugin before VehiclesPlugin")]
    NoPhysics,
}
