# Narrative and cinematics (`euc_narrative`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | gameplay |
| Layer | L4 Gameplay |
| Crate(s) | `euc_narrative` (runtime, cook behind `tools`, graph data); no dependency on `euc_audio` (mixer) or `euc_script` |
| Depends on | [gameplay-framework](gameplay-framework.md), [animation](../simulation/animation.md), [audio-engine](../audio/audio-engine.md) (`euc_audio_types` only: `SoundEventId`), [ui-runtime](ui-runtime.md), [behavior](../game-ai/behavior.md); downward extras allowed by the layer rule: core/*, [asset-database](../assets/asset-database.md), [input](input.md) (`SkipCinematic` context), [world-partition](../world/world-partition.md), [population](../game-ai/population.md), [time-weather](../world/time-weather.md), [replication](../networking/replication.md) (`#[replicated]` on the journal) |
| Used by | graph-tools (studio) (quest and dialogue adapters), [verification](../ai-tooling/verification.md) (mission-runner bots via the agent surface), game crates |
| Phase first needed | P2 (stub: one camera beat); the closing beat at P3; race and challenge definitions at P4; v2 at P5; weekly live content and activity messages at P6; v3 at P7 |
| Status | Design |

## Implementation status

**Done.** A camera `Sequence` loads from versioned RON with shots, blends and hard cuts, and checkpoints. `Sequencer` plays it on the tick, skips to checkpoints and exposes the `CinematicCamera`. `CameraBeat` still holds a single look-at shot and can become a sequence.

**Done (dialogue).** `dialogue` plays text boxes: a `Dialogue` is lines, each following the last on the next row, after a scroll or on a new page (`Break`), ending with a wait or a hold (`End`); names in braces (`{PLAYER}`) are filled by `Dialogue::fill`, and `append` joins dialogues. `TextBox` reveals a character every few ticks (faster while a button is held), waits for the player, scrolls and clears, on the fixed tick, and says what rows to draw and when to show the "more" marker. A 2D game played every sign, person and battle message through it. A dialogue can end in a question (`End::Choice` with options, a default and an optional cancel answer; `End::yes_no` makes the common one): the box holds its last page open in `TextBoxState::Choosing`, `TextBox::choice` gives the options and the selected one for the game to draw, and `TextBox::answer` takes up, down, a direct selection (for a game driving its own `MenuCursor`), accept or cancel and returns the picked index; `fill` fills option text too, which comes from the caller (NARR-01, done).

**Done (spoken dialogue, NARR-04, done).** `conversation` plays spoken conversations and barks on the fixed tick, with no mixer and no widgets. A `DialogueGraph` (versioned RON, checked on load: edges in range, choices with options and a default among them, lines with a duration) is nodes: a `Line` (`DialogueLine`: id, `SpeakerId`, `LocKey` text, an optional voice `SoundEventId` from `euc_audio_types`, duration), a `Choice` (options with their next node, a default, an optional timeout that takes the default) and an `Event` (a gameplay event by name). `DialogueRunner::start` takes the graph and a cast of speakers to entities, and refuses a second conversation while one runs. Each tick it raises `DialogueEvent`s for the game: a `SubtitleLine` on the tick a line starts, the voice for the client's audio bridge `narrative.subtitle_lead_s` later, the open choice's options, gameplay events, and `Finished`. A loop of event nodes ends the conversation instead of spinning. Barks (`BarkSet`: lines with weights and the context tags they need) are a weighted draw on the `narrative.bark` stream of the mission seed among the lines whose tags pass and whose `narrative.bark_cooldown_s` has run out; they queue behind each other (at most 4 waiting), are refused while a conversation runs, and a conversation cuts the one playing. Both settings are live (`DialogueSettings::from_settings`). Tests: `tests/conversation.rs` (a branch on the choice, a timed-out choice, bark cooldowns and tags, barks against conversations, seeded draws, graph checks, settings). Not done: blackboard reads, dynamic slots, viseme clips, utility-scored bark selection (barks draw by weight), `bench_barks`, the `.mdlgb` cook and replication of the active line. Condition nodes and the mission integration test followed in NARR-09.

**Done (missions, NARR-02, done).** `quest` holds missions. A `QuestSource` (versioned `.mquest` RON: title `LocKey`, data layer, `FailurePolicy`, `ObjectiveDef`s with a need and an optional flag, nodes with their effects and editor positions, and `(from, to)` edges) cooks with `QuestSource::cook` into a `QuestGraph` for a `MissionId` (an `AssetId`). The cook refuses a newer version, shared node ids, edges to missing nodes or twice over, anything but one start node, a start with inputs, a node the start cannot reach, an objective node naming a missing objective or one that already has a node, a gate with no inputs or a count out of range, a branch with no options, an end with outputs, and a repeated checkpoint id; a cycle (Kahn's sort) is `NarrativeError::Cycle` naming a node on it. Names in a source (`"vault_door"`) hash to `QuestKey`s. Nodes are `Start`, `Objective` (shown when it arms; counts its predicate's events, or the held amount for an item, to the need), `Trigger`, `Gate` (`All`, `Any`, `Count`), `Branch` (option `i` follows its `i`th edge and turns the others off), `Checkpoint`, `Succeed` and `Fail`; predicates are overlap, interact, item, clock window, weather, dialogue finished and named gameplay events. `QuestEffect` is the closed enum (`GiveItem`, `SetTag`, `StartSequence`, `PushOverride`, `SetLayer`, `Checkpoint`, `FailMission`) and, with `QuestEvent`, an ECS event. `MissionJournal::apply_event` wakes only the armed nodes subscribed to the event through a sorted predicate index, then pops a dirty queue of successors in topological order, and appends the latched nodes' effects in node-id order; a fail wins over a succeed on the same event, and active objectives fail when the mission ends. The journal does not apply effects. It is allocation-free on the idle path; a checkpoint snapshot allocates. The cooked `.mqst` is magic, version, the blake3 of the body (the replay id; editor positions are not in it), then the mission header, objectives, node table with effects and edge table; loading checks the hash and runs the cook's checks again, and rebuilds the topological order and predicate index. Tests: `tests/quest.rs` (a mission through objectives, a gate, a checkpoint and both sides of a branch; idle events; the cook's refusals and cycles; the `.mqst` round trip and damaged files; and the journal against a naive model that sweeps the whole graph, over 400 random graphs of 80 events). Not done: objective timers and spatial markers, item checks at arming time (an item objective counts from the next item event), the plugin that feeds gameplay events in and effects out, co-op journals, `bench_quest_idle` and `bench_quest_burst`, and the mission integration test for spoken dialogue.

**Done (journal saves, NARR-03, done).** When a checkpoint node latches, the journal keeps a snapshot of itself as it stood then (node states, branch-disabled edges, objectives, the number of choices, and the nodes waiting in the dirty queue). `MissionJournal::restore` rewinds to a checkpoint reached earlier, forgets later ones, makes the mission active again, raises `SetLayer { loaded: true }` for the mission's data layer, and plays on from the checkpoint as the original event did, so effects past it fire again; `checkpoints` lists where it can go back to. The journal saves as a versioned blob (`to_save_bytes`, `JOURNAL_VERSION`: magic `MJNL`, the mission id, the graph's content hash, seed and progress, and the snapshots). Progress is keyed by authored id, not position: each node's id and state, each edge as its `(from, to)` node ids with its off flag, each objective's id, state and count, and node ids for a snapshot's checkpoint node and queue. `from_save_bytes` returns a `JournalLoad` (the journal, a `LoadKind` and the effects the load set off). It refuses damage, a newer version and another mission's journal. A blob saved against this exact graph (same hash) loads as `Exact` and must line up with it: its tables in graph order, objective counts within their need, one snapshot per checkpoint node naming that node's checkpoint, and no more answers in a snapshot than in the journal. A blob saved against an earlier cut of the same mission never fails: progress is matched up by id (dropped ids are dropped, new nodes start dormant and new objectives hidden unless their node is armed, counts are clamped to the need, only the newest snapshot of a checkpoint counts, and a branch that already chose keeps new edges off), and dormant nodes behind latched ones are weighed again (`Patched`). If that does not hold together (an armed node that no longer waits on an event, a latched objective node whose objective is not complete, or nothing armed where the save had something), it falls back to the newest saved checkpoint that does (`FromCheckpoint`), then to the mission's start (`FromStart`). `MissionJournal::saved_mission` reads a blob's mission without loading it. `save::JournalSaves` is gameplay's `SaveParticipant` for the `MissionJournal` resource (key `narrative.journal`). It finds the graph for the mission the blob names through a resolver (`JournalSaves::new` takes a closure, `from_graphs` a set of graphs), sends the load's effects as `QuestEffect` events, and leaves a `JournalLoaded` resource with the kind. A save of a mission the resolver no longer knows drops the journal and leaves `JournalLoaded::MissionGone`; an empty blob (a save made with no mission under way) leaves no journal (`World::remove_resource`, added to `euc_ecs` for this). Finally, `save::request_checkpoint_save` asks `Saves` for a checkpoint save when the effects reached a quest checkpoint. Tests: `tests/journal_save.rs` (the restore golden `tests/golden/heist_checkpoint.mjnl`, written with `EUC_BLESS=1`; failing and restoring the heist; restoring past two checkpoints; damaged blobs; a round trip through gameplay's save files and a save of another mission; a save loaded into a mission with a changed reward, added nodes and a removed optional objective; the checkpoint and start fallbacks; checkpoint save requests), and the quest property test saves and loads the journal at every step, exactly and as a patched mission. Not done: journal migrations (version 1 is the only one), retry policy handling in gameplay (GAME-11), and asking world partition to reload the layer, which the `SetLayer` effect leaves to the plugin.

**Done (sequencer tracks, NARR-05, done).** A `Sequence` (format version 2; version 1 files load with no tracks or rails) carries `tracks`: `Animation` (an actor's graph parameters by name and value), `Sound` (`SoundEventId`s, on an actor's emitter or 2D), `Music` (music state ids for the audio bridge), `Subtitles` (line, speaker, `LocKey`, duration) and `Events` (the quest `QuestEffect` enum), each key at a time in seconds, checked in order and within the sequence. `rails` are spline cameras (`CameraRail`: a centripetal Catmull-Rom or Bézier curve from math's `Spline`, a start and end time, a fixed look-at point or the curve's direction, a field of view): while one runs it replaces the shots and moves at a steady speed by arc length, and onto, between and off rails is always a cut. `Sequencer::tick` fires every key in the window the tick moved over as `SequenceEvent`s, in time, then track, then key order, with `Subtitle` (the time left) and `SubtitleCleared` when the subtitle up changes and `Ended` at the end; `drain_events` hands them over and `state` is what the tracks have set (each parameter's last value, the music state, the subtitle up). `skip_to_checkpoint` fires the skipped window as latent state: every gameplay effect once in order, then each touched parameter's last value, the music state if it changed and the subtitle up at the checkpoint, dropping one-shot sounds, so it lands on the state playing through reaches. Tests: `tests/sequence.rs` (an ending beat with a rail and every track kind on the tick; skips against playing through from several points, and over 300 random sequences; the same play gives the same events; refused tracks and rails) and `bench_sequence` (8 tracks a tick; 0.0002 ms median in release on the build machine against the 0.20 ms budget). Not done: the `Track` trait for game tracks, time-dilation and letterbox tracks, viseme clips on the speaker, a sub-tick time for render interpolation (time is seconds as an `f64` summed from the tick), the `StreamingSource` for rail shots, and the `.mseqb` cook.

**Done (mission runner and agent surface, NARR-06, done).** `runner::MissionRunner` plays a mission headless with a bot: each step it takes the armed node with the lowest id and raises the event that latches it (the trigger volume, the prompt, enough of the item, the named event, or the branch answer from its choice table, option 0 by default), until the mission ends, stalls, reaches a checkpoint it was asked to stop at, or runs out of steps; `journal_hash` is the blake3 of the journal's save blob. The `tools` feature adds the `narrative` agent surface, which `euc_engine_mcp` serves: `narrative_validate_missions` (cooks every `.mquest` under `content/`), `narrative_run_mission` (a run kept in the server's memory as `m1`, `m2`, ..., the last 16), `narrative_read_journal`, `narrative_skip_to_checkpoint` (restores a checkpoint reached or plays on to the next), and `narrative_set_flag`, which raises one quest event by hand and is listed only in debug builds. Tests: `tests/runner.rs` (the sample heist played through both ways, checkpoint stops, step budgets, a stalled mission) and `euc_engine_mcp/tests/narrative.rs` (the tools' contract, with the expected responses written out). Not done: bots that move a pawn through the world (the bot raises quest events directly), "force a beat", and the safety-set run, which waits for dynamic slots.

**Done (missions in the game, GAME-11, done).** `mission` runs a mission in the world: `start_mission`, the `narrative.mission` system (quest events in, effects out as events, fail rules on `Killed`, checkpoint save requests, `MissionEnded`), `MissionJournal::fail` for a rule broken outside the graph, and `retry_mission` by the mission's failure policy. `QuestEffect::is_idempotent` marks the effects a replay over a world that already lived through them may send again, for retries and for journal loads that fall back. The gameplay framework spec has the details.

**Done (journal replication, NARR-07, done).** `net` sends the server's journal to clients. The journal stays a server resource; its progress travels as `NetJournal` (mission id, the cooked graph's content hash, mission state, last checkpoint, sequence tick, and each objective's state and count in the graph's order, at most 64 objectives) on one replicated entity of the global class `mission_journal`, on the reliable event stream. The server's `narrative.replicate_journal` system (`add_journal_replication`) spawns, rewrites on change and despawns that entity with the `MissionJournal` resource. A client's `narrative.follow_journal` system (`add_journal_follow`) resolves it against the client's own copy of the mission into a read-only `ReplicatedJournal` resource; a client with another or no graph gets `JournalSync::GraphMismatch` or `UnknownMission` and no view until its copy is the server's. Clients hold no journal and do not evaluate the graph, and a late joiner gets the journal as it stands. Tests: `tests/journal_net.rs` (late join, late join over a lossy link, retry and mission end, graph mismatch, the objective cap). A mission with more than 64 objectives (`MAX_NET_OBJECTIVES`) is refused: nothing is sent, `JournalReplication::error` says why, `refused` counts it and one warning is logged. Neither system allocates on a tick with nothing to do (`tests/journal_net_alloc.rs`). Follow-ups (NARR-14, done): `mission_journal` has base priority `JOURNAL_PRIORITY` (4), so a late joiner in a large join gets the journal early in its catch-up queue; `NetObjectives` treats a reflected length past 64 as invalid (`get` reads nothing, `push` adds nothing, encoding refuses it); `narrative_validate_missions` returns a `warnings` list that names a mission with more than 64 objectives, which still passes; and a test shows a client that writes its proxy `NetJournal` changes nothing on the server, and one that sends a raw `EventState` is dropped. Not done: replication of branch answers and of the active dialogue line id.

**Done (races and challenges, NARR-08, done).** `challenge` holds races and challenges as data. A `ChallengeSource` (versioned `.mchal` RON: a name whose hash is the `ChallengeId`, a title `LocKey`, gates taken `Sequential` over laps or in `AnyOrder`, a start grid, a countdown, a time limit that each gate's bonus extends, a leash, a `WinCondition` of finishing, a place or a time, time `Tier`s, `Reward`s that are `QuestEffect`s given on a win, a loss, a finish, a tier or a place, and `on_win`/`on_lose` quest events) cooks into a `Challenge`. Gates are planes crossed in their facing direction (yaw and pitch) or upright cylinders entered from any side, at `f64` world positions; the cook turns angles into vectors with `det::soft`, so the cooked course and its `course_hash` are the same bits everywhere. `ChallengeRun` evaluates it on the fixed tick from each racer's position: the countdown, crossings on the segment since last tick at a sub-tick time, laps and splits, the time limit, the leash, game rules (`fail`, `retire`, `end`), places by time then slot, and the subject's outcome and tier, as `ChallengeEvent`s; time is `RaceTime`, an integer 1/65536 of a tick. `ChallengeResult` is the run as versioned bytes (`MCHR`, blake3-checked, never panics on damage) with the course hash and tick rate, for saves and leaderboards; `ChallengeRecords` keeps the best per challenge and `ChallengeRecordSaves` is its `SaveParticipant`. The `narrative.challenge` system reads `Racer` components, sends the events, and on the end sends the rewards as `QuestEffect`s and the outcome as a `QuestEvent`, so a mission can wait on a race. `stream` makes a sequence a `StreamingSource` (`SourcePriority::Cinematic`, `MotionModel::Scripted`) whose future holds the camera at every cut and rail start and every `narrative.cinematic_sample_step_s` up to `narrative.cinematic_lookahead_s` ahead (both live), placed at an anchor; spawned before `play`, it prefetches the opening. Tests: `tests/challenge.rs`, `tests/challenge_result.rs` (with the golden `tests/golden/time_trial.mchr`), `tests/sequence_stream.rs`. Ghosts, routes, score challenges and the challenge tools followed in NARR-16; replicated races and online leaderboards are P4m follow-ups.

**Done (routes, score challenges and ghosts, NARR-16, done).** A `.mchal` at version 2 (version 1 still loads, and keeps its `course_hash`) can branch: a gate's `next` names one to eight later gates, the first one a racer's segment crosses is taken (a tie goes to the earlier named), every route ends at the last gate, which closes the lap, and the cook refuses a name that points back, past the end or twice, a gate no route reaches, and branches in any order. Gates carry `points`, and `pickups` are cylinders each racer takes once, at any time, even passing right through in one tick, for points and a time bonus. With `scoring: Points` racers rank by score, then time, then slot; running out of time or the game ending the run finishes a racer with its score, places come when the run ends, `WinCondition::Score` wins on a score, and tiers are reached by points. `ChallengeEvent::Score` reports each score. `ChallengeResult` version 2 adds the scoring, each racer's score and the gate of every split (the route); version 1 bytes still load. A `Ghost` is one slot's positions on every tick from the countdown on, on a 1/1024 m grid: `ChallengeRun::record_ghost` keeps it (judging that slot on the snapped position, so a replay takes its gates at exactly the recorded times), `race_ghost` races it as a slot of a later run of the same course and tick rate, and its bytes (`MCGH`, residuals against a linear prediction in zigzag LEB128, blake3-checked, never panic on damage) cost about 11 KB a minute at 30 m/s and 60 Hz. `ChallengeRecords` keeps the best run's ghost beside its result (records version 2; version 1 still loads), and the `narrative.challenge` system offers the subject's ghost with the result. `ScriptedRacer`, `scripted_start` and `scripted_step` drive racers straight at their next gate. The `narrative_validate_challenges` and `narrative_run_challenge` tools are built in the narrative surface behind `NarrativeSurface::with_challenge_tools`, which the engine server turns on (NARR-18, done). Tests: `tests/challenge_routes.rs`, `tests/challenge_ghost.rs` (with the golden `tests/golden/slalom.mcgh`), `tests/challenge_tools.rs`, and `tests/challenge_result.rs` (the result golden at version 2 and NARR-08's bytes as `time_trial_v1.mchr`). Not done: ghost orientation; saving a run part way followed in NARR-17.

**Done (a run saved part way, NARR-17, done).** `ChallengeRun::to_save_bytes` saves a run part way as `MCRS` bytes (magic, version 1, body, blake3; keyed by the challenge id and course hash, which `saved_course` reads without loading): the phase, countdown, ticks and frame, places given and outcome, every racer's last position (as `f64` bits), the gate it came from, laps, gates, splits, route, gates and pickups taken, score, status, bonus and leash start, the events not yet drained, and every ghost recorded (with whether it is still live) or raced, each as its own `MCGH` bytes. `from_save_bytes` loads it on the same challenge and course and refuses damage, a newer version, another challenge or cut of the course, and state that does not hold together on the challenge, never panicking; the time limit and leash are worked out from the challenge again. A run loaded into a fresh world plays on exactly as the run that never stopped. `ActiveChallenge` saves as `MCAC` (the run, each slot's last position from the game, whether the end was reported, so rewards are never sent twice), and `ActiveChallengeSaves` is gameplay's `SaveParticipant` for it (key `narrative.active_challenge`), resolving the challenge by id: no active challenge saves empty and loads as none, and a challenge the game no longer has or whose course changed drops the run and leaves `ActiveChallengeLoaded::ChallengeGone` or `CourseChanged` (`Resumed` otherwise). Tests: `tests/challenge_save.rs` (resumes compared tick by tick on a circuit, a branching points course, an any-order course and seeded runs; through gameplay's saves; refusals; the golden `tests/golden/slalom_part.mcrs`) and two fuzz targets in `tests/fuzz.rs`. Single-player; a replicated run is P4m.

**Done (fast passes and points standings, NARR-19, done).** A cylinder gate is taken by a racer whose tick passes right through it (starting and ending outside), at the segment's entry point and the same sub-tick precision as every gate, by the test pickups use; a segment ending inside is judged as before, so no existing result or golden changes. In a points challenge `standings` ranks finishers not yet placed by score, then time, then slot, the order their places will take. Tests: `tests/challenge_gates.rs`.

**Done (races with pawns and vehicles, GAME-74, review).** The feature `race` adds `race`, which puts racers on the grid, holds, follows and resets them (gameplay-framework spec). For it a run gained `route`, `last_gate`, `is_ghost` and `moved`: the racer's next segment starts at the given place, so a jump takes nothing on the way. A recorded ghost keeps its moves, and only then are its bytes version 2. `narrative.challenge` runs after `physics.sync_out`, so it judges this tick's places. A lap of a single gate is one lap a pass; it could be two.

**Done (branching dialogue, scene overrides and voice lines, NARR-09, review).** Dialogue format version 2 (`.mdlg`; version 1 files load and play as before, and refuse version 2 features, naming the node) adds `Condition` nodes (the first arm whose `DialogueCondition` holds, else `otherwise`), `Lines` nodes (one line drawn by weight among the variants whose condition holds, on a `narrative.dialogue` stream of the runner's seed so barks never move it; with one passing the stream is not touched, with none the node is passed over), options offered only when their condition holds (decided when the choice opens), choice ids whose answers are raised as `DialogueEvent::Chose`, and a `VoiceChannel` on each line. The version 2 check refuses unreachable nodes, empty or oversized variant and arm lists, bad weights, conditions deeper than 8 or with an empty `All` or `Any`, a default option with a condition, and repeated choice and line ids, never panicking. `DialogueCondition` is a closed enum (`Fact`, `Objective`, `Mission`, `Chose`, `All`, `Any`, `Not`) read through `DialogueFacts`: the game's `FactTable` resource and the `MissionJournal` (`WorldFacts`), the conversation's own answers first. `Voice` carries the line id and channel, and `VoiceCut` is raised when a line whose voice was raised stops early (a conversation over a bark, `skip_line`, `stop`); `stop` raises `Stopped`, not `Finished`. `Choices` lists the offered options with their authored indices. The `narrative.dialogue` system (`Conversations`, `start_conversation`, `choose_in_conversation`) ticks the runner with the world's facts and sends its events, with answers, event nodes and finishes also as `QuestEvent`s, so a mission waits on a conversation. `scene` holds named scene overrides: `.mscene` sets of data layer states and population profile names in a `SceneOverrideLibrary`, claimed by the game (`SceneOverrides::claim` by slot), the mission (the `PushOverride` keys of its latched nodes while it is active, derived from the journal every time, so fail, success, retry, restore and load need no saved state) and the playing sequence (`Sequence::overrides`, sequence format version 3). Later owners win (game, then mission, then sequence). The `narrative.scene` system resolves claims when they change and sends `SceneChange` events; `apply_layers` makes a `DataLayerTable` follow, putting each layer back when its claim ends (by state for a `Manual` or already overridden layer, by clearing the override for a conditioned one). The `narrative.sequence` system plays a mission's `StartSequence` from a `SequenceLibrary`, sends `SequenceEvent`s and each effect key as a `QuestEffect`, and stops a mission's sequence when the mission fails; `play_sequence` and `skip_sequence` (obeying `narrative.skip_enabled`, now live) are the game's. Run the systems as mission, dialogue, sequence, scene. Tests: `tests/dialogue_graph.rs`, `tests/scene.rs`, `tests/dialogue_mission.rs` (a mission waiting on a conversation's choice, saved at its checkpoint and reloaded into a fresh world to the same journal hash; overrides popping on skip and fail; per-tick hashes equal across runs) and `tests/scene_alloc.rs` (idle runs of the three systems allocate nothing).

**Still to do.** Game-defined tracks, time-dilation and letterbox tracks, triggers, dynamic-slot dialogue nodes (NARR-11), visemes on voiced lines (NARR-21), the cooked dialogue and loc-key checks (NARR-20), population overrides through population (NARR-22), bark priority and scoring and brains' bark requests (NARR-23), and phone and pager messages (NARR-10).

## Purpose and scope

`euc_narrative` is the story runtime: missions, dialogue, cinematics and the in-game phone.
Designers and agents author graphs and timelines; the runtime evaluates them on the fixed tick,
presents them through UI, audio and animation, and records outcomes into the save. The P5 open-city game
is the first real user: every chapter and main mission of its story, with radio, PA and phone
voices.

**In scope**

- Mission and quest graphs: objectives, triggers, checkpoints, branching, fail and retry.
- Dialogue: lines, conditions, barks, `LocKey` text, speaker ids, lipsync hooks.
- Sequencer: a timeline of cameras, animation, audio and gameplay events (`Sequence`, `Track`).
- Cinematic cameras and streaming sources so a shot does not pop.
- In-game phone and messages as authored data, delivered by quest state.
- LLM-assisted dynamic dialogue inside authored slots, with a fallback line, through behavior's gated intent layer and its shared safety filter.
- Deterministic mission playback for tests and replays.

**Out of scope (owned elsewhere)**

- Widget trees, subtitle layout, choice widgets and the phone screen: [ui-runtime](ui-runtime.md). This crate pushes `SubtitleLine`s and choice requests.
- Voice playback, music mixing and phoneme extraction: [audio-engine](../audio/audio-engine.md). This crate posts `SoundEventId`s and reads cooked viseme timings.
- Facial pose, blendshapes, the lipsync driver and the animation graph: [animation](../simulation/animation.md). Animation samples the viseme clip; narrative only starts it.
- Visual effects: no [vfx](../rendering/vfx.md) edge. A sequence that needs an effect uses a gameplay-event track, and gameplay emits `SpawnVfx`.
- Replay camera and race replays: [gameplay-framework](gameplay-framework.md)'s replay viewer over [replication](../networking/replication.md)'s `ReplayLog`.
- Ambient NPC brains, perception, the on-device model host and the intent safety filter: [behavior](../game-ai/behavior.md). Narrative submits `IntentRequest`s through behavior's one gated API, `IntentGate::submit` and `poll` (budget gate, model, `IntentSafetyFilter`), and does not host a model.
- Living-city density: [population](../game-ai/population.md). Missions push `PopulationOverride`s.
- Which cells are loaded: [world-partition](../world/world-partition.md) (`DataLayer`, `StreamingSource`).
- World persistence format: [gameplay-framework](gameplay-framework.md) (`SaveGame`). This crate implements gameplay's `SaveParticipant`, which saves `MissionJournal` as a versioned blob.
- Graph canvas, diff and merge UI: graph-tools (studio). Adapters live in the editor crate so this L4 crate does not depend on L6.
- Untrusted script execution: [scripting](scripting.md). Scripted quest leaves are a `QuestHook` trait registered at startup (no crate edge).
- Dialogue *drafting*: a harness outside the engine writes draft files; [asset-pipeline](../assets/asset-pipeline.md) imports them with `Origin::Generated`, and review happens on the task board ([agent-orchestration](../ai-tooling/agent-orchestration.md)). This crate plays reviewed assets.

## What to build

1. **`Mission` and `Objective`**: a mission asset (id, title `LocKey`, data layer, failure policy) and objective records (active, complete, failed, optional) with counts, timers and spatial markers.
2. **`QuestGraph`**: a persistent DAG plus a small state machine per mission. Nodes latch; edges are conditions. Evaluation is event-driven, not a full walk every tick.
3. **Triggers**: volumes, overlaps, interaction prompts, time-of-day windows, weather predicates, item and attribute checks, and "all of / any of / count" gates. Triggers read gameplay and world state; they do not mutate it except through declared effects.
4. **Checkpoints**: a journal of objective state, branch choices and phone-read flags. Written into `SaveGame` at authored points and on objective completion. Retry restores that journal and asks world-partition to reload the mission `DataLayer`.
5. **Branching**: exclusive outcome edges, recorded `ChoiceId`, and late-join rules for co-op (server journal wins).
6. **`DialogueGraph` and `DialogueLine`**: nodes are lines, choices, conditions, events and dynamic slots. A line carries speaker, `LocKey`, `SoundEventId`, viseme asset, subtitle timing and a priority.
7. **Barks**: short lines chosen by a utility score (recent events, cooldowns, distance, mission phase). They never change quest state.
8. **Conditions**: a closed set of predicates (quest state, blackboard keys, clock, weather, tags, item counts). New predicates are registered, not string-eval'd.
9. **Lipsync hook**: each voiced line references a cooked `VisemeClip` (phoneme timings from the audio cook). When the line starts, narrative inserts animation's `LipsyncLine` (the clip and the line's start time) on the speaker; animation's lipsync driver samples it, writes `VisemeFrame` and maps visemes to face weights. Narrative defines no viseme type, so animation (L3) never reads a narrative type.
10. **`Sequence` and `Track`**: a cinematic timeline. Built-in tracks: camera, animation (graph state + phase), audio (`SoundEventId`, `MusicState` request by id), subtitles, gameplay events, time-dilation, letterbox. Games add tracks via the `Track` trait.
11. **`CinematicCamera`**: spline or keyframed camera with cuts, blends and a `StreamingSource` (cinematic motion model) so the shot's cells are resident before the cut.
12. **Phone and messages**: threads, participants, delivery conditions, reply choices. Data only; [ui-runtime](ui-runtime.md) draws the phone.
13. **Dynamic dialogue slot**: an authored node with a persona id, allowed intent enum, banned topics, max characters and a fallback `DialogueLine`. The slot becomes an `IntentRequest` (with `max_chars` and `banned_topics`) and goes through `IntentGate::submit` and `poll`: budget gate, model, `IntentSafetyFilter`. Output that fails the filter or the deadline plays the fallback.
14. **Presentation bridge**: systems that turn the active line into a `SubtitleLine`, a choice list and a phone-screen model. No widgets in this crate.
15. **Scene overrides**: while a sequence or mission beat runs, push `PopulationOverride`s and `DataLayer` states, and set the cinematic streaming source. Pop them when the beat ends, including on skip and on failure.
16. **Skip and pause**: skip moves the journal to the next checkpoint and fast-forwards latent tracks; pause freezes sequence time without freezing the simulation tick unless the mission asked for a full pause via gameplay.
17. **Deterministic playback**: same seed, same journal, same tick inputs → same objective transitions and the same line ids. Dynamic slots record the chosen line id into the journal so replays do not call the model again.
18. **Cook**: validate graphs (unreachable nodes, missing loc keys, missing fallback on every dynamic slot), bake predicate indexes, and emit a binary quest pack.
19. **Agent surface**: step a mission, query the journal, force a beat, validate a graph, run the safety set (see Agent surface).

## How it works

### Runtime shape

```mermaid
flowchart LR
  subgraph author [Authoring]
    QG[QuestGraph asset]
    DG[DialogueGraph asset]
    SQ[Sequence asset]
  end
  subgraph tick [Fixed tick, server or single-player world]
    EV[Event inbox<br/>overlaps, items, clock]
    QE[Quest evaluator<br/>dirty nodes only]
    JN[MissionJournal]
    DLG[Dialogue runner]
    SEQ[Sequencer sampler]
  end
  QG --> QE
  DG --> DLG
  SQ --> SEQ
  EV --> QE
  QE --> JN
  JN --> DLG
  DLG -->|SubtitleLine, choices| UI[euc_ui]
  DLG -->|SoundEventId| AU[euc_audio_types]
  DLG -->|LipsyncLine: VisemeClip + start time| AN[euc_animation]
  DLG -->|IntentGate::submit, async| BEH[euc_behavior]
  SEQ -->|CinematicCamera + StreamingSource| WP[euc_world]
  SEQ -->|PopulationOverride| POP[euc_population]
  JN -->|SaveParticipant blob| SAVE[SaveGame]
```

One `MissionJournal` resource (or per-player component in co-op) is the source of truth.
Graphs are immutable after cook. The journal stores node states, choice ids, timers and the
active sequence time. Clients in co-op replicate the journal; they do not evaluate the graph.

### Quest evaluation

The graph is a DAG of latching nodes (objective, gate, branch, checkpoint, effect) plus a
mission-level state machine (`Inactive → Active → Succeeded | Failed`). This is the same idea as
a behavior tree's latches, kept across ticks instead of re-ticked from the root.

A node becomes dirty when an event it subscribed to fires (`Overlap`, `ItemChanged`,
`ObjectiveChanged`, `ClockWindow`, `WeatherChanged`, `DialogueFinished`). The evaluator pops the
dirty queue and propagates to successors once. A tick with no events costs a counter read.
Gates are `All`, `Any`, or `Count { need, of }`. Branch nodes record one `ChoiceId` and disable
sibling edges. Effects are a closed enum (`GiveItem`, `SetTag`, `StartSequence`, `PushOverride`,
`SetLayer`, `Checkpoint`, `FailMission`), applied on the tick the node latches, in node-id order.

### Dialogue and barks

A dialogue runner owns at most one foreground conversation and a bark queue. Line selection
inside a node is a weighted draw from lines whose conditions pass, with per-line cooldowns
(`Rng` stream `narrative.bark`, split from the mission seed). Barks lose to foreground lines.
Choices block the runner until the player picks or the timer expires (default choice is authored).

Dynamic slots are not on the tick. The runner submits an `IntentRequest` to behavior's gated
intent layer with the persona, the allowed intent enum, the last player utterance `LocKey` or
text, the slot's `max_chars` and `banned_topics`, and a 300 ms deadline (P5 exit bar). Behavior's
budget gate and `IntentSafetyFilter` run there (banned topics, max length, intent in the allowed
set); narrative keeps no second filter. Failure, timeout or filter reject plays the fallback line
and increments `narrative.dynamic.fallback`. The chosen line id is written into the journal.

### Sequencer

A sequence is a set of tracks sampled at time `t` seconds from the start, stored as an integer
tick plus a sub-tick fraction so render can interpolate. Camera tracks are cubic Hermite splines
(`Spline` from [math](../core/math.md)) between authored knots, with explicit cut keys (no blend).
Animation tracks write `AnimGraph` parameters and a phase, not bone poses. Audio tracks emit
`SoundEventId` on enter and a `MusicState` id for the game's audio bridge to apply. Gameplay-event
tracks push the same effect enum as quest nodes.

Skip sets `t` to the next checkpoint key and applies every latent effect between the old and new
time in order, once. It does not re-simulate the intervening simulation.

### Tick and frame split

| When | Work |
|---|---|
| Fixed tick | Drain events, evaluate dirty quest nodes, advance sequence tick, choose barks, push overrides, write journal |
| Async jobs | Dynamic-slot inference, string-table prefetch for the next line, cell prefetch via the cinematic `StreamingSource` |
| Frame | Sample camera splines, emit `SubtitleLine` for the current line, start the line's viseme clip on the speaker's animation |

Hot path: the dirty queue and the active track list. No allocation after the mission is loaded;
journals and queues come from a pool sized for 40 active missions and 8 concurrent speakers.

### Co-op and seasonal content

The server evaluates the graph. Clients receive journal deltas through replication hints on
`MissionJournal` (replication owns the channel). A late joiner gets the journal and the current
sequence tick; sequences do not rewind for them. What travels is the journal's projection, not
the journal: see the Resolution under [Data formats and schemas](#data-formats-and-schemas). P6 live content (a weekly board, activity
messages) is extra mission assets mounted on a `DataLayer`, not a second runtime.

## Public API sketch

Signatures only. Canonical names: `Mission`, `Objective`, `QuestGraph`,
`DialogueLine`, `DialogueGraph`, `Sequence`, `Track`, `CinematicCamera`.

```rust
use euc_animation::{LipsyncLine, VisemeClip}; // animation owns the viseme types and driver
use euc_asset_db::{AssetId, AssetRef};
use euc_audio_types::SoundEventId;
use euc_behavior::{IntentGate, IntentRequest};
use euc_ecs::{Component, Entity, Event, Resource};
use euc_math::{Spline, WorldPos};
use euc_reflect::{LocKey, Reflect}; // LocKey lives in reflection; ui-runtime owns the string tables
use euc_world::{DataLayerId, StreamingSource};

pub type MissionId = AssetId;
pub type ObjectiveId = u32;
pub type ChoiceId = u32;
pub type NodeId = u32;

// ---------- Missions ----------
#[derive(Component, Reflect)]
pub struct Mission {
    pub id: MissionId,
    pub title: LocKey,
    pub layer: DataLayerId,
    pub state: MissionState, // Inactive, Active, Succeeded, Failed
}

#[derive(Clone, Debug, Reflect)]
pub struct Objective {
    pub id: ObjectiveId,
    pub text: LocKey,
    pub state: ObjectiveState, // Hidden, Active, Complete, Failed
    pub count: u16,
    pub need: u16,
    pub optional: bool,
}

/// Cooked immutable graph. Nodes latch; the journal holds progress.
#[derive(Reflect)]
pub struct QuestGraph { /* nodes, edges, effect table, predicate index */ }

