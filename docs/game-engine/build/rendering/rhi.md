# RHI build spec (`euc_rhi`)

| | |
|---|---|
| Module spec | [rendering/rhi.md](../../modules/rendering/rhi.md) |
| Crates | `euc_rhi` (L2, over `wgpu`); `euc_rhi_vulkan`, `euc_rhi_d3d12`, `euc_rhi_metal` are specified, not built |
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
  (RHI-03, review).
- No UI code (RHI-04, review): `gpu.rs` and the `egui` feature moved to the studio
  (`euc_editor::gpu`), which uses the `wgpu_*` interop calls and `euc_rhi::wgpu`. `src/sprites.rs`
  stays: the renderer's 2D feature and preview use `SpriteRenderer` and `render_sprites_offscreen`.
- **Missing:** native backends, issued split barriers and aliasing, bindless heap, the on-disk
  pipeline cache (`rhi.pso_cache_path`), separate compute and copy queues, a staging ring, GPU
  breadcrumbs, low-latency modes, mesh shaders, ray tracing. `rhi.present_mode` is applied (RHI-01).
  Settings: 11 keys, 2 live.

## Work packages

### RHI-01 Apply `rhi.present_mode`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** The setting changes the swapchain's present mode, falling back to what the surface offers.

**Read first.** `src/settings.rs`, `src/swapchain.rs`; module spec `PresentMode` mapping.

**Change.** `Swapchain::configure` takes `RhiSettings::present_mode`; the client's settings apply path
reconfigures on change. `low_latency` maps to mailbox where offered (vendor modes are RHI-14).

**Tests.** `present_mode_falls_back_when_unsupported` (fake surface caps); the existing swapchain test.

**Settings.** `rhi.present_mode` gets `live: true`.

**Done when.** `cargo test -p euc_rhi -p euc_client`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** No panic when the surface lacks the mode.

### RHI-02 Per-pass GPU timings with frame numbers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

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

### RHI-03 Block-compressed texture upload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** One call creates a texture with all its mips from cooked BC blocks, with correct block row
pitches, so the asset pipeline stops decoding on the CPU (APIPE-01).

**API.** `Device::create_texture_with_levels(&self, desc: &TextureDesc, levels: &[&[u8]]) -> Result<TextureHandle, RhiError>`;
`Format::block_size() -> (u32, u32, u32)` (width, height, bytes).

**Tests.** `bc7_texture_with_mips_uploads`, `wrong_level_size_is_an_error`, `unsupported_bc_reports_unsupported`.

**Done when.** `cargo test -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** Sizes are checked before any copy.

### RHI-04 Move the studio's window path out of the RHI

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** `sprites.rs`, `gpu.rs` and the `egui` feature move to the studio, so the RHI has no UI or
sprite code (RFC-002 "when touched" item).

**Read first.** `src/sprites.rs`, `src/gpu.rs`, the RHI `Cargo.toml` `egui` feature; how
`euc_editor` uses `Gpu`.

**Change.** New module `euc_editor::gpu` (or a small crate `euc_editor_gpu` if `euc_editor` would
need private RHI items; prefer the module). Remove `egui` and `egui-wgpu` from the RHI's
dependencies. Anything the moved code needs from the RHI becomes public API with a doc comment.
`render_offscreen` moves too, with its test.

**Tests.** The moved tests pass in their new home; `cargo tree -p euc_rhi -i egui` is empty.

**Done when.** `cargo test -p euc_rhi -p euc_editor`; `cargo run -p euc_editor` opens and draws;
`cargo run -p xtask -- ci`.

**Review.** No behaviour change in the studio; no new public RHI item without a use.

### RHI-05 On-disk pipeline cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | todo |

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

### RHI-06 Staging ring

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | todo |

**Goal.** Per-frame uploads (GPU scene deltas, particles, UI) go through a ring of mapped staging
memory instead of a buffer write per call.

**API.** `StagingRing::alloc(&mut self, bytes: u64, align: u64) -> StagingSlice` and copy helpers;
frames retire their slices by submission serial.

**Tests.** `ring_wraps_after_retire`, `ring_grows_when_full_and_reports`, a property test of
allocate and retire sequences.

**Done when.** `cargo test -p euc_rhi -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** No slice is reused before its submission completes.

