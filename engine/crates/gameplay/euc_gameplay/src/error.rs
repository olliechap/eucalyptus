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
    InvalidCamera(#[from] euc_gameplay_camera::CameraError),
    #[error("install euc_physics::PhysicsPlugin before GameplayPlugin")]
    PhysicsMissing,
    #[error("physics: {0}")]
    Physics(String),
    #[error("tags: {0}")]
    Tag(String),
    #[error("attributes: {0}")]
    Attribute(String),
    #[error("effects: {0}")]
    Effect(String),
    #[error("effect `{effect}` refused: {why}")]
    EffectRefused { effect: String, why: &'static str },
    #[error("invalid asset: {0}")]
    InvalidAsset(String),
    #[error("entity {0:?} has no attribute set")]
    NoAttributes(Entity),
    #[error("smoke spawn refused: its volume is not valid")]
    InvalidSmoke,
    #[error("smoke spawn refused: {max} sight blockers are live")]
    TooManySightBlockers { max: usize },
    #[error("smoke spawn refused: it starts at tick {start}, before the sight tick {now}")]
    SmokeStartsInThePast { start: u64, now: u64 },
    #[error("entity {0:?} is not alive")]
    NoEntity(Entity),
}
