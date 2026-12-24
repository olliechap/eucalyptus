# Engine feedback 3 ruling: LGT-62, POST-37 and the crowd clip blend

Decision Maker (delegated), 2026-12-24. Both diffs and the code around them read; no tests run and no
images compared by the ruling. Measurements are the build specs'.

1. **LGT-62, the contact shadow trade: accept, with conditions.** Steps at fixed places cannot differ
   from pixel to pixel, and the shadow map still draws what a short stretch loses. FLIP rises by under
   0.002 inside unchanged bounds and stays clearly better than no contact shadows. 16.6 under a bound
   of 22 is accepted for the third view, against 134 before; the bound is not to be raised.
   Conditions, both in the docs:
   - The lost stretch is one step, not always 2.5 cm: it is 3.75 cm at Medium, and longer with fewer
     steps, a longer ray or a ray that crosses few pixels.
   - The cost note is corrected: a stretch ends the march without edge reads only when three samples
     in a row hit. One with two hits still takes ten reads.
2. **POST-37, `force_upscaler` and `force_color_limit`: accept.** A docs line alone would leave each
   game to put its look back after every settings change. These match `force_render_scale`, clear with
   `None`, and leave `stack()` as the player's choice.
3. *(Superseded, see the end.)* **ANIM-27, the fade's behaviours: accept, with conditions.** The smooth weight, the no-op, the
   reversal in place and the wait for a graph, pinned or not, are predictable and documented. Dropping
   the lesser clip keeps the cost at two clips.
   - Fix the finished-fade bug below before merge, with a test.
   - The docs say that a third clip can jump by up to half the difference between the two poses, at
     mid-fade.
   - The Open question on who picks a crowd's clip is still open in the spec, and stays so. `fade_to`
     leaves the choice to the game.
4. *(Superseded, see the end.)* **CHAR-45, matrix mixing, 16-word entries, impostors not fading: accept.** Mixing matrices suits a
   short fade, and its shortened limbs are recorded. 64 bytes a drawn body is small, and a member with
   no fade reads no more of the atlas. Impostors are still pictures, so they have no clip to fade.

**Must be fixed before merge:** for one tick after a fade ends, `fade_to` back to the old clip ignores
the phase it is given, though `is_fading()` is false.

No correctness bug was found in the contact march, the forced post stack, the crowd shader's word
offsets, the motion vectors or the culling sphere.

The person checks stay under `Still open:` in LGT-62 and CHAR-45. The WPs stay at `review`. The merge
needs `xtask ci --affected --test-jobs 4` to pass on the final tree, after `git fetch origin main`.
PR 1160 is not covered by this ruling.

**After the ruling:** the bug is fixed (`a_fade_turns_round_and_takes_a_third_clip` covers it) and the
three doc conditions are met in the same change.

The ramp was then shortened: with full darkening from a step and a half,
`screen_space_effects_toggle_by_settings` measured the lamp's contact shadow at 0.187 against a bound
of 0.189. From a step and a quarter it is 0.190 and the bound stays. FLIP is then 0.0770 (sun) and
0.0600 (lamp), nearer the reference than what was ruled on, and the third view adds 16.7.

## Second ruling: one crowd clip blend, not two

Decision Maker (delegated), 2026-12-24. Both diffs and the other blend's ruling read; no tests run.

Items 3 and 4 ruled on a blend (`fade_to`, `set_blend`, mixed in the crowd vertex shader) without knowing
that pull request 1168 had built ANIM-27 too (`crossfade_to`, `set_fade_from`, mixed on the CPU into
rows the atlas reserves; `reviews/p5/anim27-expansion-ruling.md`). **Keep 1168's. Take this one out**,
with its ANIM-27 and CHAR-45 records. LGT-62 and POST-37 stand as ruled.

- Both do the job, and no blocking bug was found in 1168's. It changes no shader and no entry size, so
  crowd parts, cut parts, skin and shadows all draw the blend; this one would need its shader change
  repeated in each copy of `vs_crowd`.
- Its linear weight matches graph crossfades. The smooth weight, and holding a promotion until a fade
  ends, are not worth a package.
- What this one did and 1168's does not becomes two packages, neither blocking the merge: CHAR-45, now
  "Clip fades for a whole horde" (1168's blends 32 bodies an atlas a frame), and ANIM-36, "Crowd
  crossfades a game can call at any time". Until CHAR-45 lands the feedback is partly met: a horde that
  changes together still mostly cuts.
- 1168 merges first, then this. Each needs `xtask ci --affected --test-jobs 4` on its final tree.

## Third ruling: CHAR-45, clip fades for a whole horde

Decision Maker (delegated), 2026-12-24. The diff and the code around it read; no tests run. **May go to
`review`, and may merge once the must-fix items are done and the checks pass.** No bug was found that
draws a wrong pose or reads the wrong half.

- Accepted: growing on demand, never shrinking, the one-frame cost of growing, finding shadow maps by
  last frame's planes as characters do, and a body left out staying out until its fade ends (one cut is
  better than two jumps). Accepted too: the edit to `fades_over_the_rows_draw_their_frame_s_clip`, whose
  34-body case asserted the limit this removes.
- Must fix: rows uploaded again every frame after every fading body was despawned; the text that said
  `r.char.lod2_cap` bounds the rows; the size of the atlas behind the 1.6 ms; and the guide's "every body".
- Could follow: wrong motion for one frame when an impostor becomes a body in the middle of a fade;
  measuring 1,000 bodies only shadows draw; rows for bodies in view first; a way to reserve rows at load.

**After the ruling:** the must-fix items and the motion fault are fixed, with
`fades_leave_nothing_behind`. The rest is under CHAR-45's `Still open:`.
