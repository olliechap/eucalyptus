//! Names the checks the workspace already runs, and the CI graph as data ([`CiPipeline`],
//! [`run_pipeline`], [`CiReport`]), the build profiles ([`BuildProfile`]), hot builds of plugin
//! libraries and their lint ([`hot`]), the codegen driver's steps ([`codegen`]) and the release
//! matrix ([`ReleaseMatrix`]).
//! Signed store packages are not built here.

#![forbid(unsafe_code)]

mod ci;
pub mod codegen;
pub mod hot;
mod profile;
mod release;
pub mod resume;
mod ship;
mod test_features;

pub use ci::{
    affected_crates, debug_setting, install_hint, owners_of, run_pipeline, step_limit_problems,
    tool_floor, tool_missing, CiPipeline, CiReport, CiSettings, CiStep, CiStepResult, GateTime,
    Member, PipelineStep, StepOutcome, StepStatus, DEBUG_SENSITIVE_CRATES, DEBUG_VARS,
    GATE_STEP_MARGIN_MIN, NIGHTLY, PRE_MERGE, PRE_MERGE_ID, REPORT_PATH,
};
pub use profile::{
    BuildHost, BuildPaths, BuildProfile, BuildSettings, CargoPlan, DebugInfo, Lto, OptLevel,
    ProfileSide, DEV_ONLY_FEATURES, MSVC_CMAKE_GENERATOR, MSVC_C_COMPILER, PROFILES,
};
pub use release::{ReleaseKind, ReleaseMatrix, ReleaseRow, RELEASE_MATRIX};
pub use ship::{check_shipped_features, enablers, forbidden_features, ShipTree};
pub use test_features::{is_test_only_feature, TEST_FEATURE_PREFIX, TEST_ONLY_FIXTURES};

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
