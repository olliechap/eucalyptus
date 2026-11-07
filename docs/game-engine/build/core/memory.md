# Memory build spec (`euc_memory`)

| | |
|---|---|
| Module spec | [core/memory.md](../../modules/core/memory.md) |
| Crates | `euc_memory` (L0, protected area: owner `architect`) |
| Level now | v1 partial |
| Next level | v1 complete (M1), per-subsystem budgets and per-cell arenas (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` with `global.rs`, `arena.rs`, `pool.rs`, `budget.rs` (MEM-01 split it) and `virtual.rs`: `EucAllocator`,
  the tagged global allocator over mimalloc (MEM-01), `Arena` (fixed capacity, `alloc(&self)`, aligns the
  address), `Pool`/`PoolHandle`, `FrameArena`, tagged budgets (`MemTag`, `MemoryBudget`,
  `BudgetReport`, `TagReport`) that work before `MemorySystem::init`, `PressureLevel`, and
  `CountingAllocator`, an opt-in `GlobalAlloc` this crate does not install, and `AlignedBlock` (MEM-02).
- `src/virtual.rs`: `VirtualRange` (reserve once, commit as it grows, charged to a tag) and
  `FrameArena::virtual_backed` (MEM-03).
- Pressure with hysteresis, subscribers, a report of every tag and pool guards (MEM-04).
- `src/leak.rs`: `LeakTracker`, sampled call sites in a fixed live-set table, marks and diffs;
  `EucAllocator` feeds it behind the `leak-sampling` feature (MEM-05, review). Diagnostics' JSON
  adapters and its `mem_*` surface (`MemorySurface`, behind diagnostics' `tools` feature) serve
  it; `euc_engine_mcp` registers the surface.
- **Missing:** naming leak sites, `no_alloc_scope!`, the staging ledger, pressure history,
  `mem.simulate_pressure`. Settings: 10 keys, none live (`mem.leak_sample_rate` is read through
  the cvar and the tool, but it is session scope).
- `euc_memory` is a protected area (`agents/protected-areas.ron`): changes need the `architect` role's
  approval, so every WP here needs a person's review as well as Claude's. Under Ollie's delegation, a
  delegated reviewer's protected-area review can give that approval. Each WP records whether it has
  one: an open approval is a `Person check:` in its `Still open:` list.
- Two docs questions from the delegated protected-area review
  (`reviews/mem01-04-protected-review.md`) wait on a person and are not decided: whether the module
  spec's Public API sketch takes the built names (`EucAllocator` and `with_tag`,
  `PressureLevel::Ok`, `MemoryError::{OutOfMemory, BadHandle, BadLayout}`, `Pool::acquire(&mut self)
  -> Result`, `VirtualRange::commit_to`) or the code is renamed; and whether pressure falls back
  with the spec's 3% below the threshold for 60 frames or the built 5%, applied at once.

## Work packages

### MEM-01 Tagged global allocator over a mimalloc-class backend

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** Games and tools can install one global allocator that charges every allocation to the
current `MemTag` and frees it against the tag that made it, on a fast backend.

**Read first.** Module spec [Global allocator](../../modules/core/memory.md#how-it-works) and task
slicing step 2; invariants 1 and 5; `CountingAllocator` in `src/lib.rs`.

**Change.** `src/lib.rs` split into `src/global.rs`, `src/arena.rs`, `src/pool.rs`, `src/budget.rs` (no
file over 800 lines); new workspace dependency `mimalloc` (MIT) with `default-features = false`.

**API.**

```rust
pub struct EucAllocator; // unsafe impl GlobalAlloc; small allocations untagged-by-header, tagged by thread counters
impl EucAllocator { pub const fn new() -> Self; }
pub fn with_tag<R>(tag: MemTag, f: impl FnOnce() -> R) -> R; // sets the thread's current tag
pub fn current_tag() -> MemTag;
```

**Steps.** Allocations ≥ 64 KiB carry a 16-byte header with their tag so a free on another thread
charges the right tag; smaller ones are counted per thread and flushed. Accounting never allocates.

**Tests.** `free_charges_allocating_tag_across_threads`, `large_allocation_header_round_trip`,
`with_tag_nests_and_restores`, an allocation-recursion guard test.

**Settings.** None live yet. **Done when.** `cargo test -p euc_memory`; `cargo build --workspace`;
`cargo run -p xtask -- ci`; `cargo deny check licenses` if installed.

**Review.** Claude reads every `unsafe` line; the architect approves. The crate still depends on no
engine crate.

**Protected-area review.** Signed off with follow-ups by delegated review, 2026-10-30,
`reviews/mem01-04-protected-review.md` (PR #62; follow-up MEM-10 for the Miri job and the boundary
tests).

### MEM-02 Aligned allocation for engine crates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** Other crates (ECS chunks first) can allocate tagged, over-aligned blocks.

**API.**

```rust
pub struct AlignedBlock { /* ptr, layout, tag; frees on drop */ }
impl AlignedBlock {
    pub fn new_zeroed(size: usize, align: usize, tag: MemTag) -> Result<Self, MemoryError>;
    pub fn as_ptr(&self) -> *mut u8; pub fn len(&self) -> usize;
}
```

**Tests.** `aligned_block_alignment_64_and_4096`, `aligned_block_charges_tag`,
`zero_size_rejected`.

**Done when.** `cargo test -p euc_memory`; `cargo run -p xtask -- ci`.

**Review.** `Send` and `Sync` impls justified in `// SAFETY:` comments.

**Protected-area review.** Signed off by delegated review, 2026-10-30,
`reviews/mem01-04-protected-review.md` (`AlignedBlock`, PR #46, commit `422ff003`).

### MEM-03 Virtual-memory frame arenas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MEM-02 | review |

**Goal.** `FrameArena` reserves address space once and commits pages as it grows, so a frame never
copies or reallocates.

**Read first.** Module spec `VirtualRange` and task slicing step 3.

**Change.** New `src/virtual.rs` using `windows-sys` (MIT or Apache-2.0) on Windows and `libc`
(MIT or Apache-2.0) elsewhere, both as workspace dependencies scoped by `target.cfg`.

**API.**

```rust
pub struct VirtualRange { /* reserve, commit, decommit */ }
impl VirtualRange {
    pub fn reserve(bytes: usize) -> Result<Self, MemoryError>;
    pub fn commit_to(&mut self, bytes: usize) -> Result<(), MemoryError>;
    pub fn reset(&mut self); // keep commit, rewind
}
```

`FrameArena` gains `FrameArena::virtual_backed(reserve: usize, tag: MemTag)`.

**Tests.** `reserve_large_commit_small` (reserve 1 GiB, commit 64 KiB, write to every committed
page), `commit_past_reserve_errors`, `frame_arena_reset_reuses_pages`.

**Done when.** Tests pass on Linux here and on Windows on Ollie's machine (say which in the PR);
`cargo run -p xtask -- ci`.

**Review.** Errors, never aborts, at the reserve limit (invariant 4).

Still open:
- Person check: on Ollie's Windows machine, `cargo test -p euc_memory` passes, including
  `reserve_large_commit_small`, `commit_past_reserve_errors` and `frame_arena_reset_reuses_pages`.
  That runs the `VirtualAlloc`/`VirtualFree` path in `src/virtual.rs`, which today only type-checks.
  Record the machine and the result here, as Done when asks.

**Protected-area review.** Signed off with follow-ups by delegated review, 2026-10-30,
`reviews/mem01-04-protected-review.md` (PR #63, `src/virtual.rs` Unix and Windows paths read;
follow-up MEM-11). The Windows run check above stays open.

### MEM-04 Pressure, budget reports and guards

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MEM-01 | review |

**Goal.** Budgets turn into `PressureLevel`s that subsystems can poll and subscribe to, reports list
every tag, and debug guards catch overruns and use-after-free in pools.

**Read first.** Module spec task slicing steps 5 and 6; `memory.settings.ron`.

**API.**

```rust
impl MemorySystem {
    pub fn pressure(&self) -> PressureLevel;
    pub fn on_pressure(&self, f: Box<dyn Fn(PressureLevel) + Send + Sync>);
    pub fn report(&self) -> AllocReport;
}
```

**Tests.** `pressure_rises_and_falls_with_hysteresis`, `report_lists_every_tag`,
`pool_guard_detects_double_free` (debug builds).

**Settings.** The pressure threshold keys become `live: true` when `MemorySystem::init` reads them.

**Done when.** `cargo test -p euc_memory`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Callbacks never run while a memory lock is held.

**Protected-area review.** Signed off with follow-ups by delegated review, 2026-10-30,
`reviews/mem01-04-protected-review.md` (PR #65; follow-up MEM-09 must land before the first pressure
subscriber and before MEM-06).

### MEM-05 Leak sampling and the memory agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MEM-04, DIAG-03 | review |

**Goal.** One in N allocations records a short callsite so leaks can be diffed, and agents read
reports through `mem.*` tools via diagnostics' adapter.

**Tests.** `leak_sampler_reports_unfreed_sample`, `sample_rate_zero_records_nothing`.

**Settings.** `mem.leak_sample_rate` live when read.

**Done when.** `cargo test -p euc_memory -p euc_diagnostics`; `cargo run -p xtask -- ci`.

**Review.** Sampling off costs one branch per allocation.

**Protected-area review.** PR #99 was ratified with follow-up under Ollie's delegation, in the
project's M0/M1 protected-file review of 2026-10-23 (`reviews/m0-m1-protected-review.md`, item 4).
Under the delegation that is the `architect` approval for PR #99. Its follow-ups 2 to 4 landed in
PRs #109, #111 and #114: the free path that skips the lock, the 75% fill limit, `clear` at rate 0,
the yield after 64 spins and the plugin-reload test (`tests/leak_reload.rs`, which answers the
review's loader-lock question); the `leak-sampling` feature; and the move of the `mem_*` tools to
diagnostics. The ratification covers #114's one `layers.ron` edge, which follow-up 4 prescribed.
Those three PRs were signed off by delegated review on 2026-10-30,
`reviews/mem01-04-protected-review.md` (#109 and #111 with follow-ups MEM-12 and a build-ops ship
feature-graph check, BUILD-16; #114 as is).

### MEM-09 Pressure correctness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | MEM-04 | review |

**Scope.** Make a tag's Hard pressure reachable: today `try_reserve` keeps `reserved <= hard`, so
Hard never fires; treat `used >= hard`, or a refused reservation, as Hard, settle on the refusal
path, and report `over_hard` by the same rule. Deliver levels in order (a delivery mutex that is
never the state lock, with the level read under it, or sequence numbers that drop stale levels),
since two threads can deliver out of order and leave a subscriber on the wrong level.
`MemorySystem::init` replaces budgets and keeps live reservations instead of zeroing them; tests
that relied on the clearing release what they reserve or use a `cfg(test)` reset. Callbacks run
under `catch_unwind`, or a panicking callback aborts, since `release` runs from drops. Tests for all
four, starting from the review's probes. This lands before the first `on_pressure` subscriber or
`MemorySystem::init` caller outside tests, and before MEM-06.

**Spec.** Module spec What to build 9, MEMORY-D6 and the PressureScope note;
`reviews/mem01-04-protected-review.md`, MEM-04 defects 1 to 4 (follow-up F1).

**Built (review).** As scoped. Delivery is a `DELIVERY` mutex, never held with the state lock or
while a callback runs, holding the newest undelivered change by sequence number: the first thread
in delivers in a loop and picks up changes others or its callbacks leave, so a callback may still
reserve and release. A change older than the last delivered, or one that coalesced back to the
level last heard, is dropped. `init` keeps reservations and forgets refusals. Tests:
`reaching_the_hard_budget_is_hard`, `a_refusal_reaches_subscribers`, `init_keeps_live_reservations`,
`a_panicking_subscriber_is_skipped` and `changes_arrive_in_order_and_end_on_the_newest` (four
threads, each crossing Soft and together Critical); `budgets_report_soft_and_hard_pressure` now
expects the refusal to read Hard, and the budget tests that leaned on `init` clearing release what
they reserve (the arena and virtual tests already did).

After review (reviews/m1-batch-pr350-review.md): a change dropped for being back at the level last
heard still records its sequence number, so an older change in flight cannot follow it
(`a_coalesced_change_still_drops_an_older_one_in_flight`, deterministic); a request larger than
the tag's whole hard budget does not latch (`a_request_past_the_whole_budget_is_not_pressure`);
`try_reserve_quiet` is the crate-private reservation that changes nothing on refusal
(`a_quiet_refusal_changes_nothing`). `on_pressure` documents that levels are coalesced, that a
callback can run inside a `Drop` and once after `unsubscribe`. The refusal latch (Hard until the
tag next reserves or releases) decays at frame-driven evaluation once MEM-06 brings it, and becomes
per tag with `PressureScope`.

### MEM-10 Allocator verification

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | MEM-01 | review |

**Scope.** A Miri job: under `cfg(miri)` the allocator's backend becomes `System`, and `xtask ci`
runs `cargo +nightly miri test -p euc_memory --lib` when Miri is installed, skipping the `virtual`
and `virtual_backed` arena tests (Miri has no `mmap` with `PROT_NONE`), with the nightly pinned in
one place. It is the only check that caught a header-offset mutant. Add the boundary test for plain
`alloc` at exactly `LARGE_ALLOCATION`, a stale-release-after-reuse pool test and the `AlignedBlock`
allocation-failure test (`1 << 62`). Replace the `debug_assert` in `dealloc` with a non-allocating
abort. Decide who calls `flush_thread_counters` at thread exit (kernel workers), or document the
drift. Update the module spec's line that Miri cannot run.

**Spec.** Module spec invariants 1 and 5 and Testing; `reviews/mem01-04-protected-review.md`, MEM-01
named fixes and the surviving mutants (follow-up F2).

**Built (review).** As scoped. The nightly is `MIRI_TOOLCHAIN` in `xtask/src/main.rs`
(`nightly-2026-11-01`); `xtask miri` runs it through `rustup run`, and the `miri` step in
`ci/pre-merge.ron` calls it. Under Miri 27 tests pass and 3 are ignored, in about four minutes.
`header_tag` aborts in debug builds on a bad magic. The kernel's job workers call
`flush_thread_counters` as they exit, which is a one-line change in `euc_kernel`; other threads keep
the documented drift. New tests: `plain_alloc_at_the_threshold_carries_a_header`,
`a_stale_release_after_reuse_keeps_the_new_value` and
`aligned_block_returns_the_charge_when_the_allocation_fails` (ignored under Miri, which reports an
allocation of `1 << 62` as resource exhaustion).

After review: `xtask ci` records the step as skipped when that Miri is not installed, and fails it
instead when the change since `--base` touches `engine/crates/core/euc_memory/` or the
`MIRI_TOOLCHAIN` line, as does `xtask miri` run alone. `dealloc`'s `unreachable!` is an abort too;
the `1 << 62` test is gated on 64-bit; `global.rs` notes that a target without native TLS would
recurse.

### MEM-11 VirtualRange commit fallback and tests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | MEM-03 | review |

**Scope.** When the step commit (`committed + 64 KiB`) is refused, retry at the needed size rounded
to a page and name it in the error, so an allocation that fits the budget is not refused. Add a
page-rounding test, an unmap-on-drop test (reserve and drop a large range many times) and a
`cfg(test)` hook in `sys` that refuses the next commit, so a test sees the charge returned. Document
that a Linux commit is advisory under heuristic overcommit.

**Spec.** Module spec `VirtualRange` and invariant 4; `reviews/mem01-04-protected-review.md`, MEM-03
named fixes (follow-up F3).

**Built (review).** As scoped. `grow_to` tries the step and, when the budget or the OS refuses
it, commits `needed` rounded to a page; both errors name `needed`. The test hook is a
thread-local count of commits to refuse, in front of `sys::commit`, so parallel tests do not
see each other's. Tests: `a_step_past_the_budget_falls_back_to_what_is_needed` (the review's
100 KiB probe now commits 68 KiB), `commits_are_whole_pages`, `dropping_a_range_unmaps_it`
(1 TiB reserved and dropped 256 times) and `a_refused_commit_returns_the_charge`, which also
sees a refused step fall back. The module doc and the spec say a Linux commit is advisory.

After review: the speculative step reserves with `try_reserve_quiet`, so a refusal that falls back
is not pressure; only a refusal of what is needed latches Hard, which the fallback test now checks
through a subscriber. `dropping_a_range_unmaps_it` is gated on 64-bit, and `OutOfMemory`'s doc names
both meanings of `needed`.

### MEM-12 Leak sampler hardening

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | MEM-05 | review |

**Scope.** Remove a sampled block's sample before the backend realloc and reinsert it at the new
address (or the old one on failure), with a test that reallocs a sampled block, so another thread
handed the old address cannot have its sample moved. The reload test asserts that at least one
`dlopen` loaded a library not already mapped, or uses a small `cdylib` fixture. Derive the `home()`
shift from `LEAK_CAPACITY`. Release the spin lock in a guard's `Drop`. Smaller points from the
review: a sample inserted after `set_sample_rate(0)` cleared the table, the `skip` comment, and
`_Unwind_GetIP` on 32-bit ARM EHABI.

**Spec.** Module spec Leak and fragmentation tracking; `reviews/mem01-04-protected-review.md`, #109
named fixes (follow-up F4). Tools builds only.

**Built (review).** As scoped. `leak::begin_move` and `end_move` replace `on_move`, around both
realloc paths that keep a block; the crossing path already frees and samples afresh. The stub
has the same pair, empty. `tests/leak_realloc.rs` (`a_resized_sample_follows_its_block`) grows a
sampled small and large block, checks each sample has its new size and that the frees at the new
addresses remove them; the mutant that reinserts at the old address fails it. The reload test
picks system libraries `RTLD_NOLOAD` says are not mapped (libz, libresolv, libutil, libanl,
libcrypt) and asserts at least one load was real. `home()` takes its shift from
`LEAK_CAPACITY.trailing_zeros()` with a compile-time power-of-two check; the lock is released by
a guard's `Drop`; an insert with the rate at 0, read under the lock, is dropped; the `skip`
comment names three frames. On 32-bit ARM outside Apple `capture` is the empty walk. That
target's build is not checked here, because mimalloc's C build needs a cross compiler.

### MEM-06 Per-subsystem budgets and per-cell arenas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MEM-03, MEM-04, MEM-09 | todo |

**Scope.** The refusal latch MEM-09 added (Hard until the tag next reserves or releases) decays at
frame-driven pressure evaluation, and becomes per tag with `PressureScope`; consider delivering
callbacks at a frame boundary before io-streaming subscribes (reviews/m1-batch-pr350-review.md, N2).
Budget profiles per subsystem loaded from settings; arenas per streamed world cell that
are released in one call when the cell unloads; reports by cell for the streaming visualiser.

**Spec.** [Evolution path](../../modules/core/memory.md#evolution-path) v2; world partition's cell lifecycle.

### MEM-07 v2 in-house allocators

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | MEM-06 | todo |

**Scope.** In-house virtual bump allocator for `Arena`, magazine pools, a per-tag segment fork of the
backend (human-reviewed line by line), console page providers in private repositories.

**Spec.** Task slicing steps 8 and 9.

### MEM-08 v3 predictive pressure

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | MEM-07 | todo |

**Scope.** Pressure fed by streaming forecasts, per-crate allocation budgets enforced by `xtask ci`,
one CPU and GPU budget view on unified-memory hardware, compaction for long-lived server pools.

**Spec.** [Evolution path](../../modules/core/memory.md#evolution-path) v3.

## Module rules for implementers

1. A free charges the tag that made the allocation, whatever thread or current tag.
2. Hot-path allocators take no locks and no atomics on the fast path.
3. Frame memory lives until its frame retires and no longer.
4. Budget-aware APIs return errors at hard limits; they never abort.
5. The global allocator never allocates while allocating.
6. `euc_memory` depends on no other engine crate.
