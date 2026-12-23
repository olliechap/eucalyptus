//! The music system: what it plans, and what is heard. Media here are steady levels, so the mix
//! says which layers play and on which frame each change lands.

use super::*;
use crate::{encode_media, AudioConfig, AudioEngine, AudioRenderer, MediaCodec};

const RATE: usize = 48_000;
/// A beat and a bar at 120 beats a minute, four a bar.
const BEAT: usize = 24_000;
const BAR: usize = 96_000;
/// A frame of the game at 60 Hz.
const FRAME: usize = 800;

/// Calm is two bars of a base (0.1) and a layer (0.2) that comes in from half intensity; battle
/// is two bars of 0.4; won is one bar of 0.3 and goes back to calm. The stinger is 0.05.
const SET: &str = r#"(
    version: 1,
    name: "test",
    segments: [
        (name: "calm", tempo: (bpm: 120.0), bars: 2, layers: [
            (media: "base"),
            (media: "drums", level: [(0.5, 0.0), (0.6, 1.0)], fade_in_ms: 100, fade_out_ms: 200),
        ]),
        (name: "battle", tempo: (bpm: 120.0), bars: 2, layers: [(media: "battle")]),
        (name: "won", tempo: (bpm: 120.0), bars: 1, layers: [(media: "won")]),
    ],
    states: [
        (name: "calm", segments: ["calm"]),
        (name: "battle", segments: ["battle"]),
        (name: "won", segments: ["won"], end: Then("calm")),
        (name: "lost", segments: ["won"], end: Stop),
        (name: "intro", segments: ["won", "battle", "calm"], end: LoopFrom(1)),
    ],
    transitions: [(fade_out_ms: 0)],
    stingers: [
        (name: "clear", media: "clear", quantise: Beat, duck_db: 20.0, duck_attack_ms: 0, duck_release_ms: 100),
    ],
)"#;

const CALM: MusicStateId = MusicStateId::from_name("calm");
const BATTLE: MusicStateId = MusicStateId::from_name("battle");
const WON: MusicStateId = MusicStateId::from_name("won");
const CLEAR: StingerId = StingerId::from_name("clear");

fn set() -> MusicSet {
    MusicSet::from_ron(SET).unwrap()
}

fn load_levels(audio: &mut AudioEngine) {
    for (name, level, frames) in [
        ("base", 0.1, 2 * BAR),
        ("drums", 0.2, 2 * BAR),
        ("battle", 0.4, 2 * BAR),
        ("won", 0.3, BAR),
        ("clear", 0.05, BEAT),
    ] {
        audio
            .load_media(name, &vec![level; frames], 1, RATE as u32)
            .unwrap();
    }
}

fn engine() -> AudioEngine {
    let mut audio = AudioEngine::new(AudioConfig::default()).unwrap();
    load_levels(&mut audio);
    audio.load_music(&set()).unwrap();
    audio
}