#[derive(Resource, Reflect)]
pub struct MissionJournal {
    pub mission: MissionId,
    pub seed: u64,
    pub objectives: Vec<Objective>,
    pub choices: Vec<ChoiceId>,
    pub checkpoint: CheckpointId,
    pub sequence_tick: Option<u64>,
}

impl MissionJournal {
    pub fn apply_event(&mut self, graph: &QuestGraph, event: QuestEvent) -> Vec<QuestEffect>;
    pub fn restore(&mut self, checkpoint: CheckpointId, graph: &QuestGraph) -> Result<(), NarrativeError>;
}

// ---------- Dialogue ----------
#[derive(Clone, Debug, Reflect)]
pub struct DialogueLine {
    pub id: u32,
    pub speaker: SpeakerId,
    pub text: LocKey,
    pub voice: Option<SoundEventId>,
    pub visemes: Option<AssetRef<VisemeClip>>,
    pub duration_s: f32,
}

#[derive(Reflect)]
pub struct DialogueGraph { /* nodes: Line, Lines, Choice, Condition, Event; DynamicSlot (NARR-11) */ }

/// Closed set of predicates, read through `DialogueFacts` (as built, NARR-09).
pub enum DialogueCondition {
    Fact { key: QuestKey, cmp: Cmp, value: i64 },
    Objective { id: ObjectiveId, state: ObjectiveState },
    Mission(MissionState),
    Chose { choice: ChoiceId, option: u32 },
    All(Vec<DialogueCondition>),
    Any(Vec<DialogueCondition>),
    Not(Box<DialogueCondition>),
}

