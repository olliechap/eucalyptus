# ADB-07 (v2 index at scale): what goes in, the design, and the 5M budgets

Decision Maker, for the project owner and as qa-lead for budget rows and baselines, 2026-12-18.
Read at `/home/claude/wt-adb07` (ADB-01 to ADB-06, ADB-09 and ADB-10 are done; `euc_asset_db` is 6,552 lines).

## Ruling: SPLIT. ADB-07 builds incremental cycle upkeep, the Eytzinger reader and the 5M graph and registry budgets. The tokenizer, the branch-switch fast path and the whole-database 5M budgets go to ADB-11, ADB-12 and ADB-13.

## What the code says

- **Cycles.** `graph.rs` has a full iterative Tarjan (`cycles(mask)`). `AssetDb::check` calls `cycle_members`, which runs `cycles(EdgeMask::COOK)` on every call, and every commit runs the on-save checks (`db.rs`, end of `commit`). So every save makes a pass over the whole graph. Nothing else in the crate grows this badly with project size.
- **Registry.** `.mreg` is version 1 with rows sorted by id. `RuntimeRegistry::from_bytes` decodes it into `ids` and `rows` (28 B per asset) and binary-searches them. ADB-09 measured 118.6 ns on a stamped run and about 200 ns on the shared container, against a 100 ns target. The file is read into memory, not mapped, because `unsafe` is forbidden.
- **Who reads `.mreg`.** The cook writes it and `Content` resolves through it (`euc_asset_pipeline`). `euc_package` ships it as an opaque file chosen by its extension. The others are the fuzz target `mreg_from_bytes` and the tests. Only `RuntimeRegistry` reads the layout.
- **Search.** `tokenize` already splits paths, snake_case and camelCase. It misses acronym runs (`HDRSky` becomes `hdrsky`), splits between letters and digits, and units. There is no fuzzy or trigram index.
- **Branch switch.** There is no VCS feed and no API that takes a list of changed paths. `AssetDb::open` walks the folders and stats every sidecar. Hot reload's `ContentWatch` handles changed paths one at a time.
- **Budgets.** The only bench is `bench_mreg_resolve`. The other ten rows in `verify/baselines/reference/euc_asset_db.json` have no bench behind them. `AssetDb` keeps every record in memory, and at the flagship row's 20M records that is many GB. The spec's on-disk `euc_asset_db_index` is not built. So the whole-database 5M budgets cannot be met by this PR.

## Q1. Which items go in this PR

ADB-07 builds three things. Together they are one L PR:
- incremental strongly connected components (cycle upkeep);
- the Eytzinger lookup;
- 5M-asset budgets for the graph and the registry, with the seeded corpus generator (spec item 21) that measures them.

They belong together because they are the two hot paths whose cost grows with project size and that can be measured at 5M on a 4-core, 16 GB container. Each of the other items is filed as its own WP (text below):
- **ADB-11, the tokenizer.** It changes search results. It needs a relevance check and `bench_search_text`, and that bench needs whole-database records. Nothing else waits on it.
- **ADB-12, the branch-switch fast path.** It needs a change-list API that the studio's VCS feed and the watcher call. It builds on ADB-07's batched upkeep, and it owns `bench_incremental_1k`.
- **ADB-13, the whole-database 5M budgets.** `get`, `by_path`, query, write and rebuild at 5M need a record store that does not hold 20M records in memory. The decision on the index crate (the spec names redb) belongs there.

Use numbers ADB-11, ADB-12 and ADB-13. ADB-10 is the highest on this tree. Parallel branches have been taking the same numbers, so the implementer must re-check against current `main` and open PRs (`grep -rn "ADB-1[1-9]" docs`) in the first commit. If a number is taken, use the next free one and fix every cross-reference in the same commit. Change ADB-08's "Depends on" to `ADB-07, ADB-12, ADB-13`. The v3 shared index builds on the change list and the store, not on the tokenizer.

