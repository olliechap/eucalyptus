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
- Bounded path cost in position queries (BEH-18, done): the `PathCost` test runs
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
| P3a | M | ECS-03 | done |

**Goal.** `Brain` components with LOD intervals and phase offsets, a decide budget per tick and
event wake-up, as the frame everything else plugs into.

**Read first.** Module spec API sketch and task slicing steps 1 and 2; ECS typed queries (ECS-02/03).

**API.** `Brain { asset: BrainAssetId, lod: BrainLod, next_think: Tick }`, `BrainScheduler` with
`decide_budget_us`, `wake(entity, reason)`.

**Tests.** Scheduler unit tests; the 5,000-brain budget test; phase offsets spread thinks evenly.

**Settings.** The scheduler's keys become live.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Deterministic: same seed, same think order.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-a.md` A8 (doubled sample, passed); record `reviews/done-sweep/BEH-01.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### BEH-02 Blackboard

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-01, REFL-02 | done |

**Goal.** Typed blackboards with cooked layouts and offsets, change bits for observers, and squad
blackboards.

**Tests.** Property test against a `BTreeMap` model; change bits fire once per change.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** No hash iteration order reaches behaviour.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-a.md` A8 and A11 (full read); record `reviews/done-sweep/BEH-02.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### BEH-03 Behaviour tree runtime

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | BEH-02 | done |

**Goal.** A cooker from RON to a flat binary tree, an interpreter that resumes running nodes, observer
aborts, and a task registry games extend.

