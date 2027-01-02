# RHI-12f, the Vulkan swapchain and latency hooks: protected-area and `unsafe` review (delegated)

Decision Maker, 2027-01-02, under the standing instruction. Read by **Opus 5.6 (`claude-opus-5-6`)**
as a subagent of the implementer's session. Read at `b8f8da870` against `b47713fb2`. No repository
code was changed. This is a delegated read, not a person's review.

**By reading only.** I ran no test and no probe, as the implementer's builds held the target directory.
Nothing below is marked as reproduced. I looked up every VUID the new code cites in Khronos's current
`validusage.json`. I read the WSI rules on presents, fences, retired swapchains, Win32 messages and Xlib
threads through a tool that summarises the pages, so they are paraphrased here.

**Not run:** the suites, `xtask ci`, any GPU. I did not recount the implementer's breakages.

## Verdict

**Signed off (architect, delegated) once R1 and R2 are fixed as written, each with its test, and the
text of N1 is corrected. No re-read is needed**, on condition that the gate passes at the merged head
with the layer clean. Any other fix needs a read of that fix only.

| Asked | Ruling |
|---|---|
| `surface.rs`: handles, `Send`/`Sync`, the surface's life | **Accept**, with the text of N1 |
| Reuse of the acquire semaphores, the images' own semaphores and the present fences | **Accept**, with the text of N1 |
| A present as a submit of its own (`queue.rs`) | **Accept** once R2 is fixed |
| Retiring and destroying a chain | **Accept** once R1 is fixed |
| `barriers.rs`, `caps.rs`, `device.rs`, `instance.rs`, `pool.rs`, `resources.rs` | **Accept** |
| The `VK_KHR_present_wait` path, which nothing here can run | **Accept** by reading |
| `swapchain_core.rs`: `wgpu` unchanged | **Accept**, one difference in N8 |
| The Choices | **Accept** |

## Findings that block

Paths are under `engine/crates/rendering/euc_rhi_vulkan/` unless they say otherwise.

**R1. A retired chain is destroyed with the submit lock held, and sometimes on a lost device. From
reading.** `src/swapchain.rs:306`, `collect_chains`, and `:245`, `Chain::destroy`.
`collect_chains` holds the submit lock and the list's lock across `vkDestroySwapchainKHR`. It also holds
them while it drops the chain's `SurfaceShared`, which can be the last hold on the surface and the window.
Any thread that polls gets there. Three faults follow:
- **The window's own `Drop` runs under both locks.** `create_surface` is safe and takes any `W`. If that
  drop calls `poll`, `submit` or `submitted_serial`, the thread locks a mutex it already holds. It needs
  only a swapchain dropped while a list still names its image, then that list dropped, then a `poll`.
- **On Windows `vkDestroySwapchainKHR` may send the window a message** and wait for the window's thread.
  The specification lists it among the calls that do. If the window's thread is waiting for the submit
  lock at that moment, neither ends.
- **The device can be lost by the time it runs.** `retire` and `clear_surface` ask `is_lost()` and then
  call `completed()`, which can itself find the loss. In `collect_garbage` another thread can lose the
  device between the check and the lock. The batch that lost it never reached `Presentable::used`, so
  `last_use` does not count it. `idle` can then pass a chain which that batch uses. The function's own
  comment says this must not happen.

Fix:
- In `collect_chains`, take the submit lock, return if the device is lost, move the idle chains into a
  local `Vec`, let go of both locks, and only then destroy them. That is sound: once `idle` is true it stays
  true, as the handles resolve no more, no list or pending read names the images, and the caller owns
  the chain.
- `clear_surface` can no longer tell from the list alone, as another thread may be destroying a chain it
  took out. Count holders instead: the surface is clear when `Arc::strong_count(&self.surface) == 1`, since
  only chains hold the others. While the count is higher and none of ours is in the list, wait in short
  sleeps for at most `ACQUIRE_TIMEOUT`.
- Say on `Instance::create_surface` that the last hold on the window may be dropped by whichever thread
  polls the device.

Tests:
- A headless surface whose stand-in window calls `device.poll()` in its `Drop`. Draw, keep a second list
  that names the image, present, drop the swapchain, drop the list, poll. It must return, and the window
  must be gone. Today it hangs or panics.
