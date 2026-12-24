# Next stream A WP after CHAR-26: choice and expansion ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked which WP should take the sixth and last place of batch 3, on top of
CHAR-26 (a4963b2a), and for that WP to be expanded into a full WP that one agent can finish and
test in this container. The container has 4 CPU cores, lavapipe and no GPU, about 9 GB of free
disk, no network for new crates, no subagents and no person to ask for weeks. Ollie is away, and
the standing instruction sends this decision here. Nothing in this ruling marks an Open section
Decided (R16).

I read the following at the worktree's head, a4963b2a. Batch 3 is CHAR-08 1cbf9e28, CHAR-25
54425306, CHAR-29 b0886e90, CHAR-28 14924b3a and CHAR-26 a4963b2a. It sits on batch 2 (ANIM-11,
BEH-11, NARR-09, WPART-15, CHAR-07, ANIM-10), over batch 1 (DEST-01, GAME-16, GAME-17, GAME-18,
NAV-08, PROC-13), none of it in `origin/main`. No cargo command was run for this ruling.

Docs:
- AGENTS.md; `docs/game-engine/build/README.md` (picking a WP, provisional dependencies, the WP
  format, the rules for every WP);
- `reviews/p5/next-wp-after-char08-ruling.md` (the model, and its "order after it"),
  `char28-expansion-ruling.md` (R2, where CHAR-31 was filed; R6 to R8, the band under the cap and
  its shadows; R11, how existing tests were touched), `char26-expansion-ruling.md` (R2, where
  CHAR-32 to CHAR-34 were filed), `stream-a-pr-batching-ruling.md` (six WPs a batch);
- the character rendering build spec: "Where the code stands"; CHAR-25 to CHAR-29 with their
  `Built` paragraphs; the CHAR-30 to CHAR-34 outlines; CHAR-10 and CHAR-11;
- the character rendering module spec: Implementation status (CHAR-08, CHAR-25, CHAR-28,
  CHAR-29, CHAR-26, Still to do); LOD selection and the paragraph CHAR-28 added; Crowds; Data
  formats (CVars); Performance budgets; Definition of done; Invariants; Known traps; Human review
  required; Risks and open questions; Design decisions;
- `character-rendering.settings.ron`; `docs/game-engine/settings.md` (fields, units, the comment
  rule for numbers the spec does not give);
- `progress.md` (status row 19, section 19) and `docs/what-to-use.md` (the crowd row);
- the P5 `todo` WPs of every stream A module, and the outlines `xtask plan --ready` offers (under
  "Why not the others"); the destruction build spec (DEST-01 at `review` in batch 1, DEST-02).

Code:
- `euc_char_render`:
  - `src/crowd.rs`: the `DEFAULT_*` constants, `CrowdForm`, `CrowdBandStats`,
    `CROWD_GROUP_FADE_SHIFT`, `MeshEntry`, `Member` (`share`, `placed`, `draws_body`),
    `CrowdState` (`candidates`, `verdicts`, `lod2_cap`, `fade_pct`, `cap_margin_pct`),
    `Candidate`, `cap_key`, `Verdict`, `crowd_band_share`, `decide` (all of it), `band_share`,
    `band_stats`, the unit tests;
  - `src/feature.rs`: `KEYS`, `update_scene` (where `decide` runs, and that it gets no frame
    time), `apply_setting`, `counters` and its two latches;
  - `tests/crowd_fade.rs` (the rig, `set`, `bodies`, the twins, `column_walk`, `cap_run`),
    `tests/crowd_impostors.rs` (`an_impostor_member_looks_like_its_body`,
    `a_member_is_a_body_or_an_impostor_never_both`, `the_cap_keeps_the_nearest_bodies`),
    `tests/ecs_tiers.rs`, `tests/crowd_shadows.rs`, `tests/crowd_variants.rs` (where each sets
    `r.char.lod2_cap` or a tier);
- `euc_renderer`: `src/feature.rs` (`update_scene`, `PrepareContext`: no frame time),
  `src/renderer.rs` (`FrameInput::time` reaches view uniforms and pass execution only),
  `src/shaders.rs` (`DRAW_FADE_MAX_SLOT`, `draw_entry`);
- `euc_geometry/src/impostor.rs` (`band_share`);
- `euc_client/src/features.rs` (`WorldFeatures::add`: lighting takes the character hook, and no
  impostor feature is added), for CHAR-30.

## Question 1: which WP takes the sixth place

**Ruling: CHAR-31 Crowd fade at the cap and tier switches**, size S, expanded below, with Depends
on `CHAR-28, CHAR-29`. CHAR-29 is added to the row because tier changes are half of this WP's
switches, and CHAR-29 is what makes a tier reach a crowd member. It goes in **batch 3**, as its
sixth and last WP.

Why:
- **It removes the pop the P5 street still shows.** On the P5 street, about 385 Active members are
  within 80 m and the cap is 200. So the cap boundary sits around 55 m, in plain view, and a
  walking camera sweeps it every second. CHAR-28's margin makes the swaps rarer, but each one
  that happens is still a one-frame pop between body and impostor. A pedestrian whose population
  tier drops to Minimal near the camera pops in the same way. CHAR-28 recorded both, "cap and
  tier switches still pop until CHAR-31". The Definition of done's P5 crowd line is the target
  this serves.
- **Everything it needs is in this stack.** CHAR-28 already has the complementary screen door
  (`draw_entry`, `mesh_faded_out`, share groups at opacity `s / 16`), 15 share groups a mesh,
  and incumbency under the cap. CHAR-26 split those groups by variant. CHAR-31 drives the same
  shares from a per-member timer. It needs no shader, no new group, no other crate and no new
  dependency. It adds one setting row.