pub trait DialogueFacts {
    fn fact(&self, key: QuestKey) -> Option<i64>;
    fn objective(&self, id: ObjectiveId) -> Option<ObjectiveState>;
    fn mission(&self) -> Option<MissionState>;
    fn chose(&self, choice: ChoiceId) -> Option<u32>;
}

#[derive(Resource)]
pub struct DialogueRunner { /* foreground, bark queue, cooldowns */ }

impl DialogueRunner {
    /// Start a conversation. Fails if a foreground conversation is already running.
    pub fn start(&mut self, graph: Arc<DialogueGraph>, cast: &[(SpeakerId, Entity)]) -> Result<(), NarrativeError>;
    /// An authored option index the open choice offered.
    pub fn choose(&mut self, index: usize) -> Result<(), NarrativeError>;
    pub fn active_line(&self) -> Option<&DialogueLine>;
}

/// A dynamic slot becomes an `IntentRequest` (persona, allowed intents, deadline, `max_chars`,
/// `banned_topics`) submitted with `IntentGate::submit` and read back with `poll`. Narrative
/// does not host a model.
pub struct DynamicSlot {
    pub persona: AssetRef<PersonaAsset>,
    pub allowed_intents: Vec<IntentId>,
    pub max_chars: u16,
    pub banned_topics: Vec<TopicId>,
    pub fallback: DialogueLine,
    pub deadline_ms: u32, // 300 at P5
}

