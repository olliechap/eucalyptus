# RHI-10d: second re-read, of the fixes in `35be623` (delegated)

Decision Maker, 2026-12-23, under Ollie's standing instruction. Read by **Opus 5.6
(`claude-opus-5-6`)**, as a separate Decision Maker subagent of the implementer's session (also
Opus 5.6). Read at `35be623` against `26db4ed`, `reviews/rhi10d-reread.md` and the code the change
touches. No code in the repository was changed and nothing was pushed. This is the architect's
protected-area read, given as a delegated read. It is not a person's review.

I also built `euc_rhi_vulkan` in a temporary worktree, since removed, on lavapipe with the Khronos
layer (1.3.275) on. At `35be623` the unit tests (72), the CTS target (182) and `tests/vulkan.rs` (21)
passed. The five tests this commit added or rewrote passed 60 of 60 runs, and the whole unit test
binary 15 of 15. Findings marked **reproduced** were shown there with throwaway tests; the rest are
from reading.

## Verdict

**F1 to F6 are fixed, and everything `35be623` changed is signed off** (architect, delegated).

**RHI-10d as a whole is not signed off yet, for one must-fix found beside the change (G1).** It is
older than this commit and not caused by it: a transient heap's memory can be freed while a pending
copy into it still waits. It crashes the process from safe code. The fix is to swap two lines in two
functions. If G1 is fixed exactly as written below, with its test, **RHI-10d is signed off with no
further read**. Any other fix needs a read of that fix only.

| Part | Verdict |
|---|---|
| F1: typed keys in both rings, `Device::retire` | **Signed off** |
| F2: `rows_problem` | **Signed off** |
| F3: `Held` and the two queue tests | **Signed off**; the gate is reliable again |
| F4: `put_back_inits` | **Signed off** |
| F5, F6: a batch whose pending list was not recorded | **Signed off** |
| `write_direct`'s `SAFETY` text | **Signed off**; true on a live device (G2 for a lost one) |
| `destroy_buffer`, `destroy_texture` (not in this commit) | **Must fix: G1** |

**RHI-10c's no-race person check is met** (architect, delegated): no chunk is reused before its serial
completes, and an in-place write never races a submit. RHI-10c should still not be marked `done`
until G1 is fixed, because G1 is about its pending uploads. **RHI-10b is affected too**: the earlier
re-read called its H2 (a heap waits for pending uploads) met, and G1 is a hole in that fix.

All of this is on condition that the full `xtask ci` passes at the merged head with the Khronos layer
clean.

## Must fix

**G1. A heap can be freed under a copy that is still pending. Reproduced: a segmentation fault in 4 of
4 runs, using only ordinary safe calls on two threads.** `resources.rs`, `destroy_buffer` (`:701`) and
`destroy_texture` (`:774`). High.

Both functions take the resource out of the placement tracker (`unplace`) before they put it on the
retired list (`retire`). In between, `destroy_transient_heap` on another thread finds nothing placed
in the heap. It retires the heap and sees no retired entry waiting for the pending lists, so the heap
gets the newest serial and the next poll frees it. The resource then retires behind it, still waiting
for its copy. The next submit runs that copy into freed memory.

In the test, one thread destroyed a placed buffer that had a waiting upload. The other destroyed the
heap as soon as `is_placed` said false. In the three runs that recorded it, the heap was freed early
at rounds 62, 278 and 290, and each run then crashed. A waiting read or first layout move of a placed
resource goes through the same code. By reading, they have the same fault; I did not reproduce the
read.

Fix: in both functions call `self.retire(..)` first and `self.unplace(..)` after it. Until the entry is
on the list, the heap still counts the resource, so its destroy is refused with `Aliasing` and the heap
is kept, as the rustdoc says. I checked the consequences. No lock order changes, because neither call
holds a lock across the other. A tracker entry that briefly outlives its resource only makes the heap
wait, and a list that uses the resource is refused anyway. As a trial, three runs of 20,000 rounds were
clean, and all 72, 182 and 21 tests passed.

Test wanted, for a buffer or a texture: place it, hold `lock_submitted()`, destroy it on a second
thread, and wait until its description is gone and a few milliseconds more. Destroy the heap on a third
thread, then let the lock go. Assert one `Aliasing` error and that `transient_heap_size` is still
`Some`. A trial of this failed at `35be623` and passed with the swap.

`euc_rhi`'s `wgpu` backend has the same order. I did not check whether it matters there.

## Can be recorded and done later

