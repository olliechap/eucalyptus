# Editor shell (`euc_editor`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | editor |
| Layer | L6 Tooling |
| Crate(s) | `euc_editor` (the studio: shell, pages, panels framework, transactions, PIE; also the `euc_editor` binary), `euc_editor_macros` (panel/command derives), `euc_editor_core` (toolkit-free commands, transactions, selection, layouts and panel registry) |
| Depends on | All L0–L5 modules as needed; peers [engine-mcp](../ai-tooling/engine-mcp.md), [agent-orchestration](../ai-tooling/agent-orchestration.md) and [verification](../ai-tooling/verification.md) (the golden store); UI core crate `euc_ui_core` from [ui-runtime](../gameplay/ui-runtime.md) (v2) |
| Used by | [world-editor](world-editor.md), [graph-tools](graph-tools.md), [collaboration](collaboration.md), every module that contributes editor panels. The `editor.*` surface registers with [engine-mcp](../ai-tooling/engine-mcp.md) through `AgentSurface`, so there is no edge back |
| Phase first needed | P1 (stub: launcher, output log, inspector, cvar panel, standalone PIE, agent Run and Launch), v1 by P2, v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** The studio (`euc_editor`) is one window: a sidebar with the project, the game switcher and the pages in three groups (Home, Tasks, Review, Changes, Agents, Engine; World, Story, Content, Graphs; Reports, Goldens, Builds, Live), the open tasks and the agents seen, which collapses to an icon rail (`Ctrl B`); a page header with the page's actions; and a detail panel for the selection that `Esc` closes. The detail split is a Resizable group (the page, a resize handle, and the detail): it stays closed until the page has one detail, and closing it gives the width back. `Ctrl K` searches actions, pages, tasks, assets, modules and changed files. Home files tasks on the board in `.eucalyptus/tasks/`, and Tasks is the board, where a person approves work in review or sends it back; a task's evidence lists the generated and third-party files approving it approves, and its golden proposals. Goldens shows each golden proposal beside the approved golden with the FLIP heatmap and its key (test, variant, platform, GPU class, config), under its task: a person approves the task, then its goldens, one at a time or all together, or rejects one with a reason. Approving writes the golden and its record through verification's store, and only a named person, after the task is done, may. World previews a glTF mesh with an orbit camera, ground grid and axis gizmo through the CPU preview renderer. Content lists assets with thumbnails. Changes shows `git` status and diffs. Agents shows harness setup, every audited tool call, and a playground that runs registry tools as `studio`. Engine maps every module spec by layer. Dark and light themes, the interface size and the person's name persist in `studio.json` in the user's settings folder; approvals are gated by the roles in `agents/people.ron` and the protected areas in `agents/protected-areas.ron`. Actions that are not built yet are disabled, with a tooltip that says what they wait on. New game (`pages/new_game.rs`, from the game switcher, Home and `Ctrl K`) asks a few questions one step at a time, greys out answers from a later phase, shows the modules, setting values, preset, files and starter tasks it will make, then makes the game through `euc_engine_mcp::create_game` and switches to it. A new game's `src/main.rs` opens its window through `euc_client` and takes Play's flags. The studio does not call a model. Design: [gui/README.md](../../gui/README.md).

**Done (shell v1).** `euc_editor_core` holds the toolkit-free shell: `EditorCommand`, `CommandDispatcher` (register, invoke, invoke by id with JSON arguments, search for the palette, permission and author checks), `TransactionManager` (a stack per document, author-scoped undo, merge keys within `editor.tx_merge_window_ms`, groups, staged agent work, history with author and time, an undo memory of `editor.undo_budget_mb`), `TxOp` patches from `euc_reflect::patch`, a journal of every step in `.eucalyptus/journal/`, `Selection` with a generation, the keymap for `editor.keymap`, `Layout`, and `Panel`, `PanelDesc`, `EditorPlugin` and `EditorRegistry`. The studio routes Settings page, inspector and cvar edits through `settings.set`, `settings.reset` and `inspector.set`, so `Ctrl Z`, `Ctrl Shift Z` and `Ctrl Y` undo and redo them in the focused document. World is docked with `egui_dock`: viewport, outliner, inspector, content, output log, cvars and edit history, which a person drags, splits, tabs and closes. The layout is saved per person in `studio.json` and the Panels menu has Reset layout. The inspector draws numbers with ranges and units, toggles, text, choices, vectors, colours, nested structs and lists from a schema, edits several settings of one kind at once, showing a dash where their values differ, and refuses a value outside the rules with the reason. It shows a setting, an asset's facts and a mesh's measures. The output log reads the `euc_diagnostics` capture ring with level filters and search. The `editor_*` tools are registered on an `EditorSurface` and covered by contract tests.

**Done (Play v1).** Play runs the project's game as its own program (EDSHELL-D12). `euc_editor_core::pie` holds the session: `Pie` builds the game's binary with `cargo build --offline` in the background, starts it with the `--pie` flags of `euc_kernel::pie`, and talks to it over the child's stdin and stdout, so nothing opens a port. A session goes building, starting, running or paused, stopping, then stopped or failed, and every failure is a sentence a person can act on: the first compiler error, a game that exits or stays silent for 30 s before it says hello, a crash with its last lines, a protocol from another engine version. The commands `pie.start`, `pie.pause`, `pie.resume`, `pie.step`, `pie.stop` and `pie.status` drive it, so the Play button, `Ctrl K`, the shortcuts (`Alt P`, `Shift F5`, `F10`) and agents (`editor_cmd_pie_*` on the `EditorSurface`) share one path, and none is an undo step. World's header has Play and its menu: Standalone, Simulate, where Play starts, and the server modes (P3) and replays (P6) greyed out. While a game runs, the header shows its state and tick, pause, step and Stop. Play saves the open level first. It passes the level to the game when the level is in the game's folder, and the editor camera when `editor.pie.start_at` asks for it; the game's hello says what it honours. The game's lines go to the output log under `pie`, its build's under `pie.build`. Stop asks the game to exit and ends it after 5 s. The level is as it was, because the game never gets the editor's documents. Sky Pool Drop takes the flags. Standalone opens its window, which takes Stop but not pause or step yet. Simulate runs it with no window while the traversal bot plays, with pause, step and Stop, and each status carries its round, phase and scores. `editor.pie.default_mode` (standalone and simulate), `editor.pie.start_at` and `editor.pie.build_profile` are live.

**Done (Play for 2D games and external data).** A game says what Play needs beyond its flags in the `play` block of its `game.ron` (`euc_knowledge::new_game::play::PlaySpec`): arguments and environment variables for everyone (with `{project}` and `{game}` placeholders), the ways to play it takes (`modes`, with `modes_note` saying why one is left out), and `inputs`, values each person gives for their own machine, such as a data pack kept outside the repository, passed as an argument, an environment variable or both, and checked (a folder must exist and hold its `expect` file). The values and the person's own extra arguments are kept per machine in `.eucalyptus/studio-project.json`, not in `game.ron` or a setting, because they are paths on that machine and differ per game. `PieTarget::launch` (`PieLaunch`) carries them: Play appends the arguments, starts the game with the environment, refuses a way to play the game does not take (and plays its first way, with a note, when that way is only the person's default), and is blocked with the reason while a required input is missing or wrong. Play's menu has Launch options, a window with each input, its check, the extra arguments and the command Play will run; the Play button opens it while an input needs setting. Play also sits beside the project name in the sidebar, so a game plays from any page. The target takes the game's name and cargo package from `game.ron`. Pokered declares Standalone only and an optional data pack folder (`--data`). `xtask check-settings` reports a `play` block naming an unknown way to play or an input that reaches the game by neither argument nor environment.

