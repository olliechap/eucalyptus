# RHI-12c, Vulkan timestamps, breadcrumbs and loss reports: protected-area and `unsafe` review (delegated)

Decision Maker, 2027-01-02, under the standing instruction. Read by **Opus 5.6 (`claude-opus-5-6`)**
as a subagent of the implementer's session. Read at `97dcab51` against `843839c72`. No repository
code was changed. This is a delegated read, not a person's review.

**Run in the repository**, on lavapipe with the Khronos layer 1.3.275 and its synchronisation checks
on: `-p euc_rhi_vulkan` (123 unit tests, CTS 433, compute 21, draws 11, sprites 8, `vulkan.rs` 21,
`record_alloc` at 0) and `-p euc_rhi` (CTS 476, all others). All pass.

**Run in a copy outside the repository:**
- A random test of timestamps: writes from encoders, compute and render passes, one slot twice, resolves
  and in-stream reads of random ranges, device reads, lists submitted in another order, one in eight
  dropped, pools destroyed before their lists run. Every value read is compared to a model. 12,000
  seeds (663,248 operations): no wrong value, no layer message, nothing left waiting to be destroyed.
- 40 devices of 30 timed frames: every pass lands once, in order, and the readback ring is empty at the
  end. Half of them are lost with reads in flight.
- 60 devices with three threads recording, submitting and polling while a fourth loses the device: no
  deadlock and no layer message.
- Probes that reproduce R3, R5 and R6, and the fixes asked for in R2 to R6. With those fixes every
  suite of `euc_rhi_vulkan`, the loss unit tests of `euc_rhi` and the random tests pass with the layer
  clean.

**Not run:** `xtask ci`, a newer layer, any real GPU. Lavapipe has one queue, so nothing here ran on
two families. I did not recount the implementer's breakages.

## Verdict

**Signed off (architect, delegated) once R1 to R6 are fixed as written, each with its test where one is
asked for, and the text of N1 is corrected. No re-read is needed**, on condition that the gate passes at
the merged head with the layer clean. Any other fix needs a read of that fix only.

| Asked | Ruling |
|---|---|
| `timestamps.rs`: query reset, write, copy, and the pool's life | **Accept**, with N1 |
| `breadcrumbs.rs` | **Accept** once R1 to R5 are fixed |
| `pass_timer.rs` and `KeptRead` | **Accept** |
| Lock order and the loss path | **Accept** |
| `timer_core.rs`, `lost_core.rs`, `lost.rs` | **Accept** once R6 is fixed |
| The Choices | **Accept**, four with corrected text |
| The edited tests | **Accept** |

## Findings that block

Paths are under `engine/crates/rendering/euc_rhi_vulkan/` unless they say otherwise.

**R1. The breadcrumbs' buffer belongs to one queue family and is written by all of them. From
reading.** `src/breadcrumbs.rs:67`, `src/mapped.rs:31`.
`MappedBuffer::create` makes every buffer `EXCLUSIVE`. A block goes to a list of any family, and goes
from one family to another as lists come and go. A family that takes a range without an ownership
transfer finds its contents undefined. The contents are the zeroes the CPU wrote, which are what
`Queued` and `Started` are read from. The timestamp pools' buffer is `Concurrent` for this same reason.
Lavapipe has one family, so no test here can meet it.
- Fix: let `MappedBuffer::create` take the families that use the buffer, and make this one
  `CONCURRENT` over the distinct families of the device's queues, where there are two or more
  (VUID-VkBufferCreateInfo-sharingMode-00914, -01419), as `make_buffer` does. The rings keep what they
  have. Say it in the SAFETY comments of `mapped.rs` and `fill_mark`.
- Test: none can show it here. If the choice of sharing mode is made in a small function, test that on
  made-up families.

