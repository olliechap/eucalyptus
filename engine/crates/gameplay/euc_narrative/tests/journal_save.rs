//! Journal saves and checkpoints (NARR-03): the journal saved at a checkpoint matches the
//! restore golden, restores there after a failure, round-trips through gameplay's save files, and
//! asks for checkpoint saves.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_gameplay::{MemorySaveStorage, SaveKind, SaveParticipant, Saves};
use euc_narrative::quest::{
    MissionJournal, MissionState, NodeState, ObjectiveState, QuestEffect, QuestEvent, QuestGraph,
    QuestKey, QuestNode, QuestNodeKind, QuestSource, JOURNAL_VERSION, QUEST_VERSION,
};
use euc_narrative::save::{request_checkpoint_save, JournalSaves, JOURNAL_SAVE_KEY};
use euc_narrative::NarrativeError;
use euc_reflect::LocKey;

const HEIST: &str = include_str!("data/heist.mquest");
const MISSION: AssetId = AssetId(0x51);

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn heist() -> QuestGraph {
    QuestSource::from_ron(HEIST).unwrap().cook(MISSION).unwrap()
}

fn apply(j: &mut MissionJournal, g: &QuestGraph, e: QuestEvent) -> Vec<QuestEffect> {
    let mut out = Vec::new();
    j.apply_event(g, e, &mut out).unwrap();
    out
}

/// The heist up to its checkpoint: started, three coins, the vault door.
fn at_checkpoint(g: &QuestGraph) -> MissionJournal {
    let mut j = MissionJournal::new(g, 0x5eed);
    apply(&mut j, g, QuestEvent::Start);
    apply(&mut j, g, QuestEvent::Overlap(key("vault_door")));
    let effects = apply(
        &mut j,
        g,
        QuestEvent::Item {
            item: key("coin"),
            count: 3,
        },
    );
    assert!(effects.contains(&QuestEffect::Checkpoint(1)));
    j
}

fn golden_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/heist_checkpoint.mjnl")
}

#[test]
fn checkpoint_journal_matches_the_restore_golden() {
    let g = heist();
    let bytes = at_checkpoint(&g).to_save_bytes();
    assert_eq!(&bytes[..4], b"MJNL");
    assert_eq!(
        bytes,
        at_checkpoint(&g).to_save_bytes(),
        "same play, same bytes"
    );
    // `EUC_BLESS=1` writes the golden after a deliberate format change; a person reviews it.
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::write(golden_path(), &bytes).unwrap();
    }
    let golden = std::fs::read(golden_path()).expect("tests/golden/heist_checkpoint.mjnl");
    assert_eq!(
        bytes, golden,
        "the saved journal changed; it is a save format change (narrative spec)"
    );

    // The golden loads, fails the loud way, and restores to the checkpoint.
    let mut j = MissionJournal::from_save_bytes(&g, &golden).unwrap();
    assert_eq!(j.to_save_bytes(), golden);
    assert_eq!(j.checkpoints().collect::<Vec<_>>(), [1]);
    apply(
        &mut j,
        &g,
        QuestEvent::Chose {
            choice: 7,
            option: 0,
        },
    );
    assert_eq!(j.state, MissionState::Failed);
    let mut out = Vec::new();
    j.restore(&g, 1, &mut out).unwrap();
    // The mission's layer reloads; nothing past the checkpoint latches on its own.
    assert_eq!(
        out,
        [QuestEffect::SetLayer {
            layer: key("heist_layer"),
            loaded: true
        }]
    );
    assert_eq!(
        j.to_save_bytes(),
        golden,
        "a restore is the journal as it was saved at the checkpoint"
    );
    assert_eq!(j.state, MissionState::Active);
    assert_eq!(j.node(&g, 60), Some(NodeState::Dormant));
    assert_eq!(j.objective(1).unwrap().state, ObjectiveState::Complete);
    assert_eq!(j.objective(3).unwrap().state, ObjectiveState::Active);
    assert!(j.choices.is_empty());

    // The quiet way still works after the retry.
    apply(
        &mut j,
        &g,
        QuestEvent::Chose {
            choice: 7,
            option: 1,
        },
    );
    apply(&mut j, &g, QuestEvent::Overlap(key("exit")));
    assert_eq!(j.state, MissionState::Succeeded);
    assert_eq!(j.choices, [(7, 1)]);
}

