# POP-24 closed, and LGT-67 next: ruling (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: POP-24's figures as sent, the outlines of LGT-67,
LGT-68, NAV-33 and NAV-34, `reviews/p5/wpart46-ruling.md`, WPART-46's and LGT-37's Built, `probe_pages.rs`, the paged
reads in `euc_lighting/src/shaders.rs`, `euc_renderer/src/shaders.rs` and `forward_light.rs`, `cell.rs`,
`cell_payloads.rs`, `command.rs` and `euc_world_render/src/baked_lighting.rs`. Nothing was built or run.

**Ruling: POP-24 closes as "measured, nothing changed". No chunk skip. LGT-67, a room's own probes, comes next; its
text is below. LGT-67 needs no answer from a person: no format, setting, crate or golden changes.**

## POP-24

- **The mean is what the target is about**, and it holds with room: 0.222 to 0.233 ms against my 0.25, and
  `bench_traffic_density` 0.245 against 0.5. No part but the flow is over 0.05 ms.
- **The worst tick misses my line of 1 ms by 4 and 7 % with the best of five, and meets it with 15.** So the line lies
  in the noise of the machine. I set it to find a hitch, and 1 ms once in half a second is none. I waive it; write
  that down beside both figures.
- **The chunk skip would take 0.08 ms from one tick in 30**, 0.003 ms in the mean, for a new public function in
  `euc_nav`. Not worth it at this size.
- **Later is not chosen either**: cars made a tick later change every town.

Put under "Built": the table with 15 runs, the two worst ticks with five, the three runs of the bench, and this limit:
"Looking for places goes over all lanes, about 0.09 ms of such a tick at 14,784 lanes, and grows with the town. Skip
far lanes by their chunks once a town has more than about 50,000 loaded lanes, or once `bench_traffic_density` is over
0.4 ms." No package for it. Status `review`.

## Why LGT-67

| Package | Why, or why not now |
|---|---|
| **LGT-67** | In every baked world with rooms, characters and props by an outside wall glow with daylight. Seen by everybody, and there is no way round it for a game |
| LGT-68 | Next after it, I think. There is a way by hand |
| NAV-33 | Small, found by reading, and seen only by crowds with paths of their own over mud. Good to fill a gap |
| NAV-34, NAV-32 | An island that no path reaches, and presses at doors: neither stops a game |
| GAME-64 | For agents that test games. It waits for another gameplay package |

## LGT-67: what I found

- **Three room words are too few.** The outline would name rooms in the three unused words of a leaf cell's entry. A
  leaf cell is 128 m wide by default, and with rooms active from 15 m off a block of flats has more than three. The
  words name a **list** instead.
- **A room page needs no new read.** A page's header says whether it blends with its neighbours. A room's page does
  not have that flag, so all that follows the choice of the page stays as it is. The change in the shaders is one
  function and three calls.
- **A buried probe would let the sky in.** Where no probe near a point is valid, a read gives nothing and the caller
  takes the **sky**. In a room that is the leak again, and at full strength. So the bake fills each buried probe from
  the nearest valid one of the room.
- **A face on the edge of the box is on both sides.** The outside of an outer wall may lie on the room's bounds, and
  so may the inside, as the author chose. The position alone cannot tell them apart; the normal can.

| Decision | |
|---|---|
| D1 | A leaf cell's table entry keeps its page in `x`; `y` is the entry index of its list of rooms and `z` their number, 0 for none. A room in a list is two entries: its box's low corner and its page's bits; its high corner and 0. Corners are relative to the table's corner |
| D2 | A list has at most **16** rooms, the smallest box first, then by id. What is over that is left out, reads the leaf's probes as today, and is counted in `ProbePageStats` |
| D3 | A point is in a room if it is in the box drawn in by 5 cm, or if the point 10 cm along its surface's normal is in the box. A read without a normal (fog, the lighting volume, particles) uses the first test only |
| D4 | A room's page never blends with another. **At an open door the light steps**: hard, and measured. Both sides are baked with the opening open, so the two are near each other there. If the step on the floor of the test's doorway is over 25 %, send me the figure and the picture; a blend at openings is then a package of its own |
| D5 | A room's grid: its bounds, no layer above; the probes centred, so that all are inside and none is more than half a spacing from a wall. It begins at half of `r.gi.bake_probe_min_spacing_m` (1 m by default) and doubles until it has at most 4,096 probes. No setting |
| D6 | A room whose probes are all buried gets none, and reads its leaf's |
| D7 | Bounds are to reach no farther than the outer face of the room's walls. It is a rule for authors, in the guide; nothing checks it |

## For the build spec: LGT-67

