# LGT-67: the step at an open door, ruling (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: your figures, the ten pictures,
`measure_a_room_with_an_open_door`, `find_own_page` and `own_page` on `rooms`, and `PortalRecord` and `PortalGraph` in
`euc_world`. Nothing was built or run.

**Ruling: LGT-67 goes in with the hard step. The blend is a package of its own, LGT-69, as you propose; its text is
below. It comes next, before LGT-68. Nothing in LGT-67's code changes for it.**

## Why the step may go in

- **What it replaces is far worse.** In `door-inside-cells.png` the walls and the slabs of a closed-in room glow in
  broad bands, everywhere and all the time. In `door-inside-own.png` the room is dark and the light comes in by the
  door.
- **The step is one line, at one place.** It lies across the plank at the wall's outer face, seen from outside in
  `door-outside-own.png`. It will show most on a character in a doorway, half bright and half dark, and that is why
  the blend comes next and not some day.
- **This is the hard case**: a door that faces the noon sun, and a white plank. 25 % was my guess before there was a
  figure; it was too low for this door. I do not raise it: the limit is dropped for LGT-67, and LGT-69 has one that
  can be held.
- **D4 was wrong in its reason.** I wrote that both sides are near each other at an opening. They are not, since the
  room's first probe stands half a metre behind the wall. Your reading fits that: the sun is seen by one side and only
  partly by the other, and the read is clamped at the grid's edge.

The gate holds, and the bench is inside its lines (at most 22 % for 16 rooms against 25). The cached look-up is right,
and the twin needs none. The medians are of three runs where the text says five; make it five for the review, with the
ranges.

## To write down in LGT-67

- In "Limits": "At an open door the light steps where the room's box ends: 52 % at a door that faces the noon sun, in
  one line across the doorway. LGT-69 blends it."
- In the guide the same in one sentence, without the package's figure.
- Correct D4's reason under *Differs*. Keep `measure_a_room_with_an_open_door`: LGT-69 needs it.
- Print the same line once for a door on the side away from the sun, so that LGT-69 has a usual door as well as the
  worst.

## LGT-69: what I decided

| Decision | |
|---|---|
| D1 | The blend is **inside the room only**. Outside every read stays as it is, to the bit |
| D2 | At the box's edge a point reads all of the other side's page, and 1 m further in all of its own. Between two rooms both sides blend to one half at the edge, so that neither jumps |
| D3 | It is kept to the doorway: the opening's rectangle, which widens by half the depth on the way in. So the wall beside a door takes nothing 13 cm from the jamb behind a wall of 25 cm |
| D4 | A door's openness scales it. A closed or sealed door blends nothing: the step is then behind the door, where nobody sees it |
| D5 | At most 4 openings a room are read, the largest first. A point in two of them takes the one with the greater weight |
| D6 | Constants, no setting |

## For the build spec

