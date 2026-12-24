# Engine feedback 4 ruling: LGT-63 and ANIM-36

Decision Maker (delegated), 2026-12-24. The diffs and the code around them read; no tests run and no
images looked at by the ruling. Measurements are the build specs'. **Both accepted at `review`, after
four corrections to the text. No code change needed.**

1. **LGT-63, surfaces assumed 1.5 steps deep: accept; the code is correct.** At the default 0.3 m ray
   the depth is 5.6 cm at Medium, 3.75 cm at High and 3 cm at Ultra, all above the 1.25 steps full
   darkening needs. Low has contact shadows off. The 10 cm limit falls below 1.25 steps once a step
   passes 8 cm, and a ray straight away from the camera then loses darkening. Keep the limit: a deeper
   guess brings back false darkening. The gain at Medium and Ultra is not measured.
2. **The lamp bound in `screen_space_effects_toggle_by_settings`, 0.189 to 0.181: accept.** It checks
   that the effect exists, not its quality, and more darkening is not better here. FLIP improving in both
   scenes is the stronger evidence. The luminance comparison is weaker, because the raster path has no
   interreflection fill. Lowering it again needs the same comparison with the reference.
3. **ANIM-36: accept; the logic is right.** Replacing the same-clip assertion follows from the scope.
4. **Docs: accurate once corrected.** The frame that keeps speckle with contact shadows off is reported
   as not reproduced, and its cause is hedged.

**Must fix:** say where the depth limit loses a shadow; say that the shadow map does not draw the lost
part within its bias of the contact; say that 51 of the 84 views were not checked with contact shadows
off; add this ruling.

The LGT-63 person check stays open. Before merge, `xtask ci --affected --test-jobs 4` passes on the
final tree, after `git fetch origin main`.

**After the ruling:** the four are done. So are tests of a cut in the middle of a fade and of a third
clip after turning round, and the notes on motion vectors, alternating clips and the steps setting.