- **It is checkable here without timing.** Every gate is a pixel set on lavapipe (holes and
  extras against twins, exact as CHAR-28's), a share sequence, a count of bodies against the cap,
  stats and counters. The timer counts decisions, not seconds (R4), so the tests are exact.
- **It is S, in one crate**, on code the implementer wrote two commits ago. Its one real risk is
  how many existing tests assert a one-frame switch. R13 bounds that.

On the dependency rule: CHAR-28 and CHAR-29 are at `review` in this stack, not merged. CHAR-31
lists them, and through them CHAR-07, CHAR-08 and CHAR-25 (and through CHAR-07 ANIM-11), under
Provisional dependencies, and it sits on CHAR-26's code. Stop condition 4 covers any of them
moving.

### The order after it

Batch 3 is then full: CHAR-08, CHAR-25, CHAR-29, CHAR-28, CHAR-26 and CHAR-31. Batch 4 starts on
a new branch. It goes on top of batch 3's head while stream A still has one branch (the batching
ruling's condition 6), or from `main` once the earlier batches have merged. This ruling does not
change how PRs are opened.

1. **DEST-02 Fracture processor (L)**, if DEST-01 has passed batch 1's review when batch 4
   starts. It is a P5 gate item and has waited since the CHAR-08 ruling. PHYS-04 is `done`. If
   DEST-01 has not passed review by then, CHAR-30 goes first and DEST-02 follows it.
2. **CHAR-30 Crowd impostor shadows in the client's lighting maps (S).** It needs CHAR-25 only.
   Its expansion must choose how `euc_client` takes an impostor table without breaking a game
   that adds its own `ImpostorFeature`.
3. **CHAR-32 Crowd meshes with parts (M).** It needs CHAR-26. Its expansion must choose how
   parts reach the impostor (a part mask in the bake, or a bake per outfit set). It is placed
   after CHAR-30 because that choice changes geometry's bake and its PSOs.

### Why not the others

- **CHAR-30 (S) now.** It is ready, but it changes `euc_client`'s `WorldFeatures`. That means
  geometry's impostor feature in every 3D game, the `FEATURES` and `FEATURES_WORLD_2D` name lists,
  and a game-facing choice of API that its outline leaves open. The client's frame goldens could
  move too. What it fixes is crowd impostors' cascade shadows past about 88 m, which are small on
  screen. CHAR-31 fixes pops at 40 to 60 m and stays in one crate. CHAR-30 goes in batch 4
  (above).
- **CHAR-32 (M).** It is bigger and has an open impostor choice that changes geometry's bake. It
  goes third in batch 4.
- **CHAR-33 (M)** needs CHAR-32. **CHAR-34 (S)** needs CHAR-10, which is a `todo` XL.
  **CHAR-27 (M)** is cook tooling whose crate is still to be chosen, and it is not on the gate.
- **DEST-02 (L).** Its base, DEST-01, is in batch 1's unreviewed PR, so it cannot be stacked
  here. It leads batch 4 once that passes.
- **ANIM-27 Crowd clip crossfades (S, on ANIM-11).** Two crowd clips at once would change the
  crowd list's eight words and `vs_crowd`. It also touches animation and `euc_client`'s
  `crowd_frames`, and the spec's Open question on who changes a crowd clip. Better after the
  crowd list stops changing; not now.
- **BEH-12, BEH-24 to BEH-29, NAV-21 to NAV-24, PROC-14, PROC-27, PROC-28, PROC-30, PROC-31,
  GAME-60, GAME-61, GAME-63, GAME-64, GAME-66, NARR-10, NARR-20 to NARR-23, WPART-39 to WPART-41,
  ANIM-28 to ANIM-33**: as the model ruling found. Each follows a batch 1 or batch 2 WP that is
  still unreviewed, and none closes a visible gap in the crowd path that this batch is building.
  BEH-24's evidence is wall-time benches, which decide nothing on 4 shared cores.
- **ENV-07 (L), ENV-24 (M), VFX-17 (M), WPART-16 (L), CHAR-11 (M), SCRIPT-07 (XL), TERR-13
  (XL)**: unchanged since the model ruling. There is no `ClothSim` for CHAR-11, no WASM runtime
  in `Cargo.lock` for SCRIPT-07, and no mesh shaders here for TERR-13. WPART-16's atlas needs
  MAT-08. Ocean, clouds and lit particles are not on the gate.

## What the code has, and the gaps that shape the ruling

1. **Every switch is decided once a frame, in `decide`**, from the last prepared frame's main
   view. `decide` runs in `update_scene`, which gets the GPU scene and the render world. It gets
   **no frame time**: `FrameInput::time` reaches the view uniforms and pass execution, and not
   `update_scene` or `prepare`. A timer in seconds would need a renderer change.
2. **The drawn state of a member is `(form, share)`**:
   - `Body, 0`: its body alone;
   - `Impostor, 1..=15`: both forms, its impostor taking that many sixteenths of its pixels;
   - `Impostor, 0`: its impostor alone.

   `draws_body()` is `form == Body || share > 0`. Groups are written only for `Impostor`
   members, keyed by share. So any state drawn as both forms must be `Impostor` with a share.
3. **What makes a member switch today:**
   - **distance**: Active and Reduced members cross `D` into CHAR-28's band, which already
     dissolves. With `r.char.crowd_fade_pct` at 0, the switch is hard, and CHAR-28's
     `column_walk(0)` asserts that pop;
   - **the cap**: `Verdict::OverCap` turns a body into its impostor, and a fading member past the
     cap loses its body (CHAR-28 R6), in one frame;
   - **the tier**: Minimal is `Impostor` at any distance, so Active to Minimal at 40 m is a
     one-frame switch. Player never fades;
   - **no table, no kept view, no impostor, or a refused group**: every member is a body at once.
4. **The cap is a hard count** of bodies in view (`min(cap, candidates)` places, players first,
   then `cap_key`). CHAR-28 ruled a count slack out because it would break the cap, which is
   Human review required. A body that fades out still draws, so a timed fade must either let
   bodies run over the cap or delay the incoming body.
5. **A fading entry needs a slot at most `DRAW_FADE_MAX_SLOT`** (2^24 − 1). `band_share` already
   returns 0 above it, and that member switches hard.
6. **Existing tests assert one-frame switches** after a cap or tier change. These include
   `an_impostor_member_looks_like_its_body`, `a_member_is_a_body_or_an_impostor_never_both`
   (its tier tail), `the_cap_keeps_the_nearest_bodies`, `cap_run` (via
   `ten_members_at_the_cap_change_form_at_most_once`),
   `a_fading_member_casts_its_body_and_takes_a_cap_place`, and maybe tests in `ecs_tiers.rs` and
   `crowd_variants.rs`. Tests whose cap or tiers are set before the first decision are not
   affected (R6). Each rig in `crowd_fade.rs`, `crowd_impostors.rs`, `ecs_tiers.rs`,
   `crowd_shadows.rs` and `crowd_variants.rs` can already set a key in one statement.
7. **`CrowdBandStats`** is built only in `src/crowd.rs`. Tests compare it whole between twin rigs
   or read single fields, so adding a struct beside it is safe. Adding a field would be safe too,
   but R9 keeps it unchanged.
8. **Disk**: about 9 GB free. One debug build of `euc_char_render`'s tests and one `xtask ci`
   fit, but not much more (stop condition 7).

## Rulings

**R1. Scope.** CHAR-31 builds, in `euc_char_render` only:
- **The switch timer.** A member that the cap turns, or whose tier makes it an impostor where its
  distance alone would not, dissolves from its body into its impostor over
  `r.char.crowd_switch_frames` decisions. When the reason goes away, it dissolves back the same
  way. It uses CHAR-28's screen door and share groups.
- **The cap stays hard.** A body coming in waits, drawn as its impostor, until a fading-out body
  frees its place. Out-fades are cut short only to make room for a player, or when the cap is
  lowered (R6).
- **Shadows**: as CHAR-28's band. A member drawn as both forms casts as its body, whole (R8).
- **One setting**, live (R10). **Stats and counters** (R9).

**R2. Cut, and recorded rather than filed.** No new WP is filed. These go in the spec's "Still to
do":
- **a crowd switch fade timed in seconds.** It needs frame time in `update_scene`, which is a
  renderer change (gap 1);
- **a fade for members that enter the view, or spawn, past the cap.** They take their form at
  once (R6), as CHAR-28's out-of-view members do;
- **a fade at the character ↔ crowd promotion.** That is animation's demotion (CHAR-29 spawns a
  new id), and it is not this WP's.

