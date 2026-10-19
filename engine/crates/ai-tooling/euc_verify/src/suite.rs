//! Suite selection: which gates a change must pass, and why each one is in.
//!
//! Selection is conservative (VER-D6). A changed crate pulls in every crate that depends on it;
//! impact hints only narrow that set when they are given. A workspace manifest or toolchain
//! change pulls in every crate. Always-on gates are always in. A gate whose definition file the
//! change touches, deletes included, is in too: a change cannot remove a gate from its own suite.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::gate::{git, GateId, GateRegistry, Trigger};
use crate::VerifyError;

/// How a path changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

/// One changed path, relative to the project root with `/` separators.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedPath {
    pub path: String,
    pub kind: ChangeKind,
}

impl ChangedPath {
    pub fn modified(path: impl Into<String>) -> Self {
        Self {
            path: path.into().replace('\\', "/"),
            kind: ChangeKind::Modified,
        }
    }

    pub fn deleted(path: impl Into<String>) -> Self {
        Self {
            path: path.into().replace('\\', "/"),
            kind: ChangeKind::Deleted,
        }
    }

    pub fn added(path: impl Into<String>) -> Self {
        Self {
            path: path.into().replace('\\', "/"),
            kind: ChangeKind::Added,
        }
    }
}

/// The paths a change touches, read from git: committed since `base` plus anything uncommitted.
pub fn changed_paths(project_root: &Path, base: &str) -> Result<Vec<ChangedPath>, VerifyError> {
    let mut out: Vec<ChangedPath> = Vec::new();
    let diff = git(
        project_root,
        &["diff", "--name-status", "--no-renames", base],
    )?;
    let untracked = git(
        project_root,
        &["ls-files", "--others", "--exclude-standard"],
    )?;
    for line in diff.lines() {
        let Some((status, path)) = line.split_once('\t') else {
            continue;
        };
        let kind = match status.chars().next() {
            Some('A') => ChangeKind::Added,
            Some('D') => ChangeKind::Deleted,
            _ => ChangeKind::Modified,
        };
        out.push(ChangedPath {
            path: path.to_string(),
            kind,
        });
    }
    for path in untracked.lines() {
        if !out.iter().any(|known| known.path == path) {
            out.push(ChangedPath::added(path));
        }
    }
    Ok(out)
}

/// Hints from engine-mcp's symbol search: paths whose tests reach the changed items. Empty
/// hints mean the full reverse-dependency set runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactHints {
    pub paths: Vec<String>,
    pub tests: Vec<String>,
}

impl ImpactHints {
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.tests.is_empty()
    }
}

/// The change a suite was selected for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRef {
    /// The git revision the change is measured from, when known.
    pub base: Option<String>,
    pub paths: Vec<ChangedPath>,
}

/// Why a gate is in a suite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SelectionReason {
    /// The gate runs for every change.
    AlwaysOn,
    /// Every gate at the trigger, as for a nightly run.
    All,
    /// A crate in the gate's scope changed.
    Changed {
        #[serde(rename = "crate")]
        krate: String,
    },
    /// A crate in the gate's scope depends on a changed crate.
    ReverseDependency {
        #[serde(rename = "crate")]
        krate: String,
        of: String,
    },
    /// A changed path matched one of the gate's globs.
    Path { path: String, glob: String },
    /// The change touches the file that defines the gate.
    GateFileChanged { file: String },
    /// A workspace-wide file changed, such as `engine/Cargo.toml`.
    Workspace { path: String },
}

/// The set of gates that must pass for a change at a trigger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestSuite {
    pub change: Option<ChangeRef>,
    pub trigger: Trigger,
    pub gates: Vec<GateId>,
    /// Why each gate is included; a gate may have several reasons.
    pub reason: Vec<(GateId, SelectionReason)>,
    /// The crates the change reaches. Gates with `{crates}` run for these.
    pub crates: Vec<String>,
    /// True when every crate is in play (a workspace file changed, or `all`).
    pub whole_workspace: bool,
}

/// Files whose change puts every crate in play.
const WORKSPACE_FILES: [&str; 5] = [
    "engine/Cargo.toml",
    "engine/Cargo.lock",
    "engine/rust-toolchain.toml",
    "engine/deny.toml",
    "rust-toolchain.toml",
];

