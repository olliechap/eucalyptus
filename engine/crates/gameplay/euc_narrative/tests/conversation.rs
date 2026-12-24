//! Spoken dialogue (NARR-04): a conversation with a branch played on the fixed tick, barks with
//! cooldowns, and subtitles and voice ids for the UI and the audio bridge.

use std::sync::Arc;

use euc_audio_types::SoundEventId;
use euc_ecs::Entity;
use euc_narrative::conversation::{
    BarkLine, BarkRefused, BarkSet, ChoiceOption, DialogueEvent, DialogueGraph, DialogueLine,
    DialogueNode, DialogueRunner, DialogueSettings, SpeakerId, VoiceChannel,
    SETTING_BARK_COOLDOWN_S, SETTING_SUBTITLE_LEAD_S,
};
use euc_reflect::settings::SettingValue;
use euc_reflect::LocKey;

const TICK: f64 = 1.0 / 60.0;
const FIXER: SpeakerId = SpeakerId::from_name("fixer");
const PLAYER: SpeakerId = SpeakerId::from_name("player");

fn ent(i: u32) -> Entity {
    Entity::from_bits((1u64 << 32) | u64::from(i)).unwrap()
}

fn line(id: u32, speaker: SpeakerId, key: &str, duration_s: f32) -> DialogueLine {
    DialogueLine {
        id,
        speaker,
        text: LocKey::from_id(key),
        voice: Some(SoundEventId::from_name(&format!("vo.{key}"))),
        duration_s,
        channel: VoiceChannel::Spoken,
    }
}

/// The fixer offers a job; the player takes it (an event, a thank-you) or turns it down. Built
/// in code, then loaded back from its RON as a game would load it.
fn job() -> Arc<DialogueGraph> {
    let key = LocKey::from_id;
    let graph = DialogueGraph {
        version: 1,
        name: "job_offer".into(),
        start: 0,
        nodes: vec![
            DialogueNode::Line {
                line: line(1, FIXER, "job.offer", 1.5),
                next: Some(1),
            },
            DialogueNode::Choice {
                id: None,
                options: vec![
                    ChoiceOption {
                        text: key("job.yes"),
                        next: Some(2),
                        when: None,
                    },
                    ChoiceOption {
                        text: key("job.no"),
                        next: Some(4),
                        when: None,
                    },
                ],
                default: 1,
                timeout_s: 5.0,
            },
            DialogueNode::Event {
                name: "job_accepted".into(),
                next: Some(3),
            },
            DialogueNode::Line {
                line: DialogueLine {
                    voice: None,
                    ..line(2, FIXER, "job.thanks", 1.0)
                },
                next: None,
            },
            DialogueNode::Line {
                line: line(3, PLAYER, "job.pass", 0.5),
                next: None,
            },
        ],
    };
    let text = graph.to_ron().unwrap();
    let loaded = DialogueGraph::from_ron(&text).unwrap();
    assert_eq!(loaded, graph);
    Arc::new(loaded)
}

fn run_for(runner: &mut DialogueRunner, seconds: f64, out: &mut Vec<DialogueEvent>) {
    for _ in 0..(seconds / TICK).round() as usize {
        runner.tick(TICK);
        runner.drain_events(out);
    }
}

fn subtitles(events: &[DialogueEvent]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|e| match e {
            DialogueEvent::Subtitle(s) => Some(s.line),
            _ => None,
        })
        .collect()
}

