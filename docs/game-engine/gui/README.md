# Eucalyptus studio

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Built (phase 1 scope); end state below |

The studio is the one window where a person directs agents, reviews what they made, and looks at
the game and the engine. Agents (Claude Code, Codex CLI and others) do the work through the
engine's MCP server, described in [agents.md](../../agents.md). The studio reads the files they
write and never runs a model. Its Run button opens a terminal where a harness works on a task.

This is the design developers build to. The user guide is [studio.md](../../studio.md). The code
is `engine/crates/editor/euc_editor`. The shell's later command, transaction and panel API is in
[editor shell](../modules/editor/editor-shell.md).

## 1. Principles

1. **Agents do the typing, people decide.** The main action is describing work. An agent does it
   and moves it to review; a named person approves it or sends it back. Agents cannot mark work
   done.
2. **Honest.** Every number on screen comes from a file, `git`, a module spec or the tool
   registry. Nothing is mocked. A feature that is not built yet is a disabled control whose
   tooltip says what it waits on and the phase it arrives in, so the layout already has its final
   shape.
3. **Calm.** One accent colour, neutral surfaces, one type family, plenty of space, and no
   chrome a page does not need. Dark and light themes.
4. **Small game or huge game, same window.** Search reaches everything (`Ctrl K`), long lists are
   virtualised, scans and reloads run in the background, and every page filters.
5. **Keyboard first.** Every page and action has a shortcut or a finder entry, and the focused
   control always shows a ring.
6. **Any harness.** Claude Code comes first, but every MCP client gets the same tools and the
   studio treats them all the same.

## 2. Layout

```text
+-----------------+------------------------------------------------+-------------------+
| [leaf] project  | Page title                   [filter] [actions] | Detail            |
|   game ▾        | where this page's data comes from              |  the selected     |
| + New task   ^N +------------------------------------------------+  task, asset,     |
| ⌕ Search     ^K |                                                |  module or tool   |
|                 |                                                |                   |
| Home            |                                                |  actions first,   |
| Tasks         2 |                                                |  then facts       |
| Review        5 |                  page body                     |                   |
| Changes      66 |                                                |                   |
| Agents          |                                                |                   |
| Engine          |                                                |                   |
| GAME            |                                                |                   |
| World           |                                                |                   |
| Story        P5 |                                                |                   |
| Content         |                                                |                   |
| SHIP            |                                                |                   |
| Reports         |                                                |                   |
| Goldens      48 |                                                |                   |
| Builds          |                                                |                   |
| Live         P6 |                                                |                   |
| OPEN TASKS      |                                                |                   |
|  • task         |                                                |                   |
|  Show all 14    |                                                |                   |
| ● Claude Code   |                                                |                   |
| ● Codex CLI     |                                                |                   |
| ⚙ Settings      |                                                |                   |
+-----------------+------------------------------------------------+-------------------+
```

| Region | Size | Behaviour |
|---|---|---|
| Sidebar | 252 px (drag 220–340) | The project, and under it the game switcher: the active game, a menu when the project has several under `engine/games/`. New task, Search. The pages in three groups: Home, Tasks, Review, Changes, Agents and Engine; GAME: World, Story and Content; SHIP: Reports, Goldens, Builds and Live. Live badges count tasks waiting for review, changed files and golden proposals waiting for a person; a phase badge (Story P5, Live P6) marks a page that mostly waits on a later phase. Open tasks, as many as fit above the footer, then "Show all N". The footer shows every agent with a tool call in the last hour, one row each, and Settings. `Ctrl B` collapses the sidebar to a 60 px icon rail. |
| Page header | full width | Title, one line saying where the data comes from, actions on the right. The title truncates before it runs under the actions. |
| Page body | the rest | One job per page (below). Each page keeps its own scroll position. |
| Detail panel | 380 px (drag 320–600) | Opens when something is selected and closes with `Esc` or ×. Long text wraps inside it. |
| Finder | 600 px, over the window | `Ctrl K`. Results in groups (actions, pages, tasks with their state, assets, modules, settings, changed files), each with its count and "Show all". Arrow keys and Enter. Opening the finder closes any tooltip. |
| Toasts | bottom centre | Short confirmations, such as "Copied the setup", and failures, which stay up longer. They fade on their own. |

