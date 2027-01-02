# RHI (`euc_rhi`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-25 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L2 Engine services |
| Crate(s) | `euc_rhi` (API, validation, common code), `euc_rhi_wgpu` (v1 backend), `euc_rhi_vulkan`, `euc_rhi_d3d12`, `euc_rhi_metal` (v2 native backends), private console backends |
| Depends on | [runtime-kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [platform](../core/platform.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md) |
| Used by | [renderer](renderer.md), [geometry](geometry.md), [materials-shaders](materials-shaders.md), [lighting-gi](lighting-gi.md), [post-upscaling](post-upscaling.md), [vfx](vfx.md), [ui-runtime](../gameplay/ui-runtime.md) (through renderer), editor-shell (studio) (bootstrap `egui` painter), [verification](../ai-tooling/verification.md) |
| Phase first needed | P1 (v1 on `wgpu`), v2 native backends by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** The RHI wraps `wgpu` behind generational handles for buffers, textures, views, samplers, bind groups and timestamp pools. Destruction is deferred until the GPU has finished the submissions that used a resource. `Instance` lists adapters with their `DeviceCaps` (limits, optional features, vendor, software flag) and picks one. The limits include `max_storage_buffer_binding_size`, the largest storage range one binding sees, which VFX sizes its particle heap by; with no hardware adapter the Vulkan loader finds an installed software driver (lavapipe) like any other, and the RHI never writes the process environment to point it there (BUILD-06's done-sweep fix). `PipelineCache` builds pipelines from WGSL by content hash, compiles them on a background thread, and reports a broken shader as a failed pipeline instead of a panic. `CommandEncoder` records render and compute passes, draws (direct, indexed, indirect, multi-draw and count), dispatches, copies, clears, timestamps and markers. It checks explicit `Barrier` lists against the state it tracks and logs misuse as `RhiValidationError` instead of panicking. Queues return submission serials; fences and readback (sync and async) wait on them. `Swapchain` maps the present modes to what the surface offers. `rhi.max_frames_in_flight` is live. `run_timed_pass` is the GPU probe's canned pass: a full-screen triangle with an arithmetic-heavy fragment shader into an offscreen target, after warm-up passes, timed with GPU timestamps where the adapter has them and by the wall clock otherwise, for up to eight passes in 300 ms, reported as the median scaled to a 1080p frame; `run_timed_pass_headless` returns nothing on a machine with no adapter. `start_timed_pass` starts the same pass without waiting, for a page (SET-14): once its pipeline is ready, each `TimedPassProbe::poll` submits at most `PROBE_PASSES_PER_SUBMIT` (2) passes: the warm-up first, then from the next poll on the timed passes in batches, each batch timed from its first pass's begin to its last pass's end and divided by its passes, since a browser quantises timestamps (SET-15); the last batch's submit resolves the timestamps, and a later poll answers from the async readback; a device without GPU timestamps is `Unsupported`. All of this is tested on the software Vulkan driver. The RHI has no UI code and no `egui` dependency (RHI-04, done): the studio's window path (a swapchain clear and the `egui` overlay) lives in the studio as `euc_editor::gpu` and reaches `wgpu` through the documented interop calls `Device::wgpu_device`, `wgpu_queue` and `submit_wgpu`, `CommandEncoder::wgpu_encoder_mut` and `with_wgpu_render_pass`, `CommandList::into_wgpu` and `Swapchain::wgpu_format`, with `wgpu` re-exported as `euc_rhi::wgpu` so `egui-wgpu` builds against the same version. The sprite list (`SpriteRenderer`, `SpriteDraw`, `render_sprites_offscreen`) stays here because the renderer's 2D feature and preview draw with it. Per-pass GPU timings: `Device::timed_pass(name, frame)` hands out begin and end slots from the device's own timestamp pool (up to `MAX_TIMED_PASSES` = 64 a frame), `end_frame` resolves them and starts an async readback, and `take_resolved_passes` returns `ResolvedPass { name, begin_ns, end_ns, frame }` on the CPU clock without blocking. The GPU-to-CPU offset is measured once a second from a calibration timestamp written at the resolve's submit, so a pass can read up to one queue latency early; `set_cpu_clock` puts the times on the engine's timeline, and `use_profiler_clock` with `record_gpu_spans` hands them to diagnostics' profiler as GPU spans (DIAG-05). Each frame's readback is a slice of the readback ring copied in the resolve's own submit (RHI-22). `Device::create_texture_with_levels(desc, levels)` creates a texture and fills every mip from tightly packed slices, BC blocks included: each level's size (whole blocks per row, every layer or depth slice) and a block-aligned base size are checked before anything is made, and `COPY_DST` is added. `Format::block_size` returns block width, height and bytes. `DeviceDesc::compressed_textures: false` makes a device that refuses BC formats, as an adapter without them does. The on-disk pipeline cache (RHI-05, done): with `DeviceDesc::pso_cache` set, the device reads that `.mpso` file when it opens and writes it back (atomically, temporary file and rename) on `PipelineCache::save_to_disk` and when it is dropped after anything new compiled. The file holds the keys of every pipeline that compiled on this machine and, on Vulkan, `wgpu`'s driver pipeline cache blob, which is handed back to the driver on the next launch so its compiles hit. A bad magic, an unknown version, a wrong length or a checksum mismatch drops the whole file; another adapter or driver drops only the blob and keeps the keys. `PipelineCache::disk_report` says what was loaded or dropped, and `PipelineCacheStats::disk_hits` and `disk_misses` count new pipelines the file knew. The client sets the path from `rhi.pso_cache_path`, by default the user's cache folder for the game (`pipelines.mpso`); headless clients and the web keep pipelines in memory. Loading the blob is the crate's one `unsafe` call (`pso_disk::driver_cache`): the crate denies `unsafe_code` and allows it on that function alone, and the blob reaches it only after every check passed. The key index does not hold replayable descriptions, since bind group layout handles are per process; prewarm descriptions come from materials' PSO manifest. `Device::read_timestamps_async(pool, first, count)` is the non-blocking twin of `read_timestamps`: the same range checks, a copy of the slots into its own slice of the readback ring (so the pool can be written again at once), and a `TimestampReadback` whose `try_take` gives nanoseconds once the GPU has finished (REND-08).

**Done (wgpu 31, RHI-43, done).** `euc_rhi` builds on wgpu 31. The default queue carries the device's label; a cube texture names its binding view dimension at creation (`Cube`, or `CubeArray` past 6 layers), so GLES and WebGL bind it as a cube; views pass the identity swizzle; a submission wgpu reports as never reaching the driver (`Queue::submit` returning `None`) keeps no index, and a wait on its serial polls the whole device; the sRGB check is `has_srgb_suffix`. Read and write maps already used the matching `get_mapped_range` call, and no buffer view outlives a submit or poll.

**Done (canvas blend presets, REND-19, done).** `BlendMode` has five presets: `Alpha`, `Premultiplied` and `Additive`, then `Multiply` (colour `src * dst`, the destination's alpha kept, so the shader outputs a factor and a premultiplied target stays premultiplied) and `Max` (`max(src, dst)` per channel with `One` factors, for coverage masks). The two new ones are appended, so the existing presets keep their discriminants, pipeline keys, `.mpso` entries and prewarm lists; a unit test pins those keys, and the CTS checks both new presets on unorm, sRGB (blending in linear) and `R8Unorm` targets. `euc_materials`' PSO manifest names all five.

**Done (fuzzing, RHI-20, done).** `engine/fuzz` holds a `cargo fuzz` target, `pso_decode`, on the `.mpso` loader. It sits outside the engine workspace on its own nightly, reaches the loader through the hidden `euc_rhi::fuzzing` entry (`fuzzing` feature), and starts from five checked-in seeds that a unit test keeps current. `dx12_shaders_decode` does the same for the `.dxbc` file (RHI-54). The `pso_manifest.ron` parser in the fuzz row is not covered yet.

**Done (low-latency fallback, RHI-07, done).** `FallbackLatency` is the vendor-neutral `LatencyProvider`. It implements the kernel's `FramePacingHook`, which answers this spec's interface request. It tracks each presented frame's submission serial and reports when the GPU finished it, as the kernel's new `LatencyPoint::GpuDone`. With `rhi.low_latency` on, its sleep before input sampling waits until at most one earlier frame is on the GPU. Then it waits until that frame should finish, less the CPU's input-to-present time, so the new frame reaches the GPU as it goes idle. A sleep gives up after 100 ms. The client turns it on from `rhi.low_latency` (`auto` follows `gameplay.competitive`), and the setting is live. Vendor SDK providers (RHI-14), the waitable swapchain and present-to-scanout timing are not built.

**Done (device loss, RHI-08, done).** Breadcrumbs are kept on the CPU per submit: each pass records a `PassMark` (its label and the handles of the pipelines it binds, named only at loss time), and the timeline keeps the last 64 submits' marks. On a loss (`Device::is_lost`, or `Device::simulate_loss` for tests and drills), `Device::lost_info` names the last finished pass, the first pass that may have been running, the in-flight passes and the newest 64 validation errors, at one-submit granularity. `Device::lost_report` and `write_lost_report` make a `CrashKind::DeviceLost` crash report with the `rhi.gpu_crash` attachment. After a loss nothing is submitted, and fallible calls return `RhiError::DeviceLost` without reaching `wgpu`, so nothing panics. The client writes the report and recreates the device, renderer, features and swapchain, and `Client::take_device_lost` tells the game to reload its content. The contract: a device stays lost for its whole life; every call after the loss returns `RhiError::DeviceLost` or does nothing, never panics, and waits return at once; recovery is a new `Device`, made by its owner (the client), never in place, since `wgpu` and WebGPU cannot recreate a device and the RHI does not own content. `wgpu` 30 panics inside `Device::poll` on a driver loss, so every poll is caught: a panic that comes with the loss becomes it, any other keeps unwinding (this needs `panic = "unwind"`, and an installed panic hook still sees it). Not built: a device epoch in handles (an old handle is not refused by a new device), the studio's and headless sessions' use of the client's recovery, GPU-written breadcrumbs and vendor dumps (native backends). Since RHI-30 (done), the poll guard catches through `euc_platform::catch_expected`, so a recovered loss writes no `Panic` crash report and a panic without a loss still does; a `PassMark` keeps the 16 most recently bound pipelines and counts the rest (`PassMark::dropped`, `pipelines_dropped` in the attachment); and a `cfg(test)` fault hook drives the timeline's waits and the staging ring through a panicking poll.

**Done (crash-loop guard, RHI-19, done).** A driver that crashes on its own cache blob cannot crash every launch. The cache writes a marker beside the `.mpso` file before it hands the blob over, and removes it after the first frame (`PipelineCache::mark_first_frame`, which the client calls after each present or offscreen frame) or on a clean close. The marker is written durably, and a marker that cannot be written means no blob. A marker left at boot skips the blob, keeps the keys, reports `PsoCacheDrop::CrashMarker`, and rewrites the file without the blob at once. A panic is not a clean close.

**Done (conformance suite, RHI-09, done).** `tests/cts/` holds 425 tests (RHI-09's 417, plus RHI-24's and RHI-22's) written against the public API and this spec only, the target for the native backends. Writing it fixed seven places where the crate broke its own docs. Bad `clear_buffer` and `copy_buffer` ranges, and copies within one buffer, are now logged as `EncoderState` and skipped instead of losing the submit. `resolve_timestamps` works from any `first`. A `MemoryLocation::Readback` buffer reads back in place at any 4-byte offset, and a dropped `Readback` unmaps it. `TextureData::to_u32` covers `R16Uint`.

**Done (a test device without compact render targets, POST-30, done).** `DeviceDesc::rg11b10_renderable` (default `true`) lets a test ask for a device that does not request `rg11b10ufloat-renderable` even where the adapter has it, so a native test can run the code path of a browser that lacks it (POST-30's `bright_and_non_finite_hdr_keeps_its_hue_through_post` runs the default post stack on both history formats this way). It only removes the feature: a device whose adapter lacks it never gains it.

**Done (consistent double-destroy reports, RHI-24, done).** Destroying a stale handle of any kind the RHI can destroy (buffer, texture, texture view, sampler, bind group, timestamp pool), whether destroyed twice or after its slot was reused, logs exactly one `InvalidHandle` to the validation log and changes nothing else, in every build and whatever `rhi.validate` says; a correct program pays nothing for it. Bind group layouts and pipelines have no destroy call: layouts are interned by description and shared by every caller that asks for the same one, and pipelines belong to `PipelineCache`, keyed by content, and are given back with `PipelineCache::release` (RHI-25).

**Done (joined compile thread, MAT-15, done).** `PipelineCache`'s background compile thread (`euc_rhi.pso`) belongs to the cache's handles, never to itself: it keeps only a `Weak` to the cache. When the last handle drops (the device's own goes with the last `Device` clone), the thread is told to stop, finishes the compile in flight, if any, and is joined before the drop returns, with no lock held across the join. Pipelines still queued stay `Pending`, and a pipeline asked for after that compiles in the caller. A detached thread used to keep compiling inside lavapipe and LLVM after a test dropped its device, while the process's exit tore those libraries down, which crashed about 2 runs in 100 of a parallel test binary. **A process must drop its devices before `main` returns:** a leaked device keeps its compile thread alive through the exit. A shutdown that waits on a compile in flight logs at debug level (`euc.rhi`).

**Done (readback ring, RHI-22, review).** Reading back no longer creates a buffer per read. Every copy to the CPU except a `MemoryLocation::Readback` buffer read in place takes a 256-byte-aligned slice of the device's `ReadbackRing`: pooled 256 KiB `MAP_READ | COPY_DST` chunks, and a dedicated chunk for a larger read. A device-path read (`read_buffer_async`, `read_buffer`, `read_texture`, `read_timestamps_async`) records its copy in the ring's pending list, which the next submit runs right after staging's pending uploads, and then submits as before, so what a read sees and its `serial()` are unchanged. The pass timer's copy rides in its resolve submit in a slice pinned to the frame's end, so a frame's timings take one submit. `Readback` and `TimestampReadback` are `std::future::Future`s: a chunk's map callback, run inside `Device::poll`, `end_frame`, `wait_idle` or a wait, wakes them, and nothing spawns a thread or blocks. From a device loss on, a read not yet taken gives `RhiError::DeviceLost`, and every waiting future is woken. `Device::readback_stats`, `READBACK_METRICS` (`euc.rhi.readback.*`, published by the client in RHI-23) and the `readback_bytes` and `readback_in_flight_bytes` rows of `memory_report` report it. The ring has no cap: callers hold every byte.

**Done (in-stream readback, RHI-26, review).** `CommandEncoder::read_buffer(buffer, offset, size)` and `CommandEncoder::read_timestamps(pool, first, count)` record the copy at that point in the encoder's stream into an in-stream slice of the readback ring and return a `Readback` or `TimestampReadback`, so a read sees what was recorded before it and nothing after, and adds no submit. Each chunk counts the in-stream copies recorded into it whose list has not been submitted or dropped; the first submit (or frame end) that finds it closed with none owed maps it, at that submit's serial. The list's submit settles its reads (`serial()` is 0 until then); a list dropped, refused by `Queue::submit` or never submitted settles them as abandoned, and their reads give `RhiError::Readback` at once (a waiting future is woken), and `wait` on a read whose list is not yet submitted is a validation error rather than a hang. A list handed out with `CommandList::into_wgpu` settles its reads at the device's next submit, which is to carry it. Misuse (an open pass, a bad range, a buffer without `COPY_SRC`, slots outside the pool) is logged and returned as a validation error, and the list still submits. The renderer's `PassTimer::resolve` and the frame's end stamp read their slots this way, so a frame with pass and frame timing on is one submit, not three.

**Done (staging ring, RHI-06).** Every upload goes through the device's `StagingRing` (`Device::staging`): `write_buffer`, the new `write_buffer_with` (fills staging in place), `write_texture`, `create_buffer_init`, `create_texture_with_levels` and `CommandEncoder::update_buffer`. No `wgpu` queue writes happen outside the ring, except the write-through backing itself and the studio's `wgpu_queue()` interop, so uploads land in one ordered stream. Two backings: on Vulkan, D3D12 and Metal, `MAP_WRITE | COPY_SRC` chunks created mapped and recalled with `map_async` after the submit that read them; on WebGPU, GL and Noop, a CPU arena per chunk sent with one queue write per submit (`DeviceDesc::staging.backing` overrides it). Pooled chunks are 4 MiB, an upload over 4 MiB gets a dedicated chunk, and past the cap (`rhi.staging_ring_mb`, default 256 MiB) uploads still succeed in over-cap chunks destroyed at retire. The ring starts empty, grows a chunk at a time, never waits for the GPU, and trims one free chunk a frame once it has been idle for 300 frames (`trim()` frees them all). Device-path uploads are copied by the ring's pending list, which runs first in the next submit; in-stream slices (`alloc`, `write`, `write_texture`) are copied where `copy_from_staging` or `copy_staging_to_texture` records them and are valid until the end of their frame. Each submit closes the open chunks and tags them with its serial; a chunk holding an in-stream slice is pinned and tagged with the frame's last serial at `end_frame`; a chunk returns to the free list only when its serial has completed and it is mapped again. `StagingStats`, a bounded `StagingEvent` list, `RhiMemoryReport::staging_bytes` and `staging_in_flight_bytes`, `FrameReport::staging` and the `euc.rhi.staging.*` gauges (`STAGING_METRICS`, `publish_staging`) report it. Misuse (a slice from another frame, a list submitted after its slices' frame, a submit inside a fill closure) is a validation error, never a panic.

**Done (readback range and in-place read guards, RHI-27, done).** Readback refuses a range whose end overflows, and an in-place read can no longer lose a submit or another read: writes to the buffer are skipped or refused with the rest of the submit running, and a second in-place read is refused. The refusal is checked and claimed in one locked step, so two threads starting an in-place read of one buffer at once cannot both pass (RHI-36, done). A staged write (`write_buffer`, `write_buffer_with`) and an in-place read of one buffer exclude each other (RHI-38, done): the write is checked and registered in one locked step and stays registered until its copy is queued (through its fill, which may write the buffer again), and a read refuses a buffer with such a write, so a write either is queued before the read's flush, which submits it ahead of the map, or is refused; no staged copy reaches a mapped buffer, so wgpu refuses no submit. A panic between a read's claim and the `Readback` that owns it releases the claim.

**Done (staging failure paths and size arithmetic, RHI-28, review).** A failed or panicking staging fill uploads nothing stale, and every size and offset callers pass is checked, so absurd values are errors rather than panics.

**Done (bounded CTS readback waits, RHI-29, done).** The CTS readback and timestamp waits are bounded by rounds and fail naming the bound instead of hanging.

**Done (recording without allocating, RHI-32, done).** Recording allocates nothing of the RHI's own once frames repeat. A render pass draws into the view its texture keeps for that mip and layer, made the first time a pass targets it and freed with the texture. Checks read a buffer's or texture's description where the device keeps it and copy a label only for an error message. A pass's attachment lists are arrays on the stack, up to `MAX_COLOR_ATTACHMENTS` (8, WebGPU's limit; a pass with more is logged and skipped), and the open pass is not boxed. An encoder takes its lists (breadcrumbs, tracked texture states, open splits, readback writes) from the last submitted list, and a breadcrumb reuses a kept mark's name and pipeline list; the timeline's 64-submit breadcrumb ring copies each submit's marks over its oldest slot's. In the renderer's `bench_frame_steady_state` a steady deferred frame's pass executors allocate 33 times where they allocated 171 (131 in release), and all 33 are `wgpu` 30's own per-pass work (attachment lists, the label's copy, the boxed pass, each pass's new command list), which only a `wgpu` change or the native backends can remove; invariant 6 holds for the RHI's code and not yet for `wgpu`'s. `tests/record_alloc.rs` fails if the RHI allocates per command.

**Done (labels that are not copied, and kept retire lists, REND-56, done).** `RenderPassDesc<'a>` and `ComputePassDesc<'a>` take their label as `Cow<'a, str>`: a pass named at run time is borrowed (`label: ctx.pass_name().into()`), a literal compiles unchanged, a `String` is passed with `.into()`, and `into_owned` gives a `'static` description to keep past the borrow. The label, borrowed or owned, reaches `wgpu`, the pass's breadcrumb, the crash report and validation messages unchanged (`tests/cts/labels.rs` runs each check both ways). No engine crate makes a pass label each frame with `format!`, `to_string` or `to_owned`: `euc_renderer/tests/pass_labels.rs` reads every crate's sources for it (pipeline and bind group labels, made at creation, are not passes). The device's `collect_garbage` moves finished items into a list it keeps and clears each call, in place of a partition that built a new list every frame; the staging ring's and the readback ring's `retire`, and the staging and readback cores' `begin_submit`, `end_submit` and frame end, fill lists the caller keeps; the readback ring keeps the lists of chunks it maps, unmaps (`sync_maps`, a released read) and destroys (`take_chunks`, a trimmed chunk), each taken out while its work runs outside the ring's lock and put back empty; the Vulkan backend's resources and staging keep theirs the same way. `tests/label_retire_alloc.rs` holds recording with borrowed labels to a literal label's count, a warm `collect_garbage` that frees an item to 0 allocations (freeing a buffer also runs `wgpu`'s own destroy, 2 allocations on wgpu 31, printed and not held), taking a read to its bytes alone (1) and the `collect_garbage` after a read to 0.

**Done (releasing superseded pipelines, RHI-25, done).** Each `PipelineCache::get_or_create*` (and `prewarm`) takes a hold on its pipeline, and `PipelineCache::release` gives one back. A pipeline with no holds is released: binding it logs one `InvalidHandle` and skips the draws, in every build; its status reads `Failed`; asking for the same description takes it back until it is freed. `Device::collect_garbage` (run by `end_frame` and `wait_idle`) frees it only once no unsubmitted command list has bound it and the newest submit that did has completed, so nothing recorded or in flight loses its pipeline. Handles carry a slot generation, so a reused slot never answers to an old handle. A shader module is freed with its last pipeline. The on-disk key index keeps a freed pipeline's key. `PipelineCacheStats` reports `released`, `freed` and `shader_modules`, and `memory_report().pipelines` counts live pipelines. A caller that never releases keeps its pipelines for the device's life, as before. The materials runtime releases what hot reload and material changes supersede, so 100 reloads leave the device's pipeline count flat.

**Done (crash marker survives a lost device, RHI-31, done).** A frame that lost the device no longer clears the pipeline cache's crash marker, nor does dropping the lost device, so a blob that resets the driver is not handed over again.

**Done (staging telemetry and trim on pressure, RHI-23, review).** `StagingTelemetry`, which the game client owns and runs in its `end_frame` before the process's memory frame ends, does three things each frame. It publishes `STAGING_METRICS`, `READBACK_METRICS` and its own `STAGING_MEMORY_METRICS` (`euc.rhi.staging.charged_bytes`, `pressure_trims_total`, `charge_refusals_total`) into the client's metrics, all registered with the overlay. It charges what the staging and readback rings keep alive (pooled plus dedicated bytes of each) to `MemTag::GpuStaging`, reserving the growth or releasing the shrink; a refused reservation keeps the old charge, so the tag never holds more than its budget allowed, is counted, and reads as Hard for that frame. And when the worse of the global and `GpuStaging` pressure levels rises to Soft or above, or the charge was refused, it calls `StagingRing::trim`, destroying every free pooled chunk, and releases what that gave back; a level that holds does not trim again, so chunks are not destroyed and regrown every frame. Dropping it releases its charge. Not built: the staging and readback rows of the `rhi.memory_report` agent command, a trim for the readback ring (its idle chunks still go after 300 frames), and charging from anything but the client.

**Done (bytes by label, POST-22, done).** `Device::labelled_bytes(prefix)` sums the live textures (external ones excepted) and buffers whose label starts with `prefix`, sized as `memory_report` sizes them, so a feature can count its own resources by the labels it gives them; post measures its GPU memory at 4K with it. The graph pool labels its textures `graph.*`, so a feature's transients are counted from the compiled graph instead.

**Still to do.** Native Vulkan, D3D12 and Metal backends; real split barriers and aliasing heaps (`wgpu` places its own barriers, so the lists are validated, not issued); a bindless descriptor heap (binding arrays work in layouts); separate async compute and copy queues (those queue kinds submit on the one `wgpu` queue); the upload scheduler with deadlines and GPU decompression (RHI-21); vendor crash dumps (the Vulkan backend writes breadcrumbs from the GPU, the `wgpu` one keeps them on the CPU); vendor low-latency providers and present-to-scanout feedback; mesh shaders and ray tracing. `rhi.present_mode` is applied: the client creates its swapchain in the player's mode and `Client::apply_settings` switches it when the row changes, through `Swapchain::set_present_mode`, which falls back to a mode the surface offers (low latency and variable refresh pick mailbox, else vsync) and never fails for a missing one; low latency also queues one frame. `AdapterInfo::dedicated_memory_bytes` is always 0: `wgpu` does not report an adapter's memory, and the unsafe calls into its backends that would read it belong to the native backends, so it waits for them.

**Done (WebGL2 in a browser, PLAT-24, done).** In a `wasm32-unknown-unknown` build `BackendPreference::Auto` is WebGL2 through wgpu-core, whose futures are ready when made, so device creation and the blocking error scopes work on the page's one thread; `Instance::adapter_for_surface` (now `&mut self`) asks for the adapter with the canvas's surface there, since WebGL2 lists none before one exists. wgpu's web types count as `Send` and `Sync` on that one thread (`fragile-send-sync-non-atomic-wasm`). WebGL2 has no storage buffers, so the renderer's `GpuScene` takes an empty layout on such a device and only 2D pipelines draw. WebGPU in a browser needs the async device creation and error scopes this path avoids; RHI-33 built the first, RHI-34 the second.

**Done (a WebGPU device on the page, RHI-33, done).** `Instance::new_async`, `adapter_for_surface_async` and `create_device_async` make a device without blocking; off the web they are the blocking calls. In a browser, `new_async` with `Auto` asks for WebGPU when `navigator.gpu` gives an adapter (wgpu's `new_instance_with_webgpu_detection`), lists that adapter, and falls back to WebGL2, whose adapter comes with the canvas's surface. The blocking `Instance::new` cannot ask `navigator.gpu`, so it stays WebGL2 in a browser. The blocking and async paths share one device request (`request_device`) and one build after it (`Device::build`). wgpu has its `webgpu` feature beside `webgl` on wasm32. On a page, `euc_client::run` opens the window in `resumed`, a `wasm-bindgen-futures` task awaits the device and opens the client on it, and the game is made once that lands. Until RHI-34 the page asked for `BackendPreference::Gl` (`PAGE_BACKEND` in the client), because every resource creation popped its error scopes with a blocking wait, which never returns on WebGPU; RHI-34 removed the waits and made it `Auto`, with async recovery.

**Done (no blocking waits on a page, RHI-34).** In a browser build (wasm32) no RHI call waits, on WebGPU or WebGL2. The blocking calls (`Device::wait_idle`, `Fence::wait`, `Readback::wait`, `TimestampReadback::wait` and the reads built on them, and `PipelineCache::wait` on a `Pending` pipeline) return `RhiError::WouldBlock` naming the async form, and log one `Unsupported` record per call site; a refused call has no side effect, a lost device answers `DeviceLost` first, `get_or_create_blocking` returns a cache hit as it stands, and `Device::waits_block` is false there. `end_frame` polls instead of waiting for the frames in flight, so `completed` moves only through the queue's work-done callbacks (WebGPU's `poll` returns at once whatever it is asked). On a WebGPU page a resource's creation pushes no error scope: it returns its handle and its error reaches the log through the uncaptured-error handler, an out-of-memory error as `ValidationKind::OutOfMemory`; a pipeline is `Pending` until a later `poll` or `end_frame` reads its scopes, then `Ready` or `Failed`. The two scopes may answer apart, so each answer is kept until both have come (RHI-48). The fallback latency provider cannot be turned on in a browser, and `SystemClock::sleep_ns` there returns at once and reports the call. `DeviceCaps::shader_depth_loads` is false on GL, where naga's GLSL cannot read depth texels (the UI then builds its shader without the scene-depth tap). `BackendPreference::BrowserWebGpu` asks a browser for WebGPU alone. The client asks for `Auto` on a page and recovers a lost device there through `window_device_async` on the same backend, retrying Chrome's adapter request while it has none; `xtask web --smoke` checks both backends, with a device loss each. Not built: the 3D blocking readbacks on a page (`PassTimings::read`, `scene_readback`, `Renderer::capture`), which return `WouldBlock` and are RHI-35's to move to the async forms.

**Built (a texture read without waiting and a readable canvas, VER-40, done).** `Device::read_texture_async` copies one mip and layer to the CPU without waiting: the copy is submitted at once, and its `TextureReadback` (a future, like `Readback`) gives the `TextureData`, rows packed, from `try_take` after a later `poll` or `end_frame` (`read_texture` is it plus a wait). A layer the texture does not have is refused before anything is copied. On a page `read_texture`, `read_buffer` and `read_timestamps` refuse before they allocate or submit anything. `SwapchainDesc::readable` asks for swapchain images that can be copied from, so a frame can be read before it is presented; `Swapchain::readable` says whether the surface allowed it. A browser's WebGPU canvas does, though `wgpu` reports only `RENDER_ATTACHMENT` for it; `wgpu`'s GL surfaces, WebGL2's among them, do not. A surface without an sRGB format (a browser's WebGPU canvas offers only linear ones) is drawn through an sRGB view of its linear format when no format is asked for, so a WebGPU page shows the colours a native or WebGL2 window does: before, its frames were written linear and shown too dark, which VER-40's frame check found. An external texture is viewed in the format it was registered with, and a surface offering no format the RHI can name is refused with `RhiError::Surface`.

**Done (the WebGPU profile and the 3D readbacks, RHI-35).** `DeviceDesc::web_profile` gives a native device a browser's WebGPU profile: only the features WebGPU defines, without immediates, and exactly its default limits. `Device::web_profile` reports it. `EUC_RHI_WEB_PROFILE=1` sets it in `DeviceDesc::for_test` and `Device::headless_for_test` only. The audit it ran (`plans/p4w-rhi35-audit.md`) found one failing limit, 8 storage buffers per stage, which 87 pipelines exceed, and 3D pipelines that treat `Pending` as an error. Both are filed: REND-47, REND-48, GEOM-28, MAT-24, CHAR-24 and VER-42. `Device::simulate_page` (public since RHI-35) runs a native device under a page's rules for tests. It exists only in tests: this crate's own, and other crates' through the non-default `test-support` feature, which they turn on under `[dev-dependencies]`. The layers check (`xtask check-deps`) refuses any test-only feature of an engine crate turned on anywhere else (REND-47's K1). `PipelineCache::released` says whether a handle's last hold was given back, since its status then reads `Failed` though nothing failed; the renderer forgets such a handle (REND-47). Since VER-42, `DeviceDesc::web_profile_storage_per_stage` (set only by `DeviceDesc::for_test` from `EUC_RHI_WEB_STORAGE_COUNT`) lifts the wgpu device's storage buffers per stage under the profile while its `DeviceCaps` keep the profile's count (8 on a default adapter), so the engine still makes a page's choices, and a device it is set on logs every pipeline it creates with its layout signature and storage buffers per stage, with or without the profile, for `xtask web-storage`; the adapter line names default or adapter limits.

**Done (ETC2, EAC and RGB9E5 textures, APIPE-50b).** `Format` gains `Etc2Rgb8Unorm`, `Etc2Rgb8UnormSrgb`, `Etc2Rgba8Unorm`, `Etc2Rgba8UnormSrgb`, `EacRg11Unorm` (4 x 4 blocks) and `Rgb9e5Ufloat` (core in WebGPU, filterable), and `Format::compression()` names a block format's family (`TextureCompression::Bc` or `Etc2`). `DeviceCaps` gains `texture_compression_etc2` and `texture_compression_astc` from the adapter's features (both in the caps JSON) and `supports(format)`, which checks a format against its own family's flag. The device requests ETC2 and ASTC where the adapter has them; `DeviceDesc::etc2_textures: false` withholds ETC2, as a browser adapter without it would, and `create_texture` refuses a block format whose family the device lacks, naming the family. `euc_rhi_vulkan` maps the formats and reports both flags false until it requests the features. No ASTC format is added: the flag is read so a later `web-client-astc` package can be chosen.

**Done (no view of a copy-only texture, POST-32, done).** `Device::create_texture` makes its whole-texture view only when the usage allows one (`TextureUsage::has_view_usage`: sampled, storage, colour or depth target). A copy-only texture gets none, which Vulkan requires (VUID-VkImageViewCreateInfo-image-04441, found on `post.capture.Final` by the 1.4.304 validation layer), and a bind group that binds such a texture is refused by name. Copies and readback need no view. Test: `a_copy_only_texture_gets_no_view_and_still_copies`.

**Known (the validation layer's own race on llvmpipe, RHI-40, done).** GPU test binaries crashed in the gate about one full run in three, inside `libVkLayer_khronos_validation` 1.3.275. That layer's global dispatch map has no lock, so one test's instance or device creation or drop races another test's Vulkan call in the same process (Vulkan-ValidationLayers#4391). With the layer off, `client_2d` ran 1,800 times without a crash; with it on, it crashed 4 times in 3,300. The CTS crash in the attribution loop has the same shape: frame 0 is in the layer, and another thread is in `vkCreateDevice` and `Instance::new`. Nothing in the RHI changes. `xtask ci` runs tests one at a time on a layer older than 1.4.304 (build-system, BUILD-44 and RHI-40), and a newer layer in the gate container returns them to parallel. Findings: `ci-logs/p4m/rhi40/findings.md`.

**Built (a plain swapchain, RHI-49, review).** `SwapchainDesc::plain` asks for a surface format without the sRGB conversion.

**Built (the graphics API asked for, RHI-50, review).** `rhi.api` and `Instance::adapters_for_surface` put one API's adapters first and keep the rest to fall back on. The newer Direct3D 12 shader compiler is used when `dxcompiler.dll` is beside the game (RHI-51). Within an API a separate card goes before built-in graphics, and `--adapter` puts a named card first (RHI-59, review).

**Built (pipelines together, RHI-52, and saved while playing, RHI-53, review).** `PipelineCache::batch` compiles what a builder asks for on up to 8 threads and says how far it is. The `.mpso` file is saved about a second after new pipelines stop coming, once a frame has drawn. On Direct3D 12 it holds the list of pipelines only; the shaders are RHI-54.

**Built (which Direct3D 12 compiler, RHI-55, review).** `dxcompiler.dll` is used only from the executable's own folder, by its full path; `Instance::dx12_compiler()` says which compiler was picked, and the client logs it. Not yet run on Windows.

**Built (Direct3D 12's compiled shaders on disk, RHI-54, review; off by default).** `rhi.dx12_shader_cache` keeps what `D3DCompile` made in a `.dxbc` file beside the `.mpso` one, and later starts load it through `wgpu`'s passthrough shaders. A pipeline comes from it only when the driver accepted it before and its HLSL, derived again, is the same; the file belongs to one set of device features and limits, `wgpu` version and compiler file. Debug builds and `api_validation` compile as before. Run in Wine only, never on a real Windows computer. With `dxcompiler.dll` nothing is kept (RHI-56).

**Built (a smaller picture enlarged, POST-40, review).** `Enlarger` keeps an image to draw into and fills a larger target from it.

## Purpose and scope

The RHI (render hardware interface) is the only crate family that talks to a graphics API. It
gives the rest of the engine a thin, explicit, thread-friendly model of the GPU: devices, queues,
command encoders, bindless resources, pipelines, synchronisation, ray-tracing structures and the
swapchain. It is deliberately close to Vulkan 1.3 / D3D12 Enhanced Barriers / Metal 3 semantics
so that native backends are a translation, not a reinterpretation, and so the render graph can
make every scheduling decision itself.

The RHI also owns the last link of the input-to-photon chain: present timing, low-latency modes
and frame pacing hooks that make competitive responsiveness possible.

**In scope**

- Adapter enumeration, device creation, capability/feature-tier reporting.
- Queues (graphics, async compute, copy) and cross-queue synchronisation via timeline fences.
- Multi-threaded command recording; command list submission.
- Resources: buffers, textures, samplers, views; GPU memory heaps, sub-allocation, aliasing of transient resources.
- Bindless descriptor heaps (one global heap for resources, one for samplers).
- Pipelines (graphics, compute, mesh/task, ray tracing), pipeline state cache on disk and in memory.
- Explicit barriers / resource state transitions (validated, not inferred).
- Upload and readback paths (staging rings, GPU decompression hooks for streamed assets).
- Ray-tracing acceleration structures (BLAS/TLAS build, update, compaction).
- Timestamps, pipeline statistics, occlusion queries.
- Swapchain, HDR surfaces, present modes, low-latency present (Reflex / Anti-Lag / Xe Low Latency hooks), frame pacing.
- GPU crash diagnostics: breadcrumbs, device-lost reports, vendor crash dump integration.
- A validation layer of our own (state tracking, handle lifetime, bindless index checks) for debug and agent runs.
- A headless null backend and a deterministic software path for CI.

**Out of scope (owned elsewhere)**

- Deciding what to render, pass ordering, barrier placement and transient aliasing policy: [renderer](renderer.md) (render graph).
- Shader languages, compilation, permutations, material graphs: [materials-shaders](materials-shaders.md). The RHI consumes compiled bytecode blobs.
- Geometry clustering, culling and streaming policy: [geometry](geometry.md).
- OS windows and native surface handles: [platform](../core/platform.md) (`Window`, `SurfaceHandle`).
- CPU-side memory budgets and allocator policy: [memory](../core/memory.md). The RHI owns GPU heaps only.
- Upscaler/frame-generation SDK integration: [post-upscaling](post-upscaling.md) (uses RHI interop hooks).
- Frame loop and pipelining depth: [runtime-kernel](../core/runtime-kernel.md) (`FrameLoop`); the RHI supplies present timing back to it.

## What to build

1. **Core API crate (`euc_rhi`)**: backend-agnostic traits and handle types listed in the API sketch; no backend code. Every public type is `Send + Sync` where the underlying API allows it.
2. **Backend trait (`RhiBackend`)**: the internal contract each backend implements; static dispatch via a cargo feature per backend plus an enum-dispatch `Device` for multi-backend editor builds.
3. **Adapter and capability model**: `AdapterInfo`, `DeviceCaps` and `FeatureTier` (T0 minimum: compute + bindless sampled textures; T1: mesh shaders, 64-bit atomics, ray query; T2: full RT pipelines, work graphs, sampler feedback). Engine features query tiers, never vendor IDs.
4. **Handle system**: generational 32-bit handles (`Buffer`, `Texture`, `Sampler`, `AccelStruct`, pipelines) backed by per-type pools; deferred destruction queued until the GPU timeline passes the last-use fence value.
5. **GPU memory manager**: per-heap TLSF sub-allocators, dedicated allocations for large render targets, placed resources for aliasing, residency tracking with an `RhiMemoryBudget` report per heap class (device-local, upload, readback, device-local-host-visible / ReBAR).
6. **Bindless heap (`BindlessHeap`)**: one large shader-visible descriptor heap (default 1M resource descriptors, 2,048 samplers); free-list allocation; stable `BindlessIndex` per view handed to shaders; descriptor writes batched and flushed before submission.
7. **Command encoding (`CommandEncoder`)**: per-thread command pools, record from any kernel job, close into immutable `CommandList`s; render, compute, copy, RT and mesh-dispatch commands; push constants (≤ 128 B) as the only per-draw binding path.
8. **Queues and submission (`Queue`)**: graphics, async compute, copy; batched submit of command lists with wait/signal on timeline `Fence`s; queue priorities.
9. **Barriers**: explicit `Barrier` lists (global, buffer, texture subresource) using access/stage/layout triples modelled on D3D12 Enhanced Barriers; split barriers (begin/end); queue ownership transfers.
10. **Pipelines (`PipelineDesc`, `PipelineCache`)**: graphics, compute, mesh/task and RT pipeline creation from bytecode; content-hashed pipeline keys; async compilation on kernel jobs; on-disk cache with driver-blob and our own key index.
11. **Upload/readback**: frame-ring staging buffers, a copy-queue upload scheduler with deadlines, readback with fence-gated futures; GPU decompression entry point (GDeflate-class) for [io-streaming](../assets/io-streaming.md) payloads.
12. **Ray tracing**: `AccelStruct` BLAS/TLAS build, refit, compaction and batch builds; instance buffer format; scratch-memory pooling.
13. **Queries and timestamps (`GpuTimestamp`)**: timestamp pools per queue, calibrated to CPU time so GPU spans appear on the same Tracy timeline; pipeline statistics; occlusion queries (debug only).
14. **Swapchain (`Swapchain`, `PresentMode`)**: creation from `SurfaceHandle`, resize, HDR10/scRGB formats and metadata, VRR awareness, waitable-swapchain frame latency control, present timing feedback.
15. **Low-latency module**: one `LatencyProvider` trait with backends for NVIDIA Reflex, AMD Anti-Lag 2, Intel XeLL and a vendor-neutral fallback (waitable swapchain + CPU sleep to target); exposes simulation-start, render-submit and present markers.
16. **GPU crash diagnostics**: breadcrumb buffer written by markers at pass boundaries, device-lost handler that reads breadcrumbs and emits a `CrashReport` via [diagnostics](../core/diagnostics.md); vendor hooks (Aftermath-class, DRED) behind optional features.
17. **Validation layer (`euc_rhi` feature `validate`)**: tracks resource states per subresource, handle lifetimes, bindless index validity, queue ownership and fence ordering; reports structured `RhiValidationError`s that agents can act on.
18. **Null and software backends**: a null backend (records, validates, does nothing) for server builds and tests; a software rasteriser path via `wgpu` on a CPU adapter (lavapipe/WARP) for deterministic golden images in CI.
19. **`wgpu` backend (v1)**: implements the API over `wgpu`, emulating what is missing (see "How it works").
20. **Native backends (v2)**: `euc_rhi_vulkan` (Vulkan 1.3 + extensions), `euc_rhi_d3d12` (Agility SDK, Enhanced Barriers), `euc_rhi_metal` (Metal 3 argument buffers); console backends under NDA in private repos implementing the same trait.
21. **Debug tooling hooks**: RenderDoc/PIX capture triggers, object debug names, GPU marker regions mirrored from `tracing` spans named `euc.rhi.*` and `euc.render.*`.
22. **Agent surface**: device/caps queries, memory report, pipeline-cache stats, capture trigger, validation-error stream, latency stats (see Agent surface).
23. **Conformance test suite (`euc_rhi_cts`)**: backend-agnostic tests every backend must pass, plus image goldens for a set of reference passes.

**Done (Vulkan instance, device and queues, RHI-10a, done).** `euc_rhi_vulkan` (L2, over `ash` 0.38, the line `wgpu` already builds on) is the native Vulkan backend's first slice. It opens the Vulkan loader at run time (a machine without one lists no adapter), turns on the Khronos validation layer when `InstanceDesc::api_validation` asks and it is installed (never required; its errors reach each live device's validation log as `ValidationKind::Backend`), and lists adapters with Vulkan 1.3, timeline semaphores, `synchronization2` and dynamic rendering, with the `DeviceCaps` the driver reports: limits as the driver gives them, mesh shaders, ray tracing and vendor latency off and the tier T0 until RHI-14 and RHI-16, `async_compute` true only when async compute has a queue of its own, `dedicated_memory_bytes` the device-local heaps of a discrete or virtual adapter (0 on integrated and CPU ones), and the heaps themselves from `memory_heaps`. The device maps graphics, async compute and copy onto the adapter's queue families (dedicated families first, spare queues next, sharing last: `plan_queues`), keeps one device timeline whose serials every queue signals on its own timeline semaphore under one submit lock, so serials rise across kinds and `completed_serial` covers every serial before it, and makes timeline `Fence`s as timeline semaphores with `euc_rhi`'s rules (a wait on an unpromised value or a signal that does not raise its fence refuses the submit before Vulkan sees it). Command lists record into a command pool each, recycled when their submit completes. A fence value further than the driver's `maxTimelineSemaphoreValueDifference` (at least 2^31 - 1) from its fence's current value or a wait outstanding on it is refused too, and a queue that sat idle has its semaphore raised from the host before a serial that far ahead is signalled on it; one submit signals a fence at most once, and a signal on a fence another queue is still signalling needs a wait on that value (RHI-37, done). A loss from a submit, wait or counter read, or `simulate_loss`, freezes the timeline: every later call returns `RhiError::DeviceLost` or does nothing. The types have `euc_rhi`'s names and calls and take its descriptions, caps and errors; the conformance suite's area files take their API from a `target` module, so `instance.rs`, `device.rs` and `queues.rs` run on this backend unchanged (44 tests on lavapipe, validation layer clean), with `wgpu_only!` and `needs!(areas; ...)` dropping the `wgpu`-only tests and those of areas not built yet. Nothing in the engine uses the crate yet and `rhi.backend` is not read: where `euc_rhi::Device` forwards to a native backend is decided when memory and copies exist. Memory (RHI-10b), staging and copies (RHI-10c) and readback (RHI-10d) are next.

**Done (Vulkan memory, RHI-10b, done).** `euc_rhi_vulkan` carves GPU memory itself: a TLSF sub-allocator (O(1) allocate and free, 256-byte units, alignment by padding) over blocks of one memory type each, kept apart for buffers and optimally tiled images; a heap of 1 GiB or more takes 256 MiB blocks, a smaller one an eighth of itself, each type's first block an eighth of that and doubling, with one empty block kept per type. Render targets of 32 MiB and up, anything over half a block, and whatever the driver prefers dedicated get an allocation of their own. Each `MemoryLocation` takes a list of memory types in order (device-local not host-visible; upload host-visible coherent not device-local; readback host-visible cached; `DeviceUpload` ReBAR where a device-local host-visible heap is over 256 MiB, plain device-local memory otherwise). Buffers and textures carry `euc_rhi`'s handles (every handle type gained `from_raw`) and checks, textures checked against the adapter's image format limits, and destruction frees the object and its memory once the serial current at the destroy has completed, any pending upload into it has been carried by a submit that completed, and no command list names it; submitting a list that names a destroyed placed resource returns `InvalidHandle` (any destroyed resource, until RHI-12b). An allocation past its heap's size or the driver's allocation count is refused as out of memory. Both backends gain transient heaps and placed resources (`create_transient_heap`, `place_buffer`, `place_texture`, `buffer_placement`, `texture_placement`, `destroy_transient_heap`): on Vulkan they share the heap's memory, on `wgpu` each is a dedicated resource checked against the same bounds at 64 KiB alignment. `Barrier::Aliasing` names a buffer or a texture (`Placed`), and `euc_rhi::AliasTracker` is the aliasing check both backends run at submit: overlapping placed resources used in one submit without an aliasing barrier making the later one active log `ValidationKind::Aliasing` (code 10). `memory_budget` gives `RhiMemoryBudget` per heap class: the driver's budget (`VK_EXT_memory_budget`) or the heap's size, the memory the device holds there, and its blocks' fragmentation. Nothing raises `MemoryPressure` from it yet. Staging and copies (RHI-10c) and readback (RHI-10d) are next.

**Done (Vulkan staging and copies, RHI-10c, done).** Uploads on `euc_rhi_vulkan` go through the same staging ring contract as on `wgpu`: the ring's chunk model and serial rule now live in `euc_rhi::staging_core` (`StagingCore`, `TexelLayout`, `check_texture_upload`, the fill rules), which both backends drive. On Vulkan a chunk is a transfer-source buffer in upload memory, and every host-visible block and dedicated allocation is mapped once, when it is allocated, and never unmapped, so nothing maps or unmaps per frame and a chunk is writable again as soon as the submit that last read it completes. Device-path uploads (`write_buffer`, `write_buffer_with`, `write_texture`, `create_buffer_init`, `create_texture_with_levels`) join a pending list that the next submit on a queue of the graphics family records first in its batch, between full memory barriers (`flush_uploads` submits it alone); a submit on another queue waits for the newest uploads while they run. A `MemoryLocation::DeviceUpload` buffer in host-visible coherent memory (ReBAR, or unified memory) is written in place when no submit in flight uses it and no staged write into it waits, counted in `StagingStats::direct_writes` (0 on `wgpu`); elsewhere it stays device-local memory written through the ring (RHI-10b's choice, kept: GPU reads stay off the PCIe bus). The copy commands (`copy_buffer`, `copy_buffer_to_texture`, `clear_buffer`, `update_buffer`, `copy_from_staging`, `copy_staging_to_texture`) make `euc_rhi`'s checks, log and skip a bad copy, and each has a full memory barrier before it and at its list's end until RHI-11 issues precise ones; texture copies in a list for a queue outside the graphics family are logged and skipped until RHI-11; images rest in `GENERAL`, moved there from `UNDEFINED` by the pending list before their first use. The CTS's staging file runs on Vulkan (91 tests on lavapipe, validation layer clean); its six tests that read bytes back run since RHI-10d.

**Done (Vulkan readback, RHI-10d, done).** Reads on `euc_rhi_vulkan` follow the same readback ring contract as on `wgpu`: the ring's chunk model, serial rule and wakers now live in `euc_rhi::readback_core` (`ReadbackCore`, `Wakers`, `TextureRead`, `check_buffer_read`), which both backends drive. On Vulkan a chunk is a transfer-destination buffer in readback memory (host-visible cached where the adapter has it), mapped once for its life. `Device::read_buffer`, `read_buffer_async`, `read_texture` and `read_texture_async` put a copy in a pending list that the next submit on the graphics family records after the pending uploads, and that submit waits for the newest work of every other queue, so a read sees all work submitted before the call; `CommandEncoder::read_buffer` records its copy in the list. A `MemoryLocation::Readback` buffer is read in place, without a copy: until the read is taken, writes to it are logged and skipped, and its memory is kept if it is destroyed. Each list that writes readback memory ends with a barrier to the host, and memory that is not coherent is invalidated in whole atoms when a read's serial completes, which is when its bytes are given out and its waker runs. A refused submit fails the reads it carried, and a lost device fails every read with `DeviceLost`. `copy_texture` and `copy_texture_to_buffer` join the copy commands, with `euc_rhi`'s checks. The CTS's buffer, texture, lifetime and readback files run on Vulkan except their pass and timestamp tests (182 tests on lavapipe, validation layer clean).

**Done (Vulkan barriers, RHI-11a, done).** `euc_rhi_vulkan` issues the barriers it is given. A table maps each `AccessScope` flag and `TextureState` to its pipeline stages, accesses and image layout. Every mip and layer of an image has a state: a list notes the state it needs each one in first and the one it leaves it in, and the submit, under its lock, puts a short list of layout moves in front of each list whose images rest elsewhere; a refused submit changes no state. `Global`, `Buffer` and `Texture` barriers go through `vkCmdPipelineBarrier2` with their own scopes, a split one as `vkCmdSetEvent2` and `vkCmdWaitEvents2`, and `Aliasing` as a full barrier after which the texture starts from `UNDEFINED`, so its first layout move never runs while the memory is another resource's. `before: Undefined` discards the contents. The checks and `tracked_state` are `euc_rhi`'s. A copy asks for what it needs: one barrier for the first of a list, one between copies that touch the same bytes, a layout move where the image is in another state, and one at the end of the list for what no barrier of the caller's covers. `InstanceDesc::api_validation` turns on the layer's synchronisation checks with the layer. The CTS's barriers file runs on Vulkan except its pass tests (204 tests on lavapipe, validation layer clean). Queue ownership and async compute (RHI-11b) are next.

**Done (Vulkan compute, RHI-12a, done).** `euc_rhi_vulkan` runs the engine's WGSL as compute. Views, samplers and bind group layouts are shared by what they describe; a view lives as long as its texture, the other two as long as the device. A bind group is a descriptor set, checked against its layout as `wgpu` checks it and written once. A kept one goes back to its pool when no list holds it and the last submit that did has completed; `bind_transient`'s come from pools the command list owns, reset with it. WGSL becomes SPIR-V 1.6 through `naga` at the version `wgpu` locks, with bounds checks on buffers and arrays, bounded loops and robust access on. `PipelineCache` runs on the same table and compile thread as `euc_rhi`'s (`euc_rhi::pipeline_core`, moved there by this package), so holds, release and `Pending` mean the same on both; it has no disk file yet (RHI-12d). Compute passes have `euc_rhi`'s calls, messages and counts, and check before each dispatch what `wgpu` would. A dispatch notes every resource its groups name, moves images to the state they are bound in and waits for what it must, as copies do. The shared conformance suite runs 300 tests on Vulkan (lavapipe, validation layer and synchronisation checks clean).

**Done (Vulkan drawing, RHI-12b, review).** `euc_rhi_vulkan` draws. Render pipelines are made for dynamic rendering, checked first as `wgpu` checks them, with viewport and scissor dynamic and clip space as `wgpu`'s. A render pass has `euc_rhi`'s calls, messages and counts. Its commands are kept as plain data until `end_render_pass`, which records one barrier for everything the pass uses and then the pass, so two passes that draw into one target need no barrier from the caller. A pass whose attachments cannot be used is reported and its draws are skipped; a draw that lacks something, reads past a buffer or uses in another way what the pass writes is reported and left out. Direct, indexed, indirect, multi and count draws all run, a count draw by the GPU's count where the adapter has it. Buffers, textures, pipelines, command buffers, passes and markers carry their names into frame captures and the layer's messages through `VK_EXT_debug_utils`. Recording a steady frame allocates nothing. A list may be submitted after a buffer or texture it uses was destroyed, as on `wgpu`: the resource then waits for that submit (a placed one is refused). The shared conformance suite runs 398 tests on Vulkan, and `euc_rhi`'s sprite and enlarging passes run there from their own source (lavapipe, validation layer and synchronisation checks clean).

**Done (Vulkan timings and device loss, RHI-12c, review).** `euc_rhi_vulkan` times passes and says what the GPU was doing when it was lost. A timestamp pool is a query pool and a buffer of two words a slot; a list copies what it wrote into the buffer before it ends, so a slot nothing wrote reads 0 and resolving is a copy. `timed_pass`, `take_resolved_passes`, `record_gpu_spans` and the clock calls are `euc_rhi`'s, over one shared `timer_core`. Each pass has two words in a small buffer the CPU can read (`DeviceDesc::breadcrumbs`, on by default): the GPU writes one where the pass begins and the other once it has finished. At a loss they are read once, and `lost_info` and `lost_report` give each pass of the submits in flight a `PassProgress` (`Queued`, `Started`, `Finished`, or `Unknown` without marks), so the report names the pass that was running and not only its submit; the report and the ring of the last 64 submits are shared through `lost_core`. Every area of the conformance suite now runs on Vulkan (433 tests, lavapipe, validation layer and synchronisation checks clean). No real device loss and no real GPU yet (VER-23).

**Done (the Vulkan swapchain, RHI-12f, review).** `euc_rhi_vulkan` presents to a window, with `euc_rhi::Swapchain`'s calls: Win32, Xlib, XCB and Wayland surfaces from the window's own handles, formats, present modes and frame latency chosen by the rules `euc_rhi` uses (shared as `euc_rhi::swapchain_core`), sixteen-bit float images shown as scRGB where the surface takes them, a resize, an outdated or minimised window, and a lost surface made again for the same window. The first submit that uses an image waits for its acquire, whichever queue it is on. `present` makes the last one, which also ends the image's handle, so a list that comes later is refused. A replaced `VkSwapchainKHR` is destroyed once its submits, its presents and every list that names its images are done. An acquire waits for the frames ahead: until they are shown with `VK_KHR_present_wait`, else until they are drawn. The low-latency provider runs on the Vulkan device. Tested on surfaces with no window and by hand in an X11 window, on lavapipe; real drivers, Windows and Wayland are VER-23's.

## How it works

### Architecture

```mermaid
flowchart TB
    subgraph Consumers["L3 consumers"]
        RG[euc_renderer<br/>render graph]
        MAT[euc_materials<br/>bytecode + pipeline keys]
        GEO[euc_geometry / euc_lighting / euc_post / euc_vfx<br/>passes recorded via render graph]
    end
    subgraph RHI["euc_rhi (L2)"]
        API[Public API<br/>handles, encoders, queues]
        VAL[Validation layer<br/>feature 'validate']
        MEM[GPU memory manager<br/>TLSF heaps, aliasing]
        BIND[BindlessHeap]
        PSO[PipelineCache]
        LAT[LatencyProvider]
        DIAG[Breadcrumbs + device-lost]
    end
    subgraph Backends
        W[euc_rhi_wgpu v1]
        VK[euc_rhi_vulkan v2]
        DX[euc_rhi_d3d12 v2]
        MT[euc_rhi_metal v2]
        NULL[null / software]
        CON[console backends]
    end
    RG --> API
    MAT --> PSO
    GEO --> RG
    API --> VAL --> W & VK & DX & MT & NULL & CON
    API --- MEM & BIND & PSO & LAT & DIAG
```

The public API is a set of concrete types (`Device`, `Queue`, `CommandEncoder`, ...) that forward
to the active backend. Shipping builds compile one backend per platform and dispatch statically
(no virtual calls on the hot path). The editor build may enable several backends and dispatch
through a small enum, which costs one predictable branch per call.

### Resource model

- Every resource is a **handle** (`u32` index + `u32` generation packed in `u64`), never a
  reference-counted object. Handles are `Copy`; ownership is explicit: whoever created a
  resource destroys it. Destruction is deferred: the handle goes into a per-frame retire list
  tagged with the current timeline value of every queue; the slot is freed when all those
  values are complete. This avoids refcount traffic on the hot path (millions of handle copies
  per frame in GPU-driven code) and makes lifetime bugs detectable by the validation layer.
- Descriptions are plain `Reflect` structs (`BufferDesc`, `TextureDesc`) so the render graph,
  agents and the editor can serialise and inspect them.
- **Memory**: device-local heaps are carved by a TLSF allocator (O(1) alloc/free, bounded
  fragmentation) in 256 MB blocks. Render targets ≥ 32 MB get dedicated allocations. Transient
  render-graph resources are *placed* into an aliasing heap; the renderer computes overlap and
  the RHI only validates that aliased resources are never simultaneously live (aliasing barrier
  required between users).
- **Budgets**: the RHI reads OS/driver budget (DXGI `QueryVideoMemoryInfo`, `VK_EXT_memory_budget`)
  every frame, publishes `RhiMemoryBudget` per heap class, and raises a GPU-memory-pressure signal
  through [memory](../core/memory.md)'s `MemoryPressure` event channel (tag `MemTag::Gpu*`) so
  streaming and the renderer can evict.

### Bindless model

All shader-visible resources live in one `BindlessHeap`. Creating a view returns a
`BindlessIndex` (u32). Shaders access resources by index from push constants or GPU-scene buffers
(`ResourceDescriptorHeap[idx]` in HLSL/Slang, descriptor-indexing arrays in Vulkan, argument-buffer
tier 2 in Metal). There are no per-draw descriptor sets. Consequences:

- One root signature / pipeline layout for the whole engine (push constants + heap), so pipeline
  creation never depends on binding layouts and PSO keys shrink.
- GPU-driven rendering ([geometry](geometry.md)) can draw millions of instances with different
  materials from one indirect call because material data references textures by index.
- Index validity is a correctness hazard; the validation layer keeps a shadow table (generation per
  slot) and an optional GPU-side check mode writes out-of-range or stale accesses into a debug buffer.

### Command recording and threading

```text
Kernel worker jobs (render graph pass recording, N in parallel)
  job k: encoder = device.encoder(QueueKind::Graphics, thread_pool_slot)
         encoder.begin_pass(..); encoder.dispatch/draw..; encoder.end_pass()
         list_k = encoder.finish()             -> CommandList (immutable, Send)
Render submit (one job, critical priority)
  queue.submit(&[list_0..list_n], waits=[..], signals=[(fence, value)])
```

- Each kernel worker owns a command-pool slot per queue per frame-in-flight; pools reset when the
  frame's fence completes. No locks during recording.
- Recording order across encoders does not matter; submission order defines execution order.
- Descriptor writes are lock-free appends into a per-thread staging list merged before submit.
- No RHI call blocks on the GPU except `Fence::wait` and explicit readback waits, which are
  forbidden on the main thread in shipping builds (validation error in debug).
- In a browser build (wasm32) no RHI call waits at all, on WebGPU or WebGL2: the page has one
  thread, and a promise settles only when its task queue runs. The blocking calls return
  `RhiError::WouldBlock`, naming the async form, and log one `Unsupported` validation record per
  call site; `end_frame` polls instead of waiting for the frames in flight (RHI-34), and
  the page's loop asks `Device::frame_room` before each frame, so no more than
  `rhi.max_frames_in_flight` are queued (RHI-46, review). A page that has had no room for 10 s
  draws one frame anyway.

### Synchronisation

- **Timeline fences** (`Fence`, a u64 counter per fence) for all CPU↔GPU and queue↔queue sync. A
  frame typically uses one fence per queue; async compute waits on graphics values and vice versa.
- **Barriers are explicit** and supplied by the render graph. The RHI never infers transitions on
  native backends, except for copies and dispatches: on Vulkan one the caller readied no barrier for
  moves its images and orders itself, since work outside a render graph relies on it (RHI-11a,
  RHI-12a). On `wgpu`
  (which tracks state itself) our barrier calls are validated and then dropped. This keeps both paths behaviourally identical under the validation layer.
- Barrier model: `{stage_before, access_before, layout_before} → {stage_after, access_after,
  layout_after}` per subresource range, plus `Global` and `Aliasing` barriers. Split barriers let
  the render graph begin a transition early and end it just before use.
- Queue ownership: resources declare `SharingMode::Exclusive` (default) or `Concurrent`;
  exclusive resources moving between queues require release/acquire barrier pairs, emitted by the
  render graph and checked here.

### Pipelines and the pipeline cache

1. [materials-shaders](materials-shaders.md) produces bytecode blobs keyed by `ContentHash`.
2. A `PipelineDesc` combines bytecode hashes with fixed-function state (blend, raster, depth,
   formats). Its hash is the `PipelineKey`.
3. `PipelineCache::get_or_create(desc)` returns immediately with a `PipelineHandle` in state
   `Pending`, `Ready` or `Failed`; creation runs on a background kernel job at `TaskPriority::Background`.
   Draws using a `Pending` pipeline are skipped by the renderer, which falls back to a per-domain
   fallback pipeline (never stalls). Hitches from PSO creation are therefore impossible by
   construction; the cost moves to visible fallback, which is tracked by a metric.
4. On disk: our key index plus the driver cache blob (Vulkan `VkPipelineCache` data, D3D12
   pipeline libraries, Metal binary archives), stored per adapter/driver version. Packaging
   precompiles known keys at install time ([packaging-deployment](../build-ops/packaging-deployment.md)).

### `wgpu` backend (v1) and what it emulates

| Capability | `wgpu` status (verify at implementation time) | v1 approach |
|---|---|---|
| Bindless | Binding arrays behind native-only features | Use binding arrays where supported; else a fixed "mega bind group" of 16k textures |
| Explicit barriers | Implicit tracking | Validate ours, drop them; perf cost accepted in P1–P3 |
| Async compute queue | Single queue | Serialise onto one queue; render graph still schedules as if async |
| Mesh shaders | Experimental / partial | Disabled; geometry uses compute + indirect draw fallback |
| Ray tracing | Experimental | Disabled in v1; lighting uses screen-space + probes |
| Timeline fences | Submission indices | Map fence values to submission indices |
| Low-latency present | Not exposed | Fallback provider: `Mailbox`/`Fifo` + CPU frame limiter |
| Pipeline cache | Partial support on some backends | Use where available; our key index always |

This table is the explicit list of reasons v2 native backends exist (D5).

### Present and low latency

```text
       CPU sim N      render record N   submit N      GPU N          scanout N
 ──────|──────────────|─────────────────|─────────────|──────────────|────► time
  marker:SimStart   RenderSubmitStart  RenderSubmitEnd  PresentStart   (photon)
          ▲
   LatencyProvider::sleep() holds sim start so the GPU queue never has > 1 frame waiting
```

- `LatencyProvider::sleep()` is called by the kernel's `FrameLoop` before sampling input. It
  computes how long to delay so that the frame arrives at the GPU exactly when the GPU is free
  (Reflex-style just-in-time submission). Input is sampled after the sleep, which is where the
  latency win comes from.
- Competitive mode: max frames in flight = 1, `PresentMode::LowLatency` (Reflex/Anti-Lag when
  available, else waitable swapchain with latency 1), VRR enabled, no frame generation.
- Single-player mode: max frames in flight = 2, `PresentMode::Fifo` or `Vrr`.
- Present timing feedback (actual present and estimated scanout times) flows back to the kernel's
  frame pacer and to diagnostics as `rhi.present_to_scanout_ms`.

### GPU crash diagnostics

- Every render-graph pass writes begin/end breadcrumbs (`u32` pass id + frame) into a small
  host-visible buffer with `WriteBufferImmediate`-class commands.
- On device loss, the RHI reads breadcrumbs, identifies the last started-but-not-finished pass per
  queue, collects vendor dump data if enabled, and produces a `CrashReport` attachment with pass
  names, pipeline keys and the last 64 validation warnings.
- The editor and headless agent sessions then recreate the device (device-lost recovery) instead
  of exiting, so an agent can iterate on a crashing shader without restarting the engine.

### Memory layout and hot path rules

- Handle pools are dense arrays per type with 64-byte aligned slots; lookup is index + generation
  compare.
- Per-frame transient CPU data (barrier lists, submit lists) comes from the kernel's
  `FrameAllocator`; no heap allocation on the recording hot path.
- All backend objects are created off the critical path except staging and transient placement,
  which are O(1) sub-allocations.

### Upload staging ring

```text
           alloc (bump)                submit S (close)                 retire pass
Free ──pop──► Open ──────► Open ──────────────────────► Closed ──────────────────────► Free (pooled)
 ▲   (mapped)    writers>0 allowed          │ unmap after writers==0     │ serial<=completed     │ or destroyed
 │                                          │ (write-through: queue.     │ && map callback Ok     │ (dedicated,
 │                                          │  write_buffer of [0,used)) │                        │  over-cap)
 │                                          ▼                            │                        │
 │                          unpinned: serial := S, map_async now ───────►InFlight                │
 │                          pinned:   wait for end_frame/wait_idle:                               │
 │                                    serial := submitted(), map_async ─►InFlight                 │
 └────────────────────────────────────────────────────────────────────────────────────────────────┘
 map callback Err (device lost) ──► Lost: destroyed, stats.lost += 1
```

1. The timeline owns the ring; every submit path goes through `Timeline::submit_raw`.
2. Before `queue.submit`, under the submit lock, every open chunk closes, the submit waits only for in-progress CPU fills, mapped chunks unmap and write-through chunks are sent, and the pending upload list goes first in the submit.
3. After the submit, unpinned chunks take its serial and are mapped again; pinned chunks (holding an in-stream slice) wait.
4. `end_frame` and `wait_idle` give pinned chunks the newest serial, map them, trim at most one idle chunk and advance the ring's frame; `wait_idle` first flushes pending uploads.
5. `collect_garbage` retires: `serial <= completed` and the mapping back is the only path to the free list.
6. `flush_uploads` submits the pending list alone.
7. Device-path slices retire at their closing submit, so a headless tool needs no `end_frame` for staging to recycle.
8. A slice from another frame, or a stale one, is refused by the encoder copies (`InvalidHandle`).
9. `Queue::submit` refuses a list whose staging copies are from an earlier frame (`EncoderState`).
10. A submit or readback from inside a fill closure is refused.
11. Destroying a buffer or texture the pending list still copies into defers its destruction past that submit.

The readback ring (RHI-22) follows the same rule with the mapping reversed: a free chunk is unmapped, copies write it, and it is mapped once it closes.

1. The timeline owns it beside staging; each submit closes its open chunks and runs its pending copies right after staging's pending uploads.
2. A device-path read records its copy and then submits, so the copy is on the GPU before the call returns and `serial()` is its submit's.
3. After the submit, closed chunks take its serial and are mapped whole. An in-stream slice (the pass timer's, and `CommandEncoder::read_buffer` and `read_timestamps`, RHI-26) is copied in a command list, and its chunk counts the in-stream copies whose list has not been submitted or dropped: a chunk is mapped by the first submit, `end_frame` or `wait_idle` that finds it closed with that count at 0, at the newest serial, so no chunk is mapped under a copy still to be submitted. An in-stream slice's chunk holds only in-stream slices; device-path reads never share it.
4. A read holds its slice until it is taken or dropped. The last release unmaps the chunk; a slice dropped before its mapping lands unmaps it when it lands.
5. `collect_garbage` retires: `serial <= completed`, every slice released and the chunk unmapped is the only path to the free list. A failed mapping destroys the chunk; dedicated chunks are destroyed at retire; one idle pooled chunk is trimmed per frame after 300 frames. After a device loss nothing retires; the ring's chunks are freed with the `Device` and the last `Readback`.
6. The ring's lock is never held across `queue.submit`, `map_async`, `unmap`, `destroy` or a poll; map callbacks take only the wakers' lock.
7. A `MemoryLocation::Readback` buffer is mapped in place, outside the ring, and dropping its read cancels the map.

## Public API sketch

Signatures only. Names in this block are canonical for the rendering group.

```rust
// ---------- Device and capabilities ----------
pub struct Instance { /* backend instance */ }

impl Instance {
    pub fn new(desc: &InstanceDesc) -> Result<Instance, RhiError>;
    pub fn adapters(&self) -> Vec<AdapterInfo>;
    pub fn create_device(&self, adapter: AdapterId, desc: &DeviceDesc) -> Result<Device, RhiError>;
}

#[derive(Clone, Debug, Reflect)]
pub struct AdapterInfo {
    pub id: AdapterId,
    pub name: String,
    pub vendor: GpuVendor,
    pub driver_version: String,
    pub dedicated_memory_bytes: u64,
    pub caps: DeviceCaps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum FeatureTier { T0, T1, T2 }

#[derive(Clone, Debug, Reflect)]
pub struct DeviceCaps {
    pub tier: FeatureTier,
    pub mesh_shaders: bool,
    pub ray_query: bool,
    pub ray_pipelines: bool,
    pub async_compute: bool,
    pub atomics_64: bool,
    pub max_bindless_resources: u32,
    pub timestamp_period_ns: f32,
    pub low_latency: LatencyBackend,   // Reflex, AntiLag2, XeLL, Fallback
    pub shader_depth_loads: bool,      // false on GL: no `textureLoad` from a depth texture (RHI-34)
}

/// The GPU device. Cheap to clone (Arc inside); all methods are thread-safe.
#[derive(Clone)]
pub struct Device { /* backend dispatch */ }

impl Device {
    pub fn caps(&self) -> &DeviceCaps;
    pub fn queue(&self, kind: QueueKind) -> Queue;

    pub fn create_buffer(&self, desc: &BufferDesc) -> Result<Buffer, RhiError>;
    pub fn create_texture(&self, desc: &TextureDesc) -> Result<Texture, RhiError>;
    pub fn create_sampler(&self, desc: &SamplerDesc) -> Result<Sampler, RhiError>;
    /// Places a resource in a caller-managed heap range (render-graph transient aliasing).
    pub fn create_placed_texture(&self, heap: HeapHandle, offset: u64, desc: &TextureDesc)
        -> Result<Texture, RhiError>;
    pub fn create_heap(&self, desc: &HeapDesc) -> Result<HeapHandle, RhiError>;
    pub fn memory_requirements(&self, desc: &TextureDesc) -> MemoryRequirements;

    /// Deferred: freed once all queues pass their current timeline values.
    pub fn destroy_buffer(&self, b: Buffer);
    pub fn destroy_texture(&self, t: Texture);

    pub fn bindless(&self) -> &BindlessHeap;
    pub fn pipeline_cache(&self) -> &PipelineCache;

    pub fn create_accel_struct(&self, desc: &AccelStructDesc) -> Result<AccelStruct, RhiError>;
    pub fn accel_struct_sizes(&self, build: &AccelStructBuildInputs) -> AccelStructSizes;

    pub fn create_fence(&self, initial: u64) -> Result<Fence, RhiError>;
    pub fn create_swapchain(&self, surface: SurfaceHandle, desc: &SwapchainDesc)
        -> Result<Swapchain, RhiError>;

    pub fn encoder(&self, queue: QueueKind) -> CommandEncoder;
    pub fn memory_report(&self) -> RhiMemoryReport;
    /// Bytes of the live textures and buffers whose label starts with `prefix` (POST-22).
    pub fn labelled_bytes(&self, prefix: &str) -> u64;
    pub fn set_debug_name(&self, obj: impl Into<RhiObject>, name: &str);
    /// Called once per frame by the renderer; retires deferred destructions, reads budgets.
    pub fn end_frame(&self, frame: u64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum QueueKind { Graphics, AsyncCompute, Copy }

// ---------- Resources (handles) ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Buffer(RawHandle);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Texture(RawHandle);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Sampler(RawHandle);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct AccelStruct(RawHandle);

#[derive(Clone, Debug, Reflect)]
pub struct BufferDesc {
    pub size: u64,
    pub usage: BufferUsage,         // bitflags: VERTEX, INDEX, STORAGE, UNIFORM, INDIRECT, COPY_SRC, COPY_DST, ACCEL_INPUT
    pub memory: MemoryLocation,     // DeviceLocal, Upload, Readback, DeviceUpload (ReBAR)
    pub sharing: SharingMode,
    pub mem_tag: MemTag,
}

#[derive(Clone, Debug, Reflect)]
pub struct TextureDesc {
    pub dimension: TextureDimension, // D1, D2, D3, Cube
    pub extent: [u32; 3],
    pub mip_levels: u16,
    pub array_layers: u16,
    pub samples: u8,
    pub format: Format,
    pub usage: TextureUsage,        // SAMPLED, STORAGE, COLOR_TARGET, DEPTH_STENCIL, COPY_*, SHADING_RATE
    pub sharing: SharingMode,
    pub mem_tag: MemTag,
}

// ---------- Bindless ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct BindlessIndex(pub u32);

pub struct BindlessHeap { /* shader-visible heap + free lists */ }

impl BindlessHeap {
    pub fn add_texture_view(&self, t: Texture, view: &TextureViewDesc) -> Result<BindlessIndex, RhiError>;
    pub fn add_buffer_view(&self, b: Buffer, view: &BufferViewDesc) -> Result<BindlessIndex, RhiError>;
    pub fn add_sampler(&self, s: Sampler) -> Result<BindlessIndex, RhiError>;
    pub fn add_accel_struct(&self, a: AccelStruct) -> Result<BindlessIndex, RhiError>;
    /// Deferred like resource destruction.
    pub fn remove(&self, idx: BindlessIndex);
    pub fn stats(&self) -> BindlessStats;
}

// ---------- Pipelines ----------
#[derive(Clone, Debug, Reflect)]
pub enum PipelineDesc {
    Graphics(GraphicsPipelineDesc),
    Mesh(MeshPipelineDesc),
    Compute(ComputePipelineDesc),
    RayTracing(RtPipelineDesc),
}

#[derive(Clone, Debug, Reflect)]
pub struct ShaderStageRef {
    pub bytecode: ContentHash,      // produced by euc_materials::ShaderCompiler
    pub entry: SmolStr,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct PipelineKey(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PipelineStatus { Pending, Ready, Failed }

pub struct PipelineCache { /* in-memory map + disk index + driver blobs */ }

impl PipelineCache {
    /// Never blocks. Compilation runs on a Background-priority kernel job.
    pub fn get_or_create(&self, desc: &PipelineDesc, bytecode: &dyn BytecodeSource) -> PipelineHandle;
    pub fn status(&self, h: PipelineHandle) -> PipelineStatus;
    pub fn prewarm(&self, keys: &[PipelineDesc], bytecode: &dyn BytecodeSource) -> PrewarmTicket;
    pub fn save_to_disk(&self, path: &std::path::Path) -> Result<(), RhiError>;
    pub fn load_from_disk(&self, path: &std::path::Path) -> Result<CacheLoadReport, RhiError>;
    pub fn stats(&self) -> PipelineCacheStats;
}

/// Provided by euc_materials so the RHI never depends on the shader toolchain.
pub trait BytecodeSource: Send + Sync {
    fn bytecode(&self, hash: ContentHash, target: BytecodeTarget) -> Option<std::sync::Arc<[u8]>>;
}

// ---------- Command encoding ----------
// Pass descriptions borrow their label (REND-56): a pass named at run time costs no copy.
pub struct RenderPassDesc<'a> {
    pub label: Cow<'a, str>,
    pub color: Vec<ColorAttachment>,
    pub depth: Option<DepthAttachment>,
    pub timestamps: Option<PassTimestamps>,
}
pub struct ComputePassDesc<'a> { pub label: Cow<'a, str>, pub timestamps: Option<PassTimestamps> }
impl<'a> ComputePassDesc<'a> { pub fn new(label: impl Into<Cow<'a, str>>) -> Self; }
impl RenderPassDesc<'_> { pub fn into_owned(self) -> RenderPassDesc<'static>; } // ComputePassDesc too
pub struct CommandEncoder { /* thread-local pool slot */ }
pub struct CommandList { /* closed, immutable, Send */ }

impl CommandEncoder {
    pub fn barriers(&mut self, barriers: &[Barrier]);
    pub fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>); // label: Cow<'a, str>, borrowed (REND-56)
    pub fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>);
    pub fn end_render_pass(&mut self);
    pub fn set_pipeline(&mut self, p: PipelineHandle);
    pub fn push_constants(&mut self, data: &[u8]);       // <= 128 bytes
    pub fn set_index_buffer(&mut self, b: Buffer, offset: u64, format: IndexFormat);
    pub fn draw_indexed(&mut self, index_count: u32, instance_count: u32, first_index: u32, base_vertex: i32, first_instance: u32);
    pub fn draw_indexed_indirect_count(&mut self, args: Buffer, args_offset: u64, count: Buffer, count_offset: u64, max: u32);
    pub fn dispatch(&mut self, x: u32, y: u32, z: u32);
    pub fn dispatch_indirect(&mut self, args: Buffer, offset: u64);
    pub fn dispatch_mesh(&mut self, x: u32, y: u32, z: u32);
    pub fn dispatch_mesh_indirect_count(&mut self, args: Buffer, args_offset: u64, count: Buffer, count_offset: u64, max: u32);
    pub fn trace_rays(&mut self, sbt: &ShaderBindingTable, w: u32, h: u32, d: u32);
    pub fn build_accel_structs(&mut self, builds: &[AccelStructBuild]);
    pub fn copy_buffer(&mut self, src: Buffer, src_off: u64, dst: Buffer, dst_off: u64, size: u64);
    pub fn copy_buffer_to_texture(&mut self, src: Buffer, layout: &BufferTextureLayout, dst: Texture, region: &TextureRegion);
    pub fn write_timestamp(&mut self, ts: GpuTimestamp);
    pub fn breadcrumb(&mut self, pass_id: u32, phase: BreadcrumbPhase);
    pub fn begin_marker(&mut self, name: &str);
    pub fn end_marker(&mut self);
    pub fn finish(self) -> CommandList;
}

#[derive(Clone, Debug)]
pub enum Barrier {
    Global { before: AccessScope, after: AccessScope },
    Buffer { buffer: Buffer, before: AccessScope, after: AccessScope, queue_transfer: Option<QueueTransfer> },
    Texture { texture: Texture, range: SubresourceRange, before: TextureState, after: TextureState,
              queue_transfer: Option<QueueTransfer>, split: SplitPhase },
    Aliasing { before: Option<Texture>, after: Texture },
}

// ---------- Queues and fences ----------
#[derive(Clone)]
pub struct Queue { /* backend queue */ }

impl Queue {
    pub fn kind(&self) -> QueueKind;
    pub fn submit(&self, lists: &[CommandList], waits: &[(Fence, u64)], signals: &[(Fence, u64)]) -> Result<(), RhiError>;
    pub fn present(&self, swapchain: &Swapchain, image: SwapchainImage, waits: &[(Fence, u64)]) -> Result<PresentResult, RhiError>;
}

#[derive(Clone)]
pub struct Fence { /* timeline semaphore / ID3D12Fence / MTLSharedEvent */ }

impl Fence {
    pub fn completed_value(&self) -> u64;
    /// Forbidden on the main thread in shipping builds.
    pub fn wait(&self, value: u64, timeout: std::time::Duration) -> Result<(), RhiError>;
}

// ---------- Timestamps ----------
#[derive(Clone, Copy, Debug)]
pub struct GpuTimestamp { pool: RawHandle, index: u32 }

pub struct TimestampResolver { /* calibrates GPU ticks to CPU time */ }
impl TimestampResolver {
    pub fn resolve(&self, frame: u64) -> Option<Vec<(GpuTimestamp, f64 /* CPU-aligned seconds */)>>;
}

// ---------- Swapchain and latency ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum PresentMode { Fifo, Mailbox, Immediate, Vrr, LowLatency }

pub struct Swapchain { /* images, format, HDR metadata */ }

impl Swapchain {
    pub fn acquire(&mut self, timeout: std::time::Duration) -> Result<SwapchainImage, RhiError>;
    pub fn resize(&mut self, extent: [u32; 2]) -> Result<(), RhiError>;
    pub fn set_present_mode(&mut self, mode: PresentMode) -> Result<(), RhiError>;
    pub fn set_hdr(&mut self, hdr: Option<HdrMetadata>) -> Result<(), RhiError>;
    pub fn max_frame_latency(&self) -> u8;
    pub fn set_max_frame_latency(&mut self, frames: u8) -> Result<(), RhiError>;
    pub fn present_stats(&self) -> PresentStats;     // last present time, est. scanout, missed vblanks
}

/// Implemented per vendor; selected at device creation.
pub trait LatencyProvider: Send + Sync {
    fn backend(&self) -> LatencyBackend;
    /// Called by the kernel frame loop before input sampling. Blocks the calling thread only.
    fn sleep(&self, frame: u64);
    fn marker(&self, frame: u64, marker: LatencyMarkerKind);
    fn report(&self) -> LatencyReport;              // input-to-present estimates, per frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum LatencyMarkerKind { SimStart, SimEnd, RenderSubmitStart, RenderSubmitEnd, PresentStart, PresentEnd, InputSample }

// ---------- Upload staging (RHI-06) ----------
pub struct StagingDesc { pub cap_bytes: u64, pub backing: StagingBacking }
pub enum StagingBacking { Auto, Mapped, WriteThrough }
pub struct StagingRing { /* device-owned, &self, thread-safe */ }
impl StagingRing {
    pub fn alloc(&self, bytes: u64, align: u64, fill: impl FnOnce(&mut [u8])) -> Result<StagingSlice, RhiError>;
    pub fn write(&self, data: &[u8], align: u64) -> Result<StagingSlice, RhiError>;
    pub fn write_texture(&self, format: Format, extent: [u32; 3], data: &[u8], bytes_per_row: Option<u32>) -> Result<StagingTextureSlice, RhiError>;
    pub fn backing(&self) -> StagingBacking;
    pub fn frame(&self) -> u64;
    pub fn stats(&self) -> StagingStats;
    pub fn take_events(&self) -> Vec<StagingEvent>;
    pub fn trim(&self) -> u32;
}
impl Device {
    pub fn staging(&self) -> &StagingRing;
    pub fn write_buffer_with(&self, buffer: Buffer, offset: u64, size: u64, fill: impl FnOnce(&mut [u8])) -> Result<(), RhiError>;
    pub fn flush_uploads(&self) -> u64;
}
impl CommandEncoder {
    pub fn copy_from_staging(&mut self, src: &StagingSlice, dst: Buffer, dst_offset: u64);
    pub fn copy_staging_to_texture(&mut self, src: &StagingTextureSlice, dst: Texture, region: &TextureRegion);
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum RhiError {
    #[error("device lost: {0}")]
    DeviceLost(DeviceLostInfo),
    #[error("out of GPU memory in heap {heap:?} (requested {bytes} bytes)")]
    OutOfMemory { heap: HeapClass, bytes: u64 },
    #[error("feature {0} not supported on this adapter")]
    Unsupported(&'static str),
    #[error("invalid handle {0:?}")]
    InvalidHandle(RawHandle),
    #[error("validation: {0}")]
    Validation(RhiValidationError),
    #[error("surface lost or outdated")]
    SurfaceOutdated,
    #[error("would block the page's thread; use {0}")]
    WouldBlock(&'static str),
}
```

A creation's errors, natively and on WebGL2, are the call's `Err`: the RHI pops its error scopes
before it returns. On a WebGPU page (RHI-34) a scope settles only on a later task, so a buffer,
texture, sampler, bind group or ring chunk is created without one: the call returns `Ok` with
wgpu's invalid object, whose use is a further logged error and never a panic, and the creation's
own error reaches the error log (`take_validation_errors`, the overlay) through the device's
uncaptured-error handler, an out-of-memory error as `ValidationKind::OutOfMemory`. Pipelines are
the exception: the cache keeps a new pipeline `Pending` and reads its scopes on a later
`Device::poll` or `end_frame`, then marks it `Ready`, or `Failed` with the backend's message, so
its fallback draws and per-pipeline message work as natively.

## Data formats and schemas

- **Pipeline cache (`.mpso`)**: header `{magic "MPSO", version u16, backend u8, adapter_vendor u32,
  adapter_device u32, driver_version_hash u64, entry_count u32}`, then a sorted table of
  `{PipelineKey u64, desc_hash u64, blob_offset u64, blob_len u32}`, then the driver blob(s). A
  driver-version mismatch discards blobs but keeps the key index so prewarm can rebuild them.
  Stored under the user cache directory via [platform](../core/platform.md) `PlatformFs`. On
  `wgpu` (format version 1, RHI-05) the file is a 32-byte header `{magic "MPSO", version u16,
  backend u8, reserved u8, adapter_vendor u32, adapter_device u32, driver_hash u64, key_count u32,
  blob_len u32}`, the sorted `PipelineKey`s, the one `wgpu` driver blob (Vulkan only) exactly as
  `PipelineCache::get_data` returned it, and an FNV-1a 64 checksum of everything before it.
  `driver_hash` covers the driver, driver info and `wgpu`'s pipeline cache key. Invariant: driver
  blobs are never shipped in packages or loaded from another machine; only the file this machine
  wrote at its own `rhi.pso_cache_path` is read, and the one `unsafe` load relies on that.
  Beside it, an empty crash marker `<file>.loading` (RHI-19) is written just before the blob is
  handed to the driver and removed once a frame has presented or the cache closes cleanly; a
  marker found at boot means the last launch died holding the blob, so the blob is skipped once
  (`PsoCacheDrop::CrashMarker`, keys kept) and the file is rewritten with a fresh one.
- **Pipeline key manifest (`pso_manifest.ron`)**: list of `PipelineDesc`s seen during playtests and
  bot runs ([verification](../ai-tooling/verification.md)), merged in CI, shipped with the game for
  install-time prewarm. Human-readable so diffs are reviewable.
- **Capability report (JSON)**: `AdapterInfo` + `DeviceCaps` serialised via `euc_reflect`; attached
  to crash reports, telemetry and agent sessions.
- **GPU crash attachment**: `{frame, queue, last_started_pass, last_finished_pass, pass_names[],
  pipeline_keys[], validation_tail[], vendor_dump_ref?}` as JSON inside the `CrashReport`.
- **Validation error records**: `RhiValidationError { code: u32, kind, object, pass?, message,
  backtrace? }`, JSON-serialisable, stable `code` values documented in `euc_rhi/AGENT.md`.
- **Texture/buffer descriptions** are `Reflect` structs; cooked texture formats (BCn/ASTC layouts,
  mip tails) are defined by [asset-pipeline](../assets/asset-pipeline.md) and only consumed here.

**CVars owned**

| CVar | Default | Meaning |
|---|---|---|
| `rhi.api` | `auto` | `auto`, `vulkan`, `d3d12`, `metal`, `gl` |
| `rhi.backend` | `auto` | `auto`, `wgpu`, `vulkan`, `d3d12`, `metal`, `null` |
| `rhi.validate` | `true` in debug, `false` in release | Enable our validation layer |
| `rhi.validate_bindless_gpu` | `false` | GPU-side bindless index checks (slow) |
| `rhi.api_validation` | `false` | Enable driver validation layers (Vulkan/D3D12 debug layer) |
| `rhi.max_frames_in_flight` | `2` (competitive profile: `1`) | CPU/GPU pipelining depth. Equals the kernel's `kernel.frames_in_flight` |
| `rhi.present_mode` | `vrr` | `fifo`, `mailbox`, `immediate`, `vrr`, `low_latency` |
| `rhi.low_latency` | `auto` | `off`, `on`, `boost`, `auto` (on in competitive) |
| `rhi.async_compute` | `true` | Allow the async compute queue |
| `rhi.pso_cache_path` | platform cache dir | Pipeline cache location |
| `rhi.breadcrumbs` | `true` | Pass breadcrumbs for crash diagnostics (cost ≤ 0.02 ms) |
| `rhi.staging_ring_mb` | `256` | Cap on pooled upload staging (uploads past it still succeed and are reported) |

## Integration points

| Module | RHI consumes | RHI provides |
|---|---|---|
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `TaskPriority` (Background for PSO compile, Critical for submit), `FrameLoop` frame indices | `LatencyProvider` (registered as a frame-pacing hook), present timing feedback |
| [memory](../core/memory.md) | `MemTag`, `MemoryBudget`, `FrameAllocator`, `MemoryPressure` events (publishes GPU pressure) | `RhiMemoryReport` per heap class |
| [math](../core/math.md) | Basic vector types for desc structs | — |
| [platform](../core/platform.md) | `SurfaceHandle`, `Window` events (resize, HDR change), `PlatformFs`, `CrashHook` | — |
| [reflection](../core/reflection.md) | `Reflect`, `CVar<T>`, `SchemaExport` | Reflected desc/caps types |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor`, `ProfileScope`, `CrashReport` | GPU timestamps aligned to CPU time; GPU crash attachment |
| [io-streaming](../assets/io-streaming.md) | `StreamHandle<T>` byte payloads | Copy-queue upload and GPU decompression entry point |
| [renderer](renderer.md) | — | Everything: `Device`, `Queue`, `CommandEncoder`, `Buffer`, `Texture`, `BindlessHeap`, `Fence`, `Swapchain`, placed resources for aliasing |
| [materials-shaders](materials-shaders.md) | `BytecodeSource` implementation | `PipelineDesc`, `PipelineCache`, `BytecodeTarget` list per backend |
| [geometry](geometry.md) | — | Indirect-count draws, mesh dispatch, 64-bit atomics cap, `AccelStruct` builds |
| [lighting-gi](lighting-gi.md) | — | `AccelStruct`, ray query / RT pipelines, async compute |
| [post-upscaling](post-upscaling.md) | — | Native resource interop (raw API handles behind `unsafe` accessors) for DLSS/FSR/XeSS SDKs; HDR swapchain |
| editor-shell (studio) | — | Multiple swapchains (one per window), capture trigger |
| [packaging-deployment](../build-ops/packaging-deployment.md) | — | `.mpso` format, prewarm API for install-time PSO compile |
| [verification](../ai-tooling/verification.md) | — | Null/software backends, deterministic readback for goldens, `euc_rhi_cts` |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `rhi.*` commands |

**Interface requests**

- **Kernel (`FrameLoop`)**: needs a frame-pacing hook trait it calls before input sampling and at
  the latency marker points, so the L2 RHI can register `LatencyProvider` without the kernel
  depending on it. Proposed name `FramePacingHook` with `sleep(frame)` and `marker(frame, kind)`;
  kernel owns the trait, RHI implements it. The kernel spec has `LatencyMarker` timestamps but no
  hook trait.
- **Memory**: needs GPU heap tags in `MemTag` (`GpuDeviceLocal`, `GpuUpload`, `GpuReadback`,
  `GpuRenderTarget`, `GpuAccelStruct`) so GPU usage appears in `BudgetReport` next to CPU usage,
  even though the heaps themselves are owned here.

## Performance budgets

Measured on the console-baseline reference machine (README §2.1) with the native backend unless
stated; v1 `wgpu` numbers are tracked separately with relaxed hard limits (×2). Benchmarks live in
`euc_rhi/benches` and `euc_rhi_cts/perf`.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| CPU cost per recorded draw/dispatch (bindless, push constants) | ≤ 60 ns | 120 ns | `bench_record_100k_draws` |
| CPU cost per barrier (batched) | ≤ 30 ns | 60 ns | `bench_barriers` |
| `queue.submit` of 64 command lists | ≤ 50 µs | 120 µs | `bench_submit` |
| Total RHI CPU time per frame (flagship scene, all threads) | ≤ 0.8 ms | 1.5 ms | Tracy `euc.rhi.*` spans in soak run |
| Resource create (buffer/texture, sub-allocated) | ≤ 5 µs | 20 µs | `bench_create_resources` |
| Bindless descriptor write | ≤ 40 ns | 100 ns | `bench_bindless_write` |
| PSO creation stalls on render thread | 0 | 0 | `rhi.pso_blocking_creates` counter must be 0 |
| Frames drawn with any fallback pipeline after 30 s of play (with prewarmed cache) | 0 | ≤ 1 per 10 min | `rhi.pso_fallback_draws` |
| PSO cache load at boot (50k entries) | ≤ 300 ms | 800 ms | `bench_pso_cache_load` |
| Breadcrumb overhead per frame | ≤ 0.02 ms GPU | 0.05 ms | GPU timestamps on/off A/B |
| GPU memory fragmentation (TLSF, flagship soak) | ≤ 8% | 15% | `rhi.mem.fragmentation` gauge |
| Present-to-scanout (competitive, low-latency on, 240 Hz) | ≤ 4.2 ms | 8.3 ms | `rhi.present_to_scanout_ms` p99 |
| Render queue depth at present (competitive) | ≤ 1 frame | 1 frame | `LatencyReport` |
| RHI contribution to input-to-photon (sleep accuracy error) | ≤ 0.3 ms | 1 ms | Reflex/LDAT-class end-to-end rig + `LatencyReport` |
| BLAS build, 1M triangles | ≤ 2 ms GPU | 4 ms | `bench_blas_build` |
| TLAS rebuild, 200k instances | ≤ 0.6 ms GPU | 1.2 ms | `bench_tlas_build` |
| Device-lost recovery (editor/headless) | ≤ 3 s | 10 s | `test_device_lost_recovery` |

Engine context: README §2.3 allots ≤ 4 ms (60 fps) / ≤ 2.5 ms (120 fps) to render submission CPU.
RHI overhead must stay ≤ 30% of that so the renderer and features keep the rest.

## Open-source starting points

Verify current versions at implementation time.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `wgpu` (MIT/Apache-2.0) | latest stable major | 1 | Entire v1 backend (P1–P3): portable device, pipelines, swapchain on Vulkan/D3D12/Metal | Implicit state tracking costs CPU and hides barrier bugs; single queue; bindless and mesh/RT features partial or native-only; no low-latency SDK hooks; no console backends | Wrap behind `euc_rhi` from day one. Contribute fixes upstream where cheap. Keep `euc_rhi_wgpu` as the fallback and web/tools backend after v2. Why replace for shipping: explicit barriers, async compute, full bindless, RT pipelines and Reflex are required for the 8.3 ms competitive budget |
| `naga` (MIT/Apache-2.0) | ships with `wgpu` | 0 | WGSL/SPIR-V translation inside the v1 backend | Owned by [materials-shaders](materials-shaders.md) for authoring; here only as `wgpu` internals | No RHI-level changes |
| `ash` (MIT/Apache-2.0) | latest stable | 0 | Raw Vulkan bindings for `euc_rhi_vulkan` | Bindings only; all safety is ours | Keep; generate thin safe wrappers in-crate |
| `windows` / `windows-sys` (MIT/Apache-2.0) | latest stable | 0 | D3D12, DXGI bindings for `euc_rhi_d3d12` | Bindings only | Keep; ship with the D3D12 Agility SDK redistributable |
| `objc2-metal` (MIT) | latest stable | 0 | Metal bindings for `euc_rhi_metal` | Bindings only | Keep |
| `gpu-allocator` (MIT/Apache-2.0) | latest stable | 1 | GPU sub-allocation for Vulkan/D3D12 in early v2 | General-purpose; no aliasing heaps or our budget tags; fragmentation reporting limited | Start with it, replace with in-house TLSF heaps once aliasing and budget telemetry are needed (P4). Why: transient aliasing saves 30–50% of render-target memory at 4K |
| `gpu-descriptor` / `gpu-alloc` | latest stable | Reference | Ideas for descriptor and memory management | Not needed with one bindless heap | Study only |
| `raw-window-handle` (MIT/Apache-2.0/zlib) | latest stable | 0 | Surface interop with [platform](../core/platform.md) | None | Keep |
| RenderDoc in-app API (MIT) | latest | 0 | Capture triggers from editor and agents | Capture only | Keep |
| PIX event runtime (proprietary, free redistributable) | latest | 0 | D3D12 markers and captures | Windows only; licence review needed | Optional feature, human licence approval |
| NVIDIA Reflex SDK, AMD Anti-Lag 2 SDK, Intel XeLL (vendor licences) | latest | 0 | `LatencyProvider` vendor backends | Proprietary SDKs; vendor-specific | Optional features, wrapped behind one trait; vendor-neutral fallback always available. Licence approval required |
| NVIDIA Nsight Aftermath, D3D12 DRED | latest | 0 | GPU crash dumps | Aftermath proprietary; DRED D3D12 only | Optional feature; our breadcrumbs work everywhere |
| Vulkan Memory Allocator / D3D12MA (MIT, C++) | latest | Reference | Design reference for heaps, defragmentation, budgets | C++; FFI not wanted | Borrow algorithms for in-house allocator |
| Mesa lavapipe, WARP | system | 0 | CPU adapters for deterministic CI goldens | Slow; feature gaps (RT) | Keep for CI; GPU runners for RT goldens |

Nothing open-source provides a console backend; those are in-house under platform NDAs from P6.

## Everything needed to be fully operational

- **Backends**: `euc_rhi_wgpu` (P1), then Vulkan + D3D12 (P4), Metal (P4 for Mac/handheld dev), consoles (P6).
- **Platform SDKs**: Vulkan SDK (validation layers), Windows SDK + D3D12 Agility SDK, Xcode/Metal tools, console SDKs (NDA), vendor latency and crash SDKs (optional).
- **Validation layer** and its error-code catalogue in `euc_rhi/AGENT.md`.
- **Conformance suite `euc_rhi_cts`**: ~300 tests (resource lifecycle, barriers, queue sync, bindless, pipelines, RT, present), runnable on every backend including null.
- **CI runners**: CPU adapters (lavapipe/WARP) on every PR; GPU runner pool (NVIDIA, AMD, Intel, Apple) nightly and on any `euc_rhi*` change; console devkits on a farm from P6.
- **Latency test rig**: a photodiode/LDAT-class rig and a software estimator, used to calibrate `LatencyReport` against real photon timing.
- **Editor UI** (editor-shell (studio) panels): GPU memory browser (heaps, top allocations, aliasing timeline), pipeline cache panel (counts, pending, failures, fallback draws), validation log with click-through to pass and resource, adapter/caps viewer, "capture next frame" button.
- **Tooling**: `xtask pso-manifest merge`, `xtask rhi-cts --backend <b>`, capture triggers from the agent surface.
- **Docs**: rustdoc with an example for every public type; backend porting guide; `AGENT.md` with invariants and error codes.

### Definition of done (v1, P1)

- [ ] All "What to build" items 1–4, 6–8, 10, 11, 13, 14, 17–19, 21–23 exist behind the API in this doc on the `wgpu` backend; item 15 exists with the vendor-neutral fallback provider only.
- [ ] The P1 game and the `egui` editor bootstrap render through `euc_rhi` only; no `wgpu` types outside `euc_rhi_wgpu`.
- [ ] `euc_rhi_cts` passes on wgpu (Vulkan, D3D12, Metal) and null backends.
- [ ] Zero blocking PSO creations in the P1 game; fallback draws metric exported.
- [ ] Validation layer catches the seeded-bug suite (see Testing) with ≥ 95% detection.
- [ ] Agent surface registered and covered by contract tests.

v2 (P4) adds: native Vulkan and D3D12 backends with explicit barriers, async compute, full bindless,
mesh shaders, RT, in-house TLSF heaps with aliasing, vendor low-latency providers, crash breadcrumbs.
v3 (P7) adds: console backends, work graphs, all "target" budgets met in flagship soak.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Handle pools (alloc/free/generation), deferred destruction timing, TLSF allocator, bindless free lists, PSO key hashing | 100% of listed behaviours; line coverage ≥ 90% in `euc_rhi` common code |
| Property (`proptest`) | Random create/use/destroy sequences against a model of fence values: no resource freed before its last-use fence completes | 10k cases per PR, 1M nightly; zero violations |
| Property | TLSF allocator vs naive reference allocator: no overlap, bounded fragmentation | Zero overlaps; fragmentation ≤ 15% on randomised workloads |
| Conformance | `euc_rhi_cts` on every backend | 100% pass on supported features; unsupported features report `Unsupported`, never crash |
| Validation seeded bugs | Suite of 120 deliberately broken command streams (missing barrier, wrong layout, stale bindless index, use-after-destroy, cross-queue race, aliasing overlap) | ≥ 95% detected with correct error code; zero false positives on the clean CTS |
| Golden image | 40 reference passes (clear, triangle, MSAA resolve, compute blur, bindless material grid, mesh shader, RT shadows) on CPU adapters and GPU runners | CPU adapter: bit-exact vs golden. GPU: FLIP error ≤ 0.01 mean, ≤ 0.05 at p99 pixel |
| Concurrency | `loom` models of command-pool slot reuse and deferred-destroy queues | All interleavings pass |
| UB | Miri on handle pools and allocator (CPU-side code) | Clean |
| Fuzz | `cargo fuzz` on `.mpso` loader and `pso_manifest.ron` parser | 1 CPU-hour nightly, zero crashes |
| Perf | Bench suite in Performance budgets | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Latency | End-to-end rig: mouse click → photodiode on a 240 Hz panel, competitive profile, standard scene | p50 ≤ 15 ms, p99 ≤ 25 ms (README §2.3) with Reflex-class provider |
| Device loss | Inject device-lost (TDR trigger shader / debug API) during PIE | Editor recovers ≤ 10 s, crash attachment names the faulty pass |
| Soak | 1-hour flagship soak with streaming churn | No GPU memory growth > 1% after warm-up; fragmentation within budget; zero validation errors |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: `euc_rhi` with every public type in this doc as stubs, plus `RhiBackend` trait. Compile-only. Context: this API sketch, workspace conventions.
2. **Null backend + validation layer core**: handle pools, deferred destruction, state tracking. Gate: unit + property + loom tests.
3. **`wgpu` backend**: device, buffers, textures, samplers, render/compute pipelines, swapchain. Gate: CTS subset + 10 golden passes on lavapipe.
4. **Bindless on `wgpu`** (binding arrays / mega bind group fallback). Gate: bindless material grid golden.
5. **Pipeline cache** with async compile and fallback status. Gate: zero blocking creates in a stress test of 5k pipelines.
6. **Timestamps, markers, capture triggers, agent surface.** Gate: agent contract tests; GPU spans visible in Tracy.
7. **CTS expansion** to ~300 tests (separate agent; must not see backend internals, only the API).
8. **Vulkan backend** (P3–P4), split per area: device/queues, memory/TLSF, barriers, bindless, pipelines/cache, swapchain/latency, RT. One agent per area, a lead agent integrates. Gate: full CTS + validation seeded bugs + perf budgets.
9. **D3D12 backend**, same slicing; Enhanced Barriers mapping table reviewed by a human first.
10. **Metal backend**, same slicing; argument-buffer bindless.
11. **Low-latency providers** (vendor SDKs + fallback). Gate: latency rig thresholds.
12. **Crash breadcrumbs and device-lost recovery.** Gate: device-loss test.
13. **Console backends** (P6, private repos, NDA-cleared agents and humans only).

### Context to give agents

- This doc, `euc_rhi/AGENT.md` (invariants, error codes), the CTS test list, and for native work
  the relevant API spec sections (Vulkan synchronisation chapter, D3D12 Enhanced Barriers spec,
  Metal resource model), quoted rather than paraphrased.
- The barrier mapping table for the backend being written.

### Invariants to put in every prompt

1. No graphics-API type or call appears outside `euc_rhi*` crates.
2. A resource is never freed or reused before every queue has passed its last-use fence value.
3. The RHI never inserts barriers on native backends; it only validates them.
4. No RHI call blocks the main thread on the GPU in shipping builds.
5. Pipeline creation never happens synchronously on the render or main thread.
6. Recording allocates nothing on the heap; transient data comes from frame allocators.
7. All `unsafe` has a `// SAFETY:` comment naming the API rule it relies on, plus a test.
8. Every backend passes the same CTS; backend-specific behaviour is a bug unless listed in `DeviceCaps`.

### Known traps for agents

- "Fixing" a flickering golden by adding a full pipeline barrier (`Global` all→all) instead of the correct narrow barrier. Gate: barrier count per frame is a tracked metric; reviewers check new `Global` barriers.
- Hiding validation errors by disabling `rhi.validate` in a test.
- Assuming `wgpu` behaviour (implicit transitions) in common code, which breaks native backends.
- Using `Fence::wait` in a convenience path that ends up on the main thread.
- Leaking bindless indices by never calling `remove` (gate: `bindless.live` gauge in soak).
- Vendor-ID checks (`if vendor == Nvidia`) instead of capability checks.
- Copying sample code from vendor SDKs whose licence forbids it.

### Human review required

- All `unsafe` in native backends, the driver pipeline cache load in `euc_rhi`
  (`pso_disk::driver_cache`, RHI-05), barrier mapping tables, memory allocator, swapchain/present
  logic, device-lost handling, any vendor SDK integration (licence), and relaxing any budget.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the `rhi.` namespace.
Scopes are engine-mcp's. Reads need `world.read` (`rhi.latency_report` and `rhi.timestamps` need
`perf.measure`), `rhi.capture_frame` needs `capture`, `rhi.set_validation` and `rhi.set_present`
need `world.write`, and `rhi.simulate_device_lost` needs `admin`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `rhi.adapters` | — | `[AdapterInfo]` | None |
| `rhi.caps` | — | `DeviceCaps` JSON | None |
| `rhi.memory_report` | `{top_n?}` | `{heaps: [{class, budget, used, fragmentation}], top_allocations: [{name, bytes, tag}]}` | None |
| `rhi.pipeline_stats` | — | `{ready, pending, failed, fallback_draws_last_60s, cache_hits, cache_misses}` | None |
| `rhi.pipeline_failures` | `{limit}` | `[{key, desc, error}]` | None |
| `rhi.validation_errors` | `{since_frame?, limit}` | `[RhiValidationError]` | None |
| `rhi.set_validation` | `{enabled, gpu_bindless?}` | `{ok}` | Toggles validation (headless/editor only) |
| `rhi.capture_frame` | `{tool: "renderdoc"\|"pix"\|"internal", frames: 1}` | `{capture_path}` | Writes capture file |
| `rhi.latency_report` | `{frames}` | `{p50_ms, p99_ms, per_marker: {...}, backend}` | None |
| `rhi.set_present` | `{mode, max_frames_in_flight}` | `{ok}` | Changes swapchain settings |
| `rhi.timestamps` | `{frames}` | `[{pass, queue, gpu_ms}]` | None |
| `rhi.simulate_device_lost` | — | `{recovered, report}` | Forces device loss (headless/editor only, `admin` scope) |

Invariants exposed (`rhi.invariants`): the eight invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P3 | `euc_rhi` API over `wgpu`; null backend; validation layer; bindless emulation; async PSO cache; fallback latency provider; CTS | Any of: render submit CPU > 2.5 ms in the P3 mission at 120 fps; need for async compute, RT or mesh shaders (P4 open world); competitive latency p99 > 25 ms |
| v2 | P4–P5 | Native Vulkan, D3D12, Metal; explicit barriers; async compute; full bindless; mesh shaders; RT pipelines and ray query; TLSF heaps with aliasing; vendor latency providers; breadcrumbs and device-lost recovery | Console ship (P6); work graphs available on target hardware; flagship GPU-driven pipeline needs GPU-side work generation |
| v3 | P6–P7 | Console backends; work graphs / GPU-generated command streams; sampler feedback for virtual texturing; multi-GPU-free but cloud-streaming aware present path; neural-shader (cooperative vector / matrix) ops exposed as capability-gated commands | — (10-year target) |

10-year notes: the trend is toward GPU-driven work generation (work graphs), neural rendering
primitives and fewer, larger submissions. The API should keep shrinking the CPU's role to
"upload deltas, kick a graph". The `wgpu` backend stays as the portable fallback for tools, web
previews and new platforms.

## Risks and open questions

- **`wgpu` feature gaps block P3–P4 work.** Mitigation: v2 Vulkan backend starts in P3 in parallel;
  the render graph is designed against the native model from day one.
- **Three native backends triple the surface for subtle sync bugs.** Mitigation: one shared
  validation layer, one CTS, seeded-bug suite; barrier mapping tables are data, reviewed by humans.
- **Bindless index misuse causes GPU hangs that are hard to attribute.** Mitigation: generation
  shadow table, GPU-side check mode, breadcrumbs.
- **Vendor latency SDK licences** may restrict redistribution or open-source builds. Mitigation:
  optional features; vendor-neutral fallback meets the 25 ms p99 target on its own at 240 Hz.
- **PSO explosion** (hundreds of thousands of pipelines) makes install-time compile slow.
  Mitigation: one global pipeline layout, permutation control in [materials-shaders](materials-shaders.md),
  manifest-driven prewarm, measured per release.
- **Driver cache invalidation on driver updates** causes first-run fallback visuals. Mitigation:
  background recompile at boot with progress shown in menus; fallback pipelines per domain.
- **Console APIs differ** (e.g. explicit memory, custom present). Mitigation: `RhiBackend` contract
  reviewed against console docs by an NDA-cleared human before v2 freeze.
- **Open question**: do we need a portable shader IR at the RHI boundary (Slang IR) or just
  bytecode per target? Current lean: bytecode per target, owned by [materials-shaders](materials-shaders.md).
- **Open question**: support for multiple GPUs (e.g. dedicated cloud encode GPU) is out of scope
  until a platform needs it.
- **Proposed**: a separate `euc_gpu_capture` tool crate for automated frame-capture analysis by
  agents (diffing captures, finding redundant barriers). For now, folded into the RHI agent surface.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| RHI-D1 | Explicit API modelled on Vulkan 1.3 / D3D12 Enhanced Barriers / Metal 3 | Native backends are translations; render graph controls all scheduling | High-level implicit API (CPU cost, hidden stalls) |
| RHI-D2 | `wgpu` as v1 backend behind our API | Ship P1–P3 quickly on all desktop platforms | Native-first (slow start); `wgpu` as permanent public API (feature limits) |
| RHI-D3 | Generational `Copy` handles with deferred destruction, no refcounting | Zero refcount traffic in GPU-driven code; lifetime bugs detectable | `Arc`-based resources (atomic traffic, hidden lifetimes) |
| RHI-D4 | One global bindless heap and one pipeline layout | GPU-driven rendering, tiny PSO keys, no descriptor-set churn | Per-material descriptor sets |
| RHI-D5 | Barriers supplied by render graph; RHI validates only | Single source of truth for scheduling; no double tracking | RHI-side automatic tracking (cost, opaque) |
| RHI-D6 | Non-blocking PSO cache with per-domain fallbacks | Hitch-free by construction | Blocking compile with prewarm only (hitches on misses) |
| RHI-D7 | Timeline fences everywhere | One sync primitive for CPU↔GPU and queue↔queue | Binary semaphores + fences mix |
| RHI-D8 | `LatencyProvider` trait with vendor and neutral backends, driven by the kernel frame loop | Competitive latency without vendor lock-in | Vendor SDK only; no latency control |
| RHI-D9 | Own validation layer in addition to driver layers | Engine-specific rules (bindless generations, aliasing) and agent-readable error codes | Driver layers only |
| RHI-D10 | TLSF sub-allocator in-house by v2 | O(1), bounded fragmentation, aliasing and budget tags | General-purpose allocator crates forever |
