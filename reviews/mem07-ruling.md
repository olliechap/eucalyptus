# MEM-07 (v2 in-house allocators): ruling

Decision Maker, 2026-12-18, under Ollie's delegation. Read at `main` b737a86d0. MEM-07 is an outline
WP (P5, XL, depends on MEM-06, done; todo). The highest MEM number on `main` and on all 373 remote
branches, fetched today, is MEM-21, so the new WPs are MEM-22 to MEM-26.

## Ruling: split it five ways; build the virtual arena and decommit now

| Piece | Goes to | Status | Why |
|---|---|---|---|
| Virtual bump allocator for `Arena`, plus decommit | MEM-07 (rewritten, M) | todo, ready | In-house, small, uses OS crates already in the tree |
| Magazine pools | MEM-22 (L) | todo | An agent can build it; it needs loom models, so it is its own PR |
| Measure small blocks charged to the wrong tag | MEM-23 (S) | todo | The spec's v1→v2 trigger ("inaccuracy > 5%"), never measured |
| Per-tag segments on mimalloc's unforked arena API | MEM-24 (L) | todo, after MEM-23 | Only if MEM-23 measures over 5% |
| Per-tag segments in a mimalloc fork | MEM-25 (XL) | `blocked: decision` | The spec says a person reviews the fork line by line |
| Console page providers | MEM-26 (M) | `blocked` | Private repositories under NDA, and none exists |

**What needs a person.** Only MEM-25's line-by-line review (a delegated agent review does not meet
it) and MEM-26 (a console platform agreement and a private repository). Each WP's Windows run (may be
carried to VER-23) and the `verify/baselines` samples (qa-lead) are a person's but block no build.

**Unsafe and sign-off.** `unsafe` is allowed: `euc_memory` is on README §7.3's list. Every block
needs a `// SAFETY:` comment and a Miri or loom test (invariant 7), and `xtask miri` is required
(MEM-17). The `architect` sign-off is a protected-area review a delegated reviewer can give, as for
MEM-06 and MEM-14, so it blocks nothing.

**Why the arena first.** `Arena` is still a fixed `Box<[u8]>` charged to no budget, while cell and
frame arenas already bump through a tagged `VirtualRange`, which cannot give pages back (MEM-06's
notes left that to MEM-07). Nothing outside the crate uses `Arena` or `Pool`.

## MEM-07 replacement text (build now, one PR)

