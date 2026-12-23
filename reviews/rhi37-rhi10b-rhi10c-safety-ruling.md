# RHI-37, RHI-10b and RHI-10c: protected-area and `unsafe` review (delegated)

Decision Maker, 2026-12-23, under Ollie's standing instruction (decisions that would go to Ollie go
to a Decision Maker on Opus 5.5 at high effort). This read was made by **Opus 5.5
(`claude-opus-5-5`)**, in a session separate from the implementer's (RHI-37 was written by Opus 5.6).
Read at `origin/claude/project-thread-ddpsqw` (`8bee048`, RHI-37 on top of `main` 8e78c65); the
RHI-10b and RHI-10c files are unchanged by 8bee048, so they were read at the same tree. No code was
changed and nothing was pushed.

## 1. Does the delegation cover these reviews?

**Ruling: yes, as the architect's protected-area sign-off, recorded as delegated. It is not a
person's review, and the record must say so.**

- README §4.3 says `unsafe` code, allocators and RHI backends need a human gate "plus Miri/loom
  proof", principle 10 says merges to protected areas need human approval, and the module spec's
  "Human review required" lists all `unsafe` in native backends and the memory allocator. Read
  alone, those name a person.
- Ollie's project instruction sends "any decision or ruling that would otherwise go to Ollie" to the
  Decision Maker. A protected-area sign-off is such a ruling. The project has applied it this way
  for a month without Ollie reversing it: the `euc_rhi_vulkan` `unsafe` allowance itself (RHI-10a,
  "architect, delegated, 2026-12-08"), every `euc_rhi` sign-off from RHI-01 to RHI-36, and
  `euc_memory`'s allocator `unsafe` (`reviews/mem07-ruling.md`: "a protected-area review a
  delegated reviewer can give"; `reviews/mem24-ruling.md`).
- The one place a delegated read was refused, MEM-25, was where the text demands that a person
  reads a forked third-party C allocator line by line. Nothing here says that: the TLSF and
  `unsafe` person checks cite the same general "Human review required" list as every earlier
  `euc_rhi` sign-off.
- What the delegation does not reach: runs on hardware a person owns (a discrete GPU with a BAR
  window, ReBAR, dedicated compute and transfer families), which stay carried to VER-23; and
  marking `done`, which stays with a person or the delegated sweep.
- Miri/loom: Miri cannot run Vulkan FFI, and `tlsf.rs` has no `unsafe`, so Miri adds nothing
  there. The RHI-10a stand-in (lavapipe under the Khronos layer, BUILD-40 runs it) is extended to
  these packages, plus the threaded tests named below for the two lock-free protocols.

**For Ollie.** §4.3's row still says "Required" without naming the delegation (unlike the
Dependency row, which was amended to cite `reviews/build48-ruling.md`). Only Ollie can amend that
Decided text or take these reads back. Until then every sign-off below reads "architect, delegated
(Decision Maker, Opus 5.5)", never "reviewed by a person".

## 2. RHI-37 (`8bee048`)

**Verdict: accepted for `review` once C1 and C2 are met. C3 and C4 are asked for, not blocking.**

What I checked and found sound:

- **Value-difference checks.** A wait is measured from the fence's newest signalled value, which
  bounds it in both directions against the current value and every outstanding signal; a signal is
  measured from the lowest of `seen` (never above the current value) and the outstanding waits,
  including waits in the same submit. The cheap check first, the driver read only when the cache is
  too old, and the `wait(needed)` proof inside the lock ends at once because `needed`'s submit has
  finished. Correct.
- **The raise from the host (`make_room`).** The `SAFETY` text holds: with `pending` and `waits`
  empty, `reached` equals the semaphore's current value, because `pending` only drains through
  `note_reached` with the last pending serial or a counter read. Steps of at most the limit satisfy
  `-value-03260`. Raising to the newest submitted serial rather than the newest completed one is
  right: nobody can wait for a value in between.
- **The wait inside the submit lock.** Accepted. Every value waited for belongs to a submit already
  made, and no submit can wait on a value not yet promised, so the wait ends or the device is lost.
  It needs 2^31 submits during one batch, so no real frame meets it.
- **The wait for another queue's uploads moved up.** Sound: the later value is at most the newest
  signalled on that queue and covers the uploads.
- **The lost-submit path.** Pools retire at a serial that never completes and go with the device
  (`VUID-vkResetCommandPool-commandPool-00040`); staging chunks are tagged at that serial.
- `device.rs`'s queue priorities change is correct for kinds that share a queue.

Conditions:

