//! Plan review (AGENT-07): what the studio shows of a plan, a person's edits to it, and filing
//! its leaves once a person accepts it.
//!
//! [`plan_view`] lays a [`TaskPlan`] out as a graph: each leaf in the column after the latest
//! leaf it waits for, with the validator's problems on the leaves they name and the rest on the
//! plan. The studio's plan page draws that view; it does no layout or checking of its own.
//! [`edit_plan`] makes one [`PlanEdit`] a person asks for. [`accept_plan`] files every leaf as a
//! board task, with the plan's order as task dependencies, once the plan passes [`validate_with`]
//! and the one accepting it is a person; nothing is filed for a plan with problems.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;

use serde::{Deserialize, Serialize};

use crate::plan::{validate_with, LayerMap, PlanLeaf, PlanLimits, PlanProblem, ProtectedAreas};
use crate::{is_person, task_ref, TaskKind, TaskMeta, TaskPlan, TaskStore, APPROVAL_GATE};

/// A plan as the studio's review page draws it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanView {
    pub id: String,
    pub title: String,
    /// One node per leaf, in column order and by task within a column.
    pub nodes: Vec<PlanNode>,
    pub edges: Vec<PlanEdgeView>,
    /// Problems that name no single leaf: the budget, the leaf count, an edge to no leaf.
    pub problems: Vec<String>,
    /// The leaf budgets added up, in minutes, and the plan's budget.
    pub budget_total: u32,
    pub budget_limit: Option<u32>,
    /// True when the validator found nothing, so a person may accept the plan.
    pub can_accept: bool,
    /// The person who accepted it, once its leaves are filed.
    pub accepted_by: Option<String>,
}

/// One leaf on the graph.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanNode {
    pub task: String,
    /// The board task once the leaf is filed.
    pub filed: Option<u64>,
    /// Columns go left to right in the order leaves can start; rows count from the top.
    pub column: usize,
    pub row: usize,
    pub budget_min: u32,
    pub crates: Vec<String>,
    pub gates: Vec<String>,
    pub write_set: Vec<String>,
    /// What the validator found wrong with this leaf.
    pub problems: Vec<String>,
}

/// An edge: `to` starts after `from` is done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanEdgeView {
    pub from: String,
    pub to: String,
    /// The edge is part of a cycle, which the page draws in the problem colour.
    pub on_cycle: bool,
}

impl fmt::Display for PlanProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanProblem::DuplicateLeaf(t) => write!(f, "{t} is in the plan twice"),
            PlanProblem::UnknownLeaf(t) => write!(f, "an edge names {t}, which has no leaf"),
            PlanProblem::Cycle(ts) => write!(f, "{} wait on each other", ts.join(", ")),
            PlanProblem::WriteOverlap { a, b, path } => {
                write!(f, "{a} and {b} may run at once and both write {path}")
            }
            PlanProblem::NoGates(t) => {
                write!(f, "{t} has no gate beyond formatting and lints")
            }
            PlanProblem::OverBudget { total, limit } => {
                write!(
                    f,
                    "the leaves take {total} min, over the plan's {limit} min"
                )
            }
            PlanProblem::ProtectedWithoutGate { task, path } => {
                write!(
                    f,
                    "{task} writes {path}, which needs an owner's approval gate"
                )
            }
            PlanProblem::NeverWritten { task, path } => {
                write!(f, "{task} writes {path}, which only a person changes")
            }
            PlanProblem::LockWithoutManifest { task, lock } => write!(
                f,
                "{task} writes {lock} without a Cargo.toml of its workspace: a lock changes only \
                 with its manifest, and a lock-only change (cargo update) is a person's task"
            ),
            PlanProblem::TooManyLeaves(n) => write!(f, "{n} leaves is more than a plan may have"),
            PlanProblem::TooManyCrates { task, crates } => {
                write!(f, "{task} changes {crates} crates, more than a leaf may")
            }
            PlanProblem::UpwardEdge { from, to } => {
                write!(f, "{from} may not depend on {to} (layer map)")
            }
        }
    }
}

