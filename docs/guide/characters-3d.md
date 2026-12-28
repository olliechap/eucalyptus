# 3D characters

A character is three things on one entity, the pawn: a capsule that moves (`euc_gameplay`), a pose that
plays (`euc_animation`), and a skinned mesh that is drawn (`euc_char_render`).
[`third_person.rs`](../../engine/crates/core/euc_client/examples/third_person.rs) has all three on a
body made of boxes; this page says how to use a model from a file.

## Move it

`MovementParams` on the pawn says how it moves: speeds, jump height, step height, slope limit and so on.
The defaults walk at 4 m/s and sprint at 6.5. Keep yours in a `.move.ron` file and read it with
`MovementParams::from_ron`. The same pawn already does all of this, from the `MoveIntent` alone:

| Move | How it starts |
|---|---|
| Walk, sprint, crouch | `move_axis`, `sprint`, `crouch` |
| Slide | Crouch while sprinting |
| Jump, with coyote time and a jump buffer | `jump` |
| Vault or mantle | `jump` facing something between `vault_min_height` and `vault_max_height` |
| Climb a wall | Walk into a collider whose `user_tag` has `climbable_tag` |
| Climb a ladder | Walk into a sensor collider whose `user_tag` has `ladder_tag` |

Read `CharacterMovement` on the pawn for its mode, velocity and stamina. The pawn turns to face the way
it walks. To move it yourself for a while (a cutscene, a grab), set its mode to `MovementMode::External` and write
its `WorldTransform`; set `Falling` to hand it back.

## Load a model

Import a glTF or GLB file with a skin, a skinned mesh and its clips in one file:

```rust
let scene = client.content.scene("characters/walker.glb").map_err(|e| e.to_string())?;
let skeleton = Arc::new(Skeleton::from_scene(&scene, 0).map_err(|e| e.to_string())?);
let clips = scene.animations.iter()
    .map(|clip| AnimClip::from_ir(clip, &skeleton).map(Arc::new))
    .collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
let body = scene.meshes.iter().find(|mesh| !mesh.joints.is_empty()).ok_or("no skinned mesh")?;

let world = client.features.world()?.clone();
let device = client.renderer.device().clone();
let mesh = world.characters
    .add_mesh(&device, client.renderer.scene_mut(), &mesh_data_from_ir(body))
    .map_err(|e| e.to_string())?;
let paint = body.submeshes[0].material.map(|m| &scene.materials[m as usize]).ok_or("no material")?;
let paint = PbrMaterialData {
    name: "walker".into(),
    base_color: paint.base_color,
    metallic: 0.0,
    roughness: 0.8,
    ..PbrMaterialData::default()
}
.to_instance().map_err(|e| e.to_string())?;
let mut materials = world.materials.lock().map_err(|e| e.to_string())?;
let material = materials.add_instance(client.renderer.scene_mut(), paint).map_err(|e| e.to_string())?;
```

Clips can also live in files of their own, with joints but no mesh or skin. Import that file and read
its clips onto the character's skeleton, by joint name (ANIM-34):

```rust
let walk = AnimClip::from_scene(&moves, "walk", &skeleton).map_err(|e| e.to_string())?;
```

`Skeleton::matched_to(&moves)` gives the matched skeleton itself, for `AnimClip::from_ir` or
`cook_clip`. `Skeleton::from_scene(&moves, 0)` also loads such a file with no character at hand: it
builds the skeleton from the nodes the clips move.

`mesh_data_from_ir` is `euc_client`'s and `PbrMaterialData` is `euc_materials`'s. Upload the mesh once and
share it between everyone who wears it.

