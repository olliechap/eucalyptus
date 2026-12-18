//! Behaviour trees (BEH-03): a RON definition cooked to a flat node array in depth-first order, an
//! interpreter that resumes the running branch instead of re-ticking from the root, observer
//! aborts on blackboard keys, and a registry of leaf tasks games extend.
//!
//! Composites remember their running child, so a think costs the depth of the running path.
//! A condition decorator observes one blackboard key: with `Self_` it fails its running branch
//! when the key changes and the condition stops holding; with `LowerPriority` it interrupts a
//! later sibling under the same selector when the key changes and the condition starts holding.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::Entity;
use euc_math::{Rng, WorldPos};
use serde::{Deserialize, Serialize};

use crate::{BbChangeMask, BbDyn, BbLayout, BehaviorError, Blackboard, BrainActions};

/// A node's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BtStatus {
    Success,
    Failure,
    Running,
}

/// How a condition compares its key with its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// True, non-zero or an entity.
    IsSet,
    /// False, zero or no entity.
    NotSet,
}

impl CmpOp {
    pub fn eval(self, key: Option<BbDyn>, value: f64) -> bool {
        let Some(x) = key.and_then(|k| k.as_f64()) else {
            return false;
        };
        match self {
            Self::Eq => x == value,
            Self::Ne => x != value,
            Self::Lt => x < value,
            Self::Le => x <= value,
            Self::Gt => x > value,
            Self::Ge => x >= value,
            Self::IsSet => x != 0.0,
            Self::NotSet => x == 0.0,
        }
    }
}

/// What a condition's key changing may interrupt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AbortMode {
    #[default]
    None,
    /// Fail this branch while it runs, when the condition stops holding.
    #[serde(rename = "Self")]
    Self_,
    /// Interrupt a later sibling under the same selector, when the condition starts holding.
    LowerPriority,
    Both,
}

impl AbortMode {
    fn self_(self) -> bool {
        matches!(self, Self::Self_ | Self::Both)
    }

    fn lower(self) -> bool {
        matches!(self, Self::LowerPriority | Self::Both)
    }
}

/// A task parameter as an asset writes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ParamDef {
    Num(f64),
    /// A blackboard key by name.
    Key(String),
    Text(String),
}

/// A tree as an asset writes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BtNodeDef {
    /// Children in order until one fails.
    Sequence(Vec<BtNodeDef>),
    /// Children in order until one succeeds.
    Selector(Vec<BtNodeDef>),
    /// Runs its child while `key op value` holds.
    Condition {
        key: String,
        op: CmpOp,
        #[serde(default)]
        value: f64,
        #[serde(default)]
        abort: AbortMode,
        child: Box<BtNodeDef>,
    },
    /// Success and failure swapped.
    Invert(Box<BtNodeDef>),
    /// Failure becomes success.
    Succeed(Box<BtNodeDef>),
    /// A registered task.
    Task {
        name: String,
        #[serde(default)]
        params: BTreeMap<String, ParamDef>,
    },
}

/// A cooked task parameter.
#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    Num(f64),
    Key(u16),
    Text(String),
}

/// A task's cooked parameters, by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskParams(pub BTreeMap<String, Param>);

impl TaskParams {
    pub fn num(&self, name: &str) -> Option<f64> {
        match self.0.get(name)? {
            Param::Num(v) => Some(*v),
            _ => None,
        }
    }

