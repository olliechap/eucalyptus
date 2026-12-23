# RHI-10d, Vulkan readback: protected-area and `unsafe` review (delegated)

Decision Maker, 2026-12-23, under Ollie's standing instruction. Read by **Opus 5.6
(`claude-opus-5-6`)**, as a separate Decision Maker subagent of the implementer's session (also
Opus 5.6). Read at `6870775` against its parent `0984c6a`. No code in the repository was changed and
nothing was pushed. This is the architect's protected-area read, given as a delegated read. It is
not a person's review.

The two earlier reads say the project rule asks for Opus 5.5 as the reader. The instruction given to me
names no model. If the rule still stands, the re-read of the fixes should be made by Opus 5.5.

Most of this is reading. I also built `euc_rhi_vulkan` in a temporary worktree, since removed, and
ran it on lavapipe with the Khronos layer (1.3.275) on: the unit tests pass (65), the CTS target
passes (182) and `tests/vulkan.rs` passes (21). Findings marked **reproduced** were shown there with
throwaway tests. The rest are from reading.

## Verdict

**RHI-10d is not signed off at `6870775`.** The person check "a read never sees bytes from before its
copy completed" holds for the ring, but a read can give bytes written after it (H1, M1), and an
in-place read can give old bytes as a success (M3). M2 lets safe calls send invalid commands to the
driver. All four fixes are small. A short re-read of the fixes is enough; the parts accepted below
need no second read unless they change.

| Part | Verdict |
|---|---|
| `euc_rhi::readback_core` and the `wgpu` glue over it | **Signed off** (architect, delegated), public module included |
| `unsafe` in `readback.rs`, `mapped.rs`, `memory.rs` (invalidate), `staging.rs` | **Signed off** (architect, delegated) |
| `unsafe` in `copy.rs` (new copies) | Not until M2 |
| `queue.rs` and `uploads.rs`: the submit's reads, and `write_direct`, whose `SAFETY` text this commit makes false | Not until H1 and M1 |
| Changed CTS tests | **Accepted**: nothing weakened, skipped or lost |

Before sign-off: H1, M1, M2 and M3 fixed, a re-read of those changes, and the full `xtask ci` passing
at the merged head with the Khronos layer clean.

## Findings

### High

**H1. A device-path read does not mark its source as in use, so an in-place write overwrites the bytes
under the GPU's copy. Reproduced, 20 of 20 tries.**
`queue.rs:1159`, `Queue::submit` (notes only `closing.buffers` and each list's
`buffer_uses`); `readback.rs:253`, `before_submit` (clears `pending_srcs` without handing it on);
`uploads.rs:173`, `write_direct`.

Sequence: a `DeviceUpload` buffer with `COPY_SRC` in ReBAR or unified memory holds 1s and is idle.
Earlier work keeps the GPU busy. `read_buffer_async(buffer)` submits its copy at serial S.
`write_buffer(buffer, 2s)` then runs. `write_direct` sees a last use older than S, decides no submit in
flight uses the buffer, and writes the mapped memory from the CPU. The copy at S then reads 2s. A
partly finished copy could give a mix. The read returns `Ok` and nothing is logged. It breaks the
contract the CTS tests as `an_async_read_does_not_see_later_work`, and it makes `write_direct`'s
`SAFETY` comment ("no submit that has not completed uses the buffer") false. The WP's own hand-over
from RHI-10c says "a read of a buffer should note it too"; it was missed and not recorded. In-stream
reads are not affected (`use_buffer` notes them).

Fix wanted: hand the pending list's source buffers to the submit in `Reads`, and call
`note_buffer_uses` on them at its serial, under the submit lock. I tried this and the failure went
to 0 of 20. Add a test with a `DeviceUpload` buffer and a busy queue that fails without the fix.

### Medium

**M1. Work submitted later on another queue is not ordered after a device-path read's copy.**
`queue.rs:987-1005`, the `queue_waits` choice, and `:1163`. From reading; lavapipe has one queue, so it cannot be shown here.

The submit that carries reads waits for every other queue's newest work, which is right for what came
before. Nothing covers what comes after.
- (a) `read_buffer_async(X)` is carried on graphics at S6 and returns. A list that writes X is then
  submitted on `AsyncCompute` or `Copy`, on another Vulkan queue, at S7. S7 waits only for
  `uploads_at`, which a read does not set, so the copy and the write race. The caller cannot order
  them with a fence, because the read's submit gives none.
- (b) Where the second queue is in the graphics family, `write_buffer(X)` after the read is staged and
  can be carried by S7 on that queue. That submit waits for S6 only if S6 also carried uploads, so
  the upload can land under the read's copy. The same gap lets an upload overtake any earlier work
  on the first queue that uses its destination. That part came with RHI-10c and the earlier reads
  missed it.