### RHI-07 Frame pacing markers and the low-latency fallback

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | RHI-01, KERN-06 | todo |

**Goal.** The RHI reports present and GPU-done markers to the kernel's latency markers, and a
fallback latency provider waits before input sampling so the queue holds one frame
(P3: low-latency present).

**Read first.** Module spec latency provider section; KERN-06's markers.

**Tests.** `fallback_provider_limits_frames_in_flight` with a fake clock; markers appear in order.

**Done when.** `cargo test -p euc_rhi -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** Vendor SDKs are not added here (RHI-14).

### RHI-08 GPU breadcrumbs and device-lost handling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | DIAG-02 | todo |

**Goal.** A lost device writes a crash report with the last completed pass, and the client can
recreate the device and its resources or exit cleanly.

**Tests.** `device_lost_writes_report` (simulated loss); `recreate_after_loss` on the software driver
if it can simulate loss, otherwise on the fake path.

**Done when.** `cargo test -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** No panic on loss.

### RHI-09 Conformance suite to 300 tests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | todo |

**Goal.** A conformance suite written against the public API only, so the native backends (P4) have a
target. Give the implementer only the API and the module spec, not the backend source.

**Tests.** About 300 tests in `tests/cts/` grouped by area, all running on the software driver.

**Done when.** `cargo test -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** Tests use only `pub` items; no test depends on `wgpu` behaviour the API does not promise.

### RHI-10 Vulkan backend: device, queues and memory

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | RHI-09 | todo |

**Scope.** `euc_rhi_vulkan` over `ash`: instance, device, queue families, TLSF heaps with aliasing.
`unsafe` is needed here; the crate gets a reviewed `unsafe` allowance and every block a `SAFETY`
comment.

**Spec.** Task slicing step 8.

### RHI-11 Vulkan backend: barriers and async compute

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | RHI-10 | todo |

**Scope.** Issued split barriers from the render graph's lists, separate compute and copy queues with
timeline semaphores.

**Spec.** Task slicing step 8.

### RHI-12 Vulkan backend: bindless, pipelines and swapchain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | RHI-11 | todo |

**Scope.** Descriptor-indexing bindless heap, pipeline cache, swapchain with latency hooks. Full
conformance suite passes.

**Spec.** Task slicing step 8.

### RHI-13 D3D12 backend

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | RHI-12 | todo |

**Scope.** The same areas on D3D12; a person reviews the Enhanced Barriers mapping table before code.

**Spec.** Task slicing step 9.

### RHI-14 Vendor low-latency providers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | RHI-07, RHI-12 | blocked: decision (vendor SDK licences) |

**Scope.** Optional vendor latency SDK providers behind features, with the fallback as default.

**Spec.** Task slicing step 11.

### RHI-15 Metal backend

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | RHI-12 | todo |

**Scope.** Metal with argument-buffer bindless.

**Spec.** Task slicing step 10.

### RHI-16 Mesh shaders and ray tracing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | RHI-12, RHI-13 | todo |

**Scope.** Mesh-shader pipelines, acceleration structures, ray query and RT pipelines, capability
gated, on Vulkan and D3D12.

**Spec.** Evolution path v2.

### RHI-17 Console backends

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | XL | RHI-12 | blocked: decision (needs a devkit and NDA) |

**Scope.** Console backends in private repositories, NDA-cleared people and agents only.

**Spec.** Task slicing step 13.

### RHI-18 v3: work graphs and sampler feedback

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | RHI-16 | todo |

**Scope.** Work graphs and GPU-generated commands, sampler feedback for virtual texturing,
capability-gated neural-shader ops.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Misuse is a validation error, never a panic.
2. `wgpu` types never appear in the public API.
3. `unsafe` only in native backend crates, each block with a `SAFETY` comment and a person's review.
4. The `wgpu` backend stays as the portable fallback.
