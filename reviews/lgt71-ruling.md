# LGT-71, lightmap UVs from the mesh's own cook: ruling (2027-01-01)

From the Decision Maker, delegated by the project owner. Read, at 7788453f in `/home/claude/w51`: the outline and
`reviews/lgt68-ruling.md`; the chart layout in `euc_geometry_build`; `uv.rs`, `mesh.rs`, `lightmap.rs`, `cell.rs` and
`command.rs` in `euc_lighting_bake`; the scene cook, `mesh.rs`, `mesh_lod.rs` and `content.rs` in
`euc_asset_pipeline`; the world cook; the receivers in `euc_world_render`. Nothing of the engine was built or run.
What is said of the code is found by reading.

## In short

A source asks for lightmap UVs with one importer setting, `lightmap_uvs`. They are laid out on the imported mesh,
before anything else is done to it, by one function that the cook and a loose content folder both call. The cooked
mesh says which size they were laid out for, and the bake reads it. From there on all that is needed is built: the
bake finds the UVs, makes the atlas, and the running world draws it.

One package, size M, not split. It stays next after WPART-51. Nothing should come before it.

## What I found

- **The crate edge is there.** `euc_asset_pipeline` links `euc_geometry_build` under its `mesh` feature, for impostors
  and clusters. The outline says it does not. So the cook can call `layout_charts` itself, and `layers.ron` does not
  change.
- **A loose content folder would draw the wrong light.** `Content::scene` imports a source from a folder and does not
  cook it. If only the cook laid out UVs, a mesh drawn that way would have none, and the vertex then repeats the first
  UV set. The lightmap would be read at the texture's UVs. The outline does not see this.
- **The density cannot come from `r.gi.lightmap_texels_per_m`.** The loose path knows the source's `.meta` and not the
  project's settings, and both paths must lay out the same. It need not either: the bake sizes each rect for its own
  density. The layout's density only says how much of the square is padding.
- **The layout's size has no place in the file.** All eight flag bits of `MSH2` are used. But its readers take any
  version up to their own, so a mesh with such UVs can be written as version 4, and every other mesh keeps version 3
  and its bytes.
- **LODs may tear the layout.** A receiver is lit at every LOD. The simplifier's careful pass keeps the seams of a
  layout. Its second, sloppy pass does not, and the LOD cook lets it run.
- **Under `r.shadow.method` `baked` the lamps' shadows change too.** Where a lightmap's mask holds a lamp, static
  things leave that lamp's shadow map. The table's sharp shadow then becomes one of lightmap texels, some 25 to 45 cm
  wide. That is how the method is meant, but a listed world sees it for the first time here.
- **A stretched cube has uneven texels.** The layout gives every side of a cube the same room. A wall made of a cube,
  4 m by 3 m by 0.2 m, then has about 2 texels a metre on its large side when 4 are asked for (my sum, not measured).

## Decisions

| | Decision | Why |
|---|---|---|
| D1 | `lightmap_uvs` in the source's `.meta`: absent or `false` is off; `true` is 4 texels a metre; a number from 0.25 to 64 is the density, in the mesh's own metres | All that the layout depends on is in one file, which is in the cook's key already |
| D2 | One function lays them out on the imported mesh, before vertices are welded and sorted. The cook and the loose folder both call it | The drawn mesh and the baked one have the same UV at every corner |
| D3 | A second UV set in the source wins | As settled in the outline |
| D4 | A mesh with joints or morph targets is passed over, without an error | It is not static, and one source may hold both |
| D5 | The size goes into the cooked mesh, as version 4, only when it is not 0 | No other mesh's bytes, key or golden moves |
| D6 | Colliders are made from the mesh without the split, as today | No collider's bytes move |
| D7 | LODs of such a mesh are cut by the careful pass alone. There may be fewer of them | Light from another wall is worse than a few triangles |
| D8 | A mesh that cannot be laid out is a cook error that names the mesh and the setting | The author asked for it. Silence would look like a bad bake |
| D9 | Off by default, with no rule by size or name | It costs vertices, memory and bake time |

