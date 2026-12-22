# Memory (`euc_memory`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | core |
| Layer | L0 Foundation |
| Crate(s) | `euc_memory` |
| Depends on | Nothing in-engine (bottom of the dependency graph) |
| Used by | Every crate (global allocator, tags, budgets); [runtime-kernel](runtime-kernel.md) and [ecs](ecs.md) heavily; [io-streaming](../assets/io-streaming.md) residency; [rhi](../rendering/rhi.md) staging accounting |
| Phase first needed | P1 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `Arena` with a fixed capacity: `alloc` takes `&self` and aligns the address, not the offset, so many allocations can be live at once and over-aligned types are safe. `Pool`, tagged budgets that also work before `MemorySystem::init`, `FrameArena`, and `CountingAllocator` (opt-in `GlobalAlloc`; this crate does not install it), which also keeps the largest single allocation since `reset_largest` (`largest_allocation`) so a test can bound what one input asks for (added for APIPE-03), and `measure(f)` counts only the allocations the calling thread makes while `f` runs, through a const thread-local flag and count that never allocate, so a counting test needs no guard against other threads on any OS (TRAN-30, done). `EucAllocator` is the tagged global allocator over mimalloc that a binary installs as `#[global_allocator]`: `with_tag` sets the thread's current tag (nested, restored on panic) and `current_tag` reads it. Allocations of 64 KiB or more carry a 16-byte header with their tag, so a free on any thread charges that tag; smaller ones are counted in per-thread counters that flush to process totals (`tag_stats`, `flush_thread_counters`). Counting never allocates and does nothing on re-entry. The crate is split into `global`, `arena`, `pool` and `budget` modules. `VirtualRange` reserves address space once (mmap on Unix, `VirtualAlloc` on Windows) and commits pages from its start as it grows, at least 64 KiB at a time; a tagged range charges committed bytes to its tag and refuses a commit past the reservation or the hard budget. When the 64 KiB step is refused by the budget or the OS, it retries at what the allocation needs rounded to a page, and the error names that size, so an allocation that fits the budget is not refused (MEM-11). On Linux a commit is advisory under heuristic overcommit: pages are found when first touched, so the tag's budget is the check that holds. `FrameArena::virtual_backed(reserve, tag)` bumps through one, so a frame never copies or reallocates and a reset keeps its pages. Pressure (MEM-04, done; MEM-09, done): `PressureLevel` is `Ok`, `Soft`, `Hard` or `Critical`, taken from tags over their soft or hard budget and from the reserved total against the platform limit and thresholds set with `MemorySystem::configure_pressure` (`PressureConfig`, defaulting to 85, 92 and 97 percent). A level rises as soon as a threshold is passed and falls only once usage is 5% below it. A tag is at Hard once its reservations reach its hard budget, or once a reservation is refused (the refusal settles the level), until it next reserves or releases; `over_hard` in the report uses the same rule (MEM-09). `MemorySystem::on_pressure` subscribers hear changes with no memory lock held, coalesced: an ordered subsequence of the levels that always ends on the newest and never repeats a level twice in a row (the first thread in delivers, and a change made meanwhile is delivered next by that thread). A callback runs on whichever thread is delivering, which can be inside a `Drop` that released memory, and can run once more after `unsubscribe` returns. A subscriber that panics is caught and skipped, since `release` runs from drops. A refusal of a request larger than the tag's whole hard budget is a caller error and does not latch Hard, and a `VirtualRange`'s speculative 64 KiB step reserves without latching. `unsubscribe` removes one. `MemorySystem::init` replaces the budgets and keeps live reservations, so a new hard budget counts what is already reserved. `MemorySystem::report` lists every tag with a budget, a reservation or counted allocations, by id, with soft and hard bytes, the allocator's live bytes, the reserved total and the level. A debug build aborts, without panicking or allocating, on a free of a large block whose header `EucAllocator` did not write. The kernel's job workers call `flush_thread_counters` as they exit; another thread that exits without it leaves up to 64 KiB, or 127 operations, per tag out of the totals (MEM-10). In debug builds a `Pool` counts double frees and reads through stale handles (`guard_violations`). `AlignedBlock::new_zeroed(size, align, tag)` allocates a zeroed block at any power-of-two alignment, charges it to its tag (refused over the hard budget) and frees and releases it on drop; ECS chunks are its first user.

**Done (leak sampling, MEM-05).** The sampler is built only with `euc_memory`'s `leak-sampling` feature, which tools builds turn on (`euc_engine_mcp` does) and a shipping build profile refuses; without it the allocator's hooks are empty and `LeakTracker` reports rate 0 and refuses a diff (`LeakTracker::BUILT` says which). `LeakTracker::set_sample_rate(n)` makes `EucAllocator` record one in n allocations per thread, and every block of 64 KiB or more, into a fixed table of 8,192 samples keyed by address: size, tag, weight (n, or 1 for a large block), the mark epoch and up to 16 return addresses, walked without allocating (`_Unwind_Backtrace` on Unix, `RtlCaptureStackBackTrace` on Windows; none on 32-bit ARM's EHABI, which has no `_Unwind_GetIP` symbol). A free removes its sample. A realloc takes the sample out before the backend resizes the block and puts it back at the new address and size, or at the old one if the resize fails, so a block another thread is handed at the old address meanwhile keeps its own sample (MEM-12). A sample taken just before the rate goes to 0 is dropped rather than stored after the clear. `LeakTracker::mark(name)` starts an epoch; `LeakTracker::diff(from, to)` groups the samples still live from between two marks (or since one) by call site and tag, each scaled by its weight, largest first. The table stops taking samples at three quarters full (`LEAK_LIMIT`, 6,144), so probe chains stay short; a sample past that is dropped and counted (`LeakTracker::stats`). Setting the rate to 0 clears the table (`LeakTracker::clear`), so leaked samples do not keep frees looking. With the rate at 0, an allocation costs one relaxed load and a branch, and a free one more while the table is empty. While samples are live, a free reads a lock-free count of the samples at its address's home slot and takes the lock only when it is above 0, so frees of unsampled blocks do not contend. The table is a static array behind a spin lock that nothing allocates under and whose waiters yield after 64 spins, and a thread's own backtrace allocations are not sampled. A test samples every allocation on four threads while another loads and unloads libraries 200 times, as a plugin reload does (system libraries the process has not mapped, so each load is real), without deadlocking against the loader lock. Diagnostics turns reports and diffs into JSON (`memory_report_json`, `top_tags_json`, `leak_diff_json`) and `MemorySetters::process()` points the `mem.leak_sample_rate` cvar at the tracker. The `mem_*` tools (`mem_report`, `mem_top_tags`, `mem_pressure`, `mem_leak_status`, `mem_leak_sampling`, `mem_leak_mark`, `mem_leak_diff`) are diagnostics' `MemorySurface` over those adapters, behind diagnostics' `tools` feature (which also turns on `leak-sampling`), as MEMORY-D8 says; `euc_engine_mcp` only registers it. `eucalyptus-mcp` now installs `EucAllocator`, so the tools report the server process. `mem.leak_sample_rate` is session scope, so it stays without `live`.

**Done (cell arenas and scoped pressure, MEM-06, done).** `CellArena` is a bump allocator for one streamed world cell over a tagged `VirtualRange`: the cell's address space (`reserve_bytes`) is reserved once, nothing is committed until the first allocation, pages are committed as it fills (`commit_step_bytes` at a time, or only what is needed at 0) and charged to the tag, and dropping it unmaps the range and returns the charge, however many allocations it made. `alloc`, `alloc_slice_copy` and `alloc_layout` take `&self` and take no lock until the arena commits. `CellArenas` is the set one subsystem keeps under one tag, keyed by a plain `u64` (memory cannot name world partition's `CellId`): `open`, `get`, `release` (the one call at unload), `release_all`, `take` and `adopt` (so a job fills an arena on another thread and hands it back), and `report`, which appends a `CellMemory` row per cell (cell, tag, used, committed and reserved bytes) ascending by id into a vector the caller keeps. `MemTag::World` and `MemTag::Streaming` exist; world partition's two budget monitors use them. Pressure has a scope (`PressureScope::Global` for the platform limit, `Tag` for one budgeted tag), each with its own level and hysteresis, so a tag over its budget or refused a reservation does not raise any other scope; `MemorySystem::pressure` and `on_pressure` report the worst of all scopes as before, `scope_pressure` reads one as a `MemoryPressure` (level, scope and `over_by_bytes`, what to shed to be under the soft threshold and at least a held refusal's shortfall), and `TagReport::level` is the tag's. `MemorySystem::end_frame` is the frame-driven evaluation: it drops a refusal that has read as Hard for the hold (`REFUSAL_HOLD_FRAMES`, 60, or `set_refusal_hold_frames`; at least one frame) when its tag has neither reserved nor released, counts the frame, and calls each `on_frame_pressure` subscriber whose scope changed level since the frame before, on the calling thread with no memory lock held, so such a subscriber never runs inside a `Drop`. Frames are delivered one at a time, and a subscriber that ends the frame itself gets the level back. Under Miri a `VirtualRange` is a zeroed heap block, so the cell arena's tests run there; the tests of faults and large reservations still do not. The game client calls `end_frame` through the process's frame owner (MEM-13).

