# Asset database build spec (`euc_asset_db`)

| | |
|---|---|
| Module spec | [assets/asset-database.md](../../modules/assets/asset-database.md) |
| Crates | `euc_asset_db` (L1); `euc_asset_db_index` is specified, not built |
| Level now | v1 |
| Next level | index cache, placeholders and agent surface (M1), runtime registry (P3a), generated content at scale (P4, review) |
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
- **Missing:** placeholders by asset id, semantic search, the rest of the agent surface (moves, merges, redirects, closure, licence report, schema). `credits.rs` and
  `eucalyptus-cook provenance credits` write `CREDITS.md` from the database (ADB-04, done).
  Settings: 5 keys, 3 live.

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
| P5 | L | ADB-06 | todo |

**Scope.** Asset-aware tokenizer, incremental strongly connected components, branch-switch fast path,
Eytzinger `.mreg`, 5M-asset budgets.

**Spec.** [Evolution path](../../modules/assets/asset-database.md#evolution-path) v2.

### ADB-08 v3 shared index and signed attestations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | ADB-07 | todo |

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

## Module rules for implementers

1. Asset ids never change once written; moves leave redirects.
2. Only a person approves generated or third-party bytes.
3. A release cook refuses unapproved or unlicensed content; nothing weakens that rule.
4. Output that people diff (sidecars, credits, registries) is sorted and stable.
