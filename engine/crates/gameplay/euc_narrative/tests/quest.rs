//! Missions (NARR-02): quest graphs cooked from RON with their checks, the cooked `.mqst` round
//! trip, a mission played through its journal, and the journal against a naive model that sweeps
//! the whole graph after every event.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_math::{Rng, StreamId};
use euc_narrative::quest::{
    CheckpointId, ChoiceId, Gate, MissionJournal, MissionState, NodeId, NodeState, ObjectiveDef,
    ObjectiveId, ObjectiveState, Predicate, QuestEffect, QuestEvent, QuestGraph, QuestKey,
    QuestNode, QuestNodeKind, QuestSource, QUEST_VERSION,
};
use euc_narrative::NarrativeError;
use euc_reflect::LocKey;

const MISSION: AssetId = AssetId(0x51);

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

/// A heist: start, then two objectives (three coins, the vault door), a gate on both, a
/// checkpoint, then a branch: go loud (fail) or slip out (succeed, with a reward).
const HEIST: &str = r#"(
    version: 1,
    title: 1001,
    layer: Some("heist_layer"),
    failure: Checkpoint,
    objectives: [
        (id: 1, text: 2001, need: 3),
        (id: 2, text: 2002),
        (id: 3, text: 2003, optional: true),
    ],
    nodes: [
        (id: 10, kind: Start, effects: [SetLayer(layer: "heist_layer", loaded: true)]),
        (id: 20, kind: Objective(objective: 1, on: Item(item: "coin", at_least: 0))),
        (id: 21, kind: Objective(objective: 2, on: Overlap("vault_door")), editor_pos: Some((40.0, 8.0))),
        (id: 22, kind: Objective(objective: 3, on: Interact("safe"))),
        (id: 30, kind: Gate(All), effects: [StartSequence("vault_opens")]),
        (id: 40, kind: Checkpoint(1)),
        (id: 50, kind: Branch(choice: 7)),
        (id: 60, kind: Fail, effects: [SetTag(tag: "alarm", on: true)]),
        (id: 61, kind: Trigger(on: Overlap("exit"))),
        (id: 70, kind: Succeed, effects: [GiveItem(item: "gold", count: 5)]),
    ],
    edges: [(10, 20), (10, 21), (10, 22), (20, 30), (21, 30), (30, 40), (40, 50), (50, 60), (50, 61), (61, 70)],
)"#;

fn heist() -> QuestGraph {
    QuestSource::from_ron(HEIST).unwrap().cook(MISSION).unwrap()
}

fn apply(j: &mut MissionJournal, g: &QuestGraph, e: QuestEvent) -> Vec<QuestEffect> {
    let mut out = Vec::new();
    j.apply_event(g, e, &mut out).unwrap();
    out
}