/// The left channel of the next `frames`, a game frame at a time.
fn hear(audio: &mut AudioEngine, frames: usize) -> Vec<f32> {
    let mut out = Vec::new();
    while out.len() < frames {
        let n = FRAME.min(frames - out.len());
        out.extend(audio.mix(n).chunks(2).map(|f| f[0]));
    }
    out
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

/// The first frame at about `level`.
fn first(heard: &[f32], level: f32) -> usize {
    heard
        .iter()
        .position(|&s| near(s, level))
        .unwrap_or_else(|| panic!("nothing at {level}"))
}

#[test]
fn a_change_asked_for_mid_bar_starts_on_the_next_bar() {
    let mut audio = engine();
    audio.music_mut().request(CALM, Quantise::Bar);
    let mut heard = hear(&mut audio, BAR / 2);
    let start = first(&heard, 0.1);
    assert!(start < RATE / 50, "silence gives way at once: {start}");
    assert!(audio.music_mut().request(BATTLE, Quantise::Bar));
    assert_eq!(audio.music().pending(), Some(Some(BATTLE)));
    assert_eq!(audio.music().state(), Some(CALM));
    heard.extend(hear(&mut audio, BAR));
    assert_eq!(first(&heard, 0.4), start + BAR, "to the sample");
    assert!(near(heard[start + BAR - 1], 0.1), "calm up to the line");
    assert_eq!(audio.music().state(), Some(BATTLE));
    assert_eq!(audio.music().pending(), None);
}

#[test]
fn beat_and_segment_end_and_immediate_changes() {
    for (quantise, asked, lands) in [
        (Quantise::Beat, BEAT + 5_000, 2 * BEAT),
        (Quantise::SegmentEnd, 5_000, 2 * BAR),
        // Asked for with the next pass of the segment already handed over.
        (Quantise::SegmentEnd, 2 * BAR - 12_000, 2 * BAR),
        (Quantise::Bar, 2 * BAR - 12_000, 2 * BAR),
    ] {
        let mut audio = engine();
        audio.music_mut().request(CALM, Quantise::Immediate);
        let mut heard = hear(&mut audio, asked);
        let start = first(&heard, 0.1);
        audio.music_mut().request(BATTLE, quantise);
        heard.extend(hear(&mut audio, lands - asked + BAR));
        assert_eq!(first(&heard, 0.4), start + lands, "{quantise:?}");
        assert!(
            heard[start + lands..].iter().all(|&s| near(s, 0.4)),
            "{quantise:?}: only battle after the change"
        );
    }
    let mut audio = engine();
    audio.music_mut().request(CALM, Quantise::Bar);
    hear(&mut audio, 10_000);
    audio.music_mut().request(BATTLE, Quantise::Immediate);
    let at = first(&hear(&mut audio, 4_000), 0.4);
    assert!(at < RATE / 50, "at once: {at}");
}

#[test]
fn segments_follow_each_other_without_a_gap() {
    let mut audio = engine();
    audio.music_mut().request(BATTLE, Quantise::Bar);
    let heard = hear(&mut audio, 7 * BAR);
    let start = first(&heard, 0.4);
    assert!(
        heard[start..].iter().all(|&s| near(s, 0.4)),
        "a loop has no seam"
    );
    // An intro, then the two segments after it over and over.
    let mut audio = engine();
    audio
        .music_mut()
        .request(MusicStateId::from_name("intro"), Quantise::Bar);
    let heard = hear(&mut audio, 11 * BAR);
    let start = first(&heard, 0.3);
    let bars: Vec<f32> = (0..10).map(|b| heard[start + b * BAR + 100]).collect();
    let expected = [0.3, 0.4, 0.4, 0.1, 0.1, 0.4, 0.4, 0.1, 0.1, 0.4];
    assert!(
        bars.iter().zip(expected).all(|(a, b)| near(*a, b)),
        "{bars:?}"
    );
}

#[test]
fn a_state_can_lead_to_another_or_to_silence() {
    let mut audio = engine();
    audio.music_mut().request(WON, Quantise::Bar);
    let heard = hear(&mut audio, 2 * BAR);
    let start = first(&heard, 0.3);
    assert_eq!(first(&heard, 0.1), start + BAR);
    assert_eq!(audio.music().state(), Some(CALM));

    let mut audio = engine();
    let lost = MusicStateId::from_name("lost");
    audio.music_mut().request(lost, Quantise::Bar);
    let heard = hear(&mut audio, 2 * BAR);
    let start = first(&heard, 0.3);
    assert!(near(heard[start + BAR - 1], 0.3));
    assert!(heard[start + BAR..].iter().all(|&s| s == 0.0));
    assert_eq!(audio.music().state(), None);
    assert_eq!(audio.stats().real_voices, 0);
}

#[test]
fn intensity_fades_layers_in_and_out() {
    let mut audio = engine();
    audio.music_mut().request(CALM, Quantise::Bar);
    let quiet = hear(&mut audio, 20_000);
    assert!(near(quiet[19_999], 0.1), "drums are silent");
    assert_eq!(audio.stats().real_voices, 2, "but they keep time");
    audio.music_mut().set_intensity(0.55);
    assert!(near(hear(&mut audio, 20_000)[19_999], 0.2), "half way in");
    audio.music_mut().set_intensity(1.0);
    let up = hear(&mut audio, 20_000);
    assert!(near(up[19_999], 0.3));
    let step = up
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(step < 1e-4, "no step to click: {step}");
    // Down again across the segment's end: the fade carries on through it.
    let start_to_end = 2 * BAR - 60_000;
    hear(&mut audio, start_to_end - 3_000);
    audio.music_mut().set_intensity(0.0);
    let down = hear(&mut audio, 20_000);
    let step = down
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(step < 1e-4, "no step at the loop: {step}");
    assert!(near(down[19_999], 0.1));
}

#[test]
fn layer_changes_can_wait_for_the_bar() {
    let mut set = set();
    set.segments[0].layer_changes = Quantise::Bar;
    let mut audio = engine();
    audio.load_music(&set).unwrap();
    audio.music_mut().request(CALM, Quantise::Bar);
    let mut heard = hear(&mut audio, 30_000);
    let start = first(&heard, 0.1);
    audio.music_mut().set_intensity(1.0);
    heard.extend(hear(&mut audio, BAR));
    assert!(near(heard[start + BAR], 0.1));
    assert!(near(heard[start + BAR + 2_400], 0.2), "half of 100 ms in");
    assert!(near(heard[start + BAR + 4_800], 0.3));
}

#[test]
fn intensity_moves_over_time() {
    let mut audio = engine();
    audio.music_mut().set_intensity_over(1.0, 2.0);
    audio.music_mut().request(CALM, Quantise::Bar);
    hear(&mut audio, RATE);
    let half = audio.music().intensity();
    assert!((half - 0.5).abs() < 0.02, "{half}");
    hear(&mut audio, RATE + FRAME);
    assert_eq!(audio.music().intensity(), 1.0);
    audio.music_mut().set_intensity(f32::NAN);
    assert_eq!(audio.music().intensity(), 1.0);
}

#[test]
fn a_change_can_land_nearest_a_moment_ahead() {
    // 5.2 s is nearest the bar line at 6 s, a bar into the segment's second pass.
    for (seconds, bar) in [(5.2, 3), (4.7, 2), (3.9, 2), (0.3, 1)] {
        let mut audio = engine();
        audio.music_mut().request(CALM, Quantise::Bar);
        let mut heard = hear(&mut audio, FRAME);
        let start = first(&heard, 0.1);
        audio.music_mut().request_in(BATTLE, seconds, Quantise::Bar);
        heard.extend(hear(&mut audio, 4 * BAR));
        assert_eq!(first(&heard, 0.4), start + bar * BAR, "{seconds} s");
    }
}

#[test]
fn a_newer_request_replaces_a_waiting_one() {
    let mut audio = engine();
    audio.music_mut().request(CALM, Quantise::Bar);
    hear(&mut audio, 10_000);
    audio.music_mut().request(BATTLE, Quantise::Bar);
    hear(&mut audio, 10_000);
    // Back to the state that plays: nothing changes.
    audio.music_mut().request(CALM, Quantise::Bar);
    assert_eq!(audio.music().pending(), None);
    assert!(hear(&mut audio, 2 * BAR).iter().all(|&s| near(s, 0.1)));
    // Asked every frame, it is one request.
    let mut heard = Vec::new();
    for _ in 0..240 {
        audio.music_mut().request(BATTLE, Quantise::Bar);
        heard.extend(hear(&mut audio, FRAME));
    }
    let at = first(&heard, 0.4);
    assert!(heard[at..].iter().all(|&s| near(s, 0.4)));
    // One asked for while a change is on its way happens after it.
    let to_bar = audio.music().seconds_to(Quantise::Bar).unwrap();
    hear(&mut audio, ((to_bar - 0.1) * RATE as f32) as usize);
    let mut heard = Vec::new();
    audio.music_mut().request(CALM, Quantise::Bar);
    heard.extend(hear(&mut audio, FRAME));
    audio.music_mut().request(WON, Quantise::Bar);
    heard.extend(hear(&mut audio, 2 * BAR));
    assert_eq!(first(&heard, 0.3), first(&heard, 0.1) + BAR);
}

#[test]
fn a_stinger_plays_on_the_beat_and_ducks_the_layers() {
    let mut audio = engine();
    audio.music_mut().request(BATTLE, Quantise::Bar);
    let mut heard = hear(&mut audio, 30_000);
    let start = first(&heard, 0.4);
    assert!(audio.music_mut().stinger(CLEAR));
    heard.extend(hear(&mut audio, 3 * BEAT));
    let beat = start + 2 * BEAT;
    assert!(near(heard[beat - 1], 0.4));
    assert!(near(heard[beat], 0.45), "the stinger is on the beat");
    // The duck follows within a game frame: 20 dB down, then back up by the end.
    assert!(near(heard[beat + 2 * FRAME], 0.04 + 0.05));
    assert!(near(heard[beat + BEAT + 2 * FRAME], 0.4));
    // With no music it plays at once.
    let mut audio = engine();
    audio.music_mut().stinger(CLEAR);
    assert!(first(&hear(&mut audio, 4_000), 0.05) < RATE / 50);
    // Only so many wait.
    let accepted = (0..20).filter(|_| audio.music_mut().stinger(CLEAR)).count();
    assert_eq!(accepted, MAX_WAITING_STINGERS);
}

#[test]
fn a_transition_plays_its_segment_and_fades() {
    let mut set = set();
    set.transitions = vec![
        MusicTransition {
            from: None,
            to: None,
            via: None,
            fade_out_ms: 0,
            fade_in_ms: 0,
        },
        MusicTransition {
            from: Some("calm".into()),
            to: Some("battle".into()),
            via: Some("won".into()),
            fade_out_ms: 100,
            fade_in_ms: 100,
        },
    ];
    let mut audio = engine();
    audio.load_music(&set).unwrap();
    audio.music_mut().request(CALM, Quantise::Bar);
    let mut heard = hear(&mut audio, 10_000);
    let start = first(&heard, 0.1);
    audio.music_mut().request(BATTLE, Quantise::Bar);
    heard.extend(hear(&mut audio, 3 * BAR));
    let line = start + BAR;
    assert!(near(heard[line], 0.1));
    assert!(near(heard[line + 2_400], 0.05 + 0.15), "half way across");
    assert!(near(heard[line + 4_800], 0.3));
    assert_eq!(first(&heard[line..], 0.4), BAR, "then the state itself");
}

#[test]
fn stop_falls_silent_on_the_line() {
    let mut audio = engine();
    audio.music_mut().request(BATTLE, Quantise::Bar);
    let mut heard = hear(&mut audio, 10_000);
    let start = first(&heard, 0.4);
    audio.music_mut().stop(Quantise::Bar, 100);
    assert_eq!(audio.music().pending(), Some(None));
    heard.extend(hear(&mut audio, 2 * BAR));
    assert!(near(heard[start + BAR], 0.4));
    assert!(near(heard[start + BAR + 2_400], 0.2));
    assert!(heard[start + BAR + 4_801..].iter().all(|&s| s == 0.0));
    assert_eq!(audio.music().state(), None);
    assert_eq!(audio.stats().instances, 0, "its voices are gone");
}

#[test]
fn a_tail_rings_over_what_follows() {
    let mut set = set();
    set.segments[2].bars = 1;
    let mut audio = engine();
    // A bar of 0.3 and then a beat of tail at 0.05.
    let mut won = vec![0.3; BAR];
    won.extend(vec![0.05; BEAT]);
    audio.load_media("won", &won, 1, RATE as u32).unwrap();
    audio.load_music(&set).unwrap();
    audio.music_mut().request(WON, Quantise::Bar);
    let heard = hear(&mut audio, 3 * BAR);
    let start = first(&heard, 0.3);
    assert!(near(heard[start + BAR + 10], 0.15));
    assert!(near(heard[start + BAR + BEAT + 10], 0.1));
}

/// A game that hitches, or updates once a second, keeps the beat.
#[test]
fn slow_and_uneven_updates_keep_the_beat() {
    let mut audio = engine();
    audio.music_mut().request(CALM, Quantise::Bar);
    let mut heard: Vec<f32> = Vec::new();
    let mut mix = |audio: &mut AudioEngine, n: usize| {
        heard.extend(audio.mix(n).chunks(2).map(|f| f[0]));
    };
    mix(&mut audio, 48_000);
    audio.music_mut().request(BATTLE, Quantise::Bar);
    for n in [48_000, 48_000, 48_000, 48_000] {
        mix(&mut audio, n);
    }
    let start = first(&heard, 0.1);
    assert_eq!((first(&heard, 0.4) - start) % BAR, 0);

    // Three bars pass in one update: the music picks up where it would be.
    let mut audio = engine();
    audio.music_mut().request(CALM, Quantise::Bar);
    let begun = hear(&mut audio, FRAME);
    let start = first(&begun, 0.1);
    audio.mix(3 * BAR);
    hear(&mut audio, FRAME);
    let at = audio.music().position().unwrap();
    assert_eq!((at.bar, at.beat), (1, 0));
    let bar_in = audio.music().seconds_to(Quantise::Bar).unwrap();
    // `position` is of the last update, a frame before what has been mixed.
    let since = 3 * BAR + FRAME - start;
    let expected = (BAR - since % BAR) as f32 / RATE as f32;
    assert!((bar_in - expected).abs() < 1e-3, "{bar_in} {expected}");
}

/// Layers stay together to the sample whatever happens to their voices: streamed or resident,
/// opened late, starved for slots, and through loops and hitches.
#[test]
fn layers_stay_in_phase() {
    // A layer and its opposite cancel only when they are in step to the sample.
    let wave: Vec<f32> = (0..2 * BAR)
        .map(|i| 0.3 * (i as f32 * 0.013).sin() + 0.1 * (i as f32 * 0.31).sin())
        .collect();
    let opposite: Vec<f32> = wave.iter().map(|s| -s).collect();
    let text = r#"(version: 1, name: "phase",
        segments: [(name: "s", tempo: (bpm: 120.0), layers: [(media: "a"), (media: "b")])],
        states: [(name: "s", segments: ["s"])])"#;
    let run = |streamed: bool, jobs: bool| {
        let config = AudioConfig {
            max_real_voices: 8,
            ..AudioConfig::default()
        };
        let (mut audio, mut renderer) = AudioEngine::with_renderer(config).unwrap();
        if jobs {
            audio.set_job_system(Some(std::sync::Arc::new(euc_kernel::JobSystem::with_mode(
                0,
                euc_kernel::JobMode::Deterministic {
                    single_thread: true,
                },
            ))));
        }
        for (name, samples) in [("a", &wave), ("b", &opposite)] {
            let bytes = encode_media(MediaCodec::Pcm16, samples, 1, RATE as u32).unwrap();
            // One resident, one streamed.
            if streamed && name == "b" {
                audio.load_media_streamed(name, bytes, 0).unwrap();
            } else {
                audio.load_media_encoded(name, bytes, 0).unwrap();
            }
        }
        audio.load_media("noise", &[0.0; 4_800], 1, 48_000).unwrap();
        audio
            .load_music(&MusicSet::from_ron(text).unwrap())
            .unwrap();
        audio
            .music_mut()
            .request(MusicStateId::from_name("s"), Quantise::Bar);
        let master = audio.master();
        let noise = audio.media_named("noise").unwrap();
        let mut out = vec![0.0f32; 256 * 2];
        let mut loudest = 0.0f32;
        for i in 0..(6 * 2 * BAR / 256) {
            // The game stalls for up to 0.3 s now and then, longer than nothing planned covers.
            let stalled = i % 700 > 640;
            if !stalled {
                if i % 3 == 0 {
                    audio.play_media(noise, master, 1.0, false).unwrap();
                }
                audio.update();
            }
            renderer.process(&mut out);
            loudest = out.iter().fold(loudest, |m, s| m.max(s.abs()));
        }
        assert_eq!(audio.stats().stream_underruns, 0);
        assert!(audio.music().state().is_some());
        loudest
    };
    for (streamed, jobs) in [(false, false), (true, false), (true, true)] {
        let loudest = run(streamed, jobs);
        assert!(
            loudest < 1e-3,
            "out of step: {loudest} ({streamed}, {jobs})"
        );
    }
}