**R2. Nothing shows a mark to the CPU until the list that wrote it ends, and a list that hangs never
ends. From reading.** `src/breadcrumbs.rs:262`, `fill_mark`.
`host_read` puts the barrier to the host at the end of the list. In a real hang that barrier is never
reached, so Vulkan promises nothing about any mark of the list that matters, lost device or not. A GPU
that keeps the writes in a cache until a flush would report the whole list as `Queued`. The module's
text relies on drivers keeping host memory as it was, which says nothing of a write that has not got
there.
- Fix: right after each fill, record a memory barrier from `ALL_TRANSFER` / `TRANSFER_WRITE` to `HOST` /
  `HOST_READ`. It holds back nothing on the GPU but the host's view. **Keep `host_read = true` as well**:
  without the barrier at the list's end the layer reports `SYNC-HAZARD-WRITE-AFTER-WRITE` when a place is
  used again. I tried both.
- Correct the module comment. Add the second barrier to what VER-23 measures.
- Test: none can show it on lavapipe; say so in the Built text. `record_alloc` stays at 0.

**R3. A list that could not be recorded keeps its places, and another list then gets them.
Reproduced, by making `vkEndCommandBuffer` fail.** `src/command.rs:560`, in `finish`.
On that failure the pool goes back with its blocks, but the list keeps `places`, and it may still be
submitted (it runs nothing). The ring then holds places that belong to another list. In the probe the
pass that was never recorded was reported `Finished`.
- Fix: on that path set every one of the list's places to `None`, so its passes are `Unknown`.
- Test: a `cfg(test)` fault in `finish`; submit the broken list and another one, lose the device, and
  the first list's pass is `Unknown`.

**R4. A data race between two CPU threads on the words. From reading.** `src/breadcrumbs.rs:109`
(`progress`) and `:233` (`mark_begun`).
The snapshot reads the places of all 64 submits kept, the completed ones among them. Their blocks are
free, so another thread may be recording and clearing one with `write_bytes` at that moment. A volatile
read beside a plain write is undefined in Rust. The SAFETY comment names only the GPU as a writer. Nor
does a volatile read followed by an acquire load give the order that "the words before the serial" in
`loss()` needs on ARM.
- Fix: read and clear the words as `AtomicU32`: clear with `Release` stores, read with `Acquire` loads.
  A reader that sees a cleared word then sees the completed serial that freed it. Correct both SAFETY
  comments and the one in `loss()`.
- Test: none needed beyond the suites.

**R5. A breadcrumb named inside a pass can be reported as the pass that was running. Reproduced.**
`src/breadcrumbs.rs:196`.
It has no place, so it is `Unknown` for ever. With pass `light`, a breadcrumb `light.part` inside it, and
then pass `sky`, all finished, the report says that `light.part` was the last started. It does so too when
`sky` is the pass that hangs.
- Fix: give it the open pass's place (`self.open_place`), so it is as far as its pass is.
- Test: the probe above, and correct the last assertion of `breadcrumbs_mark_work_outside_passes`.

**R6. `last_started_pass` can name a pass the GPU is known not to have started, while another is known to
be running. Reproduced on made-up marks.** `engine/crates/rendering/euc_rhi/src/lost.rs:203`.
It takes the first pass not marked as finished, and `Queued` is one of those. Submits on two queues do
not run in serial order, so a `Queued` pass of an older submit wins over a `Started` one of a newer
submit. The wrong pass is then blamed.
- Fix: take the first pass that is `Started` or `Unknown`; only if there is none, the first `Queued`.
  Say so in the field's comment. On `wgpu` every pass is `Unknown`, so nothing changes there.
- Test: a unit test in `lost.rs` with a queued pass before a started one. The assertions of
  `tests/lost.rs` and `cts/labels.rs` hold as they are on one queue.

## Findings that do not block: fix or record

**N1. Text to correct with the fixes above.**
- `docs/game-engine/build/rendering/rhi.md:1729` still says `RESULT_PENDING`. Put the result there.
- `rhi.md:1734`: the code waits for the newest work of *every* other queue, not for "the last one that
  did". See N2.
- `rhi.md:1737`: only a list's first begin mark waits for nothing. Each later one waits behind the end
  mark before it, as that barrier is towards transfers. And the barrier does not by itself keep two passes
  from overlapping: only transfers wait. So a pass may run while its begin mark is still held back. The
  report then still names the earlier one, which is right.
