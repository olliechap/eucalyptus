//! The plan validator: one seeded invalid plan per problem, random valid plans that pass, and
//! plans on disk.

use std::path::PathBuf;

use euc_agents::{
    patterns_overlap, validate, validate_with, LayerMap, PlanLeaf, PlanLimits, PlanProblem,
    PlanStore, ProtectedAreas, TaskPlan,
};

fn layers() -> LayerMap {
    LayerMap::new(
        &[
            ("euc_math", 0),
            ("euc_input", 2),
            ("euc_ui", 4),
            ("euc_ui_core", 4),
            ("euc_settings", 4),
        ],
        &[("euc_settings", "euc_ui")],
    )
}

fn protected() -> ProtectedAreas {
    ProtectedAreas::from_ron(
        r#"(areas: [
            (path: "engine/crates/core/euc_memory", owners: ["architect"], why: "Allocator"),
            (path: "engine/crates/*/euc_rhi*/**", owners: ["architect"]),
        ])"#,
    )
    .unwrap()
}

fn leaf(task: &str, write: &[&str]) -> PlanLeaf {
    PlanLeaf {
        task: task.to_string(),
        write_set: write.iter().map(|s| s.to_string()).collect(),
        gates: vec!["gate.unit".into()],
        budget_min: 45,
        crates: vec![format!("crate_{task}")],
        ..PlanLeaf::default()
    }
}

fn plan(leaves: Vec<PlanLeaf>, edges: &[(&str, &str)]) -> TaskPlan {
    TaskPlan {
        id: "p-1".into(),
        title: "A plan".into(),
        leaves,
        edges: edges
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        budget_min: None,
        accepted_by: None,
    }
}

fn check(plan: &TaskPlan) -> Vec<PlanProblem> {
    validate(plan, &protected(), &layers())
}

#[test]
fn a_good_plan_passes() {
    let p = plan(
        vec![
            leaf("T-1", &["engine/crates/gameplay/euc_ui/src/a.rs"]),
            leaf("T-2", &["engine/crates/gameplay/euc_ui/src/b.rs"]),
            leaf("T-3", &["engine/crates/gameplay/euc_ui/src"]),
        ],
        &[("T-1", "T-3"), ("T-2", "T-3")],
    );
    assert_eq!(check(&p), []);
}

#[test]
fn cycle() {
    let p = plan(
        vec![
            leaf("T-1", &["a"]),
            leaf("T-2", &["b"]),
            leaf("T-3", &["c"]),
        ],
        &[("T-2", "T-1"), ("T-1", "T-2"), ("T-3", "T-3")],
    );
    assert_eq!(
        check(&p),
        [
            PlanProblem::Cycle(vec!["T-1".into(), "T-2".into()]),
            PlanProblem::Cycle(vec!["T-3".into()]),
        ]
    );
}

#[test]
fn write_overlap() {
    let p = plan(
        vec![
            leaf("T-1", &["engine/crates/gameplay/euc_ui"]),
            leaf("T-2", &["engine/crates/*/euc_ui/src/*.rs"]),
            leaf("T-3", &["engine/crates/gameplay/euc_ui/src/x.rs"]),
        ],
        &[("T-2", "T-3")],
    );
    assert_eq!(
        check(&p),
        [
            PlanProblem::WriteOverlap {
                a: "T-1".into(),
                b: "T-2".into(),
                path: "engine/crates/gameplay/euc_ui".into()
            },
            PlanProblem::WriteOverlap {
                a: "T-1".into(),
                b: "T-3".into(),
                path: "engine/crates/gameplay/euc_ui".into()
            },
        ],
        "T-2 and T-3 are ordered, so they may share"
    );
}

#[test]
fn no_gates() {
    let mut style = leaf("T-1", &["a"]);
    style.gates = vec!["gate.fmt".into(), "gate.clippy".into()];
    let mut none = leaf("T-2", &["b"]);
    none.gates.clear();
    assert_eq!(
        check(&plan(vec![style, none], &[])),
        [
            PlanProblem::NoGates("T-1".into()),
            PlanProblem::NoGates("T-2".into())
        ]
    );
}

