# WPART-42 Textured HLOD proxies: ruling on its open points (2026-12-23)

Decision Maker (delegated). Read at `6b6d95657`. Measured on a scratch copy with the committed tests,
a padding and level switch, and a box-field test; debug build, lavapipe. Nothing was changed here.

## Findings

- **The key is not read: true.** `eucalyptus-cook-world.rs` passes `HlodSettings::default()`; no crate
  names any of the five `world.hlod_*` cook keys as a string. At 512 the file would tell the settings
  page and `settings_get` that proxies get atlases when none do.
- **484 fit, 576 fail: true**, and it is arithmetic. A chart takes at least 1 + 2 × 4 = 9 texels a
  side, so 512 holds 56² = 3,136 at most. The 20,000-triangle cap can ask for more than that.
- **Worse, and not reported: an atlas can "fit" and be empty.** When charts shrink under a texel no
  texel centre falls in a triangle, nothing is baked and the atlas is flat grey, with no error and
  `texels_unmatched` 0. Boxes of five sizes: 484 at 512, and 121 at 256, baked 0 texels (mean albedo
  error 77 and 78 of 255, normals 90° off). This is a WPART-16 defect; it is harmless while nothing bakes.
- **The level numbers are right.** Reproduced: 1.02, 1.01, 1.02 with 1 to 3 levels, 2.75 with 4, 5.49
  with all. Padding 8 with 4 levels gives 1.23; padding 2 with 2 levels 1.02; padding 1 with 1 level
  1.01. So the rule is **levels = 1 + log2(padding)**.
- **Goldens.** The pixel counts and the 47 maximum in the Built table reproduce, `hlod_goldens` passes,
  and the eight images look the same as the old ones side by side.

## Decisions

**D1. The setting goes back to 0 in WPART-42.** settings.md lets an unread key be declared, but "nothing
pretends to work", and the other four cook keys declare what the code does. 512 ships in WPART-45, in
the change that reads the key and adds the fallback. This amends `reviews/wpart16-ruling.md` D6 and
its WPART-42 text ("WPART-42 sets 512"). WPART-16's two tests stay as they are.

**D2. No fallback in WPART-42; WPART-45 adds it.** The cook tries padding 4, 2, 1 at the asked side, then
doubles the side and starts again at 4, up to 4,096. Padding 1 takes 3 texels a chart: 512 holds 28,900,
over the 20,000 cap, so at the default settings no atlas grows past 512 (about 1 MB); 4,096 holds 1.86 M,
over the setting's 1,000,000 maximum. Rejected: growing the side first (4 to 16 MB a proxy, against D6's
1.5 GB); an untextured proxy (its parent must read a child's atlas, never its materials); failing.

**D3. Three levels stay.** Wider padding is refused: 8 takes 17 texels a chart, so 512 would hold 900, for
one more level. WPART-42 ties the constant to the cook's padding by a test. In WPART-45 the cook writes
only the levels its padding allows. Shimmer under a moving camera goes to VER-23.

**D4. The goldens' handling is accepted** (the WP's qa-lead check, delegated). The WP names no side, so 256
is allowed. Every mean is under the 0.01 bound, so they cannot tell an atlas from none: two asserts below.

## Change now, in WPART-42

1. `git checkout 8e78c6522 -- docs/game-engine/modules/world/world-partition.settings.ron
   engine/crates/world/euc_world_cook/src/hlod.rs`: default 0, and both comments back.
2. `euc_world_render/src/proxies.rs`: `ATLAS_LEVELS` becomes `pub const HLOD_ATLAS_LEVELS: usize = 3`,
   exported from `lib.rs`. Its doc says: 1 + log2 of the cook's `HLOD_ATLAS_PADDING_PX`; below the last
   level neighbouring charts mix, normals included; not a setting, because it follows the baked bytes.
   Drop "is filtered with its own texels": at the third level a tap can reach a neighbour's padding.
3. `tests/hlod.rs`: delete its own `ATLAS_LEVELS` and import the constant. Add
   `the_drawn_levels_are_what_the_cooks_padding_keeps_apart`:
   `assert_eq!(1u32 << (HLOD_ATLAS_LEVELS - 1), euc_world_cook::HLOD_ATLAS_PADDING_PX)`.
4. `hlod_goldens`, at its end: `hlod.upload_failures` is 0 and `hlod.atlas_bytes` is above 0. No re-bless.
5. `tests/common/mod.rs`: `ATLAS_PX`'s doc becomes "The side WPART-45 makes the default of
   `world.hlod_atlas_px`."; `GOLDEN_ATLAS_PX`'s "the default's" becomes "[`ATLAS_PX`]'s".
