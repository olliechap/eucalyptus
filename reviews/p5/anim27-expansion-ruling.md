# ANIM-27 expansion ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked for the ANIM-27 outline, **Crowd clip crossfades**, to be expanded
into a full WP that one agent can finish and test in this container. If that cannot be done
honestly here, the ruling must say what to do instead. The container has lavapipe and no GPU, a
few CPU cores, no network for new crates, no subagents and no person to ask for weeks. Ollie is
away, and the standing instruction sends this decision here. Nothing in this ruling marks an Open
section Decided (R18).

**Verdict: ANIM-27 is buildable and testable here, as one M across three crates
(`euc_animation`, `euc_char_render`, `euc_client`), and it changes no WGSL.** It goes fourth in
stream A's batch 4, on top of CHAR-33 (49346287), which is four of at most six WPs. DEST-01 is
still at `review`, so the order that `reviews/p5/char33-expansion-ruling.md` set stands: ANIM-27
is next. DEST-02 comes back in front as soon as DEST-01 passes review.

The outline assumed the crossfade would be drawn in `vs_crowd`, and CHAR-33's R16 therefore left
this ruling a choice: change `vs_crowd` and its three pinned copies, or fold them into one function
at the cost of a re-cook. **This ruling takes neither. The crossfade is blended on the CPU, once a
frame per fading body, into palette rows its atlas keeps for that purpose, and `vs_crowd` reads
them as a one-frame clip** (R6). No shader text, pipeline, bind group layout or list layout
changes. The four copies, the depth stages and both pin tests stay byte for byte, and frames with
no fade are CHAR-33's bit for bit by construction (R12). Shadows, maps, cut parts, skin parts and
the CHAR-28 and CHAR-31 dissolves all draw the blend with no code of their own, because they all
read the same eight words.

The Open question on who changes a crowd character's clip is not touched. ANIM-27 builds the
mechanism (`PhaseOnly::crossfade_to`) and nothing in the engine calls it (R2).

I read the following at the worktree's head, 49346287 (`local/anim-11`). No cargo command was run
for this ruling.

