# Audio

The client opens the audio engine for you: `client.audio` is `Some(Audio)` with
`audio.engine: euc_audio::AudioEngine`, or `None` when sound could not start. With `--silent`, in
tests and on a machine with no device it plays headless. The client applies the player's volume
settings, mutes on focus loss as they say, and in a browser starts the output on the player's
first key, click or touch. Do not open a device or an `AudioContext` yourself.

| Need | Use |
|---|---|
| Sound effects made in code at start, no files | `euc_audio_chip::load_effect(&mut engine, name, frames, |chip, frame| ..)`: write the chip's registers each 1/60 s frame |
| Chip-tune music in code, looping | `euc_audio_chip::ChipSong` and `load_song` |
| Play a sound once | `engine.play_media(id, engine.master(), volume, looping)` |
| Louder, panned, pitched | `engine.play_media_with(id, bus, PlayOptions { .. })` |
| Sounds from files, placed in the world, with variation | A `SoundBank` (`sounds/bank.ron` in `content/`) loaded with `Audio::load_bank(&client.content, path)` (on `client.audio`); post its events on an emitter; `ListenerPose::overhead` for a top-down or isometric listener |
| Crossfade music | `engine.stop(instance, fade_ms)` and a second `play_media` |
| An echo that music and sounds share (delay, feedback, a low-pass in the loop) | `AudioEngine::set_bus_echo` with an `Echo` on a bus; play everything that shares it on that bus or buses under it (`add_named_bus` under `music` keeps the music volume) (round 2, at `review`) |
| Softer chip music: a sine whistle with glide and vibrato, a saw through a resonant low-pass, a triangle bass, a woodblock | `ChipEvent::Voice(Some(SoftVoice::..))` on a track (song version 2; version 1 still loads), then notes as on a pulse channel; `ChipSynth::set_soft_voice` for effects made in code (round 2, at `review`) |
| Sound that stops while a browser tab is hidden | Nothing: the client pauses sound and holds its clock (`ClientDesc::pause_when_hidden`, on by default) (round 2, at `review`) |
| Long sounds in a 2D game without Opus | Set `snd.cook_opus: false`; long sounds cook to IMA ADPCM ([games.md](../games.md#2d-games)) |

```rust
let chime = client.audio.as_mut().and_then(|audio| {
    euc_audio_chip::load_effect(&mut audio.engine, "chime", 18, |chip, frame| {
        if frame == 0 {
            chip.set_duty(ChipChannel::Pulse1, 2);
            chip.set_envelope(ChipChannel::Pulse1, 0xa3);
            chip.trigger(ChipChannel::Pulse1, 1750);
        }
    }).ok()
});
// Later, on an event:
if let (Some(audio), Some(id)) = (client.audio.as_mut(), chime) {
    let master = audio.engine.master();
    let _ = audio.engine.play_media(id, master, 0.6, false);
}
```
