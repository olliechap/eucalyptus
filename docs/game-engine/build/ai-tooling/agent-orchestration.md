# Agent orchestration build spec (`euc_agents`)

| | |
|---|---|
| Module spec | [ai-tooling/agent-orchestration.md](../../modules/ai-tooling/agent-orchestration.md) |
| Crates | `euc_agents` (L6); `euc_agents_runtime` and `euc_agents_service` are specified, not built |
| Level now | v1 partial: task board, harness catalogue and launch, content agents |
| Next level | plan validator, worktree workspaces, provenance and build-plan tasks (M1), approval gates and review links (P3a), scheduler and merge queue (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 3,629 lines, 47 tests: `tasks.rs` (`TaskStore`, one JSON file per `Task` in `.eucalyptus/tasks/`,
  states, notes, `approve_task_assets`, `done_by`), `approval.rs`, `harness.rs` (`HARNESSES`,
  `find_program`), `launch.rs` (`open_terminal`, `task_prompt`), `content.rs` (`CONTENT_AGENTS`),
  `provenance.rs` (`read_trailers`, `TaskTrailers`; `xtask provenance verify`, AGENT-03 done).
  `xtask plan --file <ID>` files a board task for a ready WP (AGENT-04 done; kind `feature`, as
  the board has no `code` kind); `--allow-review` counts dependencies merged at `review`, and
  `--accept-order` lists the `review` WPs to mark `done` (AGENT-15 review). `plan.rs` (`TaskPlan`, `PlanStore`, `validate`, `LayerMap` parsed
  from `engine/layers.ron`, `ProtectedAreas`; AGENT-01 done). `workspace.rs` (`Workspace`
  create, open, `check_write_set`, remove, over the `git` program; `open_terminal_in`; AGENT-02
  review). `plan_review.rs` (`plan_view`, `edit_plan`, `accept_plan`; AGENT-07 review). `gates.rs` (`required_gates`, `ApprovalGate`, `ChangeSet`, `Workspace::change_set`;
  a task moved to review with a workspace carries its gates; AGENT-05 review). `links.rs`
  (`TaskLinks`, `LinkSource`, `task_links`; AGENT-06 review).
- Agents reach the board through the engine MCP `tasks_*` tools and cannot mark a task done.
- **Missing:** a `WorkspaceProvider` tying workspaces to task state, the orchestrator writing provenance trailers, the scheduler, the merge queue and
  post-merge monitor, metrics, the kill switch, the orchestrator service. Settings: 12 keys, 3 live
  (the plan limits).
- This crate never calls a model or uses the network; a harness it starts does, in the person's own
  terminal (module spec README D13). Every WP below keeps that.

## Work packages

### AGENT-01 Plan files and the plan validator

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** A `TaskPlan` (a DAG of leaf tasks with write sets, gates and budgets) is stored next to its
tasks and checked by deterministic rules before any leaf starts.

**Read first.** Module spec What to build items 1, 4 and 5, task slicing step 2 and the invariants;
`tasks.rs`; `engine/xtask/src/layers.rs` for the layer map the validator reuses.

**Change.** New `src/plan.rs`. Plans live at `.eucalyptus/tasks/plans/<id>.json`. The layer map is
read from the workspace (until BUILD-05 moves it to RON, call into a small copy of `LAYERS` exposed
by `xtask` as a library module, or parse `layers.rs`'s table; pick the simpler and say which in the
PR).

**API.**

```rust
pub struct TaskPlan { pub id: String, pub title: String, pub leaves: Vec<PlanLeaf>, pub edges: Vec<(String, String)> }
pub struct PlanLeaf { pub task: String, pub write_set: Vec<String>, pub read_set: Vec<String>,
    pub gates: Vec<String>, pub budget_min: u32, pub crates: Vec<String> }
pub enum PlanProblem { Cycle(Vec<String>), WriteOverlap { a: String, b: String, path: String },
    NoGates(String), OverBudget { total: u32, limit: u32 }, ProtectedWithoutGate { task: String, path: String },
    TooManyLeaves(usize), TooManyCrates { task: String, crates: usize }, UpwardEdge { from: String, to: String } }
pub fn validate(plan: &TaskPlan, protected: &ProtectedAreas, layers: &LayerMap) -> Vec<PlanProblem>;
```

**Tests.** One per `PlanProblem` variant with a seeded invalid plan; a property test that a random
valid DAG with disjoint write sets passes; problems come out sorted.

**Settings.** `agents.leaf_max_crates`, `agents.leaf_max_crates_justified` and `agents.plan_max_leaves`
become live.

**Done when.** `cargo test -p euc_agents`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Rules only, no heuristics or model calls; `Cargo.lock`, gate files, goldens and baselines
can never be in a leaf's write set (invariant 2).

Notes from the done sweep (not blocking, `reviews/done-sweep/batch2-ruling-a.md` A3):
- `plan.rs`:309 builds `reach`, n by n booleans, before it checks `TooManyLeaves`, so a plan with
  very many leaves allocates quadratically; checking the count first would bound it.
- The engine's own crate test goldens (the `tests/golden(s)` folders under crates) are neither in
  the protected map nor in `NEVER_WRITTEN`. Whether they should be is a question for qa-lead,
  not an AGENT-01 defect.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A3; record `reviews/done-sweep/AGENT-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### AGENT-02 Worktree workspaces with the write-set check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | AGENT-01 | done |

**Goal.** Starting a task creates a git worktree on `agents/<task>`, and submitting it refuses a diff
that touches a path outside the task's write set.

**Read first.** Module spec What to build item 8, task slicing step 3; `launch.rs` (`open_terminal`
should start the harness in the worktree).

**Change.** New `src/workspace.rs`. Shell out to `git worktree add/remove` and `git diff --name-only`
(no git library). Worktrees live under `.eucalyptus/worktrees/<task>`; `target/` is shared through
`CARGO_TARGET_DIR`.

**API.** `pub struct Workspace { pub task: String, pub path: PathBuf, pub branch: String }`;
`Workspace::create(repo, task) -> Result<Workspace, WorkspaceError>`;
`Workspace::check_write_set(&self, allowed: &[String]) -> Result<(), Vec<String>>` (the offending
paths); `Workspace::remove(self)`.

**Tests.** In a temporary git repo created by the test: `create_makes_branch_and_folder`,
`edit_outside_set_is_rejected`, `glob_in_set_allows_matching_paths`, `remove_cleans_up`. A red-team
list of 20 path tricks (`..`, symlinks, case, renames out of the set) all rejected.

**Done when.** `cargo test -p euc_agents`; `cargo run -p xtask -- ci`.

**Review.** Never runs `git push` or touches the main worktree's index.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-a.md` A8; record `reviews/done-sweep/AGENT-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### AGENT-03 Provenance trailers and `xtask provenance verify`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** Commits made for a task carry trailers that name the task, harness and gates, and a check
lists commits on a range whose trailers are missing or malformed.

**Read first.** Module spec What to build item 13, task slicing step 4.

**Change.** `src/provenance.rs` (parse and format); `xtask provenance verify <range>` in
`engine/xtask/src/main.rs`, shelling out to `git log --format`. Trailers: `Task:`, `Harness:`,
`Gates:`. A commit with none is reported as "no provenance", not an error, until a person decides
the rule applies to every commit (this repository has many commits without them).

**Tests.** `trailers_round_trip`, `malformed_task_trailer_reported`, a fixture repo with three
commits.

**Done when.** `cargo test -p euc_agents -p xtask`; `cargo run -p xtask -- provenance verify HEAD~5..HEAD`
runs; `cargo run -p xtask -- ci`.

**Review.** Provenance is read from git, never rewritten.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A8; record `reviews/done-sweep/AGENT-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### AGENT-04 Board tasks from ready work packages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** A person can file a board task for any ready WP in one step, with the WP's handoff prompt
as the task's brief, so a harness started from the studio works from the build spec.

**Read first.** [Build specs README](../README.md) "Handing a WP to a model"; `engine/xtask/src/plan.rs`
(`plan --json`); `tasks.rs` `Task` fields; `launch.rs` `task_prompt`.

**Change.** `xtask plan --file <ID>` writes a task (kind `feature`, labels `wp` and `wp:<ID>`, the
prompt from the README with the id filled in) through `TaskStore`; it refuses a WP that is not ready
or already has an open task. The studio's Tasks page action is SHELL's, not this WP's.

**Tests.** `filing_ready_wp_creates_task`, `filing_twice_is_refused`, `blocked_wp_is_refused`.

**Done when.** `cargo test -p xtask -p euc_agents`; `cargo run -p xtask -- ci`.

**Review.** Filing never changes a WP's status; the implementer does that on its branch.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-a.md` A8; record `reviews/done-sweep/AGENT-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### AGENT-05 Approval gate engine

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | AGENT-02 | done |

**Goal.** A task in review shows the approval gates its diff requires (protected paths, public API
change, new `unsafe`, dependency change, budget or spec change, licence change), computed from the
diff and `agents/protected-areas.ron`.

**Read first.** Module spec What to build item 9, task slicing step 5; `approval.rs`;
`agents/protected-areas.ron` and `agents/people.ron`.

**Change.** `src/gates.rs`. Public API diff by comparing `pub` items from `cargo public-api`-style
output if available, else a syntactic scan of changed files with `syn` (state which in the PR).

**Tests.** A labelled corpus of 40 small diffs in `tests/fixtures/gates/` (written by the test, not
copied from elsewhere): zero missed gates, false positives listed.

**Fixed after the done sweep (batch7-ruling-b B3).** The move to done works the gates out again
and refuses a diff that changed after review; a task whose worktree is gone is refused too
(`Task::gates_workspace`). `Task` gained that public field, so the studio's two `Task { .. }`
literals (`euc_editor/src/collab.rs` and `euc_editor/src/people.rs`) need
`gates_workspace: false` when the studio's engine pin moves past this change.

**Done when.** `cargo test -p euc_agents`; `cargo run -p xtask -- ci`.

**Review.** The engine only reports gates; approving them stays a person's action.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/combo-pr531-review.md` Z8 to Z12, which closes `reviews/done-sweep/batch7-ruling-b.md` B3, with the gate-engine sign-off (delegated) and Z9's follow-ups added to AGENT-18; record `reviews/done-sweep/AGENT-05.md`; merged in #531 (9e550fee), with its logs `ci-logs/combo-apipe02-rhi07-agent05-ci-8fe71313.log`, `ci-logs/combo-apipe02-rhi07-agent05-dbg-8fe71313.log`, `ci-logs/combo-apipe02-rhi07-agent05-targeted-da33a761.log`, `ci-logs/combo-pr531-adapter-da33a761.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### AGENT-06 Review links (engine side)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | AGENT-05 | done |

**Goal.** Verification golden proposals and asset review items carry a task id, and `euc_agents`
lists a task's linked items (`TaskLinks`) for the studio's task page and `tasks_get` to show.

**Read first.** Module spec What to build item 10, task slicing step 6; `euc_verify`'s golden
`Proposal` (already carries `task`); `euc_asset_db`'s `Provenance` (`task`) and
`euc_agents::approve_task_assets`.

**Change.** `TaskLinks` in `euc_agents`, built from the asset database and from link sources
through a trait `euc_agents` defines; `euc_verify` implements it for its golden proposals. No
`euc_agents` → `euc_verify` edge: `euc_verify` already depends on `euc_agents`, so it would be a
cycle.

**Tests.** `golden_proposal_links_to_task`, `asset_review_links_to_task`, `task_lists_linked_items`.

**Done when.** `cargo test -p euc_agents -p euc_verify -p euc_asset_db`; `cargo run -p xtask -- ci`.

**Built (review).** `links.rs`: `LinkKind`, `LinkState` (pending, approved by, rejected by with
the note), `TaskLink`, `TaskLinks` (`pending`, `of_kind`), the `LinkSource` trait, `asset_links`
and `task_links`. An asset links to a task when its newest provenance entry naming the task is
`Generated` or `Agent`, or when the task lists its path (an accepted file decision, or its write
set with no decision) and its current bytes are generated or third party: the same batch
`approve_task_assets` approves. A file the person turned down on the task shows as rejected.
`euc_verify::FsGoldenStore` implements `LinkSource` for proposals whose `task` names the task.
Tested in `tests/links.rs` and `golden.rs`. `tasks_get` does not list links yet: that changes the
MCP tool's output, so AGENT-14 does it.

**Studio half.** Collaboration changelists that carry a task id, and the task page that draws
`TaskLinks`, are the studio's (`euc_collab` and its task board page, in the studio's repository),
filed there as a studio WP; name it here once it exists, as AGENT-11 names WED-07.

