# RHI-11a, Vulkan image states and barriers: protected-area and `unsafe` review (delegated)

Decision Maker, 2026-12-23, under Ollie's standing instruction. Read by **Opus 5.6
(`claude-opus-5-6`)** at high effort, as a separate Decision Maker subagent of the implementer's
session (also Opus 5.6). Read at `b0545ac` against its parent `b7a0eda`. No code in the repository was
changed and nothing was pushed. This is the architect's protected-area read, and the row-by-row check
of the mapping table that the work package reserves for a person, both given as delegated reads. It is
not a person's review.

**Run**, in a temporary worktree, since removed, on lavapipe with the Khronos layer (1.3.275) and its
synchronisation checks on:
- At `b0545ac`: the unit tests (91; seven runs, all passed), the Vulkan CTS target (203) and
  `tests/vulkan.rs` (21). With trial fixes for T1 to T3 the same three passed again, and `euc_rhi`'s own
  CTS on `wgpu` passed (473).
- Throwaway tests. The main one records random lists (copies of every kind, uploads, right and wrong
  barriers, splits), submits them in another order, up to four to a submit, refuses one submit in
  eight, and compares the bytes with a model. Others ran four threads at once, and three placed textures
  in the same memory. Ten breakages of the tracking were made to see what the random test catches.

Findings marked **reproduced** were shown there. Everything else is from reading.

**Not run:** the full `xtask ci`, a newer layer, `bench_barriers`, and any real GPU.

## Verdict

**RHI-11a is not signed off at `b0545ac`.** The design is right and the state tracking held under
everything I tried. Three small faults block it: a copy that is not ordered after another (T1), and
two ways for ordinary safe calls to send the driver something invalid (T2, T3). Each fix is a line or
two. T4 needs text only, but one `SAFETY` comment is untrue without it.

If T1 to T3 are fixed exactly as written below, each with its test, and T4's text is made, **RHI-11a is
signed off (architect, delegated) with no further read**, on condition that the full `xtask ci` passes
at the merged head with the layer clean. Any other fix needs a read of that fix only.

| Part | Verdict |
|---|---|
| Mapping table: `access_rows`, `state_row`, `layout`, `access_scope`, `QueueFamily::stages` | **Signed off**, every row; see the table check |
| State tracking: `ImageUse`, `plan_moves`, `commit`, the refused and lost paths in `queue.rs` | **Signed off** for one queue; T4 for two in the graphics family |
| `ImageStates::covered` | **Must fix: T2** |
| Barriers in one call: `Batch::chains` | **Signed off** |
| Split barriers and events | **Must fix: T3**; otherwise signed off, with T5 to T7 |
| Copy tracking: `Copies`, `Span`, `before_copy` | **Must fix: T1**; otherwise signed off |
| Aliasing barrier; N2 of `reviews/rhi10d-reread.md` | **N2 is closed**; T7 is a small gap beside it |
| `unsafe` in `barriers.rs` | `cmd_pipeline_barrier2` is untrue for T2, `cmd_reset_event2` for T3; the rest is true |
| `unsafe` in `command.rs`, `copy.rs`, `instance.rs` | **Signed off** |
| `SAFETY` text at `queue_submit2` | Untrue with two graphics-family queues: **T4** |
| Tests | **Accepted**: nothing weakened, skipped or lost |

## The table check

Each row was compared with the access and layout rules in the valid-usage texts (`VkMemoryBarrier2` and
`VkImageMemoryBarrier2`, both sides). Those texts do not include the specification's table of which
queue family supports which stage, nor its table of which stage does attachment loads, stores and
resolves. I checked those two from my own knowledge of the specification.

**Access scopes**

