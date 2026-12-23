# P5 rendering batch: sign-offs (2026-12-23)

Decision Maker (delegated by the project owner). Covers WPART-42, WPART-41, VFX-17, ENV-09 and ENV-07 at
`6e508cd45`. Judged by reading the code, tests and images; nothing was built or run.
Every approval but the first entry is the Decision Maker's, delegated, not Ollie's. Nothing here marks a
package `done` or replaces the full gate.

**Approved by Ollie** (decision card, 2026-12-23): the eight re-blessed distant building goldens
(WPART-42) and `city_rain.png`, `city_snow.png` and `wetness_debug.png` (ENV-09).

## Rulings
**1. Ocean goldens: all three approved, one with a known defect.**
- `ocean_noon`: the glint sits 40 degrees below the horizon, where a sun 40 degrees up mirrors. Glitter is
  sparse further out because the sea has no short waves yet (ENV-32).
- `ocean_sunset`: the sun's path is under the sun, crests hide troughs, and the sea to the sides is cooler.
- `ocean_shore`: sand to teal to blue with depth, and the rocks stand in the water with their shadows
  on the bed. **There is a straight line about 25 pixels from the top** where teal turns blue: mean green
  goes from 136.7 to 142.7 of 255 over two rows, and barely changes on either side. It is not in the scene,
  whose bed falls evenly to 14 m. Cause: ruling 8a. It is small, no test bound is broken, and the
  image still guards the rest, so it is approved as the reference until ENV-36 re-blesses it.

**2. Layer edge `("euc_env_render", "euc_env_water")`: approved** (architect check, delegated). It is the
edge D8 of `env07-ruling.md` asked for, it runs from the renderer to the shared crate, `euc_env_water`
gains no dependency, both crates belong to one module spec (ENV-D4, ENV-D5), and the comment says so.

**3. `engine/ci/web-storage-targets.ron`: ENV-09's change approved; the regenerated file is approved in
advance (qa-lead check, delegated) if its diff keeps to this.** ENV-09's adds three tests and 12
pipeline pairs, and drops nothing. For the new diff, against `6e508cd45`:
- It is written by `web-storage --update` on the combined code, never by hand.
- Every one of the 78 `tests` entries is still there. `--update` cannot drop one, so a missing entry
  means another mode was used: not approved.
- `exempt`, `exempt_crates`, `features` and `profile_absent` are unchanged. `web-storage-allow.ron` is
  unchanged and empty, so no pipeline has more than 8 storage buffers in a stage.