/// A stream that runs dry skips what it missed, so it comes back in time.
#[test]
fn a_starved_music_stream_comes_back_in_time() {
    let ramp: Vec<f32> = (0..4 * RATE)
        .map(|i| i as f32 / (8 * RATE) as f32)
        .collect();
    let bytes = encode_media(MediaCodec::Pcm16, &ramp, 1, RATE as u32).unwrap();
    let (mut audio, mut renderer): (AudioEngine, AudioRenderer) =
        AudioEngine::with_renderer(AudioConfig::default()).unwrap();
    audio.load_media_streamed("ramp", bytes, 0).unwrap();
    let text = r#"(version: 1, name: "ramp",
        segments: [(name: "s", tempo: (bpm: 60.0), layers: [(media: "ramp")])],
        states: [(name: "s", segments: ["s"])])"#;
    audio
        .load_music(&MusicSet::from_ron(text).unwrap())
        .unwrap();
    audio
        .music_mut()
        .request(MusicStateId::from_name("s"), Quantise::Bar);
    let mut heard: Vec<f32> = Vec::new();
    let mut out = vec![0.0f32; 256 * 2];
    for i in 0..(3 * RATE / 256) {
        // The game stops for a second: twice what the stream's ring holds.
        let t = i * 256;
        if !(RATE..2 * RATE).contains(&t) {
            audio.update();
        }
        renderer.process(&mut out);
        heard.extend(out.chunks(2).map(|f| f[0]));
    }
    assert!(audio.stats().stream_underruns > 0, "the test starves it");
    let start = heard.iter().position(|&s| s > 0.0).unwrap() - 1;
    for t in [RATE / 2, 5 * RATE / 2] {
        let expected = ramp[t];
        assert!((heard[start + t] - expected).abs() < 1e-3, "at {t}");
    }
}