#[test]
fn heist_plays_through_objectives_gate_and_branch() {
    let g = heist();
    let mut j = MissionJournal::new(&g, 9);
    assert_eq!(j.state, MissionState::Inactive);
    // Nothing happens before the start.
    assert!(apply(&mut j, &g, QuestEvent::Overlap(key("vault_door"))).is_empty());
    assert_eq!(
        apply(&mut j, &g, QuestEvent::Start),
        [QuestEffect::SetLayer {
            layer: key("heist_layer"),
            loaded: true
        }]
    );
    assert_eq!(j.state, MissionState::Active);
    assert!(j
        .objectives
        .iter()
        .all(|o| o.state == ObjectiveState::Active));

    // Coins count the held amount against the need.
    let coins = |count| QuestEvent::Item {
        item: key("coin"),
        count,
    };
    assert!(apply(&mut j, &g, coins(2)).is_empty());
    assert_eq!(j.objective(1).unwrap().count, 2);
    assert!(apply(&mut j, &g, QuestEvent::Overlap(key("vault_door"))).is_empty());
    assert_eq!(j.objective(2).unwrap().state, ObjectiveState::Complete);
    assert_eq!(
        j.node(&g, 30),
        Some(NodeState::Dormant),
        "the gate waits for both"
    );

    // The last coin opens the gate, which reaches the checkpoint on the same event.
    assert_eq!(
        apply(&mut j, &g, coins(9)),
        [
            QuestEffect::StartSequence(key("vault_opens")),
            QuestEffect::Checkpoint(1)
        ]
    );
    assert_eq!(j.objective(1).unwrap().count, 3);
    assert_eq!(j.checkpoint, Some(1));
    assert_eq!(j.node(&g, 50), Some(NodeState::Armed));

    // Another branch's answer, and an option past the end, do nothing.
    assert!(apply(
        &mut j,
        &g,
        QuestEvent::Chose {
            choice: 8,
            option: 0
        }
    )
    .is_empty());
    assert!(apply(
        &mut j,
        &g,
        QuestEvent::Chose {
            choice: 7,
            option: 5
        }
    )
    .is_empty());
    // Slip out: option 1 follows the second edge and turns off the loud one.
    assert!(apply(
        &mut j,
        &g,
        QuestEvent::Chose {
            choice: 7,
            option: 1
        }
    )
    .is_empty());
    assert_eq!(j.choices, [(7, 1)]);
    assert_eq!(j.node(&g, 60), Some(NodeState::Dormant));
    assert_eq!(
        apply(&mut j, &g, QuestEvent::Overlap(key("exit"))),
        [QuestEffect::GiveItem {
            item: key("gold"),
            count: 5
        }]
    );
    assert_eq!(j.state, MissionState::Succeeded);
    // The optional objective nobody did fails with the mission's end.
    assert_eq!(j.objective(3).unwrap().state, ObjectiveState::Failed);
    let m = j.mission(&g);
    assert_eq!(m.state, MissionState::Succeeded);
    assert_eq!(m.layer, Some(key("heist_layer")));
    // An ended mission ignores events.
    assert!(apply(&mut j, &g, QuestEvent::Interact(key("safe"))).is_empty());
    assert_eq!(j.objective(3).unwrap().state, ObjectiveState::Failed);
}

#[test]
fn the_loud_way_fails_the_mission() {
    let g = heist();
    let mut j = MissionJournal::new(&g, 9);
    apply(&mut j, &g, QuestEvent::Start);
    apply(&mut j, &g, QuestEvent::Overlap(key("vault_door")));
    apply(
        &mut j,
        &g,
        QuestEvent::Item {
            item: key("coin"),
            count: 3,
        },
    );
    assert_eq!(
        apply(
            &mut j,
            &g,
            QuestEvent::Chose {
                choice: 7,
                option: 0
            }
        ),
        [QuestEffect::SetTag {
            tag: key("alarm"),
            on: true
        }]
    );
    assert_eq!(j.state, MissionState::Failed);
}

#[test]
fn unsubscribed_events_change_nothing() {
    let g = heist();
    let mut j = MissionJournal::new(&g, 9);
    apply(&mut j, &g, QuestEvent::Start);
    let before = format!("{j:?}");
    for e in [
        QuestEvent::Overlap(key("nowhere")),
        QuestEvent::Weather(key("rain")),
        QuestEvent::Clock(key("dusk")),
        QuestEvent::DialogueFinished(key("intro")),
        QuestEvent::Event(key("door_kicked")),
        // Armed on nothing yet: the exit trigger is behind the branch.
        QuestEvent::Overlap(key("exit")),
        QuestEvent::Start,
    ] {
        assert!(apply(&mut j, &g, e).is_empty());
    }
    assert_eq!(format!("{j:?}"), before);
}

#[test]
fn a_journal_refuses_another_graph() {
    let g = heist();
    let other = QuestSource::from_ron(HEIST)
        .unwrap()
        .cook(AssetId(0x52))
        .unwrap();
    let mut j = MissionJournal::new(&g, 1);
    assert!(j
        .apply_event(&other, QuestEvent::Start, &mut Vec::new())
        .is_err());
}

