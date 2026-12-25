# Draw a horde

Hundreds of animated 3D characters on screen cost too much if each one draws its full mesh. The
engine picks a level of detail (LOD) for each character every frame; you give it the lighter meshes.
(Built in CHAR-36.)

| LOD | By default | Draws |
|---|---|---|
| Hero | under 8 m, at most 8 | the character's own mesh |
| Near | under 25 m, at most 56 | the near mesh |
| Crowd | beyond, and the rest of those near | the crowd mesh |

## Give a character lighter meshes

Author two lighter meshes on the **same skeleton** (the same joints in the same order), for example
14,000, 5,000 and 1,800 triangles. Add all three, then link them before the horde spawns:

```rust
let hero = characters.add_mesh(&device, scene, &hero_mesh)?;
let near = characters.add_mesh(&device, scene, &near_mesh)?;
let crowd = characters.add_mesh(&device, scene, &crowd_mesh)?;
characters.set_mesh_lods(hero, CharacterLods {
    near: Some(near.into()),
    crowd: Some(crowd.into()),
})?;
```

Spawn characters of `hero` as before; the engine does the rest. Each keeps its pose, materials, tint
and fade as its mesh changes. Leave a mesh out and the next finer one is drawn.

- **Different parts.** A lighter mesh whose submeshes are not the hero's first ones in the same order
  lists which part each stands for (`CharacterLodMesh { mesh, parts }`), so it keeps the right
  material.
- **Morph targets** reach a lighter mesh that has targets of the same names.

## Tune and check it

- `r.char.lod_distances_m`, `r.char.hero_cap` and `r.char.near_cap` set the table. The caps bound the
  cost when the whole horde is close.
- `Characters::set_tier` moves one character down the table: `Reduced` is one LOD coarser.
- `r.char.debug_view` `lod` tints each character by its LOD.
- `CharacterStats` counts the characters at each LOD and the vertices skinned.

## Far people that share baked animation

Past the crowd LOD, a horde need not pose every character. Bake its clips once into an
animation texture (`euc_client::bake_crowd_atlas`) and draw the far people as crowd members
(`Crowds::add_atlas`, `add_mesh`, `spawn`): one instanced draw per crowd mesh, with no pose of
their own (CHAR-07). Give the crowd mesh an impostor (`Crowds::use_impostors` and
`set_impostor`) and the farthest, or those past `r.char.lod2_cap`, draw as flat pictures,
dissolving across a band (`r.char.crowd_fade_pct`) instead of popping (CHAR-08, CHAR-28). An ECS
pedestrian moves between a full character and a crowd member with `CrowdCharacter` and
`CrowdFrame`, keeping its look.

### Change their animation

Blend to the next clip instead of cutting, on the entity's `PhaseOnly` (ANIM-27):

```rust
if attack_started {
    phase.crossfade_to(attack.clone(), 0.0, 0.2);  // over 0.2 seconds, from the attack's start
    phase.rate = 1.0;                              // the new clip's speed; the old one keeps its own
}
```

Both clips must be in the crowd mesh's atlas. You may call it every tick with the
clip you want: asking for the clip already playing does nothing (ANIM-36). A whole horde can change at once: every
body in view blends, unless the atlas is so tall that 8,192 rows cannot hold two more for each of them
(CHAR-45). `set_clip` still cuts. If you drive
`Crowds` yourself, call `set_fade_from` after `set_frame` each frame, with a weight that falls from 1
to 0.

## Not built yet

- Crowd atlases baked by the cook (CHAR-27); bake them at load for now.
