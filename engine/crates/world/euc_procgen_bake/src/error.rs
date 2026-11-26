use euc_procgen::ProcError;

/// Why a bake, or one of its files, was refused.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum BakeError {
    /// The bake file is not one this crate can read, or names something impossible.
    #[error("bake file: {0}")]
    Spec(String),
    /// The override file is not one this crate can read, or does not fit the bake.
    #[error("override file: {0}")]
    Overrides(String),
    /// A baked file does not read back.
    #[error("baked file: {0}")]
    Format(String),
    /// The graph did not compile or evaluate.
    #[error(transparent)]
    Proc(#[from] ProcError),
    /// A baked output could not be written into terrain's sources (PROC-21).
    #[error("terrain: {0}")]
    Terrain(String),
    /// The cook step failed: a content error with its reason, a cache error, or two cooks
    /// that did not agree.
    #[error("bake step: {0}")]
    Step(String),
}
