# Asset database build spec (`euc_asset_db`)

| | |
|---|---|
| Module spec | [assets/asset-database.md](../../modules/assets/asset-database.md) |
| Crates | `euc_asset_db` (L1); `euc_asset_db_index` is specified, not built |
| Level now | v1 |
| Next level | v2 at scale (P5): cycle upkeep and 5M graph and registry budgets (ADB-07, done); tokenizer and fuzzy search (ADB-11, review); branch switch (ADB-12, review); extracted metadata in the index cache (ADB-15, review); whole-database budgets and registry lookup at 5M (ADB-13, ADB-14) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 4,446 lines, 26 tests: `db.rs`, `graph.rs`, `id.rs` (UUIDv7, derived sub-asset ids), `meta.rs`
  (`.meta` sidecars), `provenance.rs`, `record.rs`, `search.rs` (BM25), `sources.rs`
  (`SourceList` import and check), `validate.rs` (rules, budget profiles). Placeholder fallbacks
  live in `euc_asset_pipeline` (`placeholder.rs`, `Content`) with the cook's refusal of missing
  references (ADB-03, done). `cache.rs` is the on-disk index cache `AssetDb::open` reads.
- `AssetDb::record_write` records an agent's write as provenance; the engine MCP server's
  `asset_get`, `asset_query`, `asset_search`, `asset_dependencies`, `asset_dependents`,
  `asset_provenance` and `asset_record_write` tools sit on it (ADB-02, done).
- The module spec's status records the P2 game's content as history (BUILD-03): the game was
  removed in October 2026 and its content went with it.
- ADB-05 (done): `registry.rs` writes and reads `.mreg`; the cook writes `content.mreg` and
  `Content::read_id` reads a package by id through it.
- ADB-06 (review): cached source hashes (`refresh_source_hashes`), duplicate sources
  (`duplicates`, `content.duplicate`, `asset_duplicates`), engine prop and foliage budget
  classes, and a 5,000-source volume test.
- ADB-07 (done): `graph.rs` keeps the cook cycles (Hard and Build) up to date as edges change,
  in batches for an open and a commit, so a save no longer makes a pass over the whole graph;
  `tests/support/corpus.rs` generates a seeded graph and `.mreg` of any size, and
  `tests/scale.rs` holds 50,000-asset correctness tests and six 5M-asset benches for `gate.perf`.
  `bench_mreg_resolve_5m` measured about 440 ns with binary search on the shared container, over
  the 300 ns hard limit; ADB-14.
- ADB-11 (review): `tokenize.rs` splits acronyms, letters from digits, sizes and extensions;
  `postings.rs` is the slot-ordered inverted index under `TextIndex` and the trigram name index
  (`fuzzy.rs`, `AssetDb::search_fuzzy`); extracted metadata is searchable; `tests/search.rs` holds
  1,000 labelled queries and `bench_search_text`.
- ADB-12 (review): `db/refresh.rs` updates an open database from a list of changed paths
  (`refresh_paths`); `ContentWatch::poll_db` hands a storm to one
  refresh.
- ADB-15 (review): the index cache (format 3) keeps the metadata a cook extracted with the hash of
  the bytes it came from; `save_index` writes it after a cook.
- **Missing:** placeholders by asset id, semantic search, the rest of the agent surface (moves, merges, redirects, closure, licence report, schema). `credits.rs` and
  `eucalyptus-cook provenance credits` write `CREDITS.md` from the database (ADB-04, done).
  Settings: 6 keys, 4 live.

## Work packages

### ADB-01 On-disk index cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Opening a project reads a cached index and checks only `.meta` files whose size or mtime
changed, instead of rebuilding from every sidecar.

**Change.** New `src/cache.rs`; cache file `.eucalyptus/assetdb/index.bin` (versioned, blake3 of its
body in the header; a bad or old cache is discarded and rebuilt).

**Tests.** `cached_open_equals_rebuild` (property test over random edits between opens),
`corrupt_cache_rebuilds`, `changed_meta_is_reread`.

**Settings.** `assetdb.record_cache_mb` live if used.

**Done when.** `cargo test -p euc_asset_db`; `cargo run -p xtask -- ci`.

**Review.** The `.meta` files stay the source of truth; the cache is disposable.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B6; record `reviews/done-sweep/ADB-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ADB-02 Asset database agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | ADB-01 | done |

**Goal.** Agents query, search, read provenance and run validation through `assetdb.*` tools, and
record provenance for bytes they write.

**Read first.** Module spec [Agent surface](../../modules/assets/asset-database.md#agent-surface);
`euc_engine_mcp` asset tools.

**Tests.** Contract tests for each tool; `agent_write_records_agent_provenance`.

**Done when.** `cargo test -p euc_asset_db -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Approval of generated or third-party bytes stays a person's action; no tool approves.

Note (`reviews/sweep-fixes-pr527-review.md` W3): six `asset.read` tools opened the database with
the writing open; APIPE-27 (done, #534) moved them to the read-only open.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A11; record `reviews/done-sweep/ADB-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ADB-03 Placeholder fallbacks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** A missing or failed mesh, texture, material or sound resolves to a built-in placeholder (a
magenta checker, a unit box, a click) in dev builds, with a logged warning, and fails in release
cooks.

**Tests.** `missing_texture_gets_placeholder_in_dev`, `release_cook_refuses_missing`.

**Done when.** `cargo test -p euc_asset_db -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Placeholders are generated in code, not committed files.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-b.md` B11, with AUD-17 filed for the Opus whole decode it found outside ADB-03; record `reviews/done-sweep/ADB-03.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### ADB-04 Generated `CREDITS.md`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `eucalyptus-cook provenance credits` writes a game's `CREDITS.md` from the database
(third-party authors, licences, source pages), replacing the hand-written file.

**Tests.** `credits_lists_every_third_party_asset_once`, golden output for a fixture database.

**Done when.** `cargo test -p euc_asset_db -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Output is sorted and stable.

- **Fixed in the done sweep** (`reviews/done-sweep/batch14-ruling-b.md` B5):
  - An asset whose current entry was a person's or an agent's edit of third-party bytes dropped
    out of `CREDITS.md`, though an adapted CC-BY asset still needs its credit. `credits` now
    credits every source with a third-party entry in its history, from the latest third-party
    entry when the current one is not, and lists it as `(adapted)`.
  - Authors that differ only by case sorted together but split into several sections; they now
    share one, headed by the spelling that sorts first.
  - A carriage return in a provenance string broke its table row; every control character in a
    cell is now replaced by a space.
  - The fixture gains an agent-edited CC-BY download, a lower-case "kenney" and a CR in a source
    URL; the golden is refreshed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-b.md` B5 and its addendum for PR #550 (B-P1 to B-P3), the fixes merged in #550 (a9241469); record `reviews/done-sweep/ADB-04.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the fixes were read at #550's head, merged as a9241469). Every dependency is `done`.

### ADB-05 Runtime registry (`.mreg`)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | ADB-01 | done |

**Goal.** Cooks write a compact registry (asset id → package entry, type, dependencies) and games
resolve ids through it, so cooked content no longer needs path lookups.

**Read first.** Module spec task slicing step 11 and the `.mreg` format.

**Tests.** Golden `.mreg` for a fixture; `resolve_by_id`; random-bytes robustness test; resolve bench
row.

**Done when.** `cargo test -p euc_asset_db -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Binary search or Eytzinger layout; no hashing that depends on platform.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B4 (sample, passed), with ADB-09 filed; record `reviews/done-sweep/ADB-05.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### ADB-06 Generated props and foliage at volume

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ADB-02 | done |

