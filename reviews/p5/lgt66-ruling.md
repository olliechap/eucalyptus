# LGT-66 The light bake reads what the world cook writes: expansion ruling (2026-12-28)

Decision Maker (delegated by the project owner). LGT-66 is a Scope paragraph (P5, M, `todo`), filed by
`reviews/terr43-ruling.md` and widened by `reviews/p5/wpart46-ruling.md`. Read at `37277d25`. Nothing was
built or run.

**Ruling: ready, M, no split. `<world>.manifest` is the one name and `manifest.mwm` is no longer read.
`world hlod` gives cells their content's height, writes the cooked meshes, and writes its manifest last.
`light bake --list` writes the baked payloads into the world folder and lists them. One new crate edge,
`("euc_lighting_bake", "euc_world_cook")`, is approved. The agent tool gains one argument, `list`.** No
setting, payload format, manifest format, cook step version, shader or image golden changes.

## Findings that shape the ruling

- **Two names, one of them unused.** `cook_world_hlod` and `cook_terrain_shelter` use
  `manifest_name(world)`. `manifest.mwm` is read by `light bake` only, and only its own tests write it. No
  run-time code opens either by name.
- **The height range does more than place probes.** `gather` skips a cell whose `content_bounds` do not meet
  the scene's reach. With 0 to 0, a neighbour's content far above or below 0 is missing from the
  scene too. Nothing in streaming reads the range; debug drawing does.
- **The cook has the meshes in memory.** `cook_world_hlod` collects every object's cooked mesh, layers' and
  interiors' too, and never writes them.
- **The manifest is written before the proxies' files**, with plain writes. A cook that stops there leaves a
  manifest naming files that are not there.
- **`take_payloads` takes from cells only.** An interior's baked payloads cannot be taken out today.
- **The shelter command already keeps other cooks' payloads**: it reads the manifest back, takes its own kind
  and adds it again. A bake that does the same needs no change there.
- **A stopped atomic write can block the bake.** `write_atomic` writes `<name>.tmp<random>` first. The bake
  takes any file whose name starts with 32 hex digits, so a leftover is "asset has two files".
- **A world made by commands has no lamps, and lightmaps only for meshes with a second UV set in the source.**
  The world file has no static lights, and no cook command runs the lightmap UV step. Sun, sky and
  bounced light do work. Not part of this package; see Changes elsewhere.

## Decisions

D1. **`<world>.manifest` wins.** Two commands write it and it names the world, so two worlds can share a
folder. `manifest.mwm` is not read as a second choice: nothing outside the tests has one, and two names mean
a folder can hold both and disagree. `WORLD_MANIFEST_FILE` is removed. A folder that has only `manifest.mwm`
is refused with a message that says what to rename it to.

D2. **The bake takes the world's id from the manifest's name.** With the bake file's `world`, it opens that
world's manifest. Without it, the folder must hold exactly one. So `world` becomes optional, `--payloads`
no longer needs it, and it is needed only for a folder with two worlds.

D3. **A cell's range covers its own exterior objects, data layers' included, and the bounds of the interiors
it hosts.** An object gives the box of its cooked mesh, its eight corners placed as `ObjectFile::place`
places them. The box, not every vertex: it costs the same for any mesh, it is exact for an object turned
only about Y, and otherwise it is only larger. Layers count because the field is the range of the cell's
content, and people stand in a layer's building too; the bake still traces base content only. An object
gives its height to the cell it is in, at any level. Values are rounded outward to `f32`.

D4. **A cell that holds only a room gets the room's bounds**, not 0 to 0, because its host is given them.
That closes WPART-46's open point about a room at 500 m. The rule is in the command, not in
`ManifestBuilder::finish`: `finish` must give back a manifest it read byte for byte, old ones included.

D5. **No step version and no golden changes.** Heights are in the manifest only, which no step reads. A bake
is keyed by its scene's bytes, so a changed range bakes again by itself. One existing test changes:
`a_world_without_rooms_keeps_its_manifest` adds the same heights to the manifest it compares with.

