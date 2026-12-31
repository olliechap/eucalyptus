# LGT-72, a world's lamps light it at run time: ruling (2026-12-31)

From the Decision Maker, delegated by the project owner. Read, at `600ea3c5` in `/home/claude/pop31`: the outline,
LGT-68 and its review, `euc_world_render`, `euc_world`'s payload and room code, the cook's `lights.rs`, the light and
shadow code of `euc_lighting`, the resolve, and the tracer. Nothing of the engine was built or run. What is said of
the code is found by reading.

## In short

- **LGT-70 goes alone, first. LGT-72 is a pull request of its own after it.**
- A new `WorldLamps` in `euc_world_render` sets the direct light of each listed **point** lamp and takes it away
  again. The game sets no listed lamp by hand any more.
- A rectangle or a disc stays baked whole and is not set. S1 of LGT-68's review holds.
- A lamp in a room shines only while the room is active.
- A game can dim a lamp or put it out. The bounced light in the bake stays, and the guide says so.
- I found one gap that this package does not close: a lamp without a shadow map shines through walls. It is so today
  for lamps set by hand. The package measures it, and LGT-73 is filed for it.

## Which pull request, and when

LGT-70 is done, small, and mends a fault that anyone sees on flat ground. LGT-72 is new work of size M and shares only
`progress.md` and the two lighting documents with it. Waiting would gain nothing. Merge LGT-70 before 18:17 UTC if its
merge check is finished by then, so that the daily full check runs on it, since it changes shaders and hash pins. If
not, wait until the daily check is over; do not run the two side by side. LGT-72 can be written meanwhile, but its
tests wait for the machine.

## What I found

- **A channel's light needs only a key.** `WorldBakedLighting` asks once, when a cell's lighting arrives, which light
  a channel holds, and keeps the key. Lighting looks the key up again each frame. So a key made from the cell and the
  lamp's number is right whether the lamp is set yet or not, and no order between the two has to be kept.
- **The payload is skipped today.** No kind is registered for `static_lighting`, so the partition counts it as unknown
  and goes on.
- **A lamp's room is not in the payload,** but it follows from the cook's rule: the smallest interior that holds the
  lamp.
- **A point lamp has no range.** The bake lets it shine without end; the run time needs an end.
- **`clear_lights` takes every light set by key,** so it would take the world's lamps too.
- **Few lamps get a shadow map.** `r.shadow.max_local_lights` is 1, 2, 4 or 8 by tier. A lamp without one is shadowed
  by nothing, unless a baked channel does it. A channel counts only under `r.shadow.method` `baked`, and only for a
  light that some lightmapped cell or room near by leaves out of the maps. A world made by the commands mostly has no
  lightmaps before LGT-71. There, the visibility of the lamps is in the probes and nobody reads it.
- **An area lamp set at run time as well would count twice** where the probes light a pixel: always under `baked`, in
  part under `screen`. Under `sdf` the screen probes take over near the camera, and there a lamp that is only baked is
  missing. But `sdf` runs as `screen` as long as nothing has registered GI instances, and `WorldStatics` registers
  none. So in a streamed world an area lamp gives its light today.

## Decisions

| | Decision | Why |
|---|---|---|
| D1 | A new type `WorldLamps`, beside `WorldBakedLighting`, and not a part of it | A world without a bake has lamps too. The game chooses to register it, so no game's picture changes by itself |
| D2 | Points only. A rectangle or a disc stays whole in the bake and is not set | The other way needs a change of the tracer and a new bake of every world. It would also put a dozen office panels on the light list of a low tier phone, with one shadow map between them. Baked whole they are right and cost nothing |
| D3 | A lamp in a room is set while that room is active, any other while its cell is | Without the room's walls the lamp would light the street |
| D4 | The room is found by the cook's own rule, moved to `euc_world` and used by both | One rule in one place |
| D5 | The range is where the lamp gives 0.5 lux, at least 1 m and at most 64 m: `sqrt(candela / 0.5)` | 800 lm end at 11.3 m, near the 12 m of LGT-68's test. A lamp of 10,000 lm ends at 40 m |
| D6 | All lamps cast shadows, with contact shadows and normal importance | `r.shadow.max_local_lights` already picks the best for the view. A game's own hero light sets a higher importance |
| D7 | `set_scale` for each lamp: 1 as listed, 0 is out. It is kept while the cell is away, and the range does not move with it | A lamp shot out must stay out when the player comes back. A flicker must not make the edge of the light pulse |
| D8 | What is baked does not follow the scale | A bake per lamp would be a feature of its own. A lamp that a player switches does not belong in the list; the guide says so already |
| D9 | The key: the top bit set, the next one clear, then the mix that receivers use. A game's own keys leave the top bit clear | The rule of the other streamed things |
| D10 | `sync` looks whether each lamp is still in lighting and sets it again if not | `clear_lights` then needs no second call |
| D11 | No setting, no format change, no new crate edge, no shader change, no new bake | |

