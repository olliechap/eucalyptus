# Asset database (`euc_asset_db`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | assets |
| Layer | L1 Data |
| Crate(s) | `euc_asset_db` (identity, records, graph, query; runtime-safe subset), `euc_asset_db_index` (feature `tools`: persistent index, structured and full-text search) |
| Depends on | [memory](../core/memory.md), [math](../core/math.md), [reflection](../core/reflection.md), [platform](../core/platform.md), [runtime-kernel](../core/runtime-kernel.md), [diagnostics](../core/diagnostics.md) |
| Used by | [asset-pipeline](asset-pipeline.md), [io-streaming](io-streaming.md), every L2+ module that references assets, collaboration (studio), [replication](../networking/replication.md) (`AssetId`, `ContentHash` in replicated references), [engine-mcp](../ai-tooling/engine-mcp.md) (`asset.*` search for agents and harnesses), [agent-orchestration](../ai-tooling/agent-orchestration.md) (task-board review of agent-made and harness-made assets), editor-shell (studio) content browser |
| Phase first needed | P1 (stub: `AssetId` by path), v1 by P2, v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** UUIDv7 ids in `.meta` sidecars next to each source, written atomically, with duplicate ids repaired on open and orphans reported. Sub-asset ids derive from the parent and a sub-path, by node name or stable index (`assetdb.sub_asset_id_policy`). Moves keep ids and leave redirects. Hard, soft and build edges with cycle checks, dependents and closures. Structured provenance (human, agent, generated, third-party) with SPDX licences, and approval of generated or third-party bytes by one person. A game's source list of downloaded files (`SourceList`, `content/assets.json`) imports as `ThirdParty` entries, after each file's size and SHA-256 are checked against the list, with the licence name mapped to SPDX, the author as attribution, the source page and its site, and the list's date as the entry time, so a second import writes nothing. `check_source_list` reports every place the database and the list disagree. `eucalyptus-cook provenance import|check|agent` runs the import, the check, and records an agent's bytes. Queries with filters and paging, and BM25 text search. Validation rules for missing dependencies, hard cycles, provenance, licences, generated approval, third-party provenance (`provenance.third_party`: a source URL and an SPDX licence, and a person's approval of the current bytes before `PreShip`), consent, budget profiles and dev-only references, run on save, import, cook and ship. Budget profiles select assets by type and by content path prefix (`paths`). A release cook is refused while a generated or third-party asset is unapproved or a source has no licence for its current bytes. When a person marks a task done on the task board, `euc_agents` approves the task's batch under their name: the generated entries that name the task and the generated or third-party sources in its write set or accepted file decisions, leaving out files they rejected. The P2 game's content held its provenance in `.meta` sidecars until the game was removed in October 2026: 125 third-party files from its source list (CC0-1.0, the display font OFL-1.1) and 13 data files the game's agent wrote (CC0-1.0, each naming the commit that wrote it), with budget profiles for the player character, the crowd, props, textures, icons, sounds, the course scene and the game's data in `assetdb/budget_profiles.ron`. A test keeps the sidecars and `assets.json` in agreement. `ContentHash` is blake3. The legacy path ids, `set_dependencies` and `validate` still work.

Built-in placeholders are made in code (`euc_asset_pipeline::placeholder`): a magenta checker texture, a magenta unit box scene and a 10 ms click. `Content` hands one out, with a logged warning, for a texture, scene or sound that is missing or does not load when it reads a content folder (development), and fails as before for a package (`Content::set_placeholders` overrides either). A development cook warns about a reference to a file that is not there; playtest and release cooks refuse it (ADB-03, done).

**Done (generated credits, ADB-04, done).** `credits` lists every source asset with a third-party entry anywhere in its provenance once, from the entry for its current bytes when that is third party, else from the latest third-party entry with the asset marked adapted (a person's or an agent's edit of downloaded content still owes the credit), with the author (the entry's attribution, else the source's vendor), licence and source page, sorted by author ignoring case, then its spelling, then path; `credits_markdown` writes it as a section per author, authors that differ only by case sharing one, with `|` escaped and control characters (CR, LF) replaced in every cell. `eucalyptus-cook provenance credits` writes a game's `CREDITS.md` at its project root (`--out` for elsewhere), so the file is no longer written by hand.

**Done (index cache, ADB-01).** `AssetDb::open` keeps each `.meta` file's size, modification time and parsed contents in `.eucalyptus/assetdb/index.bin` under the content root (a magic word, a format version and the blake3 hash of the body, which lists the sidecars as RON text, each with its path and stamp). The next open still walks the folders but reads only the sidecars that are new or whose size or time changed; one changed in the same clock tick as the cache was written is read again too. A missing, cut, altered or old-version cache is ignored and written again, so the `.meta` files stay the source of truth. `AssetDb::open_stats` says how many sidecars came from the cache. A property test compares cached opens with full rebuilds over random retags, deletes and additions. `assetdb.record_cache_mb` is still not read: this cache is on disk, not a record cache in memory. `.eucalyptus/` folders are git-ignored at any depth. `AssetDb::open_read_only` opens a folder for a query that must not change the project (AGENT-14's `tasks_get`): it reads the cache but writes neither it nor a `.meta`, and a duplicate id gets a fresh id in memory only.

**Done (agent surface, ADB-02).** The engine MCP server's `asset` namespace reads the database of a content folder: `asset_get` (a record by id or path), `asset_query` (the `AssetQuery` filters, paged), `asset_search` (BM25), `asset_dependencies` and `asset_dependents` (nodes and edges to a depth, by edge kind) and `asset_provenance`, all with `asset.read`, beside the earlier `asset_validate`. Each read tool opens the database read-only and changes nothing in the project (APIPE-27, done). `asset_record_write` (`asset.write`) hashes a file an agent wrote and records it through `AssetDb::record_write`: an `Origin::Agent` entry with the caller's client, run and task, on a new record and `.meta` when the file has none. Bytes already recorded add nothing, and no tool approves: approval stays a person's action on the task board.

**Done (runtime registry, ADB-05, done).** `RegistryWriter` writes the `.mreg` layout under [Data formats](#data-formats-and-schemas): sorted entries (id, type index, flags, package hint), id redirects, a package table of the `.mpak` build ids the entries live in, a sorted type-name table and a blake3 trailer, so the same entries always give the same bytes in any insertion order. `RegistryWriter::package` lists a package and returns its hint. `RuntimeRegistry::from_bytes` (and `open`) checks every rule listed there before it answers, so a cut, altered or inconsistent file is refused, never read; `resolve` follows redirects and binary-searches the ids, `type_of` names the type, and `packages` and `package_index` read the package table. Engine crates forbid `unsafe`, so the file is read into memory rather than mapped; it keeps 28 B per asset (the ids in an array of their own). A release or playtest cook writes `content.mreg` beside `content.mpak` with every packed artifact (`EntryFlags::SUB_ASSET` for a sub-asset) and the package's build id, which now hashes each artifact's id and type as well as its bytes; packaging already ships `.mreg` files, and `CookReport::registry` names it. `Content` opened on such a package refuses a registry that does not list the package's build id (a registry from another cook), and resolves and reads an asset by id (`Content::resolve`, `Content::read_id`) with no path lookup, refusing an entry in another package. A content folder is read by path, and the database's path redirects stay in the project: the registry's redirects are id to id, for merges, which nothing writes yet, and how the registries of several packages, patches and DLC layer at mount is open. Tests: a golden `tests/golden/fixture.mreg` (432 B, one package), `resolve_by_id` with a two-hop redirect, writer refusals, reader refusals behind a valid hash (hint out of range, a package twice, entries with no package, an unused type), the same bytes from shuffled insertion, every cut and single-byte change of the golden refused plus 2,000 rounds of noise without a panic, and a cook whose registry matches its package, with a stale registry refused. `bench_mreg_resolve` (100,000 random ids) measured about 200 ns per resolve on the shared build container, over the 100 ns target and under the 300 ns hard limit; its baseline row is in `verify/baselines/reference/euc_asset_db.json`, waiting on reference-runner samples (ADB-09), and a faster lookup at scale is ADB-14.

**Done (`.mreg` follow-ups, ADB-09, done).** `engine/fuzz` has a `mreg_from_bytes` target (as given and with the trailer resealed). Tests cover `read_id` refusing an id another package holds and a second cook writing the same `.mreg`. Layering several registries at mount is designed under Runtime registry, Open for a person. `bench_mreg_resolve` samples on the reference runner are still to record.

**Done (generated props and foliage at volume, ADB-06, done).** `AssetDb::refresh_source_hashes` sets every source record's `source_hash` from its file, reading and hashing only files whose size or modification time changed since the source-hash cache (`.eucalyptus/assetdb/sources.bin`, the index cache's header rules, written by a writing open only) or that changed in the same clock tick as it; it returns `HashStats`. The task board's batch approval uses it, so collecting a task's batch of thousands twice reads each unchanged file once. The database keeps source records by hash: `duplicates` lists groups of two or more sources with the same bytes (empty files left out), ids in order so the oldest UUIDv7 id is the one kept, and `same_bytes` names an asset's copies. The `content.duplicate` rule (every trigger) reports each copy, naming the one kept, at `assetdb.duplicate_severity` (`warning` by default; `error` stops a cook), and the `asset_duplicates` tool (`asset.read`, read-only) lists the groups. `builtin_budget_profiles` gives the engine's classes for generated content, `prop.small`, `prop.medium`, `prop.large`, `foliage.tree`, `foliage.bush`, `foliage.rock` and `foliage.ground_cover` (triangles, vertices and texture size, at warning severity); an asset whose `.meta` names one is checked against it when the project's `budget_profiles.ron` has no profile of that name, and a project profile of the same name replaces it. A write transaction that creates thousands of records no longer looks each one up in a list. `tests/generated_at_volume.rs` runs a 5,000-source generated batch through one create transaction, hashing (5,000 hashed, then 5,000 from the cache, then one changed file), 50 duplicate groups, the budget classes and one approval transaction. Not done: merging duplicates (`asset.merge`), duplicates by perceptual hash (v3), and an approval that holds the exact batch a person reviewed when files change between review and approval.