**Goal.** A task whose harness generates thousands of props and foliage sources (meshes,
textures) stays reviewable and cheap to check. The database knows each source's current bytes
without reading unchanged files again, finds sources that are byte-for-byte copies of older
ones, checks generated content against engine budget classes for props and foliage that a
project can replace, and a person's batch approval of the task (the task board's, built by
the agent-orchestration WPs) runs over cached hashes. A 5,000-source batch goes through
creation, hashing, duplicate and budget checks and one approval in a test.

**Read first.** Module spec: What to build items 15, 16 and 19, "Provenance and licence flow",
the budget profiles and cvars in "Data formats and schemas", Performance budgets (incremental
update after 1k changes), Agent surface, Evolution path v1 → v2, invariants 5 and 7. ADB-01's
Built text (the index cache's stamp rules, which the source-hash cache copies) and ADB-02
(`asset_*` tools, read-only opens). `euc_agents/src/approval.rs` (`approve_task_assets`: a
task's batch is every source whose current bytes have an unapproved generated or third-party
entry naming the task or in its write set). TERR-08 and TERR-10 for what foliage is: placed
instances of foliage *types* whose meshes are ordinary assets, so the database sees the
meshes and textures, not the millions of placements (those are cooked cell payloads and need
no provenance of their own).

**Change.**
- `euc_asset_db`:
  - `cache.rs`: `SourceHashCache` at `SOURCE_HASH_CACHE_PATH`
    (`.eucalyptus/assetdb/sources.bin`), with the index cache's header (magic, version,
    blake3 of the body) and stamp rules; the two caches share their encode and decode.
  - `db.rs`: `refresh_source_hashes() -> HashStats`; a hash index of source records
    (kept by `set_source_hash`, record removal and commits); `duplicates() ->
    Vec<DuplicateGroup>` and `same_bytes(id)`; `DbSettings::duplicate_severity`; a write
    transaction's created set becomes a `BTreeSet` (it was a list searched once per record).
  - `validate.rs`: the `content.duplicate` rule (`DuplicateContent`) in `builtin_rules`;
    `builtin_budget_profiles()`, used by `budget.profile` for a named profile the project
    does not define.
  - `tests/generated_at_volume.rs` (new).
- `euc_asset_pipeline`: the `asset_duplicates` tool in the asset surface's database tools.
- `euc_agents`: `approve_task_assets` and `task_assets` take each source's hash from
  `refresh_source_hashes` instead of reading every file.
- Settings: `assetdb.duplicate_severity`. The tool catalogue is regenerated.
- No new crate, dependency or layer edge.

**API.**

```rust
// euc_asset_db
pub const SOURCE_HASH_CACHE_PATH: &str = ".eucalyptus/assetdb/sources.bin";
pub const SOURCE_HASH_CACHE_VERSION: u32 = 1;
pub struct HashStats { pub cached: usize, pub hashed: usize, pub missing: usize }
pub struct DuplicateGroup { pub hash: ContentHash, pub ids: Vec<AssetId> } // id order, first kept
impl AssetDb {
    pub fn refresh_source_hashes(&mut self) -> HashStats;
    pub fn duplicates(&self) -> Vec<DuplicateGroup>;       // sorted by the kept asset's path
    pub fn same_bytes(&self, id: AssetId) -> Vec<AssetId>;
}
pub struct DbSettings { /* … */ pub duplicate_severity: Severity }
pub struct DuplicateContent;                               // rule `content.duplicate`
pub fn builtin_budget_profiles() -> Vec<BudgetProfile>;    // prop.* and foliage.* classes
```

Tool: `asset_duplicates {content?, path_prefix?, limit?}` → `{groups: [{hash, kept: {id,
path}, copies: [{id, path}]}], total_groups, total_copies, truncated, sources: {hashed, cached,
missing}}`, `asset.read`.

**Steps.**
1. The source-hash cache and `refresh_source_hashes`, with the read-only open writing none.
2. The hash index, `duplicates`, `same_bytes` and the rule, with the setting.
3. The budget classes and the named-profile fallback.
4. The batch approval over cached hashes; the tool; the volume test.

**Tests.** `a_generated_batch_at_volume` (5,000 generated sources in one transaction: 5,000
hashed, then 5,000 from the cache; 50 duplicate groups with the older id kept and 50
`content.duplicate` warnings, none on a kept source; the `prop.small` class flags the 20
over budget with no project profiles; 5,000 approval gaps before and none after one approval
transaction; after a reopen one changed file is hashed again and is the one unapproved
source), `duplicates_follow_settings_edits_and_deletes` (empty files are not duplicates;
`error` severity blocks; editing or deleting a source ends its group; a read-only open writes
no cache), `project_profiles_replace_a_builtin_class`, the asset surface's read-only test with
`asset_duplicates`, and `euc_agents`' approval tests unchanged.

**Settings.** `assetdb.duplicate_severity` (`info`, `warning`, `error`; default `warning`),
live.

**Done when.** `cargo test -p euc_asset_db -p euc_asset_pipeline -p euc_agents`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** No tool approves; hashes and duplicates are deterministic (sorted maps, no
wall clock in the result); the caches stay disposable; a project's own profile always wins
over an engine class.

**Built (review).** Built as the Change list says.

Provisional on: the budget class numbers, which are first guesses for a High-tier PC game and
not measured against a real generated batch.

- **Hashes are cached, not stored in `.meta`.** A source's hash is a fact about a file on
  this disk, not reviewed data, so it lives beside the index cache under the same rules and
  is never committed. The pipeline's own `set_source_hash` (cook, source-list import) still
  sets it; `refresh_source_hashes` is for tools that have not scanned.
- **The oldest id is kept.** A group's ids are in id order, and UUIDv7 ids are made in time
  order, so the first one is normally the asset made first and the one referrers already
  name. Path order would change with a move.
- **Duplicates are reported, not merged.** Merging rewrites referrers and needs `asset.merge`
  and `admin` (module spec), which are not built. The rule says which copy to keep.
- **Classes apply when named.** The engine classes select nothing on their own (no types, no
  paths), so a project that names none sees no change; a generator writes `budget:
  "foliage.tree"` into each `.meta` it makes. The limits are per mesh and per texture, which
  is what the extracted metrics are.
- **Foliage placements are not assets.** TERR-08 and TERR-10 cook placements into cell
  payloads from foliage types; only the types' meshes and textures pass through the
  database, which is where provenance and approval apply.
- Measured with a release build on a 4-vCPU cloud VM while another build ran, 5,000 small
  generated sources: the create transaction writes 5,000 `.meta` files in 0.24 s; an open
  reading every sidecar 0.14 s, and from the index cache 0.15 s (the folder walk and stats
  dominate); hashing every source 36 ms, from the source-hash cache 31 ms; `duplicates`
  2 ms; a `PreShip` check of every record 10 ms; one approval transaction with its on-save
  checks 0.32 s. Real meshes are larger, so the first hash grows with their bytes and the
  cached refresh does not.

Still open:
- Holding the exact batch a person reviewed: a file regenerated between the move to review
  and the approval is approved at its new bytes if it still names the task. That is the
  task board's state (agent-orchestration), not the database's.
- `asset.merge` and redirect fix-up for removing copies; duplicates by perceptual hash (v3).
- Budget classes per quality tier and per batch totals.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met as provisional defaults, reviews/done-sweep/batch27-ruling-A.md P1. The seven budget classes and their numbers (`builtin_budget_profiles`); revisit them per tier.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-A.md P2. `content.duplicate` at warning by default rather than error.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-A.md P3. The new cache file `.eucalyptus/assetdb/sources.bin` (git-ignored like the index cache); a game repository's template ignores `.eucalyptus/` too.