// ---------- Sequencer ----------
pub trait Track: Send + Sync {
    fn kind(&self) -> &'static str;
    /// Called when sequence time jumps (skip) and once per tick while the key is active.
    fn sample(&mut self, ctx: &mut SequenceCtx, t: f64);
}

pub struct Sequence { pub tracks: Vec<Box<dyn Track>>, pub length_s: f64, pub checkpoints: Vec<SeqMark> }

#[derive(Component, Reflect)]
pub struct CinematicCamera {
    pub spline: Spline,
    pub fov_deg: f32,
    pub cut: bool, // true = hard cut, false = blend from previous
}

impl CinematicCamera {
    /// Streaming source for this shot. Gameplay inserts it; world-partition consumes it.
    pub fn streaming_source(&self, look_ahead_s: f32) -> StreamingSource;
}

#[derive(Resource)]
pub struct Sequencer { /* active sequence, tick, playing/paused */ }

impl Sequencer {
    pub fn play(&mut self, seq: AssetRef<Sequence>);
    pub fn skip_to_checkpoint(&mut self);
    pub fn camera(&self) -> Option<&CinematicCamera>;
}

// ---------- Scene overrides (as built, NARR-09) ----------
pub struct SceneOverrideDef { pub name: String, pub layers: Vec<LayerOverride>, pub population: Vec<QuestKey> }
pub enum OverrideOwner { Game(u32), Mission, Sequence } // later wins
pub enum SceneChange { Layer { layer: QuestKey, state: Option<LayerState> }, Population { name: QuestKey, on: bool } }