#[test]
fn over_budget() {
    let mut p = plan(vec![leaf("T-1", &["a"]), leaf("T-2", &["b"])], &[]);
    p.budget_min = Some(60);
    assert_eq!(
        check(&p),
        [PlanProblem::OverBudget {
            total: 90,
            limit: 60
        }]
    );
    p.budget_min = Some(90);
    assert_eq!(check(&p), []);
}

#[test]
fn protected_without_gate() {
    let memory = leaf("T-1", &["engine/crates/core/euc_memory/src/lib.rs"]);
    let rhi = leaf("T-2", &["engine/crates/rendering/euc_rhi_vk/src"]);
    let mut approved = leaf("T-3", &["engine/crates/core/euc_memory/src/pool.rs"]);
    approved.gates.push("approval.architect".into());
    let mut wrong_owner = leaf("T-4", &["engine/crates/core/euc_memory/build.rs"]);
    wrong_owner.gates.push("approval.qa-lead".into());
    let p = plan(
        vec![memory, rhi, approved, wrong_owner],
        &[("T-1", "T-3"), ("T-3", "T-4")],
    );
    assert_eq!(
        check(&p),
        [
            PlanProblem::ProtectedWithoutGate {
                task: "T-1".into(),
                path: "engine/crates/core/euc_memory".into()
            },
            PlanProblem::ProtectedWithoutGate {
                task: "T-2".into(),
                path: "engine/crates/*/euc_rhi*/**".into()
            },
            PlanProblem::ProtectedWithoutGate {
                task: "T-4".into(),
                path: "engine/crates/core/euc_memory".into()
            },
        ]
    );
}

#[test]
fn never_written() {
    let p = plan(
        vec![
            leaf("T-1", &["verify/baselines/perf.ron"]),
            leaf("T-2", &["verify/gates/engine.ron"]),
            leaf("T-3", &["engine/crates/gameplay/euc_ui"]),
        ],
        &[],
    );
    assert_eq!(
        check(&p),
        [
            PlanProblem::NeverWritten {
                task: "T-1".into(),
                path: "verify/baselines".into()
            },
            PlanProblem::NeverWritten {
                task: "T-2".into(),
                path: "verify/gates".into()
            },
        ]
    );
    assert!(!euc_agents::NEVER_WRITTEN
        .iter()
        .any(|p| p.ends_with("Cargo.lock")));
}

/// AGENT-16: a leaf may write a workspace's lock together with a manifest of that workspace.
#[test]
fn a_lock_with_its_manifest_passes() {
    for (i, manifest) in [
        "engine/crates/gameplay/euc_ui/Cargo.toml",
        "engine/Cargo.toml",
        "engine/crates/gameplay/euc_ui",
        "engine/crates/*/euc_ui/Cargo.toml",
        "engine/crates/gameplay/euc_ui/*.toml",
    ]
    .into_iter()
    .enumerate()
    {
        let p = plan(vec![leaf("T-1", &["engine/Cargo.lock", manifest])], &[]);
        assert_eq!(check(&p), [], "case {i}: {manifest}");
    }
    let p = plan(
        vec![leaf("T-1", &["Cargo.lock", "tools/x/Cargo.toml"])],
        &[],
    );
    assert_eq!(check(&p), [], "the root workspace's lock");
    let p = plan(
        vec![leaf(
            "T-1",
            &["engine/fuzz/Cargo.lock", "engine/fuzz/Cargo.toml"],
        )],
        &[],
    );
    assert_eq!(check(&p), [], "the fuzz workspace's lock");
    assert_eq!(
        euc_agents::lockfiles(),
        ["Cargo.lock", "engine/Cargo.lock", "engine/fuzz/Cargo.lock"]
    );
}