Docs:
- AGENTS.md;
- `reviews/p5/char33-expansion-ruling.md` and `reviews/p5/char35-expansion-ruling.md` (the models
  for this ruling; CHAR-33's R7, R11, R14 and R16);
- `reviews/p5/anim11-ruling.md` (R2, which filed ANIM-27; R4 and R5, promotion and demotion; the
  ANIM-27 outline);
- `reviews/p5/anim10-crossfade-weights-ruling.md` (linear crossfades, and the per-tick bound with
  its Δw term);
- `reviews/p5/next-wp-after-char31-ruling.md` (the order, and the ANIM-27 notes);
- `reviews/p5/stream-a-pr-batching-ruling.md`;
- the animation build spec: "Where the code stands", ANIM-11 as built, the ANIM-27 outline;
- the animation module spec: Implementation status (ANIM-07, ANIM-11, Still to do), What to build
  17, Crowds, Public API sketch, Data formats (the clip key, the CVars), Integration points,
  Performance budgets, Invariants (rule 7), Risks and open questions (the PhaseOnly clip question
  and its lean), Design decisions (ANIM-D5);
- the character-rendering build spec: "Where the code stands" and Level now; the `Built`
  paragraphs of CHAR-07, CHAR-28, CHAR-31, CHAR-32, CHAR-33 and CHAR-35 as the module spec
  carries them;
- the character-rendering module spec: Implementation status (CHAR-07, CHAR-25, CHAR-28, CHAR-31,
  CHAR-32, CHAR-33, CHAR-35, Still to do), How it works: Crowds, Performance budgets (the
  "Animation textures resident" row), Risks and open questions (the vertex animation texture
  question);
- `progress.md` (rows 19 and 27, sections 19 and 27), `docs/what-to-use.md` (the crowd row);
- `docs/guide/` and `.claude/skills/make-a-game/` (neither mentions crowds or `PhaseOnly`).

Code:
- `euc_animation`:
  - `src/lod.rs`: `PhaseOnly` (fields, `new`, `set_clip`, `advance`, `clip_key`, `drawn_phase`,
    `sample_pose`), `crowd_clip_key`, `advance_phase_only`;
  - `src/crowd.rs` (all of it: `CrowdAnim`, `CrowdStep::run`, `promote`, `demote`, the queries);
  - `src/ecs.rs` (`AnimStats`);
  - `src/pose.rs` (`Pose::blend_toward`), `src/fixture.rs` (`biped`, `biped_cycle`);
  - `Cargo.toml` (the `harness = false` test entries);
  - `tests/crowd.rs` (its helpers, `crowd_hash`, `crossing`, the determinism test,
    `drawn_phase_runs_between_ticks_and_wraps`), `tests/crowd_alloc.rs`;
- `euc_char_render`:
  - `src/anim_texture.rs` (all of it: the row layout, `MAX_ANIMTEX_DIM`, `clip_rows`,
    `sample_rows`, `mix`, `frame_pick`, `SNAP_ULPS`, the `.manimtex` format);
  - `src/crowd.rs`: `CROWD_WORDS`, `CROWD_SKIN_WGSL` (`crowd_pick`, `crowd_row`), `VS_CROWD_WGSL`,
    `CROWD_CUT_WGSL`, `CROWD_SKIN_MODEL_WGSL`, `CROWD_SKIN_MODEL_CUT_WGSL` and their builders,
    `CrowdStats`, `CrowdRenderBatch`, `BatchDraw`, `AtlasEntry`, `MeshEntry`, `Member`,
    `Crowds::add_atlas`, `set_frame`, `member_sphere`, `word_phase`, `entry_words`, `push_entry`,
    `crowd_posed_mesh`, and the unit tests `crowd_cut_vertex_is_vs_crowd_but_its_cutoff` and
    `crowd_skin_model_vertex_is_vs_crowd_but_its_curvature`;
  - `src/feature.rs`: `ExtractedCrowd`, `sync_crowds`, `extract` (the crowd query), `prepare` (the
    crowd block: `char.crowd_words`, `char.crowd_cuts`, `CrowdMapFrame`, `char.crowd_curvature`),
    `register` (the eight crowd pipelines);
  - `src/casters.rs` (`CrowdMapMember`, the map members' words);
  - `src/components.rs` (`CrowdCharacter`, `CrowdFrame`);
  - `tests/crowds.rs` (rig, `add_bar`, `atlas`, `compare`, `twin_captures`, `assert_twins`,
    `motion_vectors_follow_the_phase_and_snaps_have_none`, `clip_spheres_hold_every_frame`),
    `tests/crowd_shadows.rs` (`crowd_bodies_cast_into_shadow_views`,
    `crowd_bodies_cast_like_their_character_twin`, `a_crowd_only_scene_casts_and_out_of_view_members_too`);
  - every place that builds `CrowdFrame` or `CrowdStats` by struct literal (tests in `crowds.rs`,
    `crowd_variants.rs`, `ecs.rs`, `ecs_tiers.rs`, `crowd_shadows.rs`, `crowd_parts.rs`,
    `crowd_cut_parts.rs`, `crowd_skin.rs`, `crowd_switch.rs`, `feature.rs`'s unit tests, and
    `euc_client`'s `crowd_frames.rs` and `population_tiers.rs`);
- `euc_client`: `src/crowd_frames.rs` (all of it), `tests/crowd_frames.rs` (its helpers
  `skeleton`, `cycle`, `flat`, `reference`, `worst_translation`, the `BETWEEN_FRAMES_M` pattern),
  `Cargo.toml` (the `[[test]]` entries with `required-features = ["world"]`);
- `euc_rhi`: `Device::write_texture` (a region with an origin; it checks the region and repacks
  rows), `create_texture_with_levels` (adds `COPY_DST`).

Disk at the time of this ruling: `df` showed 4.2 GB free on `/` (not the 7 to 9 GB the request
expected), and the debug test binaries of these crates are about 50 MB each. Stop condition 9
applies with less margin than CHAR-33 had.

## What the code has, and the gaps that shape the ruling

1. **`PhaseOnly` holds one clip and cuts.** `set_clip` replaces the clip, sets the phase and
   zeroes the drawn step, so the drawn phase does not interpolate across the change. Its clip,
   key and step are private, so a new private field breaks no struct literal. It is not
   `Reflect`, not `PartialEq`, and not registered for replication.
2. **The crowd step owns promotion and demotion.** `promote` removes the `PhaseOnly` and seeks
   `CrowdAnim`'s node to the PhaseOnly phase, whatever clip the PhaseOnly plays: the graph never
   knew the clip `set_clip` put there. `demote` inserts `CrowdAnim::phase_only(phase)`, a fresh
   PhaseOnly on the archetype's clip. So "a demotion starts no fade" already holds by
   construction, and a promotion during a fade must say what happens to the fade.
3. **`AnimStats` is never built by struct literal.** Tests read it through a `stats(world)`
   helper. It can gain fields, as ANIM-10 gave it four.
4. **`CrowdFrame` cannot gain a field.** Twelve places, eleven of them existing tests in two
   crates, build it by struct literal. `CrowdStats` is built by literal in `tests/crowds.rs`, so
   it cannot gain one either. `CrowdRenderBatch` and `ExtractedCrowd` are not built by literal
   outside their own code.
5. **The crowd list has no free word.** A member's eight words are the entry, the clip's first
   row, frames and phase, last frame's three, and the model word (CHAR-33 used the eighth). A
   second clip and its weight, with last frame's for the motion vector, would need eight more.
6. **`vs_crowd` reads a clip as `(first_row, frames, phase)` and mixes two rows.** With frames 1
   and phase 0, `crowd_pick` gives `a = b = first_row` and `t = 0`, so the row it uses is the
   texel itself (`ra + (ra − ra) × 0`). So any palette written into an atlas row is drawn exactly
   as written, by every crowd vertex stage, with no shader change. Every crowd path reads the
   rows through the entry's words: the G-buffer stages, both depth stages, the cut and skin
   stages, the shadow lists and the map members (`CrowdMapMember::words` is the G-buffer entry).
7. **The atlas texture is made once, exact size, with `COPY_DST`.** `add_atlas` creates
   `char.crowd_atlas` at `atlas.extent()` through `create_texture_with_levels`, which adds
   `COPY_DST`. `Device::write_texture` takes a region with an origin. Rows are `joints × 3`
   `Rgba32Float` texels. The texture's height is bounded by `MAX_ANIMTEX_DIM` (8,192, WebGPU's
   default).
8. **The palette is linear in the rows.** Skinning is `Σ wᵢ Mᵢ p`, so a mix of two palettes skins
   every vertex to the mix of the two skinned positions. That is how the atlas already
   interpolates between frames (CHAR-07: at most 19.3 mm from animation's pose between frames on
   the biped fixture). A graph crossfade blends local poses with nlerp instead, so a palette mix
   cuts the corner of a large turn. That difference must be measured and recorded, not hidden.
9. **Culling uses one sphere per clip.** `member_sphere` picks the clip's sphere. A blended vertex
   lies between its two clip positions, so it is inside the sphere that holds both clips'
   spheres, but not always inside either one.
10. **The client glue writes one component a frame.** `write_crowd_frames` keeps a `CrowdFrame` on
    every `CrowdCharacter` entity exactly while it has a `PhaseOnly`. New `euc_client` test files
    need a `[[test]]` entry with `required-features = ["world"]`; `euc_char_render` and
    `euc_animation` test files (other than `harness = false` ones) are found without one.
11. **Crowd bodies are mostly far.** A crowd character has a graph within 80 m, so its crowd body
    draws past about 80 m, or at any distance when a game pins it `PhaseOnly` (population's
    Minimal tier). The LOD2 cap bounds the bodies drawn to 200 at P5. Fades are short (a quarter
    second in the tests), so few bodies fade at once.

## Rulings

**R1. Scope.** ANIM-27 builds:
- **In `euc_animation`:** a crossfade on `PhaseOnly` (R3, R4): the outgoing clip, its phase, its
  rate and a weight falling linearly from 1 to 0 over a time, advanced in every phase advance (the
  crowd step and `advance_phase_only`), with `drawn_fade(alpha)` beside `drawn_phase(alpha)`.
  The crowd step counts fades, drops one on promotion and starts none on demotion (R5).
- **In `euc_char_render`:** a fading crowd body draws the mix of its two clips' palettes, blended
  on the CPU into rows its atlas reserves (R6 to R9), for every path that draws or casts it. The
  ECS takes the outgoing clip from a new component, `CrowdClipFade`, and the handle from
  `Crowds::set_fade_from` (R10, R11).
- **In `euc_client`:** `write_crowd_frames` keeps a `CrowdClipFade` on a crowd entity exactly
  while its `PhaseOnly` fades (R11).

**One WP, not an ANIM WP and a filed CHAR WP.** The outline said the CHAR change was "to file with
it". It is folded in instead, because:
- neither half is visible or testable without the other: a fade the draw ignores still pops, and
  a draw blend nothing feeds is dead code;
- the render half changes no WGSL, pipeline or layout (R6), so it is small;
- one commit keeps batch 4 at four WPs.

The character-rendering docs record it as ANIM-27's (doc list below). No CHAR WP is filed.

**R2. The Open question on who changes a crowd clip: not touched, and how that is kept.** The
spec asks whether population (by activity) or a tiny graph chooses a PhaseOnly clip. ANIM-27 adds
a way to change it smoothly. It adds no one who changes it:
- `crossfade_to` takes the clip from its caller, as `set_clip` does. Nothing in the engine calls
  either: no system, no hook, no population code, no default.
- `CrowdAnim` gains nothing: no clip list, no idle or walk clip, no fade time.
- No setting is added. A default fade time that the engine applied by itself would be a policy.
- Promotion does not choose the graph's state from the PhaseOnly's clip (R5). That would be the
  "tiny graph" side of the question.
- The question's text, its lean, ANIM-D5 and Invariant 7 are not edited. Docs say "who calls it
  is the spec's Open question" wherever they name `crossfade_to`.
- Tests call `crossfade_to` directly, from test code.

**R3. The crossfade on `PhaseOnly`.**
- **State.** A private `Option` field holds the fade inline (no `Box`): the outgoing clip's
  `Arc<AnimClip>` and key, its phase, its rate, its last phase step, the elapsed time, the fade
  time, the weight and the weight's last step. No allocation is made by `crossfade_to` (an `Arc`
  clone) or by `advance`.
- **`crossfade_to(clip, phase, time_s)`**, with `time_s` finite and above 0:
  - the clip it plays becomes the outgoing clip, with its phase, its rate (`self.rate` at the
    call) and its last phase step, so the outgoing's drawn phase at any alpha is exactly what
    `drawn_phase(alpha)` gave before the call;
  - `clip` becomes the clip it plays, from `phase`, at `self.rate`, with its drawn step 0 (as
    `set_clip`);
  - the weight is 1 and its last step 0, so the drawn weight is 1 at every alpha until the next
    advance.
- **A `time_s` that is 0, negative, NaN or infinite cuts**: the call does exactly what
  `set_clip(clip, phase)` does, and clears any fade.
- **`advance(dt)`**, after the incoming phase advances as now:
  - if the fade's weight was already 0, the fade is removed;
  - otherwise the outgoing phase advances by `dt × its rate / its duration`, wrapped, exactly as
    a PhaseOnly playing that clip at that rate would; the elapsed time grows by `dt`; the weight
    becomes `max(0, 1 − elapsed / time_s)`; the weight's step is the old weight less the new.
  - So the weight is linear in time, as graph and matcher crossfades are
    (`anim10-crossfade-weights-ruling.md`), it is 0 on the tick the time runs out, and the fade
    is removed on the tick after. The frames between those two ticks draw it falling to 0.
- **`rate` after the call** is the incoming's only. A game that changes `rate` with the clip does
  not speed up the outgoing.
- **`set_clip` clears a fade.** A cut is a cut.
- **The skeleton is not checked**, as `set_clip` does not check it. The rustdoc says the clip
  must be on the same skeleton.
- **`sample_pose` stays the incoming clip only.** No blended CPU sampler is added to animation:
  what the GPU draws is a palette mix, defined in `euc_char_render` (R6), and a pose-space blend
  in animation would be a second, different reference.

**R4. Drawn values and the cases in between.**
- **`drawn_fade(alpha)`** returns `None` with no fade, and otherwise `DrawnClipFade { clip_key,
  phase, weight }`:
  - `phase` is the outgoing's phase less its last step × (1 − alpha), wrapped, as `drawn_phase`;
  - `weight` is the weight plus its last step × (1 − alpha).
  - Alpha is clamped to 0..=1, as `drawn_phase` clamps it.
- **A crossfade back to the outgoing clip** (same key) while a fade runs reverses it: the two
  swap with their phases, rates and steps, and the weight becomes `1 − weight` with the elapsed
  time set to match (`elapsed = time_s × (1 − new weight)`, where `time_s` is the new call's).
  The `phase` argument is ignored in this case, so the drawn blend does not jump. The rustdoc
  says so.
- **A crossfade to a third clip** while a fade runs drops the old outgoing clip. The clip it
  plays becomes the outgoing at weight 1, as from no fade. The frame that drops it shows a step of
  the old outgoing's drawn weight. This is recorded (R17), not smoothed: two outgoing clips would
  need a third set of rows.
- **A crossfade to the clip it already plays** is allowed: it fades from the clip at its phase to
  the same clip at `phase`.
- `fade_clip()` returns the outgoing clip, and `fade_weight()` the weight after the last advance
  (0 with no fade).

**R5. The crowd step.**
- **Phases fade with no new code path.** The crowd step and `advance_phase_only` call `advance`,
  which now advances the fade. The ANIM-07 form (a `PhaseOnly` with no `CrowdAnim`) fades too.
- **Demotion starts no fade.** `demote` inserts `CrowdAnim::phase_only(phase)`, which has none.
  This is tested, not changed.
- **Promotion drops the fade.** A character promoted while its PhaseOnly fades gets its graph as
  ANIM-11 builds it, from the incoming phase, and the fade goes with the `PhaseOnly`. The promotion
  is neither deferred nor reordered, so ANIM-11's cap, order and timing are unchanged. The pose
  can step by the outgoing's remaining weight on that tick. ANIM-11's promotion already ignores
  the PhaseOnly's clip, so this adds no new kind of pop, and it can only happen in the tick a
  fading body crosses 80 m. It is counted and recorded (R17).
- **Two new `AnimStats` fields:**
  - `crowd_fading`: PhaseOnly characters (with or without `CrowdAnim`) that have a fade after this
    tick's advance;
  - `crowd_fades_dropped`: crowd characters promoted this tick while their PhaseOnly faded.
- `lods`, promotions, demotions, deferrals and waits are counted as now.

**R6. How the draw blends: palette rows on the CPU, read as a one-frame clip.**
- **The blend.** For a fading member, once a frame, `prepare` computes its palette as
  `mix(from, to, 1 − weight)` per float, where:
  - `to` is `AnimTexture::sample_rows(clip, phase)` of its `CrowdFrame`'s clip;
  - `from` is `sample_rows(from_clip, from_phase)` of the outgoing clip;
  - `mix` is the crate's `mix` (`a + (b − a) × t`, the shader's order).

  At weight 1 the result is `from` exactly, so the first frame of a fade draws the outgoing clip's
  palette (no pop at the start).
- **The rows.** The member's palette is written into one of its atlas's reserved rows (R7), and
  the member's entry names it as its clip: first row = that row, frames 1, phase 0.0. Every vertex
  stage then reads that row exactly (gap 6).
- **One function.** `AnimTexture::sample_clip_fade` does the blend, so the unit test, the GPU twin
  and `prepare` use the same code.
- **What this replaces, and why:**
  - *Changing `vs_crowd` and its three copies, and both depth stages,* to read a second clip and
    a weight. It needs eight more words a member (every crowd list doubles), changes all eight
    crowd pipelines (a re-cook), and doubles the texel fetches of a fading body. Frames without a
    fade would stay bit-identical only if the compiler kept the old arithmetic, which nothing
    guarantees: fusing a multiply and an add depends on the shape of the code around it.
  - *Folding the four stages into one function.* The same costs, plus edits to both existing pin
    tests, which slice `vs_crowd`'s body by its text.
  - *New fade pipelines beside the old ones.* Eight more pipelines (four G-buffer, four depth)
    and a second entry stride.
  - *The chosen way* changes no shader, pipeline, layout or list. It costs, for each fading body
    a frame, two `sample_rows` and a mix (about 36 multiply-adds a joint), and one texture write
    a frame per atlas with a fading body. Its reserve costs memory (R7).
- **The blend is a palette mix, not a pose blend.** A turn between the two clips is cut across,
  as the atlas already cuts between frames. The difference is measured against animation's
  pose-space blend and recorded (R14, R17), with a stop condition if it is large (stop 10).

**R7. The reserve: 64 rows an atlas, in two halves.**
- **New constant `CROWD_CLIP_FADE_ROWS = 32`** in `crowd.rs`: the fading bodies one atlas blends
  in a frame. It is a fixed capacity of the texture, made when the atlas is added, so it is a
  constant and not a setting (as `MAX_CROWD_PARTS` and `CROWD_CUT_RECORD` are). Its rustdoc
  gives the reason for 32: with the P5 LOD2 cap of 200 bodies, and quarter-second fades every
  few seconds, a handful fade at once.
- **`add_atlas` makes the texture taller.** It reserves `2 × CROWD_CLIP_FADE_ROWS` rows below
  the atlas's own rows, or as many as fit under `MAX_ANIMTEX_DIM` (rounded down to an even
  count). It fills them with identity rows, so a stray read draws the bind pose.
  - Each half holds `reserved / 2` rows.
  - An atlas of 8,192 rows reserves none, and all its fades are over the rows (R8).
