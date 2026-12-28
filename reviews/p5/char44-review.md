# CHAR-44 review: cloth sheen (2026-12-27)

Decision Maker (delegated by the project owner). Read: `/tmp/char44` (`src_sheen.rs`, `tests_sheen.rs`, `diff.txt`,
three pictures), against the CHAR-44 section of `docs/game-engine/build/rendering/character-rendering.md`. I ran my
own quadrature and drew my own spheres, both on the CPU. I built nothing and ran none of the engine's tests; that
they pass is the builder's report.

**Ruling: the code is accepted, with one required fix, F1. The look is accepted at sheen roughness 0.5 and 0.7, and
refused at 1.** The fault at 1 is in my formula's range, not in the build. F1 shortens the range to 0.5 to 0.8.

## 1. The code: accepted, with F1

**My quadrature.** I took the text of `CLOTH_WGSL` from `src_sheen.rs`, and of `brdf_cos` from `BRDF_WGSL`, and turned
it into Python by a script, so the formulas are the shader's own lines. The rule is Gauss-Legendre in the polar angle,
split into three near grazing, not the test's midpoint rule.

| Check | Result |
|---|---|
| `cloth_albedo` less the lobe's own share, 11 parameters by 29 cosines from 1e-4 to 1 | 0.0047 to 0.0639, never below |
| Greatest `cloth_albedo` | 0.942 |
| White furnace, 3,000 cases, surface roughness 0.2 to 1, coloured bases included | none passes `max(1, standard)` |
| Swapping view and light, over 1e-3 from the horizon | same within 2e-14, relative |

The largest total was 1.017, where the standard model alone gives 1.031: a white base at surface roughness 1.

**Read and found right:**
- `cloth_roughness`: taking 1 away after the conversion is accepted. Parameters 0, 1, 64 and 127 give 0.7, 0.5, 0.75
  and 1. The rest of the WGSL is the plan's.
- The slot is written after the part maps. A skin, eye or teeth word is kept, and a translucent part gets no sheen.
- The sheen is looked up by the character's own part, and goes when the character does. `DRAW_WORDS` does not change.
- `euc_engine_mcp` hands its tools the characters' models and the leaf, from the lists the client uses.
- The tests are the plan's. The CPU twin is held to the shader's pixels, so the energy tests speak for the shader.

## 2. The look

- **0.5 (narrow): accepted.** Black and red read as velvet: deep in the middle, a soft pale edge, no highlight.
- **0.7 (wool): accepted.** The edge is wider and softer. It reads as felt or wool.
- **1 (bloom): refused.** Black and red show a small pointed dark spot where a highlight would be, like a pinhole or
  a dimple, and the rest looks dusty. Fabric does not do that, and the spot would slide over a moving cape.
- **White** hardly changes at any setting. That is right: white cloth is already as bright as its fuzz.
- Nothing reads as plastic. At amount 1 the edge is nearly white even on red, a little dusty but still velvet. 0.5 is
  the more natural amount for most cloth, as the docs say for wool.

**Why the spot.** Near the half-way direction the lobe grows as the sine of the angle to the power `1 / r²`. At 0.5
that power is 4 and the middle is broad and flat. At 1 it is 1, which is a point. I drew the black and red spheres
from the shader's text at 0.5, 0.7, 0.75, 0.8, 0.85, 0.9 and 1. Up to 0.8 the middle is a soft dark area; from 0.85 it
draws together into a spot.

## Required

**F1. The sheen's roughness runs from 0.5 to 0.8.**
- `cloth_roughness`: `0.5 + (f32(p) - 1.0) / 420.0`. Parameter 0 still means 0.7.
- `ClothSheen::param`: clamp to 0.5 to 0.8, times 420. The doc of `roughness`: "0.5 a narrow edge to 0.8 an even bloom.
  Clamped to that range." `sheen.rs`'s module docs say why it stops at 0.8.
- `the_roughness_goes_in_the_parameter`: 0.65 gives 64, and 0.8, 1 and 9 give 127. The twin in
  `a_lit_garment_matches_the_twin` decodes the same way. The quadrature tests keep their range up to 1: `cloth_albedo`
  does not change, and holds over the shorter range too.
- `shots`: "bloom" is 0.8. Take the three pictures again and put them with this review. They need no new look check
  if 0.8 shows a soft dark area with no point in it. If it shows a point, bring it back.
- The CHAR-44 section: the API's doc, the WGSL, the last line of "Built", and a line that this review changed the range.

## Before the merge

- The whole suites in Done when, `EUC_RHI_WEB_PROFILE=1`, the merge check and web storage. If web storage wants a
  changed `web-storage-targets.ron`, bring me the diff: my approval for CHAR-51 does not cover it.
- Id 5 checked against `main`.
- No golden moves. One that does is a fault, as the plan says.

## Suggestion

- S1. `drop_coverage` drops maps and sheen too now. `drop_part_looks` would say so.
