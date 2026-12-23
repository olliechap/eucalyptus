//! A mission that waits on a conversation (NARR-09, the spec's integration row): the mission,
//! dialogue, sequence and scene systems in that order; a conversation's event, answer and end
//! drive the journal; a checkpoint pushes a scene override and starts a sequence; a save at the
//! checkpoint reloads into a fresh world and plays on to the same journal; overrides pop on a
//! skip and on a fail; and the whole run is deterministic.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::{
    AttributeSet, AttributeSetDef, ControllerKind, DamageSource, DamageTaker, Killed,
    MemorySaveStorage, PlayerController, PlayerId, SaveKind, Saves,
};
use euc_narrative::conversation::{
    add_dialogue_system, choose_in_conversation, start_conversation, ChoiceOption, Cmp,
    ConditionArm, Conversations, DialogueCondition, DialogueEvent, DialogueGraph, DialogueLine,
    DialogueNode, DialogueRunner, DialogueSettings, FactTable, LineVariant, SpeakerId,
    VoiceChannel,
};
use euc_narrative::mission::{
    add_mission_system, retry_mission, start_mission, FailRule, MissionDirector,
};
use euc_narrative::quest::{
    MissionJournal, MissionState, NodeState, QuestEffect, QuestEvent, QuestGraph, QuestKey,
    QuestSource,
};
use euc_narrative::save::JournalSaves;
use euc_narrative::scene::{
    add_scene_system, add_sequence_system, skip_sequence, ActiveSequence, LayerOverride,
    SceneChange, SceneOverrideDef, SceneOverrideLibrary, SceneOverrides, SequenceLibrary,
    SequenceSettings,
};
use euc_narrative::tracks::{EffectKey, SequenceEvent, Track};
use euc_narrative::{CameraShot, Sequence, SEQUENCE_VERSION};
use euc_reflect::LocKey;
use euc_world::{
    DataLayer, DataLayerId, DataLayerKind, DataLayerTable, LayerCondition, LayerState,
    PartitionRole,
};

const SPEAKER_A: SpeakerId = SpeakerId::from_name("speaker_a");
const SET: &str = r#"(
    name: "body",
    attributes: [(name: "health", default: 100.0, min: Some(0.0), max: Some(100.0))],
)"#;

/// Start → objective 1 on `zone.a` → (objective 2 on the conversation's end, a trigger on its
/// event, branch 7) → option 0: checkpoint 1 pushing `override.a` and starting `seq.a`;
/// option 1: fail. The checkpoint, objective 2 and the trigger gate the exit, then success.
const MISSION: &str = r#"(
    version: 1, title: 1, failure: Checkpoint,
    objectives: [(id: 1, text: 11), (id: 2, text: 12)],
    nodes: [
        (id: 10, kind: Start),
        (id: 20, kind: Objective(objective: 1, on: Overlap("zone.a"))),
        (id: 21, kind: Objective(objective: 2, on: DialogueFinished("talk.a"))),
        (id: 22, kind: Trigger(on: Event("talk.event"))),
        (id: 50, kind: Branch(choice: 7)),
        (id: 60, kind: Checkpoint(1), effects: [PushOverride("override.a"), StartSequence("seq.a")]),
        (id: 61, kind: Fail),
        (id: 70, kind: Gate(All)),
        (id: 80, kind: Trigger(on: Overlap("zone.exit"))),
        (id: 90, kind: Succeed),
    ],
    edges: [(10, 20), (20, 21), (20, 22), (20, 50), (50, 60), (50, 61), (60, 70), (21, 70),
            (22, 70), (70, 80), (80, 90)],
)"#;

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn graph() -> Arc<QuestGraph> {
    Arc::new(
        QuestSource::from_ron(MISSION)
            .unwrap()
            .cook(AssetId(0xd9))
            .unwrap(),
    )
}

fn line(id: u32) -> DialogueLine {
    DialogueLine {
        id,
        speaker: SPEAKER_A,
        text: LocKey::from_id(&format!("line.{id}")),
        voice: None,
        duration_s: 0.5,
        channel: VoiceChannel::Spoken,
    }
}

