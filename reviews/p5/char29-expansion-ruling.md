# CHAR-29 expansion ruling: population tiers on ECS characters and crowd bodies (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked for CHAR-29 to be expanded into a full WP that one agent can
finish and test in this container. The container has 4 CPU cores, lavapipe and no GPU, and
about 14 GB of free disk. There is no network for new crates, no subagent and no person to ask
for weeks. `reviews/p5/next-wp-after-char08-ruling.md` put CHAR-29 next after CHAR-25, then
CHAR-28 and CHAR-26. Its outline leaves one choice to this expansion: "The bridge's crate is
chosen when this is expanded, as CHAR-18's was." Ollie is away, and the standing instruction
sends this decision here. Nothing in this ruling marks an Open section Decided (R14).

I read the following at the worktree's head, 54425306 (CHAR-25 on CHAR-08, over batch 2 and
batch 1).

Docs:
- AGENTS.md; `docs/game-engine/build/README.md` (how to pick a WP, the WP format, the rules for
  every WP);
- the two model rulings, `reviews/p5/next-wp-after-char08-ruling.md` and
  `next-wp-after-anim10-ruling.md` (R2, where CHAR-29 was filed);
- the character rendering build spec: "Where the code stands", CHAR-05, CHAR-07, CHAR-08,
  CHAR-18, CHAR-25, and the CHAR-26 to CHAR-30 outlines;
- the character rendering module spec:
  - Implementation status (CHAR-05, CHAR-07, CHAR-08, CHAR-18, CHAR-25, Still to do);
  - What to build 15 and 17;
  - LOD selection and its table;
  - the Public API sketch (`CharacterQuery`), Integration points (population, animation) and
    Interface requests;
  - Invariants, Known traps, Human review required, Risks and open questions, and Design
    decisions (CHAR-D4, CHAR-D5);
- the population module spec: Fidelity tiers (item 6), the `PopulationMember` sketch, and the
  character-rendering row and interface request;
- the animation module spec: the ANIM-11 paragraph (`AnimLodPin(PhaseOnly)` "population's
  Minimal tier, through the game's hooks"), LOD policy item 17, and the open question on
  PhaseOnly clips;
- the runtime kernel spec: "Game client", and the CHAR-18 and CHAR-07 paragraphs;
- `engine/layers.ron`, `agents/protected-areas.ron`, `engine/ci/pre-merge.ron` (the client's
  wasm32 steps), `progress.md` (row 19 and section 19) and `docs/what-to-use.md` (the crowd
  row).

Code:
- `euc_char_render`:
  - `src/lod.rs`: `CharacterTier`, `CharacterLodChain::classify` and `assign`;
  - `src/feature.rs`: `extract`, `ExtractedCharacter`, `ExtractedCrowd`, `update_scene`,
    `sync_ecs`, `sync_crowds`, `classify`, `Characters::set_tier`, `spawn` and `next_id`, and
    `prepare`'s early returns;
  - `src/crowd.rs`: `Crowds::set_tier`, `tier`, `form`, `CrowdState::prepare` (`kept_main`) and
    `decide`;
  - `src/components.rs`;
  - `tests/ecs.rs` and `tests/crowd_impostors.rs`;
  - `Cargo.toml`;
- `euc_population`: `src/member.rs` (`PopulationMember`, `MemberHooks`), `src/agent.rs`
  (`PopTier`), `src/plugin.rs` (`population_tick`, which writes `tier` through a command buffer
  on the tick), `src/lib.rs`, `tests/tiers.rs` and `Cargo.toml`;
- `euc_client`: `src/character_poses.rs` (CHAR-18), `src/crowd_frames.rs` (CHAR-07),
  `src/lib.rs` (the feature gates), `Cargo.toml`, `tests/crowd_frames.rs`;
- `euc_animation`: `src/lod.rs` (`AnimLod`, `AnimLodPin`) and `src/crowd.rs` (`wants_graph`,
  promotion and demotion);
- `euc_gameplay/src/player.rs` (`Pawn`, `PlayerController`);
- `euc_ecs`: `add_fn_system_to`, `pair_conflict`, `schedule.rs`'s `check_graph` and
  `ambiguities`, `ScheduleReport`, and the query tuple arity (8).

Measured here:
- `cargo check -p euc_population --target wasm32-unknown-unknown` fails in `euc_world`
  (`src/bridge.rs:100`, E0308, `Instant`).
- A throwaway two-crate check showed that Cargo accepts an optional dependency declared only
  under `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` and enabled by `dep:` from a
  feature. The native build links it; the wasm32 build, on the engine's toolchain, does not.
- Both scratch directories were deleted.

## Question 1: is CHAR-29 ready, or blocked

**Ruling: CHAR-29 is not blocked.** It is expanded below, size **M**, with Depends on
`CHAR-05, CHAR-07, CHAR-08, POP-04`. CHAR-05 (`CharacterTier`, done), CHAR-07 (the ECS crowd
path, review) and POP-04 (`PopulationMember.tier`, done) are added to the row, because this WP
builds on each of them.

Why it is not blocked:
- **No Open question decides it.** The LOD table is in the spec, and this WP changes no cell,
  distance or cap. "Any change to the LOD table" is Human review required, and none is made.
  The spec's open question on vertex animation textures and animation's open question on
  PhaseOnly clips are untouched.
- **No crate or layer change needs sanction.** The bridge goes in `euc_client` (L5). It gains
  a downward edge to `euc_population` (L3, shared). That needs no `layers.ron` peer row
  (`layers.ron` is protected), no `engine/ci` step (protected, qa-lead), and no new crate or
  third-party dependency. Character rendering still links no population crate, as the spec's
  Integration points row requires.
- **It is checkable here.** Every gate is `Characters::lod`, `Crowds::form`, the two `tier`
  accessors and ECS components on lavapipe or the CPU. Nothing is timed or compared by pixels.

On the dependency rule: CHAR-07 and CHAR-08 are at `review` in this stack, not merged. As
before, CHAR-29 lists them, and through CHAR-07 ANIM-11, under Provisional dependencies, per
the batching ruling. CHAR-25 (review) is below it in the stack, but CHAR-29 does not build on
it. Stop condition 4 covers any of them moving.

## What the code has, and the gaps that shape the ruling

1. **The tier exists, but only on the handles.**
   - `CharacterTier` (`Active`, `Reduced`, `Minimal`, `Player`) is the LOD table's row.
   - `Characters::set_tier` and `Crowds::set_tier` set it, and `tier(id)` reads it.
   - `sync_ecs` and `sync_crowds` never call either, so every ECS character and crowd member is
     `Active` (CHAR-05's and CHAR-08's paragraphs say so).
2. **What a tier changes today.**
   - For characters: `classify` gives `Characters::lod`, the hero cap (players first) and the
     `lod` debug tint. Every LOD still draws the character's own mesh, and there is no
     single-character impostor.
   - For crowd members: `decide` makes a member an impostor when `classify` gives `Impostor`
     and its mesh has one. Under the cap, players come first.
   - So, for crowd bodies:
     - `Minimal` is an impostor at any distance;
     - `Player` never is;
     - `Reduced` behaves as `Active` (an impostor only past 80 m).
3. **The tier would apply on the first frame.**
   - `update_scene` runs `sync_ecs`, then `sync_crowds`, then `decide`.
   - `CrowdState::prepare` sets `kept_main` on every rendered frame, crowd or not.
   - So a member spawned this frame with its tier set takes its tier's form in the same
     `update_scene`, once any earlier frame was rendered.
   - Characters are classified in `prepare`, also on their first frame.
4. **A form switch makes a new id.**
   - The character extract skips entities with a `CrowdFrame`, and the crowd extract takes only
     those. So animation's promotion and demotion (`client.crowd_frames` adding or removing the
     `CrowdFrame`) despawn the old form and spawn the new one.
   - The new one starts `Active`. A tier set by the handle is lost at every switch.
   - Ids grow by one a spawn (`next_id`), for characters and crowd members alike.