#[derive(Resource)]
pub struct SceneOverrides { /* claims, resolution, what apply_layers set */ }

impl SceneOverrides {
    pub fn claim(&mut self, slot: u32, overrides: &[QuestKey]);
    pub fn release(&mut self, slot: u32);
    pub fn apply_layers(&mut self, table: &mut DataLayerTable, tick: u64) -> LayerApply;
}

// ---------- Phone ----------
#[derive(Reflect)]
pub struct PhoneThread { pub id: u32, pub messages: Vec<PhoneMessage> }

#[derive(Clone, Reflect)]
pub struct PhoneMessage { pub sender: SpeakerId, pub text: LocKey, pub deliver_when: Predicate }

// ---------- Plugin ----------
pub struct NarrativePlugin;
// EnginePlugin: quest system in CoreSchedule::Tick, presentation in Frame, agent surface behind `tools`.
```

## Data formats and schemas

- **Quest source (`.mquest`, RON)**: nodes `{id, kind, predicates, effects, editor_pos}`, edges, mission header. Cooked `.mqst`: header `{magic "MQST", version, content_hash}`, predicate index, effect table, topological order. Blake3 of the cooked bytes is the mission's replay id.
- **Dialogue source (`.mdlg`, RON)**, version 2 as built (NARR-09: `Line`, `Lines`, `Choice` with an optional id and option conditions, `Condition`, `Event`; lines with a voice channel), and cooked `.mdlgb` (NARR-20): line table (ids, `LocKey`, `SoundEventId`, viseme `AssetId`, duration), choice edges, dynamic-slot records. Every dynamic slot must have a fallback line or cook fails.
- **Sequence source (`.mseq`, RON)**, version 3 as built (version 3 adds `overrides`, the named scene overrides that hold while it plays), and cooked `.mseqb`: track list, spline knots (`WorldPos` + quat + fov + time), cut keys, checkpoint marks. Camera knots use `f64` world positions.
- **Scene overrides (`.mscene`, RON)**: `(version: 1, overrides: [(name, layers: [(layer, state)], population: [names])])`; at most 64 layers and 16 population names a set, no layer twice, names unique (NARR-09).
- **Phone (`.mphone`, RON)**: threads and messages with `deliver_when` predicates.
- **Viseme clip**: owned by the audio cook (`[(t_ms u16, viseme_id u8)]`), referenced here. Narrative does not re-encode it.
- **Journal in `SaveGame`**: reflected `MissionJournal` blob written through gameplay's `SaveParticipant`, schema version, migration via `euc_reflect`.
- **Replication**: `MissionJournal` and the active `DialogueLine` id are replicated components. Line *text* for dynamic slots replicates as the filtered string plus the fallback id, never the model prompt.
  - Resolution (delegated review, 2026-11-15, NARR-07): the journal stays a server resource and replicates as its projection `NetJournal` on one entity of the global class `mission_journal`, on the event stream. Clients hold a read-only `ReplicatedJournal` resolved against their own cooked graph, checked by the graph's content hash. `MAX_NET_OBJECTIVES` is 64, a wire constant and not a setting; a mission with more is refused, counted and logged once, never cut short. Choices, node states, the seed and snapshots are not replicated. The active line id is not built yet, and neither are per-player co-op journals (one resource, one entity).
- **CVars owned**: `narrative.skip_enabled` (true), `narrative.bark_cooldown_s` (8), `narrative.dynamic.enabled` (true in P5+), `narrative.dynamic.deadline_ms` (300), `narrative.subtitle_lead_s` (0.05), `narrative.debug.journal` (false).

## Integration points

| Module | Narrative consumes | Narrative provides |
|---|---|---|
| [gameplay-framework](gameplay-framework.md) | `Pawn`, `Inventory`, `Item`, tags, `Attribute`, gameplay events, `SaveParticipant`, authority-only `Inventories::give` | A `SaveParticipant` that saves `MissionJournal` as a versioned blob; `GiveItem` effects applied through `Inventories::give`, not a direct inventory write |
| [input](input.md) | `ContextStack` push for the `SkipCinematic` context | — |
| [ui-runtime](ui-runtime.md) | `SubtitleLine`, choice and phone widgets (`LocKey` itself comes from reflection) | Active line, choice list, phone thread model, objective text |
| [audio-engine](../audio/audio-engine.md) | `SoundEventId` (`euc_audio_types`); viseme timings from the dialogue cook | Event ids and `MusicState` ids for the client audio bridge: `DialogueEvent::Voice` (line id and channel) and `VoiceCut` to stop a cut line. No mixer calls on the server |
| [animation](../simulation/animation.md) | `AnimGraph` parameter writes on sequence tracks (by id); the lipsync driver, started with a `LipsyncLine` (the line's `VisemeClip` and start time) | — (animation samples the visemes) |
| [behavior](../game-ai/behavior.md) | `IntentGate::submit` and `poll` (budget gate, model, `IntentSafetyFilter`), `IntentRequest` with `max_chars` and `banned_topics`, `IntentResponse`, `Blackboard` reads for conditions | Dynamic-slot requests; accepted free text plays only through the dynamic-slot path (subtitled, flagged as generated); barks do not write the blackboard |
| [world-partition](../world/world-partition.md) | `DataLayer` / `set_layer_state`, `StreamingSource`, `is_region_ready` | Cinematic `StreamingSource`, mission layer id; scene override layer states applied to a `DataLayerTable` by `SceneOverrides::apply_layers` |
| [population](../game-ai/population.md) | `PopulationOverrides`, `PopulationOverride`, `TrafficController::force_phase` | Overrides for the active beat, popped on end, skip and fail; until NARR-22 these are `SceneChange::Population` events the game applies |
| [time-weather](../world/time-weather.md) | `WorldClock`, `WeatherState` for predicates | — |
| [replication](../networking/replication.md) | `#[replicated]` on the journal's wire form `NetJournal`, through `euc_replication` and `euc_transport` (downward edges; NARR-07) | The journal's progress and the active line id as replicated state |
| graph-tools (studio) | — | `QuestGraph` and `DialogueGraph` data. The `GraphModel` adapter lives in the editor crate |
| [scripting](scripting.md) | `QuestHook` registered at startup (trait object). No crate edge | Hook points: `on_objective`, `on_effect` |
| [verification](../ai-tooling/verification.md) | — (the mission-runner drives this crate through the agent surface; no crate edge upward) | Journal hashes, beat ids, failure reasons |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `narrative.*` commands |