```markdown
### MEM-07 Virtual-backed `Arena` and decommit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | MEM-06 | todo |

**Goal.** An `Arena` reserves address space once, commits pages as it fills and charges its tag, as
frame and cell arenas do; any virtual range can give pages back; a frame arena trims itself after a
spike. Split by `reviews/mem07-ruling.md`; the rest of v2 is MEM-22 to MEM-26.

**Read first.** Module spec Frame allocator, What to build 5 and 8, invariants 1 to 7; `src/virtual.rs`
(all, with `sys` and `REFUSE_COMMITS`); `src/arena.rs` (`Backing`, canaries); MEM-11's and MEM-14's `Built`.

**Change.** `euc_memory` only (`src/virtual.rs`, `src/arena.rs`, `src/lib.rs`, new `tests/bench_arena.rs`);
no new crate (`libc`; `windows-sys`'s `Win32_System_Memory`, already on). Docs: the spec's
Implementation status and Still to do, the `progress.md` row, Where the code stands.

**API.**
    impl VirtualRange {
        /// Gives back committed pages above max(bytes, used), rounded up to a page; returns the
        /// bytes given back and releases their charge. A whole-block (web) range gives back 0.
        pub fn decommit_to(&mut self, bytes: usize) -> usize; }
    impl Arena { pub fn virtual_backed(reserve: usize, tag: MemTag) -> Result<Self, MemoryError>;
        pub fn trim(&mut self, keep_bytes: usize) -> usize; // fixed buffer: 0
        pub fn committed_bytes(&self) -> usize; pub fn reserved_bytes(&self) -> usize; }
    pub const TRIM_INTERVAL_FRAMES: u32 = 600;
    impl FrameArena { pub fn trim(&mut self, keep_bytes: usize) -> usize;
        pub fn set_trim_interval(&mut self, frames: u32); /* 0 never trims */ }

**Steps.**
1. `sys::decommit`. Unix: `mmap` with `MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS | NORESERVE` and
   `PROT_NONE` over the span, which frees pages on Linux and macOS alike (`MADV_DONTNEED` is only
   advisory on macOS). Windows: `VirtualFree(MEM_DECOMMIT)`. Miri heap backend: zero the span.
   Whole blocks: none. Decommit cuts only from the top, so a range stays two mappings, and a page
   committed again reads zero.
2. `Arena` takes `FrameArena`'s `Backing` (fixed or virtual, canaries on both), and `FrameArena`
   becomes an `Arena` plus its generation and trim state: one bump core. `alloc` keeps `&self`, with
   no lock and no atomic on its fast path.
3. `begin_frame` adds the frame's used bytes to a fixed 64-bucket log2 histogram (no allocation).
   Every interval it trims to the 95th-percentile bucket's upper bound, rounded up to the commit
   step, and clears the histogram.

**Tests.** `virtual.rs`: `decommit_gives_pages_back_and_returns_the_charge`,
`decommit_never_goes_below_used`, `a_decommitted_page_commits_again_zeroed`,
`a_refused_recommit_after_decommit_returns_the_charge` (`REFUSE_COMMITS`),
`a_whole_block_range_decommits_nothing` (`--cfg euc_web_memory`). `arena.rs`:
`virtual_arena_commits_as_it_grows_and_charges_its_tag`, `virtual_arena_errors_past_its_reserve_and_budget`
(invariant 4), `virtual_arena_reset_keeps_pages_and_trim_gives_them_back`,
`virtual_arena_catches_an_overrun_with_its_canary`, `fixed_arena_trims_nothing`,
`frame_arena_trims_to_its_95th_percentile_after_a_spike` (599 frames of 1 MiB, one of 32 MiB, no
clock), `a_zero_trim_interval_never_trims`. MEM-14's `moved` tests still pass. Every new test runs
under Miri, except any reserve over 1 MiB.

**Benches.** Ignored release benches in `tests/bench_arena.rs`, in the style of `euc_kernel`'s
`bench_pool`, for the existing rows `bench_frame_alloc` (64 B; 2 ns target, 4 ns limit) and
`bench_frame_reset` (1 µs, limit 5 µs), on a virtual frame arena and on a virtual `Arena`. Record the
printed numbers in Built. Do not write `verify/baselines` samples (qa-lead).

**Settings.** None change; `mem.decommit_interval_frames` and `mem.frame_arena_reserve_mb` stay
without `live` (no engine code builds a frame arena from settings). `TRIM_INTERVAL_FRAMES` is its default.

**Done when.** `cargo test -p euc_memory`, native and with `RUSTFLAGS="--cfg euc_web_memory"`; `cargo
run -p xtask -- miri` with the pinned nightly; `xtask wasm-test`; `xtask check-settings`; benches run
once; `cargo run -p xtask -- ci`.

**Review.** Every `unsafe` line in `sys::decommit` and the merged backing; decommit never below
`used`; the charge released only after the OS call succeeds; a refused decommit gives nothing back
and never aborts; module rule 2 on `alloc`.

Still open:
- Person check: protected-area sign-off for `euc_memory` (`architect`, or a delegated reviewer).
- Person check: `cargo test -p euc_memory` on Windows (`MEM_DECOMMIT`); may be carried to VER-23.
```

## MEM-22 Magazine pools (P5, L, depends on MEM-07, todo)

**Goal.** A pool any thread can use, with stable addresses (spec, Pools and slabs): 16 KiB pages of
64 slots from a tagged `VirtualRange`, magazines of 32 slots, and a depot behind a short spin lock
(64 spins, then yield, as the leak table does). A new type: `Pool<T>` keeps its API while its naming
question is open. The thread cache is a value the caller holds, one per worker, not a hidden
thread-local: Rust has none per instance, and a value makes ownership plain.
**API.** `MagazinePool<T>` (`Sync` for `T: Send`): `new(tag, max_objects) -> Result`, `cache(&self)
-> PoolCache<'_, T>`, `len`, `committed_bytes`. `PoolCache` (`!Send`; drop flushes to the depot):
`acquire(&mut self, T) -> Result<PoolBox<'p, T>, MemoryError>`, `release(&mut self, PoolBox) -> T`.
`PoolBox`: `Deref`/`DerefMut`, `Send` for `T: Send`; dropped outside a cache, it goes to the depot.
**Tests** (all under Miri). `a_cache_hit_takes_no_lock` (a `cfg(test)` count of depot locks),
`addresses_are_stable_while_the_pool_grows`, `acquire_past_max_objects_errors`, `pages_charge_the_tag`,
`dropping_a_cache_flushes_its_magazines`, `a_box_dropped_on_another_thread_returns_to_the_depot`,
`matches_a_model_over_seeded_sequences` (a fixed LCG, no new crate). Loom:
`loom_two_caches_exchange_magazines_through_the_depot`, `loom_a_drop_races_a_refill`, with
`[target.'cfg(loom)'.dependencies] loom` (a workspace crate) and `xtask loom` and `loom_required_by`
taking the crate's paths (xtask only; `pre-merge.ron` already has the step).
**Benches.** `bench_pool` (5 ns, limit 10) and `bench_pool_refill` (150 ns, limit 400); print, write
no samples. No settings. Person checks as MEM-07.

