//! Names the checks the workspace already runs, and the CI graph as data ([`CiPipeline`],
//! [`run_pipeline`], [`CiReport`]).
//! Signed store packages are not built here.

#![forbid(unsafe_code)]

mod ci;

pub use ci::{
    affected_crates, run_pipeline, CiPipeline, CiReport, CiSettings, CiStep, CiStepResult, Member,
    PipelineStep, StepOutcome, StepStatus, PRE_MERGE, REPORT_PATH,
};

pub fn required_checks() -> &'static [&'static str] {
    &["cargo test", "cargo run -p xtask -- check-deps"]
}

pub fn policy_files() -> &'static [&'static str] {
    &["deny.toml", "rust-toolchain.toml"]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_name_the_workspace_commands() {
        assert!(required_checks().contains(&"cargo test"));
        assert!(policy_files().contains(&"deny.toml"));
    }
}
