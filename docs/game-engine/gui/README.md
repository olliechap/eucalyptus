# Eucalyptus studio

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-16 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Built (phase 1 scope); end state below |

The studio is the one window where a person directs agents, reviews what they made, and looks at
the game and the engine. Agents (Claude Code, Codex CLI and others) do the work through the
engine's MCP server, described in [agents.md](../../agents.md). The studio reads the files they
write and never runs a model. Its Run button opens a terminal where a harness works on a task.

This is the design developers build to. The user guide is [studio.md](../../studio.md). The code
is `engine/crates/editor/mer_editor`. The shell's later command, transaction and panel API is in
[editor shell](../modules/editor/editor-shell.md).

## 1. Principles

1. **Agents do the typing, people decide.** The main action is describing work. An agent does it
   and moves it to review; a person approves it or sends it back. Agents cannot mark work done.
2. **Honest.** Every number on screen comes from a file, `git`, a module spec or the tool
   registry. Nothing is mocked. A feature that is not built yet is a disabled control whose
   tooltip says what it waits on, so the layout already has its final shape.
3. **Calm.** One accent colour, neutral surfaces, one type family, plenty of space, and no
   chrome a page does not need. Dark and light themes.
4. **Small game or huge game, same window.** Search reaches everything (`Ctrl K`), long lists are
   virtualised, scans run in the background, and every page filters.
5. **Keyboard first.** Every page and action has a shortcut or a finder entry.
6. **Any harness.** Claude Code comes first, but every MCP client gets the same tools and the
   studio treats them all the same.

## 2. Layout

```text
+---------------+------------------------------------------------+-------------------+
| [leaf] game   | Page title                    [filter] [actions]| Detail            |
| + New task    | where this page's data comes from              |  the selected     |
| ⌕ Search      +------------------------------------------------+  task, asset,     |
|               |                                                |  module or tool   |
| Home          |                                                |                   |
| Tasks       2 |                  page body                     |  actions first,   |
| World         |                                                |  then facts       |
| Content       |                                                |                   |
| Changes    66 |                                                |                   |
| Agents        |                                                |                   |
| Engine        |                                                |                   |
| OPEN TASKS    |                                                |                   |
|  • task       |                                                |                   |
| ● Claude Code |                                                |                   |
| ⚙ Settings    |                                                |                   |
+---------------+------------------------------------------------+-------------------+
```

| Region | Size | Behaviour |
|---|---|---|
| Sidebar | 252 px (drag 220–340) | Project, New task, Search, the pages with live badges (tasks waiting for review, changed files), open tasks, the last agent seen, Settings. `Ctrl B` collapses it to a 60 px icon rail. |
| Page header | full width | Title, one line saying where the data comes from, actions on the right. The title truncates before it runs under the actions. |
| Page body | the rest | One job per page (below). |
| Detail panel | 380 px (drag 320–600) | Opens when something is selected and closes with `Esc` or ×. Long text wraps inside it. |
| Finder | 600 px, over the window | `Ctrl K`. Actions, pages, tasks, assets, modules and changed files. Arrow keys and Enter. |
| Toasts | bottom centre | Short confirmations, such as "Copied the setup", and failures, which stay up longer. They fade on their own. |

## 3. Pages

