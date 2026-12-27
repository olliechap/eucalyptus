# CHAR-51 ruling: two-sided character parts draw both sides (2026-12-27)

Decision Maker (delegated by the project owner). Read: `euc_char_render/src/feature.rs` and `parts.rs` at
`1bbe5c07`, `gbuffer_pixel` in `euc_renderer`, `engine/ci/web-storage-targets.ron`, and `landing_side` and
`landing_ticks` in `/tmp/cape2`. I built and ran nothing.

**Ruling: the finding is right. Fix it as its own package, CHAR-51, which lands before CHAR-41. Crowd bodies are
out, as the outline CHAR-52. The proposed tests need six more.**

## The finding

The code agrees with it. `char.gbuffer` always culls back faces, `Draw::two_sided` is read only by the translucent
path, and the depth pipelines cull nothing. In the strips the cape is gone for the ticks before and at touchdown
with its shadow still on the ground, then comes back as a thin edge and widens. That is a sheet turning its
undrawn side to the camera. The renderer's own scene draws already honour the flag, so characters are the exception.

**D1. Its own package, before CHAR-41.** It changes every opaque or alpha-cut character part with a two-sided
material, hair cards included, not only garments, so it needs its own tests and its own line in the plan. It may be
a separate commit on the same branch, as long as it comes in no later than CHAR-41.

**D2. A second pipeline, not culling off for all.** One-sided parts keep the pipeline they have. The proposal's
way is right: same shaders, layouts, targets and depth, and `CullMode::None`.

**D3. Crowds are out.** They have four culled pipelines, and impostors besides. They are drawn from 22.7 m, no
garment is simulated there, and CHAR-41's look does not need them. CHAR-52 holds it. An ECS character at the crowd
LOD that is not a crowd member still draws through `char.gbuffer`, so CHAR-51 covers it.

**D4. The protected list: approved in advance**, if the diff of `engine/ci/web-storage-targets.ron` keeps to this:
- Written by `cargo run -p xtask -- web-storage --update` on the combined code, never by hand.
- `char.gbuffer.two_sided` is the only new pair, with the same signature as `char.gbuffer` (`35d8db` today). No
  pair goes, and every `tests` entry is still there. Tests may be added, and counts and times in comments may change.
- `exempt`, `exempt_crates`, `features`, `profile_absent` and `web-storage-allow.ron` are unchanged.

Anything else comes back for a ruling.

## What this changes in `char41-review.md`

I missed this fault, and part of what I wrote about the first strips is wrong. The inner side of the cape was never
drawn in them, so:
- The gaps and loose specks in the running shots are not explained by a thin sheet at 300 pixels. At least some
  are likely to be this fault.
- The dark areas I called the inner side are the outer side in shade. My reading of the small patches as the cape
  passing through itself is withdrawn. C1's "Still open" line stays, because `self_collision` is off by default,
  but without "seen in the pictures".
- **No strip carries over.** Standing, walking and stop are shot and judged again with the rest. The body check
  too: a cape whose inner side was missing could not show every crossing.

The code's acceptance stands: the fault is in the draw, and CHAR-41 did not touch it.

The work packages, CHAR-51 and the outline CHAR-52, are filed in
`docs/game-engine/build/rendering/character-rendering.md`.
