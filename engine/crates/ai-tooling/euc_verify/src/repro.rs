//! `xtask repro <finding>`: rerun the command a finding carries.

use std::path::Path;
use std::process::Command;

use crate::finding::FindingStore;
use crate::VerifyError;

/// What a repro did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReproOutcome {
    pub command: Vec<String>,
    /// The rerun's exit code; `None` when it was stopped by a signal.
    pub code: Option<i32>,
}

impl ReproOutcome {
    /// True when the rerun failed again, as the finding says it does.
    pub fn reproduced(&self) -> bool {
        self.code != Some(0)
    }
}

/// Reruns finding `id` from the engine folder, with output to this process's terminal.
pub fn repro(
    project_root: &Path,
    store: &FindingStore,
    id: &str,
) -> Result<ReproOutcome, VerifyError> {
    let finding = store
        .get(id)?
        .ok_or_else(|| VerifyError::UnknownFinding(id.to_string()))?;
    let bundle = finding
        .repro
        .ok_or_else(|| VerifyError::tool("repro", format!("finding {id} has no repro command")))?;
    let (program, args) = bundle
        .rerun
        .split_first()
        .ok_or_else(|| VerifyError::tool("repro", format!("finding {id} has an empty rerun")))?;
    let status = Command::new(program)
        .args(args)
        .current_dir(project_root.join("engine"))
        .status()
        .map_err(|err| VerifyError::tool(program, err))?;
    Ok(ReproOutcome {
        command: bundle.rerun.clone(),
        code: status.code(),
    })
}
