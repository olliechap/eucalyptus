# Verification (`euc_verify`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Drafted by | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | ai-tooling |
| Layer | L6 Tooling (the `euc_verify_harness` dev-dependency sub-crate is layer-exempt, see VER-D1) |
| Crate(s) | `euc_verify` (gates, suites, runners, reports), `euc_verify_harness` (test attributes and fixtures used as a dev-dependency by every crate), `euc_verify_bots` (playtest bots and detectors) |
| Depends on | [engine-mcp](engine-mcp.md) (headless sessions, catalogue export, spec and symbol search), [behavior](../game-ai/behavior.md) (`euc_inference` for RL bot policies), [diagnostics](../core/diagnostics.md) (metrics, traces, crash reports), [prediction-lag-compensation](../networking/prediction-lag-compensation.md) (bot clients), [input](../gameplay/input.md) (`InputRecorder`, `InputFrame`), [agent-orchestration](agent-orchestration.md) (`euc_agents`: quarantine files its follow-up task on the board; a same-layer edge in `engine/layers.ron`'s peers, VER-02; `euc_agents` never depends on `euc_verify`) |
| Used by | [agent-orchestration](agent-orchestration.md) (gate verdicts, findings), collaboration (studio) (pre-submit gates), [build-system](../build-ops/build-system.md) (CI pipelines invoke gates), every module (test conventions and perf gates), editor-shell (studio) (reports panel) |
| Phase first needed | P1 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `euc_verify_harness` with `#[euc_test]` (tags, invariant, determinism, timeout), a seeded fixture world, `assert_within` and benchmark sample recording. Gates as data in `verify/gates/*.ron`, suite selection from changed crates and their reverse dependents (judged by the gate files at the base revision), a runner with timeouts and retries, and a hashed `GateReport` with its JSON Schema, all behind the `euc-verify` binary. Findings with signature dedupe and repro bundles, rerun with `xtask repro`. `GoldenStore` on disk with proposals, a FLIP-like image compare with heatmaps, and approval that refuses agents and waits for a person to mark the task done. `FsGoldenStore::review` gives a proposal with the golden approved for its key now and their comparison, and `entries` lists the approved goldens. The studio's Goldens page shows each proposal beside its golden with the heatmap and its key and task, and approves or rejects through the store, with the task board as the approval record (`TaskStore::done_by`). The determinism checker (one worker against many, naming the first divergent tick, components, entities and writing systems); an `EcsSource` gives a world built in `ExecutorMode::Parallel` a job system, a pool of the run's worker count by default or a seeded shuffling one (`EcsJobs`), so its many-worker run runs each wave's systems as jobs instead of inline (VER-30). `xtask determinism`, a step of `xtask ci` after the tests, runs the ECS headless world (`euc_ecs/tests/headless.rs`) through it in release mode for `verify.determinism_smoke_ticks` ticks, the first run serial with one worker and the second on the parallel executor with a job pool of N threads, N the machine's core count and at least 2 (the test fails unless that run's plan has a wave of two or more function systems and those systems ran as jobs on that pool), then runs it again with the test-only `determinism-fixture` feature, whose deliberately non-deterministic system must be caught, so the step is known to fail on a divergence. A matching `gate.determinism` in `verify/gates/engine.ron` waits for the qa-lead's approval. Perf baselines in `verify/baselines/`, hard limits and a Mann-Whitney verdict, and `xtask budgets-sync` over every landed module's budget table. Headless scenarios on engine-mcp sessions with a stored call log. Gates whose command saves screenshots into `{shots}` compare each one with a per-test image golden for the machine's platform and GPU class. The P2 game was wired this way (a bot gate and a screenshot gate per round) until the game was removed in October 2026; no game has gates now. Its 48 shots from linux with lavapipe gave identical images over two runs; the proposals went with the game. Earlier pieces kept: golden byte compare, sequence compare and a traversal cursor.

**Done (a crash names the running tests, VER-59, done).** A test binary that dies of a fatal signal writes `euc: the process died of a fatal signal while this test was running: <name>` for each test still running, before `euc_platform`'s crash report when one is installed. Plain `#[test]` GPU tests are recorded by their libtest thread's name in `Device::headless_for_test` and `Device::for_test`, and euc_client's tests through `Client::headless_for_test` (a test that calls `Device::headless_with` or `Client::headless` directly is not named), and `#[euc_test]` tests by their module path for the body (`euc_verify_harness`'s default `watch` feature). The table and the async-signal-safe hook are `euc_platform::running_test`: 64 fixed slots written without allocating, a handler that chains to the action it replaced. Unix only; on Windows the table is kept and nothing is written. Marking the faulting thread, the install race with `CrashHook` and Windows are VER-68.

**Done (resuming `xtask ci`, VER-47).** `xtask ci` can resume from a step (VER-47, done). A run on a clean tree records each step that passes in `target/ci/stages.json`, stamped with HEAD, its tree and the run's options (`--affected` and its base, the tools allowed missing), and keeps each step's output in `target/ci/logs/<run>/`. `--resume` skips the steps already passed at the same stamp, in the pipeline's order, and runs from the first that has not; `--resume-from-stage <name>` runs from that step when every step before it has passed. A resume at another HEAD or tree, on a dirty tree, for another pipeline or with other options is refused. A resumed step is `resumed` in the report, not `skipped`, and the run's last line says it was resumed and names the logs of the steps it did not run again, as in `ci ok (resumed at 9ea0452aa3c9: 3 steps passed earlier at this commit and tree, not run again; their logs: ...)`. Whether a resumed run meets the merge rule is a person's call.

**Done (nightly step limits, VER-48, done).** `euc-verify suite` and `run` take `--except GATE` (repeatable), which leaves the named gates out of whatever the other options select and refuses an unknown id; `engine/ci/nightly.ron` runs the long gates with `--only` in steps of their own and the rest with `--except`, and `xtask check-plan` holds each such step's `timeout_min` to its gates' `timeout_s` plus 30 minutes (build-system spec, nightly pipeline).

**Done (flake quarantine and retention, VER-02, done).** Each flaky gate on a run of the main line (a suite with no change under test) is counted in `.eucalyptus/verify/flakes.json` (`FlakeLedger`). A gate whose `flake_policy` sets `quarantine: true` and that flakes `verify.quarantine_after` times within `verify.quarantine_window_days` is quarantined: its flake finding becomes `Quarantined` and a follow-up task is filed through a `FollowUpBoard`, which the `euc-verify` binary implements over the project's task board; with no task filed there is no quarantine. A quarantined gate still runs in every suite, a run that fails every attempt still fails, and every report lists the quarantines (`GateReport::quarantined`, a reviewed change to the report schema golden) and its summary names them. Flakes on a change's own suite are filed but never counted, so a change cannot quarantine its own failing test. Before each run, run folders older than `verify.repro_retention_days` are deleted and findings drop the evidence that pointed into them. No gate in `verify/gates/` opts into quarantine yet; that is a qa-lead change. Lifting a quarantine (`FlakeLedger::release`) has no command yet.

**Done (report schema, protected-file review).** A report's `quarantined` list is optional: it is left out of the JSON when empty and is not in the schema's `required`, so a `euc_verify.gate_report.v1` report sealed before quarantine existed still reads, matches the schema and passes `hash_ok` (`a_v1_report_without_quarantine_keeps_its_hash`).

**Done (playtest bots, VER-03, done).** `euc_verify_bots` (L6, `#![forbid(unsafe_code)]`) has the `PlaytestBot` trait (`kind`, `reset`, `act` from a read-only `BotObservation` to an `InputFrame`, `wants_restore`, and `wants_snapshot`/`snapshot_taken` for explorers), the `Detector` trait over a `DetectorObservation` (the bot's view plus fall state, ground, kill-Z, bounds, nearby bodies and tick time), and `BotWorld`, the headless game a run drives, whose only input is `step` with each player's frame. `BotRun` seats bots on players, steps the world, runs each player's detectors every tick (reset after a restore), times every `act` against `verify.bot_act_budget_us`, and returns a `BotReport` with `FindingDraft`s for `euc_verify` to file and each bot's coverage; `coverage_findings` files one under `verify.explorer_coverage_min`. `ScriptedBot` walks a `BotScript` (`verify/bots/*.ron`: waypoints with radius and wait, optionally looped). `ExplorerBot` is a small Go-Explore over X–Z cells: each new cell is snapshotted, it wanders holding directions toward unarchived cells (random when none), and every 90 ticks restores the archived cell with the highest weight (rarely visited, rarely chosen, beside unreached cells). Pressing without moving, it lingers instead, turning an eighth at a time, for `with_linger_s` (set past `verify.detect.stuck_s`), so a stuck spot is held long enough to be found. Detectors: stuck (`verify.detect.stuck_s`, `stuck_variance_m2`, input active and not an intended idle), fall-through (`fall_below_m` under the ground or below kill-Z with no fall state), out of bounds (`out_of_bounds_s`), physics explosion (`explosion_speed_mps`, `explosion_energy_ratio` from at least a joule) and hitch (`hitch_ratio`); each but hitch fires once and re-arms when its condition clears, and hitch reports every slow tick for filing to dedupe. `BotSettings` reads them and the bot settings from the project's values; all are live but `verify.explorer_coverage_target`, which only the test reads until a nightly sweep exists. `fixture::FixtureMap` is a text-drawn grid world with walls, glue (a stuck spot) and a hole with no fall state. Tests: `stuck_detector_fires_on_fixture_map` (the default 30 s, on a lap through glue; the same lap without it finds nothing), `explorer_reaches_coverage_target_on_fixture` (at least `verify.explorer_coverage_target` of a six-room map in five minutes of play on four seeds, the same each time per seed), `bots_only_emit_input_frames` (a checking world: frames for the stepped tick in the setup's shape, nothing moves between steps but a restore), `a_hole_in_the_floor_is_a_fall_through` and `coverage_under_the_floor_is_a_finding`, plus the detectors' unit tests.

**Done (bots on headless sessions, VER-11, done).** `SessionWorld` is a `BotWorld` over `euc_verify`'s `HeadlessSession`, so bots play an engine-mcp session (in process through `McpSession`, or a process session): each bot frame becomes one tick of `input_inject` (action values named by the session's input schema, so the session's own input path carries it and its call log replays it), each player's view is read from engine-mcp's new `session_observe` after every step and restore, and snapshots are the session's. A session keeps only its last 16 snapshots; a restore of a dropped one tells the bot (`restore_failed`), and the explorer re-snapshots that cell. `SoftLockDetector` reports an objective that is not done and that the game says it cannot reach (`ObjectiveView::reachable`, false) for `verify.detect.soft_lock_s`, now live; objectives whose reachability is unknown never count. A restore rewinds the world and resets every detector, so soft-locks are for bots that play on. A run seats at most one bot that restores (`PlaytestBot::restores`), since a restore rewinds every player, and per-world detectors (`Detector::per_world`, the hitch detector) run once per tick, not once per player. The explorer's linger follows `verify.detect.stuck_s` (`ExplorerBot::for_settings`), is capped at ten minutes, and happens once per cell. An explosion detector that sees several bodies explode in one tick reports each in turn. The explorer chooses its return a little each tick: every `act` weighs the next 32 archived cells (`SCAN_PER_TICK`), wrapping round, with each cell's unreached neighbours kept as cells arrive, so one call costs the same on any map. `bench_bot_act` times every `act` of the scripted and explorer bots on a 2,400-cell room after 60,000 ticks of play, records each batch's 99.9th percentile as `euc_verify::bench_bot_act` against the 50 µs hard limit (about 4 and 25 to 35 µs optimised on the CI container), and fails with a `PerfRegression` finding past `verify.bot_act_budget_us`. Tests: `a_scripted_bot_walks_a_session_pawn_through_its_input`, `an_unreachable_objective_is_a_soft_lock`, `an_explorer_plays_a_session_past_the_snapshots_it_keeps`, `a_run_seats_one_restoring_bot` and `a_hitch_is_reported_once_per_world`.

**Done (hit-registration scenarios, VER-04, done).** `euc_verify_bots::hitreg` plays scripted shots offline. A `HitCase` (serde, RON) names a weapon with no recoil or spread (`CaseWeapon`: hitscan with a range, a projectile with speed, gravity scale, drag and radius, or a melee swing with reach, radius and hit window), a base damage and falloff, the world point the shooter aims at, the tick it fires on and a `TargetPath` (start and constant velocity). `run_case` builds a fresh deterministic world each time: a bot pawn at the origin facing +X, its standing eye set to `EYE` (0, 1.6, 0) through `PawnEye` once it has settled (0.7 m lower for a `crouched` case; the runner looks from `eye_of` and reports it), a floor, and the target as two kinematic boxes, a body with a `DamageTaker` and a head `HitZoneCollider`, moved before every tick. It fires through the player path (`PawnInput` actions into `euc_gameplay_weapons`) and returns the `Damaged` events on the target (`RegisteredHit`: tick, zone, amount) and its health. The scene's sizes and timing rules are constants and module docs, so outcomes can be worked out by hand: a hitscan shot meets the target where it is on its fire tick, a projectile makes its first sweep on its fire tick and covers one tick's path each tick, so on tick k it covers [k−f, k−f+1]·s from the muzzle (f the fire tick, s the distance it travels in a tick), and a timed swing is open from 0.2 to 0.4 s after the press. `tests/hitreg.rs` holds 23 cases with their outcomes derived in comments (still, crossing, led and unled, strafing, rising and diagonal targets; head and body; falloff; out of range; projectiles straight and under gravity; swings in reach, out of reach, walked into and too late; a crouched head shot, GAME-26), each with at least 2 cm to spare, and runs them twice, matching hits to the bit. The cases are data, so the P3b network run can reuse them.

`euc_engine_mcp` depends on this crate (AGENT-14, and the `verify.*` surface it will register): its `tasks_get` lists a task's golden proposals through `FsGoldenStore`'s `LinkSource`. This crate uses engine-mcp sessions through a `Registry` it is given, and `euc_engine_mcp` only in `tests/`, never in `src/` unit tests.

**Done (budget targets read by unit, VER-12, done).** `Quantity::parse_all` in `perf.rs` is the one tokenizer for budget cells, and `parse_cell` returns its first number. It finds every number in a cell with the unit after it, skips labels (`p99`), scales a count by `k` or `M` (`16k`, `25k/s`) after units have been tried, and treats ` / ` as alternatives only when a number follows it (`≤ 0.05 ms / tick` is per tick). `budgets-sync` reads a row's target by unit: against a count hard limit with no unit, the cell's only number, which must have none; otherwise the first number in a comparable unit. A unitless number never borrows the hard limit's unit. A target it cannot read is `None`, the row is still enforced on its hard limit, and `SyncReport::target_notes` holds why; `--check` and `--write` print each as `note: ...` in row order without changing the exit code. Two target notes print today, for `euc_input`'s two alternative targets. The baselines change in a commit of their own: `bench_projectiles`' target from 0.016 s to 0.0006 s, `bench_path_throughput`'s target and hard limit from 50 and 25 to 50,000 and 25,000, and `bench_regions`' target from none to 0.05 ms. Tests: `budget_cells_tokenize`, `targets_take_the_hard_limits_unit`, `no_landed_target_is_past_its_hard_limit` and three more assertions in `the_project_specs_parse`. A follow-up refuses the shapes the PR review found the parser guessing at (`Quantity::read_cell` says why): alternatives written with `<=`, tabs, `12/25 B` or a `/` before a value anywhere in the cell, a range before the cell's first value (`2–4 ms at 16 workers`), and a unit per a time word (`1 GB/sec`); `0.6 ms/tick` reads as a time. `budgets-sync` also prints a note for every bench row whose hard limit is not read (`SyncReport::limit_notes`), five today, without changing the exit code.

**Done (a host header for budget evidence, REPL-33, done).** `bench::host_header()` returns one line with the CPU model (`/proc/cpuinfo`, else `unknown`), the core count and `bench::calibrate()`: a fixed pure-CPU loop (20M rounds of a xorshift and a dependent multiply-add, five runs, fastest and median in ms). A bench whose log backs a budget claim prints it just before it measures; replication's `bench_repl_16x60*` and `bench_replay_append*` do. The perf gate does not read it yet. How a cloud host's figure is judged is TRAN-23's Resolution (delegated review, 2026-11-19, in the transport build spec): by margin, with the calibration spread, steal and the plain mean against the least of three deciding whether a run is valid, never by scaling; VER-15 adds the CPU family, model, stepping and steal to the header.

**Built (CPU signature and steal, VER-15, done; ticks over the limit, VER-17, done).** `host_header()` now names the CPU's family, model and stepping after its model line (`bench::cpu_signature()`, from the first processor in `/proc/cpuinfo`; `unknown` elsewhere). `bench::StealMeter::start()` reads `/proc/stat`'s first line, and `percent()` or `report()` give steal over the bench as a share of all CPU time (`steal n/a` where it cannot be read). `bench_replay_append*` prints the steal over its three runs, and for each run lists the session ticks over the 0.3 ms hard limit (at most 32, then a count), so a tick slow in every run reads as the code's and one slow in a single run as the host's. What the benches assert and record is unchanged.

**Built (an instruction-count report, VER-16, done).** A hot-path bench wraps each measured unit in `bench::counted`, opens the count after its warm-up with `bench::count_from_here` and records the units with `bench::record_counted` (which, like `record`, needs `exclusive()`; taking `exclusive()` starts a bench's count from zero). `cargo run -p xtask -- instr [--repeat N] [--out FILE] [--bench PACKAGE:TEST:NAME]...` (`euc-verify instr`, `euc_verify::instr`) builds each bench in release and runs it alone under valgrind's callgrind with `--collect-atstart=no --toggle-collect=` the harness's marker function, so only the measured units' instructions are counted, then prints instructions per unit; with `--repeat` it fails when a bench's runs differ by more than 1%. It covers `bench_replay_append` (the recorder's tick) and `bench_repl_16x60` (the server's replication tick). Callgrind counts the same on any host whatever its load or steal and needs no kernel permission, so it works in cloud containers, where hardware counters cannot be read; hosts without valgrind (macOS, Windows) print `n/a` and exit 0. A report, not a gate: no gate or baseline reads it.

**Done (16-client net soak, VER-05, done).** `euc_verify_bots::net_soak` runs one server and N predicted network clients in one process on `LoopbackNet` and one simulated clock, through `euc_gameplay_net`'s harness with the production plugins, each client behind its own `NetConditioner` (the gate's link: 50 ms each way, 2 ms jitter, 1% loss). The scene is a walled yard; each client follows a script that walks, turns, aims at the nearest remote pawn it draws, fires and walks into its partner. The server runs `AntiCheatServerPlugin` with every engine validator. `SoakBudgets::from_specs` reads the limits from the module specs' budget rows by name (replication's P3 downstream per client, prediction's visible snaps), and `judge` fails the run on: a client not connected, synced and owning its pawn after the settle time, or players that did not move, turn and push; a client whose measured link is not the one it was given; a client's copies away from the server's after standing still; any `Review` or `Restrict` finding about a client; per-client downstream UDP payload above the average or the one-second peak; fewer than 99% of visible snaps under 5 cm or a correction past the snap distance; a shot the server judged whose hit confirm never reached its client, or fire-to-confirm latency past the criterion for more than 1% of shots or past its hard bound, which allows a tick for each snapshot to the shooter lost in an unbroken run from the judging tick and each tick a lost input frame made the server fire late (NETC-51, review; the explained ones are reported), or a confirm whose judging-to-arrival leg, less its lost run, passes the link's one-way latency and jitter + 1 tick (NETC-32: the interim fence, p99 13 ticks and largest 14, is gone, and NETC-50 removed the heard-tick proxy); a shot a client fired that the server never did (any, in the nightly form; pre-merge, one with no late input frame beside it, until NETC-25); and any bot detector firing. The spec's hit-verdict row is reported and not judged until NETC-25 corrects it (see Network soak). Server tick time, upstream bytes, rollbacks, re-simulated ticks, interpolation starvation and bytes by component and by relevant entity are reported, not judged. The report is deterministic apart from its wall-time fields. Two forms: a test of 10 simulated seconds run twice and compared (`tests/net_soak.rs`), and `cargo run --release -p xtask -- soak net --minutes 10 --clients 16 --seed 1`, which the nightly `gate.net_soak` runs and which writes `engine/target/soak/net_soak.json` (at most 1 MB). It is the deterministic half of the P3b → P4 gate; the real-UDP run is MCP-23's. **The nightly gate fails today** on two engine defects the first run found, each with a WP on the gate: a fire press in an input frame that arrives late is lost (NETC-25), and honest clients walking against another pawn draw movement `Review` findings (ACHT-12).

**Done (net soak over real UDP, MCP-23, done).** `euc_verify_bots::net_soak_udp` runs the same soak with the server and each client as its own `eucalyptus-session` process on 127.0.0.1 UDP, started through `euc_verify_scenes`'s process runtime with a per-session key on stdin, each client behind its own conditioner, free-running on the wall clock for wall seconds: `cargo run --release -p xtask -- soak net --transport udp --minutes 10 --clients 16 --seed 1`, which the nightly `gate.net_soak_udp` runs and which writes `engine/target/soak/net_soak_udp.json`. xtask builds both binaries from one tree and `net-soak` refuses a child of another build. It is judged as the deterministic soak, with convergence after a stand-still (240 ticks, to 300 while a copy is out, within 5 cm) in place of the state comparison, the shot-to-verdict fence reported rather than judged, bandwidth peaks over 60-tick windows, and the server's kernel drops judged at 0 with no flooder. Rows red for an open WP carry `known_red` and still fail (none today; NETC-55's unfired shots carried one until its G3); PHYS-25's movement `Review` findings carried one until PHYS-25's mover (PR B) took it off. A host probe (a 1 ms sleep loop, steal time and the session's CPU share) makes a run on an overloaded host inconclusive, exit 2. Its thresholds (probe p99 3 ms, worst 100 ms, steal 2%, session share 0.5) were set from the gate-host runs by the VER-18 ruling; the probe does not see CPU-bound load beside the session, which VER-44 adds as a signal of its own. `--flood RATE[:PAYLOAD]` adds junk datagrams at the session's own server, reported, never judged and never in a gate. SIGINT and SIGTERM close the session and kill every child (`euc_platform`'s stop flag). It proves real sockets on one host's loopback, not a real network: no clock skew, the path is still the conditioner's. The gate runs on Linux only: on Windows `net-soak --transport udp` exits 2, and the host probe and the kernel-drop count read Linux interfaces (`/proc` and the per-socket drop count). Since #465's review it also fails on floors (server ticks, each client's ticks, every client firing), on a verdict a client never heard, on dropped detector rows and on a missing kernel-drop count on Linux, and reports the server's IO and endpoint counters.