#[test]
fn cooked_missions_round_trip_and_refuse_damage() {
    let g = heist();
    let bytes = g.to_bytes();
    assert_eq!(&bytes[..4], b"MQST");
    let back = QuestGraph::from_bytes(&bytes).unwrap();
    assert_eq!(back, g);
    assert_eq!(back.content_hash(), g.content_hash());
    assert_eq!(back.topological_order(), g.topological_order());
    assert_eq!(
        g.topological_order(),
        [10, 20, 21, 22, 30, 40, 50, 60, 61, 70]
    );

    // Editor positions are not cooked; the replay id ignores them.
    let mut moved = QuestSource::from_ron(HEIST).unwrap();
    moved.nodes[1].editor_pos = Some([1.0, 2.0]);
    assert_eq!(
        moved.cook(MISSION).unwrap().content_hash(),
        g.content_hash()
    );
    // Anything played is.
    moved.nodes[9].effects[0] = QuestEffect::GiveItem {
        item: key("gold"),
        count: 6,
    };
    assert_ne!(
        moved.cook(MISSION).unwrap().content_hash(),
        g.content_hash()
    );

    for i in [0, 4, 6, 40, bytes.len() - 1] {
        let mut bad = bytes.clone();
        bad[i] ^= 0x10;
        assert!(QuestGraph::from_bytes(&bad).is_err(), "byte {i} flipped");
    }
    assert!(QuestGraph::from_bytes(&bytes[..bytes.len() - 3]).is_err());
    let mut long = bytes.clone();
    long.push(0);
    assert!(QuestGraph::from_bytes(&long).is_err());
    let mut newer = bytes.clone();
    newer[4] = 9;
    assert_eq!(
        QuestGraph::from_bytes(&newer),
        Err(NarrativeError::BadVersion(9))
    );
}

#[test]
fn source_round_trips_through_ron() {
    let src = QuestSource::from_ron(HEIST).unwrap();
    let again = QuestSource::from_ron(&src.to_ron().unwrap()).unwrap();
    assert_eq!(again, src);
    assert_eq!(again.cook(MISSION).unwrap(), heist());
}

fn node(id: NodeId, kind: QuestNodeKind) -> QuestNode {
    QuestNode {
        id,
        kind,
        effects: Vec::new(),
        editor_pos: None,
    }
}

fn source(nodes: Vec<QuestNode>, edges: Vec<(NodeId, NodeId)>) -> QuestSource {
    QuestSource {
        version: QUEST_VERSION,
        title: LocKey(1),
        layer: None,
        failure: Default::default(),
        objectives: vec![ObjectiveDef {
            id: 1,
            text: LocKey(2),
            need: 1,
            optional: false,
        }],
        nodes,
        edges,
    }
}

fn trig(name: &str) -> QuestNodeKind {
    QuestNodeKind::Trigger {
        on: Predicate::Event(key(name)),
    }
}

fn cook_err(nodes: Vec<QuestNode>, edges: Vec<(NodeId, NodeId)>) -> String {
    match source(nodes, edges).cook(MISSION) {
        Err(NarrativeError::Cycle(n)) => format!("cycle {n}"),
        Err(e) => e.to_string(),
        Ok(_) => "cooked".into(),
    }
}

#[test]
fn the_cook_finds_cycles() {
    let start = || node(1, QuestNodeKind::Start);
    let cycle = cook_err(
        vec![
            start(),
            node(2, trig("a")),
            node(3, trig("b")),
            node(4, trig("c")),
        ],
        vec![(1, 2), (2, 3), (3, 4), (4, 2)],
    );
    assert!(cycle.starts_with("cycle "), "{cycle}");
    let on: u32 = cycle[6..].parse().unwrap();
    assert!([2, 3, 4].contains(&on), "{cycle}");
    assert_eq!(
        cook_err(vec![start(), node(2, trig("a"))], vec![(1, 2), (2, 2)]),
        "cycle 2"
    );
    // A diamond is not a cycle.
    assert_eq!(
        cook_err(
            vec![
                start(),
                node(2, trig("a")),
                node(3, trig("b")),
                node(4, QuestNodeKind::Gate(Gate::All))
            ],
            vec![(1, 2), (1, 3), (2, 4), (3, 4)],
        ),
        "cooked"
    );
}

