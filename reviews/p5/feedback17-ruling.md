# Engine feedback 17 ruling: crowd shadows, clip blends and looks (Decision Maker, delegated, 2026-12-23)

Stream A asked what batches 3 and 4 already give game feedback entry 17 ("The new crowd has no
shadows and little variety"), what to file and build now, and where it goes. Ollie is away, and the
standing instruction sends the decision here. Ollie also said future items can be done now, with
their prerequisites, and that feedback work must serve many games, not one. No Open section of any
doc is marked Decided by this ruling. The animation spec's question on who chooses a PhaseOnly clip
stays Open (R6).

**Verdict.**
- **Shadows:** partly covered. File and build **CHAR-37 Blob shadows under characters and crowd
  members** (P5, M) and **CHAR-38 A setting for crowd map shadows** (P5, S).
- **Blends:** covered by ANIM-27's `PhaseOnly::crossfade_to`. No ANIM WP is filed. `set_clip`
  stays a cut.
- **Looks:** covered by CHAR-26, CHAR-32, CHAR-33 and CHAR-35. No WP is filed. CHAR-34 stays
  `todo` behind CHAR-10.
- **Where:** CHAR-37 then CHAR-38 open a new **batch 5** on top of batch 4 (12cea0805). Batch 4 is
  not reopened.

Read for this ruling, at `local/batch4` 12cea0805 in /home/claude/wt-game16. Read only; no cargo
command was run, since a full gate is running there.
- **Feedback and rulings:** feedback-2.md entries 12, 16, 17 and 18;
  `reviews/p5/stream-a-pr-batching-ruling.md`, `reviews/p5/anim27-expansion-ruling.md` (R1 to R3,
  R16, R17).
- **Build specs:** character rendering ("Where the code stands", CHAR-10, CHAR-25 with its
  `Built` paragraph, CHAR-26, CHAR-30, CHAR-34); the renderer's REND-19.
- **Module specs:** character rendering's Implementation status paragraphs (CHAR-26, CHAR-32,
  CHAR-33); animation's ANIM-27 paragraph, Still to do and Open question; the decal paragraphs in
  materials (MAT-07).
- **Settings files:** `character-rendering.settings.ron`; `lighting-gi.settings.ron` (the
  `r.shadow.*` keys).
- **Code:** `euc_renderer` (`canvas/ink.rs` `soft_disc_rgba`, `graph.rs` `InsertionPoint`,
  `deferred.rs` G-buffer names); `euc_char_render` (`components.rs` `CrowdCharacter`, `feature.rs`
  settings reading, `Cargo.toml`); `engine/layers.ron`; `euc_math`'s Y-up convention.

## R1. What batches 3 and 4 already cover (for the reply to the game team)

Everything below is in review on stream A's stack (`local/batch4`) and not merged. PR 1144, which
the entry read, has none of it.

**"Cast no shadow": covered wherever shadow maps reach.**
- CHAR-25 draws crowd bodies depth-only into the renderer's shadow views and into lighting's sun
  cascades and lamp maps, using the same skinned positions as the G-buffer.
  - A crowd-only scene casts.
  - A pedestrian keeps its shadow through demotion.
  - Impostor groups cast as their members do.
- **Shadow maps are never off in the engine.** Every `r.shadow.method` choice runs shadow maps
  (`vsm`, `vsm_rt_sun` and `ray_traced` run as cascades today). The low tier is 2 cascades of
  1,024 texels out to 60 m. CHAR-25's tests also ran under the WebGPU limits profile
  (`EUC_RHI_WEB_PROFILE=1`). So in the engine, a low tier or a WebGPU build still gives crowd
  bodies real shadows from the sun and the shadowed lamps.