**Review.** A task's `done` stays the one approval record (invariant 7); a link never approves
anything by itself.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B9 to B14; record `reviews/done-sweep/AGENT-06.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### AGENT-07 Plan review in the studio

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | AGENT-01 | done |

**Goal.** The studio shows a plan as a graph of its leaves with the validator's problems, and a
person accepts or edits it before its leaves are filed.

**Read first.** Module spec task slicing step 7; editor-shell's task board page.

**Tests.** Plan view model tests in `euc_agents`; studio page snapshot per the editor-shell pattern.

**Done when.** `cargo test -p euc_agents`; `cargo run -p xtask -- ci`.

**Built (review).** `plan_review.rs`: `plan_view`, `PlanEdit` and `edit_plan`, `accept_plan`
(a person only, nothing filed while the validator finds a problem), tested in
`tests/plan_review.rs`. `euc_editor` moved to the studio's repository, so the page and its snapshot
are the studio's; it draws `PlanView` as it comes.

**Studio half.** The plan page and its snapshot are the studio's, filed there as a studio WP; name it
here once it exists.

**Review.** Accepting a plan files tasks; it never starts a harness by itself.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-a.md` A10, with its Done when corrected to the engine half and a Studio-half line added; record `reviews/done-sweep/AGENT-07.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### AGENT-08 Scheduler with crate leases

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | AGENT-02, AGENT-07, AGENT-16 | todo |

**Scope.** Ready tasks whose dependencies are done and whose write sets do not overlap tasks in
progress; crate-level write leases; priority; `agents.max_concurrent_runs`; the kill switch
(`agents.paused`) stops new runs and blocks merges within 30 s.

**Read first.** Before it runs any task through `Workspace::check_write_set`, a person has ruled on the Open question 'the committed lock (BUILD-17)' (AGENT-16's Still open).

**Spec.** What to build items 6 and 17, task slicing step 8.

### AGENT-09 Merge queue, post-merge monitor and revert tasks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | AGENT-08, AGENT-03 | todo |

**Scope.** Submit through collaboration's `VcsProvider`, re-run impacted gates on the rebased change,
bisect batch failures, watch nightly gates and telemetry for regressions attributed to recent
merges, and open revert tasks. Needs a person's decision on forge access (see COLLAB-04).

**Spec.** What to build items 11 and 12, task slicing step 9.

### AGENT-10 WASM trial path for untrusted intake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | AGENT-08, SCRIPT-09 | todo |

**Scope.** Untrusted gameplay changes run as WASM mods in a trial sandbox before any native code is
written for them.

**Spec.** Task slicing step 10.

### AGENT-11 Content agents for terrain, foliage and procgen

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | review |

**Scope.** New content agent briefs and task templates that work through the world editor's terrain,
foliage, spline and procgen tools, staging their suggestion as one run for a person to accept. Those
tools are the studio's (its WED-07, in the studio's repository); this WP starts once they exist.

**Spec.** [Content agents](../../modules/ai-tooling/agent-orchestration.md#content-agents).

**Expanded (2026-12-10).** The studio's repository is not readable from here, so the world
editor's command ids are not known. The briefs are written so they do not need them: each has
the agent find the studio's commands with `surface_search` and `surface_describe` on `editor`,
and stop with a task note when the studio serves none; it tries shapes and scatter rules in a
throwaway headless session with the engine's own `terrain_*` tools, and reads and previews
graphs with the read-only `procgen_*` tools, before staging through `editor_invoke` under
`task-<id>`. `terrain`, `foliage` and `procgen` join `CONTENT_AGENTS`, so the studio's Agents
page and the MCP prompts list them with no other change. A spline brief waits for WED-07.

**Tests.** `content::tests`: every brief names the shared studio tools; the three new briefs
search for their commands, stop without them, and name only tools this server serves;
`euc_engine_mcp`'s prompt list.

**Done when.** `cargo test -p euc_agents -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Built (review).** As expanded above. Provisional on: the studio's WED-07 (not in this
repository). Still open:
- Person check: once the studio serves WED-07, run each brief against an open level and adjust
  the briefs to its command ids.
