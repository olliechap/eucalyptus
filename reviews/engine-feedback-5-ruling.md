# Engine feedback 5 ruling: a horde shooter's twenty entries

Decision Maker (delegated), Claude Opus 5.6, 2026-12-25. Not Ollie's. The code, the work packages, `wgpu` 31's
source and the public `steamworks-rs` callback loop read; no tests run and no images looked at by the ruling.

1. **Looks: accept.** The underside of water at 0.1 changes only views from below. The leaf model does nothing at
   0. Limiting the haze over the sky with the fog is right, or hills and horizon would part.
2. **Setting `STANDARD_HASHES_BEFORE_VT` again: approved**, if only that test fails on hashes, a comparison of
   the shader text shows only the named changes, the picture tests pass with their bounds untouched, and the
   comment names every cause.
3. **KERN-58: accept.** Each adapter once at the start, 120 frames before one counts as working, twice in
   recovery, and an explicit `--backend` falls back too, which is reported.
4. **`rhi.api` beside `rhi.backend`: accept.** The reserved key keeps its meaning and stays not live.
5. **RHI-51: accept** leaving `wgpu`'s default compiler choice. Shipping the newer one is a later decision.
6. **PLAT-46: accept at `review`** against `reviews/plat46-steam-ruling.md`. No unsoundness found by reading. Both
   person checks stay open.
7. **Left as `todo`: accept.** RHI-51, MAT-26, REND-67, AUD-28, UI-49 and PLAT-47. Leaving one object out of the
   fog is a note in ENV-44, since the game offered either.
8. **Status: `review`** for every built package, none `done`.

**Must fix:** keep the adapters that failed at the start for a later recovery; forget an adapter's failures once
it works; do not let a device that never drew overwrite the pipeline cache file; state that a loss while the
game is made ends the run; take a Steam answer before its callback is freed; do not lose the end of a
`LiveSound` closed right after a push; put a misplaced comment back; correct four statements in the work
packages; add this ruling.

Before merge, `xtask ci --affected --test-jobs 4` passes on the final tree, after `git fetch origin main`.

**After the ruling:** all are done.

## Follow-up: protected files, same day

By reading only.

1. **`ci/web-storage-targets.ron`: a one-off exception to G2.** `euc_renderer::CardFeature` is added to the feature
   list by hand, and `web-storage --update` does the rest instead of `--full`. The two card pipelines have fixed
   layouts, and the branch adds no other pipeline label or layout. After `git fetch origin main`, `--update` and
   then plain `web-storage` pass, and `renderer.cards` and `renderer.cards.on_top` are in the file. `--full` stays
   due at the next rendering done sweep.
2. **`ci/code-pins/allow.ron`: accept** the five rows for game-made sounds. The `Fill.decoder` row also says that a
   `SourceDecoder` pins its game source itself.
3. **Shader hashes: accept all three constants** (`STANDARD_OPAQUE_HASH`, `VT_HASHES_REND_41`,
   `STANDARD_HASHES_BEFORE_VT`). This replaces "only that test" in ruling 2. The dumps of the twelve standard modules
   differ only by REND-66, MAT-25 and UI-46. The comment on `STANDARD_OPAQUE_HASH` names its causes.