#[test]
fn tempo_maps_change_bars_and_beats() {
    let grid = Grid::new(&TempoMap {
        bpm: 120.0,
        beats_per_bar: 4,
        changes: vec![
            TempoChange {
                bar: 2,
                bpm: 60.0,
                beats_per_bar: 3,
            },
            TempoChange {
                bar: 3,
                bpm: 240.0,
                beats_per_bar: 4,
            },
        ],
    });
    assert_eq!(grid.bar_at(2), 4.0);
    assert_eq!(grid.bar_at(3), 7.0);
    assert_eq!(grid.bar_at(5), 9.0);
    assert_eq!(grid.around(3.9, true), (2.0, 4.0));
    assert_eq!(grid.around(4.0, true), (4.0, 7.0));
    assert_eq!(grid.around(5.5, false), (5.0, 6.0));
    assert_eq!(grid.around(6.9, false), (6.0, 7.0));
    assert_eq!(grid.around(7.3, false), (7.25, 7.5));
    let at = grid.position(6.5);
    assert_eq!((at.bar, at.beat, at.beats_per_bar), (2, 2, 3));
    assert!((at.phase - 0.5).abs() < 1e-4);
}

#[test]
fn sets_round_trip_and_bad_ones_are_refused() {
    let good = set();
    let text = good.to_ron().unwrap();
    assert_eq!(MusicSet::from_ron(&text).unwrap(), good);
    assert_eq!(good.media().len(), 5);
    type Spoil = fn(&mut MusicSet);
    let bad: [(&str, Spoil); 14] = [
        ("newer", |s| s.version = 9),
        ("two segments", |s| s.segments[1].name = "calm".into()),
        ("two states", |s| s.states[1].name = "calm".into()),
        ("no segments", |s| s.states[0].segments.clear()),
        ("no segment named", |s| s.states[0].segments[0] = "x".into()),
        ("to loop from", |s| s.states[0].end = MusicEnd::LoopFrom(1)),
        ("no state named", |s| {
            s.states[0].end = MusicEnd::Then("x".into())
        }),
        ("no state x", |s| s.transitions[0].to = Some("x".into())),
        ("no segment x", |s| s.transitions[0].via = Some("x".into())),
        ("tempo", |s| s.segments[0].tempo.bpm = 0.0),
        ("later bars", |s| {
            s.segments[0].tempo.changes = vec![TempoChange {
                bar: 0,
                bpm: 90.0,
                beats_per_bar: 4,
            }]
        }),
        ("no layers", |s| s.segments[0].layers.clear()),
        ("sorted", |s| {
            s.segments[0].layers[0].level = vec![[0.5, 0.0], [0.1, 1.0]]
        }),
        ("duck", |s| s.stingers[0].duck_db = -1.0),
    ];
    for (words, spoil) in bad {
        let mut set = good.clone();
        spoil(&mut set);
        let err = set.validate().unwrap_err().to_string();
        assert!(err.contains(words), "{words}: {err}");
    }
    let mut audio = AudioEngine::new(AudioConfig::default()).unwrap();
    let err = audio.load_music(&good).unwrap_err().to_string();
    assert!(err.contains("no media named base"), "{err}");
    assert!(!audio.music_mut().request(CALM, Quantise::Bar));
}