D6. **The meshes go in the world folder as `<mesh asset, 32 hex>.mesh`**, one file a mesh, the bytes the cook
made. The bake already finds files by id, so it needs no new lookup. The bake does not cook them again from
the project: an edited mesh would then be baked at the old cook's placements. They are not listed as
payloads; the cells already list them as dependencies.

D7. **Listing is a flag, `--list`.** `--payloads DIR` stays as it is, for a folder of its own, and the two
exclude each other. Comparing `--payloads` with the world folder would be a hidden rule. Listing by default
would let a one-cell preview change the world.

D8. **Files first, the manifest last, both with `write_atomic`.** Then the files that the old manifest
listed under the four lighting kinds and the new one does not are removed. Nothing else is removed.

D9. **With `--cell`, only the baked cells' and interiors' payloads are replaced.** The rest stay as listed.
Different time keys in different cells are allowed: each index names its own keys, and the run time picks a
pair per cell.

D10. **What is refused.** A listed `static_meshes` or `static_lighting` payload whose file is missing or has
another length, and a mesh that is not there, each with "run `eucalyptus-cook world hlod --out` with this
folder again". With `--list`, a manifest that changed while the bake ran: a bake can take hours, and
writing would undo a newer cook. The bake reads no world file, so it cannot tell that a world file was
edited after the cook; it bakes what the folder holds, and that is right.

D11. **`world hlod` drops baked lighting, as it drops masks, and says so.** Its geometry may have moved. The
report counts the dropped payloads and names the command. It is cheap to put back: unchanged cells come from
the cache. The cook removes no files, as today.

D12. **Shelter and light keep each other's payloads, in either order.** Each command takes only its own
kinds. One effect is documented and not changed: a leaf cell that only a mask put in the manifest is baked
only if the mask came first. So the order in the usage texts is `world hlod`, `terrain shelter`,
`light bake --list`.

D13. **The edge `("euc_lighting_bake", "euc_world_cook")` is approved** (delegated; `engine/layers.ron` is
protected). It is a plain dependency, with no `command` feature. TERR-43 needed one because game-side crates
depend on `euc_terrain_cook`; `euc_lighting_bake` is tool side, never ships, and already links the
asset pipeline. `euc_world_cook` never depends on lighting, so it names the four lighting kinds by
text, as it names `shelter`; a test in `euc_lighting_bake` holds them to the constants.

D14. **The agent tool gains `list`** (a boolean, false when left out) and returns `listed` and `removed` when
it is set. The tool must be able to do what the command does. It keeps its permission, `asset.write`.

