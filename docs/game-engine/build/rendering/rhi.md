# RHI build spec (`euc_rhi`)

| | |
|---|---|
| Module spec | [rendering/rhi.md](../../modules/rendering/rhi.md) |
| Crates | `euc_rhi` (L2, over `wgpu`); `euc_rhi_vulkan` (L2, over `ash`: instance, device, queues and fences, RHI-10a; memory, RHI-10b; staging, ReBAR writes and copies, RHI-10c; readback, RHI-10d; image states and barriers, RHI-11a); `euc_rhi_d3d12`, `euc_rhi_metal` are specified, not built |
| Level now | v1 on `wgpu` |
| Next level | v1 complete (M1), low-latency present and PSO cache for the 3D slice (P3a), native backends (P4 to P5) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 8,549 lines, 26 tests on the software Vulkan driver: generational handles, deferred destruction,
  `Instance`/`DeviceCaps` (including `texture_compression_bc`), `PipelineCache` (WGSL by content
  hash, background compile, failure as status), `CommandEncoder` with barrier validation, queues,
  fences, readback, `Swapchain`, `run_timed_pass`, `PassTimestamps`, and per-pass timings on the
  CPU clock with frame numbers (`Device::timed_pass`, `take_resolved_passes`; RHI-02, review).
- `Device::create_texture_with_levels` makes a texture with every mip from cooked bytes, BC blocks
  included, checking each level's size first; `Format::block_size` is (width, height, bytes)
  (RHI-03, done).
- No UI code (RHI-04, done): `gpu.rs` and the `egui` feature moved to the studio
  (`euc_editor::gpu`), which uses the `wgpu_*` interop calls and `euc_rhi::wgpu`. `src/sprites.rs`
  stays: the renderer's 2D feature and preview use `SpriteRenderer` and `render_sprites_offscreen`.
- The on-disk pipeline cache (RHI-05, done): `.mpso` keys plus, on Vulkan, `wgpu`'s driver blob,
  at `rhi.pso_cache_path`, versioned, checksummed and written atomically; a crash marker skips
  the blob once after a launch that died holding it (RHI-19, done).
- The upload staging ring (RHI-06, review): every upload (`write_buffer`, `write_buffer_with`,
  `write_texture`, `create_buffer_init`, `create_texture_with_levels`, `update_buffer`) goes
  through `Device::staging`, mapped chunks on native and write-through on the web, retired by
  submission serial; in-stream slices copy between passes (`copy_from_staging`).
- The readback ring (RHI-22, review): every copy to the CPU that is not a readback buffer read in
  place takes a slice of pooled 256 KiB `MAP_READ` chunks, retired by the staging ring's rule with
  the mapping reversed; `Readback` and `TimestampReadback` are futures; the pass timer's copy rides
  in its resolve submit.
- The conformance suite (RHI-09, done): 425 tests in `tests/cts/` against the public API only,
  on the software driver.
- Recording without allocating (RHI-32, review): attachment views kept per texture, checks on
  borrowed descriptions, attachment lists on the stack, the encoder's lists and breadcrumbs
  reused; what a steady frame's passes still allocate is `wgpu`'s own (33 in the renderer's
  bench, from 171).
- The Vulkan backend's first slice (RHI-10a, done): `euc_rhi_vulkan` over `ash` lists Vulkan 1.3
  adapters with their caps and memory heaps and makes a device with graphics, async compute and
  copy queues on the adapter's families, one timeline of serials, timeline fences and pooled
  command lists; the CTS's instance, device and queue files run on it through a `target` module.
  Nothing uses it yet.
- Vulkan memory (RHI-10b, done): TLSF blocks per memory type, dedicated render targets,
  buffers and textures with deferred destruction, transient heaps and placed resources, the
  aliasing check (shared with `wgpu`, where a placed resource is a dedicated one) and budgets per
  heap class; the CTS's memory files and a shared `memory.rs` run on it (67 tests on lavapipe).
- Vulkan staging and copies (RHI-10c, done): the upload ring on chunks of upload memory mapped
  once for their life, sharing `euc_rhi::staging_core` (the chunk model and serial rule) with the
  `wgpu` ring; `DeviceUpload` buffers written in place where the memory is ReBAR or unified and
  nothing in flight uses them; the copy commands with `euc_rhi`'s checks; the CTS's staging file
  runs on it (91 tests on lavapipe).
- Vulkan readback (RHI-10d, done): the readback ring on chunks of readback memory mapped once
  for their life, sharing `euc_rhi::readback_core` with the `wgpu` ring; in-stream, device-path and
  in-place reads, texture reads, and texture-to-texture and texture-to-buffer copies; the CTS's
  buffer, texture, lifetime and readback files run on it (182 tests on lavapipe).