| Row | Stages | Accesses | Rule | Verdict |
|---|---|---|---|---|
| `VERTEX` | `VERTEX_ATTRIBUTE_INPUT` | `VERTEX_ATTRIBUTE_READ` | 03902 | Right |
| `INDEX` | `INDEX_INPUT` | `INDEX_READ` | 03901 | Right |
| `INDIRECT` | `DRAW_INDIRECT` | `INDIRECT_COMMAND_READ` | 03900 | Right; covers indirect dispatches too |
| `UNIFORM` | vertex, fragment, compute | `UNIFORM_READ` | 03904 | Right |
| `SHADER_READ` | the same | sampled and storage read | 03905, 03906 | Right |
| `SHADER_WRITE` | the same | storage read and write | 03906, 03907 | Right; reading too is needed for atomics |
| `COPY_SRC` | `ALL_TRANSFER` | `TRANSFER_READ` | 03914 | Right |
| `COPY_DST` | `ALL_TRANSFER` | `TRANSFER_WRITE` | 03915 | Right; covers clears and fills |
| `HOST_READ` | `HOST` | `HOST_READ` | 03916 | Right |
| `HOST_WRITE` | `HOST` | `HOST_WRITE` | 03917 | Right |
| `NONE`, before | `ALL_COMMANDS` | `MEMORY_WRITE` | none | Right. The host is left out, and need not be there: a submit makes earlier host writes visible |
| `NONE`, after | `ALL_COMMANDS` | memory read and write | none | Right; a list that writes readback memory adds the host itself |

**Texture states**

| Row | Stages and accesses | Layout and the usage it needs | Verdict |
|---|---|---|---|
| `Undefined` (before only) | all commands, memory write | `UNDEFINED` | Right. Never a new layout (01198): a move to it returns early |
| `ColorTarget` | colour output, attachment read and write (03910, 03911) | `COLOR_ATTACHMENT_OPTIMAL`, 01208 | Right; covers loads, blending, stores and colour resolves |
| `DepthWrite` | early and late tests, attachment read and write (03912, 03913) | `DEPTH_STENCIL_ATTACHMENT_OPTIMAL`, 01209 | Right. A depth *resolve* runs in the colour output stage; `euc_rhi` has none, so add it if one comes |
| `DepthRead` | early and late tests and shaders, attachment and sampled read | `DEPTH_STENCIL_READ_ONLY_OPTIMAL`, 01210 | Right. A `STORE` on a read-only depth target counts as a write, so RHI-12b must use no store there |
| `ShaderRead` | shaders, sampled and storage read | `SHADER_READ_ONLY_OPTIMAL`, 01211; `GENERAL` with `STORAGE` usage | Right |
| `StorageWrite` | shaders, storage read and write | `GENERAL` | Right |
| `CopySrc` | `ALL_TRANSFER`, transfer read | `TRANSFER_SRC_OPTIMAL`, 01212 | Right |
| `CopyDst` | `ALL_TRANSFER`, transfer write | `TRANSFER_DST_OPTIMAL`, 01213 | Right |
| `Present` | all commands, no access | `GENERAL` | Right until RHI-12f |

- **`layout`**: right. Without the usage a layout needs, the image is in `GENERAL`, which any image may
  use. Each usage flag maps to the Vulkan flag the rule names. Depth-stencil images always move with
  both aspects (03320).
- **`access_scope`**: right. Widening replaces a missing stage with all commands and the memory
  accesses, which every queue allows, so 09673 to 09676 hold. A union only adds stages, so each access
  keeps one that can make it.
- **`QueueFamily::stages`**: right. The graphics slot is always a family with compute too
  (`plan_queues`), so "has every stage named" is true for image moves.

## Findings

### High

None.

### Medium: these three block

**T1. A copy from an array into a volume counts only the first slice it writes, so a later copy into
another slice is not ordered after it. Reproduced, every time.** `copy.rs:243`, `copied_into`.