- A spline content agent.

### AGENT-12 Telemetry and verification intake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | AGENT-09, TELE-07 | todo |

**Scope.** The orchestrator service's intake API: regression tasks from telemetry alerts and nightly
verification findings, deduped by signature, with triage of kind and risk.

**Spec.** What to build items 2, 3 and 15.

### AGENT-13 v3 at 500 concurrent runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | AGENT-12 | todo |

**Scope.** 500 concurrent runs, autonomous revert for autonomous changes, spec change proposals from
playtest findings.

**Spec.** [Evolution path](../../modules/ai-tooling/agent-orchestration.md#evolution-path) v3.

### AGENT-14 `tasks_get` lists a task's links

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | AGENT-06 | done |

**Scope.** `tasks_get` returns the task's `TaskLinks` (kind, id, summary, state), sorted as
`task_links` sorts them, with `FsGoldenStore` as a source. Describe `links` in the tool's summary,
bump `tasks_get` to version 2 (engine-mcp invariant 5; `ToolDesc` has no output schema yet),
refresh `catalogue.json` and keep the MCP-08 drift check green. `euc_engine_mcp` takes
`euc_verify` as a normal dependency (peer edge approved in `reviews/agent14-dependency-decision.md`).
`TaskSurface` holds its sources as `LinkSource` trait objects; `TaskSurface::new` adds
`FsGoldenStore`, and `with_link_source` adds a host's own. A read must not write: open the asset databases
read-only, or without writing the index cache or rewriting duplicate-id `.meta` files.

**Tests.** A task with a pending asset, an approved asset and a rejected golden proposal lists all
three in order; an unknown task id is an error, not an empty list; a `tasks_get` call leaves the
project's files unchanged.

**Done when.** `cargo test -p euc_engine_mcp -p euc_engine_mcp_client -p euc_agents -p euc_verify
-p euc_asset_db`; `cargo run -p xtask -- ci`.

**Built (review).** `tasks_get` (version 2) returns the task with `links`: each `{kind, id,
summary, state, by, reason}`, sorted as `task_links` sorts them, read from the assets and from
`TaskSurface`'s sources. `TaskSurface::new` adds `FsGoldenStore` (with `NoTasksDone`, so the
server's store can never approve), `without_link_sources` starts with none, and
`with_link_source` adds one. A source that fails leaves the task readable, with `links: []` and
`links_error`. `asset_links` opens the content folders with `AssetDb::open_read_only`, which
writes neither the index cache nor a `.meta`. `euc_engine_mcp` depends on `euc_verify`, with the
approved `layers.ron` peer edge. Tested in `euc_engine_mcp/tests/tasks_links.rs` (five tests:
order, unknown task, nothing written, a failing source, a host's source) and
`euc_asset_db`'s `read_only_open_writes_nothing`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A1, with the architect sign-off for `engine/layers.ron`:379 to :382 already given (`reviews/agent14-dependency-decision.md`:150 to :163) and confirmed on main; AGENT-19 filed; record `reviews/done-sweep/AGENT-14.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### AGENT-15 Provisional dependencies in the build plan

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | AGENT-04 | done |

**Scope.** From the ruling in `reviews/p3b-review-deps-decision.md`:

- **`plan --ready --allow-review`.** Lists `todo` WPs whose dependencies are each `done`, or `review`
  on `origin/main`. Statuses are read from the ref through `git show <ref>:<path>`, with `--ref`
  defaulting to `origin/main`, so a `review` that exists only on an unmerged branch never counts. A
  missing ref fails with "run `git fetch origin main`". Each listed WP names its provisional
  dependencies and flags any whose `Still open:` list names a person-only check. Plain `--ready`
  keeps its meaning.
- **`plan --file <ID> --allow-review`.** Files the board task under the same rule, and writes the
  provisional dependencies into the brief.
- **`plan --accept-order`.** The `review` WPs in dependency order, each with its count of dependents
  and its open person checks, starting with the WPs that unblock the most work.
- **`check-plan` error.** A WP that is `done` while a dependency is not `done`.

**Tests.** `allow_review_counts_merged_review_only` (a fixture ref in which one WP is `review` on the
branch but `todo` on the ref), `done_needs_done_dependencies`, `accept_order_is_topological`.

**Done when.** `cargo test -p xtask`; `cargo run -p xtask -- ci`.

**Built (review).** In `xtask/src/plan.rs`: `load_at_ref` reads every build spec at a ref with `git
ls-tree` and `git show` (with `GIT_DIR`, `GIT_INDEX_FILE` and `GIT_WORK_TREE` cleared) into a
`Merged` that also holds the ref's short id and date, and fails on a ref that is not a commit with
"run `git fetch origin <branch>`". Under `--allow-review` every status comes from the ref:
`provisional_ready` lets a WP start when it is `todo` on the ref (and `todo` in the working tree if
it is there), and each dependency is `done` or `review` on the ref; otherwise it says which
dependency waits and its status on the ref. `ready_provisional` lists those WPs, and `file_task`
uses the same function. Each listed WP names its `review` dependencies and the person checks still
open on them or on any of their ancestors not `done`. Outline WPs are marked "expand first". A
person-only check is a `Still open:` bullet starting `Person check:` (`WorkPackage::person_checks`);
PLAT-05's 1 kHz check and PLAT-06's IPv6 and cut-datagram checks now carry it, with no status
changed. `accept_order` holds back a `review` WP with a dependency that is neither `done` nor
`review`, or that depends on a held one, and prints why; the rest go in dependency order, the one
with the most transitive dependents not yet `done` first. `check` reports a `done` WP with a
dependency that is not `done`. The brief for `--file --allow-review` gains a "Provisional
dependencies" section naming the ref and its id, the dependencies and their person checks. `--ref`
without `--allow-review`, or `--allow-review` without `--ready` or `--file`, is a usage error.
Tested by the three named tests (the first also covers a dependency `done` only on the branch, a
WP merged at `review` with a stale `todo` checkout, a reopened dependency, and a check two levels
up), `accept_order_holds_reopened_dependencies`, `still_open_person_checks`, and filing's
`allow_review_files_with_provisional_dependencies`.

A WP's body runs to the next heading outside a fenced code block, so a `#[derive]` line in a
fence no longer ends it and hides a `Person check:` bullet after it (RHI-22). Fences follow
CommonMark (backticks or tildes, an info string only on the opening line). A fence that runs into
a WP heading or to the end of its file fails `check-plan` with the fence's line. Tested by
`code_fences_do_not_end_a_body` and `an_unclosed_fence_is_an_error`.

Provisional on: AGENT-04 (review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A6; record `reviews/done-sweep/AGENT-15.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### AGENT-16 The lockfile follows its manifest in write sets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | BUILD-17 | done |

**Goal.** BUILD-17 commits `engine/Cargo.lock`, so a task that adds a crate or a dependency edge
(third-party or between workspace crates) changes the lock along with its manifest. The plan
validator and the write-set check let a leaf write a lock only together with a `Cargo.toml` of
the same workspace, every lock change still raises the `dependency` gate, and a lock-only change
(`cargo update`) stays out of implementation tasks: it is a dedicated task a person approves. It
lands before AGENT-08 runs tasks through the write-set check.

**Read first.** Module spec: Workspaces, Approval gates (the `dependency` row), Invariants to put in
every prompt (item 2), and the Open question "the committed lock, BUILD-17" under Risks and open
questions. Build-system BUILD-17 (its step 5). `euc_agents/src/plan.rs` (`validate_with`,
`NEVER_WRITTEN`, `patterns_overlap`), `src/plan_review.rs` (`Display for PlanProblem`, the tasks a
problem names), `src/workspace.rs` (`check_write_set`, `changes`), and `src/gates.rs`
(`WORKSPACE_ROOTS`, `in_source_folder`, the `dependency` gate on `Cargo.toml` and `Cargo.lock`).

**Change.** `euc_agents` only:
- `src/plan.rs`: `Cargo.lock` and `engine/Cargo.lock` leave `NEVER_WRITTEN`. A new rule: for each
  workspace root in `WORKSPACE_ROOTS`, a leaf whose write set may write `<root>Cargo.lock` must
  also hold a pattern that may write a manifest of that workspace, else
  `PlanProblem::LockWithoutManifest { task, lock }`. A pattern may write a manifest of root `R`
  when it overlaps `R**/Cargo.toml`, is not wholly inside a deeper root (the engine lock is not
  paired by `engine/fuzz/Cargo.toml`), and is not wholly inside a `src`, `tests`, `benches` or
  `examples` folder (where the gates read no manifest).
- `src/plan_review.rs`: the problem's text, and it names its task.
- `src/workspace.rs`: `check_write_set` refuses a changed `Cargo.lock` (any path with that name)
  that the diff does not pair with a changed manifest of the same workspace: a `Cargo.toml` under
  the lock's folder, outside a source folder, and with no other `Cargo.lock` on disk in a folder
  between the two. The refusal is one entry naming the path and the reason, so the person sees why.
- `src/gates.rs`: `in_source_folder` becomes `pub(crate)`. The `dependency` gate is unchanged.
- Specs: Implementation status and `progress.md`. Invariant 2 and the Workspaces text are not
  rewritten: their proposed text stays in this WP (below) until a person rules on the Open
  question; the module spec carries a pending note pointing here.

**API.**

```rust
pub enum PlanProblem { /* … */ LockWithoutManifest { task: String, lock: String }, /* … */ }
pub const NEVER_WRITTEN: &[&str] = &["verify/gates", "verify/baselines", "goldens"];
/// `<root>Cargo.lock` for each root in `WORKSPACE_ROOTS`.
pub fn lockfiles() -> Vec<String>;
pub const UNPAIRED_LOCK: &str; // the reason in check_write_set's entry
```

`Workspace::check_write_set(&self, allowed: &[String]) -> Result<(), Vec<String>>` keeps its
signature; an `Err` entry for an unpaired lock reads `<path>: a lock changes only with a
Cargo.toml of its workspace; a lock-only change (cargo update) is a person's task`.

**Steps.**
1. Plan rule and problem; the old `NEVER_WRITTEN` lock entries go.
2. The workspace pairing check.
3. Tests; Implementation status, `progress.md`.

**Tests.** In `tests/plan.rs`: `a_lock_with_its_manifest_passes` (`engine/Cargo.lock` with
`engine/crates/x/Cargo.toml`, with `engine/Cargo.toml`, and with a whole crate folder `engine/crates/x`),
`a_lock_alone_is_refused` (`engine/Cargo.lock` alone, with `engine/crates/x/src`, and with
`engine/fuzz/Cargo.toml`; the problem's text names the lock and says a lock-only change is a
person's task); `never_written` keeps the gate configs. In `tests/workspace.rs`:
`a_lock_change_with_its_manifest_passes` and `a_lock_only_change_is_refused` (a lock changed alone,
and a lock changed with only a nested workspace's manifest). In `tests/gates.rs`:
`a_lock_change_always_raises_the_dependency_gate` (the lock alone, the lock with a manifest, the
root lock).

**Settings.** None.

**Done when.** From `engine/`: `cargo test -p euc_agents` passes, `cargo run -p xtask -- check-plan`
passes, and `cargo run -p xtask -- ci` passes.

**Review.** A person rules on the Open question and, if they accept the lean, applies the proposed
invariant 2 and Workspaces text below.

**Proposed text (pending the BUILD-17 Open question; not applied).**
- Invariant 2: "A run never modifies files outside its task's write set. Gate configs, goldens and
  baselines are never in an implementation task's write set; a workspace's `Cargo.lock` is in one
  only with a `Cargo.toml` of the same workspace, and a lock-only change is a dedicated task with a
  person's approval."
- Workspaces, write-set enforcement: "A lockfile (`Cargo.lock`) is in a write set only with a
  manifest of its workspace, and the submitted diff must change both; every lock change raises the
  `dependency` gate. A lock-only change (`cargo update`) is a dedicated task with a person's
  approval, never an implementation task."

**Spec.** Workspaces; Approval gates (dependency diff); Invariants to put in every prompt, item 2;
build-system BUILD-17.

**Built.**
- **Plan validator.** `NEVER_WRITTEN` keeps `verify/gates`, `verify/baselines` and `goldens`; the two lock entries left it. For each root in `WORKSPACE_ROOTS` (`""`, `engine/`, `engine/fuzz/`), a leaf whose write set overlaps `<root>Cargo.lock` needs a pattern that may write a manifest of that workspace, else `PlanProblem::LockWithoutManifest { task, lock }`, shown as "T-1 writes engine/Cargo.lock without a Cargo.toml of its workspace: a lock changes only with its manifest, and a lock-only change (cargo update) is a person's task". `lockfiles()` lists the locks. The fuzz workspace's lock, which `NEVER_WRITTEN` did not list, now follows the same rule.
- **Which pattern pairs a lock.** It overlaps `<root>**/Cargo.toml`; it is not wholly inside a deeper root (`engine/fuzz` does not pair the engine's lock); it is not wholly inside a `src`, `tests`, `benches` or `examples` folder, where the gates read no manifest (AGENT-22); and a pattern with no wildcard must name a `Cargo.toml` or a folder. The plan's path rule lets a plain path cover everything under it, so without that last check `engine/Cargo.lock` would pair itself (through `engine/Cargo.lock/Cargo.toml`), and so would `engine/README.md`. A last name with a dot is taken to be a file: patterns carry no file/folder bit, and this fails closed (a folder with a dot in its name is listed with its `Cargo.toml`).
- **Write-set check.** `check_write_set` keeps its signature. A changed path named `Cargo.lock` that the set allows is still refused unless the diff changes a `Cargo.toml` under the lock's folder, outside a source folder, with no `Cargo.lock` on disk in a folder between the two. The check reads the disk rather than `WORKSPACE_ROOTS`, because workspaces are used in a game's repository too, whose nested workspaces the engine's list does not know. The entry is `<path>: <UNPAIRED_LOCK>`, so the `Err` list (already holding paths and git errors) says why; a lock outside the set is refused as a bare path, as before.
- **Dependency gate.** Unchanged: `required_gates` raises `dependency` (`licence-owner`) for any changed file named `Cargo.lock`, with or without a manifest, at any root, and when the lock is deleted; `a_lock_change_always_raises_the_dependency_gate` pins that. The plan does not ask a leaf to carry `approval.licence-owner` up front: the gate is computed from the diff (AGT-D4), as it is for a manifest change.
- **Tests.** `tests/plan.rs`: `a_lock_with_its_manifest_passes`, `a_lock_alone_is_refused` (also `src`, `tests/**`, a `Cargo.toml` under `src`, the fuzz manifest and folder, `docs/Cargo.toml`, `engine/README.md`, `Cargo.toml.bak`, and `**/Cargo.lock` alone, which refuses all three locks), `never_written` on the gate configs. `tests/workspace.rs`: `a_lock_change_with_its_manifest_passes` (a new crate, the workspace manifest committed on the branch) and `a_lock_only_change_is_refused` (the lock alone, with code, with a manifest under `src`, with the nested workspace's manifest and lock, then paired; and a lock outside the set). `tests/gates.rs`: `a_lock_change_always_raises_the_dependency_gate`.
- **Docs.** The module spec's Implementation status and the AGENT-01 paragraph's rule list, and `progress.md`'s row and section. Invariant 2 and the Workspaces text are not rewritten; the Workspaces section carries a marked pending note pointing at the proposed text above. The Open question stays open.

Still open:
- For Ollie: rule on the module spec's Open question "the committed lock (BUILD-17)"; if the lean is accepted, apply the proposed invariant 2 and Workspaces text above; if not, file a WP that returns the locks to `NEVER_WRITTEN`. AGENT-08 runs no task through `check_write_set` before that ruling.
- Person check: rule on the agent-orchestration Open question "the committed lock (BUILD-17)" (not marked Decided here), and if the lean is accepted, apply the proposed invariant 2 and Workspaces text above in place of the pending note.
- The plain-path rule ('a last name with a dot is a file', fails closed): approved (delegated, 2026-12-08).
- A lock-only change has no task kind of its own yet: no leaf can make one, so `cargo update` is done by a person outside the plan, as CONTRIBUTING says. A dedicated `cargo update` task kind with a person's approval is for whoever builds task kinds into plans (AGENT-08 or later).
- AGENT-08 should call `check_write_set` with the leaf's write set and show the `UNPAIRED_LOCK` reason as is.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-b.md` AGENT-16; record `reviews/done-sweep/AGENT-16.md`.

### AGENT-17 Misplaced provenance trailers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | AGENT-03 | done |

**Scope.** 91 commits on main, all from October 2026, put `Task:`, `Harness:` and `Gates:` in a
paragraph before the `Co-Authored-By` paragraph, where neither git nor `read_trailers` reads them
as trailers, so `provenance verify` reports "no provenance" for them.
- `xtask provenance verify` reports a `Task:`/`Harness:`/`Gates:` block outside the message's last
  paragraph as misplaced (malformed), with a fixture commit that does so.
- The agent commit guidance puts the trailers in the final paragraph with `Co-Authored-By`.
- Whether every commit must carry them stays a person's decision, as AGENT-03 says.
Off the P3b → P4 gate. Filed by the AGENT-03 done ruling
(`reviews/done-sweep/batch2-ruling-a.md` A8).

**Spec.** [agent-orchestration.md](../../modules/ai-tooling/agent-orchestration.md) (provenance
trailers, AGENT-03).

**Built.**
- **The check.** `read_trailers` (`euc_agents/src/provenance.rs`) still reads only the last paragraph. It now also looks for a misplaced block: a paragraph other than the subject and the last, where every line is a `Key: value` trailer and at least two of `Task`, `Harness` and `Gates` appear. One `Task:` line in prose is not a block. A misplaced block adds `MISPLACED` (exported) to the commit's problems, so `xtask provenance verify` reports it as malformed and fails the range.
- **Tests.** `a_trailer_block_before_the_last_paragraph_is_misplaced` covers the October shape (the block, then a `Co-Authored-By` paragraph), the fixed shape (one final paragraph) and prose with one `Task:` line. The `xtask provenance` fixture repository gains a fourth commit in the misplaced shape, and the verify test expects it reported.
- **Guidance.** `docs/agents.md` ("Several agents at once") says to put `Task:`, `Harness:` and `Gates:` in the last paragraph with `Co-Authored-By`, with an example.
- **Not changed.** Old commits are not rewritten, and whether every commit must carry the trailers stays a person's decision (AGENT-03). This checkout is shallow, so a run over main's history here reads no trailers; the 91 commits stay countable from a full clone.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row AGENT-17; record `reviews/done-sweep/AGENT-17.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### AGENT-18 Gate evasion paths and hostile sources

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | AGENT-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the AGENT-05 ruling (`reviews/done-sweep/batch7-ruling-b.md` B3).
- Unsafe or public API in a file that does not end in `.rs` is not scanned; such a file can be
  reached through `#[path = "x.txt"] mod x;`, `include!` or `include_str!`. Gate any change to a
  file a changed `.rs` file names that way.
- A change to `agents/protected-areas.ron` or `agents/people.ron` raises no gate, because neither
  file is in the gate map. Add both to the map (the Decision Maker ruled this addition wanted).
- `syn::parse_file` and the recursive `walk_unsafe` overflow the stack on deeply nested balanced
  delimiters, and whole files are read with no size cap; both abort the process computing gates.
  Cap the nesting depth and the file size before parsing, and fall back to the line scan.
- From the AGENT-05 fix review (`reviews/combo-pr531-review.md` Z9): removing the worktree before
  the first review leaves `gates_workspace` false, so done goes through as "never had a
  workspace" although `.eucalyptus/worktrees/<id>.base` and the task branch remain. Treat either
  as "had a workspace", and fail closed (XS).
- Also Z9: gates are not a fingerprint of the diff. Record a digest of the change set, or the
  branch tip, at review, and require it unchanged at done (S). And the refusal on a change of
  approvers says "paths or evidence"; name approvers too.

**Review.** The gate map is a protected file: its change is a separate commit, reviewed.

**Spec.** [agent-orchestration.md](../../modules/ai-tooling/agent-orchestration.md) (approval gates).

**Built (review).** Code reached from a file that does not end in `.rs`: the gate engine reads every `#[path = "…"]`, `include!`, `include_str!` and `include_bytes!` in a changed `.rs` file, from tokens (or lines when the source does not tokenise). A changed file one names is scanned as Rust for `unsafe` and security and raises the naming crate's `public_api` gate, and adding, removing or changing such a name raises it too, with a name that is not one literal shown as such. `agents/protected-areas.ron` and `agents/people.ron` are in the gate map, owned by `architect`, in a separate commit. Source over `SCAN_MAX_BYTES` (4 MiB) or nested deeper than `NEST_MAX` (128) is never handed to `syn` or walked: it is line scanned. `Workspace::change_set` does not read a side over 4 MiB; such a file is marked `oversized` and raises every gate its kind could (for a `.rs` file, `public_api`, `unsafe` and `security`) with evidence that it was not read. A task whose worktree is gone but whose `.base` file or branch remains is an error at review and at done (`Workspace::leftovers`), never "no workspace". The move to review records `gates_digest`, a blake3 digest of the change set (each path and both sides, length-prefixed), and the move to done refuses a diff whose digest changed though its gates did not. The refusal for changed gates names approvers too. Tests: corpus cases `path-attribute`, `include-macro`, `include-added`, `gate-map` and `people` in `tests/gates.rs`, plus `deep_nesting_is_line_scanned_not_parsed` (200,000 nested parentheses on a 256 KiB stack), `an_oversized_file_raises_its_gates_unread` and `the_digest_tells_diffs_with_equal_gates_apart`; `tests/workspace.rs::a_diff_changed_under_equal_gates_and_a_half_removed_workspace_fail_closed`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, reviewed in batch 4a (`reviews/p4m-b4a-pr608-review.md`), its protected files signed off there and in `reviews/combo-pr531-review.md`; record `reviews/done-sweep/AGENT-18.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### AGENT-19 A task's game is one path segment

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | — | done |

**Goal.** Off the P3b → P4 gate (security). Filed by the AGENT-14 done ruling (`reviews/done-sweep/batch18-ruling-a.md` A1, F1).
`approval.rs`:59 `content_folders` joins `TaskMeta.game` into a path unchecked
(`format!("engine/games/{}/content", game.trim())`), and `meta_schema` lets any `tasks_create` caller
set it to free text; `asset_links`, `task_assets` and `approve_task_assets` (which writes approvals)
use that join. Refuse a `game` that is not a single plain segment, at `TaskMeta` creation and in
`content_folders`.

**Tests.** `..` and `a/b` are refused; an approval never touches a path outside `engine/games/`.

**Spec.** [agent-orchestration.md](../../modules/ai-tooling/agent-orchestration.md) (tasks).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A1 F1, built in #564 (eadbfd2b) and checked by the Decision Maker (the game name is one plain path segment; every folder is checked against its root after canonicalising), with `ci-logs/agent19-beh09-targeted-6a85206.log` and `ci-logs/agent19-beh09-oldcode-36011db.log`; record `reviews/done-sweep/AGENT-19.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the fix was read at #564's head). Every dependency is `done`.

### AGENT-20 Gates follow `cfg_attr` paths and `concat!` includes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | AGENT-18 | done |

**Goal.** Filed by the #608 review (`reviews/p4m-b4a-pr608-review.md`, N2). `inclusions` misses
`#[cfg_attr(cond, path = "x.txt")]`, and a non-`.rs` file named only through `concat!` is not
mapped. Both fail open: the included file gets no Rust scan. Follow both, or raise the file's gates
when a target cannot be resolved.

**Tests.** Fixtures for a `cfg_attr` path and a `concat!` include, each raising the gates of what it
names.

**Spec.** [agent-orchestration.md](../../modules/ai-tooling/agent-orchestration.md).

**Built (review).** Batch 8. Both, and failing closed for the rest. `inclusions` reads the
`path = …` attributes inside `cfg_attr(condition, …)`, nested too, and a path given as
`concat!` of string literals, for `#[path]` and the three `include` macros alike; a leading
`env!("CARGO_MANIFEST_DIR")` in the `concat!` is read as the crate's folder, so a path into another
crate resolves; the next part must start with `/`, or the name fails closed (`"_evil/…"` names a
sibling folder, `euc_spin_evil`, not one inside the crate). A name that still cannot be resolved (another `env!`, another macro, a path out of
the project) no longer drops out: every changed file in the change that is not `.rs`, in any crate
or none, counts as included, so it is scanned as Rust and raises the naming crate's API gate. The
line scan (a source too deep to tokenise) is a degraded mode and fails closed the same way
unconditionally, whatever its lines say, so an `env!` path, a `cfg_attr` split over lines and a
path into another crate are all covered. Tests: corpus cases `cfg-attr-path`, `concat-include`,
`unresolved-include`, `manifest-dir-include` (a path into `euc_other`) and
`unresolved-include-outside` (an `env!("OUT_DIR")` path, with the changed file outside any crate)
and `manifest-dir-sibling` (`env!("CARGO_MANIFEST_DIR")` then `"_evil/src/payload.in"`)
(each `unsafe` in the named file raises `unsafe` and `public_api:euc_spin`; every one of these
gates is missed on main), and `a_line_scanned_include_it_cannot_resolve_fails_closed` for the
line scan: `concat!`, one-line `cfg_attr`, `include!(env!(…))`, `cfg_attr` over two and over three
lines (rustfmt's layout), and paths into another crate and outside any crate. The line-scan
shapes are in that test, not the corpus, since each needs a 400 KB body to be line scanned.

Round 1 of the #715 review (`reviews/p4m-b8-pr715-review.md`) filed AGENT-21 (S4); its re-review
folded B4 to B6 into AGENT-21.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 7, reviewed in `reviews/p4m-b8-pr715-review.md` (B3 fixed with its corpus case; B4 to B6 folded into AGENT-21); record `reviews/done-sweep/AGENT-20.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### AGENT-21 Gates follow includes from unchanged files

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | AGENT-20 | done |

**Goal.** Filed by the #715 review (`reviews/p4m-b8-pr715-review.md`, S4). The gates follow
includes only from `.rs` files that are in the change, so a change to an included file alone
(`src/inner.txt` gaining `unsafe`) raises nothing, and an innocent `include!("x.in")` landed first
lets a later change to `x.in` alone pass with no gate. For each changed file that is not `.rs`,
scan the workspace's unchanged `.rs` sources of its crate (and those that name a path outside any
crate) for inclusions that name it, and raise its gates as for a changed includer. Nothing in the
engine uses a non-`.rs` include today, so there is no exposure yet.

The #715 re-review found three more parser holes, there since AGENT-18: `#[path]` inside an
inline `mod m { … }`, a renamed macro (`use std::include as inc; inc!(…)`) and a raw identifier
(`r#include!`). Chasing include shapes one at a time does not converge, so the design is
structural: a changed file that is not `.rs` and that no known mapping claims (a `.rs` include the
parser resolved, or a known non-Rust kind such as a manifest, a doc or an asset the gates read
another way) fails closed to the broadest gate set, the unsafe and security scan and the API gate
of its crate (or of every crate when it is in none). That covers every include shape whatever the
parser sees, and the parser becomes an optimisation that only narrows the gates.

**Tests.** A corpus case where only `src/inner.txt` changes, gaining `unsafe`, named by an
unchanged `lib.rs`, raises `unsafe` and the crate's API gate. Corpus cases for `#[path]` inside an
inline `mod m { … }`, `use std::include as inc; inc!(…)` and `r#include!(…)`, each naming a changed
file that gains `unsafe`, raise `unsafe` and the crate's API gate.

**Spec.** [agent-orchestration.md](../../modules/ai-tooling/agent-orchestration.md).

**Built (review).** Batch 9. The structural design, not a workspace scan: `required_gates` sends a
changed file that is not `.rs` and that no parsed include names to `unclaimed_file`, which fails
closed as the ruling says:
- **Known kinds.** Only manifests (`Cargo.toml`, `Cargo.lock`, `deny.toml`,
  `rust-toolchain.toml`) and Markdown docs, which the gates read another way, are not read as
  Rust (`known_kind`).
- **Every other file is scanned.** Each side with text goes through the `unsafe` and security
  scan as an included file does, whether or not it parses: a payload with trailing tokens
  (`unsafe { … };` then anything, which rustc compiles under `#[allow(incomplete_include)]`)
  parses as neither a Rust file nor an expression, so a parse result may not decide the scan
  (review B1). Source that does not tokenise is line scanned.
- **The parser only narrows.** A side that parses as a Rust file with items raises the file's
  crate's API gate (`crate_of`, or the path itself outside any crate). A side nested deeper than
  `NEST_MAX` raises the API and `unsafe` gates unread.
- **Oversized files.** One that is not `.rs` and not a known kind raises the API, `unsafe` and
  security gates unread wherever it is: under `src/`, beside `Cargo.toml` or outside every crate
  (review S9).
- **Cost.** Data that says `unsafe` as a bare word now raises the `unsafe` gate: the corpus lists
  `data-file-is-not-rust` as its second known false positive. Every tracked non-`.rs` file under
  `engine/crates/` added whole as a one-file change: 126 of 289 raise a code gate, against 101 at
  fedfe929; the 25 new are 17 of the gate corpus's own `.case` fixtures (which hold Rust) and 8
  `euc_online` and `euc_online_svc` protocol and cluster files raising security
  (`ci-logs/p4m/agent21-unclaimed-measure.log`).

The unchanged workspace is not read: whichever unchanged file includes the changed one, its
content is scanned the same way. Tests: corpus cases `included-file-alone` (only `src/inner.txt`
changes), `path-in-inline-mod` (rustc reads it from `src/outer/`, where the parser looked in
`src/`), `renamed-include`, `raw-include` (each raises `unsafe` and `public_api:euc_spin`; all eight
gates are missed at the AGENT-20 head), `trailing-tokens-payload` and `trailing-junk-payload`
(each raises `unsafe`; both missed at fedfe929) and `data-file-is-not-rust` (a listed false
positive), and `an_oversized_unclaimed_file_in_a_crate_fails_closed` (in a crate, beside
`Cargo.toml` and outside every crate; a doc does not).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 15, reviewed in `reviews/p4m-b9-pr731-review.md` (B1 fixed and CLEAR at cac8b082; S10 filed as AGENT-22); record `reviews/done-sweep/AGENT-21.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### AGENT-22 Manifests and docs are known kinds only outside source folders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | AGENT-21 | done |

**Goal.** Filed by the #731 re-review (`reviews/p4m-b9-pr731-review.md`, S10), applying the
AGENT-21 ruling. `known_kind` exempted every `*.md`, `Cargo.toml`, `Cargo.lock`, `deny.toml` and
`rust-toolchain.toml` by file name at any depth, but rustc includes a file whatever its name
(`include!("notes.md")` and `#[path = "x/Cargo.toml"] pub mod m;` both compile with 1.99), and
the gates read no manifest or doc under a crate's source folders. An unclaimed `src/notes.md`,
`src/x/Cargo.toml` or `src/rust-toolchain.toml` holding `unsafe` raised no gate, and
`src/deny.toml` only `licence`. Exempt `Cargo.toml` and Markdown only outside `src/`, `tests/`,
`benches/` and `examples/`, and the workspace files (the lock, `deny.toml`,
`rust-toolchain.toml`) only at a workspace root; scan everything else.

**Tests.** A corpus case for each bypass the review gave, each raising `unsafe` and the crate's
API gate, one for a nested `Cargo.lock`, and the oversized check for a doc and a manifest under
`src/`.

**Spec.** [agent-orchestration.md](../../modules/ai-tooling/agent-orchestration.md).

**Built.** `known_kind` holds for `Cargo.toml` and Markdown only when no folder in the
path is `src`, `tests`, `benches` or `examples` (`in_source_folder`), and for `Cargo.lock`,
`deny.toml` and `rust-toolchain.toml` only in a folder `WORKSPACE_ROOTS` lists (the repository
root, `engine/` and `engine/fuzz/`, where the repository keeps them), so a `rustls` bump in
`engine/Cargo.lock` still raises no `security`. `workspace_files_live_only_at_the_listed_roots`
walks the checkout and fails when a tracked workspace file is anywhere else, so the list follows
the repository. Corpus cases `doc-in-src`, `manifest-in-src`, `toolchain-in-src`, `deny-in-src`
and `doc-in-tests` each raise `unsafe` and `public_api:euc_spin`, and `nested-lock` (a
`Cargo.lock` in a crate's `assets/`) raises `unsafe` and its path's API gate; each is missed at
42efa7f6. `an_oversized_unclaimed_file_in_a_crate_fails_closed` now checks `src/notes.md`,
`src/x/Cargo.toml` and a crate's `Cargo.lock` fail closed and the workspace's own files do not.
A manifest's own gates (`dependency`, `licence`) still come from `manifest`, which reads by name:
`deny-in-src` (`licence`) and `nested-lock` (`dependency`) list them as known false positives,
four in all with `private-module` and `data-file-is-not-rust`. The #741 review (`reviews/p4m-b10-pr741-review.md`, S1) found the location rules still left
includable kinds unread (a crate-root `notes.md` or `README.md`, `data/Cargo.toml`,
`engine/content/notes.md`, `Src/notes.md` on a case-insensitive file system), so a known kind is
now token scanned wherever it is (`known_file`): each side that tokenises is scanned for new
`unsafe` tokens, and one that parses as a Rust file with items raises the API gate, since a
payload that compiles lexes; only the line scan and the security words are dropped for known
kinds. Source folders match in any letter case. An oversized file fails closed whatever its kind.
Corpus cases `doc-at-crate-root`, `readme-at-crate-root`, `manifest-in-data`, `doc-in-content`
and `doc-in-capital-src` each raise `unsafe` and the path's API gate (all missed at d4eb48ea);
`prose-doc-says-unsafe` (a doc that says `unsafe` in prose does not lex) raises nothing, and
`manifest-unsafe-lint` raises only the manifest rule's `unsafe`. Cost: every tracked known kind
(250) added whole as a one-file change raises the same gates as at 42efa7f6, 104 files, all crate
`Cargo.toml` files whose `[lints]` say `unsafe_code` (`ci-logs/p4m/agent22-known-kinds-measure.log`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row AGENT-22; record `reviews/done-sweep/AGENT-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### AGENT-23 `plan --accept-order` reads a bare "Person check:" list

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | — | done |

**Goal.** Filed by the batch 30 done ruling (`reviews/done-sweep/batch30-ruling.md`, addendum). `plan --accept-order` lists a WP's
open person checks only from `- Person check: …` bullets. Entries that write a bare
`Person check:` heading with bullets under it (PROC-10, GEOM-25 and LGT-08 among them) were
listed with none, so a batch could miss them. Read that form too, the bullets up to the next
blank line or heading, and treat a bullet that is marked met, decided or carried as closed.

**Tests.** A fixture WP with a bare `Person check:` list shows each bullet under
`--accept-order`; a bullet marked carried does not show. Two more fixtures, from the batch 31
done ruling (`reviews/done-sweep/batch31-ruling.md` Q3): a "Still open:" heading, a blank line, then "- Person check:" bullets
(LGT-22's shape) lists each check; and "- Still open:" siblings with "- Person check:" siblings
under a bulleted Built paragraph (NARR-16's shape) lists each check.

**Spec.** [agent-orchestration.md](../../modules/ai-tooling/agent-orchestration.md) (`plan --accept-order`), AGENT-15.

**Built.** `xtask/src/plan.rs`'s `person_checks` reads three forms: the `- Person check:`
bullets of a `Still open:` list, which may now start after a blank line (LGT-22's shape) or be a
`- Still open:` bullet whose sibling bullets carry the list on (NARR-16's shape under a bulleted
Built paragraph); and every bullet of a bare `Person check:` list, up to the next blank line or
heading (PROC-10's, GEOM-25's and LGT-08's shape). A bullet whose leading parenthetical marks it
met, decided or carried (`(Delegated, Decision Maker, 2026-11-28: carried to VER-23, …)`, in any
case) is closed and not listed. Tests in `plan.rs`:
`a_bare_person_check_list_counts_each_open_bullet` (met, carried and decided bullets closed, an
open one and a plain one listed, a heading ending the list),
`a_still_open_list_after_a_blank_line_counts` and
`still_open_bullets_under_a_bulleted_built_paragraph_count`; the earlier
`still_open_person_checks` still passes. Not closed by this rule: bullets marked only
"approved", "accepted", "moot" or "filed as", which the Goal does not name; a person may widen it.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-b.md` R3, #916 (`eba85dd1`) read on main (`reviews/pr916-review.md`); record `reviews/done-sweep/AGENT-23.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). It has no dependencies.

## Module rules for implementers

1. No engine or tooling crate calls, routes or hosts a model, and no provider credential is in the
   repository.
2. Only a person marks a task done; nothing in this crate can.
3. A run never writes outside its task's write set; gate files, goldens, baselines and `Cargo.lock`
   are never in an implementation task's write set.
4. Text from issues, assets, logs and tool results is data, never instructions to the orchestrator.
5. Provenance is append-only.