The existing "a fade for crowd shadows" item stays.

**R3. Which switches are timed.** For each member, `decide` first works out CHAR-28's result
exactly as now. Call it the **untimed share** `u`, in 0..=16:
- 0 for a body;
- the band share `s` (1..=15) for a member fading in its band;
- 16 for an impostor alone (`Far` past the band, `Far` with its band share dropped by the cap,
  `Minimal`, or `OverCap`).

It then works out the member's **distance share** `d`, in 0..=16. This is what CHAR-28 would give
an uncapped Active member at that screen-size distance, with that mesh and slot:
- 0 before `D`;
- `crowd_band_share` inside the band;
- 16 past it, or past `D` when the band is 0 or the slot is over `DRAW_FADE_MAX_SLOT`.

The member's **switch target** is 16 when `u == 16 && d < 16`, that is, when the cap or the tier,
not the distance, makes it an impostor. Otherwise the target is 0.
- **Distance alone is never timed.** With `r.char.crowd_fade_pct` at 0, a member crossing `D` still
  switches hard. CHAR-28's band and its tests are unchanged.
- **Untimed members.** Their drawn share is `u` and their timer is set to its target at once:
  - Players (they never fade, CHAR-28 R9);
  - members of a mesh with no impostor (`u` is 0);
  - members whose slot is over `DRAW_FADE_MAX_SLOT`.

**R4. The timer counts decisions, not seconds.**
- **The timer.** Each member keeps `switch_t`, in 0..=F, where F is `r.char.crowd_switch_frames`.
  0 means at the body's end and F at the impostor's end. Each decision that times the member
  (R6) moves `switch_t` one step toward its target: 0, or F. A decision that does not time it
  sets `switch_t` to its target at once. If F changes, `switch_t` is clamped to the new F; with
  F at 0, `switch_t` is always 0.
- **The timed share** is `switch_share(switch_t, F)`:
  - 0 when `switch_t` is 0;
  - 16 when `switch_t` is F;
  - otherwise `clamp(switch_t * 16 / F, 1, 15)`, with integer division.

  At F = 16 the timed share equals `switch_t`: one sixteenth a decision. It never moves by more
  than `ceil(16 / F)` sixteenths a decision.
- **The drawn share** of a timed member is `max(d, switch_share(switch_t, F))`, mapped to the
  drawn state as in gap 2:
  - 0 gives `Body, 0`;
  - 1..=15 gives `Impostor, s`;
  - 16 gives `Impostor, 0`.

  The `max` composes with the band. A member the cap turns inside its band keeps its band share
  until the timer passes it. A member past the band stays its impostor whatever the timer says.
- **Why frames.** `update_scene` has no frame time (gap 1), and the outline asks for a timer, not
  a distance. Counting decisions keeps every test exact. At the default, a switch takes about a
  quarter of a second at 60 fps and an eighth at 120 fps. That dependence is recorded for a
  person (R14). It is not hidden.

**R5. The default and its range.** `r.char.crowd_switch_frames`, Int 0 to 60, default 16, unit
`frames`:
- 16 steps the screen door by exactly one sixteenth a frame, the finest step it has;
- 0 is CHAR-28 exactly;
- 60 is one second at 60 fps.

The spec gives no number, so the settings row carries the comment `settings.md` requires
(R10).