An array has several layers and a volume one, so the two layer counts differ and the function returns
a depth of 1. That is right for a volume copied into an array, and wrong the other way round. In the
test, four array layers were copied into a volume, then a buffer into slice 2: no barrier was recorded
between them and the layer reported `SYNC-HAZARD-WRITE-AFTER-WRITE`. Slice 0 got its barrier. On a real
GPU either copy may land last, so the slice can hold the wrong texels with nothing in the log. This is
new here: before, every copy had a full barrier in front of it. The random test finds it too.

Fix: use the copy's depth when the destination has one layer, else 1:
`depth: if copy.dst_subresource.layer_count == 1 { copy.extent.depth } else { 1 }`.
Test wanted: that sequence for slices 0 and 2, one barrier before each and the layer clean.

**T2. A barrier on a 2D texture whose description gives a depth can name layers the image lacks, or
panic. Both reproduced.** `barriers.rs:277`, `ImageStates::new`, used by `covered` (`:292`).

`counted_layers` multiplies by `extent[2]` for every dimension, but only a volume has slices.
`create_texture` accepts a 2D or cube texture with a depth above 1 and ignores the depth. With
`extent: [4, 4, 5]`, one layer and three mips:
- `layer_count: Some(3)` reached the driver as an invalid barrier
  (VUID-VkImageMemoryBarrier2-subresourceRange-01725), and marked other mips as moved;
- `layer_count: Some(5)` panicked with an index out of bounds. The CTS promises misuse never panics.

Fix: multiply by `extent[2]` only when `dimension` is `D3`. Such a range is then logged as
`BarrierMismatch` and skipped. (`euc_rhi` on `wgpu` accepts the range, but issues nothing for it.)
Test wanted: both ranges are logged once, with no layer message and no panic.

**T3. A split barrier over an empty range resets its event with nothing ordering the reset after the
wait. Reproduced, every time.** `barriers.rs:903`, `texture_barrier`; the reset is at `:1115`.

`mip_count: Some(0)` or `layer_count: Some(0)` passes `covered` and gives no moves. The begin half then
sets an event with an empty dependency, and the end half waits for it and resets it with no stages. That
breaks VUID-vkCmdResetEvent2-event-03832, which the `SAFETY` comment says is met. The layer reported a
race on the first use and more on each reuse, since the event goes back to the pool in an unknown
state. On a GPU that reorders the two, the wait might never end.

Fix: take the early return at `:903` when `area.mips` or `area.layers` is empty as well.
Test wanted: a full, a begin and an end barrier over an empty range, submitted twice, record nothing
and leave the layer clean.

### Medium: text only

**T4. With two queues in the graphics family, two lists that only read a texture can now race, and an
image can be in another layout than the submit says.** `queue.rs:1094`, the `SAFETY` text;
`barriers.rs:1366`, `plan_moves`; `queue.rs:197`, `queue_waits`. From reading: lavapipe has one queue.

States follow the order of submits, but a submit on another queue waits only for the newest one that
carried uploads or reads. Say one list on graphics uses a texture as `ShaderRead`, and another on async
compute copies from it, with no fence because both only read. The second submit now moves the layout
while the first may still be reading, or before the first one's own move has run. The old layout can
then be wrong (VUID-VkImageMemoryBarrier2-oldLayout-01197). Under `GENERAL` this was safe. It needs an
adapter whose async compute or copy queue is a second queue of the graphics family. Nothing in the
engine uses this backend yet, and RHI-11b rewrites these waits, so the code can wait for it.

Do now: in the `SAFETY` text, say the claim holds for lists on one queue, or on queues the caller
ordered with a fence. Add the case to this package's Still open and to RHI-11b's steps: a submit that
uses an image waits for the newest submit on another queue that used it, reads included. RHI-11b must
be done before the engine runs on this backend (RHI-12g).

### Low: fix or record in the work package; not blocking

