# MEM-23 ruling

2026-12-20. Decision Maker, ruling on Ollie's delegation. Read at branch `claude/mem-23`, commit
`2fab07523` (one commit on `91ddad1a4`), against `origin/main` `5d0069379`. Sources: MEM-23, MEM-24
and MEM-25 in `docs/game-engine/build/core/memory.md`, the memory spec (Tagging; Versions table;
Implementation status), `reviews/mem07-ruling.md`, KERN-37, `euc_io`'s `sched.rs` and `package.rs`,
`euc_world/tests/small_object_tags.rs` and the commit's doc changes.

## Verdict

MEM-23 stays at `review` once the edits below are made. The measurement is sound and the trigger is
met: MEM-24 stays `todo`. The figure is real. It is not an artefact of the test. Tagging IO's decode
work is worth doing and is filed as IO-38, but it does not reduce the error, so it is filed in
addition to MEM-24, not in place of it. No Open section changes and MEMORY-D3 is untouched.

## Rulings

### 1. Running the tick under `MemTag::World` (choice 1): accepted, with a control switch and a reworded claim

This is the workload the spec describes. Invariant 1 ("a free charges the tag that made the
allocation, whatever thread or current tag") exists because blocks cross tags in two ways: a
producer on one tag hands them to a consumer on another, and a thread on one tag frees what another
thread made. Streaming does both all the time. The specs tag each side of this handoff:
world-partition.md charges its manifest, index and staging to `MemTag::World`, and `MemTag::Streaming`'s
doc says it holds "streamed payload bytes: in flight, and resident". The engine today runs no tick under
any tag (`WorldPartitionPlugin` sets none, and the kernel tags only jobs, through KERN-37). Its decode
jobs are `Untagged` only because of a stale comment ("euc_memory has no IO tag yet"), although
`Streaming` has existed since MEM-06. So today both sides are `Untagged` and the error on this path is
near 0, which is what the 0.04% control shows. That near-zero is the real artefact. It comes from
reports that put everything under one tag, and such reports tell nobody anything. Once each side
carries its own tag, the bytes move between tags. With `Streaming` against `World` (after IO-38) the
mechanism and the size are the same as with `Untagged` against `World`, since the counters treat tag
ids alike. The control proves the mechanism: the error is entirely producer and consumer tags that
differ.

Required edits:
- a. The test reads its tick tag from `EUC_MEM23_TICK_TAG` (a fixed tag's name, through
  `MemTag::by_name`; default `World`). It puts the tag in its sample file names
  (`mem23-normal-<Tag>.txt`, `mem23-exact-<Tag>.txt`) and in the figure line, so the control
  (`EUC_MEM23_TICK_TAG=Untagged`) can be reproduced from the committed commands and never pairs with a
  `World` run. Add the control's command to the module docs and to Built.
- b. In Built, replace "as a game's world system would; the plugin itself sets no tag" with: "as
  world partition's spec charges its work to `World`. No engine code sets a tag on the tick yet, and
  IO's decode jobs are `Untagged` until IO-38, so today both sides of this handoff share `Untagged`,
  which the control measures."

### 2. `SettledIo` (choice 2): accepted as is

With two processes, each sample must have the same live set in both, so the cell timeline must not
depend on thread timing. Waiting for each read when it is asked for moves no allocation or free to
another thread or tag. Decode still runs on `Untagged` jobs and the free still happens under the tick's
tag on the main thread. It changes only when these happen. Built already says that reads never
overlap a tick, which is enough. Pairing samples within one process would need changes to `global.rs`
beyond the switch, which the WP forbids. No edit.

### 3. All-tag totals within 256 KiB (choice 3): accepted as is

`LAG_BYTES` follows from the counter rules (under 64 KiB and one crossing operation for each thread
that never flushes; IO threads count only `Untagged`). The exact build flushes every operation,
because every block takes the large path, so the lag can only appear on the normal side. The observed
difference (at most 7 KB in 19 MB) is printed and stated in Built, and that number is what shows
agreement, not the bound. IO-38 makes IO threads flush when they exit. That does not shrink this
bound, because the threads live for the whole run. No edit.

### 4. The figure: the WP's measure at the worst sample is the headline, with bytes on the wrong tag beside it, and no mean in the spec

- The trigger ("small-object tagging inaccuracy > 5% in reports") asks whether a report can be wrong
  by that much. A report is a snapshot, so the comparator is the worst sample, not the mean. The
  error is a running drift: each cross-tag free adds to it and nothing pays it back. `TagStats` says a
  tag can go negative. Over a growing series the mean depends only on run length and sample spacing,
  so it does not belong in the spec. It may stay in Built as one data point.
- The WP fixed the measure (the sum over tags of |normal − exact| ÷ total live) before anyone saw a
  result, and its Done-when compares that measure to 5%. The measure is not changed after the fact.
  The implementer is right that it counts each moved byte on both tags. Half of it, the share of live
  bytes reported under the wrong tag, is the plain-language number and is given beside it: **74%
  worst (37% of live bytes on the wrong tag) after 2,000 ticks, still rising**. Both are past 5% by
  any reading. On the WP's measure the threshold is crossed at tick 100 (10.3%) and stays crossed
  from tick 500 on, so the choice of figure does not change the outcome.
- Since the figure grows with run length, it is always stated with its run length (2,000 ticks, 33 s
  at 60 Hz).

Required edits:
- c. **Spec** (`docs/game-engine/modules/core/memory.md`, the MEM-23 Review paragraph): replace "was
  74% at worst (tick 2,000) and 35% on average over 20 samples, and grows with churn" with "was 74%
  after 2,000 ticks (33 s at 60 Hz), the worst sample, and still rising: 37% of live bytes reported
  under the wrong tag (the measure counts each such byte on both tags). It passed 5% at tick 100 and
  stayed past it from tick 500 on." Add after the 0.04% sentence: "Today the engine sets no tag on the
  tick and decodes under `Untagged`, so both sides share one tag. The error appears once each
  subsystem tags its work as its spec says." Do not change "LARGE_ALLOCATION 0" there yet; see 5.
- d. **Built** (MEM-23): the headline becomes "**Measured (…): 74% after 2,000 ticks, 37% of live
  bytes on the wrong tag.**" The series sentence stays, with the mean marked as a mean of a growing
  series. In "Choices the WP did not make", (3) becomes "the figure is the worst sample on the WP's
  measure, with half of it (bytes on the wrong tag) beside it, as the MEM-23 ruling, point 4,
  says". Add choice (4) for the tick tag (point 1).
- e. **progress.md** (row 2): "74% of live bytes at worst" is wrong, because 74% is the doubled
  measure. Replace it with "37% of live bytes on the wrong tag after 2,000 ticks (74% by MEM-23's
  measure), past the spec's 5% trigger".
