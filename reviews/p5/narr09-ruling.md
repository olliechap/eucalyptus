# NARR-09 expansion ruling (Decision Maker, delegated, 2026-12-18)

Asked by the stream implementer: expand the outline NARR-09 "Branching dialogue, overrides and VO"
(P5, L, depends NARR-04 and WPART-10, both done) into a full WP of about 3 to 4 agent-days for one
agent in a cloud container, with no game content. Ollie is away; the standing instruction sends
this decision here. Nothing in this ruling marks an Open section Decided (R14).

Read for this ruling, at the worktree's head 5606451a: AGENTS.md; `docs/game-engine/build/README.md`
(rules, WP format, handing over, review); the narrative build spec (Where the code stands, NARR-01
to NARR-19, module rules); the narrative module spec (Implementation status, What to build items
6 to 9 and 14 to 18, Dialogue and barks, Sequencer, Tick and frame split, API sketch, Data
formats, Integration points, Performance budgets, Testing, Task slicing steps 4 to 7, Invariants,
Known traps, Human review required, Risks and open questions, Design decisions);
`narrative-cinematics.settings.ron`; `euc_narrative` `Cargo.toml`, `src/conversation.rs`,
`src/lib.rs` (`Sequence`, `Sequencer`), `src/tracks.rs`, `src/quest.rs` (`QuestKey`,
`QuestEffect`, `QuestEvent`, `MissionJournal`, `NodeState`), `src/mission.rs`, `src/save.rs`,
`src/stream.rs`, `src/challenge/system.rs` (the pattern for an ECS host); its tests
(`conversation.rs`, `sequence.rs`, `sequence_stream.rs`, `mission.rs`, `journal_net_alloc.rs`,
`data/heist.mquest`); `euc_world` `src/layers.rs`, `src/partition.rs`, `src/types.rs` and the
WPART-10 WP; `euc_ecs` (`read_events`, `events`, resources); `euc_audio_types` and
`euc_audio::AudioEngine::post`/`stop`; `euc_behavior/src/actions.rs` (`BrainActions`), the
behaviour spec (barks, `IntentGate`) and build spec (BEH-15, BEH-27); the population spec
(Overrides) and build spec (POP-08); the animation build spec (ANIM-12); `engine/layers.ron`;
`progress.md` (status row, matrix row 37, section 37); `docs/guide/` (README, `audio.md`, `ui.md`)
and the `make-a-game` skill; `reviews/p5/beh11-ruling.md` (format).

## What the code has, and the gaps that shape the ruling

1. **Conversations (NARR-04).** `conversation::DialogueGraph` (version 1 RON) has three node
   kinds addressed by index: `Line`, `Choice` (options with `next`, a default, a timeout) and
   `Event` (a name). `DialogueRunner` plays one foreground conversation and a bark queue on the
   tick, with no world access, and raises `DialogueEvent`s (`Subtitle`, `Voice`, `Choices`,
   `Event`, `Finished`). There are no condition nodes, no per-node line variants, no conditional
   options, no choice ids, and nothing reads game or mission state. Barks draw by weight on the
   `narrative.bark` stream of the seed. The spec's `.mdlgb` cook, visemes, utility-scored barks,
   `bench_barks` and the mission integration test are all listed as not done.
2. **Nothing runs dialogue or sequences in the ECS.** There is no system, resource or event impl
   for `DialogueRunner`, `DialogueEvent`, `Sequencer` or `SequenceEvent`. A dialogue choice cannot
   answer a quest branch, and `QuestEvent::DialogueFinished` (a quest predicate since NARR-02) has
   no sender. `QuestEffect::StartSequence(QuestKey)` has no receiver.
3. **Voice.** A line carries an optional `SoundEventId`; the runner raises `Voice { event,
   speaker }` a subtitle lead after the subtitle. The event does not say which line it is, so a
   client's audio bridge cannot stop it, and the runner never says when a voiced line is cut: a
   conversation that cuts a bark leaves the bark's voice playing in the mixer. Module rule 2 and
   NAR-D7 forbid `euc_audio` in this crate, so playback itself is a game's (or a client bridge's)
   call to `AudioEngine::post` and `stop`. The mixer must never drive line timing (servers have no
   mixer); timing is the authored `duration_s`.
4. **Lipsync.** Animation has no `LipsyncLine` or `VisemeClip` yet (ANIM-12, todo). The spec's
   "Lipsync entry point" risk is still open.
5. **Overrides.** `QuestEffect::PushOverride(QuestKey)` and `SetLayer` are sent as ECS events by
   the mission system, and nothing applies either. There is no pop: nothing ends an override on
   skip, fail or end, which is the spec's gate for task-slicing step 6 and a named Known trap.
6. **Data layers (WPART-10, done).** `euc_world::DataLayerTable` has `by_name`, `state`,
   `set_state` (an override on a conditioned layer), `is_overridden`, `clear_override`, and a
   client refuses `set_state` on a replicated layer. `WorldPartition` is not an ECS resource; the
   game owns it and exposes the table through `layers_mut()`. `euc_narrative` already depends on
   `euc_world`, so applying layer states needs no new edge.
7. **Population.** `euc_population` has no `PopulationOverride` or `PopulationOverrides`: they are
   in its spec's API sketch and in POP-08 (outline, P5, depends POP-06). NARR-09 cannot push real
   population overrides without waiting on that chain.
8. **Behaviour.** `BrainActions` has no bark field; BEH-27 (todo) adds `BrainActions::bark`, the
   key behaviour sets for narrative to play. `IntentGate` is BEH-15 (todo) and belongs to NARR-11.
9. **The journal is the only progress (NAR-D1).** `MissionJournal::node(graph, id)` and
   `QuestGraph::nodes`/`effects` are public, so which `PushOverride` effects belong to latched
   nodes can be derived from the journal at any time, including after a restore, a retry or a
   save load, with no second saved state.
10. **Events lag one run.** `World::read_events` and `World::events` return the previous run's
    events. `World::events` iterates without allocating (BEH-20).
11. **Settings.** 11 keys, 4 live. `narrative.skip_enabled` (Toggle, default true, phase 5) is not
    read anywhere.
12. **Docs.** No `docs/guide/` page covers dialogue, missions or cinematics; `ui.md` mentions a
    dialogue choice as a modal screen. The `make-a-game` skill lists no dialogue step.

## Rulings

**R1. Scope.** NARR-09 builds, all in `euc_narrative`:
- **Branching dialogue (format version 2):** condition nodes, line variants drawn among those
  whose conditions pass, conditional choice options, choice ids that report the answer, a closed
  set of conditions over game-filled facts and the mission journal, and a reachability check.
- **Voice lines:** `Voice` events that name the line and a `VoiceChannel`, `VoiceCut` when a
  voiced line is cut, `skip_line` and `stop` on the runner.
- **An ECS host for conversations** (`narrative.dialogue`): `DialogueEvent`s as ECS events, a
  choice id answered in a conversation sent as `QuestEvent::Chose`, an event node as
  `QuestEvent::Event`, a finished conversation as `QuestEvent::DialogueFinished`.
- **An ECS host for sequences** (`narrative.sequence`): `StartSequence` effects played from a
  game-filled library, `SequenceEvent`s as ECS events, skip honouring `narrative.skip_enabled`.
- **Scene overrides** (`narrative.scene`): named override sets (data layer states and population
  profile names), claimed by the mission (derived from the journal), by the playing sequence and
  by the game; resolved by a fixed precedence; popped on end, skip and fail; applied to a
  `DataLayerTable` with each layer's state before the claim put back; population claims reported
  as events.
