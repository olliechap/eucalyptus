//! `VerifyError`: what can go wrong in gates, goldens, sessions and stores.

use std::io;
use std::path::Path;

use crate::gate::GateId;

/// Verification errors. None of them panic; a gate that cannot run is reported, not skipped.
#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    #[error("gate {0:?} not found")]
    UnknownGate(GateId),
    #[error("session error: {0}")]
    Session(String),
    #[error("golden store error: {0}")]
    Golden(String),
    /// A golden approval came from an agent. Only a person approves goldens (VER-D3).
    #[error("only a person can approve a golden, and {0} is an agent")]
    AgentApproval(String),
    #[error("runner class {0} unavailable")]
    RunnerUnavailable(String),
    #[error("finding {0} not found")]
    UnknownFinding(String),
    /// A file that does not read as the format it should be in.
    #[error("{path}: {message}")]
    Parse { path: String, message: String },
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: io::Error,
    },
    /// `cargo metadata`, `git` or another tool the gates run could not be run or read.
    #[error("{tool}: {message}")]
    Tool { tool: String, message: String },
    #[error("image: {0}")]
    Image(String),
    #[error("scenario {id}: {message}")]
    Scenario { id: String, message: String },
    #[error("perf: {0}")]
    Perf(String),
    /// A hidden-variant store that failed to read, or output of a hidden-variant run that the
    /// guard found variant content in (VER-38). Never holds the content or where the store is.
    #[error("hidden variants: {0}")]
    Hidden(String),
}

impl VerifyError {
    /// An IO error on `path`.
    pub fn io(path: &Path, source: io::Error) -> Self {
        VerifyError::Io {
            path: path.display().to_string(),
            source,
        }
    }

    /// A parse error in `path`.
    pub fn parse(path: impl AsRef<Path>, message: impl ToString) -> Self {
        VerifyError::Parse {
            path: path.as_ref().display().to_string(),
            message: message.to_string(),
        }
    }

    pub fn tool(tool: &str, message: impl ToString) -> Self {
        VerifyError::Tool {
            tool: tool.to_string(),
            message: message.to_string(),
        }
    }
}