#[test]
fn loading_other_music_stops_the_first() {
    let mut audio = engine();
    audio.music_mut().request(BATTLE, Quantise::Bar);
    hear(&mut audio, 10_000);
    audio.load_music(&set()).unwrap();
    assert_eq!(audio.music().state(), None);
    let heard = hear(&mut audio, 10_000);
    assert_eq!(heard[9_999], 0.0);
    // The player's music volume covers it all, and the new set plays.
    audio.music_mut().request(CALM, Quantise::Bar);
    let mut mix = audio.mix_settings().clone();
    mix.bus_db[1] = -20.0;
    audio.set_mix_settings(mix);
    assert!(near(hear(&mut audio, 10_000)[9_999], 0.01));
}

/// With updates closer together than the audio thread's margin, a fade that each new intensity put
/// off would never begin.
#[test]
fn a_moving_intensity_is_heard_as_it_moves() {
    for (layer_changes, buffer_frames) in [
        (Quantise::Immediate, 256),
        (Quantise::Immediate, 1024),
        (Quantise::Beat, 1024),
    ] {
        let mut set = set();
        set.segments[0].layer_changes = layer_changes;
        set.segments[0].layers[1].level = vec![[0.0, 0.0], [1.0, 1.0]];
        let mut audio = AudioEngine::new(AudioConfig {
            buffer_frames,
            ..AudioConfig::default()
        })
        .unwrap();
        load_levels(&mut audio);
        audio.load_music(&set).unwrap();
        audio.music_mut().request(CALM, Quantise::Bar);
        audio.music_mut().set_intensity_over(1.0, 3.0);
        let mut last = 0.0;
        for _ in 0..(3 * RATE - 4_800) / 400 {
            last = audio.mix(400)[0];
        }
        assert!(last > 0.2, "{layer_changes:?} {buffer_frames}: {last}");
    }
}

