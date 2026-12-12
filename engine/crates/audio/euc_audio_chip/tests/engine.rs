//! A chip song through the mixer: rendered, loaded as looping media and played past its loop.

use euc_audio::{AudioConfig, AudioEngine, Echo};
use euc_audio_chip::{load_song, ChipChannel, ChipEvent, ChipSong, ChipTrack};

fn headless() -> AudioEngine {
    AudioEngine::new(AudioConfig::default()).unwrap()
}

/// One short note on the first pulse channel, looping when `looping`.
fn beep(looping: bool) -> ChipSong {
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
    ];
    song.events.push(if looping {
        ChipEvent::Loop {
            count: 0,
            target: 2,
        }
    } else {
        ChipEvent::Ret
    });
    song.tracks = vec![ChipTrack {
        channel: ChipChannel::Pulse1,
        start: 0,
        tempo: None,
    }];
    song
}

#[test]
fn a_chip_song_loads_as_looping_media() {
    let song = beep(true);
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

/// A game's music and sounds share one space (AUD-24): the song plays on a bus that carries an
/// echo, here a bus of its own under the standard `music` bus, so the player's music volume
/// still applies. After the note ends, the echo is still sounding.
#[test]
fn chip_music_plays_through_an_echo_bus() {
    let tail = |echo: Option<Echo>| {
        let mut audio = headless();
        let music = audio.bus_named("music").unwrap();
        let space = audio.add_named_bus("space", Some(music), 0.0).unwrap();
        audio.set_bus_echo(space, echo).unwrap();
        let (id, loops) = load_song(&mut audio, "beep", &beep(false)).unwrap();
        assert!(!loops);
        audio.play_media(id, space, 1.0, false).unwrap();
        // The note lasts 0.1 s; listen from 0.2 s to 0.3 s.
        audio.mix(9_600);
        audio.mix(4_800).iter().map(|s| s * s).sum::<f32>()
    };
    let dry = tail(None);
    let wet = tail(Some(Echo {
        delay_s: 0.2,
        feedback: 0.35,
        lowpass_hz: 2_200.0,
        wet: 0.5,
    }));
    assert!(dry < 1e-3, "{dry}");
    assert!(wet > 0.1, "{wet}");
}
