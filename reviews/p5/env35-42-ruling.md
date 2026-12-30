# ENV-46 sign-off, and expansions for ENV-32, 33, 35, 40, 41, 42 and VFX-28 (2026-12-29)

Decision Maker (delegated by the project owner). Read on `622d194ef`. Nothing was built or run; numbers marked *modelled* are from small
scripts. Highest ids in use: ENV-46, VFX-29. This ruling files ENV-47 and ENV-48. Form and general bans are `env07-ruling.md`'s and
`env09-ruling.md`'s.

## 8. Order

| Order | Package | Size | Why here |
|---|---|---|---|
| 1 | ENV-34 Rain occlusion map | M | in hand |
| 2 | **VFX-23** Weather under cover, splashes and gusts | M | written in full already; it is what the map is for, and rain falling through a roof is the most visible fault left |
| 3 | **ENV-35** What each surface takes of the weather | M | after ENV-34 (same pass) |
| 4 | **ENV-47** Rain on surfaces: rings, runs and settled snow (new) | M | after ENV-35 (same shader) |
| 5 | **ENV-40** White water | M | sets the foam both rocks and the sea reuse |
| 6 | **ENV-41** Currents round rocks (replaces the cooked maps) | M | after ENV-40 |
| 7 | **ENV-33** The wind sea's CPU cascade | M | before ENV-32: it fixes where the drawn-only waves begin |
| 8 | **ENV-32** Ocean detail cascades and foam | L | after ENV-33 and ENV-40 |
| 9 | **ENV-42** The sea stays out of a lower basin (narrowed) | S | least need; last |
| any | **VFX-28** Per-pixel light for ribbons, beams and meshes | S | touches no file of the others but `euc_vfx`, so not beside VFX-23 |

ENV-48 (rain on lakes, outline) follows ENV-47 and ENV-40. All may be built now although some stand in P6. One package a commit. Packages 3 and
4, 5 and 6, and 7 and 8 each share files and go one after the other; two agents can take 2 to 4 and 5 to 8 at once, meeting only in short blocks
of `feature.rs`.

## 1. ENV-46 An even sky lights evenly

**The fix: right.** The old code blended the sky's shape and its scale apart, so the band held `(a(1-b)+gb)(u(1-b)+lb)`, which for an even sky
peaks at 1.5625 times its brightness (*modelled*, and the text says 1,560). Scaling first gives `au(1-b)+glb`, which is even. The shader and the
CPU twin say the same, the scales' averaging rays stay clear of the band, and with one scale (`Sun`) nothing changes but rounding. The moved
rings of `sky_light_sh` are right too: with n rings of equal area the mean of y squared is `(1 - 1/n^2)/3`, and the spread puts it back to 1/3;
the outermost ring stays at 0.939.

**`city_rain.png` and `city_snow.png`: approved.** Compared pixel for pixel, enlarged:
- Only the sky changed: 7.3% of the picture, all in rows 17 to 37, by at most 13 of 255. One snow pixel at row 148 also differs, by 1 of 255; every
  other road, wall, roof, puddle and snow pixel is the same byte. So the wet and snowy surfaces these goldens guard have not moved.
- The two sheets are the committed pictures. The files begin `29a92a2a` (rain) and `69f81575` (snow) in SHA-256; other bytes are a new check.

**Two things to put right in the same or the next commit. Neither blocks.**
1. *The reason given for the pictures is wrong.* The Built text says "the bright line under the horizon is gone". These pictures never had one. Their
   ground is much darker than their sky, and there the old product was too **dark**: the band is now lighter and bluer by up to 13 and fades to the ground
   later. The bright line is what an even sky had. Say both.
2. *A test was loosened and nothing says so.* `water_over_a_clear_bed_takes_all_of_the_fog` went from `dry > 0.2` to `dry > 0.15`. It uses the default
   sky (`Sun`, one scale), which this fix draws as before, and the moved rings change the light by about 0.1%. So the fix should not move that number unless it stood
   within a hair of 0.2. Print it before and after. If it was 0.200 to 0.202, keep 0.15 and write the two numbers into ENV-46. If it moved by more than 1% of
   itself, something else changed: find it first. The bound guards only that the bed's own share works, so 0.15 is enough to guard it.

VER-23 carries nothing new. ENV-46 stays at `review`.

## 2. ENV-35 split: ENV-35 What each surface takes of the weather, and ENV-47 Rain on surfaces

### Findings
- **The channel is there and free.** `gbuffer.emissive` alpha is `id | param << 4`. The standard model (id 0) writes parameter 0, and every reader takes
  the id alone: the resolve decodes the parameter but hands it only to other models, the decal merge and the wetness pass test the id, post reads
  only rgb. So seven bits a pixel are unused on exactly the surfaces that get wet.
- **ENV-45 already shows how to do most of it without them.** `fog_share.rs` goes from `gbuffer.ids` to the instance to its material, whatever drew it, and
  no material module, hash or cooked pipeline changed. `Material.params.z` is a flag word with bits 0 to 5 and 9 to 11 in use.
- Three kinds of surface write id 0 in `gbuffer.ids`, so have no material to look up: terrain, foliage, impostors (and far merged meshes).
- **A fault of ENV-09.** Foliage normals are bent up and impostor treetops face up, so both pass the puddle's 26 degree test: grass and treetops over
  a puddle texel turn into flat mirror. A skinned character standing in a snowy field gets white shoulders and hair at once, for the same reason.
- Terrain's virtual texture path blends layers when a page is composed and keeps no weights. The composed normal and ORM pages both write alpha 1, unused.
- `materials/shader.rs` could also carry flags (`u_mat.header.w`), but only for graph materials and not for leaf, skin or cloth, whose models use the
  parameter themselves.
- A film of water on glass changes nothing by D7's formulas: porosity is 0 for a smooth surface.

- The crowd draws its own skinning, so its members have `NO_SKIN` in the scene and look like standing things.