- Vulkan barriers (RHI-11a, done): a state per mip and layer, tracked in each list and between
  submits; global, buffer, texture, split and aliasing barriers issued with their own stages,
  accesses and layouts; copies that ask only for the barrier they need; the CTS's barriers file runs
  on it (204 tests on lavapipe, with the layer's synchronisation checks on).
- **Missing:** the Vulkan backend's async compute and passes (RHI-11b on), D3D12 and
  Metal, bindless heap, separate compute
  and copy queues, GPU breadcrumbs, low-latency modes, mesh shaders, ray tracing. `rhi.present_mode` is applied (RHI-01).
  Settings: 11 keys, 4 live.

## Work packages

### RHI-01 Apply `rhi.present_mode`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** The setting changes the swapchain's present mode, falling back to what the surface offers.

**Read first.** `src/settings.rs`, `src/swapchain.rs`; module spec `PresentMode` mapping.

**Change.** `Swapchain::configure` takes `RhiSettings::present_mode`; the client's settings apply path
reconfigures on change. `low_latency` maps to mailbox where offered (vendor modes are RHI-14).

**Tests.** `present_mode_falls_back_when_unsupported` (fake surface caps); the existing swapchain test.

**Settings.** `rhi.present_mode` gets `live: true`.

**Done when.** `cargo test -p euc_rhi -p euc_client`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** No panic when the surface lacks the mode.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-b.md` B4, with the architect's sign-off (delegated) for `euc_rhi/src/swapchain.rs`; record `reviews/done-sweep/RHI-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### RHI-02 Per-pass GPU timings with frame numbers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** After a frame's timestamps resolve, the RHI returns each timed pass's begin and end in
nanoseconds on the CPU clock, with the frame number, so diagnostics can place them on its timeline
(DIAG-05).

**API.** `pub struct ResolvedPass { pub name: &'static str, pub begin_ns: u64, pub end_ns: u64, pub frame: u64 }`
and `Device::take_resolved_passes(&self) -> Vec<ResolvedPass>`. Calibrate GPU to CPU time once per
second from a timestamp written at submit.

**Tests.** `resolved_passes_are_ordered_and_on_frame` on the software driver (skips cleanly when
timestamps are unsupported).

**Done when.** `cargo test -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** No allocation per pass in steady state beyond the returned `Vec`.

Still open (the done sweep's code read, `reviews/done-sweep/batch2-ruling-b.md` B2; a fix on
this WP, XS, not a new WP):
- Fixed (#527): `resolved_passes_are_ordered_and_on_frame` slept 5 ms in a loop of up to 100
  tries (rule 11), so its assert depended on wall time. It now calls `wait_idle`, which blocks
  until the GPU has finished, and takes the resolved passes, for at most eight rounds and with no
  sleep; a test that runs out of rounds fails with a message that names the bound. The same
  change went to `timed_passes_become_gpu_spans_on_the_profiler_timeline` (DIAG-05's test) and
  to `buffers_upload_and_read_back`'s poll loop, which slept 1 ms a turn with no bound, so
  `tests/gpu.rs` has no sleep and no unbounded wait left. The
  architect's sign-off (delegated) for `tests/gpu.rs` is given (`reviews/sweep-fixes-pr527-review.md`,
  W7 and W8); `src/device.rs`, `src/lib.rs` and `src/pass_timer.rs` were signed off before.
- Not blocking: `PassTimer.pending` grows without bound, each entry holding a readback-ring slice,
  if nobody calls `take_resolved_passes`; today only tests and CTS call `timed_pass`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/sweep-fixes-pr527-review.md` W7 to W9 ("Per WP after the merge"), which closes `reviews/done-sweep/batch2-ruling-b.md` B2, with the architect sign-off (delegated) for `tests/gpu.rs` given once W7 and W8 landed; record `reviews/done-sweep/RHI-02.md`; merged in #527 (82bd446b), with its logs `ci-logs/sweep-fixes-ci-62cda49.log`, `ci-logs/sweep-fixes-debug-on-62cda49.log`, `ci-logs/sweep-fixes-rhi-extra-62cda49.log`, `ci-logs/sweep-fixes-targeted-0769299.log`, `ci-logs/sweep-fixes-targeted-73324c8.log`, `ci-logs/sweep-fixes-rhi02-mutations.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### RHI-03 Block-compressed texture upload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** One call creates a texture with all its mips from cooked BC blocks, with correct block row
pitches, so the asset pipeline stops decoding on the CPU (APIPE-01).

**API.** `Device::create_texture_with_levels(&self, desc: &TextureDesc, levels: &[&[u8]]) -> Result<TextureHandle, RhiError>`;
`Format::block_size() -> (u32, u32, u32)` (width, height, bytes).

**Tests.** `bc7_texture_with_mips_uploads`, `wrong_level_size_is_an_error`, `unsupported_bc_reports_unsupported`.

**Done when.** `cargo test -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** Sizes are checked before any copy.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B5, with the architect's sign-off (delegated) for `euc_rhi` `device.rs`, `gpu.rs`, `types.rs` and `tests/gpu.rs`; record `reviews/done-sweep/RHI-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### RHI-04 Move the studio's window path out of the RHI

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** `sprites.rs`, `gpu.rs` and the `egui` feature move to the studio, so the RHI has no UI or
sprite code (RFC-002 "when touched" item).

**Read first.** `src/sprites.rs`, `src/gpu.rs`, the RHI `Cargo.toml` `egui` feature; how
`euc_editor` uses `Gpu`.

**Change.** New module `euc_editor::gpu` (or a small crate `euc_editor_gpu` if `euc_editor` would
need private RHI items; prefer the module). Remove `egui` and `egui-wgpu` from the RHI's
dependencies. Anything the moved code needs from the RHI becomes public API with a doc comment.
`render_offscreen` moves too, with its test.

**Tests.** The moved tests pass in their new home; `cargo tree -p euc_rhi -i egui` is empty.

**Done when** (amended at marking by delegated review, Decision Maker, 2026-11-22: the studio left this repository, so its run is the studio's acceptance). `cargo test -p euc_rhi`, its interop cts tests included; `cargo tree -p euc_rhi -i egui` is empty; `cargo run -p xtask -- ci`.

**Review.** No behaviour change in the studio; no new public RHI item without a use.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-a.md` A2, with the architect sign-off (delegated) for its `euc_rhi` files; the Done when amended, because the studio left this repository and its window run is the studio's acceptance; record `reviews/done-sweep/RHI-04.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### RHI-05 On-disk pipeline cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Compiled pipelines persist at `rhi.pso_cache_path`, keyed by content hash, adapter and
driver version, so the second launch creates no shaders (P3: zero runtime shader compiles).

**Read first.** `src/pipeline.rs`; materials' `PsoPrewarmer`.

**Change.** Use `wgpu`'s pipeline cache where the backend supports it; otherwise cache the validated
WGSL modules. Version and checksum the file; a mismatch drops it.

**Tests.** `second_run_hits_cache` (two devices in one test), `corrupt_cache_is_dropped`,
`driver_change_invalidates`.

**Settings.** `rhi.pso_cache_path` live.

**Done when.** `cargo test -p euc_rhi -p euc_materials`; `cargo run -p xtask -- ci`.

**Review.** Cache writes are atomic (temp file and rename).

**Built.** `src/pso_disk.rs` reads and writes the `.mpso` file (format version 1, see the module
spec's data formats); `DeviceDesc::pso_cache` turns it on, and `euc_client` sets it from
`rhi.pso_cache_path` (live), by default the user's cache folder for the game. The file keeps the
keys of every pipeline that compiled and, on Vulkan, `wgpu`'s driver pipeline cache blob, which the
two `create_*_pipeline` calls now use. A damaged or other-version file is dropped whole; another
adapter or driver drops only the blob. Saves are `euc_platform::write_atomic`, on
`PipelineCache::save_to_disk` and on drop when anything new compiled. `PipelineCache::disk_report`
and the `disk_hits` / `disk_misses` stats show what happened. Loading the blob takes one `unsafe`
call, approved by a person on 2026-10-25 after an independent design review: the crate's lint is `deny`, the one
function `pso_disk::driver_cache` allows it, and clippy's `undocumented_unsafe_blocks` is denied.
Two deviations: the key index holds keys, not replayable descriptions (bind group layout handles
are per process; prewarm descriptions come from materials' manifest), and the Goal's "creates no
shaders" cannot hold on `wgpu`, which always builds shader modules, so `second_run_hits_cache`
asserts zero disk misses and zero blocking compiles, with the blob handed back on Vulkan. Tests:
the three above plus `a_device_without_a_cache_path_writes_nothing`, codec tests in
`pso_disk` (round trip, damage, version, other driver, short and random bytes never panic) and
`the_cache_file_follows_the_setting`. Before `done`: measure the second-launch prewarm on one real
Vulkan driver with and without the blob, the driver's own cache warm; if the blob gives no
meaningful gain, delete `driver_cache` and restore `forbid`.

**Measured (2026-10-25).** A person ran `pso_cache_timing` (27 pipelines, 6 materials) on an
NVIDIA GeForce RTX 4070 Laptop GPU, Vulkan, driver 566.24, Windows 10.0.26200, with the driver's
own cache warm: 10 launches without the blob had a median compile of 56.6 ms (spread 11.3 ms), 10
with the blob 43.5 ms, a 23.1% cut larger than the spread; a cold launch took 270.6 ms. The blob
gives a meaningful gain on this driver, so `driver_cache` and its `unsafe` call stay. One vendor
has been measured.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the RHI-05 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### RHI-19 Pipeline cache crash-loop guard

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | RHI-05 | done |

**Goal.** A driver that crashes on its own cache blob cannot crash every launch: a marker file is
written before the blob is handed to the driver and removed after the first frame presents; if the
marker is still there at boot, the blob is skipped (the keys are kept) and the drop is reported.

**Read first.** `src/pso_disk.rs`, `euc_client`'s first frame.

**Tests.** `a_left_marker_skips_the_blob`, `the_marker_clears_after_the_first_frame`,
`a_killed_skip_launch_does_not_bring_the_blob_back`.

**Done when.** `cargo test -p euc_rhi -p euc_client`; `cargo run -p xtask -- ci`.

**Built.** The marker is an empty `<file>.loading` beside the `.mpso` file
(`pso_disk::marker_path`), written durably like the cache file itself (`write_atomic`: synced,
renamed, directory synced) just before `driver_cache` takes a blob, so a crash in the driver or a
hang that ends in a reboot leaves it. It fails closed: when the marker cannot be written, no blob
is handed over. When the device keeps no driver cache the marker is removed at once. A marker
found at boot with a blob to hand over skips that blob, keeps the keys, reports
`PsoCacheDrop::CrashMarker` (new variant) through the validation log like the other drops, and
rewrites the file at once with the keys and no blob, removing the marker only once that rewrite
landed, so a skip launch that is itself killed cannot bring the blob back; a stale marker with no
blob is just removed. `PipelineCache::mark_first_frame` removes it (lock-free after the first
call); `euc_client` calls it after every present and every offscreen frame. One addition to the
Goal: closing the cache without a panic also removes it, since a launch that never presents, such
as a tool or a headless test, still proved the driver survived the blob; unwinding from a panic
keeps it. Two instances sharing a cache file share the marker, so the second can drop the first's
blob for a recompile; documented, not guarded. Tests: the two above and
`a_killed_skip_launch_does_not_bring_the_blob_back`, all on lavapipe, which keeps a driver cache;
they return early on an adapter that has none. Not done: clearing the marker when frame 1's fence
completes rather than at present, which would also catch a GPU hang on frame 1.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A2, with the `euc_rhi` sign-off given (delegated); RHI-31 filed; record `reviews/done-sweep/RHI-19.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### RHI-20 Fuzz the `.mpso` loader

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | RHI-05 | done |

**Goal.** A `cargo fuzz` target on `pso_disk::decode`, as the module spec's fuzz row asks (1
CPU-hour nightly, zero crashes), seeded with files the tests write.

**Read first.** `src/pso_disk.rs`; the module spec's "Testing and acceptance criteria".

**Done when.** The target builds and a 10-minute local run finds nothing; `cargo run -p xtask -- ci`.

**Built.** `engine/fuzz` is a `cargo fuzz` crate (`euc_fuzz`) outside the engine workspace
(`exclude = ["fuzz"]`, its own `[workspace]`), on its own pinned nightly
(`fuzz/rust-toolchain.toml`); the engine stays on 1.99. Its target `pso_decode` calls
`euc_rhi::fuzzing::decode_pso_cache`, a `#[doc(hidden)]` entry behind the `fuzzing` feature (off by
default, on only from `engine/fuzz`; also compiled under `cfg(test)`, so the stable ci builds and
tests it). The entry decodes the bytes as given, then again with the checksum resealed, since a
mutated file almost never passes the checksum and the parsing behind it would go unfuzzed; what
decodes must also re-encode and decode. `decode` and `Fingerprint` stay `pub(crate)`. Seeds:
`fuzz/seeds/pso_decode/` holds five files from `encode` (keys and a blob, keys only, empty, another
driver, unsorted keys); `fuzz_seeds_are_current` checks them byte for byte and
`EUC_FUZZ_BLESS=1` rewrites them, and `the_fuzz_entry_survives_its_seeds_mutated` runs 20,000
mutated seeds on stable. Licence: `libfuzzer-sys` bundles LLVM's libFuzzer under NCSA, which the
engine's allow list lacks; `fuzz/deny.toml` adds it for this dev-only tool and `engine/deny.toml` is
unchanged, signed off by a person on 2026-10-25. Run: from `engine/fuzz`, `cargo fuzz run pso_decode corpus/pso_decode seeds/pso_decode -s
none --debug-assertions -- -max_total_time=600` (3600 for the nightly hour, by a person or a
scheduled job, since GitHub Actions is off); `-s none` because the decode path is safe Rust.
The 10-minute local run (nightly-2026-10-01, 2026-10-25): 132,423,331 runs in 601 s, coverage
80 to 152 edges, corpus 5 to 169 inputs, no crash and no artifact. The module spec's fuzz row also
names the `pso_manifest.ron` parser, which lives in materials and
packaging, not here; this WP does not cover it.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A3, with the `euc_rhi` sign-off and the licence-owner confirmation of NCSA in `engine/fuzz/deny.toml` given (delegated), and its 10-minute run in `ci-logs/done-sweep/rhi20-fuzz-10min-b667ab27.log` (35,049,869 runs, exit 0, no crash artefacts); record `reviews/done-sweep/RHI-20.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### RHI-06 Staging ring

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** Per-frame uploads (GPU scene deltas, particles, UI) go through a ring of mapped staging
memory instead of a buffer write per call.

**Read first.** `reviews/rhi06-staging-ring.md` (the binding design); `src/device.rs` upload and
frame code; `src/queue.rs` `Timeline`; `src/command.rs` copies and `update_buffer`;
`euc_renderer/src/scene.rs` `upload`.

**API.**
- `StagingRing` (`Device::staging`, every method `&self`): `alloc(bytes, align, fill) ->
  Result<StagingSlice, RhiError>`, `write(data, align)`, `write_texture(format, extent, data,
  bytes_per_row) -> StagingTextureSlice`, `backing`, `frame`, `stats`, `take_events`, `trim`.
- `CommandEncoder::copy_from_staging` and `copy_staging_to_texture` copy a slice here in the
  stream; a slice is valid until the end of its frame.
- `Device::write_buffer_with`, `flush_uploads`; `write_buffer`, `write_texture`,
  `create_buffer_init`, `create_texture_with_levels` and `update_buffer` keep their signatures and
  run on the ring.
- `DeviceDesc::staging: StagingDesc { cap_bytes, backing }`, `StagingStats`, `StagingEvent`,
  `RhiMemoryReport::staging_bytes` and `staging_in_flight_bytes`, `STAGING_METRICS` and
  `publish_staging`, `RhiSettings::staging_desc`, `FrameReport::staging` in `euc_renderer`.
- Frames retire their slices by submission serial.

**Settings.** `rhi.staging_ring_mb` live, now the cap on pooled upload staging (read at device
creation, `restart: true`).

**Tests.** In `src/staging.rs`: `ring_wraps_after_retire`, `ring_grows_when_full_and_reports`,
`staging_alloc_and_retire_hold_their_invariants` (2,000 seeds), `slices_are_aligned_and_padded`,
`pinned_chunks_wait_for_the_frame_end`, `idle_chunks_trim_after_300_frames`,
`lost_mappings_drop_the_chunk`, `backing_follows_the_backend`, `staging_metrics_publish_every_gauge`;
in `src/settings.rs`: `staging_cap_follows_the_setting`. In `tests/staging.rs`, on both backings:
`write_buffer_goes_through_the_ring`, `in_stream_copies_land_between_commands`,
`uploads_reuse_chunks_after_the_gpu_finishes`, `large_uploads_use_a_dedicated_chunk`,
`textures_upload_through_the_ring`, `destroy_after_upload_before_submit_is_safe`,
`staging_misuse_is_reported_not_panicking`, `both_backings_upload_the_same_bytes`,
`wait_idle_flushes_pending_uploads`, `parallel_writers_share_the_ring`, `fills_may_upload_again`. In `euc_renderer`:
`frame_uploads_go_through_the_staging_ring`, `staging_backings_render_identical_frames`. In
`euc_client`: `device_desc_takes_the_staging_cap`.

**Done when.** `cargo test -p euc_rhi`; `cargo test -p euc_renderer`; `cargo test -p euc_client`;
`cargo test -p euc_vfx -p euc_ui -p euc_geometry -p euc_lighting -p euc_post -p euc_materials
-p euc_env_render -p euc_char_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** No slice is reused before its submission completes. One ordered upload stream: no
engine crate calls the `wgpu` queue's writes.

**Built.** `src/staging.rs`: `StagingCore` holds the bookkeeping without `wgpu` (4 MiB pooled
chunks, dedicated chunks for larger uploads, over-cap chunks past `rhi.staging_ring_mb` that are
destroyed at retire, LIFO free list, one idle chunk trimmed per frame after 300 frames), and
`StagingRing` applies it: on Vulkan, D3D12 and Metal `MAP_WRITE | COPY_SRC` chunks created mapped
and recalled with `map_async`; on WebGPU, GL and Noop a CPU arena sent with one queue write per
chunk per submit. Each submit closes the open chunks, waits only for in-progress CPU fills, and
runs the ring's pending copies first; unpinned chunks take that serial, chunks with an in-stream
slice take the frame's last serial at `end_frame`, and only `serial <= completed` with the mapping
back returns a chunk to the free list. Deviations from the build spec's API line, as the design
states: `alloc` takes `&self` (one ring shared by recording threads), a fill closure (no mapped
view outlives its chunk's unmap) and returns `Result`. `rhi.staging_ring_mb` changes from a
per-frame ring size to the cap on pooled staging; key, default and range are unchanged. Other
deviations: `wgpu` 30's mapped views are write-only, so a fill closure writes a per-thread
scratch that is then copied into the chunk, on both backings, with no lock held and no view open
while it runs (a fill may upload again; a scratch grown past one chunk is freed after use;
`write`, `write_buffer` and texture uploads copy straight in); the design's numbers for two CPU tests are inconsistent with
their setups (three 3 MiB slices cannot share two 4 MiB chunks, and a one-serial lag needs two
chunks, not three), so `ring_grows_when_full_and_reports` uses 2 MiB slices and
`ring_wraps_after_retire` checks both the stated clock (two chunks) and a two-frame lag (the stated
three chunks, 12 MiB); a lost chunk is destroyed once its serial completes, not before;
`device_desc_takes_the_staging_cap` feeds the setting through a lookup, since the key's `Game`
scope keeps it out of the player's document. Before `done`: measure one `Renderer::render` with
10,000 instances dirty a frame and 1,000 small `write_buffer` calls, on lavapipe and one real GPU,
on `main` and on this change.

Accepted test changes (delegated review, Decision Maker, 2026-11-20, `reviews/done-sweep/conformance-ruling-4.md` N10): the design's setups for
`ring_wraps_after_retire` and `ring_grows_when_full_and_reports` were inconsistent with their own
numbers. The first now checks both the stated clock (two chunks) and a two-frame lag (the design's
three chunks, 12 MiB). The second uses 2 MiB slices and keeps every assertion the design names. No
bound changed.

Protected-area review: the `euc_rhi` sign-off (architect, delegated, `reviews/done-sweep/conformance-ruling-4.md` N14) is given for RHI-06's
code as on main (35cb3e03, 9774941b); it does not cover RHI-28's findings or code an
investigation of the measurement below produces. The measurement is an acceptance condition and
blocks done (N13).

Still open:
- Person check: the measurement the Built paragraph asks for before `done`. Measure the CPU time of
  one `Renderer::render` with 10,000 instances dirty each frame and 1,000 small `write_buffer` calls
  a frame, at `02cfdb79` (main before PR #161) and at `f78feb4d` (PR #161's merge, the ring). An
  agent can take the lavapipe numbers; the run on one real GPU needs a person. Passing: the ring is
  not slower on the real GPU; if it is, investigate before `done`. Record the GPU and the numbers
  here.
  - Harness: `euc_renderer/examples/staging_ring_timing.rs` (the same file builds at both
    commits), run at both by `engine/tools/rhi06-measure.sh` or, on Windows,
    `engine/tools/rhi06-measure.ps1`: three alternating runs each of 300 timed frames, 10,000
    cubes moved and 1,000 64-byte `write_buffer` calls a frame, a 256x256 view. The figure
    compared is `upload`, the `write_buffer` calls plus `Renderer::render`, since before the ring
    the writes cost at the call and with it at the frame's submit. Passing: ring / before at most
    1.05.
  - Lavapipe (llvmpipe, Mesa 25.2.8, 4 cores), medians of three runs, ms, before / ring: writes
    1.300 / 0.465, render 35.988 / 25.394, upload 36.943 / 25.725; ratio 0.696
    (`ci-logs/rhi06-lavapipe-pair.log`). Lavapipe rasterises on the same CPU, so `render` includes
    that work; the real GPU run decides.
  - Real GPU: not run yet.

### RHI-07 Frame pacing markers and the low-latency fallback

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | RHI-01, KERN-06 | done |

**Goal.** The RHI reports present and GPU-done markers to the kernel's latency markers, and a
fallback latency provider waits before input sampling so the queue holds one frame
(P3: low-latency present).

**Read first.** Module spec latency provider section; KERN-06's markers.

**Tests.** `fallback_provider_limits_frames_in_flight` with a fake clock; markers appear in order.

**Done when.** `cargo test -p euc_rhi -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** Vendor SDKs are not added here (RHI-14).

**Built.** The kernel owns the hook: `euc_kernel::FramePacingHook` (`sleep(frame)` before input
sampling, `marker(frame, point, t_ns)` for every marker), registered on a `LatencyLog` with
`set_pacing_hook` or on the `FrameLoop`, where `App::step_frames` calls `LatencyLog::pace` before
each frame's phases. `LatencyPoint::GpuDone` is new, with the span
`euc.kernel.latency.submit_to_gpu_done_us`. It never finishes a frame: `mark_gpu_done(frame, t)`
lands on the frame being marked or one of the last `GPU_DONE_DEPTH` (4) submitted frames, and
`last_gpu_done()` is the newest frame with every marker. In `euc_rhi::latency`, the
`LatencyProvider` trait (backend and `LatencyReport`) sits on the hook, and `FallbackLatency` is the
vendor-neutral provider over a `GpuProgress` (submission serials; `Device` implements it) and a
`PacingClock` (`SystemClock` is `euc_platform::now_ns` and a thread sleep). It records each
presented frame's serial and reports its GPU-done (`take_gpu_done`). When it is on, its sleep waits,
polling every 0.2 ms, until at most one earlier frame is on the GPU. Then it waits until that frame
should finish (smoothed GPU frame time), less the smoothed input-to-present CPU time and a 0.5 ms
margin, still polling the GPU and starting at once when nothing is left on it. Each sample is held
to twice its estimate, so one hitch moves the estimates by an eighth of that, not of the hitch. A
sleep gives up after 100 ms. The client registers one on its latency log, paces and takes
GPU-done at the top of `begin_frame`, turns it on from `rhi.low_latency` (on or boost; auto when
`gameplay.competitive` is on), which is now `live: true`, and reports it with `Client::latency_report`
and `Client::gpu_latency`. Tests: `fallback_provider_limits_frames_in_flight`, with a fake clock and
GPU (2 ms CPU, 10 ms GPU, the device's three frames in flight). Unpaced, three frames are queued and
input waits more than 20 ms to reach the GPU. Paced, at most two frames are unfinished at submit,
input reaches the GPU within 5 ms, and the frame rate holds. `markers_appear_in_order`,
`a_hung_gpu_times_the_sleep_out`, the kernel's `gpu_done_lands_on_its_frame_after_present` and
`the_pacing_hook_sees_markers_in_order_and_sleeps_first`, and
`the_fallback_provider_reports_gpu_done_on_a_real_device` on lavapipe. `one_gpu_hitch_does_not_hold_the_frame_rate_down` (one 200 ms GPU frame, GPU-bound and
CPU-bound: frame times are back within six frames). Not measured yet: the end-to-end latency on a
real GPU and display (the module spec's latency rig). Follow-ups: GPU-done is when the CPU saw the
work finish, not a GPU timestamp (resolved timestamps would be exact where the adapter has them),
and `SystemClock` sleeps the thread, which the web build will need another way to do.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/combo-pr531-review.md` Z5 to Z7, Z11 and Z12, which closes `reviews/done-sweep/batch7-ruling-b.md`'s item, with the `euc_rhi` sign-off (delegated) for `src/latency.rs` and `tests/gpu.rs`; record `reviews/done-sweep/RHI-07.md`; merged in #531 (9e550fee), with its logs `ci-logs/combo-apipe02-rhi07-agent05-ci-8fe71313.log`, `ci-logs/combo-apipe02-rhi07-agent05-dbg-8fe71313.log`, `ci-logs/combo-apipe02-rhi07-agent05-targeted-da33a761.log`, `ci-logs/combo-pr531-adapter-da33a761.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### RHI-08 GPU breadcrumbs and device-lost handling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | DIAG-02 | done |

**Goal.** A lost device writes a crash report with the last completed pass, and the client can
recreate the device and its resources or exit cleanly.

**Tests.** `device_lost_writes_report` (simulated loss); `recreate_after_loss` on the software driver
if it can simulate loss, otherwise on the fake path.

**Done when.** `cargo test -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** No panic on loss.

**Built.** The breadcrumbs are kept on the CPU, per submit. `wgpu` cannot write a buffer between
passes from the command stream, and nothing can be mapped after a loss. Every render and compute
pass records a `PassMark` (its label and the handles of the pipelines it binds; the labels are
looked up only on a loss), and
`CommandEncoder::breadcrumb(name)` names a copy-only list. The timeline keeps the marks of the last
64 submits by serial. The loss state is made before the `wgpu` lost callback is registered, so an early loss is not
dropped, and the snapshot is taken on first read when the callback could not take it, so
`lost_info` is `Some` whenever `is_lost` is true. `wgpu` 30 panics inside `Device::poll` on a
driver loss (`handle_error_fatal`), so every poll (timeline poll, wait, wait idle and the staging
ring's) goes through a guard that catches it. `wgpu-core` runs the lost callback first, so a panic that
comes with a loss is the loss, and any other panic keeps unwinding. The guard needs
`panic = "unwind"` (under abort the process ends) and is tied to `wgpu` 30: it goes once `wgpu`
reports a loss through `PollError`. An installed panic hook (`euc_platform`'s) still sees the
caught panic and writes a `Panic` report for each recovered loss; an "expected panic" scope in
diagnostics is a follow-up. A `PassMark` keeps at most 16 pipelines. A loss, reported by the driver,
caught in a poll, or made by `Device::simulate_loss(reason)`
(which marks the timeline, then calls `wgpu`'s `destroy` so the real driver path runs), snapshots
the completed and submitted serials and the marks. Pending work-done callbacks no longer move the
completed serial. `Device::lost_info` gives a `DeviceLostInfo`:
- the last finished pass, which is the last pass of the newest finished submit;
- the first pass that may have been running;
- the in-flight passes;
- the last frame passed to `end_frame`;
- the newest 64 validation errors, kept even when taken.

The granularity is one submit. `Device::lost_report` and `write_lost_report(dir)` make the crash
report: diagnostics' new `CrashKind::DeviceLost` with a one-line summary as its message (for
telemetry's upload), the in-flight passes as its frames, and an `rhi.gpu_crash` attachment
(`CrashReport::attachments`, a new optional field, so older reports still read). After a loss,
submits return 0 and submit nothing, `end_frame` and `poll` do nothing, and fallible calls return
`RhiError::DeviceLost` before reaching `wgpu`. Those calls are `Queue::submit`, `wait`,
`wait_idle`, buffer, texture, sampler, bind group and timestamp-pool creation, `write_buffer`, the
reads and readbacks, and swapchain `acquire`. Recovery is the client's job. When `render` finds the
device lost, it writes the report to `crash_dir` of its crash base (the platform's logs folder,
none offscreen, or `set_crash_base`), then builds a new device, renderer, features, low-latency
provider and swapchain, for the same window. `take_device_lost` tells the game to reload what it
uploaded. `render` returns an error only if no new device can be made. Tests:
`device_lost_writes_report`, `a_loss_with_work_in_flight_names_the_running_passes` and
`a_new_device_after_loss_works` on lavapipe (`tests/lost.rs`); the breadcrumb split in
`lost.rs`; diagnostics' `attachments_round_trip_and_old_reports_still_read`; and the client's
`recreate_after_loss`. Not built: vendor crash dumps (a licence decision with the native backends,
P4), the `rhi.simulate_device_lost` agent command (engine-mcp), and reading `rhi.breadcrumbs`
(phase 4; the marks are always kept). The windowed recovery path is not tested on a real window. Decided in review (under Ollie's
delegation): the client rebuilds and the RHI never recovers in place; a device stays lost for its
whole life, every call after the loss returns `DeviceLost` or does nothing and never panics, and
waits return at once. Not built: a device epoch in handles, so an old handle is refused by a new
device; async recovery for the web; the studio's and headless sessions' reuse of
`recover_device`; capped blocking waits; retrying recovery with backoff. Tests added in review:
`a_panicking_poll_becomes_the_loss` and
`a_driver_loss_and_a_caught_poll_panic_report_on_a_real_device`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A1, with the protected `euc_rhi` change already approved (`reviews/rhi08-device-lost-review.md`:39 to :44); RHI-30 filed; record `reviews/done-sweep/RHI-08.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### RHI-09 Conformance suite to 300 tests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | done |

**Goal.** A conformance suite written against the public API only, so the native backends (P4) have a
target. Give the implementer only the API and the module spec, not the backend source.

**Tests.** About 300 tests in `tests/cts/` grouped by area, all running on the software driver.

**Done when.** `cargo test -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** Tests use only `pub` items; no test depends on `wgpu` behaviour the API does not promise.

**Built.** `tests/cts/` (the `cts` test target): 417 tests in 19 area files (instance and caps,
device, buffers, formats, textures, views and samplers, binding, pipelines, the `.mpso` disk cache,
commands, raster, barriers, queues, readback, timestamps, staging, lifetime, settings, sprites),
about 11 s on lavapipe. The suite was written from the public API's docs and signatures and this
module spec only, not the backend source; GPU tests return early without an adapter, and tests of
optional features check `DeviceCaps` first. Writing it, and its review, found seven places where the crate broke
its own docs, fixed here with a test each: `clear_buffer` and `copy_buffer` passed unaligned,
out-of-range, same-buffer or wrong-usage ranges to `wgpu`, which then dropped the whole submit
with its uploads (now each is checked, logged as `EncoderState` and skipped:
`bad_buffer_copies_are_skipped_and_the_rest_of_the_submit_runs`); `resolve_timestamps` from a
`first` not a multiple of 32 broke `wgpu`'s 256-byte resolve alignment (now it resolves through a
per-pool scratch and copies into place: `resolves_from_any_first_slot_land_in_place`; the
timings of `euc_post`, `euc_env_render`, `euc_vfx` and the pass timer's calibration slot resolve
from such slots); a `MemoryLocation::Readback` buffer could not be read back (now `read_buffer`
and `read_buffer_async` map it in place, rounded out to `wgpu`'s 8-byte map alignment:
`readback_memory_buffers_read_back`, `readback_memory_reads_at_any_four_byte_offset`; a dropped
`Readback` unmaps: `a_dropped_readback_leaves_the_buffer_usable`); `copy_buffer` within one
buffer, which `wgpu` refuses, is now refused as `EncoderState` (`copies_within_one_buffer_are_refused`);
`TextureData::to_u32` returned `None` for `R16Uint` (`r16_uint_reads_back_as_u32`); and
`RhiSettings::validate` documents its debug-on default against the file's `default: false`. Left
as it is: a second destroy logs `InvalidHandle` for buffers and textures but nothing for the
other handle kinds, which the API does not promise either way (RHI-24). Findings:
`modules/rendering/reviews/rhi09.md`. Untested because unpromised: exact
messages and error counts, a destroyed buffer's `buffer_desc`, colour formats' `storage_capable`,
pass order across submits, `frame_us` rounding, sprite vertex layout, and the swapchain beyond
`SwapchainDesc` (it needs a window). Lavapipe has every optional cap, so no test returns early
here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/conformance-ruling-1.md` C9 to C12, with the `euc_rhi` sign-off (delegated) for RHI-09's own paths (not `start_readback`'s pre-existing add or the in-place read hazards, filed as RHI-27); conformance record `reviews/done-sweep/RHI-09.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### The Vulkan backend, split (was RHI-10)

RHI-10 (P4, XL, depends on RHI-09) was split on 2026-11-30 into four packages, in order:
RHI-10a (instance, device, queues and fences, and the conformance suite's backend target),
RHI-10b (TLSF heaps, buffers and textures, aliasing), RHI-10c (persistently mapped staging,
ReBAR uploads and copies) and RHI-10d (readback and the rest of the buffer and texture suite).
RHI-11 now depends on RHI-10d. The outline's scope is covered by the four: `euc_rhi_vulkan` over
`ash`; instance, device, queue families; TLSF heaps with aliasing; persistently mapped staging
behind `StagingRing` (same serial rule) and ReBAR `DeviceUpload` writes; a reviewed `unsafe`
allowance with a `SAFETY` comment on every block; and `tests/cts/` (RHI-09) as the target, its
`wgpu`-only tests (`wgpu_class_backends_report_tier_t0_at_most`,
`dedicated_memory_is_zero_on_wgpu`, and the `wgpu` interop tests in `commands.rs` when that
area joins) gated by backend.

### RHI-10a Vulkan instance, device and queues, and the CTS backend target

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-09 | done |

**Goal.** A new crate, `euc_rhi_vulkan`, opens Vulkan through `ash`, lists the adapters it can
use with the `DeviceCaps` a Vulkan 1.3 device reports, and makes a device whose graphics, async
compute and copy queues sit on the adapter's queue families, with one device timeline of
submission serials, timeline fences, command lists in pooled command buffers, the validation log
and device loss, all in the shape of `euc_rhi`'s API. The conformance suite's instance, device
and queue files run on it unchanged. Nothing in the engine uses it yet: `wgpu` stays the backend
every game runs on.

**Read first.** Module spec: Architecture (backends under the API crate), Resource model,
Synchronisation, "Task slicing" step 8, the eight invariants, "Human review required". RHI-09's
Built paragraph above; `tests/cts/` (`util.rs`, `instance.rs`, `device.rs`, `queues.rs`);
`euc_rhi/src/queue.rs` (`Fence`, `Queue::submit` and its ordering rules), `src/device.rs`
(`Instance`, `best_adapter`, `end_frame`, `set_max_frames_in_flight`), `src/caps.rs`,
`src/validation.rs`. README §7.3 (`unsafe` policy). The Vulkan 1.3 spec chapters on queues,
timeline semaphores (`VkSemaphoreTypeCreateInfo`, `vkQueueSubmit2`, `vkWaitSemaphores`) and
"Lost Device".

**Change.**
- `engine/crates/rendering/euc_rhi_vulkan` (new, L2, client side, ships): `src/instance.rs`,
  `src/caps.rs`, `src/device.rs`, `src/queue.rs`, `src/command.rs`, `src/log.rs`;
  `tests/cts/` (the suite's target on this backend) and `tests/vulkan.rs`.
- `engine/Cargo.toml`: the member, `euc_rhi_vulkan`, and `ash = "0.38"` (MIT OR Apache-2.0; the
  minor line `wgpu` 30 already builds on, so `Cargo.lock` gains no crate).
- `engine/layers.ron` (protected): `euc_rhi_vulkan` at L2 and the peer edge
  `("euc_rhi_vulkan", "euc_rhi")`.
- `euc_rhi/tests/cts/`: a `target` module the area files take their API from, with the
  `wgpu_only!` and `needs!(areas; ...)` gates; `instance.rs`, `device.rs` and `queues.rs` use it.
  No `euc_rhi` source changes.

**API.**

```rust
// euc_rhi_vulkan; descriptions, caps and errors are euc_rhi's.
pub const MIN_API_VERSION: u32;                 // Vulkan 1.3
pub const VALIDATION_LAYER: &CStr;              // VK_LAYER_KHRONOS_validation
pub fn probe() -> Vec<euc_rhi::AdapterInfo>;

pub struct Instance;
impl Instance {
    pub fn new(desc: &InstanceDesc) -> Result<Instance, RhiError>;   // no loader: no adapters
    pub fn adapters(&self) -> Vec<AdapterInfo>;
    pub fn best_adapter(&self) -> Option<AdapterId>;
    pub fn memory_heaps(&self, adapter: AdapterId) -> Option<Vec<MemoryHeap>>;
    pub fn validation_layer(&self) -> bool;
    pub fn create_device(&self, adapter: AdapterId, desc: &DeviceDesc) -> Result<Device, RhiError>;
}

#[derive(Clone)] pub struct Device;
impl Device {
    pub fn label(&self) -> &str; pub fn info(&self) -> &AdapterInfo; pub fn info_json(&self) -> String;
    pub fn caps(&self) -> &DeviceCaps; pub fn memory_heaps(&self) -> &[MemoryHeap];
    pub fn queue_plan(&self) -> &QueuePlan; pub fn validation_layer(&self) -> bool;
    pub fn queue(&self, kind: QueueKind) -> Queue;
    pub fn encoder(&self, kind: QueueKind) -> CommandEncoder;
    pub fn encoder_labeled(&self, kind: QueueKind, label: &str) -> CommandEncoder;
    pub fn submit_with(&self, label: &str, record: impl FnOnce(&mut CommandEncoder)) -> u64;
    pub fn create_fence(&self, initial: u64) -> Result<Fence, RhiError>;
    pub fn submitted_serial(&self) -> u64; pub fn completed_serial(&self) -> u64;
    pub fn poll(&self); pub fn wait_idle(&self) -> Result<(), RhiError>; pub fn end_frame(&self, frame: u64);
    pub fn set_max_frames_in_flight(&self, frames: u8); pub fn max_frames_in_flight(&self) -> u8;
    pub fn set_validation(&self, on: bool); pub fn validation_enabled(&self) -> bool;
    pub fn take_validation_errors(&self) -> Vec<RhiValidationError>; pub fn validation_error_count(&self) -> u64;
    pub fn is_lost(&self) -> bool; pub fn simulate_loss(&self, reason: &str);
    pub fn command_pools(&self) -> (usize, usize);          // (in flight, free)
}
pub struct Queue;      // kind(), submit(lists, waits, signals) -> Result<u64, RhiError>
pub struct Fence;      // signalled_value(), completed_value(), wait(value, timeout)
pub struct CommandEncoder;  // device(), queue(), stats(), finish() -> CommandList
pub struct CommandList;     // queue(), stats()
pub struct MemoryHeap { pub size: u64, pub device_local: bool }
pub struct QueueFamily { pub graphics: bool, pub compute: bool, pub transfer: bool, pub count: u32 }
pub struct QueueSlot { pub family: u32, pub index: u32 }
pub struct QueuePlan { pub queues: Vec<QueueSlot>, pub graphics: usize, pub compute: usize, pub copy: usize }
pub fn plan_queues(families: &[QueueFamily]) -> Option<QueuePlan>;
```

**Steps.**
1. The crate, its manifest (the `unsafe` allowance in `[lints.rust]`, `undocumented_unsafe_blocks`
   denied) and the layer entry.
2. The instance: `ash::Entry::load`, the validation layer and `VK_EXT_debug_utils` when asked for
   and installed, errors routed to each live device's log, portability enumeration where offered.
3. Adapters: Vulkan 1.3 with timeline semaphores, `synchronization2` and dynamic rendering, and a
   graphics-and-compute family, or not listed; `DeviceCaps` from properties, features and format
   properties; memory heaps; the queue plan.
4. The device: one queue per planned slot, a timeline semaphore per queue, the optional features
   the caps report.
5. The timeline: serials under one submit lock, `completed` from each queue's semaphore and
   pending serials, `wait_serial` on the newest pending serial per queue at or before the target.
6. Fences as timeline semaphores with `euc_rhi`'s rules; a fence dropped in flight is destroyed
   once its last submit completes.
7. Command lists in pooled command buffers, recycled by serial.
8. Loss: `VK_ERROR_DEVICE_LOST` from a submit, wait or counter read, or `simulate_loss`, freezes
   the timeline; every later call returns `DeviceLost` or does nothing.
9. The CTS `target` module and gates; the Vulkan test target including the three area files.

**Tests.** The suite's `instance.rs`, `device.rs` and `queues.rs` on this backend (44 tests;
tests of areas not built and of `wgpu`-only promises are dropped by the gates), and the same
files on `euc_rhi` unchanged (451 tests). `tests/vulkan.rs`: adapters are Vulkan and listed by
`wgpu` too, caps agree with `wgpu`'s device on the same adapter, memory heaps back
`dedicated_memory_bytes`, the queue plan names a queue per kind, fences chain work across every
queue, completed never passes submitted under three submitting threads, command pools recycle and
a dropped list gives its pool back, one frame in flight drains the queue, a fence dropped in
flight outlives its submit, a list for another kind is reported, another device's fence is
refused, a lost device refuses everything and never panics. Unit tests: the queue plan on six
family shapes, the validation log's cap and the layer sink. The Khronos layer checks every test
device when installed (it is here), and `no_errors` fails on its errors.

**Settings.** None. `rhi.backend` lists Vulkan at phase 4 and stays without `live: true`: nothing
reads it until `euc_rhi` can forward to a native backend.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- ci`.

**Review.** Every `unsafe` block's `SAFETY` comment names the Vulkan rule it relies on; nothing
outside `euc_rhi*` names a Vulkan type; the gates drop only tests of areas not built and of
`wgpu`-only promises.

**Built (review).** As above. `euc_rhi_vulkan` builds on every platform (the loader is opened at
run time, so a machine without Vulkan finds no adapter); on lavapipe the CTS target runs 44 tests,
`tests/vulkan.rs` 15 and the unit tests 9, with the validation layer on and clean.
Provisional on: RHI-09 (done).
Choices:
- **The backend speaks `euc_rhi`'s types, from a crate below it in use.** `euc_rhi_vulkan`
  depends on `euc_rhi` for descriptions, caps, errors and validation kinds, so a caller sees one
  shape on either backend, and its own types have `euc_rhi`'s names and calls. `euc_rhi::Device`
  holds `wgpu` objects in 86 public calls; making it forward to a native backend now, when only
  device and queues exist, would put a backend check in every call for no caller. The
  forwarding (a backend enum in `euc_rhi`'s types, or a backend trait the API crate defines and
  the native crates implement) is decided when memory and copies exist (RHI-10c or RHI-12),
  with `rhi.backend` going live then.
- **The suite reaches the backend through a `target` module, not a copy.** The area files take
  their API from `crate::target`; `euc_rhi`'s is `pub use euc_rhi::*`, the Vulkan target names
  this crate's types and includes the files by path. `wgpu_only!` and `needs!(areas; ...)` keep
  every test on `euc_rhi` and drop, on Vulkan, the `wgpu`-only ones and those of areas not built
  (`memory`, `staging`, `readback`, `commands`, `pipelines`); each later slice turns its arm on.
  The suite's text stays one file per area, and a native backend cannot pass by editing a copy.
- **Vulkan 1.3 is the floor.** Timeline semaphores, `synchronization2`, dynamic rendering and
  `maintenance4` are core there, and the later slices need all four; adapters below it (old
  mobile drivers) keep `wgpu`. Lavapipe and every desktop driver since 2022 are 1.3.
- **One device timeline over a timeline semaphore per queue.** Every submit takes the next serial
  of one counter under one lock and signals it on its queue's semaphore, so serials keep
  `euc_rhi`'s meaning (rise across queue kinds, `completed` covers every serial before it) and
  each semaphore's values rise. The lock serialises submits; RHI-11 can take it per queue once the
  render graph submits from several threads.
- **Queue kinds map onto families.** Graphics takes the first graphics-and-compute family; async
  compute a compute-only family, else a second graphics queue, else shares graphics; copy a
  transfer-only family, else a spare compute queue, else a spare graphics queue, else shares async
  compute. `caps.async_compute` is true only when async compute has its own queue. A list recorded
  for one kind and submitted to another runs when both share a family (as on `wgpu`, with the same
  `EncoderState` report) and is dropped otherwise, since Vulkan cannot run it there.
- **Caps report what this backend does.** Mesh shaders, ray tracing and vendor latency stay off
  and the tier T0 until RHI-14 and RHI-16 build them, though the hardware may have them; limits are
  the driver's (above `wgpu`'s where `wgpu` holds them down). `dedicated_memory_bytes` is the sum of
  device-local heaps on discrete and virtual adapters and 0 on integrated and CPU ones, whose
  memory is the system's; `memory_heaps` gives the heaps themselves.
- **Fences are timeline semaphores** with `euc_rhi`'s rules checked under the submit lock: a wait
  on a value no submit promised, or a signal that does not raise its fence, refuses the submit
  before anything reaches Vulkan, so no queue waits on a signal never submitted.
- **One command pool per list, recycled by serial.** Recording needs no lock, any thread records,
  and a pool is reset whole when its submit completes or its list is dropped; at most 64 free
  pools are kept.
- **The validation layer is used when installed, never required**, through
  `InstanceDesc::api_validation`; the test targets ask for it. Its errors go to every live
  device's log of that instance as `ValidationKind::Backend` (the callback names no device).
- **`simulate_loss` changes only this backend's view**: Vulkan cannot lose a device on request.
Still open:
- Where `euc_rhi::Device` forwards to native backends, and when `rhi.backend` goes live
  (RHI-10c or RHI-12).
- Debug names on Vulkan objects from labels (`vkSetDebugUtilsObjectNameEXT`), for captures.
- Submits from several threads at once without the one submit lock (RHI-11).
- A real loss on a real driver (lavapipe cannot lose a device).
- The `unsafe` allowance and the `layers.ron` entry (L2) with the peer edge are approved
  (architect, delegated, 2026-12-08, `reviews/p4-pr895-retro-review.md`); the lavapipe tests
  under the Khronos layer stand in for §7.3's Miri test, and BUILD-40 makes the gate run the
  layer.
- Hold lifted (`reviews/rhi-reconciled-ruling.md`): RHI-37 is done with it, and keeps timeline wait and signal values within
  `maxTimelineSemaphoreValueDifference` (`reviews/done-sweep/batch38-ruling-a.md`).
- Carried to VER-23: the queue plan and the timeline on a discrete GPU with dedicated compute and
  transfer families.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rhi-reconciled-ruling.md`. The hold is lifted with RHI-37. The discrete-GPU run is on VER-23. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### RHI-10b Vulkan memory: TLSF heaps, buffers, textures and aliasing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-10a | done |

**Goal.** Buffers and textures on the Vulkan backend, in memory the backend carves itself: a TLSF
sub-allocator over 256 MiB blocks per memory type, dedicated allocations for render targets of
32 MiB and up and wherever the driver prefers one, placed resources in an aliasing heap with the
RHI validating that aliased resources are never live at once, deferred destruction by serial, the
memory report, and the driver's budget per heap class.

**Read first.** Module spec: Resource model (memory, budgets), "What to build" item 5 (GPU memory
manager), Memory layout and hot path rules, RHI-D3 and RHI-D10, invariant 2. RHI-10a's Built
paragraph. `euc_rhi/src/device.rs` (`create_buffer`, `create_texture`, `destroy_*`,
`memory_report`, `RhiMemoryReport`, `buffer_desc`, `texture_desc`), `src/handle.rs` (generational
handles), `src/types.rs` (`BufferDesc`, `TextureDesc`, `MemoryLocation`, `Format`); the CTS's
`buffers.rs`, `textures.rs`, `lifetime.rs`, `views_samplers.rs`. Memory module spec
(`MemoryPressure`, `MemTag::Gpu*`). The Vulkan spec's memory chapter, `VK_EXT_memory_budget`,
`VkMemoryDedicatedRequirements`, and the aliasing rules in "Memory Aliasing".

**Change.** `euc_rhi_vulkan`: `src/tlsf.rs` (the allocator, no Vulkan in it), `src/memory.rs`
(blocks per memory type, dedicated allocations, budgets), `src/resources.rs` (buffer and texture
pools of generational handles, deferred destruction), `src/alias.rs` (the aliasing heap and its
checks); the CTS target's `memory` arm. `euc_rhi`: the placed-resource calls in the shared API
(on `wgpu` a placed resource is a dedicated one and the aliasing checks still run), so both
backends share them, and their CTS file. `layers.ron` unchanged.

**API.**

```rust
// Both backends (euc_rhi's shape):
impl Device {
    pub fn create_buffer(&self, desc: &BufferDesc) -> Result<Buffer, RhiError>;
    pub fn create_texture(&self, desc: &TextureDesc) -> Result<Texture, RhiError>;
    pub fn destroy_buffer(&self, buffer: Buffer); pub fn destroy_texture(&self, texture: Texture);
    pub fn buffer_desc(&self, buffer: Buffer) -> Option<BufferDesc>;
    pub fn texture_desc(&self, texture: Texture) -> Option<TextureDesc>;
    pub fn memory_report(&self) -> RhiMemoryReport;
    pub fn memory_budget(&self) -> Vec<RhiMemoryBudget>;       // per heap class
    pub fn create_transient_heap(&self, bytes: u64) -> Result<TransientHeap, RhiError>;
    pub fn place_texture(&self, heap: TransientHeap, offset: u64, desc: &TextureDesc) -> Result<Texture, RhiError>;
    pub fn place_buffer(&self, heap: TransientHeap, offset: u64, desc: &BufferDesc) -> Result<Buffer, RhiError>;
}
pub struct RhiMemoryBudget { pub class: HeapClass, pub budget: u64, pub used: u64, pub fragmentation: f32 }
// euc_rhi_vulkan internals:
pub(crate) struct Tlsf;   // alloc(size, align) -> Option<Allocation>, free(Allocation), O(1) both
```

**Steps.**
1. TLSF: first and second level bitmaps, block split and merge, alignment by padding; property
   tests against a reference allocator (no overlap, every byte freed, fragmentation bounded).
2. Memory types per `MemoryLocation` (device-local; upload: host-visible coherent; readback:
   host-visible cached; ReBAR: device-local host-visible in a heap over 256 MiB, else upload), a
   256 MiB block list per type, dedicated allocations by size and `prefersDedicatedAllocation`.
3. Buffers and textures with generational handles; destruction queued with the current serial and
   freed when it completes (invariant 2); `memory_report`.
4. Budgets from `VK_EXT_memory_budget` where offered (heap sizes otherwise), read each frame,
   with `MemoryPressure` raised through memory's channel (tags `MemTag::Gpu*`).
5. The aliasing heap: placed resources at caller-chosen offsets; the RHI checks that two placed
   resources whose ranges overlap are never used in one submit without an aliasing barrier between
   them, and logs `RhiValidationError` otherwise.
6. The CTS target's `memory` arm on; the placed-resource tests on both backends.

**Tests.** The CTS's memory tests on Vulkan that need no staging or readback (creation,
descriptions, size and usage checks, double destroy, deferred destruction); `tlsf` unit and
property tests; a 10,000-allocation churn test whose fragmentation stays under the bound;
`dedicated_for_large_render_targets`; `aliased_resources_live_at_once_are_reported`;
`destroyed_memory_is_reused_only_after_its_serial_completes`; the budget is non-zero and moves
with allocations on lavapipe. Validation layer clean.

**Settings.** None new; `rhi.backend` stays without `live: true`.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** The allocator (a person reviews it: module spec, "Human review required"); every
`unsafe` block; that freed memory is never reused before its serial completes.

**Built (review).** As above, with the changes the choices below name. `euc_rhi_vulkan` gains
`src/tlsf.rs`, `src/memory.rs`, `src/resources.rs` and `src/pool.rs`, and
`CommandEncoder::barriers`; `euc_rhi` gains `src/placed.rs` (`TransientHeap`, `Placed`,
`Placement`, `AliasEvent`, `AliasTracker`, `RhiMemoryBudget`, `check_placement`,
`PLACEMENT_ALIGNMENT`), the same placed-resource calls on its `wgpu` device, a public
`from_raw` on every handle type, and `ValidationKind::Aliasing` (code 10). On lavapipe with the
Khronos layer on and clean: the Vulkan CTS target runs 67 tests (44 before), `tests/vulkan.rs` 21
(15 before), the unit tests 22; `euc_rhi`'s CTS 462 (451 before) and its unit tests 85.
Provisional on: RHI-10a (done).
Choices:
- **One set of handle types.** The Vulkan backend hands out `euc_rhi`'s `Buffer`, `Texture` and
  `TransientHeap` (made with the new `from_raw`) from its own generational pools, so a handle
  means the same on either backend and the forwarding RHI-10a left open needs no translation
  table. A made-up handle fails lookup like a stale one.
- **The aliasing check lives in `euc_rhi` and both backends run it.** `AliasTracker` holds each
  placed resource's heap range; encoders note uses (barriers naming the resource, render pass
  attachments, copies, clears, `update_buffer`, reads) and `Barrier::Aliasing` while the device
  has placed resources and `rhi.validate` is on, and each submit checks its lists' notes in
  order: two overlapping resources used with no aliasing barrier making the later one active is
  one `Aliasing` error, and the submit still runs. Separate submits start with nothing live.
  Bind-group uses are not noted yet (a bind group's buffers and views would need resolving per
  set): the render graph records a barrier before every transient's use, which is noted.
- **`Barrier::Aliasing` takes `Placed`** (a buffer or a texture), not only textures, since the
  render graph places transient buffers too; the renderer's one constructor and the CTS's one
  use changed with it.
- **`wgpu` places nothing.** A placed resource there is a dedicated one, checked against the
  heap's bounds at `PLACEMENT_ALIGNMENT` (64 KiB, D3D12's default) and by the same aliasing rule,
  so a renderer that passes on `wgpu` passes where memory is shared. `buffer_placement` and
  `texture_placement` give the size and alignment to plan offsets with: the driver's
  (`vkGetDevice*MemoryRequirements`, no object made) on Vulkan.
- **TLSF in 256-byte units** with 32 second-level lists per power of two, alignment by padding
  (the cut front goes back as a free block), and the free block's neighbours merged on free.
  Blocks are kept apart for buffers and for optimally tiled images, so `bufferImageGranularity`
  never applies inside a block.
- **Blocks grow.** A heap of 1 GiB or more takes 256 MiB blocks (the module spec), a smaller one
  an eighth of itself; a type's first block is an eighth of that and each new one doubles, so a
  small game (or a test device) does not reserve 256 MiB at once. One empty block per type is
  kept for the next allocation, the rest are given back.
- **Dedicated memory** for render targets (colour or depth) of 32 MiB and up, anything over half
  a block, and wherever `VkMemoryDedicatedRequirements` prefers or requires it; a transient heap
  is one dedicated allocation of device-local memory.
- **Memory types by location**, each a list of preferences tried in order, the next taken on
  out-of-memory: device-local not host-visible; upload host-visible coherent not device-local
  (so the 256 MiB BAR window stays free); readback host-visible cached; `DeviceUpload`
  device-local host-visible in a heap over 256 MiB (ReBAR or unified memory), **else plain
  device-local memory** written through staging (the WP said "else upload"; device-local keeps
  `euc_rhi`'s meaning, "same as `DeviceLocal`" where the CPU cannot write it, and keeps GPU reads
  off the PCIe bus). Placed buffers must be device-local.
- **Budgets.** `memory_budget` gives one entry per heap class, over the heap of the type that
  class prefers (on unified memory, the same heap three times): `budget` is the driver's
  (`VK_EXT_memory_budget`, enabled when offered) or the heap's size, `used` the memory this
  device took from the driver there, and `fragmentation` 1 minus the largest free range over the
  free bytes of that heap's blocks. `used` is not the driver's usage: lavapipe reports the
  system's there and never moves it. On `wgpu` the device-local budget is the adapter's
  dedicated memory, the host classes' 0 (unknown), and `used` the sizes in its tables.
- **Destruction** retires the handle at once and frees the Vulkan object and its memory in
  `collect_garbage` (from `poll`, `end_frame`, `wait_idle`) once the serial current at the
  destroy has completed; a heap with resources still placed in it is not destroyed (logged as
  `Aliasing`). `memory_report` counts as `euc_rhi` does (a buffer's size, a texture's
  `size_bytes`); `memory_stats` gives the blocks and dedicated allocations.
- **`CommandEncoder::barriers` on Vulkan** checks handles, notes placed resources and records one
  full memory barrier per call (every stage's writes visible to every later stage) until RHI-11
  issues the render graph's barriers precisely; image layouts are not tracked yet.
- **Textures are checked against the adapter** (`vkGetPhysicalDeviceImageFormatProperties`) for
  format, usage, flags, samples, layers, mips and extent, with Vulkan's cube (square) and
  multisample (2D, one mip) rules, so an unsupported combination is a
  `Validation(Unsupported)` error, not a driver error; `Depth24PlusStencil8` is D24S8 where the
  adapter can render to it, D32S8 otherwise.
- **The CTS's buffer, texture and lifetime files run on Vulkan**, with each test needing another
  area wrapped in `needs!` (the areas a test needs were read from the calls it makes, its
  helpers' included) and the `GpuResources` tests in `wgpu_only!`; the Vulkan target keeps the
  items that need only `memory`. A new area file, `memory.rs`, holds the placed-resource and
  budget tests both backends run.
Still open:
- GPU memory pressure: the budget is published but nothing raises `MemoryPressure` from it yet;
  that needs `MemTag::Gpu*` tags in `euc_memory` beside `GpuStaging` (the memory spec's owner
  decides them) and a frame hook once a native device runs frames.
- Bind-group uses in the aliasing check (above).
- Debug names on Vulkan buffers, images and memory (RHI-10a's open item).
- Defragmentation: blocks are not compacted; a long session's worst case is bounded by TLSF's
  classes and the one-empty-block rule, not by moving resources.
- Person check, met (architect, delegated: Decision Maker, Opus 5.5;
  `reviews/rhi37-rhi10b-rhi10c-safety-ruling.md`): the TLSF allocator (module spec, "Human review
  required"): `src/tlsf.rs` and its property and churn tests (10,000 allocations at about 70% full: the fragmentation metric peaks
  near 0.70 and a 16 MiB range is always free).
- Person check: every new `unsafe` block in `euc_rhi_vulkan` (`memory.rs`, `resources.rs`,
  `command.rs`, `caps.rs`), each with its `SAFETY` comment; the crate's allowance is unchanged.
  The same read did not sign off `memory.rs` and `resources.rs`; its findings are fixed (next
  item). The re-read of `0984c6a`
  signed them off, `command.rs` and `caps.rs` included (architect, delegated: Decision Maker, Opus 5.5;
  `reviews/rhi37-rhi10b-rhi10c-reread.md`), on condition that the full `xtask ci` passes at the
  merged head with the Khronos layer clean.
  That check passed on 2026-12-23: the merge batch `73a1cd775`, whose tree is `main`'s at
  `b7a0eda`, with layer 1.4.304 and no message from it
  (`merge-gates/2026-12-23-batch-73a1cd775/`), and the graphics crates again with 1.3.275 at the
  merge, `670f9de`.
  A later read (`reviews/rhi10d-reread-2.md`, G1) found a hole in H2's fix, a heap freed while a
  resource placed in it was halfway destroyed; fixed with RHI-10d.
- Fixed after a second review (`reviews/rhi-reconciled-ruling.md`, Decision Maker, Opus 5.6, which
  held this package for them), each as it asks and with a test that fails without it: a buffer size
  near `u64::MAX` is refused with `OutOfMemory`, on both backends, instead of wrapping to 0 (R1,
  `a_buffer_size_near_the_largest_number_is_refused`); AMD's device-coherent memory types, which need
  a feature the device does not turn on, are never chosen (R2,
  `device_coherent_types_are_never_chosen`).
- Fixed after that read, each with a test that fails without the fix: a list naming a buffer or
  texture destroyed since it was recorded is refused at submit (`InvalidHandle`, nothing
  submitted), and a list keeps the memory of what it names until it is dropped (H1; since RHI-12b only
  a placed resource is refused); a heap, and
  anything a pending upload still writes, is freed only after the submit that carries the upload
  (H2); placing in a heap and destroying it exclude each other (M1); an allocation larger than its
  heap or past `maxMemoryAllocationCount` is refused before the driver sees it (M2); multisampled
  `STORAGE` textures are refused (L1); `MappedPtr::add` is `unsafe` (L2); `Tlsf::free` checks a
  stale allocation in release builds too (L3).
- Person check, met (delegated; the Done paragraph): that freed memory is never reused before its serial completes
  (`destroyed_memory_is_reused_only_after_its_serial_completes`, `a_collect_frees_only_serials_that_completed`).
- Person check, met (architect, delegated, sweep-all-e-ruling.md): `Barrier::Aliasing` takes `Placed`, and `ValidationKind::Aliasing` is stable code 10; the `euc_rhi` side of #900 is signed off there. The `euc_rhi_vulkan` code waits on its own retro review.
- Person check: the memory types, block sizes and dedicated rules on a discrete GPU with a BAR
  window and with ReBAR (lavapipe has one host-visible device-local type).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-24): `reviews/rhi-reconciled-ruling.md`: R1 and R2 are fixed as written, checked in `reviews/rhi-r5-ruling.md`. The discrete-GPU run is on VER-23. Base: main `142ea5fe1`, which passed the full `xtask ci` as `0acf5ab3b` (same tree, `08375a092`; layer 1.3.275 on, no message from it). Every dependency is `done`.

### RHI-10c Vulkan staging, ReBAR uploads and copies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-10b | done |

**Goal.** Uploads on the Vulkan backend through the same `StagingRing` contract as `wgpu`'s
(RHI-06's serial rule), over persistently mapped chunks that are never unmapped, so nothing maps or
unmaps per frame; `MemoryLocation::DeviceUpload` buffers written in place where the adapter has
ReBAR; and the copy commands staging needs (`copy_buffer`, `copy_buffer_to_texture`,
`clear_buffer`, `update_buffer`, `copy_from_staging`, `copy_staging_to_texture`), with barriers
between a copy and its readers recorded by the backend only where `euc_rhi`'s promise needs them
until RHI-11 issues the render graph's.

**Read first.** Module spec: Upload staging ring (both lists), Resource model, invariants 2, 4
and 6. RHI-06's and RHI-28's Built paragraphs; `euc_rhi/src/staging.rs` (the ring's states and
its public calls), `src/command.rs` (the copy calls and their checks); the CTS's `staging.rs`,
`buffers.rs`, `textures.rs`. RHI-10b's memory types.

**Change.** `euc_rhi_vulkan`: `src/staging.rs` (the ring on mapped upload memory), the copy calls
in `src/command.rs`, `write_buffer`, `write_buffer_with`, `write_texture`, `create_buffer_init`,
`create_texture_with_levels`, `flush_uploads`; the CTS target's `staging` arm. Where the ring's
shared logic (chunk states, serial tags, pinning, stats) can move out of `euc_rhi`'s `wgpu` code
into a backend-neutral core both backends use, it moves, with `euc_rhi`'s tests unchanged.

**API.** `euc_rhi`'s: `Device::staging() -> &StagingRing`, `write_buffer`, `write_buffer_with`,
`write_texture`, `create_buffer_init`, `create_texture_with_levels`, `flush_uploads`;
`CommandEncoder::{copy_buffer, copy_buffer_to_texture, clear_buffer, update_buffer,
copy_from_staging, copy_staging_to_texture}`; `StagingStats`, `StagingEvent`, and the
`staging_bytes` rows of `RhiMemoryReport`. `DeviceCaps` gains nothing: whether a `DeviceUpload`
write went in place is in `StagingStats` (`direct_writes`).

**Steps.**
1. Chunks in upload memory, mapped once at creation and unmapped only when destroyed; the ring's
   states and serial rule as RHI-06 (closing at each submit, pinned chunks tagged at `end_frame`,
   retire at `completed`), with the map and unmap steps gone.
2. Device-path uploads recorded in the pending list that runs first in the next submit; in-stream
   slices copied where recorded.
3. `DeviceUpload` buffers in ReBAR memory written in place by `write_buffer` when no submit in
   flight reads the range (else through staging), counted in `StagingStats`.
4. The copy commands with `euc_rhi`'s checks (alignment, ranges, usage, same buffer), logged and
   skipped as there.
5. The CTS target's `staging` arm on.

**Tests.** The CTS's `staging.rs` and the upload tests of `buffers.rs` and `textures.rs` that
need no readback, on Vulkan; `chunks_stay_mapped_for_their_life`; `rebar_writes_land_in_place`
(skips without ReBAR; lavapipe's memory is all host-visible, so it runs there);
`a_write_to_a_range_in_flight_goes_through_staging`. Validation layer clean.

**Settings.** `rhi.staging_ring_mb` is read by this backend as by `wgpu` (already `live: true`).

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** The ring's serial rule matches RHI-06's; no chunk is reused before its serial
completes; every `unsafe` block.

**Built (review).** As above, with the changes the choices below name. `euc_rhi` gains a public
`staging_core` module (the ring's chunk model, `StagingCore`, moved out of the `wgpu` glue with
its unit tests, `TexelLayout`, `check_texture_upload`, the fill rules, and slice constructors
for a backend's ring) and `StagingStats::direct_writes` (0 on `wgpu`); its behaviour is
unchanged. `euc_rhi_vulkan` gains `src/staging.rs` (`StagingRing`), `src/uploads.rs` (the
`Device` upload calls), `src/copy.rs` (the copy commands and the pending list's recording),
persistent mapping in `memory.rs`, last-use serials on buffers, and the submit hooks in
`queue.rs`. On lavapipe with the Khronos layer on and clean: the Vulkan CTS target runs 91 tests
(67 before; the staging file joins), the unit tests 30 (22 before), `tests/vulkan.rs` 21;
`euc_rhi`'s CTS 462 and its unit tests 87.
Provisional on: RHI-10b, RHI-10a (both done).
Choices:
- **One chunk model for both backends.** `StagingCore` (placement, closing at each submit,
  pinned chunks tagged at `end_frame`, retire at `completed`, trim, stats and events) moved from
  `euc_rhi/src/staging.rs` to `euc_rhi::staging_core` with its tests, unchanged; the `wgpu` ring
  and the Vulkan ring both drive it, so the serial rule is RHI-06's on either backend by
  construction. On Vulkan the "map again" step is a no-op: a chunk is marked writable as soon as
  it is tagged, and retires when its serial completes.
- **Chunks are buffers in mapped blocks.** RHI-10b's allocator now maps every host-visible block
  and dedicated allocation once, whole, when it is allocated, and never unmaps it
  (`vkFreeMemory` unmaps); a sub-allocation carries its host address. A staging chunk is a
  `TRANSFER_SRC` buffer sub-allocated from upload memory (host-visible coherent, not device-local
  where the adapter has such a type), so chunks share the upload blocks and nothing maps per
  frame (`chunks_stay_mapped_for_their_life` counts the `vkMapMemory` calls). The same mapping
  serves ReBAR buffers now and readback memory in RHI-10d. `StagingBacking` is always `Mapped`
  on Vulkan; a device asked for `WriteThrough` (a `wgpu` workaround) gets `Mapped`.
- **The pending list rides the next graphics-family submit.** Device-path uploads add a copy to
  the ring's pending list (raw handles, a pending destination's destruction waiting one more
  serial, as on `wgpu`); the next submit on a queue of the graphics family records the list into
  a command buffer of its own, first in its batch, between full memory barriers. A submit on
  another family (a dedicated copy queue) carries none of them, since resources are owned by the
  graphics family until RHI-11 moves ownership; `flush_uploads` submits them alone on graphics.
  A submit on another queue than the one that carried the newest uploads waits on that queue's
  timeline semaphore at their serial while they run, so uploads land before it as on one queue.
- **Images rest in `GENERAL`.** Each new texture's move from `UNDEFINED` to `GENERAL` rides the
  pending list, so it runs before any submit that could use the texture; copies into images use
  `GENERAL`, and `Barrier::Aliasing { after: texture }` moves a placed texture from `UNDEFINED`
  again (its bytes are another resource's). RHI-11 replaces this with tracked layouts; `GENERAL`
  is valid for every use RHI-10d and RHI-12 add before then.
- **Copies are fenced by full barriers.** A copy has a full memory barrier before it (unless one
  was just recorded) and its list ends with one, so a copy is ordered against everything before
  and after it, in its list and in earlier and later submits on the queue, which is what `wgpu`
  promises; RHI-11's precise barriers replace them.
- **The copy commands check what Vulkan would not.** `copy_buffer`, `clear_buffer`,
  `update_buffer`, `copy_from_staging` and `copy_staging_to_texture` make `euc_rhi`'s checks
  word for word; `copy_buffer_to_texture`, which `euc_rhi` leaves to `wgpu`'s validation, also
  checks the region (`check_texture_upload`), a 256-multiple row pitch holding a row, a 4- and
  block-aligned offset, the rows inside a `COPY_SRC` source, so nothing invalid reaches the
  driver. A compressed copy is whole blocks clamped to the mip's edge, as Vulkan asks. A bad
  copy is logged as `EncoderState` (`InvalidHandle` for a destroyed resource) and skipped.
- **In-place `DeviceUpload` writes.** `write_buffer` and `write_buffer_with` write a
  `DeviceUpload` buffer's mapped memory directly when its memory type is host-visible and
  coherent, no submit that has not completed uses it (each buffer keeps the newest serial whose
  copies, barriers or pending uploads touch it), and no staged upload into it waits; the check
  and the write hold the submit lock, so no submit can start between them. Otherwise the write
  is staged, so two writes to a range always land in order. `StagingStats::direct_writes` counts
  them. Uses through bind groups are not noted yet (none exist before RHI-12), and RHI-12 must
  note them.
- **RHI-10b's `DeviceUpload` fallback is kept.** Without ReBAR a `DeviceUpload` buffer is plain
  device-local memory written through the ring, not host-visible system memory written in place
  (the WP said "else upload"). With the ring in hand: a staged write costs one copy in a list the
  frame's other uploads already pay for, while host memory would put every GPU read of the
  buffer on the PCIe bus, which costs more for data read many times a frame (instance and
  constant buffers); it keeps `euc_rhi`'s promise ("same as `DeviceLocal`" where the CPU cannot
  write it) and the 256 MiB BAR window free for the driver. Note that a buffer rewritten every
  frame is usually still in flight, so even with ReBAR its writes are staged: a game that wants
  zero-copy per-frame data keeps one buffer per frame in flight.
- **The CTS's staging file runs on Vulkan**, with the six tests that read bytes back wrapped in
  `needs!(staging, readback; ...)` and the gauge test's `StagingStats` literal given
  `direct_writes`; the Vulkan target keeps `memory`, `staging` and `memory, staging` items, and
  its `device_on(WriteThrough)` gives `None`.
Still open:
- Texture upload contents are checked by the validation layer only: the CTS's texture upload
  tests read back, and joined in RHI-10d. Buffer copies and uploads are checked byte for byte by
  the unit tests, which read lavapipe's host-visible device memory directly.
- Ownership of exclusive resources between queue families (uploads are on the graphics family)
  and image layouts beyond `GENERAL` (RHI-11).
- The in-place read guards of RHI-27 (`writable`): they concern readback buffers (RHI-10d).
- Debug names on staging chunks (RHI-10a's open item).
- Person check, met (architect, delegated, sweep-all-e-ruling.md): the public `euc_rhi::staging_core` module (moved unchanged in logic) and `StagingStats::direct_writes`.
- Person check: every new `unsafe` block in `euc_rhi_vulkan` (`memory.rs` mapping and
  `MappedPtr`'s `Send`/`Sync`, `staging.rs`, `uploads.rs`, `copy.rs`, `command.rs`), each with
  its `SAFETY` comment; the crate's allowance is unchanged. Read (architect, delegated: Decision
  Maker, Opus 5.5; `reviews/rhi37-rhi10b-rhi10c-safety-ruling.md`) and not signed off; its findings
  are fixed (next item). The re-read of `0984c6a`
  signed them off, `command.rs` included (architect, delegated: Decision Maker, Opus 5.5;
  `reviews/rhi37-rhi10b-rhi10c-reread.md`), on condition that the full `xtask ci` passes at the
  merged head with the Khronos layer clean.
  That check passed on 2026-12-23: the merge batch `73a1cd775`, whose tree is `main`'s at
  `b7a0eda`, with layer 1.4.304 and no message from it
  (`merge-gates/2026-12-23-batch-73a1cd775/`), and the graphics crates again with 1.3.275 at the
  merge, `670f9de`.
  A later read (`reviews/rhi10d-reread.md`, F1) found that a buffer with a texture's raw handle
  could be written in place under its own upload; fixed with RHI-10d.
- Fixed after a second review (`reviews/rhi-reconciled-ruling.md`, Decision Maker, Opus 5.6, which
  held this package for them), each with a test that fails without it: a submit checks its staging
  slices' frame under the submit lock, so a frame that ends meanwhile cannot hand it a reused or
  destroyed chunk (R3, `a_submit_a_frame_end_overtakes_is_refused`); two pending uploads that touch
  the same bytes or texels have a barrier between them, and the layer's synchronisation checks are on
  in every test that asks for the layer (R4, done by RHI-11a,
  `uploads_over_each_other_land_in_order`); a chunk lives as long as an encoder or an unsubmitted list
  that names it (R5, `a_chunk_outlives_the_list_that_names_it`). Read and signed off (architect,
  delegated: Decision Maker, Opus 5.6; `reviews/rhi-r5-ruling.md`), on condition that the full
  `xtask ci` passes at the merged head with the layer clean. Its notes L1 to L4 and L6 are done: on a
  lost device nothing the lost batch may read is given up
  (`a_frame_end_after_a_loss_keeps_what_the_lost_batch_reads`). L5 is recorded: a chunk kept only by a
  list is in no statistic of the ring and not in `memory_report`.
- Fixed after that read: RHI-10b's H1; texture regions whose origin plus size overflows are
  refused in `euc_rhi::staging_core`, for both backends (M3); a list for a queue of another
  family than graphics logs `Unsupported` and skips texture copies until RHI-11 (M4). Threaded
  tests cover fills against a submit and in-place writes against a submit (L4:
  `uploads_from_many_threads_land_whole_while_another_submits`,
  `in_place_writes_never_tear_under_a_submit_that_reads_them`).
- Person check, met (delegated; the Done paragraph): that no chunk is reused before its serial completes (the shared `StagingCore`
  and its property test `staging_alloc_and_retire_hold_their_invariants`; on Vulkan
  `chunks_stay_mapped_for_their_life`), and that an in-place write never races a submit
  (`a_write_to_a_range_in_flight_goes_through_staging`, `a_write_after_a_staged_one_waits_for_it`).
- Person check: the uploads' queue-family rule and the cross-queue wait on a discrete GPU with
  dedicated compute and transfer families, and in-place writes on a GPU with ReBAR (lavapipe has
  one family and unified memory).

**From RHI-10b.** Memory blocks are not mapped: the ring's chunks need host-visible blocks mapped
once (`vkMapMemory` of the whole block, kept with the block) or chunks as dedicated allocations
of upload memory; `memory.rs` frees host-visible blocks with `vkFreeMemory`, which unmaps
implicitly. Images are created in `UNDEFINED` and no layout is tracked: `copy_buffer_to_texture`
needs a transition to `TRANSFER_DST_OPTIMAL` (and back to what readers expect) until RHI-11
tracks layouts. `CommandEncoder::barriers` records one full memory barrier; copies recorded
here should note their placed resources for the aliasing check, as `euc_rhi`'s do. A
`DeviceUpload` buffer is in ReBAR memory only where a device-local host-visible heap is over
256 MiB; elsewhere it is plain device-local memory and every write goes through staging.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-24): `reviews/rhi-reconciled-ruling.md`: R3 to R5 are fixed, and R5's read signed it off (`reviews/rhi-r5-ruling.md`). The discrete-GPU run is on VER-23. Base: main `142ea5fe1`, which passed the full `xtask ci` as `0acf5ab3b` (same tree, `08375a092`; layer 1.3.275 on, no message from it). Every dependency is `done`.

### RHI-10d Vulkan readback and the buffer and texture suite

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | RHI-10c | done |

**Goal.** Copies to the CPU on the Vulkan backend through the readback ring's contract (RHI-22,
RHI-26, RHI-27): pooled chunks in host-visible cached memory, persistently mapped, with `Readback`
and `TimestampReadback` futures woken from `poll`; so the CTS's buffer, texture, lifetime and
readback files run on Vulkan, as far as they need no passes or pipelines.

**Read first.** Module spec: the readback ring's list under "Upload staging ring". RHI-22's,
RHI-26's and RHI-27's Built paragraphs; `euc_rhi/src/readback.rs`; the CTS's `readback.rs`,
`buffers.rs`, `textures.rs`, `lifetime.rs`.

**Change.** `euc_rhi_vulkan`: `src/readback.rs`, `Device::{read_buffer, read_buffer_async,
read_texture}`, `CommandEncoder::read_buffer`; the CTS target's `readback` arm. Invalidating
non-coherent memory before a read (`vkInvalidateMappedMemoryRanges`) where the memory type is
not coherent.

**API.** `euc_rhi`'s: `Readback`, `ReadbackStats`, `Device::read_buffer`, `read_buffer_async`,
`read_texture`, `readback_stats`, `CommandEncoder::read_buffer`; `TextureData`.

**Steps.**
1. Chunks in readback memory, mapped for their life; the ring's serial rule with the mapping
   steps gone; futures woken from `poll`, `end_frame`, `wait_idle` and waits.
2. In-place reads of `MemoryLocation::Readback` buffers with RHI-27's guards.
3. The `readback` arm on; the buffer, texture and lifetime files on Vulkan.

**Tests.** The CTS's `readback.rs`, `buffers.rs`, `textures.rs` and `lifetime.rs` on Vulkan
except their pass and pipeline tests; `reads_of_non_coherent_memory_are_invalidated` (where the
adapter has such a type). Validation layer clean.

**Settings.** None.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** A read never sees bytes from before its copy completed; every `unsafe` block.

**From RHI-10b.** Readback memory prefers a host-visible cached coherent type, then cached, then
coherent; where the type chosen is not coherent, reads need `vkInvalidateMappedMemoryRanges`
over ranges aligned to `nonCoherentAtomSize` (sub-allocations are 256-byte aligned, which most
drivers' atom divides). The CTS's buffer, texture and lifetime files already run on Vulkan for
their memory-only tests; this slice turns on the `staging` and `readback` arms of the target.

**From RHI-10c.** Host-visible blocks and dedicated allocations are now mapped once for their
life (`MemAlloc::mapped`), so readback chunks need no map call; invalidate before reading where
the type is not coherent. Images rest in `GENERAL`, so `copy_texture_to_buffer` reads from
`GENERAL`. Copies get a full barrier before them (`CommandEncoder::begin_copy`) and a list that
copies ends with one; a read's copy follows the same rule. Turning on the `readback` arm brings
in the six staging tests wrapped in `needs!(staging, readback; ...)` and the texture upload tests
that read back, which check texture upload contents for the first time on Vulkan. Buffers keep a
last-use serial (`note_buffer_uses`); a read of a buffer should note it too.

**Built (review).** As above, with the changes the choices below name. `euc_rhi` gains a public
`readback_core` module (the ring's chunk model, `ReadbackCore`, its wakers, `check_buffer_read` and
`TextureRead`, moved out of the `wgpu` glue with their unit tests). `euc_rhi_vulkan` gains
`src/readback.rs` (the ring, in-place reads, `Readback`, `TextureReadback` and the `Device` read
calls), `src/mapped.rs` (a buffer mapped for its life, now a staging chunk's too),
`CommandEncoder::{read_buffer, copy_texture, copy_texture_to_buffer}` and the submit's reads in
`queue.rs`. On lavapipe with the Khronos layer (1.3.275) on and clean: the Vulkan CTS target runs
182 tests (91 before), the unit tests 73, `tests/vulkan.rs` 21; `euc_rhi`'s CTS 473 and its unit
tests 98. Forty-one deliberate breakages of the new code each fail a test.
Provisional on: RHI-10c, RHI-10b (both done).
Choices:
- **One chunk model for both backends**, as RHI-10c did for staging: `ReadbackCore` and the wakers
  moved from `euc_rhi/src/readback.rs` with their tests, and both rings drive them. On Vulkan the
  mapping steps are immediate: a chunk is always mapped, "mapped" means its serial completed and
  its bytes were invalidated, and "unmapped" is bookkeeping.
- **A device-path read's copy waits in a pending list** that the next submit on the graphics family
  records after the pending uploads and before the caller's lists.
- **A submit that carries uploads or reads is ordered against every queue** (the safety read, M1):
  it waits for the newest work of every other queue, and a later submit on another queue waits for
  it while it runs (`Timeline::queue_waits`). A read sees everything submitted before the call on
  any queue and nothing submitted after, and an upload never overtakes earlier work; the caller
  has no fence on that submit to order them with. It costs queues some overlap until RHI-11
  tracks which resources each queue uses.
- **The buffers a pending read copies from are marked as used** at its submit's serial (H1), so an
  in-place `DeviceUpload` write never lands under the copy. The pending lists of both rings are
  keyed by typed handles: a buffer and a texture may have the same raw handle, and the untyped
  keys hid a buffer's use behind such a texture, for RHI-10c's uploads too (the re-read's F1).
- **In-place reads copy nothing.** They wait for the work submitted so far and read the buffer's own
  memory. A claim pins the memory, so a buffer destroyed before the read is taken still gives its
  bytes. A command that writes a claimed buffer is logged and skipped, and a list recorded earlier
  that writes one is skipped at submit, alone (RHI-27's and RHI-38's rules).
- **Writes into readback memory end in a barrier to the host** (`HOST` stage, `HOST_READ`), which a
  completed timeline wait does not imply. Only lists that write such memory pay for it.
- **Invalidation is of whole atoms** (`nonCoherentAtomSize`), clamped to the end of a dedicated
  allocation, and happens when the read lands, once a chunk however many reads share it.
- **A refused submit fails its reads** with `RhiError::Readback` instead of leaving them pending; a
  lost device fails every read with `DeviceLost` and wakes its waker. An in-place read whose flush
  of a waiting upload is refused gives that error, not the buffer's old bytes (M3).
- **New images' first layout moves survive a refused submit** (L1, from RHI-10c): they go back in
  the pending list unless the image was destroyed since and no copy still names it (F4). A batch
  whose pending list could get no command buffer is refused whole.
- **1D textures have one row, and copy only to and from 1D textures** (M2), and a copy whose rows to
  an image do not fit Vulkan's 32-bit texel count, or whose row is over 2^31 - 1 bytes (F2), is
  refused: each reached the driver before.
- **A read of a multisampled texture is refused** on both backends with a validation
  error (`TextureRead::new`), before anything reaches the driver.
- **The CTS gets a `copies` area** for tests that need the copy commands and no passes, so those run
  on Vulkan now; the four texture tests that relied on `wgpu` clearing new textures write zeros
  first, since Vulkan does not clear.
Still open:
- `TimestampReadback` and the two CTS tests that read timestamps: the Vulkan backend has no
  timestamp pools or passes until RHI-11 and RHI-12. The shared core carries the rule already.
- `copy_texture` and `copy_texture_to_buffer` in a list for a queue outside the graphics family
  are skipped as RHI-10c's texture copies are, until RHI-11 moves ownership.
- Real non-coherent memory: lavapipe has only coherent types. A test pretends otherwise, so the
  Khronos layer checks the ranges, but nothing here shows stale bytes when the call is missing.
- Carried to VER-23: the CTS on a discrete GPU with dedicated compute and transfer families and the
  layer installed, for the cross-queue wait before a read, the host barrier and the cached
  readback memory.
- Reading on the graphics family what another family's queue wrote gives undefined bytes by the
  specification until RHI-11 moves ownership (resources are exclusive to a family).
- Read (architect, delegated: Decision Maker, Opus 5.6; `reviews/rhi10d-safety-ruling.md`) at
  `6870775`: `readback_core`, `readback.rs`, `mapped.rs`, `memory.rs`, `staging.rs` and the CTS
  changes signed off; `copy.rs`, `queue.rs` and `uploads.rs` held for H1 and M1 to M3, which are
  fixed as above, each with a test that fails without the fix. The re-read at `26db4ed`
  (`reviews/rhi10d-reread.md`) signed off M1, M3 and the wakers, accepted L1, and held the rest for
  F1 to F3; those and F4 to F6 are fixed and signed off at `35be623`
  (`reviews/rhi10d-reread-2.md`). That read found one more fault, from RHI-10b: a heap destroyed
  while another thread was halfway through destroying a resource placed in it could be freed under
  a copy still pending (G1). It is fixed as the read asked, with its test, which signs off RHI-10d
  with no further read, on condition that the full `xtask ci` passes at the merged head with the
  Khronos layer clean.
  That check passed on 2026-12-23: the merge batch `73a1cd775`, whose tree is `main`'s at
  `b7a0eda`, with layer 1.4.304 and no message from it
  (`merge-gates/2026-12-23-batch-73a1cd775/`), and the graphics crates again with 1.3.275 at the
  merge, `670f9de`.
- For RHI-11, from that re-read: a placed texture's first layout move runs at the front of the next
  graphics submit, before the caller's aliasing barrier, so on real hardware it may destroy bytes
  that submit still uses in the same memory. It must move to the aliasing barrier. RHI-11a moves it.
- Its own code is approved (delegated, `reviews/rhi-reconciled-ruling.md`); it is marked with
  RHI-10c.
- Person check, met (delegated; the Done paragraph): a read never sees bytes from before its copy completed
  (`an_in_place_read_lands_only_after_the_work_before_it`,
  `a_pending_read_runs_before_the_lists_of_the_submit_that_carries_it`,
  `reads_from_many_threads_each_see_their_own_writes`).
- Person check, met (delegated; the Done paragraph): every `unsafe` block in `readback.rs`, `mapped.rs`, `memory.rs`'s invalidate and
  the new copies in `copy.rs` and `queue.rs`, and the public `euc_rhi::readback_core` module.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-24): `reviews/rhi-reconciled-ruling.md` and `reviews/rhi10d-reread-2.md`: its code is approved, and RHI-10c is `done` with it. The discrete-GPU run is on VER-23. Base: main `142ea5fe1`, which passed the full `xtask ci` as `0acf5ab3b` (same tree, `08375a092`; layer 1.3.275 on, no message from it). Every dependency is `done`.

### The Vulkan backend's second half, split (was RHI-11 and RHI-12)

RHI-11 (P4, XL, barriers and async compute) and RHI-12 (P4, XL, bindless, pipelines and swapchain)
were split on 2026-12-23, against the code as RHI-10d left it, into nine packages. Where older text
says "RHI-11" or "RHI-12", this is who does it:

| Package | Takes | Can start after |
|---|---|---|
| RHI-11a | Image states, precise and split barriers, the aliasing barrier's layout move | RHI-10d |
| RHI-11b | Ownership between queue families, ordering per resource, texture copies on every queue | RHI-11a |
| RHI-12a | Shader modules, bind groups, compute pipelines and passes | RHI-11a |
| RHI-12b | Render pipelines, passes and draws | RHI-12a |
| RHI-12c | Timestamps, breadcrumbs, loss reports | RHI-12b |
| RHI-12d | The driver's pipeline cache on disk | RHI-12a |
| RHI-12e | The bindless heap | RHI-12a |
| RHI-12f | Swapchain and latency hooks | RHI-12b |
| RHI-12g | `euc_rhi::Device` over either backend, `rhi.backend` live | all of the above |

RHI-11b and RHI-12a can run side by side, and so can RHI-12b, RHI-12d and RHI-12e. The shortest way
to the P5 packages that wait on this backend (RHI-16 and what follows it) is RHI-11a, RHI-12a,
RHI-12e, RHI-12b, RHI-12f, RHI-11b, RHI-12c, RHI-12d, RHI-12g, then RHI-13. `wgpu` stays the backend
every game runs on until RHI-12g.

### RHI-11a Vulkan image states and precise barriers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-10d | done |

**Goal.** The barriers the render graph computes reach the driver as they are: each names its stages,
accesses and layouts, split barriers begin early and end late, and an image is in the layout its
state asks for, in place of one full memory barrier and `GENERAL` everywhere.

**Read first.** Module spec: Synchronisation, invariants, "Human review required". RHI-10b's,
RHI-10c's and RHI-10d's Choices; `euc_rhi/src/command.rs` (`Barrier`, `TextureState`, `SplitPhase`,
`barriers`, `texture_barrier`); `euc_rhi_vulkan/src/{command,copy,staging,resources}.rs`; the CTS's
`barriers.rs`.

**Change.** `euc_rhi_vulkan`: a mapping table from `AccessScope` and `TextureState` to stage, access
and layout; a layout per mip and layer kept per list, and across submits under the submit lock;
`CommandEncoder::barriers` and `tracked_state` with `euc_rhi`'s checks; the CTS target's `barriers`
area.

**Steps.**
1. The mapping table, as data, with a test that every state and access scope has a row.
2. Each list records the state it expects of each subresource first and leaves it in last; a submit
   puts a small list of layout moves in front where the image rests elsewhere.
3. `Global`, `Buffer` and `Texture` barriers issued through `vkCmdPipelineBarrier2`; split ones as
   `vkCmdSetEvent2` and `vkCmdWaitEvents2`, with events pooled by serial, or as one full barrier at
   the end where the two halves are in different lists.
4. Copies ask for the barrier they need instead of a full one each side. The staging and readback
   pending lists keep full barriers at their ends: their submit cannot know what came before.
5. A placed texture's first layout move goes with the caller's aliasing barrier, not at the front of
   the next submit, where it can destroy bytes still in use (`reviews/rhi10d-reread.md`, N2).

**Tests.** The CTS's `barriers.rs` except its pass tests; every pair of states on one image, contents
kept, with the layer's synchronisation validation on (`VkValidationFeaturesEXT`); a list recorded
before another that leaves the image elsewhere; a refused submit leaves the tracked layouts as they
were; an aliasing barrier while the overlapped resource is still read.

**Settings.** None.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment; the
mapping table, row by row, against the specification's synchronisation chapter (a person's check, as
RHI-13's is); that a refused or lost submit cannot leave a tracked layout the image is not in.

**Built (review).** `euc_rhi_vulkan` gains `src/barriers.rs`: the mapping table, the states, the
barriers and what copies ask for. `PoolEntry` holds the events of its list's split barriers,
`PhysQueue` the stages its family has, and the submit a list of layout moves ahead of each list that
needs one. The staging ring's first layout moves (`Pending::Init`) are gone: a new image is moved by
the first submit that uses it, as any other. `InstanceDesc::api_validation` turns on the layer's
synchronisation checks too, so every test that asks for the layer has them. On lavapipe with layer
1.3.275 and those checks on, clean: the Vulkan CTS target runs 204 tests (182 before), the unit tests
101, `tests/vulkan.rs` 21; `euc_rhi`'s CTS 474 and its unit tests 98. Nineteen deliberate breakages of
the new code each fail a test.
Provisional on: RHI-10d, RHI-10c, RHI-10b, RHI-10a (all done).
Choices:
- **States are tracked, not layouts.** Two states can share a layout (`GENERAL`), and a list that
  expects one of them still needs a barrier after the other.
- **A barrier's old layout is the one the list knows**, never the caller's word: a wrong `before` is a
  `BarrierMismatch` in the log and its scope joins the source, but the driver never sees it. A list's
  first use of a subresource takes `before` as what it needs, and the submit makes it so.
- **`before: Undefined` discards.** That is what `euc_rhi` says it means, and what lets a transient
  image skip a decompress; `wgpu` keeps the contents whatever the caller says. See Still open.
- **`NONE` as a scope is every use.** The render graph gives `NONE` as `before` when a buffer was
  read and never written in the frame, and it cannot see the frames before.
- **Copies still order themselves**, and move their images, where the caller recorded no barrier:
  uploads outside a render graph count on it, as `wgpu` does it for them. The module spec has the
  RHI infer nothing on native backends; that holds for passes, whose states come from the graph's
  barriers, and a copy the caller readied adds nothing.
- **Copies are told apart by the box around the bytes or texels touched**, a box for each buffer and
  subresource. Many uploads into one buffer in order need no barrier between them; scattered ones may
  get one they did not need. The pending uploads now have one between two that overlap, which they
  lacked: which of two writes to the same bytes landed last was up to the GPU.
- **A storage image is read in `GENERAL`**, not `SHADER_READ_ONLY_OPTIMAL`: a storage binding takes no
  other layout, and the graph names both kinds of read `ShaderRead`. An image without the usage a
  state's layout needs is in `GENERAL` too, with the mismatch logged.
- **`Present` is `GENERAL`** until RHI-12f: `PRESENT_SRC_KHR` needs the swapchain extension, and no
  image here is a swapchain's.
- **Split barriers use device-only events, reset by the list that waits for them.** The first version
  reset them from the host, which Vulkan allows; the layer does not count such a reset, and reported
  hazards. A use of the texture between the halves ends the split there. A half left open ends with
  its list, and an end alone in a later list is a barrier within its `after` state, so halves in two
  lists are logged, as `euc_rhi` does, and still right.
- **A flag whose stages a queue lacks widens to all of the queue's work**, since a barrier may name
  only stages the queue has.
- **Barriers in one call are one command unless one follows from another**, as Vulkan does not order
  the barriers of one command.
- **A list that used events ends with a barrier that only orders**, no accesses. The next list to use
  them starts after this one has finished, so the reset is done; the layer counts it only once a
  barrier follows.
- **An aliasing barrier ends every open split first**, whichever texture it is on: its move must not
  land on the memory's new owner.
Still open:
- Person check: every new `unsafe` block, and the mapping table row by row. Read (architect,
  delegated: Decision Maker, Opus 5.6; `reviews/rhi11a-safety-ruling.md`): every row is right, the
  Choices are accepted, and N2 of `reviews/rhi10d-reread.md` is closed. Three findings blocked it (T1
  a copy from an array into a volume counted one slice, T2 a flat texture's depth counted as layers,
  T3 an event reset with nothing ordering it); they are fixed as the ruling words them, each with its
  test, T4's text is in, and T5 and T7 are fixed too. By the ruling that signs it off with no further
  read, on condition that the full `xtask ci` passes at the merged head with the Khronos layer clean.
- **RHI-11b (T4):** two queues of the graphics family. Two lists that only read an image, in different
  states and with no fence between them, can race on its layout, because `queue_waits` waits only for
  submits that carried uploads or reads. The engine must not run on this backend before RHI-11b.
- **The layer's false hazard (T6).** With layer 1.3.275 a list that copies from an image, moves it with
  a whole barrier and then with a split one can get `SYNC-HAZARD-WRITE-AFTER-READ` at
  `vkCmdWaitEvents2`. The same scopes as whole barriers are clean over 150 random runs, and the reader
  found no fault in the code. Do not widen a barrier to silence it. A newer layer has not been asked:
  agents may not install one (the Decision Maker's ruling in PR 1156). Ruled with RHI-12a
  (`reviews/rhi12a-safety-ruling.md`): RHI-12g's `split_events` step settles it.
- **Before RHI-12g:** the engine imports textures that keep their contents from frame to frame as
  `Undefined`: `euc_lighting/src/feature.rs` (the surface cache's radiance, the shadow maps),
  `euc_env_render/src/feature.rs` (fog and clouds) and `euc_renderer/src/renderer.rs` (the output)
  are the ones to look at first. On this backend that discards them. Each such import must name the
  state the texture is in, or the backend must be told to keep it.
- RHI-12a and RHI-12b: what a pass must do for the tracking is in their steps.
- No test covers a waiting read of a destroyed texture; a waiting write is covered, and the code is
  shared.
- A texture barrier on a queue outside the graphics family is reported (`Unsupported`) and is a full
  memory barrier, and `queue_transfer` changes nothing, until RHI-11b.
- The module spec's budget of 30 ns a barrier (`bench_barriers`) is not measured on this backend.
- Carried to VER-23: the CTS on a discrete GPU, where layouts change how an image is stored. Lavapipe
  ignores them, so a wrong one shows here only as a message from the layer.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-24): `reviews/rhi11a-rhi12a-done-ruling.md`. The discrete-GPU run is on VER-23. Base: main `142ea5fe1`, which passed the full `xtask ci` as `0acf5ab3b` (same tree, `08375a092`; layer 1.3.275 on, no message from it). Every dependency is `done`.

### RHI-11b Vulkan queue ownership and async compute

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-11a | todo |

**Goal.** Compute and copy work runs on its own queue families beside graphics, with ownership moved
by the render graph's barriers and each submit waiting only for the work it shares resources with.

**Read first.** Module spec: Synchronisation (queue ownership). `QueueTransfer` in
`euc_rhi/src/command.rs`; RHI-37's Choices; `Timeline::queue_waits`; RHI-10d's Choice on submits that
carry uploads or reads, and its Still open.

**Change.** `euc_rhi_vulkan`: release and acquire halves from `queue_transfer`; the family that owns
each exclusive resource, a swapchain's images too, tracked as layouts are; uploads, reads and texture copies on any queue; a
submit lock per queue where serials allow it.

**Steps.**
1. Ownership tracked, and a use on a family that does not own the resource refused with
   `BarrierMismatch` unless its contents are discarded.
2. Release and acquire pairs. A transfer names the submit that released, and the acquiring submit
   waits for it.
3. `queue_waits` narrowed: a carrier waits only for the newest use of what it copies, by queue. And
   widened: a submit that uses an image waits for the newest submit on another queue that used it,
   reads included, since either may move its layout (RHI-11a's T4).
   A submit that uses timestamps another queue used last waits for that submit, kept as
   `(queue, serial)` like `carried_at`, and not for every queue (RHI-12c's N2).
   A swapchain's pacing waits for its present's own queue: it waits for the device's serial, so a compute
   job of over a second makes each acquire skip its frame (RHI-12f's N5).
4. Texture copies on compute and copy families, within `minImageTransferGranularity`.
5. RHI-37's rule for a fence signalled from two queues kept; its text says what waits lift it.
6. Decide whether submits on different queues may run at once, or record why the one lock stays.

**Tests.** Unit tests with a made-up family plan, since lavapipe has one family: the pairs recorded,
the waits chosen and the refusals. The texture tests on every queue. A copy queue uploading while
graphics draws, ordered only by the transfer. A waiting read of a destroyed texture (only a waiting
write is covered).

**Settings.** `rhi.async_compute` read by the backend: off, compute work runs on the graphics queue.
REND-09 makes it live.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment, and
that no submit reads what another queue is still writing. **Person check:** a discrete GPU with
separate compute and transfer families, layer on (with RHI-10a's, VER-23).

### RHI-12a Vulkan shaders, bind groups and compute pipelines

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-11a | done |

**Goal.** The engine's WGSL runs as compute on the Vulkan backend: shader modules, bind group layouts
and groups, push constants, pipelines compiled in the background, and compute passes.

**Read first.** Module spec: Pipelines and the pipeline cache. `euc_rhi/src/{binding,pipeline}.rs`,
the compute calls in `command.rs`; the CTS's `binding.rs`, `views_samplers.rs`, `pipelines.rs`,
`release.rs`.

**Change.** `euc_rhi_vulkan`: `src/{views,binding,pipeline}.rs`; WGSL to SPIR-V through `naga`, at
the version `wgpu` already locks (MIT OR Apache-2.0, already in the tree; a second version is not
allowed); what `PipelineCache` can share moves to a core in `euc_rhi`, as the two rings' did.

**Steps.**
1. Texture views and samplers, with `euc_rhi`'s checks and deferred destruction.
2. Layouts shared by description; groups from descriptor pools that retire by serial;
   `bind_transient` from a pool per list.
3. Pipelines compiled off the calling thread, `Pending` until then, failures as status, released as
   RHI-25 releases them.
4. Compute passes, `dispatch` and `dispatch_indirect`. Every buffer and texture a group names is
   noted as used by the list, so `write_direct` never writes under a dispatch and a list naming a
   destroyed one is refused.
5. RHI-11a's tracking (`reviews/rhi11a-safety-ruling.md`, T8). A pass moves the images it uses as a
   copy does, clears `Copies::ready`, and clears `ready_to_read` and `ready_to_write` for what it
   uses; a copy after a pass that wrote the same bytes waits for shader writes, not only copies. A
   sampled view takes its layout from `layout`, so one of an image with `STORAGE` usage is bound in
   `GENERAL`.

**Tests.** The CTS's `binding.rs`, `views_samplers.rs`, `pipelines.rs` and `release.rs` as far as they
need no render pass; an in-place write after a dispatch that reads the buffer; a group destroyed while
its list waits; two threads compiling one pipeline.

**Settings.** None.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment;
descriptor lifetimes; that robust buffer access is on, since WGSL promises it.

**Built (review).** `euc_rhi` gains `pipeline_core`: the pipeline table, its release rule and the
compile thread, out of `PipelineCache`, which now sits on it. `euc_rhi_vulkan` gains `src/views.rs`,
`binding.rs` (samplers, layouts, groups, descriptor pools), `shader.rs` (WGSL to SPIR-V and the checks
of a shader against its layouts), `pipeline.rs` and `pass.rs`, and `barriers.rs` tracks shader work as
it did copies. `naga` 31 is a direct dependency, at the version `wgpu` locks: the lock and the vet store
gain nothing. The CTS has a new area, `compute`, and its pipeline helpers are in `shaders.rs`, which
both targets include. On lavapipe with layer 1.3.275 and its synchronisation checks on, clean: the
Vulkan CTS target runs 300 tests (204 before), `tests/compute.rs` 21, the unit tests 107 and
`tests/vulkan.rs` 21; `euc_rhi`'s CTS 474 and its unit tests 98. Sixteen deliberate breakages of the
new code: fifteen each fail a test. The other frees on a lost device, which the serial rule prevents
by itself.
Safety read: the Decision Maker (Opus 5.6, delegated, 2026-12-23), `reviews/rhi12a-safety-ruling.md`.
Signed off once S1 to S7 were fixed as written, on condition that the full `xtask ci` passes at the
merged head with the layer clean. They are, each with a test: an encoder dropped with a pass open after
its device; a colour texture a barrier calls `DepthRead`; layouts with a binding of 1000 or more or an
array over `max_bindless_resources`; `Bgra8Unorm` as a storage texture, refused; an indirect dispatch's
buffer kept before it is looked up; the limits for what stands beside a binding array; and
`shaderSampledImageArrayDynamicIndexing`, which `bindless` now needs.
Provisional on: RHI-11a, RHI-10d, RHI-10c, RHI-10b, RHI-10a (all done).
Choices:
- **Step 5's `ready` is not cleared by a pass.** Work is tracked per resource and per kind of use
  (copies, shaders), so a copy after a dispatch that wrote the same bytes waits for shader writes, and
  the reverse, with nothing to clear. Dispatches order themselves as copies do, also against each
  other, as WebGPU promises; the module spec says so now.
- **One dispatch may not write a resource and use it in another way**, as on `wgpu`: a buffer as a
  whole, an image by mip and layer.
- **A depth image is sampled in the read-only depth layout**, so one descriptor serves `ShaderRead` and
  `DepthRead`.
- **Views, samplers and layouts are never freed one by one.** A view goes with its texture. The
  descriptions a sampler can have are fewer than the samplers every adapter allows.
- **A group owns nothing it names.** The list that binds it keeps each resource; a group with a
  destroyed one is refused before its set is bound.
- **Descriptor pools are counted here**, since lavapipe gives out more sets than a pool was made for.
- **Texel loads rely on robust image access**, as `wgpu`'s do, and are not checked in the shader.
  naga 31.0.1's `Restrict` writes invalid SPIR-V for unsigned coordinates; its `ReadZeroSkipWrite`
  reads zeros on lavapipe where the mip differs between invocations. Past the edge a load reads zero;
  what a mip that does not exist gives is not promised.
- **Buffer accesses are clamped to the bound range** in the shader: robust buffer access alone may
  return any byte of the buffer.
- **Render pipeline descriptions fail** with a message that names RHI-12b.
Still open:
- Buffers and textures are not zeroed when made; `wgpu` zeroes them. For RHI-12g, before the engine
  runs here.
- An indirect dispatch with more groups than the adapter allows is not caught; `wgpu` checks it on the
  GPU.
- A binding array may be partly filled, and a shader that reads an empty slot is undefined, as on
  `wgpu`.
- The double-destroy tests that name a timestamp pool, and pass timestamps, came with RHI-12c.
- From the safety read: S8 (every descriptor pool counts as update-after-bind) is RHI-12e's, S9 (linear
  filtering of a depth format the adapter does not filter) and S10 (the search in `keep_group`)
  RHI-12b's, and `robustImageAccess2` with the T6 ruling RHI-12g's; each is in that package's steps.
- Carried to VER-23: the same tests on a discrete GPU.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-24): `reviews/rhi11a-rhi12a-done-ruling.md`. The discrete-GPU run is on VER-23. Base: main `142ea5fe1`, which passed the full `xtask ci` as `0acf5ab3b` (same tree, `08375a092`; layer 1.3.275 on, no message from it). Every dependency is `done`.

### RHI-12b Vulkan render pipelines, passes and draws

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-12a | review |

**Goal.** The conformance suite's raster tests draw the same pixels on the Vulkan backend as on
`wgpu`.

**Read first.** `RenderPassDesc`, the pass and draw calls in `euc_rhi/src/command.rs`; `sprites.rs`;
the CTS's `raster.rs`, `commands.rs`, `formats.rs`, `sprites.rs`, `labels.rs`.

**Change.** `euc_rhi_vulkan`: `src/pass.rs`, graphics pipelines over dynamic rendering, direct, indexed,
indirect and count draws, and the command calls left over (markers, viewport and scissor).

**Steps.**
1. Attachments with load, store and resolve; their states come from RHI-11a's tracking. The render
   graph records no barrier between two passes that write one target, which `wgpu` orders itself, so
   the graph or this backend must. No store on a read-only depth target: it counts as a write.
2. Fixed-function state from `PipelineDesc`, viewport and scissor dynamic, clip space as `wgpu`'s.
3. Draws, each skipped and counted while its pipeline is `Pending`.
4. Markers and object names through `VK_EXT_debug_utils` (RHI-10a's open item).
5. From RHI-12a's safety read: refuse a filtering sampler on a depth texture where the adapter does not
   filter that format (S9), and measure `keep_group`'s search on a list of thousands of transient
   groups (S10).

**Tests.** The CTS's `raster.rs`, `commands.rs`, `formats.rs`, `sprites.rs` and `labels.rs`, less the
tests of `wgpu` interop; the render-pass tests of `views_samplers.rs` and `pipelines.rs`, which bring the
depth sampling tests to Vulkan; recording a steady frame allocates nothing (RHI-32's rule).

**Settings.** None.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment.

**Built (review).** `euc_rhi_vulkan` gains `src/raster.rs` (what `wgpu` checks of a render pipeline,
and the pipeline itself), `render_pass.rs` (passes and draws) and `labels.rs` (names and markers through
`VK_EXT_debug_utils`, on objects, command buffers, passes and the caller's own markers); `pass.rs`
holds what both kinds of pass share, and `barriers.rs` tracks vertex, index, indirect and attachment
use. `Device::headless` joins the device's calls. On lavapipe with layer 1.3.275 and its
synchronisation checks on, clean: the Vulkan CTS target runs 398 tests (300 before), `tests/sprites`,
`euc_rhi`'s own sprite and enlarging source over this device, 8, `tests/draws.rs` 11,
`tests/compute.rs` 21, `tests/vulkan.rs` 21 and the unit tests 112; `euc_rhi`'s CTS runs what it did.
`tests/record_alloc.rs` holds a steady frame, from the encoder to the finished list, to 0 allocations:
64 dispatches, barriers, markers and two passes of 256 draws of every kind.
- **S9**: a draw or dispatch that reads a depth texture through a linear sampler is reported and left
  out where the adapter does not filter the format.
- **S10**: a group bound for one pass only is not looked up any more, and a kept one is found by hash.
  Binding 16,000 of them in one list took 612 ms with the old search and 63 ms now, 4,000 took 52 and
  16 (unoptimised build, lavapipe).
Safety read: the Decision Maker (Opus 5.6, delegated, 2026-12-30), `reviews/rhi12b-safety-ruling.md`.
Signed off once R1 to R3 were fixed as written, on condition that the gate passes at the merged head
with the layer clean. They are, each with a test: markers on a queue that only copies go nowhere;
`sample_mask` is refused; and a fragment shader's built-in values count against its inputs. It accepts
the choices below, the change to RHI-10b's H1 among them.
Sixteen deliberate breakages of the new code: fifteen each fail a test. The other leaves a pass's
markers open, which neither the driver nor the layer reports.
Choices:
- **A pass is recorded when it ends.** Its commands wait as plain data, since dynamic rendering takes
  no barrier inside it and only the end knows every resource the pass uses. One barrier then goes in
  front of the pass, so the caller needs none between two passes that draw into one target.
- **A pass is one usage scope**, as on `wgpu`: nothing in it may be written and used in another way, by
  buffer and by mip and layer. `wgpu` refuses the whole pass; here the draw that clashes is reported and
  left out.
- **What does not fit is refused before the driver sees it**: a pipeline for other attachments, vertices,
  indices and instances past the buffers bound, arguments past their buffer, scissors outside the target.
  What the arguments of an indirect draw hold is the caller's to get right. Robust buffer access keeps
  their vertices inside the buffers; indices past the index buffer, and a first instance where the
  adapter takes only 0, are not checked.
- **`DontCare` clears to zero**, as `wgpu` does, so both backends draw one picture.
- **A read-only depth target, and a stencil nobody asked for, are stored with `NONE`**, which is no write.
- **A list runs with what was destroyed since it was recorded**, as on `wgpu`, and the resource then
  waits for that submit. RHI-10b refused such a list (its H1), but `SpriteRenderer::record` destroys its
  atlas and vertices before the frame is submitted, as does anything built like it. A placed resource
  is still refused: its memory may be another's by then.
Still open:
- Pass timestamps, breadcrumbs and loss reports, and the CTS tests that need them (its new area
  `timestamps`), came with RHI-12c.
- An indirect draw whose arguments go over the adapter's limits, name indices past the index buffer or
  give a first instance without `drawIndirectFirstInstance` is not caught; `wgpu` checks these on the
  GPU. For RHI-12g, as a dispatch's.
- A shader that uses `@builtin(sample_mask)` is refused: naga 31.0.1 writes it as SPIR-V that Vulkan does
  not take. No engine shader uses it. Look again at the next naga.
- `maxFragmentCombinedOutputResources` is not checked (N3 of the ruling). For RHI-12g.
- An indexed draw with a strip topology runs here, and `wgpu` refuses it, as `euc_rhi` gives it no strip
  index format (N4). Either `euc_rhi` gives one or both refuse. For RHI-12g.
- A draw left out for a clash leaves the uses it added before the clash with the pass, so a later draw may be
  refused or the pass wait for more than it must, never for less (N5).
- Carried to VER-23: the same tests on a discrete GPU.

### RHI-12c Vulkan timestamps, breadcrumbs and loss reports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | RHI-12b | review |

**Goal.** GPU timings and device-loss reports work on the Vulkan backend as they do on `wgpu`.

**Read first.** `euc_rhi/src/{query,pass_timer,timed_pass,lost}.rs`; RHI-02's, RHI-08's and RHI-26's
Built paragraphs; module spec: GPU crash diagnostics.

**Change.** Query pools, `write_timestamp`, `resolve_timestamps` and `TimestampReadback` (carried from
RHI-10d), per-pass timings on the CPU clock, breadcrumbs the GPU writes, and `lost_report`.

**Tests.** The CTS's `timestamps.rs`, the two timestamp tests of `readback.rs`, the pass tests of
`device.rs`; `lifetime.rs`'s double-destroy tests that wait for a timestamp pool; a simulated loss names the pass that was running.

**Settings.** `rhi.breadcrumbs` read by the backend.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment.
**Person check:** a real device loss on a real driver, and timings on a discrete GPU.

**Built (review).** `euc_rhi` gives up its backend-neutral halves, as `pipeline_core` was: `timer_core`
(which passes a frame timed, and the offset to the CPU clock) and `lost_core` (the breadcrumbs of the
last 64 submits, and what a loss takes of them). `euc_rhi_vulkan` gains `timestamps.rs` (pools, the
timestamps of passes and of encoders, their reads), `pass_timer.rs` and `breadcrumbs.rs`, with
`euc_rhi`'s calls. `DeviceDesc::breadcrumbs` turns the GPU's marks off. A report's pass has a
`progress` (`PassProgress`), and the JSON's `granularity` is `pass` where the GPU marked any.
On lavapipe with layer 1.3.275 and its synchronisation checks on, clean: the Vulkan CTS target runs 433
tests (398 before), with every area of the suite, `timestamps.rs`, `euc_rhi`'s canned timed pass and
its `tests/lost.rs` from their own sources; the unit tests 126, `tests/compute.rs` and
`tests/vulkan.rs` 21 each, `tests/draws.rs` 11 and `tests/sprites` 8. One unit test holds the GPU inside
a pass, loses the device and reads that pass's name. `tests/record_alloc.rs` still counts 0 allocations
with every pass timed and marked.
Nineteen deliberate breakages of the new code: sixteen each fail a test. Writing a slot twice without
merging the two only adds a copy. An end mark that does not wait for its pass cannot be seen on
lavapipe, which runs one command after another.
Safety read: the Decision Maker (Opus 5.6, delegated, 2027-01-02), `reviews/rhi12c-safety-ruling.md`.
Signed off once R1 to R6 were fixed as written, on condition that the gate passes at the merged head with
the layer clean. They are: the marks' buffer is shared by every queue family; each mark is shown to the
CPU as it is written, not at the list's end, which a hung list never reaches; a list that could not be
recorded gives up its marks; the CPU reads and clears the marks as atomics; a breadcrumb inside a pass is
as far as its pass; and the report blames a pass that started before one still queued on another queue.
The first two cannot be seen on lavapipe, which has one family and keeps no write in a cache; the choice
of sharing is tested on made-up families, and R3, R5 and R6 each have a test.
Choices:
- **A pool is queries and a buffer.** A list resets a slot right before it writes it and copies what it
  wrote into the buffer before it ends; resolving is a copy inside the buffer. No command then reads a
  query that nothing wrote, which Vulkan leaves undefined: such a slot reads 0, as on `wgpu`.
- **Two queues never use timestamps at once**, as the pass timer's slots come round each frame on
  whichever queue a pass is on. A submit that uses any, when the last one that did was on another queue,
  waits for the newest work of every other queue.
- **A mark is one word where a pass begins and one where it ends**, with `vkCmdFillBuffer`, which every
  driver has, each shown to the CPU by a barrier of its own. The second waits for everything before it, or
  it would say nothing. A list's first begin mark waits for nothing; a later one waits behind the end mark
  before it. Passes themselves may still overlap, so one may run while its begin mark is held back: the
  report then names the earlier one, which had not finished either.
- **Marks run out at 256 blocks of 16 in flight**, a block being one list's: 256 lists of one pass use them
  up. A pass past that has no mark and is reported as its submit is.
- **The marks are read at the loss**, before the serial the GPU had reached, and kept.
- **`rhi.breadcrumbs` stays without `live: true`**: the backend reads it from its `DeviceDesc`, and
  nothing makes one of these devices from settings before RHI-12g.
Still open:
- What the marks' barriers cost on a real GPU, against the 0.02 ms of the setting's help.
  `VK_AMD_buffer_marker` writes the same words without the wait, and lavapipe does not have it, so it could
  not be run here. For VER-23 to measure.
- The report names its queue `graphics` whichever it was. For RHI-11b.
- The CPU clock's offset is taken from a timestamp and the clock at its submit, as on `wgpu`, so it is
  off by what the submit takes to start; `VK_EXT_calibrated_timestamps` would read both at once.
- A timed submit that changes queue waits for queues that timed nothing, a long copy included (N2 of the
  ruling). For RHI-11b.
- Times taken on two queues may not be comparable, and the offset is measured on the graphics queue (N3).
  For VER-23.
- A pass that names one slot for its begin and its end runs here, and the slot holds the end; `wgpu`
  refuses it (N4).
- A report's `frames` list passes marked as finished before the one that hung; the attachment says which is
  which (N5).
- The 64 submits kept can leave out the oldest in flight, which is the one that hung (N6). That is RHI-08's
  limit, and the pass timer adds a submit a frame.
- Carried to VER-23: a real device loss on a real driver, and timings on a discrete GPU.

### RHI-12d The Vulkan driver pipeline cache on disk

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | RHI-12a | todo |

**Goal.** A second launch on the Vulkan backend compiles nothing it compiled before.

**Read first.** `euc_rhi/src/pso_disk.rs`; RHI-05's, RHI-19's, RHI-20's and RHI-31's Built paragraphs.

**Change.** `VkPipelineCache` data in the `.mpso` file `euc_rhi` already writes, its header checked
against this device before the driver sees it; the crash marker unchanged.

**Tests.** The CTS's `pso_disk.rs`; a blob from another driver, or cut short, is dropped and nothing
else is lost.

**Settings.** `rhi.pso_cache_path`, already live.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment; that
no blob reaches the driver without its header and checksum checked.

### RHI-12e The Vulkan bindless heap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-12a | todo |

**Goal.** One descriptor-indexing heap holds every shader-visible resource, and shaders reach them by
index, so MAT-08 can end the bind group per instance.

**Read first.** Module spec: Bindless model. `DeviceCaps::{bindless, max_bindless_resources}` and
`MAX_BINDLESS_TEXTURES`; MAT-08.

**Change.** `BindlessHeap` and `BindlessIndex` in `euc_rhi`'s types, over update-after-bind descriptor
arrays in `euc_rhi_vulkan`; slots retire by serial and carry a generation; the validation layer's
shadow table. On `wgpu` the binding arrays it has, or `bindless: false`. Descriptor pools carry the
update-after-bind flag only for the layouts that need it, in pools of their own (RHI-12a's safety read,
S8).

**Tests.** A CTS file `bindless.rs`: textures and buffers read by an index from a push constant; a slot
reused only after its last submit completes; a stale index reported; the heap full; writes from many
threads while another submits.

**Settings.** `rhi.validate_bindless_gpu` stays for MAT-08's shaders. A heap size, if one is needed,
is declared in `rhi.settings.ron`.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment; the
public API (new in `euc_rhi`), which D3D12 and Metal must also be able to serve.

### RHI-12f The Vulkan swapchain and latency hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-12b | review |

**Goal.** The Vulkan backend presents to a window, with the present modes and latency providers the
`wgpu` path has.

**Read first.** `euc_rhi/src/{swapchain,latency}.rs`; module spec: Present and low latency; RHI-01's
and RHI-07's Built paragraphs.

**Change.** Surfaces through the platform's window handles, a `VkSwapchainKHR` with its binary
semaphores beside the timeline, `rhi.present_mode`, HDR formats where offered, resize and loss of the
surface, and `VK_KHR_present_wait` for the frame's end where the driver has it.

**Tests.** What `VK_EXT_headless_surface` allows on lavapipe: acquire, draw, present, resize, an
out-of-date surface, and dropping the swapchain with frames in flight. The latency provider's tests.

**Settings.** `rhi.present_mode`, `rhi.low_latency`, `rhi.max_frames_in_flight`, already live.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment, and
the semaphores' reuse. **Person check:** a window on Windows and Linux, each present mode, resizing,
alt-tab and a second monitor.

**Built (review).** `euc_rhi` gives up the swapchain's backend-neutral half as `swapchain_core` (which
modes stand in for which, the frame latency, the choice of format). `euc_rhi_vulkan` gains `surface.rs`
(`Instance::create_surface`, `adapter_for_surface`, `adapters_for_surface`) and `swapchain.rs`
(`Device::create_swapchain`, `Swapchain`, `SwapchainImage`), with `euc_rhi`'s calls, and its `Device` is
a `GpuProgress`, so `FallbackLatency` paces it. A submit finds the swapchain images its lists use and
waits for their acquires; a present is a submit of its own.
In `euc_rhi_vulkan` 156 unit tests (28 of them the swapchain's, on headless surfaces), 433 of the
conformance suite, 21 compute, 11 draws, 8 sprites, 21 Vulkan and the allocation count pass, with the
layer clean; `euc_rhi`'s pass as before.
In an X11 window under Xvfb, by hand with a program that is not kept: four modes, 24 real resizes (each
outdated the swapchain and cost the one frame `wgpu` skips too), a pixel read back from the screen, and
the window destroyed under the swapchain, which ends in an error and no message of the layer's.
Twenty-one deliberate breakages of the new code: nineteen each fail a test. Leaving the old swapchain out
of the new one's description is allowed on a surface with no window, and keeping an image's old state over
a present only keeps contents nobody reads.
Safety read: the Decision Maker (Opus 5.6, delegated, 2027-01-02), `reviews/rhi12f-safety-ruling.md`.
Signed off once R1 and R2 were fixed as written, on condition that the gate passes at the merged head
with the layer clean. They are, each with tests: an old swapchain is destroyed with no lock held, as the
window's own drop may call the device, and never on a lost device; and a present ends its image's handle
before it takes the pending reads, so that a read asked for on another thread goes before it or is
refused. Undoing either fails a test or hangs it. On Windows, destroying a swapchain may also send the
window a message and wait for its thread, which cannot be shown here.
Choices:
- **The image's state says what to wait for.** An acquire leaves its semaphore with the image
  (`Presentable`), and the first submit to use the image takes it, under the submit lock. The caller
  orders nothing, as on `wgpu`, and work that does not touch the image is not held back by the display.
- **A present is one small submit.** It moves the image to `PRESENT_SRC_KHR`, signals the image's own
  semaphore, waits for the other queues if one of them drew the image, and ends the handle, all in one
  step. Signalling from the caller's last submit would need to know which that is.
- **A new handle each acquire, over one table entry.** The views are kept, and a list recorded for an
  earlier frame is refused, where Vulkan would draw into an image on the screen.
- **When an old swapchain can go.** `VK_EXT_swapchain_maintenance1` puts a fence on each present. Without
  it nothing in Vulkan says so, and the queue is waited for at each rebuild, as `wgpu` does.
- **Frames ahead.** With `VK_KHR_present_wait` at most the latency are queued and not yet shown, and a
  window that shows nothing falls back to what is drawn after 100 ms. Without it, at most that many are
  undrawn when an acquire returns. Mailbox has at least three images, or it would wait as FIFO does.
- **One image at a time**, and one dropped without a present costs a rebuild: Vulkan has no way to give
  it back without the same extension.
- **Suboptimal replaces the swapchain once**, and is then taken for an answer until a frame goes by
  without it or the window changes size, so a driver that always says it does not make one a frame.
- **HDR is scRGB only**, as `wgpu`'s `Auto` is: the description names a format and no colour space, and a
  ten-bit image would have to be encoded for HDR10 by a caller who cannot know. Such formats are not
  offered.
- **The graphics queue presents.** An adapter whose graphics family cannot is not listed for the surface.
Still open:
- `VK_KHR_present_wait` and its ids: lavapipe lacks them, so that path is read and not run. For VER-23.
- HDR10 with its metadata (the module spec's `set_hdr`) needs a colour space in `SwapchainDesc`.
- A surface for macOS (`VK_EXT_metal_surface`) is not made; the Metal backend is the plan there.
- Each present is a submit, so the 64 kept for a loss report (RHI-08) hold half as many frames.
- From the safety read: a retired image whose acquire nothing could wait for, as the small submit for it
  was refused, keeps its swapchain until the device ends, and a lost surface is then not made again (N3).
  After a present fails with an error Vulkan does not describe, its fence is taken for unused; only the
  two out-of-memory errors promise that (N4). On `wgpu`, asking for a format the surface offers and the
  RHI cannot name was refused, and now gets the usual fallback (N8).
- Layer 1.3.275 does not read a present's fence. A swapchain replaced or dropped while another thread
  polls or waits can log VUID-vkDestroySemaphore-semaphore-05149, on `euc_rhi.swapchain.done` only. It is
  false, and the product has no wait to silence it. A newer layer has not been asked.
- Carried to VER-23: a window on real drivers, on Windows, X11 and Wayland.

### RHI-12g One device over either backend, and `rhi.backend` live

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-11b, RHI-12c, RHI-12d, RHI-12e, RHI-12f | todo |

**Goal.** `euc_rhi::Device` runs on `wgpu` or on Vulkan, chosen by `rhi.backend`, and the renderer
draws the same frame on both. `wgpu` stays the default until the numbers and a person say otherwise.

**Read first.** RHI-10a's Choices (types of the same shape, forwarding decided later) and Still open;
module spec: Architecture, and the layer rules in `layers.ron`; every use of the `wgpu_*` interop calls.

**Change.** Decide first, by a ruling recorded in `reviews/`, how `euc_rhi` reaches a backend that
depends on it (a trait object, an enum behind a feature, or the types moved to a crate below both),
measured on the renderer's recording bench. Then forward, and turn `rhi.backend` live.

Before the engine runs on Vulkan (`reviews/rhi11a-safety-ruling.md`,
`reviews/rhi12a-safety-ruling.md`): every texture the engine imports as `Undefined` but whose contents it
keeps is checked, and imported in its real state, since this backend discards an `Undefined` one
(`euc_lighting/src/feature.rs`, `euc_env_render/src/feature.rs`, `euc_renderer/src/renderer.rs`); new buffers and textures read as
zero; an indirect dispatch over the adapter's limit, and an indirect draw over it, with indices past its
index buffer or with a first instance the adapter does not take, is caught or shown impossible
(`reviews/rhi12b-safety-ruling.md`, N1); `maxFragmentCombinedOutputResources` is checked and strips
with indices are settled (N3, N4); and `robustImageAccess2` is on where it exists, or the reason it is not is recorded. For the layer's false
hazard on split barriers (T6): `DeviceDesc::split_events`, `true` by default; when `false` the end half
of a split issues the whole barrier. Engine tests with the layer on set it to `false`; shipping devices
and this backend's own tests do not. The shortest case is a test with events on, which expects exactly
that one message on layer 1.3.275 and prints the count on another.
The layer may also log VUID-vkDestroySemaphore-semaphore-05149 on `euc_rhi.swapchain.done`, falsely, when a
swapchain goes while another thread polls or waits (RHI-12f's Still open). After a loss, the old device is
dropped before a swapchain is made on the same window, with a test
(`reviews/rhi12f-safety-ruling.md`, N6).

**Tests.** The whole conformance suite on both backends, through `euc_rhi`'s own types; the renderer's
golden images on Vulkan on lavapipe, within the goldens' tolerance, and once more with split barriers
as events and the layer off; the recording bench no slower on
`wgpu` than before.

Also `bench_barriers` on this backend (target 30 ns a barrier), with a list that touches thousands of
resources: `Uses::settle` walks all of them at each conflict (RHI-11a's T10).

**Settings.** `rhi.backend` becomes `live: true`; `auto` keeps choosing `wgpu` until the person check
below.

**Done when.** `cargo test -p euc_rhi_vulkan -p euc_rhi` with the Khronos layer installed and
clean; `cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected (architect): every `unsafe` block and its `SAFETY` comment; the
forwarding ruling; that a game links no second backend it does not ask for. **Person check:** the
P3a phase game on a discrete GPU on both backends, frame times recorded, before any default changes.

### RHI-13 D3D12 backend

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | RHI-12g | todo |

**Scope.** The same areas on D3D12; a person reviews the Enhanced Barriers mapping table before code.

**Spec.** Task slicing step 9.

### RHI-14 Vendor low-latency providers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | RHI-07, RHI-12f | blocked: decision (vendor SDK licences) |

**Scope.** Optional vendor latency SDK providers behind features, with the fallback as default.

**Spec.** Task slicing step 11.

### RHI-15 Metal backend

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | RHI-12g | todo |

**Scope.** Metal with argument-buffer bindless.

**Spec.** Task slicing step 10.

### RHI-16 Mesh shaders and ray tracing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | RHI-12g, RHI-13 | todo |

**Scope.** Mesh-shader pipelines, acceleration structures, ray query and RT pipelines, capability
gated, on Vulkan and D3D12.

**Spec.** Evolution path v2.

### RHI-17 Console backends

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | XL | RHI-12g | blocked: decision (needs a devkit and NDA) |

**Scope.** Console backends in private repositories, NDA-cleared people and agents only.

**Spec.** Task slicing step 13.

### RHI-18 v3: work graphs and sampler feedback

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | RHI-16 | todo |

**Scope.** Work graphs and GPU-generated commands, sampler feedback for virtual texturing,
capability-gated neural-shader ops.

**Spec.** Evolution path v3.

### RHI-21 Upload scheduler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-06 | todo |

**Scope.** Streaming uploads with per-frame byte budgets and deadlines on top of the staging ring;
held chunks, which stay mapped across an async read and are excluded from submit-close, so
io-streaming's `GpuUploadSink::begin` can hand out a slice an IO thread fills later; a
GDeflate-class compute decompression entry point; per-thread allocation blocks if contention shows
in a benchmark; on the native backends, a real copy queue with timeline waits. Benchmark:
`bench_staging_alloc` (single thread and 8 threads).

**Read first.** `reviews/rhi06-staging-ring.md`; the io-streaming spec's GPU path
(`GpuUploadSink`, IO-D6); the module spec's item 11.

### RHI-22 Readback ring

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | RHI-06 | review |

**Goal.** Reading GPU data back stops creating a GPU buffer for each read, and nothing a caller
can observe about a read changes. Today `start_readback` (behind `read_buffer_async`, `read_buffer`
on a buffer that is not `MemoryLocation::Readback`, `read_timestamps_async` and the pass timer's
`read_timestamp_pool_async`) and `read_texture` each create a `MAP_READ | COPY_DST` buffer and
submit the copy alone; the pass timer makes one buffer and two submits a frame. Afterwards reads
take slices of pooled chunks retired by the staging ring's rule with the mapping reversed, the
pass timer's copy rides in its own resolve submit, and `Readback` and `TimestampReadback` are
`std::future::Future`s gated on their serial (module spec item 11).

**Read first.** Module spec: What to build item 11, Threading ("No RHI call blocks on the GPU
except …"), Upload staging ring (the diagram and rules 1 to 11), Invariants.
`reviews/rhi06-staging-ring.md` (Q4, chunk life). `src/device.rs` (`Readback`,
`TimestampReadback`, `start_readback`, `map_staging`, `read_texture`, `read_timestamps_async`,
`read_timestamp_pool_async`, `poll`, `end_frame`, `wait_idle`, `collect_garbage`,
`memory_report`); `src/queue.rs` (`Timeline::submit_marked`); `src/staging.rs` (`StagingCore`,
`StagingRing::before_submit`, `after_submit`, `end_frame`, `retire`, `STAGING_METRICS`);
`src/pass_timer.rs` (`resolve_timed_passes`); `src/lost.rs`; `tests/cts/readback.rs`,
`tests/cts/timestamps.rs`, `tests/gpu.rs`, `tests/lost.rs`; `euc_renderer/src/graph.rs` (its
per-frame `read_timestamps_async`).

**Change.**
- `src/readback.rs` (new): `ReadbackCore`, the bookkeeping without `wgpu` (unit-tested as
  `StagingCore` is), and `ReadbackRing`, which applies it to `wgpu` buffers; `ReadbackStats`,
  `READBACK_METRICS`, `publish_readback`.
- `src/queue.rs`: the timeline owns the ring beside staging. `submit_marked` puts the ring's
  pending copies right after staging's pending uploads, and calls the ring's
  `after_submit(serial)` after `queue.submit`.
- `src/device.rs`: `start_readback` and `read_texture` take a slice instead of creating a
  buffer; `Readback` holds a slice; `end_frame`, `wait_idle` and `collect_garbage` drive the ring
  as they drive staging; `memory_report` gains the readback rows; `Device::readback_stats`.
- `src/pass_timer.rs`: the frame's copy is recorded in the resolve encoder as an in-stream slice,
  not through `read_timestamp_pool_async`.
- `src/lib.rs`: exports. The tests below.

**API.**

```rust
// euc_rhi
/// Size of a pooled readback chunk. A larger read gets a dedicated chunk.
pub const READBACK_CHUNK_BYTES: u64 = 256 << 10;
/// Frames a free pooled chunk may sit unused before `end_frame` destroys it (one a frame).
pub const READBACK_TRIM_FRAMES: u64 = 300;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadbackStats {
    pub pooled_chunks: u32,
    pub pooled_bytes: u64,
    pub dedicated_chunks: u32,
    pub dedicated_bytes: u64,
    pub free_chunks: u32,
    /// Closed chunks not yet retired: the GPU may still write them or a slice is untaken.
    pub in_flight_bytes: u64,
    /// The most `pooled_bytes + dedicated_bytes` ever held.
    pub peak_bytes: u64,
    /// Reads and bytes of the frame that last ended.
    pub frame_reads: u32,
    pub frame_bytes: u64,
    pub grows: u32,
    pub trims: u32,
    pub lost: u32,
}

/// The `euc.rhi.readback.*` gauges.
pub const READBACK_METRICS: &[euc_diagnostics::MetricDesc];
pub fn publish_readback(metrics: &euc_diagnostics::Metrics, stats: &ReadbackStats);

impl Device {
    pub fn readback_stats(&self) -> ReadbackStats;
}

pub struct RhiMemoryReport {
    // … existing fields …
    /// Readback chunks alive (pooled plus dedicated; not in `buffers`).
    pub readback_bytes: u64,
    /// Readback chunks closed and not yet retired.
    pub readback_in_flight_bytes: u64,
}

impl std::future::Future for Readback {
    type Output = Result<Vec<u8>, RhiError>;
}
impl std::future::Future for TimestampReadback {
    type Output = Result<Vec<f64>, RhiError>;
}
```

`read_buffer`, `read_buffer_async`, `read_texture`, `read_texture_rgba8`, `read_texture_f32`,
`read_timestamps`, `read_timestamps_async`, and `try_take`, `wait` and `serial` on `Readback` and
`TimestampReadback` keep their signatures and documented behaviour. `Readback` stays `Send` and
`Unpin`.

**Steps.**
1. `ReadbackCore`: pooled chunks of `READBACK_CHUNK_BYTES`; a dedicated chunk (rounded up to
   64 KiB) for a larger read, destroyed at retire; a LIFO free list; slices bumped at 256-byte
   alignment from the open chunk; per chunk a count of unreleased slices and a pin flag; one
   idle pooled chunk trimmed per `end_frame` after `READBACK_TRIM_FRAMES`. When no chunk is free
   it grows; it never waits for the GPU. No cap and no setting: every byte is held by a
   `Readback` a caller owns or by a copy in flight, so callers bound it, and `peak_bytes` and
   the gauges show it.
2. Device-path reads (`start_readback`, `read_texture`): the copy goes into the ring's pending
   list, which the next submit runs right after staging's pending uploads; the read then
   submits, as today, so its copy is submitted before the call returns, it sees exactly the
   work submitted before the call, and `serial()` is the serial of the submit that carried it.
   Every submit closes the open unpinned chunks; `after_submit(serial)` tags them and calls
   `map_async` once on each chunk's used range.
3. In-stream slices (crate-private; only the pass timer uses one here): the copy is recorded in
   the caller's encoder and the slice pins its chunk; `end_frame` and `wait_idle` give pinned
   chunks the newest submitted serial and map them, as staging does with in-stream slices.
   An in-stream slice's chunk holds only in-stream slices; device-path reads never share it. A
   pinned chunk is mapped at `end_frame` or `wait_idle` only once every in-stream copy into it
   has been submitted; one whose copy is still unsubmitted waits for the next frame end.
   (Added by `reviews/rhi22-pr239-review.md`, B1.)
4. Retire: a chunk returns to the free list only when its serial has completed, every slice in
   it has been taken or dropped, and it has been unmapped. A mapping that fails destroys the
   chunk and counts `lost`.
5. `Readback` holds its chunk (index and generation), its range, its serial and the device's
   loss state. `try_take` returns `None` until the chunk's mapping is back, then copies its
   range out, drops the view and releases its slice; the last release unmaps the chunk.
   Dropping an untaken `Readback` releases its slice and no longer cancels a mapping other
   slices share. A `MemoryLocation::Readback` buffer is still mapped in place, and dropping its
   read still cancels the map.
6. `Future`: `poll` stores the task's waker with the slice (the newest waker wins) and returns
   `Pending` until `try_take` would return `Some`; the chunk's map callback wakes every stored
   waker. Callbacks run inside `Device::poll`, `end_frame`, `wait_idle` and `wait`, so a future
   resolves only when the device is polled, and nothing spawns a thread or blocks. A poll after
   `Ready` returns `Ready(Err(RhiError::Readback("already taken")))`.
7. Device loss: from the loss on, `try_take` and `poll` of every read not yet taken return
   `Err(RhiError::DeviceLost(..))`, whether or not its bytes had landed, instead of `None`
   forever, and every stored waker is woken once. (Note, `reviews/rhi22-pr239-review.md` R2: the
   module's contract is that every call after a loss returns `DeviceLost` or does nothing; after
   a real loss `wgpu` runs no more map callbacks, and no backend promises what a lost device's
   mapped memory holds.)
8. The pass timer records its copy into a pinned in-stream slice inside its
   `submit_with("euc_rhi.pass_timings", ..)`, so a frame's timings take one submit, not two, and
   make no buffer after the first frame.
9. `read_texture` copies rows at a 256-byte pitch into a slice, waits and strips the rows, as
   today.
10. Stats, gauges and the `memory_report` rows. The client does not publish them yet (RHI-23).

**Tests.**
- In `src/readback.rs` (CPU model):
  - `readback_chunks_retire_only_when_complete_released_and_unmapped`: each of the three
    conditions withheld in turn keeps the chunk off the free list.
  - `readback_alloc_and_retire_hold_their_invariants`: 2,000 seeds of random reads, takes,
    drops, submits, frame ends and completions; no live slice is handed out twice, no chunk is
    reused before all three conditions, and the stats balance.
  - `large_reads_get_a_dedicated_chunk`, `pinned_readback_chunks_wait_for_the_frame_end`,
    `idle_readback_chunks_trim_after_300_frames`, `lost_readback_mappings_drop_the_chunk`,
    `shared_chunk_frees_after_its_last_slice` (one slice taken and one dropped: free only after
    both and the unmap), `async_reads_never_wait` (no `ReadbackCore` call waits: an uncompleted
    serial gives `None` and an unchanged state), `readback_metrics_publish_every_gauge`.
- In `tests/cts/readback.rs`:
  - `readbacks_reuse_chunks`: 2,000 frames, each with four `read_buffer_async` calls of 64 to
    4,096 bytes and one `read_timestamps_async` (where the adapter has timestamps), each taken
    one frame later, `end_frame` every frame. Every byte matches what was written;
    `readback_stats().grows` does not rise after frame 10; `memory_report().buffers` does not
    change during the run.
  - `readback_future_wakes_on_poll`: a future polled with a counting waker returns `Pending`, is
    woken by `Device::poll` after its serial completes, and resolves to the bytes. Values only,
    never a duration.
- In `tests/cts/timestamps.rs`: `pass_timer_makes_no_buffers`: 300 frames of two timed passes;
  each frame calls `end_frame`, then `wait_idle`, `take_resolved_passes` (which returns the
  frame's two passes) and `wait_idle` again, so the frame's chunk is retired before the next;
  after the first frame `readback_stats().grows` and `memory_report().buffers` do not change,
  and each frame's `submitted_serial` rises by the test's own submit plus one. (Note,
  `reviews/rhi22-pr239-review.md` R1: without the explicit waits, how many frames' chunks are
  held depends on when map callbacks land, so the count is bounded but not flat.)
- In `tests/lost.rs`: `a_pending_read_fails_when_the_device_is_lost`: start two async reads and
  poll one as a future with a counting waker; `simulate_loss`; the waker has been woken,
  `try_take` of the other gives `Some(Err(RhiError::DeviceLost(_)))`, and the future resolves to
  the same. `a_landed_read_is_refused_after_a_loss`: a read whose bytes landed before the loss
  and that was not taken gives `DeviceLost` too.
- In `src/readback.rs`: `in_stream_slices_never_share_a_chunk_with_device_path_reads` (a
  device-path read then an in-stream slice, and the reverse, before one submit: the device-path
  read's chunk is mapped at that submit).
- In `tests/cts/readback.rs`: `dropped_reads_release_their_chunks`: every frame one read taken,
  one dropped before its map lands and one after; `end_frame` and `wait_idle`;
  `readback_stats().grows` does not rise after frame 10.
- Unchanged and passing, files not edited: every test in `tests/cts/readback.rs` (including
  `an_async_read_carries_its_submit_serial`, `an_async_read_does_not_see_later_work` and
  `dropping_an_unfinished_read_is_harmless`), `tests/cts/timestamps.rs`, `tests/gpu.rs`,
  `tests/lost.rs` and `tests/staging.rs`.

**Settings.** None (Steps 1 says why there is no cap).

**Done when.**
- `cargo test -p euc_rhi`; `cargo test -p euc_renderer`; `cargo run -p xtask -- ci`.
- No `create_buffer` call in `src/device.rs` makes a readback buffer.
- Module spec: Implementation status replaces "Each frame's readback makes one staging buffer"
  with the ring, Still to do drops "a readback ring (RHI-22)", and the Upload staging ring
  section gains the readback ring's rules beside staging's. This build spec's Where the code
  stands and a Built paragraph; `progress.md`'s RHI row; status `review`.

**Review.**
- Protected area (`engine/crates/*/euc_rhi*/**`): the architect signs off before merge. Check
  that no chunk is used in a submit while mapped or map-pending; the three-part retire rule; no
  mapped view outlives `try_take`; the ring's lock is never held across `queue.submit`,
  `map_async`, `unmap` or `poll`, and map callbacks take no timeline lock; no `unsafe` and no
  `wgpu` type in the public API.
- What a read sees, its serial, drop, the fill-closure refusal and `MemoryLocation::Readback`
  in place are unchanged, and the existing tests are not edited.
- The upload and readback rings follow one retire rule; no new blocking call; `Readback`'s
  public API only gains the `Future` impls.

Still open:
- Person check: run `tests/cts/readback.rs`, `tests/cts/timestamps.rs` and `tests/lost.rs` on one real GPU backend (Vulkan, D3D12 or Metal); to be carried to VER-23 at marking, not held (sweep-all-e-ruling.md). RHI-22 itself waits on RHI-06.

**Built.** `src/readback.rs`: `ReadbackCore` keeps the bookkeeping without `wgpu`:
- pooled 256 KiB chunks, and a dedicated chunk (64 KiB rounded) for a larger read;
- a LIFO free list and 256-byte slices;
- per chunk, a count of unreleased slices and a pin flag;
- one idle chunk trimmed per frame after 300 frames.

`ReadbackRing` applies it with `MAP_READ | COPY_DST` buffers.
- **Device-path reads.** `start_readback` and `read_texture` record their copy in the ring's
  pending list and then submit. The timeline runs that list right after staging's pending uploads
  in whichever submit comes first, so `serial()` is still the read's own submit.
- **Submits.** Every submit closes the open chunks. `after_submit` maps the unpinned ones whole,
  outside the ring lock.
- **Pass timer.** Its copy goes into a pinned slice inside its resolve submit, so a frame's
  timings take one submit. `end_frame` (through `end_staging_frame`) maps the pinned chunks at the
  newest serial. In-stream slices bump from a chunk of their own, which device-path reads never
  share, and `Timeline::submit_marked_reading` places the slice and records its copy under the
  submit lock as the submit's last command buffer, so no other submit or frame end can map the
  chunk before the copy is in (review B1).
- **Taking and releasing.** A `Readback` holds its slice. `try_take` reads the chunk's map flag
  (set by the map callback), copies the range out, drops the view and releases the slice. The
  last release unmaps the chunk outside the lock, and a slice dropped before its mapping lands
  unmaps it when it lands.
- **Retire rule.** `retire` (from `collect_garbage`) frees a chunk only when its serial has
  completed, it has no slices and it is unmapped. A failed mapping destroys the chunk.
- **Futures.** `Readback` and `TimestampReadback` are `Future`s. Wakers live in one `Wakers`
  table owned by the device's `LossState`: a chunk's map callback wakes its reads, and a loss
  wakes every read.
- **Device loss.** From the loss on, every read not yet taken gives `RhiError::DeviceLost`,
  including one whose bytes had landed (R2). The loss wakes every stored waker under the
  wakers' lock, taken rather than tried, so no wake is lost (review B2). After a loss nothing
  retires; the ring's chunks are freed with the `Device` and the last `Readback`.
- **In place.** `MemoryLocation::Readback` buffers are still mapped in place, and dropping such a
  read still cancels its map.
- **Reporting.** `read_timestamp_pool_async` is gone. `ReadbackStats`, `READBACK_METRICS`,
  `publish_readback`, `Device::readback_stats` and the two `memory_report` rows are new.

Tests:
- 12 CPU-model tests in `src/readback.rs`, including
  `in_stream_slices_never_share_a_chunk_with_device_path_reads`; the invariant test also checks
  that a chunk holding a device-path slice is never pinned and that no chunk is mapped while an
  in-stream copy into it is unsubmitted;
- `readbacks_reuse_chunks`, `readback_future_wakes_on_poll` and
  `dropped_reads_release_their_chunks` in `cts/readback.rs`;
- `pass_timer_makes_no_buffers` in `cts/timestamps.rs`, flat at one chunk over 300 frames;
- `a_pending_read_fails_when_the_device_is_lost` and `a_landed_read_is_refused_after_a_loss` in
  `tests/lost.rs`.

Every earlier test in those files passes with nothing in it edited.

Mutations:

| Mutation | Fails |
|---|---|
| Retire ignores slices | `lost_readback_mappings_drop_the_chunk` |
| Release never unmaps | 4 model tests, `readbacks_reuse_chunks`, `pass_timer_makes_no_buffers` |
| Retire ignores the serial | 2 model tests |
| Pinned chunks mapped at submit | `pinned_readback_chunks_wait_for_the_frame_end` |
| 4-byte slice alignment | `shared_chunk_frees_after_its_last_slice` |
| `Drop` does not release the ring slice (M2) | `dropped_reads_release_their_chunks` |
| The loss wakes nobody (M13) | `a_pending_read_fails_when_the_device_is_lost` |
| In-stream and device-path slices share one bump chunk (B1) | `in_stream_slices_never_share_a_chunk_with_device_path_reads`, `readback_alloc_and_retire_hold_their_invariants` |

The `readback::` and `staging::` CTS tests and `tests/staging.rs` ran 5 times under `--release`
with no failure.

Provisional on: RHI-06 (review).

### RHI-23 Staging telemetry and trim on pressure

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | RHI-06 | review |

**Goal.** A running client shows what the upload staging ring and the readback ring hold, as the
`euc.rhi.staging.*` and `euc.rhi.readback.*` gauges, every frame; it charges those bytes to
`MemTag::GpuStaging`, so they count in the process's budgets and pressure levels as the memory
spec's "GPU staging accounting" asks; and when memory pressure rises to Soft or above, it gives
back the ring's idle chunks at once (`StagingRing::trim`) instead of waiting out their
300-frame idle timer.

**Read first.** RHI module spec: Implementation status (the staging ring, RHI-06; the readback
ring, RHI-22), "Budgets" under Resource model; the memory spec: "GPU staging accounting",
"Pressure" and Implementation status (MEM-13: tags, budgets, scopes, `FrameOwner`). In
`euc_rhi`: `src/staging.rs` (`StagingStats`, `STAGING_METRICS`, `publish_staging`,
`StagingRing::trim`), `src/readback.rs` (`ReadbackStats`, `READBACK_METRICS`,
`publish_readback`), `Device::end_frame`, `staging`, `readback_stats`. In `euc_memory`:
`MemorySystem::try_reserve`, `release`, `scope_pressure`, `PressureScope`. In `euc_client`:
`Client::end_frame`, `end_memory_frame`, `src/overlay.rs` (the metric registry).

**Change.** `euc_rhi`: new `src/staging_memory.rs` and `tests/staging_memory.rs` (its own test
binary: the memory budgets are process-wide); `euc_memory` moves from a dev-dependency to a
dependency (`euc_memory` is core, L0; a downward edge, so `layers.ron` does not change); exports
in `src/lib.rs`. `euc_client`: the client owns a `StagingTelemetry` and runs it in `end_frame`
before the memory frame ends; the overlay registers the staging, readback and telemetry gauges;
new `tests/staging_telemetry.rs` (its own binary, for the same reason). `euc_memory` is not
changed. Not in scope: the `rhi.memory_report` agent command's rows (that command lives in the
MCP crate, which other work is changing), an overlay page for the gauges, charging the rings
from anything but the client (a tool or the studio holding a device charges nothing yet), and a
trim for the readback ring (it has no public trim; its idle chunks still go after 300 frames).

**API.**

```rust
// euc_rhi::staging_memory
pub const STAGING_MEMORY_METRICS: &[euc_diagnostics::MetricDesc]; // charged_bytes, pressure_trims_total,
                                                                  // charge_refusals_total
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StagingTelemetryStats {
    pub charged_bytes: u64,      // held on MemTag::GpuStaging now
    pub charge_refusals: u32,    // reserves refused (the old charge kept)
    pub pressure_trims: u32,     // trims pressure started
    pub chunks_trimmed: u32,     // chunks those trims destroyed
    pub level: PressureLevel,    // the level the last frame read
}
pub struct StagingTelemetry { /* … */ }
impl StagingTelemetry {
    pub fn new() -> Self;
    /// Once a frame, after `Device::end_frame`: charge, read pressure, trim on a rise, publish.
    pub fn end_frame(&mut self, device: &Device, metrics: &euc_diagnostics::Metrics);
    pub fn stats(&self) -> StagingTelemetryStats;
}
impl Default for StagingTelemetry;
impl Drop for StagingTelemetry; // releases what it charged
```

**Steps.**
1. The charge is what the two rings hold alive: `pooled_bytes + dedicated_bytes` of the staging
   ring (CPU-visible upload chunks, or the write-through backing's CPU arenas) plus the same of
   the readback ring (`MAP_READ` chunks). Each frame the telemetry reserves the growth on
   `MemTag::GpuStaging` with `MemorySystem::try_reserve`, or releases the shrink. A refused
   reserve keeps the old charge (the tag is never charged more than was allowed), is counted,
   and reads as Hard this frame; the memory system latches the refusal on the tag's own scope
   as well, unless the growth alone is more than the whole budget.
2. The level is the worse of the global scope's and `GpuStaging`'s
   (`MemorySystem::scope_pressure`), and Hard after a refusal. Another tag's pressure does not
   trim staging: the global scope already reads the process's total, and a tag over its own
   budget is that system's to shed.
3. When the level rises and is Soft or above, `StagingRing::trim` destroys every free pooled
   chunk; a rise again (Soft to Hard) trims again; a level that stays does not, so a client held
   at Soft does not destroy and regrow chunks every frame. A refused charge also trims: the ring
   has outgrown its budget, and the Hard a refusal holds would otherwise never rise again to give
   back chunks that go idle later. In-flight and pinned chunks are not
   touched: they free through retire as before. The charge is then released down to what is left.
4. Publish `publish_staging`, `publish_readback` and the three telemetry gauges into the
   client's `Metrics`, every frame.
5. The client calls it in `end_frame` after the game's frame (the renderer has ended the device's
   frame), before `end_memory_frame`, so the memory frame evaluates this frame's charge. Each
   client charges its own device; in multi-client Play the charges add up on the one tag.
6. Drop releases the charge, so a closed client leaves nothing on the tag.

**Tests.**
- `tests/staging_memory.rs` (on whatever adapter is present; returns early without one):
  - `staging_gauges_follow_the_ring`: uploads that grow the ring past one chunk and a
    readback; after each `end_frame` the gauges equal the rings' stats and the tag's reserved
    bytes equal both rings' live bytes; dropping the telemetry releases them.
  - `pressure_trims_idle_chunks`: grow the ring, let it retire, then give `GpuStaging` a soft
    budget below the charge: the next frame trims every free chunk (pooled bytes 0, trims
    counted, charge down); a frame that stays at Soft trims nothing more; a hard budget that
    refuses growth keeps the old charge, counts the refusal and trims.
- `euc_client` `tests/staging_telemetry.rs`: `staging_gauges_are_published_each_frame`: a
  headless client's frames publish every staging and readback gauge, the capacity gauge
  equals the device's ring, and `GpuStaging`'s reserved bytes follow it.
- Each test is shown to fail under a mutation of the code it covers (listed in the Built note).

**Settings.** None. The trim level is fixed at Soft; a setting for it waits for a game that
needs another.

**Done when.** The tests above pass; `cargo run -p xtask -- check-deps`, `check-server`,
`check-settings` and `check-plan` pass; `cargo run -p xtask -- ci` passes.

**Review.** The charge never exceeds what was reserved; a refusal leaves the tag unchanged;
trim runs only on a rise or a refusal; nothing in the frame allocates per frame beyond the rings'
own work; the telemetry releases its charge on drop.

**Built (review).** `euc_rhi::StagingTelemetry` (`src/staging_memory.rs`) with
`StagingTelemetryStats` and `STAGING_MEMORY_METRICS`; `euc_memory` is now a normal dependency of
`euc_rhi` (it was a dev-dependency), a downward edge from L2 to L0, so `layers.ron` is unchanged
(`check-deps` passes) and `Cargo.lock` does not change. The client owns one, runs it in
`Client::end_frame` before `end_memory_frame`, and the overlay registers the three gauge sets.
`euc_memory` is not changed.

Choices:
- *What is charged.* Pooled plus dedicated bytes of both rings: CPU-visible upload chunks (or the
  write-through backing's CPU arenas, the same size) and `MAP_READ` readback chunks. Readback is
  CPU-visible staging too and has no cap of its own, so leaving it out would hide the less
  bounded of the two. The charge is a diff each frame (reserve growth, release shrink), not a
  per-chunk ledger, so the RHI's hot paths do not touch the memory system's lock.
- *A refusal.* The old charge is kept, so the tag never holds more than its hard budget
  allowed; the uncharged growth is retried next frame. It reads as Hard in the telemetry even
  when the memory system does not latch it (growth larger than the whole budget).
- *Which pressure.* The worse of the global scope's and `GpuStaging`'s. Another tag over its own
  budget is that system's to shed; staging trims only for the process's total or its own tag.
- *When to trim.* On a rise to Soft or above, and on a refusal; never while a level only holds.
  A trim in a frame whose charge was refused releases only, never reserves, so one frame counts
  one refusal (the mutation that re-charged after the trim was caught by the test).
- *Order in the frame.* After the game's frame (the renderer has ended the device frame) and
  before the memory frame ends, so `end_frame`'s levels and `on_frame_pressure` subscribers see
  this frame's charge.

Tests: `tests/staging_memory.rs` (its own binary; both backings on lavapipe; returns early
without an adapter): `staging_gauges_follow_the_ring`, `pressure_trims_idle_chunks` (a soft
budget's rise trims every free chunk; a level held at Soft trims nothing; a refused growth keeps
the old charge with every chunk busy; the next refusal trims what went idle; growth larger than
the whole budget, which the memory system does not latch, still reads Hard and trims).
`euc_client` `tests/staging_telemetry.rs`: `staging_gauges_are_published_each_frame` (every
gauge registered and absent before the first frame, published each of three frames, the
capacity and charge gauges equal to the device's rings, the tag's reserved bytes equal to the
charge, zero after the client drops).

Mutations, each run against the tests above:

| Mutation | Fails |
|---|---|
| No trim | `pressure_trims_idle_chunks` |
| Trim only on a rise | `pressure_trims_idle_chunks` |
| Trim every frame at Soft | `pressure_trims_idle_chunks` |
| Refused growth charged anyway | `pressure_trims_idle_chunks` |
| Refusal not read as Hard | `pressure_trims_idle_chunks` |
| Readback ring not charged | both `staging_memory` tests |
| Drop keeps the charge | both `staging_memory` tests |
| Re-charge after a trim reserves | `pressure_trims_idle_chunks` |
| Client never runs the telemetry | `staging_gauges_are_published_each_frame` |

Provisional on: RHI-06 (review), RHI-22 (review), MEM-13 (done).

Still open:
- The staging and readback rows of the `rhi.memory_report` agent command (the MCP crate was
  off-limits to this change; the rows are already in `Device::memory_report`).
- A trim for the readback ring: it has no public trim, so pressure frees only staging; readback's
  idle chunks still go after `READBACK_TRIM_FRAMES`.
- Charging from tools or the studio, which hold devices without a client.
- An overlay page for the gauges; they are registered and readable, not shown on a page.
- Person check, met (architect, delegated, sweep-all-e-ruling.md): `euc_memory` as a normal dependency, and the per-frame charge from the RHI as the reading of the memory spec's "GPU staging accounting" (no `StagingLedger`); the `euc_rhi` sign-off for #733 given there.
- Person check, met (architect, delegated, sweep-all-e-ruling.md): the trim fixed at Soft and run on a refused charge; no setting wanted.

### RHI-24 Consistent double-destroy reports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | RHI-09 | done |

**Goal.** Destroying a stale handle of any kind the RHI can destroy (buffer, texture, texture view,
sampler, bind group, timestamp pool), whether a second destroy or a destroy after the slot was
reused, logs exactly one `ValidationKind::InvalidHandle` and changes nothing else, in every build.
Today buffers and textures do; `destroy_texture_view`, `destroy_sampler`, `destroy_bind_group` and
`destroy_timestamp_pool` return silently.

**Read first.** Module spec: Resource model, Implementation status, Testing (the seeded-bug row).
`src/device.rs` (the six `destroy_*` calls, `report`, `set_validation`), `src/handle.rs`
(`Pool::retire`), `src/validation.rs` (`ErrorLog`); `tests/cts/lifetime.rs`
(`destroying_twice_is_not_fatal`, `a_stale_handle_never_reaches_the_new_resource`); RHI-09's Built
paragraph above.

**Change.**
- `src/device.rs`: the four calls get `destroy_buffer`'s `else` branch, with the messages
  `"destroy_texture_view on stale handle {view:?}"`, `"destroy_sampler on stale handle {sampler:?}"`,
  `"destroy_bind_group on stale handle {group:?}"` and `"destroy_timestamp_pool on stale handle {pool:?}"`.
  Each of the six destroy calls gets the doc line: "A stale or already destroyed handle logs one
  `InvalidHandle` and is otherwise ignored, in every build and whatever `rhi.validate` says."
- `tests/cts/lifetime.rs`: the tests below. `destroying_twice_is_not_fatal` stays.
- Nothing else: `Pool`, `ErrorLog`, `Retired`, pipelines and layouts are untouched.

**What is reported, where, and when.**
- What: one `RhiValidationError` (code 1, `InvalidHandle`) per stale destroy, its message starting
  with the call's name and naming the handle.
- Where: the device's validation log, read with `Device::take_validation_errors`, counted by
  `validation_error_count` and kept among the newest errors a device-lost report carries. No
  panic, no log line, no `Result`.
- When: debug and release builds, `rhi.validate` on or off. Handle checks are not part of
  `rhi.validate` (`Device::set_validation`: "Handle checks stay on"), as for buffers and textures.
- Cost: a correct program pays nothing new. `Pool::retire` already checks the generation; the
  report runs only on its `false` branch (one `String`, two short locks), never on the recording
  path. It is not compiled out in release, so a device-lost report from the field still shows it.

**API.** None. No signature changes.

**Steps.**
1. The four `else` branches.
2. The doc lines.
3. The tests.
4. Docs.

Decision made: bind group layouts and pipelines are left out. Neither has a destroy call, and
neither is owned by its caller: layouts are interned by description and shared by every caller
that asks for the same one, and pipelines belong to `PipelineCache`, keyed by content. Releasing
superseded pipelines is RHI-25's.

**Tests.** In `tests/cts/lifetime.rs`:
- `every_handle_kind_reports_a_second_destroy`: create one of each of the six kinds and take the
  log. Destroy each once: no errors. Destroy each again: exactly six errors, all `InvalidHandle`, in
  call order, each message starting with its call's name. `validation_error_count` rises by
  exactly six. `memory_report().pending_destroy` is the same after the second round as after the
  first. No panic. The device then submits a frame and reads back a fresh buffer.
- `stale_destroys_report_with_validation_off`: after `device.set_validation(false)`, the same second
  destroys still log six `InvalidHandle`.
- `stale_destroy_after_reuse_spares_the_new_resource`: for a view, a sampler, a bind group and a
  timestamp pool, destroy one, wait idle and collect garbage, create another of the same kind, then
  destroy the old handle again. There is exactly one `InvalidHandle`, and the new object still works
  (a call that uses it succeeds without an error). Do not assert that the slot was reused; on this
  backend it is, and on a native backend the test still holds.

**Settings.** None.

**Done when.**
- `cargo test -p euc_rhi --test cts`; `cargo run -p xtask -- ci`.
- No other crate's test newly logs `InvalidHandle`. If one does, it has found a real double
  destroy: list it in the PR and stop and ask; do not silence it or loosen that test.
- Module spec, Implementation status: one sentence for the promise, and one saying bind group
  layouts and pipelines have no destroy call and why. This build spec gets a Built paragraph, and
  `progress.md`'s RHI row is updated. Status `review`.

**Review.**
- Protected area (`engine/crates/*/euc_rhi*/**`): the architect signs off before merge.
- Misuse is a validation error, never a panic (module rule 1). The success path is unchanged and
  nothing is behind `cfg(debug_assertions)`.
- No behaviour changes beyond the four reports.

**Built.** `destroy_texture_view`, `destroy_sampler`, `destroy_bind_group` and `destroy_timestamp_pool`
log `"destroy_<kind> on stale handle <handle>"` as one `InvalidHandle` on `Pool::retire`'s `false`
branch, as buffers and textures already did; all six carry the doc line. Tests in
`tests/cts/lifetime.rs`: `every_handle_kind_reports_a_second_destroy`,
`stale_destroys_report_with_validation_off` and `stale_destroy_after_reuse_spares_the_new_resource`
(the new view clears, the new sampler binds, the new bind group dispatches and writes, the new pool
resolves and reads back, each with no error). Dropping any one of the four reports fails all three.
No other crate's test newly logs `InvalidHandle` (`xtask ci`). Provisional on: RHI-09 (review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-a.md` A1, with the architect sign-off for `euc_rhi` confirmed (delegated; `reviews/rhi24-pr238-review.md`:15) and the commands outside ci in `ci-logs/done-sweep/extra-b23.log` (no `InvalidHandle` line, exit 0, clean); record `reviews/done-sweep/RHI-24.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### RHI-25 Release superseded pipelines

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | RHI-05 | done |

**Scope (outline).** Pipelines stay in `PipelineCache` for the device's lifetime, so hot reload
([materials-shaders](../../modules/rendering/materials-shaders.md), Hot reload) and long sessions
grow it without bound. Add a release path that the cache owns, not its callers: either a
superseded pipeline released once the frames that used it complete (deferred like every destroy),
or eviction of entries unused for a number of frames. Binding a released handle is a validation
error, never a panic, and the on-disk key index is unaffected. Bind group layouts stay interned
(bounded by distinct descriptions) unless the soak shows growth. Tests: 100 hot-reload swaps leave
`memory_report().pipelines` flat; binding a released handle logs one error.

**Goal.** A pipeline nobody uses any more is freed, so 100 hot-reload swaps or material changes
leave the device's pipeline count and shader modules flat, and nothing a recorded or in-flight
command uses is ever freed. Binding a released pipeline is one `InvalidHandle` error and skips the
draws, in every build.

**Read first.** Module spec: Pipelines and the pipeline cache, Resource model (deferred
destruction), Testing (the soak row), Implementation status (RHI-05, RHI-24, MAT-15, RHI-32).
`src/pipeline.rs` (`PipelineCache`, `Entry`, `lookup_or_insert`, `compile`, `save`),
`src/command.rs` (`set_pipeline`, `EncoderScratch`, `CommandList::into_wgpu`), `src/queue.rs`
(`Queue::submit`, `Timeline::return_scratch`), `src/device.rs` (`collect_garbage`, `retire`,
`memory_report`). [materials-shaders](../../modules/rendering/materials-shaders.md) Hot reload, and
`euc_materials/src/runtime.rs` (`PsoCache`, `Module`, `Slot`, `settle_pending`, `recompile`,
`begin_frame`, `Bound`). RHI-24's decision above (pipelines had no destroy call), RHI-32's Built
paragraph (no allocation while recording), MAT-15 (the compile thread).

**Decision: holds, not idle eviction.** The outline offered eviction of pipelines unused for N
frames. That would free pipelines a caller still means to use (a fallback, a menu's pipeline, a
prewarmed one): binding them later would either be an error for a correct program or recompile
and show fallback visuals, the hitch RHI-D6 exists to prevent. Instead each `get_or_create*` takes
a hold and `PipelineCache::release` gives one back. The cache owns everything after that: it is
content-keyed and shared, so a pipeline two callers asked for lives until both release it; it
defers the free to fence completion; it checks generations; it frees the shader modules with
their last pipeline. A caller that never releases (the renderer's, iso's, UI's fixed pipelines)
behaves exactly as before. What supersedes a pipeline is known only to the code that asked for it,
so that code says so: in-tree, the materials runtime, the only source of hot reload and material
changes.

**Change.**
- `src/pipeline.rs`:
  - `PipelineHandle` becomes a slot index plus generation (`u64`), so a freed slot can be reused
    and an old handle never reaches the new pipeline.
  - `Entry` gains `generation`, `vacant`, `holds`, `recorded` (unsubmitted lists that bound it),
    `last_list`, `last_serial` (newest submit that bound it), `listed` and the content hashes of its
    shaders. Freed slots go on a free list.
  - `get_or_create`, `get_or_create_blocking` and `prewarm` take one hold each, hit or miss.
    `release(handle)` gives one back; at zero the handle goes on the released list. A stale
    handle, or one with no holds, logs one `InvalidHandle`.
  - A released pipeline reads `Failed` from `status`, `"pipeline released"` from `error`, and
    `compiled` refuses it. `key` and `label` answer until it is freed, so a device-lost report
    still names it. Asking for the same description before it is freed takes it back (a hit, no
    compile).
  - `collect(completed)` frees a released pipeline when `holds == 0`, `recorded == 0` and
    `last_serial <= completed`. It removes the key from `by_key`, drops the compiled pipeline and
    vacates the slot. It drops a reference on each shader module and frees a module at zero. A
    ready pipeline's key goes into the on-disk index's known set, so the `.mpso` index is what it
    would have been without the release.
  - A compile that finishes after its pipeline was freed finds the generation changed and drops
    its result.
  - `PipelineUses` (in the encoder's scratch): the pipelines one list bound, noted at most about
    once per list under the entry lock `set_pipeline` already takes. It is settled by the submit
    (`last_serial = serial`), by a drop (no serial), or by `into_wgpu` (the next serial, documented).
    It holds a `Weak` to the cache, so the timeline's scratch pool makes no cycle and MAT-15's
    join on the last handle still holds.
  - `PipelineCacheStats` gains `released`, `freed` and `shader_modules`. `entries` counts live
    slots, so `memory_report().pipelines` falls when pipelines are freed.
- `src/command.rs`: `set_pipeline` notes uses and reports a released handle as `InvalidHandle`
  (`"set_pipeline on released pipeline …"`). `EncoderScratch` carries the `PipelineUses`, begun
  by each encoder.
- `src/queue.rs`, `src/device.rs`, `src/pass_timer.rs`: `return_scratch` takes the submit's serial
  and settles the uses. `collect_garbage` also runs the pipeline cache's collect and counts what
  it frees.
- `euc_materials/src/runtime.rs`: `PsoCache` keeps a pinned flag per pipeline (a stage's standard
  pipelines are pinned) and an epoch bumped by anything that may leave a pipeline unused: a miss,
  a swap or failed pending module, a dropped module, a rebound or removed instance, a resolve
  part replaced, a removed material. At the end of `begin_frame`, when the epoch moved, the sweep
  marks every pipeline a module (active, pending or its resolve part), a bound instance, this
  frame's decals or a stage uses, and releases the unpinned rest. `MaterialCounters` gains
  `pso_live` and `pso_released`.

**API.** `PipelineCache::release(&self, PipelineHandle)`; `PipelineCacheStats::{released, freed,
shader_modules}`; `MaterialCounters::{pso_live, pso_released}`. `PipelineHandle`'s field is
crate-private, so its widening changes no caller.

**Steps.**
1. Generational handles and the free list.
2. Holds, `release`, the released list and what a released handle answers.
3. `PipelineUses`: noting binds, settling at submit, drop and `into_wgpu`.
4. `collect`, with shader module counts and the key index.
5. The materials sweep.
6. Tests, mutations, the allocation bench, docs.

**Tests.**
- `tests/cts/release.rs`: `hot_reload_swaps_leave_pipelines_flat` (100 swaps, each dispatched and
  the old one released while its frame may be on the GPU: pipelines and shader modules flat after
  a warm-up, 100 freed, the last one wrote); `binding_a_released_handle_logs_one_error_and_skips_the_dispatch`
  (also after the slot is reused); `a_recorded_list_keeps_its_pipeline_until_its_submit_completes`;
  `an_open_encoder_keeps_its_pipeline`; `a_dropped_list_gives_its_pipelines_back`;
  `holds_are_counted`; `asking_again_takes_a_released_pipeline_back`;
  `releasing_a_stale_handle_logs_one_error`; `shared_shader_modules_outlive_one_pipeline`;
  `a_pipeline_released_while_compiling_is_dropped_quietly`.
- `src/pipeline.rs` unit tests, with serials set by hand: `released_pipelines_wait_for_their_last_submit`
  (two lists, freed only at the later list's serial, then a reused slot with a new generation)
  and `dropped_uses_free_without_a_serial`.
- `euc_materials/tests/gpu.rs`: `hot_reload_releases_superseded_pipelines` (100 WGSL include
  edits, pipeline count flat after 10, the last edit draws, no validation error) and
  `material_changes_release_superseded_pipelines` (30 graph changes and one back to the first,
  count equal to the start after each).

**Settings.** None. The release is driven by callers and fences, not by a frame count.

**Done when.**
- `cargo test -p euc_rhi -p euc_materials`; `bench_frame_steady_state` within its limits;
  `cargo run -p xtask -- ci`.
- Mutations: the sweep never running, `collect` ignoring unsubmitted lists, `collect` ignoring
  the serial, and binding ignoring the release each fail a named test.
- Module spec Implementation status, this Built paragraph, `progress.md`'s RHI row and section.

**Review.**
- Protected area (`engine/crates/*/euc_rhi*/**`): the architect signs off before merge.
- Recording takes no new lock and allocates nothing in a steady frame: the note reuses the
  scratch's memory.
- No pipeline is freed while `recorded > 0` or before its last submit completes.

**Built.** Built as above. `PipelineCache` counts holds. `get_or_create`,
`get_or_create_blocking` and `prewarm` take one each. `release` gives one back and, at zero,
releases the pipeline. Binding it is one `InvalidHandle` and skips the draws, its status reads
`Failed`, and asking for the same description takes it back until it is freed.
`Device::collect_garbage` (run by `end_frame` and `wait_idle`) frees a released pipeline only
when no unsubmitted command list has bound it and the newest submit that did has completed. Each
list notes the pipelines it binds under the lock `set_pipeline` already took, and the note is
settled at submit with the serial, at drop with none, or at `into_wgpu` with the next one.
Handles carry a generation, so a reused slot never answers to an old handle. Shader modules are
counted and freed with their last pipeline. The `.mpso` key index keeps a freed pipeline's key.
The materials runtime releases a module's pipelines once no module, bound instance, decal or stage
uses them, swept at the frame boundary only after something changed. A stage's standard pipelines
are pinned. `PipelineCacheStats` reports `released`, `freed` and `shader_modules`;
`MaterialCounters` reports `pso_live` and `pso_released`. The tests are listed above. The four
mutations each fail: the sweep off fails both materials tests; ignoring unsubmitted lists fails
two CTS tests; ignoring the serial fails the unit test; binding a released handle fails the
binding test. `bench_frame_steady_state` is unchanged: 33 allocations recording, 445 to 455 a
frame. `record_alloc` passes. No shader or PSO changes: pipeline keys and descriptions are the
same. Provisional on: RHI-05 (done), RHI-32 (done), MAT-15 (done).

Choices:
- Holds, not idle eviction (the Decision above). Eviction would break correct callers that keep a
  pipeline for later, or recompile and show fallback visuals.
- The uses are tracked per list rather than freeing on `submitted()` as buffers do. A list
  recorded before a release but submitted after it is the case "never free what a recorded
  command uses" names. Tracking costs a compare per bind and a push the first time a list binds a
  pipeline, into memory the scratch reuses.
- The materials runtime marks and sweeps rather than counting acquisitions. Modules are taken
  apart, extended and put back in many places, and instances keep drawing with an old module's
  pipelines until the new one is bound. A full mark over modules and bound instances cannot
  release something still drawn. Missing an epoch bump only delays a release.
- A released pipeline stays reachable by its description until it is freed, so an edit undone
  within a frame or two costs no compile.

Still open:
- `ShaderStore` (materials' WGSL by content hash) and an `euc_rhi::ShaderLibrary` keep every WGSL
  text they were given. That is CPU memory a long hot-reload session grows by about one shader
  source per edit. Pruning it is not in this WP.
- The `.mpso` key index never forgets a key (as before this WP). A long editing session adds one
  key per edit to the file.
- A caller that hands a list to `wgpu` through `into_wgpu` and submits it later than the next
  submit relies on `wgpu`'s own reference to the pipeline. Native backends have no `into_wgpu`.
- Bind group layouts stay interned. Hot reload of a material whose layout description changes
  each time would grow them; none of the tests do.

Person checks (delegated, Decision Maker, 2026-12-08, architect): met; the `euc_rhi` sign-off, the generation in `PipelineHandle`, the holds design and the materials sweep (`reviews/done-sweep/batch48-ruling-a.md` A2).

**Spec.** Pipelines and the pipeline cache; Testing, the soak row.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-a.md` A2: MARK; record `reviews/done-sweep/RHI-25.md`, built in #730 (`2cc2b739`), merged tree = #730's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### RHI-26 In-stream readback from command encoders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | RHI-22 | review |

**Goal.** A read recorded in a command list costs no submit of its own. Today every
`Device::read_buffer_async` and `read_timestamps_async` submits to carry its copy, and the
renderer makes two such submits a frame while it times passes or frames. Afterwards
`CommandEncoder::read_buffer` and `CommandEncoder::read_timestamps` record the copy at that point
in the encoder's stream into an in-stream slice of the readback ring (RHI-22), and return a
`Readback` or `TimestampReadback` that lands once the list's submit has finished. The renderer
graph's pass timer and the renderer's frame stamps read this way, so a timed frame is one submit.

**Read first.** Module spec: What to build item 11; Upload staging ring (the readback ring's
rules 1 to 7, rule 3 on in-stream slices); Command recording and threading; invariant 6
(recording allocates nothing). RHI-22's Steps 3 and 8 and its **Built** paragraph (the in-stream
slice and `Timeline::submit_marked_reading`), RHI-32's (`EncoderScratch`, the scratch handed back
by the submit, `mapped_writes`), RHI-25's (`CommandList::into_wgpu` settles at the next submit),
RHI-27's (the in-place read guards) and RHI-23's (`StagingTelemetry` charges what the readback
ring keeps alive: nothing to change). Code: `euc_rhi/src/readback.rs` (`ReadbackCore::alloc`,
`begin_submit`, `end_submit`, `end_frame`, `ReadbackRing::alloc`, `alloc_in_stream`),
`src/queue.rs` (`submit_marked_reading`, `Queue::submit`, `return_scratch`), `src/command.rs`
(`EncoderScratch`, `check_buffer_range`, `resolve_timestamps`, `finish`, `into_wgpu`),
`src/device.rs` (`Readback`, `TimestampReadback`, `ring_readback`, `read_timestamps_async`),
`src/pass_timer.rs`; `euc_renderer/src/graph.rs` (`PassTimer`) and `src/renderer.rs`
(`frame_stamp`, the reads after the frame's submit); `euc_renderer/tests/deferred.rs` (the timing
tests) and `tests/bench_frame_steady_state.rs` (`RECORD_LIMIT` 33).

**Change.**
- `euc_rhi/src/readback.rs`: each chunk counts its in-stream copies not yet submitted. An
  in-stream chunk is mapped by the submit that leaves it closed with none unsubmitted, at that
  submit's serial, not held to `end_frame`; `end_frame` maps one whose last copy was dropped
  unsubmitted. `PendingRead`, the encoder's handle on a copy until its list is submitted.
- `src/command.rs`: `CommandEncoder::read_buffer` and `read_timestamps`; `EncoderScratch` keeps
  the list's pending reads; `into_wgpu` hands them to the timeline.
- `src/queue.rs`: `submit_marked_reading` settles the submitted lists' reads, the pass timer's
  slice and any handed reads with the submit's serial, inside the submit lock and before the
  ring's `after_submit`.
- `src/device.rs`: a `Readback` from an encoder learns its serial at the submit; a read whose
  list was dropped or refused gives an error.
- `euc_renderer`: `PassTimer::resolve` also starts the read in the same encoder, and the frame's
  end stamp list reads its two slots in-stream. Their `start_read`, `read` and
  `PendingPassTimings` are unchanged for callers.

**API.**

```rust
impl CommandEncoder {
    /// Copies `size` bytes of `buffer` from `offset` to the CPU at this point in the stream: the
    /// read sees every command recorded before it in this encoder (and earlier submits) and
    /// none after. No submit of its own; the bytes land once the list's submit has finished.
    /// `offset` and `size` 4-byte aligned, the range inside a `COPY_SRC` buffer, no pass open;
    /// misuse is logged as `EncoderState` and returned as `RhiError::Validation`.
    pub fn read_buffer(&mut self, buffer: Buffer, offset: u64, size: u64)
        -> Result<Readback, RhiError>;
    /// The same for `count` resolved slots from `first` (resolve them earlier in the stream).
    pub fn read_timestamps(&mut self, pool: TimestampPool, first: u32, count: u32)
        -> Result<TimestampReadback, RhiError>;
}
// `Readback::serial()` of such a read is 0 until its list is submitted. A read whose list is
// dropped, refused by `Queue::submit` or never submitted gives
// `Err(RhiError::Readback(..))` from `try_take`, `wait` and `poll`, without waiting.
```

`euc_renderer::PassTimer::resolve` takes `&mut self` (it keeps the read it starts).

**Steps.**
1. `ReadbackCore`: a chunk's `unsubmitted` count rises with each in-stream `alloc` and falls when
   that copy's list is submitted or dropped (`settle(chunk, generation)`; a stale generation is
   ignored). `end_submit(serial)` maps the pinned chunks it closed, and the pinned chunks closed
   earlier, whose count is 0, at `serial`; the rest wait in `pinned`. `end_frame` maps the pinned
   chunks whose count is 0 (their last copy was dropped) at the newest serial. So no chunk is
   mapped while a copy into it is unsubmitted, and a chunk is mapped at the first submit that
   allows it.
2. `ReadbackRing::alloc` with an encoder places the slice and records the copy under the ring
   lock, as now; the count rises in the same lock, so a submit on another thread either sees the
   count or closed the chunk first (then the slice goes to a new chunk).
3. `CommandEncoder::read_buffer`: no open pass, a live handle, `check_buffer_range` with
   `COPY_SRC` (a `MemoryLocation::Readback` buffer has no `COPY_SRC` and is refused; read it with
   `Device::read_buffer_async`), then a ring slice whose copy goes into `self.raw`. The list's
   `EncoderScratch` keeps a `PendingRead` (chunk, generation, the read's serial cell, the ring).
   `read_timestamps` checks the range as `Device::read_timestamps_async` does and reads the
   pool's resolve buffer.
4. `Queue::submit` passes its lists' pending reads to `submit_marked_reading`, which, after
   `queue.submit` and before the ring's `after_submit`, stores the serial in each read's cell and
   settles its count; the pass timer's in-stream slice is settled the same way. A list refused
   by `Queue::submit`, a whole submit refused, a lost device, and an encoder or list dropped
   unsubmitted drop their `PendingRead`s, which settle the count and mark the read abandoned.
   `into_wgpu` hands them to the timeline; its next submit settles them ("Submit it next", as
   RHI-25).
5. `Readback` keeps its serial as a known value (device-path, pass timer, in place) or as the
   cell. `try_take` and `poll` give `Err(RhiError::Readback(..))` at once for an abandoned
   read; `wait` refuses an unsubmitted one with `RhiError::Validation` instead of timing out.
6. Renderer: `PassTimer::resolve` resolves and calls `encoder.read_timestamps(pool, 0, next)`,
   keeping the read; `start_read` hands it on (the device-path read stays the fallback when
   `resolve` was not called), and `read` waits on it. `frame_stamp(pool, 1)` resolves and reads
   in its own list, and the read is queued after the frame's submit.
7. Spec and docs: the readback ring's rule 3, Implementation status, Still to do, this Built
   paragraph, `progress.md`.

**Tests.**
- `src/readback.rs` (CPU model): `in_stream_chunks_map_once_every_copy_is_submitted` (two
  copies in one chunk, a submit between them that carries neither, then each list's submit: the
  chunk maps at the second list's serial and not before); `a_dropped_in_stream_copy_frees_its_chunk`
  (settled by drop: mapped at the next frame end, retired after); the invariant test gains
  in-stream copies submitted late or dropped, and checks no chunk is mapped with an unsubmitted
  copy. `pinned_readback_chunks_wait_for_the_frame_end` is replaced (its rule changed: Step 1).
- `tests/cts/readback.rs`:
  - `an_in_stream_read_sees_work_recorded_before_it_and_not_after`: in one encoder, copy A into
    the buffer, read it, copy B over it, read again: the reads give A and B.
  - `an_in_stream_read_adds_no_submit`: `submitted_serial` rises by one for a list with three
    reads; each read's `serial()` is 0 before and the list's serial after.
  - `a_read_in_a_dropped_or_refused_list_fails_without_waiting`: an encoder dropped, a list
    dropped after `finish`, and a list `Queue::submit` refuses: `try_take` gives
    `Some(Err(RhiError::Readback(_)))`, `wait` returns without timing out, and
    `readback_stats().in_flight_bytes` returns to 0 after `end_frame`, `wait_idle` and
    `collect_garbage`.
  - `in_stream_reads_reuse_chunks`: 1,000 frames of two lists each with two reads, submitted in
    reverse order of recording; bytes match; `grows` flat after frame 10.
  - `in_stream_reads_validate`: an open pass, a misaligned or overflowing range, a buffer without
    `COPY_SRC`, a destroyed buffer, a timestamp range outside the pool: each an
    `RhiError::Validation`, and the list still submits.
- `tests/cts/timestamps.rs`: `in_stream_timestamps_land` (where the adapter has timestamps in
  encoders): write two slots, resolve, read in the same encoder, submit once; the times are
  ordered.
- `euc_renderer/tests/deferred.rs`: `a_timed_frame_is_one_submit` (pass and frame timing on:
  `submitted_serial` rises by the same amount a frame as with timing off, and timings still land).
- Unchanged and passing: every other test in those files, `tests/record_alloc.rs`, and
  `bench_frame_steady_state` at `RECORD_LIMIT` 33.

**Settings.** None.

**Done when.** From `engine/`: `cargo test -p euc_rhi`, `cargo test -p euc_renderer`,
`cargo run -p xtask -- ci`. Module spec: Implementation status gains the in-stream reads; Still
to do drops RHI-26; the readback ring's rule 3 says when an in-stream chunk maps. `progress.md`'s
RHI row; status `review`.

**Review.**
- Protected area (`engine/crates/*/euc_rhi*/**`): the architect signs off before merge. No chunk
  is mapped while a copy into it is recorded and unsubmitted, whatever order lists are submitted
  or dropped in, and across threads; the count is raised and placed under one ring-lock hold.
- Every path that does not submit a list (drop, refusal, loss, `into_wgpu` without a submit)
  settles its reads; none leaves a chunk pinned forever.
- No new blocking call; the ring's lock is not held across `queue.submit`, `map_async` or
  `unmap`; recording a frame without reads allocates nothing new (RHI-32's test and bench).
- What device-path reads see, their serials and the existing tests are unchanged, except the one
  replaced model test.

**Built (review).** `CommandEncoder::read_buffer` and `read_timestamps` place an in-stream slice
of the readback ring and record the copy into the encoder's own `wgpu` encoder, so the read sees
exactly what was recorded before it. The list's `EncoderScratch` keeps a `PendingRead` per read
(the chunk, its generation, a shared serial cell and the ring); `Queue::submit`, `submit_with`
and the pass timer pass their lists' reads to `Timeline::submit_marked_reading`, which, after
`queue.submit` and inside the submit lock, writes the serial into each cell and settles the
chunk's count before the ring's `after_submit`. A `PendingRead` dropped unsettled (encoder or
list dropped, list or whole submit refused, lost device) settles the count, marks the cell
abandoned and wakes the chunk's futures. `ReadbackCore` keeps an `unsubmitted` count per chunk:
`end_submit` and `end_frame` move every closed chunk with a count of 0 to in flight at their
serial, and keep the rest pinned. In the renderer, `PassTimer::resolve` (now `&mut self`) records
the read beside the resolve, `start_read` and `read` use it, and `frame_stamp` reads the end
stamp's two slots in its own list. Measured on lavapipe: a frame with pass and frame timing on
was 3 submits and is 1, the same as an untimed frame.

Choices:
- **Mapped at the first submit that allows it, not held to the frame's end.** The frame-end pin
  existed to keep a chunk unmapped while a copy into it could still be submitted; the count says
  exactly that, so an in-stream read lands as soon as its own submit finishes, `wait` works
  without an `end_frame`, and the pass timer's chunk maps at its resolve submit. This replaces
  the "pinned chunks wait for `end_frame`" rule (module spec, readback ring rule 3, rewritten)
  and the model test `pinned_readback_chunks_wait_for_the_frame_end`; the model test
  `in_stream_slices_never_share_a_chunk_with_device_path_reads` now submits the timer's copy
  before expecting its chunk mapped. In-stream and device-path slices still never share a chunk.
- **Reads return `Result` and also log.** Unlike other encoder commands, a read hands back a
  value, so misuse is returned as `RhiError::Validation` (or `InvalidHandle`) and logged and
  counted as the encoder logs a skipped command; the rest of the list records and submits.
- **A dropped list's read fails at once.** `try_take` and `poll` give `RhiError::Readback`
  instead of `None` forever; `wait` before the submit is a validation error instead of a timeout.
  `serial()` stays `u64` and reads 0 until the submit, so the public signatures are unchanged.
- **`into_wgpu` settles at the device's next submit,** the rule RHI-25 gave the list's pipelines.
  A painter that submits the buffer through anything but `Device::submit_wgpu`, or after another
  submit, can see its submit refused by `wgpu` (the chunk mapped under it); documented on
  `into_wgpu` ("Submit it next").
- **Lists share chunks.** Reads from several lists recorded before a submit bump from one
  chunk, which maps once every such list is submitted or dropped; one chunk per list would cost
  256 KiB per list that reads. So a read can land after a sibling list's submit, not its own, and
  `wait` on it while a sibling is unsubmitted is refused with a validation error instead of a
  timeout. Lists submitted together, as a frame's are, see no difference.
- **Explicit resolve.** `read_timestamps` reads resolved slots, as `Device::read_timestamps_async`
  does; it does not resolve for the caller.
- No new settings, crates, layer edges, shaders or pipelines.

Tests: model `in_stream_chunks_map_once_every_copy_is_submitted`,
`a_dropped_in_stream_copy_frees_its_chunk` and the invariant test with lists submitted late, out
of order or dropped; CTS `an_in_stream_read_sees_work_recorded_before_it_and_not_after` (with an
unrelated submit and a frame end between recording and the list's submit),
`an_in_stream_read_adds_no_submit`, `a_read_in_a_dropped_or_refused_list_fails_without_waiting`,
`a_dropped_list_wakes_its_waiting_future`, `in_stream_reads_reuse_chunks` (1,000 frames, lists
submitted in reverse, `grows` and `memory_report().buffers` flat), `in_stream_reads_validate`,
`a_list_handed_to_wgpu_settles_its_reads_at_the_next_submit`,
`a_read_sharing_a_chunk_with_an_unsubmitted_list_lands_after_it`, `in_stream_timestamps_land`;
renderer `a_timed_frame_is_one_submit` (fails on the old renderer: 3 submits against 1).
`tests/record_alloc.rs` and `bench_frame_steady_state` (`RECORD_LIMIT` 33) pass unchanged.

Mutations:

| Mutation | Fails |
|---|---|
| A closed chunk maps whatever its count | `in_stream_chunks_map_once_every_copy_is_submitted`, `an_in_stream_read_sees_work_recorded_before_it_and_not_after`, `in_stream_reads_reuse_chunks` |
| The renderer reads through `read_timestamps_async` again | `a_timed_frame_is_one_submit` |

Provisional on: RHI-22 (review), and through it RHI-06 (review).

Still open:
- The other features' blocking timestamp reads (`euc_lighting`, `euc_post`, `euc_env_render`,
  `euc_materials`, `euc_vfx`, `euc_geometry`, `euc_ui`) still use `Device::read_timestamps`; each
  can move to the encoder read in its own WP. Not changed here (out of scope, and other agents'
  crates).
- Person check: run `tests/cts/readback.rs` and `tests/cts/timestamps.rs` on one real GPU backend (Vulkan, D3D12 or Metal); to be carried to VER-23 with RHI-22's at marking (sweep-all-e-ruling.md).
- Person check, met (architect, delegated, sweep-all-e-ruling.md): `euc_renderer::PassTimer::resolve` takes `&mut self`; approved, with the `euc_rhi` sign-off for #736.
- Person check, met (architect, delegated, sweep-all-e-ruling.md): no shader, pipeline or material changed (#736's files).

**Spec.** What to build item 11; Upload staging ring (in-stream slices).

### RHI-27 Readback range and in-place read guards

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Readback refuses a range that overflows, and an in-place read cannot lose a submit or
another read. Off the P3b → P4 gate: no in-tree caller reaches these. Filed by the RHI-09 done ruling
(`reviews/done-sweep/conformance-ruling-1.md` C10 and C11).
- `start_readback` (`euc_rhi/src/device.rs`:1955) checks `offset + size` unchecked (it predates the
  WPs); use `offset.checked_add(size).is_none_or(|end| end > raw.size())`. `offset = u64::MAX - 3,
  size = 8` and `offset = 4, size = u64::MAX - 3` wrap past the check today.
- The readback ring's `round_up` (`readback.rs`:119) is checked, or shown unreachable above
  `max_buffer_size`.
- Record which buffers have an outstanding in-place read. A command that writes one is skipped as
  `EncoderState`, as a bad buffer copy is, or refused at submit; either way the rest of the submit
  runs. Today wgpu refuses the whole submit.
- A second in-place read of the same buffer is refused with a validation error. Today its `map_async`
  fails, and dropping its `Readback` untaken unmaps the buffer and cancels the first read.

**Tests.** `readback_ranges_that_overflow_are_refused` (both pairs above, on `read_buffer` and
`read_buffer_async`, giving `RhiError::Validation`),
`a_write_during_an_in_place_read_is_skipped_and_the_submit_runs` and
`a_second_in_place_read_is_refused_and_the_first_lands`.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (readback).

**Built.** `start_readback` checks `offset.checked_add(size)`, so both wrapping pairs are `RhiError::Validation` on `read_buffer` and `read_buffer_async`. The readback ring's `round_up` saturates at `u64::MAX` (every caller passes one buffer's read, far below it). The device keeps the set of buffers mapped by an in-place read not yet taken or dropped. A command that writes one (`copy_buffer`, `copy_texture_to_buffer`, `clear_buffer`, `update_buffer`, `copy_from_staging`) is logged as `EncoderState` and skipped as it is recorded; a list recorded before the read started notes the readback buffers it writes, and `Queue::submit` refuses that list alone, logged, and submits the rest. It holds the set's lock from that check until wgpu has the submit (review S3), so an in-place read started on another thread cannot land between them. `write_buffer` and `write_buffer_with` into such a buffer are refused. A second in-place read of the same buffer is a validation error, so the first lands. Tests in `tests/cts/readback.rs`: `readback_ranges_that_overflow_are_refused`, `a_write_during_an_in_place_read_is_skipped_and_the_submit_runs` and `a_second_in_place_read_is_refused_and_the_first_lands`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row RHI-27; MARK WITH FILING, filed RHI-36 (F1); with the architect sign-off on #589's `euc_rhi` (4fc6c92e, 5102dee6) given retro, and the #589 HOLD closed by 5102dee6 (recheck in the ruling); record `reviews/done-sweep/RHI-27.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### RHI-36 One locked step starts an in-place read

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | RHI-27 | done |

**Goal.** Filed by RHI-27's done ruling (`reviews/done-sweep/batch-m5-ruling.md`, F1), to take near the front of the queue. The
second-read guard is check-then-insert, not one step: `read_buffer_async` calls
`reading_in_place(raw)` (`euc_rhi/src/device.rs`:2648), releases the lock, and `map_in_place`
inserts later (:2715). Two threads reading the same readback buffer in place can both pass the
check, and dropping either read calls `buffer.unmap()` (:1080), which unmaps the buffer under the
other. Make it one locked step: `if !set.insert(buffer.clone()) { refuse }`, under the same lock,
before `map_async`. No engine caller reads one buffer from two threads today.

**Tests.** Two threads race 1,000 times on one buffer, and exactly one read lands each round.

**Review.** `euc_rhi` is protected (architect).

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (readback).

**Built.** `Device::start_readback`, for a `MAP_READ` buffer, claims the buffer in the
timeline's in-place set with one `insert` under the set's lock, and refuses the read when the
buffer was already there. It no longer checks with `reading_in_place` and inserts later in
`map_in_place`. The claim is the read's until it is taken or dropped, as before, and
`map_in_place` no longer inserts. `write_buffer` and the submit-time list check still read the
set through `reading_in_place`, and the submit holds the same lock (RHI-27), so nothing else
changes.

**Tests.** `euc_rhi` `tests/cts/readback.rs::two_threads_racing_for_one_in_place_read_start_exactly_one`:
two threads behind a barrier start an in-place read of one buffer, 1,000 rounds. Each round
exactly one read starts, the other gets `RhiError::Validation`, and the one lands `[1, 2, 3,
4]`. Without the fix the test fails within the first 30 rounds: three runs failed at rounds 21,
5 and 22 with "2 reads started". The 32 readback tests pass.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 19: MARK; record `reviews/done-sweep/RHI-36.md`; built in #976 (970fee4f); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### RHI-37 Timeline values stay within the driver's value difference

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | RHI-10a | done |

**Order.** RHI-37 starts with RHI-10a at `review` (`cargo run -p xtask -- plan --ready --allow-review`): RHI-10a is held until RHI-37 is done, and RHI-37's code fixes what RHI-10a merged, so neither waits on the other (`reviews/done-sweep/batch48-ruling-a.md`, "RHI-10a and the chain").

**Goal.** Filed by the RHI-10a retro review (`reviews/p4-pr895-retro-review.md`, M1 and L1).
Vulkan requires each wait and signal value on a timeline semaphore to differ from the
semaphore's current value, and from any outstanding wait or signal on it, by at most
`maxTimelineSemaphoreValueDifference` (at least 2^31−1; VkSubmitInfo2's value-difference
rules). `euc_rhi_vulkan`'s `Queue::submit` takes fence values from the caller and checks only
that a signal raises its fence, so a safe call (a fence at 0 signalled with `1 << 40`) reaches
`vkQueueSubmit2` out of range; and each queue's semaphore is signalled with the device-wide
serial, so a queue left idle while others submit 2^31 times is signalled past the difference.
lavapipe's limit is so large that ci cannot see either.

**Scope.**
- Read `maxTimelineSemaphoreValueDifference` (`VkPhysicalDeviceVulkan12Properties`) into the
  adapter.
- In `Queue::submit`, under the submit lock and before anything reaches Vulkan, refuse with
  `ValidationKind::FenceOrder` (no serial taken, no fence changed) a signal or wait value more
  than the difference away from the fence's current value (read from its semaphore).
- Keep each queue's semaphore within the difference of the serial it is next signalled with:
  a queue with nothing pending that has fallen more than half the difference behind is raised
  from the host (`vkSignalSemaphore`) to the newest completed serial first, or another rule its
  SAFETY comment names.
- On `VK_ERROR_DEVICE_LOST` from `vkQueueSubmit2`, retire the batch's command pools at the
  serial instead of resetting them; they are destroyed with the device.
- The `queue_submit2` SAFETY comment names the value-difference rules it now relies on.

**Tests.** With the limit as a parameter, so the tests bite on lavapipe: a signal past it is
refused with `FenceOrder`, takes no serial and leaves the fence; a wait past it is refused; an
idle queue's semaphore is raised before a far signal; the existing unit, CTS and `vulkan.rs`
tests pass with the Khronos layer installed and clean.

**Done when.** `cargo test -p euc_rhi_vulkan` with the Khronos layer installed;
`cargo run -p xtask -- ci`.

**Review.** `euc_rhi*` is protected: an architect read of the new checks and SAFETY text.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (Synchronisation), RHI-10a.

**Built (review).** As above, in `queue.rs`, with the limit read into the adapter
(`caps.rs`). On lavapipe with the Khronos layer (1.3.275) on and clean: 51 unit tests, 91 CTS
tests and 21 in `vulkan.rs`.
Provisional on: RHI-10a (done).
Choices:
- **Outstanding waits count too.** Vulkan measures a value against every outstanding wait and
  signal, not only the current value, so a fence and a queue semaphore each remember the waits of
  submits not known complete. A signal is measured from the lowest of those and the current
  value. A wait is measured from the newest signalled value, which is always current or
  outstanding. The driver is asked for a counter only when the cached one is too old to tell.
- **An idle queue is raised to the newest submitted serial**, not the newest completed one: with
  nothing outstanding on its semaphore nobody can wait for a value in between, and `completed`
  reads only queues with pending serials. A raise longer than the limit goes in steps, since a
  host signal has the same rule (VUID-VkSemaphoreSignalInfo-value-03260).
- **A queue held back by the whole difference waits** for what holds it, inside the submit lock:
  its own work, or every queue's when a submit elsewhere waits on it. It takes 2^31 submits
  during one batch.
- **The wait a submit makes for another queue's uploads** moves up to a later value of that queue
  when the uploads' serial is out of range; the later value covers them.
- **A lost submit** also closes its staging chunks at the serial it would have taken, and marks
  the loss before letting go of the submit lock, so no other submit takes that serial.
- **A wait that returns counts as proof.** On lavapipe a counter read can lag behind a
  `vkWaitSemaphores` that has already returned (found by repeating the tests), so what was
  waited for is recorded as finished, on the queues and on fences, whatever the counter says.
- **A finished serial does not prove a fence value.** A batch signals its queue's semaphore and
  its fences in no set order, so a fence can be a moment behind the serial. The difference is
  measured from what the fence itself was read at or waited for.
- **A fence is signalled in value order** (the safety read, C2): a submit that names one fence twice
  in its signals is refused, and so is a signal on a fence whose newest signal another queue made
  and has not finished, unless the same submit waits on that value (both `FenceOrder`). Submits
  on different queues finish in no set order, and VUID-VkSubmitInfo2-semaphore-03882 forbids the
  lower signal coming second.
- **A loss is checked again under the submit lock** (C1), so a submit that waited while another
  lost the device takes no serial.
- **The tests lower the limit and check it themselves.** A test build checks every batch's
  values against the semaphores before submitting, because the layer sees only
  lavapipe's own limit; the loss is injected, because no driver here loses a device.
Still open:
- Person check: an architect read of the checks and `SAFETY` text (`euc_rhi*` is protected). Read
  (architect, delegated: Decision Maker, Opus 5.5; `reviews/rhi37-rhi10b-rhi10c-safety-ruling.md`): accepted
  for `review` once C1 and C2 were met. They are, with C3 and C4. The re-read of `0984c6a`
  signed them off (architect, delegated: Decision Maker, Opus 5.5;
  `reviews/rhi37-rhi10b-rhi10c-reread.md`), on condition that the full `xtask ci` passes at the
  merged head with the Khronos layer clean.
  That check passed on 2026-12-23: the merge batch `73a1cd775`, whose tree is `main`'s at
  `b7a0eda`, with layer 1.4.304 and no message from it
  (`merge-gates/2026-12-23-batch-73a1cd775/`), and the graphics crates again with 1.3.275 at the
  merge, `670f9de`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rhi-reconciled-ruling.md`. Approved; marked with RHI-10a, which was held for it. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### RHI-38 A staged write and an in-place read of one buffer exclude each other

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | RHI-36 | done |

**Goal.** Filed by the RHI-36 review (`reviews/p4m-pr976-review.md`, F1 and N1). `write_buffer`
and `write_buffer_with` refuse a buffer with an in-place read outstanding through
`checked_write`'s `reading_in_place` check (`euc_rhi/src/device.rs`:1778), but take the set's
lock only for that check, and the staging enqueue (`staging.rs`:522) comes after. A read on
another thread can claim and map the buffer in between: the staged copy then lands in a mapped
buffer, and wgpu refuses the whole submit. Make the two exclude each other, most likely by
skipping or refusing a staged copy into a claimed buffer at submit time under the `in_place`
lock, which `Queue::submit` already holds (`queue.rs`:606-639) and `flush_uploads` and
`submit_raw` do not. Fold in N1: a panic between `start_readback`'s claim and building the
`Readback` (in `flush_uploads`) leaves the buffer claimed for good; an unwind guard releases it.

**Tests.** A write thread and a read thread behind a barrier on one buffer, 1,000 rounds: no
backend error and no lost submit. A panic after the claim leaves the buffer readable again.

**Review.** `euc_rhi` is protected (architect).

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (readback).

**Built.** Exclusion at the check, not a submit-time skip: the staging ring's pending
copies are one `wgpu::CommandEncoder`, so one copy cannot be taken out of it at submit time. The
device's in-place set is now `queue::InPlace` (still `Timeline::in_place`, the same leaf lock):
`reading`, the buffers mapped in place, and `writing`, a count per `MAP_READ` buffer of staged
writes between their check and their queued copy. `checked_write` tests `reading` and registers
the write in one locked step and returns a `StagedWrite` guard that `write_buffer` and
`write_buffer_with` hold across `upload_buffer`, fill included, and that unregisters on return,
error or unwind. `start_readback` refuses a buffer with a registered write (a `Validation` error,
"the buffer has a staged write being queued") in the same locked step as its RHI-36 claim. So a
write's copy is either queued before the read's claim, and the read's `flush_uploads` submits it
ahead of `map_async`, or the write is refused; no staged copy is queued into a mapped buffer. The
lock is never held across the enqueue, so a fill that uploads again does not deadlock, and no
lock edge is added (no new nesting; the existing `in_place → submitted` order in
`Queue::submit` is unchanged, the #1033 review's N1). The RHI-36 review's N1: a
`ClaimGuard` holds the claim from the check until `map_in_place` returns the `Readback`, and an
unwind in between (in `flush_uploads`) releases it. Tests:
`a_staged_write_and_an_in_place_read_on_two_threads_exclude_each_other` (CTS `readback`, 1,000
barrier rounds alternating `write_buffer` and `write_buffer_with`, the #1033 review's C3: refusals are `Validation`, a flush while the read is mapped logs no error, a read
that started sees the write if the write returned `Ok`, and every `Ok` write lands) and
`claim_tests::a_panic_after_the_in_place_claim_leaves_the_buffer_readable` (unit, through a
test-only hook that panics after the claim). Without the read-side check, or without the write's
registration, the race test fails within its first three rounds (four runs) with wgpu's "Buffer … is still mapped" on the
submit; so does dropping `write_buffer`'s registration before its enqueue (rounds 0, 10 and
20 in three runs); without the guard's release the unit test's second read is refused.

**Still open.** A read refused because a write is being queued is a new `Validation` refusal; a
caller that writes and reads one readback buffer from two threads retries it (no engine caller
does).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-e-1033-ruling.md` row 2: MARK; built in #1033 (`fd4d204c1`), reviewed in `reviews/p4m-pr1033-review.md` (its conditions met: C3 in the race test and its mutation, C4 the base below); the `euc_rhi` change approved there (architect, protected); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### RHI-28 Staging failure paths and size arithmetic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | RHI-06 | review |

**Goal.** Off the P3b → P4 gate. Filed by the RHI-06 conformance ruling (`reviews/done-sweep/conformance-ruling-4.md` N11, N12).
- A fill that fails or panics never uploads bytes it did not write: the destination range gets zeros,
  or the copy is made harmless, and the failure is reported. Today `StagingRing::stage` records the
  copy (`euc_rhi/src/staging.rs`:1187) before the fill, so a `get_mapped_range_mut` error (:1227 to
  :1231) or a panicking fill caught by the job runner uploads whatever the chunk range last held.
- Every size and offset a caller passes to `write_buffer_with`, `StagingRing::alloc`, `write`,
  `write_texture` and `copy_from_staging` is checked with `checked_add` and `checked_mul`, and an
  overflow is a validation error, not a panic: `checked_write` (`device.rs`:1159 to :1160),
  `round_up` (`staging.rs`:266) and `copy_from_staging` (`command.rs`:1523) compute unchecked today.
- `write_buffer_with` checks `alive()` as `write_buffer` does.

**Tests.** `a_panicking_fill_uploads_no_stale_bytes` (both backings, under `catch_unwind`: write a
known pattern, recycle the chunk, panic in a second fill to the same destination, submit, read back
no bytes of the first pattern); `absurd_sizes_are_errors_not_panics` (`u64::MAX` sizes and offsets on
each entry point). A concurrent destroy test may be added if it is cheap (N12).

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (staging).

**Built (review).** `StagingRing::stage` runs a fill into scratch before any slice is placed or copy recorded, and maps a mapped chunk's range before recording its copy, so a fill that panics or fails, or a map that fails, records no copy and no upload carries bytes it did not write. A slice is bounded by the device's `max_buffer_size` before any scratch is taken. `checked_write`, both `round_up`s, `TexelLayout::new` and `copy_from_staging` use checked or saturating arithmetic, so `u64::MAX` sizes and offsets are validation errors, not panics. `write_buffer_with` checks `alive()` as `write_buffer` does. Tests: `tests/cts/staging.rs::a_panicking_fill_uploads_no_stale_bytes` (both backings under `catch_unwind`; it fails on the old order) and `absurd_sizes_are_errors_not_panics` (`write_buffer`, `write_buffer_with`, `alloc`, `write_texture`, `copy_from_staging`). The concurrent destroy test (N12) is not added.

### RHI-29 Bound the CTS readback waits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | RHI-02 | done |

**Goal.** Off the P3b → P4 gate. Filed by the RHI-02 fix review (`reviews/sweep-fixes-pr527-review.md` W9). The CTS readback and
timestamp helpers spin on `yield_now` with no bound (`euc_rhi/tests/cts/readback.rs`:9 to :17 and
:320; `tests/cts/timestamps.rs`:208 and :363). They do not sleep, but each hangs if a readback
never lands. Bound them by rounds, as `READBACK_ROUNDS` does in `tests/gpu.rs`, with a failure
message that names the bound.

**Tests.** The CTS suite still passes on the software adapter.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

**Built.** `tests/cts/util.rs` has `READBACK_ROUNDS` (8) and `until_landed`, which polls, tries and waits for idle at most that many times and then panics naming the bound. The CTS readback helper, its timestamp read, the resolved-pass wait and the async timestamp read use it in place of unbounded `yield_now` spins. The CTS suite passes on the software adapter (432 tests).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row RHI-29; with the architect sign-off on #589's `euc_rhi` given retro; record `reviews/done-sweep/RHI-29.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### RHI-30 Device-loss review follow-ups

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | RHI-08 | done |

**Goal.** Off the P3b → P4 gate. Filed by the RHI-08 done ruling (`reviews/done-sweep/batch20-ruling-a.md` A1, F1), from the three
follow-ups in `reviews/rhi08-device-lost-review.md`. (a) An expected-panic scope, so
`euc_platform`'s hook does not write a `Panic` crash report for a loss that is recovered; today every
recovered loss counts as a crash in telemetry. (b) Record that a `PassMark` hit its 16-pipeline cap,
and keep the last 16 pipelines rather than the first 16. (c) A `cfg(test)` fault hook that drives
`Timeline::wait` and the staging ring through a panicking poll.

**Tests.** A recovered loss writes no `Panic` report; a pass over the cap records it and keeps the
last 16; the fault hook's panicking poll becomes a loss in `Timeline::wait` and the staging ring.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (device loss).

**Built.** (a) `euc_platform::catch_expected` is `catch_unwind` with the crash handler's report held instead of written: the returned `ExpectedPanic` drops it on `recovered()`, and writes it on `resume()` (which then unwinds) or when dropped without either; a panic the call catches itself is reported as before. `LossState::guard`, which every `wgpu` poll goes through, uses it, so a panic that comes with a loss writes no `Panic` report (the loss's own `DeviceLost` report is the client's, as before) and any other panic is reported and goes on unwinding. The previous hook (the message on stderr) still runs. In a build with `panic = "abort"` (a game's release profile may set it) the hook writes the report at once instead of holding it, since the process aborts as soon as the hook returns and nothing can recover (review A-S3); the choice is `holds_report`, unit-tested as `an_abort_build_writes_an_expected_panics_report_at_once`, since the engine's test profiles unwind and cannot run the abort path itself. (b) `PassMark::dropped` counts the pipelines the 16 cap dropped, and the mark keeps the 16 most recently bound distinct pipelines, oldest first (a rebound pipeline moves to the end). `LostPass::dropped_pipelines` and the attachment's `pipelines_dropped` carry the count. (c) A `cfg(test)` fault hook on `LossState`, `fail_next_poll`, makes the next poll mark the loss and panic, as `wgpu` 30 does on a hal loss. Tests: `euc_platform`'s `an_expected_panic_that_is_recovered_writes_no_report` (a child with the crash handler: a recovered panic writes nothing, a resumed one and one caught inside the call write theirs); `lost::tests::a_recovered_loss_writes_no_panic_report` (a child of the rhi test binary with the crash handler loses its llvmpipe device through the fault hook and then panics once without a loss: one report, the bug's; it fails with the guard dropping the `ExpectedPanic` instead of recovering it); `a_pass_over_the_pipeline_cap_keeps_the_last_ones_and_counts_the_rest`; `the_fault_hook_turns_a_timeline_wait_into_a_loss` (`Timeline::wait`, retried until a wait polls since a finished serial returns before polling, and `wait_idle`) and `the_fault_hook_turns_a_staging_poll_into_a_loss` (a full chunk closed and finished but not retired, so the next full-chunk slice polls). They ran on llvmpipe here; without an adapter the device tests return early.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row RHI-30; with the architect sign-off on ce236f4 (`euc_rhi`) and 00ac9e9 (`engine/layers.ron`) given retro; record `reviews/done-sweep/RHI-30.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### RHI-31 The crash marker survives a lost device

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | RHI-19, RHI-08 | done |

**Goal.** Off the P3b → P4 gate. Filed by the RHI-19 done ruling (`reviews/done-sweep/batch20-ruling-a.md` A2, F2). `Client::draw` calls
`mark_first_frame` after `present` even when that frame lost the device, and `recover_device`'s
`drop(old)` clears the marker through `CacheInner::drop`, so a blob that makes the driver reset on
frame 1 is handed to the recovered device again. `mark_first_frame` and `Drop` keep the marker when
the device is lost, and the marker is cleared on frame 1's fence.

**Tests.** `simulate_loss` before the first frame, then the next device reports `CrashMarker`.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (pipeline cache).

**Built.** The pipeline cache holds its device's timeline. `mark_first_frame` does nothing on a lost device; otherwise its first call notes the newest submit, and the marker is removed once that submit's fence has completed, by that call or a later one (the client calls it every frame). The cache's close keeps the marker when the device is lost, so `recover_device`'s drop no longer clears it. Tests in `tests/gpu.rs`: `a_lost_first_frame_keeps_the_marker` (`simulate_loss` before the first frame; the next device reports `CrashMarker` and gets no blob) and `the_marker_clears_on_the_first_frames_fence`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row RHI-31; with the architect sign-off on #589's `euc_rhi` given retro; record `reviews/done-sweep/RHI-31.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### RHI-32 Command recording without allocating

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** Filed by REND-30. Recording a command list allocates nothing of the RHI's own once
frames repeat: a pass on a target it drew into before makes no texture view, a check reads a
resource's description where it is kept instead of copying it, a pass's attachment lists live
on the stack, and the encoder's lists (breadcrumbs, tracked barrier states, readback writes)
are reused from the last submitted list. What `wgpu` 30 allocates inside its own calls stays,
and is listed with the reason it cannot go without changing `wgpu`. Gate: `euc_renderer`'s
`bench_frame_steady_state` with `RECORD_LIMIT` at the new measured figure (171 before), and a
test in `euc_rhi` that fails if the RHI allocates per command.

**Read first.** Module spec: "Command recording and threading", "Memory layout and hot path
rules", invariant 6 ("Recording allocates nothing on the heap"), "Device loss" in the
Implementation status (breadcrumbs). REND-30's and REND-11's **Built** paragraphs in the
renderer build spec, and `euc_renderer/tests/bench_frame_steady_state.rs` (the zones it counts,
`RECORD_LIMIT`). `src/command.rs` (`begin_render_pass`, `attachment_view`, `breadcrumb`,
`set_pipeline`, `indirect_buffer`, `texture_barrier`, `check_buffer_range`, `finish`),
`src/device.rs` (`make_view`, `buffer_desc`, `texture_desc`, `TextureEntry`, `submit_with`),
`src/queue.rs` (`Timeline::submit_marked_reading`, the breadcrumb deque, `Queue::submit`),
`src/lost.rs` (what a loss reads from the breadcrumbs). Module rule 3 on `unsafe`: none is
needed or added.

**Change.** `euc_rhi`: `src/command.rs` (the unboxed pass, stack attachment lists,
`MAX_COLOR_ATTACHMENTS`, `EncoderScratch`, reused breadcrumbs, borrowed checks), `src/device.rs`
(attachment views kept per texture, `with_buffer_desc`, `with_texture_desc`,
`take_encoder_scratch`), `src/handle.rs` (`Pool::get_mut`), `src/queue.rs` (the breadcrumb ring
over kept slots, the scratch pool), `src/pass_timer.rs` (its submit hands its scratch back),
`tests/record_alloc.rs` (new, without libtest's harness), `euc_memory` as a dev-dependency.
`euc_renderer`: `tests/bench_frame_steady_state.rs` (the limit and its comment). No public
signature changes; no shader, pipeline or setting changes.

**API.**

```rust
/// Most colour attachments a render pass takes: WebGPU's and every backend's limit. A pass
/// with more is a validation error and is skipped.
pub const MAX_COLOR_ATTACHMENTS: usize = 8;
// Everything else is crate-private: `Device::attachment_view(texture, mip, layer)`,
// `Device::with_buffer_desc` / `with_texture_desc(handle, |desc| ..)`,
// `EncoderScratch` (taken by `CommandEncoder::new`, handed back by the submit),
// `PassMark::copy_from`, `Pool::get_mut`.
```

**Steps.**
1. Measure first: the bench's zones in debug and release, and a one-off trace of every
   allocation inside `euc.render.record` with its backtrace (a counting allocator that
   records stacks; not committed), so each allocation is named before it is removed.
2. Attachment views: `TextureEntry` keeps the single-mip, single-layer views render passes made,
   by (mip, layer), and drops them with the texture. `begin_render_pass` asks the device for the
   kept view and makes one only the first time.
3. Checks read descriptions in place (`with_buffer_desc`, `with_texture_desc`) and copy a label
   only for an error message: indirect draws, barriers, attachment usage, buffer ranges, clears,
   staging copies.
4. `begin_render_pass` holds the views and `wgpu` attachments in arrays of
   `MAX_COLOR_ATTACHMENTS`; a pass with more is logged and skipped. The open pass is held
   unboxed. Pass timestamps are checked without a list.
5. The encoder's lists live in an `EncoderScratch` the device keeps: breadcrumbs (a mark from an
   earlier list is reused, name and pipeline list cleared, so its memory is kept), tracked
   texture states, open splits and readback writes. A submit hands each list's scratch back,
   emptied, with its readback buffers let go; at most 64 are kept.
6. The timeline's breadcrumb ring keeps its 64 slots and copies each submit's marks over the
   oldest slot's kept marks (`PassMark::copy_from`), so a submit no longer moves its list into
   the ring and the encoder gets its marks back at once.
7. Measure again; set `RECORD_LIMIT` to the figure and say in the bench what is left and why.

**Tests.** `command::tests::attachment_views_are_kept_per_mip_and_layer` (five passes on three
(mip, layer) pairs keep three views, each clear lands in its own mip and layer, the views go
with the texture); `command::tests::reused_breadcrumbs_carry_only_their_own_pass` (a list after
a submitted one has its own name and no stale pipelines, over the kept marks' memory);
`command::tests::too_many_colour_attachments_skip_the_pass`;
`queue::tests::the_breadcrumb_ring_reuses_its_slots_and_keeps_only_each_submits_passes` (past
64 submits a narrow submit lands in a wide one's slot, and the loss snapshot shows exactly its
passes); `tests/record_alloc.rs` (a frame of a compute pass and two render passes on a mip and a
layer with depth, pipelines, groups, vertex and index buffers, direct, indirect and
indirect-count draws: every steady frame allocates alike, barriers and breadcrumbs allocate
nothing, and twice the commands add at most two allocations a pass, `wgpu`'s list growth; on the
old encoder it fails, 489 allocations a frame against 38). The bench's limit.

**Settings.** None.

**Done when.** From `engine/`: `cargo test -p euc_rhi`, `cargo test -p euc_renderer --test
bench_frame_steady_state` (and by hand with `--release`), `cargo run -p xtask -- ci`.

**Review.** No view is made in a steady frame and none outlives its texture; a reused mark never
reports another pass's name or pipelines; a device-lost report still names the right passes;
nothing on the error paths changed what is reported.

**Built.** Measured on lavapipe, `bench_frame_steady_state`, allocations a frame by
zone. Debug: `record` 171 → 33, `execute` 304 → 144, whole frame 604..606 → 444..454. Release:
`record` 131 → 33, `execute` 260 → 140, whole frame 452..454 → 332..342, and `Renderer::render`
0.39 ms → 0.35 ms median. The release trace named every one of the 131: views made per
attachment, 50 (`make_view` reaches `wgpu`'s `create_view` and an error scope each time);
description copies, 26 (16 indirect-draw checks, 10 attachment checks); `begin_render_pass`'s two
lists and the boxed pass, 12; breadcrumbs, 10 (a name per pass, a pipeline list per pass, the
list's growth). All 98 are gone. Debug counted 40 more of the same calls because `wgpu-core`
built with debug assertions captures a backtrace on each snatch-lock read (`LockTrace`), which
`create_view` takes; those went with the views.

What is left is `wgpu` 30's, 33 a frame for four render passes, the same in debug and release:
for each render pass, the `wgpu` backend's attachment list (`collect` in
`CoreCommandEncoder::begin_render_pass`), `wgpu-core`'s resolved attachment list (`Cow::Owned`
in `command_encoder_begin_render_pass`), the label's copy (`BasePass::new`), and the boxed
dispatch pass; then the growth of the pass's command list, new for every pass (the first
`set_pipeline` and the next few vertex, index and draw commands), and at the pass's end its
move into the encoder's command list and a spilled `SmallVec` for passes with more than one
colour target. None can go from outside: `wgpu`'s pass API takes a descriptor and builds a new
pass object with empty lists each time, and has no way to hand it kept ones. Only a change to
`wgpu` (reusable pass encoders) or the native backends (RHI-10 on) can take them away. Passing
no label would save the copy, one a pass, and lose pass names in GPU captures and `wgpu`'s
messages; that is a person's call.

Choices:
- **Views kept on the texture, not in a cache of their own.** The view lives exactly as long as
  the texture, needs no eviction, and a destroyed texture's views go with its entry when it is
  freed after the GPU is done. A texture keeps at most one view per mip and layer it was drawn
  into.
- **Scratch handed back by the submit, not by the encoder.** A submitted list's breadcrumbs go
  to the ring by copy, so the encoder's marks come back at the submit: a steady frame records
  without allocating from its second frame, not after 64 submits fill the ring. The ring's own
  slots keep their marks' memory and stop allocating once each has seen the widest submit. A
  list dropped without submit takes its scratch with it.
- **A fixed cap of eight colour attachments.** It is WebGPU's and `wgpu`'s limit, so no pass
  that worked before is refused; above it the pass was already refused by `wgpu`, now by the
  RHI with a clear message.
- **The bench's limit is the figure, not headroom.** `RECORD_LIMIT` is 33: anything the RHI
  starts allocating again fails it; a `wgpu` upgrade that moves it needs a new trace.

Provisional on: REND-30 and REND-11 (done), whose bench this tightens.

Still open:
- `wgpu`'s per-pass allocations, above. The submit zone still allocates two short lists per
  `Queue::submit` and `wgpu`'s own submit work; encoder creation allocates inside `wgpu`.
- Pass labels: pass none to `wgpu` in shipping builds to save one allocation a pass (a person's
  call).

Person checks (delegated, Decision Maker, 2026-12-08, architect): met; PSO and material hashes unchanged in the base ci; the `euc_rhi` to `euc_memory` dev-dependency approved (`reviews/done-sweep/batch48-ruling-a.md` A3).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-a.md` A3: MARK; record `reviews/done-sweep/RHI-32.md`, built in #716 (`4264c1ba`), merged tree = #716's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### RHI-33 A WebGPU device on the page

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | PLAT-24 | done |

**Goal.** The RHI makes its device without blocking. `Instance::new_async`,
`Instance::adapter_for_surface_async` and `Instance::create_device_async` await the browser's
promises. In a browser, `BackendPreference::Auto` there asks for WebGPU when `navigator.gpu`
gives an adapter, and WebGL2 (2D only) when it does not, as Ollie decided on 2026-11-27.
`euc_client::run` opens the window on the page, awaits the device in a `wasm-bindgen-futures`
task, and only then makes the game; everything after creation stays synchronous. wgpu gets its
`webgpu` feature beside `webgl`. On native the async calls do what the blocking ones do, and the
blocking ones are unchanged.

Until RHI-34, the page asks for `BackendPreference::Gl` (the client's `PAGE_BACKEND`). Every
resource creation pops its error scopes with `pollster::block_on`. On WebGPU that future resolves
only when the browser's task queue runs, so the wait never returns, and a 2D game that draws
today in Chrome (which has WebGPU on Windows, macOS and ChromeOS) would hang at its first buffer.
RHI-34 removes those waits and sets `PAGE_BACKEND` to `Auto`. RHI-33 builds the choice and the
non-blocking path to it.

**Read first.** [web-play.md](../../web-play.md) ("Graphics"). Module spec: Implementation status
"WebGL2 in a browser (PLAT-24)", and "Device loss", which lists async recovery for the web as not
built. PLAT-24's **Built** paragraph in the platform build spec. `euc_rhi/src/device.rs`:
`BackendPreference::backends`, `Instance::new`, `adapter_for_surface`, `create_device`,
`Device::from_adapter`. `euc_client/src/client.rs`: `Client::open`, `window_device`,
`recover_device`. `euc_client/src/run.rs`: the wasm32 `run` and `Runner::resumed`.
`euc_client/src/web.rs`. In wgpu 30: `util::new_instance_with_webgpu_detection`, and the `webgpu`
backend's `enumerate_adapters`, which awaits `navigator.gpu.requestAdapter()` and lists that one
adapter.

**Change.**
- `engine/Cargo.toml`: `wasm-bindgen-futures = "0.4"` in `[workspace.dependencies]`. It is
  MIT OR Apache-2.0, already in `Cargo.lock` through wgpu and winit, and is not an async runtime:
  it runs futures on the page's own task queue.
- `euc_rhi/Cargo.toml`: the wasm32 `wgpu` gets `webgpu` beside `webgl`.
- `euc_rhi/src/device.rs`: `BackendPreference::browser_backends`, `Instance::new_async`,
  `adapter_for_surface_async` and `create_device_async`. `Device::from_adapter` is split into an
  async device request (`request_device`) and a synchronous build (`Device::build`), which the
  blocking and async paths share.
- `euc_client/Cargo.toml`: `wasm-bindgen-futures` for wasm32.
- `euc_client/src/client.rs`: `Client::open` is split into `open_window` (settings and window) and
  `OpenWindow::open_on` (the rest, given a device and surface). `window_device_async` and
  `PAGE_BACKEND` exist on wasm32 only.
- `euc_client/src/run.rs`: on wasm32, `resumed` opens the window and spawns the device task; the
  runner makes the game when the task has landed.
- Docs: RHI-34's scope (it sets `PAGE_BACKEND` to `Auto`), the module spec's Implementation
  status, `progress.md`.

**API.**

```rust
impl Instance {
    /// Creates the instance and lists its adapters without blocking. Off the web it is
    /// `Instance::new`. In a browser (wasm32), `Auto` asks for WebGPU when `navigator.gpu`
    /// gives an adapter, which is then listed, and WebGL2 otherwise, whose adapter comes with
    /// a surface (`adapter_for_surface_async`). The blocking `Instance::new` cannot ask
    /// `navigator.gpu`, so in a browser it stays WebGL2.
    pub async fn new_async(desc: &InstanceDesc) -> Result<Instance, RhiError>;
    /// `adapter_for_surface` without blocking: in a browser with no adapter listed yet
    /// (WebGL2), it awaits one for the surface.
    pub async fn adapter_for_surface_async(&mut self, surface: &Surface) -> Option<AdapterId>;
    /// `create_device` without blocking: awaits the device and its queue.
    pub async fn create_device_async(
        &self,
        adapter: AdapterId,
        desc: &DeviceDesc,
    ) -> Result<Device, RhiError>;
}
// Crate-private: `BackendPreference::browser_backends`, `request_device`, `Device::build`.
// euc_client: no public change. Crate-private: `Client::open_window` -> `OpenWindow`,
// `OpenWindow::open_on(device, surface)`, and on wasm32 `window_device_async` and `PAGE_BACKEND`.
```

**Steps.**
1. Features: `webgpu` on the wasm32 `wgpu`. The blocking `Instance::new` keeps `Backends::GL`
   for `Auto` in a browser. Asking for GL alone makes wgpu build a wgpu-core instance, so the
   blocking path is the same as before with the feature on.
2. `BackendPreference::browser_backends`: `Auto` is `BROWSER_WEBGPU | GL`. Every other preference
   keeps its own bits: `Gl` is GL, and Vulkan, D3D12 and Metal are bits a browser does not have,
   so they find no adapter.
3. `new_async` on wasm32 creates the instance with `new_instance_with_webgpu_detection` and those
   backends. That call drops WebGPU when `navigator.gpu` is missing or gives no adapter, as Chrome
   on Linux without a supported driver does. It then awaits `enumerate_adapters`: on WebGPU that is
   the one adapter, and on WebGL2 there is none until a surface exists. Off the web it is
   `Instance::new`.
4. `adapter_for_surface_async` on wasm32 with no adapter listed awaits `request_adapter` with the
   surface, then ranks as `adapter_for_surface` does, through one shared private function. Off the
   web it is `adapter_for_surface`.
5. `request_device(adapter, desc)` holds the features, the limits and the device descriptor, and is
   awaited by `create_device_async`. `Device::from_adapter` blocks on it with `pollster`, as it did
   before. Both then call `Device::build`, which does everything after the device exists:
   callbacks, caps, the pipeline cache, the rings and the timeline.
6. Client: `Client::open` is `open_window`, then `window_device`, then `open_on`, in the same
   order as before. On wasm32, `run`'s `Runner::resumed` calls `open_window`, then spawns a
   `spawn_local` task that awaits `window_device_async`, runs `open_on`, puts the result in a slot
   it shares with the runner, and asks the window to redraw. `window_event` and `about_to_wait`
   take the result from the slot, make the game with `start_game`, and draw from then on. An error
   goes to the console and stops the loop, as `resumed`'s did.
7. `PAGE_BACKEND` is `BackendPreference::Gl` until RHI-34, for the reason under Goal.
8. Out of scope: recovering a lost device stays synchronous (`recover_device` calls
   `window_device`), and that works on WebGL2. Async recovery on a WebGPU page waits for a later
   package (Still open).

**Tests.**
- `device::browser_tests::a_browser_asks_for_webgpu_then_webgl2`: `Auto`'s browser backends are
  `BROWSER_WEBGPU | GL`, `Gl`'s are GL alone, and Vulkan's has no GL and no WebGPU. The blocking
  path's `backends()` off the web is unchanged (`Auto` is `Backends::all()`).
- `tests/gpu.rs::the_async_device_matches_the_blocking_one`, on the software driver: a device from
  `pollster::block_on` of `new_async`, `best_adapter` and `create_device_async` reports the same
  adapter and caps as `Device::headless()`, and a buffer written to it reads back.
- Every existing `euc_rhi` and `euc_client` test passes unchanged.
- The wasm32 path compiles: clippy on `euc_rhi` and on the 2D client for wasm32.

**Settings.** None.

**Done when.** From `engine/`: `cargo test -p euc_rhi`, `cargo test -p euc_client`,
`cargo clippy -p euc_rhi -p euc_client --all-targets -- -D warnings`,
`cargo clippy -p euc_rhi --target wasm32-unknown-unknown -- -D warnings`,
`cargo clippy -p euc_client --no-default-features --target wasm32-unknown-unknown -- -D warnings`,
`cargo run -p xtask -- check-deps`, `check-server`, and `cargo run -p xtask -- ci`.

**Review.** No blocking call runs on the page's path between `resumed` and the game's first frame.
Native `Client::open`, `Instance::new` and `create_device` behave as before. `Auto` through a
blocking call in a browser stays WebGL2. The `PAGE_BACKEND` hold-back is stated in the code and in
RHI-34's scope.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (backends); [web-play.md](../../web-play.md) ("Graphics").

**Built (review).** `euc_rhi` has `Instance::new_async`, `adapter_for_surface_async` and
`create_device_async`; off the web they are the blocking calls. On wasm32, `new_async` asks for
`BackendPreference::browser_backends`: for `Auto` that is WebGPU, then WebGL2, through wgpu's
`new_instance_with_webgpu_detection`. It then awaits `enumerate_adapters`, which lists WebGPU's one
adapter, or none on WebGL2 until a surface exists. The blocking `Instance::new` keeps WebGL2 for
`Auto` in a browser. `Device::from_adapter` blocks on the shared async `request_device`, as it did
before; `create_device_async` awaits it; both then call `Device::build`. `adapter_for_surface` and
its async twin share `rank_for_surface`. The wasm32 `wgpu` names `webgpu` beside `webgl` (the
workspace's default features already had it on). `euc_client::Client::open` is now `open_window`,
`window_device`, then `OpenWindow::open_on`, in the order it had before. On a page, `Runner::resumed`
opens the window and spawns a `wasm_bindgen_futures::spawn_local` task. The task awaits
`window_device_async`, opens the client, leaves the result in a slot it shares with the runner, and
asks for a redraw. `window_event` and `about_to_wait` take the client from the slot and make the
game. `PAGE_BACKEND` is `BackendPreference::Gl` until RHI-34 (reason under Goal), so a page draws on
WebGL2 as before, now through the async path. `wasm-bindgen-futures` 0.4 is a new workspace
dependency (MIT OR Apache-2.0, already in the lock through wgpu, winit and cpal); `check-server`
passes with it.

Tests: `device::browser_tests::a_browser_asks_for_webgpu_then_webgl2`, and
`tests/gpu.rs::the_async_device_matches_the_blocking_one` (same adapter and caps as
`Device::headless()`, and a buffer reads back), on Windows on Intel Iris Xe (Vulkan).

Run on Windows. These passed: `cargo test -p euc_rhi`, except the CTS's
`binding::bindless_capacity_fits_the_constant`, which fails with `OutOfMemory` creating the full
bindless layout on this Intel Vulkan driver and fails the same way on `main`; and every
`euc_client` test. `client_pauses_and_steps_under_play` timed out once at its 10 s wall-clock
deadline under load from parallel builds and passed alone. Clippy on `euc_rhi` and `euc_client`
(all targets) shows only `euc_platform`'s four known Windows-only dead-code warnings. Clippy for
wasm32 is clean on `euc_rhi` and on the 2D client; the 2D client needs `clang` on the PATH for
zstd-sys. `check-plan`, `check-settings`, `check-deps` and `check-server` pass. Not run here: the
full `xtask ci`, which the Linux gate runs, and anything in a browser.

Provisional on: PLAT-24 (review).

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. A 2D game's web build still opens and draws in desktop Chrome through the async
  path (WebGL2, `PAGE_BACKEND`), and an error before the first frame reaches the console.
- The after-RHI-34 person check (the page's device reports `webgpu`, and falls back to WebGL2
  with WebGPU off) moved to RHI-34's Still open (Decision Maker, 2026-11-28, reviews/done-sweep/batch30-ruling.md F4).
- Recovering a lost device on a page stays synchronous through `window_device`. That works on
  WebGL2. On a WebGPU page the canvas already holds a `webgpu` context, so recovery fails and
  reports an error. Async recovery for the web is RHI-34's (reviews/done-sweep/batch30-ruling.md F4).

Architect sign-off (delegated, Decision Maker, 2026-11-28, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `euc_rhi` `Cargo.toml`, `src/device.rs` and `tests/gpu.rs` as changed by 86e6b334, approved, reviews/done-sweep/retro-RHI-33.md.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 16; filing: RHI-34's scope takes async device-loss recovery and the after-RHI-34 person check (F4); carry: the async path in desktop Chrome to VER-23 (P1); record `reviews/done-sweep/RHI-33.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### RHI-34 No blocking waits on WebGPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | RHI-33 | done |

Marked done: `reviews/done-sweep/p4w-batch-a-ruling.md` (delegated, Decision Maker, 2026-12-02). Merged as 50b6c414 (#882); its person check is carried to VER-23.

**Scope.** The RHI pops error scopes with `pollster::block_on` after each creation and waits on
readbacks; on WebGPU those futures resolve only when the browser's task queue runs, so a blocking
wait never returns. On the web, report creation errors from the device's uncaptured-error handler
and finish readbacks (GPU timing, picking, screenshots) on a later frame through `map_async`.
Then set `euc_client`'s `PAGE_BACKEND` to `BackendPreference::Auto`, so a page asks for WebGPU
first (RHI-33 built that choice and held the page on WebGL2 until these waits are gone).
Frame pacing too: `SystemClock` sleeps the thread (RHI-07), and `std::thread::sleep` panics on
wasm32. In a browser the page's animation frames pace the loop, so `kernel.pacing`'s sleep is
off there and the pacer reads the page's clock.
Before `PAGE_BACKEND` becomes `Auto`, a lost device on a page is recovered through the async path
(`window_device_async`), with a test that a page's recovery spawns no blocking wait (added by the
RHI-33 done ruling, `reviews/done-sweep/batch30-ruling.md` F4; `reviews/done-sweep/retro-RHI-33.md` S1).

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (errors, readback).

Expanded in `plans/p4w-rhi34-expansion.md`; ruled by the architect (Decision Maker, 2026-11-30,
`reviews/p4w-rhi34-plan-ruling.md`, approve with conditions C1 to C10). The work, as ruled:
- Every wasm32 device keeps a page's rules (C1): no RHI call waits. The blocking calls
  (`Device::wait_idle`, `Fence::wait`, `Readback::wait`, `TimestampReadback::wait`,
  `read_buffer`, `read_texture*`, `read_timestamps`, `PipelineCache::wait` and the waiting
  branch of `get_or_create_blocking`) return the new `RhiError::WouldBlock`, naming the async
  form, and log one `ValidationKind::Unsupported` record per call site (C3, C4).
- `end_frame` on a page polls instead of waiting for the frames in flight, and `completed` moves
  only through the queue's work-done callbacks (C2).
- On a WebGPU page a resource's creation pushes no error scope: it returns its handle, and a
  failure reaches the error log through the uncaptured-error handler. Pipelines pop their scopes
  on a later poll: `Pending`, then `Ready` or `Failed` with the backend's message (C5). A GPU
  out-of-memory error is logged as `ValidationKind::OutOfMemory` (code 9). On WebGL2 the scopes
  stay, since they have settled when popped.
- The fallback latency provider cannot be turned on in a browser, and `SystemClock::sleep_ns`
  there returns at once, reporting the call (C6).
- A lost device on a page recovers through `window_device_async` on the same backend, with
  nothing drawn or stepped while it is pending; `window_device` is native-only (C7).
- `PAGE_BACKEND` becomes `Auto` in the same PR as the async recovery.
- `xtask web --smoke` plays the fixture on WebGPU (`--enable-unsafe-webgpu`) and on WebGL2
  (`--disable-features=WebGPU`), each with a simulated loss, the backend's console line
  (`euc: gpu backend webgpu|gl`) and zero validation errors before the key press and after
  recovery (C8).

**Built.**
- **Page mode (commit 1).** `page.rs`'s `PageWaits` is on for every wasm32 device. The blocking
  calls (`Device::wait_idle`, `Fence::wait` through `Timeline::wait`, `Readback::wait`,
  `TimestampReadback::wait` and the reads built on them, and `PipelineCache::wait` on a `Pending`
  pipeline) return `RhiError::WouldBlock` ("would block the page's thread; use {0}") and log one
  `Unsupported` record per call site. A refused call has no side effect (`wait_idle` ends no
  staging frame), a lost device answers `DeviceLost` before any refusal, and
  `get_or_create_blocking` returns a cache hit as it stands, so asking again for a pipeline logs
  nothing (the architect review's A1 to A3, `reviews/p4w-pr882-review.md`). `end_frame` on a page polls,
  drops its frame serials and collects garbage, so `completed` moves only through the queue's
  work-done callbacks. On a WebGPU page the four creation sites (`Device::scoped`, the staging and
  readback rings' chunks, pipelines) push no blocking scope: resources return at once and their
  errors reach the log through the uncaptured-error handler, an out-of-memory error as the new
  `ValidationKind::OutOfMemory` (code 9); pipelines push both scopes and stay `Pending` until
  `Device::poll` or `end_frame` reads them with a no-op waker, then `Ready`, or `Failed` with the
  backend's message. On WebGL2 the scopes stay, since they have settled when popped.
  `Device::waits_block` says which. `rhi.low_latency` reads off in a browser, the fallback
  provider cannot be turned on there, and `SystemClock::sleep_ns` on wasm32 returns at once with a
  `debug_assert` and a once-only warning.
- **The page on WebGPU (commit 2).** `PAGE_BACKEND` is `Auto`. `Client::recover_device` is split
  into `begin_recovery` (the summary and report) and `finish_recovery` (renderer, features and
  canvas on the new device). Natively a blocking `window_device` runs between them as before; on
  a page a `spawn_local` task awaits a device on the lost device's backend
  (`BackendPreference::BrowserWebGpu`, new, for WebGPU, which skips wgpu's detection; `Gl` for
  WebGL2), refuses one on another backend, and the runner neither steps the game nor draws until
  `poll_recovery` finishes it; a failure goes through `web::fail`. `window_device` and
  `Client::open` are native only. The client logs `euc: gpu backend <webgpu|gl>` once the page's
  device lands and `euc: gpu device recovered` after a recovery.
- **The smoke.** `xtask web --smoke` plays the fixture in Chromium with `--enable-unsafe-webgpu`
  (`shot-webgpu.png`), then with `--disable-features=WebGPU` (`shot.png`, VER-36's golden). Each
  run requires its backend's line, the fixture's device loss and recovery, `euc: validation errors
  0` before the loss and after the recovery, and frame counts rising from before the loss to after
  it to the frame that drew the key (`euc: the key reached the game (frame N)`). Headless Chromium
  here does not composite a WebGPU canvas, so the WebGPU run judges its pixels only when its shot
  is not one flat colour and otherwise prints that it did not (VER-40 reads the frame back
  instead). `pre-merge.ron` is unchanged; `xtask wasm-test` now also runs euc_rhi's
  `latency::tests::a_browser_never_paces`.
- **Prerequisite fixes the smoke found** (`reviews/p4w-rhi34-smoke-ruling.md`):
  - The 2D path's pipeline checks (`sprites.rs`, `timed_pass.rs`, `resources.rs`, the renderer's
    canvas and `euc_ui`'s quads) fail only on `Failed`, since a page's pipeline is `Pending` for a
    frame. The 3D callers are unchanged (RHI-35).
  - `euc_ui.quads` did not compile on WebGL2 (a `textureLoad` from a depth texture, which naga's
    GLSL cannot express), so the 2D page's UI has not drawn there since UI-06. The new
    `DeviceCaps::shader_depth_loads` is false on GL, and `euc_ui` then builds the shader without
    the scene-depth tap; the bind group layouts are unchanged.
  - `euc_diagnostics`'s crash identity used `std::process::id()`, which panics on wasm32, so a
    page's device loss panicked; it uses 0 there.
  - Chrome gives no WebGPU adapter for a moment after a device is destroyed (`requestAdapter()`
    resolves to null with "A valid external Instance reference no longer exists"), so the page's
    recovery asks up to 20 times, 100 ms apart on the page's timer, logging `euc: gpu adapter retry
    <n>`.
- **Blocking readbacks left to RHI-35.** On a page these now return `WouldBlock` instead of
  hanging: `PassTimings::read` (`euc_renderer/src/graph.rs`), `scene_readback`,
  `Renderer::capture`, and the RHI's `read_buffer`, `read_texture*` and `read_timestamps`.
- **Size (`retro-RHI-33.md` N1).** wgpu's default features include `webgpu`, so the explicit
  feature adds nothing: the fixture's `.wasm` is 9,062.8 KiB with it and without it (before
  wasm-opt).
- Tests: `page::creation_reports_errors_without_waiting`, `blocking_waits_refuse_on_a_page`,
  `end_frame_neither_waits_nor_completes`, `a_broken_pipeline_fails_after_its_pop`,
  `an_oom_on_a_page_is_reported_as_oom`, `a_second_request_for_a_pipeline_logs_nothing`,
  `settings::low_latency_is_off_in_a_browser`,
  `latency::a_browser_never_paces` (wasm32), `euc_ui`'s
  `a_device_without_depth_loads_reads_no_scene_depth` and
  `the_quads_pipeline_without_depth_loads_is_ready`, and the smoke's checks in `xtask`'s
  `web::tests`.

Still open:
- Person check (moved from RHI-33), carried to VER-23 at marking: in desktop Chrome on a machine with a real GPU, the fixture page logs `euc: gpu backend webgpu`, its marker turns green on the key, and after its device loss it logs `euc: gpu device recovered` and draws again; with `--disable-features=WebGPU` it logs `gl` and does the same; record the Chrome version and the OS (`reviews/p4w-rhi34-smoke-ruling.md`). Carried: VER-23's RHI-34 line.

Architect sign-off (delegated, Decision Maker, 2026-11-30, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `euc_rhi` as changed by PR #882 at its merged head, approved, reviews/p4w-pr882-review.md. Merged as 50b6c414, on the full ci at 82876ee2 (`ci-logs/p4w/pr882-ci-82876ee2.log`) and the targeted checks at 470cb337 (`ci-logs/p4w/pr882-targeted-470cb337.log`).


### RHI-35 Audit the 3D renderer against WebGPU's features and limits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | RHI-33, RHI-34 | done |

Marked done: `reviews/done-sweep/p4w-batch-a-ruling.md` (delegated, Decision Maker, 2026-12-02). Merged as 2c1fb629 (#901).

**Scope.** WebGPU has no immediates (push constants), multi-draw-indirect-count, binding arrays or
polygon-mode line. The device asks for them only where they exist and `Caps` says so. Run each 3D
feature (geometry, materials, lighting, environment, post, VFX, characters) on a WebGPU device
with those features off and WebGPU's default limits (storage buffers per stage, bind groups,
workgroup storage), record what fails and why, and file one fix WP per failing feature in its own
module's build spec at milestone P4w, sized there. VER-32 then depends on those fixes.
The audit also moves the 3D blocking readbacks that return `WouldBlock` on a page since RHI-34
(`PassTimings::read`, `scene_readback`, `Renderer::capture`) to the async forms.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (caps), the 3D modules' specs.

**Built (review).** The audit is `plans/p4w-rhi35-audit.md`, accepted by
`reviews/p4w-rhi35-plan-ruling.md` (architect ruling under the owner's standing instruction).
- **The WebGPU profile.** `DeviceDesc::web_profile` asks for only the features WebGPU defines,
  without immediates (`wgpu` counts them as a WebGPU feature, but no browser ships them), and
  exactly WebGPU's default limits rather than the adapter's better ones. It is a no-op on a page.
  `Device::web_profile` says whether a device has it, and the test adapter line names it.
  `EUC_RHI_WEB_PROFILE=1` (`WEB_PROFILE_VAR`) sets it in `DeviceDesc::for_test`, and so in
  `Device::headless_for_test`. Only those constructors and xtask read it, and every test that
  makes its own device description starts from `DeviceDesc::for_test`. There is no setting.
- **What it found.**
  - Run over 16 3D crates' tests: no feature fails for a missing optional feature, since
    immediates, multi-draw-indirect-count, binding arrays and polygon-mode line are all gated on
    `Caps`.
  - The one failing limit is 8 storage buffers per shader stage. 87 pipelines go over it, because
    the scene group's seven are visible to every stage, so `Renderer::new` itself fails.
  - Pipelines that are still `Pending` on a page fail the 3D path's `ready_pipeline` and its
    copies, which no native run can show.
  - The fixes are filed: REND-47 (pipelines settle), REND-48 (the scene group within 3 of the 8),
    then GEOM-28, MAT-24 and CHAR-24, and VER-42 (a ratchet ci on the over-budget pipelines).
    VER-32 depends on all of them.
  - Logs: `ci-logs/p4w/rhi35-audit-*.log`. Pass 1 was rerun and stamped at `863f84145` (on main
    `06088dce`), whose code this PR carries unchanged (`git diff --stat 863f84145 8a5c49c99` is
    `rhi.md` only; the PR was then rebased onto main `f66c11fb`, which touches no device, limit or
    pipeline code), in `ci-logs/p4w/rhi35-pass1-at-head.log` (A0): 93 targets fail, every one on
    the storage limit (fragment 11 and vertex 12 against 8).
  - Passes 2 to 4 kept immediates on, because `wgpu` counts them as a WebGPU feature. Pass 6, at
    `863f84145`, whose code this PR carries unchanged, with the profile as built (no immediates)
    and only the storage limit lifted, passes every test (`rhi35-audit-pass6-no-immediates.log`). Pass 5 is void: the source changed under
    it.
- **The 3D readbacks.**
  - `Renderer::start_capture` returns a `TextureReadback`.
  - `GpuScene::start_read_instances` returns `PendingInstances` (`try_take`, `wait`), and
    `read_instances` is that plus a wait.
  - `PassTimer` already had `start_read`.
  - `euc_lighting`'s `read_radiance_cache` and `pass_timings` are tool and bench reads. On a page
    the first returns `WouldBlock` and the second returns empty, as documented.
  - `Device::simulate_page`, the page-mode hook, is public so other crates' tests can run a page's
    rules (REND-47 needs it). Since REND-47's K1 it is compiled only for tests, through the
    `test-support` feature.
- **Tests.**
  - `the_web_profile_keeps_only_webgpu_features_and_default_limits`.
  - `the_variable_reaches_only_test_devices`, which runs in a child process with the variable set.
    Test devices get the profile (no immediates, 8 storage buffers a stage); `Device::headless`
    does not.
  - `a_started_capture_lands_the_same_image`.
  - `the_accessors_give_what_the_scene_stored`, which now also lands the started read.
  - The radiance cache test's page assertions.
- **Limits of the audit.** It checks features and limits only. It cannot see Chrome's WGSL
  compiler, per-format texture capabilities on a real adapter, or pipelines that settle late;
  VER-32's real WebGPU run is the proof.

Still open:
- WebGPU compatibility mode: Open for a person (renderer spec Risks); not part of this WP.

### RHI-39 The RHI and renderer in a threaded web build

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BUILD-43, RHI-34 | blocked: VER-33 rule (reviews/kern33-threads-ruling.md) |

**Goal.** Under `atomics`, wgpu's web types are not `Send` or `Sync`, because
`fragile-send-sync-non-atomic-wasm` does nothing there. WebGPU objects also cannot cross workers.
Keep every GPU object on the page's thread and make the RHI compile and stay sound there. The
ruling is `reviews/kern33-threads-ruling.md` (Q1).

- **Page-thread handles.** Under `cfg(all(target_family = "wasm", target_feature = "atomics"))`,
  `euc_rhi` wraps its wgpu handles in a page-thread type.
  - The type has `unsafe impl Send` and `unsafe impl Sync`, with `// SAFETY:` comments.
  - Every access checks it is on the thread that made the device, and panics with a message naming
    KERN-33 if not.
  - `_assert_send_sync` holds in this build.
- **Recording on the page's thread.** In this build, `euc_renderer`'s graph records every pass
  there: `max_lists` is 1, and nothing is recorded on `jobs.scope`.
  - CPU preparation that touches no GPU object (culling lists, sorting, instance data) may still
    run on jobs.
  - Audit every other renderer and feature path that calls the RHI from a job. List them in the
    Built paragraph, and move each one or mark it page-thread.
- **No change** on native or in the single-threaded web build.

**Tests.**

- The threaded clippy step compiles `euc_rhi` and `euc_renderer`.
- A `wasm-test` in the threaded build: an RHI call from a worker panics with the message.
- A frame recorded with workers present matches the single-threaded frame. Compare the image hash
  in VER-54's smoke.

**Done when.**

- The threaded 3D fixture draws in VER-54.
- The RHI and renderer specs' Implementation status are updated.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (web); [renderer.md](../../modules/rendering/renderer.md)
(render graph).

**Human review required.** The `unsafe impl Send` and `unsafe impl Sync`, and the thread check.

### RHI-40 Validation-layer crashes on llvmpipe in the gate's GPU tests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | — | done |

**Goal.** Filed by the #1033 gate (`reviews/p4m-pr1033-review.md`, `reviews/p4m-pr1053-review.md`).
GPU test binaries crash with SIGSEGV on llvmpipe (Mesa 25.2.8, LLVM 20.1.2), on main and on
branches alike, so a full `xtask ci` fails about one run in three on a crash no change caused.
On file in `ci-logs/p4m/` are two stacks, both from `client_2d` cores and both inside
`libVkLayer_khronos_validation`, and two crashes not yet attributed (the CTS and `captures`
logs):
- euc_rhi's CTS binary (`b57-2223c702-full-ci-segv.log`; main d8f65f61 crashed 1 run in 15,
  `cts-d8f65f61-loop.log`);
- euc_client's `client_2d`: `get_semaphore_counter_value` ← wgpu poll ← `LossState::poll` ←
  `Readback::wait` ← `Renderer::capture` in `canvas_handle_survives_recovery`
  (`client2d-9af80b42-segv-bt.txt`), and `set_debug_utils_object_name` ←
  `create_render_pipeline` ← `PipelineCache` ← `Canvas2dFeature::register` in
  `streaming_texture_survives_device_loss_as_transparent` on main f9f5d4d5
  (`client2d-f9f5d4d5-main-segv-bt.txt`, `client2d-core-main.log`);
- euc_lighting's `captures` binary (`b19-ca4d8b79-ci-segv.log`; 10 clean runs after,
  `captures-ca4d8b79-loop.log`).
Both stacks are on device-loss or recovery tests, with several devices alive in one
process.

**Scope.**

1. **Attribute the other two crashes first.** Loop euc_rhi's CTS binary and euc_lighting's `captures` binary 300 times each with the layer on, as three loops in parallel like the `client_2d` loops, and 300 times each with `VK_LOADER_LAYERS_DISABLE=~all~`. Take a core and all-thread backtrace of every crash.
   - **If a crash has frame 0 outside the layer, or happens with the layer off,** it is an engine bug. Fix it in the RHI (object lifetimes across a lost device, naming objects of a device being torn down), as the old scope said.
   - **If it is too big to fix here,** file it as its own WP and say so.
2. **Layer version in `gpu.rs`.**
   - `validation_layer()` also returns the manifest's `layer.api_version`, parsed as major.minor.patch.
   - A const `VALIDATION_LAYER_THREAD_SAFE` = 1.4.304 has a comment that cites KhronosGroup/Vulkan-ValidationLayers#4391 and `ci-logs/p4m/rhi40/findings.md`.
   - `Validation::On` carries the version.
   - A layer whose version is older, or whose version cannot be parsed, gives a new `Validation::OnSerial(path, version)`.
   - The `ci:` line names the path, the version and the mode. For example: "the Khronos validation layer 1.3.275 is installed (…); it predates 1.4.304, whose dispatch maps are thread-safe (#4391), so tests run one at a time (RUST_TEST_THREADS=1); install a newer layer (CONTRIBUTING.md) to run them in parallel".
3. **The serial mode in `fn ci`.**
   - In `OnSerial`, ci sets `RUST_TEST_THREADS=1` for every step it spawns, overriding a caller's value. `--resume` gets the same setting.
   - The report records the mode, and the last line names it the way a skip is named: `ci ok (tests serial: validation layer 1.3.275 < 1.4.304)`.
   - Nothing is skipped. The test set and the counts are the same as a parallel run's.
4. **Same function as BUILD-44.** BUILD-44 (require the layer when the caller sets `EUC_REQUIRE_GPU=1`) changes the same function. Build them in one PR, or BUILD-44 first and then RHI-40 at once, so that the runner changes only once.
5. **Never filter.** A newer layer reports messages that 1.3.275 does not.
   - Each new validation error is a real finding. Fix it in RHI-40 if it is small. Otherwise file it with the VUID and the test.
   - Never filter or suppress message IDs, and never downgrade errors to warnings.
6. **Docs.**
   - CONTRIBUTING (Setting up): the minimum version and why, how to install a newer layer (the LunarG SDK's Linux tarball, or a build of Vulkan-ValidationLayers at tag `vulkan-sdk-1.4.304.0` or later, put in `/usr/local/share/vulkan/explicit_layer.d` or named by `VK_ADD_LAYER_PATH`), and that an older layer makes tests serial and slower.
   - CONTRIBUTING (Checks): the new last-line form.
   - `docs/agents.md` ("Say what could not run"): a serial run is said in the PR.
   - Update build-system's and rhi's Implementation status and `progress.md`'s rows.
7. **Not in scope.** No engine lock and no layer settings. No agent downloads or builds a layer: the implementer's attempt was refused by the permission check, which must not be retried or worked around (see "Needs a person"). This is a standing rule for every agent: `reviews/validation-layer-ruling.md`.

**Tests.** `gpu.rs` unit tests:
- version parsing: "1.3.275", "1.4.304", "1.4.363", a missing field and garbage;
- the decision: an old layer gives `OnSerial`, an equal or newer one gives `On`, an unparsable one gives `OnSerial`, and the existing cases are unchanged;
- the line names the version and the mode.

**Done when.**

1. **Attribution is on file:** the CTS and `captures` loops from Scope 1 (300 runs each, layer on and off), with any non-layer crash fixed or filed.
2. **Serial mode, old layer (1.3.275, the gate container as it is today), with `RUST_TEST_THREADS=1`, under three loops in parallel:**
   - `client_2d`: 3,000 runs, 0 SIGSEGV. That is about the 3,300 that showed 4 crashes. At the old rate, a clean 3,000 by chance is about 3% likely.
   - CTS: 300 runs, 0 SIGSEGV.
   - `captures`: 300 runs, 0 SIGSEGV.

   The loop logs go in `ci-logs/p4m/rhi40/`.
3. **`cargo run -p xtask -- ci` passes three times running in serial mode,** each ending `ci ok (tests serial: …)`.
   - The PR records the test step's time in serial mode next to the parallel time above (about 100 minutes), and the test counts, which must be equal.
   - Then set RHI-40 to `review`.
4. **After a person installs a layer at 1.4.304 or later** (see below; any agent may run this):
   - In parallel mode: `client_2d` 3,000 runs, CTS 300 and `captures` 300, each with 0 SIGSEGV.
   - One `xtask ci` ending plain `ci ok`, with the `ci:` line naming the new version.
   - New validation errors are handled as Scope 5 says.

   A person marks RHI-40 `done` only after this step.

Ruling: `reviews/rhi40-fix-ruling.md` (option C, refined); evidence `ci-logs/p4m/rhi40/`.

**Built (review; steps 1 to 3 of Done when).** Attribution: every SIGSEGV in the loops has Ubuntu's 1.3.275 validation layer on the faulting stack (`client_2d` 4 in 3,300, CTS 31 in 300, `captures` 1 in 300 with the layer on), and none happens with it off (`client_2d` 0 in 1,800, CTS 0 in 300, `captures` 0 in 300), so no non-layer crash was found. The fix is the runner change in BUILD-44's paragraph: `gpu.rs` finds the manifest the loader would load, searching the loader's folders in the loader's order (`layer_search_dirs`, the #1070 review's C1), names it and its `library_path` on the `ci:` line (C2), reads its `api_version` against `VALIDATION_LAYER_THREAD_SAFE` (1.4.304), and on an older layer ci sets `RUST_TEST_THREADS=1` on every step and ends `ci ok (tests serial: …)`. Serial mode on the old layer, three loops in parallel: `client_2d` 0 in 3,000, CTS 0 in 300, `captures` 0 in 300; a running test's `/proc/<pid>/environ` held `RUST_TEST_THREADS=1` with the layer mapped. The three serial ci passes, the serial test-step time and the test counts are in the PR. With the 1.4.304 layer, the Decision Maker's full ci at main c4ddb964 ran its test step in parallel with no SIGSEGV; the validation error it logged is filed as POST-32. Step 4 (new-layer loops and a plain `ci ok`) is met; see Done. Evidence: `ci-logs/p4m/rhi40/findings.md`.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (device loss, validation).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-14): `reviews/done-sweep/sweep7-ruling.md` row 1: MARK; built in #1070 (`d446d36a0`, the squash of PR head `5c8d44b25`, whose tree equals the squash's) with BUILD-44, ruled in `reviews/rhi40-fix-ruling.md`, reviewed in `reviews/p4m-pr1070-review.md` (CHANGES, then APPROVE at `571a5629`, C1 and C2 met). Done when 1 to 3: `ci-logs/p4m/rhi40/findings.md` (every SIGSEGV with the 1.3.275 layer on the faulting stack and none with it off; serial on that layer, `client_2d` 0 in 3,000, CTS 0 in 300 and `captures` 0 in 300; three serial `ci ok (tests serial: …)` passes). Done when 4, on the 1.4.304 layer in parallel with the SDK `.so` mapped: `client_2d` 0 SIGSEGV in 3,000 and `captures` 0 in 300 (`rhi40-c2d-new-*`, `rhi40-cap-new-*`, `rhi40-phase3.out`), CTS 0 in 300 (`cts-new-*`), and plain `ci ok` at `571a5629` and at the PR head (`gate-5c8d44b2-parallel-ok.log`), each `ci:` line naming 1.4.304, the `/etc` manifest and the SDK library. The only validation error logged, VUID-VkImageViewCreateInfo-image-04441, was filed as POST-32 and fixed there, never filtered. Base: main `d446d36a0`'s full ci (`ci-logs/dm/main-d446d36a-full-ci.log`: every pre-merge step, resumed twice at the same commit and tree after the container's 2-hour limit, parallel on the 1.4.304 layer with 0 SIGSEGV, `ci ok`, exit 0; Miri not installed and not required).

### RHI-41 The validation layer's errors reach the device's log, and views of copy-only textures are refused everywhere

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | POST-32 | todo |

**Goal.** Filed by the #1076 review (`reviews/p4m-pr1076-review.md`). POST-32 stopped the default
view of a copy-only texture, and `euc_rhi` refuses to bind one, but two gaps remain:
- On the `wgpu` path, the Khronos layer's errors go to the log only. `Device::take_validation_errors`
  never sees them, so a test cannot fail on one: POST-32's VUID was found by reading a ci log.
  (`euc_rhi_vulkan`'s own messenger already sends errors to each device's log.)
- `Device::make_view`, behind `create_texture_view`, still makes a view of any texture, so an
  explicit view of a copy-only texture repeats VUID-VkImageViewCreateInfo-image-04441.
Afterwards, every layer error reaches the device's validation log, and no path makes a view
Vulkan forbids.

**Read first.** POST-32's Built paragraph; `euc_rhi/src/device.rs` (`create_texture`,
`make_view`, `create_bind_group`'s `texture_view`, `take_validation_errors`), `types.rs`
(`TextureUsage::has_view_usage`, `to_wgpu`); `euc_rhi_vulkan/src/instance.rs`
(`layer_callback`, `LayerSink`).

**Scope.**
1. Route the validation layer's error messages on the `wgpu` path into the device's validation
   log, so `take_validation_errors` and `validation_error_count` include them. Never filter a
   message: every error the layer reports is kept, with its VUID and object names.
2. `make_view` refuses a texture whose usage allows no view, naming the texture and the usage
   it needs, as binding does.
3. When `euc_rhi_vulkan` makes image views, it applies the same rule.

**Tests.**
- A view of a copy-only texture through `create_texture_view` is refused by name, and a bind
  group binding one is refused by name (POST-32's refusal, untested so far).
- `has_view_usage` agrees with `to_wgpu()`: for every combination of `TextureUsage` flags, it is
  true exactly when the wgpu usage has `TEXTURE_BINDING`, `STORAGE_BINDING` or
  `RENDER_ATTACHMENT`.
- With the layer on, a deliberate layer error (one wgpu does not catch itself) shows up in
  `take_validation_errors` with its VUID; the test skips, saying so, when the layer is absent.

**Done when.**
- The tests above pass in a full `xtask ci` with the layer on, and no existing test starts
  failing on a layer error; any that does is fixed or filed, never filtered.
- The rhi module spec says where layer errors go.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (validation).

### RHI-42 The depth-write hazard the validation layer reports on `renderer.translucency`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | todo |

**Goal.** Filed by `reviews/done-sweep/sweep8-ruling.md` (observation O2) under RHI-40's rule that
an error the validation layer finds is fixed or filed, never filtered. With the 1.4.304 layer,
`euc_verify`'s `surface_contract` test (`every_tool_example_runs_in_a_fresh_session`) logs ten
`SYNC-HAZARD-WRITE-AFTER-WRITE` errors on each full ci: main `2b25b29c7`
(`ci-logs/dm/main-2b25b29c-full-ci.log`, L17138 to L17166), main `d446d36a0` and #1076's gate
(`ci-logs/p4m/post32/gate-47198d2f.log`). Each is a `vkQueueSubmit` where the
`view0/renderer.translucency` pass's depth attachment write
(`SYNC_LATE_FRAGMENT_TESTS_DEPTH_STENCIL_ATTACHMENT_WRITE`, at `vkCmdEndRenderPass`) follows the
layout transition in wgpu's internal "Pre Pass" command buffer with no barrier the layer accepts.
No test fails on them: the layer's messages reach the log only, which RHI-41 changes, so once
RHI-41 lands these would reach `take_validation_errors` too.

**Scope.** Find whose hazard it is: the renderer's graph (a depth target the translucency pass
writes, or declares as written, when it should only test it read-only), `euc_rhi`'s pass
description, or wgpu's own transition ordering. Fix it where it lies; if it is wgpu's, reduce it to
a standalone repro, file it upstream, and bring the choice (a workaround in `euc_rhi`, or waiting)
to a person. Never filter the message.

**Tests.** `every_tool_example_runs_in_a_fresh_session` on the 1.4.304 layer logs no
`SYNC-HAZARD` error; if the fix is in the renderer, a test that the translucency pass's depth is
read-only (or that its write is ordered after the transition).

**Done when.** The test above, a full `cargo run -p xtask -- ci` whose log has no `SYNC-HAZARD`
error, or the upstream issue and a person's recorded decision.

**Review.** Rendering; a change to `euc_rhi` is a protected path and needs its sign-off.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (validation); RHI-40, RHI-41.

### RHI-46 A page waits for its GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | RHI-34 | review |

**Goal.** A page had no limit on the frames it queued: `end_frame` cannot wait there (RHI-34), and the
browser's frame callback comes whether or not the GPU keeps up. The 73,728 draws REND-61 removed had
slowed the page enough to hide it. Without them `xtask web-3d` queued 30 frames of 4 s each and ran
out of time. It is also the likely cause of VER-75's first two phases on the Pixel 6 falling to 0.7 and
0.3 frames a second; the next run there tells.

**Built.**
- `Device::frame_room` says whether fewer than `rhi.max_frames_in_flight` ended frames are unfinished.
  On a page `end_frame` now remembers each frame's serial instead of forgetting them.
- `euc_client`'s runner asks it on a page before each frame, and leaves the frame out while there is no
  room; the next frame callback asks again. After 10 s without room it draws anyway, the longest a
  native frame waits.

**Tests.** `a_page_has_no_room_while_its_frames_are_unfinished`; `xtask web --smoke` passes on WebGL2
and WebGPU; `xtask web-3d` settles again, though its picture is still past its golden's limit (REND-61).

**Ruling (the Decision Maker, 2026-12-24, not Ollie).** Approved; the `euc_rhi` change is signed off.
Before `done`: frames a second with and without the wait on a light WebGL2 page and a light WebGPU
page, showing no loss, and the Pixel 6 run again. It has been, three times, and no phase stalled
(VER-75).

**Review.** Rendering; a change to `euc_rhi` is a protected path and needs its sign-off.

**Spec.** [rhi.md](../../modules/rendering/rhi.md) ("Command recording and threading").

### RHI-48 A pipeline on a page no longer waits for good

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XS | RHI-34 | review |

**Goal.** Found while fixing VER-76. A WebGPU page sometimes never finished starting: its 3D
features stayed "still compiling pipelines" for good, on an idle machine too, though the browser had
answered every error scope. `PipelineCache::poll_settling` polled a pipeline's two scopes together
and went on only when both had answered. A page's promise gives its answer to one poll and is
pending ever after, so when the poll fell between the two answers the first was dropped and the
pipeline stayed `Pending`.

**Scope.** `euc_rhi`: `page::Answer` keeps each scope's answer until the other's has come too. Its
one row in `ci/code-pins/allow.ron` replaces the two `Settling` had, in the same class.

**Tests.** `page::tests::an_answer_is_kept_while_another_is_awaited`, on futures that, like a page's
promise, are ready once.

**Done when.** `cargo test -p euc_rhi`; `cargo run -p xtask -- web-3d`; `cargo run -p xtask -- ci`.

**Built (review).** As scoped. The 3D fixture's page started many times in Chrome 159 on SwiftShader,
three at once on four cores: 3 of 21 starts hung before and 0 of 42 after. Those starts are
what checks `poll_settling` itself; the unit test checks `Answer`. Ruling: `reviews/ver76-ruling.md`,
point 4 (Decision Maker, delegated, 2026-12-24; `euc_rhi` is a protected path).

**Spec.** [rhi.md](../../modules/rendering/rhi.md) (Implementation status); RHI-34, REND-47.

## Module rules for implementers

1. Misuse is a validation error, never a panic.
2. `wgpu` types never appear in the public API.
3. `unsafe` only in native backend crates and the single pipeline-cache load in `euc_rhi`
   (`pso_disk::driver_cache`, RHI-05), each block with a `SAFETY` comment and a person's review.
   FFI calls are reviewed and tested on the software driver, not Miri-checked.
4. The `wgpu` backend stays as the portable fallback.

### RHI-43 wgpu 31

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Ordered by the PR 1084 review (`reviews/p4-pr1084-review.md`, which calls it RHI-42; on
`main` RHI-42 is the translucency depth hazard, so this upgrade takes the next number): `euc_rhi`
moves from wgpu 30 to wgpu 31 before REND-56, which rebases onto it and re-measures, since 31 adds
one allocation to submit.

**Change.** `wgpu = "31"` in `engine/Cargo.toml`; the lock moves `wgpu`, `wgpu-core`, `wgpu-hal`,
`wgpu-types`, `naga` and their per-platform deps crates to 31.0.1 and adds `wgpu-sync`. In
`euc_rhi`, the breaking changes of 31:
- `DeviceDescriptor::default_queue` labels the default queue with the device's label.
- `TextureDescriptor::texture_binding_view_dimension`: a cube texture names its binding view
  (`Cube`, or `CubeArray` past 6 layers) so GLES and WebGL bind it as a cube, which wgpu 30
  guessed from the layer count; other textures pass `None`, whose inference matches
  `default_view_dimension`.
- `TextureViewDescriptor::swizzle`: identity everywhere (no `TEXTURE_COMPONENT_SWIZZLE`).
- `Queue::submit` returns `Option<SubmissionIndex>`: `None` (the submission never reached the
  driver) keeps no index, and a wait on that serial polls the device as a whole.
- `TextureFormat::is_srgb` is now `has_srgb_suffix`.
- Read maps already read with `get_mapped_range` and write maps with `get_mapped_range_mut`,
  and no `BufferView` outlives a submit, poll or configure, so 31's stricter rules need no change.

**Tests.** The whole gate on llvmpipe, the RHI conformance suite and the web storage targets
included.

**Done when.** `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 9: built in #1096. wgpu 31.0.1; the base ci covers the gate on llvmpipe, the CTS and the web storage targets. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### RHI-49 A swapchain that stores what it is given

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | RHI-48 | review |

**Goal.** From a game's feedback list, entry 13. See-through UI colours looked other than they do in a paint program, because the display's format mixes them in linear light.

**Built (review).** `SwapchainDesc::plain` asks for a format without the sRGB conversion, on every
backend that has one, so what a shader writes is what the screen gets. The client uses it for KERN-56.

**Tests.** KERN-56's.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-50 Rank adapters by the graphics API asked for

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | RHI-34 | review |

**Goal.** From a game's feedback list, entry 20. A game could not say which graphics API to start on.

**Built (review).** `Instance::adapters_for_surface(surface, prefer)` lists every adapter that can draw to a
window, best first: those of the API asked for, then the rest, each hardware before software. The setting
is `rhi.api` (Automatic, Vulkan, Direct3D 12, Metal, OpenGL). It picks the API `wgpu` draws through.
`rhi.backend` still waits for RHI-12g: it picks between the engine's own backends.

**Tests.** `an_api_asked_for_goes_first_and_the_rest_stay_to_fall_back_on` in `euc_rhi`.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-51 The newer Direct3D 12 shader compiler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | RHI-50 | todo |

**Scope.** Outline, from engine feedback; expand before starting. The engine uses
Microsoft's newer compiler when `dxcompiler.dll` is beside the game's executable, and `D3DCompile` otherwise, and
says which (RHI-55). So a game can ship that file today with no engine change. `wgpu` calls `D3DCompile` old, slow and
unmaintained. Found in Wine (LGT-65, RHI-58): all 499 shader programs that the web storage tests use compile with
the newer one (1.9.2602, shader model 6.0) in about two minutes of one core, the slowest in 4 seconds, where `D3DCompile`
takes minutes over the lighting resolve alone. Still to find out on a real Windows computer: that they draw the same, and
what it saves at first launch and in a frame. Then decide, by a ruling, whether the packager puts
version 1.8.2502 or later in every Windows package, with its licence notice.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-52 Pipelines built together on several threads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | RHI-05 | review |

**Goal.** For KERN-59: a renderer asks for about a hundred pipelines while it is made, and each compiled on the calling
thread.

**Built (review).** `PipelineCache::batch(build)` runs `build` with its pipeline requests only queued, and gives back
what it made with a `PipelineBatch`. Up to 8 threads compile them. `progress` says how far they are, and `finish` waits
and names the first that failed. Asking for a pipeline of the batch to bind it waits for that one. A page keeps its own
way.

**Tests.** `pipeline_batch.rs`'s unit tests: compiled on the batch's threads and none in the caller, one asked for
twice compiled once, a failure named, a dropped batch.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-53 New pipelines are saved while the game runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | RHI-05, RHI-19 | review |

**Goal.** Entry 25, in part. The pipeline cache file was written only when the game closed cleanly, so a game that was
killed or crashed compiled everything again.

**Built (review).** The cache saves itself on the compile thread about a second after new pipelines stop coming, and at
least every ten seconds while they keep coming. It saves nothing before the first frame has drawn, or on a lost device,
so the crash-loop guard and KERN-58's rule hold. While there is nothing to save, a frame pays one atomic load.

**Not built.** On Direct3D 12 this file holds only the list of pipelines, not compiled shaders, so each launch
compiles them again: RHI-54.

**Tests.** `new_pipelines_are_saved_soon_after_the_first_frame` in the conformance suite.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-54 Keep Direct3D 12's compiled shaders on disk

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | RHI-50 | review |

**Goal.** The rest of entry 25. `wgpu` gives a driver cache on Vulkan only, so on Direct3D 12 every launch compiles every
shader from its text.

**Rulings (the Decision Maker, 2026-12-26, not Ollie).** Its own package: `reviews/engine-feedback-6-ruling.md`. The
design, the `unsafe` code, the dependencies, **off by default**, and `review` on runs in Wine instead of the Windows runs
first asked for: `reviews/engine-feedback-8-ruling.md`.

**Built (review).**
- `rhi.dx12_shader_cache`, off by default. It works with `D3DCompile`; with `dxcompiler.dll` beside the game nothing is
  kept (RHI-56).
- `wgpu` compiles a pipeline the first time, and the driver must accept it. When no compile waits, the compile thread
  writes the same HLSL with the same `naga`, compiles it with the `D3DCompile` that is already loaded, and keeps the
  bytes. At the next start the pipeline is made from them through `PASSTHROUGH_SHADERS`; the root signature stays
  `wgpu`'s.
- A pipeline is used from the file only when it was accepted before, under a hash of its whole description, and when
  the HLSL derived again is the one kept for each stage. The file belongs to one set of device features and limits,
  `wgpu` version and compiler file. Anything else compiles as before.
- The file is `.dxbc`, beside the `.mpso` one: a checksum, a cap of 64 MB, each shader's own header checked. A bad file
  is dropped.
- Pipelines with binding arrays or overrides are left to `wgpu`. So is every pipeline in a debug build or with `api_validation`:
  `wgpu` cannot check a passthrough shader's late buffer sizes at a draw.
- Also mended, on every native API: a pipeline the driver refused was marked ready. It now fails with the driver's words.

**Tests.** The file and the HLSL on every desktop: damage at every byte, another context, the binding map, a new
`wgpu` version. On Direct3D 12: cold and warm starts with a hit count, code the driver refuses, and the text against
`wgpu`'s log. The loader has a fuzz target, `dx12_shaders_decode`.

**Run in Wine 9** (vkd3d on Mesa's software Vulkan, with Microsoft's `d3dcompiler_47.dll`).
- The HLSL is `wgpu`'s, letter for letter: 201 different shader texts from the `euc_rhi` and `euc_renderer` test
  programs were compared with the text `wgpu` logged for them.
- Ten test programs ran cold, then again with the file: `euc_rhi`'s own, `gpu`, `cts` and `lost`; `euc_renderer`'s
  `cards`, `deferred`, `extra_views`, `render_scale` and `static_instances`; `euc_env_render`'s `atmosphere`. The same
  tests passed both times, but for two of `cts`. `background_compiles_leave_pending` failed the second time, because a
  kept pipeline settled before it was counted: put right since, on code that has not run on Direct3D 12 again.
  `hot_reload_swaps_leave_pipelines_flat` counts shader modules, so it depends on which pipelines came from the file.
  Nothing was refused. Every other failure is one of RHI-57's.
- Cold and second times, in seconds: `atmosphere` 324 and 191, `cards` 61 and 39, `static_instances` 65 and 49,
  `render_scale` 103 and 80, `extra_views` 14 and 7, `deferred` 136 and 132, `cts` 583 and 529. The four cores were
  busy with other work, so these show a direction, not a measure.
- `d3dcompiler_47.dll` is version 10.0.28000.2957, SHA-256 `5c9b1848cf5bf5c9c0e31390b495bed9da865e26aa4d0480c01ea7f6cd489884`.

**Limits.** Closing the game waits for the shader being kept at that moment, which can take minutes for the ones RHI-58
names. With the cache on, a pipeline from the file has no shader module of ours, so the two conformance tests that count
modules may see none and fail: `hot_reload_swaps_leave_pipelines_flat` failed cold and passed the second time, and
`shared_shader_modules_outlive_one_pipeline` failed both times. They pass with the cache off.

**Before `done`, on a real Windows computer.** The conformance and render tests with the cache off, cold and warm; the
Direct3D 12 debug layer silent; the first and second launch times. Turning it on by default needs those and a new ruling.

**Why not a changed `wgpu`.** A `[patch.crates-io]` applies only in the top workspace, so a game's own would not get it
(`reviews/wthr09-dlclose-ruling-2026-12-19.md`). An open request asks `wgpu` for the same: gfx-rs/wgpu issue 8526.

**Out of scope.** Metal has the same gap.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-55 Find and name the Direct3D 12 shader compiler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | RHI-50 | review |

**Goal.** From a game's feedback list, what entry 20 still asked for: a game could not tell which compiler its shaders
went through.

**Built (review).**
- `Dx12Compiler`: `Dxc`, when `dxcompiler.dll` lies in the executable's own folder, else `D3dCompile`. The library is
  opened by its full path, so a copy elsewhere on a player's PATH is never used.
- If that file cannot be used and Direct3D 12 disappears with it, the engine starts again with `D3dCompile`.
- `Instance::dx12_compiler()` says which was picked, and a client whose adapter is Direct3D 12 writes it to its log.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-7-ruling.md`.

**Tests.** `the_newer_d3d12_compiler_is_taken_only_from_the_programs_folder`. The rest is Windows only and has not run.

**Before `done`.** A Windows computer: the log's line with the file beside the game, without it, and with a broken one.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-56 Keep the newer compiler's shaders too

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | RHI-54, RHI-51 | todo |

**Scope.** Outline; expand before starting. RHI-54 keeps nothing when `dxcompiler.dll` is beside the game. Compile and
keep its DXIL the same way, with that file's hash in the context. It needs a real Windows computer: Wine 9 cannot run
DXIL. It waits for RHI-51, which decides whether packages carry that file.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-57 Render tests that fail on Direct3D 12 in Wine

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | RHI-50 | todo |

**Scope.** Outline, from RHI-54's runs; expand before starting. Nobody had run the render tests on Direct3D 12. In Wine 9
these fail (those of them run without RHI-54's cache fail there as well):
- `euc_rhi` `cts`: seven indirect draws and dispatches (`commands::*indirect*`, `multi_draw_runs_every_packed_draw`,
  `negative_base_vertices_subtract`), `a_device_opens_on_the_best_adapter`, `a_one_layer_view_binds_as_2d`.
- `euc_rhi`: `indexed_indirect_and_count_draws_render`, `attachment_views_are_kept_per_mip_and_layer`.
- `euc_renderer`: both of `forward_light`, `refused_frame`, `mirrored_instances_show_their_outer_faces`,
  `etc2_formats_upload_as_they_are_where_the_device_has_etc2` (the device is lost), three of `translucency`, two of
  `view_fade`, three of `visbuffer`, and one of `page_pipelines` that only ran out of time.
- `euc_env_render`: `the_sky_cubemap_matches_the_cpu_reference`, `flat_clouds_lay_the_cached_layer_over_the_sky`. Four
  more of `clouds` and one of `fog` failed before LGT-65, some because the lighting did not compile; run them again.
- Not run: `euc_lighting`, `euc_materials`, `euc_vfx`, `euc_terrain_render`, `euc_post` and the rest.

Most draw through indirect draws and come out empty, so the likely cause is one: how Wine's Direct3D 12 runs `wgpu`'s
`ExecuteIndirect`. That is a guess. Run them on a real Windows computer first: what passes there is Wine's, and what
fails is the engine's or `wgpu`'s.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-58 Shaders that Windows' own compiler takes long over

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | LGT-65, RHI-51 | todo |

**Scope.** Outline, from LGT-65's runs; expand before starting. On Direct3D 12 without `dxcompiler.dll`, a first start
waits for `D3DCompile`. Measured one or two at a time on 4 slow cores in Wine: over 25 minutes for each of the two
two-region forms of `lighting.capture_encode` (stopped there; only reflection captures made in the game use them) and
43 s for the other, 271 s for the full `lighting.resolve`, 74 s for `env.ocean`, and 83 to 94 s for the largest three
of `env.water`. The newer compiler takes 1 to 4 seconds over each. If RHI-51 puts that file in every Windows package
this matters only for games that leave it out, so decide RHI-51 first. Otherwise split the resolve by what a view
uses, as `lighting.resolve_lean` does: the time comes from the disc lights together with the flags the lean one leaves
out.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).

### RHI-59 The faster graphics card first, and a card by name

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | RHI-50 | review |

**Goal.** From a game's feedback list, entry 46. A laptop that lists its built-in graphics before its separate card ran the
game on the built-in one: `adapters_for_surface` never looked at what kind of card an adapter is.

**Built (review).**
- `best_adapter` and `adapters_for_surface` share one order of kinds: a separate card, then built-in graphics, then virtual
  and other kinds alike. The API asked for, software last and OpenGL last still count first.
- `--adapter NAME` and `ClientDesc::adapter` put the cards whose name holds that text first. When none does, the log
  says so and the usual order stands.
- The log lists every card found with its kind and API, and names the one that draws.

**Limits.**
- A laptop now draws on its separate card unless told otherwise, which uses more battery. `--adapter` changes it.
- A player whose first start was on the built-in chip keeps the preset saved then. The game does not raise it by itself.
- The name counts before `--backend`: with both, the named card goes first, on that API where it has it.

**Tests.** `an_api_asked_for_goes_first_and_the_rest_stay_to_fall_back_on` holds a laptop that lists its built-in chip first.
The client's tests hold the name's match and the log's list.

**Decided (the Decision Maker, 2026-12-28, not Ollie).** `reviews/engine-feedback-12-ruling.md`.

**Before `done`.** A laptop with two cards starts on the separate one, and its log lists both.

**Spec.** [rhi.md](../../modules/rendering/rhi.md).