#[test]
fn conversation_branches_on_the_choice_and_finishes() {
    let (fixer, me) = (ent(1), ent(2));
    let mut runner = DialogueRunner::new(DialogueSettings::default(), 7);
    runner
        .start(job(), &[(FIXER, fixer), (PLAYER, me)])
        .unwrap();
    let mut out = Vec::new();
    runner.drain_events(&mut out);
    // The subtitle shows on the tick the line starts, cast to the fixer; the voice follows
    // after the 50 ms lead.
    let DialogueEvent::Subtitle(first) = &out[0] else {
        panic!("{out:?}")
    };
    assert_eq!(first.line, 1);
    assert_eq!(first.entity, Some(fixer));
    assert_eq!(first.text, LocKey::from_id("job.offer"));
    assert!(!first.bark);
    assert!((first.duration_s - 1.55).abs() < 1e-6);
    assert_eq!(out.len(), 1, "no voice before the lead");
    out.clear();
    // Four ticks: the third ends a hair short of 50 ms in floating point.
    run_for(&mut runner, 4.0 * TICK, &mut out);
    assert_eq!(
        out,
        vec![DialogueEvent::Voice {
            event: SoundEventId::from_name("vo.job.offer"),
            speaker: Some(fixer),
            line: 1,
            channel: VoiceChannel::Spoken,
        }]
    );
    out.clear();
    // The line ends and the choice opens; it holds until answered.
    run_for(&mut runner, 1.6, &mut out);
    assert_eq!(
        out,
        vec![DialogueEvent::Choices {
            options: vec![LocKey::from_id("job.yes"), LocKey::from_id("job.no")],
            indices: vec![0, 1],
            default: 1,
        }]
    );
    out.clear();
    assert!(runner.choose(5).is_err());
    runner.choose(0).unwrap();
    runner.drain_events(&mut out);
    assert_eq!(out[0], DialogueEvent::Event("job_accepted".into()));
    assert_eq!(subtitles(&out), vec![2]);
    // A line with no voice posts none.
    out.clear();
    run_for(&mut runner, 1.2, &mut out);
    assert_eq!(
        out,
        vec![DialogueEvent::Finished {
            name: "job_offer".into()
        }]
    );
    assert!(!runner.in_conversation());
    assert!(runner.choose(0).is_err());
}

#[test]
fn an_unanswered_choice_takes_its_default() {
    let mut runner = DialogueRunner::new(DialogueSettings::default(), 7);
    runner.start(job(), &[(FIXER, ent(1))]).unwrap();
    let mut out = Vec::new();
    run_for(&mut runner, 1.6 + 4.9, &mut out);
    assert!(runner.in_conversation(), "still waiting at 4.9 s");
    out.clear();
    run_for(&mut runner, 0.2, &mut out);
    // The default turns the job down: the player's line, uncast speakers have no entity.
    let DialogueEvent::Subtitle(pass) = &out[0] else {
        panic!("{out:?}")
    };
    assert_eq!(pass.line, 3);
    assert_eq!(pass.entity, None);
    run_for(&mut runner, 1.0, &mut out);
    assert!(out
        .iter()
        .any(|e| matches!(e, DialogueEvent::Finished { .. })));
}

#[test]
fn a_second_conversation_waits_its_turn() {
    let mut runner = DialogueRunner::new(DialogueSettings::default(), 7);
    runner.start(job(), &[]).unwrap();
    assert!(runner.start(job(), &[]).is_err());
}

fn chatter() -> BarkSet {
    let bark = |id: u32, key: &str, needs: &[&str]| BarkLine {
        line: line(id, FIXER, key, 0.8),
        weight: 1.0,
        needs: needs.iter().map(|s| s.to_string()).collect(),
    };
    BarkSet {
        name: "guard_chatter".into(),
        lines: vec![
            bark(10, "bark.quiet", &[]),
            bark(11, "bark.cold", &[]),
            bark(12, "bark.reload", &["reloading"]),
        ],
    }
}

