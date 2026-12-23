//! Branching dialogue (NARR-09): conditions over facts, the mission and answers; condition
//! nodes; line variants drawn on their own stream; options offered by condition; choice ids;
//! voice lines and cuts; the version 2 graph check; version 1 files; determinism.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_audio_types::SoundEventId;
use euc_ecs::Entity;
use euc_math::{Rng, StreamId};
use euc_narrative::conversation::{
    BarkLine, BarkSet, ChoiceOption, Cmp, ConditionArm, DialogueCondition, DialogueEvent,
    DialogueFacts, DialogueGraph, DialogueLine, DialogueNode, DialogueRunner, DialogueSettings,
    FactTable, LineVariant, NoFacts, SpeakerId, VoiceChannel, WorldFacts, MAX_ARMS,
    MAX_CONDITION_DEPTH, MAX_VARIANTS,
};
use euc_narrative::quest::{
    MissionJournal, MissionState, ObjectiveState, QuestEvent, QuestKey, QuestSource,
};
use euc_narrative::NarrativeError;
use euc_reflect::LocKey;

const TICK: f64 = 1.0 / 60.0;
const SPEAKER_A: SpeakerId = SpeakerId::from_name("speaker_a");
const SPEAKER_B: SpeakerId = SpeakerId::from_name("speaker_b");

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn ent(i: u32) -> Entity {
    Entity::from_bits((1u64 << 32) | u64::from(i)).unwrap()
}

fn line(id: u32, duration_s: f32) -> DialogueLine {
    DialogueLine {
        id,
        speaker: SPEAKER_A,
        text: LocKey::from_id(&format!("line.{id}")),
        voice: Some(SoundEventId::from_name(&format!("vo.line.{id}"))),
        duration_s,
        channel: VoiceChannel::Spoken,
    }
}

fn say(id: u32, next: Option<u32>) -> DialogueNode {
    DialogueNode::Line {
        line: line(id, 1.0),
        next,
    }
}

fn fact(name: &str, cmp: Cmp, value: i64) -> DialogueCondition {
    DialogueCondition::Fact {
        key: key(name),
        cmp,
        value,
    }
}

fn graph(nodes: Vec<DialogueNode>) -> Arc<DialogueGraph> {
    let g = DialogueGraph {
        version: 2,
        name: "talk.test".into(),
        start: 0,
        nodes,
    };
    g.validate().unwrap();
    Arc::new(g)
}

fn option(id: u32, next: Option<u32>, when: Option<DialogueCondition>) -> ChoiceOption {
    ChoiceOption {
        text: LocKey::from_id(&format!("option.{id}")),
        next,
        when,
    }
}

fn drain(runner: &mut DialogueRunner) -> Vec<DialogueEvent> {
    let mut out = Vec::new();
    runner.drain_events(&mut out);
    out
}

fn run_for(
    runner: &mut DialogueRunner,
    seconds: f64,
    facts: &dyn DialogueFacts,
) -> Vec<DialogueEvent> {
    let mut out = Vec::new();
    for _ in 0..(seconds / TICK).round() as usize {
        runner.tick_with(TICK, facts);
        runner.drain_events(&mut out);
    }
    out
}

fn said(events: &[DialogueEvent]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|e| match e {
            DialogueEvent::Subtitle(s) => Some(s.line),
            _ => None,
        })
        .collect()
}

fn runner(seed: u64) -> DialogueRunner {
    DialogueRunner::new(DialogueSettings::default(), seed)
}

/// A started journal of a two-objective mission: objective 1 active, 2 hidden.
fn journal() -> MissionJournal {
    let g = QuestSource::from_ron(
        r#"(version: 1, title: 1, failure: Abandon,
            objectives: [(id: 1, text: 11), (id: 2, text: 12)],
            nodes: [(id: 10, kind: Start), (id: 20, kind: Objective(objective: 1, on: Event("e.1"))),
                    (id: 30, kind: Objective(objective: 2, on: Event("e.2"))), (id: 40, kind: Succeed)],
            edges: [(10, 20), (20, 30), (30, 40)])"#,
    )
    .unwrap()
    .cook(AssetId(0xd1))
    .unwrap();
    let mut j = MissionJournal::new(&g, 1);
    j.apply_event(&g, QuestEvent::Start, &mut Vec::new())
        .unwrap();
    j
}