- **Double-buffered.** `prepare` alternates halves frame by frame, so last frame's blended rows
  are still in the texture for this frame's motion vectors (R9). A frame's write lands before its
  submit, and the half it overwrites was last read two frames before.
- **The write.** After `CrowdState::prepare`, the feature's `prepare` writes each atlas's used
  rows of this frame's half with one `Device::write_texture` (origin at the half's first used
  row). With no fading body, nothing is written.
- **Nothing else about the atlas changes.** `AnimTexture`, `.manimtex` v1, `extent()`,
  `resident_bytes()`, `CrowdStats::atlas_bytes` and the impostor bakes are unchanged. The reserve
  is reported in the new stats (R10). It counts against the module's "Animation textures
  resident" row (≤ 32 MB), which is recorded (R17).

**R8. Which members blend.**
- **A member blends** when it has a fade (`set_fade_from`) with a weight above 0, both its clip and
  its outgoing clip are in its mesh's atlas, and it has an entry in this frame's G-buffer list, a
  shadow list or the map members (CHAR-25).
- **One row a member a frame.** Rows are given in (mesh, id) order, one per member however many
  lists it is in, up to the half's size. The blend is computed once a member.
  - If the code's order makes a pass before the lists impossible, give rows to every fading member
    whose form draws a body, culled or not, in id order, and say so in the PR.
- **Over the rows:** a member that finds its atlas's half full draws its `CrowdFrame`'s clip, as
  it would with no fade, and counts in `over_rows`.
- **Unbaked:** a member whose clip or outgoing clip is not in its atlas draws its `CrowdFrame`'s
  clip (as now, the bind pose for an unbaked one, counted in `CrowdStats::unbaked` as now) and
  counts in the new stats' `unbaked`.
- **Weight:** NaN or at most 0 is no fade; above 1 is 1.
- **The culling sphere.** A blending member is culled, in views, shadow lists and maps, by the
  smallest sphere holding both its clips' spheres (both in model space, then placed as
  `member_sphere` places one). A member that does not blend keeps its clip's sphere.
- **Forms are unchanged.** A fade does not change a member's form, band share, switch, place under
  the cap, look, skin or batch. An impostor (share 0) draws no body, so it gets no row and does
  not count in `fading`.

**R9. Motion vectors.**
- A member's last drawn pose is its clip and phase, or, if it blended, its blend row and the clip
  it blended toward.
- This frame's last-frame words are that pose **when there is no snap or first draw, and** last
  frame's clip (the incoming one, if it blended) is either:
  - this frame's clip, or
  - this frame's outgoing clip, and this frame blends.
- Otherwise they are this frame's own words, so there is no motion, as for a cut now.
- So:
  - the start of a fade continues the outgoing clip's motion;
  - the frames of a fade move from blend to blend;
  - the end of a fade moves from the last blend to the plain clip;
  - a cut, a teleport, and a member over the rows at a fade's start have no motion, as now.
- A last-frame blend row is read from the other half, which this frame does not write (R7).

**R10. The renderer API.** No field is added to `CrowdFrame`, `CrowdStats`, `CrowdDesc` or
`CrowdCharacter` (gap 4).

```rust
// euc_char_render::crowd
/// The fading bodies one atlas blends in a frame (ANIM-27). An atlas reserves twice as many rows.
pub const CROWD_CLIP_FADE_ROWS: u32 = 32;

/// The clip a crowd member fades out of (ANIM-27): drawn as the mix of its palette and its
/// frame's, `weight` of the way toward this one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdFadeFrom {
    /// `None`, or one past the atlas: no blend (the member draws its frame's clip).
    pub clip: Option<CrowdClip>,
    pub phase: f32,
    /// The outgoing clip's share: 1 draws it alone, 0 (or NaN) is no fade.
    pub weight: f32,
}

/// Clip fades in the last prepared frame (ANIM-27).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdClipFadeStats {
    /// Members with a fade that had an entry in some list.
    pub fading: u32,
    /// Those drawn blended.
    pub blended: u32,
    /// Those whose atlas's half was full: drawn with their frame's clip.
    pub over_rows: u32,
    /// Those with a clip not in their atlas: drawn with their frame's clip.
    pub unbaked: u32,
    /// Bytes of every atlas's reserved rows.
    pub reserve_bytes: u64,
}

impl Crowds {
    /// Fades member `id` out of `from` (ANIM-27) from the next frame, or stops a fade for `None`.
    /// Refuses an unknown member (`UnknownCrowd`).
    pub fn set_fade_from(&self, id: CrowdId, from: Option<CrowdFadeFrom>) -> Result<(), CharacterError>;
    pub fn fade_from(&self, id: CrowdId) -> Option<CrowdFadeFrom>;
    pub fn clip_fade_stats(&self) -> CrowdClipFadeStats;
}

// euc_char_render::anim_texture
impl AnimTexture {
    /// The palette a fading crowd body draws (ANIM-27): `mix(from, to, 1 − weight)` per float of
    /// `sample_rows(from_clip, from_phase)` and `sample_rows(clip, phase)`, into `out`.
    /// `scratch` holds the outgoing clip's rows. `weight` is clamped to 0..=1.
    pub fn sample_clip_fade(
        &self,
        clip: Option<CrowdClip>,
        phase: f32,
        from_clip: Option<CrowdClip>,
        from_phase: f32,
        weight: f32,
        scratch: &mut Vec<[f32; 12]>,
        out: &mut Vec<[f32; 12]>,
    );
}

// euc_char_render::components
/// The clip a `CrowdCharacter` with a `CrowdFrame` is fading out of (ANIM-27), by its key, as
/// `Crowds::set_fade_from` takes it. The game client writes it from animation's `PhaseOnly`
/// (`euc_client::install_crowd_frames`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdClipFade {
    pub clip_key: u64,
    pub phase: f32,
    pub weight: f32,
}
```

- A member keeps its fade through `set_frame`, `set_transform`, `teleport`, `set_seed`,
  `set_tier`, `set_cast_shadow`, `set_skin` and form changes. `despawn` drops it.
