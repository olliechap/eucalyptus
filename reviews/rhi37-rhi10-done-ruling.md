# RHI-37 and RHI-10a to RHI-10d: may they be marked `done`? (delegated)

Decision Maker, 2026-12-23, read at `main` `b7a0eda19`. Read by **Opus 5.6 (`claude-opus-5-6`)**. The
delegation names Opus 5.5; this session is not that model. The implementer's sessions were also Opus
5.6, but this is a separate one. This is a delegated architect's ruling, not a person's review.

| WP | Ruling | Mark `done` now? | What is left | Another read? |
|---|---|---|---|---|
| RHI-37 | **APPROVE** | **Yes**, in the same change as RHI-10a | Nothing | No |
| RHI-10a | **APPROVE, hold lifted** | **Yes, with carry**, in the same change as RHI-37 | Discrete-GPU run, already on VER-23 | No |
| RHI-10b | **HOLD** | No | R1 and R2, one line each; then mark with carry | No, if fixed exactly as below |
| RHI-10c | **HOLD** | No | R3, R4 and R5; RHI-10b `done`; then mark with carry | R3 and R4: no, if exact. R5: that change only |
| RHI-10d | **APPROVE** (its own code) | No, only because RHI-10c is not `done` | Mark with carry in the change that marks RHI-10c | No |

R1 to R5 belong in RHI-10b and RHI-10c themselves, not in a follow-up WP. Each is a safe call that
reaches invalid Vulkan or freed memory, or breaks what the WP promises, and each makes a `SAFETY`
comment or a Choice false. RHI-10d's G1 was held to the same bar. Nothing outside tests uses this
backend yet, so no game is exposed.

## The two sets of evidence

Both were right about the code they read. The separate review
(`reviews/rhi10b-rhi10c-second-read.md`) read `5def4525e`, before #1141, and
#1141 fixed most of what it lists. The earlier sign-offs missed R1 to R5, so on those points this
ruling replaces them; everything else they signed stands.

| Finding | At `b7a0eda19` |
|---|---|
| B1, B2, B4, B7 | Fixed; the reproductions no longer fail |
| B3 | Fixed as far as lavapipe can show (one queue family; the serial was advanced by hand) |
| B5 | **Open, and worse than recorded: R3** |
| B6 | **Open: R4** |
| B8 | Three of its four calls fixed; `create_buffer(u64::MAX)` **open: R1** |
| N2 (AMD memory types) | **Open: R2** |
| New here | **R5** |

The follow-ups that review proposed (its RHI-44 and RHI-45) should not be filed. #1141 did most of
them, and the rest is here.

## Must fix in RHI-10b

**R1. A buffer size near `u64::MAX` wraps to 0.** `resources.rs:375`, `plan_buffer`. With overflow
checks off for the crate, as in release, `create_buffer` returned `Ok` and the layer reported
VUID-VkBufferCreateInfo-size-00912. With them on it panics.
- Fix: `desc.size.max(4).checked_next_multiple_of(4).unwrap_or(u64::MAX)`. The size check after it then
  refuses with `OutOfMemory`.
- Test: `create_buffer` with `u64::MAX` and `u64::MAX - 2` gives `OutOfMemory`, with no layer error.
- `euc_rhi/src/device.rs:1672` and `:3174` have the same line. Change them in the same PR (approved
  here). `wgpu` checks its own sizes, so this is not a condition.

**R2. Memory types that need a feature the device does not enable.** `memory.rs:366`, `candidates`,
skips lazily allocated and protected types but not `DEVICE_COHERENT_AMD`
(VUID-vkAllocateMemory-deviceCoherentMemory-02790). An out-of-memory fallback on an AMD GPU can reach
one. From reading only; lavapipe has no such type.
- Fix: add `&& !flags.contains(F::DEVICE_COHERENT_AMD)` to that filter.
- Test: a made-up type table with such a type, beside the existing `candidates` tests; no
  `MemoryLocation` returns it.

## Must fix in RHI-10c

**R3 (B5). A submit can read a staging chunk that was reused or freed.** `queue.rs:822-835` compares
the staging frame before the submit lock is taken at `:891`. `end_frame` on another thread can run in
between.
- Pooled chunk: `submit` returned `Ok` and copied 9s where 7s were staged (every run).
- Over-cap chunk: it is destroyed instead, and the process **crashed with SIGSEGV in 5 of 5 runs**, 3
  with the layer and 2 without.
- Fix: move that block, unchanged, to after the second `lost_error()` check, under the submit lock.
  `end_frame` advances the frame under the same lock, so the answer cannot change.
- Test: hold `lock_submitted()`, start the submit on a second thread, end the ring's frame, let go.
  The submit is refused with `EncoderState` and takes no serial. One case for a pooled chunk and one for
  an over-cap chunk.

**R4 (B6). Two staged writes to one range have no order.** `copy.rs`, `record_pending`, records the
copies with no barrier between them, so the Choice "two writes to a range always land in order" is
false on a real GPU. With synchronisation validation on, the crate's tests give
SYNC-HAZARD-WRITE-AFTER-WRITE and three fail: `a_write_after_a_staged_one_waits_for_it`,
`in_place_writes_never_tear_under_a_submit_that_reads_them` and
`uploads_from_many_threads_land_whole_while_another_submits`.
- Fix: keep the set of destinations (buffer or image, typed) written since the last barrier. Before a
  copy into one already in it, call `full_barrier(&[])` and clear the set. Matching the whole resource
  is enough; RHI-11a can narrow it.
