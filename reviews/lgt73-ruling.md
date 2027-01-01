# LGT-73, a lamp without a shadow map stops at walls: ruling (2026-12-31)

From the Decision Maker, delegated by the project owner. Read, at `a942154d` in `/home/claude/pop31`: LGT-72's
figures, the outline, `probe_pages.rs`, `lightmap_pass.rs`, `lights.rs`, the resolve and the lighting volume's shader,
the forward shaders, and `gather` in the bake. Nothing of the engine was built or run. What is said of the code is
found by reading.

## In short

A lamp that has no shadow map in a view is stopped in three steps, each for what the one before cannot do:

1. **The baked channel counts for it,** under every shadow method. The probes already know where the lamp is seen.
2. **Without a channel, the room decides.** A listed lamp then lights only what is in its own room, or outside if it
   hangs outside.
3. **The bake gives the channels to the right lamps:** those of the place first, then those that can give it most
   light. Today the brightest come first, wherever they hang.

A lamp with a map is drawn as today. No setting, no format change.

## What I found

- **The views are no problem.** The pages are written once a frame and the maps are given out per view. But the shader
  can ask `shadow_slots`, which belongs to the view, whether a lamp has a map. So the page says "only for a lamp
  without a map", and each view answers for itself.
- **A free bit.** A channel's code is the light's slot plus one. The top bit is free, but the sun's code is
  `u32::MAX`, so the sun must be looked for first.
- **Four channels are few.** With a sun in the bake three are left for lamps. In a house of ten equal lamps each
  room's three are picked by brightness and, among equals, by the bits of their position. A room's own lamp can be
  left out. So step 1 alone would not close the leak.
- **A page without a channel for a light sees it whole.** That is right for the sun and wrong for a lamp next door.
- **A point light has unused numbers.** `dir_kind.xyz` holds a direction that no point light needs. A page's header
  has 31 free bits beside its flag.
- **Lightmapped pixels** read the probes' channels only if they have no lightmap. Under the other shadow methods their
  own mask is not read either, so they leak too.
- **Translucent surfaces take local lights without any shadow,** with a map or without. That is older than this and
  stays out.

## Decisions

| | Decision | Why |
|---|---|---|
| D1 | A channel names every shadowed lamp it holds. Where the maps leave baked casters out the code is as today; else it has the top bit, `CHANNEL_UNMAPPED`, and counts only where the lamp has no map in the view | Nothing is shadowed twice, and `baked` draws as today |
| D2 | It holds under every `r.shadow.method`, also with `r.shadow.max_local_lights` at 0 | A low tier has one map, and needs it most |
| D3 | A lamp has a place: not known, outside, or a room. `WorldLamps` gives it; a light that a game sets by hand has none and shines as today | Only the world knows. No game's picture changes by itself |
| D4 | A listed lamp without a map and without a channel in the pixel's page lights only its own place. In the metre behind an opening both sides' answers are blended, as the light is | A wall counts for more than a faint fifth lamp. Many lamps in one hall all shine, since they are in one place |
| D5 | The bake orders point lamps by place first, then by candela over the squared distance to the volume's box, at least 1 m | A room's own lamps and its near neighbours. No ray is needed, so it costs nothing |
| D6 | A light with `casts_shadows` off has no place and no such channel | The game said so |
| D7 | No fade when a lamp gains or loses its map | Its shadow goes from sharp to soft; the light on open floor stays. Look at it in the measurement before building more |
| D8 | Translucent surfaces and particles keep today's local lights | A package of its own, if a game shows the need |

## For the build spec

The outline of LGT-73 is replaced by this.