- `CrowdFrame`'s and `Crowds::set_frame`'s rustdoc gain one sentence naming `CrowdClipFade` and
  `set_fade_from`.
- Names may change to fit the code (spelling, not meaning), and the PR says so. Avoid "cross-fade"
  in new names: CHAR-28's body-to-impostor dissolve already has it (`r.char.crowd_fade_pct`,
  `tests/crowd_fade.rs`).

**R11. ECS and the client glue.**
- **`euc_char_render`:** the crowd extract's query gains `Option<&CrowdClipFade>`, and
  `ExtractedCrowd` its value. `sync_crowds` calls `set_fade_from` on spawn and whenever the value
  changed since the last extract, `None` included, mapping the key with `Crowds::clip` as it maps
  the frame's key.
- **`euc_client`:** `write_crowd_frames`, for each entity it writes a `CrowdFrame` for, writes a
  `CrowdClipFade` from `PhaseOnly::drawn_fade(alpha)` at the same alpha, and removes it when the
  PhaseOnly has no fade. Where it removes a `CrowdFrame`, it removes the `CrowdClipFade` too. Its
  return value still counts `CrowdFrame`s. The module doc and `write_crowd_frames`' rustdoc gain a
  sentence each.
- No new system, schedule entry or install function.

**R12. Without a fade, CHAR-33 bit for bit; no WGSL changes; the copies are left alone.**
- **A frame in which no member fades** makes the same list words, batches, draws, binds, map
  members, stats and captured bytes as CHAR-33. The only difference is the taller atlas texture,
  whose new rows nothing reads. This holds for a fade set and then cleared, and for a weight of 0.
- **In a frame with a fade:**
  - every member that does not blend has the words it would have with no fade;
  - `batches()`, `stats()` and `shadow_stats()` are what they would be with no fade;
  - pixels the fading member covers in neither run are bit-identical.
- **No WGSL text changes.** `CROWD_SKIN_WGSL`, `VS_CROWD_WGSL`, `CROWD_CUT_WGSL`,
  `CROWD_SKIN_MODEL_WGSL`, `CROWD_SKIN_MODEL_CUT_WGSL`, `DRAW_WGSL` and `COVERAGE_WGSL`, and
  every pipeline, layout, state and vertex buffer layout, are byte for byte as at 49346287.
  `CROWD_WORDS` stays 8.
- **CHAR-33's R16 note is answered by not changing `vs_crowd`.** The four stages stay pinned by
  `crowd_cut_vertex_is_vs_crowd_but_its_cutoff` and
  `crowd_skin_model_vertex_is_vs_crowd_but_its_curvature`, which run unchanged and keep their
  meaning. The note still binds the next WP that changes `vs_crowd`. ANIM-27's module-spec
  paragraph says so; CHAR-33's paragraph is not edited.
- **Why the existing crowd image tests stay bit-identical:** none of them sets a fade, so every
  word, bind and draw they make is unchanged. The only new work on their path is the reserve's
  identity rows at `add_atlas` and an empty pass in `prepare`. There are no crowd goldens to move
  (`tests/goldens/` holds two character images).