#[test]
fn a_request_replaces_a_state_s_own_ending() {
    for quantise in [Quantise::Bar, Quantise::Beat, Quantise::Immediate] {
        let mut audio = engine();
        let lost = MusicStateId::from_name("lost");
        audio.music_mut().request(lost, Quantise::Bar);
        let asked = BAR - 20_000;
        let mut heard = hear(&mut audio, asked);
        let start = first(&heard, 0.3);
        assert_eq!(audio.music().pending(), None);
        audio.music_mut().request(BATTLE, quantise);
        heard.extend(hear(&mut audio, 2 * BAR));
        let at = first(&heard, 0.4);
        if quantise == Quantise::Immediate {
            assert!(at - asked < RATE / 50, "{at}");
        } else {
            assert_eq!(at, start + BAR, "{quantise:?}");
        }
        assert_eq!(audio.music().state(), Some(BATTLE));
    }
}

#[test]
fn a_short_stinger_ducks_too() {
    for frames in [6_000, 12_000, 24_000] {
        let mut set = set();
        set.stingers[0].quantise = Quantise::Immediate;
        set.stingers[0].duck_attack_ms = 50;
        set.stingers[0].duck_release_ms = 500;
        let mut audio = engine();
        // Silent, so only the layer is heard.
        audio
            .load_media("clear", &vec![0.0; frames], 1, RATE as u32)
            .unwrap();
        audio.load_music(&set).unwrap();
        audio.music_mut().request(BATTLE, Quantise::Bar);
        hear(&mut audio, 10_000);
        audio.music_mut().stinger(CLEAR);
        let heard = hear(&mut audio, frames + 30_000);
        let least = heard.iter().copied().fold(1.0, f32::min);
        assert!(least < 0.06, "{frames} frames: down only to {least}");
        assert!(near(heard[frames + 29_999], 0.4), "and back");
    }
}