/// AGENT-16: a lock with no manifest of its workspace is a lock-only change, which no leaf may
/// make; the problem says why.
#[test]
fn a_lock_alone_is_refused() {
    for (i, others) in [
        &[][..],
        &["engine/crates/gameplay/euc_ui/src"][..],
        &["engine/crates/gameplay/euc_ui/tests/**"][..],
        &["engine/crates/gameplay/euc_ui/src/x/Cargo.toml"][..],
        &["engine/fuzz/Cargo.toml"][..],
        &["engine/fuzz"][..],
        &["docs/Cargo.toml"][..],
        &["engine/README.md"][..],
        &["engine/crates/gameplay/euc_ui/Cargo.toml.bak"][..],
    ]
    .into_iter()
    .enumerate()
    {
        let mut write = vec!["engine/Cargo.lock"];
        write.extend_from_slice(others);
        let p = plan(vec![leaf("T-1", &write)], &[]);
        assert_eq!(
            check(&p),
            [PlanProblem::LockWithoutManifest {
                task: "T-1".into(),
                lock: "engine/Cargo.lock".into()
            }],
            "case {i}: {write:?}"
        );
    }
    // A pattern that reaches the lock alone counts too.
    let p = plan(vec![leaf("T-1", &["**/Cargo.lock"])], &[]);
    let locks: Vec<PlanProblem> = check(&p)
        .into_iter()
        .filter(|p| matches!(p, PlanProblem::LockWithoutManifest { .. }))
        .collect();
    assert_eq!(locks.len(), 3, "{locks:?}");
    let text = PlanProblem::LockWithoutManifest {
        task: "T-1".into(),
        lock: "engine/Cargo.lock".into(),
    }
    .to_string();
    assert!(text.contains("engine/Cargo.lock"), "{text}");
    assert!(text.contains("Cargo.toml"), "{text}");
    assert!(text.contains("cargo update"), "{text}");
    assert!(text.contains("person"), "{text}");
}

#[test]
fn too_many_leaves() {
    let leaves = (0..31).map(|i| leaf(&format!("T-{i}"), &[&format!("d{i}")]));
    assert_eq!(
        check(&plan(leaves.collect(), &[])),
        [PlanProblem::TooManyLeaves(31)]
    );
    let limits = PlanLimits {
        max_leaves: 40,
        ..PlanLimits::default()
    };
    let leaves = (0..31).map(|i| leaf(&format!("T-{i}"), &[&format!("d{i}")]));
    assert_eq!(
        validate_with(
            &plan(leaves.collect(), &[]),
            &protected(),
            &layers(),
            &limits
        ),
        []
    );
}

#[test]
fn too_many_crates() {
    let mut two = leaf("T-1", &["a"]);
    two.crates = vec!["euc_ui".into(), "euc_settings".into()];
    let mut justified = leaf("T-2", &["b"]);
    justified.crates = vec!["euc_ui".into(), "euc_settings".into(), "euc_input".into()];
    justified.justification = Some("The rebind rows span all three.".into());
    let mut four = justified.clone();
    four.task = "T-3".into();
    four.write_set = vec!["c".into()];
    four.crates.push("euc_math".into());
    assert_eq!(
        check(&plan(vec![two, justified, four], &[])),
        [
            PlanProblem::TooManyCrates {
                task: "T-1".into(),
                crates: 2
            },
            PlanProblem::TooManyCrates {
                task: "T-3".into(),
                crates: 4
            },
        ]
    );
}

#[test]
fn upward_edge() {
    let mut l = leaf("T-1", &["a"]);
    l.adds_deps = vec![
        ("euc_input".into(), "euc_ui".into()),
        ("euc_ui".into(), "euc_settings".into()),
        ("euc_settings".into(), "euc_ui".into()),
        ("euc_ui".into(), "euc_math".into()),
        ("euc_new".into(), "euc_ui".into()),
    ];
    assert_eq!(
        check(&plan(vec![l], &[])),
        [
            PlanProblem::UpwardEdge {
                from: "euc_input".into(),
                to: "euc_ui".into()
            },
            PlanProblem::UpwardEdge {
                from: "euc_ui".into(),
                to: "euc_settings".into()
            },
        ]
    );
}

#[test]
fn unknown_and_duplicate_leaves() {
    let p = plan(
        vec![leaf("T-1", &["a"]), leaf("T-1", &["b"])],
        &[("T-1", "T-9")],
    );
    let problems = check(&p);
    assert!(problems.contains(&PlanProblem::DuplicateLeaf("T-1".into())));
    assert!(problems.contains(&PlanProblem::UnknownLeaf("T-9".into())));
}

