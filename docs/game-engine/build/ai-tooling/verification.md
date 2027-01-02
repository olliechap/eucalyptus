# Verification build spec (`euc_verify`)

| | |
|---|---|
| Module spec | [ai-tooling/verification.md](../../modules/ai-tooling/verification.md) |
| Crates | `euc_verify` (L6, the `euc-verify` binary), `euc_verify_harness` and `euc_verify_harness_macros`, `euc_verify_bots` (playtest bots and the net soak), and `euc_verify_scenes` (L5 tool crate: the soak scene `harness:soak`, and the networked-session process runtime, the one launcher of `eucalyptus-session` children and the UDP session's host side, shared by `euc_engine_mcp` and the net soak; MCP-23 C3, C4 as amended by the PR 2 layering addendum) |
| Level now | v1 partial |
| Next level | determinism double-run in `xtask ci` (M0), flake quarantine (M1), bots and hit-registration scenarios (P3a), the 16-client soak (P3b) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `euc_verify` (9,597 lines, 49 tests): gates as data in `verify/gates/*.ron`, impacted-suite
  selection, a runner with timeouts and retries, `GateReport`, findings and `xtask repro`,
  `FsGoldenStore` with person-only approval, FLIP-like image compare, the determinism checker, perf
  baselines and `budgets-sync`, scenarios on engine-mcp sessions, screenshot gates.
- `verify/gates/engine.ron` is protected (`agents/protected-areas.ron`): a change needs the qa-lead's
  approval. Plan every gate change below as a separate, reviewed commit.
- The module spec's status records the P2 game's bot and screenshot gates as history (BUILD-03); no game has gates now.
  The game and its gates are gone from the repository (BUILD-03 rewrites the status).
- VER-02 (review): flake quarantine on the main line with a follow-up task on the board, shown in
  every report (the report schema golden gained `quarantined`), and pruning of run folders past
  `verify.repro_retention_days`.
- VER-03 (review): `euc_verify_bots` with scripted and explorer bots and the stuck,
  fall-through, out-of-bounds, explosion and hitch detectors, on a text-drawn fixture world.
- VER-11 (review): `SessionWorld` plays engine-mcp sessions through `input_inject` and
  `session_observe`, the soft-lock detector, one restoring bot per run, per-world hitch, and
  `bench_bot_act`.
- VER-04 (review): `euc_verify_bots::hitreg`, hit-registration cases played offline through the
  player path, 22 with hand-worked outcomes.
- VER-12 (review): `budgets-sync` reads budget targets by unit and scales `k`/`M` counts; an
  unread target is a printed note and the hard limit stays enforced.
- VER-05 (done): `euc_verify_bots::net_soak`, the deterministic 16-client soak, as a short test
  and as the nightly `gate.net_soak` (`xtask soak net`).
- Note (no WP; `reviews/p4m-b14b-pr836-review.md` N1): `net_soak` does not `put` the GAME-53
  mirrors `NetSprint` and `NetSprintParams`. That is harmless while no soak pawn carries
  `SprintStamina`; the soak must `put` both before any soak pawn sprints with stamina.
- Note (no WP; `reviews/netc45-pr921-review.md` C3): `euc_verify_bots`' host-stall fixture
  (`a_whole_host_stall_skips_the_old_states_and_the_prediction_row_passes`, run 4's 216 ms
  whole-host stall, unexcused) fails `unfired_shots`: 14 shots with no verdict, 4 with no late
  input beside them. Reported, not fixed; NETC-43 is done and no open WP owns it. The test pins
  exactly that row and holds both counts as ceilings. Until TRAN-53 it also failed `hit_confirms`,
  with one confirm over its hard limit (32 ticks). Clients now join sooner, so the losses fall on
  other packets and this roll does not show it. That is not a fix: whether a confirm's latency
  limit should excuse a whole-host stall is still open.
- VER-35 (done): `euc_verify_harness::scratch_dir`, a folder per test, and `xtask check-deps`'
  scratch path check against tests that share one.
- VER-07 (done): `euc_verify_harness::fuzz`, a deterministic stable fuzzer; 116 targets in 36
  decoder crates, a smoke in `cargo test` and `xtask fuzz` for the nightly `gate.fuzz`.
- VER-37 (done): `xtask mutants`, an in-repo `syn` mutator over the code a day's changes
  touched; `FindingKind::Test` and a task for a crate whose tests let more than 20% of mutants
  survive; the nightly `gate.mutation`.
- VER-39 (done): `euc_verify_harness`'s tests kill every mutant over the whole crate but those
  on lines marked equivalent; equivalent markers, `--file` and `--skip` in `xtask mutants`, and
  its timed-out suites killed whole.
- **Missing:** the HUD in the bot observation, the net soak over real UDP (MCP-23), a signed hidden-variant policy and store (VER-38 built the mechanism),
  a command to lift a quarantine. Settings: 50 keys, 33 live.

## Work packages

### VER-01 Determinism double-run in `xtask ci`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | ECS-01 | done |

**Goal.** `cargo run -p xtask -- ci` runs the headless world from ECS-01 twice and fails if the state
hashes differ, naming the first divergent tick through the determinism checker.

**Read first.** ECS-01; `src/determinism.rs` (`check_determinism`); `ci()` in
`engine/xtask/src/main.rs`.

**Change.** A `determinism` step in `xtask ci` after the tests, running
`cargo test -p euc_ecs --test headless -- --include-ignored determinism` (or the test name ECS-01
chose) in release mode. Propose a matching `gate.determinism` entry for `verify/gates/engine.ron` in
the same PR, clearly marked for the qa-lead's approval.

**Tests.** The ECS-01 test itself; a deliberately non-deterministic fixture system (behind a test-only
feature) makes the step fail with a divergence report.

**Settings.** `verify.determinism_smoke_ticks` is already live; use it for the tick count.

**Done when.** `cargo run -p xtask -- ci` shows the step and passes; `cargo test -p euc_verify`.

**Review.** Under 60 s on a laptop; no wall-clock in the hashed state.

**Built.** `xtask determinism` runs `determinism::determinism` in `euc_ecs/tests/headless.rs` in
release mode. The world's three systems are function systems, and `integrate` and `census` share
a wave. The first run is serial (the deterministic executor, one worker). The second sets
`ExecutorMode::Parallel` and a job pool of N threads (N is the machine's core count, at least 2),
so the wave's systems run at once. The test asserts the worker counts, both executors, that the
second run's `last_plan()` starts with the wave `integrate`, `census`, and, through a counting
profiler on the pool, that each of those two ran as a job on it once a tick, so the step fails if
the parallel executor or its pool is dropped. The step prints the second run's schedule. A divergence
names the function systems that write the component. Until the done sweep's fix
(`reviews/done-sweep/batch8-ruling-a.md` A3) the second run had no job system and only legacy
systems, so both runs were serial. Both runs still share one process and binary; VER-14 owns the
run built differently.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/ver01-pr533-review.md` V1 to V15, which closes `reviews/done-sweep/batch8-ruling-a.md` A3, with the qa-lead sign-off (delegated) for the `verify/gates/engine.ron` comment and VER-24 filed; record `reviews/done-sweep/VER-01.md`; merged in #533 (6074bad3), with its logs `ci-logs/ver01-ci-39f47bfb.log`, `ci-logs/ver01-dbg-39f47bfb.log`, `ci-logs/ver01-targeted-6c2307ba.log`, `ci-logs/ver01-mutation.log`, `ci-logs/ver01-mutations-cd-b84c5388.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### VER-02 Flake quarantine and finding retention

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** A test that fails then passes on retry `verify.quarantine_after` times within
`verify.quarantine_window_days` is quarantined with a finding and a task, and repro bundles older
than `verify.repro_retention_days` are deleted.

**Read first.** Module spec Flakes; `src/runner.rs` (`FlakePolicy`), `src/finding.rs`.

**Tests.** `flaky_test_quarantined_after_threshold`, `quarantine_never_hides_a_hard_failure`,
`old_repro_bundles_pruned`.

**Settings.** The three keys live.

**Done when.** `cargo test -p euc_verify`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Quarantine needs a task and is visible in every report; a change cannot quarantine its
own failing test (invariant 1).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-a.md` A4, with the architect's sign-off (delegated) for the `("euc_verify", "euc_agents")` peer edge; record `reviews/done-sweep/VER-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### VER-03 `euc_verify_bots`: scripted and explorer bots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | MCP-06, INPUT-01 | done |

**Goal.** Bots drive a game through `InputFrame`s in a headless session: scripted bots follow a
route, explorer bots maximise coverage, and detectors (stuck, fell out, soft lock, hitch, memory
growth) file findings.

**Read first.** Module spec Bots and Detectors, task slicing step 8; input's `InputFrame`.

**Change.** New crate `engine/crates/ai-tooling/euc_verify_bots` at L6, `#![forbid(unsafe_code)]`.

**Tests.** `stuck_detector_fires_on_fixture_map`, `explorer_reaches_coverage_target_on_fixture`,
`bots_only_emit_input_frames`.

**Settings.** `verify.bot_act_budget_us`, `verify.explorer_coverage_*`, `verify.detect.*` live as each
detector lands.

**Done when.** `cargo test -p euc_verify_bots`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Bots never write components directly except oracle kinds named in the scenario
(invariant 4).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B5, with the architect's `layers.ron` sign-off cited from `reviews/ver03-pr218-review.md`; record `reviews/done-sweep/VER-03.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read) and `main` c645b541 (`ci-logs/done-sweep/main-ci-c645b541.log`, "ci ok"), which holds the later changes to its crates. Every dependency is `done`.

### VER-11 Bots on headless sessions and the soft-lock detector

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VER-03, MCP-06 | done |

**Scope.** A `BotWorld` over an engine-mcp headless session, the in-process bot observation API
(the module spec's interface request), the soft-lock detector with `verify.detect.soft_lock_s`
live, and a release-profile bot bench that turns `verify.bot_act_budget_us` into a hard-limit
finding. Align `BotObservation` and `wants_restore` with the spec sketch, run the hitch detector
once per world, and keep one restoring bot per run.

**Spec.** Module spec Bots and Detectors, task slicing step 8.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B5, with the qa-lead's `bench_bot_act` baseline sign-off (delegated) and VER-25 filed; record `reviews/done-sweep/VER-11.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### VER-04 Hit-registration scenarios

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VER-11, GAME-09 | done |

**Goal.** Scenarios fire scripted shots and swings at moving targets and assert hit, miss and damage
outcomes exactly, offline first (P3a) and later over the network (P3b reuses them).

**Tests.** A table of 20 shot cases with expected outcomes; run twice for determinism.

**Done when.** `cargo test -p euc_verify_bots -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Expected outcomes are computed by hand in the test, not recorded from a run.

**Built.** `euc_verify_bots::hitreg`: `HitCase`, `CaseWeapon`, `TargetPath` (serde), `run_case` and
`CaseRun`, in a fixed scene whose sizes and timing rules are constants (`EYE`, `BODY_HALF`,
`HEAD_HALF`, `HEAD_MULTIPLIER`, `TICK_HZ`). It lives in `euc_verify_bots`, not `euc_verify`, which many crates take as a
dev-dependency; `euc_verify_bots` now depends on `euc_ecs`, `euc_gameplay`, `euc_gameplay_weapons`
and `euc_physics` (all lower layers), so its tests run with `cargo test -p euc_verify_bots`. `tests/hitreg.rs`:
`hit_registration_scenarios` (22 cases, each outcome derived in a comment with at least 2 cm to
spare, run twice and matched to the bit) and `cases_round_trip_through_ron`. Shots go through
`PawnInput` actions; the test writes only the target's transforms, as a scripted mover. Not
built: the cases as files under `verify/scenarios/` and the networked run (P3b, VER-05).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-c.md` C5; its Done when now names `euc_verify_bots`, where the scenarios are; record `reviews/done-sweep/VER-04.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### VER-05 16-client net soak

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | MCP-10, VER-11, ACHT-10 | done |

**Scope.** A soak driver that runs a server and 16 bot clients on a networked session with 100 ms RTT
and 1% loss for the roadmap P3 → P4 gate, recording bandwidth, tick and correction metrics.

**Spec.** Task slicing step 9.

**Built.** Plan and rulings: `reviews/mcp10-ver05-plan-review.md` (C5 to C12, and section 8 on
two pass criteria). Provisional on: MCP-10, VER-11, ACHT-10 (all `done`).

- **The driver.** `euc_verify_bots::net_soak`: `run(&SoakConfig, &SoakBudgets) -> SoakReport`
  and `judge`. One server and N predicted network clients on `LoopbackNet` in one process, on
  one simulated clock, through `euc_gameplay_net`'s harness with the production plugins. Each
  client is behind its own conditioner: `SoakConfig::gate` gives 50 ms each way, 2 ms jitter
  and 1% loss. The clients are never server seats.
- **The scene** (`harness:soak`, moved to `euc_verify_scenes` by MCP-23 so `eucalyptus-session`
  can run it over UDP; `euc_verify_bots` re-exports it as `scenes`). A walled yard with the clients placed in pairs. Each client
  follows a 600-tick script that walks, strafes, turns, aims at the nearest remote pawn it
  draws, fires a rifle (`hitreg`'s arsenal) and walks into its partner. An idle soak fails:
  the criteria need shots, corrections and pushes. Partners start 2.4 m apart and walk head-on
  (PHYS-25 PR B's R109): every player is pushed, about 2,600 pushed ticks per player at the
  median over 10 minutes. With them, loopback seed 3, which the gate does not run, raises one
  movement `Review` at tick 17385. It is PHYS-25's wall pop with no pawn push
  (`ci-logs/phys25-prb/r125-loopback-seed3-246107c3-diag.log`). With `EUC_SOAK_PUSH_TRACE` set,
  the soak prints each client's pushes and largest correction, and the window around every
  movement `Review` on loopback and in the UDP server child.
- **Limits come from the specs.** `SoakBudgets::from_specs` reads the budget rows by name:
  replication's "P3: downstream per client" (24 KB/s average, 48 KB/s peak) and prediction's
  "Misprediction visible snaps" (5 cm for 99%) and "Hit verdict latency"; the snap distance is
  `netcode.snap_distance_m`. No row was added and `verify/baselines` is unchanged.
- **Pass criteria** (C10), each a named entry in the report with its metric, and a failure
  prints the seed:
  - stability: every client connected, synced and owning its pawn at every tick after the
    settle time, with no disconnect, reconnect or hard resync;
  - stability also fails a run whose players did not play: least travel, least turn, and at
    least one push;
  - link: each client's measured round trip and loss, judged against its own link's setting
    (so a conditioner on the wrong client fails);
  - desync: the bots stand still at the end and every client's copies of the players are
    compared with the server's; the short form also runs twice and compares the report's
    deterministic part;
  - anti-cheat (C11): `AntiCheatServerPlugin` with the six engine validators and integrity with
    `DevNull`; any `Review` or `Restrict` about a client, or any case, fails; so does a server
    that did not run every one of `ENGINE_VALIDATORS` (input, RPC, movement, fire rate,
    unmatched claims, line of sight), judged by name, and the report lists the names;
  - bandwidth: per-client downstream, average and every one-second window. **UDP payload is
    judged**, as the transport spec defines the budget; the figure with IP and UDP headers is
    reported beside it. Upstream is reported;
  - corrections: 99% of visible snaps under 5 cm and none past the snap distance; the
    distribution (p50, p99, largest), rollbacks and re-simulated ticks are reported;
  - hit verdicts: see below;
  - detectors: VER-11's soft-lock, stuck, fall-through and out-of-bounds detectors.
- **Hit verdicts (ruling, section 8).** The spec row "≤ RTT + 1 tick for 99%" leaves out the
  server's input buffer and was never reachable: a shot reaches the server the client's lead
  later (`srtt/2` plus the buffer target, at most 3 ticks) and the verdict takes another
  `srtt/2` and a send interval. The row is reported with `judged: false`. An interim fence is
  judged so that a regression still fails: p99 ≤ 13 ticks, largest ≤ 14, and every shot the
  server fired has a verdict its client heard. NETC-25 (filed in the prediction build spec)
  breaks the latency down, delivers the verdict to the shooter and amends the criterion; the
  fence goes when it lands.
- **Shots the server never fired (ruling on the first run, 2026-11-13).** A shot a client's
  prediction fired with no verdict after 120 ticks is `shots_unfired`. Two rules:
  - nightly (`SoakConfig::strict_unfired`, set by the `net-soak` binary): any unfired shot
    fails. **This fails today** (NETC-25);
  - pre-merge: every unfired shot must be explained, which means the server ran a synthesised
    input frame for that client within 5 ticks of the shot's tick; an unexplained one fails.
    The report marks which rule was judged. The strict rule turns on pre-merge when NETC-25
    lands.

  The report gives the server's synthesised and late input counts per client. A shot is dated by
  the first tick in its frame's prediction whose counter passed it, so a shot that a rollback
  re-simulates keeps the tick it was fired on (dated by the newest tick instead, 7 of the 43
  sat 9 or 10 ticks from their late frame).
- **Report-only.** Server tick time (p50, p95, p99 of the server `App`'s tick only,
  `judged: false`; the verdict is a person check on reference hardware with MCP-23's real-UDP
  run and TRAN-19, carried to VER-18 (Decision Maker, 2026-11-28, reviews/done-sweep/batch29-ruling.md P6); verdict (VER-18, `reviews/ver18-host-rule-ruling.md` Q3): met on loopback (p99 2.06 to 2.23 ms against `kernel.server_tick_budget_ms` 3.0); not met over UDP on the gate host (p99 2.51 to 3.42 ms, over in three of six runs); cause not established, carried to VER-20), interpolation starvation, re-simulated tick share, upstream bytes, bytes
  by component and by relevant entity (from `ReplicationServer::client_stats`).
- **The short form** (C5): `tests/net_soak.rs`,
  `sixteen_clients_pass_the_short_soak_and_a_second_run_is_the_same`: 16 clients, the gate's
  link, seed 1, 10 simulated seconds, run twice and equal apart from wall-time fields. The two
  runs go on two threads (each run's scene state is thread-local). It writes no file.

  **Deviation from C5's 60 s wall cap.** 30 s did not fit the cap in debug (a 30 s run took
  203 s), so the form is at C5's 10 s floor. Even there a run takes 81 to 86 s on the build VM
  (4 cores), beside a full CI or alone, so the test is over the cap. Measured: run one after
  the other, the two runs took 165 to 171 s of the test binary in a full CI; on two threads
  the test takes 82 s alone and the binary's five tests 86 s. Nothing the test judges reads
  wall time, so a slow machine makes it slow, not flaky.
- **The full form** (C6): `cargo run --release -p xtask -- soak net --minutes 10 --clients 16
  --seed 1` (the `net-soak` binary of `euc_verify_bots`), and exactly the approved
  `gate.net_soak` entry in `verify/gates/engine.ron`. The report is
  `engine/target/soak/net_soak.json`, overwritten each run and at most 1 MB (per-second rows in
  a ring of 900). No `engine/ci` change.
- **First numbers** (`ci-logs/ver05-soak-final.txt`, 10 simulated minutes, release, this build
  VM): the run fails on two criteria (below) and meets every other:
  - downstream per client (UDP payload): worst average 22,715 B/s against 24,000, worst
    second 24,870 B against 48,000; with IP and UDP headers 24,395 B/s. Upstream 6,224 B/s;
  - snapshots: 20,447 B/s over 32 relevant entities (639 B/s each); `NetPawn` 10,152 B/s,
    `NetWeapon` 971, `NetPawnMotion` 911, the rest under 20;
  - corrections: 79,142, 0 visible snaps; distance p50 0.031 m, p99 0.455 m, largest
    1.600 m against a 2.0 m snap distance; 706,572 re-simulated ticks;
  - hit verdicts: 26,881 shots, 23,869 confirmed hits; shot to verdict at the client p50 10,
    p99 12, largest 13 ticks (fence 13 and 14); 0 within the spec row's 7 ticks (reported);
  - interpolation: 64 starved frames of 576,000;
  - server tick (wall time, not judged): p50 988 µs, p95 1,444 µs, p99 1,779 µs;
  - the end state: every client's copies within 0.000 m of the server's.

  Two runs of the same head give the same report apart from wall time.
- **Disk and time** (C8): the release build reuses `target/release` and added about 540 MB (1,171 MB to 1,710 MB; the first build took 10 min 30 s); the
  full run took 456 to 468 s on 4 cores, beside a full CI, of the gate's 3,600 s.
- **Netcode.** `ReconcileReport::max_drawn_snap_m`, the largest drawn correction of a
  reconcile. Report-only: nothing reads it but the soak. Not on the agent surface, so the
  catalogue is unchanged.
- **Tests.** `the_limits_are_the_specs_budget_rows`; the short soak, which checks the bytes
  breakdown and the validator names; `another_seed_gives_another_report` (a seed that is
  ignored fails it); `a_moved_copy_fails_as_a_desync`; `a_client_on_another_link_fails` (a
  conditioner on the wrong client).
- **Every judged row can fail** (C10's "limits off and budget halved", row by row). The short
  soak re-judges its own report with one field or limit moved past a row, and asserts that
  exactly that row fails and names the seed:
  - bandwidth: half the budget average; one client one byte over the peak;
  - hit verdicts: the fence's max and its p99 a tick stricter; one shot with no verdict heard;
  - unfired shots: the nightly rule; one shot unexplained;
  - corrections: visible snaps over 1% of corrections; one correction past the snap distance;
  - anti-cheat: one `Review`, one `Restrict`, one case, the movement validator missing;
  - stability: an unstable tick, a resync, too little travel, too little turn, no push;
  - detectors: one finding.

  Desync and link fail in runs with injected faults (above). Mutation: with the validator
  check back to "none registered", the test fails on the missing movement validator. The
  judge's change adds only `validator_names` to the report: a 10 s, 16-client run of seed 1
  gives the same report before and after apart from wall time
  (`ci-logs/ver05-short-soak-after-r1r2.txt`).
- **The gate is red, as it should be.** The first 10 minute run failed two criteria, and each
  is an engine defect with its own WP on the P3b → P4 gate. No criterion was loosened.
  - `unfired_shots`: 43 of 26,881 shots (about 1 in 600), every one within a tick of a synthesised server input frame for its client. A press in an input frame that arrives a tick late is
    lost; cause and figures are in NETC-25's scope.
  - `anticheat`: 6 movement `Review` findings on honest clients walking against another
    pawn (the first at 4.38 m/s against 4.2). ACHT-12, filed in the anti-cheat build spec.
    This is the ACHT-10 ruling's M10 at 16 clients.

  The short form passes: its 10 seconds hold no movement finding, and its unfired shots are
  explained.
- **The P3b → P4 gate needs, beside this run passing:** NETC-25 and ACHT-12 (above), PHYS-21
  (depenetration that ends inside a wall, filed by ACHT-12's review), PHYS-22 (capsule-capsule
  push normals at oblique offsets, filed by ACHT-12 PR A's review), PHYS-24 (a capsule against a
  box or hull wall at a near touch, filed by PHYS-22's measurements), PHYS-25 (a glancing move
  that ends inside a wall's skin, whose pop out reads as the pawn's own motion: the one movement
  `Review` left in seeds 1 and 2 after PHYS-21/22, filed by ACHT-12's 2026-11-15 addendum),
  PHYS-29 (contacts against meshes, height fields and compounds far from their origin, split
  from PHYS-24 by its Addendum 3), MCP-23
  (the same soak over real UDP processes; its `gate.net_soak_udp` must be green too), TRAN-21, NETC-27 (a shot test whose outcome
  changed with how its binary was built, filed in the prediction build spec), and TRAN-27
  (honest inputs lost when the kernel's receive buffer overruns behind a flood, filed by
  TRAN-19's review), and NETC-43, NETC-44 and NETC-45 (a stall's backlog against the flood cap,
  claims for shots fired on a re-simulated tick, and many clients snapping too old at once: the
  causes of NETC-25 PR 2's failed UDP fix run, filed by the gate ruling on #509). A known-red
  row is a failure, never a pass, and the UDP gate passes when a session's first three valid
  10-minute runs at 1% loss all pass (the same ruling, G3).
- **Not built.**
  - The real-network run: `gate.net_soak` is the deterministic half of the gate;
    `gate.net_soak_udp` (MCP-23) is the half over real sockets on one host's loopback.
  - The soak drives the harness library, not an MCP `Networked` session: MCP-10's sessions
    run the same harness, and `net_stats` keeps no history the soak reads.
  - The hit-registration cases as files under `verify/scenarios/`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 18 and Q3, with the qa-lead's `verify/gates/engine.ron` `gate.net_soak` sign-off cited from `reviews/ver05-pr424-review.md`:134 to :154; carry: the server tick-time verdict to VER-18 (P6); `gate.net_soak` and `gate.net_soak_udp` stay red, their failing rows owned by the WPs its entry lists; record `reviews/done-sweep/VER-05.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### VER-06 Streaming gates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-05, VER-11 | done |

**Goal.** Scenarios drive, fly and teleport a streaming source through a streamed world and fail
when content pops in, a hole shows, an activation spikes, a teleport waits too long, or anything
grows from lap to lap. They need no renderer and give the same numbers on every machine.

**Read first.** World partition's module spec: "Budgets" (the `drive_300`, `fly_500` and
`teleport_random` rows), "Testing", the Soak row. `euc_world`: `partition.rs`, `stats.rs`
(`StreamingStats`: what a pop-in and a hole are), `planner.rs` (`pin`), `scripted.rs`.
`euc_verify_bots/src/hitreg.rs` and its test, the pattern for scenarios as data in this crate.

**Change.** `euc_verify_bots`: `src/streaming.rs` (new), `src/lib.rs`, `Cargo.toml` (`euc_world`,
`euc_world_cook`, `euc_asset_db`), `tests/streaming.rs` (new).

**API.**

```rust
pub struct StreamWorld { half_cells, entities_per_cell, hlod_top_level,
                         read_latency_ticks, read_jitter_ticks, seed }
pub enum StreamRoute {
    Path { points: Vec<[f64; 3]>, speed_mps: f64, air: bool, laps: u32 },
    Teleports { count: u32, seed: u64, dwell_ticks: u32 },
}
pub struct StreamCase { name, world, route, warm_up_ticks, settle_ticks, max_ticks, lookahead_s }
pub struct StreamReport { /* pop-ins, holes, deadlines, per-tick peaks, laps, teleport waits, leaks, timeline_hash, proxies_hash */ }
pub struct StreamLimits { max_pop_ins_per_10_min, max_hole_cell_ticks, max_spawned_in_tick,
                          max_teleport_wait_ticks, max_lap_growth }
impl StreamLimits { pub fn target(activate_slice: u32) -> Self; pub fn hard(activate_slice: u32) -> Self; }
pub fn generate(world: &StreamWorld) -> Result<(WorldManifest, ScriptedIo), String>;
pub fn run_case(case: &StreamCase) -> Result<StreamReport, String>;
impl StreamReport { pub fn check(&self, limits: &StreamLimits) -> Vec<String>; }
pub fn drive_300() -> StreamCase;       // 10 min at 300 km/h, hairpins
pub fn fly_500() -> StreamCase;         // 5 min at 500 km/h, 300 m up
pub fn teleport_random() -> StreamCase; // 20 seeded teleports
pub fn circuit() -> StreamCase;         // 4 laps of a 3.2 km square
pub fn cases() -> BTreeMap<&'static str, StreamCase>;
```

**Steps.**
1. `generate`: a square city of leaf cells with real entity payloads, HLOD proxies on the levels
   above, on a `ScriptedIo` with latency and seeded jitter.
2. `run_case`: a `WorldPartition` with the engine's default settings for a client, one
   `StreamingSource`, one `update` per tick. A path moves the source at a constant speed with
   its velocity set; a teleport pins the destination out to the load radius, waits for
   `is_region_ready`, then moves.
3. Count from the partition's `StreamingStats` after the warm-up and the settle ticks; record
   per-tick peaks, per-lap residency, teleport waits; then remove the source and check that
   everything unloads.
4. `StreamLimits` from world partition's Target and Hard limit columns; `check` names every
   limit broken.

**Tests.** `tests/streaming.rs`: `drive_300` for 90 s and `fly_500` for 60 s meet the target
(no pop-in, no hole); eight teleports are ready within 1.5 s and arrive with no pop-in; four
laps end with the same entities and cells, and nothing is left after the source goes; the
gates fail with look-ahead off on a slow disk, with no proxies, and with a disk slower than
the fade; a case runs the same twice and another seed runs differently; cases round-trip
through RON; a case that cannot be built says why. The full lengths are one ignored test:
`cargo test -p euc_verify_bots --release --test streaming -- --ignored`.

**Settings.** None. The cases run on the engine's defaults for `world.*`.

**Done when.** `cargo test -p euc_verify_bots` and `cargo run -p xtask -- ci` pass.

**Review.** The limits are the spec's numbers, not numbers taken from a run. Each failing
case in the test fails for the reason it names.

**Built (review).** As above. Provisional on: WPART-05 (review), VER-11 (review), and through
them WPART-09, WPART-14 and WPART-21 (review). Choices made here:
- **A generated world.** The P4 game's world does not exist in this repository, so the cases
  run on an 8 km city of 4,096 leaf cells with proxies on three levels and a disk that answers
  in 100 to 200 ms. The routes and limits are data; the P4 world takes the same cases.
- **Hitches are counted, not timed.** A streaming hitch is work in one tick: the gate is that
  no tick spawns more than `world.activate_slice_entities`. Milliseconds depend on the machine
  and belong to a run on reference hardware.
- **Memory growth is measured as residency.** Entities alive and cells resident at the end of
  each lap must match the first lap's within 1%, and nothing may be left when the source is
  removed. Bytes by tag per cell wait for MEM-06.
- **A path's first seconds are not counted** (`settle_ticks`, 5 s on the ground, 10 s in the
  air). The source goes from standing to full speed in one tick, which brings cells into
  reach faster than any look-ahead can load them: one pop-in per run. A vehicle that
  accelerates does not do this; a case that wants the jump counted sets `settle_ticks` to 0.
- **A teleport pins out to the leaf load radius.** Pinning less leaves the cells the source
  asks for on arrival to pop in (measured: hundreds of pop-ins with a 128 m pin). A game's
  teleport should pin the same region; world partition's spec says only "through
  `is_region_ready`".
- **Here, not in `euc_verify_scenes`**, which is the net soak's scene and changing under P3b;
  `euc_verify_bots` already holds the offline scenarios.
- The default tests are cut to 60 to 90 s of game time, about three minutes of wall time in a
  debug build; the spec's lengths are the ignored test.
- Not built: the cases as gates in `verify/gates/engine.ron` (a protected file), the cases as
  files under `verify/scenarios/`, `interior_hop` (WPART-15), the 2-hour mixed soak, and a bot
  that plays through `InputFrame`s on a real game (the P4 game).

Still open:
- Filed as VER-28 (delegated review, Decision Maker, 2026-11-22): add a nightly gate for the ignored full-length test to `verify/gates/engine.ron`.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-22): run the full-length cases on reference hardware and read the planner's time per tick (see VER-06's measurement).
- The full-length cases passed the target once here in a release build: `drive_300` 36,000
  ticks with 0 pop-ins and 0 holes (5,441 cells activated, 234 of 5,441 conservative deadlines
  missed); `fly_500` 16,922 ticks (the route ends before five minutes) with 0 holes; 20
  teleports, the longest wait 15 ticks. They took 149 s for 54,442 ticks on this 4-core
  container, about 2.7 ms a tick for the partition's update alone, which is a large share of
  a 16.7 ms tick: where it goes (the planner's passes over levels 1 to 3, the proxy walk
  WPART-09 notes) is worth a profile before the P4 world.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-b.md` B6, with VER-28 filed and a Person check carried to VER-20; record `reviews/done-sweep/VER-06.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### VER-07 Fuzz workers for every decoder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VER-02 | done |

**Goal.** Every decoder that reads bytes a game did not make itself (saves, mods, downloaded
content, cooked assets from a package, recordings, ghosts and challenge results) is fuzzed:
no input panics it, hangs it, overflows an integer in it, or makes it ask for an allocation far
beyond what the input holds; and where a writer exists, what it decodes writes back and decodes
to the same bytes. TERR-30 found five decoders that trusted a decoded count, two of which could
reserve 16 GiB, and added a textual guard; fuzzing finds the cases a text check cannot see.
Every target runs a short, deterministic smoke in `cargo test` and a long run in a nightly
gate, and a failure leaves a reproducer file and the seed that made it. Task slicing step 10;
the mutation half and the hidden-variant store are split out as VER-37 and VER-38.

**Read first.** Module spec: "Anti-gaming", "Open-source starting points" (`cargo-fuzz`),
"Everything needed to be fully operational" (mutation and fuzz workers), task slicing step 10,
VER-D1 and VER-D7. This build spec: VER-02 (the gate runner), VER-28 (a nightly gate),
VER-35 (`scratch_dir`). `verify/gates/engine.ron` (`gate.import_robustness`, the one Fuzz gate
today) and `engine/ci/nightly.ron`. TERR-30's Built paragraph and `xtask/src/reserve_guard.rs`.
`euc_memory::CountingAllocator` (`largest_allocation`, APIPE-33) and the tests that bound one
input's allocations with it (`euc_terrain_cook/tests/edit_log_reserve.rs`,
`euc_asset_pipeline/tests/robustness.rs`). `engine/fuzz/` (RHI-20: `cargo fuzz` targets on a
pinned nightly, out of the workspace). The decoders listed under Change.

**Change.**
- `euc_verify_harness`: new `src/fuzz.rs` (exported as `euc_verify_harness::fuzz`), std only,
  so any crate at any layer takes it as it takes `scratch_dir` (VER-D1); `tests/fuzzer.rs` (not
  `fuzz.rs`, which `xtask fuzz` takes for a crate of targets).
- One `tests/fuzz.rs` in each decoder crate this WP may edit, a single test `fuzz_decoders`
  that runs every target of the crate in one process (so the counting allocator measures one
  input at a time), with its seeds made by the crate's own encoders from the values its golden
  and round-trip tests use. Crates: `euc_asset_format`, `euc_asset_pipeline` (cooked readers;
  the importers stay in `tests/robustness.rs`), `euc_asset_db`, `euc_compress`, `euc_io`
  (signatures and package reads, through its public API), `euc_audio_codec`, `euc_terrain`,
  `euc_terrain_cook` (MTED), `euc_world`, `euc_world_cook`, `euc_procgen`, `euc_procgen_bake`,
  `euc_tilemap_cook`, `euc_lighting`, `euc_lighting_bake`, `euc_env_render`,
  `euc_env_render_cook`, `euc_voxel`, `euc_geometry_format`, `euc_materials`, `euc_narrative`
  (ghosts, challenge results, quest saves), `euc_gameplay` (saves), `euc_input` (recordings),
  `euc_nav_world`, `euc_behavior`, `euc_population`, `euc_animation` where it has a reader.
  The final list, with a target per decoder, is in the Built paragraph.
- `xtask`: new `src/fuzz.rs` and a `fuzz` command (the nightly runner).
- `verify/gates/engine.ron`: `gate.fuzz` (Fuzz, Nightly and Release). Protected: a separate
  commit, waiting for the qa-lead.
- `verification.settings.ron`: `verify.fuzz_seconds`, `verify.fuzz_hang_s`.
- Fixes for real bugs the targets find in crates this WP may edit, each with a regression test.
- Not changed: networking, online, packaging (`euc_package`), kernel, ECS, physics, MCP and web
  crates, which another agent holds. Their decoders already have `cargo fuzz` targets in
  `engine/fuzz/` (replication, online, RHI); any other found there is listed for its owner.

**API.**

```rust
// euc_verify_harness::fuzz
pub const SEED_ENV: &str = "EUC_FUZZ_SEED";       // u64, default a fixed seed
pub const CASES_ENV: &str = "EUC_FUZZ_CASES";     // inputs per target, default SMOKE_CASES
pub const SECONDS_ENV: &str = "EUC_FUZZ_SECONDS"; // wall time per target; replaces the count
pub const TARGET_ENV: &str = "EUC_FUZZ_TARGET";   // run only targets whose name contains it
pub const REPLAY_ENV: &str = "EUC_FUZZ_REPLAY";   // a reproducer file: run only it
pub const HANG_ENV: &str = "EUC_FUZZ_HANG_S";     // seconds one input may take
pub const TRACE_ENV: &str = "EUC_FUZZ_TRACE";     // a folder: write each input there first
pub const SMOKE_CASES: u64;
pub const HANG_SECONDS: u64;

pub struct AllocProbe { pub reset: fn(), pub largest: fn() -> u64 }
pub struct AllocBound { pub floor: u64, pub per_byte: u64 }
pub struct Rng(u64);                               // splitmix64, the same on every machine
pub fn mutate(rng: &mut Rng, seeds: &[Vec<u8>], max_len: usize) -> Vec<u8>;
pub fn round_trip<T, E: Debug>(bytes: &[u8], decode: impl Fn(&[u8]) -> Result<T, E>,
                               encode: impl Fn(&T) -> Vec<u8>);
pub struct Target { /* name, seeds, run, fixup, bound, max_len */ }
impl Target {
    pub fn new(name: &str, seeds: impl IntoIterator<Item = Vec<u8>>,
               run: impl Fn(&[u8]) + RefUnwindSafe + 'static) -> Self;
    pub fn fixup(self, f: impl Fn(&mut Vec<u8>) + RefUnwindSafe + 'static) -> Self;
    pub fn alloc_bound(self, bound: AllocBound) -> Self;
    pub fn max_len(self, bytes: usize) -> Self;
}
pub struct Fuzzer { /* probe, targets */ }
impl Fuzzer {
    pub fn new(probe: Option<AllocProbe>) -> Self;
    pub fn target(self, target: Target) -> Self;
    pub fn run(self) -> Report;                    // from the environment (Config::from_env)
    pub fn run_with(self, config: &Config) -> Report;
    pub fn run_or_panic(self);                     // the test's body
}
pub struct Config { pub seed, pub cases: Option<u64>, pub seconds: Option<u64>, pub filter,
                    pub replay, pub hang_s, pub trace }
pub struct Report { pub runs: Vec<TargetRun>, pub failures: Vec<Failure> }
pub struct Failure { pub target: String, pub seed: u64, pub case: Option<u64>, // None: a replay
                     pub kind: FailureKind, pub input_len: usize, pub reproducer: Option<PathBuf> }
pub enum FailureKind { Panic(String), Alloc { bytes: u64, bound: u64 }, Hang }
```

**Steps.**
1. The fuzzer. Coverage-free and deterministic: input `i` of a target is a function of the seed,
   the target's name and `i` alone (the first inputs are the seeds unchanged), so a failure
   reproduces from the seed, and the reproducer file reproduces without it. The mutator mixes
   bit flips, random bytes, interesting integers (0, 1, -1, the widths' limits, the input's own
   length) written little-endian at 1, 2, 4 or 8 bytes over a random offset, truncation,
   insertion, deletion, duplicated ranges and splices from another seed, one to eight per input.
   A target's `fixup` re-seals what a mutation breaks before the code it wants to reach
   (a checksum, a hash, a length header), so inputs get past integrity checks.
2. Each input checks: no panic (`catch_unwind`, with the panic hook silenced and its message and
   place kept); no allocation larger than `max(floor, per_byte × input length)` through the
   test's `CountingAllocator` (largest single request, as APIPE-33 counts it, so a refused
   request still shows); no input over `verify.fuzz_hang_s` (a watchdog thread writes the
   reproducer and exits the process); and, where the target says so, `round_trip`. A failure
   stops that target, keeps a reproducer in a kept `scratch_dir` (`fuzz-<target>`), and prints
   the target, seed, case, kind and the command that replays it.
3. A request beyond what the machine grants aborts the process before Rust can report it. The
   nightly runner sees the abort and runs the same seed again with `EUC_FUZZ_TRACE`, which
   writes each input to a folder before it runs, so the input that aborts is on disk.
4. Targets: a `tests/fuzz.rs` per crate listed under Change, one target per decoder, seeded from
   its encoder; integrity fields re-sealed by `fixup`; `round_trip` where the crate has a
   writer. Smoke: `SMOKE_CASES` inputs a target in `cargo test` (debug), measured to keep all
   targets together within a few seconds of test time.
5. `xtask fuzz [--seconds N] [--seed S] [--crate C] [--target T]`: finds every crate with a
   `tests/fuzz.rs`, runs each in release with overflow checks on (as `gate.import_robustness`
   does), `verify.fuzz_seconds` per target by default and the day number as the seed by
   default, printed, so each night tries new inputs and any night reproduces. It ends with a
   table of targets and inputs run, and fails naming each failure and its reproducer.
6. `gate.fuzz` in `verify/gates/engine.ron`: `xtask fuzz`, Nightly and Release, in its own
   commit for the qa-lead.
7. Fix what the targets find in crates this WP may edit, each with a regression test under the
   crate's tests; list what they find elsewhere for its owner, with the seed.

**Tests.** `euc_verify_harness/tests/fuzzer.rs` (a probe the toy targets set themselves):
`inputs_are_the_same_for_a_seed_and_differ_across_seeds`, `the_seeds_run_first_unchanged`,
`a_panicking_target_fails_with_a_reproducer_that_replays`,
`an_allocation_past_the_bound_fails_and_one_inside_it_passes`, `a_fixup_runs_before_every_input`,
`a_round_trip_that_writes_different_bytes_fails`, `a_target_filter_runs_only_matching_targets`,
`a_time_budget_runs_until_it_is_spent`;
unit tests for the mutator (stays under `max_len`, changes the input, handles empty seeds).
Hangs are tested in the xtask runner's unit tests by the parse of the child's report, not by a
sleeping test. `xtask` `fuzz::tests`: crate discovery finds the crates with `tests/fuzz.rs`, the
report parser reads a failure line, and the default seed is the day number. Each crate's
`tests/fuzz.rs` is the smoke; each bug fixed has its own regression test.

**Settings.** `verify.fuzz_seconds` (Int, 1 to 3600, default 30: seconds a target runs in the
nightly gate; read by `xtask fuzz`, live; 30 s × 116 targets is about an hour) and `verify.fuzz_hang_s` (Int, 1 to 600, default 10:
seconds one input may take before it counts as a hang; read by `xtask fuzz` and passed to the
harness, whose default matches it, live).

**Done when.** From `engine/`: `cargo test -p euc_verify_harness`, `cargo test -p xtask fuzz`,
each crate's `cargo test -p <crate> --test fuzz`, `cargo run --release -p xtask -- fuzz --seconds 5`
with no failures left (the bugs found fixed or listed), `cargo run -p xtask -- check-plan`,
`check-settings`, `check-deps`, `check-server`; the smoke's added test time measured and recorded
here; `cargo run -p xtask -- ci`.

**Review.** A reviewer checks that every decoder in the crates this WP may edit has a target (or
a reason it has none), that seeds reach past each format's header (the round-trip seeds decode),
that no target's allocation bound is looser than the format needs and each loose one says why,
and that `gate.fuzz` is in a commit of its own.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (task slicing step 10,
"Anti-gaming").

**Built (review).**
- **Provisional on:** the qa-lead approving `gate.fuzz` (its own commit) and VER-02's runner, which
  is in review. Until a scheduled nightly runs `ci/nightly.ron`, the long run happens when a person
  or agent runs `cargo run --release -p xtask -- fuzz`.
- **Toolchain choice.** No nightly is installed here and the repository pins 1.99 stable, so the
  fuzzer is in-repo and coverage-free: a structure-aware mutator over seed corpora, deterministic
  from a seed, with no new crate (no `arbitrary`). Input `i` is a function of the seed, the target's
  name and `i` only, so a failure reproduces from its printed seed and case, and its reproducer file
  reproduces alone. `engine/fuzz/` (RHI-20's `cargo fuzz` on a pinned nightly, for the networking,
  online and RHI decoders) is left as it is: coverage-guided fuzzing stays the deeper tool, and
  these targets are the floor every decoder gets in every `cargo test`. Moving those targets onto
  the stable harness too would put the other owner's decoders in the nightly; it is theirs to do.
- **What each input checks:** no panic (the hook kept quiet, the message and place kept); the
  largest single allocation within `max(floor, per_byte × input)` (default 1 MiB or 16×) through
  the binary's `euc_memory::CountingAllocator`, as TERR-30 and APIPE-33 bound one input; no input
  past `verify.fuzz_hang_s` (a watchdog thread writes the reproducer and exits); and a
  decode → encode → decode → encode round trip whose two writes must be the same bytes, which needs
  no `PartialEq` and is not fooled by a NaN. A target's `fixup` re-seals hashes, lengths and
  checksums so mutations reach the body. An allocation the machine refuses aborts before Rust can
  report it; `xtask fuzz` then reruns the seed with `EUC_FUZZ_TRACE`, so the input is on disk.
- **Seeds** are made in each test by the crate's own encoder from small values, most from the
  values its golden and round-trip tests build; the narrative targets also take its committed
  goldens, `procgen_graph` the engine's reference graph and `io_package_mpak` `tests/fixtures/v1.mpak`.
  Each test asserts its seeds decode, so a seed that rots is caught. No binary seed is committed.
- **Coverage: 116 targets in 36 crates.** Assets: `euc_asset_format` (MTEX textures in all seven
  formats, MSPR sprite sheets, the generic `Wire` codec), `euc_asset_pipeline` (cooked MSH1/MSH2
  meshes, MANI clips, MIR0 scene IR, MSCN scenes, MMAT materials, MSKL skeletons, cooked audio, and
  `physics_mphys`: `euc_physics_format`'s `.mphys` reader through its public API, since the format
  crate is physics-owned), `euc_asset_db` (MREG registry, meta, source lists, budget profiles, ids),
  `euc_compress` (zstd blocks, with and without dictionaries), `euc_io` (`.mpak` packages with every
  read path, verifying keys). World and game AI: `euc_terrain` (tiles, foliage, roads, removals),
  `euc_terrain_cook` (MTED, source tiles, write records), `euc_world` (static meshes, entities,
  instances, levels, HLOD, cell deltas from saves, the manifest, data layers), `euc_world_cook`,
  `euc_procgen` (DDC entries, graphs), `euc_procgen_bake` (fields, sets, specs, overrides,
  manifests), `euc_tilemap_cook` (Tiled TMX/TMJ/TSX and LDtk imports), `euc_tilemap`,
  `euc_nav_world`, `euc_population`. Rendering: `euc_lighting` (7), `euc_lighting_bake` (11),
  `euc_env_render`, `euc_env_render_cook`, `euc_voxel`, `euc_geometry_format`, `euc_materials` (PSO
  blob, record and manifest), `euc_world_render`, `euc_vfx_graph`, `euc_vfx`. Gameplay, audio and
  simulation: `euc_audio_codec` (EAM1 PCM, ADPCM, Opus streams), `euc_audio`, `euc_narrative`
  (ghosts, challenge results and records, mission graphs, journal saves, the replicated journal),
  `euc_gameplay` (saves, schema 1, 2 and 4 seeds so migrations run), `euc_input` (raw and frame
  recordings, redundant frames), `euc_ui`, `euc_ui_core`, `euc_settings`, `euc_behavior`,
  `euc_animation`, `euc_vehicles`. Each test file says which decoders it skips and why
  (authoring-side RON a cook reads, private readers reached only through a cook step, one-word
  setting parsers, GPU readbacks).
- **Bugs found and fixed** (each with a regression test built from bytes in code):
  1. `euc_asset_pipeline` `mesh.rs`: decoded skin weights summing past about 2 were written not
     summing to one (the rounding error went to one clamped weight), so a cooked mesh did not
     write back the same (`skin_weights_that_sum_past_two_are_written_summing_to_one`).
  2. `euc_asset_db` `sources.rs`: a source list's date with a huge year overflowed (`days_and_vendors`).
  3. `euc_procgen_bake` `sets.rs`: a `.procfield` header's sample count × 4 overflowed before the
     length check (`a_field_too_large_for_any_file_is_refused`).
  4. `euc_narrative` `quest.rs`: a patched journal load latched a checkpoint again and kept two
     snapshots of it, so the player's next save was refused as damaged
     (`a_patched_load_that_latches_a_checkpoint_again_saves_a_loadable_journal`).
  5. `euc_lighting` `probes.rs`: a header's probe count reserved 28 MB from 103 bytes; the reservation
     is now capped by the bytes left (`a_probe_count_the_bytes_cannot_hold_reserves_nothing`).
  6. `euc_lighting` `mesh_sdf.rs` and `baked_cells.rs`: brick and probe grid products overflowed u64
     (`a_brick_grid_past_u64_is_refused`, `a_probe_grid_past_u64_is_refused`).
  7. `euc_lighting_bake` `lib.rs`: `ProbeBakeSettings::count` overflowed; it saturates and `check`
     refuses (`a_probe_grid_past_u64_is_refused`).
  8. `euc_lighting_bake` `capture.rs`: a sun key too short to normalise changed on every decode, so
     settings that are part of a cache key had no single encoding; refused now
     (`a_sun_key_too_short_to_normalise_is_refused`).
  9. `euc_geometry_format`: a cluster at level 65535 overflowed `level_count`, refused by
     `validate` (`a_cluster_at_the_last_level_is_refused`); `source_triangles` saturates
     (`source_triangles_saturate`, found by reading, past the 1 MiB input cap).
  10. Found by the first nightly-style run (`xtask fuzz --seconds 2`, seed 20786, the day number),
      which the per-crate runs at seeds 0 to 2 had not reached:
      `euc_asset_format` `sprite_sheet.rs`: `ClipIr::events_between` near `u64::MAX` saturated its
      step count on a zero-length frame and never ended, a hang (`events_near_the_end_of_time_end`);
      `euc_asset_pipeline` `ir.rs`: `TextureIr::validate`'s texel count × 4 overflowed
      (`a_texture_too_large_to_count_is_refused`); `euc_gameplay` `save.rs`: a number past `f32`
      range loaded as infinity and was written back as `null`, so the next save never loaded; a
      save that does not write back is refused
      (`a_number_past_f32_range_is_refused_rather_than_saved_as_null`); and a float outside
      serde_json's fast path (4.4e147) moved one unit in the last place on each load and save:
      `euc_gameplay` now takes serde_json's `float_roundtrip`, which Cargo turns on for the whole
      build (`a_float_outside_the_fast_path_writes_back_the_same`).
- **Runs.** Every target ran the 200-input smoke, 20,000 to 200,000 inputs in debug at seeds 0, 1
  and 2, and 200,000 inputs in release with overflow checks, all passing after the fixes (the cloud
  noise set, 4.3 MB an input, 3,000 in release). The smoke over all 36 crates takes 2.7 s of test
  time in debug (`cargo test --test fuzz`, measured with a warm build on four cores; the slowest are
  `terrain_tile` 0.26 s, `terrain_source_tile` 0.19 s and `materials_pso_blob` 0.16 s). The cloud
  noise target is left out of the debug smoke (0.2 s an input there) and runs in release and
  whenever a count or time is given. `cargo run --release -p xtask -- fuzz --seconds 2` took 15 minutes on four cores, release builds
  included, and found the four bugs under item 10; after the fixes the three crates ran 5 s a
  target at that seed (12.9 million inputs) and `gameplay_save` 30 s (3.2 million), clean.
- **Allocation bounds above the default**, each the format's own ratio: `io_package_mpak` 2,048×
  (a level is allocated at its stated size, up to 64 KiB per 24-byte block row and frame);
  `eam_opus`, `audio_decode_media`, `audio_stream_decoder` 2,560× (a 3-byte Opus packet is 960
  stereo f32 frames); `terrain_source_tile` a 4 MiB floor (a hero tile's weights are 2.1 MB from
  a few hundred zstd bytes). Every other target keeps 1 MiB or 16×.
- **Public API added for a target:** `euc_procgen::ProcDdc::decode_entry` and `encode_entry`,
  wrappers of the crate's own DDC entry codec, which was reachable only through an evaluator run
  against a disk cache.
- **Still open:**
  - Mutation testing (VER-37) and the hidden-variant store (VER-38), split out as P4 outlines.
  - No coverage feedback: a check behind a 64-bit magic or a deep state is reached only if a seed
    reaches it. `cargo fuzz` on the nightly (`engine/fuzz/`) remains for that; a coverage build on
    stable (`-C instrument-coverage` read back per input) is possible later.
  - The counting allocator sees Rust allocations only: libzstd and libopus allocate through C
    `malloc`, which the bound does not see.
  - The bound is the largest single allocation, not the peak of live bytes; many small allocations
    adding up past the bound are not caught.
  - Other owners' decoders (networking, online, packaging, kernel, ECS, physics, MCP, web) have no
    stable target here; replication, online, RHI and world-manifest decoders have `cargo fuzz`
    targets in `engine/fuzz/`. `euc_package`, `euc_ecs`'s snapshot reader, `euc_physics`' readers,
    `euc_transport`/`euc_netcode` codecs and the engine-mcp request parser are for their owners to
    target with `euc_verify_harness::fuzz`. No bug was found in them, since none was fuzzed.
  - `euc_audio::decode_media` reserves its declared length up front (within the Opus ratio), where
    `euc_audio_codec::decode_media` grows as packets decode (AUD-17); routing one through the other
    is a small cleanup for audio's owner.
- qa-lead approval of `gate.fuzz` in `verify/gates/engine.ron` for `96545088` (#851; the PR's own commit `504dd1eb`): given (delegated, Decision Maker, 2026-12-02), reviews/done-sweep/batch34-ruling.md Q3. VER-38's `hidden_variants` line is VER-38's.
- **Person check** (delegated, Decision Maker, 2026-12-02: `gate.fuzz` met by the approval above; the allocation bounds, `verify.fuzz_seconds` 30 and the stable floor decided, reviews/done-sweep/batch34-ruling.md P5; the board line moot: the marking records the status)**:** `gate.fuzz` in `verify/gates/engine.ron` (its own commit, qa-lead); the
  allocation bounds above the default and their reasons; that `verify.fuzz_seconds` 30 keeps the
  nightly inside "Nightly wall time" (116 targets, about an hour with the release builds); that the
  coverage-free fuzzer on stable is the right floor beside the nightly `cargo fuzz` crate. The
  `eucalyptus` MCP server did not connect, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 5, with `reviews/done-sweep/retro-b34-prs.md` §4; `gate.fuzz` approved (Q3); its checks decided (P5); `cargo test -p xtask fuzz` and `fuzz --seconds 5` pass at 370b9143 (`extra-b34.log` L416 to L424, L681 to L683); record `reviews/done-sweep/VER-07.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### VER-37 Mutation workers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VER-07 | done |

**Goal.** Agents write most of the engine's tests, and a test that runs the code without checking
what it does passes every gate. Each night the code a day's changes touched is mutated, one small
change at a time (a comparison flipped, `+` swapped for `-`, a function's body replaced by a
default value, a statement deleted), and the crate's own tests run against each mutant. A mutant
the tests still pass is a survivor: a place where the code can be wrong and no test notices. A
crate whose tests let more than `verify.mutation_survival_max` (0.20) of its mutants in changed
code survive files a `Test` finding naming every survivor (file, line, operator, the change) and
a task to strengthen the tests. Task slicing step 10, the mutation half split from VER-07.

**Read first.** Module spec: "Anti-gaming" (mutation testing), "Gate tiers" (Nightly), "Findings",
"Open-source starting points" (`cargo-mutants`), "Performance budgets" ("Nightly wall time"),
"Testing and acceptance criteria" (the Anti-gaming row), task slicing step 10. This build spec:
VER-07 (the fuzzer's toolchain choice, `xtask fuzz`, the day-number seed), VER-02 (the gate runner,
`findings_for`, the follow-up board), VER-35 (`scratch_dir`). `euc_verify::finding`
(`FindingKind`, `FindingDraft`, `FindingStore::record`), `euc_verify::runner`
(`file_findings`, `findings_for`), `euc_verify::quarantine::FollowUpBoard`,
`verify/gates/engine.ron` (`gate.fuzz`), `engine/ci/nightly.ron`, `xtask/src/fuzz.rs` and
`xtask/src/affected.rs` (changed paths from git).

**Change.**
- `xtask`: new `src/mutants.rs` (the mutator: changed lines from git, mutants from the syntax
  tree, the runner over a copy of the tree, the report) and a `mutants` command. `syn` (already in
  the lock, `full` and `visit`) and `proc-macro2`'s `span-locations` feature, for the lines and
  columns of each node outside a proc macro; no new crate.
- `euc_verify`: `FindingKind::Test` (High, so it becomes a task request); new `src/mutation.rs`
  reading the mutation report lines out of a gate log; `findings_for` drafts a `Test` finding per
  weak crate for a `Mutation` gate; `file_findings` files a follow-up task on the board for each
  new `Test` finding and marks the finding triaged.
- `verify/gates/engine.ron`: `gate.mutation` (Mutation, Nightly). Protected: its own commit,
  waiting for the qa-lead.
- `verification.settings.ron`: `verify.mutation_survival_max` becomes live; new
  `verify.mutation_minutes`, `verify.mutation_max_mutants`, `verify.mutation_timeout_factor`.
- Not changed: networking, online, packaging, kernel, ECS, physics, MCP and web crates (their code
  is mutated like any other when it changes; no edit to them).

**API.**

```rust
// xtask/src/mutants.rs
pub const USAGE: &str = "cargo run --release -p xtask -- mutants [--base REF] [--crate C]... \
    [--seed S] [--max N] [--minutes M] [--list]";
pub struct MutantsArgs { pub base: Option<String>, pub crates: Vec<String>, pub seed: Option<u64>,
                         pub max: Option<usize>, pub minutes: Option<u64>, pub list: bool }
pub enum Op { Cmp, Arith, Bit, Logic, Bool, Not, Return, Delete }  // printed in snake case
pub struct Mutant { pub krate: String, pub file: String, pub line: u32, pub column: u32,
                    pub op: Op, pub original: String, pub replacement: String,
                    pub range: std::ops::Range<usize> }   // bytes in the file
pub enum Outcome { Killed, Survived, Timeout, Unviable, NotRun }
pub type ChangedLines = BTreeMap<String, BTreeSet<u32>>;  // repo-relative file -> new-side lines
pub fn parse_diff(diff: &str) -> ChangedLines;           // `git diff -U0` output
pub fn mutants_in(source: &str, file: &str, krate: &str, lines: &BTreeSet<u32>)
    -> Result<Vec<Mutant>, String>;
pub fn select(all: Vec<Mutant>, seed: u64, max: usize) -> Vec<Mutant>;
pub struct SuiteVerdict { pub krate: String, pub killed: u32, pub survived: u32,
                          pub timeout: u32, pub unviable: u32, pub not_run: u32 }
impl SuiteVerdict { pub fn survival(&self) -> Option<f64>; pub fn weak(&self, max: f64) -> bool; }
pub fn run_suite(engine: &Path, target: &Path, krate: &str, mutants: &[Mutant], ...)
    -> Result<Vec<(Mutant, Outcome)>, String>;
pub fn mutants(engine: &Path, args: &MutantsArgs) -> Result<i32, String>;

// euc_verify::mutation
pub struct WeakSuite { pub krate: String, pub survival: f64, pub max: f64, pub survived: u32,
                       pub tested: u32, pub survivors: Vec<Survivor>, pub rerun: Vec<String> }
pub struct Survivor { pub file: String, pub line: u32, pub op: String, pub change: String }
pub fn parse_log(log: &str) -> Vec<WeakSuite>;
// euc_verify::finding
pub enum FindingKind { ..., Test }  // "test"; High
```

**Steps.**
1. Changed code. The base defaults to the last first-parent commit at least a day older than
   HEAD's commit (a day's changes, from the repository and not the clock, so a rerun selects the
   same code); `--base REF` takes any ref, for example `origin/main` on a branch. The changed
   lines are the new side of `git diff -U0 <merge-base> --` over `engine/crates/*/*/src/**.rs`
   (the working tree, so uncommitted edits count). Tests, benches, examples, build scripts and
   generated files (`@generated` in the first lines) are not mutated.
2. Mutants. Each changed file is parsed with `syn`; only function bodies are visited, and
   `#[cfg(test)]` items, `#[test]` functions and macro bodies are skipped. A node is mutated when
   its first line changed (a function's body when any of its lines changed). Operators: `cmp`
   (`==`/`!=`, `<`/`>=`, `>`/`<=` negated), `arith` (`+`/`-`, `*`/`/`, `%` to `*`, and their
   assignments), `bit` (`&`/`|`, `^` to `&`, `<<`/`>>`), `logic` (`&&`/`||`), `bool`
   (`true`/`false`), `not` (a `!` deleted), `return` (the body replaced by a default of the return
   type: nothing, `true` and `false`, `0` and `1`, `0.0`, `String::new()`, `""`, `Vec::new()`,
   `None`, `Ok(())`, `Ok(Default::default())`, else `Default::default()`; generics, references,
   `impl Trait` and `const fn` are left), `delete` (an expression statement that calls,
   assigns or compound-assigns, removed). The text replaced is checked against the source before
   use. Order: file, then byte offset, then operator.
3. Selection. More than `verify.mutation_max_mutants` are sampled by a seeded shuffle
   (splitmix64, the day number by default, printed), then put back in order, so a seed names a run.
4. Running. The repository (without `.git` and `target` folders) is copied into
   `engine/target/mutants/tree`, keeping each file's modified time, so the copy's own target
   folder (`engine/target/mutants/target`) rebuilds only what a mutant changes. Per crate: a
   baseline build and test run (`cargo test -p C --tests`), skipped with a note if it fails. Per
   mutant: write it, `cargo test -p C --tests --no-run` (a build error is `unviable`), then the
   tests with a timeout of the baseline's test time × `verify.mutation_timeout_factor` + 20 s (a
   timeout counts as killed), then restore the file. The process group is killed on a timeout.
   Mutants stop starting once `verify.mutation_minutes` is spent; the rest are `not run`.
5. Report. A line per mutant, then per crate
   `mutation suite: <crate> survival <s> (<n> of <m> survived, ...) over|within <max>`, a
   `mutation survived: <crate> <file>:<line> <op> <change>` line per survivor and a
   `mutation rerun:` line with the base commit, seed and crate. A JSON report in
   `engine/target/mutants/report.json`. The command fails when any crate's survival is over
   `verify.mutation_survival_max`; a crate with no tested mutant is not judged.
6. Findings. `euc_verify::mutation::parse_log` reads those lines. For a failed `Mutation` gate,
   `findings_for` drafts one `Test` finding per weak crate: the survivors as locations and log
   lines, the crate as suspect, the rerun command as repro; the identity is the crate and its
   survivors without line numbers, so a rerun counts again and new survivors file anew. The
   runner files a follow-up task (`TaskKind::Test`) on the board for each new `Test` finding and
   sets it `Triaged`.
7. `gate.mutation` in `verify/gates/engine.ron`: `xtask mutants`, Nightly, in its own commit for
   the qa-lead.
8. Cost. Run on a realistic diff (the last merged PRs) and record the wall time here against
   "Nightly wall time".

**Tests.** `xtask` `mutants::tests`: `the_diff_gives_the_new_lines`, `each_operator_makes_its_mutant`,
`test_code_and_unchanged_lines_are_not_mutated`, `return_defaults_follow_the_type`,
`every_replacement_matches_its_source`, `the_selection_is_the_same_for_a_seed`,
`a_suite_over_the_limit_is_weak`, `the_report_lines_read_back` (with euc_verify's parser format),
`arguments_parse`; and the module spec's fixture,
`a_weak_fixture_suite_lets_mutants_survive_and_a_strong_one_kills_them`: a small crate written
to a scratch folder with a deliberately weak test and a strong one, run end to end through
`cargo test`, where the weak suite's survival is over 20% and the strong one's within it.
`euc_verify` `mutation::tests` (the parser) and runner tests
`a_weak_mutation_suite_files_a_test_finding_and_a_task` (a gate printing the fixture's lines files
a `Test` finding with the survivors and one task, and a second run counts the same finding again
without a second task) and `a_passing_mutation_gate_files_nothing`.

**Settings.** `verify.mutation_survival_max` (live now, read by `xtask mutants`);
`verify.mutation_minutes` (Int, 1 to 1440, default 150: wall minutes the nightly run may spend
on mutants; live); `verify.mutation_max_mutants` (Int, 1 to 100000, default 200: mutants a run
samples down to; live); `verify.mutation_timeout_factor` (Int, 1 to 20, default 3: a mutant's
test timeout as a multiple of the baseline test time, plus 20 s; live).

**Done when.** From `engine/`: `cargo test -p xtask mutants`, `cargo test -p euc_verify`,
`cargo run --release -p xtask -- mutants --base <a few merged PRs back>` run and its wall time
recorded here, `cargo run -p xtask -- check-plan`, `check-settings`, `check-deps`,
`check-server`; `cargo run -p xtask -- ci`.

**Review.** A reviewer checks that the fixture's weak suite fails and its strong one passes for the
right mutants, that test code is never mutated, that a mutated file is always restored (the copy,
not the checkout, is mutated), that a finding names every survivor, and that `gate.mutation` is
in a commit of its own.

**Spec.** Module spec "Anti-gaming" (mutation testing), "Testing and acceptance criteria"
(Anti-gaming row), task slicing step 10.

**Built (review).**
- **Provisional on:** VER-07 (done), whose day-number seed and nightly runner this follows, and
  VER-02's runner (review); the qa-lead approving `gate.mutation` (its own commit). Until a
  scheduled nightly runs `ci/nightly.ron`, the run happens when a person or agent runs
  `cargo run --release -p xtask -- mutants`.
- **Tool choice: an in-repo mutator, not `cargo-mutants`.** The module spec names `cargo-mutants`;
  it is an external binary that is not installed on the gate machines, its output files are not a
  pinned schema, and its mutant set changes with its version. The in-repo mutator runs on the
  pinned 1.99 stable with no new crate (`syn` was in the lock; `xtask` adds `syn`'s `visit`
  feature and `proc-macro2`'s `span-locations`, which only the non-proc-macro builds of
  `proc-macro2` take), is deterministic from the repository and a seed, and prints survivors in
  the form `euc_verify::mutation` reads. `cargo mutants --in-diff` stays usable by hand.
- **Operators:** comparisons negated (not boundary-shifted: one mutant per comparison keeps the
  nightly's compile count down; off-by-one boundaries are left to the tests' own edge cases),
  arithmetic, bitwise and shift swaps, `&&`/`||`, `true`/`false`, a `!` deleted, a body replaced by
  its return type's default (skipped for generics, borrows, `impl Trait`, `const fn` and `main`),
  a calling or assigning statement deleted. Macro bodies are not reached (they are tokens to
  `syn`), so `assert!` and `format!` arguments are never mutated.
- **Measured.** The planned 90-minute run over the last three merged PRs was lost to a container
  restart after 13 mutants (small crates 1 s a mutant; `euc_asset_pipeline` 13 s). A shorter run
  replaced it: `--base` the VER-07 PR, `--max 30` (299 mutants in its diff, 30 sampled into 6
  crates), **24.3 min** wall on four cores with the copy's dependencies already built. Most of it
  is baselines: `euc_lighting`'s unmutated tests take 576 s in debug and `euc_verify`'s 79 s;
  each mutant then costs a rebuild of its crate's tests plus its test run (2 to 4 s in
  `euc_verify_harness`, 15 to 20 s in the asset, lighting and narrative crates, 95 s in
  `euc_verify`). Extrapolated to the default 200 mutants over a day's changes (about 10 crates):
  roughly 20 to 40 min of baselines and 60 to 120 min of mutants, which `verify.mutation_minutes`
  (150) caps; mutants left are `not run` and do not count. With the fuzz gate (about 1 h) that is
  about 3.5 h of the 6 h "Nightly wall time" target; the other nightly gates have not been timed
  together on one machine. The first nightly run of the copy builds the workspace's dependencies
  once (about 15 min here); later runs reuse `target/mutants/target`.
- **What the measurement found.** `euc_verify_harness` (VER-07's fuzzer) let 12 of 22 mutants
  survive: the splitmix and name-hash mixing (`>>` to `<<`, `^` to `&`), `Report`'s `Display`,
  the panic-hook install, the watchdog's wake and lock release, `Fuzzer::run`'s default, and
  `run.failed = true`. Its owner's to strengthen (rerun: `--base e976096 --seed 20786 --max 30
  --crate euc_verify_harness`). `euc_verify` let all 3 of its mutants survive, all in this WP's
  `mutation.rs` (the finding's gate and the task's survivor lines were filed but never checked);
  the runner test now checks both and the rerun kills all three.
- **Still open:**
  - The copy has no `.git`: a crate whose tests run `git` fails its baseline and is skipped with
    a note, not judged.
  - Doc tests are not run against mutants (`--tests`), so code covered only by a doc test counts
    its mutants as survivors.
  - Only the mutated crate's own tests run; a crate tested mainly through a dependent's tests
    shows survivors its dependents would kill.
  - Untracked new files are not in `git diff`, so a branch run sees only committed or staged new
    files; the nightly checkout is clean, so this does not touch the gate.
  - Equivalent mutants (a change that cannot alter behaviour, such as deleting a `drop(guard);` just before the scope ends) count as
    survivors; at 20% the limit leaves room for them, and a per-line allow list is not built.
  - Person check: `gate.mutation` in `verify/gates/engine.ron` (its own commit, qa-lead) and
    its 12,600 s timeout.
  - Person check: `verify.mutation_minutes` 150 and `verify.mutation_max_mutants` 200 against
    the nightly's wall time on the reference machine, timed with the other nightly gates.
  - Person check: that an in-repo `syn` mutator rather than `cargo-mutants` is the right tool,
    and the operator set (negation only for comparisons).
  - The `eucalyptus` MCP server did not connect, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-a.md` § VER-37: MARK WITH CARRY (VER-20); record `reviews/done-sweep/VER-37.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). `gate.mutation` signed off (qa-lead, delegated); the in-repo syn mutator accepted (delegated). Carried to VER-20: one reference-machine `gate.mutation` nightly within 12,600 s at `mutation_minutes` 150, `mutation_max_mutants` 200. Every dependency is `done`.

### VER-38 The hidden-variant store

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VER-07 | done |

**Goal.** Held-out seeds, maps and parameters for fuzz targets, scenarios and property tests
live outside the repository (VER-D5), and the gate host runs them after the public ones. An
agent sees that a hidden variant failed, which target or scenario it belongs to and where in
the engine's code it failed; it never sees the variant's bytes, a value derived from them, or
where the store is (invariant 5). Every finding, log and report a hidden-variant run writes is
checked for the variants' content and the store's address before it leaves the runner, and a
match withholds the output and fails the gate rather than letting it out. Nothing is fetched
until a person has signed the access policy: the code refuses to open a store unless the gate
host carries a marker naming the policy version it was signed for. This WP builds the
mechanism only. It stores no variant anywhere and creates or configures no store.

**Read first.** Module spec: "Anti-gaming" (hidden variants), "Findings", invariant 5, the
known trap of copying a held-out seed into the repo, "Human review required", VER-D5 and
"Definition of done". This build spec: VER-02 (the gate runner and findings), VER-07 (the
fuzzer: `Config`, `Failure`, the watchdog's reproducer and the trace folder), VER-35
(`scratch_dir`). `euc_verify/src/runner.rs` (`run_gate`, `file_findings`,
`attempt_with_env`), `finding.rs` (`FindingDraft`), `report.rs`; `euc_knowledge`'s
`ContextPack`. APIPE-22's credential rules in `euc_ddc_remote/src/address.rs` (`ENV_NAMES`,
`Secret` with a redacted `Debug`, credentials refused in an address).

**Change.**
- `euc_verify_harness`: new `src/hidden.rs` (exported as `euc_verify_harness::hidden`), std
  only like the rest of the harness so any crate's fuzz test reaches it (VER-D1):
  the store interface, the local-folder backend, the remote backend's shape, the host's
  configuration from its environment, opaque variant ids and the guard (the scrubber).
  `src/fuzz.rs` runs a target's hidden family after its public inputs. `tests/hidden.rs`.
- `euc_verify`: `src/hidden.rs` (the runner's side: the variants a gate's kind names, the
  guard over the run folder, findings and report, a context pack check); `runner.rs` calls it;
  `VerifyError::Hidden`. `euc_verify` takes `euc_verify_harness` as a normal dependency
  (a new same-layer edge in `engine/layers.ron`, a protected file: a Person check).
- `verify/hidden-variants-policy.md`: the access policy, a **draft** for the owner to sign.
- `verify/gates/engine.ron`: `hidden_variants: true` on `gate.fuzz`, in its own commit for the
  qa-lead.
- Not changed: networking, online, packaging, kernel, ECS, physics, MCP and web crates;
  `euc_ddc_remote` (no remote client is built, so none is reused yet); `xtask fuzz`, whose
  children inherit the host's environment and print the harness's lines.

**API.**

```rust
// euc_verify_harness::hidden
pub const STORE_ENV: &str = "EUC_HIDDEN_VARIANTS";         // file:///abs/dir or https://host/prefix
pub const TOKEN_ENV: &str = "EUC_HIDDEN_VARIANTS_TOKEN";   // a remote store's bearer token
pub const POLICY_ENV: &str = "EUC_HIDDEN_VARIANTS_POLICY"; // "<version>:<signer>"
pub const ENV_NAMES: &[&str];                              // the three, and no others
pub const POLICY_VERSION: u32;                             // the policy this code obeys
pub const MAX_VARIANT_BYTES: usize;
pub const FUZZ_PREFIX: &str = "fuzz.";  SCENARIO_PREFIX: "scenario."  PROPERTY_PREFIX: "prop."

pub struct Family(String);              // "fuzz.mtex_bc7": a prefix, then [A-Za-z0-9_.-]
impl Family { pub fn new(name: &str) -> Result<Self, HiddenError>; pub fn fuzz(target: &str)
              -> Result<Self, HiddenError>; pub fn as_str(&self) -> &str; }
pub struct VariantId { pub family: Family, pub index: u32 }      // Display "fuzz.mtex_bc7#3"
pub struct Variant { pub id: VariantId, /* bytes */ }            // Debug: the id and length
impl Variant { pub fn new(id: VariantId, bytes: Vec<u8>) -> Self; pub fn bytes(&self) -> &[u8]; }

pub trait VariantStore: Send + Sync {
    fn kind(&self) -> &'static str;                   // "local folder", "remote"; never where
    fn families(&self) -> Result<Vec<Family>, HiddenError>;
    fn count(&self, family: &Family) -> Result<u32, HiddenError>;
    fn fetch(&self, id: &VariantId) -> Result<Variant, HiddenError>;
    fn fetch_family(&self, family: &Family) -> Result<Vec<Variant>, HiddenError>;  // provided
    fn secrets(&self) -> Vec<String>;                 // strings the guard keeps from output
}
pub struct LocalFolderStore { /* root */ }            // <root>/<family>/<file>, by file name
impl LocalFolderStore { pub fn open(root: &Path) -> Result<Self, HiddenError>; }
pub struct RemoteStore { /* base, token */ }          // the shape; every read is RemoteNotBuilt
pub struct Secret(/* String */);                      // Debug and Display "<redacted>"

pub struct SignedPolicy { pub version: u32, pub signer: String }
pub enum Setup { NotConfigured, Refused(String),
                 Ready { store: Box<dyn VariantStore>, policy: SignedPolicy } }
impl Setup {
    pub fn from_env() -> Self;
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self;
    pub fn store(&self) -> Option<&dyn VariantStore>;
    pub fn line(&self) -> String;                     // the one line a run prints
}

pub struct Guard { /* windows of each variant, secrets */ }
impl Guard {
    pub const WINDOW: usize;                          // 12 bytes of a variant make a match
    pub fn new() -> Self;
    pub fn for_store(store: &dyn VariantStore) -> Self;   // the store's secrets
    pub fn with_variant(&mut self, variant: &Variant);
    pub fn with_secret(&mut self, text: &str);
    pub fn check(&self, text: &str) -> Result<(), Leak>;
    pub fn check_bytes(&self, bytes: &[u8]) -> Result<(), Leak>;
}
pub struct Leak { pub variant: Option<VariantId>, pub how: &'static str }  // never the content
pub enum HiddenError { BadFamily(String), BadAddress(String), Unsigned(String),
                       NotFound(VariantId), TooLarge(VariantId), Io(VariantId or family, kind),
                       RemoteNotBuilt }      // Display never holds a path, address or token

// euc_verify_harness::fuzz
pub const HIDDEN_ENV: &str = "EUC_FUZZ_HIDDEN";      // run only hidden variant n of the target
pub enum FailureKind { /* … */ Hidden { kind: &'static str, place: Option<String> } }
pub struct Failure { /* … */ pub variant: Option<VariantId> }
pub struct Report { /* … */ pub hidden: String }    // the Setup line and what ran
impl Fuzzer { pub fn with_hidden(self, setup: Setup) -> Self; }   // tests; else Setup::from_env

// euc_verify::hidden
pub fn families_for(kind: GateKind) -> Option<&'static str>;     // Fuzz → "fuzz.", …
pub struct GateHidden { /* guard, line */ }
pub fn prepare(setup: &Setup, gate: &Gate) -> Result<GateHidden, VerifyError>;
impl GateHidden { pub fn off() -> Self; pub fn passes_env(&self) -> bool;
                  pub fn removed_env(&self) -> &'static [&'static str];
                  pub fn line(&self) -> Option<&str>;
                  pub fn scrub_run(&self, dir: &Path, gate: &Gate) -> Vec<(String, Leak)>;
                  pub fn check_draft(&self, draft: &FindingDraft) -> Result<(), Leak>;
                  pub fn check_pack(&self, pack: &ContextPack) -> Result<(), Leak>;
                  pub fn withheld_draft(gate: &Gate, what: &str) -> FindingDraft; }
pub enum VerifyError { /* … */ Hidden(String) }    // a store error or a withheld report
impl GateRunner { pub fn with_hidden(self, setup: Setup) -> Self; }
```

**Steps.**
1. The host's configuration, from its environment only. `EUC_HIDDEN_VARIANTS` names the store:
   `file:///absolute/folder` for the local backend or `https://host/prefix` for a remote one. A
   user or password in the address, a query or a fragment is refused with "credentials never go
   in the address" (APIPE-22's rule); a token comes only from `EUC_HIDDEN_VARIANTS_TOKEN`, held
   in a `Secret` whose `Debug` and `Display` are `<redacted>`. No error, `Debug` or printed line
   holds the address, the folder or the token.
2. The policy gate. With a store named and no `EUC_HIDDEN_VARIANTS_POLICY`, or one whose
   version is not `POLICY_VERSION` or whose signer is empty, `Setup` is `Refused` and nothing is
   opened, listed or read. Bumping `POLICY_VERSION` with a changed policy makes every host
   re-sign. With no store named, `Setup` is `NotConfigured`. Neither fails a run: each prints
   one line saying hidden variants were skipped and why.
3. The store. `VariantStore` lists the families it holds, counts a family's variants and
   fetches one by `VariantId`. `LocalFolderStore` reads `<root>/<family>/` and numbers its
   regular files by name (symbolic links and folders are skipped, so nothing points outside the
   root); a variant over `MAX_VARIANT_BYTES` is refused. `RemoteStore` parses and holds an
   `https` address and its token and returns `RemoteNotBuilt` from every read: the client is
   chosen when the owner signs the policy and picks the store, and then reuses APIPE-22's
   blocking client and credential rules read-only.
4. Opaque ids. A variant is named by its family and its index in the store's order
   (`fuzz.mtex_bc7#3`), never by a file name (which a person may have made meaningful) or a
   hash of its bytes (a hash of a short seed can be inverted by trying every seed).
5. The guard. `Guard` is built from each variant fetched and the store's secrets. `check`
   fails when a text holds the store's address, folder or token, or any `WINDOW` (12) bytes of a
   variant that are not padding (a window needs half its width, up to 6, of different bytes,
   so runs of spaces or zeros never match): as raw bytes, as hex (either case, with or without `0x`, `\x`, spaces, colons or
   commas between bytes) or as a list of decimal bytes (`[1, 2, 3]`, Rust's `Debug` of a
   `Vec<u8>`). A false match withholds output that held no variant: the safe way to be wrong.
   A variant shorter than `WINDOW` is matched whole, down to 4 bytes; below that its
   bytes cannot be told from ordinary text, and the withholding in step 6 is its only guard.
   A `Leak` names the variant's id and the encoding, never what matched.
6. The fuzzer. With a `Ready` store, each target runs its `fuzz.<target>` family after its
   public inputs (a replay runs no hidden variant; `EUC_FUZZ_HIDDEN=n` runs only variant `n`).
   A hidden input is never written to the trace folder or to a reproducer, by the run or by the
   watchdog. Its failure is `FailureKind::Hidden`: the kind (`panic`, `alloc`, `hang`) and the
   panic's place in the engine's code; the panic message and the allocation sizes are withheld,
   since both are computed from the variant. The failure prints as
   `fuzz failure: target=<t> variant=fuzz.<t>#<n> kind=<k>`, with a replay command that works
   only on the gate host, and each line is checked by the guard before it is kept; a line that
   fails is replaced by `output withheld`. The report's `hidden` line says how many variants ran
   from which kind of store, or why none did. A store error fails the target with
   `kind=store` and the error, which never holds a path.
7. The runner. A gate with `hidden_variants: false` gets none of `ENV_NAMES` in its child's
   environment, so only gates that declare hidden variants can run them. For one with
   `hidden_variants: true`, the runner reads `Setup` once per run; `NotConfigured` and
   `Refused` add the line to the gate's detail and strip the variables. `Ready` fetches every
   variant of the families its kind names (`Fuzz` → `fuzz.`, `Scenario` → `scenario.`,
   `Property` → `prop.`) to build the guard, and passes the variables on. After the gate runs,
   every file it wrote in the run folder (`<gate>.*`, captures and shots included) is checked;
   a file that fails is overwritten with a notice naming the variant id, and the gate fails with
   a finding that says output was withheld. Each finding draft is checked before it is filed and
   replaced by that finding when it fails; the report's JSON is checked before it is written,
   and a failure there is `VerifyError::Hidden` with no report written. A store that fails to
   read fails the gate before it runs, with the error (which names no path).
8. Context packs. `check_pack` checks every excerpt of an `euc_knowledge::ContextPack`. No code
   builds a pack from a run yet; the one that does (an engine-mcp tool, another owner's) calls it.
9. The access policy: `verify/hidden-variants-policy.md`, written as a draft headed as one, saying who
   may read, add and change variants, where the store may live, how the gate host holds its
   token and marker, what a failure may show, and how a leak is handled. It is not marked
   Decided; signing it is this WP's first Person check.

**Tests.** `euc_verify_harness/tests/hidden.rs`, each store under `scratch_dir`:
`nothing_configured_skips_with_a_line`, `a_store_without_a_signed_policy_is_refused_and_not_opened`,
`a_policy_for_another_version_is_refused`, `credentials_in_the_address_are_refused`,
`the_token_and_address_never_print`, `the_local_store_numbers_files_by_name_and_skips_links`,
`a_variant_over_the_size_limit_is_refused`, `the_remote_shape_reads_nothing`,
`families_refuse_paths`, `the_guard_finds_a_planted_variant_raw_hex_and_decimal`,
`the_guard_finds_the_store_address_and_ignores_ordinary_text`,
`a_hidden_variant_failure_names_the_target_and_index_only` (a planted variant that panics with
its own bytes in the message, allocates past its bound, and one that passes; the report, its
`Display` and `Debug` are guarded clean), `hidden_inputs_are_never_traced_or_kept`,
`a_replay_runs_no_hidden_variant`, `the_hidden_env_runs_one_variant`. Unit tests in
`hidden.rs` for the hex and decimal streams. `euc_verify` `tests/hidden_gate.rs`: a gate
without `hidden_variants` gets none of the variables; an unconfigured gate passes with the
skip line; a gate whose process prints a planted variant has its log withheld, fails, and files
a finding that names the variant id and holds no byte of it; the report written holds none; a
context pack holding the variant fails `check_pack`.

**Settings.** None. The window and size limit are constants of the guard, and where the store
is lives only in the gate host's environment, never in a settings file.

**Done when.** From `engine/`: `cargo test -p euc_verify_harness`, `cargo test -p euc_verify
--test hidden_gate`, a crate's `cargo test --test fuzz` unchanged with nothing configured,
`cargo run -p xtask -- check-plan`, `check-settings`, `check-deps`, `check-server`;
`cargo run -p xtask -- ci`.

**Review.** A reviewer checks that no variant, store address or token is in the repository or
any test fixture beyond generated bytes in a scratch folder; that nothing opens a store before
the policy check; that every outgoing path of a hidden run (the harness's lines, the watchdog,
the trace folder, reproducers, the run folder, findings, the report) withholds or is guarded;
that every error and `Debug` of the configuration is free of the address and token; and that
`gate.fuzz`'s flag is in a commit of its own.

**Spec.** Module spec "Anti-gaming" (hidden variants), VER-D5, "Definition of done"
(hidden-variant failure names the scenario id), task slicing step 10.

**Built.**
- **Provisional on:** VER-07 (done), whose fuzzer the hidden run extends, and VER-02's runner.
  The owner signed `verify/hidden-variants-policy.md` (version 1) on 2026-12-08; nothing runs a
  hidden variant until a store is chosen and a gate host carries the marker, so until then every
  run prints that hidden variants were skipped.
- **Mechanism only.** No variant is stored anywhere, no store is created or configured, and no
  address, token or variant is in the repository. Tests make their stores from generated bytes in
  `scratch_dir` folders.
- **Where the code lives.** `euc_verify_harness::hidden` (std only): the configuration, policy
  gate, `VariantStore`, `LocalFolderStore`, `RemoteStore`'s shape and the `Guard`. The harness is
  where every crate's fuzz test already is, so the hidden run needs no new dependency in 36
  decoder crates. `euc_verify::hidden` is the runner's side. `euc_verify` now takes the harness
  as a normal dependency without its fixtures: a new same-layer edge in `engine/layers.ron` (both
  L6), named in the module spec.
- **The policy gate comes first.** `Setup::from_lookup` reads the marker before it looks at the
  address, so an unsigned host never even checks that the folder exists. The marker is
  `<version>:<signer>` against `POLICY_VERSION` (1): a policy change that bumps the version makes
  every host sign again. It is a marker, not a cryptographic signature: whoever controls a gate
  host's environment controls its hidden variants either way, and the policy says who that is.
- **Not configured or not signed skips; a broken store fails.** A missing store or marker is the
  expected state of every machine but a gate host, so it prints one line and never fails a run.
  A signed host whose store cannot be read fails the gate, with an error that names the variant
  or family and the IO error's kind, never a path.
- **Opaque ids are family and index** (`fuzz.mtex_bc7#3`). A file name can carry meaning someone
  gave it, and a hash of a short seed can be inverted by hashing every seed of that length.
- **What a hidden failure shows** is the target, the variant id, the kind (`panic`, `alloc`,
  `hang`, `store`, `withheld`) and a panic's file and line in the engine. The panic message and
  the allocation sizes are withheld outright rather than scrubbed, because both are computed from
  the variant and a scrubber cannot see a derived value. A hidden input skips `EUC_FUZZ_TRACE` and
  never gets a reproducer; the watchdog holds an empty input for it and prints a pre-guarded line
  on a hang. `EUC_FUZZ_HIDDEN=n` replays one variant on the gate host. A replay
  (`EUC_FUZZ_REPLAY`) runs no hidden variant. Variants get the target's `fixup`, as seeds do.
- **The guard** matches 12-byte windows of each variant (whole, down to 4 bytes, for shorter ones)
  raw, as hex in either case with or without `0x`, `\x`, spaces, colons or commas, and as decimal
  byte lists (`Debug` of a `Vec<u8>`), plus the store's address, its folder (as given and
  canonical), its host and its token. Windows of fewer than six different bytes (indentation,
  zero padding) are left out, after a first version with 8-byte windows withheld an ordinary
  "variant " in a failure line. Text variants (scenario RON) can still match a log line that
  shares 12 bytes of prose; that withholds and fails, the safe way round.
- **Fail closed in the runner.** Every file under `<run>/<gate>.*` (logs, retries, test records,
  captures, shots) is checked and overwritten with a notice when it fails, and the gate fails with
  one finding naming the files and variant ids. Each finding draft is checked before it is filed;
  the report's JSON is checked before it is written, and a report that fails is not written
  (`VerifyError::Hidden`). The runner fetches a gate's variants only to build its guard; the
  gate's process fetches its own from the same environment, which the runner strips from every
  gate that does not declare `hidden_variants`.
- **Families by gate kind:** `Fuzz` → `fuzz.`, `Scenario` and `Bot` → `scenario.`, `Property` →
  `prop.`. Only the fuzz family has a consumer today.
- **`gate.fuzz`** carries `hidden_variants: true` in its own commit, for the qa-lead.
- **Tests:** 16 in `euc_verify_harness/tests/hidden.rs` and 4 unit tests (the policy gate, address
  and token rules and redaction, the local store and links, the size limit, the remote shape, a
  planted variant found raw, as hex and as decimal, ordinary text passing, and the fuzzer's hidden
  run: a planted variant that panics with its own bytes in the message and one that allocates past
  its bound fail by id only, with the report's `Display` and `Debug` guarded clean, nothing traced
  or kept, replay and `EUC_FUZZ_HIDDEN` honoured); 6 in `euc_verify/tests/hidden_gate.rs` (only a
  declared gate gets the variables, unconfigured and unsigned gates pass with the line, a gate that
  prints a planted variant has its log withheld and fails with a finding by id whether its process
  passed or failed, a broken store fails without naming it, a report that would hold a variant is
  not written, findings and context packs are checked), each ending with a sweep of every file the
  runner wrote.

Still open:
- Met (2026-12-08): Ollie, the owner, approved `verify/hidden-variants-policy.md` as written in the
  project chat ("Yes to all", cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd), and an agent recorded the sign-off: version 1, store and
  gate hosts "none yet". The policy is in force. Choosing the store, the curators and the gate
  hosts, and setting the marker on a host, are the owner's later steps; no variant may be stored
  before then. The layers edge and the gate flag are approved (delegated, 2026-12-08,
  `reviews/done-sweep/batch36-ruling-a.md`).
- Approved (delegated, batch36-ruling-a): the new same-layer edge `euc_verify` → `euc_verify_harness` in `engine/layers.ron`
  (protected, architect).
- Approved (delegated, batch36-ruling-a): `hidden_variants: true` on `gate.fuzz` in `verify/gates/engine.ron` (its own
  commit, qa-lead).
- Person check: whether `euc_verify_harness/src/hidden.rs` and `verify/hidden-variants-policy.md`
  join `agents/protected-areas.ron` (the spec makes hidden variants a protected area; that file is
  itself protected, so it is not changed here).
- The remote backend is a shape: `RemoteStore` parses and holds an `https` address and token and
  every read returns `RemoteNotBuilt`. Its client is built once the policy picks a store, reusing
  APIPE-22's client and credential rules read-only.
- Scenario and property families have the store, ids and guard but no consumer: the scenario
  runner and property tests do not fetch variants yet.
- No code builds a context pack from a run yet; whatever does (an engine-mcp tool, another
  owner's) calls `GateHidden::check_pack` before the pack leaves.
- The guard cannot see a value derived from a variant (a decoded field, a checksum, a count);
  withholding messages and sizes is what keeps those out of the fuzzer's lines. A gate process that
  prints derived values of its own (a scenario's log) is guarded for the variant's bytes only.
- Base64 and other encodings than raw, hex and decimal are not matched.
- A hidden variant that makes the process abort (an allocation the machine refuses) prints Rust's
  own `memory allocation of N bytes failed`, a size derived from the variant, and `xtask fuzz`'s
  traced rerun then blames the last public input, since hidden inputs are never traced. The runner
  still guards the log for the variant's bytes; a marker line before each hidden input, and a
  rule in `xtask fuzz` that drops the size from an abort after one, is a small follow-up.
- The `eucalyptus` MCP server did not connect, so the board was not updated.

**Done (2026-12-08).** Marked on the owner's sign-off of the policy (cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd), recorded in the
policy's Sign-off section. The protected-areas question above stays with the owner; it does not
hold the WP.

### VER-39 The verification harness's tests kill their mutants

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VER-37, VER-38 | done |

**Goal.** `euc_verify_harness` holds the tools that check everyone else's code: the fuzzer, the
bench guard, `scratch_dir`, `#[euc_test]`'s runner and the hidden-variant guard. VER-37's first
measured run let 12 of its 22 sampled mutants survive: a mixing function could lose its shifts,
the watchdog could stop waking, a failed run could report success, and no test would notice.
Weak tests there are the worst place to have them, because a broken checker passes everything
it checks. Every mutant `xtask mutants` makes in the harness, over the whole crate and not a
sample, is killed by a test or written down as equivalent with its reason, and the survival rate
ends well under `verify.mutation_survival_max` (0.20). The runner's half of the hidden-variant
guard (`euc_verify::hidden`) gets the same treatment, since a weak scrubber leaks variants.

**Read first.** Module spec: "Anti-gaming" (mutation testing, hidden variants), invariant 5.
This build spec: VER-07 (the fuzzer), VER-35 (`scratch_dir`), VER-37 (`xtask mutants`: the
operators, the copy, the report, its Still open list) and VER-38 (the store, `Guard` and
`euc_verify::hidden`), each with its Built paragraph. `xtask/src/mutants.rs`;
`euc_verify_harness/src/{lib,bench,fixtures,fuzz,hidden,scratch}.rs` and its `tests/`;
`euc_verify/src/hidden.rs` and `tests/hidden_gate.rs`.

**Change.**
- `euc_verify_harness`: new or stronger tests, in its `tests/` and its modules' unit tests, one
  or more per surviving mutant. Production code changes only where a survivor shows a real bug,
  each with a regression test and named in the Built paragraph.
- `euc_verify`: the same for `src/hidden.rs`, in `tests/hidden_gate.rs` or unit tests.
- `xtask mutants`: a line marked `// mutants: equivalent <reason>` (on the line, or alone on the
  line above) makes no mutants; the run prints how many it skipped and where, so a marker is
  seen in every report. A marker with no reason is not honoured. This is VER-37's Still open
  per-line allow list. `--file F` keeps only mutants in matching files and `--skip N` resumes a
  run cut off after its Nth mutant; both make a whole-crate run practical in pieces. The files a
  suite mutates are touched before its baseline, and a timed-out suite's whole process group is
  killed (see Built: two bugs the reproduction found).
- Not changed: networking, online, packaging, kernel, ECS, physics, MCP and web crates; the
  mutator's operators and sampling; `verify.mutation_survival_max`.

**API.** No public API changes in the harness or `euc_verify`. In `xtask/src/mutants.rs`:

```rust
pub const EQUIVALENT_MARK: &str = "mutants: equivalent";
/// Line -> reason for each line a marker covers (its own line, or the next when it stands
/// alone), and the lines of markers with no reason, which are not honoured.
pub fn equivalent_lines(source: &str) -> (BTreeMap<u32, String>, Vec<u32>);
pub type FoundMutants = (BTreeMap<String, Vec<Mutant>>, Vec<(String, String)>); // + notes by crate
pub fn find_mutants(repo: &Path, changed: &ChangedLines) -> Result<FoundMutants, String>;
pub fn touch_sources(repo: &Path, mutants: &[Mutant]) -> Result<(), String>;
pub fn kill_group(leader: u32);   // `kill -KILL -- -<pgid>`
pub struct MutantsArgs { /* … */ pub files: Vec<String>, pub skip: usize }  // --file, --skip
```

**Steps.**
1. Reproduce. `cargo run --release -p xtask -- mutants --base <the commit before the harness was
   added> --crate euc_verify_harness --max <above the total>` puts every line of the harness in
   scope and runs every mutant. Record the survivors (file, line, operator) and the rate.
2. For each survivor, add or strengthen a test that fails on it: exact outputs over "is it
   non-empty", the boundary on each side of a comparison, error paths, the effect of each
   deleted statement. Where none can, because the mutant cannot change behaviour, mark the line
   with its reason.
3. The same for `euc_verify::hidden` (`--crate euc_verify`, its file only).
4. Rerun both, record the before and after rates here.

**Tests.** New tests named for the behaviour they pin, in the files listed under Change; `xtask`
`mutants::tests::equivalent_markers_skip_their_line` (a marker on the line and above it skips
that line's mutants and no other, and a marker without a reason skips nothing).

**Settings.** None.

**Done when.** From `engine/`: `cargo test -p euc_verify_harness`, `cargo test -p euc_verify`,
`cargo test -p xtask mutants`, the harness run of step 1 and the `euc_verify` run of step 3 with
no survivor that is not marked equivalent, `cargo run -p xtask -- check-plan`, `check-settings`,
`check-deps`, `check-server`; `cargo run -p xtask -- ci`.

**Review.** A reviewer checks that each new test fails on its mutant for the reason it names,
not by accident (a timeout or a panic elsewhere); that each equivalent marker's reason holds;
that no production behaviour changed except the bugs named; and that the marker cannot hide a
mutant silently (the run prints every skip).

**Spec.** Module spec "Anti-gaming" (mutation testing), "Testing and acceptance criteria"
(Anti-gaming row).

**Built (review).**
- **Provisional on:** VER-37 (done), whose mutator this extends and measures with, and VER-38
  (review), whose guard and store it tests; through them VER-07 and VER-35 (review).
- **Reproduced over the whole crate.** `--base eb32f366^` (the commit before the harness was
  first added, as `mer_verify_harness`; a later base sees the rename as changed lines only) and
  `--max` above the workspace total, since sampling happens before `--crate` filters, put every
  line of the harness in scope: 514 mutants then. **Before** (the old tests; the first 242
  mutants, `bench.rs`, `fixtures.rs` and `fuzz.rs` up to the watchdog, ran before a container
  restart cut the run): 96 of 231 tested survived, **42%** (`bench.rs` 26 of 74, `fixtures.rs`
  13 of 22, `fuzz.rs` 57 of 135). VER-37's sample had found 12 of 22. The rest of the crate was
  first measured part way through the work: 22 of 174 in `hidden.rs`, `lib.rs` and
  `scratch.rs`. **After** (the whole crate, 518 mutants with the new private helpers, 9 more on
  lines marked equivalent): 481 killed (10 by timeout), 36 unviable, 1 survivor, the hidden
  run's guard feed, then marked equivalent: **0 of 482 unmarked, survival 0.002 before that
  last marker**, against `verify.mutation_survival_max` 0.20. The after run took 36 min on four
  cores once the orphan bug below was fixed (about 3 s a mutant; 20 to 30 s with the orphans).
- **What the survivors were.** Untested outputs (`Display`/`Debug` of failures, reports, leaks,
  stores and guards; the bench log lines; the median the bench prints), the fuzzer's stream
  (splitmix64's shifts and xors, the name hash, `case_rng`, every mutation operator and
  `interesting` value: now pinned against reference splitmix64 and FNV-1a values and a golden
  digest of 6,500 mutated inputs), every path that reads the environment (`Config::from_env`,
  `Fuzzer::run`, `Setup::from_env`, `EUC_VERIFY_PERF_SAMPLES`, both bench logs, the test log,
  `EUC_VERIFY_KEEP_SCRATCH`), the watchdog (start, end, stop, the hang line of a public and a
  hidden input), the panic hook's hand-off to the previous hook, the calibration loop's work,
  the fixture world's ranges and drift, `TargetRun.failed` on replays and hidden failures, the
  hidden variant's fixup, the decimal-stream edges, the canonical store folder as a secret, and
  a file address with a query but no user.
- **How the environment is tested.** The crate forbids `unsafe`, so a test cannot set a variable
  in its own process (`set_var` is unsafe on edition 2024, and other test threads read the
  environment). `tests/environment.rs` reruns its own binary with the variables set and one
  child test selected (`--exact`); a child test returns at once unless the child marker is set,
  so plain `cargo test` passes over it. The watchdog's hang path, which ends the process, is
  tested the same way.
- **Refactors, no behaviour change.** To test outputs the env-reading wrappers do not expose,
  `bench` gained private `samples_from`, `median`, `sample_line`, `append_line`, `record_in`,
  `record_counted_in`, `calibration_work` and `model_of`; each public function does what it
  did. No production behaviour of the harness changed.
- **Two real bugs, in `xtask mutants` (VER-37's runner).** First, a timed-out mutant's tests
  were never killed: the runner ran `kill -KILL -<pgid>`, which util-linux's `kill` (the one in
  these containers) reads as two signal names, exits 0 and kills nothing; only cargo died, and
  its test processes ran on, spinning, for the rest of the run. Load climbed to 18 on four
  cores, an infinite-allocation mutant's orphan was killed by the kernel for memory, and the
  orphans may account for some of the container restarts. `kill_group` now passes `--` before
  the group; `a_timed_out_suite_leaves_no_process_behind` fails without it. Second, a run cut off mid-mutant (here by a container restart)
  leaves a build of the mutant in `target/mutants/target`. The next run's fresh copy keeps the
  checkout's modified times, older than that build, so cargo took it as up to date and the next
  baseline tested the mutant (it hung). `touch_sources` now stamps the files a suite mutates
  before its baseline; `the_files_to_mutate_are_touched_before_the_baseline`.
- **Equivalent markers** (VER-37's Still open allow list). `// mutants: equivalent <reason>`,
  at the end of a line or alone on the line above, makes no mutants on that line; the run prints
  every line it skipped and why, and a marker without a reason is reported and ignored. Only the
  line's first `//` outside a string counts, so doc comments and strings mark nothing. Eight
  lines in the harness carry one (9 mutants), and one in `euc_verify`:
  - `fuzz.rs` panic hook, `unwrap_or(false)`: taken only while the thread's locals are torn down.
  - `fuzz.rs` `Watchdog::begin`, `notify_one`: the watchdog never sleeps past the hang time.
  - `fuzz.rs` `watch`, `drop(state)` before a hang exits: the process exits next.
  - `fuzz.rs` `watch`, `hang - spent`: a begin wakes it with nothing spent; only a spurious wake
    could tell `+` apart.
  - `fuzz.rs` `run_with`, `drop(watchdog)`: dropped at the function's end anyway.
  - `fuzz.rs` `run_hidden`, `hidden.add(&variant)`: defence in depth. No failure text holds a
    variant's bytes today, so dropping the feed changes nothing visible; `Hidden::add` and the
    withholding it feeds are tested directly
    (`a_hidden_failure_that_would_show_a_fetched_variant_is_withheld`).
  - `hidden.rs` `Guard::new`: is `Self::default()`.
  - `euc_verify/src/hidden.rs` `GateHidden::off`: is `Self::default()` (outside the harness).
  - `scratch.rs` `ScratchDir::keep`, `self.keep = true` (2): the path is moved out first, so the
    drop has nothing to remove.
- **`--file` and `--skip`.** `--file F` keeps mutants in matching files (the `euc_verify` run
  covers `hidden.rs` alone, at about 95 s a mutant); `--skip N` resumes a run cut off after
  `mutant N/...`. The rerun line carries `--file`.
- **`euc_verify::hidden`.** `--crate euc_verify --file euc_verify/src/hidden.rs`, 29 mutants
  (about 25 s each; the crate's tests take 93 s unmutated). Its tests were strengthened before
  the first run (each gate kind's family, the guard holding only the gate's families and their
  count in the line, the scrub's scope over `<gate>.*` and folders, the notice's exact text,
  the withheld finding, a pack whose crate name leaks), which then let 2 of 27 survive: the
  byte budget's sum (now `a_gate_whose_variants_pass_the_byte_budget_fails`, with sparse files of
  zeros at the size limit, which make no guard windows; it adds about 15 s in debug) and
  `GateHidden::off` (is `Self::default()`, marked). No run measured VER-38's tests alone here.
- **Tests added:** unit tests in `bench` (8), `fixtures` (1), `fuzz` (8), `hidden` (4) and
  `lib` (5), with stronger existing ones; new `tests/environment.rs` (9 parent tests and their
  children) and `tests/panic_hook.rs`; one more each in `tests/fuzzer.rs` and `tests/hidden.rs`
  and stronger assertions in both; 5 more in `euc_verify/tests/hidden_gate.rs`; `xtask`
  `equivalent_markers_skip_their_line`, `the_files_to_mutate_are_touched_before_the_baseline`
  and `a_timed_out_suite_leaves_no_process_behind`.
- **Still open:**
  - The golden digests in `fuzz::tests::the_mutator_is_pinned` make any change to the mutator a
    deliberate one: a change there changes every reproducer's input, and the test says so.
  - Equivalent markers are trusted text; a reviewer reads each reason. Read (delegated,
    `reviews/done-sweep/sweep11-ruling.md`): the mechanism and eight reasons approved. The
    `hidden.add` reason was refused, since a target's name can hold a variant's bytes; that marker
    is gone and a test kills the mutant.
  - The container restarted four times during the runs (resources were normal each time: a
    5-second memory, process and disk log showed nothing), so the runs were split with `--file`
    and `--skip`; the whole-crate figure is the sum of those pieces.
  - The `eucalyptus` MCP server did not connect, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. The marker mechanism and eight of the nine reasons approved. The ninth, on the hidden run's guard feed, was refused: the marker is removed and `a_failure_that_spells_out_a_fetched_variant_is_withheld` kills that mutant. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### VER-08 Visual classifier checks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VER-03, MCP-11 | todo |

**Scope.** Periodic captures during bot runs checked for black frames, luminance drops and missing
textures.

**Spec.** Module spec `verify.visual.*` settings.

### VER-09 150-client soak

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | XL | VER-05, TRAN-08 | todo |

**Scope.** The soak driver at 150 clients across machines for the roadmap P6 gate.

**Spec.** Task slicing step 9.

### VER-10 v3 verification

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | VER-09 | todo |

**Scope.** Everything in the module spec's v3 row.

**Spec.** [Evolution path](../../modules/ai-tooling/verification.md#evolution-path) v3.

### VER-12 Budget parser reads the time, not a count, as the target

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** `budgets-sync` reads each budget row's target as the number that carries the hard
limit's unit, scales `k` and `M` on counts, and never turns a count into a time. A target it
cannot read becomes `None` with a printed note, and the row's hard limit is still enforced.
Today `16k at ≤ 0.6 ms per tick` against `1.0 ms` gives `euc_gameplay::bench_projectiles` a
target of 0.016 s (16 ms), and `25k/s` gives `euc_nav::bench_path_throughput` a hard limit of 25.

**Read first.** reviews/ver12-expansion-review.md; the verification spec's perf gate section and
Performance budgets; `euc_verify/src/perf.rs` (`Quantity`, `UNITS`, `Quantity::parse_cell`,
`Quantity::comparable`); `euc_verify/src/budgets.rs` (`BudgetRow::baseline`, `budgets_sync`,
`SyncReport`); the `budgets-sync` arm of `euc_verify/src/bin/euc-verify.rs`.

**Change.** `perf.rs`: one tokenizer for budget cells, which `parse_cell` uses. `budgets.rs`: the
target rule, the target notes and the module doc comment. `euc-verify.rs`: print the notes. Then
a separate commit to `verify/baselines/reference/` (step 4).

**API.**

    impl Quantity {
        /// Every number in a budget cell with the unit written after it, in order; `None` when
        /// the cell offers alternatives.
        pub fn parse_all(cell: &str) -> Option<Vec<Quantity>>;
    }

    pub struct SyncReport {
        // existing fields, and:
        /// Targets not read, as `doc: bench: target "cell" not read: reason`. They never fail
        /// the check.
        pub target_notes: Vec<String>,
    }

`Quantity::parse_cell` keeps its signature and returns the first element of `parse_all`. The
target rule is private to `budgets.rs`.

**Steps.**
1. Tokenizer (`parse_all`), keeping `parse_cell`'s rules:
   - `**` is removed. A cell holding ` or `, or ` / ` followed (after optional `≤`, `≥` and
     spaces) by a digit, offers alternatives and gives `None`. A ` / ` followed by anything else
     (`≤ 0.05 ms / tick`) means "per".
   - `,` inside a number separates thousands. A number straight after a letter (`p99`, `L2`) is
     a label and is skipped.
   - The unit is the longest `UNITS` name right after the number that is not followed by a
     letter, a digit or `/`. Failing that, a `k` or `M` straight after the number and not
     followed by a letter multiplies a count by 1,000 or 1,000,000 (`16k`, `25k/s`,
     `50k queries/s`). Units are tried first, so `kB`, `kbps`, `kHz`, `MB`, `Mbps` and `MiB` are
     unchanged.
2. Target rule, in `budgets.rs`:
   - When the hard limit is a count with no unit (`3×`, `8,000`, `25k/s`), the target is the
     cell's only number, and that number must have no unit.
   - When the hard limit has a unit, the target is the first number whose unit is comparable to
     it (`Quantity::comparable`).
   - A number without a unit never takes the hard limit's unit. This removes today's fill-in.
   - Anything else is refused: the target is `None`, the row is still enforced on its hard limit
     (module rule 3), and the reason goes to `target_notes`.
   - `≥` or `>=` at the start of the cell still marks higher-is-better.
3. `budgets-sync --check` and `--write` print each note after the problems as
   `note: <doc>: <bench>: target "<cell>" not read: <reason>`, with project-relative paths, in row
   order. Notes never change the exit code.
4. In a commit of its own, titled
   `verify: budget targets and the nav throughput limit as their tables state them (VER-12)`,
   run `cargo run -p xtask -- budgets-sync --write`. Exactly these values change:
   - `euc_gameplay::bench_projectiles` `target` 0.016 to 0.0006
   - `euc_nav::bench_path_throughput` `target` 50 to 50000 and `hard_limit` 25 to 25000
   - `euc_weather::bench_regions` `target` null to 0.05 ms (5e-5, as serde writes it)

   If the diff holds anything else, do not commit it; report it in the PR. Quote the commit's
   `git diff --stat` in the PR.
5. Docs: the module doc comment in `budgets.rs` states the target rule. The verification spec's
   Implementation status and its row in `progress.md` say that budget targets are read by unit
   and that `k`/`M` counts are scaled.

**Tests.**
- `perf.rs` `budget_cells_tokenize`:
  - `16k at ≤ 0.6 ms per tick` gives 16000 (a count) and 0.6 ms;
  - `≤ 4,096/tick within ≤ 0.35 ms` gives 4096 and 0.35 ms;
  - `25k/s` gives 25000, a count;
  - `≤ 2 kB` gives 2000 B, and `≤ 1 MB` gives 1,000,000 B;
  - `p99 ≤ 2 ms` gives 2 ms only;
  - `≤ 0.05 ms / tick` gives 0.05 ms;
  - `≤ 150 ns / ≤ 200 ns`, `30 / 8 ns` and `1 ms or 2 ms` give `None`.

  The existing `parse_cell` tests pass unchanged.
- `budgets.rs` `targets_take_the_hard_limits_unit`. This is a fixture table holding:
  - both shapes in the Goal;
  - `≤ 0.35 ms for ≤ 4,096 rays/tick`;
  - the six count cells (`≤ 2× platform cost` against `3×`, `≤ 1.6× slower` against `2.5×`,
    `≤ 20× slower` against `40×`, `4,000` against `8,000`, `2,000` against `4,000`,
    `≥ 50k queries/s` against `25k/s`);
  - `4 at 16` against `1 ms`;
  - `≤ 2 MB` against `1 ms`;
  - `≤ 3` against `6 ms`;
  - `≥ 60 fps` against `30 fps`.

  `4 at 16`, `≤ 2 MB` and `≤ 3`, each against a ms limit, are refused, keep their hard limits and
  appear in `target_notes`. Every other cell reads as Steps 1 and 2 say, and `≥ 60 fps` is
  higher-is-better. A sync whose only findings are notes has no problems.
- `the_project_specs_parse` also asserts these values:
  - `euc_gameplay::bench_projectiles` target 0.6 ms;
  - `euc_nav::bench_path_throughput` hard limit 25,000 and target 50,000;
  - `euc_weather::bench_regions` target 0.05 ms.
- `no_landed_target_is_past_its_hard_limit`: for every landed bench row, the target is at most
  the hard limit (at least, when higher is better), unless it is refused. A failure names the
  doc, the bench and the cell.

**Settings.** None.

**Done when.**
- `cargo test -p euc_verify` passes.
- `cargo run -p xtask -- budgets-sync --check` passes and prints exactly two notes, for
  `euc_input::bench_inputframe_codec` and `euc_input::bench_inputframe_encode`.
- The baseline commit's `git diff --stat` names only `euc_gameplay.json`, `euc_nav.json` and
  `euc_weather.json`.
- `cargo run -p xtask -- check-plan` and `cargo run -p xtask -- ci` pass.

**Review.**
- The baseline commit is separate and holds only the values in step 4 (module rule 1).
- `compare_perf` and `judge_benches` are unchanged.
- Every bench row that gave a baseline before still gives one, with the same hard limit, except
  the nav row.

Resolution (delegated review, 2026-11-06): reviews/ver12-expansion-review.md. A refused target is
a printed note, never a failure, and the row's hard limit stays enforced. `k` and `M` count
suffixes are in scope; the navigation throughput row is the only landed row they change. The
cell tokenizer lives in `perf.rs` beside `parse_cell`; the target rule lives in `budgets.rs`.

**Built.** `Quantity::parse_all` beside `parse_cell` in `perf.rs`, and `parse_cell` returns its
first element; the existing `parse_cell` tests pass unchanged. The target rule is the private
`read_target` in `budgets.rs`, and `BudgetRow::baseline` keeps its signature. `SyncReport` gains
`target_notes`, and `euc-verify budgets-sync` prints them after the problems. Before the baseline
commit, `--check` reported exactly the three rows in step 4 and the two `euc_input` notes, with
245 rows enforced and 278 not, as before. The baseline commit changes only the four values in step 4.

**Follow-up (2026-11-06).** The shapes the #314 review found the parser guessing at, which no
landed bench row has (reviews/ver12-pr314-review.md and reviews/ver12b-pr315-review.md), are
refused or read. `Quantity::read_cell` says why a cell is refused, and `parse_all` and the
target notes use it. A `/` anywhere in the cell before a value, past any of `≤ ≥ < > =` and
spaces or tabs, is alternatives (`<= 1 ms / <= 2 ms`, `12/25 B`, `1 ms typical / 5 ms worst`).
A range before the cell's first value refuses the cell (`2–4 ms`, `2–4 ms at 16 workers`), so no
later number stands in for it; a range after it is context and gives neither number (`≤ 2 ms at
60-120 Hz` reads as 2 ms); a label is never half a range (`P3-4`). When in doubt, the parser
refuses with a reason. A unit followed by `/` and a word is that unit per the word (`0.6 ms/tick` is a time,
where it was a count before VER-12 too), but a unit per a time word (`1 GB/sec`, `2 ms/s`) and a
unit before `/` and a space are refused. `budgets-sync` prints a note for every bench row whose
hard limit is not read (`SyncReport::limit_notes`), without changing the exit code. No landed
row's baseline changes; `--check` prints five hard-limit notes and the two `euc_input` target
notes.

Still open:
- Person check (delegated, Decision Maker, 2026-11-20): qa-lead, or its delegated reviewer, approves the `verify/baselines` commit
  against step 4: met, the qa-lead (delegated) approval of baselines commit 4c48d81 in
  `reviews/ver12-pr314-review.md`, which checks the four values against step 4
  (`reviews/done-sweep/layer0-ruling.md` S5).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the VER-12 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### VER-13 Net soak: desync over every replicated component, and a run-level unfired-shot fault

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-05 | done |

**Goal.** Two gaps the VER-05 PR review left as notes (reviews/ver05-pr424-review.md, N2 and N4)
close, so that the soak's desync row and its unfired-shot tracker each have a run that fails
them end to end.

**Scope.**
- **Desync over every replicated component (N2).** The end-state check compares each client's
  copies of the players with the server's by pawn position only, within 5 cm. Compare every
  replicated component of every entity the client holds against the server's, after the bots
  stand still as the current check does (a remote proxy is interpolated and the local pawn is
  predicted, so a same-tick comparison would not hold), with each component's codec
  tolerance, and report the first differing component by name. Keep the position figure in
  the report. The test that fails before the change: one client's copy of a `NetWeapon`
  value corrupted while its pawn's position stays right.
- **A run-level fault for the unfired-shot tracker (N4).** Today the `unfired_shots` row fails
  only in re-judges of a report. Add a `Fault` that makes the server drop one client's fire
  press with no synthesised frame beside it, and a test that the run fails on
  `unfired_shots` as unexplained and names the client.

**Read first.** `euc_verify_bots/src/net_soak.rs` (`EndState`, `Fault`, `Track`, `judge`);
`tests/net_soak.rs`; the VER-05 Built note above.

**Spec.** The verification module spec's Network soak section and its Resolution
(reviews/mcp10-ver05-plan-review.md, C10).

**Done when.** Both tests fail before the change and pass after it; the short soak still passes
and its report is unchanged apart from the new fields; the full form's run time is reported.

**Review.** The desync comparison uses each component's own codec tolerance, never a looser
one; the new fault is test-only and changes nothing in a run without it.

**Built.** The net soak's end state compares every replicated component of every entity each client holds with the server's view, as the codec encodes them, after the bots stand still. The server's view of each client is kept for the last 64 settle ticks; a remote proxy is compared at its state tick (`NetEntityMap::state_tick`), which it has settled on, and a predicted entity at the server's tick, from the client's prediction history (`PredictionClient::predicted_at`), or from its world when the world no longer holds what prediction produced last. A predicted value that `PredictedComponent::matches` the server's within its tolerance counts as equal; the rest compare as codec bytes, so a value within one quantum compares equal. The entity sets must match too. `EndState::components_mismatched` lists each client's first difference, by entity and component name, and `desync` fails on it beside the position figure, which stays. `ReplicationClient::world_state` (new) reads a client's world with sink-routed components as the world has them. Two faults: `Fault::CorruptedWeapon` adds seven rounds to the first `NetWeapon` in one client's world (whichever weapon its query returns first, not necessarily its own; any held weapon proves the check) after the stand-still, outside prediction (a predicted value changed earlier is healed by reconcile), and `Fault::DroppedFire` clears one client's fire button on the server from the first press after T0 to its release, after netcode's take and before gameplay reads it. The `unfired_shots` failure now names each client with unexplained shots. The harness `Client` gains `replication`, the client's core. Tests: `tests/net_soak.rs` `a_corrupted_weapon_fails_as_a_desync_by_component` (only `desync`, naming client 2 and `NetWeapon`, with the players within 5 cm), `a_dropped_fire_press_fails_on_unfired_shots` (naming client 1 only), and `a_moved_copy_fails_as_a_desync` now fails on both desync rows; the 16-client short soak and the other seeds pass. The full form (`cargo run --release -p xtask -- soak net --minutes 10 --clients 16 --seed 1`) at 5052a2c passes: 600 simulated seconds in 487 s of wall time on a 4-core 2.10 GHz cloud host (791 s with the release build), report in `ci-logs/p4m/ver13-full-soak-5052a2c.log`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row VER-13; record `reviews/done-sweep/VER-13.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### VER-14 Determinism across builds: a second binary built differently

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-01 | done |

**Goal.** The determinism step catches a result that depends on how the binary was built, not
only on the run. Today its two runs share one binary, so anything ordered by `TypeId`, by a
type name or by layout gives the same answer twice. NETC-27 is such a case. Its shot test
failed for one build of `main` and passed for another with the same source.

**Scope.**
- The determinism step builds the headless test twice:
  - once as now;
  - once with a different but behaviour-neutral feature set (for example `euc_replication`'s
    `tools`), from a different target directory, so the `TypeId`s and the layout differ.
- It compares the two binaries' state hashes tick by tick and names the first tick that
  differs, as the double run does.
- It also runs one networked scene in both builds and compares their state and sent-byte
  hashes: a client and a server with prediction, such as NETC-27's shot scene, or the net
  soak's short form.
- The step's cost is reported. If a second release build is too slow for every pre-merge
  run, it moves to the nightly gate, and the PR says which.
- A fixture proves the step: something ordered by `TypeId` behind the test-only
  `determinism-fixture` feature, which must make the two builds differ.

**Read first.** `engine/xtask/src/determinism.rs`; `engine/ci/pre-merge.ron` (protected:
`engine/ci` needs sign-off); NETC-27.

**Done when.** The fixture makes the step fail, naming the first differing tick; the step
passes on `main`; `cargo run -p xtask -- ci`.

**Review.** Filed with NETC-27 on the reviewer's ruling of 2026-11-14. It touches `engine/ci`,
a protected area: the plan goes to review first.

**Built.** The plan and its review: `/mnt/project-files/plans/ver14-plan.md`, `reviews/ver14-plan-review.md` (V1 to V6).
- **Traces.** `determinism_trace` (`euc_ecs/tests/headless.rs`) runs the serial headless world from seed 7 and writes the tick and blake3 of the world's snapshot each tick. `prediction_trace` (`euc_netcode/tests/prediction.rs`) runs the long-round-trip shot scene (a server and two predicting clients over the loopback link, a seeded conditioner with 2 % loss, the scene's virtual clock) and writes, each tick, hashes of the server's and each client's world state and of the packets each client's connection carried both ways in the last two seconds (the server's packet log: header fields, acks, message counts and the first plaintext bytes of each payload). Both are ignored and write only when `EUC_DETERMINISM_TRACE` names a file. Neither needs `test-net`.
- **Two builds** (`xtask/src/cross_build.rs`). A is `cargo test --release` in the workspace's target directory; B adds the crates' `tools` features (`euc_ecs/tools`; `euc_netcode/tools` and `euc_replication/tools`), sets `codegen-units=1` and builds in `target/determinism-b`, which the step deletes with the traces whatever happened. The `tools` features add the agent surfaces and their JSON and change no system, schedule or state. `compare` names the first tick that differs and which fields; a trace shorter than the ticks asked for fails. Each trace covers `verify.cross_build_ticks` ticks (600), a project setting in `verification.settings.ron`. A step killed from outside (a ci timeout) leaves build B's directory, which the next run reuses.
- **Controls.** Each scene's A trace runs twice and must match itself before A is compared with B (V1, V4).
- **The fixture.** The test-only `cross-build-fixture` feature (`euc_ecs`) adds a system that folds the `TypeId` hashes of eight types into a component on the first tick (V2). The types live in the test crate, whose metadata hash changes with the package's features (V3). The step builds it in A twice (they must match) and in B (they must differ): it diverges at tick 1. `check-test-hooks` fails a session host that turns `cross-build-fixture` or `determinism-fixture` on (V1).
- **Where it runs.** `xtask determinism` (pre-merge) runs the ECS scene and the fixture; `xtask determinism-net` runs the networked scene and is a step of `engine/ci/nightly.ron`, added in its own commit under Ollie's standing instruction with the plan review (V6). Timings are in the PR's log; the nightly pipeline's test in `euc_build` lists the step.
- **Tests** (`xtask`). `compare`: equal traces, the first differing tick and field, short and empty traces. With a stand-in runner: a fixture pair that matches fails the step, one that differs passes, and build B's directory and the traces are removed on success and on failure. `check-test-hooks` refuses either fixture on `euc_ecs`. `the_trace_length_is_a_project_setting`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row VER-14; qa-lead approval of the `engine/ci/nightly.ron` step `determinism across builds, net scene`: given (delegated, Decision Maker, 2026-12-02), reviews/done-sweep/batch-m6-ruling.md Q2; record `reviews/done-sweep/VER-14.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### VER-15 The bench host header: CPU family, model, stepping and steal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** `euc_verify_harness::bench::host_header()` adds the CPU family, model and stepping from
`/proc/cpuinfo` (a cloud model line such as "Intel(R) Xeon(R) Processor @ 2.10GHz" does not name
the microarchitecture), and a helper that reports steal time over a bench from the first line of
`/proc/stat` before and after ("n/a" where it cannot be read). Filed by TRAN-23's plan ruling
(`reviews/tran23-plan-review.md`, delegated review, 2026-11-19, T23): TRAN-23's measurement
Resolution judges a run's validity by steal, and today a shell wrapper records it.

**Tests.** The header names the three fields on Linux and says `unknown` elsewhere; steal over a
busy loop parses and is between 0 and 100%.

**Done when.** `cargo test -p euc_verify_harness`; `cargo run -p xtask -- ci`; replication's
budget benches print the new fields.

**Built (review).** `euc_verify_harness/src/bench.rs`: `cpu_signature()` reads `cpu family`,
`model` and `stepping` from the first processor block of `/proc/cpuinfo` (`unknown` when any
is missing or the file cannot be read), and `host_header()` prints it in brackets after the
model line. `StealMeter::start()` reads the first line of `/proc/stat`; `percent()` is steal
jiffies over all jiffies of its first eight fields since then (guest time is already inside
user and nice), `None` where the file cannot be read or no time passed, and `report()` says
`steal 0.4%` or `steal n/a`. `bench_replay_append*` prints the steal over its three runs
(replication's `bench_repl_16x60*` print the header, so the new fields, unchanged otherwise).
Tests: `the_header_names_family_model_and_stepping_on_linux`, `steal_over_a_busy_loop_is_a_share`.
A release run here printed `cpu Intel(R) Xeon(R) Processor @ 2.30GHz (family 6 model 173
stepping 1)` and `steal 2.2% over the three runs`.

Provisional on: nothing; no dependency.

Choices made here, and why:
- **Steal is a meter a bench holds, not part of the header**, because the header is taken
  before the bench and steal is a property of the bench's own interval.
- **Only the first processor block is read**: a host's cores share one signature, and a
  hybrid host's blocks would need a list the header has no room for.

Still open:
- The perf gate still does not read the header or the steal; TRAN-23's validity rule is
  applied by a person reading the log.

Person check (delegated, Decision Maker, 2026-11-28): none beyond the review, which is the code read in reviews/done-sweep/batch27-ruling-C.md (P18).
- None beyond the review. The `eucalyptus` MCP server did not connect in this container, so
  the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #726's VER-15 part (no B or S), which is the review its person check names (P18); record `reviews/done-sweep/VER-15.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### VER-16 An instruction-count report for hot-path benches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VER-15 | done |

**Goal.** A report, not a gate: the instructions a hot-path bench spends per measured unit (for
example `Recorder::tick` per delta tick past the warm-up), on CI hosts, so code changes and
regressions show whatever the host's noise. Filed by TRAN-23's plan ruling (T23). Instructions
are not time, so this never replaces a budget in milliseconds; whether it ever becomes a gate is
a person's decision.

**Read first.** Module spec: "Perf gates", "Benchmarks and budgets" in Implementation status
(the host header, VER-15; steal; VER-26's guard). This build spec: VER-15, VER-17 and VER-26's
Built paragraphs. `euc_verify_harness/src/bench.rs` (`exclusive`, `record`, the bench log);
`xtask/src/bench_guard.rs` (what counts as a bench); `euc_replication/tests/bench.rs`
(`run_16x60`, `timed_step`, `replay_fixture`, `run_replay_append`); `euc-verify`'s commands
and `xtask`'s `verify` pass-through; `docs/game-engine/settings.md` §9 (a setting or a named
constant).

**How instructions are counted.** Three ways were weighed:

- **Hardware counters through `perf_event_open`.** Real counts on the real CPU, cheap, in
  process. But this container's VM exposes no PMU (`perf_event_open` for
  `PERF_COUNT_HW_INSTRUCTIONS` fails with `ENOENT`), as most cloud VMs and CI containers do;
  `kernel.perf_event_paranoid` above 2 refuses it on others; the harness forbids `unsafe` and
  the syscall needs it; counts move by interrupts and by which way a spin loop goes, so they
  repeat to a fraction of a percent, not exactly. Not built; a later WP may add it as an
  in-process path where the counters can be read.
- **A software counter in the engine** (counting by hand in the hot path). Not instructions,
  and it would put measurement code in shipped crates. Rejected.
- **valgrind's callgrind** (chosen). It runs the bench binary on a synthetic CPU and counts
  every guest instruction (`Ir`), so the count is the same on any host whatever the load,
  steal or frequency, and it needs no kernel permission: it works in these containers and on
  Linux developer machines. `--collect-atstart=no --toggle-collect=<marker>` counts only
  inside one marker function the bench enters for each measured unit, so set-up and warm-up
  are left out. It is about 50 times slower than native, so the report runs a bench alone, not
  inside the perf gate. valgrind is GPL-2.0, but it is a tool run beside the build, like
  cmake: nothing links it and no crate is added.

Which hosts give counts: Linux on x86-64 or AArch64 with valgrind 3.20 or newer installed
(the cloud containers here have 3.22; `apt-get install valgrind` elsewhere). macOS (valgrind
does not run on current macOS or Apple silicon) and Windows give none: the report says
`instructions n/a: valgrind not found` per bench and exits 0, so a developer there runs it in
a Linux container. Callgrind's count is of the CPU valgrind emulates: code that picks a path
by CPU feature (AVX-512, which valgrind does not offer) takes the path valgrind reports, so a
count is compared with counts from the same valgrind version, not with native counters.

**Change.** `euc_verify_harness/src/bench.rs`: the counted window (below), reset when a bench
takes `exclusive()`. `euc_replication/tests/bench.rs`: `timed_step` wraps the server's
`receive` and `send` in `counted`, `run_16x60` opens the count after its 120 warm-up ticks
and records it; `replay_fixture` wraps `bench_record_tick` in `counted`, opens the count at
tick 120 (the warm-up `run_replay_append` cuts) and closes it after the session;
`run_replay_append` records it after its three runs. `euc_verify`: new `src/instr.rs` (the
covered benches, building them, running each under callgrind, reading the counts, the
report) and an `instr` command in `euc-verify`; `xtask` passes `instr` through like
`budgets-sync`. Nothing in a shipped crate changes. No new crate, no layer edge (the harness
is already every crate's dev-dependency).

**API.**

```rust
// euc_verify_harness::bench
pub const INSTR_LOG_ENV: &str = "EUC_VERIFY_INSTR_LOG";
pub const COUNTED_REGION_SYMBOL: &str;            // the --toggle-collect pattern
pub fn counted<T>(body: impl FnOnce() -> T) -> T; // one measured unit
pub fn count_from_here();                         // open the count (after the warm-up)
pub fn stop_counting();                           // close it, keeping the units
pub fn counted_units() -> u64;
pub fn record_counted(bench: &str, unit: &str) -> u64; // needs exclusive(), like record

// euc_verify::instr
pub struct InstrBench { pub package: String, pub test: String, pub name: String }
impl InstrBench { pub fn parse(spec: &str) -> Option<Self>; pub fn label(&self) -> String; }
pub const COVERED: &[(&str, &str, &str)];         // bench_replay_append, bench_repl_16x60
pub fn covered() -> Vec<InstrBench>;
pub const REPEAT_TOLERANCE_PCT: f64 = 1.0;
pub struct InstrRun { pub instructions: u64, pub units: u64, pub unit: String }
pub enum InstrOutcome { Counted(Vec<InstrRun>), NoValgrind, Failed(String) }
pub struct InstrResult { pub bench: InstrBench, pub outcome: InstrOutcome }
pub struct InstrReport { pub valgrind: Option<String>, pub results: Vec<InstrResult> }
pub fn callgrind_total(text: &str) -> Option<u64>;
pub fn logged_units(text: &str) -> Option<(u64, String)>;
pub fn run(root: &Path, benches: &[InstrBench], repeat: usize, out: Option<&Path>,
    progress: impl FnMut(&str)) -> Result<InstrReport, VerifyError>;
```

`cargo run -p xtask -- instr [--repeat N] [--out FILE] [--bench PACKAGE:TEST:NAME]...` builds
the benches' test binaries in release, runs each bench alone (`--exact --ignored
--test-threads=1`) under callgrind `N` times (default 1), and prints per bench the
instructions per unit, the units, the total and valgrind's version; with `--repeat` the spread
of the per-unit figure over the runs, exiting 1 when it is over `REPEAT_TOLERANCE_PCT`. `--out`
writes the same as JSON lines. Without `--bench` it runs `COVERED`.

**Why a named constant and not a setting.** Which benches the report covers, and the 1% the
repeat check holds, are engine developers' choices that change with the code (settings.md
§9), not a designer's or an operator's. `verification.settings.ron` is not changed.

**Steps.** 1. The harness window and its unit test. 2. The two replication benches count their
measured ticks. 3. A callgrind run by hand: check the marker is found, the count is the measured
region's, and it repeats. 4. `euc_verify::instr` and the command, with the pure parts unit
tested. 5. The report over both benches with `--repeat 3`, logged.

**Tests.** `euc_verify_harness`: `counted_counts_only_the_open_window` (a closed count runs the
body and counts nothing, an open one counts each unit, `record_counted` closes it, a new
`exclusive()` starts from zero). `euc_verify::instr`: callgrind's `totals:` and `summary:`
lines parse, a file without either does not; the instruction log parses; the spread over
runs; a bench name parses from `PACKAGE:TEST:NAME`. The report runs on the two covered
benches (the Done when).

**Settings.** None (above).

**Done when.** `cargo run -p xtask -- ci`; `cargo run -p xtask -- instr --repeat 3` runs on
`bench_replay_append` and `bench_repl_16x60` and its per-unit numbers repeat within 1% on one
tree.

**Review.** A person checks that a count belongs to the region it names (the marker is the
only toggle and nothing timed is left out), and decides whether the report should be logged by
the nightly gate (a protected `verify/gates` edit) or stay a command a person runs.
(Delegated, Decision Maker, 2026-12-08: the count is the timed region and nothing timed is outside it, batch43-ruling-a A5.)

**Built.** `euc_verify_harness::bench` gains the counted window (`counted`,
`count_from_here`, `stop_counting`, `counted_units`, `record_counted`, `INSTR_LOG_ENV`,
`COUNTED_REGION_SYMBOL`); the marker is the private, non-generic, never-inlined
`counted_region`. `euc_replication/tests/bench.rs` counts the server's `receive` and `send` in
`run_16x60` (900 ticks past 120 warm-up at 15 samples) and `bench_record_tick` in
`replay_fixture` from tick 120 (5,400 ticks over `run_replay_append`'s three runs); nothing it
times or asserts changed. `euc_verify::instr` and `euc-verify instr` (`cargo run -p xtask --
instr`) build, run under callgrind, parse `totals:` and the unit log, and report. The run here
(`--repeat 3`, 14 min, release, valgrind-3.22.0):

```text
euc_replication::bench_replay_append: 797,829 instructions a tick over 5400 ticks (4,308,275,692 counted); 3 runs: 797,829, 797,829, 797,829, spread 0.000%
euc_replication::bench_repl_16x60: 6,477,042 instructions a tick over 900 ticks (5,829,337,387 counted); 3 runs: 6,477,042, 6,477,042, 6,477,042, spread 0.000%
```

`bench_repl_16x60` counted the same total in all five runs made here; `bench_replay_append`'s
totals moved by at most about 1,000 instructions in 4.3 billion (the writer thread's
hand-over), far inside 1%. Tests: `counted_counts_only_the_open_window` (harness);
`the_marker_and_log_names_match_the_harness`, `callgrind_totals_and_summaries_parse`,
`the_instruction_log_parses`, `a_bench_parses_from_package_test_name`,
`the_spread_and_the_verdict` (`euc_verify`). `record_counted`'s name keeps it inside
`xtask check-deps`' bench guard check, which already matches `bench::record`.

Provisional on: nothing; no dependency, no new crate, no layer edge, no setting.

Choices made here, and why:
- **callgrind over hardware counters**: this container's VM has no PMU (`perf_event_open`
  for instructions gives `ENOENT`), the harness forbids `unsafe`, and callgrind's count is
  exact and the same under any load, which is what a figure compared across runs needs.
- **A window the bench opens, not a time cut**: the warm-up runs through `counted` too but
  is not counted, so a bench's instruction units are the units its timings judge, and one
  `counted` call per unit leaves the timed code as it was apart from one relaxed load.
- **One bench per valgrind process**: callgrind's total is per process, and running each
  bench alone also keeps other benches' threads out.
- **The covered list is a named constant** (`instr::COVERED`), not a setting (settings.md §9).
- **No-valgrind is `n/a` and exit 0**: a report, not a gate.

Still open:
- An in-process hardware-counter path (`perf_event_open`) for hosts with a PMU, which would
  be fast enough to run beside the perf gate; it needs `unsafe` outside the harness.
- (Delegated, Decision Maker, 2026-12-08: decided by the qa-lead, it stays a command a person runs; a nightly entry needs its own gate review, batch43-ruling-a A5.) Whether the nightly gate logs the report (a protected `verify/gates` edit) or it stays a
  command a person runs; it is not in `xtask ci` (14 minutes).
- Other hot-path benches opt in by calling `counted` and `record_counted` and joining
  `COVERED`.

Person check:
- (Delegated: read, test file only, A5.) `euc_replication` is networking; this change is to its bench test file only (two
  `counted` wraps, the window opened and closed, two `record_counted` calls).
- (Delegated: accepted, A5.) valgrind (GPL-2.0) is run as an external tool, like cmake; nothing links it.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect in this container, so the board was not
  updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A5, #766 (`1f71d202`) retro read on main; `instr --repeat 3` at ca9c0e04 in `ci-logs/sweep2/extra-b43.log` L86–88 (spread 0.000%); record `reviews/done-sweep/VER-16.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### VER-17 Benches name the ticks over their hard limit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** A bench that judges a hard limit on each tick's least over several runs (REPL-09's
`bench_replay_append`, 0.3 ms) prints, for each run, the tick indices over the limit, so a
repetition at the same tick across runs is visible: one that repeats is a code fault, one that
does not is host preemption. Filed by TRAN-23's plan ruling (ruling 4 and T23).

**Done when.** `cargo test -p euc_replication`; `cargo run -p xtask -- ci`; the indices print in
`bench_replay_append`'s output without changing what it asserts.

**Built.** `euc_replication/tests/bench.rs`: each run's summary in
`bench_replay_append*` now lists the ticks over 0.3 ms by session tick (warm-up included in
the numbering, so the same tick has the same number in every run), at most 32 and then
`and N more` (`over_ticks`, tested by `over_ticks_lists_session_ticks`). Nothing it asserts
or records changed. A release run here printed `5 over 0.3 ms: ticks 369, 705, 1067, 1289,
1355`, then `ticks 286, 750, …` and `ticks 1187`: no tick in two runs, so host preemption.

Provisional on: nothing; no dependency.

Choices made here, and why:
- **A list per run rather than a cross-run tally**, so a reader sees the raw evidence the
  ruling asks for; the cap keeps a badly preempted run's line readable.

Still open:
- Other benches that judge a least-of-runs hard limit can use the same helper when they
  appear; it lives in the bench file, not the harness, until a second one needs it.

Person check:
- (Delegated, Decision Maker, 2026-12-08: read, test file only, batch43-ruling-a A6; the board line is moot.) `euc_replication` is networking; this change is to its bench test file only. The
  `eucalyptus` MCP server did not connect, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A6, #726 (`d285b719`) retro read on main; the indices print in `ci-logs/sweep2/extra-b43.log` L102–109; record `reviews/done-sweep/VER-17.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). It has no dependencies.

### VER-18 The net soaks on the gate host: the host-rule values and the tick-time verdict

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** Run the net soaks (VER-05's loopback and MCP-23's real-UDP run) on the host the
P3b → P4 gate runs on, and from those runs set the four provisional host-rule settings of
MCP-23's C8 (`verify.soak_udp.probe_p99_ms`, `probe_max_ms`, `steal_pct` and
`session_cpu_share`), or record why their defaults stand. The recorded runs on the shared 4-core
VM do not settle them (the probe's worst overshoot reached 82 ms against a 100 ms bar, and
NETC-25 PR 1 recorded host stalls of 23 to 45 ms), and no nightly host exists yet. The same WP
gives VER-05's report-only server tick time its verdict, the person check on reference hardware
with MCP-23's real-UDP run and TRAN-19, since it needs the same host. That verdict is VER-05's
own and does not hold MCP-23 at review. It adds no row to the P3b → P4 gate, but must be closed
before P3b is called complete. Filed by the MCP-23 done ruling
(`reviews/wp-done-and-netc31-ruling.md`, D3).

**Before it starts.** A person names the gate host: choosing the gate hosts is an Open question
of the verification spec (hidden variants), and no nightly host exists. This WP does not choose
it. It records the machine it ran on: CPU model and cores, memory, OS and kernel, whether it is
a VM and shared, and the bench header's host line.

**Steps.**
1. On the gate host, from one engine commit: `cargo run -p xtask -- soak net --transport udp
   --minutes 10 --clients 16 --seed S --loss L` for seeds 1, 2 and 3 at 0% and 1% loss, and the
   loopback soak (`--transport loopback`) at the same seeds, keeping each run's log and JSON
   under `ci-logs/ver18/`.
2. Two runs with the host idle but for the soak, and one with a known load beside it (a
   `stress-ng --cpu <cores/2>` or a cargo build), so the host rule is seen to judge the first and
   call the second inconclusive.
3. From the probe's p99 and worst overshoot, the steal share and the session's CPU share across
   the idle runs, propose each value with its margin (for example the worst idle run's figure
   times 1.5, rounded), or say why the default stands. A value goes into
   `verification.settings.ron` only after the person check below; until then the proposal is a
   table in the PR.
4. From the same runs, VER-05's server tick time (p50, p95, p99 of the server `App`'s tick) at 16
   clients against `kernel.server_tick_budget_ms`, with TRAN-19's figures beside it, for the
   verdict.

**Tests.** None new: the soaks and their judges are VER-05's and MCP-23's. The runs are the
evidence.

**Done when.** The runs above are recorded; the four values are set, or the reason their defaults
stand is recorded; VER-05's tick-time verdict is recorded in its entry; `cargo run -p xtask --
check-settings`.

**Runs (2026-12-02).** The first six rows had nothing beside the session; five passed and the
seed 1, 0% run failed its prediction row (NETC-45's snap), so its figures are host figures only.
The gate host is a cloud container like the ones agents work in, as Ollie
chose in the project thread on 2026-12-02: an Intel Xeon at 2.30 GHz, 4 cores, 15 GB, Linux
6.18 under KVM, a shared VM (`ci-logs/ver18/host.txt`). Every run is from e6fc627e, built
`--release` (`cargo run --release -p xtask -- soak net ...`: a debug xtask builds the session
debug, and a debug session cannot hold 60 Hz with 16 clients on this host). Logs under
`ci-logs/ver18/`.

| Run | Verdict | Probe p99 | Probe max | Steal | Session CPU share | Server tick p99 |
|---|---|---|---|---|---|---|
| UDP seed 1, 0% | FAIL: prediction row, clients 4 and 11 (NETC-45); not a passing idle run | 1.03 ms | 16.2 ms | 0.69% | 0.31 | 3.42 ms |
| UDP seed 1, 1% | pass | 0.82 ms | 51.3 ms | 0.74% | 0.32 | 3.15 ms |
| UDP seed 2, 0% | pass | 0.98 ms | 20.9 ms | 0.72% | 0.30 | 2.71 ms |
| UDP seed 2, 1% | pass | 0.81 ms | 11.8 ms | 0.59% | 0.30 | 2.51 ms |
| UDP seed 3, 0% | pass | 0.68 ms | 44.4 ms | 0.73% | 0.30 | 3.02 ms |
| UDP seed 3, 1% | pass | 0.95 ms | 37.2 ms | 0.70% | 0.30 | 2.99 ms |
| UDP seed 1, 1%, 2 busy loops beside it | pass (judged) | 1.93 ms | 38.4 ms | 0.65% | 0.27 | 6.56 ms |
| UDP seed 1, 1%, 4 busy loops beside it | pass (judged) | 0.83 ms | 16.3 ms | 0.23% | 0.22 | 5.65 ms |

The loopback soak (its own profile: 100 ms, 1%) passed at seeds 1, 2 and 3, with the server
tick at p50 1.07, 1.15 and 1.08 ms, p95 1.72, 1.69 and 1.62 ms, and p99 2.23, 2.20 and 2.06 ms.

**Ruling (2026-12-03).** Given by the Decision Maker as delegated qa-lead under Ollie's standing
instruction, in `reviews/ver18-host-rule-ruling.md`, which is also the qa-lead sign-off for the
setting change:
- **Q1, the values.** Approved with changes: `probe_p99_ms` 3.0, `probe_max_ms` 100,
  `steal_pct` 2.0, `session_cpu_share` 0.5. Six runs were too few to set them: 108 earlier
  logged UDP soaks reached a probe p99 of 2.17 ms, a worst probe of 82 and 96 ms and steal of
  1.31%, so the values first proposed here (1.5, 80, 1.5) would trip on about one run in
  seven. Set in `verification.settings.ron` and `euc_verify_bots::HostRule`'s defaults.
- **Q2, CPU-bound load.** The server tick time as a host-rule input is rejected, because it is
  circular: a slow server would make its run inconclusive instead of failing. So CPU-bound load
  that the session still meets its budgets under stays judged, and step 2's expectation that a
  busy-loop run is called inconclusive does not hold with this probe. VER-44 adds an
  independent host signal, the CPU used outside the session.
- **Q3, VER-05's tick-time verdict.** Met on loopback; not met over UDP on the gate host (p99
  over the 3.0 ms budget in three of the six UDP runs: 3.02, 3.15 and 3.42 ms); cause not
  established. Steal stayed under 0.75% and the overrun follows the seed, so putting it on the
  host is not supported. Carried to VER-20: a run with the server pinned apart from the clients.
  Recorded in VER-05's entry.

Still open:
- (Met: Ollie chose "A cloud container like this one" on the build thread's decision card cmsg_01LTfZgig7JEGHXLqUk7Vi148NFhEqgcGFsyGQCHE9u8mt, his answer cmsg_01LTfZgig7JEGHXLqUk7Vi149kcxYjpALsXJeuwJP6v8sp, 2026-12-02T22:10:18Z. The implementer wrote this line in #916 (141845229); Ollie's answer was confirmed from the thread by delegated review, Decision Maker, 2026-12-08, batch38-ruling-b R9. It names the host for these runs and leaves the verification spec's Open question on gate hosts open.) Person check: a person
  names the gate host before the runs.
- (Decided: `reviews/ver18-host-rule-ruling.md` Q1 and Q3.) Person check: a person sets the
  four values, and approves the tick-time verdict, from these runs.
- (Decided: `reviews/ver18-host-rule-ruling.md` Q2, VER-44 filed.) Person check: a person
  decides whether the host rule should also read the server tick time, since the probe did not
  flag CPU-bound load (step 2).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the net soak), the
settings `verify.soak_udp.*` in `verification.settings.ron`, VER-05 and MCP-23 in the engine-mcp
build spec.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-b.md` R9, #916 (`eba85dd1`) read on main with `reviews/ver18-host-rule-ruling.md` (delegated qa-lead); VER-05's UDP tick-time verdict carried to VER-20 (:2144); record `reviews/done-sweep/VER-18.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). It has no dependencies.

### VER-19 The prediction row cross-checked against replication's routed count

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | todo |

**Scope.** The net soaks grade the `prediction` row only from the reconciler's own counters, so
its floor guards against a reconciler that compares nothing but not against a counter that is
wrong. The soaks read replication's per-client count of owned-entity values routed to the
prediction sink, an independent source, and fail the row when `ReconcileReport::compared`
disagrees with it beyond a bound the WP states. It is done when the row fails on a seeded
miscount and `cargo run -p xtask -- ci` passes. Off the P3b → P4 gate. Filed by the NETC-28 done
ruling (`reviews/wp-done-and-netc31-ruling.md`, D7), from P1 of `reviews/netc28-pr465-review.md`.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the net soak), the
prediction module spec (reconciliation), NETC-28 in the prediction build spec.

### VER-20 Reference-machine runs for carried checks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | todo |

**Goal.** Run each check carried here on the reference machine the verification spec names,
record the numbers against their budget rows, and file a WP for any miss. Off the P3b → P4 gate
unless a person puts it on. Filed by the done ruling (`reviews/done-sweep/layer0-ruling.md` S7);
a WP marked done with a reference-machine check its acceptance does not rest on carries the check
here, word for word, prefixed with its origin WP id.

**Done when.** Every Person check below is recorded with its numbers, and each miss has a WP.

Still open:
- Person check: PHYS-06d: `bench_region_rewind` and `bench_region_moves` (`cargo test --release -p euc_physics --test bench_region_queries -- --ignored --nocapture`) on the reference machine; the rewound rays against the 0.15 ms target and 0.3 ms hard limit.
- Person check: PHYS-13a: `bench_activate_chunks_40` and `bench_let_go_chunks_200` (`cargo test --release -p euc_physics --test bench_destruction_bulk -- --ignored --nocapture`) on the reference machine, at the worse of one region and a region edge: 0.03 ms target and 0.075 ms hard limit, 0.35 ms and 0.70 ms. Both missed their hard limits on a shared 4-core container (0.26 to 0.33 ms for a cell's first cut, 0.089 to 0.111 ms for a later one; 0.75 to 0.89 ms). Since PHYS-56 the row logs a batch marked destructible: its first cut takes 0.053 ms in one region and 0.095 ms on an edge there, and a later one 0.083 ms on an edge.
- Person check: PHYS-13b: `bench_debris_20k` (`cargo test --release -p euc_physics --test bench_debris -- --ignored --nocapture`) on the reference machine (14 workers), against 3.0 ms and the 4.5 ms hard limit, and the 1,500 pieces it prints. Missed, accepted for that package and carried: 212 ms on one core here, 153 on four busy ones. Open, for Ollie: are the 20,000 meant for the CPU's step, or for GPU debris with a smaller row for the CPU?
- Person check: PHYS-12a: `bench_cloth_40` on the reference machine (14 workers) against 0.6 ms and the 1.0 ms hard limit. Over 1.0 ms reopens PHYS-12a; between 0.6 and 1.0 ms is a budget question.
- Person check: VEH-03, VEH-04, VEH-05: the vehicle step on the reference machine: Reduced (2.0 to 2.3 µs here) against 2 µs and the 3 µs hard limit, Magic Formula at Full (9.8 to 10.6 µs here) against 10 and 15 µs.
- Person check: VEH-03, PHYS-55: the wheel step on terrain, `cost_of_a_step` (`cargo test --release -p euc_vehicles --test wheels -- --ignored --nocapture cost`) on the reference machine, against the same limits (Full 10 and 15 µs, Reduced 2 and 3 µs). On a height field, medians here on a busy shared container: brush Full 10.5 µs, brush Reduced 2.6 µs, Magic Formula Full 16.4 µs, Magic Formula Reduced 3.6 µs. On a mesh: 11.1, 3.1, 13.5 and 3.3 µs. A hard limit missed there means culling triangles in the exact sweep first, not a new budget (`reviews/exact-sweeps-midphase-ruling.md`, A, ruling 4).
- Person check: VEH-06: the same rows with every assist on, there. Here, on a shared machine: Reduced 2.7 and 2.8 µs on slabs, 2.9 and 3.1 µs on a height field, 3.5 and 3.7 µs on a mesh (brush and Magic Formula); Full 5.4 to 13.9 µs. The 3 µs hard limit stays, and a miss there means culling triangles first (`reviews/rays-kernel-seams-handling-ruling.md`, D).
- Person check: VEH-09: `cargo test --release -p euc_vehicles --test bench -- --ignored --nocapture` on the reference machine: `bench_traffic_150` (target 0.4 ms, hard 1.0 ms, the worst tick included, at 4 workers, on a height field and a mesh), `bench_car_kinematic` (0.2 and 0.3 µs) and `bench_promote` (20 and 50 µs). Here, on a shared machine: 0.33 ms on a height field and 0.38 on a mesh on average driving along, 0.45 and 0.50 ms (over the target) with the player jumping about, worst tick 1.10 ms (over the hard limit, in one run of three), and in six later runs with nothing else running 0.76 to 1.24 ms on a height field and 0.81 to 1.23 on a mesh, never the same tick over 1.0 ms twice; 0.28 µs; 21 µs. The recorded figure is the median driving along, so read the worst tick from the output.
- Person check: VEH-23: `cargo test --release -p euc_vehicles --test bench -- --ignored --exact bench_city_traffic_400 --nocapture` on the reference machine, at 4 workers, on a height field and a mesh: target 0.5 ms, hard 1.0 ms, the worst tick and the jumping player included. Here, on a shared machine: 0.75 to 0.90 ms on average driving along, 1.12 to 1.32 jumping (over the hard limit), worst tick 0.94 to 1.86. The recorded figure is the median driving along, so read the rest from the output. A miss goes to VEH-26.
- Person check: POP-13 (the pictures were judged by the Decision Maker): `cargo run --release -p euc_client --example traffic`, or without a window `-- --film <dir>@600-1020/60`, which writes eight pictures a second apart; once more with `EUC_TRAFFIC_CAMERA=street`. Look for: cars in their lane and on the right side, gaps between them, queues at red, none inside another, none sliding sideways or jumping at a junction. POP-11: the streets fill by themselves in the first 5 s, and nothing appears or vanishes in the picture after that.
- Person check: PHYS-18: `bench_step_subset` and `bench_step_subset_quiet` on the reference machine.
- Person check: BUILD-07: the build-time baseline on the reference machine. Run `cargo run -p xtask -- build --profile client-ship --time` and the same with `server-ship`. The clean and incremental wall times from `target/build-times/<profile>.json` go into `verify/baselines/` in a commit of their own, which a person approves (`qa-lead` owns that protected area). No build-time baseline is committed yet.
- Person check: PHYS-19: the rewind benches on the reference machine (14 workers).
- Person check: LGT-04: `bench_city_night_rain_competitive` on the reference GPU (1920 × 1080, Medium, 200 lamps): the median with SSR and contact shadows on, the median with both off, and their difference, judged against the competitive lighting budget (≤ 2.0 ms target, 2.5 ms hard limit, lighting spec Performance budgets); and `bench_city_night_rain#2` against the "Reflections (High, wet city)" row (≤ 1.0 ms, 1.6 ms).
- Person check: GEOM-04: `bench_crowd_skinning` on a GPU with timestamps, against the crowd skinning row (≤ 0.6 ms, hard limit 1 ms); on lavapipe it records nothing.
- Person check: MAT-10, TERR-15: run cargo test -p euc_terrain_render --test gpu --test lit on real GPU hardware; here they ran on lavapipe only. The tests compare numbers; TERR-15's goldens are compared on a software driver only and are skipped there. (batch41-ruling-a.md P2)
- Person check: MAT-10: measure terrain.draw on the reference GPU with eight textured layers in view against its budget; a software adapter cannot.
- Person check: ECS-11: record bench_changed_since on the reference runner and approve its baseline.
- Person check: WPART-12: run bench_sphere_query on the reference machine and record its baseline in verify/baselines/reference/euc_world.json (a protected path). If it misses the 4 µs target there, the next steps are a tighter node test (content bounds) and smaller entries.
- Person check: TERR-01: bench_sample and bench_sample_batch medians on the reference machine against 30 ns / 0.15 ms targets.
- Person check: ENV-03: cargo test -p euc_env_render on a real GPU, and the GPU timing budget.
- Person check: TERR-04: measure terrain.draw on the reference GPU against the budget (0.6 ms, hard limit 1.0 ms) and the CPU cost of prepare and build against 0.2 ms; a software adapter cannot.
- Person check: GEOM-13: run bench_geometry_cpu on the reference machine and record its samples (0.15 ms target, 0.3 ms hard limit).
- Person check: ISO-02: run bench_iso_frame_500_prims on the reference machine and record its samples (4 ms target, 12 ms hard limit).
- Person check: PHYS-17: run bench_snapshot_restore (in-memory) on the reference machine against 0.1 ms / 0.2 ms. A result over 0.2 ms reopens PHYS-17 as a defect; a result over 0.1 ms goes to a person as a budget question.
- Person check: GEOM-15: run bench_forest on reference hardware and confirm the new budget row (instance cull and batching over a million trees: target 0.2 ms, hard limit 0.35 ms) and its baseline in verify/baselines/reference/euc_geometry.json; lavapipe records nothing.
- Person check: GEOM-15: the four batch passes on a real GPU with and without multi_draw_indirect_count. By reading, the path without it is sound: the RHI falls back to the maximum draw count (euc_rhi command.rs:1159 to :1185) and the batcher zeroes the args past its draws.
- Person check: VFX-11: time vfx.smoke_paint and vfx.smoke_composite with four screen-filling occluders on one real GPU, at 1440p and 4K, against the competitive firefight budget (≤ 0.8 ms for all VFX). A result over budget goes to a person as a cost question (paint cap, VFX-22); it never changes opacity.
- Person check: MCP-07: run `bench_capture_1080p` (`cargo test --release -p euc_engine_mcp -- --ignored bench_capture_1080p`) on the reference GPU and record the capture's time and size.
- Person check: VFX-12: time the rain example (8,192 particles) and the weather step on the reference GPU against vfx's budget rows.
- Person check: MATH-12: run bench_frustum_batch on the reference machine and record its baseline in verify/baselines/reference/euc_math.json (the row exists, with no samples). If it is over the 2.5 ns hard limit there, as it is here, either the row is restated for SSE2 or intrinsic kernels are scheduled (they need euc_math on README §7.3's unsafe list).
- Person check: ECS-08: run the ECS `bench_*` tests on the reference machine and record samples in `verify/baselines/reference/euc_ecs.json` (all `samples` are empty); a hard-limit miss goes to ECS-30.
- Person check: TRAN-17: run bench_server_tick_150_udp in release on the dedicated-server reference VM; record the flood's added ms against 0.240 ms and honest inputs on time, late and lost per kind of tick. A late or lost honest input in flooded ticks above the clean ticks' rate files a WP.
- Person check: SET-02: run `cargo run --release -p euc_settings --example gpu_probe` on a desktop card faster than the reference and check the Ultra band (≤ 3,000 µs at 1080p); record the GPU, driver and date in the player-settings spec.
- Person check: PKG-04: the first-launch hitch gate on the reference GPU (real hardware with a vendor driver, not lavapipe). Package a game with its PSO payload from `euc-materials pso-payload` (`cargo run -p xtask -- package --game <crate> --out <dir> --key <file> --pso <dir>`) and start it with no pipeline cache on disk: the warm-up finishes before the first gameplay frame, and no frame in the first 60 s goes over 2× the frame budget because of a pipeline compile (packaging spec, Performance budgets). Start it again on the same driver: there is no blocking walk, the boot walk is served from the `.mpso` cache, and the same 60 s limit holds. No first-launch gate tool exists yet. The cache counters are `PipelineCacheStats` from `PipelineCache::stats` in `euc_rhi/src/pipeline.rs` (`blocking_compiles` for a compile that stalled, `disk_hits` and `disk_misses` for the cache), which nothing in a running game prints yet; `euc_materials`' `pso_cache_timing` example prints them. Frame times come from the frame metrics (`euc.frame.time_us`, the DIAG-06 frame page). Record the GPU, the driver, the counters and the worst frame here.
- Person check: GEOM-14: run `bench_cluster_cook` on a 16-core node and compare with the cook throughput row (1 M source triangles a second, hard limit 0.5 M); four cores here gave 0.54 M.
- Person check: GEOM-14, GEOM-21: the FLIP numbers are lavapipe's; check them on a real GPU,
  including `a_one_pixel_cut_looks_like_the_full_mesh_at_three_distances` within 0.01 at 2.5 m
  (0.0089 on lavapipe, an 11% margin).
- Person check: REND-10: a run on real GPU hardware (the tests ran on lavapipe only), including a backend where the expansion's nine storage buffers a stage are not available.
- Person check: VER-06: run the full-length cases on reference hardware and read the planner's time per tick (see VER-06's measurement). Since VER-28 (done) `gate.streaming_full` logs the partition update's time per tick; on a 4-core container 88% of it is the HLOD runtime (WPART-32), not the planner.
- Person check: VER-18: the 10-minute UDP net soak (16 clients, seeds 1 to 3, 0% and 1%) with the server pinned to cores apart from the clients', reading VER-05's server tick p50, p95 and p99 against `kernel.server_tick_budget_ms` (3.0 ms). On the shared 4-core gate host its p99 was over the budget in three of six runs with the cause not established (`reviews/ver18-host-rule-ruling.md` Q3).
- Person check: TRAN-02: run `cargo test -p euc_platform -p euc_transport` on macOS (one IO thread, `poll(2)`); every `test result:` line ok, no `FAILED` or `panicked`.
- Person check: KERN-24: run `server_tick_soak` (`cargo test -p euc_kernel --release --test server_soak -- --ignored --nocapture`, 60 s) on the reference machine against the fixed-step jitter row (tick start spacing at 128 Hz, ≤ 0.2 ms p99, hard limit 0.5 ms). A miss with plain sleep files the spin margin and its setting.
- Person check: DIAG-09: run `cargo test --release -p euc_diagnostics --test bench -- --ignored bench_` on the reference machine and record the samples of `bench_counter_inc`, `bench_histogram` and `bench_aggregate` in `verify/baselines/reference/euc_diagnostics.json` (≤ 8 ns, ≤ 40 ns, ≤ 0.08 ms; hard limits 20 ns, 80 ns, 0.15 ms). A miss on the record benches points at `Metrics::record`'s per-call shard lookup.
- Person check: BEH-20/BEH-23: `bench_perceive` on the reference runner against 0.35 / 0.5 ms; a miss there goes to a person as a budget question, with the floor split above.
- Person check: PHYS-43: `bench_projectile_sweeps` (`cargo test --release -p euc_physics --test projectiles -- --ignored --exact bench_projectile_sweeps --nocapture`) on the reference runner, on the default path, against the `sweep_projectiles` row (1.0 ms hard limit); the 4-vCPU host's slowest round was 0.984 ms.
- Person check: TERR-09/TERR-19/TERR-22: run `bench_ground_cover` on reference hardware; `foliage.scatter` plus `foliage.ground_cover` at 80 m in a dense meadow, at most 1.2 ms, and with mesh types too, `euc_terrain::bench_ground_cover_meshes` from TERR-35 (the compaction under `foliage.scatter`, the mesh draws under `foliage.ground_cover`; the bench prints each pass's median for both meadows). (batch41-ruling-a.md P2)
- Person check: VOX-05: `cargo test --release -p euc_voxel --test bench_rebuild -- --ignored bench_` on the reference machine; record the samples of `bench_voxel_rebuild_frame` (≤ 1 ms, limit 2 ms) and `bench_voxel_chunk_rebuild_32` (≤ 0.3 ms, limit 0.6 ms), and VOX-07's `bench_voxel_rebuild_frame_lods` (≤ 1 ms, limit 2 ms), in `verify/baselines/reference/euc_voxel.json`.
- Person check: REND-11: run `bench_graph_compile_cached` and `bench_graph_compile_cold` on the reference machine and record their samples in `verify/baselines/reference/euc_renderer.json` (≤ 50 µs, limit 150 µs; ≤ 0.8 ms, limit 2 ms). A hit over 50 µs files the storage-reuse follow-up in REND-11's Still open.
- Person check: REND-14: run `cargo test -p euc_renderer --test translucency` on real GPU hardware; it ran on lavapipe only, and no golden is added.
- Person check: REND-32: run `cargo test -p euc_renderer -p euc_geometry -p euc_materials` on real GPU hardware; it ran on lavapipe only.
- Person check: TRAN-11: on the dedicated-server reference VM, run `cargo test --release -p euc_transport -- --ignored bench_` and record the medians in `reviews/tran11-row-proposal.md`; the same run also runs T23's `cargo test --release -p euc_replication --test bench -- --ignored bench_replay_append --exact --nocapture` for `euc_replication.json`; then a person decides the P3 load row (`reviews/tran11-pr304-review.md` recommends ≤ 0.1 ms, hard limit 0.2 ms).
- Person check: UI-10: run `cargo test -p euc_ui --test fields --test goldens` on a real GPU: field glyphs must match the canvas there as on lavapipe.
- Person check: WTHR-12: run `cargo test --release -p euc_weather --test bench -- --ignored bench_ --test-threads=1` on the reference runner and record samples for `bench_celestial`, `bench_fronts`, `bench_regions`, `bench_wind_one` and `bench_wind_batch` in `verify/baselines/reference/euc_weather.json`. Leave `bench_wetness` without samples until the P5 clipmap exists (`reviews/done-sweep/retro-WTHR-12.md` N1).
- Person check: CHAR-16: the extra texture sample on every character pixel (the flat 1 × 1 texel is sampled even without a map) against the character fragment budget, in a measured hero scene on the reference GPU.
- Person check: CHAR-39: the three further texture samples (colour, metal-rough, emissive; the white 1 × 1 texel is sampled even without a map) on every character pixel against the same budget, in the same scene (`reviews/p5/char23-colour-ruling.md`).
- Person check: ENV-02: `bench_water_sample` and `bench_water_batch` on the reference runner (80 ns / 150 ns, 2 µs / 4 µs; 260 ns and 10.3 µs on a 4-core container at 1d9f28ee, with ENV-20's kernel).
- Person check: ENV-04: `cargo test -p euc_env_render --test atmosphere` on real GPU hardware (here lavapipe only; no golden).
- Person check: ENV-05: `tests/fog.rs` on real GPU hardware, and inject, light and integrate at 1440p against 0.6 ms.
- Person check: ENV-06: `tests/clouds.rs` on real GPU hardware, and clouds at quarter resolution with temporal reprojection (ENV-16) against 0.8 ms.
- Person check: ENV-12: the following-wind test in `euc_env_render` tests/gpu.rs on real GPU hardware (here lavapipe only).
- Person check: GEOM-16: `cargo test -p euc_geometry --test impostor` on real GPU hardware.
- Person check: LGT-16: the `lighting.volume` pass's cost on the reference GPU at 1440p, detail 2 (about 235,000 cells), with `r.light.volume` on by default.
- Person check: LGT-16: `cargo test -p euc_lighting --test volume` on real GPU hardware.
- Person check: MAT-16: run `cargo test -p euc_materials --test volume` on real GPU hardware.
- Person check: MAT-22/MAT-23: run `cargo test -p euc_materials --test visbuffer` on at least one hardware adapter per vendor.
- Person check: PHYS-36: `bench_projectile_sweeps` on the reference runner, against the 0.5 ms target.
- Person check: ENV-17: the fog budget (0.6 ms, hard 0.9 ms) on the reference GPU with the history's read and write
- Person check: VFX-26: `euc_vfx` `tests/translucent.rs` and the `euc_vfx` suite on real GPU hardware
- Person check: VOX-08e: time `encode_chunk_edits` of a fully edited region at `MAX_REGION_PIXELS` (798,732 bytes) on the reference machine, and put it in the voxel spec's CPU row with `catchups_stalled`: a stalling client re-encodes its region about every 5 s (`CATCHUP_STALL_SECONDS`), bounded by `MAX_CATCHUP_BYTES_HELD` and `MAX_CATCHUP_STARTS_PER_FLUSH` (`reviews/p4m-b17-pr878-review.md` N4).
- Person check: ENV-19: the fog sample's cost per translucent and particle fragment on the reference GPU, and the env and VFX translucent tests on real hardware
- Person check: ENV-26: `a_cloud_shadow_dims_translucent_surfaces_as_it_dims_opaque_ones` on real GPU hardware
- Person check: ENV-14: the sky cube pass's cost a face, and `tests/atmosphere.rs`, on real GPU hardware
- Person check: LGT-17: `euc_lighting` `tests/captures.rs` on real GPU hardware against the golden bound 0.093
- Person check: LGT-25: the BC6H twin bound 0.09 on real GPU hardware
- Person check: LGT-28: `rough_floor_reads_the_capture_corrected` on real GPU hardware against 0.145 full and 0.110 over the reflection
- Person check: LGT-26: the cluster pass with up to 64 capture boxes a froxel, and the masked walk, timed on the reference GPU in a many-rooms scene
- Person check: LGT-24: `tests/runtime_captures.rs` goldens on real GPU hardware
- Person check: LGT-32: `bc6h_slot_is_the_cpu_encoding_of_the_halves` on real GPU hardware (at least 90% of blocks bit for bit, error within 1.05× + 48)
- Person check: LGT-33: `bc6h_every_mode_matches_the_gpu` (`euc_renderer` tests/texture.rs) on real GPU hardware
- Person check: APIPE-14/APIPE-39: `bench_bc7_4k` on a 16-core reference machine against the 4K cook row (1.5 s target, 4 s hard limit); 4.14 s median on 4 cores here (`ci-logs/done-sweep/extra-b27-benches.log`:34)
- Person check: ECS-10: run `bench_rollback_restore` (0.1 ms / 0.2 ms), `bench_rollback_capture_10k_x8` (0.25 ms / 0.5 ms) and `bench_rollback_restore_10k_x8` (1 ms / 2 ms) on the reference machine against their rows (`verify/baselines/reference/euc_ecs.json`). The container measured 0.048 ms, 0.32 to 0.38 ms and 0.55 ms. A result over a hard limit reopens ECS-10 as a defect; one over its target goes to a person as a budget question (a budget change or a layout WP).
- Person check: VER-29: record bench_emit's baseline on the reference machine
- Person check: VER-29: `euc_transport`'s `bench_load_16x60_sans_io` and `euc_anticheat`'s `bench_motion` (`bench_ac_16`, `bench_ac_150x60`) measure a budgeted time but only print it; on the reference machine, decide with each module's owner whether each becomes a recorded row against its spec's budget, so a budgeted bench does not stay untracked.
- Person check: ENV-16: on the reference GPU with `r.env.cloud_temporal` on, record `env.clouds`' GPU time at quarter resolution against the cloud budget (0.8 ms, hard 1.2 ms).
- Person check: GEOM-26: on the reference GPU, measure the visibility buffer's id raster with and without the impostor fade's `discard`; if the fade costs, file a WP that gives fading records groups of their own.
- Person check: LGT-31: run `cargo test -p euc_lighting --test bench -- --ignored capture` on the reference GPU and record the four `bench_capture_*` rows with `budgets-sync --write`; the targets were set from the work, so a row over its target goes to a person to rule on the row.
- Person check: POST-05: with DRS on, record the longest run of frames over the GPU budget in the spec's spike row (target ≤ 2 consecutive, hard 4). On lavapipe timings land two frames late and the run is 3; if the reference GPU shows the same, a person decides whether to restate the target or add the renderer's heavy-frame hint. The row is not changed before then.
- Person check: MEM-13: in a P4 game session on the reference machine with `mem.budget_profile` `auto`, record each tag's peak `subtree_bytes` from the memory report against the chosen built-in profile; a tag over its soft budget in normal play goes to a person to restate the profile's row.
- Person check: VOX-09: on the reference machine, run `cargo test --release -p euc_voxel --test bench_rebuild -- --include-ignored` and record `euc_voxel::bench_voxel_paint_frame` with `budgets-sync --write` (target 0.25 ms, hard 0.5 ms; 0.128 ms median on a 4-core container, `extra-b32-ruler.log`); a row over its target goes to a person to rule on the row.
- Person check: MEM-18: in a browser session of the 2D client on the reference machine with `mem.budget_profile` `auto` (so `web`), record each tag's peak `subtree_bytes` from the memory report against the `web` profile; a tag over its soft budget in normal play goes to a person to restate the row.
- Person check: ENV-22: on the reference GPU, time `env.cloud_sky` while clouds move (2,048 marches a frame; 32,768 on its first frame) beside the clouds' own budget row; a cost a person finds too high goes to a WP (a coarser table or fewer texels a frame).
- Person check: LGT-36: on the reference GPU, run `cargo test --release -p euc_lighting_bake --test time_keys -- --ignored --exact measure_time_key_costs --nocapture` and record `lighting.probe_blend` and the lightmap pass with one key and with two (lavapipe: 0.67 ms, 2.12 ms and 3.86 ms, `extra-b33-2.log`); the lightmap pass has no budget row yet, so the figures go to a person to set one.
- Person check: REND-34: on the reference GPU, the cost of decoding compact static instances in vertex shaders against REND-32's expanded path over the same scene; a cost a person finds too high goes to a WP (a per-frame decode cache).
- Person check: TERR-21: on the reference GPU, time ground-cover shadows (`foliage.ground_cover_shadow`) against the 'Shadow passes share (terrain + foliage)' row (1.0 ms target, 1.5 ms limit); `bench_ground_cover` draws no shadow view yet, so the run adds one or times a shadow view in a frame capture; a miss goes to a WP.
- Person check: POST-07: time post.dof.* at 4K on the reference GPU against the spec's 0.8 ms target (1.2 ms limit) for the cinematic tier, and post.mblur.*, which has no budget row yet.
- Person check: IO-07: on the reference machine with a cold page cache, run `euc_platform` `tests/read_queue.rs` and `cargo test --release -p euc_io --test native_reads bench_package_reads -- --nocapture`, and record MiB/s for `portable` and `io_uring`; if io_uring does not win, file a WP to make `io.backend`'s `auto` prefer portable.
- Person check: LGT-02: on the reference GPU, run `cargo test --release -p euc_lighting --test bench -- --ignored bench_city --nocapture` and record `bench_city_day`, `bench_city_night_rain`, `bench_city_night_rain_competitive` and `bench_city_night_signs` against the module's budget rows (city day 5.0 ms target, 6.0 ms limit; city night rain 5.5 ms, 6.5 ms).
- Person check: TRAN-12: on the reference VM, rerun `cargo test --release -p euc_transport -- --ignored bench_` and bring TRAN-11's row proposal with the figures (container figures: `ci-logs/sweep2/extra-b35.log` L48 to L66; reviews/done-sweep/batch35-ruling-security.md).
- Person check: APIPE-22: run `bench_ddc_remote_batch` against a real S3-compatible store in the same region and record it against the budget row's 20 ms target and 60 ms hard limit (loopback: 4.26 ms, `ci-logs/sweep2/extra-b34.log` L814; reviews/done-sweep/batch35-ruling-security.md).
- Person check: VER-37: run one `gate.mutation` nightly on the reference machine and check that `mutation_minutes` 150 and `mutation_max_mutants` 200 finish inside `timeout_s` 12,600 with room to spare; adjust the settings (not the timeout) if they do not (`reviews/done-sweep/batch36-ruling-a.md`).
- Person check: APIPE-39: run `cargo test --release -p euc_asset_pipeline --test bench_bc7 -- --ignored --nocapture` on the 16-core reference workstation and replace the divide-by-four figures; hard content must stay under 4 s (sweep at 356e91b5 on 4 workers: 4.42 s and 13.68 s, about 1.11 s and 3.42 s scaled; `reviews/done-sweep/batch36-ruling-a.md`).
- Person check: ISO-07e: run `bench_iso_gpu_frame_500_prims` (`euc_iso` tests/bench_gpu_frame.rs) on the reference machine's GPU and record its samples (2 ms target, 8 ms hard limit); on lavapipe it measured 14.1 ms (`ci-logs/sweep2/extra-b34.log` L1041).
- Person check: ENV-21: `bench_cloud_noise_cook` on the reference runner and record its samples (≤ 2 s, hard 4 s; a median of 1.00 s on the 4-core container).
- Person check: ENV-13: on the reference GPU, time `env.wind` for the followed 128 × 16 × 128 volume (not measured: lavapipe only); a cost a person finds too high goes to a WP. (batch37-ruling.md P2)
- Person check: ENV-18: on the reference GPU, time `vfx.fog_media` with a few thousand smoke particles near the camera, and the fog (with `env.fog_smoke_clear` and the target's extra load a froxel) against the fog budget (0.6 ms, hard 0.9 ms); a miss goes to a WP. (batch37-ruling.md P2)
- Person check: ENV-23: on the reference GPU, run `bench_150_pocket` with `r.env.cloud_mode = flat` and fog Low against the competitive row (clouds 2D + fog Low ≤ 0.8 ms, hard 1.0 ms), and record the frame with the whole held shadow map re-marched (the 4 km step); a miss goes to a WP. (batch37-ruling.md P2)
- Person check: LGT-30, LGT-49: run `cargo test --release -p euc_lighting_bake --test mesh_gi_cook -- --ignored --exact bench_mesh_gi_size --nocapture` and write its sample with `budgets-sync --write` in a commit of its own (qa-lead); the measure is bytes over bytes, so any machine gives the reference value (1.55% at #984, both sides as a package stores them); it is under the 2% target (batch39 P3 measure restated in `reviews/p4m-pr984-review.md` Ruling 1). (batch39-ruling-a.md P2)
- Person check: LGT-34: on the reference GPU, run `measure_capture_encode_two_region` (both variants, one 128² capture) beside APIPE-40's `bench_capture_encode` line, and confirm the default (two-region on at High and Ultra only): if the two-region encode is over the 0.6 ms hard limit, file a WP to turn it off at High or make the score cheaper. (batch39-ruling-a.md P2)
- Person check: LGT-37: on the reference GPU, run `cargo test --release -p euc_lighting --test probe_pages -- --ignored measure_probe_pages --nocapture` and record `lighting.resolve` flat and paged (lavapipe: 1.95 and 3.59 ms at 256²), and the forward pass with paged probes; a cost a person finds too high goes to a WP (a budget row or a cheaper lookup). (batch39-ruling-a.md P2)
- Person check: REND-33: run `cargo test --release -p euc_renderer --test bench_rebase -- --ignored --nocapture` on the reference machine and record the `bench_rebase` samples in `verify/baselines/reference/euc_renderer.json` (≤ 1.5 ms, hard limit 3 ms; 4.4 ms on the 2.1 GHz container, almost all for the 16,384 full instances). A hard-limit miss files the cell-relative full instances named in REND-33's Still open.
- Person check: POST-18: on the reference GPU at 4K with DRS held at 0.5, time the fog, cluster and cloud passes against the same passes at a native 0.5 render size; the difference is the cost of dispatching over the allocation, which POST-27 removes (`reviews/done-sweep/batch42-ruling-a.md` R2); since POST-27 (done) the dispatches cover the rectangle, so the two should be close, and this run is also POST-27's re-timing (`reviews/done-sweep/sweep-all-d-ruling.md` row 10). In the same session, record post's passes' GPU times (TAA, bloom, composite and tonemap) at those settings: POST-30's `hdr_finite` entry rule runs on every colour post reads and has no hardware figure; a cost a person finds too high goes to a POST WP (`reviews/p4w-pr1037-review.md` N2; `reviews/done-sweep/sweep2-a-ruling.md` row 5).
- Person check: TERR-26: on reference hardware, run `cargo test --release -p euc_terrain_cook --test bench_editor -- --ignored --nocapture` and record `euc_terrain::bench_brush_stroke` (≤ 8 ms, hard limit 16 ms; 18.5 ms on a 4-core container, so TERR-37 is filed) and `euc_terrain::bench_region_recook` (≤ 1 s, 3 s; 475 ms there) into their rows of `verify/baselines/reference/euc_terrain.json` (`reviews/done-sweep/batch43-ruling-a.md` A1).
- Person check: WPART-28: WPART-19's incremental HLOD rebuild on the P4 world's cook (`eucalyptus-cook world hlod`, one moved object), against the budget row's 20 s target and 60 s hard limit.
- Person check: LGT-09: the surface cache update's GPU time at Medium and High on the reference GPU (`measure_surface_cache_update` prints it), against the spec's 1.0 ms for both caches.
- Person check: WTHR-13: on the reference runner, run `cargo test --release -p euc_weather --test bench -- --ignored --nocapture --test-threads=1 bench_wind` three times; fill `samples` for `bench_wind_one` and `bench_wind_batch` in `verify/baselines/reference/euc_weather.json` (protected) and judge the 0.12 ms and 200 ns hard limits there. Over a hard limit: file a bit-identical batched evaluator for `sample_batch` (WTHR-13's Still open).
- Person check: VFX-27: `bench_spawn_storm` with lit sprites in both volume modes, on the reference machine; lavapipe timings are not budgets. (batch47-ruling-b.md B10)
- Person check: WPART-32: the before and after columns of the next `gate.streaming_full` run on the nightly host. (batch47-ruling-b.md B11)
- Person check: LGT-39: on the reference GPU, the surface cache's light pass and `lighting.radiance_cache_update` at Medium and High (`measure_radiance_cache_update`, `measure_trace_with_many_instances`), against the spec's 1.0 ms for both caches.
- Person check: LGT-39: the SDF clipmap's CPU composition on a game's content (`measure_sdf_clipmap_compose`) against the render thread's 0.3 ms, and whether `r.gi.sdf_clipmap_update_cells`' tiers suit it (1.3 to 2.8 ms a frame on the cloud container at 300 km/h); over it, composition moves off the render thread (LGT-39's Still open).
- Person check: LGT-40: the five screen-probe passes on the reference GPU at 1440p (`measure_screen_probes`, scaled) against the spec's "Screen probes + integrate" 1.5 ms (hard limit 2.2 ms); lavapipe's trace is not a budget. (batch49-ruling-b.md B1)
- Person check: LGT-41: on the reference GPU at 1440p with SDF GI on (`r.gi.method` `sdf`, the competitive tier's preset and High), "Screen probes + integrate" (1.5 ms, hard limit 2.2 ms) and "Total lighting GPU, competitive tier" (2.0 ms, hard limit 2.5 ms), and a corner compared with `r.gi.screen_probe_gtao` on and off; lavapipe's numbers are not a budget. (batch50-ruling.md B1)

- Person check: APIPE-40: run `cargo test --release -p euc_lighting --test bench -- --ignored --exact bench_capture_encode --nocapture` on the reference GPU and record LGT-31's (LGT-34's) reference sample of `bench_capture_encode` (High, two-region on) against the "Capture BC6H encode (128², 8,190 blocks)" row (≤ 0.3 ms target, hard limit 0.6 ms). It is the run-time encoder's cost without APIPE-40's: run-time captures keep LGT-34's best-only nudge (`lighting.capture_encode_two_region`, ratio 1/1), and only the cook nudges every mode within 5/4 (`reviews/p4m-pr926-review-b.md` C6; on lavapipe the two-region encode is 151.1 ms at APIPE-40's head against 168.9 ms on main, `ci-logs/p4m/apipe40-c5-evidence-*.log`). A wider run-time nudge (5/4) is a later setting, ruled on with that sample in hand (LGT-48).
- Person check: VOX-12: on the reference machine, run `cargo test --release -p euc_voxel_net --test edits_net -- --exact the_sync_pass_cost_at_64_clients_and_1024_regions --nocapture` and put the printed figure in the voxel spec's CPU row ("The server's voxel flush, sync pass included, with nothing to send, at 64 clients × 1,024 regions", ≤ 0.25 ms a send; 0.110 to 0.114 ms optimised in a cloud container). Over 0.25 ms, file a WP. (batch52-ruling.md B1)
- Person check: LGT-43: on the reference GPU at 1440p with SDF GI on, the card capture's GPU time (the capture raster and `lighting.surface_cache_capture`) in a steady frame at `r.gi.surface_cache_captures` 16 (Medium) and 64 (High), and over a camera cut that makes hundreds of cards resident, against the spec's 1.0 ms for both caches; over it, file a WP to batch cards into one pass (a scratch atlas). (batch53-ruling.md B1)
- Person check: WPART-34: (carried from MEM-19) whether 16 MB suits the P4w 3D slice's cells. Measure the slice's largest cell's arena use on a page (the P3a phase game's web build in Chrome, with VER-33's run) and set `mem.web_cell_arena_reserve_mb`'s default from it with headroom; a cell over the cap fails its allocation. (batch56-ruling.md B3)
- Person check: APIPE-50b, APIPE-52: on a 16-core reference machine, run `cargo test --release -p euc_asset_pipeline --test bench_bc7 bench_bc7_4k -- --ignored --nocapture`, the same with `--test bench_etc2 bench_etc2_4k`, and `measure_cook_scaling_4k`, against the module spec's two 4K cook rows (1.5 s target, 4 s hard limit). Here on 4 cores `bench_etc2_4k` took 6.12 to 7.66 s, and APIPE-52's scaling fit projects 1.88 s (BC7) and 2.82 s (ETC2) on 16. APIPE-52 is held on this run: both within 1.5 s marks it done; either over files the narrower-search WP of `reviews/p4w-pr1030-review.md` §5, which takes the 1.5 s target, and APIPE-52 is marked done on its delivered scope. The `bench_bc7_4k` run also answers the APIPE-14/APIPE-39 lines above. (sweep-all-a2-ruling rows 8, 15)
- Person check: PHYS-39: on the reference runner, with today's controller's control row within 15% of its reference (R181), run the shipped `mover-cost` (`euc_verify_bots`, release, no `test-faults`, load under 1) and record the open field's and the wall's absolute bars at 0 m (mean ≤ 8 µs and ≤ 15 µs). A slower host met them (4.23 and 9.27 µs; its control row 9.0 to 9.5 µs against 6.1 to 6.5 µs, `ci-logs/phys39/bench-shipped-after.log`) but they were not judged there. A miss reopens PHYS-39's cost as a defect. (sweep-all-c-ruling.md PHYS-39)
- Person check: TERR-37: on reference hardware, `cargo test --release -p euc_terrain_cook --test bench_editor -- --ignored --nocapture`: record `euc_terrain::bench_brush_stroke` against the Brush stroke apply row (≤ 8 ms, hard limit 16 ms; 5.0 to 5.6 ms on a 4-core container, 11.2 ms on one core) and `bench_brush_paint` (no row; 21.6 to 22.1 ms there), with TERR-26's line above. (sweep-all-e-ruling.md row 5)
- Person check: POST-31: on GPU hardware that stores an overflowing half float as +Inf (not lavapipe, which stores 65504), from `engine/`, run `EUC_REQUIRE_GPU=1 cargo test -p euc_post --test gpu`, which holds `a_bright_field_leaves_every_bloom_level_within_half_range` and `bright_and_non_finite_hdr_keeps_its_hue_through_post`; the "GPU tests run on adapter" line must name the hardware GPU, and every `post.bloom.<i>` level must read back finite and below 65504. This is the Done-when's first branch, which lavapipe could not run (the WP's test checks the strict bound there). A failure goes to a POST WP. (`reviews/done-sweep/sweep4-ruling.md` row 3)
- Person check: TRAN-43: on the dedicated-server reference VM, under a container runtime that leaves containers at systemd's soft open-file limit of 1,024 (containerd 2, or Docker 25 or later, with no `LimitNOFILE` override), run the gateway image `up.sh` packs (`euc_online_svc/cluster/.out/images/webtransport-gw-server-linux-x86_64.oci`) with the arguments `fleet.yaml.in` gives it, a leaf from `euc-local-certs webtransport`, the default `net.gateway.max_ports` (1,024) and no `--ulimit`: its start line reads `open files: soft 1024 before, 1088 after, hard <hard>, need 1088, raised`. Then with `--ulimit nofile=1024:1024`: it refuses to start, naming the soft limit, the hard limit (1024) and the need (1088). Record the runtime and its version. `tests/open_files.rs` proves both in process; kind's runtime gave a soft limit of 20,000, so the cluster run never raised it. (`reviews/p4w-pr1065-review.md`, "Person or hardware checks"; `reviews/done-sweep/sweep6-ruling.md` row 1)
- Person check: TERR-18, GEOM-30: on reference hardware, from `engine/`, run `cargo test --release -p euc_terrain_render --test foliage -- --ignored --exact bench_forest_dense --nocapture` and record `euc_terrain::bench_forest_dense` (the GPU time of `geometry.cull`, `geometry.cull_late`, `renderer.gbuffer`, `renderer.gbuffer_late` and `geometry.impostors` at 2560 × 1440 from the middle of `forest_dense` along its diagonal) against the "Persistent foliage culling + draw, dense forest" row (≤ 1.5 ms, hard limit 2.5 ms) and set its baseline in `verify/baselines/reference/euc_terrain.json`; the bench prints "not measured" on a software rasteriser or without timestamps. Then run `forest_dense_whole_world` the same way and record its `drawn:` line and the adapter. The time includes GEOM-30's one visible-list append and its second atomic per kept instance. A miss files a TERR or GEOM WP. (`reviews/done-sweep/batch41-ruling-a.md` Q3b; `reviews/terr34-scope-ruling.md` C11; `reviews/p4w-pr1067-review.md`, "Person and hardware checks"; `reviews/done-sweep/sweep7-ruling.md` rows 3 and 4)
- Person check: ECS-30: on the reference machine, run `cargo test --release -p euc_ecs --test bench -- --ignored --nocapture` and record `bench_iter_simple` (hard limit 0.6 ms; 9.0 ms on a 4-core container, where a plain slice loop doing the same work takes 1.39 ms) and `bench_par_iter_simple` (0.12 ms; 2.8 ms there) against the ECS spec's iteration rows, with a plain slice loop's time on the same machine beside each. Carried by `reviews/done-sweep/sweep9-ruling.md` row 6.
- Person check: ECS-45: in the same run, record `bench_despawn_batch` (hard limit 4 ms; 3.7 to 4.0 ms on a 4-core container) and `bench_despawn_tracked` (4 ms; 5.0 to 5.4 ms there). If the tracked row misses 4 ms, file a batched-despawn WP. Carried by `reviews/p4-followups-ruling.md` point 1.
- Person check: ECS-13: on the reference machine, run `cargo test --release -p euc_ecs --test bench -- --ignored --nocapture --test-threads=1 relation` and record `bench_relation_link` (150 ns target, 300 ns hard limit; 160 ns on a 4-core container) and `bench_relation_cascade_despawn` (3 ms target, 6 ms hard limit; 8.6 ms there, over the limit). If the cascade misses 6 ms, file a WP. Carried by `reviews/done-sweep/sweep10.md`.
- Person check: WTHR-09: on the reference machine, run `cargo test --release -p euc_weather --test bench -- --ignored --nocapture --test-threads=1 bench_wetness` and record it against its row (0.15 ms target, 0.30 ms hard limit; 0.196 to 0.234 ms on a 4-core container). Over the target goes to a person; over the hard limit files a WP. Carried by `reviews/done-sweep/sweep10.md`.
- Person check: ADB-07: record reference samples for `bench_cycles_edit_5m`, `bench_cycles_batch_1k_5m`, `bench_reverse_deps`, `bench_cell_closure`, `bench_mreg_resolve_5m` and `bench_mreg_open_5m`; then keep or restate the `bench_mreg_resolve_5m` row (100/300 ns), with ADB-14. Carried by `reviews/done-sweep/sweep11-ruling.md`.
- Person check: MEM-07: run `bench_arena`: `bench_frame_alloc` against its 2 ns target and 4 ns hard limit, for `FrameArena` and the virtual `Arena` (3.77 and 4.19 ns on a shared container). Over 4 ns files a WP. Carried by `reviews/done-sweep/sweep11-ruling.md`.
- Person check: WPART-16: the cook time of the proxy atlases (`reviews/wpart16-ruling.md` D7). Carried by `reviews/done-sweep/sweep11-ruling.md`.
- Person check: TERR-10: time `foliage.interaction` with 64 stamps a frame, within the ground-cover budget, beside the TERR-09/TERR-19/TERR-22 line. Carried by `reviews/done-sweep/sweep11-ruling.md`.

### VER-21 GPU tests fail when an adapter is required

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Scope.** GPU tests return early when the machine has no adapter, so a run with no adapter
passes them silently and a test log cannot show they ran. When `EUC_REQUIRE_GPU=1` is set, the
shared `device()` helpers panic on `NoAdapter` instead of returning, and print the adapter's
name once when they find one; `xtask ci` sets the variable when a Vulkan ICD is installed. A
skipped GPU run then fails loudly, and a log names its adapter. Off the P3b → P4 gate. Filed by
the done sweep's ruling on GPU evidence (`reviews/done-sweep/batch1-ruling-b.md` B1).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (test tiers), the RHI's
`tests/gpu.rs`.

**Built.** `euc_rhi` gains `REQUIRE_GPU_VAR` (`EUC_REQUIRE_GPU`), `gpu_required()`, `Device::headless_for_test()` and `Device::for_test(result)`.
- **What the helpers return.** With an adapter, they return the device, and print the adapter's name, type, backend and driver once per test binary, straight to the stderr handle so the test harness does not capture it and the ci log names the adapter. With no adapter, they return `None`, so the test skips; with the variable set to `1`, they panic instead. Any other device error panics.
- **Call sites.** Every GPU test's device helper and early return across the workspace now goes through them: 74 files of `Device::headless().ok()` and `let Ok(device) = Device::headless() else`, the RHI's own `device()` helpers (`tests/gpu.rs`, `lost.rs`, `staging.rs`, `cts/util.rs`), the iso helpers, and `is_err()` early returns. After the #665 review (B2), also `euc_package/tests/prewarm.rs`'s `launch`, `euc_renderer`'s `parallel_record.rs` (which made a `Renderer::headless(..).ok()`) and `staging.rs`, `euc_rhi`'s `driver_change_invalidates` and `cts/instance.rs` (an instance with no adapter asserts the variable is unset), and the `euc_engine_mcp` tool tests whose tool makes the device (`char.rs`, `lighting.rs`, `render.rs` twice, `terrain.rs`), which now assert `!gpu_required()` before skipping on "no GPU adapter". Left as they are: `euc_verify/tests/shots_gate.rs`, which skips only its GPU-class assertions with no GPU class, and `euc_lighting/tests/bench.rs`'s test of the no-hardware path. Production code keeps `Device::headless()`.
- **`xtask ci`.** The new `xtask/src/gpu.rs` sets the variable for every step when a Vulkan driver manifest is installed. On Linux it looks at a file named by `VK_DRIVER_FILES` or `VK_ICD_FILENAMES`, else a `.json` in the loader's `icd.d` directories. A value the caller set wins. `ci` prints which applied. Other platforms are not detected, so the variable must be set by hand there.
- **Tests.** `a_missing_adapter_skips_unless_a_gpu_is_required` (in `euc_rhi`), plus `a_driver_is_found_by_variable_or_directory` and `the_caller_decides_else_a_driver_does` (in xtask).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row VER-21; Architect approval of `euc_rhi` (`src/device.rs`, `src/lib.rs` and the test helpers in `lost.rs`, `pipeline.rs`, `resources.rs`, `tests/`) for `302c1600` (#665): given (delegated, Decision Maker, 2026-12-02), reviews/done-sweep/batch-m6-ruling.md Q3; record `reviews/done-sweep/VER-21.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### VER-22 Third-party content audit of an earlier side game's imports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Scope.** List everything commits bae46293 and e865b081 added to the engine, and every later commit
of that side game, and check each byte that survives on main (tables, sequences, drum values, names,
strings, maps, palettes, test fixtures) against being a third party's content; replace what is, and
record the result. Two traces have been found so far, each by a done ruling: a game's opening text in
a narrative test (NARR-15) and a game's wave table in a chip sequencer test (AUD-14); the second was
data, which a text search does not find. The chip sequencer's drum values were not compared. No
game's content, text or assets may be in the engine (AGENTS.md). Off the P3b → P4 gate. Filed by the
done sweep (`reviews/done-sweep/batch3-ruling-b.md` B5, and the Decision Maker's note on it).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md); AGENTS.md (no game content
in this repository).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_audio_chip -p euc_ui`; `cargo run -p xtask -- ci`.

**Built (review).** Audited on main at cb4b47cb; the record is `reviews/ver22-content-audit.md`.
- **Scope:** both commits and the 20 later commits that touched the side game. The game itself left the repository in 8fe8b97f.
- **Text:** a search for the source game's names and vocabulary over `engine/` and `docs/` found nothing left.
- **Data and strings:** every constant table, numeric fixture and string literal in the surviving modules was read. That covers `euc_audio_chip`, `dialogue.rs`, `menu.rs`, `name_entry.rs`, `euc_gameplay_grid`, the canvas, `euc_tilemap`, `euc_voxel`, the `new_game` scaffold and `euc_client`.
- **Replaced:**
  - The sequencer test's drum kit. Its first drum matches the source game's noise instrument as remembered, and the disassembly is not here to compare against, so the whole kit is replaced.
  - The name-entry test's default name "RED" and its length 7, now "ADA" and 8.
- **Already replaced** (NARR-15, AUD-14): the opening text and the wave table.
- **Kept, with the reason recorded:**
  - The duty and noise-divisor tables, which are hardware facts.
  - `NOTE_TABLE`, which is computed and tested against the formula.
  - The song command set, which is an interface.
  - The letter grid, the grid timings, and the synthetic tilemap, voxel and canvas fixtures.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B8, cleared in `reviews/phys30-ver22-pr565-review.md` V10 (#565, ee0fb236), with the Done when line added; record `reviews/done-sweep/VER-22.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### VER-24 Determinism step: a seeded wave-order run

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-01 | done |

**Goal.** The determinism step catches by construction what it now catches only by chance:
systems in one wave that share state the schedule cannot see (atomics, interior mutability,
globals), whose result depends on the order their threads run in. Add a run whose pool uses
`JobMode::Shuffle` with a fixed seed, so a wave's jobs start in an order that differs from the
serial one and is the same on every machine, and compare it with the serial run like the N-thread
run. Off the P3b → P4 gate. Filed by the VER-01 fix review (`reviews/ver01-pr533-review.md`,
ruling 1).

**Done when.** The step runs the shuffled run; a mutation whose result depends on which of a
wave's two systems starts first fails it on every run; `cargo run -p xtask -- ci`.

**Built.** `euc_ecs/tests/headless.rs` gains a `Pool` (serial, N threads, or shuffled with a seed) and `Headless::with_pool`. The `determinism` test, after the N-thread comparison, runs `check_determinism` again with a source whose second run uses `JobSystem::with_mode(0, JobMode::Shuffle { seed: 0x5EED_0024 })` on the parallel executor, asserts it holds, that `integrate` and `census` ran as shuffled jobs every tick, and prints `shuffled run: seed …, waves …`. `xtask determinism`'s judge requires both summaries (`did not run both comparisons` otherwise), fails on a divergence in either, and shows both schedules; `a_run_without_the_shuffled_comparison_fails_the_step` tests it. The mutation is `world_with(seed, true)`: `order_first` (declares a read of `Vel`) and `order_second` (writes an `OrderSeen` component) share a wave and a process-wide atomic the schedule cannot see, so `order_second`'s result depends on which starts first. `a_wave_order_dependence_fails_the_shuffled_run` (not ignored) runs it three times through the shuffled comparison and each fails, naming `OrderSeen`, with the two systems in one wave; two serial runs of the same world agree.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row VER-24; record `reviews/done-sweep/VER-24.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### VER-23 Display-machine runs for carried checks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | todo |

**Goal.** A person on a machine with a display (and the studio where a check names it) runs each
check carried here, records the game, the studio commit and the OS against it, and files a WP for
any failure. Off the P3b → P4 gate unless a person puts it on. Filed by the KERN-07 done ruling
(`reviews/done-sweep/batch5-ruling-a.md` A3); a WP marked done with a display check its acceptance
does not rest on carries the check here, word for word, prefixed with its origin WP id.

**Done when.** Every Person check below is recorded with its game, studio commit and OS, and each
failure has a WP.

Still open:
- Person check: KERN-07: the manual check from Done when, on a machine with a display. In the studio (its own repository), Play a game in Standalone. Pause stops its fixed ticks while the window keeps drawing and responding, Step advances exactly one step, Resume carries on, and Stop closes the window. Record the game, the studio commit and the OS here.
- Person check: DIAG-06: the manual check from Done when, in a windowed game that has a UI tree, on a machine with a display. With `diag.overlay` at `off`, the overlay key (`diag.overlay_key`, F3 by default) cycles frame, memory, jobs, net and off. Each page draws its rows and sparklines over the game, and the frame page's fps and frame time change as the game runs. `diag.overlay` set to `frame` shows the frame page at start, and another key set in `diag.overlay_key` takes over. Record the game and the OS here.
- Person check: MAT-10: confirm the share formula (TERRAIN_CONTRAST_POWER 8, TERRAIN_HEIGHT_POWER 16) by eye on real content, in a game whose terrain has painted layers with layer maps and contrast.
- Person check: ENV-03: the sky across a day in a game, by eye.
- Person check: TERR-04: look at the blend between levels in motion; popping is a matter of the eye, not of a test.
- Person check: TERR-07: look at a cooked road in a viewport now that TERR-04 draws terrain; no test judges how the paint edge, the shoulder or a junction pad look.
- Person check: MCP-18: look at the game window that a game made by games_create opens, on a display; the shot in ci-logs/done-sweep/extra-b10.log:117 to :121 is the headless path only.
- Person check: VFX-11: Ollie confirms the look (rules 2 and 3): occluding smoke's opacity is exactly the gameplay volume's, and particles only paint colour inside it.
- Person check: GEOM-05: GEOM-05: run the_bake_is_the_same_bytes_in_any_frame_order (euc_geometry_build tests/impostor.rs) on an ARM machine and on Windows; the pinned hash must hold there. By reading, the bake uses f64 basic operations and IEEE sqrt only, with no libm.
- Person check: WPART-08: WPART-08: the defaults of the three world.hlod_* settings, against real content, now that WPART-09 can draw a proxy.
- Person check: VFX-12, VFX-20: run cargo test -p euc_vfx (`tests/collision.rs` among them) on real GPU hardware and look at the three example effects in a game, in wind, while moving fast and under a roof the camera does not see (rain and dust die on it, snow rests). (batch43-ruling-b.md P1)
- Person check: WPART-14: the overlay in a viewport once something draws DebugDraw in the game window, and whether the pop-in rule matches what a person sees on the P4 world.
- Person check: MATH-12: run culling_results_are_pinned (euc_math src/query.rs) on an ARM machine and on Windows; GOLDEN_CULL must hold there.
- Person check: PROC-08, PROC-11: run scatter_output_is_pinned (euc_procgen tests/scatter.rs) and the_reference_world_matches_its_golden (euc_procgen_bake tests/reference.rs) on an ARM machine and on Windows; the pinned hash and `engine/content/world/reference/pg_valley_1km.golden.ron` must hold there. (batch41-ruling-a.md P1)
- Person check: ISO-03: run cargo test -p euc_iso on Windows and on an ARM Mac; its hash goldens use palettes from Ramp::generate (shade.rs:100 to :135, platform powf, cbrt, atan2, sin and cos). A golden that differs there needs a WP that builds ramps through euc_math::det or pins the ramp bytes.
- Person check: MAT-06: in a game's own repository, run `PrewarmGate` over a headless recording of its level with the PSO payload its package carries; record zero fallback draws and zero compiles after warm-up, with the game and its commit. The engine's acceptance does not rest on it.
- Person check: WPART-07: watch a shift on a real GPU in the P4 game once the plugin exists (the lavapipe test compares still pictures, not motion).
- Person check: REND-10: a look at a streaming world across an origin shift with TAA, shadows and GI on.
- Person check: WPART-20: once GEOM-05 bakes impostors, cook a world whose objects name them and look at a level 2 proxy in WPART-09's runtime; nothing draws an impostor yet.
- Person check: POST-03: run the TAAU and native thin-feature lock bounds on a real GPU; the bounds in `euc_post/tests/gpu.rs` are lavapipe measurements (POST-03 and POST-14).
- Person check: TERR-09: look at ground-cover tufts in a lit scene with wind on real hardware (sway, the fade between 60 and 100% of the cull distance, no popping); no golden judges it.
- Person check: TERR-19/TERR-09: run `the_determinism_gate_scatters_to_a_fixed_set_on_this_adapter` (`euc_terrain_render` tests/ground_cover.rs) on two GPU vendors and two wgpu backends; the GPU set must equal the checksum `(34_471_878_904_926_925, 158_098)`.
- Person check: UI-10: look at `text-rendering: geometricPrecision` text under `transform: scale(5)` and its soft shadow, against hinted text at 24 px; note any edge wobble near stem junctions.
- Person check: VOX-07: run `the_same_edits_give_the_same_lods_and_atlas` (`euc_voxel` tests/chunk_lods.rs) on an ARM machine and on Windows; `GOLDEN_MESHES` and `GOLDEN_ATLAS` must hold.
- Person check: ENV-02: run `the_same_water_gives_the_same_bits` (`euc_env_water` tests/water.rs) on an ARM machine and on Windows; the bits must equal x86-64 Linux's.
- Person check: ENV-05: the look of fog and dust in a game across the weather's range.
- Person check: ENV-06: the look of clouds across a day, and the cover and rain mapping, in a game.
- Person check: GEOM-05/GEOM-16: look at a real tree's and a real building's impostor in a viewport against the mesh at the switch distance, and at a baked atlas's three planes at each level.
- Person check: LGT-07: run `the_bake_bytes_are_pinned` (`euc_lighting_bake`) on another platform (Windows or macOS, another CPU); the bake's bytes must equal x86-64 Linux's, and if they differ the golden tolerances are re-checked against that run.
- Person check: MEM-06: `cargo test -p euc_memory` on a Windows machine; the cell arena runs on `VirtualAlloc` there, which has only been type-checked (MEM-03's open check).
- Person check: PLAT-24: open a game's web build in Chrome, Firefox and Safari; it draws, takes the keyboard and mouse, plays sound after the first click, and a save survives a reload.
- Person check: POST-06: run FSR on a real GPU at 1080p to 4K and compare it with TAAU at 67% and 50%; approve or restate the CPU-reference bound (1% plus a half-float step; the sharpened case used 87% of it on lavapipe) and the FLIP comparison.
- Person check: PROC-09: after PROC-12's preview exists, look at highways on a reference terrain in it and tune `grade_weight`, `step_m` and `min_radius_m`.
- Person check: ENV-17: the spec's Temporal row on real hardware (no visible ghost trails under a 300 km/h camera, at most 2% of pixels flagged), and a bright sun shaft in a dark room: is its edge visibly coarser than ENV-05's?
- Person check: LGT-20/LGT-23: run `the_lightmap_bytes_are_pinned` and `the_bake_bytes_are_pinned` (`euc_lighting_bake`) on an ARM machine and on Windows; the pinned bytes must hold there
- Person check: ANIM-16: in a windowed client at 120 Hz or more on a 60 Hz tick, watch a walking character and a respawn; limbs move every frame and a respawn does not smear
- Person check: PKG-23: on a Windows runner with `clang-cl` on `PATH` (Visual Studio's "C++ Clang tools for Windows", or LLVM) and Ninja on `PATH` (Visual Studio's CMake component), run `cargo test -p euc_build --test remap` and `cargo test -p euc_build --test c_build_script` natively (the C fixture built with the plan's flags names no build folder), then build the game client with `cargo run -p xtask -- build --profile client-ship` and pack it: the pack check must pass on that MSVC host, with libopus and SDL3 built by `clang-cl` under the Ninja generator, and their objects naming no build folder. Record the Visual Studio, `clang-cl` and Ninja versions.
- Person check: BUILD-30, IO-16, APIPE-37, MCP-34 (carried from PLAT-24): following the starter README's "Play it in a browser" section once it is published (MCP-34), build the `2d_top_down` starter with `xtask web --content <its cooked content.mpak> --serve`, open it in desktop Chrome on a machine with a real GPU, and confirm the loading line shows, then the game draws with its content and walks on the arrow keys; record the Chrome version and the OS.
- Person check: RHI-33: in the same run, confirm the page drew through the async device path on WebGL2 (`PAGE_BACKEND`), and that an error before the first frame (serve the page without its `content.mpak`) reaches the console and the loading line.
- Person check: RHI-34: in desktop Chrome on a machine with a real GPU, the fixture page logs `euc: gpu backend webgpu`, its marker turns green on the key, and after its device loss it logs `euc: gpu device recovered` and draws again; with `--disable-features=WebGPU` it logs `gl` and does the same; record the Chrome version and the OS (reviews/p4w-rhi34-smoke-ruling.md).
  - Windows, WebGPU half (Ollie, 2026-12-01, `ci-logs/p4w/ver40-windows-ollie-7ff32c04.log`): at `7ff32c04`, desktop Chrome on a Surface Pro (Intel Iris Xe, `intel gen-12lp`) logged `webgpu`, recovered from the drill with `validation errors 0`, and turned the marker green on the key. Chrome's version was not recorded. Still open: the WebGL2 half on the real GPU. That run drew on SwiftShader; the launcher puts it on D3D11 there (`13cce910`, not yet run on hardware). The Windows canvas was not the golden's size (about 936 wide), so the golden is compared only as the #907 review's R1 rules (VER-43).
- Person check: VER-40: run `xtask web --smoke` on macOS and on Windows with desktop Chrome; both runs' frame checks must pass with the default switches; record the adapter lines (reviews/p4w-pr892-review.md N5).
- Person check: VER-40 (after #910): the smoke now pins its page to 960x340 through CDP, so its runs no longer show how the page sizes itself in a real window. In the same macOS and Windows runs, build and serve the fixture (`cargo run -p xtask -- web --manifest-path xtask/fixtures/web_2d/Cargo.toml --out <dir> --serve`), open it in desktop Chrome at your own window size, resize the window and go full screen, and confirm the canvas fills the window without stretching or a blurry frame.
  - Windows (Ollie, 2026-12-01, `ci-logs/p4w/ver40-windows-ollie-7ff32c04.log`): at `7ff32c04` the frame checks passed on WebGPU (`intel gen-12lp`) and on WebGL2 (SwiftShader, the default then), with no golden yet. Since `13cce910` the default WebGL2 run draws on D3D11, which has not run on hardware; one Windows re-run at the merged head closes that and RHI-34's WebGL2 half together. The Windows canvas was not the golden's size (about 936 wide), so the golden is compared only as the #907 review's R1 rules (VER-43). macOS is still to run.
- Person check: AUD-19: in desktop Chrome on real hardware, sound starts after the first click or key press and not before, with no autoplay warning in the console; on a phone, a touch's end starts it, on Android Chrome and on iOS Safari. If iOS Safari stays silent, file a WP that opens the output inside the event that carries the gesture (reviews/done-sweep/retro-AUD-19.md S1).
- Person check: AUD-20: in desktop Chrome, Edge, Firefox and Safari, and on Android Chrome and iOS Safari, run `euc_audio_codec`'s `webcodecs_decodes_the_cooked_packets_as_libopus_does` (`wasm-bindgen-test-runner` with `WASM_BINDGEN_USE_BROWSER=1`, a visible browser); it must match libopus with the exact frame count and at least 120 dB for the whole fixture and each seek, and a browser without WebCodecs must refuse Opus with `NO_WEBCODECS` and play the rest. Record each browser's dB. Node has no WebCodecs, so the gate has no browser-decode guard; if a headless browser with WebCodecs can run it, file a WP that adds it to the gate (reviews/p4w-pr953-review.md N4, N5). Since AUD-22, a seek's reset builds the new decoder before it closes the old one; the seeks run here also cover that reset in each browser (sweep-all-a2-ruling rows 1, 2).
- Person check: GEOM-22: look at a real tree's and a real building's impostor shadow on the ground in a viewport against its mesh's.
- Person check: GEOM-22, GEOM-23, GEOM-24, GEOM-27: run `euc_geometry` `tests/impostor.rs` and `euc_terrain_render` `far_trees_cast_their_impostors_shadow` on real GPU hardware; GEOM-23's byte-for-byte GPU and CPU comparisons must hold.
- Person check: LGT-08, LGT-29, LGT-30, LGT-49: run `euc_lighting_bake` `the_field_bytes_are_pinned` and `the_card_bytes_are_pinned` on an ARM machine and on Windows; the pinned bytes must hold there (since LGT-49, `MSDF` version 2's zstd frames; batch55-ruling) (if the field's differ, see reviews/done-sweep/retro-b30-prs.md LGT-08 N1).
- Person check: DIAG-05: connect the Tracy 0.11 GUI to a client that installs `TracyProfiler` (built with `--features euc_diagnostics/tracy`) and `Device::use_profiler_clock`, and confirm the GPU zones sit on the CPU timeline under their frames.
- Person check: GEOM-25: on real GPU hardware with TAA on, watch the impostor cross-fade for screen-door shimmer under TAA jitter, check whether the 8 m fade suits real content, and run `euc_geometry` `tests/impostor.rs` there.
- Person check: ENV-16: on a real scene and GPU with `r.env.cloud_temporal` on, the spec's Temporal row: no visible ghost trails under a 300 km/h camera and a 500 km/h flight, and at most 2% of cloud pixels re-marched by rejection (the tests hold this on lavapipe at 16 × 16).
- Person check: GEOM-26: on real GPU hardware with TAA and shadow filtering on, watch a caster inside the impostor band: its screen-door shadow should blur to a partial shadow with no crawling; and run `euc_geometry` `tests/impostor.rs` and `tests/visbuffer.rs` there.
- Person check: LGT-31: run `euc_lighting_bake` `tests/relit_captures.rs` on real GPU hardware; the bounds measured on lavapipe (the slot within a half step of the CPU twin; on a key within 0.13% of a direct bake; between keys a capture mean under 0.18 and image FLIP under 0.09) must hold there.
- Person check: POST-05: run a real scene on a real GPU with DRS on at 60 and 120 fps targets; look for popping as the scale steps and for the restarts of render-size histories (lighting's denoiser, culling's HZB).
- Person check: WPART-27 (carried from WPART-09): look at HLOD proxies fading in a viewport now that `euc_world_render` draws them; and run `euc_world_render` `tests/hlod.rs` on real GPU hardware (its goldens compare on software drivers only, so record whether its other assertions hold).
- Person check: LGT-19: run `euc_lighting` `tests/impostor_shadows.rs` on real GPU hardware; then look at a far tree's impostor shadow in the sun's cascades and under a spot light against its mesh's, on real content, with TAA and shadow filtering.
- Person check: MEM-13: in the same Windows run as MEM-06's, `auto_picks_by_role_and_memory` (`euc_memory`) must pass; `physical_memory_bytes` reads `GlobalMemoryStatusEx` there, which has only been type-checked.
- Person check: UI-18: in a running game, look at a 24 px title as its glyph fields land (hinted bitmaps, then about a frame later fields) and accept the swap.
- Person check: VOX-09: run `euc_voxel` `tests/texels.rs` on Windows and macOS; the three golden hashes (`GOLDEN_TEXELS`, `GOLDEN_MESHES`, `GOLDEN_ATLAS`), taken on x86-64 Linux, must match there.
- Person check: WPART-31: on real GPU hardware with sun shadows, TAA and shadow filtering on, watch a far city cell being released into its proxy in a viewport (the screen door is in shadow texels); and run `euc_world_render` `tests/hlod_shadows.rs` there (no golden is added).
- Person check: MEM-18: in desktop Chrome, the memory page of the overlay shows `euc.mem.linear_bytes` and the `web` profile's budgets; and in the same Windows run as MEM-13's, the `euc_memory` and `euc_diagnostics` tests pass.
- Person check: PKG-24: upload a release folder from `xtask web --package` to a static host (GitHub Pages or itch.io) and play it in desktop Chrome; on a host that reads `_headers` (Netlify or Cloudflare Pages), the hashed files come back with `immutable`.
- Person check: PLAT-26: in desktop Chrome, a game that asks for mouse look locks the pointer on the first click, Esc lets it go and the next click takes it back; a fullscreen button enters fullscreen and Esc leaves it for good; F5, Tab and the arrows do nothing to the page while the canvas has focus; switching tabs silences the game and coming back does not jump it forward; zooming the page (Ctrl and +) keeps the canvas sharp.
- Person check: CHAR-21: run `euc_char_render` `tests/map_shadows.rs` on real GPU hardware, and look at a lit character's sun shadow in a viewport (bias and acne at character scale, the holes of its hair cards; no golden is added).
- Person check: ENV-15: on real GPU hardware, run `euc_env_render` `tests/fog.rs` (its material-volume tests ran on lavapipe only), and look at a fog volume whose medium is a Volume-domain material in a viewport; no golden is added.
- Person check: ENV-22: on a real GPU, look at an overcast and a broken sky lighting a scene and in a mirror floor (the sky capture and the cube with clouds), and run `euc_env_render` `tests/clouds.rs` there; no golden is added.
- Person check: LGT-36: on real GPU hardware, run `euc_lighting_bake` `tests/time_keys.rs` (end keys bit for bit, the midpoint against the CPU twin), and watch baked light follow a moving sun between two time keys in a viewport; no golden is added.
- Person check: REND-34: on real GPU hardware, run `euc_renderer` `tests/static_instances.rs` and `tests/scene_accessors.rs` (compact static instances decoded in vertex shaders; lavapipe only so far), on a device with wgpu's default eight storage buffers a group if one is at hand.
- Person check: TERR-21, TERR-22: on real hardware, look at lit, shadowed ground cover in wind in a viewport, tufts and mesh types (flowers, pebbles, stones) (`standard.foliage` and a Foliage material of your own), and run `euc_terrain_render` `tests/ground_cover.rs` there; no golden is added. (batch41-ruling-a.md P1)
- Person check: POP-12: on an ARM machine and on Windows, run `cargo test -p euc_population --test view_cone_strict` and confirm the pinned sweep hash `0x39d5_3a7f_3e78_9bb4` is the same as on x86_64 Linux.
- Person check: BUILD-10: on Windows and on macOS, run `xtask cache snapshot` and then `cache restore` into a fresh checkout (on Windows with `--workspace` from another checkout's built xtask, as CONTRIBUTING's 'Warm builds' says), and confirm third-party crates are not compiled again; on a machine with sccache installed, run `eval "$(cargo run -q -p xtask -- cache env)"`, build two checkouts, and confirm `sccache --show-stats` reports cache hits.
- Person check: REND-38: on real GPU hardware, run `euc_renderer` `tests/bench_model_parts.rs` (`shared_parts_upload_one_transform_a_prop`, then the ignored `bench_model_parts_*` in release) and `euc_client` `tests/scene_spawn.rs`, and watch a multi-material model move and cull as one in a viewport; no golden is added.
- Person check: PKG-19: on a packaged playtest build with a real GPU and window (at least one of Windows, or Linux on X11 or Wayland): a first launch with the PSO cache cleared shows the warm-up bar filling and reaching full; a second launch shows the boot walk's bar over the first frames, then gone; a resize or minimise during the first launch's walk does not fail the launch. (batch-m1-ruling.md P4)
- Person check: BEH-21: on an ARM machine or on Windows, run `cargo test --release -p euc_gameplay_weapons --test arena -- --ignored bot_soak_ten_minutes --exact --nocapture` and confirm it passes with `most shooters 2`; the equality is by design, and another floating-point host could move it. (batch-m6-ruling.md P1)
- Person check: ONLN-25: on Windows with developer mode on, run `cargo test -p euc_online --lib join::`; the log must show that the symlink was made (the assertion path of `a_symlink_swapped_in_after_the_check_is_refused_on_windows` ran) and that the test passed. (batch-m2-ruling.md)
- Person check: ENV-21: run `euc_env_render` `tests/clouds.rs` (`the_cooked_noise_is_the_bake`, `cooked_noise_gives_the_twins_clouds`) on real GPU hardware; the bake-against-set texel counts (25 of 4,194,304 shape samples, 1 of 32,768 detail) are lavapipe's, and another driver may round other texels while the cooked set is the same everywhere.
- Person check: CHAR-18: in a windowed client on a high-refresh display with the 60 Hz tick, watch an animated character walk and respawn: the pose moves every frame between ticks, and the respawn draws with no smear or motion blur (the tests check rows, vertices and pixels, not the look). (batch37-ruling.md P1)
- Person check: ENV-13: on real GPU hardware, run `euc_env_render` `tests/gpu.rs` `the_gpu_wind_matches_the_cpu_volume` (lavapipe only so far). (batch37-ruling.md P1)
- Person check: ENV-18: on real GPU hardware, run `euc_env_render` `tests/fog.rs` (`smoke_in_the_target_is_lit_like_fog`, `fog_smoke_off_is_unchanged`) and `euc_vfx` `tests/fog_media.rs`, and look at a smoke plume in a sunlit fog in a viewport (it catches shafts and shadows the fog behind it); no golden is added. (batch37-ruling.md P1)
- Person check: ENV-23: on real GPU hardware with `r.env.cloud_mode = flat`, run `euc_env_render` `tests/clouds.rs`, and look at the flat layer beside the volumetric clouds over a day (the same sky, no visible refresh crawl at 1/64 a frame; clouds are not drawn in front of distant terrain, by design). (batch37-ruling.md P1)
- Person check: ENV-25: on real GPU hardware, run `euc_env_render` `tests/clouds.rs` (`cloud_goldens` checks its numbers there; the images are compared on the software driver only) and look at the `cloud_density` debug view over a two-layer sky. (batch37-ruling.md P1)
- Person check: ENV-27, ENV-28: on real GPU hardware, run `euc_env_render` `tests/gpu.rs` (`a_gradient_sky_matches_the_cpu_model`, `camera_fog_and_distance_haze_match_the_cpu_model`, `distance_haze_over_the_sky_spares_the_zenith`), and look at a gradient sky with distance haze in a viewport: the zenith keeps its colour and the horizon is hazed. (batch37-ruling.md P1)
- Person check: GAME-48: on an ARM machine and on Windows, run `cargo test -p euc_gameplay --test movement_strict` and confirm the pinned trace hash `0x66a6_6993_4b5a_0fb2` is the same as on x86_64 Linux. (batch37-ruling.md P1)
- Person check: RHI-10a: on a discrete GPU with dedicated compute and transfer queue families, run `cargo test -p euc_rhi_vulkan` with the Khronos layer installed; record the `queue_plan()` (three distinct slots expected), that every test passes with no validation error, and the GPU, driver and OS.
- Person check: RHI-12c: on a discrete GPU, run `cargo test -p euc_rhi_vulkan` with the Khronos layer installed and record that the timestamp, timed-pass and breadcrumb tests pass; time a frame of several passes with `DeviceDesc::breadcrumbs` on and off and record the difference (the setting says about 0.02 ms); time passes on the graphics and async compute queues in one frame and compare where they sit on the CPU clock; then force a real device loss (an endless shader, or a driver reset) and check that `lost_report` names the pass that caused it.
- Person check: RHI-12f: on Windows and on Linux (X11 and Wayland) with a real GPU and the Khronos layer installed, run `cargo test -p euc_rhi_vulkan`, then, once RHI-12g lets a game run on this backend, play one in a window: each `rhi.present_mode`, dragging the window's edge, minimising and bringing it back, alt-tab in and out of full screen, and moving it to a second monitor of another refresh rate. It never freezes, tears only in the mode that may, and logs no validation error. Record the driver, whether it has `VK_KHR_present_wait` and `VK_EXT_swapchain_maintenance1`, and input to photon in `low_latency` against `wgpu`'s. On an HDR display, ask for `Rgba16Float` and check that white is as bright as the desktop's. On Windows, drag and close the window while another thread submits and polls. Outdate and lose a surface, and see the old swapchain go and the window come back: whether a refused present signals its fence is not stated anywhere. Make the window wider than the largest texture (`reviews/rhi12f-safety-ruling.md`, N7).
- Person check: SET-14: on a WebGPU browser with `timestamp-query` and a hardware GPU, the first launch logs "the GPU on this page recommends …" and the first-launch card shows that preset; record the browser, GPU and OS.
- Person check: PLAT-22: on a desktop with a display, run a windowed game (not offscreen) with `plat.crash_handler` not `off`; break in a debugger for longer than `plat.hang_timeout_s` (default 10 s), continue, and find `hang.json` in the logs folder's `crashes/<session>/`, naming the main thread's zone (`client.end_frame` or a kernel phase); a second break writes `hang-2.json`, and no break writes a `report*.json`. Record the machine and the result in PLAT-22.
- Person check: MATH-14: run `cargo test -p euc_math --lib from_axis_angle_strict_bits_are_pinned` on an ARM machine and on Windows; the strict-mode hash `0xffb5930e87dc681f` (taken on x86-64 Linux, NaN canonicalised) must hold there.
- Person check: LGT-34: on real GPU hardware, run `euc_lighting` `tests/runtime_captures.rs` (`gpu_bc6h_matches_the_cpu_encoder`, `gpu_two_region_blocks_are_the_cooks`, `painted_capture_on_the_gpu_keeps_both_hues`, `bc6h_slot_is_the_cpu_encoding_of_the_halves` with `r.gi.capture_bc6h_two_region` on and off); at least 90% of blocks bit for bit, every block's error within 1.05 × the CPU block's + 48, the total within 1% + 48. (batch39-ruling-a.md P1)
- Person check: LGT-37: on real GPU hardware, run `euc_lighting` `tests/probe_pages.rs`, `tests/forward.rs` and `euc_world_render` `tests/baked_lighting.rs`, and walk a streamed world with baked cells in a viewport across cell borders of different spacings while the sun moves between keys: no visible step at a border, no pop as a key pair arrives, translucent surfaces lit by the pages; no golden is added. (batch39-ruling-a.md P1)
- Person check: MAT-17: on real GPU hardware, run `cargo test -p euc_post --test materials`, and look at a post material (an outline or a tint) blended by a post volume's weight in a viewport. (batch39-ruling-a.md P1)
- Person check: PROC-06, PROC-11: on a display, look at the eroded terrain of `pg_valley_1km` in a terrain preview (the studio's terrain view, or `terrain_capture_debug_view` captures once TERR-24 is done) and judge the thermal and hydraulic erosion; a change to the erosion nodes' defaults goes to a WP and re-blesses `pg_valley_1km.golden.ron` with a person's approval. (batch41-ruling-a.md P1)
- Person check: REND-31: on real GPU hardware, run `euc_world_render` `tests/statics.rs` (streamed static meshes as compact instances 100 km out); it ran on lavapipe only.
- Person check: REND-33: on real GPU hardware, run `euc_renderer` `tests/precision.rs` and compare the checker's FLIP curve with the lavapipe figures in REND-33's Built paragraph (0.0046 at the camera, 0.061 at 2 km).
- Person check: REND-35: on real GPU hardware, run `euc_client` `tests/look.rs` (`baked_vertex_occlusion_darkens_contact_edges_and_colours_tint`) and `euc_renderer`'s mesh and bake tests; they ran on lavapipe only.
- Person check: REND-36: on real GPU hardware, run `euc_renderer` `tests/canvas.rs` `truetype_text_draws_with_an_outline` and look at the text against `tests/goldens/canvas_ttf_text.png`.
- Person check: POST-18: on a real GPU, run a real scene with DRS on and the scale stepping (r.post.drs_min_scale 0.5); look at the right and bottom edges of the image for texels from past the drawn rectangle, and at fog, clouds, SSR and SSGI across a step. Measured only at 64 px on lavapipe (`reviews/done-sweep/batch42-ruling-a.md` R2).
- Person check: TERR-25: on a display, erode authored ground with `terrain_stroke` op `erode` and with `terrain_erode` (thermal and hydraulic), in the studio's terrain view or through `terrain_capture_debug_view` captures; judge the rim a region leaves where its edge cuts a steep slope at full strength and a stroke's single pass; a change goes to a WP. (batch43-ruling-b.md P1)
- Person check: TERR-25/TERR-36: on an ARM machine and on Windows, `cargo test -p euc_terrain_cook --test erosion erosion_bits_are_pinned` passes, so an erosion gives there the bits pinned on x86-64 Linux; a failure is a platform difference in the erosion and goes to a WP, not a re-pin. (batch43-ruling-b.md P1, F1)
- Person check: TERR-24: on a machine with a real GPU, call `terrain_capture_debug_view` (`lod` and `weights`) through the engine's MCP server and open the PNGs; they must show the views the render feature draws. (batch41-ruling-a.md P1)
- Person check: MAT-18: run `cargo test -p euc_ui --features materials --test ui_materials` on real GPU hardware; the tests compare bytes with the CPU twin, and no golden image was added (`reviews/done-sweep/batch44-ruling-a.md` MAT-18).
- Person check: POST-23, POST-24: look at thin features on hardware at 4K, since lavapipe's numbers stand in for the goldens (`reviews/done-sweep/batch44-ruling-a.md` POST-23).
- Person check: LGT-09: on a machine with a real GPU, run `cargo test -p euc_lighting --test surface_cache medium_and_high_goldens` and confirm both goldens hold at FLIP 0.01.
- Person check: LGT-27: on a real GPU, a cell with a reflection capture whose box margin cuts off content the cell held (a room against a wall of a larger hall): compare the capture before and after the scene-per-capture bake.
- Person check: PLAT-25: in desktop Chrome and Firefox, a standard pad (Xbox or DualSense) in a game's web build appears after its first button press, moves and presses as on desktop (sticks up is up, triggers 0 to 1), rumbles in Chrome, and unplugging it while a button is held releases the button before the pad is removed. (opencode-ruling.md P1)
- Person check: PLAT-27: in desktop Chrome, Firefox and Safari, a game's web build saves, reloads straight after (F5) and keeps the save; a build from before PLAT-27 that left saves in local storage keeps them after the update (DevTools shows them in IndexedDB `euc`/`files` and gone from local storage); with site data blocked, the console warns and saves fall back to local storage. (opencode-ruling.md P1)
- Person check: PLAT-20, PLAT-11: on a macOS machine, `cargo check -p euc_platform --all-targets` and `cargo test -p euc_platform --test crash` (the three stack-overflow tests among them); a guarded thread's overflow writes a report. Also `cargo check -p euc_platform --features gamepads-gilrs --target aarch64-apple-darwin` (PLAT-11, batch49-ruling-b.md B4). Record the macOS version and CPU. (batch47-ruling-a.md A1; the cross-check from Linux cannot build mimalloc, extra-b47.log)
- Person check: VFX-27: run `tests/lit.rs` and the `euc_vfx` and `euc_materials` suites on real GPU hardware. (batch47-ruling-b.md B10)
- Person check: MCP-20: on Windows, whether the harness finds `eucalyptus-mcp` from `.mcp.json`, where the binary is `eucalyptus-mcp.exe`. (batch47-ruling-b.md B3)
- Person check: VOX-06: run `the_same_field_gives_the_same_bytes` (`euc_voxel_bake` and `euc_voxel` baked tests) on an ARM machine and on Windows; the golden taken on x86-64 Linux must hold there. (batch48-ruling-a.md A9)
- Person check: PLAT-10, PLAT-11: in one sitting, on Windows and on Linux, a DualSense or Switch Pro: gyro turns the view, buttons and rumble work, unplug and replug keep the device id, and unplugging while a button is held sends the release; and Steam Deck built-in controls report motion and `handheld` (record whether Steam Input was off or the game ran outside Steam); and the five `input.gyro.*` rows PLAT-11 made live change the view as their help says (batch49-ruling-b.md B4).
- Person check: MATH-15: run `cargo test -p euc_math --lib euler_strict_bits_are_pinned` on ARM and on Windows, and see `0xbb409551cd9ecf35` and `0x907546743e75e286`. (batch47-ruling-b.md B2)
- Person check: REND-45: on a display with a real GPU, the `vt_residency` debug view (code 16) over a virtual-textured scene: the Okabe–Ito classes read apart on screen and match `VT_RESIDENCY_LEGEND`. (batch50-ruling.md B2)
- Person check: PLAT-34: in desktop Chrome, a game's web build with a slow IndexedDB open, a blocked open (another tab holding an older version) and an upgraded open (a newer version opened elsewhere): each starts the game on local storage with the one warning, and the next start with IndexedDB answering moves the entries in. (reviews/p4w-pr1020-review.md C3) (batch-p4w-1020-ruling row 2)
- Person check: POST-02: a Harding-type analyser run on a calibrated display: the post accessibility packet's clips 1 to 8 (`docs/game-engine/modules/rendering/reviews/post-accessibility.md`) on the GPU path at 60 fps and at 144 fps or more, flash limiter on and off, with the result written in the packet's reviewer's record. Ollie accepted the limits as written on 2026-12-08 (cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd) and did not rule on whether this run is needed.
- Person check: SCRIPT-31: on Windows, `cargo test -p euc_script --test plugin_reload` passes: the pinned plugin's unload and swap are refused naming its holders, and it unloads once the pin drops. The refusal rests on `DynLib::image_range`'s Windows span (`GetModuleHandleExW`, `K32GetModuleInformation`), which no gate runs. A failure there is a soundness bug in hot reload: file it against SCRIPT-31's code. (batch55-ruling.md SCRIPT-31)
- Person check: APIPE-50b, APIPE-50c: on a device with `texture-compression-etc2` (a phone browser's adapter, an Apple GPU or a Vulkan driver with ETC2), run `euc_renderer`'s `etc2_every_mode_matches_the_gpu`, `eac_matches_the_gpu` and `etc2_formats_upload_as_they_are_where_the_device_has_etc2`, `euc_renderer_vt`'s `gpu_block_pages_match_the_twin` and `gpu_without_etc2_transcodes_to_the_same_image`, and `euc_geometry`'s `compressed_impostors_draw_on_a_device_with_or_without_their_family`. Confirm the first two compare rather than skip, and that the default device holds the ETC2 formats as they are (`transcodes()` false, the log's `native true`) while the device with ETC2 withheld decodes and samples the same. On lavapipe only the CPU and transcode paths have run. (sweep-all-a2-ruling rows 8, 9)
- Person check: APIPE-50b: on a phone browser, load a 3D game's release with both packages; confirm the log names the ETC2 package, record the adapter's compression flags, and measure the load time and memory against the same page with only the BC package, including the single-thread wasm32 CPU decode the container could not measure. Since APIPE-50c, impostor atlases and virtual-texture pages are ETC2 and EAC (HDR pages RGB9E5) in that package, so the figure is the variant's final one; record whether the test game uses either. (`reviews/apipe50-encoder-ruling.md` C10; sweep-all-a2-ruling row 8)
- Person check: PLAT-35: on Windows, a crash report and a hang report written by a game started from cmd and again from Git Bash (where `HOME` is `/c/Users/<name>` and `USERPROFILE` is `C:\Users\<name>`) write the home folder as `~` in both spellings; `home_dirs()` lists both forms. The rule itself is pure and tested on every host (`windows_reads_both_home_variables_in_both_forms`); this checks the environment Windows gives a process. (sweep-all-b-ruling.md row 6)
- Person check: PLAT-37, PLAT-38, INPUT-19, UI-23: on an Android phone in Chrome and an iPhone in Safari, open the touch page (VER-60: `cargo run -p xtask -- web --manifest-path engine/xtask/fixtures/web_touch/Cargo.toml --out target/web-touch --serve 8080`; Android `adb reverse tcp:8080 tcp:8080` then `http://localhost:8080`; iPhone over the LAN with `--listen 0.0.0.0` added, or a static host; a LAN address is not a secure context, so an iPhone over `--listen` runs the page on WebGL2 only, and a WebGPU run on a phone needs Android with `adb reverse` (localhost) or an HTTPS host). Landscape: a tap on the canvas moves the cursor to the finger and clicks once, and the panel says `pointer: touch`; the page never scrolls, zooms, pulls to refresh or shows a long-press menu (PLAT-37, UI-23's page rules). The first touch shows the controls (Automatic); the stick's knob follows the left thumb, its speed grows with the push and its facing stays on release, and a thumb that leaves the stick's region keeps it; a right thumb on a button acts while the stick is held; a held button's time grows; a drag on the aiming button draws the reach, line and dot (INPUT-19, UI-23). With `input.touch_controls` Off the finger is only the pointer. Loaded upright, no prompt shows until the first touch; then "Turn your phone sideways" covers the controls (UI-25); turned, it goes; save a screenshot each way and say whether the default `thumb_layout` fits a thumb (UI-23). With sound playing, go to the home screen for 10 s and back: the sound stopped and resumes, and the game time did not jump (PLAT-38). (sweep2-b-ruling rows 2, 3, 4, 6)
- Person check: PLAT-39: on the touch page (VER-60, which sets `lock_landscape`; served as in the line above). On an Android phone in Chrome: enter fullscreen, turn the phone upright and check the view stays landscape; leave fullscreen and check the view turns again. On an iPhone in Safari: the console shows one `landscape lock:` warning, and the turn-your-phone prompt still shows when it is upright (reviews/p4w-pr1060-review.md C4).
- Person check: PLAT-37: on a Windows touch screen, the touch page run natively (`cargo run -p web_touch --release`): one press per tap in the event log; after the finger lifts the panel still says `pointer: touch`, and with `input.touch_controls` Automatic the controls stay shown. winit 0.30.13 forwards Windows's promoted mouse messages unfiltered, so both may flip to the mouse after each lift; if they do, file a platform fix. (sweep2-b-ruling row 2)
- Person check: PLAT-38: in desktop Chrome, Firefox and Safari with sound out, the touch page (V1's build): start its sound with a click; another tab for 10 s and back: the sound stopped while hidden and resumes where it was, and the game time is one step later, not 10 s; a page opened in a background tab starts paused; a right-button hold over the canvas shows no browser menu and the game sees the press and release. This is also the first real output `AudioEngine::set_output_paused` drives. (sweep2-b-ruling row 3)
- Person check: INPUT-20, UI-25, KERN-47, KERN-48: on the touch page (VER-60) on an Android phone in Chrome and an iPhone in Safari, as PLAT-37's line above. A quick still touch on the stick (under a quarter second) logs one `euc: touch tap` and moves the marker there, and a slow press or a push and return does not (INPUT-20). "Mode" relabels the buttons in place and hides "Act"; with "Act" held by one finger, "Mode" from another releases it at once, and the held finger neither moves the cursor nor clicks until it lifts (INPUT-20, UI-24). Loaded upright, no prompt until the first touch, then the prompt (UI-25). At a device pixel ratio near 3 (the panel's `ui scale` row), the panel's text and the thumb controls are their desktop size, not a third of it, and the `ui.scale` row at 1.5 grows them at once (KERN-47). On the `TouchCanvas` path the controls look like `TouchUi`'s (rings, discs, held accent, labels, aim) and land under the fingers; save a screenshot of each path (KERN-48). On a desktop, a window narrowed to upright with the mouse shows no prompt unless `force_prompt` (UI-25); and the native page (`cargo run -p web_touch --release`) dragged between displays at 100% and 200% keeps its text and controls the same physical size (KERN-47). (reviews/done-sweep/sweep2-d-ruling.md rows 2, 4, 6, 7)
- Person check: ISO-26, ISO-30, ISO-31, ISO-32, ISO-33, ISO-35, ISO-36, ISO-40, ISO-43, ISO-45: on real GPU hardware (at least one of Vulkan or DX12 on Windows or Linux, and Metal on an Apple GPU), from `engine/`, run `EUC_REQUIRE_GPU=1 cargo test -p euc_iso --lib gpu::`; the log's "GPU tests run on adapter" line must name the hardware GPU, not llvmpipe, and every test must pass (the round 2 parity tests ran on llvmpipe only; `gpu::tufts_tests` and `dither_amounts_and_ramp_finishes_match_the_cpu_exactly` assert exact equality). A failure goes to a WP. Then, in a game that draws through `IsoGpuPasses` and `GpuChunkCache`, look at a lit scene with a shadow tint, contact marks, gloss and bounce, tinted edges, the night grade with pools of light, a cool ground shadow tint (`ShadowTint::with_ground`) beside warm walls and trunks, the same night grade with no lights (`IsoFrame::grade` or `IsoGpuPasses::grade`), and tufts and bending canopies in a gust, natively and in its web build in desktop Chrome on WebGPU; no golden judges the look. (reviews/done-sweep/sweep2-c-ruling.md C3; reviews/done-sweep/sweep2-d-ruling.md rows 10 and 12)
- Person check: TRAN-42, TRAN-43: in desktop Chrome on a real network path (not loopback), join a dedicated server's session through `euc-webtransport-gw` at the default `net.mtu_floor` (1,200): the page logs `euc: net open max_datagram=` at 1,200 or more, the session connects and syncs, and the gateway's stats line shows `refused_datagram_size=0`. Then, if a VPN or an IPv6 path limited to 1,280 bytes is at hand, the same join over it: record whether the session opens, or is refused at open with the gateway's log line naming both sizes and counted in `refused_datagram_size`. Record the Chrome version, the OS and each path. A refusal on an ordinary path files a TRAN WP; the 1,280 case is the #1057 review's F1, which TRAN-45 builds. Fold it into the P4w web soak when one runs. (`reviews/p4w-pr1057-review.md`, "Needs hardware or a person"; `reviews/done-sweep/sweep4-ruling.md` row 6) TRAN-43: the same join through the gateway beside an Agones-allocated server, on a cluster reached over a real network (not the local kind cluster on the same host), the page opening the allocation's `web_gateway` as `cargo run -p xtask -- web-net --cluster` does: the session connects, the fixture admits it relayed from `127.0.0.13` with `relay_untrusted`, `relay_malformed` and `relay_peer_changed` at 0, and the gateway's stats line shows `refused_datagram_size=0`, `datagrams_dropped=0` and `datagrams_shed=0`; record the cluster, its container runtime and the page's `max_datagram`. A deployed gateway's URL needs a host name a web-PKI certificate covers, which waits on the online-services spec's Open question on how a deployment names its gateways (a person's decision); until then the 13-day leaf pinned by hash, as on the local cluster, serves. (`reviews/p4w-pr1065-review.md`, "Person or hardware checks"; `reviews/done-sweep/sweep6-ruling.md` row 1)
- Person check: VER-49, GEOM-30: on a machine with a display and a real GPU, open the 3D web fixture's page (`cargo run -p xtask -- web --manifest-path engine/xtask/fixtures/web_3d/Cargo.toml --out target/web-3d --serve 8080`) in desktop Chrome: the sunlit surfaces and the shadows look right at the preset the page picks; record the adapter, the preset (the page's `euc: first frame quality` line) and the Chrome version. (`reviews/p4w-pr1062-review.md`, "Hardware and person checks") GEOM-30: the same page on the same GPU draws through the cull's per-view lists sized by draws, on WebGPU's path without indirect count (each bin's draws issued, the unused ones empty): no object is missing or doubled against the native frame, and the console shows no WebGPU validation error; one files a GEOM WP. (`reviews/p4w-pr1067-review.md`, "Person and hardware checks"; `reviews/done-sweep/sweep7-ruling.md` row 3)
- Person check: PKG-32: on Windows, from `engine/`, run `cargo test -p euc_package --lib apply::` natively (the applicator's tests, `a_swap_whose_first_rename_failed_is_not_finished` among them); and once a launcher uses the applicator, apply an update while another process holds a file of the install open, so the first rename fails: the launcher must not report the update installed, the install must still run the old build, and after the file is closed the next apply must swap without downloading again. A failure files a PKG WP. (sweep8-ruling.md row 16)
- Person check: POST-34: on a machine with a real GPU, run `EUC_REQUIRE_GPU=1 cargo test -p euc_post --test gpu -- taau_quality_at_33_percent upscalers_compared_on_the_quality_scenes --nocapture`; the adapter line must name the hardware GPU and both tests pass. Their bounds are lavapipe measurements plus about 30%; loosening one needs a person. Carried by `reviews/done-sweep/sweep10.md`.
- Person check: RHI-10b: on a discrete GPU, once with a 256 MiB BAR window and once with ReBAR, run `cargo test -p euc_rhi_vulkan` with the Khronos layer; record the memory type and block size chosen for each `MemoryLocation`.
- Person check: RHI-10c: on a discrete GPU with dedicated compute and transfer families, the same run (it has synchronisation validation on), for the uploads' family rule and the cross-queue wait; and with ReBAR, the in-place write tests.
- Person check: RHI-10d: the Vulkan CTS on such a GPU (the cross-queue wait before a read, the host barrier, cached readback memory), and on one whose readback memory is not coherent if one can be found.
- Person check: RHI-11a: on a discrete GPU, `cargo test -p euc_rhi_vulkan` with the Khronos layer: lavapipe ignores image layouts, so this is the first run where a wrong one, a wrong discard, a split barrier or an aliased texture's layout move could show in the texels. Also: images with compression; a copy from an array into a volume; event reuse; two queues of the graphics family once RHI-11b is done; and record the GPU, driver and layer version.
- Person check: RHI-12a: on the same GPU, the same run: descriptors, sampled and storage layouts, and the barriers between dispatches and copies, none of which lavapipe can get wrong; and one compute pipeline on each vendor's driver, since the SPIR-V is the engine's own translation. Also: loads past an edge and at a missing mip; `bindless` and the descriptor pool limit as that adapter reports them; and the split-barrier case (T6) on layer 1.4.304 or newer.
- Person check: MEM-07: `cargo test -p euc_memory` on Windows, for `MEM_DECOMMIT`; the same run as MEM-06's. Carried by `reviews/done-sweep/sweep11-ruling.md`.
- Person check: WPART-16: resident bytes of the proxies and atlases in a real session (`reviews/wpart16-ruling.md` D7), with WPART-42. Carried by `reviews/done-sweep/sweep11-ruling.md`.
- Person check: TERR-10: look at trails and flattened grass in a lit scene on real hardware: the 80 degree lay, and how mesh plants respond. Carried by `reviews/done-sweep/sweep11-ruling.md`.
- Person check: INPUT-11: toggle and repeated presses on a pad and a keyboard (aim, sprint, a 1 s hold), and whether `off` and 0.5 s are the right defaults. Carried by `reviews/done-sweep/sweep11-ruling.md`.

### VER-25 Explorer bot and session restore follow-ups from the VER-11 review

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-11 | done |

**Goal.** Off the P3b → P4 gate. Filed by the VER-11 done ruling (`reviews/done-sweep/batch12-ruling-b.md` B5) for the review's four
non-blocking items and its O(n) note, all still on main:
- `restore_failed` walks the whole archive (`explorer.rs`);
- `LINGER_MAX_S` 600 has no margin;
- `with_linger_s(0.0)` still lingers one tick;
- `SessionWorld::restore` returns false when the restore succeeded but `refresh` failed, so the
  bot's detectors are not reset after a real rewind;
- no session double-run test.

**Tests.** One per item: a restore whose refresh fails still resets the detectors; zero linger
lingers no tick; a session run twice gives the same report.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (playtest bots).

**Built.** Each item, with its test:
- **`restore_failed`.** It finds the cell through a `by_snapshot` index (a snapshot to its cell, kept as snapshots are taken and replaced) instead of walking the whole archive. Test: `a_dropped_snapshot_clears_only_its_cell`.
- **`LINGER_MAX_S`.** It is now `STUCK_S_MAX` (600, the setting's maximum) plus `LINGER_MARGIN_S`, so the stuck detector fires even at the longest window. Test: `the_longest_stuck_window_still_lingers_past_it`.
- **`with_linger_s(0.0)`.** The bot no longer lingers at all: lingering needs a linger tick left. Test: `zero_linger_lingers_no_tick`, which also shows that a 0.5 s linger runs and then gives up its cell.
- **`SessionWorld::restore`.** It returns true once `session_restore` succeeds, so the run resets its detectors after a real rewind. A failed `session_observe` after it is kept and returned by the next `step`, which ends the run as a failed read after a step does. Test: `a_restore_whose_refresh_fails_still_resets_the_detectors` (`tests/session.rs`), which makes the first observe after a restore fail: one reset, and the run's error names the read.
- **Double run.** Test: `a_session_run_twice_gives_the_same_report`. An explorer plays an engine-mcp session for 20 s twice, with the stuck detector; ticks, findings, coverage, snapshots, restores and the final pose match to the bit, and wall times are left out.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row VER-25; record `reviews/done-sweep/VER-25.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### VER-26 Benchmarks time alone

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Off the P3b → P4 gate, but it lands before VER-20's reference-machine runs record any
baseline. Filed by the REPL-04 done ruling (`reviews/done-sweep/batch14-ruling-a.md` A1): `bench_replay_append` failed when the
`euc_replication` benches ran in parallel and passed alone (`ci-logs/done-sweep/extra-b14.log`:2 to
:57 and :89 to :103), and every bench a baseline records runs beside its binary's other benches.
`euc_verify_harness::bench` gains a process-wide guard (for example `bench::exclusive() ->
MutexGuard`) that every `bench_*` and `measure_*` test takes first; `record` panics when the calling
thread does not hold it, so a new bench cannot forget it. Every `bench_*` and `measure_*` in the
workspace takes the guard. `gate.perf` passes `--test-threads=1` for benches outside the harness, a
protected `verify/gates` edit for the qa-lead.

A second instance (`reviews/done-sweep/batch15-ruling-a.md` A6): `ci-logs/done-sweep/extra-b15.log` L5
to L56, `tests/bench.rs`:639, "the writer fell behind", a status assertion rather than a time. The
guard is for clean timings and also so that a bench's helper threads (here the replay writer) do
not compete with other benches' threads. It covers the whole bench body: fixture set-up, every run
and the helper threads' lifetime, not only the timed region. It is taken with
`lock().unwrap_or_else(PoisonError::into_inner)`, so a panicking bench does not poison the rest.
It does not fix tests that are not benches: a fixture shared with ci tests
(`bench_replay_fixture_smoke`, `_is_the_same_by_value`) keeps any scheduling dependence it has, and
that is the bench owner's to remove (REPL-09's H2). Inventory, not weakening: list every `assert!`
in a `bench_*` or `measure_*` across the workspace that depends on wall time or on a helper
thread's progress; each becomes a recorded row (rule 11) or gets a WP filed. VER-26 must not pass
its Done when by removing or loosening another WP's assertion: `tests/bench.rs`:639 stays.

**Tests.** Two benches in one binary never overlap (each records its start and end under the
guard, and the test checks the intervals are disjoint); `record` without the guard fails; a bench
that panics under the guard, then one that takes it and records.

**Done when.** `cargo test -p euc_replication --release --test bench -- --ignored` passes in its
default parallel form, logged; and one logged run of `gate.perf`'s command over the workspace
(`cargo test --release --workspace -- --ignored bench_`) in its default form.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (benchmarks and budgets).

**Built (review).**
- **The guard.** `euc_verify_harness::bench` gains `exclusive() -> Exclusive`. It is a process-wide `Mutex` taken with `unwrap_or_else(PoisonError::into_inner)` and re-entrant on its own thread through a thread-local count, so a helper may take it again. It also gains `is_exclusive()`. `record` panics on a thread that does not hold the guard, and the module docs and their example take it.
- **Where it is taken.** Every benchmark takes it as its first statement (`let _alone = euc_verify_harness::bench::exclusive();`): 128 tests, the `#[test]` functions named `bench_*` or `measure_*` and the tests that call `bench::measure` or `bench::record` under other names. The first pass missed nine, added after the #665 review (B1): `euc_asset_db`'s `bench_mreg_resolve`, `euc_telemetry`'s `bench_emit`, `euc_physics`' `contact_cost_by_size`, `composite_cost_against_phys24` and `phys30_contact_cost`, and `euc_terrain_cook`'s four editor benches. `euc_env_render_cook`'s `bench_cloud_noise_cook` (ENV-21, merged meanwhile) takes it too; the static check below found it on the rebase. It covers set-up, every run and any helper thread's life, because it is held until the test ends. `euc_platform`, `euc_anticheat` and `euc_telemetry` gain the harness as a dev-dependency. No assertion is changed: `tests/bench.rs`:639 stays.
- **Tests (`euc_verify_harness/tests/exclusive.rs`).**
  - `two_benches_in_one_binary_never_overlap`: four guarded spans, checked to be disjoint.
  - `a_record_without_the_guard_fails`.
  - `a_bench_that_panics_leaves_the_guard_usable`: covers the panic and a nested take.
- **Inventory.** [bench-wall-time-asserts.md](bench-wall-time-asserts.md) lists the assertions, found by search, that read a wall time, a budget or a helper thread's progress in files with benches. Sorting each into a recorded row, a WP or a strike is filed as VER-29.
- **The static check.** `xtask check-deps` (the ci "layer check" step) runs a bench guard check, `xtask/src/bench_guard.rs`: it reads every `.rs` file under `engine/crates` and fails, naming `path:line name`, each `#[test]` function named `bench_*` or `measure_*`, or whose body calls or imports `bench::measure` or `bench::record`, that does not call `exclusive()`. So a missing guard fails ci, not only the nightly perf gate. `a_bench_without_the_guard_is_found` and `the_workspace_benches_all_take_the_guard` test it.
- **The gate.** `gate.perf` runs the benches one test at a time (`--test-threads=1`), so no bench shares its wall time with another, including one that times itself without the harness. It is a protected `verify/gates` line, carried in its own commit: qa-lead approved by Ollie, 2026-11-24, decision card cmsg_01LTfZgig7JEGHXLqUk7Vi14FMwULVMnPetZ6urzyB6jwF, after the reviewer found it technically right. Inside each test binary `exclusive()` serialises the benches as well.
- **Done-when runs** (logged in `ci-logs/p4m/b4b-ver26-benches-27b0e48.log`). `cargo test -p euc_replication --release --test bench -- --ignored` passes in its default parallel form (9 benches). `cargo test --release --workspace -- --ignored bench_` passes, run with `--no-fail-fast` so one failure could not hide another. The first workspace run found two failures, both fixed:
  - `euc_transport`'s `bench_recv_open` sent each 1,024-datagram batch in 25.6 ms of simulated time, over TRAN-17's default per-connection receive budget, so half were dropped unopened. The bench now sets the budget to the setting's maximum, 100,000 a second with a burst of 25,000, through `MemWorld::with_config`, and asserts no datagram was dropped over it; the budget is still checked for every datagram.
  - `euc_replication`'s `replay_alloc` (REPL-09) failed under load: when the writer fell behind, the tick thread's first blocking receive on the buffer pool allocated (2 allocations, 144 B). In wait mode the hand-over now polls `try_recv` with a 100 µs sleep (`WhenBehind::Wait` says so). It failed 2 of 6 runs beside four busy cores before, and passed 11 of 11 after (`ci-logs/p4m/b4b-replay-alloc-load.log` repeats the after runs). Parking instead of polling is filed as REPL-40.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #15, with the qa-lead approval of the `gate.perf` line (Ollie, 2026-11-24); both Done-when runs pass at 488f5297 (`ci-logs/done-sweep/extra-b25.log`:51 to :1624); the inventory is VER-29's; record `reviews/done-sweep/VER-26.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### VER-27 SurfaceContract and DocFreshness gates over the catalogue export

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MCP-09 | done |

**Goal.** Off the P3b → P4 gate. Filed by the MCP-09 done ruling (`reviews/done-sweep/batch14-ruling-b.md` B1). The engine-mcp spec's
item 16 makes each tool's examples "tests run by verification (`surface-contract` gate)", and
MCP-09 hands that job and the `DocFreshness` consumer of the catalogue export to verification;
`euc_verify` has `SurfaceContract` and `DocFreshness` only as `GateKind` names. Build both: run each
tool's examples in a fresh session and check the output schemas, and check each module spec's
agent-surface table against `catalogue.json`.

**Tests.** A tool whose example's output breaks its output schema fails the gate; a module spec
whose agent-surface table names a tool not in `catalogue.json` fails `DocFreshness`.

**Read first.** The module spec's gate model, gate kinds and pre-merge tier (surface contract
tests and freshness are pre-merge, within 15 minutes p90); engine-mcp's item 15 (catalogue export),
item 16 (contract-test generator), "Data formats" (`catalogue.json`) and MCP-09's Done paragraph;
`euc_agent_surface`'s `contract_examples`, `validate` and `Registry::export_catalogue`;
`euc_engine_mcp::engine_registry`; `euc_engine_mcp_client/catalogue.json` and the test that keeps it
equal to the server; `src/gate.rs` and `verify/gates/engine.ron`.

**Change.** Two modules in `euc_verify`, each with a checked-in ratchet baseline and an integration
test that is the gate's command:
- `surface`: run every example of every tool on a registry of its own (`run_surface_contract`),
  with fixtures for what the examples name (a fresh `session_open` before an example naming `s1`),
  and check each output against the tool's output schema, read from the catalogue export.
  `tests/surface_contract.rs` runs it over `euc_engine_mcp::engine_registry` on an empty project
  folder per example, held to `verify/surface_contract.ron`.
- `freshness`: read the tool names in each module spec's `## Agent surface` tables (a dot reads as
  an underscore, EMCP-D9) and compare them with the catalogue in both directions.
  `tests/doc_freshness.rs` checks the specs against the committed `catalogue.json`, held to
  `verify/doc_freshness.ron`.
- `gate.doc_freshness` (`DocFreshness`, SelfCheck to Release) and `gate.surface_contract`
  (`SurfaceContract`, PreMerge to Release) in `verify/gates/engine.ron`.

**API.** `surface::{Fixture, Outcome, ExampleRun, ContractReport, ContractFailure,
ContractBaseline, ExpectedRefusal, run_surface_contract, run_example, catalogue_output_schemas}`;
`freshness::{SpecSurface, Gaps, FreshnessBaseline, FreshnessFailure, surface_tools, spec_surfaces,
catalogue_tools, catalogue_name, find_gaps, check_surfaces}`.

**Steps.** (1) The two modules with unit tests on a fake surface and a fake spec. (2) The two
integration tests and their baselines, written with `EUC_BLESS=1`. (3) Fix the spec tables whose
drift is a plain rename of a built tool; list the rest for their owners. (4) The two gate entries.
(5) Docs.

**Settings.** None.

**Done when.** `cargo test -p euc_verify`; `cargo run -p xtask -- check-plan`; `cargo run -p xtask
-- ci`.

**Review.** Neither gate passes in silence: the surface gate's log line counts outputs checked
against a schema, outputs with none, refusals and bad calls; a baseline entry that no longer
applies fails. Both gates are deterministic (no wall time or random state in an outcome) and fit
the pre-merge tier. No edit to an MCP crate.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md);
[engine-mcp.md](../../modules/ai-tooling/engine-mcp.md) (item 16).

**Built.**
- Provisional on: nothing; MCP-09 is `done`.
- **SurfaceContract (`euc_verify::surface`).** `run_surface_contract(fresh, fixtures, output_schema)` takes a closure that makes a registry, since verification takes `euc_engine_mcp` only as a dev-dependency (the server depends on `euc_verify`). Each example of each tool (`contract_examples`, so an all-optional tool runs the empty call) runs on a registry of its own, after the fixtures its arguments name, inside `catch_unwind`. Outcomes: `Checked` (output passes its schema, `euc_agent_surface::validate`), `Unchecked` (no output schema), `Refused` (`not_found`, `failed`, `outcome_unknown`), `FixtureRefused`, `BadExample` (`invalid_input`, `unknown_tool` and the permission and token codes: the tool refuses its own example), `BrokeSchema` and `Panicked`. `BrokeSchema` and `Panicked` always fail. Refusals and bad calls are held to `verify/surface_contract.ron` by tool, example title and code: an unlisted one fails, and a listed one that no longer happens fails, so the list only shrinks.
- **Why a baseline for bad calls.** Six examples are refused by their own tools today (below), and the fixes are in `euc_engine_mcp`'s surfaces, which this WP does not edit; listing them keeps the gate green while a seventh fails it.
- **Output schemas.** `ToolDesc` has none yet, so no output is checked against one today, and the gate's log line says so (`0 outputs checked against an output schema, 105 ran with no output schema to check`). The test reads each tool's schema from the `output` field of `Registry::export_catalogue`'s tool entries (`catalogue_output_schemas`), so the gate checks them the day engine-mcp exports them, with no change here. The WP's test, an output that breaks its schema failing the gate, runs on a fake surface that declares one (`an_output_that_breaks_its_schema_fails_the_gate`).
- **The run.** `tests/surface_contract.rs` builds `euc_engine_mcp::engine_registry(root, Grants::all())` on a new empty folder under the system temp folder for every example, so no example writes into the repository (`games_create`, `tasks_create` and `asset_cook` would), and deletes them after. Fixtures: `session_open {}` before an example whose `session` starts with `s`, and `netsim_open {clients: 4, seed: 7}` before one starting with `n`; a fresh registry numbers from 1, so the examples' `s1` and `n1` are the ones opened. For the `vehicles_*` tools (VEH-11) an example whose `entity` is `0v1` also gets `vehicles_spawn` and one `session_step` first: a `Fixture` names the tools it `serves`. 255 examples: 105 ran, 144 refused in a fresh session (137 `not_found`: entities, assets and missions the examples name), 6 bad calls, no panic; 52 s in a debug build on four cores, the same outcomes on two runs.
- **DocFreshness (`euc_verify::freshness`).** `surface_tools` reads the first backticked name in the first cell of each table row under `## Agent surface`, outside code fences, and spells it as the catalogue does (`ecs.query` → `ecs_query`; EMCP-D9). `find_gaps` lists tools a spec names that `catalogue.json` lacks (`unbuilt`, by spec) and catalogue tools no spec names (`undocumented`); `check_surfaces` fails on a gap `verify/doc_freshness.ron` does not list and on a listed gap that has closed. The test reads the committed `catalogue.json`, which `euc_engine_mcp_client`'s own test keeps equal to the server, so it needs no server build and runs in milliseconds. Today: 48 specs name 489 tools; 347 are not built (most are design written ahead of the code) and 95 catalogue tools are in no spec's table.
- **Drift fixed in the docs.** Transport's table named its tools `net.transport.*`, which TRAN-06 built as `net_*` (its Done paragraph names them): the nine rows now read `net_list_connections` and so on, and the namespace sentence says `net`. engine-mcp's `surface.list_namespaces` is built as `surface_namespaces`; the row now reads `surface.namespaces`.
- **The gates.** `gate.doc_freshness` (kind `DocFreshness`, scope the module specs, `catalogue.json` and its baseline, SelfCheck to Release) and `gate.surface_contract` (kind `SurfaceContract`, every crate and its baseline, PreMerge to Release): the module spec puts both pre-merge, and both fit it. Both tests also run in `xtask ci`'s test step, so they hold before the gates are approved.
- **Baselines.** `EUC_BLESS=1 cargo test -p euc_verify --test surface_contract` (or `--test doc_freshness`) rewrites a baseline from the run, keeping the reasons already written; an added entry in the diff is a regression or new drift for the reviewer to judge. Both files are in `verify/` but not under its protected folders.
- Still open:
  - (Delegated, Decision Maker, 2026-12-08: both gate entries approved as qa-lead, batch43-ruling-a A7.) Person check: `verify/gates/engine.ron` is protected; the two gate entries need the qa-lead's approval.
  - (Delegated, Decision Maker, 2026-12-08: decided by the qa-lead, both baselines stay unprotected; an added entry is named and justified in its PR's review, batch43-ruling-a A7.) Person check: the qa-lead decides whether `verify/surface_contract.ron` and `verify/doc_freshness.ron` belong under protection (adding an entry relaxes a gate) or stay open so that a WP that builds a tool can take its entry off.
  - (Filed as MCP-38, batch43-ruling-a F2.) For the MCP owner: `ToolDesc` has no output schema (the spec's `mcp.validate_output`), so the surface gate checks none; export it as each tool entry's `output` in the catalogue and the gate reads it.
  - (Filed as MCP-38, batch43-ruling-a F2.) For the MCP owner: six examples their own tools refuse: `ai_spawn_brain` "A brain from a behaviour asset" (a missing asset path is read as RON text: `invalid_input`, not `not_found`), `input_inject` "Jump and move right" (the action is `sandbox.jump`, not `jump`), `session_set` "Add lag to a session" (`net.lag_ms` is not in an empty project's catalogue), and `gameplay_run_scenario`, `mat_compile` and `narrative_run_mission`, whose arguments are all optional but need exactly one, so their empty call is refused (each needs an example).
  - For the MCP owner: most of the 144 refusals are examples naming entities (`3v1`), assets and runs a fresh session lacks. A fixture hook per tool (an example's setup calls, such as `ai_spawn_brain` before `ai_inspect`), on `ToolExample` or the surface, would let them run; the gate takes `Fixture`s from its caller today.
  - For module owners: the `unbuilt` lists in `verify/doc_freshness.ron` hold likely renames as well as unbuilt design. Pairs that look like one tool under two names: `ecs.schedule_graph`/`ecs_schedule`, `session.create`/`session_open`, `terrain.apply_stroke`/`terrain_stroke`, `terrain.spline_create`/`terrain_spline_place`, `narrative.journal`/`narrative_read_journal`, `narrative.validate`/`narrative_validate_missions`, `narrative.skip`/`narrative_skip_to_checkpoint`, `script.compile_graph`/`script_compile`, `script.hot_reload`/`script_reload`, `ui.tree`/`ui_dump`, `anim.pose`/`anim_dump_pose`. Their inputs differ from the built tools', so each owner decides whether the row is renamed or the tool is still to come. The `engine`, `games`, `netsim`, `settings` and `tasks` namespaces have no spec table at all.
  - Not built: the rest of the spec's DocFreshness (the API sketch, cvars, links and Depends on against `cargo metadata`; budget rows are `gate.budgets`, settings `gate.settings`), checking a table's Input column against the input schema (spec tables write `world` where the tools take `session`), and a `module_doc` per namespace in the export, which would let the gate tie a namespace to its spec instead of to the tables that name it.
  - (Delegated: accepted; the pre-merge host already needs an adapter, A7.) Machine dependence: the capture tools that ran here (`render_capture_frame`, `post_capture`, `vfx_capture`, `char_capture`) ran in a container with lavapipe installed; whether one refuses on a machine with no adapter, which would read as a new refusal there, was not checked.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A7, #798 (`09368988`) retro read on main (`p4m-pr915-review.md` reviews #915, not #798); `gate.doc_freshness` and `gate.surface_contract` approved (qa-lead, delegated); MCP-38 filed; record `reviews/done-sweep/VER-27.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### VER-28 A nightly gate for the full-length streaming cases

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VER-06 | done |

**Goal.** Off the P3b → P4 gate. Filed by the VER-06 done ruling (`reviews/done-sweep/batch23-ruling-b.md` B6), from its Person check.
Add the ignored `the_full_length_cases_meet_the_target` to the nightly gates. That edits
`verify/gates/engine.ron` or `engine/ci`, both protected, so the qa-lead sign-off is given at its
review. Profile the partition's update: VER-06 measured about 2.7 ms a tick on 4 cores before the
P4 world.

**Tests.** The nightly pipeline lists the full-length cases; the profile is logged.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (streaming gates).

**Built.** `gate.streaming_full` in `verify/gates/engine.ron` (Soak, Nightly and
Release, owner qa-lead, 1,800 s) runs `cargo test --release -p euc_verify_bots --test streaming
-- --ignored the_full_length_cases_meet_the_target --exact --nocapture`. `engine/ci/nightly.ron`
runs every Nightly gate, so the pipeline needs no new step; `xtask ci` never runs it (the test
is `#[ignore]`d and the gate has no pre-merge trigger). Provisional on: none (VER-06 is done).
Choices made here:
- **All four cases, both columns.** The test now runs `circuit` too (it already ran at full
  length in `cargo test`; here it is in the same table), and prints a line per case with `pass`
  or `FAIL` for world partition's target and hard columns, then every broken limit under each
  (`StreamReport::judge` → `StreamVerdict`, new).
- **The gate fails on the target, as the ignored test did.** The counts are deterministic on the
  generated world, so a case past its target is a regression, not noise; the failure says whether
  the case is still inside the hard limit. Failing only past the hard limit would loosen what
  VER-06's test asserts.
- **The profile is wall time per tick, outside the report.** `run_case_timed` (new; `run_case`
  calls it) also returns a `StreamTiming`: each counted tick's `WorldPartition::update` in
  nanoseconds, whether it made a cell active, and the cells the planner examined. It is logged
  with the bench host header and never judged; `StreamReport` stays the same on every machine.
  `euc_world` still reads no clock. The test holds `bench::exclusive()`, so nothing shares its
  wall time.
- **Not `pg_valley_1km`.** PROC-11's reference world is 1 km² (64 leaf cells): a 300 km/h drive
  crosses it in 12 s, so the ten-minute cases stay on the generated 8 km city until the P4
  game's world exists.

Run here (4-core Xeon 2.10 GHz container, release, the gate's exact command): every case passes
both columns; the test body took 181 s, 11 min 42 s with the release build.

| Case | Ticks | Update mean | p50 | p99 | max | Cells examined a tick | Activating ticks / others |
|---|---|---|---|---|---|---|---|
| `drive_300` | 36,000 | 2.49 ms | 2.42 ms | 5.16 ms | 24.4 ms | 1,115 | 2.57 / 2.48 ms |
| `fly_500` | 16,922 | 3.39 ms | 3.38 ms | 6.33 ms | 19.2 ms | 4,583 | 3.56 / 3.34 ms |
| `teleport_random` | 1,520 | 2.39 ms | 2.27 ms | 5.15 ms | 10.4 ms | 382 | 2.60 / 2.37 ms |
| `circuit` | 8,916 | 2.93 ms | 2.75 ms | 5.73 ms | 32.3 ms | 1,113 | 2.98 / 2.92 ms |

Where it goes: a tick that activates a cell costs about what one that does not costs, and
`teleport_random` examines a third of `drive_300`'s cells for the same time, so about 2.3 ms is
fixed per tick. callgrind over `teleports_are_ready_within_the_fade` (release, 7.7 G
instructions) puts 97% of the run in `WorldPartition::update`, 88% in `HlodRuntime::update`,
39% in its `live_below` (every proxy cell's descendants at every level, each tick:
`WorldManifest::descendants`, `find`, `CellId::morton_key`), and 6.5% in the planner. Filed as
WPART-32.

Tests: `euc_verify/tests/nightly_gates.rs`
`the_nightly_gates_run_the_full_length_streaming_cases` (the gate is a Soak gate at Nightly and
Release and never on a change, its command names the test with `--exact`, `--ignored` and
`--nocapture`, and the test is declared once, at the top level, with its own `#[test]` and
`#[ignore]`; it shares a helper with the bot soak's check); `euc_verify_bots/tests/streaming.rs`
`a_verdict_reports_both_columns` and `a_timed_run_reports_what_an_untimed_one_does`.

Still open:
- WPART-32: the HLOD runtime's per-tick walk below every proxy cell.
- The milliseconds on reference hardware stay VER-20's.

Person check:
- (Delegated, Decision Maker, 2026-12-08: `gate.streaming_full` approved as qa-lead, its scope, timeout and failing on the target, batch43-ruling-a A8.) `verify/gates/engine.ron` is protected: the qa-lead approves `gate.streaming_full` (its scope,
  timeout, and failing on the target rather than the hard limit).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A8, #778 (`b14cfb16`) retro read on main; the gate approved (qa-lead, delegated); reference milliseconds already on VER-20; record `reviews/done-sweep/VER-28.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### VER-29 Sort the benches' wall-time assertions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-26 | done |

**Goal.** Filed by VER-26 from its inventory ([bench-wall-time-asserts.md](bench-wall-time-asserts.md)). Each listed assertion that holds a bench to a wall time, or waits on a helper thread's progress, becomes a recorded row (README rule 11) or gets a WP of its own. An entry that belongs to a plain test, or that checks a count, is struck off the list with the reason. No assertion is removed or loosened to pass: `euc_replication/tests/bench.rs`'s "the writer fell behind" stays (VER-26).

**Done when.** Every entry on the list is marked: a recorded row, a WP, or struck off with the reason.

**Built (review).** Every entry on [bench-wall-time-asserts.md](bench-wall-time-asserts.md) is
marked in place (ruling `reviews/p4m-b14-plan-ruling.md`, V1 to V4). One becomes a recorded row:
`euc_telemetry`'s `bench_emit` is now an ignored bench that holds `exclusive()` and records the
time per emit in ns as `euc_telemetry::bench_emit`, against the module spec's existing row (≤ 200
ns, hard limit 1 µs), and `emit_keeps_every_event_in_a_ring_with_room` keeps the functional checks
in every `cargo test` with no timing. The row's reference baseline was already listed with no
samples, so `verify/baselines` is unchanged; recording it is carried to VER-20 ("VER-29: record
bench_emit's baseline on the reference machine"). `euc_platform` net.rs's three 5 s waits (875,
894 and 1049 in the inventory; 924, 943 and 1098 at 97f8c069) get PLAT-28. The rest are struck off
with their reasons, `lagcomp.rs` 182 and 567, `euc_transport/tests/bench.rs:472` and
`euc_anticheat/tests/bench.rs:960` included; the last two measure a budgeted time but only print
it, and VER-20 carries them as candidates for recorded rows. No assertion is removed or loosened
elsewhere, and replication's "the writer fell behind" stays (VER-26).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (benchmarks and budgets).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 13, reviewed in `reviews/p4m-b14b-pr836-review.md` (APPROVE, V1 to V4); its VER-20 lines already there; record `reviews/done-sweep/VER-29.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### VER-30 The determinism checker runs ECS worlds on real jobs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | — | done |

**Goal.** Filed by the PR #706 review (`reviews/p4m-b6a-pr706-review-ecs.md`, S2). `euc_verify`'s `EcsSource` never gives a world a job system, so its worker-count comparison runs a Parallel-mode world's waves inline, in wave order, for every ECS world: the comparison runs no threads. Give a Parallel build a job system with the given worker count (or a probed Shuffle seed), as ECS-26's T5 now does by hand.

**Read first.** Module spec: "Determinism checker" (What to build item 10) and its procedure (run with worker counts 1 and N). ECS spec, deterministic mode and parallel execution; ECS-04 (`World::set_job_system`: without one, `ExecutorMode::Parallel` runs a wave inline), ECS-26 (the sort in `World::execute` that applies a wave's commands in schedule order, T5). Kernel spec item 16 and `euc_kernel::JobMode` (`Normal`, `Shuffle { seed }`). `euc_verify/src/determinism.rs` (`EcsSource`, `EcsRun`), `euc_verify/tests/determinism.rs`, `euc_ecs/tests/headless.rs` (the `xtask determinism` step's own `SimSource`, which already builds its pools).

**Change.** `euc_verify` only: `src/determinism.rs` (`EcsJobs`, `EcsSource::jobs`, the constructors, `start`), `tests/determinism.rs` (T5 moves to the checker's Shuffle; the new wave-order fixture), `Cargo.toml` (`euc_kernel` from a dev-dependency to a dependency; `euc_ecs` already links it, so the lock does not change). `euc_ecs` and `euc_kernel` are used as they are.

**API.**

```rust
/// The job system an [`EcsSource`] gives a world built in `ExecutorMode::Parallel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EcsJobs {
    /// A pool of the run's worker count (`JobSystem::new(workers)`): real threads.
    #[default]
    Threads,
    /// A shuffling pool (`JobMode::Shuffle { seed }`): a seeded legal wave order, the same on
    /// every machine; for a seed probed to start a wave's later system first.
    Shuffle { seed: u64 },
    /// The build closure sets its own (or none); the checker leaves the world as built.
    FromBuild,
}
pub struct EcsSource<F> { pub name: String, pub build: F, pub jobs: EcsJobs }
impl<F: Fn(usize) -> euc_ecs::World> EcsSource<F> {
    pub fn new(name: impl Into<String>, build: F) -> Self;   // jobs: Threads
    pub fn with_jobs(self, jobs: EcsJobs) -> Self;
}
```

`start(workers)` builds the world; when its executor is `Parallel` it sets the job system `jobs` names, replacing one the build set, except for `FromBuild`. A world in `Deterministic` mode is left alone, so the serial run stays serial.

**Steps.** 1. The enum, the field and the constructors; `start` sets the pool. 2. Move T5 onto `EcsJobs::Shuffle { seed: 1 }`. 3. The wave-order fixture and its tests. 4. Remove the sort in `World::execute` locally, see the Shuffle test fail, restore it (nothing of it is committed). 5. Time the `euc_verify` determinism tests and the `xtask determinism` step before and after.

**Tests** (`euc_verify/tests/determinism.rs`).
- A wave order that matters (stampers): `stamp_early` and `stamp_late` both write a resource, so Parallel packs `stamp_last` into the first wave beside `stamp_early`, ahead of `stamp_late`; `stamp_late` and `stamp_last` both paint every canvas through `Commands`. On the checker's `EcsJobs::Shuffle` at a seed the test probes to start `stamp_last` first, the comparison holds over 60 ticks, the plan is `[[stamp_early, stamp_last], [stamp_late]]`, the first wave ran as two jobs, and the last paint wins. With the sort in `World::execute` removed it diverges at tick 1 in `Paint`.
- A start-order dependence (racers): `racer_a` paints how many racers started ahead of it this tick through state no access declares. On the checker's Shuffle at a probed seed the comparison diverges at tick 1 in `Paint`; with `EcsJobs::FromBuild` (no pool, the wave inline: every `EcsSource` world before VER-30) it holds. This is what the checker gains.
- The default `EcsJobs::Threads` holds on the painters (two systems of one wave), runs some of their jobs on threads other than the checker's, and gives the 4-worker run a `Normal` pool of 4 workers whose jobs complete; the serial run gets no pool and stays on the caller.
- `FromBuild` leaves the world as built: no pool, the wave inline in wave order.
- Mutations (not committed): the sort removed; `start_ecs` setting no pool.

**Settings.** None.

**Done when.** An `EcsSource` comparison of a Parallel world runs its waves as jobs on a pool, the tests above pass, the mutation fails them, and the `xtask determinism` step's time is reported before and after.

**Review.** The default replaces a pool the build set: a caller that wants its own uses `FromBuild`. The `xtask determinism` step does not use `EcsSource` (its `SimSource` in `euc_ecs/tests/headless.rs` already builds pools), so its time should not move. A wave's commands reach the sync point in wave order whatever order its jobs finish in (`run_wave` collects them by slot), so the sort guards the packing, not the finish order: the stampers fixture fails without the sort whatever pool it runs on, and the racers fixture is the one that needs the pool.

**Built.** `EcsJobs { Threads (default), Shuffle { seed }, FromBuild }`, `EcsSource::jobs`, `EcsSource::new`, `with_jobs` and `start_ecs` (the run with its pool in view, `EcsRun::jobs`) in `euc_verify/src/determinism.rs`; `euc_kernel` moved from `euc_verify`'s dev-dependencies to its dependencies (the lock does not change: `euc_ecs` already links it). T5 now takes the checker's `EcsJobs::Shuffle { seed: 1 }` instead of setting its own pool. Tests as listed above, seven in `tests/determinism.rs`, all passing. Mutations (`ci-logs/p4/ver30-mutations.log`): with the sort in `World::execute` removed, the stampers test diverges at tick 1 in `Paint` (entities 0 to 3) and T5 at tick 3; with `start_ecs` setting no pool, the stampers and racers tests find no seed that starts the later system first and the threads test finds every system on the checker's thread. Time: the `euc_verify` determinism tests take about 1.0 s, against 0.96 s before; `xtask determinism` (warm, release) took 246 s before and 240 s after. It does not use `EcsSource`, so the change does not reach it, and its time is dominated by the cross-build comparison's second build.

Provisional on: nothing; ECS-26's sort and `World::set_job_system` (ECS-04) are used as they are.

Choices:
- Default `Threads` rather than `Shuffle`: the comparison is one worker against N, and N should mean N threads, as the module spec's procedure asks; `Shuffle` is opt-in for a dependence a test wants to fail on every run rather than by race. The seed is the caller's (a test probes it, as T5 and the new tests do) rather than probed by the checker, because which seed starts which job first depends on the world's waves, which the checker cannot see before the first tick.
- The pool replaces one the build set, unless `FromBuild`: a source then means the same thing whatever its build does, and a build that needs its own pool says so.
- Only `ExecutorMode::Parallel` worlds get a pool: the serial run stays serial whatever `jobs` says.
- The pool is per run and lives in the world (and `EcsRun::jobs`), so its threads end with the run.
- The WP asked for a fixture whose wave order matters to diverge without the sort. A wave's commands reach the sync point in wave order whatever order its jobs finish in (`run_wave` collects them by slot), so what the sort guards is the packing: the stampers fixture packs a later system into an earlier wave. It would fail without the sort on any pool, so the racers fixture was added to show what the job system itself catches: a start-order dependence that held for every `EcsSource` world before VER-30.

Still open:
- (Done by batch43-ruling-b.md D1.) The ECS build spec's ECS-26 Built paragraph still says VER-30 is filed and the checker gives no ECS world a job system; that is the ECS owner's file, left unchanged.
- A divergence in the `Threads` mode is a race, so a racy dependence may pass a given run; the `Shuffle` mode is the reproducible check.

Person check:
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch43-ruling-b.md P6. That `Threads` is the right default and replacing a build's pool is acceptable (callers in this repository: only `euc_verify`'s own tests).
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The MCP board was not updated (the `eucalyptus` MCP server does not connect in this container).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (determinism); [ecs.md](../../modules/core/ecs.md) (deterministic mode).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-b.md` row 5; record `reviews/done-sweep/VER-30.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d and 1ba55f37, docs-only since). Every dependency is `done`.

### VER-31 Browser smoke in headless Chromium

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | BUILD-30 | done |

**Goal.** `cargo run -p xtask -- web --smoke <shot.png>` opens the built folder in headless
Chromium, waits for the game's first frames, presses a key, saves a screenshot and fails on any
console error, page error or panic message. `xtask ci` runs it on the engine's own 2D web fixture.
As with cargo-deny, a missing Chromium, `wasm-bindgen-cli` or wasm32 target fails the step unless
`--allow-missing chromium` is given, and then the last line names the skip. The first run of the starter in headless Chromium (2026-11-27, WebGL2 on
SwiftShader) is the baseline: it drew and walked, and logged only the autoplay warning AUD-19
removes.

**Read first.** BUILD-30; `docs/game-engine/web-play.md` ("Checking it").

**Change.** `engine/xtask/src/web.rs` (smoke), `engine/ci/pre-merge.ron` (the step), a minimal
2D fixture game under `engine/xtask/fixtures/web_2d/` that draws a known pattern.

**Steps.** Drive Chromium through its DevTools protocol (`--headless --remote-debugging-pipe`),
with no Node dependency; find it from `CHROME`, then `chromium`/`google-chrome` on `PATH`, then
Playwright's `/opt/pw-browsers/chromium*`. Run with `--use-angle=swiftshader` so it needs no GPU.
Pass when the canvas is not one flat colour and no console message is an error.

**Tests.** The fixture's screenshot compares with a golden by FLIP (`euc_verify`) at the
renderer's usual threshold; a fixture build that panics on start fails the smoke with the panic
text.

**Settings.** none.

**Done when.** `cargo run -p xtask -- web --smoke` passes in a cloud container; `xtask ci` runs it
or prints the skip.

**Review.** The step never downloads a browser; a skip happens only with `--allow-missing
chromium` and is named on the last line.

**Built (review).** `xtask web --smoke [shot.png]` with no game builds the fixture
`engine/xtask/fixtures/web_2d` (`web_smoke_2d`, a workspace member, `side = "client"`, `ships =
false`: four flat quadrants and a marker that turns from red to green when the right arrow
reaches the game; nothing moves with time and it loads no content) into
`<target>/web-smoke/site`; with `--manifest-path` and `--out` it smokes that game instead.
`engine/xtask/src/cdp.rs` drives Chromium with std alone. One deviation from the Steps: it uses
`--remote-debugging-port=0` (the port read from Chromium's stderr) and a loopback WebSocket rather
than `--remote-debugging-pipe`, because a pipe needs file descriptors 3 and 4 in the child, which
std cannot set without `unsafe`, and xtask forbids `unsafe`. Chromium is found from `CHROME`,
`PATH`, Playwright's folders (`/opt/pw-browsers`, `~/.cache/ms-playwright`,
`%LOCALAPPDATA%\ms-playwright`), then Chrome's install folder, and runs `--headless=new
--use-angle=swiftshader` with a throwaway profile. The smoke waits for the module to start and 30
frames (60 s limit), presses and releases the right arrow, saves the screenshot and fails on a
console error, an uncaught exception or an error log entry, a flat page, or a marker that is not
green; warnings are printed. `xtask ci` runs it as `browser smoke`, and a missing Chromium, wasm32
target, clang or `wasm-bindgen-cli` fails the step unless `--allow-missing chromium` (named on the
last line). The page server now answers each connection on its own thread with a 10 s idle limit
(a browser's preconnect held up the page's requests), and the page carries an empty inline icon so
Chrome asks for no `favicon.ico`. Tests: `web::tests::a_panic_on_start_fails_the_smoke_with_its_text`
(the events a panicking start leaves, classified, with the panic text in the failure; a real
panicking build is not built by a unit test), `a_flat_page_or_a_red_marker_fails_the_shot`,
`a_bare_smoke_plays_the_fixture`, `base64_decodes_what_devtools_sends`,
`the_wait_script_reports_a_failed_start`, `the_server_sends_wasm_as_application_wasm` (now with an
idle connection open), and `cdp::tests::the_devtools_line_names_the_port`,
`frames_round_trip_through_a_loopback_socket`,
`a_reply_on_a_connection_left_open_is_read_by_its_length`. Run on Windows with Playwright's
Chromium 1248: `web smoke ok`, marker green, warnings only the AudioContext autoplay one (AUD-19)
and SwiftShader's "GPU stall due to ReadPixels". Provisional on: BUILD-30, PLAT-24.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): filed as VER-36 (the ruling's VER-35; renumbered because main took VER-35), reviews/done-sweep/batch30-ruling.md F1. Approve the fixture's golden (`xtask/fixtures/web_2d/golden.png`, from
  `<target>/web-smoke/shot.png`); until then the FLIP comparison is skipped and says so.
- Person check (delegated, Decision Maker, 2026-11-28): met, the qa-lead sign-off below, reviews/done-sweep/batch30-ruling.md P3. The qa-lead approves the new `browser smoke` step in `engine/ci/pre-merge.ron`
  (a protected path).

QA-lead sign-off (delegated, Decision Maker, 2026-11-28, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/ci/pre-merge.ron` `browser smoke` (9ea294f9, #773), approved, reviews/done-sweep/retro-VER-31.md.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 3; filing: VER-36 (the ruling's VER-35), the smoke's golden under `goldens/` (F1); record `reviews/done-sweep/VER-31.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### VER-32 The 3D slice in headless Chromium on WebGPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | RHI-35, IO-17, VER-31, REND-47, REND-48, GEOM-28, MAT-24, CHAR-24, VER-42 | done |

**Scope.** The browser smoke runs a 3D fixture scene (lit meshes, a skinned character, post) on
WebGPU in headless Chromium, compares a screenshot with its golden and reports frame time;
nightly, not pre-merge. Headless Chromium gives no WebGPU adapter by default: it runs with
`--enable-unsafe-webgpu` and SwiftShader's fallback adapter (`--use-webgpu-adapter=swiftshader`
or its current equivalent), whose limits are tighter than a desktop GPU's, so its goldens are
kept apart from the native lavapipe goldens. The RHI-35 audit's fix WPs are its dependencies,
and VER-42's allow-list must be empty when it starts. Before it runs, `xtask web-storage --full`
passes at its head (`reviews/p4w-ver42-budget-ruling.md` §3), so the subset the pre-merge step runs
still creates every pipeline.

The golden moved to VER-49 (`reviews/ver32-webgpu-bug-ruling.md`); bright regions are known bad until POST-30.

**Built.** `xtask/fixtures/web_3d` (`web_smoke_3d`): ground, a red box, a blue sphere with a highlight, a pale green box and a skinned two-joint bar bent at its middle joint under an 80 000 lux sun, on the `deferred` pipeline at 640×360 with a fixed camera. Once the renderer's pipelines are ready it draws 40 settle frames, checks its own frame (VER-40) at seven named points, times 30 frames and logs its validation errors; it logs progress every 10 frames before the check. `xtask web-3d [--out <dir>] [shot.png]` builds it for wasm32 and plays it on WebGPU in headless Chromium: each point is judged against `NATIVE_COLOURS`, the same frame natively on lavapipe within 8 (`tests/scene.rs` keeps the table true), with the known-bad ratchet (`KNOWN_BAD`: a listed point is reported, a listed point that comes out right fails with "remove the ... known-bad entry", any other wrong point fails); frame times are reported with the adapter and not gated; the page must settle within 420 s ("pipelines did not settle", naming the frame reached and the last frame time) and finish within 300 s more; a drawn screenshot must match the page's readback within 2 at the points judged right; the last line says the golden comparison is skipped and names VER-49 and any known-bad point. The tables live in `src/table.rs`, which `xtask` includes. Its own `ci/nightly.ron` step, "web smoke 3d", has a 20-minute limit (qa-lead sign-off: `reviews/ver32-protected-signoff.md`; an xtask test keeps settle, frames, launch and a 5-minute build inside it); `xtask ci` fails it when the browser's tools are missing unless `--allow-missing chromium`. On SwiftShader it settled in 148 to 299 s, frame time 2.9 to 3.8 s median; a cold build plus a run took 382 s (153 s of build; `ci-logs/p4w-large/ver32/web3d-cold.log`). The prerequisite cover is PR 1034. A strict `web-storage --full` ran with this change on #1020's head before #1034's cover reached it (`ci-logs/p4w-large/ver32/web-storage-full-on-1020.log`, exit 1): its one finding was the cover missing `test.paint#444270`, which #1034's cover holds with the same signature, and no pipeline was over 8 storage buffers outside the allow-list. Before VER-32 is done, one strict `--full` must exit 0 on a main commit that contains it (reviews/p4w-pr1036-review.md C4). Q4: Playwright 1.63.0's default headless (`chrome-headless-shell`) drew the WebGPU canvas, and so does xtask's own launch (`--headless=new`, ANGLE on Vulkan, Chrome for Testing 158) for both fixtures, so the stale "a screenshot of one is blank" text is corrected and no VER-50 is filed.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 13: MARK (held there on IO-17 alone, released by IO-17's marking, `reviews/done-sweep/sweep-all-a2-ruling.md` row 4); built in #1036 (`d8f65f61f`) and #1034 (`760688f94`); #1036's C4 met by the strict `web-storage --full` in `ci-logs/p4w-large/post30/web-storage-full-6d7d15d01.log` (tree `2f4a5af17`, `1a06c5b99`'s); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md).

### VER-33 Frame budget of the 3D slice in Chrome

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-32, KERN-32, MEM-18, PLAT-26, AUD-20, APIPE-38, PKG-24, VER-52 | todo |

**Scope.** A person's check on real hardware: the P3a phase game's web build in desktop Chrome on
the reference machine, with frame times, memory and load time recorded against the targets in
[web-play.md](../../web-play.md). Its result decides whether threads (KERN-33) come next, by the rule in reviews/kern33-threads-ruling.md (Q4).

**Spec.** [web-play.md](../../web-play.md) ("Targets").

Still open:
- Person check: VER-33: on the reference machine (a person names it; the player-settings reference GPU is an RTX 4070 Laptop, SET-02), on mains power, in desktop Google Chrome stable, run `cargo run -p xtask -- web-budget <the P3a phase game's web release folder>` (headed, WebGPU, canvas 1920×1080, the page's default quality; 3 cold and 3 warm runs) at a recorded engine commit and game commit. Put the report folder in `ci-logs/p4w/ver33-<machine>-<engine sha>/` and record here: the fingerprint line; first frame (cold median and warm median; bytes before first frame); frame time (median and p95 of rAF intervals, main-thread time per frame, and which limit binds); tab memory peak (renderer, and the GPU process beside it); compressed bytes in total; each against web-play.md's Targets. Also record whether bright sunlit surfaces draw right (reviews/ver32-webgpu-bug-ruling.md Q2) and, for VER-20's WPART-34 line, the largest cell's arena use if the report has it. Also record the MEM-18 N2 and PLAT-26 N2 notes, from the report (reviews/done-sweep/retro-MEM-18.md, retro-PLAT-26.md). Also run the same scene in the native client on the same machine, once with the job pool held to no workers and once with its default, and record the CPU frame time (median and p95) of each for the KERN-33 rule. Each miss files a WP. The KERN-33 input (threads or not) goes to a person (reviews/ver33-tooling-scope-ruling.md).

### VER-34 Browser and native clients in one session

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | KERN-45, REPL-47, TRAN-41, ONLN-26 | done |

**Goal.** P4w's exit: a browser client joins a dedicated-server session beside native clients. The
UDP net soak (MCP-23, `gate.net_soak_udp`) already runs a server and native bot clients as separate
processes on loopback and judges them on VER-05's budgets. This WP adds a browser client to that run,
reached through the WebTransport gateway. It judges the browser client by the same rows, plus exact
state agreement and its round trip and loss against the native clients in the same run. It is the
first real-browser run of TRAN-34, TRAN-35 and ONLN-26. Scope set by `reviews/ver34-scope-ruling.md`,
which replaces the earlier two-line Scope and sweep-all-c edit E3.

**The run.** `cargo run --release -p xtask -- soak net --transport udp --clients 3 --web-clients 1
--minutes 3 --seed 1`:
- **The server.** The `soak` scene's server child as today. It takes `net.trusted_gateways=127.0.0.13`
  through TRAN-41's `apply_session`, never by setting the field, and runs REPL-47's sampler every 60
  ticks.
- **The gateway.** `euc-webtransport-gw` with a development certificate made for this run
  (`--dev-cert localhost --dev-cert 127.0.0.1`). The certificate is ECDSA P-256 from `euc_tls`'s
  `webtransport_dev_certificate`, held in memory and never written to disk. It runs with
  `--relay-source 127.0.0.13`, `--server` set to the server's port and `--origin` set to the page's
  origin. xtask reads the SHA-256 that the gateway prints.
- **Two native clients.** Children, as today.
- **One browser client** (client index 2). A wasm32 release build of the soak's client role
  (`xtask/fixtures/web_soak`), served on loopback, connected through KERN-45's `WebNetConnect` with
  the gateway URL and hash taken from the page, and run in headless Chromium through `xtask/src/cdp.rs`.
  It speaks the UDP child protocol:
  - its stdin is one exported function, called with `Runtime.evaluate`;
  - its stdout is console lines with a fixed prefix, chunked, under the same `RecordLimits` as a UDP
    child.
- **Keys and tokens.** The host mints the browser client's connect token from the session key and
  passes it only the token. The session key never reaches the page, its URL, the served files, the
  DevTools calls, the console or a log.
- **The link.** All three clients sit behind the gate's link (50 ms each way, 2 ms jitter, 1% loss),
  each with its own seed. The browser's conditioner is on its WebTransport endpoint. Every client's
  transport therefore sees the same link model, and only the path differs.
- **Online services.** `online-accounts --dev-auth` (`tools`) on loopback, with `online.web_origins`
  set to the page's origin.

**Same state.** All three of these must hold.
1. **Exact.** Compare REPL-47 digests for every (tick, connection) that the server sampled and the
   client also holds:
   - there are 0 mismatches over the window, for every client, browser and native;
   - each client holds at least 90% of the ticks the server sampled for it;
   - a mismatch names the client, the tick and the entity count.

   "Exact" means the decoded snapshots agree, by REPL-47's comparison rule (the replication
   spec's REPL-47 status): digests compare by (tick, piece, connection); a client digest with
   fewer `entities` than the server's is incomplete (its baseline was gone), never a mismatch,
   and counts against coverage; empty pieces are left out. A world that diverges after apply is
   the convergence row's to catch (#1041 review C4).
2. **Convergence.** After the stand-still, every client's copies are within `END_STATE_M` of the
   server's, as the UDP soak judges native clients (240 ticks, extended to 300).
3. **Every native row.** The browser client is judged on every row a native client is judged on:
   - connected, synced and owning its pawn;
   - moved, turned and pushed;
   - the prediction row (NETC-28);
   - shots and verdicts, and bandwidth;
   - no detector firing, and no anti-cheat `Review` or `Restrict` finding about it.
   Rows marked `known_red` for native clients apply to it equally.

**Round trip and loss**, against the two native clients in the same run:
- **Loss.** A client's added loss is the packets its transport declared lost divided by the packets it
  sent, less the conditioner's own drops divided by the packets sent, both ways.
  - The browser's added loss is at most the native clients' largest plus 0.5 percentage points.
  - The browser socket's `inbox_dropped` is 0.
  - The gateway's dropped datagrams are 0 in both directions (F5 in the ruling).
  - The server's `relay_malformed`, `relay_peer_changed` and `relay_untrusted` are 0.
- **Round trip.** Each client's transport round-trip estimate is sampled once per measured second.
  - The browser's median is at most the native clients' largest median plus 17 ms (one 60 Hz frame).
  - The browser's p95 is at most the native clients' largest p95 plus 34 ms.
  - Both bounds are provisional: after five nightly runs, recorded in `ci-logs/`, qa-lead confirms or
    moves them. Until then they are judged as written.
- **Reported, not judged:**
  - the page's `maxDatagramSize` beside the server's `net.mtu_floor`;
  - bytes up and down per client, and the gateway's per-session counts;
  - the page's frame interval (median and p95 of `requestAnimationFrame`);
  - the CPU used by Chromium's renderer.
- **An overloaded host.** The existing host probe, with Chromium's renderer and the gateway counted in
  the session's CPU share, makes the run inconclusive (exit 2), never green and never red.

**The ONLN-26 sign-in.** Before the session opens, the browser page signs in through `FetchTransport`
against `online-accounts`, with a dev token the host mints for it, and reads its profile. The per-user
dev key never reaches the page. A failure is filed against ONLN-26 (sweep-all-c ruling Q2). A second
page, served from a port not listed in `online.web_origins`, makes the same call, and the call must
fail as a CORS refusal. Both are judged. If `euc_online`'s `tools` client half does not build for
wasm32, make it build there or stop and ask.

**Browser constraints.**
- **No drawing.** The fixture draws nothing and asks for no GPU context (neither WebGPU nor WebGL2).
  On SwiftShader the 3D slice takes about 3 s a frame (VER-32), so a client that drew it could not keep
  a 60 Hz tick. That is why VER-32 is not a dependency.
- **One thread.** The build is single-threaded wasm on stable 1.99 (`reviews/kern33-threads-ruling.md`).
  The client's tick, prediction and transport poll run on the page's thread, stepped from
  `requestAnimationFrame`. The build is a release build.
- **Chromium's flags.** `--headless=new`, `--disable-background-timer-throttling`,
  `--disable-renderer-backgrounding` and `--disable-backgrounding-occluded-windows`. Never a
  certificate-bypass or QUIC-forcing flag, as in KERN-45.

**Nightly, not pre-merge.** The run takes minutes of wall clock, starts processes and a browser, and is
not deterministic, like MCP-23's soak.
- It gets its own `ci/nightly.ron` step, "net soak web", in the shape VER-48 sets: an `Xtask([...])`
  step with `timeout_min: Some(30)`.
- That limit covers:
  - cold builds of at most 12 min (the wasm fixture, `net-soak`, the session, the gateway and
    `online-accounts`);
  - opening the session in at most 120 s (`OPEN_BUDGET_S`);
  - 180 measured seconds;
  - a settle of at most 5 s;
  - collecting the records.
- An xtask test keeps those parts inside the limit, as VER-32's test does.
- A missing Chromium, wasm32 target, clang or `wasm-bindgen-cli` fails the step unless
  `--allow-missing chromium`. It runs on Linux only, like the UDP soak (exit 2 elsewhere).
- The report is written to `engine/target/soak/net_soak_web.json` (at most 1 MB).
- `ci/nightly.ron` is protected: qa-lead signs the step.

**Change.**
- `euc_verify_scenes`: the soak's client role builds for wasm32; `process` and `udp` stay native.
- `euc_gameplay_net` (the `tools` harness): a client part on an endpoint it is given (`Net::Endpoint`).
- `euc_verify_bots` (`net_soak_udp`): the web client and its rows.
- `xtask`: the fixture, the driver, the DevTools calls, the nightly step and the timing test.
- `euc_webtransport_gw`: prints its counters when it shuts down, if KERN-45 has not added this.
- Nothing else changes in transport, replication, netcode, online or the client. A defect the run
  finds goes to a WP of its own.
- It may land in two PRs: (1) the browser client in the soak with the state rows; (2) the round-trip
  and loss rows, the sign-in and the nightly step.

**Tests.**
- **The judge, on recorded rows:**
  - a digest mismatch fails and names the client and the tick;
  - coverage below 90% fails;
  - the round-trip and loss rules each fail when broken;
  - a non-zero relay counter fails;
  - an overloaded host gives exit 2.
- **The key.** A test on the driver's outputs shows that the session key appears nowhere the page or a
  log can see.
- **The time limit.** The step's parts fit inside its limit.
- **A fault run.** A run with REPL-47's test fault on the browser client fails on the digest row. It is
  kept as PR evidence.

**Done when.**
- Two runs in a row pass in the container, and the fault run fails as expected; logs are in
  `ci-logs/p4w/ver34/`.
- qa-lead has signed the nightly step.
- `cargo run -p xtask -- ci` passes.

**Docs.** The verification spec's Implementation status and its network soak section; `web-play.md`
"Checking it"; `docs/games.md`, which says how to run a mixed session locally; `progress.md`.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (net soak);
[web-play.md](../../web-play.md) ("Online").

**Built, part 1 (the browser client in the soak and the same-state rows).** `cargo run --release
-p xtask -- soak net --transport udp --clients 3 --web-clients 1 --minutes 3 --seed 1` runs the
UDP soak with its last `--web-clients` clients in headless Chromium. Part 2 is still to do: the
round-trip and loss rows, the gateway's and the browser socket's counters, the ONLN-26 sign-in,
the nightly step with its timing test, and the key test on a whole run's outputs. Part 2 below
builds them, with the #1044 review's C5 to C7.
- **Start lines** (`euc_verify_scenes::udp`). For a browser client, the host mints a connect token
  with `harness::udp_token` and writes it, as hex, in place of the key. A native child refuses a
  line without a key, the browser child refuses a line with one, and a token on a server's line
  is refused. A unit test checks that the key is absent from a browser client's line. When
  browser clients exist, the server's line names the gateway, `GATEWAY_SOURCE` (127.0.0.13). The
  server child turns it into `net.trusted_gateways` in a `SessionValues` checked against the
  transport's catalogue. `ServerPart::build_with_session` then applies it with
  `EndpointDesc::apply_session`.
- **The browser child** (`xtask web-soak-child`, `xtask/src/web_soak.rs`). The host starts one
  per browser client through `process::WebLauncher`, which `xtask soak net` passes in
  `EUC_WEB_CHILD`. Each child:
  - runs its own gateway with a development certificate, `--relay-source 127.0.0.13` and the
    page's origin;
  - copies the page into a folder of its own and writes the gateway metas;
  - opens Chromium with KERN-45's launch plus `--disable-background-timer-throttling`,
    `--disable-renderer-backgrounding` and `--disable-backgrounding-occluded-windows`, and
    refuses a bypass switch;
  - navigates with the start line in the URL fragment;
  - answers with `globalThis.eucSoakFirst`, then relays each call line to
    `globalThis.eucSoakCall` through `Runtime.evaluate`.
- **The page** (`xtask/fixtures/web_soak`). A release wasm32 build with debug assertions, as
  KERN-45's page, so the certificate hash is honoured, and with this tree's
  `EUC_BUILD_IDENTITY`. It opens `WebNetConnect` on `ClientPart::endpoint_desc` with the client's
  conditioner, and builds the client with `ClientPart::build_on` on `NetClock::Wall`. It answers
  `status`, `soak_begin`, `soak_end`, `soak_idle`, `soak_feet` and `soak_records`.
- **One client half.** The 60 Hz pace and catch-up, the settle, the status fields, the trimming
  of per-tick records and the client's soak calls moved from `euc_engine_mcp`'s `net_udp` to
  `euc_verify_scenes::udp_client`, which both kinds of client run. The link model (`LinkArgs`,
  `link_seed`) moved to `euc_verify_scenes::link`, so the browser's conditioner is built by the
  same code as a native client's.
- **Same state.** Each side's soak record carries its REPL-47 digests, sampled every 60 ticks
  and drained every tick while measuring, keyed by (tick, piece), so a piece decoded a frame
  after its tick's first is still taken (#1044 review C3). `compare_digests` applies REPL-47's
  comparison rule, and the `same_state` row fails on any mismatch or on coverage under 90%. The
  row names the client, the tick and both entity counts. A browser client's row is marked
  `browser`, and every native row judges it. The row applies to every UDP soak run, so the
  nightly `gate.net_soak_udp` (16 native clients) is judged on it too (#1044 review C2).
- **Stopping a browser client** (#1044 review C1). Its child runs in a process group of its own.
  To stop it, the host closes its stdin and gives it `WEB_CHILD_GRACE` (30 s) to stop its
  browser and gateway and print their last lines, then kills the whole group, so nothing it
  started outlives the run.
- **The fault run.** `--web-fault` builds the page with `test-faults`. At `soak_begin`, it flips
  the digest of the first sampled tick at least 600 ticks after the script starts.
- **Evidence.** The logs and reports are in the project's `ci-logs/p4w/ver34/`, not the
  repository (#1041 review C1). Two runs of the command above at e5631ea03 passed. They
  compared 534 and 538 digests with 0 mismatches, 0 incomplete and at least 98.3% coverage.
  The browser client's round trip was 122 and 117 ms beside the native clients' 116 to 127
  ms, and every client's shots were all judged. The fault run (2 clients, 1 in the browser,
  60 s) failed on `same_state` alone, naming client 1 at tick 900. After the #1044 review's
  fixes, at 99ee2a1b3, the command above passed again (533 digests compared, 0 mismatches) and
  left no browser, gateway or child running, and the gateway printed its counters as it stopped;
  `gate.net_soak_udp`'s own profile (16 native clients, 10 minutes) passed with 9,487 digests
  compared, 0 mismatches and at least 96.3% coverage.
- **Deviations.**
  - Answers come back as `Runtime.evaluate`'s return value, not as chunked console lines. The
    host reads them from the child's stdout under the same `RecordLimits`.
  - The page steps from a 4 ms page timer with the native catch-up, not from
    `requestAnimationFrame`. Part 2 reports the frame interval.
  - The harness's entry point is `ClientPart::endpoint_desc` plus `ClientPart::build_on`, not a
    `Net::Endpoint` variant.
  - Each browser client had a gateway of its own in part 1; part 2 shares one (below).

**Built, part 2 (round trip and loss, the sign-in, the key check and the nightly step).**
- **Round trip and loss** (`net_soak_udp::browser_faults`). Each client's record carries its
  transport's smoothed round trip once per measured second, its packets sent and declared lost,
  and its conditioner's drops each way (`records::link_dropped`). `LinkRow` turns them into the
  round trip's median and p95 and the added loss each way. A browser client fails `browser_loss`
  when its added loss is over the native clients' largest plus 0.5 points, or its socket's
  `inbox_dropped` is not 0; and the run fails it when the shared gateway's `datagrams_dropped`
  or `datagrams_shed` (its per-address budget, #1046 review C2) is not 0, or it printed no
  counters. It fails `browser_rtt` when its median is over the native clients' largest plus
  17 ms, or its p95 over theirs plus 34 ms. The three bounds are settings,
  `verify.soak_udp.browser_loss_slack_pct`, `browser_rtt_p50_slack_ms` and
  `browser_rtt_p95_slack_ms` in `verification.settings.ron` (#1046 review C4), read into
  `BrowserBounds` and recorded in the report's `config.browser_bounds`. No row passes for want
  of numbers (#1046 review C3): a run with browser clients and no native one (`--web-clients`
  equal to `--clients`) fails both rows, a client (browser or native) with a round trip on
  under 90% of the measured seconds fails `browser_rtt`, and a client that sent no packets or
  was sent none fails `browser_loss`. The server record carries the endpoint's
  relay counters, and `relay` fails on any untrusted, malformed or peer-changed frame.
- **One gateway** (#1044 review C6). Once the server has its port, the host
  (`euc_verify_scenes::gateway`) picks a loopback port for each browser client's page and
  starts one `euc-webtransport-gw` for them all, with an `--origin` per page, in a process
  group of its own. Each child serves its page on its port and pins the gateway's hash, so the
  browser clients share the gateway's load and its per-address limits, as players behind one
  address do. After the window the host stops it, reports its counters and writes its log beside
  the transcripts for the key check.
- **Reported.** The page's `web_stats` answer gives `maxDatagramSize`, the inbox drops, the
  frame interval's median and p95 from a `requestAnimationFrame` loop that records while the
  soak measures, each step's time on the page's thread (only callbacks that ran a tick count,
  #1046 review note), the page's visibility and focus, and
  its pace. The child adds the renderers' CPU over the window, from `/proc`. The summary prints
  a line per client, with the loss counts behind the percentages, and the gateway's counters.
- **Host figures** (#1044 review C7). The host probe's CPU share and the children's peak RSS
  count every process descended from `net-soak`, so Chromium, the services and the gateway are
  in both.
- **A floor on sampling** (#1044 review C7). `same_state` also fails when the server sampled
  digests for a client on fewer than 90% of the run's sampling ticks (one every
  `DIGEST_EVERY_TICKS`), so coverage is never measured against a hollow sample.
- **The pace** (#1044 review C5). The page can step from `requestAnimationFrame`
  (`#...&pace=raf`), as a game's page does, but the soak paces it from its 4 ms timer, because
  headless Chromium in the container gives the page 15 frames a second (66.6 ms) while a
  session runs. The same page with no session gets 60 Hz, in a launch identical to the child's
  and in Playwright, visible and focused, and `--disable-gpu-vsync`, `--disable-frame-rate-limit`
  and `--disable-gpu-compositing` change nothing. The page's own work is not the cause: over 40 s
  paced from frames a step took 2.6 ms at the median, 4.0 ms at p95 and 7.7 ms at most, about 5%
  of the thread, yet the client ran four ticks a frame and its round trip's median was 169 ms
  beside a native client's 127, failing `browser_rtt` and stability. Paced from the timer, its
  median was 113 ms beside 116 ms. The frame interval and the step times are reported in every
  run, and the summary warns (never fails) when a timer-paced page's frames come under 20 ms, so
  the switch is noticed. Finding the cap is VER-56 (P4m), as the review's C5 ruling filed it.
- **The ONLN-26 sign-in.** Each browser client's child starts `online-accounts --dev-auth` (a
  `tools` build) on loopback with a dev key, session keys and a settings file made for the run
  in a folder of its own, outside the served site, with `online.web_origins` set to the page's
  origin alone. It mints the page's dev sign-in token itself. It first opens the page from a
  second loopback port with only `#signin=<port>.<token>`, and the page's sign-in through
  `FetchTransport` must fail as `fetch failed`: the browser's CORS refusal. It then opens the
  page from its own origin with the start line and the sign-in. The page signs in, reads its
  profile, and only then opens the session. `signin` fails unless the sign-in succeeded with the
  profile under the same name, and the call from the second origin was refused.
- **The key** (#1046 review C5). The check looks for the session key's bytes and its hex in
  either case (`udp::KeyCheck`) in exactly these:
  - each browser client's transcript, which its child writes as it goes: the start line, the
    page it served, every URL and script it gave the page, every answer, and the page's
    console and errors;
  - the shared gateway's log, everything it printed;
  - the step's log: `xtask soak net` copies net-soak's stdout and stderr, and so the server's,
    the native clients' and the browser clients' children's stderr (the services' log lines
    among them, which each child prints as it stops them), into a file as it prints them
    (`EUC_STEP_LOG`), and the check reads it once every child has stopped;
  - the report.

  It does not read the services' own files, the browser's profile or cache, or the summary
  lines net-soak prints after the check. `key` fails on a missing or empty transcript or step
  log, a run given no step log, or any match. The transcripts and the step log are deleted
  after the run. The child replaces the dev sign-in token with `<sign-in token>` in the
  console and services' lines it prints, since Chromium's CORS error quotes the page's URL
  (#1046 review note).
- **Nightly.** `ci/nightly.ron` has the step "net soak web" (`soak net --transport udp
  --clients 3 --web-clients 1 --minutes 3 --seed 1`: 2 native clients and 1 in the browser,
  30 minutes), signed off in reviews/ver34-pr1046-review.md. A test in `net_soak_udp`
  keeps 12 minutes of builds and the run's own deadline inside the limit. `xtask ci` treats the
  step as a browser step, so a missing Chromium fails it unless `--allow-missing chromium`. The
  report goes to `engine/target/soak/net_soak_web.json`.
- **Deviations.**
  - `euc_transport` and `euc_client` gain one read-only accessor each, the WebTransport
    socket's inbox drops (`WebTransportIo::inbox_drops`, `WebNetConnect::inbox_drops`), which
    the row needs and nothing had exposed. Nothing else changes in either.
  - The CORS check runs in the same browser tab before the session page, from a second loopback
    port the child serves, rather than in a second page beside it.
  - Added loss on one host's loopback comes out at exactly 0: each side's declared losses equal
    its conditioner's drops. The counts are reported beside the percentages.
  - The page steps from a timer, not `requestAnimationFrame`, for the reason under "The pace".
- **Evidence.** The logs and reports are in the project's `ci-logs/p4w/ver34/` (`p2-*-de4ccbcf6`),
  not the repository. At de4ccbcf6 the nightly step's command (3 clients, 2 native and 1 in the
  browser, 3 minutes, seed 1) passed twice, comparing 537 and 535 digests with 0 mismatches and
  at least 98.3% coverage. The browser client signed in, the unlisted origin's sign-in was
  refused, no transcript, gateway log or report held the session key, the shared gateway
  dropped 0 datagrams, the page's inbox dropped 0, and the browser's round trip (p50 112.6 ms)
  sat beside the native clients' (116 and 128 ms). 4 clients, 2 native and 2 in the
  browser, behind the one gateway passed for 3 minutes (715 digests compared, 0 mismatches, 0 gateway drops). The
  fault run (2 clients, 1 in the browser, 60 s) failed on `same_state` alone, naming client 1
  at tick 960. No browser, gateway, services or child was left after any run. The targeted
  gate (fmt, clippy native and wasm, the session tools', engine tools', transport, client,
  build and xtask tests, and the deps, server, settings, plan, lockfile, feature-test and
  test-hook checks) passed at the same head. After the #1046 review's conditions, at 3d9b48da1
  (`p2-*-3d9b48da1`), the same targeted gate, with `euc_gameplay_net`'s tests, passed, and the
  nightly command passed again: 534 digests compared, 0 mismatches, at least 97.8% coverage,
  180 round-trip samples for every client, the gateway's drops and sheds 0, and no key in the
  transcript, the gateway's log, the step log or the report, with the sign-in token printed as
  `<sign-in token>`. Nothing was left running. The fault and two-browser runs at de4ccbcf6
  stand, as the review allows.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 4: MARK WITH FILING (VER-61, as VER-57 in the ruling: qa-lead's reading of the provisional browser bounds after five nightly runs); built in #1044 (`577bc1413`) and #1046 (`1068b6fb9`), under `reviews/ver34-scope-ruling.md`, reviewed in `reviews/ver34-pr1044-review.md` and `reviews/ver34-pr1046-review.md` (their conditions met); the nightly step "net soak web" signed in the #1046 review (qa-lead, delegated); its runs in `ci-logs/p4w/ver34/`; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### VER-35 Tests never share a scratch folder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** No two tests share a folder on disk, so a test never fails because another test,
or another run of its binary, deleted or wrote its files. TERR-32's pre-merge run failed once on
`euc_world_render/tests/baked_lighting.rs::cook_to_runtime_round_trip` and passed alone three
times of three: its cook made its cache under `temp_dir()/euc-baked-stream-cache1-<pid>`, the
same folder for every test in the binary that cooks on one worker, and each cook deleted it
when done, so one test's clean-up removed another's cache mid-bake. Every test gets its folder
from one helper that never returns a folder twice, and `xtask check-deps` refuses the shapes
that share one, so the class does not come back. Flaky tests cost every agent's CI run hours
and erode trust in the gate.

**Read first.** Module spec: design decision VER-D1 (`euc_verify_harness` is a dev-dependency
any crate at any layer may take), "Testing and acceptance criteria", "Known traps for agents";
module rule 4 below (`#![forbid(unsafe_code)]`). `euc_verify_harness/src/lib.rs` and
`bench.rs` (the shape of a harness helper), `xtask/src/bench_guard.rs` (VER-26: a source check
run by `check-deps`, with its workspace test), `check_deps` in `xtask/src/main.rs`. The failing
file `euc_world_render/tests/baked_lighting.rs` (`scratch`, `cook`). Build README rule 11.

**Change.**
- `euc_verify_harness`: new `src/scratch.rs` (exported from `lib.rs`), `tests/scratch.rs`.
- `xtask`: new `src/scratch_guard.rs`, one more check in `check_deps` in `src/main.rs`.
- The tests the check finds in crates this WP may edit: `euc_world_render/tests/baked_lighting.rs`,
  `euc_gameplay/tests/framework.rs`, `euc_script/tests/plugin_allocator.rs`,
  `euc_script_bindgen/tests/bindgen.rs`, each crate taking `euc_verify_harness` as a
  dev-dependency without default features.
- Not changed: networking, online, packaging, kernel, ECS, physics, MCP and web crates, which
  another agent holds. Their sites are named in the check's allow-list as owner-to-fix and
  listed under Still open.

**API.**

```rust
// euc_verify_harness::scratch, re-exported at the crate root.
pub const KEEP_SCRATCH_ENV: &str = "EUC_VERIFY_KEEP_SCRATCH";
pub const SCRATCH_PARENT: &str = "euc-scratch";
pub struct ScratchDir { /* path, keep */ }
pub fn scratch_dir(name: &str) -> ScratchDir;                   // under temp_dir()/euc-scratch
pub fn scratch_dir_in(parent: &Path, name: &str) -> ScratchDir; // e.g. CARGO_TARGET_TMPDIR
impl ScratchDir {
    pub fn path(&self) -> &Path;
    pub fn keep(self) -> PathBuf;                               // leave it on disk
}
impl Deref<Target = Path> for ScratchDir {}
impl AsRef<Path> for ScratchDir {}
impl Drop for ScratchDir {}                                     // removes it, best effort

// xtask/src/scratch_guard.rs
pub const ALLOWED: &[(&str, &str, &str, &str)];                 // (path, rule, fn, why)
pub fn check_scratch_paths(engine: &Path) -> Result<usize, String>;
pub fn check_file(path: &str, text: &str) -> Vec<Finding>;
```

**Steps.**
1. The helper. `scratch_dir(name)` makes `<parent>/<name>-<pid>-<n>`, `n` a process-wide
   counter, with one `create_dir`, which fails when the folder exists; on `AlreadyExists` (left
   by an earlier process with the same id) it takes the next `n`. So no two calls, in one
   process or two, get one folder. The name is cut to 48 characters of `[A-Za-z0-9_.-]`, so
   `mod::test` or `../x` stays one folder under the parent. Drop removes the folder and all in
   it; `EUC_VERIFY_KEEP_SCRATCH=1` keeps them for a look after a run. It needs nothing beyond
   `std`, so crates below the ECS take it with `default-features = false`.
2. Fix `baked_lighting.rs`: `cook` makes its cache with `scratch_dir`, keeps it until its bake
   and payloads are done, and drops it (the runner first). The per-process `scratch` helper goes.
3. The check, `xtask/src/scratch_guard.rs`, run by `check-deps` (the ci "layer check" step) over
   every `.rs` under `engine/crates` and `engine/xtask`. A root is `temp_dir()` or
   `env!("CARGO_TARGET_TMPDIR")`. Three rules:
   - **fixed**: a statement that joins a root with a string literal and has no process id or
     per-call number in it.
   - **tmp**: a `"/tmp/…"` or `"/var/tmp/…"` literal outside a comment.
   - **shared**: in test code (a file under `tests/` or `benches/`, `tests.rs`, `*_tests.rs`, or
     after the file's first `#[cfg(test)]`), a function that is not a test, builds a folder
     under a root, and has no per-call token (`fetch_add`, `scratch_dir`, a thread id, clock
     nanoseconds, or `get_or_init` for a folder made once per process on purpose). The check
     follows its callers, through helpers up to six deep, to the tests that reach it, with what
     each passes for the parameters the function uses from the root's line on: literals, a
     helper's own parameters and `format!` of them are followed. It fails when two different
     tests reach it with the same name, or when a test reaches it with a name made in a helper
     from something it cannot follow. Associated functions (`Project::new("x")`) are followed
     through `Type::name(` and `Self::name(`.
4. The allow-list (`ALLOWED`) names each passed site by path, rule and enclosing function, with
   why; an entry that matches nothing fails the check, so it shrinks as owners fix theirs.
5. Sweep: fix what the check finds in crates this WP may edit; allow-list the rest as owner to
   fix, and list them under Still open.

**Tests.** `euc_verify_harness/tests/scratch.rs`:
`calls_on_many_threads_never_share_a_folder` (32 threads × 16 calls with one name, all distinct,
each fresh), `a_scratch_folder_and_its_files_go_when_it_drops`, `a_kept_folder_stays`,
`a_folder_left_by_an_earlier_process_is_never_reused` (199 folders pre-made at the next numbers,
each with a file, none reused or touched), `a_name_with_separators_stays_one_folder_under_the_parent`;
the unit test `names_become_folder_names`. `xtask` `scratch_guard::tests`:
`a_fixed_name_under_the_temporary_folder_is_found`, `a_per_process_folder_two_tests_reach_is_found`
(TERR-32's shape: a helper reached through `cook(1)` by two tests), `distinct_names_and_per_call_folders_pass`
(distinct literals, a name passed through `format!`, a counter, `get_or_init`, a loop variable),
`a_fixed_helper_two_tests_call_and_a_name_it_cannot_follow_are_found` (in a `#[cfg(test)]`
module, with an `#[euc_test]`), and `the_workspace_has_no_shared_scratch_folder`.

**Settings.** None. `EUC_VERIFY_KEEP_SCRATCH` is a test-run switch beside the harness's
`EUC_VERIFY_TEST_LOG`, not a module setting.

**Done when.** From `engine/`: `cargo test -p euc_verify_harness`, `cargo test -p xtask scratch_guard`,
`cargo run -p xtask -- check-deps` (prints `scratch path check ok`); the fixed test files pass
alone and in a loop of parallel runs (each binary run many times, several processes at once,
`--test-threads=16`), with the numbers recorded here; `cargo run -p xtask -- ci`.

**Review.** A reviewer checks that the old `baked_lighting.rs` is refused by the check (its
shape is the `a_per_process_folder_two_tests_reach_is_found` text), that every `ALLOWED` entry is
either a string never opened or a site in another owner's crate listed under Still open, and
that the check stays fast (it reads the workspace in about 0.3 s in a debug build).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (VER-D1, testing).

**Built.**
- **Provisional on:** the check being text, not a parser (like VER-26's bench guard). It follows
  literals, a helper's own parameters and `format!` of them; anything else a helper builds a name
  from is refused as unknown, which errs toward a false finding that goes in `ALLOWED` with why.
- **The cause, confirmed.** TERR-32's failure is the shared cache: the old test binary, run 60
  times with 4 processes at once and `--test-threads=16` on a 4-core container, failed 5 times
  (`cook_to_runtime_round_trip` twice, `cells_load_and_unload_their_keys`,
  `lookup_at_cell_borders`, `the_cook_is_the_same_bytes_on_any_worker_count`), each with
  `Step(Ddc(Io { path: "/tmp/euc-baked-stream-cache1-<pid>/entries/…", reason: "No such file or
  directory" }))` at the bake's `unwrap`; an earlier 60 runs, 3 at once beside a build, failed 4
  times. Every one of the four tests that cook on one worker shared that folder.
- **Loops after the fix** (same container, 4 processes at once, `--test-threads=16` each):
  `baked_lighting` 100 of 100; `euc_gameplay` `framework` 200 of 200; `euc_script`
  `plugin_allocator` 200 of 200; `euc_script_bindgen` `bindgen` 100 of 100;
  `euc_verify_harness` `scratch` 200 of 200.
- **Choices.** One helper in the harness rather than `tempfile`: no new crate, it needs only
  `std`, so any crate at any layer takes it without default features (VER-D1). The folder name
  carries the test's name so a kept folder (`EUC_VERIFY_KEEP_SCRATCH=1`) is easy to find, and
  uniqueness comes from `create_dir` refusing an existing folder, not from the name. The check
  runs in `check-deps` beside the bench guard, so it is in every ci run and costs about 0.3 s.
  A per-process folder one test uses, or that tests reach with distinct names, is left alone:
  it is not shared, and rewriting some 200 such helpers across other owners' crates would be
  churn without a race. An allow-list entry that matches nothing fails the check, so it only
  shrinks.
- **Swept.** The check over the workspace found, in crates this WP may edit, the four tests
  fixed above (`baked_lighting.rs` with the race; `framework.rs` and `bindgen.rs`, fixed folders
  under `CARGO_TARGET_TMPDIR` that two runs of the binary at once share; `plugin_allocator.rs`, a
  fixed path the test expects to be missing). `euc_platform`'s crash test's shared library
  folder is made once per process (`get_or_init`) and passes as such.
- **Still open** (other owners' crates, on the check's allow-list as "owner to fix"):
  - MCP: `euc_engine_mcp/tests/kernel.rs`:204 and `tests/physics.rs`:134 open the engine
    registry on one fixed temp folder (`euc_engine_mcp_kernel_namespaces`,
    `euc_engine_mcp_physics_namespaces`), shared by every run at once. `tests/process.rs`:55 is
    a deliberate fixed parent of per-process folders that it sweeps, allowed as such.
  - Online: `euc_online/tests/agones.rs`:162 `no_token()`, a per-process path six tests expect to
    be missing (never written; low risk).
  - Packaging: `euc_package/src/settings.rs`:126, a fixed path the test expects to be missing.
  - Networking, not a scratch folder and not edited: `euc_online_svc/tests/beacon_bin.rs`
    sometimes gets "0 pongs" under load; a timing flake for its owner.
- (Delegated, Decision Maker, 2026-12-08: the ALLOWED entries approved and the check's home in check-deps accepted, batch43-ruling-a A9; the board line is moot.) **Person check:** the allow-list entries and their reasons in `xtask/src/scratch_guard.rs`;
  that a text check in `check-deps` is the right home (it is not a layer rule, but it rides the
  ci "layer check" step as VER-26's does). The `eucalyptus` MCP server did not connect, so the
  board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A9, #829 (`562adc66`) retro read on main; `scratch_guard` in `ci-logs/sweep2/extra-b43.log` L32–40; the parallel loops are the Built paragraph's; record `reviews/done-sweep/VER-35.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). It has no dependencies.

### VER-36 The browser smoke's golden

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | VER-31, RHI-34 | done |

**Goal.** Filed by the VER-31 done ruling (`reviews/done-sweep/batch30-ruling.md` Q2 and F1; `reviews/done-sweep/retro-VER-31.md`
S1). Run the browser smoke on the gate host. The qa-lead approves `shot.png`. Store it under
`goldens/` (for example `goldens/web/web_2d.png`) and point `FIXTURE_GOLDEN` there. Once that
path is recorded, a missing golden fails the step. Record the FLIP threshold across Chromium
versions. Carries VER-31's and IO-16's golden checks.

**Tests.** The smoke compares against the stored golden; with the golden missing, the step fails
and names the path.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md), VER-31, IO-16.

**Built.**
- The smoke ran on this ci host (a cloud container: SwiftShader's WebGL2 on ANGLE's Vulkan
  backend, Google Chrome for Testing 158.0.8127.88, headless): its WebGL2 shot matches the
  existing golden exactly (FLIP mean 0, p99 0, max 0, at 960 × 340), so the golden's pixels are
  unchanged and only its place moves.
- The golden moves from `engine/xtask/fixtures/web_2d/golden.png` to the protected
  `goldens/web/web_2d.png` (qa-lead), and `FIXTURE_GOLDEN` points there (from the engine folder,
  `../goldens/web/web_2d.png`); `engine/asset-allowlist.ron`'s entry follows it.
- A missing golden now fails the step, naming its path and the shot a person would approve
  (`web::golden_present`). Tests in `xtask` `web.rs`: `a_missing_golden_fails_and_names_its_path`
  and `the_fixture_golden_is_in_the_protected_goldens`.
- The FLIP threshold stays the verify settings' default (mean 0.01, p99 0.10). Across Chromium
  versions on record: mean 0 here on Chrome 158; mean 0 at REND-48's ci
  (`ci-logs/p4w/rend48-ci-f5962730.log`). Only one Chromium build is installed here, so no
  second version was run.

Person check, met: the qa-lead (delegated) approved `goldens/web/web_2d.png` in `reviews/p4w-pr1020-review.md` ("Golden approvals"); it is byte-identical to the old fixture golden.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch-p4w-1020-ruling.md` row 7: MARK; built in #1020 (`180c614bf`, squash tree = the restamped head `86637805`'s), reviewed in `reviews/p4w-pr1020-review.md` (its conditions met); `goldens/web/web_2d.png` approved (qa-lead, delegated) there; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", not resumed, cargo deny run) with the rule (d) restamps at `223b092b` and `86637805` (`ci-logs/p4w/batch-restamp-223b092b.log`, `ci-logs/p4w/batch-restamp2-86637805-web-storage.log`). Every dependency is `done`.


### VER-40 The page checks its own pixels on WebGPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | RHI-34 | done |

**Goal.** Filed by the RHI-34 smoke ruling (`reviews/p4w-rhi34-smoke-ruling.md` F-A). Headless
Chromium does not composite a WebGPU canvas, so RHI-34's WebGPU smoke run cannot judge its
screenshot's pixels. The client's page path gets a frame check: the final colour target is copied
in the frame's own submit (a canvas configured with `COPY_SRC`, or a copy before present), read
back through `read_texture_async` on a later frame, and the colours at the fixture's marker and
quadrant points are logged. The smoke then judges those colours on both backends, and on WebGL2
checks them against the screenshot. It should land before RHI-35 files its per-feature fixes,
since VER-32's and RHI-35's WebGPU smokes need the same check.

**Tests.** The WebGPU run fails when the marker's colour is wrong after the key, and on WebGL2 the
logged colours match the screenshot.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md), RHI-34.

**Built.** RHI-34 is done (#913).
- **The RHI.** `Device::read_texture_async` returns a `TextureReadback` (`try_take` after a poll,
  rows packed; `read_texture` is it plus a wait). `SwapchainDesc::readable` adds `COPY_SRC` where
  the surface allows it, and a browser's WebGPU canvas does though `wgpu` reports only
  `RENDER_ATTACHMENT` for it; `Swapchain::readable` says whether it did.
- **The client.** `Client::check_frame(label, points)` (`euc_client/src/frame_check.rs`). A
  page's WebGPU swapchain is readable: the image is copied after the frame's submit and before its
  present, and logged when its read lands on a later frame. `wgpu`'s WebGL2 surface cannot be
  copied from (its GL surfaces report `COLOR_TARGET` only, and wgpu-core refuses other usages), so
  there the page reads its canvas right after the present, in the same task, through a 2D canvas.
  Off the web the check logs `failed`. The line is `euc: frame check <label>` and
  `<name>@<x>,<y>=<r>,<g>,<b>` per point.
- **The fixture** checks the frame after its recovery (`recovered`, marker red) and the frame that
  draws the key (`key`, marker green), at the marker and the middle of each quadrant, placed in the
  window by `CanvasLayout::canvas_to_window`.
- **The smoke** (`check_frame_colours`) wants both checks on both backends with each colour
  within 8 of the fixture's, and holds the WebGL2 screenshot, and a WebGPU one that is drawn, to
  the key's check within 2 at the same pixels (`check_shot_against`). The lines are printed with
  the run's other evidence. The WebGPU run's blank-screenshot line now says the frame checks
  judged its pixels.
- **ANGLE Vulkan for the WebGPU run, on Linux.** On SwiftShader's GL, headless Chrome 158 refuses
  every `mapAsync` of a device once it has drawn to a canvas ("A valid external Instance
  reference no longer exists"; a plain page with no canvas maps fine, and so does ANGLE's Vulkan
  backend). So the WebGPU run starts Chrome with `--use-angle=vulkan --enable-features=Vulkan`
  on Linux; `cdp::Browser::launch` adds `--use-angle=swiftshader` only when no `--use-angle=` is
  given. Its screenshots stay blank there. Other systems keep the switches they had.
- **A bug it found.** A browser's WebGPU canvas offers only linear formats, so the page wrote
  linear colours to a linear canvas and was shown too dark (the check read `4,13,90` for
  `32,64,160`). The swapchain now draws a surface without an sRGB format through an sRGB view of
  its linear one when no format is asked for, and an external texture is viewed in the format it
  was registered with.
- **The review's conditions** (`reviews/p4w-pr892-review.md`):
  - C1: once the page's device lands, the client logs `euc: gpu adapter <name> (<type>,
    <driver>)`. Chrome gives `wgpu` an empty description, so on WebGPU the name is the vendor,
    architecture and description of the browser's `GPUAdapterInfo` (`google swiftshader` here).
    Every run prints the line, and `check_backend` fails a WebGPU run without a named one.
  - C2: on a page `read_texture`, `read_buffer` and `read_timestamps` refuse with `WouldBlock`
    before they allocate or submit; the page test asserts the submitted serial and the readback
    ring's stats are unchanged.
  - C3: `ClientDesc::frame_checks`, off by default and set by the fixture, makes a page's
    swapchain readable; without it `Client::check_frame` logs `failed: frame checks are off`.
  - N1 to N3: `TextureReadback` is a future; a layer the texture lacks is refused before the
    copy; a surface with no format the RHI can name is refused with `RhiError::Surface`.
- **Tests.** `the_frame_checks_want_a_red_then_a_green_marker` (the WebGPU run fails on a marker
  still red after the key, a marker not red before it, a wrong quadrant, a missing, failed or
  unread check), `the_screenshot_must_match_the_frame_check`,
  `a_check_line_names_each_point_and_its_colour`, `a_window_that_cannot_be_read_says_so`,
  `frame_checks_are_off_unless_asked_for`, `a_page_on_the_wrong_backend_fails_the_smoke` (now
  also a WebGPU run with no named adapter),
  `a_texture_reads_back_without_waiting` (native, against `read_texture`),
  `a_page_reads_a_texture_without_waiting` (page mode: the blocking read refuses, the async one
  lands) and `a_surface_without_srgb_draws_through_an_srgb_view`. `xtask web --smoke` passes on
  both backends with the colours exact.

Still open:
- Carried to VER-23 (delegated, Decision Maker, 2026-12-02, reviews/done-sweep/batch35-ruling-rhi.md): VER-23's VER-40 lines (N5, the macOS and Windows smoke; and #911's check at the person's own window size) and its RHI-34 line (the WebGL2-on-hardware half). Windows' WebGPU half is recorded (Ollie, 2026-12-01); macOS and the D3D11 WebGL2 re-run remain.

Architect sign-off (delegated, Decision Maker, 2026-11-30, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `euc_rhi` as changed by PR #892 at its merged head, approved, reviews/p4w-pr892-review.md. Merged as 7142bdd5, on the full ci at c030e433 (`ci-logs/p4w/pr892-ci-c030e433.log`), the targeted checks at 1525cdb7 (`ci-logs/p4w/pr892-targeted-1525cdb7.log`) and main's post-merge ci with Miri at 7142bdd5 (`ci-logs/p4w/main-postmerge-ci-7142bdd5.log`), each ending in "ci ok" or exit 0.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-rhi.md` (MARK WITH CARRY): the web smoke's frame checks pass on main (L21258 to L21269); RHI-34 is done (#913); carry: the macOS and Windows runs, #911's window-size check and RHI-34's WebGL2-on-hardware half stay on VER-23; record `reviews/done-sweep/VER-40.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### VER-41 No platform transcendentals in shared simulation code

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-12 | done |

**Goal.** Filed by POP-12. Strict mode only makes a run the same on every platform if
simulation code calls `euc_math::det` for its transcendentals, and today only `euc_gameplay`
(GAME-48) and `euc_population` (POP-12) check that, each with its own source scan. One workspace
check stops the class of bug in every crate a dedicated server links, new ones included, and the
two per-crate scans go.

**Read first.** README "Rules for every work package", rule 7; the math spec's "Deterministic
float mode" and `euc_math/src/det.rs`, `bounds.rs` (MATH-05's bound rows); `engine/clippy.toml`
and `xtask/src/sides.rs` (side metadata, `server_safe`, `METHODS_ALLOWED`); GAME-48's
`euc_gameplay/tests/movement_strict.rs` and POP-12's `euc_population/tests/view_cone_strict.rs`.

**Which crates.** The side metadata decides, not a hand list: every `shared` and `server` crate
(`[package.metadata.euc] side`), less proc-macro crates, is checked. A shared crate whose code
never runs on the tick (a cook, a cache, a codec) is named in the allow file with its reason;
everything else, and every new shared crate, is checked from its first commit. Client, tool and
service crates (rendering, audio playback, tools, the editor, the online services) are never
checked and keep the platform's maths.

**The two options, and the one taken.** Adding the methods to `engine/clippy.toml` would reuse
the main clippy step, but its `disallowed_methods` level is shared with the wall-clock lint:
five shared crates allow that lint for real time (`METHODS_ALLOWED`), and seven client and tool
crates deny it, so the list would miss the first and hit the second. A text scan in xtask is
cheap but blind to types (`.log(` is a logger as often as a float). The check is therefore a
clippy pass of its own: `xtask check-det-math` runs `cargo clippy` over the checked crates with
`CLIPPY_CONF_DIR=ci/det-math`, whose `clippy.toml` lists only the transcendentals, and
`-A clippy::all -W clippy::disallowed_methods`, so it is type-aware, sees through macros, skips
test code, and leaves every crate's lint levels as they are. It costs one `cargo clippy` over
the shared crates, about a minute and a half cold on the CI container and seconds warm.

**Change.** `engine/ci/det-math/clippy.toml` (the list: `f32` and `f64` `sin`, `cos`, `tan`,
`sin_cos`, `asin`, `acos`, `atan`, `atan2`, `exp`, `exp2`, `exp_m1`, `ln`, `ln_1p`, `log`,
`log2`, `log10`, `powf`, `powi`, the hyperbolics and their inverses, `hypot`, `cbrt`, `gamma`,
`ln_gamma`) and `allow.ron`; `xtask/src/det_math.rs`, `check-det-math` in `xtask/src/main.rs`,
`sides::server_safe_crates`; a `det math check` step after the server check in
`ci/pre-merge.ron` (protected) and its name in `euc_build`'s pipeline test; `euc_math::det`
gains what the fixes need; the fixes in the crates this WP may touch; the two scans are removed.

**API.**

```rust
// euc_math::det: the platform's function with strict mode off, the soft one with it on.
pub fn tan(x: f32) -> f32;
pub fn asin(x: f32) -> f32;
pub fn acos(x: f32) -> f32;
pub fn tan_f64(x: f64) -> f64;
pub fn exp_f64(x: f64) -> f64;
// euc_math::det::soft
pub fn tan64(x: f64) -> f64;   pub fn asin64(x: f64) -> f64;   pub fn acos64(x: f64) -> f64;
pub fn tan(x: f32) -> f32;     pub fn asin(x: f32) -> f32;     pub fn acos(x: f32) -> f32;
```

`engine/ci/det-math/allow.ron`: `off_tick: { crate: reason }` and `pending: [(file, calls, wp,
reason)]`, where `calls` is the exact count in the file.

**Steps.**
1. List every call: the pass over all shared and server crates found 130 in 28 crates.
2. Decide each crate. Off the tick (allow file, crate-wide): `euc_asset_db`, `euc_asset_pipeline`,
   `euc_audio_codec`, `euc_ddc`, `euc_physics_cook`, `euc_vfx_graph`. `euc_ddc` and
   `euc_physics_cook` read the platform's maths on purpose, to fingerprint the host.
3. Fix the calls in crates this WP may touch (math, simulation but physics, gameplay, AI,
   world): a `det` call, or `x * x` for `powi(2)`, or an exact power of two from its exponent
   bits for `2f64.powi(n)`. `det` gains `tan`, `asin`, `acos` and `f64` `tan` and `exp`, each
   the platform's function when strict mode is off, so every fix is bit-identical outside strict
   mode, and `x * x` is what `powi(2)` computes. `det`'s own non-strict branches carry an item
   allow with a reason.
4. Count the calls in crates owned elsewhere under `pending`, each against a filed WP in that
   module's build spec: PHYS-45 (physics, P4), NETC-53 (netcode, P4m), ACHT-16 (anti-cheat,
   P4m), TRAN-36 (transport, P4m).
5. Judge: a finding in a checked crate outside a pending file fails; a pending file whose count
   is not exact fails (more: a new call; fewer: lower the count); a pending entry with no calls
   left, an entry naming no checked crate and a module-wide `#![allow(...disallowed_methods)]`
   in a checked crate's sources fail. Findings in crates clippy lints only as dependencies are
   dropped.
6. Remove GAME-48's and POP-12's scans; keep their strict-mode hash tests.

**Tests.** `xtask`'s `det_math` tests: `the_check_fails_on_f32_cos_and_passes_on_det_cos` (a
one-crate shared fixture workspace, end to end through clippy: `x.cos()` fails naming the file
and line, passes when counted pending, and `det::cos(x)` passes),
`findings_are_read_from_clippys_json_once_per_span`, `a_pending_file_holds_its_exact_count`,
`allow_entries_must_name_checked_crates`, `a_module_wide_allow_is_refused_and_an_item_allow_is_not`,
`the_allow_file_parses_and_names_only_checked_crates`. `euc_math`:
`tan_asin_and_acos_follow_ieee_special_cases`,
`strict_off_gives_the_platform_bits_and_on_the_soft_bits`, and bound rows for `det::tan`,
`det::asin` and `det::acos` at 1 ulp in `every_bound_holds_at_a_million_inputs`. `xtask ci`
runs the check as `det math check`.

**Settings.** None. The list and the exceptions are gate data in `engine/ci/det-math/`.

**Done when.** `cargo run -p xtask -- check-det-math`, `cargo test -p xtask -p euc_math` and the
tests of every crate changed, and `cargo run -p xtask -- ci` pass.

**Review.** No crate is checked or skipped by name except through the allow file, and each
off-tick entry is true of the whole crate. Every fix is bit-identical with strict mode off. No
pending entry without a filed WP.

**Built (review).** As above.
- Provisional on: POP-12 (done).
- **A clippy pass of its own, not the main `clippy.toml` or a text scan**, for the reasons
  above: it is type-aware and independent of each crate's wall-clock lint level. Its findings
  arrive as warnings in clippy's JSON, so one crate's findings never stop its dependents being
  checked, and xtask judges them.
- **Exceptions live in one file**, not in each crate: off-tick crates by name with a reason, and
  other owners' calls counted exactly per file against their WP. A local
  `#[allow(clippy::disallowed_methods, reason = ...)]` on an item is the in-source form; a
  module-wide one is refused.
- **`powi` is banned too**, as the two scans banned it: the standard library documents its
  precision as unspecified. `powi(2)` became `x * x`, the bits it gives.
- **`det` gained `tan`, `asin`, `acos`, `tan_f64` and `exp_f64`** rather than item allows in the
  callers: strict mode should cover them, and with it off they are the platform call, so no
  output changed. `soft::tan` divides the two polynomials of one reduction; `asin` and `acos`
  are `atan2` of `x` and `sqrt((1 - x)(1 + x))` in `f64`. All three measure 0 ulp worst at 10⁶
  inputs against the platform's `f64` functions rounded to `f32`.
- **Changed to `det`:** animation (slerp, aim, IK, the parameter ease, the test fixture),
  behaviour (response curves, cone spread, EQS grid bound), navigation and the nav build (slope
  cosine, distances), input (gyro smoothing and flick angle, response curves, zoom field of
  view), both gameplay cameras, the world frustum, terrain (debug slope view, height steps) and
  `euc_math` itself (the reverse-Z projection's `tan`, the quaternion error measure's `asin`).
- **GAME-48's strict hash still reads platform `cos` through physics:** the character
  controller's max-slope cosine is one of the pending physics calls, so the movement hash is not
  yet platform-independent; PHYS-45 fixes it.
- Still open:
  - Default features only: code behind a non-default feature of a shared crate is not linted,
    nor wasm32-only code.
  - An item-level `#[allow(clippy::disallowed_methods)]` written for the wall clock also hides
    transcendentals in that item (a handful of items in shared crates today, for real time).
  - `glam` is not used by any shared crate, so no wrapper method needs a list; if one is added,
    its trig-calling constructors need entries.
  - Person check: `ci/pre-merge.ron` is protected; the new `det math check` step is a separate
    commit for review.
  - Person check: no determinism golden moved (every fix is bit-identical with strict mode off;
    GAME-48's and POP-12's strict hashes pass unchanged).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-a.md` § VER-41: MARK; record `reviews/done-sweep/VER-41.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). The `det math check` step, `ci/det-math/clippy.toml` and `allow.ron` signed off (qa-lead, delegated); `check-det-math` is a ci step (L23379). Every dependency is `done`.

### VER-42 No new pipeline over WebGPU's storage budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | RHI-35 | done |

**Goal.** Filed by the RHI-35 audit (ruling `reviews/p4w-rhi35-plan-ruling.md` Q5). A ratchet in
`xtask ci`, so nothing new goes over budget while REND-48, GEOM-28, MAT-24 and CHAR-24 are built.
Under `EUC_RHI_WEB_PROFILE=1`, with the per-stage storage count that the audit's pass 4 used built
into `euc_rhi` behind the same test-only path, test devices log every pipeline they create (label,
layout signature, storage buffers per stage), and the step compares the pipelines over 8 storage
buffers in a stage with a checked-in allow-list, starting from REND-48's recount: the 6
`geometry.*` computes, at `cull.vis`, `cull_late.vis` and `vis_late_begin` 13, `cull` and
`cull_late` 10 and `meshlet_cull` 9 (`ci-logs/p4w/rend48-recount-counts.log`). It fails on a
pipeline not on the list or a listed one whose count rose, and prints what shrank; each fix WP
removes its entries. When the list is empty (since GEOM-28) the step keeps running the targets
file's subset: `--full` took 54 minutes at GEOM-28 (`ci-logs/p4w/geom28-full-profile.log`), so it
runs at the done-sweep milestones and before VER-32, never in ci (`reviews/p4w-pr919-review.md` C4).

Which tests it runs (`reviews/p4w-ver42-budget-ruling.md`): `xtask web-storage --full` runs every
test of the 19 crates whose tests make renderers, one process a test, and derives the cheapest set of tests
that together create every (label, signature) pair, leaving out tests over 60 s unless one alone
creates a pair (reported). The set is `ci/web-storage-targets.ron`; `--full` fails and prints a new
cover when the file no longer creates every pair. The pre-merge step runs only that set, after the
test steps and on their binaries, with a 10-minute budget (warm, the 4-core ci container on
llvmpipe) that warns and never fails; the change that pushes it over trims the set. `--full` is
required evidence at VER-42's landing, in every done-sweep batch that marks a rendering WP, and
before VER-32 runs; GEOM-28 and later fix WPs show their entries gone with it. Between those
runs two static guards, run before the subset, catch the two ways a pipeline could escape the
subset (`reviews/p4w-pr914-review.md` C3): G1, every workspace crate with a normal dependency on
`euc_renderer` whose test code makes a device is in the step's crates or exempted with a reason in
`exempt_crates` of the targets file ("add it to CRATES and run `--full`"); G2, the targets file lists
every `impl RenderFeature for` type in the crates' non-test source, and the step fails on one it
does not list ("a new render feature: run `--full` and re-derive"). Since VER-51 the step also
runs, one process a test, the tests a change touches or reaches through a changed helper, and
fails on a pair they create that the targets do not (check 1), and reads the labels on the
change's added non-test lines for one no test in the run creates (check 2); `--update` and
`--full --update` rewrite the targets file, and `test.*` pipelines are outside the cover
(`reviews/ver51-design-ruling.md`). The count is taken in the Caps
world a page sees (C1): the lifted limit is for the wgpu device alone, so over-budget pipelines
still compile and are counted, while `DeviceCaps` keeps the profile's 8 and the engine makes a
page's choices. Its `pre-merge.ron`
step, the allow-list and the targets file are qa-lead paths: that sign-off goes through the PR's
review file.
- Before the allow-list is taken (K2, `reviews/p4w-pr901-review.md`): `euc_package/tests/pso_warmup.rs`,
  `euc_materials/tests/gpu.rs` and `euc_materials/tests/pso_cook.rs` make devices with
  `Device::headless()`, which the profile never reaches. They switch to
  `Device::headless_for_test()`, keeping their `unwrap` or `expect` under `EUC_REQUIRE_GPU=1`, and
  a check fails test code under `crates/rendering/**` and `euc_package` that makes a GPU device
  any other way. `euc_lighting/tests/bench.rs` is excepted (it probes for a missing adapter on
  purpose). `Renderer::headless()` stays on `Device::headless()`: its callers are tools and agent
  surfaces, which never take the profile.
- The counting mechanism (K3): the lifted storage limit is a `DeviceDesc` field, for example
  `web_profile_storage_per_stage: Option<u32>`, never a second environment variable read inside
  `profile()`. Only `DeviceDesc::for_test()` sets it; it is ignored unless `web_profile` is on, is
  capped at the adapter's real limit, and never applies on wasm32.
- N2: the adapter line says which limits the profile took, "default limits" or "adapter limits
  (below WebGPU defaults)".

**Tests.** A pipeline added over 8 fails the step; a listed one that rises fails it; one that
shrinks passes and is printed; the allow-list cannot grow without failing; the subset creates every
pair the full run creates, including every pair that exists only under the profile; three mutations
(a listed count raised, a profile-only pipeline taken over 8, a new pipeline over 8) each fail the
step; under a lifted count the caps read the page's 8 while a 9-buffer pipeline compiles; K2's scan
finds a device made without the profile in each form the review names, and N1's finds a test
constructor outside test code; G1 fails on a crate that makes renderers outside the step, and G2
on a render feature the targets file does not list; the step runs in 10 minutes or less in the full ci; the first allow-list has no `renderer.*`, `materials.*` or character entry, which shows REND-48's, MAT-24's and CHAR-24's entries gone (`reviews/done-sweep/p4w-batch-a-ruling.md` Q4).

**Built.** `cargo run -p xtask -- web-storage [--full] [--native]`, the `web storage` step of
`pre-merge.ron` (`xtask/src/web_storage.rs`):
- K3: `DeviceDesc::web_profile_storage_per_stage` lifts the storage buffers per stage of the wgpu
  device under the profile, capped at the adapter's limit and never on wasm32. `DeviceCaps` keeps
  the profile's count (8 on a default adapter, `page_storage_per_stage`), so Caps-chosen fast paths
  take the page's branch (C1). Only `DeviceDesc::for_test()` sets it, from
  `EUC_RHI_WEB_STORAGE_COUNT`, with or without the profile; `profile()` takes it as an argument and
  reads no variable. Such a device writes one stderr line per pipeline it creates: label, layout
  signature (a hash of its bind group layouts), storage buffers per stage counted as WebGPU counts
  them (a binding array by its length) and the test's thread name.
- N2 (#901): the adapter line says "default limits" or "adapter limits (below WebGPU defaults)",
  and names a lifted count. N2 (#914): the step runs half the cores' tests at a time, 1 to 4.
- K2: `pso_warmup.rs`, `euc_materials`' `gpu.rs` and `pso_cook.rs` (and `euc_rhi`'s `lost.rs`) make
  their devices with `Device::headless_for_test()`, keeping their `unwrap` or `expect`;
  `euc_rhi`'s conformance tests and `euc_rhi_vulkan`'s tests take `DeviceDesc::for_test()`. The step
  first scans the test code of its crates and `euc_package` (`xtask/src/web_storage/scan.rs`): `tests/`
  and `benches/`, any item under a cfg that implies `test` (`cfg(test)`, `cfg(all(test, ...))`),
  and any file declared from test code (`#[cfg(test)] mod x;`, with `#[path]`). It refuses
  `Device::headless()`, a device-making `DeviceDesc::default()`, a `DeviceDesc { .. }` literal not
  based on `DeviceDesc::for_test()`, and a `headless_with`, `create_device` or
  `create_device_async` call whose desc does not come from `DeviceDesc::for_test()`. Exempt:
  `euc_lighting/tests/bench.rs`, and `euc_rhi/tests/web_profile.rs`, which shows a device made
  outside the test constructors never takes the profile.
- N1: outside `euc_rhi`, no non-test source and no code outside the test-only features
  (`test-scene`, `test-support`) calls `DeviceDesc::for_test`, `Device::for_test` or
  `Device::headless_for_test`.
- G1 and G2 as above; `euc_client`, `euc_settings` and `euc_engine_mcp` joined the crates through
  G1, and the targets file lists 19 render features.
- `--full` builds the 19 crates' test binaries, runs each of their 2,366 tests in a process of its
  own, and derives the cover: greedy by new pairs a second, then pruned of picks the rest already
  cover. It writes the cover and the render features to `target/web-storage/targets.ron`, with each
  test's command, time and pairs as comments, and fails when `ci/web-storage-targets.ron` misses a
  pair or a feature. The step without `--full` runs only the targets file's tests and fails on a
  pair over 8 that the allow-list does not hold or that rose, and on a test that fails. `--native`
  runs either without the profile; `--out` writes the pairs seen.
- The full run with the profile in the page's Caps world (`ci-logs/p4w/ver42-full-profile.log`)
  creates 575 pairs, 3 over 8: `cull` and `cull_late` at 10 and `meshlet_cull` at 9. The three
  13-buffer fast paths (`cull.vis`, `cull_late.vis`, `vis_late_begin`) are no longer created, so
  they left the allow-list; no fallback is over 8, so nothing new is listed. The cover is 81 tests
  (271 s of the 5,845 s all tests take, run one by one). Natively (`ver42-full-native.log`) 580
  pairs, the same 3 over 8 plus the three fast paths at 13: the profile's 575, those three, and
  `renderer.wireframe.static` and `.skinned`, which need a feature WebGPU lacks. No pair exists only
  under the profile. No test over 60 s alone creates a pair, so none is reported. The targets file
  is that cover, with no exemptions.
- The page's Caps world showed that 14 tests of `euc_geometry`'s `visbuffer.rs` and `impostor.rs`
  assumed the vis cull. Where a device does not take it, 13 return early and print one line naming
  the test and the missing capability; under `EUC_REQUIRE_GPU=1` a device without the web profile
  panics instead, so ci's native adapter must take the fast path (D1). The 14th,
  `culled_visbuffer_matches_culled_deferred_on_the_shared_scene`, then checks the fallback the
  caps choose for a default `CullingFeature`: no records, the renderer's own raster and no
  `VIS_RASTER_PASS`, and the same picture as deferred (D2).
  `without_the_record_writing_cull_the_renderer_draws_the_visibility_buffer` forces that path
  everywhere.
- The subset (`ver42-subset-profile.log`, `ver42-subset-native.log`) creates the full run's pairs
  and the same 3 over 8, in about 2 minutes. Three mutations (`ver42-p3-m1.log` to `m3`) each fail
  it: `geometry.meshlet_cull` raised to 10 (risen); `lighting.reference`, which one test of the
  2,366 creates, taken to 9 (new; it stands for a profile-only pipeline, since the page's Caps world
  still has none); and a new 9-buffer compute in `EnvironmentFeature`'s register (new).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md), RHI-35.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-rhi.md` (MARK): the merged state matches `reviews/p4w-ver42-budget-ruling.md` and `reviews/p4w-pr914-review.md`; `pre-merge.ron` approved at :85; the `--full` run for this sweep is `ci-logs/p4w/geom28-full-profile.log` (exit 0); a strict `--full` exit 0 on main is owed at GEOM-28's merge; record `reviews/done-sweep/VER-42.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### VER-43 The web smoke's shots are one size on every OS

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-40 | review |

**Goal.** Filed by the #907 review (`reviews/p4w-pr907-review.md` K1). On Ollie's Windows run the
fixture's canvas was about 936 wide rather than 960, and its height differed between the WebGPU and
WebGL2 runs, so the golden, taken on Linux at 960×340, can only be compared on SwiftShader on Linux
(the review's R1). Pin the page's viewport through CDP (`Emulation.setDeviceMetricsOverride`,
960×540 at a device scale of 1) so every OS takes shots the same size. Find out why the canvas is
936 wide on Windows and why its height differs between the two runs. Then extend the golden
compare to hardware adapters, with a threshold of their own (the fixture is flat axis-aligned
quads), which retires R1's software-only rule.

**Tests.** The decision tests in `xtask` `web.rs` cover a hardware adapter that is compared; a
person's Windows and macOS runs compare against the golden and pass.

**Built.** The first step: #910 pins the page's viewport through CDP so the shot no longer depends
on the window, and #911 checks the page at the person's own window size. The 960×397 against 340
size mismatch is gone: the full ci at REND-48's head compares the fixture's golden on SwiftShader
at the pinned size, mean 0 (`ci-logs/p4w/rend48-ci-f5962730.log`). Left:
- Why the canvas is 936 wide on Windows, unless a person drops that question now that the viewport
  is pinned.
- A person's Windows and macOS runs.

The golden compare on hardware adapters is built: `golden_verdict` compares a named hardware
adapter's WebGL2 shot at the golden's size, off Linux or on Linux under `EUC_SMOKE_CHROME_ARGS`,
within limits of its own, `verify.golden.hardware_image_mean_max` (0.02) and
`verify.golden.hardware_image_p99_max` (0.2), through `euc-verify flip --hardware`, and the log
names the adapter and the limits. SwiftShader keeps the golden's own limits on any OS, so R1's
software-only rule is retired. The two values are twice the software ones, a guess for flat
axis-aligned quads, provisional until a person's runs measure a GPU; raising them needs a person.
The decision tests (`the_golden_compares_swiftshader_and_a_hardware_adapter_at_its_size_with_their_own_limits`
and `on_linux_only_the_override_lets_a_hardware_or_unnamed_adapter_skip`) cover the compared
hardware adapter. The 936-wide canvas on Windows and the person's runs are left for a person; ci
here has no hardware adapter. Status review on that basis.

Still open:
- Person check: VER-43: approve verify.golden.hardware_image_mean_max (0.02) and verify.golden.hardware_image_p99_max (0.2) from the FLIP mean and p99 of the Windows and macOS hardware runs at the pinned 960×540; set each from the worst run with margin, not as twice the software limits (reviews/ver33-tooling-scope-ruling.md).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md), VER-31, VER-40.

### VER-44 The UDP soak's host rule reads CPU used outside the session

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | VER-18 | todo |

**Goal.** Filed by the VER-18 ruling (`reviews/ver18-host-rule-ruling.md` Q2). The host rule of
MCP-23's C8 did not see CPU-bound load beside the session: two VER-18 runs with two and four busy
loops on the 4-core gate host were judged, because busy loops barely delay a probe thread that
sleeps 1 ms, and steal does not count them. The server's own tick time showed the load, but it
cannot be a host-rule input, because a slow server would then be inconclusive instead of failing.
Add an independent signal: the CPU the host spent outside the session's processes over the run.

**Steps.**
1. Read `/proc/stat` (the host's busy time) at the start and end of the run, as the steal figure
   is read now, and subtract the session's own CPU time (the server and client children and
   `net-soak`, as `session_cpu_share` already sums it). Report the rest as a share of the host's
   CPU, `other_cpu_share`, beside the probe and steal figures. Where `/proc/stat` is not there,
   the figure is `None` and the rule ignores it, as for steal.
2. A new setting, `verify.soak_udp.other_cpu_share`, in `verification.settings.ron`: the run is
   inconclusive when the CPU used outside the session is over it. Its value is proposed from
   VER-18's idle runs and its loaded runs (rerun with the new report), and set by a person.
3. The report's host line and JSON carry the figure.

**Tests.** In `euc_verify_bots`, a unit test of the rule: a run whose other CPU share is over the
setting is inconclusive whatever the probe reads, and one under it is judged. A test of the
`/proc/stat` reading against a fixture file.

**Done when.** The figure is in the report; a rerun of VER-18's loaded run with four busy loops is
called inconclusive and an idle run is judged; `cargo run -p xtask -- check-settings`.

Still open:
- Person check: a person sets `verify.soak_udp.other_cpu_share` from the runs.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the net soak), MCP-23's C8
in the engine-mcp build spec, VER-18.

### VER-45 A nightly `cargo fuzz` run over `engine/fuzz`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VER-07 | done |

**Goal.** Filed by `reviews/done-sweep/batch53-ruling.md` B3 (VOX-08e). The coverage-guided
targets in `engine/fuzz/` (replication, online, RHI, the asset registry, EAM, MVCE, PSO,
replay, the world manifest, and VOX-08e's `voxel_page_assembly` and the voxel server's
`server_rpc`) run only as short local runs in their PRs. VER-07's nightly runs each crate's
stable `tests/fuzz.rs` and leaves `engine/fuzz/` out, and no gate runs `cargo fuzz`
(asset-pipeline's and asset-database's Built paragraphs say the same).

**Scope.** A nightly step in `engine/ci/nightly.ron` that builds `engine/fuzz` on its pinned
toolchain and runs every target from its checked-in seeds for a set time each (a setting in
`verification.settings.ron`, not live until read), keeping each target's corpus between runs
outside the repository, and on a crash leaving the reproducer and the target's name and filing
a finding as the other nightly gates do. A machine without the pinned nightly or
`cargo-fuzz` skips the step with a message, as the starter check does. A protected file waits
for its owner, in a commit of its own.

**Done when.** `cargo run -p xtask -- ci --pipeline ci/nightly.ron` runs the step (or skips it
with its message); a crash planted in a scratch target is reported with its reproducer; and
`cargo run -p xtask -- check-settings`, `check-plan` and `cargo run -p xtask -- ci` pass.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (fuzz and mutation
workers); VER-07's Built paragraph ("Still open": no coverage feedback).

**Built.**
- `xtask cargo-fuzz` (`engine/xtask/src/cargo_fuzz.rs`): reads the channel from
  `engine/fuzz/rust-toolchain.toml`, skips with "cargo-fuzz: skipped, … A skipped run proves
  nothing" and exit 0 when that toolchain or `cargo-fuzz` is missing, builds every target once
  (`cargo fuzz build --debug-assertions`, so a build failure is not read as a crash), then runs
  each target in `fuzz_targets/` with
  `cargo fuzz run --debug-assertions <t> <corpus>/<t> seeds/<t> -- -max_total_time=<s>
  -timeout=<hang> -artifact_prefix=engine/target/cargo-fuzz/<t>/`.
- Time: `verify.cargo_fuzz_seconds` (new, 120 s, the batch53 ruling's run length; live, read
  by xtask; `euc_verify::settings::CARGO_FUZZ_SECONDS` names it); the per-input timeout is the
  existing `verify.fuzz_hang_s`.
- Corpus: kept outside the repository, `--corpus DIR`, else `EUC_CARGO_FUZZ_CORPUS`, else
  `$XDG_CACHE_HOME` or `~/.cache` (`%LOCALAPPDATA%`) `/eucalyptus/cargo-fuzz/<target>`. The
  checked-in seeds are a second, read-only corpus folder, so nothing is written into the tree.
- A crash, hang or out-of-memory: libFuzzer's reproducer stays under
  `engine/target/cargo-fuzz/<target>/` with the run's `last-run.log`, and the run prints
  `cargo-fuzz failure: target=<t> kind=<crash|timeout|oom|leak|failure> reproducer=<file>
  (replay: cd engine/fuzz && cargo fuzz run --debug-assertions <t> <file>)` and exits 1.
- **How it runs nightly: as a gate, not a step of its own.** `gate.cargo_fuzz` in
  `verify/gates/engine.ron` (Fuzz, Nightly, 3600 s; a protected file, in a commit of its own,
  waiting for the qa-lead). `ci/nightly.ron`'s "nightly gates" step runs every Nightly gate, and
  a failing gate is filed as a finding by `euc-verify`'s runner; an `Xtask` step in
  `ci/nightly.ron` is not filed, and a gate plus such a step would run twice. So
  `engine/ci/nightly.ron` is unchanged. Its "nightly gates" step keeps its 240-minute timeout,
  though `gate.fuzz` (up to 180 min) and `gate.mutation` (up to 210 min) already reach past it
  when both run long; that is noted here, not changed.
- Tests (`cargo test -p xtask cargo_fuzz`): arguments, the pinned channel, the targets read from
  `engine/fuzz`, the corpus folder's order of choice, and libFuzzer's report (runs, crash,
  timeout, out-of-memory, reproducer).
- Runs in this container: a scratch fuzz workspace with one target that panics on `EUC`, from
  a seed `EUA`, `--seconds 30`: found in 923 runs, reported as `cargo-fuzz failure:
  target=planted kind=crash reproducer=…/target/cargo-fuzz/planted/crash-0979…`, exit 1. With the
  pinned toolchain renamed to one not installed, and with `cargo-fuzz` moved off `PATH`: each
  skips with its message and exits 0. Over `engine/fuzz`, `--seconds 20`: all 12 targets
  ran (from 11,525 inputs for `voxel_page_assembly` to 5,394,910 for `world_manifest`), no crash,
  "cargo-fuzz ok: 12 targets", exit 0; the kept corpus grew past the seeds (`client_batch` 3
  seeds to 148 inputs) and `engine/fuzz/seeds` was not written. Logs: `ci-logs/ver45/`.
- Not run: the whole nightly pipeline (`ci --pipeline ci/nightly.ron` runs every nightly gate,
  hours here); `euc-verify suite --trigger nightly --all` lists `gate.cargo_fuzz`.
- Review (`reviews/p4-batch957-965-architect.md`, the Decision Maker as qa-lead, delegated,
  2026-12-09): the run as `gate.cargo_fuzz` rather than a step in `ci/nightly.ron` is approved,
  a deviation from this WP's Scope as ruled there. C3 is met: `--require` makes a missing pinned
  nightly or `cargo-fuzz` an error (exit 1), and the gate passes it, so a machine that cannot fuzz
  fails the gate instead of showing green; by hand, without `--require`, the run still skips. The
  240-minute limit stays; VER-48 gives the long gates wall clocks of their own.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 6: MARK; built in #957 (`a29c65710`); `gate.cargo_fuzz` approved (qa-lead, delegated) in `reviews/p4-batch957-965-architect.md` §4, C3 met; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### VER-46 The web-storage targets cover `euc_rhi.timed_pass`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | VER-42 | done |

**Goal.** Filed by the done sweep (Decision Maker, 2026-12-08, from the `web-storage --full` run
behind GEOM-28's marking condition, `reviews/done-sweep/batch36-ruling-a.md` § GEOM-28). Regenerate
`ci/web-storage-targets.ron` so it covers `euc_rhi.timed_pass` (from SET-14, #933). The committed
targets file was not regenerated when #933 merged, so the full run reports "ci/web-storage-targets.ron
does not create euc_rhi.timed_pass" and exits 1; no test reported a stage over 8 storage buffers.
The computed file is `ci-logs/sweep2/web-storage-targets-computed-356e91b5.ron` (83 tests, 401 s;
the committed list is 81, 272 s). Replacing it is approved by the delegated qa-lead on three
conditions: the diff adds the `timed_pass` entry; every other change only swaps tests for the same
pipelines, and no pipeline drops out; the quick cover stays about 10 minutes. The PR lists the
differences. The file is a protected gate file, so the edit waits on Ollie.

**Done when.** A strict `cargo run -p xtask -- web-storage --full` exits 0 on main, and
`cargo run -p xtask -- check-plan` passes.

**Built.** `ci/web-storage-targets.ron` is the computed file, in a commit of its own (204f1654), with
one comment line naming the run it came from. Ollie allowed the edit to the protected file in the
project chat on 2026-12-08 (cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd). Against the qa-lead's conditions: the diff adds
`euc_rhi.timed_pass`; three geometry pipelines (`cull`, `cull_late`, `meshlet_cull`) appear under
new layout signatures with the same labels, since their layouts changed on main after the old file; every other change
swaps tests for the same pipelines or refreshes timings, and no label drops out (577 label and
layout pairs, against 575 before); the quick cover is 83 tests, 401 s, about 7 minutes.

**Done (2026-12-08).** A strict `cargo run -p xtask -- web-storage --full` exits 0 at `204f1654` (the PR head's `engine/` tree is the same)
(`ci-logs/sweep2/web-storage-full-ver46.log`), and `check-plan` passes.

Still open:
- How a PR that creates a new pipeline is made to regenerate the targets without a full run. That
  design question stays open.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the web storage step), VER-42.

### VER-54 The threaded browser smoke

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PKG-31, RHI-39, VER-32 | blocked: VER-33 rule (reviews/kern33-threads-ruling.md) |

**Goal.** A nightly step (`ci/nightly.ron`) builds VER-32's 3D fixture with `package.web_threads`
on and serves the release twice on loopback.

- **Served with its `_headers` isolation lines:**
  - the console shows `euc: threads <n> workers (cross-origin isolated)` with n ≥ 1;
  - the frame's image hash matches the single-threaded run's;
  - there is no console error;
  - there is no "Atomics.wait cannot be called in this context" trap during a 30 s contention
    soak, which runs a fixture system that hammers the audited `PageSafeMutex` paths.
- **Served without isolation:** the same release shows `euc: single thread (not cross-origin
  isolated)` and passes VER-32's checks unchanged.

A missing pin, `rust-src` or Chromium fails the nightly gate, as VER-32's does. It is not
pre-merge.

**Tests.** Unit tests of the two serve modes' headers and of the console-line parse.

**Done when.**

- The step is in `ci/nightly.ron`, and one green run of each mode is logged in the PR.
- The verification spec's Implementation status is updated.

**Spec.** [web-play.md](../../web-play.md) ("Checking it"); VER-32.

### VER-81 A hundred players in one place

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | VER-05 | review |


**Goal.** A change that makes a crowd of players slow, heavy or unfair fails a check.

**Read first.** VER-05 (the net soak) and its scene, `harness:soak`, whose yard this uses.

**Change.** `euc_verify_bots::crowd`, scene `harness:crowd`: two sides walk into each other and stay there, each player a
real client on its own link (50 ms each way, 1% lost), turning to the nearest enemy it draws, stabbing and throwing. The
report has the server's and the clients' frame times, bytes each way, ticks predicted and simulated again, trees of bodies
built a tick, and how many of the hits that swings showed the server gave too.

**Tests.** `tests/crowd.rs`.

- Before a merge, 12 players: everybody connected, at most two trees of bodies a simulated tick (NETC-62), at
  least four in five shown swing hits given, at most one in ten given unseen (GAME-86, NETC-63). Only counts, so a slow machine can't fail it.
- Every night, `bench_crowd_100`: the same counts with a hundred, and three budget rows in the spec.
- By hand, any size: `EUC_CROWD=64 cargo test --release -p euc_verify_bots --test crowd crowd_by_hand -- --ignored --nocapture`.

**Settings.** None.

**Done when.** Both run in their gates.

**Built.** As above. At 100 players on a four-core cloud machine, in release: a server's frame 10.1 ms at the median and
11.2 at p99, none over a tick; a client's 1.7 and 6.0; 68 KB/s to each player and 4.4 from it; 1.27 trees of bodies a tick;
302 swings, 150 throws. The nightly bench takes about two minutes.
The 12 players before a merge: 41 hits shown, 40 of them given, none given unseen, 1.44 trees a tick, and no update put off; at 100,
2,162,547 were, about 120 for each player on each tick. The server's row does not show README §2.4's P6 budget met: that is for 150 players. 68 KB/s is about what
`repl.budget_kbps_avg` and the headers allow, not what the crowd asks for, so the row passes however much is put off; the report
gives how many updates were (`budget_deferred`), and REPL-48 is to measure what that costs. The older code, with one tree of bodies for each
remote player, fails the small test's tree count.
Since REPL-12 `bench_crowd_100` gives the server the workers a dedicated server starts on that machine (`kernel.workers` at 0), so its
row times a real server: 8.5 ms at the median there, with two workers. `EUC_CROWD_WORKERS` sets them for a run by hand.

**Review.** Budgets and baselines: `reviews/crowd-ruling.md`.

## Module rules for implementers

1. Gate files, goldens, baselines and thresholds are protected; changes to them are separate,
   reviewed commits, and a change cannot remove a gate from its own suite.
2. Goldens are approved by a person, never by an agent or a test.
3. Hard limits fail a gate even when the result improves on an over-budget baseline.
4. `#![forbid(unsafe_code)]` in every verification crate.
5. Hidden variant sources never appear in a finding, a log or a context pack.

### VER-47 `xtask ci` resumes from a stage

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | — | done |

**Goal.** Filed by the Decision Maker's ruling on AUD-20's gate (2026-12-09). A full `xtask ci`
takes about two hours in a cloud container, and on 2026-12-09 container restarts killed five runs
in a row partway through the test stage, with no test failing. Add a way to resume: `xtask ci`
records each finished stage, stamped with HEAD, the tree and an empty porcelain, and
`--resume-from-stage <name>` (or a resume of the last run) skips stages already passed at the same
stamp and runs the rest in order. A resumed run's last line says it was resumed and names the logs
of the stages it skipped, so a reviewer can tell it from one unbroken run. Whether a resumed run
meets the merge rule is a person's call.

**Done when.** A run killed during a stage and resumed at the same stamp runs only that stage and
the ones after it, and ends in `ci ok` with the resume named; a resume at a different HEAD, tree
or a dirty tree is refused.

**Tests.** xtask unit tests on the stage record: same stamp resumes, a changed HEAD, tree or
porcelain refuses, and the stage order is the one `ci` runs.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md).

**Built.**
- `euc_build::resume`: `CiStamp` (HEAD, tree, and none for a non-empty `git status
  --porcelain`), `StageRecord` (pipeline, stamp, options, the steps passed with their logs) and
  `resume_plan`, which refuses another pipeline, HEAD, tree or options and, from a named step, a
  step before it that has not passed. `StepStatus::Resumed` and `CiReport::resumed` carry the
  last line's note.
- `xtask ci` writes the record after each step that passes, so a killed run keeps what passed,
  and tees each step's output to `target/ci/logs/<run>/<n>-<step>.log`. `--resume` and
  `--resume-from-stage <name>` read it.
- Tests (in `euc_build`, where the record lives, rather than xtask): same stamp resumes from the
  first step not passed and from a named one; a record passed out of order skips only the
  leading passed steps in the pipeline's order; another HEAD, tree, dirty tree, pipeline or
  options refuses; a step passed again keeps one entry; log names; the resumed `ci ok` line.
- Checked by hand on a three-step pipeline: a run killed in its second step left the first
  recorded; `--resume` ran the second and third only, and `--resume-from-stage` with an earlier
  step missing, a dirty tree, and other options were each refused.
- The step output now goes through a pipe, so cargo prints without colour in a `ci` run.
- Run again for the done ruling, at `180c614bf`'s tree (`ci-logs/p4w/batch-p4w-1020-ruler.log`): a three-step run killed in its second step kept the first; a dirty tree, other options and `--resume-from-stage` past an unpassed step were refused; `--resume` ran the second and third and ended `ci ok (resumed …)` naming the first's log.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch-p4w-1020-ruling.md` row 1: MARK WITH FILING (VER-53, a resume stamps `--base` by its commit); built in #1020 (`180c614bf`, squash tree = the restamped head `86637805`'s), reviewed in `reviews/p4w-pr1020-review.md` (its conditions met); the kill-and-resume run at `180c614bf`'s tree in `ci-logs/p4w/batch-p4w-1020-ruler.log`; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", not resumed, cargo deny run) with the rule (d) restamps at `223b092b` and `86637805` (`ci-logs/p4w/batch-restamp-223b092b.log`, `ci-logs/p4w/batch-restamp2-86637805-web-storage.log`). It has no dependency.

### VER-53 A resumed `xtask ci` stamps the affected base by commit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | VER-47 | done |

**Goal.** Filed by `reviews/done-sweep/batch-p4w-1020-ruling.md` row 1 (VER-47), from
`reviews/p4w-pr1020-review.md`'s note. `xtask ci` records a run's options as text, and
`--affected --base origin/main` is recorded by the ref's name. A run killed part way and resumed
after `origin/main` moved has the same options text, so it resumes, and its later steps run over
another affected set than its earlier ones.

**Scope.** Resolve `--base` to its commit when the run starts and record that commit in the
options; a resume whose base resolves to another commit is refused, naming both. A run without
`--affected` is unchanged.

**Done when.** A `resume_plan` test where the record's base commit differs from the resume's
refuses; the same base resumes; `cargo test -p euc_build`; `cargo run -p xtask -- ci` passes.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md).

**Built.** `euc_build::resume::ci_options` writes a run's options; with `--affected` they record the base as given and the commit it resolved to when the run started (`--affected --base origin/main at <sha>; allow missing: deny`). `xtask ci` resolves `--base` with `git rev-parse --verify <base>^{commit}` and refuses a base that does not resolve. `resume_plan` refuses a record whose base is the same ref at another commit, naming both ("took its affected set from origin/main at 1111aaaa, and origin/main is now 2222bbbb"). A run without `--affected` records what it did. Test: `a_resume_whose_affected_base_moved_is_refused`; `cargo test -p euc_build` passes.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep4-ruling.md` row 5: MARK; built in #1057 (`58b090058`), reviewed in `reviews/p4w-pr1057-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by the segmented gate below, C2 by the browser net smoke there and `ci-logs/p4w/batchA-web-net-gateway-adeab88.log`, `refused_datagram_size=0`); `a_resume_whose_affected_base_moved_is_refused` and `cargo test -p euc_build` pass in the base, and the base's own resume shows it live: `ci-logs/p4w/batchA-affected-adeab88-resume.log` was refused because origin/main had moved from `c4ddb964d` to `624aa638b`, naming both; the review's F5 (a doc comment's place) does not hold it; on the green base ci at #1057's head `adeab886b`, segmented (`reviews/done-sweep/sweep4-ruling.md`, "The base"): `ci-logs/p4w/batchA-affected-adeab88.log` (`xtask ci --affected --base origin/main` with `EUC_REQUIRE_GPU=1`; a change outside the crates, so every crate tested; every step from lockfile through the build plan check passed, the test step with the Khronos validation layer on; Miri skipped as not installed, which `xtask miri` allows when the change touches none of its paths; it stopped at the provenance check, which needs the full history, in a shallow clone), then `ci-logs/p4w/batchA-tail-adeab88.log` (provenance check through wasm tests at the same HEAD, each step's own ok line; browser smoke and browser net smoke in Chrome, 37 wasm tests) and `ci-logs/p4w/batchA-deny-adeab88.log` (cargo deny: advisories, bans, licences and sources ok); main `58b090058`'s tree differs from `adeab886b`'s only by #1058's docs, whose readers the marking's gate ran. Every dependency is `done`.

### VER-48 Nightly gates get wall clocks of their own

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VER-45 | done |

**Goal.** Filed by `reviews/p4-batch957-965-architect.md` (VER-45's review). `ci/nightly.ron`'s
"nightly gates" step runs every Nightly gate under one 240-minute limit, but the gates' own
`timeout_s` values add up to about 960 minutes at worst (`gate.fuzz` 180, `gate.mutation` 210,
`gate.cargo_fuzz` 60, perf, import robustness, the net soaks and the pre-merge set). When a long
gate runs long, the step is cut off and the gates after it never run, so their findings are lost
quietly.

**Read first.** VER-45's Built paragraph and its review (`reviews/p4-batch957-965-architect.md`); `engine/ci/nightly.ron`; `verify/gates/engine.ron` (each gate's `triggers` and `timeout_s`); `euc_verify/src/bin/euc-verify.rs` (`suite`, `--only`); `euc_build/src/ci.rs` (`CiPipeline`, `PipelineStep::time_limit`); `xtask/src/main.rs` (`check_plan`).

**Change.** `engine/ci/nightly.ron` (protected); `euc_verify/src/bin/euc-verify.rs`; `euc_build/src/ci.rs` and `lib.rs`; `xtask/src/main.rs` (`check_plan`).

**API.** `euc-verify suite|run --except GATE` (repeatable). `euc_build::GateTime { id, triggers, timeout_s }` with `GateTime::load(project)`, `euc_build::step_limit_problems(&CiPipeline, &[GateTime], &CiSettings) -> Vec<String>` and `GATE_STEP_MARGIN_MIN` (30 minutes).

**Steps.**
- Give the long gates (`gate.fuzz`, `gate.mutation`, `gate.cargo_fuzz`) a `ci/nightly.ron` step
  each, `Verify(["run", "--trigger", "nightly", "--only", <id>])`, with `timeout_min` equal to
  the gate's `timeout_s` plus a build margin.
- Run the rest in "nightly gates" through a new `euc-verify run --except <id>`.
- A pipeline check (the budgets or build plan check) that fails when a step's `timeout_min` is
  below the sum of its gates' `timeout_s` plus the margin, so a new gate cannot silently overrun
  its step.
- Both files are protected, so a person or the delegated qa-lead signs the change. Until it
  lands, whoever runs the nightly by hand reruns the gates a cut-off step left with `--only`.

**Tests.** `euc_verify/tests/nightly_gates.rs` `except_leaves_the_named_gates_out` (the binary's suite without the named gates; an unknown gate refused). `euc_build` `a_step_whose_limit_is_below_its_gates_sum_is_a_problem` (one minute short fails, exact passes, split steps, a verify step with the default limit, an unknown gate, a by-change step unchecked) and the nightly pipeline test, which asserts the real pipeline and gate files have no problem.

**Settings.** None.

**Done when.** A nightly run gives each long gate its own step and limit, `--except` leaves the
named gates out, and the check fails on a step whose limit is below its gates' sum.

**Review.** The gate file is read for `id`, `triggers` and `timeout_s` only, the rest left to euc_verify; the margin is a check constant, not a setting; both changed files are protected, so the qa-lead or a person signs.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md).

**Built (review).** The long gates have steps of their own in `engine/ci/nightly.ron`: `gate.fuzz` 210 minutes, `gate.mutation` 240 and `gate.cargo_fuzz` 90 (each `timeout_s` plus 30), and "nightly gates" runs the rest with `--except` under 540 minutes, their sum (510) plus 30. `euc-verify` takes `--except`; `xtask check-plan` checks every `run --all` and `run --only` step of both pipelines against the gate files and fails when a limit is short (checked: 539 fails). Still open: a failing step stops the steps after it, as before, so a red "nightly gates" step leaves the long gates unrun; the qa-lead signs `nightly.ron`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 10: MARK; built in #1071 (`35b42a676`). Retro read, with the delegated qa-lead sign-off on `ci/nightly.ron`, the one protected file it changes (no gate file changed). The long gates have a step and limit each (`gate.fuzz` 210, `gate.mutation` 240, `gate.cargo_fuzz` 90 minutes) and the rest run with `--except` under 540; `except_leaves_the_named_gates_out`, `a_step_whose_limit_is_below_its_gates_sum_is_a_problem` and `the_nightly_pipeline_runs_every_nightly_gate_the_starter_check_and_the_web_steps` pass, and main's build plan check holds the real files. No host runs the nightly on a schedule yet. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### VER-49 The 3D web smoke's golden

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-32, POST-30, VER-36 | done |

**Goal.** Filed by `reviews/ver32-webgpu-bug-ruling.md`. Take the 3D fixture's WebGPU golden on
the gate host (SwiftShader on Linux, at the fixture's size). The frame is a fixed index after the
pipelines settle, so TAA's jitter phase is the same each run. The qa-lead approves it. Store it
under `goldens/web/` beside VER-36's, apart from the lavapipe goldens, and from then on a missing
golden fails the step. Set the FLIP threshold from two runs on the gate host and one on another
Chromium build, and record all three. The image is the screenshot, which xtask's own launch draws
(VER-32), held to the page's readback within 2 as VER-40's check does. The smoke is
`xtask web-3d`.

**Tests.** The smoke compares with the stored golden. A missing golden fails and names the path.
The WebGPU golden against the native lavapipe image is within the cross-backend threshold POST-30
recorded.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md), VER-32, VER-36, POST-30.

**Built.** The golden is `goldens/web/web_3d.png` (640 by 360, the fixture's `SIZE`), the screenshot of the settled frame of run 1 on the gate host: headless Google Chrome for Testing 158.0.8127.88, WebGPU on SwiftShader (`google swiftshader`), Linux. The qa-lead approved it in `reviews/p4w-pr1062-review.md`, and `engine/asset-allowlist.ron` lists it. It is the Low preset at render scale 0.67 (the page logs `euc: first frame quality Low, render scale 0.66`): a page with no saved settings takes SET-14's first-launch ranking, which gives a software adapter Low, and `r.post.scale` defaults to 0.67; the fixture does not state either yet (VER-62). `xtask web-3d` compares the screenshot with it after the page's checks (`web_3d::GOLDEN_3D`, `web_3d::golden_check`, `flip_passes` in main.rs, which the 2D smoke shares): a missing golden fails naming its path, a blank screenshot fails, a screenshot of another size fails naming both sizes, and SwiftShader on the CPU (`swiftshader` and `(cpu` in the adapter line) is held to `verify.golden.image_*` (mean 0.01, p99 0.1). Any other adapter follows the 2D smoke's rule (`web::golden_verdict`, the #907 review's E2): on Linux with the default switches an unnamed or other adapter fails, naming it; anywhere else, or with `EUC_SMOKE_CHROME_ARGS` set, the compare is skipped with a line naming the adapter. A GPU draws another preset, so there is no 3D hardware compare until VER-62 pins the preset and a person amends the Goldens section. The last line is `web smoke 3d: the screenshot matches goldens/web/web_3d.png (VER-49)` (it named the golden as skipped before). The screenshot stays held to the page's readback within 2 at the points judged right (VER-40's check), as before. The threshold is the default one, from five runs, all against run 1 by FLIP: run 2 on the gate host mean 0.0014, p99 0.0130, max 0.0367; run 3 on the gate host (through the new compare) mean 0.0015, p99 0.0135, max 0.0373; run 4 on another Chromium build, Playwright's `chrome-headless-shell` (the same version 158.0.8127.88) mean 0.0024, p99 0.0204, max 0.0721; the review's run on Chrome for Testing 153.0.8010.12 on another host mean 0.0070, p99 0.0349, max 0.1711. Every point stayed right in every run. The threshold is never widened to absorb a Chrome version's drift: when the gate host's Chrome moves and the step fails, the golden is retaken on the new version and a person or the qa-lead approves it, with the old and new FLIP against each other recorded. Tests: `web_3d::tests::a_missing_golden_fails_naming_its_path`, `the_golden_is_compared_only_with_a_drawn_swiftshader_shot_of_its_size`, `an_unnamed_or_gpu_adapter_fails_on_linux_and_is_skipped_elsewhere`, `the_golden_is_the_fixtures_size_and_in_the_protected_folder` and `the_last_line_names_ver_49_and_each_known_bad_point`. The Tests line's compare against the native lavapipe image moved to VER-62: the native `--shot` draws High at full scale, so today's gap (mean 0.0497, p99 0.2353) is the preset, not the backend, and it sets no threshold and files no shadow WP (`reviews/p4w-pr1062-review.md`, section 2). Logs: `ci-logs/p4w/ver49/` on the project files (`ver49-runs.log`, `ver49-golden-runs.log`, each run's shot and console, `native3d.png`, and `cmp3d.png` with the web frame above the native one).

Still open:
- VER-62: the fixture pins its preset and render scale, and native is compared at the same ones.
- VER-63: the web smokes name the browser's version.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep5-ruling.md` row 8: MARK WITH CARRY (VER-23: the 3D page's look on a real GPU); built in #1062 (`57b651785`), the golden approved by the qa-lead in `reviews/p4w-pr1062-review.md` (APPROVE WITH CONDITIONS; C1 to C3 met on main: an unnamed or GPU adapter fails on Linux with the default switches and is skipped elsewhere, the Built paragraph names the preset, and VER-62 and VER-63 are filed); `xtask web-3d` matched the golden at main `57b651785` in Chrome for Testing 153 on SwiftShader (mean 0.0070, p99 0.0350; `ci-logs/dm/main-57b65178-restamp.log`), and the browser smoke, whose handler #1062 also changed, passed there (`ci-logs/dm/sweep5-websmoke-57b651785.log`); #1062 does not touch the gate runner (rule (d) v3: no item `fn ci` reaches by name changed); the rest of the base is main `178b609e0`'s full ci (`ci-logs/dm/main-178b609e-full-ci.log`, "ci ok"), restamped to `57b651785` under rule (d) v3 by fmt, xtask's clippy and tests, check-provenance, check-plan, check-settings, check-deps and the docs readers. Every dependency is `done`.

### VER-51 A new pipeline cannot land outside the web-storage cover

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | VER-42 | done |

**Goal.** Filed by `reviews/ver32-protected-signoff.md`. Twice a PR created a pipeline the
committed `ci/web-storage-targets.ron` does not cover (SET-14 #933, `euc_rhi.timed_pass`; REND-44
#1002, `test.paint`). The pre-merge step passed both times, and only a later `--full` found it,
blocking a done-sweep or VER-32. Afterwards, a change that creates a (label, layout signature)
pair the targets do not create fails pre-merge. The failure names the pair, the test that creates
it, and the smallest edit to the targets. A regenerated cover changes only what it must.

**Scope.** Design ruled in `reviews/ver51-design-ruling.md` (its conditions 1 to 12 are the
spec).
- Inside the `web storage` step, no change to its `pre-merge.ron` command: `--base` (default
  `origin/main`, failing when it does not resolve). Check 1 runs, under the profile, one process
  a test, every test in the 19 crates whose body the diff touches or whose file it adds, and the
  tests that name a changed test helper (at most 40, else listed and skipped). It fails on a pair
  the run's targets do not create, naming the pair, the test and the entry `--update` adds.
  Check 2 scans added non-test code of the 19 crates and `euc_rhi` for pipeline labels (desc
  literals, the listed helpers, same-file consts, `format!` static prefixes) that no seen pair
  carries. A `profile_absent` list, ratcheted by `--full`, holds labels the profile never makes.
- Pipelines labelled `test.*` are outside the cover and the allow-list; no non-test code of a
  crate depending on `euc_rhi` may hold a `"test.` literal (a scan check beside K2 and N1).
- An unlabelled pipeline is logged as `<unlabelled>` and fails the step (a warning until any the
  landing `--full` finds are labelled, under a filed WP).
- `web-storage --update`: add-only, from the targets and the changed tests. `--full --update`:
  keeps current entries, adds the cheapest for missing pairs, drops only what no longer
  contributes. Both write every comment and the header (run, commit, log). Plain `--full` stays.
- `--full` prints the labels the scan cannot account for and the scanned labels no test creates.
- `ci/web-storage-targets.ron` and the step stay qa-lead paths.

**Done when.** Plants in `euc_post`, each then removed, with the step passing again:
(a) a test creating a pipeline labelled `post.ver51_plant` with one storage buffer fails the
step, naming `post.ver51_plant#<sig>` and the test; `--update` adds exactly that entry;
(b) the same pipeline labelled `test.ver51_plant` passes and `--update` adds nothing;
(c) an engine pipeline with a literal label and no test fails check 2, and one built with
`format!("post.ver51_{}", ..)` fails it too; (d) `"test.ver51"` in non-test code fails the
prefix check; (e) a helper change reaches its test through condition 3. Unit tests: the
`profile_absent` ratchet, an empty-label line parsed as `<unlabelled>` and reported, `--full --update` idempotent
and keeping entries over a cheaper re-pick. One `--full --update` at the landing head is
logged, and its diff only drops `test.*`-only entries and refreshes comments. The step's time
with plant (a) is logged under 10 minutes. `cargo run -p xtask -- ci` passes.

**Built.** As the ruling's conditions 1 to 12 and the review's C1 to C7
(`reviews/p4w-pr1064-review.md`), in `xtask/src/web_storage.rs` and a new
`xtask/src/web_storage/changed.rs` (the diff, the functions, closures and named items of a file,
label sites, the tests a change reaches); `pre-merge.ron` and `main.rs` are unchanged. Logs are in
`ci-logs/p4w/ver51/`, on lavapipe. The first runs were at WIP commits kept on the evidence ref
`claude/p4w-ver51-evidence` (`0393ab26f` to `04d997fdf`; the PR's first commit has the same
`engine/xtask` tree as `04d997fdf`); the runs named `final-*` are at `1c398fc06`, the last
commit that changes code (later ones change docs only), stamped with its commit and
`git status`, and the targeted gate is `ci-logs/p4w/ver51-targeted-1c398fc06.log`.
- The clean step: `r0-clean.log`, and `final-clean.log` at the head.
- (a) A test in `euc_post/tests/gpu.rs` creating `post.ver51_plant` with one storage buffer
  fails check 1, naming `post.ver51_plant#67b051`, its test and the entry `--update` adds;
  `--update` adds exactly that entry (`86 entries, 1 added`): `ra-plant.log`, `ra-update.log`,
  and at the head `final-a-plant.log` (the step's tests run in 129 s, 475 s with the build) and
  `final-a-update.log` (`75 entries, 1 added`).
- (b) Labelled `test.ver51_plant`, the step passes and `--update` adds nothing: `rb-plant.log`,
  `rb-update.log`, `final-b-plant.log`, `final-b-update.log` (`74 entries, 0 added`).
- (c) An uncalled engine helper in `euc_post/src/feature.rs` building `post.ver51_engine_plant`
  and `format!("post.ver51_{}", 2)` through the file's own `compute` helper fails check 2 on both
  lines: `rce-plant.log`, `final-ce-plant.log`.
- (d) `const VER51_PLANT: &str = "test.ver51";` in `euc_post`'s non-test code fails the
  condition 6 scan before anything builds, naming `crates/rendering/euc_post/src/feature.rs`
  relative to the engine: `rd-plant.log`, `final-d-plant.log`. The scan covers `euc_rhi`, the crates
  with a normal dependency on it, and the step's 19 crates (so `euc_vfx_canvas` too).
- (e) A changed line in a test helper reaches the tests that name it or a helper that does, and
  the log names each one: `rce-plant.log`, and at the head `final-e-plant.log`, where changes in
  `gpu_map` and `unpack_10` reach 2 targets (run in the targets' run) and
  `hdr10_output_is_rec2020_with_the_pq_curve` through `unpack_10`, which runs alone.
- The landing `--full --update`, `full-update.log`: 2,569 tests one a process in 4,113 s, 581
  pairs (566 other than `test.*`), none over 8, no unlabelled pipeline, so `UNLABELLED_FAILS`
  stays on and no WP is filed. It dropped 11 entries whose only unique pairs were `test.*`,
  added none and rewrote every comment: 74 entries (287 s alone) against a fresh greedy cover of
  74 (286 s). Its audit lists 310 labels the scan cannot account for (VER-65) and 3 scanned
  literals no test creates, `geometry.cull.vis`, `geometry.cull_late.vis` and
  `geometry.vis_late_begin`. They are built only above 8 storage buffers a stage, so the qa-lead
  put them on `profile_absent` (review C4).

Choices made here, confirmed in review:
- The desc types are `GraphicsPipelineDesc` and `ComputePipelineDesc` (the ruling says
  `RenderPipelineDesc`, which the tree does not have).
- A file's own helpers, functions and closures, are found in that file at each run; only the
  helpers other files call are listed in `scan::LABEL_HELPERS` (two, in `euc_lighting`'s
  `gpu.rs`), and the step itself fails when that list and the tree differ. A crate's `&str`
  consts are read across its files, and a changed const's line reaches the labels that name it.
- Check 1 skips a reached test that is already a target (its pairs are in the targets' run), and
  such a test does not count toward `INDIRECT_MAX`.
- A blank or comment-only added line outside a function reaches no test. A changed `const`,
  `static`, `struct`, `enum`, `type` or `use` in test code reaches the tests that name what it
  brings in; only a line in no named item (a macro call, a glob `use`) reaches its whole file.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the web storage step), VER-42, VER-46.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep5-ruling.md` row 1: MARK; built in #1064 (`53e8fa2f8`; PR head `df62429d9`), design `reviews/ver51-design-ruling.md`, reviewed in `reviews/p4w-pr1064-review.md` (APPROVE WITH CONDITIONS; C1 to C7 met on main: the evidence ref `claude/p4w-ver51-evidence` holds `04d997fdf`, the `final-*` runs and `ci-logs/p4w/ver51-targeted-1c398fc06.log` are stamped at `1c398fc06`, whose later commits change docs only, `profile_absent` holds the three vis-cull labels, the step checks `scan::LABEL_HELPERS` itself, and VER-65 is filed); plant (a) logged at 475 s with the build, under 10 minutes; the qa-lead's sign-off of the targets file is the review's; on main `178b609e0`'s full ci (`ci-logs/dm/main-178b609e-full-ci.log`: `xtask ci` with `EUC_REQUIRE_GPU=1` on llvmpipe and the Khronos validation layer on, killed by the container's 2-hour limit during the determinism step and resumed once by `xtask ci --resume` at the same HEAD and tree with clean porcelain; every one of the 58 steps passed, the browser steps in Chrome, Miri skipped as not installed, which `xtask miri` allows when no `MIRI_PATHS` file changed; "ci ok", exit 0); main has since moved only by #1062 and #1068, which the ruling's base section covers, and the marking's gate ran the docs readers. Every dependency is `done`.

### VER-52 `xtask web-budget`: a web build's load, frame, memory and download figures in Chrome

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | VER-31, PKG-24, VER-32 | done |

- Provisional on: VER-32 (done), per the ruling.

**Goal.** Filed by `reviews/ver33-tooling-scope-ruling.md`. `cargo run -p xtask -- web-budget
<site>` (or `--url <https URL>`) plays a web build in desktop Chrome over the DevTools protocol on a
throttled link. It records first frame, frame times, main-thread time per frame, memory and
compressed download, over cold and warm loads and repeat runs, with the machine's fingerprint. It
prints each figure against web-play.md's Targets, read from the `verify.web.*` settings, and saves a
report. It never gates. VER-33's person run uses it.

**Read first.** The ruling above; web-play.md ("Targets", "Checking it"); VER-31, VER-32, VER-40
and VER-43; `xtask/src/cdp.rs`; `xtask/src/web.rs` (`serve`, `answer`, `byte_range`,
`precompressed`, `check_precompressed`); `xtask/src/cross_build.rs` (`TICKS_KEY`, how xtask
resolves a verify setting); `euc_verify/src/settings.rs`; `euc_client/src/web.rs` (`started`) and
`run.rs` (REND-47).

**Change.**
- `xtask/src/web_budget.rs` (new) and `main.rs` (the subcommand).
- `cdp.rs`: a hardware launch, headed, with no SwiftShader, unsafe-WebGPU, vsync or frame-rate
  flags, and network conditions.
- `web.rs`: a range answer reads only its range; a budget mode sends hashed release files
  cacheable and immutable, and the page `no-cache`.
- `euc_client/src/web.rs`: `started()` marks `euc:first-frame` once, in every build.
- `euc_verify/src/settings.rs`: the `verify.web.*` key constants.
- `verification.settings.ron`.
- The verification module spec: a "Web budgets" heading and Implementation status.
- The client spec's Implementation status.
- web-play.md: Targets names the keys; no number changes.
- progress.md: the verification and client rows.

**Steps.** As the ruling's Q2 and Q3 set out:
- Find Chrome stable first; Playwright's Chromium only with `--allow-chromium`.
- Headed by default; `--headless` only for the software self-check.
- Canvas pinned to 1920×1080 at a device scale of 1 unless `--native-size`.
- Throttle before navigation.
- 3 cold runs (a fresh profile each) and 3 warm runs (a reload in the same profile).
- A settle period, then a measured window: rAF intervals, rAF callback time,
  `Performance.getMetrics` deltas, and the display refresh measured first.
- The page visible and focused throughout, or the run is invalid.
- Memory sampled each second (wasm, JS heap, renderer and GPU process footprints, with their
  source).
- Download from `Network.loadingFinished`, split at first frame and by kind.
- The console's `euc:` lines kept, and one screenshot.
- The report as `euc.web_budget.v1` in `<target>/web-budget/<UTC stamp>/` (`--out` overrides).
- `--targets 3d|2d`, default 3d.
- On a software adapter, figures are "not judged".
- Exit non-zero only when the run itself failed: no first frame within the start limit, a page
  error, a `gl` backend under `--targets 3d`, or a hidden page. Never on a missed target.

**Tests.** Synthetic and deterministic. No timing assertions, no network beyond loopback (rule 11).
- `frame_statistics_from_known_intervals`: median, p95, p99, worst frame, and the share over the
  target.
- `first_frame_bytes_split_at_the_mark`: from synthetic Network events.
- `figures_are_judged_against_the_settings_targets`: with a project `config/verification.ron`
  overriding a key.
- `a_software_adapter_is_not_judged`.
- `a_hidden_page_invalidates_the_run`.
- `a_gl_backend_fails_a_3d_run`.
- `the_report_matches_its_schema`.
- `a_range_answer_reads_only_its_range`: a file larger than the range; the bytes and
  `Content-Range` are right, and the server never reads past the range.
- `budget_mode_sends_hashed_files_immutable_and_the_page_no_cache`.
- `started_marks_the_first_frame_once`: in `xtask wasm-test`.

**Settings.** The `verify.web.*` rows in the ruling's Q4, `live: true`, read by xtask through
`euc_knowledge` with their constants in `euc_verify/src/settings.rs`.

**Done when.**
- The tests pass.
- `cargo run -p xtask -- check-settings` passes.
- `cargo run -p xtask -- ci` passes.
- `ci-logs/p4w/ver52-*.log` holds one headless SwiftShader run of the 2D fixture and one of
  VER-32's 3D fixture (`--runs 1 --warm 0`), each with its report folder.
- The docs listed under Change are updated.

**Review.**
- Nothing gates on a figure.
- No target number is written outside `verification.settings.ron`.
- The mark is in release builds and fires once.
- The hardware launch adds no SwiftShader or unsafe flags.
- No game's name or content is in the engine or its tests.
- The range fix is covered by a test.
- Main-thread time and process memory are present, not stubbed.

**Built.** As the ruling's Q2 and Q3 set out; the verification spec's Implementation status says what it measures. Changes from the plan: the mark's wasm test could not run under `xtask wasm-test`, because `euc_client`'s library tests need its default features and native dev-dependencies on wasm32 (rustls does not build there), so `xtask web`'s smoke checks instead that the page holds exactly one mark, on both backends (`the_smoke_wants_exactly_one_first_frame_mark`); the wasm memory is read once at the window's end through `Runtime.queryObjects`, since `Runtime.getHeapUsage`'s backing stores do not include it; and a page whose loading line went without a mark stops the wait at once (a build older than VER-52). Tests: 12 in `web_budget::tests` (among them `figures_are_judged_against_the_settings_targets`, `a_software_adapter_is_not_judged`, `a_hidden_page_invalidates_the_run` and `first_frame_bytes_split_at_the_mark`), `a_range_answer_reads_only_its_range`, `budget_mode_sends_hashed_files_immutable_and_the_page_no_cache` and the smoke's mark check. SwiftShader evidence (`ci-logs/p4w/ver52-swiftshader-*.log` and report folders, headless, `--runs 1 --warm 0 --window 10`): the 2D fixture's first frame 1.91 s, frames median 16.7 ms, p95 33.4 ms, renderer 112 MiB, wasm 26 MiB, 10.00 MB; the 3D fixture's first frame 16.89 s, renderer 391 MiB, GPU process 1703 MiB, wasm 274 MiB, 14.68 MB, and no frame inside the 10 s window at 1920×1080 on SwiftShader (no screenshot either). The 3D fixture serves no package, so its run has no range bytes; the range fix is covered by its unit test. In this container `google-chrome-stable` is a shim for Playwright's Chromium, which the report records by path. `xtask ci` was not run whole, per the project's CI policy: the gate log lists the targeted steps. The review's follow-up (`reviews/p4w-pr1039-review.md` C1 to C8): the binding limit also reads TaskDuration per frame, and the summary prints TaskDuration and ScriptDuration (cold and warm medians); "not at 1080p" labels; the launch arguments and the display's size and device scale in the fingerprint; the minimum, maximum and spread across runs; the frame probe read before `queryObjects`; and the two statements in the verification spec's Implementation status (the proposed web-play.md wording on the GPU process and tab memory, and that the client exposes no WPART-34 cell-arena figure, so VER-20's bullet stays manual). Tests `a_run_off_the_target_canvas_is_labelled_not_at_1080p` and `the_summary_gives_the_spread_across_runs`, and the binding-limit test's task-time case. The 2D evidence was rerun at the follow-up head with `--warm 1` (`ci-logs/p4w/ver52-swiftshader-2d-2.log`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 6: MARK; built in #1039 (`a9aac7a76`), filed in #1037, reviewed in `reviews/p4w-pr1039-review.md` (its conditions met); C1 to C8 met at the PR's head (`ci-logs/p4w/ver52-swiftshader-2d-2.log`, `ver52-targeted-a8e035682.log`); the hardware run is VER-33's; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### VER-55 The web smoke without a browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-31, PKG-24 | done |

**Goal.** Filed from a game's feedback: `xtask web --smoke` (and its `--package` form, which
smokes `euc-package`'s web release) cannot run without Chromium, so the game checked its build
with a Node script of its own. `xtask web --smoke --no-browser` builds the same folder (the web
release with `--package`, where a missing binaryen means no `wasm-opt`, said in the report) and
checks without a browser that every import of the wasm is provided by the JS glue the page loads,
and that every wasm export the JS calls exists. A browser smoke run without Chromium names the
no-browser mode instead of only failing.

**Read first.** VER-31, PKG-24 and PKG-27; `xtask/src/web.rs` (`Args`, `smoke_missing`, `page`);
`euc_package/src/web.rs` (how the release renames the module and wasm).

**Change.** `xtask/src/web_static.rs` (new): a wasm reader for the import and export sections, and
a small JavaScript tokenizer that reads the page's module imports, the module's exports and
snippet imports, the object `__wbg_get_imports` returns, and the module's `wasm.<name>` reads.
`web.rs`: `--no-browser`, `smoke_missing_for`, the hint. `main.rs`: the mode, and a `web` step
with `--no-browser` does not count as playing a page. No new crate: `wasmparser` is not in the
lock.

**Tests.** Hand-built wasm modules (no wat): a missing import and a missing export each fail
naming the name; the 0.2.130 glue shape and the older `imports.wbg.*` shape both read; a site's
page, module, snippets and wasm are found from `index.html`, hashed names included.

**Settings.** none.

**Done when.** The tests pass; `cargo run -p xtask -- web --smoke --no-browser` and the same with
`--package` pass in a container without binaryen; `cargo run -p xtask -- check-plan` passes.

**Review.**
- The `browser smoke` step in `xtask ci` is unchanged: it still plays the page, and a missing
  Chromium still fails it unless `--allow-missing chromium`.
- The no-browser pass says nothing was played.
- No game's name or content is in the engine or its tests.

**Spec.** [web-play.md](../../web-play.md) ("Checking it"); the verification spec's
Implementation status.

**Built.** As the Change says. `--no-browser` is a mode of `--smoke` only and takes no
screenshot path; the fixture's golden is not compared in it. The module is the page's import
holding `__wbg_get_imports`; the wasm is the one `.wasm` name in it (two fail as ambiguous).
Every miss is listed, one per line. A browser smoke without Chromium, when nothing else is
missing, fails with a second line naming `--smoke --no-browser`; the ci step's failure line names
it too, and the step is not replaced by it. Tests: 7 in `web_static::tests`
(`a_missing_import_fails_and_names_it`, `a_missing_export_fails_and_names_it`,
`the_glue_provides_every_import_and_calls_only_exports`, `the_older_imports_shape_is_read_too`,
`the_wasm_reader_lists_imports_and_exports`, `the_page_and_module_imports_and_exports_are_read`,
`a_site_is_checked_from_its_page`), `web::tests::the_no_browser_smoke_parses`, and a case in
`browser_step_tests`. Run in a cloud container without binaryen (wasm-bindgen 0.2.130, Node 22
present but unused): `web --smoke --no-browser` passed on the fixture (872 imports, 33 exports
called; Node's `WebAssembly.Module.imports` gave the same counts), and with `--package` on the
hashed release, whose report said `wasm-opt: not installed`. `xtask ci` was not run whole.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 12: MARK (the HOLD released by the stamped log its addendum A3 named); built in #1045 (`e7c870d2f`); no PR review: its Review items checked in that ruling; its four runs at `15e8fcc03` with `wasm-opt` absent from `PATH`, in `ci-logs/p4w/ver55-ver57-15e8fcc03.log` (`EVIDENCE EXIT: 0`; `reviews/done-sweep/sweep2-brief.md`, third note); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### VER-56 Step the browser soak from animation frames

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | todo |

**Goal.** It starts once VER-34 has landed (P4w, a later milestone, so not listed as a
dependency). VER-34's browser client steps from a 4 ms page timer, because headless Chromium in the
cloud container gives its page 15 animation frames a second (66.6 ms) while a session runs,
though the same page with no session gets 60 Hz, visible and focused, and the page's own step
takes about 2.5 ms. A game's page steps from `requestAnimationFrame`, so the soak should too.
Filed from the #1044 review's C5 ruling (delegated under Ollie's standing instruction).

**Change.**
- Find what caps the frames: the page draws nothing (VER-52's drawing fixtures get 16.7 ms
  frames on SwiftShader), the WebTransport session, the DevTools calls, or a Chromium setting.
  Record each probe and its numbers.
- If a launch flag, a drawn frame or a page change lifts the cap without a certificate-bypass
  or QUIC-forcing switch, make `pace=raf` the soak's default and judge the browser client
  paced from its frames.
- Until then, the soak's summary warns when a run paced from the timer saw frames under 20 ms,
  so the switch is noticed.
- If `pace=raf` becomes the default, run the step five times at the new pace and read the three
  `verify.soak_udp.browser_*` bounds against them as VER-61 did, before the switch merges
  (`reviews/ver61-bounds-ruling.md`). 17 and 34 ms are one and two 60 Hz frames, so a page still
  capped at 15 Hz is expected to fail them; that is a reason not to switch, not to loosen them.

**Done when.** A UDP soak with a browser client passes paced from `requestAnimationFrame`, or
the cause is recorded with the evidence that it cannot be lifted in a headless run.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (net soak);
[web-play.md](../../web-play.md) ("Checking it").

### VER-57 `xtask web --page`: check a game's own page without a browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-55 | done |

**Goal.** Filed from a game's feedback: `xtask web --smoke --no-browser` (VER-55) checks only the
`index.html` it writes, but a game kept a page of its own, whose imports, the names it calls on
the module and on the wasm's exports, the files it names and the `.wasm` it loads went unchecked.
`--page <file>` checks that page against the build's JS glue and wasm.

**Read first.** VER-55; `xtask/src/web_static.rs`; `xtask/src/web.rs` (`Args`); `main.rs`'s
`web`.

**Change.** `web_static.rs`: `check_page` and `PageCheck`, an HTML start-tag reader (comments
skipped, script bodies not read for tags), import bindings (default, namespace, named, and
`await import(…)` bound or destructured), the names read off a namespace or off what init
returns, and the files a script loads by a literal. `web.rs`: `--page`. `main.rs`: the check runs
after the build in both smoke modes, and without `--smoke` too. Docs: web-play.md, the guide's
web page, `what-to-use.md`, the verification spec, `progress.md`, the make-a-game skill.

**Steps.** Paths are read from the page's folder as the site's root (a leading `/` too); URLs
elsewhere (`https:`, `//`, `data:`, `blob:`, `#`) are skipped. Checked:
- every `src` and `href` of a tag but `<a>`, and the `euc-content` and `euc-content-variants`
  metas, names a file that is there;
- every module script (inline or `src`) imports files that are there, takes only names its module
  exports (named imports, `ns.name` off a namespace, destructured `await import(…)`), and loads
  files that are there by `fetch("…")`, `new URL("…", import.meta.url)` (from the script's
  folder) and any `.wasm` literal;
- exactly one wasm-bindgen module (holding `__wbg_get_imports`) is imported; its snippets are
  there; the wasm the page hands init (or the module's default) matches it by `check_glue`;
- every name read off what init returns (`const w = await init(…); w.name`, `initSync`,
  `ns.default`) is a wasm export.

**Tests.** Fixture pages written by the tests: one that passes (two module scripts, a namespace
and a dynamic import, a stylesheet, a fetched level, a `new URL` icon, the content meta); a
missing wasm export, a missing module export and a glue against a wasm without what it calls each
fail naming the name; missing files fail naming each; the page xtask writes passes as a game page;
the tag and binding readers.

**Settings.** None.

**Done when.** The tests pass; `web --smoke --no-browser --page <copy of the written page>` passes
and fails on a page that reads a missing export; `check-plan` passes.

**Review.**
- Static only: a page that names a file through a computed string is not followed.
- The browser smoke still plays the page xtask writes; with `--page` the page is checked
  statically first, in both modes.

**Spec.** [web-play.md](../../web-play.md) ("Checking it"); the verification spec's
Implementation status.

**Built.** As above. With `--package` the page is still checked where it is, against the
files it names (a game page names the unhashed build, not the release). When the page loads a
module other than the build's `game.js`, the run prints a note naming both and goes on. Tests: 5
in `web_static::tests` (`a_game_page_that_holds_together_passes`,
`a_game_page_that_calls_a_missing_export_fails`, `a_game_page_that_names_a_missing_file_fails`,
`the_engine_page_passes_as_a_game_page`, `page_tags_and_bindings_are_read`) and
`web::tests::the_page_and_target_dir_flags_are_read`. Run in a cloud container (wasm-bindgen
0.2.130): `web --smoke --no-browser` on the fixture, then with `--page` on a copy of the written
page beside the site, one in its parent folder importing `./site/game.js` and reading
`exports.memory` off `await init(…)` (both pass), and one reading `exports.not_a_real_export`,
which fails naming it.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 8: MARK (the HOLD released: VER-55 marked in this change, and its Done-when runs logged); built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; its two `--page` runs (pass and fail) at `15e8fcc03` in `ci-logs/p4w/ver55-ver57-15e8fcc03.log` (`EVIDENCE EXIT: 0`; `reviews/done-sweep/sweep2-brief.md`, third note); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### VER-58 `xtask web` builds an outside game under the engine's target

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-31, PKG-24 | done |

**Goal.** Filed from a game's feedback: with no `CARGO_TARGET_DIR`, `xtask web --manifest-path
<game>` built into the game's own `target/`, where cargo also runs build scripts, so a game on a
mount without exec failed with "Permission denied".

**Read first.** `xtask/src/web.rs` (`run`, `Game::read`); `xtask/src/target_guard.rs`;
`starter.rs`'s `step_env`.

**Change.** `web.rs`: `build_target`, `GAME_TARGETS`, `--target-dir`. Docs: web-play.md, the
guide's web page, CONTRIBUTING.md, `progress.md`.

**Steps.** The wasm is built in, by precedence: `--target-dir <dir>`; `CARGO_TARGET_DIR` in the
process or the build's variables (left to cargo); the engine workspace's own target for a game in
it (the fixtures, as before); otherwise `<engine target>/web-games/<workspace folder>-<16 hex of
FNV-1a of its path>`, one per game workspace, kept between runs so a rebuild is incremental.

**Tests.** `a_game_outside_the_engine_builds_under_the_engine_target`: the key, its stability and
its difference for a same-named game elsewhere, each override, and `--target-dir` over all.

**Settings.** None.

**Done when.** The test passes and the fixture smoke builds as before; `check-plan` passes.

**Review.** A game's own `target/` is no longer used by `xtask web` unless `CARGO_TARGET_DIR` or
`--target-dir` names it. Each game workspace gets its own folder, so engine crates are built once
per game (as they were in the game's own target), never shared with the engine workspace's
builds (NETC-27).

**Built.** As above. `xtask web` prints `building in <dir>` when it chooses the folder.
`cargo metadata` and the TLS check are unchanged (they build nothing). Run: the fixture's
no-browser smoke built in the engine's target as before; a copy of the 2D fixture as a workspace
of its own in `/tmp` (path dependencies on the engine) built in
`target/web-games/euc-outside-game-<hash>` with no `target/` in the game's folder, passed the
no-browser smoke, and a second run (with `--page` on a page beside it) rebuilt in 0.2 s.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 9: MARK; built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### VER-59 A crashing test binary names the test that was running

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | done |

**Goal.** Filed by the #1033 gate (`reviews/p4m-pr1053-review.md` C2). When a test binary dies on a
signal, cargo prints only the binary (`process didn't exit successfully: … (signal: 11,
SIGSEGV)`), and libtest's output shows the tests that finished, not the ones running. Finding
which test crashed in RHI-40's crashes took a core-dump loop of hundreds of runs. The binaries
that crashed (the euc_rhi CTS, euc_lighting's `captures`, euc_client's `client_2d`) use plain
`#[test]`, not `euc_verify_harness`'s `#[euc_test]`.

**Scope.** Record each running test in a fixed static table, written without allocating: for a
plain `#[test]` GPU test in `Device::headless_for_test` and `Device::for_test`, which every GPU
test calls (VER-21), keyed by the thread name (libtest names a test's thread after the test);
for `euc_verify_harness`'s `#[euc_test]` at the test's start and end. A fatal-signal hook
(async-signal-safe: pre-formatted lines and `write(2)`) prints the tests still running when the
process dies. It chains to `euc_platform`'s crash handler and alternate stack (PLAT-20, PLAT-21)
and does not replace them. Tests and the gate are otherwise unchanged.

**Done when.** A SIGSEGV raised in a plain `#[test]` GPU test (after `Device::headless_for_test`)
and one in an `#[euc_test]` fixture each print that test's name under `cargo test`, and
`euc_platform`'s crash report still follows; `cargo run -p xtask -- ci`.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (test harness).

**Built.** The table lives in `euc_platform::running_test`, beside the crash handler it works
with, since `euc_rhi` already links platform and nothing below it needs the record:
- **The table.** `RUNNING_TEST_SLOTS` (64) fixed slots of `RUNNING_TEST_NAME_BYTES` (192), all
  atomics, claimed and freed without allocating. `enter(name)` records a name until its guard
  drops; a test past the 64th is counted in `dropped()`. `enter_this_thread()` records the
  calling thread's name until the thread ends, once per thread (a thread-local guard), and
  nothing for an unnamed or `main` thread. `running_tests()` lists them (it allocates; for tests).
- **The plain `#[test]` GPU tests.** `Device::headless_for_test` calls `enter_this_thread()`
  before it makes the device, and `Device::for_test` (for a device a test made its own way) calls
  it first, so a GPU test that takes its device through either is named by its libtest thread.
  `Client::headless` makes its device with `Device::headless_with`, so it does not record:
  euc_client's tests make their clients with the new `Client::headless_for_test`, which records
  and then calls it, and `client_2d`'s offscreen `run` test records itself first. A test elsewhere
  that calls `Device::headless_with` or `Client::headless` directly is not named.
- **`#[euc_test]`.** `run_test_logged` and `run_deterministic` hold `enter(meta.name)` (the
  module path and name) for the body, through `euc_verify_harness`'s new default feature
  `watch` (an optional, default-features-off `euc_platform`). Crates below platform already take
  the harness with `default-features = false`, which leaves `watch` out with the fixtures.
- **The hook (Unix).** The first record installs, once, a handler for `SIGSEGV`, `SIGBUS`,
  `SIGILL`, `SIGFPE` and `SIGABRT` (`SA_SIGINFO | SA_ONSTACK`, so it runs on the thread's
  alternate stack, PLAT-20, with all five signals blocked while it runs, as `CrashHook`; not
  under Miri) that writes `euc: the process died of a fatal signal while this test
  was running: <name>` for each live slot with a stack buffer and `write(2)`, then chains to the
  action it replaced: the default (put back and raised again), or a handler, called with the
  shape its flags declare (std's stack-overflow handler, or `CrashHook`'s when that was installed
  first); if that handler put the default back and returned, the signal is raised again so a
  raised (not faulting) signal still ends the process. `CrashHook`'s own handler writes the same
  lines before its report, for a hook installed after the first record, and the lines are
  written once per process whichever runs first. On Windows the table is kept and nothing is
  written.

Tests: `euc_platform` `tests/crash.rs`: `a_plain_test_that_segfaults_is_named` (a plain test's
thread recorded, `SIGSEGV`, its name printed once), `an_euc_test_that_segfaults_is_named` (an
`#[euc_test]` fixture: `crash::child_segfaults_in_an_euc_test`), and
`a_crash_report_follows_the_running_test_line` (with `CrashHook` installed before and after the
record: the line once, then the report with `Signal(SIGSEGV)` on the crashing thread); the unit
tests `a_test_is_recorded_while_its_guard_lives` and `a_long_name_is_cut_and_a_thread_records_once`.
`euc_rhi` `tests/crash_names_test.rs`: `a_crashing_gpu_test_is_named` (a `SIGSEGV` after
`Device::headless_for_test` in a child test, its name printed). `euc_client` `tests/client.rs`:
`a_headless_test_client_records_its_test` and `every_headless_test_client_is_recorded` (no test
file calls `Client::headless` itself, and one that runs a game offscreen records first). Mutation: with the writer
disabled, all four child-process tests fail (`ci-logs/p4m/ver59/mutation-no-writer.txt`). The
existing crash tests (43 in `tests/crash.rs`) pass unchanged.

Still open, carried to VER-68: the lines do not say which thread faulted, the hook's read-then-set
install can race `CrashHook`'s, and Windows writes nothing.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1091. What the lines do not yet say is VER-68. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### VER-60 A touch page for the phone checks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | INPUT-19, INPUT-20, UI-23, UI-24, UI-25, UI-26, KERN-46, KERN-47, KERN-48 | done |

**Goal.** Filed by `reviews/done-sweep/sweep2-b-ruling.md` row 6 (UI-23), as VER-57 there,
widened by `reviews/done-sweep/sweep2-d-ruling.md`; renumbered at marking, since #1052 took
VER-57 and VER-58 and #1053 took VER-59. VER-23 carries phone and touch-screen checks for
PLAT-37, PLAT-38, INPUT-19, UI-23, INPUT-20, UI-25, KERN-47 and KERN-48, but no page in the
engine uses the touch controls: the web fixtures press a key or lock the pointer, KERN-46's
`PanelSample` is not wired to a binary, and VER-57's `--page` checks a page without making one.
A person with a phone needs one page to load. KERN-48's `TouchCanvas` exists to make a 2D game's
browser build smaller than `TouchUi` through `update_ui`, and that saving has not been measured.

**Scope.**
- A fixture crate `engine/xtask/fixtures/web_touch` that runs as a page (`xtask web
  --manifest-path ...`) and natively (`cargo run -p web_touch`): `PanelSample`'s monospace panel
  at `Client::ui_scale` and the touch controls over `thumb_layout` at the same scale (one stick,
  three buttons "Aim", "Mode" and "Act", the first aiming), with rows for `pointer_kind()`,
  `Client::page_hidden()`, `ui scale`, the game time, each control's value, held time, aim and
  the stick's last tap; a marker at `Client::cursor_canvas`; a quiet looping chip tune the
  fixture writes itself, started by the first gesture; and an `euc: touch ...` log line per
  finger, button and tap event.
- `Control::TouchTap(TouchStickId(0))` bound with `Trigger::Pressed` moves the marker to the tap.
  "Mode" toggles a mode that relabels the buttons in place (`TouchUi::set_buttons`) and hides
  "Act" (`set_touch_button_hidden`).
- Panel rows the pointer clicks cycle: `input.touch_controls` (Automatic, On, Off), `ui.scale`
  (1, 1.5), the prompt's `force_prompt`, the ring's `stroke-width` (2, 5), and the drawing path
  (`TouchUi` through `update_ui`, or `TouchCanvas`).
- A build switch that leaves `TouchUi` and the UI tree out, so the page builds both ways. The
  release wasm size of each, built by `xtask web`, is recorded in the Built paragraph and in
  KERN-48's entry.
- A way to reach it from a phone: document `adb reverse` for Android; give `xtask web --serve` an
  opt-in address to listen on beyond loopback (default unchanged), for a phone on the same
  network.
- `xtask web --smoke`'s fixture is unchanged; the new page is not a pre-merge step.

**Tests.** The fixture builds for wasm32 and natively (a clippy step or an existing build step
covers it); a headless native test draws, through each path, one frame with the controls shown
and the prompt hidden at 640 by 360, and the prompt shown at 360 by 640 once touch is in use.

**Done when.** The test passes; `cargo run -p xtask -- web --manifest-path
engine/xtask/fixtures/web_touch/Cargo.toml --out <dir> --smoke` plays it in headless Chrome with
no console errors, and `--page` passes on its page; both sizes are recorded; the VER-23 lines for
PLAT-37, PLAT-38, INPUT-19, UI-23, INPUT-20, UI-25, KERN-47 and KERN-48 name its command.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (hardware runs);
[web-play.md](../../web-play.md) ("Checking it").

**Built.** As scoped. The fixture crate `engine/xtask/fixtures/web_touch` (`web_touch`, a workspace member, `side = "client"`, ships false) is a library (`TouchPage`, `input()`, `Path`, `tune()`) and the `web-touch` binary, which sets `ClientDesc::lock_landscape` (PLAT-39). One stick and three buttons ("Aim" aiming, "Mode", "Act") over `thumb_layout` at `Client::ui_scale`, as it is (the #1060 review's C3); the five rows that take taps sit in a panel of their own, two columns at the top left, in the stick region's free top third and clear of every button, and the value rows, which take no taps, are down the top right; a monospace panel with rows for the pointer's kind, `page_hidden`, the UI scale and window, the game time, the stick, each button's state and held time, the aim and the stick's last tap; a cursor marker at `cursor_canvas` and a larger one at the last `Control::TouchTap(TouchStickId(0))` (`Trigger::Pressed`); "Mode" relabels the buttons in place (`TouchUi::set_buttons` and `TouchCanvas::set_buttons`) and hides "Act" (`set_touch_button_hidden`); five rows cycle on a click or a tap: `input.touch_controls` (auto, on, off), `ui.scale` (1, 1.5), the prompt's `force_prompt`, the rings' width (2, 5: `stroke-width` on the overlay, `ring_px` on the canvas) and the path. The tune is a chip song the fixture writes (`euc_audio_chip`, a pulse arpeggio over a wave bass, looping, at 0.15), loaded at start and heard from the first gesture. Log lines: `euc: touch finger down|up stick 0 at x,y`, `euc: touch tap stick 0 at x,y`, `euc: touch button <label> pressed|released`, `euc: touch mode ...` and `euc: touch row <row> -> <value>`. The `ui` feature (default, with `euc_client/mono-font`) adds the `TouchUi` path; without it the page draws only through `TouchCanvas`, with the panel in the canvas's built-in font. Release wasm before wasm-opt (`xtask web`, which never runs it): **12,423,501 B with the UI path (3,560,241 gzipped) and 9,746,087 B canvas-only (2,722,983 gzipped)** at `a923ef84a`, after the #1060 review's layout change (first measured at 12,419,007 and 9,741,783 B), so leaving the UI out saves 2,677,414 B (21.6%, 837,258 B gzipped). `xtask web` gains `--features <list>`, `--no-default-features` and, for `--serve`, `--listen <address>` (loopback stays the default; a wider address prints that anyone on the network can load the page); web-play.md's "Checking it" documents it and `adb reverse` (test `web::tests::the_listen_and_features_flags_are_read`). Tests (`tests/frames.rs`, headless, both paths, `EUC_TOUCH_DUMP=dir` saves the frames): `a_landscape_window_shows_the_controls_and_no_prompt` (640 by 360, touch on: the view shown with three buttons, no prompt, the corner button drawn over the floor, the panel's box), `an_upright_window_shows_the_prompt_once_touch_is_in_use` (360 by 640) and `the_rows_that_take_taps_are_clear_of_the_controls` (640 by 360 at `ui.scale` 1 and 1.5: the layout is `thumb_layout`'s own, its stick region starting at the top third, and each of the five rows is clear of the stick region and of every button's disc); the canvas-only build runs the same tests on its one path. Run: `web --smoke` on both builds passed in headless Chrome on WebGPU and WebGL2 with no console error, and `--smoke --no-browser --page` passed on a copy of the written page (`ci-logs/p4w/ver60-web.log` on the project files). The workspace clippy step builds the fixture with its defaults; it is not a pre-merge step and `xtask web --smoke`'s fixture is unchanged. VER-23's lines already name the page's command; the iPhone line now names `--listen`.

Still open:
- One `xtask web --package` run of both builds with binaryen 110 or newer, recording the wasm after `-Oz` and the brotli bytes; the figures above are before wasm-opt (this container's binaryen is 108, which `WASM_OPT_MIN_VERSION` refuses). Any machine with binaryen can run it, for example with the P4w web soak; VER-60 was marked done first, so it is carried to VER-67 (reviews/p4w-pr1060-review.md decision 3; reviews/done-sweep/sweep5-ruling.md row 3).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep5-ruling.md` row 3: MARK WITH CARRY (VER-23: the phone and touch-screen lines on the touch page) AND FILING (VER-67, the packaged sizes with binaryen 110 or newer); built in #1060 (`23d3de38e`), reviewed in `reviews/p4w-pr1060-review.md` (APPROVE WITH CONDITIONS, then APPROVE at `90c344ce7`: C1 to C7 met, the gate `ci-logs/p4w/batchC-targeted-a923ef84a.log`); the three frame tests pass on both paths in the base, `web --smoke` and `--page` ran on the touch page at `a923ef84a`, both sizes are recorded before wasm-opt, and the VER-23 lines name its command; on main `178b609e0`'s full ci (`ci-logs/dm/main-178b609e-full-ci.log`: `xtask ci` with `EUC_REQUIRE_GPU=1` on llvmpipe and the Khronos validation layer on, killed by the container's 2-hour limit during the determinism step and resumed once by `xtask ci --resume` at the same HEAD and tree with clean porcelain; every one of the 58 steps passed, the browser steps in Chrome, Miri skipped as not installed, which `xtask miri` allows when no `MIRI_PATHS` file changed; "ci ok", exit 0); main has since moved only by #1062 and #1068, which the ruling's base section covers, and the marking's gate ran the docs readers. Every dependency is `done`.

### VER-61 The browser soak's round-trip and loss bounds after five nightly runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | VER-34 | done |

**Goal.** Filed by `reviews/done-sweep/sweep2-a-ruling.md` (VER-34, row 4), as VER-57 there;
renumbered at marking, since #1052 took VER-57 and VER-58 (`reviews/done-sweep/sweep2-brief.md`,
second note) and #1053 took VER-59. VER-34 judges a browser client of the UDP soak against the
native clients of the same run: its added loss within their largest plus 0.5 percentage points, its
round trip's median within theirs plus 17 ms and its p95 within theirs plus 34 ms.
`reviews/ver34-scope-ruling.md` made the three bounds provisional: after five nightly runs,
recorded in `ci-logs/`, qa-lead confirms or moves them. They are the settings
`verify.soak_udp.browser_loss_slack_pct`, `verify.soak_udp.browser_rtt_p50_slack_ms` and
`verify.soak_udp.browser_rtt_p95_slack_ms`, and each report records the values it judged by in
`config.browser_bounds`.

**Scope.**
- Five runs of the nightly step "net soak web" (`engine/ci/nightly.ron`, its own command), each
  with its log and `engine/target/soak/net_soak_web.json` copied to `ci-logs/`, stamped with HEAD
  and tree. An inconclusive run (exit 2, overloaded host) does not count.
- A table per run: each client's round-trip median and p95, added loss each way with the counts
  behind it, the browser's margin against the native clients' largest on each bound, and the
  page's pace (`timer` or `raf`). If VER-56 changes the soak's default pace, only runs at the new
  pace count.
- qa-lead confirms each bound or moves it, from the worst counted run with margin. A moved value
  changes only the setting's default; each help text names the runs and who approved it.

Still open:
- Person check, met (qa-lead, delegated, `reviews/ver61-bounds-ruling.md`): VER-61: qa-lead confirms or moves `verify.soak_udp.browser_loss_slack_pct` (0.5),
  `browser_rtt_p50_slack_ms` (17) and `browser_rtt_p95_slack_ms` (34) from five recorded nightly
  "net soak web" runs (reviews/ver34-scope-ruling.md; reviews/ver34-pr1046-review.md C4).

**Done when.** Five counted runs are in `ci-logs/`; the decision is recorded in the three settings'
help text and here; `cargo run -p xtask -- check-settings` and `cargo run -p xtask -- check-plan`.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (net soak);
[web-play.md](../../web-play.md) ("Checking it").

**Evidence.** Five runs of the step's own command at main `178b609e0` (tree `eed383fe2`), on one
4-core cloud container on 2026-12-13 from 21:03 (run 1's cold build) to 21:33 UTC, one after another: no scheduled
nightly runs `ci/nightly.ron` yet, so these are agent runs of the step. Logs, reports and a table per
run are in `ci-logs/ver61/` (`README.md`). Every run exited 0 and passed, none was inconclusive and
the page's pace was `timer` in all five, so all five count. Worst counted run on each bound, as the
browser's value over the native clients' largest:

| Bound | Slack | Worst run | Least margin |
|---|---|---|---|
| Round-trip median | 17 ms | +2.8 ms (run 2) | 14.2 ms |
| Round-trip p95 | 34 ms | -0.9 ms (run 3) | 34.9 ms |
| Added loss, each way | 0.5 points | +0.000 points up and down | 0.5 points |

**Decision.** qa-lead (delegated, Decision Maker, 2026-12-13), `reviews/ver61-bounds-ruling.md`:
`browser_rtt_p50_slack_ms` is confirmed at 17 ms (one 60 Hz frame) and `browser_rtt_p95_slack_ms`
at 34 ms (two frames); `browser_loss_slack_pct` moves from 0.5 to 0.1 points, about 11 datagrams
each way, since the browser path on loopback should add no loss and drops inside Chromium have no
other counter. All five runs pass at 0.1 (least margin 0.1 points up, 0.109 down). The bounds are
read again on a scheduled nightly host (VER-66) and before VER-56 switches the pace.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep5-ruling.md` row 9: MARK; built in #1068 (`c06cf84cb`), ruled and reviewed by the qa-lead (delegated) in `reviews/ver61-bounds-ruling.md` (APPROVE WITH CONDITIONS; R1 to R5 met on main: the decision is recorded above, the loss row's default is 0.1 in `verification.settings.ron` and `BrowserBounds`, the test has a case that fails at 0.1 and passed at 0.5, the module spec says 0.1, VER-66 is filed and VER-56 amended); five counted runs at `178b609e0` are in `ci-logs/ver61/`; R5's gate `ci-logs/ver61/gate-45d53e929.log` (fmt, check-settings, check-plan, `euc_verify_bots` clippy and tests) ran at the PR's head on main `57b651785`, which the squash equals but for that log; the marking's gate ran check-settings, check-plan and the other readers of `verification.settings.ron` (`euc_settings`, `euc_verify`, `euc_knowledge`). VER-66 names VER-61 in its Goal, not in Depends on, because a P4m WP may not depend on a P4w one. VER-34 is `done`.

### VER-62 The 3D fixture pins its preset and render scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-49 | todo |

**Since VER-76** the page starts on Low; the native side and the choice of preset are still to do.

**Goal.** Filed by `reviews/p4w-pr1062-review.md` (F1). The 3D web golden is the Low preset at
render scale 0.67, which SET-14's first-launch ranking picks for a software adapter a few frames
after the window opens; the native `--shot` keeps the defaults (High, full scale). So the web
frame and the native one cannot be compared, and the ranking's late landing sits inside the
40-frame settle count.

**Scope.**
- The fixture sets the preset and `r.post.scale` itself at `Fixture::new`, on the page and
  natively. A preset the game sets outranks SET-14's late recommendation (SET-15). The native
  `--shot` draws the same preset and scale.
- Choose the preset by measurement: High at 1.0 matches the native reference and covers contact
  shadows, SDF GI and four cascades on WebGPU; Low at 0.67 is today's frame, about 2.2 s a frame on
  SwiftShader. Either is fine if both sides use it; prefer High if its SwiftShader time fits the
  420 s settle limit and the 20-minute step.
- Regenerate `NATIVE_COLOURS` through `tests/scene.rs` if the native side moves. If the page's
  frame moves, a person or the qa-lead approves a retaken golden.
- Record the like-for-like FLIP of the web frame against lavapipe's (today mean 0.022, p99 0.056
  at the same preset). A cross-backend threshold may then be proposed from it for a person to
  approve. Only if a shadow-shape gap remains at the same preset, file the renderer WP then.

**Tests.** The page and the native shot log the same preset and scale; `xtask web-3d` passes.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (Goldens), VER-49, SET-14,
SET-15.

### VER-63 The web smokes name the browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | VER-49 | todo |

**Goal.** Filed by `reviews/p4w-pr1062-review.md` (F2). A web golden is tied to one Chrome version
(VER-49's is Chrome for Testing 158.0.8127.88), and a version's drift moves FLIP (0.0015 mean at
the same version, 0.0070 five majors back). A drift failure must not read as a renderer
regression.

**Scope.** `xtask web --smoke` and `xtask web-3d` print the browser's product and version (CDP
`Browser.getVersion`). On a golden mismatch they name the version the golden was taken on (a
constant beside `GOLDEN_3D` and `FIXTURE_GOLDEN`).

**Tests.** The version line is parsed from a recorded `Browser.getVersion` reply; a mismatch's
message names both versions.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (Goldens), VER-49, VER-36.

### VER-64 `web-storage --full` in the nightly pipeline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-51 | todo |

**Goal.** Filed by `reviews/ver51-design-ruling.md` (F1). VER-51's pre-merge checks leave three
narrow misses that only `--full` sees: an unchanged test reaching a new engine pipeline whose
label has no static prefix, an existing label gaining a signature only where no target reaches
it, and a helper change over `INDIRECT_MAX`. Today `--full` runs at each rendering done-sweep and
before VER-32. Run nightly, it bounds those misses to a day once done-sweeps space out. (VER-62
and VER-63 are taken by PR 1062.)

**Scope.**
- A `ci/nightly.ron` step `Xtask(["web-storage", "--full"])` with a 90-minute limit, with the
  qa-lead's sign-off.
- Precondition: one `--full` on the nightly machine whose pairs equal a lavapipe `--full` at the
  same commit. The targets were derived on lavapipe, and a backstop that differs by adapter
  would cry wolf.
- Under rule (d) v3, `nightly.ron` counts as euc_build, so it forces no full re-gate.
- The nightly host needs a `--base` that resolves (a fetched `origin/main`, or `--base` given), because `--full` runs the diff too (condition 4d; `reviews/p4w-pr1064-review.md`, choice 6).

**Done when.** The nightly step runs `--full` and its log is recorded; the adapter comparison is
logged; `cargo run -p xtask -- check-plan` passes.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the web storage step), VER-42, VER-51.

### VER-65 Check 2 reads the labels it misses

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | VER-51 | todo |

**Goal.** Filed by `reviews/p4w-pr1064-review.md` (C7, F2). VER-51's check 2 reads a pipeline
label only in the forms its scan knows, and the landing `--full` listed 310 of 478 non-test
labels it cannot account for. Some are dynamic by design (`materials.<name>.<pass>`); others are
literals behind forms it does not read yet, so check 2 sees about a third of the engine's labels.

**Scope.**
- Read method-call helpers (`self.copy_color(frame, "iso.gpu.shade")`), literal tuple and array
  tables in desc-building code, `<desc>.label = ...` assignments, and consts reached through
  helpers.
- Each rendering done-sweep records the unaccounted count (310 at VER-51's landing).

**Done when.** The `--full` audit's unaccounted list holds only labels that are dynamic by
construction, each recognised as a `Dynamic` note; `cargo run -p xtask -- check-plan` passes.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the web storage step), VER-51.

### VER-66 The browser soak's bounds on the nightly host

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | todo |

**Goal.** It starts once VER-61 has landed (P4w, a later milestone, so not listed as a dependency,
as VER-56). Filed by `reviews/ver61-bounds-ruling.md`. VER-61 set the browser client's bounds
(`verify.soak_udp.browser_loss_slack_pct` 0.1, `browser_rtt_p50_slack_ms` 17,
`browser_rtt_p95_slack_ms` 34) from five back-to-back runs on one quiet cloud container at one
commit. Read them again on the host that runs `ci/nightly.ron` on a schedule.

**Scope.**
- Starts when a scheduled nightly host has run the step "net soak web" five times, on at least
  three different days. Until then it waits; it is not ready work.
- Copy the five logs and reports to `ci-logs/`, with VER-61's per-run table and its host-probe
  figures. Exit-2 runs do not count; record how many there were.
- Confirm the bounds, or have qa-lead move one, if: a counted run fails a browser loss or RTT row;
  or a browser value comes within 3 ms (RTT) or 0.03 pp (loss) of its bound; or the native
  spread is over 10 ms at p50. A moved value names its runs in the setting's help text.

**Done when.** The runs are in `ci-logs/`, the reading is recorded here and in the three help
texts if anything moved; `cargo run -p xtask -- check-settings` and `check-plan` pass.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (net soak).

### VER-67 The touch page's packaged sizes after wasm-opt

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | VER-60 | todo |

**Goal.** Filed by `reviews/done-sweep/sweep5-ruling.md` row 3, from VER-60's Still open
(`reviews/p4w-pr1060-review.md` decision 3). VER-60 recorded the touch page's release wasm before
wasm-opt, because `xtask web` never runs it and the container's binaryen (108) is older than
`WASM_OPT_MIN_VERSION` (110). What a 2D game ships is the packaged figure, after `-Oz` and brotli,
and KERN-48's saving may differ there, since the UI path carries font and shaping data wasm-opt
cannot shrink.

**Scope.** On any machine with binaryen 110 or newer, one `xtask web --package` run of the touch
page with its default features and one with `--no-default-features`, recording each build's wasm
after `-Oz`, its brotli bytes and the difference, with the commit, in VER-60's Built paragraph and
KERN-48's entry. It can run with the P4w web soak.

**Done when.** Both packaged figures are recorded in both places with the run's log in `ci-logs/`;
`cargo run -p xtask -- check-plan` passes.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (hardware runs);
[web-play.md](../../web-play.md).

### VER-68 The running-test lines name the faulting thread, on every platform

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-59 | todo |

**Goal.** Filed by `reviews/p4m-pr1091-review.md`, from VER-59's Still open. VER-59's hook prints
every test recorded as running when the process dies of a fatal signal, which names the crashing
test but not which of them faulted when several run at once, and only on Unix.

**Scope.**
- **The faulting thread.** Record the thread id beside each name (`gettid` on Linux,
  `pthread_threadid_np` on macOS, written without allocating), and mark the line whose thread
  took the signal, for example `<name> (this thread faulted)`.
- **The install race.** The hook reads the old action and then sets its own as two
  `sigaction` calls; `CrashHook::install` does the same, so if both run at once on two threads one
  may chain to itself or lose the other. Make the two installs agree: one lock both take, or one
  `sigaction(signal, &new, &old)` call each, with a test that installs both from two threads.
- **Windows.** Write the same lines from `CrashHook`'s Windows handler and from a hook for a
  test with no `CrashHook`, with the existing child-process tests run there.

**Done when.** With two tests running and one faulting, the faulting one is marked, on Linux,
macOS and Windows; the install test passes; `cargo run -p xtask -- ci`.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (test harness).

### VER-69 The parallel-world checker test may see every system on the caller's thread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | VER-30 | review |

**Scope.** Filed by the delegated review that ran main `40dede62e`'s full ci for Done sweep 9
(`reviews/done-sweep/sweep9-ruling.md`; `ci-logs/dm/main-40dede62-full-ci.log`, failure 1).
`euc_verify`'s `the_checker_runs_a_parallel_world_on_threads` failed once in the full test step
("the 4-worker run ran every system on the checker's thread") and passed 150 of 150 isolated
reruns (100 idle, 50 with four busy loops) and the step's rerun. The pool's caller helps run a
wave's jobs, so on a loaded 4-core runner it can take all 400 before a worker wakes; the test
asserts a scheduling outcome, not a guarantee. Make the assertion hold by construction (for
example, a job that waits until a second thread has taken one, with a timeout that fails the
test), or assert what VER-30 promises instead (the pool is handed to the world and waves run as
jobs), without weakening the determinism check.

**Done when.** The test cannot pass or fail on thread timing; 1,000 reruns under load pass;
`cargo run -p xtask -- ci` passes.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the determinism checker).

**Built (review).** The test's two painters meet each tick: each waits until the other has started,
so they are inside their bodies at once and must be on two threads, whichever threads those are. A
painter left alone for 60 s fails the test. It checks every tick's pair, where it asked for one
system of 400 off the caller's thread. The job count reads `submitted`, since a scoped job is
counted `completed` after its scope may have returned. The determinism comparison is unchanged.
Test only; the checker did not change. 1,000 of 1,000 runs passed with eight busy loops on 4 cores.

**Ruling.** `reviews/p4-followups-ruling.md`, point 5 (Decision Maker, 2026-12-21): accepted.

### VER-70 The gate plays the packaged web release

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XS | VER-31, PKG-24 | review |

**Goal.** `xtask web --smoke --package` failed on main (reproduced at `976cf7b`, recorded at
`ff383f20d` in IO-24) because no pipeline step ran it. The fault was in the smoke's own check, not
in the release, and PR #1130 fixed it. The gate now plays the release.

**Scope.** A pre-merge step, `browser smoke package`, after `browser smoke`, which stays: games are
developed on the dev folder. The nightly pipeline does not change, and binaryen is not required.

**Done when.** The step passes in `xtask ci`; with #1130's fix reverted it fails while
`browser smoke` passes; `cargo test -p euc_build -p xtask` passes.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (the browser smoke);
[packaging-deployment.md](../../modules/build-ops/packaging-deployment.md), PKG-24.

### VER-71 Gates for what only ci steps prove

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PKG-07 | todo |

**Goal.** Filed by the PKG-07 ruling (`reviews/pkg07-ruling.md`). A release checklist row can name
only a gate, and some release checks are `xtask ci` steps. Add `gate.web_release` (`xtask web
--smoke --package`), `gate.server_closure` (`xtask check-server`) and `gate.licences` (cargo-deny)
to `verify/gates`, which needs the qa-lead. EUC-WEB-20 in `cert/web.ron` then becomes `Auto`.

**Found while building PKG-07.** No gate that runs at a release fuzzes a networking crate's packet
or RPC decoder: `gate.fuzz` runs the crates with a `tests/fuzz.rs`, which none of them has, and
`gate.cargo_fuzz` is nightly only. So EUC-PC-05 and EUC-SRV-04 are `Manual`. A release run of those
decoders lets a person make them `Auto`.

**Tests.** Each gate loads and is selected at the `Release` trigger; `cargo test -p euc_package
--test cert` passes with the changed rows.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (gates);
[packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (Server images and
certification).

### VER-78 The web storage step keeps to its time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VER-42 | review |

**Goal.** The gate's `web storage` step has a budget of 600 s. It was reported at 700 s on 2026-12-23 and
969 s on 2026-12-24, and it grows with each batch of rendering work. Passing the budget only warns.

**Read first.** VER-42; `reviews/p4w-ver42-budget-ruling.md`; `ci/web-storage-targets.ron`.

**Change.** Time each target, then drop the ones whose pairs a cheaper target covers, split the slowest, or
run them beside each other. Raising the budget needs the Decision Maker.

**Tests.** `xtask web-storage --full` still finds every pair covered.

**Done when.** The step is under its budget in the gate on main.

**Built.** The tests were not the overrun: in the gate logs kept from 2026-12-23 to 12-29 they took 170 to
360 s, and once 575 s, for a change that reached 87 tests. The rest was `cargo test --workspace --no-run`
at the start of the step, 335 to 1,141 s. It compiles nothing after the test step, but gates in cloud
containers delete the finished test programs before this step to free about 25 GB, and it then linked all
of the workspace's roughly 1,200 again to run about 50.
- The step works out from the sources which programs hold a target or a reached test, and asks cargo for
  those by name (`selection` in `xtask/src/web_storage.rs`). The workspace stays selected, so features
  and hashes are the test step's. `--full` still builds every program.
- Cargo takes a test name in every crate that has it, and refuses one whose required features are off, so
  `euc_ui`'s `materials` test is now `ui_materials` (`euc_post` has a target named `materials`). A reached
  test with such a name makes the step say so and build everything, as before;
  `the_targets_can_be_built_by_name` keeps the targets free of them.
- The targets, the pairs, the checks and the allow-list are unchanged.

**Tests.** `the_step_builds_only_the_programs_it_runs`, `the_targets_can_be_built_by_name`.

**Measured** (2026-12-29, 4-core cloud container, on main at 0057f6c59, every test program deleted first): 254 s
to build about 188 programs, 75 of them in the step's 19 crates, and 262 s for the 95 target tests: 516 s of
the 600. The daily run of 2026-12-28 took 546 s and 242 s. Most of the build is the unit tests of the 122
library crates, which `--lib` cannot narrow, for five targets; with the programs still there the build is
about a second.

Still open:
- **Over its budget in the first merge check** (PRs 1217 to 1219, 2026-12-29, every test program deleted first): passed in
  1,361 s, of which 869 s built every program and the rest ran the tests, 1,192 of them reached. A reached test program was
  named `smoke`, which `euc_client` also had behind `gameplay-vfx`, so the step built everything. `euc_client`'s is now
  `client_smoke`. In the next merge check (PRs 1220 and 1221), which met no such name, the step took 786 s, 386 s of it
  building 129 programs, again with every program deleted first.
- That run reached no changed test. A change that reaches many can still pass 600 s where the programs were
  deleted: 87 of them took the tests alone to 575 s.
- Mark it done once a gate log on main shows the step under its budget.

**Review.** Decision Maker (Opus 5.6, delegated, 2026-12-29): approved, with the renamed target in
`ci/pre-merge.ron`, on four corrections to this text, which are in.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (Web budgets).

### VER-79 A full web storage run in parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VER-42 | review |

**Goal.** `xtask web-storage --full` runs 3,390 tests, one process each. In a cloud session on 4 cores it was stopped
at 2 hours after 2,129 of them (2026-12-29, PR 1218), and no session there may run one command for longer. So
nobody can make the full run there that a rendering sweep, a renamed target or a package's sign-off asks for. PR 1218's
packages wait for one (`reviews/p5/env35-42-ruling.md`, third addendum).

**Read first.** VER-42, VER-51; `xtask/src/web_storage.rs` (`run`, `update_full`, `cover`);
`reviews/p4w-ver42-budget-ruling.md`.

**Change.** `--full` can run a part, by crate, and write what each test made and how long it took to a file. A second
command joins the parts and does what `--full` and `--full --update` do now. It refuses parts from different
commits, a part with a failed test, and a set that leaves out a listed test. A run in one go stays as it is.

**Tests.** Parts joined give the same report and targets file as one run, over a small set. Each refusal above.

**Built.**
- `--full --part <dir>` runs the crates one after another and writes `<dir>/<crate>.json` as each one ends: the
  commit, how long it took, and what each test made. Run again, it does the crates that have no part yet, or one
  with a failed test. `--crates a,b` names some. It runs only on a tree with no changes, read before the build
  and again after it and after each crate.
- `--full --join <dir>` runs no test. It lists the tests, takes their results from the parts
  (`xtask/src/web_storage/parts.rs`) and goes on in the code a run in one go uses, so the report, `--out` and
  `--update` are the same. Besides the refusals above it refuses a test that is in a part and no longer listed, a
  part of the other mode (`--native`), parts from different adapters, and a part with no counting device from a
  crate that has targets. A test that failed and then passed at the same commit stays in its part, and the join
  refuses it until its failure is filed and `--filed <test>` names it.
- Both build only the crates' own test programs, by name (VER-78), not the workspace's 1,100: those whose
  features a build of the whole workspace turns on, whichever member asks for them (`cargo metadata`'s resolve).
  They are the 288 that a run in one go builds, and the run fails if cargo leaves one out.

**Full run (2026-12-30).** At `ab6b4c676`, on 4 cores and lavapipe, every part and the join: 3,399 tests of the 19
crates, none failed; 751 pipelines, none over 8 storage buffers in a stage; `ci/web-storage-targets.ron` still
covers them all and is unchanged. The tests took 7,846 s, the longest part 1,791 s (`euc_lighting`). Logs searched
for `FAILED` before the join, with nothing found: `ws_run1` and `ws_run2`, stopped while building; `ws_run3`,
stopped by the session's 2-hour limit in `euc_world_render` after 12 crates; `ws_run4`, the other 7. This is the run
owed for PR 1218's packages, and this package's own, once the engine tree of that commit is on main
(`reviews/p5/env35-42-ruling.md`, sixth addendum).

**Done when.** A full run in parts has passed on main, no part over 90 minutes on 4 cores.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (Web budgets).

### VER-80 A part keeps a failure from a run that was stopped

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VER-79 | todo |

**Goal.** A `web-storage --full --part` run that is killed in the middle of a crate writes no part, so a test that
failed in it can pass on the next try and the join says nothing of the first. The same happens when a test's process
cannot be started, and when a `--native` run takes the place of a part with failures. Filed by the review of VER-79
(`reviews/p5/env35-42-ruling.md`, sixth addendum). Until then each try keeps its own log, and the logs of stopped
tries are searched for `FAILED` before the join.

**Read first.** VER-79; `xtask/src/web_storage.rs` (`run_parts`); `xtask/src/web_storage/parts.rs`.

**Change.** Each failure is recorded in the parts directory as it happens, and `--join` reads it as `failed_before`.

**Tests.** A crate stopped after a failure and run again is refused by the join.

**Done when.** The test above passes.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (Web budgets).

### VER-75 A page that times 3D on a real phone

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VER-32, LGT-60, SET-20, SET-21 | review |

**Goal.** No one has measured a small 3D scene on a real phone. Make the measurement one tap for the
person holding the phone.

**Built.**
- `xtask/fixtures/web_phone`: a generated town of 144 houses with trees, a sun and a lamp, 24 walking
  boxes and 6 skinned characters. It times five phases: Phone; Phone with every shadow redrawn; Low;
  Medium; Phone with automatic quality. Each logs one JSON line: frames a second, median and 95th
  percentile frame time, CPU time, GPU time where the browser has it, drawing size, render scale,
  shadow draws, and the steps taken.
- Its page (`page.html`) has a Start button, shows the results as a table and copies them. Hosted as a
  claude.ai artifact it also saves them.
- `xtask web-phone` builds it into one folder; `--serve` serves it, `--smoke` plays it once in
  headless Chromium dressed as a phone and checks every phase, the Phone preset chosen by itself and
  no validation error.

**Tests.** `web_phone`'s `tests/town.rs`; `xtask`'s `web_phone` tests; `xtask web-phone --smoke`.

**Measured on a Pixel 6** (Ollie, 2026-12-23; Android 16, the Claude app's web view on Chrome 159,
1080 x 2008; it chose Phone by itself, with no errors, and gave no GPU times):

| Phase | Frames a second | Median ms | CPU ms | Render scale |
|---|---|---|---|---|
| Phone | 8.4 | 113 | 15 | 0.50 |
| Phone, every shadow redrawn | 8.9 | 112 | 10 | 0.50 |
| Low | 6.6 | 152 | 18 | 0.66 |
| Medium | 5.5 | 181 | 17 | 0.66 |
| Phone, automatic quality | 11.4 | 75 | 13 | 0.34, all 8 steps taken |

Phone is too slow to play there. The CPU's part is small, and keeping still shadows made no
difference. A build that left out one part at a time then found where the time went. Median ms a frame
at Phone, before and after REND-61:

| Left out | Before | After |
|---|---|---|
| Nothing | 125 | 95 |
| Lighting | 76 | 44 |
| Bloom | 95 | 63 |
| Sky and fog | 125 | 94 |
| TAA | 126 | 91 |
| Moving things | 126 | 96 |
| Almost everything | 62 | 11 |

REND-61 cut the empty draws behind the 62 ms. RHI-46, LGT-61 and POST-36 followed, and took the frame to
44 ms (Ollie, 2026-12-24). In that build:

| Change | Median ms | Frames a second |
|---|---|---|
| None | 44.4 | 21.6 |
| The whole resolve, not LGT-61's | 66.7 | 14.3 |
| The full bloom, not POST-36's | 66.6 | 14.3 |
| No lighting | 22.1 | 50.6 |
| No bloom | 33.4 | 26.5 |
| No TAA | 44.4 | 21.6 |
| Canvas half the size on each side | 12.6 | 60.3 |
| Almost everything left out, at that size | 11.1 | 89.9 |

The screen refreshes at 90 Hz, so a median is a whole number of 11.1 ms. Drawing the canvas at 1.75 pixels
a point (PLAT-44) then gave 22.1 ms, 45.7 frames a second. With automatic quality aiming for 60 it took
all eight steps for 59.5; Phone now aims for 45 (SET-22). The page as it stands, later that day:

| Phase | Frames a second | Median ms | Slowest 5% ms | Render scale |
|---|---|---|---|---|
| Phone | 42.2 | 22.2 | 33.3 | 0.50 |
| Phone, every shadow redrawn | 43.6 | 22.2 | 33.1 | 0.50 |
| Low | 6.5 | 155 | 166.2 | 0.66 |
| Medium | 5.3 | 183.4 | 200.1 | 0.66 |
| Phone, automatic quality | 41.8 | 22.2 | 33.3 | 0.50, at step 3 of 8 |

And with POST-36's added pass (Ollie, 2026-12-24):

| Phase | Frames a second | Median ms | Slowest 5% ms | Render scale |
|---|---|---|---|---|
| Phone | 42.2 | 22.2 | 33.3 | 0.50 |
| Phone, every shadow redrawn | 43.0 | 22.2 | 33.1 | 0.50 |
| Low | 6.7 | 149.2 | 150.6 | 0.66 |
| Medium | 5.3 | 183 | 199.7 | 0.66 |
| Phone, automatic quality | 41.9 | 22.2 | 33.2 | 0.50, no step taken |

**Still open.**
- The page repeats plain Phone at the end and logs when each step was taken, so a run shows drift and
  whether a step helps.
- Person check: whether the shadows and the picture look right on the Pixel 6.
- Person check: the same on a real iPhone in Safari (iOS 26 or newer).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (Web budgets).

### VER-76 The 3D web golden after ENV-31, and one frame for every run

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VER-49 | review |

**Goal.** `xtask web-3d` failed its golden on main (mean 0.016 to 0.019 against 0.01). The browser had
moved from Chrome 158 to 159, but that was not the cause: the commit the golden was approved at
still passes on Chrome 159. The step is nightly only, so the merge that changed the picture did not
run it.

**Cause.** Measured on Chrome for Testing 159.0.8154.112 on SwiftShader against VER-49's golden:

| Tree | Mean | p99 |
|---|---|---|
| `57b651785`, where the golden was approved | 0.0070 | 0.0355 |
| `40b28e248`, main just before #1138 | 0.0070 | 0.0388 |
| `0880f71ab`, #1138 | 0.0185 | 0.0604 |
| `6171db5f1`, main | 0.0163, 0.0185 | 0.0554, 0.0633 |
| #1138 with `directional_ambient` off | 0.0154 | 0.0444 |
| main with `directional_ambient` off | 0.0128 | 0.0439 |

#1138 changed the picture on purpose: the analytic sky lights by direction (ENV-31), rough surfaces
see the two-colour sky through their lobe (LGT-56) and contact shadows count a hit by how much of
the step is behind it (LGT-57). `reviews/engine-feedback-ruling.md` accepted them and the native
`masked_card.png` was re-blessed; this golden was missed. LGT-56's and LGT-57's shares were not
measured apart.

**Scope.**
- Retake `goldens/web/web_3d.png`. The limits do not change.
- The fixture draws the same frame each run (VER-77). The page starts on the Low preset, which it used
  to reach on another frame each run, when its GPU's ranking landed (part of VER-62; the native
  shot keeps its defaults). It holds the checked frame on the canvas for the screenshot, which used to
  show whichever frame was up a moment later. `Client::frame_check_pending` says when the checked
  frame's colours have come.

**Tests.** `xtask web-3d` passes; `web_smoke_3d`'s `scene.rs`; `euc_client`'s `frame_check` tests.

**Done when.** `cargo run -p xtask -- web-3d`; `cargo run -p xtask -- ci`.

**Built (review).** As scoped, with VER-77's fixture. The new golden against VER-49's: mean 0.0179, p99
0.0610, max 0.2452. Ruling: `reviews/ver76-ruling.md` (Decision Maker, delegated, 2026-12-24), which also
lets a golden be retaken for a drawing change a ruling has accepted, with the old and new FLIP recorded.
Three runs on the final code, with main at `142ea5fe1` merged, match it exactly (mean 0.0000).

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (Goldens), VER-49, VER-62, ENV-31.

### VER-77 The 3D web fixture settles to one picture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VER-76 | review |

**Goal.** With the preset, the frame and the jitter the same, a run of the 3D web fixture still settled to
one of two pictures, mean 0.0083 apart by FLIP, which is most of the golden's 0.01. A page that waits
for its GPU (RHI-46) then drew a third, 0.0089 from the first.

**Cause.** The fixture, not the renderer. `Client::draw` draws off screen, into another view with its
own history, until the renderer's last pipelines have settled, and those frames count in
`Renderer::frame`. A page that queues frames without waiting drew 33 of them, so the frame checked at
40 had seven frames of the window's own TAA history; a page that waits had more. The deferred and
lighting pipelines were the last to settle. With RHI-46's wait and REND-61's draw counts turned off, the
first picture came back (0.0013), so the merges after `625b5772e` changed the pacing and not the look. That VER-76's
second picture had the same cause is inferred: no log counts its off-screen frames.

**Built (review).** The page drops the renderer's and post's histories at renderer frame 38, two cycles
of TAA's jitter and past the off-screen frames, and checks the frame 23 after it. Runs that waited for
the GPU and runs that did not are now byte for byte the same (FLIP 0.0000). Dropping them at frame 19 in
one and 38 in the other left 0.0041: lighting's noise follows the frame number too. The page draws 21
more frames than before.

**Tests.** Five runs of `xtask web-3d` are within mean 0.003 of each other.
The five taken, two while making the change and three on the final code, are byte for byte the same.
The page logs the
renderer frame it dropped its histories at: later than 38, it draws another picture.

**Spec.** [verification.md](../../modules/ai-tooling/verification.md) (Goldens), VER-76, VER-62.
