# RHI-10d: re-read of the fixes (delegated)

Decision Maker, 2026-12-23, under Ollie's standing instruction. Read by **Opus 5.6
(`claude-opus-5-6`)**, as a separate Decision Maker subagent of the implementer's session (also
Opus 5.6). The task quotes Ollie's message in the project chat that moves the Decision Maker to
Opus 5.6; I did not look the message up. Read at `26db4ed` against `6870775` and the first read,
`reviews/rhi10d-safety-ruling.md`. No code in the repository was changed and nothing was pushed. This
is the architect's protected-area read, given as a delegated read. It is not a person's review.

I also built `euc_rhi_vulkan` in a temporary worktree, since removed, on lavapipe with the Khronos
layer (1.3.275) on. At `26db4ed` the unit tests (69), the CTS target (182) and `tests/vulkan.rs` (21)
passed, but one unit test is unreliable (F3). Findings marked **reproduced** were shown there with
throwaway tests; the rest are from reading.

## Verdict

**RHI-10d is not signed off at `26db4ed`.** M1 and M3 are fixed. H1 is fixed for the case the first
read gave, but a buffer that shares its handle's number with a texture still escapes it (F1). The same
mistake is in RHI-10c's uploads, where plain single-threaded code loses a write every time. M2's three
cases are fixed, and one more of the same kind is left (F2). All the fixes wanted are a few lines.

| Part | Verdict |
|---|---|
| H1: `Reads::buffers`, `note_buffer_uses` in the submit | Right as written, but **held for F1** |
| M1: `Timeline::queue_waits`, `carried_at`, the `SAFETY` text at `queue_submit2` | **Signed off** (architect, delegated) |
| M2: `plan_image` (1D), `image_to_image`, the rows check | The three cases are fixed; `rows_problem` is **held for F2** |
| M3: `read_in_place`'s submit | **Signed off** (architect, delegated) |
| L1: `put_back_inits`, refusing a batch whose pending list was not recorded | **Accepted**, with F4 and F5 to fix or record |
| `Wakers` in `readback_core.rs`, shared with `wgpu` | **Signed off** (architect, delegated) |
| `memory.rs`, the atom comment | **Signed off** (architect, delegated) |
| `uploads.rs`, `write_direct`'s `SAFETY` text | Still false: **held for F1** |
| The changed test, `a_far_wait_for_uploads_moves_up_to_a_later_value` | **Accepted**: it still tests what it says |

**RHI-10c is affected.** Its sign-off in `reviews/rhi37-rhi10b-rhi10c-reread.md` says its no-race
person check is met. F1 shows it is not, so RHI-10c should not be marked `done` until F1 is fixed.

Before sign-off: F1, F2 and F3 fixed, a re-read of those changes only, and the full `xtask ci` passing
at the merged head with the Khronos layer clean.

## Findings

### High

**F1. A buffer and a texture can have the same `RawHandle`, so a buffer's use goes unrecorded and an
in-place write races the GPU. Reproduced, 20 of 20 tries, on one thread.**
`staging.rs:284`, `upload_buffer` (from RHI-10c); `readback.rs:224`, `alloc_pending` (new here).

`RawHandle` is an index and a generation, with no type. Buffers and textures come from separate pools
that both start at `#0v1`, so the first buffer and the first texture compare equal. Both rings keep
one set for the two kinds, and add a buffer to `pending_buffers` only if the set did not already hold
its handle. If the texture is there first, the buffer is left out and its last use is never set.

- **Uploads.** Create a texture. Create a `DeviceUpload` buffer in ReBAR or unified memory. Write 1s
  to it: the texture's waiting layout move holds the handle, so the write is staged and the buffer is
  not listed. Submit. Write 2s: `write_direct` sees last use 0 and writes in place, then the first
  copy lands on top. The buffer holds the 1s, with no error. A partly finished copy could leave a mix.
- **Reads (H1 again).** One thread's `read_texture_async` and another's `read_buffer_async` wait in one
  pending list, with equal handles. The buffer's last use stays 0, a later `write_buffer` lands
  under the copy, and the read returned the later bytes as `Ok`. Reproduced by holding the submit
  lock while both queue.