- **C1 (must).** `Queue::submit` checks `lost_error()` only before it takes the submit lock. A
  thread that passed that check and was waiting on the lock goes on after a lost submit with
  `*submitted` unchanged, so it computes the lost submit's serial again. `vkQueueSubmit2` on a lost
  device may return success, which makes the comment "no other submit takes that serial" false.
  Re-check `lost_error()` right after taking the lock.
- **C2 (must).** The `queue_submit2` `SAFETY` comment cites `VUID-VkSubmitInfo2-semaphore-03882` as
  met, but the WP's own "Found, not changed" note says safe code breaks it two ways: one fence
  signalled twice in one submit, and two queues signalling one fence with rising values and no wait
  between them. RHI-11 is XL and far off, so close both now: refuse a fence named twice in one
  submit's signals (`FenceOrder`); and refuse a signal on a fence whose newest pending signal came
  from another physical queue and is not known complete, unless the same submit waits on that
  value. Add a test for each. Otherwise the comment claims a rule the code does not keep.
- **C3 (should).** The upload wait is pushed into `queues[at].waits` before `vkQueueSubmit2`. On a
  refused (not lost) submit the entry stays, tagged with a serial the next submit reuses. It is
  harmless, only too cautious, but push it after the submit succeeds.
- **C4 (should).** `make_room`'s host-signal `SAFETY` relies on `pending` and `waits` being empty.
  Add a `debug_assert!` of that before the loop.
- Noted, not asked for: `CommandList::retire` runs after the submit lock is dropped, so
  `in_flight` can be out of serial order. That only makes `collect` keep a pool longer (from
  RHI-10a).

## 3. RHI-10b (`memory.rs`, `tlsf.rs`, `resources.rs`)

**Verdict: not signed off yet. H1, H2, M1 and M2 must be fixed, with tests. The TLSF person check is
met (delegated).**

- **H1 (high; also RHI-10c). A resource destroyed before the list that uses it is submitted.**
  `retire` tags a destroyed buffer or texture with the newest serial already submitted. A list
  recorded earlier but not yet submitted takes a later serial. So: record `copy_buffer` into B,
  `destroy_buffer(B)`, `poll()` (collects, because the serial completed), then submit the list, and
  the GPU uses a destroyed buffer and freed memory. This breaks invariant 2. `submit` lets it
  through because `note_buffer_uses` skips missing handles without a word. The `SAFETY` comments in
  `copy.rs` ("a destroyed one is freed only after the submit that uses it completes") are false
  today. Fix: under the submit lock, refuse a list that names a buffer or texture whose handle no
  longer resolves (`InvalidHandle`, nothing submitted, as `wgpu` refuses a destroyed buffer). Lists
  must record their texture uses as well as `buffer_uses`. Checking under the submit lock closes
  the race, because `retire` reads its serial through the same lock. Test: record, destroy, poll,
  submit; the submit is refused and the layer stays clean.
- **H2 (high). A transient heap freed before a placed resource's pending upload or `Init`.** A
  placed resource with a pending staged write or layout move retires at `submitted + 1`, but the
  heap retires at `submitted`. Place buffer B in heap H, `write_buffer(B)`, destroy B, destroy H,
  `poll()`: H's memory is freed, and the next graphics submit copies into it. Fix: a heap retires at
  no earlier serial than the latest retire serial of anything placed in it. Keep that per heap, or
  check `is_pending_dst` for each resource that was placed there. Test the sequence above.
- **M1 (medium). Placing races destroying the heap.** `place_buffer` and `place_texture` check the
  heap in `placement_target`, bind, and only then `record_placement`, with no lock held across the
  three steps. Meanwhile `destroy_transient_heap` on another thread sees `placed_in == 0`, retires
  the heap, and a collect frees it, so the bind lands on freed memory. Fix: hold the `placed` lock
  from the check through the record, and have `destroy_transient_heap` check and retire under the
  same lock.
