# Behaviour build spec (`euc_behavior`)

| | |
|---|---|
| Module spec | [game-ai/behavior.md](../../modules/game-ai/behavior.md) |
| Crates | `euc_behavior` (L3); `euc_behavior_intent` and `euc_inference` are specified, not built |
| Level now | v1 in progress: brain runtime (scheduler, blackboard, trees, state machines, brain asset), perception, bot actions through gameplay |
| Next level | v1 combat bots for the 3D slice (P3a), server bot fill (P3b), v2 civilians and the city (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs`: `ResponseCurve`, `CrowdScore::judge`, `combat_enabled`; `scheduler.rs` (BEH-01),
  `blackboard.rs` (BEH-02), `tree.rs` (BEH-03), `hsm.rs`, `asset.rs` and `runtime.rs` (BEH-08),
  `perception.rs` (BEH-05), `actions.rs` and `tasks.rs` (BEH-04); the bot controller is
  `euc_gameplay/src/bots.rs` and the arena test `euc_gameplay_weapons/tests/arena.rs`.
- Bounded path cost in position queries (BEH-18, review): the `PathCost` test runs
  `PathCostQuery` with a node limit and counts its expansions against the budget.
- Cover and EQS (BEH-06), squads and combat (BEH-07) and the debugger (BEH-09) are in review.
- **Missing:** threat maps, the studio's debugger panel, brains that request paths. Settings: the scheduler's three keys
  and `ai.perception_rays_per_tick` are live.

The 3D slice's bots are the largest new piece of work in P3a. They use the same gameplay path as
players (GAME-04), so a bot can never do what a player cannot.

## Work packages

### BEH-01 API skeleton and brain scheduler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | ECS-03 | review |

**Goal.** `Brain` components with LOD intervals and phase offsets, a decide budget per tick and
event wake-up, as the frame everything else plugs into.

**Read first.** Module spec API sketch and task slicing steps 1 and 2; ECS typed queries (ECS-02/03).

**API.** `Brain { asset: BrainAssetId, lod: BrainLod, next_think: Tick }`, `BrainScheduler` with
`decide_budget_us`, `wake(entity, reason)`.

**Tests.** Scheduler unit tests; the 5,000-brain budget test; phase offsets spread thinks evenly.

**Settings.** The scheduler's keys become live.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Deterministic: same seed, same think order.

### BEH-02 Blackboard

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-01, REFL-02 | review |

**Goal.** Typed blackboards with cooked layouts and offsets, change bits for observers, and squad
blackboards.

**Tests.** Property test against a `BTreeMap` model; change bits fire once per change.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** No hash iteration order reaches behaviour.

### BEH-03 Behaviour tree runtime

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | BEH-02 | review |

**Goal.** A cooker from RON to a flat binary tree, an interpreter that resumes running nodes, observer
aborts, and a task registry games extend.

**Tests.** Property test against a naive interpreter; `bench_bt_resume`; random-bytes robustness on
the cooked loader.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Tasks are data plus registered Rust functions; no game names in the engine.

### BEH-04 Actions through gameplay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-03, GAME-04 | review |

**Goal.** `BrainActions` (move to, aim at, fire, reload, use) become `MoveIntent` and actions through
gameplay's AI controller, so an arena bot moves and fires exactly as a player does.

**Tests.** The arena test: a bot reaches a point and hits a target through the gameplay path.

**Done when.** `cargo test -p euc_behavior -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** No direct writes to transforms or health from behaviour.

### BEH-05 Perception

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | BEH-01, PHYS-03 | review |

**Goal.** Sight with batched raycasts, hearing from `Stimulus` events (gameplay loudness), awareness
and memory, and an information-hiding view so bots only act on what they could perceive.

**Tests.** The information-hiding property test; the perceive budget row.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Bots never read another entity's state except through perception.

Still open:
- `bench_perceive` measures about 0.93 ms on the 4-vCPU CI machine, over the 0.35 ms target and the 0.5 ms hard limit; batching rays across observers is the next step. Since its baseline landed (reviews/budgets-pr305-review.md), the nightly perf gate reports the miss.

### BEH-06 Cover and environment queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | BEH-05, NAV-04 | review |

**Goal.** A cover cook processor and `CoverIndex`, plus an EQS runtime (generate, filter, score) with
a small library (cover from threat, flank point, retreat).

**Tests.** The flank and cover golden scenarios.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Queries run in the decide budget, sliced across ticks.

### BEH-07 Squads, combat library and difficulty tiers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | BEH-04, BEH-06 | review |

**Goal.** Squad roles and attack tokens, combat trees, aim error and reaction-time models with
difficulty tiers, so the slice has fair, readable bots.

**Tests.** The combat arena integration test; a 10-minute bot soak with no stuck bots.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Difficulty only changes perception, reaction and aim error, never rules.

### BEH-08 State machines and the brain asset

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-03 | review |

**Goal.** Data-driven hierarchical state machines and one brain asset format holding trees, machines
and blackboard layouts.

**Tests.** HSM transition tests; asset round trip and robustness test.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** The asset format is versioned.

### BEH-09 Debugger, traces and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-07 | review |

**Goal.** Per-brain traces (decisions, tree path, perception) recorded in headless runs, debug draw,
and `ai.*` tools to inspect a brain and replay its trace.

**Tests.** Contract tests; a trace of the arena test is stable across runs.

**Done when.** `cargo test -p euc_behavior -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Traces cost nothing when off.

### BEH-10 Server bot fill

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | BEH-07, KERN-10 | todo |

**Goal.** Bots run on the dedicated server as players with their own controllers, filling a 16-client
session for the net soak.

**Tests.** A headless server with 12 bots and 4 simulated clients runs 10 minutes in budget.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** Bots carry the `BOT` input flag; anti-cheat treats them like players.

### BEH-11 Utility runtime and civilians

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | BEH-08 | todo |

**Scope.** SoA utility evaluation and a civilian library. Gate: the civilian plaza test.

**Spec.** Task slicing step 10.

### BEH-12 GOAP and smart objects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | BEH-11 | todo |

**Scope.** A GOAP planner with caching, smart objects, the driver task. Gate: GOAP property tests;
plan bench.

**Spec.** Task slicing step 11.

### BEH-13 Threat maps and AI LOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BEH-12 | todo |

**Scope.** Threat maps and full AI LOD tiers at about 1,100 brains. Gate: P5 city soak budgets.

**Spec.** Task slicing step 12.

### BEH-14 Population hand-off

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | BEH-13 | todo |

**Scope.** The interface population uses to promote virtual agents into brains and back.

**Spec.** Population spec's tier section.

### BEH-15 Intent layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | BEH-13 | blocked: decision (a person approves on-device inference and the runtime's licence) |

**Scope.** `euc_inference`, `IntentGate`, context builder, budget, filters, fallback barks, one
on-device backend, replay recording. Gate: red-team suite, latency gate, a person's sign-off.

**Spec.** Task slicing step 13.

### BEH-16 Bot fill in fast sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | BEH-10, BEH-13 | todo |

**Scope.** Server bot fill in 128 Hz sessions of up to 48.

**Spec.** Evolution path v2.

### BEH-17 v3: 150-participant bot fill and persistent memory

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | BEH-16 | todo |

**Scope.** Bot fill at 128 Hz with 150 participants, persistent NPC memory, learned scorers behind
`BrainActions` (approved by a person, off in deterministic and competitive modes).

**Spec.** Evolution path v3.

### BEH-18 Bounded path cost in position queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | NAV-12, BEH-06 | review |

**Goal.** The EQS `PathCost` test uses navigation's bounded cost query, and counts the nodes it
expands against `ai.eqs_evals_per_tick`, so one query cannot run an unbounded search inside the
decide budget. It lands before behaviour v1 is marked done.

**Tests.** The cover and flank golden scenarios still pass; a query against an unreachable target
stays within the budget; the scheduler's per-tick spend includes the nav expansions.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Queries run in the decide budget, sliced across ticks.

### BEH-19 Move the `ai_*` agent surface into `euc_behavior`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | review |

**Scope.** The `ai_*` tools live in `euc_engine_mcp/src/ai.rs` today. Move them into `euc_behavior`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

## Module rules for implementers

1. Bots act only through the gameplay path players use.
2. Bots know only what perception gives them.
3. Behaviour is deterministic from seed and inputs; learned parts are off in deterministic and
   competitive modes.
