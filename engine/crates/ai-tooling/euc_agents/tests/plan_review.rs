//! Plan review: the graph the studio draws, a person's edits, and filing an accepted plan.

use euc_agents::{
    accept_plan, edit_plan, plan_view, validate, AcceptError, LayerMap, PlanEdit, PlanLeaf,
    PlanLimits, PlanRules, PlanStore, ProtectedAreas, TaskPlan, TaskStore,
};

fn layers() -> LayerMap {
    LayerMap::new(&[("euc_math", 0), ("euc_ui", 4)], &[])
}

fn protected() -> ProtectedAreas {
    ProtectedAreas::from_ron(
        r#"(areas: [(path: "engine/crates/core/euc_memory", owners: ["architect"])])"#,
    )
    .unwrap()
}

fn leaf(task: &str, write: &str) -> PlanLeaf {
    PlanLeaf {
        task: task.to_string(),
        write_set: vec![write.to_string()],
        gates: vec!["gate.unit".into()],
        budget_min: 30,
        crates: vec!["euc_ui".into()],
        ..PlanLeaf::default()
    }
}

/// `api` first, then `impl-a` and `impl-b` side by side, then `docs`.
fn diamond() -> TaskPlan {
    TaskPlan {
        id: "ui-1".into(),
        title: "Buttons".into(),
        leaves: vec![
            leaf("docs", "docs/ui.md"),
            leaf("impl-b", "engine/crates/ui/euc_ui/src/b.rs"),
            leaf("api", "engine/crates/ui/euc_ui/src/lib.rs"),
            leaf("impl-a", "engine/crates/ui/euc_ui/src/a.rs"),
        ],
        edges: vec![
            ("api".into(), "impl-a".into()),
            ("api".into(), "impl-b".into()),
            ("impl-a".into(), "docs".into()),
            ("impl-b".into(), "docs".into()),
        ],
        budget_min: Some(200),
        ..TaskPlan::default()
    }
}

