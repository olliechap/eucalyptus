# Replication build spec (`euc_replication`)

| | |
|---|---|
| Module spec | [networking/replication.md](../../modules/networking/replication.md) |
| Crates | `euc_replication`, `euc_replication_macros`, `euc_replication_mesh` (P7); none built |
| Level now | not started |
| Next level | v1 for the multiplayer slice (P3b), v2 at 150 players (P6), server meshing (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. Under option C, replication is the core of P3b: it puts the single-player slice
(P3a) on the network. Settings: 14 keys, none live.

## Work packages

### REPL-01 API skeleton and macros crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | TRAN-01 | todo |

**Goal.** `euc_replication` (L3) and `euc_replication_macros` with the module spec's public types as
stubs, in the workspace and `LAYERS`, with a client and server plugin that do nothing yet.
`euc_replication_macros` provides `#[derive(Replicated)]` (helpers `replicated`, `net`) and
`#[rpc]`.

**Done when.** `cargo build -p euc_replication`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Types match the module spec's API sketch.

### REPL-02 Registry and `#[replicated]`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-01, REFL-04 | todo |

**Goal.** Components marked `#[replicated]` (with quantisation, priority and owner-only attributes)
register from reflection, with a schema hash for the handshake and codec binding through `NetCodec`.

**Tests.** Unit tests; a schema golden; a fixture component's `TypeInfo` carries `replicated`,
`replicated.*` and `net.*` (the REFL-04 keys), and `T::DESC` equals the runtime parse of those attrs;
`#[replicated]` without the derive and an unknown key are compile errors (`compile_fail` doctests).

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Registration order is sorted; the hash is stable across builds.

### REPL-03 Full-state replication (the oracle)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-02, ECS-09 | todo |

**Goal.** Every relevant entity's full state every tick, client apply, `NetEntity` maps, spawn and
despawn. Slow on purpose: later steps test against it.

**Tests.** Integration test with 4 clients on loopback.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Kept as a test oracle after deltas land.

### REPL-04 Baselines and deltas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-03, ECS-11 | todo |

**Goal.** Delta encoding against acked baselines with a state cache ring.

**Tests.** Delta round-trip property test; convergence against REPL-03 under loss.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** No state change is lost when baselines are dropped.

### REPL-05 RPCs and validators

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-02 | todo |

**Goal.** `#[rpc]` client-to-server and server-to-client calls with server-side validators and rate
limits.

**Tests.** Security tests; robustness tests on RPC decode.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Every client-to-server RPC has a validator.

### REPL-06 Interest management

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | REPL-04 | todo |

**Goal.** A spatial grid, relevancy classes, hysteresis and dormancy at 16 clients.

**Tests.** Relevancy unit tests; P3 mission budget rows.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Policy hook ready for anti-cheat's visibility rules (REPL-14).

### REPL-07 Priorities and the bandwidth budgeter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-06 | todo |

**Goal.** Priority accumulation and a per-client budget (≤ 24 KB/s average downstream on the slice).

**Tests.** Fairness property test; bandwidth goldens.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** No entity starves indefinitely.

### REPL-08 Ownership and netcode sinks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | todo |

**Goal.** Ownership and authority, with sinks that hand predicted and interpolated components to
netcode.

**Tests.** The vehicle-entry style ownership transfer test (on a generic prop).

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Authority changes only on the server.

### REPL-09 Replay log

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | todo |

**Goal.** The server records the replicated stream to a log that plays back as a spectator client.

**Tests.** Replay golden.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Log format versioned.

### REPL-10 Join in progress

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-06 | todo |

**Goal.** A client joining mid-session catches up with blob transfer of large state on the `blob`
channel (`Reliable { ordered: false }`), in messages within the channel's limit (256 KB at most),
under the joining client's send budget. QUIC is not used (reviews/tran05-phase-decision.md).

**Tests.** The JIP budget test at 16 clients.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Catch-up does not starve other clients' budgets.

### REPL-11 Tooling and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-07 | todo |

**Goal.** `repl.*` tools (per-entity bandwidth, relevancy for a client, priorities) and per-component
bandwidth goldens that flag outliers.

**Tests.** Contract tests.

**Done when.** `cargo test -p euc_replication -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Outlier flags name the component.

### REPL-14 Visibility policy hook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REPL-06 | todo |

**Goal.** A `RelevancyPolicy` hook anti-cheat implements, so a client never receives an entity the
policy drops.

**Tests.** The policy drop test.

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Policy runs before priority.

### REPL-12 Serialise-once cache and parallel packet build

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | REPL-07 | todo |

**Scope.** Serialise each component once per tick and build packets in parallel. Gate:
`bench_repl_150x60`, `bench_repl_48x128`.

**Spec.** Task slicing step 10.

### REPL-13 Fair accumulators, quantisation profiles and JIP at 150

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | REPL-12 | todo |

**Scope.** Fairness guarantees, distance-based quantisation, dormancy at scale, JIP at 150 players,
replay compression with trained dictionaries.

**Spec.** Evolution path v2.

### REPL-15 Shard map and ghosts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | REPL-13 | todo |

**Scope.** `euc_replication_mesh`: shard map, ghost entities across borders.

**Spec.** Task slicing step 13.

### REPL-16 Handoff protocol and gateways

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | REPL-15 | todo |

**Scope.** Model-checked `ShardHandoff`, gateway pipeline, cross-shard damage events, live
rebalancing.

**Spec.** Task slicing step 13.

## Module rules for implementers

1. The server is authoritative; clients never decide replicated state.
2. Full-state replication (REPL-03) stays as the oracle every optimisation is tested against.
3. Decoding hostile bytes never panics.
4. Networking code gets a person's review (phase 3 risk table).
