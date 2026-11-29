//! Verification: the gates a change must pass, and the machinery behind them.
//!
//! - [`gate`]: [`Gate`] definitions, read from `verify/gates/*.ron` (a protected path).
//! - [`suite`]: [`TestSuite::impacted`] picks the gates a change must pass, and says why.
//! - [`runner`]: [`GateRunner`] runs them as processes and writes a [`GateReport`].
//! - [`finding`]: every failure becomes a [`Finding`], deduplicated by signature, with a
//!   repro command that [`repro::repro`] reruns (`cargo run -p xtask -- repro F-2026-0001`).
//! - [`image`]: PNG images and [`flip`], a FLIP-like perceptual difference with a heatmap.
//! - [`golden`]: [`GoldenStore`]: approved goldens under `goldens/` (a protected path) and
//!   the proposals that change them, approved only by a person through the task board.
//! - [`determinism`]: runs a simulation with one worker and with several and names the first
//!   divergent tick, component, entities and writing systems.
//! - [`perf`]: perf baselines under `verify/baselines/` and [`perf::compare_perf`] (hard limit,
//!   then a Mann-Whitney U test); [`budgets`] keeps the baselines in line with every landed
//!   module's "Performance budgets" table (`cargo run -p xtask -- budgets-sync`).
//! - [`scenario`]: headless scenarios run through a [`scenario::HeadlessSession`], such as an
//!   engine-mcp session on a tool registry ([`scenario::McpSession`]).
//! - [`shots`]: a gate's screenshots (`{shots}`) compared with per-test image goldens on this
//!   machine's platform and GPU class.
//! - [`surface`]: the `SurfaceContract` gate: every tool example run in a fresh session, its
//!   output checked against the tool's output schema.
//! - [`freshness`]: the `DocFreshness` gate's check of each module spec's agent-surface table
//!   against engine-mcp's catalogue export.
//! - [`hidden`]: hidden variants (VER-38): the families a gate runs and the guard over
//!   everything the run leaves for an agent to read.
//! - [`VerifyError`]: every failure, as a value.
//!
//! The `euc-verify` binary is the command line over all of it (`euc-verify help`).
//!
//! The test attribute and fixtures every crate uses are in `euc_verify_harness`. The older
//! helpers below ([`golden_bytes`], [`PerfGate`], [`sequences_match`], [`Traversal`]) stay for
//! callers that compare bytes or walk waypoints.

#![forbid(unsafe_code)]

pub mod budgets;
pub mod determinism;
mod error;
pub mod finding;
pub mod freshness;
pub mod gate;
pub mod golden;
pub mod graph;
pub mod hidden;
pub mod image;
pub mod instr;
pub mod mutation;
pub mod perf;
pub mod quarantine;
pub mod report;
pub mod repro;
pub mod runner;
pub mod scenario;
pub mod settings;
pub mod shots;
pub mod suite;
pub mod surface;

pub use error::VerifyError;
pub use finding::{Finding, FindingDraft, FindingKind, FindingStore, Severity};
pub use gate::{Gate, GateId, GateKind, GateRegistry, GateRun, PathSet, Trigger};
pub use golden::{
    Artefact, Comparator, Comparison, FsGoldenStore, GoldenEntry, GoldenKey, GoldenStore,
    Principal, Proposal, ProposalReview, ProposalStatus, TaskBoard,
};
pub use graph::CrateGraph;
pub use image::{flip, FlipResult, Image, Rect};
pub use report::{BuildRef, GateOutcome, GateReport, GateResult, Verdict};
pub use runner::GateRunner;
pub use settings::VerifySettings;
pub use suite::{ChangedPath, ImpactHints, SelectionReason, TestSuite};

/// Ok when two byte strings are equal.
pub fn golden_bytes(actual: &[u8], expected: &[u8]) -> Result<(), String> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "golden mismatch: {} bytes vs {}",
            actual.len(),
            expected.len()
        ))
    }
}

/// A single-sample time limit.
#[derive(Clone, Copy, Debug)]
pub struct PerfGate {
    pub name: &'static str,
    pub limit_ns: u128,
}

impl PerfGate {
    pub fn allow(self, elapsed_ns: u128) -> bool {
        elapsed_ns <= self.limit_ns
    }
}

/// True when two recorded sequences are equal.
pub fn sequences_match<T: PartialEq>(left: &[T], right: &[T]) -> bool {
    left == right
}

/// A cursor over waypoints, in order.
#[derive(Clone, Debug)]
pub struct Traversal {
    points: Vec<[f32; 3]>,
    cursor: usize,
}

impl Traversal {
    pub fn new(points: Vec<[f32; 3]>) -> Self {
        Self { points, cursor: 0 }
    }
}

impl Iterator for Traversal {
    type Item = [f32; 3];

    fn next(&mut self) -> Option<[f32; 3]> {
        let point = self.points.get(self.cursor).copied()?;
        self.cursor += 1;
        Some(point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_perf_replay_and_traversal() {
        assert!(golden_bytes(&[1, 2], &[1, 2]).is_ok());
        assert!(golden_bytes(&[1], &[2]).is_err());
        let gate = PerfGate {
            name: "frame",
            limit_ns: 1_000,
        };
        assert!(gate.allow(10));
        assert!(!gate.allow(2_000));
        assert!(sequences_match(&[1, 2], &[1, 2]));
        let mut path = Traversal::new(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
        assert_eq!(path.next(), Some([0.0, 0.0, 0.0]));
        assert_eq!(path.next(), Some([1.0, 0.0, 0.0]));
        assert_eq!(path.next(), None);
    }
}
