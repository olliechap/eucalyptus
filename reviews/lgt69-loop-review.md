# LGT-69: the paged read in a loop, review (2026-12-31)

From the Decision Maker, delegated by the project owner. Read: `298fc6a9` in `/home/claude/pop31` (both shaders, old
and new text, the text test, the pins, LGT-69 in the build spec). Nothing of the engine was built or run.

**Verdict: approved, no changes. What is left of the slowdown is acceptable, and PR 1224 may go back to the merge
check. One condition for the merge: the web-3d picture is compared at the final commit.**

## Are the results the same?

Yes, in every case, found by reading. The forward twins have the same text.

| Case | `paged_sh`, old and new | `paged_visibility`, old and new |
|---|---|---|
| No weight (`w` = 0) | the own page; one turn | the own page, or 1 if it has none |
| Both sides valid | same expression, same order | same expression, same order |
| Own side valid, other not | the own side | the own side (the old `max` with -1) |
| Own side invalid, other valid | the other side, whole | the other side, whole |
| Both invalid | old: the own array; new: the other's | 1 |

- **Both invalid is the one place where the text differs.** It makes no difference: every way out of `pages_sh` with
  `[0].w` at 0 returns nine zero vectors (no page, the short way, and the border way below its weight limit).
- `pages_visibility` returns either the mark -1 or a mean of stored values from 0 to 1, so `seen < 0` means "none".
- `known` is now `own.w > 0` on both turns. The second turn only runs when that is true, so it is `true` as before.
- `probe_shadow` makes the same four calls, in the same order. `own_page` is cached, so it is still one search.

"Bit for bit" holds for the text. A compiler may still fuse or order the sums otherwise in a loop; only the tests and
pictures can show that, and the 7 GPU tests pass (the coordinator's run).

## Is the rest of the slowdown acceptable?

Yes. Against LGT-67, from the build spec's table and my arithmetic:

- SwiftShader: 3 % with flat probes, 1 % paged without rooms, 5 % with 16 rooms apart. At the doors, 128 ms has no
  LGT-67 figure beside it; it is 8 % over the 119 ms of the plain views, for a case that reads two pages.
- Lavapipe: 3 to 7 % paged without rooms, 0 to 2 % at the doors. The first is at the edge of the 5 % I set for a view
  without rooms. I accept it: the old readings alone spread by 4 %.

Leaving out the third change is right: 4 % on SwiftShader does not pay for 24 % on lavapipe.

## Notes, none of them blocks

- **N1. The picture.** web-3d settled in 244 s with the colours right, but the picture was blank in the coordinator's
  container, and the match in the merge thread was with the first two loops only. So the last form has no compared
  picture yet. If it differs, stop and send me the difference; do not record a new picture to make it pass.
- **N2. Windows.** `seen[c] = …` writes a vector by a changing index. It is valid WGSL, but it is new here. If the
  Windows shader check from LGT-65 can run where the merge check runs, run it on this commit.
- **N3. The margin.** 244 s of 420 s is room enough now, but it depends on the machine. Do not raise the limit; it
  found a real fault.
- **N4. From now on**, a package that adds a second read to `lighting.resolve` runs `xtask web-3d` before its PR. The
  build spec already says how to measure on SwiftShader.

## What next

The merge check at `298fc6a9`, with the picture compared, then the merge. LGT-70 follows, as ordered before.

## Not checked

No test, timing or web run is mine. The four hash pins were seen to move only for forward (translucent and particle)
modules, as expected; the values were not recomputed. No Windows or real graphics card result was seen.

## Addendum: the shadow channels go into an array (2026-12-31)

From the Decision Maker, delegated by the project owner. Read: the change to `probe_shadow` on top of `8578e487c`, the
PR's other shader changes, and LGT-65 with its commit `d76b2d180`.

**Verdict: approved. It may be committed on the PR's branch, and the full merge check runs at that commit.**

- **N2 was wrong to call the write new.** LGT-65 had taken this same loop out of this same function, because Windows'
  own compiler (`D3DCompile`) gives up on a vector's part written by a changing index in a loop. `298fc6a9` put it
  back, and I approved that. It should have been a change to make, not a note.
- **The new form** writes to an `array<f32, 4>` and returns a `vec4` made from it. The four calls, their order and the
  results are the same. LGT-65 allows an array of the shader's own, and `clip_horizon` does the same.
- **No other write of that kind is in the PR.** `light[i]` in `paged_sh` and `fwd_paged_sh` writes to an array.
- **The picture.** `xtask web-3d`, run by the merge thread with this shader text: settled after 291 s of 420, and the
  picture matches (mean 0.0052, p99 0.0328, max 0.1949). This meets the condition above, as long as the commit adds
  only documents to that text. If the merge check's own web-3d step differs or does not settle, stop and send me the
  figures. If shader or renderer changes come in from main, compare again.
- **Time.** No lavapipe timing is needed before the merge. The median frame was 4.37 s against 3.77 s, and settling
  took 291 s against 328 s: one run each on an unsteady machine, so neither shows a gain or a loss. Run
  `measure_probe_pages` on lavapipe and SwiftShader after the merge. If it is more than 5 % over the vector form, send
  me the figures.

**Not checked.** I built, ran and timed nothing. Windows' compiler was not run on either form: that it refuses the old
one is inferred from LGT-65, and that it takes the new one is expected, not seen. LGT-65's check on a real Windows
computer, still open before its `done`, has to cover this text. `lighting.resolve` was not timed with the array form.
