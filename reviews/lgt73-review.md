# LGT-73 review: a lamp without a shadow map stops at walls

2026-12-31. From the Decision Maker, delegated by the project owner. Read: the diff `lamps..walls` at 770ed02e in
`/home/claude/pop31`, the code round it, and the pictures in `/tmp/shots73`. Nothing of the engine was built or run;
all figures are the builder's.

**Verdict: changes needed, one of them a real fault (S1). The rule, the bake's order, the figures and the pictures are
approved. I want a second look at S1's diff and its test only.**

## Must fix

### S1. A lamp goes dark in its own room when that room has no probe page

Found by reading. `WorldLamps` gives a lamp `LightPlace::Room(id)` from the manifest, whether or not the room's probes
are there. Where the room has no page, `find_own_page` falls through to the leaf cell's page, whose place is outside.
`static_visibility` then compares the room with outside and answers 0. The lamp has no map, so it is out in the one
room it should light. Before this package it shone there. Four ways to get there:

- The room was baked without probes: every world baked before LGT-67. `a_room_baked_without_probes_still_loads`
  promises that they load.
- The room is active and its lamps are set, but no key of its probes has been read yet, or the read failed. The lamp
  then comes on late, in one step.
- More than 16 rooms over a leaf cell: the largest are left out of its list (`rooms_left_out`).
- A room that the bake was not run for, beside cells that it was run for.

The limits' line "a world baked before LGT-73 keeps its channels, so a room may have a soft shadow less" is wrong for
the first of these.

The change, where `feature.rs` packs the lights (before `GpuLight::pack`), so that shader and twin stay as they are:

1. A light with `Room(r)` whose room has no live entry in `s.probe_cells` (`ProbePlace::Room(r)` with a `template()`)
   is packed as `Outside`. Its own room reads the outdoor page and is lit as before; a neighbour with a page of its
   own still stays dark. That is better than `Unknown`, which would leak into the neighbour too.
2. A light whose room is left out of some leaf cell's list is packed as `Unknown`: the room has its page in one cell
   and not in the next, so neither place is right for all of it. `RoomLists` counts these rooms now; let it keep their
   ids. The list may be the last frame's.
3. `shadow_candidates` and `bare_lamp` take the changed light, not the first one.
4. `LightingHandle::light` keeps answering what was set.

Tests, each of which must fail without the change:

- In `baked_lighting.rs`: a room with a listed lamp, baked, its probes taken out as
  `a_room_baked_without_probes_still_loads` does, `max_local_lights` 0. The room's far wall must have the lamp's
  light: at least 0.9 of what 4 maps give. A second room with its probes kept, and no lamp, stays at or under 0.01
  nits.
- In `probe_pages.rs`: 17 rooms over one leaf cell, a lamp in the largest, no maps: its floor is lit. Then a room is
  removed, and it is still lit.

Limits, one line in place of the present one: "A room without probes of its own (baked before LGT-67, still being
read, or left out of a full list) reads the outdoor page: its lamps light it, and shine outside through its walls."

### S2. A spot light's channel is read only if some point lamp is bare

`bare_lamp` asks for `LightKind::Point` before anything else. `probe_lights` gives a channel to any light that casts
shadows and whose key the page names, so a game that puts a spot under such a key gets its channel or not depending on
whether a point lamp without a map happens to be in view. Put the point test on the place alone: `Some(p) =>
p.unmapped || (d.kind == LightKind::Point && d.place != LightPlace::Unknown)`, and none on the flat volume's arm. No
new test is asked for.

## Your points

**1. Figures: approved.** All gate lines hold. The dark room is at 0.0000 under both methods, and the lit wall is
within 0.2 % of four maps. The table's shadow is 0.57 of the open floor. The 1.09 nits beside the dark room in the old
order looks odd against 18.4, but it is right: that room's lamp is 50 lm there and 800 lm in the other row, and 18.4 ×
50 / 800 is 1.15. Say so under the table, or a reader will take it for lost light.

The time limits were for no lamps and for lamps that all have maps, and the medians are inside both. The one run at
24.4 against 22.2 ms is 10 %, and three of four do not show it. I take it for noise, and it should be in the Built
text, not only in your message. Eight lamps without maps cost 13.6 ms against 8.4 on lavapipe, 62 % more, and 7 % more
on SwiftShader. I set no limit there and accept it: before, that light was wrong, and it is about a quarter of what
maps cost by your figure. Put the 62 % in the text in so many words.

**2. Pictures: approved.** With no maps the doorway throws a soft patch on the dark room's wall, in the same place as
the sharp one. The light in the opening has no seam that I can see, and the red wall beside the door stays dark. The
lit room is the same but for a softer shadow round the table's foot. The blotches are the probes' and are in both
halves, so they are not from this package.

**3. The rule: right but for S1 and S2.** Checked by reading:

