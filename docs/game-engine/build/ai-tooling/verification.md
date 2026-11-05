# Verification build spec (`euc_verify`)

| | |
|---|---|
| Module spec | [ai-tooling/verification.md](../../modules/ai-tooling/verification.md) |
| Crates | `euc_verify` (L6, the `euc-verify` binary), `euc_verify_harness` and `euc_verify_harness_macros`; `euc_verify_bots` is specified, not built |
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
- **Missing:** the HUD in the bot observation, the net soak driver, fuzz and mutation workers, hidden variants,
  a command to lift a quarantine. Settings: 40 keys, 22 live.

## Work packages

### VER-01 Determinism double-run in `xtask ci`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | ECS-01 | review |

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

### VER-02 Flake quarantine and finding retention

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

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

### VER-03 `euc_verify_bots`: scripted and explorer bots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | MCP-06, INPUT-01 | review |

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

### VER-11 Bots on headless sessions and the soft-lock detector

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VER-03, MCP-06 | review |

**Scope.** A `BotWorld` over an engine-mcp headless session, the in-process bot observation API
(the module spec's interface request), the soft-lock detector with `verify.detect.soft_lock_s`
live, and a release-profile bot bench that turns `verify.bot_act_budget_us` into a hard-limit
finding. Align `BotObservation` and `wants_restore` with the spec sketch, run the hitch detector
once per world, and keep one restoring bot per run.

**Spec.** Module spec Bots and Detectors, task slicing step 8.

### VER-04 Hit-registration scenarios

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VER-11, GAME-09 | review |

**Goal.** Scenarios fire scripted shots and swings at moving targets and assert hit, miss and damage
outcomes exactly, offline first (P3a) and later over the network (P3b reuses them).

**Tests.** A table of 20 shot cases with expected outcomes; run twice for determinism.

**Done when.** `cargo test -p euc_verify -p euc_gameplay`; `cargo run -p xtask -- ci`.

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

### VER-05 16-client net soak

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | MCP-10, VER-11 | todo |

**Scope.** A soak driver that runs a server and 16 bot clients on a networked session with 100 ms RTT
and 1% loss for the roadmap P3 → P4 gate, recording bandwidth, tick and correction metrics.

**Spec.** Task slicing step 9.

### VER-06 Streaming gates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-05, VER-11 | todo |

**Scope.** Fly-through and drive-through scenarios that fail on streaming hitches, missing cells and
memory growth.

**Spec.** Module spec Gate model; world-partition budgets.

### VER-07 Fuzz and mutation workers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VER-02 | todo |

**Scope.** Nightly fuzz targets for every decoder and mutation testing on chosen crates, with the
hidden-variant store whose access policy a person reviews.

**Spec.** Task slicing step 10.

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
| P3b | S | — | todo |

**Scope.** `budgets-sync` reads a target cell such as "16k at ≤ 0.6 ms per tick" or
"≤ 4,096/tick within ≤ 0.35 ms" as the first number with the hard limit's unit, so a count
becomes a time (`euc_gameplay::bench_projectiles` has a 16,000 s target on main). Make the parser
take the number that carries a unit, refuse a cell with none, and add a test in `euc_verify` for
both shapes. Rerun `budgets-sync --write`; only the affected targets change, in a reviewed commit
(`verify/baselines` is protected). Found in reviews/budgets-pr305-review.md.

## Module rules for implementers

1. Gate files, goldens, baselines and thresholds are protected; changes to them are separate,
   reviewed commits, and a change cannot remove a gate from its own suite.
2. Goldens are approved by a person, never by an agent or a test.
3. Hard limits fail a gate even when the result improves on an over-budget baseline.
4. `#![forbid(unsafe_code)]` in every verification crate.
5. Hidden variant sources never appear in a finding, a log or a context pack.
