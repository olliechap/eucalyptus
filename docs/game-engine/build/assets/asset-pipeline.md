# Asset pipeline build spec (`euc_asset_pipeline`)

| | |
|---|---|
| Module spec | [assets/asset-pipeline.md](../../modules/assets/asset-pipeline.md) |
| Crates | `euc_asset_pipeline` (L1, with the `eucalyptus-cook` binary); `euc_ddc` (L0, the cache and the cook step harness; APIPE-09); `euc_ddc_remote` (L1, the S3 and HTTP shared caches; APIPE-22); `euc_asset_import` is specified, not built |
| Level now | v1 |
| Next level | v1 complete (M1), formats the 3D slice needs (P3a), shared DDC and cook farm (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 10,985 lines, 40 tests. `gltf_import.rs`, `fbx_import.rs` (ufbx in a worker process),
  `texture.rs` (mips, BC7 mode 6, BC5, RGBA16F), `mesh.rs` (meshoptimizer, `MSH2`), `anim.rs`
  (resampled, range-quantised clips), `ddc.rs` (local cache in `.eucalyptus/ddc/v1`), `cook.rs`
  (`Cooker`, targets `editor`/`pc-client`/`pc-server`, release and playtest cooks, licence reports),
  `content.rs` (`Content` loads from `content/` or `content.mpak`), `hot_reload.rs`, `raster.rs`
  (CPU preview renderer), `image_import.rs` (JPEG, KTX2, sniffing) and `obj_import.rs`
  (APIPE-02, done), `bin/eucalyptus-cook.rs`.
- APIPE-06 (review): BC6H mode 11 for HDR sources in block cooks, with a CPU decoder and a GPU check.
- APIPE-08 (done): sounds cook to `EAM1` media through `euc_audio_codec`: Opus (libopus 1.6.1)
  for music, dialogue, ambiences and anything past `snd.opus_min_ms`, PCM16 otherwise, keyed
  `PerHost` with a host math fingerprint.
- APIPE-14 (review): multi-mode BC7 in `bc7.rs`, every mode decoded in `euc_asset_format`,
  `cook.bc7_quality`.
- APIPE-39 (done): `balanced` BC7 ranks partitions by a floor and checks candidates by
  their fits' errors, the same bytes; `bench_bc7_4k` within its target by scaling.
- APIPE-41 (done): every test passes with the importers, mesh or Opus off; pre-merge runs
  those builds' whole suites.
- APIPE-40 (done): the cook's BC6H two-region search nudges every mode within 5/4 of the
  best; the crossed-channel worst texel is 0.1787 stops (0.18 target);
  `TEXTURE_PROCESSOR_VERSION` 6. Run-time captures keep LGT-34's best-only nudge.
- APIPE-22 (done): `euc_ddc_remote` opens `s3://` and `https://` shared caches; batched
  lookups, write-back off the cook workers, credentials from the environment only.
- APIPE-42 (done): `eucalyptus-cook ddc prune --shared` (a dry run unless `--apply`) prunes a
  folder share or an S3 bucket by age and size; `ddc lifecycle` prints the bucket rule.
- APIPE-43 (review): textures marked `virtual: true` cook to `MVTX` pages (a sub-asset) and a
  small fallback texture; the VT format lives in `euc_asset_format::vt`, the page cook here.
- APIPE-11 (review): heightmap files for terrain, a 16-bit greyscale PNG or a little-endian
  RAW, read into plain samples (`decode_heightmap`); `euc_terrain_cook::heightmap_samples` turns
  them into source heights.
- **Missing:** ASTC (APIPE-55), BC1 to BC3 and Basis KTX2, USD and Alembic (licences open),
  meshlets, audio import beyond WAV, streaming by distance, a REAPI remote cache, cook farm,
  the determinism sandbox, coverage-guided fuzzing, flipbook import (a frame sequence cooked into
  an atlas with gutters and a mip clamp at the 4 px frame level, for VFX-07's flipbooks; revisit
  texture arrays if bleed shows at VFX-14 frame sizes). Settings: 9 keys, all live.
- APIPE-09 (review): `euc_ddc` holds the cache; a folder-share shared cache behind it
  (`ddc.shared_url`, written only with `ddc.shared_write`); `CookStep`, `CookCtx` and `StepRunner`
  for other modules' bake steps; `Cooker::double_cook` and `eucalyptus-cook double-cook`.
- APIPE-01 (done): `Content::cooked_texture` hands back the cooked blocks and every mip;
  `euc_renderer::upload_cooked_texture` uploads them as they are, with CPU decode as the fallback.
- APIPE-03 (review): `tests/robustness.rs` mutation runs for every importer, with a 64 MiB
  single-allocation cap; the long ignored run is the nightly `gate.import_robustness`.
- APIPE-04 (review): `MemoryGate` holds cook steps under `cook.max_memory_gb`; `cook.verify_sample_pct`
  re-cooks a share of sources past the cache and compares; `cook.execution = farm` refuses the cook
  until a farm exists. engine-mcp's `asset_cook`, `asset_cache_stats` and `asset_validate`.

## Work packages

### APIPE-01 Upload cooked texture blocks to the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | RHI-03 | done |

**Goal.** Cooked BC7, BC5 and RGBA16F textures go to the GPU as they are, instead of being decoded to
RGBA8 on the CPU at load.

**Read first.** `content.rs` texture path; `texture.rs` output formats; RHI-03's compressed formats.

**Change.** `content.rs` returns the cooked block format and data; the renderer's texture upload
(find it in `euc_renderer`) creates the matching RHI format. Keep CPU decode as the fallback when the
adapter lacks BC support (`RhiCaps`).

**Tests.** `content_returns_cooked_bc7_blocks` (package fixture); a GPU test on the headless device
that a BC7 texture samples within 2/255 of the CPU-decoded reference.

**Done when.** `cargo test -p euc_asset_pipeline -p euc_renderer`;
`cargo run -p xtask -- ci`.

**Review.** No format conversion on the hot load path when the GPU supports the format.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-b.md` B7; the GPU test binary's adapter use (llvmpipe devices created) is in `ci-logs/done-sweep/extra-b4-gpu.log`; record `reviews/done-sweep/APIPE-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### APIPE-02 JPEG, KTX2 and OBJ import

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Free asset packs in these common formats import without conversion by hand.

**Change.** New `src/image_import.rs` (JPEG via the `image` crate's `jpeg` feature, which is
MIT/Apache; KTX2 via `ktx2`, Apache-2.0, reading BCn and uncompressed levels only) and `src/obj_import.rs`
(hand-written: positions, normals, UVs, groups as submeshes, `mtllib` diffuse colour and texture).
Size limits checked before allocation, as the PNG path does.

**Tests.** Fixtures written by the tests themselves (no third-party files): `jpeg_decodes_fixture`,
`ktx2_bc7_levels_round_trip`, `obj_with_groups_makes_submeshes`, `obj_rejects_out_of_range_index`,
plus a random-bytes robustness test per importer (10,000 cases, no panic).

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`; `cargo deny check licenses` if installed.

**Review.** New dependencies wrapped here only.

Fixed after the done sweep (`reviews/done-sweep/batch3-ruling-b.md` B1, PR #531, and its review
`reviews/combo-pr531-review.md` Z1 to Z3, this change):
- An OBJ face is fanned as its corners are read and refused at the triangle that would pass
  `MAX_OBJ_CORNERS`, so no fan is built first.
- Each `mtllib` path is read once; at most `MAX_OBJ_MATERIALS` distinct paths may be named, and
  materials and `map_Kd` textures are capped at the same number.
- `g`, `o` and `usemtl` lines with no face after them replace the empty run instead of adding one.
- At most `MAX_OBJ_WARNINGS` (64) warnings are kept; the rest are counted in one last entry (OBJ
  importer version 3). The `map_Kd` reference check uses a set, not a scan.
- Tests in `obj_import.rs`: `a_face_whose_fan_would_pass_the_cap_is_refused_before_it_is_built`,
  `a_repeated_mtllib_loads_its_materials_once`, `a_missing_mtllib_is_asked_for_and_warned_about_once`,
  `materials_and_textures_past_the_cap_are_refused`,
  `group_and_material_lines_with_no_face_after_them_make_no_runs`,
  `warnings_past_the_cap_are_counted_in_one_entry`, `distinct_mtllib_names_past_the_cap_are_refused`,
  and `long_lines_allocate_nothing_in_proportion`, which bounds the largest single allocation of a
  long face, two million `g` lines and a million `usemtl` lines at 64 KiB (it runs itself alone in a
  child process, since the counting allocator sees every thread).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/combo-pr531-review.md` Z1 to Z3 and `reviews/apipe02-pr532-review.md` T1 to T7 (T7 filed on APIPE-03), which close `reviews/done-sweep/batch3-ruling-b.md` B1; merged in #532 (4952a0bd), with its logs `ci-logs/apipe02-pr532-ci-2532e7dd.log`, `ci-logs/apipe02-pr532-dbg-2532e7dd.log`, `ci-logs/apipe02-pr532-targeted-c3697bd6.log`, `ci-logs/apipe02-pr532-targeted-489fa40b.log`, `ci-logs/apipe02-z2-bite-1cfb7be9.log`, and main's full ci after the merge, `ci-logs/done-sweep/main-ci-c645b541.log` ("ci ok", no skips, the eight `obj_import::tests::` ok lines). Every dependency is `done`.

### APIPE-03 Importer robustness runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | APIPE-02 | done |

**Goal.** Every importer has a mutation-based robustness test (bit flips and truncations of a valid
fixture) that runs in `cargo test` at a small size and longer under `euc-verify`.

**Tests.** One per importer: glTF, GLB, FBX worker input, PNG, EXR, WAV, JPEG, KTX2, OBJ. Zero panics;
no allocation over 64 MiB per input.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Seeds are fixed and printed on failure.

Note (`reviews/apipe02-pr532-review.md` T7): moved to APIPE-32.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-b.md` B1, with the architect sign-off (delegated) for `euc_memory/src/global.rs` and the qa-lead sign-off (delegated) for `gate.import_robustness`, both after `reviews/m0-m1-protected-review.md` verdict 1; the long run is `ci-logs/done-sweep/extra-b15.log`:264 to :272; APIPE-32 and APIPE-33 filed; record `reviews/done-sweep/APIPE-03.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### APIPE-04 Read the remaining cook settings and add the agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `cook.max_memory_gb`, `cook.execution` and `cook.verify_sample_pct` take effect, and agents
run cooks and read cache stats through `asset.cook`, `asset.cache_stats` and `asset.validate` tools.

**Tests.** `cook_respects_memory_cap` (admission control holds a job when the estimate exceeds the
cap); `verify_sample_rechecks_fraction`; contract tests for the three tools.

**Settings.** The three keys get `live: true`.

**Done when.** `cargo test -p euc_asset_pipeline -p euc_engine_mcp`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Mutating tools need `asset.write`.

**Fix (done-sweep finding B3, `reviews/done-sweep/batch1-ruling-b.md`; review).** Both items of B3:
- `asset_validate` (`asset.read`) opens the folder with `AssetDb::open_read_only`, so it writes
  neither a `.meta` nor the index cache. `validate_changes_nothing_in_the_project` runs it under
  `Grants::only([AssetRead])` over two sidecars that share an id, and checks that both `.meta` files
  are byte-identical afterwards and that no `index.bin` or `.eucalyptus` folder appeared.
- `cook_respects_memory_cap` no longer sleeps: the test thread holds a permit, waits until the
  gate has counted the second step's wait (the count is raised under the gate's lock just before
  the step blocks), lets go, and asserts `waits == 1` and a peak of 60.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/sweep-fixes-pr527-review.md` W1 and W2 ("Per WP after the merge"), which closes `reviews/done-sweep/batch1-ruling-b.md` B3, with APIPE-27 filed (W3); record `reviews/done-sweep/APIPE-04.md`; merged in #527 (82bd446b), with its logs `ci-logs/sweep-fixes-ci-62cda49.log`, `ci-logs/sweep-fixes-debug-on-62cda49.log`, `ci-logs/sweep-fixes-rhi-extra-62cda49.log`, `ci-logs/sweep-fixes-targeted-0769299.log`, `ci-logs/sweep-fixes-targeted-73324c8.log`, `ci-logs/sweep-fixes-apipe04-mutations.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### APIPE-05 FBX textures and morph targets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** FBX characters import with their textures and blend shapes, which character rendering's
blendshapes (CHAR-04) need.

**Change.** `fbx_import.rs` and the worker protocol; `ir.rs` gains `MorphTargetIr { name, deltas }` on
`MeshIr` if it lacks one; `mesh.rs` cooks morph deltas (snorm16 position and normal deltas).

**Tests.** A generated fixture with two morph targets; `morph_deltas_survive_cook` within
quantisation tolerance; `fbx_textures_become_assets`.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Worker protocol stays versioned; old caches miss rather than misread.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B2; record `reviews/done-sweep/APIPE-05.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### APIPE-06 BC6H for HDR textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | APIPE-01 | done |

**Goal.** HDR sources (sky, probes, emissive) cook to BC6H unsigned instead of RGBA16F, an 8x memory
saving.

**Tests.** `bc6h_round_trip_error_bound` (measured log-space error on generated HDR gradients, bound
recorded in the test); format golden.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Encoder deterministic across runs (same bytes twice).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-b.md` B8, with APIPE-25 filed; record `reviews/done-sweep/APIPE-06.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### APIPE-07 Meshlets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Cooked meshes carry meshlets (≤ 64 vertices, ≤ 124 triangles) with bounds and normal cones,
for geometry's cluster culling (GEOM-02).

**Change.** `mesh.rs` via meshoptimizer's meshlet builder; `MSH2` gains an optional meshlet section
(version bump, old files still load).

**Tests.** `meshlets_cover_every_triangle_once`, `meshlet_limits_hold`, `old_msh2_still_loads`.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Cache key includes the meshlet settings.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B11; record `reviews/done-sweep/APIPE-07.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### APIPE-08 Audio encoding

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | AUD-01 | done |

**Goal.** Music, dialogue, long ambiences and any sound past `snd.opus_min_ms` cook to Opus, which
the audio engine streams through AUD-01's `StreamDecoder`, so packages stop shipping PCM for them.
Short sounds stay PCM16 (or IMA ADPCM per asset).

**Decision.** Opus through libopus 1.6.1 for encode and decode, wrapped by a new L0 crate
`euc_audio_codec`; pins, features, container, cook rules and checks in the decision record
`reviews/apipe08-audio-codec-decision.md` (delegated review, 2026-10-25), with its Addendum A (an
in-house scalar resampler in place of rubato, and a host math fingerprint in the `PerHost` key).

**Read first.** The decision record; the audio spec's Data formats and the budget row
`bench_stream_decode_opus`; this module spec's Determinism rules.

**Steps.**
1. Add `euc_audio_codec` (L0, `shared`, `ships`, `forbid(unsafe_code)`): move `EAM1`, PCM16 and
   IMA ADPCM out of `euc_audio::codec` unchanged (same bytes), add Opus decode and, behind `encode`,
   Opus encode and the 48 kHz resampler; `euc_audio` re-exports the moved items and keeps
   `StreamDecoder`.
2. Workspace pins, `deny.toml`, `layers.ron`, AGENTS.md, CONTRIBUTING.md and build README rule 6
   exactly as the record's section 7 says.
3. `MediaCodec::Opus` (id 2) and its `StreamDecoder` in `euc_audio`: the container checks, seek
   procedure, loop entry and tail rules in the record's section 9.
4. The cook: `AudioCookSettings`, codec choice, the five `snd.opus_*` settings, encoder parameters,
   resampling, loop-entry preparation, `PerHost` and the fingerprint in the audio cache key and
   `build_id`. `Content` hands cooked Opus media to the audio engine unchanged.
5. Add the `bench_stream_decode_opus` row (20 ms stereo at 128 kbps) and run
   `stream_soak_keeps_lead` with Opus streams.
6. Record the choice and licences in the PR and the decision logs (audio AUD-D11, AUD-D12;
   pipeline PIPE-D9).

**Tests.** The record's section 12 and Addendum A.5, including `encoded_audio_snr_above_threshold`
and `short_sounds_stay_pcm` (under `snd.opus_min_ms`).

**Done when.** `cargo test -p euc_audio_codec -p euc_asset_pipeline -p euc_audio`;
`cargo run -p xtask -- ci`; cargo-deny passes with the new `deny.toml`.

