# CHAR-28 expansion ruling: crowd body and impostor cross-fade (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked for CHAR-28 to be expanded into a full WP that one agent can
finish and test in this container: 4 CPU cores, lavapipe and no GPU, no network for new crates,
no person to ask for weeks. `reviews/p5/next-wp-after-char08-ruling.md` put CHAR-28 after CHAR-29
and left it one open choice: "Whether both forms cast inside the band, or the shadow switches at
its middle, is chosen when this is expanded." The outline also leaves the band's width, its
pattern, what drives it and the margin's form to this expansion. Ollie is away, and the standing
instruction sends these decisions here. Nothing in this ruling marks an Open section Decided
(R16).

I read the following at the worktree's head, b0886e90 (CHAR-29 on CHAR-25 on CHAR-08). No cargo
command was run for this ruling.

Docs:
- AGENTS.md; `docs/game-engine/build/README.md` (picking a WP, provisional dependencies, the
  rules for every WP);
- `reviews/p5/next-wp-after-anim10-ruling.md` (R2, where CHAR-28 was filed),
  `next-wp-after-char08-ruling.md` (its shadow sentence) and `char29-expansion-ruling.md` (the
  format);
- the character rendering build spec: "Where the code stands", CHAR-08, CHAR-25 and CHAR-29 with
  their `Built` paragraphs, and the CHAR-26 to CHAR-30 outlines;
- the character rendering module spec: Implementation status (CHAR-08, CHAR-25, CHAR-29, Still to
  do), LOD selection and its table, Crowds, Data formats (CVars), Invariants, Known traps, Human
  review required, Risks and open questions, Design decisions;
- `character-rendering.settings.ron`, geometry's `geo.imposter_fade_m` row and
  `docs/game-engine/settings.md` (fields, `live`, the comment rule for numbers the spec does not
  give);
- `progress.md` (row 19, section 19) and `docs/what-to-use.md` (the crowd row).

Code:
- `euc_char_render`:
  - `src/crowd.rs`: `CrowdForm`, `CrowdImpostorStats`, `CROWD_GROUP_NO_SHADOW`, `MeshEntry`
    (`grouped`), `Member`, `CrowdState` (`candidates`, `verdicts`, `lod2_cap`), `Verdict`,
    `group_key`, `CrowdState::prepare` (the body list, the shadow view lists, `map_members`),
    `entry_words`, `push_entry`, `remove_groups`, `remove_mesh_groups`, `decide`, and
    `VS_CROWD_WGSL` (`vs_crowd`, `vs_crowd_depth`);
  - `src/feature.rs`: the module doc, `DRAW_WGSL` (`CharOut`, `vs_deformed`, `fade_noise`,
    `fs_character`), `KEYS`, `update_scene`, `apply_setting`, `counters` and CHAR-25's latch,
    the character entry words;
  - `src/lod.rs` (`CharacterLodChain::classify`, `distances_m`, `screen_distance`);
  - `src/casters.rs` (the crowd branch reads the same eight words);
  - `tests/crowd_impostors.rs`, `tests/crowd_shadows.rs`, `tests/ecs.rs`, `tests/ecs_tiers.rs`
    (every member distance and every assertion on forms, groups and counters);
- `euc_geometry`: `src/impostor.rs` (`band_share`, `CasterForm`, `CasterSwitch`, `set_group`,
  `set_opacity`, `ImpostorRange`, `door`, `faded_out`, `fs_impostor`, `fs_impostor_shadow`, the
  group casters at their opacity), `src/culling.rs` (`IMPOSTER_FADE_M`, `BAND_WGSL`), and
  `lib.rs` (`band_share` is exported);