#[test]
fn conditions_read_facts_objectives_the_mission_and_choices() {
    let mut table = FactTable::default();
    table.set(key("fact.five"), 5);
    let facts = WorldFacts {
        table: Some(&table),
        journal: None,
    };
    let cases = [
        (Cmp::Eq, 5, true),
        (Cmp::Ne, 5, false),
        (Cmp::Lt, 6, true),
        (Cmp::Le, 5, true),
        (Cmp::Gt, 5, false),
        (Cmp::Ge, 5, true),
    ];
    for (cmp, value, holds) in cases {
        assert_eq!(
            fact("fact.five", cmp, value).holds(&facts),
            holds,
            "{cmp:?}"
        );
    }
    // A missing fact reads 0.
    assert!(fact("fact.none", Cmp::Eq, 0).holds(&facts));
    assert!(!fact("fact.none", Cmp::Gt, 0).holds(&facts));
    let objective = |id, state| DialogueCondition::Objective { id, state };
    // With no journal, objective, mission and choice conditions are false.
    assert!(!objective(1, ObjectiveState::Active).holds(&facts));
    assert!(!DialogueCondition::Mission(MissionState::Active).holds(&facts));
    assert!(!DialogueCondition::Chose {
        choice: 7,
        option: 0
    }
    .holds(&NoFacts));
    let mut j = journal();
    let facts = WorldFacts {
        table: Some(&table),
        journal: Some(&j),
    };
    assert!(objective(1, ObjectiveState::Active).holds(&facts));
    assert!(objective(2, ObjectiveState::Hidden).holds(&facts));
    assert!(!objective(3, ObjectiveState::Hidden).holds(&facts));
    assert!(DialogueCondition::Mission(MissionState::Active).holds(&facts));
    // Chose from the journal: the last answer wins.
    j.choices.push((7, 0));
    j.choices.push((7, 1));
    let facts = WorldFacts {
        table: Some(&table),
        journal: Some(&j),
    };
    assert!(DialogueCondition::Chose {
        choice: 7,
        option: 1
    }
    .holds(&facts));
    assert!(!DialogueCondition::Chose {
        choice: 7,
        option: 0
    }
    .holds(&facts));
    // All, Any, Not, depth.
    let t = fact("fact.five", Cmp::Eq, 5);
    let f = fact("fact.five", Cmp::Eq, 4);
    assert!(DialogueCondition::All(vec![t.clone(), t.clone()]).holds(&facts));
    assert!(!DialogueCondition::All(vec![t.clone(), f.clone()]).holds(&facts));
    assert!(DialogueCondition::Any(vec![f.clone(), t.clone()]).holds(&facts));
    assert!(!DialogueCondition::Any(vec![f.clone()]).holds(&facts));
    assert!(DialogueCondition::Not(Box::new(f.clone())).holds(&facts));
    assert_eq!(t.depth(), 1);
    let deep = DialogueCondition::Not(Box::new(DialogueCondition::All(vec![t.clone(), f])));
    assert_eq!(deep.depth(), 3);

    // Chose from the conversation's own answers, before the journal's.
    let g = graph(vec![
        DialogueNode::Choice {
            id: Some(7),
            options: vec![option(0, Some(1), None), option(1, Some(1), None)],
            default: 0,
            timeout_s: 0.0,
        },
        DialogueNode::Condition {
            arms: vec![ConditionArm {
                when: DialogueCondition::Chose {
                    choice: 7,
                    option: 0,
                },
                next: Some(2),
            }],
            otherwise: Some(3),
        },
        say(2, None),
        say(3, None),
    ]);
    let mut r = runner(1);
    r.start_with(g, &[], &facts).unwrap();
    r.choose_with(0, &facts).unwrap();
    assert_eq!(
        said(&drain(&mut r)),
        vec![2],
        "this conversation's answer first"
    );
}