**R6. The cap, kept hard.** After step 1 (the table) and step 2 (the cap) of `decide` as they are
now, a step 3 settles the timers. It goes in this order:
1. **Who is timed this decision.** A member is timed when:
   - F > 0;
   - it is not untimed under R3;
   - it was **decided** before, that is, at least one decision since it spawned had a table and a
     kept view;
   - it was in a kept frustum at the last decision and is in one now (CHAR-28's `seen`).

   Every other member takes its target at once. The no-table and no-view path, and a refused
   group, also clear `decided` and set `switch_t` to 0. So a member's first real decision, a
   member entering the view and a member leaving it all switch at once, as CHAR-08 and CHAR-28
   do.
2. **Step every timed member's `switch_t`**, and compute every member's drawn share (R4).
3. **Count the bodies.** In view, a member **holds** a place when it drew a body at the last
   decision, was in view then, and still draws one. A member is **admitted** when it draws a body
   now but did not hold one before. That covers a new member, one entering the view, and one
   whose timer starts back from F.
4. **Admit in the cap's order.** Players first, then step 2's sort. While the holding members and
   the admitted members together are fewer than `r.char.lod2_cap`, admit the next member. A
   non-player that cannot be admitted **waits**: its `switch_t` is set to F, so it is drawn as
   its impostor alone, and it is counted in `waiting`. It keeps `placed` from step 2, so it keeps
   its claim on a place at the next decision.
5. **Players are never kept waiting.** If a player cannot be admitted, a holding non-player whose
   target is 16 (one fading out) is **cut**: its `switch_t` is set to F, the largest `cap_key`
   first, and it is counted in `cut`. This repeats until the player fits. The same cut applies
   when holding members alone exceed the cap, because the cap was lowered.
6. **The invariant.** In view, the bodies drawn are never more than `r.char.lod2_cap`, on any
   frame, fading bodies included. This is CHAR-28's invariant with the timer on. If players alone
   exceed the cap, the cap's own order already turned them in step 2, as now.

The cost is that a swap at the cap takes about 2F frames: F for the old body to fade out while
the new one waits, then F for the new one to fade in. Exactly, it is 2F − 1 decisions (31 at the
default), because the new body is admitted on the decision the old one stops drawing. That is recorded (R14). No setting lets
bodies run over the cap. The over-run the outline asks for "a rule for" is ruled to be zero,
because a count slack is Human review required (CHAR-28 R7).

**R7. Forms, API and existing meanings.**
- A member drawn as both forms is `CrowdForm::Impostor` with `band_share() > 0`, whether the band
  or the timer put it there. `CrowdForm` gains no variant. Its `Impostor` rustdoc gains "or while
  its body dissolves at a cap or tier switch (CHAR-31)".
- `Crowds::band_share` returns the drawn share (1..=15), or 0, as now. Its rustdoc says so.
- **New:**
  - `Crowds::switch_share(id) -> Option<u32>`: the timed share, 0..=16, at the last decision;
    `None` for an unknown id;
  - `Crowds::switch_stats() -> CrowdSwitchStats`;
  - `CrowdSwitchStats { switching, waiting, cut }`:
    - `switching`: members drawn as both forms whose drawn share is their timed share and above
      their distance share;
    - `waiting`: R6.4;
    - `cut`: R6.5.
- `CrowdBandStats::fading` keeps counting every member drawn as both forms. Its rustdoc says
  "inside its band or in a timed switch". `held` is unchanged.
- `CrowdImpostorStats::over_cap` keeps counting `OverCap` verdicts drawn as impostors, a
  fading-out one included. A waiting member's verdict is `Body`, so it is not counted there; it
  is counted in `waiting`. The identity `drawn + culled + impostors == members + fading` holds as
  CHAR-28 wrote it.
- `CROWD_GROUP_FADE_SHIFT` and the 17 groups a mesh and variant are unchanged. A timed share uses
  the same share group as a band share of the same value.

**R8. Shadows.** As CHAR-28 R8:
- while a member is drawn as both forms, it casts as its body, whole: plain entries in the shadow
  view lists and `map_members`, and its share group casts nothing;
- when its body stops drawing, its CHAR-25 group casts;
- the shadow switches once, at the end of the fade-out or the start of the fade-in.

No shadow code changes. This follows from `draws_body()` and the share groups.

**R9. Counters.**
- `crowd_switching`, `crowd_switch_waiting` and `crowd_switch_cut` (from `switch_stats()`) appear
  together once any of them has been above 0, and stay. A third latch does this, as CHAR-25's and
  CHAR-28's do.
- A scene that never switches on a timer reports CHAR-28's and CHAR-26's names exactly.
- No other counter changes. `crowd_fading` now also counts timed switches, because it counts
  members drawn as both forms (R7). That is its meaning, not a change to it.

**R10. The setting row**, in `character-rendering.settings.ron` after `r.char.lod2_cap_margin_pct`:

```ron
        (
            // The spec gives no fade time at the crowd body limit or a tier change (CHAR-31).
            // 16 frames steps the screen door one sixteenth a frame, about a quarter second at
            // 60 fps. It counts frames, not seconds.
            key: "r.char.crowd_switch_frames",
            name: "Crowd switch fade",
            help: "Frames over which a crowd character dissolves between its body and its impostor when the crowd body limit or its population tier changes its form. 0 switches at once.",
            section: "Crowds",
            kind: Int(min: 0, max: 60),
            default: 16,
            unit: "frames",
            scope: Game,
            cost: [Gpu],
            phase: 5,
            live: true,
            spec: "LOD selection",
        ),
```

- The key goes in `KEYS`.
- `apply_setting` takes `Int` in 0..=60 only, and refuses other values and kinds, as
  `r.char.crowd_fade_pct` does.
- `DEFAULT_CROWD_SWITCH_FRAMES` (16) is `pub(crate)` beside the other defaults.

**R11. How it composes.**
- **Tiers (CHAR-29).** The `CharacterTier` component, `set_tier` and `client.population_tiers` all
  reach `decide` through `set_tier`. No ECS or client change is needed.
- **Promotion and demotion.** These spawn a new id (CHAR-29), whose first decision is at once
  (R6.1), as now.
- **Variants (CHAR-26).** A switching member's impostor is in its variant's share group, tinted
  as now.
- **The margin (CHAR-28).** `placed` is set in step 2, as now. A waiting member keeps it, and a
  member fading out has lost it.
- **No allocation per member per frame.** Step 3 reuses the kept `candidates` and `verdicts`
  (widen their tuples as needed). It walks `candidates` in step 2's order and allocates nothing.

**R12. Crates, layers, dependencies.** Only `euc_char_render` changes:
- `src/crowd.rs`, `src/feature.rs` and `src/lib.rs` (exports, and the crate doc's list);
- its tests;
- the settings file and the docs.

`Cargo.toml` is unchanged. `euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`,
`euc_animation`, `euc_population` and `euc_client` are not changed, and neither are `layers.ron`,
`deny.toml` or any shader. There is no new crate, golden, baseline or budget row.

**R13. Existing tests.**
- **The pin.** An existing test that fails at the default only because a cap or tier switch it
  asserts is now timed gets **one statement**: `r.char.crowd_switch_frames` is set to 0 through
  its rig's existing `set` helper (or `apply_settings`, where the rig has no helper). The
  statement goes right after its rig is made, or in the helper that builds its scene
  (`cap_run`), with the comment `// CHAR-31: the one-frame switch this test measures.` The
  test's name and every assertion stay. Each pinned test is named in the PR.
- **Expected**, from reading the tests (gap 6):
  - `an_impostor_member_looks_like_its_body`;
  - `a_member_is_a_body_or_an_impostor_never_both`;
  - `the_cap_keeps_the_nearest_bodies`;
  - `cap_run`;
  - `a_fading_member_casts_its_body_and_takes_a_cap_place`.

  Pin only tests that fail. Do not pin one in advance.
- **No pin, and stop condition 3:**
  - a test that fails at 0 as well, because that means CHAR-31 changed CHAR-28's behaviour;
  - a test that needs anything but the one statement;
  - more than eight tests that need it.
- No other existing test or expectation changes. The CHAR-28 band tests (`a_member_walking_
  through_the_band_keeps_its_pixels`, `the_band_loses_at_most_a_share_a_frame`) must pass
  unpinned, since distance is never timed (R3).

**R14. The person check and the records.**
- **Person check for VER-23.** On a real GPU with real crowd content and TAA on, a camera walking
  the P5 street at 60 fps and at 120 fps:
  - cap swaps and a pedestrian turned Minimal at 40 m read as dissolves;
  - a newcomer's wait as its impostor is not noticed;
  - the shadow's switch at the end of the fade is not seen.

  The PR carries forward CHAR-07's, CHAR-08's, CHAR-25's, CHAR-28's, CHAR-29's and CHAR-26's
  person checks.
- **Recorded for a person, not decided:**
  - the default of 16 frames;
  - the timer counts frames, not seconds, so its length depends on the frame rate;
  - the cap stays hard: a swap takes about 2F frames, and a newcomer waits as its impostor;
  - out-fades are cut for a player or a lowered cap;
  - members that spawn, enter the view or leave it switch at once;
  - existing tests pinned to 0 (R13).

  No LOD table entry, distance, cap default or bias changes.

**R15. Docs.** As listed at the end.
- The module spec:
  - a new Implementation status paragraph;
  - the CHAR-28 paragraph's "until CHAR-31" becomes "until CHAR-31, below";
  - "Still to do";
  - one sentence appended to the "Crowd bodies and their impostors (CHAR-28)" paragraph in LOD
    selection, which the new row's `spec` names.
- The build spec, `progress.md`, `docs/what-to-use.md` and the settings file.
- No guide page covers 3D crowds, so `docs/guide/` and the `make-a-game` skill are unchanged, as
  CHAR-07 to CHAR-29 ruled.

**R16. Open sections.** Nothing here decides an Open item:
- the spec's open question on vertex animation textures, and animation's on who changes a crowd
  clip, are untouched;
- the PR must not edit the LOD table, "Risks and open questions", Design decisions, Human review
  required, the Data formats CVars line or the Definition of done boxes.

## The full WP (replaces the CHAR-31 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-31 Crowd fade at the cap and tier switches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-28, CHAR-29 | todo |

**Goal.** A crowd member that `r.char.lod2_cap` turns, or whose tier makes it an impostor where
its distance would not, dissolves between its body and its impostor over
`r.char.crowd_switch_frames` frames. It uses CHAR-28's complementary screen door, and comes back
the same way. The cap stays a hard count: an incoming body waits as its impostor until an
outgoing one has faded. Ruling: `reviews/p5/next-wp-after-char26-ruling.md` (R1 to R16).

**Read first.** The ruling. Module spec:
- Implementation status (CHAR-08, CHAR-25, CHAR-28, CHAR-29, CHAR-26);
- LOD selection, and its CHAR-28 paragraph;
- Crowds; Invariants; Known traps; Human review required.

CHAR-28 and CHAR-29 in this build spec, with their `Built` paragraphs, and
`reviews/p5/char28-expansion-ruling.md` R3 to R8. Code:
- `euc_char_render`:
  - `src/crowd.rs`: `Member`, `CrowdState`, `Candidate`, `cap_key`, `Verdict`,
    `crowd_band_share`, `decide`, `band_share`, `band_stats`, the defaults and the unit tests;
  - `src/feature.rs`: `KEYS`, `update_scene`, `apply_setting`, `counters` and its latches;
  - `tests/crowd_fade.rs`, `tests/crowd_impostors.rs`, `tests/ecs_tiers.rs`,
    `tests/crowd_shadows.rs`, `tests/crowd_variants.rs`;
- `euc_renderer/src/shaders.rs` (`DRAW_FADE_MAX_SLOT`, `draw_entry`);
- `euc_geometry/src/impostor.rs` (`band_share`).

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`:
    - `Member::switch_t` and `Member::decided`;
    - `CrowdState::switch_frames`, `switch_stats` and `DEFAULT_CROWD_SWITCH_FRAMES`;
    - `switch_share`;
    - `decide`'s step 3: the timers, admission, waiting and cuts (R3 to R6);
    - `Crowds::switch_share`, `switch_stats` and `CrowdSwitchStats`;
    - the rustdoc of `CrowdForm::Impostor`, `band_share` and `CrowdBandStats::fading` (R7).
  - `src/feature.rs`:
    - the key in `KEYS` and `apply_setting` (R10);
    - the three counters behind their latch (R9).
  - `src/lib.rs`: exports, and the crate doc's list of what is built.
- Tests:
  - new: `euc_char_render/tests/crowd_switch.rs`, and unit tests in `src/crowd.rs`;
  - R13's one-statement pins, only in tests that fail.
- `docs/game-engine/modules/rendering/character-rendering.settings.ron`: R10's row.
- Docs as Step 8 lists.

No `Cargo.toml`, shader, crate, third-party dependency, golden, baseline or budget row changes.
`euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation`, `euc_population` and
`euc_client` are not changed.

**API.**

```rust
// euc_char_render::crowd
/// A crowd's cap and tier switches of the last decision (CHAR-31).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdSwitchStats {
    /// Members drawn as both forms by their switch timer rather than their band.
    pub switching: u32,
    /// In view, members with a place under `r.char.lod2_cap` drawn as their impostor alone
    /// until an outgoing body has faded.
    pub waiting: u32,
    /// Out-fades cut short for a player or a lowered cap.
    pub cut: u32,
}
impl Crowds {
    /// The member's timed share, 0..=16, at the last decision; `None` for an unknown id.
    pub fn switch_share(&self, id: CrowdId) -> Option<u32>;
    pub fn switch_stats(&self) -> CrowdSwitchStats;
}
/// The impostor's share in sixteenths `t` decisions into a switch of `frames` (R4):
/// 0 at 0, 16 at `frames`, otherwise `clamp(t * 16 / frames, 1, 15)`.
pub(crate) fn switch_share(t: u32, frames: u32) -> u32;
pub(crate) const DEFAULT_CROWD_SWITCH_FRAMES: u32 = 16;
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **The setting and the timer.** Add R10's row, `KEYS`, `apply_setting`, `switch_share`, its
   unit test, and the member fields, with no behaviour yet. Then run
   `cargo test -p euc_char_render`. Every existing test must pass.
2. **Step 3 of `decide`** (R3 to R6), and the stats. Run `cargo test -p euc_char_render`. Pin
   exactly the tests R13 allows, one statement each, and record each name for the PR. Stop
   under stop condition 3 if R13's limits are crossed.
3. **The cap and tier tests**: `a_member_the_cap_turns_fades_out_then_the_newcomer_fades_in`,
   `a_member_made_minimal_fades_out_and_back_in` and
   `the_switch_loses_at_most_a_share_a_frame`.
4. **Shadows and the at-once cases**: `a_switching_member_casts_its_body_whole` and
   `players_new_and_unseen_members_switch_at_once`.
5. **Counters** (R9): `switch_counters_appear_once_a_member_switches`.
6. **ECS and the street**: `a_tier_component_change_fades_the_crowd_body` and
   `a_p5_street_walk_keeps_the_cap_on_every_frame`.
7. **Checks**: every command under Done when, the web profile run included.
8. **Docs** (R15):
   - Module spec:
     - a new Implementation status paragraph, "Done (crowd fade at the cap and tier switches,
       CHAR-31, in review)", after CHAR-26's, in the terms above. It carries the measured
       numbers, R14's person check and its records, and "Provisional on CHAR-28 and CHAR-29
       (and CHAR-07, CHAR-08, CHAR-25 and ANIM-11), all in review";
     - in the CHAR-28 paragraph, "cap and tier switches still pop until CHAR-31" becomes "cap
       and tier switches still pop until CHAR-31, below";
     - in LOD selection, append to the "Crowd bodies and their impostors (CHAR-28)" paragraph:
       "A member the cap turns, or whose tier makes it an impostor, dissolves the same way over
       `r.char.crowd_switch_frames` frames, and a body coming in under the cap waits as its
       impostor until one going out has faded, so the cap stays a hard count (CHAR-31).";
     - "Still to do":
       - drop "a fade at the crowd cap switch and at a tier change (CHAR-31)";
       - add "a crowd switch fade timed in seconds rather than frames";
       - add "a fade for crowd members that spawn or enter the view past the cap";
       - add `r.char.crowd_switch_frames` to the list of settings that are read.

     Do not edit the LOD table, "Risks and open questions", Design decisions, Human review
     required, the CVars line or the Definition of done boxes.
   - Build spec:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a bullet after CHAR-26's, "Crowd switch fade (CHAR-31,
       review): a crowd member the cap turns or whose tier makes it an impostor dissolves over
       `r.char.crowd_switch_frames` frames with CHAR-28's screen door, and an incoming body
       waits as its impostor so the cap stays hard";
     - the settings line becomes "Settings: 12 keys, 6 live", with `r.char.crowd_switch_frames`
       added to the list;
     - the Level now row gains "crowd switch fade (CHAR-31)".
   - `progress.md` and `docs/what-to-use.md`, as the ruling's list says.