- f. The test's final line prints the half figure too: `... {worst:.2}% at worst ({:.2}% of live
  bytes on the wrong tag), {mean:.2}% mean ...`.

### 5. Clippy under `--cfg euc_exact_tags`: fix it by making the switch 1, not 0

`absurd_extreme_comparisons` fires because `size < 0` and `size >= 0` on `usize` are always false and
always true. A `GlobalAlloc` call can never have size 0 (`alloc`, `alloc_zeroed` and `dealloc` require
a non-zero layout and `realloc` a non-zero `new_size`), so a threshold of 1 sends every legal block
down the header path, exactly as 0 does. I checked that clippy denies `x < 0` and `x >= 0` against a
`usize` const of 0 and accepts the same comparisons against 1. The change stays the WP's one switch in
`global.rs`. No `allow` attribute goes in, and `leak.rs` is not touched (its `size >= LARGE_ALLOCATION`
is then always true for legal sizes, as intended: every block has weight 1).

Required edits:
- g. `global.rs`: `#[cfg(euc_exact_tags)] pub const LARGE_ALLOCATION: usize = 1;`, documented as
  "1, the smallest size a `GlobalAlloc` call can ask for, so every block does". In
  `euc_memory/Cargo.toml`'s comment, the test's module docs, Built and the spec, "0" becomes "1".
  The test's `let exact = LARGE_ALLOCATION == 0;` becomes `== 1`.
- h. Run `RUSTFLAGS="--cfg euc_exact_tags" cargo clippy -p euc_memory --all-targets -- -D warnings`
  and the same for `-p euc_world --test small_object_tags` once, and record that they pass in Built.
  Remove the "Clippy denies …" sentence. No new ci or xtask step: the cfg is for a manual
  measurement.
- i. Re-run the pair (and the control) after g, and put the new numbers in Built and the spec. The
  change is equivalent, so the numbers should match within the run-to-run spread already recorded. If
  they move by more than a point, say why.