## Q2. Design decisions (binding; they are written into the WP below)

- **The Eytzinger order lives in memory, not in the file.** The reader already copies the file into vectors, so the order on disk buys nothing. Keeping the file sorted keeps a lot unchanged: `REGISTRY_VERSION` 1, the writer, the golden `fixture.mreg`, every refusal, the fuzz target, the people who diff the file (module rule 4) and the layering design. It also means the spec's "Human review required: `.mreg` layout" is not triggered. There is no version bump and no change to any reader outside `registry.rs`.
- **Cycle upkeep covers the cook mask (Hard and Build) only.** That is the only mask validation asks about. `cycles(mask)` stays as the full pass for any mask, and it is the oracle in tests. No `petgraph` and no `proptest`: seeded xorshift tests, as `cached_open_equals_rebuild` does.
- **Determinism.** A cycle is keyed by its smallest id and its members are sorted. The walks visit in id order. The result does not depend on edit order or batch size: the tests compare each one with a full pass.
- **5M budgets.** They are measured on a generated graph and registry. No `.meta` files are written: those are ADB-12's and ADB-13's corpus. Ordinary `xtask ci` runs correctness tests on a 50,000-source corpus. The 5M benches are `#[ignore]`d and run in `gate.perf` (nightly and release, `--release --test-threads=1`). The implementer runs them once on the container and commits the log.
- **qa-lead.** I approve the six rows below as provisional first guesses, and the `euc_asset_db.json` change that `budgets-sync --write` makes from them. I approve nothing else in `verify/baselines`. Samples come from the reference runner. That is a person check, carried to VER-20 with ADB-09's.

## Replacement text for ADB-07 (the `**Scope.**` paragraph is replaced by the following)

**Goal.** Saving an asset no longer costs a pass over the whole dependency graph, and a lookup by id in the runtime registry is faster at large counts. The cost of both, and of reverse dependencies and cell closures, is measured on a seeded 5M-asset graph and registry and gated in `gate.perf`.

**Read first.** Module spec: Dependency graph, Runtime registry (and "Layering registries at mount", which stays Open), Data formats (`.mreg`), Performance budgets, Testing, What to build items 7, 17 and 21, Evolution path v2. `graph.rs`, `registry.rs`, `validate.rs` (`cycle_members`, `HardCycles`), `db.rs` (`open_with`, `rebuild_edges`, `commit`, `check`), `tests/registry.rs` (`bench_mreg_resolve`), `euc_verify_harness::bench`, `verify/gates/engine.ron` (`gate.perf`), `reviews/adb07-ruling.md`.

