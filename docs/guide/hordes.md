# Draw a horde

Hundreds of animated 3D characters on screen cost too much if each one draws its full mesh in a pose
of its own. The engine picks a level of detail (LOD) for each character every frame; you give it the
lighter meshes and the shared animation. (Built in CHAR-25 and CHAR-07.)

| LOD | By default | Draws |
|---|---|---|
| Hero | under 8 m, at most 8 | the character's own mesh, in its own pose |
| Near | under 25 m, at most 56 | the near mesh, in its own pose |
| Crowd | beyond, and the rest of those near | the crowd mesh, playing clips baked once and shared |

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
    animation: None, // or the baked clips below
})?;
```

Spawn characters of `hero` as before; the engine does the rest. A lighter mesh whose submeshes are not
the hero's first ones in the same order lists which part each stands for
(`CharacterLodMesh { mesh, parts }`), so it keeps the right material.

## Share the animation of far characters

With an animation graph, install the crowd bridge beside the pose bridge and bake the graph's clips
once, at load time:

```rust
install_character_poses(&mut world);
install_crowds(&mut world, characters.clone());

let bake = CrowdBake::of_graph(&graph, facing); // the ModelFacing the characters carry, or 0.0
let animation = world.resource_mut::<Crowds>().unwrap().add(&device, &bake)?;
```

Put `Some(animation)` in `CharacterLods::animation`. Far characters then play what their graph plays
from the shared clips, and come back to their own pose as they come near; you write nothing for
that. One bake serves every mesh of the skeleton.

- **No graph at all** for simple crowd members: put a `PhaseOnly` (a clip, a phase and a rate) on the
  entity and add its clip with `CrowdBake::clip`. It is drawn from the baked clips at every LOD.
- **Your own animation**: fill a `CrowdClips` and set a `CrowdPlayback` yourself. Skip making a pose
  while `Characters::needs_pose` is false.
- **Pass the same `Arc<AnimClip>`** to the graph and the bake: a clip that was not baked, even one of
  the same name, leaves the character in its own pose.

## What a crowd body does not show

Upper-body layers, additive nodes, more than two clips at once, inverse kinematics, and a pose you
write yourself. Put `KeepOwnPose` on a character that needs one of those however far it is, such as
one in a ragdoll. Leave facial morph targets out of the crowd mesh.

## Tune and check it

- `r.char.lod_distances_m`, `r.char.hero_cap` and `r.char.near_cap` set the table;
  `r.char.animtex` turns baked bodies off to compare.
- `CharacterTier` on an entity moves it down the table: `Reduced` is one LOD coarser.
- `r.char.debug_view` `lod` tints each character by its LOD.
- `CharacterStats` counts characters at each LOD, crowd bodies and their batches. Bodies of one mesh
  part, one set of maps and one bake are one draw a view, whatever their tint.

## Not built yet

- Flat pictures (impostors) for the farthest characters: CHAR-08. Until then they draw as the crowd.
- Baking the clips in the asset cook instead of at load: CHAR-26.