/// Lays `plan` out with the validator's `problems` (from [`validate_with`]) on it.
pub fn plan_view(plan: &TaskPlan, problems: &[PlanProblem]) -> PlanView {
    let index: BTreeMap<&str, usize> = plan
        .leaves
        .iter()
        .enumerate()
        .rev()
        .map(|(i, leaf)| (leaf.task.as_str(), i))
        .collect();
    let n = plan.leaves.len();
    let mut before = vec![Vec::new(); n];
    for (a, b) in &plan.edges {
        if let (Some(&a), Some(&b)) = (index.get(a.as_str()), index.get(b.as_str())) {
            before[b].push(a);
        }
    }

    // A leaf's column is one past its latest predecessor's. Leaves on a cycle never settle, so
    // the relaxation stops after `n` rounds and the cycle shows on its edges instead.
    let mut column = vec![0usize; n];
    for _ in 0..n {
        let mut changed = false;
        for b in 0..n {
            let c = before[b].iter().map(|&a| column[a] + 1).max().unwrap_or(0);
            if c > column[b] && c <= n {
                column[b] = c;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut cycles: Vec<BTreeSet<&str>> = Vec::new();
    let mut on_leaf: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut on_plan = Vec::new();
    for problem in problems {
        let text = problem.to_string();
        let mut named: Vec<&str> = match problem {
            PlanProblem::DuplicateLeaf(t) | PlanProblem::NoGates(t) => vec![t],
            PlanProblem::Cycle(ts) => {
                cycles.push(ts.iter().map(String::as_str).collect());
                ts.iter().map(String::as_str).collect()
            }
            PlanProblem::WriteOverlap { a, b, .. } => vec![a, b],
            PlanProblem::ProtectedWithoutGate { task, .. }
            | PlanProblem::NeverWritten { task, .. }
            | PlanProblem::LockWithoutManifest { task, .. }
            | PlanProblem::TooManyCrates { task, .. } => vec![task],
            PlanProblem::UpwardEdge { from, to } => plan
                .leaves
                .iter()
                .filter(|leaf| leaf.adds_deps.iter().any(|(f, t)| f == from && t == to))
                .map(|leaf| leaf.task.as_str())
                .collect(),
            PlanProblem::UnknownLeaf(_)
            | PlanProblem::OverBudget { .. }
            | PlanProblem::TooManyLeaves(_) => Vec::new(),
        };
        named.retain(|t| index.contains_key(t));
        if named.is_empty() {
            on_plan.push(text);
        } else {
            for t in named {
                on_leaf.entry(t).or_default().push(text.clone());
            }
        }
    }

    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        (column[a], &plan.leaves[a].task, a).cmp(&(column[b], &plan.leaves[b].task, b))
    });
    let mut rows: BTreeMap<usize, usize> = BTreeMap::new();
    let nodes = order
        .into_iter()
        .map(|i| {
            let leaf = &plan.leaves[i];
            let row = rows.entry(column[i]).or_insert(0);
            let node = PlanNode {
                task: leaf.task.clone(),
                filed: filed(leaf),
                column: column[i],
                row: *row,
                budget_min: leaf.budget_min,
                crates: leaf.crates.clone(),
                gates: leaf.gates.clone(),
                write_set: leaf.write_set.clone(),
                problems: on_leaf.remove(leaf.task.as_str()).unwrap_or_default(),
            };
            *row += 1;
            node
        })
        .collect();
    let edges = plan
        .edges
        .iter()
        .map(|(from, to)| PlanEdgeView {
            from: from.clone(),
            to: to.clone(),
            on_cycle: cycles
                .iter()
                .any(|c| c.contains(from.as_str()) && c.contains(to.as_str())),
        })
        .collect();
    PlanView {
        id: plan.id.clone(),
        title: plan.title.clone(),
        nodes,
        edges,
        problems: on_plan,
        budget_total: plan
            .leaves
            .iter()
            .fold(0u32, |sum, leaf| sum.saturating_add(leaf.budget_min)),
        budget_limit: plan.budget_min,
        can_accept: problems.is_empty() && plan.accepted_by.is_none(),
        accepted_by: plan.accepted_by.clone(),
    }
}

/// The board task a leaf names once it is filed: `T-12`.
fn filed(leaf: &PlanLeaf) -> Option<u64> {
    leaf.task
        .strip_prefix("T-")
        .and_then(|_| task_ref(&leaf.task))
}

/// A change a person makes to a plan on the review page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "edit", rename_all = "snake_case")]
pub enum PlanEdit {
    SetBudget {
        task: String,
        minutes: u32,
    },
    AddGate {
        task: String,
        gate: String,
    },
    RemoveGate {
        task: String,
        gate: String,
    },
    SetWriteSet {
        task: String,
        paths: Vec<String>,
    },
    SetJustification {
        task: String,
        why: Option<String>,
    },
    /// `to` starts after `from`.
    AddEdge {
        from: String,
        to: String,
    },
    RemoveEdge {
        from: String,
        to: String,
    },
    /// Takes a leaf and its edges out of the plan.
    RemoveLeaf {
        task: String,
    },
}

/// Makes `edit` on `plan`. An accepted plan's leaves are on the board, so it takes no edits.
pub fn edit_plan(plan: &mut TaskPlan, edit: PlanEdit) -> Result<(), String> {
    if let Some(by) = &plan.accepted_by {
        return Err(format!("{by} accepted this plan; edit its tasks instead"));
    }
    let leaf = |plan: &mut TaskPlan, task: &str| -> Result<usize, String> {
        plan.leaves
            .iter()
            .position(|l| l.task == task)
            .ok_or_else(|| format!("no leaf {task}"))
    };
    match edit {
        PlanEdit::SetBudget { task, minutes } => {
            let i = leaf(plan, &task)?;
            plan.leaves[i].budget_min = minutes;
        }
        PlanEdit::AddGate { task, gate } => {
            let i = leaf(plan, &task)?;
            let gate = gate.trim().to_string();
            if gate.is_empty() {
                return Err("a gate needs a name".into());
            }
            if !plan.leaves[i].gates.contains(&gate) {
                plan.leaves[i].gates.push(gate);
            }
        }
        PlanEdit::RemoveGate { task, gate } => {
            let i = leaf(plan, &task)?;
            plan.leaves[i].gates.retain(|g| *g != gate);
        }
        PlanEdit::SetWriteSet { task, paths } => {
            let i = leaf(plan, &task)?;
            plan.leaves[i].write_set = paths
                .into_iter()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect();
        }
        PlanEdit::SetJustification { task, why } => {
            let i = leaf(plan, &task)?;
            plan.leaves[i].justification = why.filter(|w| !w.trim().is_empty());
        }
        PlanEdit::AddEdge { from, to } => {
            leaf(plan, &from)?;
            leaf(plan, &to)?;
            if from == to {
                return Err(format!("{from} cannot wait on itself"));
            }
            let edge = (from, to);
            if !plan.edges.contains(&edge) {
                plan.edges.push(edge);
            }
        }
        PlanEdit::RemoveEdge { from, to } => {
            let before = plan.edges.len();
            plan.edges.retain(|(a, b)| *a != from || *b != to);
            if plan.edges.len() == before {
                return Err(format!("no edge from {from} to {to}"));
            }
        }
        PlanEdit::RemoveLeaf { task } => {
            let i = leaf(plan, &task)?;
            plan.leaves.remove(i);
            plan.edges.retain(|(a, b)| *a != task && *b != task);
        }
    }
    Ok(())
}

/// Why a plan was not accepted.
#[derive(Debug)]
pub enum AcceptError {
    /// Only a person accepts a plan, never a harness or the studio itself.
    NotAPerson(String),
    AlreadyAccepted(String),
    /// The validator's problems; nothing was filed.
    Problems(Vec<PlanProblem>),
    Io(io::Error),
}

impl fmt::Display for AcceptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AcceptError::NotAPerson(by) => {
                write!(f, "{by} is not a person; a person accepts plans")
            }
            AcceptError::AlreadyAccepted(by) => write!(f, "{by} already accepted this plan"),
            AcceptError::Problems(p) => write!(f, "the plan has {} problem(s)", p.len()),
            AcceptError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AcceptError {}

impl From<io::Error> for AcceptError {
    fn from(e: io::Error) -> Self {
        AcceptError::Io(e)
    }
}

/// What a person sees the plan checked against when accepting it.
pub struct PlanRules<'a> {
    pub protected: &'a ProtectedAreas,
    pub layers: &'a LayerMap,
    pub limits: &'a PlanLimits,
}