- **Gaps that remain:**
  1. **Past `r.shadow.distance_m`** (60, 100, 150 and 250 m from low to ultra), no sun shadow is
     drawn at all, crowd or not.
  2. **Impostors in `euc_client` games** (members past 80 m) do not cast into lighting's maps
     until CHAR-30, which is blocked on GEOM-33.
  3. **Without the sun** (shade, overcast, night, indoors), only the shadowed lamps cast: 1 at
     low and 2 at medium. Bodies elsewhere get only screen-space AO, so a horde can still look
     like it floats. This is the gap the game's soft round shadow fills, and the engine has
     nothing for it in 3D.
  4. **REND-19's soft disc is 2D-canvas only.** It is a canvas texture for ink layers and never
     reaches the 3D G-buffer.
  5. **There is no lever for cost.** CHAR-25 measured 79 ms against 73 ms a frame on lavapipe
     with 200 casting bodies. The real-GPU cost is a person check (VER-23). The only way to stop
     crowd casting is per member (`set_cast_shadow`).
- **The browser.** The game's browser build is its own WebGL2 renderer. Engine 3D in a browser
  needs WebGPU (entry 12), so nothing here reaches that build until the game moves onto the
  engine's 3D path.

**"Jump from one animation to the next": covered by ANIM-27.**
- `PhaseOnly::crossfade_to(clip, phase, time_s)` fades linearly from the playing clip to another.
- Every crowd form draws the blend:
  - bodies, and their shadows and lamp maps;
  - cut parts and skin parts;
  - the band and switch dissolves.
- `euc_client`'s glue carries it as `CrowdClipFade`.
- **`set_clip` still cuts, and nothing in the engine calls either.** The game swaps its
  `set_clip` calls for `crossfade_to` with a time of its choosing (ANIM-27 tested 0.25 s).
- **Known steps that remain**, all recorded by ANIM-27:
  - a promotion mid-fade drops the fade;
  - a change to a third clip mid-fade drops the oldest;
  - a demotion starts on the archetype's clip with no fade (ANIM-11);
  - the palette mix is at most 0.061 m from a pose blend.

**"One material each" and "a few looks for each body": covered.**
- CHAR-26: a variant table of up to 256 outfits and 256 rows of an outfit and a tint, picked by
  the agent's seed. The look is the same in every form and through promotion.
- CHAR-32: an outfit gives each mesh part its own material, with up to 8 parts, and can have its
  own impostor bake.
- CHAR-35: alpha-cut parts. CHAR-33: skin on the first part.
- Several body shapes are several crowd meshes. The game picks the mesh.
- **Limits to tell them:**
  - a row's tint multiplies every part, the skin part included, so colour variety should come
    from outfits (one material per colour), with tints kept near white;
  - impostors show the bake's roughness and metallic;
  - hair cards and face presets are CHAR-34, which waits for CHAR-10 Hair (XL, `todo`) and is not
    pulled forward: entry 17 does not need it.

## R2. File CHAR-37 and CHAR-38; nothing else

| ID | Title | Milestone | Size | Depends on | Status |
|---|---|---|---|---|---|
| CHAR-37 | Blob shadows under characters and crowd members | P5 | M | CHAR-07, CHAR-08, CHAR-25, REND-19, ANIM-27 (stack order) | todo |
| CHAR-38 | A setting for crowd map shadows | P5 | S | CHAR-25, CHAR-37 | todo |

Both are added to the character-rendering build spec after CHAR-36, in CHAR-37's first commit,
with full WP bodies from R3 and R4. Status moves to `doing` there and to `review` at each WP's
last commit. Neither needs a crate, a third-party dependency, a layer edge, a golden, a baseline
or a budget row. Both stay inside `euc_char_render`. They change only its own settings file, the
docs listed, and for CHAR-37 one guide page.

## R3. CHAR-37 Blob shadows under characters and crowd members (P5, M)

**Goal.** A crowd mesh, a character or a point a game names can carry a cheap soft round shadow: a
disc darkening the ground under it.
- It does not depend on lights or shadow maps, so it holds in shade, at night, past the shadow
  distance and for impostors.
- A pedestrian keeps its blob in every form: body, band, switch, impostor and promoted character.
- Overlapping blobs darken once, as REND-19's ink layers do in 2D.
- A frame with no blob draws exactly what it drew before.