impl TestSuite {
    /// Gates for changed paths: always-on, scope matches against the changed crates and their
    /// reverse dependencies (narrowed by `hints` when there are any), path globs, and gates whose
    /// files the change touches.
    pub fn impacted(
        changed: &[ChangedPath],
        hints: &ImpactHints,
        trigger: Trigger,
        registry: &GateRegistry,
    ) -> TestSuite {
        let graph = registry.crates();
        let workspace_path = changed
            .iter()
            .find(|change| {
                WORKSPACE_FILES.contains(&change.path.as_str())
                    || change.path.starts_with("engine/.cargo/")
            })
            .map(|change| change.path.clone());
        // Crate -> how it is reached: None when it changed itself, Some(of) for a dependent.
        let mut reached: Vec<(String, Option<String>)> = Vec::new();
        let mut reach = |krate: &str, of: Option<&str>| {
            if !reached.iter().any(|(name, _)| name == krate) {
                reached.push((krate.to_string(), of.map(str::to_string)));
            }
        };
        let changed_crates: BTreeSet<&str> = changed
            .iter()
            .filter_map(|change| graph.crate_of(&change.path))
            .collect();
        for krate in &changed_crates {
            reach(krate, None);
        }
        let hinted: BTreeSet<&str> = hints
            .paths
            .iter()
            .filter_map(|path| graph.crate_of(path))
            .collect();
        for krate in &changed_crates {
            for dependent in graph.reverse_closure(krate) {
                if hints.is_empty() || hinted.contains(dependent.as_str()) {
                    reach(&dependent, Some(krate));
                }
            }
        }
        let whole_workspace = workspace_path.is_some();
        if whole_workspace {
            for krate in graph.names() {
                reach(krate, None);
            }
        }
        reached.sort();

        let mut reason = Vec::new();
        for gate in registry.gates() {
            if !gate.runs_at(trigger) {
                continue;
            }
            let mut add = |why: SelectionReason| reason.push((gate.id.clone(), why));
            if gate.scope.always {
                add(SelectionReason::AlwaysOn);
            }
            if let Some(file) = &gate.source {
                if changed.iter().any(|change| &change.path == file) {
                    add(SelectionReason::GateFileChanged { file: file.clone() });
                }
            }
            if let (Some(path), false) = (&workspace_path, gate.scope.crates.is_empty()) {
                add(SelectionReason::Workspace { path: path.clone() });
            } else if let Some((krate, of)) = reached
                .iter()
                .find(|(krate, _)| gate.scope.covers_crate(krate))
            {
                add(match of {
                    None => SelectionReason::Changed {
                        krate: krate.clone(),
                    },
                    Some(of) => SelectionReason::ReverseDependency {
                        krate: krate.clone(),
                        of: of.clone(),
                    },
                });
            }
            if let Some((path, glob)) = changed.iter().find_map(|change| {
                gate.scope
                    .matching_path(&change.path)
                    .map(|glob| (change.path.clone(), glob.to_string()))
            }) {
                add(SelectionReason::Path { path, glob });
            }
        }
        let mut gates: Vec<GateId> = reason.iter().map(|(id, _)| id.clone()).collect();
        gates.dedup();
        TestSuite {
            change: Some(ChangeRef {
                base: None,
                paths: changed.to_vec(),
            }),
            trigger,
            gates,
            reason,
            crates: reached.into_iter().map(|(krate, _)| krate).collect(),
            whole_workspace,
        }
    }

    /// Every gate that runs at `trigger`, over the whole workspace.
    pub fn all(trigger: Trigger, registry: &GateRegistry) -> TestSuite {
        let gates: Vec<GateId> = registry
            .gates()
            .iter()
            .filter(|gate| gate.runs_at(trigger))
            .map(|gate| gate.id.clone())
            .collect();
        TestSuite {
            change: None,
            trigger,
            reason: gates
                .iter()
                .map(|id| (id.clone(), SelectionReason::All))
                .collect(),
            gates,
            crates: registry.crates().names().map(str::to_string).collect(),
            whole_workspace: true,
        }
    }

    /// The crates gate `scope` runs for in this suite.
    pub fn crates_for(&self, scope: &crate::gate::PathSet) -> Vec<String> {
        self.crates
            .iter()
            .filter(|krate| scope.covers_crate(krate))
            .cloned()
            .collect()
    }

