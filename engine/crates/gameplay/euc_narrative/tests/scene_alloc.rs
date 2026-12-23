//! NARR-09, invariant 7: idle runs of `narrative.dialogue`, `narrative.sequence` and
//! `narrative.scene` allocate nothing. The schedule itself allocates a fixed amount each run, so
//! each count is compared with the same number of runs of a world with as many systems that do
//! nothing. Its own test binary without libtest's harness, so nothing else allocates on another
//! thread while the counting allocator counts.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_audio_types::SoundEventId;
use euc_ecs::{SystemDesc, World, WorldDesc};
use euc_memory::CountingAllocator;
use euc_narrative::conversation::{
    add_dialogue_system, BarkLine, BarkSet, Conversations, DialogueLine, DialogueRunner,
    DialogueSettings, FactTable, SpeakerId, VoiceChannel,
};
use euc_narrative::mission::MissionDirector;
use euc_narrative::quest::{MissionJournal, QuestEvent, QuestKey, QuestSource};
use euc_narrative::scene::{
    add_scene_system, add_sequence_system, ActiveSequence, LayerOverride, SceneOverrideDef,
    SceneOverrideLibrary, SceneOverrides, SequenceLibrary, SequenceSettings,
};
use euc_reflect::LocKey;
use euc_world::LayerState;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const TICKS: u32 = 600;

const MISSION: &str = r#"(
    version: 1, title: 1, failure: Abandon,
    objectives: [(id: 1, text: 11)],
    nodes: [
        (id: 10, kind: Start),
        (id: 20, kind: Objective(objective: 1, on: Overlap("zone.a")), effects: [PushOverride("override.a")]),
        (id: 30, kind: Trigger(on: Overlap("zone.b"))),
        (id: 40, kind: Succeed),
    ],
    edges: [(10, 20), (20, 30), (30, 40)],
)"#;

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// The allocations of `TICKS` ticks of `world`'s schedule, after two to warm up.
fn ticks(world: &mut World) -> u64 {
    world.run_schedule();
    world.run_schedule();
    let before = allocations();
    for _ in 0..TICKS {
        world.run_schedule();
    }
    allocations() - before
}

/// What the schedule allocates by itself over `TICKS` ticks with three systems that do
/// nothing.
fn schedule_alone() -> u64 {
    let mut world = World::new(WorldDesc::default());
    for name in ["test.nothing.1", "test.nothing.2", "test.nothing.3"] {
        world.add_system_with(
            SystemDesc {
                name,
                reads: &[],
                writes: &[],
            },
            |_: &mut World| {},
        );
    }
    ticks(&mut world)
}

/// What `world`'s systems allocated over `TICKS` idle ticks beyond the schedule's own.
fn idle(world: &mut World) -> u64 {
    let base = schedule_alone();
    assert_eq!(base, schedule_alone(), "the schedule's own count is steady");
    ticks(world)
        .checked_sub(base)
        .expect("at least the schedule's own")
}

fn scene_world() -> World {
    let mut world = World::new(WorldDesc::default());
    add_dialogue_system(&mut world);
    add_sequence_system(&mut world);
    add_scene_system(&mut world);
    world.insert_resource(FactTable::default());
    world.insert_resource(Conversations::new(
        DialogueRunner::new(DialogueSettings::default(), 1),
        60,
    ));
    world.insert_resource(SequenceLibrary::default());
    world.insert_resource(ActiveSequence::new(60, SequenceSettings::default()));
    let mut lib = SceneOverrideLibrary::default();
    lib.insert(SceneOverrideDef {
        name: "override.a".into(),
        layers: vec![LayerOverride {
            layer: QuestKey::from_name("layer.a"),
            state: LayerState::Active,
        }],
        population: vec![QuestKey::from_name("profile.a")],
    })
    .unwrap();
    world.insert_resource(lib);
    world.insert_resource(SceneOverrides::new());
    world
}

/// The mission under way with its override node latched, as the mission system leaves it.
fn with_mission(world: &mut World) {
    let graph = Arc::new(
        QuestSource::from_ron(MISSION)
            .unwrap()
            .cook(AssetId(0xa1))
            .unwrap(),
    );
    let mut journal = MissionJournal::new(&graph, 1);
    let mut effects = Vec::new();
    journal
        .apply_event(&graph, QuestEvent::Start, &mut effects)
        .unwrap();
    journal
        .apply_event(
            &graph,
            QuestEvent::Overlap(QuestKey::from_name("zone.a")),
            &mut effects,
        )
        .unwrap();
    world.insert_resource(MissionDirector::new(graph, vec![]));
    world.insert_resource(journal);
}

fn main() {
    idle_scene_ticks_allocate_nothing();
    println!("idle_scene_ticks_allocate_nothing ... ok");
}

fn idle_scene_ticks_allocate_nothing() {
    // No mission, no sequence, an idle conversation runner.
    let mut world = scene_world();
    assert_eq!(idle(&mut world), 0, "nothing under way");

    // A mission with one latched PushOverride and nothing changing.
    let mut world = scene_world();
    with_mission(&mut world);
    world.run_schedule();
    assert_eq!(
        world.resource::<SceneOverrides>().unwrap().claims().len(),
        1,
        "the override is claimed"
    );
    assert_eq!(idle(&mut world), 0, "a mission holding an override");

    // The same with a bark cooldown running: the runner idle between barks.
    let mut world = scene_world();
    with_mission(&mut world);
    let bark = BarkSet {
        name: "bark.set".into(),
        lines: vec![BarkLine {
            line: DialogueLine {
                id: 1,
                speaker: SpeakerId::from_name("speaker_a"),
                text: LocKey::from_id("line.1"),
                voice: Some(SoundEventId::from_name("vo.line.1")),
                duration_s: 0.25,
                channel: VoiceChannel::Spoken,
            },
            weight: 1.0,
            needs: vec![],
        }],
    };
    world
        .resource_mut::<Conversations>()
        .unwrap()
        .runner
        .bark(
            &bark,
            euc_ecs::Entity::from_bits((1 << 32) | 3).unwrap(),
            &[],
        )
        .unwrap();
    for _ in 0..60 {
        world.run_schedule();
    }
    assert!(world.resource::<Conversations>().unwrap().runner.is_idle());
    assert_eq!(idle(&mut world), 0, "a bark cooldown running");
}