- Retire a chain, lose the device, then call `collect_chains(u64::MAX)` directly. The chain stays.
- The Windows case cannot be shown here. Say so in the Built text.

**R2. A read asked for on another thread during a present can use the image after it was given back. From
reading.** `src/queue.rs:1072` and `:1323`.
The present's submit takes the readback ring's pending reads, calls `vkQueueSubmit2`, and only then hides
the image's handle. `read_texture_async` checks under the ring's lock that the handle resolves, queues its
copy, and then submits. Between the take and the hide the handle still resolves, so the copy is queued
and goes with the next submit, after the present. Nothing stops it there, because a pending read holds
the image's states and no handle is checked again.
- That submit waits for no acquire, moves the image out of `PRESENT_SRC_KHR` and leaves it in the copy's
  state, while the presentation engine has it. That breaks VUID-VkPresentInfoKHR-pImageIndices-01430 and
  the rule that only an acquired image may be used.
- If the image is acquired again first, its handle changes. `idle` then asks `is_pending_src` about the new
  handle and finds nothing. A chain retired at that moment can be destroyed while the copy still names its
  image.
- `destroy_texture` avoids this by hiding the handle before it asks the ring. A present must too.

Fix: in `submit_for`, when `present` is given, call `hide_image` right before `readback.before_submit`, and
drop the later call. A read then either is in the list this submit takes, and runs before the image is
moved, or finds the handle gone. A present that fails from there on already ends with the handle hidden,
so nothing has to be undone. Correct the comment at `:1322` and the module's text on a present.

Tests:
- Under `cfg(test)`, assert in `submit_for`, right after the pending reads are taken, that a present's handle
  no longer resolves. Every present test then checks it.
- One test with a second thread that calls `read_texture_async` on each image while the first presents it.
  Each read lands or is `InvalidHandle`, the image rests in `Present` after each present, and the layer
  stays clean.

## Findings that do not block: fix or record

**N1. Text to correct with the fixes above.**
- `docs/game-engine/build/rendering/rhi.md`, RHI-12f's Built text, still has the placeholder `@@COUNTS@@`.
- `src/swapchain.rs:10` and `src/queue.rs:1215` say that an image's own semaphore is free once the image is
  acquired again. An acquire may return before the image is ready. What makes the reuse right is that the
  new signal comes after the wait for that acquire's semaphore: in the same batch, earlier on the queue, or
  behind the wait for the other queues. Say that.
- `src/swapchain.rs:809`: "no other wait" is VUID-vkQueuePresentKHR-pWaitSemaphores-01294, which is not
  cited. -03267 is that it is binary, and -03268 that its signal was submitted.
- `src/swapchain.rs:1063`: `-imageUsage` has no number; the rule is -presentMode-01427. Add
  -minImageCount-01272 and -presentMode-01281. "One the surface offers now" claims too much, as a window can
  change between the question and the call. Say that the driver then answers out of date.
- `src/swapchain.rs:324`: "a second did not end them and nothing will" is not a reason Vulkan accepts. Say
  that destroying a chain whose present is still pending breaks its rules, and is the last resort at the
  device's end.
- `src/device.rs:229`: -01387 is about device extensions that need other device extensions. That the
  instance's are on is a separate fact.
- `src/surface.rs`, `Send` and `Sync`: Vulkan requires `XInitThreads` before any other Xlib call. The
  comment leans on "any thread the window system allows" without naming it. Name it there and on
  `create_surface`.
- `src/swapchain.rs:1165` blames a command list. It can also be a present or the GPU that did not finish in
  time, or an acquire never waited for.
- Over-long lines: `queue.rs:1307` (which may also be why the expression at `:1226` is not laid out as
  `rustfmt` would), `swapchain.rs:13`, `barriers.rs:1664`, `lib.rs:21`.

**N2. On Windows, creating a swapchain, acquiring and presenting may also message the window.** A present
holds the queue's lock, and another thread's submit can wait for it with the submit lock held. So the
window's thread must not wait on the device while another thread presents. Vulkan leaves this to the
application. Say on `Swapchain` that it is used from the window's thread, or while that thread keeps
handling messages.

