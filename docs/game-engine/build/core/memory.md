# Memory build spec (`euc_memory`)

| | |
|---|---|
| Module spec | [core/memory.md](../../modules/core/memory.md) |
| Crates | `euc_memory` (L0, protected area: owner `architect`) |
| Level now | v1 partial |
| Next level | v1 complete (M1), per-cell arenas and scoped pressure, then per-subsystem budget profiles (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` with `global.rs`, `arena.rs`, `pool.rs`, `budget.rs` (MEM-01 split it) and `virtual.rs`: `EucAllocator`,
  the tagged global allocator over mimalloc (MEM-01), `Arena` (a fixed buffer or, since MEM-07, a tagged
  virtual range; `alloc(&self)`, aligns the address), `Pool`/`PoolHandle`, `FrameArena` (an `Arena`
  plus its frame state), tagged budgets (`MemTag`, `MemoryBudget`,
  `BudgetReport`, `TagReport`) that work before `MemorySystem::init`, `PressureLevel`, and
  `CountingAllocator`, an opt-in `GlobalAlloc` this crate does not install, and `AlignedBlock` (MEM-02).
- `src/segments.rs`: a span of address space per tag for small blocks, over exclusive mimalloc
  arenas, so a free charges the tag that made the block (MEM-24, review).
- `src/virtual.rs`: `VirtualRange` (reserve once, commit as it grows, charged to a tag) and
  `FrameArena::virtual_backed` (MEM-03); `VirtualRange::decommit_to` gives pages back from the
  top, `Arena::virtual_backed` bumps through a tagged range as frame arenas do, `Arena::trim`
  gives pages back, and a frame arena trims itself to its 95th percentile every 600 frames
  (MEM-07, done).
- Pressure with hysteresis, subscribers, a report of every tag and pool guards (MEM-04).
- `src/leak.rs`: `LeakTracker`, sampled call sites in a fixed live-set table, marks and diffs;
  `EucAllocator` feeds it behind the `leak-sampling` feature (MEM-05, done). Diagnostics' JSON
  adapters and its `mem_*` surface (`MemorySurface`, behind diagnostics' `tools` feature) serve
  it; `euc_engine_mcp` registers the surface.
- `src/cells.rs`: `CellArena` and `CellArenas`, an arena per streamed world cell released in one
  call, with a report by cell. `budget.rs`: a level per scope (`PressureScope`),
  `MemorySystem::end_frame`, refusals that decay, `on_frame_pressure` (MEM-06, review).
- `src/tags.rs`, `src/profile.rs`: the fixed tags and the dynamic tag registry, budgets over a
  tag's subtree, `BudgetProfile` with four built-in profiles, `MemoryConfig` and
  `MemorySystem::configure`, and the `FrameOwner` the game client holds to call `end_frame`
  (MEM-13, done). Diagnostics reads the profile files and settings (`memory_config`). A fifth
  profile, `web`, which `auto` picks on wasm32, and `linear_memory_bytes` (MEM-18, done).
- **Missing:** a server-side caller of `end_frame` (the kernel's tick loop),
  naming leak sites, `no_alloc_scope!`, the staging ledger, pressure history,
  `mem.simulate_pressure`. Settings: 13 keys, 8 live (the profile, the limit, the three
  thresholds, the refusal hold and the two cell arena keys); `mem.leak_sample_rate` is read
  through the cvar and the tool, but it is session scope.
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
| M1 | M | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the MEM-01 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MEM-02 Aligned allocation for engine crates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md` S8 (signed off in `reviews/mem01-04-protected-review.md`), on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MEM-03 Virtual-memory frame arenas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MEM-02 | done |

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
- Person check (Ollie ran it; Decision Maker ruled, 2026-11-22): on a Microsoft Surface Pro, Windows,
  `cargo test -p euc_memory` passes, including `reserve_large_commit_small`,
  `commit_past_reserve_errors` and `frame_arena_reset_reuses_pages`, so the
  `VirtualAlloc`/`VirtualFree` path in `src/virtual.rs` has run (`ci-logs/mem03-windows-surface.log`).
  The source was a zip of main at or after f4452bb1 (euc_memory's last change), not a clone; the
  PowerShell `NativeCommandError` lines in the log are cargo's stderr wrapped by `2>&1`.

**Protected-area review.** Signed off with follow-ups by delegated review, 2026-10-30,
`reviews/mem01-04-protected-review.md` (PR #63, `src/virtual.rs` Unix and Windows paths read;
follow-up MEM-11). The Windows run check above stays open.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): the Decision Maker's ruling on Ollie's Windows run (`reviews/done-sweep/batch23-ruling-a.md` Part 2 held it for that run alone), with `ci-logs/mem03-windows-surface.log` (Microsoft Surface Pro, Windows; 61 tests ok, the three named ones among them; from a zip of main at or after f4452bb1, euc_memory's last change); record `reviews/done-sweep/MEM-03.md`; Linux is covered by `ci-logs/done-sweep/main-ci-24a8b6ca.log` ("ci ok", no skips). Every dependency is `done`.

### MEM-04 Pressure, budget reports and guards

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MEM-01 | done |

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

Not built: arena overrun canaries (module spec, Still to do); MEM-14 builds them
(`reviews/done-sweep/batch4-ruling-a.md` A5).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A5, with the architect's sign-off (delegated, `euc_memory`) for 85660c7b's `arena.rs`, `budget.rs`, `lib.rs` and `pool.rs` as they stand on main (not `global.rs`, `virtual.rs`, `leak.rs` or `cells.rs`, nor MEM-06's `end_frame`), and MEM-14 filed; record `reviews/done-sweep/MEM-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MEM-05 Leak sampling and the memory agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MEM-04, DIAG-03 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-a.md` A3, with the architect's sign-off (delegated) for its `euc_memory` paths and MEM-16 filed; record `reviews/done-sweep/MEM-05.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### MEM-09 Pressure correctness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | MEM-04 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-a.md` A2, with the architect's sign-off (delegated) for MEM-09's `euc_memory` hunks as A2 lists them; record `reviews/done-sweep/MEM-09.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### MEM-10 Allocator verification

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | MEM-01 | done |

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

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-21, recording what `reviews/m1-batch-pr350-review.md` accepted). `cargo test -p euc_memory -p euc_kernel`; `cargo run -p xtask -- miri` passes with Miri on `MIRI_TOOLCHAIN` installed; `cargo run -p xtask -- ci` with its `miri` step run, not skipped. With that Miri missing, ci records the step as skipped, and fails it when the change touches `engine/crates/core/euc_memory/`, `euc_kernel/src` or the `MIRI_TOOLCHAIN` line.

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-a.md` A2, with the architect sign-off (delegated) for MEM-10's `euc_memory` hunks of 063e0e74 and 6b264f1b and the qa-lead sign-off (delegated) for the `engine/ci/pre-merge.ron` `miri` step; the Done when line was added from `reviews/m1-batch-pr350-review.md`:234 to :251; MEM-17 filed; record `reviews/done-sweep/MEM-10.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### MEM-11 VirtualRange commit fallback and tests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | MEM-03 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK): `euc_memory` signed at the recheck of 6b264f1b (`reviews/m1-batch-pr350-review.md` :233 to :251); the fallback in `VirtualRange::grow_to` is unchanged on main; record `reviews/done-sweep/MEM-11.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### MEM-12 Leak sampler hardening

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | MEM-05 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A7, with the `euc_memory` sign-off cited from `reviews/m1-batch-pr350-review.md`:223; record `reviews/done-sweep/MEM-12.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### MEM-06 Per-cell arenas and scoped pressure

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MEM-03, MEM-04, MEM-09 | done |

**Goal.** A streamer keeps each world cell's data in an arena of its own and gives it all back
in one call when the cell unloads, and can list what every cell holds. Pressure has a scope: a
tag over its budget, or refused a reservation, is at pressure by itself, the level is evaluated
once a frame, a refusal stops reading as Hard after a number of frames, and a subscriber can
hear one scope at the frame boundary instead of from inside whichever call changed the level.

This WP was "Per-subsystem budgets and per-cell arenas". It is two reviewable pieces, so the
budget profiles moved to MEM-13: they need the full list of fixed tags, a profile format, a
reader above this crate (memory depends on nothing, so it cannot parse settings) and budget
values a person approves. This WP is the part streaming needs first.

**Read first.** Module spec [Budgets and pressure](../../modules/core/memory.md#budgets-and-pressure),
the Public API sketch (`MemoryPressure`, `PressureScope`), Integration points (world partition)
and the [Evolution path](../../modules/core/memory.md#evolution-path) v1 trigger. MEM-09's and
MEM-11's `Built` paragraphs. `src/budget.rs` (all of it), `src/virtual.rs` (`VirtualRange`,
`grow_to`), `src/arena.rs` (`FrameArena::alloc`). World partition's spec, "Threading and
memory", and `euc_world/src/stream.rs` for the cell states.

**Change.** `euc_memory`: `src/cells.rs` (new), `src/budget.rs`, `src/virtual.rs` (a commit
step a caller picks, and a heap-backed `sys` under `cfg(miri)` so the cell arena's tests run
under Miri), `src/lib.rs` (`MemTag::World`, `MemTag::Streaming`, exports). `euc_world`:
`src/stats.rs` only (the two budget monitors take their tags). `euc_diagnostics`:
`src/adapters.rs` only (a tag's JSON row gains its level). `memory.settings.ron`: three keys,
none live.

**API.**

```rust
// ---------- scoped pressure (budget.rs) ----------
pub enum PressureScope { Global, Tag(MemTag) }
pub struct MemoryPressure { pub level: PressureLevel, pub scope: PressureScope, pub over_by_bytes: u64 }
pub const REFUSAL_HOLD_FRAMES: u32 = 60;

impl MemorySystem {
    /// Frame-driven evaluation: ages refusals, settles the level, tells frame subscribers.
    pub fn end_frame() -> PressureLevel;
    pub fn frame() -> u64;
    pub fn set_refusal_hold_frames(frames: u32);
    pub fn scope_pressure(scope: PressureScope) -> MemoryPressure;
    pub fn on_frame_pressure(scope: PressureScope, f: Box<dyn Fn(MemoryPressure) + Send + Sync>)
        -> SubscriptionId;
}
pub struct TagReport { /* ... */ pub level: PressureLevel }

// ---------- cell arenas (cells.rs) ----------
pub struct CellArenaConfig { pub tag: MemTag, pub reserve_bytes: usize, pub commit_step_bytes: usize }
pub struct CellMemory { pub cell: u64, pub tag: MemTag, pub used_bytes: u64, pub committed_bytes: u64, pub reserved_bytes: u64 }

pub struct CellArena { /* one VirtualRange, charged to the tag */ }
impl CellArena {
    pub fn new(cell: u64, config: &CellArenaConfig) -> Result<Self, MemoryError>;
    pub fn cell(&self) -> u64;
    pub fn tag(&self) -> MemTag;
    pub fn alloc<T>(&self, value: T) -> Result<&mut T, MemoryError>;
    pub fn alloc_slice_copy<T: Copy>(&self, values: &[T]) -> Result<&mut [T], MemoryError>;
    pub fn alloc_layout(&self, layout: Layout) -> Result<NonNull<u8>, MemoryError>;
    pub fn memory(&self) -> CellMemory;
}

pub struct CellArenas { /* arenas by cell id, ascending */ }
impl CellArenas {
    pub fn new(config: CellArenaConfig) -> Self;
    pub fn config(&self) -> &CellArenaConfig;
    pub fn open(&mut self, cell: u64) -> Result<&CellArena, MemoryError>;
    pub fn get(&self, cell: u64) -> Option<&CellArena>;
    pub fn adopt(&mut self, arena: CellArena) -> Result<(), CellArena>;
    pub fn take(&mut self, cell: u64) -> Option<CellArena>;
    pub fn release(&mut self, cell: u64) -> Option<CellMemory>;
    pub fn release_all(&mut self) -> u64;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn committed_bytes(&self) -> u64;
    pub fn report(&self, out: &mut Vec<CellMemory>);
}

impl MemTag { pub const World: MemTag; pub const Streaming: MemTag; }
```

**Steps.**

1. *Levels per scope.* `MemoryState` keeps a level for the platform limit (`Global`) and one
   per budgeted tag, each with its own hysteresis. `MemorySystem::pressure()` and `on_pressure`
   keep their meaning, the worst level of any scope, so nothing that reads them changes. A
   refusal is recorded against its tag with the frame it happened in and the bytes it fell
   short by.
2. *Frame evaluation.* `end_frame` drops refusals that have been heard for the hold
   (`REFUSAL_HOLD_FRAMES`, or `set_refusal_hold_frames`; at least one frame), counts the frame,
   settles, and then, with no memory lock held, calls each frame subscriber whose scope changed
   level since the frame before. A refusal still clears when its tag next reserves or releases,
   as in MEM-09; the hold is what ends one for a tag that then does nothing. Frame subscribers
   run on the thread that ends the frame, never inside a `Drop`, which is what review N2 asked
   to be considered before io-streaming subscribes. A subscriber that calls `end_frame` gets
   the level back and nothing else happens.
3. *`over_by_bytes`.* What the scope would shed to be under its soft threshold (its hard one
   when it has no soft), and at least what a held refusal fell short by; 0 at `Ok`.
4. *Cell arena.* A `CellArena` is one tagged `VirtualRange`: address space reserved once,
   pages committed as the cell fills and charged to the tag, nothing committed until the first
   allocation. Dropping it unmaps the range and returns the charge. It is keyed by a plain
   `u64`, because memory sits below world partition and cannot name `CellId`. Values are never
   dropped, as in `Arena`.
5. *The set.* `CellArenas` owns the arenas of one subsystem under one tag. `release` is the one
   call at unload. `take` and `adopt` let a background job fill a cell's arena off the main
   thread and hand it back. `report` lists every cell ascending by id, into a vector the caller
   keeps, so a per-tick visualiser does not allocate.
6. *Tags.* `MemTag::World` (8) and `MemTag::Streaming` (9), the two tags the spec gives world
   partition and its payload bytes; the rest of the fixed list comes with MEM-13's profiles.
   `StreamingStats::budget_monitors` uses them.

**Tests.** In `budget.rs`: `a_refusal_decays_after_the_hold` (Hard for the hold's frames, then
Ok with no reserve or release), `a_refusal_is_scoped_to_its_tag` (another tag and `Global` stay
Ok while `pressure()` reads Hard), `frame_subscribers_hear_their_scope_at_the_frame_boundary`
(nothing before `end_frame`, one event per change, the other scope's subscriber silent),
`a_frame_subscriber_may_end_the_frame_and_reserve` (re-entry does not deadlock),
`each_tag_has_its_own_hysteresis`, `over_by_bytes_names_what_to_shed`,
`the_report_gives_each_tag_its_level`. In `cells.rs`: `a_cell_is_released_in_one_call` (the
tag's reservation returns to where it was), `cells_do_not_share_memory`,
`an_arena_stops_at_its_reserve`, `a_cell_over_the_tags_budget_is_refused_and_heard`,
`the_report_lists_cells_by_id`, `a_job_can_fill_an_arena_and_hand_it_back` (another thread),
`adopting_a_second_arena_for_a_cell_is_refused`, `the_commit_step_is_the_callers`,
`slices_are_copied_and_aligned`. The cell tests run under Miri.

**Settings.** `mem.pressure_refusal_hold_frames` (60), `mem.cell_arena_reserve_mb` (64) and
`mem.cell_arena_commit_kb` (64), none live: nothing reads memory's settings yet (MEM-13).

**Done when.** `cargo test -p euc_memory -p euc_world -p euc_diagnostics`;
`cargo run -p xtask -- miri`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Claude reads every `unsafe` line in `cells.rs` and the `cfg(miri)` `sys`. No lock
or atomic on the arena's allocation path until it commits (module rule 2). Frame subscribers
are called with no memory lock held. `pressure()`, `on_pressure` and every MEM-09 test are
unchanged. The architect approves (protected area).

**Built (review).** As scoped. Provisional on: MEM-03 (`review`).

- *Why the split.* Budget profiles need the fixed tag list, a profile format, a reader above
  this crate and values a person approves; none of it is needed to give a cell an arena or to
  scope pressure. MEM-13 holds it, with the settings reads and the frame owner's call.
- *Scopes keep the old readings.* `pressure()` and `on_pressure` are the worst level of any
  scope, so every MEM-09 test passes unchanged and diagnostics' `mem_pressure` means what it
  did. What changed underneath: each budgeted tag has its own hysteresis, so a tag sitting in
  its soft margin no longer holds the level up after another tag fell (the old single level
  did that). `init` keeps the first budget of a tag listed twice, which is the budget
  `try_reserve` already enforced.
- *The latch.* A refusal still clears when its tag next reserves or releases (MEM-09's rule),
  and now also after `REFUSAL_HOLD_FRAMES` (60) frame evaluations, the frame count the module
  spec gives for a level to clear. The hold is at least one frame, so a frame subscriber always
  hears a refusal. With no caller of `end_frame` the behaviour is exactly MEM-09's.
- *Frame delivery is a second way to subscribe, not a replacement.* `on_frame_pressure` takes a
  scope and is called from `end_frame` on the thread that ends the frame: no callback inside a
  `Drop`, no coalescing races, one call per scope per frame. `on_pressure` is left as it was
  for tools that want the change at once. Review N2 asked for this to be considered before
  io-streaming subscribes; io-streaming should use `on_frame_pressure`. The file
  `reviews/m1-batch-pr350-review.md` is not in this repository, so N2 was read from MEM-09's
  `Built` paragraph and this WP's outline.
- *No process-wide list of cells.* A `CellArenas` belongs to the subsystem that fills it, and
  `report` reads it without a lock or an atomic, which keeps module rule 2 on the allocation
  path. A view that wants memory by tag per cell asks each owner and merges the rows by cell
  id. A process-wide ledger would have put an atomic or a lock on every allocation, or gone
  stale.
- *Reserve, do not pool.* Each arena is its own mapping, unmapped on release. That is two
  system calls per cell load and unload and at most two mappings per cell; reusing ranges
  across cells needs decommit, which `VirtualRange` does not have yet (MEM-07).
- *The commit step is the caller's.* 64 KiB a cell is 256 MiB across 4,096 nearly empty cells,
  so a set picks its step, down to a page.
- *Miri.* `VirtualRange`'s `sys` is a zeroed heap block under `cfg(miri)`, so the nine cell
  tests and their `unsafe` run under Miri. The older virtual tests stay native only: they
  reserve up to 1 TiB or need the fault.
- `budget.rs`'s tests moved to `src/budget_tests.rs` to keep both files under 800 lines.
- Outside `euc_memory`: `StreamingStats::budget_monitors` tags resident cells `World` and bytes
  in flight `Streaming`, and a tag's JSON row has its `level`.

Checks: `cargo test -p euc_memory -p euc_world -p euc_diagnostics`, `xtask miri` on the pinned
nightly (installed for this run) and `xtask ci --allow-missing deny`.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): done and approved, reviews/done-sweep/batch27-ruling-B.md A3 (`reviews/done-sweep/retro-MEM-06.md`). Protected-area review of `euc_memory` by the `architect` role or a delegated
  reviewer: every `unsafe` line in `src/cells.rs`, the `cfg(miri)` `sys` in `src/virtual.rs`
  and the lock order in `end_frame` (`FRAME`, then the state lock, released before any
  callback; `DELIVERY` and the subscriber lock are never held with either).
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch27-ruling-B.md P-MEM-06b. `cargo test -p euc_memory` on a Windows machine. The cell arena runs on
  `VirtualAlloc` there, which has only been type-checked (MEM-03's open check).
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-B.md P-MEM-06c (deny ran in the ci at 1d9f28ee). `cargo deny check` was not run here; no dependency changed.
- Nothing calls `MemorySystem::end_frame` yet, so in the engine a refusal still clears only by
  MEM-09's rule. MEM-13 decides who owns the process frame (several kernels can run in one
  process, and a server steps ticks, not frames).
- No engine crate keeps data in a cell arena yet: WPART-22.
- The three settings are not live (MEM-13).
- Diagnostics has no gauge for `World` or `Streaming` (`TAG_GAUGES` lists eight tags), and no
  tool lists cells; the rows are the owner's to publish (the `world_*` surface, WPART-22).
- An arena's mapping is not reused across cells, and a cell cannot give back pages while it
  stays loaded (MEM-07).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #494 retro-reviewed and its protected `euc_memory` change approved (A3, `reviews/done-sweep/retro-MEM-06.md`); Miri met by the ci's miri step; carry: the Windows run to VER-23; record `reviews/done-sweep/MEM-06.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### MEM-13 Budget profiles per subsystem

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MEM-06 | done |

**Goal.** A game boots with a memory budget for every subsystem that fits the machine it runs
on, without writing a line of configuration, and a game that needs more of one subsystem
changes only that line. The engine names every subsystem it budgets (the spec's fixed tags), a
game or plugin adds its own tags under a parent, a parent's budget covers its children, and one
call at boot applies a profile, the platform limit and the pressure thresholds. Someone owns the
process frame, so a refused tag stops reading as Hard after the hold even when nothing else
happens.

Split from MEM-06. It holds the fixed tag list, `MemTag::register`, `BudgetProfile` and
`MemoryConfig`, the profiles per hardware tier, the reader above this crate, hierarchical
budgets, the profile parser's fuzz target, the frame owner and the gauges for the new tags.

**Read first.** Module spec: What to build 3 and 9, [Budgets and pressure](../../modules/core/memory.md#budgets-and-pressure),
the Public API sketch (`MemTag`, `MemorySystem::init`, `seal`, `MemoryConfig`), [Data formats
and schemas](../../modules/core/memory.md#data-formats-and-schemas) (budget profiles, the cvar
table), Performance budgets' last paragraph (hard budgets sum to the limit less the headroom),
the definition of done's profile line, Human review required (budget profiles). MEM-06's
`Built` paragraph (scopes, `end_frame`, the open frame owner). `src/budget.rs`, `src/lib.rs`.
`euc_diagnostics/src/adapters.rs` (memory's gauges and cvar mirror). `euc_client/src/client.rs`
(`ClientDesc`, `finish`, `end_frame`) and `run.rs` (`frame`). The asset database's budget classes
(ADB-06, `builtin_budget_profiles`): built-in data a project file of the same name replaces.
README §2.1 (hardware tiers) and §2.3 (24 GB console budget, 2 GB headroom).
`docs/game-engine/settings.md` §6 (live).

**Change.** `euc_memory`: new `src/tags.rs` (fixed tags, names, parents, the registry, `seal`),
new `src/profile.rs` (`BudgetProfile`, `ProfileError`, `MemoryConfig`, the built-in profiles,
`auto_profile`, `physical_memory_bytes`, `FrameOwner`, the setting keys), `src/budget.rs`
(budgets over a tag's subtree, `configure`, `TagReport::{parent, subtree_bytes}`), `src/lib.rs`
(the `MemTag` consts move to `tags.rs`; exports). `euc_diagnostics`: new `src/memory_config.rs`
(the RON profile reader and the settings reader), `src/adapters.rs` (a gauge per fixed tag, the
hard total counts top-level tags only, a tag's JSON row gains its parent and subtree), a `ron`
dependency (already in the lock through reflection). `euc_client`: `ClientDesc::budget_profiles`,
the profile applied once in `finish`, the frame owner in `end_frame`, a direct `euc_memory` edge
(L0 under L6; no layer rule changes). `euc_audio`: the stream-decode job's tag. `engine/fuzz`:
`memory_profile` target and seeds. `memory.settings.ron`: six keys live, the console option live.

**API.**

```rust
// ---------- tags (tags.rs) ----------
impl MemTag {
    // 0..=9 as today; new fixed tags keep ids stable after them:
    pub const Assets: MemTag;           // 10
    pub const Renderer: MemTag;         // 11
    pub const RendererTextures: MemTag; // 12, "Renderer.Textures", parent Renderer
    pub const RendererGeometry: MemTag; // 13, "Renderer.Geometry", parent Renderer
    pub const GpuStaging: MemTag;       // 14
    pub const Physics: MemTag; pub const Animation: MemTag; pub const Audio: MemTag;
    pub const Ai: MemTag; pub const Network: MemTag; pub const Gameplay: MemTag;
    pub const Script: MemTag; pub const Ui: MemTag;   // 15..=22
    pub const FIXED: [MemTag; 23];
    pub const FIRST_DYNAMIC: u8 = 64;   // 192 dynamic tags, 64..=255
    pub fn id(self) -> u8;
    pub fn name(self) -> &'static str;  // a registered name, or "Dynamic"
    pub fn parent(self) -> Option<MemTag>;
    pub fn by_name(name: &str) -> Option<MemTag>;
    /// Before `MemorySystem::seal`. The same name and parent again returns the same tag.
    pub fn register(name: &'static str, parent: Option<MemTag>) -> Result<MemTag, TagError>;
}
pub enum TagError { Sealed, Full, BadName(&'static str), NameTaken(&'static str) }
impl MemorySystem { pub fn seal(); pub fn is_sealed() -> bool; }

// ---------- profiles (profile.rs) ----------
pub struct BudgetProfile {
    pub name: String,
    pub platform_limit_bytes: u64,   // 0: no limit
    pub headroom_bytes: u64,
    pub budgets: Vec<MemoryBudget>,  // ascending by tag id
}
impl BudgetProfile {
    pub fn builtin(name: &str) -> Option<BudgetProfile>;
    pub fn budget(&self, tag: MemTag) -> Option<&MemoryBudget>;
    pub fn set(&mut self, budget: MemoryBudget);
    pub fn validate(&self) -> Result<(), ProfileError>;
}
pub const BUILTIN_PROFILES: [&str; 4] = ["pc_min", "pc_high", "console", "server"];
pub enum ProfileError { SoftOverHard(MemTag), ListedTwice(MemTag), OverParent { tag: MemTag, parent: MemTag },
    OverLimit { hard_bytes: u64, available_bytes: u64 }, HeadroomOverLimit, BadThresholds }
pub fn auto_profile(server: bool, physical_bytes: Option<u64>) -> &'static str;
pub fn physical_memory_bytes() -> Option<u64>;

pub struct MemoryConfig {
    pub profile: BudgetProfile,
    pub platform_limit_bytes: u64,   // 0: the profile's
    pub soft_pct: u8, pub hard_pct: u8, pub critical_pct: u8,
    pub refusal_hold_frames: u32,
}
impl MemoryConfig { pub fn new(profile: BudgetProfile) -> Self; pub fn pressure(&self) -> PressureConfig; }
impl MemorySystem { pub fn configure(config: &MemoryConfig) -> Result<(), ProfileError>; }

pub struct FrameOwner { /* one per process; released on drop */ }
impl MemorySystem { pub fn claim_frame() -> Option<FrameOwner>; }
impl FrameOwner { pub fn end_frame(&self) -> PressureLevel; }

pub const BUDGET_PROFILE_SETTING: &str = "mem.budget_profile";  // and the five other keys
pub struct TagReport { /* ... */ pub parent: Option<MemTag>, pub subtree_bytes: u64 }

// ---------- euc_diagnostics::memory_config ----------
pub fn parse_budget_profile(name: &str, text: &str) -> Result<BudgetProfile, MemoryConfigError>;
pub fn memory_config(
    lookup: &dyn Fn(&str) -> Option<SettingValue>,
    server: bool,
    physical_bytes: Option<u64>,
    files: &[(String, String)],          // a game's profiles: (name, RON text)
) -> Result<MemoryConfig, MemoryConfigError>;
pub enum MemoryConfigError { Parse { name, message }, UnknownTag { name, tag }, UnknownBase { name, base },
    BadSetting { key, value }, Profile { name, error: ProfileError } }

// ---------- euc_client ----------
pub struct ClientDesc { /* ... */ pub budget_profiles: Vec<(String, String)> }
```

**Steps.**

1. *Tags.* The fixed tags keep the ids 0 to 9 and take 10 to 22 in the spec's order, with
   `Renderer.Textures` and `Renderer.Geometry` under `Renderer` so the spec's example profile
   reads as written. Dynamic tags are 64 to 255. The registry is one `OnceLock` per dynamic id,
   so `name` and `parent` are a load with no lock and no allocation; registering takes a mutex.
   A name is ASCII letters, digits, `_` and `.`; with a parent it starts with the parent's
   name and a dot, without one it has no dot, so a report's names are its tree. A tag's parent
   is registered before it, so the tree has no cycles. `seal` closes the registry.
2. *Hierarchical budgets.* A budget covers its tag's subtree: the tag's own reservations and
   every descendant's. `MemoryState` keeps a subtree total per tag beside the reserved bytes, and
   a reservation adds to the tag and each ancestor. `try_reserve` checks each budgeted tag from
   the tag up; the first one the request would take past its hard budget refuses it, latches
   (that tag's scope reads Hard) and is the tag the error names. A tag's scope level, `over_hard`
   and `over_by_bytes` read its subtree. The global total is still the sum of every tag's own
   bytes, so nothing counts twice. A success or release clears a refusal on the tag and its
   ancestors (MEM-09's rule, up the chain).
3. *Profiles.* `BudgetProfile::builtin` holds four profiles as data in this crate, so a game
   with no files has budgets: `pc_min` (12 GiB limit, 1 GiB headroom), `pc_high` and
   `console` (24 GiB, 2 GiB, the spec's console figure), and `server` (28 GiB, 4 GiB, no
   renderer, sound or UI tags). Every top-level hard budget sums to at most the limit less the
   headroom (the spec's rule, so Critical comes before the platform limit), a child's hard
   budget is no more than its parent's, and soft is at most hard. `Editor` and `Tools` have no
   budget. A small game never comes near these; a large one replaces lines.
4. *One call.* `MemorySystem::configure` validates the profile and the thresholds, then sets
   the budgets, the platform limit (the config's, else the profile's), the thresholds and the
   refusal hold under one lock, and settles. `init` and `configure_pressure` keep working.
5. *The reader.* `euc_diagnostics::memory_config` reads `mem.budget_profile` (`auto` picks
   `server` on a server, else `pc_high` with 24 GiB or more of physical memory, else `pc_min`),
   `mem.platform_limit_gb` (0 uses the profile's limit, held to three quarters of physical
   memory when that is known, so a small machine still sees pressure), the three
   `mem.pressure_*_pct` keys and `mem.pressure_refusal_hold_frames`. A game's file for a profile
   name (RON, the spec's format: `platform_limit_gb`, `reserve_headroom_gb`, `tags`, and an
   optional `base`) replaces the built-in one; with `base` it starts from that built-in profile
   and changes only the tags and numbers it lists. A tag name the registry does not know is an
   error, as is a profile that does not validate. Memory depends on nothing, so the parser is
   in diagnostics, which already mirrors memory's cvars.
6. *Frame owner.* `MemorySystem::claim_frame` hands out one `FrameOwner` per process; it frees
   the claim on drop. Whoever holds it calls `end_frame` once per process frame. The game client
   claims it when it ends a frame without it, so in multi-client Play the first client to end a
   frame owns it and another takes over when that client closes; the process frame advances
   once, however many clients run. A dedicated server's tick loop is the kernel's
   (`run_server`): it claims the owner and ends a frame each tick, so the hold is in ticks there;
   that call is the kernel's, filed below, since the kernel is out of this WP.
7. *The client.* `finish` applies the config once per process (`MemorySystem::configure`), from
   the player's settings lookup and `ClientDesc::budget_profiles`, and reports an error on
   stderr and keeps the previous budgets rather than refusing to start.
8. *Gauges.* A reserved-bytes gauge per fixed tag; `euc.mem.hard_bytes` sums top-level tags.
9. *Audio.* The `euc.audio.stream_decode` job is tagged `MemTag::Audio`.

**Tests.** `euc_memory`: `fixed_tags_have_names_parents_and_stable_ids`,
`a_registered_tag_has_its_name_and_parent`, `registering_again_returns_the_same_tag`,
`a_child_name_starts_with_its_parent`, `a_sealed_registry_refuses`,
`a_parent_budget_covers_its_children` (a child within its own budget is refused at the parent's,
the error names the parent, the parent's scope is Hard and the child's is not),
`releasing_a_child_clears_the_parents_refusal`, `the_report_gives_parents_and_subtrees`,
`every_builtin_profile_validates`, `builtin_hard_budgets_fit_the_limit_less_headroom`,
`a_profile_that_breaks_a_rule_is_refused`, `configure_applies_budgets_limit_thresholds_and_hold`,
`auto_picks_by_role_and_memory`, `only_one_frame_owner_at_a_time`. `euc_diagnostics`:
`a_profile_file_reads_in_the_specs_format`, `a_file_with_a_base_changes_only_its_lines`,
`unknown_tags_and_bad_numbers_are_errors`, `the_settings_pick_the_profile_limit_and_thresholds`,
`a_small_machine_holds_the_limit_down`, `every_fixed_tag_has_a_gauge`. `euc_client`: the frame
owner is claimed by the first client to end a frame. Fuzz: `memory_profile` never panics.

**Settings.** Live: `mem.budget_profile` (and its `console` option), `mem.platform_limit_gb`,
`mem.pressure_soft_pct`, `mem.pressure_hard_pct`, `mem.pressure_critical_pct`,
`mem.pressure_refusal_hold_frames`. No new keys.

**Done when.** `cargo test -p euc_memory -p euc_diagnostics -p euc_client -p euc_audio`;
`cargo run -p xtask -- miri`; `cargo run -p xtask -- check-settings`; `check-deps`;
`check-server`; `cargo run -p xtask -- ci`.

**Review.** Claude reads the registry's statics and the lock order (the registry mutex is never
held with the state lock). The architect approves (protected area). A person approves the
budget values in the built-in profiles (spec, Human review required).

When `MemTag::Audio` exists, `euc_audio`'s `euc.audio.stream_decode` job takes it, and the
kernel charges a job's allocations to `JobDesc::tag` (today `submit` drops it)
(`reviews/done-sweep/conformance-ruling-2.md` C2). The first half is step 9; the kernel's half
is not in this WP.

**Built (review).** As scoped, except the kernel's half (below). Provisional on: MEM-06
(`review`), whose scopes, `end_frame` and refusal hold this builds on.

- *Tags.* The spec's list, in its order, after the ids 0 to 9 that reports already use, so no
  id moved. `Renderer.Textures` and `Renderer.Geometry` are fixed tags under `Renderer`, so the
  spec's example profile reads as written. Dynamic tags are 64 to 255, as the spec's 64 fixed
  and 192 dynamic. A name is `<parent>.<leaf>` (one dot level under its parent, none at the top),
  so names are the tree and a report needs no second column to show it. `register` of the same
  name and parent returns the same tag, so a plugin that reloads keeps its id; a different parent
  is `NameTaken`. The registry is a `OnceLock` per id: `name` and `parent` are a load, which
  matters because `name` is called under the budget lock and `parent` on every reservation.
  The spec's `register` returns `MemoryError`; this returns `TagError`, and profile rules return
  `ProfileError`, so no variant is added to `MemoryError`, which other crates match on.
- *A parent covers its children.* A reservation counts toward its tag and each ancestor, and the
  first budgeted tag that would go past its hard budget refuses, latches and is named in the
  error. A child's own budget refuses first when it is the tighter. Success or release clears a
  refusal up the chain, MEM-09's rule extended. The platform total still sums each tag's own
  bytes, so nothing counts twice.
- *Built-in profiles, game files on top.* As ADB-06's budget classes: the engine's profiles are
  data, and a game's file of the same name replaces one. A game that needs more of one subsystem
  writes `base: "pc_high"` and the one line, instead of copying twenty. A small game writes
  nothing: its numbers never come near these. `hard_mb: 0` removes a budget, since a hard budget
  of 0 would refuse every reservation. Values: `pc_min` for the README's 16 GB PC (12 GiB limit,
  1 GiB headroom), `pc_high` for 32 GB and up, `console` the spec's 24 GB with 2 GB headroom
  (the same budgets as `pc_high` for now), `server` a 32 GB VM (28 GiB, 4 GiB) with no renderer,
  sound or UI budgets and larger ECS, physics, AI and network ones. Each profile's top-level hard
  budgets fit its limit less its headroom (the spec's 22-of-24 GB rule, so Critical comes first),
  and `Untagged` keeps the spec's 256 MB hard budget everywhere.
- *The limit follows the machine.* `auto` picks by role and physical memory, and a limit of 0
  takes the profile's, held to three quarters of physical memory, so an 8 GB laptop running
  `pc_min` sees pressure at 6 GB, not 12. The budgets themselves are not scaled: scaled budgets
  would refuse a small game's assets on a small machine that has room for them. A limit set in
  `mem.platform_limit_gb` is the operator's and is not held down. Physical memory is
  `sysconf` on Unix and `GlobalMemoryStatusEx` on Windows (a feature already enabled), and
  unknown in a browser and under Miri, where `auto` picks `pc_min`.
- *The reader is in diagnostics.* Memory depends on nothing; diagnostics already mirrors
  memory's cvars, depends on reflection's `SettingValue`, and every client and tool links it. It
  gains `ron`, which reflection already brings into the lock. The setting keys are constants in
  `euc_memory`, so the live check finds them in memory's crate.
- *Who owns the frame.* One `FrameOwner` per process (`MemorySystem::claim_frame`, an atomic
  claim released on drop). The game client claims it at the end of a frame when it holds none,
  so the first client to end a frame owns it and, in multi-client Play, another takes over once
  that client closes; the frame advances once per process frame however many clients run. On a
  dedicated server the owner is the kernel's tick loop (`run_server`), so the hold is in ticks
  there; that call is the kernel's and is not made here (the kernel is out of this WP's reach).
  `end_frame` stays public, so tests and tools that own their loop still call it directly.
- *Applied once.* The client calls `MemorySystem::configure` once per process at open, before
  the renderer and content reserve. An unreadable profile or setting is reported on stderr and
  the budgets stay as they were: a typo in a budget file should not stop a game from starting.
  A game registers its own tags before it opens the client.
- *Gauges.* One per fixed tag (23); `euc.mem.hard_bytes` sums top-level tags only, since a
  parent's budget already holds its children's. A tag's JSON row has `parent` and `subtree`.
- *Audio.* `euc.audio.stream_decode` is tagged `MemTag::Audio`; it is charged once the kernel
  charges a job's allocations to `JobDesc::tag`.
- No performance budget row changed, so `budgets-sync` has nothing new.

Checks: `cargo test -p euc_memory -p euc_diagnostics`, `cargo test -p euc_client --test
memory_frame`, `cargo check` of the fuzz target on its nightly, `xtask check-settings`,
`check-deps`, `check-server`, and a clean `xtask ci --allow-missing deny`, whose Miri step ran
`euc_memory` on its pinned nightly and passed.

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): approved as the engine's starting defaults, reviews/done-sweep/batch31-ruling.md P8; the measured tuning carried to VER-20, reviews/done-sweep/batch31-ruling.md P2. The budget values in the four built-in profiles (spec, Human review required),
  in particular `console` using `pc_high`'s numbers and the server's split.
- Person check (delegated, Decision Maker, 2026-11-29): met, the architect sign-off below, reviews/done-sweep/batch31-ruling.md Q2; the Windows run carried to VER-23, reviews/done-sweep/batch31-ruling.md P1. Protected-area review of `euc_memory` by the `architect` role or a delegated
  reviewer: the registry's statics and its lock (never held with the state lock), the
  `sysconf` and `GlobalMemoryStatusEx` calls (`GlobalMemoryStatusEx` has only been type-checked
  on this Linux machine), and the budget walk up a tag's ancestors.
- Person check (delegated, Decision Maker, 2026-11-29): met, reviews/done-sweep/batch31-ruling.md Q3. `euc_client` now depends on `euc_memory` directly (L0 under the client; no
  layer rule changed), and `euc_diagnostics` on `ron`.
- Person check (delegated, Decision Maker, 2026-11-29): met, reviews/done-sweep/batch31-ruling.md Q3: `cargo deny` passes in the ci at edf7aee2. `cargo deny check` was not run here (not installed); `ron` was already a
  workspace dependency.
- (Delegated, Decision Maker, 2026-11-29: filed as KERN-37, reviews/done-sweep/batch31-ruling.md F1.) The kernel's half: `run_server` claiming the `FrameOwner` and ending a frame each tick, and
  `JobSystem::submit` charging a job's allocations to `JobDesc::tag`. Neither is in this WP (the
  kernel belongs to other open work); until then a server's refusals clear only by MEM-09's
  rule. A kernel WP should be filed for both.
- The spec's `MemorySystem::init(MemoryConfig) -> Result` is `configure`, beside the built
  `init(Vec<MemoryBudget>)`; which name the spec takes is the open docs question of the
  protected review.
- Studio: the Memory panel's tag tree can now be drawn from `parent`.

Architect sign-off (delegated, Decision Maker, 2026-11-29, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/crates/core/euc_memory` `src/budget.rs`, `src/budget_tests.rs`, `src/lib.rs`, `src/profile.rs`, `src/tags.rs` (692f4c3c, #727), approved, reviews/done-sweep/retro-MEM-13.md

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 11; the built-in budget values approved as starting defaults (P8); filing: KERN-37, memory's kernel half (F1); carries: the budget peaks to VER-20 (P2), the Windows run to VER-23 (P1); record `reviews/done-sweep/MEM-13.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### MEM-07 Virtual-backed `Arena` and decommit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | MEM-06 | done |

**Goal.** An `Arena` reserves address space once, commits pages as it fills and charges its tag, as
frame and cell arenas do; any virtual range can give pages back; a frame arena trims itself after a
spike. Split by `reviews/mem07-ruling.md`; the rest of v2 is MEM-22 to MEM-26.

**Ruling.** `reviews/mem07-ruling.md` (Decision Maker, 2026-12-18, under Ollie's delegation): the
outline "v2 in-house allocators" split five ways; this WP is the virtual arena and decommit, built
now in one PR. `unsafe` is allowed here (README §7.3); every block has a `// SAFETY:` comment and a
Miri test; the `architect` sign-off is a protected-area review a delegated reviewer can give.

**Read first.** Module spec Frame allocator, What to build 5 and 8, invariants 1 to 7; `src/virtual.rs`
(all, with `sys` and `REFUSE_COMMITS`); `src/arena.rs` (`Backing`, canaries); MEM-11's and MEM-14's `Built`.

**Change.** `euc_memory` only (`src/virtual.rs`, `src/arena.rs`, `src/lib.rs`, new `tests/bench_arena.rs`);
no new crate (`libc`; `windows-sys`'s `Win32_System_Memory`, already on). Docs: the spec's
Implementation status and Still to do, the `progress.md` row, Where the code stands.

**API.**

```rust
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
```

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

**Built.**
- `VirtualRange::decommit_to(bytes)` gives back the committed pages above max(`bytes`, `used`),
  rounded up to a page, from the top only, and releases their charge only after the OS call
  succeeds; a refused decommit returns 0, keeps the pages counted and charged and never aborts.
  `sys::decommit`: on Unix an `mmap` of fresh `PROT_NONE` pages over the span with `MAP_FIXED`
  and the reservation's own flags (so the kernel can merge it with the reserved span above, and
  the range stays two mappings), on Windows `VirtualFree(MEM_DECOMMIT)`, under Miri's heap
  backend a zeroing of the span; a whole-block (web) range returns 0 before any call. A page
  committed again reads zero on every backend. Tests can refuse decommits with a
  `REFUSE_DECOMMITS` count, as `REFUSE_COMMITS` refuses commits.
- `Arena` is the one bump core: a `Backing` that is a fixed heap buffer (`with_reserve`, charged
  to no budget, as before) or a tagged `VirtualRange` (`Arena::virtual_backed(reserve, tag)`),
  with the debug canaries, the high-water mark and the tag on the arena for both. `trim`,
  `committed_bytes` and `reserved_bytes` are new; a fixed buffer trims 0. `alloc` keeps `&self`
  and its fast path is `Cell` reads and writes and a compare against the commit, with no lock
  or atomic; `VirtualRange::alloc` is now `#[inline]` so the bump inlines across the crate.
- `FrameArena` is an `Arena` plus its generation and trim state. `begin_frame` counts the
  frame's used bytes in a fixed 64-bucket log2 histogram (an array; nothing allocates) and,
  every `TRIM_INTERVAL_FRAMES` (600) frames, trims to the upper bound of the bucket holding the
  95th percentile, rounded up to the commit step (64 KiB, at least a page), then clears the
  histogram. `set_trim_interval(0)` never trims; setting it starts the count again.
  `FrameArena::trim(keep)` trims now.
- Benches (`tests/bench_arena.rs`, ignored, release, printed only; no `verify/baselines`
  samples), on this 4-core cloud container, which is not the reference machine:
  `bench_frame_alloc` 4.2 ns a 64 B allocation on a virtual `FrameArena` and 5.1 ns on a
  virtual `Arena` (target 2, limit 4; each allocation writes its 64 bytes, 4 MiB a frame);
  `bench_frame_reset` 0.033 µs and 0.029 µs (target 1, limit 5).
- The settings are unchanged: `mem.decommit_interval_frames` and `mem.frame_arena_reserve_mb`
  stay without `live`, since no engine code builds a frame arena from settings.

Tests: the twelve named above, all passing natively; with an extra
`a_refused_decommit_gives_nothing_back_and_keeps_the_charge` (`REFUSE_DECOMMITS`). Every new
test runs under Miri except `frame_arena_trims_to_its_95th_percentile_after_a_spike` (a 64 MiB
reserve), ignored there; `a_whole_block_range_decommits_nothing` runs under `--cfg
euc_web_memory` (and under Miri with it, through `xtask miri`'s `whole_block` filter) and is a
`wasm_bindgen_test`. MEM-14's canary and `moved` tests pass unchanged but for one line of the
frame-arena canary test that reached into the old `Backing`.

Checks: `cargo fmt --check`; clippy `-D warnings --all-targets` on `euc_memory` (debug, release,
`--cfg euc_web_memory`, wasm32); the Windows and macOS `sys` modules type-checked on their own
against the locked `windows-sys` and `libc` (mimalloc's C does not cross-build here); `cargo
test -p euc_memory`, debug and release; with `--cfg euc_web_memory`, the `whole_block` and
`a_web_cell` tests, as `xtask miri` runs them (the rest of the crate's tests assume
virtual-memory commits and failed there before this change too); Miri on the pinned nightly
(`nightly-2026-11-01`, installed for this run): `xtask miri`'s `euc_memory` step (96 passed, 6
ignored) and its `--cfg euc_web_memory` step (5 passed), while its `euc_kernel` and `euc_ecs`
steps, which this change does not touch, were stopped unfinished after 30 minutes; `xtask
wasm-test` (41 passed); the benches once; `cargo test -p euc_kernel --lib` and `-p euc_world
--lib`, and `cargo check -p euc_diagnostics --all-targets --all-features`; `xtask loom` (not
required: no job-pool file changed); `xtask check-settings`, `check-plan`, `check-deps` and
`budgets-sync --check`. The full `xtask ci` was not run.

Still open:
- Person check: protected-area sign-off for `euc_memory` (`architect`, or a delegated reviewer).
- Person check: `cargo test -p euc_memory` on Windows (`MEM_DECOMMIT`); may be carried to VER-23.
- The full `cargo run -p xtask -- ci` (Done when).
- `xtask wasm-test`'s `REQUIRED` list does not name `a_whole_block_range_decommits_nothing`
  (xtask is outside this WP's Change); it runs there but a lost attribute would not fail the step.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. The protected-area sign-off (delegated): tested on Linux, the Windows code read only. The Windows run is carried to VER-23 and `bench_arena` to VER-20. `xtask wasm-test` now requires `a_whole_block_range_decommits_nothing`. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### MEM-08 v3 predictive pressure

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | MEM-07, MEM-22 | todo |

**Scope.** Pressure fed by streaming forecasts, per-crate allocation budgets enforced by `xtask ci`,
one CPU and GPU budget view on unified-memory hardware, compaction for long-lived server pools.

**Spec.** [Evolution path](../../modules/core/memory.md#evolution-path) v3.

### MEM-14 Arena overrun canaries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | MEM-04 | done |

**Goal.** Debug builds catch arena overruns, the part of MEM-04's Goal ("Debug guards catch
overruns") that was not built: the module spec lists arena overrun canaries under Still to do. Off
the P3b → P4 gate. Filed by the MEM-04 done ruling (`reviews/done-sweep/batch4-ruling-a.md` A5).
`euc_memory` is a protected area: the change needs the `architect` role's sign-off.

**Tests.** A debug-build test that writes past an arena allocation's end and sees the canary report it.

**Spec.** [memory.md](../../modules/core/memory.md) (arenas).

**Built.** Debug builds write an 8-byte canary (`CANARY`) after every `Arena` and `FrameArena` allocation, on both the fixed and the virtual backing, and keep its offset into the buffer, rebuilt from the buffer's base at each check, so an arena that moves keeps its canaries (the #608 review's B1). Each canary and its alignment padding count in `used_bytes` and the high-water mark, so a debug arena fills sooner than a release one; no caller outside `euc_memory` sizes an arena exactly. `Arena::reset` and `FrameArena::begin_frame` check every canary written since the last reset; `check_canaries` checks the live ones now. A damaged canary counts in `guard_violations`, as `Pool` counts its own. Release builds write and keep nothing (`CANARY_BYTES` is 0). Tests: `arena::tests::a_write_past_an_allocation_is_caught_by_its_canary` and `a_frame_arena_catches_an_overrun_at_the_next_frame` (both backings), and the `moved` tests, which move an `Arena` into a function and a box and a fixed `FrameArena` into a box after allocating. `euc_memory` is a protected area: the change needs the `architect` role's sign-off.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row MEM-14; record `reviews/done-sweep/MEM-14.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### MEM-15 Virtual range and virtual frame arena tests under Miri

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | MEM-03 | done |

**Goal.** Run the `VirtualRange` and virtual frame arena tests under Miri, now that MEM-06 gave
`VirtualRange` a Miri backend; the exclusion's ground is stale. Off the P3b → P4 gate. Filed by the
MEM-03 done-sweep ruling (`reviews/done-sweep/batch5-ruling-a.md` A4). `euc_memory` is a protected
area: the change needs the `architect` role's sign-off.
- Run `virtual.rs`'s tests under Miri except the two that need real address space
  (`reserve_large_commit_small`'s 1 GiB, `dropping_a_range_unmaps_it`'s 256 TiB).
- Un-ignore the two frame-arena tests with a small reserve under `cfg(miri)`.
- Correct the stale comments at `virtual.rs`:394, `arena.rs`:390 and :419, the module spec's "the
  `VirtualRange` tests … are left out" (`memory.md`:31), and `engine/ci/pre-merge.ron`:51 to :52.
  The last is a qa-lead path, a comment only, and needs the qa-lead's sign-off when built.

**Tests.** The Miri step runs the `virtual.rs` tests and the two frame-arena tests.

**Spec.** [memory.md](../../modules/core/memory.md) (virtual memory).

**Built.** `virtual.rs`'s tests now build under Miri, on the heap backend MEM-06 gave it, except `reserve_large_commit_small` (1 GiB) and `dropping_a_range_unmaps_it` (256 TiB), which are ignored there. The two virtual frame-arena tests run under Miri with a 1 MiB reserve and 500 allocations a frame. The stale comments are corrected, here and in `engine/ci/pre-merge.ron` (a qa-lead path, a comment only). `euc_memory` is a protected area: the change needs the `architect` role's sign-off, and the `pre-merge.ron` comment the qa-lead's.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row MEM-15; record `reviews/done-sweep/MEM-15.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### MEM-16 Leak sampler paths under Miri

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | MEM-12 | done |

**Goal.** Off the P3b → P4 gate. Filed by the MEM-05 done ruling (`reviews/done-sweep/batch7-ruling-a.md` A3). The leak sampler's unsafe
paths are reachable at any non-zero sample rate and are not under Miri.
- A `cfg(miri)` `capture` that returns 0.
- A lib test at rate 1 that allocates, reallocs (small, large, crossing) and frees through
  `EucAllocator` on two threads, with `set_sample_rate(0)` mid-run, run by the Miri step.

**Review.** `euc_memory` is protected: architect sign-off.

**Spec.** [memory.md](../../modules/core/memory.md) (leak sampler).

**Built.** Under Miri, which cannot call the platform's unwinder, the leak sampler's `capture` walks nothing and returns 0, so its other paths run there. `leak::tests::sampled_allocations_reallocs_and_frees_on_two_threads` samples at rate 1 through `EucAllocator` on two threads, reallocating small to small, small to large, large to large and large to small, sets the rate to 0 part way, and checks that every sample is freed or cleared; the Miri step runs it with `euc_memory`'s library tests. `euc_memory` is protected: architect sign-off.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row MEM-16; record `reviews/done-sweep/MEM-16.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### MEM-17 Test the Miri step's skip-or-fail rule

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | MEM-10 | done |

**Goal.** Off the P3b → P4 gate. Filed by the MEM-10 done ruling (`reviews/done-sweep/batch16-ruling-a.md` A2). `miri_required` guards
the only check on the allocator's header arithmetic, and no test covers it. Split the path decision
into a pure function over the changed files and the pin diff, and test it. Correct the
`engine/ci/pre-merge.ron`:51 to :53 comment ("skipped when it is not installed") in the same change;
that qa-lead path is signed in advance in the ruling.

**Tests.** The function over a change to `euc_memory`, to `euc_kernel/src`, to the pin, to an
unrelated file, and with git failing.

**Spec.** [memory.md](../../modules/core/memory.md) (Testing).

**Built.** xtask's `miri_required` gathers what git says and passes it to `miri_required_by`, a pure function over the changed files and xtask's `main.rs` diff, each `None` when git failed. It is true for a change under any of `MIRI_PATHS` (`euc_memory`, `euc_kernel/src`, and `euc_ecs`'s `chunk.rs` and `storage.rs` since ECS-29), for a change to the `MIRI_TOOLCHAIN` pin, and whenever git could not answer. The `engine/ci/pre-merge.ron` comment now says the step fails rather than skips when it is required. Test: `miri_tests::the_miri_step_is_required_for_its_paths_the_pin_and_an_unknown_diff`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row MEM-17; record `reviews/done-sweep/MEM-17.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### MEM-18 A browser memory budget profile

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | PLAT-24 | done |

**Goal.** A game built for the browser boots with memory budgets that fit a tab: `auto` picks a
built-in `web` profile on wasm32 instead of `pc_min`'s 12 GiB, whose budgets for textures,
meshes, audio and the heap fit about 2 GiB in all, and the overlay's memory page shows how
large the wasm module's linear memory has grown. Today the 2D starter's browser build logs
"memory: pc_min budgets" at start.

Why 2 GiB: a wasm32 module addresses at most 4 GiB of linear memory, a tab is killed well
before that on many machines, and the P4w plan's target for the 3D slice is under 2 GiB of tab
memory ([web-play.md](../../web-play.md), Targets). A browser does not say how much memory the
machine has (`physical_memory_bytes` is `None` there), so the profile's own limit is the one
pressure is measured against.

**Read first.** Module spec [Data formats and schemas](../../modules/core/memory.md#data-formats-and-schemas)
(budget profiles, the cvar table), Performance budgets' last paragraph (hard budgets fit the
limit less the headroom), Human review required (budget profiles). MEM-13 in full (its `Built`
paragraph: the built-in profiles are data in `euc_memory`, a game's file of the same name
replaces one, `auto`, the limit held to three quarters of physical memory). `src/profile.rs`
(`CLIENT`, `BudgetProfile::builtin`, `auto_profile`, `physical_memory_bytes`), `src/lib.rs`.
`euc_diagnostics/src/memory_config.rs` (`memory_config`), `src/adapters.rs` (`MEM_METRICS`,
`publish_memory_system`), `src/overlay.rs` (the memory page shows every `euc.mem.` gauge, and a
gauge with no value shows as not measured). `euc_client/src/client.rs` (`configure_memory`) and
`src/overlay.rs` (`publish_memory_system` twice a second while the memory page shows).
`docs/game-engine/settings.md` §6 (a choice option's own `phase` and `live`).

**Change.** `euc_memory`: `src/profile.rs` (the `web` profile, `BUILTIN_PROFILES` gains it,
`auto_profile_for`, `linear_memory_bytes`), `src/lib.rs` (exports). `euc_diagnostics`:
`src/adapters.rs` (the `euc.mem.linear_bytes` gauge, set by `publish_memory_system` where it is
known), `src/memory_config.rs` (docs and tests only: `web` is accepted because it is in
`BUILTIN_PROFILES`). `memory.settings.ron`: the `web` option of `mem.budget_profile`. No change
to `euc_client`: `configure_memory` already calls `auto_profile` through `memory_config`, and
the overlay already registers `MEM_METRICS` and calls `publish_memory_system`.

**API.**

```rust
// ---------- euc_memory (profile.rs) ----------
pub const BUILTIN_PROFILES: [&str; 5] = ["pc_min", "pc_high", "console", "server", "web"];
/// `auto` where this build runs: `auto_profile_for(cfg!(target_arch = "wasm32"), server, physical_bytes)`.
pub fn auto_profile(server: bool, physical_bytes: Option<u64>) -> &'static str; // unchanged signature
/// `server` on a server, else `web` in a browser, else by physical memory as before.
pub fn auto_profile_for(browser: bool, server: bool, physical_bytes: Option<u64>) -> &'static str;
/// The wasm module's linear memory in bytes (pages × 64 KiB); `None` off wasm32.
pub fn linear_memory_bytes() -> Option<u64>;

// ---------- euc_diagnostics (adapters.rs) ----------
pub const MEM_METRICS: [MetricDesc; 30]; // gains "euc.mem.linear_bytes" (bytes)
/// Sets `euc.mem.linear_bytes` when `bytes` is known; leaves it unset (not measured) otherwise.
pub fn publish_linear_memory(metrics: &Metrics, bytes: Option<u64>);
```

**Steps.**

1. *The profile.* `BudgetProfile::builtin("web")`: a 2 GiB limit and 256 MiB of headroom, so
   the top-level hard budgets total at most 1,792 MiB, which the proposed numbers below fill
   exactly. Every tag `pc_min` budgets is budgeted (every subsystem except `Editor` and
   `Tools`), with soft about three quarters of hard. The children of `Renderer` stay inside it.
   These are proposed values: approving them is a person's check (spec, Human review
   required), as MEM-13's were.

   | Tag | Soft MiB | Hard MiB | | Tag | Soft MiB | Hard MiB |
   |---|---|---|---|---|---|---|
   | Untagged | 96 | 128 | | Renderer.Geometry | 128 | 160 |
   | Kernel | 24 | 32 | | GpuStaging | 48 | 64 |
   | Ecs | 128 | 160 | | Physics | 48 | 64 |
   | Reflect | 24 | 32 | | Animation | 36 | 48 |
   | Platform | 24 | 32 | | Audio | 48 | 64 |
   | Diagnostics | 12 | 16 | | Ai | 24 | 32 |
   | World | 48 | 64 | | Network | 24 | 32 |
   | Streaming | 128 | 160 | | Gameplay | 48 | 64 |
   | Assets | 72 | 96 | | Script | 24 | 32 |
   | Renderer | 576 | 640 | | Ui | 24 | 32 |
   | Renderer.Textures | 384 | 448 | | | | |

   `Untagged` takes 128 MiB, under the spec's 256 MB ceiling, since in a 2 GiB tab 256 MiB of
   untracked memory would be an eighth of it.
2. *`auto`.* `auto_profile_for(browser, server, physical)`: `server` on a server; else `web` in
   a browser; else `pc_high` with 24 GiB or more, else `pc_min`, as before. `auto_profile`
   passes `cfg!(target_arch = "wasm32")`, the test the engine already uses for its browser
   build (`euc_memory`'s mimalloc line), so the client, which calls it through `memory_config`,
   picks `web` in a browser with no change of its own. With physical memory unknown in a browser,
   `memory_config` keeps the profile's 2 GiB limit.
3. *The setting.* `mem.budget_profile` gains `(value: "web", name: "Web browser", phase: 4,
   live: true)`: P4w runs beside phase 4, and `memory_config` reads the option. A game's
   `budgets/web.ron` replaces the profile, or changes it line by line with `base: "web"`, as for
   any built-in profile; the engine ships no file of its own (the built-in profiles are data in
   `euc_memory`, MEM-13).
4. *The overlay.* `linear_memory_bytes` reads `core::arch::wasm32::memory_size::<0>()` (safe,
   no `unsafe`) times 64 KiB. `euc_diagnostics` registers `euc.mem.linear_bytes` in
   `MEM_METRICS`, and `publish_memory_system` sets it through `publish_linear_memory`, so the
   memory page shows it in a browser and as not measured (`—`) on desktop, where the heap is not
   one linear memory. The linear memory only grows, so it is the tab's high-water mark of wasm
   heap, which is what a tab is killed for.

**Tests.** `euc_memory`: `the_web_profile_fits_a_tab` (limit 2 GiB, headroom 256 MiB, the
top-level hard budgets at most 1,792 MiB, every tag `pc_min` budgets is budgeted, no budget over
`pc_min`'s), `auto_picks_web_in_a_browser` (`auto_profile_for(true, false, None)` and with any
physical size is `web`; a server stays `server`; `auto_profile` off wasm32 is unchanged),
`linear_memory_is_known_only_on_wasm32`; `every_builtin_profile_validates` and
`builtin_hard_budgets_fit_the_limit_less_headroom` cover `web` through `BUILTIN_PROFILES`.
`euc_diagnostics`: `the_web_profile_is_a_setting_and_a_base` (`mem.budget_profile = "web"` gives
the built-in profile and its 2 GiB limit with physical memory unknown; a file with
`base: "web"` changes only its lines), `the_memory_page_shows_the_linear_memory` (published, the
row is measured with its bytes; not published, it keeps its place and is not measured).

**Settings.** `mem.budget_profile` gains the `web` option, live. No new keys.

**Done when.** `cargo test -p euc_memory -p euc_diagnostics`; `cargo clippy -p euc_memory -p
euc_diagnostics --all-targets -- -D warnings`; `cargo clippy -p euc_memory --target
wasm32-unknown-unknown -- -D warnings`; `cargo clippy -p euc_client --no-default-features
--target wasm32-unknown-unknown -- -D warnings`; `cargo run -p xtask -- miri`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`. When `xtask web --smoke`
exists (VER-31), the fixture's browser log reads "memory: web budgets".

**Review.** The `web` numbers are proposals a person approves; nothing else in the profile
table changes. No `unsafe` added to `euc_memory`. `auto_profile`'s signature and its desktop
and server results are unchanged. The architect approves (protected area).

**Built (review).** As written. Provisional on: PLAT-24 (`review`), whose browser build this
profile is for; its person check carries forward.

- *The profile.* `BudgetProfile::builtin("web")` from a `WEB` table beside `CLIENT` and
  `SERVER` in `src/profile.rs`, with the numbers in Steps 1: 2 GiB limit, 256 MiB headroom, the
  top-level hard budgets exactly 1,792 MiB. `BUILTIN_PROFILES` has five names, so diagnostics
  accepts `mem.budget_profile = "web"` and a file's `base: "web"` with no change of its own.
- *`auto`.* `auto_profile_for(browser, server, physical)` holds the rule; `auto_profile` passes
  `cfg!(target_arch = "wasm32")`, so its signature, its callers (`memory_config`, the client's
  `configure_memory`, `tests/memory_frame.rs`) and its desktop and server answers are unchanged,
  and the client's browser build logs "memory: web budgets" with no client change.
- *The overlay.* `linear_memory_bytes` is `core::arch::wasm32::memory_size::<0>()` pages of
  64 KiB (a safe call), `None` elsewhere. `MEM_METRICS` gains `euc.mem.linear_bytes` (30
  gauges), which `publish_memory_system` sets through `publish_linear_memory`; the client's
  overlay already registers `MEM_METRICS` and publishes twice a second while the memory page
  shows, so the row appears there, not measured on desktop.
- *Settings.* `mem.budget_profile` gains `(value: "web", name: "Web browser", phase: 4, live:
  true)`.

Tests: `profile::tests::the_web_profile_fits_a_tab`, `auto_picks_web_in_a_browser`,
`linear_memory_is_known_only_on_wasm32` (and `every_builtin_profile_validates` and
`builtin_hard_budgets_fit_the_limit_less_headroom` now cover `web`);
`memory_config::tests::the_web_profile_is_a_setting_and_a_base`,
`adapters::tests::the_memory_page_shows_the_linear_memory`.

Checks run (Windows): `cargo test -p euc_memory -p euc_diagnostics`; `cargo clippy -p euc_memory
-p euc_diagnostics --all-targets -- -D warnings`; `cargo clippy -p euc_memory -p euc_diagnostics
--target wasm32-unknown-unknown -- -D warnings`; `cargo clippy -p euc_client
--no-default-features --target wasm32-unknown-unknown -- -D warnings`; `xtask check-plan`,
`check-settings`, `check-deps`, `check-server`. All pass. Formatted with `rustfmt` on the
changed files.

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): approved as the engine's starting defaults, reviews/done-sweep/batch32-ruling.md P5; the measured tuning carried to VER-20, reviews/done-sweep/batch32-ruling.md P2. Approve the `web` profile's budget values (Steps 1's table; spec, Human review
  required), in particular the 2 GiB limit, the 256 MiB headroom and `Untagged` at 128 MiB
  rather than 256.
- Person check (delegated, Decision Maker, 2026-11-29): met, the architect approval below, reviews/done-sweep/batch32-ruling.md Q1. Protected-area review of `euc_memory` by the `architect` role or a delegated
  reviewer (`src/profile.rs`: the `WEB` table, `auto_profile_for`, `linear_memory_bytes`).
- Person check (delegated, Decision Maker, 2026-11-29): met for Miri and deny, reviews/done-sweep/batch32-ruling.md P5 (b15a); the Windows run carried to VER-23, reviews/done-sweep/batch32-ruling.md P1. `cargo run -p xtask -- miri` was not run (the pinned nightly is not installed
  here), and the full `cargo run -p xtask -- ci` was not run on Windows; both belong to the Linux
  gate. `cargo deny check` was not run; no dependency changed.
- Person check (delegated, Decision Maker, 2026-11-29): the first half met, reviews/done-sweep/batch32-ruling.md P5 ("memory: web budgets" in the browser smoke); the overlay in desktop Chrome carried to VER-23, reviews/done-sweep/batch32-ruling.md P1. The browser run. `xtask web --smoke` (VER-31) is not on this branch's base, so
  no browser opened this build: the 2D fixture's log should read "memory: web budgets", and the
  overlay's memory page should show `euc.mem.linear_bytes` with a value.
- Not in scope: pressure is measured against reservations, not the linear memory's size, so a
  browser heap that grows without reserving does not raise pressure; and `mem.platform_limit_gb`
  accepts more than wasm32's 4 GiB in a browser build.

Architect approval of `euc_memory` (`src/profile.rs`, `src/lib.rs`) for `532ba051`: given (delegated, Decision Maker, 2026-11-29), reviews/done-sweep/retro-MEM-18.md

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 10 and Q1; the `web` profile's values approved as starting defaults (P5); carries: budget peaks in a browser to VER-20 (P2), Windows ci and the overlay in desktop Chrome to VER-23 (P1); record `reviews/done-sweep/MEM-18.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### MEM-19 Cell arenas on the web take what they use

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | MEM-06, PLAT-24 | done |

**Goal.** Filed by the PLAT-24 done ruling (`reviews/done-sweep/batch27-ruling-B.md` A6; `reviews/done-sweep/retro-PLAT-24.md` S1). Memory, with platform. A
browser has no virtual memory, so on wasm32 `sys::reserve` allocates a `VirtualRange`'s whole
reserve zeroed, `commit` does nothing, and the tag is charged only for commits: budgets and pressure
see a fraction of what the page holds. A cell arena reserves 64 MB by default
(`mem.cell_arena_reserve_mb`), so a web game that streams cells (P4w's 3D slice) holds 64 MB of
linear memory per open cell, under a 4 GiB (often lower) ceiling. On wasm32, cap or scale down
reservations (a smaller web default, or a heap-backed range that grows by reallocation before
anything is handed out), and charge the tag for what is taken from linear memory. Due before a web
build streams world cells.

**Tests.** A wasm32-gated test: opening a cell arena does not take its whole reserve, and the tag's
charge equals the linear memory taken.

**Spec.** [memory.md](../../modules/core/memory.md) (cell arenas), [platform.md](../../modules/core/platform.md) (web).

**Built (review).** Both of the Goal's options, in part. On wasm32 a `VirtualRange` takes no
memory when it is reserved; its first commit takes the whole range as one zeroed block (the base
is a placeholder until then) and charges the tag for the whole block, so the tag's charge equals
the linear memory taken; later commits find it committed. A range never moves once anything is
handed out, so a block that grows by reallocation was not taken: cell data is addressed by its
offset from the base. Instead a cell arena on wasm32 reserves at most `WEB_CELL_ARENA_RESERVE`
(16 MB, a constant, not a setting), whatever `mem.cell_arena_reserve_mb` asks
(`cell_arena_reserve`): an open cell holds nothing and a cell with data 16 MB. A cell that needs
more fails its allocation with `OutOfMemory`. Native builds and Miri are unchanged.
`a_web_cell_takes_a_capped_block_at_its_first_allocation_and_is_charged_for_it`
(`#[wasm_bindgen_test]`, in `xtask wasm-test`'s required list; natively it checks the 64 MB
reserve and a partial commit): opening commits nothing and takes no linear memory, the first
allocation takes and charges exactly 16 MB, and releasing the cell returns the charge. Still open:
- Carried to WPART-34: MEM-20 made the cap a setting (`mem.web_cell_arena_reserve_mb`); its default against
  the P4w 3D slice's cells, and the caller that reads it.
- MEM-20 carries the post-merge review's findings (`reviews/p4-pr930-postmerge-memory.md`): the
  first allocation's alignment past a page, the web backend under Miri, and the cap as a setting: built (MEM-20, MEM-21).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-a.md` (MARK WITH FILING, WPART-34); `euc_memory` approved at `reviews/p4-pr930-postmerge-memory.md`:128, the must-fix built by MEM-20 and MEM-21 (`reviews/p4m-pr938-review.md`, `reviews/p4m-pr940-review.md`); record `reviews/done-sweep/MEM-19.md`, on the full ci with Miri and wasm tests at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, tree dc689693). Every dependency is `done`.

### MEM-20 A web range's first allocation is aligned to its real block

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | MEM-19 | done |

**Goal.** Filed by the #930 post-merge review (`reviews/p4-pr930-postmerge-memory.md`, findings 1,
3 and 4). On wasm32 `VirtualRange::alloc` placed an allocation against the placeholder base and
then took the block, which is aligned only to a page: a range's first allocation aligned past
4096 came back misaligned whenever the block started an odd page into the stride (4 of 8 in the
review's run), which safe code reaches through `CellArena::alloc_layout`, an over-aligned
`alloc::<T>` and a virtual `FrameArena`. Take the block before placing; run the web backend's
paths under Miri; and make the 16 MB cap a setting.

**Tests.** First allocations at align 8192, 16384 and 65536 in `xtask wasm-test` and under Miri
through the web backend; a refused take (budget, and the system twice) refunded and retried; a
range dropped before its first commit frees nothing.

**Spec.** [memory.md](../../modules/core/memory.md) (cell arenas), [platform.md](../../modules/core/platform.md) (web).

**Built.**
- *The fix.* With whole blocks (wasm32), `alloc` on a range with nothing committed takes the
  block first (`grow_to(size, reserved)`), then places the allocation against the real base
  (`place`), so the offset and the pointer use the same base. A zero-sized first allocation takes
  the block too, so its pointer is aligned as well.
- *A refused take.* The block take goes through a test hook (`take`, counted with
  `REFUSE_COMMITS`); a refused take leaves the placeholder, commits nothing, returns the charge,
  and `Drop` frees nothing.
- *The web backend under Miri.* `--cfg euc_web_memory` (declared in the crate's `check-cfg`)
  selects the web `sys` module on any host, its placeholder made with
  `ptr::without_provenance_mut`. `WHOLE_BLOCKS` says which backend is built, and
  `cell_arena_reserve` caps on it, so the web cell test runs there too. `xtask miri` runs
  `euc_memory`'s `whole_block` and `a_web_cell` tests under it, after the crate's normal Miri run.
- *Frame arenas.* A virtual `FrameArena` on wasm32 also takes its block at the first allocation
  (MEM-19), and is charged its whole reserve then, not at creation.
- *Setting.* `mem.web_cell_arena_reserve_mb` (default 16, 1 to 1024 MB, not `live`): the cap's
  setting, with `WEB_CELL_ARENA_RESERVE_SETTING` naming it and `WEB_CELL_ARENA_RESERVE` as its
  default. Nothing reads it yet, so the constant applies.

Tests: `whole_block_first_allocations_past_a_page_are_aligned` (8 ranges at each alignment, two
allocations each; 2 since MEM-21), `whole_block_a_refused_block_is_refunded_and_retried`,
`whole_block_a_range_never_committed_frees_nothing`, all three `#[wasm_bindgen_test]` and in
`xtask wasm-test`'s required list. With the fix taken out, all three fail natively under
`--cfg euc_web_memory`. Checks: `cargo test -p euc_memory`, natively and with `--cfg
euc_web_memory`; `xtask miri`'s two `euc_memory` runs; `xtask wasm-test` (12 tests passed);
`check-settings`. Still open:
- (Delegated, Decision Maker, 2026-12-08: made at `reviews/p4m-pr938-review.md`:119, confirmed for the merged tree in batch42-ruling-a R3.) Person check: architect review of `euc_memory` (`src/virtual.rs`, `src/cells.rs`, `src/lib.rs`,
  `Cargo.toml`) by the delegated reviewer.
- (Filed as WPART-34, batch38-ruling-a.) A caller that reads `mem.web_cell_arena_reserve_mb` (world partition's cell arenas, with
  `mem.cell_arena_reserve_mb`), which then makes it `live`.
- (Built as MEM-21.) The align test passed 1 run in 3 natively with the fix taken out (`reviews/p4m-pr938-review.md`,
  C4): MEM-21.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-a.md` R3, #938 merged tree e51f08f5 = the reviewed head `59a17947`, its condition log ci ok; record `reviews/done-sweep/MEM-20.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### MEM-21 The web block alignment test fails every run without its fix

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | MEM-20 | done |

**Goal.** Filed by the #938 review (`reviews/p4m-pr938-review.md`, C4). With MEM-20's fix taken
out, `whole_block_first_allocations_past_a_page_are_aligned` still passed 1 native run in 3
under `--cfg euc_web_memory`: a block is aligned only to a page, and where it fell in an 8 KiB or
64 KiB stride followed the allocator's layout, so a run could see only blocks at the
placeholder's offset. Make the test fail on every run without the fix.

**Tests.** With the take-before-place taken out, the three `whole_block_` tests fail on every
run; with it, they pass.

**Spec.** [memory.md](../../modules/core/memory.md) (cell arenas).

**Built.**
- In test builds of the whole-block backend, `take` asks `sys::take` for a block aligned to
  `TEST_STRIDE` (128 KiB) and `release_block` frees it with the same alignment; outside tests a
  block is aligned to a page, as before. The placeholder is a page past such a boundary, so an
  offset placed against it misaligns every alignment from 8 KiB to 64 KiB, every run.
- The align test asserts that each block it took is on the stride, so a change to `take` cannot
  quietly make it vacuous; it uses 2 ranges at each alignment, not 8.
- The crate's `Cargo.toml` comment on `euc_web_memory` names the tests `xtask miri` runs under
  it.

Tests: with the fix taken out (`if false && WHOLE_BLOCKS`), all three `whole_block_` tests
failed on 3 of 3 runs under `--cfg euc_web_memory` (left 4096, 4096 and 61440); with it, they
pass with `a_web_cell`. Checks: `cargo test -p euc_memory`, natively and with `--cfg
euc_web_memory`; `xtask miri`; `xtask wasm-test`. Still open:
- Optional (C2): a ship or server check that refuses `--cfg euc_web_memory`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-a.md` R3, #940 merged tree b486024e = the reviewed head `f8b7cd57`, its condition log ci ok; `euc_memory` approved at `reviews/p4m-pr940-review.md`:48; record `reviews/done-sweep/MEM-21.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### MEM-22 Magazine pools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | MEM-07 | todo |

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

### MEM-23 Measure small-object tag misattribution

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | MEM-01 | done |

A block under 64 KiB is charged at its free to the freeing thread's tag; the spec moves to v2
segments only past 5%. `--cfg euc_exact_tags` makes `LARGE_ALLOCATION` 0, so every block carries the
header (the only change to `global.rs`). An ignored test in a crate above memory,
`small_object_tag_error_under_a_streaming_workload`, installs `EucAllocator` and runs one workload
normal and exact: a headless session over a generated world (no game content), about 2,000 frames
streaming cells on the job pool, jobs charged to their tags (KERN-37). The measure is the sum over
tags of |normal − exact| ÷ total live at fixed frames; it asserts only that the all-tag totals match.
**Done when** the figure is in Built and the spec's Implementation status (at 5% or less, MEM-24
becomes `blocked: no trigger (MEM-23 measured <x>%)`), and `xtask miri` and `xtask ci` pass.

**Ruling.** `reviews/mem23-ruling.md` (Decision Maker, 2026-12-20): accepted for `review` with the edits it lists, made here; MEM-24 stays `todo` with an acceptance measure, and IO-38 (io-streaming) is filed beside it.

**Built.** `--cfg euc_exact_tags` makes `LARGE_ALLOCATION` 1, the smallest size a `GlobalAlloc` call can ask for, so every block carries the header (the only change to `global.rs`), registered in `euc_memory`'s `check-cfg`. The ignored test `small_object_tag_error_under_a_streaming_workload` is in `euc_world` (`tests/small_object_tags.rs`, its own binary with `EucAllocator` installed), the lowest crate that has the kernel's `App`, world partition and the `euc_io` bridge together. The workload: a headless app (`AppMode::Headless`, 2 workers, 60 Hz) streams a generated world of 32 × 32 leaf cells (32 to 2,079 reflected props a cell by a fixed hash, payloads from about 1 KB to past 64 KiB) from a zstd `.mpak` through `IoBridge` and an `Io` with 2 IO threads whose decode stage runs on the app's job pool, through `WorldPartitionPlugin`, for 2,000 ticks, while one source (load radius 400 m, no look-ahead) circles the world once at 1,200 m: up to 73 cells and 81,573 props live, the live count changing on 857 ticks. Jobs run under their `JobDesc::tag` (KERN-37; the decode jobs' is `Untagged`), and the test runs each tick under the tag `EUC_MEM23_TICK_TAG` names (a fixed tag's name, through `MemTag::by_name`; default `World`), as world partition's spec charges its work to `World`. No engine code sets a tag on the tick yet, and IO's decode jobs are `Untagged` until IO-38, so today both sides of this handoff share `Untagged`, which the control measures. Every 100 ticks it flushes each worker's counters (one barrier job a worker) and its own, and reads the live bytes of the 25 fixed tags. Each run writes its samples to `mem23-normal-<Tag>.txt` or `mem23-exact-<Tag>.txt` (`<Tag>` the tick's tag, which the figure line names too, so a control never pairs with a `World` run) in `EUC_MEM23_DIR` (default: the target's test temporary directory); the run that finds the other's file prints, at each sample, the sum over tags of |normal − exact| ÷ the exact run's total live, and asserts only that the all-tag totals match. Commands, from `engine/`:

    EUC_MEM23_DIR=/tmp/mem23 cargo test -p euc_world --test small_object_tags -- --ignored --nocapture
    EUC_MEM23_DIR=/tmp/mem23 RUSTFLAGS="--cfg euc_exact_tags" cargo test -p euc_world --test small_object_tags -- --ignored --nocapture

and the control, the same pair with the tick `Untagged`:

    EUC_MEM23_TICK_TAG=Untagged EUC_MEM23_DIR=/tmp/mem23 cargo test -p euc_world --test small_object_tags -- --ignored --nocapture
    EUC_MEM23_TICK_TAG=Untagged EUC_MEM23_DIR=/tmp/mem23 RUSTFLAGS="--cfg euc_exact_tags" cargo test -p euc_world --test small_object_tags -- --ignored --nocapture

**Measured (Linux container, dev profile, 2026-12-20, after the ruling's switch of 1): 74% after 2,000 ticks, 37% of live bytes on the wrong tag.** The figure is 10.4% at tick 100, 31.4% at tick 1,000 and 73.6% at tick 2,000 (33 s at 60 Hz), the worst sample and still rising; half of it, 36.8%, is the share of live bytes reported under the wrong tag (the measure counts each such byte on both tags). The mean of this growing series over its 20 samples is 34.4%, one data point that depends on run length. Two earlier pairs with the switch at 0 gave 74.1% and 73.5% at worst (34.7% and 34.4% mean), so the switch of 1 changed nothing beyond the run-to-run spread. It is not a steady share: it grows with churn, since each cross-tag free adds to it and nothing pays it back. Almost all of it is `Untagged` against `World`: payloads decoded on `Untagged` jobs are freed under `World` on the main thread, so `World` loses about 7.1 MB it never had and `Untagged` keeps it. In the first 300 ticks the error runs the other way (blocks made under `World` and freed on the IO threads or jobs, which are `Untagged`). The all-tag totals of the two runs differ by at most 7 KB in 19 MB. The control (`EUC_MEM23_TICK_TAG=Untagged`), where the main thread and the decode jobs share a tag, measured 0.03% at worst (0.04% in the earlier control); two normal runs differ by at most 10 KB at any sample. So small-block tags are only as exact as the producer and consumer of a block share a tag, and a tagged streaming consumer is past the spec's 5% trigger at tick 100 (10.4%) and stays past it from tick 500 on; MEM-24 stays `todo`.

Choices the WP did not make: (1) the runs are made comparable by waiting for each read when it is asked for (`SettledIo` around `IoBridge`) and handing it over at the streamer's next poll, so which cells load on which tick does not depend on thread timing, at the cost of reads that never overlap a tick; (2) the IO threads never flush their counters, so the totals are compared within what two such threads can hold back (`LAG_BYTES`, 256 KiB), not to the byte; (3) the figure is the worst sample on the WP's measure, with half of it (bytes on the wrong tag) beside it, as the MEM-23 ruling, point 4, says; (4) the tick runs under `World` by default, the tag world partition's spec charges, with `EUC_MEM23_TICK_TAG` to run it under another fixed tag (the control runs it `Untagged`), as the MEM-23 ruling, point 1, says. Clippy under the exact cfg passes: `RUSTFLAGS="--cfg euc_exact_tags" cargo clippy -p euc_memory --all-targets -- -D warnings` and the same for `-p euc_world --test small_object_tags` (2026-12-20); no ci step runs it, since the cfg is for a manual measurement. `xtask miri`: `euc_memory`'s library tests pass under Miri (96 passed, 6 ignored); the run was stopped at its 40-minute cap partway through `euc_kernel`'s scope tests, which this change does not touch, so the `euc_ecs` and `euc_web_memory` steps did not run; the merge runs `xtask ci`, Miri included, to completion. Not yet run: `xtask ci`, Windows and macOS. Since IO-38 the decode jobs and IO threads charge `Streaming`, not `Untagged`, so the test's control is `EUC_MEM23_TICK_TAG=Streaming`; IO-38's Built has the pair and the control measured after that change.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1127. The figure is over the 5% trigger, so MEM-24 was built (review). Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### MEM-24 Per-tag small-object segments, unforked

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | MEM-23 | review |

Exact small-block tags without a header (MEMORY-D3) on mimalloc as it is. `libmimalloc-sys`'s
`extended` feature (0.1.49) adds `cty`, new to the lock file, MIT OR Apache-2.0, which `deny.toml`
allows; the PR states it. One reserved span splits into an exclusive mimalloc arena per tag
(`mi_manage_os_memory_ex`); per-thread heaps per tag are made lazily (`mi_heap_new_in_arena`) under
the allocator's `busy` guard; a free finds its tag from (address − base) ÷ span. **Tests first:** a
full exclusive arena never falls back to the OS; abandoned segments stay in their arena; making a
heap never recurses into `EucAllocator`; the global total counts each byte once. If any fails, stop.
Then `free_charges_allocating_tag_across_threads` for small blocks, the property model, and
`bench_global_small`, `bench_tag_overhead`, `bench_global_mt`. Person checks: protected-area
sign-off; Windows and macOS runs. **Measure.** MEM-23's `small_object_tag_error_under_a_streaming_workload`,
this backend against `--cfg euc_exact_tags`, is at most 1% at every sample on MEM-23's measure; the
figure goes in Built.

**Built (review).** Provisional on: MEM-23 (`done`; its open person checks carry over). A tag's
small blocks (under 64 KiB) come from its own 1 GiB span of one 256 GiB stretch of address space
(`src/segments.rs`), reserved at the first small allocation and committed by mimalloc as it fills.
A span is an exclusive mimalloc v3 arena with one heap, made at the tag's first small allocation. A
free or a resize takes the tag from the address, on any thread and under any tag, so invariant 1
now holds for small blocks. A block keeps its tag when it is resized, across the 64 KiB threshold too.

- **When a span cannot serve a block it carries a 16-byte header**, as large blocks do, so its tag
  is still exact: a host that refuses the address space, a tag past the first 128 (mimalloc holds
  160 arenas and its default heap needs some), a full span, an alignment past 64 KiB, and a thread
  that allocates while another is making the span. Nothing waits.
- **A full span is closed**, and tried once in 4,096 of its tag's allocations: asking a full arena
  makes mimalloc walk every page the thread holds, which cost up to 105 µs an allocation in the
  review's case and costs 111 ns now.
- **Differs from the text above:** one heap a tag, not one a thread a tag, since v3's heaps are
  usable from any thread and keep their own per-thread parts; and no `busy` guard, since making a
  heap calls only C code that never calls Rust's allocator (`small_tags.rs` checks it on the totals).
- **No spans** in a browser, on 32-bit and under Miri: a small block's free or resize there charges
  the thread's current tag, as before.
- New public `tagged_spans()`: how many tags have a span. `libmimalloc-sys` is a direct dependency
  (`arena`, `extended`); `cty` 0.2.2 (MIT OR Apache-2.0) is new to the lock file.

The four "tests first" passed: `a_full_exclusive_arena_never_falls_back_to_the_os`,
`a_finished_threads_pages_stay_in_their_tags_span`, and, with `EucAllocator` installed,
`every_block_is_charged_once_to_the_tag_that_made_it` (heap making and the totals, and the model of
four churning threads).

**Measured** (Linux container, 4 cores, 2026-12-21). MEM-23's figure is **0.12% at worst** over its 20
samples with the tick under `World` and 0.10% under `Streaming`, against 96.7% before and a 1%
limit (`ci-logs/mem24/mem23-measure.log`). What is left is what the IO threads have not flushed. That
workload's peak memory went from 235 to 243 MiB and its time from 8.4 to 8.5 s.

| Row (release medians) | Before | After | Target | Limit | |
|---|---|---|---|---|---|
| `bench_global_small` | 8.6 ns | 12.8 ns | 12 ns | 20 ns | inside the limit |
| `bench_tag_overhead` | 94 to 102% | 182 to 188% | 5% | 10% | **fails**, as before |
| `bench_global_mt` | 28 to 30 ns | 35 ns | 25 ns | 50 ns | inside the limit |

The benches (`tests/bench_global.rs`, `ci-logs/mem24/bench-global.log`) print and have no baseline.
They miss a worse case the review timed: a tag that changes on every allocation costs 27 to 29 ns a
pair (9.5 ns before), past the 20 ns limit, because mimalloc caches one heap a thread. MEM-27.

**Ruling.** `reviews/mem24-ruling.md` (Decision Maker, 2026-12-21): accepted for `review` with its
edits, made here, and the protected-area sign-off given for Linux.

**Other tests.** `global.rs`: `small_frees_and_resizes_charge_the_allocating_tag_across_threads`,
`a_full_span_falls_back_to_headers_and_is_used_again`,
`a_large_alignment_takes_a_header_and_leaves_the_span_open` and
`a_zeroed_block_is_zero_where_another_block_was`; `tests/many_tags.rs`: 190 tags, 128 spans.

Still open:

- Person check: `cargo test -p euc_memory` on Windows and on macOS. This code has been neither built
  nor run there, and `eucalyptus-mcp` installs `EucAllocator`, so it runs on developers' machines.

### MEM-25 Per-tag segments in a mimalloc fork

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | MEM-24 | blocked: decision (a person reads the fork line by line) |

Only if MEM-24 shows the unforked API cannot give exact tags. A person decides whether to carry a
fork (the spec lists its maintenance as a risk) and where it lives, and reads every line of the C
patch (task slicing step 8, Human review required). A delegated agent review does not meet this.

### MEM-26 Console page providers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | MEM-07 | blocked: needs a person with a console platform agreement and a private repository |

Each console's `sys` backend (reserve, commit, decommit, release, page size, large pages) and its
mimalloc patches live in the private repository. Once one exists, this repository gets only a public
hook, `pub unsafe trait PageProvider` and `install_page_provider(&'static dyn PageProvider)` (before
the first reserve), tested with a heap-backed provider. No console SDK names or headers ever go here.

### MEM-27 Cheaper tagged small allocations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | MEM-24 | todo |

**Scope.** Filed by the MEM-24 ruling (`reviews/mem24-ruling.md`, point 3). A small allocation and its
free cost 12.8 ns with tagged spans (8.6 before), and 27 to 29 ns when the tag changes on every
allocation, because mimalloc caches one heap a thread and looks any other up. Add a bench whose tag
changes on every allocation to `tests/bench_global.rs`, avoid that lookup, and trim the two `count`
calls a pair makes.

**Done when.** On the reference machine the new bench is at most 20 ns and `bench_global_small` at
most 12 ns; MEM-23's figure is still at most 1%; `cargo run -p xtask -- ci` passes.

Person check: whether `bench_tag_overhead`'s 5% and 10% can stand beside the 12 ns row, since 10% of
a 4 ns backend pair is less than thread-local counting costs.

**Spec.** [memory.md](../../modules/core/memory.md) (Tagging; Performance budgets).

## Module rules for implementers

1. A free charges the tag that made the allocation, whatever thread or current tag.
2. Hot-path allocators take no locks and no atomics on the fast path.
3. Frame memory lives until its frame retires and no longer.
4. Budget-aware APIs return errors at hard limits; they never abort.
5. The global allocator never allocates while allocating.
6. `euc_memory` depends on no other engine crate.