**Interface requests**

- **animation**: answered by `LipsyncLine` (a `VisemeClip` and a line start time, inserted on the speaker). Animation owns `VisemeFrame`, the driver and the viseme-to-weight map; this crate defines no viseme type.
- **behavior**: answered by `IntentGate::submit` and `poll` (one gated call taking an `IntentRequest`, result read at a tick boundary). `max_chars` and `banned_topics` on `IntentRequest` have landed.
## Performance budgets

P5 is the first phase with a full story. Costs are per frame or per tick on the console baseline, one local player, 40 missions resident as cooked graphs (only the active journal is hot).

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Quest evaluation, idle tick (no dirty nodes) | ≤ 0.01 ms | 0.05 ms | `bench_quest_idle` |
| Quest evaluation, burst (20 dirty nodes, one checkpoint) | ≤ 0.15 ms | 0.40 ms | `bench_quest_burst` |
| Bark selection | ≤ 0.05 ms | 0.15 ms | `bench_barks` |
| Sequencer sample, 8 tracks | ≤ 0.20 ms | 0.50 ms | `bench_sequence` |
| Dynamic line, time to fallback or accept | ≤ 300 ms | 500 ms | P5 exit bar; `narrative.dynamic.latency` |
| Dynamic line CPU on the frame that applies it | ≤ 1% of the 16.6 ms frame (≤ 0.17 ms) | 0.30 ms | Tracy span `euc.narrative.dynamic` |
| Mission graph load (one cooked mission) | ≤ 2 ms | 5 ms | cook-load test |
| Journal memory, one campaign | ≤ 1 MB | 2 MB | `MemTag::Narrative` |
| Subtitle appears after line start | same frame | next frame | integration test |
| Safety-filter escapes on the 100k-line set | 0 | 0 | nightly eval |
| Cinematic hitch (frame > 2× budget) during a shipped sequence, cells prefetched | 0 in a 1-hour mission soak | 0 | mission-runner soak |