### Decisions
S1. **The renderer decision.** No new target and no wider one. Where a pixel has an instance id, its material's flag word says what it takes. Where it has
none and the model is standard, the model word's parameter does: bits 0 to 2 the share that refuses water in sevenths, bits 3 to 5 the share that refuses
snow, bit 6 no puddles. **0 takes everything**, so every writer that writes 0 today is right as it stands. `deferred.rs` documents it.
S2. **What a material says:**
```rust
pub struct MaterialWeather {
    pub porosity: Option<f32>,  // None: ENV-09's guess from roughness
    pub wets: bool,             // true
    pub puddles: Option<bool>,  // None: yes for a thing that stands, no for a skinned one
    pub snow: Option<bool>,     // the same
}
```
It lives in the renderer's scene, so materials without a graph and character parts have it too, and on `Material` and `MaterialInstance` as `fog` is. In the
flag word: bits 16 to 19 the porosity (0 none given, else `(n - 1) / 14`), 20 no water, 21 and 22 no puddles and no snow, 23 and 24 puddles and snow though
skinned. It is or-ed in at upload, as the fog share is, and never through `set_material_flags`, whose change remakes the draw sort table.
S3. **Terrain layers** refuse by share, blended by the layers' own weights. Steps of a seventh are accepted.
S4. **Skinned instances and crowd members** take water, but neither puddles nor snow unless their material says so. A crowd member is told by a new instance
flag, `FLAG_MOVES` (bit 64, if the compact record can carry it; else the next bit that it can), set in `crowd.rs`. Foliage and impostors take no puddles.
S5. **Other shading models** say it in their description: `ShadingModelDesc::weather: ModelWeather { darkens: u8, smooths: u8, snow: bool }`, percent at full
wetness, default `DRY` (nothing). Skin 0, 40, no; cloth 60, 40, no; leaf 10, 40, yes; eye and teeth `DRY`. The pass changes their albedo and roughness only:
`normal.w` and the word belong to the model. No puddle on any of them. A game's own model stays dry until it says otherwise.
S6. **Translucent and forward surfaces: dropped, not deferred.** Everything opaque already ends in the G-buffer. What is left is glass, where a wet film shows
nothing, and the cost is the clipmap in group 2 of every translucent module and every cooked translucent pipeline cooked again. Drops running down a window
are a material a game draws, with `WetnessParams` for the rate. The spec's line goes.
S7. **Off is the same bits.** A frame where every material, layer and model is at its default differs from ENV-34's only on skinned instances, crowd members,
foliage, impostors and the models of S5.
S8. **Snow height as geometry: dropped.** It needs terrain vertices to move, and then feet, wheels and collision stand under the snow they see. Deep snow is
shown by the shading instead (ENV-47). A game that must have it asks for its own ruling, which has to start with collision.
S9. **Rings** are procedural and world anchored, on puddles only, and stop under a roof (`rain_covered`). **Runs** on walls are one stretched noise. No atlas, no
new target, no setting. At a rate of 0 both are ENV-35's bits.

### Replacement text: ENV-35 What each surface takes of the weather

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-34 | todo |

**Goal.** A material, a terrain layer and a shading model say how much water, puddle and snow they take, and nothing shows a puddle or snow it should not:
no mirrors on grass, no white shoulders. A game that says nothing gets better pictures with no work.

**Read first.** This ruling, item 2; `env09-ruling.md` D7 to D9; `fog_share.rs` (ENV-45, the pattern); `wetness_gpu.rs`; `surface_weather.rs`; `deferred.rs`'s model word;
`terrain-foliage.md` Interface requests.

