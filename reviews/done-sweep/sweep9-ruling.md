# Done sweep 9: ruling (Decision Maker, 2026-12-19, read on origin/main 40dede62e)

Delegated review under Ollie's standing instruction (2026-12-18: away for weeks; decisions to a
Decision Maker agent, Opus 5.5 high effort). Every dependency is `done` (REPL-10, NETC-25, UI-18,
ECS-08, PHYS-06a, PHYS-16, REND-53, ACHT-04). Every MARK holds only if the full ci of 40dede62e
passes. `reviews/done-sweep/sweep8-ruling.md` is cited in 691d6b9ea but was never committed; this
file is committed with the markings. PR 1101 reports clippy stopping on `euc_anticheat
--all-features` at `digest_flip_tick` (in `euc_replication`, unused under that feature set): if
ci's clippy hits it, NETC-33 and REPL-31 hold until it is fixed.

| # | WP | Ruling | Reason | Carry/file |
|---|---|---|---|---|
| 1 | REPL-31 | MARK | The ruled share is built: 600 enters paced and converged with no overdraft; small and prompt enters stay on `events`. | — |
| 2 | NETC-42 | MARK | Ollie ruled "ship (a)" on 2026-12-16; the real-socket soak and the two missed bars are NETC-58. | NETC-58 (filed) |
| 3 | NETC-33 | MARK WITH FILING | The ruled counter is built; no taps lost at bursty 1% loss. No wire bump accepted: the schema hash refuses ends that disagree. | File ACHT-24 (a finding on `tap_overflow`, and the soak row) |
| 4 | TRAN-40 | MARK | Ruling recorded. The Done when needs cargo-deny, so the base ci must not run with `--allow-missing deny`. | TRAN-48 (filed) |
| 5 | UI-19 | MARK + extra evidence | The 2026-12-17 ruling moved the 150 µs clause to UI-27. The Done when also names the release `bench_msdf` and `xtask instr`, which ci does not run. | UI-27, UI-20 (filed) |
| 6 | ECS-30 | MARK WITH FILING | Its goal was to profile each row and fix it or bring it to a person; it did. The limits stay absolute for the reference machine; no budget row restated. | File ECS-45 (both despawn rows, `bench_archetype_move`); carry the iteration rows to VER-20 |
| 7 | PHYS-06b | MARK WITH FILING | 0.036 ms against 0.5 ms; insert builds one leaf with 1 or 500 batches loaded; the baseline row is unchanged. | File PHYS-51 (insert into a non-grid world off the default origin moves the tree: work per part) |
| 8 | PHYS-06d | HOLD (stays `review`) | The Done when needs the release query and rewind `bench_*` rows logged against a one-region run; its Still open says they are not. | — |
| 9 | RHI-43 | MARK | The Done when is ci alone. | — |
| 10 | REND-56 | MARK + extra evidence + ruling | Review items answered. The features bench's prepare 21 and build 272 are accepted: it had no limits on main before, and the rise is TERR-06's composer passes. The `--release` benches need a run. | REND-57 (filed) |
| 11 | ACHT-19 | MARK (ruled now) | The analysis is complete; its Done when needs a ruling, made here: `MAX_MESSAGES_PER_TICK` stays at 4 a tick, counted as now. If the cap reappears, list flood-capped ticks in `io_events` with `after_poll_us` before changing anything. | — |

**Extra evidence at 40dede62e** (a WP whose run fails holds):
- UI-19: `cargo test --release -p euc_ui_core --test bench_msdf -- --include-ignored` and
  `cargo run -p xtask -- instr --bench euc_ui_core:bench_msdf:bench_msdf`.
- REND-56: `cargo test --release -p euc_renderer --test bench_frame_steady_state` and
  `cargo test --release -p euc_terrain_render --test bench_frame_features`.

**Person checks carried:** ECS-30's iteration rows to VER-20. Nothing to VER-23.

**Status line form.** "**Done.** Marked done by delegated review (Decision Maker, 2026-12-19):
`reviews/done-sweep/sweep9-ruling.md` row N: <row text>. Base: main `40dede62e`'s full `xtask ci`
(`ci-logs/dm/main-40dede62-full-ci.log`: ...; `ci ok`, exit 0). Every dependency is `done`."