fn node(id: u32, kind: QuestNodeKind, effects: Vec<QuestEffect>) -> QuestNode {
    QuestNode {
        id,
        kind,
        effects,
        editor_pos: None,
    }
}

/// Start, checkpoint 1, a gate that starts a sequence, a trigger, checkpoint 2, then a trigger
/// to the end.
fn two_checkpoints() -> QuestGraph {
    QuestSource {
        version: QUEST_VERSION,
        title: LocKey(1),
        layer: None,
        failure: Default::default(),
        objectives: Vec::new(),
        nodes: vec![
            node(1, QuestNodeKind::Start, vec![]),
            node(2, QuestNodeKind::Checkpoint(1), vec![]),
            node(
                3,
                QuestNodeKind::Gate(euc_narrative::quest::Gate::Any),
                vec![QuestEffect::StartSequence(key("chase"))],
            ),
            node(
                4,
                QuestNodeKind::Trigger {
                    on: euc_narrative::quest::Predicate::Event(key("caught_up")),
                },
                vec![QuestEffect::SetTag {
                    tag: key("close"),
                    on: true,
                }],
            ),
            node(5, QuestNodeKind::Checkpoint(2), vec![]),
            node(
                6,
                QuestNodeKind::Trigger {
                    on: euc_narrative::quest::Predicate::Event(key("cornered")),
                },
                vec![],
            ),
            node(7, QuestNodeKind::Succeed, vec![]),
        ],
        edges: vec![(1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7)],
    }
    .cook(AssetId(0x77))
    .unwrap()
}

#[test]
fn restore_replays_what_follows_the_checkpoint() {
    let g = two_checkpoints();
    let mut j = MissionJournal::new(&g, 3);
    assert_eq!(
        apply(&mut j, &g, QuestEvent::Start),
        [
            QuestEffect::Checkpoint(1),
            QuestEffect::StartSequence(key("chase"))
        ]
    );
    let mut out = Vec::new();
    assert!(matches!(
        j.restore(&g, 2, &mut out),
        Err(NarrativeError::Invalid(_))
    ));
    assert_eq!(
        apply(&mut j, &g, QuestEvent::Event(key("caught_up"))),
        [
            QuestEffect::SetTag {
                tag: key("close"),
                on: true
            },
            QuestEffect::Checkpoint(2)
        ]
    );
    assert_eq!(j.checkpoints().collect::<Vec<_>>(), [1, 2]);
    let at_two = j.to_save_bytes();

    // Back to the first: the chase sequence starts again and the later checkpoint is gone.
    j.restore(&g, 1, &mut out).unwrap();
    assert_eq!(out, [QuestEffect::StartSequence(key("chase"))]);
    assert_eq!(j.checkpoint, Some(1));
    assert_eq!(j.checkpoints().collect::<Vec<_>>(), [1]);
    assert_eq!(j.node(&g, 4), Some(NodeState::Armed));
    assert_eq!(j.node(&g, 5), Some(NodeState::Dormant));
    out.clear();
    assert!(j.restore(&g, 2, &mut out).is_err());

    // Played forward again, it saves the same journal as the first time.
    apply(&mut j, &g, QuestEvent::Event(key("caught_up")));
    assert_eq!(j.to_save_bytes(), at_two);
    // Restoring the latest checkpoint is a no-op on progress.
    j.restore(&g, 2, &mut out).unwrap();
    assert!(out.is_empty());
    assert_eq!(j.to_save_bytes(), at_two);
}