**Design (binding).**
- **Where it draws.** Two passes in the character feature at `InsertionPoint::MaterialResolve`,
  after the G-buffer is complete and before lighting.
  - **`char.blob_mask`** draws one instanced box per blob: back faces, no depth test, into a
    render-size `R8Unorm` transient (`char.blob_mask`) with `BlendMode::Max`.
    - The fragment rebuilds the world position from `gbuffer.depth` and reads `gbuffer.normal`.
    - It writes the coverage `c = strength × disc × height × facing`.
    - Sky pixels (depth 0) write nothing.
  - **`char.blob_apply`** is one full-screen triangle. With `BlendMode::Multiply` it outputs
    `1 − mask` into `gbuffer.albedo`'s colour. Alpha, the material occlusion, is kept.
  - With no blob in a view, neither pass, the transient nor a bind group is added.
- **The coverage terms.** `d` is the horizontal distance from the blob's centre over `radius_m`.
  `h` is the height above the centre (world +Y).
  - `disc = 1 − smoothstep(0, 1, d)`: REND-19's `soft_disc_rgba` profile, computed and not
    sampled.
  - `height` falls linearly from 1 at `h = 0` to 0 at `h = −below_m` and at `h = +above_m`.
  - `facing = smoothstep(0.2, 0.5, n·up)`: the decals' `DEFAULT_ANGLE_FADE`. Walls and the sides
    of bodies are not darkened.
  - One Rust function, `blob_coverage`, is the CPU twin. The WGSL is written to match it and is
    tested against it.
- **The centre** is the model transform's translation of the member or character, which the
  engine's crowd and character meshes put at the feet. The rustdoc says so. An offset can be
  added later if a game needs one.
- **Darkening the base colour** dims direct and indirect light alike, so the blob reads under a
  sun too. A body that also casts into maps shows both: the blob under its feet and the real
  shadow along the sun. That is the game's choice per mesh, and CHAR-38 adds the switch.

**API (spelling may change to fit the code, not the meaning; say so in the PR).**

```rust
// euc_char_render::blob
#[derive(Clone, Copy, Debug, PartialEq, Reflect, Serialize, Deserialize)]
pub struct BlobShadow { pub radius_m: f32, pub strength: f32, pub below_m: f32, pub above_m: f32 }
impl BlobShadow {
    /// strength 0.6, below_m 0.5, above_m 0.25. Radius finite and > 0; strength in 0..=1;
    /// below/above finite and >= 0 (a bad value is refused by the setters with CharacterError).
    pub fn new(radius_m: f32) -> Self;
}
/// The CPU twin of the mask pass for one blob and one surface point.
pub fn blob_coverage(blob: &BlobShadow, centre: Vec3, point: Vec3, normal: Vec3) -> f32;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlobShadowStats { pub listed: u32, pub drawn: u32 }
pub const BLOB_MASK_PASS: &str = "char.blob_mask";
pub const BLOB_APPLY_PASS: &str = "char.blob_apply";

/// Blobs a game places under anything (props, vehicles, pickups). Generational ids.
#[derive(Clone)] pub struct BlobShadows(/* shared table */);
impl BlobShadows {
    pub fn add(&self, position: WorldPos, blob: BlobShadow) -> Result<BlobId, CharacterError>;
    pub fn set_position(&self, id: BlobId, position: WorldPos) -> Result<(), CharacterError>;
    pub fn set(&self, id: BlobId, blob: BlobShadow) -> Result<(), CharacterError>;
    pub fn remove(&self, id: BlobId) -> bool;
}

// Crowds: per crowd mesh; every member of the mesh, in every form it draws in this frame.
impl Crowds { pub fn set_blob_shadow(&self, mesh: CrowdMeshId, blob: Option<BlobShadow>) -> Result<(), CharacterError>;
              pub fn blob_shadow(&self, mesh: CrowdMeshId) -> Option<BlobShadow>; }
// Characters: per character.
impl Characters { pub fn set_blob_shadow(&self, id: CharacterId, blob: Option<BlobShadow>) -> Result<(), CharacterError>; }
// ECS: a character's own blob. A SkinnedCharacter with a CrowdCharacter and no CharacterBlobShadow
// takes its crowd mesh's blob, so a promoted pedestrian keeps its blob.
#[derive(Component, Clone, Copy, Debug, PartialEq, Reflect)]
pub struct CharacterBlobShadow(pub BlobShadow);
impl CharacterFeature { pub fn blob_shadows(&self) -> BlobShadows; pub fn blob_stats(&self) -> BlobShadowStats; }
```