/// Nodes, edges, and a fragment of the error the cook should give.
type BrokenCase = (Vec<QuestNode>, Vec<(NodeId, NodeId)>, &'static str);

#[test]
fn the_cook_refuses_broken_graphs() {
    let start = || node(1, QuestNodeKind::Start);
    let cases: Vec<BrokenCase> = vec![
        (vec![node(2, trig("a"))], vec![], "0 start nodes"),
        (
            vec![start(), node(2, QuestNodeKind::Start)],
            vec![],
            "2 start nodes",
        ),
        (vec![start(), node(1, trig("a"))], vec![], "share an id"),
        (vec![start()], vec![(1, 9)], "missing node"),
        (
            vec![start(), node(2, trig("a"))],
            vec![(1, 2), (1, 2)],
            "twice",
        ),
        (vec![start(), node(2, trig("a"))], vec![], "not reachable"),
        (
            vec![start(), node(2, QuestNodeKind::Gate(Gate::Count(2)))],
            vec![(1, 2)],
            "gate count",
        ),
        (
            vec![
                start(),
                node(
                    2,
                    QuestNodeKind::Objective {
                        objective: 5,
                        on: Predicate::Event(key("a")),
                    },
                ),
            ],
            vec![(1, 2)],
            "missing objective",
        ),
        (
            vec![start(), node(2, QuestNodeKind::Branch { choice: 1 })],
            vec![(1, 2)],
            "no options",
        ),
        (
            vec![start(), node(2, QuestNodeKind::Succeed), node(3, trig("a"))],
            vec![(1, 2), (2, 3)],
            "end has outputs",
        ),
        (
            vec![
                start(),
                node(2, QuestNodeKind::Checkpoint(4)),
                node(3, QuestNodeKind::Checkpoint(4)),
            ],
            vec![(1, 2), (2, 3)],
            "checkpoint id twice",
        ),
    ];
    for (nodes, edges, want) in cases {
        let got = cook_err(nodes, edges);
        assert!(got.contains(want), "wanted {want:?}, got {got:?}");
    }
    let mut newer = source(vec![start()], vec![]);
    newer.version = QUEST_VERSION + 1;
    assert_eq!(
        newer.cook(MISSION),
        Err(NarrativeError::BadVersion(QUEST_VERSION + 1))
    );
}

// ---------- The naive model ----------

/// The same rules, written the slow way: the event goes to every armed node, then whole-graph
/// sweeps in source order until nothing changes.
struct Naive<'a> {
    src: &'a QuestSource,
    state: MissionState,
    nodes: BTreeMap<NodeId, NodeState>,
    off: BTreeSet<usize>,
    objectives: BTreeMap<ObjectiveId, (ObjectiveState, u16)>,
    choices: Vec<(ChoiceId, u32)>,
    checkpoint: Option<CheckpointId>,
}

impl<'a> Naive<'a> {
    fn new(src: &'a QuestSource) -> Self {
        Self {
            src,
            state: MissionState::Inactive,
            nodes: src
                .nodes
                .iter()
                .map(|n| (n.id, NodeState::Dormant))
                .collect(),
            off: BTreeSet::new(),
            objectives: src
                .objectives
                .iter()
                .map(|o| (o.id, (ObjectiveState::Hidden, 0)))
                .collect(),
            choices: Vec::new(),
            checkpoint: None,
        }
    }

    fn need(&self, id: ObjectiveId) -> u16 {
        self.src
            .objectives
            .iter()
            .find(|o| o.id == id)
            .unwrap()
            .need
    }

    fn matches(on: &Predicate, e: &QuestEvent) -> bool {
        match (on, e) {
            (Predicate::Overlap(a), QuestEvent::Overlap(b))
            | (Predicate::Interact(a), QuestEvent::Interact(b))
            | (Predicate::Clock(a), QuestEvent::Clock(b))
            | (Predicate::Weather(a), QuestEvent::Weather(b))
            | (Predicate::DialogueFinished(a), QuestEvent::DialogueFinished(b))
            | (Predicate::Event(a), QuestEvent::Event(b)) => a == b,
            (Predicate::Item { item, .. }, QuestEvent::Item { item: b, .. }) => item == b,
            _ => false,
        }
    }

