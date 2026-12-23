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

## Not built yet

- Far characters that share baked animation, so they need no pose of their own: CHAR-07.
- Flat pictures (impostors) for the farthest characters: CHAR-08. Until then they draw the crowd mesh.