    pub fn key(&self, name: &str) -> Option<u16> {
        match self.0.get(name)? {
            Param::Key(k) => Some(*k),
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.0.get(name)? {
            Param::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// Everything a task may touch while its brain decides. There is no world access: brains read
/// their blackboard and perception and write action requests.
pub struct BrainCtx<'a> {
    pub entity: Entity,
    pub tick: u64,
    pub bb: &'a mut Blackboard,
    /// The squad's blackboard, read-only while deciding.
    pub squad_bb: Option<&'a Blackboard>,
    pub actions: &'a mut BrainActions,
    pub perception: Option<&'a crate::PerceptionMemory>,
    /// What gameplay reported about this brain's requests since its last think.
    pub outcomes: &'a [crate::ActionResult],
    pub rng: &'a mut Rng,
    /// Where the brain's eyes are, when it has a body.
    pub pos: Option<WorldPos>,
    /// The difficulty tier combat tasks react and aim by.
    pub tier: Option<&'a crate::DifficultyTier>,
    /// Eight bytes of the running node's own state, zero when the node starts.
    pub scratch: u64,
}

/// A leaf task: data in the tree plus a registered Rust function.
pub trait BtTask: Send + Sync + 'static {
    /// Called when the node starts.
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus;
    /// Called on each later think while it returns `Running`.
    fn tick(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        self.start(ctx, params)
    }
    /// Called when an abort or a state change interrupts it while running.
    fn abort(&self, _ctx: &mut BrainCtx<'_>, _params: &TaskParams) {}
}

/// Waits `ticks` thinks, then succeeds.
struct WaitTask;

impl BtTask for WaitTask {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        ctx.scratch = 0;
        self.tick(ctx, params)
    }

    fn tick(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        ctx.scratch += 1;
        if ctx.scratch as f64 > params.num("ticks").unwrap_or(1.0) {
            BtStatus::Success
        } else {
            BtStatus::Running
        }
    }
}

/// Sets blackboard `key` to `value` (a number, written in the key's type) and succeeds.
struct SetTask;

impl BtTask for SetTask {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let (Some(key), Some(v)) = (params.key("key"), params.num("value")) else {
            return BtStatus::Failure;
        };
        let value = match ctx.bb.layout().ty(key) {
            Some(crate::BbType::Bool) => BbDyn::Bool(v != 0.0),
            Some(crate::BbType::I32) => BbDyn::I32(v as i32),
            Some(crate::BbType::U32) => BbDyn::U32(v as u32),
            Some(crate::BbType::F32) => BbDyn::F32(v as f32),
            _ => return BtStatus::Failure,
        };
        match ctx.bb.set_dyn(key, value) {
            Ok(_) => BtStatus::Success,
            Err(_) => BtStatus::Failure,
        }
    }
}

/// Always succeeds or fails, for wiring trees.
struct ConstTask(BtStatus);

impl BtTask for ConstTask {
    fn start(&self, _: &mut BrainCtx<'_>, _: &TaskParams) -> BtStatus {
        self.0
    }
}

/// Leaf tasks by name. Starts with `wait`, `set`, `succeed`, `fail`, `move_to`, `attack`,
/// `reload`, `engage`, `suppress`, `find_threat` and the civilian library's `idle`, `wander`,
/// `notice`, `flee`, `cower` and `call_police`; games register their own, and their utility
/// scorers.
#[derive(Clone)]
pub struct BtTaskRegistry {
    tasks: Vec<(String, Arc<dyn BtTask>)>,
    by_name: BTreeMap<String, u16>,
    /// Utility consideration inputs games register (BEH-11).
    scorers: Vec<(String, Arc<dyn crate::UtilityScorer>)>,
}

impl std::fmt::Debug for BtTaskRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.by_name.keys()).finish()
    }
}

impl Default for BtTaskRegistry {
    fn default() -> Self {
        let mut r = Self {
            tasks: Vec::new(),
            by_name: BTreeMap::new(),
            scorers: Vec::new(),
        };
        r.register("wait", WaitTask);
        r.register("set", SetTask);
        r.register("succeed", ConstTask(BtStatus::Success));
        r.register("fail", ConstTask(BtStatus::Failure));
        r.register("move_to", crate::tasks::MoveTo);
        r.register("attack", crate::tasks::Attack);
        r.register("reload", crate::tasks::Reload);
        r.register("engage", crate::tasks::Engage);
        r.register("suppress", crate::tasks::Suppress);
        r.register("find_threat", crate::tasks::FindThreat);
        crate::civilian::register(&mut r);
        r
    }
}

impl euc_ecs::Resource for BtTaskRegistry {}

