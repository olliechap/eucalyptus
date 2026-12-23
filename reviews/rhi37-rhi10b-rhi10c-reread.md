# RHI-37, RHI-10b and RHI-10c: re-read of the fixes (delegated)

Decision Maker, 2026-12-23, under Ollie's standing instruction. Read by **Opus 5.5
(`claude-opus-5-5`)**, as the project rule asks, in a session separate from the implementer's
(Opus 5.6). Read at `origin/claude/project-thread-ddpsqw` `0984c6a` (the fixes on top of `8bee048`),
against the first read, `reviews/rhi37-rhi10b-rhi10c-safety-ruling.md`. No code was changed and
nothing was pushed. As in the first read, this is the architect's protected-area sign-off, given as
a delegated read. It is not a person's review.

## Verdicts

| Package | Verdict | Condition |
|---|---|---|
| RHI-37 | **Signed off** (architect, delegated): checks and `SAFETY` text | Full `xtask ci` passes at the merged head, with the Khronos layer clean |
| RHI-10b | **Signed off** (architect, delegated): `unsafe` in `memory.rs`, `resources.rs`, `command.rs`, `caps.rs`; the freed-memory person check is met | Same |
| RHI-10c | **Signed off** (architect, delegated): `unsafe` in `staging.rs`, `uploads.rs`, `copy.rs`; the no-reuse and no-race person checks are met | Same |

The condition is the WPs' own Done when. Hardware runs stay carried to VER-23. Marking `done` stays
with a person or the delegated sweep. RHI-10a's hold for RHI-37 can lift once RHI-37 is `done`.

## Findings from the first read

- **C1, met.** `lost_error()` is checked again right after taking the submit lock. The test holds
  the lock while another thread waits for it.
- **C2, met.** A fence named twice in one submit's signals is refused. A signal on a fence whose
  newest promised value came from another physical queue and has not been seen landed is also
  refused, unless the submit waits on exactly that value. `signal_outstanding_elsewhere` uses
  `wait(landed)` only once the submit that signals `landed` is known finished, so the wait ends at
  once. One queue's earlier signals land before its later ones, so checking only the newest value
  is enough. The `SAFETY` comment now matches the code.
- **C3, met.** The wait on another queue's uploads is noted on that queue only after the submit
  succeeds.
- **C4, met.** `debug_assert!` before the host raise.
- **H1, met, in two parts.** (a) Lists record texture uses as well as buffer uses. `destroyed_use`
  refuses, under the submit lock, any list that names a destroyed handle. `retire` reads its serial
  under that lock, so a destroy is either seen by the check or tagged with the serial of this
  submit or a later one. (b) `Pin`: a destroyed resource is not freed while an encoder or an
  unsubmitted list holds its pin. `pin()` takes the table lock, so no new pin can appear once the
  handle has been retired. `Pin::last` is an `Arc` strong count followed by an acquire fence, the
  standard pattern. The heap rule (`pinned` carried forward through `retain`) keeps a heap while any
  resource destroyed before it is pinned.
- **H2, met.** A resource still written by the pending list retires at `WITH_PENDING`, and so does
  a heap destroyed while any such entry exists. `pending_carried` gives them the carrying submit's
  serial, or the newest serial when a submit was refused and its uploads dropped. `retire` runs
  under the submit lock, so it cannot fall between `before_submit` clearing `pending_dsts` and
  `pending_carried`. Uploads check that their destination is still live under the ring's lock. A
  destroy asks `is_pending_dst` under that same lock after retiring the handle, so one of the two
  always sees the other.
- **M1, met.** `place_*` holds the `placed` lock from finding the heap until the placement is
  recorded. `destroy_transient_heap` checks and retires the heap under the same lock.
- **M2, met.** The heap size and `maxMemoryAllocationCount` are checked before `vkAllocateMemory`.
  The count is reserved by a compare-and-swap, and every failure and free path gives it back.
- **M3, met.** `check_texture_region` uses `checked_add` for both backends, and the row and size
  arithmetic saturates.
- **M4, met.** Texture copies in a list for a queue outside the graphics family are logged as
  `Unsupported` and skipped. On the graphics family the image's `Init` either comes first in the
  same batch or was carried earlier and is ordered by the `uploads_at` wait chain.
- **L1 to L3, met.** Multisampled `STORAGE` textures are refused. `MappedPtr::add` is now an
  `unsafe fn` with its contract. `Tlsf::free` checks offset, size and free state in every build,
  with a test for a stale `Allocation`.
- **L4, met.** Two threaded lavapipe tests, with a slowed write that makes a tear likely when
  nothing prevents it. Together with the layer runs, they stand in for §7.3's Miri/loom proof for
  this crate.

## `command.rs` and `caps.rs`, not covered before

Sound. Command pools: each pool is owned by one encoder or list at a time; a reset happens only
when its buffer was never submitted or its serial has completed; a pool is destroyed only after a
reset or at teardown. `begin`, `end` and `cmd_pipeline_barrier2` follow their VUIDs. An aliased
texture moves from `UNDEFINED` to `GENERAL` over `whole_image`, which matches the range the image
was created with. `caps.rs`: the instance asks for API version 1.3, and the device's version is
checked before the 1.2 and 1.3 structs are chained. The D24S8-or-D32S8 fallback follows Vulkan's
guarantee that one of the two is supported.

The lock order the implementer gave (submit, retired, staging ring, tables; and placed, tables, with
placed before the staging ring in `place_texture`) has no cycle that I can find. No path holds a
table read lock and takes it again.

## Notes, not blocking

- N1: A list that is never submitted or dropped keeps the memory of everything it names. Say so in
  `CommandList`'s rustdoc.
- N2: When a submit loses the device, `pending_carried` is not called, so `WITH_PENDING` entries
  (and any heap behind them) stay until teardown. Harmless on a lost device.
- N3: The heap's `WITH_PENDING` rule waits on any pending entry, not only on resources placed in
  that heap. It is safe, only cautious.
- N4: Two `SAFETY` comments have over-long lines (`copy.rs`, `copy_buffer_to_texture`;
  `queue.rs`, the `queue_submit2` comment). Reflow them.
- N5: `SLOW_WRITES` is a process-wide static. While one test has it on, other tests running in
  parallel are slowed but not made wrong.
- Carried from the first read: `CommandList::retire` runs after the submit lock is dropped, so
  `in_flight` can fall out of serial order, which only delays reuse.

## Only a person can

Run the VER-23 hardware checks, mark these WPs `done` (or leave it to the delegated sweep), and
amend README §4.3 to name the delegation or take these reviews back.