**T5. Reusing an event can make the layer report errors for correct code. Reproduced.**
`command.rs:117`; `barriers.rs:1276`, `close_barriers`. If no barrier follows a list's last end half,
the next list to use that event gets `SYNC-vkCmdSetEvent2-missingbarrier-reset` and two more messages.
The code is right: the pool is reused only once the earlier submit has finished, so the reset is done.
But every test that must be clean will fail when a graph's list ends like that. The existing split test
misses it because it copies after the end half. Both of these silenced it in a trial: a new event for
each use, or a barrier from all commands to all commands, with no accesses, at the end of a list that
used events. Take either, with a test of lists that hold only split barriers.

**T6. The layer also reports a false hazard at some waits. Reproduced; I found no fault in the code.**
List 1 moves a texture to `CopyDst` and then copies from it. List 2 copies from it, moves it with a
whole barrier, then with a split one. The layer reports `SYNC-HAZARD-WRITE-AFTER-READ` at
`vkCmdWaitEvents2`, though the whole barrier already orders those reads. In the random test 31 of 150
seeds hit it. With the same scopes issued as one barrier at the begin, and again as one at the end, all
150 were clean, over 13,237 submits each. Nothing touches the texture between the halves, so the event
orders what those barriers do. Record it, so nobody widens a correct barrier to silence it, and check it
with the 1.4.304 layer the merge gate used. If that layer reports it too, decide before RHI-12a how
engine tests with split barriers stay clean.

**T7. An aliasing barrier leaves other textures' open splits open.** `barriers.rs:1021`. From reading;
the layer says nothing and lavapipe kept the bytes. Begin a split on placed texture A, activate B in the
same memory, write B, and finish the list. A's end half is then recorded after B's write, and its layout
move may destroy B's bytes on real hardware. The caller has made a mistake and the log says so, but the
fix is one call: `settle_splits(None)` before the full barrier. I did not try it.

**T8. The notes for later packages leave things out.**
- **RHI-12a**: clearing `Copies::ready` is not enough. A pass must also clear `ready_to_read` and
  `ready_to_write` for what it uses, and a copy after a pass that wrote the same bytes needs a barrier
  that covers shader writes, not only copies.
- **RHI-12a**: a sampled view of an image with `STORAGE` usage must be bound as `GENERAL`: take it from
  `layout`.
- **RHI-12b**: the render graph gives no barrier between two passes that write one colour or depth
  target (`euc_renderer/src/graph.rs:1228` adds one only for a changed state or repeated storage
  writes). `wgpu` orders those itself; on Vulkan somebody must.
- **RHI-12g**: the imports to check are not only in `euc_lighting`. `euc_env_render/src/feature.rs`
  also imports fog and cloud textures as `Undefined`, and `euc_renderer/src/renderer.rs:1109` the
  output. I did not check which of them keep contents.

### Nits

- **T9.** Lines over the file's width: `command.rs:43`, `barriers.rs:1078`, `lib.rs:17`, and the changed
  comments in the Vulkan CTS's `main.rs` and `target.rs`.
- **T10.** `Copies::settle` walks every resource the list has copied to at each conflict. A load with
  thousands of textures and many overlapping writes pays the product of the two under the submit lock.
  From reading, not measured; look at it with `bench_barriers`.

## State tracking: the cases asked about

**A tracked state never leaves an image in another layout, on one queue.** From reading, and from the
random and threaded tests with no layout message from the layer:

- **Refused submits.** `plan_moves` works on copies of the states, and `commit` runs only after the
  driver accepts the batch, under the same lock. A batch whose moves could not be recorded is refused.
  Making a refused submit commit was caught in every seed.
- **A lost device** commits nothing and runs nothing more. The move lists retire with the others, so no
  pool is reset while it may be running.
- **Dropped lists** change nothing: a list only says what it needs and leaves.
- **Another order, or one image in several lists.** The moves are worked out in submit order, each list
  after the one before it.
- **Pending uploads and reads** go through the same plan, ahead of the caller's lists.
- **Destroyed textures.** A list that names one is refused first. A pending copy keeps the image and its
  state until the submit that carries it, so a driver handle cannot be reused while a state names it.