**N3. A retired image whose acquire nothing could wait for keeps its chain until the device ends.** It
happens when the small submit in `retire` is refused: out of memory, or a swapchain dropped inside a
staging fill. After a lost surface, `replace_surface` then fails at every acquire. It is safe and very
rare. Record.

**N4. After a present fails with an error Vulkan does not describe, its fence is put with the spare
ones.** For the two out-of-memory errors that is right, as the specification says nothing was touched. For
any other the fence may be in use. The chain is replaced, so it is never used again, only destroyed
early. Treating every error but those two as queued would be stricter. Record.

**N5. Pacing waits for the device's serial, not the present's own queue.** `wait_serial` needs every older
submit on every queue. A compute job of over a second makes each acquire skip its frame. For RHI-11b.

**N6. A lost device keeps the window's swapchain until the last hold on that device goes.** A new device's
swapchain on the same window can be refused until then (`VK_ERROR_NATIVE_WINDOW_IN_USE_KHR`). RHI-12g
should drop the old device first and test it.

**N7. Rules that wait on a real driver.** I found no clear statement that a present's fence is signalled
when the present is refused as outdated or lost. If a driver does not, its chain stays, and a lost surface
is never made again. And -imageFormat-01778 (the images' parameters are ones the device supports) is never
asked, for example for a window wider than the largest texture. Add both to VER-23's check.

**N8. `wgpu` behaves as before, but for one case.** A caller who asks for a format the surface offers and the
RHI cannot name was refused. It now gets the usual fallback. That is better, and no caller is known to
meet it. Record.

**N9. The code-pin inventory.** `PhysQueue::with_raw` and `SurfaceExtensions::new` take closures they only
call. I did not run `xtask check-code-pins`. If it asks for rows, they are `call-only`.

## What I checked and found right

**The acquire's semaphore.** It is given to the image and taken by a submit under one lock. Only the first
submit that runs a list using the image waits for it, at every stage, so the image's first move comes
after. A refused submit leaves it for the next. It is used again only once the serial that waited for it
has completed on every queue. A failed acquire gives it back unsignalled, and a list with no command buffer
does not take it.

**The image's own semaphore.** One for each image is what Khronos's guide recommends. Its signal is always
behind the wait for the newest acquire, also when another queue drew the image or nothing did. A present
that is never made leaves it signalled, and the chain is then replaced.

**The fences.** Each is used for one present, and reset only once it reads as signalled. A signalled fence
lets the semaphore go, and all of them let the swapchain go, as `idle` uses them. Without the extension
nothing in Vulkan says so, and the comment is honest about that.

**The present.** Its submit is refused if its list has no command buffer. The image is in
`PRESENT_SRC_KHR` when the semaphore is signalled, and no list submitted later can name it: the check and
the hiding are both under the submit lock. A loss, a refusal and no fence each end in a rebuild.

**Retiring.** Vulkan retires the old swapchain even when making the new one fails, and the code follows
that. No retired chain is acquired from, waited on or named as the old one. A list kept from an earlier
frame holds the same pin under every later handle, so it keeps the chain.

**Locks.** The order is submit, retired list, an image's round, then the tables or the readback ring. I found
no path that takes them the other way. `lose()` is never called with a queue held. Every queue in
`plan_queues`'s plan is a Vulkan queue of its own, so the lock in `with_raw` is enough. Only the made-up
plans in tests share one, and those run on one thread.

**Queue families.** `may_use_textures` keeps images on the graphics family, so `EXCLUSIVE` sharing is right
until RHI-11b. It must then cover a swapchain's images too.

**`VK_KHR_present_wait`.** Ids only rise, and are chained only with the feature on. A wait names an id given
on the live chain and has a time limit. Suboptimal, timeout, outdated, lost surface and lost device are
each handled.

**Surfaces.** Each function is called only with its extension on. The surface goes before the window and
the instance, and after its swapchains, also at the device's end. A surface is asked what it offers only
after the adapter was found to present to it, a remade one included.

**Extensions and features.** Each feature structure is chained only where the device has the extension, and
turned on only if it was reported.

**`Pool::renew`.** Older handles stay stale, and freeing works after it. `destroy_texture` refuses a
swapchain's image.

## The Choices

**All accept.** "A present is one small submit" is accepted with R2, and "When an old swapchain can go" with
R1. That each present takes one of the 64 places kept for a loss report is rightly under Still open.

## Conditions

1. R1 and R2 as written, and N1's text. Their tests are in the same change.
2. N2's sentence goes on `Swapchain`. N3, N4 and N8 go to Still open, N5 to RHI-11b, N6 to RHI-12g, and N7 to
   VER-23's check of RHI-12f.
3. `xtask ci --affected` passes at the merged head, with the layer clean.

## Only a person or a real GPU can

- Run the window checks VER-23 lists, on Windows, X11 and Wayland, with the layer on.
- Run `VK_KHR_present_wait` at all: no driver here has it.
- On Windows, drag and close a window while another thread submits and polls (R1, N2).
- Lose a real surface and a real device, and see the window come back (N6, N7).
- Mark the work package `done`. Take this review back.

## Addendum: the fixes, and the layer's report on the two-thread test

Decision Maker, 2027-01-02, under the standing instruction; read by Opus 5.6 (`claude-opus-5-6`), delegated.
Read as the uncommitted change on `b8f8da870`. By reading only; the run counts are the implementer's. **R1 and
R2 are fixed as written, and `vkQueueWaitIdle` before the drop in
`a_read_on_another_thread_never_follows_the_present` is accepted.** The report of
VUID-vkDestroySemaphore-semaphore-05149 is false. When the chain goes, the submit that signals `done` has
completed, and the fence of the present that waits for it was read as signalled, which is what Vulkan asks.
The layer's own source at 1.3.275.0 (`PostCallRecordQueuePresentKHR`, `Semaphore::Retire`) shows why it says
otherwise. That version never reads the present's fence. It closes a present when the submit before it is
seen to finish, if the present was recorded by then, or else when something later on the queue is. If another
thread sees that submit finish first, the last present stays open until a later submit is seen to finish or
the queue is idle. That fits every measurement: one thread, a sleep, the serial, the fences, one more submit.

The wait hides nothing this test is for: the frames' own messages are logged before it, and the tests that
drop a swapchain from one thread have no such wait and stay as they are. The product must not change for
this. Two things to do, with no further read. **The comment's last sentence is wrong**, as a later submit
closes the record too. Put: "Layer 1.3.275 does not read a present's fence. If another thread sees the
frame's last submit finish before the layer has recorded the present, it calls `done` in use until something
later on the queue has finished. So the queue is waited for here, and the log shows what else there is."
**Add to Still open**, and to RHI-12g's list for the layer: with this version, a swapchain replaced or dropped
while another thread polls or waits can log this one message, on `euc_rhi.swapchain.done` only. Do not add a
wait to the product to silence it. A newer layer has not been asked. N1's placeholder in `rhi.md` and the
entries of condition 2 were not in the change I read; they are still due.

## Addendum: the code-pin inventory, `engine/ci/code-pins/allow.ron`

Decision Maker, 2027-01-02, under the standing instruction; read by Opus 5.6 (`claude-opus-5-6`), delegated.
Read as the uncommitted change on `b8f8da870`. By reading only: I did not run `xtask check-code-pins`, so the
gate must still show that no item lacks a row and no row is stale. **Both new rows are accepted, the second
with its reason changed.** N9 missed the second.
- **`PhysQueue::with_raw`, call-only: right as written.** It runs the closure once with the queue held and
  keeps nothing.
- **`SurfaceShared.window`, host-only: the class is right.** Outside the tests only `Instance::create_surface`
  sets it, with the window its caller made, and `SurfaceShared::again` copies it for the same window. Today no
  engine crate calls this backend outside its own tests, and `euc_client` passes its own window to `euc_rhi`'s
  same call. I found no world that holds an RHI instance, device, surface or swapchain, and a plugin is given
  only the World. It is not `world-owned`, and no pin is needed.
- **Its reason did not show that.** "Never called" is no protection, as letting go of the last hold runs the
  window's drop code, which `euc_kernel::code_pin` counts as held code. And the window can outlive the last
  swapchain, in a retired chain that a command list still holds, until the device lets that chain go. If a
  plugin could ever supply the window, this field would need a pin.
- No row is `pending`, so the count stays at 200, the cap. No other row changed.