6. Build spec, WPART-42. Goal: "atlases become the default" becomes "WPART-45 makes atlases the default".
   Change: "`world.hlod_atlas_px` default 512" becomes "`world.hlod_atlas_px` stays 0
   (`reviews/p5/wpart42-ruling.md` D1)". Built: drop the sentence that says it is 512; `ATLAS_LEVELS`
   takes its new name; "a choice the WP does not make" becomes "D3 of the ruling". Still open becomes:
   Person check: a moving camera over distant atlas proxies, for shimmer (carried to VER-23); the
   real-GPU run and resident bytes (VER-23); the fallback, the empty atlases and the default (WPART-45).
   The goldens bullet becomes "Goldens looked at, delegated: `reviews/p5/wpart42-ruling.md` D4".
7. Same file: "Where the code stands" says the setting ships 0 and no cook reads it until WPART-45.
   WPART-16's Still open says "atlases are drawn (WPART-42, review); the setting stays 0 until WPART-45",
   and gains "Charts under a texel bake nothing and no error says so (WPART-45)".
8. Module spec, both atlas paragraphs, and `progress.md` row 11: "512 in the settings file" becomes "0
   until WPART-45". WPART-43: "step version 4" becomes "the next step version". Add WPART-45 below.
9. Run `cargo test -p euc_world_render -p euc_world_cook`, `xtask check-settings`, `xtask check-plan`, then the
   full `xtask ci`, which the WP's Done when asks for and which has not run. Status stays `review`.

## New work package (after WPART-44)

### WPART-45 HLOD atlases on by default

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-42 | todo |

**Goal.** Filed by `reviews/p5/wpart42-ruling.md`. `eucalyptus-cook world hlod` bakes a 512 atlas for
every proxy with a mesh, and no world the settings allow fails or bakes an empty atlas for its charts.

**Change.** `euc_world_cook`:
- `hlod_atlas.rs`, `bake`: for each side from `px`, doubling to 4,096, and each padding of 4, 2, 1, call
  `layout_charts`; take the first that fits. Only `ChartError::DoNotFit` goes on; past the last it is
  `HlodError::Atlas`, naming the cell and `world.hlod_max_triangles`. Dilate by the padding taken.
- `bake`: a triangle with area that claimed no texel bakes the texel its UV centroid is in, at its
  centroid, unless one is claimed there.
- `bake`: cook full mips, then keep the first `1 + log2(padding)`. `MHAT` v1 and `MHLD` v3 are unchanged.
- `Sampler::Atlas` keeps its child's level count, and `shade` samples no coarser level than the last.
- `BakedAtlas` returns `px` and `padding`; `desc.atlas_px` is that side. `HlodProxyStats` gains
  `atlas_padding: u32` (0 without one), packed (`PACK_HEADER` 48). `HLOD_STEP_VERSION` goes up by one.
- `hlod.rs`: `pub const HLOD_ATLAS_PX_DEFAULT: u16 = 512`; `HlodSettings::from_values(&Values)` and
  `load(project)` (`CONFIG_PATH` `config/world-partition.ron`), as `ImpostorCookSettings` has them. They
  read all five cook keys; a value outside its range keeps the default; an unset atlas key is 512; a side
  that is no power of two is passed on, so the cook refuses it. `Default` keeps `atlas_px` 0, for callers
  with no materials, and its doc says so. The binary calls `load(&project)`.
- `WorldHlodReport::lines` adds one line when any atlas has padding under 4 or a side above the asked one.

`euc_world_render/src/proxies.rs`: a texture may have 1 to all of its levels; the first
`HLOD_ATLAS_LEVELS` at most are drawn. In `unusable_atlases` "a texture with one level" becomes one with
a level more than its side has.

**Settings and docs.** The five cook keys gain `live: true`; `world.hlod_atlas_px` defaults to 512 and its
help adds that a crowded proxy gets thinner padding, then a larger side. Specs, `progress.md` row 11.

**Tests.** `euc_world_cook/tests/hlod_atlas.rs`, n × n boxes of five sizes and four colours in one level 1
cell: `crowded_charts_take_thinner_padding_then_a_larger_side` (side 256: n 11 gives padding 4, n 12
gives 2, n 22 gives 1; n 36 gives side 512, padding 2; levels 3, 2, 1, 2) and `every_chart_is_baked`
(the same four: mean albedo error ≤ 2/255 over the triangles by area, ≤ 1% of area off by more than 20/255,
normals ≤ 2° on average; n 11 fails before the change). `a_parent_samples_no_level_its_child_does_not_have`.
`tests/world_command.rs`: `the_command_bakes_atlases_at_the_projects_setting` (no file: 512; 64 in the
file: 64; 0: none; 300: refused) and `the_cook_defaults_are_the_settings_files` (`from_values` of nothing
against the settings file, read with `ModuleSettings::from_ron(include_str!(..))`).
`euc_world_render`: the IoU test again at padding 1 (IoU ≥ 0.9995, mean ≤ 2/255). WPART-16's
`atlas_px_zero_builds_todays_proxies` and every golden unchanged.

**Done when.** `cargo test -p euc_world_cook -p euc_world_render`; `xtask check-settings`; `xtask ci`.
**Still open:** cook time on the reference machine: VER-20 (0.7 to 1.2 s a 512 atlas in release here).
