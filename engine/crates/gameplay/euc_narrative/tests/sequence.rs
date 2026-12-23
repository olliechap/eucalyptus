//! Sequence tracks and spline cameras (NARR-05): an ending beat with a rail, animation, sound,
//! music, subtitle and gameplay tracks plays on the tick; skipping lands on the state playing
//! through reaches; and the same play fires the same events every run.

use std::sync::Arc;

use euc_audio_types::SoundEventId;
use euc_math::{Rng, StreamId, Vec3};
use euc_narrative::conversation::SpeakerId;
use euc_narrative::quest::{QuestEffect, QuestKey};
use euc_narrative::tracks::{
    AnimKey, CameraRail, EffectKey, MusicKey, RailKind, SequenceEvent, SoundKey, SubtitleKey, Track,
};
use euc_narrative::{CameraShot, NarrativeError, Sequence, Sequencer, SEQUENCE_VERSION};
use euc_reflect::LocKey;

/// A power of two, so tick times add up exactly.
const DT: f64 = 0.25;

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn shot(start_s: f64, position: [f32; 3], cut: bool) -> CameraShot {
    CameraShot {
        start_s,
        position,
        look_at: [0.0, 0.0, 0.0],
        fov_deg: 50.0,
        cut,
    }
}

/// The slice's ending beat, made up: a wide shot, a rail push-in from 2 s to 6 s, a close shot.
/// The hero sits down and lowers their weapon, the music turns, two lines are said, and the
/// mission is told the beat played.
fn ending() -> Sequence {
    let hero = key("hero");
    Sequence {
        version: SEQUENCE_VERSION,
        overrides: vec![],
        name: "ending".into(),
        length_s: 10.0,
        shots: vec![
            shot(0.0, [0.0, 5.0, 20.0], true),
            shot(6.0, [1.0, 1.6, 2.0], true),
        ],
        checkpoints: vec![3.0, 7.5],
        rails: vec![CameraRail {
            start_s: 2.0,
            end_s: 6.0,
            kind: RailKind::Through,
            points: vec![
                [0.0, 4.0, 16.0],
                [2.0, 3.0, 10.0],
                [1.0, 2.0, 5.0],
                [0.5, 1.7, 3.0],
            ],
            look_at: Some([0.0, 1.5, 0.0]),
            fov_deg: 45.0,
            cut: true,
        }],
        tracks: vec![
            Track::Animation {
                actor: hero,
                keys: vec![
                    AnimKey {
                        t: 0.0,
                        param: key("sit"),
                        value: 0.0,
                    },
                    AnimKey {
                        t: 1.5,
                        param: key("sit"),
                        value: 1.0,
                    },
                    AnimKey {
                        t: 4.0,
                        param: key("weapon_down"),
                        value: 1.0,
                    },
                    AnimKey {
                        t: 8.0,
                        param: key("sit"),
                        value: 0.5,
                    },
                ],
            },
            Track::Sound {
                actor: Some(hero),
                keys: vec![
                    SoundKey {
                        t: 1.5,
                        sound: SoundEventId::from_name("chair_creak"),
                    },
                    SoundKey {
                        t: 4.0,
                        sound: SoundEventId::from_name("weapon_holster"),
                    },
                ],
            },
            Track::Music {
                keys: vec![
                    MusicKey {
                        t: 0.0,
                        state: key("tense"),
                    },
                    MusicKey {
                        t: 5.0,
                        state: key("resolve"),
                    },
                ],
            },
            Track::Subtitles {
                keys: vec![
                    SubtitleKey {
                        t: 2.5,
                        line: 1,
                        speaker: SpeakerId::from_name("hero"),
                        text: LocKey(11),
                        duration_s: 2.0,
                    },
                    SubtitleKey {
                        t: 7.0,
                        line: 2,
                        speaker: SpeakerId::from_name("fixer"),
                        text: LocKey(12),
                        duration_s: 2.0,
                    },
                ],
            },
            Track::Events {
                keys: vec![
                    EffectKey {
                        t: 4.0,
                        effect: QuestEffect::SetTag {
                            tag: key("truce"),
                            on: true,
                        },
                    },
                    EffectKey {
                        t: 9.5,
                        effect: QuestEffect::GiveItem {
                            item: key("keepsake"),
                            count: 1,
                        },
                    },
                ],
            },
        ],
    }
}

