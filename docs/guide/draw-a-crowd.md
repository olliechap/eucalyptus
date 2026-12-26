# Draw a crowd

A 3D game with hundreds of background people (pedestrians, a horde, an audience) draws them as a
crowd: bodies skinned from a baked animation texture, impostors far away, a look per person, and
a shadow under each. This page is the order to set one up in. Every call named here is in
`euc_char_render` unless it says otherwise.

## Meshes and atlases

Bake each skeleton's clips into an animation texture with `euc_client::bake_crowd_atlas`, add it
with `Crowds::add_atlas`, and add each body shape with `Crowds::add_mesh` (`CharacterFeature::crowds`
gives the handle). Several body shapes are several crowd meshes; the game picks one per person.

With ECS, give each person a `CrowdCharacter` (mesh, material, `seed`) and a `WorldTransform`.
`euc_client::install_crowd_frames` writes its `CrowdFrame` from animation's `PhaseOnly` while the
person is far enough to be a crowd body, and the person becomes a full character (a
`SkinnedCharacter` on the same entity) when animation promotes it. Without ECS, `Crowds::spawn`,
`set_frame` and `set_transform` do the same by hand.

Far members draw as geometry's impostors: `Crowds::use_impostors` with geometry's table, then
`set_impostor` per mesh, baked from `crowd_posed_mesh`. `r.char.lod2_cap` limits the bodies drawn
at once; members dissolve between forms (`r.char.crowd_fade_pct`, `r.char.crowd_switch_frames`).

When the animation carries people far from the still mesh and they vanish at the screen's edge, or you baked the
atlas yourself and know its size, use `Crowds::add_mesh_with_bounds` with the centre and radius everything
stays inside.

## Looks

A crowd mesh takes a variant table (`CrowdVariantTable`, RON): outfits, and rows of an outfit and
a tint. `Crowds::add_variants` (or `add_part_variants` for a mesh with parts) registers it and
`set_variants` binds it; each person wears the row its `seed` picks, in every form, and keeps it
when promoted. Use `PopulationMember::appearance_seed` as the seed.

- An outfit gives each mesh part its own material, so get colour variety from outfits: one
  material per colour.
- A row's tint multiplies every part, skin included. Keep tints near white.
- An outfit can have its own impostor bake (`set_outfit_impostor`), so it keeps its colours far
  away.
- Hair cards, lace and other cut parts: `Crowds::set_part_coverage`. Skin on the first part: the
  entity's `CharacterSkin`.

## Shadows

Crowd bodies cast real shadows into the sun's and lamps' shadow maps by default
(`CrowdCharacter::cast_shadow`), and impostors cast when lighting takes the same impostor table
(`LightingFeature::with_impostors`). That covers what the shadow maps reach: within
`r.shadow.distance_m` of the camera, from the sun and the shadowed lamps.

For a shadow everywhere else (in shade, at night, far away), and as the cheap option, give the
crowd mesh a **blob shadow**: a soft round disc darkening the ground under each person's feet.

```rust
let crowds = feature.crowds();
crowds.set_blob_shadow(mesh, Some(BlobShadow::new(0.45)))?; // radius in metres; strength 0.6
```

- Every member of the mesh has it, as a body, while it dissolves and as an impostor, and a
  promoted person keeps it. An entity's own `CharacterBlobShadow` overrides the mesh's.
- Characters: `Characters::set_blob_shadow`. Anything else (props, vehicles, pickups):
  `feature.blob_shadows().add(position, BlobShadow::new(r))`, then `set_position` each frame.
- Overlapping blobs darken once. Walls and the sides of bodies are not darkened, only ground
  facing up within `below_m` (0.5 m) under the feet and `above_m` (0.25 m) over them.
- A blob darkens the base colour, so it also shows under a sun. A body that casts a map shadow
  shows both: decide per mesh which you want.
- `r.char.blob_shadows` turns them off; `r.char.blob_shadow_distance_m` (default 100 m) is how
  far they are drawn. `CharacterFeature::blob_stats` and the `blob_listed` and `blob_drawn`
  counters say how many there were.
- For phones and the web, `r.char.crowd_cast_shadows` off drops crowd bodies and impostors out
  of the shadow maps; with a blob on the mesh the crowd still looks grounded. People close
  enough to be full characters still cast.

## Changing a person's animation

`PhaseOnly::set_clip` cuts to the new clip. To blend, call
`PhaseOnly::crossfade_to(clip, phase, seconds)` instead (about 0.25 s suits most changes): every
crowd form, its shadows included, draws the blend. Who changes a crowd person's clip is the
game's call today; the engine does not change it for you. Known steps: a promotion during a fade
drops the fade, a third clip during a fade drops whichever of the two shows less (a jump of up to
half their difference), and a demotion starts on its clip
without a fade.

## Textures on a modelled character

A skinned character does not read its material's textures yet (CHAR-23). Give each part its maps
yourself. For each submesh `i` of the skinned `MeshIr` (part `i` of `spawn_parts`), with its
`MaterialIr`:

1. Register the material as now (`pbr_from_ir`).
2. Upload `base_color_texture` and `emissive_texture` as sRGB and `metallic_roughness_texture`
   as linear (`upload_cooked_texture`, or the device for raw RGBA8). Keep each `Texture`.
3. Call `Characters::set_part_maps(id, i, Some(PartMaps { base_color, metallic_roughness,
   emissive }))`. Any map can be `None`.
4. For `AlphaMode::Mask(c)` or `Blend`, also pass the base-colour texture as the part's coverage:
   `set_part_coverage(id, i, Some(PartCoverage::cut(tex, c)))` or `PartCoverage::opacity(tex)`.
   Coverage reads only alpha, so one texture serves both.
5. Pass the normal texture to `set_normal_map` as now.

The maps multiply the material's factors as glTF does: colour times the base colour, G times
roughness, B times metallic, emissive times the emissive factor. Only the first UV set is read;
occlusion maps and texture transforms are not.

For crowd people, call `Crowds::set_part_maps(mesh, i, Some(maps))` once per crowd mesh part:
every outfit shares the maps, each outfit's material and the look's tint multiply them, and a
promoted pedestrian's character takes them too. Pass the same colour texels to the impostor
bake as `BakeMaterial::base_color_texture` so far people match.

## Not built yet

Crowd impostors'
shadows in an `euc_client` game's lighting maps (CHAR-30). Hair cards and face presets per
variant (CHAR-34). Crowd atlases baked by the cook (CHAR-27). The engine's 3D needs WebGPU in a
browser.