The active game scopes Tasks, Content, Changes, Story and Settings' game values. The studio
remembers it per project in `.eucalyptus/studio-project.json`.

## 3. Pages

| Page | Shows | Reads | Waiting for (disabled now) |
|---|---|---|---|
| Home `Ctrl 1` | A composer that files a task, with Run for the new task; cards for the board, agents and engine; "Waiting for you": tasks in review this person may approve, riskiest first, capped with "Review all N"; recent agent activity | `.eucalyptus/tasks/`, the audit log, harness configs, module specs, `agents/people.ron` | — |
| Tasks `Ctrl 2` | The board: To do, In progress, In review, Done (Cancelled on request), with virtualised lanes. Cards carry the milestone, area or chapter, risk, and a "changes requested" mark. Filters for kind, game, milestone, area, chapter and assignee; text search covers the intent and notes. Detail: the plan fields (milestone, area, chapter, priority, risk, assignee, approvers, depends on, spec refs, write set, attachments); an evidence block in review (files changed, checks with their outcome and link, golden proposals with a link to Goldens, the generated and third-party files approving it approves, runs, attachments); a decision per file; Approve, gated by the task's named approvers; Run, and Copy command for each set-up harness; notes and history with each person's name | `.eucalyptus/tasks/`, `git`, `agents/*.ron` | Land approved task |
| Review `Ctrl 3` | Every task in review, grouped by intent (game, milestone, area or chapter), ranked by risk: protected areas, `human_required`, failing checks and gate relaxations first. Each item shows who must approve it and whether you may. Approve a group of low-risk tasks in one step; a spot-check sample draws autonomous work for a person to look at | `.eucalyptus/tasks/`, `git`, `agents/*.ron` | Merge queue, Land approved task |
| Changes `Ctrl 4` | Files changed since the last commit, grouped by the task whose write set claims them, by changelist or by folder. Images before and after side by side, RON wrapped, binary files by size, a protected badge with the owners on files in a protected area, and lock marks. Stage per file, lock and unlock, move to a changelist. A commit box checks and commits a changelist, lands a done task with its trailers, and pushes on request. Branch picker, Sync and Push in the header; a History tab. Filter by path | `git` through `euc_collab`, `.eucalyptus/changelists/`, `.eucalyptus/tasks/`, `agents/protected-areas.ron` | Merge queue, procgen preview |
| Agents `Ctrl 5` | Harness setup and status read from activity; a fleet panel with every agent seen, its task, runs, last call and last error; every tool call, paged back through all the audit log's segments and filtered by agent, tool and outcome; the tool catalogue with a playground that runs a tool as `studio`; Let agents drive this studio, with its status, the agents connected, their recent calls and Stop serving; content agents (placement, dressing, lighting) that file a task with the open level and selection | harness configs, the audit log, task runs, the tool registry, `.eucalyptus/studio/` | Stop, Pause all, cost |
| Engine `Ctrl 6` | Every module in layer bands, started or not, with its maturity (v0 to v3) and the phase each version arrives. Detail: done, still to do, the spec's sections, tasks whose spec refs name it, File a task | `docs/game-engine/modules/`, `.eucalyptus/tasks/` | — |
| World `Ctrl 7` | Levels: the GPU viewport (lit, unlit, wireframe, collision) with a fly and orbit camera, Select, Move, Rotate, Scale and Place tools with f64 gizmos and snapping, ID-buffer picking and marquee, the virtualised outliner, prefabs edited in place, and the lighting preview. Play in the header: Standalone in the game's window or Simulate with no window, with its state and tick, pause, step and Stop. Preview: any mesh at its real size in metres, or side-on for 2D games. Inspector with the actor's fields, prefab and arrange controls | level folders through `euc_editor_world`, glTF files, the game's binary through `euc_editor_core::pie` | Play's server modes, Play in the viewport, network conditions, Measure, the world map, the city map |
| Story `Ctrl 8` (P5) | Chapters across, mains and sides down, each cell a mission with its state and nightly runner result. A mission opens on its quest graph, dialogue lines (speaker, text, draft or signed, VO), sequence, VO and runs. The cast: characters, places and voices, each with the missions it appears in and its first-degree relations | the game's story, cast and voice files | Everything until [narrative-cinematics](../modules/gameplay/narrative-cinematics.md) v2 and [graph-tools](../modules/editor/graph-tools.md) v2 |
| Content `Ctrl 9` | Every asset by kind in a real folder tree with thumbnails: mesh renders, images, audio waveforms. A World data toggle keeps actor, cell and layer files apart from art. Cards carry source-control badges: New, Changed, Locked by you, Locked by someone else. Detail: preview, facts with the source-control state, RON validity with the error's line, Lock or Unlock, Ask for a change | the project folder, `git` through `euc_collab` | Audio playback, Import of other formats, Generate |
| Graphs | Open graphs as tabs: the canvas with palette (ranked by title, keywords and the person's use), problems, changes since saved, minimap and Lay out; a detail panel with the preview (material on the renderer, animation on a test skeleton) and the selected node's values; Ask an agent (Explain, Generate) and proposals to review, applied as one undo step | `.mgraph` (material and script) and `.magraph` (animation) files, `.eucalyptus/graph_usage.ron`, `.eucalyptus/graph-requests/` | Stepping through a running script, a skinned preview character, three-way merge |
| Reports | Problems: failing checks on tasks, golden proposals waiting for a person, broken setting rules, settings and people files that do not load, each with File a task. Soak and matrix runs against their thresholds, with the nightly streak. Replays and network captures with their facts. Goldens approved and waiting, with a link to Goldens. Crash reports | task checks, `verify/` reports, module settings files, `agents/*.ron`, replay and capture files, crash reports | Open in World for replays |
| Goldens | Each golden proposal under the task it waits on: the proposed image beside the approved golden and the FLIP difference heatmap, with its key (test, variant, platform, GPU class, config), who proposed it and when, and the FLIP numbers; a click shows a picture large. The task's state says what comes next: Approve task (marks it done under your name), then Approve all or Approve one by one, or Reject with a reason. Approved and Closed views list the goldens in use, with who approved each and when, and the proposals approved or rejected | `goldens/`, `verify/golden-proposals/` through `euc_verify`'s store, `.eucalyptus/tasks/`, `agents/*.ron` | — |
| Builds | A package for each platform, and its certification checklist from `cert/<platform>.ron`: each row automatic (with its gate) or manual (with its owner) | `cert/*.ron`, `config/` | Package, Certification report |
| Live (P6) | Environments by regions, each with its build, weekly set and config generation; the Monday turnover with staged, approved by (a named person), live and rolled back; remote config; anti-cheat review cases; dashboards and alerting, linked out | `online.environments`, `online.fleet_regions`, `telemetry.turnover`, `telemetry.dashboard_url` | Roll back, Drain region, and everything until [telemetry-liveops](../modules/build-ops/telemetry-liveops.md) and [online-services](../modules/networking/online-services.md) v2 |
| Settings `Ctrl ,` | Every module's settings, generated from the declarations, in module groups; the game's player menu; a preset preview (Low to Ultra); broken rules with their fix; your name and the roles it holds, your studio preferences, project files, shortcuts. Detail: value and source, presets, options by phase, rules, File a task | `docs/game-engine/modules/*/*.settings.ron`, `config/`, `engine/games/<game>/config/`, `agents/people.ron`, `studio.json` in the user config folder | Each setting until its module reads it; switch project, collaboration, high contrast |

`Ctrl 1` to `Ctrl 9` reach the first nine pages in sidebar order. Reports, Goldens, Builds and Live are
one click or one finder entry away.

New game is a page outside the sidebar, opened from the game switcher, Home and the finder. It
shows one step at a time in a centred column: a progress bar, the step names, the question, and
an option card per answer with its one-line effect and a Recommended or "From phase N" pill.
Later-phase answers are drawn disabled with a tooltip. The summary lists answers (each with
Change), modules used and left out by phase, setting values with their key on hover and Saved or
Waits, files and starter tasks, then Create. It reads `docs/game-engine/new-game.ron`.

The playground calls tools through the same registry, permission checks and audit log as an
agent, so a person can see exactly what an agent sees.

## 4. Visual language

All of it lives in `theme.rs`, `icons.rs` and `widgets.rs`; pages only lay out.

- **Colour.** `Palette` tokens: sidebar, canvas, surface, raised, hover, selected, two borders,
  three text levels, the eucalyptus-mint accent, and state colours (in progress blue, in review
  amber, error red, done mint). A state always has a label or shape as well as a colour.
- **Type.** The system's UI font (SF Pro, Segoe UI, Inter, Noto Sans or DejaVu Sans, whichever is
  found first) and a monospace font for code, tool names and paths. Nothing is bundled. Sizes:
  30 display, 20 title, 15 heading, 14 body, 12.5 small, 11.5 tiny.