impl BtTaskRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `task` under `name`, replacing one already there.
    pub fn register(&mut self, name: &str, task: impl BtTask) {
        let task: Arc<dyn BtTask> = Arc::new(task);
        match self.by_name.get(name) {
            Some(&i) => self.tasks[usize::from(i)].1 = task,
            None => {
                self.by_name.insert(name.into(), self.tasks.len() as u16);
                self.tasks.push((name.into(), task));
            }
        }
    }

    pub fn index(&self, name: &str) -> Option<u16> {
        self.by_name.get(name).copied()
    }

    pub fn get(&self, index: u16) -> Option<&Arc<dyn BtTask>> {
        self.tasks.get(usize::from(index)).map(|t| &t.1)
    }

    pub fn name(&self, index: u16) -> Option<&str> {
        self.tasks.get(usize::from(index)).map(|t| t.0.as_str())
    }

    /// Registers a utility consideration input under `name`, replacing one already there.
    pub fn register_scorer(&mut self, name: &str, scorer: impl crate::UtilityScorer) {
        let scorer: Arc<dyn crate::UtilityScorer> = Arc::new(scorer);
        match self.scorers.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = scorer,
            None => self.scorers.push((name.into(), scorer)),
        }
    }

    pub fn scorer_index(&self, name: &str) -> Option<u16> {
        self.scorers
            .iter()
            .position(|(n, _)| n == name)
            .map(|i| i as u16)
    }

    pub fn scorer(&self, index: u16) -> Option<&Arc<dyn crate::UtilityScorer>> {
        self.scorers.get(usize::from(index)).map(|s| &s.1)
    }
}

/// A cooked node. `end` is the index just past its subtree.
#[derive(Clone, Debug, PartialEq)]
pub enum BtNode {
    Sequence {
        end: u16,
    },
    Selector {
        end: u16,
    },
    Condition {
        end: u16,
        key: u16,
        op: CmpOp,
        value: f64,
        abort: AbortMode,
    },
    Invert {
        end: u16,
    },
    Succeed {
        end: u16,
    },
    Task {
        end: u16,
        task: u16,
        params: u16,
    },
}

impl BtNode {
    pub fn end(&self) -> u16 {
        match *self {
            Self::Sequence { end }
            | Self::Selector { end }
            | Self::Condition { end, .. }
            | Self::Invert { end }
            | Self::Succeed { end }
            | Self::Task { end, .. } => end,
        }
    }
}

/// A cooked, immutable tree shared by every brain that runs it.
#[derive(Clone, Debug, PartialEq)]
pub struct BehaviorTree {
    pub name: String,
    nodes: Vec<BtNode>,
    params: Vec<TaskParams>,
    /// Task names by the registry index the tree was bound with, for the binary form.
    task_names: BTreeMap<u16, String>,
    /// Key names by layout index, for the binary form.
    key_names: BTreeMap<u16, String>,
}

/// Most nodes in one tree.
pub const MAX_NODES: usize = 4096;

impl BehaviorTree {
    /// Cooks `def` against a task registry and a blackboard layout.
    pub fn cook(
        name: &str,
        def: &BtNodeDef,
        registry: &BtTaskRegistry,
        layout: &BbLayout,
    ) -> Result<Self, BehaviorError> {
        let mut t = Self {
            name: name.into(),
            nodes: Vec::new(),
            params: Vec::new(),
            task_names: BTreeMap::new(),
            key_names: BTreeMap::new(),
        };
        t.push(def, registry, layout)?;
        Ok(t)
    }

    fn key(&mut self, name: &str, layout: &BbLayout) -> Result<u16, BehaviorError> {
        let k = layout
            .index(name)
            .ok_or_else(|| BehaviorError::MissingKey(name.into(), self.name.clone()))?;
        self.key_names.insert(k, name.into());
        Ok(k)
    }