    fn apply(&mut self, e: QuestEvent) -> Vec<QuestEffect> {
        let mut latched = Vec::new();
        match (self.state, e) {
            (MissionState::Inactive, QuestEvent::Start) => {
                self.state = MissionState::Active;
                let start = self
                    .src
                    .nodes
                    .iter()
                    .find(|n| n.kind == QuestNodeKind::Start)
                    .unwrap()
                    .id;
                self.nodes.insert(start, NodeState::Latched);
                latched.push(start);
            }
            (MissionState::Active, QuestEvent::Start) | (MissionState::Inactive, _) => {
                return Vec::new()
            }
            (MissionState::Active, _) => {
                for n in &self.src.nodes {
                    if self.nodes[&n.id] != NodeState::Armed {
                        continue;
                    }
                    match (n.kind, e) {
                        (QuestNodeKind::Objective { objective, on }, _)
                            if Self::matches(&on, &e) =>
                        {
                            let need = self.need(objective);
                            let o = self.objectives.get_mut(&objective).unwrap();
                            o.1 = match e {
                                QuestEvent::Item { count, .. } => count.min(u32::from(need)) as u16,
                                _ => (o.1 + 1).min(need),
                            };
                            if o.1 >= need {
                                o.0 = ObjectiveState::Complete;
                                self.nodes.insert(n.id, NodeState::Latched);
                                latched.push(n.id);
                            }
                        }
                        (QuestNodeKind::Trigger { on }, _) if Self::matches(&on, &e) => {
                            let hit = match (on, e) {
                                (
                                    Predicate::Item { at_least, .. },
                                    QuestEvent::Item { count, .. },
                                ) => count >= at_least,
                                _ => true,
                            };
                            if hit {
                                self.nodes.insert(n.id, NodeState::Latched);
                                latched.push(n.id);
                            }
                        }
                        (
                            QuestNodeKind::Branch { choice },
                            QuestEvent::Chose { choice: c, option },
                        ) if choice == c => {
                            let outs: Vec<usize> = (0..self.src.edges.len())
                                .filter(|&k| self.src.edges[k].0 == n.id)
                                .collect();
                            if let Some(&keep) = outs.get(option as usize) {
                                for k in outs {
                                    if k != keep {
                                        self.off.insert(k);
                                    } else {
                                        self.off.remove(&k);
                                    }
                                }
                                self.choices.push((choice, option));
                                self.nodes.insert(n.id, NodeState::Latched);
                                latched.push(n.id);
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => return Vec::new(),
        }
        loop {
            let mut changed = false;
            for n in &self.src.nodes {
                if self.nodes[&n.id] != NodeState::Dormant {
                    continue;
                }
                let ins: Vec<usize> = (0..self.src.edges.len())
                    .filter(|&k| self.src.edges[k].1 == n.id)
                    .collect();
                let live = ins
                    .iter()
                    .filter(|&&k| {
                        !self.off.contains(&k)
                            && self.nodes[&self.src.edges[k].0] == NodeState::Latched
                    })
                    .count();
                let next = match n.kind {
                    QuestNodeKind::Gate(g) => {
                        let open = match g {
                            Gate::All => live == ins.len(),
                            Gate::Any => live >= 1,
                            Gate::Count(need) => live >= need as usize,
                        };
                        open.then_some(NodeState::Latched)
                    }
                    _ if live == 0 => None,
                    QuestNodeKind::Checkpoint(_) | QuestNodeKind::Succeed | QuestNodeKind::Fail => {
                        Some(NodeState::Latched)
                    }
                    QuestNodeKind::Objective { objective, .. } => {
                        let o = self.objectives.get_mut(&objective).unwrap();
                        if o.0 == ObjectiveState::Hidden {
                            o.0 = ObjectiveState::Active;
                        }
                        Some(NodeState::Armed)
                    }
                    _ => Some(NodeState::Armed),
                };
                if let Some(s) = next {
                    self.nodes.insert(n.id, s);
                    if s == NodeState::Latched {
                        latched.push(n.id);
                    }
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        latched.sort_unstable();
        let mut out = Vec::new();
        let (mut failed, mut succeeded) = (false, false);
        for id in latched {
            let n = self.src.nodes.iter().find(|n| n.id == id).unwrap();
            match n.kind {
                QuestNodeKind::Checkpoint(c) => {
                    self.checkpoint = Some(c);
                    out.push(QuestEffect::Checkpoint(c));
                }
                QuestNodeKind::Succeed => succeeded = true,
                QuestNodeKind::Fail => failed = true,
                _ => {}
            }
            failed |= n.effects.contains(&QuestEffect::FailMission);
            out.extend(n.effects.iter().copied());
        }
        if failed || succeeded {
            self.state = if failed {
                MissionState::Failed
            } else {
                MissionState::Succeeded
            };
            for o in self.objectives.values_mut() {
                if o.0 == ObjectiveState::Active {
                    o.0 = ObjectiveState::Failed;
                }
            }
        }
        out
    }
}

const NAMES: [&str; 3] = ["a", "b", "c"];

fn pick<T: Copy>(rng: &mut Rng, of: &[T]) -> T {
    of[rng.range_u32(0..of.len() as u32) as usize]
}

fn predicate(rng: &mut Rng) -> Predicate {
    let name = key(pick(rng, &NAMES));
    match rng.range_u32(0..4) {
        0 => Predicate::Overlap(name),
        1 => Predicate::Interact(name),
        2 => Predicate::Item {
            item: key("coin"),
            at_least: rng.range_u32(0..4),
        },
        _ => Predicate::Event(name),
    }
}

fn effect(rng: &mut Rng) -> QuestEffect {
    match rng.range_u32(0..6) {
        0 => QuestEffect::GiveItem {
            item: key("coin"),
            count: rng.range_u32(1..4),
        },
        1 => QuestEffect::SetTag {
            tag: key(pick(rng, &NAMES)),
            on: rng.chance(0.5),
        },
        2 => QuestEffect::StartSequence(key(pick(rng, &NAMES))),
        3 => QuestEffect::PushOverride(key(pick(rng, &NAMES))),
        4 => QuestEffect::SetLayer {
            layer: key(pick(rng, &NAMES)),
            loaded: rng.chance(0.5),
        },
        _ => QuestEffect::FailMission,
    }
}

/// A random mission: nodes made in topological order, each fed by up to three earlier ones,
/// listed and wired in shuffled order with shuffled ids.
fn random_source(rng: &mut Rng) -> QuestSource {
    let n = rng.range_u32(3..15) as usize;
    let mut ids: Vec<NodeId> = (0..n as u32).map(|i| 100 + i * 7).collect();
    for i in (1..n).rev() {
        ids.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
    }
    let mut edges = Vec::new();
    for k in 1..n {
        let mut from = BTreeSet::new();
        for _ in 0..rng.range_u32(1..4) {
            from.insert(rng.range_u32(0..k as u32) as usize);
        }
        edges.extend(from.into_iter().map(|f| (f, k)));
    }
    for i in (1..edges.len()).rev() {
        edges.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
    }
    let outs = |k: usize| edges.iter().filter(|e| e.0 == k).count();
    let ins = |k: usize| edges.iter().filter(|e| e.1 == k).count() as u32;
    let mut objectives = Vec::new();
    let mut nodes = Vec::new();
    for (k, &id) in ids.iter().enumerate() {
        let kind = if k == 0 {
            QuestNodeKind::Start
        } else {
            match rng.range_u32(0..8) {
                0 | 1 => {
                    let id = objectives.len() as u32 + 1;
                    objectives.push(ObjectiveDef {
                        id,
                        text: LocKey(u64::from(id)),
                        need: rng.range_u32(1..4) as u16,
                        optional: rng.chance(0.3),
                    });
                    QuestNodeKind::Objective {
                        objective: id,
                        on: predicate(rng),
                    }
                }
                2 => QuestNodeKind::Gate(match rng.range_u32(0..3) {
                    0 => Gate::All,
                    1 => Gate::Any,
                    _ => Gate::Count(rng.range_u32(1..ins(k) + 1)),
                }),
                3 if outs(k) > 0 => QuestNodeKind::Branch {
                    choice: rng.range_u32(0..2),
                },
                4 => QuestNodeKind::Checkpoint(k as CheckpointId),
                5 if outs(k) == 0 => {
                    if rng.chance(0.5) {
                        QuestNodeKind::Succeed
                    } else {
                        QuestNodeKind::Fail
                    }
                }
                _ => QuestNodeKind::Trigger { on: predicate(rng) },
            }
        };
        let mut effects = Vec::new();
        for _ in 0..rng.range_u32(0..3) {
            let e = effect(rng);
            // Mostly no self-inflicted failures, so runs go deep.
            if e != QuestEffect::FailMission || rng.chance(0.2) {
                effects.push(e);
            }
        }
        nodes.push(QuestNode {
            id,
            kind,
            effects,
            editor_pos: None,
        });
    }
    // Shuffle the node table too.
    for i in (1..n).rev() {
        nodes.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
    }
    QuestSource {
        version: QUEST_VERSION,
        title: LocKey(7),
        layer: None,
        failure: Default::default(),
        objectives,
        nodes,
        edges: edges.into_iter().map(|(f, t)| (ids[f], ids[t])).collect(),
    }
}

fn random_event(rng: &mut Rng) -> QuestEvent {
    let name = key(pick(rng, &NAMES));
    match rng.range_u32(0..9) {
        0 => QuestEvent::Start,
        1 | 2 => QuestEvent::Overlap(name),
        3 => QuestEvent::Interact(name),
        4 | 5 => QuestEvent::Item {
            item: key("coin"),
            count: rng.range_u32(0..5),
        },
        6 => QuestEvent::Chose {
            choice: rng.range_u32(0..2),
            option: rng.range_u32(0..3),
        },
        7 => QuestEvent::Weather(name),
        _ => QuestEvent::Event(name),
    }
}

#[test]
fn journal_matches_the_naive_model() {
    let mut rng = Rng::stream(
        0x4e41_5252_3032,
        StreamId::from_name("narrative.quest.prop"),
    );
    let (mut ended, mut latched_total) = (0, 0);
    for graph_no in 0..400u64 {
        let src = random_source(&mut rng);
        let graph = src
            .cook(AssetId(u128::from(graph_no) + 1))
            .unwrap_or_else(|e| panic!("graph {graph_no}: {e}\n{src:?}"));
        // The cooked file plays the same as the cook.
        let graph = QuestGraph::from_bytes(&graph.to_bytes()).unwrap();
        let mut journal = MissionJournal::new(&graph, graph_no);
        let mut model = Naive::new(&src);
        let mut out = Vec::new();
        for step in 0..80 {
            let event = if step == 0 {
                QuestEvent::Start
            } else {
                random_event(&mut rng)
            };
            out.clear();
            journal.apply_event(&graph, event, &mut out).unwrap();
            let want = model.apply(event);
            let at = format!("graph {graph_no} step {step} {event:?}\n{src:?}");
            assert_eq!(out, want, "effects at {at}");
            assert_eq!(journal.state, model.state, "state at {at}");
            assert_eq!(journal.choices, model.choices, "choices at {at}");
            assert_eq!(journal.checkpoint, model.checkpoint, "checkpoint at {at}");
            for o in &journal.objectives {
                assert_eq!(
                    (o.state, o.count),
                    model.objectives[&o.id],
                    "objective {} at {at}",
                    o.id
                );
            }
            for (id, s) in &model.nodes {
                assert_eq!(journal.node(&graph, *id), Some(*s), "node {id} at {at}");
            }
        }
        ended += usize::from(journal.state != MissionState::Active);
        latched_total += model
            .nodes
            .values()
            .filter(|s| **s == NodeState::Latched)
            .count();
    }
    // The runs went somewhere: missions ended and many nodes latched.
    assert!(ended > 50, "{ended} missions ended");
    assert!(latched_total > 1_000, "{latched_total} latches");
}
