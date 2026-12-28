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

This repository ships `.mcp.json`, so Claude Code finds the server on its own.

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

A client that prefers MCP's streamable HTTP, or several clients sharing one server, can use
`eucalyptus-mcp serve --http 127.0.0.1:7860` (or set `mcp.http_bind` in
`config/engine-mcp.ron` and pass `--http` alone). The endpoint is `http://127.0.0.1:7860/mcp`,
and each client that initializes gets its own session, which ends when no request has used it
for `mcp.http_session_idle_s` (an hour); the client then gets 404 and initializes again.

Who may reach an HTTP server depends on how it is started:

- **No token flags, `--task`, or `--token-key` with `--token`.** No client presents anything, so
  anyone who can reach the port has the server's grants. The server listens only on loopback and
  answers only requests made to this machine. Never forward the port. A `--task` server holds one
  token for the run, so once `mcp.token_ttl_s` (an hour) has passed every call is refused:
  restart it, or use `--token-key` for longer runs.
- **`--token-key HEX` with no `--token`.** Every client sends its own capability token as
  `Authorization: Bearer TOKEN` on `initialize` (a token in `_meta` is ignored over HTTP), gets
  401 without a valid one, and holds at most four sessions. This is the only mode that may
  listen beyond loopback. For use from another machine, run this way, preferably on loopback
  behind a tunnel you set up (SSH or WireGuard).

The server has no TLS. On an address other than loopback, the client's token and every session
id cross the network in clear: anyone on the path can take the token and use it, against any
server that trusts its key, until it expires (`mcp.token_ttl_s`). Bind beyond loopback only on a
network you trust, with a short token lifetime. The server answers one request at a time, so
anyone who can reach the port can also stall it.

## What agents can do