**A skinned character does not read its material's textures (CHAR-23).** On its own it draws in the
material's plain colour, roughness and metalness, so a model painted by a texture comes out white. Give
each part its colour, metal-rough and emissive textures in its `PartLook`, below.
[Draw a crowd](draw-a-crowd.md#textures-on-a-modelled-character) has the steps, for crowd people too.

Then dress the pawn:

```rust
world.insert(pawn, AnimGraphInstance::new(graph))?;       // `graph` is below; share one Arc
world.insert(pawn, Pose::default())?;
world.insert(pawn, ModelFacing(std::f32::consts::PI))?;   // glTF faces +Z, a pawn faces -Z
world.insert(pawn, SkinnedCharacter::new(mesh, material))?;
```

If the character walks backwards, the `ModelFacing` is missing or the model already faces -Z.

A model with several materials has a submesh for each. `SkinnedCharacter`'s material draws them all, unless
the pawn also has a `CharacterParts`: one `PartLook` a submesh, in the mesh's order.

```rust
let looks = CharacterParts::new(vec![
    PartLook { maps: PartMaps::base_color(coat_texture), ..PartLook::default() },
    PartLook {
        material: Some(cape),
        sheen: Some(ClothSheen { amount: 0.5, roughness: 0.6 }),   // wool: a soft pale edge
        ..PartLook::default()
    },
]);
world.insert(pawn, looks.clone())?;   // clone it for everyone who dresses alike
```

| Field | Gives the part |
|---|---|
| `material` | Its own material; `None` is the `SkinnedCharacter`'s |
| `maps` | Its colour, metal-rough and emissive textures |
| `coverage` | Holes, or glass that follows a texture's alpha |
| `sheen` | A fabric's pale edge: velvet about 1, wool 0.5, smooth cotton 0.1. It shows under the sun, points and spots |

Insert another to change clothes, or remove it to go back to one material. A pedestrian that wears a crowd's
look keeps that instead.

## Animate it

An animation graph is a `.magraph` RON file: clips, blends and a state machine, driven by named
parameters. Bind it to the skeleton once, giving it the clips by name:

```rust
let graph = AnimGraph::from_ron(&client.content.text("characters/walker.magraph")?)?
    .bind(skeleton, |name| clips.iter().find(|clip| clip.name == name).cloned())?;
```

Gameplay sets these parameters on every pawn each tick when the graph declares them, so a locomotion
graph needs no code:

| Parameters | Kind |
|---|---|
| `speed`, `vertical_speed`, `move_forward`, `move_right` | `Float`, metres a second; the last two are in the pawn's own frame, for strafing |
| `grounded`, `falling`, `crouched`, `hanging` | `Bool` |
| `walking`, `sprinting`, `crouching`, `sliding`, `mantling`, `climbing`, `ladder`, `external` | `Bool`, one for each movement mode |
| `mode_time`, `stamina` | `Float` |

Set your own with `AnimGraphInstance::set_float` and `set_bool`. A `BlendSpace1D` on `speed` with
`speed_sync: true` keeps the feet in step with the ground between a walk and a run; the example's
`GRAPH`, and the larger [`locomotion.magraph`](../../engine/content/graphs/locomotion.magraph), do this.

| Need | Use |
|---|---|
| A one-shot over the graph (a wave, a hit, a reload) | A slot node and a montage; `AnimGraphInstance::play_montage` |
| Feet planted on slopes and steps | `FootIk::from_names` on the pawn |
| The head or chest turned to a target, a gun arm raised | `LookAt`, `AimOffset` or `HandIk`, applied to the pawn's `Pose` in a system of your own after `anim.evaluate` |
| A sword in a hand, a hat on a head | An entity that is a child of the pawn, with `SocketFollower::socket(name)` |
| Footstep sounds, the frame a punch lands | Notifies on the graph's clip nodes, read from `AnimNotifies` |
| A clip made for another skeleton | `Retarget`, or `AnimClip::retarget` at cook time |
| Fall over | `RagdollRig` |
| Cheaper poses far away | Automatic, at the distances in `AnimConfig::lod`; `PhaseOnly` for a background crowd |
| Hundreds of characters on screen | Lighter meshes by distance: [Hordes](hordes.md) |

## Give it a cape

A cape, a skirt or a loose coat can be a submesh of the character's own mesh, with vertices no other submesh
uses. The game installs the garment system once and dresses each character once; after that the garment
follows the animation, the body and the wind by itself. Give it a material of its own in its `PartLook`, above, and
make that two-sided (`double_sided: true` in `PbrMaterialData`), or its inside is not drawn.

```rust
// Once, after `AnimationPlugin` and beside `install_character_poses`.
let quality = ClothQualityFeed::default();
install_character_cloth(&mut world, &characters, &quality);
client.on_settings_applied(move |get| quality.publish_from(get));   // the player's `physics.cloth_quality`

// Once a mesh: the artist's file finds the cape in the scene. Share the part.
let scene = content.require_scene("characters/ranger.glb")?;
let def = GarmentDef::from_ron(&content.text("characters/ranger.garment.ron")?)?;
let garment = def.bind(&scene, &skeleton)?;
let mesh_data = mesh_data_from_ir(&scene.meshes[garment.mesh]);
let part = characters.cloth_part(mesh, &mesh_data, garment.part)?;   // `mesh` was added from the same data

// Once a character, dressed as above. `garment.sheen` goes in the part's `PartLook`.
wear_garment(&mut world, pawn, &part, &garment.desc, garment.body.clone())?;
```

The file says which part is the garment and what holds it. Any field of `cloth` that is left out is
`ClothDesc::new`'s, and `mesh` may be left out when the scene has one skinned mesh:

```ron
(
    version: 1,
    mesh: "ranger",
    material: "cape",                                // the part with this material is the garment
    anchor: "spine_03",                              // the joint that carries it
    pinned: Painted(channel: Red, over: 0.5),        // or Weighted(joints: ["clavicle_l"], over: 0.9)
    cloth: (density: 0.4, bend_compliance: 0.3, thickness: 0.015),
    sheen: Some((amount: 0.5, roughness: 0.6)),
    body: [                                          // the capsules that hold it off the body
        (joint: "spine_03", end: Joint("neck_01"), radius: 0.15),
        (joint: "thigh_l", end: Offset((0.0, -0.40, 0.0)), radius: 0.09),
    ],
)
```

In the modelling tool, give the garment a material that nothing else has, separate it from the body and move its
edge about a millimetre off (the cook joins vertices that are the same, and the two pieces with them), and paint
the vertices that stay on the shoulders red and the rest black. Export the vertex colours (`COLOR_0`). Never
write a vertex number down: the cook renumbers them. Check each file in a test, which needs no GPU; the error
names the joint, the material or the vertex that is wrong:

```rust
#[test]
fn the_rangers_cape_fits() {
    let content = Content::open(ContentSource::Folder("content".into())).unwrap();
    let scene = content.require_scene("characters/ranger.glb").unwrap();
    let def = GarmentDef::from_ron(&content.text("characters/ranger.garment.ron").unwrap()).unwrap();
    def.check(&scene, &Skeleton::from_scene(&scene, 0).unwrap()).unwrap();
}
```

| Need | Do |
|---|---|
| It passes through the body | Give the file's `body` a capsule there. `ClothBody::from_ragdoll` takes a `RagdollRig`'s instead |
| It stops moving a few metres away | The character has a lighter mesh for the near level (`set_mesh_lods`). Add `lods: [(mesh: "ranger_lod1", material: "cape")]` to the file, and make the part with `cloth_part_with_lods` and a `ClothLodMesh` for each of `garment.lods`. One simulation moves them all |
| It passes through itself | Set `self_collision: true` in its `cloth`. That costs more than the rest of the step, so keep it for one or two heroes |
| It blows about indoors | Set `ClothBody::wind_share` to 0 there and 1 outside. The wind is the world's `WindField`; with none there is no wind |
| It whips when the character teleports | `PreviousTransform::snap` on the pawn in the same tick, which every teleport needs anyway |
| It is a tick behind the arms | A system of yours changes the `Pose` too late: put it `.before(CHARACTER_CLOTH)` |
| It does not move | `CharacterClothStats` counts what the last tick did and names the first garment refused. A character's scale must be the same on every axis |

Only the body holds a garment: the ground and walls do not. A garment nobody sees is carried along and not
simulated. From 0.8 to 0.9 of the distance where the near level of detail ends it eases into the shape the artist posed,
and past that it is drawn so. Give it no morph targets: a simulated garment ignores them. On a server, install none of this.

## How pawns meet

Pawns are solid to each other unless their `MovementParams` say otherwise, in the `.move.ron` or by code at any
time, on the server:

| Field | Value |
|---|---|
| `contact_group` | 0 to 255: pawns with the same number are one group, such as a team |
| `contact_same` | How a pawn meets its own group: 0 solid, 1 soft, 2 walk through |
| `contact_other` | How it meets everyone else |

Soft pawns walk into each other and are pushed apart gently, so no one can block a doorway. When two pawns choose
differently the softer choice holds for both. Shots still hit pawns of every kind. Every client is sent the
group, so never put a hidden role in it.

To make pawns solid again, make them soft first, wait until `contact_clear(&world, pawn)`, then solid: solid pawns
inside each other are pushed apart hard, which anti-cheat may put up for review.

## Not built yet

- One call that loads a character file: a game writes the code above.
- Colour, roughness and normal textures read from a character's material (CHAR-23), hair (CHAR-10), and
  motion matching inside a graph (ANIM-29); `MotionMatcher` alone plays a character with no graph.
