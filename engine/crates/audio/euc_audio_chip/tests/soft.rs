//! Soft voices for chip songs (AUD-25): a sine, a saw through a resonant low-pass, a triangle
//! and a woodblock, played by the sequencer's notes, glides, vibrato and volume. Every song here
//! is written by the test.

use euc_audio_chip::{
    note_frequency, pulse_hz, render_song, ChipChannel, ChipEvent, ChipPlayer, ChipSong,
    ChipSongError, ChipTrack, SoftVoice, CHIP_SONG_VERSION,
};

const RATE: u32 = 48_000;

fn track(channel: ChipChannel) -> ChipTrack {
    ChipTrack {
        channel,
        start: 0,
        tempo: None,
    }
}

/// One track on `channel` with `voice`: the events in `body` after a full, held volume.
fn song(channel: ChipChannel, voice: SoftVoice, body: Vec<ChipEvent>) -> ChipSong {
    let mut s = ChipSong::new("soft");
    s.events = vec![
        ChipEvent::Voice(Some(voice)),
        ChipEvent::NoteType {
            speed: 1,
            volume: 15,
            fade: 0,
        },
        ChipEvent::Octave(4),
    ];
    s.events.extend(body);
    s.events.push(ChipEvent::Ret);
    s.tracks = vec![track(channel)];
    s
}

/// The left channel of `seconds` of the song.
fn render(song: &ChipSong, seconds: f32) -> Vec<f32> {
    let mut p = ChipPlayer::new(song.clone(), RATE);
    let mut out = vec![0.0; (seconds * RATE as f32) as usize * 2];
    p.render(&mut out);
    out.iter().step_by(2).copied().collect()
}

/// Pitch from zero crossings between two times, in hertz.
fn pitch(left: &[f32], from_s: f32, to_s: f32) -> f64 {
    let span = &left[(from_s * RATE as f32) as usize..(to_s * RATE as f32) as usize];
    let crossings = span
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    crossings as f64 / 2.0 / f64::from(to_s - from_s)
}

fn a4_note(length: u8) -> ChipEvent {
    ChipEvent::Note { pitch: 9, length }
}

#[test]
fn each_voice_has_its_pitch() {
    // A at octave 4: on a pulse or noise channel about 880 Hz, on the wave channel an octave
    // lower, as the chip's own channels play the same register.
    let register = note_frequency(9, 4);
    let high = pulse_hz(register);
    let cases = [
        (ChipChannel::Pulse1, SoftVoice::Sine, high, 0.02, 0.4),
        (
            ChipChannel::Pulse2,
            SoftVoice::SawLowpass {
                cutoff_hz: 1_200.0,
                resonance: 0.5,
            },
            high,
            0.02,
            0.4,
        ),
        (
            ChipChannel::Wave,
            SoftVoice::Triangle,
            high / 2.0,
            0.02,
            0.4,
        ),
        // The knock dies away: listen to its first 80 ms after the attack.
        (ChipChannel::Noise, SoftVoice::Woodblock, high, 0.005, 0.085),
    ];
    for (channel, voice, want, from, to) in cases {
        let s = song(channel, voice, vec![a4_note(40)]);
        let left = render(&s, 0.5);
        let got = pitch(&left, from, to);
        assert!(
            (got - want).abs() < 0.02 * want,
            "{voice:?} on {channel:?}: {got} Hz, want {want}"
        );
        let peak = left.iter().fold(0.0f32, |p, s| p.max(s.abs()));
        assert!(peak > 0.02 && peak < 0.5, "{voice:?}: peak {peak}");
    }
}

#[test]
fn the_woodblock_is_short_and_the_others_hold() {
    for (voice, holds) in [(SoftVoice::Sine, true), (SoftVoice::Woodblock, false)] {
        let s = song(ChipChannel::Pulse1, voice, vec![a4_note(40)]);
        let left = render(&s, 0.6);
        let late = &left[(0.4 * RATE as f32) as usize..(0.5 * RATE as f32) as usize];
        let energy: f32 = late.iter().map(|s| s * s).sum();
        assert_eq!(energy > 1.0, holds, "{voice:?}: {energy}");
    }
}

#[test]
fn glide_reaches_the_target() {
    // A sine sliding from A4 (880 Hz on a pulse channel) up to E5 over a 40-frame note.
    let s = song(
        ChipChannel::Pulse1,
        SoftVoice::Sine,
        vec![
            ChipEvent::PitchSlide {
                length: 8,
                octave: 5,
                pitch: 4,
            },
            a4_note(40),
            a4_note(20),
        ],
    );
    let left = render(&s, 1.0);
    let frame_s = 70_224.0 / 4_194_304.0;
    let start = pitch(&left, 0.01, 0.05);
    let target = pulse_hz(note_frequency(4, 5));
    assert!((start - 880.0).abs() < 30.0, "starts at {start}");
    // The slide arrives seven frames before the note ends and holds the target until then.
    let end = 40.0 * frame_s;
    let held = pitch(&left, end - 6.0 * frame_s, end - 0.005);
    assert!(
        (held - target).abs() < 0.03 * target,
        "held {held}, want {target}"
    );
    // Halfway, it is between the two.
    let mid = pitch(&left, 0.3, 0.33);
    assert!(
        mid > start + 50.0 && mid < held - 50.0,
        "{start} {mid} {held}"
    );
    // The next note starts back at A4 with no slide.
    let next = pitch(&left, end + 0.02, end + 0.2);
    assert!((next - 880.0).abs() < 30.0, "next note {next}");
}