    fn push(
        &mut self,
        def: &BtNodeDef,
        registry: &BtTaskRegistry,
        layout: &BbLayout,
    ) -> Result<(), BehaviorError> {
        if self.nodes.len() >= MAX_NODES {
            return Err(BehaviorError::InvalidAsset(format!(
                "tree `{}` has more than {MAX_NODES} nodes",
                self.name
            )));
        }
        let at = self.nodes.len();
        self.nodes.push(BtNode::Succeed { end: 0 });
        let node = match def {
            BtNodeDef::Sequence(children) | BtNodeDef::Selector(children) => {
                if children.is_empty() {
                    return Err(BehaviorError::InvalidAsset(format!(
                        "tree `{}`: a composite needs children",
                        self.name
                    )));
                }
                for c in children {
                    self.push(c, registry, layout)?;
                }
                let end = self.nodes.len() as u16;
                if matches!(def, BtNodeDef::Sequence(_)) {
                    BtNode::Sequence { end }
                } else {
                    BtNode::Selector { end }
                }
            }
            BtNodeDef::Condition {
                key,
                op,
                value,
                abort,
                child,
            } => {
                let key = self.key(key, layout)?;
                if !value.is_finite() {
                    return Err(BehaviorError::InvalidAsset(format!(
                        "tree `{}`: condition value must be finite",
                        self.name
                    )));
                }
                self.push(child, registry, layout)?;
                BtNode::Condition {
                    end: self.nodes.len() as u16,
                    key,
                    op: *op,
                    value: *value,
                    abort: *abort,
                }
            }
            BtNodeDef::Invert(child) | BtNodeDef::Succeed(child) => {
                self.push(child, registry, layout)?;
                let end = self.nodes.len() as u16;
                if matches!(def, BtNodeDef::Invert(_)) {
                    BtNode::Invert { end }
                } else {
                    BtNode::Succeed { end }
                }
            }
            BtNodeDef::Task { name, params } => {
                let task = registry
                    .index(name)
                    .ok_or_else(|| BehaviorError::UnknownTask(name.clone(), self.name.clone()))?;
                self.task_names.insert(task, name.clone());
                let mut cooked = TaskParams::default();
                for (k, p) in params {
                    let v = match p {
                        ParamDef::Num(n) => Param::Num(*n),
                        ParamDef::Key(key) => Param::Key(self.key(key, layout)?),
                        ParamDef::Text(t) => Param::Text(t.clone()),
                    };
                    cooked.0.insert(k.clone(), v);
                }
                self.params.push(cooked);
                BtNode::Task {
                    end: at as u16 + 1,
                    task,
                    params: (self.params.len() - 1) as u16,
                }
            }
        };
        self.nodes[at] = node;
        Ok(())
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn nodes(&self) -> &[BtNode] {
        &self.nodes
    }

    /// A short label for node `i`: its kind, and the task or condition it runs.
    pub fn node_label(&self, i: u16) -> String {
        let key = |k: &u16| self.key_names.get(k).map_or("?", String::as_str);
        match self.nodes.get(usize::from(i)) {
            None => format!("#{i}?"),
            Some(BtNode::Sequence { .. }) => "sequence".into(),
            Some(BtNode::Selector { .. }) => "selector".into(),
            Some(BtNode::Invert { .. }) => "invert".into(),
            Some(BtNode::Succeed { .. }) => "succeed".into(),
            Some(BtNode::Condition {
                key: k, op, value, ..
            }) => {
                format!("if {} {op:?} {value}", key(k))
            }
            Some(BtNode::Task { task, .. }) => self
                .task_names
                .get(task)
                .map_or("task ?", String::as_str)
                .to_string(),
        }
    }

    /// A fresh per-brain state for this tree.
    pub fn new_state(&self) -> BtState {
        BtState {
            nodes: vec![NodeState::default(); self.nodes.len()],
            status: None,
        }
    }

    /// Checks the tree against a registry and layout: every task and key exists.
    pub fn validate(
        &self,
        registry: &BtTaskRegistry,
        layout: &BbLayout,
    ) -> Result<(), BehaviorError> {
        for (i, name) in &self.task_names {
            if registry.index(name) != Some(*i) {
                return Err(BehaviorError::UnknownTask(name.clone(), self.name.clone()));
            }
        }
        for (i, name) in &self.key_names {
            if layout.index(name) != Some(*i) {
                return Err(BehaviorError::MissingKey(name.clone(), self.name.clone()));
            }
        }
        Ok(())
    }
}

/// One node's per-brain state: 8 bytes of scratch, its status and a composite's cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeState {
    pub running: bool,
    /// For composites, the running child's node index.
    pub cursor: u16,
    pub scratch: u64,
}

