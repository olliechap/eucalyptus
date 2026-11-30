//! Plans: a request split into leaf tasks, and the rules a plan must pass before any leaf starts.
//!
//! A [`TaskPlan`] is a DAG of [`PlanLeaf`]s, each naming a board task with the paths it may write
//! and read, its gates, its time budget and the crates it changes. An edge `(a, b)` means `b`
//! waits for `a`. Plans live in [`PlanStore::DIR`] as `<id>.json`, next to the tasks they split.
//!
//! [`validate`] checks a plan with fixed rules and nothing else: no heuristics and no model. The
//! rules are the spec's plan rules ("Tasks and plans") and invariant 2: no cycles, disjoint write
//! sets for leaves that may run at once, a gate beyond formatting and lints on every leaf, the
//! leaf budgets within the plan's, an owner's approval gate on any leaf that writes a protected
//! area, at most [`PlanLimits::max_leaves`] leaves and [`PlanLimits::max_crates`] crates a leaf
//! (more with a written reason), no dependency that goes up the layer map, and nothing in
//! [`NEVER_WRITTEN`] in a write set. Problems come out sorted, so the same plan always gets the
//! same answer.
//!
//! Paths are relative to the project root. A path with no wildcard covers itself and everything
//! under it, `*` matches within one folder and `**` across folders, as in
//! `agents/protected-areas.ron`. Two patterns overlap when some path could match both; where that
//! cannot be told from the patterns (two wildcard names in the same folder) they are taken to
//! overlap.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use euc_reflect::settings::{SettingValue, Values};
use serde::{Deserialize, Serialize};

use crate::gates::{in_source_folder, WORKSPACE_ROOTS};

/// A request split into leaf tasks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlan {
    /// Letters, digits, `-` and `_`: the file name in [`PlanStore::DIR`].
    pub id: String,
    pub title: String,
    pub leaves: Vec<PlanLeaf>,
    /// `(a, b)`: leaf `b` starts after leaf `a` is done.
    #[serde(default)]
    pub edges: Vec<(String, String)>,
    /// The request's time budget in minutes, which the leaf budgets must fit in. `None` sets no
    /// limit.
    #[serde(default)]
    pub budget_min: Option<u32>,
    /// The person who accepted the plan; its leaves are then board tasks ([`crate::accept_plan`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_by: Option<String>,
}

/// One leaf: a board task and what it may touch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanLeaf {
    /// The board task's id, `T-<number>`, or a name the plan gives it before it is filed.
    pub task: String,
    /// Paths the leaf may change.
    pub write_set: Vec<String>,
    /// Paths it may read beyond public APIs.
    #[serde(default)]
    pub read_set: Vec<String>,
    /// Gate ids that must pass: `gate.unit`, and `approval.<owner>` for a person's approval.
    pub gates: Vec<String>,
    pub budget_min: u32,
    /// The crates the leaf changes.
    #[serde(default)]
    pub crates: Vec<String>,
    /// Dependencies the leaf adds, as `(crate, dependency)`.
    #[serde(default)]
    pub adds_deps: Vec<(String, String)>,
    /// Why the leaf changes more than [`PlanLimits::max_crates`] crates.
    #[serde(default)]
    pub justification: Option<String>,
}

/// Why a plan is refused. Sorted, the variants come in this order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlanProblem {
    /// Two leaves share a task.
    DuplicateLeaf(String),
    /// An edge names a task the plan has no leaf for.
    UnknownLeaf(String),
    /// Leaves that wait on each other, sorted.
    Cycle(Vec<String>),
    /// Two leaves that may run at once write the same path; `path` is from `a`'s write set.
    WriteOverlap {
        a: String,
        b: String,
        path: String,
    },
    /// A leaf with no gate beyond formatting and lints.
    NoGates(String),
    /// The leaf budgets add up to more than the plan's.
    OverBudget {
        total: u32,
        limit: u32,
    },
    /// A leaf writes a protected area without an `approval.<owner>` gate for one of its owners.
    ProtectedWithoutGate {
        task: String,
        path: String,
    },
    /// A leaf writes a path no implementation task may: `Cargo.lock`, gates, baselines, goldens.
    NeverWritten {
        task: String,
        path: String,
    },
    /// A leaf may write a workspace's lock but no manifest of that workspace: a lock changes only
    /// with its `Cargo.toml`, and a lock-only change is a person's task (AGENT-16).
    LockWithoutManifest {
        task: String,
        lock: String,
    },
    /// More leaves than [`PlanLimits::max_leaves`].
    TooManyLeaves(usize),
    TooManyCrates {
        task: String,
        crates: usize,
    },
    /// A dependency the leaf adds goes to a higher layer, or across a layer without a listed peer.
    UpwardEdge {
        from: String,
        to: String,
    },
}