**Change.**
- `graph.rs`: cycle upkeep. The state is `member: BTreeMap<AssetId, AssetId>` (each member maps to its cycle's smallest id) and `cycles: BTreeMap<AssetId, Vec<AssetId>>` (sorted members), over Hard and Build edges. `set_edges` compares the old and new cook edges. Outside a batch it applies the change at once; inside a batch it collects the changed nodes and the added edges. Applying one step:
  - R = the members of every stored cycle that holds a changed node.
  - For each added edge u→v, walk the dependents of u and the dependencies of v in lockstep, one node per step. When one walk ends, run the other restricted to the finished set, and add that intersection to R. Skip the edge when u has no cook dependents or v has no cook dependencies, unless u = v.
  - Run Tarjan on the subgraph R induces, in id order.
  - Drop every stored cycle with a member in R, then store each component found that has more than one member or a self-loop.
  - If a batch changes more than `max(FULL_PASS_MIN = 4,096, nodes / 8)` nodes, run a full pass instead. It gives the same result.
  - The doc comment gives the argument: a new cycle through an added edge u→v lies in fwd(v) ∩ bwd(u); any other cycle lies inside an old cycle; a kept old cycle that meets R is inside a new cycle through an added edge, so all of it is in R.
- `db.rs`: `open_with` and `commit` wrap their edge rebuilds in a batch. `open_with` ends with a full pass. `AssetDb::set_edges` (the cook's call) applies each change at once.
- `validate.rs`: `cycle_members` reads the graph's members (no pass). `ValidationCtx::on_cycle` keeps its type.
- `registry.rs`: `from_bytes` runs every v1 check on the sorted rows, then permutes `ids` and `rows` into 1-based Eytzinger order. Slot 0 is `AssetId::NONE` and is never matched.
  - `find`: `k = 1; while k <= n { k = 2k + (ids[k] < id) as usize }`, then `k >>= k.trailing_ones() + 1`. Found when `k != 0 && ids[k] == id`.
  - `entries()` stays sorted by id through an in-order walk with a stack of at most 64 entries, with no extra array (still 28 B per asset).
  - Redirects stay binary-searched.
  - The file, the writer, `REGISTRY_VERSION` and `fixture.mreg` do not change.
- `tests/support/corpus.rs` (new): `corpus(sources, seed) -> Corpus { graph, registry_bytes, hot_texture, bench_cell, planted }`.
  - Ids are 128 bits of a blake3 keyed hash of (seed, index), with no repeats, never NONE, and no clock.
  - The mix: textures 50%, materials 20% (2 to 4 Hard to textures; every 100th also to `hot_texture`, so 10,000 at 5M), meshes 18% (1 to 3 Hard to materials, 0 or 1 Build to a texture), scenes 10% (4 to 16 Hard to meshes, 0 to 2 Soft to scenes) and cells 2% (Hard to scenes).
  - `bench_cell` gets scenes until its Hard closure reaches 20,000.
  - There are 64 planted Build-edge cycles among meshes, of length 2 to 6, and 16 Soft-only cycles among scenes.
- `tests/scale.rs` (new): the corpus tests and the benches below.
- Docs:
  - Module spec: an Implementation status paragraph; the six budget rows; one sentence in Data formats ("the reader keeps ids in Eytzinger order in memory; the file stays sorted").
  - Build spec: "Where the code stands"; this WP's Built text; ADB-11 to ADB-13 filed; ADB-08's dependencies changed.
  - `progress.md`: the module's row.
  - `cargo run -p xtask -- budgets-sync --write`.
- No new crate, dependency, layer edge or setting.

**API.**

```rust
impl DependencyGraph {
    pub fn cook_cycles(&self) -> Vec<Vec<AssetId>>; // equals cycles(EdgeMask::COOK), kept up to date
    pub fn on_cook_cycle(&self, id: AssetId) -> bool;
    pub fn begin_batch(&mut self);                  // nests; queries answer for the graph before it
    pub fn end_batch(&mut self) -> CycleUpkeep;     // applies at the outermost end
}
pub struct CycleUpkeep { pub changed: usize, pub examined: usize, pub full_pass: bool }
```

**Tests.**
- `graph.rs`:
  - `incremental_cycles_match_a_full_pass`: 10,000 seeded edits on 64 nodes, dense with cycles, compared after every edit, single and in batches, with `FULL_PASS_MIN` forced to 1 and to usize::MAX.
  - `a_closing_edge_is_found_and_its_removal_clears_it`, `cycles_merge_and_split`, `soft_edges_never_make_a_cook_cycle`, `self_loops_count`.
- `tests.rs`: `open_and_commit_keep_the_cycle_index`. A planted cycle through declared references gives `deps.cycle` after an open, a read-only open and a reopen from the cache. A commit that breaks the cycle clears it.
- `tests/registry.rs`: `eytzinger_lookups_match_sorted_lookups`. Every n from 0 to 70 and a 100,000-entry registry. Every id resolves as a linear scan says, 10,000 random misses find nothing, and `entries()` is in file order. The golden and refusal tests are unchanged.
- `tests/scale.rs`:
  - `the_corpus_is_the_same_from_one_seed`: at 50,000, two builds are equal, the counts match the mix, and the planted cycles are exactly `cook_cycles()`.
  - `incremental_cycles_hold_on_the_corpus`: at 50,000, 1,000 edits in batches of 100 agree with a full pass.
- Benches: each asserts its fixture's shape before timing it, shares one `OnceLock` corpus at 5M, and states in its doc comment that it needs about 6 GB.

**Done when.**
- `cargo test -p euc_asset_db -p euc_asset_pipeline -p euc_package`.
- `cargo test --release -p euc_asset_db --test scale --test registry -- --ignored --test-threads=1 bench_`, with the log in `ci-logs/adb07/`. Also run `bench_mreg_resolve` and `bench_mreg_resolve_5m` on the base and on the head, on one machine in one session.
- `cargo run -p xtask -- budgets-sync --check`, `check-plan` and `check-settings`.
- `cargo run -p xtask -- ci`.

**Review.**
- Cycle results equal a full pass, sorted and independent of batch size; `HardCycle` and `deps.cycle` are never weakened.
- The `.mreg` bytes and version are unchanged; no budget limit is loosened.
- The benches take `exclusive()`, and the scale binary's total wall time is in the PR.

**Still open (to write in Built).**
- Person check: samples for the six rows on the reference runner (VER-20).
- Person check: the six rows' numbers are provisional (this ruling).

## Q3. Budget rows (spec table; How measured names the bench)

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Edge change with cycle upkeep, one asset, 5M-asset graph (mean of 1,000; every 50th closes a cycle, the next opens it) | ≤ 0.5 ms | 2 ms | `bench_cycles_edit_5m` |
| Edge changes with cycle upkeep, 1k assets in one batch, 5M-asset graph (a batch and its inverse, mean) | ≤ 50 ms | 200 ms | `bench_cycles_batch_1k_5m` |
| Dependents of a texture with 10k referrers, 5M-asset graph (row edited) | ≤ 5 ms | 20 ms | `bench_reverse_deps` |
| Hard closure of a 128 m cell (≈ 20k assets), 5M-asset graph (row edited) | ≤ 15 ms | 50 ms | `bench_cell_closure` |
| Runtime registry resolve, 5M assets (1M random ids a sample) | ≤ 100 ns | 300 ns | `bench_mreg_resolve_5m` |
| Runtime registry open and check, 5M assets | ≤ 250 ms | 1 s | `bench_mreg_open_5m` |

`bench_mreg_resolve` (100,000) stays as it is. The other existing rows stay unbenched, for ADB-12 and ADB-13.

## Q4. Settings and must-nots

- **Settings:** none. `FULL_PASS_MIN` is a constant because it changes cost, not results. `assetdb.record_cache_mb` and `assetdb.search_batch_ms` stay without `live`.
- **Do not:**
  - change the `.mreg` layout, its version or the golden, or add a crate or dependency (no `petgraph` or `proptest`);
  - touch `search.rs`, the change-list API or the record store;
  - loosen any budget row, or add a wall-clock assertion to a test;
  - mark "Layering registries at mount", or any other Open section, Decided, or set ADB-07 past `review`.
- **When to stop and report instead of working around it:**
  - a bench misses its hard limit on the container (`closure` may stop allocating a `Vec` per node, but it may not change the graph's representation);
  - the head resolves slower than the base by more than 5% at either size;
  - the scale binary runs for more than 10 minutes.

## New WPs (outline; continue the table format, status `todo`)

**ADB-11 Asset-aware tokenizer and fuzzy search** | P5 | M | ADB-07 | todo.
**Scope.**
- Tokenizer rules:
  - acronym runs split before a capitalised word (`HDRSky` becomes `hdr`, `sky`);
  - letters and digits split while the joined form is kept (`lod0` gives `lod0`, `lod`, `0`);
  - sizes and units stay one token (`2048px`, `4k`, `1024x1024`, `10m`);
  - the file extension is a token of its own.
- Extracted metadata words go into the index.
- A trigram index for fuzzy matching in the command palette.
- A labelled query set over generated names (no game content); `bench_search_text` on a record corpus.
- `tantivy` only if the expansion decides on it and its licence passes `deny.toml`.

**Spec.** Search; Open-source starting points (`tantivy`); Evolution path v2.

**ADB-12 Branch-switch fast path** | P5 | M | ADB-07 | todo.
**Scope.**
- `AssetDb::refresh_paths(&mut self, changed: &[String]) -> RefreshStats`:
  - re-reads only the listed sidecars and sources (added, changed or removed), applies records, paths, text, the hash index and the edges in one graph batch, and writes both caches once.
- The caller supplies the list: the studio's VCS feed, a `git diff --name-only`, or the watcher. The engine never runs git.
- Skipped: the folder walk and its stats, unchanged sidecars, a full cycle pass, and rehashing unchanged sources.
- `ContentWatch` hands a poll of more than `assetdb.watch_storm_paths` changes (a new setting, default 5,000, live in this WP) to one refresh.
- ADB-07's corpus is written out as `.meta` files; `bench_incremental_1k` on 100,000 sidecars.
- A test that a 1,000-path switch in a 100,000-asset folder equals a fresh open (records, edges, cycles, caches).
- A branch-switch row with the spec's 10 s as its hard limit.

**Spec.** Sources of truth; Testing (branch switch); Open-source (`notify`); Evolution path v2.

**ADB-13 Whole-database budgets at 5M** | P5 | L | ADB-07, ADB-12 | todo.
**Scope.**
- Benches for the rows that have none: `get` warm and cold, `by_path`, structured query, write transaction, rebuild, and index bytes per asset.
- Decide whether records stay in memory or move to the specified `euc_asset_db_index` store. A new crate and dependency need a licence check against `deny.toml` and a ruling.
- Dense node indices per session for graph walks.
- The flagship soak (5M sources, 20M records) as a nightly gate.

**Spec.** Index layout; Threading and memory; Performance budgets; Open-source (`redb`); Evolution path v2.


## Follow-up, 2026-12-18: the stop rule fired on the registry lookup

Decision Maker, for the project owner and as qa-lead. The ruling: revert to binary search, keep the 5M resolve row as it is with its miss recorded, and move the faster lookup to ADB-14.

**What I checked.**
- `ci-logs/adb07/adb07-benches-stop-rule.log`. At 5M, Eytzinger is 45% slower than the base (about 645 ns against 443 ns). It is 13% faster at 100,000 entries.
- A scratch prototype outside the repository: 128-bit keys, 1M random hits, same container. Its numbers:
  - base binary search: 110 ns at 100k, 393 to 427 ns at 5M;
  - Eytzinger: 90 ns at 100k, 560 to 590 ns at 5M;
  - binary search over every 256th id, then within that 4 KB block: 113 ns at 100k, 363 ns at 5M;
  - Eytzinger over every 16th to 256th id, then the block: 88 to 101 ns at 100k, 451 to 657 ns at 5M.
- Nothing tested beat the base at both sizes.
- Why Eytzinger loses at 5M: its deep levels each land on a different page, while binary search's last eight steps share one 4 KB page. Without a prefetch, that costs more TLB misses.
- `_mm_prefetch` cannot be called without `unsafe` on Rust 1.99 (E0133: it needs a `#[target_feature]` context). The aarch64 prefetch is unstable.

**1. Lookup: revert.**
- `registry.rs` goes back to `origin/main`. That removes the Eytzinger lookup, `InOrder`, the module doc paragraph and the check split.
- Keep the test as `lookups_match_a_linear_scan`, with the same cases (every n from 0 to 70, 100,000 entries, 10,000 misses, `entries()` in file order).
- Fix the doc comment of `bench_mreg_open_5m`: there is no lookup order to build any more.
- The open-time cost goes away with it (163 ms on the base against 223 ms on the head).
- Evidence: after the revert, `git diff origin/main -- engine/crates/assets/euc_asset_db/src/registry.rs` is empty, so the base runs in the log are the head's numbers. Add one more base-and-head run of both resolve benches to the log, so the PR shows it.
- No layout passes the "beats the base at both sizes" bar today, so none goes in this PR.

**2. `bench_mreg_resolve_5m`: keep ≤ 100 ns / 300 ns, provisional, with the miss written down.**
- The miss is on the base. This PR did not cause it, so it does not block ADB-07. I lift the stop for this row only.
- I do not restate the limit. Three reasons:
  - 300 ns was a guess, and 443 ns is one measurement on a 4-core VM. Nested paging makes TLB misses much dearer in a VM than on bare metal.
  - The reference runner has not measured it yet.
  - The obvious fixes (prefetch, a cache-line B-tree layout) are untried.
- Loosening the limit on that evidence would be loosening it silently. Dropping the row would hide the one registry cost that grows with project size.
- So the row and its `euc_asset_db.json` entry stay as approved. `gate.perf` will report the hard-limit miss on machines like this one. That is intended: do not mark the bench to skip, and do not add a runner-class exception.
- The restate decision goes with the existing person check. Once VER-20 has reference samples, a person either keeps 300 ns or restates the row explicitly, citing those samples.
- Every other row stands. `bench_mreg_open_5m` is inside its target again after the revert.

**3. "Eytzinger `.mreg`" becomes ADB-14.** Apply the same re-check of the number as for ADB-11 to ADB-13.

**ADB-14 Registry lookup at 5M** | P5 | M | ADB-07 | todo.
**Scope.**
- Bring `bench_mreg_resolve_5m` under its 300 ns hard limit, with `bench_mreg_resolve` (100k) no more than 5% slower than binary search and `bench_mreg_open_5m` inside 250 ms.
- Measure every candidate against binary search, base and head, on one machine in one session. Put the log in `ci-logs/`.
- Candidates:
  - (a) a cache-line static B-tree over the ids in memory;
  - (b) a sampled top index over every Bth id, then a search within the block;
  - (c) Eytzinger with a prefetch. This needs a person's ruling on an `unsafe` exception (for example one audited function in a crate allowed `unsafe`). Without that ruling, (c) is out.
- The `.mreg` bytes, `REGISTRY_VERSION` and the golden do not change. An in-file layout is the spec's "Human review required: `.mreg` layout", and is a person's call.
- Memory stays within 28 B per asset plus at most 1 B per asset of index.
- `entries()` stays in file order.
- The scratch prototype numbers above are a starting point, not a result.

**Spec.** Runtime registry; Data formats (`.mreg`); Performance budgets; Evolution path v2.

**4. Other doc changes in this PR.**
- Remove the Eytzinger lookup from ADB-07's Goal, Change, Tests and Review, and state the move in Built ("moved to ADB-14 by reviews/adb07-ruling.md").
- Module spec:
  - leave out the Data formats sentence about Eytzinger in memory;
  - in the ADB-05 paragraph, "the Eytzinger layout is v2" becomes "a faster lookup at scale is ADB-14";
  - add "(ADB-14)" to the Eytzinger item under Evolution path v2.
- Implementation status, ADB-07's Built, and the module's `progress.md` row each record the miss: "`bench_mreg_resolve_5m` measured about 440 ns with binary search on the shared container, over the 300 ns hard limit; ADB-14".
- `bench_cell_closure`: 19.4 ms is over its 15 ms target and inside its 50 ms limit. That is not a stop, and the row stays. Record it in the same three places. Add to ADB-13's scope: "`bench_cell_closure` to its 15 ms target, through dense node indices".
- ADB-07's "Still open" keeps the two person checks. Add a third: "Person check: keep or restate the `bench_mreg_resolve_5m` row on reference samples (this ruling)".
- ADB-08's dependencies do not change. Nothing depends on ADB-14.
- ADB-07 may go to `review` once these changes are made and `xtask ci` passes.