RHI-10c already orders uploads this way ("so they land before it as on one queue"); reads need the
same. Fix wanted: a submit that carries pending uploads **or** reads waits for the newest work of
every other queue, and records itself as the newest carrier; a later submit on another queue waits for
that carrier until it completes. Rename `uploads_at` to match and update the `SAFETY` text at
`queue_submit2`. Put the choice of waits in a function that takes the queues' states, so a unit test
can check it without a second queue.

**M2. Three safe calls send invalid copies to the driver. All reproduced.**
Each breaks the module's rule that "nothing invalid reaches the driver" and a `SAFETY` comment.
- `copy.rs:256`, `image_to_image`: `copy_texture` between a `D1` and a `D2` texture. The layer reports
  VUID-vkCmdCopyImage-srcImage-07743: without maintenance5, different image types must be one 2D and
  one 3D. Refuse any pair where exactly one is `D1`.
- `resources.rs:437`, `plan_image`: a `D1` texture of 64x4 is accepted and made as 64x1, but
  `mip_extent` still says 4 rows. `read_texture` then copies 4 rows from a 1-row image
  (VUID-vkCmdCopyImageToBuffer-srcImage-07979, -imageSubresource-07970 and -07972). The check is
  RHI-10b's, but the out-of-bounds read is new here. Refuse a `D1` texture whose
  height or depth is not 1.
- `copy.rs:72`, `image_copy` (`rows_per_image * bh`), let through by `rows_problem` (`:216`): `copy_texture_to_buffer`
  of an 8x8 BC1 texture with `rows_per_image` of 2^30 + 1. With one layer the rows check never uses
  that value. The multiply panics with overflow checks on; without them it wraps to 4 and the layer
  reports VUID-VkBufferImageCopy-bufferImageHeight-09102. `copy_buffer_to_texture` shares the code.
  Refuse a layout whose row count in texels does not fit `u32`.

Add each to `bad_texture_copies_never_reach_the_driver` or a test beside it.

**M3. An in-place read after a refused flush gives old bytes as `Ok`. Reproduced.**
`readback.rs:845`, `read_in_place`: `self.flush_uploads().max(self.submitted_serial())`.

Sequence: a `Readback` buffer holds 1s. `write_buffer(buffer, 2s)` returns `Ok` and waits in the
staging ring. `read_buffer(buffer)` flushes it, and the driver refuses the submit (out of host
memory). `flush_uploads` turns that into 0, so the read takes the newest serial and returns the 1s as
a success. A read through the ring in the same position returns an error. The only sign is in the
validation log.

Fix wanted: when uploads are pending, submit them from `read_in_place` and return the submit's error,
which releases the claim. Test it with `refuse_next_submit`.

### Low: fix or record in the WP; not blocking

**L1. A new image's move to `GENERAL` is lost with a refused submit. Reproduced.** `staging.rs`
(`before_submit`), `queue.rs` (the refused path); from RHI-10c, but reads now depend on it. Create a
texture, have the next submit refused, then `read_texture`: the copy names `GENERAL` while the image is
still `UNDEFINED`, and the layer reports it. Every later use of that texture is wrong too. The same
happens, with no "uploads were dropped" message, if the pending list's command buffer cannot be made
and the submit goes on. Either put the `Init` entries back in the pending list, or record it for
RHI-11, which will track layouts. If they are put back, do it under the ring's lock and only for
handles that still resolve: `pending_carried` has just given destroyed images a serial that may
already be complete, so a re-queued one would name freed memory.

## The questions

1. **`unsafe` blocks.** Apart from M2 and `write_direct` (H1), each block is sound and its comment
   matches. `try_take`: the slice or the claim keeps the memory, its range was checked, and no GPU
   write can reach it. `MappedBuffer` create and destroy follow their VUIDs on every error path, and
   a second destroy frees nothing. The staging chunk's move onto `MappedBuffer` changes nothing.
   `record_reads`: the source is live or retired at `WITH_PENDING`, and the slice's chunk is kept.
2. **Old, foreign or freed bytes.** For the ring I found no path to any of them.
   - A chunk's serial is given only once every list with a copy into it is submitted or dropped, and
     landing needs that serial complete across all queues.
   - In-place claims: every submit checks them under the submit lock, and the read takes its serial
     through that lock after claiming, so each writer is either skipped or waited for. The `writing`
     count closes the gap for staged writes.
   - Destroyed sources: the liveness check and the destroy's question both run under the ring's lock.
     The claim's pin keeps an in-place buffer, and handles are generational.
   - Dropped lists, refused submits, wrong-family lists and lists that could not be recorded all fail
     their reads. The chunks a refused submit carried are destroyed, not reused.
   - Device loss: chunks closed by the lost submit are never tagged, so they are never reused. Every
     read gives `DeviceLost`.
   - Teardown: every `Readback` holds the device, so none outlives it.
   - A submit off the graphics family closes only in-stream chunks and takes no pending list.
   - The exceptions are H1, M1 and M3.