- **Shape.** Cards 12 px radius, controls 8 px, pills fully round. Hairline borders. Shadows
  only on things that float (finder, toasts, menus).
- **Icons.** Drawn by the painter on a 24-unit grid, so they scale cleanly and need no files.
- **Buttons.** Primary (accent fill, one per view), Secondary (outlined), Ghost (text).
- **Planned parts.** A part of a page that is designed but not built is a card with its icon,
  what it will do, the phase it arrives in, what it waits on, its controls drawn disabled, and
  File a task (`shell::Planned`).

## 5. Growing to the end state

New work slots into the same frame instead of changing it. The phases are the
[roadmap](../roadmap/README.md)'s.

| Phase | What the studio adds |
|---|---|
| P1 | This build: the board with plan fields and evidence, Review, a decision per file, named approvers, assets, changes by task, the agent fleet and its whole history, the module map with maturity, mesh preview in real units with a 2D view, every module's settings. Still to come for *Two-Up* ([phase 1](../roadmap/phase-1-two-up.md) M2, M4 and M5): Play in the window (standalone, built with P2's Play), cvars through Settings as each module reads them, the entity inspector, the output log, the agent panel (Run and Launch work now), replays and crash reports in Reports, packages for three OSs on Builds. |
| P2 | GPU viewport in World, levels and the outliner, transform tools and Measure, Play (standalone in the game's window and simulate with pause and step, the game run as its own program: [EDSHELL-D12](../modules/editor/editor-shell.md#play-v1-the-game-as-its-own-program-edshell-d12)), graph pages (materials, animation, the visual-script graph) as new sidebar pages with the inspector in the detail panel, the per-asset review queue with audio playback, image before and after, provenance, and golden approval on the Goldens page. |
| P3 | Multi-client Play (listen or dedicated server and N clients) with network conditions per client, a network debug view, agents running a server and several clients for a task, review of protected areas by their owners, soak and matrix trends in Reports. Play's modes, network conditions and the network panel are placeholders now; protected-area badges and gated approval work now. |
| P4 | World understands the world index: the world map with cells, loaded regions and layers; terrain, foliage and splines as World tools; procgen previews and seed compare reviewed before commit; a region submission reviewed as one unit; hitches and late cells on the map. |
| P5 | The city map with build-out by chapter, per-district budgets, the Story page with quest and dialogue graphs, sign-offs by role, validators and nightly results in Reports, game data tables over RON, several agents at once with live progress on the board. |
| P6 | The Live page (environments and regions, the Monday turnover with its named approver, roll back, remote config), certification on Builds, anti-cheat review cases, telemetry regressions filed as tasks, dashboards linked out. |
| P7 | The fleet view with cost and the kill switch, mesh status, persistence and migration preview, roles and permissions the forge and the orchestrator enforce as well as the studio, module maturity to v3, review at scale across games, remote sessions. |

The open seams, each a disabled control today:

| Control | Needs | Where it plugs in |
|---|---|---|
| Play in the viewport | The game's world drawn in World's viewport instead of its own window (`editor.pie.windowed`); Play itself works now, in the game's window | World page header |
| Play modes: listen server and N clients, dedicated server and N clients | Replication and transport in Play (P3) | Play's menu on World |
| Network conditions | Transport's `NetConditioner`, one profile per Play client (P3) | Play's menu on World |
| Network panel | Replication's inspector and net stats in Play (P3) | World, beside Play |
| Measure | The world editor's ruler (P2) | World page header |
| World map | The world index from world-partition (P4) | World |
| City map, build-out by chapter | The world editor's city tools (P5) | World |
| Procgen preview | Procedural generation's preview and seed compare (P4) | Changes, beside the diff |
| Audio playback | An audio output in the studio through the audio engine's mixer (P1) | Content detail |
| Import, Generate | Importers for more formats; the import of files your agent makes, with their provenance (asset pipeline) | Content page header |
| Merge queue | Collaboration's `VcsProvider` merge queue (agent orchestration) | Changes and Review page headers |
| Land approved task | The merge queue for the task's write set (Changes already commits a done task with its trailers) | Task detail and Review |
| Stop, Pause all | The orchestrator's per-run control and the kill switch, `agents.paused` (agent orchestration) | Agents fleet panel |
| Cost | Harness runs that report what they cost | Agents fleet panel |
| Open in World | Replay playback in the World viewport (replication's `ReplayLog`, input's recordings) | Reports, on a replay |
| Package | `euc_package`: the signed desktop archive first (P1 M5) | Builds, on each platform |
| Certification report | `package.cert_report` (P6) | Builds, on a platform |
| Roll back, Drain region | Live patches (packaging v2) and `online.drain_region`, a person only (P6) | Live |
| Every greyed-out setting | The module's crate reading the key, then `live: true` in its settings file ([settings.md](../settings.md)) | Settings page, drawn from the file; nothing in the studio changes |

## 6. Code map

| File | Holds |
|---|---|
| `src/main.rs`, `src/app.rs` | Arguments, the window, the GPU, the event loop. Only the binary touches the GPU. |
| `src/studio.rs` | `Studio`: pages and their groups, settings (per person) and project preferences (the active game), commands, shortcuts, toasts. Run and Launch call `euc_agents::open_terminal`. |
| `src/shell.rs` | Sidebar with the game switcher, page header, detail panel, finder, toasts, and `Planned` cards for parts not built yet. The detail split is the Resizable group in `src/resizable.rs`. |
| `src/resizable.rs` | Resizable panel group, panels, and resize handle: the Mira port of shadcn's Resizable. The shell uses it for the detail panel. |
| `src/pages/*.rs` | One file per page: `home`, `tasks`, `review`, `changes`, `agents`, `engine`, `world`, `story`, `content`, `reports`, `goldens`, `builds`, `live`, `settings`, `new_game`. Each has its `State`, `show`, and `detail` for the panel. |
| `src/project.rs` | Reads the project: tasks (reloaded in the background), the audit log across its segments, specs and their settings, saved setting values, assets, git, people. Scans run on background threads. |
| `src/goldens.rs` | Goldens through `euc_verify`'s `FsGoldenStore`: the scan `Project` keeps fresh, the task board as the store's approval record (`Board`), and the approve and reject the Goldens page runs. |
| `src/people.rs` | `People`: roles from `agents/people.ron`, protected areas from `agents/protected-areas.ron`, and who may approve a task. |
| `src/git.rs`, `src/viewport.rs` | Status and diffs; mesh rendering, thumbnails and the orbit view. |
| `src/theme.rs`, `src/icons.rs`, `src/widgets.rs` | Palette, fonts, icons and controls. |
| `src/serve.rs` | Serving the studio to agents while `editor.agent.serve` is on: `euc_engine_mcp::StudioHost`, the frame's call budget, the calls kept for the Agents page, and filing content agents' tasks. |
| `src/editing.rs` | The studio's `euc_editor_core::EditorCore`: settings edits as commands (`settings.set`, `settings.reset`, `layout.reset`), the store that applies them, and `Studio::edit`. Every project-data edit goes through `Studio::edit` so it can be undone. |
| `src/dock.rs` | Docked pages: the World layout and its panels, converted between `euc_editor_core::Layout` and `egui_dock`, saved per person, and the Panels menu. |
| `src/panels/*.rs` | Docked panels: `inspector`, `content`, `log` (output log), `cvars`, `history` (edit history). |
| `src/pages/graphs.rs`, `src/pages/graphs/` | The Graphs page over `euc_editor_graph`: `canvas` (drawing and input; every change is a `graph.*` command), `overlay` (changes), `preview` (material and animation previews), `values` (node values), `requests` (Ask an agent and proposals). |

To add a page: add a `Page` variant with its label, its place in `Page::MAIN` and in one of
`Page::SECTIONS`, and its phase in `Page::arrives` if it mostly waits on a later one; write
`pages/<name>.rs` with `State`, `show` and an optional `detail`, add its `State` to `Studio`, give
it an icon in `shell::page_icon`, and add it to `pages::show` (and to `has_detail`, `detail` and
`close_detail` if it has a detail panel). The sidebar, the shortcuts and the finder pick it up
from `Page::MAIN`.

`cargo test -p euc_editor` draws every page in both themes without a GPU, drives the finder
from the keyboard, undoes a studio setting with `Ctrl Z`, and draws every docked World panel.

## 7. Names, roles and approval

**Your name.** Preferences belong to the person, not the project: `studio.json` in
`$EUCALYPTUS_CONFIG_DIR`, else `$XDG_CONFIG_HOME/eucalyptus`, `%APPDATA%\Eucalyptus` on Windows,
or `~/.config/eucalyptus` (`Settings::path`). They hold the theme, interface size, the sidebar,
and the person's name, set in Settings under This studio. A studio that used to keep them in the
project's `.eucalyptus/studio.json` reads that once. Every write the studio makes carries the
name: tasks filed, notes, decisions on files and approvals. With no name it writes `studio`.

**Roles.** `agents/people.ron`, committed with the project, maps a role to the people in it.
`agents/protected-areas.ron` lists the paths only certain roles may approve, with why. The
formats are in `engine/crates/editor/euc_editor/src/people.rs`, and the repository root has
examples.

```ron
// agents/people.ron
(roles: { "network-lead": ["your-name"] })
// agents/protected-areas.ron
(areas: [(path: "engine/crates/*/euc_net_*/**", owners: ["network-lead"], why: "Netcode")])
```

A path with no wildcard covers the folder under it; `*` matches within one folder and `**`
across folders. An owner or approver is a role name or a person's name.

**Approve.** A task needs its own `approvers`, plus the owners of every protected area its files
or write set touch. Approve is enabled only for a person in one of those; for anyone else it is
disabled with a tooltip naming the roles that can and the people in them. A role nobody holds
yet (declared empty, or an area owner `people.ron` does not declare) gates nothing: any named
person may approve until someone takes the role, so a small team is never locked out.
Work that names approvers, touches a protected area or is `human_required` cannot be approved
without a name. Work that needs none of these can be approved by anyone at the studio.

**Not a login.** Nothing here proves who is at the keyboard. The files keep honest people from
approving what is not theirs, and the history shows who did what. Enforcement belongs to the
forge's branch protection and agent orchestration's approval gates, which read the same roles.