/// Unloading while a stinger ducks the layers fades them from where they are, never up.
#[test]
fn unloading_under_a_duck_is_quiet() {
    let mut audio = engine();
    audio.music_mut().request(BATTLE, Quantise::Bar);
    hear(&mut audio, 10_000);
    audio.music_mut().stinger(CLEAR);
    hear(&mut audio, BEAT);
    assert!(audio.mix(1)[0] < 0.1);
    audio.unload_music();
    assert!(hear(&mut audio, 10_000).iter().all(|&s| s < 0.1));
}

#[test]
fn streams_opened_ahead_keep_the_lead_figure_honest() {
    let mut audio = AudioEngine::new(AudioConfig::default()).unwrap();
    load_levels(&mut audio);
    for name in ["base", "drums", "battle"] {
        let bytes = encode_media(MediaCodec::ImaAdpcm, &vec![0.1; BAR], 1, RATE as u32).unwrap();
        audio.load_media_streamed(name, bytes, 0).unwrap();
    }
    let mut set = set();
    set.segments[0].bars = 1;
    let third = MusicLayer {
        media: "battle".into(),
        ..set.segments[0].layers[0].clone()
    };
    set.segments[0].layers.push(third);
    audio.load_music(&set).unwrap();
    audio.music_mut().request(CALM, Quantise::Bar);
    hear(&mut audio, 3 * BAR);
    let stats = audio.stats();
    assert_eq!(stats.stream_underruns, 0);
    let lead = stats.stream_min_lead_ms.unwrap();
    assert!(lead > 200.0, "{lead} ms");
}