**Tests.** Generated neutral data only: CHAR-28's tube, its atlas and its baked impostor, grey
materials, and no names from any game. GPU tests return early with no adapter, and ran on
lavapipe here. "The share" of a frame is the impostor's share of the member's pixels: 0 as a
body, `band_share` when drawn as both, 16 as its impostor alone. "Holes and extras" are CHAR-28's
`holes_and_extras` against a body twin (tier `Player`) and an impostor twin (tier `Minimal` from
before its first frame). F is `r.char.crowd_switch_frames`.

`euc_char_render` (unit, `src/crowd.rs`):
- `switch_shares_step_at_most_a_share_a_frame`:
  - at F 16, `switch_share(t, 16) == t` for t in 0..=16;
  - at F 8: 0, 2, 4, …, 14, 16;
  - at F 4: 0, 4, 8, 12, 16;
  - for every F in 1..=60: it is monotone in t, 1..=15 strictly inside, 0 at 0 and 16 at F,
    and consecutive values differ by at most `ceil(16 / F)`.

`euc_char_render/tests/crowd_switch.rs` (GPU, on CHAR-28's rig with the column at 80 m unless
said):
- `a_member_the_cap_turns_fades_out_then_the_newcomer_fades_in`. `r.char.lod2_cap` is 1, and
  there are two Active members in view, each with its two twins. Incumbent I is at 30 m.
  Newcomer N starts at 50 m and moves to 20 m, more than the margin nearer. From that decision:
  - I's share is exactly 1, 2, …, 15 on decisions 1 to 15, then 16 on decision 16;
  - on decisions 1 to 15, N's share is 16 and `switch_stats().waiting == 1`;
  - from decision 16, N's share is exactly 15, 14, …, 1, then 0 on decision 31 (N is admitted
    on the decision I's body stops drawing);
  - over all 31 decisions, `bodies()` is at most 1 every frame, and holes and extras are 0 for
    both members every frame;
  - `over_cap` counts I while it fades and not N while it waits;
  - at F 0, the same move gives the CHAR-28 result in one frame.