#[test]
fn a_condition_node_takes_the_first_arm_that_holds_or_otherwise() {
    let arms = |otherwise| {
        graph(vec![
            DialogueNode::Condition {
                arms: vec![
                    ConditionArm {
                        when: fact("f", Cmp::Ge, 3),
                        next: Some(1),
                    },
                    ConditionArm {
                        when: fact("f", Cmp::Ge, 2),
                        next: Some(2),
                    },
                    ConditionArm {
                        when: fact("f", Cmp::Ge, 1),
                        next: Some(3),
                    },
                ],
                otherwise,
            },
            say(1, None),
            say(2, None),
            say(3, None),
            say(4, None),
        ])
    };
    let mut table = FactTable::default();
    table.set(key("f"), 2);
    let mut r = runner(1);
    r.start_with(arms(Some(4)), &[], &table).unwrap();
    assert_eq!(said(&drain(&mut r)), vec![2], "the second and third hold");
    r.stop();
    drain(&mut r);
    table.set(key("f"), 0);
    r.start_with(arms(Some(4)), &[], &table).unwrap();
    assert_eq!(said(&drain(&mut r)), vec![5 - 1]);
    r.stop();
    drain(&mut r);
    // With no `otherwise` the conversation ends. The graph check needs every node reachable,
    // so this one is built without the unreachable lines.
    let g = graph(vec![DialogueNode::Condition {
        arms: vec![ConditionArm {
            when: fact("f", Cmp::Ge, 1),
            next: None,
        }],
        otherwise: None,
    }]);
    r.start_with(g, &[], &table).unwrap();
    let out = drain(&mut r);
    assert!(
        matches!(out.as_slice(), [DialogueEvent::Finished { .. }]),
        "{out:?}"
    );
}

fn variant(id: u32, weight: f32, when: Option<DialogueCondition>) -> LineVariant {
    LineVariant {
        line: line(id, 1.0),
        weight,
        when,
    }
}

#[test]
fn line_variants_draw_among_those_whose_conditions_pass() {
    let g = graph(vec![DialogueNode::Lines {
        variants: vec![
            variant(1, 3.0, None),
            variant(2, 1.0, None),
            variant(3, 50.0, Some(fact("never", Cmp::Eq, 1))),
        ],
        next: None,
    }]);
    let mut first = 0;
    for seed in 0..10_000 {
        let mut r = runner(seed);
        r.start(g.clone(), &[]).unwrap();
        match said(&drain(&mut r)).as_slice() {
            [1] => first += 1,
            [2] => {}
            other => panic!("seed {seed} said {other:?}"),
        }
    }
    let share = f64::from(first) / 10_000.0;
    assert!((share - 0.75).abs() <= 0.015, "first variant {share}");
    // None passing: nothing said, the next line follows on the same tick.
    let g = graph(vec![
        DialogueNode::Lines {
            variants: vec![variant(1, 1.0, Some(fact("never", Cmp::Eq, 1)))],
            next: Some(1),
        },
        say(2, None),
    ]);
    let mut r = runner(1);
    r.start(g, &[]).unwrap();
    assert_eq!(said(&drain(&mut r)), vec![2]);
}

/// Plays `g` to its end with no facts and returns the lines said.
fn play_lines(g: &Arc<DialogueGraph>, seed: u64) -> Vec<u32> {
    let mut r = runner(seed);
    r.start(g.clone(), &[]).unwrap();
    let mut out = drain(&mut r);
    out.extend(run_for(&mut r, 10.0, &NoFacts));
    said(&out)
}

#[test]
fn one_passing_variant_does_not_move_the_stream() {
    let two = || DialogueNode::Lines {
        variants: vec![variant(20, 1.0, None), variant(21, 1.0, None)],
        next: None,
    };
    let with = graph(vec![
        DialogueNode::Lines {
            variants: vec![
                variant(10, 1.0, None),
                variant(11, 1.0, Some(fact("never", Cmp::Eq, 1))),
            ],
            next: Some(1),
        },
        two(),
    ]);
    let without = graph(vec![two()]);
    for seed in 0..200 {
        let a = play_lines(&with, seed);
        let b = play_lines(&without, seed);
        assert_eq!(a[0], 10);
        assert_eq!(a[1..], b[..], "seed {seed}");
    }
}

