//! What can go wrong, in words a person or an agent can act on.

use mer_agent_surface::Permission;

use crate::ids::{DocumentId, TxGroupId, TxId};

/// The shell's errors.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum EditorError {
    #[error("there is no command `{0}`")]
    UnknownCommand(String),
    #[error("{id} cannot run now: {reason}")]
    Disabled { id: String, reason: String },
    #[error("command {id} failed: {reason}")]
    Command { id: String, reason: String },
    #[error("the arguments for {id} are wrong: {reason}")]
    Args { id: String, reason: String },
    #[error("{id} needs the `{permission}` permission")]
    Permission { id: String, permission: Permission },
    #[error("nothing to undo in {0}")]
    NothingToUndo(DocumentId),
    #[error("nothing to redo in {0}")]
    NothingToRedo(DocumentId),
    #[error("the transaction changed nothing")]
    NothingChanged,
    #[error("there is no transaction {0}")]
    UnknownTx(TxId),
    #[error("there is no {0}")]
    UnknownGroup(TxGroupId),
    /// Someone else changed the same values since, so the step cannot be taken back as it was.
    #[error("{0}")]
    Conflict(String),
    /// The store could not read or write a target.
    #[error("{0}")]
    Store(String),
    #[error("the layout is not valid: {0}")]
    Layout(String),
    #[error("the journal could not be written: {0}")]
    Journal(String),
    #[error("a plugin named `{0}` is already loaded")]
    DuplicatePlugin(String),
    #[error("command `{0}` is registered twice")]
    DuplicateCommand(String),
}

/// Why a command failed while it ran. The dispatcher puts back whatever it had changed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct CommandError(pub String);

impl CommandError {
    pub fn new(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }
}

impl From<EditorError> for CommandError {
    fn from(error: EditorError) -> Self {
        Self(error.to_string())
    }
}

impl From<mer_reflect::ReflectError> for CommandError {
    fn from(error: mer_reflect::ReflectError) -> Self {
        Self(error.to_string())
    }
}

/// Why a command cannot run now. Shown as the disabled control's tooltip.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Disabled(pub String);

impl Disabled {
    pub fn new(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }
}
