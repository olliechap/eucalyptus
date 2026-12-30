# RHI-12b, Vulkan render pipelines, passes and draws: protected-area and `unsafe` review (delegated)

Decision Maker, 2026-12-30, under the standing instruction. Read by **Opus 5.6 (`claude-opus-5-6`)**
as a subagent of the implementer's session. Read at `0c1adcdf` against `3853f5660`. No repository
code was changed. This is a delegated read, not a person's review.

**Run**, in a scratch crate outside the repository, on lavapipe with the Khronos layer 1.3.275 and
its synchronisation checks on:
- A random test of lists of clears, draws (direct, indexed, indexed indirect), dispatches, copies,
  sampled reads and storage writes, with every texel compared to a model. Resources are destroyed
  between recording and submit, lists go in another order, and one in ten is dropped. 1,500 seeds
  (65,975 operations), then 700 seeds with random whole barriers (31,019): no wrong texel, no layer
  message, and nothing left waiting to be destroyed.
- 400 random lists of depth writes, clears, read-only depth tested and sampled at once, and depth
  read by draws and dispatches: values right, layer clean.
- Odd pipelines and passes: topologies, polygon modes, sample counts, formats, blends, depth biases
  and clear values with NaN, viewports at the limits, empty scissors. Layer clean.
- Probes of the fragment built-ins, which found R2 and R3.

**Not run:** the repository's own suites, `xtask ci`, a newer layer, any real GPU. I did not recount
the implementer's breakages.

## Verdict

**Signed off (architect, delegated) once R1 to R3 are fixed as written, each with its test, and the
text of N1 is corrected. No re-read is needed**, on condition that the gate passes at the merged
head with the layer clean. Any other fix needs a read of that fix only.

