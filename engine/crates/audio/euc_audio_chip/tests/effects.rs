//! Sound effects made in code on the chip (AUD-13): rendered frame by frame, loaded as media
//! and played with a pan and a pitch.

use euc_audio::{AudioConfig, AudioEngine, PlayOptions};
use euc_audio_chip::{load_effect, ChipChannel, ChipSynth, CHIP_CLOCK_HZ, FRAME_CLOCKS};

/// A rising sweep: a pulse note triggered on frame 0 whose pitch climbs every frame.
fn sweep(chip: &mut ChipSynth, frame: u32) {
    if frame == 0 {
        chip.set_duty(ChipChannel::Pulse1, 2);
        chip.set_envelope(ChipChannel::Pulse1, 0xf0);
        chip.trigger(ChipChannel::Pulse1, 1200);
    } else {
        chip.set_frequency(ChipChannel::Pulse1, 1200 + frame as u16 * 20);
    }
}

fn crossings(samples: &[f32]) -> usize {
    let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
    left.windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count()
}

fn level(out: &[f32], channel: usize) -> f32 {
    out.chunks(2).map(|f| f[channel].abs()).sum::<f32>() / (out.len() / 2) as f32
}

#[test]
fn an_effect_writes_its_registers_once_a_frame() {
    let mut frames = Vec::new();
    let out = ChipSynth::new(48_000).render_frames(30, |chip, f| {
        frames.push(f);
        sweep(chip, f);
    });
    assert_eq!(frames, (0..30).collect::<Vec<_>>());
    // Thirty frames of 70,224 clocks at 48 kHz, rounded up to whole samples.
    let want = (30 * u64::from(FRAME_CLOCKS) * 48_000).div_ceil(u64::from(CHIP_CLOCK_HZ));
    assert_eq!(out.len() as u64, want * 2);
    // The same effect renders the same samples.
    assert_eq!(out, ChipSynth::new(48_000).render_frames(30, sweep));
    // The pitch climbs: more zero crossings at the end than at the start.
    let third = out.len() / 3 / 2 * 2;
    let (start, end) = (&out[..third], &out[out.len() - third..]);
    assert!(
        crossings(end) > crossings(start) + 10,
        "{} {}",
        crossings(start),
        crossings(end)
    );
    assert!(ChipSynth::new(48_000).render_frames(0, sweep).is_empty());
}

#[test]
fn a_chip_effect_plays_panned_and_pitched() {
    let mut audio = AudioEngine::new(AudioConfig::default()).unwrap();
    let id = load_effect(&mut audio, "zap", 20, sweep).unwrap();
    assert_eq!(audio.media_named("zap"), Some(id));
    let master = audio.master();

    let centred = audio.play_media(id, master, 1.0, false).unwrap();
    audio.mix(256);
    let out = audio.mix(1024);
    let (l, r) = (level(&out, 0), level(&out, 1));
    assert!(l > 0.01 && (l - r).abs() < 1e-4, "{l} {r}");
    audio.stop(centred, 0);
    audio.mix(256);

    let left = audio
        .play_media_with(
            id,
            master,
            &PlayOptions {
                pan: -1.0,
                ..PlayOptions::default()
            },
        )
        .unwrap();
    audio.mix(256);
    let out = audio.mix(1024);
    assert!(level(&out, 0) > 0.01 && level(&out, 1) < 1e-4);
    audio.stop(left, 0);
    audio.mix(256);

    // An octave up, the effect ends in about half its length.
    let len =
        audio.config().sample_rate as usize * 20 * FRAME_CLOCKS as usize / CHIP_CLOCK_HZ as usize;
    audio
        .play_media_with(
            id,
            master,
            &PlayOptions {
                pitch: 2.0,
                ..PlayOptions::default()
            },
        )
        .unwrap();
    audio.mix(256);
    assert!(level(&audio.mix(1024), 0) > 0.01);
    audio.mix(len / 2);
    assert!(level(&audio.mix(1024), 0) < 1e-4);
    // A bad pan or pitch plays centred at the normal rate rather than failing.
    let odd = PlayOptions {
        pan: f32::NAN,
        pitch: f32::INFINITY,
        ..PlayOptions::default()
    };
    assert!(audio.play_media_with(id, master, &odd).is_ok());
}