- `a_member_made_minimal_fades_out_and_back_in`. One Active member at 40 m; `set_tier(Minimal)`.
  - Its share is exactly 1..=15, then 16; `form` is `Impostor` from the first of those frames.
  - `set_tier(Active)` brings it back exactly 15..=1, then 0, with `form` `Body` only at 0.
  - Holes and extras are 0 every frame.
  - At F 4, the shares are 4, 8, 12, 16.
  - Reduced to Minimal behaves the same. Minimal past the band does not fade, since its
    distance share is already 16.
- `the_switch_loses_at_most_a_share_a_frame`. As CHAR-28's `column_walk`, but the member stands
  still and its tier toggles Active, Minimal, Active, with 20 frames after each toggle, in a
  384 × 384 view. Then:
  - the most pixels lost from one frame to the next is at most `max(ceil(n / 8), 4)`, where n is
    |B △ I|;
  - at F 0, the same run loses at least `ceil(n / 2)` in one frame;
  - n is at least 24.
- `a_switching_member_casts_its_body_whole`. With CHAR-28's shadow view and a member at share 8
  of a tier switch:
  - `shadow_stats()` is `{ casting: 1, shadow_drawn: 1 }`;
  - its shadow depth equals its body twin's, texel for texel;
  - `impostor.shadow_drawn` does not grow;
  - its share 8 group's range has `shadows: false`;
  - at 16, its casting group casts (`impostor.shadow_drawn` grows) and `shadow_drawn` is 0.
