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
    /// The entity is not a vehicle, its description names no parts that can be damaged, or no tick
    /// has given it its damage.
    #[error("vehicle {0:?} has no damage")]
    NoDamage(Entity),
    /// The model has no damage component of this number.
    #[error("no damage component {0}")]
    UnknownDamageComponent(u8),
    /// An amount of damage that is negative or not a number.
    #[error("{0} is no amount of damage")]
    InvalidDamage(f32),
    /// This world does not decide damage: [`crate::VehicleSettings::takes_damage`] is off.
    #[error("vehicles take no damage in this world")]
    DamageOff,
    /// The vehicle cannot be put back on its wheels where it is. The text says why.
    #[error("cannot repair the vehicle here: {0}")]
    CannotRepair(&'static str),
    /// A vehicle cannot stand where it was to be placed. The text says why.
    #[error("cannot place vehicle {0:?} there: {1}")]
    CannotPlace(Entity, &'static str),
    /// The entity is not a vehicle, its fidelity gives it no body, or no tick has made it one.
    #[error("vehicle {0:?} has no chassis body")]
    NoChassis(Entity),
    /// The plugin was installed on a world without physics.
    #[error("install PhysicsPlugin before VehiclesPlugin")]
    NoPhysics,
}