**Review.** Licences checked (notices list `opusic-sys`'s libopus BSD text and `opus`'s
MIT/Apache); no `opus` dependency outside `euc_audio_codec`; no new `unsafe`; a person approves the
codec choice (Ollie closes the audio spec's open question).

Still open:
- Person check (delegated, Decision Maker, 2026-11-22): codec choice approved: met, merge 239b06f4 (AGENTS.md "Opus is decided"; `modules/audio/audio-engine.md` Resolution).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A2, with the architect sign-off for `engine/layers.ron`:21 to :23 already given (`reviews/apipe08-audio-codec-decision.md`:417 to :427) and confirmed on main; the codec approval recorded (merge 239b06f4); APIPE-34 filed. The module spec's Open question stays Open; record `reviews/done-sweep/APIPE-08.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### APIPE-09 Shared DDC and the double-cook harness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | APIPE-04 | done |

**Goal.** A team shares cooked results: a cook reads through to the shared cache `ddc.shared_url`
names and, on machines told to (`ddc.shared_write`), fills it. Bake steps in other modules (HLOD,
lightmaps, impostors, cluster builds, procedural nodes) get a keyed, cached, determinism-checked
way to run, and a double-cook job catches a step whose output is not a function of its inputs.

**Read first.**
- Module spec: [Cook graph and cache keys](../../modules/assets/asset-pipeline.md#cook-graph-and-cache-keys),
  [Determinism rules](../../modules/assets/asset-pipeline.md#determinism-rules),
  [Derived-data cache](../../modules/assets/asset-pipeline.md#derived-data-cache), the
  `CookCtx` part of the API sketch, and task slicing steps 7 and 11.
- `euc_asset_pipeline/src/ddc.rs` (the local cache), `cook.rs` (`Cooker`, `cook_job`,
  `cook_sources` and its verify sample, `source_key`), `settings.rs`, `bin/eucalyptus-cook.rs`,
  `agent_surface/mod.rs` (`cache_stats`, `ddc_json`).
- `euc_asset_format` and `euc_physics_format` as the pattern for a small L0 crate.
- APIPE-04's Built paragraph (the verify sample this WP builds on).

**Change.**
- New `engine/crates/assets/euc_ddc/` (L0, `side = "shared"`, `unsafe_code = "forbid"`, the
  shared-crate clippy denies; dependencies `blake3` and `thiserror`, no `euc_*` crate): `key.rs`,
  `cache.rs`, `shared.rs`, `step.rs`. `euc_asset_pipeline/src/ddc.rs` moves there.
- `engine/Cargo.toml` (member and `[workspace.dependencies]`), `engine/layers.ron` (a row; a
  protected file, so a person approves it).
- `euc_asset_pipeline`: `Cargo.toml`, `lib.rs` (re-exports at the old `ddc` paths,
  `From<DdcError>` and `From<StepError>` for `AssetError`), `settings.rs` (the two `ddc.shared_*`
  keys), `cook.rs` (the shared cache behind the cooker's cache, `Cooker::step_runner`,
  `Cooker::double_cook`, the report lines), `bin/eucalyptus-cook.rs` (`double-cook`, the shared
  line of `ddc-stats`), `agent_surface/mod.rs` (shared counters and address in `asset_cook` and
  `asset_cache_stats`).
- `asset-pipeline.settings.ron`: `ddc.shared_url` and `ddc.shared_write` go live.
- Docs: the module spec's Crate(s) row and Implementation status, `progress.md`.

**Decisions made here** (the owner delegated design decisions; none marks an Open section Decided).
- **The cache is its own L0 crate.** A procedural-generation node, an HLOD build or a lightmap
  bake caches through `euc_ddc` without linking the importers, `image` or `gltf`, at any layer and
  with no peer edge. The module spec already names `euc_ddc`.
- **The shared cache is a trait with a folder backend.** `SharedCache` moves whole framed entries
  (get, contains, put); the write policy, read-through, integrity check and counters live in
  `DerivedDataCache`. `FolderShare` covers a network share, a synced folder and a CI cache
  directory, which is what a small team needs, and needs no HTTP client. An object store
  (`s3://`, `https://`) is four methods on the same trait and is APIPE-22: it needs a blocking
  HTTP client through `euc_tls`, which is networking work this WP leaves alone. Such an address
  is refused with an error that says so.
- **Integrity is the reader's job.** Every entry carries its payload hash; a shared entry that
  fails it is a miss, is not kept, and is not deleted by a reader. A writer's next put replaces
  it.
- **Write policy.** Only a machine with `ddc.shared_write` writes. A writer that cannot open the
  shared cache fails the cook (a CI cook that silently filled nothing would look healthy); a
  reader that cannot cooks with the local cache and the report says so. Eight shared errors in
  a row take the shared cache offline for the life of that cache, so an unplugged share costs
  eight failed reads and not one per step. A writer's local hit uploads an entry the shared
  cache lacks, so turning the setting on fills the shared cache from a warm local one.
- **Writes are synchronous**, on the cook worker that produced the entry. The spec's async
  write-back matters for an object store with network latency and belongs with APIPE-22.
- **The step harness is `CookStep` + `CookCtx` + `StepRunner`**, bytes in and bytes out, not the
  spec's reflected `Processor` and IR registry. The built-in steps stay inside `Cooker` as they
  are; moving them onto `CookStep` is a refactor with no behaviour change and is not needed for
  the modules waiting on this WP. `CookCtx` gives a step its declared inputs, an RNG seeded from
  the step key and an order-preserving `par_map`, and nothing else.
- **The double-cook varies the worker count**, the one source of nondeterminism a single machine
  can vary. Across machines the check is the sample on a cache hit: a machine re-cooks a sampled
  entry another machine put in the shared cache and compares.

**API.**
```rust
// euc_ddc
pub struct CacheKey(pub [u8; 32]);          // was CacheKey(ContentHash); the bytes are unchanged
impl CacheKey {
    pub fn builder(processor: &str, version: u32) -> CacheKeyBuilder;
    pub fn to_hex(&self) -> String;
    pub fn parse(text: &str) -> Option<Self>;
    pub fn prefix_u64(&self) -> u64;
}
impl CacheKeyBuilder {
    pub fn input(self, name: &str, bytes: &[u8]) -> Self;
    pub fn hash(self, name: &str, hash: [u8; 32]) -> Self;
    pub fn finish(self) -> CacheKey;
}

pub enum DdcError { Io { path: String, reason: String }, SharedUrl { url: String, reason: String } }
pub struct DdcStats { /* hits, misses, puts, corrupt, evictions, entries, bytes, and */
    pub shared_hits: u64, pub shared_misses: u64, pub shared_puts: u64, pub shared_corrupt: u64,
    pub shared_errors: u64, pub bytes_down: u64, pub bytes_up: u64 }
impl DdcStats { pub fn hit_rate(&self) -> f64; pub fn since(&self, before: &DdcStats) -> DdcStats; }

pub trait SharedCache: Send + Sync + 'static {
    fn describe(&self) -> String;
    fn get(&self, key: &CacheKey) -> Result<Option<Vec<u8>>, DdcError>;
    fn contains(&self, key: &CacheKey) -> Result<bool, DdcError>;
    fn put(&self, key: &CacheKey, entry: &[u8]) -> Result<(), DdcError>;
}
pub struct FolderShare;                      // <root>/v1/entries/ab/<key>
impl FolderShare { pub fn open(root: &Path, create: bool) -> Result<Self, DdcError>; }
pub fn open_shared(url: &str, project_root: &Path, create: bool)
    -> Result<Option<Arc<dyn SharedCache>>, DdcError>;

impl DerivedDataCache {
    pub fn open_project(project_root: &Path, max_bytes: u64) -> Result<Self, DdcError>;
    pub fn open(root: &Path, max_bytes: u64) -> Result<Self, DdcError>;
    pub fn with_shared(self, cache: Arc<dyn SharedCache>, write: bool) -> Self;
    pub fn shared(&self) -> Option<(String, bool)>;
    pub fn shared_offline(&self) -> bool;
    pub fn contains(&self, key: &CacheKey) -> bool;
    pub fn get(&self, key: &CacheKey) -> Option<Vec<u8>>;
    pub fn put(&self, key: &CacheKey, bytes: &[u8]) -> Result<(), DdcError>;
    pub fn get_or_cook<E: From<DdcError>>(&self, key: &CacheKey,
        cook: impl FnOnce() -> Result<Vec<u8>, E>) -> Result<(Vec<u8>, bool), E>;
    pub fn trim(&self, target: u64) -> usize;
    pub fn stats(&self) -> DdcStats;
}

pub enum Determinism { Strict, PerHost }
pub trait CookStep: Send + Sync {
    fn name(&self) -> &'static str;
    fn version(&self) -> u32;
    fn determinism(&self) -> Determinism { Determinism::Strict }
    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String>;
}
pub struct StepInputs<'a>;                   // new(), with(name, bytes), get(name), names()
impl CookCtx<'_> {
    pub fn input(&self, name: &str) -> Result<&[u8], String>;
    pub fn input_names(&self) -> impl Iterator<Item = &str>;
    pub fn rng_seed(&self, stream: u64) -> u64;   // for euc_math::Rng::stream
    pub fn par_map<T: Sync, R: Send>(&self, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R>;
    pub fn warn(&mut self, message: impl Into<String>);
}
pub enum StepError { Failed { .. }, NonDeterministic { step, key, first, second, against }, Ddc(DdcError) }
pub struct StepOutput { pub key: CacheKey, pub bytes: Vec<u8>, pub cache_hit: bool,
    pub verified: Option<bool>, pub warnings: Vec<String> }
pub struct DoubleCook { pub key: CacheKey, pub first: [u8; 32], pub second: [u8; 32] }
impl StepRunner {
    pub fn new(ddc: Arc<DerivedDataCache>) -> Self;
    pub fn with_verify_pct(self, pct: u32) -> Self;
    pub fn with_workers(self, workers: usize) -> Self;
    pub fn with_host_tag(self, tag: &[u8]) -> Self;
    pub fn key(&self, step: &dyn CookStep, inputs: &StepInputs<'_>) -> CacheKey;
    pub fn run(&self, step: &dyn CookStep, inputs: &StepInputs<'_>) -> Result<StepOutput, StepError>;
    pub fn double_cook(&self, step: &dyn CookStep, inputs: &StepInputs<'_>) -> Result<DoubleCook, StepError>;
    pub fn stats(&self) -> StepStats;
}
pub fn verify_picks(seed: u64, pct: u32) -> bool;

// euc_asset_pipeline
pub struct PipelineSettings { /* … */ pub ddc_shared_url: String, pub ddc_shared_write: bool } // no longer Copy
impl Cooker {
    pub fn step_runner(&self) -> StepRunner;
    pub fn double_cook(&self, db: &mut AssetDb, target: &CookTarget) -> Result<DoubleCookReport, AssetError>;
    pub fn shared_cache_warning(&self) -> Option<&str>;
}
pub struct DoubleCookReport { pub target: String, pub sources: usize, pub artifacts: usize,
    pub mismatches: Vec<String>, pub errors: Vec<String> }
pub struct CookReport { /* … */ pub shared_cache: Option<(String, bool)>,
    pub shared_cache_warning: Option<String> }
```

**Steps.**
1. Create `euc_ddc` and move the local cache into it unchanged: the entry frame (`MDDC`, hash,
   length), the folder layout, LRU trimming, and the key bytes (`key_bytes_are_pinned`), so
   existing local caches stay valid. `CacheKey` wraps `[u8; 32]` so the crate needs no
   `ContentHash`; the pipeline's two call sites pass `.0`.
2. Add `SharedCache`, `FolderShare` and `open_shared`. A folder entry is written through a
   temporary file named with the process id, a counter and the entry's hash, then renamed, so
   two machines with the same process id only collide on identical bytes.
3. Put the shared cache behind `DerivedDataCache`: read-through on a local miss with the hash
   check, write on put and backfill on a local hit for a writer, the counters, and the offline
   limit.
4. Add `CookStep`, `CookCtx`, `StepInputs` and `StepRunner`. The key is the step's name and
   version, every input by name (hashed first), and the host tag for a `PerHost` step. A cached
   output is stored with its warnings (`MSTP`), so a hit reports them again. The sample
   (`verify_picks`, by the key) cooks a second time with a different worker count: against the
   first cook on a miss and against the cache's entry on a hit. A mismatch is
   `StepError::NonDeterministic` and stores nothing. `double_cook` cooks twice past the cache.
5. In the pipeline: read the two settings; open the shared cache in `Cooker::with_settings`
   under the write policy above; `Cooker::step_runner` (the cooker's cache, workers, sample and
   host tag); `Cooker::double_cook` (every source twice past the cache, on one thread and then
   across the workers, comparing artifact hashes and keeping only hashes in memory); the shared
   line and warning in `CookReport::lines`.
6. `eucalyptus-cook double-cook` (fails on a mismatch) and the shared line of `ddc-stats`; the
   shared counters in `asset_cook`'s `ddc` object and the address in `asset_cache_stats`.
7. Settings and docs.

**Tests.**
- `euc_ddc`: `keys_cover_every_input`, `key_bytes_are_pinned`;
  `hits_misses_corruption_and_the_size_cap` (moved);
  `a_writer_fills_the_shared_cache_and_a_reader_reads_through` (a shared hit is kept locally);
  `a_reader_never_writes_to_the_shared_cache`;
  `a_corrupt_shared_entry_is_a_miss_and_is_not_kept`;
  `a_writers_local_hit_backfills_the_shared_cache`;
  `an_unreachable_shared_cache_degrades_to_local` (counted, then offline);
  `get_or_cook_cooks_once`; `shared_url_forms` (empty, relative, absolute, `file://`, and
  `s3://` and `https://` refused); `folder_share_round_trips_and_reports_a_missing_share`;
  `a_step_cooks_once_and_then_hits`; `warnings_come_back_on_a_hit`;
  `an_undeclared_input_is_an_error`; `par_map_keeps_input_order_for_any_worker_count`;
  `rng_streams_come_from_the_key`; `a_nondeterministic_step_is_caught_by_the_sample` (the gate
  of task slicing step 7); `double_cook_reports_every_mismatch`;
  `the_sample_is_stable_and_proportional`; `a_per_host_step_is_keyed_by_the_host_tag`;
  `a_second_machine_catches_an_entry_another_machine_cooked_differently`;
  `stored_outputs_round_trip`.
- `euc_asset_pipeline`: `shared_cache_serves_a_second_machine` (a second checkout with an empty
  local cache cooks nothing and writes nothing to the share); `shared_cache_write_policy` (an
  unreachable share warns a reader and fails a writer; so does an unsupported address);
  `double_cook_passes_the_built_in_steps_and_writes_nothing`;
  `a_nondeterministic_processor_is_caught` (through `Cooker::step_runner`);
  `saved_values_are_read` gains the two keys. Every existing pipeline test passes unchanged.

**Settings.** `ddc.shared_url` and `ddc.shared_write` get `live: true`.

**Done when.**
- `cargo test -p euc_ddc` and `cargo test -p euc_asset_pipeline`, and
  `cargo test -p euc_asset_pipeline --no-default-features --lib`
- `cargo tree -p euc_ddc -e normal --prefix none | grep -c '^euc_'` prints 1 (the crate itself)
- `cargo run -p xtask -- check-deps`, `check-server` and `check-settings`
- `cargo run -p xtask -- ci`

**Review.**
- Cache key composition, the determinism rules and the DDC write policy are on the module spec's
  "Human review required" list: check `StepRunner::key`, the write policy in
  `Cooker::with_settings`, and that a reader's code path never calls `SharedCache::put`.
- The moved cache is unchanged: same frame, same layout, same key bytes.
- No clock, environment or file system reaches a step through `CookCtx`.
- Nothing in `euc_ddc` iterates a `HashMap`; inputs are a `BTreeMap`.
- The double-cook writes no cache entry and no cook record; it registers sources first
  (`register_sources`), so it may write source records.
- `layers.ron` gains one row and no peer edge.

**Follow-ups (named, not in this WP).**
- APIPE-22: the object-store backend, batched lookups and asynchronous write-back.
- The built-in steps (`cook_job`) move onto `CookStep`, so the sample and the double-cook run
  per step instead of per source. The cook's record entry is keyed on the source alone and
  checked against its references' hashes on read; that stays correct with a shared cache (a
  record whose references differ is a miss and is replaced) but two machines whose referenced
  files differ can replace each other's record. Keying the record on its references ends that.
- `pipeline.verify_determinism` as an agent tool over `Cooker::double_cook`.
- A lint or `xtask` check that a crate implementing `CookStep` denies the clippy determinism
  lints; today it is the crate's own `[lints.clippy]` and the double-cook.
- Shared-cache retention (time since last access, pins for release builds) is the share's
  owner's job until the cache service of APIPE-12.

**Built (review).** `engine/crates/assets/euc_ddc` (L0, shared; `blake3` and
`thiserror`, no `euc_*` crate) holds the cache and the harness as the API block gives them, and
`euc_asset_pipeline::ddc` re-exports it. The local cache moved with its frame, layout and key
bytes unchanged. `Cooker` opens `ddc.shared_url` behind its cache under the write policy above,
and `CookReport::lines` gains a shared line (hits, misses, uploads, bytes each way, errors) and a
warning when the address is set and unused. `Cooker::step_runner` is the entry point for other
modules' bake steps; `Cooker::double_cook` and `eucalyptus-cook double-cook` are the determinism
job. 22 tests in `euc_ddc` and 4 new ones in the pipeline, as listed.

Differences from the text and choices:
- Every decision under "Decisions made here" is this WP's own; the module spec's REAPI or
  object-store remote (PIPE-D6), its two-level manifest and blob keying, the `redb` index and the
  reflected `Processor` registry are not built. The cook keeps its record-then-artifacts keying.
- `PipelineSettings` is no longer `Copy` (it holds the address).
- The cooker's own verify sample still picks sources by asset id, as APIPE-04 built it;
  `euc_ddc::verify_picks` picks steps by key. Both are stable across machines.
- `CookCtx::rng_seed` hands out a seed instead of the spec's `rng(stream) -> Rng`: an L0
  crate may not depend on `euc_math` without a peer edge, and a seed keeps `euc_ddc` free of
  every engine crate. A step makes `euc_math::Rng::stream(seed, ..)` from it.
- `CookCtx::par_map` runs on scoped threads of its own, not the kernel job system, whose jobs
  must be `'static`; the result order is the input order for any worker count.
- No budget row changed: `bench_ddc_remote_batch` belongs to the object-store backend.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the euc_ddc row in engine/layers.ron: met, reviews/done-sweep/batch11-ruling-b.md B4.
- Person check (delegated, Decision Maker, 2026-11-21): the cache key composition (StepRunner::key), the determinism harness and the shared-cache write policy: met, reviews/done-sweep/batch11-ruling-b.md B4; the per-host tag is APIPE-30.
- Carried to APIPE-10 (delegated review, Decision Maker, 2026-11-21): run two real machines against one network share and confirm the second cooks nothing.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B4 (doubled sample, read in full), with the architect's `layers.ron` sign-off (delegated), two person checks met (delegated), APIPE-30 filed, and the two-machine check carried to APIPE-10; `cargo test -p euc_asset_pipeline --no-default-features --lib` and the `euc_ddc` tree count are logged in `ci-logs/done-sweep/extra-b11.log`:2 to :8; record `reviews/done-sweep/APIPE-09.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read) and `main` c645b541 (`ci-logs/done-sweep/main-ci-c645b541.log`, "ci ok"), which holds the later changes to its crates. Every dependency is `done`.

### APIPE-10 Cook farm

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | APIPE-09 | todo |

**Scope.** Coordinator and worker mode for `eucalyptus-cook`, admission control across machines,
fault injection tests.

**Spec.** Task slicing step 12.

Still open:
- Person check: APIPE-09: run two real machines against one network share and confirm the second cooks nothing.
- When the farm lands, LGT-35's `light_bake` takes the lighting spec's job form (`{job_id}`, the bake run in the farm, Agent surface table); until then it runs to the end and returns its report (`reviews/done-sweep/sweep-all-d-ruling.md` row 6).

### APIPE-11 Heightmap import for terrain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | — | review |

**Scope.** Heightmap import (16-bit greyscale PNG and RAW) for terrain. ASTC moved to APIPE-55.

**Spec.** [Evolution path](../../modules/assets/asset-pipeline.md#evolution-path) v2;
`reviews/apipe11-ruling.md`.

**Ruling.** `reviews/apipe11-ruling.md` (Decision Maker for Ollie, 2026-12-18): ASTC split out
to APIPE-55; decoding in `euc_asset_pipeline`, the lattice mapping in `euc_terrain_cook` with no
crate edge between them; the API with tests and a doc example, no tool or subcommand; no
settings. Two refinements by the implementer: a RAW decodes without the `import` feature (only
a PNG needs the decoder), and the doc example starts from the decoded samples, since
`euc_terrain_cook` does not link the pipeline (it names `decode_heightmap` in prose).

**Built.**
- `euc_asset_pipeline::decode_heightmap(bytes, raw_size) -> Heightmap { width, height,
  samples: Vec<u16> }`, row by row, top row first. A PNG (by its signature) must be 16-bit
  greyscale: 8-bit is refused with a note to export 16-bit, colour, alpha and palette PNGs at any
  depth with their colour type; it needs `import`. Anything else is a little-endian RAW of
  `raw_size`, or a square of exactly `2 · n²` bytes. Each side is 2 to `MAX_HEIGHTMAP_SIDE`
  (16,385), checked from the header or byte count before anything is allocated.
- `euc_terrain_cook::heightmap_samples(grid, resolution, origin, width, height, samples, min_m,
  max_m) -> SourceSamples<f32>` for `TerrainSourceWriter::heights`: texel `(x, y)` is lattice
  sample `origin + (x, y)` (rows toward +z), one texel a sample, `min_m + v / 65535 · (max_m −
  min_m)` in `f64` rounded once. Refused: a resolution other than 129 or 513, a side past the
  cap, a wrong sample count, a range not finite, flat, inverted or past `MAX_SOURCE_HEIGHT_M`,
  samples off the lattice, and a heightmap that wholly covers no cell. Partly covered edge cells
  are left to the writer's `partly_covered`. A new `TerrainCookError::Heightmap`. The writer's
  record (`heightmap:<path>`, kept beside the file) makes a re-import keep sculpted cells.

**Tests.** Pipeline: `raw_reads_little_endian_with_or_without_a_size`, `bad_raws_are_refused`,
`a_16_bit_grey_png_reads_exactly`, `other_pngs_are_refused_with_their_reason` (8-bit, RGB16,
grey with alpha, RGBA, palette), `an_oversized_png_header_is_refused_before_decoding`,
`a_png_needs_the_importers` (without `import`), and the robustness runs `heightmap png` and
`heightmap raw`. Terrain cook: `the_mapping_ends_are_exact` (with pinned bits),
`each_texel_is_its_lattice_sample_in_every_cell` (257² into four cells, shared edges included),
`an_origin_lands_in_its_cells_and_partial_cells_are_left` (1024²: 49 cells written, 15 partly
covered), `bad_heightmaps_are_refused`, `a_reimport_keeps_a_sculpted_cell`,
`imported_terrain_cooks_to_the_mapped_heights` (through the source files on disk and the tile
cook, within one height step), and the doc example.

**Still open.** Person check: a heightmap exported from a real terrain tool imports with the
expected orientation and heights.

### APIPE-12 v3 cache service and predictive cooking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | APIPE-10 | todo |

**Scope.** In-house cache service with release pinning and replication; pre-cooking what agents are
about to need from task plans.

**Spec.** [Evolution path](../../modules/assets/asset-pipeline.md#evolution-path) v3.

### APIPE-13 Move the `asset_*` agent surface into `euc_asset_pipeline`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Scope.** The `asset_*` tools live in `euc_engine_mcp/src/assets.rs` today. Move them into `euc_asset_pipeline`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_engine_mcp --test assets`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B9, with the Done when line added; record `reviews/done-sweep/APIPE-13.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### APIPE-14 BC6H partitioned modes and multi-mode BC7

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | APIPE-06, LGT-33 | done |

**Scope (as outlined).** In-house encoders for BC6H's two-region (partitioned) modes and BC7's
other modes, and a decoder for all 14 BC6H modes so imported KTX2 BC6H levels decode on the CPU.
Mode 11 alone roughly matches `intel_tex_2`'s very fast profile (APIPE-06 review).

**The BC6H half is LGT-33's.** LGT-33 (lighting build spec) built the decoder for all 14 BC6H
modes and the two-region encoder for captures and lightmaps, and its target here: on the
crossed-channel image in `bc6h_round_trip_error_bound` a mean of 0.0278 stops against the
target's 0.029. Its worst texel (0.217 stops) is above the target's 0.18; LGT-33 records that as
an open item, now APIPE-40, and this WP does not reopen it. What remains here is multi-mode BC7.

**Goal.** BC7 textures cook with every mode that pays for colour, colour with alpha, and packed
linear data, chosen per block by error, in an in-house encoder that gives the same bytes on every
machine and worker count. A project setting trades cook time for quality, and `fast` keeps
today's mode 6 bytes.

**Read first.** This module spec's Implementation status (the BC7 and BC6H paragraphs, APIPE-06
and LGT-33); APIPE-06 above and its Review note; LGT-33 in the lighting build spec;
`euc_asset_format/src/bc.rs` (the BC7 mode 6 and BC6H decoders, the partition tables) and
`euc_asset_pipeline/src/texture.rs` (`bc7_encode_block`, `cook_texture`, the BC tests);
`settings.rs` and `cook.rs` (`PipelineSettings`, `Ctx`, the cache key's texture inputs); the
renderer's `tests/texture.rs` (`bc6h_every_mode_matches_the_gpu`). The format: the Khronos Data
Format Specification's BC7 section (D3D11's "BC7 Format" gives the same tables).

**Change.** `euc_asset_format/src/bc.rs`: the BC7 mode table, the 64 two-subset and 64
three-subset partitions with their anchors, `Bc7Block` with `pack`/`unpack`, and
`bc7_decode_block` for all eight modes. `euc_asset_pipeline`: `texture.rs` (the multi-mode
encoder, `Bc7Quality`, `TextureCookOptions`, `cook_texture_with`, the quality tests),
`settings.rs` (`cook.bc7_quality`), `cook.rs` (the setting to every texture cook and into the
key), `lib.rs` (exports). `euc_renderer/tests/texture.rs`: every BC7 mode against the GPU. The
settings file, this module's spec, `progress.md` row 8.

**Modes.** Mode 6 (one subset, RGBA 7.7.7.7 with a p-bit each, 4-bit indices) stays the base.
Opaque blocks add modes 1 and 3 (two subsets, 64 partitions: 6-bit colour and 3-bit indices,
or 7-bit colour and 2-bit indices) for blocks with two colours or an edge; modes 0 and 2 (three
subsets: 16 partitions of 4-bit colour and 3-bit indices, 64 of 5-bit and 2-bit) for blocks
with three; and modes 4 and 5 (one subset, one channel rotated into the alpha slot with its own
indices) for blocks whose channels vary independently, which is what packed masks (occlusion,
roughness, metalness) and two-channel data look like. Blocks with alpha use modes 4, 5, 6 and 7
(two RGBA subsets). Normal maps stay BC5, which holds two channels at 8 bits each and beats any
BC7 mode on them; a normal map cooked as linear BC7 gets modes 4 and 5. Modes 0 to 3 decode
alpha as 255, so they are tried only when every texel's alpha is 255.

**API.**

```rust
// euc_asset_format::bc
pub struct Bc7Mode { pub subsets: u8, pub partition_bits: u8, pub rotation_bits: u8,
    pub selector_bits: u8, pub color_bits: u8, pub alpha_bits: u8,
    pub endpoint_pbits: bool, pub shared_pbits: bool, pub index_bits: u8, pub index2_bits: u8 }
pub const BC7_MODES: [Bc7Mode; 8];
pub const BC7_PARTITIONS2: [u16; 64];      // bit i set: texel i in subset 1
pub const BC7_PARTITIONS3: [u32; 64];      // two bits a texel
pub const BC7_ANCHORS2: [u8; 64];
pub const BC7_ANCHORS3: [[u8; 2]; 64];
pub fn bc7_subset(subsets: u8, partition: u8, texel: usize) -> usize;
pub struct Bc7Block { pub mode: u8, pub partition: u8, pub rotation: u8, pub selector: u8,
    pub endpoints: [[[u8; 4]; 2]; 3], pub pbits: [[u8; 2]; 3],
    pub indices: [u8; 16], pub indices2: [u8; 16] }
impl Bc7Block {
    pub fn pack(&self) -> [u8; 16];
    pub fn unpack(block: &[u8; 16]) -> Option<Self>;   // None for the reserved mode 8
    pub fn decode(&self) -> [[u8; 4]; 16];
}
pub fn bc7_decode_block(block: &[u8; 16]) -> Result<[[u8; 4]; 16], FormatError>; // every mode

// euc_asset_pipeline
pub enum Bc7Quality { Fast, #[default] Balanced, Thorough }
pub struct TextureCookOptions { pub bc7: Bc7Quality }
pub fn bc7_encode_block(texels: &[[u8; 4]; 16]) -> [u8; 16];          // mode 6, unchanged
pub fn bc7_encode_block_with(texels: &[[u8; 4]; 16], quality: Bc7Quality) -> [u8; 16];
pub fn cook_texture_with(texture: &TextureIr, usage: TextureUsage, compression: Compression,
    mips: bool, options: &TextureCookOptions) -> Result<CookedTexture, AssetError>;
// cook_texture is cook_texture_with(.., &TextureCookOptions::default())
pub struct PipelineSettings { /* .. */ pub bc7_quality: Bc7Quality }
```

`bc7_encode_block` keeps its mode 6 bytes, because the lightmap bake and the impostor step call
it under their own step versions; moving them to the multi-mode encoder is their owners' change.
A reserved mode 8 block decodes to zeros in every channel, as the format says and the GPU does,
where today's decoder refuses every mode but 6.

**Steps.**
1. The format side: the mode table, partitions, anchors, `Bc7Block` and the decoder, with
   table tests (every mode's fields add up to 128 bits; each anchor lies in its subset; the
   first 32 two-subset partitions and anchors equal BC6H's) and pack/unpack round trips.
2. The renderer test: random blocks of every mode, partition, rotation and selector, sampled on
   the GPU and compared with the CPU decode byte for byte.
3. The encoder. One routine fits a subset in any mode: a principal axis (power iteration on the
   covariance), the extremes along it, every p-bit choice the mode allows, quantised to the
   endpoint that expands nearest, then every texel's best index by exhaustive search, and
   least-squares refits while they lower the error. Partitions are ranked by the error of the
   best line through each subset, which no palette on a line can beat; the best few per mode
   are fitted, and a mode is skipped when its estimate already loses to the best block found.
   Modes 4 and 5 try each rotation, mode 4 each index selector. The block with the least
   squared error wins, the earliest candidate on ties; each subset's anchor index is oriented.
4. `Bc7Quality`: `fast` writes mode 6 alone (today's bytes); `balanced` tries every mode above
   with the best two partitions a partitioned mode; `thorough` the best eight and one more
   refit. `cook.bc7_quality` reads into `PipelineSettings`, passes through `Ctx` to every
   texture cook (standalone and embedded), and enters the cache key of textures and scenes when
   it is not `balanced`.
5. `TEXTURE_PROCESSOR_VERSION` 4 to 5. Update the goldens the new bytes move.
6. Measure and pin (below); the module spec, `progress.md`, the Built paragraph.

**Tests.**
- `bc7_tables_hold` (format): field widths, anchors in their subsets, BC6H's tables a prefix.
- `bc7_blocks_round_trip` (format): `Bc7Block::unpack(pack(b)) == b` for random blocks of every
  mode; a reserved block decodes to zeros; mode 6 blocks decode as before.
- `bc7_every_mode_matches_the_gpu` (renderer): exact byte equality on the GPU's own decoder.
- `bc7_multi_mode_quality` (pipeline): on generated images (smooth gradients, independent
  channels, hard-edged shapes in two and three colours, colour with an independent alpha, a
  packed mask), the PSNR, alpha error and the modes used, for `fast`, `balanced` and
  `thorough`, pinned as lower bounds just under the measured values; `balanced` never worse
  than `fast` on any block.
- `bc7_encode_is_deterministic`: a hash of the bytes of 400 generated blocks per quality is
  pinned, and an encode on eight threads gives the same bytes as on one.
- `bc7_quality_setting_reads`, and a key test: `cook.bc7_quality` changes texture keys only.
- `blocks_encode_alike_on_any_worker_count`: a level's blocks over a pool give one thread's
  bytes; `bench_bc7_4k` records the budget row's seconds.
- The cook goldens whose BC7 bytes move are re-pinned, each listed as a Person check.

**Settings.** `cook.bc7_quality` (Choice `fast`, `balanced`, `thorough`; default `balanced`;
Project; `live: true`).

**Done when.** `cargo test -p euc_asset_format -p euc_asset_pipeline`; `cargo test -p
euc_renderer --test texture`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask --
ci`.

**Review.** Do not use `intel_tex_2` in the cook: its ISPC binaries pick an instruction set at
runtime, so cooked bytes, and with them artifact hashes, would differ between machines. The
encoder is plain integer arithmetic and f32 steps in a fixed order (no fused multiply-add, no
SIMD dispatch, no `powf`), so it gives the same bytes everywhere. Every BC7 texture re-cooks
once with the new version. CI time stays small: the quality tests run on small images.

**Spec.** [asset-pipeline](../../modules/assets/asset-pipeline.md), the BC7 and BC6H paragraphs
in Implementation status.

**Built (review).** Provisional on: none (APIPE-06 is done; LGT-33, which built the BC6H half,
is at review and nothing here depends on it).

- **Format.** `euc_asset_format::bc` gains `Bc7Mode`/`BC7_MODES`, `BC7_PARTITIONS2` and
  `BC7_PARTITIONS3` with `BC7_ANCHORS2`/`BC7_ANCHORS3`, `bc7_subset`, `bc7_anchor`,
  `bc7_unquantize`, `bc7_weights`, and `Bc7Block` (`pack`, `unpack`, `endpoint`, `decode`).
  `bc7_decode_block` decodes every mode; a reserved mode 8 block (first byte 0) decodes to zeros
  in every channel, as the format and GPUs do, where it and modes 0 to 5 and 7 were errors.
  `bc7_every_mode_matches_the_gpu` samples 2,064 random blocks of all eight modes and the
  reserved one on lavapipe and compares every texel byte for byte with the CPU decode.
- **Encoder** (`euc_asset_pipeline/src/bc7.rs`). As the Steps say: mode 6 first (the old
  encoder), then modes 4 and 5, then 1, 3, 0 and 2 on opaque blocks or 7 on blocks with alpha;
  each candidate is packed, decoded and kept only with strictly less squared error, so no block
  is worse than mode 6 (`bc7_multi_mode_never_does_worse_than_mode6`). Partition ranking uses
  exact integer moments and six steps of power iteration; texel indices of 3 and 4 bits come
  from an integer projection and the entries either side of it, 2-bit ones from a full search.
  Choices made for cook time, measured on this container: `balanced` picks each endpoint's
  p-bit by how close it quantises (`thorough` fits every choice), fits only the rotation with
  the lowest colour-line bound in modes 4 and 5 (`thorough` all four), and keeps mode 6 where
  its block error is at most 128, a block PSNR of about 45 dB past which the other modes'
  gains are not visible; on smooth content that makes `balanced` cost what `fast` does (5.5 µs
  a block against 5.4) and gives the same bytes. Without these `balanced` cost 150 µs a block
  on hard content; with them 30 to 73.
- **Determinism.** Integer error sums and moments; f32 only in the axis, endpoints and
  least squares, each step correctly rounded in a fixed order (no `mul_add`, no SIMD dispatch,
  no transcendental function); ties go to the earlier candidate. `bc7_encode_is_deterministic`
  pins an FNV hash of 240 generated blocks' bytes for each quality, the same in debug and
  release, and checks eight threads give the bytes one does.
- **Quality** (`bc7_multi_mode_quality`, generated 64 × 64 images, RGB PSNR `fast` → `balanced`,
  pinned 0.01 dB under the measured values): gradient 47.36 → 47.36; independent channels
  17.83 → 26.17; shapes 25.87 → 51.64; cutout 36.85 → 42.11 (alpha 40.77 → 50.34 dB, worst
  10 → 4); mask 23.43 → 30.92 (alpha 21.29 → 29.08, worst 64 → 33); normals 29.82 → 38.34.
  `thorough` on each image's 32 × 32 corner: 48.80, 26.22, 62.32, 42.41 (alpha 48.99), 30.95
  (alpha 29.20), 38.73. `bc7_meets_its_error_bound`'s independent-channel image: about 34 dB and
  a worst texel of 32 with mode 6, now 41.6 dB and 7 (bounds raised to 41 dB and 8).
- **Speed** (release, one thread, µs a block; `fast` / `balanced` / `thorough`): gradient
  5.4 / 5.5 / 332; independent 8.1 / 73 / 116; shapes 7.2 / 30 / 233; cutout 6.2 / 52 / 175;
  mask 6.1 / 41 / 55; normals 5.9 / 71 / 128. The new tests take about 5 s in a debug build.
- **One texture over the cook's pool.** `TextureCookOptions::jobs` (an `Arc<JobSystem>`; the
  cook passes its own, which `Cooker` now holds in an `Arc`) spreads a level's BC7, BC5 and
  BC6H blocks over the pool with `JobSystem::parallel_chunks_mut`, 1,024 blocks a job; each
  block is encoded from its own texels into its own slot, so the bytes are the same on any
  worker count (`blocks_encode_alike_on_any_worker_count`: no pool, one worker and four, for
  BC7 at each quality, BC5 and BC6H, with eight-block jobs in test builds so small images
  split). The pool helps with nested waits, so a texture cooking inside a cook job cannot
  deadlock it. No new dependency; `euc_verify_harness` is a dev-dependency for the bench.
- **Bench.** `tests/bench_bc7.rs::bench_bc7_4k` (ignored; run with `--release -- --ignored`)
  takes `euc_verify_harness::bench::exclusive()` and records seconds for the existing budget
  row; `budgets-sync --check` passes.
- **Setting.** `cook.bc7_quality` (`fast`, `balanced`, `thorough`; default `balanced`; `live`)
  reads into `PipelineSettings::bc7_quality`, reaches both texture cooks (standalone and a
  scene's embedded images) through `TextureCookOptions`, and enters the keys of textures and
  scenes in block-compressing targets when it is not `balanced`
  (`bc7_quality_changes_texture_keys_only`).
- **`intel_tex_2` not compared.** It links prebuilt ISPC kernels for x86 only, and a test-only
  dependency would put them and their crates into the shared `Cargo.lock` and every developer's
  test build for one measurement; the target here is relative to today's mode 6 instead.
- **Version.** `TEXTURE_PROCESSOR_VERSION` 4 → 5: every source's cook key moves (all keys carry
  every processor's version), so every texture, and every other source, re-cooks once.
  `bc7_encode_block` (mode 6) keeps its bytes, so the lightmap bake's and the impostor step's
  outputs and keys are unchanged.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-A.md P7 (ship it in a release note for projects with large cooked caches). Every BC7 texture re-cooks with `TEXTURE_PROCESSOR_VERSION` 5, and its bytes
  and artifact hash change; every cache entry from version 4 misses once.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-A.md P8. The re-pinned goldens: `a_png_key_is_pinned_and_sheets_key_on_their_own_input`
  (the PNG's key) and `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default`
  (the PNG's, scene's and sound's keys), both moved only by the processor version; the new
  pins in `bc7_encode_is_deterministic` and `bc7_multi_mode_quality`; and
  `bc7_meets_its_error_bound`'s raised bounds.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-A.md P9. `GOOD_ENOUGH` (128, about 45 dB a block) trades invisible quality on smooth
  content for cook time in `balanced`; `thorough` has no such cut.
- `bench_bc7_4k` is over its 1.5 s target, under its 4 s hard limit by scaling: on this
  container (4 cores) a 4096 x 4096 texture-like image with all 13 levels cooks at `balanced`
  in a median of 8.0 s over 5 samples; scaled to the budget's 16 cores that is about 2.0 s.
  Content harder than it (every block an edge or independent channels, 30 to 73 µs a block)
  would take up to about 100 core-seconds, 6 s on 16 cores, over the hard limit; `fast` stays
  near 0.5 s on 16 cores. A sample on 16 cores, and faster fitting for hard blocks, are
  follow-ups (APIPE-39).
- The lightmap bake (`euc_lighting_bake`) and the impostor step still call mode 6
  (`bc7_encode_block`); moving them to `bc7_encode_block_with` changes their bytes and is their
  owners' change, with their step versions.
- Carried to APIPE-40 (delegated review, Decision Maker, 2026-11-28, reviews/done-sweep/batch28-ruling.md row 16): BC6H's worst texel on the crossed
  channels (0.217 stops against 0.18).
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md` and `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-APIPE-14.md`); held until LGT-33 was marked, which this change does; P7 and P9 met, P8 approved; carries: `bench_bc7_4k` to VER-20, the BC6H worst case to APIPE-40; record `reviews/done-sweep/APIPE-14.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`) and at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`), both "ci ok". Every dependency is `done`.

### APIPE-15 Cook colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | PHYS-04, APIPE-04 | done |

**Goal.** A mesh's import settings choose `collision` (`none`, `hull`, `decompose`, `trimesh`), and
the cook writes a `.mphys` sub-asset through `euc_physics_cook`, so packages carry cooked, budgeted
colliders.

**Decision.** `reviews/phys04-collider-cooking-decision.md`, sections 5.3 and 5.4.

**Steps.** A built-in collider step (type `euc.collider`) fed from the cooked mesh's IR; the
`physics.cook_*` settings as project defaults, per-asset `max_hulls` within them; the key, the
`PerHost` rule for hull and decompose, `host_math_collider` in the cook report and `manifest.ron`,
and the two build-id fields; budget failures as cook errors naming the rule; `Content` returns a
collider's bytes for `CookedShapeRef::decode`.

**Tests.** `collider_cook_twice_identical`, `collider_hash_is_content_hash`,
`collider_key_tracks_settings_and_host_math` (host math only for hull and decompose),
`collider_budget_failure_names_rule`, `build_id_names_collider_cooker`.

**Settings.** The seven `physics.cook_*` rows get `live: true`.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Mesh-sourced colliders are a built-in step (record 5.1); terrain, world and fracture
cooks stay in their modules.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B9; record `reviews/done-sweep/APIPE-15.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### APIPE-16 Data images with exact texels

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | done |

**Goal.** An image that carries data rather than colour (a collision or cost map, a mask, a
lookup table) reaches the game with every texel exactly as authored, in dev and packaged builds,
on every cook target.

**Read first.** `euc_asset_pipeline/src/ir.rs` (`TextureUsage`), `texture.rs` (`cook_texture`,
the format table), `cook.rs` (`texture_usage`, `CookTarget`), `content.rs` (`texture`,
`cooked_texture`); the asset-pipeline spec's texture section. The motivating case is a PNG whose G
channel is a collision class. Background (optional, outside this repository): the requesting
game's notes; this WP is complete without them.

**Change.** `ir.rs`, `texture.rs`, `cook.rs`, `content.rs`; the module spec's texture section and
Implementation status; `progress.md` row 8.

**API.**

```rust
pub enum TextureUsage {
    Color,
    Normal,
    Linear,
    /// Data: cooked as RGBA8, linear, one level, never block-compressed, on every target.
    Data,
}
```

The importer setting `usage: "data"` selects it; there is no name suffix for it. `Content::texture`
on a data image returns `Pixels::Rgba8` with the authored bytes and `srgb: false` from a folder and
from a package alike.

**Steps.** Add the variant and its string; map `(_, Data, _)` to `Rgba8` with no mips in
`cook_texture` before the compression match; refuse HDR, JPEG and 16-bit PNG sources for `Data`
with a clear error (data images are 8-bit and lossless; palette and grey PNGs expand exactly); keep the DDC key including usage so changing it recooks.

**Tests.** `data_image_survives_a_block_cook` (a generated image with every byte value in each
channel cooks under `pc-client` to identical bytes); `data_image_has_one_level`;
`content_texture_reads_data_exactly` (folder and cooked content return the same bytes);
`lossy_or_wide_data_sources_are_refused` (EXR, JPEG and 16-bit PNG).

**Settings.** None.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** No existing usage changes its cooked bytes; the renderer's texture upload accepts the
format (it already uploads RGBA8). Every `match` on `TextureUsage` in the workspace handles `Data`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B10; record `reviews/done-sweep/APIPE-16.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### APIPE-17 Sprite sheet importer (Aseprite)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | REND-22 | done |

**Goal.** A sprite sheet description (`.sheet.json`) exported from Aseprite, with its PNG, imports
and cooks into an engine-owned sprite sheet: a regridded RGBA8 texture laid out as REND-22's
`SpriteSheet` expects, plus clips with frame durations, play modes, repeats and events, so a 2D game
loads a sheet from its folder or its package with one call. Plain `.json` files stay plain files.

**Read first.** `euc_asset_pipeline/src/lib.rs` (`AssetFormat`: one variant per extension, `of`,
`kind`, `imported`); `cook.rs` (`importer_for`, `register_source`, `plain_sources`, steps, cache
keys); `image_import.rs` and `raster.rs` (PNG decode, `check_size`, `MAX_IMAGE_PIXELS`);
`content.rs` (`locate`, `read`, `texture`, the package path); `euc_asset_db/src/record.rs`
(`types`); `tests/robustness.rs`; `euc_renderer`'s canvas after REND-22 (`SpriteSheet`,
`DirectionOrder`, `with_bounds`); the asset-pipeline spec's What to build items 1 and 2 (one
importer per extension) and Implementation status; module rules 1, 2 and 5 of this build spec.

**Change.** `euc_asset_pipeline/src/lib.rs` (`AssetFormat::Json`, `AssetFormat::SpriteSheet`);
`euc_asset_db/src/record.rs` (`types::SPRITE_SHEET`); `euc_asset_pipeline/src/sprite_sheet.rs`
(new: IR, Aseprite reader, regrid, cook format); `cook.rs`, `content.rs`; `tests/robustness.rs`
(the importer joins the runs); `euc_renderer`'s `canvas/sheet.rs` (`SpriteSheet::from_ir`); the
asset-pipeline spec's Implementation status (the two formats, the `.sheet.json` convention, the
mapping table below); the renderer spec's Pixel canvas subsection (one line for `from_ir`);
`progress.md` rows 8 and 16.

**API.**

```rust
// euc_asset_db
pub mod types {
    // existing constants, and:
    /// A cooked sprite sheet: a regridded RGBA8 texture and its clips (APIPE-17).
    pub const SPRITE_SHEET: &str = "euc.sprite_sheet";
}

// euc_asset_pipeline
pub enum AssetFormat {
    // existing variants, and:
    /// `.json`: plain JSON data, packed as it is. No importer reads a file by this extension.
    Json,
    /// `.sheet.json`: a sprite sheet description, read by the sprite sheet importer.
    SpriteSheet,
}

/// A sprite sheet the engine owns: frames of one size on a grid, `directions` rows per clip,
/// clips stacked down the texture (REND-22's layout).
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteSheetIr {
    /// sRGB RGBA8, straight alpha, `texture_size` texels.
    pub rgba: Vec<u8>,
    pub texture_size: [u32; 2],
    pub frame: [u32; 2],
    /// 1, 2, 4, 8 or 16.
    pub directions: u32,
    /// REND-22's `DirectionOrder` fields: row 0's angle (radians from +x toward +y) and whether
    /// rows turn clockwise on screen.
    pub first: f32,
    pub clockwise: bool,
    pub anchor: [i32; 2],
    pub clips: Vec<ClipIr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipIr {
    pub name: String,
    /// Milliseconds each frame shows.
    pub durations_ms: Vec<u32>,
    pub mode: ClipMode,
    /// How many times it plays; `None` loops forever.
    pub repeat: Option<u32>,
    pub events: Vec<ClipEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipMode { Forward, Reverse, PingPong, PingPongReverse }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipEvent {
    pub name: String,
    /// The frame (within the clip) the event lands on.
    pub frame: u32,
}

impl ClipIr {
    /// The frame shown `elapsed_ms` after the clip starts. Integer arithmetic only.
    pub fn frame_at(&self, elapsed_ms: u64) -> u32;
    /// Events whose frame starts in `(from_ms, to_ms]`, in order, across loops.
    pub fn events_between(&self, from_ms: u64, to_ms: u64) -> Vec<&ClipEvent>;
}

impl Content {
    /// A sprite sheet, from a folder (imported as the cook does) or from a package.
    pub fn sprite_sheet(&self, path: &str) -> Result<SpriteSheetIr, AssetError>;
}

// euc_renderer
impl SpriteSheet {
    /// Uploads the sheet's texture to `canvas` and returns the sheet, with opaque bounds.
    pub fn from_ir(canvas: &Canvas2d, ir: &SpriteSheetIr) -> Result<SpriteSheet, String>;
}
```

**Steps.**
1. Formats. `AssetFormat::of` checks the `.sheet.json` suffix (ignoring case) before the plain
   extension, as it special-cases `.jpeg`. `Json` is `AssetKind::Data` and not `imported()`, so a
   `.json` file stays what it is today: a plain file the cook packs as it is and
   `Content::read`/`text` return. `SpriteSheet` is imported: `importer_for` returns
   `(types::SPRITE_SHEET, "sprite_sheet", SPRITE_SHEET_IMPORTER_VERSION)`.
2. Producer. The importer reads Aseprite's JSON export: the top-level `meta.app` is
   `https://www.aseprite.org/`. It refuses any other producer with an error naming the file and
   the `meta.app` it found. A later importer for another producer (APIPE-18) joins behind the same
   format.
3. Parse with `serde_json` into private structs; the hash form keeps document order with a map
   visitor. Check every size before allocating: the JSON at most 16 MiB, at most 65,536 frames,
   and the regridded texture at most 8192 a side (wgpu's default 2D texture limit) and within
   `MAX_IMAGE_PIXELS`.
4. Map Aseprite to the sheet:

   | Aseprite | Sheet |
   |---|---|
   | `frames` as an array or a hash (both read; a hash in document order) | the frames, in order |
   | `sourceSize` | the frame size; every frame must share it |
   | `frame`, `spriteSourceSize`, `rotated` | where to copy each frame from; trimmed frames return to their place; `rotated: true` is refused |
   | `duration` | `durations_ms` |
   | `meta.frameTags[].name` | `clip` for one row, or `clip/<n>` for direction row `n` (0-based); every clip has every row, each with the same frame count; the row count must be 1, 2, 4, 8 or 16 |
   | `meta.frameTags[].direction` | `ClipMode` (`forward`, `reverse`, `pingpong`, `pingpong_reverse`) |
   | `meta.frameTags[].repeat` | `repeat`, from a number or a numeric string; absent or empty is `None` |
   | `meta.frameTags[].data` | events, as `event: name@frame, name@frame` |
   | `meta.slices[]` named `anchor` | `anchor`, from its first key (bounds origin plus pivot); otherwise the importer setting `anchor`; otherwise bottom centre |
   | `meta.image` | the PNG, a file in the JSON's folder or below (absolute paths and `..` are refused), recorded as a build reference |
   | no `frameTags` at all | every frame is one clip named `default` |
   | frames outside every tag, in a file with tags | left out, with a warning |

   Importer settings, in the asset's `.meta`: `directions` (overrides the count found from tags),
   `direction_first` (radians, default π/2) and `direction_clockwise` (default false), giving
   REND-22's `DOWN_CCW` by default; `anchor`.
5. Decode the PNG through the image importer's decoder and limits, then regrid: columns are the
   longest clip's frame count, rows are clips times directions, and each frame is copied to its
   cell with its trim offset; unused cells stay transparent.
6. Cook to `MSPR` version 1: a header, the IR's fields in a fixed little-endian layout (floats as
   their bits), then the RGBA bytes as they are. The package's block compression compresses them,
   so the record does not compress them again. Never block-compressed, on every target: pixel art
   keeps its exact texels. The cache key holds the importer version, both sources' hashes and the
   settings. The PNG is a build reference of the sheet in the asset database, so `HotReload`
   re-cooks the sheet when the PNG changes.
7. `Content::sprite_sheet` reads from a folder (imports as the cook does) or a package; `locate`
   maps `.sheet.json` to `types::SPRITE_SHEET`.
8. `SpriteSheet::from_ir` checks the IR against REND-22's `new`, uploads the texture and runs
   `with_bounds`.
9. Playback. `frame_at` and `events_between` use integer milliseconds only, so simulation code may
   call them. Ping-pong does not repeat its end frames (0 1 2 1 0 1 2 …). The spec states what
   `repeat` counts for the ping-pong modes, as Aseprite plays them.

**Tests.**
- Importing:
  - `aseprite_array_and_hash_give_the_same_sheet`;
  - `trimmed_frames_return_to_their_place`;
  - `direction_rows_come_from_tag_names`;
  - `a_clip_missing_a_row_is_refused`;
  - `direction_counts_follow_rend22` (three rows refused);
  - `events_and_modes_come_from_tags` (`repeat` as a number and as a string);
  - `anchor_from_slice_setting_or_default`.
- Refusals:
  - `non_aseprite_sheet_is_refused` (a `.sheet.json` from another producer fails, naming the
    file);
  - `rotated_frames_are_refused`;
  - `oversized_sheets_are_refused_before_allocating`;
  - `image_outside_the_folder_is_refused`.
- Formats:
  - `sheet_json_is_its_own_format` (`AssetFormat::of` for `a.sheet.json`, `A.SHEET.JSON` and
    `a.json`);
  - `plain_json_stays_a_plain_file` (a `.json` beside the sheet is packed as it is, and
    `Content::text` reads it from the folder and the package).
- Playback, cook and content:
  - `frame_at_and_events_between` (each mode, repeat, across a loop);
  - `sheet_cook_twice_identical`;
  - `png_is_a_build_reference_of_the_sheet`;
  - `content_sprite_sheet_folder_matches_package`;
  - `from_ir_matches_new_and_bounds` (renderer).

The robustness runs gain the sprite sheet importer (JSON and PNG mutations). Every fixture is
generated by the tests (module rule 5).

**Settings.** None in the module settings; the per-asset importer settings above live in asset
metadata, as other importers' do.

**Done when.** `cargo test -p euc_asset_db`; `cargo test -p euc_asset_pipeline`;
`cargo test -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.**
- No panics or unbounded allocations on hostile JSON.
- The cook is deterministic. The texture is never block-compressed, and the record does not
  compress what the package compresses.
- Plain `.json` files behave exactly as before.
- `Content` returns the engine's format, not Aseprite's.
- No third-party files in fixtures; the robustness test covers the importer.

**Built.** `sprite_sheet.rs` holds the IR, the Aseprite reader, the regrid and the `MSPR` v1
record; `AssetFormat::Json` and `AssetFormat::SpriteSheet` (`ALL` is 23) with `of` checking
`.sheet.json` first; `types::SPRITE_SHEET`; the cook branch, which reads the PNG through the step's
own file reads and records it as a build edge; `Content::sprite_sheet`; `SpriteSheet::from_ir`,
which removes the texture again when `with_bounds` fails. The frame list is read by a visitor
that stops at 65,536 frames before allocating more. Beyond the 8192-a-side and
`MAX_IMAGE_PIXELS` checks, the regridded texture may be at most `SHEET_GROWTH` (16) times the
PNG's pixels or `SHEET_PIXEL_FLOOR` (1024 by 1024), whichever is larger, so a small hostile file
cannot ask for a large allocation; real sheets regrid into about the same area. Its error names
the floor and the fix (export without Trim or Merge duplicates, or split the sheet). Hostile
input is bounded before anything is collected per frame: clips are capped at
`MAX_SHEET_SIDE / frame height` while the tags are gathered (names found through a map), rows
are kept as frame ranges, and the side, pixel and growth checks run on the layout from the tags'
spans alone. A direction row above 15, an anchor slice past `i32`, a `direction_first` that is
not a finite `f32` and an image that is not a PNG are refused; the record's size check and clip
playback use checked or saturating arithmetic. `repeat` on a
ping-pong clip counts one-way passes, as Aseprite plays them (`repeat: 2` plays 0 1 2 1 0). The
sheet's per-asset settings join the cache key, and `SPRITE_SHEET_IMPORTER_VERSION` joins the
versions string, so a change to the importer version recooks every asset, not only sheets; a
sheet-only key input is a possible follow-up. `clips_and_directions_regrid_to_rend22_rows` pins the regrid to REND-22's
row rule (`clip * directions + direction`), which REND-22's own tests pin on its side. A flipped
sheet quad mirrors the frame inside its rectangle, so with an anchor off the frame's centre the
feet move by `frame width − 2 · anchor x`; a game that mirrors such a sheet places the quad at
the mirrored anchor, and a `quad_flipped` on `SpriteSheet` is a possible follow-up. No golden
changed.

APIPE-20 has since retired part of what this paragraph describes: the regrid, `SHEET_GROWTH`,
`SHEET_PIXEL_FLOOR`, `clips_and_directions_regrid_to_rend22_rows` and the `quad_flipped`
follow-up. Its Built list (item 4, "Retired", below) says what replaced each.

Every list in the description is bounded as it is read (done-sweep fix). `meta.frameTags` is read
by a visitor that sums the tags' spans as they arrive and stops at `MAX_SHEET_RUN_ENTRIES`;
`meta.slices` and a slice's `keys` stop at 65,536 items; a tag's `repeat` is a scalar-only type
that reads past an array or an object without keeping it and is then refused as "not a count".
Before, these were collected whole before any check, and a 16 MiB description could ask for
256 MiB in one allocation. `long_lists_in_a_description_stay_within_the_allocation_bound`
(`tests/robustness.rs`) fills a description to the 16 MiB limit with each such list in turn and
holds the largest single allocation under 16 MiB.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/combined-pr529-review.md` X3 ("Per WP after the merge"), which closes `reviews/done-sweep/batch7-ruling-a.md`'s item, with the qa-lead sign-off (delegated) for `engine/ci/pre-merge.ron` standing; record `reviews/done-sweep/APIPE-17.md`; merged in #529 (6d5dfd04), with its logs `ci-logs/sweep-batch-ci-79bd5c7c.log`, `ci-logs/sweep-batch-dbg-79bd5c7c.log`, `ci-logs/sweep-batch-targeted-7856e19f.log`, `ci-logs/sweep-batch-targeted-3c0fb178.log`, `ci-logs/sweep-batch-targeted-6dd66f74.log`, `ci-logs/sweep-batch-mutations-7856e19f.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### APIPE-18 Sprite sheets from the engine's own manifest (`.msheet`)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | APIPE-20 | done |

**Goal.** A sprite sheet can be described in the engine's own format: `.msheet`, a RON file that
names its PNG and holds the layout (a grid or a frame table), directions, facing, anchors and
clips. It imports to the same `SpriteSheetIr` as an Aseprite export, cooks to the same `MSPR`
record and loads through the same `Content::sprite_sheet`. Agents, the studio, packers and any
second pixel-art tool write it, and the engine needs no importer per tool. The format is ruled in
`reviews/apipe18-manifest-ruling.md` (section 2; in project files, not this repository), which is binding for the schema, defaults and
errors. Whether pixling writes this format or needs a reader of its own is that ruling's Q1 and is
not this WP.

**Read first.**
- `reviews/apipe18-manifest-ruling.md` section 2 (project files, on the project mount).
- `euc_asset_format/src/sprite_sheet.rs`: `SpriteSheetIr`, `SheetLayout`, `check` and
  `check_sheet_table`.
- `euc_asset_pipeline/src/sprite_sheet.rs`: `import_sprite_sheet`, its limits, the image path
  rule, the default anchor and the bounded list visitors from the done sweep.
- `euc_asset_pipeline/src/lib.rs`: `AssetFormat`, `of`, `ALL` and `importer_for`.
- `euc_asset_pipeline/src/cook.rs`: the sheet branch and `source_key`'s `sprite-sheet` input.
- `euc_asset_pipeline/src/content.rs`: `locate` and `sprite_sheet`.
- `tests/robustness.rs`.
- APIPE-17's and APIPE-20's Built paragraphs.

**Change.**
- `euc_asset_pipeline`:
  - `src/sheet_manifest.rs` (new);
  - `lib.rs` (`AssetFormat::SheetManifest`, `.msheet`, `ALL` grows by one, `importer_for`);
  - `cook.rs` (the sheet branch takes both formats, and the `msheet` key input);
  - `content.rs`;
  - `cook_tests.rs`;
  - `tests/robustness.rs`.
- Module spec:
  - a "Done (sheet manifests, APIPE-18)" paragraph in Implementation status;
  - a `.msheet` bullet in Data formats and schemas;
  - item 2 of What to build names the sheet importers.
- `progress.md`: the asset-pipeline row.

No new crate (`ron` is already a dependency), no new dependency and no protected file.

**API.**
```rust
// euc_asset_pipeline::sheet_manifest
pub const SHEET_MANIFEST_FORMAT: u32 = 1;
pub const MSHEET_IMPORTER_VERSION: u32 = 1;
pub const MAX_SHEET_MANIFEST_BYTES: usize = 16 << 20;

/// An `.msheet` file. Field order, defaults and refusals as the ruling's F2 and F7 say.
pub struct SheetManifest {
    pub format: u32,
    pub image: String,
    pub directions: u32,          // default 1
    pub facing: Facing,           // default (first: Down, clockwise: false)
    pub layout: ManifestLayout,
    pub clips: Vec<ManifestClip>,
}
pub struct Facing { pub first: FirstFacing, pub clockwise: bool }
pub enum FirstFacing { Right, Down, Left, Up, Radians(f32) }
pub enum ManifestLayout {
    Grid { frame: [u32; 2], anchor: Option<[i32; 2]> },
    Table { anchor: Option<[i32; 2]>, frames: Vec<ManifestFrame> },
}
pub struct ManifestFrame { pub rect: [u32; 4], pub anchor: Option<[i32; 2]>, pub offset: Option<[i32; 2]> }
pub struct ManifestClip {
    pub name: String,
    pub durations_ms: Vec<u32>,
    pub mode: ManifestMode,       // default Forward
    pub repeat: Option<u32>,      // None loops forever
    pub runs: Vec<Vec<u32>>,      // table only
    pub events: Vec<ManifestEvent>,
}
pub enum ManifestMode { Forward, Reverse, PingPong, PingPongReverse }
pub struct ManifestEvent { pub name: String, pub frame: u32 }

impl SheetManifest {
    /// Parses and checks everything that needs no image (F7 steps 1 to 6), naming `path`.
    pub fn from_ron(path: &str, text: &[u8]) -> Result<Self, AssetError>;
    /// The canonical text: fixed field order, defaults omitted, one `PrettyConfig`.
    pub fn to_ron(&self) -> String;
    /// Any IR as a manifest naming `image`; frame anchors are written only where they differ
    /// from what the reader would give.
    pub fn from_ir(ir: &SpriteSheetIr, image: &str) -> Self;
}

/// Imports an `.msheet` at `path`, reading its PNG through `read`. Returns the sheet and its warnings.
pub fn import_sheet_manifest(
    path: &str,
    text: &[u8],
    importer: Option<&ImporterMeta>,
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, AssetError>,
) -> Result<(SpriteSheetIr, Vec<String>), AssetError>;
```
The types derive `Clone, Debug, PartialEq`. Their serde shape is the RON in the ruling's F2. The
bounded lists may need hand-written `Deserialize` for those fields: the shape is binding, the
derive is not.

**Steps.**
1. **Format row.** `AssetFormat::SheetManifest` (`"msheet"`). `importer_for` returns
   `(types::SPRITE_SHEET, "msheet", MSHEET_IMPORTER_VERSION)`, and `locate` maps `.msheet` to
   `types::SPRITE_SHEET`. `.ron`, `.json` and `.sheet.json` are unchanged.
2. **Reader.** First a size check. Then a probe for `format` that skips the rest without keeping
   it. Then the full parse with `implicit_some`, unknown fields refused, and every list bounded as
   it is read (ruling F7 step 4). Then the field checks (F7 step 5) and the image path rule (F7
   step 6), which shares the Aseprite importer's helper and messages.
3. **To the IR.** A grid gives `SheetLayout::Grid` with its anchor or the bottom centre. A table
   gives `SheetLayout::Table`, with each frame's anchor from its `anchor`, from the sheet `anchor`
   minus its `offset`, from the sheet `anchor`, or from its bottom centre, in that order (in
   `i64`, within `MAX_SHEET_ANCHOR`). Runs are kept as written, with no merging. Facing comes from
   the named constants or the radians given. Clips give `ClipIr`s in file order.
4. **Image and checks.** Decode the PNG as the Aseprite importer does, with the same limits.
   Refuse a grid whose rows or columns pass the image. Run `SpriteSheetIr::check` and name the
   file. Warn about unused table frames and about `importer` settings in the `.meta`.
5. **Cook and content.** The sheet branch handles both formats. The PNG is a build reference.
   `source_key` adds `.input("msheet", ..)` with `MSHEET_IMPORTER_VERSION` for `.msheet` only, and
   the shared `versions` input does not change. `Content::sprite_sheet` reads an `.msheet` from a
   folder (importing as the cook does) or a package.
6. **Writer.** `to_ron` and `from_ir` as the ruling's F6 says.

**Tests.**
- Importing:
  - `msheet_table_imports_to_the_ir` (the ruling's `blob.msheet`, field by field);
  - `msheet_grid_imports_to_the_ir`;
  - `defaults_fill_what_is_left_out`;
  - `offset_moves_the_anchor`.
- `msheet_and_aseprite_cook_the_same_record`: a generated Aseprite export (trimmed frames, a
  merged duplicate, two directions, a ping-pong with `repeat`, events) and
  `SheetManifest::from_ir` of its IR, written beside the same PNG, cook to identical `MSPR` bytes.
- `to_ron_is_canonical_and_round_trips`: the canonical text of the ruling's two examples is
  pinned, `from_ron(to_ron(m)) == m`, and `to_ron(from_ron(t)) == t`.
- Refusals, each naming the file:
  - `newer_and_missing_format_are_refused`;
  - `unknown_field_is_refused_with_its_position`;
  - `grid_clip_with_runs_is_refused`;
  - `zero_duration_and_zero_repeat_are_refused`;
  - `event_past_its_clip_is_refused`;
  - `anchor_with_offset_and_offset_without_a_sheet_anchor_are_refused`;
  - `non_finite_facing_is_refused`;
  - `image_outside_the_folder_or_not_png_is_refused`;
  - `grid_past_the_image_is_refused`;
  - `table_errors_name_the_file` (an index past the table, a rect outside the image, a wrong run
    count, a duplicate clip name).
- Bounds:
  - `oversized_manifest_is_refused_before_parsing`;
  - `long_lists_in_a_manifest_stay_within_the_allocation_bound` (frames, durations, runs and
    events, each at the 16 MiB limit: the largest single allocation stays under 16 MiB);
  - the refusals that come before the image is read run in every build, against a reader that
    panics if it is called.
- Formats and cook:
  - `msheet_is_its_own_format` (`a.msheet`, `A.MSHEET`; `a.ron` stays `Ron`);
  - `msheet_cook_twice_identical`;
  - `msheet_png_is_a_build_reference`;
  - `msheet_keys_on_its_own_input` (`a_png_key_is_pinned_and_sheets_key_on_their_own_input` still
    passes unchanged, and a `.sheet.json` key is unchanged);
  - `content_msheet_folder_matches_package`.
- Warnings: `unused_table_frames_and_meta_settings_warn`.
- The robustness runs gain the manifest importer (RON mutations).

Every fixture is generated by the tests; no third-party or game files.

**Settings.** None.

**Done when.**
- `cargo test -p euc_asset_pipeline`, and the same with `--no-default-features --lib`
- `cargo test -p euc_asset_pipeline --test robustness -- --ignored`
- `cargo run -p xtask -- ci`

**Review.**
- One IR: nothing an `.msheet` can say is outside `SpriteSheetIr::check`, and every IR the
  Aseprite importer gives writes and reads back (`from_ir`).
- No map anywhere in the schema or the reader. File order is the order.
- Every list is bounded as it is read. No panic on hostile RON.
- No existing cache key changes. `.json`, `.sheet.json` and `.ron` behave exactly as before.
- No tool's or game's names in code, tests or examples.

**Built (review).** `sheet_manifest.rs` holds the API above. The ruling it cites,
`reviews/apipe18-manifest-ruling.md`, is in project files, not the repository, so the schema,
defaults and refusals were derived from this WP's API and steps; delegated review checked them
against its section 2 and found them matching (`reviews/p4-other-ai-prs-ruling.md` §1). The RON shape is serde's for the types above
(struct variants `Grid(..)` and `Table(..)`, arrays as tuples, `implicit_some`), with
`deny_unknown_fields` everywhere and `#[serde(default, skip_serializing_if)]` for each default.
`from_ron` checks the size, probes `format` (missing, zero or newer refused before anything
else), parses with every list bounded by the Aseprite importer's `capped` visitor (65,536 frames,
clips and events in a clip; 131,072 durations and frames in a run; 16 runs), then runs the field
rules and the image path rule, which now takes the field name so the two importers share it and
its messages. The image is decoded by `read_sheet_image`, split out of the Aseprite importer with
its messages unchanged. `to_ron` is ron's pretty printer with a four-space indent, arrays one item
a line and anything three levels deep on one line; the two pinned texts are in the tests.
`FirstFacing::of` names an angle only when its bits equal a named one's. The cook and
`Content::sprite_sheet` pick the importer by format (`import_sheet`). An `.msheet` keys on an
`msheet` input after the `sprite-sheet` one; `msheet_keys_on_its_own_input` pins an Aseprite
sheet's key to its value on `main` at `178b609e`. Tests: 20 in `sheet_manifest.rs` (those before
the image run without the importers, against a reader that panics), 5 in `cook_tests.rs`, and in
`tests/robustness.rs` a manifest mutation run and `long_lists_in_a_manifest_stay_within_the_allocation_bound`.

**Accepted deviations from the ruling's F7** (`reviews/p4-other-ai-prs-ruling.md` §1, condition 2). Neither changes what is accepted. (a) The summed run-entry bound is checked in `check` right after parsing, not as the entries arrive; each run is still capped as it is read, so memory stays proportional to the file (`long_lists_in_a_manifest_stay_within_the_allocation_bound`). (b) The unused-frames warning gives a count, without F7's first eight indices; if the indices are wanted, they go into APIPE-53.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 2: MARK; built in #1079 (`bd38bccc5`). The schema, defaults and refusals match `reviews/apipe18-manifest-ruling.md` section 2 (F1 to F9), checked by `reviews/p4-other-ai-prs-ruling.md` §1 (CONFIRM WITH CONDITIONS); its conditions 1 and 2, the ruling's location and the two F7 deviations, are written above by this marking. The long robustness run (`--test robustness -- --ignored`) and `--no-default-features --lib` (107 tests) pass at `2b25b29c7` (`ci-logs/dm/sweep8-apipe18-2b25b29c.log`). The ruling's Q1 (whether pixling writes `.msheet`) stays Ollie's and is not this WP. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### APIPE-19 Pixel-art colour images with exact texels

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | APIPE-16 | done |

**Goal.** A colour image drawn on the pixel canvas (sprites, tile pages, fonts) reaches the game
with its authored sRGB texels, in folder and packaged builds, on every cook target. Today a colour
PNG cooks to BC7 with mips for `pc-client`, and `Content::texture` returns the decoded blocks, so
packaged pixel art changes. APIPE-16's `usage: "data"` keeps the bytes, but marks them as linear.

**Read first.** `euc_asset_pipeline/src/ir.rs` (`TextureUsage`, its string and its `Wire` impl);
`texture.rs` (`cook_texture`, with APIPE-16's `Data` early return); `cook.rs` (`texture_usage`,
the `types::TEXTURE` and KTX2 branches, `Ctx` and `Ctx::clone_of`, and `source_key` with its
`audio` and `collider` inputs); `content.rs` (`load_texture`, `load_scene`, `uncooked` and
`texture_ir`); `settings.rs` (`PipelineSettings`); `asset-pipeline.settings.ron`, with AUD-12's
`snd.cook_opus` as the precedent; in the module spec, the APIPE-16 paragraph, "Cook graph and
cache keys", and the CVars owned table under "Data formats and schemas".

**Change.** Code: `ir.rs`, `texture.rs`, `cook.rs`, `content.rs`, `settings.rs`, and
`image_import.rs` (the new `decode_pixel_texture` only). Settings: one new setting in
`asset-pipeline.settings.ron`. Module spec: Implementation status, What to build item 5, the CVars
owned table, the order of precedence (in "Cook graph and cache keys"), and Still to do.
`progress.md`: the asset-pipeline row.

If KERN-18 lands first, `TextureUsage` and its wire value live wherever KERN-18 puts the
cooked-texture types, and the folder-read change goes into the module that holds the dev cook.
The API names here are binding. The file paths are hints.

**API.**
```rust
/// Append only: the discriminant is the wire value.
pub enum TextureUsage {
    Color = 0, Normal = 1, Linear = 2, Data = 3,
    /// Exact colour: sRGB RGBA8, one level, never block-compressed, on every target.
    Pixel = 4, // string "pixel"
}
impl TextureUsage {
    /// `Color` and `Pixel`: 8-bit texels are sRGB.
    pub fn is_srgb(self) -> bool;
}
/// `cook.color_images`: how a colour image with no `usage` setting cooks.
pub enum ColorImages { Filtered /* "filtered": today's colour cook */, Exact /* "exact": Pixel */ }
pub struct PipelineSettings { /* ... */ pub color_images: ColorImages }
/// `texture_usage` with the project default: `Exact` turns the colour fallback into `Pixel`.
pub fn texture_usage_in(path: &str, importer: Option<&ImporterMeta>, color_images: ColorImages) -> TextureUsage;
```
`texture_usage(path, importer)` stays, and means `texture_usage_in(.., ColorImages::Filtered)`.

**Steps.**
1. **The usage.** Add `TextureUsage::Pixel` with the string `"pixel"`, and give the enum explicit
   discriminants: the wire value is 4, and 0 to 3 keep their meaning. An older engine that reads a
   pixel texture fails with "bad texture usage", so `MTEX_VERSION` stays as it is.
   `cook_texture(_, Pixel, _, _)` returns one level of `Rgba8Srgb` with the decoded texels
   unchanged, whatever compression and mips the target asks for; HDR input is refused, as `Data`
   refuses it. Every `== TextureUsage::Color` test that means "sRGB" becomes `is_srgb()`
   (`content.rs`'s scene and folder texture reads). `TEXTURE_PROCESSOR_VERSION` does not change,
   because no existing usage changes its bytes.
2. **The project default.** Add `cook.color_images` to `asset-pipeline.settings.ron`, with an
   `// APIPE-19` comment above it: name "Colour images"; help "How a colour image with no `usage`
   setting cooks. Exact keeps its authored sRGB texels, uncompressed and with one level, for pixel
   art; Filtered compresses and mips it as the target asks."; kind Choice, `filtered` ("Filtered")
   or `exact` ("Exact texels"); default `"filtered"`; scope Project; section Cooking; phase 3;
   live; spec "Data formats and schemas". `PipelineSettings::from_values` reads it, and the spec's
   CVars owned table gets its row.
3. **Order of precedence.** `texture_usage_in` uses the project default only where
   `texture_usage` would fall back to colour. The full order: the asset's `.meta` `usage`; a
   per-folder default (future); the name rules (`_n`, `_normal` and `_nrm` give Normal, `.exr`
   gives Linear); the project default; colour. So `usage: "color"` in a `.meta` keeps one image
   filtered in an `exact` project. In an `exact` project, a texture that is `Normal` only because
   of its name (for example `walk_n.png` in a set of direction-named sprites) cooks with a warning
   in `out.warnings` that names the file and the `usage: "pixel"` override.
4. **The cook.** `Ctx` gains `color_images`, filled from `self.settings`, so
   `Cooker::with_settings` honours it as well as `Cooker::new`; `Ctx::clone_of` copies it. The
   `types::TEXTURE` branch uses `texture_usage_in`. A pixel image decodes with `decode_texture`, as
   a colour image does, so PNG, JPEG and any 8-bit source give the folder build's texels. A KTX2
   keeps its own levels; an explicit `usage: "pixel"` on a KTX2 is refused, in the cook and in a
   folder read, and the project default does not apply to KTX2. Textures embedded in a scene are
   unchanged. An external image that a glTF, OBJ or FBX names is a standalone image, so it follows
   the setting: in an `exact` project a 3D prop's external textures cook uncompressed with one
   level unless their `.meta` says `usage: "color"`. Per-folder import defaults are the long-term
   answer for projects with both 2D and 3D content.
   **Cache key.** `source_key` adds `.input("texture-usage", b"pixel")` only for a standalone
   texture job whose resolved usage is `Pixel`, as AUD-12 does with `snd.cook_opus`, and
   `.input("color-images", b"exact")` only for a name-rule `Normal` in an `exact` project, whose
   cook warns where a `filtered` cook does not (the warning is stored with the artifact and
   replayed from the cache, so it needs its own key). Every key of a `filtered` project, and so
   every cached artifact, stays as it is. A `.meta` that already says `usage: "pixel"` (cached as
   BC7 before this WP) gets a new key. A KTX2 keeps its own levels whatever the project default, so
   the default never changes its key.
5. **The folder read.** `Content::texture` and `Content::cooked_texture` read a pixel image as one
   level of sRGB RGBA8, through `is_srgb()`, and refuse what the cook refuses for `Pixel`: HDR
   (EXR) and KTX2, with the cook's message. `Content` reads no project settings, so a folder read
   works out the usage from the name and the `.meta` only, and `uncooked` reports that usage: an
   explicit pixel image reports `Pixel`, a data image `Data`, and an image that is `Pixel` only by
   the project default `Color`. Every one gives the package's texels, format, levels and `srgb`.
6. **Mips and sampling.** `Pixel` does not imply nearest sampling: the canvas and materials own
   their samplers (the canvas already samples nearest). It has one level because the canvas
   samples level 0 only. Runtime code must not choose sampling or behaviour from the usage, which a
   folder read and a package can report differently. Mips for pixel textures on meshes are a
   possible follow-up.

**Tests.**
- `pixel_image_survives_a_block_cook`: a generated image with every byte value, `usage: "pixel"`,
  cooked for `pc-client` (BC7, mips) and `editor` (uncompressed): one level of `Rgba8Srgb` with the
  source bytes, and `texture_ir` returns them with `srgb: true`; `cook_texture` gives the same for
  every compression and mips choice.
- `exact_projects_cook_colour_images_exactly`: with `cook.color_images: "exact"`, a plain PNG
  cooks as `Pixel`; `walk_n.png` stays `Normal` with the name warning, also from the cache; a
  `.meta` with `usage: "color"` stays BC7; an `.exr` stays `Linear`; a KTX2 keeps its levels; a
  glTF's external PNG cooks as `Pixel`. With `filtered`, the PNG cooks to `Bc7Srgb` and
  `walk_n.png` has no warning.
- `color_images_leaves_filtered_keys_alone`: a `filtered` cook and a cook with no setting hit the
  same keys for every source; an `exact` cook misses exactly the plain PNG and the name-rule normal
  map.
- `pixel_folder_and_package_reads_match`: an explicit `.meta` pixel image and a project-default
  pixel image, folder against package, through `Content::texture` (texels and `srgb`) and
  `Content::cooked_texture` (format, level count and bytes), with each read's usage as Step 5 says.
- `pixel_refuses_hdr_and_ktx2`: an EXR and a KTX2 with `usage: "pixel"` are refused by
  `decode_pixel_texture`, the cook and a folder read, with a message that names the pixel image.
- `texture_usage_wire_round_trip`: each of the five usages round-trips, with the values 0 to 4.
- `color_images_setting_reads`: `from_values` reads `"exact"` and `"filtered"`, and an unknown
  value falls back to `filtered`.

**Settings.** `cook.color_images` (live).

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** No existing usage changes its cooked bytes or its cache key in a `filtered` project.
Every `match` on `TextureUsage`, and every comparison with `Color`, handles `Pixel`. The setting
changes only standalone images that fall back to colour. The renderer needs no change:
`upload_cooked_texture` maps `Rgba8Srgb` to `Rgba8UnormSrgb`.

**Follow-ups (named, not in this WP).**
- **MCP-18:** the `2d_top_down` starter writes `cook.color_images: "exact"` in its
  `config/asset-pipeline.ron`, with a scaffold test. That needs MCP-18 to depend on APIPE-19, and
  it goes into MCP-18 when MCP-18 is next opened.
- Per-folder import defaults.
- Folder reads that see the project default, for example as a `Content` option or through
  per-folder defaults.
- Mips for pixel textures on meshes.
- Not cooking, as a standalone texture, a PNG that only an APIPE-17 sprite sheet reads.
- Refusing an unknown `usage` string, such as `"pixle"`, instead of falling back.
- A golden-key test with fixed `.meta` ids that pins one key each for a PNG, a scene and a sound,
  so an input added to every key fails a test (AUD-12 has the same gap).

**Built.** `TextureUsage::Pixel` (wire value 4) with `is_srgb()`, `ColorImages` and
`PipelineSettings::color_images` read from `cook.color_images`, `texture_usage_in`, and
`decode_pixel_texture`, in `euc_asset_pipeline`. The cook resolves usage through
`texture_usage_in` and warns on a name-rule normal map in an `exact` project; the folder read
decodes by the usage its name and `.meta` give and reports it through `uncooked`. Tested by the
seven tests above. One change from the approved draft: the name-rule normal map in an `exact`
project gets a `color-images` key input, because its stored warning would otherwise replay into a
`filtered` cook.
Provisional on: APIPE-16 (review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-a.md` A2, with APIPE-35 filed; record `reviews/done-sweep/APIPE-19.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### APIPE-20 Packed Aseprite sheets through the frame table

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | REND-24, APIPE-17, APIPE-21 | done |

**Goal.** The Aseprite importer keeps the exported atlas instead of regridding it: the cooked
texture is the decoded PNG, each exported frame is a rect in it with its trim offset folded into
its anchor, and merged duplicates share one frame index. `MSPR` moves to version 2 and carries the
frame table; a version 1 record still decodes, as a grid. The renderer builds a packed sheet
through `SpriteSheet::from_table`. The regrid and its growth cap go.

**Plan.** `reviews/apipe20-expansion-draft.md` (rev 1) and `reviews/apipe20-expansion-review.md`
(A1 to A7, Decision Maker, delegated).

**Read first.** `euc_asset_format/src/sprite_sheet.rs`; `euc_asset_pipeline/src/sprite_sheet.rs`
(`import_sprite_sheet`) and `cook.rs` (`source_key`); `euc_renderer/src/canvas/sheet.rs`
(`from_table`, `from_ir`, `check_table`); REND-24's and APIPE-21's Built.

**Change.** `euc_asset_format` (`sprite_sheet.rs`, `lib.rs`); `euc_asset_pipeline`
(`sprite_sheet.rs`, `cook.rs`, `lib.rs`, `cook_tests.rs`, `tests/robustness.rs`); `euc_renderer`
(`canvas/sheet.rs`). Docs: the asset-pipeline spec's sprite sheet paragraph and mapping rows,
APIPE-18's Scope, the renderer spec's sheet paragraph, `progress.md`. No new crate, dependency or
protected file.

**Decisions taken.**
- **D1.** `SheetFrame` and `SheetClip` move unchanged into `euc_asset_format`, and the renderer
  re-exports them at their paths. `SheetClip` moves because the shared check below takes
  `&[SheetClip]`. Both keep pub fields (plain checked inputs, as REND-24 ruled); `SpriteSheet`
  stays in the renderer with private fields.
- **D2.** `SpriteSheetIr`'s `frame` and `anchor` become `layout: SheetLayout`,
  `Grid { frame, anchor } | Table { frames, runs }`, with `runs[clip][direction]` (the nested form;
  the flat one was recommended, not required).

**Steps.**
1. **`MSPR` v2.** After the size: `directions` (refused unless 1, 2, 4, 8 or 16, before anything
   is read that it sizes), `first`, `clockwise`, a layout tag (0 grid with frame and anchor; 1
   table; any other refused), then for a table the frames (`r.len(24)`, at most
   `MAX_SHEET_TABLE_FRAMES`) and an explicit run-list count, each clip's `directions` runs
   (`r.len(4)` each, all of them at most `MAX_SHEET_RUN_ENTRIES` indices), then the clips as in
   v1 and the RGBA. A v1 record decodes as `Grid`. `decode` runs `SpriteSheetIr::check`.
2. **One check, next to the types.** `check_sheet_table` (moved from the renderer, messages
   unchanged, with `MAX_SHEET_ANCHOR`) and `SpriteSheetIr::check` (directions; a grid's clips fit
   its columns; a table has a run list per clip, `directions` runs each, every run as long as the
   clip's `durations_ms`). The renderer's `check_table` calls the first; `from_ir` runs the
   second before uploading. `MAX_BOUNDS_COVERAGE` and `MAX_GRID_FRAMES` stay in the renderer.
3. **Importer.** The tags' run entries are summed while they are gathered, against
   `MAX_SHEET_RUN_ENTRIES` (2 × 65,536: every frame in two tags), before anything per frame is
   kept or the image read; this replaces the row-based clip bound. Frames and the PNG are at most
   `MAX_SHEET_SIDE` a side. Each used frame's anchor is the sheet anchor minus its trim offset, in
   `i64` and refused past `MAX_SHEET_ANCHOR`. Table indices follow the export's frame order, the
   first of each `(rect, anchor)` (a `BTreeMap` key) taking the index. The importer runs
   `SpriteSheetIr::check` before returning, naming the file. A `const` assertion keeps
   `MAX_SHEET_FRAMES <= MAX_SHEET_TABLE_FRAMES`.
4. **Retired:** the regrid, `SHEET_GROWTH`, `SHEET_PIXEL_FLOOR` and their error and test (pub
   through `pub mod sprite_sheet`, so a breaking removal; nothing in this repository or the
   starter names them).
5. **Cache.** The shared `versions` input keeps the sprite sheet importer's old `1`, frozen, and
   sheets add a `sprite-sheet` input with `SPRITE_SHEET_IMPORTER_VERSION` (now 2), so only sheets
   recook.
6. **Renderer.** `from_ir` takes `Grid` through `new` as before, and `Table` through `from_table`
   with clips named from the IR.

**Tests.** Format: v2 grid and table round trips with every truncation refused; a hand-built v1
record decodes as a grid; hostile tables (frames past the bound, counts past the bytes, runs past
the entry bound, the wrong run count, a table for the wrong number of clips, directions outside
the set, an unknown layout); `a_record_checks_its_runs_against_its_clips`. Importer: rects and
runs replace regridded texels in the existing tests, with the same checks;
`merged_duplicates_share_a_frame`; `frames_sharing_a_rect_keep_their_anchors` (with the cook-time
anchor refusal); the run-entry bound refuses 64 tags over 4096 frames before reading the image and
reads it at exactly the bound. Cook: `a_png_key_is_pinned_and_sheets_key_on_their_own_input`
pins a PNG's key to its value on `main` at `2fb919a4` and checks the sheet's moved. Renderer:
`from_ir_builds_a_packed_sheet` (shared rects scanned once, a short run refused before upload);
`from_ir_matches_new_and_bounds` keeps its grid case. Robustness: the v2 table record, a v2 grid
and a v1 record join the mutations.

**Settings.** None.

**Done when.**
- `cargo test -p euc_asset_format`, `-p euc_asset_pipeline` (and `--no-default-features --lib`),
  `-p euc_renderer`
- `cargo test -p euc_asset_pipeline --test robustness -- --ignored`
- `cargo run -p xtask -- check-deps` and `check-server`
- `cargo tree -p euc_asset_format -e normal --prefix none | grep -c '^euc_'` prints 1
- `cargo run -p xtask -- starter-check 2d_top_down`
- `cargo run -p xtask -- ci`

**Review.** A v1 record decodes; no `Vec` is reserved from an unchecked count; the texture is the
PNG's bytes; merged duplicates share an index; the growth cap is gone and nothing else that bounds
a sheet is; the table check exists once; non-sheet cache keys are unchanged; no game's content.

**Built.** As the Steps say. `euc_asset_format` gains `SheetFrame`, `SheetClip`, `SheetLayout`,
`check_sheet_table`, `SpriteSheetIr::check`, `MAX_SHEET_ANCHOR`, `MAX_SHEET_TABLE_FRAMES` and
`MAX_SHEET_RUN_ENTRIES`. The pipeline's `sprite_sheet` module re-exports all but
`check_sheet_table` (the crate root all but that and `MAX_SHEET_ANCHOR`); the renderer re-exports
`SheetFrame`, `SheetClip` and `MAX_SHEET_ANCHOR`. `Cooker::context` holds what a cook's jobs read, and a test-only
`source_key_hex` reads one source's key.

**Follow-ups (named, not in this WP).**
- Rotated Aseprite frames (still refused).
- Durations per direction row: row 0's durations hold for every row today.
- Not cooking, as a standalone texture, a PNG that only a sprite sheet reads (APIPE-19's
  follow-up): the PNG still cooks on its own beside the sheet's copy. `MSPR` could instead
  reference the cooked pixel texture; that is a v3 decision for this follow-up.

Provisional on: REND-24, APIPE-21 (while they are at `review`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5 and the commands outside ci in `ci-logs/done-sweep/extra-b21.log` (exit 0, clean); record `reviews/done-sweep/APIPE-20.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### APIPE-21 Runtime texture and sprite sheet formats in `euc_asset_format`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | KERN-18, APIPE-17, REND-24 | done |

**Goal.** A new L0 crate, `euc_asset_format`, holds the cooked records that runtime crates read, with no cook code. `euc_renderer` depends on it and stops depending on `euc_asset_pipeline` outside `tools` and tests. No cooked byte, cache key or build id changes.

**Decision.** `reviews/cooked-types-move-decision.md` (Decision Maker, delegated, 2026-10-30). It supersedes KERN-18's deferral of item 2 of the P3c genericity changes.

**Read first.**
- `euc_asset_pipeline/src/texture.rs`, `sprite_sheet.rs`, `codec.rs`, `ir.rs` (`TextureUsage`), and the `AssetError` variants in `lib.rs`.
- `euc_renderer/src/texture.rs`, `canvas/sheet.rs` and `Cargo.toml`.
- `euc_physics_format` as the pattern: its manifest, error type and lints.
- `xtask/src/server.rs` (`LEAN`, `check_lean`).
- KERN-18's Built and Follow-ups.

**Change.**
- New `engine/crates/assets/euc_asset_format/`: `Cargo.toml` with `side = "shared"`, `ships = true`, `unsafe_code = "forbid"` and the shared-crate clippy denies; dependencies `thiserror` only.
- `engine/Cargo.toml`: member and `[workspace.dependencies]` entry.
- `engine/layers.ron`: a row, with the sign-off below.
- `euc_asset_pipeline`: `texture.rs`, `sprite_sheet.rs`, `codec.rs`, `ir.rs`, `lib.rs`, `Cargo.toml`.
- `euc_renderer`: `Cargo.toml`, `texture.rs`, `canvas/sheet.rs`.
- `xtask/src/server.rs`: two `LEAN` rows and the dev-dependency rule (step 5).
- Docs: the asset-pipeline spec's Crate(s) row and Implementation status; the renderer spec's Depends on row and the APIPE-01 and APIPE-17 sentences that name the pipeline; KERN-18's Follow-ups, which point to APIPE-21 without marking anything Decided; APIPE-20's Depends on, which gains APIPE-21; `progress.md`, the asset pipeline and renderer rows.

**What moves** (into `euc_asset_format`, public):
- `TextureFormat` (all of it).
- `CookedTexture` with `level_size`, `encode`, `decode` (`MTEX` v1), `level_rgba8` and `level_rgba16f`.
- `TextureUsage` with `as_str`, `is_srgb`, its string parse and its `Wire` impl.
- The decoders `bc7_decode_block`, `bc6h_decode_block` and `bc4_decode_block`, with the bit reader and the mode tables they read. The tables are shared with the encoders, which import them from here.
- `f16_to_f32` and `f32_to_f16`.
- The wire codec (`Reader`, `Writer`, `Wire` and its impls for std types) as the module `euc_asset_format::wire`, so the pipeline's other records keep one codec.
- `SpriteSheetIr`, `ClipIr`, `ClipMode`, `ClipEvent`, `ClipIr::frame_at`, `events_between`, and `SpriteSheetIr::encode` and `decode` (`MSPR` v1) with the bounds the decoder reads.

**What stays in the pipeline:**
- Every encoder (`cook_texture`, `bc7_encode_block`, `bc6h_encode_block`, `bc4_encode_block`, `Compression`, `psnr`).
- `TEXTURE_PROCESSOR_VERSION` and `SPRITE_SHEET_IMPORTER_VERSION`.
- The importer (`import_sprite_sheet`, `SheetSettings`, `MAX_SHEET_JSON_BYTES`, `SHEET_GROWTH`, `SHEET_PIXEL_FLOOR`).
- Source decoders (`decode_texture`, `decode_pixel_texture`, `decode_data_texture`, `decode_png`, `encode_png`).
- `TextureIr` and `Pixels`, and `Content`.

**Compatibility.** `euc_asset_pipeline` re-exports every moved item at its current path (`pub use euc_asset_format::{...}`, and `pub use euc_asset_format::wire` for the codec). These are not deprecated: the pipeline's own signatures (`Content::cooked_texture`, `Content::sprite_sheet`, `cook_texture`, `import_sprite_sheet`) return the types, so a caller of the pipeline needs no second dependency. `euc_client`, `euc_engine_mcp`, `euc_verify`, every test and the starter compile unchanged. Runtime crates that do not use the cook import from `euc_asset_format`. The engine is pre-1.0 with no external users. The starter names no pipeline type, so it needs no change at its next bump. Its `Cargo.lock` gains `euc_asset_format` then.

**API.**
```rust
// euc_asset_format
#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// A malformed record: bad magic, version, length or field.
    #[error("{0}")]
    Format(String),
    /// A texture level that cannot be read: a missing level, or block data of the wrong size.
    #[error("{0}")]
    Texture(String),
}
pub mod wire; // Reader, Writer, Wire
pub use texture::{CookedTexture, TextureFormat, TextureUsage,
    bc4_decode_block, bc6h_decode_block, bc7_decode_block};
pub use half::{f16_to_f32, f32_to_f16};
pub use sprite_sheet::{ClipEvent, ClipIr, ClipMode, SpriteSheetIr};

// euc_asset_pipeline
impl From<FormatError> for AssetError; // Format -> AssetError::Format, Texture -> AssetError::Texture, text unchanged
```
Fallible functions that moved return `FormatError`. Pipeline callers convert with `?`, so every `AssetError` variant and message a test or caller sees today is unchanged.

**Steps.**
1. Create the crate and move the items above with their unit tests: the `MTEX` and `MSPR` round trips, `texture_usage_wire_round_trip`, `frame_at_and_events_between`, the decoder halves of the BC tests, and the codec tests. Tests that need an encoder stay in the pipeline. Move code; do not change behaviour.
2. In the pipeline, re-export, add `From<FormatError>`, and have the encoders import the shared tables. Leave every version constant, cache-key input and wire value unchanged.
3. In the renderer, depend on `euc_asset_format` and import `CookedTexture`, `TextureFormat` and `SpriteSheetIr` from it. Make `euc_asset_pipeline` an optional dependency turned on by `tools` (for `encode_png`), as `euc_post` and `euc_vfx` do. The dev-dependency with `mesh` stays for the preview and texture tests.
4. `layers.ron`: `"euc_asset_format": 0`, with a comment in the style of `euc_physics_format`: the cooked texture (`MTEX`) and sprite sheet (`MSPR`) formats and the wire codec; written by the cook, read by the renderer, the client and any simulation code; depends on no `euc_*` crate; owned by the asset-pipeline spec (APIPE-21). No peer edge is needed: every edge onto it is downward.
5. `xtask` `LEAN`:
   - Add a row `euc_asset_format` forbidding `euc_asset_pipeline`, `euc_asset_db`, `euc_io`, `image`, `png`, `exr`, `ktx2`, `zstd-sys`, `gltf`, `meshopt`, `ufbx`, `parry3d`, `opus` and `opusic-sys`.
   - Add a row `euc_renderer` forbidding `euc_asset_pipeline`, `euc_physics_cook`, `gltf`, `meshopt`, `parry3d`, `ufbx`, `opus` and `opusic-sys`.
   - So that the renderer row can exist, narrow `check_lean`'s dev-dependency rule. A dev-dependency that turns on one of the crate's features fails only when that feature enables a dependency or another feature. A feature that enables nothing, like `test-scene = []`, cannot widen the closure. Add a unit test for both cases, using a fixture metadata document.
   - Update the `LEAN` doc comment, which today says the client's row covers the renderer.
6. Docs as listed in Change. The asset-pipeline spec's Crate(s) row names `euc_asset_format` (L0, the runtime formats). The renderer spec's Depends on row adds it beside "asset-pipeline (processor registration only)". KERN-18's Follow-ups bullet becomes "Done by APIPE-21". Do not edit its Resolution line.

**Tests.** The moved tests pass in the new crate. Every pipeline test passes unchanged, with and without default features. The new tests are the `check_lean` unit tests from step 5. The renderer's `LEAN` row is the regression guard that keeps the pipeline out of its normal build.

**Settings.** None.

**Done when.**
- `cargo test -p euc_asset_format`
- `cargo test -p euc_asset_pipeline` and `cargo test -p euc_asset_pipeline --no-default-features --lib`
- `cargo test -p euc_renderer`
- `cargo tree -p euc_renderer -e normal | grep -c euc_asset_pipeline` prints 0
- `cargo tree -p euc_asset_format -e normal --prefix none | grep -c '^euc_'` prints 1 (the crate itself)
- `cargo run -p xtask -- check-deps`
- `cargo run -p xtask -- check-server`, with both new `LEAN` rows passing and the existing `euc_client` and `euc_asset_pipeline` rows unchanged
- The golden and identity tests pass with no expected value changed: `bc6h_format_golden`, `cook_twice_identical`, `no_mesh_and_mesh_builds_agree_on_build_ids_without_colliders`, `texture_usage_wire_round_trip`. `git diff` shows no change to any `*_PROCESSOR_VERSION` or `*_IMPORTER_VERSION`.
- `cargo run -p xtask -- starter-check 2d_top_down`
- `cargo run -p xtask -- ci`

**Review.**
- Code was moved, not changed: diff the moved functions against their originals (`git diff --color-moved`).
- No encoder, importer, cache key or cook code is in `euc_asset_format`.
- Its only dependency is `thiserror`.
- `AssetError` messages are unchanged.
- The renderer's normal build has no pipeline edge, and `tools` restores it.
- The narrowed lean rule still fails a dev-dependency that turns on a feature enabling a dependency.
- No game's content.

**Follow-ups (named, not in this WP).**
- APIPE-20 writes `MSPR` v2 and `SheetLayout` in `euc_asset_format`.
- `Content`'s package reader and its folder importer are still one type in the pipeline, which is why `euc_client` links the cook. The io-streaming spec puts package reading outside the pipeline. Trigger: a client or server that must load cooked content without the cook, such as a dedicated server reading `MSPR` clips, or a shipping build that wants the folder mode behind a feature.
- The 3D runtime records (`MSH2`, `MSCN`, `MMAT`, `MSKL`, `MANI`) can join the crate when a runtime crate other than a `mesh` cook consumer reads them.

**Built.** `engine/crates/assets/euc_asset_format` (L0, shared, depends on `thiserror` only):
`wire` (`Reader`, `Writer`, `Wire`), `f16_to_f32` and `f32_to_f16`, `TextureFormat`,
`TextureUsage` with its `Wire` impl, `CookedTexture` (`MTEX` v1, `level_rgba8`,
`level_rgba16f`), the BC7, BC6H and BC4 decoders in `bc` with the palettes and bit reader the
pipeline's encoders import, `SpriteSheetIr`, `ClipIr`, `ClipMode` and `ClipEvent` (`MSPR` v1,
`frame_at`, `events_between`), and `FormatError`. The code was moved, with only its error type
changed. `euc_asset_pipeline` re-exports every item at its old path (the crate root, `ir`,
`sprite_sheet` and `wire`), and `From<FormatError> for AssetError` keeps each variant and its
text. Its own `Wire` impls return `FormatError`, so `MeshIr` and embedded `TextureIr` checks moved
out of their `Wire::get` into `SceneIr::decode`, which runs them after reading the scene and
before its trailing-bytes check. `euc_renderer` depends on `euc_asset_format`, and on the
pipeline only under `tools` (for `encode_png`) and as a dev-dependency.
`cargo tree -p euc_renderer -e normal` has no `euc_asset_pipeline`. `server::LEAN` gains the
`euc_asset_format` and `euc_renderer` rows. `check_lean`'s dev-dependency rule counts only
features that turn on a dependency or another feature
(`a_dev_dependency_feature_that_enables_nothing_passes`). Moved tests: the codec and half-float
tests, `frame_at_and_events_between` and `texture_usage_wire_round_trip`. New tests:
`mtex_round_trips_and_checks_its_levels`, `sheet_records_round_trip_and_hostile_bytes_error`
and `scene_ir_refuses_an_embedded_image_of_the_wrong_size` (review R1).
No `*_PROCESSOR_VERSION` or `*_IMPORTER_VERSION` changed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-b.md` B3, with the architect sign-off (delegated) for its `engine/layers.ron` row, the `check_lean` change accepted, and APIPE-31 filed for the moved MTEX decode; the tree counts are `ci-logs/done-sweep/extra-b13.log`:2 to :6 and `starter-check 2d_top_down` :7 to :14; record `reviews/done-sweep/APIPE-21.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### APIPE-22 Object-store shared cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | APIPE-09 | done |

**Goal.** `ddc.shared_url` may name an S3-compatible bucket (`s3://bucket/prefix`) or a plain
HTTP cache (`https://host/path`, and `http://` on a trusted network), as well as a folder. The
backend is one more `SharedCache`: cache keys, entry bytes and the integrity check are unchanged,
so a remote entry is byte for byte what a folder share holds. Existence checks are batched, so a
cook asks about all its source keys in a few round trips rather than one per key. Writes go to a
background queue, so no cook worker waits on the network. Credentials come from the
environment of the machine (CI and farm workers), never from a project file, and are never
logged. Any remote failure is a miss: the cook goes on with the local cache, and only a writer
that cannot reach the cache when it opens fails.

**Read first.** Module spec: "Derived-data cache" (write policy, integrity), the settings table
(`ddc.*`), the budgets row `bench_ddc_remote_batch`, task slicing step 11. APIPE-09 above (its
Decisions and Built paragraphs: the trait, the write policy, the eight-error offline rule,
synchronous writes) and APIPE-30 (`host_tag`; nothing here changes keys). PROC-25 (procgen
follows `ddc.shared_*`: it is handed the cooker's cache, so it gets the remote backend with no
change). TERR-30's bounded reads (every length checked against a cap before allocating).
`euc_ddc/src/{cache,shared}.rs`; `euc_tls/src/{lib,stream}.rs` (`TlsClient`, `TlsRoots`,
`TlsStream`; the blocking client); AGENTS.md's TLS and async-runtime rules;
`euc_online/src/http1.rs` (the online client's sans-IO HTTP/1.1 reader, which this WP does not
link: it is in a networking crate another agent owns).

**Change.**
- New crate `engine/crates/assets/euc_ddc_remote` (L1, shared, `unsafe_code = "forbid"`, the
  determinism lints): `http.rs` (a blocking HTTP/1.1 client over `TcpStream` or `euc_tls`),
  `sigv4.rs` (AWS Signature Version 4 over `sha2`, already in the lock), `address.rs` (parsing
  `ddc.shared_url` and the environment), `remote.rs` (`RemoteShare`, the `SharedCache`
  implementation), `lib.rs` (`open_shared`), and `tests/` with a std-only loopback server.
- `euc_ddc`: three provided methods on `SharedCache` (`contains_many`, `put_if_absent`,
  `write_behind`), `DerivedDataCache::lookup_shared`, the write-behind queue and
  `flush_shared`, and three counters on `DdcStats`.
- `euc_asset_pipeline`: a `remote` feature (default on, native only) that opens the shared
  cache through `euc_ddc_remote`; `settings.rs` reads the three new keys; `cook.rs` batches the
  source keys' lookup before dispatch and drains the write queue at the end of a cook;
  `tests/remote_ddc.rs` (the write-policy tests against the loopback server) and
  `tests/bench_ddc_remote.rs` (`bench_ddc_remote_batch`).
- `asset-pipeline.settings.ron`: `ddc.shared_timeout_ms`, `ddc.shared_connections`,
  `ddc.shared_write_queue_mb`, all live; `ddc.shared_url`'s help names the new forms.
- `engine/layers.ron` (protected): `euc_ddc_remote` at layer 1 and the peer edge
  `("euc_asset_pipeline", "euc_ddc_remote")`. `xtask/src/server.rs`: `euc_ddc_remote` and
  `rustls` in the lean `euc_asset_pipeline` row's forbidden list.
- Docs: the module spec's Crate(s) row, Derived-data cache notes and Implementation status;
  `progress.md`.

**API.**

```rust
// euc_ddc
pub trait SharedCache: Send + Sync + 'static {
    // describe, get, contains, put as before
    /// One answer per key, in order. Default: `contains` for each.
    fn contains_many(&self, keys: &[CacheKey]) -> Result<Vec<bool>, DdcError>;
    /// Stores `entry` unless the key is there; true when it stored it. Default: contains, put.
    fn put_if_absent(&self, key: &CacheKey, entry: &[u8]) -> Result<bool, DdcError>;
    /// Whether writes should leave the cook worker (a network store). Default false.
    fn write_behind(&self) -> bool;
}
impl DerivedDataCache {
    pub fn with_shared_queue(self, cache: Arc<dyn SharedCache>, write: bool, queue_bytes: u64) -> Self;
    pub fn lookup_shared(&self, keys: &[CacheKey]) -> usize;      // shared hits among local misses
    pub fn flush_shared(&self, timeout: Duration) -> bool;         // queue drained in time
    pub fn shared_pending(&self) -> (u64, u64);                    // (entries, bytes) queued
}
pub struct DdcStats { /* … */ pub shared_lookups: u64, pub shared_known_misses: u64,
    pub shared_dropped: u64 }

// euc_ddc_remote
pub const MAX_REMOTE_ENTRY_BYTES: u64;                             // 2 GiB, a safety constant
pub struct RemoteOptions { pub timeout: Duration, pub connections: usize,
    pub max_entry_bytes: u64, pub roots: Option<TlsRoots> }
pub struct RemoteEnv { /* the named variables only */ }
impl RemoteEnv {
    pub fn from_process() -> Self;                                 // reads only the names below
    pub fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self;
}
pub enum RemoteKind { Http, S3 }
pub struct RemoteShare { /* endpoint, kind, client, credentials (redacted in Debug) */ }
impl RemoteShare {
    pub fn open(url: &str, write: bool, options: &RemoteOptions, env: &RemoteEnv)
        -> Result<Self, DdcError>;
    pub fn kind(&self) -> RemoteKind;
}
impl SharedCache for RemoteShare { /* all seven methods; write_behind is true */ }
/// Folders through `euc_ddc::open_shared`, `http(s)://` and `s3://` here.
pub fn open_shared(url: &str, project_root: &Path, write: bool, options: &RemoteOptions,
    env: &RemoteEnv) -> Result<Option<Arc<dyn SharedCache>>, DdcError>;
```

**Steps.**
1. Addresses. `https://host[:port]/base` and `http://…`: objects at
   `<base>/v1/entries/ab/<key hex>`, the folder layout. `s3://bucket/prefix` with optional
   `?region=…&endpoint=…&style=path|virtual`; anything else in the query is refused. Region from
   the address, then `AWS_REGION`, `AWS_DEFAULT_REGION`, then `us-east-1`; endpoint from the
   address, then `AWS_ENDPOINT_URL_S3`, `AWS_ENDPOINT_URL`, then
   `https://s3.<region>.amazonaws.com`; style virtual-host on AWS for a bucket name that is a DNS
   label, path-style otherwise. A user or password in any address is refused: credentials go in
   the environment.
2. Credentials. `RemoteEnv::from_process` reads only `AWS_ACCESS_KEY_ID`,
   `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `AWS_REGION`, `AWS_DEFAULT_REGION`,
   `AWS_ENDPOINT_URL_S3`, `AWS_ENDPOINT_URL`, `EUC_DDC_HTTP_TOKEN` (a bearer token for an HTTP
   cache) and `EUC_DDC_CA_FILE` (PEM roots for a studio CA). S3 with no keys reads anonymously;
   a writer with no keys is refused at open. A key or token is never sent over plain `http://`
   unless the host is a loopback address. Secrets are held in a type whose `Debug` prints
   `<redacted>`, and no error text includes a header.
3. The client. One request at a time per connection, `Connection: keep-alive`, a fresh
   connection on a stale one (one retry when the server closed it before any byte of the
   answer). Connect, read and write time out at `ddc.shared_timeout_ms`. A response head is at
   most 16 KiB and 64 headers; a body is `Content-Length` or chunked, and either is checked
   against `max_entry_bytes` before anything is allocated (and allocation grows with what
   arrives, never past the declared length). HEAD, 204 and 304 have no body. TLS through
   `euc_tls::TlsClient` with the OS roots, or `EUC_DDC_CA_FILE`'s, or the options' roots (tests).
4. SigV4. Canonical request with the URI path encoded per S3, sorted query, signed headers
   `host;x-amz-content-sha256;x-amz-date` (plus `x-amz-security-token` and `if-none-match` when
   sent), `UNSIGNED-PAYLOAD` never: the payload's SHA-256 is signed. The date comes from the wall
   clock (the one allowed clock read, as for a certificate). Checked against AWS's published
   GET example with its published example keys.
5. Operations. `get` is GET: 200 is the entry, 404 a miss, anything else an error. `contains` is
   HEAD (200 / 404). `put` is PUT (replaces, so a writer's put mends a corrupt entry).
   `put_if_absent` is PUT with `If-None-Match: *`; 412 means it was there. `contains_many`
   splits the keys over up to `ddc.shared_connections` threads, each pipelining HEADs over one
   connection in windows of 64 (a HEAD answer has no body, so the answers read back in order),
   reconnecting to resend unanswered requests if the server closes the connection.
6. The cache. `lookup_shared` asks the shared cache about every key the local cache lacks in
   one `contains_many`; keys it lacks are remembered, so their `get` counts a shared miss with
   no request (`shared_known_misses`). A put forgets the key. With a `write_behind` backend,
   puts and a writer's backfill (`put_if_absent`) go to one background thread through a queue
   capped at `ddc.shared_write_queue_mb`; a full queue drops the write and counts it
   (`shared_dropped`): it costs a later miss, never a wait. The writer thread updates
   `shared_puts`, `bytes_up`, `shared_errors` and the offline count as synchronous writes do.
   `flush_shared` waits for the queue; dropping the cache flushes with a bound and stops the
   thread. A folder share keeps APIPE-09's synchronous writes.
7. The cooker. `Cooker::with_settings` opens through `euc_ddc_remote::open_shared` with the
   settings and `RemoteEnv::from_process()`. A writer probes the remote at open (a HEAD that
   must answer 200 or 404), so a CI cook with wrong keys or an unreachable cache fails before it
   cooks; a reader does not probe. `cook_sources` calls `lookup_shared` with every job's source
   key before dispatch. `cook` drains the queue before it reports, and the report's shared line
   adds dropped writes and any left pending.

**Tests.** Loopback server: std `TcpListener`, one thread a connection, an in-memory object map,
switches for failure modes, a request log (method, path, headers) for asserting what was sent.
- `euc_ddc`: `lookup_shared_remembers_misses_and_put_forgets`,
  `write_behind_puts_leave_the_worker_and_flush`, `a_full_write_queue_drops_and_counts`,
  `put_if_absent_default_checks_first` and `a_writers_local_hit_backfills_the_shared_cache`
  (`put_if_absent_default_and_backfill` was never written under that name; reviews/done-sweep/batch35-ruling-security.md).
- `euc_ddc_remote` unit: address forms and refusals (credentials in the URL, unknown query
  keys, http with a key off loopback), environment precedence, SigV4 against the AWS example,
  `Debug` redaction, response-head and chunk parsing with hostile input.
- `euc_ddc_remote/tests/loopback.rs`: hits, misses, `contains_many` over many keys with the
  server closing every few requests, timeouts (a server that never answers: an error within the
  timeout), bad responses (garbage head, 500, 403), an oversize declared length and an oversize
  chunked body refused before allocation, `put_if_absent` and 412, S3 path-style requests
  signed with the example keys (the server checks the headers are there), anonymous S3 reads,
  HTTPS through `euc_tls`'s self-signed certificate.
- `euc_asset_pipeline/tests/remote_ddc.rs`, APIPE-09's write-policy tests against the loopback
  server: a writer fills it and a reader reads through; a reader never writes; a corrupt remote
  entry is a miss and is not kept; a writer's local hit backfills; an unreachable remote takes
  the cache offline after eight errors and the cook still succeeds; a writer that cannot reach
  the remote fails at open.
- `bench_ddc_remote_batch` (`euc_verify_harness::bench::exclusive()`): `lookup_shared` of 1,000
  keys, half present, against the loopback server; records samples and asserts the hard limit.

**Settings.** `ddc.shared_timeout_ms` (Int 100 to 600000, default 5000),
`ddc.shared_connections` (Int 1 to 64, default 8), `ddc.shared_write_queue_mb` (Int 0 to
65536, default 512; 0 writes synchronously), all `live: true`. `MAX_REMOTE_ENTRY_BYTES` stays a
constant (settings.md "What stays a constant": a safety bound, not a deployment choice).

**Done when.** `cargo test -p euc_ddc -p euc_ddc_remote -p euc_asset_pipeline`; `cargo run -p
xtask -- check-deps`, `check-server`, `check-settings`, `check-plan`, `budgets-sync --check`;
`cargo run -p xtask -- ci`.

**Review.** No test reaches the network beyond loopback; no key in the repository but AWS's
published example keys; no async runtime in `cargo tree -p euc_ddc_remote`; `euc_tls` used
through its public API only; a remote failure never fails a reader's cook.

**Spec.** Task slicing step 11; [Derived-data cache](../../modules/assets/asset-pipeline.md#derived-data-cache).

**Built (review).** `engine/crates/assets/euc_ddc_remote` (L1, shared; `euc_ddc`, `euc_tls`
with `client`, `sha2`): `address.rs` (addresses, `RemoteEnv`, redacted `Secret` and
`Credentials`), `http.rs` (the client), `sigv4.rs`, `remote.rs` (`RemoteShare`,
`RemoteOptions`, `MAX_REMOTE_ENTRY_BYTES`), `lib.rs` (`open_shared`, `is_remote`) and
`loopback.rs` (`LoopbackServer`, under the `loopback` feature, for tests). `euc_ddc`:
`SharedCache::{contains_many, put_if_absent, write_behind}` with defaults, so `FolderShare` and
every other implementation are unchanged; `DerivedDataCache::{with_shared_queue,
lookup_shared, flush_shared, shared_pending}`, the write queue, and `DdcStats::{shared_lookups,
shared_known_misses, shared_dropped}`; `euc_ddc::open_shared`'s refusal of another scheme now
names `euc_ddc_remote`. `euc_asset_pipeline`: the `remote` feature (default, native only; a
`cfg(remote)` from `build.rs` like `import` and `mesh`), the three settings read in
`settings.rs`, `open_shared_cache`, the batched lookup in `cook_sources`, the drain in `cook`
(`SHARED_FLUSH_TIMEOUT`, 10 minutes) and a report warning for dropped or still-queued writes.
Tests: `euc_ddc` `lookup_shared_remembers_misses_and_put_forgets`,
`a_writer_asks_about_local_hits_and_uploads_only_the_missing`,
`write_behind_puts_leave_the_worker_and_flush`, `a_full_write_queue_drops_and_counts`,
`dropping_the_cache_sends_what_is_queued`, `put_if_absent_default_checks_first`;
`euc_ddc_remote` unit tests for addresses, the environment, redaction, opening rules, response
parsing (hostile heads, chunks and lengths) and SigV4 (RFC 4231 HMAC vectors and AWS's
published GET-object and list-objects examples with its example keys), and
`tests/loopback.rs` (11 tests: hits, misses and keep-alive; `put_if_absent` and 412; batches
over a server that closes every seventh answer; a silent server timing out; garbage, 500, 403
and hang-ups; a 99,999,999,999-byte declared length and an endless chunked body refused at the
cap; signed path-style S3 checked by the server, and wrong keys failing a writer at open;
anonymous S3; a bearer token; HTTPS through `euc_tls` with a self-signed certificate; the cache
writing behind and reading through). In `cook_tests.rs`, APIPE-09's tests against the loopback
server: `remote_shared_cache_serves_a_second_machine` and `remote_shared_cache_write_policy`
(an unreachable remote: a reader cooks, a writer fails at open; corrupt remote entries are
misses a reader neither keeps nor mends, and a writer's cook puts over them).
`bench_ddc_remote_batch` (`tests/bench_ddc_remote.rs`): 1,000 keys, half present, median about
3.0 ms in release on the loopback server, against the 20 ms target and 60 ms limit;
`budgets-sync --check` passes with the existing baseline row. `check-deps`, `check-server`,
`check-settings`, `check-plan` pass.

Provisional on (met: architect sign-off, delegated, Decision Maker, 2026-12-02, reviews/done-sweep/batch35-ruling-security.md): `layers.ron` (protected) gaining `euc_ddc_remote` at layer 1 and the peer edge
`("euc_asset_pipeline", "euc_ddc_remote")`.

Choices made here (the owner delegated design decisions; none marks an Open section Decided):
- **A crate of its own, not a feature of `euc_ddc`.** `euc_ddc` stays dependency-free at L0 for
  every module's bake steps; the network code, TLS and SigV4 sit in a crate only the cooker's
  opener needs. Procgen and the world cooks get the remote backend through the cache they are
  handed (PROC-25 needs no change here).
- **An in-repo HTTP/1.1 client, no new crate.** The small blocking clients (ureq, attohttpc)
  bring their own TLS choices, and the TLS ruling is rustls with ring only through `euc_tls`.
  The client is about 600 lines: keep-alive, Content-Length and chunked bodies, HEAD and 304,
  bounded heads and bodies, pipelining for HEADs. `sha2` was already in the lock; HMAC is 20
  lines over it. No `euc_tls` change was needed: `TlsClient::connect` over a `TcpStream` with
  `TlsRoots` was enough.
- **Batching is pipelined HEADs**, not S3's list call: a listing of a shard returns every key in
  it, which grows with the cache, while HEADs scale with the keys asked. A writer asks about its
  local hits too, so it uploads exactly the entries the remote lacks without a HEAD each.
- **What a batch learned is used once.** Misses are remembered until the key is read or put, so
  the map holds only keys still to cook and a long-lived cache does not answer from stale news.
- **Write-behind is the cache's, chosen by the backend.** A remote asks for it; a folder share
  keeps APIPE-09's synchronous writes and tests. A full queue drops rather than blocks, because
  a dropped write costs a later miss and a blocked worker costs every step.
- **A writer probes at open; a reader never does.** The write policy's "a writer that cannot
  open the shared cache fails the cook" needs a request for a remote; a reader keeps its fast
  start and the eight-error rule.
- **Plain `http://` is allowed** for caches on a trusted network, but never with a key or token
  unless the host is loopback.
- **`MAX_REMOTE_ENTRY_BYTES` is a constant** (a safety bound); the timeout, connections and
  queue size are settings (deployment choices).

Still open:
- `euc_online::http1` and this crate's `http.rs` are two HTTP/1.1 readers; when ONLN-05 moves
  the online one to a shared crate, this client should read through it.
- S3 multipart upload is not built: a single PUT takes up to 5 GiB, past any cooked entry.
- Retention (time since last access, release pinning) is the store's own lifecycle rules for
  now; the spec's shared-cache eviction is not built.
- `StepRunner` steps (procgen, HLOD, terrain) read through the remote one key at a time; they
  could batch their keys the way `cook_sources` does.
- The remote is checked against loopback only; no test runs against AWS S3, MinIO or an nginx
  cache.

Person check (delegated, Decision Maker, 2026-12-02, reviews/done-sweep/batch35-ruling-security.md: the `layers.ron` row and edge signed off; the defaults, the writer's probe and the credential rules confirmed; the bench's admission is present and the same-region figure is carried to VER-20; follow-ups A1 to A5 filed as APIPE-44):
- `engine/layers.ron`: the `euc_ddc_remote` row at layer 1 and the
  `("euc_asset_pipeline", "euc_ddc_remote")` peer edge.
- The new settings' defaults (5 s timeout, 8 connections, 512 MB queue) and that a writer's
  probe at open is wanted.
- That the credential rules (environment only; `EUC_DDC_HTTP_TOKEN` and `EUC_DDC_CA_FILE` as
  this engine's own names; no keys over plain http off loopback) are the ones a studio expects.
- The bench measures loopback, so the budget row's "same region" number is not proven against a
  real store.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK WITH CARRY AND FILING): a retro security read of `euc_ddc_remote` (credentials, TLS, SigV4, response bounds), and the `layers.ron` row and edge signed off as delegated architect; carry: the same-region bench to VER-20; filing: APIPE-44 (A1 to A5); record `reviews/done-sweep/APIPE-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### APIPE-23 `build_meshlets` validates its indices

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | — | done |

**Scope.** `pub fn build_meshlets(mesh: &MeshIr)` (`mesh.rs`, around line 89) passes
`mesh.indices` to `meshopt::build_meshlets` without `mesh.validate()`, and meshopt's safe
wrapper does not check that indices are below the vertex count before its C call, so a safe call
with an out-of-range index reads past `positions`. Every in-tree caller validates first
(`encode_cooked_mesh`), so nothing reaches it today. Return an empty `Meshlets` when
`mesh.validate()` fails, or make the function `pub(crate)`, with a test that passes an
out-of-range index. Off the P3b → P4 gate. Filed by the APIPE-07 done ruling
(`reviews/done-sweep/batch1-ruling-b.md` B11).

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (meshlets), APIPE-07.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Built (review).** `build_meshlets` returns an empty `Meshlets` when `MeshIr::validate` fails, so no index past the last vertex reaches meshoptimizer's C builder. It also skips a submesh whose index count is not whole triangles (4 + 2 passes `validate`, whose check is on the total), since meshoptimizer asserts it and the assert aborts debug and tool builds (review M1, `reviews/p3b-batch1-pr559-review.md`). Tests: `an_index_past_the_last_vertex_gives_no_meshlets`, `a_submesh_that_is_not_whole_triangles_is_skipped`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B5 (built in 96af1d93), with the Done when line added; record `reviews/done-sweep/APIPE-23.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### APIPE-24 Decoded-image budget per scene and a bounded worker read

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | APIPE-05 | done |

**Goal.** A total decoded-pixel budget per scene for the FBX and glTF importers, and a cap on the
bytes the parent reads from the FBX worker, so a scene over either fails as an error. Since APIPE-05
turned `ignore_embedded` off (`fbx_import.rs`:162) the worker decodes every embedded image, each up
to `MAX_IMAGE_PIXELS`, sends them all back on stdout, and the parent reads the whole output with
`wait_with_output` (:84) before `SceneIr::decode` (:96), so a small FBX embedding many highly
compressible large images can exhaust the parent's memory. The in-process glTF path has the same gap
through `decode_embedded_image` (`gltf_import.rs`:754). Off the P3b → P4 gate. Filed by the APIPE-05
done ruling (`reviews/done-sweep/batch3-ruling-b.md` B2).

**Tests.** One test per importer with a scene over the budget, refused as an error.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (importers, the FBX worker).

**Built.** `raster::ImageBudget` charges each embedded image's decoded bytes (4 a pixel at 8-bit RGBA, 16 at float RGBA) against `MAX_SCENE_IMAGE_BYTES` (2 GiB); once over, nothing more decodes and the glTF and FBX importers fail the scene with an error naming the limit (a texture that fails otherwise is still a warning). `FbxWorker::import` reads the worker's stdout through `MAX_FBX_WORKER_OUTPUT` (the budget + `MAX_FBX_BYTES`, 4 GiB) into a buffer that grows to the cap and no further, and stderr through 64 KiB, killing the worker past the cap or on a failed read before waiting on it; `wait_with_output` is gone. The limits are constants beside `MAX_IMAGE_PIXELS` and `MAX_FBX_BYTES`, not settings: each doc says why (settings.md, "What stays a constant"). The cleared plan said settings; the PR 710 review accepted constants (S1), for a person to confirm. The PR 710 review's S6 moved the budget from pixels (2 × `MAX_IMAGE_PIXELS`, up to 8 GiB of float images) to bytes and the worker cap from 6 GiB to 4 GiB. Tests: `importers::a_gltf_over_its_embedded_image_budget_is_refused` (three 4×4 data-URI images: 8-bit PNGs refused at 160 bytes and imported at 192; float EXRs refused at 192 and imported at 768), `importers::the_scene_limits_are_pinned`, `fbx_worker::an_fbx_over_its_embedded_image_budget_is_refused` (the 2×2 embedded normal map, refused at 15 bytes, imported at 16) and `fbx_worker::a_worker_output_over_the_cap_is_refused` (a 16-byte cap, then an ordinary import still works).

Still open:
- Not covered (PR 710 review N5): mips of a KTX2 image are not charged, there is still no worker timeout, and no test runs a worker that keeps writing after the parent stops reading. Filed as APIPE-45.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row APIPE-24; MARK WITH FILING, filed APIPE-45 (F2); Person check (delegated, Decision Maker, 2026-12-02): the two limits stay constants, decided as built (P5); record `reviews/done-sweep/APIPE-24.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### APIPE-45 The rest of the scene image budget: KTX2 mips and a worker timeout

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | APIPE-24 | done |

**Goal.** Filed by APIPE-24's done ruling (`reviews/done-sweep/batch-m1-ruling.md`, F2): the PR 710 review's N5, recorded under
APIPE-24 as not covered. Charge every mip of an embedded KTX2 image against
`MAX_SCENE_IMAGE_BYTES`. Give the FBX worker a wall-clock limit (a constant beside
`MAX_FBX_WORKER_OUTPUT`, with the reason in its doc), after which the parent kills it and fails
the import. Test a worker that keeps writing after the parent stops reading.

**Tests.** A scene whose KTX2 mips pass the budget is refused; a worker that never exits is killed
at the limit; a writing worker past the cap is killed and the parent's memory stays bounded.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (importers, the FBX worker).

**Built.**
- **KTX2 mips.** `ImageBudget::decode` takes `held`, what a decode holds besides the image it
  returns, and charges it before decoding. For an embedded KTX2 that is every level's bytes
  (`image_import::ktx2_level_bytes`, read from the level index without copying), in glTF and
  FBX alike. The image the KTX2 decodes to is charged after, as before.
- **Worker deadline.** `MAX_FBX_WORKER_SECS` (600 s, beside `MAX_FBX_WORKER_OUTPUT`, with its
  reason in its doc, pinned by `the_scene_limits_are_pinned`). `FbxWorker::import_within` reads
  the worker's output on a thread of its own and waits for it until the deadline, then waits
  for the worker's exit until the same deadline. A worker that is silent, writes under the cap
  without ending, or closes its output and stays is killed and the import fails naming the
  limit. Over the cap, or on a failed read, it is killed at once, as before. `import_capped`
  and `import` use the constant.

**Tests.**
- `importers::a_gltf_whose_ktx2_mips_pass_its_budget_is_refused`: three embedded 4×4 RGBA8
  KTX2s with their 2×2 and 1×1 levels are 444 bytes with their levels. They are refused at 192
  (the decoded images alone) and at 443, and import at 444. It fails with `held` forced to 0.
- `fbx_worker::a_worker_that_never_exits_is_killed_at_its_limit` (Unix: a stand-in shell
  worker): a silent worker, and one that writes and closes its output without exiting, are each
  killed at a 0.5 s limit. With the old blocking wait the lingering one never returns.
- `fbx_worker::a_worker_writing_past_the_cap_is_killed` (Unix): `cat /dev/zero` as the worker,
  cap 1 MiB; the parent stops at the cap, kills it and returns.
- The stand-in workers are probed until they run, so a moment's `ETXTBSY` under parallel tests
  does not fail them (#979 review C1).

**Still open.** The deadline kills the worker, not a process the worker started that inherits
its stdout or stderr: the parent's reader threads would wait on it until it exits. The worker
starts none today. If it ever runs sandboxed code that could, kill the worker's process group
(Unix), or detach the readers so the parent returns at the deadline regardless (#979 review C2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 2: MARK; record `reviews/done-sweep/APIPE-45.md`; built in #979 (99950e5f), #1018 (550ff4d1); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### APIPE-25 Checked sizes in cooked texture decode

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | APIPE-31 | done |

Duplicate of APIPE-31, which carries the fix (batch13-ruling-b B3, Decision Maker 2026-11-21).

**Goal.** Off the P3b → P4 gate. Filed by the APIPE-06 done ruling (`reviews/done-sweep/batch7-ruling-b.md` B8). Cooked texture decode
computes level sizes unchecked (`texture.rs`:65 and :208).
- Use `checked_mul` in `level_bytes`, and cap width and height in `CookedTexture::decode` and
  `level_rgba16f` at the RHI's largest texture size.

**Tests.** A header of `u32::MAX` × `u32::MAX` with one empty mip is refused, not panicked on.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (cooked textures).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21) as a duplicate of APIPE-31, the WP of record by the duplicate ruling (`reviews/done-sweep/batch13-ruling-b.md` B3), in the same change that marks APIPE-31 done: its Goal (`texture.rs`:65 and :208 unchecked) is what 66948c6 fixes, and `reviews/b13-fixes-pr547-review.md` (G12) approves closing it here; merged in #547 (main 0a6615c9), the Decision Maker's clearance at f83b4990 on 9a64816a. Every dependency is `done`.

### APIPE-26 Release-cook test that pins the collider wiring in `write_release`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | KERN-18 | done |

**Goal.** Off the P3b → P4 gate. Filed by the KERN-18 done ruling (`reviews/done-sweep/batch9-ruling-a.md` A6) for
`reviews/genericity-pr264-review.md`'s follow-up, which no WP and no test covers: the collider
fingerprint `build_id_fields` adds in a release cook.

**Tests.** A release cook with and without a cooked collider gives build ids that differ only by
the collider fingerprint.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (build ids).

**Built.** `cook_tests.rs`'s `release_build_ids_differ_only_by_the_collider_fingerprint` cooks the
same two-box glTF in a release cook with `collision: "hull"` and without it, reads each
package's build id, and checks each against the id `write_release` would make from
`build_id_fields(level, colliders)` and the artifacts: the cook with a collider matches the
fields with the collider format and cooker and not those without, the one without matches only
the fields without, the two field lists differ by exactly `FORMAT_VERSION` and the cooker's
fingerprint, and every artifact but the collider is the same in both. A wiring that passed
`false` or `true` always fails it. Test only; no code changed.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-b.md` R4, #916 (`eba85dd1`) read on main; record `reviews/done-sweep/APIPE-26.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### APIPE-27 The asset database's read tools open read-only

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | ADB-02, APIPE-04 | done |

**Goal.** **On the P3b → P4 gate.** Filed by the APIPE-04 fix review (`reviews/sweep-fixes-pr527-review.md` W3). `asset_get`,
`asset_query`, `asset_search`, `asset_dependencies`, `asset_dependents` and `asset_provenance`
all need only `Permission::AssetRead`, and all open the database through `fn db`
(`euc_asset_pipeline/src/agent_surface/asset_db.rs`:142), which calls the writing
`AssetDb::open`. So a read grant can still rewrite a `.meta` and write `index.bin`: the defect
APIPE-04 was held for, in six more tools. ADB-02 stays done; this WP carries the defect.

**Change.** `fn db` uses `AssetDb::open_read_only`; `asset_record_write` (`AssetWrite`) keeps the
writing open.

**Tests.** One contract test over all six tools, as `validate_changes_nothing_in_the_project`
is for `asset_validate`: with only the `AssetRead` grant, every file in the project is
byte-identical afterwards and neither `index.bin` nor `.eucalyptus` appeared. It fails with the
writing open put back.

**Spec.** [asset-database.md](../../modules/assets/asset-database.md#agent-surface).

Built (review): `fn db` opens the database with `AssetDb::open_read_only`, so the six read tools
write nothing; `asset_record_write` keeps its writing open. `the_read_tools_change_nothing_in_the_project`
(`agent_surface/asset_db.rs`) gives a registry only `asset.read`, sets up two sidecars that claim
one id, calls each of the six tools in turn and, after each, compares every file and folder
under the project root (path, size, modification time) with the state before; it fails on
`asset_get` with the writing open put back.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): the Decision Maker's own read of #534's diff (one read-only open, with `asset_record_write` still writing; the snapshot test cannot pass vacuously; mutations a and b1 to b6 each fail), quoted in `reviews/done-sweep/APIPE-27.md`; merged in #534 (da44e716), with its logs `ci-logs/apipe27-ci-6fc5cb1.log` ("ci ok", no skips), `ci-logs/apipe27-debug-on-6fc5cb1.log`, `ci-logs/apipe27-targeted-427a2dc.log` and `ci-logs/apipe27-mutations.log`. Every dependency is `done`.

### APIPE-28 `asset_validate` reports the database's problems

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | APIPE-04 | done |

**Goal.** Off the P3b → P4 gate. Filed by the APIPE-04 fix review (`reviews/sweep-fixes-pr527-review.md` W2).
- `validate` drops `db.problems()`: a sidecar newer than the build, or an unreadable or orphaned
  one, is not indexed and not reported. Add the problems to the tool's output.
- `validate_changes_nothing_in_the_project` compares a whole-tree snapshot (path, size, mtime) of
  the project root, so a stray temporary file also fails it.

**Tests.** A sidecar with a newer `format` appears in `asset_validate`'s output; the contract
test fails when the tool leaves any new file under the project root.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md).

**Built.** `asset_validate` returns the database's `problems` (unreadable, orphaned or newer sidecars, duplicate ids). `validate_changes_nothing_in_the_project` compares a whole-tree snapshot (path, size, modified time) of the project root and checks a `format: 99` sidecar is reported.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row APIPE-28; record `reviews/done-sweep/APIPE-28.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### APIPE-29 Bounded clip decode

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | APIPE-04 | done |

**Goal.** Off the P3b → P4 gate. Filed by the ANIM-06 ruling (`reviews/done-sweep/batch11-ruling-b.md` B2), like AUD-16.
`content.rs` loads runtime content with `CompressedClip::decode(...)` and then `clip.to_ir()`.
`decode` allows a `frame_count` up to `u32::MAX` with 0-bit channels, and `to_ir` allocates
`frame_count` keys a track, so about 60 bytes can ask for about 16 GiB. Cap `frame_count` against
duration × rate and the expansion against a budget.

**Tests.** A crafted clip with a huge frame count and 0-bit channels is refused before it
allocates.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (animation import).

**Built.** `CompressedClip::decode` refuses a header the cook cannot write: a rate outside (0, `MAX_CLIP_SAMPLE_RATE` = 1000], a duration outside 0 to `MAX_CLIP_SECONDS` (3600), or a frame count other than `ceil(duration × rate) + 1`; and it sums the values `to_ir` would make (frames × (1 + channels) a track) as it reads tracks, refusing past `MAX_CLIP_IR_VALUES` (64 Mi, 256 MiB of `f32`) before allocating. `compress_clip` refuses a clip over the same budget, so the cook never writes one the runtime refuses. Tests: `anim::tests::a_crafted_clip_with_a_huge_frame_count_is_refused_before_it_allocates` (a 60-byte `u32::MAX`-frame header; 64 wide tracks of 0-bit channels at the largest legal header; bad rates and durations) and `the_cook_refuses_a_clip_over_the_expansion_budget`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row APIPE-29; record `reviews/done-sweep/APIPE-29.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### APIPE-30 Per-host step keys use the full host triple and a maths fingerprint in every build

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | APIPE-09 | done |

**Goal.** Off the P3b → P4 gate. Filed by the APIPE-09 done ruling (`reviews/done-sweep/batch11-ruling-b.md` B4). `Cooker::step_runner`
builds the `PerHost` tag as `ARCH-OS host_math_hex()`, but its comment claims the host's triple and
maths fingerprint. The tag leaves out the C runtime, which `host_triple()` includes and the audio
and collider cooks use, so a gnu and a musl build on one architecture share keys while their libm
can differ; and `host_math_hex()` is `none` without the `opus` feature. Use `host_triple()` and a
fingerprint that does not depend on the `opus` feature, and fix the comment.
- Doc nit for the same change: `double_cook` calls `register_sources`, so "writes no database
  record" holds for cook records only.

**Read first.** Module spec: "Implementation status" (APIPE-08, APIPE-15 and APIPE-09
paragraphs), the determinism row for third-party float encoders and PIPE-D9. APIPE-09's Built
paragraph and Review list above. `euc_ddc/src/step.rs` (`StepRunner::new`, `with_host_tag`,
`key`); `euc_asset_pipeline/src/cook.rs` (`Cooker::step_runner`), `audio_cook.rs`
(`host_triple`, `host_math_hex`, `audio_host_key`) and `collider_cook.rs` (`collider_key`,
`collider_host_math_hex`); `euc_audio_codec::host_math_fingerprint` and
`euc_physics_cook::host_math_fingerprint`.

**Change.** `euc_ddc`: new `src/host.rs` (the triple, the fingerprint and the tag) and its
exports in `src/lib.rs`; `StepRunner::new` defaults its host tag to `host_tag()`.
`euc_asset_pipeline`: `audio_cook::host_triple` re-exports `euc_ddc::host_triple`;
`Cooker::step_runner` passes `euc_ddc::host_tag()`; one test in `src/cook_tests.rs`.

**API.**

```rust
// euc_ddc
pub fn host_triple() -> String;                 // "x86_64-linux-gnu": arch, OS, C runtime
pub const HOST_MATH_FUNCTIONS: [&str; 15];      // each in f32 and f64
pub fn host_math_fingerprint() -> [u8; 32];     // blake3 of their bits over fixed inputs
pub fn host_math_hex() -> &'static str;         // once per process
pub fn host_tag() -> &'static [u8];             // "<triple>; math <hex>", once per process
```

**Steps.**
1. Move `host_triple` to `euc_ddc`, where every per-host key can reach it; the pipeline
   re-exports it, so the audio and collider keys keep the same bytes.
2. A maths fingerprint in `euc_ddc` that needs no feature: the libm calls a geometry,
   lighting or signal cook is most likely to make, in both precisions, over fixed inputs passed
   through `black_box` so the compiler cannot fold them with the build machine's maths, hashed
   after a domain string that names its version.
3. `StepRunner::new` keys per-host steps on `host_tag()` unless given another, and
   `Cooker::step_runner` passes it, with its comment saying what the tag holds.
4. The doc nit in APIPE-09's Review list.

**Tests.** The per-host tag names the C runtime, and its maths fingerprint is not `none` in a
build without `opus`. In `euc_ddc`: `the_triple_names_architecture_os_and_c_runtime`,
`the_fingerprint_is_real_and_stable_in_process`, `the_tag_is_the_full_triple_and_the_fingerprint`,
`a_per_host_key_follows_the_triple_and_the_maths_fingerprint` (the same host gives the same key;
another C runtime or another fingerprint gives another). In the pipeline:
`step_runner_keys_per_host_steps_on_the_full_triple_and_maths`, which runs with and without
default features.

**Done when.**
- `cargo test -p euc_ddc`, `cargo test -p euc_asset_pipeline` and
  `cargo test -p euc_asset_pipeline --no-default-features --lib`
- `cargo tree -p euc_ddc -e normal --prefix none | grep -c '^euc_'` prints 1
- `cargo run -p xtask -- ci`

**Review.**
- Cache key composition is on the module spec's "Human review required" list: check the tag's
  bytes in `StepRunner::key` and that a strict step's key does not change.
- Per-host step outputs cooked before this miss once; the audio and collider keys do not move.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (shared cache).

**Built (review).** Provisional on: none (APIPE-09 is done). `euc_ddc::host` holds
`host_triple` (moved from `audio_cook`, which re-exports it; it now also names the `uclibc`,
`newlib`, `ohos`, `sgx`, `p1` and `p2` runtimes, which were `none`), `host_math_fingerprint`,
`host_math_hex` and `host_tag`. `StepRunner::new` uses `host_tag()` by default and
`Cooker::step_runner` passes it, so the tag is `x86_64-linux-gnu; math <64 hex digits>` in every
build. The doc nit is fixed in APIPE-09's Review list. Tests as listed; `euc_ddc` still depends on
no engine crate.

Choices:
- The fingerprint lives in `euc_ddc`, the L0 crate every per-host step's runner is in, so one
  function serves every step; neither existing fingerprint could: the audio one is behind
  `opus` in `euc_audio_codec`, the collider one is two `f32` functions in `euc_physics_cook`,
  and the step runner may link neither.
- The audio and collider keys keep their own fingerprints, which cover what their encoders
  call; changing them would re-cook every Opus sound and hull with nothing gained. They share
  the triple function.
- `StepRunner::new` defaults to the real tag rather than an empty one, so a runner made outside
  the cooker (a world cook, a tool) cannot key per-host steps without the host. Tests that stand
  in for another host still pass their own.
- No version bump: the tag's bytes are in every per-host key, so the change re-keys exactly those
  steps; `DDC_LAYOUT_VERSION` is the on-disk layout, which did not change, and strict steps keep
  their keys.

Still open:
- Person check (delegated, Decision Maker, 2026-12-08, `reviews/done-sweep/batch36-ruling-a.md`: approved): the per-host key composition (`StepRunner::key` with `host_tag`), on the module
  spec's "Human review required" list as cache key composition.
- A fingerprint can only show maths that differ on the inputs it samples; a cook whose results
  differ elsewhere is still caught by the double-cook on the farm (APIPE-10).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-a.md` § APIPE-30: MARK; record `reviews/done-sweep/APIPE-30.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Person check (delegated, 2026-12-08): key composition approved. `--no-default-features --lib` 74 passed and `cargo tree -p euc_ddc` one `euc_` crate (`ci-logs/sweep2/extra-b36.log` L421 to L426). Every dependency is `done`.

### APIPE-31 Bounded cooked texture decode

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | APIPE-21 | done |

**Goal.** Off the P3b → P4 gate. Filed by the APIPE-21 done ruling (`reviews/done-sweep/batch13-ruling-b.md` B3; P3c rather than
P3b because APIPE-21 is P3c). `TextureFormat::level_bytes` multiplies width, height and the
texel size in `usize`, and `CookedTexture::decode` accepts any non-zero `u32` width and height:
at 2^31 × 2^31 (RGBA8, RGBA16F) or `u32::MAX` (BC) a debug build panics on overflow and a
release build wraps and accepts an empty level, which `decode_blocks` then turns into an
allocation near 2^64. The arithmetic came from 5e0f6c19 and APIPE-21 moved it unchanged. Cap
width and height (16384, the cook's own limit, or the renderer's device limit), compute level
sizes with checked `u64` arithmetic, and add MTEX to `tests/robustness.rs`.

**Tests.** A crafted 2^31 × 2^31 `MTEX` is refused in debug and release; MTEX joins the
robustness run.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (cooked formats).

**Built.** The same defect as APIPE-25, which this change also covers.
- `euc_asset_format::MAX_TEXTURE_PIXELS` is 16384 × 16384, the cook's own limit on an image.
  `euc_asset_pipeline::MAX_IMAGE_PIXELS` is now defined as it, so the two cannot drift.
  `CookedTexture::decode` refuses a top level with more pixels before it reads a level. The cap
  is on pixels, not on each side, because that is what the cook allows: a 32768 × 8192 image
  cooks, and a per-side cap would refuse that cooked texture. Whether a device can create a
  texture stays the renderer's check.
- `TextureFormat::level_bytes` returns `Option<usize>`, computed in `u64` with `checked_mul`.
  `None` never matches a level's length.
- `level_rgba8`'s block decode and `level_rgba16f`'s BC6H decode size their output with checked
  arithmetic, and refuse past the cap. This covers a `CookedTexture` built in code, which
  `decode` never saw. The block decode's own size check is checked arithmetic too.
- Tests:
  - `a_texture_too_large_to_size_is_refused` (`euc_asset_format`): 2^31 × 2^31 and
    `u32::MAX` × `u32::MAX` with one empty level, in every format, are refused by `decode`. A
    level read then refuses, or returns the stored bytes. At the cap the header passes, and one
    pixel over it is refused. The test passes in debug and release builds.
  - MTEX joins `euc_asset_pipeline/tests/robustness.rs`: an uncompressed cook and a block cook,
    each decoded and every level read.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): filed by `reviews/done-sweep/batch13-ruling-b.md` B3, its fix 66948c6 (MTEX sizes checked and capped at 16384 × 16384; MTEX in the robustness run) approved in `reviews/b13-fixes-pr547-review.md`; the old-code run fails as it should in debug (overflow) and release (accepted) (`ci-logs/b13-oldcode-66948c60.log`:34 to :67); merged in #547 (main 0a6615c9, parents 9a64816a and f83b4990, the Decision Maker's clearance at f83b4990 on 9a64816a), with the PR's logs `ci-logs/b13-ci-66948c60.log` (full gate, "ci ok", no skips), `ci-logs/b13-dbg-66948c60.log`, `ci-logs/b13-oldcode-66948c60.log`, `ci-logs/b13-mutations-66948c60.log` and `ci-logs/b13-targeted-f83b4990.log` at the merged head. Every dependency is `done`.

### APIPE-32 A cap on the `.mtl` bytes one OBJ import reads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the APIPE-03 done ruling (`reviews/done-sweep/batch15-ruling-b.md` B1.3), from
`reviews/apipe02-pr532-review.md` T7: on a case-insensitive file system each spelling of one `.mtl`
name reads the file again, up to `MAX_OBJ_MATERIALS` spellings of a file of up to `MAX_OBJ_BYTES`.
Memory stays bounded, but the reading can take hours. Cap the total `.mtl` bytes read per OBJ
import (for example at `MAX_OBJ_BYTES`).

**Tests.** An OBJ naming one `.mtl` in many spellings is refused once the total read passes the cap.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (importers).

**Built (review).** `import_obj` counts the bytes its `read` callback returns for `mtllib` files and fails the import once the total passes `MAX_OBJ_MTL_BYTES` (equal to `MAX_OBJ_BYTES`, 1 GiB), so many spellings of one `.mtl` on a case-insensitive file system cannot read it again and again. Test: `obj_import::tests::one_mtl_in_many_spellings_is_refused_once_the_total_read_passes_the_cap`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, clear in `reviews/p4m-b1-pr584-review.md`:98; record `reviews/done-sweep/APIPE-32.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### APIPE-33 The robustness bound sees refused requests, and the nightly run checks overflow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | APIPE-03 | done |

**Goal.** Off the P3b → P4 gate. Filed by the APIPE-03 done ruling (`reviews/done-sweep/batch15-ruling-b.md` B1.4).
`CountingAllocator::alloc` records a size only when `System.alloc` returns non-null
(`euc_memory/src/global.rs`:470 to :477), so a decoder on a fallible path that is refused on the test
machine passes, yet on a machine with more memory the same input is granted: `fetch_max` the
requested size before calling `System.alloc` (euc_memory, the architect's area). `gate.import_robustness`
runs `cargo test --release` (`verify/gates/engine.ron`:110), and the workspace sets no
`overflow-checks`, so the nightly run cannot see an arithmetic overflow: drop `--release` or pass
`--config profile.release.overflow-checks=true` (a `verify/gates` change, signed in advance by the
qa-lead in the ruling).

**Tests.** A refused oversized request still raises `largest_allocation`.

Amended by the batch 6a plan ruling (`reviews/p4m-b6a-plan-ruling.md`): B1.4 signs only the gate edit in advance; the `global.rs` change takes the architect's sign-off at review. The test's size is one no host grants, and a refusal moves only `largest`.

**Built.** `CountingAllocator::alloc` does `fetch_max` on `largest` before `System.alloc` (euc_memory, its own commit, no sign-off claimed in advance). `gate.import_robustness` passes `--config profile.release.overflow-checks=true` (verify/gates, its own commit, B1.4). Test: `euc_memory` `global::tests::a_refused_request_still_raises_largest` (a near-`isize::MAX` request is refused; `largest` equals it, `allocations` and `live_bytes` do not move; native only, as Miri reports such a request). The gate's run with the new flag: `ci-logs/p4m/apipe33-gate-import-robustness.log`.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (robustness).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row APIPE-33; with the architect sign-off on a90e723 (`euc_memory/src/global.rs`) given (A2); record `reviews/done-sweep/APIPE-33.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### APIPE-34 Audio codec follow-ups from the APIPE-08 review

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the APIPE-08 done ruling (`reviews/done-sweep/batch18-ruling-a.md` A2, F2), for
`reviews/apipe08-pr183-review.md`:16 to :26's follow-ups, unmet and untracked on main: 3, `audio_key`
(`cook.rs`:1336) keys every audio output `PerHost`, not only Opus; 4, `kernel_table` is rebuilt on
every call (`encode.rs`:337); 7, NaN and Inf reach `encode_float` (`encode.rs`:139); 9,
`decode_adpcm_block` panics on a short `out`, and `OpusStream::decode` returns `Ok(0)` for a buffer
shorter than one frame; 11, the WAV scale is 32767 against 32768; 8, an `eam_decode` fuzz target in
`engine/fuzz` over `media_format`, `decode_media` and `OpusStream`.

**Tests.** One per item; the fuzz target runs in the nightly fuzz job.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (audio cooking).

**Built.** Under the batch 6b ruling (`plans/p4m-b6b-plan.md`, non-finite samples refused).
- 3: `audio_cook::audio_output_key` keys a sound `PerHost` only when `may_choose_opus` (an explicit `opus`, or `auto` with `snd.cook_opus` on); PCM16 and IMA ADPCM keys hold the codec fingerprint alone. Test `cook_tests::only_a_sound_that_may_cook_to_opus_is_keyed_per_host`.
- 4: `encode::kernel_table` returns a shared table per rate, built once. Test `a_rates_kernel_is_built_once`.
- 7: `euc_audio_codec::refuse_non_finite` in `encode_media`, `encode_opus` and `cook_sound`: "sample F of channel C is NaN/inf/-inf; the source is corrupt", and the cook report prefixes the asset path. Tests `non_finite_samples_are_refused` (every codec) and `cook_tests::a_non_finite_sample_is_refused_by_asset_channel_and_index` (NaN, +inf and -inf in a float WAV).
- 9: `decode_adpcm_block` returns `Result` and refuses a short `out`; `OpusStream::decode` refuses a buffer under one frame. Test `short_buffers_are_refused`.
- 11: `PCM16_SCALE` = 32768 in the encoder, `decode_media`, the ADPCM decoder and `euc_audio`'s PCM stream; `FINGERPRINT` gains "pcm16 scale 32768", so the PCM16 and ADPCM goldens and the pinned sound key moved once. Tests `pcm16_is_exact_at_a_wavs_scale` and `cook_tests::a_sixteen_bit_wav_goes_through_the_cook_exactly`.
- 8: `engine/fuzz/fuzz_targets/eam_decode.rs` with seeds (PCM16, ADPCM, Opus with a loop); 120 s locally, clean (`ci-logs/p4m/b6b-fuzz-*.log`), a smoke run only. No nightly job runs `cargo fuzz` targets yet, so none was added to a gate.

Still open:
- The Tests line's "the fuzz target runs in the nightly fuzz job" is not met: no gate runs `cargo fuzz`. VER-07 (fuzz and mutation workers) owns nightly scheduling, with the module spec's 1 CPU-hour a night and REPL-28's `-malloc_limit_mb=64 -rss_limit_mb=2048`. Nightly: VER-07's `gate.fuzz` (batch-m1-ruling.md P2).
- Person check: approve the moved `GOLDEN_PCM16` and `GOLDEN_ADPCM` goldens and the pinned sound key in `png_scene_and_sound_keys_are_pinned`, all moved once by item 11's scale change (32767 to 32768); the PR 710 body classifies the diff. Approved by the PR 710 re-review (`reviews/p4m-b6b1-pr710-review.md`, Re-review, S7) under Ollie's standing instruction to follow the reviewer's recommendation (project message cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): one intended cause, the 32768 scale. Person check (delegated, Decision Maker, 2026-12-02): met, reviews/done-sweep/batch-m1-ruling.md P2.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row APIPE-34; Person check (delegated, Decision Maker, 2026-12-02): the moved goldens and pinned sound key met (P2); record `reviews/done-sweep/APIPE-34.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### APIPE-35 Texture usage strictness and a pinned cache key

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | APIPE-19 | done |

**Goal.** Off the P3b → P4 gate. Filed by the APIPE-19 done ruling (`reviews/done-sweep/batch21-ruling-a.md` A2, F1), from the entry's
follow-ups that guard correctness. (a) Refuse an unknown `usage` string (such as `"pixle"`) instead
of falling back. (b) A golden-key test with fixed `.meta` ids that pins one key each for a PNG, a
scene and a sound (PR #266 review N1). (c) Skip KTX2 jobs when `source_key` adds the
`texture-usage` and `color-images` inputs (N2). (d) Confirm that the `2d_top_down` starter sets
`cook.color_images: "exact"`, as the entry's MCP-18 follow-up names; nothing in `new-game.ron` or
`euc_knowledge` sets it.

**Tests.** An unknown usage is refused; the pinned keys hold; a KTX2 job is skipped under the new
inputs.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (textures).

**Built.** `check_texture_usage` refuses a `usage` the cook does not know, in the cook and in a folder read. `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default` pins one key each for a PNG, a scene and a sound with fixed ids, and checks a KTX2's key is the same under `exact` and `filtered`. The `2d_top_down` template now sets `cook.color_images: "exact"` in `new-game.ron` (it did not before), checked by `template_settings_are_saved`. Test: `an_unknown_texture_usage_is_refused`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row APIPE-35; record `reviews/done-sweep/APIPE-35.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### APIPE-36 One `.mtl` read is bounded too

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | APIPE-32 | done |

**Goal.** Off the P3b → P4 gate. Filed by the review of PR #584 (`reviews/p4m-b1-pr584-review.md` S4). APIPE-32 bounds the total
`.mtl` bytes one OBJ import reads, but each of the three `read` callbacks (`cook.rs`'s
`std::fs::read`, `lib.rs`'s `vfs.read`, `content.rs`'s `fetch_path`) reads one `.mtl` whole
before any size check, so one huge `.mtl` is still read whole once, and `load_mesh` appends every
`.mtl` it reads to `extra`. Pass the bytes left under `MAX_OBJ_MTL_BYTES` into the callback, so
each read stops at the limit, and keep `extra` within it.

**Tests.** A single `.mtl` over the cap is refused without being read past the cap through each of
the three callbacks.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (OBJ import).

**Built.** Batch 8. `import_obj` takes an `MtlRead` callback, `(path, limit)`, where
`limit` is the bytes left under `MAX_OBJ_MTL_BYTES`; each callback reads at most `limit + 1`
bytes and the import refuses anything past `limit`, so one huge `.mtl` is read only to the cap.
The old "too large" warning for a single file is gone: the cap refuses it first.
- `cook.rs` reads a prefix of the file (`read_prefix`: `File::take`).
- `lib.rs`'s `load_mesh` reads with `Vfs::read_prefix`, a new `euc_io` call; `extra`, which it
  hashes, gets only those bytes, so it stays within the cap.
- `content.rs` sends a path request with a length (`fetch_path_prefix`). In `euc_io`,
  `DirMount::read_stored` now reads only a path range's bytes from a loose file (it read the
  file whole and cut it); packages already read only a range's blocks.

Tests: `obj_import` `one_mtl_over_the_cap_is_refused_and_each_read_is_bounded` (each read is
told what is left; a file of exactly the cap is read, one byte more refused), and for each
callback's read a 64 GiB sparse `.mtl` read with a 4 KiB bound returns 4,097 bytes:
`cook::a_cook_prefix_read_reads_only_its_bound`,
`content::tests::a_bounded_path_fetch_reads_only_its_bound` and `euc_io`'s
`a_loose_prefix_reads_only_its_bound` (with a range and the missing and escaping paths). The
64 GiB tests run on Unix only, where `set_len` makes a sparse file (on NTFS it may reserve the
whole size), and remove their folder on drop, so a failed assert leaves nothing behind.

Round 1 of the #715 review (`reviews/p4m-b8-pr715-review.md`, S1): each callback is now a named
reader (`cook::mtl_reader`, `Content::mtl_reader`, `lib.rs`'s `mtl_reader`) that the import site
calls, and each has a test that a limit of 100 reads 101 bytes of a 10,000-byte file:
`cook::the_cook_mtl_callback_reads_only_its_bound` (and records what it read),
`content::tests::the_content_mtl_callback_reads_only_its_bound` and
`tests::the_load_mesh_mtl_callback_reads_only_its_bound` (and keeps the bytes for the cache key).
With `limit as u64 + 1` replaced by `u64::MAX` in all three, all three fail. The review's S3
(loose reads follow symlinks out of the mount) is filed as IO-14.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row APIPE-36; record `reviews/done-sweep/APIPE-36.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### APIPE-37 A browser client links no importers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | PLAT-24 | done |

**Scope.** The 2D web client links `image`, `exr`, `zune-jpeg` and the other source-format
importers through `euc_asset_pipeline`, and the 3D one fails to build on wasm32 because `ufbx`
needs a C library. A shipped client reads only cooked formats: split what the runtime loads
(cooked textures, sprite sheets, sounds, meshes) from the importers behind a feature the client
leaves off in its browser build, and measure the `.wasm` size before and after.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md).

**Goal.** A browser build of `euc_client` (wasm32), 2D or with `world`, links none of the
source-format importers (`image` with its PNG and JPEG codecs, `exr`, `ktx2`, `gltf`, `ufbx`,
`meshopt`) and still loads everything from a cooked package. A native client keeps every
importer, so a game run from cargo still reads its `content/` folder, and no game changes its
`Cargo.toml`.

**Read first.** This build spec's KERN-18 notes in the module spec ("meshes behind a default
feature"); `euc_asset_pipeline`'s `Cargo.toml`, `lib.rs` (`decode_png`, `encode_png`),
`raster.rs`, `image_import.rs`, `content.rs` (folder and package paths) and `scene_import.rs`
(`mesh_off`, the pattern to follow); `euc_client`'s `Cargo.toml` (`world`, the wasm32 table);
`xtask/src/server.rs` (`LEAN`, `check_lean`, `wasm_only_target`);
`ci/pre-merge.ron` (`test no mesh cook`); `docs/game-engine/web-play.md`.

Where the code stands: the image importers are not behind any feature. `image`, `exr` and `ktx2`
are plain dependencies, used only by `decode_png`, `encode_png` (`lib.rs`),
`decode_png_texture`, `decode_exr`, `encode_exr` (`raster.rs`), `decode_jpeg_texture`,
`encode_jpeg` and `decode_ktx2` (`image_import.rs`). `Content` reaches them only for a content
folder; a package's textures and sprite sheets decode through `euc_asset_format`. The mesh and
scene importers are behind `mesh` (KERN-18), but `euc_client`'s `world` and `euc_animation` (a
normal dependency, which uses only the IR and clip compression) both turn `mesh` on, so a 3D
wasm32 build compiles `ufbx`. Cargo features cannot depend on the target, and a crate cannot
depend on the same package twice under two names (`cargo metadata` and `cargo build` refuse it),
so the client cannot ask for the importers on native targets only: the pipeline itself leaves
them out of a wasm32 build.

**Change.**
- `euc_asset_pipeline/Cargo.toml`: `image`, `exr` and `ktx2` optional; a new feature `import`
  turns them on and is in `default`; `mesh` turns on `import` (the scene importers decode their
  embedded images). Every dependency `import` and `mesh` turn on (`image`, `exr`, `ktx2`,
  `gltf`, `ufbx`, `meshopt`, `euc_physics_cook`, `euc_geometry_build`, `euc_geometry_format`)
  moves under `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]`.
- A new `build.rs` sets `cfg(import)` and `cfg(mesh)` when the feature is on and the target is
  not wasm32; the code's `cfg(feature = "mesh")` become `cfg(mesh)`. So a wasm32 build is a build
  without `import` and `mesh`, whatever features a crate asks for.
- `raster.rs`, `image_import.rs`, `lib.rs`: the eight functions above keep their signatures in
  every build; without `cfg(import)` each returns an error from a new `import_off(what)` that
  names the feature ("this build has no source importers; turn on euc_asset_pipeline's `import`
  feature, or load the cooked package"). Nothing else moves: the cook still builds and refuses an
  image source, `Content` still opens a folder and refuses a source image (or serves its
  placeholder, as for a mesh source without `mesh`), and the package path is unchanged.
- `euc_client/Cargo.toml`: its `euc_asset_pipeline` dependency asks for `import`, so a native 2D
  client keeps reading its `content/` folder; `world` still turns on `mesh`.
- The crates that call the image functions or cook images and asked for no features ask for
  `import`: `euc_char_render`, `euc_vfx`, `euc_post` and `euc_renderer` (their `tools`
  previews encode PNG) and `euc_voxel_bake` (it decodes pixel images). Behaviour there is
  unchanged.
- `xtask/src/server.rs`: the `euc_asset_pipeline` `LEAN` row also bans `image`, `png`, `exr`,
  `ktx2` and `zune-jpeg`. New `WEB_LEAN` rows (a crate, the features it is built with, the
  packages it must not link) are checked by `check_web_lean` as a wasm32 build resolves them:
  edges only non-WebAssembly targets ask for (`cfg(not(<wasm term>))`, alone or as a direct
  term of `all`) are left out. Rows: `euc_client` with no features, and with `world`, each
  banning the importers. `check_server` counts them with the lean builds.
- `ci/pre-merge.ron`: `test no mesh cook` keeps testing the 2D cook, so it runs with
  `--features import`; a new `test no import` step runs the pipeline's `without_import` tests
  with no default features.
- Docs: the module spec's Implementation status, `progress.md`'s row, this WP.

**API.**

```rust
// euc_asset_pipeline: unchanged signatures, now errors without `import`.
pub fn decode_png(bytes: &[u8]) -> Result<ImageRgba, AssetError>;
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, AssetError>;
pub fn decode_png_texture(bytes: &[u8]) -> Result<TextureIr, AssetError>;
pub fn decode_exr(bytes: &[u8]) -> Result<TextureIr, AssetError>;
pub fn encode_exr(width: u32, height: u32, rgba: &[f32], half: bool) -> Result<Vec<u8>, AssetError>;
pub fn decode_jpeg_texture(bytes: &[u8]) -> Result<TextureIr, AssetError>;
pub fn encode_jpeg(width: u32, height: u32, rgba: &[u8], quality: u8) -> Result<Vec<u8>, AssetError>;
pub fn decode_ktx2(bytes: &[u8]) -> Result<CookedTexture, AssetError>;

// xtask::server
pub const WEB_LEAN: &[(&str, &[&str], &[&str])];
pub fn check_web_lean(json: &Value, rules: &[(&str, &[&str], &[&str])]) -> Result<usize, String>;
```

**Steps.**
1. Measure first: a throwaway 2D game outside the repository (`euc_client` with no default
   features, `EmptyCanvas`, and `Content::cooked_texture`, `texture`, `sprite_sheet` and
   `sounds_media` calls, as a 2D game makes them), `cargo build --release --target
   wasm32-unknown-unknown`, then `wasm-bindgen --target web`; record the `.wasm` sizes.
2. The pipeline feature and the `import_off` twins; gate the tests that call `image` directly.
3. The native-only dependencies and `build.rs`, the client's and the dependents' `import`.
4. `cargo tree -p euc_client --no-default-features --target wasm32-unknown-unknown -e normal`
   (and with `--features world`) shows none of the importers; a native `cargo tree` still does.
5. `WEB_LEAN` and its tests; the pre-merge steps.
6. Measure again with the same game and record both numbers in the Built paragraph.

**Tests.**
- `euc_asset_pipeline` (lib, no default features): `without_import::source_images_are_refused_naming_the_feature`
  (each of the eight functions on real magic bytes errors naming `import`; a folder `Content`
  with placeholders off refuses a `.png` texture and a sprite sheet the same way, and with
  placeholders on serves the texture placeholder);
  `without_import::a_cooked_package_loads_without_importers` (a package written by hand with a
  cooked RGBA8 texture, a sprite sheet, a PCM16 sound and a data file loads through
  `cooked_texture`, `texture`, `sprite_sheet`, `sounds_media` and `read`).
- `xtask`: `a_browser_build_leaves_out_native_only_edges` (a fixture where a client reaches an
  importer only through a `cfg(not(target_arch = "wasm32"))` edge passes `check_web_lean` and
  fails `check_lean`), `a_browser_build_follows_its_features_and_shared_edges` (the same importer
  through a `world` feature on a plain edge fails, with its path), `native_only_targets`
  (`native_only_target` on the forms it accepts and refuses), and `check_server`'s count includes
  `WEB_LEAN`.
- The existing pipeline and client tests pass unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo test -p euc_asset_pipeline
--no-default-features --features import --lib`; `cargo test -p euc_asset_pipeline
--no-default-features --lib -- without_import`; `cargo clippy -p euc_asset_pipeline
--no-default-features -- -D warnings`; `cargo test -p euc_client --no-default-features --test
client_2d`; `cargo clippy -p euc_client --no-default-features --target wasm32-unknown-unknown
-- -D warnings`; `cargo check -p euc_client --no-default-features --features world --target
wasm32-unknown-unknown` gets past every importer; `cargo test -p xtask server`; `cargo run -p
xtask -- check-server`; `cargo run -p xtask -- ci`. The Built paragraph records the `.wasm`
sizes before and after.

**Review.** The native client's closure is unchanged (`cargo tree -p euc_client -e normal` and
with no default features still show `image`, and with defaults `gltf`); nothing a server links
gains a dependency; the `without_import` errors name the feature; `WEB_LEAN` leaves out only
edges whose target excludes WebAssembly.

**Built (review).** As the Change list says, with one turn from the first plan: a native-only
renamed dependency of the client on the pipeline was tried first, and `cargo metadata` refuses a
crate that depends on one package under two names, so the pipeline leaves its importers out of
a wasm32 build itself (native-only dependencies, `build.rs` setting `cfg(import)` and
`cfg(mesh)`), and the client only asks for `import`. `euc_animation` keeps asking for `mesh`,
which is harmless in a browser build now.
- `cargo tree -p euc_client -e normal --target wasm32-unknown-unknown`, with no default
  features, with `world`, and with the defaults, shows none of `image`, `png`, `exr`, `ktx2`,
  `zune-jpeg`, `gltf`, `ufbx`, `meshopt`, `euc_physics_cook` or `euc_geometry_build`; the same
  tree for `x86_64-pc-windows-msvc` still shows them all with `world` and the image codecs
  without it. `Cargo.lock` is unchanged.
- `cargo check -p euc_client --no-default-features --features world --target
  wasm32-unknown-unknown` now builds (it stopped at `ufbx` before).
- Size, measured on Windows with a throwaway 2D game outside the repository (`euc_client` with no
  default features, `EmptyCanvas`, and `cooked_texture`, `texture`, `sprite_sheet` and
  `sounds_media` calls), `cargo build --release --target wasm32-unknown-unknown`, then
  `wasm-bindgen 0.2.130 --target web`, before (`main` 640a3c0d) and after: the raw `.wasm`
  11,575,771 to 10,644,034 bytes; the bound `_bg.wasm` 9,903,157 to 8,974,669 bytes (-928,488,
  9.4%); that gzipped at level 9, 2,828,541 to 2,537,243 bytes. No `wasm-opt` pass. The C parts
  (`zstd-sys`) were compiled with `zig cc` for wasm32, as this machine has no clang.
- Tests: `content::without_import::source_images_are_refused_naming_the_feature`,
  `content::without_import::a_cooked_package_loads_without_importers` (pipeline, no default
  features); xtask `server::tests::a_browser_build_leaves_out_native_only_edges`,
  `a_browser_build_follows_its_features_and_shared_edges`, `native_only_targets`, and
  `the_workspace_has_no_server_violations` now counts `WEB_LEAN`. The tests that call `image`
  directly, the PNG/EXR round trips in `raster.rs` and the data-image tests that encode 16-bit
  and grey PNGs need `cfg(import)`.
- Pre-merge: `test no mesh cook` runs with `--features import`; new `test no import` runs the
  `without_import` tests; `euc_build`'s `the_pre_merge_pipeline_reads` lists it.

Run on Windows: `cargo test -p euc_asset_pipeline` (143 passed; 1 failed,
`png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default`, whose sound key is
`PerHost` since APIPE-34 and pinned on Linux: a Windows host gives another key, with or without
this change), `cargo test -p euc_asset_pipeline --no-default-features --features import --lib`
(76 passed), `cargo test -p euc_asset_pipeline --no-default-features --lib -- without_import`
(2 passed), `cargo clippy -p euc_asset_pipeline --no-default-features` and `--no-default-features
--features import` and `--all-targets` with `-D warnings`, `cargo clippy -p euc_asset_pipeline
--no-default-features --features mesh,import --target wasm32-unknown-unknown -- -D warnings`,
`cargo test -p euc_client --no-default-features --test client_2d` (11 passed), `cargo clippy -p
euc_client --no-default-features --target wasm32-unknown-unknown -- -D warnings`, `cargo test -p
xtask server` (24 passed), `cargo test -p euc_build the_pre_merge_pipeline_reads`, `cargo clippy
--all-targets` over the pipeline, the client (with and without default features), `euc_voxel_bake`,
`euc_post`, `euc_vfx`, `euc_char_render`, `euc_renderer`, `xtask` and `euc_build` with `-D
warnings -A dead_code` (the four Linux-only `euc_platform::net` items fail `dead_code` on Windows
before this change), `xtask
check-server` (9 lean builds), `check-deps`, `check-settings`, `check-plan`. Not run here: the
full `cargo run -p xtask -- ci` (Windows cannot run it), so the coordinator's Linux gate is the
check of the whole workspace.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, the qa-lead sign-off below, reviews/done-sweep/batch30-ruling.md P3. The new `test no import` step and the changed `test no mesh cook` step in
  `ci/pre-merge.ron`.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Carried forward from PLAT-24, open a game's web build in a browser; this WP's
  build was measured, not opened in a browser.
- Out of scope, noticed: the browser build still compiles C through `zstd-sys` (`euc_compress`,
  via `euc_io`), which needs clang for wasm32; and the client's `opus` feature still turns on the
  pipeline's Opus encoder, which a browser never cooks with (AUD-20's area).

Provisional on: PLAT-24.

QA-lead sign-off (delegated, Decision Maker, 2026-11-28, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/ci/pre-merge.ron` `test no mesh cook` and `test no import` (7bc6ebb4), approved, reviews/done-sweep/retro-APIPE-37.md.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 15; the world wasm32 check run in `ci-logs/done-sweep/extra-b30.log` L38 to L40; carry: PLAT-24's browser check to VER-23 (P1); record `reviews/done-sweep/APIPE-37.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### APIPE-38 Cook for the web

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | APIPE-37, IO-16, AUD-20 | done |

**Scope.** A `web` cook target: textures in BC where the adapter has `texture-compression-bc`
(desktop Chrome) with an uncompressed or ETC2 fallback chosen at load, and the package laid out
in chunks sized for HTTP range reads, a layout IO-17's reader then follows. Sounds stay Opus, the
one cooked format every platform shares; the browser decodes it through AUD-20.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (cook targets).

**Goal (expanded at build time against the code).** A `web-client` cook preset whose package a
browser reads with HTTP range requests, and whose textures and sounds need nothing the browser
lacks.
- Textures cook to BC as for `pc-client`. The uncompressed fallback is the one the renderer
  already has: `upload_cooked_texture` uploads BC as it is where the device has
  `texture_compression_bc` (which `euc_rhi` asks the adapter for, WebGPU included) and decodes the
  levels to RGBA8, or RGBA16F for BC6H, on the CPU where it has not. So the package holds one
  copy. ETC2 is not cooked: it needs an encoder and a second copy, and desktop Chrome, the target,
  has BC.
- The package: `.mpak` already puts the header and every table before the data
  (`0..data_off`), so a reader fetches those first. New: range chunks. A writer given a chunk
  size pads so that no block crosses a chunk's end, counting chunks from `data_off`; the header
  records the size with an informational flag, so older readers read the package as before.

**Done when.** `eucalyptus-cook --target web-client` writes a package with range chunks of
`cook.web_range_chunk_kb`, BC textures and Opus sounds; a reader holding only the tables and a
level's chunks reads that level; a header that claims chunks its blocks do not keep is refused;
`cargo run -p xtask -- ci` passes.

**Tests.** `euc_io` `package::tests`: `range_chunked_packages_keep_every_block_inside_one_chunk`
(raw and zstd, 64 KiB and 1 MiB chunks; byte-identical; reads match an unchunked package; padding
at most one block a chunk), `the_tables_and_a_levels_chunks_are_enough_to_read_it`,
`range_chunk_sizes_and_layouts_are_checked`. `euc_asset_pipeline`:
`the_web_client_cooks_bc_and_opus_in_range_chunks`,
`the_web_range_chunk_setting_is_whole_4_kib_units_in_range`. The CPU fallback for BC is
`euc_renderer`'s existing `tests/texture.rs`.

**Built.**
- `euc_io`: `FLAG_RANGE_CHUNKS` (bit 2, informational), `PackageHeader::range_chunk` (after
  the path table's length in the header, so the signature covers it), `PackageWriter::
  set_range_chunk` (a multiple of 4 KiB from 64 KiB to 64 MiB), and for readers
  `PackageHeader::{read, table_len, range_chunks, chunks_for, chunk_range}` and
  `PackageReader::{level_span, level_chunks}`. A package with the flag mounts only if every block
  sits inside one chunk; a chunk size out of range is refused.
- `euc_asset_pipeline`: `CookTarget::web_client()` (`web-client`, platform `web`, BC textures,
  audio as every target cooks it) with `range_chunks: true`; other targets keep their keys and
  build ids. The setting `cook.web_range_chunk_kb` (default 1024) sets the chunk.
- No package format version change. A v2 build without this change ignores the flag and the
  field on unverified reads only: a build before APIPE-38 refuses a signed range-chunked package
  at verified mount, because the signature covers the re-serialised header, which that build
  writes without the field. Packages need an engine build that matches them, as they ship
  together (`reviews/p4w-pr967-review.md` C1). `tests/signing.rs`
  `a_signed_packages_range_chunk_is_covered_by_its_signature` holds the coverage (C2).
- Cost of BC only (review C4): `web-client` is for desktop browsers whose adapters have BC. On an
  adapter without it every texture takes the CPU decode, which costs 4 times the memory for BC7
  and BC5 (to RGBA8) and 8 times for BC6H (to RGBA16F), a 2048 x 2048 BC7 texture with mips
  growing from about 5.6 MB to about 22 MB, plus decode time on the page's one thread. Mobile
  browsers' adapters mostly offer ETC2 and ASTC rather than BC; APIPE-50a and APIPE-50b add a package variant
  for them.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 3: MARK; built in #967 (`7571ca00e`), reviewed in `reviews/p4w-pr967-review.md` (its conditions met); its C3 full ci in `ci-logs/p4w/apipe38-ci.log`; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### APIPE-39 BC7 `balanced` meets its 4K cook budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | APIPE-14 | done |

**Goal.** A 4096 × 4096 texture with every mip cooks to BC7 at the default quality
(`balanced`) within the budget row's 1.5 s target on typical content and under its 4 s hard
limit on content that is hard for the encoder, both on 16 cores. APIPE-14 left it at about
2.0 s scaled to 16 cores on typical content and about 6 s on hard content, past the hard limit.
The encoder stays deterministic: the same texels give the same bytes on every machine, worker
count and CPU feature set.

**Read first.** APIPE-14 above, its Built paragraph and Still open; `euc_asset_pipeline/src/bc7.rs`
(the search: `bc7_encode_block_with`, `rank`, `partitioned`, `fit`, `quantize_fit`, `evaluate`,
`GOOD_ENOUGH`) and `texture.rs` (`bc7_encode_block`, the mode 6 encoder every block starts with,
and `encode_blocks`, which spreads blocks over the cook's `JobSystem`);
`tests/bench_bc7.rs::bench_bc7_4k` and this module spec's Performance budgets row for it.

**Change.** `euc_asset_pipeline/src/bc7.rs` (the ranking, the fits, the candidate check, tests),
`src/texture.rs` (the mode 6 fit, a rounding helper), `tests/bench_bc7.rs` (a hard-content
measurement). This module's spec and `progress.md` row 8. No public API, setting or dependency
changes.

**API.** None changes. Internally:

```rust
// bc7.rs
struct Ranking { /* each texel's moments, the partitions in order of a floor under their estimates */ }
impl Ranking {
    fn new(texels: &[[u8; 4]; 16], subsets: u8, chans: Range<usize>) -> Self;
    fn best(&self, keep: usize, count: u8) -> Vec<(f32, u8)>; // = rank(..)[..keep], bit for bit
}
// texture.rs
pub(crate) fn round_half_away(v: f32) -> f32; // f32::round without the library call
```

**Steps.**
1. Measure where `balanced` spends a hard block (callgrind instruction counts, which are
   repeatable where wall time in a shared container is not): partition ranking, the fits, the
   mode 6 base, the candidate decodes.
2. Rank partitions without estimating most of them: a floor under each partition's estimate
   that needs no power iteration, partitions visited in floor order, the visit stopped once a
   floor ranks after the last estimate kept. The kept partitions must be exactly the first of
   the full ranking, so bytes do not move.
3. Take a candidate block's error from its fits rather than packing and decoding it, and stop
   fitting a candidate once its error so far loses.
4. Integer and allocation-free inner loops in the fits and the mode 6 encoder, written so the
   compiler can vectorise them; any arch-gated intrinsic must give the scalar path's bits and be
   tested against it.
5. If bytes move: bump `TEXTURE_PROCESSOR_VERSION`, re-pin each moved golden as a Person check,
   and hold `balanced`'s PSNR on APIPE-14's generated images within 0.1 dB.
6. Record the bench before and after, on this container's cores, and the hard content's time.

**Tests.**
- `ranking_keeps_the_full_rankings_best`: on random blocks of every kind and blocks of each
  generated image, `Ranking::best` gives the full ranking's first 1, 2 and 8 entries bit for bit,
  for two subsets over RGB and RGBA and three over RGB, from 16 and 64 partitions.
- `round_matches_the_library`: `round_half_away` equals `f32::round` on every half point within
  ±70,000 and its neighbours, and on a million random values below 2^31.
- Debug builds assert, for every candidate the encoder offers, that its fits' error equals the
  error of its packed decode, so every encoder test checks step 3.
- `bc7_encode_is_deterministic` and `bc7_multi_mode_quality` keep their pins: the bytes and
  quality of every quality level are unchanged.
- `measure_bc7_4k_hard` (ignored, takes `bench::exclusive()`): the hard-content time.

**Settings.** None.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo test --release -p euc_asset_pipeline
--test bench_bc7 -- --ignored --nocapture` shows `bench_bc7_4k` within the target and the hard
content under the hard limit, scaled to 16 cores; `cargo run -p xtask -- budgets-sync --check`;
`cargo run -p xtask -- ci`.

**Review.** Check the floor's soundness argument (the floor must be at or under the f32 estimate
as computed, rounding included, or the ranking can drop a partition): the equivalence test is
its evidence. No `unsafe`, no runtime CPU dispatch. If bytes do not move there is no version bump
and no re-cook.

**Spec.** [asset-pipeline](../../modules/assets/asset-pipeline.md), the BC7 paragraphs in
Implementation status and the Performance budgets row.

**Built (review).** Provisional on: APIPE-14 (review; merged to main).

- **Same bytes.** Every change keeps every quality's output byte for byte, so
  `TEXTURE_PROCESSOR_VERSION` stays 5, no golden moves and nothing re-cooks:
  `bc7_encode_is_deterministic`'s hashes for `fast`, `balanced` and `thorough` and every
  `bc7_multi_mode_quality` pin pass unchanged. So `balanced`'s PSNR on APIPE-14's images is what
  it was: gradient 47.36, independent 26.17, shapes 51.64, cutout 42.11 (alpha 50.34), mask
  30.92 (alpha 29.08), normals 38.34 dB, a loss of 0.00 dB.
- **Where the time went** (release wall time per block on the independent-channel image,
  before): 72 µs, of which ranking the 64 two-subset and 64 three-subset partitions took 44
  (each estimate is six steps of power iteration per subset); callgrind then split the rest
  between the fits (about two thirds) and the mode 6 base.
- **Ranking.** `Ranking` keeps each texel's moments and orders the partitions by a coarse
  floor: the subset scatter's trace less its Frobenius norm (which bounds its largest
  eigenvalue), over the count, from the exact integer scatter in f64. Partitions are visited in
  that order; the visit stops when a floor ranks after the last estimate kept (estimate then
  partition, as the full sort orders them), and a partition whose fine floor (the trace less
  `sqrt(|S²|)`, a tighter eigenvalue bound) ranks after it is passed over. Each ceiling is
  raised by 2e-5 of itself, several times what rounding moves the f32 estimate (its trace sum
  and the power iteration's Rayleigh quotient, each within about 1e-6 of the Frobenius norm),
  so a floor is under the estimate as computed; floors of subsets sum in the estimate's order,
  and rounding is monotone, so the sums keep the order. Moments are packed into sixteen i32
  lanes (count, four sums, ten distinct products) so a sum is four vector adds, and subset
  membership comes from const masks.
- **Candidates.** A candidate's error is the sum of its fits' errors, which already compare each
  texel with the palette the decoder builds; it is packed only if it wins (debug builds assert
  the sum against a decode). Modes 4 and 5 skip the scalar fit when the colour fit alone loses,
  and partitioned modes stop at the first subset whose running error loses.
- **Inner loops.** The mode 6 fit compares a texel with all 16 entries channel by channel in
  i32 and takes the least `error * 16 + entry` (lowest entry on ties, as before), with no heap
  allocation; `evaluate` builds only the palette's entries, in i32, and projects in i32 where
  it divided in i64; the balanced p-bit choice quantises each endpoint once per p-bit, where it
  quantised up to three times; `round_half_away` replaces `f32::round`, a library call on
  baseline x86-64. SIMD is left to the compiler on plain integer code, whose lanes give the
  scalar bits by construction (and Rust never reassociates or fuses floats), so there is no
  `unsafe` and no runtime dispatch; Miri was not run, as nothing here is `unsafe`.
- **Measured** on this container (4 cores, Xeon at 2.1 GHz, release, median of 5; before is
  `origin/main` at 0936898 with the same bench file): `bench_bc7_4k` 6.43 s → 4.12 s, about
  1.03 s scaled to 16 cores, under the 1.5 s target; `measure_bc7_4k_hard` (every block three
  independent channels with noise, so none is good enough for mode 6) 26.9 s → 12.5 s, about
  3.13 s on 16 cores, under the 4 s hard limit. Two runs of the final code gave 3.95 and
  4.12 s, and 12.2 and 12.5 s; the slower are recorded.
- **Bench.** `bench_bc7_4k` still takes `bench::exclusive()` and records the budget row;
  `measure_bc7_4k_hard` shares its cook loop and prints its median for this record without
  recording a budget sample.

Still open:
- Person check: both 16-core figures are this container's 4-core times divided by four; a run
  on the 16-core reference workstation (`cargo test --release -p euc_asset_pipeline --test
  bench_bc7 -- --ignored --nocapture`) replaces the scaling. Hard content keeps about 22 % headroom under the hard limit by scaling,
  less if 16 cores share memory bandwidth or turbo worse than 4.
- The mode 6 base (every block starts with it) is now the largest single cost on typical
  content; making it cheaper needs a non-exhaustive index search, which would move `fast`'s
  bytes and with them the lightmap bake's and the impostor step's, so it is left.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-a.md` § APIPE-39: MARK WITH CARRY (VER-20); record `reviews/done-sweep/APIPE-39.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Carried to VER-20: the 16-core reference run of `bench_bc7` (sweep at 356e91b5: 1.11 s and 3.42 s scaled; `ci-logs/sweep2/extra-b36.log` L526, L529). Every dependency is `done`.

### APIPE-40 BC6H two-region encoder meets the 0.18-stop worst case on crossed channels

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | LGT-33, APIPE-14 | done |

**Goal.** Filed by the LGT-33 done ruling (`reviews/done-sweep/batch28-ruling.md` row 16; `reviews/done-sweep/retro-LGT-33.md` S1
and N1). On the crossed-channel image in `bc6h_round_trip_error_bound` the two-region encoder's
mean meets APIPE-14's target (0.0278 stops against 0.029), but its worst texel is 0.217 stops
against 0.18. LGT-33 and APIPE-14 each left it to the other; this WP owns it. Try a wider search
(both ends' insets, more modes nudged) or modes 12 to 14. In the same change, write the cook
encoder's `.powi(2)` in its error sums (`euc_asset_pipeline` `texture.rs`) as `x * x`, so the
determinism claim holds by construction rather than by codegen.

**Tests.** `bc6h_round_trip_error_bound` holds the worst texel on the crossed channels within
0.18 stops; `bc6h_encode_is_deterministic` still passes. Any key or golden that moves is re-pinned
and listed as a person check.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (texture compression),
APIPE-14, LGT-33.

**Built.** The wider search, not modes 12 to 14 (one region cannot follow channels that
vary in two directions). `bc6h_two_region` now keeps the best fit in each of the ten two-region
modes (over the two partitions fitted, as before) and nudges every mode whose error after the
refits is within a quarter of the best mode's (`BC6H_NUDGE_WITHIN`, 5/4), not only the best; the
least error after the nudges wins (then the least before them, then the lower mode), in
`bc6h_two_region_nudge`. The worst texel was a coarse mode's: in the image's top row blue
crosses a half-float exponent step (40 to 32) inside one region, so the region's single blue
value has a 28-half-step window that keeps both rows within 0.18 stops; the 8-bit mode 7 won on
the sum of squares before nudging and missed it (0.217), and the 9-bit mode 6, fourth before
nudging, lands inside it after (0.1787). The cook encoder's error sums write `x * x` where they
had `.powi(2)` (the estimate's off-line distance, its scale and the anchor distance); that alone
left every byte as it was. Measured on `bc6h_round_trip_error_bound`, crossed channels: mean
0.0278 → 0.0278 stops, worst 0.2167 → 0.1787; gradients unchanged (0.0134, 0.0695). The test now
asserts the crossed mean ≤ 0.029 and worst ≤ 0.18 (they were < 0.036 and < 0.28). Cost, this
container: the test takes 2.3 s → 2.7 s in a debug build and 0.06 s → 0.08 s in release; the
crossed image's 192 blocks encode in about 0.72 s → 0.97 s in a debug build. The GPU capture
encoder (`euc_lighting`'s `capture_encode`, LGT-34) runs the same search with the ratio as a
constant per pipeline variant (`enc_nudge`, `enc_five_quarters`, `enc_nudge_limit`): the
shipping `lighting.capture_encode_two_region` nudges within 1/1 (review C6, below), and a 5/4
variant built only by the parity tests is the cook's bit for bit on lavapipe. Re-pinned, person
checks:
`bc6h_encode_is_deterministic`'s hash (`0xcbdfc4687ed65286` → `0xc0ab347228d967a2`);
`TEXTURE_PROCESSOR_VERSION` 5 → 6, so every source's cook key moves and every texture re-cooks
once: `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default`'s three keys
(and the sound's key without `opus`) and `a_png_key_is_pinned_and_sheets_key_on_their_own_input`'s
PNG key. The `bc6h_format_golden` bytes did not move.

Review conditions (`reviews/p4m-pr926-review-b.md` C1 to C4, and C6 from its addendum):
- **Parity (C1).** `gpu_bc6h_matches_the_cpu_encoder` (`euc_lighting` `tests/runtime_captures.rs`)
  now also encodes `bc6h_round_trip_error_bound`'s crossed channels (64 × 48, 192 blocks; the
  generator is shared as `euc_asset_pipeline::bc6h_crossed_channels`, hidden from the docs). On
  llvmpipe or lavapipe (by adapter name, `software_adapter`) `hold_to_the_cpu` asserts every
  two-region block bit for bit on all three inputs; other adapters keep LGT-32's tolerance.
  Measured on llvmpipe (`ci-logs/p4m/apipe40-c1-parity.log`): test blocks 2304 of 2304 (1318
  two-region), two-hue blocks 576 of 576, crossed channels 192 of 192 (184 two-region). The
  test also asks the CPU encoder how it chose each crossed block (`bc6h_encode_block_nudges`, a
  hidden diagnostic beside `bc6h_encode_block`; the cook never calls it): 62 blocks had more than
  one mode nudged and 6 of them were won by a mode other than the best before nudging, the case
  APIPE-40's choice changes, and the test fails if none is. Since C6 every input runs at both
  nudge ratios; the counts at this head are under C6 below.
- **Bake keys (C2).** `CaptureBakeStep` and `LightmapBakeStep` (`euc_lighting_bake`) write their
  blocks with the cook's encoders, so their versions in cache keys now carry
  `TEXTURE_PROCESSOR_VERSION` as `ImpostorStep` carries its baker's:
  `(TEXTURE_PROCESSOR_VERSION << 16) | CAPTURE_BAKE_STEP_VERSION` (3 → 0x60003) and
  `(TEXTURE_PROCESSOR_VERSION << 16) | LIGHTMAP_BAKE_STEP_VERSION` (2 → 0x60002).
  `ImpostorStep` (BC7 and BC4, the same gap since APIPE-14) carries it too:
  `(TEXTURE_PROCESSOR_VERSION << 24) | (IMPOSTOR_BAKER_VERSION << 16) | IMPOSTOR_STEP_VERSION`
  (0x10001 → 0x6010001), with a compile-time check that each part fits its bits. Every baked
  capture, lightmap and impostor re-bakes once. No test pins these steps' cache keys (the pinned
  lightmap and UV hashes are of the bytes, which do not move), so nothing is re-pinned;
  `the_bake_steps_key_on_the_texture_cooks_version` (`euc_lighting_bake` `tests/lightmaps.rs`)
  holds the two lighting steps' versions. (Delegated, Decision Maker, 2026-12-08: accepted, batch45-ruling-a A3.) Person check: the three step versions above, and that
  a warm cache re-bakes captures, lightmaps and impostors once. `euc_lighting_bake` already
  depends on `euc_asset_pipeline`, so no crate edge was added.
- **The key without Opus (C3).** `cargo test -p euc_asset_pipeline --no-default-features
  --features mesh,remote --lib cook_tests::png_scene_and_sound_keys` passes
  (`ci-logs/p4m/apipe40-c3-nonopus-key.log`). The pre-merge step that keeps it checked is filed as
  APIPE-47 (`engine/ci` is the qa-lead's).
- **GPU cost (C4, re-run after C6).** Lavapipe (llvmpipe, LLVM 20.1.2, this container, 15
  frames each; a run at this tree, repeated at the commit in `ci-logs/p4m/apipe40-c5-evidence-*.log`),
  main acf1285b → this head:
  `measure_capture_encode_two_region` mode 11 30.6 → 27.2 ms, two-region 168.9 → 151.1 ms
  (5.5× → 5.6× mode 11's; main's shader, run in this tree the same afternoon, took 161.2 ms,
  so the run-time encode is LGT-34's within this machine's noise); the `bench_capture_encode` row's median through
  `measure_capture_costs_on_any_adapter` (High, two-region on) 219.0 → 205.0 ms. The 5/4 nudge
  at run time, before C6, cost 303.7 and 382.9 ms. `bench_capture_encode` itself records nothing
  on a software rasteriser. (Carried: already in VER-20's Still open.) Person check (VER-20): LGT-31's (LGT-34's) reference sample of
  `bench_capture_encode` (High) against the 0.3 ms target and 0.6 ms hard limit, without
  APIPE-40's cost; a wider run-time nudge (5/4) is a later setting, ruled on with that sample in
  hand (LGT-48).
- **One search, two policies (C6).** The two-region search takes its nudge ratio as a
  parameter (`bc6h_two_region(halves, mode11, nudge_within)`, crate-private). The cook nudges
  within 5/4: `bc6h_encode_block`, and through it the texture cook, the capture bake, the
  lightmap bake and VT pages, writes the bytes it wrote before C6 (`bc6h_encode_is_deterministic`
  passes untouched; `TEXTURE_PROCESSOR_VERSION` stays 6). Run-time captures keep the best-only
  nudge, LGT-34's cost: `bc6h_encode_block_runtime` (hidden from the docs, like the other oracle
  functions) is the search at 1/1, and the shipping `lighting.capture_encode_two_region`
  pipeline does the same (`CAPTURE_NUDGE_WITHIN`). One departure from the review's wording: at
  1/1 the search nudges the best block alone, the first of equal errors in partition-then-mode
  order, as LGT-34 chose it, and not every mode tied with it. Ties are common on run-time
  captures: the three modes with 11-bit endpoints give the same block wherever their deltas fit,
  and nudging every tied mode took the run-time two-region encode to 227 and 237 ms in two runs
  on lavapipe, against 156 ms nudging the best block alone and 161 ms for main's shader in the
  same session. The run-time policy is therefore LGT-34's encoder byte for byte:
  `bc6h_runtime_policy_nudges_the_best_only` pins its hash to the `0xcbdfc4687ed65286` that
  `bc6h_encode_is_deterministic` held before APIPE-40, and main's `texture.rs` run beside this
  one gave the same block on all 20,192 of a wider random and crossed set. Baked and run-time
  captures can differ in a few blocks, always in the cook's favour: the cook nudges a superset of
  the modes, so its block never has more error (the test holds it on 300 random blocks and on the
  crossed channels, where 6 of 192 blocks are better in the cook). Parity holds per policy:
  `gpu_bc6h_matches_the_cpu_encoder` and `gpu_two_region_blocks_are_the_cooks` run the 1/1
  pipeline against `bc6h_encode_block_runtime` and a 5/4 variant (`gpu_bc6h_encode_nudging`,
  built only in the tests) against `bc6h_encode_block`, and
  `bc6h_slot_is_the_cpu_encoding_of_the_halves` holds the slot to `bc6h_encode_block_runtime`
  (every two-region block bit for bit on llvmpipe or lavapipe). Measured on llvmpipe, every
  block bit for bit at both ratios: test blocks 2304 of 2304 at each (1313 two-region at 1/1,
  1318 at 5/4), two-hue blocks 576 of 576 at each, crossed channels 192 of 192 at each (184
  two-region), every slot mip. The crossed image's "won by a mode other than the first"
  assertion stays at 5/4 (6 of 62). In the WGSL the modes to nudge are listed before any is
  nudged, so every thread nudges at the same place in its loop (`enc_nudge`,
  `enc_five_quarters`, `enc_nudge_limit`); `capture_encode_wgsl(two_region, nudge_within)` takes
  the ratio as a constant per pipeline variant and allows 1/1 and 5/4 only.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A3, #926 (`7d73ae52`): merged tree 55ccca27 = the final head 37ec26a1, full ci `ci-logs/p4m/batch3-37ec26a1-ci-r5.log`; review B's C1 to C6 met (C5 `apipe40-c5-evidence-ee9cf3d9.log`); review A's C1 to C3 met (`28a8c8c7`); record `reviews/done-sweep/APIPE-40.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### APIPE-41 The asset pipeline's tests pass with its import feature off, and CI keeps it so

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** `cargo test -p euc_asset_pipeline --no-default-features` passes, and so does every
other build a game trims the pipeline to (without `mesh`, with or without `opus`), and the
pre-merge pipeline runs those builds' whole test suites, so a test that needs an importer can no
longer land without saying so. APIPE-30 found about 30 tests failing under `--no-default-features
--lib` because they need `import`; APIPE-37 made the importers optional so a browser client links
none, but its `test no import` step runs only the two `without_import` tests, so the gap was
invisible and growing. The same sweep covers the other workspace crates with default features
whose trimmed test build is broken in the same way.

**Read first.** This build spec's APIPE-30 and APIPE-37 (Built paragraphs); the module spec's
Implementation status (APIPE-37 paragraph); `euc_asset_pipeline`'s `Cargo.toml` (`[[bin]]` and
`[[test]]` `required-features`, the `import`, `mesh` and `opus` features) and `build.rs`
(`cfg(import)`, `cfg(mesh)`); `src/cook_tests.rs` (the per-test `#[cfg(mesh)]` pattern),
`src/sprite_sheet.rs` (its tests), `src/lib.rs` (`png_encode_round_trips`); the build-system
spec's "CI graph as data" (BUILD-08) and `engine/ci/pre-merge.ron`; `euc_build/src/ci.rs`
(`the_pre_merge_pipeline_reads`); `xtask/src/server.rs` (`LEAN`, `WEB_LEAN`) for the builds a
browser or server trims; the audio-engine spec's AUD-12 paragraph.

**Change.**
- `euc_asset_pipeline`: each test that cooks, decodes or encodes a source image is
  `#[cfg(import)]` (the `build.rs` cfg, so it is off in a wasm32 build too), and the helpers only
  those tests use with it. Sprite sheet refusals that stop before the image is read run in every
  build, against a reader that panics if the image is read. Parts of a test that need an importer
  are a `#[cfg(import)]` block or a test of their own.
- `euc_asset_pipeline/Cargo.toml`: the integration tests that run the `eucalyptus-cook` binary
  (`fbx_worker`, `robustness`, `record_links`) require `opus` and `mesh`, as the binary does.
- `euc_asset_pipeline`: the `opus`-without-`mesh` test build compiles (`decode_audio` imported
  under `any(mesh, feature = "opus")`), and the pinned key test has the sound's key without Opus.
- `euc_verify_harness`: `tests/euc_test.rs`'s fixture test is `#[cfg(feature = "fixtures")]`,
  since the crates below the ECS take the harness without fixtures.
- `ci/pre-merge.ron`: `test no mesh cook` and `test no import` run every test target
  (`--tests`) with no filter; `test no opus cook` (a filtered subset of `test no import`) is
  folded into it; new `test no mesh cook with opus` (`import,opus`, a native 2D game with sound)
  and `test harness without fixtures`. `euc_build`'s `the_pre_merge_pipeline_reads` lists them.
- Docs: this WP, the module spec's Implementation status, `progress.md`, the audio-engine spec's
  list of no-Opus steps.

**API.** None. Test code, manifests' test targets and CI data only.

**Steps.**
1. Run `cargo test -p euc_asset_pipeline --no-default-features --tests --no-fail-fast` and list
   what fails and why.
2. For each failing test: if what it checks happens before any importer runs, build its input
   directly and keep it in every build; otherwise gate it with `#[cfg(import)]`. Do not weaken an
   assertion; a split keeps every assertion in one of the halves.
3. The same for `--features import`, `--features opus`, `--features import,opus` and
   `--features mesh`, lib and integration tests, with clippy `--all-targets -D warnings` on each.
4. Sweep: every workspace crate with a `default` feature list, `cargo test -p <crate>
   --no-default-features --tests --no-fail-fast`. Fix those this WP may edit; list the rest.
5. The pre-merge steps, timed against the steps they replace.

**Tests.** No new tests; the existing ones run in more builds:
- `cargo test -p euc_asset_pipeline --no-default-features --tests` (every lib test that does not
  need an importer, the refusal tests among them; `sprite_sheet::tests::image_below_the_folder_is_read`
  split out of `image_outside_the_folder_is_refused`, whose refusals now run without importers).
- The same with `--features import`, `import,opus`, `opus` and `mesh`, and with the defaults.
- `cargo test -p euc_verify_harness --no-default-features`.
- `cargo test -p euc_build the_pre_merge_pipeline_reads`.

**Settings.** None.

**Done when.**
- `cargo test -p euc_asset_pipeline --no-default-features --tests`, with `--features import`,
  `--features import,opus`, `--features opus`, `--features mesh`, and `cargo test -p
  euc_asset_pipeline`
- `cargo clippy -p euc_asset_pipeline --all-targets -- -D warnings` with each of those feature sets
- `cargo test -p euc_verify_harness --no-default-features`
- `cargo test -p euc_build the_pre_merge_pipeline_reads`
- `cargo run -p xtask -- ci`

**Review.**
- No assertion is lost: each gated test still runs with the defaults, and each split keeps its
  assertions.
- The gates use `cfg(import)`, not `cfg(feature = "import")`, so a wasm32 test build (which has no
  importers whatever its features) gates the same tests.
- The CI step change is a person check (`engine/ci` is a protected area, owner qa-lead).

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (Implementation status),
[build-system.md](../../modules/build-ops/build-system.md) (CI graph as data).

**Built (review).** Provisional on: none. It builds on APIPE-37 (done, P4w), which is not listed as a dependency because P4 may not depend on a later milestone. As the Change list says. Before,
`cargo test -p euc_asset_pipeline --no-default-features --lib` ran 61 tests and failed 30; now
every build passes: no default features 70 lib tests, `import` 95, `opus` 73, `import,opus` 98,
`mesh` 165 lib tests plus its integration tests, the defaults 168 lib tests plus every
integration test. Clippy `--all-targets -D warnings` is clean in each.

Choices:
- The gate is `cfg(import)`, the cfg `build.rs` sets, not `cfg(feature = "import")`: the code
  under test is compiled on `cfg(import)`, so a wasm32 test build, which never has importers,
  gates the same tests. It follows the per-test `#[cfg(mesh)]` already in `cook_tests.rs`, rather
  than moving tests into a gated module, so each test stays beside its neighbours.
- Tests whose check happens before any importer runs keep running everywhere: the sprite sheet
  refusals (not Aseprite, rotated frames, not a PNG, an image outside the folder, a missing
  direction row, rows of different lengths, direction counts, hostile numbers) now run against a
  reader that panics if the image is read, which also pins that they refuse before reading it.
  The pixel-image refusal test keeps its KTX2 case in every build; only writing its EXR needs
  the importers. A part that does need an importer is a `#[cfg(import)]` block (the 8193-wide
  PNG, the record built from an imported sheet) or, for `image_outside_the_folder_is_refused`'s
  accepted path, its own test, `image_below_the_folder_is_read`.
- The eleven cook tests and twelve sprite sheet tests that cook or decode a source PNG, EXR or
  sheet image, and `png_encode_round_trips`, are gated: what they check is the importer's output,
  so building their input another way would test something else.
- The pinned-keys test pins the sound's key without Opus too (`7467365c…`): a build without
  `opus` keys sounds on no Opus maths fingerprint (APIPE-30), so the key differs by design.
- CI: one step per trimmed build, each running `--tests` with no filter. `test no opus cook` was
  a filtered subset of the no-default build and is folded into `test no import`; `test no mesh
  cook with opus` is new because the `opus`-without-`mesh` test build did not compile and nothing
  built it. A generic "every crate without default features" step was not added: testing crates
  together unifies their features through dev-dependencies (and hides exactly this breakage), and
  one step per crate would cost a compile each for crates the sweep found clean.
- Measured on 4 cores, pipeline rebuilt and dependencies warm: the three old steps took 15.3 s
  (4.9 + 10.2 + 0.2), the four new ones 32.7 s (10.2 + 12.3 + 8.5 + 1.7), about 17 s more per run.

Sweep, `cargo test -p <crate> --no-default-features --tests --no-fail-fast` over every workspace
crate with default features: `euc_asset_pipeline` and `euc_verify_harness` (its `euc_test` test
did not compile without `fixtures`) were broken and are fixed here; `euc_platform`,
`euc_audio_codec`, `euc_audio`, `euc_nav_build`, `euc_input`, `euc_tls`, `euc_package`,
`euc_telemetry` and `euc_client` pass. None is broken in another agent's area, so there is
nothing to hand on. The crates `xtask check-server`'s `LEAN` and `WEB_LEAN` rows trim are among
these (`euc_client`, `euc_telemetry`, `euc_asset_pipeline`) or have no default features.

Still open:
- Person check: `engine/ci/pre-merge.ron` (a protected area, owner qa-lead): `test no mesh cook`
  and `test no import` run every test target with no filter, `test no opus cook` is folded into
  `test no import`, and the new `test no mesh cook with opus` and `test harness without fixtures`.
- Only the pipeline and the harness are held in CI; the other nine crates pass today but no step
  builds them without default features. A check that every crate with a `default` list has a
  trimmed test step, or is listed as exempt, would keep that, and is not built. Filed and built
  as BUILD-34 (done), which folds `test no import` and `test harness without fixtures` into
  its step.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-a.md` § APIPE-41: MARK; record `reviews/done-sweep/APIPE-41.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). `test no mesh cook` and `test no mesh cook with opus` signed off (qa-lead, delegated); the Done-when's other commands in `ci-logs/sweep2/extra-b36.log` (L128, L295, L340). Every dependency is `done`.

### APIPE-42 Shared derived-data cache retention and pruning

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | APIPE-09, APIPE-22 | done |

**Goal.** A team's or farm's shared derived-data cache stops growing without bound. Every
processor version bump (APIPE-14's `TEXTURE_PROCESSOR_VERSION`, APIPE-30's host tags, any
`CookStep::VERSION`) gives every entry it touches a new key, and the old entries are never read
again. A person or a farm job runs `eucalyptus-cook ddc prune --shared`, which by default only
reports what it would remove (entries, bytes, oldest, newest); `--apply` removes it. A folder
share is pruned by time since last use and a total size cap, safely while other machines read
and write. An S3 bucket's retention is a published lifecycle rule the command prints
(`eucalyptus-cook ddc lifecycle`), with the client-side prune as an explicit fallback for stores
that have none. An HTTP cache's retention is its server's. Nothing prunes a shared cache
automatically.

**Read first.** Module spec: "Derived-data cache" (its Eviction line: local LRU bounded by
`ddc.local_max_gb`; shared by time since last access plus pinned-for-release retention), the
settings table (`ddc.*`), Implementation status (APIPE-09 and APIPE-22 paragraphs, whose Not
built lists name shared-cache retention). This build spec's APIPE-09 (write policy, integrity
is the reader's job), APIPE-22 (Built: the remote layout, the client, SigV4, credentials from
the environment only, the loopback server) and APIPE-30 (how per-host keys are formed).
`euc_ddc/src/{cache,shared,key}.rs` (`DerivedDataCache::trim`, the local LRU by file time;
`write_entry`'s temporary names; `FolderShare`; `CacheKey::builder`), `euc_ddc_remote/src/
{remote,http,sigv4,loopback}.rs`, `euc_asset_pipeline/src/bin/eucalyptus-cook.rs` (`ddc-stats`),
`asset-pipeline.settings.ron`. VER-35 (`euc_verify_harness::scratch_dir`).

**Change.**
- `euc_ddc`: new `src/retention.rs` (`RetentionPolicy`, `SharedEntry`, `PrunableCache`, `plan`,
  `prune`, `PruneReport`); `src/shared.rs` (`FolderShare` implements `PrunableCache`; a read
  refreshes a stale entry's time); `lib.rs` re-exports; `tests/retention.rs` (new; dev-dependency
  `euc_verify_harness`).
- `euc_ddc_remote`: new `src/list.rs` (ListObjectsV2 query and response, ISO 8601 times);
  `src/remote.rs` (`RemoteShare` implements `PrunableCache` for S3: list and DELETE; an HTTP
  cache refuses); `src/lib.rs` (`open_prunable`, `s3_lifecycle_rule`); `src/loopback.rs` (list
  with paging, DELETE, object times); `tests/prune.rs` (new).
- `euc_asset_pipeline`: `src/settings.rs` reads the two new keys; `src/bin/eucalyptus-cook.rs`
  gains `ddc prune` and `ddc lifecycle`; `src/lib.rs` re-exports what the binary needs.
- `asset-pipeline.settings.ron`: `ddc.shared_max_age_days`, `ddc.shared_max_gb`, both live.
- Docs: the module spec's Derived-data cache notes and Implementation status; `progress.md`.

**API.**

```rust
// euc_ddc
pub struct RetentionPolicy {
    pub max_age: Duration,         // ddc.shared_max_age_days: unused this long goes
    pub max_bytes: Option<u64>,    // ddc.shared_max_gb (0 = none): oldest first past it
}
pub const PRUNE_GRACE: Duration;   // one hour: nothing used this recently is ever removed
pub struct SharedEntry { pub key: CacheKey, pub bytes: u64, pub last_used: SystemTime }
pub trait PrunableCache {
    fn describe(&self) -> String;
    fn scan(&self) -> Result<Vec<SharedEntry>, DdcError>;
    /// Removes `entry` unless it was used after the scan saw it.
    fn remove(&self, entry: &SharedEntry) -> Result<Removed, DdcError>;
    /// Leftovers that are no entry: a folder share's trash and stale temporary files.
    fn sweep(&self, now: SystemTime, apply: bool) -> Result<(u64, u64), DdcError>;
}
pub enum Removed { Gone, Kept }
pub enum PruneReason { Age, Size }
pub fn plan(entries: &[SharedEntry], policy: &RetentionPolicy, now: SystemTime)
    -> Vec<(usize, PruneReason)>;
pub fn prune(cache: &dyn PrunableCache, policy: &RetentionPolicy, now: SystemTime, apply: bool)
    -> Result<PruneReport, DdcError>;
pub struct PruneReport { /* scanned entries and bytes, oldest, newest, chosen by age and by
    size, removed, kept (used since the scan), failed, debris; lines() */ }
impl PrunableCache for FolderShare { /* file times; rename into trash, then delete */ }

// euc_ddc_remote
impl PrunableCache for RemoteShare { /* S3: ListObjectsV2 and DELETE; HTTP: refused */ }
pub fn open_prunable(url: &str, project_root: &Path, apply: bool, options: &RemoteOptions,
    env: &RemoteEnv) -> Result<Box<dyn PrunableCache>, DdcError>;
/// The bucket lifecycle rule (S3 JSON) that expires this address's entries.
pub fn s3_lifecycle_rule(url: &str, max_age_days: u32, env: &RemoteEnv)
    -> Result<String, DdcError>;
```

**Steps.**
1. Keys. A key is a blake3 hash over the processor name, its version and every input
   (`CacheKey::builder`), so neither a key nor an entry says which processor or version made it;
   an entry from an old version cannot be picked out by looking at it. It does not need to be:
   no cook asks for an orphaned key again, so it stops being used and time since last use finds
   it. Entries are not reframed to carry a version (that would empty every cache for a gain the
   age rule already gives).
2. The policy, shared by every backend: an entry not used for `max_age` goes (reason `Age`);
   then, while the rest is over `max_bytes`, the least recently used go (reason `Size`); nothing
   used within `PRUNE_GRACE` goes, whatever the cap, so a running cook's fresh entries survive.
   It is the local cache's policy (LRU by file time, `DerivedDataCache::trim`) with an age limit
   added, and it is a pure function (`plan`) of the scan and a time the caller passes in.
3. Folder share. Last use is the later of a file's modified and accessed times. A read
   (`FolderShare::get`) sets the modified time when it is more than a day old, best effort (a
   read-only mount just does not refresh), so a reader marks what it uses without writing entry
   bytes; a write already sets it. Removal renames the entry into `<root>/v1/trash/` (same volume,
   so atomic), checks its time again and puts it back if a machine used it after the scan, then
   deletes it. A reader that has the file open reads it to the end (the bytes are never
   truncated); a reader that opens after the rename gets a miss. `sweep` empties the trash and
   removes temporary files more than a day old (a writer that died mid-write).
4. S3. Retention belongs to the bucket: `eucalyptus-cook ddc lifecycle` prints a lifecycle rule
   (expire objects under `<prefix>/v1/entries/` after `ddc.shared_max_age_days`, abort incomplete
   multipart uploads after a day) for `aws s3api put-bucket-lifecycle-configuration` or the
   store's equivalent. S3 keeps no access time, so the age is since the entry was written; a hot
   entry that expires comes back from the first writer with a local copy (a writer uploads a
   local hit the shared cache lacks). The client-side prune is for stores with no lifecycle
   rules: ListObjectsV2 (paged, signed like every request), only keys that parse as entries under
   the address's prefix, last use = `LastModified`, DELETE each chosen one. Deleting needs
   credentials, from the environment, as APIPE-22.
5. HTTP. `open_prunable` refuses an `http(s)://` address with an error that says the server's own
   eviction keeps it (bazel-remote's `--max_size`, nginx's `proxy_cache_path max_size`
   `inactive`).
6. The command. `eucalyptus-cook ddc prune --shared [--dry-run|--apply] [--max-age-days N]
   [--max-gb N] [--project DIR]` reads the policy from the settings (flags override for one run),
   opens `ddc.shared_url`, and prints the report; dry run is the default and changes nothing.
   `eucalyptus-cook ddc lifecycle [--project DIR]` prints the S3 rule. No cook, editor or agent
   path calls `prune`.

**Tests.** `euc_ddc` unit: `plan` by age, by size and with the grace period. `euc_ddc/tests/
retention.rs` with `scratch_dir`: a dry run reports and removes nothing; the age cap; the size
cap removes the least recently used first; an entry used after the scan is kept; a reader that
holds an entry open while it is pruned reads all of it, and readers looping over a share while
it is pruned see only whole entries or misses; a read refreshes a stale time; the sweep removes
the trash and stale temporary files and keeps fresh ones; files that are not entries are never
touched. `euc_ddc_remote/tests/prune.rs` against the loopback server, with AWS's published
example keys only: a dry run lists across pages and deletes nothing; `--apply` deletes the old
entries signed and leaves objects that are not entries; the size cap; an HTTP cache refuses; the
lifecycle rule's prefix. Unit: the list response parser (escapes, paging, hostile input) and
ISO 8601 times.

**Settings.** `ddc.shared_max_age_days` (Int 1 to 3650, default 30) and `ddc.shared_max_gb`
(Int 0 to 1048576, default 0: no size cap), both `live: true` (read by `ddc prune` and
`ddc lifecycle`). `PRUNE_GRACE` and the one-day refresh and temporary-file ages stay constants
(safety bounds, not deployment choices).

**Done when.** `cargo test -p euc_ddc -p euc_ddc_remote -p euc_asset_pipeline`; `cargo run -p
xtask -- check-deps`, `check-server`, `check-settings`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** Nothing prunes automatically; dry run is the default; a folder entry is only ever
renamed and then deleted, never truncated or rewritten; only objects that parse as entries under
the address's prefix are listed for deletion; no test reaches past 127.0.0.1; no key but AWS's
published example keys; no new third-party crate.

**Spec.** [Derived-data cache](../../modules/assets/asset-pipeline.md#derived-data-cache).

**Built (review).** `euc_ddc`: `src/retention.rs` (`RetentionPolicy`, `PRUNE_GRACE`,
`SharedEntry`, `PrunableCache`, `Removed`, `PruneReason`, `plan`, `prune`, `PruneReport` with
`lines()`), `FolderShare` implementing `PrunableCache` (file-time scan; rename into
`v1/trash/`, check again, put back or delete; `sweep` of the trash and of temporary files past
`STALE_TEMP_AFTER`), `FolderShare::get` refreshing a modified time older than `REFRESH_AFTER`,
and `open_shared_folder` (the folder half of `open_shared`, which now calls it).
`euc_ddc_remote`: `src/list.rs` (the ListObjectsV2 query in canonical order, the response parser,
ISO 8601), `RemoteShare` implementing `PrunableCache` (paged, signed listing of the entries
under the address's prefix; DELETE; an HTTP cache refuses), `open_prunable` and
`s3_lifecycle_rule`; the loopback server gained listing with paging (`set_list_page`), DELETE
and object times (`set_object_modified`). `euc_asset_pipeline`: the two settings,
`PipelineSettings::ddc_retention`, `open_prunable_cache`, `shared_lifecycle_rule` (each with a
folder-only path without the `remote` feature), and `eucalyptus-cook ddc prune` and
`ddc lifecycle`. Tests: `euc_ddc` unit `plan_by_age_then_size_and_never_inside_the_grace`,
`settings_map_to_a_policy`; `euc_ddc/tests/retention.rs` (9, on `scratch_dir`): a dry run, the
age cap, the size cap, an entry used after the scan kept, a reader holding an entry open
reading all of it, four readers looping over a share during a prune seeing only whole entries
or misses, the read refresh, the sweep leaving fresh temporary and foreign files, a missing and
an empty share; `euc_ddc_remote` unit tests for times, query encoding and listings (escapes,
paging, eleven hostile bodies); `euc_ddc_remote/tests/prune.rs` (7, loopback, AWS's example
keys only): a dry run over seven pages deleting nothing, `apply` deleting two entries with
signed requests and leaving four objects that are not entries, the size cap, keys needed to
delete and wrong keys refused, an HTTP cache and an empty address refused, a folder address,
the lifecycle rule's prefix; `euc_asset_pipeline/tests/ddc_prune.rs` (2, the binary): dry run
by default, `--shared` required, `--dry-run --apply` refused, `--apply`, a flag override, the
lifecycle rule and the refusals. `check-deps`, `check-server`, `check-settings` and
`check-plan` pass.

Provisional on: nothing protected. No new crate, no new layer edge (`euc_ddc` gains the
dev-dependency `euc_verify_harness`, which is not an edge).

Choices made here (the owner delegated design decisions; none marks an Open section Decided):
- **File times, not a sidecar index.** An index on a share is one more file every machine must
  lock and keep true; the file's own times cannot disagree with the entry. Last use is the later
  of modified and accessed time, and a read refreshes a modified time more than a day old, so
  reads count even on a `noatime` mount, a reader writes no entry bytes (APIPE-09's "a reader
  never writes" is about contents), and a busy share sees at most one metadata write per entry
  a day. On a read-only mount the refresh fails quietly and writes still count.
- **Rename into a trash folder, check again, then delete.** The rename is atomic on one volume,
  a reader that already has the file keeps reading whole bytes (nothing is truncated), and an
  entry a machine used between the scan and the rename is put back. A writer that puts the same
  key in that instant can lose its entry: that costs one miss, never a wrong answer, because
  every entry is checked against its hash.
- **The local cache's policy plus an age.** Least recently used first by file time is
  `DerivedDataCache::trim`'s rule; retention adds the age limit and a one-hour grace so a prune
  beside a running cook never takes what it just wrote. `plan` takes the time as an argument, so
  it is deterministic and the tests fix it.
- **No version-first pruning.** Keys are blake3 over processor, version and inputs, and entries
  carry no processor name; reframing every entry to add one would empty every cache. Orphans
  are found by age instead, which is exactly what stops being read after a bump.
- **S3: the bucket's lifecycle rule first.** S3 does the expiry itself, server-side and free,
  so `ddc lifecycle` prints the rule (expire `<prefix>/v1/entries/` after the age, abort
  incomplete multipart uploads after a day) and the client prune is for stores without one. S3
  keeps no access time, so both measure from the write; a hot entry that expires comes back from
  the first writer with a local copy, since a writer uploads a local hit the shared cache lacks.
  Deletes are one DELETE each: DeleteObjects needs a Content-MD5 or checksum header and saves
  little for a command a person runs.
- **A trait of its own (`PrunableCache`).** `SharedCache` is what a cook holds; keeping delete
  off it means no cook path can prune.
- **Dry run by default, `--apply` to delete, `--shared` required.** The command names what it
  touches, and the flags `--max-age-days` and `--max-gb` override the settings for one run.

Still open:
- Release pinning (the spec's "pinned for release builds"): a release cook could record its keys
  and a prune keep them; not built.
- A mark-from-roots prune (keep every key a given cook of a branch would read) would remove
  orphans at once rather than after the age; not built.
- On S3 an entry read often but written long ago still expires; S3 Intelligent-Tiering or a
  writer that refreshes hot entries could change that.
- The remote prune is checked against loopback only, not AWS S3, MinIO or R2.

Person check:
- The defaults: 30 days and no size cap, and the one-hour grace.
- That a reader refreshing a stale file time on a folder share is acceptable under APIPE-09's
  write policy (it changes metadata only, never entry bytes).
- That printing the S3 lifecycle rule, rather than applying it through the API, is the wanted
  route (applying replaces the bucket's whole lifecycle configuration).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-a.md` § APIPE-42: MARK; record `reviews/done-sweep/APIPE-42.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Defaults (30 days, no size cap, one-hour grace) accepted (delegated); the remote prune read in `reviews/done-sweep/batch35-ruling-security.md`. Every dependency is `done`.

### APIPE-43 Cook virtual textures to `MVTX` pages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-40, APIPE-14 | done |

**Goal.** A texture asset marked virtual cooks to a streamed virtual texture: `MVTX` version 2
pages in the block format its usage asks for (sRGB colour to BC7 sRGB, linear data to BC7,
normal maps to BC5, HDR to BC6H, RGBA8 or RGBA16F where the target does not block-compress or
BC6H cannot hold the image), at the page size the runtime reads (`r.vt.page_size`), with the BC7
search `cook.bc7_quality` sets, through the derived-data cache and with every page encoded on the
cook's kernel jobs. The pages are a sub-asset of the texture in the package, which the renderer's
VT runtime streams by byte range; the texture's main artifact becomes a small ordinary texture
(at most `cook.vt_fallback_px` a side) for previews and for anything that does not sample
virtual textures. REND-04 and REND-40 built the format, the page cook and the runtime, but the
cook is a function nothing in the pipeline calls (REND-40's Still open).

**Read first.** Module spec: "Cook graph and cache keys" (how a texture's usage resolves),
"Processor plugins", "Determinism rules", the settings table, Implementation status (APIPE-14,
APIPE-35, APIPE-41). Renderer module spec: "Virtual texturing", the cooked format row (pages
"produced by asset-pipeline processors registered by this crate"). Renderer build spec: REND-04
(steps 2 and 3, the format and the cook), REND-40 (Built, Still open). This build spec's APIPE-14
and APIPE-35. `euc_renderer_vt/src/{layout,format,cook,lib}.rs` and `tests/{cook,io}.rs`;
`euc_asset_pipeline/src/{cook,texture,settings,content}.rs`; `euc_asset_format/src/{lib,
texture}.rs`; `euc_asset_db/src/record.rs` (`types`); `asset-pipeline.settings.ron`,
`renderer.settings.ron` (`r.vt.page_size`); `engine/layers.ron`.

**Change.**
- The format and the cook move below the pipeline, because the pipeline (L1) cannot call
  `euc_renderer_vt` (L3) and the cook binary links only the pipeline. `euc_asset_format` (L0,
  which already holds the runtime texture formats and the BC decoders) gains `src/vt.rs`: the
  layout (`VtLayout`, `VT_BORDER`, `VT_MAX_MIPS`, `VT_MAX_PAGES_PER_SIDE`), the `MVTX` format
  (`VtPageFormat`, `VtAddress`, `VtHeader`, `VtIndex`, `decode_page`, `VT_MAGIC`,
  `VT_VERSION`), `srgb_to_linear` and its table, and `VtFormatError`. `euc_asset_pipeline` gains
  `src/vt_cook.rs`: `VtCookDesc`, `cook_virtual_texture`, `cook_virtual_texture_hdr` (moved as
  they are) and the processor. `euc_renderer_vt` keeps its public paths by re-exporting them
  (`format`, `cook`, `layout`), keeps `PageKey` and `VirtualTextureId`, and maps
  `VtFormatError` into `VtError` (`From`); its runtime does not change. No bytes change: the
  same functions, the same `MVTX` version 2.
- `euc_asset_pipeline`: `src/cook.rs` (the virtual-texture branch of the texture step and its
  key inputs), `src/settings.rs` (`cook.vt_fallback_px`; `VtCookSettings` reads `r.vt.page_size`
  from `config/renderer.ron`), `src/content.rs` (`Content::virtual_texture`), `src/lib.rs`;
  tests in `src/cook_tests.rs`.
- `euc_asset_db`: `types::VIRTUAL_TEXTURE` (`euc.virtual_texture`).
- `euc_renderer_vt`: dev-dependency on `euc_asset_pipeline` with `import`, and
  `tests/pipeline.rs`, which cooks a texture end to end and streams it.
- `asset-pipeline.settings.ron`: `cook.vt_fallback_px` (live).
- Docs: the module spec (texture usage paragraph, settings table, Implementation status), the
  renderer build spec's REND-40 Still open line and the renderer module spec's cooked format row
  (who produces the pages), `progress.md`.

**API.**

```rust
// euc_asset_format::vt (moved from euc_renderer_vt; re-exported there at the old paths)
pub struct VtLayout { pub width: u32, pub height: u32, pub page_texels: u32, pub border: u32 }
pub enum VtPageFormat { Rgba8Unorm, Rgba8Srgb, Rgba16Float, Bc7Unorm, Bc7Srgb, Bc5Unorm, Bc6hUfloat }
pub enum VtAddress { Clamp, Wrap }
pub struct VtHeader { /* as REND-40 */ }
pub struct VtIndex { /* as REND-40 */ }
pub fn decode_page(format: VtPageFormat, slot_texels: u32, bytes: &[u8]) -> Result<Vec<u8>, VtFormatError>;
pub fn srgb_to_linear(code: u8) -> f32;
pub enum VtFormatError { Layout(String), Format(String) }

// euc_asset_pipeline
pub use vt_cook::{cook_virtual_texture, cook_virtual_texture_hdr, VtCookDesc};
/// The sub-asset path of a virtual texture's pages under its texture.
pub const VIRTUAL_TEXTURE_SUB_PATH: &str = "virtual";
pub fn virtual_texture_id(texture: AssetId) -> AssetId;
/// The page format a texture of `usage` cooks to for `compression`; HDR when `hdr`.
pub fn vt_page_format(usage: TextureUsage, hdr: bool, bc6h_safe: bool, compression: Compression)
    -> VtPageFormat;
/// The renderer's `r.vt.page_size`, from `config/renderer.ron`; `cook.vt_fallback_px` is
/// `PipelineSettings::vt_fallback_px`.
pub struct VtCookSettings { pub page_texels: u32 }
impl VtCookSettings { pub fn load(project_root: &Path) -> Result<Self, AssetError>; }
/// `.meta`: `None` unless `virtual: true`; the border from `virtual_address`.
pub fn virtual_address(importer: Option<&ImporterMeta>) -> Result<Option<VtAddress>, AssetError>;
pub use euc_asset_format::vt;
impl Cooker { pub fn set_vt_settings(&mut self, vt: VtCookSettings); }
impl Content { pub fn virtual_texture(&self, path: &str) -> Result<AssetId, AssetError>; }
```

**Steps.**
1. Opting in. A standalone image (PNG, JPEG or EXR) is virtual when its `.meta` importer
   settings hold `virtual: true`; `virtual_address: "wrap"` cooks wrapped borders (a tiling
   texture), and the default is `"clamp"`. The decision is the author's, per asset, beside
   `usage`, because only the material that samples it knows whether it samples virtually; there
   is no size threshold, which would silently change what a material can bind. A `virtual` or
   `virtual_address` value of the wrong kind is a cook error, as an unknown `usage` is
   (APIPE-35). Refused with a reason: a KTX2 (its levels are already made), `usage` `data` or
   `pixel` (exact texels, which box mips and borders do not keep), and sides that are not powers
   of two or are smaller than a page (the layout's own rule). Images embedded in scenes are not
   virtual.
2. Format. The usage resolves as for any texture. A block target cooks colour to `Bc7Srgb`,
   linear to `Bc7Unorm`, normal maps to `Bc5Unorm` and HDR to `Bc6hUfloat` when BC6H can hold it
   (no alpha below 1, no negative values, not a normal map: the texture cook's rule), else
   `Rgba16Float`; an uncompressed target cooks to `Rgba8Srgb`, `Rgba8Unorm` or `Rgba16Float`.
   HDR halves are rounded from the image's floats with `f32_to_f16`.
3. The cook. The page cook runs on the cooker's kernel job system (one job a page, as REND-40),
   with `cook.bc7_quality` and the page size of `r.vt.page_size`, read from the project's
   `config/renderer.ron` because the runtime refuses a texture cooked at another size. The pages
   are a sub-asset at `virtual` (`AssetId::derive(texture, "virtual")`, independent of the
   sub-asset policy) of type `euc.virtual_texture`. The main artifact is an ordinary texture of
   the image box-halved until its larger side is at most `cook.vt_fallback_px`, cooked by the
   texture cook as its usage asks.
4. Keys. A virtual texture's source key adds one input, `virtual-texture`, holding the VT cook's
   version, the `MVTX` version, the page size, the fallback size, the address mode and the BC7
   quality; other textures keep their keys. The texture processor version already covers the
   encoders (APIPE-14 bumps it when their bytes change), and it is in every texture's key.
5. Loading. `Content::virtual_texture(path)` gives the pages' asset id in a cooked package, after
   checking the registry holds it as a virtual texture; a content folder is not cooked, so it says
   to cook. The renderer streams it with `VtOpen` and `VirtualTextures::add_streamed`.

**Tests.** `euc_asset_pipeline` (`cook_tests.rs`, with `import`): a virtual colour PNG cooks to
BC7 sRGB pages equal to `cook_virtual_texture` of its texels and a fallback no larger than
`cook.vt_fallback_px`; a normal map cooks to BC5, an EXR to BC6H and an EXR with alpha to
RGBA16F; an uncompressed target cooks RGBA8; `virtual_address: "wrap"`; the refusals (KTX2, data,
pixel, a side that is not a power of two, a wrong-kind setting); keys: a second cook is a cache
hit with the same bytes, and the page size, fallback size, address and BC7 quality each move the
key of a virtual texture and of no other texture; the cook is the same bytes on 1 and 4 workers;
the settings read. `euc_asset_format`: the moved unit tests. `euc_renderer_vt/tests/pipeline.rs`:
a release cook of a project holding a virtual colour texture and a virtual normal map, opened as a
package through `Content`, streamed with `VtOpen` and `IoPageSource` into a
`VirtualTextureSystem` until every page of a mip is resident, each landed page equal to the same
page of the direct cook; `Content::virtual_texture` refuses a texture that is not virtual. Every
existing `euc_renderer_vt` test passes unchanged.

**Settings.** `cook.vt_fallback_px` (Int 16 to 4096, default 256, Project, live): the larger side
of a virtual texture's ordinary fallback texture. `cook.bc7_quality` (live already) is now read by
the virtual-texture cook too. `r.vt.page_size` (the renderer's, live already) is read by the cook
as well; its help already says virtual textures are cooked at that size. The `.meta` keys
`virtual` and `virtual_address` are per-asset importer settings, not project settings.

**Done when.** `cargo test -p euc_asset_format -p euc_asset_pipeline -p euc_renderer_vt
-p euc_materials`; `cargo run -p xtask -- check-deps`, `check-server`, `check-settings`,
`check-plan`; `cargo run -p xtask -- ci`.

**Review.** No cooked byte of an existing texture or virtual texture changes (the moved code is
the same functions; existing keys are unchanged); the runtime's behaviour is unchanged; no new
crate, layer edge or third-party dependency; the virtual-texture key holds every setting the cook
reads.

**Spec.** [Cook graph and cache keys](../../modules/assets/asset-pipeline.md#cook-graph-and-cache-keys);
renderer "Virtual texturing".

**Built.** As the steps above. `euc_asset_format`: new `src/vt.rs` (the layout, `MVTX`
version 2, `decode_page`, `srgb_to_linear` and `SRGB_TO_LINEAR16`, `VtFormatError`; the moved
unit tests). `euc_asset_pipeline`: new `src/vt_cook.rs` (the moved page cook and its unit tests;
`VT_COOK_VERSION`, `VIRTUAL_TEXTURE_SUB_PATH`, `virtual_texture_id`, `virtual_address`,
`vt_page_format`, `VtCookSettings`, and the crate's `cook_virtual`, which cooks the pages and
box-halves the fallback on the cooker's `JobSystem`), the texture step's virtual branch and key
input in `src/cook.rs`, `cook.vt_fallback_px` in `src/settings.rs`, `Content::virtual_texture`,
`Cooker::set_vt_settings`, and `src/vt_cook_tests.rs` (6 tests, `import` only: the colour cook
against `cook_virtual_texture` with its fallback, each usage's page format on a block and an
uncompressed target, seven refusals, the keys and cache hits, 1 against 4 workers with the
verify sample at 100%, the settings). `euc_asset_db`: `types::VIRTUAL_TEXTURE`.
`euc_renderer_vt`: `layout.rs`, `format.rs` and `cook.rs` re-export what moved (every public path
is kept), `layout_contains` replaces `VtLayout::contains` (the layout no longer knows `PageKey`),
`From<VtFormatError> for VtError`; `tests/gpu.rs` calls `layout_contains`; new
`tests/pipeline.rs` (a playtest cook of a project with a virtual colour texture, a virtual normal
map and an ordinary icon, opened through `Content`, every mip-0 page of each streamed through
`VtOpen` and `IoPageSource` from the package into a `VirtualTextureSystem`, each landed page the
cooked page's bytes and decodable; BC7 sRGB and BC5; the icon refused; the fallback loads by the
texture's path). Every existing `euc_renderer_vt` and `euc_materials` test passes unchanged in
behaviour. `check-deps`, `check-server`, `check-settings` and `check-plan` pass.

Provisional on: REND-04 and REND-40 (done). No new crate, no `layers.ron` edge (the moved code
sits in crates `euc_renderer_vt` already depended on), no third-party crate, no shader or
material change: **no material hash moves**, and no cooked byte of an existing asset changes.

Choices made here (the owner delegated design decisions; none marks an Open section Decided):
- **Move the format and the cook down rather than register a processor from the renderer.** The
  renderer spec says the pages are made by processors the renderer registers, but the reflected
  `Processor` registry is not built, and `eucalyptus-cook` links only the pipeline (L1), which
  cannot depend on `euc_renderer_vt` (L3). The built-in steps that other modules own (colliders,
  impostors, clusters) already work this way: their builders sit below the pipeline. The format
  is a cooked runtime format like `CookedTexture`, so it joins them in `euc_asset_format` (L0,
  which already held the BC decoders `decode_page` uses), and the cook joins the encoders it
  calls. The renderer keeps every public path by re-exporting, so no caller changed.
- **Opt in per asset with `virtual: true` in the `.meta`, beside `usage`.** Whether a texture is
  sampled virtually is a material decision, so a size threshold would change what a material can
  bind without anyone choosing it. `virtual_address` picks clamp or wrap, since the border is
  baked into each page.
- **Pages as a sub-asset, a small ordinary texture as the main artifact.** The runtime streams by
  byte range from an asset id, so the pages are their own package entry
  (`AssetId::derive(texture, "virtual")`, stable under either sub-asset policy). The texture's
  own id and path keep loading something: previews, the CPU raster, a 2D view or any material
  that does not sample virtually get a texture of at most `cook.vt_fallback_px`, not the full
  image, which would double the package.
- **The page size is the renderer's `r.vt.page_size`, read from `config/renderer.ron`.** The
  runtime refuses a texture cooked at another size, and the setting's help already says virtual
  textures cook at it, so a second pipeline setting would only be a way to get them out of step.
  It is read with the runtime's clamp and power-of-two rounding.
- **Keyed in the source key, not a nested `CookStep`.** The source record already caches the
  artifacts; a nested step would store every page twice in the cache. The `virtual-texture`
  input holds every setting the cook reads, and the cooker's verify sample (cooked again with
  the other worker count) covers determinism.
- **Fallback by box halving.** The fallback is made from the full image with the VT cook's own
  2 × 2 filters (sRGB in linear light), then cooked by the texture cook, so it matches the pages'
  top mips.

Still open:
- The memory estimate (`cook_memory_estimate`) is still by the source file's bytes; a large PNG
  marked virtual holds its decoded image, every mip and the pages at once (about 2.5 times the
  decoded image). Estimating by the decoded size needs the image's dimensions before it decodes.
- Normal-map mips are plain box filters in the VT cook (as REND-40 built), while the texture cook
  renormalises them; a virtual normal map's far mips are slightly short.
- Virtual images inside scenes (glTF, FBX) and per-folder defaults are not built.
- Not measured: the cook time of a large virtual texture through the cooker (REND-40 measured the
  page encode: BC7 1.4 to 1.9 ms a page on 4 workers, BC6H 36 ms).

Person checks (delegated, Decision Maker, 2026-12-08, architect): met; the format and cook move, `r.vt.page_size` from `config/renderer.ron`, the `.meta` keys, sub-asset path and type, and `cook.vt_fallback_px` 256 (batch51-ruling B1).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch51-ruling.md` B1: MARK; record `reviews/done-sweep/APIPE-43.md`, built in #886 (`8cf27d58`), merged tree = #886's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### APIPE-44 Remote shared-cache hardening

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | APIPE-22 | done |

**Goal.** Filed by the APIPE-22 done ruling (`reviews/done-sweep/batch35-ruling-security.md`, A1 to A5), the retro security read of `euc_ddc_remote`. A1 and A4 are code; A2, A3 and A5 can be documentation.
- **A1, a refused address echoes its credentials.** `url_error` puts the whole address into `DdcError::SharedUrl`, whose Display quotes it, so `https://user:secret@host/`, `s3://KEY:SECRET@bucket` or an `AWS_ENDPOINT_URL` with userinfo prints the secret in the error that refuses it (the endpoint case goes through `format!("endpoint {url:?}: {e}")` in address.rs). Strip userinfo (everything between `://` and `@`) before any error quotes an address.
- **A2, a project file chooses the host that receives the bearer token.** `EUC_DDC_HTTP_TOKEN` goes to whatever host `ddc.shared_url` names, and that is a project setting, so a cook of an untrusted branch can send it to its own host; for S3 the access key id and any `AWS_SESSION_TOKEN` go there too. Bind the credential to a host (for example an optional `EUC_DDC_HTTP_HOST` or `EUC_DDC_S3_ENDPOINT_HOST`: when set, credentials go only to that host and the cook refuses another), or document that a machine with credentials cooks only trusted project files.
- **A3, the trust wording.** lib.rs says "the remote is trusted with nothing". The hash check catches corruption, not tampering: whoever can write the store, or the network for `http://`, can serve a self-consistent entry. Say so; a build that ships cooked output should read over `https://` from a store only trusted writers fill.
- **A4, a slow server can hold a cook past `ddc.shared_timeout_ms`.** The timeout applies per socket read, DNS has none, and each resolved address gets its own connect timeout, while the setting's help says it bounds the whole request. Add a deadline per request (elapsed time checked between reads, each socket timeout set to what remains), or reword the help and add a total cap per entry such as a minimum transfer rate.
- **A5, the writer's probe does not test write permission.** It is a HEAD, so a read-only credential passes and every later PUT fails and is dropped. Say so in the setting's help or the module spec; optionally probe with a `put_if_absent` of a fixed tiny entry.

**Tests.** A1: a refused address with userinfo, and an `AWS_ENDPOINT_URL` with userinfo, give errors that do not contain the secret. A4: a loopback server that sends one byte just inside each read timeout is cut off at the per-request deadline. A2, if built: credentials are refused for a host other than the bound one. This changes credential handling, so a security review signs it off.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md), APIPE-22.

**Built.** By #920 (`fd875b51`, reviewed in `reviews/p4m-pr920-review.md`), before this entry reached main: all five gaps are closed, as the module spec's Implementation status paragraph on APIPE-44 says. Its follow-ups are APIPE-46.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-b.md` APIPE-44; record `reviews/done-sweep/APIPE-44.md`. #920's C1 met (`pr920-3dae5f3f-ci.log`, the merge's tree). Carried to VER-23: #920's C2, the two deadline tests on Windows.

### APIPE-46 Shared-cache lookup cap counts only abandoned lookups, and tighter address redaction

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | APIPE-22 | done |

**Goal.** Two follow-ups from the #920 review of APIPE-44 (the remote shared-cache hardening,
`reviews/p4m-pr920-review.md`). First (S1): a healthy resolver never makes a request fail. The
name-lookup cap in `euc_ddc_remote/src/deadline.rs` (`MAX_LOOKUPS`, 16) counts every lookup in
flight, live ones included. A cold cook on a machine with many cores can start more than 16
connections at once, because each concurrent `send` with no idle connection resolves the host
and the pool does not cap concurrency; the 17th then fails at once with "the resolver is not
answering", a false shared-cache miss. Second (N6): an address pasted with a secret in the wrong
place still prints it.

**Read first.** Module spec: the Implementation status paragraph on APIPE-44. `reviews/
p4m-pr920-review.md` (B3 and S1, and B1's "Left over (nit N6)"). `euc_ddc_remote/src/
{deadline,http,address,remote}.rs`; `euc_ddc/src/cache.rs` (`redact_address`).

**Change.**
- `deadline.rs`: the cap bounds only lookups whose request stopped waiting. A `Place` is marked
  abandoned when `resolve_with`'s `recv_timeout` gives up, and `Place::take` caps on the number
  abandoned and still running; a lookup that answers in time never counts against it. (The
  alternative the review allows, waiting for a place within the time left instead of failing,
  is acceptable if it keeps the same bound on threads.)
- `redact_address` (N6): a query pair whose name is not `style`, `region` or `endpoint` prints
  as `<redacted>` whole, name included; `endpoint` is kept only when it starts with `http://` or
  `https://` (the rest of the rule as now); a `region` keeps its current check. Whether a
  lowercase `region` may still hold a pasted token is noted in Still open, not fixed by guessing.

**Tests.** `deadline` unit: more than `MAX_LOOKUPS` lookups that answer slowly but within their
deadline all succeed; the existing hung-lookup test still bites (16 abandoned, the 17th fails at
once, the places come back). `euc_ddc` unit: `?SECRETNAME=x` and `endpoint=SECRETVALUE` print no
`SECRET`; a well-formed `style`, `region` and `https://` endpoint are kept.

**Done when.** `cargo test -p euc_ddc -p euc_ddc_remote`; `cargo run -p xtask -- ci`; the module
spec's Implementation status and `progress.md` say so.

**Built.** As the Change list says. `euc_ddc_remote/src/deadline.rs`: a `Place` is
shared by the request and its lookup thread and moves from waited-for to left behind (when
`recv_timeout` gives up, `Place::abandon`) to ended (when the thread ends, by return, unwinding
or a failed spawn); `Lookups` counts only places left behind whose thread still runs, and
`Place::take` refuses a new lookup when that count has reached `MAX_LOOKUPS` (16). A lookup that
answers in time never counts, so a healthy resolver never fails a request however many
connections open at once. The count is raised before the state changes and given back only by
the thread that sees "left behind", so it never goes below zero. The bound on threads left behind
is now `MAX_LOOKUPS` plus the requests already waiting when the cap was reached (each of those
can still be abandoned), where before it was `MAX_LOOKUPS` in all; the waiting requests are
bounded by the cook's concurrency, so threads stay bounded. Waiting for a place instead of
failing (the review's alternative) was not taken: it would hold a request at a hung resolver
for its whole deadline. `euc_ddc/src/cache.rs`: `redact_address` prints a query pair whose name
is not `style`, `region` or `endpoint` as `<redacted>` whole, and keeps `endpoint` only when it
starts with `http://` or `https://` (any letter case) and has no `?`; a malformed value of one
of the three settings stays `name=<redacted>`. Tests: `deadline::tests::
more_lookups_than_the_cap_that_answer_in_time_all_succeed` (32 lookups held until all have
started, so all are in flight at once; all succeed and none counts), the existing
`hung_lookups_are_capped_and_a_request_past_the_cap_fails_at_once` unchanged and passing;
`an_address_never_prints_its_password` gains `?SECRETNAME=x`, a secret name before a kept
region, `?X-Amz-Signature=`, `endpoint=SECRETVALUE`, `endpoint=ftp://…`, `endpoint=https:…`
(no `//`), and a well-formed `style`, `region` and `http://` endpoint kept, and checks that no
output holds `SECRET`.

Provisional on: APIPE-22 (done).

**Still open.** Lowercase `region` values: the current rule is kept (delegated, 2026-12-08, `reviews/done-sweep/batch45-ruling-b.md` APIPE-46); narrowing it would refuse valid S3-compatible regions.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-b.md` APIPE-46; record `reviews/done-sweep/APIPE-46.md`.

### APIPE-47 Pre-merge runs the cook tests with meshes and without Opus

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | APIPE-41 | done |

**Goal.** Filed by the #926 review of APIPE-40 (`reviews/p4m-pr926-review-b.md` C3). The
pinned-keys test `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default` is
`#[cfg(mesh)]` and pins the sound's key twice, with Opus and, under `cfg!(not(feature = "opus"))`,
without it. The pre-merge suites build the pipeline with the defaults (`mesh` and `opus`) and
trimmed to `import` and to `import,opus` (APIPE-41), none of which is `mesh` without `opus`, so
the key without Opus is never checked by ci: APIPE-40 re-pinned it from a hand run
(`ci-logs/p4m/apipe40-c3-nonopus-key.log`). APIPE-41 said pre-merge runs "those builds' whole
suites"; this build is outside them.

**Read first.** APIPE-41 (Built paragraph, its CI choices); `engine/ci/pre-merge.ron` (`test no
mesh cook`, `test no mesh cook with opus`); `euc_asset_pipeline`'s `Cargo.toml` features and
`src/cook_tests.rs`; `euc_build/src/ci.rs` (`the_pre_merge_pipeline_reads`).

**Change.**
- `engine/ci/pre-merge.ron`: a step that runs the cook tests with `mesh` and without `opus`, for
  example `(name: "test mesh cook without opus", step: Cargo(["test", "-p", "euc_asset_pipeline",
  "--no-default-features", "--features", "mesh,remote", "--lib", "cook_tests"]))`, or the whole
  `--tests` suite of that build if its cost is acceptable (measure both and say which).
- `euc_build`'s `the_pre_merge_pipeline_reads` lists it.

**Tests.** `cargo test -p euc_build the_pre_merge_pipeline_reads`; the new step passes.

**Review.** `engine/ci` is a protected area: the step is a person check for the qa-lead, who signs
it off before merge.

**Done when.** `cargo test -p euc_asset_pipeline --no-default-features --features mesh,remote
--lib cook_tests`; `cargo test -p euc_build the_pre_merge_pipeline_reads`; `cargo run -p xtask --
ci`, whose run shows the new step; the qa-lead sign-off for `engine/ci/pre-merge.ron`.

**Built.** `engine/ci/pre-merge.ron` has the step `test mesh cook without opus`: `cargo test -p euc_asset_pipeline --no-default-features --features mesh,remote --tests`, after `test no mesh cook with opus`. Measured in the container with the build already done: the whole `--tests` suite of that build takes 39 s (178 library tests and the integration targets), the cook tests alone 36 s, so the step runs the whole suite. `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default` runs in it and passes with the key pinned without Opus. `euc_build`'s `the_pre_merge_pipeline_reads` lists the step and passes. The module spec's Implementation status and `progress.md` say so.

Provisional on: APIPE-41 (done).

Still open: none. (Delegated, Decision Maker, 2026-12-08: the step approved by qa-lead, `reviews/p4m-pr929-review-qa.md`, its M1 met at de9de059; APIPE-41's "test no mesh cook" steps approved by qa-lead, and "test no import" replaced by BUILD-34's superset, batch45-ruling-a A4.)

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A4, #929 (`626f2247`): merged tree a82fd6a0 = the final head de9de059, full ci `ci-logs/p4m/batch5-de9de059-ci.log` with the step; Done-when commands in `ci-logs/sweep2/extra-b45.log` L78–108; record `reviews/done-sweep/APIPE-47.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### APIPE-48 Animation resampling cooks the same bytes on every host

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | MATH-11 | done |

**Goal.** Filed by the MATH-11 done ruling (`reviews/done-sweep/batch42-ruling-a.md` R1, F1),
from MATH-11's Still open. `ir.rs` `slerp` resamples animation clips with the platform's `acos`
and `sin`, and the anim cook step is not keyed `PerHost`, so two hosts can write different bytes
for one cache key into a shared cache. After this WP a resampled clip is the same bytes on every
host, or its key says which host made it.

**Read first.** Asset pipeline spec: cache keys and determinism (`Determinism::PerHost`, the
audio steps' keys); math build spec MATH-11 (`Quat::slerp` on `det`) and MATH-14 (strict mode);
`ir.rs` `slerp` and its comment on `ANIM_PROCESSOR_VERSION`.

**Change.** One of these, chosen at review and recorded:
- (a) Resample with `euc_math`'s `Quat::slerp`, cook the anim step in strict mode, and key it
  with an anim-only processor version, so the bump recooks animation cooks only, not every asset
  (today `ANIM_PROCESSOR_VERSION` is in every asset's key, `cook.rs`:1514).
- (b) Key the anim step `PerHost`, as audio's Opus steps are.

**Tests.** A clip resampled at keys that `acos` and `atan2` round differently cooks to pinned
bytes (a), or to a key that names the host (b). Changing the anim version recooks a clip and not
a texture.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (cache keys), MATH-11.

**Built.** Option (a). `ir::slerp` is `euc_math`'s `Quat::slerp_strict` (new, MATH-11's
`Quat::slerp` on `det::soft::atan2` and `det::soft::sin` whatever the process-wide mode, so a cook
never switches strict mode for the game or editor it runs in; the two share one body, and
`quat_tests::slerp_strict_is_slerp_in_strict_mode` checks them bit for bit). The quantiser's
starting width was `ceil(log2(x))` on the platform's `log2`; it now counts exact powers of two,
so every host starts its search at the same width (the same width wherever `log2` was right).
`ANIM_PROCESSOR_VERSION` is 2. Its slot in every source's `versions` input is frozen at 1, as the
sprite sheet importer's is, and scenes, the only sources with clips, key on their own
`anim-processor` input. So this bump moved the scene key of
`png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default` (re-pinned) and not the
PNG's or the sound's. Tests: `anim::tests::resampled_rotations_cook_to_pinned_bytes` (a clip of
literal keys, at least one 30 fps frame where the old `acos` slerp rounds apart, pins the cooked
`MANI` hash) and `cook_tests::the_anim_version_keys_scenes_only` (another anim version moves a
scene's key and not a texture's or a sound's). `euc_asset_pipeline` now depends on `euc_math`
(L0 under L1, no peer edge).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 11: MARK; option (a) recorded as chosen at review there; built in #959 (`8a11a91f0`), reviewed in this ruling (no PR review file) (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### APIPE-49 Packages carry baked voxel files

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VOX-06 | done |

**Goal.** Filed by the VOX-06 done ruling (`reviews/done-sweep/batch48-ruling-a.md` A9). A cook
records a `.voxbaked` file (`euc.voxel.baked`, `MVXB`) in the asset database, but the pipeline has
no importer or format row for it, so no package carries it and a game reads it from content.
Add the row so a cooked package carries the baked file and `euc_voxel` loads it from the package.

**Done when.** A package cooked from a project with a bake file holds the baked bytes unchanged and
loads them; `cargo run -p xtask -- ci`.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md),
[voxel.md](../../modules/rendering/voxel.md).

**Built.** A format row: `AssetFormat::VoxelBaked` (`.voxbaked`, kind data, not
imported) and an `importer_for` row `(euc.voxel.baked, "voxbaked", VOXEL_BAKED_IMPORTER_VERSION
= 1)`. The type id moved into `euc_asset_db::types::VOXEL_BAKED` (same string), and
`euc_voxel_bake::BAKED_TYPE` is that constant. The cook packs the source's bytes unchanged under
its own type, as it packs a plain file, so no other source's key or bytes change. `Content::read`
gives a `.voxbaked` from the folder or the package, and `euc_voxel::BakedVoxels::load(content,
path)` reads and decodes it, with a new `VoxelError::Content` for a path the content cannot give
(`euc_voxel` now depends on `euc_asset_pipeline` directly, with no features; it already linked it
through `euc_materials`). A record the generator makes from now on names the `voxbaked` importer,
since a generator's record takes the importer of the row that reads its path; records made
before keep `voxel.bake`, and both key and cook the same. A `.voxbaked` checked in by hand,
without a bake file, is packed the same way. Test: `euc_voxel_bake` `tests/cook.rs`
`a_package_carries_the_baked_file` (a playtest cook to a package; the package's bytes equal the
baked file's, and `BakedVoxels::load` from the package equals the load from the folder and the
decode of the file; a missing path is `VoxelError::Content` naming it).

Still open:
- A dedicated server reads the base field with `euc_voxel_data` from bytes it is handed; loading
  those from a server's package is the server's packaging work, not done here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 12: MARK; built in #959 (`8a11a91f0`), reviewed in this ruling (no PR review file) (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

## Module rules for implementers

1. A cook is deterministic: same sources, settings and versions give the same bytes.
2. Importers check sizes before they allocate and never panic on hostile input.
3. Release cooks refuse unapproved generated or third-party assets and missing licences.
4. USD and Alembic are not dependencies until a person decides their licences. zstd goes through
   `euc_compress`.
5. No third-party files are committed as test fixtures; tests generate their own.

### APIPE-50a An ETC2 web package: formats, codec and the target

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | APIPE-38 | done |

**Goal.** Filed by APIPE-38's review (`reviews/p4w-pr967-review.md` C4). `web-client` cooks BC
only, and an adapter without `texture-compression-bc` decodes every texture on the CPU at load: 4
times the memory for BC7 and BC5, 8 times for BC6H, and decode time on the page's one thread.
The encoder ruling (`reviews/apipe50-encoder-ruling.md`, option (a), conditions C1 to C12) chose
an in-house ETC2/EAC encoder and a separate `web-client-etc2` package for adapters without BC,
with HDR as RGB9E5, shaped so a later `web-client-astc` adds no format break; ASTC waits for a
measured reason. The ruling split the work: this WP is the format, the codec, RGB9E5, the target
and the goldens (C1, C2, C3, C5, C6, C11 and C12's docs); APIPE-50b is the rest. Whether Basis or
KTX2 transcoding is allowed beyond mods stays an Open question for a person.

**Tests.** Each ETC2 mode's bit layout round-trips through the decoder; the encoders' bytes are
pinned and the same on any thread count; `web-client-etc2` cooks its formats in range chunks and
every other target keeps its key; RGB9E5 is measured against BC6H's bound.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (cook targets);
[web-play.md](../../web-play.md) ("Content").

**Built.** Provisional on: APIPE-38 (`done`); its open person checks carry
forward. In `euc_asset_format`: `etc` decodes ETC2 RGB8 in all five modes (individual,
differential, T, H, planar), EAC (8-bit alpha) and EAC R11, and packs and reads RGB9E5 by the
shared-exponent rules with exact steps only (`rgb9e5_encode`, `rgb9e5_decode`, `RGB9E5_MAX`
65408). `TextureFormat` appends `Etc2Rgb8`, `Etc2Rgb8Srgb`, `Etc2Rgba8`, `Etc2Rgba8Srgb`,
`EacRg11` and `Rgb9e5` (wire bytes 7 to 12; the rule "append only" is written on the enum, an
older reader refuses them as "unknown format", no `MTEX_VERSION` bump), and gains `family()`
(`Uncompressed`, `Bc`, `Etc2`), `is_srgb()`, `block_extent()` and `block_bytes()`; `level_bytes`
and `decode_blocks` follow each format's own geometry with no wildcard arm, and
`level_rgba8`/`level_rgba16f` read every format, so the renderer's CPU path takes them, and
`Content::texture` reads RGB9E5 as float (as BC6H) and sets `srgb` from `is_srgb()`
(`texture_ir_reads_every_format`). In `euc_asset_pipeline`: `etc2` encodes ETC2 RGB8 by searching all five modes
with integer error sums and integer rounding in a fixed order (each mode's result is scored by
the format crate's decoder, so what is chosen is what is read), EAC alpha and EAC R11
(`etc2_rgb_encode_block`, `eac_encode_block`, `eac11_encode_block`). The ETC2 and EAC encoders
are integer only. Colour textures share the cook's sRGB stage with BC7 (`srgb_decode` and
`srgb_encode` call the platform's `powf`, a libm transcendental), so their bytes are as portable
as BC7 sRGB's and no more; APIPE-51 makes that stage exact. Linear, normal and HDR levels use only
correctly rounded steps. The encoders' bytes are pinned; since `TEXTURE_PROCESSOR_VERSION` does
not move for them (C5), a change to ETC2, EAC or RGB9E5 bytes adds a source key input under
`Compression::Etc2` only, as `bc7-quality` is added only under `Block`, so it moves this target's
keys alone. RGB9E5's mantissas round half up exactly (`x - floor(x)`, which is exact), per the
PR #1015 review. `Compression::Etc2` (a new value, so every older target's fingerprint is unchanged)
cooks colour to ETC2 RGB8 sRGB, or ETC2 RGBA8 sRGB with EAC alpha when any stored alpha is not
255; linear to the same unorm; normal maps to EAC RG11 from 11-bit values of the float level; HDR
that BC6H holds to RGB9E5; `data` and `pixel` images and HDR that BC6H cannot hold are unchanged.
`CookTarget::web_client_etc2()` (`web-client-etc2`, platform `web`, range chunks) is the fifth
preset. `TEXTURE_PROCESSOR_VERSION` did not move. A `web-client-etc2` HDR texture's record gives
`hdr_bytes` and `hdr_zstd_bytes` (the levels raw and after zstd at the default `io.zstd_level`).
Impostor atlases and virtual-texture pages in this target stay uncompressed until APIPE-50b. The
renderer's `gpu_format` returns `None` for the new formats and `upload_cooked_texture` checks each
family against its own caps flag, so ETC2, EAC and RGB9E5 always take the CPU path for now (to
RGBA8, sRGB where the format is, and RGBA16F for RGB9E5): a package still loads on any adapter.

Checked in the WebGPU specification (W3C, fetched 2026-12-11): `rgb9e5ufloat` is a core format
(no feature) with sample types `"float"` and `"unfilterable-float"`, so it is filterable; the
`texture-compression-astc` formats are `astc-*-unorm` and `astc-*-unorm-srgb` only, with no HDR
ASTC.

Measured here. On APIPE-14's generated 64 x 48 images, ETC2 RGB PSNR is 43.8 dB (smooth) and
47.5 dB (independent channels), EAC alpha 48.7 and 53.5 dB, against BC7's bounds of 42 and 41 dB
in `bc7_meets_its_error_bound`; EAC RG11 on a normal map's two channels 47.1 dB. RGB9E5 on
`bc6h_round_trip_error_bound`'s gradients: mean 0.0015 and worst 0.0089 stops, against BC6H's
0.0134 and 0.0695. C5's question: no artifact of `web-client-etc2` reaches `web-client`'s cache
entries (0 hits after a `web-client` cook of the same project), since every artifact's key holds
the target's fingerprint, which names the target. Tests: `etc` unit tests;
`each_mode_round_trips_through_the_decoder`, `every_mode_is_marked_as_itself`,
`etc2_encode_is_deterministic` and `eac_encode_is_deterministic` (hashes pinned, eight threads);
`etc2_cooks_each_usage_to_its_format_within_its_bound`, `etc2_cooks_hdr_to_rgb9e5`,
`rgb9e5_round_trip_error_bound`, `etc2_format_goldens` (`tests/golden/etc2_rgba8_srgb.mtex`,
`eac_rg11.mtex`, `rgb9e5_gradients.mtex`); `format_wire_bytes_are_append_only` and
`level_sizes_follow_each_formats_blocks`; `rgb9e5_rounds_a_value_just_under_half_a_step_down`;
the renderer's `etc2_formats_take_the_cpu_path` (ETC2 sRGB, EAC RG11 and RGB9E5 uploaded through
the CPU path and sampled as decoded); and
`the_web_client_etc2_cooks_etc2_and_keeps_every_other_targets_key`, which pins the fingerprints
and keys of `editor`, `pc-client`, `pc-server` and `web-client`.

Person checks: the three new golden files and the pinned encoder hashes (ruling C2), approved
in `reviews/p4w-pr1015-review.md` (delegated).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 7: MARK; built in #1015 (`8ee240152`), reviewed in `reviews/p4w-pr1015-review.md` (its conditions met); the goldens and pinned hashes approved there (qa-lead, delegated) and unchanged since; its renderer test is now `etc2_formats_take_the_cpu_path_on_a_device_without_etc2`; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### APIPE-51 An exact sRGB stage for colour textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Filed by the PR #1015 review (condition 4). The texture cook's sRGB stage
(`srgb_decode` and `srgb_encode` in `euc_asset_pipeline/src/raster.rs`) calls the platform's
`powf`, a libm transcendental that PIPE-D3's strict cook determinism and the APIPE-50 ruling (C2)
exclude, so every colour texture's bytes (BC7 sRGB, ETC2 sRGB, RGBA8 sRGB) depend on the host's
libm. Replace it with an exact stage: a 256-entry decode table and an encode by threshold search
over the same table, so the result is the same on every host. It moves colour textures' bytes and
keys on every target, so it lands with a `TEXTURE_PROCESSOR_VERSION` bump.

**Done when.** No `powf` remains in the texture cook; a test pins the table and checks the encode
inverts the decode on every 8-bit value; the BC7 and ETC2 goldens are re-blessed with a person's
check; `cargo run -p xtask -- ci`.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (determinism rules,
PIPE-D3).

**Built.** `raster.rs`'s `srgb_decode` reads `SRGB_DECODE_BITS`, the linear value of each
of the 256 codes, and `srgb_encode` counts the `SRGB_ENCODE_THRESHOLD_BITS` at or below its input
(the 255 linear values at the half-codes, `s = (k + 0.5) / 255`), so a value at a boundary takes
the code above as rounding half away from zero did, below 0 and NaN give 0, and above 1 gives 255.
Both tables are the transfer function evaluated to 60 decimal digits and checked in as bit
patterns: a decode value correctly rounded to f32, a threshold the least f32 at or above its
boundary, so an f32 takes the code its exact value is in (the review of #1026, C2). No `powf` remains in the texture cook. `TEXTURE_PROCESSOR_VERSION`
is 7, so every texture re-cooks once; the two pinned key tests are re-pinned.

`srgb_tables_hold` checks each entry equals the f32 its f64 evaluation gives (exactly, C3), both
tables sorted, each threshold between the decodes of its two codes, the encode inverting the
decode on every code, the encode rising with its input, the edge values, and a hash
of the tables. Against the `powf` stage on this host (release, x86-64): the decode differs in the
last bit on 214 of the 256 codes, and the encode on 218 of the 1,065,353,217 f32 values in 0..=1;
every code still round-trips. So a colour texture's mips can move by one code where an average
sits on a boundary. The BC7 and ETC2 goldens (`etc2_format_goldens`, the BC7 determinism hashes)
did not change, so there was nothing to re-bless.

Tests: `srgb_tables_hold`; the re-pinned `a_png_key_is_pinned_and_sheets_key_on_their_own_input`
and `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 10: MARK; built in #1026 (`574996f12`), reviewed in `reviews/p4w-pr1026-review.md` (its conditions met); no golden moved, so nothing needed re-blessing (re-confirmed after its condition 2); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). It has no dependency.

### APIPE-52 The 4K texture cook within its budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | APIPE-51, APIPE-50b | review |

**Goal.** Filed by the PR #1022 review (condition 3). The texture cook's 4K budget (1.5 s target,
4 s hard limit on 16 cores) is likely missed by `bench_etc2_4k`: only block encoding runs on the
job pool, and mip filtering, the sRGB stage and level assembly run on one thread (a 4K
`Uncompressed` cook takes 1.70 s on 4 workers), so runs pinned to 1, 2 and 4 CPUs project about
2.9 s on 16 cores. The same serial floor sits under `bench_bc7_4k`'s "about 1.03 s scaled"
(APIPE-39), which assumed linear scaling. Scope: (a) level preparation (mip filtering, the sRGB
stage, level assembly) on the job pool, the same bytes on any worker count; (b) the ETC2 search's
cost (`etc2_rgb_encode_block` decodes and scores every candidate, eight distances for each T/H
seed, plus a refit), keeping its quality as a floor; (c) a 16-core or `taskset` scaling record for
both `bench_bc7_4k` and `bench_etc2_4k`. Milestone, size and dependencies:
`reviews/apipe52-sizing-ruling.md` (it may split into (a) with BC7's half of (c), and (b) with
ETC2's half, each M).

**Done when.** Both benches' scaling records project within the 1.5 s target on 16 cores (or the
reference run shows it), every texture's bytes are unchanged on any worker count, and
`cargo run -p xtask -- ci`.

**Built (review).** Provisional on: APIPE-51, APIPE-50b (both merged and at `review`).

(a) Level preparation runs on the cook's pool: `texture.rs`'s `par_map`
makes each texel of the linearised source, of each mip (`downsample`) and of each stored level
(RGBA8, RGBA16F, RGB9E5, the 8-bit and 11-bit inputs of the block encoders) into its own slot,
16 Ki texels a job, into a buffer allocated zeroed (`vec![T::default(); count]`, so the calling
thread does not write every slot first; the review of #1030, C3), and `par_all` checks the BC6H and ETC2 alpha conditions the same way;
`encode_blocks` is `par_map` over blocks. Every value depends on its index alone, so the bytes do
not depend on the worker count. (b) The ETC2 RGB search keeps its candidates and its bytes and
spends less on each: a mode's search scores its block with the decoder's arithmetic, so the
block is no longer decoded to be scored; each mode is told the error of the best block so far
and stops as soon as it cannot beat it (a base candidate, a table, a planar corner trial and a
T or H distance each stop at the texel that reaches the bound); and where no paint clamps, a
paint `c + m` is scored in closed form from each texel's squared distance and summed difference
to `c`, with the sign of that sum choosing between `m` and `-m`. The first least error still wins
everywhere, so `etc2_encode_is_deterministic`'s golden and every cooked texture are unchanged:
the 4096, 2048 and 1024 `bench_etc2` images hash the same before and after, and no version moves.
One core cooks the 2048 x 2048 ETC2 texture in 3.1 to 3.4 s, against 5.0 to 5.5 s before.

(c) `measure_cook_scaling_4k` (`tests/bench_etc2.rs`) cooks the 4K texture over pools of 1, 2 and
4 workers, fits `serial + parallel / workers` and projects 16. In the cloud container (4 vCPUs;
"before" was taken with a CPU probe finding about 2 cores' worth free, "after" with all 4 free and
the zeroed allocation of C3):

| Cook | 1 / 2 / 4 workers before | Projected on 16 before | 1 / 2 / 4 workers after | Projected on 16 after |
|---|---|---|---|---|
| Uncompressed | 0.97 / 0.85 / 0.94 s | 0.89 s | 0.54 / 0.33 / 0.24 s | 0.16 s |
| BC7 `balanced` | 5.12 / 5.15 / 3.25 s | 3.39 s | 4.24 / 2.91 / 2.39 s | 1.88 s |
| ETC2 | 10.99 / 7.03 / 5.91 s | 4.37 s | 6.43 / 4.59 / 3.49 s | 2.82 s |

Both are within the 4 s hard limit and still project over the 1.5 s target here. Level preparation
alone (the uncompressed cook) leaves 0.14 s serial, yet the fit gives BC7 1.72 s and ETC2 2.57 s:
on 4 shared vCPUs, 4 block-encoding workers run well below 4 times one (memory bandwidth, turbo and
the host's other tenants all count as serial in this fit), so the projection is pessimistic but not
proof. Whether the target holds
on 16 real cores is the reference run's (below). This projection supersedes APIPE-39's "about
1.03 s scaled" for `bench_bc7_4k`, which assumed linear scaling.

Tests: `blocks_encode_alike_on_any_worker_count` now covers uncompressed, RGBA16F, ETC2 RGBA8,
EAC RG11 and RGB9E5 cooks too, prepared over jobs; `a_bounded_mode_is_its_full_search_or_nothing`
(each mode given a bound returns its full search's block or nothing);
`offset_paints_fit_as_the_decoders_paints` (the closed form equals `t_paint` and `h_paint`'s fit,
clamped paints included); `each_mode_round_trips_through_the_decoder` and a debug assertion in
`etc2_rgb_encode_block` (a mode's error is its decoded block's).

Still open:
- Person check: on a 16-core reference machine, run `cargo test --release -p euc_asset_pipeline
  --test bench_bc7 bench_bc7_4k -- --ignored --nocapture`, the same for `--test bench_etc2
  bench_etc2_4k`, and `measure_cook_scaling_4k`, against the two 4K rows of the module spec's
  budgets (BC7 and ETC2 compression, 4K texture with mips: 1.5 s target, 4 s hard limit). This
  also closes APIPE-50b's `bench_etc2_4k` check, carried forward here. If either misses 1.5 s,
  APIPE-52 is not reopened: a new WP narrows the ETC2 or BC7 search's breadth (three base
  candidates a half, eight distances a T or H seed, the refit) with a version bump, re-blessed
  goldens and a quality floor, and the 1.5 s target moves to it (`reviews/p4w-pr1030-review.md`).

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (performance budgets).

### APIPE-53 Sprite sheets in the asset tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | APIPE-18 | todo |

**Goal.** An agent can find, read and look at a sprite sheet, from either an Aseprite
`.sheet.json` or an `.msheet`, through the `asset_*` tools. Today `asset_list` has no sheet kind,
`asset_inspect` does not read either format, and `asset_preview` draws meshes and PNGs only.

**Read first.** `euc_asset_pipeline/src/agent_surface/mod.rs` (`asset_list`, `asset_inspect` and
`asset_preview`, with their schemas and tests); `import_sprite_sheet` and
`import_sheet_manifest`; `reviews/apipe18-manifest-ruling.md` F9; `docs/agents.md` (the `asset`
row).

**Change.** `agent_surface/mod.rs`; the checked-in catalogue
(`euc_engine_mcp_client/catalogue.json`), regenerated as the surface's tests require;
`docs/agents.md`; the module spec's APIPE-13 paragraph; `progress.md`.

**Steps.**
1. `asset_list` gets the kind `sheet` for `.sheet.json` and `.msheet`, and its summary names
   sheets. A tool whose input schema changes bumps its `version`.
2. `asset_inspect` on a sheet imports it as the cook does and returns:
   - `producer` (`aseprite` or `msheet`) and `texture_size`;
   - `directions` and `facing`;
   - `layout` (`grid` or `table`) and the frame count;
   - each clip's name, frame count, mode, repeat, one period's length in ms and events;
   - the importer's warnings.

   An import error comes back as the tool's error, naming the file.
3. `asset_preview` on a sheet returns a contact sheet PNG:
   - one row per clip and direction, in clip order and then direction order, with one period's
     frames in play order;
   - each frame drawn with its anchor at one point of a cell as large as the largest frame's
     extent about its anchor, with 1 px transparent gutters;
   - scaled up by the largest whole factor that keeps it within the image preview's size cap,
     nearest neighbour;
   - the same bytes every time.

**Tests.** `asset_list_finds_both_sheet_formats`; `asset_inspect_reports_sheet_facts` (an
`.msheet` and its `.sheet.json` twin give the same facts but `producer`);
`asset_inspect_reports_a_broken_sheet`; `asset_preview_contact_sheet_is_stable` (pinned size,
anchor alignment, two calls give the same bytes). All fixtures generated.

**Settings.** None.

**Done when.** `cargo test -p euc_asset_pipeline --features tools`; `cargo test -p euc_engine_mcp`;
`cargo run -p xtask -- ci`.

**Review.** The tools read sheets through the importers, with no second parser. The preview is
deterministic and bounded by the existing cap.

### APIPE-54 Named boxes and points on sheet frames

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | APIPE-18 | done |

**Scope.** Sheets carry named per-frame rects and points (hit and hurt boxes, attach points,
muzzle points), which a game reads by name and gives meaning to. `.msheet` gains them in a new
`format` (2). The Aseprite importer maps `meta.slices[]` other than `anchor` (with their per-frame
`keys`), which it drops today. `SpriteSheetIr` and `MSPR` (v3, with v2 and v1 still decoding)
carry them, bounded as every list is. `ClipIr` playback gains a lookup of a frame's boxes. The
engine names no box.

**Spec.** The asset-pipeline module spec's sprite sheet paragraphs; `reviews/apipe54-ruling.md`
(which stands in for `reviews/apipe18-manifest-ruling.md` F4 and F8, not in the repository);
APIPE-17's Aseprite mapping table.

**Ruling.** `reviews/apipe54-ruling.md` (Decision Maker for Ollie, 2026-12-18) accepted the
implementer's design with changes: marks strictly ascending by frame and name, every rect edge
within `MAX_SHEET_ANCHOR`, slice keys checked for frame order, the total counted over played
frames before any mark is made, and three more tests.

**Built.**
- `euc_asset_format`: `SheetMark { frame, name, shape }`, `MarkShape::Rect { at, size }` and
  `MarkShape::Point`, in pixels from the frame's anchor, x right and y down. `frame` is a table
  index, or a grid cell `(clip * directions + direction) * columns + column`.
  `SpriteSheetIr::marks`, checked by `check_sheet_marks` (at most `MAX_SHEET_MARKS`, 131,072;
  strictly ascending by frame and name; frames the sheet has; names 1 to `MAX_SHEET_MARK_NAME`,
  64, bytes; rects non-empty; every edge within `MAX_SHEET_ANCHOR`). Lookups: `frame_index`,
  `marks_of`, `mark` and `marks_at` (through `ClipIr::frame_at`). `MSPR` v3 writes the marks
  after the clips; `decode` bounds the count before it allocates and reads v2 and v1 with none.
- Aseprite: every slice but `anchor` is a mark on each played frame its keys cover; a key holds
  until the next, `w` or `h` 0 hides the slice, a key with a pivot is a point. Refused, naming the
  slice: keys out of frame order or past the frames, a name not 1 to 64 bytes, an edge past the
  bound, two slices of one name on a frame, more than 131,072 marks (counted before any is made,
  and before the image is read). Duplicate frames merge only when their marks match.
  `SPRITE_SHEET_IMPORTER_VERSION` 3: every Aseprite sheet's key moved
  (`msheet_keys_on_its_own_input` pins the new one); PNG and other keys did not.
- `.msheet` format 2: `marks: [(frame, name, rect: (x, y, w, h) | point: (x, y))]` in any order,
  sorted and checked as read; refused in a format 1 file and with both or neither shape. `to_ron`
  and `from_ir` write format 1 without marks, so existing files are unchanged.
  `MSHEET_IMPORTER_VERSION` 2. The renderer ignores marks.

**Tests.** `euc_asset_format`: `sheet_records_round_trip_and_hostile_bytes_error` (with marks),
`a_version_2_record_decodes_with_no_marks`, `marks_are_found_through_a_playing_clip`,
`a_grid_sheets_marks_are_on_its_cells`, `marks_out_of_order_twice_or_out_of_range_are_refused`,
`hostile_marks_are_refused_before_allocating`, and a marked record among the fuzz seeds.
Aseprite: `slices_become_marks_on_the_frames_their_keys_cover`,
`merged_frames_with_different_marks_stay_apart`, `bad_slices_are_refused_naming_the_slice`,
`too_many_marks_are_refused_before_any_is_made`. `.msheet`:
`format_2_marks_are_read_sorted_and_checked`, `a_manifest_without_marks_is_written_as_format_1`,
`marks_import_to_the_ir_and_back`, `a_grid_marks_its_cells_checked_against_the_image`. The cook:
`msheet_and_aseprite_cook_the_same_record` now with slices.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1105. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### APIPE-50b The ETC2 web package on the GPU, the page's choice and measurements

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | APIPE-50a | done |

**Goal.** The rest of `reviews/apipe50-encoder-ruling.md`: C4 (`euc_rhi` caps
`texture_compression_etc2` and `texture_compression_astc`, the ETC2/EAC and `Rgb9e5Ufloat`
formats, the features requested, a device option that withholds ETC2; `upload_cooked_texture`,
`atlas_page_format` and `vt_page_format` uploading ETC2 as it is; ETC2 impostor atlases and VT
pages), C7 (a renderer test of the CPU path on a device without ETC2), C8 (the web build's
ordered variant list and the page's pure choice function, with its log), C9 (PSNR against BC7
`balanced`, `bench_etc2_4k`, a proposed budget row as a `Person check:`,
`etc2_every_mode_matches_the_gpu` and `eac_matches_the_gpu`) and C10 (the CPU-decode comparison;
the phone measurement is a `Person check:` carried to VER-23). The rendering changes need the RHI
owner's sign-off.

**Tests.** As the ruling's conditions name them.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (cook targets);
[rhi.md](../../modules/rendering/rhi.md); [web-play.md](../../web-play.md) ("Content").

**Built.** Provisional on: APIPE-38 and APIPE-50a (both `done`); their open person
checks carry forward. Split by this WP: ETC2 impostor atlases and virtual-texture pages are
APIPE-50c (the cook keeps them uncompressed in `web-client-etc2`, as before), so this change
stays the GPU path, the page's choice and the measurements.

C4. `euc_rhi`: `DeviceCaps` gains `texture_compression_etc2` and `texture_compression_astc`
(from the adapter's features, both in the caps JSON) and `supports(format)`, which checks a block
format against its own family's flag (`Format::compression()`: `Bc` or `Etc2`). `Format` gains
`Etc2Rgb8Unorm`, `Etc2Rgb8UnormSrgb`, `Etc2Rgba8Unorm`, `Etc2Rgba8UnormSrgb`, `EacRg11Unorm` and
`Rgb9e5Ufloat` with their block sizes, channels and classes. The device asks for
`TEXTURE_COMPRESSION_ETC2` and `_ASTC` where the adapter has them; `DeviceDesc::etc2_textures`
(default true) withholds ETC2 so a test can stand for a browser adapter without it, and
`create_texture` refuses a block format whose family the device lacks, naming the family.
`euc_rhi_vulkan` maps the formats to `VK_FORMAT_ETC2_*`, `EAC_R11G11` and `E5B9G9R9` and reports
both flags false until it requests the features. `euc_renderer`'s `upload_cooked_texture` uploads
ETC2 and EAC levels as they are when the device has ETC2 and the level is whole blocks, and
otherwise takes the CPU path of APIPE-50a; RGB9E5 uploads as `Rgb9e5Ufloat` on every device (core
in WebGPU), not as RGBA16F; EAC RG11 samples as BC5 does (red, green, 0, 1).
`euc_renderer_vt`'s `atlas_page_format` checks a page format with `caps.supports`, so a later
ETC2 page format needs no new branch. RHI owner sign-off: asked of the Decision Maker (the
architect, by delegation) on this PR.

C7. `etc2_formats_take_the_cpu_path_on_a_device_without_etc2` (a device made with
`etc2_textures: false` refuses an `Etc2Rgb8Unorm` texture, and ETC2 sRGB, EAC RG11 and RGB9E5
textures still upload and sample as decoded) and
`etc2_formats_upload_as_they_are_where_the_device_has_etc2` (the formats the device holds, and
RGB9E5 as `Rgb9e5Ufloat`).

C8. `xtask web --content-etc2 <mpak>` copies a `web-client-etc2` package beside the page as
`content-etc2.mpak` (it needs `--content`). `euc_package`'s web release hashes and ships it and,
when the folder has both, writes `<meta name="euc-content-variants">`: an ordered list, `{bc}
texture-compression-bc; {etc2} texture-compression-etc2; {bc}` (`content_variants`), each entry a
URL and the WebGPU features it needs; a folder with the ETC2 package and no BC one is refused,
since BC is the fallback every adapter loads. In `euc_client`, `parse_content_variants` and
`pick_content_variant` are pure: the first entry whose features the adapter has, skipping an
entry that names a feature the client does not know (so a later ASTC entry ahead of ETC2 is safe
for an older client), else none. The page reads the meta, asks `navigator.gpu.requestAdapter()`
for its features, and logs `euc: content package {url} (texture-compression-bc=.. texture-compression-etc2=..
texture-compression-astc=..)` before it fetches (a warning when no entry fits); with one package there is no meta and nothing changes. A page on WebGL2 has no adapter
features and takes the last entry. Only the release (`pack_web`) writes the list, so an
unpackaged `xtask web --content-etc2` build copies the ETC2 package but the page does not pick it. This is PKG-24's package code, extended.

C9. Quality, on APIPE-14's six generated images (`etc2_quality_beside_bc7_balanced`, floors
pinned just under the measure), ETC2 RGB against BC7 `balanced` RGB PSNR: gradient 45.01 / 47.36
dB, independent channels 19.95 / 26.17, shapes 23.88 / 51.64, cutout 42.70 / 42.11, mask 28.02 /
30.92, normals 41.40 / 38.34. EAC alpha is exact on every image but mask (32.87 dB, BC7 29.08).
ETC2 RGB8 is half BC7's bytes, and its weak case is a block of more than two hard-edged colours
(shapes): a game whose web art is flat-colour shapes should cook `web-client` and accept the CPU
decode, or wait for ASTC. Normal maps, EAC RG11 against BC5 by the angle to the source normal:
mean 0.444 and worst 1.255 degrees, against BC5's 1.150 and 8.216. Speed: `bench_etc2_4k`
(ignored, under `bench::exclusive()`, `bench_bc7_4k`'s 4096 x 4096 texture with every mip)
measured a median of 6.12 s on this container's 4 workers, where `bench_bc7_4k` (`balanced`)
measured 3.66 s; this container's runs vary (the PR #1022 review measured 7.66 s and 4.14 s).
Dividing by four to "about 1.5 s on 16 cores" is a lower bound from linear scaling, not an
estimate: only block encoding runs on the job pool (`encode_blocks`), while mip filtering, the
sRGB stage and level assembly run on one thread, and a 4K `Uncompressed` cook alone takes 1.70 s
on 4 workers. The review's runs pinned to 1, 2 and 4 CPUs (23.65, 12.60 and 7.66 s, medians of
3) fit about 1.55 s serial plus 22 s that spreads, about 2.9 s on 16 cores: over the 1.5 s target,
under the 4 s hard limit. The ETC2 encode costs about twice BC7 `balanced`'s CPU time, against
the ruling's expectation (section 3) that it would be cheaper. APIPE-52 is filed for the miss. GPU match:
`etc2_every_mode_matches_the_gpu` (1,024 random ETC2 RGB8 blocks, in which all five modes
occur, texel for texel) and `eac_matches_the_gpu` (ETC2 RGBA8's EAC alpha exactly, EAC RG11
within one 8-bit step) upload the blocks and compare the GPU's sample with
`euc_asset_format::etc`; lavapipe has no ETC2, so here they log "skipped: this device has no
texture-compression-etc2" and pass.

C10. Memory, computed for a reference set of one 2048 x 2048 texture with mips of each kind
(5,592,405 texels each): on an adapter without BC, `web-client` holds opaque colour, alpha colour
and a normal map as RGBA8 (4 bytes a texel each) and HDR as RGBA16F (8), 20 bytes a texel for the
set, 111.8 MB; `web-client-etc2` holds them as ETC2 RGB8 (0.5), ETC2 RGBA8 (1), EAC RG11 (1) and
RGB9E5 (4), 6.5 bytes, 36.4 MB, under a third. Measured (`measure_bc7_cpu_decode_2k`, ignored):
that texture is 5,592,432 bytes as BC7, 2,796,216 as ETC2 RGB8 and 22,369,620 decoded to RGBA8;
its single-threaded native CPU decode took a median of 0.050 s here. Not measured: the same decode
in wasm32 (no wasm runner for an ignored bench in this container); it is part of the phone check.

The module spec's budgets table gains "ETC2 compression, 4K texture with mips (CPU, 16 cores) |
≤ 1.5 s | 4 s | `bench_etc2_4k`" (BC7 `balanced`'s limits), and `verify/baselines/reference/
euc_asset_pipeline.json` its entry with no samples, as `bench_bc7_4k`'s, both approved in
`reviews/p4w-pr1022-review.md` (ruling 2, qa-lead by delegation).

Person check (carried to VER-20 with APIPE-52's run; sweep-all-a2-ruling row 8): APIPE-50b: `bench_etc2_4k` on a 16-core reference machine against the ETC2 4K cook
row (1.5 s target, 4 s hard limit); 6.12 to 7.66 s median on 4 cores here, about 2.9 s projected
on 16 from 1, 2 and 4 CPU runs.

Person check (carried to VER-23; sweep-all-a2-ruling row 8): run `etc2_every_mode_matches_the_gpu`, `eac_matches_the_gpu` and
`etc2_formats_upload_as_they_are_where_the_device_has_etc2` on a device with
`texture-compression-etc2` (a phone browser's adapter, an Apple GPU or a Vulkan driver with ETC2)
and confirm they compare rather than skip. On lavapipe the last takes only its CPU branch, so the
native upload of `Format::Etc2*` and `EacRg11Unorm`, and EAC RG11 sampling as two channels, have
not run here.

Person check (carried to VER-23) (sweep-all-a2-ruling row 8): on a phone browser, load a 3D game's release with both
packages, confirm the log names the ETC2 package, and measure the load time and memory against
the same page with only the BC package. Until APIPE-50c, impostor atlases and virtual-texture
pages in `web-client-etc2` stay RGBA8 (HDR pages RGBA16F), so the measured memory is not the
variant's final figure; record whether the test game uses either. From APIPE-50c they are ETC2
and EAC (HDR pages RGB9E5 where BC6H would hold them), so a measurement made after it merges is
the variant's final figure.

Tests: `etc2_quality_beside_bc7_balanced`; `bench_etc2_4k` and `measure_bc7_cpu_decode_2k`
(ignored); the renderer's tests above; `the_page_picks_the_first_package_the_adapter_can_load`;
`an_etc2_package_is_listed_after_bc_with_bc_as_the_fallback` and the page test's check that one
package writes no list; `xtask`'s argument test for `--content-etc2`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 8: MARK WITH CARRY (VER-20: `bench_etc2_4k` on 16 cores, with APIPE-52's run; VER-23: the GPU match on a device with ETC2, and the phone check); built in #1022 (`a25935dd8`) and #1024 (`660a70061`), reviewed in `reviews/p4w-pr1022-review.md` (its conditions met); the RHI changes signed off and the ETC2 4K row and baseline approved there; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### APIPE-50c ETC2 impostor atlases and virtual-texture pages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | APIPE-50b | done |

**Goal.** Split from APIPE-50b (ruling C4). In `web-client-etc2` the impostor cook and the
virtual-texture cook keep their atlases and pages uncompressed, so a 3D web game's impostors and
virtual textures cost RGBA8 on the adapters that package is for. Cook them as the texture cook
does (colour to ETC2 RGB8 or RGBA8 sRGB, normals to EAC RG11, HDR pages to RGB9E5): append
`VtPageFormat` values (append only, as `TextureFormat`), map them in `atlas_format`, transcode
them on upload on a device without ETC2 as REND-40 does for BC, and compress impostor atlases
under `Compression::Etc2` in `impostor_cook`.

**Done when.** A `web-client-etc2` cook writes ETC2 atlases and pages, every other target keeps
its keys, a renderer test draws them on a device with ETC2 withheld (transcoded) and, where the
device has it, as they are; `cargo run -p xtask -- ci`.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md);
[renderer.md](../../modules/rendering/renderer.md) (virtual texturing).

**Built.** Size M by `reviews/apipe52-sizing-ruling.md` (ruling 2). Provisional on:
APIPE-50b (`done`).

Impostors. `euc_geometry_format`'s `PlaneFormat` appends `Etc2Rgba8` (3) and `EacRg11` (4), 16
bytes a 4x4 block as BC7 and BC5 (append only; an older reader refuses them as an unknown plane
format, so `IMPOSTOR_VERSION` stays 1); albedo and surface take `Etc2Rgba8`, normals `EacRg11`.
`impostor_cook` compresses under `Compression::Etc2` as under `Block`: ETC2 RGBA8 with EAC alpha
for albedo and surface, EAC RG11 (eleven bits from the plane's eight) for normals. The recipe's
compression byte for `Etc2` moved from 2 to 3, so only that target's impostor keys moved.
`euc_geometry`'s upload maps the new planes to `Etc2Rgba8Unorm[Srgb]` and `EacRg11Unorm`, and a
plane whose family the device lacks is decoded to RGBA8 on the CPU (`decode_plane_level`, with
`euc_asset_format`'s decoders) instead of failing; this also replaces the old refusal of a BC
impostor on a device without BC. The shader reads the normal plane's x and y only, so EAC RG11
needs no shader change. The decode runs in `ImpostorFeature::prepare` (through `upload`), on the
render thread, for every newly registered impostor, as the texture upload's CPU path does: a
degrade path for a package picked wrongly for the adapter. Its transient memory is one plane's
RGBA8 mip chain at a time, about 4/3 x 4 x atlas_px^2 bytes (about 21 MiB at the default 2048
atlas; `MAX_ATLAS_PX` bounds it), and its GPU memory is what an `Uncompressed` cook of the same
impostor holds, four times the block planes. Measured (`measure_impostor_cpu_decode`, ignored,
release, one thread): a 2048 impostor's three planes with every level decode in 0.149 s from
ETC2 and EAC and 0.263 s from BC7 and BC5. Moving the decode onto the job pool is a follow-up if
HLOD streaming registers many impostors at once.

Virtual textures. `VtPageFormat` appends `Etc2Rgba8Unorm` (7), `Etc2Rgba8Srgb` (8),
`EacRg11Unorm` (9) and `Rgb9e5Ufloat` (10), append only with no `VT_VERSION` change.
`vt_page_format` under `Etc2` cooks colour to ETC2 RGBA8 sRGB, linear to ETC2 RGBA8, normals to
EAC RG11 and HDR that BC6H would hold to RGB9E5 (4 bytes a texel, half of RGBA16F); HDR with alpha
or negative values keeps RGBA16F. ETC2 pages are RGBA8 with EAC alpha even when opaque, so every
block page is 16 bytes a block and the atlas arithmetic is unchanged. `decode_page` transcodes the
ETC2 family on a device without ETC2 (EAC RG11 rounded to eight bits); `is_etc2()` names the
family. In `euc_renderer_vt`, `atlas_format` maps the new formats; `atlas_page_format` already
checked `caps.supports`, so a device without ETC2 holds RGBA8 atlases and transcodes as pages
land, as REND-40 does for BC. RGB9E5 is core in WebGPU and never transcoded, but cannot be
rendered to, so its atlas is only copied into, and a runtime virtual texture in RGB9E5 is
refused. A header's fallback for every HDR format, RGB9E5 included, is four halves
(`twin::decode_fallback`). The cook adds a `virtual-texture-etc2` key input under `Etc2` only,
so every other target keeps its virtual-texture keys.

Measured on lavapipe (no ETC2, so the transcode path): the GPU sample against the twin within
0.0012 (ETC2 sRGB), 0.0022 (ETC2 linear), 0.0020 (EAC RG11) and 1.1e-7 (RGB9E5, relative);
an impostor cooked to ETC2 draws as the uncompressed one within IoU 0.999 and a mean of 0.27 of
255, and a BC impostor on a device without BC within 0.14. ETC2 impostor planes against the plain
cook: albedo 51.8 dB, alpha 55.2 dB, surface 49.5 dB at level 0, normals within 9 of 255, inside
the BC7 test's bounds.

Tests (with the PR #1023 review's additions): `etc2_planes_round_trip` and the plane checks in `validate_names_what_is_wrong`
(`euc_geometry_format`); `etc2_cooks_stay_close_to_plain_ones` (`block_cooks_stay_close_to_plain_ones`
generalised); `compressed_impostors_draw_on_a_device_with_or_without_their_family`
(`euc_geometry`); `each_usage_cooks_its_page_format` with `web-client-etc2`;
`the_twin_samples_block_pages_as_decoded` and `gpu_block_pages_match_the_twin` with the four new
formats; `gpu_without_etc2_transcodes_to_the_same_image` (a device with ETC2 withheld transcodes
and samples as the twin and the default device); the impostor test's case with ETC2 withheld; the
fuzz seeds for ETC2, EAC RG11 and RGB9E5 cooks (`euc_renderer_vt`) and an ETC2 impostor
(`euc_geometry_format`); `measure_impostor_cpu_decode` (ignored); `the_web_client_etc2_cooks_etc2_and_keeps_every_other_targets_key` unchanged.

Person check (carried to VER-23; sweep-all-a2-ruling row 9): on a device with `texture-compression-etc2`, run
`gpu_block_pages_match_the_twin`, `gpu_without_etc2_transcodes_to_the_same_image` and
`compressed_impostors_draw_on_a_device_with_or_without_their_family`, and confirm both paths run:
the default device holds the ETC2 formats as they are (`transcodes()` false, the log's `native
true`, "which transcodes: false"), while the device with ETC2 withheld decodes and samples the
same. On lavapipe only the transcode path has run.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 9: MARK WITH CARRY (VER-23: both upload paths on a device with ETC2); built in #1023 (`626c2fe69`), reviewed in `reviews/p4w-pr1023-review.md` (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### APIPE-55 ASTC textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | APIPE-50b | todo |

**Goal.** Split from APIPE-11 by `reviews/apipe11-ruling.md`. ASTC targets for consoles and
mobile: the encoder, append-only `MTEX` formats (APIPE-50a left room for them), the RHI upload
path (APIPE-50b added the `texture_compression_astc` cap) and a cook target.

**Gate.** Starts only for a measured reason, as the APIPE-50 ruling gated ASTC: a mobile,
handheld or console target that needs it, or an ETC2 quality shortfall measured on a game's
content. Its first step is its own ruling: an in-house encoder (as ETC2) or `astc-encoder`
(Apache-2.0, C++ FFI), the footprints, HDR, and the target's name; that ruling decides the
licence and the encoder.

**Spec.** [Evolution path](../../modules/assets/asset-pipeline.md#evolution-path) v2; the module
spec's open-source table (`astc-encoder`).

### APIPE-56 glTF morph targets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | APIPE-05 | review |

**Goal.** Filed from engine feedback by a game built on the engine. A glTF file's shapes (expressions, visemes, corrective shapes) were dropped on import while
their weight tracks were kept, so a game had to carry the shapes in a file of its own.

**Scope.** Read `primitive.targets` (positions and normals) and the names in `extras.targetNames` into
`MeshIr::morph_targets`; the cook and runtime already carry them (APIPE-05). Helpers to find a shape
by name and to make the GPU's targets from an imported mesh.

**Tests.** `morph_targets_are_imported`, `unnamed_targets_are_numbered_and_default_weights_are_reported`,
`hostile_morph_targets_are_refused`, `morph_targets_keep_their_order_and_names`.

**Done when.** `cargo test -p euc_asset_pipeline --lib gltf_import`; `cargo test -p euc_client --lib scene_spawn`; `cargo run -p xtask -- ci`.

**Review.** Hostile input: the 1 GiB bound is counted before a target is read. The importer version moves
to 4. Every source keys on every importer's version, so every source cooks again once, images,
sheets and sounds included.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md); APIPE-05.

**Built (review).** As scoped. The `gltf` crate's `extras` feature is on, which adds no crate. Default morph
weights (`mesh.weights`) are not imported and warn; morph tangents are not read, since
`MorphTargetIr` holds positions and normals only. Ruling: `reviews/engine-feedback-ruling.md`.

### APIPE-57 A missing scene file can be an error

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | — | review |

**Goal.** From a game's feedback list, entry 2. A scene file that was not there came up as a placeholder box, so a wrong path passed the game's tests.

**Built (review).** `Content::require_scene(path)` fails on a file that is missing or broken, whatever the
placeholder setting. `Content::scene` still draws the magenta box in development, with a warning in the
log; `set_placeholders(false)` turns that off for all files, and `placeholders_served()` counts them.

**Tests.** `cook_tests.rs` in `euc_asset_pipeline`.

**Spec.** [asset-pipeline.md](../../modules/assets/asset-pipeline.md).