    /// The reasons recorded for one gate.
    pub fn reasons<'a>(&'a self, gate: &'a GateId) -> impl Iterator<Item = &'a SelectionReason> {
        self.reason
            .iter()
            .filter(move |(id, _)| id == gate)
            .map(|(_, why)| why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::{FlakePolicy, Gate, GateKind, GateRun, PathSet};
    use crate::graph::CrateGraph;
    use euc_math::{Rng, StreamId};

    fn gate(id: &str, scope: PathSet, source: &str) -> Gate {
        Gate {
            id: GateId::new(id),
            kind: GateKind::Unit,
            scope,
            triggers: vec![Trigger::PreMerge, Trigger::Nightly],
            thresholds: Default::default(),
            owner: "qa-lead".into(),
            timeout_s: 60,
            flake_policy: FlakePolicy::default(),
            hidden_variants: false,
            shots: None,
            run: GateRun::External,
            source: Some(source.into()),
        }
    }

    fn crates(names: &[&str]) -> PathSet {
        PathSet {
            crates: names.iter().map(|n| n.to_string()).collect(),
            ..PathSet::default()
        }
    }

    /// math <- ecs <- renderer <- editor; physics <- gameplay; docs-only gate; always-on lint.
    fn registry() -> GateRegistry {
        let graph = CrateGraph::from_rows(&[
            ("euc_math", "engine/crates/core/euc_math", &[]),
            ("euc_ecs", "engine/crates/core/euc_ecs", &["euc_math"]),
            (
                "euc_renderer",
                "engine/crates/rendering/euc_renderer",
                &["euc_ecs"],
            ),
            (
                "euc_editor",
                "engine/crates/editor/euc_editor",
                &["euc_renderer"],
            ),
            (
                "euc_physics",
                "engine/crates/simulation/euc_physics",
                &["euc_math"],
            ),
            (
                "euc_gameplay",
                "engine/crates/gameplay/euc_gameplay",
                &["euc_physics"],
            ),
        ]);
        let gates = vec![
            gate(
                "gate.clippy",
                PathSet {
                    always: true,
                    ..PathSet::default()
                },
                "verify/gates/engine.ron",
            ),
            gate("gate.unit", crates(&["*"]), "verify/gates/engine.ron"),
            gate(
                "gate.render",
                crates(&["euc_renderer"]),
                "verify/gates/render.ron",
            ),
            gate(
                "gate.gameplay",
                crates(&["euc_gameplay"]),
                "verify/gates/game.ron",
            ),
            gate(
                "gate.docs",
                PathSet {
                    paths: vec!["docs/**/*.md".into()],
                    ..PathSet::default()
                },
                "verify/gates/docs.ron",
            ),
        ];
        GateRegistry::new(gates, graph).unwrap()
    }

    fn ids(suite: &TestSuite) -> Vec<&str> {
        suite.gates.iter().map(GateId::as_str).collect()
    }

    #[test]
    fn a_changed_crate_pulls_its_reverse_dependencies() {
        let registry = registry();
        let suite = TestSuite::impacted(
            &[ChangedPath::modified(
                "engine/crates/core/euc_ecs/src/lib.rs",
            )],
            &ImpactHints::default(),
            Trigger::PreMerge,
            &registry,
        );
        assert_eq!(suite.crates, ["euc_ecs", "euc_editor", "euc_renderer"]);
        assert_eq!(ids(&suite), ["gate.clippy", "gate.render", "gate.unit"]);
        assert_eq!(
            suite.reasons(&GateId::new("gate.render")).next(),
            Some(&SelectionReason::ReverseDependency {
                krate: "euc_renderer".into(),
                of: "euc_ecs".into()
            })
        );
        assert_eq!(
            suite.reasons(&GateId::new("gate.unit")).next(),
            Some(&SelectionReason::Changed {
                krate: "euc_ecs".into()
            })
        );
    }

    #[test]
    fn hints_narrow_dependents_but_never_the_changed_crate() {
        let registry = registry();
        let hints = ImpactHints {
            paths: vec!["engine/crates/editor/euc_editor/src/lib.rs".into()],
            tests: Vec::new(),
        };
        let suite = TestSuite::impacted(
            &[ChangedPath::modified(
                "engine/crates/core/euc_ecs/src/lib.rs",
            )],
            &hints,
            Trigger::PreMerge,
            &registry,
        );
        assert_eq!(suite.crates, ["euc_ecs", "euc_editor"]);
        assert!(!ids(&suite).contains(&"gate.render"));
    }

    #[test]
    fn a_gate_the_diff_tries_to_delete_is_still_selected() {
        let registry = registry();
        // The change deletes the gameplay gate's file and touches nothing it covers. The
        // registry comes from the base revision, so the gate is still there, and its deleted
        // file selects it.
        let suite = TestSuite::impacted(
            &[ChangedPath::deleted("verify/gates/game.ron")],
            &ImpactHints::default(),
            Trigger::PreMerge,
            &registry,
        );
        assert_eq!(ids(&suite), ["gate.clippy", "gate.gameplay"]);
        assert_eq!(
            suite.reasons(&GateId::new("gate.gameplay")).next(),
            Some(&SelectionReason::GateFileChanged {
                file: "verify/gates/game.ron".into()
            })
        );
        // Loading with a base keeps base gates the working tree deleted.
        let base = registry.gates().to_vec();
        let head: Vec<Gate> = base
            .iter()
            .filter(|gate| gate.id.as_str() != "gate.gameplay")
            .cloned()
            .collect();
        let merged = crate::gate::merge_base(base, head);
        assert!(merged.iter().any(|g| g.id.as_str() == "gate.gameplay"));
    }

    #[test]
    fn docs_and_workspace_files_select_by_path_and_by_everything() {
        let registry = registry();
        let docs = TestSuite::impacted(
            &[ChangedPath::modified("docs/game-engine/README.md")],
            &ImpactHints::default(),
            Trigger::PreMerge,
            &registry,
        );
        assert_eq!(ids(&docs), ["gate.clippy", "gate.docs"]);
        assert!(docs.crates.is_empty());
        let manifest = TestSuite::impacted(
            &[ChangedPath::modified("engine/Cargo.toml")],
            &ImpactHints::default(),
            Trigger::PreMerge,
            &registry,
        );
        assert!(manifest.whole_workspace);
        assert_eq!(manifest.crates.len(), 6);
        assert_eq!(
            ids(&manifest),
            ["gate.clippy", "gate.gameplay", "gate.render", "gate.unit"]
        );
        let release = TestSuite::impacted(
            &[ChangedPath::modified(
                "engine/crates/core/euc_ecs/src/lib.rs",
            )],
            &ImpactHints::default(),
            Trigger::Release,
            &registry,
        );
        assert!(release.gates.is_empty(), "no gate here runs at release");
        let all = TestSuite::all(Trigger::Nightly, &registry);
        assert_eq!(all.gates.len(), 5);
    }

    /// Random gate graphs and diffs, 1000 cases: selection always holds every always-on gate at
    /// the trigger, and every gate whose file the diff touches.
    #[test]
    fn selection_is_a_superset_of_the_always_on_set() {
        let mut rng = Rng::stream(2026, StreamId::from_name("euc_verify.suite.property"));
        for case in 0..1000 {
            let count = 1 + rng.range_u32(0..8) as usize;
            let names: Vec<String> = (0..count).map(|i| format!("c{i}")).collect();
            let rows: Vec<(String, String, Vec<String>)> = (0..count)
                .map(|i| {
                    let deps = (0..i)
                        .filter(|_| rng.range_u32(0..3) == 0)
                        .map(|j| names[j].clone())
                        .collect();
                    (names[i].clone(), format!("engine/{}", names[i]), deps)
                })
                .collect();
            let borrowed: Vec<(&str, &str, Vec<&str>)> = rows
                .iter()
                .map(|(n, d, deps)| {
                    (
                        n.as_str(),
                        d.as_str(),
                        deps.iter().map(String::as_str).collect(),
                    )
                })
                .collect();
            let table: Vec<(&str, &str, &[&str])> = borrowed
                .iter()
                .map(|(n, d, deps)| (*n, *d, deps.as_slice()))
                .collect();
            let graph = CrateGraph::from_rows(&table);
            let mut gates = Vec::new();
            for g in 0..(1 + rng.range_u32(0..10)) {
                let mut scope = PathSet {
                    always: rng.range_u32(0..3) == 0,
                    ..PathSet::default()
                };
                if rng.range_u32(0..2) == 0 {
                    scope
                        .crates
                        .push(names[rng.range_u32(0..count as u32) as usize].clone());
                }
                let mut gate = gate(
                    &format!("g{g}"),
                    scope,
                    &format!("verify/gates/f{}.ron", g % 3),
                );
                if rng.range_u32(0..4) == 0 {
                    gate.triggers = vec![Trigger::Nightly];
                }
                gates.push(gate);
            }
            let registry = GateRegistry::new(gates, graph).unwrap();
            let changed: Vec<ChangedPath> = (0..rng.range_u32(0..4))
                .map(|_| match rng.range_u32(0..3) {
                    0 => ChangedPath::modified(format!(
                        "engine/{}/src/lib.rs",
                        names[rng.range_u32(0..count as u32) as usize]
                    )),
                    1 => ChangedPath::deleted(format!("verify/gates/f{}.ron", rng.range_u32(0..3))),
                    _ => ChangedPath::modified("docs/x.md"),
                })
                .collect();
            let suite = TestSuite::impacted(
                &changed,
                &ImpactHints::default(),
                Trigger::PreMerge,
                &registry,
            );
            for gate in registry.gates() {
                let touched = changed
                    .iter()
                    .any(|c| Some(&c.path) == gate.source.as_ref());
                if gate.runs_at(Trigger::PreMerge) && (gate.scope.always || touched) {
                    assert!(
                        suite.gates.contains(&gate.id),
                        "case {case}: {} missing from {:?}",
                        gate.id,
                        suite.gates
                    );
                }
                if !gate.runs_at(Trigger::PreMerge) {
                    assert!(!suite.gates.contains(&gate.id), "case {case}");
                }
            }
        }
    }
}