/// Paths no leaf may write (invariant 2): changing them needs a person, never a task. A
/// workspace's lock is not here: a leaf may write it together with a manifest of the same
/// workspace ([`PlanProblem::LockWithoutManifest`], AGENT-16).
pub const NEVER_WRITTEN: &[&str] = &["verify/gates", "verify/baselines", "goldens"];

/// The workspace locks the plan rules know: `<root>Cargo.lock` for each root in
/// [`WORKSPACE_ROOTS`].
pub fn lockfiles() -> Vec<String> {
    WORKSPACE_ROOTS
        .iter()
        .map(|root| format!("{root}Cargo.lock"))
        .collect()
}

/// Whether `pattern` may write a manifest of the workspace at `root` (a folder from
/// [`WORKSPACE_ROOTS`], with its trailing `/`): it overlaps `<root>**/Cargo.toml`, is not wholly
/// inside a deeper workspace root, and is not wholly inside a `src`, `tests`, `benches` or
/// `examples` folder, where the gates read no manifest. A pattern with no wildcard counts only
/// when it names a `Cargo.toml` or a folder: a last name with a dot in it (`Cargo.lock`,
/// `README.md`) is taken to be a file, which holds no manifest. That fails closed: a folder
/// with a dot in its name is listed with its `Cargo.toml`.
fn may_write_manifest(pattern: &str, root: &str) -> bool {
    if !patterns_overlap(pattern, &format!("{root}**/Cargo.toml")) {
        return false;
    }
    let parts = components(pattern);
    if !pattern.contains('*') {
        let last = parts.iter().rev().nth(1).copied().unwrap_or("");
        if last != "Cargo.toml" && last.contains('.') {
            return false;
        }
    }
    // The folders the pattern names before its first wildcard: every path it covers is in them.
    let fixed: Vec<&str> = parts
        .iter()
        .take_while(|c| !c.contains('*'))
        .copied()
        .collect();
    let deeper = WORKSPACE_ROOTS.iter().any(|other| {
        other.len() > root.len() && other.starts_with(root) && {
            let other: Vec<&str> = other.split('/').filter(|c| !c.is_empty()).collect();
            fixed.len() >= other.len() && fixed[..other.len()] == other[..]
        }
    });
    // A name standing for itself is a folder the pattern's paths are inside, or the path itself.
    let in_source = !fixed.is_empty() && in_source_folder(&format!("{}/x", fixed.join("/")));
    !deeper && !in_source
}

/// Gates that check no behaviour; a leaf needs one beyond them.
pub const STYLE_GATES: &[&str] = &["gate.fmt", "gate.clippy", "gate.build", "gate.check"];

/// The prefix of a gate that waits for a person: `approval.architect`.
pub const APPROVAL_GATE: &str = "approval.";

/// The plan limits from the project's agent-orchestration settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanLimits {
    /// `agents.leaf_max_crates`: crates one leaf may change.
    pub max_crates: usize,
    /// `agents.leaf_max_crates_justified`: crates a leaf with a written reason may change.
    pub max_crates_justified: usize,
    /// `agents.plan_max_leaves`: leaves one plan may have.
    pub max_leaves: usize,
}

impl Default for PlanLimits {
    fn default() -> Self {
        Self {
            max_crates: 1,
            max_crates_justified: 3,
            max_leaves: 30,
        }
    }
}

impl PlanLimits {
    /// The project's saved values for agent orchestration, relative to the project root.
    pub const CONFIG_PATH: &'static str = "config/agent-orchestration.ron";