## For the build spec

The outline of LGT-72 is replaced by this. LGT-73 and LGT-74 go behind it.

```markdown
### LGT-72 A world's lamps light it at run time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-68 | todo |

**Goal.** A game lists its static point lamps once, in the world file. The bake gives their bounced light, and
`WorldLamps` gives the light that falls straight from them, with the right baked shadows, for as long as their cell or
room is there. Ruling: `reviews/lgt72-ruling.md`.

**Read first.** The ruling. `euc_world_render/src/{baked_lighting,streamed_captures}.rs`;
`euc_world/src/static_lighting.rs`; `euc_world_cook/src/lights.rs`; `LightingHandle::set_light` and `LightDesc` in
`euc_lighting`; the rig in `euc_world_render/tests/baked_lighting.rs`.

**Change.**

| File | What |
|---|---|
| `euc_world/src/static_lighting.rs` | `room_of`, the cook's rule |
| `euc_world_cook/src/lights.rs` | `light_cell` uses it |
| `euc_lighting/src/feature.rs` | `LightingHandle::light`; `clear_lights`' comment names the world's lamps |
| `euc_world_render/src/lamps.rs`, new | `WorldLamps`, its payload kind and its counters |
| `euc_world_render/src/baked_lighting.rs` | `mixed` for both files; the example in the head |
| `euc_world_render/src/lib.rs` | The exports, and the wiring in the head |
| `euc_world_render/tests/{lamps,baked_lighting}.rs` | The tests |

**API.**

    // euc_world
    /// The smallest room, by volume, that holds `position`; the lower id among equals.
    pub fn room_of(
        position: WorldPos,
        rooms: impl IntoIterator<Item = (InteriorId, DAabb)>,
    ) -> Option<InteriorId>;

    // euc_lighting
    impl LightingHandle {
        /// The light set under `key`.
        pub fn light(&self, key: u64) -> Option<LightDesc>;
    }

    // euc_world_render
    /// A listed lamp: its place in its cell's `static_lighting` payload.
    pub struct LampId { pub cell: CellId, pub index: u32 }
    pub struct WorldLamp {
        pub id: LampId,
        pub light: StaticLight,
        pub room: Option<InteriorId>,
        /// Its cell, or its room, is active.
        pub live: bool,
        pub scale: f32,
    }
    /// The key lighting has a lamp under.
    pub fn world_lamp_key(id: LampId) -> u64;
    impl WorldLamps {
        pub fn new() -> Self;
        pub fn register<B: AsRef<[u8]>>(&self, partition: &mut WorldPartition<B>) -> Result<(), WorldError>;
        /// Once a tick, after the partition's update.
        pub fn sync<B: AsRef<[u8]>>(&self, partition: &WorldPartition<B>, lighting: &LightingHandle);
        /// The run-time light of a baked shadow channel: what `WorldBakedLighting::sync` asks for.
        pub fn light_key(light: &BakedChannelLight) -> LightKey;
        /// The point lamps of the loaded cells, by id.
        pub fn lamps(&self) -> Vec<WorldLamp>;
        /// The nearest of them within `max_m`.
        pub fn nearest(&self, position: WorldPos, max_m: f32) -> Option<LampId>;
        /// 1 is as listed, 0 is out. Kept while the cell is away. False for a value that is not finite or below 0.
        pub fn set_scale(&self, id: LampId, scale: f32) -> bool;
        pub fn scale(&self, id: LampId) -> f32;
        pub fn counters(&self) -> WorldLampCounters;
    }
    // WorldLampCounters: staged cells, lamps known, lamps set now, and area lamps left to the bake.

**Steps.**

1. **The rule.** `room_of` moves from `light_cell`, which then takes that room's host. The cook's bytes do not change.
   A commit of its own.
2. **The kind.** `static_lighting`, not for servers. It stages the decoded payload on load, drops it on unload, and
   keeps wanted or not, as `BakedLightingKind` does. A data layer's payload is passed over. A payload that does not
   decode fails the cell, as the other kinds do. Captures are ignored. A lamp's `index` counts all lights of the
   payload, area ones too, as `BakedChannelLight::index` does.
3. **Rooms.** When a staged cell is first seen, `sync` finds each lamp's room with `room_of` over the interiors that
   the cell hosts. That gives the cook's answer: a lamp in any room is in that room's host.
4. **Lights.** A lamp is on when its cell is active, its room if any is `CellState::Active`, and its scale is above 0.
   Then it is set under its key as `LightDesc::point` with its colour as it is in the payload, shadows on, and a range
   of `sqrt(cd / 0.5)`, from 1 to 64 m. The range is worked out from the listed lumens. The scale multiplies
   `intensity` alone. A lamp that is off is removed, not set to 0. Only changes are sent, but a lamp that is on and
   that `LightingHandle::light` does not know is set again.
5. **Shadow channels.** `light_key` gives `LightKey::User(world_lamp_key(..))` from the cell and the index alone,
   whether the lamp is on or not. A game with lamps of its own in the bake may still answer for them. Lighting finds
   the light each frame.
6. **The texts,** below.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `room_of` in `euc_world`: a room in a room, two of one size, a point on a wall, none | Step 1 | The larger room |
| `lights_find_their_cells` and the other tests of `lights.rs`, not changed | The cook's bytes stay | |
| `lamps_come_and_go_with_their_cell`: no device, scripted reads; the lights in lighting after load, activate, leave, come back | Steps 2, 4 | Set on load |
| `a_rooms_lamp_waits_for_the_room`: the host is active and the room is not, then both, then the room goes | D3 | The room not asked for |
| `an_area_lamp_is_left_to_the_bake`: a disc between two points; it is not set, it is counted, and the second point has index 2 | D2; the index | Points counted alone |
| `a_lamp_keeps_its_scale`: 0.5, 0, away and back at 0, then 1; the range is the same in all; `nan` and -1 refused | D7 | The scale dropped on unload; the range from the scaled light |
| `lamps_come_back_after_clear_lights` | D10 | No look at lighting |
| `the_range_is_where_half_a_lux_is_left`: 800 lm 11.28 m within 0.01, 1 lm at 1 m, 1,000,000 lm at 64 m | D5 | Lumens for candela |
| `lamp_keys_are_the_streamers_and_differ`, like the receivers' | D9 | |
| `a_world_lamp_draws_what_a_hand_set_one_draws`: the lit cell of the rig, `baked` for light and shadow, once with `WorldLamps`, once with the same `LightDesc` under key 7 and the old closure; the same bytes, for the lamp in either order with the cell's bake | Steps 4, 5 | `light_key` with the index moved by one |
| `a_room_is_lit_by_its_listed_lamp`, the gate | See below | The lamp not synced; an area lamp set too |

**The gate.** LGT-68's room (`measure_a_room_lit_from_a_world_file`), cooked and baked by the two commands with one
point lamp, and drawn with `WorldLamps` and no `set_light` at all. The room's setup moves to a helper that both tests
use.
- The floor right under the lamp, with the bake's probes taken out: `candela / distance² × albedo / π` within 5 %, the
  window of the range counted in.
- The table's side in the shade, with the bake: above 0.
- With the scale at 0 the floor is darker and not black: the bounced light stays.

If 5 % is not reached, send the figure and do not move the line yourself.

**Measure, and send the figures.** An ignored test, `measure_lamps_through_a_wall`: two closed rooms side by side, a
lamp of 800 lm in one, nothing in the other, no lightmaps, both rooms active. The mean of the dark room's far wall, in
nits, with `r.shadow.max_local_lights` at 0 and at 4, beside the lit room's mean. Also the time of `sync` with 1,000
lamps that do not change; the aim is below 0.1 ms on the test machine.

**Settings, goldens, formats.** None.

**The rest.**
- The guide, "Bake a world's lamps": register `WorldLamps`, call `sync`, give the bake's `sync`
  `Some(WorldLamps::light_key(light))`; do not set a listed lamp yourself. "Your own light keys leave the top bit
  clear." A short example of a flicker with `nearest` and `set_scale`. A lamp that is put out leaves its bounced
  light. What it says of `Rect` and `Disc` stays.
- `world_command.rs`'s head: "so the game sets the light itself too" becomes "`WorldLamps` sets that at run time".
- The lighting spec: a **Built** paragraph, and in the list of limits "until LGT-72" goes out and the limits below
  come in. The world partition spec's list of payload kinds, and `progress.md`.

**Limits to write down.**
- A lamp without a shadow map shines through walls: LGT-73.
- A lamp comes and goes in one step with its cell. If that is seen, load the cells farther out.
- A lamp reaches 64 m at most, and 0.5 lux is its end; the bake has no end.
- A lamp put out leaves its bounced light. A listed lamp shines at noon too.
- `LampId` holds until the world is cooked again with other lamps, so do not save it.
- A rectangle or a disc has no direct light where GI comes from `sdf`: LGT-74.

**Not in it.** Area lamps at run time. Spot lamps. A bake per lamp. Lamps that follow a clock. A shadow for lamps
without a map.

**If it grows past an M:** the scale and `nearest` go into a package of their own; the rest lands.

**Done when.** The tests and the gate pass, with each control tried by hand; the tests of `euc_world`,
`euc_world_cook`, `euc_lighting` and `euc_world_render`; `doc_freshness`; `xtask check-deps`, `check-server`,
`check-settings`, `check-plan`; and the merge check.

**Review.** The two figures of the measurement, and one picture of the gate's room.

### LGT-73 A lamp without a shadow map stops at walls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-72 | todo |

**Scope.** Outline, filed by `reviews/lgt72-ruling.md`; expand before starting, with LGT-72's measurement in hand.
Only 1 to 8 lamps have a shadow map (`r.shadow.max_local_lights`); every other one shines through walls. The baked
probes hold the visibility of the three or four brightest point lamps near a cell or a room, but it is read only under
`r.shadow.method` `baked`, and only for a light that a lightmapped cell or room leaves out of the maps. Idea: a
channel also counts for a lamp that has no map in this view, under every shadow method, so that nothing is shadowed
twice. To settle when expanding: the maps are given out for each view, after the pages' channels are written for all
views; what is seen when a lamp gains or loses its map, since a probe's shadow is soft; a lamp that has no channel,
for which its own room's bounds may be the limit; the forward shaders, which read only the sun's channel; and what it
costs.

### LGT-74 Area lamps where light comes from ray tracing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-72 | todo |

**Scope.** Outline, filed by `reviews/lgt72-ruling.md`; do not start before streamed worlds register GI instances. A
listed rectangle or disc is baked whole and not set at run time. Under `r.gi.method` `sdf` the screen probes take the
place of the baked ones near the camera, and there its light is missing. To settle when expanding: whether the bake
leaves the lamp's direct light out, as it does a point's, by letting a path's first ray and a texel's lamp sample pass
over it; what a low tier then pays for many panels, and which of them cast shadows; whether captures still show the
lamp; and that worlds baked before must be baked again.
```

## The order after this

LGT-70 alone; LGT-72; LGT-73, if the measurement shows what I expect; then LGT-71. NAV-33 fills a gap as before.

## Notes

- N1. LGT-68's S1 told games not to set an area lamp by hand. That stays right for a streamed world. It is wrong for a
  game that registers GI instances and runs `sdf`, and that is what LGT-74 is for.
- N2. The light that a lamp set at run time throws back in `sdf` comes from the surface cache, which knows point and
  spot lights. So a listed point lamp is right there too, with its bake only as the fallback.

## Not checked

Nothing was built or drawn. That lamps shine through walls without a map is read from `local_shadow`, which gives 1
where a light has no map; no picture of it was made. The figures of D5 are sums. The cost of many lamps was not
estimated from any measurement. That no game registers GI instances for streamed meshes is known only for this
repository.
