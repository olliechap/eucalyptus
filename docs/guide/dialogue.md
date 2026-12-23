# Dialogue and scenes

A game whose characters talk, ask the player to choose, mutter barks in passing or play a
cutscene that changes the world needs conversations, choices that a mission can wait on, voice
lines and scene changes that are put back when the beat ends. `euc_narrative` has all of that
(NARR-04, NARR-05, NARR-09). It never touches the mixer or a widget: it raises events, and the
game's client turns them into sound and text.

## What is built

- **Conversations from RON.** A `DialogueGraph` (`.mdlg`, version 2) is nodes: `Line`, `Lines`
  (one line drawn by weight among the variants whose condition holds), `Choice` (options, a
  default, an optional timeout, an optional `id`), `Condition` (the first arm that holds, else
  `otherwise`) and `Event` (a gameplay event by name). `DialogueGraph::from_ron` checks it.
- **Conditions over facts.** `DialogueCondition` reads a `FactTable` resource the game fills
  (tags as 0 or 1, item counts, flags), the mission's objectives and state, and earlier answers.
  Narrative never writes the table.
- **Choices that answer missions.** A choice with an `id` raises `DialogueEvent::Chose`, sent to
  the mission as `QuestEvent::Chose`, so a quest `Branch` with that choice id follows it. A
  conversation's end is `QuestEvent::DialogueFinished`, an `Event` node is `QuestEvent::Event`.
- **Barks.** `DialogueRunner::bark` draws a line from a `BarkSet` by weight, with cooldowns;
  barks lose to conversations.
- **Sequences from a library.** A mission's `StartSequence` effect plays the named `Sequence` from
  the `SequenceLibrary` resource; `play_sequence` plays one the game starts; `skip_sequence`
  skips to the next checkpoint (off when `narrative.skip_enabled` is false).
- **Scene overrides.** A `.mscene` file names sets of data layer states and population profiles.
  A mission's `PushOverride`, a sequence's `overrides` or the game's `SceneOverrides::claim`
  hold a set; it pops when the claim ends (the sequence ends or is skipped past, the mission
  fails, succeeds or retries). `SceneOverrides::apply_layers` makes a `DataLayerTable` follow and
  puts each layer back.

## Setting up the world

Add the systems in this order, once: mission, dialogue, sequence, scene.

```rust
use euc_narrative::conversation::{add_dialogue_system, Conversations, DialogueRunner, DialogueSettings, FactTable};
use euc_narrative::mission::add_mission_system;
use euc_narrative::scene::{add_scene_system, add_sequence_system, ActiveSequence, SceneOverrideLibrary,
    SceneOverrides, SequenceLibrary, SequenceSettings};

add_mission_system(&mut world);
add_dialogue_system(&mut world);
add_sequence_system(&mut world);
add_scene_system(&mut world);
world.insert_resource(FactTable::default());
world.insert_resource(Conversations::new(DialogueRunner::new(DialogueSettings::from_settings(&settings), seed), 60));
world.insert_resource(SequenceLibrary::default()); // insert each Arc<Sequence>
world.insert_resource(ActiveSequence::new(60, SequenceSettings::from_settings(&settings)));
world.insert_resource(SceneOverrideLibrary::from_ron(&std::fs::read_to_string("content/scene.mscene")?)?);
world.insert_resource(SceneOverrides::new());
```

Start a conversation with `start_conversation(world, graph, &[(speaker, entity)])` and answer the
open choice with `choose_in_conversation(world, index)`, where `index` is one of the authored
indices `DialogueEvent::Choices` offered. Events reach the next system on the next tick.

After the scene system runs, where the game owns its world partition:

```rust
let mut scene = world.remove_resource::<SceneOverrides>().unwrap();
scene.apply_layers(partition.layers_mut(), tick);
world.insert_resource(scene);
```

`SceneChange::Population` events name the population profiles to push and pop until
`euc_population` does it itself (NARR-22).

## A voice bridge

On the client, play `Voice` and stop `VoiceCut`:

```rust
let mut playing: BTreeMap<(u32, Option<Entity>), EventInstance> = BTreeMap::new();
for e in world.read_events::<DialogueEvent>() {
    match e {
        DialogueEvent::Voice { event, speaker, line, channel } => {
            // Spoken plays on the speaker's emitter; radio, phone and narration on 2D buses.
            let emitter = if channel == VoiceChannel::Spoken { speaker } else { None };
            let instance = audio.post(event, emitter, &[]);
            playing.insert((line, speaker), instance);
        }
        DialogueEvent::VoiceCut { line, speaker } => {
            if let Some(instance) = playing.remove(&(line, speaker)) {
                audio.stop(instance, 80);
            }
        }
        _ => {}
    }
}
```

Line timing is the authored duration, never the sound's length.

## Drawing subtitles and choices

`DialogueEvent::Subtitle` carries the `LocKey`, the speaker and how long to show it; draw it with
`euc_ui`'s `Subtitle` widget (its `SubtitleSettings` are the player's). `DialogueEvent::Choices`
lists the offered option texts and their authored `indices`: show them in a `Menu` screen and
pass the picked one's authored index to `choose_in_conversation`.

## Not built yet

- The cooked `.mdlgb` and checks that every `LocKey` is in the string table (NARR-20).
- Lipsync on voiced lines (NARR-21).
- Population overrides applied through `euc_population` (NARR-22).
- Bark priority, scored barks and behaviour brains asking for barks (NARR-23).
- Phone and pager messages (NARR-10) and dynamic lines (NARR-11).