Row texts:
1. REPL-31: built in #1097. `MASS_ENTER_SHARE` as ruled (`reviews/p4-architect-questions-2026-12-15-ruling.md`); `tests/mass_enter.rs` passes; the review points (the round gate, held enters, wire version 7) confirmed by delegated review; the join's first walk stays unpaced.
2. NETC-42: built in #1098. Ships (a) on Ollie's ruling of 2026-12-16; parity 0.5 mm; movement findings unchanged at 0. The two missed bars and the real-socket soak are NETC-58.
3. NETC-33: built in #1101. The ruled wrapping counter; `tap_counts_recover_taps_lost_to_bursty_loss` and `forged_tap_counts_are_held_to_the_run` pass; no wire bump accepted (the schema hash refuses ends that disagree). The finding on `tap_overflow` and the soak row are ACHT-24.
4. TRAN-40: built in #1100. The delegated ruling of 2026-12-17 recorded: stay on ring, rustls 0.23.49. The base ci's cargo-deny step ran. Post-quantum key exchange is TRAN-48.
5. UI-19: built in #1099. UI-18 is `done`; the 150 µs clause is UI-27's (delegated ruling, 2026-12-17); `K` and `N` bytes approved (batch33 P11); the release `bench_msdf` and `xtask instr` pass at `40dede62e`.
6. ECS-30: built in #1093. Its three fixes measured; ruling: the hard limits stay absolute for the reference machine, no row restated. Snapshot, spawn and iteration are ECS-40, ECS-41 and ECS-42; the despawn rows and `bench_archetype_move` are ECS-45; the iteration rows' reference-machine run is carried to VER-20.
7. PHYS-06b: built in #1086. `bench_cell_insert` 0.036 ms (row 0.5 ms); `insert_cost_does_not_grow_with_loaded_batches` passes; `verify/baselines` unchanged. Insert into a non-grid world off the default origin is PHYS-51.
8. PHYS-06d: held, stays `review`: "Held by delegated review (Decision Maker, 2026-12-19), `reviews/done-sweep/sweep9-ruling.md` row 8: the release query and rewind `bench_*` rows against a one-region run are not logged."
9. RHI-43: built in #1096. wgpu 31.0.1; the base ci covers the gate on llvmpipe, the CTS and the web storage targets.
10. REND-56: built in #1084. `reviews/p4-pr1084-review.md` answered; ruling: the features bench's prepare 21 and build 272 accepted; "seven conditions" reads "nine (the PR 1084 review adds the release runs and the rhi.md sketch and grep)"; the stale "release not re-measured" line removed; the `--release` benches pass at `40dede62e`. The rest is REND-57.
11. ACHT-19: built in #1094. Ruling recorded by this marking: `MAX_MESSAGES_PER_TICK` stays at 4 a tick, counted as now; no engine change.

## Applied (2026-12-19)

- Base ci: main `40dede62e`'s full `xtask ci` passed, `ci ok`, exit 0 (`ci-logs/dm/main-40dede62-full-ci.log`, condensed): 71 steps at that commit and tree, resumed with `--resume` after container restarts and once after the disk filled in the debug-info step; Khronos validation layer 1.3.275, 0 SIGSEGV, 0 VUID; Miri ran; cargo-deny ran (advisories, bans, licences, sources ok), so TRAN-40's condition holds. Clippy did not stop on `digest_flip_tick`, so NETC-33 and REPL-31 are not held.
- One failure in the first test step: `euc_verify`'s `the_checker_runs_a_parallel_world_on_threads` ("the 4-worker run ran every system on the checker's thread"). It passed 150 of 150 isolated reruns and the step's rerun; it asserts a scheduling outcome, filed as VER-69 (fixed or filed, never filtered).
- UI-19 evidence (`ci-logs/dm/sweep9-ui19-40dede62.log`): release `bench_msdf` passes (median 314 µs on this container, against no limit since the 150 µs clause moved to UI-27); `xtask instr` 2,078,345 instructions a glyph over 1,410 glyphs, exit 0.
- REND-56 evidence (`ci-logs/dm/sweep9-rend56-40dede62.log`): release `bench_frame_steady_state` passes (whole frame 158..168 allocations); release `bench_frame_features` passes (prepare 21, build 272, as ruled).
- Marked: REPL-31, NETC-42, NETC-33, TRAN-40, UI-19, ECS-30, PHYS-06b, RHI-43, REND-56, ACHT-19. Held: PHYS-06d. Filed: ACHT-24, ECS-45 (ECS-43 was taken on main by then), PHYS-51, VER-69. Carried: ECS-30's iteration rows to VER-20.