- `rhi.md:1739`: the limit is 256 blocks of 16. 256 lists of one pass each use them up. Say that.
- `src/timestamps.rs:314` cites -None-08752 for available queries. That rule is that they are not active.
  The one meant is VUID-vkCmdCopyQueryPoolResults-None-09402. Cite both.
- `src/mapped.rs:32` and its module comment speak only of the rings' chunks, of 64 KiB or more. This buffer
  is 32 KiB. Say that no caller passes 0.
- Over-long comment lines: `timestamps.rs:269`, `breadcrumbs.rs:256`, `queue.rs:195`, `device.rs:390`.

**N2. A timed submit that changes queue waits for queues that never timed anything.**
`src/queue.rs:1060`. With passes timed on graphics and on async compute in each frame, each change of
queue also waits for a long copy on the copy queue. It is correct, and slow. Waiting only for the newest
timed submit, kept as `(queue, serial)` like `carried_at`, is enough, as each one waited for the one
before. For RHI-11b, before the engine runs here.

**N3. Times taken on two queues may not be comparable.** Vulkan says so, and the calibration slot is always
written on the graphics queue. A pass timed on async compute has the right length, but it may sit at the
wrong place on the CPU clock. Record it, and have VER-23 look at it.

**N4. A pass whose begin and end name one slot runs here, and `wgpu` refuses it** (`IndicesEqual`). Here
the slot holds the end. It is safe. Record, or refuse both ways.

**N5. Each loss report's `frames` list passes marked finished before the one that hung**
(`euc_rhi/src/lost.rs`, `report`). The attachment says which is which. Record: adding the progress to a
frame's text, or putting the started pass first, would help a reader.

**N6. The ring keeps 64 submits.** With more in flight the oldest goes, which is the one that hung. It is
RHI-08's rule, and the timer now adds a submit a frame. Record.

**N7. The edited assertions in `labels.rs` and `lost.rs` repeat the rule they test.** The unit tests in
`lost.rs` hold the rule itself, so this is enough once R6's test is there.

## What I checked and found right

**Queries.**
- A slot is reset right before each write, on a queue that may, outside rendering. The reset waits for
  earlier commands that used the query on that queue.
- A copy reads only what its own list wrote, so none reads an uninitialised query, and its wait ends.
- `caps.timestamps` needs `timestampComputeAndGraphics`, so every graphics and compute family has valid
  bits. A queue that only copies is refused before any query command.
- The copy into the buffer and the resolve go through the same tracking as any copy. The ranges lie in the
  buffer and never overlap.

**Between queues.** `timed_on` is read and written under the submit lock, and only a submit that was made
moves it. Device reads of a pool ride a submit that waits for every queue, and the next one waits for it.

**Life and destruction.** The queries live in the buffer's entry, so a list's pin, the retired list and
the device's teardown cover both. A pool destroyed before its list is submitted waits for that submit. A
pool that could not be made leaks nothing. The breadcrumbs' buffer goes after the device is idle.

**Blocks.** They come back only with a pool whose submit completed or never ran. A refused submit leaves
the ring before its lists let go. On a lost device the last submit's blocks never come back.

**Locks.** A loss takes the report's lock, then the ring's, and asks for nothing else under them. The ring
is not held across `vkQueueSubmit2`. Neither the submit lock nor the timer's is asked for in `loss()`.
`lose()` is always called with no queue's state held. The timer's lock is held over `take_kept`, which
takes the readback ring's and never submits. I found no cycle.

**`KeptRead`.** Each slice is given back once: `keep` and `take_kept` both mark the read they build as
done, `try_take` releases the slice as it gives its bytes or an error, and `land` then drops the frame. A
failed submit drops the `Readback` itself, which releases it. What is never taken goes with the ring at
teardown. It does not hold the device, so there is no cycle.

**Render passes.** The barrier, the begin time, the pass and the end time are recorded in that order at
its end, and both marks are outside rendering. A skipped pass ends its mark. A pass still open at `finish`
is ended first.