- **Placed textures.** A state restarts at `Undefined` at the aliasing barrier, and nothing moves the
  image ahead of its list. 2,813 reads of textures sharing memory were all right.
- **Threads.** Four threads made 5,236 submits and had 764 refused, sharing two textures and destroying
  their own, with no layer message when splits were whole barriers and only T6's when they were events.
  States are touched only under the submit lock, and the lock order is unchanged.

**Contents are discarded only where asked**: `before: Undefined`, or an aliasing barrier. This is from
reading: lavapipe ignores layouts, so a wrong discard cannot show here. Skipping `commit` altogether
passed the random test for that reason; the package's own assertions on the resting state do cover it.

**Splits, chains and copies**, apart from the findings:
- An event is destroyed or reused only with its pool, after its submit finished, and an unsubmitted
  list leaves its events unset. Any use between the halves ends the split first, and so does the list's
  end. The render graph closes splits across lists itself (`close_splits_across`).
- `chains` splits a call wherever a barrier follows from an earlier one. Turning it off was caught in
  24 of 30 seeds.
- The boxes in `Span` only ever grow, so apart from T1 they cost barriers and never miss one. With T1
  fixed and splits issued as whole barriers, 200 seeds were clean.

## The Choices

| Choice | Ruling |
|---|---|
| States are tracked, not layouts | **Accept** |
| The old layout is the one the list knows | **Accept**; it is what makes a wrong `before` harmless |
| `before: Undefined` discards | **Accept**. It is what `TextureState::Undefined` says and what the hardware needs. RHI-12g stays blocked until every such import is checked (T8). Add to `TextureState::Undefined`'s rustdoc that native backends discard and `wgpu` does not |
| `NONE` is every use | **Accept**; wide, and never wrong |
| Copies order themselves | **Accept, with a change to the module spec**. Uploads outside a graph rely on it. `rhi.md:264` still says the RHI never infers transitions on native backends: add the exception for copies there. Passes must not infer |
| Copies told apart by a box | **Accept**, with T1 |
| Storage images are read in `GENERAL` | **Accept** |
| `Present` is `GENERAL` until RHI-12f | **Accept** |
| Device-only events, reset by their own list | **Accept**, with T3 and T5 |
| A flag the queue lacks widens to all its work | **Accept** |
| One command unless one barrier follows another | **Accept** |

## Tests

- **The two replaced readback tests** checked that a new image's first layout move was put back after a
  refusal. That move no longer exists. `a_refused_submit_leaves_image_states_as_they_were` checks what
  took its place: the states after a refusal, and a texture destroyed with a copy waiting. It does not
  cover a waiting *read* of a destroyed texture, which one of the old tests did. The code path is
  shared, so this does not block; adding it is a few lines.
- **`needs!` on two CTS tests** is right: both record draws or passes, which this backend lacks. They
  still run on `wgpu`. The file has 23 tests before and after, with the same bodies.
- The synchronisation checks do work: a missing barrier was reported in one list, across two lists and
  across two submits.
- I did not recount the fourteen breakages the work package claims.

## What sign-off needs

1. T1, T2 and T3 fixed as written, each with its test.
2. T4's `SAFETY` text, its line in Still open, and its step in RHI-11b.
3. T5 to T8 fixed or recorded, and the module spec's line on inferred transitions.
4. The full `xtask ci` at the merged head, with the layer clean.

RHI-11a stays provisional on RHI-10a to RHI-10d while those are in review.

## Must wait for a real GPU (VER-23)

- That layouts are right where they change how an image is stored, and that nothing is discarded by
  mistake: the whole CTS on a discrete GPU, layer on, including images with compression.
- T1's race, split barriers and event reuse on hardware that runs copies side by side.
- Aliasing with real layout moves (N2, T7).
- Two queues in the graphics family (T4), and separate compute and transfer families (RHI-11b).

## Only a person can

Run those hardware checks. Mark the work package `done`, or leave it to the delegated sweep. Take this
review back.
