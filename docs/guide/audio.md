# Audio

The client opens the audio engine for you: `client.audio` is `Some(Audio)` with
`audio.engine: euc_audio::AudioEngine`, or `None` when sound could not start. With `--silent`, in
tests and on a machine with no device it plays headless. The client applies the player's volume
settings, mutes on focus loss as they say, and in a browser starts the output on the player's
first key, click or touch. It opens whatever speakers the device has, moves to the next device when
one is unplugged, waits for one when it starts with none, and keeps music playing through slow frames (not in a browser). A game that owns an
`AudioEngine` itself calls `update` every frame, or nothing is heard. A sound starts at its first sample at the end of the frame that asked for it, however slow that frame is, unless too many louder sounds are playing. Do not open a device or an `AudioContext` yourself.

| Need | Use |
|---|---|
| Sound effects made in code at start, no files | `euc_audio_chip::load_effect(&mut engine, name, frames, |chip, frame| ..)`: write the chip's registers each 1/60 s frame |
| Chip-tune music in code, looping | `euc_audio_chip::ChipSong` and `load_song` |
| Play a sound once | `engine.play_media(id, engine.master(), volume, looping)` |
| Louder, panned, pitched | `engine.play_media_with(id, bus, PlayOptions { .. })` |
| Sounds from files, placed in the world, with variation | A `SoundBank` (`sounds/bank.ron` in `content/`) loaded with `Audio::load_bank(&client.content, path)` (on `client.audio`); post its events on an emitter; `ListenerPose::overhead` for a top-down or isometric listener |
| A sound that changes with a value: an engine by its speed, wind by its strength | `ContainerNode::Blend` in the event: loops, each at its place on a parameter; `follow_pitch` pitches them too. `engine.set_param` as it changes |
| Engines, tyres, skids and horns of vehicles | `euc_gameplay::VehicleSounds` ([Driving](driving.md#how-it-sounds)) |
| Music that follows the game: states, layers by intensity, changes on the beat or bar, stingers | `Audio::load_music` with a `MusicSet`, then `engine.music_mut()`: `request`, `set_intensity`, `stinger` ([below](#music-that-follows-the-game)) |
| Crossfade music by hand | `engine.stop(instance, fade_ms)` and a second `play_media` |
| An echo that music and sounds share (delay, feedback, a low-pass in the loop) | `AudioEngine::set_bus_echo` with an `Echo` on a bus; play everything that shares it on that bus or buses under it (`add_named_bus` under `music` keeps the music volume) |
| Softer chip music: a sine whistle with glide and vibrato, a saw through a resonant low-pass, a triangle bass, a woodblock | `ChipEvent::Voice(Some(SoftVoice::..))` on a track (song version 2; version 1 still loads), then notes as on a pulse channel; `ChipSynth::set_soft_voice` for effects made in code |
| Sound that stops while a browser tab is hidden | Nothing: the client pauses sound and holds its clock (`ClientDesc::pause_when_hidden`, on by default) |
| Long sounds in a 2D game without Opus | Set `snd.cook_opus: false`; long sounds cook to IMA ADPCM ([games.md](../games.md#2d-games)) |
| Sounds and music from FLAC, Ogg or MP3 files | Put them in `content/` and name them by path, as you do a WAV. `eucalyptus-cook` turns them into the engine's own sound. To play them loose while developing, add `euc_asset_pipeline` with `features = ["sounds"]` to a development-only feature of your game; do not ship that build. Prefer FLAC or WAV: an Ogg or MP3 cooked to Opus is compressed twice |
| Samples you already have in memory | `engine.load_media(name, samples, channels, rate)` |
| Sound made as the game plays: a synth, voices, a stream | `engine.load_live_sound(name, channels, rate, room_ms)` gives a `LiveSound`; `push` samples from any one thread, keep `queued()` above a few frames, `close()` at the end. It is silent when it runs dry |
| A file format the engine does not read | Write a `SoundSource` (give samples, seek) and `engine.load_sound_source(name, format, open)`; it decodes off the audio thread, on a job or on a thread the engine keeps for this. The cook reads `.wav`, `.flac`, `.ogg` (Vorbis) and `.mp3` |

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

## Music that follows the game

Write the music as a set, `music/music.ron` in `content/`, with its sounds (WAV, FLAC, Ogg or MP3) beside it.
A **state** is a situation in your game. It plays **segments** in order, and a segment is a number
of bars made of **layers** that play together. `level` says how loud a layer is as the intensity
goes from 0 to 1.

```ron
(
    version: 1,
    name: "my game",
    segments: [
        (name: "calm", tempo: (bpm: 96.0), bars: 8, layers: [(media: "calm")]),
        (name: "fight", tempo: (bpm: 128.0), bars: 8, layers: [
            (media: "fight_bass"),
            (media: "fight_drums", level: [(0.2, 0.0), (0.4, 1.0)]),
            (media: "fight_lead", level: [(0.7, 0.0), (0.9, 1.0)], fade_in_ms: 300),
        ]),
        (name: "fill", tempo: (bpm: 128.0), bars: 1, layers: [(media: "fill")]),
    ],
    states: [
        (name: "calm", segments: ["calm"]),
        (name: "fight", segments: ["fight"]),
    ],
    // With no transition that matches, the old music fades over 100 ms from the line.
    transitions: [(from: Some("calm"), to: Some("fight"), via: Some("fill"))],
    stingers: [(name: "clear", media: "clear", quantise: Beat, duck_db: 6.0)],
)
```

```rust
const FIGHT: MusicStateId = MusicStateId::from_name("fight");

// At start. The music plays once a state is asked for.
audio.load_music(&client.content, "music/music.ron")?;

// Any time after. Asking again for a looping state that plays does nothing, so ask every frame.
let music = audio.engine.music_mut();
music.request(FIGHT, Quantise::Bar);
music.set_intensity(enemies as f32 / 40.0);
music.stinger(StingerId::from_name("clear")); // once, when it happens
```

- **Make layers of one segment the same length and tempo.** They start together and stay in step to
  the sample. Anything past the last bar, such as a reverb's tail, rings over what follows.
- **Build up to something you can see coming.** `set_intensity_over(1.0, 20.0)` rises over a 20 s
  break, and `request_in(FIGHT, 20.0, Quantise::Bar)` changes on the bar line nearest its end. To
  land exactly, start the round once `music.seconds_to(Quantise::Bar)` is less than a frame
  (it then counts down to the next bar).
- **An intro:** `end: LoopFrom(1)` plays the first segment once and loops the rest. A piece that
  plays once is a state with `end: Then("calm")` or `end: Stop`: ask for it once, not every frame,
  or it plays again.
- **Move things with the beat:** `music.position()` gives the bar, the beat and how far through it.
- **Songs made in code work too:** load each layer under its name (`euc_audio_chip::load_song`,
  `load_media`) and call `engine.load_music(&set)` yourself.
- **Up to 16 layers of long sounds.** Cooked music streams, and a segment and the one after it
  overlap for a moment, so each layer needs two of `snd.max_streams` (32).
- An echo or a volume for all the music goes on the bus `music`. The layers have `music.score` to
  themselves, whose volume the engine moves when a stinger ducks them, and stingers
  `music.stinger`.
