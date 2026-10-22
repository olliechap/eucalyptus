# Agents

Eucalyptus is built to be driven by AI agents. The engine does not run a model. An agent harness,
such as Claude Code, runs the model and uses the engine's tools over the
[Model Context Protocol](https://modelcontextprotocol.io) (MCP). Any harness that speaks MCP gets
the same tools, so a new model or harness needs no engine change.

```mermaid
flowchart LR
    H[Claude Code, Codex CLI,<br/>Gemini CLI, Cursor, VS Code ...] -- MCP over stdio --> S[eucalyptus-mcp]
    S --> R[Registry<br/>permissions, input checks, audit]
    R --> T[engine, asset, session,<br/>ecs, tasks tools]
    T --> E[Engine crates]
    R -. audit.jsonl .-> F[(.eucalyptus/)]
    T -. tasks/*.json .-> F
    F -.-> U[Studio]
    R -- editor tools --> M[(.eucalyptus/studio/<br/>mailbox)]
    M -- calls and results --> U
```

## Quick start with Claude Code

This repository ships `.mcp.json`, so Claude Code finds the server on its own. The quickest way
in is the studio: file a task and press **Run** ([below](#start-from-the-studio)). By hand:

1. Build the server once. The first build compiles the engine and takes a few minutes; later
   starts take about a second.

   ```bash
   cargo build --manifest-path engine/Cargo.toml -p euc_engine_mcp
   ```

2. Run `claude` from the repository root. Approve the `eucalyptus` server when Claude Code asks.
   `/mcp` should list it as connected.
3. Ask something only the engine knows: "What has the engine built so far?" or "Show me the box
   mesh from a different angle."
4. To pick up a task from the board, run `/mcp__eucalyptus__task 3`, or say "Work on Eucalyptus
   task 3."

The server runs through `cargo run`, so it rebuilds itself when the engine changes. The
repository root holds the same `rust-toolchain.toml` as `engine/`, so commands run from the root
build with the engine's pinned Rust.

If `/mcp` lists the server as failed, it was still compiling when Claude Code stopped waiting
(30 seconds by default). Finish step 1, then reconnect it from `/mcp`. `MCP_TIMEOUT=120000 claude`
waits longer.

## Other harnesses

`eucalyptus-mcp setup <harness>` prints the config each harness needs, with the same command:

| Harness | Config | Print it with |
|---|---|---|
| Claude Code | `.mcp.json` (shipped) | `setup claude-code` |
| Codex CLI | `~/.codex/config.toml` | `setup codex` |
| Gemini CLI | `.gemini/settings.json` | `setup gemini` |
| Cursor | `.cursor/mcp.json` | `setup cursor` |
| VS Code | `.vscode/mcp.json` | `setup vscode` |

For any other MCP client, start this stdio server from the project root:

```bash
cargo run --quiet --manifest-path engine/Cargo.toml -p euc_engine_mcp --bin eucalyptus-mcp -- serve --root .
```

`eucalyptus-mcp` below means that command, or `engine/target/debug/eucalyptus-mcp` once built.
Codex starts servers with a 10 second timeout by default, so its snippet raises
`startup_timeout_sec` for the first build.

## What agents can do

| Namespace | Tools | Permission |
|---|---|---|
| `surface` | `surface_namespaces`, `surface_describe`, `surface_search`: find tools | `catalogue.read` |
| `engine` | `engine_status`, `engine_modules`, `engine_module`: what each module has built and still needs, from its spec | `catalogue.read` |
| `asset` | `asset_list`, `asset_inspect`: PNG, WAV, glTF and RON facts | `asset.read` |
| | `asset_preview`: a PNG of a mesh (CPU preview renderer) or an image, which the model can see | `capture` |
| `session` | `session_open`, `session_step`, `session_snapshot`, `session_restore`, `session_close`: throwaway headless worlds | `session.manage` |
| `ecs` | `ecs_spawn`, `ecs_set`, `ecs_despawn` | `world.write` |
| | `ecs_query`, `ecs_schedule` | `world.read` |
| `kernel` | `kernel_status`, `kernel_job_stats`, `kernel_latency`, `kernel_plugins`: a session's tick rate, frame, pause state, job pool, latency markers and plugins | `world.read` |
| | `kernel_pause`, `kernel_resume`, `kernel_step_ticks`, `kernel_step_frames`, `kernel_set_tick_rate`, `kernel_set_time_scale`: pause or step a session by ticks or frames, and retime it | `session.manage` |
| `tasks` | `tasks_list`, `tasks_get`: the board, filtered and paged | `catalogue.read` |
| | `tasks_create`, `tasks_update`: file tasks, move them up to `review`, set plan fields and checks | `task.write` |
| `settings` | `settings_list`, `settings_get`: every module's settings, a game's values, broken rules, a preset preview | `catalogue.read` |
| | `settings_set`: save a game or project setting the engine reads, or reset it | `asset.write` |
| `games` | `games_questions`, `games_plan`: the new-game questions, and a dry run of what an answer set makes | `catalogue.read` |
| | `games_create`: make the game, its settings and its starter tasks; refuses a folder that exists | `asset.write` |
| `editor` | `editor_status`: whether a person's studio is open on the project and lets agents drive it, and what they have open | `catalogue.read` |
| | While a studio serves ([below](#drive-a-running-studio)): `editor_invoke`, one `editor_cmd_*` per studio command (such as `editor_cmd_world_editor_find` and `editor_cmd_world_editor_place`), `editor_list_commands`, `editor_history`, `editor_undo`, `editor_redo`, `editor_selection_get`, `editor_selection_set`, `editor_stage_list`, `editor_stage_review`, `editor_invariants` | `editor.drive` |

Sessions start paused at tick 0 and advance only when stepped, 60 ticks per simulated second until `kernel_set_tick_rate` changes it. A paused session's `kernel_step_frames` runs frames with no ticks; `kernel_resume` lets frames tick.
`session_step` returns a state hash; equal hashes mean equal state, which makes determinism easy
to check. Until games register their own components, sessions have `Name`, `Transform` and
`Velocity`, and a `motion` system that moves transforms by their velocity.

Settings come from the `.settings.ron` file beside each module spec
([settings.md](game-engine/settings.md)). `settings_set` refuses a setting the engine does not
read yet and says which phase brings it, and it returns any rule the new values break. The
studio's Settings page saves through the same tool.

Every tool checks its arguments against its JSON Schema first. Errors name the field and say what
to do next, for example ``invalid input at `/components/Health`: unknown field; expected one of:
Name, Transform, Velocity``.

## The task board

Tasks are how people and agents share work. Each task is a JSON file in `.eucalyptus/tasks/`, so
the studio, every agent, and a person with a text editor see the same board.

| State | Who sets it |
|---|---|
| `todo` | Whoever files the task |
| `in_progress` | The agent, when it starts |
| `review` | The agent, when it finishes, with a note on what changed and how to check it |
| `done` | A person, after review. Agents cannot set it |
| `cancelled` | Anyone |

Every state change and note is kept in the task's history with its author: the person's name
from the studio (or `studio` when they have not set one), or the harness's name, such as
`claude-code`. The `task` prompt (`/mcp__eucalyptus__task 3` in Claude Code) hands the whole task
and its history to the model.

`.eucalyptus/` is git-ignored. A team that wants a shared board can commit `.eucalyptus/tasks/`.

In the [studio](studio.md), Home files tasks, Tasks is the board, where **Run** starts an agent
on a task, and Review lists everything waiting for a person. The Agents page shows each harness,
every tool call, and a playground that runs any tool as `studio` with the same checks an agent
gets.

### Fields agents fill in

Besides the title, intent and kind, a task carries plan fields. `tasks_create` and
`tasks_update` take any of them; on `tasks_update` a field given is set, and an empty value (`""`
or `[]`) clears it. Every field is optional and an empty one is left out of the file. The studio
shows them on the card and in the task's detail, and uses them to group, rank and gate review.

| Field | Type | Fill it with |
|---|---|---|
| `write_set` | list of paths | The files the work changes, relative to the project root; globs allowed. Set it before you move to `review`: the studio groups Changes by it and checks it against protected areas |
| `checks` | list (`tasks_update` only) | The gates and tests you ran: `{name, outcome, detail?, link?}`, where `outcome` is `pass`, `fail`, `pending` or `skipped` and `link` is a report path or URL. A check with an existing name replaces it. The studio shows them as the task's evidence |
| `attachments` | list | Replays, captures, reports or URLs that go with the task |
| `milestone` | text | The roadmap milestone, such as `P1 M2` |
| `area` | text | A place in the world: region, district, cell or level |
| `chapter` | text | A place in the story: chapter or mission |
| `risk` | `autonomous`, `review_required`, `human_required` | `human_required` when a named person must approve: protected areas, security, live changes |
| `approvers` | list | Roles from `agents/people.ron`, or people's names, who may approve it. Empty means any person |
| `spec_refs` | list | Spec sections the work answers to, such as `docs/game-engine/modules/core/kernel.md#ticks` |
| `depends_on` | list of task ids | Tasks that must be done first |
| `game` | text | The game under `engine/games/`, such as `pokered` |
| `labels` | list | Free labels |
| `priority` | `low`, `normal`, `high`, `urgent` | How soon; `normal` when left out |
| `origin` | text | Where the task came from: a person, a milestone, a telemetry alert, a finding |
| `assignee` | text | A person's name or a harness id |

A typical hand-in:

```json
{
  "id": 7,
  "state": "review",
  "note": "Sleep now counts down from 1-7 turns. Run the slice test to check.",
  "write_set": ["engine/games/pokered/src/battle.rs", "engine/games/pokered/README.md"],
  "checks": [
    { "name": "cargo test -p pokered", "outcome": "pass" },
    { "name": "golden: battle screen", "outcome": "pending", "link": ".eucalyptus/captures/battle.png" }
  ]
}
```

A person decides each file of the change in the studio (accept or reject, with a note) and
approves the task. Those decisions, and the runs the studio starts with **Run**, are recorded on
the task as `decisions` and `runs`; agents read them with `tasks_get`.

A screenshot gate fails with "no golden" until a person approves its goldens. Propose a run's
shots on your task with `cargo run -p euc_verify --bin euc-verify -- golden propose-shots --gate
<gate> --dir <shots folder> --task T-<id> --by <your harness id>`, and say so in your hand-in. A
person looks at them on the studio's Goldens page and approves them after marking the task done.
Agents cannot approve a golden.

### Listing tasks

`tasks_list` returns open tasks (`todo`, `in_progress`, `review`), newest first, 200 at a time.

| Argument | Does |
|---|---|
| `state` | A state, `open` (the default) or `all` |
| `kind`, `game`, `milestone`, `area`, `chapter`, `assignee` | Keep tasks whose field equals this, ignoring case |
| `text` | Words that must all appear in the title or intent |
| `limit` | Rows per page, 1 to 1,000 (default 200) |
| `offset` | Rows to skip |

The result has `count` (rows in this page), `total` (rows that match), `next_offset` (pass it as
`offset` for the next page; `null` on the last one) and `tasks`, each with its id, title, kind,
state, number of notes, last update and its game, milestone, area, chapter and assignee when set.
Read one task in full with `tasks_get`.

## Start from the studio

**Run** on a task opens a terminal at the project with a harness working on that task. **Launch**
on the Agents page opens one with a harness and no task. The harness runs the model under your own
account, in a window you can watch and type into; the engine still never calls a model.

Run uses Claude Code, or else the first command-line harness that is installed and set up (Codex
CLI, then Gemini CLI). Cursor and VS Code have no command line, so open them yourself.

Each start writes a short script to `.eucalyptus/launch/` and hands it to the terminal. The
script builds the server, so the harness finds it ready, then starts the harness, for example
`claude "Work on Eucalyptus task 5."`, and leaves a shell open in the project when the harness
exits.

| System | Terminal |
|---|---|
| macOS | Terminal |
| Windows | A new console window, through `cmd /c start` |
| Linux | `$TERMINAL` if set, else the first found of `xdg-terminal-exec`, `x-terminal-emulator`, Ptyxis, GNOME Terminal, Console, Konsole, Xfce Terminal, MATE Terminal, Ghostty, kitty, Alacritty, WezTerm, foot and xterm |

## Drive a running studio

An agent can work in the studio you have open: read the open level, place and move things, and
leave its changes staged for you to accept or reject. The studio opens no network port and calls
no model. It and the agent's `eucalyptus-mcp` meet in files under `.eucalyptus/studio/`
([engine-mcp](game-engine/modules/ai-tooling/engine-mcp.md#serving-a-running-studio)).

1. Open the studio (`cargo run -p euc_editor` from `engine/`) and open a level in **World**.
2. On **Agents**, turn on **Let agents drive this studio** (the `editor.agent.serve` setting).
   It says how many tools it serves, which agents are connected, and their recent calls.
3. Start your harness on the project as usual, or press **Run** on a task. Its `eucalyptus-mcp`
   lists the studio's `editor_*` tools beside the engine's. A harness that was already running
   is told the tool list changed (`notifications/tools/list_changed`); if it does not show them,
   reconnect the server (in Claude Code, `/mcp`).
4. Ask for something in the level, such as "Put two crates beside the lamp." The agent calls
   `editor_status`, reads with `editor_cmd_world_editor_find`, and changes things with
   `editor_invoke`. Each change is the agent's and is staged: you see it in the level, a toast
   says so, and History lists it as one group for the agent's run.
5. Accept or reject the group in History. An agent cannot accept its own work.
6. **Stop serving** on Agents, or turning the setting off, takes the tools away at once.

Every studio call is in the audit log under the agent's name, like any other call.
`editor_status` answers with or without a studio, and says what to do next when none is serving.
A call waits up to `mcp.studio_call_timeout_ms` (30 s) for the studio; if the studio did not take
it by then, it did not run. Only one studio serves a project at a time. Play comes through as well:
`editor_cmd_pie_start` with `{"mode": "simulate_only"}` runs the game with no window, after
saving the open level as Play does for you, and `editor_cmd_pie_status`, `_pause`, `_resume`,
`_step` and `_stop` follow and control it. Commands added later are served as soon as the
studio registers them.

### Content agents

Agents > **Content agents** files a task for a placement, dressing or lighting suggestion: type
what you want, and the task carries your ask, the open level, your selection and a brief that
tells the agent how to work through the studio. **File and run** also starts a harness on it.
The agent stages its suggestion as one run, `task-<id>`, and moves the task to review with the
group's id. Without a task, the MCP prompts `placement`, `dressing` and `lighting` give the same
brief; in Claude Code, `/mcp__eucalyptus__lighting "warm evening light in the square"`.

## Permissions

A server grants every permission unless it starts with `--read-only`. Read-only servers hide the
tools that change the project (`tasks_create`, `tasks_update`, `settings_set`, `games_create`)
and every studio tool, and refuse them if called. Sessions stay available because they live in
memory and never touch the project.

| Permission | Allows |
|---|---|
| `catalogue.read` | Discovery, engine status, module specs, reading tasks |
| `asset.read` | Reading and decoding project files |
| `capture` | Rendering preview images |
| `session.manage` | Opening, stepping, snapshotting and closing sessions |
| `world.read` / `world.write` | Querying and changing worlds inside sessions |
| `task.write` | Filing and updating tasks |
| `asset.write` | Writing project files: today, saved settings |
| `editor.drive` | Driving a running studio through its `editor_*` tools. Its changes are staged for the person to accept |

Paths are relative to the project root and cannot leave it.

## The audit log

Every call, allowed or not, adds one line to `.eucalyptus/audit.jsonl`: the time, the client,
the tool, the arguments, the outcome and the duration. At 4 MiB the file moves to
`audit.1.jsonl`, older segments move up one, and the oldest past `audit.7.jsonl` is dropped, so
about 32 MiB of history stays readable. The studio reads back across every segment. It is a
record, not tamper evidence; hash chaining and signed segments are still to do.

## Without an agent

The same tools work from a shell, which is handy for checking a result by hand:

```bash
eucalyptus-mcp tools
eucalyptus-mcp call engine_status
eucalyptus-mcp call editor_status
eucalyptus-mcp call asset_preview '{"path": "engine/content/meshes/box.gltf", "yaw": 30}'
```

Images from `call` are saved under `.eucalyptus/captures/`.

## Adding tools

A module adds tools by implementing `AgentSurface` from `euc_agent_surface`, and
`euc_engine_mcp::engine_registry` registers it. The registry checks names, permissions and
arguments, and writes the audit log, so a surface only describes its tools and runs them.

```rust
use euc_agent_surface::{AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput};
use serde_json::json;

pub struct PhysicsSurface;

impl AgentSurface for PhysicsSurface {
    fn namespace(&self) -> &'static str {
        "physics"
    }

    fn summary(&self) -> &'static str {
        "Rays and overlaps against the physics world."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![ToolDesc::new(
            "physics_raycast",
            "Cast a ray",
            "Returns the first body a ray hits, or null.",
            Permission::WorldRead,
        )
        .input(json!({
            "type": "object",
            "properties": { "origin": { "type": "array", "items": { "type": "number" } } },
            "required": ["origin"],
            "additionalProperties": false
        }))]
    }

    fn call(&mut self, tool: &str, _args: Args<'_>, _: &CallContext) -> Result<ToolOutput, ToolError> {
        match tool {
            "physics_raycast" => Ok(json!({ "hit": null }).into()),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}
```

Rules that keep tools easy for models:

- Name tools `<namespace>_<verb>` in lower case. Some model APIs reject dots.
- Give each tool one permission, and an input schema with `additionalProperties: false`.
- Keep results small. Claude Code warns above about 10,000 tokens. Page long lists with
  `limit` and `offset`.
- Write errors as next steps: name the field, and list the valid choices.
- Return pictures as PNG with `ToolOutput::with_image`.

## Not built yet

- **Studio pages and panels.** Agents drive the studio's commands, history, selection and
  staged review. Inspecting panels, layouts, panel captures and the problems list are still to
  do.
- **Game sessions.** Sessions load the sandbox components, not a game's plugin.
- **Scale and trust features from the spec:** capability tokens, signed audit segments,
  `euc://` resources for large results, tool profiles, and an HTTP transport. See
  [engine-mcp](game-engine/modules/ai-tooling/engine-mcp.md).