#[test]
fn vibrato_and_volume_drive_a_soft_voice() {
    let steady = song(ChipChannel::Pulse1, SoftVoice::Triangle, vec![a4_note(60)]);
    let mut wobbly = steady.clone();
    wobbly.events.insert(
        1,
        ChipEvent::Vibrato {
            delay: 0,
            depth: 24,
            rate: 1,
        },
    );
    let a = render(&steady, 0.8);
    let b = render(&wobbly, 0.8);
    // The pitch wobbles: crossings over short windows spread out.
    let spread = |left: &[f32]| {
        let p: Vec<f64> = (0..10)
            .map(|k| {
                let from = 0.1 + 0.05 * k as f32;
                pitch(left, from, from + 0.025)
            })
            .collect();
        p.iter().cloned().fold(f64::MIN, f64::max) - p.iter().cloned().fold(f64::MAX, f64::min)
    };
    assert!(spread(&a) < 60.0, "steady {}", spread(&a));
    assert!(spread(&b) > 60.0, "wobbly {}", spread(&b));
    // A fading envelope falls; volume 8 is about half of 15.
    let level = |volume: u8, fade: i8| {
        let mut s = steady.clone();
        s.events[1] = ChipEvent::NoteType {
            speed: 1,
            volume,
            fade,
        };
        let left = render(&s, 0.8);
        let rms = |from: f32, to: f32| {
            let w = &left[(from * RATE as f32) as usize..(to * RATE as f32) as usize];
            (w.iter().map(|s| s * s).sum::<f32>() / w.len() as f32).sqrt()
        };
        (rms(0.05, 0.15), rms(0.6, 0.7))
    };
    let (full, _) = level(15, 0);
    let (half, _) = level(8, 0);
    assert!((half / full - 8.0 / 15.0).abs() < 0.05, "{half} / {full}");
    let (early, late) = level(15, 2);
    assert!(late < 0.5 * early, "a fade falls: {early} then {late}");
}

#[test]
fn a_track_goes_back_to_its_chip_sound() {
    let mut s = song(ChipChannel::Pulse1, SoftVoice::Sine, vec![a4_note(20)]);
    // After the sine note: the chip's pulse at 50% duty, which has much more of its third
    // harmonic than a sine.
    let ret = s.events.pop().unwrap();
    s.events.extend([
        ChipEvent::Voice(None),
        ChipEvent::Duty(2),
        ChipEvent::NoteType {
            speed: 1,
            volume: 15,
            fade: 0,
        },
        a4_note(20),
        ret,
    ]);
    let left = render(&s, 0.7);
    let frame_s = 70_224.0 / 4_194_304.0;
    let roughness = |from: f32, to: f32| {
        let w = &left[(from * RATE as f32) as usize..(to * RATE as f32) as usize];
        let e: f32 = w.iter().map(|s| s * s).sum();
        let d: f32 = w.windows(2).map(|p| (p[1] - p[0]).powi(2)).sum();
        d / e
    };
    let sine = roughness(0.05, 20.0 * frame_s - 0.02);
    let pulse = roughness(20.0 * frame_s + 0.05, 40.0 * frame_s - 0.02);
    assert!(pulse > 2.0 * sine, "sine {sine}, pulse {pulse}");
}

#[test]
fn every_version_up_to_the_current_one_loads() {
    assert_eq!(CHIP_SONG_VERSION, 2);
    let s = song(
        ChipChannel::Pulse2,
        SoftVoice::SawLowpass {
            cutoff_hz: 2_000.0,
            resonance: 0.6,
        },
        vec![a4_note(8)],
    );
    // Soft voices round-trip through RON.
    let text = s.to_ron().unwrap();
    assert_eq!(ChipSong::from_ron(&text).unwrap(), s);
    assert!(render_song(&s, RATE)
        .unwrap()
        .samples
        .iter()
        .any(|x| x.abs() > 0.01));
    // A version 1 song cannot hold a soft voice; versions 0 and past the current one are refused.
    let mut old = s.clone();
    old.version = 1;
    assert!(matches!(old.validate(), Err(ChipSongError::Invalid { .. })));
    for version in [0, CHIP_SONG_VERSION + 1] {
        let mut bad = s.clone();
        bad.version = version;
        assert_eq!(bad.validate(), Err(ChipSongError::Version(version)));
    }
    let mut nan = s;
    nan.events[0] = ChipEvent::Voice(Some(SoftVoice::SawLowpass {
        cutoff_hz: f32::NAN,
        resonance: 0.5,
    }));
    assert!(matches!(nan.validate(), Err(ChipSongError::Invalid { .. })));
}