- Test: turn synchronisation validation on for the unit tests' device in test builds
  (`VkValidationFeaturesEXT`), so the gate keeps checking it, and add two writes to one buffer range
  and two to one texture region. The packaged layer (1.3.275) supports it; no other layer is needed.

**R5 (new). A staging chunk can be destroyed while a list that names it is still recording.** Record
`copy_from_staging` from an over-cap slice, then call `end_frame` and `poll` before `finish`: the
chunk's `VkBuffer` is destroyed. That makes the command buffer invalid, and `finish` then ends it
(VUID-vkEndCommandBuffer-commandBuffer-00059). On two threads the chunk can also go between the lookup
and `vkCmdCopyBuffer`. The state was reproduced on one thread. Neither the layer nor lavapipe
complained, so the harm is from reading. `Pin`'s own comment in `resources.rs` gives this rule;
buffers and textures follow it and chunks do not. R3 does not cover it, because R3 acts at submit.
- Fix: give `Chunk` a `Pin`. `slice_buffer` hands out a clone under the ring lock, and the encoder keeps
  it with its other pins. `destroy_chunks` moves a chunk that is still pinned to a waiting list, tried
  again at each retire and trim and emptied at teardown. Correct the `SAFETY` comments in
  `copy_from_staging`, `copy_staging_to_texture` and `destroy_chunks`.
- Test: the sequence above. The chunk's buffer is alive until the list is dropped and gone after the
  next retire, and the submit is still refused for its frame.
- Read wanted: this change only, since it alters who may free a chunk. It may be delegated.

**Trial.** All five fixes together, in a throwaway tree: 73 unit, 182 CTS and 21 `tests/vulkan.rs`
tests pass, with synchronisation validation on and off, with no hazard reported. The R3 submits are
refused, the R1 size is refused, and the R5 chunk lives as long as its list.

## RHI-37 and RHI-10a

- **B5 does not touch RHI-37.** Its checks (fence order, value difference, `make_room`, the second loss
  check, the lost-submit path) all run under the submit lock and never read the staging frame. The
  frame check belongs to RHI-10c. After R3 it is one more refusal before a serial is taken. RHI-37's
  tests pass with and without the fixes.
- **Its sign-off's condition is met**: a full `xtask ci` on `73a1cd775`, whose tree (`7a5468ad`) is the
  same as `b7a0eda19`'s.
- **RHI-10a's hold is lifted.** RHI-37 was its only reason. Its `unsafe` allowance and `layers.ron`
  entry were approved before, and its hardware run is on VER-23.
- **Mark both in one change.** RHI-37 depends on RHI-10a, and the plan check refuses a `done` WP whose
  dependency is not `done`. RHI-37's **Order** paragraph already says neither waits on the other.
- **Missing records.** `reviews/done-sweep/batch48-ruling-a.md`, `reviews/done-sweep/batch38-ruling-a.md`
  and `reviews/p4-pr895-retro-review.md` are cited but are not in the repository. The hold and the
  approvals were taken from the WP text, which states both.

## Hardware checks

They can be carried to VER-23. RHI-10a's already is, the done sweeps mark WPs "with carry" for runs
like these, and the earlier rulings on these WPs say the same. No agent can do them, and none was done
here. VER-23 has a line for RHI-10a only, so the marking changes must add:

- RHI-10b: on a discrete GPU, once with a 256 MiB BAR window and once with ReBAR, run
  `cargo test -p euc_rhi_vulkan` with the Khronos layer; record the memory type and block size chosen
  for each `MemoryLocation`.
- RHI-10c: on a discrete GPU with dedicated compute and transfer families, the same run with
  synchronisation validation on (the uploads' family rule and the cross-queue wait); and with ReBAR, the
  in-place write tests.
- RHI-10d: the CTS on such a GPU (the cross-queue wait before a read, the host barrier, cached readback
  memory), and on one whose readback memory is not coherent if one can be found. The WP says this is
  carried, but VER-23 does not list it.

These runs must be recorded before `rhi.backend` lets a game use this backend.

## Order of work

1. Now: mark RHI-37 and RHI-10a `done` in one change, and update the RHI-10a hold line, the
   `Provisional on:` lines and `progress.md`.
2. One PR with R1 to R5 and their tests; full `xtask ci` with the Khronos layer clean; the short read of
   R5.
3. Then mark RHI-10b, RHI-10c and RHI-10d, with their VER-23 lines. Close RHI-10b's and RHI-10c's open
   "never reused before its serial" checks by citing this file and the R5 read.

RHI-11a should start after step 2, since it changes the same paths.

## Not checked

Real hardware, two real queue families, a real device loss, Windows and macOS. The full `xtask ci` was
not rerun here; its result is taken from the recorded run. The parts #1141 fixed were checked by the
reproductions and by reading the submit, staging, copy and allocation paths, not line by line again.