| Page | Shows | Reads | Waiting for (disabled now) |
|---|---|---|---|
| Home `Ctrl 1` | A composer that files a task, with Run for the new task; cards for the board, agents and engine, tasks waiting for review, recent agent activity | `.eucalyptus/tasks/`, `.eucalyptus/audit.jsonl`, harness configs, module specs | — |
| Tasks `Ctrl 2` | The board: To do, In progress, In review, Done (Cancelled on request). Detail: Run, which opens a terminal with an agent on the task, the command to run it yourself, approve or request changes, notes, history | `.eucalyptus/tasks/` | — |
| World `Ctrl 3` | Until levels exist, any mesh in the project in an orbit view with a ground grid and axis gizmo. Inspector with mesh facts and camera | glTF files | Levels, outliner, Move/Rotate/Scale, Add, Play, the GPU viewport |
| Content `Ctrl 4` | Every asset by kind and folder with thumbnails: mesh renders, images, audio waveforms. Detail: preview, facts, RON validity | the project folder | Import of other formats, Generate |
| Changes `Ctrl 5` | Files changed since the last commit and their diffs | `git` | Commit |
| Agents `Ctrl 6` | Harness setup, status and Launch, every tool call with its outcome, and the tool catalogue with a playground that runs a tool as `studio` | harness configs, `.eucalyptus/audit.jsonl`, the tool registry | Let agents drive the studio |
| Engine `Ctrl 7` | Every module in layer bands, started or not. Detail: done, still to do, the spec's sections, File a task | `docs/game-engine/modules/` | — |
| Settings `Ctrl ,` | Every module's settings, generated from the declarations, in module groups; the game's player menu; a preset preview (Low to Ultra); broken rules with their fix; your studio preferences, project files, shortcuts. Detail: value and source, presets, options by phase, rules, File a task | `docs/game-engine/modules/*/*.settings.ron`, `config/`, `engine/games/<game>/config/`, `.eucalyptus/studio.json` | Each setting until its module reads it; switch project, collaboration, packaging, high contrast |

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

## 5. Growing to the end state

New work slots into the same frame instead of changing it. The phases are the
[roadmap](../roadmap/README.md)'s.

| Phase | What the studio adds |
|---|---|
| P1 | This build: board, review, assets, changes, agent activity, module map, mesh preview, every module's settings. |
| P2 | GPU viewport in World, levels and the outliner, transform tools, Play in the window, graph pages (materials, animation) as new sidebar pages with the inspector in the detail panel. |
| P3 | Multi-client Play with network conditions, a network debug view, agents running several clients for a task. |
| P4 | World understands the world index: terrain, foliage and splines as World tools, procgen previews reviewed in Changes before commit. |
| P5 | Several agents at once with live progress on the board, quest and dialogue graphs, collaborators in the sidebar footer. |
| P6 | Telemetry regressions filed as tasks, replays in World, packaging and live patches with their own page. |
| P7 | Review at scale: tasks grouped by intent and risk-ranked changes, remote sessions. |

The open seams, each a disabled control today:

| Control | Needs | Where it plugs in |
|---|---|---|
| Let agents drive this studio | The reserved `editor.drive` permission and `editor.*` tools in the engine MCP server | `mer_agent_surface` registry |
| Play | The game runtime hosted in the studio | World page header |
| Move, Rotate, Scale, Add | Levels from the world editor | World page header and inspector |
| Commit | A commit flow with a message and the task it closes | Changes page header |
| Import, Generate | Importers for more formats; the import of files your agent makes, with their provenance (asset pipeline) | Content page header |
| Every greyed-out setting | The module's crate reading the key, then `live: true` in its settings file ([settings.md](../settings.md)) | Settings page, drawn from the file; nothing in the studio changes |

## 6. Code map

| File | Holds |
|---|---|
| `src/main.rs`, `src/app.rs` | Arguments, the window, the GPU, the event loop. Only the binary touches the GPU. |
| `src/studio.rs` | `Studio`: pages, settings, commands, shortcuts, toasts. Run and Launch call `mer_agents::open_terminal`. |
| `src/shell.rs` | Sidebar, page header, detail panel, finder, toasts. |
| `src/pages/*.rs` | One file per page: its `State`, `show`, and `detail` for the panel. |
| `src/project.rs` | Reads the project: tasks, audit log, specs and their settings, saved setting values, assets, git. Scans run on background threads. |
| `src/git.rs`, `src/viewport.rs` | Status and diffs; mesh rendering, thumbnails and the orbit view. |
| `src/theme.rs`, `src/icons.rs`, `src/widgets.rs` | Palette, fonts, icons and controls. |

To add a page: add a `Page` variant with its label and its place in `Page::MAIN`, write
`pages/<name>.rs` with `State`, `show` and an optional `detail`, add its `State` to `Studio`, give it
an icon in `shell::page_icon`, and add it to `pages::show` (and to `has_detail`, `detail` and
`close_detail` if it has a detail panel). The sidebar and the finder pick it up from
`Page::MAIN`.

`cargo test -p mer_editor` draws every page in both themes without a GPU and drives the finder
from the keyboard.