Dynamic inference is off the simulation critical path. If the deadline is missed, the fallback line plays and the tick budget is unchanged.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| Ink (MIT, inkle) | latest; verify at implementation time | Reference | Knot/stitch and divert model for branching | C# runtime; we do not embed a second language | Borrow the divert idea. Graphs compile to our journal, not to Ink bytecode |
| Yarn Spinner (MIT) | latest | Reference | Line/choice/command script shape | Separate VM, weak cook-time checks | Same: study the authoring model. Runtime stays `QuestGraph` / `DialogueGraph` |
| `petgraph` (MIT / Apache-2.0) | latest stable | 0 | Cook-time graph checks (cycles, reachability) | Not a runtime | Keep for cook validation only |
| `serde` + RON (MIT / Apache-2.0) | latest stable | 0 | Source graphs | None significant | Keep. Cooked form is our binary |
| On-device model runtime | — | — | Not here | — | Hosted by [behavior](../game-ai/behavior.md) through `euc_inference`, behind `IntentGate`. This crate must not link a second runtime |

Nothing on crates.io is a mission runtime for a 40-mission streaming game with save, replication and a sequencer. The runtime is in-house from v1.

## Everything needed to be fully operational

- **Authoring**: quest and dialogue adapters in graph-tools (studio); sequence editor can start as a table (time, track, key) before a full timeline UI.
- **Content**: P5 ships every main mission, with the activities and street events that land with their chapters, English VO, subtitle tables for 10 languages. Each dynamic slot has a fallback line.
- **Audio**: dialogue banks cooked with viseme timings; music state ids agreed with audio.
- **World**: each mission names a `DataLayer` and a streaming radius for its cinematic shots. `is_region_ready` is true before a cut that enters a new interior.
- **Population**: override profiles for clear, freeze and staged traffic (`force_phase`) per set-piece.
- **Safety**: banned-topic lists and the 100k-line evaluation set, signed off before dynamic slots ship (P5 exit).
- **Bots**: a mission-runner that plays every mission from the journal's scripted choices.
- **Localisation**: string tables in the UI loc pipeline; pseudo-loc on every mission in CI.
- **Docs**: rustdoc on public types; `AGENT.md` in the crate with the invariants below.

### Definition of done

