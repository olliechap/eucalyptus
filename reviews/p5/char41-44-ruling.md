# CHAR-41 to CHAR-44, garments and cloth sheen: expansion ruling (2026-12-27)

Decision Maker (delegated by the project owner). Read at `a9e68536`, branch `wpart46`. Nothing was built or
run but a small numerical check of CHAR-44's formula. No Open section is marked Decided here.

**Ruling: all four are ready to build with the texts below. Isotropic sheen is enough to build now. CHAR-44
keeps cloth and MAT-11 loses it. CHAR-42 is split, and one missing package is added.**

| Order | WP | Size | After | What it gives |
|---|---|---|---|---|
| 1 | CHAR-41 | M | CHAR-11 | Garments step by themselves on animated characters |
| 1 | CHAR-44 | M (was S) | CHAR-02 | Fabric with a pale edge |
| 2 | CHAR-47 (new) | S | CHAR-44 | A material, maps and sheen for each part of an entity's character |
| 3 | CHAR-43 | M | CHAR-41, CHAR-44 | Garments from a file |
| 4 | CHAR-42 | M | CHAR-43 | The cape on the near LOD's lighter mesh |
| 5 | CHAR-48 (new) | M | CHAR-42 | No jump at the edge of cloth range; pins right under dual quaternions |

CHAR-41 and CHAR-44 touch different files and can run side by side. With one session, build CHAR-41 first:
until it exists no game has a garment without writing the loop itself. Texts: `CHAR-41.md` to `CHAR-44.md`,
`CHAR-47.md` and `CHAR-48.md`; other edits, and the outlines CHAR-49 and CHAR-50: `elsewhere.md`.

## Findings the outlines missed

**Driving (CHAR-41)**
- `CharacterPose` is not the tick's pose. `client.character_poses` writes it in `Extract`, blended at the
  frame's alpha. A garment stepped from it lags and shakes. The tick's pose is the entity's `Pose`, and the
  rows must be made again from it.
- "After `anim.evaluate`" is too early. Motion matching, mounts, aim and sockets change the pose after it;
  `anim.sockets` is last.
- `write_character_poses` asks for an `AnimGraphInstance`. A character played by `MotionMatcher` alone,
  which the guide allows, gets a palette and no `CharacterPose`. I saw nothing in `euc_client` that writes
  it.
- Holding an unseen garment leaves its pins where the body was, and the first frame back shows a cape off
  the shoulders. `teleport` moves it with the body for the price of its pins and a copy.
- Nothing tells the world which characters a frame drew. `Characters` knows and has no call for it.
- `euc_client` has no edge to `euc_weather`. It is L5 and `euc_weather` L3, so the edge needs no line in
  `layers.ron`.
- Joint capsules exist already, in `RagdollRig`.
- `physics.cloth_quality` is marked `live: true`, and nothing but the cloth code's own reader and tests uses
  it.

**Looks**
- An ECS character draws its whole mesh in one material, and `set_part_*` needs a `CharacterId` that
  entities never give out. So CHAR-41's cape could not have its own colour, and CHAR-44's sheen could not
  reach it. No WP covered this.

**Files (CHAR-43)**
- `optimize_mesh` joins equal vertices, drops unused ones and numbers the rest by first use. A vertex number
  in a file is wrong after the cook. Painted colours, weights, joint names and material names all survive.
- `mesh_data_from_ir` drops the colours of skinned meshes, so pins must be found on `MeshIr`.
- `.ron` files cook as data today. An extension of our own would need a format entry and an importer.
- The pipeline is L1 and garments L3 and L5, so the cook cannot check one against the other.

**Lighter meshes (CHAR-42)**
- `draw` asks for the exact mesh the garment was made from. Any character with a lighter near mesh has no
  simulated cape past 8 m, though the table allows it to 25 m.
- `simplify_mesh` never moves or makes a vertex, so a cooked LOD follows the simulation exactly. Hand-made
  LODs do not.
- The LOD comes back at 1/1.1 of the edge. An easing that ends at the edge itself would still jump on the
  way back.
- `PrepareContext` has no frame time, so a timed blend would need a new clock through the renderer.

**Sheen (CHAR-44)**
- Id 4 is taken by leaves (MAT-25). The next free id is **5**.
- A material graph always writes parameter 0. "Roughness in the parameter, usable by any graph" fails unless
  0 means something.
- Skin, eye and teeth profiles reach a character's first part only. A garment is almost never the first
  part.
- The standard model is Lambert plus GGX with nothing between them. Its own white furnace result passes 1 at
  grazing angles, so "never over 1" is a test cloth cannot pass; "never more than the larger of 1 and the
  standard model" is the right one.
