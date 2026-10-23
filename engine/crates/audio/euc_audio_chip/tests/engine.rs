//! A chip song through the mixer: rendered, loaded as looping media and played past its loop.

use euc_audio::{AudioConfig, AudioEngine};
use euc_audio_chip::{load_song, ChipChannel, ChipEvent, ChipSong, ChipTrack};

fn headless() -> AudioEngine {
    AudioEngine::new(AudioConfig::default()).unwrap()
}

#[test]
fn a_chip_song_loads_as_looping_media() {
    let mut song = ChipSong::new("beep");
    song.events = vec![
        ChipEvent::NoteType {
            speed: 1,
            volume: 15,
            fade: 0,
        },
        ChipEvent::Octave(4),
        ChipEvent::Note {
            pitch: 9,
            length: 6,
        },
        ChipEvent::Loop {
            count: 0,
            target: 2,
        },
    ];
    song.tracks = vec![ChipTrack {
        channel: ChipChannel::Pulse1,
        start: 0,
        tempo: None,
    }];
    let mut audio = headless();
    let (id, loops) = load_song(&mut audio, "beep", &song).unwrap();
    assert!(loops);
    audio.play_media(id, audio.master(), 1.0, true).unwrap();
    // Well past the 0.1 s loop body, it still plays.
    audio.mix(48_000);
    let late = audio.mix(4_800);
    let energy: f32 = late.iter().map(|s| s * s).sum();
    assert!(energy > 1.0, "{energy}");
}