**R13. Crates, layers, dependencies, PSOs.**
- **Changed:**
  - `euc_animation`: `src/lod.rs`, `src/crowd.rs`, `src/ecs.rs`, `src/lib.rs` (the re-export);
  - `euc_char_render`: `src/anim_texture.rs`, `src/crowd.rs`, `src/feature.rs`,
    `src/components.rs`, `src/lib.rs` (re-exports and the crate doc's list);
  - `euc_client`: `src/crowd_frames.rs`;
  - tests (R15) and docs.
- **Not changed:**
  - every `Cargo.toml`. The new `euc_client` tests are appended to `tests/crowd_frames.rs`, which
    already has its `[[test]]` entry; the new `euc_animation` and `euc_char_render` test files
    need none;
  - `euc_rhi`, `euc_renderer`, `euc_geometry`, `euc_lighting`, `euc_materials`, `euc_population`;
  - `layers.ron`, `deny.toml`, any settings file, golden, baseline or budget row.
- **No crate edge is added.** `euc_char_render` still does not link `euc_animation` (CHAR-D5).
  The component carries a key, and `euc_client` joins them, as it does for `CrowdFrame`.
- **No async runtime and no new dependency**, so `check-server` and `check-deps` are unaffected.
- **PSOs: none.** No pipeline is added or changed, so there is no re-cook. The atlas texture's
  height grows by the reserve.

If the build finds that another crate must change, that is stop condition 1.

**R14. Tests.** Generated neutral data only: CHAR-07's two-joint bar and its `swing` (key 11) and
`lift` (key 22) clips, CHAR-35's checker, animation's `biped` fixture and `biped_cycle` clips, and
grey materials. No names from any game. GPU tests return early with no adapter and run on
lavapipe here. Bounds come from earlier WPs, and none is new or looser:
- crowd against character twin: at most 1% of covered pixels differ, and channels by at most
  2/255 (CHAR-07);
- cascade: IoU at least 0.995, depth gap at most 1e-4 (CHAR-25);
- cut: 30 to 70% of the part's pixels kept with the checker at 0.5 (CHAR-35);
- motion: CHAR-07's `still` and `moving` checks;
- the per-tick joint bound: ANIM-10's form, as amended, with factor 1, because a palette mix is
  exactly linear.

There are two measured numbers:
- **the row blend against a pose blend**, printed and bounded at 1.3 × measured, in the
  `BETWEEN_FRAMES_M` pattern, with a stop condition if it is more than a quarter of the clips' own
  difference (stop 10);
- **the cut against the fade**, printed.

The full list is in the WP.

**R15. Existing tests: zero edits.**
- No existing test function, helper, constant or expectation changes, in any crate.
- **New functions only:**
  - the unit tests go in the existing `#[cfg(test)]` modules of `anim_texture.rs` and `crowd.rs`;
  - `euc_client`'s new tests are appended to `tests/crowd_frames.rs`, after its last function,
    reusing its helpers. This is allowed for this file only. The reasons: a new `euc_client` test
    file needs a `Cargo.toml` entry with `required-features`, and every new `euc_client` binary
    links the whole world stack (about 50 MB) on a disk with 4 GB free.
- **New files:** `euc_animation/tests/crowd_clip_fades.rs` and
  `euc_char_render/tests/crowd_clip_fades.rs`.
- **No new allocation-counting binary.** That would need a `harness = false` entry in
  `euc_animation`'s `Cargo.toml`. The fade path is inline arithmetic on an inline struct, the
  Review checks it, and `crowd_alloc` runs unchanged.
- If an existing test fails, that is stop condition 3. Do not edit it.

**R16. Size, dependencies and order.**
- **Size: M**, up from the outline's S, because the render half and the glue are folded in (R1):
  - `PhaseOnly`'s fade, its drawn values and its cases (S);
  - the crowd step's counters (XS);
  - the reserve, the blend, the row assignment, spheres and motion (S to M);
  - the API, component, extract and glue (XS);
  - tests in three crates, mostly copying existing rigs.
- **Depends on: `ANIM-11, CHAR-07, CHAR-33`.**
  - CHAR-07 owns the atlas and the crowd list.
  - CHAR-33 is the commit below this one, and the last to change the crowd list and `prepare`.
  - All three are at `review`. The WP is provisional on them, and through CHAR-33 on CHAR-32 and
    CHAR-35, and through those on CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29 and CHAR-31.
  - Stop condition 4 covers any of them moving.
- **No split.** See R1.
- **Order.** Fourth in batch 4, on top of 49346287. After it, DEST-02 if DEST-01 has passed
  review. Otherwise the fifth WP of the batch needs its own next-WP ruling. This ruling does not
  pick it.

**R17. Person checks and records.**
- **Person checks:**
  - **VER-23:** on a real GPU with real crowd content, a pedestrian crossfading between walk and
    idle (a game's own call) shows no pop and no visible limb shortening mid-fade, at the
    distances crowd bodies draw (past 80 m, and nearer for Minimal pedestrians pinned
    `PhaseOnly`). The palette mix's measured difference from a pose blend (R14) is the number
    to judge against.
  - **VER-20:** `bench_crowd_p5` with a tenth of the bodies fading, on a GPU with timestamps,
    against the LOD2 row (≤ 0.20 ms, hard limit 0.40 ms). The GPU cost should not move, since a
    blended body fetches what a plain one does. The CPU cost of `prepare` with 32 fading bodies
    an atlas is reported beside it.
  - `bench_phase_only` on reference hardware with no fades and with a tenth fading, against the
    P5 row (0.03 / 0.06 ms). `PhaseOnly` grows, which may cost.
  - The PR carries forward the person checks of ANIM-11, CHAR-07 and CHAR-33, and through
    CHAR-33 those of CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31, CHAR-32 and CHAR-35.
- **Recorded for a person, not decided:**
  - a crowd crossfade mixes palettes, not local poses, so a large turn between the clips is cut
    across mid-fade, as the atlas already cuts between frames. Pose-space crowd fades would need
    a skinning pass or rotation palettes;
  - at most 32 bodies an atlas blend in a frame, and the rest cut. The reserve (64 rows an atlas,
    `joints × 48` bytes a row) counts in the 32 MB "Animation textures resident" row. A setting for
    the count would need atlases to be remade when it changes;
  - a promotion mid-fade drops the fade, so the pose can step by the remaining weight on that
    tick (`AnimStats::crowd_fades_dropped`). ANIM-11's promotion already ignores the PhaseOnly's
    clip;
  - a crossfade to a third clip mid-fade drops the oldest clip, with a step of its drawn weight;
  - nothing in the engine calls `crossfade_to`. Who does is the spec's Open question;
  - `vs_crowd`'s three pinned copies are unchanged, and CHAR-33's note on them binds the next WP
    that changes `vs_crowd`.

  No LOD table entry, distance, cap, model id or setting changes.

**R18. Open sections.** Nothing here decides an Open item:
- animation's question on who chooses a PhaseOnly clip, its lean, ANIM-D5 and Invariant 7 are not
  edited or decided (R2);
- character rendering's question on vertex animation textures is untouched: the atlas stays bone
  palettes in one format, and its rows are only made taller;
- no shading-model id is assigned;
- the PR must not edit any of these:
  - in the animation spec: Risks and open questions, Design decisions, Invariants, the Public API
    sketch, Data formats, the Definition of done boxes and the Performance budgets table;
  - in the character-rendering spec: the LOD table, Risks and open questions, Design decisions,
    Human review required, Known traps, Invariants, Data formats, the Public API sketch, the
    Definition of done boxes, and CHAR-07's, CHAR-33's or any other existing Implementation status
    paragraph;
- no guide page or `make-a-game` step covers crowds, so `docs/guide/` and the skill are unchanged.

## The full WP (replaces the ANIM-27 outline in `docs/game-engine/build/simulation/animation.md`)

````markdown
### ANIM-27 Crowd clip crossfades

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-11, CHAR-07, CHAR-33 | todo |

**Goal.** `PhaseOnly::set_clip` cuts, so a pedestrian that stops to idle or starts to walk pops.
Give the crowd form a crossfade without a graph:
- `PhaseOnly::crossfade_to(clip, phase, time_s)` keeps the outgoing clip, its phase and rate and
  a weight falling linearly from 1 to 0, advanced wherever a phase advances, with
  `drawn_fade(alpha)` beside `drawn_phase(alpha)`;
- a demotion starts no fade, and a promotion drops one, counted;
- a fading crowd body draws the mix of its two clips' palettes. `prepare` blends them on the CPU
  into rows its atlas reserves, and `vs_crowd` reads them as a one-frame clip. Every path draws
  the blend: shadows, maps, cut and skin parts, and the band and switch dissolves;
- `euc_client` carries it from `PhaseOnly` to a new `CrowdClipFade` component.

No WGSL, pipeline, layout or list layout changes, and a frame with no fade is CHAR-33's bit for
bit. Nothing in the engine calls `crossfade_to`: who changes a crowd clip is the spec's Open
question, and it is not decided here. Ruling: `reviews/p5/anim27-expansion-ruling.md` (R1 to
R18).

**Read first.**
- The ruling; `reviews/p5/anim11-ruling.md` (R2, R4, R5); `reviews/p5/anim10-crossfade-weights-ruling.md`
  (Q1); `reviews/p5/char33-expansion-ruling.md` (R11, R14, R16).
- Animation module spec: Implementation status (ANIM-07, ANIM-11), Crowds, Integration points,
  Invariants, Risks and open questions (the PhaseOnly clip question). This build spec's ANIM-11.
- Character-rendering module spec: Implementation status (CHAR-07, CHAR-25, CHAR-33), How it
  works: Crowds, Performance budgets.
- Code:
  - `euc_animation`: `src/lod.rs` (`PhaseOnly`), `src/crowd.rs` (`CrowdStep::run`, `promote`,
    `demote`), `src/ecs.rs` (`AnimStats`), `tests/crowd.rs` (helpers, `crowd_hash`,
    `crossing`, `drawn_phase_runs_between_ticks_and_wraps`);
  - `euc_char_render`:
    - `src/anim_texture.rs` (all of it);
    - `src/crowd.rs`: `CROWD_SKIN_WGSL`'s `crowd_pick`, `VS_CROWD_WGSL`, `Crowds::add_atlas`,
      `set_frame`, `Member`, `member_sphere`, `entry_words`, `push_entry`, `prepare`;
    - `src/feature.rs`: `ExtractedCrowd`, `extract`, `sync_crowds`, `prepare`'s crowd block;
    - `src/casters.rs` (`CrowdMapMember`);
    - `tests/crowds.rs` (rig, `add_bar`, `compare`, `assert_twins`,
      `motion_vectors_follow_the_phase_and_snaps_have_none`), `tests/crowd_shadows.rs` (rig,
      `crowd_bodies_cast_like_their_character_twin`, `a_crowd_only_scene_casts_and_out_of_view_members_too`),
      `tests/crowd_cut_parts.rs` (the checker);
  - `euc_client`: `src/crowd_frames.rs`, `tests/crowd_frames.rs`;
  - `euc_rhi`: `Device::write_texture`, `TextureRegion`.

**Change.**
- `euc_animation`:
  - `src/lod.rs`: `PhaseOnly`'s fade (an inline private field), `crossfade_to`, `fade_clip`,
    `fade_weight`, `drawn_fade`, `DrawnClipFade`; `advance` advances and ends the fade; `set_clip`
    clears it; rustdoc (R3, R4);
  - `src/crowd.rs`: the counts and the drop on promotion; the module doc (R5);
  - `src/ecs.rs`: `AnimStats::crowd_fading` and `crowd_fades_dropped`;
  - `src/lib.rs`: re-export `DrawnClipFade`.
- `euc_char_render`:
  - `src/anim_texture.rs`: `sample_clip_fade` (R6);
  - `src/crowd.rs`:
    - `CROWD_CLIP_FADE_ROWS`, `CrowdFadeFrom`, `CrowdClipFadeStats`;
    - `set_fade_from`, `fade_from`, `clip_fade_stats`;
    - the reserve in `add_atlas` (R7);
    - in `prepare`: the row assignment and blend, the halves, the entry words and last-frame rule,
      and the two-clip sphere (R8, R9);
    - rustdoc of `set_frame` and the module doc;
  - `src/feature.rs`: the extract's `CrowdClipFade`, `sync_crowds`, and the reserved rows'
    `write_texture` in `prepare` (R7, R11);
  - `src/components.rs`: `CrowdClipFade`; one sentence in `CrowdFrame`'s rustdoc;
  - `src/lib.rs`: re-exports and the crate doc's list.
- `euc_client`: `src/crowd_frames.rs`: `write_crowd_frames` writes and removes `CrowdClipFade`;
  the module doc (R11).
- Tests:
  - new: `euc_animation/tests/crowd_clip_fades.rs`, `euc_char_render/tests/crowd_clip_fades.rs`;
  - new functions in `anim_texture.rs`'s and `crowd.rs`'s test modules;
  - new functions appended to `euc_client/tests/crowd_frames.rs`.

  No existing test changes.
- Docs as Step 9 lists.

No `Cargo.toml`, settings file, crate, third-party dependency, golden, baseline or budget row
changes. No WGSL text, pipeline, bind group layout, vertex layout or `CROWD_WORDS` changes.
`euc_rhi`, `euc_renderer`, `euc_geometry`, `euc_lighting`, `euc_materials` and `euc_population` are
not changed.

**API.**

```rust
// euc_animation (lod.rs)
impl PhaseOnly {
    /// Crossfades from the clip it plays to `clip`, played from `phase` at `self.rate`, over
    /// `time_s` seconds (ANIM-27). The outgoing clip keeps its phase, its drawn step and the rate
    /// it had, and its weight falls linearly from 1 to 0; the fade ends the tick after it reaches
    /// 0. Back to the outgoing clip mid-fade, the two swap and the weight becomes 1 − weight
    /// (`phase` is ignored). To a third clip, the oldest is dropped. A `time_s` that is not finite
    /// and above 0 cuts, as `set_clip`. The clip must be on the same skeleton (not checked). Who
    /// calls it is the module spec's Open question; nothing in the engine does.
    pub fn crossfade_to(&mut self, clip: Arc<AnimClip>, phase: f32, time_s: f32);
    pub fn fade_clip(&self) -> Option<&Arc<AnimClip>>;
    /// The outgoing clip's weight after the last advance; 0 with no fade.
    pub fn fade_weight(&self) -> f32;
    /// The outgoing clip as a frame between ticks draws it: its key, its phase the way it played
    /// and its weight, from the last tick (`alpha` 0) to this one (1). `None` with no fade.
    pub fn drawn_fade(&self, alpha: f32) -> Option<DrawnClipFade>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnClipFade { pub clip_key: u64, pub phase: f32, pub weight: f32 }

pub struct AnimStats {
    // …, then:
    /// PhaseOnly characters with a clip fade after this tick's advance (ANIM-27).
    pub crowd_fading: u32,
    /// Crowd characters given a graph this tick while their PhaseOnly faded; the fade is dropped.
    pub crowd_fades_dropped: u32,
}

// euc_char_render
pub const CROWD_CLIP_FADE_ROWS: u32 = 32;
pub struct CrowdFadeFrom { pub clip: Option<CrowdClip>, pub phase: f32, pub weight: f32 }
pub struct CrowdClipFadeStats { pub fading: u32, pub blended: u32, pub over_rows: u32,
                                pub unbaked: u32, pub reserve_bytes: u64 }
impl Crowds {
    pub fn set_fade_from(&self, id: CrowdId, from: Option<CrowdFadeFrom>) -> Result<(), CharacterError>;
    pub fn fade_from(&self, id: CrowdId) -> Option<CrowdFadeFrom>;
    pub fn clip_fade_stats(&self) -> CrowdClipFadeStats;
}
impl AnimTexture {
    pub fn sample_clip_fade(&self, clip: Option<CrowdClip>, phase: f32,
                            from_clip: Option<CrowdClip>, from_phase: f32, weight: f32,
                            scratch: &mut Vec<[f32; 12]>, out: &mut Vec<[f32; 12]>);
}
/// ECS: the clip a crowd body fades out of, by key (written by `euc_client`).
pub struct CrowdClipFade { pub clip_key: u64, pub phase: f32, pub weight: f32 }
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and say
so in the PR. Do not use "cross-fade" in new renderer names (CHAR-28 has it).

**Steps.**
1. **The fade** (R3, R4): `PhaseOnly`'s field, `crossfade_to`, `advance`, `set_clip`,
   `drawn_fade` and the accessors. Then the first four tests of
   `euc_animation/tests/crowd_clip_fades.rs`. Run `cargo test -p euc_animation`; every existing
   test must pass unchanged.
2. **The crowd step** (R5): the counters and the drop. Then
   `the_crowd_step_fades_drops_on_promotion_and_demotes_clean` and
   `crowd_fades_are_deterministic_across_worker_counts`.
3. **The blend** (R6): `sample_clip_fade` and its unit test.
4. **The reserve and the rows** (R7, R8): `add_atlas`, the halves, the row assignment, the blend
   in `prepare`, the write, the spheres, the stats, `set_fade_from`. Then the reserve and sphere
   unit tests, `a_fading_body_draws_the_blend_of_its_clips` and
   `fades_over_the_rows_draw_their_frame_s_clip`. If `write_texture` refuses the region, or a
   row past the clip table does not draw, stop (stop 1 or 6).
5. **Motion** (R9): the last-frame rule. Then `motion_vectors_follow_a_clip_fade`.
6. **Every path and every byte** (R12): `clip_fades_leave_every_other_byte_alone`,
   `a_fading_body_casts_its_blend` and `fading_cut_and_skin_parts_keep_their_batches`. Run
   `cargo test -p euc_char_render`.
7. **ECS and glue** (R11): the extract, `sync_crowds`, `write_crowd_frames`. Then
   `crowd_clip_fade_components_drive_the_fade` and the `euc_client` tests.
8. **Checks**: every command under Done when, the web profile runs included.
9. **Docs** (R17, R18):
   - Animation module spec:
     - a new Implementation status paragraph after ANIM-11's: "Built, in review (crowd clip
       crossfades, ANIM-27)", saying what is built, the drop on promotion, the counters, the
       measured numbers, and "who calls `crossfade_to` is the Open question below; nothing in
       the engine does". Provisional on ANIM-11, CHAR-07 and CHAR-33;
     - "Still to do": "Crowd clip crossfades without a graph (ANIM-27), and who chooses a crowd
       character's clip (the Open question below)" becomes "Who chooses a crowd character's clip
       (the Open question below), and crowd clip fades blended in pose space";
     - Crowds: after the sentence on `clip_key` and `drawn_phase`, add "`PhaseOnly::crossfade_to`
       fades from one clip to another without a graph: the outgoing clip keeps its phase and rate
       and its weight falls linearly to 0, a demotion starts no fade and a promotion drops one;
       a renderer reads `drawn_fade` beside `drawn_phase` (ANIM-27)";
     - the Integration points row for character rendering: after `drawn_phase`, add "and
       `drawn_fade`".

     Not the Open question, its lean, Design decisions, Invariants, the Public API sketch, Data
     formats, Performance budgets or the Definition of done boxes.
   - Character-rendering module spec:
     - a new Implementation status paragraph after CHAR-33's: "Done (crowd clip crossfades,
       ANIM-27, in review)". It carries:
       - the reserve, the blend and the rows, with no WGSL, PSO or list change;
       - the measured numbers;
       - R17's person checks and records, including that `vs_crowd`'s three copies were not
         changed and CHAR-33's note on them binds the next WP that changes `vs_crowd`;
       - "Provisional on ANIM-11, CHAR-07 and CHAR-33 (and CHAR-08, CHAR-25, CHAR-26, CHAR-28,
         CHAR-29, CHAR-31, CHAR-32 and CHAR-35), all in review".
     - "Still to do": after "packed-half palettes", add ", crowd clip fades blended in pose space,
       more than 32 fading bodies an atlas a frame".

     Not CHAR-07's, CHAR-33's or any other existing paragraph, the LOD table, Risks and open
     questions, Design decisions, Human review required, Known traps, Invariants, Data formats,
     the Public API sketch or the Definition of done boxes.
   - This build spec: this WP's Status and its `Built` paragraph; "Where the code stands": after
     ANIM-11's sentence, "`PhaseOnly` crossfades from one clip to another over a time, with no
     graph, and crowd bodies draw the blend (ANIM-27, review)".
   - Character-rendering build spec, "Where the code stands": a bullet after CHAR-33's, "Crowd clip
     crossfades (ANIM-27, review): a fading crowd body draws the mix of its two clips' palettes,
     blended once a frame into rows its atlas reserves and read as a one-frame clip; no shader
     change".
   - `progress.md` and `docs/what-to-use.md`, as the ruling's table says.

**Tests.** Generated neutral data only: CHAR-07's bar with its `swing` (key 11) and `lift` (key
22) clips, CHAR-35's checker, animation's `biped` and `biped_cycle` clips, and grey materials. No
names from any game. GPU tests return early with no adapter, and ran on lavapipe here. Fade timing
uses `dt` = 1/64 s and `time_s` = 0.25 s, so the weights are exact binary fractions (16 ticks).

`euc_animation/tests/crowd_clip_fades.rs`:
- `a_crossfade_starts_where_the_clip_was_drawn`. A PhaseOnly on clip A (1.0 s), advanced 10
  ticks, then `crossfade_to(B, 0.4, 0.25)`:
  - at alphas 0, 0.5 and 1, `drawn_fade` is A's key, with the phase bit for bit equal to
    `drawn_phase(alpha)` before the call, and weight 1.0;
  - `drawn_phase` is 0.4 at every alpha, and `clip_key` is B's.
- `crossfade_weights_fall_linearly_and_the_fade_ends`. Each tick n = 1..=16: the weight is exactly
  `1 − n/16`. After tick 16 the fade still exists at weight 0, and after tick 17 `drawn_fade` is
  `None` and `fade_weight()` is 0. On every tick:
  - the outgoing phase equals, bit for bit, the phase of a twin PhaseOnly left on A;
  - the incoming's equals a twin given `set_clip(B, 0.4)` at the same moment.

  After the call, setting `rate` to 2.0 changes only the incoming's advance.
- `drawn_fade_runs_between_ticks`. Across a fade with A's phase passing 1.0: at alpha 0 the
  drawn weight and phase are the last tick's, at alpha 1 this tick's, and in between linear, with
  the phase wrapping the way it played (as `drawn_phase_runs_between_ticks_and_wraps`).
- `crossfade_cases`:
  - a `time_s` of 0, −1, NaN and ∞ leaves the PhaseOnly field for field equal (`phase`, `rate`,
    `clip_key`, `drawn_phase` at 0.5, `drawn_fade`) to a twin given `set_clip`;
  - `set_clip` during a fade clears it;
  - back to A at weight 0.75: B is the outgoing at weight 0.25, both phases are kept, and
    `drawn_fade` and `drawn_phase` describe the same two clips with the weights swapped;
  - to a third clip C at weight 0.5: B (the incoming) is the outgoing at weight 1, and A is gone;
  - to B while playing B: allowed, fading from B at its phase.
- `the_crowd_step_fades_drops_on_promotion_and_demotes_clean`. `CrowdAnim` characters past
  100 m, with a viewer, as `tests/crowd.rs` sets them up:
  - fades started on 5 of them advance under `anim.evaluate` bit for bit as twins advanced by
    hand, and `crowd_fading` is 5 until they end, then 0;
  - a plain `PhaseOnly` (no `CrowdAnim`) fades too;
  - moving a fading one inside 80 m promotes it that tick: `crowd_fades_dropped` is 1, and the
    graph's node phase is the incoming phase (ANIM-11's seek);
  - moving it back past 96 m demotes it once settled, and the new PhaseOnly has no fade.
- `crowd_fades_are_deterministic_across_worker_counts`. ANIM-11's crossing setup
  (`tests/crowd.rs`'s `crossing`, copied), plus every tick the character at index
  `(tick × 7919) mod n` crossfading between two clips over 0.25 s. The per-tick hash includes each
  PhaseOnly's phase, its fade's phase and its weight bits:
  - the hashes are identical on 0, 1, 2 and 4 workers and in deterministic mode;
  - at least 200 fades start and at least one is dropped by a promotion.

`euc_char_render` unit tests (new functions):
- in `anim_texture.rs`: `clip_fade_rows_mix_the_two_samples`. For weights 1.0, 0.75, 0.5 and 0.25
  and three phase pairs, every float of `sample_clip_fade` equals `mix(from, to, 1 − w)` of the
  two `sample_rows` bit for bit. At weight 1 it equals `sample_rows(from_clip, from_phase)` bit
  for bit, and an unknown clip is the bind row on that side, as `sample_rows` has it.
- in `crowd.rs`: `fade_reserve_fits_the_texture_limit`. An atlas of 100 rows reserves 64 (32 a
  half); one of 8,186 reserves 6 (3 a half); one of 8,192 reserves 0.
- in `crowd.rs`: `fade_spheres_hold_both_clips`. For pairs of CHAR-07's clip spheres, the two-clip
  sphere holds each: centre distance plus radius is at most its radius plus 1e-5.

`euc_char_render/tests/crowd_clip_fades.rs` (GPU; CHAR-07's rig and bar, copied):
- `a_fading_body_draws_the_blend_of_its_clips`. A member with frame (`lift`, 0.6) and
  `set_fade_from(swing, 0.3, w)` for w in 1.0, 0.75, 0.5 and 0.25, at facings 0 and 2.2:
  - against a character twin posed with `sample_clip_fade`'s rows (`set_pose_rows`), CHAR-07's
    `assert_twins` (at most 1% and 2/255);
  - at w = 1, the same bound against a plain member drawing (`swing`, 0.3);
  - `clip_fade_stats()` is `{ fading: 1, blended: 1, over_rows: 0, unbaked: 0 }`;
  - the worst share and channel are printed.
- `fades_over_the_rows_draw_their_frame_s_clip`:
  - 34 fading members of one atlas in view: `{ fading: 34, blended: 32, over_rows: 2 }`, and the
    two with the highest ids draw pixels bit-identical to the same frame with their fades
    cleared;
  - an atlas whose rows leave a reserve of 6: 4 faders give `blended: 3, over_rows: 1`;
  - an atlas of 8,192 rows: every fader is over the rows and draws bit-identically to no fade;
  - a fade whose clip is not in the atlas counts in `unbaked` and draws its frame's clip;
  - `reserve_bytes` is the sum of each atlas's reserved rows × joints × 48.
- `motion_vectors_follow_a_clip_fade`. CHAR-07's `still` and `moving` checks:
  - plain `swing` at 0.0, then frame (`lift`, 0.6) with fade (`swing`, 0.2, 1.0): moving, and
    within 2/255 of the motion of a plain `swing` going from 0.0 to 0.2;
  - weight 0.5 next frame: moving;
  - frame (`lift`, 0.65) with no fade after a blended frame (`lift`, 0.62, `swing` at 0.05): moving;
  - a fade to a clip that is neither last frame's clip nor its outgoing (a cut): still;
  - a teleport during a fade: still;
  - a fader over the rows at its fade's first frame: still.
- `clip_fades_leave_every_other_byte_alone`. **First**, CHAR-07's bar and CHAR-35's checker-cut
  mesh, with a skin profile on one member (CHAR-33), in three runs: never faded; faded then
  `None`; faded with weight 0. Each is checked with `r.char.debug_view` `off` and `profile`:
  - the Albedo, Normals, Depth, Emissive, InstanceIds and MotionVectors captures, a renderer
    shadow view and CHAR-25's cascade are bit-identical to the first run's;
  - `batches()`, `stats()` and `shadow_stats()` are equal.

  **Then** two members side by side, A fading at weight 0.5 and B not, against the same frame
  with A not fading:
  - every pixel covered by A in neither run is bit-identical, in every capture;
  - `batches()`, `stats()` and `shadow_stats()` are equal.
- `a_fading_body_casts_its_blend`. `crowd_shadows.rs`'s hook rig: a fader at weight 0.5 against a
  character twin posed with the blend, in the cascade: IoU at least 0.995, depth gap at most
  1e-4. The same with the fader out of every view (a map member only): it casts its blend, with
  the same bounds, and `clip_fade_stats().blended` is 1.
- `fading_cut_and_skin_parts_keep_their_batches`. CHAR-35's checker-cut mesh with a skin profile,
  fading at 0.5:
  - `batches()` are the no-fade run's (`cut` and `skin` included);
  - the cut part keeps 30 to 70% of its pixels;
  - its skin pixels decode `(SKIN_MODEL_ID, family)`.
- `crowd_clip_fade_components_drive_the_fade`. ECS entities with `CrowdCharacter`, `CrowdFrame`
  and `CrowdClipFade`:
  - `fade_from(id)` equals the component, with the key mapped to the atlas's clip;
  - a changed weight follows the next frame;
  - removing the component gives `None` the next frame;
  - a key the atlas lacks gives `clip: None` and counts in `unbaked`.

Appended to `euc_client/tests/crowd_frames.rs` (new functions after the last one; the file's
helpers reused):
- `crowd_clip_fades_follow_phase_only`. An entity with `CrowdCharacter` and a PhaseOnly given
  `crossfade_to`:
  - at `TickAlpha` 0.25 and 1.0, `write_crowd_frames` writes a `CrowdClipFade` equal field for
    field to `drawn_fade(alpha)`;
  - after the fade ends the component is gone;
  - a PhaseOnly without a fade has none;
  - removing the PhaseOnly removes both components;
  - the return value counts `CrowdFrame`s only.
- `a_crowd_crossfade_moves_no_joint_more_than_its_share`. `bake_crowd_atlas` of `walk`
  (`biped_cycle`, 1.0 s, swing 0.6) and `idle` (2.0 s, swing 0.1). A PhaseOnly on `walk` at
  phase 0.25 calls `crossfade_to(idle, 0.0, 0.25)`, then 20 ticks at 1/64 s. Each tick, rows are
  `sample_clip_fade` of the drawn frame and fade at alpha 1:
  - every joint's translation (as `worst_translation` measures it) moves at most
    `max(Δout, Δin) + Δw × |out − in| + 1e-5` m, where `Δout` and `Δin` are the two clips' own
    rows' moves between the same phases, and `|out − in|` is their difference at the tick before;
  - the same run with `set_clip` instead has one tick that moves at least twice the fade's worst
    tick.
  - Both worst ticks are printed.
- `crowd_crossfade_rows_against_a_pose_blend`. At weights 0.25, 0.5 and 0.75 and four walk
  phases, the row blend against animation's pose blend (the outgoing pose `blend_toward` the
  incoming by `1 − w`, written with `write_palette` as `reference` writes it):
  - `worst_translation` at most `FADE_POSE_M`, which is 1.3 × the measured worst, in the
    `BETWEEN_FRAMES_M` pattern;
  - and at most 0.25 × `worst_translation` of the two clips' own rows at the same phases.
  - Both numbers are printed.
- `a_fading_pedestrian_blends_on_the_gpu` (returns early with no adapter). The file's GPU rig: a
  pedestrian past 100 m, crossfaded by test code under `AnimationPlugin` and
  `install_crowd_frames`. During the fade, `Crowds::fade_from` is `Some` and
  `clip_fade_stats().blended` is 1. After it ends, both are back to `None` and 0.

Existing tests: none changes (R15).

**Settings.** None. `cargo run -p xtask -- check-settings` passes unchanged.

**Done when.**
- `cargo test -p euc_animation`: unit tests, `crowd_clip_fades`, `crowd`, `crowd_alloc`, `lod`,
  and every existing test.
- `cargo test -p euc_char_render`: unit tests, `crowd_clip_fades`, `crowds`, `crowd_skin`,
  `crowd_cut_parts`, `crowd_parts`, `crowd_variants`, `crowd_fade`, `crowd_switch`,
  `crowd_impostors`, `crowd_shadows`, `ecs_tiers`, `ecs`, `map_shadows`, and every existing test.
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_clip_fades --test crowds --test crowd_shadows`
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_client --test crowd_frames`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_client --test crowd_frames --test population_tiers`
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - no existing test function, helper or expectation changed; `euc_client/tests/crowd_frames.rs`
    only gained functions at its end;
  - no `Cargo.toml` or settings file changed;
  - no WGSL constant, pipeline, bind group layout, vertex layout or `CROWD_WORDS` changed;
  - no file changed in `euc_rhi`, `euc_renderer`, `euc_geometry`, `euc_lighting`, `euc_materials`
    or `euc_population`;
  - no golden, baseline, budget row or protected path changed;
  - nothing outside tests calls `crossfade_to`.

**Review.**
- A frame with no fade takes exactly CHAR-33's path: the same words, batches, binds and draws,
  and no texture write.
- `crossfade_to` and `advance` allocate nothing, and the fade lives inline in `PhaseOnly`.
- At weight 1 the blended rows are the outgoing clip's rows exactly, so a fade's first frame does
  not pop.
- Each fading member gets one row a frame, in (mesh, id) order, and the half it writes is not the
  half last frame's motion reads.
- A fading member is culled by the sphere of both its clips.
- No lock is held across `Crowds` and `Characters`. `prepare` allocates nothing per member per
  frame (the two row scratch vectors are kept).
- The Open question's text, its lean, ANIM-D5 and Invariant 7 are unchanged, and no engine code
  chooses a crowd clip.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Crowds; Open question on PhaseOnly
clips); [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Implementation status: CHAR-07, CHAR-25, CHAR-33).
````

## Changes to existing WPs in the same PR

- **ANIM-27** is replaced by the full WP above.
  - Its metadata row becomes `| P5 | M | ANIM-11, CHAR-07, CHAR-33 | todo |` (R16), then `doing`,
    then `review`.
  - Its `Built` paragraph says "Provisional on: ANIM-11, CHAR-07 and CHAR-33 (`review`), and
    through CHAR-33 on CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31, CHAR-32 and CHAR-35
    (`review`)".
  - It carries the measured numbers, R17's person checks (`Person check:` bullets under
    `Still open:`) and R17's records.
  - It says there is no PSO change.