## MEM-23 Measure small-object tag misattribution (P5, S, depends on MEM-01, todo)

A block under 64 KiB is charged at its free to the freeing thread's tag; the spec moves to v2
segments only past 5%. `--cfg euc_exact_tags` makes `LARGE_ALLOCATION` 0, so every block carries the
header (the only change to `global.rs`). An ignored test in a crate above memory,
`small_object_tag_error_under_a_streaming_workload`, installs `EucAllocator` and runs one workload
normal and exact: a headless session over a generated world (no game content), about 2,000 frames
streaming cells on the job pool, jobs charged to their tags (KERN-37). The measure is the sum over
tags of |normal − exact| ÷ total live at fixed frames; it asserts only that the all-tag totals match.
**Done when** the figure is in Built and the spec's Implementation status (at 5% or less, MEM-24
becomes `blocked: no trigger (MEM-23 measured <x>%)`), and `xtask miri` and `xtask ci` pass.

## MEM-24 Per-tag small-object segments, unforked (P5, L, depends on MEM-23, todo)

Exact small-block tags without a header (MEMORY-D3) on mimalloc as it is. `libmimalloc-sys`'s
`extended` feature (0.1.49) adds `cty`, new to the lock file, MIT OR Apache-2.0, which `deny.toml`
allows; the PR states it. One reserved span splits into an exclusive mimalloc arena per tag
(`mi_manage_os_memory_ex`); per-thread heaps per tag are made lazily (`mi_heap_new_in_arena`) under
the allocator's `busy` guard; a free finds its tag from (address − base) ÷ span. **Tests first:** a
full exclusive arena never falls back to the OS; abandoned segments stay in their arena; making a
heap never recurses into `EucAllocator`; the global total counts each byte once. If any fails, stop.
Then `free_charges_allocating_tag_across_threads` for small blocks, the property model, and
`bench_global_small`, `bench_tag_overhead`, `bench_global_mt`. Person checks: protected-area
sign-off; Windows and macOS runs.

## MEM-25 Per-tag segments in a mimalloc fork (P5, XL, depends on MEM-24, `blocked: decision (a person reads the fork line by line)`)

Only if MEM-24 shows the unforked API cannot give exact tags. A person decides whether to carry a
fork (the spec lists its maintenance as a risk) and where it lives, and reads every line of the C
patch (task slicing step 8, Human review required). A delegated agent review does not meet this.

## MEM-26 Console page providers (P5, M, depends on MEM-07, `blocked: needs a person with a console platform agreement and a private repository`)

Each console's `sys` backend (reserve, commit, decommit, release, page size, large pages) and its
mimalloc patches live in the private repository. Once one exists, this repository gets only a public
hook, `pub unsafe trait PageProvider` and `install_page_provider(&'static dyn PageProvider)` (before
the first reserve), tested with a heap-backed provider. No console SDK names or headers ever go here.

## Other edits in the same change

- The MEM-07 PR's first commit writes the split into `docs/game-engine/build/core/memory.md` (MEM-07's
  new text; MEM-22 to MEM-26 from above). `cargo run -p xtask -- check-plan` stays green.
- MEM-08 depends on MEM-07 and MEM-22: compacting long-lived pools needs the pools.
- Not filed: large pages (`mem.large_pages`), left for P5's next expansion; reusing cell mappings
  (MEM-06's other note), since an unmap costs two system calls and no trace shows it. File each when
  a trace does.

## Must-nots

- Do not mark any Open section Decided: not Risks and open questions, and not the two docs questions
  from `reviews/mem01-04-protected-review.md` (the API names, `Pool::acquire(&mut self)` among them;
  hysteresis of 3% for 60 frames against 5% at once). Do not change MEMORY-D1 or MEMORY-D3.
- The implementer sets `doing`, then `review`, never `done`; a person or the delegated sweep marks it done.
- No new crate in MEM-07, MEM-22 or MEM-23; no fork or vendored mimalloc; no `bumpalo` or `slab`.
- No setting made `live` that the engine does not read; no `verify/baselines` samples or targets changed.
- No edit to the text of MEM-06 or any other done WP; `EucAllocator` installed in no more binaries.