**Spec.** [Evolution path](../../modules/assets/asset-database.md#evolution-path) v1 → v2.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #685 retro-reviewed and clear (`reviews/done-sweep/retro-ADB-06.md`); person checks met (P1 to P3); record `reviews/done-sweep/ADB-06.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ADB-07 v2 index at scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ADB-06 | done |

**Ruling.** `reviews/adb07-ruling.md` (Decision Maker, for the project owner and as qa-lead,
2026-12-18): SPLIT. ADB-07 builds incremental cycle upkeep and the 5M graph and registry budgets.
The tokenizer, the branch-switch fast path and the whole-database 5M budgets went to ADB-11, ADB-12
and ADB-13. The follow-up ruling in the same file (the stop rule fired on the registry lookup)
moved the faster registry lookup to ADB-14.

**Goal.** Saving an asset no longer costs a pass over the whole dependency graph. The cost of cycle
upkeep, reverse dependencies and cell closures, and of the runtime registry's lookup and open, is
measured on a seeded 5M-asset graph and registry and gated in `gate.perf`.

**Read first.** Module spec: Dependency graph, Runtime registry (and "Layering registries at
mount", which stays Open), Data formats (`.mreg`), Performance budgets, Testing, What to build
items 7, 17 and 21, Evolution path v2. `graph.rs`, `registry.rs`, `validate.rs` (`cycle_members`,
`HardCycles`), `db.rs` (`open_with`, `rebuild_edges`, `commit`, `check`), `tests/registry.rs`
(`bench_mreg_resolve`), `euc_verify_harness::bench`, `verify/gates/engine.ron` (`gate.perf`),
`reviews/adb07-ruling.md`.

**Change.**
- `graph.rs`: cycle upkeep over Hard and Build edges. The state is `member: BTreeMap<AssetId,
  AssetId>` (each member maps to its cycle's smallest id) and `cycles: BTreeMap<AssetId,
  Vec<AssetId>>` (sorted members). `set_edges` compares the old and new cook edges. Outside a batch
  it applies the change at once; inside a batch it collects the changed nodes and the added edges.
  One step: R = the members of every stored cycle that holds a changed node; for each added edge
  u→v, the dependents of u and the dependencies of v are walked in lockstep and their
  intersection joins R (skipped when u has no cook dependents or v no cook dependencies, unless
  u = v); Tarjan runs on the subgraph R induces, in id order; every stored cycle with a member in
  R is dropped and each component found with more than one member or a self-loop is stored. A
  batch that changes more than `max(FULL_PASS_MIN = 4,096, nodes / 8)` nodes runs a full pass
  instead, with the same result. The doc comment gives the argument.
- `db.rs`: `open_with` and `commit` wrap their edge rebuilds in a batch; `open_with` ends with a
  full pass. `AssetDb::set_edges` (the cook's call) applies each change at once.
- `validate.rs`: `cycle_members` reads the graph's members (no pass).
- `tests/support/corpus.rs` (new): the seeded corpus generator (spec item 21), a graph and a
  `.mreg` with the ruling's mix, planted cycles, `hot_texture` and `bench_cell`. No `.meta` files.
- `tests/scale.rs` (new): the corpus tests and the benches.
- No new crate, dependency, layer edge or setting. The `.mreg` file, `REGISTRY_VERSION`, the
  writer, the reader and `fixture.mreg` do not change.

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
- `graph.rs`: `incremental_cycles_match_a_full_pass` (10,000 seeded edits on 64 nodes, dense with
  cycles, compared with a full pass after every edit, single and in batches, with the full-pass
  threshold forced to 1 and to `usize::MAX`), `a_closing_edge_is_found_and_its_removal_clears_it`,
  `cycles_merge_and_split`, `soft_edges_never_make_a_cook_cycle`, `self_loops_count`.
- `tests.rs`: `open_and_commit_keep_the_cycle_index` (a planted cycle through declared references
  gives `deps.hard_cycle` after an open, a read-only open and a reopen from the cache; a commit that
  breaks the cycle clears it).
- `tests/registry.rs`: `lookups_match_a_linear_scan` (every n from 0 to 70 and a 100,000-entry
  registry: every id resolves as a linear scan of the file says, 10,000 random misses find nothing,
  `entries()` is in file order). The golden and refusal tests are unchanged.
- `tests/scale.rs`: `the_corpus_is_the_same_from_one_seed` (at 50,000: two builds are equal, the
  counts match the mix, the planted cycles are exactly `cook_cycles()`) and
  `incremental_cycles_hold_on_the_corpus` (at 50,000: 1,000 edits in batches of 100 agree with a
  full pass).
- Benches (`#[ignore]`d, run by `gate.perf`): `bench_cycles_edit_5m`, `bench_cycles_batch_1k_5m`,
  `bench_reverse_deps`, `bench_cell_closure`, `bench_mreg_resolve_5m`, `bench_mreg_open_5m`. Each
  takes `exclusive()`, asserts its fixture's shape before timing it, and shares one `OnceLock`
  corpus at 5M.

**Done when.**
- `cargo test -p euc_asset_db -p euc_asset_pipeline -p euc_package`.
- `cargo test --release -p euc_asset_db --test scale --test registry -- --ignored
  --test-threads=1 bench_`, with the log in `ci-logs/adb07/`; `bench_mreg_resolve` and
  `bench_mreg_resolve_5m` on the base and on the head, on one machine in one session.
- `cargo run -p xtask -- budgets-sync --check`, `check-plan` and `check-settings`.
- `cargo run -p xtask -- ci`.

**Review.**
- Cycle results equal a full pass, sorted and independent of batch size; `HardCycle` and
  `deps.hard_cycle` are never weakened.
- The `.mreg` bytes and version are unchanged; no budget limit is loosened.
- The benches take `exclusive()`, and the scale binary's total wall time is in the PR.

**Built (review).**
- Cycle upkeep in `graph.rs` as under Change: `begin_batch` (nests), `end_batch`, `cook_cycles`,
  `on_cook_cycle`, `CycleUpkeep` and `FULL_PASS_MIN`. `cycles(mask)` stays the full pass for any
  mask and is the oracle in the tests. A save no longer makes a pass over the whole graph:
  `cycle_members` reads the stored cycles, and a commit's edge changes are one batch.
- `open_with` batches every sidecar's edges and ends with one full pass; a commit batches its
  edge changes; the cook's `AssetDb::set_edges` applies each change at once.
- The seeded corpus generator and the six benches, and the six budget rows in the module spec
  with `verify/baselines/reference/euc_asset_db.json` synced from them (`budgets-sync --write`,
  approved by the ruling as provisional first guesses). The rows for `bench_reverse_deps` and
  `bench_cell_closure` now name the 5M-asset graph; their limits are unchanged.
- The Eytzinger lookup in `registry.rs` was built and measured, then reverted: moved to ADB-14 by
  reviews/adb07-ruling.md. At 5M it was about 45% slower than binary search (about 645 ns against
  443 ns) and made the open slower (about 211 to 245 ms against 157 to 169 ms), though 13% faster
  at 100,000 entries. `registry.rs` is as on `main`; its test is kept as
  `lookups_match_a_linear_scan`.

**Measured.** `ci-logs/adb07/adb07-benches.log`: the 4-core, 15 GB build container, release,
`--test-threads=1`, medians of 15 samples, after the revert (head = base):

| Bench | Median | Target / hard limit |
|---|---|---|
| `bench_cycles_edit_5m` | 0.0034 ms | 0.5 ms / 2 ms |
| `bench_cycles_batch_1k_5m` | 5.07 ms | 50 ms / 200 ms |
| `bench_reverse_deps` | 0.058 ms | 5 ms / 20 ms |
| `bench_cell_closure` | 17.0 ms (19.4 ms in the earlier run) | 15 ms / 50 ms |
| `bench_mreg_resolve_5m` | 382 ns and 454 ns (439 and 448 ns on the base earlier) | 100 ns / 300 ns |
| `bench_mreg_open_5m` | 152.6 ms | 250 ms / 1 s |
| `bench_mreg_resolve` (100,000) | 114 ns and 115 ns | 100 ns / 300 ns |

- `bench_mreg_resolve_5m` measured about 440 ns with binary search on the shared container, over
  the 300 ns hard limit; ADB-14. The miss is on the base, not caused here; the follow-up ruling
  lifts the stop for this row only and keeps the row as approved, so `gate.perf` reports the
  miss on machines like this one.
- `bench_cell_closure` measured 17 to 19.4 ms, over its 15 ms target and inside its 50 ms limit;
  ADB-13 owns bringing it to target through dense node indices.
- The scale binary with all six benches: 40.8 s wall, of which the 5M corpus build is about
  30 s; peak resident memory about 4 GB.

Still open:
- Person check: samples for the six rows on the reference runner (VER-20).
- Person check: the six rows' numbers are provisional (reviews/adb07-ruling.md).
- Person check: keep or restate the `bench_mreg_resolve_5m` row on reference samples
  (reviews/adb07-ruling.md, follow-up).

**Spec.** [Evolution path](../../modules/assets/asset-database.md#evolution-path) v2.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. The six budget rows approved as provisional; `bench_mreg_resolve_5m` stays at 100/300 ns with its miss on record (ADB-14). Samples carried to VER-20. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### ADB-08 v3 shared index and signed attestations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | ADB-07, ADB-12, ADB-13 | todo |

**Scope.** A shared team index service per branch, provenance attestations signed by approvers,
perceptual-hash duplicate detection.

**Spec.** [Evolution path](../../modules/assets/asset-database.md#evolution-path) v3.

### ADB-09 `.mreg` follow-ups

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ADB-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the ADB-05 done ruling (`reviews/done-sweep/batch18-ruling-b.md` B4), for the binding
review's recheck follow-ups: a nightly `cargo fuzz` target on `RuntimeRegistry::from_bytes` (the spec's
test table); a `bench_mreg_resolve` baseline in `verify/baselines/` (about 200 ns measured against a
100 ns target, inside the 300 ns limit); a test of `Content::read_id`'s "in another package" path
(`content.rs`:321); a test that cooks twice and compares the `.mreg`; and a design for layering the
registries of several packages, patches and DLC at mount, which the spec leaves open (designed here,
decided by a person).

**Tests.** As listed.

**Spec.** [asset-database.md](../../modules/assets/asset-database.md) (runtime registry).

**Built.**
- Fuzz: `engine/fuzz/fuzz_targets/mreg_from_bytes.rs` reads the bytes as given and with the trailer hash resealed, then resolves every entry and redirect of what opens; seed `seeds/mreg_from_bytes/small`. 120 s locally, clean (`ci-logs/p4m/b6b-fuzz-d6cbdea.log`). No nightly job runs `cargo fuzz` targets yet, so none was added to a gate.
- Baseline: the `bench_mreg_resolve` row is already in `verify/baselines/reference/euc_asset_db.json` with no samples. Samples come from the reference runner, so they stay a person's check; a stamped release run here gives a median of 118.6 ns on a 4-vCPU cloud host (`ci-logs/p4m/adb09-bench-mreg-resolve-d6cbdea.log`), over the 100 ns target and inside the 300 ns limit.
- Tests: `cook_tests::content_loads_the_same_from_its_folder_and_its_package` now opens a package beside a registry that layers two packages, reads its own id and refuses an id in the other with "in another package"; `cook_tests::the_registry_is_the_same_on_a_second_cook` compares the `.mreg` of two cooks byte for byte.
- Design: the module spec's Runtime registry has "Layering registries at mount", an Open section for a person: a stack in mount order, top-down lookup with redirects through the stack, tombstones for patch removals, DLC collisions refused at mount, and a merged index past eight layers.

Still open:
- Person check: record `bench_mreg_resolve` samples on the reference runner. Carried to VER-20 (batch-m1-ruling.md P1).
- Person decision: the layering design.
- The nightly `cargo fuzz` target the Goal asks for: the target and seeds exist, but no gate runs `cargo fuzz` yet. VER-07 (fuzz and mutation workers) owns nightly scheduling, with REPL-28's `-malloc_limit_mb=64 -rss_limit_mb=2048`. Nightly: VER-07's `gate.fuzz` (batch-m1-ruling.md P1).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row ADB-09; MARK WITH CARRY, the bench samples carried to VER-20 (P1); record `reviews/done-sweep/ADB-09.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ADB-10 `.meta` writes refuse a linked folder out of the content

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | IO-15 | done |

**Goal.** Filed by the #741 re-review (`reviews/p4m-b10-pr741-review.md`, N2; not a
regression). `write_atomic` no longer follows a link at its temporary name (IO-15), but a `.meta`
sidecar is written beside its source by joining the content root and the source's path, so a
folder inside the content that is a link to a folder outside gets the sidecar, and its temporary
file, written outside. Check the sidecar's folder as source generation does (`write_target`: the
nearest existing folder must resolve inside the content root, and the target may not be a link)
before every sidecar write, or move the check into a shared helper both use.

**Tests.** A source under a folder linked out of the content: saving its `.meta` is refused
and nothing is written outside; a source under a folder linked inside still saves. Unix, where
tests can make links.

**Built (review).** `content_write_target(root, full)` in `euc_asset_db` (`meta.rs`), refusing
with `AssetDbError::WriteRefused`: the nearest existing folder on the way must resolve inside the
content root, and the target may not be a link, live or dangling. It guards the scan's `.meta`
rewrite, every path a commit moves, writes or removes (all checked before any is touched), and the
two index caches (left out when refused); generation's `write_target` calls it. Tests:
`content_write_target_keeps_writes_in_the_content_folder` (every platform: `..`, a path not under
the root, a missing root), `a_meta_is_never_written_through_a_folder_linked_out_of_the_content`
(and a move out through the link refused with nothing moved) and `a_meta_never_replaces_a_link`
(unix). The window between the check and the write stays open (see the spec).
Review fixes (#751, B1, S1): `content_write_target` refuses any part below the root that is not a
plain name, so `zz/../../x` under a folder that does not exist is refused, and a commit checks
every created and moved path (`check_content_path`) before it stages anything
(`dot_dot_paths_are_refused_before_a_commit_touches_anything`, every platform, including a
two-op commit whose second op is refused and whose first changes nothing). `euc_terrain_cook`'s
`write_source_dir` checks each tile file against the source folder before it makes the cell
folder and writes through `write_atomic` instead of a fixed `.tmp` name
(`source_tiles_are_never_written_through_a_link`, unix). The HLOD cook's record
(`.eucalyptus/hlod/` under the project) and its `--out` files are not content writes and are
left as they are.

**Spec.** [asset-database.md](../../modules/assets/asset-database.md) (sidecar `.meta` files).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #3; record `reviews/done-sweep/ADB-10.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### ADB-11 Asset-aware tokenizer and fuzzy search

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ADB-07 | review |

**Ruling.** Filed by the ADB-07 ruling (`reviews/adb07-ruling.md`).
`reviews/p5/parallel-batching-ruling.md` (2026-12-23) decides it is built without `tantivy`.

**Goal.** Search finds assets by the words their names are made of, and the command palette matches
names fuzzily.

**Read first.** Module spec: Search, Performance budgets (`bench_search_text`), Testing (Search
quality), Evolution path v2. `search.rs` (`tokenize`, `TextIndex`), `db.rs` (`refresh`,
`set_metadata`, `search_text`), `record.rs` (`metrics`), `tests/support/corpus.rs` and
`tests/scale.rs` (the bench form).

**Change.**
- `tokenize.rs` (new), the tokenizer's rules:
  - acronym runs split before a capitalised word (`HDRSky` becomes `hdr`, `sky`);
  - letters and digits split while the joined form is kept (`lod0` gives `lod0`, `lod`, `0`);
  - sizes and units stay one token (`2048px`, `4k`, `1024x1024`, `10m`);
  - the file extension is a token of its own, never split (`ktx2`).
- `search.rs`: a query word of letters and digits matches whole, or as all of its runs at 0.7 of the
  score, so `lod0` finds `LOD0` first and then `lod_0`. Every query word must still match, the
  last one as a prefix.
- `postings.rs` (new): one inverted index under the text and the name index. Documents have dense
  slots, a changed document takes a new slot, and the index packs itself when half the slots are
  dead. A search joins sorted slot lists, the rarest word first, and sorts only the matches it
  returns. The map-based index it replaces was over the row's hard limit (Measured).
- `db.rs`: extracted metadata words go into the index (`2048px`, `2k`, `2048x1024`,
  `triangles 1200`, `12s`, text values, the names of flags that are on), and `set_metadata`
  indexes the record again. Byte counts are left out.
- `fuzzy.rs` (new): a trigram index over asset names, from the joined name and the first letters of
  each word. A match holds at least 3 in 10 of the query's trigrams.
- No new crate, dependency, setting, budget row or MCP tool.

**API.**

```rust
pub fn tokenize(text: &str) -> Vec<String>; // the joined form, then its runs
impl AssetDb {
    pub fn search_fuzzy(&self, text: &str, filter: &AssetQuery, k: usize) -> Vec<Scored>;
}
```

**Tests.**
- `tokenize.rs`: one test for each rule, paths and cases, other scripts and odd text.
- `postings.rs`: `edits_agree_with_a_plain_map` (20,000 seeded sets and removals, through packs).
- `search.rs`: `bm25_ranks_and_prefix_matches` (unchanged),
  `letters_and_digits_match_whole_or_split`.
- `fuzzy.rs`: `typos_joined_words_and_first_letters_match`, `the_same_name_scores_one_and_first`.
- `tests.rs`: `search_follows_metadata_moves_and_deletes`.
- `tests/search.rs`, over 20,000 sources with names made of random syllables
  (`tests/support/named.rs`), labelled by the parts each name was made from:
  `text_search_answers_the_labelled_queries` (500 queries of eight kinds, each kind at nDCG@10 of
  0.8 or more) and `fuzzy_search_finds_mistyped_names` (500 queries of three kinds, the same
  floor).
- Bench (`#[ignore]`d, run by `gate.perf`): `bench_search_text`, 1,000,000 records.

**Settings.** none. `assetdb.search_batch_ms` is still not read: the index is updated with the write.

**Done when.**
- `cargo test -p euc_asset_db -p euc_asset_pipeline`.
- `cargo test --release -p euc_asset_db --test search -- --ignored --nocapture`.
- `cargo run -p xtask -- budgets-sync --check`, `check-plan`, `check-settings`, `check-code-pins`.

**Review.**
- Results do not depend on edit order: ties go to the lower id.
- `verify/baselines` and `ci/code-pins` are unchanged.
- No name in the corpus is a game's.

**Built (review).** As under Change. The row `bench_search_text` already existed in the budget table
and in `verify/baselines/reference/euc_asset_db.json` (15 ms target, 50 ms hard limit, no samples),
so the bench uses it and neither changed. `tokenizer_splits_paths_and_cases` became
`tokenize::tests::splits_paths_and_cases`, and its expected list gains `v` and `2` after `v2`, which
the second rule asks for. Labelled queries: text nDCG@10 is 0.98 overall (lowest kind, as you
type, 0.90) and fuzzy 1.00 (0.996). Provisional on ADB-07 (review).

**Measured.** The shared 4-core, 15 GB build container, release, 1,000,000 records, with other
builds running:

| What | Before (map-based index, old tokenizer) | After |
|---|---|---|
| `bench_search_text`, mean of 60 queries, top 50, median of 15 samples | 53.9 ms | 3.7 ms |
| The slowest of the 60 (`dolire ktx2`) | 168 ms | 41 ms |
| `euc`, a word every asset has | 789 ms | 45 ms |
| `euc texture` | 879 ms | 34 ms |
| `search_fuzzy`, mean of the 60, top 50 | - | 9 ms |
| Building the 1M-record database | 15.3 s | 29 s |

Peak resident memory about 3.6 GB. Building costs about twice as long, for the extra tokens and the
name index. That time leaves out reading the `.meta` files, so it does not show that the 60 s full
rebuild target is met; the bench for that row, `bench_rebuild_1m`, does not exist yet (ADB-13).

Still open:
- Extracted metadata is not saved in the index cache, so only a database a cook has filled finds
  `2048px` by metadata: `asset_search`, which opens the folder fresh, does not. Fixed by ADB-15
  (review).
- A mistake in a word of five letters or fewer, typed alone, can leave too few trigrams to match.
- The command palette is the studio's; nothing in this repository calls `search_fuzzy` yet.
- Person check: samples for the `bench_search_text` row on the reference runner (VER-20).
- Person check: the spec's search-quality row asks for human-graded relevance. These labels come
  from how each name was made.

**Spec.** [Search](../../modules/assets/asset-database.md#search); Open-source starting points
(`tantivy`); [Evolution path](../../modules/assets/asset-database.md#evolution-path) v2.

### ADB-12 Branch-switch fast path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ADB-07 | review |

**Ruling.** Filed by the ADB-07 ruling (`reviews/adb07-ruling.md`).
`reviews/p5/batch2-ruling.md` point 8 approves one new row in `verify/baselines`, on the exact diff.

**Goal.** A branch switch or a storm of file changes updates the database from the list of changed
paths, without walking the folders, and gives what a fresh open gives.

**Read first.** Module spec: Sources of truth, Identity rules, Performance budgets, Testing (branch
switch), Open-source starting points (`notify`). `db.rs` (`open_with`, `refresh_source_hashes`,
`commit`), `cache.rs` (the stamp rules), `graph.rs` (batches), `euc_asset_pipeline`'s
`hot_reload.rs`, `tests/support/corpus.rs`.

**Change.**
- `db/refresh.rs` (new): `refresh_paths`. The caller makes the list (the studio's version-control
  feed, a `git diff --name-only`, the watcher); the engine never runs git.
  1. Keep the paths a scan would reach, as source paths. A path outside the folder, under a
     skipped or linked folder, is left out.
  2. Read their sidecars. One that claims an id a record at another path has brings that path in
     too, so a rename works when only one side is listed.
  3. Settle an id two sidecars claim as an open does: the first path in name order keeps it.
  4. In one graph batch: take out what is gone, with its sub-assets; free every touched path; put
     each sidecar in. What the pipeline extracted stays with its id.
  5. Hash the listed sources. A source that is not listed keeps the cached hash its stamp matches.
  6. Write both caches once.
- `cache.rs`: both caches hold a list of entries with lengths in front, the sidecar still as RON
  text inside its entry, so a refresh carries the unchanged ones over without parsing them. Both
  versions go to 2; an older cache is rebuilt. An entry that was racy when its cache was written is
  dropped before the cache is written again.
- `db.rs`: `DbSettings::watch_storm_paths`; each problem remembers its path.
- `euc_asset_pipeline`: `ContentWatch` watches sidecars too and gets `poll_db`; `HotReload` uses it.
- No new crate, dependency or layer edge. The `.meta` and `.mreg` formats do not change.

**API.**

```rust
impl AssetDb {
    pub fn refresh_paths(&mut self, changed: &[String]) -> RefreshStats;
}
pub struct RefreshStats {
    pub added: usize, pub changed: usize, pub removed: usize, pub unchanged: usize,
    pub sidecars_read: usize, pub sources_hashed: usize, pub upkeep: CycleUpkeep,
}
pub struct DbSettings { /* … */ pub watch_storm_paths: usize }
// euc_asset_pipeline
impl ContentWatch { pub fn poll_db(&mut self, db: &mut AssetDb, now: Instant) -> WatchPoll; }
pub struct WatchPoll {
    pub changes: Vec<(String, ChangeKind)>, pub refresh: Option<RefreshStats>,
    pub removed: BTreeMap<String, AssetId>,
}
```

**Tests.** In `tests/branch_switch.rs`:
- `a_switch_equals_a_fresh_open`: 1,000 changed paths (tags, references that close and open cook
  cycles, source bytes, removals, additions, renames) give the records, edges, cycles, duplicates,
  problems, search results and cache bytes of an open with no cache. 20,000 assets here; both
  benches make the same check at 100,000.
- `random_switches_equal_a_fresh_open`: 150 small switches with copied ids, sidecars that do not
  parse, sidecars and sources without each other, and files that swap names.
- `extracted_data_follows_the_asset`, `a_refresh_reaches_only_what_an_open_reaches` (skipped and
  linked folders, a read-only database), `a_refresh_does_not_settle_a_racy_entry`.
- `euc_asset_pipeline`: `a_storm_goes_to_one_refresh` (the watcher, then `HotReload`).
- Benches (`#[ignore]`d, run by `gate.perf`): `bench_incremental_1k` (1,000 paths) and
  `bench_branch_switch` (10,000 paths), each in a folder of 100,000 assets.

**Settings.** `assetdb.watch_storm_paths` (Int 1 to 1,000,000, default 5,000, files, Project, phase
5, live).

**Done when.**
- `cargo test -p euc_asset_db -p euc_asset_pipeline`.
- `cargo test --release -p euc_asset_db --test branch_switch -- --ignored --nocapture
  --test-threads=1`.
- `cargo run -p xtask -- budgets-sync --check`, `check-plan` and `check-settings`.

**Review.** A refresh never gives what an open would not; no path in the list reaches outside the
content folder; `verify/baselines` gains one row and nothing else.

**Built (review).** As above.

Provisional on: ADB-07 (`review`).

Choices made here, and why:
- **The caches' format changed.** With one RON text for the whole cache, a refresh parsed and wrote
  all 100,000 entries for 1,000 changes, and took 1.8 s against a 1 s target.
- **Extracted data stays when the bytes change**, as it does for a hot reload: the next cook
  replaces it. ADB-15 then drops metadata whose source hash differs.
- **A rename leaves no path redirect**, since a fresh open has none.
- **The watcher's threshold counts sidecars and files still settling**, so a switch seen over
  several polls is one storm. The rest of a storm is refreshed as it settles.

**Measured.** The shared 4-core, 15 GB build container, release, medians of 15 samples, other builds
running, 100,000 assets (200,000 files), two runs of the built one:

| Bench | One RON text | Built | Target / hard limit |
|---|---|---|---|
| `bench_incremental_1k` | 1,787 ms | 301 ms, then 282 ms | 1 s / 3 s |
| `bench_branch_switch` (10,000 paths) | 2,227 ms | 825 ms, then 1,043 ms | 3 s / 10 s |

Still open:
- A poll at or below the threshold is handled one change at a time, as before. Files that came with
  their own `.meta` and have no record go through one refresh first, at any poll size, so a small
  `git pull` keeps its ids; a `.meta` that does not parse is reported for its file and left alone
  (follow-up, `reviews/p5/batch3-ruling.md` point 7). Since ADB-16 other sidecar edits go through a
  refresh at any poll size too, and no caller of `ensure_source` writes over an unread `.meta`.
- A storm still re-cooks its sources one change at a time in `HotReload`.
- A database opened read-only that gave a copied id a fresh one in memory keeps it when the first
  holder goes; a new open gives the id back.
- Nothing in this repository gives the database a version-control list yet; the studio's feed is
  the caller.
- Person check: samples for the two rows on the reference runner (VER-20).
- Person check: the new row's 3 s target is a first guess; its 10 s hard limit is the spec's.

**Spec.** [Sources of truth](../../modules/assets/asset-database.md#sources-of-truth); Testing
(branch switch); Open-source starting points (`notify`);
[Evolution path](../../modules/assets/asset-database.md#evolution-path) v2.

### ADB-13 Whole-database budgets at 5M

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ADB-07, ADB-12 | todo |

**Goal.** Filed by the ADB-07 ruling (`reviews/adb07-ruling.md`). Every budget row of the database
has a bench at 5M assets, on a record store that does not hold 20M records in memory.

**Scope.**
- Benches for the rows that have none: `get` warm and cold, `by_path`, structured query, write
  transaction, rebuild, and index bytes per asset.
- Decide whether records stay in memory or move to the specified `euc_asset_db_index` store. A
  new crate and dependency need a licence check against `deny.toml` and a ruling.
- Build time and peak memory with the text index and the fuzzy name index together (ADB-11 measured
  29 s and about 3.6 GB at 1M records), and whether the name index is built on first use instead.
- Dense node indices per session for graph walks.
- `bench_cell_closure` to its 15 ms target, through dense node indices (ADB-07 measured 17 to
  19.4 ms).
- The flagship soak (5M sources, 20M records) as a nightly gate.

**Spec.** [Index layout](../../modules/assets/asset-database.md#index-layout);
[Threading and memory](../../modules/assets/asset-database.md#threading-and-memory);
[Performance budgets](../../modules/assets/asset-database.md#performance-budgets); Open-source
starting points (`redb`); [Evolution path](../../modules/assets/asset-database.md#evolution-path)
v2.

### ADB-14 Registry lookup at 5M

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ADB-07 | todo |

**Goal.** Filed by the ADB-07 follow-up ruling (`reviews/adb07-ruling.md`). A lookup by id in the
runtime registry stays within its budget at 5M assets.

**Scope.**
- Bring `bench_mreg_resolve_5m` under its 300 ns hard limit, with `bench_mreg_resolve` (100k) no
  more than 5% slower than binary search and `bench_mreg_open_5m` inside 250 ms.
- Measure every candidate against binary search, base and head, on one machine in one session.
  Put the log in `ci-logs/`.
- Candidates:
  - (a) a cache-line static B-tree over the ids in memory;
  - (b) a sampled top index over every Bth id, then a search within the block;
  - (c) Eytzinger with a prefetch. This needs a person's ruling on an `unsafe` exception (for
    example one audited function in a crate allowed `unsafe`). Without that ruling, (c) is out.
- The `.mreg` bytes, `REGISTRY_VERSION` and the golden do not change. An in-file layout is the
  spec's "Human review required: `.mreg` layout", and is a person's call.
- Memory stays within 28 B per asset plus at most 1 B per asset of index.
- `entries()` stays in file order.
- The scratch prototype numbers in the ruling are a starting point, not a result. ADB-07 measured
  plain Eytzinger at about 645 ns against binary search's 443 ns at 5M
  (`ci-logs/adb07/adb07-benches.log`).

**Spec.** [Runtime registry](../../modules/assets/asset-database.md#runtime-registry); Data formats
(`.mreg`); [Performance budgets](../../modules/assets/asset-database.md#performance-budgets);
[Evolution path](../../modules/assets/asset-database.md#evolution-path) v2.

### ADB-15 Extracted metadata in the index cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ADB-11, ADB-12 | review |

**Scope.** Filed by `reviews/p5/batch2-ruling.md` (point 6). Save extracted metadata in the index
cache with the source hash it came from, drop it when that hash differs, and index it when the
database opens. Test that `asset_search` finds `2048px` in a fresh process after a cook.

**Goal.** What a cook learns about a source (sizes, counts, lengths) is there, and searchable, for
every process that opens the folder afterwards, for as long as the source has the same bytes.

**Read first.** Module spec: Sources of truth ("Derived data never goes in `.meta`"), Index layout.
`cache.rs`, `db.rs` (`open_with`, `set_source_hash`, `set_metadata`), `db/refresh.rs`,
`euc_asset_pipeline`'s `cook.rs` (`register_source`, `cook_sources`, `cook`).

**Change.**
- `cache.rs`: an index-cache entry also holds the source's metadata, the hash it came from, and
  the source's size and time while it had that hash. The version goes to 3; an older cache is
  rebuilt. A source that changed less than 2 s before it was hashed is saved without a stamp, so
  the next open hashes it.
- `db.rs`:
  - An open uses the metadata when the source's stamp matches, or when its hash (from the
    source-hash cache, else read) does. A sidecar that changed keeps it, unless its id or its
    importer (name, version or settings) changed.
  - Recording another source hash drops the metadata extracted from the old bytes.
  - `hash_source_file` hashes a source and remembers its stamp; `save_index` writes the cache again
    after a cook, and writes nothing when nothing changed.
- `db/refresh.rs`: a refresh keeps, drops and saves metadata by the same rules.
- `euc_asset_pipeline`: `register_source` uses `hash_source_file`; `Cooker::cook` ends with
  `save_index`; the `asset_search` description names the metadata, and the catalogue follows.

**API.**

```rust
impl AssetDb {
    pub fn hash_source_file(&mut self, id: AssetId, file: &Path) -> std::io::Result<ContentHash>;
    pub fn save_index(&self);
}
```

**Tests.**
- `euc_asset_db`: `extracted_metadata_is_cached_until_its_source_changes` (a touched, an edited, a
  retagged, a re-imported and a just-written source; in one session, across a rename and a refresh;
  metadata from unknown bytes is not saved).
- `euc_asset_pipeline`, `tests/fresh_search.rs`: `asset_search_finds_what_another_process_cooked`,
  which cooks with the `eucalyptus-cook` binary and searches from the test's process.

**Settings.** none.

**Done when.** `cargo test -p euc_asset_db -p euc_asset_pipeline --features
euc_asset_pipeline/tools`; `cargo test -p euc_engine_mcp_client --test catalogue`;
`cargo test -p euc_verify --test doc_freshness --test surface_contract`.

**Review.** No metadata outlives the bytes it came from; a read-only open writes nothing; nothing
extracted goes into a `.meta`.

**Built (review).** As above.

Provisional on: ADB-11 and ADB-12 (both `review`).

Choices made here, and why:
- **Metadata goes as soon as the hash changes, in memory too.** Before, a source whose cook failed
  kept the numbers of its old bytes. The cook sets them again.
- **Only a whole cook saves.** A hot reload does not, since saving walks every record; its metadata
  is dropped at the next open and comes back with the next cook.
- **Every reader has the metadata, not only search.** `asset_get` shows it, and `asset_validate` now
  checks budget classes on a folder opened fresh.

Still open:
- A read-only open hashes a source that changed since the last cook, each time, until a database
  opened for writing saves what it found.
- Sub-asset records are not in the cache, so a fresh open finds a glTF by its counts and not its
  parts.
- A rename made with no database open drops the metadata until the next cook.
- Metadata that depends on another file (a glTF's `.bin`) is tied to the source's own bytes only.

**Spec.** [Index layout](../../modules/assets/asset-database.md#index-layout); ADB-11.

### ADB-16 Never write over an unread sidecar

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ADB-12 | review |

**Goal.** A `.meta` holds the id every other file knows its source by. No write replaces one the
database has not read, and nobody has to find out from a broken reference that one was not read.

**Scope.** Filed by `reviews/p5/batch3-ruling.md` (point 7). `ensure_source`, `record_write` and
`WriteTxn::create` adopt an existing `.meta` that has no record, or refuse with its path if it does
not parse. A cook names every such file. Sidecar edits below the storm threshold reach the database.

**Read first.** `AssetDb::refresh_paths` (`src/db/refresh.rs`), `ensure_source`, `record_write` and
`WriteTxn` in `src/db.rs`; `ContentWatch::poll_db` and `HotReload::poll`; `Cooker::register_sources`
and `generate::run`; `reviews/p5/batch3-ruling.md` point 7.

**API.**

```rust
impl AssetDb {
    /// The source at `path` has a `.meta` on disk and no record made from one.
    pub fn has_unread_sidecar(&self, path: &str) -> bool;
    /// The database holds what the `.meta` of `path` says now.
    pub fn sidecar_is_current(&self, path: &str) -> bool;
    /// Takes the unread sidecars of `paths` in, in one refresh; gives those it could not, and why.
    pub fn adopt_sidecars(&mut self, paths: &[String]) -> BTreeMap<String, AssetDbError>;
}
// AssetDbError::SidecarUnread { path, reason }: a write refused, naming the `.meta`.
pub struct RegisteredSources { pub ids: Vec<AssetId>, pub unread: Vec<String> }
// Cooker::register_sources returns it; CookReport gains `unread: Vec<String>`, part of `errors()`.
```

**Change.**
- `src/db/adopt.rs`: the three calls above. A sidecar in a folder no open enters (hidden, `target`,
  linked inside the content) is read on its own, since a refresh passes it over.
- `ensure_source` and `record_write` adopt first. `WriteTxn::create` adopts at once and returns the
  sidecar's id; the commit adds the new tags and provenance to it, and the description and budget
  where it has none. A `.meta` that cannot be read refuses the whole transaction. A move to a path
  with an unread `.meta` is refused too. A source-list import adopts its files first.
- `Cooker::register_sources` takes in every `.meta` that arrived since the open, in one refresh, and
  returns the unreadable ones. A development cook goes on and lists them as errors, a packaged cook
  is refused, and `validate` and `double-cook` print them. Source generation adopts its outputs'
  sidecars before it checks for hand edits, and writes nothing while one cannot be read.
- `ContentWatch::poll_db` sends sidecars that differ from their records to a refresh at any poll
  size; the database's own writes are told apart by content and cost no refresh.

**Tests.** `euc_asset_db`: `writes_adopt_a_sidecar_that_arrived_after_the_open`,
`writes_refuse_a_sidecar_that_does_not_parse`, `a_sidecar_outside_the_scan_keeps_its_id`.
`euc_asset_pipeline`: `a_cook_names_every_unread_sidecar_and_writes_over_none`,
`a_small_sidecar_edit_reaches_the_database`, `an_unread_sidecar_of_an_output_is_taken_in_or_refused`;
`a_storm_goes_to_one_refresh` now expects the lone sidecar edit to arrive at once.

**Done when.**
- `cargo test -p euc_asset_db -p euc_asset_pipeline`.
- `cargo test --release -p euc_asset_db --test branch_switch -- --ignored --nocapture
  --test-threads=1`: neither row moves.

**Review.** No path writes a `.meta` whose bytes the database has not read; every refusal names the
`.meta`; a small poll with only the database's own writes makes no refresh.

**Built (review).** As above.

Provisional on: ADB-12 (`review`).

Choices made here, and why:
- **A development cook goes on without the file.** It was cooked before under a new id that broke
  every reference to it, so an error for that file alone says more and costs nothing else.
- **A buffer or image with an unreadable `.meta` does not fail the source that reads it.** Its bytes
  were read; only its id is missing. The source gets a warning and the file is an error of its own.
- **A sidecar that stops parsing drops its record at any poll size**, as an open and a storm do.
  Hot reload reports the `.meta` itself, since no source changed.
- **`register_sources` returns a struct.** Leaving the files out of the old list without a word would
  have hidden them from its callers.

Still open:
- A `.meta` whose record the database does hold is not read again before a write. An outside edit
  the watcher has not delivered yet, or one made where nothing watches, is still written over by
  `set_tags`, `append_provenance` and the other changes to that asset: ADB-17 (review).
- A sidecar edit reaches the database and does not cook its source again, so new importer settings
  wait for the next cook, as they do after a storm: ADB-17 (review).
- An asset that lost its record to a conflict comes back when the `.meta` parses, without its
  sub-assets and cooked entries until the next cook.

**Spec.** [Sources of truth](../../modules/assets/asset-database.md#sources-of-truth); ADB-12.

### ADB-17 Outside sidecar edits are kept and cooked

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ADB-16 | review |

**Goal.** A person, a merge or another process can edit a `.meta` while a database is open. No write
loses that edit, and new importer settings show without anyone touching the source.

**Scope.** Filed by `reviews/p5/batch4-ruling.md` (point 2). Before it replaces a `.meta`, a commit
compares the file with what the record holds. If it differs, the commit takes the edit in and
applies its change on top, or refuses if the file does not parse. A sidecar edit that changes
importer settings cooks its source again; the database's own writes do not.

**Read first.** `src/db/adopt.rs`, `WriteTxn::commit` and `record_write` in `src/db.rs`,
`apply_meta` in `src/db/refresh.rs`; `ContentWatch::poll_db`, `HotReload::poll`,
`Cooker::register_sources` and `generate::run`; ADB-16's `Built`.

**API.**

```rust
impl AssetDb {
    /// Sources whose outside sidecar edits ask for another import, since the last call.
    pub fn take_reimports(&mut self) -> Vec<AssetId>;
}
// adopt_sidecars also takes in the edited sidecars of sources that have a record.
// AssetDbError::SidecarUnread is also a commit's refusal for a `.meta` that names another asset.
```

**Change.**
- `src/db/adopt.rs`: one comparison of a record with its `.meta`. It compares the file with the text
  the database would write and parses it only when they differ. `sidecar_is_current`,
  `adopt_sidecars` and `take_edits`, which a commit calls before it stages anything, share it.
- `WriteTxn::commit` takes in the edits of every asset it changes, moves or deletes, then stages.
  It refuses with nothing written when one does not parse, is a link, or has another id; in the
  last case the database takes the new asset in. `record_write` does the same by path first, so it
  sees the provenance the file has now. A source-list import and source generation get it through
  `adopt_sidecars`.
- `apply_meta` notes a record whose importer, version or settings changed, a refresh notes a path
  whose sidecar names another asset, and `take_reimports` gives both. The importer of a record
  dropped by a conflict is remembered, so a conflict mended with other settings counts.
- `HotReload::poll` cooks those sources and what depends on them, unless a change in the same poll
  did, and reports each under its `.meta`'s path.
- `Cooker::register_sources` compares every sidecar, so a cook in a process that watches nothing
  uses the edited settings.

**Tests.** `euc_asset_db`: `a_commit_keeps_what_was_edited_outside`,
`a_commit_refuses_a_sidecar_it_cannot_apply_to`, `an_edit_is_not_taken_in_through_a_link`,
`only_outside_importer_edits_ask_for_a_reimport`. `euc_asset_pipeline`:
`a_sidecar_edit_of_import_settings_cooks_the_source_again`,
`an_edited_sidecar_of_an_output_is_taken_in_or_refused`.

**Done when.** `cargo test -p euc_asset_db -p euc_asset_pipeline`.

**Review.** Every path that replaces or removes a `.meta` compares it first; a poll that finds only
the database's own writes cooks nothing; ADB-16's tests are unchanged.

**Built (review).** As above.

Provisional on: ADB-16 (`review`).

Choices made here, and why:
- **The last writer wins a field, not the file.** `set_tags` replaces tags edited outside, because
  the caller asked for those tags; everything else in the file stays.
- **A `.meta` that is gone is written again**, as before: there is no edit to lose.
- **A changed id refuses the commit.** The caller chose its change for another asset. The next call
  finds the new one by path.
- **A refused commit keeps the record**, so the same call works once the file is mended. A refresh,
  a cook and `record_write` drop the record of a file that does not parse, as ADB-16 decided.
- **A delete is refused too** when the `.meta` does not parse, since it would remove a file nobody
  has read.
- **`create` sorts its tags in the record**, as the file has them. Unsorted ones made the database's
  own write look like an outside edit.

**Measured.** No bench covers a commit. Once, in release, on the shared 4-core container with other
builds running: comparing 10,000 sidecars took 90 to 154 ms, about 9 to 15 µs each. One commit of
10,000 changed assets on a memory file system took 401 to 643 ms, against 323 to 563 ms before. On
the container's disk the same commit took 0.6 to 24 s with and without the change, so the
comparison is lost in the noise there.

Still open:
- A commit compares its files once, at its start. An edit made while it is writing is written over:
  ADB-18 (review).
- A source renamed or removed outside with its `.meta` keeps its record until a refresh; a change to
  it before then writes a `.meta` at the old path, as it did before.
- A cook leaves the reimports it covered for the next hot reload poll, which cooks them again from
  the derived-data cache.

**Spec.** [Sources of truth](../../modules/assets/asset-database.md#sources-of-truth); ADB-16.

### ADB-18 Sidecar commits closed to late and unknown edits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ADB-17 | review |

**Goal.** Filed by `reviews/p5/batch5-ruling.md`. A `.meta` with a field the database does not know
is refused by the field's name, not read and lost at the next write. A commit writes its temporary
files first, compares every `.meta` again, then renames. `HotReload::poll` keeps the reimports it did
not finish when one fails. The spec says that comments in a `.meta` are not kept.

**Change.** `euc_asset_db`: `src/meta.rs`, `src/record.rs`, `src/provenance.rs` (the file's types refuse
unknown fields), `src/db.rs` (the commit), `src/db/adopt.rs`. `euc_asset_pipeline`:
`src/hot_reload.rs`.

**API.** `AssetDb::keep_reimports(ids)` gives back what `take_reimports` took and nobody finished.

**Steps.**
1. Every type of a `.meta` refuses a field it does not know, naming it. A newer `format` still says
   that it is newer, and an importer's own settings stay free, since the importer checks them.
2. A commit writes every file under a temporary name, compares each `.meta` with the record again,
   then renames. An edit found by the second comparison starts the commit over from the edited file,
   four times at most; a commit that never gets through writes nothing and says so.
3. Temporary files, and folders made for them, are removed when a commit is refused.
4. `HotReload::poll` gives every reimport back when the poll fails, so the next poll cooks them.

**Tests.** `a_sidecar_with_an_unknown_field_is_refused_by_its_name`,
`an_edit_during_a_commit_is_kept`, `a_commit_refused_during_its_writes_leaves_nothing_behind`;
`euc_asset_pipeline`: `a_failed_poll_keeps_the_reimports_it_did_not_finish`.

**Settings.** None.

**Done when.** `cargo test -p euc_asset_db -p euc_asset_pipeline`.

**Built (review).** As above. Provisional on: ADB-17 (`review`).

Choices made here, and why:
- **A behaviour change: a `.meta` with a misspelled field that loaded before is now refused**, like one
  that does not parse. Nothing is lost by it: the file stays as it is and the error names the field.
- **A second edit starts over, it does not refuse.** The first comparison already takes an edit in and
  puts the change on top; a later edit is no different.
- **All the reimports go back, not only the failed one.** The ones that did cook are read from the
  derived-data cache the next time.

Still open:
- Between the second comparison and the renames is still a gap, now with no write in it.
- A failed poll loses the plain source changes it had seen, as before; the next edit or a refresh finds
  them.
- `xtask ci` was not run for this WP alone.

**Spec.** [Sources of truth](../../modules/assets/asset-database.md#sources-of-truth); ADB-17.

## Module rules for implementers

1. Asset ids never change once written; moves leave redirects.
2. Only a person approves generated or third-party bytes.
3. A release cook refuses unapproved or unlicensed content; nothing weakens that rule.
4. Output that people diff (sidecars, credits, registries) is sorted and stable.
