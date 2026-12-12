//! `euc_audio_chip`: a Game Boy-style sound chip ([`ChipSynth`]) and the chip-tune songs it plays
//! ([`ChipSong`]), kept out of the core mixer.
//!
//! [`render_song`] plays a song into PCM with its loop point, and [`load_song`] loads it into an
//! [`AudioEngine`] as looping media the mixer plays like any other. Sound effects made in code
//! render frame by frame with [`ChipSynth::render_frames`] and load with [`load_effect`].
//!
//! A channel can play a [`SoftVoice`] in place of its chip sound (a sine, a saw through a
//! resonant low-pass, a triangle, a woodblock; [`ChipEvent::Voice`]). For an echo that the
//! music shares with the game's sounds, play the loaded song with `play_media` on a bus that has
//! one (`AudioEngine::set_bus_echo`).

#![forbid(unsafe_code)]

mod chip;
mod sequencer;
mod soft;

use euc_audio::{AudioEngine, AudioError, MediaId};

pub use chip::{lfsr_step, pulse_hz, ChipChannel, ChipSynth, CHIP_CLOCK_HZ};
pub use sequencer::{
    note_frequency, render_song, ChipEvent, ChipPlayer, ChipSong, ChipSongError, ChipTrack,
    RenderedSong, CHIP_SONG_VERSION, FRAME_CLOCKS, NOTE_TABLE, TEMPO_ONE_FRAME,
};
pub use soft::SoftVoice;

/// Renders `song` at the engine's sample rate and loads it under `name`, looping at its loop
/// point when it has one. Returns the media and whether it loops.
pub fn load_song(
    engine: &mut AudioEngine,
    name: &str,
    song: &ChipSong,
) -> Result<(MediaId, bool), AudioError> {
    let rendered = render_song(song, engine.config().sample_rate)
        .map_err(|e| AudioError::Config(e.to_string()))?;
    load_rendered(engine, name, &rendered)
}

/// Renders a sound effect made in code on a fresh chip at the engine's sample rate (see
/// [`ChipSynth::render_frames`]) and loads it as stereo media under `name` (AUD-13), so it can
/// be played with `play_media_with` (a pan and a pitch) or named by a bank event (variation,
/// limits, and a place on an emitter).
pub fn load_effect(
    engine: &mut AudioEngine,
    name: &str,
    frames: u32,
    f: impl FnMut(&mut ChipSynth, u32),
) -> Result<MediaId, AudioError> {
    let rate = engine.config().sample_rate;
    let samples = ChipSynth::new(rate).render_frames(frames, f);
    engine.load_media(name, &samples, 2, rate)
}

/// Loads a song rendered elsewhere (such as on a worker thread) under `name`. Returns the media
/// and whether it loops.
pub fn load_rendered(
    engine: &mut AudioEngine,
    name: &str,
    song: &RenderedSong,
) -> Result<(MediaId, bool), AudioError> {
    let id = engine.load_media_looped(
        name,
        &song.samples,
        2,
        song.sample_rate,
        song.loop_start.unwrap_or(0),
    )?;
    Ok((id, song.loop_start.is_some()))
}