**Done (serving agents).** The running studio serves its `editor_*` tools to agents ([Serving agents from the studio](#serving-agents-from-the-studio)). With `editor.agent.serve` on (Agents > Let agents drive this studio), `euc_editor::serve` keeps `euc_engine_mcp`'s `StudioHost` running, publishes `EditorTools` for every registered command, and runs agents' calls on its frame within `mcp.sync_budget_us`, through the same dispatcher, transactions and store as the person's edits; each run's changes are one staged group, which the person accepts or rejects in History. The Agents page shows the switch, whether it is serving, the agents connected, their recent calls with outcome and time, and Stop serving, and files placement, dressing and lighting tasks for agent-orchestration's content agents with the open level and selection. `world_editor.find` returns components on request, so agents read and set lights. Play's `pie.*` commands are served too (`editor_cmd_pie_start` and the rest), and what a command asks of its host, such as `pie.start` saving the open level, happens for an agent's call as for the person's. Scripted harness tests drive a placement suggestion, and a Simulate session from start to stop, end to end through the served studio.

**Still to do.** `editor_inspect`, `editor_layout_get` and `editor_layout_set`, `editor_panel_capture`, `editor_problems`, journal replay after a crash, edits to entities and asset data as commands, other workspaces and floating windows, the other keymap presets, the rest of PIE (Play drawn in the studio's viewport, which `editor.pie.windowed` waits on; pause and step in Sky Pool Drop's window, whose client loop needs the kernel's `TickGate`; a camera start in Sky Pool Drop; eject and possess; keep changes at Stop; Play saves kept apart from the player's in Standalone; the listen and dedicated server modes with network conditions in P3; replays in P6; Play from a packaged studio with no cargo), onboarding tutorials and contextual help, high contrast and screen-reader support, and the performance HUD.

## Purpose and scope

The editor shell is the application that people open to make games with Eucalyptus. It owns the
window, the docking layout, the panel framework, the command system, undo/redo, selection, the
reflection-driven inspector, the content browser, play-in-editor (PIE) and the task board where
people file work for agents and review it. The studio runs no model: Run and Launch open the
person's own harness in a terminal, and the studio files tasks for it (README D13). Every other editor module (world editing, graphs, collaboration) and every runtime
module that wants an editor panel plugs into this shell; none of them builds its own window,
undo stack or settings screen.

The shell has two audiences with equal weight:

- **Humans**, many of whom are not programmers (README principle 11). A designer must be able to
  create a project from a template, place content, tune values, play, and ship a build without
  opening a terminal or a Rust file.
- **Agents**. Everything a human can do through the GUI is an `EditorCommand` that agents can
  invoke through [`euc_engine_mcp`](../ai-tooling/engine-mcp.md), and every change an agent makes
  shows up in the same undo history, diff review and presence UI as a human's change.

**In scope**

- Editor application lifecycle: project launcher, templates, open/close project, crash recovery, auto-save.
- Window and docking: multi-window, dockable tabs, saved layouts, role-based workspaces.
- Panel framework (`Panel` trait), menus, toolbars, status bar, notifications, modal dialogs.
- Command system (`EditorCommand`), keymaps, command palette with fuzzy search.
- Transactions and undo/redo built on `euc_reflect` `Patch`es, including grouping, merging and agent-authored transactions.
- Selection model shared by all panels.
- Property inspector auto-generated from `euc_reflect` metadata (`InspectorWidget` trait for custom widgets).
- Content browser over [asset-database](../assets/asset-database.md): folders, collections, search, thumbnails, drag-and-drop, import.
- Output log, notifications, problem list (validation errors with "fix" actions).
- Settings: editor preferences, project settings, cvar browser.
- PIE orchestration (`PieSession`): client/server worlds, multi-client local testing with simulated latency, simulate-in-editor, eject/possess.
- Agent work and review: file tasks with context, open the person's harness on a task (Run, Launch), follow its progress on the task, review its diff, mark it done or send it back, provenance display. The harness runs the model and holds the conversation.
- Onboarding: guided tutorials, contextual help, empty-state guidance, sample projects.
- Theming, high-DPI, accessibility (screen reader, keyboard-only use, colour-blind safe palettes, text scaling).
- Editor-side profiling HUD (editor's own frame cost, panel costs).

**Out of scope (owned elsewhere)**

- 3D viewports, gizmos, outliner, terrain and placement tools: [world-editor](world-editor.md).
- Node-graph editing UI: [graph-tools](graph-tools.md).
- Multi-user sessions, presence, locking, version control: [collaboration](collaboration.md) (the shell provides the hooks and UI slots).
- The task store, plans and harness launch: [agent-orchestration](../ai-tooling/agent-orchestration.md); model calls: the person's harness (README D13). The shell hosts the board and task review.
- The machine interface itself: [engine-mcp](../ai-tooling/engine-mcp.md); the shell registers editor commands with it.
- In-game UI widgets and HUD: [ui-runtime](../gameplay/ui-runtime.md) (shares `euc_ui_core` with the editor in v2).
- Asset importing and cooking logic: [asset-pipeline](../assets/asset-pipeline.md); the shell triggers it and shows progress.
- Packaging a shippable build: [packaging-deployment](../build-ops/packaging-deployment.md); the shell hosts the "Build and publish" dialog.

## What to build

1. **Editor application (`EditorApp`)**: boots the engine with feature `editor`, creates the `EditorWorld`, loads plugins, restores the last layout, and runs the editor frame loop on `euc_kernel` (`FrameLoop` with an editor phase set).
2. **Project launcher**: start screen listing recent projects, templates (2D arcade, third-person, arena shooter, open-world, empty), sample projects per roadmap phase, and "Describe your game" (files a task for the person's harness).
3. **Project model**: `project.meridian` manifest (name, engine version, enabled plugins, target platforms, content roots), project settings stored as reflected assets, version-upgrade wizard with migration preview.
4. **Docking and windows**: dockable tabs, splits, floating windows across monitors, maximise-panel, tab overflow, per-workspace layouts saved to `layouts/*.ron`; "reset layout" always available.
5. **Workspaces**: role presets that change layout, toolbar and default tools: *Level design*, *Art and lighting*, *Animation*, *Gameplay and scripting*, *Audio*, *Networking and playtest*, *Performance*. Users can clone and edit presets.
6. **Panel framework (`Panel` trait)**: registration from any crate via `EditorPlugin`, lifecycle hooks, state persistence, per-panel frame-time accounting, lazy creation, and "panel failed" fallback that shows the error instead of crashing the editor.
7. **Command system (`EditorCommand`)**: every user action is a named, reflected command with arguments, enablement condition, undo behaviour, keybinding and help text. Menus, toolbars, palette, keymaps, macros and agents all invoke commands; nothing performs edits directly from widget code.
8. **Command palette**: `Ctrl K`/`Cmd K`, the studio's one search; fuzzy search over commands, assets, entities, settings and docs; a request nothing matches ("make the sun set later") can be filed as a task for the person's harness.
9. **Keymaps**: default, plus importable presets (Unreal-like, Unity-like, Blender-like); conflict detection; per-context bindings (viewport vs graph vs text).
10. **Transaction system (`Transaction`)**: groups `euc_reflect` `Patch`es plus structural ops (spawn/despawn/asset create/delete) into one undoable unit; merge rules for continuous drags; per-document and global undo stacks; persistent history across restarts.
11. **Selection model (`Selection`)**: typed, multi-kind selection (entities, assets, graph nodes, keyframes, terrain regions) with primary item, change events, and selection sets; synchronised across panels and to collaborators.
12. **Property inspector**: auto-generated from `TypeInfo`/`FieldAttr` (ranges, units, enums, colour, curves, asset refs, entity refs), multi-object editing with mixed-value display, search/filter fields, favourites, reset-to-default, "show diff from prefab", inline validation, and per-field "why is this value this?" provenance.
13. **Custom inspector widgets (`InspectorWidget` trait)**: modules override presentation for their types (curve editor, gradient, colour grading wheel, physics material preview) without forking the generator.
14. **Content browser**: folder tree, collections and smart filters, text search (asset-database), thumbnails rendered in preview worlds, drag-and-drop into viewports/inspector, import by drag from the OS, reference viewer, "where is this used?", bulk rename/move with redirect creation, provenance badges (human/AI, licence).
15. **Import flow UI**: import dialog with presets per asset type, progress and cook status per asset, errors with suggested fixes; hot-reload indicator when source files change.
16. **Output log and problems panel**: filterable structured log from `tracing`; a problems list aggregating validation rules, build errors, missing references and budget violations, each with "go to" and, where available, a one-click fix command.
17. **Notifications**: non-modal toasts with progress, cancel and "show details"; a notification centre history; no modal dialogs for long operations.
18. **Settings and cvar browser**: editor preferences, project settings, per-platform overrides, and a searchable cvar browser (all `#[cvar]`s) with live editing in PIE and "save as project default".
19. **PIE orchestration (`PieSession`)**: play in the active viewport or new windows; modes: standalone, listen server + N clients, dedicated server + N clients; per-client simulated latency/loss via `NetConditioner`; eject (free camera) and possess; pause/step tick; "keep changes made during play" per property.
20. **Simulate-in-editor**: run simulation schedules on a copy of the `EditorWorld` without a player, for physics/AI/population tuning.
21. **Agent work and review**: file a task with context attached (selection, asset, panel, log lines), show the agent's plan, live progress, resulting changes as a reviewable diff (property diffs, viewport before/after, graph diffs, code diffs), accept/reject per change, and provenance. Run and Launch open the person's harness in a terminal on the task (AGT-D12); the conversation with the model stays in the harness, which the studio can start but never replaces.
22. **Diff review UI**: shared component that renders a `Transaction` or `Changelist` as a reviewable diff, used by task review and [collaboration](collaboration.md).
23. **Onboarding and help**: first-run tour per workspace, interactive tutorials as data (steps bound to commands and UI anchors), empty-state guidance in every panel, contextual help (`F1`) linking to docs, "show me" (the tutorial runs the step's command while highlighting UI).
24. **Theming and accessibility**: light/dark/high-contrast themes, colour-blind-safe palettes for state colours, UI scale 75–200%, full keyboard navigation, screen-reader tree via AccessKit-class bridge, reduced-motion option.
25. **Crash safety**: auto-save every 2 minutes and on PIE start; transaction journal for crash recovery; panel isolation so a faulty panel is disabled rather than taking down the editor.
26. **Editor performance HUD**: editor frame time, per-panel cost, PIE world costs, memory, and a "why is the editor slow?" report.
27. **Editor plugin API (`EditorPlugin`)**: lets runtime modules and games register panels, commands, inspector widgets, asset actions, menus, tutorials and workspaces.
28. **Agent surface**: `editor.*` commands to run any `EditorCommand`, read layout/selection, manage PIE and capture panel screenshots (see Agent surface).

## How it works

### Default layout

The studio shell is specified in [the GUI design](../../gui/README.md): a sidebar of pages, the
page in the middle, and a detail panel on the right for the selection. Tools that later modules
add open as pages (a graph page) or inside one (World's tool options and viewport). The
inspector is always the detail panel.

```text
+---------------+-----------------------------------------------+------------------+
| [leaf] game   | World          [Select][Move][Rotate]  [Play] | Inspector        |
| + New task    +--------+--------------------------------------+  Stall_09        |
| ⌕ Search      | Tools  |                                      |  Transform       |
| Home          | Place  |   Viewport                           |  Mesh            |
| Tasks       3 | Paint  |   staged agent edits highlighted     |                  |
| World         |        |                                      |                  |
| Content       |        |                                      |                  |
| Changes    12 |        |                                      |                  |
| ● Claude Code |        |                                      |                  |
+---------------+--------+--------------------------------------+------------------+
```

Layout rules that make it usable:

- **The sidebar is navigation**: the pages with live badges, and the open tasks. It collapses to
  an icon rail so the page can take the width.
- **One job per page**, and the page header says where its data comes from.
- **The inspector follows selection** everywhere and lives in the detail panel.
- **One search for everything** (`Ctrl K`): actions, pages, tasks, assets, modules and changed
  files now; entities, settings and docs as they arrive.
- **Review is a state, not a dialog.** Agent work waits In review on the board, with its diff on
  Changes, until a person approves it.
- **Background work shows where it lives** (the board, the activity list, the sidebar footer),
  so nothing long-running needs a modal.
- **Empty states teach**: an empty view says what will fill it and how.
- **Not built yet means disabled, not hidden**, with a tooltip that says what it waits on.

### Process and data architecture

```mermaid
flowchart LR
    subgraph EditorProcess[euc_editor process]
        UI[Shell UI<br/>docking, panels, palette] --> CMD[Command dispatcher]
        AIP[Task board and review] --> CMD
        MCP[euc_engine_mcp<br/>editor.* tools] --> CMD
        CMD --> TX[Transaction manager<br/>undo/redo, journal]
        TX --> EW[(EditorWorld<br/>euc_ecs)]
        TX --> ADB[(Asset database)]
        TX --> COL[euc_collab<br/>operation stream]
        EW --> EXT[Extract] --> RND[euc_renderer<br/>viewports, thumbnails]
        PIE[PieSession] --> SW[(ServerWorld)]
        PIE --> CW[(ClientWorld x N)]
        EW -->|snapshot| PIE
    end
    AGT[euc_agents<br/>task board, harness launch] <--> AIP
    AGT <--> MCP
    COL <--> REMOTE[Other editors and agents]
```

- **One dispatcher**: UI widgets, the palette, keymaps, macros and agents (through `editor.drive`)
  all produce `EditorCommand`s. The dispatcher checks enablement and permissions, opens a
  `Transaction`, runs the command, commits, and broadcasts.
- **The `EditorWorld`** (a `euc_ecs` `World` with `WorldKind::Editor`) holds the open level's
  entities, editor-only components (selection highlight, gizmo state, lock icons) and resources.
  Panels read it through queries; they never mutate it outside a command.
- **Assets** are edited through the asset database and reflected asset objects; saving writes
  source files (one file per actor/asset, see [world-editor](world-editor.md)).
- **Collaboration** receives every committed transaction as an operation stream; remote
  operations come back in as transactions flagged `remote`, so undo, inspector refresh and
  selection repair work the same way for local and remote edits.

### Command and transaction flow

```mermaid
sequenceDiagram
    participant W as Widget / palette / agent
    participant D as Dispatcher
    participant T as TransactionManager
    participant R as euc_reflect
    participant E as EditorWorld / assets
    participant C as euc_collab
    W->>D: invoke("transform.set", args)
    D->>D: can_execute? permission?
    D->>T: begin("Move Streetlight_042", author)
    T->>E: apply edit
    E->>R: diff(before, after) -> Patch
    R-->>T: Patch (+ inverse Patch)
    D->>T: commit()
    T->>T: merge with previous if same key within 500 ms
    T->>C: publish Operation(s)
    T-->>W: Committed(tx_id, change_tick)
```

- **Patches, not snapshots.** Each edit records a forward `Patch` and its inverse, computed by
  `euc_reflect` diffing only the touched fields. Undo applies the inverse; redo the forward patch.
  Memory cost is proportional to what changed, not to the size of the world.
- **Structural ops** (spawn, despawn, reparent, asset create/delete/rename) are recorded as
  explicit operations with their inverse (despawn stores a reflected snapshot of the entity
  subtree so undo restores identical IDs via the `EditorWorld`'s reserved entity mapping).
- **Merging**: continuous interactions (gizmo drag, slider scrub, terrain brush stroke) carry a
  merge key; commits with the same key within 500 ms of the last commit merge into one undo step.
- **Scopes**: each document (level, material graph, animation graph) has its own undo stack;
  `Ctrl+Z` acts on the focused document. A global history view lists all transactions across
  documents with author (human or agent), time and description.
- **Journal**: committed transactions append to `.meridian/journal/<session>.mtj`; after a crash,
  the editor offers to replay the journal on top of the last saved state.
- **Agent transactions** are tagged with `ParticipantKind::Agent` and the agent run ID. A whole
  agent run can be undone as one group ("Undo everything lighting-1 did"), or reviewed and
  accepted per transaction.

### Inspector generation

The inspector walks the selected objects' `TypeInfo` from the `TypeRegistry` and builds a widget
tree from field types and `FieldAttr`s:

| Field type / attribute | Default widget |
|---|---|
| `f32`/`f64` with `range` | Slider + numeric field, unit suffix from `unit` (`m`, `s`, `kg`, `rad` shown as degrees) |
| integer, `bool`, `String` | Numeric field, checkbox, text field (multi-line if `multiline`) |
| `enum` | Dropdown; data-carrying variants show nested fields under the dropdown |
| `Vec3`, `Quat`, `WorldPos` | Three fields with drag-scrub labels; quaternions edited as Euler degrees with gimbal-safe conversion |
| `AssetRef<T>` | Asset picker with thumbnail, filtered to `T`, drag-drop target, "open" and "find in browser" |
| `Entity` / relations | Entity picker with eyedropper in the viewport |
| Colour (`#[reflect(color)]`) | Swatch + picker (sRGB/linear aware, HDR intensity) |
| Curves, gradients | Inline mini-editor, expandable to full curve editor |
| `#[reflect(hidden)]`, `#[reflect(advanced)]` | Hidden / shown only when "Advanced" is toggled |

- **Multi-edit**: fields with differing values across the selection show `—`; editing writes the
  same value to all, in one transaction.
- **Prefab overrides**: fields that differ from the prefab/level instance are bold with a
  "revert to prefab" action; [world-editor](world-editor.md) supplies the prefab base values.
- **Generation is cached per `TypeInfo` hash** and rebuilt on hot reload, so selecting a new entity
  of a known archetype costs only value binding.
- **Virtualised**: only visible rows are built; components with 10k-element arrays page in.
- **Validation**: `ValidationRule`s from the asset database and range attributes show inline
  errors before commit; invalid values are rejected with a reason, never silently clamped.

### PIE orchestration

```mermaid
flowchart TB
    A[Play pressed] --> B[Auto-save journal + snapshot EditorWorld]
    B --> C{Mode}
    C -->|Standalone| D[ClientWorld from snapshot]
    C -->|Listen + N| E[ServerWorld + N ClientWorlds<br/>loopback transport]
    C -->|Dedicated + N| F[Headless server world + N clients<br/>NetConditioner per client]
    D --> G[Run frame loop; viewports bound to client views]
    E --> G
    F --> G
    G --> H[Stop]
    H --> I[Diff PIE world vs start snapshot<br/>offer 'keep changes' per property]
    I --> J[Destroy PIE worlds; restore editor focus]
```

- PIE worlds are created from a `WorldSnapshot` of the `EditorWorld` (fast binary path), not by
  re-loading files, so "press Play" costs one snapshot + restore of loaded cells.
- Client and server worlds communicate only through the loopback transport (ECS-D8), so PIE
  exercises real replication, prediction and lag compensation.
- Each PIE client has its own viewport tab or window, its own input focus and its own
  `NetConditioner` profile (presets: LAN, 50 ms, 120 ms with 1% loss, "bad Wi-Fi").
- **Eject/possess** (`F8`): detach the camera to inspect the running world, select entities, and
  edit values live; edits during PIE are marked as "PIE-only" in the inspector (orange tint).
- **Keep changes**: at stop, a diff panel lists changed properties on persistent entities; the
  user ticks which ones to copy back into the `EditorWorld` as one transaction.
- **Pause and step**: pause stops `Tick` schedules; step runs exactly one tick across all PIE
  worlds; used heavily for netcode debugging together with the network inspector panel.

#### Play v1: the game as its own program (EDSHELL-D12)

The diagram above is the in-process design (EDSHELL-D4). Play v1 runs the game as a child
process instead, for four reasons:

- The studio is one program for every project, and each game is its own crate with its own
  binary. Rust has no stable ABI, so loading a game library into the studio would need `unsafe`
  code, which the studio forbids, and a rebuild of both for every engine change.
- winit allows one event loop per process. A game that opens its own window cannot run inside the
  studio's process.
- A game that panics or hangs takes down only itself. The studio reports why it ended.
- The game runs exactly as a player runs it: its own `main`, its own settings and assets. Play
  tests the real game, not a studio-hosted copy of it.

```mermaid
flowchart TB
    A[Play pressed] --> B[pie.start saves the open level]
    B --> C["cargo build --offline -p game --bins<br/>on a thread, lines to the output log"]
    C -->|error| X[Failed, with the first compiler error]
    C --> D["Start the game's binary with --pie flags<br/>stdin and stdout piped"]
    D --> E[Game writes its hello, what it honours]
    E --> F[Running or Paused, status lines with its tick<br/>pause, resume, step N on stdin]
    F --> G[Stop: stop on stdin, ended after 5 s]
    G --> H[Stopped, the studio takes focus back]
```

Nothing opens a port. The protocol is `euc_kernel::pie`, version 1:

| Direction | What | Form |
|---|---|---|
| Studio to game, at start | Flags | `--pie`, `--pie-mode standalone\|simulate`, `--pie-start player_start\|camera`, `--pie-camera x,y,z,yaw_deg,pitch_deg`, `--pie-level <folder relative to the project>`, `--pie-paused`; the game's own flags follow |
| Game to studio | Hello, once | A stdout line `@pie {"pie":"hello","protocol":1,"game","window","pause","step","start","level","tick_hz","note"}`: what it honours, where it started, and a note for the person |
| Game to studio | Status | `@pie {"pie":"status","tick","paused","detail"}` on a change, after a step, on request, and a few times a second; `detail` is the game's own facts as JSON |
| Game to studio | Bye | `@pie {"pie":"bye","code","reason"}` before it exits |
| Studio to game | Commands | stdin lines `pause`, `resume`, `step N`, `status`, `stop`; the end of stdin means stop |
| Game to studio | Log | Every other stdout and stderr line, into the output log under `pie` |

- **What a game honours.** The game says in its hello whether it takes pause and step, and
  whether it started from the camera. The studio greys out what it does not take and says why.
  Pause and step are not optimistic: the header and `pie.status` follow the game's own status,
  so the tick shown is the game's. `TickGate` in `euc_kernel::pie` lets a fixed-tick loop pause,
  resume and run single steps.
- **Modes in v1.** Standalone opens the game's window as a player sees it. Simulate runs the game
  with no window and no player; the game decides what simulates (Sky Pool Drop's traversal bot
  plays), and keeps its progress in memory. Listen server and dedicated server wait on phase 3's
  transport and replication, and refuse with that reason.
- **The level.** Play saves the open level's changes first (spec item 25), because the game
  reads levels from disk. A level in the game's folder goes to the game with `--pie-level`;
  another level stays in the editor and the game starts at its own default, and the session's
  note says so. The editor's documents are never handed to the game, so Stop leaves the level as
  it was.
- **Building.** `editor.pie.build_profile` picks the cargo profile: the studio's own by default,
  so the first Play reuses the engine the studio was built with. Builds run with `--offline`,
  because the studio uses the network only for Git Sync, Push and LFS locks; a build that needs a
  download says to run `cargo fetch`.
- **Later modes.** Server modes can run as several child processes on the same protocol, or as
  in-process worlds per EDSHELL-D4 in a studio built with the game linked in; phase 3 decides.
  Play in the viewport, eject and possess, and keep changes need the game's world in the studio
  and wait on that. The `pie.*` commands, their arguments and `PieStatus` stay as they are.

### Agent work and review workflow

```text
 Person, on Home: "Add a street market to Block_A with 12 stalls and evening lighting"
   |
   v
 [Plan card]  1. Find stall assets (content search)       <- agent plan, editable
              2. Generate layout (procgen market rule)
              3. Place stalls on sidewalk spline
              4. Add 12 point lights, warm 2700K
              [Run] [Edit plan] [Cancel]
   |
   v  (agent runs through euc_engine_mcp; every step is a tagged transaction)
 [Progress]   step 3/4, 9 stalls placed, viewport highlights new entities in cyan
   |
   v
 [Review]     Before / after viewport toggle | 37 entities added | 1 asset created
              Per-change list with accept / reject | "Explain this change"
              [Accept all] [Accept selected] [Reject all]  (reject = undo the agent group)
```

- An agent never edits silently: changes land in a **staging transaction group** visible in
  the viewport with an "AI change" highlight until accepted. Accepting commits the group to the
  normal undo history; rejecting undoes it.
- **Context chips**: the user attaches the current selection, a log line, a problem, or a panel
  ("use what I'm looking at"). The task carries IDs, not screenshots, plus an optional viewport
  capture when the task asks for it.
- **Permission prompts**: if an agent needs a permission it does not have (for example editing
  code or a protected asset), the studio asks the person on the task. The answer is a note on the
  task; the task board stays the one approval record
  ([agent-orchestration](../ai-tooling/agent-orchestration.md)).
- **Code changes** proposed by agents (gameplay Rust or scripts) open as a diff with test results
  attached; accepting hot-reloads via [scripting](../gameplay/scripting.md) and records provenance.

### Serving agents from the studio

The studio's editor surface reaches agents only by the person's invitation: the Studio setting
`editor.agent.serve`, off by default, which the Agents page and the Settings page switch. While it
is on, agents connected to the project through `eucalyptus-mcp` list the studio's `editor_*`
tools beside the engine's, and their calls reach this studio through the project's mailbox in
`.eucalyptus/studio/` ([engine-mcp](../ai-tooling/engine-mcp.md#serving-a-running-studio),
EMCP-D12). The studio opens no port and calls no model (EDSHELL-D13).

- **On the frame.** A background thread reads and writes the mailbox; the frame takes the calls
  waiting and runs them through `EditorTools` on the studio's own `EditorCore` and store, until
  `mcp.sync_budget_us` is spent (at least one per frame). A call slower than
  `mcp.sync_call_warn_us` is logged and marked slow. The rest wait for the next frame, which
  the link wakes.
- **As the agent.** Each change is the agent's (`Author::agent`), staged while
  `editor.agent.require_review` is on. A connection's changes form one group, or the `run` an
  `editor_invoke` names, such as `task-12`, so a person accepts or rejects a whole suggestion.
  The person's own undo never takes back an agent's change (EDSHELL-D9); `stage.accept` and
  `stage.reject` stay with the person.
- **Focus.** A call that names no document works in the level open in World, else the settings
  document. `host.json` tells agents the page, level, selection count and staged groups.
- **Every command**, Play's `pie.*` among them, is served as `editor_cmd_<id>`. What a command
  asks of its host after it runs, such as `pie.start`'s `pie.autosave`, is done for an agent's
  call as for the person's. Commands registered later, such as a plugin's, are served as soon as
  they are registered: the studio publishes its tools again when the command count changes, and
  servers tell their clients the list changed.
- **Seeing it.** The Agents page shows whether the studio is serving, the agents connected, and
  their recent calls with outcome, staged or not, and time. The first staged change of each run
  raises a toast that points to History. Stop serving, or turning the setting off, removes the
  tools from every server at once; calls already taken are answered with an error.
- **Permissions stay with the server.** Its registry checks grants and schemas and audits the
  call before it reaches the mailbox; the studio checks them again. A `--read-only` server gets
  no studio tools.

### Core user workflows (acceptance-tested)

These five workflows define "user-friendly" for this module. Each is scripted as a usability
test (see Testing) with a time target for a first-time user who has watched a 3-minute intro.

| # | Workflow | Steps the GUI must support | Target for a new user |
|---|---|---|---|
| W1 | Create a project and play | Launcher → template "Third-person" → Create → Play | ≤ 2 min, no docs needed |
| W2 | Find, place and tune an object | Search "lamp" in content browser → drag into viewport → change light colour in inspector → undo/redo | ≤ 1 min |
| W3 | Test multiplayer locally | Play dropdown → "2 clients + server, 80 ms" → Play → shoot each other → Stop | ≤ 1 min |
| W4 | Ask an agent for a change and review it | Describe it on Home → read the plan on the task → Run → toggle before/after → reject one change → accept rest | ≤ 3 min |
| W5 | Fix a problem | Problems panel shows "Missing texture on Barrel_03" → click → "Fix: replace with default" or pick asset | ≤ 30 s |

### UI stack and editor frame

- **v1 (P2–P4)**: immediate-mode UI with `egui` for all shell panels, rendered by
  `euc_renderer` as an overlay pass into the editor swapchain (D8). Docking via a tiles/dock
  crate wrapped behind the `Panel` trait so panels never import `egui` types directly except
  inside a `ui` adapter module (lint-enforced).
- **v2 (P5+)**: retained UI on `euc_ui_core` (shared with [ui-runtime](../gameplay/ui-runtime.md)):
  reactive bindings, virtualised lists, GPU text, proper accessibility tree. Panels migrate one by
  one because the `Panel` trait hides the toolkit.
- **Editor frame**: the editor runs its own `Frame` schedule at display rate (capped at 144 Hz,
  throttled to 10 Hz when the window is unfocused and nothing animates). Simulation schedules run
  only during PIE/simulate. UI layout and painting run on the main thread; inspector generation,
  search, thumbnail rendering and asset queries run as `euc_kernel` jobs and never block input.

```text
Editor frame (60–144 Hz)
  platform events -> input routing (focused panel / viewport / palette)
  command dispatch (queued commands, remote ops from euc_collab)
  PIE tick(s) if playing                        [budgeted, see Performance]
  panel update + layout (main thread)           <= 2 ms target
  extract -> render viewports + UI overlay
  background jobs: search index, thumbnails, cook status, agent progress
```

### Threading and memory

- UI state lives on the main thread; panels receive read-only snapshots of heavy data
  (outliner rows, log lines, search results) produced by jobs and swapped in atomically.
- Transaction patches allocate from a `MemTag::Editor` pool; undo history is capped by memory
  (`editor.undo_budget_mb`, default 512) and spills the oldest entries to the on-disk journal.
- Thumbnails render in preview worlds at low priority and are cached in the derived-data cache.

## Public API sketch

Signatures only. Panels and commands from other crates depend on these types; no toolkit
(`egui`) types appear in this public API.

```rust
// ---------- Application ----------
pub struct EditorApp { /* engine App, EditorWorld, registries, layout, dispatcher */ }

impl EditorApp {
    pub fn new(desc: EditorDesc) -> Result<EditorApp, EditorError>;
    pub fn add_plugin(&mut self, plugin: impl EditorPlugin) -> &mut Self;
    pub fn open_project(&mut self, path: &Path) -> Result<ProjectHandle, EditorError>;
    pub fn run(self) -> Result<(), EditorError>;

    pub fn dispatcher(&self) -> &CommandDispatcher;
    pub fn transactions(&self) -> &TransactionManager;
    pub fn selection(&self) -> &Selection;
    pub fn editor_world(&self) -> &World;
}

pub struct EditorDesc {
    pub project: Option<PathBuf>,
    pub workspace: WorkspaceId,
    pub headless: bool,            // agents and UI tests: no window, offscreen rendering
    pub safe_mode: bool,           // skip third-party plugins and saved layout
}

/// Module-local extension point; wraps euc_kernel's EnginePlugin for editor-only registration.
pub trait EditorPlugin: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn build(&self, reg: &mut EditorRegistry);
}

pub struct EditorRegistry { /* panels, commands, widgets, asset actions, workspaces, tutorials */ }

impl EditorRegistry {
    pub fn panel<P: Panel + Default>(&mut self, desc: PanelDesc) -> &mut Self;
    pub fn command<C: EditorCommand>(&mut self) -> &mut Self;
    pub fn inspector_widget<W: InspectorWidget>(&mut self, for_type: TypeId) -> &mut Self;
    pub fn asset_action(&mut self, action: AssetActionDesc) -> &mut Self;
    pub fn workspace(&mut self, preset: WorkspacePreset) -> &mut Self;
    pub fn tutorial(&mut self, tutorial: AssetRef<Tutorial>) -> &mut Self;
}

// ---------- Panels ----------
pub struct PanelDesc {
    pub id: PanelId,               // stable string id, e.g. "core.inspector"
    pub title: LocKey,
    pub icon: IconId,
    pub default_area: DockArea,    // Left, Right, Bottom, Center, Floating
    pub singleton: bool,
    pub frame_budget_us: u32,      // over-budget panels are flagged in the perf HUD
}

pub trait Panel: Send + 'static {
    /// Called once per editor frame while visible. Must not mutate world or assets directly.
    fn ui(&mut self, ctx: &mut PanelCtx<'_>);
    /// Persisted with the layout (scroll position, filters, sub-tab).
    fn save_state(&self) -> Option<Box<dyn Reflect>> { None }
    fn load_state(&mut self, _state: &dyn Reflect) {}
    fn on_selection_changed(&mut self, _sel: &Selection) {}
    fn on_transaction(&mut self, _tx: &TransactionSummary) {}
    /// Empty-state guidance shown when the panel has nothing to display.
    fn empty_state(&self) -> Option<EmptyState> { None }
}

/// Toolkit-agnostic drawing and input context; v1 adapts egui, v2 adapts euc_ui_core.
pub struct PanelCtx<'a> { /* ui builder, world read access, dispatcher, selection, theme */ }

impl PanelCtx<'_> {
    pub fn world(&self) -> &World;
    pub fn invoke(&mut self, cmd: impl EditorCommand);
    pub fn selection(&self) -> &Selection;
    pub fn theme(&self) -> &Theme;
    pub fn spawn_job<T: Send + 'static>(&mut self, job: impl FnOnce() -> T + Send + 'static) -> JobHandle;
}

// ---------- Commands ----------
/// Every user action. Derive generates the reflected argument schema and registration.
pub trait EditorCommand: Reflect + Send + 'static {
    const ID: &'static str;                 // "transform.set", "pie.start"
    fn label(&self) -> LocKey;
    fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled>;
    /// Runs inside an open Transaction; returns Undo::Tracked unless the command is read-only.
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError>;
    fn required_permission(&self) -> Permission { Permission::EditorDrive }
}

pub enum Undo { Tracked, NotUndoable, ReadOnly }

pub struct CommandDispatcher { /* registry, queue, keymaps */ }

impl CommandDispatcher {
    pub fn invoke(&self, cmd: Box<dyn DynEditorCommand>, author: Author) -> CommandTicket;
    pub fn invoke_by_id(&self, id: &str, args: serde_json::Value, author: Author) -> Result<CommandTicket, CommandError>;
    pub fn search(&self, query: &str, limit: usize) -> Vec<PaletteHit>;
    pub fn list(&self) -> impl Iterator<Item = &CommandInfo>;
}

pub struct Author { pub kind: ParticipantKind, pub id: ParticipantId, pub agent_run: Option<AgentRunId> }

// ---------- Transactions ----------
pub struct Transaction { /* id, label, author, ops, merge key, document */ }

pub enum TxOp {
    Patch { target: TxTarget, forward: Patch, inverse: Patch },
    Spawn { entities: Vec<Entity>, snapshot: WorldSnapshot },
    Despawn { entities: Vec<Entity>, snapshot: WorldSnapshot },
    AssetCreate { id: AssetId }, AssetDelete { id: AssetId, backup: ContentHash },
    AssetRename { id: AssetId, from: String, to: String },
}

pub enum TxTarget { Entity(Entity, ComponentId), Asset(AssetId), Setting(String) }

pub struct TransactionManager { /* stacks per document, journal */ }

impl TransactionManager {
    pub fn begin(&self, label: LocKey, author: Author, doc: DocumentId) -> TxBuilder<'_>;
    pub fn undo(&self, doc: DocumentId) -> Result<TxId, EditorError>;
    pub fn redo(&self, doc: DocumentId) -> Result<TxId, EditorError>;
    pub fn undo_group(&self, group: TxGroupId) -> Result<usize, EditorError>; // e.g. whole agent run
    pub fn history(&self, filter: &HistoryFilter) -> Vec<TransactionSummary>;
    pub fn apply_remote(&self, tx: Transaction) -> Result<TxId, EditorError>; // from euc_collab
}

pub struct TxBuilder<'a> { /* ... */ }
impl TxBuilder<'_> {
    pub fn merge_key(self, key: u64) -> Self;
    pub fn group(self, group: TxGroupId) -> Self;
    pub fn staged(self) -> Self;             // AI changes awaiting review
    pub fn push(&mut self, op: TxOp);
    pub fn commit(self) -> Result<TxId, EditorError>;
}

// ---------- Selection ----------
#[derive(Clone, PartialEq, Eq, Hash, Debug, Reflect)]
pub enum SelectionItem {
    Entity(Entity), Asset(AssetId), GraphNode { graph: AssetId, node: u64 },
    Keyframe { track: u64, time_ticks: i64 }, TerrainRegion(CellId),
}

pub struct Selection { /* ordered set + primary + generation counter */ }

impl Selection {
    pub fn items(&self) -> &[SelectionItem];
    pub fn primary(&self) -> Option<&SelectionItem>;
    pub fn of_kind<'a>(&'a self, f: impl Fn(&SelectionItem) -> bool + 'a) -> impl Iterator<Item = &'a SelectionItem>;
    pub fn generation(&self) -> u64;
    // Mutation goes through commands: selection.set / selection.add / selection.clear
}

// ---------- Inspector ----------
pub trait InspectorWidget: Send + Sync + 'static {
    /// Draw the value; return Some(patch) when the user edited it.
    fn ui(&self, value: &dyn Reflect, attrs: &[FieldAttr], ctx: &mut PanelCtx<'_>) -> Option<Patch>;
    /// Height hint for virtualised layout.
    fn rows(&self, _value: &dyn Reflect) -> u32 { 1 }
}

// ---------- PIE ----------
// v1 (EDSHELL-D12) is euc_editor_core::pie: Pie (one session at a time), PieSession, PieDesc,
// PieMode, PieStatus and the pie.* commands; the game's side is euc_kernel::pie. The sketch
// below is the in-process design that later modes grow into.
pub struct PieSession { /* worlds, views, conditioners, start snapshot */ }

pub struct PieDesc {
    pub mode: PieMode,
    pub clients: u8,                         // 1..=16 locally
    pub conditioner: Vec<NetConditionerPreset>, // per client
    pub start_at: PieStart,                  // Camera, PlayerStart, Entity(Entity)
    pub windowed: bool,
}

pub enum PieMode { Standalone, ListenServer, DedicatedServer, SimulateOnly }

impl PieSession {
    pub fn start(app: &mut EditorApp, desc: PieDesc) -> Result<PieSession, EditorError>;
    pub fn pause(&mut self, paused: bool);
    pub fn step_ticks(&mut self, n: u32);
    pub fn eject(&mut self, client: u8);
    pub fn possess(&mut self, client: u8);
    pub fn worlds(&self) -> impl Iterator<Item = (WorldId, WorldKind)>;
    /// Property-level diff between start snapshot and current persistent entities.
    pub fn changes(&self) -> Vec<PieChange>;
    pub fn stop(self, keep: &[PieChange]) -> Result<Option<TxId>, EditorError>;
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum EditorError {
    #[error("project could not be opened: {0}")]
    Project(String),
    #[error("command {id} failed: {reason}")]
    Command { id: &'static str, reason: String },
    #[error("nothing to undo in document {0:?}")]
    NothingToUndo(DocumentId),
    #[error("permission {0:?} required")]
    Permission(Permission),
    #[error("PIE failed to start: {0}")]
    Pie(String),
    #[error(transparent)]
    Ecs(#[from] EcsError),
}
```

Example: a module adding a panel and a command.

```rust
#[derive(Reflect, EditorCommand)]
#[command(id = "lighting.set_time_of_day", label = "lighting.cmd.set_tod")]
pub struct SetTimeOfDay { pub hours: f32 }

impl SetTimeOfDay {
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        ctx.patch_resource::<WorldClock>(|c| c.set_hours(self.hours))?;
        Ok(Undo::Tracked)
    }
}

struct LightingPlugin;
impl EditorPlugin for LightingPlugin {
    fn name(&self) -> &'static str { "lighting" }
    fn build(&self, reg: &mut EditorRegistry) {
        reg.command::<SetTimeOfDay>()
           .panel::<LightingPanel>(PanelDesc { id: "lighting.panel".into(), /* ... */ ..Default::default() });
    }
}
```

## Data formats and schemas

- **Project manifest** `project.meridian` (RON, diff-friendly):
  `{ name, engine_version, project_id: AssetId, plugins: [{crate, version, enabled}], platforms: [PlatformTarget], content_roots: [path], default_workspace, template_origin }`.
  Versioned through `euc_reflect` `Migration`; the upgrade wizard shows the migration diff before applying.
- **Project settings**: reflected assets under `Config/` (one file per settings type), with
  per-platform override files `Config/<platform>/<Type>.ron`.
- **Editor preferences** (per user, not in source control): `studio.json` in the user's settings
  folder, the same in every project (theme, UI scale, the person's name, keymap preset, recent
  projects, accessibility options). The game the person picked in a project is kept in
  `<project>/.eucalyptus/studio-project.json`; until they pick one, the studio opens the project's
  `editor.default_game`, else the first game under `engine/games/`.
- **Layouts**: `layouts/<workspace>.ron` per user, plus shipped presets in the editor bundle:
  `{ version, windows: [{rect, monitor, root: DockNode}], panel_states: {PanelId: reflected} }`.
  Unknown panels (plugin removed) are kept as placeholders so the layout survives plugin toggles.
- **Keymaps**: `keymaps/<name>.ron`: `[{chord: "Ctrl+Shift+D", command: "entity.duplicate", context: "viewport"}]`.
- **Transaction journal** `.meridian/journal/<session>.mtj`: append-only, length-prefixed records
  `{tx_id u64, time, author, document, ops: [TxOp in euc_reflect binary]}`, blake3 checksum per
  record so a torn final record is detected and dropped on recovery.
- **Command registry export**: JSON `[{id, label, args_schema: JSON Schema, permission, undo, keybindings, contexts}]`,
  generated at startup and served to agents (`editor.list_commands`) and to the palette.
- **Tutorials**: `Tutorial` asset (RON): steps `{ text: LocKey, anchor: UiAnchor, await: CommandId | Condition, hint_command?: CommandId }`.
- **Workspace presets**: RON `{ id, name, layout, toolbar: [CommandId], default_tool, panels_visible }`.
- **CVars owned**: `editor.undo_budget_mb` (512), `editor.autosave_interval_s` (120),
  `editor.max_fps` (144), `editor.unfocused_fps` (10), `editor.tx_merge_window_ms` (500),
  `editor.ui_scale` (1.0), `editor.pie.default_mode` (`Standalone`), `editor.agent.require_review` (true; only a project admin can turn it off).

## Integration points

| Module | Editor shell consumes | Editor shell provides |
|---|---|---|
| [runtime-kernel](../core/runtime-kernel.md) | `App`, `FrameLoop`, `FramePhase`, `JobSystem`, `EnginePlugin` | Editor frame phases; `EditorPlugin` wraps `EnginePlugin` |
| [ecs](../core/ecs.md) | `World` (`WorldKind::Editor`), `WorldSnapshot`, `apply_patch`, change ticks, `reflect_component` | Editor-only components (selection, lock, highlight) |
| [reflection](../core/reflection.md) | `TypeRegistry`, `TypeInfo`, `FieldAttr`, `Patch`, `Migration`, `CVar<T>`, `SchemaExport` | Inspector rendering of every reflected type; command argument schemas |
| [platform](../core/platform.md) | `Window`, `SurfaceHandle`, `RawInputEvent`, `PlatformFs`, `CrashHook` | Multi-window management, OS drag-drop routing |
| [memory](../core/memory.md) | `MemTag`, `MemoryBudget`, `Pool<T>` | Editor budget reports |
| [diagnostics](../core/diagnostics.md) | `tracing` sink, `Metrics`, `BudgetMonitor`, `CrashReport` | Output log, problems panel, perf HUD |
| [asset-database](../assets/asset-database.md) | `AssetId`, `AssetRecord`, `AssetQuery`, `DependencyGraph`, `Provenance`, `ValidationRule` | Content browser, reference viewer, provenance badges |
| [asset-pipeline](../assets/asset-pipeline.md) | `Importer` list, `CookRequest`, `AssetChanged` events | Import dialog, cook progress UI |
| [renderer](../rendering/renderer.md) | `View`, `RenderGraph` overlay pass, preview worlds for thumbnails | UI overlay pass registration |
| [ui-runtime](../gameplay/ui-runtime.md) | `euc_ui_core` (v2 layout, text, accessibility), `LocKey`, `AccessibilityNode` | Second major consumer, driving `euc_ui_core` requirements (virtualised lists, docking) |
| [transport](../networking/transport.md) | `NetConditioner` presets, loopback `Connection` | PIE network profiles |
| [replication](../networking/replication.md), [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | `TransportStats`-style per-connection stats, misprediction counters | Network inspector panel host |
| [scripting](../gameplay/scripting.md) | `HotReload`, `ScriptHost` | Hot-reload status, script error navigation |
| [world-editor](world-editor.md) | `Viewport` panels, `EditorTool`s, `Outliner` | `Panel`, `EditorCommand`, `Transaction`, `Selection`, `PanelCtx` |
| [graph-tools](graph-tools.md) | `GraphEditorWidget` as document panels | Document tabs, per-document undo stacks, diff review component |
| [collaboration](collaboration.md) | `CollabSession`, `Presence`, `Operation`, `ParticipantKind`, `Changelist`, `LockRequest` | Committed `Transaction` stream; `apply_remote`; presence UI slots in outliner, inspector, tabs |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface`, `ToolDesc`, `Permission`, `AuditEntry` (from `euc_agent_surface`), the registry, the module catalogue (`euc_knowledge`) | `editor.*` tools; every `EditorCommand` auto-exposed as a tool |
| [agent-orchestration](../ai-tooling/agent-orchestration.md) | `TaskStore`, `Task`, `TaskPlan`, `HARNESSES`, `open_terminal`, `ApprovalGate`, `ChangeProvenance` | Task board and review; Run and Launch; a person's done or send-back on a task |
| [verification](../ai-tooling/verification.md) | `TestSuite`, `Finding` | Problems panel shows findings; UI tests run through headless editor |
| [packaging-deployment](../build-ops/packaging-deployment.md), [build-system](../build-ops/build-system.md) | `PlatformTarget`, `PackageManifest`, `BuildProfile`, `xtask` commands | "Build and publish" dialog, build progress |

**Interface requests**

- [memory](../core/memory.md): add `MemTag::Editor` (and `MemTag::EditorUndo` if the memory
  module prefers fine-grained tags) for transaction patches, thumbnails and panel caches.
- [reflection](../core/reflection.md): `FieldAttr` needs editor hints `advanced`, `multiline`,
  `color`, `hidden`, `category` and `tooltip: LocKey`; this is the minimum set of editor hints. `Patch` must support computing an inverse (`Patch::invert(&before)`).
- [engine-mcp](../ai-tooling/engine-mcp.md): resolved. The studio uses engine-mcp's `Permission`:
  `editor.drive` for every editor tool, PIE included, and `admin` for project creation.
- [ui-runtime](../gameplay/ui-runtime.md): `euc_ui_core` must provide a docking layout primitive
  and virtualised list/tree widgets by P5 for the v2 editor migration.

## Performance budgets

Measured on the "PC high" reference machine (README §2.1) with the P5 city sample open
(4 km², ~3M placed instances, 1,200 cells, 40 loaded), unless stated. Benches live in
`euc_editor/benches`; UI tests run in the headless editor with offscreen rendering.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Editor cold start to interactive (project open, layout restored) | ≤ 4 s | 8 s | `ui_test_cold_start` timestamp to first input accepted |
| Shell UI CPU per frame (all docked panels, excluding viewports) | ≤ 2 ms | 4 ms | `euc.editor.panels` span |
| Single panel `ui()` | ≤ 0.5 ms | 1 ms (flagged in HUD) | per-panel span |
| Input-to-visible-response in UI (click, keypress) | ≤ 1 frame | 2 frames | latency marker from `RawInputEvent` to present |
| Command palette results after keystroke (100k assets, 3k commands) | ≤ 16 ms | 50 ms | `bench_palette_search` |
| Inspector bind on new selection (known archetype, 20 components) | ≤ 1 ms | 3 ms | `bench_inspector_bind` |
| Inspector multi-edit commit, 10k selected entities | ≤ 30 ms | 100 ms | `bench_multi_edit_10k` |
| Undo/redo of a typical transaction (≤ 100 patches) | ≤ 2 ms | 10 ms | `bench_undo_small` |
| Undo of a 50k-entity agent group | ≤ 300 ms | 1 s | `bench_undo_agent_group` |
| Undo history memory for 10k typical transactions | ≤ 64 MB | 128 MB | `editor.undo.bytes` metric |
| PIE start, standalone (snapshot + restore of loaded cells) | ≤ 1.5 s | 3 s | `ui_test_pie_start` |
| PIE start, server + 4 clients | ≤ 4 s | 8 s | same, mode listen+4 |
| PIE stop and return to edit | ≤ 0.5 s | 1.5 s | same |
| Content browser scroll, 100k assets in folder view | 60 fps steady | no frame > 33 ms | `ui_test_browser_scroll` |
| Thumbnail generation throughput (background) | ≥ 30 assets/s | 10 assets/s | `bench_thumbnails` |
| Auto-save stall on the main thread | ≤ 5 ms | 16 ms | `euc.editor.autosave` span |
| Crash recovery: journal replay of 1,000 transactions | ≤ 2 s | 5 s | `test_journal_replay` |
| Editor idle CPU (unfocused, nothing animating) | ≤ 2% of one core | 5% | soak test |
| Editor memory overhead excluding worlds and assets | ≤ 1.5 GB | 3 GB | `editor.memory` metric |

Engine-level context: the README's production budget "< 10 s from single-crate change to
running editor" includes editor relaunch; the cold-start hard limit above is half of it.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `egui` (+ `egui-wgpu` integration patterns) | latest stable (0.x; verify at implementation time) | 1 | All v1 shell panels, inspector, palette, dialogs | Immediate mode re-lays-out every frame (cost grows with visible widgets); limited text shaping and RTL; accessibility via AccessKit is partial; styling is coarse; large virtualised trees need care | Wrap behind `PanelCtx` so panels never see `egui` types. Write our own renderer backend on `euc_renderer` (one render path, D8). Replace with retained `euc_ui_core` in v2 (P4) for virtualised lists, reactive binding, full a11y. Why: 3M-row outliners and 10k-element inspectors exceed what immediate mode does within 2 ms |
| `egui_dock` or `egui_tiles` | latest stable | 1 | Docking, tabs, splits in v1 | Multi-window docking across monitors is limited; layout serialisation is crate-specific | Keep our own `DockNode` layout format and convert at the boundary so layouts survive the v2 switch. Replace with `euc_ui_core` docking in v2 |
| `accesskit` | latest stable | 0 | Screen-reader tree on Windows/macOS/Linux | Coverage depends on the UI toolkit feeding it correctly | Keep; v2 `euc_ui_core` emits `AccessibilityNode` trees directly into it |
| `nucleo` (fuzzy matcher) | latest stable | 0 | Palette and quick-open fuzzy matching | Matching only; no ranking by usage or semantics | Wrap; add frecency ranking and blend with asset-database embedding search for semantic hits |
| `rfd` | latest stable | 0 | Native file/folder dialogs | Blocking on some platforms | Call from a job; replace with in-editor file browser for console devkits |
| `tracing-subscriber` | latest stable | 0 | Feeding the output log from `tracing` | Formatting only | Custom layer writes structured records into a ring buffer the log panel virtualises |
| `notify` (via platform) | latest stable | 0 | Source-file change detection for hot reload | Debouncing and network drives are unreliable | Owned by [platform](../core/platform.md)/[asset-pipeline](../assets/asset-pipeline.md); the shell only displays events |
| `image`, `resvg` | latest stable | 0 | Icons (SVG to atlas at UI scale), screenshots for bug reports | None significant | Keep; bake icon atlases per UI scale at startup |
| Unreal Editor, Unity, Blender, Godot (study) | current | Reference | UX conventions users already know: keymaps, gizmo behaviour, inspector layout, PIE controls | Not code we can use | Match conventions where users expect them (keymap presets), deviate only with usability-test evidence |

No existing open-source crate provides an engine editor shell (transactions, PIE, AI review) at
this scope; these pieces are in-house from day one. The third-party crates above cover widgets,
docking, matching, dialogs and accessibility only.

## Everything needed to be fully operational

- **Engine integration**: editor feature builds of every runtime crate; `EditorWorld` support in
  ECS; snapshots for PIE; loopback transport and conditioner for multi-client PIE.
- **UI rendering**: `euc_renderer` overlay pass for UI, offscreen render targets for headless
  editor tests, icon atlas pipeline, font assets (UI font with full Latin/Cyrillic/Greek/CJK
  fallback, monospace font for logs/code).
- **Content**: project templates for each roadmap phase (P1 *Two-Up*, P2 *Sky Pool Drop*, P3
  *Night Shift*, P4 *Scrub Derby*, P5 a city block, P6 an Open City Session with 150 participants), sample assets licensed for redistribution,
  tutorial assets for each workspace, default themes and keymap presets.
- **Accessibility**: screen-reader labels on every control (`LocKey`), keyboard focus order,
  high-contrast theme, colour-blind-safe state colours tested with simulators.
- **Localisation**: all editor strings as `LocKey`s; English shipped at v1, plus 4 languages by v2.
- **Infrastructure**: headless editor runner for CI UI tests (Linux GPU runners with offscreen
  surfaces), golden screenshot store in [verification](../ai-tooling/verification.md), crash
  reporting through [telemetry-liveops](../build-ops/telemetry-liveops.md) with consent.
- **Platform**: Windows, Linux and macOS editor builds; console devkit connection for "launch on
  device" (via [packaging-deployment](../build-ops/packaging-deployment.md)); editor never ships
  on consoles.
- **Documentation**: user manual per workspace (generated skeleton from commands and panels, human
  edited), panel and command reference generated from the registry, `AGENT.md` with invariants.
- **Usability programme**: recruited test users (designers, artists, students) for the W1–W5
  workflow tests every phase; results tracked as metrics.

### Definition of done (v1, P2)

- [ ] All 28 "What to build" items exist behind the API in this doc (v1 on `egui`).
- [ ] Every edit made through the GUI is an `EditorCommand` inside a `Transaction`; a lint/test fails if a panel mutates world or assets directly.
- [ ] Undo/redo is correct for all P2 content types (entities, components, assets, settings) in the property test below.
- [ ] PIE works in standalone and listen-server + 2 clients modes with conditioner presets.
- [ ] By P3 (phase 3 M1): dedicated server + N clients PIE, with a conditioner profile per client.
- [ ] Task review shows an agent's plan and staged changes, before and after, and accepts or rejects each change.
- [ ] Workflows W1–W5 pass usability targets with ≥ 80% of 10 first-time users.
- [ ] All hard-limit performance budgets met; targets tracked.
- [ ] Screen reader can reach and operate launcher, palette, inspector and play controls.
- [ ] `editor.*` agent surface registered with contract tests; every command reachable by agents.
- [ ] *Sky Pool Drop* was built in this editor by designers using GUI tools only (no hand-written Rust for level content).

v2 (P5) adds: `euc_ui_core` retained UI for outliner, inspector, content browser and log;
full keymap presets; 5 languages; crash recovery from journal.
v3 (P7) adds: flagship-scale budgets on the P7 world; task review handles multi-hour agent runs
with incremental review; usability targets met for 90% of first-time users.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Command enablement, keymap conflicts, layout serialisation round trip, transaction merge rules, selection events, journal record parse | 100% of listed behaviours covered; line coverage ≥ 85% for transactions and dispatcher |
| Property (`proptest`) | Random sequences of commands (spawn, set, reparent, delete, asset rename) followed by random undo/redo sequences; compare reflected world + asset state to a model that stores full snapshots | 10k cases per CI run, 500k nightly; zero divergences |
| Property | Undo everything then redo everything returns bit-identical `WorldSnapshot` hash | Always |
| Property | Remote transaction interleaving: local and `apply_remote` ops interleaved randomly; undo affects only local author's ops | Zero violations |
| Crash recovery | Kill the editor at random points during scripted editing (1,000 runs nightly); recover from journal | 100% recover to last committed transaction; zero corrupt projects |
| UI automation | Headless editor drives W1–W5 through `editor.*` commands and simulated input; asserts final state | All pass on Windows, Linux, macOS runners |
| Golden screenshots | Each panel in default, empty and error states at 100% and 200% scale, dark and high-contrast themes | Perceptual diff ≤ 1% (FLIP-class metric); diffs need human approval |
| Accessibility | Automated tree audit: every interactive element has a role, name and keyboard path; contrast ratio ≥ 4.5:1 for text | Zero violations on shipped panels |
| Usability | Moderated sessions with ≥ 10 first-time users per phase on W1–W5 | ≥ 80% complete each workflow within target (v1), ≥ 90% (v3); SUS score ≥ 75 |
| Perf | Bench and UI-test budgets above | Hard limits block merge; > 10% regression blocks unless approved |
| Soak | 8-hour scripted editing session with PIE cycles every 5 minutes | No memory growth > 2% after warm-up; no frame > 100 ms outside PIE start/stop |
| Fuzz | `cargo fuzz` on layout files, keymaps, journal records, project manifest, command JSON args | 1 CPU-hour per night per target, zero crashes |
| Agent parity | For every registered command, invoke via agent surface and via GUI simulation; compare resulting state | Identical results for 100% of commands |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: `euc_editor` with all public types from this doc as stubs; the `euc_editor` binary opens an empty window. Context: API sketch, workspace conventions.
2. **Dispatcher and command derive**: `EditorCommand` derive macro, registry, JSON export, keymaps. Gate: unit tests; command JSON schema golden.
3. **Transaction manager**: patches + inverses, structural ops, merge rules, per-document stacks. Gate: undo/redo property test against the snapshot model.
4. **Shell UI v1**: `egui` adapter behind `PanelCtx`, docking, menus, toolbar, status bar, layouts. Gate: layout round trip; golden screenshots.
5. **Selection + inspector generator**: from `TypeInfo`/`FieldAttr`; multi-edit; prefab override display hooks. Gate: inspector golden per primitive type; multi-edit bench.
6. **Content browser + import UI** over asset-database. Gate: scroll and search budgets with 100k synthetic assets.
7. **Output log, problems, notifications**. Gate: log virtualisation bench (1M lines).
8. **PIE**: snapshot start, standalone, then listen + N, then dedicated + N with conditioners; keep-changes diff. Gate: PIE start budgets; W3 UI test.
9. **Task review with per-change diffs**: staging groups, plan card, before/after, accept/reject. Context: agent-orchestration `TaskStore`/`ApprovalGate` APIs. Gate: W4 UI test with a scripted fake agent.
10. **Launcher, templates, onboarding, tutorials**. Gate: W1 UI test; tutorial step anchors resolve.
11. **Accessibility and themes**. Gate: accessibility audit test.
12. **Agent surface** (`editor.*`) and parity test. Gate: agent parity test for 100% of commands.
13. **Crash safety**: journal, auto-save, panel isolation. Gate: crash-recovery nightly.
14. **v2 migration (P5)**: one task per panel moving from `egui` adapter to `euc_ui_core`, golden screenshots updated by human approval.

Panels contributed by other modules (lighting panel, network inspector, ECS system graph) are
tasks in those modules' crates that depend only on the `Panel`/`EditorCommand` API.

### Context to give agents

- This doc (layout, command and transaction flow, API sketch), the reflection `TypeInfo`/`Patch`
  API, the ECS `World`/snapshot API, and the crate's `AGENT.md`.
- For UI tasks: the theme tokens file, the golden screenshots of neighbouring panels, and the
  usability workflow table so agents optimise for the right flows.

### Invariants to put in every prompt

1. Panels never mutate world, assets or settings directly; all edits go through `EditorCommand` and a `Transaction`.
2. Every undoable command produces an exact inverse; undo-all then redo-all restores the identical snapshot hash.
3. No toolkit (`egui`) types in any public API or outside `ui` adapter modules.
4. The main thread never blocks on IO, cooking, search, network or agent calls; use jobs and show progress.
5. AI-authored changes are staged and visible until a human (or an approved policy) accepts them.
6. Every user-facing string is a `LocKey`; every interactive widget has an accessibility name.
7. Every GUI action is reachable through the agent surface with the same result.

### Known traps for agents

- Writing edits inside widget callbacks "because it's simpler"; the lint and parity test catch it, but reviewers should look for `world_mut` in panel code.
- Building patches from full-object snapshots (memory blow-up on large worlds) instead of field-level diffs.
- Adding modal dialogs for long operations; use notifications with progress.
- Breaking layouts by renaming `PanelId`s; panel IDs are stable API.
- Tuning golden screenshots by loosening the diff threshold instead of fixing the regression.
- Making task review auto-accept agent changes to make a UI test pass.

### Human review required

- Default layouts, workspace presets, keymap defaults and onboarding content (UX decisions).
- Any change to transaction semantics, journal format, permissions or the
  review/auto-accept policy.
- Golden screenshot updates and usability-test threshold changes.

## Agent surface

Registered under `editor.` with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md). Every
`EditorCommand` is also auto-exposed as `editor.cmd.<id>` with its reflected argument schema.
Every tool needs `editor.drive`; `editor.panel.capture` also needs `capture`, and
`editor.project.create` also needs `admin`. All are audit-logged and
produce transactions tagged with the calling agent.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `editor.list_commands` | `{filter?}` | `[{id, label, args_schema, permission, undo}]` | None |
| `editor.invoke` | `{id, args, stage?: bool}` | `{tx_id?, result}` | Runs a command in a transaction (staged for review if `stage`) |
| `editor.selection.get` | — | `{items, primary}` | None |
| `editor.selection.set` | `{items}` | `{ok}` | Changes selection (not undoable) |
| `editor.history` | `{document?, author?, since?}` | `[TransactionSummary]` | None |
| `editor.undo` / `editor.redo` | `{document? , group?}` | `{tx_ids}` | Undo/redo |
| `editor.inspect` | `{target}` | `{fields: [{path, type, value, attrs, overridden}]}` | None |
| `editor.layout.get` / `editor.layout.set` | `{workspace?}` / `{layout}` | Layout RON/JSON | Changes layout |
| `editor.panel.capture` | `{panel_id, scale?}` | PNG + accessibility tree JSON | None |
| `editor.problems` | `{severity?}` | `[{id, message, target, fixes: [command]}]` | None |
| `editor.pie.start` | `PieDesc`; v1: `{mode?, start_at?, paused?, level?, args?}` | v1: `PieStatus` with `session_id` and `state`; later `worlds` | Saves the open level, builds and starts the game |
| `editor.pie.step` / `editor.pie.pause` / `editor.pie.resume` | `{session_id?, ticks?}` / `{session_id?, paused?}` / `{session_id?}` | `PieStatus` with the game's `tick` | Advances or pauses, for games that take it |
| `editor.pie.status` | `{session_id?}` | `PieStatus`: state, tick, what the game honours, its `detail`, an error in words, its newest log lines; `{state: "idle"}` before any run | None |
| `editor.pie.stop` | `{session_id?}`; later `keep: [change_id]` | `PieStatus`; later `{tx_id?}` | Stops the game; later copies kept changes |
| `editor.stage.list` | — | `[{group_id, author, tx_count, summary}]` | None |
| `editor.stage.review` | `{group_id}` | Diff (properties, entities, assets, code) | None |
| `editor.project.create` | `{template, path, name}` | `{project}` | Creates project on disk (`admin`) |

Invariants exposed (`editor.invariants`): the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | `egui`-based shell, docking, commands, transactions, inspector, content browser, PIE (standalone, listen + N, and dedicated + N from P3), task review with staging, launcher and templates | Inspector or outliner over budget on P4 world sizes; accessibility gaps block usability targets; multi-window docking needs |
| v2 | P5–P6 | Retained UI on `euc_ui_core`, crash-safe journal, localisation, keymap presets, problem auto-fixes | Flagship content team size (100+ concurrent users and agents) or multi-hour agent runs strain review UX |
| v3 | P7 | Review at scale (agent runs summarised by intent, risk-ranked changes), any command driven from the person's harness through `editor.drive`, adaptive layouts that learn per user, remote/cloud editor sessions streaming the viewport, usability ≥ 90% | — (10-year target) |

10-year notes: most edits will be made by agents; the shell's main job becomes making those
edits understandable and reversible. Review UX (summaries, before/after, risk ranking, group
undo) matters more than widget count.

## Risks and open questions

- **Immediate-mode cost at scale.** `egui` re-layout per frame may blow the 2 ms budget with big
  inspectors. Mitigation: virtualise early, measure per-panel cost from day one, keep the toolkit
  behind `PanelCtx` so v2 migration is per panel.
- **Undo correctness across agents, collaborators and PIE.** Interleaved remote ops make undo
  semantics subtle. Mitigation: author-scoped undo, property tests with interleaving, and a
  documented rule: undo never reverts another author's op; conflicting undo becomes a new forward op.
- **Review fatigue.** Large agent runs produce thousands of changes. Mitigation: group by intent,
  risk-rank (structural deletes and code first), sampled review for low-risk groups per policy.
- **Plugin panels crashing the editor.** Mitigation: panel isolation (`catch_unwind` at panel
  boundary in editor builds only), safe mode, per-panel disable.
- **Toolkit lock-in via layouts.** Mitigation: own layout format from v1.
- **Open question**: should the diff review component live in the shell or in
  [collaboration](collaboration.md)? Current lean: shell owns the widget, collaboration owns
  `Changelist` data; both consume the same `Transaction` model.
- **Open question**: remote/cloud editor (stream the viewport to a thin client) in v3 needs a
  video-streaming path. Proposed: a "remote editor streaming" sub-crate inside `euc_editor`
  rather than a new module, revisit at P6.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| EDSHELL-D1 | Every edit is an `EditorCommand` in a `Transaction` | One path for undo, collaboration, agents, audit and macros | Widget-level mutation with ad hoc undo (inconsistent, untestable) |
| EDSHELL-D2 | Undo by field-level `euc_reflect` patches with inverses | Memory proportional to change size; same format as collaboration and network deltas | Full snapshots per step (memory); command-specific undo code (bug-prone) |
| EDSHELL-D3 | Toolkit hidden behind `PanelCtx`; own layout format | Allows `egui` → `euc_ui_core` migration panel by panel | Exposing `egui` directly (lock-in) |
| EDSHELL-D4 | PIE from in-memory snapshot, client/server via loopback | Fast play start; real netcode paths (ECS-D8) | Reload from disk (slow); shared world (hides net bugs) |
| EDSHELL-D5 | AI changes staged until accepted | Humans stay in control (README principle 10); undo of a whole agent run | Direct commits by agents (silent changes) |
| EDSHELL-D6 | Role-based workspaces over one configurable shell | Non-programmers see only relevant tools; experts customise | Separate apps per role (fragmented) |
| EDSHELL-D7 | One search box for commands, assets, entities and settings, which files a task when nothing matches | Discoverability for new users and speed for experts | Separate menus and finders only |
| EDSHELL-D8 | `EditorPlugin` as module-local extension wrapper over `EnginePlugin` | Editor-only registration stays out of runtime builds | Registering editor items through `EnginePlugin` directly (leaks editor types into runtime crates) |
| EDSHELL-D9 | Author-scoped undo; never revert another participant's op | Predictable behaviour with collaborators and agents | Global linear undo (surprising, destructive) |
| EDSHELL-D10 | Commands, transactions, selection, layouts and the panel registry live in `euc_editor_core`, a layer 6 crate with no UI toolkit in its API | Tests and agents drive the shell without a window; the studio converts layouts to `egui_dock` at its edge | Keeping them in `euc_editor` (tied to `egui`, hard to test headless) |
| EDSHELL-D12 | Play v1 runs the game as a child process built by cargo and talks to it over stdin and stdout (`euc_kernel::pie`) | One studio plays any game with no `unsafe` and no second event loop; a game crash cannot take the studio down; the game runs as a player runs it; no port opens | Loading the game as a library (no stable ABI, needs `unsafe`); hosting its worlds in the studio now (EDSHELL-D4, waits on a studio built with the game); a local TCP control port (the studio opens no ports) |
| EDSHELL-D11 | The journal is `.eucalyptus/journal/<session>.mtj` with an FNV-1a check per record, and layouts are saved in `studio.json` | One project folder for studio files; no new hash dependency for a crash check | `.meridian/journal/` with blake3, and `layouts/<workspace>.ron` (both wait on a decision) |
| EDSHELL-D13 | The running studio serves agents through `euc_engine_mcp`'s file mailbox, only while the person turns on `editor.agent.serve`, and runs their calls on its frame | The studio stays free of ports and protocols, and the harness keeps one MCP server; running on the frame keeps one writer for the studio's documents with no locks, and the budget keeps frames smooth; an invitation keeps an agent out of a person's studio until they want it there | An MCP server inside the studio (opens a port or needs the harness to start the studio); running calls on the link's thread behind a lock (a second writer for every document) |
