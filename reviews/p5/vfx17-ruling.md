# VFX-17 Per-pixel lit particles and normal-mapped flipbooks: expansion ruling (2026-12-23)

Decision Maker (delegated by the project owner). VFX-17 is an outline (P5, M, `todo`; VFX-07 is
done). Read on `main` at `8e78c6522`.

**Ruling: ready, M, one session, no split.** Correctness is provable on lavapipe against a CPU twin.
Only cost needs a real GPU. No setting, crate, layout or image golden.

## Findings that shape the ruling

- The group 2 layout is ready: `particle_lit_inputs_layout_desc` is already visible to the fragment
  stage for every binding.
- The particle domain reads base colour, emissive and opacity, so a connected `normal` only warns
  today. Every output pin is emitted with its default whether read or not.
- `PARTICLE_VARYING_WGSL` uses locations 0 to 7. Adding a tangent to it would change every particle
  module's text, its hash and its pipeline cache entry.
- `mat_perturb_normal` without a tangent uses screen derivatives of an `f32` position, which are noisy
  far from the origin. A sprite knows its tangent exactly.
- Occluding smoke paint already swaps every forward-lit draw for the unlit default on every tier
  (`euc_vfx/src/feature.rs`), so rule 4 of VFX-11 holds if the new mode counts as forward-lit there.
- The outline's Spec line names `reviews/vfx07-lit-particles-flipbooks.md`, which does not exist.
- The open PR 1138 changes the forward-light WGSL and re-pins the particle module hashes. It does not
  change `fwd_direct` or `fwd_ambient_irradiance`, the two functions used here.

## Decisions

D1. **Opt-in.** `ParticleLighting::LitPerPixel`, a new variant at the end of the enum, chosen per
material. `is_lit()` is true for it. Nothing changes mode on its own.

D2. **Existing modules stay byte-identical.** The new varying, normal code and fragment entry are added
only to a `LitPerPixel` material's module. The pinned hashes are the proof and are not edited. The one
exception allowed: a particle graph that already connects `normal`, and the standard ones do not.
If another in the repository does, stop and say so.

D3. **Varying.** `ParticlePixelVarying` is `ParticleVarying`'s fields at the same locations plus
`tangent: vec4<f32>` at location 8, flat in structure (no nested struct), with `w` the handedness.

D4. **Stage API.** `ParticleVertexStage` gains `pixel: Option<ParticlePixelStage>`: WGSL and a vertex
entry returning `ParticlePixelVarying`. Only the sprite stage has one in this WP. A stage without it
draws `LitPerPixel` materials with its `lit_entry`, as volume materials already fall back.

D5. **Tangent frame.** The sprite's tangent follows increasing `u`, after the sprite's own rotation and
stretch; `w` is chosen so that `mat_perturb_normal`'s convention (+Y where `v` decreases) holds. The
base normal is the bent normal VFX-07 already gives each corner, interpolated and normalised. Flipbook
frames share one frame; the graph blends the two samples by `frame_blend`.

D6. **Light.** The same quantity as `Lit`, at the pixel: `fwd_direct(..).diffuse` plus
`fwd_ambient_irradiance / FWD_PI`, same arguments, no specular, no roughness. A graph that connects
`roughness` or `metallic` still warns. The lookup pixel is `fwd_pixel_of(in.world)`, never
`@builtin(position)`: it is right at any target size, so VFX-13's low-resolution target needs no change
here. Lighting is evaluated before any branch or discard (the GEOM-27 lavapipe fault).

D7. **Low tier.** At `vfx.tier` Low, a `LitPerPixel` material draws with the same material's per-vertex
pipeline. Medium and above draw per pixel. Both pipelines are built with the material on a stage that
has a pixel part, so a live tier change never compiles one mid-frame. Such a material counts twice
against the particle permutation budget, and the budget test says so.

D8. **Occluding effects.** Unchanged: smoke paint stays unlit on every tier, so the tier cannot change
what a player sees through it. The test states it for this mode.

D9. **Counters.** `ParticleDraw` says whether a draw is per pixel. The feature's counters gain
`pixel_lit_runs`; `lit_runs` still counts every lit run.

D10. **No new standard material.** The tests build their graph. A game makes its own from the guide.

## Replacement text for VFX-17

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VFX-07 | todo |

**Goal.** A few large particles (a fireball, hero smoke) are lit at each pixel with a normal map, so
a light close to one shows as a spot rather than a wash, and a flipbook's relief turns with the light.

