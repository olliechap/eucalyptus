# Engine MCP (`euc_engine_mcp`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-11-06 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | ai-tooling |
| Layer | L6 Tooling (the `euc_agent_surface` sub-crate sits at L0, README §7.1 rule 6, EMCP-D1) |
| Crate(s) | `euc_agent_surface` (trait, descriptor types, registry, audit), `euc_engine_mcp` (MCP server, engine surfaces, sessions, the `eucalyptus-mcp` binary), `euc_engine_mcp_client` (typed Rust client), `euc_knowledge` (module catalogue reader; spec, symbol and decision search) |
| Depends on | Every runtime module through its registered `AgentSurface`; [reflection](../core/reflection.md) (schemas); [runtime-kernel](../core/runtime-kernel.md) (sync point, async tasks); [ecs](../core/ecs.md) (world access); [diagnostics](../core/diagnostics.md) (metrics, tracing); [asset-database](../assets/asset-database.md), [io-streaming](../assets/io-streaming.md), [asset-pipeline](../assets/asset-pipeline.md) and [renderer](../rendering/renderer.md) (the `asset_*` tools and the CPU mesh preview); [agent-orchestration](agent-orchestration.md) (task store, harness catalogue); [verification](verification.md) (`FsGoldenStore` as a `tasks_get` link source; later its `verify_*` surface); the module catalogue (`euc_knowledge`, internal) |
| Used by | [verification](verification.md) (sessions, catalogue export for `DocFreshness`), editor-shell (studio) (the studio's agent pages, module map and tool playground; it registers `editor.*` through `AgentSurface`, so there is no edge back), external MCP clients and agent harnesses |
| Phase first needed | P1 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `euc_agent_surface` has the `AgentSurface` trait, `ToolDesc` (a JSON Schema input and one `Permission`), `ToolError` with JSON Pointer errors and hints, and a `Registry`. The registry checks tool names, grants, and arguments, adds discovery (`surface_namespaces`, `surface_describe`, `surface_search`), and appends every call to a JSON Lines audit log in `.eucalyptus/audit.jsonl`. `euc_engine_mcp` serves the registry over MCP on stdio (revisions 2024-11-05 to 2025-11-25: `initialize`, `ping`, tools, prompts, and batches) as the `eucalyptus-mcp` binary. Its surfaces are `engine_*` (status and the module catalogue from `euc_knowledge`, which reads each spec's title, layer, crates, phase, every Done paragraph of the Implementation status (the `**Done.**` one and each labelled `**Done (…).**` one, in order, a labelled one as `label: text`), the Still to do paragraph and section headings from `docs/game-engine/modules/`; the studio's Engine page uses the same reader), `asset_*` (list, inspect, a PNG preview the model can see, and cooks, cache stats and validation through the asset pipeline; [asset-pipeline](../assets/asset-pipeline.md)), in-process `session_*` and `ecs_*` sessions that start paused and step on request (EMCP-D6), whose component types are serde types or, with `ComponentType::reflect`, types that derive `Reflect` (ECS-07), `kernel_*` over each session's headless kernel app (status, job stats, latency markers, plugins, pause, step ticks or frames, tick rate and time scale; [runtime-kernel](../core/runtime-kernel.md#agent-surface)), `mem_*`, diagnostics' own surface registered here, over the server process's memory (budget report, top tags, pressure, and leak sampling with marks and diffs; [memory](../core/memory.md#agent-surface)), `physics_*`, physics' own surface registered here, over a session's physics world (stats, a raycast, a dump of every body, and test bodies; [physics](../simulation/physics.md)), `vehicles_*`, vehicles' own surface registered here, over a session's vehicles (spawn, drive, telemetry, tuning, damage, predicted paths and standard manoeuvres; [vehicles](../simulation/vehicles.md#agent-surface)), `env_*`, time and weather's own surface registered here, over a session's clock, weather, wind and wetness, with fast-forward to a game time ([time-weather](../world/time-weather.md#agent-surface)), `world_*`, world partition's own surface registered here, over a session's streamed world: a generated world, driven sources, pinned regions, data layers, cells, streaming stats and the timeline ([world-partition](../world/world-partition.md#agent-surface)), `light_*` over a session's lights, a tier's shadow and GI settings and lighting pass timings ([lighting-gi](../rendering/lighting-gi.md)), `mat_*` over the standard materials and a project's `content/materials/` (parameters, instance writes, graph compiles with errors by node and pin, permutation counts; [materials-shaders](../rendering/materials-shaders.md#agent-surface)), `vfx_*` over effects, their admission and budgets in a session and debug-view captures ([vfx](../rendering/vfx.md#agent-surface)), `post_*` over a profile's post stack and post's pass timings, exposure and stage captures for a built-in scene ([post-upscaling](../rendering/post-upscaling.md#agent-surface)), `gameplay_*` over a project's movement params and scenario assets, with headless scenario runs ([gameplay-framework](../gameplay/gameplay-framework.md#agent-surface)), `audio_*` over a headless audio engine of the server's own (banks, posts, stops, parameters, voices, stats, WAV captures and golden compares; [audio-engine](../audio/audio-engine.md#agent-surface)), `script_*` over a project's visual-script graphs (compiles with diagnostics by site, and hot reload into a script host of the server's own; [scripting](../gameplay/scripting.md#agent-surface)), `ui_*` over the engine's sample menu and HUD (a tree dump, focus, menu key presses through the player's input bridge, and text; [ui-runtime](../gameplay/ui-runtime.md#agent-surface)), `tasks_*` over the shared task board, and `games_questions`, `games_plan` and `games_create`, which make a new game from the answers in `docs/game-engine/new-game.ron` through `euc_knowledge::new_game` (the studio's New game page uses the same code). A new game is a plugin crate with a program named after its folder (`src/main.rs`). Run with no flags, the program opens the game's window through the engine's game client (`euc_client`, [runtime-kernel](../core/runtime-kernel.md#game-client)), which shows an empty lit scene (`EmptyScene`) until the game draws its own, and takes `--size`, `--silent` and `--shot PATH`. It names its content through `euc_client::content_source`: `content/` under cargo, the cook's `content.mpak` when packaged, or what `<CRATE>_CONTENT` names. It takes the studio's Play through `euc_kernel::pie::PieGame`: Standalone opens the same window, and Simulate steps the plugin's app with no window, which Play pauses, steps and stops. `new_game::refresh_readme` drops the new game's README lines that say it has no gameplay code or that its design is all Open once it has code (more than the plugin and program the flow wrote) or a Decided note, and `xtask check-settings` reports a README that still has them. A server grants every permission or runs `--read-only`. `serve_registry` adds the `editor` namespace: `editor_status` always, and while a person's studio serves the project (editor-shell's `editor.agent.serve`), the studio's own `editor_*` tools, and the `collab` namespace with the studio's `collab_*` tools (version-control status, locks, changelists, checks and review comments; [collaboration](https://github.com/olliechap/eucalyptus-studio/blob/main/docs/game-engine/modules/editor/collaboration.md#agent-surface)), called through a file mailbox in `.eucalyptus/studio/` with a heartbeat, a call timeout (`mcp.studio_call_timeout_ms`) and clean errors when no studio is open (EMCP-D12, [Serving a running studio](#serving-a-running-studio)). The server tells its client when those tools come and go (`notifications/tools/list_changed`), shows the person which agents are connected, never lets a client call itself `studio`, sends a capture's PNG as image content, and offers `placement`, `dressing` and `lighting` prompts for agent-orchestration's content agents. Claude Code connects through the shipped `.mcp.json`; `eucalyptus-mcp setup` prints the config for Codex CLI, Gemini CLI, Cursor and VS Code. Tool names use underscores (EMCP-D9). `euc_knowledge` also holds a plain-text doc and symbol index with substring search and context packs, which no tool serves yet. Setup and the tool list are in [docs/agents.md](../../../agents.md).

**Done (2D new games).** `games_create` writes a 2D game's program on the 2D path: a game made with `r.pipeline` `forward2d` opens `ClientDesc::new(..).two_d()` with the `EmptyCanvas` starter scene, and its README says so; 3D games keep the empty lit scene.

**Done (the engine's tools in a game's repository, MCP-20, done).** `games_create` writes the repository's `.mcp.json`, which runs `eucalyptus-mcp` from `.eucalyptus/mcp/<rev>/bin/` (`serve --root .`), and the README says how to install it from the pinned commit with `cargo install` and again when the commit moves. The repository also takes the commit's `clippy.toml` and `rustfmt.toml`. It also gets a `CLAUDE.md` that points agents at the engine's game guide (`docs/guide/`) at the pinned commit, and the commit's `make-a-game` skill when it has one; a starter's files that are not text, such as an example's font, are copied byte for byte (MCP-43, done). A server whose root has no module specs checks session settings against the engine's built-in settings.

**Built (settings tools in a game's own repository, MCP-19, done).** The `settings_*` tools find a game by its `game.ron` too: a project root whose `game.ron` names an `engine` is that game, and its values are saved in the root's `config/`; `engine/games/<game>/` still holds in-workspace games. A root with no `docs/game-engine/modules/` takes the engine's settings files built into the server (`euc_settings::engine_catalogue`), which are the declarations of the commit the server was built at.

**Done (new games as their own repositories, MCP-17, done).** `games_create` makes a game as its own repository, as [docs/games.md](../../../games.md) describes, through `NewGame::create_repository` in `euc_knowledge` and `euc_engine_mcp::create_game` with `GameTarget::Repository`. The repository's root is the game crate's folder as before (`src/lib.rs`, `src/main.rs`, `game.ron`, `config/`, `content/`, `docs/` with `engine-improvements.md`, `README.md`). Its `Cargo.toml` is also the workspace (resolver 3): the package fields the engine's workspace gave the crate are written out (version, the engine's edition and Rust version, `publish = false`), and `[workspace.dependencies]` names every engine crate the game uses by `git` and one full commit `rev`. Lines the engine's own `[workspace.dependencies]` give `default-features = false` (such as `euc_audio`, `euc_audio_codec`, `euc_asset_pipeline`) keep it, so a member can leave the defaults out as in the engine's workspace. Beside it are the engine's `rust-toolchain.toml` and edition, read from the pinned commit with `git show` rather than the working tree (a commit the checkout does not have is refused: fetch it first), the engine's `engine/Cargo.lock` only when that commit has one (the engine commits it from BUILD-17 on, so a new game starts from the versions the engine's checks ran and its first build trims the lock to what it uses; a commit from before that has none, and the first build resolves its own; the README says to commit the lock that build writes), `.cargo/config.toml` with `git-fetch-with-cli`, and `.gitignore` (`/target`, `/.eucalyptus/`). The README's Building section gives BUILD-15's prerequisites. `game.ron` records the engine in `engine: Some((git: ..., rev: ...))`, left out for a game in the engine's workspace. The tool's `repository` is an absolute folder that does not exist or is empty and is outside the engine checkout and its worktrees (default: a folder named after the game beside the main checkout, found through `git rev-parse --git-common-dir`, so a worktree's default is the same). `engine_rev` is a full commit and is the caller's to check (default: the commit the checkout is on, which must be on a remote-tracking branch, or the tool refuses and says to push or name a pushed commit). `engine_git` defaults to `ENGINE_GIT` and must be an `https`, `http`, `ssh`, `git` or `file` URL (schemes compared in any case) with no password, no user at all for http(s), no query or fragment, and no quote, backslash, space or control character; scp-style `git@host:path` is refused because Cargo cannot fetch it (write `ssh://git@host/path`). `games_plan` takes the same arguments, lists the repository's files and tasks, names the engine commit, and is blocked by whatever `games_create` would refuse. `in_workspace: true` keeps the old mode, `engine/games/<slug>/` added to the engine's workspace, for the engine's own tests, and takes none of the repository arguments. The starter tasks go on the new repository's own board (`.eucalyptus/` in it), with intents and write-sets relative to its root. Both tools are at version 2. The studio follows in its own repository: its New game page passes a `GameTarget`; its project model, which scans `engine/games/`, needs to find games by their `game.ron` and `engine` field instead; `Created.files` are relative to the repository in repository mode; the program is named by the slug, so a `repository` folder named otherwise must not be used to find it; and the starter tasks are on the game's board, not the project's.

**Done (starter templates with code, MCP-18, done).** A template in `docs/game-engine/new-game.ron` with a `source` has starter code: a game-shaped crate in a repository of its own, named by its URL, its commit and the engine commit that commit pins, and tested by its own checks there. The first, `2d_top_down`, lives in `olliechap/eucalyptus-2d-starter`: a walker (`euc_gameplay_topdown::Walker`) on a map made from a seed through `euc_tilemap`'s `CollisionWorld`, drawn on the pixel canvas with a follow camera, with one `Sim` per run owned by the plugin, which Play's Simulate and the window both run. `games_create` fetches the starter by commit into a bare cache, `.eucalyptus/templates/<id>.git`, only when that commit is missing, with `GIT_TERMINAL_PROMPT=0`, a timeout and no token; `games_plan` never fetches. A game gets the starter's `Cargo.toml`, `src/`, `tests/`, `examples/` and `content/`, with the placeholders filled by `fill_template` (`template_placeholders`: the upper-case package name, the plugin type, the package name, the program name and the `"Template Game Name"` literal, written with `{:?}`), and the starter manifest's `[workspace]`, `[patch]` and `[profile]` tables stripped. By default it is pinned to the engine commit the starter pins; an `engine_rev` that does not descend from it is refused, and a newer one warns. At that commit, from the engine's own repository, it gets the starter's `Cargo.lock` with the game's crate name; otherwise the engine's. `pin_manifest` re-pins the manifest for a repository, an engine line leaving defaults out when the engine's or the starter's line does and keeping the starter's `features`. `game.ron` records `template_source`. `template_git` (`https`, or `file://` for a local clone) and `template_rev` read another starter, for trying a branch or working offline. A name whose crate starts with `template_` is refused. `euc_client`'s workspace line is lean, so a game made without starter code gets `euc_client = { workspace = true, features = ["default"] }` and the same features as before. `check-settings` checks a template's source formats with no network (`https` with no user or port, full commit ids), its settings, and a key both it and an answer that can pick it set. `LEAN` rows for `euc_gameplay_topdown` and `euc_tilemap` guard what a 2D game builds on; the engine's CI does not build the starter. A game fresh from a starter has no code of its own until a `src/` file differs from the starter's at its commit. **Done (starter check and bump, MCP-21, done).** `xtask starter-check <id>` fetches a starter at its recorded commit through the cache, patches every engine crate to the working tree, starts from the engine's lock, and runs the tests, clippy, `--shot` and the `euc_client` `LEAN` tree check; `--template-git` and `--template-rev` check another starter, and `--skip-offline` skips one that cannot be fetched, as the nightly pipeline's entry does. `docs/starters.md` has the check and the bump procedure. **Done (the starter in a browser, MCP-34, done).** The check folder gets the template's live settings in `config/`, as a new game does. `xtask starter-check <id> --web` then cooks the starter's `content/` with the working tree's release cook for `pc-client` (an empty folder cooks to an empty package; a browser build always fetches `content.mpak`, IO-16), builds the starter with `xtask web --content` and plays it with the browser smoke, every cargo command in the check's target folder with no credential prompt (`web::Args::cargo_env`). The starter's "Play it in a browser" README section is written in the build spec for a person to publish with the next bump.

**Done (capability tokens, MCP-02).** `euc_agent_surface::token` has ed25519-signed tokens: the claims (token id, task, caller, scopes as a bitset, quotas, issued and expires) in a fixed little-endian layout, signed under a domain tag and written as `euct1.` and base64url. This is a hand-written layout, not postcard, so the L0 crate gains only `ed25519-dalek`. A `Registry` given a `TokenVerifier` runs a call only under a presented token whose signature checks, that has not expired, whose scopes and the server's grants both allow the tool, and that is within its quotas: calls in the current minute, image bytes returned, and time in session and world calls (a stand-in for session CPU until sessions run in their own processes). Refusals are `ToolError::Unauthorized` or `QuotaExceeded` (with a retry time for the per-minute quota), audited once with the token id. `eucalyptus-mcp serve --task ID [--grant ...]` is the dev issuer: a key made per run and held in memory, one token for the task; `--token-key` and `--token`, or `initialize`'s `_meta` `eucalyptus/token`, take a token from another issuer. Without these flags a server keeps its grants (`--read-only` or everything, EMCP-D10). Bound workspaces, session ids and renewal are still to do.

**Done (signed audit segments, MCP-03).** The audit log is hash-chained (EMCP-D5): each entry carries `seq` and `prev`, the blake3 hash of the line before it. Each segment opens with a header line (first seq, the previous segment's last-line hash, the opener's key). A segment rolls at `mcp.audit_segment_mb` or `mcp.audit_segment_s` and ends with a seal line: the blake3 hash of the segment's bytes, signed with ed25519 by the sealing server's key, which is named in the seal. `mcp.audit_keep_segments` closed segments are kept, and the live segment is synced to disk at most every `mcp.audit_fsync_ms`. Several servers append under a lock file, each with a key made per run. `AuditLog::verify` (and `eucalyptus-mcp audit-verify`) reports broken links, sequence gaps, segment gaps, unsealed or changed closed segments, and seals by a key other than the one asked for. Segments stay JSON Lines rather than the spec's postcard `.mlog`, so the studio and older files read as before; files from before chaining are legacy segments. An entry's tool name, client and token id are cut to 256 bytes, and an unknown tool name counts against a token's calls a minute. Still open: lines deleted from the end of the live segment are found only after it is sealed; the per-run seal keys are not yet recorded anywhere trusted (the provenance index); and an old segment is dropped without being exported.

**Done (URL credentials redacted, MCP-25, done).** An audit entry records every URL in a call's string arguments, at any depth, and in its error text, with its userinfo replaced by `REDACTED`, so a credential a tool refuses (such as `games_create`'s `engine_git`) never lands in `.eucalyptus/audit.jsonl`. Since DIAG-16 (done) `redact_urls` is `euc_redact`'s one rule, the one diagnostics' capture log and crash messages use (an optional peer edge under `host`): a glued scheme (`-https://u:p@db`), a password with a raw `/`, `?` or `#`, and a scheme-less `user:pw@host` go too.

**Done (`#[agent_tool]`, MCP-01).** `euc_agent_surface_macros` (L0, re-exported as `euc_agent_surface::agent_tool`) declares a tool as an annotated function or method: `#[agent_tool(name = "engine_modules", title = "List engine modules", permission = CatalogueRead, version = 1)]` above a doc-commented `fn(&self, [ctx: &CallContext,] args: T) -> Result<impl Into<ToolOutput>, ToolError>`. It adds `<fn>_tool() -> ToolDesc` (the doc comment as the description, the input schema from `T`'s reflection) and `<fn>_call(args, ctx)`, which reads the call's JSON into `T`; the surface's `tools` and `call` list them. `input_schema` maps a reflected struct's fields (`bool`, `String`, signed and unsigned integers, floats, `Option`, `Vec`, fixed arrays) with each field's doc comment as its description; a field is required unless it is an `Option` or `#[reflect(default)]`, and `unsupported_fields` lists fields of other types. `ToolDesc` gains `version` (1 unless set); it is not yet sent to clients. Mistakes are compile errors that name the problem (no doc comment, a bad name, an unknown permission or option, a version of 0, an `async` or generic function, wrong parameters or return type, an argument type that is not reflected). The `engine_*` tools are ported with names, descriptions and schemas unchanged; the other surfaces still write their schemas by hand, for their owners to port.

**Done (streamable HTTP, MCP-04).** `eucalyptus-mcp serve --http [ADDR]` serves the same registry over MCP streamable HTTP at `/mcp`, on `ADDR` or `mcp.http_bind`, hand-written on `std::net` (the workspace has no HTTP dependency). An `initialize` POST makes a registry for a new session and returns an `Mcp-Session-Id`; later POSTs carry it (missing: 400, unknown or ended: 404) and get `application/json` replies, or 202 for notifications. `DELETE` ends a session; `GET` is 405, as the server sends nothing of its own over HTTP, so there is no `list_changed` notice for HTTP clients. Each session has its own registry and takes one `initialize`: another inside it, or one inside a batch, is refused. Who presents a token is `HttpAuth`, which follows from the flags and not from the address:

| Started with | Who presents a token | Who checks it | An address that is not loopback |
|---|---|---|---|
| no token flags | nobody | nothing | refused |
| `--task ID` | the server, the run's one token | the registry | refused |
| `--token-key K --token T` | the server, the operator's token | the registry | refused |
| `--token-key K` | each client, its own, as `Authorization: Bearer` on `initialize` | `HttpServer` before it reads the body, then the registry on every call | allowed |

In the first three (`HttpAuth::Local`) anyone who can reach the port has the server's grants, so the server binds only loopback and answers only requests whose `Host` and `Origin` name this machine (403). A bind check cannot see a forward (`ssh -R`, `socat`, a container port mapping) that delivers other machines' connections to loopback: never forward a server in these modes. In the fourth (`HttpAuth::ClientToken`) an `initialize` without a token whose signature and time check gets 401, with the same body for every cause, before a registry is made or a session slot taken; the server never presents a token for a client and never serves a registry that does not check the client's token (500). A session is bound to its token: a token in `_meta` is ignored over HTTP (it stays for stdio), a `Bearer` header on a later request must be the same token (401), the registry checks expiry, scopes and quotas on every call, the session ends when the token expires, and one token holds at most 4 sessions (429). After a checked `initialize` the 128-bit session id stands for the client; the sessions map is keyed by a hash of it. For use from another machine, run with `--token-key` and no `--token`, preferably on loopback behind a tunnel.

Limits: a request's head is read through a limit (8 KiB a line, 64 KiB in all, 431) and its body only after the head is accepted, 64 KiB with no session and 8 MiB inside one (413); reading a request must end within 30 s of the connection (408), and writing its reply within 30 s of the reply being ready, so a call's own time is never charged to the client; a request refused on its head gets its whole reply, after which up to 64 KiB of its body is read and thrown away within 2 s before the connection closes, since closing with bytes unread resets the connection and can lose the reply (a refused request whose body is over 64 KiB can still lose its reply to a reset); at most 32 sessions are open (503), and one idle for `mcp.http_session_idle_s` (live, an hour) is ended, after which its id answers 404 and the client initializes again. An unsupported `MCP-Protocol-Version` is 400.

This server has no TLS. On an address other than loopback, the client's token and every session id cross the network in clear: anyone on the path can take the token and use it, against any server that trusts its key, until it expires (`mcp.token_ttl_s`). Use a tunnel you set up (SSH or WireGuard) to a loopback bind with `--token-key`. Bind beyond loopback only on a network you trust, with a short token lifetime. Every call runs on the thread that serves, one at a time, while each connection's request is read and its reply written on a reader thread of its own (MCP-29). At most 64 connections are open, at most 16 from one address (an IPv6 address counts by its /64), and the last 8 places only go to an address that holds none; a connection beyond these reads 503 with `Retry-After`. A request's head must arrive within 10 s of the connection, the whole request within 30 s. A client that trickles its bytes holds only its reader, but it still holds it: four addresses trickling heads keep every other address down to the 8 kept places, and many addresses can hold all 64, ten seconds a connection. Behind a tunnel every client has the tunnel's address and shares its 16. Each reader holds its request's body until it is answered, so up to 64 × 8 MiB (512 MiB) from clients that hold sessions, and 4 MiB from clients that do not. Heads, the token check included, are decided on the serving thread, so a call that runs long delays every other request.

**Done (one quota count per token over HTTP, MCP-27).** A token's quota use is kept in a `TokenLedger` (`euc_agent_surface`): a registry has one of its own unless `Registry::with_token_ledger` shares one. `eucalyptus-mcp` makes one ledger for the run and gives it to every registry, so a token's calls a minute, image bytes and session time are one count across every HTTP session that uses it, and DELETE plus a new `initialize` gives nothing back. The per-minute count is checked and raised in one hold of the ledger's lock; image bytes and session time are checked before a call and counted after it. `--task` issues its token once for the run, and every session runs under it, so a `--task` server serves for one token lifetime (`mcp.token_ttl_s`, an hour by default): after that every call is refused as expired, and the server is restarted, or started with `--token-key` for longer use. Use is kept in memory, so a restarted server starts every token from zero.

**Done (sync lane, MCP-05).** `SyncLane<W>` queues world-touching calls as closures over `&mut W`, from any thread through a `SyncHandle` (`submit` returns a `SyncTicket`; `call` waits with a timeout). `SyncLane::install` adds a callback at the kernel's new `FramePhase::AgentSync` (after `NetSend`, before `Extract`), the only place those calls then run. A drain runs calls in arrival order while the budget (`mcp.sync_budget_us`, through `SyncLane::for_project`) lasts, and always at least one, and reports what ran, what waits for the next frame and what was abandoned: a call whose ticket was dropped or timed out is skipped, never run late. The queue is a mutex around a `VecDeque`, so there is no loom model. In-process headless sessions stay off the lane, since they are paused between steps (invariant 1); no surface in this repository serves a live world yet, so the studio's own frame loop is the first user to adopt it.

**Done (host feature, protected-file review).** `euc_agent_surface` without features is what a module needs to implement a surface: the `AgentSurface` trait, `ToolDesc`, `ToolError`, `Permission`, `Grants`, `CallContext`, `Args`, schema validation and `#[agent_tool]`, depending on `serde`, `serde_json`, `thiserror`, `euc_reflect` (input schemas from reflection) and `euc_agent_surface_macros`. Its `host` feature adds the `Registry`, capability tokens and the audit log, with `blake3` and `ed25519-dalek`; only hosts turn it on (`euc_engine_mcp`, and `euc_verify` for scenarios), so a module's surface, like diagnostics' `mem_*`, carries neither the token crypto nor the audit chain. EMCP-D1 still names serde, serde_json and thiserror alone; the `euc_reflect` edge was ratified in the same review.

**Done (agent code check, MCP-16).** `xtask check-deps` enforces that shipping and server builds carry no agent code: a crate below L6 may depend on `euc_agent_surface` only optionally, turned on by its `tools` feature alone. Every crate complied when it was added.

**Where module surfaces live (protected-file review, 2026-10-23).** A module's agent surface lives in its own crate behind a `tools` feature, over `euc_agent_surface` without `host`, and `euc_engine_mcp` only registers it; this crate hosts only cross-module tools (`engine_*`, `session_*`, `tasks_*`, `games_*`, the studio and `probe`). Diagnostics' `mem_*` was the first surface built that way, the asset pipeline's `asset_*` the second (APIPE-13; this crate lends it the renderer's CPU mesh preview), IO's `io_*` the third (IO-11), packaging's `package_*` the fourth (PKG-12), post's `post_*` the fifth (POST-13), and UI's `ui_*`, scripting's `script_*` and gameplay's `gameplay_*` after them (UI-14, SCRIPT-12, GAME-25), then audio's `audio_*` (AUD-11) materials' `mat_*` (MAT-14) and player settings' `settings_*` (SET-10), both reading settings through reflection's files reader (REFL-09). Surfaces that work on a headless session reach it through `euc_agent_surface::session` (MCP-15): this crate's `SessionStore` implements `SessionAccess` and hands it to the surface when it registers it, and the surface works on a session through `SessionMut` (its clock, and a typed part map holding its `World`, its kernel and per-session tool state), so a dedicated server can host it without linking this crate. Physics' `physics_*` is the first (PHYS-15), then lighting's `light_*` (LGT-13), VFX's `vfx_*` (VFX-16), input's `input_*` (INPUT-14), navigation's `nav_*` in `euc_nav_build` beside the bake it runs (NAV-13), behaviour's `ai_*` (BEH-19), animation's `anim_*` (ANIM-15), vehicles' `vehicles_*` (VEH-11) and the kernel's `kernel_*` (KERN-14; the host returns each session's `SessionKernel` as a part). ECS's `ecs_*` moved last (ECS-15), over ECS's peer edge to `euc_agent_surface` in `engine/layers.ron`; this crate hands it its sessions' component types.

**Done (contract tests and catalogue export, MCP-09, done).** `ToolDesc` carries `examples` (`ToolExample { title, args }`), added with `.example(title, json)`, or `example = "<JSON>"` on `#[agent_tool]`, which may repeat. `check_contract` checks a tool's examples against its input schema; a tool with a required argument and no example fails, and a tool whose arguments are all optional is checked with the empty call (`contract_examples`). `euc_engine_mcp`'s `tests/contract.rs` runs it on every tool the server serves (every tool the server serves keeps its contract), with a `WAIVED` list that must name real tools with a reason, and fails a waiver that is no longer needed. `Registry::export_catalogue` and `eucalyptus-mcp catalogue [--out FILE]` write `{engine_build, namespaces: [{name, summary, tools: [{name, title, summary, permission, version, input, examples}]}]}`, sorted and without a time, so the same catalogue exports the same bytes; the studio's `editor_*` tools come and go with a studio and are left out. `surface_describe` and `surface_search` show the examples. The examples are checked, not run: running them in a fresh session and checking output schemas is verification's `surface-contract` gate, and the export is written by `eucalyptus-mcp` rather than an `xtask surface-export`, since `xtask` does not build the server.

**Done (typed client, MCP-08, done).** `euc_engine_mcp_client` (L6) gives Rust code typed calls: `Client::new(transport)`, a method per namespace and on it one per tool taking that tool's argument struct from `args` (`client.kernel().step_ticks(&args::KernelStepTicksArgs { session, count })`), returning the tool's JSON; `Client::call` reaches a tool by name. Its `build.rs` generates them from `catalogue.json`, the committed output of `eucalyptus-mcp catalogue` (the spec does not ask for generated code to be committed, so only the catalogue is); a test fails when the file no longer matches the server, and says the command that refreshes it. Schema types map to Rust (string, bool, `f64`, `u64` or `i64`, fixed arrays up to 4, `Vec`, and `serde_json::Value` for objects and unions); optional arguments are `Option`s left out when `None`. Transports: `InProcess` calls a `Registry` through its own validation and audit path; `Stdio` speaks MCP over a pipe pair or a spawned `eucalyptus-mcp serve`, killed when dropped; `Http` speaks streamable HTTP in an `Mcp-Session-Id` session and ends it with a `DELETE` when dropped, since the server holds at most 32; the wire transports wait at most 60 s for a socket (stdio pipes have no timeout). A tool's refusal is `ClientError::Tool` with the tool's message on every transport, an unknown tool included. `tests/parity.rs` runs one typed script (discovery, the board, a session's world and clock, refusals) over all three and gets equal results.

**Done (bot observation, VER-11, done).** The sandbox setup adds `Pawn { player, speed }` and `Objective { id, done, target, reachable }`, and a `pawn_move` system before `motion` that sets a pawn's velocity along world X and Z from its player's `sandbox.move` frame for the tick (the one injected for it, else the latest before it); a `SessionTick` resource carries the tick into the world's systems. `session_observe` is the read-only per-player view the interface request asks for: the player's pawn pose and velocity, the named entities in `radius` (default 50 m, nearest first, at most `limit`, default 8, at most 64) and the objectives sorted by id; with `oracle` it adds fall state, ground, kill-Z, bounds and nearby bodies' speeds and energies for detectors. The sandbox has no ground, gravity or mass, so those are fixed (on the ground, in bounds, one kilogram). HUD state is not in it yet. Tests: `a_pawn_moves_with_its_players_input_and_observes_the_world`, `a_restore_puts_the_pawn_back_and_input_follows_the_tick`. `bench_capture_1080p` now records under the name its budget row's baseline has, `euc_agent_surface::bench_capture_1080p`.

**Done (networked sessions, MCP-10, done).** `netsim_open` (`net.simulate`) opens a server and 1 to 32 clients on `LoopbackNet` in one process, each client behind its own seeded `NetConditioner`, on one simulated 60 Hz clock: `euc_gameplay_net`'s harness scene with the production transport, replication, netcode and gameplay-net plugins, every client connected, synced and predicting its pawn at tick 0. The result names the scene (`harness:course`, `harness:hitreg`). `session_step`, `session_call_log` and `session_close` work on it; `netsim_stats` and `netsim_observe` (`world.read`) read each side's net stats, pawns and state hash; `netsim_link_set`, `netsim_disconnect`, `netsim_reconnect` and `netsim_run_until` (`net.simulate`) change the links, drop and return a client, and step to a condition. Every result has a state hash per side, and the call log (open arguments, each changing call at its tick) replays to the same hashes in this process, a fresh one, or the host from a child's log. `session_snapshot` and `session_restore` refuse a networked session and point at call-log replay (MCP-24). No argument is an address, port or host. Bounds are checked before anything is built (latency 0 to 1,000 ms, jitter at most latency, loss and reorder 0 to 50%, 60 Hz, 2 sessions a server, 36,000 ticks a call), a stepping call stops at 30 s of wall time (`mcp.netsim_call_budget_s`, MCP-40, done) with `truncated`, a reconnect too, which the next `netsim_reconnect` for that client resumes from where its call log says it stopped (MCP-36, done), and a replayed call runs with no wall budget, bounded by its logged ticks alone, so a slow host replays to the same tick (MCP-37, done), also in the child that `eucalyptus-mcp replay --plugin` runs a networked log in, whose calls go to it marked as replayed and which opens with the logged arguments (MCP-40, done), and on a server with process sessions a networked session runs in a child by default. The server's tick time is the server `App`'s frame alone, reported with `judged: false`. Not built: a game plugin's scene, bots, `Session` settings on a networked session, snapshots (MCP-24).

**Done (networked sessions over real UDP, MCP-23, done).** `netsim_open` with `transport: "udp"` on `eucalyptus-mcp serve` runs the server and each of 1 to 32 clients as its own `eucalyptus-session` child over real UDP on 127.0.0.1 (ports from the OS, never named; the mode chosen by the child's first stdin line, which carries a 32-byte session key from the OS and is the key's only channel). The session free-runs at 60 Hz on the wall clock: `session_step(n)` waits for n server ticks (at most `mcp.netsim_udp_call_wait_s`), `netsim_run_until` is checked on every tick in the child that owns the view, and every result says `clock: "wall"` with hashes marked `deterministic: false` and the tick each was taken at. The scene may be `harness:soak` (`euc_verify_scenes`). `netsim_stats` adds the server's socket and kernel drops (summed and per IO thread) and each client's. Opening past `mcp.netsim_udp_open_budget_s`, closing, a dead child and a dropped or killed host all leave no child; `replay_calls`, snapshots, `in_process` and any address or port argument are refused; one UDP session a server. The launcher and the UDP session's host side live in `euc_verify_scenes` (`process`, `udp`), shared with the net soak; this crate keeps the tools, settings, permissions, audit and call log (PR 2a). `net-soak` runs the 16-client soak over the same runtime with a host probe, convergence, a flooder and its own deadline and stop flag, and `gate.net_soak_udp` runs it nightly (PR 2b). Since PR 2b every child's first answer carries its build, and a UDP session refuses a child of another build (`UdpError::Identity`, through `tool_error`), MCP's own `netsim_open` too: a behaviour change, so a release `eucalyptus-mcp` built alone (`--bin eucalyptus-mcp`) after a gate run refuses the `eucalyptus-session` the gate built beside it until both are built from one tree. The thread reading a child's stdout holds at most 1,024 lines and 64 MiB unread, and a child past that, or past a 4 MiB line, is killed by the next call (#465 F1). A game's own `println!` in a child counts toward that bound: at the soak scene's rate a child left idle for about 17 s with nothing reading it is killed at the next call.

**Done (process sessions and warm pools, MCP-06, done).** `session_open` with `mode: "process"` runs the session's world in a child `eucalyptus-session` process, built beside `eucalyptus-mcp`; its id starts with `p`, and every tool that names a session is forwarded to the child as one JSON line, so `ecs_*`, `kernel_*`, `input_*` (input injection) and the other session surfaces work on it unchanged, behind the server's own permission check and audit. `plugin` names a game plugin library (cdylib) the child's world loads through `euc_script`; a plugin runs only in a process session. The child is a separate binary because it keeps the system allocator: `eucalyptus-mcp` counts allocations with `euc_memory`'s, which lays out large blocks its own way, and a plugin library allocates with its own. A game's panic, a wall time past `wall_s` (`mcp.session_default_wall_s`) or memory past `memory_mb` (`mcp.session_default_memory_mb`; resident memory, which the server and child read on Linux only) ends that session alone with a message saying why, and later calls on it say the same. The server keeps `mcp.session_pool_size` warm children per plugin and memory limit, started as sessions open; a closed session's child goes back to the front of its pool for the next session. The server keeps pools for at most four plugin and memory limit pairs (`MAX_POOL_KEYS`): opening with a fifth pair stops the children of the pair used longest ago. Process sessions count against the same cap of 8 open sessions as sessions in the server's own process. Every tool call first stops the process sessions whose wall time has passed, so an idle session does not keep its child or its place. A plugin library must be a file inside the project folder once links and `..` are resolved. Children run their jobs on `mcp.deterministic_workers` workers; in-process sessions stay on the server's thread. The server kills every child when its registry drops, and a child exits when its stdin closes, so none outlives a killed server. `serve_registry` turns process sessions on only when `eucalyptus-session` is beside the running binary (or `EUCALYPTUS_SESSION_EXE` names one), so the studio's playground and tests keep in-process sessions. `session_run_until` steps a session tick by tick until one entity's component value, or a JSON Pointer into it, equals, rises above or falls below a value, or `max_ticks` pass. Each session records the calls that changed it (world writes and session management, with the tick each ran at) through the registry's new `CallRouter`, and `session_call_log` returns them with the tick and state hash; `replay_calls` and `eucalyptus-mcp replay FILE [--plugin LIB]` run a log on a fresh session and check the ticks and hash match. A log is a file from anywhere and names the tools to run, so the command replays it under `replay_grants` alone (`session.manage`, `world.read`, `world.write` and `catalogue.read`, plus `net.simulate` for a networked session's log), and only `session_open` or `netsim_open` may open the replayed session. Not built: a session's own config file (`SessionCfg`), `ProcessGpu`, a CPU-time limit, memory limits off Linux, and pre-starting pools before the first session opens.

**Done (resource store, MCP-07, done).** Every tool result is held to `mcp.inline_result_max_bytes` inline, counting its JSON text and the base64 of the images sent whole. A larger value goes to a resource store (`euc_agent_surface::Resources`), named `euc://result/<hash>` by the blake3 of its bytes, and the call returns `{stored, resource, mimeType, bytes, preview, hint}` with a `resource_link` (a line of text before 2025-06-18). A larger image goes in as `euc://image/<hash>` and the result carries a PNG thumbnail that fits, at most 256 px a side. The server answers `resources/list` (pages of 50 by `cursor`), `resources/read` and `resources/templates/list`, and `resource_list` (`offset`, `limit`, `total`, the store's use against its cap) and `resource_read` (pages of at most half the inline limit, ending on a character boundary for text, with `next_offset`) serve models whose harness shows no resources. Each registry from `engine_registry` gets a store of its own in `.eucalyptus/resources/<pid>-<n>/`, emptied when opened and removed when the server ends (directories older than a day are swept); it holds at most `mcp.resource_store_max_mb` and drops the least recently stored or read resources past it. Both settings are live, from `config/engine-mcp.ron`. `bench_capture_1080p` reads a 1080p frame back from the renderer, encodes a PNG and stores it (about 14 ms on the CI container). Tests: `large_result_becomes_resource`, `resource_read_pages_reassemble_the_result`, `resource_lists_page_by_cursor_and_offset`, `a_large_image_is_stored_with_a_thumbnail_inline`, and the store's own cap, dedup and disk tests.

**Done (session settings, MCP-22, done).** `session_open` takes `settings`, a session's `Session` settings by key, checked against the project's catalogue as REFL-10 says: each must be a `Session` setting the engine reads (`live`), with a value its kind takes, and a refusal names every key and opens nothing. `session_set` changes one in an open session, except a `restart` one, which keeps its value; `session_get` returns them. They are never saved, and a module's surface reads them as the session's `SessionValues`. Process sessions get the same: the host checks them before it takes a child and the child opens with them. The studio's Play passing the same map is the studio's (SHELL-05).

**Done (bounded client replies, MCP-32, done).** The typed client refuses a reply over 64 MiB with `ClientError::Protocol`, bounds a whole HTTP reply by its 60 s timeout rather than each read, and connects with a timeout. So a tool call over HTTP whose reply takes longer than 60 s in all fails even if bytes keep coming (before, only a 60 s gap between bytes failed), and a name that resolves to several addresses tries each with the full timeout.

**Done (session ids outside the closure, MCP-26, done).** `SessionAccess::ids` fails fast inside `with_session` instead of deadlocking, and a read-only part says so when written.

**Done (sync lane claims, MCP-28, done).** A call the sync lane has started reports its real outcome (up to `mcp.sync_claimed_timeout_ms` since MCP-33, past which it is `outcome_unknown`), so a timed-out retry cannot apply a call twice, and calls whose callers gave up no longer pile up while no frame runs.

**Done (server-wide child budget, MCP-30, done).** Session children count against one server-wide budget of 64 shared by every HTTP session's registry, with warm children kept out of the places live and UDP sessions need; the 8-session cap is per registry, and the docs say so.

**Done (HTTP readers off the serving thread, MCP-29, done).** Each connection is read and answered on a reader thread of its own, at most 64 open and 16 from one address, while sessions and calls stay on the serving thread; a connection's accept error no longer stops the server.

**Done (resource reads by range, MCP-31, done).** Stored results are read by range, two kinds never share a file, a live store survives another server's sweep, offsets are 64-bit, and a text page always advances.

**Done (batch 4a review follow-ups, MCP-33, done).** A caller waits for a sync-lane call a frame has started only up to `mcp.sync_claimed_timeout_ms` (default 5 minutes); past it the call is reported as "claimed, outcome unknown" with a word not to retry it, under its own error code, `outcome_unknown` (audit outcome `unknown`), not the retryable `failed`, so a world hung in a call no longer hangs its caller. The lane never runs a call twice; a caller that retries anyway may apply it twice. An integer argument's range bounds are whole numbers in the schema and the catalogue (`resource_read`'s `offset` minimum is `0`, not `0.0`).

**Done (script API and type schemas, MCP-35).** `schema_read` (`catalogue.read`) serves reflection's schema export (REFL-18) of the server's registry, `euc_script_engine_api::engine_registry()`: the engine's script API, which is the same for every session, while a session's world types stay with `ecs_*`. The surface lives in `euc_engine_mcp` (`SchemaSurface`), since the export is reflection's and the registry spans many crates. One section (`functions`, `script_types` or `types`) is read at a time in path order, filtered by a path prefix and paged (at most 200 entries), or one type is returned by its `$id`. The `euc://schema/*` resource URIs are still to do. A test reads every run of 200 entries in each section and holds the largest page to `mcp.inline_result_max_bytes`' default (32 KiB), so a full page is never moved to the resource store; today's largest pages are 8,773 bytes (`functions`, 12 entries), 2,364 (`script_types`, 6) and 4,311 (`types`, 7), and the test fails, asking for a lower page size, once the registry grows past it (MCP-41, done).

**Done (output schemas in the catalogue, MCP-38, done).** `ToolDesc::output` is a tool's optional JSON Schema for its result's value (same keywords as its input, `euc_agent_surface::validate`), set with `ToolDesc::output` and exported as the tool entry's `output` in `catalogue.json` only when declared; `euc_engine_mcp_client`'s copy is regenerated. The 117 tools whose examples run in a fresh session declare one, beside their descriptors in each surface's own crate, so verification's surface gate checks every output that runs (120 today) against it. The schemas were drafted from what each example returns: objects list their fields with types, the top level requires the fields every example returned, nested objects require none and none is closed, so a new field is not a breaking change; a list's items are typed from the elements seen. Six examples their own tools refused now run: `ai_spawn_brain` takes the built-in `example_guard`, and a `.ron` file name given as `asset` is `not_found`, not a parse error; `input_inject` names `sandbox.jump` and `sandbox.move`; `session_set` sets `gameplay.competitive`; `gameplay_run_scenario`, `mat_compile` and `narrative_run_mission` have an example each. `mcp.validate_output` (checking results at call time) is not read yet.

**Done (subscriptions, search and profiles, MCP-12, done).** *Subscriptions*: the stdio server (`McpServer::with_live_resources`) serves each task on the board as a live resource, `euc://tasks/<id>` (the task as `tasks_get` reads it, JSON; template in `resources/templates/list`), answers `resources/subscribe` and `resources/unsubscribe`, and sends `notifications/resources/updated` once per change of a subscribed task (a person's note, a state change, an approval), polling after every message and about once a second while the client is quiet (`subscriptions.rs`, at most 64 subscriptions a connection). Stored results never change, so subscribing to one is refused. A live task read, a subscription and its updates need `catalogue.read` (what `tasks_get` needs) from the connection's grants and token, are refused with JSON-RPC error `-32003` naming it, and are written to the audit log like calls (MCP-42, done). Streamable HTTP sends no messages of its own, so its sessions say `subscribe: false` and refuse it. Component-change feeds from sessions are still to do. *Search*: `euc_knowledge::search::SearchIndex` reads every `##` to `####` section of the module and build specs, every design-decision row (a first cell such as `EMCP-D7`) of the module specs, and every `pub` item declared in a crate's `src/` (read lexically, so an item of a private module is listed too); `engine_spec_search`, `engine_decision_search` and `engine_symbol_search` (`catalogue.read`, on `#[agent_tool]`) page through hits that hold every query word, scored higher in headings, ids and names, ties by path and line (README D13: lexical, no model). The index is read at the first search of a server's life and again on `refresh: true`; a game's repository with no specs searches the engine checkout the server was built from. *Profiles*: `ToolProfile { id, summary, include, exclude }` in `euc_agent_surface` names tools by name, `<namespace>_*` or `*`; `Registry::with_profiles`, `use_profile`, `listed_tools` and the discovery tool `surface_profiles`. The engine's seven from Everything needed (`core_debug`, `gameplay_debug`, `render_debug`, `netcode`, `content`, `perf`, `editor_assist`) are compiled in from `euc_engine_mcp/profiles/`; a project adds or replaces one by id with `<root>/tools/profiles/*.ron`. A client picks one with `eucalyptus/profile` in `initialize` `_meta`, or the server with `serve --profile ID` (stdio and HTTP). `tools/list` then lists that profile's tools and the `surface_*` ones; a profile shapes the list only, and grants and tokens still decide what may be called. A test checks every built-in profile's patterns name served tools. Not yet: a profile carried in a capability token for the orchestrator to attach per task, `profiles` in the catalogue export, and the `bench_list_profile` row.

**Still to do.** The typed client sending capability tokens. Token renewal and binding to a workspace and sessions; exporting dropped audit segments to the provenance index, the segment index file, and result hashes in entries. Paused sessions run on the server's thread; no live-world surface uses the sync lane yet. `ProcessGpu` and `Networked` sessions, and a session's config file. Session-scoped resource URIs (`euc://session/<id>/<kind>/<id>`) with a TTL per session, WebP thumbnails sent only to clients that declare image support, `euc://schema/*` and `euc://catalogue/*`, tool profiles carried in tokens, porting the remaining surfaces to `#[agent_tool]`, versioned schemas sent to clients, and server-sent events over HTTP. The studio runs agents' calls on its own frame within `mcp.sync_budget_us` and has yet to move to the sync lane at `AgentSync`, and PIE worlds are not served as sessions. State subscriptions to session component changes. Module surfaces outside these namespaces. No tool or studio page calls `new_game::refresh_readme` yet.

## Purpose and scope

The engine MCP is the single machine interface to Eucalyptus. Every module registers an **agent
surface** (typed commands, queries, schemas and invariants); this module collects them into one
catalogue and serves it to agents over the Model Context Protocol (MCP) and an equivalent typed
Rust/JSON-RPC API. It is how an agent "sees" and "touches" a running engine: spawn a headless
world, step ticks, query entities, inject input, capture frames, read metrics and drive the editor,
all under permission scopes and with every call written to a tamper-evident audit log.

Without it, agents can only edit source and read compiler output (D9 rejected that as "blind
changes"). With it, an agent fixing a physics bug can reproduce the bug in a deterministic headless
session, inspect the colliders involved, apply a fix, and prove it with a state hash.

**In scope**

- The `AgentSurface` trait every module implements, and the descriptor types (`ToolDesc`, `ToolCall`, `ToolResult`).
- The tool registry: namespacing, versioning, schema validation, discovery and search.
- MCP server (tools, resources, prompts) over stdio and streamable HTTP; in-process typed client.
- Safe execution of calls against live worlds (sync-point bridge into the kernel frame loop).
- `HeadlessSession`: deterministic, budgeted, isolated engine instances for agents and gates.
- Permission scopes, capability tokens, quotas, rate limits.
- Append-only, hash-chained audit log (`AuditEntry`).
- Large-payload handling (frames, snapshots, traces) as MCP resources.
- Surface contract tests and the catalogue export.
- Spec, symbol and decision search and the module catalogue (`euc_knowledge` sub-crate).
- Refusing `SideEffect::External` tools in v1; the harness does external work.

**Out of scope (owned elsewhere)**

- Deciding what agents do and issuing their tokens: [agent-orchestration](agent-orchestration.md).
- Model calls and embedding search: the agent's harness. No engine or tooling crate runs a model (README D13), so search here is lexical.
- The `DocFreshness` gate (spec-vs-code drift): [verification](verification.md), which reads this module's catalogue export.
- Gate definitions and pass/fail decisions: [verification](verification.md) (it calls tools; it does not live here).
- What each module's commands do: the owning module's doc and `agent_surface.rs`.
- JSON Schema generation itself: [reflection](../core/reflection.md) (`SchemaExport`).
- Source-code edits: agents edit files in their workspace ([agent-orchestration](agent-orchestration.md)); MCP never writes source.
- Editor UI for approvals and chat: editor-shell (studio).

## What to build

1. **`euc_agent_surface` crate**: the `AgentSurface` trait, `ToolDesc`, `ToolCall`, `ToolResult`, `ToolError`, `SideEffect`, `Permission`, `InvariantDesc` and the `#[agent_tool]` attribute macro. Depends only on `serde`, `serde_json` and `thiserror`, and sits at L0; compiled into every build, but implementations sit behind the `tools` feature (EMCP-D1).
2. **`#[agent_tool]` macro**: turns a plain Rust function with `Reflect` input/output types into a `ToolDesc` plus an erased handler, generating input/output JSON Schemas from `euc_reflect` and pulling the summary from the doc comment.
3. **Tool registry**: collects surfaces at startup through `EnginePlugin` registration, enforces unique `<namespace>.<verb>` names, semver per tool, schema hashes, and rejects surfaces whose declared side effects lack a matching permission.
4. **Call router and validator**: validates input against the schema, checks permission and quota, routes to the sync lane (world access) or async lane (no world access), enforces per-call timeouts, and validates output against the output schema in debug and CI builds.
5. **Sync-point bridge**: a kernel `FramePhase` hook (`AgentSync`, after `PostTick`, before `Extract`) that drains queued world-touching calls with exclusive world access, within a per-frame time budget.
6. **MCP protocol server**: JSON-RPC 2.0 framing; `initialize`, `tools/list`, `tools/call`, `resources/list|read|subscribe`, `prompts/list|get`, notifications, cancellation and progress. Transports: stdio (a local harness) and streamable HTTP (remote, session IDs). Track the current MCP spec revision; verify at implementation time.
7. **Typed client (`euc_engine_mcp_client`)**: Rust API generated from the catalogue (`client.ecs().query(..)`), used by verification and the editor; same validation and audit path as the wire protocol.
8. **`HeadlessSession` manager**: creates engine instances (in-process world for cheap queries, or a child `eucalyptus-mcp --headless` process for isolation) with seed, deterministic flag, tick control, memory and wall-time budgets, warm pools, and teardown.
9. **Input injection**: replay `InputFrame` streams and `InputRecorder` recordings into a session at exact ticks so bots and repros drive the game exactly like players.
10. **Capture service**: offscreen frame capture (colour, depth, motion vectors, debug views), audio capture windows, trace capture (Tracy/`tracing` export), all stored as session resources.
11. **Permission system**: scopes, capability tokens (signed, short-lived, bound to a task's harness run, workspace and session set), quotas and rate limits per token.
12. **Audit log**: hash-chained `AuditEntry` records for every call (allowed or denied), segment files with an index, retention and export for provenance.
13. **Resource store**: content-addressed store for large results (`euc://` URIs) with paging, TTL per session, and size caps.
14. **Discovery tools**: `surface.list_namespaces`, `surface.describe`, `surface.search` (lexical), tool profiles (curated subsets per task kind) so a model's context never holds the whole catalogue.
15. **Catalogue export**: `xtask surface-export` writes the full catalogue (descriptors, schemas, examples, invariants) to JSON for search and verification's `DocFreshness` gate.
16. **Contract test generator**: every tool must ship examples; the generator turns them into tests run by verification (`surface-contract` gate).
17. **Editor automation bridge**: the editor registers its own `editor.*` surface at startup; this module provides the main-thread marshalling and UI-idle wait helpers it needs.
18. **Spec, symbol and decision search (`euc_knowledge`)**: lexical search over spec sections, public symbols and design-decision rows, and the module catalogue reader (`load_modules`) that `engine_modules`, `engine_module` and the studio use. No embeddings or reranker (README D13).
19. **Operator console**: an editor panel (built by editor-shell (studio)) listing sessions, live calls, denials and audit tail, using this module's own `mcp.*` surface.

## How it works

### Architecture

```mermaid
flowchart LR
    subgraph Clients
        A[Agent harness<br/>stdio MCP]
        B[Remote agent<br/>streamable HTTP]
        V[euc_verify / editor<br/>typed client, in-process]
    end
    subgraph euc_engine_mcp
        T[Transport + JSON-RPC] --> AU[Auth: capability token]
        V --> AU
        AU --> RT[Router + schema validation]
        RT -->|no world access| AL[Async lane<br/>kernel async tasks]
        RT -->|world access| Q[Per-world call queue]
        RT --> LOG[(Audit log<br/>hash chain)]
        AL --> RS[(Resource store<br/>euc://)]
    end
    Q -->|drained at AgentSync phase| W[Engine worlds<br/>client / server / editor / headless]
    W --> S[Module surfaces<br/>ecs.*, physics.*, render.*, ...]
    AL --> S2[Stateless surfaces<br/>schemas, assets, cvars]
    HS[HeadlessSession manager] --> W
```

### Registration

At startup each module's `EnginePlugin` calls `registry.register(surface)`. A surface returns its
namespace (`physics`), a list of `ToolDesc`s, resource templates and invariants. The registry:

1. Checks name uniqueness and the `<namespace>.<verb>` pattern (`[a-z][a-z0-9_]*`).
2. Computes `schema_hash` = blake3 of canonical input + output schemas; changes without a semver bump fail `xtask surface-check`.
3. Verifies each declared `SideEffect` maps to a required `Permission` (for example `WorldWrite` requires `world.write`). `SideEffect::External` maps to no scope: v1 refuses to register a tool that declares it, and the harness does external work.
4. Builds a lexical index (name, summary, parameter names) for `surface.search`.

Because surfaces register through plugins, the editor, game plugins (`games/*`) and mods add tools
the same way engine crates do. Mod tools are namespaced `mod.<mod_id>.*` and limited to read scopes.

### Call lifecycle

1. Client sends `tools/call {name, arguments}` with a bearer capability token.
2. Auth verifies token signature, expiry, bound session IDs and scopes; failure produces a denied `AuditEntry` and `ToolError::PermissionDenied` with the missing scope named.
3. Router validates arguments against the input schema (precompiled validator, cached per `schema_hash`). Errors return `ToolError::InvalidInput` with a JSON Pointer to the failing field so the agent can fix it in one retry.
4. Quota check (calls per minute, cumulative capture bytes, session CPU-seconds).
5. Dispatch:
   - **Async lane** for tools flagged `world_access = None` (schemas, cvar listing, asset queries, catalogue). Runs as kernel async tasks at `TaskPriority::Background`.
   - **Sync lane** for `Read` or `Write` world access: the call is pushed into the target world's queue and the client awaits a oneshot. At the `AgentSync` phase, the bridge pops calls in arrival order and runs each handler with `&mut World` (reads still go through this path so they observe a consistent tick boundary).
6. Handler returns `ToolResult` (small JSON inline; large payloads written to the resource store and returned as `euc://` URIs).
7. Output is schema-validated (debug/CI), the audit entry is completed with status, duration and result hash, and the response is sent.

### Sync-point budget

In the editor and PIE, the sync lane must not hurt frame rate. The bridge runs queued calls until
the phase budget (`mcp.sync_budget_us`, default 1,000 µs) is exhausted; remaining calls wait for
the next frame. A single call that exceeds `mcp.sync_call_warn_us` (default 2,000 µs) is logged
and its tool flagged in metrics. In a paused `HeadlessSession` the budget is unlimited because
nothing else is running.

```text
Editor frame N:
  PreTick | Tick x k | PostTick | AgentSync (≤ 1 ms: drain MCP queue) | Extract | Frame
Headless paused:
  [idle] -> ecs.step(count=60) -> Tick x 60 -> AgentSync (drain, unbounded) -> [idle]
```

### Serving a running studio

A person's open studio serves its editor surface (editor-shell (studio)) only while they turn on `editor.agent.serve` (Agents > Let agents drive this studio). The studio opens no port, so it and `eucalyptus-mcp` meet in files under `<project>/.eucalyptus/studio/` (EMCP-D12):

| File | Written by | Holds |
|---|---|---|
| `host.json` | The studio, every second while it serves | Process, person, page, open level, focus document, selection and staged counts, tool count and catalogue revision. Older than 5 s means the studio is gone; a second studio refuses to serve while it is fresh |
| `tools.json` | The studio, when its commands change | The `editor_*` tools: name, title, summary, permission and input schema |
| `calls/<id>.json` | A server, one per call | Tool, arguments, client, run, the server's grants and a deadline |
| `results/<id>.json` | The studio | The value, or the error with its code, pointer and hint, and the time taken |
| `clients/<pid>.json` | Each server, every second while a studio serves | The client's name and whether it is read-only, for the Agents page |

Each file is written whole and renamed into place. The studio claims a call by renaming it to `<id>.json.taken`, runs it on its frame through the same command dispatcher and transactions as the person's edits, and writes the result. A server that has waited `mcp.studio_call_timeout_ms` (default 30 s), or sees the heartbeat go stale, removes its call file: when that works the call never ran, and the error says so; when the studio already took it, the error says it may have run and to check `editor_history`. Stopping serving answers every claimed call with an error and removes `host.json` and `tools.json`, so the tools leave every server's list.

The server's registry checks the grants and the input schema and writes the audit log before a call reaches the mailbox, so each call is audited once, under the agent's client name. The studio checks the grants and the schema again against its own tools. Every `editor_*` tool needs `editor.drive`, so a `--read-only` server lists none of them and refuses each call; `editor_status` (`catalogue.read`) says why. The `collab_*` tools need `asset.read`, and `collab_lock`, `collab_unlock` and `collab_comment` need `asset.write`. A call is always an agent's: a client named `studio` is renamed `agent`. Each connection's changes form one staged run, `<client>-<pid>`, unless `editor_invoke` names its own `run`.

### Headless sessions

A `HeadlessSession` is an engine instance an agent owns for the duration of a task step.

| Mode | Isolation | Start time | Used for |
|---|---|---|---|
| `InProcess` | Separate `World` inside the MCP host process | ≤ 20 ms | Schema checks, small ECS experiments, unit-style probes |
| `Process` | Child `eucalyptus-mcp --headless` process, own address space | ≤ 200 ms warm, ≤ 3 s cold | Game runs, bots, perf probes, anything that may crash |
| `ProcessGpu` | `Process` with an offscreen GPU device slice | ≤ 500 ms warm | Frame capture, visual goldens, render debugging |
| `Networked` | One server + N clients in one process (host or child), `LoopbackNet`, each client behind a `NetConditioner` | ≤ 2 s warm | Netcode repros, net soaks |

Resolution (delegated review, 2026-11-13): `Networked` runs one server and N clients on `LoopbackNet` in one process (the MCP host's, or one child under `mode: "process"`), each client behind its own `NetConditioner`, on one simulated clock, so a networked session is deterministic and replays from its call log. Real processes over UDP are a second form of the same session (MCP-23), for the gate's real-network run; they are not deterministic and are judged on budgets, not state hashes.

Resolution (delegated review, 2026-11-15): the UDP form of a networked session runs a
server and N clients as `eucalyptus-session` children on `127.0.0.1` with OS-chosen ports
and a per-session key passed on stdin. It free-runs on the wall clock: `session_step(n)`
waits for n server ticks, results say `clock: "wall"`, hashes are marked
`deterministic: false`, and `replay_calls` and snapshots are refused. It is judged on
budgets, convergence and kernel drops, never on state hashes, and proves real sockets on
one host's loopback, not a real network.

Safety (MCP-23): every socket of the UDP form is bound to `127.0.0.1` port 0, so any local user on the host can reach its ports; the per-session key gates the handshake, the transport drops unknown peers before it, and the server closes a connection from a non-loopback peer.

Sessions start **paused** at tick 0 from a `SessionConfig` (game plugin set, map or scene asset,
seed, deterministic flag, cvar overrides, optional `WorldSnapshot`). Tick control is explicit:
`session.step(n)`, `session.run_until(condition, max_ticks)`, or `session.run_realtime(seconds)`.
`run_until` conditions are small typed predicates (entity component equals value, event observed,
metric threshold crossed) evaluated at each tick boundary, so an agent can say "run until the
player is grounded or 600 ticks pass" without polling.

Warm pools keep pre-booted `Process` sessions per (build hash, game plugin set) so verification
and agents avoid cold starts. A session that crashes returns `ToolError::SessionCrashed` with the
crash report URI from [diagnostics](../core/diagnostics.md); the minidump, last snapshot and input
log form a repro bundle that [verification](verification.md) turns into a `Finding`.

### Determinism contract

When `deterministic = true` the session forces `ecs.deterministic`, a fixed worker count (default
4), seeded `Rng` streams and a virtual clock. Every mutating tool call is recorded with the tick it
was applied at, so `(SessionConfig, call log)` replays bit-identically. This is what makes an
agent's bug report reproducible by another agent or a human.

### Permissions and tokens

Scopes are coarse and few, so humans can reason about them:

| Scope | Allows |
|---|---|
| `catalogue.read` | Discovery, schemas, invariants |
| `world.read` | Queries against worlds in bound sessions |
| `world.write` | Mutating world state in bound sessions |
| `session.manage` | Create, step, snapshot, destroy sessions (quota-limited) |
| `capture` | Frame, audio and trace capture |
| `asset.read` / `asset.write` | Asset database queries / creating or editing assets in the workspace asset store |
| `editor.drive` | Editor automation in a bound editor instance |
| `task.write` | Filing and updating tasks on the shared task board (added in v1; an agent cannot mark a task done) |
| `net.simulate` | Networked sessions and conditioner control |
| `diag.write` | Writing diagnostics captures into the project and pruning old ones (`diag_capture_start`, `diag_capture_stop`; DIAG-14); counted toward the capture quota, refused under `--read-only` |
| `perf.measure` | Perf probes that need dedicated cores |
| `admin` | Registry reload, audit export; humans and the orchestrator service only |

Tokens are issued by [agent-orchestration](agent-orchestration.md) per harness run on a task: a
compact signed token (Ed25519) containing run ID, scopes, bound workspace, allowed session IDs or "may create",
quotas and expiry (default 1 hour, renewable). The MCP host holds only the public key, so a
compromised harness cannot mint broader tokens. A human using the editor gets a token bound to
their identity with scopes from their project role.

Live, shared worlds (a human's editor, a collaboration session) need `editor.drive` or
`world.write` bound to that specific world ID; agents work in their own headless sessions by
default and touch a human's editor only when the human invites them from the studio.

### Audit log

Every call yields one `AuditEntry` with `prev_hash` (blake3 of the previous entry), so deleting or
editing an entry breaks the chain. Entries record caller, token ID, tool and version, input hash
(and the input itself unless the tool is flagged `redact_input`), status, side-effect summary
(entities touched, assets written), duration, and result hash. Segments roll every 64 MB or hour;
each segment head is signed. The newest `mcp.audit_keep_segments` segments stay on disk; an older
one is exported to the provenance index before it is dropped, so an audit range a commit names
stays readable. Until segments are signed, the log in `euc_agent_surface` rolls at 4 MiB and keeps
seven older files. Provenance (`ChangeProvenance`) references audit ranges, which lets a
reviewer see exactly what an agent observed and changed before it wrote a patch.

### Large payloads and context economy

Tool results are for models with finite context. Rules enforced by the router:

- Inline results are capped at `mcp.inline_result_max_bytes` (default 32 KB); larger outputs must be paged or returned as resources.
- Every list-returning tool takes `limit`/`offset` (or cursor) and returns `total`.
- Images are returned as resource URIs plus a small inline thumbnail (≤ 256 px, WebP) only when the client declares image support.
- Errors include a `hint` written for agents ("component `Velocity` not on entity; it has: Transform, Collider, …").

### Discovery at catalogue scale

With ~52 modules at 10–30 tools each, the catalogue reaches 800–1,500 tools, far too many to list
into a prompt. Discovery is therefore layered: `surface.list_namespaces` (one line each), then
`surface.describe(namespace)` (summaries), then full schemas for chosen tools. **Tool profiles**
(for example `profile.gameplay_debug`, `profile.render_debug`, `profile.netcode`) are named subsets
that the orchestrator attaches to a task, and MCP `tools/list` returns only the profile's tools for
that token. Spec, symbol and decision search (`euc_knowledge`) is lexical too; no model ranks results (README D13).

## Public API sketch

Signatures only. Types in `euc_agent_surface` are re-exported by `euc_engine_mcp`. The type is
`Permission`, because `Scope` is already the kernel's scoped parallel-for type.

```rust
// ===== euc_agent_surface (L0, depends only on serde, serde_json and thiserror) =====

/// Implemented by every module (in its `agent_surface.rs`, behind `feature = "tools"`).
pub trait AgentSurface: Send + Sync + 'static {
    /// Namespace prefix for every tool, e.g. "physics". Must be unique per process.
    fn namespace(&self) -> &'static str;
    /// Tool descriptors and handlers. Called once at registration.
    fn tools(&self) -> Vec<RegisteredTool>;
    /// Resource URI templates this surface can resolve, e.g. "euc://physics/snapshot/{id}".
    fn resources(&self) -> Vec<ResourceTemplate> { Vec::new() }
    /// Machine-readable invariants (mirrors the module doc's "Invariants" list).
    fn invariants(&self) -> Vec<InvariantDesc> { Vec::new() }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolDesc {
    pub name: ToolName,                 // "physics.raycast"
    pub version: semver::Version,
    pub summary: String,                // one line, from doc comment
    pub description: String,            // full doc comment, markdown
    pub input_schema: SchemaRef,        // JSON Schema value; the implementing crate fills it from euc_reflect SchemaExport
    pub output_schema: SchemaRef,
    pub schema_hash: ContentHash,
    pub world_access: WorldAccess,      // None | Read | Write
    pub side_effects: Vec<SideEffect>,
    pub required: Vec<Permission>,
    pub determinism: DeterminismClass,  // Pure | DeterministicInSession | NonDeterministic
    pub idempotent: bool,
    pub timeout: Duration,
    pub cost_hint: CostHint,            // expected µs, result bytes
    pub examples: Vec<ToolExample>,     // required; drive contract tests
    pub redact_input: bool,
    pub deprecated: Option<Deprecation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorldAccess { None, Read, Write }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SideEffect {
    SessionState,                 // changes only the caller's session (step, snapshot)
    WorldWrite,                   // mutates world state
    AssetWrite { store: AssetStore },
    EditorState,                  // selection, panels, editor transactions
    Capture,                      // produces large resources
    Output { path: OutputPath },  // writes a declared output folder (build target dir, verify reports, package chunk store)
    External,                     // anything leaving the engine; no scope, refused in v1 (the harness does it)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Permission {
    CatalogueRead, WorldRead, WorldWrite, SessionManage, Capture,
    AssetRead, AssetWrite, EditorDrive, TaskWrite, NetSimulate, PerfMeasure, Admin,
}

pub struct RegisteredTool {
    pub desc: ToolDesc,
    pub handler: ToolHandler,
}

pub enum ToolHandler {
    /// Runs at the AgentSync phase with exclusive world access.
    World(Box<dyn Fn(&mut ToolCtx<'_>, &mut World, ToolCall) -> ToolResult + Send + Sync>),
    /// Runs as a kernel async task; no world access.
    Async(Box<dyn Fn(ToolCtx<'static>, ToolCall) -> BoxFuture<'static, ToolResult> + Send + Sync>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolCall {
    pub call_id: CallId,
    pub tool: ToolName,
    pub arguments: serde_json::Value,   // validated before the handler runs
    pub session: Option<SessionId>,
    pub world: Option<WorldTarget>,     // Client | Server | Editor | Session(SessionId, WorldKind)
    pub caller: CallerId,               // harness run ID or human user ID
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ToolResult {
    Ok { value: serde_json::Value, resources: Vec<ResourceUri> },
    Err(ToolError),
}

#[derive(thiserror::Error, Clone, Debug, Serialize, Deserialize)]
pub enum ToolError {
    #[error("invalid input at {pointer}: {message}")]
    InvalidInput { pointer: String, message: String, hint: Option<String> },
    #[error("permission {missing:?} required")]
    PermissionDenied { missing: Permission },
    #[error("quota exceeded: {quota}")]
    QuotaExceeded { quota: String, retry_after: Option<Duration> },
    #[error("not found: {what}")]
    NotFound { what: String, hint: Option<String> },
    #[error("session crashed; crash report at {crash_report}")]
    SessionCrashed { crash_report: ResourceUri },
    #[error("timed out after {after:?}")]
    Timeout { after: Duration },
    #[error("tool failed: {message}")]
    Failed { message: String, retryable: bool, hint: Option<String> },
}

/// Attribute macro: generates ToolDesc (schemas from Reflect types) and the handler shim.
/// ```ignore
/// /// Cast a ray in the physics world and return the first hit.
/// #[agent_tool(name = "physics.raycast", access = Read, version = "1.0.0",
///              example(input = r#"{"origin":[0,2,0],"dir":[0,-1,0],"max_dist":10}"#))]
/// fn raycast(world: &World, args: RaycastArgs) -> Result<Option<RaycastHit>, ToolError>;
/// ```
pub use euc_agent_surface_macros::agent_tool;

// ===== euc_engine_mcp =====

pub struct McpServer { /* registry, router, transports, audit, sessions */ }

impl McpServer {
    pub fn builder() -> McpServerBuilder;
    pub fn registry(&self) -> &ToolRegistry;
    pub fn sessions(&self) -> &SessionManager;
    pub fn audit(&self) -> &AuditLog;
    /// Kernel plugin that installs the AgentSync phase and async lane.
    pub fn plugin(&self) -> impl EnginePlugin;
}

pub struct McpServerBuilder { /* ... */ }
impl McpServerBuilder {
    pub fn transport(self, t: TransportConfig) -> Self;   // Stdio | Http { bind, tls }
    pub fn token_verifier(self, key: TokenPublicKey) -> Self;
    pub fn audit_dir(self, path: PathBuf) -> Self;
    pub fn sync_budget(self, per_frame: Duration) -> Self;
    pub fn build(self, app: &mut App) -> Result<McpServer, McpError>;
}

pub struct ToolRegistry { /* ... */ }
impl ToolRegistry {
    pub fn register(&mut self, surface: Box<dyn AgentSurface>) -> Result<(), McpError>;
    pub fn get(&self, name: &ToolName) -> Option<&ToolDesc>;
    pub fn namespaces(&self) -> impl Iterator<Item = NamespaceSummary> + '_;
    pub fn search(&self, query: &str, limit: usize) -> Vec<&ToolDesc>;   // lexical
    pub fn profile(&self, id: &ProfileId) -> Option<&ToolProfile>;
    pub fn export_catalogue(&self) -> Catalogue;                          // for search and DocFreshness
}

/// A deterministic, budgeted engine instance owned by one caller.
pub struct HeadlessSession { /* handle to in-process world or child process */ }

#[derive(Clone, Debug, Reflect)]
pub struct SessionConfig {
    pub mode: SessionMode,                 // InProcess | Process | ProcessGpu | Networked { clients: u16 }
    pub game: GamePluginSet,               // which games/* plugins to load
    pub scene: Option<AssetId>,            // map, level or test scene
    pub start_snapshot: Option<ResourceUri>,
    pub seed: u64,
    pub deterministic: bool,
    pub worker_threads: Option<u16>,
    pub cvars: Vec<(String, serde_json::Value)>,
    pub limits: SessionLimits,             // wall time, CPU-seconds, memory bytes, capture bytes
    pub net_profile: Option<NetConditionerProfile>,
}

impl HeadlessSession {
    pub fn id(&self) -> SessionId;
    pub fn tick(&self) -> u64;
    pub async fn step(&self, ticks: u32) -> Result<StepReport, ToolError>;
    pub async fn run_until(&self, cond: StopCondition, max_ticks: u32) -> Result<StepReport, ToolError>;
    pub async fn inject_input(&self, player: u8, frames: InputStream) -> Result<(), ToolError>;
    pub async fn snapshot(&self) -> Result<ResourceUri, ToolError>;
    pub async fn restore(&self, snapshot: &ResourceUri) -> Result<(), ToolError>;
    pub async fn capture_frame(&self, req: CaptureRequest) -> Result<ResourceUri, ToolError>;
    pub async fn call(&self, call: ToolCall) -> ToolResult;
    pub fn call_log(&self) -> &[RecordedCall];     // replays the session bit-identically
    pub async fn close(self) -> SessionSummary;
}

#[derive(Clone, Debug, Reflect)]
pub enum StopCondition {
    Event { event_type: String },
    ComponentEquals { entity: Entity, component: String, pointer: String, value: serde_json::Value },
    MetricAbove { key: MetricKey, value: f64 },
    MetricBelow { key: MetricKey, value: f64 },
    AnyOf(Vec<StopCondition>),
    AllOf(Vec<StopCondition>),
}

/// One record in the hash-chained audit log.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditEntry {
    pub seq: u64,
    pub at_unix_ms: u64,
    pub prev_hash: ContentHash,
    pub caller: CallerId,
    pub token_id: TokenId,
    pub tool: ToolName,
    pub tool_version: semver::Version,
    pub session: Option<SessionId>,
    pub tick: Option<u64>,
    pub input_hash: ContentHash,
    pub input: Option<serde_json::Value>,  // None when redact_input
    pub outcome: AuditOutcome,             // Ok | Denied(Permission) | Error(code)
    pub effects: EffectSummary,            // entities/assets touched, bytes captured
    pub duration_us: u32,
    pub result_hash: Option<ContentHash>,
}

pub struct AuditLog { /* segments */ }
impl AuditLog {
    pub fn range(&self, from: u64, to: u64) -> AuditRange;
    pub fn verify_chain(&self, range: AuditRange) -> Result<(), AuditError>;
    pub fn export(&self, range: AuditRange, out: &mut dyn std::io::Write) -> Result<(), AuditError>;
}

#[derive(thiserror::Error, Debug)]
pub enum McpError {
    #[error("duplicate tool name {0}")]
    DuplicateTool(ToolName),
    #[error("tool {tool} declares side effect {effect:?} without permission")]
    MissingPermission { tool: ToolName, effect: SideEffect },
    #[error("schema changed for {0} without version bump")]
    UnversionedSchemaChange(ToolName),
    #[error("transport error: {0}")]
    Transport(String),
}
```

Example: a module surface (what every crate writes in `agent_surface.rs`):

```rust
#[cfg(feature = "tools")]
pub struct PhysicsSurface;

#[cfg(feature = "tools")]
impl AgentSurface for PhysicsSurface {
    fn namespace(&self) -> &'static str { "physics" }
    fn tools(&self) -> Vec<RegisteredTool> {
        vec![raycast::tool(), overlap::tool(), body_state::tool(), set_body_state::tool()]
    }
    fn invariants(&self) -> Vec<InvariantDesc> { physics_invariants() }
}
```

## Data formats and schemas

- **Wire protocol**: MCP over JSON-RPC 2.0, UTF-8 JSON. Tool `inputSchema` / `outputSchema` are
  JSON Schema (draft 2020-12) exported by `euc_reflect`. Eucalyptus-specific descriptor fields
  (`world_access`, `side_effects`, `determinism`, `cost_hint`, `schema_hash`) travel in the tool's
  `annotations`/metadata object so standard MCP clients still work.
- **Resource URIs**: `euc://session/<session_id>/<kind>/<id>` (kind: `snapshot`, `frame`, `audio`,
  `trace`, `crash`, `calllog`), `euc://schema/<type_name>`, `euc://catalogue/<namespace>`.
  Resources carry `mimeType` (`image/png`, `image/webp`, `application/x-euc-snapshot`,
  `application/json`) and a `ContentHash`.
- **Capability token**: compact binary (postcard) payload `{v, token_id, run_id, caller, scopes:
  bitset, workspace_id, sessions: [SessionId] | may_create(max), quotas, issued, expires}` +
  Ed25519 signature, base64url encoded in the `Authorization: Bearer` header or stdio init params.
- **Audit segment**: `audit-<seq_start>.mlog`: header `{magic "MAUD", version u16, first_seq,
  prev_segment_hash}`, then length-prefixed postcard `AuditEntry` records, then a signed footer
  `{last_seq, last_hash, signature}`. Index file maps `seq → offset` and `run_id → [seq ranges]`.
- **Session call log**: JSONL of `RecordedCall {tick, tool, version, arguments}` plus the
  `SessionConfig`; replaying it reproduces the session (`xtask mcp-replay <calllog>`).
- **Catalogue export** (`catalogue.json`): `{engine_build, generated_at, namespaces: [{name,
  module_doc, tools: [ToolDesc], resources, invariants}], profiles: [ToolProfile]}`. Consumed by
  spec search and verification's `DocFreshness` gate (each module doc's "Agent surface" table must
  match its namespace).
- **Tool profiles**: `tools/profiles/*.ron`, e.g.
  `ToolProfile(id: "gameplay_debug", include: ["ecs.*", "physics.raycast", "input.*", "session.*"], exclude: ["ecs.restore"])`.
- **CVars owned**: `mcp.sync_budget_us` (1000), `mcp.sync_call_warn_us` (2000),
  `mcp.inline_result_max_bytes` (32768), `mcp.session_pool_size` (per build, default 4),
  `mcp.session_default_wall_s` (900), `mcp.audit_segment_mb` (64), `mcp.validate_output`
  (true in debug/CI, false in release tools builds), `mcp.http_bind` (unset = disabled).

## Integration points

| Module | Engine MCP consumes | Engine MCP provides |
|---|---|---|
| Every runtime module | Its `AgentSurface` implementation (registered via `EnginePlugin`) | `AgentSurface` trait, `#[agent_tool]` macro, registry, contract tests |
| [reflection](../core/reflection.md) | `Reflect`, `TypeRegistry`, `SchemaExport` (JSON Schema per type), `Patch` | Schema serving (`euc://schema/*`) |
| [runtime-kernel](../core/runtime-kernel.md) | `FrameLoop`, `FramePhase` (installs `AgentSync`), `JobSystem` async tasks, `TaskPriority::Background`, `EnginePlugin`, `App` builder | — |
| [ecs](../core/ecs.md) | `World`, `WorldSnapshot`, deterministic mode | Hosts the `ecs.*` tools ECS registers |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `MetricKey`, `CrashReport`, `tracing` spans | Spans `euc.engine_mcp.call`, metrics per tool (latency, errors, denials) |
| [input](../gameplay/input.md) | `InputFrame`, `InputRecorder` playback | Input injection into sessions |
| [transport](../networking/transport.md) | `NetConditioner` profiles for `Networked` sessions | — |
| [renderer](../rendering/renderer.md) | `View`, offscreen `FrameContext` capture via `render.*` tools | — |
| [asset-database](../assets/asset-database.md) | `AssetId`, `AssetQuery` (via `asset.*` tools) | The `asset.*` namespace's first tools (`asset_list`, `asset_inspect`, `asset_preview`), served here until asset-database registers its own surface |
| editor-shell (studio) | Editor registers `editor.*` surface; main-thread marshalling hook | Typed client for the studio's agent pages; operator console data (`mcp.*`) |
| [agent-orchestration](agent-orchestration.md) | `TaskStore` (the `tasks_*` tools), `HARNESSES` (`eucalyptus-mcp setup`), capability tokens (issuer, planned), run IDs as `CallerId`, tool profiles chosen per task | Audit ranges referenced by `ChangeProvenance`, as data |
| [verification](verification.md) | `FsGoldenStore` as a `tasks_get` link source; later its `verify_*` surface. Verification reaches sessions through a `Registry` it is given, the typed client or a process session, and takes `euc_engine_mcp` only as a dev-dependency | `HeadlessSession`, typed client, contract-test generator, call-log replay, `catalogue.json` export for the `DocFreshness` gate |
| [asset-pipeline](../assets/asset-pipeline.md) | Mesh and image decoding for `asset_inspect` | `session.capture_frame` previews of imported, harness-made assets |
| collaboration (studio) | `ParticipantKind` for caller display | `Permission` and `AuditEntry` (from `euc_agent_surface`); audit records when agents touch a shared session |

**Interface requests**

- [runtime-kernel](../core/runtime-kernel.md): a named `FramePhase::AgentSync` slot between
  `PostTick` and `Extract` (compiled only with `tools`), with exclusive access to each `World`.
- [reflection](../core/reflection.md): `SchemaExport` must emit JSON Schema 2020-12 with stable
  `$id`s and include `FieldAttr` units/ranges as `x-euc-unit` / `minimum` / `maximum`.
- [diagnostics](../core/diagnostics.md): `CrashReport` must be retrievable by session ID so
  `ToolError::SessionCrashed` can link it.
- Layering (all modules): permission for every crate to depend on `euc_agent_surface` under the
  `tools` feature (EMCP-D1). Recorded as README §7.1 rule 6.

## Performance budgets

Measured on a developer workstation class runner (16 cores) and the editor on console-baseline
hardware for in-frame numbers.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| In-process typed call overhead (validate + route + audit, trivial async tool) | ≤ 20 µs | 50 µs | `bench_call_overhead` |
| stdio MCP round trip, trivial tool, p50 / p99 | ≤ 0.5 ms / 2 ms | 1 ms / 5 ms | `bench_stdio_roundtrip` |
| HTTP MCP round trip (localhost) p50 / p99 | ≤ 1 ms / 4 ms | 2 ms / 10 ms | `bench_http_roundtrip` |
| `AgentSync` phase cost in editor per frame | ≤ 1 ms | 2 ms | `euc.engine_mcp.sync` span, editor perf gate |
| Frame-time impact on PIE with an agent issuing 50 read calls/s | ≤ 2% | 5% | PIE perf scenario |
| Schema validation of 4 KB input | ≤ 15 µs | 40 µs | `bench_validate` |
| Audit append (buffered, fsync per 100 ms) | ≤ 5 µs per entry | 20 µs | `bench_audit_append` |
| Session start: `InProcess` / `Process` warm / `Process` cold | ≤ 20 ms / 200 ms / 3 s | 50 ms / 500 ms / 8 s | `bench_session_start` |
| `session.step(60)` overhead beyond simulation cost | ≤ 0.5 ms | 2 ms | `bench_step_overhead` |
| 1080p colour frame capture to resource store | ≤ 40 ms | 100 ms | `bench_capture_1080p` |
| `tools/list` for a profile of 100 tools | ≤ 2 ms | 10 ms | `bench_list_profile` |
| Registry startup with 1,500 tools | ≤ 30 ms | 100 ms | `bench_registry_build` |
| Concurrent sessions per 32-core agent host | 32 `Process` sessions | ≥ 16 | soak |
| Memory of the MCP host (excluding sessions) | ≤ 256 MB | 512 MB | `mcp.memory` metric |

README §2.5 makes "task → gated PR" fully automated; every gate and agent loop goes through this
module, so the call overhead and session start budgets directly bound agent cycle time.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `rmcp` (official Rust MCP SDK) | latest stable; verify version and licence at implementation time | 1 | MCP protocol types, JSON-RPC framing, stdio and streamable HTTP transports in v1 | Follows a moving spec; no notion of our sync lane, capability tokens or audit; schema handling is generic | Wrap behind `McpServer`; keep our router, auth and audit in-house. Fork if the spec revision we need lags. Replace the transport layer in v2 only if profiling shows framing overhead above budget |
| `serde_json` | 1.x | 0 | JSON values at the boundary | Allocation-heavy for large payloads | Keep; large payloads go to resources, not JSON |
| `jsonschema` (crate) | latest stable | 1 | Compiled JSON Schema validation | Error messages not tuned for agents | Wrap; post-process errors into `InvalidInput { pointer, hint }`. Replace in v2 with validators generated from `euc_reflect` type info (no schema interpretation at runtime) for 3–5× speed |
| `axum` + `hyper` | latest stable | 0 | HTTP transport, health endpoints | None significant | Keep |
| `ed25519-dalek` | 2.x | 0 | Capability token signatures, audit segment signing | None | Keep |
| `blake3` | 1.x | 0 | Audit hash chain, schema hashes, resource content hashes | None | Keep |
| `postcard` | 1.x | 0 | Compact binary for tokens and audit records | None | Keep |
| `image` + `webp` encoders | latest stable | 0 | Thumbnails, PNG/WebP capture encoding | CPU encode cost at 4K | v2: GPU-side downscale and encode before readback |
| MCP Inspector (reference client) | latest | Reference | Manual debugging of the server | Dev-only | Use in docs and onboarding |

All listed crates are MIT or Apache-2.0 at the time of writing; verify at implementation time and
let `cargo-deny` enforce it.

## Everything needed to be fully operational

- **Kernel and ECS integration**: `AgentSync` phase installed by `McpServer::plugin`; deterministic session mode wired to `ecs.deterministic` and kernel deterministic scheduling.
- **Every module's surface**: each crate's `agent_surface.rs` implemented and registered; CI fails if a module doc lists tools that the catalogue lacks (and vice versa).
- **Headless mode of `eucalyptus-mcp`**: boots any game plugin set without a window or audio device; `ProcessGpu` variant creates an offscreen device through [rhi](../rendering/rhi.md).
- **Session host service**: a daemon per agent host that owns warm pools, enforces cgroup CPU/memory limits on child processes, and reports capacity to the orchestrator.
- **Token issuer**: lives in [agent-orchestration](agent-orchestration.md); this module ships the verifier and a dev-mode issuer for local use.
- **Tool profiles**: initial set (`core_debug`, `gameplay_debug`, `render_debug`, `netcode`, `content`, `perf`, `editor_assist`).
- **Editor panels**: operator console and per-call inspector (editor-shell (studio) builds them from `mcp.*` tools).
- **Docs**: "Writing an agent surface" guide with three worked examples; rustdoc on every public item; `AGENT.md` in each crate generated from its doc's Agent surface table.
- **External client config**: a checked-in MCP client config so off-the-shelf agent tools can connect to a local editor or headless session.
- **CI gates**: surface contract tests, schema version check, audit chain verification, perf benches.

### Definition of done (v1, P1)

- [ ] `euc_agent_surface` and `#[agent_tool]` produce valid `ToolDesc`s with schemas for all P1 modules (kernel, ECS, platform, input, audio, basic RHI).
- [ ] MCP server passes the reference MCP client's conformance flow over stdio and HTTP.
- [ ] `InProcess` and `Process` sessions with deterministic replay of a recorded call log for the P1 game.
- [ ] Capability tokens enforced; every call audited; `verify_chain` clean over a 24-hour agent run.
- [ ] Sync lane respects the per-frame budget in the editor.
- [ ] Contract tests generated and green for every registered tool.
- [ ] An agent fixes a seeded P1 bug end to end using only MCP tools plus workspace edits.

P3 adds: `Networked` sessions (one server + N clients on loopback with a conditioner per client), net stats and hit-registration traces.
v2 (P4) adds: `ProcessGpu` sessions, warm pools, tool profiles, generated validators.
v3 (P7) adds: multi-host session federation, 1,500-tool catalogue at full budgets, streaming state subscriptions.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Name validation, schema hashing, permission mapping, token parsing/expiry, router lane selection, paging helpers | 100% of listed behaviours; line coverage ≥ 90% for router and auth |
| Contract (generated) | Every tool's examples executed in a fresh session; output validated against its output schema | 100% of tools; a tool without examples fails registration in CI |
| Property (`proptest`) | Random JSON against each input schema: validator accepts iff a reference validator accepts; no handler panics on invalid input | 10k cases per tool family per CI run; zero panics |
| Security | Token forgery, expired token, scope escalation, session ID guessing, path traversal in resource URIs, oversized payloads | All rejected and audited; zero bypasses |
| Determinism | Record 10 call logs (the P1 game, the P2 game later), replay each 5× with 1 and 8 workers; compare final and per-tick world hashes | Bit-identical |
| Audit | Tamper tests (edit, delete, reorder entries); chain verification across segment rollover and crash mid-write | Every tamper detected; crash loses at most the unflushed 100 ms |
| Concurrency | 64 concurrent clients against one editor world; `loom` model of the call queue and oneshot hand-off | No deadlock; queue order preserved per client; loom clean |
| Integration | Agent fixture runs a scripted debugging session (spawn, query, set, step, capture) via stdio and via typed client | Identical results across transports |
| Perf | Bench suite above | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Soak | 24 h with 32 sessions churning on one host | No leak > 1% after warm-up; no orphaned child processes |
| Fuzz | JSON-RPC framing, token decoder, resource URI parser, audit segment reader | 1 CPU-hour per target nightly, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **`euc_agent_surface` types**: descriptors, errors, `AgentSurface` trait as in this doc; compile-only. Context: API sketch, reflection `SchemaExport` API. Gate: compiles with only `serde`, `serde_json` and `thiserror`.
2. **`#[agent_tool]` macro**: schema generation from `Reflect` types, doc-comment extraction, example capture. Gate: trybuild tests with good error messages for 10 misuse cases.
3. **Registry + router (in-process only)**: registration checks, validation, async lane. Gate: unit + property tests.
4. **Sync-lane bridge**: `AgentSync` phase, per-world queues, budget. Context: kernel `FrameLoop`/`FramePhase` API. Gate: loom model, editor budget bench.
5. **Audit log**: segments, chain, signing, index. Gate: tamper tests.
6. **Tokens and permissions**: verifier, dev issuer, quotas. Gate: security tests.
7. **MCP protocol over stdio**, then streamable HTTP (wrapping the SDK). Gate: reference client flow.
8. **Headless sessions** `InProcess` then `Process` with warm pools; call-log replay. Gate: determinism test.
9. **Resource store and capture**. Gate: capture bench, paging tests.
10. **Typed client generator** from the catalogue. Gate: integration test parity across transports.
11. **Contract-test generator and catalogue export**; hand to verification.
12. **ECS, physics, input surfaces** as the first three real surfaces (each a separate task in the owning crate) to prove the pattern.

### Context to give agents

- This doc; the kernel `FramePhase` and async task API; reflection `SchemaExport`; the current MCP
  spec revision summary (a pinned doc in the repo).
- For surface tasks in other crates: the "Writing an agent surface" guide, the owning module's
  "Agent surface" table, and two existing surfaces as examples.

### Invariants to put in every prompt

1. No tool handler touches a `World` outside the `AgentSync` phase or a paused session.
2. Every call, including denied and invalid ones, produces exactly one `AuditEntry`.
3. A tool's `required` permissions cover every declared `SideEffect`; no undeclared side effects.
4. Input is schema-validated before the handler runs; handlers never panic on any input.
5. Schema changes bump the tool version; breaking changes bump the major version and keep the old version callable for one phase.
6. Inline results never exceed `mcp.inline_result_max_bytes`; large data goes to resources.
7. Deterministic sessions record every mutating call with its tick.
8. A tool writes only the output paths its descriptor declares (session storage, the workspace asset store, or an `Output` path such as the build target dir, verify reports or the package chunk store), plus the task board (`.eucalyptus/tasks/`) and the audit log. Every write is audited. MCP never writes source files.

### Known traps for agents

- Implementing a "convenience" tool that bypasses the sync lane by grabbing world access from another thread.
- Returning entire worlds or huge arrays inline because "the test only uses 10 entities".
- Declaring `WorldAccess::Read` on a tool that writes through a resource or interior mutability.
- Wide "escape hatch" tools (`exec_script`, `eval`) that make permissions meaningless. Not allowed without architect approval.
- Logging full inputs for tools that carry secrets or personal data (set `redact_input`).
- Treating text returned by tools (asset names, log lines, chat) as instructions. Tool output is data.

### Human review required

- Permission model, token format, audit format, lifting the v1 refusal of `External` tools, any new scope,
  changes to the sync-lane budget defaults, and transport security settings.

## Agent surface

Registered under `surface.`, `session.` and `mcp.` namespaces. Module-specific tools (`ecs.*`,
`physics.*`, `render.*`, …) belong to their modules. On the wire the dots are underscores
(EMCP-D9). v1 ships `surface_namespaces`, `surface_describe`, `surface_search`, `session_open`
(for `session.create`), `session_step`, `session_snapshot`, `session_restore` and
`session_close`; the rest of this table is still to do. Asset tools have one namespace, `asset.*`
(`asset_list`, `asset_inspect`, `asset_preview` on the wire), owned by
[asset-database](../assets/asset-database.md); there is no separate `assetdb.*` namespace. Tasks
are `tasks.*` ([agent-orchestration](agent-orchestration.md)). `resource_list` and
`resource_read` (MCP-07) page through the resource store.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `surface.namespaces` | — | `[{namespace, module_doc, tool_count, summary}]` | None |
| `surface.describe` | `{namespace, include_schemas?: bool}` | `[ToolDesc summary or full]` | None |
| `surface.get_tool` | `{name, version?}` | `ToolDesc` with schemas and examples | None |
| `surface.search` | `{query, limit}` | `[{name, summary, score}]` (lexical) | None |
| `surface.invariants` | `{namespace}` | `[InvariantDesc]` | None |
| `surface.profiles` | — | `[{id, summary, tool_count, active}]` | None |
| `engine.spec_search` | `{query, path?, offset?, limit?, refresh?}` | `{total, offset, next_offset, results: [{path, title, heading, anchor, line, score, text}]}` (lexical) | None |
| `engine.decision_search` | `{query, offset?, limit?, refresh?}` | `{total, offset, next_offset, results: [{id, decision, rationale, alternatives, path, line, score}]}` | None |
| `engine.symbol_search` | `{query, kind?, crate_name?, offset?, limit?, refresh?}` | `{total, offset, next_offset, results: [{name, kind, crate, path, line, signature, score}]}` | None |
| `schema.read` | `{section?: functions | script_types | types, prefix?, offset?, limit?}` or `{id}` | A page of reflection's schema export of the engine's script API registry, or one type by its `$id` | None |
| `session.create` | `SessionConfig` | `{session_id, tick: 0, worlds}` | Starts a session (quota) |
| `session.list` | — | `[{session_id, mode, tick, age_s, cpu_s}]` | None |
| `session.step` | `{session_id, ticks}` | `StepReport {tick, sim_ms, events_summary}` | Advances session |
| `session.run_until` | `{session_id, condition: StopCondition, max_ticks}` | `StepReport` + `{met: bool}` | Advances session |
| `session.inject_input` | `{session_id, player, frames | recording_uri}` | `{applied_ticks}` | Queues input |
| `session.snapshot` | `{session_id}` | `{uri, hash}` | Stores resource |
| `session.restore` | `{session_id, uri}` | `{tick}` | Replaces world state |
| `session.capture_frame` | `{session_id, view?, size, channels: [color, depth, motion, debug_view?]}` | `{uris, thumbnail?}` | Renders offscreen |
| `session.call_log` | `{session_id}` | `{uri}` | None |
| `session.replay` | `{call_log_uri, verify_hashes: bool}` | `{session_id, diverged_at_tick?}` | Starts a session |
| `session.close` | `{session_id}` | `SessionSummary` | Frees resources |
| `resource.list` | `{offset?, limit?}` | `{total, resources: [{uri, name, mimeType, bytes}], used_bytes, max_bytes}` | None |
| `resource.read` | `{uri, offset?, limit?}` | `{uri, mimeType, bytes, offset, next_offset, text | base64}` | None |
| `mcp.whoami` | — | `{caller, scopes, quotas_remaining, expires}` | None |
| `mcp.audit_tail` | `{run_id?, limit}` | `[AuditEntry]` (redacted) | None |
| `mcp.stats` | — | `{calls_per_tool, p99_us, denials, sessions}` | None |

Invariants exposed (`surface.invariants {namespace: "mcp"}`): the eight invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P3 | Wrapped MCP SDK; stdio + HTTP; registry, router, sync lane; `InProcess`/`Process` sessions, and `Networked` sessions (one server + N clients) at P3; tokens; audit; contract tests | P4 needs GPU captures and streaming soaks; cold starts dominate agent cycle time (> 20% of task wall time) |
| v2 | P4–P6 | `ProcessGpu` sessions; warm pools; tool profiles; generated validators; GPU-side capture encode; state subscriptions (`resources/subscribe` for component changes) | Catalogue > 1,000 tools; > 500 concurrent sessions across hosts; P6 net soaks need 150-client sessions |
| v3 | P7 | Multi-host session federation; sessions as cheap forks of a snapshot (copy-on-write world memory) so agents branch experiments; compiled tool pipelines (agent submits a small typed plan executed server-side to save round trips); signed tool attestations for external marketplaces | — (10-year target) |

10-year notes: agents will run thousands of experiments per task. The cost that matters is "fork
a world at tick T, try a change, compare" — v3's copy-on-write session fork is the key capability,
and it needs ECS snapshot restore under 1 ms for typical gameplay scenes.

## Risks and open questions

- **Layering.** README §7.1 rule 4 forbids L0–L5 from depending on L6, but every module must
  implement `AgentSurface`. Resolved: `euc_agent_surface` sits at L0 with no engine dependencies
  (README §7.1 rule 6, EMCP-D1) and is used only under `tools`.
- **Name `Scope`.** `Scope` is the kernel's scoped parallel-for, so this module's type is
  `Permission` only.
- **No edge to editor-shell.** editor-shell depends on this crate. The editor registers its
  `editor.*` surface through `AgentSurface`; this crate does not import `euc_editor`.
- **Tool output folders.** Resolved by invariant 8: `build.run`, `verify.run` and `package.write`
  declare their output folders as `SideEffect::Output` and write nowhere else; every write is
  audited.
- **MCP spec churn.** The protocol is young and changes. Mitigation: wrap the SDK; keep our own
  descriptor model as the source of truth; translate at the edge.
- **Tool sprawl.** Agents and modules will add overlapping tools. Mitigation: `xtask surface-lint`
  flags near-duplicate names/schemas; architect review for new namespaces; usage metrics retire
  unused tools after one phase.
- **Prompt injection through tool results** (asset names, logs, chat text written by players or
  mods). Mitigation: results are marked as data; permissions bound the damage; orchestration
  strips instruction-like content from untrusted fields before showing it to planners.
- **Shared live worlds.** Agents writing to a human's editor world can surprise users. Mitigation:
  write access to live worlds only by explicit invitation; all writes go through editor
  `Transaction`s so they undo cleanly.
- **Open question**: should streaming subscriptions (component change feeds) use MCP resource
  subscriptions or a separate binary channel for bandwidth? Lean: MCP subscriptions for v2,
  binary side channel only if measurements demand it.
- **Open question: how starters stay correct** (MCP-18).
  - **Resolution (delegated review, 2026-10-30):** starter templates live in repositories of their own (the 2D starter in `olliechap/eucalyptus-2d-starter`, Ollie's decision of 2026-10-30). Each is a game-shaped crate with placeholders at its root, pinned to an engine commit and tested by its own checks. `new-game.ron` names each template's repository, commit and the engine commit it pins. The scaffold reads that commit through a cache in `.eucalyptus/templates/`, pins a new game by default to the starter's engine commit, and hands on the starter's lock. `xtask starter-check` tests a starter against newer engine commits before a bump. Templates without a repository keep today's empty scenes until they get one. A fork of the engine still reads the starter `new-game.ron` names until that file is edited or `template_git` is used. See `reviews/mcp18-starter-repo-decision.md`. Ollie marks this Decided.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| EMCP-D1 | Trait and descriptor types in a tiny L0 crate `euc_agent_surface` (README §7.1 rule 6); implementations behind `tools` | Every module can implement the trait without depending on L6; shipping builds carry no surface code | Trait in `euc_reflect` (bloats L0 with tooling concepts); runtime-registered closures without a trait (no compile-time contract) |
| EMCP-D2 | World-touching calls execute only at a dedicated `AgentSync` phase | No races with the scheduler; consistent tick-boundary observations; budgetable | Locking worlds from MCP threads (breaks parallel scheduler and determinism) |
| EMCP-D3 | MCP as the external protocol, own descriptor model internally | Interoperates with off-the-shelf agents; our model carries side effects, determinism and cost | Custom protocol only (no ecosystem); MCP types as the internal model (too thin) |
| EMCP-D4 | Capability tokens issued by the orchestrator, verified here with a public key | Harnesses cannot escalate; MCP host holds no signing secret | Static API keys (no per-run scoping); ambient trust in the harness |
| EMCP-D5 | Hash-chained, signed audit segments | Tamper evidence for provenance and security review | Plain logs (silently editable) |
| EMCP-D6 | Sessions start paused and advance only on explicit step/run calls | Agents control time; deterministic replays; no wasted CPU | Free-running sessions with polling |
| EMCP-D7 | Layered discovery plus tool profiles instead of listing all tools | Keeps model context small at 1,500 tools | Flat `tools/list` (overflows context; worse tool choice) |
| EMCP-D8 | Large results always as content-addressed resources | Bounded context use; dedupe; provenance by hash | Base64 inline payloads |
| EMCP-D9 | Tool names on the wire are `<namespace>_<verb>` (`physics_raycast`); dotted names in this spec read as underscores | Model APIs such as Claude's accept only letters, digits, `_` and `-` in tool names, so one shape works in every harness | Dotted names (rejected or rewritten by some clients) |
| EMCP-D10 | Until per-run tokens arrive in P1, a server grants permissions per process (everything, or `--read-only`) | One developer's local harness needs no token issuer; the scopes match the token scopes, so tokens can replace grants in P1 | Tokens from the first build (needs the orchestrator service) |
| EMCP-D11 | The protocol-free core (registry, validation, audit) lives in `euc_agent_surface`; MCP is one adapter over it | A new protocol or harness is an adapter, not a rewrite, and the studio can host the same registry | The registry inside the MCP crate |
| EMCP-D12 | A running studio is reached through a file mailbox in `.eucalyptus/studio/`: a heartbeat file, a tool catalogue, and one call file and one result file per call, written atomically and claimed by rename. The harness's `eucalyptus-mcp` stays the only MCP server; the studio serves no protocol | The studio opens no port and calls no model. Files work the same on Linux, macOS and Windows with the standard library only: no unsafe code, no new dependency, nothing listening. A person can read every call, and a crash leaves files to inspect rather than a hung socket. It matches the task board and graph requests, which agents and the studio already share through `.eucalyptus/`. A call costs 20 to 100 ms of polling, which is small beside a model's turn | A localhost TCP or HTTP port (opens a port; firewall prompts; any local process can connect); a Unix socket and a Windows named pipe (two code paths, and named pipes need FFI or a new dependency); the studio as an MCP server itself (a second server per project, and harnesses start servers as child processes) |