- No other WP's text changes. CHAR-07, CHAR-33 and CHAR-34 stay as they are, and so do ANIM-11,
  ANIM-14 and ANIM-28 to ANIM-33. CHAR-33's note on `vs_crowd`'s copies stays where it is. It now
  binds whichever WP next changes `vs_crowd`, and ANIM-27's paragraph says so.

## Doc changes in the ANIM-27 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/simulation/animation.md` | ANIM-27 replaced by the full WP (row as above; status `doing`, then `review` with `Built`). "Where the code stands": after ANIM-11's sentence, "`PhaseOnly` crossfades from one clip to another over a time, with no graph, and crowd bodies draw the blend (ANIM-27, review)". "Missing" and the settings count are unchanged (13 keys, 10 live) |
| `docs/game-engine/modules/simulation/animation.md` | Implementation status: the new paragraph after ANIM-11's. "Still to do", Crowds and the character-rendering Integration points row as Step 9 says. Not Risks and open questions (the PhaseOnly clip question and its lean), Design decisions (ANIM-D5), Invariants (rule 7), the Public API sketch, Data formats, Performance budgets or the Definition of done boxes |
| `docs/game-engine/build/rendering/character-rendering.md` | "Where the code stands": Step 9's bullet after CHAR-33's. No WP text, no Level now change, no "Missing" change |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: the new paragraph after CHAR-33's. "Still to do" as Step 9 says. Not CHAR-07's, CHAR-33's or any other existing paragraph, the LOD table, Risks and open questions, Design decisions, Human review required, Known traps, Invariants, Data formats, the Public API sketch or the Definition of done boxes |
| `progress.md` | **Row 27 (Animation)**: append to the built list ", crowd clip crossfades without a graph: `PhaseOnly::crossfade_to` fades out of the old clip over a time, and crowd bodies draw the blend (ANIM-27, review)". **Section 27**: a Done bullet saying the same, with the numbers (the weights' exactness, the dropped-fade count in the determinism run, the per-tick joint bound's worst, the row blend's worst against a pose blend). **Row 19 (Character rendering)**: append ", crowd clip crossfades: a fading crowd body draws the mix of its two clips' palettes from rows its atlas reserves, with no shader change (ANIM-27, review)". **Section 19**: a Done bullet saying the same, with the twin's worst share and channel, the cascade IoU and depth gap, and the reserve per atlas |
| `docs/what-to-use.md` | In the "Hundreds of animated background people in a 3D world" row, after the CHAR-33 clause, add: "; a pedestrian's clip change can fade instead of cut, with `PhaseOnly::crossfade_to` called by the game (crowd bodies draw the blend, carried by `euc_client::install_crowd_frames`) (ANIM-27)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers crowds |

## Stop and report, do not decide

Report it on the board and in the PR, rather than working around it, if:
1. **Another crate must change.** For example:
   - `Device::write_texture` refuses a region with a row origin in the atlas, or the web profile
     refuses it;
   - the renderer, geometry or lighting needs to know about the reserved rows.

   These are other modules' code. File nothing; report what is needed.
2. **A twin or bound misses.** The G-buffer twin misses 1% and 2/255, the cascade misses IoU
   0.995 or depth 1e-4, the cut misses 30 to 70%, or the per-tick joint bound fails. Report the
   numbers, the weight and the pose. Do not loosen.
3. **Existing tests.** Any existing test, unit test or expectation fails. Report it. Do not edit it
   (R15).
4. **A dependency moves.** ANIM-11, CHAR-07 or CHAR-33 (or CHAR-32 or CHAR-35 under it) changes
   in review in a way that touches `PhaseOnly`, the crowd step, the crowd list's words,
   `entry_words`, `prepare`, the map members, `add_atlas` or `write_crowd_frames`. Or batch 3 or 4
   is split so that one of them leaves the stack.
5. **Bytes move without a fade.** `clip_fades_leave_every_other_byte_alone` finds a differing
   byte, texel, batch or stat. That is R12 broken. Report it.
6. **A shader change looks needed.** For example, a one-frame row is not drawn exactly (the
   frame pick is not `t = 0` on lavapipe), or a row below the clip table is refused. Report it.
   Do not edit `vs_crowd`, its copies or the pin tests. A WGSL change would need a new ruling on
   CHAR-33's R16 choice.
7. **WebGPU limits.** The web profile run fails on the texture height, the write or the alignment.
8. **An Open question would be decided.** For example:
   - giving `CrowdAnim` a clip list or an idle clip;
   - population or any engine system calling `crossfade_to`;
   - a default fade time the engine applies;
   - promotion choosing a graph state from the PhaseOnly's clip.

   Stop; do not build it.
9. **Disk.** Free disk falls under about 3 GB before `xtask ci`. It was 4.2 GB when this ruling
   was written. Delete stale test binaries of these crates (old hashes in the target's `deps`) or
   run `cargo clean -p` on crates that are not needed, or report. Run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.
10. **The palette mix is far from a pose blend.** `crowd_crossfade_rows_against_a_pose_blend`
    finds the row blend more than 0.25 × the clips' own difference from animation's pose blend.
    Report the numbers. Whether crowd fades need pose-space blending is a person's call.
11. **Determinism.** The fade hashes differ across worker counts or in deterministic mode.
12. **A cost or a content rule wants a decision.** For example: more than 32 fades an atlas, a
    setting for the reserve, the reserve's share of the 32 MB row, smoothing a third-clip or
    promotion step, or pose-space blending. These are R17's records. Record it; do not build it.

## Notes for the implementer

- **The fade field.** Keep it a private `Option<…>` of a small `Copy`-free struct (it holds an
  `Arc`), inline in `PhaseOnly`. Store the elapsed time and compute the weight from it, not by
  repeated subtraction. With `dt` 1/64 and `time_s` 0.25 the weights are exact.
- **`drawn_fade` at the call.** Copy the outgoing's last phase step from `PhaseOnly`'s `step`
  before `crossfade_to` replaces the clip, so the drawn outgoing phase is unchanged at every
  alpha.
- **The crowd step.** Count `crowd_fading` in both phase loops (the plain one and the `CrowdAnim`
  one) after `advance`. In the candidates list, remember whether the PhaseOnly faded, and count
  `crowd_fades_dropped` when `promote` succeeds for one that did.
- **The blend in `prepare`.** Keep two scratch vectors of rows and one byte buffer per atlas on
  `CrowdState`, cleared each frame. For each blending member, call `sample_clip_fade` with the
  entry's `word_phase`d phases, append the rows' texels to its atlas's buffer, and remember the
  row (`half start + index`). `entry_words` then writes `(row, 1, 0.0)` for this frame and, by
  R9, last frame's words. `Member` keeps last frame's blend row and its incoming clip beside
  `last`.
- **The write.** In the feature's `prepare`, after `crowd.prepare(...)`, for each atlas with rows
  this frame: `device.write_texture(atlas.texture, &TextureRegion { origin: [0, first_row, 0],
  extent: [joints × 3, rows, 1], .. }, &bytes, None)`. Build the region the way the RHI's other
  callers do.
- **The reserve.** In `add_atlas`, upload `atlas.texels()` followed by the identity rows, in one
  `create_texture_with_levels` of the taller extent. Keep the reserve's first row and half size on
  `AtlasEntry`.
- **Spheres.** Keep a function for the smallest sphere holding two spheres, and use it in
  `member_sphere` (and wherever map members take their sphere) when the member blends this frame.
- **Rigs.** Copy CHAR-07's rig, bar, atlas, `compare` and `assert_twins`, `crowd_shadows.rs`'s
  hook rig and cascade helpers, CHAR-35's checker texels and CHAR-33's skin helpers into
  `crowd_clip_fades.rs`, since test files share no module here. In `euc_animation`, copy
  `tests/crowd.rs`'s helpers and `crossing` into `crowd_clip_fades.rs`.
- **Commit and PR.** One commit, `ANIM-27 Crowd clip crossfades`, fourth in stream A's batch 4, on
  top of CHAR-33 (49346287). That is four of at most six WPs (`stream-a-pr-batching-ruling.md`:
  one commit a WP). The PR section's first lines say:
  - the WP is provisional on ANIM-11, CHAR-07 and CHAR-33, and through CHAR-33 on CHAR-08,
    CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31, CHAR-32 and CHAR-35;
  - no WGSL, pipeline or layout changed, so there is no re-cook. CHAR-33's note on `vs_crowd`'s
    copies is answered by leaving them alone;
  - R17's person checks and records;
  - that no existing test was edited, and that `euc_client/tests/crowd_frames.rs` only gained
    functions at its end;
  - that nothing outside tests calls `crossfade_to`, and that the Open question is untouched.
- **The board.** Set ANIM-27 to `in_progress`, then `review`. If the eucalyptus MCP server does
  not connect in the container, say so in the PR. The reviewer then updates the board.
- **After ANIM-27.** DEST-02 if DEST-01 has passed review. Otherwise the batch's fifth WP needs a
  next-WP ruling.
