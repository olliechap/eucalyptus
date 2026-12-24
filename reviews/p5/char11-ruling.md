# CHAR-11 Cloth shading: ruling (2026-12-23)

Decision Maker (delegated by the project owner). CHAR-11 is an outline (P5, M, `todo`; depends on
CHAR-05, done). Read on `main` at `8e78c6522`.

**Ruling: not ready. It waits for PHYS-12, and for the pushed crowd branch to merge.** Do not build it,
or a part of it, in this batch. Its replacement text is below, so nothing is lost by waiting.

## Findings that shape the ruling

- **There is nothing to shade.** The character spec's item 12 reads `ClothSim::positions()`. `ClothSim`
  and `ClothDeformSource` are in the docs and in no Rust file. `ClothSim` is PHYS-12 (P5, XL, `todo`),
  which waits on PHYS-10 (P4, XL, `todo`), which waits on PHYS-09. The outline's dependency on CHAR-05
  alone is wrong, and makes `plan --ready` offer work that cannot be finished.
- **The code it changes is being rewritten.** `origin/claude/project-thread-6e6hqn` is pushed, with
  CHAR-07 and CHAR-25 at `review`. It rewrites `euc_char_render`'s `feature.rs`, `lod.rs` and `parts.rs`
  and extends `euc_geometry`'s `skinning.rs`, which is where cloth would write its vertices.
- **The vertex order is not settled.** The specs say "authored vertex order", but the mesh cook reorders
  vertices for the vertex cache and splits them at UV and normal seams. Something must map simulated
  particles to drawn vertices. No doc says who makes that map, and `ClothMesh` belongs to PHYS-12.
- **The anisotropic sheen has no home.** Item 12 asks for one. The shading model contract gives a model
  a normal, one scalar and 7 bits, and no tangent. `reviews/rend15-extended-gbuffer-ruling.md` says
  CHAR-11 is deformed normals with no anisotropy.
- That same ruling set the precedent: do not build the cheap half with only a test as its caller and
  guess the costly half's contract.

## Decisions

D1. **Wait, with a true dependency.** `Depends on` becomes `CHAR-05, PHYS-12`; the status stays `todo`.
PHYS-12 is not finished, so `plan --ready` stops listing it. `blocked:` is not used: no decision is
missing. CHAR-25 is not on `main`, so it is named in the text now and added to `Depends on` by whoever
merges that branch or next edits this WP.

D2. **No early half.** Rebuilding normals from positions is small and easy to test, but it
has no caller, and its input (particle order, seams, triangle list) is what PHYS-12 will fix. Written
now, it would be written twice.

D3. **Ownership, for when it starts.** `euc_geometry` owns `ClothDeformSource` and `ClothDeform` in a
file of its own, and the upload into the skinned vertex buffer. `euc_char_render` owns the
implementation and the normals. `euc_physics` knows nothing of either.

D4. **The particle map is the cook's.** A cooked cloth mesh carries, for each drawn vertex, its particle.
Vertices split at a seam share a particle, so their rebuilt normals agree and the seam does not show.
PHYS-12's expansion must include this map or say who makes it. This is a request to that WP, not a
ruling on physics.

D5. **LODs.** Cloth moves the near mesh only. Farther meshes, crowds and impostors skin as they do now.
A missing or mismatched source (`None`, or a wrong count) falls back to skinning and is counted; it
never draws stale or partial vertices.

D6. **Sheen is separate.** Deformed normals work with any material. A cloth shading model is its own WP,
CHAR-44, below. CHAR-11's title and gate stay about normals.

## Replacement text for CHAR-11

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-05, PHYS-12 | todo |

**Scope.** Not ready: waits for PHYS-12 (`ClothSim` does not exist) and for CHAR-25, which rewrites the
files this changes (add it to Depends on once it is on `main`). See `reviews/p5/char11-ruling.md`.

A character's simulated garment is drawn where the simulation put it. `euc_geometry` gains
`ClothDeformSource`, `ClothDeform` and `GeometryFeature::set_cloth_source` as its spec sketches them.
`euc_char_render` implements the source from `ClothSim::positions()` and rebuilds area-weighted normals
over the cloth's triangles, with no allocation per frame once warm. The near mesh only.

**Gate.** On surfaces with a known normal (a plane, a cylinder, a sphere, and the sheet
`y = a sin(kx) cos(kz)` moving in time), every rebuilt normal is within 5 degrees of the normal from
finite differences of the surface function, boundary vertices included. The test picks its tessellation
from the curvature: a facet turns at most 5 degrees between neighbouring vertices, so the bound follows
from the mesh and not from a run. Control: last frame's normals on the moving sheet fail it.

**Also proven.**
- Vertices split at a seam have bit-identical normals.
- A degenerate triangle adds nothing; a vertex with only such triangles keeps its last valid normal,
  or its authored one. No output is ever NaN.
- Previous positions are the last frame's simulated ones, so a still garment has zero motion vectors.
  The first frame, and a teleport of the cloth's origin, give zero and not a streak.
- An instance at 100 km matches the one at the origin within the `f32` step of its local positions.
- A character without cloth has a bit-identical frame and the same skinning job count as before.

**Settings.** None expected. `physics.cloth_quality` is the simulation's.

**Goldens.** None needed for the gate. A picture of a garment would be a new baseline that a person
approves.

**Review.** Real-GPU run carried to VER-23. Person check: a garment in motion looks right, once PHYS-12
gives one.

**Spec.** Task slicing step 10; Goals item 12; geometry.md, "Cloth deformation".

## Must be true before an implementer starts

1. PHYS-12 is at `review` or `done`, with the particle map of D4 in its cooked mesh.
2. CHAR-07 and CHAR-25 are merged.
3. Someone re-reads this ruling against the code of that day and expands the text above to a full
   package. The API sketch in `geometry.md` predates the compute skinning pass; check it first.

## New outline: CHAR-44 Cloth sheen shading model

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-02 | blocked: decision (is isotropic cloth sheen enough?) |

**Scope.** Outline, filed by `reviews/p5/char11-ruling.md`; expand before starting. A registered cloth
shading model for woven and napped fabric, usable by any material graph and needing no simulation. The
sheen amount goes in the metallic slot and its roughness in the 7-bit parameter, on the existing
contract, with the next free model id. The sheen is **isotropic**: the G-buffer holds no tangent.

MAT-11's scope also names a cloth model, though registration itself came with CHAR-02. Whoever expands
CHAR-44 or MAT-11 first strikes cloth from the other, so it is built once.

**Open for a person.** The character spec's item 12 says "anisotropic sheen". Isotropic is less than
that. A person accepts the change of wording, or this waits for a tangent in the extended G-buffer.
This ruling does not decide it and the spec is not edited for it.

It is not in this batch: it needs its own expansion with an energy bound (a white furnace test), and
the lighting resolve it registers into is being changed by PR 1138.

## Edits this ruling asks for now

In one docs change, by whoever carries the rulings: CHAR-11's section replaced by the text above; the
CHAR-44 outline added, `blocked: decision`; CHAR-11's mention in `progress.md` says what it waits for. No Rust file changes.
The crowd branch edits the same build file, so expect a small conflict there and keep both sides.

## Must not

Add `ClothDeformSource` with no caller; stand in a fake `ClothSim`; edit `skinning.rs` before the crowd
branch lands; write anisotropy into the G-buffer; rule on PHYS-12's design from here; mark an Open
section Decided.

Note (2026-12-23): the sheen outline was filed as CHAR-40 and is CHAR-44 now, because CHAR-40 went to crowd textures on `main`.
