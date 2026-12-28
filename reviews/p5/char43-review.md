# CHAR-43 as built: review (2026-12-27)

Decision Maker (delegated by the project owner). Commit read: `cee1fe89` on `char41`, "Garments an artist authors".
I built and ran nothing; that the eight tests pass is the builder's report.

**Ruling: accepted with one required change (F1).** The file, the API and the refusals are the package's. The `ron`
and `serde` edges are approved, and so are the other additions. F1 closes a case where a garment passes its test on
the loose model and is refused in the cooked game. The advice it corrects was mine.

## What I checked

- **D16.** Pins are painted or weighted, strictly over the value, and found on the mesh as loaded. No vertex number is
  in the file. The cook test has its control: the loose numbers pick other places on the cooked mesh.
- **D17.** One `.garment.ron`, version 1, cooked as RON data. No importer, processor or cooked format changed.
- **D18.** It is in `euc_client`, behind `world`. `bind` takes a scene and a skeleton and no device.
- **D19.** A shared vertex is refused with its number, its place and both materials. `bind` has the run rule and the
  size limit that `ClothPart::new` has. See F1 for the case it misses.
- Values: NaN, infinity, a zero radius, `over` outside 0 to below 1 and 257 capsules are refused. `cloth` goes through
  `ClothSim::new`, whose check covers every field the file has. A submesh with no triangles ends as a `Pins` error and
  does not panic.
- Capsule ends are worked out as in `RagdollRig::new`: rest rotation, no scale.
- Guide: the names and signatures in the example that I looked up are the code's.
- CHAR-47's F1 wording is right in "Built" and in `PartLook::material`'s doc. The filed review is my text.

## The dependency edges

- **`ron` and `serde` in `euc_client`: approved.** Both are optional, behind `world`, at the workspace's versions, and
  `euc_char_render`, which `world` links, names both already. `Cargo.lock` gains three edges and no package, so there
  is nothing to record in the vet store and no licence question. A build without `world` does not get the edges.
- **`euc_verify_harness` as a dev-dependency: approved.** It is meant as a dev-dependency of every crate (VER-D1), and
  many have it. The guard on `measure_forty_capes` is the right use.

## What differs from the package

All accepted:

- `validate` is public, and `bind` calls it, so a definition made in code is held to the same rules.
- A later version is refused for its version before its new fields are. Good for whoever reads the message.
- `Gap` and `TooLarge` are refused in `bind`. `cloth_part` would refuse both later.
- `mesh` is written as a plain name, as my example had it. `sheen` keeps `Some(...)`, also as in the example.
- serde on `ClothSheen` with unknown fields refused, `PartialEq` on `CharacterClothDesc`, and `graph_on` in the tests.

## Required

**F1. Check a garment against the mesh the cook will make.** `optimize_mesh` joins vertices that are equal in every
stream, and it does so across the whole mesh, not within a submesh. A collar cut from the coat by material alone gives
each piece its own copy of the border vertices. Where the copies have the same normal, tangent, UV, paint and weights,
the loose model binds, because the pieces use different numbers. The cook then joins them, and `bind` and `cloth_part`
refuse the garment in the shipped game. The guide's test opens a folder, so it passes. I read this in the code and did
not run it. Generated tangents often differ at such a border, so not every model will show it.

1. Add `GarmentDef::check(&self, scene, skeleton) -> Result<(), GarmentError>`: `bind` on the scene as given, then
   `bind` again with the garment's mesh replaced by `optimize_mesh`'s. It is for tests and tools, on the targets where
   `optimize_mesh` is built. `bind` stays as it is: do not compare streams in it, since the cook rounds normals and
   paint, and two vertices it kept apart can read back equal.
2. The guide's test calls `check`.
3. Correct the advice in `Shared`'s message and in the guide. Splitting the edge is not enough, because the copies stay
   equal. Say: separate the pieces, and move the garment's edge a little off the body (a millimetre will do).
4. Test `a_seam_the_cook_would_join_is_refused`: give the body a triangle with a corner that copies a cape vertex in
   every stream. `bind` on the loose scene passes (the control), `check` is `Shared` with both materials, and with that
   corner moved 1 mm `check` passes.
5. Add a sentence on it to "Built".

No change to the cook: joining across submeshes is right for every other mesh, and changing it would change cooked
bytes.

## Before the merge

- The checks listed in the earlier reviews still stand. `check-server` and the gate have not been seen by me for this
  commit.
- Status stays `review`; a person marks it `done`.

## Suggestions

- **S1.** `bind`'s doc could say that `skeleton` must be the one of the mesh's own skin. In a scene with two skins, the
  other one gives wrong pins without an error when it has the same joint names in another order.
- **S2.** The `Mesh` message reads oddly ("no one mesh is named"). "The file needs exactly one skinned mesh that ..."
  is plainer.
