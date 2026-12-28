# CHAR-42 as built, and CHAR-43's F1: review (2026-12-27)

Decision Maker (delegated by the project owner). Commits read on `char41`: `1bb3af39`, "GarmentDef::check tries a
garment on the mesh the cook would write", and `ad7c996d`, "Garments on a character's lighter meshes (CHAR-42)".
I built and ran nothing; that the tests pass, and the binding times, are the builder's report.

**Ruling: CHAR-43's F1 is confirmed and CHAR-43 is accepted. CHAR-42 is accepted with one small change (F1 below),
which needs no second review.** Every difference listed in "Built" is approved.

## CHAR-43's F1

Done as asked. `check` binds the scene as given, then again with the mesh `optimize_mesh` makes. `bind` compares no
streams and the cook is unchanged. The test has the loose `bind` as its control and passes at 1 mm. The guide's test
calls `check`, and the message and the guide say to move the edge. Giving back the `Garment` in place of `()`, and the
`Cook` error, are fine. S1 and S2 are taken.

## What I checked in CHAR-42

- **One simulation (D20).** A lighter garment is bound once with the part, one binding for each place, so a seam gets
  the same bits. The left-over is in the triangle's own axes and is dropped where the triangle is flat.
- **The search.** Triangles start at or below `x` in one half and above it in the other. Each half stops only when the
  distance along the axis alone is past the best found, with the widest triangle allowed for. Equal distances take the
  lower triangle. `the_search_misses_nothing` compares it with a plain search.
- **The facing rule** falls back to all triangles only when none faces the place. The lining test has its control.
- **Drawing.** `shape` picks the surface by the mesh drawn. A change of mesh starts from that mesh's authored vertices
  and is `still`, so neither old normals nor old positions cross over.
- **Bounds.** The sphere grows by the farthest left-over. A placed vertex is inside its triangle but for that, and the
  bounds test draws a garment that does lie outside the simulated one.
- **Without LODs.** `cloth_part` is the new call with an empty list, `rebuild`'s arithmetic is unchanged and the sphere
  grows by 0.
- **D21 and D22.** The LOD table, caps, hysteresis and shaders are not touched.
- `lods` is empty by default and still version 1, as the package says. An older engine refuses a file that has it, by
  the field's name; that is harmless while version 1 is only on this branch.

## The differences

- **Allocation, by pointers and capacity: approved.** My line for `cloth_alloc.rs` could not be done: a frame of the
  renderer allocates, and `shape` is private. The unit test shows that the two lists never grow, the larger LOD
  included. It would not see a temporary allocation inside `shape`. I read for one: `on` searches a short list, `place`
  fills a list that has room, and `rebuild` is the code `cloth_alloc.rs` already counts. That is enough.
- **Binding times: they pass.** 2.4 ms and 292 ms are both under the one second line. Sorting from the start is
  approved, though the line would have asked for it only above a second. It is a cost at load, once a part. See S1 for
  what the times do not cover.
- **Four tests as unit tests in `src/cloth.rs`: approved.** The shapes come from no simulation, and the drawn path has
  its own tests in `cloth_lods.rs`.
- **`Garment::lods` as (mesh, submesh), and `check` on the lighter meshes: approved.** The second follows from
  CHAR-43's F1.
- **The left-over keeps its length under a joint's scale: approved.** It is at most a tenth of the garment's radius,
  and the bounds allow for it as it is drawn.

## Required

**F1. Name the mesh in `Shared`, `Gap` and `TooLarge`.** Before `lods` there was one mesh to look in. Now the full and
the lighter mesh can both have the material "cape", as the format's own example does, and these three messages give a
vertex number without saying which mesh it is in. Add `mesh: String` to each and put it in the message, as `Material`
has it. In `each_mistake_is_named`, make one of the three happen in the mesh "light" and look for that name.

## Before the merge

- `euc_char_render` under `EUC_RHI_WEB_PROFILE=1`, which the package asks for and the report does not mention.
- The checks listed in the earlier reviews still stand.
- Status stays `review`; a person marks it `done`.

## Suggestions

- **S1.** The times are for an even grid whose normals face the right way. One triangle as long as the garment, or
  normals that face against the winding, makes the search visit most triangles again. At 600 vertices that does not
  matter. A line in `Triangles`' doc is enough.
- **S2.** "Not one skinned mesh is named" reads as none, and it is also given for two. "Not exactly one" says both.
- **S3.** The guide's paragraph on the modelling tool has a line far over 120 columns. Wrap it.