| Namespace | Tools | Permission |
|---|---|---|
| `surface` | `surface_namespaces`, `surface_describe`, `surface_search`: find tools | `catalogue.read` |
| `engine` | `engine_status`, `engine_modules`, `engine_module`: what each module has built and still needs, from its spec | `catalogue.read` |
| `schema` | `schema_read`: the engine's script API functions, script types and reflected type schemas (reflection's schema export), a section at a time by path prefix and page, or one type by its `$id` | `catalogue.read` |
| `asset` | `asset_list`, `asset_inspect`: PNG, WAV, FLAC, Ogg, MP3, glTF and RON facts | `asset.read` |
| | `asset_preview`: a PNG of a mesh (CPU preview renderer) or an image, which the model can see | `capture` |
| | `asset_cook`: cook a content folder for a target and mode; report lines, errors, cache counters and memory use | `asset.write` |
| | `asset_cache_stats`, `asset_validate`: the derived-data cache's size, and the validation rules for a trigger | `asset.read` |
| | `asset_get`, `asset_query`, `asset_search`, `asset_dependencies`, `asset_dependents`, `asset_provenance`, `asset_duplicates`: a record by id or path, filtered pages, full-text search, the dependency graph either way, provenance, and sources with the same bytes | `asset.read` |
| | `asset_record_write`: record an agent provenance entry for a file the agent wrote, with its run and task; never approves | `asset.write` |
| `gameplay` | `gameplay_validate_assets`: check `.move.ron`, `.scenario.ron`, `.item.ron`, `.inventory.ron`, `.loot.ron`, `.effect.ron`, `.ability.ron` and `tags.ron` files under `content/`, with cross-checks between them | `asset.read` |
| | `gameplay_simulate_loot`: roll a loot table many times from a seed; counts per item | `asset.read` |
| | `gameplay_run_scenario`: run a movement scenario headless on the standard course; pass or fail per expectation and a trace hash | `session.manage` |
| `narrative` | `narrative_validate_missions`: cook every `.mquest` under `content/`; a finding per broken mission | `asset.read` |
| | `narrative_run_mission`: play a mission headless with a bot that does what the journal waits for, branch answers from `choices`; steps, effects, how it ended, the journal | `session.manage` |
| | `narrative_read_journal`: a run's mission state, objectives, choices, checkpoints, armed and latched nodes, journal hash | `world.read` |
| | `narrative_skip_to_checkpoint`: restore a checkpoint the run reached, or play on to the next one | `world.write` |
| | `narrative_set_flag`: debug builds only; raise one quest event in a run by hand | `world.write` |
| `audio` | `audio_list`, `audio_stats`: banks, events, buses, voices and voice counts of the server's headless audio engine | `world.read` |
| | `audio_load_bank`, `audio_post`, `audio_stop`, `audio_set_param`, `audio_mix`: load a bank with its WAVs, post and stop an event, set an instance or global parameter, advance the mix | `world.write` |
| | `audio_capture`: record the mix to WAV in `.eucalyptus/captures/audio/` | `capture` |
| | `audio_golden_compare`: compare two WAVs in the project, such as a capture and its golden (bit-compare and dB error) | `asset.read` |
| `script` | `script_compile`, `script_errors`: type-check `.mgraph` graphs, with each error's node, pin or variable | `asset.read` |
| | `script_reload`: load or hot-swap a graph in the server's script host; what carried over | `world.write` |
| | `script_call`: call a `#[script_api(call)]` function in a session, its world lent as context; the result as JSON or the call error | `world.write` |
| | `script_emit_rust`: a compiled graph (a `program_id` from `script_compile`, or a graph) as the Rust module the graph back end emits for shipping | `asset.read` |
| `ui` | `ui_dump`, `ui_text`, `ui_a11y_audit`, `ui_loc_audit`: the open sample screen's widget tree (types, `#id`s, labels, values, focus), the text of nodes a selector matches, what a screen reader would miss there, and what a language would show wrong there (missing strings, text bigger than its box, characters no font has) | `world.read` |
| | `ui_open`, `ui_focus`, `ui_press`, `ui_set_locale`: open the sample menu or HUD, focus a node, press up, down, left, right, accept or back through the menu input bridge; the commands the UI sent; switch the screen's language, with the milliseconds it took | `world.write` |
| `session` | `session_open`, `session_step`, `session_run_until`, `session_snapshot`, `session_restore`, `session_close`: throwaway headless worlds, in the server or in a child process; `session_call_log`: the calls that changed a session, to replay; `session_set`, `session_get`: a session's `Session` settings, also given to `session_open` as `settings` | `session.manage`, `world.read` |
| `netsim` | `netsim_open`: a networked session, a server and 1 to 32 clients on a simulated network in one process (a child process on `serve`), each client behind its own seeded link (latency, jitter, loss, reorder), every client connected and predicting its pawn at tick 0. `session_step`, `session_call_log` and `session_close` work on it; `session_snapshot` and `session_restore` do not (replay the call log). `netsim_link_set`, `netsim_disconnect`, `netsim_reconnect`, `netsim_run_until`: change a link, drop a client and bring it back, step until a pawn passes a line. `netsim_close` closes one, so a caller with `net.simulate` alone can close what it opened. A server holds 2 networked sessions, counted over children and its own process together. One run with `mode: "in_process"` holds the server's session lock for up to 30 s a call, and every other session tool on that server waits for it, which is why a child process is the default. No tool takes an address or a port | `net.simulate` |
| | `netsim_stats`: each client's round trip, loss, bytes, rollbacks and interpolation, and the server's tick time. `netsim_observe`: one side's pawns and state hash | `world.read` |
| `ecs` | `ecs_spawn`, `ecs_set`, `ecs_despawn` | `world.write` |
| | `ecs_query`, `ecs_schedule` | `world.read` |
| `kernel` | `kernel_status`, `kernel_job_stats`, `kernel_latency`, `kernel_plugins`: a session's tick rate, frame, pause state, job pool, latency markers and plugins | `world.read` |
| | `kernel_pause`, `kernel_resume`, `kernel_step_ticks`, `kernel_step_frames`, `kernel_set_tick_rate`, `kernel_set_time_scale`: pause or step a session by ticks or frames, and retime it | `session.manage` |
| `mem` | `mem_report`, `mem_top_tags`, `mem_pressure`, `mem_leak_status`, `mem_leak_diff`: the server process's tag budgets and allocated bytes, pressure level, and sampled allocations still live between two marks, by call site | `world.read` |
| | `mem_leak_sampling`, `mem_leak_mark`: set the leak sample rate (0 is off) and record a named marker | `session.manage` |
| `physics` | `physics_stats`, `physics_raycast`, `physics_snapshot`: a session's body counts against the active limit, one ray's nearest hit, and every body's state with a hash | `world.read` |
| | `physics_spawn_test_body`: a box or sphere body; the first one adds physics to the session | `world.write` |
| `env` | `env_time_get`, `env_weather_at`, `env_wind_sample`, `env_wetness_sample`: a session's game time with the sun and moon, the weather at a point, the wind at a point and height, and how wet the ground is | `world.read` |
| | `env_setup` gives a session weather (clock, sky, a grid of weather regions, wind, wetness); `env_time_set`, `env_weather_set`, `env_front_spawn`, `env_override_push`, `env_override_pop` change it | `world.write` |
| | `env_fast_forward`: steps the session until its clock reaches a game time, at most 10,000 ticks a call | `session.manage` |
| `pop` | `pop_stats`, `pop_density`, `pop_heatmap`, `pop_agent`, `pop_agents`: a session's population: agents by tier and kind with the last tick's promotions and demotions and the density targets around the sources, one spawn tile's target against the members in it, a grid of tiles for one layer (targets, counts, error, district, capacity; a grey PNG on request), one agent's record, and agents by place, tier and kind | `world.read` |
| | `pop_setup` gives a session a generated city of districts and wandering virtual agents (or a game's tables as RON) with population on its tick; `pop_set_sources` places the sources tiers are measured from, `pop_spawn` adds virtual agents, `pop_set_clock` pins the density reads' hour, weekday, weather and scale | `world.write` |
| `world` | `world_grid`, `world_cell_at`, `world_cells`, `world_sources`, `world_streaming_stats`, `world_timeline`, `world_portals`: a session's streamed world: its grid, layers and pins, the cell at a point, the cells being streamed, the portals of its interiors with their door state, the streaming sources with their look-ahead, the stats with pop-ins and budgets, and the cell state timeline | `world.read` |
| | `world_setup` gives a session a generated world to stream, with rooms when asked; `world_drive_source` and `world_remove_source` place, drive and remove streaming sources; `world_load_region` and `world_unpin` pin and release regions; `world_set_layer` sets a data layer's state; `world_set_portal` opens, closes or seals a portal | `world.write` |
| | `world_run_until`: steps the session until driven sources arrive and streaming settles, at most 10,000 ticks a call, and reports the run's pop-ins, holes and deadlines | `session.manage` |
| `terrain` | `terrain_info`, `terrain_sample`, `terrain_tile_info`, `terrain_history`, `terrain_debug_view`, `terrain_debug_lines`: a session's terrain document: its cells, layers, splines, foliage and stale region, the ground under points, one tile, the undo and redo history, a debug view (height, slope, layer, weight, surface, holes, foliage density) as numbers on a grid, and tile, hole and spline lines | `world.read` |
| | `terrain_setup` gives a session the forest test world as an editable terrain; `terrain_stroke` (raise, lower, smooth, flatten, paint, hole, fill, erode), `terrain_erode` (thermal or hydraulic erosion of a rectangle), `terrain_spline_place`, `terrain_spline_remove`, `terrain_foliage_place`, `terrain_foliage_erase`, `terrain_undo`, `terrain_redo` edit it and cook the stale region again; `terrain_recook` cooks it | `world.write` |
| | `terrain_capture_debug_view`: a PNG of the session's terrain drawn from a camera with the level-of-detail or layer-weights debug view, which the model can see (needs a GPU adapter) | `capture` |
| `nav` | `nav_find_path`, `nav_dump_tiles`, `nav_validate`: a path through a session's navmesh under the `nav.*` budgets, each tile with a content hash, and a check of polygons, neighbours and links. `nav_bake` (`world.write`) bakes the navmesh from the session's physics colliders | `world.read` |
| `ai` | `ai_list_brains`, `ai_inspect`, `ai_squad_info`, `ai_stats`: a session's brains with state and awareness, one brain's state, blackboard, perception, actions, role and token, a squad's roles and attack tokens, and AI counts | `world.read` |
| | `ai_trace` (a record per think over up to 3,600 ticks), `ai_set_blackboard`, `ai_emit_stimulus`, and `ai_spawn_brain`, `ai_spawn_target`, `ai_make_squad` to put brains in a session; the first spawn adds behaviour | `world.write` |
| | `ai_validate_asset`: parse and cook `.brain.ron` text against the built-in tasks | `asset.read` |
| `package` | `package_verify`: check a sideload image folder or archive this server packed, against the dev key it made | `asset.read` |
| | `package_pack`: pack a built game binary, with optional runtime files and cooked content, into a sideload image and zip for this machine, signed with a dev key the server makes in memory; nothing uploads | `asset.write` |
| `input` | `input_list_actions`, `input_list_contexts`, `input_schema`, `input_action_state`, `input_overlay`, `input_diff_recordings`, `input_aim_assist_trace`: a session's actions, a player's context stack with bindings, the frame schema and hash, action values at the current tick, the debug overlay page, where two recordings first differ, and a player's last ticks of aim assist (target, slowdown, rotation, delta) from the runner the session's game set, which the session runs each tick | `world.read` |
| | `input_inject`, `input_record_start`, `input_record_stop`: queue frames of action values for a player for some ticks (always flagged `SYNTHESIZED`), and record a player's frames | `world.write` |
| `anim` | `anim_list`, `anim_get_state`, `anim_dump_pose`, `anim_debug_lines`: a session's animated entities, one graph's parameters and state machines as reflected data, the evaluated pose with its hash and palette hash, and the skeleton and foot IK goal debug lines | `world.read` |
| | `anim_spawn_demo`, `anim_set_param`: add the animation systems and a neutral fixture biped to a session, and set a graph parameter | `world.write` |
| `net` | `net_list_profiles`, and over the transport endpoints a host attaches `net_list_connections`, `net_stats`, `net_channel_layout`: conditioner profiles, connections with RTT, loss, rates and path MTU, one connection's stats, and the channel layout with its hash. The server attaches none | `world.read` |
| | `net_packet_log`: up to 2 s of a connection's packet log (headers, acks, messages per channel; payload bytes on request) with the dissector's text | `capture` |
| `repl` | `repl_registry`, and over the replication servers a host attaches `repl_clients`, `repl_client_view`, `repl_bandwidth`, `repl_explain_relevancy`: the registry's exported schema, each client's relevant count, bytes a second, saturation and staleness, one client's relevant entities nearest first with class, distance, priority weight and baseline tick, snapshot bytes a second by class and component, and why one entity is or is not relevant to one client. The server attaches none | `world.read` |
| `netcode` | `netcode_clock`, `netcode_buffers`, `netcode_prediction`, `netcode_hit`: over the netcode clients and servers a host attaches, a client's lead, interp delay, dilation and server-tick estimate, its redundancy, history, starvation and press stats or a server connection's input buffer, the last reconcile report and an entity's visual offset, and a server tick's resolved hits (last 120 ticks) with verdict counts. The server attaches none | `world.read` |
| | `netcode_inject_latency`: set an attached endpoint's conditioner to a named profile (`tools` builds only) | `net.simulate` |
| | `netcode_capture`: write a client's last `netcode.capture_seconds` as a `.mnetcap` | `capture` |
| | `netcode_hitreg_scenario`: run a hit-registration scenario (`strafe_chest`, `strafe_head`, `press_between_frames`) headless on a server, clients and loopback network of its own, through a transport profile, bounded by `max_ticks` and `budget_s`: agreement, verdict counts, p99 rewound-view cost and disagreement samples. 128 Hz past 48 players needs `phase: "P7"` | `net.simulate` |
| `io` | `io_stats`, `io_residency`, `io_misses`, `io_mounts`, `io_overlay`: the IO service's counters and queue, residency by category with the largest assets, recent deadline misses, the mount stack with which mounts are verified signed packages, and the overlay's streaming page; the server's own service, or with `session` that session's | `world.read` |
| `light` | `light_list`, `light_get_settings`, `light_pass_timings`: a session's lights, a quality tier's shadow and GI settings, and lighting GPU pass timings from a built-in scene on this machine | `world.read` |
| | `light_bake`: bake a cooked world's cells and the interiors in them in the project through its cook cache, as `eucalyptus-cook light bake` does, at a quality preset; with `list` also into the world's manifest; per cell and interior what it baked and its cache hits | `asset.write` |
| `mat` | `mat_list`, `mat_get`, `mat_compile`, `mat_permutation_report`, `mat_set_parameter`, `mat_create_instance`: the standard materials and `content/materials/`, parameters, graph compiles with errors by node and pin, permutation counts; writes change instance files | `asset.read`, `asset.write` |
| `vehicles` | `vehicles_list`, `vehicles_telemetry`, `vehicles_capabilities`, `vehicles_predict_path`, `vehicles_invariants`: a session's vehicles, what one does now and did in the last ticks, what it can do, and where a list of inputs would take it | `world.read` |
| | `vehicles_spawn` (the first one adds physics and vehicles to the session), `vehicles_set_input` holds an input for some ticks, `vehicles_set_fidelity`, `vehicles_damage`, `vehicles_tune` changes a model's description and gives the patch that undoes it | `world.write` |
| | `vehicles_run_manoeuvre`: drives a description through a launch, a stop, a skid pad, a step steer, a slalom or a circle in a world of its own, and compares it with another | `session.manage` |
| `char` | `char_list`, `char_capture`: a session's skinned characters with their mesh, pose joints and LOD, and a PNG of the built-in twisted arm skinned with linear blending beside dual quaternions, with each arm's cross-section and the characters drawn | `world.read`, `capture` |
| `vfx` | `vfx_list_effects`, `vfx_spawn`, `vfx_stop`, `vfx_list_active`, `vfx_get_budgets`, `vfx_capture`: effects and their emitters' bounds, effects admitted in a session against the budgets, and a PNG of an effect with a `vfx.debug_view` overlay | `asset.read`, `world.read`, `world.write`, `capture` |
| `voxel` | `voxel_inspect`, `voxel_preview`, `voxel_bake`, `voxel_edit`: a voxel bake file's settings or a baked field's sizes, levels and atlas; a PNG of a baked field's texels, a coarse level or its heights; a bake through the cook's step runner into the cache (no project file written); edits tried on a baked field in memory, with the chunks they dirty | `asset.read`, `capture`, `asset.write` |
| `procgen` | `procgen_nodes`, `procgen_graph_get`, `procgen_graph_validate`, `procgen_preview`, `procgen_result`, `procgen_explain`: node types; a graph as JSON with its hash; every compile error of a graph; a graph run in memory over a region or a tile; a run's numbers per output and a PNG of a field; where a generated element came from | `asset.read`, `world.read` |
| `post` | `post_get_stack`, `post_pass_timings`, `post_capture`: a profile's post stack, and post's GPU pass timings, exposure and a stage as a PNG from a built-in scene on this machine | `world.read`, `capture` |
| `resource` | `resource_list`, `resource_read`: results too large to return inline, by their `euc://` URIs, read in pages | `catalogue.read` |
| `tasks` | `tasks_list`, `tasks_get`: the board, filtered and paged, and a task's review links | `catalogue.read` |
| | `tasks_create`, `tasks_update`: file tasks, move them up to `review`, set plan fields and checks | `task.write` |
| `settings` | `settings_list`, `settings_get`: every module's settings, a game's values, broken rules, a preset preview | `catalogue.read` |
| | `settings_set`: save a game or project setting the engine reads, or reset it | `asset.write` |
| `games` | `games_questions`, `games_plan`: the new-game questions, and a dry run of what an answer set makes | `catalogue.read` |
| | `games_create`: make the game as its own repository on one engine commit (or under `engine/games/` with `in_workspace`), its settings and its starter tasks; a template with starter code is read from its starter repository (`template_git`, `template_rev` override it) and pins the starter's engine commit by default; refuses a folder with files in it | `asset.write` |
| `editor` | `editor_status`: whether a person's studio is open on the project and lets agents drive it, and what they have open | `catalogue.read` |
| | While a studio serves ([below](#with-the-studio)): `editor_invoke`, one `editor_cmd_*` per studio command (such as `editor_cmd_world_editor_find` and `editor_cmd_world_editor_place`), `editor_list_commands`, `editor_history`, `editor_undo`, `editor_redo`, `editor_selection_get`, `editor_selection_set`, `editor_stage_list`, `editor_stage_review`, `editor_invariants` | `editor.drive` |
| `collab` | While a studio serves: `collab_status`, `collab_changelists`, `collab_check`, `collab_comments`: changed files, locks, changelists, the pre-submit checks run without committing, and review comments | `asset.read` |
| | `collab_lock`, `collab_unlock`, `collab_comment`: take or give back a hard lock on a file, and add a review comment. No tool commits or pushes; a person does that from the studio | `asset.write` |

Sessions start paused at tick 0 and advance only when stepped, 60 ticks per simulated second until `kernel_set_tick_rate` changes it. A paused session's `kernel_step_frames` runs frames with no ticks; `kernel_resume` lets frames tick.
`session_step` returns a state hash; equal hashes mean equal state, which makes determinism easy
to check. Until games register their own components, sessions have `Name`, `Transform` and
`Velocity`, and a `motion` system that moves transforms by their velocity.

`session_open` with `"mode": "process"` runs the world in a child `eucalyptus-session` process,
and `"plugin": "path/to/libgame.so"` loads a game's plugin library into it; the library must be
inside the project folder. A game that panics,
runs past `wall_s` or grows past `memory_mb` ends that session only, and the server keeps going.
Warm children (`mcp.session_pool_size`) make these sessions quick to open. Save a session's
`session_call_log` result to a file and `eucalyptus-mcp replay FILE` runs it again and checks the
state hash matches. A replay may only open a session and read and change its world, whatever
tools the file names.

Settings come from the `.settings.ron` file beside each module spec
([settings.md](game-engine/settings.md)). `settings_set` refuses a setting the engine does not
read yet and says which phase brings it, and it returns any rule the new values break. The
studio's Settings page saves through the same tool.

A game lives in its own repository and depends on the engine by git; [games.md](games.md) says how
to set that up, from the `rev` pin to the system packages.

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

The studio (the desktop editor, in its own repository) shows the same board: it files tasks, starts
an agent on one with **Run**, and lists everything waiting for a person.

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
| `milestone` | text | The build-plan milestone, such as `M1` or `P3a` |
| `area` | text | A place in the world: region, district, cell or level |
| `chapter` | text | A place in the story: chapter or mission |
| `risk` | `autonomous`, `review_required`, `human_required` | `human_required` when a named person must approve: protected areas, security, live changes |
| `approvers` | list | Roles from `agents/people.ron`, or people's names, who may approve it. Empty means any person |
| `spec_refs` | list | Spec sections the work answers to, such as `docs/game-engine/modules/core/kernel.md#ticks` |
| `depends_on` | list of task ids | Tasks that must be done first |
| `game` | text | The game under `engine/games/`, by its folder name |
| `labels` | list | Free labels |
| `priority` | `low`, `normal`, `high`, `urgent` | How soon; `normal` when left out |
| `origin` | text | Where the task came from: a person, a milestone, a telemetry alert, a finding |
| `assignee` | text | A person's name or a harness id |

A typical hand-in:

```json
{
  "id": 7,
  "state": "review",
  "note": "Typed queries skip empty tables now. Run the ECS tests to check.",
  "write_set": ["engine/crates/core/euc_ecs/src/query.rs", "docs/game-engine/modules/core/ecs.md"],
  "checks": [
    { "name": "cargo test -p euc_ecs", "outcome": "pass" },
    { "name": "golden: box preview", "outcome": "pending", "link": ".eucalyptus/captures/box.png" }
  ]
}
```

A person reviews the change (in the studio, each file is accepted or rejected with a note) and
approves the task. Those decisions, and the runs the studio starts with **Run**, are recorded on
the task as `decisions` and `runs`; agents read them with `tasks_get`.

A screenshot gate fails with "no golden" until a person approves its goldens. Propose a run's
shots on your task with `cargo run -p euc_verify --bin euc-verify -- golden propose-shots --gate
<gate> --dir <shots folder> --task T-<id> --by <your harness id>`, and say so in your hand-in. A
person looks at them (on the studio's Goldens page) and approves them after marking the task done.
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

## With the studio

The studio, the desktop editor built on this engine, lives in its own repository. It reads the
same task board and starts harnesses on tasks with **Run**, in a terminal at the project. While a
person lets it, it also serves its commands to agents: it and the agent's `eucalyptus-mcp` meet
in files under `.eucalyptus/studio/`
([engine-mcp](game-engine/modules/ai-tooling/engine-mcp.md#serving-a-running-studio)), and the
studio's `editor_*` tools appear beside the engine's. Every change an agent makes there is staged
for the person to accept or reject; an agent cannot accept its own work.

`editor_status` answers with or without a studio, and says what to do next when none is serving.
A call waits up to `mcp.studio_call_timeout_ms` (30 s) for the studio; if the studio did not take
it by then, it did not run. Only one studio serves a project at a time. The MCP prompts
`placement`, `dressing` and `lighting` give an agent the brief for a content suggestion made
through the studio.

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
| `net.simulate` | Changing a networked session's link (`netcode_inject_latency`), running networked scenarios (`netcode_hitreg_scenario`), and opening and changing networked sessions (`netsim_open`, `netsim_link_set`, `netsim_disconnect`, `netsim_reconnect`, `netsim_run_until`, `netsim_close`) |
| `diag.write` | Writing diagnostics captures into the project's capture folder and removing the oldest past `diag.capture_keep` (`diag_capture_start`, `diag_capture_stop`). What a capture writes counts toward the capture quota. `--read-only` refuses it |

Paths are relative to the project root and cannot leave it.

### Capability tokens

A server started for a task runs every call under a capability token, so the run gets only that
task's scopes for a short time:

```bash
eucalyptus-mcp serve --task MCP-02 --grant catalogue.read,asset.read,capture
```

The server makes a signing key for the run (kept in memory, never written), issues one token for
the task with those scopes (default: everything the server grants), and refuses calls once it
expires (`mcp.token_ttl_s`, an hour) or uses up a quota: `mcp.quota_calls_per_min` calls a
minute, `mcp.quota_capture_mb` of images, and `mcp.quota_session_cpu_s` of session time. A token
from another issuer works with `--token-key HEX --token TOKEN`, or without `--token` when the
client sends it: over stdio in `initialize`'s `_meta` as `eucalyptus/token`, over HTTP as
`Authorization: Bearer TOKEN`. Over HTTP a token's quotas are one count across every session
that uses it, and ending a session gives nothing back; the count lives in memory, so it starts
again when the server restarts. A refusal is a tool error that
says why, and one audit line with the token's id. `--read-only` still applies on top of a token.

## The audit log

Every call, allowed or not, adds one line to `.eucalyptus/audit.jsonl`: the time, the client,
the tool, the arguments, the outcome, the duration, the token id when there is one, and `seq`
and `prev`, the hash of the line before it. Each segment starts with a `segment` header line.
When it reaches `mcp.audit_segment_mb` (64) or `mcp.audit_segment_s` (an hour), the server ends it
with a `seal` line (the hash of everything before it, signed with a key the server makes for
the run and prints at start) and moves it to `audit.1.jsonl`. Older segments move up one, and
the oldest past `mcp.audit_keep_segments` (168) is dropped. The studio reads back across every
segment. `eucalyptus-mcp audit-verify [--key HEX]` checks the chain and the seals: an edited,
added or removed line, a missing segment, or a rewritten closed segment is reported. Deleting
the newest lines of the live segment is only found once it is sealed. Files from before
chaining read as legacy segments.

`eucalyptus-mcp catalogue [--out FILE]` writes every tool's name, schema, permission, version and
examples as JSON. Every tool with a required argument ships at least one example, and
`cargo test -p euc_engine_mcp --test contract` checks each example against its schema.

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

## Several agents at once

The P4 work so far ran as one coordinating session and several agents, each on its own branch.
What worked, and what cost time:

- **One work package, one pull request.** Each agent expands its outline WP first, builds it,
  sets it to `review`, passes `xtask ci` from a clean target, merges `main`, reruns its crates'
  tests and `check-plan`, `check-settings`, `check-deps`, then squash-merges. Conflicts are nearly
  always in `progress.md` and docs: keep both sides. For `Cargo.lock`, follow CONTRIBUTING.
- **Split a WP that is two things** (MEM-06 and MEM-13, GEOM-05 and GEOM-15, VFX-12 and VFX-20):
  keep the id for the first piece and add an outline with the next free id.
- **Push as you go.** Work committed only inside an agent's container is lost when the agent
  stops on a usage limit; a successor can start only from what is on the remote.
- **Give each agent its own crates.** Rendering ran as four agents (materials, geometry, renderer
  core, environment and VFX) with few conflicts; shared files took minimal edits.
- **Say what could not run.** Without a GPU, render tests run on lavapipe: list each new golden and
  a real-GPU run as a person check. cargo-deny and Miri are often missing in containers: say so.
  A run on a validation layer older than 1.4.304 ends `ci ok (tests serial: ...)`: its tests ran
  one at a time (RHI-40), so say that too, with the test step's time.
- **The board may be unreachable.** When the `eucalyptus` MCP server does not connect, the build
  spec's status and `**Built (review).**` paragraph are the record; say in the pull request that
  the board was not updated.
- **One target directory per checkout.** Never point two checkouts or worktrees of different
  commits at one `CARGO_TARGET_DIR`. Cargo identifies a workspace crate by its path inside the
  workspace and judges it fresh by file times, so a checkout whose files are older than another's
  build links that build's crates. NETC-27's "build-dependent" failure was this
  (`ci-logs/netc27-stale-repro.log`). `xtask ci` refuses a target directory another checkout ran
  it in (`--shared-target` overrides); a plain `cargo test` is not checked.
- **Start warm, not clean.** A new worktree on a machine that has built the engine before can
  start from a snapshot: `cargo run -q -p xtask -- cache restore --replace` from `engine/` (or,
  quicker, another checkout's built `target/debug/xtask cache restore --workspace engine`), with
  the same `CARGO_*` variables exported as when the snapshot was taken (CONTRIBUTING, "Warm
  builds"). Third-party crates come back; Cargo builds the worktree's own crates. After a clean
  `xtask ci`, `cargo run -q -p xtask -- cache snapshot` saves the target for the next agent. The
  gate itself still runs from a clean target; a cache folder lives on one machine, so a fresh
  container starts empty until BUILD-35 adds a shared one.
- **Agents never sign off a release.** The release checklists in `cert/` have rows that wait for a
  person. An agent never writes a sign-off or a waiver for `euc-package cert report`, not even as a
  draft with a person's name in it, and no delegated ruling does. It runs the report and says which
  rows are open. A platform holder's requirement text never goes into a prompt, an issue or a pull
  request.
- **Never name a model** in commit messages or pull request bodies.
- **Provenance trailers go in the last paragraph.** When a commit carries `Task:`, `Harness:` or
  `Gates:`, put them in the message's final paragraph, together with `Co-Authored-By` and any other
  attribution lines, with no blank line between them. Git and `read_trailers` read only the last
  paragraph, so a block above the attribution paragraph is not provenance, and
  `xtask provenance verify` reports it as misplaced (AGENT-17):

  ```text
  NET-12 Resend on a lost ack

  Why the change was made.

  Task: NET-12
  Harness: claude-code
  Gates: ci
  Co-Authored-By: ...
  ```

## Not built yet

- **Game sessions.** Sessions load the sandbox components, not a game's plugin.
- **Scale and trust features from the spec:** `euc://` resources for large results, tool
  profiles, and server-sent events over HTTP. See
  [engine-mcp](game-engine/modules/ai-tooling/engine-mcp.md).