**G2 (low). A submit that loses the device notes no buffer uses.** `queue.rs:1151`, `uploads.rs:175`.
From reading. The code itself says the GPU may have started such a batch. A `write_direct` that passed
`alive()` before the loss and was waiting for the submit lock then finds the buffer unused and writes
it in place. The memory is alive, and no one can read the buffer back from a lost device, so no wrong
bytes come out. But "No submit that has not completed uses the buffer" is not true there. Return
`false` if the device is lost, checked under the submit lock, or say so in the comment.

**G3 (low). `Held`'s `Drop` unwraps a driver call.** `queue.rs:1313`. If a test were already failing and
the signal were refused, the second panic would abort the test binary and hide the other results. I
broke the wait on purpose and both tests failed cleanly, so this is only a possibility. It cannot make
a passing run fail.

**G4 (low). Docs.**
- The placed texture's layout move is recorded for RHI-11 only in RHI-10d's list. Add a line to RHI-11's
  own scope, as this commit did for timestamps in RHI-12.
- RHI-10b's item says a heap is freed only after the submit that carries the upload (H2). That is true
  only once G1 is fixed. Name G1 there.
- `rhi.md`'s F4 line runs past the file's usual width.

## The questions

1. **Are F1 to F6 fixed on every path?** Yes.
   - **F1**: every insert into and question of the two pending sets now names the kind: uploads to
     buffers and textures, first layout moves, moves put back, reads of both kinds, and `Device::retire`.
     The compiler enforces it, since the sets hold `Placed`. Putting the old fault back in either ring
     fails the new test.
   - **No other set or map mixes the kinds.** The readback ring's `reading` and `writing` maps and a
     list's `host_writes` and `buffer_uses` hold buffers only; `texture_uses` holds textures only; both
     `pending_buffers` lists hold buffers only; `Retired` and the placement tracker are typed.
   - **F2**: both copy directions go through the check. Uploads and reads through the rings use their own
     row length, bounded by the texture's width.
   - **F3**: the made-up batch cannot finish, so the assertions no longer depend on timing.
   - **F4**: both halves, for a waiting upload and a waiting read. Removing either fails the test.
   - **F5**: the only driver calls that make a command buffer cannot themselves report a lost device, so
     another thread's loss is the only case, and it is covered.
   - **F6**: the refusal now has a test that fails without it.

   Ten deliberate breakages of these fixes and the checks around them each failed a test.
2. **Does `put_back_inits`' two-step check hold? Yes.**
   - *The answer cannot change between the steps.* The first step sees, under the staging lock, that the
     handle is dead. Uploads and reads check the handle under their ring's lock before they queue, so
     none can be added after that ring was asked. Only a submit clears the lists, and the submit lock is
     held throughout.
   - *It cannot put back a move for freed memory.* A move is put back only if the handle is live or a list
     filled since the submit began names it. In both cases the texture's destroy has not yet got the
     submit lock, so it is not on the retired list and cannot be collected. When it does get the lock, it
     finds the move in the pending list and waits. A texture whose destroy finished before the submit is
     in neither list, so its move is dropped. A reused slot has a new generation. For a placed texture the
     image is safe for the same reason, but its heap is not, until G1 is fixed.
   - *It cannot move an image twice.* The refused batch never ran, each image has one move, and it was
     taken out of the list before it is put back. A lost device puts nothing back.
   - *No new deadlock.* The two ring locks are never held together.
3. **`SAFETY` and the hooks.** `write_direct`'s comment is now true on a live device: every buffer a
   submit uses is noted, whatever texture shares its number, and waiting uploads are found by kind. See
   G2 for a lost device. `Held`, `unrecorded_next_submit` and `lose_while_recording` are all under
   `#[cfg(test)]`, so no shipped build has them. `Held`'s signal is sound where it is used: in the first
   test the later submit on a held queue waits, through the read, for the batches to be let go, and in
   the second nothing is submitted on the held queue.
4. **Docs.** What the commit added is true, including the test counts and `write_buffer`'s new text on
   refused submits. I did not recount the forty-one breakages. The gaps are in G4.

The notes N1 (rustdoc), N3 (long lines) and N4 (`rhi.md`'s claims) of the last read are done. N2 is
recorded, with G4's addition.

## What I could not check

- Two real queues or two families, real device loss, and non-coherent memory. lavapipe has none.
- The full `xtask ci`, and `euc_rhi`'s own tests on `wgpu`. I ran neither.

## Only a person can

Run the VER-23 hardware checks: a discrete GPU with separate compute and transfer families and the layer
on, one with ReBAR (F1's and H1's path), and one whose readback memory is not coherent, if one can be
found. Mark the WPs `done`, or leave it to the delegated sweep. Take this review back.