#[test]
fn problems_come_out_sorted() {
    let mut bad = leaf("T-2", &["engine/Cargo.lock", "x"]);
    bad.gates.clear();
    bad.crates = vec!["a".into(), "b".into()];
    let mut p = plan(
        vec![bad, leaf("T-1", &["x/y"]), leaf("T-3", &["z"])],
        &[("T-3", "T-3")],
    );
    p.budget_min = Some(1);
    let problems = check(&p);
    let mut sorted = problems.clone();
    sorted.sort();
    assert_eq!(problems, sorted);
    assert_eq!(problems.len(), 6, "{problems:?}");
    assert_eq!(check(&p), problems, "the same answer every time");
}

#[test]
fn patterns() {
    assert!(patterns_overlap("a/b", "a/b/c.rs"));
    assert!(patterns_overlap("a/**", "a"));
    assert!(
        !patterns_overlap("a/*/c", "a/b/c/d"),
        "a wildcard path covers only itself"
    );
    assert!(patterns_overlap("a/*/c", "a/b/c"));
    assert!(!patterns_overlap("a/*/c", "a/b/d"));
    assert!(patterns_overlap("**/Cargo.lock", "engine/Cargo.lock"));
    assert!(!patterns_overlap("src/*.rs", "src/a.md"));
    assert!(patterns_overlap("src/a*.rs", "src/abc.rs"));
    assert!(!patterns_overlap("a/b", "a/bc"));
    assert!(!patterns_overlap("engine/crates/x", "engine/Cargo.lock"));
}

/// A small xorshift generator, so the property test needs no dependency and replays.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn random_valid_dags_pass() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for round in 0..200 {
        let n = 1 + rng.below(30) as usize;
        let leaves: Vec<PlanLeaf> = (0..n)
            .map(|i| {
                let mut l = leaf(
                    &format!("T-{i}"),
                    &[&format!("engine/crates/r{round}/c{i}/src")],
                );
                l.budget_min = 1 + rng.below(60) as u32;
                l
            })
            .collect();
        // Edges only from lower to higher index: a DAG.
        let mut edges = Vec::new();
        for b in 1..n {
            for a in 0..b {
                if rng.below(4) == 0 {
                    edges.push((format!("T-{a}"), format!("T-{b}")));
                }
            }
        }
        let total: u32 = leaves.iter().map(|l| l.budget_min).sum();
        let p = TaskPlan {
            id: format!("p-{round}"),
            title: "random".into(),
            leaves,
            edges,
            budget_min: Some(total),
            accepted_by: None,
        };
        assert_eq!(check(&p), [], "round {round}");
    }
}

#[test]
fn the_workspace_layer_map_reads() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let map = LayerMap::load(&root).unwrap();
    assert_eq!(map.layers.get("euc_math"), Some(&0));
    assert_eq!(map.layers.get("euc_agents"), Some(&6));
    assert!(map
        .peers
        .contains(&("euc_settings".into(), "euc_ui".into())));
    assert!(map.layers.len() > 40);
    let areas = ProtectedAreas::load(&root).unwrap();
    assert!(areas
        .areas
        .iter()
        .any(|a| a.path == "engine/crates/core/euc_memory"));
}

#[test]
fn plans_round_trip_on_disk() {
    let root = std::env::temp_dir().join(format!("euc-agents-plans-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let store = PlanStore::for_project(&root);
    assert_eq!(store.ids().unwrap(), Vec::<String>::new());
    let p = plan(vec![leaf("T-1", &["a"])], &[]);
    store.save(&p).unwrap();
    assert!(root.join(".eucalyptus/tasks/plans/p-1.json").is_file());
    assert_eq!(store.ids().unwrap(), ["p-1"]);
    assert_eq!(store.get("p-1").unwrap(), Some(p));
    assert_eq!(store.get("p-2").unwrap(), None);
    assert!(store.get("../x").is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn limits_read_the_settings() {
    let values = euc_reflect::settings::Values::from_ron(
        r#"{ "agents.leaf_max_crates": 2, "agents.plan_max_leaves": 900 }"#,
    )
    .unwrap();
    let limits = PlanLimits::from_values(&values);
    assert_eq!(limits.max_crates, 2);
    assert_eq!(limits.max_crates_justified, 3);
    assert_eq!(limits.max_leaves, 500, "clamped to the setting's range");
}