/// A brain's state in one tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BtState {
    pub nodes: Vec<NodeState>,
    /// The root's last result.
    pub status: Option<BtStatus>,
}

impl BtState {
    /// The nodes running now, in tree order.
    pub fn running_nodes(&self) -> impl Iterator<Item = u16> + '_ {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.running)
            .map(|(i, _)| i as u16)
    }
}

/// One thing the interpreter did, for traces and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BtTrace {
    Start(u16),
    Tick(u16),
    Abort(u16),
    Result(u16, BtStatus),
}

/// Runs trees.
pub struct BtRunner<'r> {
    pub registry: &'r BtTaskRegistry,
    /// Records what happens when set.
    pub trace: Option<&'r mut Vec<BtTrace>>,
}

impl BtRunner<'_> {
    /// One think: resumes the running branch, or starts from the root. `changed` is the keys
    /// changed since the brain last thought, for observer aborts.
    pub fn tick(
        &mut self,
        tree: &BehaviorTree,
        state: &mut BtState,
        ctx: &mut BrainCtx<'_>,
        changed: &BbChangeMask,
    ) -> BtStatus {
        if state.nodes.len() != tree.nodes.len() {
            *state = tree.new_state();
        }
        if tree.nodes.is_empty() {
            return BtStatus::Failure;
        }
        let s = self.exec(tree, state, ctx, changed, 0);
        state.status = Some(s);
        s
    }

    /// Interrupts whatever is running, calling each running task's `abort`.
    pub fn abort(&mut self, tree: &BehaviorTree, state: &mut BtState, ctx: &mut BrainCtx<'_>) {
        if state.nodes.len() == tree.nodes.len() && !tree.nodes.is_empty() {
            self.abort_range(tree, state, ctx, 0, tree.nodes.len() as u16);
        }
        state.status = None;
    }

    fn note(&mut self, t: BtTrace) {
        if let Some(trace) = self.trace.as_deref_mut() {
            trace.push(t);
        }
    }

    fn abort_range(
        &mut self,
        tree: &BehaviorTree,
        state: &mut BtState,
        ctx: &mut BrainCtx<'_>,
        from: u16,
        end: u16,
    ) {
        for i in from..end {
            let n = &mut state.nodes[usize::from(i)];
            if n.running
                && let BtNode::Task { task, params, .. } = tree.nodes[usize::from(i)]
            {
                ctx.scratch = n.scratch;
                if let Some(t) = self.registry.get(task) {
                    t.abort(ctx, &tree.params[usize::from(params)]);
                }
                self.note(BtTrace::Abort(i));
            }
            state.nodes[usize::from(i)] = NodeState::default();
        }
    }

    fn cond(tree: &BehaviorTree, ctx: &BrainCtx<'_>, i: u16) -> bool {
        match tree.nodes[usize::from(i)] {
            BtNode::Condition { key, op, value, .. } => op.eval(ctx.bb.get_dyn(key), value),
            _ => false,
        }
    }

    fn exec(
        &mut self,
        tree: &BehaviorTree,
        state: &mut BtState,
        ctx: &mut BrainCtx<'_>,
        changed: &BbChangeMask,
        i: u16,
    ) -> BtStatus {
        let ui = usize::from(i);
        let node = tree.nodes[ui].clone();
        let result = match node {
            BtNode::Task { task, params, .. } => {
                let resuming = state.nodes[ui].running;
                ctx.scratch = if resuming { state.nodes[ui].scratch } else { 0 };
                let p = &tree.params[usize::from(params)];
                let s = match self.registry.get(task) {
                    Some(t) if resuming => {
                        self.note(BtTrace::Tick(i));
                        t.tick(ctx, p)
                    }
                    Some(t) => {
                        self.note(BtTrace::Start(i));
                        t.start(ctx, p)
                    }
                    None => BtStatus::Failure,
                };
                state.nodes[ui] = NodeState {
                    running: s == BtStatus::Running,
                    cursor: 0,
                    scratch: if s == BtStatus::Running {
                        ctx.scratch
                    } else {
                        0
                    },
                };
                s
            }
            BtNode::Sequence { end } | BtNode::Selector { end } => {
                let seq = matches!(node, BtNode::Sequence { .. });
                let first = i + 1;
                let mut c = if state.nodes[ui].running {
                    state.nodes[ui].cursor
                } else {
                    first
                };
                if !seq && state.nodes[ui].running {
                    // Lower-priority aborts: an earlier condition whose key changed and now holds
                    // takes over from the running child.
                    let mut j = first;
                    while j < c {
                        if let BtNode::Condition { key, abort, .. } = tree.nodes[usize::from(j)]
                            && abort.lower()
                            && changed.contains(key)
                            && Self::cond(tree, ctx, j)
                        {
                            let run_end = tree.nodes[usize::from(c)].end();
                            self.abort_range(tree, state, ctx, c, run_end);
                            c = j;
                            break;
                        }
                        j = tree.nodes[usize::from(j)].end();
                    }
                }
                loop {
                    if c >= end {
                        break if seq {
                            BtStatus::Success
                        } else {
                            BtStatus::Failure
                        };
                    }
                    let r = self.exec(tree, state, ctx, changed, c);
                    match (r, seq) {
                        (BtStatus::Running, _) => {
                            state.nodes[ui].cursor = c;
                            break BtStatus::Running;
                        }
                        (BtStatus::Failure, true) | (BtStatus::Success, false) => break r,
                        _ => c = tree.nodes[usize::from(c)].end(),
                    }
                }
            }
            BtNode::Condition {
                end, key, abort, ..
            } => {
                if state.nodes[ui].running {
                    if abort.self_() && changed.contains(key) && !Self::cond(tree, ctx, i) {
                        self.abort_range(tree, state, ctx, i + 1, end);
                        BtStatus::Failure
                    } else {
                        self.exec(tree, state, ctx, changed, i + 1)
                    }
                } else if Self::cond(tree, ctx, i) {
                    self.exec(tree, state, ctx, changed, i + 1)
                } else {
                    BtStatus::Failure
                }
            }
            BtNode::Invert { .. } => match self.exec(tree, state, ctx, changed, i + 1) {
                BtStatus::Success => BtStatus::Failure,
                BtStatus::Failure => BtStatus::Success,
                BtStatus::Running => BtStatus::Running,
            },
            BtNode::Succeed { .. } => match self.exec(tree, state, ctx, changed, i + 1) {
                BtStatus::Running => BtStatus::Running,
                _ => BtStatus::Success,
            },
        };
        if !matches!(node, BtNode::Task { .. }) {
            state.nodes[ui] = NodeState {
                running: result == BtStatus::Running,
                cursor: if result == BtStatus::Running {
                    state.nodes[ui].cursor
                } else {
                    0
                },
                scratch: 0,
            };
        }
        self.note(BtTrace::Result(i, result));
        result
    }
}

