# Asset database build spec (`euc_asset_db`)

| | |
|---|---|
| Module spec | [assets/asset-database.md](../../modules/assets/asset-database.md) |
| Crates | `euc_asset_db` (L1); `euc_asset_db_index` is specified, not built |
| Level now | v1 |
| Next level | index cache, placeholders and agent surface (M1), runtime registry (P3a), generated content at scale (P4) |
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
- **Missing:** placeholders by asset id, semantic search, the rest of the agent surface (moves, merges, redirects, closure, licence report, schema). `credits.rs` and
  `eucalyptus-cook provenance credits` write `CREDITS.md` from the database (ADB-04, done).
  Settings: 4 keys, 2 live.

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
| P4 | M | ADB-02 | todo |

**Scope.** Provenance and approval for thousands of generated assets per batch: batch approval by
task, duplicate detection by content hash, budget profiles for props and foliage.

**Spec.** [Evolution path](../../modules/assets/asset-database.md#evolution-path) v1 → v2.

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
| P4m | S | ADB-05 | todo |

**Goal.** Off the P3b → P4 gate. Filed by the ADB-05 done ruling (`reviews/done-sweep/batch18-ruling-b.md` B4), for the binding
review's recheck follow-ups: a nightly `cargo fuzz` target on `RuntimeRegistry::from_bytes` (the spec's
test table); a `bench_mreg_resolve` baseline in `verify/baselines/` (about 200 ns measured against a
100 ns target, inside the 300 ns limit); a test of `Content::read_id`'s "in another package" path
(`content.rs`:321); a test that cooks twice and compares the `.mreg`; and a design for layering the
registries of several packages, patches and DLC at mount, which the spec leaves open (designed here,
decided by a person).

**Tests.** As listed.

**Spec.** [asset-database.md](../../modules/assets/asset-database.md) (runtime registry).

## Module rules for implementers

1. Asset ids never change once written; moves leave redirects.
2. Only a person approves generated or third-party bytes.
3. A release cook refuses unapproved or unlicensed content; nothing weakens that rule.
4. Output that people diff (sidecars, credits, registries) is sorted and stable.