### 6. Miri: enough for `review`; the merge gate must still run it to the end

The only change to `euc_memory`'s default build is a `cfg(not(euc_exact_tags))` around an unchanged
constant. Its library tests passed under Miri (96 passed, 6 ignored), and Miri never builds the
exact cfg. The run stopped in `euc_kernel`, which this change does not touch. That is enough to set
`review`. Because the change touches `euc_memory`, `xtask miri` may not record a skip. The WP's
Done-when needs `xtask miri` and `xtask ci` passing, so the merge thread runs the full `xtask ci`,
Miri included, to completion. If it needs more than the foreground limit, it runs in the background
with a long timeout. The merge does not happen on a partial Miri run. Built keeps its honest note
until then.

### 7. MEM-24 is triggered and stays `todo`; it gets an acceptance measure

The real fix is the one the spec already decided: tags that follow the block (MEMORY-D3, invariant
1). A per-path convention such as running decode under the consumer's tag would fix only this
handoff, would contradict IO's ownership of payload bytes, and would leave every other cross-tag
handoff (ECS commands, network buffers, audio and staging, job results) drifting. Impact today is
limited to reports (`mem_report`, `mem_top_tags`), because budgets and pressure read reservations, not
the allocator's live bytes. MEM-24 therefore keeps its P5 place with no change in priority.

Required edit, in the MEM-23 change (permitted by this ruling, since MEM-24 is `todo`):
- j. Append to MEM-24's text: "**Measure.** MEM-23's `small_object_tag_error_under_a_streaming_workload`,
  this backend against `--cfg euc_exact_tags`, is at most 1% at every sample on MEM-23's measure; the
  figure goes in Built."

### 8. File IO-38 as well (not instead)

The highest IO number on `origin/main` and on every remote branch (fetched today) is IO-37, so the next is IO-38.
The highest MEM number is MEM-26. No new MEM WP is needed. The merge thread rechecks both numbers at
merge time. This filing can go in the MEM-23 PR's doc commit (`xtask check-plan` stays green) or in a
plan commit of its own.

```markdown
### IO-38 IO threads and decode jobs charge `MemTag::Streaming`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | KERN-37 | todo |

**Goal.** Filed by the MEM-23 ruling. Streamed payload bytes are charged to `MemTag::Streaming`
("in flight, and resident under the IO residency budget"), not `Untagged`: `DECODE_REQUEST_JOB`
(`sched.rs`) and `DECODE_JOB` (`package.rs`) take `MemTag::Streaming`, and each IO thread runs its
body under `euc_memory::with_tag(MemTag::Streaming, ..)` and calls `flush_thread_counters` before it
exits, as the kernel's workers do. The stale "euc_memory has no IO tag yet" comments go.
`COMPRESS_JOB` is unchanged (the PR notes where it runs). No new tag; no change to `euc_memory`.
**Tests.** A test binary in `euc_io` with `EucAllocator` installed: reading a zstd package whose level
is past 64 KiB, decoded on a one-worker pool (flushed by a job on that worker) and on the IO threads
alone, raises `tag_stats(MemTag::Streaming).allocations`, and while the decoded level is held its
bytes are live under `Streaming` (large blocks carry their tag), not `Untagged`.
**Spec.** io-streaming.md (Implementation status); memory.md is unchanged.
```

Why P5 and not earlier: with v1 counters the small decoded blocks will then drift between
`Streaming` and `World` instead of between `Untagged` and `World`, so for those blocks reports become
named but not more accurate until MEM-24. Large decoded blocks (64 KiB and over) become exact under
`Streaming` at once. Not filed: a world-partition change running its plugin's tick under `World`. That
would charge the ECS entities activation spawns to `World`, which is a tagging-scope question for the
world-partition and ECS specs, not a follow-up to this measurement.

## Must-nots

- Do not mark any Open section Decided, and do not edit MEMORY-D3 or the Versions table. Saying that
  the v1 → v2 trigger was measured past 5% is a status statement.
- MEM-23 stays `review`. A person or the delegated sweep marks it `done` after the full gate.
- `global.rs` changes only by the switch (now 1). No `allow` attributes go in, and `leak.rs` is not
  touched.
- No new crate, no setting, and no `EucAllocator` in any shipping binary (test binaries only, as the
  WP says).