`write_direct`'s `SAFETY` comment ("No submit that has not completed uses the buffer") is false in
both cases. `put_back_inits` puts texture handles back into the same set, so it adds chances to hit it.

Fix wanted: make the pending sets tell the kinds apart (key them by `Placed`, or keep one set for
buffers and one for textures), in both rings and in `is_pending_dst` and `is_pending_src`. As a trial I
listed the buffer whenever `pending_buffers` did not hold it, and all the failures went away. Typed keys
are better, because F4's fix needs them. Add a test for each ring that asserts the two raw handles
are equal and fails without the fix.

### Medium

**F2. A copy with `bytes_per_row` of 2^31 or more still reaches the driver invalid. Reproduced.**
`copy.rs:205`, `rows_problem`. This is M2's third case in the other direction: with one row and one
layer, the size check never uses the pitch. A one-row region with `bytes_per_row` 2^31 is accepted by
`copy_texture_to_buffer` and `copy_buffer_to_texture`, and the layer reports
VUID-vkCmdCopyImageToBuffer-bufferRowLength-09108 and VUID-vkCmdCopyBufferToImage-bufferRowLength-09108
(a row of more than 2^31 - 1 bytes). 2^31 - 256 is clean. Refuse a `bytes_per_row` above
`i32::MAX`, and add it to the bad copies test. The first read missed this too.

**F3. `a_read_waits_for_every_other_queue` fails at random: 23 of 60 runs at `26db4ed`.**
`queue.rs:1260`, failing at `:1292`. The code is right; the test is not. The block this commit added
calls `update_buffer`, which can grow the staging ring. That polls the GPU, which may have finished
the read by then, so the later submit rightly waits for nothing. `xtask ci` cannot pass reliably with
it. Keep the read's submit running, or make its serial look unfinished as the far-wait test does. The
earlier assertions in the loop have the same weakness. The other five tests this commit added or
changed in `queue.rs` and `readback.rs` that I repeated passed 60 of 60.

### Low: fix or record in the WP; not blocking

**F4. A new texture written and destroyed while another thread's submit is being refused leaves a copy
with no layout move. Reproduced, by running the submit's steps by hand.** `staging.rs:526`,
`put_back_inits`. Thread A's submit takes the texture's `Init`. Thread B writes the texture, then
destroys it. A is refused and leaves the `Init` out, because the handle no longer resolves. B's copy is
still pending, and the next submit runs it on an image still in `UNDEFINED`. The layer reports the
layout. A pending read of the texture has the same gap. The memory is safe, because the image waits
for that submit. Fix: also put the move back when either pending list still names the texture. That is
safe only with F1's typed keys: today an equal buffer handle could bring back a freed image.

**F5. A device lost while the pending list is recorded is reported as out of memory. Reproduced.**
`queue.rs:1102`. If another thread's wait loses the device after the submit's check, the encoder gets no
command buffer, `unrecorded` is true, and the submit returns a `Validation` error reading
"vkQueueSubmit2: A host memory allocation has failed" instead of `DeviceLost`. `vkQueueSubmit2` was
never called, and the log does not say why, though the comment says it does. Nothing unsafe follows.
Return the lost error if there is one, and otherwise a message that names the pending list.

**F6. No test covers the refusal of a batch whose pending list was not recorded.** Removing it fails
no test, so `rhi.md`'s "each with a test that fails without the fix" is not true of it. I forced the
failure in a throwaway test and it behaves correctly. Add a small one. The twelve other
breakages I made of this commit's fixes each failed a test.

## The questions

1. **Are the five fixed?**
   - **H1**: yes for every list and read whose buffer is listed, under the submit lock, on every
     queue and thread. Not for a buffer F1 leaves out. A refused submit notes nothing, rightly.
   - **M1**: yes. A carrier waits for the newest work of every other queue, so waiting for the newest
     carrier covers all the older ones. Later work on the carrier's own queue is ordered by the full
     barriers at the ends of the uploads' and reads' lists. Queues of another family carry nothing
     but still wait. A refused or lost submit does not become the carrier.
   - **M2**: the three cases, yes, for both copy directions and for placed textures. F2 is a fourth.
   - **M3**: yes. The error comes back and the claim is released. A lost device gives `DeviceLost`.
     See N1 for an upload that another thread's submit lost.
   - **L1**: yes, for repeated refusals, destroyed images and lists that could not be recorded. F4
     is the one gap.
