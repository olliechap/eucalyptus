# REND-15 (extended G-buffer target): defer until its first consumer, and the floor decided now

Decision Maker, for the project owner, 2026-12-18. Read on the REND-15 branch; no file in the
repository was changed by the ruling itself.

## Ruling: DEFER, with the design questions the code can already answer decided

REND-15 is not built now. It waits on MAT-09 and is expanded together with MAT-11, against the
bytes that MAT-11's first model (or CHAR-10's hair) actually declares. The one choice the
outline leaves open that the code already answers is decided below: how to get past the 32 B a
sample floor. The format is decided as well. The model-id-15 escape moves out to its own outline
WP (REND-58, P7).

## Q1. Should it be built now? No.

- **No model needs it.** Skin (1), eye (2) and teeth (3) all declare `extra_gbuffer_bytes: 0`
  (`euc_char_render/src/{skin,eye,teeth}.rs`). `ShadingModelRegistry::register` refuses any
  extra bytes (`ShadingModelError::ExtraBytes`). The only other descriptions are test models,
  and they also declare 0.
- **Both firm consumers are blocked.** MAT-11 depends on MAT-09, which is P4, XL and `todo`.
  CHAR-10 depends on MAT-11.
- **Neither conditional consumer is triggered.** CHAR-03 is done without a separate iris normal:
  "the iris plane is taken as the cornea's normal" is one of its stated limits. CHAR-11's scope is
  deformed normals checked against finite differences, with no anisotropy.
- **A build with only a test model would do the cheap half and guess the costly half.** The
  costly half is which passes attach the target and what the bytes mean. That depends on where
  the consumer draws: the single `materials.gbuffer` pass (`MATERIAL_PASS`) that holds
  every material, or `char.gbuffer`. It also depends on what the consumer stores. Neither is known
  until MAT-11 is expanded.
- **Timing.** P5 has 2 of about 104 packages done, so deferring inside the milestone delays
  nothing that could start sooner.

## Q2. The 32 B a sample floor: way 1 is decided now

The facts, from the code as it is:

- **Today's G-buffer.** It costs exactly 32 B a sample by WebGPU's rules (wgpu 31,
  `target_pixel_byte_cost`): `Rgba8UnormSrgb` 8 (it is charged 8, not 4), `Rgba16Float` 8 + 8,
  `Rg16Float` 4 and `R32Uint` 4.
- **What adapters report.** wgpu-hal 31 reports `max_color_attachment_bytes_per_sample` as 128
  on Vulkan, DX12 and GL (8 targets × 16). Metal reports 64 on Apple4 and later, 32 on Apple2
  and 3, and 128 on the macOS family. WebGPU's default is 32.
- **What the engine asks for.** `euc_rhi::device::device_limits` asks for the adapter's better
  values natively, so a native device gets 64 or 128. The web profile (`profile(.., web: true)`)
  asks for exactly the defaults, so it gets 32.
- **What CI runs on.** lavapipe reports 128.
- **What the engine reads.** `DeviceCaps` does not report this limit today.

**Way 1 is taken.** Adapters that report 40 B or more get the target. Every other device keeps
each model's thin encoding (the model word and the slot), which already works everywhere. That
leaves the fallback on the web profile and on Apple2 and 3 GPUs. Every native target the engine
ships on has room.

**Way 2 (a compute visibility-buffer resolve writing a storage texture) is rejected.**

- No compute resolve exists. `renderer.vis_resolve` and materials' resolve are raster tile
  draws (`PassKind::Raster`).
- Characters, terrain, ground cover, impostors and world statics draw the G-buffer by raster,
  with overdraw. Storage writes cannot be depth-ordered there.
- The deferred path with no compute has no resolve at all, and WebGL2 has no storage textures.
- Building a compute resolve would be a module-sized change, not an M.

**Way 3 (repacking the thin G-buffer) is rejected.**

