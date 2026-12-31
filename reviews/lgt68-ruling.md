# LGT-68, a world file's lamps and materials reach the bake: expansion ruling

2026-12-31. From the Decision Maker, delegated by the project owner. Read at `b2ddc6e8c` with `doorways`: LGT-68's
outline, `reviews/p5/lgt66-ruling.md`, LGT-66's **Built**, `euc_world_cook/src/{world_command,statics,hlod_atlas}.rs`,
`euc_lighting_bake/src/{command,cell,lighting_payload,mesh,uv,lightmap}.rs`,
`euc_world/src/{static_mesh,manifest,grid}.rs`, the material and texture formats, and `layers.ron`. Nothing of the
engine was built or run.

**Ruling: LGT-68 is next, and it is two packages.** LGT-68 becomes lamps, reflection captures and material colours
(P5, M), with the text below. Lightmap UVs move to a new outline, LGT-71 (P5, M), with its main question settled here.
A third outline, LGT-72, is filed for what LGT-68 leaves a game to do by hand.

- `eucalyptus-cook world hlod` writes `static_lighting`. The payload's format moves from `euc_lighting_bake` to
  `euc_world`, beside `static_meshes`, so the world cook needs no lighting and no new crate edge.
- A textured material becomes the mean of its texture in linear light, times its factor. The world cook works it out
  and writes it as a small text file into the world's folder.
- The lightmap mesh never takes the drawn mesh's place: the mesh's own cook gives it the UVs (LGT-71).

## Why this one now

Since LGT-67 a room has only the light that was baked for it, and LGT-69 lets the outside in at the door. A room made
by the commands can have no lamp in its bake. So a cellar, or any room at night, has no bounced light at all, where
before it had at least the wrong light from outside. This is the gap that the last two packages opened.

| Package | Worth to games now | Decision |
|---|---|---|
| **LGT-68**, lamps, captures, colours | Every room by night, every coloured wall in a world made by commands | Next |
| LGT-70, bright lines on shaded ground (S) | A wrong picture in the baked method. Its cause must be found first | Right after, or before it if a session is too short for an M |
| LGT-71, lightmap UVs (M) | Finer light on walls and floors. Probes light them until then | After LGT-72 |
| LGT-72, a world's lamps at run time | A game lists its lamps once and not twice | After LGT-68, which makes it possible |
| NAV-33 (S) | A crowd agent may cut through mud. Shown by reading only | Fills a gap |
| GAME-64 (M) | Helps agents that test, not players | Later |
| POP-06 (L) | Much, but waits for BEH-14 and NAV-09 | Not yet |

## What I found

- **The folder is made for it.** `light bake` already reads `static_lighting` payloads that the manifest lists, checks
  that their files are there, and tells the user to run `world hlod --out` again if not. Only the writer is missing.
- **The encoder is all that ties the format to lighting.** `lighting_payload.rs` uses `CaptureDesc`, two component
  types for its constructors, and one formula, `area_lumens`. The bytes are plain numbers.
- **A game cannot read the payload today.** The format is in the bake's crate, which never ships. A game sets its own
  lamps and is told a baked lamp's cell, index and position (`BakedChannelLight`).
- **A lamp high over its cell can be missed.** `gather` passes over a cell whose content, by its height range, does
  not reach the scene, and its lamps with it. A lamp 8 m up in a cell whose content ends at 3 m may shine into a
  neighbour that the cell's content does not reach.
- **Captures are baked for leaf cells only.** One listed in a higher cell, as a room's host may be, is never baked.
- **`BakeContent::material` has its rule already:** "its base colour and emission as Lambert". So metal needs no rule
  of its own.
- **Copying textures would cost much.** The world cook has the cooked textures in memory. In the folder they could be
  gigabytes, for one colour each.

## Decisions

