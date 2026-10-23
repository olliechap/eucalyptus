use euc_ecs::Entity;

/// Errors from the gameplay framework's public calls. Saves have their own [`crate::SaveError`].
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum GameplayError {
    #[error("entity {0:?} is not a pawn")]
    NotAPawn(Entity),
    #[error("entity {0:?} is not a player controller")]
    NotAController(Entity),
    #[error("pawn {pawn:?} is already possessed by {by:?}")]
    AlreadyPossessed { pawn: Entity, by: Entity },
    #[error("entity {0:?} is not alive")]
    Dead(Entity),
    #[error("movement params: {0}")]
    InvalidParams(String),
    #[error("scenario: {0}")]
    InvalidScenario(String),
    #[error("camera params: {0}")]
    InvalidCamera(String),
    #[error("install euc_physics::PhysicsPlugin before GameplayPlugin")]
    PhysicsMissing,
    #[error("physics: {0}")]
    Physics(String),
    #[error("tags: {0}")]
    Tag(String),
    #[error("attributes: {0}")]
    Attribute(String),
}