- **The spec's integration test** (trigger, objective, dialogue choice, checkpoint, reload) and
  the step-6 gate (overrides pop on skip and fail), plus an allocation test for the idle path.

**R2. Cut and filed (new outlines below).**
- The `.mdlgb` cook, the missing-`LocKey` cook check and a `narrative_validate_dialogues` tool:
  **NARR-20**.
- Lipsync (`LipsyncLine` on the speaker): **NARR-21**, after ANIM-12.
- Real population overrides through `euc_population::PopulationOverrides`: **NARR-22**, after
  POP-08. Until then the population half of a scene override is `SceneChange::Population` events a
  game may act on.
- Line priority, bark preemption, utility-scored barks, `bench_barks`, and playing behaviour's
  `BrainActions::bark`: **NARR-23**, after BEH-27.
- Not filed, and not built here: saving a conversation part way (a load starts with none
  running; a conversation is a beat, not progress), replicating the active line id (already
  listed as not built under NARR-07), pausing sequence time, mission-level skip, and applying
  `QuestEffect::SetLayer`, `GiveItem` and `SetTag` (the spec's `NarrativePlugin`). These stay in
  the module spec's "Still to do".

**R3. Dialogue format version 2.** `DIALOGUE_VERSION` becomes 2. Version 1 files load and play
exactly as before. Nodes stay addressed by index. New, all with serde defaults so a version 1 file
needs none of them:
- `DialogueNode::Condition { arms: Vec<ConditionArm>, otherwise: Option<u32> }`: takes the first
  arm whose `when` holds, else `otherwise`; it does not wait.
- `DialogueNode::Lines { variants: Vec<LineVariant>, next: Option<u32> }`: one line said, drawn
  among the variants whose `when` holds (R5). If none holds, the node is passed over to `next`
  without waiting and nothing is said.
- `DialogueNode::Choice` gains `id: Option<ChoiceId>`; `ChoiceOption` gains
  `when: Option<DialogueCondition>`. An option whose `when` does not hold when the choice opens is
  not offered and cannot be chosen. Visibility is decided once, when the choice opens.
- `DialogueLine` gains `channel: VoiceChannel` (default `Spoken`).

A version 1 file that uses any of these (a `Lines` or `Condition` node, a choice `id`, an option
`when`, a channel other than `Spoken`) is refused, naming the node. Graph checks added for
version 2, all `NarrativeError::Invalid` naming the graph and node index, never a panic:
- every node reachable from `start` over all edges (line, option, arm, `otherwise`, `next`);
- `Lines`: 1 to `MAX_VARIANTS` (16) variants, each line with a positive finite duration, each
  weight finite and above 0;
- `Condition`: 1 to `MAX_ARMS` (16) arms;
- every condition: depth at most `MAX_CONDITION_DEPTH` (8), `All` and `Any` not empty;
- a choice's default option has no `when` (so a timeout always has an answer); choice ids
  unique within the graph;
- line ids unique within the graph across `Line` nodes and variants (version 2 only; version 1 is
  not checked, so existing files keep loading).

**R4. Conditions and facts.** The closed set is `DialogueCondition`:
`Fact { key, cmp, value }` (an `i64` fact the game fills: tags as 0 or 1, item counts, clock and
weather windows as flags, blackboard values; a missing fact reads 0), `Objective { id, state }`,
`Mission(MissionState)`, `Chose { choice, option }`, `All`, `Any`, `Not`. They read a
`DialogueFacts` trait, never the world directly. `Objective`, `Mission` and `Chose` with nothing
to read (no journal, no answer) are false. `Chose` reads this conversation's own answers first,
then the facts (the journal's `choices`, last answer wins). New predicates are new enum variants
in a later WP, never strings. `FactTable` (a `BTreeMap<QuestKey, i64>` resource) is the game's;
narrative never writes it. `WorldFacts` reads the `FactTable` and `MissionJournal` resources.

**R5. Determinism.** Variant draws use a second stream, `narrative.dialogue`, of the runner's
seed, so barks and conversations never move each other's draws (the existing `narrative.bark`
stream and its seeded-draw test are unchanged). A draw happens only when two or more variants
pass; with one passing it is said and the stream is not advanced. The draw is the bark draw's
arithmetic (`f32` weights, cumulative, first past the pick). Conditions are pure. Same seed, same
facts, same `choose` calls at the same ticks give the same events, line ids and choice ids. The
scene resolution iterates in owner order then authored order and diffs `BTreeMap`s. No
`HashMap`, clock or unseeded RNG in new code (the crate's clippy lints already deny them).

**R6. Voice lines.** `DialogueEvent::Voice` gains `line: u32` and `channel: VoiceChannel`
(`Spoken` on the speaker's emitter, or 2D without one; `Radio`, `Phone` and `Narration`, which a
bridge plays on its own buses, usually 2D). New `DialogueEvent::VoiceCut { line, speaker }` is
raised when a line whose `Voice` was already raised stops before its end: a conversation starting
over a bark, `skip_line`, `stop`. It is not raised for a line that ends normally, nor for a line
cut before its voice was due (nothing was posted). `skip_line(facts)` ends the foreground line
now and enters its `next`; it does nothing with a choice open. `stop()` ends the conversation now
and raises `DialogueEvent::Stopped { name }`, not `Finished` (a stopped conversation does not
count as finished for missions). Line timing stays the authored duration; nothing reads the
mixer. `Choices` becomes `{ options, indices, default }`: the offered options' text, each one's
authored index, and the default's authored index; `choose` takes an authored index.

**R7. Conversations in the world.** `Conversations` (resource: a `DialogueRunner` and the tick
rate) and `FactTable` (resource) are inserted by the game. `add_dialogue_system` adds
`narrative.dialogue`, which each run advances the runner by `1 / tick_hz` with `WorldFacts`,
sends every `DialogueEvent` as an ECS event in order, and also sends:
`Chose { choice, option }` as `QuestEvent::Chose { choice, option }` (a timeout's default counts);
`Event(name)` as `QuestEvent::Event(QuestKey::from_name(name))`; `Finished { name }` as
`QuestEvent::DialogueFinished(QuestKey::from_name(name))`. `start_conversation` and
`choose_in_conversation` call the runner with `WorldFacts`; their events go out on the next
system run. When the runner is idle (no conversation, no bark playing or queued, no events
waiting) the system only advances its clock, through `resource_mut`, allocating nothing.

**R8. Sequences in the world.** `ActiveSequence` (resource: a `Sequencer`, `SequenceSettings`,
the tick rate, who started it, a `missing` count) and `SequenceLibrary` (resource: sequences by
`QuestKey::from_name(&sequence.name)`) are inserted by the game. `add_sequence_system` adds
`narrative.sequence`, which each run:
1. plays the last `QuestEffect::StartSequence(key)` of the previous run's events from the library
   (started by the mission); an earlier one in the same run is replaced at once and never ticked;
   a key the library lacks adds 1 to `missing` and logs one `tracing::warn!` naming the key, and
   whatever plays keeps playing;
2. stops, without firing anything more, a sequence the mission started when the
   `MissionJournal` resource is gone or its state is `Failed`; a mission that succeeds lets its
   sequence play on (an ending beat);
3. advances the sequencer by `1 / tick_hz` and sends each `SequenceEvent` as an ECS event, and
   each `SequenceEvent::Effect(effect)` also as a `QuestEffect` event (the "same effect enum as
   quest nodes"). A `StartSequence` effect on a sequence's own track therefore replaces it on the
   next run.

`play_sequence(world, seq)` plays a sequence started by the game; it replaces whatever plays.
`skip_sequence(world)` calls `Sequencer::skip_to_checkpoint` and returns true, or returns false
when nothing plays or `narrative.skip_enabled` is off. `Sequencer::sequence()` is added so the
scene system can read the playing sequence's overrides.

**R9. Sequence format version 3.** `SEQUENCE_VERSION` becomes 3. `Sequence` gains
`overrides: Vec<QuestKey>` (serde default empty): the named scene overrides that hold while it
plays. A version 1 or 2 file with a non-empty `overrides` is refused. Version 1 and 2 files load
as before.

**R10. Scene overrides.** A named override is a `SceneOverrideDef { name, layers, population }`:
`layers` are `LayerOverride { layer: QuestKey, state: LayerState }` (the layer by name, hashed as
`QuestKey::from_name` of `DataLayer::name`), `population` are population profile names. They load
from a versioned `.mscene` RON (`SceneOverrideSource { version: 1, overrides }`) into a
`SceneOverrideLibrary` resource. Refused, naming the set: a newer version, an empty or repeated
name, more than `MAX_LAYER_OVERRIDES` (64) layers, a layer named twice in one set, more than
`MAX_POPULATION_OVERRIDES` (16) population names. `QuestEffect::PushOverride(key)` names one of
these sets: its doc comment changes from "a population override" to "a named scene override (data
layer states and population profiles)". This is the existing effect kind, not a new one.

Claims, by owner (`OverrideOwner`, ordered `Game(slot)` < `Mission` < `Sequence`):
- **Mission:** while the `MissionJournal` is `Active`, the `PushOverride` keys of every latched
  node of `MissionDirector::graph`, in ascending node id, each node's effects in authored order.
  Derived from the journal every time, so a fail, a success, a retry to a checkpoint, a restore
  and a save load all land on the right set with no saved state of their own (NAR-D1).
- **Sequence:** the playing sequence's `overrides`, while it plays.
- **Game:** `SceneOverrides::claim(slot, keys)` and `release(slot)`, for beats a game runs itself.

Resolution: walk the claims in owner order (game slots ascending), then authored order; each known
set's layer states overwrite earlier ones for the same layer (so a sequence beats the mission,
which beats the game, and a later entry beats an earlier one); population names are the union in
first-claim order. Unknown set names are listed in `unknown()` (sorted, no repeats) and skipped.
`add_scene_system` adds `narrative.scene`, which compares the current claims with the claims it
last resolved, element by element, without allocating; on a difference it resolves again and
sends `SceneChange` events for the difference: `Layer { layer, state: Some(_) }` for a new or
changed layer, `Layer { layer, state: None }` for a released one, in layer key order; then
`Population { name, on: false }`, then `on: true`, each in name key order.

**R11. Applying layers.** `SceneOverrides::apply_layers(&mut self, table: &mut DataLayerTable,
tick)` makes the table follow the resolved layers and returns a `LayerApply`. It changes only
what differs from what it last applied, so a second call with no change does nothing. When a
layer is first claimed it records the layer's state and whether it was already overridden, then
calls `set_state`. On release it puts the layer back: an already-overridden or `Manual` layer gets
its recorded state through `set_state`; any other conditioned layer gets `clear_override` (its
condition decides again at the next `evaluate`). A layer name the table does not have goes to
`LayerApply::unknown`; a `set_state` the table refuses (a replicated layer on a client) goes to
`LayerApply::refused` with the error text, and the rest still apply. It does not fight a layer
changed by someone else while claimed: it acts only when its own desired state changes. The game
calls it where it owns the partition: `scene.apply_layers(partition.layers_mut(), tick)`.

**R12. Settings.** `narrative.skip_enabled` gets `live: true`, read by
`SequenceSettings::from_settings` (and `from_values`, the `DialogueSettings` pattern) and obeyed
by `skip_sequence`. No setting is added. `MAX_VARIANTS`, `MAX_ARMS`, `MAX_CONDITION_DEPTH`,
`MAX_LAYER_OVERRIDES` and `MAX_POPULATION_OVERRIDES` are data limits, not settings.
`narrative.max_speakers`, `max_missions`, `prefetch_wait_s`, the `dynamic.*` keys and
`debug.journal` stay not live. `cargo run -p xtask -- check-settings` must pass.

**R13. Tests and gates.** The tests in the WP. Two choices:
- The spec's integration row asks for a journal hash that "matches the approved golden". This WP
  instead asserts that the run which saves and reloads at the checkpoint ends with the same
  journal hash as the run that never stopped, and prints the hash. No new golden file and no
  protected path: the equality is the stronger check and needs no person's approval. NARR-20's
  cooked-bytes golden is where a person approves bytes.
- An allocation test in its own binary (`harness = false`, the `journal_net_alloc.rs` method):
  the three new systems on idle ticks allocate nothing beyond an empty schedule's own.

Every test runs in a debug build in seconds (graphs of at most 24 nodes, worlds of a few
entities); none needs a GPU, window, audio device or network.

**R14. Open sections.** Nothing here decides an Open item. "Lipsync entry point" stays open
(NARR-21 waits on ANIM-12). "Co-op choice conflicts" is untouched: conversations here are one
runner in one world, and choices go to the one journal the server owns. "`QuestHook` versus
scripting" is untouched. The PR must not edit "Risks and open questions", Design decisions or the
Definition of done boxes, and must not mark anything Decided.

**R15. Layers and dependencies.** No new crate, crate edge or third-party dependency. Used:
`euc_world` (already a dependency) for `DataLayerTable`, `LayerState`, `DataLayerId`;
`euc_ecs` for resources, systems and events; `tracing` (already a dependency). `euc_audio`,
`euc_population`, `euc_behavior` and `euc_animation` are not added. `Cargo.toml` changes only by
one `[[test]] name = "scene_alloc" harness = false` entry.

**R16. Docs.** As listed at the end. The PR adds a short guide page `docs/guide/dialogue.md`:
this WP is the first that gives a game a whole dialogue path (conversations in the world, choices
into missions, voice events, scene overrides), and the guide exists so games stop rebuilding what
the engine has.

## The full WP (replaces the NARR-09 outline in `docs/game-engine/build/gameplay/narrative-cinematics.md`)

````markdown
### NARR-09 Branching dialogue, overrides and VO

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NARR-04, WPART-10 | todo |

**Goal.** Conversations branch on game and mission state: condition nodes, line variants drawn
among those whose conditions pass, options offered only when their condition holds, and choice
ids whose answers reach the mission as `QuestEvent::Chose`. Voice events name their line and
channel, and a voiced line that is cut says so, so a client's audio bridge can stop it.
Conversations and sequences run in the world as systems, and a mission's `StartSequence` plays.
Named scene overrides (data layer states and population profiles) hold while the mission or a
sequence claims them and pop on end, skip and fail, with each layer's earlier state put back.
Ruling: `reviews/p5/narr09-ruling.md` (R1 to R16).

**Read first.** `reviews/p5/narr09-ruling.md`. Module spec: What to build items 6, 8, 14, 15 and
16; "Dialogue and barks"; "Sequencer"; "Tick and frame split"; the API sketch (Dialogue,
Sequencer); Data formats (dialogue source, sequence source, CVars); Integration points
(world-partition, population, audio-engine); Testing (Integration, Determinism); Task slicing
steps 4 to 6; Invariants 1, 4, 6 and 7; Known traps (popping overrides on skip). Code:
`euc_narrative` `src/conversation.rs` (all of it), `src/lib.rs` (`Sequence`, `Sequencer`),
`src/tracks.rs` (`Track`, `SequenceEvent`, `fire`), `src/quest.rs` (`QuestKey` and its serde,
`QuestEffect`, `QuestEvent`, `MissionState`, `ObjectiveState`, `MissionJournal::node`,
`QuestGraph::nodes`, `effects`), `src/mission.rs` (`MissionDirector`, `start_mission`,
`retry_mission`, the system pattern), `src/save.rs` (`JournalSaves`), `src/challenge/system.rs`
(an ECS host), `src/runner.rs` (`journal_hash`); tests `conversation.rs`, `sequence.rs`,
`mission.rs`, `journal_save.rs`, `journal_net_alloc.rs` (the counting method),
`data/heist.mquest`. `euc_world` `src/layers.rs` (`DataLayerTable`: `by_name`, `iter`, `state`,
`set_state`, `is_overridden`, `clear_override`, `evaluate`; `LayerCondition::Manual`;
`PartitionRole`), `src/types.rs` (`LayerState`, `DataLayerId`). `euc_ecs` `World::events`,
`read_events`, `resource_mut`, `remove_resource`. `euc_audio::AudioEngine::post` and `stop` (for
the guide page only).

**Change.** `euc_narrative` only, plus docs:
- `src/conversation.rs`: format version 2 (R3), `VoiceChannel`, the new node kinds and fields,
  the checks, the runner's `_with` entry points, `skip_line`, `stop`, `is_idle`, `answers`, the
  `narrative.dialogue` stream, the event changes (R6); `mod condition; mod system;`.
- `src/conversation/condition.rs` (new): `DialogueCondition`, `Cmp`, `DialogueFacts`, `NoFacts`,
  `FactTable`, `WorldFacts`.
- `src/conversation/system.rs` (new): `Conversations`, `add_dialogue_system`,
  `start_conversation`, `choose_in_conversation`, `DIALOGUE_SYSTEM`, `impl Event for
  DialogueEvent`.
- `src/scene.rs` (new): the override sets and library, `OverrideOwner`, `SceneOverrides`,
  `SceneChange`, `LayerApply`, `apply_layers`; `mod system;`.
- `src/scene/system.rs` (new): `SequenceLibrary`, `ActiveSequence`, `SequenceSettings`,
  `SequenceStarter`, `add_sequence_system`, `play_sequence`, `skip_sequence`, `add_scene_system`,
  `SEQUENCE_SYSTEM`, `SCENE_SYSTEM`, `impl Event for SequenceEvent`.
- `src/lib.rs`: `pub mod scene;`, `SEQUENCE_VERSION` 3, `Sequence::overrides`, its check,
  `Sequencer::sequence`.
- `src/quest.rs`: the doc comment of `QuestEffect::PushOverride` only (R10).
- `Cargo.toml`: `[[test]] name = "scene_alloc"`, `harness = false`. Nothing else.
- Tests: new `tests/dialogue_graph.rs`, `tests/scene.rs`, `tests/dialogue_mission.rs`,
  `tests/scene_alloc.rs`; edited `tests/conversation.rs` (new fields in struct literals, the new
  `Voice` and `Choices` shapes, `VoiceCut` where a conversation now cuts a voiced bark; no
  assertion removed), `tests/sequence.rs` and `tests/sequence_stream.rs` (`overrides` in struct
  literals), the unit tests in `src/lib.rs` if they build a `Sequence` literally.
- Settings: `narrative.skip_enabled` gets `live: true`.
- Docs as Steps 9 lists.

No new crate, crate edge, third-party dependency or golden. No baseline or protected path.

**API.**

```rust
// conversation.rs
pub const DIALOGUE_VERSION: u16 = 2;
pub const MAX_VARIANTS: usize = 16;
pub const MAX_ARMS: usize = 16;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceChannel { #[default] Spoken, Radio, Phone, Narration }
pub struct DialogueLine {
    pub id: u32, pub speaker: SpeakerId, pub text: LocKey,
    #[serde(default)] pub voice: Option<SoundEventId>, pub duration_s: f32,
    #[serde(default)] pub channel: VoiceChannel,                       // new
}
pub struct ChoiceOption {
    pub text: LocKey, pub next: Option<u32>,
    #[serde(default)] pub when: Option<DialogueCondition>,             // new
}
pub struct LineVariant {
    pub line: DialogueLine,
    #[serde(default = "one")] pub weight: f32,
    #[serde(default)] pub when: Option<DialogueCondition>,
}
pub struct ConditionArm { pub when: DialogueCondition, pub next: Option<u32> }
pub enum DialogueNode {
    Line { line: DialogueLine, next: Option<u32> },
    Lines { variants: Vec<LineVariant>, next: Option<u32> },            // new
    Choice { #[serde(default)] id: Option<ChoiceId>, options: Vec<ChoiceOption>, default: usize,
             #[serde(default)] timeout_s: f32 },                        // `id` new
    Condition { arms: Vec<ConditionArm>, #[serde(default)] otherwise: Option<u32> },  // new
    Event { name: String, next: Option<u32> },
}
pub enum DialogueEvent {
    Subtitle(SubtitleLine),
    Voice { event: SoundEventId, speaker: Option<Entity>, line: u32, channel: VoiceChannel },
    VoiceCut { line: u32, speaker: Option<Entity> },                   // new
    Choices { options: Vec<LocKey>, indices: Vec<u32>, default: usize },  // `indices` new
    Chose { choice: ChoiceId, option: u32 },                           // new
    Event(String),
    Finished { name: String },
    Stopped { name: String },                                          // new
}
impl DialogueRunner {
    // `start`, `choose` and `tick` keep their signatures and call these with `&NoFacts`.
    pub fn start_with(&mut self, graph: Arc<DialogueGraph>, cast: &[(SpeakerId, Entity)],
        facts: &dyn DialogueFacts) -> Result<(), NarrativeError>;
    pub fn choose_with(&mut self, index: usize, facts: &dyn DialogueFacts)
        -> Result<(), NarrativeError>;                                 // authored index
    pub fn tick_with(&mut self, dt_s: f64, facts: &dyn DialogueFacts);
    pub fn skip_line(&mut self, facts: &dyn DialogueFacts) -> bool;
    pub fn stop(&mut self) -> bool;
    pub fn is_idle(&self) -> bool;
    /// This conversation's answers to choices with ids, in order.
    pub fn answers(&self) -> &[(ChoiceId, u32)];
}

// conversation/condition.rs (re-exported from conversation)
pub const MAX_CONDITION_DEPTH: usize = 8;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmp { Eq, Ne, Lt, Le, Gt, Ge }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DialogueCondition {
    Fact { key: QuestKey, cmp: Cmp, value: i64 },
    Objective { id: ObjectiveId, state: ObjectiveState },
    Mission(MissionState),
    Chose { choice: ChoiceId, option: u32 },
    All(Vec<DialogueCondition>),
    Any(Vec<DialogueCondition>),
    Not(Box<DialogueCondition>),
}
impl DialogueCondition {
    pub fn holds(&self, facts: &dyn DialogueFacts) -> bool;
    pub fn depth(&self) -> usize;                                      // a leaf is 1
}
pub trait DialogueFacts {
    fn fact(&self, key: QuestKey) -> Option<i64>;                      // None reads as 0
    fn objective(&self, id: ObjectiveId) -> Option<ObjectiveState>;
    fn mission(&self) -> Option<MissionState>;
    fn chose(&self, choice: ChoiceId) -> Option<u32>;
}
pub struct NoFacts;                                                    // every answer None
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FactTable { /* BTreeMap<QuestKey, i64> */ }                 // Resource
impl FactTable {
    pub fn set(&mut self, key: QuestKey, value: i64);
    pub fn get(&self, key: QuestKey) -> Option<i64>;
    pub fn remove(&mut self, key: QuestKey) -> Option<i64>;
    pub fn iter(&self) -> impl Iterator<Item = (QuestKey, i64)> + '_;
}
impl DialogueFacts for FactTable { /* facts only */ }
pub struct WorldFacts<'a> { pub table: Option<&'a FactTable>, pub journal: Option<&'a MissionJournal> }
impl DialogueFacts for WorldFacts<'_> { /* facts from the table; the rest from the journal */ }

// conversation/system.rs (re-exported from conversation)
pub const DIALOGUE_SYSTEM: &str = "narrative.dialogue";
pub struct Conversations { pub runner: DialogueRunner /* , tick_hz, kept buffer */ }  // Resource
impl Conversations { pub fn new(runner: DialogueRunner, tick_hz: u32) -> Self; }
impl Event for DialogueEvent {}
pub fn add_dialogue_system(world: &mut World);
pub fn start_conversation(world: &mut World, graph: Arc<DialogueGraph>,
    cast: &[(SpeakerId, Entity)]) -> Result<(), NarrativeError>;
pub fn choose_in_conversation(world: &mut World, index: usize) -> Result<(), NarrativeError>;

// scene.rs
pub const SCENE_OVERRIDES_VERSION: u16 = 1;
pub const MAX_LAYER_OVERRIDES: usize = 64;
pub const MAX_POPULATION_OVERRIDES: usize = 16;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerOverride { pub layer: QuestKey, pub state: LayerState }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneOverrideDef {
    pub name: String,
    #[serde(default)] pub layers: Vec<LayerOverride>,
    #[serde(default)] pub population: Vec<QuestKey>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneOverrideSource { pub version: u16, pub overrides: Vec<SceneOverrideDef> }  // `.mscene`
#[derive(Clone, Debug, Default)]
pub struct SceneOverrideLibrary { /* BTreeMap<QuestKey, SceneOverrideDef> */ }  // Resource
impl SceneOverrideLibrary {
    pub fn from_ron(text: &str) -> Result<Self, NarrativeError>;
    pub fn to_ron(&self) -> Result<String, NarrativeError>;
    pub fn insert(&mut self, def: SceneOverrideDef) -> Result<(), NarrativeError>;
    pub fn get(&self, key: QuestKey) -> Option<&SceneOverrideDef>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OverrideOwner { Game(u32), Mission, Sequence }
#[derive(Clone, Debug, PartialEq)]
pub enum SceneChange {                                                 // Event
    Layer { layer: QuestKey, state: Option<LayerState> },              // None: released
    Population { name: QuestKey, on: bool },
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerApply { pub set: u32, pub restored: u32, pub unknown: Vec<QuestKey>,
                        pub refused: Vec<(QuestKey, String)> }
#[derive(Debug, Default)]
pub struct SceneOverrides { /* claims, resolved layers and population, baselines, caches */ }  // Resource
impl SceneOverrides {
    pub fn claim(&mut self, slot: u32, overrides: &[QuestKey]);        // replaces that slot's claim
    pub fn release(&mut self, slot: u32);
    pub fn claims(&self) -> &[(OverrideOwner, QuestKey)];              // as last resolved
    pub fn layer(&self, layer: QuestKey) -> Option<LayerState>;        // resolved
    pub fn layers(&self) -> impl Iterator<Item = (QuestKey, LayerState)> + '_;  // key order
    pub fn population(&self) -> &[QuestKey];                          // first-claim order
    pub fn unknown(&self) -> &[QuestKey];
    pub fn apply_layers(&mut self, table: &mut DataLayerTable, tick: u64) -> LayerApply;
}
/// The mission's claims: `PushOverride` keys of latched nodes while the journal is Active.
pub fn mission_overrides(graph: &QuestGraph, journal: &MissionJournal, out: &mut Vec<QuestKey>);

// scene/system.rs (re-exported from scene)
pub const SEQUENCE_SYSTEM: &str = "narrative.sequence";
pub const SCENE_SYSTEM: &str = "narrative.scene";
pub const SETTING_SKIP_ENABLED: &str = "narrative.skip_enabled";
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SequenceSettings { pub skip_enabled: bool }                 // default true
impl SequenceSettings {
    pub fn from_settings(values: &Resolved) -> Self;
    pub fn from_values(get: impl Fn(&str) -> Option<SettingValue>) -> Self;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequenceStarter { Game, Mission }
#[derive(Clone, Debug, Default)]
pub struct SequenceLibrary { /* BTreeMap<QuestKey, Arc<Sequence>> */ }  // Resource
impl SequenceLibrary { pub fn insert(&mut self, seq: Arc<Sequence>); pub fn get(&self, key: QuestKey) -> Option<&Arc<Sequence>>; }
pub struct ActiveSequence { pub sequencer: Sequencer, pub settings: SequenceSettings /* , … */ }  // Resource
impl ActiveSequence {
    pub fn new(tick_hz: u32, settings: SequenceSettings) -> Self;
    pub fn started_by(&self) -> Option<SequenceStarter>;
    pub fn missing(&self) -> u32;
}
impl Event for SequenceEvent {}
pub fn add_sequence_system(world: &mut World);
pub fn add_scene_system(world: &mut World);
pub fn play_sequence(world: &mut World, seq: Arc<Sequence>) -> Result<(), NarrativeError>;  // no ActiveSequence: Err
pub fn skip_sequence(world: &mut World) -> bool;

// lib.rs
pub const SEQUENCE_VERSION: u16 = 3;
pub struct Sequence { /* … */ #[serde(default)] pub overrides: Vec<QuestKey> }
impl Sequencer { pub fn sequence(&self) -> Option<&Arc<Sequence>>; }
```

If a serde spelling must differ (for example a default on an enum variant's field), change the
spelling, not the meaning, and say so in the PR.

**Steps.**
1. **Conditions** (`condition.rs`): the enum, `Cmp`, `holds` (missing fact is 0; `Objective`,
   `Mission`, `Chose` with nothing to read are false; `All` of nothing is unreachable because the
   check refuses it), `depth`, the facts trait, `NoFacts`, `FactTable`, `WorldFacts` (`chose` is
   the journal's last answer for that choice).
2. **Format** (`conversation.rs`): the new kinds and fields with serde defaults; `validate` does
   R3's checks in order (version features, then per node, then reachability by an index BFS with a
   `Vec<bool>`, no `petgraph`). Every refusal is `NarrativeError::Invalid` naming the graph and
   node index, or `BadVersion`.
3. **Runner.** Keep one `enter` loop. `Condition` and an all-failing `Lines` do not wait, so they
   count toward the existing one-visit-per-node guard that ends a loop of non-waiting nodes.
   `Lines` draws (R5) from a `narrative.dialogue` stream created in `new`. A choice evaluates each
   option's `when` once on opening, raises `Choices { options, indices, default }`, and keeps the
   offered indices; `choose_with` refuses a hidden or out-of-range index; an answer to a choice
   with an id is appended to `answers` and raised as `Chose` before the next node is entered (a
   timeout's default too). `answers` clears when a conversation starts. Track whether the playing
   line's voice was raised, so `VoiceCut` is raised exactly when R6 says. `start_with` raises
   `VoiceCut` for a playing bark whose voice was raised, then drops the queue (as now).
   `skip_line`, `stop` and `is_idle` as R6 and R7 say. `Voice` for barks carries the bark
   line's id and channel.
4. **Dialogue system** (`conversation/system.rs`) as R7. The busy path takes `Conversations` out
   of the world (`remove_resource`), ticks with `WorldFacts` over the `FactTable` and
   `MissionJournal` resources, drains into a kept buffer, puts it back, then sends the events and
   their quest events in order. The idle path only calls `runner.tick` through `resource_mut`.
5. **Sequence format** (`lib.rs`): version 3, `overrides`, the version check, `Sequencer::sequence`.
6. **Override sets** (`scene.rs`): the defs, `SceneOverrideSource` and its checks (R10), the
   library, `mission_overrides`.
7. **Scene and sequence systems** (`scene/system.rs`):
   - `narrative.sequence` as R8. It reads `QuestEffect`s with `World::events` (no copy) to find
     the last `StartSequence` key, then works on `ActiveSequence` through `resource_mut`; it
     drains into a kept buffer and sends after.
   - `narrative.scene` as R10. Pass 1, all shared borrows: walk the claims the world has now (the
     resource's game claims; `mission_overrides`' keys, read through a per-graph cache of the
     nodes that have `PushOverride` effects, built when the graph's content hash changes; the
     playing sequence's `overrides`) in owner order, and compare with the last resolved claims
     element by element. Equal: return, nothing allocated. Different (or the cache is stale):
     take `SceneOverrides` out, rebuild claims and resolution, compute the `SceneChange`s, put it
     back, send them.
   - `apply_layers` as R11. It builds the name-to-id map from `table.iter()`
     (`QuestKey::from_name(&layer.name)`) on each call that has work to do.
   - The systems run in the order the game adds them; the guide and rustdoc say: mission, then
     dialogue, then sequence, then scene. Quest events and effects reach the next system's run on
     the next tick (the ECS's one-run lag).
8. **Settings**: `SequenceSettings`, and `live: true` on `narrative.skip_enabled` (R12).
9. **Docs** (R16):
   - Module spec: a new Implementation status paragraph "Done (branching dialogue, scene
     overrides and voice lines, NARR-09)" saying what was built in the terms above, with the
     integration test's result; the NARR-04 paragraph's "Not done" drops "condition nodes" and
     "the mission integration test"; "Still to do" lists what R2 leaves and names NARR-20 to
     NARR-23; Data formats: the dialogue source at version 2 (`.mdlg`), the sequence source at
     version 3 (`overrides`), and a new `.mscene` bullet; the API sketch's Dialogue section
     (`DialogueNode` kinds as built, `DialogueCondition`, `DialogueFacts`,
     `DialogueRunner::choose(index)`, `start` with a cast) and a short Scene overrides block;
     Integration points: the population row says population claims are `SceneChange` events
     until NARR-22, the world-partition row names `SceneOverrides::apply_layers` on a
     `DataLayerTable`, the audio row names `Voice`/`VoiceCut`. Not "Risks and open questions",
     Design decisions or the Definition of done boxes.
   - Build spec: "Where the code stands" (dialogue v2 and its system, the sequence and scene
     systems, settings "11 keys, 5 live"); NARR-10 and NARR-11 Scope sentences; NARR-20 to NARR-23
     appended after NARR-19 (the ruling's texts).
   - Population build spec: POP-08 Scope sentence.
   - `progress.md`: the status row and section 37 (the ruling's list).
   - `docs/guide/dialogue.md` (new) and its row in `docs/guide/README.md`; the `make-a-game`
     skill's description gains "dialogue".

**Tests.** All in `euc_narrative`, 60 Hz, generated neutral data only (speakers, keys and
names like `speaker_a`, `line.1`, `override.street`, `layer.night`).

`tests/dialogue_graph.rs`:
- `conditions_read_facts_objectives_the_mission_and_choices`: every `Cmp` on a set and a missing
  fact (missing is 0); `Objective` and `Mission` against a started journal and against none;
  `Chose` from the conversation's answers, then from the journal, and false with neither; `All`,
  `Any`, `Not`; `depth`.
- `a_condition_node_takes_the_first_arm_that_holds_or_otherwise`: three arms where the second and
  third hold take the second; none holding takes `otherwise`; `otherwise: None` ends with
  `Finished`.
- `line_variants_draw_among_those_whose_conditions_pass`: weights 3 and 1 over 10,000 seeds pick
  the first 75% ± 1.5 points; a variant whose `when` fails is never said; with no variant passing,
  the node says nothing and the next line follows on the same tick.
- `one_passing_variant_does_not_move_the_stream`: a graph with a one-passing `Lines` node before a
  two-variant node picks, over 200 seeds, exactly what the same graph without the first node picks.
- `bark_draws_do_not_move_conversation_draws`: the same conversation with and without barks drawn
  before and between its lines says the same variants.
- `hidden_options_are_not_offered_and_cannot_be_chosen`: `Choices` lists only the offered
  options with their authored `indices`; `choose` of a hidden index is refused; visibility does
  not change when a fact changes while the choice is open.
- `a_choice_with_an_id_reports_the_answer_and_later_nodes_read_it`: `Chose { choice, option }` is
  raised for a pick and for a timeout's default, before the next node's events; a later
  `Condition` on `Chose` follows it; `answers` lists it and is empty after the next `start`.
- `voice_lines_name_their_line_and_cuts_are_reported`: `Voice` carries the line id and channel;
  a conversation starting over a bark whose voice was raised raises `VoiceCut` for it; one
  starting inside the bark's subtitle lead raises none; `skip_line` cuts a voiced line and enters
  its next; `skip_line` with a choice open returns false; `stop` raises `VoiceCut` and `Stopped`
  and no `Finished`; a line that ends normally raises no `VoiceCut`.
- `the_graph_check_refuses_bad_version_2_graphs`: one case per R3 refusal (at least 12), each an
  error naming the node, never a panic.
- `version_1_graphs_load_and_play_as_before`: the NARR-04 test graph written as version 1 RON
  loads and plays the same subtitles, choices and finish; a version 1 file using each version 2
  feature is refused.
- `same_seed_and_inputs_give_the_same_lines_and_choices`: 300 seeded random version 2 graphs (at
  most 24 nodes of every kind, random conditions to depth 3, random facts), each played twice with
  the same seed, facts and scripted `choose` ticks; the event lists are equal. Every random graph
  either passes the check or is refused; none panics.

`tests/scene.rs`:
- `override_sets_load_and_refuse_bad_ones`: a library round-trips through RON; each R10 refusal.
- `claims_resolve_by_owner_then_order`: a game claim, the mission and a sequence setting the same
  layer: the sequence wins; release the sequence: the mission wins; a later set in one owner's list
  beats an earlier one; population is the union in first-claim order; an unknown set is listed and
  skipped.
- `apply_layers_sets_and_puts_back`: on a server `DataLayerTable` with a `Manual`, a conditioned
  and a replicated layer: claiming sets each; releasing puts the `Manual` one back to its earlier
  state, clears the conditioned one's override (the next `evaluate` follows the condition), and
  puts back a layer that was already overridden before the claim; a second call with no change
  sets nothing; an unknown name is in `unknown`. On a client table the replicated layer is in
  `refused` and the others are applied.
- `scene_changes_report_layers_and_population`: the exact `SceneChange` list for a claim, a
  change and a release, in the R10 order.
- `mission_overrides_follow_the_journal`: a generated mission whose nodes push sets before and
  after a checkpoint: claims grow as nodes latch; `MissionJournal::fail` releases them all;
  `retry_mission` to the checkpoint brings back exactly the sets latched before it; a success
  releases them; a journal loaded through `JournalSaves` claims what the loaded journal has
  latched.
- `sequence_overrides_hold_while_it_plays_and_pop_on_skip`: claimed on the scene run after
  `play_sequence`; a skip to a middle checkpoint keeps them; a skip past the last checkpoint
  releases them on the next scene run; playing to the end releases them; with
  `narrative.skip_enabled` false `skip_sequence` returns false and they stay.
- `start_sequence_effects_play_from_the_library`: a mission's `StartSequence` plays the named
  sequence on the next run as started by the mission; two in one run play the last; an unknown
  key adds 1 to `missing` and plays nothing; sequence `Effect` keys arrive as `QuestEffect`
  events.
- `a_failed_mission_stops_its_sequence_and_pops_its_overrides`: a mission-started sequence stops
  on the run after the fail and fires nothing more; a game-started one plays on; a mission that
  succeeds lets its sequence finish.
- `sequences_at_version_3_round_trip_and_older_ones_load`: `overrides` round-trips; version 1 and
  2 files load; a version 2 file with `overrides` is refused.
- `skip_setting_is_read`: `SequenceSettings::from_values` with `narrative.skip_enabled` false,
  true, and absent (true).

`tests/dialogue_mission.rs` (the spec's integration row and the step-6 gate):
- `a_mission_waits_on_a_conversation_choice`: a world with the mission, dialogue, sequence and
  scene systems in that order, a `FactTable`, a `SceneOverrideLibrary` and a `SequenceLibrary`.
  A generated mission: start → an objective on `Overlap("zone.a")` → an objective on
  `DialogueFinished("talk.a")` → `Branch(choice: 7)` → option 0 a checkpoint and a node pushing
  `override.a` and starting `seq.a`; option 1 a fail. The test sends the overlap, starts the
  conversation (a line, a `Condition` on a fact, a choice with `id: Some(7)`, an `Event` node
  "talk.event"), answers option 0, and the journal follows: the event node's `QuestEvent::Event`
  arrives, the choice latches the branch, the conversation's finish completes its objective,
  the checkpoint is reached. Then it saves through gameplay's saves, loads into a fresh world and
  plays on to success. The run with the reload and a run without it end with the same
  `MissionRunner::journal_hash`-style blake3 of the journal's save bytes; the test prints it.
  The other option, in a second run, fails the mission.
- `overrides_pop_on_skip_and_fail`: the same world with a `DataLayerTable` of three generated
  layers, `apply_layers` called after each run. `override.a` (from the mission) and `seq.a`'s own
  set are applied; `skip_sequence` past the end puts `seq.a`'s layers back on the next scene run
  while the mission's stay; failing the mission (a `Killed` of the player under
  `FailRule::PlayerKilled`) puts every layer back to its state before any claim on the next scene
  run, and `SceneChange::Population { on: false }` is sent for each population name; a retry to
  the checkpoint claims `override.a` again.
- `scene_runs_are_deterministic`: the first test's run twice with the same seed; an FNV-1a 64
  hash per tick over the `Debug` text of every `DialogueEvent`, `SequenceEvent`, `SceneChange`
  and `QuestEffect` sent is identical; seed + 1 with a two-variant `Lines` node gives a different
  hash at least once over 50 seeds.

`tests/scene_alloc.rs` (`harness = false`, the `journal_net_alloc.rs` method):
`idle_scene_ticks_allocate_nothing`: after two warm-up runs, 600 runs each allocate no more than
the same number of runs of an empty schedule, in three worlds: no mission, no sequence and an idle
`Conversations`; a mission active with one latched `PushOverride` and nothing changing; and the
same with a bark cooldown running (the runner idle between barks).

**Settings.** `narrative.skip_enabled` gains `live: true` (read by
`SequenceSettings::from_settings`, obeyed by `skip_sequence`). No key added. `cargo run -p xtask
-- check-settings` passes.

**Done when.**
- `cargo test -p euc_narrative` (every test above, the existing ones unchanged in meaning)
- `cargo test -p euc_narrative --all-features`
- `cargo test -p euc_engine_mcp --test narrative` (the `narrative_*` tools unchanged)
- `cargo test -p euc_gameplay` (saves through `SaveParticipant`, unchanged)
- `cargo run -p xtask -- check-settings`, `cargo run -p xtask -- check-deps`,
  `cargo run -p xtask -- check-server`, `cargo run -p xtask -- check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check four things:
  - the NARR-04 tests still pass with only literal and shape updates, and `bark_draws_are_reproducible_from_the_seed`
    is untouched;
  - `euc_narrative/Cargo.toml`'s `[dependencies]` are unchanged;
  - nothing in `src/` reads the mixer, a clock or a `HashMap`;
  - no golden, baseline or protected path changed.

**Review.**
- Conditions read only `DialogueFacts`; no new predicate is a string evaluated at run time.
- A model or free text can change nothing here: only a choice id reaches the journal, as
  `QuestEvent::Chose` (NAR-D3).
- Mission claims are derived from the journal and nothing else; there is no second saved
  override state (NAR-D1).
- Every way to end a beat (end, skip past the last checkpoint, `stop`, a failed mission, a retry)
  releases its claims on the next scene run; `apply_layers` puts layers back as R11 says.
- `VoiceCut` exactly when R6 says; no line timing comes from audio.
- Idle runs of the three systems allocate nothing (invariant 7).
- Every graph, set and sequence check gives an error, never a panic.
- No game words: generated keys and names only; the engine has no literal dialogue text.
- `QuestEffect` gained no variant; `PushOverride`'s doc comment is the only change in `quest.rs`.

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build items 6, 8, 14, 15 and 16; Dialogue and barks; Sequencer; Data formats; Integration points;
Testing: Integration and Determinism; Task slicing steps 4 to 6; Evolution path v2).
````

## Changes to existing WPs in the same PR

- **NARR-10** Scope (narrative build spec), appended: "Delivery conditions are NARR-09's
  `DialogueCondition` over `DialogueFacts`; reply choices are dialogue choices with ids, so a
  mission waits on a reply through `QuestEvent::Chose`."
- **NARR-11** Scope, appended: "A dynamic slot is a new `DialogueNode` kind (dialogue format
  version 3) whose fallback is a `DialogueLine`; the line id it plays is recorded in the journal so
  a replay asks no model."
- **POP-08** Scope (`docs/game-engine/build/game-ai/population.md`), appended: "Provides
  `PopulationOverrides::push` and `pop` and `PopulationOverride` as the population spec's API
  sketch names them; narrative's scene overrides bind to them in NARR-22."

## New outline WPs (append after NARR-19 in the narrative build spec)

````markdown
### NARR-20 Cooked dialogue and loc-key checks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NARR-09 | todo |

**Scope.** Filed by `reviews/p5/narr09-ruling.md` (R2). The dialogue cook the spec names:
- `.mdlgb`, the cooked dialogue: magic `MDLG`, version, body (line table with ids, `LocKey`s,
  `SoundEventId`s, durations and channels; node table; condition table) and the blake3 of the
  body; loading runs the version 2 checks again and never panics on damage;
- a cook check that every `LocKey` a dialogue graph uses (lines, variants, options) and every
  `LocKey` a mission uses (title, objectives) is in a given `euc_reflect::LocKeySet`, failing with
  the graph and node;
- `narrative_validate_dialogues` in the narrative surface behind `tools`, cooking every `.mdlg`
  under `content/` and reporting node and message, with its `euc_engine_mcp` contract test and
  the tool version bump `xtask surface-check` asks for;
- a golden of a generated sample graph's cooked bytes (a person approves it).

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build items 6 and 18; Data formats: dialogue source; Agent surface: `narrative.validate`; Testing:
Cook and Golden).

### NARR-21 Lipsync on voiced lines

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NARR-09, ANIM-12 | todo |

**Scope.** Filed by `reviews/p5/narr09-ruling.md` (R2). Once animation names the call that starts
a viseme clip (ANIM-12): `DialogueLine` gains the line's viseme clip reference; when a voiced line
starts, `narrative.dialogue` inserts animation's `LipsyncLine` (the clip and the line's start tick)
on the speaker entity, and removes it when the line ends or is cut (`VoiceCut`). Narrative
defines no viseme type. Test: a voiced line's speaker carries the `LipsyncLine` for exactly the
line's ticks; a cut line's is removed on the cut tick.

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build item 9; Integration points: animation; Interface requests; Risks: lipsync entry point).

### NARR-22 Population overrides through `euc_population`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NARR-09, POP-08 | todo |

**Scope.** Filed by `reviews/p5/narr09-ruling.md` (R2). A system in `euc_narrative` (a downward
edge to `euc_population`, L3, which the module spec already lists) turns
`SceneChange::Population` into `PopulationOverrides::push` and `pop`, resolving each name through
a game-registered table of `PopulationOverride`s, keeping the `OverrideId`s, and popping all of a
released claim's; `force_phase` for staged traffic if POP-08 provides it. Gate: with real
population, a scene override that clears an area holds while the beat runs and is popped on skip
and on fail (the area's density returns to its profile within population's own hysteresis).

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build item 15; Integration points: population; Known traps).

### NARR-23 Barks by score and priority, and brains' bark requests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NARR-09, BEH-27 | todo |

**Scope.** Filed by `reviews/p5/narr09-ruling.md` (R2). The spec's barks:
- `DialogueLine` gains `priority`; a bark that outranks the one playing cuts it (`VoiceCut`) and
  the queue is ordered by priority, then arrival; with all priorities 0 the NARR-04 behaviour and
  its seeded draws are unchanged;
- a bark set may ask for a utility score (recent events, cooldowns, distance to the listener,
  mission phase from `DialogueFacts`) in place of the plain weighted draw, deterministic on the
  `narrative.bark` stream;
- a `narrative.barks` system that plays the `BrainActions::bark` keys behaviour sets (BEH-27)
  from a game-registered bark-set table, the brain's entity as the speaker, on the rising edge;
- `bench_barks` against the bark selection row (0.05 / 0.15 ms).

Barks still never change quest state.

**Spec.** [narrative-cinematics.md](../../modules/gameplay/narrative-cinematics.md) (What to
build item 7; Dialogue and barks; Performance budgets: bark selection);
[behavior.md](../../modules/game-ai/behavior.md) (Integration points: narrative-cinematics).
````

## Doc changes in the NARR-09 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/gameplay/narrative-cinematics.md` | NARR-09 replaced by the full WP above (status `doing`, then `review` with a `Built` paragraph); "Where the code stands": a bullet for dialogue version 2 and `narrative.dialogue`, one for `scene` (`narrative.sequence`, `narrative.scene`, override sets, `apply_layers`), and "Settings: 11 keys, 5 live"; NARR-10 and NARR-11 Scope sentences; NARR-20 to NARR-23 appended after NARR-19 |
| `docs/game-engine/modules/gameplay/narrative-cinematics.md` | Implementation status: new "Done (branching dialogue, scene overrides and voice lines, NARR-09)" paragraph; the NARR-04 paragraph's "Not done" drops condition nodes and the mission integration test; "Still to do" as Step 9 says. Data formats: dialogue source version 2 (`.mdlg`), sequence source version 3, new `.mscene` bullet. API sketch: Dialogue section as built, a Scene overrides block. Integration points: population, world-partition and audio rows. Not "Risks and open questions", Design decisions or the Definition of done boxes |
| `docs/game-engine/modules/gameplay/narrative-cinematics.settings.ron` | `live: true` on `narrative.skip_enabled` |
| `docs/game-engine/build/game-ai/population.md` | POP-08 Scope sentence |
| `progress.md` | Status table row 37 (line 154): add "branching dialogue with conditions, variants and choice ids that answer missions, voice cut events, conversations and sequences as systems, and scene overrides that pop on skip and fail (NARR-09, review)"; its "P5 (v2)" cell drops nothing else. Section 37: a Done bullet saying the same with the integration test, and the P5 To do line becomes "game-defined tracks; triggers; cooked dialogue and loc-key checks (NARR-20); lipsync (NARR-21); population overrides (NARR-22); bark priority and scoring (NARR-23); phone and pager messages; dynamic dialogue" |
| `docs/guide/dialogue.md` (new) | One page, generic: what is built (conversations from RON, conditions over a `FactTable` the game fills, choices with ids into missions, barks, sequences from a library, scene overrides and `apply_layers`), the system order (mission, dialogue, sequence, scene), a voice bridge in about 15 lines (`DialogueEvent::Voice` to `AudioEngine::post` on the speaker for `Spoken` or 2D otherwise, keeping the `EventInstance` by line and speaker; `VoiceCut` to `stop` with a short fade), drawing `Subtitle` and `Choices` with `euc_ui` (`Subtitle` widget, a `Menu` screen), and what is not built yet (NARR-20 to NARR-23, NARR-10, NARR-11) |
| `docs/guide/README.md` | A row: "Run conversations with choices, barks and voice lines; cutscenes that switch data layers" → [Dialogue and scenes](dialogue.md) |
| `.claude/skills/make-a-game/SKILL.md` | The description's list gains "dialogue" (after "abilities") |

## Notes for the implementer

- Write the NARR-04 tests' new shapes first (struct literals with `channel: VoiceChannel::Spoken`,
  `when: None`, `id: None`; `Voice` with `line` and `channel`; `Choices` with `indices`) and run
  them green before any behaviour change. Then each behaviour change shows up as a test change you
  can name in the PR. The only expected expectation change is a `VoiceCut` where a conversation
  cuts a voiced bark.
- `mission_overrides` must not walk the graph on every idle tick through `MissionJournal::node`'s
  linear search if a mission has many override nodes; the per-graph cache of override node ids is
  what keeps the idle path cheap and allocation-free.
- If `World::events::<QuestEffect>()` and `resource_mut::<ActiveSequence>()` cannot be held
  together, find the key first (a `Copy` value), then take the resource. Do not `read_events` on
  the idle path: it copies into a new `Vec`.
- The mission in `tests/dialogue_mission.rs` is written in the test as RON with generated names,
  like `tests/journal_net_alloc.rs`'s `wide`. Do not reuse `heist.mquest`'s narrative names in new
  fixtures.
- If the eucalyptus MCP server does not connect in the container, say so in the PR; the board is
  then updated by the reviewer.