3. **Host visibility.** Sound. Every command that writes readback memory sets `host_read`, and the
   next full barrier, or the one `finish` adds, carries `HOST` and `HOST_READ`; the pending uploads
   do the same. Invalidated ranges start on an atom, and end on one or at the end of a dedicated
   allocation. The CPU never writes readback memory directly, so an invalidate cannot lose a write.
   A chunk is reused only after its reads are taken, and its whole range is invalidated again when
   it next lands.
4. **Locks and wakers.** The order is submit, then retired, then a ring or the in-place set, then
   tables, then the allocator. I found no cycle and no nested table read lock. No waker is lost: a
   read registers before it checks, and landing changes the state before it wakes.
   `reads_dropped` wakes nobody, which is right, because a read it fails has not been returned to its
   caller yet. Wakers run under the submit lock only at a device loss, and dropping a fence, list or
   read there takes no submit lock.
5. **The shared core.** The move is faithful. Compared line by line, the old lines differ only in
   visibility, a derived `Default` and comments. `begin_submit_in_stream`, `land` and `state` are new.
   The one behaviour change on `wgpu` is the multisampled refusal. It also changes which error a
   multisampled `Depth24PlusStencil8` read gives, which does not matter. The public module is
   acceptable, on the same terms as `staging_core`: it says it is for backends only, and it exposes
   no `unsafe` and no `wgpu` type.
6. **CTS.** On `wgpu` every `needs!` arm keeps its tests. No `euc_rhi` test name was lost across the
   CTS and the two readback source files, and six were added. Two tests were split
   (`readbacks_reuse_chunks`, `in_stream_reads_validate`), and their checks are all still made. The
   zeros written first in four texture tests remove a reliance on `wgpu` clearing new textures, which
   those tests were not about.

## The recorded choices

- One chunk model for both backends: **accepted**.
- A pending list carried by the next graphics-family submit: **accepted**, with M1's ordering added.
- In-place reads that copy nothing, with a pin and skipped writers: **accepted**, with M3 fixed.
- A host barrier only in lists that write readback memory: **accepted**.
- Invalidating whole atoms, once a chunk, at landing: **accepted**.
- A refused submit fails its reads: **accepted**; M3 extends it to in-place reads.
- Refusing reads of multisampled textures on both backends: **accepted**.
- The `copies` area in the CTS: **accepted**.
- `TimestampReadback` carried forward: **accepted**, but the WP's goal names it and neither RHI-11's
  nor RHI-12's scope does. Add it to the one that builds timestamp pools.

## Notes, not blocking

- N1: `memory.rs:295`, `invalidate`: "blocks are whole atoms" is not always true, since a block's size
  can be a heap fraction that is not a multiple of 256. The code is still right, because the
  sub-allocator hands out only whole 256-byte units inside the block. Correct the comment.
- N2: `Wakers::remove` and `register` drop the old waker while holding the wakers' lock. If that waker
  were the last owner of a task holding another read, the drop would take the lock again and hang. It
  is unchanged from the `wgpu` ring and very unlikely. Moving the drop outside the lock fixes both
  backends.
- N3: An awaited in-stream read whose chunk was held back by another list, since dropped, lands only
  after the next submit, `end_frame`, `wait_idle` or `wait`; `poll` alone never lands it. This is the
  documented rule (RHI-26). `Readback::try_take`'s rustdoc suggests that `poll` is enough; say so there.
- N4: Buffers are `EXCLUSIVE`, so reading on graphics what another family wrote leaves the bytes
  undefined by the specification until RHI-11 moves ownership. This is already recorded under RHI-10c;
  name it under RHI-10d too, as it now decides what a read returns.
- N5: Over-long comment lines in `lib.rs`, the head of `copy.rs`, `tests/cts/main.rs`, and
  `euc_rhi/src/device.rs` (`READ_UNSUBMITTED`). Reflow them.

## What I could not check

- Anything needing two queues or two families (M1, the wait before a read, in-stream chunks written by
  two families). lavapipe has one queue; the tests' `foreign` switch only pretends.
- Stale bytes from a missing host barrier or invalidate. lavapipe's memory is coherent, so only the
  layer's range checks ran.
- A real device loss. Only the simulated one is tested.
- The full `xtask ci`, `euc_rhi`'s own tests on `wgpu`, and the "twenty-four deliberate breakages".
  I ran none of them.

## Only a person can

Run the VER-23 hardware checks: a discrete GPU with separate compute and transfer families and the
layer on, one with ReBAR (H1's path), and one whose readback memory is not coherent, if one can be
found. Mark the WP `done`, or leave it to the delegated sweep. Take this review back.
