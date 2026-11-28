# Bench assertions on wall time or helper threads (VER-26 inventory)

VER-26 makes every `bench_*` and `measure_*` test hold `euc_verify_harness::bench::exclusive()` for its whole body. It does not change any assertion. This page lists, for VER-29 to sort, the assertions in files that hold benches whose text reads a wall time, a budget or a helper thread's progress.

The list came from a search: an `assert!`, `assert_eq!` or `assert_ne!` within three lines of words such as `elapsed`, `_ms`, `budget`, `took`, `median`, `p99` or `fell behind`. It includes some assertions in plain tests that share a file with a bench, so it over-counts. VER-29 sorts each entry one of three ways:

- it becomes a recorded row (README rule 11);
- it gets a WP of its own;
- it is struck off as a plain test's or a count's.

`euc_replication/tests/bench.rs`'s "the writer fell behind" assertion stays as it is (VER-26).

**Sorted by VER-29.** Every entry below carries its mark: a recorded row, a WP, or struck off with the reason. Two struck entries measure a budgeted time but only print it (`euc_transport/tests/bench.rs:472` and `euc_anticheat/tests/bench.rs:960`); they are VER-20's candidates for recorded rows, so a budgeted bench does not stay untracked.

## `ai-tooling/euc_verify_harness/src/bench.rs`

- line 212: `assert!(header.contains(" cores; calibration "), "{header}");`
- line 213: `let ms: Vec<f64> = header`
- line 219: `assert!(ms.len() == 2 && ms[0] > 0.0 && ms[0] <= ms[1], "{header}");`

**Struck off**: a plain test's. `host_header`'s format check: it reads the header's text, and the calibration figures only for their shape (positive, in order), not against a time.

## `ai-tooling/euc_verify/src/perf.rs`

- line 680: `near("≤ 0.35 ms on 1 core", 0.35e-3);`
- line 681: `assert_eq!(q("50 µs (equal)").unwrap().unit, "µs");`
- line 682: `near("4.5 ms (triggers debris LOD)", 4.5e-3);`
- line 693: `assert!(q("p99 only").is_none());`
- line 730: `assert!(all("1 ms or 2 ms").is_none());`
- line 735: `assert!(all("2–4 ms").is_none());`
- line 736: `assert!(all("2 - 4 ms").is_none());`
- line 737: `shape("≤ 0.6 ms/tick", &[(0.6e-3, Dimension::Time)]);`
- line 744: `assert_eq!(Quantity::read_cell("2–4 ms"), Err("it is a range"));`
- line 745: `shape("≤ 2 ms at 60-120 Hz", &[(2e-3, Dimension::Time)]);`
- line 746: `shape("≤ 1 ms (P3-4)", &[(1e-3, Dimension::Time)]);`
- line 765: `Quantity::read_cell("2–4 ms at 16 workers"),`
- line 789: `median: median(&around(0.025)),`
- line 820: `assert!(compare_perf(&throughput, &around(40.0), 0.01).fails());`
- line 822: `compare_perf(&throughput, &around(80.0), 0.01),`
- line 841: `verdicts[0].detail.contains("30.000 ms"),`

**Struck off**: a plain test's. The quantity parser's and `compare_perf`'s unit tests: they read budget text and compare fixed numbers, and nothing is timed.

## `ai-tooling/euc_verify/tests/perf_gate.rs`

- line 93: `budget(&root, 1.0);`
- line 99: `result.detail.contains("1 of 1 benchmarks within budget"),`

**Struck off**: a plain test's. The gate's verdict text over a fixture budget; nothing is timed.

## `networking/euc_replication/tests/bench.rs`

- line 188: `"the fixture does not saturate the default budget"`
- line 666: `(took, keyframes, bytes, manifest, s.server.registry)`
- line 716: `assert_eq!(took.len(), 700);`

**Struck off**: a count's. Line 188 (now 209) asserts that the default bandwidth budget defers entities in the fixture (`deferred > 0`, a count, beside a recorded row); lines 666 and 716 return `replay_fixture`'s per-tick times in `took`, which the `bench_replay_append` rows record, and `bench_replay_fixture_smoke` asserts only that 700 were taken. "The writer fell behind" is not on the list and stays (VER-26).

