# LGT-69, light through a doorway: review

2026-12-31. From the Decision Maker, delegated by the project owner. Read: `git diff origin/main` on `doorways`
(`61901a7e` on `b2ddc6e8c`), with `reviews/lgt67-door-ruling.md`, **Built**, the specs, the guide, and the pictures of
the open and the shut door in `/tmp/rooms69`. Nothing of the engine was built or run.

**Verdict: approved, with one fault to mend (S1) and three small changes (S2 to S4). No second review is needed if
they are done as written; send a line for each and S1's two readings.** The gate holds, all that is outside of a room
is the same to the bit, and views without rooms pay nothing. The fault comes from my own ruling, which said to move an
opening to the nearest side of the box and gave no limit.

## What you asked me to judge

1. **The gate's step, from one centimetre to the next: accepted.** The step is a jump at the box's edge, and one
   centimetre is what shows a jump. Over 5 cm in the shade the cells' probes alone give 8.3 % of the 9.9 %, so that
   figure measures the wall's shade and not the door. A steep slope in place of a jump would not get by either: the 12
   % from 10 cm to 10 cm would catch it. "The light outside" as the reading a metre before the door is right too: at
   the edge itself the light has already fallen, and the share would depend on the wall.
2. **33 % where every pixel is behind an open door: accepted.** Such a pixel reads two pages, and I see no way round
   that. The bench's view is a worst case that no game has: 16 rooms with four doors each, 3 m wide. My 15 % was the
   line for sending the figures, not for refusing them. The row that games meet, 16 rooms with four openings each and
   the view elsewhere, costs nothing.
3. **Visibility leaves out a page with the light and no valid probe near: right.** The ruling asked for it ("a page
   without an answer counts for nothing"). A page that does not have the light still sees it whole, as the ruling also
   says. That the leaf is read with its seams is right: it is what a point outside reads.
4. **Every opening has its place, shut or not: right, and better than what I wrote.** I followed `update`: the entries
   are written when an opening is set, the lists are made anew when the number of openings changes, and a page that
   goes or comes writes both. A room that is placed again has a new generation, so its openings are written as well.
5. **An opening whose normal misses the box is left out: right.** One wrong portal must not cost a room the others.
   But the test is too weak: S1.

The cache's key still suffices: the opening and its share follow from the point alone. The two shaders and the twin
say the same, and the text test now covers all five functions.

**The pictures.** The post in the sunny doorway is no longer lit from a dark room on its near side, and the jamb goes
from light to dark without an edge. Inside, the plank and the floor beside it carry the light in. The dark wedges at
the top of the jamb and of the post, seen from outside in the sun, look to me like the lintel's shadow, which now has
light round it. That is inferred from the picture.

## Changes

**S1. A door between a room and one inside it lights a wall far away.** Found by reading; a small sum by hand agrees.
`PortalGraph::portals` gives a portal to both of its rooms, so a flat gets the door of a cupboard that is an interior
of its own. `place_openings` moves that door along its normal to the nearest side of the *flat's* box, however far
that is. While the cupboard is open, half of its light then lies on the flat's outer wall, in the shape of a door,
metres from the door. At the cupboard itself half of the step stays, because its share is one half and the flat does
not blend there.

- `OPENING_REACH_M`, 0.5: an opening whose centre is farther than this from the box's side, along the normal, is left
  out like one that misses it. That still takes a portal in the middle of a wall a metre thick, and keeps clear of a
  passage.
- The share is one half only if the other room has a page **and** among its read openings one that leads back to this
  room; else it is 1. So a door that only one of two rooms has goes without a step on its side too.
- The words in `ProbeOpening::centre`, `set_probe_room_openings` and the entry on the share in **Built** follow.
- Test, in `openings_are_placed_on_the_box`: room 1 from x 2 to 8 with the value 10; in it room 3 from (4, 0, 6) to
  (6, 3, 8) with 20; a door at (6, 1, 7) with the normal X that both have, each naming the other. At (7.5, 1, 7) and
  at (2.5, 1, 7) room 1 reads exactly 10. At (5.999, 1, 7) room 3 reads 10 when rounded. **By hand, must fail:**
  without the reach the first reads 12.5; with the share always one half where the other room has a page, the last
  reads 15.
- The pair of rooms that touch stays as it is (12.5 and 15), since both have the door.
- `room_openings()` in `tests/probe_pages.rs` has such a door, from room 1 to room 0. Room 0 gets it too, in a test of
  its own or in place of one of its four, so that the shaders read it.

**S2. `progress.md`.** The LGT-67 line still ends "At an open door the light steps (LGT-69)." Take the sentence out:
the same line now says that the other side is blended in.

**S3. The guide, "Light in rooms".** Add to the bullet on portals, in its words: the portal's rectangle is to cover
the whole hole, and its centre is to lie in the wall, within half a metre of the bounds' side; of a room's portals the
four largest let light through. Someone with five doors, or a portal in the middle of the room, sees a step and finds
no reason in the guide now.

**S4. The limits in the lighting spec.** Two are missing. A room inside another is blended on its own side only, so
the light of the inner room ends at its box. And an opening more than 0.5 m from the bounds' side does nothing.

## Notes

- N1. At the edge of a box where the leaf's probes near the door are all buried, the outside reads its light whole, as
  it did, and the inside reads the room's. That step stays. It follows from "outside nothing changes"; no work.
- N2. `follow_portals` asks the graph for every live interior's portals each tick. That is a few look-ups a room; no
  work.
- N3. My ruling's line that both rooms of a door count it is what brought S1. The ruling's copy in `reviews/` stays as
  it is; this review corrects it.

## What next

S1 to S4, then the wider suites as you planned, then the pull request. After S1, `forward_light`'s text and the
shaders do not change, so no material pin moves again. Then LGT-68 as expanded in `/tmp/char/lgt68-ruling.md`.

## Not checked

No test was run and no figure measured again. The pictures were seen at their own size and with the doorways enlarged,
not compared by numbers. That writing the openings while the frame before is still drawn is safe I take from the page
headers, which are written the same way. The Windows shader compiler (LGT-65's check) was not looked at: if the wider
suites do not run it, say so in the pull request.
