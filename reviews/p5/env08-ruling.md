# ENV-08 Lakes, pools and rivers: expansion ruling (2026-12-23)
Decision Maker (delegated by the project owner). ENV-08 is an outline (P5, L, `todo`). Read on `4171456cd` (main plus PR 1146). The
engine was not built or run; numbers marked *modelled* are from small scripts. Highest ids in use: ENV-36, GEOM-33, VFX-29. The need: a
flat lake with a colour, moving ripples, sky and lamp reflections and a height the game can move; then rivers.

**Ruling: split.** All of it runs in a four-core container with lavapipe, one session and one commit each. Each package below is filed
with the usual table.

| Order | Package | Size | Can start |
|---|---|---|---|
| 1 | VFX-29 particles in any order; ENV-36 no line on a shelving bed; ENV-37 a water level the game can move | XS, S, S | now, in parallel |
| 2 | **ENV-38 Lakes and pools, drawn** (the flat lake) | M | after ENV-36 and ENV-37 |
| 3 | GEOM-33 what lies under water is not culled | M | after ENV-38 and its own ruling |
| 3 | ENV-39 The shore in the water, and water for phones | M | after ENV-38 |
| 4 | ENV-08 Rivers, drawn | L | after ENV-39 (same files) |

## Findings
- `WaterWorld` answers lakes, pools and rivers, but a level is fixed: the only way to move one is to `remove` and `insert`, which also
  changes the answer for past ticks, so a rollback would misread.
- No engine code owns a `WaterWorld`; the game holds it. In `ocean_gpu.rs` only the grid and the waves are the sea's; the shading is any
  water's. Its fragment stage has 4 storage buffers, of 8 allowed.
- `fwd_direct` already gives glints from every local light near the pixel, unshadowed, up to the light's range.
- **Defect 1.** With `show_sky(false)` the sea still mirrors the analytic sky, which is not drawn (`ocean_sky` never reads
  `params.flags.x`).
- **Defect 2.** The sea ignores a sky cubemap the game gave lighting (`set_sky_cubemap`), which every other surface mirrors.
- **ENV-36 is worse on a lake.** *Modelled*, `ocean_reach`'s limit gives up to 36% error on the sea's shore scene (82 to 98 m), 46% on a
  60 m pond seen from 1.7 m, and 384% on a 200 m lake from 1.7 m (4.5 to 12 m). Without the limit every case is within 1% at 720 rows.
- `VfxFeature::uses` names only `Translucency`, as VFX-29 says. `euc_client` adds no `CullingFeature`, so GEOM-33 touches only games
  that add culling themselves.

