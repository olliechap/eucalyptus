# RHI-10b and RHI-10c: read of the fixes R1 to R5 in `e865c48` (delegated)

Decision Maker, 2026-12-23, under Ollie's standing instruction. Read by **Opus 5.6
(`claude-opus-5-6`)** at high effort, as a separate Decision Maker subagent of the implementer's
session. Read at `e865c48` against its parent `3373349` and `reviews/rhi-reconciled-ruling.md`, which
asked for this read of R5. No code in the repository was changed and nothing was pushed. This is the
architect's protected-area and `unsafe` read, given as a delegated read. It is not a person's review.

**Run**, in a temporary worktree, since removed, on lavapipe with the installed Khronos layer and its
synchronisation checks on:
- At `e865c48`: the unit tests (99), the Vulkan CTS target (204) and `tests/vulkan.rs` (21) pass. The
  R3 and R5 tests passed 10 more runs.
- Four throwaway tests: teardown with a chunk still waiting; a pooled chunk trimmed while a list names
  it, with its id reused; three threads staging, recording and submitting while a fourth ends frames
  and trims (six runs, about 260 submits accepted and 190 refused in each); and a frame end right after
  a lost submit.
- Ten deliberate breakages of the fixes, listed under "The tests".

Everything else is from reading.

**Not run:** the full `xtask ci`, `euc_rhi`'s own tests on `wgpu` (so its half of R1 is only read), and
any real GPU.

## Verdict

**R5 is signed off (architect, delegated), and R1 to R4 are met.** Nothing blocks. RHI-10b and RHI-10c
have what the reconciled ruling asked of them, on condition that the full `xtask ci` passes at the
merged head with the layer clean. L1 to L6 can be fixed or recorded later and need no further read.

| Part | Verdict |
|---|---|
| R1, buffer size | **Met**, word for word, in all three places |
| R2, AMD memory types | **Met**, word for word; every choice of a memory type goes through `candidates` |
| R3, frame check under the submit lock | **Met**: the block moved unchanged to the place named |
| R4, order of pending uploads | **Met** by RHI-11a, more narrowly than asked, as R4 allowed |
| R5, who may free a chunk | **Signed off** |
| Changed `SAFETY` comments | True on a live device; L1 and L2 are the exceptions |

## R5: can a chunk be freed while something names it?

**No, on a live device.**