#[test]
fn bark_draws_do_not_move_conversation_draws() {
    let g = graph(vec![
        DialogueNode::Lines {
            variants: (1..=4).map(|i| variant(i, 1.0, None)).collect(),
            next: Some(1),
        },
        DialogueNode::Lines {
            variants: (5..=8).map(|i| variant(i, 1.0, None)).collect(),
            next: None,
        },
    ]);
    let barks = BarkSet {
        name: "bark.set".into(),
        lines: (100..104)
            .map(|id| BarkLine {
                line: line(id, 0.2),
                weight: 1.0,
                needs: vec![],
            })
            .collect(),
    };
    for seed in 0..50 {
        let plain = play_lines(&g, seed);
        let mut r = runner(seed);
        for _ in 0..3 {
            let _ = r.bark(&barks, ent(1), &[]);
            run_for(&mut r, 0.5, &NoFacts);
        }
        r.start(g.clone(), &[]).unwrap();
        let mut out = drain(&mut r);
        out.extend(run_for(&mut r, 10.0, &NoFacts));
        let conv: Vec<u32> = said(&out).into_iter().filter(|l| *l < 100).collect();
        assert_eq!(conv, plain, "seed {seed}");
    }
}

#[test]
fn hidden_options_are_not_offered_and_cannot_be_chosen() {
    let g = graph(vec![
        DialogueNode::Choice {
            id: None,
            options: vec![
                option(0, Some(1), None),
                option(1, Some(2), Some(fact("door.open", Cmp::Eq, 1))),
                option(2, Some(3), Some(fact("door.open", Cmp::Eq, 0))),
            ],
            default: 0,
            timeout_s: 0.0,
        },
        say(1, None),
        say(2, None),
        say(3, None),
    ]);
    let mut table = FactTable::default();
    let mut r = runner(1);
    r.start_with(g, &[], &table).unwrap();
    assert_eq!(
        drain(&mut r),
        vec![DialogueEvent::Choices {
            options: vec![LocKey::from_id("option.0"), LocKey::from_id("option.2")],
            indices: vec![0, 2],
            default: 0,
        }]
    );
    // The fact changes while the choice is open: visibility does not.
    table.set(key("door.open"), 1);
    assert!(r.choose_with(1, &table).is_err(), "hidden");
    assert!(r.choose_with(3, &table).is_err(), "out of range");
    r.choose_with(2, &table).unwrap();
    assert_eq!(said(&drain(&mut r)), vec![3]);
}

#[test]
fn a_choice_with_an_id_reports_the_answer_and_later_nodes_read_it() {
    let g = graph(vec![
        DialogueNode::Choice {
            id: Some(4),
            options: vec![option(0, Some(1), None), option(1, Some(1), None)],
            default: 1,
            timeout_s: 2.0,
        },
        DialogueNode::Condition {
            arms: vec![ConditionArm {
                when: DialogueCondition::Chose {
                    choice: 4,
                    option: 1,
                },
                next: Some(2),
            }],
            otherwise: Some(3),
        },
        say(2, None),
        say(3, None),
    ]);
    // A pick.
    let mut r = runner(1);
    r.start(g.clone(), &[]).unwrap();
    drain(&mut r);
    r.choose(0).unwrap();
    let out = drain(&mut r);
    assert_eq!(
        out[0],
        DialogueEvent::Chose {
            choice: 4,
            option: 0
        }
    );
    assert_eq!(said(&out), vec![3]);
    assert_eq!(r.answers(), &[(4, 0)]);
    // A timeout's default counts, raised before the next node's events.
    let mut r = runner(1);
    r.start(g.clone(), &[]).unwrap();
    drain(&mut r);
    let out = run_for(&mut r, 2.1, &NoFacts);
    let chose = out
        .iter()
        .position(|e| {
            *e == DialogueEvent::Chose {
                choice: 4,
                option: 1,
            }
        })
        .expect("the default is reported");
    let line = out
        .iter()
        .position(|e| matches!(e, DialogueEvent::Subtitle(s) if s.line == 2))
        .expect("the condition read it");
    assert!(chose < line);
    assert_eq!(r.answers(), &[(4, 1)]);
    // Answers clear when a conversation starts.
    run_for(&mut r, 3.0, &NoFacts);
    r.start(g, &[]).unwrap();
    assert!(r.answers().is_empty());
}

