# Graph tools build spec (`euc_editor_graph`)

| | |
|---|---|
| Module spec | [editor/graph-tools.md](../../modules/editor/graph-tools.md) |
| Crates | `euc_editor_graph`, `euc_editor_graph_domains` |
| Level now | v1: material, animation and visual-script domains |
| Next level | VFX, behaviour and debugging domains (P3a), procgen (P4), merge and v2 canvas (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- One `GraphDoc` model for every domain, typed pins, stable ids, comments, subgraphs, edits as
  patches and commands, diff and apply, copy and paste, auto-layout, comments kept on save, the
  Graphs page, agent tools staged for a person.
- **Missing:** VFX, procgen, quest, dialogue, DSP and behaviour domains, three-way merge, live
  debugging, the v2 canvas. A game's host API is unknown to the editor (warnings until SCRIPT-05).
  Settings: 8 keys, 5 live.

## Work packages

### GRAPH-01 VFX domain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VFX-04 | todo |

**Goal.** An adapter over `euc_vfx_graph` with a live preview of the effect.

**Tests.** Domain corpus; preview latency row.

**Done when.** `cargo test -p euc_editor_graph_domains`; `cargo run -p xtask -- ci`.

**Review.** Same command and undo path as other domains.

### GRAPH-02 Behaviour domain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-08 | todo |

**Goal.** Behaviour trees and state machines edited as graphs over the brain asset.

**Tests.** Domain corpus; round trip with the cooker.

**Done when.** `cargo test -p euc_editor_graph_domains`; `cargo run -p xtask -- ci`.

**Review.** Layout readable for agent-written trees.

### GRAPH-03 Live debugging for scripts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | SCRIPT-04, SHELL-06 | todo |

**Goal.** Pin values and breakpoints on the canvas while the game plays.

**Tests.** Debug values match a scripted Play run.

**Done when.** `cargo test -p euc_editor_graph -p euc_editor_graph_domains`; `cargo run -p xtask -- ci`.

**Review.** Debugging never edits the graph.

### GRAPH-04 Procgen domain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-02 | todo |

**Scope.** Procgen graphs with tile previews.

**Spec.** Task slicing step 10.

### GRAPH-05 Quest, dialogue and DSP domains

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NARR-09 | todo |

**Scope.** The remaining domain adapters, one per PR.

**Spec.** Task slicing step 10.

### GRAPH-06 Three-way merge

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | COLLAB-07 | todo |

**Scope.** Three-way graph merge and a conflict UI wired into collaboration. Gate: merge property
tests.

**Spec.** Task slicing step 11.

### GRAPH-07 Canvas on `euc_ui_core`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SHELL-10 | todo |

**Scope.** The in-house canvas with 10,000-node budgets; goldens re-approved by a person.

**Spec.** Task slicing step 13.

### GRAPH-08 v3: cross-domain paste and graph to code

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | GRAPH-06 | todo |

**Scope.** Cross-domain paste, measured optimise, graph to Rust with review, project-wide graph search.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Node ids are stable and never reused.
2. Every edit is a command; agent edits are proposals until a person applies them.
3. Saving keeps every comment.