## Decisions
D1. **Prerequisites.** ENV-36 comes first: every lake shore would show it. VFX-29 comes first: it is tiny and lakes sit where effects
are. GEOM-33 does not block the lake (culling is opt-in and the sea has the same limit) but is in this stream, after a ruling of its own
to pick the route.
D2. **What a game writes.** Everything in the `WaterWorld` draws itself through one call a frame. No atmosphere, terrain, streaming,
material or mesh is needed.
```rust
let mut water = WaterWorld::new(60)?;
water.insert(LAKE, WaterBody::lake(outline, 1.5, 3.0))?;            // [x, z] corners, level, depth
env.set_water_look(LAKE, Some(WaterLook::tinted([0.10, 0.16, 0.12], 2.5))); // optional
water.set_level(LAKE, 3.0, tick, 20 * 60)?;                          // rise over 20 s
env.draw_water(&water, tick, alpha);                                 // every frame
```
`draw_water` also hands over the sea, so `set_ocean` stays only for callers who want the sea alone.
D3. **A moving level is part of the queried surface.** Each body but the ocean has a *rise*, metres above its authored surface: a list
of `(tick, rise)` keys, straight lines between them. It is evaluated from the tick alone with IEEE basic operations, so client and
server agree to the bit after the same calls. A river takes the same call. Up to 128 keys are kept (one a tick is a second at 128 Hz,
against the 250 ms netcode rewinds), so a rollback reads what it read. Drawing asks for the rise at `tick + alpha`; on a straight line
that is the interpolation between the two ticks, so nothing is guessed.
D4. **`WaterQuery` semantics: approved (delegated)**, on these terms. A body never moved gives today's bits, and every existing test and
bench passes unedited. For a moved body: the surface is raised by the rise; `flow_mps.y` gains the rise's speed, since the field is the
water's velocity at the surface; `depth_m` gains the rise; and where a negative rise takes the authored depth to 0 or below there is no
water. `has_water` and `bodies_in` take no tick, so their bounds cover every key kept. Nothing else about the query changes.
D5. **Ripples are drawn only.** Lakes answer flat. A ripple cannot move a boat and would cost every server query. So the drawn surface
is exactly the queried level, and only its normal moves.
D6. **What ripples are.** Sixteen sine waves on the normal, no texture, so nothing tiles. Five octaves down from the longest wave `L`;
wave `i` has wavelength `L * 2^(-5 (i + 0.8 fract(0.7548776662 i + 0.13)) / 15.8)`, direction `1.2 (2 fract(0.6180339887 i + 0.37) - 1)`
rad from the wind's, phase `TAU fract(0.5698402910 i + 0.71)`, equal slope, and the sea's own speed for its length. Phases form in `f64`
from the body's own origin by `waves_at`'s arithmetic. *Modelled*: the pattern matches a shifted copy of itself at most 0.79 anywhere
from 4 `L` to 200 m; six waves reach 0.99 and visibly weave, so every tier keeps sixteen. Near, single ripples show. Far, each fades
from 4 to 2 pixels long and its slope goes into the roughness, as the sea's do, so a far lake is a sheen with no shimmer.
D7. **Look, per body.** `WaterLook` holds what the sea's look does plus ripples, how much sky it sees, and whether it is drawn.
`tinted(color, clarity_m)`: with `C` the colour (0 to 0.95) and `M` its largest channel, extinction is `3 / clarity_m * (2 - C / M)`,
scattering `C` times that, absorption the rest. So 5% of the light is left after `clarity_m` in the clearest channel.
D8. **Reflections: sky and lamps now.** The mirrored sky is, in order: the environment's captured cubemap under the conditions
`build_ocean` has; a cubemap in lighting that is not the environment's own (which can be stale); the analytic sky if shown; else
`fwd_ambient_radiance`. The first three are scaled by `WaterLook::sky`, the rest of the share coming from `fwd_ambient_radiance` (a pool
indoors). The sea takes the same order, fixing defects 1 and 2. Lamps are `fwd_direct`, unchanged. The far bank and lit windows need
screen-space reflections: ENV-39.
D9. **Shared code.** The shading half of `OCEAN_DRAW_WGSL` becomes shared text that both draws include, over a private medium each fills
in; nothing is copied. One `env.ocean_copy` a view serves both. A new pass, `env.water`, runs right after `env.ocean`, with the same
targets and depth writes, so sky, fog, clouds and particles see lakes as surfaces.
D10. **Geometry.** A lake is its outline, triangulated once by an in-house ear clipper and kept on the GPU; the level is a uniform, so
moving it uploads no mesh. The depth test cuts the shore, so an outline should run past the shore to where the highest level reaches.
Lakes also draw in orthographic views (there is no horizon to reach, and isometric games need them); the sea still does not.
D11. **Several bodies.** The depth test settles bodies at different heights. Where two overlap in plan and stand within 2 cm, the one
that loses in `WaterQuery` is drawn 2 cm below the other, so they never flicker. Where the loser stands higher, it shows although the
query names the other: a stated limit (ENV-42). An eye under a lake sees what an eye under the sea does; murk is ENV-10's.
D12. **Rivers need no cook.** The mesh carries the spline's across, current and depth, and the shader evaluates the query's own
parabola; a cooked map would hold the same numbers less precisely. Currents round rocks need a flow map that `WaterQuery` reads too:
ENV-41. A river can be steep but never vertical: a waterfall is two rivers with an effect between them, and white water is ENV-40.
D13. **Flowing ripples** live in world space, so bends do not stretch them. The current carries two copies of the pattern, each for a
period `T = clamp(0.6 * min(half width / speed), 0.5, 8)` s and reset while its weight is 0. Stretch reaches at most `T * speed / half
width`, 0.6 unless the 0.5 s floor holds, and there the weight is 0. The mix is divided by `sqrt(a^2 + b^2)`: *modelled*, mean square
slope stays within 4% through the cycle, against a pulse to 49% without.
D14. **Browser.** No new storage buffer, compute pass, crate or layer edge. Bodies go in one uniform block, at most 64 a view (592 bytes
each, 37,888 of 65,536), nearest first. Passes exist only when a body is in view. The cheap tier is ENV-39's.