#[test]
fn voice_lines_name_their_line_and_cuts_are_reported() {
    let lead = f64::from(DialogueSettings::default().subtitle_lead_s);
    let a = ent(1);
    let mut radio = line(1, 1.0);
    radio.channel = VoiceChannel::Radio;
    let g = graph(vec![
        DialogueNode::Line {
            line: radio,
            next: Some(1),
        },
        say(2, Some(2)),
        DialogueNode::Choice {
            id: None,
            options: vec![option(0, None, None)],
            default: 0,
            timeout_s: 0.0,
        },
    ]);
    let mut r = runner(1);
    r.start(g.clone(), &[(SPEAKER_A, a)]).unwrap();
    let out = run_for(&mut r, lead + 4.0 * TICK, &NoFacts);
    assert!(out.contains(&DialogueEvent::Voice {
        event: SoundEventId::from_name("vo.line.1"),
        speaker: Some(a),
        line: 1,
        channel: VoiceChannel::Radio,
    }));
    // A line that ends normally raises no cut.
    let out = run_for(&mut r, 1.0, &NoFacts);
    assert!(!out
        .iter()
        .any(|e| matches!(e, DialogueEvent::VoiceCut { .. })));
    assert_eq!(said(&out), vec![2]);
    // skip_line cuts a voiced line and enters its next.
    run_for(&mut r, 0.2, &NoFacts);
    assert!(r.skip_line(&NoFacts));
    let out = drain(&mut r);
    assert!(
        matches!(out[0], DialogueEvent::VoiceCut { line: 2, .. }),
        "{out:?}"
    );
    assert!(matches!(out[1], DialogueEvent::Choices { .. }));
    // With a choice open, skip_line does nothing.
    assert!(!r.skip_line(&NoFacts));
    // stop: Stopped, no Finished.
    assert!(r.stop());
    let out = drain(&mut r);
    assert_eq!(
        out,
        vec![DialogueEvent::Stopped {
            name: "talk.test".into()
        }]
    );
    // stop on a voiced line raises VoiceCut then Stopped.
    r.start(g.clone(), &[(SPEAKER_A, a)]).unwrap();
    run_for(&mut r, 0.5, &NoFacts);
    assert!(r.stop());
    let out = drain(&mut r);
    assert!(matches!(out[0], DialogueEvent::VoiceCut { line: 1, .. }));
    assert!(matches!(out[1], DialogueEvent::Stopped { .. }));
    assert!(!out
        .iter()
        .any(|e| matches!(e, DialogueEvent::Finished { .. })));

    // A conversation starting over a bark whose voice was raised cuts it.
    let mut bark_line = line(50, 2.0);
    bark_line.speaker = SPEAKER_B;
    let barks = BarkSet {
        name: "bark.one".into(),
        lines: vec![BarkLine {
            line: bark_line,
            weight: 1.0,
            needs: vec![],
        }],
    };
    let b = ent(2);
    let short = graph(vec![say(9, None)]);
    let mut r = runner(1);
    r.bark(&barks, b, &[]).unwrap();
    let out = run_for(&mut r, 0.5, &NoFacts);
    assert!(out
        .iter()
        .any(|e| matches!(e, DialogueEvent::Voice { line: 50, .. })));
    r.start(short.clone(), &[]).unwrap();
    let out = drain(&mut r);
    assert!(
        matches!(out[0], DialogueEvent::VoiceCut { line: 50, speaker: Some(s) } if s == b),
        "{out:?}"
    );
    // One starting inside the bark's subtitle lead raises none.
    let mut r = runner(1);
    r.bark(&barks, b, &[]).unwrap();
    let out = drain(&mut r);
    assert!(!out.iter().any(|e| matches!(e, DialogueEvent::Voice { .. })));
    r.start(short, &[]).unwrap();
    let out = drain(&mut r);
    assert!(
        !out.iter()
            .any(|e| matches!(e, DialogueEvent::VoiceCut { .. })),
        "{out:?}"
    );
}

fn v2(nodes: Vec<DialogueNode>) -> DialogueGraph {
    DialogueGraph {
        version: 2,
        name: "talk.bad".into(),
        start: 0,
        nodes,
    }
}