    pub fn from_values(values: &Values) -> Self {
        let int = |key: &str, min: f64, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max) as usize)
        };
        let mut out = Self::default();
        if let Some(n) = int("agents.leaf_max_crates", 1.0, 10.0) {
            out.max_crates = n;
        }
        if let Some(n) = int("agents.leaf_max_crates_justified", 1.0, 10.0) {
            out.max_crates_justified = n;
        }
        if let Some(n) = int("agents.plan_max_leaves", 1.0, 500.0) {
            out.max_leaves = n;
        }
        out
    }

    /// Reads [`Self::CONFIG_PATH`] under the project root; the defaults when it is missing or
    /// does not read.
    pub fn load(root: &Path) -> Self {
        fs::read_to_string(root.join(Self::CONFIG_PATH))
            .ok()
            .and_then(|text| Values::from_ron(&text).ok())
            .map(|values| Self::from_values(&values))
            .unwrap_or_default()
    }
}

/// One entry of `agents/protected-areas.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedArea {
    pub path: String,
    /// Roles from `agents/people.ron`, or people's names; any one may approve.
    pub owners: Vec<String>,
    #[serde(default)]
    pub why: String,
}

/// Paths only their owners may approve changes to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedAreas {
    pub areas: Vec<ProtectedArea>,
}

impl ProtectedAreas {
    /// The map's place in the project.
    pub const PATH: &'static str = "agents/protected-areas.ron";

    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| e.to_string())
    }

    /// Reads [`Self::PATH`] under the project root; an empty map when the project has none.
    pub fn load(root: &Path) -> Result<Self, String> {
        match fs::read_to_string(root.join(Self::PATH)) {
            Ok(text) => Self::from_ron(&text).map_err(|e| format!("{}: {e}", Self::PATH)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", Self::PATH)),
        }
    }
}

/// The layer of every `euc_*` crate and the same-layer edges allowed, from the workspace's
/// layer map (`engine/layers.ron`), which the layer check reads too.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerMap {
    pub layers: BTreeMap<String, u8>,
    pub peers: BTreeSet<(String, String)>,
}

impl LayerMap {
    /// Where the layer map lives, relative to the project root.
    pub const SOURCE: &'static str = "engine/layers.ron";

    pub fn new(layers: &[(&str, u8)], peers: &[(&str, &str)]) -> Self {
        Self {
            layers: layers.iter().map(|(n, l)| (n.to_string(), *l)).collect(),
            peers: peers
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
        }
    }

    /// Reads a map, refusing one that breaks [`Self::check`].
    pub fn from_ron(text: &str) -> Result<Self, String> {
        let map: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        map.check()?;
        Ok(map)
    }

    /// The map's own rule, which every reader applies through [`Self::from_ron`],
    /// [`Self::load`] or the workspace's layer check (BUILD-25): a peer edge joins two crates on
    /// one layer. An edge down a layer needs no peer, and an edge up one is never allowed, so a
    /// peer across two layers is refused, not read as either.
    pub fn check(&self) -> Result<(), String> {
        let across: Vec<String> = self
            .peers
            .iter()
            .filter_map(|(a, b)| match (self.layers.get(a), self.layers.get(b)) {
                (Some(la), Some(lb)) if la != lb => Some(format!(
                    "peer edge {a} (L{la}) -> {b} (L{lb}) joins two layers; a peer edge joins two \
                     crates on one layer"
                )),
                _ => None,
            })
            .collect();
        if across.is_empty() {
            Ok(())
        } else {
            Err(across.join("\n"))
        }
    }

    /// The map as RON, without the comments the file keeps.
    pub fn to_ron(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .expect("a layer map always serialises")
    }

    /// Reads [`Self::SOURCE`] under the project root.
    pub fn load(root: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(root.join(Self::SOURCE))?;
        Self::from_ron(&text)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, format!("{}: {e}", Self::SOURCE)))
    }

    /// Whether `from` may depend on `to`. A crate the map does not know is not checked here; the
    /// layer check refuses it when it is added to the workspace.
    pub fn allows(&self, from: &str, to: &str) -> bool {
        match (self.layers.get(from), self.layers.get(to)) {
            (Some(a), Some(b)) if b < a => true,
            (Some(a), Some(b)) if a == b => self.peers.contains(&(from.into(), to.into())),
            (Some(_), Some(_)) => false,
            _ => true,
        }
    }
}

/// Checks `plan` with the default [`PlanLimits`].
pub fn validate(
    plan: &TaskPlan,
    protected: &ProtectedAreas,
    layers: &LayerMap,
) -> Vec<PlanProblem> {
    validate_with(plan, protected, layers, &PlanLimits::default())
}

