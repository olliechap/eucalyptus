# Engine feedback 3 ruling: LGT-62, POST-37, ANIM-27, CHAR-45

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
3. **ANIM-27, the fade's behaviours: accept, with conditions.** The smooth weight, the no-op, the
   reversal in place and the wait for a graph, pinned or not, are predictable and documented. Dropping
   the lesser clip keeps the cost at two clips.
   - Fix the finished-fade bug below before merge, with a test.
   - The docs say that a third clip can jump by up to half the difference between the two poses, at
     mid-fade.
   - The Open question on who picks a crowd's clip is still open in the spec, and stays so. `fade_to`
     leaves the choice to the game.
4. **CHAR-45, matrix mixing, 16-word entries, impostors not fading: accept.** Mixing matrices suits a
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