## `networking/euc_netcode/tests/prediction.rs`

- line 1199: `max_rewind_ms: 100,`
- line 1687: `let p99 = jumps[jumps.len() * 99 / 100];`
- line 1689: `"push scene: {} corrections, simulation worst {:.3} m, drawn jump p99 {:.4} m, easing per frame worst {:.3} m",`
- line 1699: `assert!(p99 < 0.05, "drawn jump p99 {p99} m");`
- line 2052: `"client {i}: lead {lead}, window {ring}, {one_way_ms} ms each way"`
- line 2062: `(t.srtt_ms - rtt).abs() <= rtt * 0.1,`
- line 2063: `"client {i}: srtt {} ms on a {rtt} ms route",`
- line 2064: `t.srtt_ms`
- line 2528: `// A 50 ms window: every state is older than the history and snaps.`

**Struck off**: a quantity's or a count's. Line 1199 is a config value; lines 1687 to 1699 hold a drawn jump in metres, not a time; lines 2052 to 2064 check a measured srtt against the simulated route's latency (simulated time, not wall time); line 2528 is a comment.

## `networking/euc_netcode/tests/lagcomp.rs`

- line 182: `// Past the measured ceiling (a 30 ms link: about 13 ticks) on a fresh connection, before` **Struck off**: a comment about a simulated 30 ms link; it asserts nothing.
- line 567: `record("euc_netcode::bench_cover_rule_16", "ms", &samples);` **A recorded row** already: `bench_cover_rule_16` records its samples; it asserts no time.

## `networking/euc_netcode/tests/bench.rs`

- line 100: `/// Module spec, Performance budgets: "Server input buffer handling, 150 clients", ≤ 0.05 ms per`
- line 165: `let budget = u64::from(euc_netcode::MAX_EXTRAPOLATION_SWEEPS);`
- line 166: `assert_eq!(s.sweeps - before.sweeps, budget * 10, "{s:?}");`
- line 168: `s.sweeps_over_budget - before.sweeps_over_budget,`
- line 169: `(450 - budget) * 10`

**Struck off**: a count's. Line 100 is a doc comment naming the spec's row; lines 165 to 169 check the extrapolation sweeps and sweeps over their budget, both counts.

## `networking/euc_transport/src/server_io.rs`

- line 1223: `// 100 ms later: 400 more.`
- line 1230: `let mut tiny = SourceBudget::new(4000, 1000);`
- line 1276: `/// PR #550 A-P2: a flooding source keeps its entry, and stays budgeted, while 10,000 fresh`
- line 1298: `assert!(!b.admit_addr(flood, at), "still past its budget");`

**Struck off**: a count's. `SourceBudget` is a byte budget on a simulated clock; the asserts check what it admits.

## `networking/euc_transport/tests/bench.rs`

- line 146: `// Ticks run back to back, faster than 60 Hz: lift the send budgets so every message goes.` **Struck off**: a comment; the send budgets it lifts are bytes.
- line 210: `took.as_secs_f64() * 1000.0` **Struck off**: a count's. The asserts beside it check datagram counts; the time is `bench_load_16x60`'s recorded row.
- line 472: `let polled = started.elapsed();` **Struck off**: prints and asserts no time. `bench_load_16x60_sans_io` measures the poll and flush shares of a budgeted tick and only prints them; a candidate for a recorded row in VER-20.

## `networking/euc_anticheat/tests/visibility.rs`

- line 425: `// Heard for anticheat.visibility_noise_memory_ms (0.5 s), then held, then hidden.`
- line 575: `// Eight pawns in plain sight nearer the viewer spend the whole ray budget every tick (one`
- line 641: `/// ACHT-03's cost against the spec's row (Performance budgets, person check 2026-11-09):`

**Struck off**: comments only; the file asserts no time here.

## `networking/euc_anticheat/tests/bench.rs`

- line 960: `fn bench_motion(players: usize, budget_ms: f64, row: &str) {`

