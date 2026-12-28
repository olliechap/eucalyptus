# CHAR-48 as built, code and look, and CHAR-42's F1: review (2026-12-28)

Decision Maker (delegated by the project owner). Commits read on `char41`: `068d5a9d`, "Garment errors name the mesh
(CHAR-42 review)", and `9ad626f0`, "Garments ease into the skinned mesh, and pins follow the body's skinning (CHAR-48)".
I built and ran nothing; that the tests pass is the builder's report.

**Ruling: CHAR-42's F1 is confirmed. CHAR-48's look is accepted. Its code is accepted with one small change (F1 below),
which needs no second review.** With that the set, CHAR-41 to 44, 47, 48 and 51, has no review open.

## CHAR-42's F1

`Shared`, `Gap` and `TooLarge` carry the mesh's name and show it, and the new case makes `Shared` happen in the mesh
"light". S1 to S3 are taken.

## The look

I opened both strips, then enlarged each figure.

- The change is gradual. From 4.0 to 4.4 m the folds flatten and the cape comes in to the body, in one direction,
  with no jump, fold-over or hole. The shoulder edge stays where it is. The shadow follows.
- 4.4 m, where a tenth of the simulated shape is left, and 4.5 m, where none is, look like one motion. That is where
  the cut was.
- The largest step is from 4.2 to 4.3 m, the middle of the curve, as it should be. This is a hard case: at 3 m/s the
  stretch passes in 0.17 s. At the default 25 m edge it is 2.5 m long and takes 0.8 s, on a figure a fifth the size.
- A calf comes through the cape from 4.4 m on. That is the skinned cape of this figure, which nothing holds off the
  legs, and it did so past `Near` before this change. It is not a fault of the easing.
- The skinned cape has faint upright stripes, one to a column. The figure gives every other column a quarter of its
  weight on the pelvis, so the flat cape is slightly pleated. It is the test figure and not the drawing.

## What I checked in the code

- **The share.** 1 to 0.8 of the edge, 0 from 0.9, which is inside the 0.909 where hysteresis lets a character back.
  The edge is taken by tier, and the test holds it to `classify_from` from each side.
- **A share of 1** takes no new step in `shape`, so it is CHAR-42's path.
- **Motion.** `previous` is the eased place drawn the frame before, and a `still` frame has none.
- **Order.** `classify`, `place_all`, then `cloth::draw`, so the share and the palette are this frame's.
- **Bounds.** An eased vertex lies between two places that are each in the character's sphere.
- **At 0** the garment is not shown, so CHAR-41 carries it and does not step it. Garments now cost nothing in the last
  tenth of the near LOD.
- **Pins.** `aim` uses the method set, and the client sets it from `cloth_uses` each tick. The linear arithmetic is
  what it was.
- The LOD table, caps, hysteresis and shaders are not touched (D21, D22).

## The differences

- **`Skinning::palette_rows`: approved.** The rows must be the ones the character is drawn with.
- **Pins linear until the tick after the first frame: approved**, but see S1.
- **Allocation held by `changing_mesh_makes_no_room`: approved**, for the reason given for CHAR-42. The palette's list
  is kept by the store and grows only to the largest palette.
- **The morph limit: accepted.** A simulated garment has ignored morph targets since CHAR-11, so a garment with morphs
  already differs up close, and easing cannot mend that. Move the sentence from "Built" to "Still open", and say it in
  the guide in one line: do not put morph targets on a simulated garment.

## Required

**F1. `rigid_row` must make its rotation unit length, as the shader's `rigid` does.** The shader ends with
`normalize(q)`; the CPU copy does not. With a uniform scale the two agree. With a joint scaled unevenly the
quaternion's length is not 1, so in a blend of two joints that joint gets a different weight on the CPU, and a pin
leaves the drawn body. The step says "line for line the shader's". Normalise it, and add to `cpu_rows_match_the_pass` a
pose whose second joint is turned and scaled (1.3, 1.0, 0.8).

## Before the merge

- `euc_char_render` under `EUC_RHI_WEB_PROFILE=1`, for CHAR-42 and CHAR-48.
- The checks listed in the earlier reviews still stand, C1 to C4 of CHAR-41's among them, and then
  `cargo run -p xtask -- ci --affected --test-jobs 4` after `git fetch origin main`.
- The packages stay at `review`; a person marks them `done`.

## LGT-66: a later pull request

Later, as the coordinator leans. It is about the world cook's files and the light bake and shares no code with
garments; it is size M and not started; and this branch is already 16 commits past the `origin/main` in the worktree.
`world-partition.md` already says that a world cooked by the two commands gets nothing from WPART-46 until LGT-66, so
nothing is claimed that is not there. It depends on WPART-46, so start it from `main` once this is merged, and make it
the next one: its own text says "straight after WPART-46".

## Suggestions

- **S1.** A garment that no frame has drawn yet, which includes each promotion from a crowd, has linear pins for a
  tick. On a dual quaternion mesh that can show as a jump of the collar for one frame. Falling back to
  `Characters::mesh_skinning` of the character's mesh, and only then to linear, covers a method set for the mesh.
- **S2.** The guide says "the last tenth or two of the near level". Say it plainly: from 0.8 to 0.9 of the distance
  where the near level ends.