**`simulate_loss`** now freezes the serial last seen, without reading the GPU. That is what `wgpu`'s and a
real loss do. **Accept.**

## The Choices

| Choice | Ruling |
|---|---|
| A pool is queries and a buffer | **Accept** |
| Two queues never use timestamps at once | **Accept**, with the text of N1, and N2 |
| A mark is one word where a pass begins and one where it ends | **Accept** with R2, and the text of N1 |
| Past 4,096 marked passes in flight, no marks | **Accept**, with the text of N1 |
| The words are read at the loss, before the serial | **Accept** with R4 |
| `rhi.breadcrumbs` stays without `live: true` | **Accept**: nothing reads the setting yet |

## The edited tests

- **`cts/labels.rs`: accept.** On `wgpu` every pass is `Unknown`, so it still asks for the first pass in
  flight, as before. On Vulkan the GPU may be past it, so a fixed name would fail at random.
- **`tests/lost.rs`: accept**, for the same reason. `done`, `pending`, the names in flight and the report
  are still held. On Vulkan `a_loss_names_the_pass_that_was_running` holds the exact answer.
- **`cts/timestamps.rs`: accept.** It is stronger: times must now land on the CPU clock. The end can never
  be after `after`, as the calibration is written behind every pass. The 5 seconds are room enough.
- The CTS area `timestamps` is on, as the RHI-12b ruling asked. No test was removed.

## Conditions

1. R1 to R6 as written, and N1's text. Their tests are in the same change.
2. N2 is added to RHI-11b, N3 to VER-23's check of RHI-12c, and N4 to N6 to Still open.
3. `xtask ci --affected` passes at the merged head, with the layer clean.

## Only a person or a real GPU can

- Force a real device loss and see that the report names the right pass. This matters more than usual: no
  driver here keeps writes in a cache (R2) or has two families (R1).
- Measure the marks' cost, R2's barrier included, against the 0.02 ms of the setting.
- Time passes on graphics and async compute in one frame, and compare them on the CPU clock (N3).
- Mark the work package `done`. Take this review back.

## Addendum: the code-pin inventory, `engine/ci/code-pins/allow.ron`

Decision Maker, 2027-01-02, under the standing instruction; read by Opus 5.6 (`claude-opus-5-6`), delegated.
Read as the uncommitted change on `93f741f49`. By reading only: `xtask check-code-pins` was not run, so the
gate must still show that no item lacks a row and no row is stale.

**Accepted as it stands.** Each class fits its definition at the top of the file:

| Row | Class | Why it fits |
|---|---|---|
| `lost_core.rs`, `BreadcrumbRing::snapshot` | call-only | `of` is mapped over the places into a list that is complete when the call returns |
| `timer_core.rs`, `PassTimes::land` | call-only | `take` runs in the loop; what it returns is plain numbers, and the closure is not kept |
| `command.rs` (Vulkan), `PoolEntry::place` | call-only | `clear` runs at most once, before the block is noted |
| `timer_core.rs`, `PassTimes.clock` and `PassTimes::set_clock` | host-only | The only two holders are the two devices' private `PassTimer`s, and only `Device::set_cpu_clock` sets it |
| `timer_core.rs`, `OpenFrame.clock` | host-only | A clone of that clock. Both backends take it apart in `end_frame`'s own call and drop it there |
| `pass_timer.rs` (Vulkan), `Device::set_cpu_clock` | host-only | The same call as `euc_rhi`'s, which has this class. Outside the tests only `use_profiler_clock` calls it, with the profiler's clock |

- The host-only rows rest on a plugin getting nothing but the World, as the file says. I found no world that
  holds an RHI device or a pass timer.
- **The removed row is right.** `PassTimer` in `euc_rhi/src/pass_timer.rs` has no `clock` any more. The field
  is `PassTimes.clock`, with the same class. No protection is lost.
- No row is `pending`, so the count stays at 200, the cap. No other row changed, and none is there twice.
- By reading, nothing else RHI-12c adds needs a row: `submit_timer_read` is private, and a `&'static str` is
  not counted.