fn project(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-agents-review-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn check(plan: &TaskPlan) -> Vec<euc_agents::PlanProblem> {
    validate(plan, &protected(), &layers())
}

#[test]
fn a_plan_lays_out_in_the_order_its_leaves_can_start() {
    let plan = diamond();
    let view = plan_view(&plan, &check(&plan));
    let at: Vec<(&str, usize, usize)> = view
        .nodes
        .iter()
        .map(|n| (n.task.as_str(), n.column, n.row))
        .collect();
    assert_eq!(
        at,
        [
            ("api", 0, 0),
            ("impl-a", 1, 0),
            ("impl-b", 1, 1),
            ("docs", 2, 0)
        ]
    );
    assert!(view.can_accept);
    assert_eq!(view.budget_total, 120);
    assert_eq!(view.budget_limit, Some(200));
    assert!(view.edges.iter().all(|e| !e.on_cycle));
    assert!(view.problems.is_empty());
}

#[test]
fn problems_sit_on_the_leaves_they_name() {
    let mut plan = diamond();
    // impl-a and impl-b may run at once; make them write the same file.
    plan.leaves[1].write_set = vec!["engine/crates/ui/euc_ui/src/a.rs".into()];
    plan.leaves[0].gates = vec!["gate.fmt".into()];
    plan.leaves[2]
        .write_set
        .push("engine/crates/core/euc_memory".into());
    plan.leaves[3].adds_deps = vec![("euc_math".into(), "euc_ui".into())];
    plan.budget_min = Some(60);
    let problems = check(&plan);
    let view = plan_view(&plan, &problems);
    let on = |task: &str| {
        view.nodes
            .iter()
            .find(|n| n.task == task)
            .unwrap()
            .problems
            .clone()
    };
    assert_eq!(on("docs"), ["docs has no gate beyond formatting and lints"]);
    assert_eq!(
        on("impl-a"),
        [
            "impl-b and impl-a may run at once and both write engine/crates/ui/euc_ui/src/a.rs",
            "euc_math may not depend on euc_ui (layer map)",
        ]
    );
    assert_eq!(
        on("impl-b"),
        ["impl-b and impl-a may run at once and both write engine/crates/ui/euc_ui/src/a.rs"]
    );
    assert_eq!(
        on("api"),
        ["api writes engine/crates/core/euc_memory, which needs an owner's approval gate"]
    );
    assert_eq!(
        view.problems,
        ["the leaves take 120 min, over the plan's 60 min"]
    );
    assert!(!view.can_accept);
}

#[test]
fn a_cycle_shows_on_its_edges_and_the_view_still_lays_out() {
    let mut plan = diamond();
    plan.edges.push(("docs".into(), "api".into()));
    plan.edges.push(("api".into(), "ghost".into()));
    let view = plan_view(&plan, &check(&plan));
    assert_eq!(view.nodes.len(), 4);
    assert!(view.nodes.iter().all(|n| n.column <= 4));
    assert!(view
        .edges
        .iter()
        .filter(|e| e.to != "ghost")
        .all(|e| e.on_cycle));
    assert!(
        !view
            .edges
            .iter()
            .find(|e| e.to == "ghost")
            .unwrap()
            .on_cycle
    );
    assert_eq!(
        view.nodes
            .iter()
            .find(|n| n.task == "api")
            .unwrap()
            .problems,
        ["api, docs, impl-a, impl-b wait on each other"]
    );
    assert_eq!(view.problems, ["an edge names ghost, which has no leaf"]);
}

#[test]
fn edits_fix_a_plan_until_it_passes() {
    let mut plan = diamond();
    plan.leaves[0].gates.clear();
    plan.edges.push(("docs".into(), "api".into()));
    assert!(!check(&plan).is_empty());
    for edit in [
        PlanEdit::AddGate {
            task: "docs".into(),
            gate: "gate.docs".into(),
        },
        PlanEdit::RemoveEdge {
            from: "docs".into(),
            to: "api".into(),
        },
        PlanEdit::SetBudget {
            task: "api".into(),
            minutes: 45,
        },
    ] {
        edit_plan(&mut plan, edit).unwrap();
    }
    assert_eq!(check(&plan), []);
    assert_eq!(plan.leaves[2].budget_min, 45);

    edit_plan(
        &mut plan,
        PlanEdit::RemoveLeaf {
            task: "impl-b".into(),
        },
    )
    .unwrap();
    assert_eq!(plan.leaves.len(), 3);
    assert_eq!(plan.edges.len(), 2);
    assert!(edit_plan(
        &mut plan,
        PlanEdit::AddEdge {
            from: "api".into(),
            to: "api".into()
        }
    )
    .is_err());
    assert!(edit_plan(
        &mut plan,
        PlanEdit::SetBudget {
            task: "nobody".into(),
            minutes: 1
        }
    )
    .is_err());
}

#[test]
fn edits_arrive_as_json_from_the_studio() {
    let edit: PlanEdit =
        serde_json::from_str(r#"{"edit":"add_edge","from":"api","to":"docs"}"#).unwrap();
    assert_eq!(
        edit,
        PlanEdit::AddEdge {
            from: "api".into(),
            to: "docs".into()
        }
    );
}

fn rules_check(
    plan: &mut TaskPlan,
    tasks: &TaskStore,
    by: &str,
) -> Result<Vec<(String, u64)>, AcceptError> {
    let protected = protected();
    let layers = layers();
    let limits = PlanLimits::default();
    accept_plan(
        plan,
        tasks,
        &PlanRules {
            protected: &protected,
            layers: &layers,
            limits: &limits,
        },
        by,
    )
}

#[test]
fn accepting_files_each_leaf_after_the_leaves_it_waits_for() {
    let dir = project("accept");
    let tasks = TaskStore::for_project(&dir);
    let mut plan = diamond();
    let filed = rules_check(&mut plan, &tasks, "Ollie").unwrap();
    let names: Vec<&str> = filed.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(names, ["api", "impl-a", "impl-b", "docs"]);

    let id = |name: &str| filed.iter().find(|f| f.0 == name).unwrap().1;
    let docs = tasks.get(id("docs")).unwrap().unwrap();
    let mut waits = docs.meta.depends_on.clone();
    waits.sort();
    assert_eq!(waits, [id("impl-a"), id("impl-b")]);
    assert_eq!(docs.meta.write_set, ["docs/ui.md"]);
    assert_eq!(docs.meta.labels, ["plan:ui-1"]);
    assert_eq!(docs.created_by, "Ollie");

    assert_eq!(plan.accepted_by.as_deref(), Some("Ollie"));
    assert!(plan.leaves.iter().all(|l| l.task.starts_with("T-")));
    assert!(plan
        .edges
        .contains(&(format!("T-{}", id("api")), format!("T-{}", id("impl-a")))));
    let view = plan_view(&plan, &[]);
    assert!(view.nodes.iter().all(|n| n.filed.is_some()));
    assert!(!view.can_accept);

    // The accepted plan round-trips through the plan store and takes no more edits.
    let store = PlanStore::for_project(&dir);
    store.save(&plan).unwrap();
    let mut back = store.get("ui-1").unwrap().unwrap();
    assert_eq!(back, plan);
    assert!(edit_plan(
        &mut back,
        PlanEdit::RemoveLeaf {
            task: format!("T-{}", id("api"))
        }
    )
    .is_err());
    assert!(matches!(
        rules_check(&mut back, &tasks, "Ollie"),
        Err(AcceptError::AlreadyAccepted(_))
    ));
}

#[test]
fn only_a_person_accepts_and_a_plan_with_problems_files_nothing() {
    let dir = project("person");
    let tasks = TaskStore::for_project(&dir);
    let mut plan = diamond();
    assert!(matches!(
        rules_check(&mut plan, &tasks, "claude-code"),
        Err(AcceptError::NotAPerson(_))
    ));
    assert!(matches!(
        rules_check(&mut plan, &tasks, "studio"),
        Err(AcceptError::NotAPerson(_))
    ));
    plan.leaves[0].gates.clear();
    assert!(matches!(
        rules_check(&mut plan, &tasks, "Ollie"),
        Err(AcceptError::Problems(_))
    ));
    assert_eq!(tasks.list().unwrap(), []);
    assert_eq!(plan, {
        let mut p = diamond();
        p.leaves[0].gates.clear();
        p
    });
}

#[test]
fn a_leaf_already_on_the_board_is_kept_and_depended_on() {
    let dir = project("existing");
    let tasks = TaskStore::for_project(&dir);
    let existing = tasks
        .create("api", "", euc_agents::TaskKind::Interface, "Ollie")
        .unwrap();
    let mut plan = diamond();
    let api = format!("T-{}", existing.id);
    plan.leaves[2].task = api.clone();
    for edge in &mut plan.edges {
        if edge.0 == "api" {
            edge.0 = api.clone();
        }
    }
    let filed = rules_check(&mut plan, &tasks, "Ollie").unwrap();
    assert_eq!(filed.len(), 3);
    let impl_a = tasks.get(filed[0].1).unwrap().unwrap();
    assert_eq!(impl_a.meta.depends_on, [existing.id]);
}
