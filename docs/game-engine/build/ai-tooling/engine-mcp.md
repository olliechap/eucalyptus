# Engine MCP build spec (`euc_engine_mcp`)

| | |
|---|---|
| Module spec | [ai-tooling/engine-mcp.md](../../modules/ai-tooling/engine-mcp.md) |
| Crates | `euc_agent_surface` (L0), `euc_engine_mcp` (L6, the `eucalyptus-mcp` binary), `euc_knowledge` (L6); `euc_engine_mcp_client` is specified, not built |
| Level now | v1 partial: stdio server, registry, audit log, in-process sessions, studio link |
| Next level | tool macro, tokens, signed audit, HTTP and the sync lane (M1), process sessions, resources and contract tests (P3a), networked sessions (P3b) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `euc_agent_surface` (1,534 lines, 13 tests): `AgentSurface`, `ToolDesc` with a JSON Schema and one
  `Permission`, `ToolError` with JSON Pointer errors, `Registry` (name, grant and argument checks,
  discovery), `AuditLog` appending JSON Lines to `.eucalyptus/audit.jsonl`.
- `euc_engine_mcp` (5,715 lines, 31 tests): MCP over stdio (revisions 2024-11-05 to 2025-11-25),
  surfaces `engine_*`, `asset_*`, `session_*`/`ecs_*` (in-process, paused until stepped), `tasks_*`,
  `games_*`, `settings_*`, and `editor_*` through the studio's file mailbox.
- `euc_knowledge` (4,089 lines, 23 tests): module catalogue reader, new-game flow, a doc and symbol
  index no tool serves yet.
- `euc_agent_surface/src/token.rs` and `euc_engine_mcp/src/token.rs`: ed25519 capability tokens,
  the registry's scope, expiry and quota checks, and the per-run dev issuer (MCP-02, review).
- `euc_agent_surface/src/audit.rs`: hash-chained JSON Lines segments with signed seals,
  `AuditLog::verify`, and `eucalyptus-mcp audit-verify` (MCP-03, review).
- `euc_agent_surface_macros` (`#[agent_tool]`) and `euc_agent_surface/src/reflect.rs`
  (`input_schema`, `args_from_json`, `unsupported_fields`); `ToolDesc::version`; the `engine_*`
  tools ported (MCP-01, review).
- `euc_engine_mcp/src/http.rs`: streamable HTTP at `/mcp` with sessions, `eucalyptus-mcp serve
  --http`, `mcp.http_bind` live (MCP-04, review).
- `euc_engine_mcp/src/sync_lane.rs`: `SyncLane`, `SyncHandle`, `SyncTicket`, drained at the
  kernel's new `FramePhase::AgentSync` within `mcp.sync_budget_us` (MCP-05, review).
- `euc_agent_surface/src/contract.rs`: tool examples checked against their schemas for every
  served tool, and the catalogue export (`eucalyptus-mcp catalogue`) (MCP-09, review).
- **Missing:** audit export to the provenance index, a live-world surface on the sync lane, `Process`/`ProcessGpu`/`Networked` sessions, `run_until` and input injection,
  `euc://` resources, the other surfaces on `#[agent_tool]`, versioned schemas sent to clients, the typed client,
  server-sent events over HTTP, search tools. Settings: 21 keys, 12 live.

## Work packages

### MCP-01 `#[agent_tool]` macro

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | REFL-02 | review |

**Goal.** A module declares a tool as an annotated function; the macro generates its `ToolDesc`
(schema from the argument type's `Reflect` info, description from the doc comment, the permission
and the version), so surfaces stop hand-writing JSON Schemas.

**Read first.** Module spec API sketch and task slicing step 2; `euc_agent_surface/src/schema.rs`;
REFL-02's derive and `TypeInfo`; `euc_verify_harness_macros` for proc-macro conventions.

**Change.** New crate `euc_agent_surface_macros` (proc-macro, L0, `PEERS` edge to
`euc_agent_surface`). Port `engine_*` tools to it as the proof; leave the rest for their owners.

**API.**

```rust
/// Lists the modules in the catalogue.
#[agent_tool(name = "engine_modules", permission = Read, version = 1)]
fn engine_modules(ctx: &CallContext, args: ModulesArgs) -> Result<ToolOutput, ToolError>;
```

**Tests.** Generated schema equals the hand-written one for each ported tool; ten compile-fail cases
(missing doc comment, non-`Reflect` argument, unknown permission, bad name, …) with messages that name
the problem.

