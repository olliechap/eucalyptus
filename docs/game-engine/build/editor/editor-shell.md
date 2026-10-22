# Editor shell build spec (`euc_editor`)

| | |
|---|---|
| Module spec | [editor/editor-shell.md](../../modules/editor/editor-shell.md) |
| Crates | `euc_editor` (the studio), `euc_editor_core` (toolkit-free shell); `euc_editor_macros` is specified, not built |
| Level now | v1 (P2) with shell v1 in `euc_editor_core` |
| Next level | Play controls, inspector hints and crash safety (M1), Play in the viewport (P3a), multi-client Play (P3b), v2 on `euc_ui_core` (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- The studio: sidebar pages, `Ctrl K`, the task board and review, goldens, World, Content, Changes,
  Agents, Engine, themes, New game, docking; `euc_editor_core` with commands, transactions, journal,
  selection, keymap, layouts, panels, plugins.
- **Missing:** `editor_inspect`, layout and panel-capture tools, `editor_problems`, journal replay
  after a crash, entity and asset edits as commands, floating windows, other keymaps, most of Play
  (in the viewport, pause and step through the kernel, eject and possess, keep changes, separate
  saves, listen and dedicated modes, replays, Play from a packaged studio), onboarding, high
  contrast, screen readers, the performance HUD. Settings: 21 keys, 10 live.
- [`docs/studio-proposal.md`](../../../studio-proposal.md) proposes a game-centric studio. Nothing
  in it is decided, so its steps are here as WPs blocked on that decision (SHELL-14 to SHELL-22).
  Its step 1 (schemas from Rust types) is REFL-02.

## Work packages

### SHELL-01 Pause, step, eject and possess in Play

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | KERN-07 | todo |

**Goal.** The Play toolbar pauses, steps one tick, ejects to a free camera and possesses again, through
the kernel's `TickGate` in the game's window.

**Tests.** UI test with a scripted game: pause holds the tick count, step advances by one.

**Done when.** `cargo test -p euc_editor -p euc_editor_core`; `cargo run -p xtask -- ci`.

**Review.** Games that do not honour pause show the button disabled with a reason.

### SHELL-02 Remaining editor tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | todo |

**Goal.** `editor_inspect`, `editor_layout_get`, `editor_layout_set`, `editor_panel_capture` (a
headless page capture to PNG, which also makes layout goldens possible) and `editor_problems`.

**Tests.** Contract tests; a panel capture golden.

**Done when.** `cargo test -p euc_editor -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Agent parity: each tool maps to a command a person can run.

### SHELL-03 Inspector from reflection hints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | REFL-03 | todo |

**Goal.** The inspector builds widgets from `TypeInfo` and `EditorHint` (ranges, steps, units,
tooltips, hidden, read-only) instead of hand-written cases.

**Tests.** Inspector golden per primitive type and hint.

**Done when.** `cargo test -p euc_editor`; `cargo run -p xtask -- ci`.

**Review.** Multi-edit still works.

### SHELL-04 Journal replay after a crash

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | todo |

**Goal.** After a crash the studio offers to replay the journal of unsaved steps, and a panel that
panics is isolated instead of taking the window down.

**Tests.** Crash-recovery test (kill mid-edit, reopen, replay equals the state before the crash).

**Done when.** `cargo test -p euc_editor -p euc_editor_core`; `cargo run -p xtask -- ci`.

**Review.** Replay never applies another person's steps.

### SHELL-06 Play in the studio viewport

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | SHELL-01 | todo |

**Goal.** Play draws in the studio's viewport (frames from the game process, input sent back), so
`editor.pie.windowed` goes live, with keep-changes at Stop and Play saves kept apart from the
player's.

**Read first.** Module spec PIE section; the kernel PIE protocol.

**Tests.** W3 UI test; a protocol test that frames and input round trip.

**Done when.** `cargo test -p euc_editor -p euc_editor_core -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** The game runs in its own process; a game crash does not take the studio down.

### SHELL-07 Entity and asset edits as commands

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | SHELL-03 | todo |

**Goal.** Edits to entities and asset data go through commands and transactions, so they undo and
agents make them the same way.

**Tests.** Undo and redo property test against a snapshot model.

**Done when.** `cargo test -p euc_editor -p euc_editor_core`; `cargo run -p xtask -- ci`.

**Review.** One transaction per user gesture.

### SHELL-08 Performance HUD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | DIAG-06 | todo |

**Goal.** The studio shows diagnostics' overlay pages for the running game.

**Tests.** Model test with fake metrics.

**Done when.** `cargo test -p euc_editor`; `cargo run -p xtask -- ci`.

**Review.** Read-only.

### SHELL-05 Multi-client Play

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | SHELL-06, KERN-10, REPL-03 | todo |

**Goal.** Play starts a listen server with N clients or a dedicated server with N clients, each with
its own network conditions, and sets session settings (`net.allow_insecure` for dev tokens).

**Tests.** UI test: 1 server and 2 clients start, connect and stop cleanly; conditions apply per
client.

**Done when.** `cargo test -p euc_editor -p euc_editor_core`; `cargo run -p xtask -- ci`.

**Review.** Insecure tokens only in `tools` builds.

### SHELL-09 Net debug overlays

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | SHELL-05, REPL-11, NETC-08 | todo |

**Goal.** Per-client panels for RTT, loss, bandwidth by component, mispredictions and hit traces.

**Tests.** Panel models from fake stats.

**Done when.** `cargo test -p euc_editor`; `cargo run -p xtask -- ci`.

**Review.** Read-only.

### SHELL-10 Retained UI migration

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | UI-03 | todo |

**Scope.** Panels move from the `egui` adapter to `euc_ui_core`, one per PR, with goldens re-approved
by a person.

**Spec.** Task slicing step 14.

### SHELL-11 Localisation, keymaps and accessibility

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SHELL-10 | todo |

**Scope.** Studio localisation, keymap presets, high contrast, screen readers, onboarding tutorials.

**Spec.** Task slicing steps 10 and 11.

### SHELL-12 Replays in Play

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | REPL-09 | todo |

**Scope.** Open a replay log in Play with seek.

**Spec.** Module spec PIE section.

### SHELL-13 v3: review at scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | SHELL-11 | todo |

**Scope.** Agent runs summarised by intent, risk-ranked changes, `editor.drive`, remote sessions.

**Spec.** Evolution path v3.

### SHELL-14 Data tables (studio proposal step 2)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | REFL-02 | blocked: decision (studio proposal not decided) |

**Scope.** A Data page, `euc_editor_data`, `data_*` tools, a new data-tables module spec.

**Spec.** [Studio proposal](../../../studio-proposal.md) step 2.

### SHELL-15 Game hub (studio proposal step 3)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | SHELL-14 | blocked: decision (studio proposal not decided) |

**Scope.** A game hub page with features and data sources.

**Spec.** Studio proposal step 3.

### SHELL-16 2D map editor (studio proposal step 4)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | TILE-01, SHELL-14 | blocked: decision (studio proposal not decided) |

**Scope.** A `TileLevel` document and 2D view in World, through the pixel canvas.

**Spec.** Studio proposal step 4.

### SHELL-17 Script, dialogue and flags (studio proposal step 5)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | NARR-01, SHELL-14 | blocked: decision (studio proposal not decided) |

**Scope.** A `ScriptRunner` in narrative, a Script page, flags with set-by and read-by.

**Spec.** Studio proposal step 5.

### SHELL-18 Live tweaking and save states (studio proposal step 6)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | SHELL-06 | blocked: decision (studio proposal not decided) |

**Scope.** The game-state tree, tweak panel, live reload and save states on top of SHELL-06.

**Spec.** Studio proposal step 6.

### SHELL-19 Regroup pages (studio proposal step 7)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | SHELL-15 | blocked: decision (studio proposal not decided) |

**Scope.** GAME, RUN and SHIP groups; merged pages.

**Spec.** Studio proposal step 7.

### SHELL-20 Quest flow graph (studio proposal step 8)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | SHELL-17 | blocked: decision (studio proposal not decided) |

**Scope.** A quest graph domain over scripts and flags, with a reachability gate.

**Spec.** Studio proposal step 8.

### SHELL-21 Music tracker (studio proposal step 9)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | AUD-03 | blocked: decision (studio proposal not decided) |

**Scope.** A tracker page over the chip synth's song format, playback through the studio's audio.

**Spec.** Studio proposal step 9.

### SHELL-22 Provenance and used-by (studio proposal step 10)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ADB-02, SHELL-14 | blocked: decision (studio proposal not decided) |

**Scope.** Provenance and a reference index shown on Content and Changes.

**Spec.** Studio proposal step 10.

## Module rules for implementers

1. The studio calls no model; agents work through tools and tasks.
2. Every action an agent can take is a command a person can take, and the reverse.
3. Approvals are a named person's, gated by roles and protected areas.
4. Network use only for Git Sync, Push and LFS locks, when a person presses them.
