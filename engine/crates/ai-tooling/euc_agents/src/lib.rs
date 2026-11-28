//! Agent orchestration: the task board people and agents share, and the harnesses that run agents.
//!
//! Eucalyptus does not run models itself. An agent harness such as Claude Code runs the model
//! and drives the engine through the MCP server in `euc_engine_mcp`. This crate holds what both
//! sides share:
//!
//! - [`TaskStore`]: tasks on disk in `.eucalyptus/tasks/`. People file them in the studio,
//!   agents read and update them over MCP, and both see the same history. A person marking a
//!   task done approves its generated and third-party assets ([`approve_task_assets`]), and
//!   is the record a golden proposal on the task waits for ([`TaskStore::done_by`]).
//! - [`task_links`]: everything reviewed under a task (its assets, and golden proposals through
//!   a [`LinkSource`] `euc_verify` implements), for the task page and `tasks_get`.
//! - [`HARNESSES`]: how to connect Claude Code, Codex CLI, Gemini CLI, Cursor and VS Code.
//! - [`open_terminal`]: the studio's Run and Launch, which open a terminal at the project with
//!   a harness running in it.
//! - [`CONTENT_AGENTS`]: placement, dressing and lighting suggestions, as task templates and
//!   briefs a harness's model follows through a person's open studio.
//!
//! - [`read_trailers`]: the `Task:` (a board task or work package), `Harness:` and `Gates:`
//!   trailers a commit made for a task carries, which `xtask provenance verify` checks over a range.
//!
//! - [`TaskPlan`] and [`validate`]: a request split into leaf tasks, stored in
//!   [`PlanStore::DIR`], and the fixed rules it must pass before any leaf starts.
//!   [`plan_view`] is the graph the studio's plan review draws, and [`accept_plan`] files a
//!   plan's leaves once a person accepts it.
//!
//! - [`Workspace`]: a task's git worktree on `agents/<task>`, and the check that its diff stays
//!   inside the task's write set.
//!
//! - [`required_gates`]: the approval gates a change needs, from its diff and the protected-area
//!   map. A task moved to review with a workspace carries them ([`Task::gates`]).
//!
//! This crate does not open a socket and does not call a model. A harness it starts in a
//! terminal calls the model, in the person's own window and account.

#![forbid(unsafe_code)]

mod approval;
mod content;
mod gates;
mod harness;
mod launch;
mod links;
mod plan;
mod plan_review;
mod provenance;
mod tasks;
mod workspace;

pub use approval::{
    approve_task_assets, content_folders, is_game_name, is_person, task_assets, task_ref,
    AssetApproval,
};
pub use content::{ContentAgent, ContentScene, CONTENT_AGENTS, CONTENT_LABEL};
pub use gates::{
    change_digest, gates_changed, gates_note, required_gates, review_change, review_gates,
    ApprovalGate, ChangeSet, FileChange, GateKind, GateReview, NEST_MAX, SCAN_MAX_BYTES,
    WORKSPACE_ROOTS,
};
pub use harness::{
    find_program, task_prompt, ConfigFormat, Harness, BUILD_ARGS, HARNESSES, SERVER_ARGS,
    SERVER_NAME, SERVER_PROGRAM,
};
pub use launch::{
    open_terminal, open_terminal_in, Launch, LaunchPlan, Os, LAUNCH_DIR, LINUX_TERMINALS,
};
pub use links::{asset_links, task_links, LinkKind, LinkSource, LinkState, TaskLink, TaskLinks};
pub use plan::{
    lockfiles, patterns_overlap, validate, validate_with, LayerMap, PlanLeaf, PlanLimits,
    PlanProblem, PlanStore, ProtectedArea, ProtectedAreas, TaskPlan, APPROVAL_GATE, NEVER_WRITTEN,
    STYLE_GATES,
};
pub use plan_review::{
    accept_plan, edit_plan, plan_view, AcceptError, PlanEdgeView, PlanEdit, PlanNode, PlanRules,
    PlanView,
};
pub use provenance::{
    read_trailers, CommitProvenance, TaskRef, TaskTrailers, MISPLACED, TRAILER_KEYS,
};
pub use tasks::{
    Check, CheckOutcome, FileDecision, Priority, Risk, Task, TaskChange, TaskKind, TaskMeta,
    TaskNote, TaskRun, TaskState, TaskStore,
};
pub use workspace::{
    covers, path_problem, Workspace, WorkspaceError, BRANCH_PREFIX, UNPAIRED_LOCK, WORKTREE_DIR,
};