**Read first.** Module spec: Implementation status (VFX-07, VFX-11, VFX-27), Performance.
`reviews/p5/vfx17-ruling.md`. VFX-07's Built paragraph. `euc_materials/src/{material,particle,shader,
compile,runtime}.rs`; `euc_vfx/src/{sprite,feature}.rs`; `euc_vfx/tests/{lit,flipbook,smoke}.rs`.

**Change.**
- `euc_materials`: the variant; the varying and `fs_material_particle_lit`; `normal` read in the
  Particle domain when the lighting is `LitPerPixel` (it still warns otherwise); the second pipeline,
  its manifest label and its cook records; `ParticleDraw`.
- `euc_vfx`: the sprite stage's pixel part; tier choice; counters; the CPU twin.
- Docs: module specs of vfx and materials-shaders (Implementation status), `progress.md`, and the
  guide or `what-to-use` page that lists particle lighting, if one does.

**API.**

```rust
// euc_materials
pub enum ParticleLighting { Unlit, Lit, Volume, VolumeIsotropic, LitPerPixel }

/// A stage's part for materials lit at each pixel. Appended to their modules only.
pub struct ParticlePixelStage {
    pub wgsl: String,
    /// A vertex entry returning `ParticlePixelVarying`.
    pub entry: String,
}
pub struct ParticleVertexStage { /* as now */ pub pixel: Option<ParticlePixelStage> }
```

The runtime call that resolves a draw takes whether per-pixel lighting is allowed. `ParticleDraw`
gains `per_pixel: bool`. The manifest label is `materials.<material>.particle.<stage>_pixel`; it must
stay under the existing label parser, and `<stage>_pixel` is refused as a stage's own name.

**Steps.**
1. Enum, varying, entry and compile; assert the pinned hashes first.
2. Stage API and checks (empty entry, an entry name already used), the two pipelines, cook records.
3. Sprite tangent and pixel entry, with the CPU twin beside it.
4. Tier choice, occluding rule, counters.
5. Tests, docs, gate.

**Tests.** The tolerance is VFX-07's: `|gpu - twin| <= 2e-3 + 1e-2 * |twin|` per channel.
- Near light: a point light 0.25 m in front of the centre of a 2 m sprite. Inverse square alone makes
  the centre `(0.25^2 + 1 + 1) / 0.25^2 = 33` times the corner. The frame matches the per-pixel twin at
  every covered pixel; the per-vertex twin, as a control, fails the same tolerance at the centre.
- Normal map: a tilted constant normal matches the twin, and the unmapped twin fails.
- Flat map: a constant (0, 0, 1) normal is within the tolerance of an unconnected pin.
- Handedness: a normal tilted to +X is brighter with the light on the +`u` side than on the other, and
  the same for +Y towards decreasing `v`; again with the sprite rotated 90 degrees and with `u` flipped.
- Flipbook: two frames tilted opposite ways, at blends 0, 0.5 and 1, match the twin of the blended
  normal; at 0.5 the result is symmetric about the centre within the tolerance.
- Far from the origin: the near-light case at 100 km gives the origin case's frame within the tolerance.
- Target size: the same view at half resolution matches the twin (D6).
- Low: the frame is bit-identical to the same graph as `Lit`. Low to High and back compiles nothing.
- Occluding: smoke paint with this material is bit-identical at every tier, with spawn scale held at 1.
- Fallback: ribbon, beam and mesh draws of this material equal `Lit`, and `per_pixel` is false.
- Existing: `standard_modules_hash_as_before_virtual_textures` passes unedited, and a PSO cook of the
  standard library has the records it had before.
- Counters, permutation count and the `normal` warning for the other four modes.

**Settings.** None. The live `vfx.tier` chooses; the material opts in.

**Goldens.** None. Every check is against a twin or another frame of the same run.

**Done when.** `cargo test -p euc_materials -p euc_vfx`; `xtask ci`; status `review`.

**Review.**
- Real-GPU run: carried to VER-23.
- Person check, carried to VER-20: the fragment cost on the reference machine. `bench_explosion_hero`
  with its fireball set to `LitPerPixel` stays within the spec's row (target 2.0 ms, hard limit 2.5 ms).
  Nothing on lavapipe says anything about this, and the hand-in must not suggest it does.

## If PR 1138 lands first or second

It re-pins the hashes for its own reason. Rebase onto it and take its values. This WP never edits them;
if they differ after the rebase, this WP changed a module it must not change.

## Follow-ups

- **VFX-28** (new outline, P6, M; depends on VFX-17, VFX-27): pixel entries for the ribbon, beam and
  mesh stages, and lighting-volume modes evaluated at the pixel.

## Must not

Edit `euc_renderer`, `euc_lighting` or a pinned hash; change a group 2 layout; add specular; make a
standard material per-pixel; add a setting; relax the tolerance to pass; mark an Open section Decided.