| | Decision | Why |
|---|---|---|
| D1 | The `MSLG` format moves to `euc_world/src/static_lighting.rs`, version 1, byte for byte as it is. `euc_lighting_bake` uses it from there and exports the names again | One encoder. `euc_world` holds `static_meshes` the same way and names no renderer type. The other way, a second encoder in the world cook, would be one format written twice |
| D2 | `world hlod` writes the payload, one a cell, and lists it | The folder stays all that the bake reads (LGT-66, D6 and D10) |
| D3 | The world file gets `lights` and `captures`. A light has no `cell`: the cook finds it. It is the host cell of the smallest interior whose bounds hold the light, else the leaf cell under it | WPART-46's rule, and nobody has to work it out |
| D4 | A capture is in the leaf cell under its position, in a room too | Only leaf cells bake captures |
| D5 | A light does not change its cell's height range. `gather` looks for lights by the ground alone | The range sets how many layers of probes a cell has. A street lamp must not cost four more |
| D6 | No spot lights and no lights in data layers; each is refused by the file's own rules, since there is no such field or kind | The tracer has no cone, and the bake skips layers |
| D7 | A material's colour: the base colour factor times the base colour texture's mean, in linear light, weighted by alpha if the material is masked. Emission: the emissive factor times that texture's mean. One-sided unless `double_sided` | What a far surface looks like, and what `BakeContent::material` promises. A side that is not drawn is the inside of something |
| D8 | The mean is taken over the first level whose longer side is at most 64 texels | Fast for any texture. The level is an average of the whole one already |
| D9 | The world cook writes `<material id>.bake_material`, RON in the form of an entry of the bake file's `materials`. The bake file wins over it | No new format, and a person can read it. A game can still set a colour by hand |
| D10 | A material that gives no colour is no error of `world hlod`. It says so in its report, and `light bake` refuses the material as today | Worlds that cook today must go on cooking |
| D11 | No setting, no step version, no golden, no crate edge. `light_bake`'s schema does not change | |

## For the build spec

LGT-68's outline is replaced by this. LGT-71 and LGT-72 go behind LGT-70.

