# Asset pipeline build spec (`euc_asset_pipeline`)

| | |
|---|---|
| Module spec | [assets/asset-pipeline.md](../../modules/assets/asset-pipeline.md) |
| Crates | `euc_asset_pipeline` (L1, with the `eucalyptus-cook` binary); `euc_asset_import` and `euc_ddc` are specified, not built |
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
  (APIPE-02, review), `bin/eucalyptus-cook.rs`.
- APIPE-06 (review): BC6H mode 11 for HDR sources in block cooks, with a CPU decoder and a GPU check.
- APIPE-08 (review): sounds cook to `EAM1` media through `euc_audio_codec`: Opus (libopus 1.6.1)
  for music, dialogue, ambiences and anything past `snd.opus_min_ms`, PCM16 otherwise, keyed
  `PerHost` with a host math fingerprint.
- **Missing:** partitioned BC7 and BC6H modes (APIPE-14), ASTC, BC1 to BC3 and Basis KTX2, USD and Alembic (licences open),
  FBX textures and morph targets, meshlets, audio import beyond WAV, streaming by distance, shared DDC, cook farm,
  the determinism sandbox, coverage-guided fuzzing, flipbook import (a frame sequence cooked into
  an atlas with gutters and a mip clamp at the 4 px frame level, for VFX-07's flipbooks; revisit
  texture arrays if bleed shows at VFX-14 frame sizes). Settings: 8 keys, 6 live.
- APIPE-01 (review): `Content::cooked_texture` hands back the cooked blocks and every mip;
  `euc_renderer::upload_cooked_texture` uploads them as they are, with CPU decode as the fallback.
- APIPE-03 (review): `tests/robustness.rs` mutation runs for every importer, with a 64 MiB
  single-allocation cap; a long ignored run is proposed as the nightly `gate.import_robustness`.
- APIPE-04 (review): `MemoryGate` holds cook steps under `cook.max_memory_gb`; `cook.verify_sample_pct`
  re-cooks a share of sources past the cache and compares; `cook.execution = farm` refuses the cook
  until a farm exists. engine-mcp's `asset_cook`, `asset_cache_stats` and `asset_validate`.

## Work packages

### APIPE-01 Upload cooked texture blocks to the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | RHI-03 | review |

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

### APIPE-02 JPEG, KTX2 and OBJ import

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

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

### APIPE-03 Importer robustness runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | APIPE-02 | review |

**Goal.** Every importer has a mutation-based robustness test (bit flips and truncations of a valid
fixture) that runs in `cargo test` at a small size and longer under `euc-verify`.

**Tests.** One per importer: glTF, GLB, FBX worker input, PNG, EXR, WAV, JPEG, KTX2, OBJ. Zero panics;
no allocation over 64 MiB per input.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Seeds are fixed and printed on failure.

### APIPE-04 Read the remaining cook settings and add the agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** `cook.max_memory_gb`, `cook.execution` and `cook.verify_sample_pct` take effect, and agents
run cooks and read cache stats through `asset.cook`, `asset.cache_stats` and `asset.validate` tools.

**Tests.** `cook_respects_memory_cap` (admission control holds a job when the estimate exceeds the
cap); `verify_sample_rechecks_fraction`; contract tests for the three tools.

**Settings.** The three keys get `live: true`.

**Done when.** `cargo test -p euc_asset_pipeline -p euc_engine_mcp`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Mutating tools need `asset.write`.

### APIPE-05 FBX textures and morph targets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** FBX characters import with their textures and blend shapes, which character rendering's
blendshapes (CHAR-04) need.

**Change.** `fbx_import.rs` and the worker protocol; `ir.rs` gains `MorphTargetIr { name, deltas }` on
`MeshIr` if it lacks one; `mesh.rs` cooks morph deltas (snorm16 position and normal deltas).

**Tests.** A generated fixture with two morph targets; `morph_deltas_survive_cook` within
quantisation tolerance; `fbx_textures_become_assets`.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Worker protocol stays versioned; old caches miss rather than misread.

### APIPE-06 BC6H for HDR textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | APIPE-01 | review |