/// Checks `plan` against every rule, with the project's limits. Empty means accepted.
pub fn validate_with(
    plan: &TaskPlan,
    protected: &ProtectedAreas,
    layers: &LayerMap,
    limits: &PlanLimits,
) -> Vec<PlanProblem> {
    let mut problems = Vec::new();
    let mut index = BTreeMap::new();
    for (i, leaf) in plan.leaves.iter().enumerate() {
        if index.insert(leaf.task.as_str(), i).is_some() {
            problems.push(PlanProblem::DuplicateLeaf(leaf.task.clone()));
        }
    }
    let n = plan.leaves.len();
    let mut after = vec![Vec::new(); n];
    for (a, b) in &plan.edges {
        match (index.get(a.as_str()), index.get(b.as_str())) {
            (Some(&a), Some(&b)) => after[a].push(b),
            (None, _) => problems.push(PlanProblem::UnknownLeaf(a.clone())),
            (_, None) => problems.push(PlanProblem::UnknownLeaf(b.clone())),
        }
    }

    // Which leaves each leaf reaches; a leaf that reaches itself is on a cycle.
    let reach: Vec<Vec<bool>> = (0..n).map(|start| reachable(&after, start)).collect();
    let mut on_cycle = BTreeSet::new();
    for (i, row) in reach.iter().enumerate() {
        if row[i] && on_cycle.insert(i) {
            let mut members: Vec<String> = (0..n)
                .filter(|&j| row[j] && reach[j][i])
                .inspect(|&j| {
                    on_cycle.insert(j);
                })
                .map(|j| plan.leaves[j].task.clone())
                .collect();
            members.sort();
            members.dedup();
            problems.push(PlanProblem::Cycle(members));
        }
    }

    for (i, a) in plan.leaves.iter().enumerate() {
        for (j, b) in plan.leaves.iter().enumerate().skip(i + 1) {
            if reach[i][j] || reach[j][i] {
                continue;
            }
            if let Some(path) = a
                .write_set
                .iter()
                .find(|p| b.write_set.iter().any(|q| patterns_overlap(p, q)))
            {
                problems.push(PlanProblem::WriteOverlap {
                    a: a.task.clone(),
                    b: b.task.clone(),
                    path: path.clone(),
                });
            }
        }
    }

    for leaf in &plan.leaves {
        if !leaf
            .gates
            .iter()
            .any(|g| !g.starts_with(APPROVAL_GATE) && !STYLE_GATES.contains(&g.as_str()))
        {
            problems.push(PlanProblem::NoGates(leaf.task.clone()));
        }
        for area in &protected.areas {
            let writes = leaf
                .write_set
                .iter()
                .any(|p| patterns_overlap(p, &area.path));
            let approved = area.owners.iter().any(|owner| {
                leaf.gates
                    .iter()
                    .any(|g| g.strip_prefix(APPROVAL_GATE) == Some(owner.as_str()))
            });
            if writes && !approved {
                problems.push(PlanProblem::ProtectedWithoutGate {
                    task: leaf.task.clone(),
                    path: area.path.clone(),
                });
            }
        }
        for never in NEVER_WRITTEN {
            if leaf.write_set.iter().any(|p| patterns_overlap(p, never)) {
                problems.push(PlanProblem::NeverWritten {
                    task: leaf.task.clone(),
                    path: never.to_string(),
                });
            }
        }
        for root in WORKSPACE_ROOTS {
            let lock = format!("{root}Cargo.lock");
            let writes_lock = leaf.write_set.iter().any(|p| patterns_overlap(p, &lock));
            if writes_lock && !leaf.write_set.iter().any(|p| may_write_manifest(p, root)) {
                problems.push(PlanProblem::LockWithoutManifest {
                    task: leaf.task.clone(),
                    lock,
                });
            }
        }
        let crates: BTreeSet<&str> = leaf.crates.iter().map(String::as_str).collect();
        let limit = if leaf
            .justification
            .as_deref()
            .is_some_and(|why| !why.trim().is_empty())
        {
            limits.max_crates_justified
        } else {
            limits.max_crates
        };
        if crates.len() > limit {
            problems.push(PlanProblem::TooManyCrates {
                task: leaf.task.clone(),
                crates: crates.len(),
            });
        }
        for (from, to) in &leaf.adds_deps {
            if !layers.allows(from, to) {
                problems.push(PlanProblem::UpwardEdge {
                    from: from.clone(),
                    to: to.clone(),
                });
            }
        }
    }

    if let Some(limit) = plan.budget_min {
        let total = plan
            .leaves
            .iter()
            .fold(0u32, |sum, leaf| sum.saturating_add(leaf.budget_min));
        if total > limit {
            problems.push(PlanProblem::OverBudget { total, limit });
        }
    }
    if n > limits.max_leaves {
        problems.push(PlanProblem::TooManyLeaves(n));
    }

    problems.sort();
    problems.dedup();
    problems
}