```markdown
### LGT-68 A world file's lamps, captures and material colours reach the bake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-66, LGT-67 | todo |

**Goal.** A world file lists its static lamps and reflection captures, and its objects' own materials give the bake
their colours. `eucalyptus-cook world hlod --out` and `light bake --list` then light a room by its lamp, with the
colour of its walls, and nothing is listed by hex id. Ruling: `reviews/lgt68-ruling.md`.

**Read first.** The ruling. `reviews/p5/lgt66-ruling.md`. `euc_lighting_bake/src/{lighting_payload,command,cell}.rs`;
`euc_world/src/static_mesh.rs`; `euc_world_cook/src/{world_command,statics,hlod_atlas}.rs`; the tests
`euc_lighting_bake/tests/{world_folder,cell_bake,fuzz}.rs` and `euc_world_cook/tests/world_command.rs`.

**Change.**

| File | What |
|---|---|
| `euc_world/src/static_lighting.rs`, new | The `MSLG` format, moved; `StaticCapture` |
| `euc_lighting_bake/src/lighting_payload.rs` | What needs lighting's types: `point_light`, `area_light`, `capture_desc`, `static_capture` |
| `euc_lighting_bake/src/cell.rs` | `gather` finds lights by the ground |
| `euc_lighting_bake/src/command.rs` | `DirContent::material` reads `.bake_material` files |
| `euc_world_cook/src/lights.rs`, new | `build_static_lighting` |
| `euc_world_cook/src/material_colour.rs`, new | `bake_colour` |
| `euc_world_cook/src/world_command.rs` | The two lists, the payloads, the colours, the report |
| Tests of these crates and of `euc_world_render` that make a `StaticLight` | The constructors' new names |

**API.**

    // euc_world::static_lighting: StaticLight, StaticLightShape, StaticLighting, STATIC_LIGHTING_NAME, _KIND, _MAGIC,
    // _VERSION and MAX_STATIC_LIGHTS as they are in euc_lighting_bake, with WorldError for BakeError, and:
    /// A reflection capture as its level places it: where it is seen from, its box, how far inside of
    /// the box its weight reaches 1, and its face's texels.
    pub struct StaticCapture {
        pub position: WorldPos,
        pub centre: WorldPos,
        pub half_extents: Vec3,
        pub rotation: Quat,
        pub blend_m: f32,
        pub face_size: u32,
    }
    impl StaticLight {
        /// `rgb`, linear, scaled to luminance 1; black stays black.
        pub fn unit_color(rgb: [f32; 3]) -> [f32; 3];
    }

    // euc_lighting_bake
    pub fn point_light(position: WorldPos, common: &LightCommon, light: &PointLight) -> StaticLight;
    pub fn area_light(position: WorldPos, rotation: Quat, common: &LightCommon, light: &AreaLight) -> StaticLight;
    pub fn capture_desc(capture: &StaticCapture) -> CaptureDesc;
    pub fn static_capture(desc: &CaptureDesc) -> StaticCapture;

    // euc_world_cook
    /// One `static_lighting` payload a cell that has a light or a capture, in manifest order.
    pub fn build_static_lighting(
        grid: &GridDesc,
        world: AssetId,
        interiors: &[InteriorDesc],
        lights: &[StaticLight],
        captures: &[StaticCapture],
    ) -> Result<StaticLightingBuild, String>;
    /// What a cooked material is to a light bake: linear colour and emission, and whether its back is
    /// the inside of something.
    pub struct BakeColour { pub albedo: [f32; 3], pub emission: [f32; 3], pub one_sided: bool }
    pub fn bake_colour(material: &HlodMaterialBytes) -> Result<BakeColour, String>;
    // WorldHlodReport gains `static_lights`, `static_captures` and `colourless: Vec<String>`.

The world file, both lists optional:

    lights: [
        // Lumens; a bulb has 800 to 1,600. `color` is linear, white when left out; only its hue counts.
        (position: (21.0, 2.4, 5.0), kind: Point(lumens: 800.0), color: (1.0, 0.8, 0.55)),
        // Nits. It shines along its own -Z; `rotation` is optional, `two_sided` false when left out.
        (position: (21.0, 2.9, 5.0), rotation: (-0.70710677, 0.0, 0.0, 0.70710677),
         kind: Rect(width: 1.2, height: 0.3, nits: 3000.0)),
        (position: (29.0, 3.0, 9.0), kind: Disc(radius: 0.2, nits: 8000.0), two_sided: true),
    ],
    captures: [
        // `centre` is the position when left out; `rotation`, `blend_m` (1.0) and `face_size` (128) are optional.
        (position: (21.0, 1.5, 5.0), half_extents: (3.0, 1.5, 3.0)),
    ],

**Steps.**

1. **Move the format.** The payload's bytes, its checks and its one order stay. The order needs lumens:
   `PI * nits * area * sides`, in the same order of `f32` operations as `units::area_lumens`. `StaticCapture`'s check
   has `CaptureDesc::check`'s rules. `euc_lighting_bake` exports the moved names, so
   `euc_lighting_bake::STATIC_LIGHTING_KIND` still works. Land this step as a commit of its own, with every old test
   green.
2. **Lights by the ground** (`gather`). A cell's `static_lighting` is read when its content's bounds meet the reach on x
   and z, whatever their heights, or when it hosts a room near by, as now. `static_meshes` stay with the full test. What
   lies in the reach is still decided light by light.
3. **The lists.** Each light goes to the host cell (`GridDesc::assign`) of the smallest interior, by volume, whose
   bounds hold it, the lower id among equals; else to `CellId::from_world(position, 0, grid)`. Each capture goes to
   the leaf cell. The payload's asset is `AssetId::derive(world, "static_lighting/<cell>")`, its file
   `<asset>.static_lighting`. Refused, with the list's name and the entry's number from 0, before anything is cooked:
   a position outside of `GridDesc::world_bounds`; what `StaticLight` or `StaticCapture` refuses. A world without the
   two lists gives the manifest and the files of before, byte for byte, with step 4's beside them.
4. **The colours.** For each material that is some object's first one, objects in layers and interiors too, take
   `cooked_material` and `bake_colour`, and with `--out` write
   `(albedo: (..), emission: Some((..)), one_sided: ..)` to `<material>.bake_material` with `write_atomic`. Colours are
   clamped to 0 to 1, emission to 0 and above. Texels are read with `level_rgba8`, sRGB ones made linear, and summed as
   `f64` in row order. Under a mask each texel weighs its alpha; if all are 0, the mean without weights. UV sets, vertex
   colours, metal and roughness do not count. What cannot be read goes to `colourless` as "material <path>: <why>".
5. **The report.** After the static meshes: "N static lights, M captures", when there are any. For each `colourless`
   entry a line that ends "list it in the bake file's `materials`".
6. **The bake.** `DirContent::material`: the bake file's entry; the default grey for `AssetId::NONE`; the folder's
   file, read as an entry of `materials`; else the error of today, which now also says "and the world's folder has no
   colour for it". The files count among those that are found by id, so no two of one id.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `euc_lighting_bake/tests/cell_bake.rs`, `fuzz.rs`: the payload tests there are, and one with its bytes written out | The move changed no byte | One field moved |
| `the_worlds_lights_are_lightings`: `unit_color` against `LightCommon::linear_color`, `StaticLight::lumens` against `units`, `StaticCapture`'s check against `CaptureDesc`'s, over a table of good and bad ones | `euc_world`'s copies of three rules | Another weight for green; faces up to 2,048 |
| `a_lamp_high_over_its_cell_lights_its_neighbour` in `cell_bake.rs`: content 0 to 1 m, a lamp at 8 m, 1 m from the border; the neighbour's content at 7 to 9 m, a margin of 2 m | Step 2 | The old test of the height |
| `lights_find_their_cells` in `euc_world_cook`: one outside, one in a room whose host is a level 1 cell, one in a room in that room, one just out of the bounds; a capture in the room | D3, D4 | The leaf cell for a room's lamp; the larger room; the host for a capture |
| `a_world_without_lights_is_as_before`: the folder and the manifest | Step 3 | An empty payload written |
| `a_light_leaves_the_height_alone`: a lamp at 8 m over a box of 1 m | D5 | `include_height` for the lamp |
| `bad_lights_are_named`: outside of the world, no radius, `nan` lumens, a face of 100 | Step 3 | |
| `a_materials_one_colour`: factors alone, exact; a texture half black and half white, 0.5 within 0.02; masked green on clear black, the green within 0.02; an emissive texture; two sided | D7, D8 | The mean of the sRGB bytes (0.21); no weight by alpha; another slot's texture |
| `a_room_is_lit_by_its_lamp` in `world_folder.rs`, the gate | See below | No lights written; the colours not read (grey for all) |
| `the_bake_file_wins`: a colour in the bake file over the folder's; a material without either refused by name | D9, D10 | The folder's first |

**The gate.** A project whose objects have an OBJ's own materials: a closed room, 4 m by 3 m by 4 m, of white slabs with
one red wall, and nothing in the bake file but one key without sun and with a black sky. `world hlod --out`, then
`light bake --list`, both through their functions. With a lamp of 800 lm in the middle of the room:
- every probe of the room is above 0 in all channels;
- the probe nearest the red wall has at least 1.2 times the ratio of red to green of the one nearest the wall across;
- the leaf cell's probes outside of the walls are at 0.
Without the lamp every probe is at 0. A second run is all cached and leaves every file the same.
If 1.2 is not reached, send the two ratios and do not move the line yourself.

**Bench.** None at run time. Give the time of `world hlod` on the test's folder with and without step 4, and the size of
what it adds.

**Settings, goldens, formats.** None. `MSLG` stays version 1. The files `.static_lighting` and `.bake_material` are
new in a cooked world's folder.

**The rest.** `world_command.rs`'s and `command.rs`'s heads: the two lists, the new files, and that `materials` is
only needed to set a colour by hand. LGT-66's two **Still open** bullets on materials and lamps: "Done: LGT-68", with
LGT-71 for the UVs. The lighting spec ("Baked fallback", Implementation status), the world partition spec's list of
what `world hlod` writes, `progress.md`. The guide, `lighting-3d.md`: a section "Bake a world's lamps" with the
example above, that the game still sets the same lamps with `set_light` until LGT-72, and how
`WorldBakedLighting::sync` asks for them.

**Limits to write down.**
- One colour a material: a wall half red and half white bounces pink. Metal bounces as if it were painted.
- A masked or clear material stops light as a solid one does.
- A lamp in a data layer, a spot light and a colour temperature have no place in the file.
- A cell that holds only a lamp has the height range 0 to 0.
- Two lamps in one place are two lamps.

**Not in it.** Lightmap UVs (LGT-71). Lamps at run time (LGT-72). Lights read from entity payloads. Cones in the tracer.
The light of lamps in the HLOD.

**If it grows past an M:** steps 1 to 3 land first as they are, with the gate without its red wall; steps 4 to 6 follow
under the same number.

**Done when.** The tests and the gate pass, with each control tried by hand; the tests of `euc_world`,
`euc_world_cook`, `euc_terrain_cook`, `euc_lighting_bake` (with `tools`) and `euc_world_render`; `doc_freshness`;
`xtask check-deps`, `check-server`, `check-settings`, `check-plan`; and the merge check.

**Review.** Step 1's diff as a move; the gate's probes in a table; one picture of the room with the lamp, drawn by
`euc_world_render`'s test, if a device is there.

### LGT-71 Lightmap UVs from the mesh's own cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-68 | todo |

**Scope.** Outline, filed by `reviews/lgt68-ruling.md`; expand before starting. Only a mesh with a second UV set in
its source gets a lightmap from the cook commands. Decided: the mesh's cook lays the UVs out when its source asks for
it with an importer setting, `lightmap_uvs`, off when left out. The cooked mesh then has them under the same asset id,
so `static_meshes`, the drawn mesh and the bake's are one file, and no command puts one mesh in place of another. A
second UV set in the source wins. To settle when expanding: whether the asset pipeline may use `euc_geometry_build`'s
charts (a crate edge that is not there; a mesh processor of `euc_lighting_bake` can only add files beside the mesh
today); how the bake learns the size the charts were laid out for, which a cooked mesh does not say (`uv_resolution`
is 0, so a small rect may let two charts run into each other); the density, `r.gi.lightmap_texels_per_m` or the
source's own; and what more vertices cost.

### LGT-72 A world's lamps light it at run time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-68 | todo |

**Scope.** Outline, filed by `reviews/lgt68-ruling.md`; expand before starting. After LGT-68 a game lists its static
lamps twice: in the world file for the bake, and in code for the light that falls straight from them. `euc_world` can
read the payload at run time since LGT-68. `euc_world_render` sets each active cell's lamps with
`LightingHandle::set_light`, takes them away with the cell, and answers `WorldBakedLighting::sync` for the shadow
channels. To settle when expanding: a room's lamps are in its host cell, which may be active while the room is not;
how a game switches or dims one, and what the baked light does then; which lamps cast shadows; whether an area light
is counted twice, in the bake and at run time; and the key numbers that stay the game's own.
```

## Order

LGT-69's changes and its merge; LGT-68; LGT-70; LGT-72; LGT-71. NAV-33 fills a gap, before NAV-32.

## Not checked

- Nothing was built or run. The gate's 1.2 is my estimate for a small white room with one red wall, not a measurement.
- That a running partition passes over a payload kind nobody has registered I take from the streaming test, whose
  world has had a `static_lighting` payload since LGT-37. A server was not looked at.
- Whether the renderer takes a material's `emissive` as nits was not traced. If it scales it, the bake must use the
  same factor; look before step 4 and say what you found.
- The number of a free package was looked up in the lighting build spec only: 71 and 72 are not used there.