D15. **Size M, one pull request.** If it runs over a session, steps 1 to 3 (the world cook's side) can land
first on their own, and LGT-66 stays `in progress`.

## Replacement text for LGT-66

### LGT-66 The light bake reads what the world cook writes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-22, LGT-37, WPART-28, WPART-46, TERR-43 | todo |

**Goal.** A project lights a world with two commands. `eucalyptus-cook world hlod --out DIR` writes a folder
that `eucalyptus-cook light bake --world DIR --list` bakes as it is, rooms included. The bake lists what it
made in the world's manifest, and the running world streams it. Ruling: `reviews/p5/lgt66-ruling.md`.

**Read first.** The ruling. `reviews/terr43-ruling.md` and `reviews/p5/wpart46-ruling.md`. In this spec:
LGT-22, LGT-27, LGT-35 and LGT-37. `euc_world_cook/src/{world_command,manifest}.rs`;
`euc_terrain_cook/src/terrain_command.rs` (`cook_terrain_shelter`, the pattern for listing);
`euc_lighting_bake/src/{command,cell,cell_payloads,agent_tool}.rs`; `euc_asset_db::write_atomic`; the tests
`euc_lighting_bake/tests/light_command.rs`, `euc_world_cook/tests/world_command.rs` and
`euc_world_render/tests/baked_lighting.rs`.

**Change.**
- `euc_world_cook`: `src/world_command.rs`, `src/manifest.rs`, the binary's usage text, tests.
- `euc_lighting_bake`: `src/command.rs`, `src/agent_tool.rs`, `src/lib.rs`, the binary, tests; `Cargo.toml`
  moves `euc_world_cook` from the dev-dependencies to the dependencies.
- `engine/layers.ron`: `("euc_lighting_bake", "euc_world_cook")`, with a comment that names this package.
- `euc_lighting/src/agent_surface.rs`: `light_bake`'s schema and description. Then
  `euc_engine_mcp_client/catalogue.json` (exported again) and `verify/surface_contract.ron` (blessed again).
- `euc_world_render/tests/baked_lighting.rs`: the world cooked by the two commands.
- Docs: see Spec.

**API.**

```rust
// euc_world_cook::manifest
impl ManifestBuilder {
    /// Takes every interior's payloads of `kind` out. The interiors stay.
    pub fn take_interior_payloads(&mut self, kind: u64) -> Vec<(InteriorId, PayloadRecord)>;
}

// euc_world_cook::world_command: WorldHlodReport gains
//   /// The baked lighting payloads the manifest that was there listed and the new one does not.
//   pub lighting_dropped: usize,

// euc_lighting_bake::command (WORLD_MANIFEST_FILE is removed)
/// Where a bake's streamed payloads go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BakePayloads<'a> {
    /// Nowhere.
    #[default]
    None,
    /// To this folder, listed in no manifest (`--payloads`).
    Folder(&'a Path),
    /// To the world's own folder, listed in its manifest (`--list`).
    World,
}
/// What `--list` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListedPayloads {
    /// Baked lighting payloads written and listed by this run.
    pub listed: usize,
    /// Files of payloads that are listed no more, removed.
    pub removed: usize,
}
// cook_light_bake and cook_light_bake_at take `payloads: BakePayloads<'_>` for `Option<&Path>`.
// LightBakeReport gains `pub listed: Option<ListedPayloads>`.
```

Command: `eucalyptus-cook light bake --world DIR --bake FILE [--project DIR] [--content DIR]
[--cell L/X/Y/S]... [--out DIR] [--payloads DIR | --list]`. `--list` takes no value; the binary's argument loop
reads a value for every flag today. `--list` with `--payloads` is a usage error, exit 64.

**Steps.**

1. **Heights** (`cook_world_hlod`). For each object outside, take the box of its cooked mesh's positions,
   decoded once a mesh. Place its eight corners with `ObjectFile::place` and call `include_height` for the
   object's cell with the least and greatest y. Data layers' objects count. For each interior, call it for
   `grid.assign(bounds).cell` with the bounds' y range. Round the least value down and the greatest up when
   the `f32` is not already on that side (`next_down`, `next_up`). An object in an interior gives nothing.
   The proxies' own heights stay as they are. `ManifestBuilder::finish` does not change.
2. **The folder.** With `--out`, write each cooked mesh of the `meshes` map as `<asset, 32 hex>.mesh`: every
   mesh an exterior, layer or interior object uses, once. Write every file of the folder with
   `write_atomic`, and the manifest after all the others, the proxies' included. Remove nothing.
3. **What the new manifest drops.** From the old manifest, count the payloads of the kinds `baked_lighting`,
   `baked_lighting_key`, `reflection_captures` and `reflection_capture`, in cells and in interiors. When there
   are any, the report adds the line "the new manifest leaves out N baked lighting payloads: run
   `eucalyptus-cook light bake --list` again", after the shelter line. An old manifest that does not
   open counts as none, as for shelter. Add `ManifestBuilder::take_interior_payloads`.
4. **Finding the world** (`light bake`). With the bake file's `world`, open `manifest_name(world)` in the
   folder. Without it, take the one file named `<32 hex digits>.manifest`; its name gives the world's id.
   - None: "no world manifest in DIR: `eucalyptus-cook world hlod --out` writes `<world>.manifest`". When
     `manifest.mwm` is there, add "`manifest.mwm` is no longer read: rename it `<world id>.manifest`".
   - Two or more: name them in order and say that the bake file's `world` picks one.
   - `world` names one that is not there: name it, and the manifests that are.

   The scan of files by id skips `*.manifest` and leftovers of `write_atomic`: a last extension that is `tmp`
   and 32 hex digits. "Asset has two files" stays for everything else.
5. **Checking the folder**, before anything is baked. Every `static_meshes` and `static_lighting` payload of
   base content that the manifest lists, in cells and interiors, must have a file of its `stored_bytes`. The
   error names the cell or interior and the file, and ends "run `eucalyptus-cook world hlod --out` with this
   folder again". `DirContent`'s "no file for asset" ends the same way, for a mesh that is not there.
6. **Listing** (`--list`), after every bake has worked.
   1. Make all payloads with `baked_cell_payloads` and `baked_interior_payloads`.
   2. Read the manifest file again. If its bytes are not those the bake read, stop and write nothing:
      "the world was cooked again while this bake ran: run it again".
   3. `ManifestBuilder::from_manifest`; take the four kinds out of cells and interiors. Add back the records
      of the cells and interiors this run did not bake, then add the new records. `finish`.
   4. Write each payload's file into the world folder with `write_atomic`, under the names `--payloads` uses,
      then the manifest the same way.
   5. For each record taken out whose asset the new manifest does not list, remove its file. One that is
      already gone is fine and is not counted.

   One function gives a lighting kind's extension, for `--payloads`, `--list` and the removal.
   `LightBakeReport::lines` adds "listed N payloads in the world's manifest, removed M files" before the
   totals, so the totals stay last. A bake that fails leaves the folder as it was.
7. **The tool.** `light_bake` takes `list` (boolean, default false). With `payloads` too it is refused at
   `/list`. With `list` the output has `listed` and `removed`, both optional in its schema. The texts say
   `<world>.manifest`: the `world` argument, the not-found hint and the binary's usage. Say in the `list` text
   that it changes the world folder.
8. **Texts.** The usage of both binaries, and the `light bake` line in `eucalyptus-cook`'s, give the order:
   `world hlod`, `terrain shelter`, `light bake --list`. `command.rs`'s and `lib.rs`'s docs follow.

**Tests.** Bakes use few rays, as `light_command.rs`'s `QUICK` does. The hand-written worlds there are now
written as `manifest_name(AssetId(0xe0c41157))`.

`euc_world_cook/tests/world_command.rs`, on `box.obj` (1 m tall) and `tall.obj` (3 m tall), both 2 m wide:
- `cells_get_the_height_of_what_they_hold`. One cell holds a box scaled by 2 at y 2 and, in the night layer, a
  tall box at y -1: exactly -1 to 4. A cell with one tall box turned a quarter about X at y 10: 9 to 11 within
  1e-4. A level 1 cell's range holds the object that is in it. A box at y 0.1 has a range that, read as `f64`,
  holds 0.1 and 1.1.
- `a_cell_with_only_a_room_gets_the_rooms_height`: a room from -4 to -1 in a cell with nothing else gives
  exactly -4 to -1; a second room there from 5 to 8 makes it -4 to 8.
- `the_cooked_meshes_are_written_beside_the_manifest`: one `.mesh` for each mesh that `static_meshes`
  payloads name, cells', layers' and rooms', with the project cook's bytes. Two objects of one mesh give one
  file. Every payload the manifest lists has its file.
- `a_world_without_rooms_keeps_its_manifest`: the manifest it builds by hand gets the three objects' heights.
- The second run of an unchanged world still gives the same files and a report of one line.

`euc_world_cook/tests/manifest.rs`: `interior_payloads_of_a_kind_are_taken_out`: that kind only, by interior;
the interior, its other payloads and its dependencies stay; adding them back gives the same bytes.

`euc_lighting_bake/tests/world_folder.rs`, new, on folders written by `cook_world_hlod`, with 16 m leaf cells
and a room that holds a mesh with a second UV set (a `.gltf` with its buffer as a data URI):
- `a_cooked_folder_is_baked_and_listed`: the folder bakes with no file added by hand. The manifest lists each
  leaf cell's index and keys and the room's, with the ids `baked_lighting_asset` and its siblings give, and
  each file has its listed length. Every other payload, dependency, height and room is as it was. A second run
  has every step cached, removes nothing and leaves every file the same.
- `a_tall_cell_has_probes_to_its_top`: a cell whose content is 0 to 3 m has 3 layers at 2 m. A room alone in
  its cell at 500 to 503 m has 3 layers and its lowest probes at 501 m. Control: the same manifest with the
  range 0 to 0, as before this package, gives the first cell 1 layer.
- `one_cell_replaces_only_its_own`: after a full bake, `--cell` with another sky changes that cell's payloads
  and those of the rooms over it. All other records and files are the same bytes.
- `payloads_that_are_no_more_lose_their_files`: bake with two keys, then with one. The second keys' files are
  gone, `removed` is their number, and a file nobody listed stays.
- `the_world_cook_says_what_it_drops`: `world hlod` after a bake reports `lighting_dropped` equal to the
  number listed, counted by `euc_lighting`'s kind names, and the line that names the command. Baking again
  gives the folder of before, every step cached.
- `masks_and_baked_lighting_keep_each_other`: a `shelter` payload, added to a cell with objects by
  `from_manifest`, `take_payloads` and `add_payload` as the shelter command adds it, before the bake and after
  it. Both orders give the same manifest, with both kinds in it.
- `a_folder_that_does_not_fit_is_refused`, each by its message and with the folder unchanged: no manifest;
  `manifest.mwm` alone; two worlds without `world` (and with it, the right one is baked); `world` naming one
  that is not there; a `static_meshes` file cut short; a mesh removed. A leftover
  `<id>.mesh.tmp<32 hex>` does not stop the bake.
- `a_world_cooked_again_meanwhile_is_not_overwritten`: a unit test in `command.rs` of the function that lists,
  given other manifest bytes than the file's: the error, and nothing written.

`euc_lighting_bake/tests/light_command.rs`: `payloads_are_written_and_the_same_each_run` writes payloads
without `world` too, the same bytes. `bad_input_is_refused`: `--list` with `--payloads` is exit 64, and the
missing manifest's message. With `tools`: `the_tool_lists_as_the_command_does`: the same folder, byte for
byte, from the tool and the command; `list` with `payloads` is refused at `/list`.

`euc_world_render/tests/baked_lighting.rs`: `a_world_cooked_by_the_commands_streams_its_baked_lighting`. The
world of `world_with_room`, without its lamp, as a world file and its content: `cook_world_hlod`, then
`cook_light_bake` with `--list`, then the folder's files by id into `Rig`. It asserts what
`a_rooms_atlas_comes_and_goes_with_it` asserts, through one shared function, and that each active cell's page
is its bake's volume, bit for bit. `Assets` takes the slab's id from the cooked world. Without a device it
still cooks, bakes, opens the manifest and decodes every index and key, then returns.

**Settings.** None.

**Goldens.** None moves. The manifests of worlds cooked again change: cells have heights.

**Done when.** The tests above pass. So do all tests of `euc_world_cook`, `euc_terrain_cook`,
`euc_lighting_bake` (with `tools`), `euc_world_render` and `euc_engine_mcp_client`, `euc_engine_mcp`'s `lighting`
and `contract`, and `euc_verify`'s `surface_contract` and `doc_freshness`; `xtask check-deps`,
`check-server`, `check-settings` and `check-plan`; and the merge check. `grep -rn "manifest\.mwm"` finds it
only in the refusal, its test and records of the past.

**Review.** No payload format, manifest format, step version or shader changed. The manifest is the last file
each command writes. The bake removes only files of its own four kinds. No path or world id comes from the
wall clock or a default hasher. Nothing a game links gains `euc_lighting_bake`.

**Not in scope.** Lamps and captures in the world file. Lightmap UVs made by a cook command. Bake values
read from cooked materials. A room's own probes (LGT-67). Baking data layers. Terrain in the bake.
Removing the world cook's own old files.

**Still open:**
- The bake file still names materials by hex asset id, and a material it does not list is refused. A world
  whose objects name materials needs those ids: LGT-68.
- A world made by commands has no static lamps, and only meshes with a second UV set in their source get
  lightmaps: LGT-68.
- Files of the world cook that a new cook no longer writes stay in the folder. They are not listed and do no
  harm; an empty folder and a new cook clear them.
- A leaf cell the manifest does not list gets no probes, also when a larger object of a higher cell stands in
  it (LGT-22's limit). A leaf that only a shelter mask lists keeps the range 0 to 0, whatever the terrain's
  height.
- A cook that stops between its first payload and its manifest leaves new files under an old manifest. A
  length that differs is refused; one that is the same is not noticed. Running the cook again repairs it.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback", Agent surface,
Implementation status); [world-partition.md](../../modules/world/world-partition.md) (Implementation status).

## Changes elsewhere

In the same pull request:

- **`lighting-gi.md` (build)**: LGT-22's step 7 and its Built bullet "The cook command reads a world
  directory" get "(`<world>.manifest` since LGT-66)". Do not rewrite them; they are records.
- **`world-partition.md` (build)**, WPART-46's Still open: "A world the two commands cook gets none of this
  until LGT-66" becomes "Done for worlds the two commands cook: LGT-66", and the last sentence of the
  0 to 0 bullet becomes "The world cook gives cells their range since LGT-66".
- **Module specs**: lighting's paragraphs on LGT-22, LGT-35 and LGT-37 where they name the file or say
  who lists the payloads; world partition's WPART-46 and TERR-43 paragraphs (what `world hlod` drops, and
  that it writes heights and meshes). `progress.md`: the rows for lighting and world partition.
- **`docs/agents.md`**: `light_bake`'s row gets `list`.
- **LGT-67**'s dependencies do not change.
- Copy this ruling to `reviews/p5/lgt66-ruling.md`.

**LGT-68** is new, after LGT-67 in the lighting build spec. Take the next free number if 68 is used:

### LGT-68 A world file's lamps, lightmap UVs and materials reach the bake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-66, LGT-30 | todo |

**Scope.** Outline, filed by `reviews/p5/lgt66-ruling.md`; expand before starting. After LGT-66 a world cooked
and baked by commands has sun, sky and bounced light, and three things still need code or work by hand.
Static lamps and reflection captures have no place in the world file, so no `static_lighting` payload is
written. No cook command makes lightmap UVs, so only a mesh with a second UV set in its source gets a
lightmap. The bake file lists each material's colour by hex asset id, though the cook has the
material. To settle when expanding: who writes `static_lighting` (`euc_world_cook` must not depend on
lighting); whether the lightmap mesh takes the place of the drawn mesh in `static_meshes`; and how a textured
material becomes one colour.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback").

## Must not

Change the manifest format, `MSTM`, `MSLG`, `MBLC`, `MBLK` or the capture formats, or a cook step's version; add
a setting; read `manifest.mwm`; put heights in `ManifestBuilder::finish`; make `euc_world_cook` or
`euc_terrain_cook` depend on lighting, tests included; have the bake cook meshes from the project; list payloads
without `--list`; remove a file of another cook; mark an Open section Decided.