- **M2 (medium). Allocation rules not checked.** `VUID-vkAllocateMemory-pAllocateInfo-01713`
  (allocationSize at most the heap's size) and `-maxMemoryAllocationCount-04101` are never checked.
  A large dedicated resource or transient heap can exceed its heap, and many dedicated allocations
  can exceed the count (often 4096 on Windows drivers). Refuse with `OutOfMemory` before the call,
  and count live allocations.
- **L1.** A `STORAGE` texture with more than one sample needs `shaderStorageImageMultisample`
  (`VUID-VkImageCreateInfo-usage-00968`). The device does not turn that feature on, and
  `plan_image` does not refuse such a texture. Refuse it.
- **L2.** `MappedPtr::add` is a safe function that does unchecked pointer arithmetic on the
  caller's word. Make it `unsafe fn` with a `# Safety` section, or `debug_assert` the offset
  against the mapping's size.
- **L3.** `Tlsf::free` guards a stale `Allocation` only with `debug_assert`. In release, a stale
  `Allocation` whose block index was reused frees another owner's range. `MemAlloc`'s move
  semantics prevent this today, but make the offset and size check a real check that returns
  without freeing.
- **TLSF: sound in my reading.** It finds a list by rounding up to a whole class, so any block it
  finds fits size plus padding. The front pad and the tail are split off with in-use neighbours,
  freeing merges both neighbours, and the bitmaps follow the heads. The reference-model and churn
  tests are the right ones. Its person check is **met (architect, delegated)**.
- Sound: memory-type choice (upload only coherent; `DeviceUpload` mapped writes only on a coherent
  type), whole-block mapping freed by `vkFreeMemory`, `MappedPtr`'s `Send`/`Sync`,
  bind offsets and type bits (placed resources check the heap's type against `memoryTypeBits`),
  and the deferred free by serial, apart from H1 and H2.
- The person check "freed memory is never reused before its serial completes" is **not met** until
  H1 and H2 are fixed.

## 4. RHI-10c (`staging.rs`, `uploads.rs`, `copy.rs`)

**Verdict: not signed off yet. H1 (above), M3 and M4 must be fixed. L4 is asked for as the
§7.3 stand-in.**

- **M3 (medium; `euc_rhi::staging_core::check_texture_upload`).** `x + w`, `y + h` and `z + d` are
  unchecked `u32` additions, and the workspace sets no `overflow-checks`, so release builds wrap.
  An origin near `u32::MAX` passes the check and reaches `vkCmdCopyBufferToImage` with an
  out-of-range offset: a GPU write outside the image, into whatever shares its block. This reaches
  `write_texture`, `copy_buffer_to_texture` and `copy_staging_to_texture`. Use `checked_add`. It is
  `euc_rhi` code, so protected, but a small change, and it is approved here.
- **M4 (medium).** A list for a queue in another family (the dedicated copy or compute family on a
  discrete GPU) can copy into a new image before the graphics-family submit that carries the
  image's `Init` move to `GENERAL`. The copy's `SAFETY` says the image is in `GENERAL`, which it is
  not then. Until RHI-11, refuse texture copies in lists whose queue family is not the graphics
  family (or flush pending uploads before such a submit), and say so in the comment. Lavapipe has
  one family, so no test here can see this.
- **L4.** The two lock-free protocols have no threaded test: fills against `wait_for_fills` inside
  a submit, and `write_direct` against a submit. Add one lavapipe test each, with several threads
  staging while another submits and checking that no upload lands torn. Together with the layer
  runs, these are the Miri/loom stand-in for this package.
- Sound: a chunk's memory outlives its writers (only closed chunks are tagged, and a submit waits
  for their writers; open chunks are neither retired nor trimmed); fills run into scratch first,
  so user code never reads write-combined memory, and a panicking fill records nothing; slices are
  disjoint; upload memory is coherent; `write_direct` re-reads the buffer and checks its last use
  under the submit lock, and a concurrent destroy cannot free it then, because `retire` needs that
  lock; the pending list's destinations are kept one serial longer.
- Carried, as the WP already says: ownership of exclusive resources across families and layouts
  beyond `GENERAL` (RHI-11); the uploads' family rule and ReBAR writes on real hardware (VER-23).

## 5. Not read here

The 10b and 10c person checks also name new `unsafe` in `command.rs` and `caps.rs`. I read only the
parts of those files that RHI-37 touched. Those blocks stay open until another read covers them.

## 6. What happens next

- The Vulkan thread fixes C1, C2, H1, H2, M1 to M4 and L1 to L3 (C3, C4 and L4 too if it can), adds
  the tests, runs `cargo test -p euc_rhi_vulkan -p euc_rhi` under the Khronos layer and the full
  `xtask ci`, and records this ruling in `reviews/` and in each WP's Still open list.
- A short re-read of the fixes (the same delegated role) then signs off RHI-37's checks and
  `SAFETY` text, and the `unsafe` of RHI-10b and RHI-10c. RHI-10a stays held until RHI-37 is signed.
- Only a person can do the hardware runs carried to VER-23, mark the WPs `done` (or let the
  delegated sweep do it), and amend README §4.3 to name the delegation or take these reviews back.