const MAGIC: &[u8; 4] = b"EBT\0";
/// The cooked tree format's version.
pub const TREE_FORMAT_VERSION: u16 = 1;

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    fn str(&mut self, v: &str) {
        self.u16(v.len().min(usize::from(u16::MAX)) as u16);
        self.0
            .extend_from_slice(&v.as_bytes()[..v.len().min(usize::from(u16::MAX))]);
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

fn bad(why: &str) -> BehaviorError {
    BehaviorError::InvalidAsset(format!("cooked tree: {why}"))
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], BehaviorError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or_else(|| bad("truncated"))?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, BehaviorError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, BehaviorError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn f64(&mut self) -> Result<f64, BehaviorError> {
        let mut a = [0u8; 8];
        a.copy_from_slice(self.take(8)?);
        Ok(f64::from_bits(u64::from_le_bytes(a)))
    }
    fn str(&mut self) -> Result<String, BehaviorError> {
        let n = usize::from(self.u16()?);
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| bad("a name is not UTF-8"))
    }
}

fn op_code(op: CmpOp) -> u8 {
    op as u8
}

fn op_from(c: u8) -> Option<CmpOp> {
    [
        CmpOp::Eq,
        CmpOp::Ne,
        CmpOp::Lt,
        CmpOp::Le,
        CmpOp::Gt,
        CmpOp::Ge,
        CmpOp::IsSet,
        CmpOp::NotSet,
    ]
    .get(usize::from(c))
    .copied()
}