**Built (browser clients in the UDP soak, VER-34, done).** `xtask soak net --transport udp --web-clients <n>` runs the last n clients as a wasm32 page (`xtask/fixtures/web_soak`) in headless Chromium, all through one WebTransport gateway the host starts, to the same server, which trusts the gateway through `net.trusted_gateways` applied by `apply_session`. The host mints each browser client's connect token, and the session key never reaches the page. The browser client runs the native children's client half (`euc_verify_scenes::udp_client`) and link model (`euc_verify_scenes::link`), and is judged on every native row. Every UDP soak run, with browser clients or without, carries REPL-47 snapshot digests, sampled every 60 ticks, in its server's and clients' records, and a `same_state` row fails on any mismatch or on coverage under 90%, by REPL-47's comparison rule; so the nightly `gate.net_soak_udp` (16 native clients) is judged on it too. The in-process loopback soak (VER-05) has no digests. `--web-fault` builds the page with REPL-47's digest fault, which the row must name. A browser client is also judged against the native clients of the same run: added loss within 0.1 points each way and round trip within 17 ms (median) and 34 ms (p95), the `verify.soak_udp.browser_*` settings set from five nightly runs (VER-61), recorded in the report, with no inbox drop, no datagram dropped or shed by the gateway and no relay fault at the server (`browser_loss`, `browser_rtt`, `relay`). Neither row passes for want of numbers: a run with no native client, a client with a round trip on under 90% of the measured seconds, or one that sent nothing, fails. Before the session it signs in to `online-accounts` through `FetchTransport` with a dev token its child mints, and the same call from an origin not on `online.web_origins` must be refused (`signin`). `key` fails when the session key is in any of exactly these: each child's transcript of what it gave the page and what the page printed, the gateway's log, the step's log (net-soak's stdout and stderr with every child's stderr, which `xtask soak net` copies to a file as it prints it), and the report. It does not read the services' own files or the browser's profile. The child takes its dev sign-in token out of the lines it prints. The page's `maxDatagramSize`, frame interval and step times, the gateway's counters and the renderer's CPU are reported; the host's CPU share and peak memory count Chromium, the services and the gateway; and `same_state` also fails when the server sampled a client on under 90% of the run's sampling ticks. The page steps from a 4 ms timer, because headless Chromium gives it 15 animation frames a second during a session (VER-56 finds why). It runs nightly as "net soak web" (`ci/nightly.ron`, 30 min) and writes `target/soak/net_soak_web.json`.

**Done (a prediction row in both net soaks, NETC-28, done).** Both soaks follow each client's prediction from its first predicted tick, through the connect, not only the measured window (`soak::records::PredictionWatch`; the loopback soak through `Scene::try_connect_and_own_watched`), and judge a `prediction` row per client, counting entity states. After a warm-up of 2 s at the client's tick rate it fails any snap to a state older than the history or ahead of it; more than 100 states compared and none inside the history; fewer compares inside the history than half the ticks predicted, or a client that never got past the warm-up; and a skip of a state from before the history taken a whole ring after the history last began. It names the client and the first offending predicted tick; start-up snaps and skips are reported. The loopback soak has a spike scenario apart from the gate (`SoakConfig::spike`, `net-soak --spike`: client 0's link at 400 ms for 2 ticks, 10 s in), judged whole: inside a window derived from the tick rate (`Spike::excused_ticks`: the spike, a round trip at its latency, the ring, and clock sync's resync debounce and cool-down) the spiked client's snaps and skips are reported, one resync is allowed, and its unfired shots predicted between the spike and its first compare inside the history after it are excused and listed with their ticks; everything else is judged. The UDP gate profile has no spike.

**Started (shot paths in both net soaks, NETC-25 PR 1, reported).** Both soaks grade each shot from the server's own records (`soak::shot_log`, `euc_verify_bots::shot_path`): the predicted and fired ticks, the frame kind there, the claim's fate, split rows (never fired, fired late, fired on a synthesised frame, fired on a real frame with no claim, mismatched claim, verdict late, phantom, unexplained) and every synthesised or late frame's cause (single loss, burst, client late, margin drift, flood cap, unknown), from the server's arrival trace, the client's send record and the conditioner's own drop count. The UDP server child records the per-tick weapon shot count the loopback soak reads. All reported; the `unfired_shots` rule is unchanged until NETC-25's PR 2.

**Done (streaming gates, VER-06, done).** `euc_verify_bots::streaming` plays a `StreamCase` through world partition with no renderer: a generated world (`StreamWorld`: a city of leaf cells with entities, HLOD proxies above, a scripted disk with latency and seeded jitter), a route for one streaming source (a path at a constant speed, with laps, or seeded teleports that pin the destination and wait for it), and the engine's default `world.*` settings. `run_case` returns a `StreamReport`: pop-in events and cell-ticks, hole cell-ticks, deadlines, the most entities spawned and cells activated in a tick, peak resident cells and bytes in flight, entities and cells at each lap's end, the longest teleport wait, what is left after the source is removed, and a hash of every state transition. `StreamReport::check` compares it with `StreamLimits`, whose `target` and `hard` values are world partition's budget table (0 and 3 pop-ins per 10 minutes, 0 holes, a teleport ready in 1.5 s and 3 s, 1% growth). The cases are `drive_300`, `fly_500`, `teleport_random` and `circuit`; the tests run them shortened and show each gate failing when streaming is made worse; the full lengths are an ignored test. A run is counted in ticks and cells, so it is the same on every machine. They run on a generated world until the P4 game's exists.

