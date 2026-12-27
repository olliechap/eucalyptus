# WPART-46 Baked lighting inside interiors: expansion ruling (2026-12-27)

Decision Maker (delegated by the project owner). WPART-46 is an outline (P5, M, `todo`), filed by
`reviews/p5/wpart41-ruling.md`. Read at `0deccddf`. Nothing was built or run.

**Ruling: split. WPART-46 is ready, M, one session: the bake sees rooms, and a room's lightmapped
meshes get an atlas of their own that streams with it. An interior has no probes of its own here; its
host's leaf cells' probes light it. Probes that stop at a room's walls are a new package, LGT-67.**
WPART-46 adds no setting, crate, payload format, cook step version, shader or image golden.

## Findings that shape the ruling

- **The bake cannot see a room.** `gather` (`euc_lighting_bake/src/cell.rs`) walks `manifest.cells()`
  and `manifest.payloads`, never `interior_payloads`. A room whose walls are interior meshes is baked
  as open air: its probes hold full daylight. This is the largest error, and the outline missed it.
- **A room's meshes get no lightmap.** `cell_scene` takes receivers from the cell's own payload only.
- **The run time refuses them.** `BakedLightingKind` leaves `supports_interiors` false, so an interior
  with a `baked_lighting` payload fails. `WorldBakedLighting` keys everything by `CellId`, and
  `WorldStatics::instance` finds cells' and layers' meshes only.
- **The format already fits.** `BakedCellLighting` (`MBLC`) and `BakedKeyLighting` (`MBLK`) may hold an
  atlas and no probes: `check`, `check_key`, encode and decode all take that. No version changes.
- **Streaming already fits.** Deferred kinds are skipped for interiors too (`stream/interiors.rs`), and
  `ManifestBuilder::add_interior_payload` takes any kind.
- **A basement has no probes.** The probe grid covers the leaf's height range, and an interior's bounds
  do not grow that range.
- **Probes leak through walls.** A read blends the eight probes round a point with no test for what
  is between them. Within one spacing of an outside wall, a point in a room takes daylight from outside
  it. A default 128 m leaf holds 2 m spacing only up to 14 m of content height (4,096 probes a
  layer, 32,768 a cell); a taller one bakes at 4 m, and a small room may then hold no probe at all.
  Lightmapped surfaces do not read probes for their diffuse light. Characters, props without lightmap
  UVs and fog do.
- **The two cook commands do not meet yet.** Besides the file name LGT-66 names, `world hlod` gives leaf
  cells no height range (`include_height` is called for proxies' cells only, so a bake there gets one
  layer of probes), does not write the cooked meshes `light bake` reads, and nothing lists the `.mblc`
  and `.mblk` files in a manifest. This package is proved through the library and a folder a test
  writes, as LGT-22 and LGT-37 were.

## Decisions

D1. **No probes of an interior's own.** The page table has one entry a leaf cell, on one lattice of equal
squares. A room's box is on no lattice and lies inside a page that is already there; a second
page with the host's footprint would take the host's entry. Finding a room's page needs a new lookup
in the readers' shaders (lighting's `page_at`, the renderer's `fwd_page_at` and its CPU twin). That is
LGT-67. Until then the leaf cells' probes serve rooms, found by position as today, and D2 makes them see
the room.

D2. **`gather` reads interiors, for every scene it builds**: cells', interiors' and captures'. After every
cell, in id order, it takes each interior whose bounds meet the scene's reach, with the same triangle
cull as a cell's. A world without interiors has the same scene bytes, so its cached bakes still hold.
An interior matters by where it is, not by its host: one that crosses into the next cell is in that
cell's scene too.

D3. **A cell a room is in covers it.** In `cell_scene` the height range grows to the bounds of each
interior that overlaps the leaf's footprint on x and z, and such a leaf counts as having geometry, so it
starts from the finest spacing. The manifest's own height range is not changed.

D4. **Each interior bakes its own atlas, over its own scene.** The origin is the middle of its bounds and
the reach is its bounds grown by `r.gi.bake_margin_m`. Its receivers are its own meshes with a second UV
set, whole, and its other meshes are casters. Not in the host's atlas: the room comes and goes while the
host stays. Not over the host's scene: a change at the far end of a 128 m cell would rebake every room.

D5. **A room's lamps and captures go in its host cell's `static_lighting` payload.** They are found by
position, and `BakedChannelLight` names a light by cell and index, so this needs no format. A
`static_lighting` payload on an interior is refused by the bake, naming the interior and its host: read
silently it would leave a room dark. So that a deep room finds its lamps, `gather` also visits a cell
that hosts an interior meeting the reach, whatever that cell's own height range.

D6. **An interior's index with probes is refused at run time**, failing the interior and not its host.
LGT-67 lifts this.