/// Two variant lines, a condition on `fact.trust`, choice 7, the event node, the end.
fn talk() -> Arc<DialogueGraph> {
    let option = |i: u32, next| ChoiceOption {
        text: LocKey::from_id(&format!("option.{i}")),
        next,
        when: None,
    };
    let g = DialogueGraph {
        version: 2,
        name: "talk.a".into(),
        start: 0,
        nodes: vec![
            DialogueNode::Lines {
                variants: vec![
                    LineVariant {
                        line: line(1),
                        weight: 1.0,
                        when: None,
                    },
                    LineVariant {
                        line: line(2),
                        weight: 1.0,
                        when: None,
                    },
                ],
                next: Some(1),
            },
            DialogueNode::Condition {
                arms: vec![ConditionArm {
                    when: DialogueCondition::Fact {
                        key: key("fact.trust"),
                        cmp: Cmp::Ge,
                        value: 1,
                    },
                    next: Some(2),
                }],
                otherwise: Some(3),
            },
            DialogueNode::Line {
                line: line(3),
                next: Some(4),
            },
            DialogueNode::Line {
                line: line(4),
                next: Some(4),
            },
            DialogueNode::Choice {
                id: Some(7),
                options: vec![option(0, Some(5)), option(1, Some(5))],
                default: 0,
                timeout_s: 0.0,
            },
            DialogueNode::Event {
                name: "talk.event".into(),
                next: None,
            },
        ],
    };
    g.validate().unwrap();
    Arc::new(g)
}

fn shot() -> CameraShot {
    CameraShot {
        start_s: 0.0,
        position: [0.0, 2.0, 5.0],
        look_at: [0.0, 0.0, 0.0],
        fov_deg: 50.0,
        cut: true,
    }
}

fn seq_a() -> Sequence {
    Sequence {
        version: SEQUENCE_VERSION,
        name: "seq.a".into(),
        length_s: 3.0,
        shots: vec![shot()],
        checkpoints: vec![1.0],
        rails: vec![],
        tracks: vec![Track::Events {
            keys: vec![EffectKey {
                t: 2.0,
                effect: QuestEffect::SetTag {
                    tag: key("tag.seq"),
                    on: true,
                },
            }],
        }],
        overrides: vec![key("override.seq")],
    }
}

fn overrides() -> SceneOverrideLibrary {
    let set = |name: &str, layers: &[(&str, LayerState)], population: &[&str]| SceneOverrideDef {
        name: name.into(),
        layers: layers
            .iter()
            .map(|(l, s)| LayerOverride {
                layer: key(l),
                state: *s,
            })
            .collect(),
        population: population.iter().map(|p| key(p)).collect(),
    };
    let mut lib = SceneOverrideLibrary::default();
    lib.insert(set(
        "override.a",
        &[("layer.a", LayerState::Active)],
        &["profile.a"],
    ))
    .unwrap();
    lib.insert(set(
        "override.seq",
        &[
            ("layer.seq", LayerState::Active),
            ("layer.c", LayerState::Loaded),
        ],
        &["profile.seq"],
    ))
    .unwrap();
    lib
}

fn layers() -> DataLayerTable {
    let layer = |id, name: &str, condition| DataLayer {
        id: DataLayerId(id),
        name: name.into(),
        kind: DataLayerKind::Mission,
        priority: 0,
        replicated: false,
        condition,
    };
    let mut t = DataLayerTable::new(
        PartitionRole::Server,
        vec![
            layer(1, "layer.a", LayerCondition::Manual),
            layer(2, "layer.seq", LayerCondition::Manual),
            layer(3, "layer.c", LayerCondition::Always),
        ],
    )
    .unwrap();
    t.evaluate(0, &Default::default());
    t
}

struct Game {
    world: World,
    graph: Arc<QuestGraph>,
    player: Entity,
    table: DataLayerTable,
    tick: u64,
    /// One FNV-1a hash per tick of what the systems sent.
    hashes: Vec<u64>,
}

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *hash ^= u64::from(*b);
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

impl Game {
    fn new(seed: u64, saves: Option<Saves>) -> Self {
        let graph = graph();
        let mut world = World::new(WorldDesc::default());
        add_mission_system(&mut world);
        add_dialogue_system(&mut world);
        add_sequence_system(&mut world);
        add_scene_system(&mut world);
        let mut facts = FactTable::default();
        facts.set(key("fact.trust"), 1);
        world.insert_resource(facts);
        world.insert_resource(Conversations::new(
            DialogueRunner::new(DialogueSettings::default(), seed),
            60,
        ));
        let mut seqs = SequenceLibrary::default();
        seqs.insert(Arc::new(seq_a()));
        world.insert_resource(seqs);
        world.insert_resource(ActiveSequence::new(60, SequenceSettings::default()));
        world.insert_resource(overrides());
        world.insert_resource(SceneOverrides::new());
        if let Some(mut s) = saves {
            s.autosave_interval_secs = 0.0;
            s.checkpoint_saves = false;
            s.participants
                .push(Arc::new(JournalSaves::from_graphs([graph.clone()])));
            world.insert_resource(s);
        }
        let player = world.spawn();
        world
            .insert(
                player,
                AttributeSet::new(&AttributeSetDef::from_ron(SET).unwrap()),
            )
            .unwrap();
        world.insert(player, DamageTaker::default()).unwrap();
        let controller = world.spawn();
        world
            .insert(
                controller,
                PlayerController {
                    player: PlayerId(1),
                    kind: ControllerKind::LocalHuman,
                    pawn: Some(player),
                    camera_rig: None,
                },
            )
            .unwrap();
        Self {
            world,
            graph,
            player,
            table: layers(),
            tick: 0,
            hashes: Vec::new(),
        }
    }