**Tests.** Property test against a naive interpreter; `bench_bt_resume`; random-bytes robustness on
the cooked loader.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Tasks are data plus registered Rust functions; no game names in the engine.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B9; record `reviews/done-sweep/BEH-03.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### BEH-04 Actions through gameplay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-03, GAME-04 | done |

**Goal.** `BrainActions` (move to, aim at, fire, reload, use) become `MoveIntent` and actions through
gameplay's AI controller, so an arena bot moves and fires exactly as a player does.

**Tests.** The arena test: a bot reaches a point and hits a target through the gameplay path.

**Done when.** `cargo test -p euc_behavior -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** No direct writes to transforms or health from behaviour.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B9 to B14; record `reviews/done-sweep/BEH-04.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### BEH-05 Perception

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | BEH-01, PHYS-03 | done |

**Goal.** Sight with batched raycasts, hearing from `Stimulus` events (gameplay loudness), awareness
and memory, and an information-hiding view so bots only act on what they could perceive.

**Tests.** The information-hiding property test; the perceive budget row.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Bots never read another entity's state except through perception.

Still open:
- `bench_perceive` measures about 0.93 ms on the 4-vCPU CI machine, over the 0.35 ms target and the 0.5 ms hard limit; batching rays across observers is the next step. Since its baseline landed (reviews/budgets-pr305-review.md), the nightly perf gate reports the miss (BEH-20).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-a.md` A9 and A12 (full read), with BEH-20 filed for the perceive budget; record `reviews/done-sweep/BEH-05.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### BEH-06 Cover and environment queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | BEH-05, NAV-04 | done |

**Goal.** A cover cook processor and `CoverIndex`, plus an EQS runtime (generate, filter, score) with
a small library (cover from threat, flank point, retreat).

**Tests.** The flank and cover golden scenarios.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Queries run in the decide budget, sliced across ticks.

**Fixed in the done sweep** (`reviews/done-sweep/batch10-ruling-b.md` B4). `CoverIndex::query`
takes its cell range from the clamped radius, so a negative radius finds nothing instead of
panicking in `BTreeMap::range`. A query definition built in code, added with `EqsLibrary::add` or
started with `EqsScheduler::submit`, is checked with `EqsQueryDef::validate` before it generates,
and one the check refuses ends empty, so an oversized ring or grid never allocates in the tick.
Tests: `a_negative_cover_radius_finds_nothing` and
`a_query_built_in_code_that_validation_refuses_ends_empty` (`tests/cover.rs`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch10-ruling-b.md` B4 and its addendum B15 (c529742d clamps the cover radius and refuses unvalidated queries in the tick; daf48925 bounds the grid's size in f64 before any cast), and the Decision Maker's acceptance of the B15 fix; record `reviews/done-sweep/BEH-06.md`; merged in #537 (81f84b32), with its logs `ci-logs/b10-ci-c529742d.log`, `ci-logs/b10-dbg-c529742d.log`, `ci-logs/b10-mutations-c529742d.log`, `ci-logs/b10-mutations-5649bbdd.log`, `ci-logs/b10-targeted-5649bbdd.log`, `ci-logs/b10-targeted-77160db6.log`, `ci-logs/b10-targeted-4700b06a.log`. Every dependency is `done`.

### BEH-07 Squads, combat library and difficulty tiers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | BEH-04, BEH-06 | done |

**Goal.** Squad roles and attack tokens, combat trees, aim error and reaction-time models with
difficulty tiers, so the slice has fair, readable bots.

**Tests.** The combat arena integration test; a 10-minute bot soak with no stuck bots.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Difficulty only changes perception, reaction and aim error, never rules.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B9 to B14 (held for evidence, now met), with its ten-minute release bot soak `bot_soak_ten_minutes` logged in `ci-logs/done-sweep/extra-b12-beh07.log`:7 to :9 (`test bot_soak_ten_minutes ... ok`, `1 passed`, ten simulated minutes in 3.30 s) and BEH-21 filed to run it nightly; record `reviews/done-sweep/BEH-07.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### BEH-08 State machines and the brain asset

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-03 | done |

**Goal.** Data-driven hierarchical state machines and one brain asset format holding trees, machines
and blackboard layouts.

**Tests.** HSM transition tests; asset round trip and robustness test.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** The asset format is versioned.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B6 (doubled sample, read in full); record `reviews/done-sweep/BEH-08.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### BEH-09 Debugger, traces and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BEH-07 | done |

**Goal.** Per-brain traces (decisions, tree path, perception) recorded in headless runs, debug draw,
and `ai.*` tools to inspect a brain and replay its trace.

**Tests.** Contract tests; a trace of the arena test is stable across runs.

**Done when.** `cargo test -p euc_behavior -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Traces cost nothing when off.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B2, B2 fixed in #564 (eadbfd2b) and checked by the Decision Maker, with `ci-logs/agent19-beh09-targeted-6a85206.log` and the old-code log `ci-logs/agent19-beh09-oldcode-36011db.log`; record `reviews/done-sweep/BEH-09.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 7545d490 and the fix at #564's head). Every dependency is `done`.

### BEH-10 Server bot fill

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | BEH-07, KERN-10 | done |

**Goal.** Bots run on the dedicated server as players with their own controllers, filling a 16-client
session for the net soak.

**Tests.** A headless server with 12 bots and 4 simulated clients runs 10 minutes in budget.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Built.** Planned in the BEH-10 plan and ruled in `reviews/beh10-plan-review.md` (GO with
conditions S1 to S4, I1 to I5, A1 to A5, R1 and R2).
- **Seats (S1, S2, S4).** `euc_transport::ConnectionId::local_seat(n, generation)`,
  `is_local_seat`, `seat` and `LOCAL_SEAT_BASE` (`0xFFFF_0000`), with a const assertion that the
  largest transport id (generation 1023 above the last 14-bit slot) is below it. `Endpoint`'s
  `connection` and `connection_mut` return `None` for a seat, so a send, a kick or a packet log
  on one does nothing, even when its low bits name a live slot (`a_local_seat_is_never_a_connection`,
  which also runs `allocate` through three wraps of the generations). A seat number refilled takes
  its next generation (1 to 255, then 1). Seats sort after every client; nothing depends on it,
  and the netcode and seat docs say so.
- **Registry (S3).** `euc_netcode::LocalSeats` (sorted live seats, `open`, `close`, `take_left`),
  installed by the netcode server plugin; `bots_to_fill(fill, clients)`. The host passes the live
  seats with the transport's connections to `AntiCheatServer::tick`, so a closed seat is in
  `InspectCtx::left` on the next tick.
- **Frames (I1, I2, A4).** `euc_gameplay::frame_from_intent` writes an intent as the frame
  `intent_from_frame` reads back, through `InputFrame::quantized`
  (`a_bots_frame_reads_back_as_its_intent`: within quantisation, stick in the unit disc).
  `euc_gameplay_net::BotSeatsPlugin` adds `gameplay_net.bot_frames` between
  `gameplay.bot_controllers` and `netcode.server.before`; netcode's take (a `Tick` callback before
  the world schedule) has already cleared `by_connection`. Every live seat gets a frame each tick
  with `BOT` set and the device kind of `SeatDevice` (`Mouse` by default: the bot controller
  turns to its aim point in a tick, as a mouse can); a seat with no intent gets an empty one.
  `the_bot_frames_run_after_the_bot_controllers_and_before_the_server_step` pins the order.