D7. **Receiver keys stay apart by construction.** Bit 63 stays set for every streamed key. Bit 62 is clear
for a cell's and set for an interior's. The keys are never stored, so changing a cell's is free.

D8. **Doors are baked as the static meshes leave them.** A door that moves is not a static mesh, so its
opening is baked open. State this in the spec. Real-time GI is the answer for a door that matters.

D9. **Not split further.** The bake half alone writes payloads nothing reads, and the run-time half alone
has nothing to read.

## Replacement text for WPART-46

### WPART-46 Baked lighting inside interiors

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-41, LGT-37 | todo |

**Goal.** A world's light bake sees its interiors: the probes in a room are baked with the room's own walls
and furniture round them, and a room's lightmapped meshes get an atlas of their own, which streams in
and out with the room. Ruling: `reviews/p5/wpart46-ruling.md`.

**Read first.** `reviews/p5/wpart46-ruling.md`. Module spec: "Interiors and portals". Lighting's build
spec: LGT-22 and LGT-37 (API, Built). `euc_lighting_bake/src/{cell,cell_payloads,command,agent_tool}.rs`;
`euc_lighting/src/baked_cells.rs`; `euc_world_render/src/{baked_lighting,statics}.rs`;
`euc_world/src/activate/interiors.rs`; `euc_world`'s `InteriorRecord` and
`WorldManifest::{interiors, find_interior, interior_payloads}`.

**Change.**
- `euc_lighting_bake`: `src/cell.rs` (`gather`, `cell_scene`, the interior scene and bake),
  `src/cell_payloads.rs`, `src/command.rs`, `src/agent_tool.rs`, the binary's usage text, `src/lib.rs`.
- `euc_world_render`: `src/baked_lighting.rs`, `src/statics.rs`, `src/lib.rs`.
- Docs: the world spec ("Interiors and portals", Implementation status, and the two "Not built: baked
  lighting inside interiors" sentences), the lighting spec ("Baked fallback", "Data formats and
  schemas"), WPART-41's Still open, `progress.md`. `euc_lighting/src/baked_cells.rs`: comments only.

**API.**

    // euc_lighting_bake::cell
    pub struct InteriorScene {
        pub interior: InteriorId,
        pub host: CellId,
        pub scene: BakeScene,              // lit by the first key; origin the middle of the bounds
        pub receivers: LightmapReceivers,
        pub receiver_instances: Vec<u32>,  // indexes in the interior's `static_meshes` payload
        pub caster_instances: Vec<u32>,
        pub point_sources: Vec<(CellId, u32)>,
    }
    pub fn interior_scene<B: AsRef<[u8]>>(
        manifest: &WorldManifest<B>, content: &dyn BakeContent, interior: InteriorId,
        settings: &CellBakeSettings,
    ) -> Result<InteriorScene, BakeError>;
    pub struct InteriorBake {
        pub interior: InteriorId,
        pub host: CellId,
        pub lightmaps: Vec<LightmapCook>,  // one a key; none without a lightmapped mesh
        pub receiver_instances: Vec<u32>,
        pub caster_instances: Vec<u32>,
        pub channel_lights: Vec<(CellId, u32, WorldPos)>,
    }
    // InteriorBake has `steps`, `cache_hits` and `mismatches`, as CellBake has.
    impl CellBaker<'_> {
        pub fn bake_interior<B>(&self, manifest: &WorldManifest<B>, interior: InteriorId,
                                settings: &CellBakeSettings) -> Result<InteriorBake, BakeError>;
        pub fn bake_interiors<B>(&self, manifest: &WorldManifest<B>, settings: &CellBakeSettings)
            -> Result<Vec<InteriorBake>, BakeError>;  // every interior, by id
    }

    // euc_lighting_bake::cell_payloads
    pub struct InteriorPayload { pub interior: InteriorId, pub record: PayloadRecord, pub bytes: Vec<u8> }
    /// `baked_lighting/interior/<id>`, and `/<key>` for a key's.
    pub fn interior_baked_lighting_asset(world: AssetId, interior: InteriorId) -> AssetId;
    pub fn interior_baked_lighting_key_asset(world: AssetId, interior: InteriorId, key: usize) -> AssetId;
    /// An index without probes and a payload a key; nothing for an interior without lightmaps.
    pub fn baked_interior_payloads(world: AssetId, bake: &InteriorBake, keys: &[Vec3])
        -> Result<Vec<InteriorPayload>, BakeError>;

    // euc_lighting_bake::command: LightBakeReport gains `pub interiors: Vec<InteriorBake>`.

    // euc_world_render
    impl WorldStatics {
        pub fn interior_instance(&self, interior: InteriorId, index: u32) -> Option<(InstanceId, u64)>;
    }
    pub fn interior_receiver_key(interior: InteriorId, instance: u32) -> u64; // bits 63 and 62 set
    impl WorldBakedLighting {
        pub fn interior_loaded_keys(&self, interior: InteriorId) -> Option<Vec<bool>>;
        pub fn interior_reading_keys(&self, interior: InteriorId) -> Vec<usize>;
        pub fn interior_atlas(&self, interior: InteriorId) -> Option<LightmapId>;
    }
    // BakedLightingCounters gains `live_interiors: u32`; `live_cells` stays cells only, and `staged`,
    // the key counts and `receivers` count both.

