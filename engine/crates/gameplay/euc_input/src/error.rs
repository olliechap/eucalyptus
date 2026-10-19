use crate::action::ActionId;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum InputError {
    #[error("unknown action {0:?}")]
    UnknownAction(ActionId),
    #[error("not a control: {0:?}")]
    BadControl(String),
    #[error("binding conflict: {0}")]
    BindingConflict(String),
    #[error("action {0} is required and would be left with no binding")]
    RequiredUnbound(String),
    #[error("no rebind is waiting on that ticket")]
    NoRebind,
    #[error("binding document: {0}")]
    Document(String),
    #[error("recording truncated or malformed: {0}")]
    Malformed(String),
    #[error("cannot encode: {0}")]
    Encode(String),
    #[error("input schema mismatch: expected {expected:016x}, got {got:016x}")]
    SchemaMismatch { expected: u64, got: u64 },
}