**Goal.** HDR sources (sky, probes, emissive) cook to BC6H unsigned instead of RGBA16F, an 8x memory
saving.

**Tests.** `bc6h_round_trip_error_bound` (measured log-space error on generated HDR gradients, bound
recorded in the test); format golden.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Encoder deterministic across runs (same bytes twice).

### APIPE-07 Meshlets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** Cooked meshes carry meshlets (≤ 64 vertices, ≤ 124 triangles) with bounds and normal cones,
for geometry's cluster culling (GEOM-02).

**Change.** `mesh.rs` via meshoptimizer's meshlet builder; `MSH2` gains an optional meshlet section
(version bump, old files still load).

**Tests.** `meshlets_cover_every_triangle_once`, `meshlet_limits_hold`, `old_msh2_still_loads`.

**Done when.** `cargo test -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Cache key includes the meshlet settings.

### APIPE-08 Audio encoding

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | AUD-01 | review |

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

### APIPE-09 Shared DDC and the double-cook harness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | APIPE-04 | todo |

**Scope.** `ddc.shared_url` read and write to a shared cache (object store or a folder share), the
determinism double-cook job that catches a non-deterministic processor, `CookCtx` restrictions.

**Spec.** Task slicing steps 7 and 11.

### APIPE-10 Cook farm

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | APIPE-09 | todo |

**Scope.** Coordinator and worker mode for `eucalyptus-cook`, admission control across machines,
fault injection tests.

**Spec.** Task slicing step 12.

### APIPE-11 ASTC and terrain and heightmap import

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | APIPE-06 | todo |

**Scope.** ASTC targets for consoles and mobile, heightmap import (16-bit PNG and RAW) for terrain.

**Spec.** [Evolution path](../../modules/assets/asset-pipeline.md#evolution-path) v2.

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
| P3a | S | — | review |

**Scope.** The `asset_*` tools live in `euc_engine_mcp/src/assets.rs` today. Move them into `euc_asset_pipeline`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

### APIPE-14 BC6H partitioned modes and multi-mode BC7

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | APIPE-06 | todo |

**Scope.** In-house encoders for BC6H's two-region (partitioned) modes and BC7's other modes, and a
decoder for all 14 BC6H modes so imported KTX2 BC6H levels decode on the CPU. Mode 11 alone roughly
matches `intel_tex_2`'s very fast profile (APIPE-06 review).

**Tests.** On the crossed-channel image in `bc6h_round_trip_error_bound`, match `intel_tex_2`'s basic
profile: a mean of 0.029 and a worst of 0.18 stops (log2), measured once and recorded in the test.
The same texels still give the same bytes; the renderer's exact GPU comparison covers every mode.

**Review.** Do not use `intel_tex_2` in the cook: its ISPC binaries pick an instruction set at
runtime, so cooked bytes, and with them artifact hashes, would differ between machines.

**Spec.** [asset-pipeline](../../modules/assets/asset-pipeline.md), BC6H paragraph in
Implementation status.

### APIPE-15 Cook colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | PHYS-04, APIPE-04 | review |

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

### APIPE-16 Data images with exact texels

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | review |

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

### APIPE-17 Sprite sheet importers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | REND-22 | todo |

**Scope.** Importers that turn sprite sheet descriptions into REND-22's `SpriteSheet` data
(frame size, direction rows and their order, anchors, clips and frame events): Aseprite's JSON
export first, then pixling's sprite manifests (a third-party pixel-art tool). The engine owns the sheet
format; importers only read into it. Clip events such as a muzzle frame stay on the clip, and the
sheet says which frame an event lands on.

**Spec.** The asset-pipeline spec's importer list; REND-22's sheet type. Background (optional,
outside this repository): the requesting game's notes.

## Module rules for implementers

1. A cook is deterministic: same sources, settings and versions give the same bytes.
2. Importers check sizes before they allocate and never panic on hostile input.
3. Release cooks refuse unapproved generated or third-party assets and missing licences.
4. USD and Alembic are not dependencies until a person decides their licences. zstd goes through
   `euc_compress`.
5. No third-party files are committed as test fixtures; tests generate their own.