#[test]
fn saved_journals_refuse_damage_and_other_graphs() {
    let g = heist();
    let bytes = at_checkpoint(&g).to_save_bytes();
    assert!(MissionJournal::from_save_bytes(&two_checkpoints(), &bytes).is_err());
    let mut newer = bytes.clone();
    newer[4] = 9;
    assert_eq!(
        MissionJournal::from_save_bytes(&g, &newer).map(|_| ()),
        Err(NarrativeError::BadVersion(9))
    );
    for cut in [0, 5, 40, bytes.len() - 1] {
        assert!(
            MissionJournal::from_save_bytes(&g, &bytes[..cut]).is_err(),
            "cut at {cut}"
        );
    }
    let mut long = bytes.clone();
    long.push(0);
    assert!(MissionJournal::from_save_bytes(&g, &long).is_err());
    // Every byte flipped either fails to load or loads to a journal that saves the same bytes
    // (an older version number saves as the current one).
    for i in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[i] ^= 0x01;
        if let Ok(j) = MissionJournal::from_save_bytes(&g, &bad) {
            assert_eq!(j.to_save_bytes()[6..], bad[6..], "byte {i}");
        }
    }
}

fn world_with_saves(graph: &Arc<QuestGraph>) -> World {
    let mut world = World::new(WorldDesc::default());
    let mut saves = Saves::new(MemorySaveStorage::new());
    saves.game_version = "test".into();
    saves.autosave_interval_secs = 0.0;
    saves
        .participants
        .push(Arc::new(JournalSaves::new(graph.clone())));
    world.insert_resource(saves);
    world
}

#[test]
fn the_journal_rides_in_gameplay_saves() {
    let g = Arc::new(heist());
    let mut world = world_with_saves(&g);
    world.insert_resource(at_checkpoint(&g));
    Saves::save_now(&world, "slot", SaveKind::Manual).unwrap();
    let saved = world.resource::<MissionJournal>().unwrap().to_save_bytes();

    // Fail the mission, then load: the journal is back at the checkpoint.
    let j = world.resource_mut::<MissionJournal>().unwrap();
    j.apply_event(
        &g,
        QuestEvent::Chose {
            choice: 7,
            option: 0,
        },
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(j.state, MissionState::Failed);
    Saves::load_now(&mut world, "slot").unwrap();
    let j = world.resource::<MissionJournal>().unwrap();
    assert_eq!(j.state, MissionState::Active);
    assert_eq!(j.to_save_bytes(), saved);

    // A save made before the mission loads as a journal that has not started.
    let mut early = world_with_saves(&g);
    Saves::save_now(&early, "before", SaveKind::Manual).unwrap();
    early.insert_resource(at_checkpoint(&g));
    Saves::load_now(&mut early, "before").unwrap();
    let j = early.resource::<MissionJournal>().unwrap();
    assert_eq!(j.state, MissionState::Inactive);
    assert_eq!(j.seed, 0x5eed);

    // The blob is versioned: a newer one is refused, a damaged one is an error, not a panic.
    let p = JournalSaves::new(g.clone());
    assert_eq!(p.key(), JOURNAL_SAVE_KEY);
    assert_eq!(p.version(), u32::from(JOURNAL_VERSION));
    assert!(p
        .load(&mut world, u32::from(JOURNAL_VERSION) + 1, &saved)
        .is_err());
    assert!(p
        .load(&mut world, u32::from(JOURNAL_VERSION), &saved[..20])
        .is_err());
}

#[test]
fn quest_checkpoints_ask_for_checkpoint_saves() {
    let g = Arc::new(heist());
    let mut world = world_with_saves(&g);
    assert!(!request_checkpoint_save(
        &mut world,
        &[QuestEffect::StartSequence(key("vault_opens"))]
    ));
    assert!(request_checkpoint_save(
        &mut world,
        &[QuestEffect::Checkpoint(1)]
    ));
    world.resource_mut::<Saves>().unwrap().checkpoint_saves = false;
    assert!(!request_checkpoint_save(
        &mut world,
        &[QuestEffect::Checkpoint(1)]
    ));
    let mut bare = World::new(WorldDesc::default());
    assert!(!request_checkpoint_save(
        &mut bare,
        &[QuestEffect::Checkpoint(1)]
    ));
}
