# POST-10, POST-11, POST-19 and TERR-13 ruling: four XL rendering packages

Decision Maker for Ollie (delegated while he is away), 2026-12-19. Checked against `main` at
`40dede62e`. Commit this file as `reviews/p5-xl-rendering-ruling.md` in the docs PR that applies it.

`plan --ready` lists all four because each names only finished dependencies. None of them can go
ahead as written. Two wait on a person, one waits on evidence, and one depends on engine work that is
not built yet. The one piece an agent can build now is POST-34 (section 6).

Numbering: on `main` and every `origin/claude/*` branch the highest numbers are POST-33 (#1121 and
#1122) and TERR-39 (`claude/wthr-09`). New packages here are POST-34 and TERR-40 to TERR-41. If a
number has been taken by the time this is applied, use the next free one.

## 1. What I measured

Lavapipe (llvmpipe, Mesa 25.2.8, LLVM 20), debug build. A scratch copy of `main` with one probe
test added: `euc_post/tests/gpu.rs`'s own `upscale_scores` scenes at a 128-pixel output, against
the 16x supersampled pose. Nothing was committed. Each cell is mean FLIP over the last 8 frames;
ghost is the share of pixels more than 0.1 luma off.

| Scene | Scale | TAAU | FSR 1 (TAA at render size) | Bilinear |
|---|---|---|---|---|
| Thin wires | 67% | 0.0159 | 0.0178 | 0.0375 |
| Thin wires | 50% | 0.0246 | 0.0336 | 0.0552 |
| Thin wires | 33% | 0.0434 | (held at 50%) | 0.0876 |
| Pan | 67% | 0.0289 | 0.0298 | 0.0396 |
| Pan | 50% | 0.0332 | 0.0404 | 0.0540 |
| Pan | 33% | 0.0422 | (held at 50%) | 0.0781 |
| Moving wire | 67% | 0.0079, ghost 0.69% | 0.0076, 0.73% | 0.0086, 0.81% |
| Moving wire | 50% | 0.0062, 0.37% | 0.0129, 0.27% | 0.0084, 0.79% |
| Moving wire | 33% | 0.0087, 0.74% | (held at 50%) | 0.0085, 0.78% |

The whole probe took 152 s. Mesh shaders: wgpu 31.0.1 has `Features::EXPERIMENTAL_MESH_SHADER`
and this lavapipe adapter reports it (multiview off). But `euc_rhi` creates every device with
`ExperimentalFeatures::disabled()`, and turning it on needs `unsafe` in a crate that is
`#![deny(unsafe_code)]` but for one PSO-cache call. wgpu documents that naga's mesh shaders fail
on llvmpipe (wgpu #8727, Mesa #14376); naga supports them only on Vulkan, and WebGPU has none.

## 2. POST-19 Temporal FSR (FSR 2/3): defer, with a trigger

**Does it earn its place beside TAAU? Not now.** The WP's own test: "if TAAU holds the spec's
bounds, a port of this size may not be worth it". TAAU holds them:
at 67% it uses 20 to 36% of the 0.08 ceiling, at 50% 25 to 33% of the 0.10 ceiling, and at 33%
(no ceiling) it stays under the 50% one. TAAU beats FSR 1 in every cell but the moving wire at
67%, where they are 0.0003 apart. Every ghost share is under the spec's 1%.

What the repo cannot show: there are no approved quality goldens (the scenes stand in for
`thin_wires`, `foliage_motion` and `fast_strafe`); no real GPU has run this (VER-23 carries it);
and no scene has alpha-tested foliage or particles, which is where FSR 2's reactive and
transparency masks earn their cost.

TAAU's known limit also applies to FSR 2: a moving feature thinner than a render pixel fades.
At 33% TAAU is no better than bilinear on the moving wire (0.0087 against 0.0085).

An XL port of about ten passes needs a reason, and the reason is not there yet. Defer.

**Status** `todo` becomes:
`blocked: trigger (TAAU misses a quality bound, or a game asks; reviews/p5-xl-rendering-ruling.md)`

**Add after the table, before Scope:**
> **Ruling (delegated, Decision Maker, 2026-12-19, `reviews/p5-xl-rendering-ruling.md`).**
> Deferred. On lavapipe, TAAU holds the spec's quality ceilings with room to spare at 67% and 50%,
> stays under the 50% ceiling at 33%, and beats FSR 1 on the same scenes (POST-34 keeps this
> comparison as a test). Unblock when any one of these happens:
> (1) VER-23's real-GPU run or an approved quality golden puts TAAU over a spec ceiling;
> (2) a foliage or particle scene shows ghosting over the spec's bound that a reactive or
>     transparency mask would fix;
> (3) a game records the need in its `docs/engine-improvements.md`;
> (4) a person refuses POST-10 under D13 and a 33% to 50% quality gap is measured.
> When it is unblocked, the first slice is the lock and accumulation CPU references, plus a
> `fsr2` plugin that passes POST-34's comparison. Record the FidelityFX release, its commit and
> its licence text, and add a `ported.ron` notice (PKG-25). FSR 4 stays out.

Must not change: Scope, size, Depends on.

## 3. POST-10 ML upscaler: block on a person; do not split now

It needs two things a person must give: `euc_inference`, which is BEH-15's, `blocked: decision
(a person approves on-device inference and the runtime's licence)`; and approval of the upscaler
as a feature (README D13, POST-D7). Training also needs compute outside the engine, and shipped weights need their training-data
licence recorded.

A dataset tool has no consumer until both approvals exist, and it would go stale. The evaluation
half is POST-34, which serves POST-19 now and POST-10 later.

**Status** `todo` becomes:
`blocked: decision (a person approves the ML upscaler under D13, and BEH-15's euc_inference)`

**Depends on** `POST-06` becomes `POST-06, BEH-15`.

**Add after the table, before Scope:**
> **Ruling (delegated, Decision Maker, 2026-12-19, `reviews/p5-xl-rendering-ruling.md`).**
> Blocked until a person approves the ML upscaler as a shipped feature (D13: only through
> `euc_inference`, off in deterministic and competitive modes) and BEH-15 builds `euc_inference`.
> When it is unblocked, split it before starting:
> - the dataset tool (16x supersampled captures of engine-rendered scenes only, with provenance);
> - the `euc_inference` integration behind `Upscaler` (name `ml`);
> - evaluation on POST-34's scenes against the spec's 0.06 bound at 50%.
> Training stays outside the engine.

## 4. POST-11 Frame generation: defer; no split now

Vendor generators (DLSS FG, XeSS FG) are under POST-20's licence gate. FSR 3 frame generation is
MIT, so an agent may port it, but it needs optical flow, interpolation, present pacing, a scene
buffer without the UI with the HUD composited on generated frames, and `added_latency_ms` in the
kernel's latency markers. Latency markers are on Human review required, and pacing and
input-to-photon latency can only be checked on a real display. The spec's trigger, "frame
generation demand from single-player", has not fired; POST-D3 keeps it off by default.

**Status** `todo` becomes:
`blocked: trigger (a game asks for frame generation; vendor generators wait on POST-20)`

**Add after the table, before Scope:**
> **Ruling (delegated, Decision Maker, 2026-12-19, `reviews/p5-xl-rendering-ruling.md`).**
> Deferred until a game records a need for frame generation, or the flagship 4K/60 target misses
> at 50% render scale on reference hardware. When it is unblocked, expand it into:
> (a) the `FrameGenerator` trait, a UI-less scene buffer with the HUD composited on generated
>     frames, and `added_latency_ms` through the kernel's latency markers (a person reviews the
>     markers);
> (b) the FSR 3 frame generation port (MIT: record the release, commit and `ported.ron` notice),
>     with interpolation quality tested offline against the rendered middle pose, and pacing and
>     latency as a person's run on a display.
> Vendor generators stay under POST-20. Competitive stays forbidden (POST-D3).

## 5. TERR-13: split by what each part waits on

None of the three parts can be built or tested here now. **Mesh shaders:** the RHI does not
expose them (RHI-16, `todo`, behind RHI-12 and RHI-13), and llvmpipe is unreliable for naga's.
**Virtual foliage:** needs geometry's cluster traversal and masked clusters (GEOM-08, GEOM-09,
both `todo`). **Deformation:** its persistent half needs TERR-38 (`todo`), and it conflicts with
terrain invariant 1 (CPU `sample`, collider and rendered LOD 0 agree within 1 cm) unless physics
and vehicles agree a rule; persisting tracks in cells is a payload format change (Human review).

A camera-centred deformation field without persistence could be built on lavapipe. Without the
rule for invariant 1 it would build the wrong thing, so it is not ruled ready.

GPU-ranked VT requests are not terrain's: `euc_renderer_vt` ranks the pages (REND-04). If the
CPU extract row (`euc.terrain.extract`, 0.2 ms) misses on reference hardware, the renderer's
build spec files that work. No WP is filed here.

**Replace TERR-13** (heading, table and Scope) with:
> ### TERR-13 v2: mesh-shader terrain path
> | Milestone | Size | Depends on | Status |
> |---|---|---|---|
> | P5 | L | TERR-04, RHI-16 | todo |
>
> **Scope.** Split from the v2 outline (`reviews/p5-xl-rendering-ruling.md`). CDLOD leaves drawn
> by a task and mesh shader pair where `DeviceCaps` reports mesh shaders. The indirect draw stays
> as the fallback and on WebGPU. Output matches the indirect path within the crack-free goldens
> (TERR-15). Expand only when `terrain.draw` misses its row on reference hardware or GEOM-11 has
> made the mesh-shader path a shared one. A test runs on lavapipe only if wgpu's mesh shaders run
> correctly there. GPU-ranked VT requests are the renderer's, not this WP's.
>
> **Spec.** Evolution path v2; Heightfield and LOD.

**New TERR-40** (after TERR-13):
> ### TERR-40 v2: persistent foliage as geometry clusters
> | Milestone | Size | Depends on | Status |
> |---|---|---|---|
> | P5 | L | TERR-18, GEOM-09 | todo |
>
> **Scope.** Split from TERR-13. Trees and bushes drawn through geometry's cluster DAG,
> traversal and masked clusters (alpha-free cluster geometry where the type has it), in place of
> instanced meshes and impostors. Gate: `forest_dense` within its row, and the same instances drawn.
> Expand when GEOM-09 is done.
>
> **Spec.** Evolution path v2; Foliage and scatter.

**New TERR-41** (after TERR-40):
> ### TERR-41 v2: snow and mud deformation
> | Milestone | Size | Depends on | Status |
> |---|---|---|---|
> | P5 | L | TERR-38, TERR-10, WTHR-07 | todo |
>
> **Scope.** Split from TERR-13. Wheels and feet press tracks into snow and mud, as deep as
> `SurfaceWetness` allows. The tracks fill back in over time, and persist through TERR-38's cell
> marks. The expansion must first bring two things for a ruling:
> - how deformation squares with invariant 1 (the CPU `sample`, the collider and LOD 0 agree
>   within 1 cm) and with tyres and footsteps;
> - whether persistence changes a payload format (Human review required).
>
> **Spec.** Evolution path v2; Terrain virtual texture (persistent marks).

Must not change: TERR-14 and its Depends on TERR-13; TERR-38; the module spec's invariants and
evolution path.

## 6. The one implementation PR: POST-34

**New POST-34** (after POST-33):
> ### POST-34 TAAU at 33%, and every upscaler compared on the quality scenes
> | Milestone | Size | Depends on | Status |
> |---|---|---|---|
> | P5 | S | POST-06 | todo |
>
> **Goal.** `r.post.scale` and `TAAU_CAPS` allow 33%, and no test covers it. FSR 1 and TAAU have
> never been scored on the same scenes. This WP adds both as tests, so POST-19's trigger and
> POST-10's evaluation have a standing measure. It changes no shader, setting or default.
>
> **Change.** `euc_post/tests/gpu.rs` only: a helper that renders each scene's supersampled
> reference once per scale and scores TAAU, `fsr` and bilinear against it. Docs: the table in
> the module spec's Implementation status.
>
> **Tests.**
> - `taau_quality_at_33_percent`: thin wires and pan each within its lavapipe measurement plus
>   about 30% and at most 0.8 times bilinear (measured 0.50x, 0.54x); the moving wire within the
>   spec's 1% ghost bound and 1.1 times bilinear (not better there: the known thin-feature
>   limit, said in a comment).
> - `upscalers_compared_on_the_quality_scenes`: at 67% and 50%, FSR 1 on thin wires and pan
>   within its measurement plus about 30% and at most 0.8 times bilinear; its moving-wire ghost
>   within 1%; FSR held at its 50% floor when asked for 33%; the table printed (`eprintln!`).
> - Every existing test passes unchanged.
>
> **Done when.** `cargo test -p euc_post --test gpu` on lavapipe; `cargo run -p xtask -- ci`.
> Render each reference once; the added GPU time stays near two minutes in debug.
>
> **Review.** Bounds are measurements plus about 30% (Person check: carried to VER-23 for a real
> GPU). No spec ceiling is added or changed; the test table may gain a measured 33% note only.
>
> Record, not fix: FSR 1 at 50% scores worse than bilinear on the moving wire (0.0129 against
> 0.0084). Name it in the PR as a follow-up for a person to weigh.
>
> **Spec.** Testing and acceptance criteria (Golden quality); What to build items 2 and 3.