- **An encoder or an unsubmitted list.** `slice_buffer` checks the slice and clones the pin under one
  hold of the ring lock, and every path that frees a chunk (retire, trim, a frame's end) takes that
  lock. A chunk has left `chunks` before its pin is asked, so no new holder can come. `Pin::last` has the
  acquire fence it needs. An encoder or list resets its command pool in `Drop`, before its pins go.
- **A pending upload.** It holds no pin and needs none. Its chunk is open until a submit closes it, and
  the ring only frees chunks that are free or whose serial has completed.
- **A running submit.** A list's pins go when `submit` returns. By then the chunk has the submit's
  serial or, as every in-stream slice pins its chunk in the core, waits for the frame's end, which tags
  it under the submit lock with a serial no older. With R3, a list whose frame has ended is refused, so
  a waiting chunk is never read by a submit. This holds too for a list on a queue outside the graphics
  family, which leaves the chunk open.
- **`keep_chunk`'s skip is safe**: it skips only when the last pin kept is the same one. See L3.
- **A reused id.** The old chunk is held by itself in `waiting`, and the new one has a new generation, so
  an old slice is refused as stale. Run.
- **Threads.** No wrong bytes, crash or layer message in the threaded test.
- **Teardown.** Encoders and lists hold the device, so none is left when it runs. It frees the waiting
  chunks too: with that part removed the layer reports a leaked buffer.
- **Waiting for ever.** No. Every poll, frame end and `wait_idle` tries the list again, even when the
  ring has nothing new to free. Only a list the caller never drops keeps a chunk. After a device loss,
  teardown frees them.

## R1 to R4

- **R1.** `resources.rs:385`, and `device.rs:1673` and `:3180` in `euc_rhi`. The placement size then fails
  its own checked rounding, so it cannot wrap either.
- **R2.** `memory.rs:370`.
- **R3.** `queue.rs:891`, after the second `lost_error()` check. Nothing between the two places read the
  frame or relied on the check. Two effects, both fine: a stale list for another queue family is now
  dropped and reported, where it used to refuse the whole submit; and an aliasing error can be logged
  for a submit that is then refused for its frame. The device check now comes first, which is better.
- **R4.** Each pending copy goes through `before_copy`. It asks for a barrier when the copy overlaps what
  was written or read since the last one, by buffer range or by mip, layer and box. The boxes only grow,
  so they never miss an overlap. Two writes that do not overlap need no order, so this keeps the Choice
  "two writes to a range always land in order". Both tests R4 wanted exist in one
  (`uploads_over_each_other_land_in_order`, `barriers.rs:2394`), and the synchronisation checks are on for
  every device that asks for the layer.

## Findings, none blocking

**L1 (low). A frame end that races a device loss can free a chunk the lost batch may still read.**
`device.rs:318`, `end_ring_frames`. Older than this commit. A list copies from a chunk an earlier submit
closed, and its own submit returns `ERROR_DEVICE_LOST`; `queue.rs:1163` says the GPU may have started it.
A second thread's `end_frame` passed its lost check before that and waits for the submit lock. It then
tags the chunk with the serial *before* the lost one, and the next retire destroys it. I showed the
bookkeeping by making those calls in that order; no real loss was made. The `SAFETY` text in
`destroy_chunks` is not true there. By reading, `Device::retire` tags a buffer or texture destroyed after
such a loss the same way, and `collect_garbage` does not check for a loss.
Fix wanted: in `end_ring_frames`, return if the device is lost, checked under the submit lock. Do the
same kind of thing for `Device::retire`, together with G2 of `reviews/rhi10d-reread-2.md`.

**L2 (nit). One unsubmitted list holds no pin.** `queue.rs:1184`, `staging.rs:566`. After a refused
submit the pending uploads' own list still names its chunks when they are tagged as done, and another
thread may free one before that list is dropped. The list is already ended and is only reset, which
Vulkan allows, so nothing breaks. "No encoder or unsubmitted list names it either" is not quite true.
Fix wanted: drop `uploads` before `after_submit` there, or say so in the comment.

**L3 (nit). `keep_chunk`'s skip never happens.** `command.rs:256`. Both callers keep the destination's
pin first, so the last pin is never the chunk's, and a run of slices keeps one pin each. It costs a
few bytes a copy. Fix wanted: compare with the last *chunk* pin, or drop the test and the comment.

**L4 (nit). A comment says the wrong thing.** `queue.rs:891`. "Until this submit has tagged its chunk":
an in-stream chunk is tagged by the frame's end, not by the submit. Say that the frame cannot end
before this submit has its serial. The line is also over the file's width, as are `copy.rs:1017` and
`:1018`.

**L5 (low). Waiting chunks are not counted.** `staging.rs:86`. They are in neither the ring's cap nor
`memory_report`'s `staging_bytes`. A caller who keeps lists across frames can hold more upload memory
than either says. Count them in the report, or say so in its rustdoc and in `CommandList`'s, which
names buffers and textures only.

**L6 (low). Two paths of R5 have no test**: teardown with a chunk waiting, and a trimmed pooled chunk.
Both passed as throwaway tests. Add them.

## The tests

They show what they claim. Each breakage below failed at least the test named.

| Breakage | Caught by |
|---|---|
| Free without asking the pin; keep no pin; hand out another pin; drop the pins at `finish`; never try waiting chunks again | `a_chunk_outlives_the_list_that_names_it` |
| R3's block moved back before the lock | `a_submit_a_frame_end_overtakes_is_refused` |
| R2's line removed | `device_coherent_types_are_never_chosen` |
| R1's old rounding, made to wrap | `a_buffer_size_near_the_largest_number_is_refused` |
| No barrier between copies that conflict | `uploads_over_each_other_land_in_order`, and others |
| Teardown skips waiting chunks | Only my throwaway test (L6) |

- R3's test relies on a 100 ms sleep. If the second thread is slower, the test passes without showing
  anything; it cannot fail by mistake. With the old order it failed in the one run made.
- R3's second case is a chunk of its own, not one over the cap. Both are destroyed by the same branch.
- The counts the commit adds to `rhi.md` for this crate (204, 99, 21) are right. I did not check
  `euc_rhi`'s.

## What remains

- The full `xtask ci` at the merged head, with the layer clean.
- L1 to L6, fixed or recorded in RHI-10c.
- The VER-23 hardware runs, now listed for RHI-10b, RHI-10c and RHI-10d: two real queues or families,
  ReBAR, and AMD's memory types. A real device loss (L1) cannot be shown on lavapipe.

## Only a person can

Run those hardware checks. Mark the work packages `done`, or leave it to the delegated sweep. Take this
review back.