- [ ] P2 (stub): the camera beat at the top of tier three, before the jump, plays from data.
- [ ] P3 (stub): the beat that closes the P3 mission plays from data.
- [ ] P5: all 19 "What to build" items exist. Every main mission completes under the mission-runner for 10 consecutive nights.
- [ ] Every dynamic slot has a fallback. The 100k-line set has zero filter escapes.
- [ ] Journal round-trips through `SaveGame` and restores a checkpoint, including data-layer state.
- [ ] A cinematic plays with no hitch over 2× frame budget when prefetch succeeded; a failed prefetch blocks the cut instead of popping.
- [ ] Hard-limit budgets met. Target budgets tracked.
- [ ] Co-op: late joiner matches the server journal. Clients do not evaluate the graph.
- [ ] Agent surface contract tests green.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Gate logic (`All` / `Any` / `Count`), cooldown, skip-to-checkpoint, journal restore | 100% of node kinds covered |
| Property | Random event sequences versus a naive "set of latched nodes" model | 10k cases per CI run; zero divergences |
| Cook | Missing fallback, missing `LocKey`, cycle, unreachable checkpoint | Cook fails with a path and a node id |
| Integration | One mission: trigger → objective → dialogue choice → checkpoint → reload | Journal hash matches the approved golden |
| Golden | Cooked `.mqst` / `.mdlgb` bytes for the sample campaign | Byte match; diffs need a human |
| Safety | 100k-line evaluation set through the dynamic-slot filter | 0 escapes; 100% of rejects play the fallback |
| Determinism | Same seed and inputs, two runs | Identical choice ids and line ids per tick |
| Soak | Mission-runner over the P5 campaign, 10 nights | Zero blocking failures |
| Perf | Benches in the budget table | Hard limits block merge; > 5% regression versus baseline blocks merge |
| Playtest | P5 narrative rating | ≥ 4/5 on the phase playtest (human gate) |

## Implementing with AI

### Task slicing (in order)

1. **Types and cook**: `Mission`, `Objective`, `QuestGraph` source and cooked form, cycle check. Context: this doc's data formats. Gate: cook unit tests.
2. **Journal and evaluator**: dirty queue, gates, effects-as-events. Gate: property test versus the naive model.
3. **Save and checkpoint**. Gate: restore golden.
4. **Dialogue runner**: lines, choices, barks, subtitles via `SubtitleLine`. Gate: integration mission.
5. **Sequencer and camera**: spline sample, skip, `StreamingSource`. Gate: `bench_sequence` and a hitch test with prefetch.
6. **Population and data-layer overrides**. Gate: overrides pop on skip and fail.
7. **Dynamic slots** through behavior's gated intent layer, fallback, journalled line id. Gate: safety set.
8. **Replication hints** on the journal (with the replication owner). Gate: late-join test.
9. **Agent surface and mission-runner**. Gate: contract tests and one full sample mission.
10. **Graph adapters** in the editor crate (separate task; do not add an L6 dependency here).

### Context each task needs

This doc, the neighbour API sections named in the task, the sample mission, and the crate `AGENT.md`.

### Invariants to put in every prompt

1. The journal is the only progress state. Graphs are immutable after cook.
2. Clients do not evaluate quest graphs. The server (or the single-player world) does.
3. Every dynamic slot has a fallback line. A filter failure plays it.
4. Effects that change inventory, population or layers go out as events or calls on those modules' types. Do not reach into their internals.
5. No model runtime linked from this crate.
6. Skip applies latent effects once, in node-id order. It does not re-simulate the world.
7. No allocation on the idle-tick path.

### Known traps

- Evaluating the whole graph every tick "to be safe" and blowing the idle budget.
- Letting a dynamic line's raw string change quest state. Only a latched node and a `ChoiceId` may.
- Calling `euc_audio` from the server build. Use `SoundEventId` only.
- Adding a dependency on `euc_editor_graph` or `euc_script` to get a trait that should be registered at startup.
- Forgetting to pop `PopulationOverride`s when a sequence is skipped.

### Human review required

Story structure, tone, the safety filter and its lists, any new effect kind, and checkpoint semantics.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `narrative.`. Mutating commands need `world.write` and an audit entry. Tools follow `AgentSurface` (`Permission`, not the kernel's `Scope`).

| Command | Input | Output | Side effects |
|---|---|---|---|
| `narrative.list_missions` | `{world}` | `[{id, state}]` | None |
| `narrative.journal` | `{world, mission}` | Journal JSON | None |
| `narrative.validate` | `{asset}` | Diagnostics (node id, message) | None |
| `narrative.start` | `{world, mission}` | `{state}` | Activates the mission and its data layer |
| `narrative.choose` | `{world, choice}` | `{line_id}` | Records the choice |
| `narrative.skip` | `{world}` | `{checkpoint}` | Skip-to-checkpoint |
| `narrative.force_beat` | `{world, node}` | `{ok}` | Latches a node (dev builds only) |
| `narrative.dynamic_test` | `{slot, utterance}` | `{line_or_fallback, verdict, latency_ms}` | Dev only; goes through behavior's gated intent layer with a local backend |
| `narrative.validate_challenges` | `{}` | `{checked, ok, findings: [{path, message}]}` | None |
| `narrative.run_challenge` | `{challenge_asset, racers, ticks?}` | The result: subject's win and tier, each racer's status, place, time, splits, route and score, result blake3, ghost size | None; keeps nothing |

Invariants exposed to agents: the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| S | P2–P4 | P2: a camera beat before the final move. P3: the beat that closes the mission. P4: race and challenge definitions (the replay camera is gameplay-framework's). No dynamic lines | P5 needs branching missions, VO and cinematics |
| v2 | P5–P6 | Full graphs, dialogue, sequencer, cinematic cameras, phone and pager messages, checkpoints, dynamic slots, 10-language subtitles; P6 weekly content and activity messages as extra assets delivered live | P7 needs per-player journals in one persistent session, crowd scenes that stay inside the population budget, and sequences that stream across a 200 km² world without a prefetch stall |
| v3 | P7 | Per-player journals (P7 has one protagonist), interruption and resume of cinematics, mission packs mounted on a persistent world, recorded performances that replay without the model | — |

## Risks and open questions

- **Dynamic lines versus authored tone.** Mitigation: fallback line, allowed intents, human sign-off on the filter, journal stores the line id not a new model call on replay.
- **Cinematic hitches when prefetch is late.** Mitigation: a cut waits on `is_region_ready` up to 2 s, then fades rather than popping. The soak treats a pop as a failure.
- **Co-op choice conflicts.** Mitigation: server journal wins; the choosing player is the mission owner. Open question: shared votes. Not in v2.
- **`QuestHook` versus scripting.** A local trait object avoids an L4 peer edge the spec does not list. Proposed: keep it that way unless a game cannot express a beat as an effect.
- **Lipsync entry point.** Until animation names the call that starts a viseme clip, facial performance is a stub. Interface request above.
- **Seasonal content on a live game (P6).** Same runtime, new assets, remote-config feature flag from telemetry. No second quest VM.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| NAR-D1 | Graphs are data; the journal is the only progress | Save, replication and tests hash one object | A script VM as the source of truth |
| NAR-D2 | Server evaluates; clients present | Stops clients from granting objectives | Client-side quest logic with a server check after the fact |
| NAR-D3 | Dynamic lines cannot latch nodes | A model must not advance the story | Free-form dialogue that sets flags |
| NAR-D4 | No model runtime in this crate | [behavior](../game-ai/behavior.md) already hosts `NpcIntentModel` | A second ONNX/llama dependency |
| NAR-D5 | No dependency on `euc_script` or `euc_editor_graph` | Peer and upward edges the spec does not allow | Linking the script VM or the graph widget |
| NAR-D6 | Skip applies latent effects once | Designers can reason about skip | Re-simulating the skipped interval |
| NAR-D7 | Audio integration is `SoundEventId` only | Dedicated servers must not link the mixer | Depending on `euc_audio` |