- **Seeded and tick-driven (I3).** Brain streams are per brain entity, split from the behaviour
  clock's seed, and a seat's bot is one brain; nothing reads a clock. `xtask ci`'s determinism
  step runs `euc_ecs`'s headless world, which cannot hold a networked bot session (layers), so the
  double run is a test in the CI run instead: `two_runs_of_a_bot_session_are_identical` runs
  900 ticks of the fill scene twice and compares the server's record of every predicted pawn,
  each tick's seat frames as wire bytes, each bot weapon's `FireBucket` (spent and last tick) and
  the seat tally. Each run must have at least one shot and one seat finding, so the comparison
  covers both.
- **Fire (I4).** A bot's weapon is a networked weapon owned by its seat; its shots spend the
  `FireBucket` and resolve by the server's trace at the live tick. It sends no claims, view time or
  RPCs. No player action is an RPC today: fire, aim, reload, use, melee and slots are all
  input-frame buttons, so there is no RPC to inject.
- **Spec line (I5).** The behaviour spec's combat responsiveness line now says bots fire through
  the same gameplay weapon step with no claim and no rewind.
- **Anti-cheat (A1 to A5).** `AntiCheatServer` routes an event whose subject is a seat to its
  `SeatTally` (by kind, code and severity; `anticheat.seat.<kind>.<severity>` gauges; an error log
  for each `Review` or `Restrict` that passes the rate limit). It never reaches the case book,
  `take_events` or an `EnforcementRequest`
  (`a_seats_excess_is_tallied_and_logged_and_the_case_book_stays_empty`).
  `movement_excess_unowned` stays for pawns with no owner. Netcode's input buffer clears a
  client-set `BOT` and counts it (`InputBufferStats::bot_flags`); the input validator reports it
  as `Info` under `BOT_FLAG` (7). `hostile_client_cannot_break_the_buffer` now asserts `BOT` is
  stripped. The anti-cheat spec's clean bot set names the server seats.