```markdown
### LGT-69 Light goes through a doorway without a step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-67 | todo |

**Goal.** Where a room's own probes begin at an open door, what is lit by probes changes over a metre and not in a line.
Walls still stop light, a closed door does too, and every read outside of a room is what it was, to the bit.

**Read first.** `reviews/lgt67-door-ruling.md`, `reviews/lgt67-ruling.md`. `own_page`, `paged_sh`, `paged_visibility`
in `euc_lighting/src/shaders.rs`, their twins in `euc_renderer`, the room lists in `probe_pages.rs`; `PortalRecord`,
`portal_openness` and `portal_sealed` in `euc_world/src/portal.rs`; `corners` in `src/view.rs`; `sync` in
`euc_world_render/src/baked_lighting.rs`.

**API.**

    // euc_lighting
    pub struct ProbeOpening {
        pub centre: WorldPos,
        pub normal: Vec3,              // either way; the box says which side is in
        pub half_extents: [f32; 2],    // width, height
        pub to_room: Option<u64>,      // None: outside
        pub open: f32,                 // 0 to 1
    }
    impl LightingHandle {
        pub fn set_probe_room_openings(&self, room: u64, openings: &[ProbeOpening]) -> Result<(), LightingError>;
    }

**The layout.** The unused word of a room's second entry becomes the entry index of the room's openings, 0 for none.
That block is one entry with their number in `x`, then four entries an opening: the centre on the box's edge, and the
bits of the other room's page (`PROBE_NO_PAGE`: the leaf's page at the point); the normal into the room, and half the
width; the width's axis, and half the height; the share it is open, and 1 or one half for D2.

**The weight** of a point `q` in the room, for an opening with centre `c`, normal `n` into the room, axes `u` and `v`:

    d = max(dot(q - c, n), 0)
    out = max(|dot(q - c, u)| - half_width, |dot(q - c, v)| - half_height, 0)
    w = share * open * max(1 - d / 1.0, 0) * (d > 0 ? max(1 - out / (0.5 * d), 0) : (out > 0 ? 0 : 1))

The axes are those of `corners` in `euc_world/src/view.rs`: the height as near to straight up as the normal allows.
The record does not say how a hatch is turned (`|n.y| > 0.99`). Sight takes the square that holds it; light takes the
square that is in it whichever way it is turned, half a side being the smaller half extent over √2, so that none comes
through the floor beside it.

**Steps.**

1. **The twin.** `own_page` gives the page and, when it is a room's, the opening with the greatest weight, its page and
   that weight; the first of two equal ones. `paged_sh` and `paged_visibility` mix the two pages' results by it. A page
   without an answer counts for nothing, and the other for all. A light that the other page's channels do not hold is
   seen whole by it, as at a border between cells today.
2. **Both shaders**, term for term. The weight is kept beside the page that `own_page` remembers.
3. **The pages.** Openings are written with the lists, and again when a page moves, a room comes or goes, or `open`
   changes. A room whose neighbour is not loaded reads the leaf's page through that opening. At placing, a centre that
   is not on the box is moved along the normal to the box's nearest face. More than 4: the largest by area, then in
   order. Refused: what is not finite, no normal, a size of 0.
4. **Streaming.** With a room, its portals from the partition's graph, those that lead into it from other rooms too,
   with openness, 0 while sealed. `sync` hands them over again when one has changed by 0.02, or is 0 or 1 and was not.
5. **Measure**, then the texts.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `forward_light.rs`, unit: `an_opening_blends_only_its_doorway` | The weight at the edge, at 0.5 and 1 m, beside the jamb at several depths, behind the wall; half open; closed. Two rooms: one half from both sides at the edge | The rectangle not widened, or widened by all of the depth |
| Same: `a_hatch_and_a_slanted_door` | Openings in a floor and in a wall at 30° | |
| `probe_pages.rs`: the reader against its twin, with openings | GPU and twin, coefficients and visibility | One shader with another depth |
| Same: `without_openings_nothing_changes` | The buffer and the results of LGT-67, bit for bit | |
| Same: `an_opening_follows_its_door` | `open` from 1 to 0 and back, the other room gone and back, a repack | A stale page after the repack |
| `baked_lighting.rs`: `light_goes_through_a_doorway_without_a_step` | The gate, below | `share` 0 |
| Same: `a_sealed_room_is_dark_at_noon`, with a closed door in the manifest | LGT-67's gate holds as it is | Openness not read |

**The gate**, along LGT-67's plank, a reading every 10 cm: at the box's edge at most 3 %; from each reading to the
next at most 12 % of the light outside; inside, never up again by more than 2 %. The same for the door away from the
sun. Outside of the box the picture is LGT-67's, bit for bit. On the inner face of the wall with the door, from 20 cm
beside the jambs on, too.

**Bench.** No entry. `measure_probe_pages`, medians of 5 runs in turn: with no rooms and with rooms without openings
at most 5 % over LGT-67; 16 rooms with 4 openings each printed, for a view that is not in a doorway and for one that
is. More than 15 % over 16 rooms without: send the figures.

**Settings, goldens, formats, bakes.** None. No payload changes, and a world baked for LGT-67 needs no new bake.

**The rest.** *Module spec*: the limit about doors goes, and what is below comes. *Guide*: a portal is what lets light
go through smoothly; an opening without one steps. *`progress.md`*.

**Limits to write down.** A door is baked open, so a room behind a closed one keeps the light that came in by it. The
light a metre into a room is a mix and not measured light. Two doorways that meet in a corner may show a line between
them. An opening without a portal steps, and so does the rim of a hatch.

**Not in it.** Leaf probes that stand in rooms. Probes for closed doors. Windows, unless a game gives them portals. A
closer grid at doors.

**Done when.** The gate and the tests hold, the changes by hand fail as told, the bench is as said, the usual gate
passes.

**Review.** The Decision Maker, with both lines before and after, the bench, and three pictures: the door from outside
and from inside, and a character-high post standing in the doorway.
```

## Order

1. LGT-67: steps 4 to 7, docs, checks, then the full review.
2. LGT-69.
3. LGT-68; ask me for its text.

## Not checked

- The gate's 12 % is reckoned from your two lines mixed by the weight of the text: 3.65, 3.28, 2.95, 2.66, 2.42, 2.20,
  1.92, 1.66, 1.39, 1.13, 0.86, so at most 10 % of the light outside from one reading to the next. The picture may
  differ a little, as light and shadow are mixed apart. If it is missed by little, send me the line and do not tune
  it.
- That the sun channel makes most of the step is your reading, and I find it likely. LGT-69 does not depend on it.