**Change.**
- `euc_renderer`: `scene.rs` (`MaterialWeather`, `GpuScene::set_material_weather(MaterialId, MaterialWeather)`, `material_weather(MaterialId)`, `FLAG_MOVES`), `shading_model.rs`
  (`ModelWeather`, `ShadingModelTable::weather_wgsl()` beside `metallic_wgsl()`), `surface_weather.rs` (a `takes` argument: `EnvSurfaceTakes { porosity, water, puddles, snow }`,
  and its CPU twin), `deferred.rs` (the parameter's meaning for id 0).
- `euc_env_render/wetness_gpu.rs`: the pass binds `gbuffer.ids` and the scene group as `fog_share.rs` does, and no longer discards other models. `feature.rs`: `Read` of `gbuffer.ids`.
  The pipeline is keyed by `ShadingModelTable::generation` too.
- `euc_materials`: `Material::weather`, `MaterialInstance::weather`, `PbrMaterialData::weather`, applied where `fog` is. Foliage's `gb_model_word` writes parameter 64. `leaf.rs` and
  the constructors in `euc_char_render` (`sheen`, `skin`, `eye`, `teeth`) give their `ModelWeather`. `euc_geometry/impostor.rs` writes the word with parameter 64.
- `euc_terrain_render`: two bits a layer in `LayerTable`'s third row; the shares gathered while layers blend and written after the G-buffer; in the virtual texture path the composed normal
  page's alpha holds the share that takes water and the ORM page's the share that takes snow. Both write 1 today, so an unmarked terrain's pages keep their bytes.
- `euc_char_render/crowd.rs`: `FLAG_MOVES`.

**Steps.** 1. The word, the flag bits and the twins, with their tests. 2. The pass on ids. 3. Models. 4. Terrain, direct then virtual. 5. Foliage, impostors, crowd. 6. Docs.

**Tests** (`tests/wetness.rs` unless said; "the usual tolerance" is the one `every_kind_of_surface_gets_wet` holds the pass to its twin with).
- `material_weather_packs`: all 15 porosities, `None` and every mix of the other fields come back; the porosity within 1/28 (half a step). Flags 0 to 11 are untouched.
- `a_default_world_keeps_env34s_bits`: boxes, terrain, a proxy and a graph material at default, wet, puddled and snowy, against the pass with `takes` forced to all: equal bits.
- `a_dry_world_draws_the_same_bits`: unedited.
- `a_material_says_what_it_takes`: porosity 0, 0.5 and 1 at roughness 0.9, soaked: albedo and roughness as the twin, usual tolerance. `wets: false` keeps its bits.
- `terrain_layers_refuse_water_and_snow`: two layers, one refusing each: at weights 0, 0.5 and 1 the share is within 1/14 (half a seventh) plus the usual tolerance; the virtual path within
  1/7 of the direct one.
- `what_moves_takes_no_puddle_and_no_snow`: a skinned box and a crowd member under full puddle and 0.2 m of snow: normal's stored bits unchanged, albedo as the wet film alone; with
  `Some(true)` they are as a box's.
- `grass_and_treetops_are_no_mirrors`: foliage and an impostor over a full puddle texel: no pixel's roughness under 0.1. Without the bit the test must fail.
- `each_model_says_what_it_takes`: skin, cloth, leaf, eye and one game model: the twin, usual tolerance; `normal.w` and the word keep their bits; eye and the game model keep all bits.
- `skin_and_sky_are_left_alone` becomes `eyes_and_sky_are_left_alone`. This ruling allows that edit.
- Hash pins: only `standard.foliage`'s may move. Terrain's cooked pipelines are cooked again once.

**Goldens.** `city_rain.png` and `city_snow.png` must not move (boxes, default materials). Terrain, foliage and character goldens are dry and must not move. No new golden.
**Settings.** None. **Docs.** Spec: What to build 12, "Weather on surfaces", Limits (drop translucents and "other models stay dry"); terrain-foliage's Interface request met; the
`weather` row beside `fog` in `docs/guide/lighting-3d.md`; status and `progress.md`.
**Done when.** The tests; `cargo test -p` for each crate touched; `web-storage` (targets rewritten by its tool only); the affected gate.
**Review.** To VER-23: grass, a crowd and a face in rain and in snow. To VER-20: the pass's time, which now reads two more bindings a pixel.
**The implementer must not** widen or add a target, add a material graph output, touch a translucent module, or let the pass write occlusion, emissive, ids, motion or depth.

### Replacement text: ENV-47 Rain on surfaces: rings, runs and settled snow (new)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-34, ENV-35 | todo |

**Goal.** While it rains, puddles ring with drops and wet walls show water running down; deep snow looks deep. Nothing moves when it does not rain.

**Change.** `euc_renderer/surface_weather.rs`, WGSL and twins; `wetness_gpu.rs` (uniform gains `rain: vec4<f32>`: rain rate in mm/h, seconds wrapped on the CPU from `f64`, 0, 0); the
pass takes `rain_covered` through ENV-34's declare and resolve pair. No other crate.

**API** (WGSL, each with a twin of the same name):
- `env_rain_rings(cell, frac, rate, seconds, footprint_m) -> RainRings { slope: vec2<f32>, lost: f32 }`. Two layers of 0.35 m cells, the second half a cell over. In a cell one drop each 0.7 s,
  its place (within 7 cm of the cell's middle), phase and whether it falls hashed from the cell and the period's number; the share that falls is `min(1, sqrt(rate / 50))`. A ring 3 cm from crest to crest runs out at 0.15 m/s,
  so 10.5 cm at most, its slope 0.35 at first and gone by the end: it never leaves its cell. As a ring's 3 cm come from 4 pixels to 2 the slope fades and its mean square goes to `lost`, as the water's ripples do.
- `env_rain_runs(p, normal, seconds, rate) -> vec3<f32>`: how much water runs there and the lean of the normal along the wall. World noise, 4 cm across and 60 cm down, sliding at 0.2 m/s, on the axis
  the wall faces least. 0 where `up >= 0.5`.
- `env_snow` gains the settled look: thin snow (under 5 cm) lies in patches by the puddle noise, and from 2 to 25 cm the normal leans to straight up, all of it at 25 cm.

**Rules.** Rings: slope times puddle cover, only where cover is over 0. Runs: strength is wetness times the rate's share; they lower roughness by up to half and lean the normal by up to 0.1. Both are 0 where
`rain_covered` of the point pushed 0.2 m along its normal. Snowfall gives neither. The clipmap's snow may be a share of the cap or metres: read `wetness.rs` first and convert once, in the pass. Rate 0 takes
a branch that is ENV-35's code.

**Tests.**
- `no_rain_no_rings`: rate 0 and snowfall: ENV-35's bits, but for settled snow.
- `rings_match_their_twin`: 4,096 points and 8 times, slopes within 1e-4 of the twin (f32 rounding of a few operations on values under 1), and equal at a time and one wrap later within 1e-3.
- `a_ring_stays_in_its_cell`: on every cell edge the slope is 0 exactly, over 1,000 cells.
- `rings_keep_their_energy`: mean of `slope^2 + lost` at footprints of 1 mm, 1 cm and 10 cm within 10% of each other (sampling noise of 65,536 points is under 1%).
- `more_rain_more_rings`: at 2.5, 10 and 50 mm/h the share of cells ringing is 0.22, 0.45 and 1 within 0.02 (4 standard errors of 10,000 cells).
- `under_a_roof_nothing_rings`: a slab over half a puddle: no pixel more than one map texel (0.125 m) inside differs from rate 0; at least 10% of the open puddle's pixels do.
- `runs_go_down`: the noise at `(y, t)` equals that at `(y - 0.2, t + 1)` within 1e-3, on all four walls; none on floors.
- `deep_snow_lies_smooth`: on a slab with bumped normals, 0.25 m of snow gives `up > 0.99`; the mean albedo does not fall as snow deepens from 0 to 0.3 m.

**Goldens.** `city_rain.png` has rate 0 and must not move. `city_snow.png` may be blessed again. New: `city_rain_falling.png`, the same street at 20 mm/h at a fixed time. FLIP 0.01. The pictures are a Person check
(Decision Maker, from the enlarged sheet) before the package is called done.
**Settings.** None. **Docs.** Spec "Weather on surfaces" and What to build 12 (snow height and why not); guide `lighting-3d.md`, one line.
**Review.** To VER-23: rings and runs in motion under temporal antialiasing, which a still on lavapipe cannot judge. To VER-20: pass time at 50 mm/h; aim for at most 0.15 ms over ENV-35 at 1440p.
**The implementer must not** use `sin` on world coordinates, move geometry, spawn particles (VFX-23 has the splashes) or ring under a roof.

### New outline: ENV-48 Rain on lakes, pools and rivers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ENV-47, ENV-40 | todo |

**Scope.** `env_rain_rings` added to the ripples of still water and rivers where not `rain_covered`; the sea only within 30 m of the eye. Drawn only: `WaterQuery` keeps its bits. Rate 0 keeps the drawn bits. Expand it
from ENV-47's text once that has passed VER-23's look; it needs no new decision.

## 3. ENV-40 White water: expanded

### Findings
- The strip already carries all that white water needs: the current, the fall and the depth at each point. No cook, no new channel.
- *Modelled*: the Froude number `v / sqrt(g d)` on the centre line is 0.43 in the goldens' brook (1.4 m/s, 1.1 m) and 0.44 in the guide's river. Water breaks near 1. Current and depth both fall by the same
  parabola, so the number falls toward the banks and gives no false white edges.
- `Meetings` knows where a river ends, how wide and how far above the water below, but drops the answer when the fall is a full one (strength 0).
- The rivers' uniform is 59,408 of 65,536 bytes. One more `vec4` a river and a table of 16 falls take 1,536.

### Decisions
W1. White where `f = 1 - (1 - s(0.7, 1.3, Froude)) (1 - s(0.2, 0.6, fall) s(0.5, 1.5, speed))`, times `WaterLook::foam`. `fall` is metres down a metre along. At `f = 0` the shader takes today's branch, so slow rivers keep their bits.
W2. The pattern is world noise carried by the two copies the ripples already have, and covers a share `f` of the surface. It is lit as a rough white solid (albedo 0.8, roughness 0.9) by `fwd_direct().diffuse` and the ambient irradiance, laid over the
water's colour by its cover; so it is never brighter than its light. Foam hides what is under it and mirrors nothing.
W3. The foot of a fall: a disc on the water below, radius `half width + 0.5 x drop` (at most 12 m), strength `s(0.1, 0.5, drop)` as `FALL_M` has it, fading outward. The nearest 16 in a view. On lakes, pools and rivers; ENV-32 adds the sea.
W4. Drawn only. The spray in the air is an effect a game places; it is not in this package.
W5. The shared text (`WATER_FOAM_WGSL`: `water_foam(q, amount, lost) -> f32` cover and `water_foam_light(p, n) -> vec3<f32>`) is what ENV-41 and ENV-32 use. No second foam.

### Replacement text: ENV-40 White water

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-08 | todo |

**Goal.** Rapids, weirs and steep streams are white where the water is fast, shallow or steep, and so is the water where a fall lands, with nothing for the game to author.
**Change.** `euc_env_render` only: `water.rs` (`WaterLook::foam: f32`, 0 to 1; river and lake 1, pool 0; `ocean_look`'s conversion 0), `river.rs` (`Meetings::fall(r, about) -> Option<Foot { at, radius_m, strength, into }>`, a uniform `vec4`, CPU twin
`foam_amount(speed, depth, fall)`), `river_gpu.rs`, `water_gpu.rs` (`medium.foam`, the shared text, the falls' table in both uniforms).
**Steps.** 1. Twin and its test. 2. The shared text and the river. 3. `Foot` and the disc. 4. Goldens, docs.
**Tests** (`tests/rivers.rs`).
- `foam_amount_by_hand`: Froude 0.7, 1.0, 1.3 give 0, 0.5, 1 on a level river; fall 0.2, 0.4, 0.6 at 2 m/s in deep water the same; within 1e-6.
- `slow_rivers_keep_their_bits`: the goldens' brook with `foam` 0 and 1: equal bits.
- `rapids_are_white`: 3 m/s over 0.3 m (Froude 1.75) under an even sky of 1,000 nits: the brightest tenth of the middle of the river is 800 nits within 5% (albedo 0.8, even light); no pixel over 1,000. With `foam: 0`, none of that.
- `foam_goes_with_the_river`: the pattern's best match one second on is 3 m downstream within 0.3 m, as the ripples' test measures it.
- `the_foot_of_a_fall_is_white`: drops of 0.05, 0.3 and 2 m: 0, half and all of the strength within 1e-3 on the CPU; in the picture the disc's middle is at least twice the lake's luma, and beyond 1.1 radii the lake has the bits it has with no fall.
- `the_nearest_sixteen_falls`: 20 falls: the 16 nearest are drawn, and no error.
- `WaterQuery`'s bit tests: unedited.
**Goldens.** All eight water goldens must not move. New: `river_rapids.png`, a steep rocky reach ending in a 1.5 m fall into a pool by day, FLIP 0.01, a Person check from the enlarged sheet.
**Settings.** None. **Docs.** Spec "Water" and Limits; guide `water.md`: speed and depth make white water; `foam` turns it down.
**Done when.** The tests, `web-storage`, the affected gate. **Review.** To VER-23: the foam's motion and scale on a real GPU. To VER-20: a screen full of rapids.
**The implementer must not** add a storage buffer, change `euc_env_water`, spawn particles or give foam a height.

## 4. ENV-41: the cooked maps are dropped; Currents round rocks instead

### Ruling
**Drop the cooked flow maps.** They are a solver, a file format, a cook step and streaming (L, probably two sessions), and at 2 m texels they cannot see a rock under 4 m across, which is most rocks in a river. ENV-08 took away their first reason: the
current across the river needs no cook. No game has asked. The `FlowMap` format, `flow_map` field, processor and debug value leave the spec.

**What is worth building** is the case people notice: a boat, a barrel or a swimmer goes round a rock, not through it, and there is white water at its shoulders and a slack behind. That has a closed form.

**The change to `WaterQuery`: approved** (Decision Maker, delegated), on these terms:
1. Opt-in for each river by its list of rocks. With no list, every answer is today's to the bit, and the existing bit tests, benches and their bounds pass **unedited**.
2. Only `flow_mps` changes. Height, normal, depth, the winning body and its extent stay. Inside a rock the flow is 0.
3. Add, subtract, multiply, divide and `sqrt` in `f64` only, in one stated order; the same bits on server, client and wasm32.
4. The list is part of the world both sides load, as the outline is. It does not change with the tick, and nothing replicates it.

**Readiness.** TERR-07 is `done`, but it is no longer needed. The package waits only for ENV-40.

### Decisions
F1. For a rock of centre c and radius a, at `r = |p - c|`, `h = (p - c) / r`, with `U` the river's current there: `v = U - w (a^2 / r^2) (2 (U.h) h - U)`, `w` being 1 to 2a and falling smoothly to 0 at 4a. Nothing flows through the rock (`v.h = 0` at `r = a`), and the current is at most
`2|U|`. As it is linear in `U`, it is still at the banks. Several rocks add their terms.
F2. Then the slack: downstream by `s` radii (0 to 6) and across by `c` (under 1), `v` is multiplied by `1 - 0.6 s(0, 1, s) (1 - s/6)^2 (1 - c^2)^2`. It is not turbulent and does not turn back; the doc says so.
F3. Rocks closer than a radius leak into each other: *modelled*, two rocks of 1 m a metre apart push 0.17 `U` through each other's edge. So a cluster is one circle; the doc says so.
F4. At most 64 rocks a river and 8 that reach any one section; more is an error. Radius 0.2 to 20 m. The index is by section, made when the list is set.
F5. **The ripples stay carried by the river's own current.** Bent round a rock they would shear apart within a second (the current changes by about `2U/a` a metre). Foam shows the rock: a collar from a to 1.4a on its upstream half and down the slack, by speed, in ENV-40's text. What the picture and the query disagree on is only which way small ripples run within two radii of a rock, under foam.

### Replacement text: ENV-41 Currents round rocks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-08, ENV-40 | todo |

**Goal.** What floats down a river goes round the rocks and piers a game names, on server and client alike, and the water shows them.
**Change.** `euc_env_water`: `body.rs` (`RiverRock { x: f64, z: f64, radius_m: f32 }`, the index, the current in `CompiledRiver::hit`), `world.rs` (`WaterWorld::set_rocks(id, &[RiverRock]) -> Result<(), WaterError>`, `rocks(id)`; refused for a body that is no river; kept by `insert` of the same river only if set again),
`RiverSurface::rocks`. `euc_env_render`: `river.rs`, `river_gpu.rs`: the nearest 64 rocks in a view as one `vec4` each (1,024 bytes: with ENV-40, 61,968 of 65,536) and the foam's amount.
**Tests.** `euc_env_water/tests/water.rs`:
- `no_rocks_no_change`: a river with no list and with an empty list: equal bits at 10,000 points; bit tests and benches unedited.
- `nothing_flows_through_a_rock`: 720 points on the circle: `|v.h| <= 1e-5 |U|` (the flow is `f32`); a grid about it: `|v| <= 2.001 |U|`. A pair 1 m apart: at most `0.25 |U|`.
- `the_current_has_no_jump`: along 1,000 lines at 1 cm steps no step over 0.03 `|U|` outside a rock of 1 m (*modelled* 0.021).
- `rocks_change_only_the_flow`: height, normal, depth and body are equal bits with and without.
- `a_float_goes_round`: 31 floats from 1.5 radii either side, carried with 20 Hz steps: none comes nearer than 0.98 radii (*modelled* 1.00), and all pass within 20 s but the one that starts dead centre.
- `the_same_bits_everywhere`: a pinned hash of 4,096 samples, a library test on the host and in `xtask wasm-test` (see ENV-33, 7; whichever package comes first adds the crate).
- `one_sample_costs_little`: with 8 rocks in reach, under twice the time without in the same run.

`tests/rivers.rs`: `a_rock_wears_foam` (collar's mean luma at least 1.5 times the river's; past 6 radii the bits are those without it); more than 64 in view draws the nearest.
**Goldens.** None moves; `river_rapids.png` keeps its bits (it has rocks but no list). No new one: a picture for the sheet only, a Person check.
**Settings.** None; the `flow_maps` value goes from `r.env.debug_view`. **Docs.** Spec (`FlowMap`, `flow_map`, cook processors, phases 7, What to build 7, "Water", agent table); guide `water.md` and `surfaces.md`.
**Review.** Ocean and water determinism is on the module's "Human review required" list: ruled here by delegation, and the diff of `hit` is a Person check. To VER-23: a boat drifting past piers.
**The implementer must not** make rocks collide (that is physics), read terrain or meshes for them, let the list change by tick, or use `std` trigonometry.

## 5. ENV-42: narrowed to The sea stays out of a lower basin

### Findings
- Most of the mismatch is not there. With equal priorities the higher body wins the query, and the depth test shows the higher too. Where they differ, a **greater priority stands lower**: default priorities are sea 0, lake 1, river 2, pool 3.
- Two of those cases are drawn rightly and asked wrongly: a river's mouth under a tide, and a lake the sea has risen over. The author's cure is an equal priority, and the guide should say it.
- That leaves the true one: a lock, a dry dock, a moon pool or a sunken pool by the shore. A lake can be outlined round it; **the sea has no outline**. Its surface is drawn straight across the basin.

### Decision
A mask in plan, for the sea only, and only when such a basin exists. Not a general mask of any body by any other, and no change to the query.

### Replacement text: ENV-42 The sea stays out of a lower basin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | ENV-08 | todo |

**Goal.** A pool, lake or river the query prefers to the sea and that stands lower than its highest crest is seen, not covered by the sea.
**Change.** `euc_env_render`: `ocean_gpu.rs`, `water.rs`. `basins(...)` picks the visible bodies of greater priority than the sea whose surface is below its highest crest and which are within 256 m of the eye. If there is any, a pass draws their meshes from above into `env.sea_mask`, `R8Unorm`, 1024 squared, fitted to their bounds
about the eye (at worst 0.5 m a texel); the sea's fragment is discarded where the mask is over a half. A basin the river runs out of (a mouth, strength over 0) is not one. With none there is no pass, no texture and today's pipeline.
**Tests** (`tests/ocean.rs`). `the_sea_stays_out_of_a_lock`: a pool 4 m under the sea, walls between: every pixel over the pool more than two texels from its edge shows the pool, every one as far outside the sea. `the_picture_says_what_the_query_says`: 2,000 points about it: the drawn body is the queried one, but within two texels of the edge.
`no_basin_no_pass`: bits, passes and memory as before with a lake above the sea and a river's mouth. `it_follows_the_eye`: moved 300 m and back, no stale mask.
**Goldens.** None moves, none new. **Settings.** None. **Docs.** Spec "Water"; guide `water.md`: give a flooded mouth or lake the sea's priority; build a wall round a basin.
**Review.** To VER-23: a lock at low sun. **The implementer must not** change `WaterQuery`, mask lakes or rivers, or cut the underwater fog by it.
**Noted, not filed.** A dry room below sea level is still under water to the query and to a swimmer. That needs a body that says "dry", which is a change to the query. File it when a game asks.

## 6. VFX-28: expanded, and smaller (S)

### Findings
- The materials' half is done. `ParticleVertexStage::pixel` is on every stage; only `stage()` in `renderers.rs` leaves it `None`. Tiers, run counts, cooking and the Low fallback need no change.
- `vfx_quad_tangent` sits in the sprite's own pixel text.
- **Volume light at the pixel: dropped.** Its data is 64-pixel tiles with soft slices, so four corners of a particle already sample it as finely as it varies. A pixel version would cost a fragment what VFX-27 costs a vertex, for no difference one could see. A game that wants relief in smoke uses `LitPerPixel`.

### Replacement text: VFX-28 Per-pixel light for ribbons, beams and meshes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VFX-17 | todo |

**Goal.** A trail, a beam or a debris mesh with a normal map is lit by it, as a sprite is.
**Change.** `euc_vfx`: `sprite.rs` (`vfx_quad_tangent` to a text of its own, `QUAD_TANGENT_WGSL`; the sprite's joined text stays the same bytes), `renderers.rs` (`RIBBON_PIXEL_WGSL`, `BEAM_PIXEL_WGSL`, `MESH_PIXEL_WGSL`, entries `vs_vfx_ribbon_pixel`, `vs_vfx_beam_pixel`, `vs_vfx_mesh_pixel`; twins beside the corner twins). The stages' own texts keep their bytes.
**Rules.** The normal is the one the `_lit` entry uses. Tangents: *beam* `along`, made square to the eye, which is `cross(to_cam, side)`; `dv = -side`. *Ribbon* the same with `next - prev`, its sign that of `t` at `next` less `t` at `prev`, since `uv.x` is the particle's age and may run either way (equal ages: plus). *Mesh* from the triangle's three world corners and
UVs, so a stretched mesh is right; no new table. A dead vertex returns the collapsed clip position.
**Tests** (`tests/pixel_lit.rs`, `renderers.rs`).
- `only_the_sprite_stage_has_a_pixel_part_and_it_lights_nothing` becomes `every_stage_has_a_pixel_part_and_none_lights`; `other_renderers_draw_it_per_vertex` is replaced by the next two. This ruling allows both edits.
- `ribbons_beams_and_meshes_are_lit_at_each_pixel`: a near lamp and a tilted normal map, against the CPU twin, `|gpu - twin| <= 2e-3 + 1e-2 |twin|` (VFX-17's bound) on at least 100 pixels each; run counts are per pixel; no fallback; and the picture differs from `Lit`'s.
- `a_turned_map_turns_the_light`: the map's x and y flipped flips which side of a beam, of a ribbon each way in age, and of each face of box and prism is bright.
- `every_mesh_triangle_has_a_tangent`: UV area not 0 and handedness as the convention, on all live triangles of both shapes.
- `low_tier_draws_per_vertex`: extended to the three. Every material and stage hash pin stays as it is.
**Goldens, settings.** None. **Docs.** `vfx.md` status and Limits; volume at the pixel struck out with its reason.
**Review.** To VER-23 with VFX-17's own check; to VER-20: `LitPerPixel` debris. **The implementer must not** touch `euc_materials`, add bend to ribbons or give a shipped effect the mode.

## 7. ENV-33 and ENV-32: what was missing

### ENV-33 goes first
ENV-32's scope starts where "the Gerstner and ENV-33 sea" ends, so its band cannot be chosen before ENV-33's is. ENV-33 needs nothing of ENV-32. Set ENV-32's **Depends on** to `ENV-07, ENV-33, ENV-40`. Both stay `todo` and as scoped, with these additions.

### ENV-33: additions (binding)
1. **The field.** `OceanSettings::cascade: Option<OceanCascade>`, `OceanCascade { res: u32 }`, `None` by default; the four literal constructors outside `waves.rs` name it. It needs `OceanWaves::Spectrum`; with a list of waves it is an error. `res` 32, 64, 128 or 256. **The world never reads the setting**: the game reads
`r.env.water.cpu_fft_res` once at start and passes it, and a server sends its own with the sea. Two sides with different values disagree, so the doc says so where the field is.
2. **The band.** Wavelengths from 4 texels to 62.5 m, a quarter of the tile, so that the long swell, whose repeat the eye would catch, stays with the Gerstner waves. Those of them that lie in the band are left out; the rest keep their bits. At 16 cells 4 texels are 62.5 m, so the band is empty: **16 is refused too**, against the scope's list, and the
setting's `min` becomes 32.
3. **Its energy is exactly what it replaces.** Amplitudes come from the spectrum with no random part, phases alone from the seed; all are scaled so that `sum a^2 / 2` equals that of the waves left out. If none was left out, it is scaled to the spectrum's own share of the band. Only waves within 90 degrees of the wind, `cos^2`. *Modelled* at 64 squared: 362 waves;
the field's variance over the tile equals the sum to 1e-6 at any time, and before scaling the grid's rms is within 6% of the integral's. Scaled, D10.3's 5% is met but for the hold in 4.
4. **How high it may go.** `max_amplitude_m` as a sum of amplitudes would be about 18 to 24 times the rms: about 7 m at 10 m/s of wind, which spoils `bodies_in`, the river mouths and the sea's drawn extent. Instead texels are held to 4 rms, and the reach is `6.25 x rms`: the bicubic's weights sum to at most 1.25 a side in size, 1.5625 in all (checked). *Modelled*
over 200 seas the hold takes at most 0.7% of the variance. `ocean_top`, `max_amplitude_m` and the renderer's `extent` all use that number.
5. **The ring.** 32 ticks (250 ms at 128 Hz) of `f32` tables, 16 KB each at 64. `prepare(&mut self, tick)`; `sample(&self)` never fills it, and a cold tick costs one transform a **call**, so a batch pays once. Changing the sea empties it. During a blend of two seas each has its own table.
6. **The renderer.** `OceanWaveState` hands over `cascade: Option<Arc<[f32]>>` for the drawn instant. With `alpha` 0 it is the ring's table; between ticks one more transform at that time is made, not a mix of two tables (a mix flattens short waves). `R32Float`, read with `textureLoad` and the same 16 weights.
7. **Bits.** `f64` in the transform, one rounding to `f32` at the table. The kernel's `sin_cos` and `wrap_turns`. The hash test is a library test, for `xtask wasm-test` runs only those: `euc_env_water` joins its `CRATES`, and the test its list of tests that must run. It runs on the host too.
8. **Off by default stays.** Turning it on in a game is still that game's review.

### ENV-32: additions (binding)
1. **The bands do not overlap.** Layer 1 (250 m): from 9 m up to where the CPU sea ends: 4 texels of ENV-33's grid when it is on, else the shortest drawn Gerstner wave. Layer 2 (37 m): 1.25 to 9 m. Layer 3 (5 m): 0.08 to 1.25 m. If the CPU sea ends below 9 m, layer 1 is empty and is not run. `r.env.ocean_cascades` drops them from layer 3.
2. **0.15 m is a guard, not the design.** *Modelled*, the real spectrum has an rms of 0.09 m beyond 12 m waves at 10 m/s of wind and 0.32 m beyond 45 m at 20 m/s (0.11 m at either wind when ENV-33 carries down to 15.6 m), so a plain clamp would cut flat tops in any wind. Height is scaled as a whole to an rms of at most 0.035 m (so 0.15 m is over 4 rms), then held to 0.15 m. **Normals keep the spectrum's own slope**, unscaled; the
slope too fine for a pixel goes to roughness, as now.
3. **No sideways motion of vertices.** ENV-07's D3 moves them up and down only. The fold that makes foam is computed from the same spectrum as a fifth output and used for foam alone: white where the Jacobian is under 0.6, all at 0.2, drying over 4 s in a history texture, which is dropped when the eye jumps or the sea changes.
4. **Foam is ENV-40's text.** No second look. It brings the sea to the falls' table of W3.
5. **One storage buffer, ping and pong in `f32`,** then a write to `Rgba16Float` arrays with mips. Both transforms (height with fold, slopes) packed as complex pairs, 8 radix-4 passes a layer, 4 an axis.
6. **The gate against a direct DFT** is by rows and then columns in `f64` (33 million steps for 256 squared; every pair at once is 4,000 million and too slow here). 1e-5 rms relative stands: `f32` over 16 butterfly levels gives about 1e-6.
7. **The new pictures** are judged at the enlarged sheet against the old three; and in ENV-33's tests the sea is drawn with layers off. `WaterQuery` bits: as scoped.
8. If it runs over one session, split after the transform and normals; foam is the second half and gets the next free id.

## Edits to other packages and pages
- **Ids:** ENV-47, ENV-48 new; the next free are ENV-49 and VFX-30. ENV-10 and VFX-23 stand as written.
- **Spec** (`environment.md`): the lines named above, "Still to do", and the test phases that name flow maps. `terrain-foliage.md`: its Interface request.
- **Web storage targets** are rewritten only by `xtask web-storage --update`, with the reason in the package's Built text, on the terms of `rendering-batch-signoffs.md` 3.
- **Pictures.** New or changed goldens are shown enlarged beside the old and come to the Decision Maker; none is approved by this ruling except ENV-46's two.

## For every package here, the implementer must not
- loosen a bound to pass. If a bound here is wrong, write the measured number and why, and ask;
- change a test this ruling does not name, or bless a golden it does not list;
- add a crate, a crate edge or more than 8 storage buffers a stage;
- report a time measured on lavapipe as a GPU time: it goes to VER-20 as "not measured";
- mark anything `done`, or put a game's names, levels or assets in the engine.

## Addendum, 2026-12-29: `masked_card.png` after ENV-46

Decision Maker (delegated). Read on `53d35e178`. The pixels were compared, and ready-built copies of the look test were run on lavapipe against a private copy of
the goldens; no cargo, and nothing in the tree was changed. Numbers marked *modelled* are from a small script.

**Approved.** The candidate is SHA-256 `ade478502ee24a27352dbe37966082e15cdc4db72b27a5b3bccb8427ae28974b`. The branch's own build draws that file byte for byte. Other bytes are a new check.

**The change is two changes.**

| Compared | FLIP | Pixels off by more than 2 | Most |
|---|---|---|---|
| Golden to main's picture now | 0.0016 | 61 | 35 |
| Main's picture now to the candidate (ENV-46 alone) | 0.0132 | 3 | 5 |
| Golden to the candidate | 0.0142 | 71 | 35 |

- *ENV-46's part is rounding.* 43% of the pixels move, nearly all by 1. The compact TAA history keeps 6 and 5 bits, a step of 0.8 to 1.6% in red and green, about 1 of 255 here, so a very small change of light tips many
  pixels to the next step, some up and some down. The same picture with the full history differs from the compact one by as much (FLIP 0.0139 to 0.0148). No shape, hole or shadow edge moves.
- *The light changes as it should.* From main to the candidate the mean linear light moves by at most 0.05% on the card, 0.18% on the ground and 0.4% in the shadows, where there is only sky and bounce.
- *The jumps of up to 35 are not ENV-46's.* They are on main already: one-pixel lines at the card's cell edges (columns 63 to 65, row 64). There the old picture had a line darker or lighter than what lies on both sides
  of it; the new one is fainter. Nothing is lost by blessing them, but which change since `8680c117a` (2026-12-23) made them was not looked for.

**A number to correct.** "About 0.1% of the light", here and in item 1 above, is the share of *all* the light on sunlit ground. Of the *sky's* light, with the sun overhead, the moved rings add 0.7% to what faces up and
take 0.05% from what faces sideways (*modelled*, the default sky). That is toward the truth: against a fine sum the light from above was 3.7% short and is 3.0% short now. ENV-46's text should give both numbers.

**With the golden, in the same commit:**
1. Bless with `EUC_LOOK_BLESS=1`, `masked_card.png` only, and check the SHA-256.
2. `GOLDEN_FLIP` 0.01, `MASKED_CARD_FULL_HISTORY_FLIP` 0.019 and `MASKED_EDGE_VARIANCE` 200 all stay. In the comment over the second, the full history's figure is now 0.0148 (p99 0.045, max 0.048). It passes.
3. ENV-46's Built text names this golden, FLIP 0.0142 against the old one, and says that 0.0016 and the edge lines were there before it.

**To file, not blocking: the edge variance has almost no room left.** The test allows 200 over frames 8 to 11. It was 153 when the bound was set, is 188.7 on main and 196.2 with ENV-46 (compact history; 188.7 with the full one). ENV-46 adds 7.5 by
rounding; the other 36 came earlier, perhaps with the edge lines. File it in `post-upscaling.md` as a small package: find the change that did it, and mend it or explain it. Until then nobody raises the 200.

## Addendum, 2026-12-29: VFX-23, a landed drop comes in again

Decision Maker (delegated). `update` in `feature.rs` and the tests were read; the drop counts are the package's own.

**The reading is right: confirmed.** "No particle survives under a covered texel" is about where particles are, not about which slot dies. After every step no live particle of a `RainCover` emitter has a surface more than 0.1 m
over it, and that holds:
- A drop that lands goes to the top of its box less what it had passed the surface by, and is asked again there. If that place is under cover too, as under a roof higher than the box, it dies. So nothing can be put indoors.
- The bottom of a `WrapVolume` already does the same. The surface only becomes the bottom, so the flow of rain stays even and the drop keeps its speed and age.
- With no wrap, or off the map's edge, a landed or covered drop is treated as before. With no map nothing is covered.

Dying instead would be the fault: before the re-entry an early run of the drawn-map test held 1,382 drops of the authored 7,200, a fifth. With it, over open ground, 4,495 of the 4,500 that fit above the ground.

**The test line should say it.** Replace the first clause of VFX-23's **Tests** with: "After any step no live particle is under a covered texel of the occlusion map: it dies, or in a wrapped emitter comes in again at the top of its box
where that is open; the air over open ground stays as full as with no map".

**What guards it.** `no_particle_lives_under_cover` guards the first half only: it passed its count of drops beside the roof (190, over 150) before the re-entry was built. The second half is guarded by `a_new_map_is_read_in_the_frame_that_draws_it` in
`euc_env_render` (4,300 to 4,700 drops). That is enough; name that test under VFX-23 too, so nobody drops it as ENV-34's alone. VFX-23 stays at `review`.

## Addendum, 2026-12-29: pictures for ENV-32, ENV-40, ENV-41 and ENV-47, and ENV-32's foam share

Decision Maker (delegated by the project owner). The old and new pictures were compared enlarged and by pixel values, and the shader text was read. Nothing was built or run by the Decision Maker.

| Item | Verdict |
|---|---|
| 1. `ocean_noon.png`, `ocean_sunset.png`, `ocean_shore.png` | Approved |
| 2. `river_rapids.png` | Approved |
| 3. ENV-41's sheet picture | Approved |
| 4. `city_rain_falling.png` | Approved as a golden. The look of a ring close up is still owed. |
| 5. Foam scaled to the observed white share | Confirmed, with two corrections to the text |
| 6. The sea's foam in a gale | Not approved as a look. Filed as ENV-49; it does not block the merge. |

SHA-256 of the approved files begins: noon `824f3dba`, sunset `7010d315`, shore `e9ab6a76`, rapids `c704c292`, rain `f2184b5c`. Other bytes are a new check. Every bound stays at FLIP 0.01.

1. **The three sea goldens.** Noon has a broad, broken path of glitter to the horizon in place of one hard white blob, right for 6 m/s of wind and a sun 40 degrees up. At sunset the sun's path reaches the viewer, broken by dark wave faces, and the water beside it is darker toward the horizon. At the shore the far water is a deeper blue and the sand, shallows and rocks have not moved. No tiling, seam or grid.
2. **`river_rapids.png`.** Broken at its edges, with holes, lit and not glowing, no ring at the disc's edge. The lip hides the fall itself, so the golden guards the rapids and the pool's foam; `the_foot_of_a_fall_is_white` guards the foot. The toothed edge under the left rock is the limit already accepted for lakes (ENV-38).
3. **ENV-41's picture.** Each rock has white at its shoulder and the river away from them is calm. A few single white pixels and the blue foam in a rock's shadow are accepted.
4. **`city_rain_falling.png`.** Rings differ in size and strength, lie flat and show no grid; the runs are upright and faint. Every ring is only darker than the puddle, probably because a pixel covers 8 mm or more and the slope is flattened as ruled. *Condition:* before ENV-47's look is called checked, one enlarged picture for the sheet (no golden) of a puddle at 20 mm/h with pixels of 4 mm or less along the view and a sky or lamp that is not even. Rings must show light and dark sides. If they still only darken, that is a fault to mend first.
5. **The foam's share.** The bare thresholds of item 7 were this ruling's mistake: they assumed the fold of the whole sea, but the layers hold only its finest waves. Scaling the fold for each wind and keeping the ramp from 0.6 to 0.2 is the right repair. Say that 20 m/s gives 16% near the eye with drying foam, and that drying foam ends at about 80 to 100 m.
6. **A gale.** Up close the foam reads as ice floes: solid patches many metres across, almost one even white inside, some an even grey. ENV-49 mends it. Until then no storm at sea is signed off for its look.

*Carried to VER-23, in motion on a real GPU:* glitter and the dark wave faces, for flicker; foam drying and the edge of its map; the rapids; a boat drifting past rocks; rings and runs under temporal antialiasing, and whether the runs can be seen at a normal distance. *To VER-20:* the timings each package names. All stay at `review`.

## Second addendum, 2026-12-29: ENV-47's close-up, and where ENV-32's layers end

Decision Maker (delegated by the project owner). Judged from the close-up picture, pixel by pixel, and from the code. Nothing was built or run by the Decision Maker.

1. **ENV-47, the close-up of the rings: condition met.** The rings have light and dark sides: 869 pixels more than 3 of 255 lighter than still water, 759 more than 3 darker. A ring across the reflection of a kerb bends it as water does. The few pixels that sparkle on small, young rings fit a glint of the faint sun and are not a fault; VER-23 looks at them in motion under a stronger sun, and if they flash there a package is opened. `city_rain_falling.png` stays approved as `f2184b5c`; if it has to be blessed again, it comes back.
2. **ENV-32, where the drawn layers end: confirmed.** With ENV-33's grid on they end at the shorter of 4 grid cells and the shortest wave left in the queried sum. This replaces "4 texels of ENV-33's grid when it is on" in item 7. The wavelengths between the two are carried by the sum's own waves, each of which has the energy of its whole slice of the spectrum, so nothing is missing. With a grid of 64 the two ends meet at about 11 m/s of wind (worked out, not run).

*Carried to VER-23:* a sea at 5 m/s with the grid on beside one with it off, to see whether the few separate waves in that band look regular.

## Third addendum, 2026-12-29: protected files, and foliage's module hash

Decision Maker (delegated by the project owner). By reading only; nothing was built or run by the Decision Maker.

1. **`engine/ci/code-pins/allow.ron`: approved.** Two new `call-only` rows, `Rivers::feet` and `fn view_head`. Each uses its closure during the call and returns plain values. `pending_max` stays 200.
2. **`STANDARD_HASHES_BEFORE_VT`: re-recording foliage's hash is right.** The only shader text that differs is the parameter in foliage's model word, 0 to 64 (`PARAM_NO_PUDDLES`), as ENV-35's text foresaw. A game's own foliage materials on the standard model are cooked again too. If any other hash moves it comes back. The hash moved in ENV-35's commit and was recorded six commits later, so the test fails on the commits between.
3. **How `engine/ci/web-storage-targets.ron` is updated.** Two listed tests were renamed (`skin_and_sky_are_left_alone`, `other_renderers_draw_it_per_vertex`), for which the tool asks for `web-storage --full --update`. That run was ruled for, and tried: it was stopped by the session's 2-hour limit after 2,129 of 3,390 tests, none failed. The approved fallback was then used once: only the two dead entries and their comments were taken out by hand, and `web-storage --update` wrote the rest.
4. **Still owed.** `web-storage --full` must pass before any package of this ruling is marked `done`, on a machine that can run it to its end. If it changes the file, the diff comes back for a ruling. It does not hold up the merge.

## Fourth addendum, 2026-12-29: `web-storage-targets.ron`, the diff

Decision Maker (delegated by the project owner). The old and new files were compared by script, and the saved logs were read.

**Approved, on condition that plain `web-storage` passes on the merged tree with the file as committed.**

- 95 entries became 100: the two renamed tests went, seven were added, the other 93 keep their order. `exempt`, `exempt_crates`, `features` and `profile_absent` are unchanged.
- 684 pipelines became 730: 14 went and 60 are new. Each of the 14 is back under a new signature. The causes given (the weather bindings, the sea, VFX-23's map) are inferred from what each package changed, not proved. `char.gbuffer.two_sided` is CHAR-51's: the old list had not caught up.
- The tool skips tests reached only through helpers. In place of naming them, every test of ten crates was run under the same profile: no pipeline is missing from the file and none is over 8. Tests of the other scanned crates are left to the full run that is owed.
- `euc_renderer`'s `bench_frame_steady_state` allocates 105 times against its 95 under the web profile, and 93 as the gate runs it. The step does not run it and its bound stays. `main` was not tried under the profile.
- If the plain step takes over its 600 s, say so in the PR and file it; do not trim entries by hand. If the file has to change again, the new diff comes back.

## Fifth addendum, 2026-12-30: ENV-49's foam, and a review of VER-79

Decision Maker (delegated by the project owner). Read at `ce03a836c` over `d60f65240`. Nothing was built or run by the Decision Maker.

1. **ENV-49, the look: approved, with both goldens.** `ocean_noon.png` (`586b1f43`) moved and `ocean_gale.png` (`fb084164`) is new. Other bytes are a new check, and the FLIP bound stays 0.010. The old foam was solid, rounded patches like ice floes; the new is torn into strands with dark water between them, wide patches keep their holes, and drying foam ends in thin lines instead of an even grey. It runs one way in the high view, with no repeat seen. At noon 5.7% of the pixels move by more than 2 of 255, foam flecks only. Accepted: a few patches near the eye are still fairly solid for a metre or so; small pale crumbs beside the strands come from the folds, as before; the drawn share at 20 m/s is 0.147 for 0.105 observed, inside the bounds.
2. **ENV-49, the code.** One low defect, fixed since: on a sea that turned to one without a wind the old foam turned to lie along x. Nothing found far from the origin, no jump at a turn between two winds (holes look greyer in the middle of one, accepted), and rivers and falls keep their bits.
3. **VER-79, the code.** Two test programs that a run in one go builds were left out of the parts, because another member turns on their feature. A test that failed could be run again until it passed with no trace. The commit was read after the build. Parts from different adapters could be mixed, and a parts directory inside the repository stopped the run after a crate. All five are fixed, see below.

*Carried to VER-23:* shimmer of thin strands at middle distance, since the pattern is now drawn out to pixels of 1.6 m where it stopped at 0.4 m, and foam while the wind turns. *Carried to VER-20:* the cost, up to five noise reads for three, and twice that while the wind's direction turns.

## Sixth addendum, 2026-12-30: VER-79 after its fixes, and the full run

Decision Maker (delegated by the project owner). Checked by reading `ce03a836c..293184ea5`. Nothing was built or run by the Decision Maker.

1. **The five defects of VER-79 and ENV-49's are fixed.** That the run fails when cargo builds no program for a wanted test target has no test of its own, which is accepted. `--filed` goes by a test's name only and does not complain about one that matches nothing; the record gives the filed id for each name.
2. **Known gap, filed as VER-80; it does not block.** A run stopped in the middle of a crate writes no part, so a failure in it is only in its log. A failure is also lost when a test's process cannot be started, and when a `--native` run replaces a part that holds failures. Until VER-80 each try keeps a log of its own, and every log of a try that stopped early is searched for `FAILED` before the join. The record says which logs were searched and what was found. A test found that way is filed and named in the record, because `--filed` cannot carry it. A test that was running when the run was stopped counts as not run.
3. **VER-79 may land and stays at `review`.** The parts made at `293184ea5` count as the full run owed for PR 1218's packages, and for VER-79's own condition, if all of them and the join are of that commit with the tree unchanged, no part takes over 90 minutes, the join passes without `--native`, the logs are kept and searched as in item 2, and the engine tree that lands on `main` is that commit's.
4. **The commit may be the next one.** The change of two `xtask` tests to `euc_verify_harness::scratch_dir`, read as a diff over `293184ea5`, alters nothing that the run does, so the commit that adds it, with no other change under `engine/`, takes the place of `293184ea5` in item 3 on the same terms; the record gives its hash, and no part or join of `293184ea5` is mixed with it.