## Edits to ENV-36 and GEOM-33
- **ENV-36** gains: if no try lands, the path is held to the straight distance. Gates also: ponds of 60 m (sides 1 in 4, 3 m deep) and
  200 m (1 in 3, 6 m), seen from 1.7 m up, within 10% of the exact path at every pixel over at least 10 cm of water in a view 720 rows
  high (at 128 rows there are too few pixels to find a far bed's plane). `ocean_shore.png` stays its only re-bless.
- **GEOM-33** depends on ENV-38 too, and every gate runs over a lake as well.

## ENV-37 A water level the game can move
Milestone P5; size S; depends on ENV-02; status `todo`. **Goal.** A game raises or lowers a lake, pool or river while playing, and every
machine agrees at each tick.
**Read first.** This ruling D3, D4; `euc_env_water/src/{lib,body,world}.rs`; module spec "Water", Human review required.
**Change.** Those files and `tests/water.rs` (new tests only); docs.
**API.**
```rust
pub struct RiseKey { pub tick: u64, pub rise_m: f64 }
impl WaterBody { pub fn lake(outline: Vec<[f64; 2]>, level_m: f64, depth_m: f32) -> Self; pub fn pool(..same..) -> Self; }
impl WaterWorld {
    // From the rise at `at_tick`, straight to `rise_m` over `over_ticks` (0: at once). Later keys go.
    pub fn set_rise(&mut self, id: WaterBodyId, rise_m: f64, at_tick: u64, over_ticks: u32) -> Result<(), WaterError>;
    pub fn set_level(..the same, level_m..);                          // to a world height; lakes and pools
    pub fn rise_m(&self, id: WaterBodyId, tick: u64, alpha: f64) -> Option<f64>;
    pub fn rise_keys(&self, id: WaterBodyId) -> &[RiseKey];           // for saves and late joiners
    pub fn set_rise_keys(&mut self, id: WaterBodyId, keys: &[RiseKey]) -> Result<(), WaterError>;
}
// WaterError gains UnknownBody(id), CannotMove(id) (the ocean; a river's `set_level`), BadRise.
```
**Steps.** Keys and `rise_m`; the hit and bounds; tests; docs.
**Tests.** Every existing test and bench unedited, and:
- `an_unmoved_body_gives_the_same_bits`, also after moving away and back to a rise of 0.
- `a_level_moves_in_a_straight_line`: each tick is the formula's bits; the last tick is the target within 1e-12 m; `alpha` equals the
  mix of the two ticks within 1e-12 m and is clamped; `flow_mps.y` is rise over time.
- `a_rollback_reads_what_it_read`: `set_rise` every tick for 1,000 ticks; the last 64 ticks re-read, then replayed with the same calls,
  give the same bits, by `sample` and `sample_batch`.
- `a_late_joiner_agrees`: a second world given `rise_keys` answers every kept tick alike.
- `a_drained_body_is_dry`, and a falling river narrows to where its authored depth exceeds the fall. `has_water` is never false where a
  sample at a kept tick finds water. Each refusal: an unknown body, the ocean, a number that is not finite, keys out of order or over
  128.

**Settings.** None. **Done when.** `cargo test -p euc_env_water`, `xtask ci`; status `review`. **Review.** Person check: the semantics,
met in advance by D4 if its terms hold. The sign-off confirms them.

## ENV-38 Lakes and pools, drawn
Milestone P5; size M; depends on ENV-07, ENV-36, ENV-37; status `todo`. **Goal.** Every lake and pool in a `WaterWorld` is on screen at
its queried height, with its colour, ripples, the sky and lamps in it, in any 3D game, native or browser.
**Read first.** This ruling D2, D5 to D11, D14; ENV-07's `Built`; `euc_env_render/src/{ocean,ocean_gpu,feature}.rs`;
`forward_light::twin`; `docs/guide/water.md`.
**Change.** `euc_env_water`: `body.rs`, `world.rs`, `lib.rs` (accessor; the outline becomes an `Arc`). `euc_env_render`: `water.rs`
(look, ripples, triangulation, uniform, CPU twin), `water_gpu.rs` (shared shading, pass), `ocean_gpu.rs` (uses the shared text),
`feature.rs` (short hooks), `lib.rs`, `tests/water.rs`, two goldens; `web-storage-targets.ron` by its tool. Nothing in `euc_renderer`,
`euc_lighting` or `euc_client`.
**API.**
```rust
// euc_env_water
pub struct StillSurface { pub id: WaterBodyId, pub kind: WaterBodyKind, pub priority: i16,
    pub outline: Arc<[[f64; 2]]>, pub level_m: f64 }
impl WaterWorld { pub fn still_surfaces(&self, tick: u64, alpha: f64) -> impl Iterator<Item = StillSurface> + '_ }
// euc_env_render
pub struct Ripples { pub slope: f32 /* rms, 0 to 0.2 */, pub length_m: f32 /* longest */, pub toward: Vec2 }
pub struct WaterLook { pub absorption_per_m: [f32; 3], pub scattering_per_m: [f32; 3], pub roughness: f32,
    pub ripples: Ripples, pub sky: f32 /* 0 to 1 */, pub visible: bool }
impl WaterLook { pub fn lake() -> Self; pub fn pool() -> Self; pub fn tinted(color: [f32; 3], clarity_m: f32) -> Self; }
impl EnvironmentHandle {
    pub fn draw_water(&self, water: &WaterWorld, tick: u64, alpha: f64);
    pub fn stop_drawing_water(&self);
    pub fn set_water_look(&self, id: WaterBodyId, look: Option<WaterLook>); // None: its kind's; the sea has its own
    pub fn undrawn_water(&self) -> Vec<(WaterBodyId, &'static str)>;  // and why
}
```
`lake()` is `tinted([0.10, 0.20, 0.16], 4.0)`, ripples 0.05 and 2 m; `pool()` is `tinted([0.15, 0.40, 0.45], 25.0)`,
0.02 and 0.8 m; both roughness 0.05, sky 1. Bad numbers are cleaned as `OceanLook`'s are. An outline that crosses itself is answered but
not drawn, and `undrawn_water` says so. A lake's own reflection fades in over its first 2 cm of water, so the shore is not a hard line.
**Steps.** 1. Shared shading text, the sea's goldens and tests passing before anything else is added. 2. Accessor, triangulation. 3.
Ripples and their twin. 4. The pass, both projections. 5. Sky order and lamps. 6. Goldens, guide.
**Tests.**
- Triangulation, seeded outlines of 3 to 4,096 points, both windings, concave: triangle areas sum to the outline's within 1e-9 of it, no
  vertex is added, all face up. 65,536 points: at most 64 containment tests a point (a count, not a time).
- `the_drawn_lake_is_the_queried_lake`: depth against `WaterQuery` within 60 m, 1e-3 m at most, still, half way through a rise at
  `alpha` 0.5, and at 90 km. Drawn or not agrees with `sample` but within one pixel of the outline.
- `ripples_keep_their_slope`: over 100,000 points the rms slope is the asked one within 2%; kept plus lost variance is the whole within
  1e-4 at any pixel size; shader within 1e-3 of the twin.
- `ripples_do_not_repeat`: `mean cos(k . d)` at most 0.85 for shifts of 4 `L` to 200 m, 5 cm by 1 m apart.
- `the_far_lake_is_still`: beyond 200 m from 1.7 m up, two frames a third of a second apart differ by at most 0.5%.
- ENV-07's Beer-Lambert (2%) and Fresnel (0.002 of the fit) checks on a lake with ripples 0, in both projections. Deep, seen straight
  down and less the reflection, tinted water keeps `C`'s channel ratios within 2%.
- `a_lamp_glints_where_it_should`: dark sky, ripples 0: brightest pixel within 1.5 of the mirror point, pixels within 2% of
  `twin::local`; none past the lamp's range. With ripples 0.05, seen 10 degrees low, the streak is at least twice as long as it is wide.
- Sky: gradient and plain analytic; sky off gives lighting's hemisphere within 2%; a game's cubemap is mirrored; `sky: 0` takes none;
  ENV-07's stale-capture test unedited. The sky-off and cubemap cases on the sea too.
- Two lakes 1 m apart in height, two within 2 cm (no pixel changes winner over 30 frames), 100 bodies draw the nearest 64, an eye below,
  `no_water_draws_the_same_bits`, and every buffer freed by `forget_view`, `remove` and `destroy`.

**Goldens.** Two new: `lake_day.png` (analytic sky, 1.7 m up, a bed cutting the outline) and `lake_lamps.png` (night, three lamps). FLIP
mean 0.01. No existing one is re-blessed. **Settings.** None. **Done when.** Both crates' tests, `cargo check` of the client for wasm32,
`xtask ci`; status `review`.
**Review.** Person checks: the two goldens; `WaterWorld`'s accessor; web storage targets (pair `env.water`, at most 4 storage buffers);
a real GPU (VER-23); shading time (VER-20).

## ENV-39 The shore in the water, and water for phones
Milestone P5; size M; depends on ENV-38; status `todo`. **Goal.** Lakes mirror the bank, trees and lit windows; a phone gets a cheaper
lake that is still a lake.
**Read first.** D8, D14; `settings.md`; `euc_env_render/src/settings.rs`. **Change.** `water_gpu.rs`, `settings.rs`,
`environment.settings.ron`, `feature.rs`, tests, docs.
**Settings.** `r.env.water_quality`, live, Game scope, player row, default `high`, tiers low, medium, high, high:
- `low`: one straight look, no tries, the sun's shadow left out of the scattering, and the copy held to the lakes' screen rectangle (all
  the bed seen through water lies in it). Sky, sixteen ripples and lamps stay.
- `medium`: ENV-38's picture. The key also sets the sea's tries.
- `high`: 24 steps along the reflected ray through the scene and depth copies already bound, then 4 halvings; a hit is within 0.5 m plus
  2% of the distance; fades over the last 10% of the screen and from roughness 0.25 to 0.4; a miss is the sky. Lakes and pools only: the
  sea's look does not change.

**Steps.** The setting; low; the march; golden and docs.
**Tests.** A glowing box on the far bank of still water shows within 1.5 pixels of its mirror place, at Fresnel times its light within
5%; one off screen gives the sky and no NaN. `medium` is ENV-38's frame to the bit. `low` keeps Beer-Lambert (2%) over a flat bed and
the lamp test, and its rectangle changes no water pixel. Every tier parses.
**Goldens.** One new, `lake_far_shore.png`. ENV-38's two are drawn at `medium`, set in the test, and not re-blessed. **Done when.**
Crate tests, `check-settings`, `xtask ci`; status `review`. **Review.** Person checks: the golden; a phone and a real GPU (VER-23,
VER-20).

## ENV-08 Rivers, drawn (replaces the outline)
Milestone P5; size L; depends on ENV-37, ENV-38, ENV-39; status `todo`. **Goal.** Every river in the `WaterWorld` is drawn at its
queried height, its ripples moving with the queried current, rising and falling as the game says, and joining the water it runs into.
**Read first.** D3, D11 to D13; `CompiledRiver` in `body.rs`; `water_gpu.rs`. **Change.** `euc_env_water`: `body.rs`, `world.rs`,
`lib.rs` (accessor). `euc_env_render`: `water.rs`, `water_gpu.rs`, `tests/water.rs`, two goldens. No cook crate, no terrain change.
**API.**
```rust
pub struct RiverSection { pub x: f64, pub y: f64, pub z: f64, pub half_width_m: f64, pub depth_m: f32, pub speed_mps: f32 }
pub struct RiverSurface { pub id: WaterBodyId, pub priority: i16, pub sections: Arc<[RiverSection]>, pub rise_m: f64 }
impl WaterWorld { pub fn river_surfaces(&self, tick: u64, alpha: f64) -> impl Iterator<Item = RiverSurface> + '_ }
impl WaterLook { pub fn river() -> Self }   // tinted([0.14, 0.17, 0.12], 2.0), ripples 0.07 and 1 m
```
**Steps.** 1. Accessor; the drift test. 2. The strip: three vertices a section (banks and centre), joints mitred to at most twice the
half width. 3. Flowing ripples and twin (D13); reset offsets from a table of eight, so neighbours differ. Ripple slope times `1 + 4 *
surface slope`, at most 3. 4. Dry edges of a fallen river cut per pixel. 5. The mouth: over its last two widths a river takes the look
of the body its end stands in, and its ripples slow to that body's. 6. Goldens, docs.
**Tests.**
- `a_float_drifts_down_the_river`: a float moved by `flow_mps` at 60 Hz, 2 m/s, 200 m of a 20 m bend: off its line by at most 0.25 m
  (forward Euler gives `length * v * dt / 2R` = 0.17 m), as far as the summed speed within 0.1%, never ashore, the same bits twice.
- `the_drawn_river_is_the_queried_river`: height 0.15 m at p99 and 0.25 m at most (the spec's row), falling 1 in 10 through a bend twice
  as wide in radius as the river; also risen 1 m, at 90 km, and fallen (cut within a pixel).
- `ripples_move_with_the_current`: between resets a pattern moves by `flow * dt` within 1e-3 m; the drawn current is the query's within
  5% wherever it is over a tenth of the river's speed.
- `the_flow_does_not_pulse`: mean square slope over a level river within 5% of nominal at 64 moments of four periods; stretch at most
  0.6 where `T` is over its floor; neither pattern jumps while its weight is over 0.01.
- `a_river_meets_a_lake`: across the mouth, neighbouring pixel columns differ by at most twice what they do in the lake alone.

**Goldens.** Two new: `river_bend.png`, `river_mouth.png`. **Settings.** None.
**Done when.** Both crates' tests, `xtask ci`; status `review`. **Review.** Person checks: the goldens; the accessor; VER-23, VER-20.

## New outlines
- **ENV-40 White water** (P5, M; ENV-08): foam on steep, fast and shallow water and at the foot of a fall, drawn only.
- **ENV-41 Cooked flow maps** (P6, L; ENV-08, TERR-07): currents round rocks and shores, 2 m texels, read by `WaterQuery` and the
  drawing alike. Opt-in; a change to the query, so a ruling first.
- **ENV-42 The queried body is the one drawn** (P6, M; ENV-08): a plan mask cuts a losing body out where another wins.

## Guide page (`docs/guide/water.md`)
For someone who has never used the water. In order: a lake in ten lines (D2, the same code as a test); colour, clarity and ripples;
moving the level, and in multiplayer sending `at_tick` to everyone and `rise_keys` to late joiners; an outline past the shore; `depth_m`
and draining; ground under it, or none; lamps, whose range must reach the water between lamp and eye (`sqrt(h^2 + (D h / (h + e))^2)`
for a lamp `h` up, an eye `e` up, `D` apart); pools indoors (`sky`); swimming and boats; phones; the sea; limits. Each package updates
its part. The guide's index row, `docs/what-to-use.md` and the make-a-game skill name lakes. The spec's "Rivers", "Rendering" and
"Limits" lines follow D5, D6 and D12.

## Approvals
Delegated ones are recorded as `- Person check: (Delegated, Decision Maker, <date>: met, reviews/p5/env08-signoffs.md N.) ...`. That
file is written by a separate pass that looks at each picture and checks D4's terms; an implementer never approves its own. The web
storage file is approved in advance on the terms of `rendering-batch-signoffs.md` 3, with `env.water` the only new pair. Real GPU, phone
and timing checks are carried to VER-23 and VER-20. No package here goes past `review`.

## Must not
Change the answer for a body that never moved; add a crate, layer edge, storage buffer or cook step; copy the sea's shading or change
its look beyond D8; put ripples in `WaterQuery`; re-bless a golden but ENV-36's `ocean_shore.png`; use a game's names, levels or assets;
or read a clock.