- The sun's code is tested before the bit, everywhere the bit is read.
- A lamp with a map has its marked channel zeroed and then answers 1, so nothing is counted twice.
- A page that lacks the channel answers by place, in the blend at an opening and at a border between cells.
- `pick_shadowed` with no limit and then `truncate` gives the same lamps in the same order as before.
- SSGI and SSR read no lamp's channel, and `channel_missing` is 1 for them.
- The twin matches the shader line for line.
- The bake's order: a lamp inside the box counts as home by the same `room_of` that the run time uses, and ties end in
  position bits and source, so the bake stays repeatable.

The tests are good ones. The twin's test covers nine kinds of light with blended and dark samples counted, and the
tiny second lamp in `a_lamp_with_a_map_is_as_before` is needed. What they miss is a room without a page, which is S1.

**4. The four pins: right.** Only modules with the forward lighting text moved. Run `euc_materials`' tests again
before the merge, as you have not since.

**5. Fog: a package, and it does not hold this one up.** The fault is older than LGT-73: the fog has always taken
every local light unshadowed, even one with a map. File the outline below as LGT-75. The limit's text is right.

**6. Older bakes: accepted.** No version bump and no forced bake. An older bake keeps its channels, and the walls are
the place rule's work, not the channels'. With S1 that also holds for rooms without probes. Tell people to bake again
if they want the soft shadows of a room's own lamps, in the guide too.

## LGT-75, to file

```markdown
### LGT-75 Fog and glass stop a lamp at walls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-73 | todo |

**Scope.** Outline, filed by `reviews/lgt73-review.md`. The volumetric fog (`fog_gpu.rs`, `cs_fog_light`) and the
forward shading of glass and particles take every local light unshadowed, so a lamp lights the fog of the closed room
next door, with a shadow map or without. Both read the probe pages already for their ambient light, and the packed
light has its place. To settle when expanding: whether they ask for the place alone or for the channels too; what a
lamp with a map does there, since its map is not bound; a fog cell that reaches through a wall; the cost for each
froxel; and which goldens move.
```

## Notes

- N1. Wrap what is new and over 120 characters: the two `static_visibility` lines in `shaders.rs`, and in the build
  spec the lines that begin "once a lamp" and "**By hand". Move the module spec's "Built" paragraph to wrapped lines
  if its neighbours are wrapped.
- N2. The guide should say that a lamp seen through a window that is no portal does not light the room behind it,
  unless it is in that room's channels. The spec says so and the guide does not.
- N3. A room inside another: the outer room's lamps do not light the inner one unless a portal joins them. That
  follows from the rule and is right for walls. Name it in the limits beside "a room inside another is blended on its
  own side only".

## What next

1. S1 with its two tests, S2, the texts and N1 to N3.
2. Time "no lamps" and "4 lamps, all with maps" once more on lavapipe. S1 is CPU work for each light, so I expect no
   change.
3. Send me S1's diff and the tests' figures. The rest needs no second look.
4. The wider suites of the ruling and the `xtask` checks after the daily full check, as you plan. A golden that moves
   is sent for a look and not recorded.
5. LGT-73 stays at `review`; a person marks it done. Then WPART-51 and LGT-71, as ordered before.

## Not checked

- Nothing was compiled or run. S1 is by reading; its first test settles it.
- The web picture. You say it is blank here. The ruling asked for the picture as on main, so say in the Built text
  that this line is open until someone sees it in a browser with a GPU.
- Real GPU time. All figures are from software renderers.
- Shimmer as a lamp gains or loses its map while the camera moves; the pictures are stills.

## Second look

2026-12-31. From the Decision Maker, delegated by the project owner. Read: `git diff 770ed02e walls` at 17132b9d.
Nothing was built or run; the figures are the builder's.

**Verdict: approved. S1, S2 and N1 to N3 are closed, and no third look is needed.**

- **S1.** `ProbePages::light_place` changes the collected lights before they are packed, so the packed light,
  `shadow_candidates` and `bare_lamp` agree, and `LightingHandle::light` still answers what was set. It asks for a
  loaded key, not only for a placed room, so a room whose probes are still being read is covered. A room that is left
  out is known from the last frame's lists, as allowed.
- **The changed test is right, and it corrects my review.** I wrote that such a lamp goes dark in its room. That holds
  only where the outdoor page has no channel for it. A listed lamp among the page's few channels was lit without the
  fix; a listed one beyond them, and one that a game sets with its room, was not. The hand-set lamp is the case that
  shows the fault, so keep it.
- **The figures.** 4.6212 nits with no maps and with 4, and 0.0000 next door, under both methods. In the list test the
  lamp is within 1 % of one whose place is not known, and the same lamp said to hang in another room gives less than
  half, so the test cannot pass by other light. Both fail without their half of the change.
- **S2.** As asked.
- **The two shader lines.** The same factors in another order; nothing else reads the value between them. The timings
  are level with those before, within the noise.
- **Texts and LGT-75.** Right. The web picture is told as not seen.

What is left before the merge: the wider suites of the ruling and the `xtask` checks after the daily full check. A
golden that moves is sent for a look and not recorded. LGT-73 stays at `review`; a person marks it done.

Not checked: anything by running it; real GPU time; the web picture; shimmer as a lamp gains or loses its map.
