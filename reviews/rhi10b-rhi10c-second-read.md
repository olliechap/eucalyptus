> Superseded by `reviews/rhi37-rhi10-done-ruling.md`: this read an older tree, and #1141 fixed most of
> what it lists. Kept because that file cites its numbering.

# RHI-10b and RHI-10c protected-area approvals: delegated review by the Decision Maker, 2026-12-23

Read at `main` 5def4525e. Reviewer model: `claude-opus-5-6` (Claude Opus 5.6). The delegation names
Opus 5.5, which the session could not select. Paths are under
`engine/crates/rendering/euc_rhi_vulkan/src/` unless they start with `euc_rhi/`.

| WP | Item | Ruling | Why |
|---|---|---|---|
| 10b | TLSF allocator, property and churn tests (`tlsf.rs`) | **APPROVE** | No fault found; 1.8 M extra fuzz operations clean |
| 10b | `unsafe` in `memory.rs` (allocate, free, budget) | **APPROVE WITH CONDITION** | Condition: B8 (an allocation can exceed its heap) |
| 10b | `unsafe` in `resources.rs` | **HOLD** | B1, B3, B4, B8: four SAFETY claims are false |
| 10b | `unsafe` in `command.rs` (pools, barriers) | **APPROVE WITH CONDITION** | Pool blocks are sound. Condition: B1 (`full_barrier`'s "live image") |
| 10b | `unsafe` in `caps.rs` | **APPROVE** | Read-only queries on a live instance, chains gated on 1.3 |
| 10b | Freed memory is never reused before its serial completes | **HOLD** | False: B1, B3, B4 |
| 10b | Memory types and block sizes on a discrete GPU | **LEAVE TO A PERSON** | Not done; stays on record |
| 10c | `unsafe` in `memory.rs` mapping; `MappedPtr` `Send`/`Sync` | **APPROVE** | One mapping for the memory's life; one owner per range |
| 10c | `unsafe` in `staging.rs` | **APPROVE WITH CONDITION** | The host write is sound. Condition: B5 (`destroy_chunks`' claim) |
| 10c | `unsafe` in `uploads.rs` (one block) | **APPROVE** | Sound; its comment gives the wrong reason (N1) |
| 10c | `unsafe` in `copy.rs`, and the copies' part of `command.rs` | **HOLD** | B1, B2, B3, B5, B7: "`dst` is live" and "the region is in the mip" are false |
| 10c | No chunk is reused before its serial completes | **HOLD** | False when a submit and `end_frame` overlap: B5. `StagingCore` itself is right |
| 10c | An in-place write never races a submit | **APPROVE** | Check and write are under the submit lock; RHI-12 must note bind-group uses, as already recorded |
| 10c | Queue families and ReBAR on a discrete GPU | **LEAVE TO A PERSON** | Not done; stays on record |

**Neither WP may be marked `done`.** Eight defects (B1 to B8) block. Five of them (B1, B2, B4,
B7, B8) crash or reach invalid Vulkan from single-threaded safe calls. The exposure today is nil outside tests:
nothing in the engine uses this backend yet, and `wgpu` stays the backend games run on.

## May these be delegated?

Yes, except the hardware checks.

- `agents/protected-areas.ron` gives `euc_rhi*` to the `architect` role. `agents/people.ron` has
  no holder for it.
- The module spec's "Human review required" lists native `unsafe` and the memory allocator. It does
  not say a delegated review falls short. Where a review must be a person's, the text says so:
  MEM-25 ("A delegated agent review does not meet this") and AGENTS.md on `ml-kem`.
- README §7.3 asks for a SAFETY comment and a Miri or loom test per block. It names no reviewer.
- Precedent: RHI-10a's `unsafe` allowance was approved by a delegated architect review, which also
  accepted lavapipe under the Khronos layer in place of Miri. The `unsafe` in `reads_uring.rs`, under
  the same heading in its own spec, was approved by delegation too (`io-streaming.md`:489).

## How it was checked

All the code named was read. Tests ran in a scratch copy, on lavapipe with the Khronos layer; no
tracked file was changed.

- Existing tests pass: 30 unit, 91 CTS and 21 in `tests/vulkan.rs`; `staging_core` 7.
- The reproductions below are 13 added unit tests, kept outside the repository. The control
  (destroy after submit) is clean.
- RHI-40 records layer crashes on llvmpipe, so B1 and B7 were repeated with the layer off. B1
  crashed 5 runs of 5 and the control 0 of 5; B7 crashed 3 of 3. The stacks are inside lavapipe.

The existing tests miss these because each destroys a resource only after its submit, and lavapipe
has one queue family and runs copies in order.

## Blocking defects

### B1. Destroying a resource named by a recorded, unsubmitted list frees it at once
`resources.rs`:1050-1062 tags the resource with the newest *submitted* serial. A list that is
recorded but not submitted is not counted, and `Queue::submit` never checks that what its lists name
is still alive (`note_buffer_uses`, `resources.rs`:990, skips a dead handle silently).

**Scenario.** Record `copy_buffer(a, b)`, `finish`, `destroy_buffer(a)`, `poll`, submit. The submit
returns `Ok` and lavapipe crashes (SIGSEGV). In a second test the freed range went straight to a new
buffer, so on another driver the old list would overwrite it.

**False claims.** `copy.rs`:256 ("a destroyed one is freed only after the submit that uses it
completes") and `resources.rs`:1099. The same window is open between a handle lookup and the `vkCmd*`
call when another thread destroys and polls.

**Fix.** A list pins the buffers, textures and heaps it names from lookup until it is dropped or its
serial completes; collection skips pinned entries. Alternatively, refuse at submit a list naming a
retired resource, with the check atomic against collection; the lookup window still needs closing.

### B2. An upload can be queued into a buffer that is already freed
`uploads.rs`:58-120 looks the buffer up, then queues a raw handle later
(`staging.rs`:259-287) without looking again. `upload_region` does the same for images.

**Scenario.** In `write_buffer_with`, the fill runs between the two. A fill that calls
`destroy_buffer` and `poll` leaves a copy into a destroyed `VkBuffer`; the next submit crashed inside
the layer at `copy.rs`:137. Another thread's destroy and poll in the same window does it as well.

**Fix.** Resolve the handle again under the ring lock when the copy is queued, or hold B1's pin.

### B3. A pending destination waits for the wrong serial on multi-family GPUs
`retire` waits for `submitted + 1`, assuming the next submit carries the pending list. Only a
graphics-family submit does (`queue.rs`:581-588).

**Scenario.** On a GPU with a dedicated compute or transfer family: `write_buffer(b)`,
`destroy_buffer(b)`, submit on the copy queue, `poll`. `b` is freed while its copy is still pending,
and the next graphics submit records it. A new texture's first layout move has the same problem.
lavapipe cannot show it end to end; with the serial advanced by hand, `b` was freed with the copy
still queued.

**Fix.** Keep pending destinations out of the retire list until the submit that takes the list tags
them with its own serial.

### B4. A transient heap is freed under a placed texture that is still pending
A placed texture's layout move is pending, so `destroy_texture` waits one extra serial.
`destroy_transient_heap` does not (`resources.rs`:1053 matches only buffers and textures).

**Scenario.** `place_texture`, `destroy_texture`, `destroy_transient_heap`, `poll`, submit. The heap's
memory is freed first and the layer reports VUID-VkImageMemoryBarrier2-image-01932 ("previously bound
memory was freed").

**False claim.** `resources.rs`:1123 ("at serials no later than this one"). In addition,
`place_buffer` and `place_texture` bind before they record the placement, so another thread can
destroy the heap in between.

**Fix.** A heap retires no earlier than the last resource placed in it; count the placement before
binding.

### B5. A submit can read a staging chunk that has been reused
`Queue::submit` compares the staging frame at `queue.rs`:481, before it takes the submit lock at
:548. `end_frame` can run in between: it tags the chunk with the older serial, and the chunk retires.

**Scenario.** Holding the submit lock to order the two threads: a slice of 7s is recorded, the
submitting thread passes the frame check, the frame ends, and the chunk is reused for 9s. The submit
returned `Ok` and the buffer received 9s. An over-cap chunk would be destroyed instead, which is a
use after free.

**Fix.** Make the frame check after taking the submit lock. `euc_rhi/src/queue.rs`:582 has the same
order; `wgpu`'s own mapping check should refuse that submit, but move it too.

### B6. Two staged writes to one range have no order
`copy.rs`:114-150 records every pending copy with no barrier between them. Vulkan gives overlapping
copies in one command buffer no order without one.

**Scenario.** `write_buffer(b, 0, ones)`, then `write_buffer(b, 0, twos)`, then a submit. On a real
GPU either value may land, which breaks the WP's promise that "two writes to a range always land in
order". With synchronisation validation on, the layer reports SYNC-HAZARD-WRITE-AFTER-WRITE, and the
repository's own `a_write_after_a_staged_one_waits_for_it` fails on it.

**Fix.** Record a barrier before a pending copy whose destination overlaps one since the last barrier
(or, more simply, names the same resource). Run the staging tests with synchronisation validation.

### B7. An upload region that wraps passes the bounds check in release builds
`euc_rhi/src/staging_core.rs`:769 adds `x + w`, `y + h` and `z + d` as unchecked `u32`. The workspace
sets no release overflow checks.

**Scenario.** `write_texture` with origin z = `u32::MAX` and depth 1. With overflow checks off for
the two RHI crates it returns `Ok` and lavapipe crashes in `memcpy`. With them on it panics instead
of returning an error.

**Fix.** `checked_add`, as RHI-28 did for the ring's sizes, with tests for each axis.

### B8. Creation calls that reach Vulkan outside its rules
Each was accepted by the safe call. The layer reported:

| Call | Rule broken | Where |
|---|---|---|
| `create_transient_heap(1 << 45)` | VUID-vkAllocateMemory-pAllocateInfo-01713 | `memory.rs`:354, 393 |
| D1 texture, 4x1024, 11 mips | VUID-VkImageCreateInfo-mipLevels-00958 | `resources.rs`:349 (counts the height a D1 image drops) |
| 4-sample `STORAGE` texture | VUID-VkImageCreateInfo-usage-00968 | `plan_image` (the feature is supported but not enabled) |
| `create_buffer(u64::MAX)`, overflow checks off | VUID-VkBufferCreateInfo-size-00912 | `resources.rs`:309 wraps to 0 |

By reading, the first also applies to `allocate`: after an out-of-memory it tries the next memory
type without comparing the size with that type's heap, so a 1 GiB resource can be asked of the
256 MiB BAR window.

**Fix.** Check the size against each candidate's heap; use the image's real extent for mips; refuse
multisampled storage or enable the feature; use checked rounding.

## What held up

- **TLSF.** Search rounds up to a class whose every block fits, so padding always fits
  (`tlsf.rs`:73-79, 158-229). Splits and merges keep "no two free neighbours". A separate fuzz ran
  3,000 ranges, 256 bytes to beyond the 8 TiB clamp, with alignments to 2 MiB: no overlap,
  misalignment, overrun or leak, and no refusal with twice the room free.
- **Buffers and images** use separate block lists, so `bufferImageGranularity` does not arise in blocks.
- **Mapping.** Mapped once, whole, from a host-visible type; a failed map frees the memory. Uploads and
  in-place writes use only coherent types.
- **The staging write** (`staging.rs`:417). A chunk leaves the open state only through a submit that
  waits for its writers, so no writer outlives its chunk.
- **In-place writes** (`uploads.rs`:148-179). The last-use check, the pending check and the write
  share the submit lock, and a submit notes its uses under it. B1 must be fixed for this to cover a
  stale list that names memory since given to another buffer.
- **Command pools** are reset only when never submitted or complete. The lost-device case is RHI-37's.

## Not blocking

- **N1.** `uploads.rs`:164 says a later collect keeps the buffer alive. The real reason is that
  `retire` needs the submit lock this call holds. Correct the comment.
- **N2.** `candidates` does not exclude AMD's device-coherent memory types, which need a feature this
  device does not enable. By reading only; reachable on an out-of-memory fallback, and in
  `allocate_heap`, which passes no type bits. Exclude them.
- **N3.** A failed submit drops the pending list, including new images' first layout move, so those
  images are later used in the wrong layout. Keep the list for the next submit.
- **N4.** `copy_buffer_to_texture` ignores the queue family's `minImageTransferGranularity`, allows
  depth copies on a queue without graphics, and does not bound `rows_per_image` at depth 1. RHI-11
  should take the first two before the copy queue is used for images.
- **N5.** `memory.rs`:493 says "Cannot happen". It can, on a heap under 1 GiB whose block size is not
  a power of two and was halved. The code handles it; the comment is wrong.

## Follow-up work packages

Numbers are the next free on `main`; whoever records this should confirm them.

- **RHI-44, "Vulkan resources outlive every list and upload that names them"** (P4, M; depends on
  RHI-10c at `review`): B1 to B5. Tests: each scenario above, with the layer on and off, and a queue
  plan with a second family simulated for B3.
- **RHI-45, "Vulkan uploads are ordered, and sizes and regions checked"** (P4, S; depends on RHI-10c
  at `review`): B6 to B8, N1 to N3 and N5. Tests: each scenario, the B7 and B8 overflow cases with
  overflow checks off, and the staging tests under synchronisation validation.

Both should land before RHI-10d and RHI-11, which add more raw handles to the same paths. Like
RHI-37, they start while the WPs they fix are at `review`.

## What each WP still needs before `done`

**RHI-10b**
1. RHI-10a `done`, which waits for RHI-37.
2. RHI-44, and RHI-45's B8.
3. A fresh protected-area review of `resources.rs` and of the "never reused" item, which may be
   delegated. The two conditional items close when their conditions are met.
4. The discrete-GPU check (BAR window and ReBAR), done or formally carried as RHI-10a's was to VER-23.

**RHI-10c**
1. RHI-10a and RHI-10b `done`.
2. RHI-44 and RHI-45.
3. A fresh review of `copy.rs`, the copies in `command.rs`, and the chunk-reuse item.
4. The discrete-GPU check (dedicated compute and transfer families, ReBAR), done or formally carried.
   B3 and B6 are the failures that hardware would have shown.

No hardware check was done for this ruling.
