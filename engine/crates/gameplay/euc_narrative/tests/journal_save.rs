//! Journal saves and checkpoints (NARR-03): the journal saved at a checkpoint matches the
//! restore golden, restores there after a failure, round-trips through gameplay's save files, and
//! asks for checkpoint saves.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_gameplay::{MemorySaveStorage, SaveKind, SaveParticipant, Saves};
use euc_narrative::quest::{
    LoadKind, MissionJournal, MissionState, NodeState, ObjectiveState, QuestEffect, QuestEvent,
    QuestGraph, QuestKey, QuestNode, QuestNodeKind, QuestSource, JOURNAL_VERSION, QUEST_VERSION,
};
use euc_narrative::save::{request_checkpoint_save, JournalLoaded, JournalSaves, JOURNAL_SAVE_KEY};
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
    let load = MissionJournal::from_save_bytes(&g, &golden).unwrap();
    assert_eq!(load.kind, LoadKind::Exact);
    assert!(load.effects.is_empty());
    let mut j = load.journal;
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
    // (an older version number saves as the current one). A flipped graph hash reads as a
    // patched mission, and since nothing changed it carries the progress over whole.
    for i in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[i] ^= 0x01;
        if let Ok(load) = MissionJournal::from_save_bytes(&g, &bad) {
            let again = load.journal.to_save_bytes();
            match load.kind {
                LoadKind::Exact => assert_eq!(again[6..], bad[6..], "byte {i}"),
                kind => {
                    assert_eq!(kind, LoadKind::Patched, "byte {i}");
                    assert_eq!(again, bytes, "byte {i}");
                }
            }
        }
    }
}

/// VER-07 fuzz find: a patched load whose progress table has lost the checkpoint node, while its
/// snapshot of that checkpoint remains, latched the checkpoint again and held two snapshots of
/// it, so the loaded journal saved a blob that no longer loaded.
#[test]
fn a_patched_load_that_latches_a_checkpoint_again_saves_a_loadable_journal() {
    let g = heist();
    let mut bytes = at_checkpoint(&g).to_save_bytes();
    // Another graph hash (a patched mission), and node 40, the checkpoint, renamed in the
    // progress table only: its first `(id, state)` entry, latched.
    bytes[52] ^= 0xff;
    let at = bytes
        .windows(5)
        .position(|w| w == [40, 0, 0, 0, 2])
        .unwrap();
    bytes[at + 1] = 7;
    let load = MissionJournal::from_save_bytes(&g, &bytes).unwrap();
    let saved = load.journal.to_save_bytes();
    let again = MissionJournal::from_save_bytes(&g, &saved).unwrap();
    assert_eq!(again.kind, LoadKind::Exact);
    assert_eq!(again.journal.to_save_bytes(), saved);
    assert_eq!(again.journal.checkpoints().count(), 1);
}

fn world_with_saves(graph: &Arc<QuestGraph>) -> World {
    let mut world = World::new(WorldDesc::default());
    let mut saves = Saves::new(MemorySaveStorage::new());
    saves.game_version = "test".into();
    saves.autosave_interval_secs = 0.0;
    saves.participants.push(Arc::new(JournalSaves::from_graphs([
        graph.clone(),
        Arc::new(two_checkpoints()),
    ])));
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

    assert_eq!(
        world.resource::<JournalLoaded>(),
        Some(&JournalLoaded::Loaded(LoadKind::Exact))
    );

    // A save made with no mission under way loads as no journal.
    let mut early = world_with_saves(&g);
    Saves::save_now(&early, "before", SaveKind::Manual).unwrap();
    early.insert_resource(at_checkpoint(&g));
    Saves::load_now(&mut early, "before").unwrap();
    assert!(early.resource::<MissionJournal>().is_none());

    // The save names its mission: a save of the other mission loads against that mission's
    // graph, whichever journal is live.
    let chase = Arc::new(two_checkpoints());
    let mut other = MissionJournal::new(&chase, 4);
    apply(&mut other, &chase, QuestEvent::Start);
    early.insert_resource(other.clone());
    Saves::save_now(&early, "chase", SaveKind::Manual).unwrap();
    early.insert_resource(at_checkpoint(&g));
    Saves::load_now(&mut early, "chase").unwrap();
    let j = early.resource::<MissionJournal>().unwrap();
    assert_eq!(j.mission, chase.mission());
    assert_eq!(j.to_save_bytes(), other.to_save_bytes());

    // The blob is versioned: a newer one is refused, a damaged one is an error, not a panic,
    // and a mission the game no longer has drops the journal and says so.
    let p = JournalSaves::from_graphs([g.clone()]);
    assert_eq!(p.key(), JOURNAL_SAVE_KEY);
    assert_eq!(p.version(), u32::from(JOURNAL_VERSION));
    assert!(p
        .load(&mut world, u32::from(JOURNAL_VERSION) + 1, &saved)
        .is_err());
    assert!(p
        .load(&mut world, u32::from(JOURNAL_VERSION), &saved[..20])
        .is_err());
    p.load(
        &mut world,
        u32::from(JOURNAL_VERSION),
        &other.to_save_bytes(),
    )
    .unwrap();
    assert!(world.resource::<MissionJournal>().is_none());
    assert_eq!(
        world.resource::<JournalLoaded>(),
        Some(&JournalLoaded::MissionGone(other.mission))
    );
}