## For the build spec

The outline of LGT-71 is replaced by this.

```markdown
### LGT-71 Lightmap UVs from the mesh's own cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-68 | todo |

**Goal.** A static mesh whose source asks for it has lightmap UVs after its own cook, under its own asset id. The two
commands `world hlod` and `light bake --list` then give it a lightmap, and the running world draws it, with no other
step. Ruling: `reviews/lgt71-ruling.md`.

**Read first.** The ruling. LGT-20, LGT-21, LGT-22 and LGT-23 in this file. `layout_charts` in
`euc_geometry_build/src/charts.rs`; `mesh.rs`, `mesh_lod.rs`, `cook_scene`'s mesh loop in `cook.rs` and
`load_scene_as` in `content.rs`, all in `euc_asset_pipeline`; `mesh.rs` and `Loader` in `cell.rs` of
`euc_lighting_bake`; `paper_rig` in `euc_world_render/tests/baked_lighting.rs`.

**Change.**

| File | What |
|---|---|
| `euc_asset_pipeline/src/lightmap_uvs.rs`, new | The setting, the layout and the split of the vertex streams |
| `euc_asset_pipeline/src/ir.rs` | `MeshIr::lightmap_resolution` |
| `euc_asset_pipeline/src/mesh.rs` | `MSH2` version 4; the field through `optimize_mesh` and `simplify_mesh` |
| `euc_asset_pipeline/src/mesh_lod.rs` | No sloppy pass for such a mesh |
| `euc_asset_pipeline/src/cook.rs`, `content.rs` | Both call the one function |
| `euc_lighting_bake/src/mesh.rs`, `cell.rs` | The split is the pipeline's; the bake reads the size |
| `euc_lighting_bake/src/command.rs` | The report's line |

**API.**

    // euc_asset_pipeline, with the feature `mesh`
    /// Part of a scene's cache key where its source asks for lightmap UVs.
    pub const LIGHTMAP_UVS_VERSION: u32 = 1;
    /// A source's importer setting `lightmap_uvs`.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct LightmapUvSettings {
        /// Texels a metre the layout is made for, in the mesh's own metres; `None` lays out none.
        pub texels_per_m: Option<f32>,
    }
    impl LightmapUvSettings {
        pub fn from_importer(importer: Option<&ImporterMeta>) -> Result<Self, AssetError>;
    }
    /// `mesh` with lightmap UVs in its second UV set, its vertices split where two charts meet. As it
    /// is when none are asked for, when it has a second set already, and when it has joints or morphs.
    pub fn with_lightmap_uvs<'a>(mesh: &'a MeshIr, settings: &LightmapUvSettings)
        -> Result<Cow<'a, MeshIr>, AssetError>;
    impl MeshIr {
        /// Each vertex copied from `remap`'s, with these triangles and this second UV set.
        pub fn split_for_uv1(&self, remap: &[u32], indices: &[u32], uv1: &[[f32; 2]], resolution: u32)
            -> Result<MeshIr, AssetError>;
    }
    // MeshIr gains:
    /// The side in texels that `uv1` was laid out for as lightmap UVs; 0 for a source's own.
    pub lightmap_resolution: u32,

**Steps.**

1. **The split.** Move the body and the checks of `LightmapUvs::apply_to_mesh` to `MeshIr::split_for_uv1`, and let
   `apply_to_mesh` call it. Its tests stay where they are and stay as they are.
2. **The setting.** `from_importer` reads `false`, `true` (4 texels a metre) or a number from 0.25 to 64. Anything
   else is an error that names the key, as `lods` does. Padding is 2 texels and the largest layout 1024, as
   `LightmapSettings::uv_settings` has them.
3. **The cook.** In the mesh loop, `with_lightmap_uvs` runs on the imported mesh and `optimize_mesh` on what it gives.
   `cook_collider` still gets the imported mesh. The mesh processors get the imported mesh and the cooked bytes, as
   today. The scene's key gains the input `lightmap-uvs` with `LIGHTMAP_UVS_VERSION`, only where the setting is on, so
   no other key moves.
4. **The loose folder.** `load_scene_as` reads the source's `.meta`, as `load_folder_texture` does, and runs the same
   function on each mesh after the import. `SourceLoader::load_mesh` in `lib.rs` imports sources too, but reads no
   `.meta` and gives a source's first mesh alone: it stays as it is, and its comment says that it lays out no lightmap
   UVs. Look for any other place that draws an imported source (hot reload, previews, `euc_client`), and say in the
   Built text what each does.
5. **The format.** `encode_mesh` writes version 4 when `lightmap_resolution` is not 0, with that number as a `u32`
   after the morph targets; else version 3, byte for byte as now. The reader takes both. It refuses a size over 8192,
   a size of 0 in version 4, and a version 4 without a second UV set. `optimize_mesh` and `simplify_mesh` carry the
   field. `SceneIr`'s wire form does not hold it, since UVs are laid out after it; say so there.
6. **LODs.** `cook_mesh_lods` passes `force_count: false` for a mesh with a `lightmap_resolution`. The rule that stops
   at a level no smaller than the last one stays.
7. **The bake.** `LightmapMesh::from_mesh` loses its second argument and takes the size from the mesh. A rect is then
   never under half the layout's side, which keeps a texel between charts. A source's own UVs give 0, as now, so bakes
   of worlds that have them keep their keys.
8. **The report.** For each cell and room the command says how many objects have a lightmap, how many texels they take
   and the atlas side. If nothing in the world has lightmap UVs, one line names the setting.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `lightmap_uvs.rs`: each kind of value, and the bad ones | Step 2 | |
| A box, a mesh of two materials, one with its own second UV set, a skinned one, one with morphs | Steps 1, 2; D3, D4. Every triangle has the same corners, material and streams | The source's set written over |
| No two triangles of the cooked mesh overlap in UV, read back from its bytes, for a box, a tube and the L-shaped wall of a door | The layout outlives weld and sort | The field or `uv1` not carried |
| `a_mesh_without_the_setting_cooks_as_before`: the scene's key and its bytes against pins taken before the change; the collider's bytes with and without the setting | D5, D6 | Version 4 for every mesh; the collider from the split mesh |
| Version 4 there and back; a damaged one of each kind; the fuzz target's corpus gains one | Step 5 | |
| `a_loose_scene_has_the_uvs_of_its_cook`: the same source read from a folder and from a package: each triangle, found by its corners, has the same `uv1` | Step 4 | The loose folder left out |
| LODs of a bumpy mesh with the setting: each triangle of each LOD lies within one chart | Step 6 | `force_count: true` |
| `light_command.rs`: an OBJ with the setting, through both commands: a receiver for each object, the size in the bake's input, the second run all from the cache | Steps 3, 7 | The size left at 0 |
| `a_listed_room_has_a_lightmap`, the gate | See below | The setting off |

**The gate.** `paper_rig` with two closed rooms and one 800 lm lamp, its two sources with `lightmap_uvs: true`. Draw
each mesh from the world folder's own `.mesh` files and not from the test's cube: that is what the package is about.
Under `r.gi.method` `baked` and `r.shadow.method` `cascaded`:
- Each object of both rooms has a rect, and a view of the floor and one of the far wall read a lightmap in every pixel
  but for 1 % at edges.
- The dark room's far wall stays at 0.01 nits or less. So the walls' lightmaps let no light through.
- With the lamp out (`set_scale` 0), so that only bounced light is left, the mean over the lit room's far wall, floor
  and ceiling is within 10 % of what the probes give.
- The bake does not warn of buried texels.
- With the lamp on, the floor under it is within 5 % of LGT-72's figure: nothing is counted twice.

Then once with `r.shadow.method` `baked`: the dark room again at 0.01 nits or less, and the floor in the table's
shadow darker than the open floor.

These limits are estimates. If one is not reached, send the figures and the picture and do not move it yourself.

**Measure, and send the figures.**
- Pictures of LGT-73's lit room and doorway, 1024 rays: probes, then lightmaps at 4 and at 8 texels a metre, under
  `cascaded`; and one at 4 under `baked`.
- How even the light is. With the lamp out, take 64 patches of the far wall, and a bake of the same room at 16 texels
  a metre with 1024 samples as the truth. Give the mean and the largest difference from it for probes, 4 and 8. I
  expect lightmaps to have at most half the probes' mean difference; if not, tell me before you go on.
- The cost: vertices, cooked bytes and cook time with and without the setting, for the paper cube, a mesh of some
  5,000 triangles and one of some 100,000; the room's bake time and payload bytes with and without.
- `lighting.resolve` and the lightmap pass for the lit room, on lavapipe, with probes alone and with lightmaps.
- `xtask web-3d` if a path of it changes: it settles.

**Settings, goldens, formats.** No project setting. One importer setting, in the asset pipeline spec beside `lods` and
in the guide. `MSH2` version 4, only for meshes with the setting. No golden should move; one that does is sent for a
look and not recorded. `layers.ron` and the supply chain do not change. The package's build id does not name the mesh
format, so it does not change.

**The rest.** The asset pipeline spec: the setting, the format, and **Done** lines as for `lods`. The lighting spec:
**Built**, and the limit "Only meshes with a second UV set in their source get lightmaps" becomes the ones below. The
guide, `lighting-3d.md`: when to ask for a lightmap (walls, floors, ceilings, large still things), how, in which order
to cook and bake, and that small, thin or many-leaved things are better left to the probes. `progress.md`.

**Limits to write down.**
- A mesh that the world scales unevenly has uneven texels: a wall made of a stretched cube is coarser on its large
  side than the density says. Model walls in their own size where it shows.
- The bake makes no rect smaller than half its layout. A dense layout in a coarse bake wastes room.
- Under `r.shadow.method` `baked` a lamp that the lightmap's mask holds throws static shadows as coarse as its texels.
  `cascaded` keeps the shadow map.
- A mesh with lightmap UVs may get fewer LODs than it asks for.
- A curved or many-sided mesh is cut into many charts, and each has more vertices at its edge.
- A cell whose lightmaps do not fit `r.gi.lightmap_max_size` fails its bake, as before.
- After the setting is changed the world is cooked and baked again, in that order.

**Not in it.** UVs by default or by a rule. A switch for one object of the world file. Terrain. Lightmaps on HLOD
proxies. Several atlases for one cell. Smoothing across chart seams.

**If it grows past an M:** do not split off step 4; without it a game that draws from loose files has wrong light. The
report (step 8) may follow under the same number.

**Done when.** The tests and the gate pass, with each control tried by hand; the tests of `euc_asset_pipeline`,
`euc_lighting_bake` (with `tools`), `euc_world_cook`, `euc_world_render` and `euc_client`; a cluster mesh with the
setting drawn once, to see that it has its lightmap or is told as a limit; `doc_freshness`; the `xtask` checks; and
the merge check.

**Review.** The figures, the pictures, and what step 4's look at other importers found.
```

## What comes next

WPART-51's figures and merge, then LGT-71. I looked for something that should go before it and found nothing. LGT-74
still waits for streamed worlds to register GI instances. LGT-75 (fog) matters only once a game puts fog round closed
rooms. NAV-33 is a small one that can fill a gap, but it is an outline too: first a test that shows the short cut
through dear ground.

## Notes

- N1. A source whose second UV set leaves the square from 0 to 1, as one made for a repeated detail texture, stops the
  whole bake with an error, listed or not. That is so today and has nothing to do with the setting. If a game meets
  it, file a package: such a mesh should be lit by probes, with a warning.
- N2. `LightmapMeshStep` stays for tests and for callers that bake by hand. No command uses it.

## Not checked

Nothing was built, drawn or timed. The texel figures are sums by hand. Whether the gate's limits are right for this
room I do not know: they are estimates, so send the figures before you change one. I did not follow cluster meshes
(`euc_geometry`) into the lightmap pass, nor hot reload; the spec asks for a look at both.