- **Audit of server paths keyed on `Owner` or `ConnectionId`.**
  - Changed: `server_hitscan_view` returns `(None, None)` for a seat with no live-fallback count;
    `judge_claims`, `count_unmatched`, `reject_overdrawn` and the hitscan trace capture skip a
    seat (`client_owner`); a seat's projectile is never rewound and adds no cover count;
    `publish_interest` writes no `NetViews` entry for a seat; `AntiCheatServer::tick` tallies
    seat events.
  - Unchanged, correct for a seat: `PredictionContext::input` (the seat's frame);
    `shot_view` and `hit_claims` (none for a seat); netcode's take, timing reports, RTTs and
    the lag compensator's per-connection state (transport connections only); `hand_over` and
    `hand_over_weapons` (an `Owner(seat)` pawn is stepped by prediction, and its weapons follow
    the pawn's `Owner` in the same tick's hand-over; `set_owner` with no tick writes `Owner` at
    once, so there is no tick without an owner's frame, which the hand-over test asserts);
    netcode's `owner_of` in `spawn.rs` (predicted spawns are keyed by owner, so per seat; no
    client predicts under a seat, so nothing matches, and spawns made under a seat stay the
    seat's after `hand_to_client`, which is correct: the new client did not predict them);
    `PredictionServer::update_predicted` in `reconcile.rs` (seat-owned entities get `Predicted`
    on the server like client-owned ones, which is harmless); `spend_fire` (a seat spends its bucket); the movement, fire-rate and input validators
    (they judge seats like clients); the unmatched-claim, RPC and buffer checks and the LoS
    sampler (no data for a seat, so they read nothing); replication's clients (built from
    transport connections only), owner schedule (notices go to clients) and the visibility
    policy (it judges for clients).
- **Replication (R1, R2).** `a_bots_pawn_and_weapon_reach_clients_and_its_team_and_owner_values_stay_in_bounds`:
  every client holds every bot's pawn and weapon binding, its `TeamOnly` badge reaches only its
  team, and its `OwnerOnly` `NetWeapon` and `NetWeaponSeed` reach no client.
  `a_bots_pawn_is_handed_to_a_client_and_back` (`hand_to_seat`, `hand_to_client`): the client
  predicts the bot's old pawn, its own pawn plays on from a new seat, the closed seat leaves
  `LocalSeats` and `ServerInputs`, a refilled seat takes a new generation, no seat or client
  reaches `Review` across both hand-overs, and on every tick the two pawns' current owners, seat
  or client, have a frame.
- **The setting.** `ai.bot_fill` (Int 0 to 64, default 0, Session scope) is the participant
  count to fill to, not a bot count. It is not live: the engine has no dedicated server session
  start yet to read it.
- **The soak.** `twelve_bots_and_four_clients_fill_a_minute_clean`: 3,600 server ticks, 12 bots
  in two squads of six on crossing lanes west of the course (sight only, showing themselves 6 s in
  every 20 s, so fights come and go) and 4 clients over loopback at 40 ms walking and firing on
  the course. Result: no stuck window (240 ticks, past 2 s, asked to move more than 1 m away,
  under 0.5 m moved), every bot walked about 134 m, all 12 held an attack token and fired (91 to
  144 shots each), 0 `Review` and 0 `Restrict` in the seat tally and among the clients' events,
  `BOT` on all 45,672 seat frames and on none of the 15,180 client frames, and 205 input `Info`
  (view speed) findings on seats, the expected count for a mouse-model bot snapping to targets.
  It takes about 76 s in a debug build, inside ACHT-02's two-minute soak. The first run put
  one client's walk back into the lane of the bot next to it: the movement check reported that
  one seat 170 times (7.97 m/s against a 4.2 m/s ceiling), the pawn-on-pawn outside move ACHT-02's
  soak also keeps out by layout. The clients now start 5 m further east because of it, and the
  seat tally is clean. The false positive is the character controller's unstamped
  depenetration, not a bot fault, and would hit players the same way: ACHT-11 owns it, with the
  ignored `pawns_pushing_pawns_are_clean` reproducing it, and puts the clients back beside the
  bots. ACHT-10 now waits for ACHT-11. ACHT-11 has since put the clients back at x = 1, and the soak is clean.
- **Later, not in this WP.** The soak's lanes are fixed and clear, so "no stuck window" mostly
  shows the lanes are clear: add a bot with a goal across the map when BEH-05's navigation lands.
  The soak drives only the button branch of `frame_from_intent`; a variant with a move stick is
  worth adding. `bot_frames` allocates two small `Vec`s a tick; reuse a scratch resource before
  BEH-16's budget pass.
- **Person check (delegated, Decision Maker, 2026-11-10).** Signed for P3b. `cargo test --release -p
  euc_gameplay_net --test bot_fill -- --ignored --nocapture` on commit `4208753a`, tree
  `afd4f569` (log `ci-logs/beh10-ten-minute-r2.log`, which starts with both and a clean-tree
  line; the commit that lands differs from it only in this paragraph). 36,000 ticks, 12 bots
  and 4 clients: no stuck window; every bot walked 1,385 m; all 12 held a token and fired (797
  to 1,305 shots each); 0 `Review` and 0 `Restrict` in the seat tally and among the clients'
  events; `BOT` on all 434,472 seat frames and none of the 144,780 client frames; 2,067 input
  `Info` (view speed) on seats. The server tick (the server app's frame, 16 pawns, release, this
  container) took p50 0.98 ms and p99 1.53 ms against the 16.7 ms tick. The bots' own systems
  (`ai.perceive`, `ai.squads`, `ai.decide`, `gameplay.bot_eyes`, `gameplay.bot_controllers`,
  `gameplay_net.bot_frames`) took 0.207 ms a tick, 0.017 ms a bot. Walk, shots, stuck and
  `Review` rows pass P3b. The projected 48-bot cost, 0.83 ms a tick at 128 Hz, is over the P6
  0.6 ms server-fill row and is carried to BEH-16; perception is most of it (BEH-05).

**Review.** Bots carry the `BOT` input flag; anti-cheat treats them like players.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-a.md` A4, with the security sign-off (delegated) for its `euc_anticheat` lines; the ten-minute release soak is `ci-logs/done-sweep/extra-b13.log`:58 to :74; record `reviews/done-sweep/BEH-10.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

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
| P3a | S | NAV-12, BEH-06 | done |

**Goal.** The EQS `PathCost` test uses navigation's bounded cost query, and counts the nodes it
expands against `ai.eqs_evals_per_tick`, so one query cannot run an unbounded search inside the
decide budget. It lands before behaviour v1 is marked done.

**Tests.** The cover and flank golden scenarios still pass; a query against an unreachable target
stays within the budget; the scheduler's per-tick spend includes the nav expansions.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Review.** Queries run in the decide budget, sliced across ticks.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A3, with the architect sign-off for its `engine/layers.ron` row already given (`reviews/done-sweep/batch9-ruling-a.md`:243 and :439) and confirmed on main; record `reviews/done-sweep/BEH-18.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### BEH-19 Move the `ai_*` agent surface into `euc_behavior`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | done |

**Scope.** The `ai_*` tools live in `euc_engine_mcp/src/ai.rs` today. Move them into `euc_behavior`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_engine_mcp --test ai`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B5 (sample, passed), with the Done when line added; record `reviews/done-sweep/BEH-19.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### BEH-20 Perception within its budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | BEH-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the BEH-05 done ruling (`reviews/done-sweep/batch9-ruling-a.md` A9, A12): `bench_perceive`
measures about 0.93 ms, over the 0.5 ms hard limit, and `perceive` allocates every tick against the
spec's 0 allocations row and invariant 3.
- Scan only `Perception` and `Perceivable` entities, not every entity in the world.
- A sorted or indexed memory lookup in place of the linear `last_known` search, and no clone and
  write-back of each observer's `PerceptionMemory`.
- Batch rays across observers.
- Reuse `perceive`'s per-tick buffers (the observers × targets `sensed` matrix and the `Vec`s).

**Tests.** A counting-allocator test that a warm `perceive` allocates nothing; the information-hiding
property test unchanged.

**Done when.** `cargo test -p euc_behavior`; `cargo run -p xtask -- ci`.

**Built (review).** Batch 6b-2 (`plans/p4m-b6b-plan.md`).
- `Perceiver` keeps cached queries of `Perception` and `Perceivable` entities only, and every
  per-tick buffer (targets, observers with their filters, the observers × targets `sensed`
  matrix, candidates, checks, rays, hits, wakes). The runtime keeps one across ticks;
  `perceive` runs a fresh one.
- Memory is written in place (each observer's records cleared and refilled, so each keeps its
  capacity); `PerceptionMemory::last_known` is a binary search of the sorted records.
- Rays: one batch across all observers, each with its own filter that ignores its body, cast
  serially through `SceneQuery::raycast` (physics' `batch_raycast` on jobs allocates a view and
  its chunks, so it is not used). Heard events are read in place (`World::events`, new in
  `euc_ecs`).
- `BrainScheduler`'s pending wakes are a sorted `Vec` with `reserve_wakes`, so a wake from
  perception allocates nothing once warm.
- Memory records: `remember` reserves room for every target in its buffer and in each
  observer's records, so they grow only while the target count grows, not as targets become
  known (review S1). `last_known` checks in debug builds that the records are in target order
  (review N4).
- Test: `tests/perceive_alloc.rs` (a counting allocator, `harness = false`): 64 observers and 64
  moving targets, some behind a wall that one schedule tick first syncs into physics (review
  S1: before, the wall was never a collider), 55 warm ticks after 5 to warm up, allocate
  nothing (245,700 rays and 163,860 deferred checks over them). Without the reservation it
  counts 4 allocations as memories fill. The information-hiding property test is unchanged.
- `bench_perceive` times the warm `Perceiver` the runtime keeps, after one schedule tick, so
  the wall is in physics (review S1). Release medians on a 4-vCPU cloud host, head and main
  interleaved three times (`ci-logs/p4m/b6b2-r2-benches-237bcba.log`, at 237bcba1 against
  main e3c2c08c with the same sync): 0.81 to 0.84 ms, against 1.01 to 1.07 ms for main's
  perceive. The earlier 0.566 ms against 0.805 ms (`ci-logs/p4m/b6b2-benches-7b8823d.log`)
  cast every ray into an empty physics world. Still over the 0.35 ms target and the 0.5 ms
  hard limit; the budget is unchanged and the gap is filed as BEH-23.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20 with BEH-23's line. `bench_perceive` on the reference runner.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (perception).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, reviewed in batch 6b-2 (`reviews/p4m-b6b2-pr713-review.md`), with `perceive_alloc` passing in the ci; carry: `bench_perceive` to VER-20 with BEH-23's line; record `reviews/done-sweep/BEH-20.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### BEH-21 Run the ten-minute bot soak in a nightly gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | BEH-07 | done |

**Goal.** Off the P3b → P4 gate. Filed by the BEH-07 ruling (`reviews/done-sweep/batch12-ruling-b.md` B9 to B14). `bot_soak_ten_minutes`
(`euc_gameplay_weapons/tests/arena.rs`) is `#[ignore]`d and no ci step or nightly gate runs it
(`verify/gates/engine.ron` runs only `bench_` and `robustness` ignored tests). Add it to a nightly
gate in release.

**Tests.** The nightly gate lists the soak, and a run records its result.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (combat bots).

**Built.** `verify/gates/engine.ron` gains `gate.bot_soak` (kind `Soak`, Nightly and Release, owner qa-lead, 1,800 s): `cargo test --release -p euc_gameplay_weapons --test arena -- --ignored bot_soak_ten_minutes --exact`. `engine/ci/nightly.ron` already runs every Nightly gate, so the nightly pipeline runs it and its report records the result. The gate file is protected: the entry is in its own commit, qa-lead approved by Ollie, 2026-11-24, decision card cmsg_01LTfZgig7JEGHXLqUk7Vi143H3biKi9RJ28LMJDAfZkZq. Measured here on 2026-11-24: the release build takes about 2 minutes and the soak 6.4 s, and it passes. `euc_verify/tests/nightly_gates.rs`: `the_nightly_gates_run_the_bot_soak` loads the repository's gates and checks the soak gate runs at Nightly and Release and not pre-merge, names the arena test, and that the test is still `#[ignore]`d; `a_bot_soak_run_records_its_result` runs that gate through `GateRunner` with its command swapped for one that exits 0 and then 1, and the report records Pass and then Fail for `gate.bot_soak`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row BEH-21; MARK WITH CARRY, the off-x86 soak run carried to VER-23 (P1); record `reviews/done-sweep/BEH-21.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### BEH-22 Bound the brain transition log

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the batch 18 done ruling (`reviews/done-sweep/batch18-ruling-b.md` B3), from the BEH-09 read.
`BrainRuntime::transitions` (`runtime.rs`:154) pushes every state change for every brain, traced or
not, and nothing drains it, so memory grows for a server session's life. Drain or cap it each
think, with the trace taking what it needs first.

**Tests.** Memory does not grow over 10,000 state changes.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (runtime).

**Built.** `BrainRuntime::transitions` keeps the latest `MAX_KEPT_TRANSITIONS` (16), dropping the oldest before a push; a think makes at most one, so `record_trace` still finds this tick's. Test: `the_transition_log_stays_bounded_over_10000_state_changes` (`tests/brain.rs`; length and capacity stop growing).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row BEH-22; record `reviews/done-sweep/BEH-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### BEH-23 Perception rays within the hard limit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | BEH-20 | review |

**Goal.** Filed by BEH-20. A warm `perceive` allocates nothing, but `bench_perceive` (64
observers, 64 targets, 1,365 rays a tick under the default budget, the wall synced into
physics) still measures 0.81 to 0.84 ms in release on a 4-vCPU cloud host
(`ci-logs/p4m/b6b2-r2-benches-237bcba.log`; main 1.01 to 1.07 ms), over the 0.35 ms target and
the 0.5 ms hard limit. The time is the serial raycasts: with no geometry in physics the same
bench measures about 0.57 ms, so rays that reach the wall cost much of the rest. Bring it within the hard limit
without loosening it and without allocating once warm: cast the batch on kernel jobs with
per-worker buffers kept across ticks (physics' `batch_raycast` allocates today), a cheaper
first test before the ray (a coarse occupancy or sight-cell check), or fewer rays per target
where the first is clear; or bring a measured case for a different limit to a person.

**Tests.** `bench_perceive` against the budget row; `perceive_alloc` and the information-hiding
property test unchanged.

**Tried (P4m batch 9, not landed).**
- **Fewer rays.** A check stops at its first point seen (lazy rays), with a `cast` count beside
  `rays` in `PerceptionStats`. Six interleaved rounds against PR #731's head fedfe929: base 1.20
  to 2.00 ms, lazy 1.03 to 1.68 ms, about 4% on the median of medians and inside the host's
  round-to-round noise (`ci-logs/p4m/beh23-lazy-rays-bench-fedfe92.log`). The partial is saved
  as `/mnt/project-files/wip/beh23-lazy-rays-wip.patch` (it applies to fedfe929), not on a branch.
- **Rays on kernel jobs.** It breaks `perceive_alloc`'s zero-allocation rule, because the pool
  allocates two per job and one per scope: KERN-31 first.
- **Not tried.** The coarse first test before the ray (occupancy or sight cells), and a measured
  case for a different limit.

**Landed in part (P4m batch 12).** Two changes, measured in 10 interleaved rounds against main
f244ce31 on a 4-vCPU cloud host (`ci-logs/p4m/beh23-bench-8fd2b120-b.log`): main 0.96 to 1.67 ms
(median 1.14), head 0.54 to 0.82 ms (median 0.61). Still over the 0.5 ms hard limit, so this WP
stays open.
- **Rays on kernel jobs.** The sight rays go to physics as one `SceneQuery::batch_raycast_by`
  (new: a filter per ray, so each ray still passes through its own observer's body) on the
  simulation's `SimJobs`, `physics.batch_ray_bucket` rays a job. The `Perceiver` reserves the
  pool for the batch's parts the first time it needs more (KERN-31), so `perceive_alloc` stays at
  0. With no `SimJobs` the rays run serially as before. `sight_is_the_same_at_any_worker_count`
  checks memories and counters with no pool, 0 workers and 3.
- **The candidate sort.** Callgrind put the candidate sort above the rays: its comparator looked up
  both entities for every tie-break (132 M of 266 M instructions in the bench). Observers and
  targets are already in entity order, so the order is now one integer key per candidate, and
  only the first `rays_per_tick / 3` are selected and sorted. `the_budget_picks_what_main_picked`
  pins a digest of 12 ticks of memories against main's (`ci-logs/p4m/beh23-budget-golden-main-f244ce3.log`).

**Landed in part (P4m batch 13): the nearest-hit ray walk.** `SceneQuery::raycast` walks each
query tree's BVH and prunes nodes the ray enters beyond the nearest hit so far, instead of testing
every leaf the ray crosses: 1,124 to 619 instructions a ray in `bench_perceive` (Callgrind). A
node is pruned only when its box, grown in space by a margin that grows with the ray's distance
from the origin (4 µm near it, 4 mm at 1 km), is entered beyond the nearest hit plus that margin,
so a tied or 0-distance hit in another leaf is still found, even by a ray entering a face at a
shallow angle (which magnifies a face's rounding in the entry distance); the review found a margin
on the distance alone missed such a tie at 3 km. `the_pruned_ray_walk_is_the_full_walk` checks
140,000 seeded rays (face planes, edges, corners, 0 to 1 m, shallow entries into walls, random) in
scenes up to 3.9 km from the origin (the physics region ends at 4,096 m) against `raycast_all`, and
`EUC_RAY_SOAK` multiplies the count. The `Perceiver` also
reserves the job pool again when `SimJobs` is replaced; `JobSystem::reserved` reports the largest
reservation, so `perceive_alloc` checks the new pool was reserved and counts allocations from the
tick it changes. Three interleaved runs on a quiet 4-vCPU cloud host (steal 0.2 to 0.4%, no other
process over 5% CPU, load average about 3 even when idle): two against main 2966ea5f with this
change uncommitted (`ci-logs/p4m/rayp-bench-2966ea5.log`, `rayp-bench-2966ea5-b.log`; main medians
0.565 and 0.566 ms, head 0.502 and 0.497), and one at the committed head c7f7f8dc against main
33dde015 with a clean tree (`rayp-bench-c7f7f8d.log`, 12 rounds): main 0.53 to 0.85 ms (median
0.578), head 0.48 to 0.74 ms (median 0.503), 7 of 12 rounds under 0.5 ms. The margin on the box
in space (after review) costs 0.9% of the bench's instructions (Callgrind, 197.1 M against 195.3 M
with the margin on the distance alone). Two more runs at head beadb769 against main 18512cba on a
noisier host (load average 2.5 to 3.1, steal 0.3 to 0.4%; `rayp-bench-beadb76.log`,
`rayp-bench-beadb76-b.log`): main medians 0.603 and 0.658 ms, head 0.581 and 0.558. At the hard
limit, not reliably inside it, so this WP stays open.

**The floor and what further costs.** Callgrind at that head splits a tick's perception work into
the rays (about 44%, on the jobs), the candidate selection and sort (about 20%, serial), and the
rest of `Perceiver::run` (about 33%, serial: scanning all 4,096 observer and target pairs, building
the rays, updating memories). With the rays spread over 4 threads, the serial part is now most of
the wall time. Going further means one of: (1) choosing candidates on the jobs too, per observer,
then merging the per-observer lists (M; the merge keeps the order the golden pins); (2) a coarse
first test that drops pairs before they become candidates (a sight-cell or grid check, M to L, and
a new setting); (3) caching each pair's priority across ticks (S, but most pairs change every tick
here). Computing the sort key once per candidate instead of per comparison was tried and saved
0.6% of instructions, so it was not kept. Or a person sets a different limit for this bench's
4,096 candidates.

The rest of the gap, before the ruling below. The host measured main 20 to 35% slower in this run than the
0.81 to 0.84 ms in BEH-20's log, so a quiet host may already put head near the limit. The ideas
left are the coarse first test, fewer rays where the first is clear (the lazy-rays patch), and
the physics ray path itself (a third of a ray's instructions are in `by_ray`'s iterator chain).

**Tried (P4m, after batch 13, not landed): candidates chosen per observer on the jobs.** Option
(1) above. Observers are split into parts, each part scans its pairs on `SimJobs` and sorts its own
first `rays_per_tick / 3` candidates, and a serial k-way merge of the sorted prefixes takes the
first `rays_per_tick / 3` overall, by the same unique key, so the order the golden pins is kept
(a unit test merges 400 seeded part splits at every cut, and `sight_is_the_same_at_any_worker_count`
ran at 0 to 8 workers with a budget that defers). It allocated nothing warm, after a pool swap
too, with no `unsafe`. It is slower: the scan at this bench's scale is too small to pay for the
scope, the per-part sorts and the merge (Callgrind 206.5 M instructions against main's 197.1 M,
+4.8%). Twelve interleaved rounds against main abc00acb, head ceabed0b with a clean tree, on a
4-vCPU cloud host idle at load average 1.00 (no other process over 5% CPU, steal 0.1%;
`ci-logs/p4m/choose-bench-ceabed0.log`):

| | min | median | max |
|---|---|---|---|
| main | 0.481 ms | 0.549 ms | 1.148 ms |
| per-observer choice | 0.539 ms | 0.593 ms | 0.821 ms |

The change is saved as `/mnt/project-files/patches/p4m/choose-jobs-27ae23b8.patch` (on main
e60185d2), for the city-scale work below, not on a branch.

**Ruling (2026-11-27).** Delegated review, Decision Maker, under the owner's standing instruction:
`reviews/beh23-limit-ruling.md`. The 0.5 ms limit stays and the sight-cell prefilter is not built
for this bench. The limit is perceive's share of behaviour's worker time at P7 city load on the
console-baseline reference runner (16+ cores, 14 workers; the module spec's Performance budgets
and README §2.3), and no reference sample of `bench_perceive` is recorded yet. On a 4-vCPU cloud
host main alone ranges more widely (0.481 to 1.148 ms in one quiet run) than the gap left. In
`bench_perceive` every pair is in range and in the cone, so a range or grid prefilter would drop
nothing there. BEH-23's code work is closed; whether it passes is the Person check below, carried
to VER-20. City-scale perception, where a spatial prefilter pays, is BEH-24 (P5). Neither the
budget number nor `verify/baselines` is changed here: those need a person and the reference
hardware.

Still open:
- Person check: BEH-23: `bench_perceive` on the reference runner against 0.35 / 0.5 ms; a miss there goes to a person as a budget question, with the floor split above.
- Held (delegated, Decision Maker, 2026-11-29), reviews/done-sweep/batch33-ruling.md Amendment: BEH-23 stays at `review` until the reference-runner `bench_perceive` sample is recorded, as `reviews/beh23-limit-ruling.md` §5.3 asks. That sample is its gate; the 4-vCPU container measured a 0.5835 ms median at f176a02d against the 0.5 ms hard limit (`ci-logs/done-sweep/extra-b33-2.log` L68).

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (perception, budgets).

### BEH-24 Perception broad phase for city load

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | BEH-23 | todo |

**Goal.** Filed by BEH-23's ruling (`reviews/beh23-limit-ruling.md`). At city load (P5: 200
Full, 350 Reduced and 450 Minimal brains, most of them far apart) `perceive`'s scan of every
observer and target pair is what grows, and the serial part of a tick is most of its wall time.
Add a broad phase keyed by sight range (a grid of sight cells) that drops pairs out of range
before they become candidates, and choose candidates per observer on the jobs where that pays
(BEH-23's per-observer choice, `/mnt/project-files/patches/p4m/choose-jobs-27ae23b8.patch`, was
slower at `bench_perceive`'s dense 4,096 pairs). Cell assignment of `f64` positions is
bit-identical on every platform and at every worker count, and no cached visibility outlives the
walls and doors it was taken from. Any new setting is declared in `behavior.settings.ron`,
without `live: true` until the engine reads it.

**Tests.** A new `bench_perceive_city` (about 1,000 observers in the P5 mix, sparse, most pairs out
of range) against the perception budget row; the budget golden
(`the_budget_picks_what_main_picked`), `perceive_alloc` and the information-hiding property test
unchanged; memories and counters identical at 0, 3 and 13 workers.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (perception, budgets).

## Module rules for implementers

1. Bots act only through the gameplay path players use.
2. Bots know only what perception gives them.
3. Behaviour is deterministic from seed and inputs; learned parts are off in deterministic and
   competitive modes.