fn abort_from(c: u8) -> Option<AbortMode> {
    [
        AbortMode::None,
        AbortMode::Self_,
        AbortMode::LowerPriority,
        AbortMode::Both,
    ]
    .get(usize::from(c))
    .copied()
}

impl BehaviorTree {
    /// The cooked binary form. Tasks and keys are stored by name and bound again on load.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(MAGIC);
        w.u16(TREE_FORMAT_VERSION);
        w.str(&self.name);
        w.u16(self.nodes.len() as u16);
        for n in &self.nodes {
            match *n {
                BtNode::Sequence { end } => {
                    w.u8(0);
                    w.u16(end);
                }
                BtNode::Selector { end } => {
                    w.u8(1);
                    w.u16(end);
                }
                BtNode::Condition {
                    end,
                    key,
                    op,
                    value,
                    abort,
                } => {
                    w.u8(2);
                    w.u16(end);
                    w.u16(key);
                    w.u8(op_code(op));
                    w.f64(value);
                    w.u8(abort as u8);
                }
                BtNode::Invert { end } => {
                    w.u8(3);
                    w.u16(end);
                }
                BtNode::Succeed { end } => {
                    w.u8(4);
                    w.u16(end);
                }
                BtNode::Task { end, task, params } => {
                    w.u8(5);
                    w.u16(end);
                    w.u16(task);
                    w.u16(params);
                }
            }
        }
        w.u16(self.params.len() as u16);
        for p in &self.params {
            w.u16(p.0.len() as u16);
            for (k, v) in &p.0 {
                w.str(k);
                match v {
                    Param::Num(n) => {
                        w.u8(0);
                        w.f64(*n);
                    }
                    Param::Key(k) => {
                        w.u8(1);
                        w.u16(*k);
                    }
                    Param::Text(t) => {
                        w.u8(2);
                        w.str(t);
                    }
                }
            }
        }
        for names in [&self.task_names, &self.key_names] {
            w.u16(names.len() as u16);
            for (i, n) in names {
                w.u16(*i);
                w.str(n);
            }
        }
        w.0
    }

    /// Loads a cooked tree and binds it to `registry` and `layout`. Any bytes give a tree or an
    /// error, never a panic.
    pub fn from_bytes(
        bytes: &[u8],
        registry: &BtTaskRegistry,
        layout: &BbLayout,
    ) -> Result<Self, BehaviorError> {
        let mut r = Reader { b: bytes, at: 0 };
        if r.take(4)? != MAGIC {
            return Err(bad("not a cooked tree"));
        }
        let version = r.u16()?;
        if version != TREE_FORMAT_VERSION {
            return Err(bad(&format!(
                "format version {version}, expected {TREE_FORMAT_VERSION}"
            )));
        }
        let name = r.str()?;
        let count = usize::from(r.u16()?);
        if count == 0 || count > MAX_NODES {
            return Err(bad("node count out of range"));
        }
        let mut nodes = Vec::with_capacity(count);
        for _ in 0..count {
            let tag = r.u8()?;
            let end = r.u16()?;
            nodes.push(match tag {
                0 => BtNode::Sequence { end },
                1 => BtNode::Selector { end },
                2 => {
                    let key = r.u16()?;
                    let op = op_from(r.u8()?).ok_or_else(|| bad("unknown comparison"))?;
                    let value = r.f64()?;
                    let abort = abort_from(r.u8()?).ok_or_else(|| bad("unknown abort mode"))?;
                    if !value.is_finite() {
                        return Err(bad("condition value not finite"));
                    }
                    BtNode::Condition {
                        end,
                        key,
                        op,
                        value,
                        abort,
                    }
                }
                3 => BtNode::Invert { end },
                4 => BtNode::Succeed { end },
                5 => BtNode::Task {
                    end,
                    task: r.u16()?,
                    params: r.u16()?,
                },
                _ => return Err(bad("unknown node kind")),
            });
        }
        let pcount = usize::from(r.u16()?);
        let mut params = Vec::new();
        for _ in 0..pcount {
            let n = usize::from(r.u16()?);
            let mut p = TaskParams::default();
            for _ in 0..n {
                let k = r.str()?;
                let v = match r.u8()? {
                    0 => Param::Num(r.f64()?),
                    1 => Param::Key(r.u16()?),
                    2 => Param::Text(r.str()?),
                    _ => return Err(bad("unknown parameter kind")),
                };
                p.0.insert(k, v);
            }
            params.push(p);
        }
        let mut tables = [BTreeMap::new(), BTreeMap::new()];
        for table in &mut tables {
            let n = usize::from(r.u16()?);
            for _ in 0..n {
                let i = r.u16()?;
                table.insert(i, r.str()?);
            }
        }
        if r.at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        let [task_names, key_names] = tables;
        check_shape(&nodes, 0, count as u16)?;
        // Rebind stored task and key indices to this registry and layout by name.
        let mut task_map = BTreeMap::new();
        for (i, n) in &task_names {
            let to = registry
                .index(n)
                .ok_or_else(|| BehaviorError::UnknownTask(n.clone(), name.clone()))?;
            task_map.insert(*i, to);
        }
        let mut key_map = BTreeMap::new();
        for (i, n) in &key_names {
            let to = layout
                .index(n)
                .ok_or_else(|| BehaviorError::MissingKey(n.clone(), name.clone()))?;
            key_map.insert(*i, to);
        }
        let key_of = |k: u16| {
            key_map
                .get(&k)
                .copied()
                .ok_or_else(|| bad("a key has no name"))
        };
        for n in &mut nodes {
            match n {
                BtNode::Condition { key, .. } => *key = key_of(*key)?,
                BtNode::Task {
                    task, params: p, ..
                } => {
                    *task = *task_map
                        .get(task)
                        .ok_or_else(|| bad("a task has no name"))?;
                    if usize::from(*p) >= params.len() {
                        return Err(bad("parameter index out of range"));
                    }
                }
                _ => {}
            }
        }
        for p in &mut params {
            for v in p.0.values_mut() {
                if let Param::Key(k) = v {
                    *k = key_of(*k)?;
                }
            }
        }
        let task_names = task_map
            .iter()
            .map(|(from, to)| (*to, task_names[from].clone()))
            .collect();
        let key_names = key_map
            .iter()
            .map(|(from, to)| (*to, key_names[from].clone()))
            .collect();
        Ok(Self {
            name,
            nodes,
            params,
            task_names,
            key_names,
        })
    }
}