/// The leaves reachable from `start` by one or more edges.
fn reachable(after: &[Vec<usize>], start: usize) -> Vec<bool> {
    let mut seen = vec![false; after.len()];
    let mut stack: Vec<usize> = after[start].clone();
    while let Some(i) = stack.pop() {
        if !seen[i] {
            seen[i] = true;
            stack.extend(&after[i]);
        }
    }
    seen
}

/// Whether some path could match both patterns. A pattern with no wildcard covers everything
/// under it too.
pub fn patterns_overlap(a: &str, b: &str) -> bool {
    let a = components(a);
    let b = components(b);
    meet(&a, &b)
}

pub(crate) fn components(pattern: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = pattern
        .trim_matches('/')
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    if !parts.iter().any(|c| c.contains('*')) {
        parts.push("**");
    }
    parts
}

fn meet(a: &[&str], b: &[&str]) -> bool {
    match (a.first(), b.first()) {
        (None, None) => true,
        (Some(&"**"), _) => meet(&a[1..], b) || (!b.is_empty() && meet(a, &b[1..])),
        (_, Some(&"**")) => meet(a, &b[1..]) || (!a.is_empty() && meet(&a[1..], b)),
        (None, Some(_)) | (Some(_), None) => false,
        (Some(x), Some(y)) => names_meet(x, y) && meet(&a[1..], &b[1..]),
    }
}

/// Whether one folder or file name could match both. Two names with wildcards are taken to.
fn names_meet(a: &str, b: &str) -> bool {
    match (a.contains('*'), b.contains('*')) {
        (false, false) => a == b,
        (true, false) => wildcard(a, b),
        (false, true) => wildcard(b, a),
        (true, true) => true,
    }
}

/// `*` matches any run of characters within a name.
pub(crate) fn wildcard(pattern: &str, name: &str) -> bool {
    let mut pieces = pattern.split('*');
    let first = pieces.next().unwrap_or("");
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let pieces: Vec<&str> = pieces.collect();
    let Some((last, middle)) = pieces.split_last() else {
        return rest.is_empty();
    };
    for piece in middle {
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// Plans on disk: one JSON file per plan in [`PlanStore::DIR`].
#[derive(Clone, Debug)]
pub struct PlanStore {
    dir: PathBuf,
}

impl PlanStore {
    pub const DIR: &'static str = ".eucalyptus/tasks/plans";

    pub fn for_project(root: &Path) -> Self {
        Self {
            dir: root.join(Self::DIR),
        }
    }

    /// Every plan's id, sorted.
    pub fn ids(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut ids: Vec<String> = entries
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                if path.extension()?.to_str()? != "json" {
                    return None;
                }
                let id = path.file_stem()?.to_str()?;
                valid_id(id).then(|| id.to_string())
            })
            .collect();
        ids.sort();
        Ok(ids)
    }

    pub fn get(&self, id: &str) -> io::Result<Option<TaskPlan>> {
        check_id(id)?;
        match fs::read(self.file(id)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| io::Error::new(ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes the plan beside its file, then renames over it, so readers never see half a plan.
    pub fn save(&self, plan: &TaskPlan) -> io::Result<()> {
        check_id(&plan.id)?;
        fs::create_dir_all(&self.dir)?;
        let temp = self
            .dir
            .join(format!(".{}.json.{}.tmp", plan.id, std::process::id()));
        let mut bytes = serde_json::to_vec_pretty(plan).map_err(io::Error::other)?;
        bytes.push(b'\n');
        {
            // Closed before the rename.
            let mut file = fs::File::create(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        fs::rename(&temp, self.file(&plan.id))
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn check_id(id: &str) -> io::Result<()> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("plan id {id:?}: use letters, digits, - and _"),
        ))
    }
}