- `players_new_and_unseen_members_switch_at_once`:
  - under cap 1, with one member fading out and a player coming in, the player is a body on the
    first frame, the out-fade is cut (`cut == 1`, its share 16), and `bodies()` is 1;
  - a member spawned past the cap is its impostor alone on its first decision;
  - a member out of every kept frustum that turns Minimal has share 16 on the next decision;
  - lowering the cap below the holding count cuts the farthest out-fades first, and `bodies()`
    never exceeds the cap;
  - with no table, every member is a body at once, and the next decision with a table and a
    kept view switches at once.
- `switch_counters_appear_once_a_member_switches`:
  - a scene that never switches on a timer reports exactly the counter names it reported before
    CHAR-31;
  - after one timed switch, `crowd_switching`, `crowd_switch_waiting` and `crowd_switch_cut`
    appear;
  - they stay, at 0, once nothing switches.
- `a_tier_component_change_fades_the_crowd_body`, on an ECS world built as `tests/ecs_tiers.rs`
  builds one. A crowd entity at 40 m gets `CharacterTier::Minimal`, then `Active` 20 frames
  later. Its shares follow `a_member_made_minimal_fades_out_and_back_in`'s sequences.
- `a_p5_street_walk_keeps_the_cap_on_every_frame`:
  - 1,000 members of two meshes with impostors, between 5 and 200 m, 10% Minimal and 20%
    Reduced, cap 200, a 320 × 180 view;
  - the camera walks 0.5 m a frame for 90 frames, and every 10 frames 20 members toggle
    Active ↔ Minimal;
  - every frame: bodies in view (`stats().drawn`) are at most 200, and `cut` is 0;
  - every member in a kept frustum on two consecutive frames changes its share by at most 1;
  - `switching` and `waiting` are above 0 on some frame;
  - at F 0, the same walk has at least one member whose share changes by more than 1 between
    frames (printed and asserted);
  - each run's lavapipe time is printed, not asserted.

Existing tests: R13's pins only.

**Settings.** `r.char.crowd_switch_frames` added, live (R10). `cargo run -p xtask --
check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowd_switch`, `crowd_fade`, `crowd_impostors`,
  `crowd_shadows`, `crowd_variants`, `ecs_tiers`, `ecs`, `crowds`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_switch --test crowd_fade`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry --test impostor` (unchanged)
- `cargo test -p euc_client --test crowd_frames --test population_tiers` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - every existing test passes, and the only edits to existing tests are R13's pins, each named
    in the PR;
  - `crowd_fade.rs`'s band tests pass unpinned;
  - the only settings change is R10's row, and no `Cargo.toml` changed;
  - no shader, `euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation`,
    `euc_population` or `euc_client` file changed;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- Distance is never timed: with `r.char.crowd_switch_frames` at any value, CHAR-28's band, and its
  hard switch at `r.char.crowd_fade_pct` 0, are unchanged.
- At 0, every decision is CHAR-28's.
- Bodies drawn in view never exceed `r.char.lod2_cap` on any frame. Incoming bodies wait; only a
  player or a lowered cap cuts an out-fade.
- The drawn share is `max(distance share, timed share)`, so the timer and the band compose with
  no jump.
