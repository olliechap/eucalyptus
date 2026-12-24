# RHI-12a, Vulkan shaders, bind groups and compute: protected-area and `unsafe` review (delegated)

Decision Maker, 2026-12-23, under Ollie's standing instruction. Read by **Opus 5.6 (`claude-opus-5-6`)** as a subagent of the implementer's session. Read at `3c81cf9` against `b9178a0`. No repository code was changed. This is a delegated read, not a person's review.

**Run**, in a throwaway copy (since deleted), on lavapipe with the Khronos layer 1.3.275 and its synchronisation checks on:
- Probes of each reproduced finding below.
- A random test of dispatches, image stores, copies and barriers over several lists, 150 seeds, with results compared to a model. With whole barriers only, the bytes were right and the layer clean.
- `euc_rhi_vulkan`'s suites with trial fixes for S1 to S7 in place: unit 105, `compute` 18, CTS 300 and `vulkan` 21, all passed.

**Not run:** `xtask ci`, `euc_rhi`'s own CTS, a newer layer, any real GPU. I did not recount the sixteen breakages.

## Verdict

**Signed off (architect, delegated) once S1 to S7 are fixed as written, each with its test. No re-read is needed**, on condition that the full `xtask ci` passes at the merged head with the layer clean. Any other fix needs a read of that fix only.

The design is right. Descriptor pools, sets, views, pipelines and the compile thread are held long enough, apart from S1. Robust buffer and image access are required of the adapter and turned on.

## Findings that block

**S1. Dropping an encoder with a pass open, after the last `Device` handle, calls the driver on a destroyed device. Reproduced: segfault in `vkDestroyPipeline`.** `command.rs:371`; `pipeline.rs:40`.
`device` is the encoder's first field, so it drops first and tears the device down. `pass.bound` then drops the last `Arc<Compiled>`.
- Fix: make `self.pass = PassState::default();` the first line of `Drop for CommandEncoder`.
- Test: begin a pass, set a pipeline, drop the device, drop the encoder.

**S2. A colour texture moved to `DepthRead` is sampled in the wrong layout. Reproduced: VUID-VkDescriptorImageInfo-imageLayout-00344.** `barriers.rs:1341`, `before_uses`.
The barrier is logged as a mismatch and leaves the image in `GENERAL`. `fits` then accepts `DepthRead` for `ShaderRead`, while the descriptor says `SHADER_READ_ONLY_OPTIMAL`.
- Fix: accept `DepthRead` only when `states.usage.contains(TextureUsage::DEPTH_STENCIL)`.
- Test: that barrier, then a dispatch that samples. Only the `BarrierMismatch` is logged.