- **No struct gains a field** where tests build it by literal. That covers `CrowdCharacter`,
  `CrowdFrame`, `CrowdStats` and `CrowdDesc` if it is built that way. The blob lives on the mesh,
  on the component and on the handles.
- A character faded with `Characters::set_fade` multiplies its blob's strength by its opacity.

**Which blobs draw, per view, culled on the CPU.**
- Every crowd member that draws in any form this frame, if its mesh has a blob. The blob is
  culled by its own box, not the body's, so a body out of view whose blob is in view still draws
  it.
- Every character with a blob, every `BlobShadows` entry, and nothing with a NaN or infinite
  position.
- Strength is multiplied by `1 − smoothstep(0.9·D, D, distance to the camera)`, where `D` is
  `r.char.blob_shadow_distance_m`. Nothing past `D` is listed.
- Records are 32 bytes (centre relative to the view origin, radius, strength, below, above, one
  pad). Kept buffers are reused, and nothing is allocated per blob per frame in steady state.
- Views: those in which the crowd's G-buffer pass draws. Shadow views get none.

**Settings** (in `character-rendering.settings.ron`, section "Crowds", both `live: true`, read
where `r.char.crowd_switch_frames` is read in `feature.rs`):
- `r.char.blob_shadows`: Toggle, default true, `cost: [Gpu]`, `player: Machine`. Off lists no
  blob, so no pass is added. The help says blobs only draw under what a game gave one.
- `r.char.blob_shadow_distance_m`: Int 10..=500, default 100, unit "m", `cost: [Gpu]`. The
  comment says the spec gives no value; 100 m is the medium sun shadow distance.
- **No tier values.** The spec ties no character setting to tiers. Tying either to a tier is a
  person's call (R7).

**Tests** (generated data only: CHAR-07's bar, CHAR-08's tube, a grey floor and wall; GPU tests
return early with no adapter).
- **Unit** (`src/blob.rs`):
  - `blob_coverage_matches_the_soft_disc`: within 1/255 of `soft_disc_rgba` × strength at the
    texel-centre distances;
  - `blob_coverage_fades_with_height_and_facing`;
  - `blobs_are_culled_by_view_and_distance` (the fade band, past `D`, NaN dropped);
  - `blob_records_pack_relative_to_the_origin`;
  - `blob_shadow_new_refuses_bad_values`.
- **GPU** (`tests/blob_shadows.rs`; captures `gbuffer.albedo` and the mask):
  - `a_blob_darkens_the_floor_under_a_member`: every floor pixel is `before × (1 − c)` within
    1/255 of the twin, and pixels outside the radius are bit-identical.
  - `overlapping_blobs_darken_once`: the overlap is `1 − max`, not a product.
  - `walls_and_ground_out_of_reach_are_untouched`.
  - `no_blob_adds_no_pass_and_changes_no_byte`. With no blob, and separately with the setting
    off: the pass list has no `char.blob_*`, and G-buffer bytes equal a run without blobs.
  - `every_crowd_form_has_its_blob`. Body, band (CHAR-28), switch (CHAR-31), impostor, and a body
    culled from view whose blob is in view: mask at the centre pixel equals strength within
    1/255.
  - `a_pedestrian_keeps_its_blob_through_promotion`. CHAR-25's ECS rig, promoted and demoted
    every 3 frames over 18 frames: the mask at the centre is the same on every frame.
  - `characters_and_game_blobs_draw`: covers `CharacterBlobShadow`, `Characters::set_blob_shadow`
    and `BlobShadows::add`, `set_position` and `remove`, and checks that `set_fade(0.5)` halves
    the coverage.
  - `the_distance_setting_fades_and_culls`.
  - `blobs_change_no_form_on_a_p5_street`. 1,000 members, cap 200, 640 × 360: forms,
    `impostor_stats`, `CrowdStats` and `batches()` are equal with and without blobs, and
    `blob_stats` counts them. Lavapipe frame times are printed, not asserted.