/// Checks that the nodes in `from..end` are one well-formed subtree each, back to back.
fn check_shape(nodes: &[BtNode], from: u16, end: u16) -> Result<(), BehaviorError> {
    // An explicit stack keeps hostile input from overflowing the call stack.
    let mut stack = vec![(from, end)];
    while let Some((mut i, end)) = stack.pop() {
        if i >= end {
            return Err(bad("empty subtree"));
        }
        while i < end {
            let n = nodes
                .get(usize::from(i))
                .ok_or_else(|| bad("node out of range"))?;
            let e = n.end();
            if e <= i || e > end {
                return Err(bad("subtree bounds"));
            }
            match n {
                BtNode::Task { .. } if e != i + 1 => return Err(bad("a task has children")),
                BtNode::Task { .. } => {}
                BtNode::Sequence { .. } | BtNode::Selector { .. } => stack.push((i + 1, e)),
                BtNode::Condition { .. } | BtNode::Invert { .. } | BtNode::Succeed { .. } => {
                    let child = nodes
                        .get(usize::from(i + 1))
                        .ok_or_else(|| bad("missing child"))?;
                    if i + 1 >= e || child.end() != e {
                        return Err(bad("a decorator needs exactly one child"));
                    }
                    stack.push((i + 1, e));
                }
            }
            if from == 0 && i == 0 && e != end {
                return Err(bad("the root must span the tree"));
            }
            i = e;
        }
    }
    Ok(())
}