    fn start(&mut self, seed: u64) {
        start_mission(
            &mut self.world,
            MissionDirector::new(self.graph.clone(), vec![FailRule::PlayerKilled]),
            seed,
        );
    }

    fn run(&mut self, n: usize) {
        for _ in 0..n {
            self.world.run_schedule();
            self.tick += 1;
            self.world
                .resource_mut::<SceneOverrides>()
                .unwrap()
                .apply_layers(&mut self.table, self.tick);
            // The game's own condition pass: a layer whose override was cleared follows its
            // condition again.
            self.table.evaluate(self.tick, &Default::default());
            let mut h = 0xcbf2_9ce4_8422_2325u64;
            for e in self.world.read_events::<DialogueEvent>() {
                fnv(&mut h, format!("{e:?}").as_bytes());
            }
            for e in self.world.read_events::<SequenceEvent>() {
                fnv(&mut h, format!("{e:?}").as_bytes());
            }
            for e in self.world.read_events::<SceneChange>() {
                fnv(&mut h, format!("{e:?}").as_bytes());
            }
            for e in self.world.read_events::<QuestEffect>() {
                fnv(&mut h, format!("{e:?}").as_bytes());
            }
            self.hashes.push(h);
        }
    }

    fn journal(&self) -> &MissionJournal {
        self.world.resource::<MissionJournal>().unwrap()
    }

    fn node(&self, id: u32) -> Option<NodeState> {
        self.journal().node(&self.graph, id)
    }

    fn talk(&mut self) {
        start_conversation(&mut self.world, talk(), &[(SPEAKER_A, self.player)]).unwrap();
    }

    fn conversation_waits(&self) -> bool {
        self.world
            .resource::<Conversations>()
            .unwrap()
            .runner
            .in_conversation()
    }

    /// Plays up to the open choice: the overlap, the conversation's lines.
    fn play_to_choice(&mut self) {
        self.world.send_event(QuestEvent::Overlap(key("zone.a")));
        self.run(2);
        assert_eq!(self.node(20), Some(NodeState::Latched));
        self.talk();
        self.run(2 * 30 + 10);
        assert!(self.conversation_waits(), "waiting on the choice");
    }

    /// Answers `option` and runs until the checkpoint (or the fail) has latched.
    fn answer(&mut self, option: usize) {
        choose_in_conversation(&mut self.world, option).unwrap();
        self.run(3);
    }

    fn journal_hash(&self) -> String {
        blake3::hash(&self.journal().to_save_bytes())
            .to_hex()
            .to_string()
    }
}