**Done when.** `cargo test -p euc_agent_surface -p euc_agent_surface_macros -p euc_engine_mcp`;
`cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Tool names and schemas the ported tools expose are unchanged (existing contract and
stdio tests pass untouched).

### MCP-02 Capability tokens and quotas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** A server started for a task grants only that task's permissions through a short-lived
token, and calls over quota fail cleanly (EMCP-D4).

**Read first.** Module spec Security and the EMCP-D4 decision; `Grants` in `euc_agent_surface`.

**Change.** `src/token.rs` in `euc_agent_surface`: ed25519-signed tokens with permissions, task id,
expiry; a dev issuer in `eucalyptus-mcp` that signs with a key generated per run (never stored in
the repository). Quotas per token from `mcp.quota_*`.

**Tests.** `expired_token_refused`, `token_without_permission_refused`, `tampered_token_refused`,
`quota_exceeded_is_tool_error`, every refusal audited once.

**Settings.** `mcp.token_ttl_s`, `mcp.quota_calls_per_min`, `mcp.quota_capture_mb`,
`mcp.quota_session_cpu_s` live.

**Done when.** `cargo test -p euc_agent_surface -p euc_engine_mcp`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** `--read-only` and today's grant-all default keep working for a person's own session.

### MCP-03 Hash-chained, signed audit segments

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** The audit log is written in segments, each entry chained by hash to the one before and each
closed segment signed, so a deleted or edited entry is detected (EMCP-D5).

**Read first.** Module spec Audit log; `audit.rs`.

**Tests.** `edited_entry_breaks_chain`, `deleted_entry_detected`, `segment_rolls_at_size`,
`old_jsonl_still_reads`.

**Settings.** `mcp.audit_segment_mb`, `mcp.audit_segment_s`, `mcp.audit_keep_segments`,
`mcp.audit_fsync_ms` live.

**Done when.** `cargo test -p euc_agent_surface`; `cargo run -p xtask -- ci`.

**Review.** Every call, denied or invalid included, still makes exactly one entry (invariant 2).

### MCP-04 Streamable HTTP transport

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MCP-02 | review |

**Goal.** `eucalyptus-mcp --http` serves the same registry over MCP streamable HTTP on loopback, so
harnesses that prefer HTTP and several clients at once can connect.

**Read first.** Module spec Transports; `mcp.rs`.

**Change.** Hand-written on std or an existing workspace HTTP dependency if one exists (check
`Cargo.toml`); bind from `mcp.http_bind`, refusing anything but loopback unless a token is required.

**Tests.** The stdio reference flow (`tests/stdio.rs`) repeated over HTTP; `non_loopback_without_token_refused`.

**Settings.** `mcp.http_bind` live.

**Done when.** `cargo test -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** No TLS here; remote use goes through a person's tunnel. No new network use by the studio.

### MCP-05 Sync lane on the kernel's `AgentSync` phase

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-09 | review |

**Goal.** Tool calls that touch a live world run at the kernel's `AgentSync` phase within
`mcp.sync_budget_us`, instead of on the server's thread or the studio's own frame code.

**Read first.** Module spec task slicing step 4; KERN-09; `sessions.rs`; editor-shell's agent serve
loop.

**Tests.** `call_runs_only_in_agent_sync`; a budget test on a fake clock (`over_budget_call_deferred`);
loom model of the queue if the queue is lock-free.

**Done when.** `cargo test -p euc_engine_mcp -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** No handler touches a `World` outside the phase or a paused session (invariant 1).

### MCP-06 Process sessions and warm pools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | MCP-05 | todo |

**Goal.** A session can run a game plugin in a child process (crash isolated, memory capped), with a
warm pool for fast starts, `run_until` and input injection, and call-log replay.

**Read first.** Module spec Sessions and task slicing step 8; `sessions.rs`; the kernel's headless
`App`.

**Tests.** `process_session_survives_game_panic`, `replayed_call_log_gives_same_hash`, `pool_reuses_warm_process`.

**Settings.** `mcp.session_pool_size`, `mcp.session_default_wall_s`, `mcp.session_default_memory_mb`,
`mcp.deterministic_workers` live.

**Done when.** `cargo test -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Child processes are killed on server exit; no orphan survives a test.

### MCP-07 Resource store and capture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | MCP-06 | todo |

**Goal.** Large results (captures, traces, dumps) go to an `euc://` resource store with paging, and
inline results never exceed `mcp.inline_result_max_bytes`.

**Tests.** `large_result_becomes_resource`, paging tests, capture bench row.

**Done when.** `cargo test -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Store size capped by `mcp.resource_store_max_mb`.

### MCP-08 Typed client

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | MCP-01 | todo |

**Goal.** `euc_engine_mcp_client` is generated from the catalogue so Rust code (verification, bots,
tests) calls tools with typed arguments over stdio, HTTP or in process.

**Tests.** Parity test: the same calls over three transports give equal results.

**Done when.** `cargo test -p euc_engine_mcp_client`; `cargo run -p xtask -- ci`.

**Review.** Generated code is committed only if the module spec says so; otherwise built by
`build.rs` from the catalogue.

### MCP-09 Contract-test generator and catalogue export

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | MCP-01 | review |

**Goal.** Every tool's examples become contract tests automatically, and the catalogue exports for
verification's `DocFreshness` check.

**Tests.** A tool whose example no longer validates fails the generated test.

**Done when.** `cargo test -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Generated tests cannot be skipped per tool without a recorded reason.