#[test]
fn tables_that_break_play_are_damage() {
    let g = heist();
    // A count past its objective's need would overflow in play.
    let mut j = MissionJournal::new(&g, 1);
    apply(&mut j, &g, QuestEvent::Start);
    j.objectives[1].count = u16::MAX;
    let mut bad = j.to_save_bytes();
    assert!(MissionJournal::from_save_bytes(&g, &bad).is_err());
    // Read as a patched mission it is clamped instead, and play does not overflow.
    bad[22] ^= 0x01;
    let mut j = MissionJournal::from_save_bytes(&g, &bad).unwrap().journal;
    assert_eq!(j.objective(2).unwrap().count, 1);
    apply(&mut j, &g, QuestEvent::Overlap(key("vault_door")));

    // The heist's one snapshot ends the blob: checkpoint id, node 40, tables, answers seen,
    // and an empty queue.
    let saved = at_checkpoint(&g).to_save_bytes();
    let n = saved.len();
    assert_eq!(saved[n - 4..], [0; 4], "no queued nodes");
    let snap = (0..n - 8)
        .rev()
        .find(|&i| saved[i..i + 8] == [1, 0, 0, 0, 40, 0, 0, 0])
        .unwrap();
    // A snapshot of another checkpoint than its node's is damage,
    let mut wrong = saved.clone();
    wrong[snap] = 2;
    assert!(MissionJournal::from_save_bytes(&g, &wrong).is_err());
    // and so are more answers seen than the journal has.
    let mut answers = saved.clone();
    answers[n - 8] = 1;
    assert!(MissionJournal::from_save_bytes(&g, &answers).is_err());
}

#[test]
fn a_patched_objective_node_shows_its_objective() {
    let g = heist();
    let mut j = MissionJournal::new(&g, 1);
    apply(&mut j, &g, QuestEvent::Start);
    let saved = j.to_save_bytes();
    // Node 21 counts toward a new objective the save never saw.
    let moved = cook(
        &HEIST
            .replace(
                "(id: 3, text: 2003, optional: true),",
                "(id: 3, text: 2003, optional: true),\n        (id: 4, text: 2004),",
            )
            .replace(
                "Objective(objective: 2, on: Overlap",
                "Objective(objective: 4, on: Overlap",
            ),
    );
    let (mut j, kind, _) = load(&moved, &saved);
    assert_eq!(kind, LoadKind::Patched);
    assert_eq!(j.node(&moved, 21), Some(NodeState::Armed));
    assert_eq!(j.objective(4).unwrap().state, ObjectiveState::Active);
    apply(&mut j, &moved, QuestEvent::Overlap(key("vault_door")));
    assert_eq!(j.objective(4).unwrap().state, ObjectiveState::Complete);
}

fn cook(source: &str) -> QuestGraph {
    QuestSource::from_ron(source)
        .unwrap()
        .cook(MISSION)
        .unwrap()
}

fn load(g: &QuestGraph, bytes: &[u8]) -> (MissionJournal, LoadKind, Vec<QuestEffect>) {
    let load = MissionJournal::from_save_bytes(g, bytes).unwrap();
    (load.journal, load.kind, load.effects)
}