**S3. A layout may have any binding number and any array length. Reproduced: both crash.** `binding.rs:105`, `layout_problem`.
Binding `u32::MAX` segfaults lavapipe in `vkCreateDescriptorSetLayout`. An array of `u32::MAX` is accepted, and making a group from it aborts the process.
- Fix: refuse a binding of 1000 or more (`wgpu`'s default limit), and a count above `caps.max_bindless_resources`.
- Test: both refused, with the backend's message only.

**S4. A shader that reads a `Bgra8Unorm` storage texture reaches the driver as invalid SPIR-V. Reproduced: VUID-VkShaderModuleCreateInfo-pCode-08737, and the pipeline is `Ready`.** `shader.rs:26`.
naga gives the format as `Unknown` and asks for a capability only on stores, not loads. Stores already fail, as the device lacks that capability, so no use of the format works.
- Fix: remove the `Bgra8Unorm` row from `storage_format`.
- Test: a layout with it is refused for each access.

**S5. `dispatch_indirect` can name a buffer the list does not keep.** `pass.rs:363` and `:393`. From reading.
It takes the buffer's handle, then calls `keep` and ignores the answer. If another thread destroys the buffer in between, the list neither pins nor names it. The submit is accepted, and the GPU may read freed memory. Copies keep first and look up second.
- Fix: call `keep` before `bound_buffer`, and report `InvalidHandle` and return if either fails. A refused call may then keep a buffer it does not use, as copies do.
- Test: a destroyed argument buffer is reported once and nothing is recorded. The race itself needs no test.

**S6. A layout with a binding array escapes the limits on everything else in it.** `pipeline.rs:484`, `layout_problem`. From reading; the `SAFETY` text at `:434` is untrue for it.
`plain()` skips such layouts for every type, but only their sampled textures are checked elsewhere. An array beside more uniform buffers than the adapter allows reaches `vkCreatePipelineLayout`.
- Fix: skip update-after-bind layouts only for sampled textures (index 2). Count every layout for the other types, in both the per-stage and the whole-pipeline sums.
- Test: `layout_problem` on made-up limits.

**S7. Binding arrays are indexed without the feature that allows it.** `device.rs:134`; `caps.rs:185`. From reading; the layer does not report it.
Indexing an array of sampled images by anything but a constant needs `shaderSampledImageArrayDynamicIndexing`. The device turns on only the non-uniform feature. `wgpu-hal` turns on both.
- Fix: read it into `Supported`, require it in `bindless()`, and turn it on.
- Test: an adapter without it reports `bindless: false`.

## Findings that do not block: fix or record

- **S8.** Every descriptor pool has the update-after-bind flag (`binding.rs:185`), so all of them count against `maxUpdateAfterBindDescriptorsInAllPools`. Vulkan promises only 500,000, about 229 pools of this size, and nothing for an adapter without descriptor indexing. Use the flag only for layouts that need it, in pools of their own. RHI-12e at the latest.
- **S9.** A filtering, non-comparison sampler may read a depth texture (`shader.rs:284`), as on `wgpu`. Vulkan needs linear filtering for that depth format (VUID-vkCmdDispatch-magFilter-04553), and nothing checks it. Refuse the pair where the adapter lacks it. RHI-12b.
- **S10.** `keep_group` searches every group the list holds, so a list with thousands of transient groups pays the square of their number. Measure it with RHI-12b's recording work.

## Barrier tracking

I found no missed hazard. Work that came before the list, conflicts within it, and the list's end are each covered. Joined spans only grow, so they cost barriers and never miss one. Readback buffers cannot be storage buffers, so no dispatch needs a barrier to the host. S2 is the one wrong layout.

## The Choices

| Choice | Ruling |
|---|---|
| `ready` not cleared; work tracked per kind of use | **Accept** |
| One dispatch may not write a resource and use it otherwise | **Accept** |
| Depth sampled in the read-only depth layout | **Accept**, with S2 |
| Views, samplers and layouts never freed singly | **Accept** |
| A group owns nothing it names | **Accept** |
| Pools counted here | **Accept**, with S8 |
| Texel loads rely on robust image access | **Accept**, see below |
| Buffer accesses clamped in the shader | **Accept** |
| Render pipelines fail, naming RHI-12b | **Accept** |

**Texel loads.** `wgpu-hal` 31.0.1 also leaves loads unchecked when `robustImageAccess` is on. I confirmed that naga's `Restrict` writes invalid SPIR-V for unsigned coordinates. One difference should be recorded: `wgpu-hal` also turns on `robustImageAccess2` where it exists, which makes a load from a missing mip read zero. Do the same by RHI-12g, or say why not.

**Still open** is accepted, with two conditions for RHI-12g before the engine runs here: memory is zeroed, and an indirect dispatch over the limit is caught or shown impossible.

## Ruling on T6: the layer's false hazard

It is still false, and engine frames will meet it. The shortest case I found is a list that reads a texture, then a second list that reads it, moves it with a whole barrier and then with a split one. Whole barriers with the same scopes do not trigger it.

| 150 random seeds with splits | Seeds with messages | Bytes |
|---|---|---|
| Splits as events | 50 | right |
| Splits as one whole barrier at the end half | 0 | right |

**Ruling.** RHI-12g must settle it, or an earlier package if its tests meet it first, in this way:
1. Add a `DeviceDesc` field, `split_events`, `true` by default. When it is `false`, `set_event` returns `None`. The end half then issues the whole barrier, through the fallback that `end_split` already has.
2. Engine tests that turn the layer on for this backend set it to `false`. Stages, accesses and layouts are unchanged, so no barrier is widened. The layer stays fully on, with no message filtered.
3. Shipping devices keep events. So do this backend's own tests and CTS.
4. RHI-12g also runs its golden images once with events on and the layer off, so that the engine's real path is tested.
5. Add the shortest case as a test with events on. On layer 1.3.275 it expects exactly that one message. On any other version it prints the count.
6. When the gate's layer reports nothing for it, remove the field's use in tests.

Filtering the message, or adding stages to a barrier, stays forbidden.

## Only a person or a real GPU can

- Run the CTS and `tests/compute.rs` on a discrete GPU with the layer on (VER-23): layouts, compressed images, robust access past an edge and at a missing mip, and S7 and S8 on real limits.
- Run the T6 case on layer 1.4.304 or newer; agents may not install one.
- Mark the work package `done`, or leave it to the delegated sweep. Take this review back.

RHI-12a stays provisional on RHI-10a to RHI-11a while those are in review.