**Built (review).** `euc_agent_surface/src/contract.rs` (`check_contract`, `contract_examples`),
`ToolDesc::examples` and `#[agent_tool(example = ...)]`, examples on every tool with a required
argument, `Registry::export_catalogue` and `eucalyptus-mcp catalogue`; `tests/contract.rs` with its
`WAIVED` list (empty).

### MCP-10 Networked sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | MCP-06, KERN-10, REPL-03 | todo |

**Scope.** A session that runs a server and N headless clients over loopback with a link conditioner,
for net scenarios and the 16-client soak (VER-05).

**Spec.** Module spec Sessions (`Networked`).

### MCP-11 `ProcessGpu` sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MCP-06 | todo |

**Scope.** Sessions with a GPU device for captures and visual checks, scheduled so GPU sessions do not
oversubscribe one adapter.

**Spec.** Module spec Sessions.

### MCP-12 Subscriptions and search tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MCP-07 | todo |

**Scope.** Resource subscriptions for long runs, spec, symbol and decision search over
`euc_knowledge`'s index, tool profiles.

**Spec.** [Evolution path](../../modules/ai-tooling/engine-mcp.md#evolution-path) v2.

### MCP-13 Fleet-scale sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | MCP-10 | todo |

**Scope.** Session pools across machines for live-ops investigations and large soaks.

**Spec.** [Evolution path](../../modules/ai-tooling/engine-mcp.md#evolution-path).

### MCP-14 v3 surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | MCP-13 | todo |

**Scope.** Everything in the module spec's v3 row.

**Spec.** [Evolution path](../../modules/ai-tooling/engine-mcp.md#evolution-path) v3.

### MCP-15 Session access for module surfaces

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Scope.** Half the module surfaces `euc_engine_mcp` hosts (`ai_*`, `anim_*`, `ecs_*`, `input_*`,
`kernel_*`, `light_*`, `nav_*`, `physics_*`, `vfx_*`) work on a headless session through its
`Sessions`. Give a module's own surface a way to reach a session's app and world by id without
depending on `euc_engine_mcp`: a small trait or handle in `euc_agent_surface` (no `host` needed) or
in `euc_kernel`, which the host implements over `Sessions` and passes to the surface when it
registers it. Port `kernel_*` onto it first as the proof. A dedicated or persistent-world server
then hosts `mem_*`, `kernel_*` and `physics_*` without linking the whole MCP host.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live" and
EMCP-D6.

**Note (2026-10-24).** The access is `euc_agent_surface::session` (`SessionAccess`, `SessionMut`),
and `physics_*` is the proof (PHYS-15), not `kernel_*`: `euc_kernel` is at L0 like
`euc_agent_surface`, so its port needs the peer edge `("euc_kernel", "euc_agent_surface")` in
`engine/layers.ron`, a protected file whose change waits on the protected-file review. The
`kernel_*` port is ready to apply once the edge is approved (KERN's migration WP). The edge was
approved and the port applied in KERN-14.

### MCP-16 Agent code stays out of shipping and server builds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | review |

**Scope.** `xtask check-deps` refuses a non-dev dependency on `euc_agent_surface` from a crate
below L6 unless it is `optional = true` and only a `tools` feature turns it on, so "shipping and
server builds carry no agent code" is a rule CI enforces. Every current crate already complies.
Recorded by the protected-file review of the kernel and ECS edges (KERN-14, ECS-15).

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live";
README §7.1 rule 6.

**Built.** `xtask/src/agent_code.rs`, run by `check-deps` as "agent code check": from `cargo
metadata`, every workspace crate below L6 with a normal, build or target-specific dependency on
`euc_agent_surface` must mark it optional, and no feature but `tools` may turn it on (`dep:`, the
implicit feature, or `euc_agent_surface/<feature>`; the weak `?/` form is allowed). Unit tests
cover each refusal; `workspace_crates_keep_agent_code_behind_tools` checks the workspace.

## Module rules for implementers

1. MCP never writes source files; tools write only the outputs their descriptors declare.
2. Every call makes exactly one audit entry.
3. Input is validated before a handler runs, and handlers never panic on any input.
4. A schema change bumps the tool's version; a breaking change keeps the old version for one phase.
5. No model is called and no credential lives in the repository.
6. This crate hosts only cross-module tools: `engine_*`, `session_*`, `tasks_*`, `games_*`, the
   studio and `probe`. A module's surface lives in its own crate behind `tools` and is registered
   here (build README rule 12).