#[test]
fn bark_cooldowns_keep_lines_from_repeating() {
    let guard = ent(5);
    let mut runner = DialogueRunner::new(DialogueSettings::default(), 11);
    let set = chatter();
    let mut out = Vec::new();
    let a = runner.bark(&set, guard, &[]).unwrap();
    run_for(&mut runner, 1.0, &mut out);
    let b = runner.bark(&set, guard, &[]).unwrap();
    assert_ne!(a, b, "the line just said is cooling down");
    assert!(
        [a, b].iter().all(|id| *id != 12),
        "the reload line needs its tag"
    );
    run_for(&mut runner, 1.0, &mut out);
    assert_eq!(runner.bark(&set, guard, &[]), Err(BarkRefused::NoLine));
    // With the tag, the reload line is ready.
    assert_eq!(runner.bark(&set, guard, &["reloading"]), Ok(12));
    // After `narrative.bark_cooldown_s` (8 s) from the first, it can play again.
    run_for(&mut runner, 6.1, &mut out);
    assert_eq!(runner.bark(&set, guard, &[]), Ok(a));
    // Every bark showed a subtitle marked as a bark, on the guard, and posted its voice.
    let shown: Vec<_> = out
        .iter()
        .filter_map(|e| match e {
            DialogueEvent::Subtitle(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(shown.len(), 3);
    assert!(shown.iter().all(|s| s.bark && s.entity == Some(guard)));
    let voices = out
        .iter()
        .filter(|e| matches!(e, DialogueEvent::Voice { .. }))
        .count();
    assert_eq!(voices, 3);
}

#[test]
fn barks_lose_to_conversations_and_queue_behind_each_other() {
    let guard = ent(5);
    let set = chatter();
    let mut runner = DialogueRunner::new(DialogueSettings::default(), 11);
    let mut out = Vec::new();
    runner.bark(&set, guard, &[]).unwrap();
    runner.bark(&set, guard, &[]).unwrap();
    runner.drain_events(&mut out);
    assert_eq!(subtitles(&out).len(), 1, "the second waits for the first");
    run_for(&mut runner, 0.9, &mut out);
    assert_eq!(subtitles(&out).len(), 2, "then plays");
    // A conversation cuts the bark playing, and barks are refused while it runs.
    runner.bark(&set, guard, &["reloading"]).unwrap();
    runner.start(job(), &[(FIXER, ent(1))]).unwrap();
    assert_eq!(
        runner.bark(&set, guard, &["reloading"]),
        Err(BarkRefused::Foreground)
    );
}

#[test]
fn bark_draws_are_reproducible_from_the_seed() {
    let draw = |seed: u64| {
        let set = chatter();
        let mut runner = DialogueRunner::new(DialogueSettings::default(), seed);
        let mut out = Vec::new();
        let mut ids = Vec::new();
        for _ in 0..6 {
            ids.push(runner.bark(&set, ent(5), &["reloading"]).unwrap_or(0));
            run_for(&mut runner, 3.0, &mut out);
        }
        ids
    };
    assert_eq!(draw(3), draw(3));
    assert!((1..40).any(|s| draw(s) != draw(3)), "the seed matters");
}

#[test]
fn graphs_are_checked_when_loaded() {
    let base = || DialogueGraph {
        version: 1,
        name: "bad".into(),
        start: 0,
        nodes: vec![DialogueNode::Line {
            line: line(1, FIXER, "a", 1.0),
            next: None,
        }],
    };
    assert!(base().validate().is_ok());
    let mut g = base();
    g.start = 3;
    assert!(g.validate().is_err());
    let mut g = base();
    g.nodes[0] = DialogueNode::Line {
        line: line(1, FIXER, "a", 1.0),
        next: Some(9),
    };
    assert!(g.validate().is_err());
    let mut g = base();
    g.nodes[0] = DialogueNode::Choice {
        id: None,
        options: vec![ChoiceOption {
            text: LocKey::from_id("x"),
            next: None,
            when: None,
        }],
        default: 1,
        timeout_s: 0.0,
    };
    assert!(g.validate().is_err(), "default past the options");
    let mut g = base();
    g.nodes[0] = DialogueNode::Line {
        line: line(1, FIXER, "a", 0.0),
        next: None,
    };
    assert!(g.validate().is_err(), "a line needs a duration");
    let mut g = base();
    g.version = 3;
    assert!(g.validate().is_err(), "a version newer than this build");
    // A loop of events ends the conversation instead of spinning.
    let mut g = base();
    g.nodes = vec![DialogueNode::Event {
        name: "again".into(),
        next: Some(0),
    }];
    let mut runner = DialogueRunner::new(DialogueSettings::default(), 1);
    runner.start(Arc::new(g), &[]).unwrap();
    let mut out = Vec::new();
    runner.drain_events(&mut out);
    assert!(matches!(out.last(), Some(DialogueEvent::Finished { .. })));
    assert!(!runner.in_conversation());
    // Bad RON is a parse error.
    assert!(DialogueGraph::from_ron("(version: 1, name: \"x\")").is_err());
}

#[test]
fn settings_set_the_cooldown_and_the_lead() {
    let settings = DialogueSettings::from_values(|key| match key {
        SETTING_BARK_COOLDOWN_S => Some(SettingValue::Float(2.0)),
        SETTING_SUBTITLE_LEAD_S => Some(SettingValue::Int(0)),
        _ => None,
    });
    assert_eq!(settings.bark_cooldown_s, 2.0);
    assert_eq!(settings.subtitle_lead_s, 0.0);
    // No lead: the voice comes with the subtitle.
    let mut runner = DialogueRunner::new(settings, 7);
    runner.start(job(), &[(FIXER, ent(1))]).unwrap();
    let mut out = Vec::new();
    runner.drain_events(&mut out);
    assert!(matches!(out[1], DialogueEvent::Voice { .. }), "{out:?}");
}