- The pairs must now include `env.ocean_copy` and `env.ocean` (4 storage buffers in its fragment stage,
  forward lighting's), a `_pixel` particle pipeline, and `world.hlod` with a new signature.
- The only pair that may go is `world.hlod#c57fa3`, whose layout gained the atlas group.
  `world.hlod.shadow` and `world.hlod.shadow_fade` keep theirs.
- Header, times and comment order may change. Anything else comes back for a ruling. If `main` changes
  this file too, regenerate it.

**4. World source file: approved. WPART-15's check on the version 2 manifest tables: signed off.**
- *Source file.* The new lists are optional, unknown fields are refused, `cell` keeps its old spelling,
  and a file without rooms gives the manifest it gave (`a_world_without_rooms_keeps_its_manifest`). Every
  D3 refusal has a case, names its object, and writes nothing. No migration is needed.
- *Manifest.* I read the reader field by field. Offsets do not overlap, padding must be zero, lengths are
  summed in `u64`, ids ascend, the host must be the cell the bounds assign to and be in the cell table,
  portals must join interiors that exist, and version 1 is refused by its version. The builder has a test
  for each refusal, any order gives the same bytes, and the fuzz seeds include both tables.
- *Limit accepted.* The damaged-table test proves the reader never panics, not which check fires.
- WPART-15 stays `review`: its D9 ties `done` to WPART-39, which is `todo`. WPART-41 waits for WPART-15.

**5. `euc_materials` API for VFX-17: approved** (materials owner and shared shader check, delegated).
`LitPerPixel` is the last variant; other lighting modes and domains keep their text and hash, by test; no
layout or budget changes; a stage without a pixel part falls back to `Lit`; bad entry names, groups and
`_pixel` stage names are refused. `pixel` and `allow_per_pixel` break callers that build a stage or call
`particle_draw`, at compile time and with an obvious fix (`pixel: None`, `false`). Say so in the PR.

**6. Objects under the sea culled: confirmed, and wider than reported. Filed as GEOM-33, not a blocker.**
`geometry.hzb` is built at `PostOpaque` from `gbuffer.depth`, after the sea has written it, and next
frame's first pass tests against it. The second pass brings an instance back because its own pyramid is
built at `MaterialClassify`, before the sea. **Three culls have no second pass, so the default setting
does not save them:** impostor groups of 256 placements or more, instances past their impostor distance
(`culling.rs` returns before the candidate list), and meshlets under the `visbuffer` pipeline.
Not a blocker: a sea is opt-in and new, so nothing that worked breaks; `euc_client` adds no
`CullingFeature`; mesh instances are right by default. The docs must state the true limit now.

**7. Particles and the sea: confirmed. Filed as VFX-29, not a blocker.** `VfxFeature::uses` names only
`Translucency`, while its simulation reads `gbuffer.depth` and `gbuffer.normal` at `Lighting`, where the
sea now modifies both. Nothing orders the two, so the earlier-added builds first. `euc_client` adds
the environment first, so particles there collide with the sea, which is the right behaviour. Adding VFX
first, or a later feature that writes the G-buffer at `MaterialResolve`, makes them fall to the bed.

**8. ENV-07's departures: all three accepted.**
- a. *Three tries on the depth copy.* The colour is still one read, as D7 says, and it is better than the
  straight look. But it does not remove the hard line, as the Built text suggests. `ocean_reach` refuses a
  plane further along the ray than the bed pixel it came from, and on a shelving bed seen low that is the
  right plane. A 2D model of the shore scene fails from 82 to 102 m, taking 21 m of water for 15.5 m, and
  that is where the line is; without the limit the model is right throughout (ENV-36). The tries cost up to
  about 26 texel reads a pixel, for VER-20 to time.
- b. *Reflections lifted by the lost slope.* `sqrt(r.y^2 + 2 alpha^2)` is the right root mean square for a
  mean square slope of `alpha^2` shared by two axes, and it is nothing on a calm sea.
- c. *Two unit tests in `ocean_gpu.rs`.* The names, points and bounds are the ruling's; the WGSL is private.

**9. Person checks.** Signed off here: every check in rulings 1 to 5. Still open, because no agent can do
them, and carried: a real GPU run of all five packages, a moving camera over distant atlas proxies, a wet
city at night, and the sea's look (VER-23); VFX-17's fragment cost, water shading and wetness pass times
(VER-20). An open check in these packages now means only those. A later re-bless is a new check.

## Change before the merge (docs only)
`xtask plan` does not read `**Still open:**` or `Person checks:`, so three packages' checks were invisible.
1. `build/world/world-partition.md`. In WPART-41 and WPART-42, `**Still open:**` becomes `Still open:`.
   - WPART-15 and WPART-41, the tables' bullet: `- Person check: (Delegated, Decision Maker, 2026-12-23:
     met, reviews/p5/rendering-batch-signoffs.md 4.) The MWMF v2 interior and portal tables.`
   - WPART-41, the source file bullet: the same prefix, before "The world source file's ...".
   - WPART-42: the goldens bullet gains "Approved by Ollie, 2026-12-23." The camera bullet starts
     `- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23.) A moving camera ...`.
2. `modules/world/world-partition.md`, Data formats, after "(counted in budget below).": "Version 2 adds
   `interior_count` and `portal_count` (u32 each) to the header, then after the dependencies an interior
   table (80 B each) and a portal table (72 B each), both ascending by id (WPART-15)."
3. `build/rendering/vfx.md`, VFX-17: `Person checks:` becomes `Person check:`. Its bullets start
   `(Delegated, Decision Maker, 2026-12-23: carried to VER-23.)`, `(... carried to VER-20.)` and
   `(... met, reviews/p5/rendering-batch-signoffs.md 5.)`, in that order.
4. `build/rendering/environment.md`. ENV-09 goldens: `- Person check: (Approved by Ollie, 2026-12-23: met.)
   ...`. ENV-07 goldens and edge: `(Delegated, Decision Maker, 2026-12-23: met, <this file> 1.)` and `2 and
   3.)`. Both real GPU bullets: `(Delegated, Decision Maker, 2026-12-23: carried to VER-23.)`.
   - ENV-07 Built, after "where the look was rejected.": "A fainter line remains where a shelving bed is
     seen low (ENV-36)."
   - ENV-07's last Still open bullet: "- Culling's pyramid holds the sea, so what lies under it can vanish:
     mesh instances with `geo.two_pass_occlusion` off, and at any setting impostors culled on the GPU,
     instances past their impostor distance, and `visbuffer` meshlets (GEOM-33)." Add: "- Particles
     collide with the sea only when the environment builds before VFX, as `euc_client` adds them (VFX-29)."
5. `modules/rendering/environment.md`, ocean Limits: replace the "Culling's occlusion pyramid ..." sentence
   with those two bullets' text and "A shelving bed seen low shows a faint line (ENV-36)."
6. `docs/guide/water.md`, "What to avoid": the last sentence becomes "With `CullingFeature`, keep
   `geo.two_pass_occlusion` on, and do not put impostors or meshlets under the sea: they can vanish
   (GEOM-33). Add the environment before VFX, or particles fall through the surface."
7. File the three packages below. Then `check-plan`, and the full gate on the tree that lands.

## New packages (numbers free here and in the fetched remote branches; check open branches again)
### GEOM-33 The sea does not cull what lies under it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GEOM-03, GEOM-23, ENV-07 | todo |

**Scope.** Filed by `reviews/p5/rendering-batch-signoffs.md` 6; expand before starting. The pyramid kept for
the next frame is built from the opaque scene's depth, without the sea. Expansion picks the route: the sea
already copies that depth (`env.ocean_depth`), but under `visbuffer` the culling feature builds before the
environment, so a name the sea creates is not there to look up; and a build at `MaterialResolve` must
still follow the late draws. Gates, over 8 frames with a box, an impostor group of 256, an instance past its
impostor distance and a `visbuffer` meshlet mesh, all 6 m under a calm sea: each draws in every frame, with
`geo.two_pass_occlusion` on and off; a still scene's `CullStats::late` returns to 0; with no sea every
existing golden and cull count is unchanged. Removes the limit from the spec and `docs/guide/water.md`.
**Spec.** [geometry.md](../../modules/rendering/geometry.md) (Culling).

### VFX-29 Particles meet the sea in any feature order

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XS | ENV-07 | todo |

**Scope.** Filed by `reviews/p5/rendering-batch-signoffs.md` 7. `VfxFeature::uses` also declares
`UseKind::Read` of `GBUFFER_DEPTH` and `GBUFFER_NORMAL` at `InsertionPoint::Lighting`. Gates: with the
environment and VFX added in either order, a falling particle with depth collision rests on a calm sea and
not on the bed 5 m below; the client's features still order without a contradiction; no golden moves.
**Spec.** [vfx.md](../../modules/rendering/vfx.md), What to build 16.

### ENV-36 No line where a shelving bed is seen low

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ENV-07 | todo |

**Scope.** Filed by `reviews/p5/rendering-batch-signoffs.md` 8a. In `ocean_through`'s tries, a plane is no
longer refused for being further than its own bed pixel; the check that the bed is seen where the plane puts
it stays. Gates: a calm sea over a bed falling 1 in 8 to 14 m, seen from 9 m up, has a water path within 10%
of the exact one at every pixel from 20 to 150 m; ENV-07's other tests pass unedited. Re-blesses
`ocean_shore.png` only, a new check.
**Spec.** [environment.md](../../modules/rendering/environment.md), "Water".

## Added after the merge of `main`
**10. `city_rain.png` and `city_snow.png` re-blessed on `cf4be711e`: approved** (Decision Maker, delegated,
2026-12-23). This is the new check ruling 9 asks for; the owner's approval above was of the older pictures.
Judged from the pictures, the shader change and the reported test figures; nothing was built or rendered.
- *Measured before this ruling.* FLIP mean 0.0270 (rain) and 0.0256 (snow) against the old pictures. With
  LGT-56's line of the resolve put back, 0.0001 and 0.0005. The 13 other tests in `wetness.rs` pass.
- *The walls are LGT-56 doing its job.* Seen from above, a wall's reflected direction points below the
  horizon, so the old code gave it only the dark lower hemisphere. At roughness 0.7 to 0.9 the lobe also
  sees 0.2 to 0.43 of the sky. In nits, the walls' gain is in the ratio 1 : 1.2 : 1.6 (red, green, blue),
  against 1 : 1.23 : 1.64 for upper less lower sky, and its size is a reflectance of 2 to 7%, strongest at
  grazing angles. A defect in the wetness pass would not follow the sky's colour and the angle.
- *What ENV-09 guards has not moved.* The sky is identical, sampled road and pavement stay within 1 of 255,
  and puddles, wet film, snow cover and shadows look the same.
- *One correction: not all of it is LGT-56.* The largest snow difference (17 of 255) is about 25 single
  pixels along the kerbs. They gain some 430 nits of white, which is sun and not sky, and rise towards their
  lit neighbours. That fits LGT-57, which removes dotted contact shadows. It is inferred from the colour, not
  isolated by a run; it fits the 0.0005 left over, and it is an improvement.
- *Conditions.* The bound stays 0.01. Only these two files change: `wetness_debug.png` and every other golden
  keep their bytes. The approved files begin `044ebeb2` (rain) and `d2bf1654` (snow) in SHA-256; they
  were already in the working tree when this was written. Different bytes, or another cause, is a new check.
  The full gate still runs on the tree that lands. ENV-09 stays `review`, and ruling 9's checks stay carried.