**Struck off**: prints and asserts no time. `bench_motion` measures the validators' median and p99 against its `budget_ms` and only prints them (its one assert is that no case was raised); a candidate for a recorded row in VER-20.

## `world/euc_procgen/tests/compile.rs`

- line 760: `/// The module spec's budget: compiling a 500-node graph takes 20 ms at most (hard limit 50).`

**A recorded row** already: the doc comment of `bench_compile`, which `measure`s its row; it asserts no time.

## `rendering/euc_lighting/tests/bench.rs`

- line 110: `euc_verify_harness::bench::record("euc_lighting::bench_city_night_rain_competitive", "ms", &on);`
- line 111: `let (with, without) = (median(on.clone()), median(off));`
- line 201: `assert!(samples.iter().all(|ms| ms.is_finite() && *ms > 0.0));`
- line 221: `assert!(samples.iter().all(|ms| ms.is_finite() && *ms >= 0.0));`

**Struck off**: a quantity's. Line 110 records the row (`record`); lines 111, 201 and 221 check the samples are finite and printed, and nothing is held to a time.

## `rendering/euc_terrain_render/tests/ground_cover.rs`

- line 687: `// ---------- TERR-19: splines, the determinism gate and the budget ----------`

**Struck off**: a section comment; the budget it names is texel counts.

## `rendering/euc_geometry/tests/bench.rs`

- line 168: `assert!(samples.iter().all(|ms| ms.is_finite() && *ms >= 0.0));`
- line 171: `"lavapipe geo.skin over {} vertices: {samples:?} ms",`

**Struck off**: a quantity's. The samples are checked finite and printed; nothing is held to a time.

## `game-ai/euc_nav_build/tests/dynamic.rs`

- line 158: `assert_eq!(budget.max_tiles, 2);`
- line 159: `budget.focus = vec![v(60.0, 0.0, 8.0)];`

**Struck off**: a count's. The rebuild budget is a tile count.

## `game-ai/euc_behavior/tests/cover.rs`

- line 291: `assert!(ticks > 3, "a 50-evaluation budget took only {ticks} ticks");` **Struck off**: a count's. An evaluation budget spread over ticks, in ticks.
- line 429: `/// The spec's budget: a 32-point flank query with four tests in 60 µs (150 µs ceiling).` **A recorded row** already: the doc comment of `bench_eqs_flank`, which `measure`s its row.

## `simulation/euc_physics/tests/rewind.rs`

- line 227: `// Validation refuses only impossible values; tests may use a small budget.`

**Struck off**: a comment on a validation limit; nothing is timed.

## `simulation/euc_physics/tests/projectiles.rs`

- line 153: `/// The spec's sweep_projectiles budget row: 2,000 projectiles against a scene of walls.`

**Struck off**: a doc comment naming the spec's row for a bench scene; it asserts no time.

## `build-ops/euc_telemetry/src/sink.rs`

- line 389: `assert!(per < 50e-6, "{per} s per emit");` in `bench_emit`, a plain test (not ignored) that runs in every `cargo test`; its only check is this 50 µs budget per emit (added from the #665 review, S2).

**A recorded row**: `bench_emit` is now an ignored bench that holds `exclusive()` and records the time per emit, in ns, as `euc_telemetry::bench_emit` against the module spec's row (≤ 200 ns, hard limit 1 µs), whose reference baseline is already listed without samples; `emit_keeps_every_event_in_a_ring_with_room` keeps its functional checks in every `cargo test`, with no timing. Recording the baseline on the reference machine is VER-20's.

## `core/euc_platform/src/net.rs`

- line 875: `assert!(start.elapsed().as_secs() < 5, "datagram never arrived");`
- line 894: `start.elapsed().as_secs() < 5,`
- line 1049: `assert!(start.elapsed().as_secs() < 5, "datagrams never arrived");`

**A WP**: PLAT-28. Each waits up to 5 s of wall time for a helper's datagrams in a plain test (README rule 11); PLAT-28 replaces the wall clock with a readiness signal or a bounded poll. At 97f8c069 the lines are 924, 943 and 1098 (`wait_for`, `poll_all` and `long_datagrams_are_truncated_to_the_slot`).