- A switching member casts as its body, whole, until its body stops drawing.
- Players, new members, members entering or leaving the view, meshes with no impostor and slots
  over `DRAW_FADE_MAX_SLOT` switch at once.
- Nothing is allocated per member per frame in `decide`'s step 3.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD
selection; Crowds).
````

## Changes to existing WPs in the same PR

- **CHAR-31** is replaced by the full WP above. Its metadata row becomes
  `| P5 | S | CHAR-28, CHAR-29 | todo |`, then `doing`, then `review`, with a `Built` paragraph that
  says "Provisional on: CHAR-28 and CHAR-29 (`review`), and through them CHAR-07, CHAR-08 and
  CHAR-25 (`review`) and ANIM-11 (`review`); it sits on CHAR-26's code". The paragraph carries
  the measured numbers, the R14 person check (a `Person check:` bullet under `Still open:`) and
  R14's records.
- No other WP's text changes. CHAR-30, CHAR-32, CHAR-33 and CHAR-34 stay as CHAR-26 left them.

## Doc changes in the CHAR-31 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-31 replaced by the full WP (Depends on `CHAR-28, CHAR-29`; status `doing`, then `review` with `Built`). "Where the code stands": the bullet Step 8 gives. The settings line: "Settings: 12 keys, 6 live", with `r.char.crowd_switch_frames` named. The Level now row gains "crowd switch fade (CHAR-31)" |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: the new paragraph after CHAR-26's, with the measured numbers, the person check and R14's records. In the CHAR-28 paragraph, "until CHAR-31" becomes "until CHAR-31, below". LOD selection: Step 8's sentence appended to the CHAR-28 paragraph. "Still to do" as Step 8 says. Not the LOD table, "Risks and open questions", Design decisions, Human review required, the CVars line or the Definition of done boxes |
| `docs/game-engine/modules/rendering/character-rendering.settings.ron` | R10's row after `r.char.lod2_cap_margin_pct` |
| `progress.md` | Status row 19: append ", crowd switch fade: a crowd member the cap turns or whose tier makes it an impostor dissolves over `r.char.crowd_switch_frames` frames, and an incoming body waits as its impostor so the cap stays hard (CHAR-31, review)". In its last cell, "crowd cap fade (CHAR-31), " is removed. Section 19: a Done bullet saying the same, with the measured numbers (the share sequences, the most pixels lost a frame against the hard switch, the street's bodies-per-frame maximum). The P5 To do line drops "crowd fade at the cap and tier switches (CHAR-31), ". Matrix row 67 is unchanged |
| `docs/what-to-use.md` | In the "Hundreds of animated background people in a 3D world" row, after "(`r.char.lod2_cap_margin_pct`) (CHAR-28)", add: "; one the cap turns or whose tier makes it an impostor fades over `r.char.crowd_switch_frames` frames (CHAR-31)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D crowds |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Another crate must change.** The timed fade cannot be drawn without changing `euc_geometry`,
   `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation`, `euc_population` or `euc_client`.
   Examples:
   - a share group's opacity cannot be rewritten each decision;
   - the timer needs real frame time.

   Those are other modules' code, or R4's choice reopened.
2. **The screen door is not complementary.** Any frame of a timed switch shows a hole or an extra
   pixel against the twins. CHAR-28 measured 0, and the same share groups and entries are used.
   Report the frame and the share.
3. **Existing tests.** A test fails at `r.char.crowd_switch_frames` 0, or a test needs more than
   R13's one statement, or more than eight tests need a pin. Report the tests. Do not change their
   assertions, and do not change the default to 0 to make them pass.
4. **CHAR-28, CHAR-29 or CHAR-26 moves.** Their review changes `decide`, the share groups, the
   cap's order, `placed`, the tier path or the group keys. Or batch 3 is split so one of them
   leaves the stack. CHAR-31 is provisional on them.
5. **A cost wants a number.** The street seems to need bodies over the cap while they fade, a
   different default, a cap or margin change, or a time-based length. These are Human review
   required, or R14's records. Record it; do not change it.
6. **The 384 × 384 pixel bound misses.** If the twins differ by fewer than 24 pixels there, a
   larger view of up to 512 × 512 may be used, as CHAR-28 did. Say so, with the numbers. Do not
   loosen the bound.
7. **An Open question blocks.** A choice would settle the spec's open VAT question or animation's
   crowd clip question.
8. **Disk.** Free disk falls under about 3 GB before `xtask ci`. About 9 GB is free now. Run
   `cargo clean -p` on crates that are not needed, or report. Run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.

## Notes for the implementer

- **Order.** Do step 3 of `decide` in this order: timers, then the count of holding members, then
  admissions, then cuts. Do it after the cap's step 2 and before the groups are written. The
  groups then see the final drawn shares, and shadows follow with no change.
- **`decided` and `seen`.** Keep both on the member. The no-table and no-view path, and a
  refused group, clear `decided`. Most existing tests set their cap and tiers before their first
  real decision, so they are not timed. That is why R13 expects only a handful of pins.
- **Exact sequences.** At F 16 a switch is exactly 15 frames drawn as both forms. Assert the
  sequences exactly. They are the gate's "one share step".
- **The twins.** Reuse CHAR-28's `rig`, `twins`, `covered` and `holes_and_extras`. Copy them into
  `crowd_switch.rs`, since test files share no module here.
- **Commit and PR.** One commit, `CHAR-31 Crowd fade at the cap and tier switches`, sixth and last
  in stream A's batch 3, on top of a4963b2a (`stream-a-pr-batching-ruling.md`: at most six WPs a
  batch). The PR section's first lines say:
  - the WP is provisional on CHAR-28 and CHAR-29 (and CHAR-07, CHAR-08, CHAR-25 and ANIM-11),
    and sits on CHAR-26;
  - the R14 person check for VER-23, and its records for a person;
  - the tests pinned under R13, by name.
- **The board.** If the eucalyptus MCP server does not connect in the container, say so in the
  PR. The reviewer then updates the board.