| Asked | Ruling |
|---|---|
| `unsafe` blocks and their SAFETY comments | **Accept**, with R1 to R3 and N1 |
| A list runs with what was destroyed since (RHI-10b's H1) | **Accept**; N2 asks for one more test |
| The other Choices | **Accept**, one with N1 |
| The changed test in `tests/compute.rs` | **Accept** |
| The CTS area `timestamps` | **Accept**, with N6 |
| `engine/ci/pre-merge.ron` | **Accept** |

## Findings that block

Paths are under `engine/crates/rendering/euc_rhi_vulkan/` unless they say otherwise.

**R1. A marker on a copy queue with a family of its own is an invalid call. From reading.**
`src/command.rs:395`, `:412` and `:434`; `src/labels.rs:53`, `:67` and `:79`.
The three label commands need a command pool whose family has graphics or compute
(VUID-vkCmdBeginDebugUtilsLabelEXT-commandBuffer-cmdpool, and the same for End and Insert).
`plan_queues` gives `Copy` a transfer-only family where the adapter has one, and
`device.encoder(QueueKind::Copy).begin_marker("x")` is a safe call that reaches it. The `# Safety`
sections do not name the condition, so the SAFETY comments that rely on them are incomplete.
Lavapipe has one family, so no test here can meet it.
- Fix: outside a pass, record no label unless the queue's family has graphics or compute. Keep
  counting the markers, so an unmatched `end_marker` is still reported. Add the condition to the
  three `# Safety` sections.
- Test: a unit test of the helper that decides, on made-up families: graphics, compute only, and
  transfer only.

**R2. A fragment shader that uses `@builtin(sample_mask)` reaches the driver as invalid SPIR-V.
Reproduced, for an input and for an output: VUID-VkShaderModuleCreateInfo-pCode-08737
(SampleMask-04359), and the pipeline is `Ready`.** `src/shader.rs:97`, `Interface::of`.
naga 31.0.1 writes the built-in as a scalar, and Vulkan needs an array. It is the same kind of fault
as RHI-12a's S4. No engine shader uses the built-in.
- Fix: refuse it in `Interface::of`, in and out, with the backend's own message, until a naga
  release writes it right. Say so under Still open.
- Test: one pipeline with the input and one with the output. Both fail, with only the backend's
  message.

**R3. A fragment shader's built-in inputs are not counted against the adapter's limit. Reproduced:
VUID-RuntimeSpirv-Location-06272, and the pipeline is `Ready`.** `src/raster.rs:190`,
`check_varyings`.
Only the position's four components are set aside. With 31 locations, which the check allows on
lavapipe, `front_facing` or `sample_index` goes over `maxFragmentInputComponents`. With 30 it is
clean. `wgpu` deducts for these built-ins.
- Fix: have `Interface` record that a fragment shader reads a built-in other than the position, and
  set one more location aside for its inputs when it does. Counting as `wgpu` does is as good.
- Test: at the adapter's limit, `front_facing` is refused with only the backend's message; with one
  location fewer the pipeline is `Ready`.

## Findings that do not block: fix or record

**N1. The text on indirect draws says too much. Correct it with the fixes above.**
`src/render_pass.rs:10`, the SAFETY comment in `replay` (`src/render_pass.rs:632`), and the Choice
in `docs/game-engine/build/rendering/rhi.md:1661`.
Robust buffer access covers vertices. It does not cover indices past the bound index buffer without
`robustBufferAccess2` (VUID-VkDrawIndexedIndirectCommand-robustBufferAccess2-08798), or a
`firstInstance` other than zero without `drawIndirectFirstInstance` (-firstInstance-00554). `wgpu`
checks such arguments on the GPU. So a safe call can still ask for an invalid draw.
- Fix: say in all three places that the contents of the arguments are the caller's, and that these
  two rules are not checked. Add both to the item for RHI-12g under Still open, on the condition the
  RHI-12a ruling set for dispatches: caught or shown impossible before the engine runs here.

**N2. No test covers a destroyed resource in a list whose submit loses the device.**
`src/queue.rs:1175`. The code is right.
- Test wanted: record a list, destroy its buffer, `wait_idle`, `lose_next_submit`, submit, collect.
  `pending_destroy` is still 1.

**N3. `maxFragmentCombinedOutputResources` is not checked** (VUID-RuntimeSpirv-Location-06428).
`wgpu-hal` caps its limits by it, except on vendors whose reports are wrong. Record for RHI-12g.

**N4. An indexed draw with a strip topology runs here and is refused by `wgpu`,** as
`euc_rhi/src/pipeline.rs:1682` sets `strip_index_format: None`. Record it. Either `euc_rhi` gives a
strip index format, or both refuse.

**N5. A draw refused for a clash leaves the uses added before the clash in the pass.**
`src/pass.rs:636`. A later valid draw may be refused, or get a wider barrier. No barrier is missed.
Record.

**N6. The first half of `in_stream_reads_validate_passes_and_timestamps` needs no timestamp, but
Vulkan drops the whole test.** `euc_rhi/tests/cts/readback.rs:976`. That half checks that
`read_buffer` inside a render pass is refused. Split the test, or check it in `tests/draws.rs`.

**N7. A doc names the old test file.** `docs/game-engine/modules/core/runtime-kernel.md:67` says
`tests/smoke.rs`; it is `tests/client_smoke.rs`.

**N8. Small things.** Over-long comment lines: `src/barriers.rs:1504`, `src/queue.rs:1099`,
`tests/cts/main.rs:6`. The SAFETY comment of `Names::set` says the object was just made, but a
recycled command buffer was only just begun; say that nobody else has it.

## Barrier tracking

I found no missed hazard, by reading or in the random tests. Attachments join the pass's uses first,
so a depth target that is tested and sampled stays in the read-only depth layout. Every use in the
pass goes into one barrier ahead of it, and writes left open get the barrier at the list's end.
Splitting a barrier into commands of 16 only adds order. Masking stages by the queue's family now
drops the accesses that belong to them, which is right.

## The change to RHI-10b's H1

**Accept.** It matches `wgpu`, and it is safe:
- The list's pins keep each entry and its slot until the list is let go, so no handle is reused.
- `destroyed_uses` and `used_after_destroy` run under the submit lock, before the lists let go. A
  destroy that has begun but not queued its item waits for that lock, and takes this serial or a
  newer one.
- `used_after_destroy` raises everything still pinned, and each heap retired after a raised item.
  That can only delay a free.
- On a lost device the serial never completes, so nothing is freed early. On any other failed submit
  nothing ran, so nothing needs raising.
- The lock order, retired items then tables, is the one `collect_resources` uses.

A placed resource that was destroyed is still refused. That is right, as its memory may already
belong to another.

## The Choices

| Choice | Ruling |
|---|---|
| A pass is recorded when it ends, after one barrier | **Accept** |
| A pass is one usage scope | **Accept**, with N5 |
| A draw that does not fit is refused and left out | **Accept**, with N1 for indirect arguments |
| `DontCare` clears to zero | **Accept** |
| A read-only depth, and a stencil nobody asked for, are stored with `NONE` | **Accept** |
| A list runs with what was destroyed since it was recorded | **Accept**, see above |

## The other rulings

**`a_group_with_a_destroyed_resource_is_never_bound`: accept.** Its first half now asserts that the
list runs and changes the buffer, which is the new rule. Its second half still asserts that a group
bound after the destroy is refused and the buffer stays as it was. The name still fits.

**`timestamps` in the CTS: accept.** For `wgpu` the area expands to every test, and the bodies are
unchanged. For Vulkan it drops eight tests: two on labels, four on lifetimes and two on readback.
Each names a timestamp pool or a loss report, which are RHI-12c's. N6 is the one half test lost with
them. RHI-12c must turn the area on.

**`engine/ci/pre-merge.ron`: accept.** The only change is `--test smoke` to `--test client_smoke`.
The file was renamed without a change to its contents, and the `[[test]]` name in `Cargo.toml`
matches. No check was removed or loosened.

**The breakage that fails no test: accept.** Neither the driver nor the layer reports a label left
open. By reading, `end_render_pass` and `end_compute_pass` close each one.

**RHI-12a:** S1's fix still holds with the new state, and S9 and S10 are closed.

## Only a person or a real GPU can

- Run the CTS, `tests/draws.rs` and `tests/compute.rs` on a discrete GPU with the layer on (VER-23):
  compressed attachments, real limits, and a marker on a transfer-only family (R1).
- Check store operations on a tile-based GPU.
- Mark the work package `done`. Take this review back.
