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

Still open:
- Person check: the `architect` protected-area approval of MEM-01 (PR #62, which has no review
  recorded on the PR or in the project's reviews). The approver reads every `unsafe` line in
  `src/global.rs` (the `GlobalAlloc` impl, the 16-byte header on blocks of 64 KiB or more, the
  per-thread counters and the recursion guard) and accepts the known gaps: a small block freed under
  another tag moves its bytes between the two tags, so invariant 1 holds only for large blocks, and
  the `unsafe` has no Miri run. Under Ollie's delegation, a delegated reviewer's protected-area
  review can give this approval. Passing is a recorded approval that names the PR.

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

Still open:
- Person check: the `architect` protected-area approval of MEM-02 (PR #46, which has no review
  recorded). The approver reads `AlignedBlock`'s `unsafe` allocation and free in `src/arena.rs`, the
  `Send` and `Sync` impls with their `// SAFETY:` comments, and the zero-size refusal, and accepts
  that the `unsafe` has no Miri run. Under Ollie's delegation, a delegated reviewer's protected-area
  review can give this approval. Passing is a recorded approval that names the PR.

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
- Person check: the `architect` protected-area approval of MEM-03 (PR #63, which has no review
  recorded). The approver reads the `unsafe` reserve, commit and release calls in `src/virtual.rs`
  for both the Unix and Windows paths, and checks that the reserve limit returns an error and never
  aborts (invariant 4). Under Ollie's delegation, a delegated reviewer's protected-area review can
  give this approval. Passing is a recorded approval that names the PR.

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

Still open:
- Person check: the `architect` protected-area approval of MEM-04 (PR #65, which has no review
  recorded). The approver checks the pressure hysteresis, that `on_pressure` callbacks never run
  while a memory lock is held, the report of every tag, and the debug pool guards. Under Ollie's
  delegation, a delegated reviewer's protected-area review can give this approval. Passing is a
  recorded approval that names the PR.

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

Still open:
- Person check: the `architect` protected-area approval of the follow-up code in `euc_memory` from
  PRs #109 and #111 (no review recorded). The approver reads the `HOMES` lock-free count per home
  slot and the free path that skips the lock, the 75% fill limit, `clear` at rate 0, the yield after
  64 spins, and that with `leak-sampling` off the hooks compile to nothing (`src/leak_stub.rs`).
  Under Ollie's delegation, a delegated reviewer's protected-area review can give this approval.
  Passing is a recorded approval that names both PRs.

### MEM-06 Per-subsystem budgets and per-cell arenas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MEM-03, MEM-04 | todo |

**Scope.** Budget profiles per subsystem loaded from settings; arenas per streamed world cell that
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