#[test]
fn a_mission_waits_on_a_conversation_choice() {
    let run = |reload: bool| {
        let mut g = Game::new(5, Some(Saves::new(MemorySaveStorage::new())));
        g.start(5);
        g.play_to_choice();
        assert_eq!(g.node(50), Some(NodeState::Armed));
        assert_eq!(g.node(22), Some(NodeState::Armed));
        g.answer(0);
        assert_eq!(
            g.node(22),
            Some(NodeState::Latched),
            "the event node's event arrived"
        );
        assert_eq!(
            g.node(50),
            Some(NodeState::Latched),
            "the choice latched the branch"
        );
        assert_eq!(
            g.node(21),
            Some(NodeState::Latched),
            "the finish completed objective 2"
        );
        assert_eq!(g.node(60), Some(NodeState::Latched));
        assert_eq!(g.journal().checkpoint, Some(1));
        assert_eq!(g.journal().choices, vec![(7, 0)]);
        if reload {
            Saves::save_now(&g.world, "cp", SaveKind::Checkpoint).unwrap();
            let bytes = {
                let s = g.world.resource::<Saves>().unwrap();
                s.storage.read("cp").unwrap()
            };
            let storage = MemorySaveStorage::new();
            euc_gameplay::SaveStorage::write(&storage, "cp", &bytes).unwrap();
            let mut fresh = Game::new(5, Some(Saves::new(storage)));
            fresh
                .world
                .insert_resource(MissionDirector::new(fresh.graph.clone(), vec![]));
            Saves::load_now(&mut fresh.world, "cp").unwrap();
            assert_eq!(fresh.journal().to_save_bytes(), g.journal().to_save_bytes());
            g = fresh;
        }
        g.world.send_event(QuestEvent::Overlap(key("zone.exit")));
        g.run(2);
        assert_eq!(g.journal().state, MissionState::Succeeded);
        g.journal_hash()
    };
    let straight = run(false);
    let reloaded = run(true);
    println!("journal hash {straight}");
    assert_eq!(straight, reloaded);

    // The other option fails the mission.
    let mut g = Game::new(5, None);
    g.start(5);
    g.play_to_choice();
    g.answer(1);
    assert_eq!(g.journal().state, MissionState::Failed);
    assert_eq!(g.node(61), Some(NodeState::Latched));
}

#[test]
fn overrides_pop_on_skip_and_fail() {
    let mut g = Game::new(5, None);
    let before: Vec<LayerState> = (1..=3).map(|i| g.table.state(DataLayerId(i))).collect();
    assert_eq!(
        before,
        vec![
            LayerState::Inactive,
            LayerState::Inactive,
            LayerState::Active
        ]
    );
    g.start(5);
    g.play_to_choice();
    g.answer(0);
    g.run(2);
    // The mission's set and the sequence's are applied.
    assert_eq!(g.table.state(DataLayerId(1)), LayerState::Active);
    assert_eq!(g.table.state(DataLayerId(2)), LayerState::Active);
    assert_eq!(g.table.state(DataLayerId(3)), LayerState::Loaded);
    assert!(g
        .world
        .resource::<ActiveSequence>()
        .unwrap()
        .sequencer
        .is_playing());
    // Skip past the end: the sequence's layers go back on the next scene run, the mission's
    // stay.
    while skip_sequence(&mut g.world) {}
    g.run(1);
    assert_eq!(g.table.state(DataLayerId(1)), LayerState::Active);
    assert_eq!(g.table.state(DataLayerId(2)), LayerState::Inactive);
    assert_eq!(g.table.state(DataLayerId(3)), LayerState::Active);
    assert!(!g.table.is_overridden(DataLayerId(3)));
    // Fail the mission: the player is killed.
    g.world.send_event(Killed {
        victim: g.player,
        killer: None,
        source: DamageSource::Weapon { shot_seq: 1 },
    });
    let mut changes = Vec::new();
    for _ in 0..3 {
        g.run(1);
        changes.extend(g.world.read_events::<SceneChange>());
    }
    assert_eq!(g.journal().state, MissionState::Failed);
    let now: Vec<LayerState> = (1..=3).map(|i| g.table.state(DataLayerId(i))).collect();
    assert_eq!(now, before, "every layer back as before any claim");
    assert!(changes.contains(&SceneChange::Population {
        name: key("profile.a"),
        on: false
    }));
    assert!(changes.contains(&SceneChange::Layer {
        layer: key("layer.a"),
        state: None
    }));
    // A retry to the checkpoint claims the mission's set again.
    retry_mission(&mut g.world).unwrap();
    g.run(2);
    assert_eq!(g.journal().state, MissionState::Active);
    assert_eq!(g.table.state(DataLayerId(1)), LayerState::Active);
    assert_eq!(
        g.world.resource::<SceneOverrides>().unwrap().population(),
        &[key("profile.a")]
    );
}

/// The integration run's per-tick hashes for `seed`.
fn hashes(seed: u64) -> Vec<u64> {
    let mut g = Game::new(seed, None);
    g.start(seed);
    g.play_to_choice();
    g.answer(0);
    g.run(4 * 60);
    g.world.send_event(QuestEvent::Overlap(key("zone.exit")));
    g.run(3);
    assert_eq!(g.journal().state, MissionState::Succeeded);
    g.hashes
}

#[test]
fn scene_runs_are_deterministic() {
    assert_eq!(hashes(11), hashes(11));
    // The seed reaches the line variants.
    assert!(
        (0..50).any(|s| hashes(s) != hashes(s + 1)),
        "the seed never changed a line"
    );
}
