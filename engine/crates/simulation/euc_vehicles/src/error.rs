//! Errors (vehicles spec, Public API sketch).

/// What can go wrong with a vehicle description or a vehicle.
///
/// `NoChassis` joins it with the spawner (VEH-02), which is the first code that can report it.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum VehicleError {
    /// The description cannot be simulated. The text names the field and what is wrong with it.
    #[error("invalid vehicle description: {0}")]
    InvalidDesc(String),
    /// Compact net state that was packed for a different description.
    #[error("net state does not match description layout")]
    NetStateMismatch,
}