/// Accepts `plan` for `by` and files its leaves on `tasks`, each after the leaves it waits for,
/// so a leaf's task depends on its predecessors' tasks. A leaf already named `T-<n>` is on the
/// board and is kept. The plan comes back with its leaves and edges renamed to their tasks and
/// `accepted_by` set; the caller saves it. Returns `(leaf, task)` for each leaf filed.
pub fn accept_plan(
    plan: &mut TaskPlan,
    tasks: &TaskStore,
    rules: &PlanRules,
    by: &str,
) -> Result<Vec<(String, u64)>, AcceptError> {
    if !is_person(by) {
        return Err(AcceptError::NotAPerson(by.to_string()));
    }
    if let Some(earlier) = &plan.accepted_by {
        return Err(AcceptError::AlreadyAccepted(earlier.clone()));
    }
    let problems = validate_with(plan, rules.protected, rules.layers, rules.limits);
    if !problems.is_empty() {
        return Err(AcceptError::Problems(problems));
    }

    // A valid plan is a DAG; file in column order so predecessors have ids first.
    let view = plan_view(plan, &[]);
    let mut ids: BTreeMap<String, u64> = BTreeMap::new();
    let mut filed_now = Vec::new();
    for node in &view.nodes {
        let leaf = plan
            .leaves
            .iter()
            .find(|l| l.task == node.task)
            .expect("the view has one node per leaf");
        if let Some(id) = node.filed {
            ids.insert(leaf.task.clone(), id);
            continue;
        }
        let depends_on = plan
            .edges
            .iter()
            .filter(|(_, b)| *b == leaf.task)
            .filter_map(|(a, _)| ids.get(a).copied())
            .collect();
        let approvers = leaf
            .gates
            .iter()
            .filter_map(|g| g.strip_prefix(APPROVAL_GATE))
            .map(str::to_string)
            .collect();
        let meta = TaskMeta {
            origin: format!("plan {}", plan.id),
            labels: vec![format!("plan:{}", plan.id)],
            approvers,
            depends_on,
            write_set: leaf.write_set.clone(),
            ..TaskMeta::default()
        };
        let intent = format!(
            "Leaf of plan {} ({}). Gates: {}. Budget: {} min.",
            plan.id,
            plan.title,
            leaf.gates.join(", "),
            leaf.budget_min
        );
        let task = tasks.create_with(&leaf.task, &intent, TaskKind::Feature, by, meta)?;
        ids.insert(leaf.task.clone(), task.id);
        filed_now.push((leaf.task.clone(), task.id));
    }

    let name = |t: &str| ids.get(t).map(|id| format!("T-{id}"));
    for leaf in &mut plan.leaves {
        if let Some(task) = name(&leaf.task) {
            leaf.task = task;
        }
    }
    for (a, b) in &mut plan.edges {
        if let Some(task) = name(a) {
            *a = task;
        }
        if let Some(task) = name(b) {
            *b = task;
        }
    }
    plan.accepted_by = Some(by.trim().to_string());
    Ok(filed_now)
}