2. **New faults?**
   - `queue_waits`: none. Each wait is at or below a value already submitted on that semaphore, and
     each batch waits only on earlier serials, so no wait precedes its signal and no cycle can form.
     `make_room` waits only for such batches, so it ends. A wait for a queue's newest signal, or one
     moved up to within the limit of it, is within the limit of the current value and of every wait
     and signal outstanding. A stale `completed_cached` is only ever too low, which costs a wait that
     is already met.
   - `put_back_inits`: an image is never moved twice. Vulkan leaves everything a batch names untouched
     when `vkQueueSubmit2` fails with anything but a device loss, and the move goes back under the
     submit lock, so no other submit runs in between. A freed or reused image is not put back: the
     handle must resolve, and a destroy after that sees the pending list. All moves are recorded
     before all copies, so their order in the list does not matter. For placed textures see N2.
   - Refusing the whole batch: chunks, reads, pools and fences all end as after a driver's refusal.
   - `read_in_place`: the claim is made before the submit and no lock is held across it. The lock order
     is unchanged.
   - `Wakers`: no wake is lost. A read registers before it checks, and landing changes the state before
     it collects the wakers. No waker is dropped under the lock now. `wgpu` gets the same behaviour.
   - A throwaway fuzz found nothing else. It ran 30 seeds of 300 steps on three timelines, with value
     limits of 1, 2, 5 and 2^31, and 1,217 failed steps from refused submits and command buffers made
     to fail. F1's trial fix was in, and every wait was checked against the limits. A
     three-thread run without refusals was also clean.
3. **`SAFETY` text.** `queue_submit2`: matches the code. `copy.rs`: matches, except the row length (F2)
   and "moved there by an earlier pending list" in F4's gap; `copy_texture`'s could also name the 1D
   rule (VUID-vkCmdCopyImage-srcImage-07743). `memory.rs`: the comment is now right. `uploads.rs`: false
   until F1.
4. **The changed test.** Sound. The made-up batch had to come after the uploads' submit, which would now
   wait for it for ever. The test still has the uploads at serial 1, 30 signals, a limit of 8, and a
   wait at 22. It fails if the move-up, the later wait, or the uploads' part of M1 is removed.

## Notes, not blocking

- N1: If another thread's submit takes a readback buffer's upload and is refused, a read in place that
  follows returns the old bytes as `Ok`. A read through the ring does the same. The refused submit's
  caller gets the error and the log says uploads were dropped. This is RHI-10c's accepted rule, not M3,
  but `write_buffer`'s rustdoc should say so.
- N2: From reading, and older than this commit: a placed texture's `Init` runs at the front of the next
  graphics submit, even if that submit still uses what the texture overlaps, before the caller's
  aliasing barrier. A move from `UNDEFINED` may destroy those bytes on real hardware, though
  `place_texture`'s rustdoc allows that use. After a refusal, the move can also come later than
  another family's work in the same memory. Record it for RHI-11.
- N3: Comment lines over 100 columns: `memory.rs:296` (new here) and `staging.rs:270`.
- N4: `rhi.md` says an in-place write "never lands under the copy" and that every breakage fails a test.
  Correct both with F1 and F6.

## What I could not check

- Two real queues or two families, real device loss, and non-coherent memory. lavapipe has none.
- The full `xtask ci`, and `euc_rhi`'s own tests on `wgpu`. I ran neither.

## Only a person can

Run the VER-23 hardware checks: a discrete GPU with separate compute and transfer families and the
layer on, one with ReBAR (F1's and H1's path), and one whose readback memory is not coherent, if one can
be found. Mark the WPs `done`, or leave it to the delegated sweep. Take this review back.