fn drain(s: &mut Sequencer) -> Vec<SequenceEvent> {
    let mut out = Vec::new();
    s.drain_events(&mut out);
    out
}

fn effects(events: &[SequenceEvent]) -> Vec<QuestEffect> {
    events
        .iter()
        .filter_map(|e| match e {
            SequenceEvent::Effect(x) => Some(*x),
            _ => None,
        })
        .collect()
}

#[test]
fn the_ending_beat_plays_its_tracks_on_the_tick() {
    let seq = Arc::new(ending());
    seq.validate().unwrap();
    assert_eq!(Sequence::from_ron(&seq.to_ron().unwrap()).unwrap(), *seq);
    let mut s = Sequencer::new();
    s.play(seq.clone());
    let hero = key("hero");
    assert_eq!(
        drain(&mut s),
        [
            SequenceEvent::AnimParam {
                actor: hero,
                param: key("sit"),
                value: 0.0
            },
            SequenceEvent::Music(key("tense")),
        ]
    );
    let mut by_tick = Vec::new();
    let mut cuts = Vec::new();
    let mut rail_positions = Vec::new();
    loop {
        let going = s.tick(DT);
        if let Some(camera) = s.camera().copied() {
            if camera.cut {
                cuts.push(s.time_s());
            }
            if (2.0..6.0).contains(&s.time_s()) {
                rail_positions.push(camera.position);
                assert_eq!(camera.fov_deg, 45.0);
                assert_eq!(camera.look_at, Vec3::new(0.0, 1.5, 0.0));
            }
        }
        by_tick.push((s.time_s(), drain(&mut s)));
        if !going {
            break;
        }
    }
    let at = |t: f64| {
        by_tick
            .iter()
            .find(|(time, _)| *time == t)
            .map(|(_, e)| e.clone())
            .unwrap()
    };
    // Same-time keys fire in track order.
    assert_eq!(
        at(1.5),
        [
            SequenceEvent::AnimParam {
                actor: hero,
                param: key("sit"),
                value: 1.0
            },
            SequenceEvent::Sound {
                actor: Some(hero),
                sound: SoundEventId::from_name("chair_creak")
            },
        ]
    );
    assert!(
        matches!(&at(2.5)[..], [SequenceEvent::Subtitle(line)] if line.line == 1 && line.duration_s == 2.0)
    );
    assert_eq!(at(4.5), [SequenceEvent::SubtitleCleared]);
    assert_eq!(
        effects(&at(4.0)),
        [QuestEffect::SetTag {
            tag: key("truce"),
            on: true
        }]
    );
    assert_eq!(at(5.0), [SequenceEvent::Music(key("resolve"))]);
    // The last tick reaches the end, fires the last keys and ends.
    let (end, last) = by_tick.last().unwrap();
    assert_eq!(*end, 10.0);
    assert_eq!(last.last(), Some(&SequenceEvent::Ended));
    assert!(!s.is_playing() && s.camera().is_none());

    // Onto the rail and off it again are cuts; nothing else is.
    assert_eq!(cuts, [2.0, 6.0]);
    // The rail runs at a steady speed: equal time, equal distance (to a few percent).
    let steps: Vec<f32> = rail_positions
        .windows(2)
        .map(|w| (w[1] - w[0]).length())
        .collect();
    let mean = steps.iter().sum::<f32>() / steps.len() as f32;
    assert!(mean > 0.5, "{steps:?}");
    assert!(
        steps.iter().all(|d| (d - mean).abs() < 0.05 * mean),
        "{steps:?}"
    );
    assert!((rail_positions[0] - Vec3::new(0.0, 4.0, 16.0)).length() < 1e-3);
}

/// Plays `seq` to `to` in steps of [`DT`] and returns every event.
fn play_to(seq: &Arc<Sequence>, to: f64) -> (Sequencer, Vec<SequenceEvent>) {
    let mut s = Sequencer::new();
    s.play(seq.clone());
    let mut events = drain(&mut s);
    while s.time_s() < to {
        assert!(s.tick(DT));
        events.extend(drain(&mut s));
    }
    assert_eq!(s.time_s(), to);
    (s, events)
}

