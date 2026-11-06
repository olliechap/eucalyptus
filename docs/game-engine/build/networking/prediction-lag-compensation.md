# Prediction and lag compensation build spec (`euc_netcode`)

| | |
|---|---|
| Module spec | [networking/prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md) |
| Crates | `euc_netcode`, `euc_netcode_macros`; not built |
| Level now | not started |
| Next level | v1: 16 players at 60 Hz (P3b), rollback mode (P4), v2 at 150 players (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. *Input* already has `InputFrame` with sub-tick edges, the codec and redundancy;
physics will have snapshots and the rewind buffer (PHYS-07, PHYS-08). Settings: 21 keys, none live.

## Work packages

### NETC-01 Clock sync

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | KERN-10 | todo |

**Goal.** `ClockSync` with time dilation from the server's `ServerTimingReport` at a fixed 60 Hz, so
clients run ahead of the server by RTT plus a buffer.

**Read first.** Module spec "Clock sync and time dilation". Do not negotiate 128 Hz here.

**Tests.** The 100 ms RTT-step test (converges without a jump).

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Dilation bounded by the module spec's limits.

### NETC-02 Input sending and the server jitter buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-01, INPUT-09 | todo |

**Goal.** Clients send input frames with redundancy; the server buffers them per client, drops
out-of-window frames and synthesises missing ones with the flag set.

**Read first.** reviews/input09-expansion-review.md: netcode adds its `input` channel and
`.schema(euc_input::INPUT_SCHEMA_NAME, schema.hash())` to both ends' layouts in one helper, so the
channel never exists without its schema; on `Disconnected(LayoutMismatch)` the client logs its
layout hash and schema names.

**Tests.** Losing 5 consecutive packets still delivers every tick; out-of-window inputs dropped.

**Done when.** `cargo test -p euc_netcode -p euc_input`; `cargo run -p xtask -- ci`.

**Review.** Synthesised input is visible to anti-cheat.

### NETC-03 Prediction and reconciliation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | NETC-02, ECS-10, PHYS-07, REPL-08, PHYS-18 | todo |

**Goal.** `PredictedComponent`, a history ring, `Reconciler` and `PredictionSet`: the client
predicts its pawn, compares with the server state, and re-simulates from the correction tick with
physics' `step_subset`. A client's physics world keeps awake unlisted dynamic bodies few (local cosmetic dynamics in their own `PhysicsWorld`, or on layers predicted bodies do not collide with); `bench_resim_window`'s scene states their count, and `bench_step_subset_quiet` is the physics figure it is read against.

**Tests.** Property test: re-simulation matches the server; misprediction rows (< 5 cm for 99%).

**Done when.** `cargo test -p euc_netcode -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Re-simulation has no side effects outside predicted state.

> **ECS-10 contract (delegated review, 2026-11-06).** `restore_columns` puts the set's values
> back on the captured entities that are still alive, and changes nothing else. It never
> spawns, despawns, revives or re-parents, and never moves ids. So NETC-03 owns predicted
> spawns and despawns, and its expansion decides how they work. The expected design:
> - A predicted despawn is deferred. The entity leaves `PredictionSet` queries through a marker,
>   and it is despawned when the server confirms the despawn or the window passes.
> - A predicted spawn newer than the rollback tick is despawned before re-simulation, or it is
>   matched by its prediction key. It is never matched by its `Entity`.
>
> Rules for `PredictionSet` systems:
> - They do not insert or remove `ChildOf`.
> - Their results do not depend on `Changed` or `Added` of rolled-back components.
> - Their results do not depend on iteration order across entities.
>
> Re-simulation captures every tick again, so a rollback over N ticks costs one restore and N
> captures.

### NETC-04 Visual smoothing and first-time events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-03 | todo |

**Goal.** `NetVisualOffset` hides corrections over a few frames, and `first_time_predicted` stops
re-simulated ticks from re-firing footsteps, sounds and effects.

**Tests.** A re-simulated tick emits no second footstep.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Smoothing never affects simulation state.

### NETC-05 Interpolation of remote pawns

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | todo |

**Goal.** `InterpolationBuffer` for remote pawns and props with adaptive delay and a starvation
counter.

**Tests.** `bench_interp_450`; starvation counter on the `cross_continent` conditioner profile.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Extrapolation capped.

### NETC-06 Lag compensation and hit verdicts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PHYS-08, GAME-13, PHYS-19 | todo |

**Goal.** `LagCompensator` checks `HitClaim`s against rewound hitboxes (≤ 250 ms) and returns
`HitVerdict`s, with sub-tick fire times.

**Tests.** Negative tests (claims outside the window, behind cover); the destroyed-cover fixture; the
16-player hit-registration suite (≥ 99% agreement at ≤ 150 ms RTT).

**Done when.** `cargo test -p euc_netcode -p euc_physics -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** A person reviews: the client never decides a hit. The server takes each shot's origin and direction from gameplay's `aim_of` (eye from
`eye_of`) on the shooter's state at the fire tick; a claim's `origin` is compared with it, never used.

### NETC-07 Projectiles, favour cap and cover rule

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-06 | todo |

**Goal.** Projectile lag compensation, a cap on how much the shooter is favoured, and the cover rule.

**Tests.** A target in cover longer than `cover_grace_ms` rejects; a legal sub-tick shot confirms.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Settings bounds enforced on the server.

### NETC-08 Agent surface and net captures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-06 | todo |

**Goal.** `netcode.*` tools (prediction stats, hit traces) and `.mnetcap` captures for bug reports.

**Tests.** Contract tests.

**Done when.** `cargo test -p euc_netcode -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Captures contain no tokens.

### NETC-09 Rollback sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-03, ECS-23 | todo |

**Scope.** `RollbackSession` for small deterministic games, separate from the shooter path. Gate:
checksum test; a person reviews the determinism requirement.

**Spec.** Task slicing step 8.

### NETC-10 150-player benches and owned vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | NETC-07, VEH-14 | todo |

**Scope.** `bench_rewind_150x60` and `bench_rewind_48x128` inside budget; adaptive buffers; projectile
catch-up; owned vehicle prediction.

**Spec.** Task slicing step 9; Evolution path v2.

### NETC-11 v3: 128 Hz pockets and handoff

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | NETC-10, REPL-16 | todo |

**Scope.** 128 Hz in the densest pockets with 150 players; prediction survives shard handoff by
input replay.

**Spec.** Evolution path v3.

## Module rules for implementers

1. The server decides every outcome; the client predicts and is corrected.
2. Re-simulation is deterministic and side-effect free.
3. Networking code gets a person's review.
