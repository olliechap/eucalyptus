//! Why a module did not load, and what a running one did wrong.

use std::fmt;

use euc_script::wit::CapabilityGroup;
use euc_script::{ApiVersion, ScriptModuleId};

/// Why a module, a manifest or a binding was refused. Nothing changed: a refused reload leaves
/// the old module running.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WasmError {
    #[error("the module is {bytes} bytes, more than the {max} allowed")]
    TooLarge { bytes: usize, max: usize },
    #[error("not a module this sandbox runs: {0}")]
    Invalid(String),
    #[error(
        "this is a WASM component: supply the core module it was made from (what the compiler \
         writes, before `wasm-tools component new`)"
    )]
    Component,
    #[error("manifest: {0}")]
    Manifest(String),
    #[error(
        "API version {}.{} is not supported (this host has {}.{})",
        wanted.major, wanted.minor, host.major, host.minor
    )]
    ApiVersion {
        wanted: ApiVersion,
        host: ApiVersion,
    },
    #[error("the host has no import `{name}` in `{module}`")]
    UnknownImport { module: String, name: String },
    #[error("`{function}` needs capability `{group}`, which the manifest does not ask for")]
    CapabilityUndeclared {
        group: CapabilityGroup,
        function: String,
    },
    #[error("`{function}` needs capability `{group}`, which was not granted")]
    CapabilityDenied {
        group: CapabilityGroup,
        function: String,
    },
    #[error("`{name}` has the type {found}, not {want}")]
    Signature {
        name: String,
        want: String,
        found: String,
    },
    #[error("the module does not export `{0}`")]
    MissingExport(&'static str),
    #[error("over a limit: {0}")]
    Limit(String),
    #[error("host binding: {0}")]
    Binding(String),
    #[error("no WASM module {0:?}")]
    UnknownModule(ScriptModuleId),
    #[error("the sandbox panicked while loading the module: {0}")]
    Panicked(String),
}

/// What a guest did that stopped it. Its instance is dropped and never entered again; what it
/// wrote to the world before the fault stays.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WasmFault {
    /// A WASM trap, such as `unreachable` or a load out of bounds.
    #[error("trapped: {0}")]
    Trap(String),
    #[error("ran out of fuel")]
    OutOfFuel,
    #[error("ran out of stack")]
    StackOverflow,
    /// The guest gave the host a pointer it cannot use.
    #[error("gave the host a bad pointer: {what}")]
    GuestMemory { what: &'static str },
    /// A host function that cannot report an error could not be called, or was called where no
    /// host call is allowed.
    #[error("host function `{function}`: {message}")]
    HostCall { function: String, message: String },
    /// A host function or the interpreter panicked. The module is disabled whatever the fault
    /// policy says.
    #[error("the host panicked: {0}")]
    Panic(String),
}

/// A [`WasmFault`] on its way out through the interpreter.
#[derive(Debug)]
pub(crate) struct Raised(pub(crate) WasmFault);

impl fmt::Display for Raised {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl wasmi::errors::HostError for Raised {}

impl From<WasmFault> for wasmi::Error {
    fn from(fault: WasmFault) -> Self {
        wasmi::Error::host(Raised(fault))
    }
}

impl From<wasmi::Error> for WasmFault {
    fn from(err: wasmi::Error) -> Self {
        use wasmi::errors::{ErrorKind, FuelError, MemoryError, TableError};
        use wasmi::TrapCode;
        if let Some(Raised(fault)) = err.downcast_ref::<Raised>() {
            return fault.clone();
        }
        match err.kind() {
            ErrorKind::TrapCode(TrapCode::OutOfFuel)
            | ErrorKind::Fuel(FuelError::OutOfFuel { .. })
            | ErrorKind::Memory(MemoryError::OutOfFuel { .. })
            | ErrorKind::Table(TableError::OutOfFuel { .. }) => WasmFault::OutOfFuel,
            ErrorKind::TrapCode(TrapCode::StackOverflow) => WasmFault::StackOverflow,
            _ => WasmFault::Trap(err.to_string()),
        }
    }
}

/// What a caught panic said.
pub(crate) fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic without a message".to_string()
    }
}

/// `text` cut to at most `max` bytes, at a character boundary.
pub(crate) fn cut(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// A name a guest's bytes chose, fit for a message: short, and with no control character, which
/// could start a line of its own in a log or drive a terminal.
pub(crate) fn short(name: &str) -> String {
    cut(name, 200).replace(char::is_control, "\u{fffd}")
}