- `euc_renderer`: `src/shaders.rs` (`DRAW_FADE`, `DRAW_FADE_MAX_SLOT`, `draw_entry`,
  `draw_slot`, `draw_fade`, `screen_door`, `mesh_faded_out`, `finish`, `fs_gbuffer`,
  `fs_shadow_fade`, `gbuffer_pixel`'s ids, the `InstanceIds` debug view).

## Question 1: is CHAR-28 ready, or blocked

**Ruling: CHAR-28 is not blocked.** It is expanded below, size **S**, with Depends on
`CHAR-08, CHAR-25`. CHAR-25 is added to the row because the shadow rule (R8) is a rule about its
groups and lists.

Why it is not blocked:
- **No Open question decides it.** The LOD table's cells, distances and caps are unchanged. The
  band and the margin are two new numbers the spec does not give, so they are settings (R12), and
  "Any change to the LOD table or the P5/P7 caps" (Human review required) is not touched: the cap
  stays a hard count (R7).
- **No other crate changes.** Geometry already has everything the impostor side needs (a group's
  screen-door opacity and `band_share`), and the renderer already has the body side
  (`draw_entry`, `draw_slot`, `mesh_faded_out`). Only `euc_char_render`, its tests, its settings
  file and docs change.
- **It is checkable here.** Every gate is pixel sets on lavapipe (exact, not compared by colour),
  forms, shares, stats and counters. Nothing is timed.

On the dependency rule: CHAR-07, CHAR-08, CHAR-25 and CHAR-29 are at `review` in this stack.
CHAR-28 lists CHAR-07, CHAR-08 and CHAR-25 (and through CHAR-07 ANIM-11) under Provisional
dependencies, and sits on CHAR-29's code. Stop condition 4 covers any of them moving.

## What the code has, and the gaps that shape the ruling

1. **CHAR-08's switch is one frame, by form.**
   - `decide` (in `update_scene`) gives each member a `Verdict` (`Body`, `Far`, `OverCap`) and a
     `CrowdForm`. `prepare` skips `Impostor` members, and `decide` writes each mesh's impostor
     members into its groups: key `k` (casting, `ImpostorRange::shadows` on) and
     `k | CROWD_GROUP_NO_SHADOW` (not casting), each at opacity 1.
   - The cap sorts body candidates in view by (not a player, distance, id) and turns everything
     past `r.char.lod2_cap`. It keeps nothing from the frame before, so two members at nearly
     equal distance can trade places every frame.
2. **Geometry's band is per instance, in sixteenths, and complementary.**
   - `euc_geometry::band_share(past, band_m, slot)` gives the impostor's share in sixteenths:
     `1 + floor(past / band_m * 15)`, at most 15, inside the band; 0 before it, past it, with no
     band, or for a slot above `DRAW_FADE_MAX_SLOT`.
   - The mesh side: a draw entry made by `euc_renderer::shaders::draw_entry(slot, lod, share)`
     carries `DRAW_FADE`; `finish` puts `draw_fade(entry)` in `ids.y >> 8`, and `fs_gbuffer`
     drops a pixel when `mesh_faded_out(pixel, share)`, that is `screen_door(pixel) < share / 16`.
   - The impostor side: `faded_out` drops a pixel when `opacity < 1 && opacity <= door(pixel)`,
     and `door` is the same `screen_door`. So a group at opacity `share / 16` keeps exactly the
     pixels with `screen_door < share / 16`, which are exactly the pixels the mesh drops. Each
     side keeps what the other drops, and `share / 16` is exact in `f32`.
   - Opacity belongs to a **group**, not a placement.
   - A group's opacity also screen-doors its **shadow**: `fs_impostor_shadow` calls `faded_out`,
     and geometry's map casters draw each group "at its opacity". A fading group that cast would
     put the fade into the shadow.
3. **The crowd's words.**
   - `entry_words` makes a member's eight words, used three ways: the G-buffer list, each shadow
     view's list, and `map_members` for lighting's maps (`casters.rs`). Word 0 is the plain slot.
   - `vs_crowd` and `vs_crowd_depth` read it as `entry & SLOT_MASK`. A `DRAW_FADE` entry needs
     `draw_slot`.
   - `vs_crowd` already calls `finish(entry, …)`, so a `DRAW_FADE` entry's share would reach
     `CharOut.ids.y >> 8` with no new varying. `fs_character` (shared by `char.gbuffer` and
     `char.crowd`) never tests it.
   - `vs_crowd` passes `fade` 0. `fs_character`'s own fade (`Characters::set_fade`) uses
     `fade_noise`, which moves every frame. It is not `screen_door`, so it cannot be the body's
     side of a complementary split.
   - Character entries are plain slots below 2^28, so `draw_fade` is 0 for every character draw.
4. **Units.** Crowd distances are the LOD table's screen-size metres; the impostor column is
   `chain.distances_m[2]` (80 m by default). Geometry's `geo.imposter_fade_m` is real metres for
   GPU-scene instances, owned by geometry and applied by its culling feature; the character
   feature does not read it (`KEYS`).
   - Two existing tests shrink the column to 3 m (`near_impostors` in `crowd_shadows.rs`, the
     chain in `ecs.rs`) and put the member at a screen-size distance of about 3.79 m. A band of
     8 m would cover those members; a band of 10% of the column (0.3 m) does not.
5. **Shadows.** CHAR-25 casts a member by its one form: a body in the shadow view lists and
   `map_members`, an impostor through its mesh's casting group.
6. **Characters have no LOD fade.** Every character LOD draws its own mesh, and there is no
   single-character impostor. `set_fade` is a game's fade, and its shadow stays whole. So "as for
   characters" means: the fade does not reach shadows.
7. **Ids.** `gbuffer_pixel` writes `slot + 1`; `fs_impostor` writes 0, as the cleared G-buffer
   holds. So `DebugView::InstanceIds` tells a body's pixels from its impostor's and from the
   background.
8. **Existing tests the band would reach.** With the defaults of R3 and R7, only
   `a_member_is_a_body_or_an_impostor_never_both` (`crowd_impostors.rs`) puts a member in a band:
   it walks 60 to 100 m in 2 m steps, so 80, 82, 84 and 86 m fall in [80, 88). The others stay
   clear:
   - both P5 street tests: about 385 Active members are within 80 m against a cap of 200, so every
     fading member is past the cap (R6);
   - every test that shrinks the column to 3 m (point 4);
   - `ecs_tiers.rs` (4, 15, 50 and 120 m) and `impostor_groups_cast_no_shadow_and_go_on_destroy`
     (90 and 100 m).

   The cap tests keep their outcomes under the margin. Their first decision has no incumbent,
   and later reorderings are among incumbents or put players first (R7).

## Rulings

**R1. Scope.** CHAR-28 builds, in `euc_char_render` only:
- **The band.** An Active or Reduced crowd member past the impostor distance, but inside a band
  `r.char.crowd_fade_pct` of that distance wide, is drawn as both forms. The renderer's screen
  door splits each pixel between them in sixteenths, as geometry's instances do (GEOM-25). Past
  the band it is its impostor alone.
- **The margin.** A body keeps its place under `r.char.lod2_cap` until a member
  `r.char.lod2_cap_margin_pct` nearer than it needs the place.
- **Shadows.** In the band the member casts as its body, whole (R8).
- **Reporting.** `Crowds::band_share`, `Crowds::band_stats` and two counters.

**R2. Cut, and filed or recorded.**
- **A fade at the cap switch and at a tier change: filed as CHAR-31** (outline below). A member
  turned by the cap, or by a tier change such as Active to Minimal at 40 m, still switches in one
  frame. The margin makes cap switches rare, but a walking camera still sweeps the cap boundary.
  Fading there needs a per-member timer and a short over-run of the cap. Both are more than an S.
- **A fade for crowd shadows** stays in "Still to do", as CHAR-25 left it.
- **Geometry and the renderer are not changed.** No per-placement opacity: share groups (R4) do
  the same thing with what exists.
- **Characters' own LODs** get no fade. Every LOD draws the same mesh (gap 6).

**R3. The band.**
- **Distance alone, no timer.** The share comes from the member's screen-size distance at each
  decision, as geometry's comes from the instance's distance. A member that stops in the band
  stays split. A timer would need state, a rate setting and a cap over-run (CHAR-31's problem).
- **Where.** The band runs past the impostor column, as geometry's does: from `D =
  chain.distances_m[2]` to `D × (1 + r.char.crowd_fade_pct / 100)`. `form()` still turns to
  `Impostor` where it did, at `D`. Inside the band, the body is also drawn.
- **Width: a new setting, a share of the column.** `r.char.crowd_fade_pct`, Int 0 to 50, default
  10, unit `%` (R12). The band is `D × pct / 100` screen-size metres: 8 m at the spec's 80 m,
  geometry's default width.
  - Geometry's `geo.imposter_fade_m` is not reused. It is real metres for scene instances, it is
    geometry's key, and the character feature does not read it. A crowd that follows a changed
    `r.char.lod_distances_m` keeps a band of the same screen size.
  - 0 switches at once, exactly as CHAR-08.
- **The share.** `euc_geometry::band_share(d - D, D * pct / 100.0, slot)`, with `slot` the
  member's scene slot. The quantization, the slot limit and the NaN rule are then geometry's.
- **Which rows.**
  - Only members whose verdict is `Far` and whose tier is `Active` or `Reduced` have a share.
    These are the rows whose LOD3 begins at `D`.
  - `Minimal` is an impostor at any distance: it has no body to fade from, so it gets no band.
  - `Player` is never `Far`, so it never fades.
  - A mesh with no impostor never fades: its far members are bodies (`no_impostor`), as now.
  - Characters, and the hero and player rows of the character path, are untouched.

**R4. The dither: complementary by construction.**
- **The body's side.**
  - In the G-buffer list only, a fading member's word 0 is
    `euc_renderer::shaders::draw_entry(slot, 0, share)`. A plain slot is used when that returns
    `None`, which `band_share` already rules out.
  - `entry_words` takes the share as a parameter: the G-buffer list passes the member's share;
    the shadow view lists and `map_members` pass 0.
  - `vs_crowd` and `vs_crowd_depth` read the slot as `draw_slot(entry)`.
  - `fs_character` gains one discard, after its derivatives and samples and beside its `fade`
    discard: `if (mesh_faded_out(in.clip.xy, in.ids.y >> 8u)) { discard; }`. It is a no-op for
    every character draw and every non-fading body (gap 3).
- **The impostor's side.**
  - Members fading at share `s` (1..=15) are placed in their mesh's group keyed
    `k | (s as u64) << CROWD_GROUP_FADE_SHIFT`, with `CROWD_GROUP_FADE_SHIFT = 33`, so the keys
    are distinct from CHAR-25's `k` and `k | CROWD_GROUP_NO_SHADOW`.
  - Each such group is written with `set_group`, then `set_range` with `ImpostorRange
    { min_distance: 0.0, max_distance: 0.0, shadows: false }`, then `set_opacity(key, s as f32 /
    16.0)`. This happens every time it is written, all inside `decide`, before any `prepare`.
  - Fading groups never cast (R8), so they are not split by `cast_shadow`.
  - A mesh has at most 17 groups.
  - `MeshEntry::grouped` covers all 17, so `remove_groups`, `remove_mesh_groups`, a refused
    group and `destroy` remove fading groups as they remove CHAR-25's. A refused write turns the
    mesh's members back to bodies with share 0, as now.
- **Why it is exact.** The body drops a pixel iff `screen_door < s/16`, and the impostor group
  keeps a pixel iff `screen_door < s/16` (gap 2). Every pixel both silhouettes cover shows exactly
  one form. Pixels only one silhouette covers show that form at its share.
- **The share is decided once.** `decide` stores it on the member (`Member::share`, in the same
  frame-late decision as the form), and `prepare` reads it. Both sides use the same share in the
  same frame.

**R5. Forms, API and stats.**
- `form()` keeps CHAR-08's meaning: `Impostor` from `D` on, the band included. `CrowdForm` gains
  no variant: the tests `match` it exhaustively. Its `Impostor` rustdoc gains "inside its band
  (CHAR-28) its body is drawn too, dithered".
- A member draws a body when its form is `Body`, or when it is `Impostor` with a share above 0.
  - `prepare`'s G-buffer list, shadow view lists and `map_members` use that test.
  - Impostor-alone members (share 0) go to the CHAR-25 groups as now.
- New API:
  - `Crowds::band_share(id) -> Option<u32>`: the impostor's share in sixteenths at the last
    decision, 0 when the member is not drawn as both forms; `None` for an unknown id.
  - `Crowds::band_stats() -> CrowdBandStats { fading: u32, held: u32 }`:
    - `fading`: members drawn as both forms;
    - `held`: R7.
  - `CROWD_GROUP_FADE_SHIFT` and `CrowdBandStats` are exported.
- `CrowdImpostorStats`'s fields and meanings are unchanged. `impostors` counts every placement,
  fading members included. So `CrowdStats::drawn + culled + impostors == members + fading`;
  CHAR-08's identity is the case `fading == 0`. The rustdoc of `impostors` says so.

**R6. The band under the cap.**
- **A fading member is a body candidate.** Its body costs what any body costs, so it takes a
  place under `r.char.lod2_cap` like a member before `D`: same key (R7), same order, in view
  only.
- **Past the cap**, its share becomes 0 and it is its impostor alone.
  - Its verdict stays `Far`, so it is not counted in `over_cap`. That counts members the table
    would draw as bodies.
  - It is not counted in `fading`.
- **Out of every kept frustum**, a fading member keeps its share and takes no place, as an
  out-of-view body takes none (CHAR-25's record).
- **Result.** Bodies drawn in view never exceed the cap, band or not. On a street past the cap
  (both P5 street tests) nothing fades, because every fading member is farther than every
  candidate before `D`.

**R7. The margin.**
- **Incumbency.** `Member::placed` is true when the member held a place under the cap at the last
  decision. It is false:
  - for a member just spawned;
  - after a decision with no table or no kept view;
  - for one out of view;
  - for one turned by the cap;
  - for an impostor alone.
- **The key.** Candidates sort by (not a player, key, id), where key is `d × (1 − m)` for an
  incumbent and `d` for a newcomer, with `m = r.char.lod2_cap_margin_pct / 100`.
  - A newcomer takes an incumbent's place only when it is nearer than the incumbent by more than
    the margin.
  - Incumbents among themselves, and newcomers among themselves, keep CHAR-08's order.
  - Players still come first, whatever the margin.
  - The cap stays a hard count: exactly `min(cap, candidates)` places.
  - The key is a pure function, `cap_key(distance, placed, margin_pct) -> f32`, unit-tested.
    `total_cmp` keeps a NaN distance last.
- **Its form: a distance fraction.**
  - Not a count slack: that would break the cap, which is Human review required.
  - Not frames: a hold time still lets two members swap every N frames, and needs a timer.
  - A fraction matches the screen-size table: the same fraction is the same change in screen
    size at any distance.
- **The setting.** `r.char.lod2_cap_margin_pct`, Int 0 to 50, default 10, unit `%`. At 10%, a
  pedestrian must be a tenth nearer, about a tenth taller on screen. 0 is CHAR-08's order
  exactly.
- **`held`.** In view, the number of non-player incumbents kept under the cap that are farther
  than the nearest non-player candidate the cap turned: the bodies the margin kept. It is
  computed in one pass with no allocation.
- **A camera cut** keeps incumbency. The cap converges once newcomers are more than the margin
  nearer, which after a cut most are. Recorded (R14), not handled: the crowd state has no
  camera-cut signal.

**R8. Shadows in the band: the body casts, whole, until the member leaves the band.**
- **The rule.** While a member is drawn as both forms, it casts as its body, in the renderer's
  shadow views and in lighting's maps, with no fade (plain entries, R4). Its fading group casts
  nothing (`shadows: false`). Past the band, its CHAR-25 group casts as it does now. A member
  with `cast_shadow` false casts nothing anywhere, as now.
- **So the shadow switches once, at the band's far end,** where the body stops drawing. It does
  not switch at the band's middle, and the two forms never cast together. Neither of the
  outline's two options works with what exists:
  - **Both forms cast.** The impostor's shadow would come from its fading group, and a group's
    opacity screen-doors its shadow (gap 2). The fade would reach the shadow, against the
    outline. Casting the impostor whole needs a second, shadow-only group at opacity 1 that main
    views do not draw. Geometry has no such group, and a range that hides a group from main views
    would be a trick on `ImpostorRange`. It would also double the casters in the band.
  - **A switch at the middle.** The impostor's half needs that same shadow-only group, for the
    same reason.
  - **The cost of the far end.** A body's shadow is swapped for its impostor's at one place.
    CHAR-25 measured that pair at IoU 0.995, and at `D × 1.1` the shadow is small on screen.
    That is the same swap CHAR-25 makes at `D` today. The move costs no new group and no double
    casting.
- **In `euc_client` games** crowd impostors still do not cast in lighting's maps (CHAR-30). There
  a pedestrian's cascade shadow now leaves at the band's far end instead of at `D`. CHAR-30 is
  unchanged.

**R9. How it composes.**
- **Tiers (CHAR-29).**
  - Active and Reduced fade (R3).
  - Minimal has no band. A member that becomes Minimal switches at once (CHAR-31).
  - Player never fades, and takes a cap place first.
- **ECS members** take the same path (`sync_crowds` then `decide`).
- **A promotion or demotion between character and crowd form** spawns a new id (CHAR-29). The
  new member starts with `placed` false and share 0, then is decided as any member is.
- **The hero cap and the character path** are untouched.

**R10. Counters.**
- `crowd_fading` (`band_stats().fading`) and `crowd_cap_held` (`band_stats().held`) appear
  together once either has been above 0, and stay, as CHAR-25's latch.
- A scene that never fades or holds reports CHAR-08's and CHAR-25's names exactly.
- No other counter changes.

**R11. Existing tests.**
- **One test changes.** `a_member_is_a_body_or_an_impostor_never_both` gains two statements at
  its start, one per rig, setting `r.char.crowd_fade_pct` to 0 through the rig's `set`. They are
  each asserted true. This follows CHAR-25's R8 precedent of one statement. The test is about the
  hard switch, which band 0 still is, and none of its assertions change.
- **No other test or expectation changes** (gap 8). If another one fails, that is stop
  condition 3.

**R12. Settings** (`character-rendering.settings.ron`, after `r.char.lod2_cap`, both
`live: true` because this WP reads them, both in `KEYS` and `apply_setting`):

```ron
        (
            // The spec gives no crowd cross-fade width (CHAR-28). 10% of the impostor distance
            // is 8 m at the spec's 80 m, geometry's `geo.imposter_fade_m` default.
            key: "r.char.crowd_fade_pct",
            name: "Crowd impostor cross-fade",
            help: "Width of the band past the impostor distance over which a crowd body dissolves into its impostor, as a share of that distance. 0 switches at once.",
            section: "Crowds",
            kind: Int(min: 0, max: 50),
            default: 10,
            unit: "%",
            scope: Game,
            cost: [Gpu],
            phase: 5,
            live: true,
            spec: "LOD selection",
        ),
        (
            // The spec gives no margin at the crowd body limit (CHAR-28). At 10% a pedestrian
            // must be a tenth nearer than a body to take its place.
            key: "r.char.lod2_cap_margin_pct",
            name: "Crowd body limit margin",
            help: "How much nearer a crowd character must be than one already drawn as a body to take its place under the crowd body limit. Higher values swap bodies and impostors less often.",
            section: "Crowds",
            kind: Int(min: 0, max: 50),
            default: 10,
            unit: "%",
            scope: Game,
            phase: 5,
            live: true,
            spec: "LOD selection",
        ),
```

- `apply_setting` accepts each in 0..=50 and refuses anything else, `Float` included.
- The defaults are constants in `crowd.rs` beside `DEFAULT_LOD2_CAP`.
- No other row changes, and no table distance or cap default changes.
- The `spec` heading is "LOD selection", which gains its paragraph (R15).

**R13. Crates and files.**
- `euc_char_render`:
  - `src/crowd.rs`: the share and `placed` on `Member`; `decide` (shares, the cap key, fading
    groups, `held`); `prepare` and `entry_words`; `grouped`; the two WGSL `draw_slot` reads;
    `band_share`, `band_stats`, `CrowdBandStats`, `CROWD_GROUP_FADE_SHIFT`, `cap_key`; the
    constants; the module doc's paragraph; and two unit tests;
  - `src/feature.rs`: the `fs_character` discard; `KEYS`; `apply_setting`; the band width and
    margin passed to the crowd state; the counters and their latch; the module doc's sentence;
  - `src/lib.rs`: the exports, and the crate doc's list of what is built;
  - new `tests/crowd_fade.rs`, and R11's two statements in `tests/crowd_impostors.rs`.
- Its `Cargo.toml` is unchanged: `euc_geometry` and `euc_renderer` are already dependencies.
- `euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation` and `euc_client` are
  not changed. Nor are `layers.ron`, `engine/ci` and `deny.toml`. No golden, baseline or budget
  row changes, and no crate is added.

**R14. The person check and the records.**
- **Person check for VER-23.** On a real GPU, with real crowd content and TAA on, a viewport
  walking down a street:
  - the band reads as a dissolve, not as noise;
  - the shadow swap at the band's far end is not seen;
  - bodies and impostors do not visibly trade places at the cap.

  The PR carries forward CHAR-07's, CHAR-08's, CHAR-25's and CHAR-29's person checks.
- **Recorded for a person, not decided:**
  - the two defaults (10% band, 10% margin);
  - fading bodies count under `r.char.lod2_cap`, so near the cap a member past `D` loses its
    body first;
  - the shadow switches at the band's far end (R8);
  - cap and tier switches still pop until CHAR-31;
  - incumbency survives a camera cut.

**R15. Docs.** These are listed at the end.
- **Module spec.**
  - The new Implementation status paragraph.
  - The CHAR-08 paragraph's one addition.
  - "Still to do".
  - A short paragraph in "LOD selection" after the P5 budgets paragraph, which the two settings'
    `spec` field names. It describes the band and the margin, and says neither changes the table.
- **Build spec.** The WP, "Where the code stands", the Level now row, the settings count, and
  CHAR-31.
- **`progress.md`, `docs/what-to-use.md` and the settings file.**
- No guide page covers 3D crowds, so `docs/guide/` and the `make-a-game` skill are unchanged, as
  CHAR-07, CHAR-08, CHAR-25 and CHAR-29 ruled.

**R16. Open sections.** Nothing here decides an Open item:
- the spec's open question on vertex animation textures is untouched;
- the PR must not edit the LOD table, "Risks and open questions", Design decisions, Human review
  required, the Data formats CVars line or the Definition of done boxes.

## The full WP (replaces the CHAR-28 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-28 Crowd body and impostor cross-fade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-08, CHAR-25 | todo |

**Goal.** A crowd member no longer switches between its body and its impostor in one frame:
- **The band.** An Active or Reduced member past the impostor distance is drawn as both forms
  over a band `r.char.crowd_fade_pct` of that distance wide. The renderer's screen door splits
  each pixel between them in sixteenths, as geometry's instances do (GEOM-25), so each form keeps
  exactly the pixels the other drops. In the band the member casts as its body, whole; past it,
  as its impostor.
- **The margin.** A body keeps its place under `r.char.lod2_cap` until a member
  `r.char.lod2_cap_margin_pct` nearer than it needs one, so members at nearly equal distance do
  not trade forms.

The table, its distances and the cap are unchanged. Ruling:
`reviews/p5/char28-expansion-ruling.md` (R1 to R16).

**Read first.** The ruling. Module spec: Implementation status (CHAR-08, CHAR-25, CHAR-29); LOD
selection; Crowds; Invariants; Known traps; Human review required. In this build spec: CHAR-08,
CHAR-25 and CHAR-29, with their `Built` paragraphs. GEOM-24 to GEOM-26 in the geometry build
spec. Code:
- `euc_char_render`:
  - `src/crowd.rs`: `CrowdForm`, `CrowdImpostorStats`, `MeshEntry::grouped`, `Member`,
    `CrowdState`, `Verdict`, `group_key`, `prepare`, `entry_words`, `push_entry`,
    `remove_groups`, `remove_mesh_groups`, `decide`, `VS_CROWD_WGSL`;
  - `src/feature.rs`: `DRAW_WGSL` (`vs_deformed`, `fs_character`), `KEYS`, `update_scene`,
    `apply_setting`, `counters` (CHAR-25's latch);
  - `src/lod.rs`: `classify`, `distances_m`;
  - `tests/crowd_impostors.rs` (`rig`, `Rig::set`, `capture`, `covered`,
    `a_member_is_a_body_or_an_impostor_never_both`) and `tests/crowd_shadows.rs`
    (`shadow_depth`, `crowd_counter_names`);
- `euc_geometry`: `band_share`, `Impostors::set_group`, `set_range` and `set_opacity`,
  `ImpostorRange`, and in `src/impostor.rs` the WGSL `door`, `faded_out`, `fs_impostor` and
  `fs_impostor_shadow`;
- `euc_renderer::shaders`: `DRAW_FADE`, `draw_entry`, `draw_slot`, `draw_fade`, `screen_door`,
  `mesh_faded_out`, `finish`, `fs_gbuffer`.

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`:
    - each member's share and `placed`;
    - in `decide`, the shares (R3), the cap key (R7), fading under the cap (R6), the fading groups
      (R4) and `held`;
    - `prepare`'s body test (R5) and `entry_words`' share;
    - `grouped` over 17 groups;
    - `draw_slot` in `vs_crowd` and `vs_crowd_depth`;
    - the API below, `cap_key`, the default constants, and the module doc;
    - two unit tests.
  - `src/feature.rs`:
    - the `fs_character` discard;
    - the two keys in `KEYS` and `apply_setting`;
    - the counters and their latch;
    - the module doc's sentence on crowd fades.
  - `src/lib.rs`: the exports, and the crate doc's list of what is built.
- Tests: new `euc_char_render/tests/crowd_fade.rs`; R11's two statements in
  `a_member_is_a_body_or_an_impostor_never_both`. No other test changes.
- Settings: the two rows of R12, `live: true`.
- Docs, as Step 7 lists.

No `Cargo.toml`, crate, third-party dependency, golden, baseline or budget row changes.
`euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation` and `euc_client` are
not changed.

**API.**

```rust
// euc_char_render::crowd
/// Shift of the impostor's share (1..=15, sixteenths) in the key of a crowd mesh's group of
/// members fading in their cross-fade band (CHAR-28). Such groups never cast.
pub const CROWD_GROUP_FADE_SHIFT: u32 = 33;
/// The cross-fade band and the cap margin at the last decision (CHAR-28).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdBandStats {
    /// Members drawn as both forms, in their band.
    pub fading: u32,
    /// Bodies the margin kept under `r.char.lod2_cap` over a nearer newcomer.
    pub held: u32,
}
impl Crowds {
    /// The impostor's share, in sixteenths, of a member drawn as both forms at the last
    /// decision; 0 when it is drawn as one.
    pub fn band_share(&self, id: CrowdId) -> Option<u32>;
    pub fn band_stats(&self) -> CrowdBandStats;
}
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **The settings and the pure parts** (R3, R7, R12): the keys, the constants, `cap_key`, and
   the share helper (`band_share(d - D, D * pct / 100.0, slot)`). Then the unit tests, and
   `cargo test -p euc_char_render`. Every existing test must pass unchanged at this step.
2. **The band** (R3 to R6): shares in `decide`, fading groups, `prepare` and the words, the
   shader lines. Then R11's two statements, and `a_member_walking_through_the_band_keeps_its_
   pixels` and `the_band_loses_at_most_a_share_a_frame`.
3. **Shadows and the cap** (R6, R8): the body test in the shadow lists and `map_members`, and
   fading under the cap. Then `a_fading_member_casts_its_body_and_takes_a_cap_place`.
4. **The margin** (R7): `placed`, the key, `held`. Then
   `ten_members_at_the_cap_change_form_at_most_once`, the gate.
5. **Counters** (R10). Then the counter part of the shadow test.
6. **Checks**: every command under Done when, the web profile run included.
7. **Docs** (R15):
   - **Module spec.**
     - A new Implementation status paragraph, "Done (crowd cross-fade and cap margin, CHAR-28,
       in review)", in the terms above, with the measured numbers. It records the items of
       ruling R14 for a person, and is provisional on CHAR-07, CHAR-08 and CHAR-25 (and
       ANIM-11).
     - In the CHAR-08 paragraph, after "stay bodies", add: "(with a cross-fade band past the
       impostor distance and a margin at the cap since CHAR-28, below)".
     - "Still to do":
       - "a cross-fade and a cap margin at the crowd impostor switch (CHAR-28)" becomes "a fade
         at the crowd cap switch and at a tier change (CHAR-31)";
       - the list of read `r.char.*` settings gains `r.char.crowd_fade_pct` and
         `r.char.lod2_cap_margin_pct`.
     - "LOD selection", after the P5 budgets paragraph, one paragraph: "Crowd bodies and their
       impostors (CHAR-28): an Active or Reduced crowd member past the impostor distance is drawn
       as both forms over a band `r.char.crowd_fade_pct` of that distance wide, split pixel by
       pixel by the renderer's screen door as geometry's instances are, and casts as its body
       until it leaves the band. A body keeps its place under `r.char.lod2_cap` until a member
       `r.char.lod2_cap_margin_pct` nearer needs it. Neither changes the table."

     Do not edit the LOD table, the Data formats CVars line, "Risks and open questions", Design
     decisions, Human review required or the Definition of done boxes.
   - **Build spec.**
     - This WP's Status and its `Built` paragraph.
     - "Where the code stands":
       - a bullet;
       - "Settings: 9 keys, 3 live (…)" becomes "Settings: 11 keys, 5 live
         (`r.char.lod_distances_m`, `r.char.hero_cap`, `r.char.lod2_cap`,
         `r.char.crowd_fade_pct`, `r.char.lod2_cap_margin_pct`)".
     - The Level now row gains "crowd cross-fade (CHAR-28)".
     - CHAR-31 appended after CHAR-30.
   - **`progress.md` and `docs/what-to-use.md`**, as the ruling's list says.

**Tests.** Generated neutral data only: `crowd_impostors.rs`'s bent tube, atlas, bake and rig
(copied into the new file, with `crowd_shadows.rs`'s `shadow_depth` and `crowd_counter_names`),
grey materials, no names from any game. GPU tests return early with no adapter. Views are 60°
(the reference field of view), so screen-size distances are distances to the tube's sphere
centre. Unless a test says otherwise, `r.char.lod_distances_m` is set to "1, 2, 6". That puts
the impostor column at 6 m, and the default band at 6 to 6.6 m, where a 2 m tube in a 256 × 256
view is about 70 rows tall.

Coverage comes from captures:
- an `Albedo` capture's pixels that differ from the empty scene's;
- a body's pixels are those of the `InstanceIds` capture that differ from the empty scene's.
  The G-buffer holds `slot + 1` for a body and 0 for an impostor, as for nothing.

Twins:
- B, the body: a rig whose member is `Player`, so it is a body at any distance;
- I, the impostor: a rig whose member is `Minimal`, so it is an impostor at any distance;
- F, the fading member: an `Active` member.

All three have the same transform, clip, frozen phase and heading.

`euc_char_render` (unit, `src/crowd.rs`):
- `cap_keys_favour_incumbents_by_the_margin`:
  - with 10%, an incumbent at 50 m keys at 45 m: a newcomer at 44.9 m sorts before it, one at
    45.1 m after it;
  - with 0%, the key is the distance;
  - a NaN distance sorts after every finite one under `total_cmp`.
- `crowd_band_shares_follow_geometry`, for D = 80 and 10%:
  - 0 at 79.9 m;
  - 1 at 80 m;
  - 8 at 84 m;
  - 15 at 87.9 m;
  - 0 at 88 m;
  - 0 for every distance at 0%, and with D at 0;
  - 0 for a slot above `DRAW_FADE_MAX_SLOT`.

`euc_char_render/tests/crowd_fade.rs` (GPU):
- `a_member_walking_through_the_band_keeps_its_pixels`: F, B and I walk from 5.6 m to 7.0 m and
  back, 0.02 m a frame, in lockstep (140 frames). On every frame:
  - **No hole.** Every pixel both B and I cover is covered in F.
  - **Nothing extra.** Every pixel covered in F is covered by B or I.
  - **The form and the share.**
    - `form` is `Body` and `band_share` 0 before 6 m;
    - `form` is `Impostor` from 6 m;
    - `band_share` equals `euc_geometry::band_share(d - 6.0, 0.6, slot)` at the member's
      distance;
    - the share never changes by more than 1 between frames;
    - `form` changes exactly twice.
  - **The split.** Where B and I both cover at least 500 pixels, the share of them F draws as its
    body is within 0.08 of `(16 - s) / 16`, with s the share. It is 1 for a `Body` frame, and 0
    for an `Impostor` frame past the band.
  - On frames with a share, `band_stats().fading` is 1, `impostor_members` holds the member,
    and its body is in the batch.
  - The PR prints the B ∩ I, B \ I and I \ B pixel counts at 6.3 m.
- `the_band_loses_at_most_a_share_a_frame` (**the Scope's coverage gate**). F, B and I stand still
  at 6.2 m. B and I are captured once. The column walks instead: `r.char.lod_distances_m` is set to
  "1, 2, X" for X from 7.0 down to 5.4 and back, 0.02 a frame (160 frames), so the member passes
  through the whole band both ways.
  - With n = |B △ I|, assert n ≥ 24. Otherwise the test cannot see a pop: stop condition 6.
  - On every frame, the no-hole and nothing-extra checks above hold.
  - On every frame, `lost`, the pixels covered last frame and not this one, is at most
    `max(ceil(n / 8), 4)`. A share step moves about n/16.
  - The same walk with `r.char.crowd_fade_pct` 0 has a frame with `lost` ≥ `ceil(n / 2)`: the
    hard switch the band removes.
  - The PR prints the largest `lost` of each run.
- `a_fading_member_casts_its_body_and_takes_a_cap_place`, with a shadow view on the member, as
  `crowd_shadows.rs` makes one.
  - **Shadows.**
    - At 6.3 m (share 8): `shadow_stats()` is `{ casting: 1, shadow_drawn: 1 }`, and geometry's
      `impostor.shadow_drawn` does not grow over a frame.
    - At 6.3 m, the shadow view's depth equals B's exactly. The fade does not reach the shadow.
    - At 6.3 m, `set_range` on key `mesh | 8 << CROWD_GROUP_FADE_SHIFT` is accepted and on
      `mesh` is refused, and the scope has one group.
    - At 6.7 m: `band_share` is 0, `shadow_stats().casting` is 0, and `impostor.shadow_drawn`
      grows.
    - With `set_cast_shadow(false)` at 6.3 m: still one group at the same key, and casting 0.
  - **The cap.**
    - A member at 3 m and F at 6.3 m. With `r.char.lod2_cap` at 2, `stats().drawn` is 2,
      `band_stats().fading` is 1, `impostor_stats().impostors` is 1, and `drawn + culled +
      impostors == members + fading`.
    - With the cap at 1, F's `band_share` is 0, `fading` is 0, `over_cap` is 0 and `drawn` is 1.
  - **Tiers.** At 6.3 m, a `Minimal` member's `band_share` is 0, a `Player`'s form is `Body`,
    and a `Reduced` one's share is 8.
  - **Settings.**
    - `r.char.crowd_fade_pct` at 0 makes F at 6.3 m an impostor alone.
    - `r.char.crowd_fade_pct` at 50 makes it fade at 8.9 m.
    - For both keys, 0 and 50 are accepted, and -1, 51 and `Float(10.0)` are refused.
  - **Counters.**
    - Before any member has faded, with the table and no shadow view, `crowd_counter_names` is
      CHAR-08's seven exactly.
    - After a frame with F in its band, `crowd_fading` (1) and `crowd_cap_held` (0) appear.
    - They stay, at 0, once F leaves the band.
- `ten_members_at_the_cap_change_form_at_most_once` (**the Scope's cap gate**):
  - Ten members on a 40 m arc in one 96 × 96 view (headings −13.5° to 13.5°, 3° apart), at the
    default column, with `r.char.lod2_cap` at 5.
  - Each frame, member k's distance is `40 × (1 + 0.01 × sin(2π t / 23 + 0.7 k))`.
  - Over 300 frames after the first:
    - each member's `form` changes at most once;
    - from the second decision on, exactly 5 are bodies on every frame (`stats().drawn` 5,
      `impostor_stats().over_cap` 5);
    - `band_stats().held` is above 0 on some frame.
  - The same run with `r.char.lod2_cap_margin_pct` at 0 has more than 20 form changes, so the
    test can see the trade it prevents.
  - Then, at the default margin:
    - an impostor member moved to 30 m is a body on the next frame, and exactly one incumbent
      becomes an impostor;
    - one moved to 37 m (within the margin) stays an impostor;
    - one set to `Player` is a body on the next frame.

`euc_char_render/tests/crowd_impostors.rs`: R11's two statements.

**Settings.** `r.char.crowd_fade_pct` (Int 0 to 50, default 10, `%`) and
`r.char.lod2_cap_margin_pct` (Int 0 to 50, default 10, `%`) are added with `live: true`, as R12
writes them. No other row changes. `cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowd_fade`, `crowd_impostors`, `crowd_shadows`, `ecs`,
  `ecs_tiers`, `crowds`, `bench_crowd`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_fade --test crowd_impostors --test crowds`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry --test impostor` (unchanged)
- `cargo test -p euc_client --test crowd_frames --test population_tiers` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - the only edit to an existing test is R11's two statements, and no expectation changed;
  - no `Cargo.toml` changed;
  - `euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation` and
    `euc_client` are untouched;
  - the settings file gained exactly the two rows;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- Each pixel both forms cover shows exactly one. The body drops `screen_door < s/16` through
  `mesh_faded_out`, and the impostor's group at opacity `s/16` keeps exactly those. The share is
  decided once a frame in `decide`.
- Character draws and non-fading bodies take the new discard with a share of 0.
- Fading groups never cast. The shadow view lists and `map_members` carry plain entries, so no
  fade reaches a shadow.
- The cap stays a hard count. Players come first, and fading bodies take places.
- With both settings at 0, forms, groups, keys, stats and counters are CHAR-08's and CHAR-25's.
- The table's rows, distances and cap default are unchanged, and no Open section is edited.
- Nothing is allocated per member per frame beyond the placements each group is handed, as
  CHAR-08's groups are.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD
selection; Crowds).
````

## Changes to existing WPs in the same PR

- **CHAR-28** is replaced by the full WP above. Its metadata row becomes
  `| P5 | S | CHAR-08, CHAR-25 | todo |`, then `doing`, then `review`. The `review` row has a
  `Built` paragraph that says "Provisional on: CHAR-07, CHAR-08 and CHAR-25 (`review`), and
  through CHAR-07 ANIM-11 (`review`); it sits on CHAR-29's code".
- No other WP's text changes.

## New outline WP

Appended after CHAR-30 in the build spec:

````markdown
### CHAR-31 Crowd fade at the cap and tier switches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-28 | todo |

**Scope.** Filed by `reviews/p5/char28-expansion-ruling.md` (R2). CHAR-28 cross-fades a crowd
member over a distance band and keeps bodies under `r.char.lod2_cap` by a margin, but a member
the cap turns, or whose tier changes (for example Active to Minimal near the camera), still
switches between its body and its impostor in one frame. Fade those switches over a short time
with CHAR-28's complementary screen door: a per-member fade timer, a setting for its length, and
a rule for how far fading bodies may run over the cap while they fade. Gate: a member the cap
turns, and one made Minimal at 40 m, show no frame whose coverage loss exceeds one share step,
and the bodies drawn never exceed the cap by more than the rule allows.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD
selection; Crowds).
````

## Doc changes in the CHAR-28 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-28 replaced by the full WP (Depends on `CHAR-08, CHAR-25`; status `doing`, then `review` with `Built`). "Where the code stands": a bullet "Crowd cross-fade (CHAR-28, review): a crowd member past the impostor distance is drawn as both forms over `r.char.crowd_fade_pct` of it, split by the renderer's screen door, casting as its body; bodies keep their place under `r.char.lod2_cap` by `r.char.lod2_cap_margin_pct`"; "Settings: 11 keys, 5 live" with the two keys named. The Level now row gains "crowd cross-fade (CHAR-28)". CHAR-31 appended after CHAR-30 |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: "Done (crowd cross-fade and cap margin, CHAR-28, in review)" with the measured numbers and the R14 records; the CHAR-08 paragraph's addition; "Still to do" as Step 7 says. "LOD selection": the one paragraph after the P5 budgets paragraph. Not the LOD table, the CVars line, "Risks and open questions", Design decisions, Human review required or the Definition of done boxes |
| `docs/game-engine/modules/rendering/character-rendering.settings.ron` | The two rows of R12, after `r.char.lod2_cap` |
| `progress.md` | Status row 19: append ", crowd cross-fade: a crowd body dissolves into its impostor over a band past the impostor distance with the renderer's screen door and casts as its body there, and bodies keep their place under the cap by a margin (CHAR-28, review)"; in its last cell, "crowd cross-fade (CHAR-28)" becomes "crowd cap fade (CHAR-31)". Section 19: a Done bullet saying the same with the measured pixel numbers. The P5 To do line's "crowd body and impostor cross-fade (CHAR-28)" becomes "crowd fade at the cap and tier switches (CHAR-31)". Matrix rows are unchanged |
| `docs/what-to-use.md` | The "Hundreds of animated background people in a 3D world" row gains, before the CHAR-29 clause: "; they dissolve into their impostors over a band past 80 m (`r.char.crowd_fade_pct`) and keep their place under the cap by a margin (`r.char.lod2_cap_margin_pct`) (CHAR-28)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged (R15) |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Another crate or a protected file must change.** The band cannot be drawn without changing
   `euc_geometry`, `euc_renderer` or `euc_rhi`, or a `Cargo.toml`, `layers.ron`, `engine/ci` or
   `deny.toml`. Examples:
   - a per-placement opacity turns out to be needed;
   - `draw_entry`, `draw_slot` or `mesh_faded_out` cannot be reached from the crowd shader;
   - a group's opacity does not reach the GPU pool path.
2. **The two sides are not complementary.** The no-hole or nothing-extra checks fail on some
   frame, because the impostor's `door` and the body's `screen_door` disagree on a pixel. Report
   the pixels. Do not loosen the checks or add a tolerance.
3. **An existing test breaks**, other than R11's. Report it. Do not change a default or edit that
   test.
4. **CHAR-07, CHAR-08, CHAR-25 or CHAR-29 moves.** Their review changes `decide`, the groups and
   their keys, the words, the shadow lists or the tiers, or the batch is split so one leaves the
   stack.
5. **The shadow rule does not hold.** A fading member's shadow cannot equal its body's exactly,
   or the fading group casts.
6. **A number seems wrong.** Any of these:
   - the twins differ by fewer than 24 pixels (|B △ I| < 24), so the coverage gate cannot see a
     pop;
   - the split is outside 0.08 at 500 pixels;
   - the gate seems to need a changed table cell, distance, cap or default.

   Report the numbers. A larger view (320 or 384) may be tried for the first; nothing else
   changes.
7. **An Open question blocks.** A choice would settle the spec's vertex animation texture
   question.
8. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Then report. Run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.

## Notes for the implementer

- **Order.**
  - Do the pure parts first; they need no GPU.
  - Then the band, with R11's statements in place before you run `crowd_impostors`.
  - Then shadows and the cap, then the margin.
  - The two gates are `the_band_loses_at_most_a_share_a_frame` and
    `ten_members_at_the_cap_change_form_at_most_once`.
- **Frame order.**
  - The decision is a frame late: `decide` reads the view the last `prepare` kept.
  - Render one frame before the first assertion.
  - With a still camera, the form follows this frame's distance, as CHAR-08's walk test relies on.
  - Setting `r.char.lod_distances_m` between frames takes effect in the next `update_scene`.
- **Captures.**
  - `Rig::capture` renders a frame, so two captures of F in one step are two renders of the same
    state.
  - Capture the empty scene's `Albedo` and `InstanceIds` once, before spawning.
- **Lockstep twins.** Give B, I and F the same clip and phase, and the same heading every frame.
  Spawn them in the same order in their rigs, so their slots match.
- **Group writes.**
  - Write a fading group's placements, then its range, then its opacity, every frame it exists.
  - Remove a share's group in the frame it empties, as CHAR-25 removes its groups.
- **Commit and PR.** One commit, `CHAR-28 Crowd body and impostor cross-fade`, fourth in stream
  A's batch 3, on top of b0886e90. That makes five WPs, under the batching ruling's six. The PR
  section's first lines say:
  - the WP is provisional on CHAR-07, CHAR-08 and CHAR-25 (and ANIM-11), and sits on CHAR-29;
  - the person checks carried forward and the new one (R14);
  - the R14 records, for a person;
  - the one edit to an existing test (R11).
- **The board.** If the eucalyptus MCP server does not connect in the container, say so in the
  PR. The reviewer then updates the board.
