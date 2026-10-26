//! The mission runner (NARR-06): a bot plays the sample heist headless both ways through its
//! branch, stops at checkpoints, and gives the same journal every run.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_narrative::quest::{
    MissionState, ObjectiveState, QuestEffect, QuestEvent, QuestKey, QuestNode, QuestNodeKind,
    QuestSource, QUEST_VERSION,
};
use euc_narrative::runner::{MissionRunner, RunEnd};
use euc_reflect::LocKey;

const HEIST: &str = include_str!("data/heist.mquest");

fn runner(choices: &[(u32, u32)]) -> MissionRunner {
    let graph = QuestSource::from_ron(HEIST)
        .unwrap()
        .cook(AssetId(0x51))
        .unwrap();
    MissionRunner::new(Arc::new(graph), 9, choices.iter().copied().collect())
}

#[test]
fn the_bot_plays_the_sample_mission_through() {
    let mut r = runner(&[(7, 1)]);
    let mut log = Vec::new();
    assert_eq!(r.run(100, None, &mut log).unwrap(), RunEnd::Succeeded);
    let events: Vec<QuestEvent> = log.iter().map(|s| s.event).collect();
    let key = QuestKey::from_name;
    assert_eq!(
        events,
        [
            QuestEvent::Start,
            // The lowest armed node first: the coins, then the door, then the safe.
            QuestEvent::Item {
                item: key("coin"),
                count: 3
            },
            QuestEvent::Overlap(key("vault_door")),
            QuestEvent::Interact(key("safe")),
            QuestEvent::Chose {
                choice: 7,
                option: 1
            },
            QuestEvent::Overlap(key("exit")),
        ]
    );
    let effects: Vec<QuestEffect> = log.iter().flat_map(|s| s.effects.clone()).collect();
    assert!(effects.contains(&QuestEffect::Checkpoint(1)));
    assert_eq!(
        effects.last(),
        Some(&QuestEffect::GiveItem {
            item: key("gold"),
            count: 5
        })
    );
    assert!(r
        .journal
        .objectives
        .iter()
        .all(|o| o.state == ObjectiveState::Complete));
    // Nothing left to do.
    assert!(r.step().unwrap().is_none());

    // The other answer fails, and the same play gives the same journal.
    let mut loud = runner(&[]);
    assert_eq!(
        loud.run(100, None, &mut Vec::new()).unwrap(),
        RunEnd::Failed
    );
    let mut again = runner(&[]);
    again.run(100, None, &mut Vec::new()).unwrap();
    assert_eq!(loud.journal_hash(), again.journal_hash());
    assert_ne!(loud.journal_hash(), r.journal_hash());
}

#[test]
fn runs_stop_at_checkpoints_and_budgets() {
    let mut r = runner(&[(7, 1)]);
    let mut log = Vec::new();
    assert_eq!(
        r.run(100, Some(None), &mut log).unwrap(),
        RunEnd::Checkpoint(1)
    );
    assert_eq!(r.journal.state, MissionState::Active);
    assert_eq!(r.journal.checkpoint, Some(1));
    // A checkpoint the mission does not have: it plays to the end.
    assert_eq!(
        r.run(100, Some(Some(9)), &mut log).unwrap(),
        RunEnd::Succeeded
    );
    let mut short = runner(&[]);
    assert_eq!(
        short.run(2, None, &mut Vec::new()).unwrap(),
        RunEnd::OutOfSteps
    );
}

#[test]
fn a_mission_with_nothing_armed_stalls() {
    // Option 0 leads to a gate with no way on, so the succeed node is never reached.
    let node = |id, kind| QuestNode {
        id,
        kind,
        effects: Vec::new(),
        editor_pos: None,
    };
    let graph = QuestSource {
        version: QUEST_VERSION,
        title: LocKey(1),
        layer: None,
        failure: Default::default(),
        objectives: Vec::new(),
        nodes: vec![
            node(1, QuestNodeKind::Start),
            node(2, QuestNodeKind::Branch { choice: 1 }),
            node(3, QuestNodeKind::Gate(euc_narrative::quest::Gate::All)),
            node(4, QuestNodeKind::Succeed),
        ],
        edges: vec![(1, 2), (2, 3), (2, 4), (1, 3)],
    }
    .cook(AssetId(2))
    .unwrap();
    let mut r = MissionRunner::new(Arc::new(graph), 0, BTreeMap::from([(1, 0)]));
    assert_eq!(r.run(10, None, &mut Vec::new()).unwrap(), RunEnd::Stalled);
}