**Built (interiors, WPART-39, review).** `interior_hop` is a fifth streaming case: `StreamWorld::interior_city` adds a street of buildings to the generated city, `StreamRoute::InteriorHop` walks through their doors, and `StreamReport` and `StreamLimits` gain interior pop-ins, holes and leaks. `gate.streaming_full` runs it with the others. The report counts the interiors' deadlines apart, and `StreamLimits` holds the cells' and the interiors' deadlines in every case, each on their own, to 99.5% (hard 98%; WPART-47 and WPART-48, review). A want let go after its deadline is a miss, and proxies in range and not resident are counted (`late_proxy_ticks`, `late_proxy_events`) and held to world partition's HLOD gap row, 0, in every case (WPART-49, review). `StreamReport` gives the peak count and bytes of resident proxies and the peak bytes of proxies being read, and `StreamLimits::max_proxy_resident_bytes` holds them to the resident payload row, 6 GB (hard 8 GB; WPART-50, review).

**Built (nightly streaming gate, VER-28, done).** `gate.streaming_full` in `verify/gates/engine.ron` (Soak, Nightly and Release; waiting for the qa-lead's approval) runs the ignored `the_full_length_cases_meet_the_target` in release: `drive_300`, `fly_500`, `teleport_random` and `circuit` at full length. It prints a `pass`/`FAIL` line per case for world partition's target and hard columns (`StreamReport::judge`, `StreamVerdict`) with every broken limit, and fails when a case misses the target, saying whether it is inside the hard limit. `run_case_timed` returns a `StreamTiming` beside the report, the wall time of each counted tick's partition update, logged with the bench host header and never judged; the report stays the same on every machine. `xtask ci` never runs it. On a 4-core container the update takes 2.4 to 3.4 ms a tick, 88% of it in the HLOD runtime's walk below each proxy cell (WPART-32).

**Done (soak desync by component and a dropped-fire fault, VER-13, done).** The net soak's desync row compares every replicated component of every held entity with the server's view (remote proxies at their state tick, predicted entities at the server's tick from the prediction history, predicted values within their tolerance), and two faults fail end to end: a corrupted `NetWeapon` on `desync` and a fire press the server drops on `unfired_shots`, naming the client.

**Done (GPU tests cannot skip on a GPU machine, VER-21, done).** GPU tests get their device from `euc_rhi::Device::headless_for_test` (or `Device::for_test` for a device made their own way), which returns `None` to skip without an adapter, panics instead when `EUC_REQUIRE_GPU=1`, panics on any other device error, and prints the adapter's name, type, backend and driver once per test binary to the stderr handle, past the test harness's capture. `xtask ci` sets the variable for its steps when a Vulkan driver manifest is installed (Linux: `VK_DRIVER_FILES`, `VK_ICD_FILENAMES` or the loader's `icd.d` directories), unless the caller set it, and prints why.

**Gate runs keep their captures (DIAG-07, done).** The gate runner sets `EUC_DIAG_CAPTURE_DIR` to `<run>/<gate>.captures/` for each gate, so a diagnostics capture a gate's process writes (`euc_diagnostics::capture_root`) stays in the run folder and goes with it when `prune_runs` removes the run; a failed gate's findings name that folder as evidence when it holds a capture (`captures_dir`). The runner names the variable itself and does not link diagnostics.

**Done (a seeded wave-order run in the determinism step, VER-24, done).** The determinism test compares the serial run a second time with a run on the parallel executor whose pool is `JobMode::Shuffle` with a fixed seed, so each wave's jobs start in an order that differs from the serial one and is the same on every machine; `xtask determinism` requires both comparisons to hold and prints both schedules. Systems in one wave that share state the schedule cannot see are caught by construction: `a_wave_order_dependence_fails_the_shuffled_run` fails the shuffled comparison on every run.

**Built (determinism across builds, VER-14, done).** The determinism step also runs the headless world's trace test (`determinism_trace` in `euc_ecs/tests/headless.rs`) in two builds: A as the double run builds it, and B with `euc_ecs`'s `tools` feature added, `codegen-units=1` and a target directory of its own that the step deletes. Each run writes a line per tick (the tick and the state hash), and `xtask determinism` compares the two traces and names the first tick that differs. A is run twice and must match itself first, so a difference is the build's. The test-only `cross-build-fixture` feature folds eight `TypeId`s into the state; built in A and B it must differ (it does, at tick 1), or the step fails. A networked scene, a server and two predicting clients over the loopback link with a seeded conditioner and a virtual clock (`prediction_trace` in `euc_netcode/tests/prediction.rs`), is compared the same way by `xtask determinism-net`, with `euc_netcode`'s and `euc_replication`'s `tools` in B; per tick it hashes the server's and each client's world state and the packets each client's connection carried in the last two seconds, from the server's packet log. Each trace covers `verify.cross_build_ticks` ticks. It runs in the nightly pipeline, since its second release build adds over a minute to every change. `check-test-hooks` fails a session host that turns either determinism fixture on. A replay recorded with a keyframe source (`hooked_replay_trace` in `euc_replication/tests/keyframe_hooks.rs`), its playback per tick, its keyframe seeks and the version 2 file's bytes, is compared across two processes of build A by the pre-merge step, and against build B with `euc_replication`'s `tools` by `xtask determinism-net`; a change to the replay recorder or reader runs `determinism-net` before it merges (REPL-45, done). Its hashes are std's `DefaultHasher` over the bytes alone, so the trace compares runs and builds within one toolchain and target, not across platforms.

**Done (explorer and session restore follow-ups, VER-25, done).** A dropped snapshot is found through an index, not a walk of the archive; the longest linger is past the longest stuck window; a linger of zero never lingers; a session restore that rewound the world counts as a restore even when its views cannot be read, and that read ends the run at the next step; a session run twice gives the same report.

**Done (benchmarks time alone, VER-26, done).** Every `bench_*` and `measure_*` test holds `euc_verify_harness::bench::exclusive()`, a process-wide guard, for its whole body, so two benches in one binary never run at once and a bench's helper threads compete with no other bench; `record` panics without it. The assertions in bench files that read wall time are listed for VER-29.

**Built (bench wall-time assertions sorted, VER-29, done).** Every entry of `build/ai-tooling/bench-wall-time-asserts.md` is marked: a recorded row, a WP or struck off with the reason. `euc_telemetry`'s `bench_emit`, which held every `cargo test` to 50 µs of wall time per emit, is now an ignored bench under `exclusive()` that records `euc_telemetry::bench_emit` per emit against telemetry's row (≤ 200 ns, hard limit 1 µs; its reference baseline is listed without samples and is VER-20's to record), and a plain test keeps the emit's functional checks with no timing. `euc_platform`'s three 5 s waits on datagrams are PLAT-28. Two benches that measure a budgeted time but only print it (`bench_load_16x60_sans_io`, `bench_motion`) are carried to VER-20 as candidates for recorded rows.

**Done (a browser smoke in headless Chromium, VER-31, done).** `cargo run -p xtask -- web --smoke [shot.png]` builds the engine's 2D fixture (`engine/xtask/fixtures/web_2d`, a workspace member that draws four flat quadrants and a marker that turns from red to green when the right arrow reaches the game) with `xtask web`, serves it on loopback, and plays it in a headless Chromium on SwiftShader, driven over the DevTools protocol by xtask itself (`xtask/src/cdp.rs`, std only: a loopback WebSocket, no Node). It waits for the module to start and 30 frames, presses and releases the right arrow, saves a screenshot, and fails on any console error, uncaught exception or error log entry (a panic reaches the console through the client's hook), on a page of one flat colour, or when the marker is not green. `--manifest-path` and `--out` smoke another game with the same checks bar the marker. The screenshot is compared by FLIP (`euc-verify flip`) with the approved golden in the protected `goldens/web/web_2d.png` (VER-36, done), and a missing golden fails the step. The golden was taken on SwiftShader on Linux: SwiftShader at its size is compared within `verify.golden.image_*`, and a named hardware adapter at its size, off Linux or under `EUC_SMOKE_CHROME_ARGS`, within `verify.golden.hardware_image_*` (mean 0.02, p99 0.2, provisional until a person's Windows and macOS runs; `euc-verify flip --hardware`; VER-43, review). `xtask ci` runs it as `browser smoke`, and the fixture's web release (`--package`) as `browser smoke package` (VER-70, review); a missing Chromium, wasm32 target, clang or `wasm-bindgen-cli` fails the step unless `--allow-missing chromium`, which the last line names. Chromium is found from `CHROME`, `PATH`, Playwright's folders, then Chrome's install folder, and never downloaded.

**Built (the web smoke without a browser, VER-55, done).** `cargo run -p xtask -- web --smoke --no-browser` (the fixture, or a game with `--manifest-path` and `--out`; with `--package`, its web release, where a missing binaryen means no `wasm-opt` and the report says so) builds the folder as the browser smoke does and plays nothing. It checks statically (`xtask/src/web_static.rs`): the page's `<script type="module">` imports a module in the folder that exports what the page imports from it; that module's own imports (wasm-bindgen's snippets) are in the folder; the `.wasm` it names exists; every import of that wasm, read from its import section, is a key under its module in the object `__wbg_get_imports` returns (object literals, `x.y = ...` assignments and aliases are followed, so the older `imports.wbg.*` shape reads too); and every export the module reads as `wasm.<name>` or `wasm["<name>"]` is in the wasm's export section. Every miss is listed, by name. It needs the wasm32 target, clang and the pinned `wasm-bindgen-cli`, not a Chromium; a browser smoke without a Chromium fails as before and names `--no-browser`, and the `browser smoke` step still plays the page. It is a weaker check than playing: it finds a glue and wasm that do not match, not a page that does not start.

**Built (a game's own page, VER-57, done).** `xtask web ... --page <file>` checks a game's own HTML page without a browser (`web_static::check_page`), in both smoke modes and without `--smoke`, before any page is played: every local `src` and `href` (but `<a>`) and the `euc-content` metas name files that are there, read from the page's folder as the site's root; every module script (inline or `src`) imports files that are there and takes only names its module exports (named, `ns.name`, destructured `await import(…)`); the files it loads by `fetch("…")`, `new URL("…", import.meta.url)` and `.wasm` literals are there; its one wasm-bindgen module's snippets are there and its wasm (the one the page hands init, else the module's) matches it by the VER-55 glue check; and every name read off what init returns is a wasm export. The browser smoke still plays the page xtask writes. Static only: computed URLs are not followed.

**Built (where `xtask web` builds, VER-58, done).** A game outside the engine workspace builds its wasm in `<engine target>/web-games/<workspace folder>-<hash>` rather than its own `target/` (which fails on a mount without exec); `--target-dir` or `CARGO_TARGET_DIR` overrides it, and the engine's fixtures build in the engine's target as before.

**Built (the page checks its own pixels, VER-40, done).** A screenshot of a WebGPU canvas in headless Chromium was blank when this was built; on Chrome for Testing 158 with xtask's launch (`--headless=new`, ANGLE on Vulkan) both fixtures' WebGPU screenshots are drawn (VER-32), and the smoke judges a screenshot only when it is drawn. A game that sets `ClientDesc::frame_checks` (off by default; the fixture sets it, and without it a check logs that frame checks are off) can call `Client::check_frame(label, points)`, which reads back the next frame drawn to a page's window and logs `euc: frame check <label> <name>@<x>,<y>=<r>,<g>,<b> ...`. On WebGPU the client configures that game's canvas with `COPY_SRC`, copies the swapchain image after the frame's submit and before its present, and reads it on a later frame through `Device::read_texture_async`. `wgpu`'s WebGL2 surface cannot be copied from, so there the page reads its canvas right after the present, in the same task, through a 2D canvas. Off the web the check logs that it failed. The fixture checks the frame after its recovery (marker red) and the frame that draws the key (marker green), at the marker and the middle of each quadrant. `xtask web --smoke` requires both checks on both backends, with every colour within 8 of the fixture's, and on WebGL2, and on WebGPU when its screenshot is drawn, the screenshot's pixels where the page read them within 2 of what it read. On Linux the WebGPU run uses ANGLE's Vulkan backend (`--use-angle=vulkan --enable-features=Vulkan`, SwiftShader's Vulkan, which Chrome ships): on SwiftShader's GL, headless Chrome refuses every buffer map of a device once it has drawn to a canvas ("A valid external Instance reference no longer exists"). The WebGPU run's screenshots are still saved, and judged when not one flat colour. Once the page's device lands it logs `euc: gpu adapter <name> (<type>, <driver>)`; Chrome gives `wgpu` an empty description, so on WebGPU the name is the vendor and architecture of the browser's `GPUAdapterInfo`. Every run prints that line, and the WebGPU run fails without a named one. The check found the WebGPU page drawn too dark (a linear canvas written with linear colours), which the RHI now draws through an sRGB view.

**Done (the 3D web smoke, VER-32, done).** `xtask web-3d` builds `xtask/fixtures/web_3d`, a lit 3D scene with a skinned character on the `deferred` pipeline, for wasm32 and plays it on WebGPU in headless Chromium (SwiftShader). The page checks its settled frame at seven named points, judged against the same frame natively on lavapipe within 8 with a known-bad ratchet; frame times are reported, not gated; a 420 s settle limit fails as "pipelines did not settle". It is a nightly step of its own (20 minutes). Since VER-49 (done) the screenshot is compared by FLIP with the approved golden `goldens/web/web_3d.png`, taken on SwiftShader on Linux at the Low preset (retaken by VER-76 after ENV-31 changed the light); a missing golden fails the step. Only SwiftShader on the CPU is compared: an unnamed or other adapter fails on Linux with the default switches and is skipped elsewhere. The page starts on Low and holds the 23rd frame after it drops its temporal histories (VER-77) for the screenshot (VER-76); the native shot takes the same preset next (VER-62), and the smokes name the browser (VER-63).

**Done (SurfaceContract and DocFreshness over the catalogue export, VER-27, done).** `euc_verify::surface` runs every example of every tool on a registry of its own, after fixtures for what it names (a fresh session for `s1`, a network simulation for `n1`), and checks each output against the tool's output schema from the catalogue export; a panic or an output that breaks its schema fails, and refusals and examples their own tool refuses are held to `verify/surface_contract.ron`, where an unlisted one fails and a listed one that no longer happens fails. Since MCP-38 (done) every tool whose example runs declares an output schema, so every output that runs is checked (120 of 276 examples; the gate's log line counts them), and the six examples their own tools refused are off the baseline. `euc_verify::freshness` reads the tool names in each module spec's "Agent surface" tables (a dot read as an underscore) and compares them both ways with engine-mcp's committed `catalogue.json`, held to `verify/doc_freshness.ron` the same way. `tests/surface_contract.rs` (255 examples on `euc_engine_mcp`'s registry over empty project folders, about 50 s) and `tests/doc_freshness.rs` are the commands of `gate.surface_contract` and `gate.doc_freshness`, pre-merge, waiting for the qa-lead's approval.

**Built (a scratch folder per test, VER-35, done).** `euc_verify_harness::scratch_dir(name)` (and `scratch_dir_in(parent, name)`) returns a `ScratchDir`: a fresh folder `<name>-<pid>-<n>` under `temp_dir()/euc-scratch`, made with one `create_dir` so no two calls in any process get the same one, removed with its contents on drop (`EUC_VERIFY_KEEP_SCRATCH=1` keeps it). `xtask check-deps` runs a scratch path check (`xtask/src/scratch_guard.rs`) over `engine/crates` and `engine/xtask`: a temporary folder joined with a fixed name, a `/tmp/` literal, or, in test code, a helper whose folder is unique per process at most that two tests reach with the same name, fails it, with an allow-list of sites each named with why. TERR-32's flaky `baked_lighting.rs` cook used such a helper; it and three other tests now take `scratch_dir`. Sites in networking, online, packaging and MCP crates stay on the allow-list for their owners.

**Built (fuzz workers, VER-07, done).** `euc_verify_harness::fuzz` is a fuzzer on the pinned stable toolchain: a coverage-free, structure-aware mutator over seed corpora (bit flips, interesting integers, length nudges, truncation, insertion, deletion, duplicated ranges, splices), deterministic from a seed, so input `i` of a target is a function of the seed, the target's name and `i`. Each input is checked for a panic, a single allocation over the target's bound (default 1 MiB or 16 times the input, through the binary's `euc_memory::CountingAllocator`), a hang past `verify.fuzz_hang_s` (a watchdog thread), and, where a writer exists, a round trip whose two writes must be the same bytes. A failure keeps a reproducer in a kept scratch folder and prints the target, seed, case and the command that replays it (`EUC_FUZZ_TARGET`, `EUC_FUZZ_REPLAY`). 36 decoder crates carry a `tests/fuzz.rs` with 116 targets (cooked assets, packages, saves, edit logs, recordings, ghosts, challenge results, journals, cell payloads, caches, importers of mod formats), seeded by their own encoders; `cargo test` runs 200 inputs a target, about 2.7 s of test time in all. `xtask fuzz` runs every target in release with overflow checks for `verify.fuzz_seconds`, from the day number as the seed (printed), reruns an aborted crate with each input traced to disk, and is the nightly `gate.fuzz` (Fuzz, Nightly and Release; waiting for the qa-lead's approval). The first runs found and fixed fifteen bugs across the asset format, asset pipeline, asset db, procgen bake, narrative, gameplay, lighting, lighting bake and geometry format crates (overflowing size products, an unchecked reservation of 28 MB from 103 bytes, a hang in a sprite clip's event walk, writers that did not write back what they read, and journal and save loads that made the next save unloadable). The networking, online and RHI decoders keep their `cargo fuzz` targets in `engine/fuzz/` on a pinned nightly. Mutation testing is built (VER-37, below); the hidden-variant store is below (VER-38).

**Done (coverage-guided nightly, VER-45).** `cargo run -p xtask -- cargo-fuzz` builds `engine/fuzz` with `cargo fuzz` on the nightly its `rust-toolchain.toml` pins and runs every target in `fuzz_targets/` from its checked-in seeds for `verify.cargo_fuzz_seconds` (120 by default), each input bounded by `verify.fuzz_hang_s`. Each target's corpus is kept between runs outside the repository (`--corpus`, else `EUC_CARGO_FUZZ_CORPUS`, else `~/.cache/eucalyptus/cargo-fuzz/<target>`), with the seeds read but never written. A crash, hang or out-of-memory leaves libFuzzer's reproducer under `engine/target/cargo-fuzz/<target>/`, prints `cargo-fuzz failure: target=… kind=… reproducer=…` with the command that replays it, and exits 1. It is the nightly `gate.cargo_fuzz` (Fuzz, Nightly; waiting for the qa-lead's approval), so `ci --pipeline ci/nightly.ron` runs it in its nightly-gates step and a failure is filed as a finding like every other nightly gate's. A machine without the pinned nightly or `cargo-fuzz` skips it with a message and exits 0, as the starter check does. `--fuzz-dir` points it at another fuzz workspace; a crash planted in a scratch one was reported with its reproducer.

**Built (hidden variants, VER-38, done).** `euc_verify_harness::hidden` is the hidden-variant store's mechanism; no variant is stored and no store exists. Where the store is comes only from the gate host's environment (`EUC_HIDDEN_VARIANTS`: `file:///folder`, or `https://host/prefix` with `EUC_HIDDEN_VARIANTS_TOKEN`; credentials in the address are refused, and the address and token are redacted from every error, `Debug` and printed line), and nothing is opened unless `EUC_HIDDEN_VARIANTS_POLICY` carries a marker for the version of the access policy the code obeys. That policy, `verify/hidden-variants-policy.md`, is in force at version 1, signed by the owner on 2026-12-08; no store is chosen and no gate host signed yet. A `VariantStore` lists families (`fuzz.<target>`, `scenario.<id>`, `prop.<name>`) and fetches a variant by an opaque id, its family and index (`fuzz.mtex_bc7#3`); `LocalFolderStore` reads a folder and `RemoteStore` is the shape of a remote backend whose reads are not built. The fuzzer runs each target's `fuzz.<target>` family after its public inputs; a hidden input is never traced or kept, and its failure names the target, the variant id, the kind and a panic's place in the engine, with the message and sizes withheld. A `Guard` fails any text holding 12 bytes of a fetched variant (raw, hex or decimal) or the store's address or token. The gate runner (`euc_verify::hidden`, which takes `euc_verify_harness` as a normal dependency, a same-layer edge) gives the store's variables only to gates with `hidden_variants: true` (`gate.fuzz`, waiting for the qa-lead), and checks every file a guarded gate leaves in its run folder, each finding and the report: what holds a variant is withheld and the gate fails (fail closed). With no store or no signed policy, each run prints that hidden variants were skipped and never fails. Scenario and property families have no consumer yet, and the remote client is built when the signed policy picks a store.

**Built (mutation workers, VER-37, done).** `xtask mutants` tests the tests of the code a day's changes touched. The changed lines come from `git diff` against the last first-parent commit a day older than HEAD's commit (or `--base`), so a rerun selects the same code. Each changed file under a crate's `src/` is parsed with `syn` (in the lock already; `proc-macro2`'s `span-locations` for lines and columns), and only function bodies outside `#[cfg(test)]` and `#[test]` code are mutated: comparisons negated, `+`/`-`, `*`/`/`, bitwise and shift swaps, `&&`/`||`, `true`/`false`, a `!` deleted, a body replaced by its return type's default, a calling or assigning statement deleted. More than `verify.mutation_max_mutants` are sampled from a printed seed (the day number). The mutants run in a copy of the repository under `target/mutants`, never in the checkout, against each crate's own tests (`cargo test -p <crate> --tests`) with a timeout of `verify.mutation_timeout_factor` times the unmutated run, and stop starting after `verify.mutation_minutes`. A crate whose tests let more than `verify.mutation_survival_max` (0.20) of its tested mutants survive fails the run; `euc_verify::mutation` reads the printed survivors, and a failed `Mutation` gate files one `Test` finding per weak crate (High, every survivor's file, line, operator and change, the rerun command) and a `Test` task on the board, once per finding. The module spec's fixture (a weak and a strong test over the same code, run end to end through `cargo test`) is in `xtask`'s tests: the weak suite lets 6 of 8 mutants survive and the strong one none. `gate.mutation` (Mutation, Nightly) waits for the qa-lead. `cargo-mutants` is not used: it is not on the pinned toolchain's machines, its output schema is not pinned, and the in-repo mutator is deterministic from the repository and a seed.

**Done (the harness kills its mutants, VER-39, done).** Every mutant `xtask mutants` makes in `euc_verify_harness` (518 over the whole crate) is killed by a test or sits on a line marked `// mutants: equivalent <reason>`: the old tests let 42% of the first 231 survive, the new ones none that is not marked. The fuzzer's stream and mutator are pinned to reference splitmix64 and FNV-1a values and a golden digest, failures, reports and the guard's outputs are checked to the character, and every path that reads the environment is run in a child process of the test binary, since the crate forbids the `unsafe` that setting a variable in-process needs. The marker is honoured only with a reason, and every skipped line is printed in the run. Two bugs in the mutation runner were found and fixed: a timed-out mutant's tests were never killed (`kill -KILL -<pgid>` without `--` kills nothing under util-linux), and a run cut off mid-mutant left a build that the next run's baseline reused. `--file` and `--skip` split a long run into resumable pieces. `euc_verify::hidden`'s gate kinds, scrub scope, notices, counts and pack checks are tested to the same standard.

**Built (no platform transcendentals in shared simulation code, VER-41, done).** `cargo run -p xtask -- check-det-math`, the `det math check` step of `xtask ci`, runs a clippy pass of its own over every `shared` and `server` crate (from `[package.metadata.euc]`, less proc-macro crates) with `CLIPPY_CONF_DIR=ci/det-math`, whose `clippy.toml` lists only the `f32`/`f64` methods that call the platform's libm (`sin` to `ln_gamma`, `powf` and `powi` included), so findings are type-aware and every crate's own lint levels are untouched. Each finding must call `euc_math::det` instead, sit under an item `#[allow(clippy::disallowed_methods, reason = ...)]`, or be counted exactly in `ci/det-math/allow.ron`'s `pending` list against a filed WP; a module-wide allow is refused, and a new shared crate is checked from its first commit. Six shared crates that never run on the tick (`euc_asset_db`, `euc_asset_pipeline`, `euc_audio_codec`, `euc_ddc`, `euc_physics_cook`, `euc_vfx_graph`) are named off the tick with their reasons; `pending` is empty: the 11 calls in 7 files of physics, netcode, anti-cheat and transport moved to `det` in PHYS-45, NETC-53, ACHT-16 and TRAN-36. It replaces GAME-48's and POP-12's per-crate source scans. Code behind non-default features and wasm32-only code is not linted yet.

**Built (no new pipeline over WebGPU's storage budget, VER-42, done).** `cargo run -p xtask -- web-storage`, the `web storage` step of `xtask ci`, runs the tests in `ci/web-storage-targets.ron` with the WebGPU profile on and its storage buffers per stage lifted to 32 for the wgpu device (`EUC_RHI_WEB_STORAGE_COUNT`, read only by `DeviceDesc::for_test`), so every pipeline compiles and each one a test device creates is logged, while the device's caps keep a page's 8, so the engine makes a page's choices; with its layout signature and storage buffers per stage. It fails on a pipeline over 8 in a stage that `ci/web-storage-allow.ron` does not list or whose count rose, and prints one that shrank or left; the list is empty: REND-48's recount had 6 `geometry.*` culls, the three 13-buffer fast paths a page never creates left when the count took a page's caps, and GEOM-28 brought the other three within 8; a test keeps it from growing past the recount. The targets file is the cover `--full` derives: it runs all 2,366 tests of the 19 crates whose tests make a renderer, one process each, and picks the 81 that together create all 575 (label, signature) pairs. `--full` fails when the file misses a pair or a render feature, and is required at a rendering done-sweep and before VER-32. Where one command cannot run for the hours it takes, `--full --part <dir>` runs it a crate at a time and `--full --join <dir>` ends it from the parts (VER-79). The step takes about 4 minutes, and up to 4 more where the test programs were deleted to free disk, against a 10-minute budget that warns. First it checks the source: test code of its crates and `euc_package` makes GPU devices only through the test constructors, which alone take the profile; those constructors appear nowhere else outside `euc_rhi`; every crate whose tests make a renderer is one of its crates or exempted (G1); and every `RenderFeature` impl is listed in the targets file (G2). The step builds only the test programs that hold a target or a test the change reaches (VER-78); `--full` builds them all.

**Done (a new pipeline cannot land outside the web-storage cover, VER-51, done).** The `web storage` step also checks what a change adds (`reviews/ver51-design-ruling.md`), with no change to its `pre-merge.ron` command. It diffs `merge-base(--base, HEAD)` (default `origin/main`; it fails when the base does not resolve) against the working tree, untracked `.rs` files included, and names the base on its summary line. Check 1 runs, under the profile and one process a test, every test of the 19 crates whose body the diff touches or whose file it adds, and up to 40 tests (not counting targets) reached only through a changed test helper or a changed named item of test code, a fixture `const`, a type or a `use` (followed to a fixed point; a changed `pub fn` of test-support code reaches other crates' tests; above 40 none run and they are listed); it fails on a (label, signature) pair one of them creates that the targets did not create in the same run, naming the pair, the cheapest test and the entry `--update` adds. Check 2 reads the pipeline labels on the diff's added non-test lines of the 19 crates and `euc_rhi`: the `label` of a `GraphicsPipelineDesc` or `ComputePipelineDesc` literal, `GraphicsPipelineDesc::new`'s first argument, the label argument of each file's own helpers (functions and closures) and of the helpers other files call (`scan::LABEL_HELPERS`; the step fails when it and what the scan finds differ), through the crate's `&str` consts and `.into()`, `.to_string()` and `String::from`. A literal no pair of the run carries fails, and so does a `format!` whose static prefix no label starts with, unless `profile_absent` in the targets file lists it; a label it cannot read is a note. Pipelines labelled `test.*` are a test's own: outside the cover, check 1, both updates and the allow-list, and a scan fails any `"test.` literal in the non-test code of a crate that can make a pipeline. An empty label is logged as `<unlabelled>` and fails the step. `--update` writes the targets file add-only, from the targets and the changed tests run one by one, and fails when that run and the grouped run disagree; `--full --update` keeps the entries in file order, drops from the last back an entry the others cover and one whose test is gone, adds the cheapest test for each missing pair, prints the kept cover's time beside a fresh cover's, needs `--log`, and is idempotent. Both write each entry's comment and a header naming the run, commit and log. `--full` fails on a `profile_absent` label it sees, and prints the labels the scan cannot account for and the scanned literals no test creates. The targets file is tool output except two hand-edited qa-lead lists the tool carries over: `exempt` (test-fixture labels the cover may leave out) and `profile_absent` (labels the WebGPU profile never builds; today the three vis-cull pipelines, built only above 8 storage buffers a stage). For clause 4 of rule (d), the web storage step counts as scoped to its 19 crates plus `euc_rhi`.

**Built (web budgets in Chrome, VER-52, done).** `cargo run -p xtask -- web-budget (<site dir> | --url <https URL>) [--targets 3d|2d]` measures a web build's load, frames, memory and download in desktop Chrome against web-play.md's Targets, which it reads from the `verify.web.*` settings through `euc_knowledge` (the project's override first), and saves `report.json` (schema `euc.web_budget.v1`), `summary.txt`, `console.log` and `shot.png` to `<target>/web-budget/<stamp>/`. It finds Chrome stable (`CHROME`, the install folders, then `PATH`), and Playwright's Chromium only with `--allow-chromium`; it launches headed with no SwiftShader, unsafe-WebGPU, vsync or frame-rate flag, and `--headless` (the software self-check) is the only path that adds them. Each of 3 cold runs gets a fresh profile and each of 3 warm runs reloads it; the link is throttled to `verify.web.link_mbit` and `link_rtt_ms` before navigation, and a local site is served by a budget mode of `xtask web`'s server: hashed release files cacheable and immutable, the page `no-cache`, and a range answer reads only its range. The canvas is pinned to `canvas_height_3d_px` (1920×1080) at a device scale of 1 unless `--native-size`. First frame is the `euc:first-frame` User Timing mark the client sets (runtime-kernel.md); bytes are split at it by kind. After a settle (`--settle`, 10 s) it records rAF intervals and callback time, TaskDuration and ScriptDuration per frame (none when the window drew no frame), the binding limit (the main thread when the callback's p95 or the task time per frame fills most of the interval, so work outside rAF is not blamed on the GPU), the renderer and GPU processes' private footprint from the OS (`/proc` `smaps_rollup`, `ps` or `tasklist`, by Chrome's process list), the JS heap and the wasm linear memory (`Runtime.queryObjects` of `WebAssembly.Memory`, read once at the window's end, after the frame probe, so the garbage collection it forces is never a measured frame). Across runs the summary gives the median, minimum, maximum and spread of the cold and warm first frames and of the runs' p95; a 3D run off the target's canvas size is labelled "not at 1080p", and the frame-time line names the quality and render scale it was measured at. A run is invalid if the page logged an error, never set the mark, was hidden or lost focus, or a 3D page fell back to WebGL2; figures on a software adapter print as `software adapter: not judged` with no target. The report holds a fingerprint (OS, CPU, GPU devices, the display's size and device scale, browser path and version, the arguments xtask launched it with and Chrome's own command line where it gives one, engine commit and dirty state, power source). A missing `/favicon.ico` does not invalidate a run. Two statements the ruling asked for: (a) proposed wording for web-play.md, for a person to take or leave (the target is unchanged): "Tab memory is the renderer process's private footprint for the tab, as Chrome's task manager shows it; the GPU process, which every tab shares, is reported beside it and does not count toward the target." (b) The client exposes no WPART-34 cell-arena high-water mark on a page, so VER-20's bullet on it stays manual. Nothing gates on a figure: it exits non-zero only when a run failed. `xtask web`'s smoke checks that a page holds exactly one `euc:first-frame` mark. SwiftShader evidence: `ci-logs/p4w/ver52-swiftshader-2d.log` and `-3d.log` with their report folders. The hardware run is VER-33's.

**Still to do.** No game has screenshot gates (the engine's own web goldens, VER-36's and VER-49's, are approved). A golden holds for one GPU class, so a CI runner of another class needs its own. The HUD in the bot observation, the RL, goal-driven, exploit-hunter and load bot kinds, the economy, memory and crash detectors, the net soak at 150 clients, a hidden-variant store, its gate hosts and the remote client (VER-38 built the mechanism and the owner signed the policy), the CI step, a command to lift a quarantine, output schemas for the surface contract gate to check and fixtures that let most tool examples run in a fresh session, DocFreshness beyond agent-surface tables (API sketch, cvars, links, Depends on), and goldens for the phase game once one exists.

**Done (a resumed ci stamps its affected base by commit, VER-53, done).** `xtask ci --affected` records `--base` with the commit it resolved to when the run started, and a resume whose base now resolves to another commit is refused naming both.

**Done (a touch page for the phone checks, VER-60, done).** `engine/xtask/fixtures/web_touch` runs as a page and natively: the touch controls over `thumb_layout`, a monospace panel of what they read, a tap marker, a quiet chip tune and `euc: touch ...` log lines, through `TouchUi` and `update_ui` or `TouchCanvas`; without its `ui` feature only the canvas path is linked, which takes 21.6% off the release wasm. `xtask web` gains `--features`, `--no-default-features` and `--serve`'s opt-in `--listen <address>` for a phone on the same network.

**Done (a page that times 3D on a phone, VER-75, review).** `xtask web-phone` builds one folder that a phone opens; a tap runs a small 3D town through five quality phases and shows the frames a second for each. `--smoke` plays it in headless Chromium as a phone. No real phone has been measured yet.

**Built (a hundred players in one place, VER-81, review).** `euc_verify_bots::crowd` (`harness:crowd`) walks two sides into each other, each player a real client on its own link, stabbing and throwing. Twelve of them run before every merge and are held to counts: trees of bodies a tick, and swing hits shown that the server gave. A hundred run every night against the three crowd rows under Performance budgets.

## Purpose and scope

Verification is the quality bar for everything agents produce. "Gates, not trust" (README §4.2)
means nothing merges on an agent's word: a change merges when the gates computed for it pass.
This module defines what a gate is, ships the test conventions every crate follows, runs headless
game sessions, compares outputs against approved goldens, checks determinism, catches performance
regressions against each module's budgets, fuzzes inputs, runs playtest bots that find crashes,
stuck spots and exploits, soaks netcode with simulated players, and turns every failure into a
`Finding` with a one-command repro that an agent can act on.

**In scope**

- Gate model (`Gate`), suite composition (`TestSuite`), gate selection per change, verdicts.
- Test harness conventions and fixtures (`euc_verify_harness`).
- Headless game runs via [engine-mcp](engine-mcp.md) sessions.
- Golden tests for images, audio and state (`GoldenStore`) with an approval workflow.
- Determinism checks with divergence localisation.
- Performance gates against budgets (`PerfBaseline`), statistically robust.
- Fuzzing infrastructure (targets, corpora, continuous fuzzing).
- Playtest bots (`PlaytestBot`): scripted, explorer, RL-trained, goal-driven by an external harness, exploit hunters; detectors.
- Network soak tests with simulated clients.
- Visual-bug detection on captured frames.
- Findings (`Finding`): dedupe, severity, repro bundles, ownership, reports.
- Anti-gaming measures: hidden held-out tests, mutation testing, protected thresholds.
- The `DocFreshness` gate: each module spec checked against the code (API sketch, agent-surface table against the engine MCP catalogue export, cvars, budget rows against perf gates, links, Depends on against `cargo metadata`).

**Out of scope (owned elsewhere)**

- CI runners, scheduling builds and caching: [build-system](../build-ops/build-system.md) (it invokes gates).
- Deciding whether a change needs human approval: [agent-orchestration](agent-orchestration.md).
- Crash capture and metrics primitives: [diagnostics](../core/diagnostics.md).
- Production telemetry and live dashboards: [telemetry-liveops](../build-ops/telemetry-liveops.md).
- Anti-cheat detection in live games: [anti-cheat](../networking/anti-cheat.md) (this module tests it; exploit-hunting bots feed it cases).
- Module-specific test content: each module's "Testing and acceptance criteria" section; this module supplies the machinery.

## What to build

1. **Gate model**: `Gate` with ID, kind, scope (crates/paths), trigger (pre-merge, merge queue, nightly, weekly, release), thresholds, owner, flake policy and timeout; gate definitions as data in `verify/gates/*.ron`.
2. **Suite composition and selection**: `TestSuite` assembles gates for a change from changed paths, reverse dependencies (`cargo metadata`) and impact hints; always-on gates (build, clippy, freshness) included.
3. **Gate runner**: executes gates in parallel on CI or agent hosts, streams progress, enforces timeouts, collects artefacts, produces a signed gate report.
4. **`euc_verify_harness`**: `#[euc_test]` attribute (tags, invariants checked, determinism and timeout options), fixtures (seeded worlds, synthetic scenes, loopback net pairs), assertion helpers with structured output, `proptest` strategies for engine types.
5. **Headless game runner**: scenario files describing game, map, seed, input script or bot, duration and assertions; executed through `HeadlessSession`.
6. **`GoldenStore`**: content-addressed store of approved artefacts keyed by test, platform, GPU class and build config, with approval records; diff tools for images, audio and state.
7. **Image comparison**: perceptual comparison (FLIP) with per-test thresholds and region masks; heatmap artefacts for reviewers.
8. **Audio comparison**: loudness (EBU R128), spectral distance and onset alignment against goldens.
9. **State comparison**: exact world-hash equality or tolerant reflected diff with per-field epsilons.
10. **Determinism checker**: repeated runs with different worker counts and hosts; per-tick hash comparison; first-divergent-tick bisect and component diff.
11. **Perf gates**: benchmark execution on pinned runner classes, `PerfBaseline` storage, statistical comparison, absolute hard-limit checks from module budgets, trend tracking.
12. **Frame-time and hitch analysis**: soak scenarios with frame-time histograms, hitch detection (> 2× budget), memory growth checks.
13. **Fuzzing infrastructure**: target registry, corpus storage and minimisation, continuous fuzzing cluster, crash triage into findings; schema-guided fuzzing of agent-surface tools from `ToolDesc` schemas.
14. **Playtest bot framework** (`euc_verify_bots`): `PlaytestBot` trait, observation API, controllers that emit `InputFrame`s, bot kinds and a shared detector library.
15. **Detectors**: crash, assert, stuck, fall-through-world, out-of-bounds, physics explosion, soft-lock, economy anomaly, hitch, memory spike, visual glitch.
16. **Network soak**: N bot clients against a dedicated server with `NetConditioner` profiles; bandwidth, server tick time, misprediction and hit-registration metrics checked against README §2.4.
17. **Visual-bug detection**: NaN/Inf and black-frame checks, missing-texture pattern detection, LOD pop and flicker metrics over frame sequences, ML glitch classifier (v2).
18. **Findings pipeline**: `Finding` creation, signature-based dedupe, severity, ownership by crate, repro bundle, status tracking, export to orchestration as task requests.
19. **Reports**: machine-readable JSON for agents, Markdown summaries, editor reports panel data.
20. **Flake management**: rerun-on-fail detection, quarantine with mandatory follow-up task, flake-rate metrics per test.
21. **Anti-gaming**: hidden held-out test variants, mutation testing (`cargo-mutants`) for agent-written tests, protected gate configs and goldens.
22. **Agent surface**: run gates, fetch findings, repro, compare goldens, request baselines.

## How it works

### Gate flow for one change

```mermaid
flowchart LR
    CH[Change: diff + base commit] --> SEL[Suite selection<br/>changed crates + reverse deps<br/>+ impact hints + always-on]
    SEL --> PAR[Gate runner<br/>parallel on CI / agent hosts]
    PAR --> U[Unit / property / loom / Miri]
    PAR --> G[Golden: image, audio, state]
    PAR --> DT[Determinism]
    PAR --> PF[Perf vs baseline + hard limits]
    PAR --> SC[Scenario runs + bots<br/>HeadlessSession]
    PAR --> HO[Hidden held-out variants]
    U & G & DT & PF & SC & HO --> AGG[Aggregate verdict<br/>signed gate report]
    AGG -->|fail| FND[Findings<br/>dedupe, repro bundle] --> ORC[agent-orchestration]
    AGG -->|pass| ORC
```

### Gate tiers

| Trigger | Typical gates | Wall-time budget |
|---|---|---|
| Self-check (inside agent workspace) | fmt, clippy, build affected crates, impacted unit tests | ≤ 90 s |
| Pre-merge | Full unit/property for affected crates, goldens for affected features, determinism smoke (1k ticks), perf for affected benches, freshness, hidden variants, surface contract tests | ≤ 15 min p90 |
| Merge queue | Pre-merge set on the rebased batch + cross-crate integration scenarios | ≤ 20 min p90 |
| Nightly | Whole-workspace tests, 1-hour soaks per game, fuzzing, bot sweeps, net soak at phase scale, mutation testing on agent-written tests | ≤ 8 h |
| Weekly / release | Flagship-scale soaks, cross-platform determinism, full golden matrix (platform × GPU class), certification checklists | ≤ 48 h |

Suite selection uses changed crates plus reverse dependents from `cargo metadata`, refined by
impact hints (tests reaching changed items) from [engine-mcp](engine-mcp.md) symbol search, passed in by
the orchestrator. Selection is conservative: if no hints are given, the full reverse-dependency
set runs. A gate cannot be removed from a suite by the change being tested.

### Headless scenarios

A scenario is a small data file run through an engine-mcp `HeadlessSession`:

```ron
Scenario(
    id: "p3.arena.spawn_and_fire",
    game: "night_shift",
    map: "maps/arena",
    session: (mode: Networked(clients: 4), deterministic: true, seed: 7, net_profile: Some("lan")),
    drivers: [ Bot(kind: "scripted", script: "bots/spawn_fire_reload.ron", players: [0, 1]),
               Bot(kind: "explorer", players: [2, 3]) ],
    duration_ticks: 3600,
    assertions: [
        NoFindings(kinds: [Crash, Assert, PhysicsExplosion]),
        MetricBelow(key: "server.tick_ms.p99", value: 6.0),
        EventCount(event: "HitVerdict", min: 20),
        StateHashEquals(at_tick: 3600, golden: "goldens/p3/spawn_and_fire.hash"),
    ],
)
```

The runner creates the session, attaches drivers, steps ticks in chunks (default 60), evaluates
detectors every tick and assertions at their ticks, and closes the session. Every scenario run
keeps the session call log, so a failing run is reproducible as `xtask repro <finding-id>`.

### Goldens

`GoldenStore` keys artefacts by `(test_id, variant, platform, gpu_class, build_config)` and stores
the content hash plus an approval record. Comparison rules:

| Artefact | Comparator | Default pass threshold |
|---|---|---|
| Image | NVIDIA FLIP (perceptual), optional region masks | mean FLIP ≤ 0.01 and 99th-percentile ≤ 0.10 |
| Image sequence | Per-frame FLIP + temporal flicker metric (frame-to-frame luminance variance vs golden) | as image; flicker ratio ≤ 1.2 |
| Audio | Integrated loudness (EBU R128) delta, log-spectral distance, onset alignment | ΔLUFS ≤ 0.5, LSD ≤ 1.5 dB, onsets within 5 ms |
| World state (deterministic) | `WorldSnapshot` hash | Exact |
| World state (tolerant) | Reflected diff with per-field epsilon from `FieldAttr` units | positions ≤ 1 mm, rotations ≤ 0.1°, other floats rel. 1e-5 |
| Text/JSON (schedules, schemas) | Structural diff | Exact |

One stated exception to keying by `gpu_class` (VER-43): the browser smoke's fixture golden
(`goldens/web/web_2d.png`) was taken on SwiftShader, and a named hardware adapter's shot at the
golden's size is compared with it across GPU classes, within limits of its own,
`verify.golden.hardware_image_mean_max` and `verify.golden.hardware_image_p99_max` (`euc-verify
flip --hardware`). The fixture is flat axis-aligned quads, and its page's frame checks (within 8
per channel) stay the sharp guard. The two values are provisional until a person sets them from
the Windows and macOS hardware runs. This is the only cross-class compare; the Risks entry on
GPU-dependent goldens holds for every other golden.

A gate can compare screenshots. Its command writes PNGs into `{shots}` (the runner's
`<run>/<gate>.shots/`), and its `shots` block names the golden test and build configuration:

```ron
(
    id: "gate.golden.rooftop_run.tier1",
    kind: Golden,
    scope: (crates: ["rooftop_run"]),
    triggers: [Nightly, Release],
    owner: "qa-lead",
    timeout_s: 2400,
    run: Cargo(["run", "-q", "-p", "rooftop_run", "--", "--shots", "{shots}", "--round", "1",
                "--size", "640x360", "--silent"]),
    shots: Some((test: "rooftop_run.tier1", config: "debug-640x360",
                 only: ["00-", "01-", "r1-"], expect: ["r1-a-cage", "r1-l-result"])),
)
```

Once the command passes, each screenshot is compared with the golden keyed by the test, its file
name, the machine's platform and GPU class (`EUC_VERIFY_GPU_CLASS`, else the adapter a game would
pick; lavapipe without a GPU), and the configuration. A shot that differs files a
`GoldenMismatch` with the golden and heatmap as evidence; shots with no golden file one finding
that names them; an expected shot that was not taken is a missed objective. On Linux with no
display the runner starts one with `xvfb-run`. `euc-verify golden propose-shots` proposes a run's
new or changed shots on a task, and `euc-verify flip` checks that a runner class renders the same
twice before goldens are pinned to it.

Golden updates are **never** part of the same change as the code that alters output unless the
change is human-approved: an agent proposes new goldens on a task, the reviewer sees side-by-side
images and heatmaps in the studio's task review, and a person (or, for gameplay content goldens,
the content owner group) marks the task done. The task board is the one approval record. Goldens are protected paths in the orchestration gate map.

### Determinism checks

1. Run the scenario in deterministic mode twice with worker counts 1 and N (and, nightly, on two hosts of the same platform).
2. Record a world hash every tick (`ecs.snapshot` hash of simulation components, excluding cosmetic-only components flagged in reflection).
3. On mismatch, find the first divergent tick by comparing hash streams, restore the snapshot at the previous tick in both builds, step one tick, and diff with `ecs.diff` to name the entities and components that diverged.
4. Emit a `Finding` of kind `Nondeterminism` with the divergent components, the systems that wrote them that tick (from the schedule graph and change ticks) and both snapshots.

Cross-platform determinism is only checked where a module claims it (deterministic float mode in
[math](../core/math.md)); otherwise the guarantee is same-build, same-platform (glossary).

### Perf gates

Each module's "Performance budgets" table becomes `PerfBaseline` entries with a benchmark ID,
runner class, hard limit and target. A perf gate:

1. Runs on a pinned runner class (fixed CPU model, frequency scaling and turbo disabled, isolated cores, fixed GPU clocks where supported).
2. Collects ≥ 15 samples per benchmark (or uses `criterion`/`divan` statistics).
3. **Hard limit**: fails if the median exceeds the module's hard limit, regardless of history.
4. **Regression**: compares against the baseline distribution with a Mann-Whitney U test; fails if p < 0.01 and the median regressed by more than the gate's tolerance (default 5%, matching the ECS reference).
5. Updates trend data; three consecutive sub-threshold regressions (death by a thousand cuts) open a `Perf` finding.

Baselines are updated only from `main` by the perf role with human approval for any relaxation.
Improvements tighten baselines automatically after 5 consecutive nightly confirmations.

### Playtest bots

A `PlaytestBot` observes the game and emits `InputFrame`s like a player. Observations come from a
bot observation API (a read-only, per-player view: pose, velocity, nav position, visible
entities, objectives, HUD state), built from engine-mcp tools in-process so they cost
microseconds. Bots never get privileged state unless the bot kind is explicitly an oracle used
for checking (for example, an exploit hunter that knows map bounds).

| Bot kind | How it plays | Finds |
|---|---|---|
| Scripted | Replays `InputRecorder` recordings or waypoint scripts | Regressions in known flows |
| Explorer | Go-Explore-style: archive of visited cells (position grid × state features), returns to frontier states via snapshot restore, then random/novelty-seeking actions | Stuck spots, falls through world, unreachable areas, crashes in rare states |
| RL agent | Policies trained offline (navigation, driving, combat) and run as ONNX models through `euc_inference` | Movement and combat bugs needing competent play |
| Goal-driven (external harness + controllers) | An agent harness reads objectives and HUD over MCP (D13: the engine runs no model) and chooses high-level actions ("go to marker", "talk to NPC", "equip rifle"); scripted controllers execute them | Soft-locks, mission logic bugs, UX dead ends |
| Exploit hunter | Targeted searches: wall clipping with physics sweeps, speed exploits, economy duplication by fuzzing interaction order, out-of-bounds | Exploits; feeds [anti-cheat](../networking/anti-cheat.md) validation cases |
| Load bot | Cheap scripted clients for net soaks | Scale and bandwidth issues |

Detectors run every tick on bot sessions:

| Detector | Rule (defaults) |
|---|---|
| Stuck | Input active and position variance < 0.25 m² for 30 s, not in an intended idle state |
| Fall through world | Pawn below terrain height − 2 m or below world kill-Z without a fall state |
| Out of bounds | Pawn outside navigable/authored bounds for > 2 s |
| Physics explosion | Non-vehicle body speed > 100 m/s, or kinetic energy jump > 50× in one tick |
| Soft-lock | Active objective has no reachable completion (nav query) for 120 s |
| Economy anomaly | Currency/item count delta per minute > 10× scenario baseline |
| Hitch (from P4) | Frame or tick > 2× budget |
| Memory (from P4) | Growth > 1% per 10 min after warm-up |
| Crash / assert / error log | Any |

Explorer coverage (cells visited / navigable cells) is tracked per map; maps below 95% coverage
after a nightly sweep get more explorer budget the next night.

### Network soak

`Networked` sessions or dedicated server containers with N load bots (16 for P3, 150 for P6) and
`NetConditioner` profiles (`lan`, `good_wifi`: 30 ms ± 5 jitter 0.1% loss, `mobile_hotspot`: 120 ms ±
40, 2% loss, bursts). Measured against README §2.4 and the netcode module budgets: server tick
p99, downstream/upstream bytes per client, hit-verdict latency (RTT + 1 tick for 99% of shots),
misprediction correction magnitude (< 5 cm for ≥ 99%), reconnects. Results become a soak report
plus findings for every budget miss.

Resolution (delegated review, 2026-11-13): the hit-verdict figure above leaves out the server's input buffer and cannot be met as written. The soak reports it without judging it and judges an interim regression fence instead; NETC-25 amends the criterion to RTT + the input-buffer target + 1 tick and turns the row on. Per-client bytes are judged on UDP payload, as the transport spec defines the budget, with the figure including IP and UDP headers reported beside it. Ruling: `reviews/mcp10-ver05-plan-review.md`, section 8.

Resolution (delegated review, 2026-11-13): `Networked` runs one server and N clients on `LoopbackNet` in one process (the MCP host's, or one child under `mode: "process"`), each client behind its own `NetConditioner`, on one simulated clock, so a networked session is deterministic and replays from its call log. Real processes over UDP are a second form of the same session (MCP-23), for the gate's real-network run; they are not deterministic and are judged on budgets, not state hashes.

Resolution (delegated review, 2026-11-15): the real-UDP net soak (MCP-23, `gate.net_soak_udp`) runs a server and N bot clients as `eucalyptus-session` children on `127.0.0.1` with OS-chosen ports and a per-session key passed on stdin, free-running on the wall clock. It is not deterministic: the seed fixes the bots' inputs and the links' random streams only. It is judged on VER-05's budgets, convergence and the server's kernel drops (0 with no flooder), never on state hashes; tick time and late frames are reported, and an overloaded host makes the run inconclusive (exit 2), never green. It proves real sockets on one host's loopback, not a real network.

Implementation note (NETC-32): the hit-verdict row is timed from the shooter's hit confirm (`HitConfirmed`, on the owner slot's timing report) instead of the tick the client hears a verdict. `net_soak` judges it per shot (criterion `hit_confirms`); `net_soak_udp` reports the fire-to-confirm ticks and fails a judged shot with no confirm. NETC-50 (done) removed the heard-tick proxy from both: `net_soak` counts the shots the server judged, from its own verdict events, and `net_soak_udp` pairs each shot with the server's verdict and its confirm (a judged shot with no confirm by the end, fired at least the give-up before it, fails `hit_verdicts`).

### Web budgets

`xtask web-budget` (VER-52) measures a web build in desktop Chrome against
[web-play.md](../../web-play.md)'s Targets: the time from navigation to the page's
`euc:first-frame` User Timing mark (set by `euc_client` at the first whole frame, in every
build), frame times and the main thread's time per frame, tab memory, and compressed download,
over cold and warm loads on an emulated link. It reports and never gates. The targets and the link
are the `verify.web.*` settings in `verification.settings.ron` (section "Web budgets"), which a
game's project may set in its `config/verification.ron`; they are web-play.md's figures, and the
two change together, by a person. They are not perf-gate budget rows: the figures come from one
person's machine and gate nothing (`reviews/ver33-tooling-scope-ruling.md` Q4).

### Visual-bug detection

Frames captured during bot runs (one per second plus on events) are checked by cheap rules first:
NaN/Inf pixels, fully black or white frames, the engine's missing-texture checker pattern (exact
pattern match), magenta error material, sudden luminance drops > 80% between consecutive frames
(flicker), and HLOD/LOD pop measured as per-tile FLIP spikes during camera motion. v2 adds a
classifier trained on labelled glitch captures (z-fighting, stretched skinning, shadow acne,
missing geometry). Visual findings carry the frame, the previous frame and the camera pose so an
agent can restore the snapshot and capture the same view.

### Findings

A `Finding` is designed for an agent to fix without asking questions:

- **What**: kind, severity, message, failing assertion or detector, metric values vs thresholds.
- **Where**: suspected crates (stack trace frames → crate; or components written that tick → owning crate), source locations, world position and cell.
- **Repro**: build ID, scenario ID, seed, session config, call log URI, nearest snapshot URI, the exact command (`xtask repro F-…`), expected run time.
- **Evidence**: logs (trimmed to the last 200 relevant lines), frames, traces, minidump link.
- **Signature**: hash of (kind, top stack frames or detector + location bucket + scenario) for dedupe; duplicates increment a counter and add evidence instead of creating new findings.

Severity: `Blocker` (crash, nondeterminism in deterministic mode, hard-limit perf miss, security),
`High` (gameplay-breaking: soft-lock, fall-through, exploit), `Medium` (regression vs target,
visual glitch), `Low` (cosmetic, flake). Blockers and Highs become task requests automatically.

### Anti-gaming

Agents optimise for whatever passes. Countermeasures:

- **Hidden variants**: each scenario and property test family has held-out seeds, maps and parameters stored outside the repository; agents see that a hidden variant failed and its finding, but never the variant source.
- **Mutation testing**: nightly `cargo-mutants` on crates with agent-written tests; a test suite that lets > 20% of mutants survive in changed code opens a `Test` task.
- **Protected configuration**: gate definitions, thresholds, goldens, baselines and hidden variants are protected areas; changing them requires human approval.
- **Assertion diffing**: the reviewer flow highlights removed or weakened assertions in changed tests.

## Public API sketch

```rust
// ===== euc_verify =====

#[derive(Clone, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct GateId(pub String);         // "gate.perf.euc_ecs", "gate.golden.p2.lighting"

#[derive(Clone, Debug, Reflect)]
pub struct Gate {
    pub id: GateId,
    pub kind: GateKind,
    pub scope: PathSet,                // crates/paths that make this gate relevant
    pub triggers: Vec<Trigger>,        // SelfCheck | PreMerge | MergeQueue | Nightly | Weekly | Release
    pub thresholds: Thresholds,        // kind-specific, reflected
    pub owner: OwnerGroup,
    pub timeout: Duration,
    pub flake_policy: FlakePolicy,     // retries, quarantine rule
    pub hidden_variants: bool,
    pub shots: Option<ShotGoldens>,    // screenshots the command writes, compared with goldens
}

#[derive(Clone, Debug, PartialEq, Eq, Reflect)]
pub enum GateKind {
    Build, Lint, Unit, Property, Concurrency, Miri, Golden, Determinism, Perf,
    Scenario, Bot, NetSoak, Soak, Fuzz, Visual, SurfaceContract, DocFreshness, Mutation,
}

/// The set of gates that must pass for a change at a trigger.
#[derive(Clone, Debug, Reflect)]
pub struct TestSuite {
    pub change: Option<ChangeRef>,
    pub trigger: Trigger,
    pub gates: Vec<GateId>,
    pub reason: Vec<(GateId, SelectionReason)>,   // why each gate is included
}

impl TestSuite {
    /// Gates for changed paths: scope match + reverse deps + always-on + hints.
    pub fn impacted(changed: &[ChangedPath], hints: &ImpactHints, trigger: Trigger, registry: &GateRegistry) -> TestSuite;
    pub fn all(trigger: Trigger, registry: &GateRegistry) -> TestSuite;
}

pub struct GateRunner { /* executors, artefact store, sessions client */ }

impl GateRunner {
    pub async fn run(&self, suite: &TestSuite, build: &BuildRef) -> Result<GateReport, VerifyError>;
    pub fn progress(&self, run: RunRef) -> impl Stream<Item = GateProgress>;
}

#[derive(Clone, Debug, Reflect)]
pub struct GateReport {
    pub suite: TestSuite,
    pub build: BuildRef,
    pub results: Vec<GateResult>,      // per gate: Pass | Fail(findings) | Flaky | Skipped(reason) | TimedOut
    pub verdict: Verdict,              // Pass | Fail
    pub hash: ContentHash,
    pub signature: Signature,          // signed by the runner key; orchestration verifies
}

// ---------- Goldens ----------
#[derive(Clone, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct GoldenKey {
    pub test: String,
    pub variant: String,
    pub platform: PlatformTarget,
    pub gpu_class: Option<String>,
    pub build_config: String,
}

pub trait GoldenStore: Send + Sync {
    fn get(&self, key: &GoldenKey) -> Result<Option<GoldenEntry>, VerifyError>;
    fn propose(&self, key: &GoldenKey, artefact: ArtefactRef, by: CallerId) -> Result<ProposalId, VerifyError>;
    fn approve(&self, proposal: ProposalId, by: HumanId) -> Result<(), VerifyError>;
    fn compare(&self, key: &GoldenKey, actual: ArtefactRef, cmp: &Comparator) -> Result<Comparison, VerifyError>;
}

#[derive(Clone, Debug, Reflect)]
pub enum Comparator {
    ImageFlip { mean_max: f32, p99_max: f32, masks: Vec<Rect> },
    ImageSequence { mean_max: f32, flicker_ratio_max: f32 },
    Audio { lufs_delta_max: f32, lsd_db_max: f32, onset_ms_max: f32 },
    StateHash,
    StateTolerant { default_rel: f64, overrides: Vec<(String, f64)> },
    Structural,
}

// ---------- Perf ----------
#[derive(Clone, Debug, Reflect)]
pub struct PerfBaseline {
    pub bench: String,                 // "euc_ecs::bench_par_iter_simple"
    pub runner_class: String,
    pub unit: PerfUnit,                // Nanoseconds | Milliseconds | Bytes | BytesPerSecond | Count
    pub target: f64,
    pub hard_limit: f64,
    pub samples: Vec<f64>,             // baseline distribution from main
    pub tolerance_pct: f32,            // default 5.0
    pub source_doc: DocAnchor,         // module doc budget row this enforces
    pub updated_from: CommitId,
}

pub fn compare_perf(baseline: &PerfBaseline, samples: &[f64]) -> PerfVerdict; // HardLimitExceeded | Regressed{p, pct} | Ok | Improved

// ---------- Findings ----------
#[derive(Clone, Debug, Reflect)]
pub struct Finding {
    pub id: FindingId,
    pub kind: FindingKind,             // Crash | Assert | TestFailure | GoldenMismatch | Nondeterminism | PerfRegression
                                       // | HardLimit | Stuck | FallThrough | OutOfBounds | PhysicsExplosion | SoftLock
                                       // | Exploit | Economy | Hitch | MemoryGrowth | Visual | NetBudget | FuzzCrash | Flake | Test
    pub severity: Severity,            // Blocker | High | Medium | Low
    pub message: String,
    pub gate: Option<GateId>,
    pub suspected_crates: Vec<String>,
    pub locations: Vec<Location>,
    pub world_pos: Option<WorldPos>,
    pub repro: Option<ReproBundle>,
    pub evidence: Vec<ArtefactRef>,
    pub signature: ContentHash,
    pub occurrences: u32,
    pub first_seen: BuildRef,
    pub status: FindingStatus,         // Open | Triaged(TaskId) | Fixed(CommitId) | WontFix(reason) | Quarantined
}

#[derive(Clone, Debug, Reflect)]
pub struct ReproBundle {
    pub build: BuildRef,
    pub scenario: Option<String>,
    pub session_config: ResourceUri,   // engine-mcp SessionConfig
    pub call_log: ResourceUri,
    pub snapshot: Option<ResourceUri>,
    pub at_tick: Option<u64>,
    pub command: String,               // "xtask repro F-2026-0042"
    pub expected_runtime: Duration,
}

// ===== euc_verify_bots =====

/// A bot plays through the same input path as a human player.
pub trait PlaytestBot: Send {
    fn kind(&self) -> &'static str;
    fn reset(&mut self, seed: u64, setup: &BotSetup);
    /// Called once per tick before simulation. Must not block; budget 50 µs per bot (scripted/explorer).
    fn act(&mut self, obs: &BotObservation, tick: u64) -> InputFrame;
    /// Optional snapshot restore hook used by explorers (Go-Explore return-to-state).
    fn wants_restore(&mut self) -> Option<ResourceUri> { None }
}

pub trait Detector: Send {
    fn name(&self) -> &'static str;
    fn observe(&mut self, obs: &DetectorObservation, tick: u64) -> Option<FindingDraft>;
}

#[derive(Clone, Debug, Reflect)]
pub struct BotObservation {
    pub player: u8,
    pub pose: WorldPos,
    pub velocity: Vec3,
    pub on_ground: bool,
    pub nav_cell: Option<CellId>,
    pub visible: Vec<VisibleEntity>,   // capped list, nearest first
    pub objectives: Vec<ObjectiveView>,
    pub hud: HudView,
}

// ===== euc_verify_harness (dev-dependency for every crate) =====

/// `#[euc_test]` adds tags, invariant links, determinism and timeout options to a test.
/// ```ignore
/// #[euc_test(tags = ["storage"], invariant = "ECS-INV-3", deterministic, timeout_ms = 2000)]
/// fn entity_generation_never_reused() { ... }
/// ```
pub use euc_verify_harness_macros::euc_test;

pub mod fixtures {
    pub fn seeded_world(seed: u64, desc: SyntheticWorldDesc) -> World;
    pub fn loopback_pair(profile: &str) -> (ServerWorld, ClientWorld);
    pub fn headless(config: SessionConfig) -> HeadlessSession;   // via euc_engine_mcp_client in tests
}

#[derive(thiserror::Error, Debug)]
pub enum VerifyError {
    #[error("gate {0:?} not found")]
    UnknownGate(GateId),
    #[error("session error: {0}")]
    Session(String),
    #[error("golden store error: {0}")]
    Golden(String),
    #[error("runner class {0} unavailable")]
    RunnerUnavailable(String),
}
```

## Data formats and schemas

- **Gate definitions**: `verify/gates/<area>.ron`, one `Gate` per entry; protected paths.
- **Scenarios**: `verify/scenarios/<game>/<id>.ron` (format shown in "Headless scenarios");
  hidden variants in a separate access-controlled store keyed by scenario ID.
- **Bot scripts**: `verify/bots/*.ron` waypoint/action scripts; recordings are `InputRecorder`
  files from [input](../gameplay/input.md); RL policies as ONNX with a metadata sidecar
  (`{observation_schema_hash, action_space, trained_on_build}`).
- **GoldenStore**: object storage keyed by `ContentHash`, index table `GoldenKey → {hash,
  approved_by, approved_at, proposal_history}`; image goldens PNG (16-bit for HDR as EXR), audio
  as 48 kHz float WAV, state as `WorldSnapshot` binary.
- **PerfBaseline**: `verify/baselines/<runner_class>/<crate>.json`; generated from module budget
  tables (`xtask budgets-sync` reads each doc's "Performance budgets" table and checks every row
  has a baseline entry).
- **GateReport**: JSON (`Reflect`) plus a detached Ed25519 signature; Markdown summary rendered
  for humans; JUnit XML export for forge UIs.
- **Finding**: JSON (`Reflect`), stored in the findings DB with signature index; exported to
  orchestration as a task request.
- **Settings owned**: `verify.perf_samples` (15), `verify.perf_tolerance_pct` (5),
  `verify.perf_p_value` (0.01), `verify.flake_retries` (2), `verify.quarantine_after` (3 flakes
  in 7 days), `verify.mutation_survival_max` (0.20), `verify.explorer_coverage_target` (0.95),
  `verify.bot_act_budget_us` (50), detector thresholds (`verify.detect.stuck_s` = 30, …).

## Integration points

| Module | Verification consumes | Verification provides |
|---|---|---|
| [engine-mcp](engine-mcp.md) | `HeadlessSession`, `SessionConfig`, call logs, `ToolDesc` schemas for surface-contract and schema-guided fuzz | Gate runs inside sessions; session ids on `ReproBundle` |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor`, `CrashReport`, `tracing` spans | Hitch and memory findings; perf samples |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | Bot clients, `HitVerdict`, misprediction metrics | `PlaytestBot` drivers and the hit-registration scenario set |
| [input](../gameplay/input.md) | `InputFrame`, `InputRecorder` | Scripted bot playback; recordings as bot scripts |
| [transport](../networking/transport.md) | `NetConditioner` profiles | Soak profiles (`lan`, `good_wifi`, `mobile_hotspot`) as data, not a second conditioner |
| [replication](../networking/replication.md) | Interest and bandwidth counters | Desync and bandwidth findings from soaks |
| [ecs](../core/ecs.md) | Deterministic mode, `WorldSnapshot` hashes | Nothing ECS links; golden and determinism gates |
| [engine-mcp](engine-mcp.md) (`euc_knowledge`) | Spec sections, symbol search for `Impact` hints, `catalogue.json`, invariant ids | `gate.doc_freshness` results; `#[euc_test(invariant = "...")]` links tests to invariants |
| [agent-orchestration](agent-orchestration.md) | Changed paths, trigger, the task each golden proposal links to (approved when a person marks it done) | `TestSuite::impacted`, `GateReport`, `Finding`s with repro |
| [build-system](../build-ops/build-system.md) | Pipeline step that execs this binary (`--trigger`, `--changed-file`) | Exit code plus `GateReport` path. No reverse crate dependency |
| collaboration (studio) | Changed paths of a changelist | Quick pre-submit `TestSuite` and `Finding`s for its validation state |
| editor-shell (studio) | Panel host | Report and golden-diff data for the reports panel |
| [packaging-deployment](../build-ops/packaging-deployment.md) | — | Gate ids and `report.json`, which its release checklist report reads as data (PKG-07). No crate dependency; `tests/cert_report.rs` holds the formats together |
| [anti-cheat](../networking/anti-cheat.md) | — | Exploit-hunter cases as `Finding`s of kind `Exploit` |
| [asset-pipeline](../assets/asset-pipeline.md), [physics](../simulation/physics.md), [navigation](../game-ai/navigation.md) | Module benches and scenes | Harness, budgets sync, determinism and golden machinery |

`TestSuite::impacted` in the API sketch is the function orchestration asked for. The harness attribute `#[euc_test(invariant = "...")]` lets `DocFreshness` link invariants to tests.

**Interface requests**

- [engine-mcp](engine-mcp.md): `HeadlessSession` must expose the call log URI, per-tick snapshot capture, and a read-only bot observation built in-process (pose, velocity, nav cell, visible entities, objectives, HUD). Privileged fields stay off unless the bot kind is an oracle.
- [build-system](../build-ops/build-system.md): keep the verify step as an exec of the `euc_verify` binary (planned) with `--trigger <name> --changed-file <path>` (their request). This crate owns the flag parsing.
- [diagnostics](../core/diagnostics.md): histogram metrics for frame and tick time, and a crash report URI that remains valid for the repro retention window (90 days).
- [input](../gameplay/input.md): `InputRecorder` files must be loadable headlessly and must carry the sub-tick timestamps `InputFrame` already defines.
- [engine-mcp](engine-mcp.md): `Impact` from symbol search as a path list plus suggested test names, optional. Absence means the full reverse-dependency set, as suite selection already says.

## Performance budgets

These are the cost of verification itself. Game and network budgets (README §2.3, §2.4, and each module table) are not copied here; `xtask budgets-sync` turns those rows into `PerfBaseline`s and the perf gate enforces them. The three crowd rows are the exception: they time the whole stack, which no one module owns. A module hard limit that is missing from the baseline file fails `budgets-sync`.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Self-check wall time (fmt, clippy, affected build, impacted unit tests) | ≤ 60 s | 90 s (gate-tier table) | agent workspace trace, p90 |
| Pre-merge suite, warm runners | ≤ 12 min | 15 min p90 | CI |
| Merge-queue suite | ≤ 16 min | 20 min p90 | CI |
| Gate runner overhead excluding the test process | ≤ 2 s per gate | 5 s | `bench_runner_overhead` |
| Image FLIP, 1080p frame | ≤ 150 ms | 400 ms | `bench_flip` |
| Determinism smoke, 1k ticks, worker counts 1 and N | ≤ 30 s | 60 s | pre-merge scenario |
| `PlaytestBot::act` for scripted and explorer bots | ≤ 50 µs | 50 µs (equal) | `bench_bot_act`; the API comment is the limit |
| Finding dedupe against 100k signatures | ≤ 20 ms | 50 ms | `bench_dedupe` |
| A server's frame with 100 players in one place (`harness:crowd`) | ≤ 12 ms | 16.6 ms, a 60 Hz tick | `bench_crowd_100_server` |
| A client's frame among 100 players in one place, without drawing | ≤ 3 ms | 5 ms | `bench_crowd_100_client` |
| Downstream to each of 100 players in one place, over the 3 s measured | ≤ 72 KB/s | 96 KB/s | `bench_crowd_100_down` |
| Nightly wall time | ≤ 6 h | 8 h | scheduler |
| Explorer coverage after a nightly sweep | ≥ 95% of navigable cells | a map under 95% gets extra budget the next night, and under 80% opens a finding | coverage report |

P3 soaks use 16 clients. P6 soaks use 150 clients at 60 Hz. 150 clients at 128 Hz is a P7 scenario only (README §2.4) and is not a P6 exit gate.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `proptest` | latest stable (verify at implementation time) | 0 | Property tests inside the harness | Shrinking output is text; we wrap failures as `Finding`s | Keep |
| `cargo-nextest` | latest stable | 0 | Runs `#[euc_test]` binaries | No golden or perf model | Keep as the process runner under `GateKind::Unit` |
| `cargo-fuzz` / libFuzzer | latest stable | 0 | Fuzz targets, corpus minimisation | Needs a long-lived cluster for the nightly CPU budget | Keep. Corpus store is ours |
| `cargo-mutants` | latest stable | 0 | Mutation testing of agent-written tests | Slow; nightly only, and only on changed crates | Keep. Survival above `verify.mutation_survival_max` (0.20) opens a task |
| NVIDIA ƒLIP | current release (verify licence at implementation time) | 1 | Perceptual image comparison | Reference code is a library we shell or wrap; GPU class must be recorded on the golden key | Wrap. If the chosen distribution is not MIT, Apache-2.0 or BSD, stop and ask a human before linking. The comparison thresholds in "Goldens" stay either way |
| `ebur128` | latest stable | 0 | Audio golden loudness | Spectral distance and onset alignment are ours on top | Keep |
| `criterion` or `divan` | latest stable | 0 | Perf samples feeding `compare_perf` | Statistics are inputs to our Mann-Whitney check, not the gate | Keep |
| ONNX Runtime (`ort`), through `euc_inference` | 2.x | 1 | RL bot policies | `euc_inference` (behavior) is the one wrapper; this module does not link `ort` itself | Run policies in-process through `euc_inference` if it stays on safe APIs; otherwise a bot subprocess |
| `insta` or similar snapshot crates | — | — | — | Overlap our `GoldenStore` and hide approvals | Rejected. Goldens, approvals and protected paths are `GoldenStore` |

`loom` and Miri stay the tools named in the README unsafe policy; this module schedules them for allow-listed crates, it does not reimplement them.


## Everything needed to be fully operational

- **Runner classes**: pinned CPU (and GPU where image goldens exist), frequency scaling off, labelled in `PerfBaseline.runner_class`. One class at P1; a GPU class from P2 when image goldens start.
- **`verify/gates/*.ron`**, scenario files, and the hidden-variant store (separate access control, not in the game repo).
- **`GoldenStore` bucket** and an approval UI in the editor (side-by-side, FLIP heatmap).
- **`xtask budgets-sync`** reading every module's "Performance budgets" table. A row without a baseline fails the sync on `main`.
- **Bot observation** inside headless sessions (interface request to engine-mcp).
- **Conditioner profiles** published by transport, referenced by name from scenarios.
- **CI step** from the build system that execs the `euc_verify` binary (planned). P1 may skip it only on developer machines, never on the release pipeline.
- **Finding database** and a 90-day artefact retention for repro bundles.
- **Mutation and fuzz workers** for nightly, even if P1's worker count is one.
- **Docs**: `AGENT.md` stating that agents do not edit thresholds, goldens or hidden variants.

### Definition of done

v1 (P1): harness attribute, unit and property runs, perf hard limits, golden frames for the P1 game, replay scenarios, `Finding` with a repro command, `TestSuite::impacted`.

P2: image goldens and FLIP heatmaps for the P2 game. P3: playtest bots, 16-client soaks, hit-registration scenarios. v2 (P4, roadmap): streaming soaks (scripted drive at 300 km/h, hitch and memory gates). P6: 150-client soak at 60 Hz and the 128 Hz small-mode budgets. v3 (P7): flagship soaks, cross-platform determinism where modules claim it, 150 players at 128 Hz in the densest pockets.

- [ ] A failing unit test becomes a `Finding` whose `xtask repro` command reruns it.
- [ ] An agent cannot approve its own golden (API rejects non-human `CallerId`s).
- [ ] Pre-merge p90 is inside 15 min on the warm runner.
- [ ] `budgets-sync` covers every budget row of modules that have landed.
- [ ] Hidden-variant failure names the scenario id and not the variant source.

## Testing and acceptance criteria

Verification is tested with the same harness, pointed at fixture games rather than the engine's own systems.

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Suite selection: changed crate pulls reverse deps; a gate the diff tries to delete is still selected | Exact against fixtures |
| Unit | Perf verdict: hard limit, Mann-Whitney regression at p < 0.01 and > 5%, improvement, noise | Matches hand-computed cases |
| Unit | Finding signature dedupe | Second occurrence increments `occurrences`, does not insert a row |
| Unit | Golden approval rejects an agent principal | Error, store unchanged |
| Integration | Headless scenario with a scripted bot on the P1 game | Assertions evaluated; call log stored |
| Integration | Determinism checker on a fixture that diverges at a known tick | Finding names that tick and the component |
| Property | Random gate graphs and diffs; selection is a superset of the always-on set | 1k cases |
| Golden | Gate report JSON schema | Structural match |
| Perf | Runner overhead, FLIP, dedupe benches | Hard limits block merge |
| Soak | Nightly self-soak: the verify binary runs the P1 suite 20 times | Flake rate ≤ 1% or the flaky test is quarantined with a task |
| Anti-gaming | Mutation on a deliberately weak test fixture | Survival over 20% opens a `Test` finding |

## Implementing with AI

### Task slicing (in order)

1. **Harness attribute and `VerifyError`**, plus one fixture world. Gate: a sample `#[euc_test]` runs under nextest.
2. **`Gate`, `TestSuite::impacted`, runner that execs unit tests** and writes `GateReport`. Gate: selection fixtures.
3. **Findings and `xtask repro`.** Gate: dedupe and repro integration.
4. **Golden store for images**, human approval. Gate: agent approval rejected; FLIP bench.
5. **Determinism checker** on a seeded scenario. Gate: known-divergence fixture.
6. **Perf baselines and `budgets-sync`.** Gate: a synthetic over-budget bench fails the hard limit.
7. **Scenario runner on `HeadlessSession`.** Blocked on engine-mcp's session API; until then a local trait object stands in, tested with a fake session.
8. **Scripted and explorer bots (P3).** Gate: stuck detector on a fixture map.
9. **Net soak driver (P3 at 16, P6 at 150).** Gate: bandwidth and tick metrics recorded, not necessarily green, on the loopback conditioner.
10. **Fuzz and mutation wiring** for nightly. Human reviews the hidden-variant store's access policy.

### Invariants to put in every prompt

1. A change cannot remove a gate from its own suite.
2. Golden updates are a separate human-approved change from the code that moves the pixels.
3. Hard limits fail the gate even if the result is an improvement on a historical baseline that was already over budget.
4. Bots emit `InputFrame`s. They do not write components directly, except oracle bot kinds named in the scenario.
5. Hidden variant sources never appear in a `Finding`, a log or a context pack.
6. Thresholds, goldens, baselines and gate files are protected paths.
7. `#![forbid(unsafe_code)]` in `euc_verify`, `euc_verify_harness` and `euc_verify_bots`.
8. 150 players at 128 Hz is not required before P7.

### Known traps for agents

- Loosening `verify.perf_tolerance_pct` or a baseline to clear a red gate.
- Updating a golden in the same commit as the shader or renderer change.
- Detecting "stuck" by reading sim state the player cannot know, then calling it a normal explorer.
- Treating a skipped verify binary as a pass on a release pipeline.
- Copying a held-out seed into the repo "so the test can run locally".

### Human review required

Gate definitions, thresholds, golden approvals, baseline relaxations, hidden-variant policy, and any change to the Mann-Whitney rule or the 5% tolerance.

## Agent surface

Registered under `verify.` with [`euc_engine_mcp`](engine-mcp.md). Reads need `catalogue.read`. `verify.run` needs `session.manage`, plus `perf.measure` for perf gates. `verify.propose_golden` needs `asset.write`. `verify.approve_golden` requires a human principal and a done task, and is also on the orchestration protected-path list.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `verify.suite` | `{changed_paths, trigger}` | `TestSuite` | None |
| `verify.run` | `{suite, build}` | `{run_id}` | Executes gates; writes a report and findings |
| `verify.report` | `{run_id}` | `GateReport` | None |
| `verify.findings` | `{status?, severity?, crate?}` | `[Finding]` | None |
| `verify.repro` | `{finding_id}` | `{command, expected_runtime}` | None (the command is what has side effects) |
| `verify.compare_golden` | `{key, artefact}` | `Comparison` | None |
| `verify.propose_golden` | `{key, artefact}` | `{proposal_id}` | Stores a proposal linked to a task; does not replace the approved golden |
| `verify.approve_golden` | `{proposal_id}` | `{ok}` | Replaces the golden once a person has marked the proposal's task done; rejected for agents |
| `verify.baseline` | `{bench, runner_class}` | `PerfBaseline` | None |

Invariants exposed as `surface.invariants {namespace: "verify"}`: the eight items in "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1 | Harness, unit and property gates, perf hard limits, golden frames, replay scenarios, findings | The P2 game needs image goldens (still v1, grown in place) |
| ↑ | P2 | FLIP image goldens and heatmaps | Bots and net soaks |
| ↑ | P3 | `PlaytestBot` kinds used in CI, 16-client soak, hit-registration scenarios | Open-world streaming makes frame hitches the release risk |
| v2 | P4 | Streaming gates: 300 km/h scripted drive, hitch > 2× budget, memory slope | 150-player server cost |
| ↑ | P5–P6 | City traversal bots; 150-client soak at 60 Hz; 128 Hz small modes (≤ 48 players) | Flagship scale and 128 Hz with 150 players in the densest pockets |
| v3 | P7 | Flagship soaks, cross-platform determinism where claimed, 150 players at 128 Hz in the densest pockets, mutation and fuzz as always-on nightly at that scale | — (10-year target) |

The visual-bug ML classifier described above as "v2" lands with v2 (P4–P5), not at P7. The header matches the roadmap: v2 at P4, v3 at P7.

## Risks and open questions

- **Header versus roadmap.** Resolved: the header matches the roadmap (v2 at P4, v3 at P7). P3 bots and soaks stay in "What to build" as the P3 increment, not the definition of v2.
- **GPU-dependent goldens.** FLIP thresholds assume a recorded `gpu_class`. Mitigation: key already includes `gpu_class`; a missing class fails the compare rather than matching a different GPU's golden. The web smoke's fixture golden is the one stated exception (Goldens, VER-43).
- **Flake quarantine hides real bugs.** Mitigation: quarantine requires a follow-up task, and a quarantined test still runs nightly.
- **Bots that learn the tests.** Mitigation: hidden variants, plus explorers scored on coverage rather than on a scripted route.
- **Cost of 150-client soaks.** Mitigation: nightly, not pre-merge; pre-merge keeps the 16-client smoke once P3 exists.
- **ƒLIP licence.** If the distribution we would link is not permissive, ship a subprocess wrapper or a BSD implementation, and do not vendor a non-permissive library. Flagged for a human before the P2 image gate.
- **Proposed: no new module.** Playtest bots stay in `euc_verify_bots`. A public crash-reporting service is telemetry, not a second verifier.
- **Open question**: VER-D1 makes `euc_verify_harness` a dev-dependency that L0 crates may use. `xtask check-deps` must ignore that edge and no other upward dev-edge. Build-system's checker description matches this; both docs need to stay in lockstep if the rule changes.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| VER-D1 | `euc_verify_harness` is a dev-dependency and is the only upward edge `check-deps` ignores | L0 crates need `#[euc_test]` without a runtime dependency on L6. The header calls this layer-exempt for that sub-crate only | A second harness crate in L0 that drifts from gate types |
| VER-D2 | Perf gates use a hard limit and a Mann-Whitney test at p < 0.01 and 5% median regression | Single-sample percentages flap; hard limits catch a baseline that was already illegal | A single mean comparison |
| VER-D3 | Goldens change only with a human approval, in a separate step from the code change | Agents otherwise update the image and the shader together | Auto-approve under a FLIP epsilon |
| VER-D4 | Bots act through `InputFrame` | The same path as players, so the input and netcode stacks are actually tested | Writing pawn velocities directly |
| VER-D5 | Hidden variants live outside the repo | Agents that can read the seed can overfit it | A private directory inside the workspace |
| VER-D6 | Suite selection is conservative | A missing impact hint runs the reverse-dependency closure | Trusting the agent's own test list |
| VER-D7 | `#![forbid(unsafe_code)]` in all three crates | Not on the README allow-list | Hand-rolled image compare with SIMD `unsafe` in this crate |
| VER-D8 | Version numbers follow the roadmap table | README §11 and the [roadmap](../../archive/roadmap/README.md) module table. The header now says v2 by P4, v3 by P7 | Silently rewriting the header |