#[test]
fn the_graph_check_refuses_bad_version_2_graphs() {
    let deep = (0..MAX_CONDITION_DEPTH).fold(fact("f", Cmp::Eq, 1), |c, _| {
        DialogueCondition::Not(Box::new(c))
    });
    let arm = |when| ConditionArm { when, next: None };
    let cases: Vec<(&str, DialogueGraph)> = vec![
        ("unreachable", v2(vec![say(1, None), say(2, None)])),
        (
            "no variants",
            v2(vec![DialogueNode::Lines {
                variants: vec![],
                next: None,
            }]),
        ),
        (
            "too many variants",
            v2(vec![DialogueNode::Lines {
                variants: (0..=MAX_VARIANTS as u32)
                    .map(|i| variant(i, 1.0, None))
                    .collect(),
                next: None,
            }]),
        ),
        (
            "zero weight",
            v2(vec![DialogueNode::Lines {
                variants: vec![variant(1, 0.0, None)],
                next: None,
            }]),
        ),
        (
            "variant without duration",
            v2(vec![DialogueNode::Lines {
                variants: vec![LineVariant {
                    line: line(1, 0.0),
                    weight: 1.0,
                    when: None,
                }],
                next: None,
            }]),
        ),
        (
            "no arms",
            v2(vec![DialogueNode::Condition {
                arms: vec![],
                otherwise: None,
            }]),
        ),
        (
            "too many arms",
            v2(vec![DialogueNode::Condition {
                arms: (0..=MAX_ARMS).map(|_| arm(fact("f", Cmp::Eq, 1))).collect(),
                otherwise: None,
            }]),
        ),
        (
            "too deep",
            v2(vec![DialogueNode::Condition {
                arms: vec![arm(deep)],
                otherwise: None,
            }]),
        ),
        (
            "empty all",
            v2(vec![DialogueNode::Condition {
                arms: vec![arm(DialogueCondition::All(vec![]))],
                otherwise: None,
            }]),
        ),
        (
            "empty any in an option",
            v2(vec![DialogueNode::Choice {
                id: None,
                options: vec![
                    option(0, None, None),
                    option(1, None, Some(DialogueCondition::Any(vec![]))),
                ],
                default: 0,
                timeout_s: 0.0,
            }]),
        ),
        (
            "default with a condition",
            v2(vec![DialogueNode::Choice {
                id: None,
                options: vec![option(0, None, Some(fact("f", Cmp::Eq, 1)))],
                default: 0,
                timeout_s: 0.0,
            }]),
        ),
        (
            "choice id twice",
            v2(vec![
                DialogueNode::Choice {
                    id: Some(1),
                    options: vec![option(0, Some(1), None)],
                    default: 0,
                    timeout_s: 0.0,
                },
                DialogueNode::Choice {
                    id: Some(1),
                    options: vec![option(0, None, None)],
                    default: 0,
                    timeout_s: 0.0,
                },
            ]),
        ),
        ("line id twice", v2(vec![say(1, Some(1)), say(1, None)])),
        (
            "variant id twice",
            v2(vec![DialogueNode::Lines {
                variants: vec![variant(1, 1.0, None), variant(1, 1.0, None)],
                next: None,
            }]),
        ),
        (
            "arm past the nodes",
            v2(vec![DialogueNode::Condition {
                arms: vec![ConditionArm {
                    when: fact("f", Cmp::Eq, 1),
                    next: Some(5),
                }],
                otherwise: None,
            }]),
        ),
        (
            "otherwise past the nodes",
            v2(vec![DialogueNode::Condition {
                arms: vec![arm(fact("f", Cmp::Eq, 1))],
                otherwise: Some(5),
            }]),
        ),
    ];
    assert!(cases.len() >= 12);
    for (why, g) in cases {
        match g.validate() {
            Err(NarrativeError::Invalid(text)) => {
                assert!(text.contains("talk.bad"), "{why}: {text}");
                assert!(
                    text.contains("node") || text.contains("start"),
                    "{why}: {text}"
                );
            }
            other => panic!("{why}: {other:?}"),
        }
        // From RON too: refused, never a panic.
        let text = g.to_ron().unwrap();
        assert!(DialogueGraph::from_ron(&text).is_err(), "{why}");
    }
}