```markdown
### LGT-67 A room's own probes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-46, LGT-37 | todo |

**Goal.** What is lit by probes in a room takes its light from probes in that room, so no daylight comes through its
walls: characters, props without lightmap UVs, reflections that fall back to probes, particles and fog. Outside of rooms
every read is what it was, to the bit.

**Read first.** `reviews/lgt67-ruling.md` (this ruling, under that name); `reviews/p5/wpart46-ruling.md`.
`euc_lighting/src/probe_pages.rs`; `page_at` to `probe_shadow_lights` in `euc_lighting/src/shaders.rs` and their twins
in `euc_renderer` (`fwd_page_at` in `src/shaders.rs`, `twin` in `src/forward_light.rs`); `probe_grid`,
`interior_scene` and `bake_interior` in `euc_lighting_bake/src/cell.rs`; `euc_world_render/src/baked_lighting.rs`.

**Change.**

| File | What |
|---|---|
| `euc_renderer/src/forward_light.rs`, `src/shaders.rs` | The layout's text, the room list, `fwd_own_page`, the twin |
| `euc_lighting/src/shaders.rs` | `own_page`, the same as `fwd_own_page` |
| `euc_lighting/src/probe_pages.rs`, `src/feature.rs` | Rooms beside cells: placing, keys, pages, lists, stats |
| `euc_lighting_bake/src/cell.rs`, `cell_payloads.rs`, `command.rs` | A room's grid, its bake, the filling, payloads, report |
| `euc_world_render/src/baked_lighting.rs` | Places a room's probes; no longer refuses them |
| Specs, `docs/guide/lighting-3d.md`, `progress.md` | Below |

**API.**

    // euc_lighting
    pub struct ProbeRoomDesc {
        pub bounds_min: WorldPos,
        pub bounds_max: WorldPos,
        pub keys: Vec<Vec3>,
        pub points: Vec<LightKey>,
    }
    impl LightingHandle {
        pub fn set_probe_room(&self, room: u64, desc: ProbeRoomDesc) -> Result<(), LightingError>;
        pub fn set_probe_room_key(&self, room: u64, key: usize, volume: Option<ProbeVolume>)
            -> Result<(), LightingError>;
        pub fn remove_probe_room(&self, room: u64);
    }
    // ProbePageStats gains `rooms` and `rooms_left_out`.
    // PagedProbes gains `build_with_rooms(cells, rooms, seams)`; `build` is that without rooms.

    // euc_renderer::forward_light
    pub const PROBE_ROOMS_PER_CELL: u32 = 16;
    // twin: `probe_sh_at(view, probes, p, normal)` and `paged_visibility_at(..)`; those of today are they
    // with no normal.

    // euc_lighting_bake
    // InteriorBake gains `probes: Vec<ProbeBakeCook>`, one a key.

Rooms and cells share one map of places inside, keyed by a private type that keeps their numbers apart, and one code
path for keys, blends and pages.

**Steps.**

1. **The twin and the layout.** `own_page(q, normal)`: the leaf cell's entry; then its rooms in order, the first that
   holds the point by D3; else the leaf's own page. A cell may have rooms and no page. `paged_sh`, `paged_visibility`
   and `probe_shadow_lights` begin with it. The neighbours of a seam are still found by `page_at`, which knows no
   rooms.
2. **The shaders**, both, term for term as the twin. The normal comes by one private variable of the shader, zero at
   the start and set where a surface's normal is known, before the first read; so no signature changes. In the resolve
   that is after the G-buffer's normal is read, in forward passes where `fwd_direct` and the ambient reads get theirs.
3. **The pages.** The lists stand behind the table, in the room kept for it at the buffer's head; the room doubles and
   the pages pack again when it is outgrown, as today. Lists are written again when a room or page comes, goes or
   moves. A room is in the list of each leaf cell that its box touches seen from above. The table covers cells only:
   without a cell that has probes there is no table, and rooms wait.
4. **The grid of a room**, D5. For an extent `L` and a spacing `s`: `n = ceil(L / s)`, at least 1, and the first probe
   at `(L - (n - 1) s) / 2`.
5. **The bake.** `bake_interior` bakes probes a key as `bake_cell` does, over `interior_scene`, whose scene does not
   change. Then the filling, after the cached step, so that no step's version changes: each buried probe takes the
   coefficients and shadow channels of the nearest one that was valid, ties to the lower index, and counts as valid.
   Every key fills from the same probes.
6. **Payloads and command.** `baked_interior_payloads` writes an index when there are probes or lightmaps. `--out`
   writes the volume as it does for a cell. The report's line has the probes. A world without interiors writes what it
   wrote.
7. **Streaming.** `Place::Interior` places its probes with the bounds from the manifest, under the interior's id. The
   refusal and its test go. A payload without probes, from before, still loads and reads the leaf's.
8. **Measure**, then the texts.

**Tests.** The room is WPART-46's: 6 m square, 4 m high, six slabs of 0.25 m, bounds at their outer faces.

| Test | Shows | By hand, must fail |
|---|---|---|
| `forward_light.rs`, unit: `a_room_is_read_before_its_cell` | In the room its page, outside the leaf's; two nested rooms, the smaller; two that touch, each its own; a room over two leaf cells in both; a cell with rooms and no page | Largest first |
| Same: `a_wall_has_two_sides` | A box with a face in the plane x = 0. A point on it with its normal inwards reads the room, with it outwards the leaf, also 1 mm to either side. The same with the face on the inside of a wall 0.25 m thick: the wall's outside reads the leaf | Leave the normal out |
| `probe_pages.rs`: `the_paged_reader_matches_its_twin`, with three rooms added | GPU and twin, with normals and without, coefficients and visibility | The box not drawn in, in one shader |
| Same: `without_rooms_nothing_changes` | The buffer of `build` and the results are those from before, bit for bit | |
| Same: `rooms_come_go_and_blend` | Added, removed, placed again, the list outgrown; two keys blend at the page; the 17th room is left out and counted, and comes in when another goes | A stale list after a repack |
| `cell_bake.rs`: `a_rooms_probes_are_all_in_it` | Rooms of 0.5 to 40 m a side: the grid by step 4, each probe inside, at most half a spacing from a wall, at most 4,096 | |
| Same: `a_sealed_rooms_probes_are_dark` | Sun and sky at noon, no lamp: every probe of the room at most 0.5% of one in the open. With a crate of 2 m over some: filled, valid, and as dark | Do not fill |
| Same: `a_lamp_in_the_room_is_in_its_probes` | Lit by the panel in it; the leaf's payload is what it was | |
| Same: worker counts 1 and 4; a second run is all from the cache | The same bytes | |
| `euc_world_render/tests/baked_lighting.rs`: `a_sealed_room_is_dark_at_noon` | The gate, below | Take the room's page out |
| Same: `a_rooms_probes_come_and_go_with_it` | Placed when `Active`, only the keys of the sun's pair read, gone with it, the host's page count as before. An index without probes still loads | |

**The gate.** Lavapipe, baked method, sun and sky at noon, no lamp in the room. A white slab without lightmap UVs, 0.3
m high, along each of the four walls and 5 cm from it, and one in the middle: every pixel of them, drawn deferred and
drawn forward, is at most 0.5% of the mean of the same slab outside in the sun. On the outer faces of the walls the
picture is the one without the room's page, bit for bit.

**Printed, no gate.** The same room with a door of 1 by 2 m open to the outside: the light on the floor along a line
through the door, from 1 m inside to 1 m outside, and the step at the box's edge. Over 25%: send me the figure and the
picture.

**Bench.** No entry. `measure_probe_pages`, medians of 5 runs in turn: paged with no rooms at most 5% over the commit
before; with 1, 4 and 16 rooms over the cell printed. With 16 more than 25% over none: send the figures. Printed too:
the seconds a room's bake takes, and the bytes of its page.

**Settings, goldens, formats.** None. `MBLC` and `MBLK` stay version 1, no cook step's version changes, no golden
moves. If one does, this package has a bug. Every pipeline that includes these functions compiles again; the test that
holds the shaders to Windows' compiler (LGT-65) runs.

**The rest.** *Module spec*: "Baked fallback", and the status line of "Leaking" under the baked method. *WPART-46*:
strike the first of its open points. *Guide*: rooms get probes of their own from `light bake`; bounds reach to the
outer face of the walls and no farther (D7); a flat of several rooms is one interior, and light still passes between
them.

**Limits to write down.** Light steps at an open door. Within one interior, probes still see through its inner walls.
Leaf probes that stand in a room still darken what is outside, close to its wall. A cell of the fog or of the lighting
volume that reaches through a wall mixes both sides. A moving door is baked open. More than 16 rooms over one leaf cell:
the largest read the leaf's probes.

**Not in it.** A blend at doors. Captures of a room's own. Probes that know the walls between them. Leaf probes left out
in rooms. A new setting.

**If it grows past an M.** Steps 1 to 3 with their tests are one commit, and are of use alone. Steps 4 to 7 go to a
package of their own.

**Done when.** The tests pass and the changes by hand fail as told; the gate holds deferred and forward; the reads
without rooms are those from before; the bench is as said; the usual gate passes.

**Review.** The Decision Maker, with the gate's figures, the bench, the step at the door, and three pictures: the room
at noon before and after, and the door.
```

## Order

1. PR 1217's check comes first; start nothing beside it that takes the machine.
2. The PR after it: NAV-30, TERR-45, POP-33, POP-24's table.
3. LGT-67. Send me the figures after step 3 if the bench without rooms is over 5 %; otherwise go on to the end.
4. Then LGT-68; ask me for its text. NAV-33 fills any gap before it.

## Not checked

- That 16 rooms are enough, and what they cost: the bench says. 25 % is my guess at what is acceptable.
- How large the step at a door is. That it is small is reasoned, not seen.
- That private shader variables pass every compiler the engine uses. If one refuses them, give the normal by argument.
- What becomes of a room hosted above the leaf level whose leaf cells have no probes: by the text it reads the sky, as
  today.