**Done when.**
- `cargo test -p euc_char_render` (all existing tests unchanged)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test blob_shadows --test crowds`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_client --test crowd_frames` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- the batch's `cargo run -p xtask -- ci`.

No existing test expectation changes. `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_geometry`,
`euc_materials`, `euc_animation` and `euc_client` are untouched.

**Docs.**
- **Module spec:**
  - a "Blob shadows" subsection under How it works: Crowds, with the design above;
  - Implementation status "Built, in review (blob shadows, CHAR-37)", with measured numbers;
  - Still to do: tier values for the blob settings (R7).
- **Build spec:** the WP's `Built`, "Where the code stands", Level now, and the settings count.
- **Also:**
  - `progress.md` row 19;
  - `docs/what-to-use.md`: a "soft round shadow under a character or object" row;
  - **a new guide page `docs/guide/crowds.md`**, "Draw a crowd", with a row in
    `docs/guide/README.md`. It covers meshes and atlases, looks (variant tables, outfits per
    part, tint near white), shadows (maps, blobs, CHAR-38's setting once it lands) and clip
    changes (`crossfade_to` instead of `set_clip`, with the steps R1 lists). It says what is not
    built yet.

The make-a-game skill points at the guide and needs no change.

**Review.**
- Blob passes exist only with a blob.
- The mask is max-composited.
- The twin and the WGSL agree.
- No change to any crowd form, list or stat.
- Nothing is allocated per blob per frame in steady state.

**Person checks (VER-23).** On a real GPU:
- a horde under overcast light reads as grounded;
- the blob under a body that also casts a sun shadow does not look doubled;
- the cost of 400 blobs on the web profile against CHAR-25's map cost.

## R4. CHAR-38 A setting for crowd map shadows (P5, S)

**Goal.** One switch drops crowd bodies and crowd impostors out of every shadow view and map, for
low tiers, phones and the web, without game code. Paired with a blob (CHAR-37), the horde still
reads as grounded.

**Scope.**
- **The setting.** `r.char.crowd_cast_shadows`: Toggle, default true, section "Crowds",
  `cost: [Gpu]`, `player: Machine`, `live: true`, no tier values. Its help says to give the crowd
  mesh a blob when it is off.
- **The effective cast.** A member casts when its own `cast_shadow` is set and the setting is on.
  `Crowds::cast_shadow(id)` still returns the member's own flag.
  - Off: `shadow_stats().casting` is 0, `char.crowd_shadow` is not added, the map hook's crowd
    runs are empty, and every member's impostor group carries `CROWD_GROUP_NO_SHADOW`.
  - Changing the setting re-keys the groups once, as `set_cast_shadow` does.
- **Promoted pedestrians are characters and still cast** (CHAR-21). The setting is about crowd
  forms only, and the rustdoc says so.

**Tests** (in `tests/crowd_shadows.rs`):
- `the_crowd_cast_setting_turns_crowd_shadows_off_and_back`:
  - off gives an empty shadow view, an empty cascade and no-shadow groups;
  - on gives CHAR-25's groups, keys and cascade coverage exactly;
  - a member set false stays false with the setting on;
  - a blob still draws with it off.
- the web-profile run of the same file.

**Done when.** As CHAR-37, with `check-settings`. No existing expectation changes.

**Docs.**
- Module spec: Implementation status and "Settings".
- Build spec: `Built` and the settings count.
- `progress.md` row 19.
- The guide page's shadows section.

## R5. Why the other candidates are not filed

- **(a) A blob through materials' decals and `euc_client` glue was weighed and not taken.**
  - It needs a `euc_client` per-frame bridge from crowd members to decal records, and a blob
    decal material in every game.
  - It adds decals that darken twice where they overlap.
  - `euc_char_render` cannot reach `euc_materials` without a new peer edge.
  - CHAR-37 stays in one crate and gives props a blob too, through `BlobShadows`.
- **(b) Clip fades by default: not filed.**
  - Making `set_clip` fade reverses ANIM-27's R3 ("a cut is a cut"). It would also make the
    engine apply a fade time by itself, which is the policy ANIM-27's R2 kept out until the Open
    question is decided.
  - A settings-driven time would be one number for every clip pair of every game. The right time
    belongs to the pair, so it is game data, or the archetype data that the spec's current lean
    points at.
  - A helper that read such a setting would add nothing over `crossfade_to(clip, phase, t)`.
  - The game's fix is one call. CHAR-37's guide page documents it.
- **(c) More looks: not filed.**
  - CHAR-26, CHAR-32, CHAR-33 and CHAR-35 give per-part outfits, tints and skin.
  - Per-part tints were weighed and not taken. Impostor groups carry one tint, so a per-part
    tint would break CHAR-26's rule that a pedestrian never shows another look at the 80 m
    switch, unless the bakes change too.
  - A game that needs per-part tints records it in its `engine-improvements.md`.
  - CHAR-34 needs CHAR-10 (XL) and is not what entry 17 asks for.

## R6. The Open question is not touched

- Nothing in CHAR-37 or CHAR-38 chooses, calls or times a crowd clip.
- Animation docs are not edited by either WP.
- The guide page says that who changes a crowd clip is the game's call today, and that the
  animation spec holds the question open.

## R7. Batching and order

- **Batch 5, on top of batch 4's head 12cea0805:** CHAR-37 first, then CHAR-38. One commit
  each, titled `<ID> <title>`.
- **Batch 4 is not reopened.** It holds four WPs, but its gate is running now, and adding commits
  would need a second full run.
  - If batch 4 needs a fix, it takes a follow-up commit under the batching ruling's condition 5,
    with the WP it fixes.
  - Batch 5 is rebased onto that fix.
- **Build in a new worktree.** Use a new worktree from 12cea0805, never /home/claude/wt-game16,
  while its gate runs.
- **What else goes in batch 5.** Up to four more WPs may join, in stream A's existing order
  (DEST-02 first once DEST-01 passes review). One full `xtask ci` on batch 5's head is the gate,
  and the PR body cites the batching ruling and this one.
- **Recorded for a person, not decided:**
  - whether `r.char.crowd_cast_shadows` should be false and blobs on at the low tier or the web
    profile;
  - whether a blob's default strength (0.6) and the 100 m distance suit real content.

## R8. Stop conditions

Stop and ask here, rather than guess, in any of these cases.
- **The renderer's graph.** It will not let a feature modify `gbuffer.albedo` at
  `MaterialResolve` after the material resolve. Do not move the pass into lighting or the
  renderer.
- **Blend modes.** `BlendMode::Max` or `Multiply` is refused for `R8Unorm` or for the albedo
  format under the web profile.
- **Bytes.** Any existing test's expectation, golden or G-buffer byte must change in a frame with
  no blob.
- **Disk.** Free space on `/` falls below 5 GB (11 GB at this ruling).
- **Batch 4.** Batch 4's gate fails in a way that moves `prepare` or the crowd lists.

## R9. Reply to the game team (entry 17)

> Engine update, not merged yet (stream A, batches 3 and 4, in review):
> - **Shadows.** Crowd bodies now cast real shadows into the sun's and lamps' shadow maps on every
>   quality level, the WebGPU limits included. On the low level, sun shadows reach 60 m. Past
>   that, in shade and away from shadowed lamps, they still cast nothing. A soft round shadow
>   under each body is being built now as CHAR-37: per crowd mesh, per character, or anywhere
>   you place one. CHAR-38 adds a setting that turns crowd shadow-map casting off for cheap
>   builds.
> - **Blends.** Call `PhaseOnly::crossfade_to(clip, phase, seconds)` where you call `set_clip`
>   today (about 0.25 s). Every crowd form, its shadows included, draws the blend. `set_clip`
>   still cuts.
> - **Looks.** A crowd mesh takes a variant table: outfits with a material per part, plus a tint,
>   picked from each agent's seed. A pedestrian keeps its look in every form. The tint colours
>   every part, skin included, so get colour variety from outfits. Hair and face presets come
>   later (CHAR-34).
> - **Browser.** None of this reaches your WebGL2 build; the engine's 3D needs WebGPU (entry 12).