Notes for the implementer: today's TAAU test comments lag main (0.0172 there, 0.0159 measured);
leave them (rule 1) and say so in the PR. `progress.md` changes only if the post row names tests.

## 7. Applying it, and what must not happen

The docs PR touches:
- `docs/game-engine/build/rendering/post-upscaling.md`: POST-10, 11 and 19 as above, and POST-34
  added;
- `docs/game-engine/build/world/terrain-foliage.md`: TERR-13 rewritten, TERR-40 and 41 added;
- this file, committed as `reviews/p5-xl-rendering-ruling.md`.

Nothing built changes, so the Implementation status sections and `progress.md` stay as they are.
Run `cargo run -p xtask -- check-plan`; every `blocked:` reason above is non-empty. Then run
`plan --ready`: it should list POST-34 and none of the four.

Must not: mark any Open section Decided; set a status past `review` (a person marks `done`); add,
download or link any vendor SDK, binary or header (DLSS, XeSS, Streamline) or a `deny.toml` or
`licence_texts/` entry for one; add an inference runtime or `ort`; turn on wgpu's experimental
features or add `unsafe` to `euc_rhi` (RHI-16's); add game content (tests generate their scenes);
change the competitive rules or hash, `r.post.upscaler`'s choices or any spec ceiling; change
TERR-14, TERR-38, the terrain invariants, or #1121's POST-20 and POST-29 text.

For RHI's owner, a note and not a ruling: wgpu 31 exposes mesh shaders itself. RHI-16's
dependence on the native backends (RHI-12, RHI-13) may be worth revisiting when RHI-16 is
expanded.
