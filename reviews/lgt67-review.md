# LGT-67, a room's own probes: review

2026-12-29. From the Decision Maker, delegated by the project owner. Read: `git diff nav-trees` on `rooms`
(`fce1f054`, `081b05ec` and what is not committed), with `reviews/lgt67-ruling.md`, `reviews/lgt67-door-ruling.md`,
**Built**, the specs and the guide; four of the pictures in `/tmp/rooms`. Nothing of the engine was built or run.

**Verdict: approved, with four small changes (S1 to S4): two tests and two texts. No second review is needed if they
are done as written; a line for each is enough.** The gate holds by far, reads without rooms cost nothing and are the
same to the bit, and I found no error in the code. Nothing here holds LGT-69 up. Before the merge the four crates that
were still running (`euc_env_render`, `euc_vfx`, `euc_char_render`, `euc_post`) must have passed.

## Where you asked me to look

1. **When the lists are written again.** Right. They are made anew when the table changes and when a page comes or
   goes, and a room that is placed again counts as both, since its generation differs. They are written then, and also
   when the pages pack again, which moves the pages they name. The rooms and their pages are gathered in the same
   order. A list that shrinks leaves old entries behind it that nothing reads.
2. **Capacity.** Right. The head is measured before the pages get their places; if it has outgrown its room,
   everything packs again behind a larger one. In the frame in which the buffer itself grows, the lists are written
   after the second packing.
3. **A room replaced.** Right by reading. The tests replace a room only with one of the same bounds: S2.
4. **The cached look-up.** The key is enough: the page follows from the point, the normal and what does not change
   within a draw. A point that is not a number is looked up each time. In both shaders the normal is set before the
   first read of a surface: in the resolve, SSR and SSGI after the G-buffer is read, in the translucent shader and the
   particles by `fwd_direct`. But no test would see a wrong key: S1.
5. **`fill_buried`.** Right: the index order is the volume's, ties go to the lower index, only probes that were valid
   give light, and shadow channels go along. At 4,096 probes it is at most 4 million comparisons a key.
6. **`room_probe_grid`.** Right. A layer that falls into the wall is buried and filled. The loop ends for every finite
   box, and the manifest refuses others.
7. **The guide.** Clear and short. Two things are missing: S4.

The gate is well made: that the outside is compared between two runs with the same frames is the right answer to
noise. The two texts of the shaders held to each other by a test is better than what I asked for. The two doors
confirm LGT-69: 72 % in the shade is of little light, and in `shady-door-outside-own.png` the line across the plank is
as plain as at the sunny one.

## Changes

**S1. A test for the look-up's key.** In `rooms_match_their_twin` each run of the shader reads one point with one
normal, so a cache that forgot the normal, or the point, would pass. Let the reader do one more read before each
sample, whose result goes into no comparison but is used, so that it is not taken out: once with the same point and
the opposite normal, once with a point far outside of all rooms and the same normal. By hand, must fail: leave
`own_normal` out of the key; leave `own_q` out.

**S2. A room placed again elsewhere.** In `rooms_come_go_and_blend`, place one room again with other bounds and
another volume, without removing it first, and compare with the twin after one frame. By hand, must fail: find the
pages that went by their number alone, without the generation.

**S3. The world partition spec contradicts itself.** The paragraph "baked lighting inside interiors" still says of the
payloads "no probes in them", and its last sentence says that they have some. Take the first out. The line on bounds
under "Interiors and portals" wants wrapping.

**S4. The guide, two sentences.**

- Over one leaf cell (128 m a side by default) 16 rooms that are active at once have their own light, the smallest
  first; a larger one beyond that takes the outdoor probes' light, with daylight along its walls. A hall with many
  small shops round it is where that is met. `probe_page_stats().rooms_left_out` tells.
- Why a flat is to be one interior: light steps at each door between two.

## Notes

- **N1.** The test that holds the lighting shaders to Windows' own compiler (LGT-65) is in the text and not in your
  list. Say whether it ran, or that it cannot run here. Private variables are new in these two shaders.
- **N2.** The pins: right to change them, and right to say so in the PR. Say also what a game does: its translucent
  and particle pipelines are cooked again, and nothing in its files changes.
- **N3.** The largest of 17 rooms gives way, by my ruling. If a game meets it, the order may become "the room the
  camera is in first". No package yet.
- **N4.** In `shady-door-outside-own.png` there are thin white lines on the ground beside the building. They are the
  same in `shady-door-outside-cells.png`, so they are not of this package. If the ground there is not simply two faces
  in one place, file them.
- **N5.** An interior without a mesh now has probes and so payloads. That is right: its walls may belong to the
  building.

## What next

S1 to S4, status `review`, then LGT-69. After it LGT-68; ask me for its text.

## Not checked

- No engine code was built or run. Tests, controls, bench and gate are as reported.
- I looked at four pictures of the new set, all of the shady door, and at the sheets of the first set before.
- The lines of N4 I have not traced.