/// The NARR-04 conversation, written as version 1 RON by hand.
const V1: &str = r#"(
    version: 1,
    name: "job_offer",
    start: 0,
    nodes: [
        Line(line: (id: 1, speaker: (7), text: "job.offer", voice: Some((11)), duration_s: 1.5), next: Some(1)),
        Choice(options: [(text: "job.yes", next: Some(2)), (text: "job.no", next: Some(4))], default: 1, timeout_s: 5.0),
        Event(name: "job_accepted", next: Some(3)),
        Line(line: (id: 2, speaker: (7), text: "job.thanks", duration_s: 1.0), next: None),
        Line(line: (id: 3, speaker: (8), text: "job.pass", duration_s: 0.5), next: None),
    ],
)"#;

#[test]
fn version_1_graphs_load_and_play_as_before() {
    let g = Arc::new(DialogueGraph::from_ron(V1).unwrap());
    assert_eq!(g.version, 1);
    let mut r = runner(1);
    r.start(g.clone(), &[]).unwrap();
    let mut out = drain(&mut r);
    out.extend(run_for(&mut r, 1.6, &NoFacts));
    assert_eq!(said(&out), vec![1]);
    assert!(out.contains(&DialogueEvent::Choices {
        options: vec![LocKey::from_id("job.yes"), LocKey::from_id("job.no")],
        indices: vec![0, 1],
        default: 1,
    }));
    r.choose(0).unwrap();
    let mut out = drain(&mut r);
    out.extend(run_for(&mut r, 1.2, &NoFacts));
    assert_eq!(out[0], DialogueEvent::Event("job_accepted".into()));
    assert_eq!(said(&out), vec![2]);
    assert!(matches!(out.last(), Some(DialogueEvent::Finished { .. })));
    // Version 1 files that use a version 2 feature are refused.
    let refused = |text: &str| {
        let e = DialogueGraph::from_ron(text).unwrap_err();
        assert!(e.to_string().contains("node"), "{e}");
    };
    refused(&V1.replace("Choice(options", "Choice(id: Some(3), options"));
    refused(&V1.replace(
        r#"(text: "job.no", next: Some(4))"#,
        r#"(text: "job.no", next: Some(4), when: Some(Fact(key: 1, cmp: Eq, value: 1)))"#,
    ));
    refused(&V1.replace(r#"duration_s: 0.5)"#, r#"duration_s: 0.5, channel: Radio)"#));
    refused(&V1.replace(
        r#"Event(name: "job_accepted", next: Some(3))"#,
        r#"Condition(arms: [(when: Fact(key: 1, cmp: Eq, value: 1), next: Some(3))])"#,
    ));
    refused(&V1.replace(
        r#"Line(line: (id: 2, speaker: (7), text: "job.thanks", duration_s: 1.0), next: None)"#,
        r#"Lines(variants: [(line: (id: 2, speaker: (7), text: "job.thanks", duration_s: 1.0))], next: None)"#,
    ));
}

fn random_condition(rng: &mut Rng, depth: u32) -> DialogueCondition {
    let leaf = |rng: &mut Rng| match rng.range_u32(0..3) {
        0 => DialogueCondition::Fact {
            key: QuestKey(u64::from(rng.range_u32(0..4))),
            cmp: [Cmp::Eq, Cmp::Ne, Cmp::Lt, Cmp::Le, Cmp::Gt, Cmp::Ge]
                [rng.range_u32(0..6) as usize],
            value: i64::from(rng.range_u32(0..3)),
        },
        1 => DialogueCondition::Chose {
            choice: rng.range_u32(0..3),
            option: rng.range_u32(0..2),
        },
        _ => DialogueCondition::Mission(MissionState::Active),
    };
    if depth >= 3 || rng.range_u32(0..2) == 0 {
        return leaf(rng);
    }
    match rng.range_u32(0..3) {
        0 => DialogueCondition::All(
            (0..rng.range_u32(0..3))
                .map(|_| random_condition(rng, depth + 1))
                .collect(),
        ),
        1 => DialogueCondition::Any(
            (0..1 + rng.range_u32(0..2))
                .map(|_| random_condition(rng, depth + 1))
                .collect(),
        ),
        _ => DialogueCondition::Not(Box::new(random_condition(rng, depth + 1))),
    }
}

fn random_graph(rng: &mut Rng) -> DialogueGraph {
    let n = 1 + rng.range_u32(0..24);
    let mut next_line = 1;
    let target = |rng: &mut Rng, i: u32| -> Option<u32> {
        // The next node mostly, an occasional jump or loop, and ends.
        match rng.range_u32(0..8) {
            0 => None,
            1 => Some(rng.range_u32(0..n)),
            _ => Some(i + 1).filter(|t| *t < n),
        }
    };
    let maybe = |rng: &mut Rng| (rng.range_u32(0..3) == 0).then(|| random_condition(rng, 1));
    let mut fresh_line = |rng: &mut Rng| {
        next_line += 1;
        let mut l = line(next_line, 0.25 + rng.f32());
        l.channel = [VoiceChannel::Spoken, VoiceChannel::Radio][rng.range_u32(0..2) as usize];
        l
    };
    let nodes = (0..n)
        .map(|i| match rng.range_u32(0..5) {
            0 => DialogueNode::Line {
                line: fresh_line(rng),
                next: target(rng, i),
            },
            1 => DialogueNode::Lines {
                variants: (0..1 + rng.range_u32(0..3))
                    .map(|_| LineVariant {
                        line: fresh_line(rng),
                        weight: 0.5 + rng.f32() * 2.0,
                        when: maybe(rng),
                    })
                    .collect(),
                next: target(rng, i),
            },
            2 => {
                let count = 1 + rng.range_u32(0..3);
                DialogueNode::Choice {
                    id: (rng.range_u32(0..2) == 0).then_some(i),
                    options: (0..count)
                        .map(|o| option(o, target(rng, i), if o == 0 { None } else { maybe(rng) }))
                        .collect(),
                    default: 0,
                    timeout_s: [0.0, 1.0][rng.range_u32(0..2) as usize],
                }
            }
            3 => DialogueNode::Condition {
                arms: (0..1 + rng.range_u32(0..3))
                    .map(|_| ConditionArm {
                        when: random_condition(rng, 1),
                        next: target(rng, i),
                    })
                    .collect(),
                otherwise: target(rng, i),
            },
            _ => DialogueNode::Event {
                name: format!("event.{i}"),
                next: target(rng, i),
            },
        })
        .collect();
    DialogueGraph {
        version: 2,
        name: "talk.random".into(),
        start: 0,
        nodes,
    }
}

/// Plays `g` with `facts` and a scripted answer every 0.5 s (the first offered option, or the
/// second when there is one on odd ticks), for at most 30 s.
fn play_scripted(g: &Arc<DialogueGraph>, seed: u64, facts: &FactTable) -> Vec<DialogueEvent> {
    let mut r = runner(seed);
    r.start_with(g.clone(), &[(SPEAKER_A, ent(1))], facts)
        .unwrap();
    let mut out = drain(&mut r);
    let mut offered: Vec<u32> = Vec::new();
    for tick in 0..30 * 60 {
        r.tick_with(TICK, facts);
        let from = out.len();
        r.drain_events(&mut out);
        for e in &out[from..] {
            if let DialogueEvent::Choices { indices, .. } = e {
                offered.clone_from(indices);
            }
        }
        if tick % 30 == 29 && !offered.is_empty() {
            let pick = offered[(tick / 30) as usize % offered.len()];
            if r.choose_with(pick as usize, facts).is_ok() {
                offered.clear();
                r.drain_events(&mut out);
            }
        }
        if !r.in_conversation() {
            break;
        }
    }
    out
}

#[test]
fn same_seed_and_inputs_give_the_same_lines_and_choices() {
    let mut rng = Rng::stream(9, StreamId::from_name("narrative.dialogue.prop"));
    let mut played = 0;
    for case in 0..300u64 {
        let g = random_graph(&mut rng);
        if g.validate().is_err() {
            assert!(DialogueGraph::from_ron(&g.to_ron().unwrap()).is_err());
            continue;
        }
        let g = Arc::new(g);
        let mut facts = FactTable::default();
        for k in 0..4 {
            facts.set(QuestKey(k), i64::from(rng.range_u32(0..3)));
        }
        let a = play_scripted(&g, case, &facts);
        let b = play_scripted(&g, case, &facts);
        assert_eq!(a, b, "case {case}");
        played += 1;
    }
    assert!(played >= 30, "only {played} random graphs passed the check");
}