**Review (slice handles, WPART-22, done).** `ArenaSlice<T>` is a `Copy` handle to a slice of `T: Copy` stored in a `CellArena` (`store_slice`), kept by offset so an owner can hold it beside the arena set across calls, and read back with `CellArena::slice`; every arena has a process-unique serial, so a handle read through another arena gives `None`. `CellArenas::used_bytes` totals the bytes handed out. World partition keeps each live cell's staged layouts and level instances in its arena (WPART-22). `MemorySystem::init` now keeps the first budget of a tag listed twice.

**Review (arena views, TERR-29, done).** `CellArena::view` gives an `ArenaView<T>` of a stored slice: read-only, `Send + Sync` for `T: Sync`, cloneable, and it keeps the arena's mapping, and the tag's charge for it, until the last view drops, so a reader that cannot borrow the arena (a world resource such as terrain's `Terrain`) keeps a cell's data for the cell's life with no second copy. The arena holds its range behind a reference count its views share and stays `!Sync`; an arena with no views is freed at release as before. `CellArenas::release` and `release_all` drop the set's arena; pages a view still reads leave the set's totals and stay charged to the tag until the view goes. The view tests run under Miri.

**Done (budget profiles, MEM-13, done).** The spec's fixed tags exist with stable ids: 0 to 9 as before, then `Assets`, `Renderer`, `Renderer.Textures` and `Renderer.Geometry` (both under `Renderer`), `GpuStaging`, `Physics`, `Animation`, `Audio`, `Ai`, `Network`, `Gameplay`, `Script` and `Ui` (`MemTag::FIXED`, `id`, `name`, `parent`, `by_name`). A plugin or game registers up to 192 more (ids 64 to 255) with `MemTag::register(name, parent)` until `MemorySystem::seal`; a child is named `<parent>.<leaf>`, registering the same name and parent again returns the same tag, and reading a tag's name or parent takes no lock. A tag's budget covers its subtree: a reservation counts toward the tag and every ancestor, the first budgeted tag from the tag up that it would take past its hard budget refuses it (the error names that tag, whose scope reads Hard), and a tag's level, `over_hard` and `over_by_bytes` read its subtree; the platform total counts each byte once. `TagReport` has `parent` and `subtree_bytes`. `BudgetProfile` (name, platform limit, headroom, budgets by tag) has four built-in profiles as data, `pc_min` (12 GiB limit, 1 GiB headroom), `pc_high` and `console` (24 GiB, 2 GiB) and `server` (28 GiB, 4 GiB, no renderer, sound or UI budgets), each with every subsystem budgeted except `Editor` and `Tools`; `validate` checks soft against hard, one budget a tag, a child within its parent and the top-level hard budgets within the limit less the headroom. `MemoryConfig` holds a profile, the platform limit and the thresholds and refusal hold, and `MemorySystem::configure` applies it under one lock. `auto_profile` picks `server` on a server, `pc_high` with 24 GiB of physical memory or more (`physical_memory_bytes`), else `pc_min`. Diagnostics reads a game's profile file in the format below, with an optional `base` built-in profile it changes line by line (`parse_budget_profile`), and the `mem.budget_profile`, `mem.platform_limit_gb`, three `mem.pressure_*_pct` and `mem.pressure_refusal_hold_frames` settings (`memory_config`); a limit of 0 takes the profile's, held to three quarters of physical memory. The game client applies it once per process at open (`ClientDesc::budget_profiles` carries a game's files) and claims the process's `FrameOwner` (`MemorySystem::claim_frame`), so `end_frame` runs once per process frame however many clients run; another client takes it over when the owner closes. Diagnostics has a reserved-bytes gauge per fixed tag. A fuzz target reads profiles. Not done: a dedicated server claiming the frame owner each tick, and the kernel charging a job's allocations to `JobDesc::tag` (both the kernel's).

**Built (terrain's tag, TERR-33, done).** A fixed tag `World.Terrain` (`MemTag::WorldTerrain`, id 23) under `World`, with its `euc.mem.world_terrain.reserved_bytes` gauge: terrain's CPU data kept outside cell arenas (a payload staged with no arena), while what terrain stages in a cell's arena stays under the arena's tag and world partition reports it by payload kind. No built-in profile budgets it; `World`'s budget covers it.

**Built (navigation's tag, NAV-20, done).** A fixed tag `World.Nav` (`MemTag::WorldNav`, id 24) under `World`, with its `euc.mem.world_nav.reserved_bytes` gauge: navigation's CPU data kept outside cell arenas (tiles staged with no arena, and every tile's off-mesh links), while what navigation stages in a cell's arena stays under the arena's tag and world partition reports it by payload kind (`CellStaging::count_stored` counts what a kind moved into the arena itself). No built-in profile budgets it; `World`'s budget covers it.

**Done (browser budget profile, MEM-18, done).** A fifth built-in profile, `web`, is a browser tab: a 2 GiB limit (wasm32 addresses at most 4 GiB of linear memory, and the P4w target is a tab under 2 GiB) with 256 MiB of headroom, and every tag `pc_min` budgets budgeted lower, the top-level hard budgets filling the 1,792 MiB left. `auto_profile` picks it in a wasm32 build (`auto_profile_for(browser, server, physical)`: `server` on a server, else `web` in a browser, else by physical memory as before), and `mem.budget_profile` has a `web` option; a game's `budgets/web.ron` replaces or changes it as for any built-in profile. A browser does not report physical memory, so the profile's limit holds there. `linear_memory_bytes` is the wasm module's linear memory (`None` off wasm32), which diagnostics publishes as `euc.mem.linear_bytes` on the overlay's memory page (not measured on desktop). The budget values are proposals awaiting a person's approval.

**Built (browser ranges, MEM-19, done).** A browser has no virtual memory, so on wasm32 a `VirtualRange` takes nothing when it is reserved, and its first commit takes the whole range as one zeroed block of linear memory and charges the tag for all of it: the tag's charge is what the page holds, where before the block was taken at reserve and only commits were charged. A cell arena there reserves at most `WEB_CELL_ARENA_RESERVE` (16 MB) whatever `mem.cell_arena_reserve_mb` asks (`cell_arena_reserve`), so an open cell costs nothing and a cell with data holds 16 MB, not 64; a cell that needs more fails its allocation with `OutOfMemory`, as a native cell past its reserve does. Native builds and Miri are unchanged. `a_web_cell_takes_a_capped_block_at_its_first_allocation_and_is_charged_for_it` runs in node under `xtask wasm-test`, which now requires it.

**Built (aligned web blocks, MEM-20, done).** A web range's first allocation takes the block before it is placed, so an allocation aligned past a page is aligned to the real block, not the placeholder; a virtual frame arena on wasm32 likewise takes and is charged its whole reserve at its first allocation. `--cfg euc_web_memory` builds the web backend on any host, and `xtask miri` runs the whole-block tests under it. The 16 MB cap has a setting, `mem.web_cell_arena_reserve_mb`, which world partition reads since WPART-34: `CellArenaConfig::web_reserve_bytes` carries it, `cell_arena_reserve(&config)` applies it on a browser build (`WEB_CELL_ARENAS`), and the setting is live.

**Built (deterministic block alignment test, MEM-21, done).** In tests a whole-block range's block is aligned to 128 KiB, a page away from the placeholder, so the alignment tests fail on every run if an allocation is ever placed against the placeholder.

**Done (arena overrun canaries, MEM-14, done).** Debug builds catch a write past an arena allocation's end: each allocation has a canary, checked at every reset and on demand, and counted in `guard_violations`.

**Done (virtual memory under Miri, MEM-15, done).** The `VirtualRange` and virtual frame-arena tests run under Miri, except the two that need real address space.

**Done (leak sampler under Miri, MEM-16, done).** The leak sampler's paths, small, large and crossing reallocs on two threads with the rate turned off mid-run, run under Miri.

**Done (Miri skip-or-fail rule, MEM-17, done).** The rule that decides when a missing Miri fails the step, rather than skipping it, is a tested function.

**Done (budget state in a static, SCRIPT-23, done).** `MemorySystem`'s budget state (the per-tag reservations, subtree totals, refusals and levels) is a `Mutex` static with fixed 256-entry arrays rather than a heap block made on first use, with no change in behaviour. A plugin library links its own copy of `euc_memory`, and the heap block its copy made was leaked at each unload (10.5 KB a hot reload); a static is unmapped with the library. mimalloc's constructor, which every library linking this crate runs at `dlopen`, still maps a 2.25 MB page map that is not unmapped at `dlclose` (one resident page a reload); scripting's SCRIPT-23 records it.

**Review (virtual arena and decommit, MEM-07, review).** `VirtualRange::decommit_to(bytes)` gives back the committed pages above max(`bytes`, the bytes in use), rounded up to a page, from the top only, and releases their charge once the OS has taken them; a refused decommit gives back nothing and keeps the charge. On Unix it maps fresh inaccessible pages over the span (`mmap` with `MAP_FIXED` and `PROT_NONE`, which frees them on Linux and macOS alike), on Windows `VirtualFree(MEM_DECOMMIT)`; under Miri it zeroes the span, and a browser's whole-block range gives back 0. A page committed again reads zero. `Arena` and `FrameArena` share one bump core: `Arena::virtual_backed(reserve, tag)` reserves once, commits as it fills and charges its tag, with the debug canaries on both backings, and `trim`, `committed_bytes` and `reserved_bytes` (a fixed buffer trims nothing). A `FrameArena` is an `Arena` plus its frame state: `begin_frame` counts each frame's used bytes in a fixed 64-bucket log2 histogram and every `TRIM_INTERVAL_FRAMES` (600) frames trims to the 95th-percentile bucket's upper bound, rounded up to the 64 KiB commit step; `set_trim_interval(0)` never trims, and `FrameArena::trim` trims now. The `mem.decommit_interval_frames` and `mem.frame_arena_reserve_mb` settings stay without `live`: no engine code builds a frame arena from settings. Ignored release benches print `bench_frame_alloc` and `bench_frame_reset` on both virtual arenas (`tests/bench_arena.rs`). The rest of v2 is filed as MEM-22 (magazine pools), MEM-23 (measuring small-block tag error), MEM-24 and MEM-25 (per-tag segments, unforked and forked) and MEM-26 (console page providers) by `reviews/mem07-ruling.md`. Its Windows path type-checks but has not run.

**Review (small-block tag error measured, MEM-23, review).** `--cfg euc_exact_tags` makes `LARGE_ALLOCATION` 1, so every block carries its tag in a header; the ignored test `small_object_tag_error_under_a_streaming_workload` (`euc_world`, `tests/small_object_tags.rs`) runs one workload in a normal and an exact build: a headless app streaming a generated 32 × 32-cell world from a zstd package, decoded on the job pool, for 2,000 ticks with the tick under `MemTag::World` (`EUC_MEM23_TICK_TAG` names another). The sum over tags of |normal − exact| ÷ total live was 74% after 2,000 ticks (33 s at 60 Hz), the worst sample, and still rising: 37% of live bytes reported under the wrong tag (the measure counts each such byte on both tags). It passed 5% at tick 100 and stayed past it from tick 500 on. The cause: payloads decoded on `Untagged` jobs and freed under `World` move their bytes between the two tags. With producer and consumer on one tag it is 0.03%. The engine sets no tag on the tick yet, and since IO-38 it decodes under `Streaming` (IO-38's Built has the figure since). The error appears once each subsystem tags its work as its spec says. The spec's v1 → v2 trigger (over 5%) is met, and MEM-24 built per-tag segments.

**Review (exact tags on small blocks, MEM-24, review).** `EucAllocator` gives each tag's small blocks (under 64 KiB) from the tag's own 1 GiB span of 256 GiB of reserved address space, an exclusive mimalloc arena made at the tag's first use, so a free or a resize on any thread charges the tag that made the block (invariant 1) with no header. A block its span cannot serve carries a header and stays exact: a tag past the first 128, a full span (then closed, and tried once in 4,096 allocations), an alignment past 64 KiB, or a host that refuses the address space; on a 39-bit address space the reservation is half of it. A browser, a 32-bit build and Miri have no spans and still charge the current tag. MEM-23's figure went from 96.7% to 0.12%. In a 4-core container `bench_global_small` is 12.8 ns (8.6 before; limit 20), `bench_global_mt` 35 ns (28 to 30; limit 50), and `bench_tag_overhead` 182 to 188% (94 to 102%), which fails its 10% limit as it did before; a tag that changes on every allocation costs 27 to 29 ns, past 20 (MEM-27). `tagged_spans()` counts the tags with a span. Neither built nor run on Windows or macOS.

**Still to do.** Naming leak sites (they are raw return addresses), the `tools` build default of 256, pressure history, `mem.simulate_pressure`, `mem.frame_arena_stats` and `mem.alloc_guard_violations`. The allocator's counts are reported but do not feed pressure (reservations and allocations would count `AlignedBlock` twice); OS low-memory signals; arena overrun canaries and `no_alloc_scope!`. Large pages, the per-thread `FrameAllocator` ring, magazine pools and slabs (MEM-22), and the rest of this spec. `VirtualRange` is tested on Linux; its Windows path type-checks but has not run. Cheaper tagged small allocations (MEM-27). Only `eucalyptus-mcp` installs `EucAllocator` so far. Miri is not published for toolchain 1.99.0, so `cargo run -p xtask -- miri` (a ci step) runs `euc_memory`'s library tests under Miri on the one nightly xtask pins (`MIRI_TOOLCHAIN`), and, when that nightly is not installed, records the step as skipped, or fails it when the change touches `euc_memory`, `euc_kernel/src` or the `MIRI_TOOLCHAIN` pin. Under `cfg(miri)` the allocator's backend is `System`; the `VirtualRange` tests and the two virtual-backed frame arena tests are left out, since Miri has no `mmap` with `PROT_NONE` (MEM-10).


## Purpose and scope

`euc_memory` decides where every byte of CPU memory comes from and who it is charged to. A GTA-scale
open world on a 24 GB console budget lives or dies on memory discipline: streaming must know how
much room it has, simulation must never allocate on the hot path, and a hitch caused by a
fragmented heap or a page-fault storm is a competitive failure. This crate provides the global
allocator, the specialised allocators that hot paths use (frame arenas, pools, slabs), a tag on
every allocation so budgets are enforceable per subsystem, and the pressure signals that let
streaming and caches shrink before the platform kills the process.

**In scope**

- Global allocator (mimalloc-class) installed as `#[global_allocator]`, with per-allocation tagging.
- Per-thread linear frame arenas (`FrameAllocator`), scoped arenas (`Arena`), typed object pools (`Pool<T>`), size-class slabs.
- Virtual memory reservation helpers (reserve/commit/decommit) for large growable arrays and arenas.
- Memory tags (`MemTag`), per-tag budgets (`MemoryBudget`), live accounting, budget reports (`BudgetReport`).
- Memory-pressure detection and `MemoryPressure` signals (soft, hard, critical).
- CPU-side accounting of GPU upload staging memory.
- Leak tracking (allocation-site capture in debug/tools builds), fragmentation metrics, allocation-rate metrics.
- Hot-path allocation guards (assert zero allocations inside a marked region).

**Out of scope (owned elsewhere)**

- GPU heaps, VRAM residency and aliasing: [rhi](../rendering/rhi.md) and [renderer](../rendering/renderer.md) (they report into the same budget reports via tags).
- Which assets stay resident: [io-streaming](../assets/io-streaming.md) `ResidencyManager` (consumes budgets and pressure).
- Thread creation and per-thread arena lifetime: [runtime-kernel](runtime-kernel.md) owns worker threads and resets their frame arenas.
- OS page APIs: called here through a tiny internal shim (`sys` module) because [platform](platform.md) sits above memory; platform later re-exports richer OS memory info (see Integration points).
- Metric storage, overlays and alerts: [diagnostics](diagnostics.md) reads `BudgetReport`s.
- Telemetry upload: [telemetry-liveops](../build-ops/telemetry-liveops.md).

## What to build

1. **Global allocator wrapper**: `EucalyptusAlloc` implementing `GlobalAlloc` over a mimalloc-class backend, adding tag accounting with per-thread counters flushed to global atomics; installed by every binary.
2. **Tag context**: thread-local current `MemTag` with an RAII `TagScope` guard; allocations made inside a scope are charged to that tag. Default tag is `MemTag::Untagged`, which is itself budgeted (small) so missing tags are visible.
3. **`MemTag` registry**: fixed engine tags (enum) plus up to 192 dynamic tags registered at startup by plugins and games, with names and parent tags for hierarchical reports.
4. **`FrameAllocator`**: per-thread bump allocator in a reserved virtual range (default 64 MB reserve, 4 MB commit granularity), reset when its frame retires; one ring slot per frame in flight + 1.
5. **`Arena`**: general scoped bump allocator (for loading a cell, cooking a mesh, building a navmesh tile), reset or dropped as a whole; can be backed by virtual reservation or a fixed buffer.
6. **`Pool<T>`**: fixed-size typed object pool with free list, stable addresses, optional generational handles (`PoolHandle<T>`), thread-local caches for multi-threaded use.
7. **Slab allocator**: size classes 16 B to 32 KB for engine-internal allocations that do not fit a pool, with per-thread magazines (Bonwick 1994 magazine layer).
8. **Virtual memory helpers**: `VirtualRange` reserve/commit/decommit/release with page-size awareness (4 KB, 2 MB large pages where available), used by arenas, ECS chunk storage and growable arrays that must not move.
9. **Budgets (`MemoryBudget`)**: per-tag soft and hard limits in bytes, platform-specific profiles (console, PC min, PC high, server), loaded at boot; hard-limit breaches return errors from budget-aware allocation APIs and fire pressure signals.
10. **Budget reports (`BudgetReport`)**: snapshot of every tag's current, peak, budget, allocation count and allocation rate; cheap enough to take every frame.
11. **Memory-pressure signals (`MemoryPressure`)**: levels `Normal`, `Soft`, `Hard`, `Critical` computed from total committed memory vs platform limit and per-tag budgets; delivered through a lock-free subscriber list; OS low-memory notifications fed in by platform.
12. **GPU staging accounting**: `StagingLedger` tracking CPU-visible upload buffers (bytes reserved, in-flight, retired by fence value) so CPU-side budgets include upload memory.
13. **Leak tracking**: in `tools` builds, sampled allocation-site capture (1 in N allocations, plus every allocation ≥ 64 KB) with backtraces, live-set diff between two markers.
14. **Fragmentation metrics**: committed vs live bytes per backend, slab occupancy histograms, largest free run in arenas.
15. **Allocation guards**: `no_alloc_scope!()` that panics (debug) or counts (release with `tools`) any global allocation in hot paths; used by perf gates.
16. **Collections helpers**: `ArenaVec<'a, T>`, `FrameVec<T>` and `PoolBox<T>` thin containers bound to the allocators above (until the `allocator_api` is stable).
17. **Agent surface**: budget reports, top tags, leak diffs, pressure state, forced pressure simulation.
18. **Benchmarks and stress fixtures**: allocation-pattern replays recorded from real games (P2 onwards), synthetic churn, multi-thread contention.

## How it works

### Allocator stack

```mermaid
flowchart TB
    U[Engine and game code] -->|Box, Vec, String| GA[EucalyptusAlloc global allocator]
    U -->|hot paths| FA[FrameAllocator per thread]
    U -->|load/build jobs| AR[Arena]
    U -->|fixed-size objects| PO["Pool of T"]
    GA --> TAG[Tag accounting<br/>thread-local counters]
    TAG --> MI[mimalloc-class backend]
    PO --> SL[Slab size classes<br/>per-thread magazines]
    FA --> VR[VirtualRange reserve/commit]
    AR --> VR
    SL --> VR
    MI --> OS[OS pages via sys shim]
    VR --> OS
    TAG --> BR[BudgetReport + MemoryPressure]
    SL --> BR
    FA --> BR
```

Every path ends in tag accounting. The global allocator handles general-purpose allocations;
specialised allocators exist because they are 10–100× cheaper on hot paths and make lifetimes
explicit (everything in the frame arena dies together).

### Tagging

Tagging must be nearly free because it wraps every `malloc`. The design:

- The current tag is a thread-local `u8` (256 tags total: 64 fixed engine tags + 192 dynamic).
- Each allocation adds its size to a thread-local `[i64; 256]` counter array. No atomics on the
  fast path. Every 4,096 allocations or at frame end, the thread flushes deltas into global
  `AtomicI64` per tag.
- **Freeing** must charge the tag that allocated, not the current tag. The backend's allocation
  header is not ours, so we prefix allocations with a 16-byte header `{tag: u8, size: u48,
  site_sample: u8, pad}` only for allocations ≥ 256 B. Smaller allocations come from size-class
  segments that are dedicated per tag (tagged segments), so the tag is derived from the segment
  address (mimalloc-style segment lookup by masking the pointer to 4 MB alignment).
- Result: no header overhead for small objects, ≤ 6% overhead (16 B) for objects ≥ 256 B, and
  frees charge correctly from any thread.

```text
small (< 256 B):   [tagged segment 4 MB, tag in segment header] -> page -> block
large (≥ 256 B):   [16 B header: tag | size | sample bit] [user data ...]
```

### Frame allocator

```text
VirtualRange 64 MB reserved per thread
 ┌──────────────── slot 0 (frame N) ────────┬──── slot 1 (frame N+1) ───┬── slot 2 (N+2) ──┐
 │ bump ptr ──►       committed 4 MB pages  │                           │                  │
 └──────────────────────────────────────────┴───────────────────────────┴──────────────────┘
 reset(slot) when kernel retires frame (GPU fence for that frame signalled)
```

- Bump allocation: align, add, compare against the committed end; commit another 4 MB page
  group on overflow (rare, logged). Alignment up to 4 KB.
- The ring has `frames_in_flight + 1` slots so data written for frame N stays valid until the
  render thread and GPU are done with it.
- No per-object free. `Drop` types are forbidden in frame memory unless allocated with
  `alloc_with_drop`, which registers a drop list run at reset (discouraged on hot paths).
- High-water marks per slot feed the budget; decommit back to the 95th-percentile usage every
  600 frames to return memory after spikes.

### Pools and slabs

`Pool<T>` keeps blocks of 64 objects in 16 KB-aligned pages; a free list threads through unused
slots. Multi-threaded pools use per-thread caches of 32 slots (a magazine) refilled from the
shared depot under a short spin lock; contention is bounded by magazine size. Generational
handles (`PoolHandle<T>` = 32-bit slot + 32-bit generation) let systems hold references that fail
safely after release, same scheme as `Entity`.

The slab allocator is the same structure parameterised by size class (16, 32, 48, 64, 96, 128,
... 32 KB, roughly 1.25× steps), used by engine internals that need many short-lived small
objects with non-frame lifetimes (event payloads, async task boxes).

### Budgets and pressure

```text
Total committed ──────────────────────────────── platform limit (e.g. 24 GB console game budget)
   │ Normal  < 85%      │ Soft 85–92%   │ Hard 92–97%     │ Critical > 97% │
   │                    │ caches trim   │ streaming drops │ emergency: drop│
   │                    │ (DDC, pools)  │ to lower LODs,  │ non-visible    │
   │                    │               │ halts prefetch  │ cells, log     │
```

- Budgets are per tag and hierarchical (`Renderer` ⊃ `Renderer.Textures`). A tag over its soft
  budget triggers a `Soft` pressure signal scoped to that tag; consumers subscribed to the tag
  (for example the texture streamer) react.
- Global level is computed each frame from total committed memory (backend stats plus virtual
  ranges) against the platform limit, plus OS signals (Windows memory resource notifications,
  Linux PSI, console low-memory callbacks) fed in by [platform](platform.md).
- Hysteresis: a level clears only after usage falls 3% below its threshold for 60 frames.
- Budget-aware APIs (`Arena::try_alloc`, `Pool::try_acquire`, `MemoryBudget::try_reserve`) return
  `Err(MemoryError::BudgetExceeded)` at the hard limit rather than aborting. The global allocator
  cannot fail gracefully, so it only records the breach and fires `Critical`; out-of-memory aborts
  go through the crash path with the last `BudgetReport` attached.

### Cell arenas

A streamed world cell's data lives in an arena of its own, so unloading the cell is one call
that frees no allocation one by one and leaves no fragmentation behind. Each arena reserves its
address space once and commits pages as the cell fills, charged to the owning subsystem's tag;
an arena that holds nothing costs a mapping and no memory. A subsystem keeps a set of them
under one tag (world partition's staging, terrain tiles, navigation tiles) and reports the bytes
each cell holds, which is the streaming view's memory by tag per cell. Memory sits under world
partition, so a cell is a plain `u64` here. Values in an arena are plain data: nothing is
dropped when the arena goes.

### GPU staging accounting

[rhi](../rendering/rhi.md) allocates upload buffers in CPU-visible memory. It reports each
staging allocation to the `StagingLedger` with the fence value that frees it; the ledger charges
`MemTag::GpuStaging` until the fence retires. This keeps texture-upload spikes during fast
driving visible in CPU budgets, where they compete with gameplay memory on unified-memory consoles.

### Leak and fragmentation tracking

In `tools` builds, one in 256 allocations (and every allocation ≥ 64 KB) records a compact
backtrace (up to 16 frames) into a sampled live-set table keyed by address. `mark("before")` /
`mark("after")` diff the live set by allocation site, scaled by the sample rate. This is how the
soak test finds slow leaks without the cost of full tracking. Fragmentation metrics come from
backend statistics (committed vs in-use) and slab occupancy.

### Threading

All structures are thread-safe; the hot paths (tagging, frame allocation, pool magazines) are
thread-local and lock-free. Global flushes use relaxed atomics; reports read with acquire
ordering. The crate never creates threads: decommit and report work runs inside kernel jobs or on
the main thread at frame end.

## Public API sketch

Signatures only; bodies omitted. Names here are canonical for the rest of the engine.

```rust
// ---------- Tags ----------
/// Memory accounting tag. 1 byte; fixed engine tags plus dynamic tags registered at startup.
/// Fixed tags use CamelCase associated consts so call sites read like enum variants
/// (`MemTag::Ecs`), while dynamic tags share the same 1-byte representation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct MemTag(u8);

#[allow(non_upper_case_globals)]
impl MemTag {
    pub const Untagged: MemTag;
    pub const Kernel: MemTag;
    pub const Ecs: MemTag;
    pub const Reflect: MemTag;
    pub const Platform: MemTag;
    pub const Diagnostics: MemTag;
    pub const Assets: MemTag;
    pub const Streaming: MemTag;
    pub const World: MemTag;
    pub const Renderer: MemTag;
    pub const GpuStaging: MemTag;
    pub const Physics: MemTag;
    pub const Animation: MemTag;
    pub const Audio: MemTag;
    pub const Ai: MemTag;
    pub const Network: MemTag;
    pub const Gameplay: MemTag;
    pub const Script: MemTag;
    pub const Ui: MemTag;
    pub const Editor: MemTag;
    pub const Tools: MemTag;
    // ... remaining fixed tags listed in tags.rs (64 max)

    pub fn name(self) -> &'static str;
    pub fn parent(self) -> Option<MemTag>;
    /// Dynamic tags for plugins and games; only valid before `MemorySystem::seal`.
    pub fn register(name: &'static str, parent: Option<MemTag>) -> Result<MemTag, MemoryError>;
}

/// Charges allocations on this thread to `tag` until dropped. Nestable.
pub struct TagScope { prev: MemTag }
impl TagScope { pub fn enter(tag: MemTag) -> TagScope; }

/// `mem_tag!(MemTag::Physics, { ... })` sugar for TagScope.
#[macro_export] macro_rules! mem_tag { ($tag:expr, $body:block) => { /* ... */ } }

// ---------- Global allocator ----------
pub struct EucalyptusAlloc;
unsafe impl core::alloc::GlobalAlloc for EucalyptusAlloc { /* ... */ }

/// Called once at boot before any other engine crate initialises.
pub struct MemorySystem;
impl MemorySystem {
    pub fn init(config: MemoryConfig) -> Result<(), MemoryError>;
    pub fn seal();                                     // no more dynamic tags
    pub fn report() -> BudgetReport;
    pub fn pressure() -> PressureLevel;
    pub fn subscribe(filter: PressureFilter, f: fn(&MemoryPressure)) -> SubscriptionId;
    pub fn unsubscribe(id: SubscriptionId);
    /// Fed by euc_platform with OS low-memory notifications.
    pub fn os_signal(signal: OsMemorySignal);
}

pub struct MemoryConfig {
    pub profile: BudgetProfile,                       // loaded budgets per tag
    pub platform_limit_bytes: u64,
    pub frame_arena_reserve_bytes: u64,               // default 64 MB per thread
    pub frames_in_flight: u8,
    pub leak_sample_rate: u32,                        // 0 = off; tools builds default 256
}

// ---------- Frame allocator ----------
/// Per-thread bump allocator, reset when its frame retires. Not Send: use the current thread's.
pub struct FrameAllocator { /* virtual range, slots, bump ptr */ }

impl FrameAllocator {
    /// The calling thread's allocator; worker threads get one from the kernel at startup.
    pub fn current() -> &'static FrameAllocator;
    pub fn alloc<T: Copy>(&self, value: T) -> &mut T;
    pub fn alloc_slice<T: Copy>(&self, len: usize) -> &mut [MaybeUninit<T>];
    pub fn alloc_slice_copy<T: Copy>(&self, src: &[T]) -> &mut [T];
    pub fn alloc_with_drop<T>(&self, value: T) -> &mut T;   // discouraged on hot paths
    pub fn used_bytes(&self) -> usize;
    /// Kernel-only: rotate to the next slot and reset the retired one.
    pub fn begin_frame(&self, frame: u64, retired_frame: u64);
}

/// Bump-allocated Vec in frame memory; never dropped individually.
pub struct FrameVec<T: Copy> { /* ptr, len, cap */ }

// ---------- Arena ----------
pub struct Arena { /* backing, cursor, tag, budget */ }

impl Arena {
    pub fn with_reserve(tag: MemTag, reserve_bytes: usize) -> Result<Arena, MemoryError>;
    pub fn with_buffer(tag: MemTag, buf: &'static mut [u8]) -> Arena;
    pub fn alloc<T>(&self, value: T) -> &mut T;
    pub fn try_alloc<T>(&self, value: T) -> Result<&mut T, MemoryError>;
    pub fn alloc_slice<T: Copy>(&self, len: usize) -> &mut [MaybeUninit<T>];
    pub fn reset(&mut self);
    pub fn used_bytes(&self) -> usize;
    pub fn high_water_bytes(&self) -> usize;
}

pub struct ArenaVec<'a, T> { /* ... */ }

// ---------- Pools ----------
pub struct Pool<T> { /* pages, free list, thread caches, tag */ }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PoolHandle<T> { slot: u32, generation: NonZeroU32, _t: PhantomData<fn() -> T> }

impl<T: Send> Pool<T> {
    pub fn new(tag: MemTag, desc: PoolDesc) -> Pool<T>;
    pub fn acquire(&self, value: T) -> PoolHandle<T>;
    pub fn try_acquire(&self, value: T) -> Result<PoolHandle<T>, MemoryError>;
    pub fn release(&self, h: PoolHandle<T>) -> Option<T>;
    pub fn get(&self, h: PoolHandle<T>) -> Option<&T>;
    pub fn get_mut(&mut self, h: PoolHandle<T>) -> Option<&mut T>;
    pub fn len(&self) -> usize;
    pub fn capacity(&self) -> usize;
}

pub struct PoolDesc { pub initial_capacity: u32, pub max_capacity: Option<u32>, pub thread_cache: u16 }

/// Owning box from a pool (stable address, returned on drop).
pub struct PoolBox<'p, T: Send> { /* pool ref + handle */ }

// ---------- Virtual memory ----------
pub struct VirtualRange { /* base, reserved, committed, page size */ }
impl VirtualRange {
    pub fn reserve(bytes: usize, pages: PageKind) -> Result<VirtualRange, MemoryError>;
    pub fn commit(&mut self, offset: usize, bytes: usize) -> Result<(), MemoryError>;
    pub fn decommit(&mut self, offset: usize, bytes: usize);
    pub fn base(&self) -> NonNull<u8>;
}
pub enum PageKind { Small, Large /* 2 MB where available, falls back to Small */ }

// ---------- Budgets and reports ----------
pub struct MemoryBudget { pub tag: MemTag, pub soft_bytes: u64, pub hard_bytes: u64 }

impl MemoryBudget {
    /// Explicit reservation for memory not visible to the allocator (e.g. mapped files).
    pub fn try_reserve(tag: MemTag, bytes: u64) -> Result<BudgetReservation, MemoryError>;
}
pub struct BudgetReservation { /* releases on drop */ }

#[derive(Clone, Debug)]
pub struct BudgetReport {
    pub frame: u64,
    pub total_committed: u64,
    pub platform_limit: u64,
    pub level: PressureLevel,
    pub tags: Vec<TagUsage>,              // sorted by tag id
}

#[derive(Clone, Copy, Debug)]
pub struct TagUsage {
    pub tag: MemTag, pub current: u64, pub peak: u64,
    pub soft: u64, pub hard: u64, pub allocs_per_frame: u32, pub live_allocs: u64,
}

// ---------- Pressure ----------
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum PressureLevel { Normal, Soft, Hard, Critical }

/// Delivered to subscribers; the ECS forwards it as `Events<MemoryPressure>`.
#[derive(Clone, Copy, Debug)]
pub struct MemoryPressure { pub level: PressureLevel, pub scope: PressureScope, pub over_by_bytes: u64 }
pub enum PressureScope { Global, Tag(MemTag) }

// ---------- GPU staging ----------
pub struct StagingLedger;
impl StagingLedger {
    pub fn record(bytes: u64, retire_fence: u64) -> StagingId;
    pub fn retire_up_to(fence: u64);
    pub fn in_flight_bytes() -> u64;
}

// ---------- Guards and leak tracking ----------
/// Debug: panics on any global allocation inside; release+tools: counts violations.
#[macro_export] macro_rules! no_alloc_scope { ($name:literal, $body:block) => { /* ... */ } }

pub struct LeakTracker;
impl LeakTracker {
    pub fn mark(name: &'static str);
    pub fn diff(from: &str, to: &str) -> Vec<LeakSite>;      // tools builds only
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum MemoryError {
    #[error("budget exceeded for {tag}: requested {requested} B, available {available} B")]
    BudgetExceeded { tag: &'static str, requested: u64, available: u64 },
    #[error("virtual reservation of {0} B failed")]
    ReserveFailed(usize),
    #[error("commit failed at offset {offset} ({bytes} B)")]
    CommitFailed { offset: usize, bytes: usize },
    #[error("tag registry full or sealed")]
    TagRegistryClosed,
    #[error("pool at max capacity {0}")]
    PoolExhausted(u32),
}
```

Example: a navmesh tile build charged to the AI tag, using an arena that dies with the job.

```rust
fn build_tile(input: &TileInput) -> Result<NavTile, MemoryError> {
    let _tag = TagScope::enter(MemTag::Ai);
    let scratch = Arena::with_reserve(MemTag::Ai, 32 << 20)?;
    let voxels = scratch.alloc_slice::<u16>(input.voxel_count());
    // ... rasterise, build regions, copy the result out to pooled storage ...
    todo!()
}
```

## Data formats and schemas

- **Budget profiles** (`budgets/<platform>.ron`, one per hardware tier in README §2.1), loaded at
  boot before any other engine crate:

```ron
BudgetProfile(
    platform_limit_gb: 24.0,
    reserve_headroom_gb: 2.0,
    tags: {
        "Renderer.Textures":  (soft_mb: 6144, hard_mb: 7168),
        "Renderer.Geometry":  (soft_mb: 3072, hard_mb: 3584),
        "Streaming":          (soft_mb: 2048, hard_mb: 2560),
        "Ecs":                (soft_mb: 1536, hard_mb: 2048),
        "Physics":            (soft_mb:  768, hard_mb: 1024),
        "Audio":              (soft_mb:  512, hard_mb:  640),
        "Untagged":           (soft_mb:  128, hard_mb:  256),
        // ...
    },
)
```

  The engine builds in `pc_min`, `pc_high`, `console`, `server` and `web` (a browser tab,
  MEM-18); a game's
  `budgets/<name>.ron` replaces the one of its name. With `base: "<built-in>"` the file starts
  from that profile and changes only the tags it lists; `hard_mb: 0` takes a tag's budget out.
  A tag's budget covers the tags under it (MEM-13).

- **Budget report** (JSON via agent surface and telemetry): `{frame, total_committed, platform_limit,
  level, tags: [{name, current, peak, soft, hard, allocs_per_frame, live_allocs}]}`.
- **Leak diff** (JSON): `[{site: [frames...], live_bytes_estimate, live_count_estimate, tag}]`,
  symbolised by [diagnostics](diagnostics.md).
- **Allocation trace** (tools builds, for replay benchmarks): binary stream of
  `{op: u8 (alloc/free/realloc), tag: u8, size: u32, align_log2: u8, thread: u16, id: u64}`, zstd-compressed.
- **Configuration**: `euc_memory` sits below [reflection](reflection.md), so it cannot declare
  `#[cvar]`s itself. It takes a plain `MemoryConfig` at boot; [diagnostics](diagnostics.md) registers
  mirror cvars that call setters here. Mirrored cvars:

| CVar | Default | Notes |
|---|---|---|
| `mem.budget_profile` | per platform | Boot only |
| `mem.frame_arena_reserve_mb` | 64 | Per thread, boot only |
| `mem.leak_sample_rate` | 256 in `tools`, 0 in shipping | 0 disables |
| `mem.pressure_soft_pct` / `hard_pct` / `critical_pct` | 85 / 92 / 97 | Of platform limit |
| `mem.pressure_refusal_hold_frames` | 60 | Frames a refused tag reads as Hard when it does nothing else |
| `mem.cell_arena_reserve_mb` | 64 | Address space per streamed cell, boot only |
| `mem.cell_arena_commit_kb` | 64 | Least a cell arena commits as it grows; 0 for only what is needed |
| `mem.decommit_interval_frames` | 600 | Frame-arena trim interval |
| `mem.large_pages` | true on server and console | Falls back silently |
| `mem.alloc_guard` | `panic` (debug), `count` (tools), `off` (shipping) | Behaviour of `no_alloc_scope!` |

## Integration points

| Module | Memory consumes | Memory provides |
|---|---|---|
| [runtime-kernel](runtime-kernel.md) | Frame retire notifications (`FrameAllocator::begin_frame`), worker thread start hooks | `FrameAllocator` per thread, `Pool<T>` for job records, `MemTag::Kernel` |
| [ecs](ecs.md) | — | `VirtualRange` for chunked columns, `MemTag::Ecs`, `MemoryBudget` per world, `MemoryPressure` (ECS forwards as `Events<MemoryPressure>`) |
| [platform](platform.md) | OS low-memory signals (`MemorySystem::os_signal`), physical memory size | Allocators for platform objects; `MemTag::Platform` |
| [reflection](reflection.md) | — | Arenas for deserialisation scratch; `MemTag::Reflect` |
| [diagnostics](diagnostics.md) | Symbolisation of leak sites; cvar mirroring | `BudgetReport`, `LeakTracker`, fragmentation stats for overlays and `BudgetMonitor` |
| [io-streaming](../assets/io-streaming.md) | — | Budgets per residency class, pressure subscriptions, `BudgetReservation` for mapped package files |
| [rhi](../rendering/rhi.md) | Staging allocations reported with fence values | `StagingLedger`, `MemTag::GpuStaging`; GPU heap usage can be reported into the same `BudgetReport` via `MemoryBudget::try_reserve` |
| [renderer](../rendering/renderer.md), [physics](../simulation/physics.md), [animation](../simulation/animation.md), [audio-engine](../audio/audio-engine.md) | — | Tags, pools, frame arenas, per-tag budgets |
| [world-partition](../world/world-partition.md) | — | Per-cell `Arena`s for load-time scratch; pressure signals drive cell eviction |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — | `BudgetReport` snapshots attached to crash and hitch reports |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` trait (registered through a thin adapter in diagnostics, since memory cannot depend on L6 types; see note) | `mem.*` commands |
| [verification](../ai-tooling/verification.md) | — | Allocation guards, leak diffs and allocation counts for perf and soak gates |

**Interface requests**

- **Agent surface registration from the bottom crate**: `euc_memory` has no in-engine
  dependencies, so it cannot implement `AgentSurface` directly. Request: [engine-mcp](../ai-tooling/engine-mcp.md)
  allows surfaces to be registered by an adapter crate on behalf of another module; this doc assumes
  [diagnostics](diagnostics.md) hosts the `mem.*` adapter.
- **`MemoryPressure` as an ECS event**: memory defines the struct; [ecs](ecs.md) must forward
  subscriber callbacks into `Events<MemoryPressure>` at `PreTick`. The ECS doc already lists
  `MemoryPressure` events as consumed; this confirms the mechanism.

## Performance budgets

Measured on the console-baseline reference machine (README §2.1) unless stated. Benchmarks live
in `euc_memory/benches` and run as CI perf gates on a fixed runner class.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Global alloc + free, 64 B, single thread (with tagging) | ≤ 12 ns | 20 ns | `bench_global_small` |
| Tagging overhead vs untagged backend | ≤ 5% | 10% | `bench_tag_overhead` |
| Global alloc + free, 64 B, 14 threads contended (cross-thread free 20%) | ≤ 25 ns | 50 ns | `bench_global_mt` |
| `FrameAllocator::alloc` 64 B | ≤ 2 ns | 4 ns | `bench_frame_alloc` |
| `FrameAllocator` reset per frame | ≤ 1 µs | 5 µs | `bench_frame_reset` |
| `Pool<T>` acquire + release, thread-local cache hit | ≤ 5 ns | 10 ns | `bench_pool` |
| `Pool<T>` acquire, cache miss (depot refill) | ≤ 150 ns | 400 ns | `bench_pool_refill` |
| `BudgetReport` snapshot (256 tags) | ≤ 5 µs | 20 µs | `bench_report` |
| Memory overhead: allocations ≥ 256 B | ≤ 16 B each | 16 B | design |
| Fragmentation after 1-hour flagship soak (committed / live) | ≤ 1.15 | 1.30 | soak metric |
| Page-fault time per frame in steady state | ≤ 0.05 ms | 0.2 ms | platform counters in soak |
| Hot-path allocations (systems marked `no_alloc`) | 0 | 0 | allocation guard in perf gates |
| Pressure signal latency (threshold crossed → subscribers notified) | ≤ 1 frame | 2 frames | `test_pressure_latency` |

Engine-level context: README §2.3 sets ≤ 24 GB game memory with ≥ 2 GB headroom on console. The
budget profile must sum to ≤ 22 GB of hard limits, so `Critical` pressure is reached before the
platform limit. Untagged memory above 256 MB fails CI soak tests.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `mimalloc` (Rust bindings to Microsoft mimalloc) | 0.1.x bindings, mimalloc v2/v3 (verify at implementation time) | 1 | Backend for `EucalyptusAlloc` in P1 | No native tagging; segment ownership hidden behind C API; console ports need our patches | Wrap as backend; v1 tags large allocations with headers only. Fork in P3 to add per-tag segments (small-object tagging without headers) and console page providers. Why: per-subsystem budgets need exact accounting without per-object overhead |
| `bumpalo` | 3.x | 0 → 2 | `Arena` in P1 (frame arenas are in-house `VirtualRange` from P1) | Heap-backed chunks (no virtual reservation), no per-thread ring, no budget hooks | Use in P1; replace with in-house `VirtualRange`-backed bump allocator in P2 (tiny code, needs exact control over commit and reset) |
| `slab`, `sharded-slab` | latest stable | 0 → 2 | Bootstrap `Pool<T>` | `slab` is single-threaded; `sharded-slab` lacks magazines and tags | Use for P1; in-house pools with magazines and generational handles by P2 |
| `allocator-api2` | latest stable | 0 | Allocator-parameterised `Vec`/`HashMap` on stable Rust | Shim until `allocator_api` stabilises | Keep; drop when std stabilises the API |
| `memmap2` | latest stable | 0 | Not used here; [io-streaming](../assets/io-streaming.md) uses it and reports via `BudgetReservation` | — | — |
| `tracy-client` allocation hooks | latest stable | 0 (via diagnostics) | Allocation visualisation in Tracy | Expensive; sampling needed | Diagnostics enables it with sampling only |
| `dhat` | latest stable | 0 (tools) | Heap profiling in tests | Slow; test-only | Keep for investigations |
| `jemalloc` (`tikv-jemallocator`) | latest stable | Reference / fallback | Comparison backend on Linux servers | Larger metadata, slower small-object path in our benches | Bench against it each phase; switch for servers only if it wins on 128 Hz soak |
| `loom` | latest stable | 0 | Pool magazines, tag flush | Test-only | Keep |

Licences: mimalloc MIT; bumpalo, slab, sharded-slab, allocator-api2 MIT/Apache-2.0; jemalloc BSD-2.

## Everything needed to be fully operational

- **Boot order**: `MemorySystem::init` is the first call in every binary's `main` (apps template
  enforces it); budget profile files exist for every platform tier and the dedicated server.
- **OS shim** (`sys` module): reserve/commit/decommit/release, page size, large-page enablement,
  committed-memory query for Windows, Linux, macOS; console shims behind private backends.
- **Kernel wiring**: kernel creates one `FrameAllocator` per worker and the main thread and calls
  `begin_frame` with the retired frame number each frame.
- **Platform wiring**: OS memory notifications forwarded into `MemorySystem::os_signal`.
- **Diagnostics wiring**: `BudgetMonitor` per budget tag, memory overlay page (tag tree with
  current/peak/budget bars), Tracy memory plots, leak diff symbolisation, cvar mirrors, and the
  `mem.*` agent surface adapter.
- **Editor tooling**: "Memory" panel in editor-shell (studio) showing the tag
  tree, pressure level history, per-cell streaming memory, and a leak-diff button (mark A, mark B, diff).
- **Budget authoring guide**: how to add a tag and budget, how budgets are reviewed (human gate).
- **Allocation-trace replays**: recorded traces from P1–P2 games checked in as benchmark fixtures.
- **Docs**: rustdoc on every public item; `AGENT.md` with the invariants below.
- **CI gates**: unit, property, loom, Miri, perf benches, soak fragmentation/leak checks.

### Definition of done (v1, P1)

- [ ] All 18 "What to build" items exist behind the API in this doc (v1 may use the Tier 0/1 crates).
- [ ] Every binary installs `EucalyptusAlloc`; untagged memory visible in reports.
- [ ] `FrameAllocator` ring integrated with the kernel and reset per retired frame.
- [ ] Budget profiles for PC and server; pressure levels fire with hysteresis.
- [ ] `no_alloc_scope!` used by the ECS iteration and kernel small-job benchmarks.
- [ ] Hard-limit budgets met; targets tracked.
- [ ] Miri clean on arena, pool and virtual-range code; loom clean on pool magazines and tag flushes.
- [ ] `mem.*` agent surface works through the diagnostics adapter.

v2 (P4) adds: per-tag segments in the forked backend (exact small-object tagging), in-house
pools and `Arena`, console page providers, fragmentation within target over 1-hour soak.
v3 (P7) adds: flagship 24 GB budget profile validated by soak, predictive pressure (streaming
told before thresholds are crossed), allocation-site budgets in CI for every crate.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Tag scopes nest and restore; frees charge the allocating tag across threads; arena reset; pool handle generations; virtual range commit/decommit | All listed behaviours covered; line coverage ≥ 90% |
| Property (`proptest`) | Random alloc/free/realloc sequences across threads and tags vs a model tracking bytes per tag | Per-tag totals exactly equal to the model; 10k cases per run, 1M nightly |
| Property | Pool acquire/release sequences vs `HashMap` model; stale handles always return `None` | Zero divergences |
| Concurrency | `loom` on pool magazine refill, depot, tag flush, staging ledger retire | All interleavings pass |
| UB | Miri on arena, frame allocator, pool, `FrameVec`, `ArenaVec` | Clean |
| Pressure | Synthetic usage ramps through every threshold up and down | Signals fire once per crossing; hysteresis honoured; latency ≤ 1 frame |
| Budget | Hard limit reached via budget-aware APIs | Returns `BudgetExceeded`; no abort; report shows breach |
| Guard | Allocation inside `no_alloc_scope!` | Panics in debug, counted in tools builds |
| Leak | Inject a known leak (1 KB/s) into a soak | Leak diff identifies the site within 10 minutes |
| Perf | Bench suite above, plus allocation-trace replays | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Soak | 1-hour flagship-scale synthetic world with streaming churn | Fragmentation ≤ target; untagged ≤ 256 MB; no growth > 1% after warm-up |
| Fuzz | Budget profile parser | 1 CPU-hour per night, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: every public type from this doc as stubs; compile-only.
2. **Global allocator with large-allocation headers and tag counters** over the backend. Gate: tag property tests, `bench_tag_overhead`.
3. **Frame allocator and arenas** (frame allocator on `VirtualRange`, v1 `Arena` on `bumpalo`). Gate: Miri, kernel integration test.
4. **Pools** (v1 wrapped). Gate: pool property tests.
5. **Budgets, reports, pressure** with profile loading. Gate: pressure tests.
6. **Staging ledger, guards, leak tracker**. Gate: guard and leak tests.
7. **Diagnostics adapter for metrics, cvars and agent surface** (task lives in the diagnostics crate).
8. **v2**: in-house `VirtualRange` bump allocator for `Arena`, magazine pools, per-tag segment fork of the backend (separate agents; the backend fork is human-reviewed line by line).
9. **Console page providers** (private backends, under NDA repos).

### Context to give agents

- This doc; the kernel frame lifecycle section; `GlobalAlloc` contract from the Rust reference;
  the backend's segment design notes; the crate's `AGENT.md`; property-test models; allocation-trace fixtures.

### Invariants to put in every prompt

1. A free always charges the tag that made the allocation, regardless of thread or current tag.
2. Hot-path allocators (frame, pool cache) take no locks and perform no atomics on the fast path.
3. Frame memory is valid until its frame retires (`frames_in_flight + 1` frames) and never longer.
4. Budget-aware APIs return errors at hard limits; they never abort.
5. The global allocator never allocates while allocating (no recursion through `Vec` in accounting code).
6. `euc_memory` depends on no other engine crate.
7. All `unsafe` has a `// SAFETY:` comment and a Miri or loom test.

### Known traps for agents

- Using `std` collections inside the global allocator (recursion and deadlock).
- Returning frame-allocated references from functions whose callers outlive the frame; lifetimes on `FrameAllocator::alloc` are `'static`-like by necessity, so reviewers check escape paths.
- Storing `Drop` types in frame memory without `alloc_with_drop` (silent leaks of owned heap memory).
- "Fixing" a budget test by raising the budget; budget changes need human approval.
- Measuring allocator benchmarks with the backend's thread cache pre-warmed in a way real frames never are (benchmarks include cold-start variants).

### Human review required

- All `unsafe`, the backend fork, budget profiles and their changes, pressure thresholds, and any
  change to the global allocator path.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the `mem.` namespace through
the adapter in [diagnostics](diagnostics.md). Reads need `world.read`. Mutating commands
(`mem.leak_mark`, `mem.simulate_pressure`) need `session.manage` and are audit-logged.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `mem.report` | `{tags?: [name]}` | Budget report JSON | None |
| `mem.top_tags` | `{by: "current" \| "peak" \| "allocs_per_frame", limit}` | `[TagUsage]` | None |
| `mem.pressure` | — | `{level, scope, history: [{frame, level}]}` | None |
| `mem.leak_mark` | `{name}` | `{ok}` | Records a live-set marker (tools builds) |
| `mem.leak_diff` | `{from, to, limit}` | Leak diff JSON | None |
| `mem.frame_arena_stats` | — | `[{thread, used, high_water, committed}]` | None |
| `mem.simulate_pressure` | `{level, scope, frames}` | `{ok}` | Forces a pressure level (headless/editor only) so agents can test streaming reactions |
| `mem.alloc_guard_violations` | `{frames}` | `[{scope_name, count, sample_site}]` | None |

Invariants exposed to agents (`mem.invariants`): the seven invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P3 | Wrapped mimalloc-class backend with large-allocation headers; `VirtualRange` frame arenas; bumpalo-backed `Arena`; wrapped pools; budgets, pressure, guards, leak sampling | Small-object tagging inaccuracy > 5% in reports; frame arena commit cost visible in traces; P4 streaming needs per-cell arenas with virtual reservation |
| v2 | P4–P5 | Forked backend with per-tag segments; in-house virtual-memory bump allocator for `Arena` and magazine pools; console page providers; large pages on server | Flagship soak fragmentation > 1.15; pressure reacts too late for 300 km/h streaming |
| v3 | P6–P7 | Predictive pressure (streaming forecasts from [world-partition](../world/world-partition.md)), per-crate allocation budgets enforced in CI, unified CPU/GPU budget view on unified-memory consoles, compaction for long-lived pools in persistent servers | — (10-year target) |

10-year notes: unified memory on consoles and APUs will make CPU and GPU budgets one number. v3
treats `GpuStaging` and GPU heaps reported by [rhi](../rendering/rhi.md) as first-class tags in
the same report, so agents tune one budget, not two.

## Risks and open questions

- **Backend fork maintenance.** Keeping a patched mimalloc current is ongoing work. Mitigation: keep the patch small (segment tag field + page provider hooks), upstream-friendly, re-based each phase.
- **Tag misattribution** when code forgets `TagScope`. Mitigation: untagged budget (256 MB hard) fails soak; diagnostics lists top untagged allocation sites.
- **Frame-arena escapes** cause use-after-reset bugs that Miri cannot catch across frames. Mitigation: debug builds poison reset memory (`0xDD`) and keep a generation counter per slot checked by `FrameVec` access.
- **Large pages** need OS privileges on Windows. Mitigation: optional, silent fallback, enabled by default only on servers and consoles.
- **Third-party crates allocate untagged.** Mitigation: wrapper crates (one per third-party crate, README §7.2) set a tag scope around calls.
- **Open question**: should `Pool<T>` support compaction for persistent online servers that run for weeks? Lean: v3, with handle indirection already in place.
- **Open question**: agent-surface registration for the bottom crate relies on an adapter in diagnostics (see Interface requests).

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| MEMORY-D1 | mimalloc-class global backend, wrapped | Best small-object speed in benchmarks, permissive licence, segment design allows tagging | System allocator (slow, platform-variable); jemalloc (larger metadata) |
| MEMORY-D2 | Thread-local tag counters flushed periodically | Tagging must be nearly free | Atomic per allocation (contention) |
| MEMORY-D3 | Header only for allocations ≥ 256 B; per-tag segments for small ones | Exact free attribution without 16 B per small object | Header on every allocation (memory bloat); no free attribution (wrong reports) |
| MEMORY-D4 | Frame arenas as a ring sized frames-in-flight + 1 | Data safely outlives the CPU/GPU pipeline | Single arena reset per frame (use-after-reset with pipelining) |
| MEMORY-D5 | Four pressure levels with hysteresis | Gradual, stable reactions | Binary low-memory flag (thrash) |
| MEMORY-D6 | Budget-aware APIs return errors; global allocator records and signals | Graceful degradation where possible | Abort on any budget breach |
| MEMORY-D7 | `MemTag` is a 1-byte newtype with CamelCase consts | Fits thread-local arrays; supports dynamic tags; reads like the enum used in other specs (`MemTag::Ecs`) | Rust enum (no dynamic tags); string tags (slow) |
| MEMORY-D8 | No in-engine dependencies; cvars and agent surface via diagnostics adapter | Memory must be the bottom of the graph | Depending on reflection (cycle) |
