//! The codegen driver's steps as data (BUILD-09): `xtask codegen` runs them in order and then
//! writes a freshness stamp; `xtask schema` runs only the reflection schema export.
//!
//! Each step execs a tool binary its owning module builds. The driver does not depend on those
//! crates: it looks for the tool's binary target in the workspace, and when a module has not
//! built its tool yet, the step fails and says which tool, from which crate and which spec, so
//! the error names the missing work rather than a Cargo message.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Where `xtask codegen` writes its outputs and stamp, relative to the engine workspace.
pub const CODEGEN_DIR: &str = "target/codegen";

/// One codegen step and the tool it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodegenStep {
    /// What the log calls it: `schema`.
    pub name: &'static str,
    /// The crate that builds the tool.
    pub package: &'static str,
    /// The tool's binary target.
    pub bin: &'static str,
    /// The module spec that owns the tool, under `docs/game-engine/modules/`.
    pub spec: &'static str,
    /// Its output folder under [`CODEGEN_DIR`], passed to the tool as `--out <dir>`.
    pub out: &'static str,
}

/// The steps `xtask codegen` runs, in the order the module spec gives (How it works, item 10).
/// The reflection steps before them, schema and cvar export, are in [`PLANNED_STEPS`] until
/// their tools exist (REFL-22), so the command can pass.
pub const CODEGEN_STEPS: &[CodegenStep] = &[CodegenStep {
    name: "script-bindgen",
    // The engine's own registry (SCRIPT-22): bindgen is a library, and the crate that
    // assembles the engine's script API builds the tool.
    package: "euc_script_engine_api",
    bin: "euc-script-bindgen",
    spec: "gameplay/scripting.md",
    out: "script",
}];

/// Steps whose tools reflection has not built yet (REFL-22): `xtask codegen` leaves them out,
/// and each goes back at the front of [`CODEGEN_STEPS`], in this order, in the change that
/// builds its tool. `xtask schema` runs the first and names the missing tool.
pub const PLANNED_STEPS: &[CodegenStep] = &[
    CodegenStep {
        name: "schema",
        package: "euc_reflect",
        bin: "euc-schema",
        spec: "core/reflection.md",
        out: "schema",
    },
    CodegenStep {
        name: "cvars",
        package: "euc_reflect",
        bin: "euc-cvar-export",
        spec: "core/reflection.md",
        out: "cvars",
    },
];

/// The step `xtask schema` runs.
pub fn schema_step() -> &'static CodegenStep {
    &PLANNED_STEPS[0]
}

impl CodegenStep {
    /// `cargo run` for the tool, writing into its folder under `workspace`.
    pub fn cargo_args(&self, workspace: &Path) -> Vec<String> {
        vec![
            "run".into(),
            "-q".into(),
            "-p".into(),
            self.package.into(),
            "--bin".into(),
            self.bin.into(),
            "--".into(),
            "--out".into(),
            workspace
                .join(CODEGEN_DIR)
                .join(self.out)
                .display()
                .to_string(),
        ]
    }

    /// The error when the tool is not in the workspace.
    pub fn missing(&self) -> String {
        format!(
            "codegen step {} needs the {} tool (binary target `{}` of crate {}), which is not built \
             yet; it belongs to docs/game-engine/modules/{}",
            self.name, self.bin, self.bin, self.package, self.spec
        )
    }
}

/// What one step did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodegenOutcome {
    Ran { ms: u64 },
    Failed(String),
    Missing(String),
}

/// The freshness stamp `xtask codegen` writes when every step ran: the commit and each step's
/// time, so a consumer can tell generated files from stale ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodegenStamp {
    pub commit: String,
    pub steps: Vec<(String, CodegenOutcome)>,
}

impl CodegenStamp {
    pub const FILE: &'static str = "stamp.json";

    pub fn ok(&self) -> bool {
        self.steps
            .iter()
            .all(|(_, outcome)| matches!(outcome, CodegenOutcome::Ran { .. }))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_run_in_the_spec_order_and_name_their_owner() {
        let names: Vec<&str> = CODEGEN_STEPS.iter().map(|s| s.name).collect();
        assert_eq!(names, ["script-bindgen"]);
        // REFL-22: the reflection steps wait for their tools, schema first.
        let planned: Vec<&str> = PLANNED_STEPS.iter().map(|s| s.name).collect();
        assert_eq!(planned, ["schema", "cvars"]);
        assert_eq!(schema_step().bin, "euc-schema");
        let missing = CODEGEN_STEPS[0].missing();
        assert!(missing.contains("euc-script-bindgen"), "{missing}");
        assert!(missing.contains("gameplay/scripting.md"), "{missing}");
        let args = schema_step().cargo_args(Path::new("/ws"));
        assert_eq!(
            args[..6],
            ["run", "-q", "-p", "euc_reflect", "--bin", "euc-schema"]
        );
        assert!(args.last().unwrap().ends_with("codegen/schema"));
    }

    #[test]
    fn a_stamp_is_fresh_only_when_every_step_ran() {
        let mut stamp = CodegenStamp {
            commit: "abc".into(),
            steps: vec![("schema".into(), CodegenOutcome::Ran { ms: 3 })],
        };
        assert!(stamp.ok());
        stamp
            .steps
            .push(("cvars".into(), CodegenOutcome::Missing("no tool".into())));
        assert!(!stamp.ok());
    }
}