Match the signatures beside them where these differ in detail.

**Steps.**
1. `gather`: its `own_cell` becomes "nothing, a cell or an interior". Cells first, as now, plus a cell that
   hosts an interior meeting the reach; then the interiors that meet it, by id, `static_meshes` only.
   A `static_lighting` payload on one of them is `BakeError::BadScene`: "interior {id}: its static
   lights belong in its host cell {host}'s `static_lighting` payload".
2. `cell_scene`: the height range and the spacing rule of D3.
3. `interior_scene`, `bake_interior`, `bake_interiors`. One `LightmapBaker` step a key, as `bake_cell` runs
   it; no probes, no captures. The channel lights are the scene's first four points. Share the code with
   `bake_cell`; do not copy it.
4. Payloads. Share the index and key building with `baked_cell_payloads`.
5. The command. With no `--cell` it bakes every leaf cell, then every interior; with `--cell`, the
   interiors whose bounds overlap a listed cell's footprint on x and z. `--out` writes
   `interior-<id>.<key>.lightmap`; `--payloads` writes `.mblc` and `.mblk` files. The report has one line
   an interior with a lightmap, and its steps are in the totals. A world without interiors prints what
   it prints today. `light_bake` returns `interiors` beside `cells`, only when there are any.
6. `WorldBakedLighting`: its staged and live maps take one private key type, a cell or an interior with its
   host, cells first so that they get the read budget first. An interior finds its key records through
   `find_interior` and `interior_payloads`, asks for them as `PayloadRequest { cell: host, .. }`, places no
   page, and finds its instances with `interior_instance`. Everything else is the code cells use.
7. `BakedLightingKind`: `supports_interiors` is true, with the four interior hooks. `on_interior_loaded`
   refuses an index with probes (D6).
8. Docs, then the gate.

**Tests.** The test room is 6 m square and 4 m high in a 16 m leaf, of six 0.25 m slabs that overlap at the
edges, with a portal so that the manifest accepts it. At 2 m spacing the leaf's probes stand on odd
metres, so some are in the middle of it.

`euc_lighting_bake/tests/cell_bake.rs` (no device):
- `a_cells_scene_holds_the_rooms_in_its_reach`: the room's slabs as an interior, and the same slabs as base
  content of the host, give the cell the same set of triangles and materials, compared as sorted bits.
  A cell beyond the margin has the same scene bytes with the interior and without.
- `probes_in_a_sealed_room_see_no_sky`: sun and sky on, no lamp. The first SH coefficient of the probe in
  the middle of the room is at most 0.5% of the same probe's with the slabs left out (the lighting
  spec's "Leaking" row).
- `a_basement_gets_probes`: a room from -6 m to -2 m under a cell whose content is 0 to 3 m. The grid's
  lowest layer is at -6 m plus half its spacing, and its layers are the bounds divided by the spacing
  as `probe_grid` rounds them. Without the room the grid is what it was.
- `a_rooms_receivers_are_its_own`: the lightmapped slab inside is the interior's receiver and not the
  host's; the other slabs are its casters; the host's receivers are unchanged.
