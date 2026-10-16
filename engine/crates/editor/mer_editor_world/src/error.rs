//! The world editor's errors.

/// What can go wrong loading, saving and editing a level.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum WorldEditorError {
    #[error("region exceeds editor memory budget: needs {needed} bytes, budget {budget}")]
    OverBudget { needed: u64, budget: u64 },
    #[error("cell {0} is locked by {1}")]
    Locked(String, String),
    #[error("entity file {0} failed to load: {1}")]
    ActorFile(String, String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Invalid(String),
    #[error("there is no {0}")]
    NotFound(String),
    #[error("the GPU viewport is not available: {0}")]
    Gpu(String),
}

impl From<std::io::Error> for WorldEditorError {
    fn from(error: std::io::Error) -> Self {
        WorldEditorError::Io(error.to_string())
    }
}

impl From<WorldEditorError> for mer_editor_core::EditorError {
    fn from(error: WorldEditorError) -> Self {
        mer_editor_core::EditorError::Store(error.to_string())
    }
}