- The usual cheap sheen (Charlie with Neubelt's visibility) returns more than 1 by itself at grazing angles
  below a roughness of about 0.45.
- `euc_engine_mcp` tells its material tools that only skin is registered. Eye, teeth and leaf are missing.

## Decisions

D1. **Order and split**, as in the table. No package is over M. CHAR-44 goes from S to M: the character
path, the bound and the twin are more than a day. CHAR-42 is two sessions: drawing on another mesh, and
easing. The new CHAR-47 is S.

**CHAR-41**

D2. **The rows come from the tick's `Pose`**, by the same call `character_poses` makes, never from
`CharacterPose`.

D3. **It runs after `anim.sockets`**, exclusive, in `Tick`, under the name `client.character_cloth`.

D4. **The body is capsules in joint space**, in a component of its own, usually made from the ragdoll. The
ground and walls are left out.

D5. **An unseen garment is carried, not held and not stepped.** One never drawn yet is stepped. The frame
tells the tick through `Characters::cloth_uses`. This makes the simulation depend on the camera, which is
right only because it is cosmetic: it is in no snapshot, hash, replay check or server.

D6. **Carry, then step**, on the first tick, a snap, a missed tick, or a move of over 16 m. There is no
other guess at a teleport.

D7. **Wind is `WindField` at the character times a share the game sets.** The engine has no indoor test for
wind and this WP does not make one.

D8. **Quality arrives through a feed**, the pattern of `ShakeSettingsFeed`. No limit on garments per tick
and no lower quality at `Near` is added without a measurement; the WP reports one.

**CHAR-44: the delegated question**

D9. **Isotropic sheen is enough for CHAR-44.** Reasons: the pale edge of wool, felt and velvet comes from
fibres that stand up and point every way, so it is even round the normal; that is most clothing. Only satin,
silk and brushed cloth shine along a thread. The G-buffer holds no tangent, and the target that could is
REND-15, behind an XL that has not started. Waiting would leave all clothing plain for the sake of the least
common kind.

D10. **Nothing the spec asks for is dropped.** Item 12's word "anisotropic" is not struck and not counted as
met. What is left becomes CHAR-49, after REND-15. The status turns from `blocked` to `todo`.

D11. **CHAR-44 keeps cloth; it is struck from MAT-11.** The registry MAT-11 was to bring came with CHAR-02,
and CHAR-44 needs nothing MAT-11 waits for. MAT-11 keeps the layered BSDF, whose sheen lobe should reuse
CHAR-44's.

D12. **Model id 5.** Ids 1 to 4 were given by earlier delegated rulings and by MAT-25. The module spec lists
id assignment for human review, so this one is recorded there as a delegated resolution, which a person can
change before content uses it.

D13. **Energy by construction.** The base is scaled by one less a fitted bound on the sheen's share, taken
for view and light and the larger kept, so it stays the same with the two swapped. Checked by my own
quadrature: the bound is 0.0047 to 0.0643 above the true share and at most 0.942, and no case tried passed
the larger of 1 and the standard model. Roughness runs from 0.5 to 1. The colour is half white and half the
fabric's, so black velvet keeps its edge.

D14. **Parameter 0 means a roughness of 0.7**, so a graph can use the model by its number alone. A choice of
roughness in graphs waits for someone to ask; MAT-25's instance field shows the way. The model lives in
`euc_char_render`; no edge to `euc_materials` is added.

**CHAR-47**

D15. **A component carries the looks of a character's parts.** A crowd look still wins. It is needed
whatever happens to cloth.

**CHAR-43**

D16. **Pins are painted or weighted, never numbered**, and found on the mesh as loaded.

D17. **One `.garment.ron` beside the model**, version 1, through the RON data path. No importer, processor
or cooked format changes.

D18. **It lives in `euc_client`**, the only crate that already sees the scene, the skeleton and the garment.
`bind` needs no GPU, so a game's tests do the check the cook cannot.

D19. **A garment that shares a vertex with the body is refused**, by name. Splitting it at load would hide a
modelling mistake and has blend shapes to carry.

**CHAR-42 and CHAR-48**

D20. **A LOD's garment is bound to the simulated triangles at rest**, by place and facing, with what is left
over kept in the triangle's frame. It serves cooked and hand-made LODs alike, and is made once.

D21. **The easing is by distance, not time**: whole up to 0.8 of the edge and gone by 0.9. It needs no
clock, no garment on the crowd mesh, and no change to the table. A character pushed out by the caps still
cuts, and the WP says so.

D22. **The LOD table, caps and hysteresis do not change.** They are for a person's review.

## For a person

Nothing here waits for one. Two things may be changed later at no cost: Goals item 12's wording, if CHAR-49
is not wanted, and id 5 (D12). Marking a WP `done` stays as the build README says. Real-GPU timing and looks
stay with VER-20 and VER-23.

## Must not

Step a garment from `CharacterPose`, or in `Extract` or `prepare`; let a server link garments or let their
bits reach a hash, a snapshot or replication; put a vertex number in a file; add a crate, a `layers.ron`
line, a cooked format, a setting or a golden; change the LOD table, the caps or the hysteresis; edit Goals
item 12 as met or mark an Open section Decided; add game content or assets to this repository.