- `a_rooms_lightmap_holds_its_lamps_light`: every surface black, a 4 m lightmapped floor at 4 texels a
  metre, and one lamp 3 m above its middle, listed in the host's payload. The decoded texel nearest the
  lamp's foot is its candela / 3² within 6%: 5% is LGT-20's bound on one BC6H texel, and the light
  varies by under 1% across the texel. With no lamp and the sun on, every decoded texel is at most 0.5%
  of what open ground gets, worked out from the key (the sun's lux times its cosine plus pi times the
  sky's radiance).
- `an_edit_in_a_room_retraces_the_room_and_its_neighbourhood`: after a crate in the room moves, every step
  of a cell beyond the margin and of a second, distant room comes from the cache; the room's and its
  host's do not.
- `a_rooms_bake_is_the_same_bytes_on_any_worker_count` (1 and 4), its payloads included;
  `a_room_without_lightmap_uvs_bakes_nothing`; `lights_on_an_interior_are_refused`, whose message names the
  interior and the host.
- Every existing test in the file passes unedited.

`tests/light_command.rs`: a folder with one room. The second run reads every step from the cache and writes
the same files; `--cell` bakes the room with its cell and not with another; the payload files are there;
the tool gives the command's bytes and lists the interior.

`euc_world_render/tests/baked_lighting.rs` (lavapipe), a world of its own with a room:
- `a_rooms_atlas_comes_and_goes_with_it`: nothing of the room is placed before it is `Active`; then its atlas
  holds exactly the keys the sun's pair names, and only those were asked for. When the room goes, its
  atlas and its receivers go, and the host's atlas id, loaded keys and page count are what they were.
- `a_room_that_leaves_mid_read_cancels_its_reads`: `read_cancelled` rises by the reads in flight, nothing of
  the room is left, and coming back loads it.
- `a_streamed_room_draws_what_a_placed_one_draws`: the same room with its atlas and receivers placed by hand
  through `LightingHandle` gives a bit-identical HDR frame. Control: with no receivers the frame differs.
  Give the rig the slab's real mesh and UVs, as `euc_lighting_bake/tests/runtime.rs` uploads it.
- `an_interiors_index_with_probes_is_refused`: the interior fails and its host stays `Active`.
- Unit: cells' and interiors' receiver keys differ in bit 62, bit 63 is set in both, and 1,000 instances of
  two of each are all different.

**Settings.** None. Rooms bake with `r.gi.bake_*` and `r.gi.lightmap_*`, and read within
`r.gi.stream_key_reads`.

**Goldens.** None added or re-blessed. If one moves, this package has a bug.

**Done when.** `cargo test -p euc_lighting_bake -p euc_world_render`, the first also with
`--features tools`; the `euc_engine_mcp` and surface contract tests; `xtask check-deps`, `check-server`,
`check-settings`, `check-plan`; `xtask ci`. Status `review`.

**Review.**
- No cook step's version or bytes changed, and `MBLC` and `MBLK` stay version 1.
- A world without interiors builds the scenes it built, so its bakes stay cached.
- `gather`, the payload builder and the streamer each have one code path for cells and interiors.
- Provisional on WPART-41 (`review`).

**Still open:**
- Within one probe spacing of an outside wall, what is lit by probes (characters, meshes without lightmap
  UVs, fog) still takes daylight from outside: LGT-67.
- A world the two commands cook gets none of this until LGT-66.
- Moving a chair retraces the probes of every cell within the margin, and their lightmaps, not the room's
  alone, because they share the light.
- A room hosted above the leaf level gets probes only from leaf cells the manifest lists (LGT-22's limit).
- A moving door's opening is baked open.
- Real-GPU run and real content: VER-23.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) ("Interiors and portals");
[lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback").

## Changes elsewhere

**LGT-66** goes from S to M. Its scope becomes: "Filed by `reviews/terr43-ruling.md`, widened by
`reviews/p5/wpart46-ruling.md`. A folder `eucalyptus-cook world hlod --out` wrote can be baked by
`eucalyptus-cook light bake` and streamed. Four things stop it: the manifest's name (`<world>.manifest`
against `manifest.mwm`); leaf cells get no height range, since only proxies' cells call
`include_height`, so a bake there has one layer of probes; the cooked meshes the bake reads are not
written; and nothing lists the baked payloads in the manifest (follow `eucalyptus-cook terrain shelter`,
TERR-43). A test cooks a world with a room by command, bakes it by command and streams it." Do it straight
after WPART-46.

**LGT-67** is new, after LGT-66 in the lighting build spec. Take the next free number if 67 is used:

### LGT-67 A room's own probes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-46, LGT-37 | todo |

**Scope.** Outline, filed by `reviews/p5/wpart46-ruling.md`; expand before starting. A probe read blends the
probes round a point with no test for the wall between them, so in a room, near an outside wall,
characters, props and fog take daylight. An interior bakes a probe volume over its bounds, in the
`baked_lighting` index and keys it already streams, and it takes a page of the probe buffer. The page
table's entry has three unused words: they name the rooms over that leaf cell, and `page_at`,
`fwd_page_at` and the CPU twin give a room's page to a point inside its box, the smallest room first.
Room pages do not blend with their neighbours. To settle when expanding: how light steps at an open
door, the most rooms a read may test, and the finest spacing in a room. Gate: in a sealed room at noon,
a probe-lit surface anywhere in it is at most 0.5% of the exterior's luminance ("Leaking"), under the
baked method. Every pipeline that includes these functions is compiled again; no layout changes.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback", Testing: Leaking).

## Must not

Edit a shader, the probe pages, `euc_world`, the manifest, the `MSTM`, `MBLC`, `MBLK` or `MSLG` formats, or
a cook step's version; add a setting; give an interior probes or captures of its own; add portal culling;
change LGT-66's commands here; mark an Open section Decided.