#[test]
fn skip_lands_on_the_same_state_as_playing_through() {
    let seq = Arc::new(ending());
    for (from, checkpoint) in [(0.0, 3.0), (1.0, 3.0), (3.25, 7.5), (0.5, 7.5)] {
        let (through, played) = play_to(&seq, checkpoint);
        let (mut skipper, mut skipped) = play_to(&seq, from);
        // Skips from before the first checkpoint stop there; skip again to reach the second.
        while skipper.time_s() < checkpoint {
            skipper.skip_to_checkpoint();
            skipped.extend(drain(&mut skipper));
        }
        assert_eq!(skipper.time_s(), checkpoint);
        assert_eq!(
            skipper.state(),
            through.state(),
            "skip {from} -> {checkpoint}"
        );
        assert_eq!(effects(&skipped), effects(&played));
        let (a, b) = (skipper.camera().unwrap(), through.camera().unwrap());
        assert_eq!(
            (a.position, a.look_at, a.fov_deg),
            (b.position, b.look_at, b.fov_deg)
        );
        // Both play on the same from here.
        let mut a_rest = Vec::new();
        let mut b_rest = Vec::new();
        let (mut a, mut b) = (skipper, through);
        while a.tick(DT) | b.tick(DT) {
            a.drain_events(&mut a_rest);
            b.drain_events(&mut b_rest);
        }
        a.drain_events(&mut a_rest);
        b.drain_events(&mut b_rest);
        assert_eq!(a_rest, b_rest);
    }
    // Skipping a mid-sequence sound drops it; skipping past the last checkpoint ends.
    let (mut s, _) = play_to(&seq, 3.25);
    s.skip_to_checkpoint();
    let skipped = drain(&mut s);
    assert!(!skipped
        .iter()
        .any(|e| matches!(e, SequenceEvent::Sound { .. })));
    assert!(skipped.contains(&SequenceEvent::Music(key("resolve"))));
    assert!(skipped.contains(&SequenceEvent::AnimParam {
        actor: key("hero"),
        param: key("weapon_down"),
        value: 1.0
    }));
    s.skip_to_checkpoint();
    let end = drain(&mut s);
    assert_eq!(end.last(), Some(&SequenceEvent::Ended));
    assert!(end.contains(&SequenceEvent::Effect(QuestEffect::GiveItem {
        item: key("keepsake"),
        count: 1
    })));
    assert!(!s.is_playing());
}

/// A random sequence: tracks of keys on an eighth-second grid, checkpoints on the tick grid.
fn random_sequence(rng: &mut Rng) -> Sequence {
    let length_s = f64::from(rng.range_u32(8..40)) * DT;
    let grid = |rng: &mut Rng| f64::from(rng.range_u32(0..(length_s * 8.0) as u32 + 1)) / 8.0;
    let sorted = |rng: &mut Rng, n: u32| {
        let mut t: Vec<f64> = (0..n).map(|_| grid(rng)).collect();
        t.sort_by(f64::total_cmp);
        t
    };
    let names = ["a", "b", "c"];
    let mut tracks = Vec::new();
    for _ in 0..rng.range_u32(1..7) {
        let n = rng.range_u32(0..6);
        let times = sorted(rng, n);
        tracks.push(match rng.range_u32(0..5) {
            0 => Track::Animation {
                actor: key(names[rng.range_u32(0..3) as usize]),
                keys: times
                    .iter()
                    .map(|&t| AnimKey {
                        t,
                        param: key(names[rng.range_u32(0..3) as usize]),
                        value: rng.f32(),
                    })
                    .collect(),
            },
            1 => Track::Sound {
                actor: None,
                keys: times
                    .iter()
                    .map(|&t| SoundKey {
                        t,
                        sound: SoundEventId(u64::from(rng.next_u32())),
                    })
                    .collect(),
            },
            2 => Track::Music {
                keys: times
                    .iter()
                    .map(|&t| MusicKey {
                        t,
                        state: key(names[rng.range_u32(0..3) as usize]),
                    })
                    .collect(),
            },
            3 => Track::Subtitles {
                keys: times
                    .iter()
                    .map(|&t| SubtitleKey {
                        t,
                        line: rng.next_u32(),
                        speaker: SpeakerId(1),
                        text: LocKey(2),
                        duration_s: rng.range_u32(1..12) as f32 / 8.0,
                    })
                    .collect(),
            },
            _ => Track::Events {
                keys: times
                    .iter()
                    .map(|&t| EffectKey {
                        t,
                        effect: QuestEffect::Checkpoint(rng.next_u32()),
                    })
                    .collect(),
            },
        });
    }
    let mut checkpoints: Vec<f64> = (0..rng.range_u32(1..4))
        .map(|_| f64::from(rng.range_u32(1..(length_s / DT) as u32)) * DT)
        .collect();
    checkpoints.sort_by(f64::total_cmp);
    checkpoints.dedup();
    Sequence {
        version: SEQUENCE_VERSION,
        overrides: vec![],
        name: "random".into(),
        length_s,
        shots: vec![shot(0.0, [0.0, 0.0, 5.0], true)],
        checkpoints,
        rails: Vec::new(),
        tracks,
    }
}