5. **Where `PopulationMember` lives.** `euc_population` is at L3 and side `shared`.
   `euc_char_render` is at L3 and side `client`. An edge between them would be a same-layer
   peer edge, which needs `layers.ron` (protected), and the spec rules it out ("ECS only; no
   crate dependency").
   - `euc_client` (L5) already joins animation and character rendering this way, under `world`:
     CHAR-18's `client.character_poses` and CHAR-07's `client.crowd_frames`.
6. **The browser build.**
   - ci's "clippy 3d net client wasm32" step builds `euc_client` with `world` for
     wasm32-unknown-unknown.
   - `euc_population` does not build there, as measured above.
   - So the dependency cannot sit plainly under `world`.
   - A non-default feature would need a ci step to run its tests, which `check-feature-tests`
     enforces, and `engine/ci` is protected. A native-only target dependency needs neither
     (R5).
7. **The ECS ordering rule.** A Deterministic world (the default) panics on a schedule with an
   ambiguity: two conflicting systems that nothing orders (ECS-12e). For a system that takes
   the whole world, the ambiguity check counts only its declared reads and writes.
   - `add_fn_system_to` with an exclusive `FnMut(&mut World)` declares none, so such a system
     makes no ambiguity pair. That is how CHAR-18's and CHAR-07's systems sit unordered against
     each other in `Extract`.
   - An `.after` anchor that names nothing is reported (`ScheduleReport::unresolved`), not
     refused.
8. **When population writes.**
   - `population_tick` runs in `FramePhase::Tick` (order -40). It sets `PopulationMember.tier`
     on a retier through a command buffer, and calls `MemberHooks::tier_changed`.
   - Demotion to `Virtual` despawns the entity, so a live entity never holds `Virtual`.
   - Members include vehicles and wildlife (`AgentKind`).
9. **Who pins animation.** Animation's spec says `AnimLodPin(PhaseOnly)` keeps a Minimal
   pedestrian a phase "through the game's hooks".
   - An unpinned Minimal pedestrian within 80 m gets a graph and draws as a character.
   - That character is at LOD3 by the table, but draws its own mesh (gap 2).
10. **The player.**
    - `euc_client` knows nothing of pawns. Gameplay's `Pawn` and `PlayerController` are in
      `euc_gameplay` (L4), which the client links only under its opt-in `gameplay-vfx`.
    - A game knows which entity is its pawn.
11. **Existing tests.**
    - `tests/ecs.rs` spawns ECS entities with no tier, which must stay `Active`.
    - `tests/crowd_impostors.rs` sets tiers through the handle on handle members only.
    - `ExtractedCrowd` is `Copy`, and `CharacterTier` is `Copy`.
    - The character extract query has six items; the ECS takes up to eight.

## Rulings

**R1. Scope.** CHAR-29 builds:
- **In `euc_char_render`:**
  - `CharacterTier` becomes an ECS component;
  - the character and crowd extracts read it;
  - the ECS sync applies it on spawn, after every form switch, and when it changes.
- **In `euc_client`:**
  - `client.population_tiers`, an `Extract` system that writes each character entity's
    `CharacterTier` from its `PopulationMember.tier`;
  - `install_population_tiers`;
  - the dependency on `euc_population` it needs (R5).

Then:
- a Minimal pedestrian in crowd form is an impostor at any distance, on every frame;
- a Reduced one never takes LOD0;
- a player's pawn, which the game marks `Player`, keeps the player row;
- the tier follows the pedestrian through each promotion and demotion between its character
  and crowd forms.

**R2. Cut, and not filed.** These are left in the spec's "Still to do", or recorded:
- **Single-character impostors.** A Minimal pedestrian that animation runs as a graph draws its
  own mesh at LOD3 (gap 9). "Impostors for single characters" is already in "Still to do".
- **Pinning Minimal pedestrians to PhaseOnly.** That is the game's `MemberHooks`, as
  animation's spec says (R7). The client does not write `AnimLodPin`.
- **Finding the player's pawn automatically** from gameplay's `PlayerController`. The client
  does not link gameplay by default (gap 10), and the game sets `CharacterTier::Player` on its
  pawn (R6). Not filed: one component insert is the API.
- **Appearance from the seed** is CHAR-26's, unchanged.

No new WP is filed.

**R3. The component.**
- `impl Component for CharacterTier {}`, in `src/components.rs` beside the other components.
  The enum stays in `src/lod.rs`. No wrapper type is added.
- An entity with a `SkinnedCharacter` or a `CrowdCharacter` takes the LOD table row of its
  `CharacterTier` component. Without one, it is `Active`, as today.
- The rustdoc says who writes it:
  - the game, for its player's pawn (`Player`);
  - `euc_client::install_population_tiers`, for population members (CHAR-29).

**R4. Extract and sync** (`src/feature.rs`):
- **The extract.**
  - `ExtractedCharacter` and `ExtractedCrowd` gain `tier: CharacterTier`, read as
    `Option<&CharacterTier>` in each extract query, with `Active` when the component is absent.
  - The character query has seven items; the crowd query has five.
- **`sync_ecs`.**
  - After a spawn, whether new or a respawn for a changed mesh or shadow, it calls
    `characters.set_tier(id, x.tier)`.
  - On a kept entry, it calls `set_tier` when `entry.last.tier != x.tier`.
- **`sync_crowds`.** The same, with `crowds.set_tier`.
- **The handles.** A handle's `set_tier` on an ECS entity's id holds until that entity's
  component changes or its form switches. `Characters::set_tier`'s and `Crowds::set_tier`'s
  rustdoc says so in one sentence each.
- **No new state.** No stat, counter, debug view or setting is added. `CharacterStats`,
  `CrowdStats`, `impostor_stats` and the counter names are unchanged.

**R5. The bridge's crate: `euc_client`, under `world`, native only.**
- **Where it lives.** `euc_client` joins population (shared, L3) and character rendering
  (client, L3) as it joins animation and character rendering for CHAR-18 and CHAR-07.
  `euc_char_render` gains no dependency.
- **`Cargo.toml`:**
  - `world` gains `"dep:euc_population"`;
  - a new `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` table holds
    `euc_population = { workspace = true, optional = true }`, with the comment: "Population
    tiers on characters and crowd bodies (`install_population_tiers`, CHAR-29): population is
    shared and character rendering client only, so this client crate joins them. Native only:
    `euc_population` does not build for wasm32, and a browser game has no population."
  - The native dev-dependencies gain `euc_world`, with the comment "population_tiers.rs
    installs population on a grid (CHAR-29)."
- **`src/lib.rs`.** The module and its re-exports are gated
  `#[cfg(all(feature = "world", not(target_arch = "wasm32")))]`.
- **Cost.** This adds `euc_population` and, through it, `euc_world` and `euc_nav` to every
  native `world` build. No third-party crate is added: `Cargo.lock` changes only in
  `euc_client`'s dependency list. The cost to 3D games that use no population is recorded for a
  person (R12). It is not a reason to add a non-default feature, which would need a protected
  ci step.
- **What does not change.** No `layers.ron`, `engine/ci`, `deny.toml` or workspace
  `[workspace.dependencies]` entry. `euc_population` is already one.

**R6. `client.population_tiers`** (`euc_client/src/population_tiers.rs`):
- **What it writes.**
  - It reads every entity that has a `PopulationMember` and also a `SkinnedCharacter` or a
    `CrowdCharacter`, in entity order.
  - Vehicles and other members with neither component are skipped.
  - It writes the entity's `CharacterTier` as `character_tier(member.tier)`:
    - `Active` → `Active`;
    - `Reduced` → `Reduced`;
    - `Minimal` → `Minimal`;
    - `Virtual` → `Minimal`. A live entity should never hold `Virtual` (gap 8); if one does, it
      draws as the cheapest live tier.
- **The player.** An entity whose `CharacterTier` is `Player` is left alone. The pawn is the
  game's, and a player who takes over a population member keeps the player row. Once the game
  removes or changes that `Player`, the next run writes the member's tier.
- **Only changes.**
  - It inserts the component when it is missing.
  - It writes through `get_mut` only when the value differs.
  - It returns how many it wrote, so a steady frame returns 0.
  - It never removes a `CharacterTier`. Population despawns a demoted member, and a game that
    takes an entity out of population sets its tier itself. The rustdoc says so.
- **Its scratch.** `PopulationTierScratch` keeps its entity list from frame to frame, as
  `CrowdFrameScratch` does, so a steady frame allocates only the `QueryState` the sibling
  bridges also make.
- **The schedule.**
  - `install_population_tiers(world)` adds the exclusive system `POPULATION_TIERS`
    (`"client.population_tiers"`) to `ScheduleLabel::Extract`, once per world, by the same
    `system_names` check as its siblings.
  - It has **no ordering anchor**. It reads only what population wrote on the tick, and
    writes only `CharacterTier`, which only the character feature's extract reads after the
    schedule.
  - Being exclusive, it adds no ambiguity pair (gap 7), so a Deterministic world runs it beside
    `client.character_poses` and `client.crowd_frames` without panicking. A test checks this.
- **Installing it.** The game calls it beside `euc_population::install_population` and the
  other client bridges. `euc_client` does not install it for the game, as it installs neither
  sibling.

**R7. Animation is not touched.** CHAR-29 writes no `AnimLodPin`, `CrowdAnim` or other
animation component.
- A Minimal pedestrian stays a crowd body near the camera only if the game pins it
  (`AnimLodPin(AnimLod::PhaseOnly)` in its `MemberHooks::spawned` and `tier_changed`), as
  animation's spec already says.
- The client rustdoc and `docs/what-to-use.md` say this in one sentence.
- If the gate cannot be met without the client pinning animation, that is stop condition 5.

**R8. Existing tests.** No existing test or expectation changes. Entities without a
`CharacterTier` stay `Active`, so `tests/ecs.rs`, `tests/crowd_impostors.rs`,
`tests/crowd_shadows.rs`, `tests/crowds.rs`, and `euc_client`'s `crowd_frames` and
`character_poses` pass as they are. If one fails, that is stop condition 3.

**R9. No setting.**
- The LOD table, `r.char.lod_distances_m`, `r.char.hero_cap`, `r.char.lod2_cap` and
  population's `pop.tier_distances_m.*` are unchanged.
- Neither settings file is touched.
- The mapping in R6 is fixed by the table's rows, not by a number.

**R10. Crates and files.**
- `euc_char_render`: `src/components.rs`, `src/feature.rs` (the extract, both syncs, the
  `set_tier` rustdoc, and one unit test), `src/crowd.rs` (`set_tier`'s rustdoc only),
  `src/lib.rs` (the crate doc), and the new `tests/ecs_tiers.rs`. Its `Cargo.toml` is
  unchanged.
- `euc_client`: `Cargo.toml` (R5), the new `src/population_tiers.rs`, `src/lib.rs`, and the new
  `tests/population_tiers.rs` with its `[[test]]` row (`required-features = ["world"]`, as
  `crowd_frames` has).
- `engine/Cargo.lock`: `euc_client`'s dependency list only.

`euc_population`, `euc_animation`, `euc_ecs`, `euc_geometry`, `euc_renderer` and `euc_rhi` are
not changed. Nor are `layers.ron`, `engine/ci`, `deny.toml`, any settings file, golden,
baseline or budget row. No third-party crate is added.

**R11. The person check.** None is new. Nothing here is drawn differently from what the
handles already drew in CHAR-05 and CHAR-08. The PR carries forward the person checks of its
provisional dependencies (CHAR-07's and CHAR-08's VER-23 looks).

**R12. Who reviews what.** The PR records these for a person, and does not decide them:
- **Link cost.** Every native `world` client now links `euc_population`, `euc_world` and
  `euc_nav`, used or not (R5). A person may later prefer an opt-in feature with its own ci step
  (protected, qa-lead).
- **Unpinned Minimal pedestrians.** In character form, they draw their own mesh at LOD3 until
  single-character impostors exist (R2, R7).
- **`Virtual` maps to `Minimal`** (R6).

No LOD table cell, distance, cap default or population setting changes.

**R13. Docs.** These are listed at the end.
- The runtime kernel spec gains a paragraph for the client bridge, as CHAR-07 and CHAR-18 had.
- Population's spec is not edited. Its row ("ECS data only… no crate dependency") still holds
  for character rendering.
- No guide page covers 3D characters or population, so none is added and the `make-a-game`
  skill is unchanged, as CHAR-07, CHAR-08 and CHAR-25 ruled.

**R14. Open sections.** Nothing here decides an Open item:
- the spec's open question on vertex animation textures, animation's on who chooses a
  PhaseOnly clip, and population's open items are untouched;
- the PR must not edit "Risks and open questions", Design decisions, Human review required,
  the LOD table or the Definition of done boxes of any spec.

## The full WP (replaces the CHAR-29 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-29 Population tiers on ECS characters and crowd bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-05, CHAR-07, CHAR-08, POP-04 | todo |

**Goal.** ECS characters and crowd bodies take their LOD table row from a `CharacterTier`
component. `euc_client`'s `client.population_tiers` writes it from population's
`PopulationMember.tier`, and a game marks its player's pawn `Player`. Then:
- a Minimal pedestrian in crowd form is an impostor at any distance;
- a Reduced one never takes LOD0;
- the pawn keeps the player row;
- the tier follows a pedestrian through every promotion and demotion between its character and
  crowd forms, from the first frame of each.

Character rendering still links no population crate. Ruling:
`reviews/p5/char29-expansion-ruling.md` (R1 to R14).

**Read first.** The ruling. Module spec: Implementation status (CHAR-05, CHAR-07, CHAR-08,
CHAR-18); LOD selection; the Public API sketch's `CharacterQuery`; Integration points
(population, animation); Invariants; Known traps. In this build spec: CHAR-05, CHAR-07, CHAR-08
and CHAR-18, with their `Built` paragraphs. Population's spec: Fidelity tiers and the
`PopulationMember` sketch. Animation's spec: the ANIM-11 paragraph (`AnimLodPin`). The runtime
kernel spec: "Game client". Code:
- `euc_char_render`:
  - `src/lod.rs`: `CharacterTier`, `classify`, `assign`;
  - `src/feature.rs`: `extract`, `ExtractedCharacter`, `ExtractedCrowd`, `update_scene`,
    `sync_ecs`, `sync_crowds`, `classify`, `Characters::set_tier` and `spawn`, and the
    extraction unit tests;
  - `src/crowd.rs`: `Crowds::set_tier`, `CrowdState::prepare` (`kept_main`) and `decide`;
  - `src/components.rs`;
  - `tests/ecs.rs` (`crowd_setup`, `cube_impostor`,
    `ecs_crowd_members_take_impostor_form_past_the_distance`) and `tests/crowd_impostors.rs`
    (how `r.char.lod2_cap` is set);
- `euc_client`: `src/character_poses.rs`, `src/crowd_frames.rs`, `src/lib.rs`, `Cargo.toml`
  and `tests/crowd_frames.rs`;
- `euc_population`: `src/member.rs`, `src/agent.rs` (`PopTier`), `src/plugin.rs`
  (`install_population`, `population_tick`), `tests/tiers.rs` (its world and planner);
- `euc_ecs`: `add_fn_system_to`, `schedule_report`, and `ExecutorMode::Deterministic`.

**Change.**
- `euc_char_render`:
  - `src/components.rs`: `impl Component for CharacterTier`, and the module doc.
  - `src/feature.rs`:
    - `tier` on both extracted structs, read in both extract queries;
    - `set_tier` on spawn and on change in `sync_ecs` and `sync_crowds`;
    - `Characters::set_tier`'s rustdoc;
    - the unit test `extraction_reads_the_tier`.
  - `src/crowd.rs`: `Crowds::set_tier`'s rustdoc only.
  - `src/lib.rs`: the crate doc's list of what is built.
- `euc_client`:
  - `Cargo.toml`: `world` gains `dep:euc_population`, declared in a new
    `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` table; native dev-dependency
    `euc_world`; a `[[test]]` row for `population_tiers` with `required-features = ["world"]`.
  - New `src/population_tiers.rs`.
  - `src/lib.rs`: the module and re-exports, gated
    `#[cfg(all(feature = "world", not(target_arch = "wasm32")))]`.
- Tests: new `euc_char_render/tests/ecs_tiers.rs` and `euc_client/tests/population_tiers.rs`.
  No existing test changes.
- `engine/Cargo.lock`: `euc_client`'s dependency list.
- Docs, as Step 6 lists.

No `layers.ron`, `engine/ci`, `deny.toml`, settings file, third-party crate, golden, baseline or
budget row changes. `euc_population`, `euc_animation`, `euc_ecs`, `euc_geometry`,
`euc_renderer`, `euc_rhi` and `euc_char_render/Cargo.toml` are not changed.

**API.**

```rust
// euc_char_render (components.rs): the LOD table row of an entity's SkinnedCharacter or
// CrowdCharacter. Absent: Active. The game writes `Player` on its pawn;
// `euc_client::install_population_tiers` writes the rest from population (CHAR-29).
impl Component for CharacterTier {}

// euc_client, feature `world`, not on wasm32 (population_tiers.rs)
/// The `Extract` system that writes character entities' `CharacterTier` from population.
pub const POPULATION_TIERS: &str = "client.population_tiers";
/// The LOD table row of a population tier: Active, Reduced and Minimal as themselves; Virtual
/// (never on a live entity) as Minimal.
pub fn character_tier(tier: euc_population::PopTier) -> euc_char_render::CharacterTier;
/// What `write_population_tiers` reuses from frame to frame.
#[derive(Debug, Default)]
pub struct PopulationTierScratch { /* private */ }
/// Writes the `CharacterTier` of every entity with a `PopulationMember` and a
/// `SkinnedCharacter` or `CrowdCharacter`, in entity order, where it is missing or differs.
/// Leaves `Player` alone and never removes the component. Returns how many it wrote.
pub fn write_population_tiers(world: &mut World, scratch: &mut PopulationTierScratch) -> u32;
/// Adds `POPULATION_TIERS` to `Extract`, once per world, with no ordering anchor.
pub fn install_population_tiers(world: &mut World);
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **The component and the extract** (R3, R4): `impl Component`, `tier` on both extracted
   structs, and the extract queries. Then `extraction_reads_the_tier`, and
   `cargo test -p euc_char_render`. Every existing test must pass unchanged.
2. **The sync** (R4): `set_tier` on spawn and on change in both syncs. Then
   `tests/ecs_tiers.rs` in the order listed under Tests. Run `a_tier_follows_the_pedestrian_
   through_promotion_and_demotion` last: it is the gate.
3. **The client's dependency** (R5): the `Cargo.toml` lines, then
   `cargo tree -p euc_client -e normal` (native: `euc_population` listed) and
   `cargo tree -p euc_client --target wasm32-unknown-unknown --no-default-features --features world,online,net -e normal`
   (no `euc_population`). Then `cargo run -p xtask -- check-deps`, `check-server` and
   `check-lockfile`. If any fails, stop (stop condition 2).
4. **The bridge** (R6): `src/population_tiers.rs` and `src/lib.rs`. Then
   `euc_client/tests/population_tiers.rs`, and the ci wasm32 step
   `cargo clippy -p euc_client --no-default-features --features world,online,net --target wasm32-unknown-unknown -- -D warnings`.
5. **Checks**: every command under Done when, the web profile run included.
6. **Docs** (R13):
   - **Module spec.**
     - A new Implementation status paragraph, "Done (population tiers on ECS characters and
       crowd bodies, CHAR-29, in review)", in the terms above. It records the three items of
       ruling R12 for a person, and is provisional on CHAR-07 and CHAR-08 (and ANIM-11).
     - In the CHAR-05 paragraph, "ECS characters have no tier field yet, so they are `Active`"
       gains "(until CHAR-29, below)".
     - In the CHAR-08 paragraph, "ECS members stay `Active` until CHAR-29" becomes "ECS
       members take their entity's `CharacterTier` (CHAR-29, below)".
     - "Still to do": drop "tiers from population on ECS characters and crowd bodies
       (CHAR-29)".
     - The Integration points population row's "Character rendering consumes" cell gains: ";
       the tier reaches extract as a `CharacterTier` component, which `euc_client`'s
       `client.population_tiers` writes (CHAR-29)".

     Do not edit the LOD table, "Risks and open questions", Design decisions, Human review
     required or the Definition of done boxes.
   - **Runtime kernel spec** (`docs/game-engine/modules/core/runtime-kernel.md`): a paragraph
     "Review (population tiers, CHAR-29)" after the CHAR-07 paragraph. It says:
     - natively, `world` links `euc_population`, a target dependency left out of wasm32
       because population does not build there;
     - `install_population_tiers` adds `client.population_tiers` to `Extract`, an exclusive
       system with no anchor, which writes each character entity's `CharacterTier` from
       `PopulationMember.tier` and leaves `Player` alone;
     - the test is `tests/population_tiers.rs`.
   - **Build spec**:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a bullet;
     - the Level now row gains "population tiers (CHAR-29)".
   - **`progress.md` and `docs/what-to-use.md`**, as the ruling's list says.

**Tests.** Generated neutral data only: `tests/ecs.rs`'s cube mesh, atlas and `cube_impostor`
(copied into the new file), grey materials, no names from any game. GPU tests return early with
no adapter, and ran on lavapipe here. The views are 60° (`REFERENCE_FOV_Y_DEG`), so the
table's metres are screen-size metres. The four column distances are 4, 15, 50 and 120 m,
measured to each cube's centre along the view.

The table's cells:

```text
            4 m       15 m      50 m       120 m
Active      Hero      Near      Crowd      Impostor
Reduced     Near      Crowd     Crowd      Impostor
Minimal     Impostor  Impostor  Impostor   Impostor
Player      Hero      Hero      Near       Crowd
```

`euc_char_render` (unit, `src/feature.rs`):
- `extraction_reads_the_tier`: an entity without a `CharacterTier` extracts as `Active`, as
  a character and as a crowd body; one with `Minimal` extracts as `Minimal` in each; one with a
  `CrowdFrame` appears only in the crowd list, with its tier.

`euc_char_render/tests/ecs_tiers.rs` (GPU):
- `ecs_characters_take_their_tier_row`:
  - 16 ECS characters, one per tier and column, plus one at 4 m with no `CharacterTier`;
  - after one frame, `Characters::lod` is the table's cell for each, and the extra entity is
    `Hero`;
  - `Characters::tier` equals each entity's component;
  - the 16 tiers then rotate (Active → Reduced → Minimal → Player → Active), and after one frame
    every LOD is its new cell;
  - removing one component makes that character `Active` on the next frame;
  - with `hero_cap` 1 (`set_lod_chain`), the `Player` at 15 m keeps `Hero`, and the `Active`
    one at 4 m drops to `Near`.
- `ecs_crowd_bodies_take_their_tier_row`:
  - the same 16 placements as crowd bodies (`CrowdCharacter` and `CrowdFrame`), with the
    crowd mesh's impostor in geometry's table;
  - after a first frame, `Crowds::form` is `Impostor` exactly for the LOD3 cells (Active and
    Reduced at 120 m, and every Minimal), and `impostor_stats().impostors` is 6;
  - no `Player` member is an impostor;
  - with `r.char.lod2_cap` at 1 and these three members in view, the `Player` at 50 m stays a
    body, and the `Active` at 4 m and `Reduced` at 15 m become impostors, counted in
    `over_cap`.
- `a_tier_follows_the_pedestrian_through_promotion_and_demotion` (**the gate**):
  - for each tier, one entity with `SkinnedCharacter::new`, `CrowdCharacter::new`, that
    `CharacterTier` and a `WorldTransform` at 15 m, the crowd mesh with its impostor;
  - after one rendered frame, a `CrowdFrame` is inserted and removed every 3 frames over 24
    frames;
  - on every frame in character form, the live character (the last spawned id) has
    `tier == Some(t)` and `lod` equal to the 15 m cell;
  - on every frame in crowd form, the first included, the live member has `tier == Some(t)`,
    and its form is `Impostor` if and only if `t` is `Minimal`;
  - the same run at 120 m: every crowd-form frame is `Impostor` for Active, Reduced and Minimal,
    and `Body` for Player;
  - a tier changed from `Active` to `Minimal` while in crowd form gives `Impostor` on the next
    frame, and the following promotion gives a character at `Impostor` LOD.

`euc_client/tests/population_tiers.rs` (`required-features = ["world"]`):
- `tiers_follow_population_members` (CPU):
  - entities with a `PopulationMember` of each `PopTier` and a `SkinnedCharacter` or
    `CrowdCharacter` get `character_tier`'s value, with `Virtual` as `Minimal`;
  - a member with neither component gets none;
  - an entity with a game's `CharacterTier::Reduced` and no member is untouched;
  - a `Minimal` member with `Player` stays `Player`; once `Player` is removed, the next run
    writes `Minimal`;
  - a changed `member.tier` is written on the next run;
  - a run with nothing changed returns 0.
- `population_tick_retiers_reach_the_character_tier` (CPU):
  - population installed as `tests/tiers.rs` installs it (a planner that stays, hooks that add
    a `CrowdCharacter` in `spawned`);
  - an agent is promoted by a source at a Minimal-tier distance, and after `Extract` its
    entity's `CharacterTier` is `Minimal`;
  - the source moves within the Active distance, and after the band and dwell the entity's
    `CharacterTier` is `Active` on the frame after population's retier;
  - the source then leaves and the member is demoted, and `Extract` still runs without a
    panic.
- `installs_once_and_adds_no_ambiguity` (CPU):
  - `install_population_tiers` twice adds one system;
  - in a Deterministic world with `install_character_poses`, `install_crowd_frames` and
    `install_population_tiers`, `run_label(ScheduleLabel::Extract)` runs;
  - `schedule_report(ScheduleLabel::Extract).ambiguities` is empty, and no entry of
    `unresolved` belongs to `client.population_tiers`.
- `a_member_s_tier_reaches_the_character_feature` (GPU, returns early with no adapter):
  - a renderer with `CharacterFeature` and an entity with a `Minimal` `PopulationMember`, a
    `SkinnedCharacter` and a `WorldTransform`;
  - after `Extract` and one frame, `characters.tier(CharacterId(0))` is `Minimal` and its
    `lod` is `Impostor`;
  - with a `CrowdCharacter` and a `CrowdFrame` added (the crowd rig of `tests/crowd_frames.rs`),
    the crowd member's `tier` is `Minimal`.

**Settings.** None changed. `cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `ecs_tiers`, `ecs`, `crowd_impostors`, `crowd_shadows`,
  `crowds`, `characters`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test ecs_tiers --test ecs`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_client --test population_tiers --test crowd_frames --test character_poses`
- `cargo test -p euc_population --test tiers` (unchanged)
- `cargo clippy -p euc_client --no-default-features --features world,online,net --target wasm32-unknown-unknown -- -D warnings`
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`,
  `check-feature-tests`, `check-lockfile`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - no existing test or expectation changed;
  - `euc_char_render/Cargo.toml` is unchanged, and its dependency tree has no `euc_population`;
  - `euc_client`'s wasm32 tree has no `euc_population`;
  - `Cargo.lock` changed only in `euc_client`'s dependency list;
  - `layers.ron`, `engine/ci`, `deny.toml` and every settings file are untouched;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- Character rendering links no population crate. The only edge added is
  `euc_client` → `euc_population`, native only, under `world`.
- An entity without a `CharacterTier` behaves exactly as before.
- The tier is applied on spawn, after every form switch and on change, so a pedestrian never
  shows a frame at another tier's row after the first rendered frame.
- The bridge writes only on change, leaves `Player` alone, never removes the component, skips
  members with no character component, and reuses its scratch.
- The bridge is exclusive, has no anchor, and adds no ambiguity.
- No animation component is written.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD
selection; Integration points: population).
````

## Changes to existing WPs in the same PR

- **CHAR-29** is replaced by the full WP above. Its metadata row becomes
  `| P5 | M | CHAR-05, CHAR-07, CHAR-08, POP-04 | todo |`, then `doing`, then `review`. The
  `review` row has a `Built` paragraph that says "Provisional on: CHAR-07 and CHAR-08
  (`review`), and through CHAR-07 ANIM-11 (`review`)".
- No other WP's text changes. CHAR-26, CHAR-27, CHAR-28 and CHAR-30 are as CHAR-25 left them.

## New outline WP

None (R2).

## Doc changes in the CHAR-29 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-29 replaced by the full WP (Depends on `CHAR-05, CHAR-07, CHAR-08, POP-04`; status `doing`, then `review` with `Built`). "Where the code stands": a bullet "Population tiers (CHAR-29, review): ECS characters and crowd bodies take their LOD table row from a `CharacterTier` component, which `euc_client`'s `client.population_tiers` writes from `PopulationMember.tier` and a game sets to `Player` on its pawn". The Level now row gains "population tiers (CHAR-29)". "Settings: 9 keys, 3 live" unchanged |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: "Done (population tiers on ECS characters and crowd bodies, CHAR-29, in review)" with the records Step 6 lists; the CHAR-05 and CHAR-08 paragraphs as Step 6 says; "Still to do" drops CHAR-29. Integration points: the population row as Step 6 says. Not the LOD table, "Risks and open questions", Design decisions, Human review required or the Definition of done boxes |
| `docs/game-engine/modules/core/runtime-kernel.md` | The "Review (population tiers, CHAR-29)" paragraph after the CHAR-07 one, as Step 6 says |
| `docs/game-engine/modules/game-ai/population.md` | Unchanged (R13) |
| `docs/game-engine/modules/rendering/character-rendering.settings.ron`, population's settings file | Unchanged |
| `progress.md` | Status row 19: append ", population tiers: ECS characters and crowd bodies take their LOD table row from population's tier through `euc_client`'s `client.population_tiers`, and a Minimal pedestrian's crowd body is an impostor at any distance (CHAR-29, review)"; in its last cell, "population tiers (CHAR-29), " is removed. Section 19: a Done bullet saying the same. The P5 To do line drops "population tiers on characters (CHAR-29), ". Matrix row 67 is unchanged |
| `docs/what-to-use.md` | The "Hundreds of animated background people in a 3D world" row gains: "; with population, `euc_client::install_population_tiers` gives each pedestrian its LOD table row from `PopulationMember.tier` (a game marks its pawn `CharacterTier::Player`, and pins Minimal pedestrians with `AnimLodPin(AnimLod::PhaseOnly)` in its `MemberHooks` so they stay crowd bodies) (CHAR-29)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D characters or population (as CHAR-07, CHAR-08 and CHAR-25 ruled) |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Another crate or a protected file must change.** The tiers cannot reach the draw without
   changing one of these:
   - `euc_population`, `euc_animation`, `euc_ecs`, `euc_geometry`, `euc_renderer` or
     `euc_rhi`;
   - `euc_char_render/Cargo.toml`;
   - `layers.ron`, `engine/ci` or `deny.toml`.

   Examples:
   - population's types cannot be read from `euc_client`;
   - an exclusive `Extract` system is refused or ordered differently from its siblings.
2. **The dependency does not fit.** Any of these fails because of the new edge, and a fix
   would mean a non-default feature or a ci step:
   - `check-deps`, `check-server`, `check-feature-tests` or `check-lockfile`;
   - the wasm32 client step;
   - a cross build.

   Report the failure. Do not move the bridge into `euc_char_render` or `euc_population`.
3. **An existing test breaks.** Report it. Do not change the default tier, and do not edit
   that test.
4. **CHAR-07, CHAR-08 or CHAR-25 moves.** Their review changes the extract, either sync,
   `decide`, the form switch or the ids, or batch 2 or 3 is split so one leaves the stack.
   CHAR-29 is provisional on CHAR-07 and CHAR-08, and sits on CHAR-25's code.
5. **The gate wants animation changed.** A Minimal pedestrian cannot be kept a crowd body
   without the client writing `AnimLodPin`, or without a change to animation's promotion. That
   is animation's and the game's policy (R7).
6. **A number seems wrong.** The gate seems to need a changed table cell, distance, cap,
   `pop.*` setting or a new setting. That is Human review required. Record it; do not change it.
7. **An Open question blocks.** A choice would settle the spec's VAT question or animation's
   PhaseOnly clip question.
8. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Then report. Run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.

## Notes for the implementer

- **Order.** Finish the `euc_char_render` half (Steps 1 and 2) before touching `euc_client`.
  The gate lives there and needs no population at all. If the client half then hits stop
  condition 2, the character rendering half still stands, and the report says so.
- **Finding the live id.** Ids grow by one a spawn, and a form switch spawns. With one entity
  per run, the live character or member is the last id spawned (`len()` is 1). Probing `tier`
  for `Some` finds it.
- **Frame order.** `update_scene` syncs, then `decide` classifies the new member, so its first
  crowd frame already has its tier's form. That holds only once a frame has been rendered
  (`kept_main`). Render one frame before the first assertion, as `tests/ecs.rs` does.
- **The cap.** Set `r.char.lod2_cap` as `tests/crowd_impostors.rs` does. Members outside every
  kept frustum are not capped, so keep the three cap members in view.
- **The Cargo table.** Keep the native-only dependency in its own
  `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` table, and gate the module with
  both cfgs. `check-feature-tests` treats that cfg as holding on every native host.
- **Commit and PR.** One commit, `CHAR-29 Population tiers on ECS characters and crowd
  bodies`, third in stream A's batch 3, on top of 54425306. The batching ruling allows at most
  six WPs a batch. The PR section's first lines say:
  - the WP is provisional on CHAR-07 and CHAR-08 (and ANIM-11);
  - the person checks carried forward (R11);
  - the three items of R12, recorded for a person;
  - the one new crate edge, `euc_client` → `euc_population`, native only.
- **The board.** If the eucalyptus MCP server does not connect in the container, say so in the
  PR. The reviewer then updates the board.