/// The heist at its checkpoint, saved, then loaded into patched cuts of the mission.
#[test]
fn saves_survive_a_patched_mission() {
    let saved = at_checkpoint(&heist()).to_save_bytes();

    // A bigger reward: the progress carries over and the new reward is paid.
    let richer = cook(&HEIST.replace("count: 5", "count: 9"));
    let (mut j, kind, effects) = load(&richer, &saved);
    assert_eq!((kind, effects), (LoadKind::Patched, vec![]));
    assert_eq!(j.checkpoints().collect::<Vec<_>>(), [1]);
    assert_eq!(j.node(&richer, 50), Some(NodeState::Armed));
    apply(
        &mut j,
        &richer,
        QuestEvent::Chose {
            choice: 7,
            option: 1,
        },
    );
    let end = apply(&mut j, &richer, QuestEvent::Overlap(key("exit")));
    assert!(end.contains(&QuestEffect::GiveItem {
        item: key("gold"),
        count: 9
    }));
    assert_eq!(j.state, MissionState::Succeeded);

    // New nodes: one behind the start arms at once, one ahead waits its turn.
    let longer = cook(
        &HEIST
            .replace(
                "(id: 70,",
                "(id: 25, kind: Trigger(on: Interact(\"radio\"))),\n        (id: 65, kind: Trigger(on: Overlap(\"van\"))),\n        (id: 70,",
            )
            .replace("(61, 70)", "(61, 65), (65, 70), (10, 25)"),
    );
    let (mut j, kind, effects) = load(&longer, &saved);
    assert_eq!((kind, effects), (LoadKind::Patched, vec![]));
    assert_eq!(j.node(&longer, 25), Some(NodeState::Armed));
    assert_eq!(j.node(&longer, 65), Some(NodeState::Dormant));
    apply(
        &mut j,
        &longer,
        QuestEvent::Chose {
            choice: 7,
            option: 1,
        },
    );
    apply(&mut j, &longer, QuestEvent::Overlap(key("exit")));
    assert_eq!(j.state, MissionState::Active);
    apply(&mut j, &longer, QuestEvent::Overlap(key("van")));
    assert_eq!(j.state, MissionState::Succeeded);

    // The optional objective cut: it is gone from the journal and the rest plays on.
    let shorter = cook(
        &HEIST
            .replace("        (id: 3, text: 2003, optional: true),\n", "")
            .replace(
                "        (id: 22, kind: Objective(objective: 3, on: Interact(\"safe\"))),\n",
                "",
            )
            .replace(", (10, 22)", ""),
    );
    let (j, kind, _) = load(&shorter, &saved);
    assert_eq!(kind, LoadKind::Patched);
    assert!(j.objective(3).is_none());
    assert_eq!(j.objective(1).unwrap().state, ObjectiveState::Complete);
    assert_eq!(j.node(&shorter, 50), Some(NodeState::Armed));

    // Patched progress saves by id like any other: it loads exactly into its own graph.
    let (_, kind, _) = load(&shorter, &j.to_save_bytes());
    assert_eq!(kind, LoadKind::Exact);
}

#[test]
fn a_patch_that_breaks_progress_falls_back() {
    let g = heist();
    let mut past = at_checkpoint(&g);
    apply(
        &mut past,
        &g,
        QuestEvent::Chose {
            choice: 7,
            option: 1,
        },
    );
    let saved = past.to_save_bytes();

    // The exit trigger the save waits on became a gate: back to the checkpoint, where the
    // branch is asked again and the layer reloads.
    let gated = cook(&HEIST.replace("kind: Trigger(on: Overlap(\"exit\"))", "kind: Gate(Any)"));
    let (j, kind, effects) = load(&gated, &saved);
    assert_eq!(kind, LoadKind::FromCheckpoint(1));
    assert_eq!(
        effects,
        [QuestEffect::SetLayer {
            layer: key("heist_layer"),
            loaded: true
        }]
    );
    assert_eq!(j.node(&gated, 50), Some(NodeState::Armed));
    assert!(j.choices.is_empty());

    // The vault door now counts toward a new objective the save never saw: nothing saved
    // fits, so the mission starts again.
    let moved = cook(
        &HEIST
            .replace(
                "(id: 3, text: 2003, optional: true),",
                "(id: 3, text: 2003, optional: true),\n        (id: 4, text: 2004),",
            )
            .replace(
                "Objective(objective: 2, on: Overlap",
                "Objective(objective: 4, on: Overlap",
            ),
    );
    let (j, kind, effects) = load(&moved, &saved);
    assert_eq!(kind, LoadKind::FromStart);
    assert_eq!(
        effects,
        [QuestEffect::SetLayer {
            layer: key("heist_layer"),
            loaded: true
        }]
    );
    assert_eq!(j.state, MissionState::Active);
    assert_eq!(j.node(&moved, 21), Some(NodeState::Armed));
    assert_eq!(j.seed, 0x5eed);
    assert!(j.checkpoints().next().is_none());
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