#[test]
fn random_skips_match_playing_through() {
    let mut rng = Rng::stream(5, StreamId::from_name("narrative.sequence.prop"));
    for n in 0..300 {
        let seq = Arc::new(random_sequence(&mut rng));
        seq.validate().unwrap();
        let from = f64::from(rng.range_u32(0..(seq.length_s / DT) as u32)) * DT;
        let (mut skipper, mut skipped) = play_to(&seq, from);
        skipper.skip_to_checkpoint();
        skipped.extend(drain(&mut skipper));
        if !skipper.is_playing() {
            // Past the last checkpoint: the skip ends the sequence like playing it out.
            let (mut through, mut played) = play_to(&seq, from);
            while through.tick(DT) {}
            through.drain_events(&mut played);
            assert_eq!(effects(&skipped), effects(&played), "sequence {n}");
            assert_eq!(skipper.state().anim, through.state().anim, "sequence {n}");
            assert_eq!(skipper.state().music, through.state().music, "sequence {n}");
            continue;
        }
        let (through, played) = play_to(&seq, skipper.time_s());
        assert_eq!(skipper.state(), through.state(), "sequence {n} from {from}");
        assert_eq!(effects(&skipped), effects(&played), "sequence {n}");
    }
}

#[test]
fn the_same_play_fires_the_same_events() {
    let run = || {
        let (mut s, mut events) = play_to(&Arc::new(ending()), 3.0);
        s.skip_to_checkpoint();
        while s.tick(DT) {}
        s.drain_events(&mut events);
        format!("{events:?}")
    };
    assert_eq!(run(), run());
}

#[test]
fn bad_tracks_and_rails_are_refused() {
    let invalid = |seq: Sequence| matches!(seq.validate(), Err(NarrativeError::Invalid(_)));
    let mut late = ending();
    late.rails[0].end_s = 11.0;
    assert!(invalid(late));
    let mut backwards = ending();
    backwards.rails[0].end_s = 1.0;
    assert!(invalid(backwards));
    let mut bezier = ending();
    bezier.rails[0].kind = RailKind::Bezier;
    bezier.rails[0].points.pop();
    assert!(invalid(bezier));
    let mut unordered = ending();
    if let Track::Animation { keys, .. } = &mut unordered.tracks[0] {
        keys.swap(1, 2);
    }
    assert!(invalid(unordered));
    let mut silent = ending();
    if let Track::Subtitles { keys } = &mut silent.tracks[3] {
        keys[0].duration_s = 0.0;
    }
    assert!(invalid(silent));
    let mut past = ending();
    if let Track::Events { keys } = &mut past.tracks[4] {
        keys[1].t = 12.0;
    }
    assert!(invalid(past));
    // A version 1 file has no tracks or rails and still loads.
    let v1 = r#"(version: 1, name: "old", length_s: 1.0, shots: [(start_s: 0.0, position: (0.0, 0.0, 1.0), look_at: (0.0, 0.0, 0.0))])"#;
    assert!(Sequence::from_ron(v1).unwrap().tracks.is_empty());
}

#[test]
#[ignore = "bench: cargo test -p euc_narrative --release -- --ignored bench_sequence"]
fn bench_sequence() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // Eight tracks sampled every tick, as the budget table counts them.
    let mut seq = ending();
    let extra = seq.tracks[..3].to_vec();
    seq.tracks.extend(extra);
    seq.length_s = 1e9;
    seq.checkpoints.clear();
    let seq = Arc::new(seq);
    let mut s = Sequencer::new();
    s.play(seq.clone());
    let mut out = Vec::new();
    euc_verify_harness::bench::measure("euc_narrative::bench_sequence", || {
        if !s.tick(1.0 / 60.0) || s.time_s() > 9.0 {
            s.play(seq.clone());
        }
        out.clear();
        s.drain_events(&mut out);
        std::hint::black_box(s.camera());
    });
}
