# Collaboration build spec (`euc_collab`)

| | |
|---|---|
| Module spec | [editor/collaboration.md](../../modules/editor/collaboration.md) |
| Crates | `euc_collab`, `euc_collab_vcs`; `euc_collab_server` is specified, not built |
| Level now | v1: Git and LFS, changelists, hard locks, provenance |
| Next level | agent tools, review comments and shelving (M1), forge calls (P3a), cell locks (P4), live sessions (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `VcsProvider`, changelists, lock policy and records, provenance trailers, pre-submit checks,
  `GitBackend` over `git` and `git lfs`, the Changes page.
- **Missing:** shelving, forge calls (pull requests, merge queue), a Perforce-class backend, sparse
  checkout, review comments, the agent tools, a role-gated override for failed checks, whole-cell
  locks, live sessions. Settings: 14 keys, 4 live.

## Work packages

### COLLAB-01 Agent tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | todo |

**Goal.** `collab_status`, `collab_lock`, `collab_unlock`, `collab_changelists` and
`collab_check` tools.

**Tests.** Contract tests on a temp repository.

**Done when.** `cargo test -p euc_collab -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** No tool pushes; pushing stays a person's button.

### COLLAB-02 Review comments and check overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | todo |

**Goal.** Comments on changelists and files, and an override of a failed pre-submit check by a person
with the right role, recorded with a reason.

**Tests.** Comment round trip; override refused without the role.

**Done when.** `cargo test -p euc_collab -p euc_editor`; `cargo run -p xtask -- ci`.

**Review.** Overrides are audited in the journal.

### COLLAB-03 Shelving

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | todo |

**Goal.** Shelve and unshelve changelists on Git (stash refs per changelist).

**Tests.** Shelve and unshelve round trip with binary files.

**Done when.** `cargo test -p euc_collab_vcs`; `cargo run -p xtask -- ci`.

**Review.** Never loses work on conflict.

### COLLAB-04 Forge calls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | blocked: decision (adds a network use that AGENTS.md does not list for the studio) |

**Goal.** Open a pull request and read its status from the Changes page through a forge provider
trait, with GitHub first, when a person presses the button.

**Tests.** Provider contract tests against a fake forge.

**Done when.** `cargo test -p euc_collab -p euc_collab_vcs`; `cargo run -p xtask -- ci`.

**Review.** Credentials come from the person's own Git setup; nothing is stored by the studio. AGENTS.md and `docs/studio.md` list the new network use in the same PR, once a person agrees to it.

### COLLAB-05 Cell locks and sparse checkout

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | todo |

**Scope.** `collab.lock_whole_cells` and sparse checkout for large worlds.

**Spec.** Still to do.

### COLLAB-06 Live sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | COLLAB-05 | todo |

**Scope.** `euc_collab_server`: join, sequenced ops, presence, soft locks, late join, offline queue.
Gate: convergence property tests.

**Spec.** Task slicing step 6.

### COLLAB-07 Conflict resolvers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | COLLAB-06 | todo |

**Scope.** Resolvers for properties, actor files, graphs and text; author-scoped undo.

**Spec.** Task slicing step 7.

### COLLAB-08 Perforce-class backend

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | COLLAB-06 | blocked: decision (proprietary licence) |

**Scope.** A depot backend behind `VcsProvider` once a person approves its licence.

**Spec.** Task slicing step 8.

### COLLAB-09 v3: flagship team size

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | COLLAB-07 | todo |

**Scope.** Sessions and the depot at flagship team size.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Network calls happen only when a person presses Sync, Push, a lock or a forge button.
2. Agents' changes need their task's trailers and a person's approval.
3. Locks are respected by every save path.