```markdown
### LGT-73 A lamp without a shadow map stops at walls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-72 | todo |

**Goal.** A static lamp of the world file does not shine through walls when it has no shadow map, on any tier and
under any shadow method. Ruling: `reviews/lgt73-ruling.md`.

**Read first.** The ruling. LGT-23, LGT-37, LGT-67 and LGT-69 in this file.
`euc_lighting/src/{lightmap_pass,probe_pages,lights}.rs`; `probe_shadow`, `paged_visibility`, `lightmap_mask` and the
local lights' loop in `shaders.rs`; `gather` in `euc_lighting_bake/src/cell.rs`; `paper_rig` in
`euc_world_render/tests/baked_lighting.rs`.

**Change.**

| File | What |
|---|---|
| `euc_lighting/src/components.rs` | `LightPlace`; `LightDesc::place`, `with_place` |
| `euc_lighting/src/lights.rs` | A point light's place in `dir_kind.x` |
| `euc_lighting/src/lightmap_pass.rs` | `probe_lights` names lamps with `CHANNEL_UNMAPPED` |
| `euc_lighting/src/probe_pages.rs` | A page's place in its header; the CPU twin |
| `euc_lighting/src/feature.rs` | Which lamps may be named; when the probes' shadows are read |
| `euc_lighting/src/shaders.rs` | The rule, in the resolve and in the lighting volume |
| `euc_renderer/src/{forward_light,shaders}.rs` | The header's layout; the twins' text |
| `euc_lighting_bake/src/cell.rs` | The order of the lamps |
| `euc_world_render/src/lamps.rs` | Each lamp's place |

**API.**

    // euc_lighting
    /// Where a light hangs. One whose place is known and that has no shadow map in a view lights only
    /// its own place, but for what the baked probes know of it.
    #[derive(Default)]
    pub enum LightPlace {
        #[default]
        Unknown,
        Outside,
        /// The key of `LightingHandle::set_probe_room`.
        Room(u64),
    }
    impl LightDesc {
        pub fn with_place(self, place: LightPlace) -> Self;
    }
    // euc_renderer::forward_light
    /// A place as a number below 2^24: 0 not known, 1 outside, else a room's.
    pub fn place_number(room: Option<u64>) -> u32;

**Steps.**

1. **Channels.** `probe_lights` gets the slots of this frame's shadowed lamps (`shadow_candidates`). A point channel's
   code is the slot plus one where `masked` holds the light, as today; the same with `CHANNEL_UNMAPPED` (the top bit)
   where it does not and the lamp casts shadows; else 0. The sun's channel does not change, and its code, all bits
   set, is looked for before the bit. Pages and the flat volume alike. `FLAG_PROBE_SHADOW` is set when any code is
   there and no longer asks for `r.shadow.method` `baked`. The forward sun still asks for the sun's code alone.
2. **Places.** `GpuLight::pack` writes the place's number to a point light's `dir_kind.x`, or 0 if it casts no shadow.
   First look for every reader of a point light's direction, in the shaders and on the CPU; if there is one, say so
   and take another free number. `page_header` writes the page's place to bits 8 to 31 of the flags word, 1 for a
   cell's page. The number of a room is a mix of its key, folded to 2 and up. `WorldLamps` gives `Room` with the
   interior's id, or `Outside`.
3. **The shader.** One function decides for a local light, and the resolve and the lighting volume both call it in
   place of `lightmap_mask`:
   - a channel with the light's plain code: its mask;
   - else, if the light has a map in this view: 1;
   - else a channel with its code and the bit: its mask;
   - else, for a light with a place and where probes are paged: 1 if the pixel's page has that place and 0 if not,
     blended by `own.w` with the other side's page; 1 where there is no page.
   Before the channels are read, a code with the bit is set to 0 if the light has a map or the point is beyond its
   range. So the read costs only where it is needed. It stays one call in one loop, written into an array (LGT-65,
   LGT-69).
4. **A page without the channel.** In `pages_visibility` the value for a page without a channel for the code is
   `channel_missing(page, code)`: the place's answer for a code with the bit, else 1. The forward shaders ask only for
   the sun, so theirs gives 1, and the text of the two stays one.
5. **Lightmapped pixels.** They read the probes' channels when they have no lightmap, or when `FLAG_LIGHTMAP_SHADOW`
   is off.
6. **The bake.** `gather` sorts the points by: the owner's own lamps first (`room_of` gives the owning room, or no
   room for a cell's own); then candela over the squared distance to the owner's box, at least 1 m; then position and
   source as today. A capture's scene keeps today's order. No step version changes: a scene whose order changes has
   another key by itself.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `lightmap_pass.rs`: codes for a masked lamp, an unmasked one, one without shadows, the sun | Step 1 | The bit on a masked lamp; the sun taken for a lamp with the bit |
| `lights.rs`, `probe_pages.rs`: place numbers of 10,000 rooms from 2 up and below 2^24; the header keeps the seam's bit | Step 2 | A shift by one |
| The CPU twin against the shader on the paged layout: a listed lamp, an unlisted one, in its room, next door, outside, at a door half open | Steps 3, 4 | 1 for a missing channel |
| `the_shaders_choose_a_room_alike` | The twins' text | |
| `a_rooms_own_lamps_come_first` in `cell_bake.rs`: five bright lamps next door and a dim one in the room; a street lamp far off and a dimmer one near by, for a cell | Step 6 | Today's order |
| A cell without rooms and with its lamps inside: the same scene bytes as before | Step 6 | |
| `a_lamp_with_a_map_is_as_before`: LGT-72's lit cell with 4 maps, `cascaded` and `baked`, byte for byte against the lamp with its place not known | Steps 1, 3 | The bit read although there is a map |
| `a_lamp_without_a_map_stops_at_the_wall`, the gate | See below | Each of steps 1, 3 and 4 left out |

**The gate.** `paper_rig` with two rooms, `r.shadow.max_local_lights` 0, under `baked` and `cascaded`:
- The dark room's far wall is at most 0.01 nits (0.517 today).
- The lit room's far wall is within 3 % of what it has with 4 maps.
- The floor in the table's shadow is darker than the open floor beside it.

Then a row of six rooms, five with a lamp and the last one dark, with lumens that grow with the distance from the dark
room: the dark room is at most 0.01 nits too, with a new bake and with one in the old order. If a line is not reached,
send the figures and do not move it yourself.

**Measure, and send the figures.**
- `measure_probe_pages`, with no lamp and with lamps that all have maps: at most 3 % over LGT-72 on lavapipe and 5 %
  on SwiftShader. Then 8 lamps without a map in one room.
- `xtask web-3d` before the pull request: it settles, and the picture is as on main.
- Pictures: the gate's room with 0 and 4 maps; and an open door between a lit and a dark room with 0 and 4 maps, seen
  from the dark side.

**Settings, goldens, formats.** No setting. The probe files do not change. The four pins of the forward materials move
with the twins' text. A golden that moves is sent for a look and not recorded.

**The rest.** `FORWARD_PROBES`' and `GpuLight`'s layouts in their comments. The lighting spec: **Built**, and the
limit of LGT-72 becomes the ones below. The guide: "The others shine through walls (until LGT-73)" becomes "The others
are stopped by the baked probes, with a soft shadow, and by the walls of their room". Say there too that a world must
be baked for it, and that a lamp the game sets itself can be given a place. `progress.md`.

**Limits to write down.**
- Without a map a lamp's shadow is as coarse as the probes, and moving things cast none.
- A listed lamp beyond the page's three or four channels lights only its own room, not through a window.
- Glass, particles and other translucent things take every lamp unshadowed.
- Without baked probes nothing stops a lamp that has no map.
- A light that the game sets shines as before, unless it is given a place.

**Not in it.** More maps. A fade between map and probe. Spot lights and area lights. Local shadows on translucent
surfaces.

**If it grows past an M:** steps 1 to 5 land first, with the row of rooms only in the old order; step 6 follows under
the same number.

**Done when.** The tests and the gate pass, with each control tried by hand; the tests of `euc_lighting`,
`euc_lighting_bake` (with `tools`), `euc_renderer`, `euc_materials`, `euc_env_render`, `euc_vfx` and
`euc_world_render`; the Windows shader check of LGT-65 if it can run; `doc_freshness`; the `xtask` checks; and the
merge check.

**Review.** The figures, the four pictures, and what the doorway looks like.
```

## Notes

- N1. A place is a 24 bit number made from the room's key. Two rooms with one number would share their lamps. With 100
  rooms loaded the chance is about 1 in 3,000, and the harm is today's leak.
- N2. A bake made before this keeps working. Its channels may name the wrong lamps, and D4 then does the work. Baking
  again gives softer and truer edges.
- N3. If a lamp's light should fall from a dark room's window onto the street, its map or its channel does it. The
  fifth lamp's does not. I accept that.

## Not checked

Nothing was built, drawn or timed. That no code reads a point light's direction was looked for only by name; step 2
checks it. The chance in N1 is a sum. How the blend looks in a doorway with a bright lamp on one side was not worked
out; the gate has a picture of it.