- Because WebGPU charges the albedo target 8 B, splitting the normal into `Rg16Float` +
  `Rg8Unorm` (the spec's "oct 2×16, roughness/metal 2×8") saves at most 2 B. The target needs
  4 to 8.
- Integer albedo would break decal blending.
- Either change touches every G-buffer writer (renderer, materials, characters, terrain, ground
  cover, impostors, world statics) and changes every material module's hash.

**Format: `Rg32Uint`.**

- It holds the outline's full 0..=8 bytes. `Rgba8Uint` holds 4.
- It is already in `euc_rhi::Format`. `Rgba8Uint` is not.
- The 4 B it costs over `Rgba8Uint` matters only on a device that reports 36 to 39 B, and none
  does.
- A model's bytes are packed little-endian from bit 0 of `x`.

**Refinement of the outline's mask-0 rule.** Every feature draws the G-buffer in passes of its
own, so only a pass that draws pixels of a model with extra bytes attaches the target. Every
pipeline in such a pass declares the target, with write mask 0 if it writes none. All other
passes, and `GBUFFER_COLORS`, stay at five targets. That keeps the PSO lists from growing.

## Changes to the WP (for whoever edits the build spec)

Replace the REND-15 table row and Scope in `docs/game-engine/build/rendering/renderer.md`:

```text
| P5 | M | CHAR-02, MAT-09 | todo |

**Scope.** Extra per-pixel bytes for shading models that the thin G-buffer cannot hold. Expand
this WP together with MAT-11, against the bytes MAT-11's first model (or CHAR-10's hair)
declares. Decided (reviews/rend15-extended-gbuffer-ruling.md):
- `gbuffer.extended` is `Rg32Uint`: a model's `extra_gbuffer_bytes` (1..=8), little-endian from
  `x` bit 0. It is a sixth colour target, attached only where the device reports
  `max_color_attachment_bytes_per_sample` of at least 40 (`DeviceCaps` gains the field, in both
  backends). Elsewhere (the web profile, Apple2 and 3) no pass attaches it, and each model shades
  from its thin encoding. A compute resolve and a repack are rejected.
- Only a pass that draws pixels of a model with extra bytes attaches it. Every pipeline in such a
  pass declares it, with write mask 0 if it writes none. Other passes and `GBUFFER_COLORS` keep
  five targets.
- The graph creates it in a frame only when such a pass declares a write. It is never cleared,
  and aliasing is allowed. Lighting reads a texel only where the pixel's model word names a
  registered model with extra bytes. With no target, lighting binds a fallback and tells the
  model its bytes are absent.
- Standard frames, and frames of models without extra bytes, stay bit-identical, and no material
  module's hash changes.
- The id-15 escape is REND-58, not this WP.

**Spec.** Renderer spec, Data formats (thin G-buffer); materials spec, shading-model ids and the
2026-10-26 resolution under "4-bit shading models"; reviews/rend15-extended-gbuffer-ruling.md.
```

The old Spec line cites `reviews/char02-skin-gbuffer-decision.md`. That file is not in the
repository or on the project mount, so the citation is dropped. CHAR-02's Built paragraph in the
character build spec cites the same missing file. Leave that one as it is, and note it in the PR.

Add an outline WP after REND-57:

```text
### REND-58 The model id 15 escape

| P7 | S | REND-15 | todo |

**Scope.** Once ids 1..=14 are all assigned, model word id 15 means the real id is in
`gbuffer.extended`: bits 24..32 of `y` hold it (16..=255), the word keeps its 7 parameter bits,
and an escaped model has at most 7 extra bytes. The registry accepts ids 16..=255 only with the
target, and lighting dispatches on the real id. The WP decides what an escaped model draws on a
device without the target.

**Spec.** Materials spec, "4-bit shading models" (a v3 change owned by the renderer).
```

MAT-11 needs no dependency change. It already waits on MAT-09 and REND-15. Recommended for its
expansion, not binding here: draw materials whose model has extra bytes in a pass of their own, so
the other material pipelines keep five targets.

## What does not change now

- No code. The registry keeps refusing extra bytes and ids 15 and above.
- `ShadingModelDesc::extra_gbuffer_bytes` keeps its "0 until REND-15" doc comment.
- The id table, the renderer and materials specs, `progress.md` and the settings files are
  unchanged. The id 15 reservation stays as written.
- No setting is added. If the expansion needs one, it goes in `renderer.settings.ron` without
  `live: true` until it is read.
- `cargo run -p xtask -- plan --ready` stops listing REND-15 until MAT-09 is `done`.

## What the implementer of the doc change must not do

- Do not build any part of the target, the `DeviceCaps` field or the lighting binding in this
  change.
- Do not repack or reformat the thin G-buffer, and do not touch `GBUFFER_COLORS`.
- Do not mark any Open section Decided.
- Do not set REND-15's status to anything other than `todo`.