**Done (`AssetId` reflected, REPL-01, done).** `AssetId` implements `Reflect` by hand as its UUID text (`Value::Str`), the form `.meta` files write, so a reflected component can hold one (replication's `NetReplicate::template`). Text that is not an id is refused.

**Done (procedural provenance, PROC-22, done).** `Origin::Procedural` names the graph hash a bake was keyed on, the output pin and node type that wrote the file, and the bake step and its version, each defaulting to empty so older `.meta` files read. The asset pipeline's source generators record each baked file's bytes through `record_write`; like human and agent entries, procedural entries need no approval (their inputs, the graph and the bake and override files, carry their own).

**Done (atomic writes never follow a link, IO-15, done).** `write_atomic`, which writes `.meta` sidecars and generated sources, creates its temporary file new (`create_new`: `O_EXCL` on POSIX, `CREATE_NEW` on Windows, either of which refuses an existing link) under an unpredictable name beside the target, taking another name when one is taken, so a link planted at a temporary name is never written through; the rename replaces a link at the target itself, never what it points at.

**Done (writes stay inside the content folder, ADB-10, done).** Every `.meta` write, every move a commit makes (its source, the source's old sidecar and the new path), every sidecar a commit removes, and the index caches go through `content_write_target`: every part below the content folder must be a plain name (no `..`, which below a folder that does not exist yet would otherwise pass), the nearest folder on the way that exists must resolve inside the content folder, and the target may not be a link, live or dangling. A commit also refuses a created or moved path that is not a plain content-relative path before it stages anything. Terrain source tiles (`euc_terrain_cook`'s `write_source_dir`) are checked against their source folder the same way and written through `write_atomic`. A commit checks all its paths before it touches any, so a refusal (`AssetDbError::WriteRefused`) changes nothing on disk; a cache that would be refused is left out. Source generation (`euc_asset_pipeline`) checks through the same function. The check and the write are separate steps: a folder swapped for a link between them, by someone who can already write in the content folder, is still written through (that needs `openat` with `O_NOFOLLOW`, which the standard library does not offer portably).

**Done (cycle upkeep and 5M graph and registry budgets, ADB-07, done).** The dependency graph keeps its cook cycles (Hard and Build edges) up to date as edges change: `DependencyGraph::cook_cycles` and `on_cook_cycle` answer without a pass over the graph, and `begin_batch` and `end_batch` (which returns `CycleUpkeep`) group changes. One step of upkeep runs Tarjan only over the members of stored cycles that hold a changed asset and the assets on a cycle through an added edge (found by walking the dependents of its source and the dependencies of its target in lockstep); a batch that changes more than `FULL_PASS_MIN` (4,096) assets, or an eighth of the graph, runs a full pass, with the same result. Cycles are keyed by their smallest id with sorted members, so the result never depends on edit order or batch size; `cycles(mask)` stays the full pass and is the oracle in the tests. An open batches every sidecar's edges and ends with one full pass, a commit batches its edge changes, and `deps.hard_cycle` reads the stored cycles, so a save no longer costs a pass over the whole graph. The seeded corpus generator (What to build item 21; `tests/support/corpus.rs`) makes a graph and an `.mreg` of any size with planted cycles; 50,000-asset tests run in every CI, and six 5M-asset benches (`#[ignore]`d) run in `gate.perf`. Measured on the shared 4-core container (`ci-logs/adb07/adb07-benches.log`): one edit with upkeep 0.0034 ms, a 1,000-asset batch 5.1 ms, the dependents of a 10,000-referrer texture 0.058 ms, a registry open and check at 5M 153 ms. `bench_mreg_resolve_5m` measured about 440 ns with binary search on the shared container, over the 300 ns hard limit; ADB-14. `bench_cell_closure` measured 17 to 19.4 ms, over its 15 ms target and inside its 50 ms limit; ADB-13. An Eytzinger order in memory was tried and was slower at 5M, so the registry still binary-searches and the `.mreg` layout is unchanged. The six budget rows are provisional first guesses waiting on reference-runner samples (VER-20).

**Built (asset-aware tokenizer and fuzzy search, ADB-11, review).** The tokenizer splits an acronym before a capitalised word (`HDRSky` is `hdr`, `sky`) and letters from digits while keeping the joined form (`lod0` is `lod0`, `lod`, `0`), and keeps sizes and units (`2048px`, `4k`, `1024x1024`, `10m`) and a file's extension as one word each. A query word of letters and digits matches whole, or as its runs with a lower score. Extracted metadata is indexed with the rest of a record's text: a texture's size, triangle, vertex and bone counts, lengths in seconds, text values and flags. `AssetDb::search_fuzzy` finds the names nearest a text with a trigram index over asset names, for the command palette: it forgives typos, missing separators and word order. Both indexes are in-house (no `tantivy`; reviews/p5/parallel-batching-ruling.md) and share one slot-ordered inverted index, updated with each write rather than in batches. Two sets of 500 labelled queries over generated names hold each kind of query at nDCG@10 of 0.8 or more; the labels come from how the names were made, not from a person. `bench_search_text` on 1,000,000 records measured 3.7 ms on the shared container (15 ms target, 50 ms hard limit; 53.9 ms before), waiting on reference-runner samples (VER-20).

**Built (branch switch, ADB-12, review).** `AssetDb::refresh_paths` updates an open database from a list of changed paths (sources or `.meta` files), made by the project's version control or a watcher. It reads only the listed sidecars and sources, with no folder walk, settles renames and copied ids as an open does, brings the cook cycles up to date in one batch and writes both caches once; the result is what a fresh open and `refresh_source_hashes` give, except that the edges, sub-assets and cooked entries the pipeline made for an asset stay with it. It returns `RefreshStats`. `ContentWatch::poll_db` hands a poll of more changes than `assetdb.watch_storm_paths` (5,000) to one refresh, sidecars included, and `HotReload` uses it; a smaller poll is handled one change at a time, after one refresh of the changed sidecars (ADB-16) and of the files that came with a `.meta` and have no record, so they keep their ids. A `.meta` that does not parse is reported for its file and never written over. Tests compare refreshed databases and their cache files with fresh opens. In a folder of 100,000 assets on the shared container, 1,000 changed paths took about 0.3 s (`bench_incremental_1k`, 1 s target) and 10,000 about 1 s (`bench_branch_switch`, 10 s hard limit), waiting on reference-runner samples (VER-20). Nothing in this repository calls it with a version-control list yet.

**Built (extracted metadata in the index cache, ADB-15, review).** The index cache keeps the metadata a cook extracted from each source, with the hash of the bytes it came from and the source's size and time while it had them. An open puts it back in the records and the text index while the source still has those bytes, hashing the source only when its size or time differ and the source-hash cache does not know it, and drops it when the hash, the id or the importer changed. `AssetDb::save_index` writes the cache again after a cook (`Cooker::cook` calls it), so `asset_search` finds `2048px`, `asset_get` shows the numbers and `asset_validate` checks budget classes in a process that has cooked nothing. Recording another source hash drops the old bytes' metadata at once. A hot reload does not save, and sub-asset records are not cached.

**Built (no write over an unread sidecar, ADB-16, review).** A `.meta` that is on disk and has no record (it arrived after the open, or does not parse) is never written over. `ensure_source`, `record_write`, `WriteTxn::create` and a source-list import take it in first, keeping its id, or refuse with `AssetDbError::SidecarUnread`, which names it. `AssetDb::adopt_sidecars` does so for many paths in one refresh. A cook takes in every sidecar that arrived since the open and names each one it cannot read, whatever the file's format: a development cook leaves those files out and reports them as errors, and a packaged cook refuses. A sidecar edit reaches the database at any poll size.

**Built (outside sidecar edits, ADB-17, review).** A commit compares the `.meta` of every asset it changes, moves or deletes with the record. One edited outside since the database read it is taken in first and the change goes on top, so the rest of the edit stays. The commit refuses with `AssetDbError::SidecarUnread`, writing nothing, when the file does not parse or now names another asset. `record_write`, a source-list import and source generation do the same through `AssetDb::adopt_sidecars`. `AssetDb::take_reimports` lists the sources whose importer or import settings an outside edit changed, or whose `.meta` now names another asset; `HotReload` cooks them and what depends on them again, and the database's own writes add none. A cook compares every sidecar too, so it uses edited settings in a process that watches nothing. The comparison took about 9 to 15 µs a file on the shared container.

**Built (late and unknown sidecar edits, ADB-18, review).** A `.meta` with a field the database does not know is refused by the field's name instead of losing it at the next write; importer settings keep their own names. A commit writes its files under temporary names, compares every `.meta` with its record again and only then renames, so an edit made while it writes is taken in and the commit starts over, four times at most. A refused commit leaves no file behind. `AssetDb::keep_reimports` gives reimports back, and `HotReload::poll` does so when it fails.

**Still to do.** Placeholders looked up through the database (by asset id rather than by content path), a placeholder plane and bark, semantic search, and the agent surface's `asset.create`, `asset.move`, `asset.set_tags`, `asset.merge`, `asset.fix_redirects`, `asset.closure`, `asset.licence_report` and `asset.schema`. No third-party batch in the repository waits for approval now.

## Purpose and scope

The asset database is the engine's catalogue of content. It answers four questions for every
piece of content in a project: **what is it** (stable identity, type, metadata), **what does it
depend on and what depends on it** (dependency graph), **where did it come from and may we ship
it** (provenance, licence, validation), and **how do I find it** (structured, tag and full-text search,
for humans in the content browser and for agents through the agent surface).

At flagship scale a project holds millions of source assets touched by hundreds of humans and
agents at once. Paths change, files move between folders, harnesses make assets outside the
engine and remake them weeks later. Identity therefore never depends on paths: every asset has a GUID
(`AssetId`) that survives renames, and every byte blob has a `ContentHash` (blake3) that changes
whenever content changes. Everything else in the engine (cooking, streaming, replication of asset
references, undo, collaboration) keys off those two values.

**In scope**

- Stable identity: `AssetId` (128-bit GUID) for logical assets and sub-assets; `ContentHash` (blake3-256) for source and cooked bytes.
- `AssetRecord`: type, display name, current source path, source hash, per-target cooked hashes, tags, custom metadata, validation state, provenance, VCS state.
- Sidecar metadata files (`.meta`) as the version-controlled source of truth; a rebuildable local index for fast queries.
- Dependency graph: hard (must load together) and soft (load on demand) references, reverse lookups, cycle detection, topological order for cooking.
- Typed references (`AssetRef<T>`) used in components and assets, serialised as `AssetId`.
- Redirects: path redirects after moves, ID redirects after merges/deduplication, and a cooked redirect table for runtime.
- Search: structured filters (`AssetQuery`) and full-text over names/tags/descriptions. No model runs in the engine (README D13): a natural-language request ("a rusty red pickup truck, low poly") is answered by a harness that calls `asset.search` and `asset.query` through [engine-mcp](../ai-tooling/engine-mcp.md), or is filed as a task for a harness.
- Source-control-aware state per asset (unmodified, modified, added, locked by user/agent, out of date, conflicted), fed by the VCS layer.
- Provenance: human vs agent vs harness-generated (the generating model and version as the harness reports them), prompt/task hash, licence (SPDX), consent and attribution, approver.
- Validation rules (`ValidationRule`): naming, duplicate sources by content hash, budget profiles per asset class (triangles, texture size, duration) as rule data, required licence, provenance and consent (voice and likeness), forbidden references (e.g. dev-only assets referenced from shipping content).
- Built-in placeholder assets (box and plane mesh, flat colour texture, silent clip, placeholder bark): the fallback a lookup returns for a missing or rejected asset, from P1/P2. Procedural generation keeps procedural nodes only.
- A compact runtime asset registry cooked into shipping builds (IDs, types, redirects, soft-reference resolution data).

**Out of scope (owned elsewhere)**

- Importing, processing and cooking content: [asset-pipeline](asset-pipeline.md) (it reads records and writes cooked hashes back).
- Loading bytes, packages and residency: [io-streaming](io-streaming.md) (it resolves `AssetId` to package locations).
- Real-time multi-user editing sessions, locking UI and VCS backends: collaboration (studio) (it feeds VCS state in through a trait defined here).
- Making content with models: no engine crate does this (README D13). A harness makes the files; [asset-pipeline](asset-pipeline.md) imports them with `Origin::Generated`; review is a task on the [agent-orchestration](../ai-tooling/agent-orchestration.md) task board.
- Spec, symbol and decision search for agents: [engine-mcp](../ai-tooling/engine-mcp.md) (it calls this module's asset search for assets).
- Content browser UI: editor-shell (studio) (built on this module's queries).
- Serialisation formats and schema migrations of asset payloads: [reflection](../core/reflection.md).

## What to build

1. **`AssetId` and `ContentHash` types**: `AssetId(u128)` generated as UUIDv7 (time-ordered for index locality) or derived deterministically for sub-assets (`AssetId::derive(parent, sub_path)` via blake3 keyed hash); `ContentHash([u8; 32])` blake3. Both `Copy`, `Reflect`, hex and base32 display.
2. **Sub-asset addressing**: one source file can yield many assets (a glTF with 40 meshes, 12 materials, 3 animations); sub-assets get derived IDs so re-import keeps IDs stable as long as the sub-path (node name or index policy) is stable.
3. **`AssetRecord` model**: reflected struct holding everything in "In scope"; versioned with `euc_reflect` migrations.
4. **Sidecar `.meta` files**: RON file beside each source (`truck.glb.meta`) holding the ID, import settings, tags, provenance and declared references; written atomically; merge-friendly (sorted keys, one field per line).
5. **Asset type registry**: modules register asset types (`AssetTypeDesc`: name, extensions, cooked kinds, default validation rules, reference extractor) at startup so the database stays agnostic of content semantics.
6. **Local index store** (`euc_asset_db_index`): embedded key-value store holding records, reverse-dependency index, path → ID map, tag postings; rebuilt from `.meta` files on demand; incremental update from the file watcher and VCS events.
7. **Dependency graph** (`DependencyGraph`): adjacency lists with edge kinds (`Hard`, `Soft`, `Build` for cook-time-only inputs such as a shader include), forward and reverse lookups, cycle detection (Tarjan SCC) with reportable cycles, transitive closure queries with depth limits, topological order for cook scheduling.
8. **Reference extraction**: for every asset type, a reflection walk that finds `AssetRef<T>` fields in the source or intermediate data, so dependencies are discovered, not hand-declared; declared-but-missing and present-but-undeclared references are validation errors.
9. **Redirects**: move/rename keeps the `AssetId` and records a path redirect; merging duplicates records an ID redirect (`from → to`); redirects are resolved transparently and collapsed by a "fix up redirects" maintenance command that rewrites referrers.
10. **`AssetRef<T>`**: typed handle storing an `AssetId` plus a phantom type; strong (hard) and soft variants; serialises as the ID; validated against the type registry on load.
11. **Query engine** (`AssetQuery`): filter by type, tags, path prefix, provenance, licence, validation state, VCS state, referenced-by/references, modified-since; sort and page; compiled to index scans.
12. **Full-text search**: inverted index over names, paths, tags, descriptions and extracted metadata (texture dimensions, triangle counts), with fuzzy matching for the command palette.
13. **Natural-language search through a harness**: no embeddings and no model in the engine (README D13). `asset.search` returns full-text and structured matches; a harness that wants semantic ranking runs its own model over those results, outside the engine. A request the agent cannot answer that way files a task for a harness on the task board. Descriptions and tags written at import feed the full-text index.
14. **VCS state feed**: a trait the collaboration layer implements to push per-file state (modified, locked by participant, out of date); the database maps files to assets and exposes the state in records and queries.
15. **Provenance model** (`Provenance`): origin kind, author (human user or agent role and run ID), generating model and version as the harness reports them, prompt or task hash, source URLs, licence (SPDX expression), consent records for voice/likeness, approver and approval time.
16. **Validation framework** (`ValidationRule`): rules declare scope (asset types), trigger (on save, on import, pre-cook, pre-ship), severity (info, warning, error, ship-blocker); results stored per record and surfaced in editor and agent surface. Built-in rules include `provenance.required` (every `Generated` or `Agent` entry has a task or run and a licence), `consent.required` (voice and likeness types) and `budget.profile`, whose limits per asset class are data (`BudgetProfile`). These are the one place budget and licence conformance is checked.
17. **Runtime asset registry**: a cooked, read-only, memory-mapped table (`.mreg`) with ID → type, redirects, soft-reference metadata and package hints, used by [io-streaming](io-streaming.md) in shipping builds where the full database is absent.
18. **Change events**: `AssetRecordChanged` notifications (created, moved, metadata changed, deleted, VCS state changed) for the pipeline, editor and engine-mcp.
19. **Maintenance tools**: integrity check (dangling references, orphaned `.meta`, duplicate IDs after bad merges), redirect fix-up, garbage report (unreferenced assets), licence report for a ship build.
20. **Agent surface**: search, inspect, dependency queries, provenance, validation runs, safe moves/renames with redirect creation (see Agent surface).
21. **Benchmark corpus**: a seeded synthetic project generator (10k, 1M, 5M assets with realistic dependency fan-out) used by perf gates.

## How it works

### Sources of truth

```mermaid
flowchart LR
    subgraph VCS["Version control (Git+LFS or Perforce-class)"]
        S[Source files<br/>truck.glb]
        M[Sidecar .meta<br/>id, settings, tags, provenance]
    end
    W[File watcher + VCS events<br/>via collaboration feed] --> IDX
    S --> IDX
    M --> IDX[(Local index<br/>records, paths, reverse deps,<br/>tag postings, text index)]
    IDX --> Q[AssetQuery / search API]
    IDX --> G[DependencyGraph]
    P[asset-pipeline] -->|cooked hashes, extracted refs| IDX
    Q --> E[Editor content browser]
    Q --> A[Agents via engine-mcp]
    G --> P
    IDX -->|cook step| R[Runtime registry .mreg]
    R --> IO[io-streaming in shipping builds]
```

- **Version control holds the truth.** Each source file has a `.meta` sidecar. Branching,
  merging and history therefore work for metadata exactly as for content, and two people who
  check out the same revision get the same IDs.
- **The local index is a cache.** It can be deleted and rebuilt from the working copy (full scan
  of 1M `.meta` files in ≤ 60 s using parallel kernel jobs). It is per working copy (per branch or
  agent worktree), so branch-aware behaviour comes for free.
- **Derived data never goes in `.meta`.** Cooked hashes, extracted triangle counts and thumbnails
  live only in the index and the derived-data cache, keyed by `ContentHash`, so they never cause
  merge conflicts.
- **Comments in a `.meta` are not kept.** The database writes the whole file from its record, so a
  comment lasts until the next write. A field it does not know is refused by name, not dropped: put
  notes in `tags` or beside the source.

### Identity rules

| Thing | Identity | Changes when |
|---|---|---|
| Logical asset | `AssetId` (UUIDv7 at creation) | Never (moves and renames keep it) |
| Sub-asset | `AssetId::derive(parent_id, sub_path)` | Only if the sub-path changes (import settings choose node-name or stable-index policy) |
| Source bytes | `ContentHash` of the file | Any byte change |
| Cooked artifact | `ContentHash` of the cooked bytes | Input, settings, processor version or target change |
| Duplicate after merge | ID redirect `from → to` | Explicit merge command |

Duplicate IDs (two `.meta` files claiming the same ID, usually from a copy-paste in the file
system) are detected at index time; the newer file (by VCS add time) is reassigned a fresh ID and
a warning finding is raised. Copying through the editor always assigns new IDs.

### Index layout

The index is an embedded ordered key-value store with these tables (keys big-endian so range
scans are ordered):

| Table | Key | Value |
|---|---|---|
| `records` | `AssetId` | `AssetRecord` (fast binary `euc_reflect` encoding) |
| `paths` | normalised path bytes | `AssetId` |
| `deps_fwd` | `(AssetId, EdgeKind, AssetId)` | — |
| `deps_rev` | `(AssetId, EdgeKind, AssetId)` reversed | — |
| `tags` | `(tag_id, AssetId)` | — |
| `types` | `(type_id, AssetId)` | — |
| `redirects` | `AssetId` or path | target |
| `vcs` | `AssetId` | `VcsState` |
| `validation` | `(AssetId, rule_id)` | `ValidationResult` |

The full-text index is a separate file next to the KV store,
updated in batches by a background job after record changes (search results lag writes by
≤ 2 s; structured queries are always consistent).

### Dependency graph

Edges are extracted from content, not declared by hand:

1. The asset type's reference extractor walks the reflected intermediate data (or the source via
   the importer's light "scan" mode) and collects every `AssetRef<T>` and every build input
   (shader includes, texture referenced by a material graph, LUT used by a processor).
2. Edges are tagged `Hard` (the referrer cannot function without it; io-streaming loads it with
   the referrer), `Soft` (loaded on demand; e.g. a mission references a vehicle it may spawn) or
   `Build` (only the cook needs it).
3. Forward and reverse adjacency are written in one index transaction.
4. Tarjan's SCC runs incrementally on the affected subgraph; a `Hard` cycle is a validation
   error (cooks cannot order it), `Soft` cycles are allowed.
5. Transitive queries ("everything this cell needs") use a breadth-first walk with a visited
   bitmap over dense per-session node indices, stopping at `Soft` edges unless requested.

The pipeline uses reverse dependencies for incremental re-cook (a changed texture invalidates
every material and mesh that hard-references it), and world-partition uses forward `Hard`
closures to build cell manifests.

### Search

- **Structured**: `AssetQuery` compiles to the narrowest posting list first (type or tag),
  intersects with others (sorted-ID merge), then filters by record predicates.
- **Full text**: BM25 ranking over tokenised names, paths, tags, descriptions and extracted
  metadata; trigram index over names for fuzzy command-palette matching (`search_fuzzy`).
- **Natural language**: not in the engine (README D13). A harness reads full-text and structured
  results through engine-mcp and ranks them itself. Captions a harness writes (`description`,
  tags) go in through `asset.create` or `asset.set_tags` like any other edit.

### Provenance and licence flow

```text
import (incl. harness-made files) / agent edit
        │
        ▼
Provenance written to .meta  ──►  ValidationRule "licence-required" (pre-cook)
        │                                    │
        ▼                                    ▼
index: licence postings           ship build: licence report (SPDX per asset,
                                   attribution list, blocked licences = ship-blocker)
```

Provenance is append-only per asset: every regeneration or agent edit appends an entry with the
`ContentHash` it produced, so a shipped artifact can be traced to the task, the harness-reported
model and prompt, and the approver behind each input.

### Runtime registry

Shipping builds do not contain the database. The cook step emits `.mreg`: a sorted array of
`(AssetId, type_id, flags, package_hint)` plus a redirect table, memory-mapped and searched by
binary search (or an Eytzinger layout in v2). It is the only part of this module that runs in
`game-client` and `game-server`, and it is read-only.

#### Layering registries at mount (Open; designed in ADB-09, decided by a person)

Today one registry sits beside one package, and `Content` refuses one that does not list the
package's build id. Patches (PKG-06) and DLC mounts (PKG-09) need several at once. Proposed:

- **A stack, in mount order.** The base game's registry is at the bottom, then each patch in its
  sequence, then each DLC in the order the game mounts it. Each layer keeps its own file and its
  own package table; mounting maps each layer's `package_hint` to the mounted package's index,
  so no file is rewritten at mount.
- **Lookup from the top.** `resolve(id)` searches the layers top-down and the first hit wins, so a
  patch's entry replaces the base's for the same id (its new bytes are in the patch package). A
  redirect is followed through the whole stack, so a patch can move an id whose target is in the
  base, bounded by the same hop limit as today.
- **Removals.** A patch that deletes an asset writes a tombstone entry (a new `REMOVED` flag);
  `resolve` stops there and reports not found. Without it a patch could not take an asset away.
- **Collisions.** Two DLC layers that both define an id the base does not have are refused at
  mount, naming the id and both packages, since neither is an update of the other. A patch may
  replace any id below it.
- **Cost.** A miss now searches every layer: at a handful of layers this stays inside the
  300 ns limit; past that, mount builds one merged index (ids and layer) once, at about 20 bytes
  per asset.

Alternatives: merging at cook time into one registry per shipped combination (no runtime cost,
but every DLC combination needs its own cook, and a patch must ship the whole registry), or
one registry per package with no cross-package redirects (simplest, but a patch cannot move or
remove a base asset). The recommendation is the stack, with the merged index only once more
than eight layers are mounted.

### Threading and memory

- Index writes go through one writer job (single-writer KV store); reads are lock-free snapshots
  (MVCC read transactions) usable from any kernel job.
- Bulk operations (full rescans, re-indexing, integrity checks) run as `TaskPriority::Background`
  kernel jobs and never block the editor UI.
- Memory tag `MemTag::AssetDb`; the in-memory cache of hot records is an LRU sized by the cvar
  `assetdb.record_cache_mb` (default 256 MB in editor, 0 at runtime).

## Public API sketch

Signatures only; bodies omitted. Names here are canonical for the rest of the engine.

```rust
// ---------- Identity (runtime-safe, always compiled) ----------
/// Stable logical identity of an asset. Survives moves and renames.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Reflect)]
pub struct AssetId(u128);

impl AssetId {
    pub const NONE: AssetId;
    /// New time-ordered ID (UUIDv7). Tools only; runtime never mints IDs.
    #[cfg(feature = "tools")]
    pub fn new_v7() -> AssetId;
    /// Deterministic sub-asset ID: blake3 keyed hash of parent ID and sub-path, truncated.
    pub fn derive(parent: AssetId, sub_path: &str) -> AssetId;
    pub fn to_bytes(self) -> [u8; 16];
    pub fn from_bytes(b: [u8; 16]) -> AssetId;
}

/// blake3-256 of a byte blob (source file or cooked artifact).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Reflect)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    pub fn of(bytes: &[u8]) -> ContentHash;
    pub fn hasher() -> ContentHasher; // incremental, for streamed files
}

/// Typed reference stored in components and asset data. Serialises as the AssetId.
#[derive(Reflect)]
pub struct AssetRef<T: AssetType> { id: AssetId, kind: RefKind, _t: PhantomData<fn() -> T> }

impl<T: AssetType> AssetRef<T> {
    pub fn hard(id: AssetId) -> Self;
    pub fn soft(id: AssetId) -> Self;
    pub fn id(&self) -> AssetId;
    pub fn kind(&self) -> RefKind;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Reflect)]
pub enum RefKind { Hard, Soft }

/// Implemented by every asset payload type (Mesh, Texture, Material, SoundEvent, ...).
pub trait AssetType: Reflect + Send + Sync + 'static {
    /// Stable type name, e.g. "euc.texture". Part of cooked keys; never rename casually.
    const TYPE_NAME: &'static str;
}

// ---------- Runtime registry (shipping builds) ----------
pub struct RuntimeRegistry { /* memory-mapped .mreg */ }

impl RuntimeRegistry {
    pub fn open(fs: &dyn PlatformFs, path: &str) -> Result<RuntimeRegistry, AssetDbError>;
    /// Follows redirects; returns the final ID and its entry.
    pub fn resolve(&self, id: AssetId) -> Option<RegistryEntry>;
    pub fn type_of(&self, id: AssetId) -> Option<AssetTypeId>;
}

pub struct RegistryEntry { pub id: AssetId, pub type_id: AssetTypeId, pub flags: EntryFlags, pub package_hint: u32 }

// ---------- Records (feature "tools") ----------
#[derive(Clone, Debug, Reflect)]
pub struct AssetRecord {
    pub id: AssetId,
    pub type_id: AssetTypeId,
    pub name: String,
    pub source_path: Option<AssetPath>,      // None for generated-only or sub-assets
    pub parent: Option<AssetId>,             // set for sub-assets
    pub source_hash: Option<ContentHash>,
    pub cooked: SmallVec<[CookedEntry; 4]>,  // per CookTarget, written by asset-pipeline
    pub tags: SmallVec<[TagId; 8]>,
    pub metadata: MetadataMap,               // typed extracted values (dims, tri counts, duration)
    pub description: Option<String>,         // human- or harness-written caption for search
    pub provenance: Provenance,
    pub vcs: VcsState,
    pub validation: ValidationSummary,
}

pub struct CookedEntry { pub target: CookTargetKey, pub hash: ContentHash, pub size: u64 }

/// Opaque key of a cook target; asset-pipeline owns `CookTarget` and maps it to this key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct CookTargetKey(u64);

// ---------- Provenance ----------
#[derive(Clone, Debug, Reflect)]
pub struct Provenance { pub entries: Vec<ProvenanceEntry> } // append-only

#[derive(Clone, Debug, Reflect)]
pub struct ProvenanceEntry {
    pub produced: ContentHash,
    pub origin: Origin,
    pub licence: SpdxExpr,                   // e.g. "CC0-1.0", "LicenseRef-Studio-Internal"
    pub attribution: Option<String>,
    pub consent: Option<ConsentRecordId>,    // voice/likeness consent, required by rule for those types
    pub approved_by: Option<UserId>,
    pub at_unix_ms: u64,
}

#[derive(Clone, Debug, Reflect)]
pub enum Origin {
    Human { user: UserId, tool: Option<String> },
    Agent { role: String, run: String, task: Option<String> }, // links to ChangeProvenance
    /// A harness made the file outside the engine; asset-pipeline records this on import.
    Generated { model: String, model_version: String, prompt_hash: ContentHash, backend: String, task: Option<String> },
    ThirdParty { source_url: String, vendor: Option<String> },
    /// A bake's file: the graph hash it was keyed on, `<node>.<pin> <type>@<version>` and the
    /// bake step (`euc.procgen.bake@1`); the three are empty in entries written before them.
    Procedural { graph: AssetId, seed: u64, graph_hash: String, node: String, step: String },
}

// ---------- Database ----------
pub struct AssetDb { /* index handle, type registry, caches */ }

impl AssetDb {
    pub fn open(desc: AssetDbDesc) -> Result<AssetDb, AssetDbError>;
    pub fn register_type(&mut self, desc: AssetTypeDesc);

    pub fn get(&self, id: AssetId) -> Result<AssetRecord, AssetDbError>;
    pub fn by_path(&self, path: &AssetPath) -> Option<AssetId>;
    pub fn query(&self, q: &AssetQuery) -> Result<QueryPage, AssetDbError>;
    pub fn search_text(&self, text: &str, filter: &AssetQuery, k: usize) -> Result<Vec<Scored>, AssetDbError>;
    /// The names nearest `text`, for the command palette.
    pub fn search_fuzzy(&self, text: &str, filter: &AssetQuery, k: usize) -> Vec<Scored>;
    pub fn graph(&self) -> &DependencyGraph;
    /// Brings the database up to date from the paths a branch switch changed.
    pub fn refresh_paths(&mut self, changed: &[String]) -> RefreshStats;

    /// All mutations are transactions; they write .meta files and the index atomically.
    pub fn write(&self) -> WriteTxn<'_>;

    pub fn subscribe(&self) -> Receiver<AssetRecordChanged>;
    pub fn rebuild_index(&self, scope: RebuildScope) -> JobHandle;
    pub fn integrity_check(&self) -> JobHandle; // results as findings via diagnostics
}

pub struct WriteTxn<'a> { /* ... */ }

impl WriteTxn<'_> {
    pub fn create(&mut self, desc: NewAsset) -> Result<AssetId, AssetDbError>;
    pub fn move_to(&mut self, id: AssetId, new_path: &AssetPath) -> Result<(), AssetDbError>; // adds path redirect
    pub fn merge(&mut self, from: AssetId, into: AssetId) -> Result<(), AssetDbError>;     // adds ID redirect
    pub fn set_tags(&mut self, id: AssetId, tags: &[TagId]) -> Result<(), AssetDbError>;
    pub fn append_provenance(&mut self, id: AssetId, e: ProvenanceEntry) -> Result<(), AssetDbError>;
    pub fn set_dependencies(&mut self, id: AssetId, deps: &[(AssetId, EdgeKind)]) -> Result<(), AssetDbError>;
    pub fn set_cooked(&mut self, id: AssetId, entry: CookedEntry) -> Result<(), AssetDbError>;
    pub fn delete(&mut self, id: AssetId, policy: DeletePolicy) -> Result<(), AssetDbError>; // Forbid if referenced, or Redirect
    pub fn commit(self) -> Result<CommitInfo, AssetDbError>;
}

// ---------- Queries ----------
#[derive(Clone, Default, Debug, Reflect)]
pub struct AssetQuery {
    pub types: Vec<AssetTypeId>,
    pub tags_all: Vec<TagId>,
    pub tags_any: Vec<TagId>,
    pub path_prefix: Option<AssetPath>,
    pub origin: Option<OriginKind>,
    pub licence_in: Vec<SpdxExpr>,
    pub validation: Option<Severity>,     // at least this severity present
    pub vcs: Option<VcsStateKind>,
    pub references: Option<AssetId>,      // assets that reference this one
    pub referenced_by: Option<AssetId>,
    pub modified_since_unix_ms: Option<u64>,
    pub sort: SortKey,
    pub limit: u32,
    pub cursor: Option<QueryCursor>,
}

// ---------- Dependency graph ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub enum EdgeKind { Hard, Soft, Build }

pub struct DependencyGraph { /* index-backed adjacency */ }

impl DependencyGraph {
    pub fn dependencies(&self, id: AssetId, kinds: EdgeMask) -> Vec<AssetId>;
    pub fn dependents(&self, id: AssetId, kinds: EdgeMask) -> Vec<AssetId>;
    pub fn closure(&self, roots: &[AssetId], kinds: EdgeMask, max_depth: u32) -> Closure;
    pub fn topo_order(&self, roots: &[AssetId], kinds: EdgeMask) -> Result<Vec<AssetId>, CycleError>;
    pub fn cycles(&self, scope: &[AssetId]) -> Vec<Vec<AssetId>>;
}

// ---------- Validation ----------
pub trait ValidationRule: Send + Sync + 'static {
    fn id(&self) -> &'static str;                  // "texture.max-size"
    fn applies_to(&self) -> &[AssetTypeId];        // empty = all
    fn triggers(&self) -> TriggerMask;             // OnSave | OnImport | PreCook | PreShip
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult>;
}

pub struct ValidationResult { pub rule: &'static str, pub severity: Severity, pub message: String, pub fix: Option<SuggestedFix> }
pub enum Severity { Info, Warning, Error, ShipBlocker }

/// Rule data for the built-in `budget.profile` rule, one per asset class (`budget_profiles.ron`).
#[derive(Clone, Debug, Reflect)]
pub struct BudgetProfile {
    pub name: String,                        // "prop.small", "vo.line"
    pub asset_types: Vec<AssetTypeId>,
    pub limits: Vec<(MetadataKey, f64)>,     // e.g. (triangles, 5000.0), (texture_px, 2048.0)
    pub severity: Severity,
}

// ---------- VCS feed (implemented by editor/collaboration) ----------
pub trait VcsStateFeed: Send + Sync + 'static {
    /// Called on startup and on VCS events; paths are workspace-relative.
    fn poll_changes(&self, since: VcsCursor) -> (Vec<(AssetPath, VcsState)>, VcsCursor);
}

#[derive(Clone, Debug, Reflect)]
pub enum VcsState { Unmodified, Modified, Added, Deleted, LockedBy(ParticipantRef), OutOfDate, Conflicted }

// ---------- Events and errors ----------
pub enum AssetRecordChanged {
    Created(AssetId), Moved { id: AssetId, from: AssetPath, to: AssetPath },
    MetadataChanged(AssetId), DependenciesChanged(AssetId), Deleted(AssetId),
    VcsChanged(AssetId), ValidationChanged(AssetId),
}

#[derive(thiserror::Error, Debug)]
pub enum AssetDbError {
    #[error("asset {0:?} not found")]
    NotFound(AssetId),
    #[error("duplicate asset id {0:?} in {1} and {2}")]
    DuplicateId(AssetId, String, String),
    #[error("hard dependency cycle: {0:?}")]
    HardCycle(Vec<AssetId>),
    #[error("asset {0:?} is still referenced by {1} assets")]
    StillReferenced(AssetId, usize),
    #[error("meta file {path}: {reason}")]
    BadMeta { path: String, reason: String },
    #[error("index corrupt or stale; rebuild required")]
    IndexCorrupt,
}
```

## Data formats and schemas

- **Sidecar `.meta` (RON, version-controlled)**: one per source file. Sorted keys, one value per
  line, no derived data. Example:

```ron
(
    format: 3,
    id: "0190f3a2-7c41-7b9e-9d1a-5c2e8f0b4d11",
    type: "euc.mesh_source",
    importer: (name: "gltf", version: 4, settings: (scale: 1.0, sub_asset_ids: NodeName)),
    tags: ["vehicle", "pickup", "rusty"],
    description: Some("Rusty red pickup truck, 1980s, low damage state"),
    sub_assets: [
        (path: "mesh/Body", id: "derived"),
        (path: "material/Paint", id: "derived"),
    ],
    provenance: [
        (produced: "b3:9f2c…", origin: Generated(model: "mesh-gen-x", model_version: "2034.2",
         prompt_hash: "b3:11ab…", backend: "harness", task: Some("task-0412")), licence: "LicenseRef-Studio-Internal",
         approved_by: Some("u:alice"), at_unix_ms: 2034000000000),
    ],
)
```

- **Local index**: embedded KV store files under `<project>/.euc/assetdb/<worktree-id>/`
  plus `text.idx/` (full-text). Never committed; safe to delete.
- **Budget profiles** (`<project>/assetdb/budget_profiles.ron`, version-controlled): a list of
  `BudgetProfile`. Rule data for `budget.profile`; changing a limit is a reviewed data change.
- **Runtime registry `.mreg`**: little-endian, every section on a 16-byte boundary (E entries,
  R redirects, P packages), version 1:

  | Offset | Size | Field |
  |---|---|---|
  | 0 | 4 | magic `MREG` |
  | 4 | 2 | version, `u16` |
  | 6 | 2 | flags, `u16`, 0 |
  | 8 | 4 | entry count E, `u32` |
  | 12 | 4 | redirect count R, `u32` |
  | 16 | 8 | type table offset, `u64`, exactly 32 + 32·(E + R) + 16·P |
  | 24 | 4 | type count, `u32` |
  | 28 | 4 | package count P, `u32` |
  | 32 | 32·E | entries sorted by id: id (16), type index (4), flags (4), package hint (4), zero pad (4) |
  | 32 + 32·E | 32·R | id redirects sorted by the old id: from (16), to (16) |
  | 32 + 32·(E + R) | 16·P | packages: each `.mpak` header's `build_id` (`u128`), in the cook's order; an entry's package hint is its row here |
  | type table offset | … | type names sorted and unique, each a `u32` length and its UTF-8 bytes; the table as a whole is zero-padded to 16 |
  | end − 32 | 32 | blake3 of every byte before it |

  The writer and the reader both refuse: a duplicate id or build id, the none id as an entry,
  a package hint at or past P, entries with P = 0, a type name no entry uses, unsorted
  entries, redirects or type names, a redirect from an id with an entry or one that does not
  reach an entry within 16 hops, non-zero padding or flags, and (the reader) any size or offset
  that does not match the counts, checked without overflow, and a trailer that does not match.
- **JSON Schemas**: `AssetRecord`, `AssetQuery`, `Provenance` and every registered asset type's
  metadata are exported via `euc_reflect` `SchemaExport` for agents.
- **Licence report**: JSON + human-readable Markdown per ship build: SPDX per shipped asset,
  attribution list, and any `ShipBlocker` findings.
- **CVars owned**:

| CVar | Default | Meaning |
|---|---|---|
| `assetdb.record_cache_mb` | 256 (editor), 0 (runtime) | Hot record LRU size |
| `assetdb.search_batch_ms` | 500 | Max delay before text index batch update |
| `assetdb.sub_asset_id_policy` | `NodeName` | Default sub-asset ID derivation (`NodeName` or `StableIndex`) |
| `assetdb.validate_on_save` | true | Run `OnSave` rules synchronously in editor |
| `assetdb.duplicate_severity` | `warning` | How `content.duplicate` reports a source whose bytes an older source has (`info`, `warning`, `error`) |
| `assetdb.watch_storm_paths` | 5000 | A content watcher's poll of more changes than this goes to one `refresh_paths` |

## Integration points

| Module | Asset database consumes | Asset database provides |
|---|---|---|
| [reflection](../core/reflection.md) | `Reflect`, `TypeRegistry`, `Serializer`/`Deserializer`, `Migration`, `SchemaExport`, `CVar<T>` | Asset type metadata registered as reflected types; schemas of records |
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `TaskPriority::Background`, `JobHandle` | — |
| [memory](../core/memory.md) | `MemTag`, `MemoryBudget`, `MemoryPressure` (drops record cache) | Budget reports |
| [platform](../core/platform.md) | `PlatformFs` (file IO, watch, atomic rename) | — |
| [diagnostics](../core/diagnostics.md) | `tracing`, `Metrics` | `euc.assetdb.*` spans and metrics; integrity findings |
| [asset-pipeline](asset-pipeline.md) | `CookTarget` (mapped to `CookTargetKey`), `CookedArtifact` hashes, extracted references | `AssetId`, `AssetRecord`, `DependencyGraph` (reverse deps for incremental cook), `ValidationRule` triggers `OnImport`/`PreCook`, `AssetRecordChanged` |
| [io-streaming](io-streaming.md) | — | `AssetId`, `ContentHash`, `RuntimeRegistry` (redirects, types, package hints), `DependencyGraph` hard closures at cook time for package layout |
| [world-partition](../world/world-partition.md) | — | Hard-dependency closures for cell manifests; `AssetRef<T>` in placed instances |
| All runtime modules | — | `AssetRef<T>`, `AssetType` trait |
| collaboration (studio) | `VcsStateFeed` implementation (adapter over its `VcsProvider`) | Per-asset VCS state in records and queries; branch-local index per worktree |
| [agent-orchestration](../ai-tooling/agent-orchestration.md) | — | `Origin::Agent` and `Origin::Generated` entries linked to task and `ChangeProvenance` IDs; validation results a review task links to (a person marks it done) |
| editor-shell (studio) | — | Content browser data, search, validation results |
| [packaging-deployment](../build-ops/packaging-deployment.md) | — | Licence report, ship-blocker validation, `.mreg` build input |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `asset.*` commands; `search_text` and `AssetQuery` behind its catalogue search for assets |

**Interface requests**

- **memory**: add `MemTag::AssetDb` to the tag list.
- **collaboration**: implement `VcsStateFeed` (defined here, because L1 cannot depend on L6) as a
  thin adapter over `VcsProvider`.
- **asset-pipeline**: `CookTarget` must expose a stable 64-bit key (`CookTargetKey`) so records
  can store per-target cooked hashes without depending on the pipeline crate.
- **editor-shell / collaboration**: a `UserId` and `ParticipantRef` type are needed at L1 for
  provenance and lock state. Proposal: define both here as opaque string newtypes; collaboration
  maps its `ParticipantKind` onto them.

## Performance budgets

Measured on the dev workstation reference (16 cores, NVMe) with the synthetic 1M-asset corpus
unless stated. Benchmarks live in `euc_asset_db/benches`.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| `get(id)` record lookup, warm | ≤ 2 µs | 10 µs | `bench_get_warm` |
| `get(id)` cold (index on disk, page cache cold) | ≤ 100 µs | 500 µs | `bench_get_cold` |
| `by_path` lookup | ≤ 3 µs | 15 µs | `bench_by_path` |
| Structured query, 2 filters, 1M assets, first page of 100 | ≤ 5 ms | 20 ms | `bench_query_structured` |
| Full-text search, top 50 | ≤ 15 ms | 50 ms | `bench_search_text` |
| Edge change with cycle upkeep, one asset, 5M-asset graph (mean of 1,000; every 50th closes a cycle, the next opens it) | ≤ 0.5 ms | 2 ms | `bench_cycles_edit_5m` |
| Edge changes with cycle upkeep, 1k assets in one batch, 5M-asset graph (a batch and its inverse, mean) | ≤ 50 ms | 200 ms | `bench_cycles_batch_1k_5m` |
| Dependents of a texture with 10k referrers, 5M-asset graph | ≤ 5 ms | 20 ms | `bench_reverse_deps` |
| Hard closure of a 128 m cell (≈ 20k assets), 5M-asset graph | ≤ 15 ms | 50 ms | `bench_cell_closure` |
| Write transaction (1 asset, .meta + index) | ≤ 3 ms | 10 ms | `bench_write_txn` |
| Full index rebuild, 1M `.meta` files | ≤ 60 s | 180 s | `bench_rebuild_1m` |
| Incremental update after 1k file changes | ≤ 1 s | 3 s | `bench_incremental_1k` |
| Branch switch of 10k files, 100k-asset folder (update from the list of changed paths) | ≤ 3 s | 10 s | `bench_branch_switch` |
| Index disk size per asset | ≤ 1 KB | 2 KB | `assetdb.index_bytes` metric |
| Runtime registry resolve | ≤ 100 ns | 300 ns | `bench_mreg_resolve` |
| Runtime registry resolve, 5M assets (1M random ids a sample) | ≤ 100 ns | 300 ns | `bench_mreg_resolve_5m` |
| Runtime registry open and check, 5M assets | ≤ 250 ms | 1 s | `bench_mreg_open_5m` |
| Runtime registry memory per asset | 32 B | 48 B | file size / entries |
| Flagship scale | 5M source assets, 20M records including sub-assets | — | soak on synthetic 5M corpus |

Engine-level context: asset hot reload must complete in < 1 s for textures (README §2.5); the
database share of that path (record update + reverse-dependency lookup) must stay ≤ 20 ms.

## Open-source starting points

Verify current versions and licences at implementation time.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `redb` (MIT/Apache-2.0) | latest stable 2.x | 1 | Embedded ordered KV store for the local index (MVCC reads, single writer) | Single-writer throughput caps bulk rebuilds; no built-in secondary indexes | Wrap behind an `IndexStore` trait; batch writes per job; v2 evaluates an in-house LSM-style log tuned for append-heavy rebuilds if rebuild budget is missed. Why: rebuild time scales with project size and blocks agents on fresh worktrees |
| `rusqlite` + SQLite (public domain) | latest stable | 0 (alternative) | Fallback index backend and ad-hoc reporting (licence reports, integrity dumps) | Write contention with many concurrent agents; schema migrations | Keep as a debug/export backend only. Why: SQL is convenient for one-off reports and humans |
| `tantivy` (MIT) | latest stable 0.x | 0 → 1 | Full-text BM25 index and fuzzy search | Segment merges cause latency spikes during bulk imports; Rust-only API churn | Tier 0 in P2; Tier 1 by P4 with merge scheduling tied to `TaskPriority::Background` and an asset-aware tokenizer (path segments, camelCase, units). Why: command palette latency must stay under 50 ms while agents import thousands of assets |
| `blake3` (CC0-1.0/Apache-2.0) | 1.x | 0 | `ContentHash`, derived sub-asset IDs | None significant; SIMD-accelerated | Keep |
| `uuid` (MIT/Apache-2.0) | 1.x | 0 | UUIDv7 generation and parsing | None | Keep |
| `ron` (MIT/Apache-2.0) | latest stable | 0 | `.meta` sidecar format (through `euc_reflect` adapters) | Non-canonical formatting by default | Use `euc_reflect`'s canonical RON writer (sorted keys, stable float formatting) so diffs are minimal |
| `petgraph` (MIT/Apache-2.0) | latest stable | 0 (tests/tools) | Reference graph algorithms (Tarjan SCC, toposort) used in property-test models | In-memory only; not index-backed | Production graph is index-backed in-house; `petgraph` is the oracle in tests |
| `spdx` (MIT/Apache-2.0) | latest stable | 0 | Parsing and evaluating SPDX licence expressions | None significant | Keep; add studio-specific `LicenseRef-*` allow/deny lists as data |
| `notify` (licence: verify; currently permissive dual licence) | latest stable | 0 | File watching for the index in the editor | Unreliable on network drives; event storms on branch switch | Wrapped by `euc_platform` `PlatformFs` watch API; on > 5k events in 1 s fall back to a VCS-status-driven rescan |

Nothing off the shelf provides game-asset identity, sub-asset ID derivation, provenance or a
runtime registry; those are in-house from P2.

## Everything needed to be fully operational

- **Type registrations** from each content module (`AssetTypeDesc` for mesh, texture, material,
  sound, animation, prefab, cell, mission, etc.) with reference extractors and default rules.
- **Default validation rule pack**: naming, licence required, consent required for voice and
  likeness types, budget profiles (max texture size per tier, triangle budget per asset class), no
  `Hard` refs from shipping content to `dev/` paths, no `Hard` cycles, provenance present for
  `Generated` and `Agent` origins.
- **Editor integration**: content browser (grid/list, filters, search box with fuzzy
  matching), asset inspector showing record, provenance timeline, dependency and reference viewers
  (graph view up to depth 3), validation panel with one-click fixes, redirect fix-up dialog.
- **VCS adapters**: Git+LFS and the Perforce-class backend via collaboration (studio)'s `VcsStateFeed` implementation; a null feed for tests.
- **Cook integration**: `.mreg` generation step and licence report in the ship cook.
- **CLI**: `xtask assetdb {rebuild, check, query, search, fix-redirects, licence-report}`.
- **Synthetic corpus generator** for 10k/1M/5M-asset benchmarks.
- **Docs**: rustdoc with examples on every public item; `AGENT.md` with the invariants below.
- **CI gates**: unit, property, fuzz (meta parsing, `.mreg` parsing), perf benches.

### Definition of done (v1, P2)

- [ ] All 21 "What to build" items exist behind the API in this doc.
- [ ] The P2 game's content is fully indexed; moves and renames keep every reference intact.
- [ ] Incremental re-cook in the pipeline uses this module's reverse dependencies exclusively.
- [ ] Every shipped asset in the P2 build has provenance and an SPDX licence; licence report generated.
- [ ] Shipping build runs with `.mreg` only (no `tools` feature).
- [ ] All hard-limit budgets met on the 1M corpus; targets tracked.
- [ ] Agent surface registered with contract tests.

v2 (P5) adds: 5M-corpus budgets met, branch switching under 10 s incremental.
v3 (P7) adds: shared team index service (see Evolution path).

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | ID derivation stability, redirect resolution chains, `.meta` read/write round trip, edge-kind handling, delete policies | 100% of listed behaviours; line coverage ≥ 90% for graph, redirect and meta modules |
| Property (`proptest`) | Random sequences of create/move/merge/delete/set_dependencies against an in-memory model (`HashMap` + `petgraph`); compare every query and graph result | 10k cases per CI run, 1M nightly; zero divergences |
| Property | Rebuild equivalence: index built incrementally equals index rebuilt from scratch on the same working copy | Byte-identical logical dump |
| Property | Sub-asset ID stability: re-importing with reordered but same-named nodes keeps IDs under `NodeName` policy | 100% stable |
| Integration | Pipeline incremental cook: change one texture in the P2 corpus, exactly the expected set of referrers re-cooks | Set equality with oracle |
| Integration | Branch switch in a 100k-asset repo; VCS feed + incremental index | Index consistent in ≤ 10 s |
| Search quality | Labelled query set (500 queries, human-graded relevance) | Text nDCG@10 ≥ 0.8 |
| Golden | `.mreg` for the P2 corpus | Byte-identical across runs and machines |
| Fuzz | `cargo fuzz` on `.meta` parser, `.mreg` parser, `AssetQuery` JSON | 1 CPU-hour nightly, zero crashes or panics |
| Perf | Bench suite above | Hard limits block merge; > 5% regression vs baseline needs approval |
| Soak | 5M-asset corpus, 1-hour randomised agent workload (32 concurrent writers via txn queue) | No index corruption; p99 query within hard limit; memory growth < 1% after warm-up |

## Implementing with AI

### Task slicing (in order)

1. **Identity types**: `AssetId`, `ContentHash`, `AssetRef<T>`, `AssetType`, derivation; compile-only plus unit tests. Context: this doc's identity rules and API sketch. Gate: unit tests, derivation golden vectors.
2. **`.meta` format**: reflected `MetaFile` with canonical RON writer, migrations. Gate: round-trip and fuzz.
3. **Index store**: `IndexStore` trait over the KV crate, tables from "Index layout", MVCC reads. Gate: property test vs model.
4. **Records and write transactions**: create/move/merge/delete with redirects. Gate: property tests, rebuild equivalence.
5. **Dependency graph**: edges, reverse lookups, SCC, closure, toposort. Gate: property test vs `petgraph` oracle; graph benches.
6. **Structured query engine**. Gate: query property tests, structured-query bench.
7. **Full-text search** (wrapped crate). Gate: search-quality set (text), bench.
8. **Harness-import provenance**: `Origin::Generated` entries written by asset-pipeline import, and the `provenance.required`, `consent.required` and `budget.profile` rules. Gate: a harness-made fixture without provenance fails `PreCook`; one over its budget profile fails with the profile name.
9. **Validation framework and default rule pack**. Gate: rule unit tests on fixture assets.
10. **VCS feed integration** with a null feed and a Git test double. Gate: branch-switch integration test.
11. **Runtime registry** (`.mreg` writer and reader, `RuntimeRegistry`). Gate: golden `.mreg`, fuzz, resolve bench.
12. **Agent surface and CLI**. Gate: contract tests.
13. **Editor panels** (separate task in the editor crates, consuming the agent surface).

### Context to give agents

- This doc; `euc_reflect` serialisation and migration API; `PlatformFs` API; the crate's `AGENT.md`.
- For graph tasks: the "Dependency graph" subsection verbatim and the property-test model.
- For search tasks: the labelled query set and current baseline scores.

### Invariants to put in every prompt

1. An `AssetId` never changes for the life of an asset; moves and renames only change paths.
2. `.meta` files contain no derived data; the index can always be rebuilt from the working copy.
3. Every write is a transaction: `.meta` file and index are updated together or not at all.
4. A `Hard` dependency cycle is an error; it is never silently broken.
5. Provenance is append-only; entries are never edited or removed except by a human-approved purge.
6. The runtime crate surface (feature-off `tools`) never mints IDs and never writes files.
7. Iteration order of anything written to disk or used in cooking is sorted, never hash order.

### Known traps for agents

- Using file paths as keys anywhere (caches, maps in other crates) instead of `AssetId`.
- Regenerating IDs on re-import ("fixing" a duplicate warning by minting new IDs breaks every referrer).
- Writing derived fields into `.meta`, which creates merge conflicts across hundreds of users.
- Treating search lag as a bug and making text index updates synchronous on the write path.
- Swallowing `HardCycle` by downgrading edges to `Soft`.
- Running a model inside the engine to caption, embed or rank assets (README D13). A harness does that and writes results through `asset.create` or `asset.set_tags`.

### Human review required

- Changes to ID derivation, the `.meta` format version, `.mreg` layout, provenance model, licence
  and consent rules, and any purge of provenance entries.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the one `asset.` namespace
(`asset_*` on the wire, EMCP-D9; `asset_list`, `asset_inspect` and `asset_preview` ship today). Cvars keep the `assetdb.` prefix.
Reads need `asset.read`. Mutating commands need `asset.write`, go through the same write transactions
as the editor, and are recorded in the audit log under the caller's run ID.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `asset.get` | `{id}` or `{path}` | `AssetRecord` JSON | None |
| `asset.query` | `AssetQuery` JSON | `{items: [record_summary], next_cursor}` | None |
| `asset.search` | `{text, filter?, k}` | `[{id, score, summary}]` (full-text BM25; semantic ranking is the harness's job) | None |
| `asset.dependencies` | `{id, kinds, depth}` | `{nodes, edges}` | None |
| `asset.dependents` | `{id, kinds, depth}` | `{nodes, edges}` | None |
| `asset.closure` | `{roots, kinds, max_depth}` | `{ids, total_bytes_cooked?}` | None |
| `asset.provenance` | `{id}` | `[ProvenanceEntry]` | None |
| `asset.duplicates` | `{path_prefix?, limit?}` | `{groups: [{hash, kept, copies}], total_groups, total_copies, truncated, sources}` | None (built as `asset_duplicates`, ADB-06) |
| `asset.validate` | `{ids? \| query?, trigger}` | `[ValidationResult]` | Stores results |
| `asset.create` | `{type, path?, tags, description?, provenance}` | `{id}` | Writes `.meta` |
| `asset.move` | `{id, new_path}` | `{ok}` | Moves file and `.meta`, adds redirect |
| `asset.set_tags` | `{id, tags}` | `{ok}` | Writes `.meta` |
| `asset.merge` | `{from, into}` | `{ok, referrers_to_fix}` | Adds ID redirect (needs `admin`) |
| `asset.fix_redirects` | `{scope}` | `{rewritten: n}` | Rewrites referrers (needs `admin`) |
| `asset.licence_report` | `{cook_target}` | Report JSON | None |
| `asset.schema` | `{type}` | JSON Schema of record or asset metadata | None |

Invariants exposed to agents (`surface.invariants {namespace: "assetdb"}`): the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | Sidecar `.meta`, embedded KV index, wrapped full-text crate, validation pack with budget profiles, `.mreg`, agent surface | Index rebuild > 180 s or full-text search over its hard limit on the P4 corpus |
| v2 | P5–P6 | Asset-aware tokenizer, incremental SCC, branch-switch fast path, Eytzinger `.mreg` (ADB-14), 5M-asset budgets | Team size > 200 humans + agents makes per-worktree rebuilds the bottleneck |
| v3 | P7 | Shared team index service (server-side index per branch, worktrees fetch deltas), provenance attestation signed by approvers, automatic duplicate detection by perceptual hash | — (10-year target) |

10-year notes: most assets will be generated or edited by agents, often in bulk. The database is
the audit trail that lets a studio prove where every shipped byte came from and under what
licence; treat provenance completeness as a ship gate, not a nice-to-have.

## Risks and open questions

- **Sidecar file count doubles file system entries.** At 5M assets that is 10M files; some VCS
  backends slow down. Mitigation: measure in P4; fallback option of per-folder packed `.meta`
  (one file per directory) with a merge driver.
- **Merge conflicts in `.meta`.** Mitigation: canonical RON, one field per line, custom merge
  driver for tag and provenance lists (set union, append-only).
- **Licence data quality.** Agents may invent licences for third-party assets. Mitigation:
  `ThirdParty` origin requires a source URL and a human approver before `PreShip` passes.
- **Index corruption on crash.** Mitigation: KV store with crash-safe commits; integrity check on
  open; automatic rebuild on `IndexCorrupt`.
- **Proposed: shared asset index service.** A team-wide server for the v3 index does not fit an
  existing module; it may belong to collaboration (studio) or a new
  build-ops service. Flagged for the integration pass.
- **Open question**: should `UserId`/`ParticipantRef` live here (L1) or in a lower core crate?
  Current lean: define opaque newtypes here; collaboration maps them.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| ADB-D1 | 128-bit GUID identity (UUIDv7), independent of path | Survives renames; time-ordered IDs give index locality | Path-based identity (breaks on move); 64-bit IDs (collision risk across studios and generated content) |
| ADB-D2 | Deterministic derived IDs for sub-assets | Re-import keeps references stable without storing every sub-ID | Random sub-IDs persisted in `.meta` (huge metas, merge churn) |
| ADB-D3 | `.meta` sidecars in VCS are the source of truth; the index is a rebuildable cache | Branching and history work for free; no central DB to corrupt | Central database server only (single point of failure, branch-unaware) |
| ADB-D4 | Dependencies extracted from content by reflection | Declared deps rot; extraction is always correct | Hand-declared dependency lists |
| ADB-D5 | Three edge kinds: `Hard`, `Soft`, `Build` | Streaming, cooking and validation need different closures | One edge kind (over-loading or under-cooking) |
| ADB-D6 | Append-only provenance with SPDX licences | Auditability for AI-generated content; machine-checkable licences | Free-text licence notes |
| ADB-D7 | Separate read-only runtime registry (`.mreg`) | Shipping builds stay small and fast; no tools code at runtime | Shipping the full index |
| ADB-D8 | Search indexes are eventually consistent (≤ 2 s); structured queries are consistent | Keeps write latency low during bulk agent imports | Synchronous search index updates |
