# Phase 5 batch 2 ruling (Decision Maker, delegated, 2026-12-23)

Made by `claude-opus-5-6`. Read at `d3f01317`; nothing was built, so timings are the builders'.

1. **Batching: join PR 1142, this once.** Eleven WPs, one commit each. The cap limits what one red
   gate holds up; a second gate costs more.
   - Push only if no gate has started on 1142. If one has, wait for the merge.
   - First make the fixes in 5, 6 and 7, and rerun the batching ruling's point 3 checks. Update the PR.
   - Revert a WP whose red gate one fix does not clear.
   - The work stacked on 1142 conflicts in `server.rs`, `main.rs` and `progress.md`. Its merge must
     apply UI-28's `RUNTIME_EXCEPTIONS` inside `async_runtime_on`, or BUILD-18's Linux pass refuses
     the approved AccessKit path.
2. **WTHR-16, whole masks: keep.** The WTHR-09 ruling says so, and nothing cooks `SHLT` yet. File
   WTHR-17.
3. **WTHR-16, removed counter: right.** Only its own test read it, and it would now always be 0. The
   PR names the removal.
4. **WPART-39, deadlines: file WPART-47** (45 and 46 are taken). The misses lower
   `deadline_hit_ratio`, which has a 98% hard limit.
5. **TILE-17: keep.** Refusing beats losing an edit. File TILE-20. Fix now: `big-maps.md` must say
   that lowering `min_layer_cells` does not help parallax layers.
6. **ADB-11: accept.** File ADB-15. ADB-13 also measures build time and memory with both indexes, and
   decides whether to build the name index on first use. Fix now: 29 s is not shown to be "inside the
   60 s rebuild target". It excludes reading `.meta` files, and `bench_rebuild_1m` does not exist.
7. **Fix both in the batch.**
   - Flaky test (`meshes_with_lods_cook_into_levels_that_stream`): use the 60 s hang guard of the
     texture streaming test in that file. Assertions stay.
   - `cfg_eval`: confirmed, `cfg(true)` drops an edge. Evaluate `true` and `false` as literals; test
     both and `not(true)`.
8. **Third batch,** pushed after 1142 merges: ADB-12 and ADB-15; IO-39 and TILE-18; WPART-47 and
   TERR-39.

   Approvals, on the exact diff:
   - ADB-12 (`verify/baselines`): one new row, 10 s hard limit, no samples, nothing else changed.
   - TERR-39 (`layers.ron`): only the peer `("euc_terrain_cook", "euc_weather")`, named in both
     specs, `check-deps` and `check-server` green.
   - Later, MEM-22 and MEM-27 (`euc_memory`): the `unsafe` diff, Miri and loom logs. MEM-27 also needs
     reference-machine numbers.

   Waiting: ADB-14 (quiet machine); PLAT-42, UI-29, UI-30, UI-39 (overlap the stacked work; changed
   goldens need before and after images); IO-34, WPART-40, TILE-20 (next); SET-07 (split first).

Filed: WPART-47, WTHR-17, TILE-20, ADB-15. All WPs stop at `review`; person checks stand.
