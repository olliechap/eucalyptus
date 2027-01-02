# Audio engine (`euc_audio`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Drafted by | Claude Opus 5.5 (high) |
| Last updated | 2026-10-19 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | audio |
| Layer | L2 Engine services (`euc_audio`); `euc_audio_world` adapter sub-crate at L3 |
| Crate(s) | `euc_audio` (mixer, voices, DSP, spatialisation, events, music; `cook` module behind `tools` for encoders, bank builder, acoustic bake), `euc_audio_chip` (L2: the Game Boy-style chip synth and song sequencer, loading songs into `euc_audio` as media), `euc_audio_codec` (L0, shared: the `EAM1` media container and its codecs, PCM16, IMA ADPCM and Opus through libopus, and behind `encode` the Opus encoder and the cook's 48 kHz resampler; APIPE-08), `euc_audio_types` (server-safe: `SoundEventId`, `GameplayLoudness` event, parameter ids; no mixer), `euc_audio_world` (L3 adapter: ECS sync, `AcousticQuery` over physics and world-partition) |
| Depends on | core/* (kernel, memory, math, ecs, platform, reflection, diagnostics), assets/* (asset-pipeline processors, io-streaming, asset-database); `euc_audio_world` additionally on [physics](../simulation/physics.md), [world-partition](../world/world-partition.md) and [environment](../rendering/environment.md) (`euc_env_water`, for `Underwater`) |
| Used by | [gameplay-framework](../gameplay/gameplay-framework.md), [narrative-cinematics](../gameplay/narrative-cinematics.md), [online-services](../networking/online-services.md) (voice playback, microphone PCM), [vfx](../rendering/vfx.md) (sound cue ids), [behavior](../game-ai/behavior.md) (`euc_audio_types` only: `GameplayLoudness`), editor-shell (studio). Via data through gameplay, no crate edge: [vehicles](../simulation/vehicles.md), [ui-runtime](../gameplay/ui-runtime.md), [player-settings](../gameplay/player-settings.md) |
| Phase first needed | P1 (v1 mixer, events, 2D), competitive-cue bar by P3, v2 acoustics and adaptive music by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `AudioEngine` posts `SoundEvent`s from RON `SoundBank`s with random, sequence, layer and switch containers, variations that avoid repeats, instance limits, cooldowns and caption cues. Voices are spatialised from a listener and emitters: distance attenuation curves, air absorption as a low-pass, cones, Doppler, and panning for stereo, 5.1, 7.1.4 and headphones. Voice management keeps the most audible voices real up to `snd.max_voices`, steals with a 10 ms fade, and resumes virtual voices where they would be. Parameters drive event volume, pitch and low-pass, and global parameters drive bus volume and low-pass, for example by height. `post_at_tick` starts on the tick's sample. The `AudioRenderer` mixes on the device thread through cpal (feature `device`), or headless through `mix`. It takes commands through a lock-free queue and does not allocate or free; a test checks this with a counting allocator. Mono, night mode, mute when unfocused and the bus volume settings are applied.

**Done (chip music).** For retro games, `euc_audio_chip` (split out of `euc_audio` by AUD-03, so the core mixer has no retro-synth code) has `ChipSynth`, which models a Game Boy-style sound chip on its 4,194,304 Hz clock: two pulse channels with four duties and volume envelopes, a frequency sweep on the first, a wave channel playing 32 four-bit samples at four output levels, a noise channel from a 15- or 7-bit shift register, per-channel left and right routing, a master volume per side and the output high-pass. Each sample integrates every channel over its span of clocks, so square edges alias little. `ChipSong` (versioned RON) is one program of `ChipEvent`s with an entry point per channel: notes, rests, drum notes, octave, note type and speed, tempo, envelopes, duty and duty patterns, vibrato, pitch slides, perfect pitch, panning, master volume, sweep, raw pulse and noise notes, counted and endless loops, calls and returns, plus the song's wave tables and drum programs. `ChipPlayer` steps it once per frame (70,224 clocks), with note lengths from speed and tempo and a carried fraction, and is deterministic: the same song renders the same samples in one call or many. `render_song` plays a song into PCM; for a song that loops forever it runs the sequencer ahead to find where every channel's loop starts and how long it lasts, and renders the intro and one round, with the loop point.

Chip songs play through the existing media path rather than a synth voice on the audio thread. Media now carry a loop start (`load_media_looped`), so a looping voice plays the intro once and then repeats the body; `euc_audio_chip::load_song(&mut engine, name, song)` renders and loads a song and `play_media` plays loaded media on a bus. This keeps the device thread exactly as it was (no synth state, no new commands, still allocation-free), gives songs the buses, player volumes, fades and voice management everything else has, and lets a game render a long song on a worker thread (`euc_audio_chip::load_rendered`) so the game thread never stalls. The cost is memory (a 30 s stereo loop at 48 kHz is about 11 MB) and a short wait before a song first plays. Sound effects are rendered the same way and mix over the music; they do not take over the music's channels as the original hardware did. A game that wants that effect ducks its music bus while an effect plays. Unit tests cover duty shares, pitch, envelope steps, sweep and its overflow cut-off, the noise register's periods, routing, tempo fractions, loops and calls, loop finding, one-shot endings, RON round trips, and deterministic renders.

**Done (cue bar, phase 3).** HRTF for a voice budget: on headphones with `snd.hrtf`, the most audible 3D voices up to `snd.hrtf_voices` (threat cues first) take a spherical-head HRTF on the audio thread: each ear reads one fixed per-voice delay line at its own interaural delay (Woodworth's formula, gliding when the source moves), through a head-shadow low-pass on the far side and a pinna low-pass for sources behind, at its own level. The rest pan as before. Distance bands (`DistanceBands`): a post sets the emitter's `distance_band` switch (near to 50 m, mid to 150 m, far to 300 m, very far beyond) so an event's layers pick their samples by range. Duck rules (`DuckRule`) duck a bus while another plays, with attack and release; with `snd.competitive_mix` the total any bus ducks is capped at 3 dB. Direct-path occlusion: the game hands an `AcousticQuery` (any raycast closure is one); every `1 / snd.occlusion_rate_hz` each emitter of a playing 3D voice gets a direct ray and four half a metre around it, combined into a transmission and a low-pass and smoothed over 50 ms. A 3D event past 50 m starts late by its sound's travel time, capped by `snd.speed_of_sound_cap_ms`. The `euc.audio.event_to_device` latency marker (`LatencyMarker`): the audio thread reports the callback that rendered a posted voice's first sample, and the engine adds the buffer to the wait. The device thread stays allocation-free; the allocation test now also runs HRTF voices, occlusion, ducking and markers.

**Done (server-safe types).** `euc_audio_types` (L1, side `shared`) holds `SoundEventId`, `ParamId` and `SwitchId` (FNV-1a of the name, as before) and the simulation-side `GameplayLoudness` with its `LoudnessKind`. It depends only on `euc_math`, `euc_ecs` and serde, so gameplay, behaviour and servers name sounds without linking the mixer or `cpal`. `euc_audio` re-exports every type.

**Done (agent surface and capture, AUD-04).** `capture` renders the next frames of a headless engine on the calling thread, never on the real-time thread, and encodes them as a 16-bit WAV (`encode_wav16`); it matches the offline renderer sample for sample. `AudioEngine::voices`, `event_names` and `bus_name` report voices, events and buses to tools, and `SoundBank::media` lists the media a bank plays. Engine-mcp's `audio` namespace runs its own headless engine: `audio_load_bank` (a bank and its `<media>.wav` files), `audio_post` and `audio_mix` (`world.write`), `audio_list` and `audio_stats` (`world.read`), and `audio_capture` (`capture`), which writes the WAV under `.eucalyptus/captures/audio/`. Stopping voices, setting parameters on a playing instance, snapshots and golden compares are not served yet, and the tools do not reach the engine of a running game.

**Done (agent surface in this crate, AUD-11).** The `audio_*` tools (`audio_load_bank`, `audio_post`, `audio_list`, `audio_mix`, `audio_stats`, `audio_capture`) live in `AudioSurface` behind the `tools` feature, over `euc_agent_surface` without `host` and the asset pipeline's WAV decoder, and `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a build without `tools` links none of it.

**Done (ADPCM and streaming, AUD-01, done).** Media can now be encoded (`encode_media`, a 20-byte `EAM1` header then the data) as 16-bit PCM or IMA ADPCM: 4 bits a sample in blocks of 505 frames per channel, each block starting from a stored sample and step index, so any block decodes on its own. `load_media_encoded` keeps ADPCM resident at about a quarter of the size of 16-bit PCM, and the mixer decodes it as a voice plays, one block at a time into a buffer in the voice that is allocated with the renderer; 16-bit PCM is decoded once when it loads. `load_media_streamed` keeps media encoded and gives every voice that plays it its own `StreamDecoder`, opened where the voice is, and a ring of `snd.stream_buffer_ms` (500 ms) of decoded frames. The ring is filled before the voice starts; after that `update` queues a refill on a kernel job (`euc.audio.stream_decode`, high priority; `set_job_system`, or inline on the game thread without one) whenever a ring falls a fifth below its target. A looping stream seeks back to its loop start in the job, so the mixer reads one unbroken run of frames and a stream sounds exactly like the same media played from memory. The device thread only reads the ring: when it is empty the voice plays silence and `AudioStats::stream_underruns` counts it; it never decodes. Each block it records the least lead any stream has, `AudioStats::stream_min_lead_ms`. At most `snd.max_streams` (32) streamed voices are real at once; the rest wait as virtual voices and open a stream where they would be when promoted. A ring goes back to the game thread with its voice, so it is never freed on the audio thread. `StreamDecoder` and `MediaCodec` are the seam APIPE-08's long-form codec plugs into (Opus, below). The "≥ 50 ms for resident ADPCM" in How it works does not apply: resident ADPCM is decoded in the mixer, not ahead of it. Tests: `adpcm_round_trip_snr` (over 30 dB on generated tones, about 4.06 bits a sample), seeking to the sample, `streamed_and_adpcm_voices_sound_like_resident_media` (bit-identical through three loops), `stream_soak_keeps_lead` (eight looping streams, PCM and ADPCM, for ten minutes of audio with game-thread stalls of up to 150 ms: no underrun and a least lead of about 245 ms), the stream cap, and the allocation test with ADPCM and streamed voices. Benches: `bench_stream_decode_pcm16`, `bench_stream_decode_adpcm` (20 ms of stereo) and `bench_adpcm_mix` (one 256-frame block); no budget row names them yet. Streams read encoded bytes from memory: reading them from disk through io-streaming comes with banks. euc_memory has no audio tag, so stream jobs run untagged.


**Done (Opus, APIPE-08, done).** The `EAM1` container, PCM16, IMA ADPCM and now Opus live in `euc_audio_codec`, a new L0 crate shared by the cook and the mixer; `euc_audio` re-exports its types, keeps `StreamDecoder`, and maps its errors to `AudioError::Decode`. The PCM16 and ADPCM encoders moved unchanged (`eam_pcm16_and_adpcm_bytes_unchanged` checks the bytes). Opus is libopus 1.6.1 through `opus` =0.4.0 and `opusic-sys` =0.7.5, a scalar float build made by cmake; only `euc_audio_codec` may depend on it (`deny.toml` wrappers), and no `opus` type crosses its API. Opus media (codec id 2) is raw 20 ms packets at 48 kHz with a 32-byte extension (pre-skip 312, a one-second seek index, a loop start and whether its entry is prepared), checked whole before libopus sees anything: every hostile field in `hostile_opus_media_refused` is a `CodecError`, never a panic, and each packet's table of contents must say one 20 ms frame in the media's channels. A seek decodes from 320 ms before its target, which matches linear decoding to past 60 dB; at a prepared loop start the cook coded the packets around the entry without prediction, so two packets of pre-roll decode bit for bit as linear playback does, and the tail is filled with the loop body. A streamed Opus voice is bit-identical to the same media resident, through three loops (`streamed_opus_sounds_like_resident_opus`); two Opus streams join the ten-minute soak with no underrun, and the allocation test plays one. Decoders are per stream, run on the stream's kernel job, and disable phase inversion so downmixes do not cancel. Measured on a 4-vCPU cloud VM: `bench_stream_decode_opus` decodes 20 ms of stereo at 128 kbps in 0.081 ms (budget 0.15 ms); tonal stereo comes back at 34.3 dB SNR at 128 kbps and 29.8 dB at 64 kbps; pink noise keeps every octave band within 1.2 dB. The cook's encoder and its 48 kHz resampler sit behind the `encode` feature; the resampler is the crate's own scalar windowed sinc (256 taps at the lower rate, 1024 phases, Blackman-Harris, no platform maths), the same bits on every host, about 124 dB clean against ideal tones from 44.1 kHz. libopus allocates with C `malloc`, outside euc_memory's tags.
**Done (world acoustics adapter, AUD-05, done).** `euc_audio_world` (L3) joins the engine to the world. `AudioWorld::update`, called once a frame after physics, places the engine's listener at the `AudioListener` entity that ranks first (priority, then split-screen slot) and every `AudioEmitter` at its physics `WorldTransform`, with velocity from the entity's `Velocity` or, without one, from its movement since the last frame; emitters whose entity is gone are removed. It then hands the engine a `PhysicsAcoustics` over the tick's `SceneQuery` snapshot, once per physics tick. Each occlusion ray goes through `raycast_all` (solids on the filter's layers); hits on the listener's own colliders and on the ray's emitter's (`AcousticRay::emitter`) are ignored by entity, and so are contacts within 2 cm of either end, so standing against a wall or a shut door still hears through it; each hit's physics material names a `SurfaceType`, and the audio-owned `TransmissionTable` gives that surface's share let through and its low-pass (default 0.25 and 1.5 kHz). Shares multiply and the lowest low-pass wins. Physics reports one hit per collider, so a triangle mesh counts as one surface however many of its walls a ray crosses. The engine's batch of rays runs on the game thread or, with a job system, in chunks of 32 on kernel jobs with the same results; the mixer never sees a ray. Tests: a fake world of walls with doorways, and the door fixture over real physics with bodies on the listener and emitter (shut: every ray through the wooden door at its table value; open: clear; behind the wall: the default; both 0.3 m from the door or wall: still occluded; nine emitters on jobs: the same as inline). Round-robin casting under a ray budget and `bench_occlusion` came with AUD-16. Not done: portal paths, reverb zones and `Underwater`, which need world-partition interiors and the environment module (AUD-34, AUD-26); per-emitter occlusion modes; split-screen listeners.

**Done (loops by a parameter, vehicles, AUD-07, done).** `ContainerNode::Blend` (bank version 2; version 1 loads as before) holds children at places on a parameter: the two on either side of its value are heard at equal power, the ends hold, and `follow_pitch` pitches each by the value over its place, from half to twice. Blends nest (load over rpm), their weights and pitches multiply, and a child that is not heard is a virtual voice that keeps its time and takes no real one, whatever the event's priority. `AudioEngine::post_faded` posts an event that fades in. `euc_audio_types` has `SoundSink`, what a crate that only names sounds plays them through, with `EventInstance` and `AudioEmitter`; `euc_gameplay::VehicleSounds` is its first user. A recorded sweep played by grains is AUD-35. Ruling: `reviews/aud07-ruling.md`.

**Done (acoustic ray budget, AUD-16, done).** An occlusion round casts at most `OCCLUSION_RAY_BUDGET` (64) rays, twelve emitters of five, taking turns round-robin through the playing 3D emitters; the others keep their last result until their turn. The engine times each round's `occlusion_batch` (`AudioStats::occlusion_ray_budget` shows the budget): over the 0.40 ms hard limit, the next round's budget halves (never below one emitter's five rays); within the 0.20 ms target it doubles back to 64. The round is timed by the wall clock, or by a timer a test or replay gives through `AudioEngine::set_occlusion_timer`, so a test's budget does not depend on the machine. `bench_occlusion` (in `euc_audio_world`, recorded as the spec's `euc_audio::bench_occlusion` row) times one round of 64 rays through real physics over a 12 × 12 block of city. Documented limits: `AcousticRay::emitter: None` lets the emitter's own body occlude it; a game should limit `AudioWorld::filter` to its world-geometry layers; a triangle mesh whose nearest hit falls inside the 2 cm contact skin does not occlude, since physics reports one hit per collider.

**Done (cue bar in the slice, AUD-06, done).** The cue bar's gates run headless (`euc_audio` test `cues`). `cue_sector_identified_under_fire`: on headphones with HRTF in the competitive mix, a bot hears an enemy shot (decaying noise, 20 m away, a threat cue) from each of 8 sectors 45 degrees apart while its own weapon (a looping low thump on its own bus) fires, and names the sector from the mix alone: the interaural delay of the crack's high band gives the side and how far round, and the open ear's high-band tilt against the shot's own gives front or back. 8/8. `own_fire_ducks_enemy_cues_at_most_3_db`: a 9 dB duck rule from the own weapon's bus to `sfx` lowers the enemy shot's peak by 3 dB in the competitive mix and 9 dB outside it, measured from the mix (both less own weapon alone, against the shot alone). In the competitive mix every threat cue takes the HRTF path whatever `snd.hrtf_voices` says, and occlusion keeps its 5 Hz floor, so no setting turns a cue's direction off (`no_setting_turns_competitive_cues_off`). The model's front-back cue is weak: behind, the open ear's high-band tilt falls by about a quarter at 135 degrees and a half at 180, enough for the bot, and measured HRTF sets remain the fix. Not done: reserved voice slots for threat cues; `mono` (an accessibility setting) still folds directions together in a competitive mix.

**Done (Opus behind a default feature, AUD-12, done).** `opus` is a default feature of `euc_audio_codec`, `euc_audio`, `euc_asset_pipeline` and `euc_client`. `opus` means the build decodes Opus and `encode` means it encodes Opus, so a later pure-Rust decoder changes no names. The workspace entries for the three sound crates set `default-features = false`, and each internal crate asks for what it needs. A build without `opus` links no libopus and needs no CMake: the `EAM1` container, PCM16 and IMA ADPCM work as before, `media_format` still reads an Opus header, and decoding Opus media (`decode_media`, `OpusStream::open`) and loading it into the mixer, resident or streamed (`load_media_encoded`, `load_media_streamed`), fail with `NO_OPUS`, which names the feature. The project setting `snd.cook_opus` (default `true`, live) keeps the cook's `Auto` codec off Opus when `false` (long sounds and the long-form categories cook to IMA ADPCM) and makes an asset whose `codec` is `opus` a cook error; a cook without the feature errors on anything that resolves to Opus, naming the feature and the setting. In dev, `Content` plays loose WAV files as PCM, so the setting is what keeps the packaged cook in step with a build that cannot decode Opus. A 2D game opts out with `default-features = false` on `euc_client` (and on `euc_audio` and `euc_asset_pipeline` if it names them, keeping `euc_audio`'s `device`) and `snd.cook_opus: false` in its `config/audio-engine.ron`. Release size of a minimal headless 2D client, stripped, on Linux x86-64: 10.53 MB with `opus` and 10.33 MB without, so libopus adds about 0.2 MB to the binary; the larger saving is the CMake build step. The pre-merge pipeline lints the sound crates without Opus and runs the no-Opus tests (`clippy no opus`, `test 2d client`, and `test without default features`, which since APIPE-41 and BUILD-34 runs every cook test without default features), and `xtask check-server` fails if the client or the cook without default features links libopus.

**Done (chip effects and placed 2D sounds, AUD-13, done).** `ChipSynth::render_frames` renders a sound effect made in code a sequencer frame at a time, calling the game's closure to write the registers before each frame's samples (sweeps, a noise pitch moving every frame), and `euc_audio_chip::load_effect` renders one at the engine's rate and loads it as named stereo media. `AudioEngine::play_media_with` plays media 2D with a `PlayOptions` volume, pan (a balance on the front pair that leaves a centred voice unchanged) and pitch (a rate factor). Code-made media loaded under a name can be named by a bank event, which gives them variation, limits and a place on an emitter; `ListenerPose::overhead` is a listener looking down on a 2D game's ground plane, so a sound to the screen's right pans right.

**Done (bounded whole decodes, AUD-17, done).** `decode_media` decodes at most 48,000 × 256 samples at once, a little over two minutes of 48 kHz stereo, so its largest allocation stays under 64 MiB (longer media streams), and Opus output grows with what decodes rather than with the declared length. The runtime's own whole decode (`euc_audio::decode_media`, resident media at load) grows the same way for every codec, and refuses media that ends before its declared length (AUD-21, done). A resident PCM16 or Opus load checks its declared decoded size against what the memory budget has left before it decodes anything, as the browser's whole decode already did; and `euc_audio::decode_media` is native-only for Opus in a browser build: a decoder that has not answered (WebCodecs) is refused with a message that names `AudioEngine::load_media_encoded`, which decodes it across frames (AUD-23, done).

**Done (the rest of the agent surface, AUD-18, done).** `audio_stop` stops a playing instance with a fade, `audio_set_param` sets an instance parameter or, without `instance`, a global one, each with its ramp (`world.write`); both refuse an instance that has ended. `audio_golden_compare` (`asset.read`) compares two WAVs in the project, such as a capture and a checked-in golden, through `compare_pcm` (`PcmDiff`): `match` is a bit-compare of the same format, with the differing samples, the first differing frame, and the peak and RMS errors in dB, and an optional `tolerance_db` for a compare across platforms. `audio_mix` now takes in what its render reported before it returns, so voices that ended are gone from its stats and a following `audio_list`. The Agent surface table below lists the built tools. `audio_snapshot` waits for mix snapshots (AUD-26); the tools still reach only the server's own headless engine.

**Done (stream ring bounds and budget, AUD-15, done).** Media rates must be 8 to 192 kHz, so a header cannot size a ring by `u32::MAX`. Each open stream's ring is charged to `snd.memory_budget_mb` while it is open (`AudioStats::stream_bytes`); a stream that does not fit stays virtual.

**Done (Web Audio starts on the first gesture, AUD-19, done).** In a browser (wasm32) `open_device` chooses the output but makes no audio context, since Chrome warns about one made before the page's first gesture: the engine holds its renderer (`output_waiting`) and mixes on the game thread into nothing, as a headless engine does, so voices play on silently and end. `user_gesture` then builds the Web Audio stream and plays it; the stream's callback receives the renderer through a one-slot lock-free ring once the stream has opened and plays silence until then, so a stream that fails to open leaves the renderer held for the next gesture and the device thread still never locks or allocates. A later gesture resumes a context the page left suspended. `euc_client` reports a key press (not a repeat, Escape or a modifier, which Chrome does not count), a mouse button press or a touch's end (`Audio::gesture`), and the output starts at the end of that frame. Native output starts at once, as before. The browser smoke (`xtask web --smoke`) fails on the autoplay warning and, for its fixture, unless an audio context runs after its key press.

**Done (Opus in a browser, AUD-20).** A browser build decodes Opus with the browser's WebCodecs `AudioDecoder`, behind `euc_audio_codec`'s `opus` feature (libopus natively), so a game keeps one cooked sound format. WebCodecs answers on later frames: a stream keeps it a ring ahead of the mixer, and a refill that finds nothing decoded yet leaves the stream open; if frames come too late the stream under-runs and counts it, as a slow native refill does. Resident Opus is decoded whole at load across frames (`AudioEngine::pending_decodes`), and a voice posted before it is in waits at its start. A browser without WebCodecs refuses Opus with `NO_WEBCODECS`, the rest plays, and the client says why on the console. In Chrome the decode matches libopus to 141 dB. Browser Opus decode comes from the browser's own decoder, not this build's libopus 1.6.1, so it is not bit-identical to native and may differ between browsers and browser versions (Chrome 158 measured 141.6 dB SNR, worst sample 1.2e-7). Audio goldens and the determinism double run are native only, and nothing that feeds simulation may read decoded Opus samples: audio output is presentation, not simulation state.

**Done (browser Opus hardening, AUD-22).** `WebCodecs::reset` builds the new `AudioDecoder` before it closes the old one; if building fails, the old one is closed and that reset and every later call (`submit`, `collect`, `reset`) report the failure, never "used off the thread" from a stale id (`a_reset_whose_new_decoder_fails_reports_that_failure_after`, a wasm test on a stand-in decoder, so it runs in node). Threads: a stream's WebCodecs decoder lives in a per-thread table, so every refill of an Opus stream must run on the thread that opened the stream. Today's browser build has one thread and its job pool runs jobs inline (KERN-32), so it holds; a threaded browser build (KERN-33) must keep Opus refills on that thread, for example by running `euc.audio.stream_decode` jobs for WebCodecs streams on the page's main thread. Memory: see the web line under Memory.

**Built (bus echo and soft chip voices, AUD-24 and AUD-25, done).** A bus can carry an `Echo` (`AudioEngine::set_bus_echo`): a delay of up to 2 s whose output feeds back into it, at most 0.95 of it, through a one-pole low-pass, so each repeat is quieter and darker; `wet` sets how much of it joins the dry signal. It sits after the bus's low-pass and before its volume, and every bus under it shares it, so a game whose sounds should share one space puts them under one echo bus (or an echo on the master). Chip songs go through it like any media: `load_song`, then `play_media` on the echo bus or on a bus of its own under `music`. The delay line, one column per output channel, is allocated on the game thread when the echo is set or its delay outgrows the line, and the replaced one comes back through the event ring to be freed there; the audio thread still neither allocates nor frees (`tests/rt_alloc.rs` now also changes echoes while music plays), and a bus without an echo mixes bit for bit as before. Chip songs can give a channel a soft voice (`ChipEvent::Voice`, song version 2; `ChipSynth::set_soft_voice` for effects made in code): a sine, a band-limited saw through a resonant state-variable low-pass, a triangle, or a woodblock that dies away in about a tenth of a second. The sequencer's notes, volume and fade, vibrato and pitch slides (the glide) drive it as they drive a pulse channel, on the wave and noise channels too, with the pitch the channel's register means and pitch and level smoothed over a few milliseconds so frame-rate steps do not click; panning, master volume and the output high-pass apply. The loader reads every song version from 1 up to the current one, and version 1 songs render as they did (a hash test). The soft voices are floating point, so their renders repeat on a platform but are not promised bit for bit across platforms.

**Still to do.** Measured HRTF sets (SOFA, partitioned convolution) and the Ambisonics bed for voices outside the budget; reserved voice slots for threat cues; portal propagation and the other occlusion tiers (`snd.propagation` stays off the live list); a live chip voice that lets effects take over music channels, streaming from disk through io-streaming, Opus decode-on-load and multichannel Opus, a fuzz target over Opus media, a pure-Rust or WebCodecs Opus decoder for the web, per-locale dialogue banks, microphone capture, `snd.debug_view`, and asset-pipeline import of banks. The latency marker measures to the end of the device buffer as the engine sees it, not with a hardware loopback. The device thread runs without raised priority. The lock-free queue has unit tests but no Miri or loom run. cpal is 0.18, not the 0.15 the spec names.

**Built (pausing the output, PLAT-38, done).** `AudioEngine::set_output_paused(paused)` pauses or plays the output device (cpal's `pause` and `play`; in a browser the audio context is suspended and resumed), so every voice holds where it is; an engine without a device does nothing. The browser client pauses it while its page is hidden.
**Built (music that follows the game, AUD-08, review).** `AudioEngine::load_music` takes a `MusicSet` (RON): states that play segments one after another, segments of layers with a tempo map, transitions, and stingers. The game asks `music_mut()` for a state on the next beat, bar or segment end (`request`; `request_in` lands on the line nearest a moment ahead), moves an intensity from 0 to 1 that fades each layer by its own curve, and plays stingers, which wait for their beat and can duck the layers. `position` and `seconds_to` give the beat back to the game. The plan is made on the game thread and lands to the sample: voices start on exact frames ahead of time, levels are fades the audio thread works out from its frame number, and music voices are locked to the clock, so late starts, dry streams and stalls of the game cost a gap at most and never the beat. Music voices are always real. Layers and stingers play on `music.score` and `music.stinger` under `music`. `euc_client`'s `Audio::load_music` loads a set and its sounds from the game's content. Without music the mix is unchanged. Not done: equal-power crossfades, an agent tool (AUD-26).


**Built (a bus's speed, KERN-52, review).** `AudioEngine::set_bus_speed(bus, speed)` (0.0625 to 4, or 0 to hold them silent where they are) plays every voice on a bus, and on the buses under it, slower and lower or faster and higher, multiplied down the tree; a virtual voice keeps the same slowed time. The game client sets it on the buses a game lists in `SlowsWithGame::sound_buses`.

**Built (sound a game makes itself, AUD-27, review).** `AudioEngine::load_live_sound` takes samples as the game makes them, and `load_sound_source` plays a `SoundSource`, which is where a decoder for another format goes. The cook reads WAV, FLAC, Ogg Vorbis and MP3 (AUD-28, review).

**Built (sound on real devices, AUD-29 to AUD-31, review).** `Audio::idle` sends the device what each frame played, which the client had left out. `OutputHost` opens a device with the speakers and rate it has, and follows to the next when one goes away. Streams refill on a thread of the engine's own while a device plays, so music goes on through slow frames; a page has no such thread. Tested over a stand-in device only.

**Built (a device that appears after the start, AUD-32, review).** `AudioEngine::wait_for_device` starts without one, and a thread of the engine's own looks for the next, so no frame waits for it. Tested over a stand-in device only.

**Built (microphone and live voice, AUD-09, review).** `MicStream::open` captures a microphone as 48 kHz mono (`device` feature, `snd.input_device`, `list_input_devices`), and `MicStream::fed` takes samples from a test or another capturer; both pass through one ring that drops rather than waits. `SoundSource::lead_ms` lets a live source keep a short ring (40 ms) instead of a file's. `euc_audio_codec`'s `voice` feature encodes and decodes 20 ms mono Opus with a copy of the packet before. `euc_voice_client::VoiceChat` joins them to `euc_voice`'s packets ([online-services](../networking/online-services.md), ONLN-33): a wait that grows with the link's jitter, lost packets recovered or guessed, each speaker's mute and volume, on the `voice` bus (`snd.voice_db`), from the front or at an emitter. This takes the place of `push_voice`: the mixer pulls a speaker's sound through `load_sound_source`, so there is no second path into it. Heard 66 ms after it was said on a local network, 216 ms at 75 ms each way. Not built: echo cancelling, noise suppression, a radio filter, browsers.

**Built (sounds in slow frames, AUD-33, review).** A voice that was never heard starts at its first sample, however long the frame that asked for it took. Virtual voices keep time from their first update; music stays on its clock.

## Purpose and scope

`euc_audio` is the complete runtime audio system: a real-time mixer on its own thread, an
event/parameter authoring model (Wwise/FMOD-like) so designers and agents describe *what* should be
heard rather than which file to play, voice management for thousands of emitters, 3D
spatialisation, acoustics, streaming music and dialogue, adaptive music, and the special rules
that make gunshots and footsteps **readable** in a 150-participant session (competitive cues beat realism).

Audio is latency-critical twice over: the RT thread must never miss a buffer (a glitch is
audible), and gameplay sounds (shots, footsteps, hit markers) must reach the speakers within
≤ 30 ms of the triggering frame on the default buffer (README §8.1: 5.3 ms buffer).

**In scope**

- Real-time mixer on a dedicated audio thread with lock-free command and parameter queues.
- Sound events (`SoundEvent`) with containers (random, sequence, switch, blend, layered), parameters (RTPC-style), states, switches, triggers, and cooldown/limit rules.
- Voice management: virtual voices (thousands) vs real voices (≤ 256 default), priority and audibility scoring, stealing, virtualisation with phase-correct resume.
- DSP graph and effects: `DspNode` trait; built-ins: filters (biquad, SVF), EQ, compressor/limiter, sidechain ducking, reverb (FDN and convolution), delay, distortion, pitch/time-stretch, granular synth.
- Buses (`Bus`) with hierarchical mixing, snapshots (mix states), HDR audio (loudness-window dynamic mixing).
- 3D spatialisation: panning (VBAP), HRTF binaural (SOFA datasets), Ambisonics (3rd order) bed for ambience and reverb tails, distance attenuation curves, Doppler, near-field.
- Acoustics: occlusion and obstruction via physics ray queries (`AcousticQuery`), reverb zones, portal-based propagation through interiors, baked or GPU propagation on high tier.
- Streaming of music, dialogue and long ambiences through [io-streaming](../assets/io-streaming.md).
- Localised dialogue: dialogue banks picked per locale from the speech-language setting.
- Sound captions: a `SoundEvent` can carry a caption key (`LocKey`), and each started instance reports it with a listener-relative direction for ui-runtime.
- Adaptive music system (`MusicState`): horizontal re-sequencing, vertical layering, beat-synced transitions, stingers.
- Vehicle and weapon granular/layered engines: RPM/load-driven crossfades, granular grains from recorded sweeps.
- Competitive readability: gunshot propagation model emphasising distance/direction, footstep priority, guaranteed voice slots for threats near the local player.
- Voice chat playback: decoded VOIP streams as spatialised or radio emitters (transport/decoding by online-services).
- Microphone capture through platform `AudioDevice` input. The PCM goes to online-services, which encodes it as Opus.
- Platform output and input via `euc_platform` `AudioDevice` (WASAPI, CoreAudio, PipeWire/ALSA, consoles), device hot-swap, headphone vs speaker profiles.

**Out of scope (owned elsewhere)**

- VOIP encoding, transport and voice-chat services: [online-services](../networking/online-services.md). It takes our microphone PCM and pushes decoded voice back through `push_voice`.
- Dialogue logic, lines, subtitle text and timing: [narrative-cinematics](../gameplay/narrative-cinematics.md) (calls our events with line ids and pushes `SubtitleLine`s) and [ui-runtime](../gameplay/ui-runtime.md) (subtitle and caption display).
- Physics ray casting itself: [physics](../simulation/physics.md) `SceneQuery`.
- Hearing perception for NPC brains: [behavior](../game-ai/behavior.md) builds its `Stimulus` from our `GameplayLoudness` events, the one NPC-hearing output (not mixed audio).
- Audio asset import infrastructure: [asset-pipeline](../assets/asset-pipeline.md) (we register processors).
- Graph editor UI for DSP and event graphs: graph-tools (studio).

## What to build

1. **RT audio thread and device layer**: real-time-priority thread (the only OS thread this crate spawns, per README §8.2), device callbacks via platform `AudioDevice` (output, and microphone input), 48 kHz float, 256-frame buffer default (128 in competitive low-latency mode), device change handling without glitches.
2. **Lock-free command queues**: SPSC ring buffers from game thread to RT thread (commands, parameter updates) and back (voice state, meters, end-of-sound); no locks, no allocation on the RT thread.
3. **Voice system**: `Voice` pool (real voices ≤ 256), virtual voice table (≤ 8,192), audibility = gain × attenuation × occlusion × priority; per-frame (game thread) selection of top-N; fade-in/out on steal; virtual voices keep playback position.
4. **Decoders**: Opus (default for compressed), ADPCM (low-CPU short SFX), PCM; streaming decoders run as kernel jobs feeding RT ring buffers ahead of need; seamless looping.
5. **Event system**: `SoundEvent` assets as container graphs; instance lifetime, parameters (`f32` RTPCs with interpolation), switches/states, triggers, instance limits (per event, per emitter, per bus) with steal policies; cooldowns to avoid spam (e.g. 150 identical impacts in one frame); an optional caption key (`LocKey`) and importance per event.
6. **Banks**: cooked event + media packs aligned to world-partition cells and gameplay contexts; async load/unload; media streaming vs resident decision at cook time.
7. **DSP graph**: per-bus and per-voice effect chains as a compiled DAG; `DspNode` trait; SIMD processing of 4/8 channels; block size = device buffer, internal sub-blocks of 64 frames for modulation.
8. **Bus hierarchy and mixing**: master → (music, sfx, dialogue, ui, voice chat, ambience) → sub-buses; snapshots (e.g. "underwater", "pause", "low health") with blend times; sidechain ducking (dialogue ducks music); HDR loudness window.
9. **Spatialiser**: VBAP for speakers (stereo to 7.1.4), HRTF convolution (partitioned FFT, 128-tap min-phase) for headphones with SOFA-loaded datasets and user selection, 3rd-order Ambisonics bus for ambience/reverb decoded per output.
10. **Attenuation and Doppler**: authored curves per event, air absorption by distance (high-shelf), speed-of-sound delay for distant gunshots/explosions (competitive-tunable), Doppler with smoothing.
11. **Acoustics** (`euc_audio_world`): occlusion/obstruction via batched rays (`AcousticQuery`), interior portals graph from world-partition interiors, reverb zones with priority blending, early reflections (image-source, ≤ 6 taps) on High tier.
12. **Propagation tiers**: Low: reverb zones + direct-path occlusion; Medium: portal propagation (path around corners through doors/windows); High: baked probe-based propagation (per-cell impulse descriptors) or GPU ray-traced acoustics (v3).
13. **Music system**: `MusicState` machine with segments, layers, transitions on bar/beat with tempo maps, stingers, intensity parameter fed by gameplay (combat, wanted level, mission).
14. **Dialogue playback**: dialogue banks per locale, picked from the speech-language setting the game passes in; streamed voice lines with lipsync timing export (visemes/phoneme timings as asset data for animation), radio/phone filters, priority ducking.
15. **Granular/layered engines**: vehicle engine model (RPM/load crossfade across 4–12 loops + granular sweep playback), weapon tails per environment (indoor/urban/open), surface-dependent footsteps.
16. **Competitive cue system**: threat-priority voices reserved for enemy gunfire within 50 m and footsteps within 30 m, direction-preserving spatialisation even when HDR mixing ducks loud events, distance bands for gunshots (near/mid/far/very far samples), anti-masking rule (own gunfire ducks enemy cues by at most 3 dB).
17. **Voice chat playback and microphone**: `Emitter`s fed by decoded VOIP PCM from online-services, proximity (spatialised) or team radio (2D with filter), per-player volume and mute. Microphone PCM from platform `open_audio_input` goes to online-services for Opus encoding.
18. **Gameplay loudness events**: emitted on the simulation side (not from mixed audio) so NPC hearing and server-side information rules are deterministic and server-safe. `GameplayLoudness` is the one NPC-hearing output; behavior builds its `Stimulus` from it.
19. **Server-safe types crate** (`euc_audio_types`): `euc_audio` is excluded from servers (README §7.1 rule 5), so `SoundEventId`, `ParamId`, `GameplayLoudness` and switch ids live in a crate that depends only on core/*, which gameplay, VFX and servers can use without linking the mixer.
20. **Debug and profiling**: voice list overlay, 3D emitter gizmos with attenuation radii, bus meters, RT thread load graph, underrun counter, occlusion ray visualisation.
21. **Agent surface**: post events, set parameters, capture output to WAV, golden audio compare, voice stats, mix snapshots.

## How it works

### Threads and data flow

```mermaid
flowchart LR
    subgraph Game["Game/main + kernel jobs (Frame schedule)"]
        GP[Gameplay, vehicles, narrative, UI] -->|post SoundEvent, set params| EVT[Event system]
        ECS[Extract: Emitter, Listener transforms] --> SPAT[Spatial update<br/>attenuation, Doppler]
        AW[euc_audio_world:<br/>AcousticQuery batches] --> OCC[Occlusion / propagation]
        EVT --> VS[Voice selection<br/>audibility top-N]
        SPAT --> VS
        OCC --> VS
        DEC[Streaming decode jobs] --> RB[(PCM ring buffers)]
    end
    VS -->|SPSC command queue| RT
    subgraph RT["Audio RT thread (one per device)"]
        RTV[Real voices: read PCM, resample, per-voice DSP] --> PAN[Spatialiser: VBAP / HRTF / Ambisonics]
        PAN --> BUS[Bus graph + effects + snapshots]
        BUS --> LIM[Master limiter] --> DEV[Device buffer]
    end
    RB --> RTV
    RT -->|meters, voice end, positions| Game
```

- **Game side** (every frame, ≤ 0.6 ms CPU across jobs): process posted events, update emitter
  positions from the `Extract` snapshot, run acoustics queries (amortised), score audibility,
  choose real voices, push commands.
- **RT side** (every 5.3 ms buffer): pure DSP over pre-decided voices. Never touches the ECS,
  never allocates, never locks, never calls IO. Decoding of streamed media happens on kernel jobs
  that keep ring buffers ≥ 200 ms ahead (≥ 50 ms for resident ADPCM).
- **Time**: RT thread owns the sample clock; game side converts frame times to sample offsets so
  events scheduled "at tick T" (e.g. a networked gunshot with a timestamp) start sample-accurately
  with latency compensation.

### Event model

A `SoundEvent` is an authored graph:

```text
SoundEvent "weapon.ar.fire"
  ├─ Layer: mech (RandomContainer: 6 variations, pitch ±3%)
  ├─ Layer: body (Switch on "distance_band": near | mid | far | very_far)
  └─ Layer: tail (Switch on "environment": indoor | urban | open | forest)  -> reverb send
  Params: rate_of_fire (RTPC -> tail length), suppressed (switch)
  Limits: 8 instances per emitter, steal oldest; cooldown 0 ms
```

Gameplay posts `"weapon.ar.fire"` on an `Emitter` with parameters; it never chooses files. This
is what makes agent-authored gameplay sound correct by construction: agents call events by name,
and the event schema (from `euc_reflect`) lists valid parameters and switch values.

### Voice management

1. Each active event instance produces 1..n **virtual voices**.
2. Audibility score = peak gain × distance attenuation × occlusion × bus gain × priority weight,
   with a +∞ boost for `Critical` (UI, local player weapon) and reserved slots for
   `Threat` (competitive cues).
3. Top-N become real voices; others stay virtual (position advanced, no DSP). Promotion fades in
   over 10 ms from the correct playback position; demotion fades out over 10 ms.
4. Limit groups (per event, per category) are applied before scoring, so 200 impacts in one frame
   become ≤ 12 real voices with variation, not 200 identical ones.

### Spatialisation and acoustics

- **Panning**: VBAP over the active speaker layout; spread by emitter size.
- **HRTF**: per-voice partitioned convolution (uniform partitions of 64 samples) for the ≤ 64
  nearest/most important voices; others go through an Ambisonics bus and a single binaural decode
  (cheap, slightly less precise). Competitive cues always get the per-voice HRTF path.
- **Occlusion**: `euc_audio_world` casts 1 direct + 4 jittered rays per important emitter at 30 Hz
  (amortised round-robin) through `AcousticQuery`, mapping each hit's `SurfaceType` through an
  audio-owned transmission table to low-pass and gain. Results are smoothed (≥ 50 ms) to avoid zipper noise.
- **Portal propagation**: interior cells from [world-partition](../world/world-partition.md) carry
  a portal graph (doors/windows with open state). For occluded emitters, we search ≤ 3 portals for
  the shortest path; the sound is then rendered from the last portal's position with path-length
  delay and attenuation. This is what makes a gunfight inside a building sound like it comes out
  of the door, not through the wall.
- **Reverb**: zone-based (authored or auto-generated from interior volume and materials) FDN
  reverbs, 4 active zones blended; convolution IRs for hero spaces.

### Competitive readability

Competitive 150-participant sessions live or die on "where was that shot from". Rules, enforced by the
competitive mix snapshot:

- Enemy gunshots within 300 m use distance-band samples and keep direction even when HDR mixing
  attenuates them; their minimum loudness is clamped above the masking threshold of the local
  player's own weapon by design (own weapon ducks ≤ 3 dB).
- Footsteps within 30 m: reserved voices, HRTF path, surface-type samples, no randomised panning.
- Speed-of-sound delay is real (≈ 2.9 ms/m) beyond 50 m, capped to 300 ms so cues stay actionable.
- The same rules apply for all players regardless of output device (stereo, 7.1, headphones);
  verified by the cue-localisation test bots.

### Adaptive music

A `MusicSet` holds the game's states (calm, battle, or whatever the game names). Each state
plays segments in order and then loops, loops from a later one (so the first is an intro), goes on
to another state or stops. A segment is a number of bars at a tempo map, made of layers that play
together. Changes of state are quantised to the next beat, bar or segment end, with a fade and an
optional segment between, chosen by the states left and entered. An intensity from gameplay (0 to
1) drives vertical layering: each layer has a curve from intensity to level and its own fade
times, at once or from the next beat or bar. Stingers play once over the layers on their beat and
can duck them.

The game thread plans and the audio thread keeps time (AUD-08). Every position is counted from the
frame its segment started on, in the audio clock. The next segment is handed over 0.5 s ahead and
a change 0.2 s ahead. A segment's layers start on one frame, and a voice that is late or starved
skips to where it should be. What a layer holds past its segment's last bar rings over what
follows. The files stream through the ring every streamed voice has (`snd.stream_buffer_ms`).

### Memory

Resident SFX banks budget 256 MB on console (ADPCM/Opus mix), streaming buffers 32 MB, HRTF and IR
data 16 MB, DSP state 8 MB. Allocated through `euc_memory` with `MemTag::Audio`; the RT thread
uses only pre-allocated pools.

Web (AUD-22): during a whole-media WebCodecs decode (resident Opus decoded at load), the
browser's queue of `EncodedAudioChunk`s and the decoder's inbox together briefly hold up to about
twice the media's decoded size outside `snd.memory_budget_mb`: the chunks live in JS and the inbox
fills faster than the stream drains it. The decoded size is bounded by
`euc_audio_codec::MAX_WHOLE_DECODE_SAMPLES`, so the worst case is about twice that many samples.
Only the decoded media itself is charged. A streamed Opus
voice holds at most its ring's lead in flight, so it stays within its charged ring.

## Public API sketch

```rust
// ================= euc_audio_types (server-safe) =================
/// Stable id of a `SoundEvent` asset (hash of its path-independent GUID). Plain data.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct SoundEventId(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ParamId(pub u32);

/// Simulation-side loudness, used by NPC hearing and server information rules.
/// Emitted by gameplay in `Tick`; deterministic; independent of the mixer.
#[derive(Event, Clone, Copy, Reflect)]
pub struct GameplayLoudness { pub pos: WorldPos, pub radius_m: f32, pub kind: LoudnessKind, pub source: Option<Entity>, pub tick: u64 }

pub enum LoudnessKind { Footstep, Gunshot, SuppressedShot, Explosion, Vehicle, Voice, Impact }

// ================= euc_audio =================
/// Engine handle; owns the RT thread and device. One per process (client builds only).
pub struct AudioEngine { /* command queues, voice tables, banks */ }

pub struct AudioConfig {
    pub sample_rate: u32,                // 48_000
    pub buffer_frames: u32,              // 256 default, 128 low-latency
    pub max_real_voices: u16,            // 256
    pub max_virtual_voices: u32,         // 8192
    pub output: OutputProfile,           // Stereo, Surround51, Surround714, Headphones { hrtf: AssetRef<HrtfSet> }
    pub memory_budget_bytes: u64,
}

impl AudioEngine {
    pub fn new(platform: &Platform, config: AudioConfig) -> Result<AudioEngine, AudioError>;
    /// Post an event on an emitter entity (or 2D when `emitter` is None).
    pub fn post(&self, event: SoundEventId, emitter: Option<Entity>, params: &[(ParamId, f32)]) -> EventInstance;
    /// Sample-accurate start relative to a simulation tick (networked sounds).
    pub fn post_at_tick(&self, event: SoundEventId, emitter: Option<Entity>, tick: u64, params: &[(ParamId, f32)]) -> EventInstance;
    pub fn set_param(&self, instance: EventInstance, param: ParamId, value: f32, interp_ms: u16);
    pub fn set_global_param(&self, param: ParamId, value: f32);
    pub fn set_switch(&self, emitter: Option<Entity>, group: SwitchGroupId, value: SwitchId);
    pub fn stop(&self, instance: EventInstance, fade_ms: u16);
    pub fn apply_snapshot(&self, snapshot: AssetRef<MixSnapshot>, blend_ms: u16) -> SnapshotHandle;
    pub fn load_bank(&self, bank: AssetRef<SoundBank>) -> BankHandle;     // async, via io-streaming
    pub fn stats(&self) -> AudioStats;                                     // voices, RT load, underruns
    /// Picks dialogue banks for this locale (the game passes the speech-language setting).
    pub fn set_dialogue_locale(&self, locale: &str);
    /// Caption cues for instances started since the last drain. Games forward them to ui-runtime as `CaptionEvent`.
    pub fn drain_captions(&self, out: &mut Vec<CaptionCue>);
    /// Decoded voice from online-services (P6). Copies into a preallocated ring.
    pub fn push_voice(&self, voice: VoicePcm);
    /// Opens the microphone through platform `open_audio_input` (P6). PCM is read off the RT thread.
    pub fn open_microphone(&self, desc: AudioDeviceDesc) -> Result<MicStream, AudioError>;
}

/// Listener-relative direction is `None` for 2D events.
pub struct CaptionCue { pub caption: LocKey, pub direction: Option<Vec2>, pub importance: u8 }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EventInstance(u64);

/// Authored event: container graph + parameters + limits. Cooked from `.msnd` source.
#[derive(Asset, Reflect)]
pub struct SoundEvent {
    pub id: SoundEventId,
    pub root: ContainerNode,
    pub params: Vec<ParamDesc>,          // name, range, default, interpolation
    pub limits: InstanceLimits,
    pub bus: BusId,
    pub attenuation: AttenuationCurve,
    pub priority: VoicePriority,         // Low, Normal, High, Threat, Critical
    pub spatial: SpatialMode,            // TwoD, ThreeD { spread_deg }, Ambisonic
    pub caption: Option<(LocKey, u8)>,   // caption key and importance; `LocKey` from euc_reflect
}

// ---------- ECS components (synced by euc_audio_world) ----------
/// Anything that emits sound. Position comes from the entity's Transform at Extract.
#[derive(Component, Reflect, Clone, Default)]
pub struct Emitter {
    pub occlusion: OcclusionMode,        // Off, Direct, Propagated
    pub size_m: f32,
    pub team_audible: Option<TeamMask>,  // voice chat / competitive filtering
}

#[derive(Component, Reflect, Clone)]
pub struct Listener { pub priority: u8, pub split_screen_slot: u8 }

// ---------- Buses and DSP ----------
#[derive(Asset, Reflect)]
pub struct Bus { pub id: BusId, pub parent: Option<BusId>, pub effects: Vec<EffectDesc>, pub volume_db: f32, pub ducking: Vec<DuckRule> }

/// Real-time DSP node. Runs on the RT thread: must not allocate, lock, block or panic.
pub trait DspNode: Send + 'static {
    fn desc(&self) -> DspNodeDesc;                           // name, inputs, outputs, params
    fn prepare(&mut self, sample_rate: u32, max_block: u32); // non-RT, called once
    fn set_param(&mut self, id: u16, value: f32);            // RT-safe
    fn process(&mut self, inputs: &[AudioBlock], outputs: &mut [AudioBlockMut]);
    fn reset(&mut self);
    fn tail_frames(&self) -> u32 { 0 }                       // reverb/delay tails for virtualisation
}

// ---------- Acoustics ----------
/// Geometry queries for acoustics. Implemented in `euc_audio_world` over physics `SceneQuery`
/// and world-partition interiors. Called from kernel jobs, never from the RT thread.
pub trait AcousticQuery: Send + Sync {
    fn occlusion_batch(&self, rays: &[AcousticRay], out: &mut [OcclusionResult]);
    fn portal_path(&self, from: WorldPos, to: WorldPos, max_portals: u8) -> Option<PortalPath>;
    fn reverb_zone_at(&self, pos: WorldPos) -> SmallVec<[(ReverbZoneId, f32); 4]>;
}

pub struct AcousticRay { pub from: WorldPos, pub to: WorldPos }
pub struct OcclusionResult { pub transmission: f32, pub lowpass_hz: f32, pub hits: u8 }
pub struct PortalPath { pub portals: SmallVec<[PortalId; 3]>, pub length_m: f32, pub last_portal_pos: WorldPos, pub openness: f32 }

// ---------- Music ----------
/// Owned by the engine: `AudioEngine::load_music(&MusicSet)`, `music()`, `music_mut()`.
impl MusicState {
    pub fn request(&mut self, state: MusicStateId, quantise: Quantise) -> bool; // Immediate, Beat, Bar, SegmentEnd
    pub fn request_in(&mut self, state: MusicStateId, seconds: f32, quantise: Quantise) -> bool;
    pub fn stop(&mut self, quantise: Quantise, fade_ms: u32);
    pub fn stinger(&mut self, stinger: StingerId) -> bool;
    pub fn set_intensity(&mut self, intensity: f32);
    pub fn set_intensity_over(&mut self, intensity: f32, seconds: f32);
    pub fn position(&self) -> Option<MusicPosition>;
    pub fn seconds_to(&self, quantise: Quantise) -> Option<f32>;
}

// ---------- Plugin ----------
pub struct AudioPlugin { pub config: AudioConfig }
impl EnginePlugin for AudioPlugin { /* engine, components, Extract systems, cvars, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum AudioError {
    #[error("no audio output device available")]
    NoDevice,
    #[error("bank {0:?} failed to load: {1}")]
    BankLoad(AssetId, String),
    #[error("unknown sound event {0:?}")]
    UnknownEvent(SoundEventId),
    #[error("audio memory budget exceeded")]
    BudgetExceeded,
}
```

## Data formats and schemas

- **Event source** (`.msnd`, RON): container graph, params, switches, limits, attenuation, bus, optional caption key; schema exported for agents.
- **Cooked `SoundBank`** (`.mbank`): header `{magic "MBNK", version, platform, locale, event_count, media_count}` (`locale` is empty except on dialogue banks), event table, media table (`{id, codec Opus|Adpcm|Pcm (ids in `euc_audio_codec`: 0 PCM16, 1 IMA ADPCM, 2 Opus, 3 reserved, 128–255 platform), channels, frames, loop points, resident|streamed, offset}`), aligned for direct streaming from `.mpak` packages.
- **Media encoding**: Opus 48 kHz (64–160 kbps by category; raw 20 ms packets in `EAM1` with a 1 s seek index, pre-skip and a prepared loop entry, decision record `reviews/apipe08-audio-codec-decision.md` section 9), IMA/MS ADPCM for short high-polyphony SFX, PCM for UI clicks; loudness normalised at cook (−23 LUFS dialogue reference, per-category targets).
- **HRTF sets**: SOFA (AES69) imported to min-phase 128-tap filters on a 2° grid (cooked).
- **Acoustic bake** (High tier v2): per cell `{probe positions, per-probe RT60 per octave band, early reflection directions}` binary.
- **Reverb zones / portals**: components in cells (`ReverbZone { shape, preset, priority }`, portal ids from world-partition interiors).
- **Music** (`MusicSet`, RON, `MUSIC_SET_VERSION` 1): `segments` (`{name, tempo: {bpm, beats_per_bar, changes}, bars, layers: [{media, volume_db, level, fade_in_ms, fade_out_ms}], layer_changes}`), `states` (`{name, segments, end: Loop|LoopFrom|Then|Stop}`), `transitions` (`{from, to, via, fade_out_ms, fade_in_ms}`) and `stingers` (`{name, media, volume_db, quantise, duck_db, duck_attack_ms, duck_release_ms}`). Media are the game's sounds, streamed when they cook to Opus.
- **Lipsync timing**: per dialogue line `{phonemes: [(t_ms, viseme_id)]}` exported for animation.
- **Network**: none owned. Networked sounds are gameplay events that carry `SoundEventId` + tick; `post_at_tick` schedules them.
- **CVars** (prefix `snd.`): `snd.buffer_frames` (256), `snd.max_voices` (256), `snd.hrtf` (bool), `snd.hrtf_voices` (64), `snd.occlusion_rate_hz` (30), `snd.propagation` (by tier: `direct` Low, `portals` Medium, `baked` High and Ultra), `snd.speed_of_sound_cap_ms` (300), `snd.competitive_mix` (bool), `snd.master_db`, per-bus volume cvars, and the cook's `snd.opus_min_ms` (10000), `snd.opus_music_kbps` (128), `snd.opus_ambience_kbps` (96), `snd.opus_dialogue_kbps` (64, mono) and `snd.opus_sfx_kbps` (96). Per-bus volumes, `snd.hrtf`, mono and dynamic range are profile settings. The output device and the microphone (`snd.input_device`) are machine settings. The menu is [player settings](../gameplay/player-settings.md). Night dynamic range must not lift the competitive duck cap.

## Integration points

| Module | Audio consumes | Audio provides |
|---|---|---|
| [platform](../core/platform.md) | `AudioDevice` output and input (enumerate, open, callbacks, hot-plug), thread priority primitives | — |
| [reflection](../core/reflection.md) | `Reflect`, `LocKey` for caption keys | Event schemas |
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem` (decode, voice selection, acoustics jobs), `TickClock` (tick ↔ sample conversion) | — |
| [ecs](../core/ecs.md) | `Extract` schedule (emitter/listener transforms) | `Emitter`, `Listener` components |
| [memory](../core/memory.md) | `Pool<T>`, `MemTag::Audio`, `MemoryBudget` | Budget reports |
| [io-streaming](../assets/io-streaming.md) | `IoRequest` with `Deadline` for streamed media and banks | Prefetch hints for upcoming music/dialogue |
| [asset-pipeline](../assets/asset-pipeline.md) | `Importer`, `Processor` registration | WAV/FLAC/Ogg importers, Opus/ADPCM encoders, bank builder, loudness normaliser |
| [physics](../simulation/physics.md) (via `euc_audio_world`) | `SceneQuery::batch_raycast`, the hit material's `SurfaceType` | — |
| [world-partition](../world/world-partition.md) (via `euc_audio_world`) | Interior cells and portal graphs, `CellState` (bank load/unload) | — |
| [environment](../rendering/environment.md) (via `euc_audio_world`) | `Underwater` component on listener | — |
| [time-weather](../world/time-weather.md) | — (via data: gameplay sets rain and wind from `WeatherState` and `WindField` as global parameters) | — |
| [gameplay-framework](../gameplay/gameplay-framework.md) | Weapon/ability/footstep events, competitive mode flag | `AudioEngine::post`, `post_at_tick`, `GameplayLoudness` type |
| [vehicles](../simulation/vehicles.md) | — (via data: a gameplay bridge sets RPM, load, skid and gear from `VehicleTelemetry` as parameters) | Engine model events (`euc_gameplay::VehicleSounds`, AUD-07) |
| [narrative-cinematics](../gameplay/narrative-cinematics.md) | Dialogue line ids, sequencer audio tracks | Lipsync timing data, line-finished callbacks. Subtitles are narrative's `SubtitleLine`, not ours |
| [behavior](../game-ai/behavior.md) | — | `GameplayLoudness`, the one NPC-hearing output; behavior builds `Stimulus` from it. Behavior reads it through `euc_audio_types` (a downward edge; it never links the mixer) |
| [vfx](../rendering/vfx.md) | — | `SoundEventId` type for `ImpactTable` cues |
| [online-services](../networking/online-services.md) | — (it pushes decoded voice PCM through `push_voice`) | `push_voice`, voice emitters with proximity/radio modes, microphone PCM captured through platform `AudioDevice` |
| [ui-runtime](../gameplay/ui-runtime.md) | — (games post UI sound events and forward caption keys) | `CaptionCue` (caption key and direction), which games forward as `CaptionEvent` |
| [player-settings](../gameplay/player-settings.md) | — (via data: gameplay passes the speech-language setting to `set_dialogue_locale` and volumes as cvars) | — |
| graph-tools (studio) | — (L6 depends on us) | Event and DSP graph assets its `GraphModel` adapters wrap |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor` | RT load, underruns, voices |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `audio.*` commands |

**Interface requests**

- To [platform](../core/platform.md): an audio device API (`AudioDevice` enumerate/open/callback/hot-plug, plus a microphone input stream) and real-time thread priority (MMCSS on Windows, `SCHED_FIFO`/rtkit on Linux, `THREAD_TIME_CONSTRAINT` on macOS). Accepted there as PLAT-D8 primitives.
- To [reflection](../core/reflection.md): `LocKey` for caption keys. Accepted there.
- To [physics](../simulation/physics.md): none. `PhysicsMaterial` carries a stable `SurfaceType`; transmission lives in an audio table keyed by it, as VFX's `ImpactTable` does.
- To [world-partition](../world/world-partition.md): interiors expose a portal graph with open/closed state queries. Answered there: `SpatialQuery::portals` and `portal_openness`.
- README §6 lists `euc_audio_types` as the server-safe sub-crate owning `SoundEventId`, `ParamId`, `GameplayLoudness`. Done.

## Performance budgets

Console-baseline reference (README §2.1). The audio thread is not on the simulation critical path, but a late callback is a glitch, which is worse than a long frame. README §8.1 fixes the default buffer at 256 frames, 48 kHz (5.3 ms). Competitive low-latency mode is 128 frames (2.7 ms). The game-side budget sits inside simulation (≤ 5 ms at 60 fps, ≤ 3 ms at 120 fps) and must stay at the 0.6 ms already stated in How it works.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| RT callback, 256 frames, 128 real voices, HRTF on 64 | ≤ 3.0 ms | 4.5 ms | `bench_rt_callback` on the audio thread |
| RT callback, 128 frames, competitive mix | ≤ 1.5 ms | 2.2 ms | `bench_rt_callback_ll` |
| Game-side work per frame (events, spatial, selection, acoustics submit) | ≤ 0.6 ms | 1.0 ms | Tracy `euc.audio.game` |
| Voice selection, 2,048 virtual, pick 256 | ≤ 0.20 ms | 0.40 ms | `bench_select` (inside the 0.6 ms) |
| Acoustics job, ≤ 64 rays, including the physics query | ≤ 0.20 ms | 0.40 ms | `bench_occlusion`. Over hard limit, next frame halves the ray count |
| One Opus stream, 20 ms of audio, decode on a worker | ≤ 0.15 ms | 0.40 ms | `bench_stream_decode_opus` |
| `post` to samples at the device, 256-frame buffer, local event | ≤ 30 ms | 40 ms | latency marker `euc.audio.event_to_device` |
| Underruns | 0 in a 10-minute PR soak | 0 in a 1-hour soak | `snd.underruns` counter |
| Resident banks + streams + HRTF/IR + DSP state | ≤ 312 MB (256+32+16+8) | 384 MB | `MemTag::Audio` |
| Music start after a prefetch hint | ≤ 100 ms | 250 ms | `bench_music_start` |
| Headphone cue sector, 8 azimuths, enemy shot under own-weapon fire | 8/8 sectors, enemy peak ducked ≤ 3 dB | any miss, or duck > 3 dB | `test_cue_sectors` offline |

A regression that pushes the 256-frame callback over 4.5 ms, or the game side over 1.0 ms, blocks merge. Underruns block merge even when the mean callback time looks fine.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `cpal` | 0.15.x (verify at implementation time) | 1 | v1 device open on desktop, behind `AudioEngine::new` | Device-change glitches; no MMCSS; callback thread is not ours to pin | Delete it once [platform](../core/platform.md) `AudioDevice` is in (requested above, accepted there as a primitive). Why: the RT rules (no alloc, priority, hot-plug) are not what a portable crate guarantees |
| `rubato` | — | — | Replaced by `euc_audio_codec`'s in-house scalar windowed-sinc resampler (decision record Addendum A): run-time SIMD dispatch in rubato made cooked bytes vary by CPU | — | — |
| libopus via `opus` =0.4.0 / `opusic-sys` =0.7.5 | libopus 1.6.1 (pinned) | 0 | Opus encode (cook) and decode (run time), in `euc_audio_codec` | C, built by cmake; scalar so cooked bytes do not depend on the CPU; no wasm32 build | Keep behind `euc_audio_codec`; no engine `unsafe`. Re-evaluate a pure-Rust decoder (opus-rs, ropus) by the decision record's criteria at v2 or when a web target is scheduled |
| `rustfft` | latest stable | 0 | Partitioned HRTF convolution | Fine at 64 voices if partitions stay 64 samples | Keep |
| Wwise, FMOD, `kira`, `fundsp` | — | Reference | Event model, buses, music. Not linked | Commercial SDKs, or not real-time and not our voice counts | Do not depend. The `.msnd` schema is the authoring model |

Source import (WAV in-house; FLAC, Ogg Vorbis and MP3 through `symphonia`, MPL-2.0, unmodified, asset pipeline only) is the asset pipeline's. No GPL in the process. Opus (libopus, BSD-3-Clause) is wrapped by `euc_audio_codec`, which does not re-export its types.

## Everything needed to be fully operational

- **Platform device path**: v1 may use `cpal`. v2 uses `AudioDevice` (enumerate, open, callback, hot-plug, real-time priority). P6 adds its input stream for the microphone. Linux CI needs rtkit or `CAP_SYS_NICE`, or the RT benches run only on the bare-metal runner and fail closed there.
- **Banks**: a P1 bank (the toss, the call, the crowd, UI), a P3 weapon bank with four distance bands and four environments, a P4 vehicle loop set, a P5 music graph, a P6 voice-chat test tone.
- **HRTF set**: one MIT-licensed KEMAR (or equivalent) SOFA file, cooked to the 128-tap grid. Licence file sits next to the asset. Personalised HRTF is v3 and out of the P1 budget.
- **Offline renderer**: the mixer run on a calling thread with a fixed sample clock, used by golden tests and `audio.capture`. It does not open a device.
- **`VoicePcm` push**, the shape [online-services](../networking/online-services.md) asked for: samples, speaker entity, `WorldPos`, 48 kHz. `AudioEngine::push_voice` copies into a preallocated ring. P6.
- **Graph editor** for `.msnd` and DSP: graph-tools (studio), not this crate. Its L6 adapters map our graph assets to `GraphModel`.
- **Acoustic bake** (P5 High tier): a cook processor writing the per-cell probe blob named in Data formats. GPU acoustics are v3.
- **Server CI check**: `cargo build -p euc_dedicated --no-default-features` links `euc_audio_types` and does not link `euc_audio`.
- **Docs**: rustdoc on `DspNode` stating the RT rules; `AGENT.md` with the invariants below.

### Definition of done (v1, P1)

- [ ] A headless offline render posts one event and writes a WAV.
- [ ] Device callback runs 10 minutes at 256 frames with zero underruns on the CI machine's default output (or the offline path if the runner has no device, recorded as such).
- [ ] Virtual voice count never exceeds 8,192 and real voices never exceed the cvar.
- [ ] RT callback does not allocate: a test allocator aborts the process on `alloc` during `process`.
- [ ] `euc_audio_types` builds with no dependency on the mixer, math SIMD, or `cpal`.
- [ ] P1 plays the toss, the call and the crowd through `post` only. No file paths in gameplay code.

P3 stays the competitive-cue bar: distance bands, the 3 dB duck cap, occlusion, and the 30 ms marker. Roadmap v2 is P5 (portal propagation, baked probes, and `MusicState`). P6 adds `push_voice`. v3 (P7) adds GPU or baked propagation on the High tier inside the same RT cap.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Limit groups, steal policies, cooldown, virtual resume position, snapshot blend, distance-band switch, dialogue bank locale pick, caption cue per captioned instance | 100% of those behaviours |
| Golden | Offline render of the P1 bank and the P3 weapon bank, per platform | Bit-identical WAV against the approved file on that platform (same build, same platform). Native only: browser Opus decode is the browser's, not bit-identical to native and possibly different between browsers, so a browser WAV is never approved as a golden |
| Cue | `test_cue_sectors` | 8/8 sectors; duck ≤ 3 dB |
| Property | Random `post` / `stop` sequences | Real voices ≤ `snd.max_voices`; no instance past its limit group; no panic |
| RT safety | Callback under a test allocator | Zero allocs, zero locks taken (lock count instrumented in debug) |
| Occlusion | Fixture world, one wall, one door | Closed door: low-pass and gain drop; open door: portal path length within 1 m of the nav distance |
| Music | Tempo map at 120 BPM, transition requested mid-bar | Transition starts on the next bar, sample-accurate within one block (64 frames) |
| Server | Dedicated-server build | Links `euc_audio_types` only |
| Perf | Budget table | Hard limits block merge; > 5% callback regression blocks merge |
| Soak | 1 hour, 200 emitters, music streaming, device idle | 0 underruns; `MemTag::Audio` flat after warm-up (±4 MB) |
| Fuzz | `.msnd` loader and the cooked bank header | 1 CPU-hour per night, zero crashes |

Golden files are regenerated only with a human approval. An agent that "updates the golden" to go green has failed the task.

## Implementing with AI

### Task slicing (in order)

1. **`euc_audio_types`**: `SoundEventId`, `ParamId`, `GameplayLoudness`. Gate: the server build check.
2. **Offline mixer**: fixed clock, silence, one bus, WAV out. Gate: golden of a sine through the limiter.
3. **SPSC queues and the device callback** (`cpal` allowed). Gate: 10-minute underrun test; alloc abort test.
4. **Voices**: virtual table, selection, 10 ms fades. Gate: `bench_select` and the property test.
5. **Events and banks**: `.msnd` load, random/switch containers, limits. Gate: weapon-graph unit test, fuzz on the loader.
6. **Decoders** (ADPCM, Opus) on kernel jobs. Gate: `bench_stream_decode_opus`, ring stays ≥ 200 ms ahead in the soak.
7. **Spatial**: attenuation, VBAP, Doppler. Gate: golden stereo of a circling emitter.
8. **HRTF** for the nearest 64. Gate: cue-sector test.
9. **`euc_audio_world`**: `AcousticQuery` over a fake physics world first, real `SceneQuery` second. Gate: door fixture.
10. **Competitive mix rules**. Gate: duck measurement.
11. **`MusicState`** (P5). Gate: bar-quantised transition.
12. **`push_voice` and microphone** (P6). Gate: a tone plays at the speaker's position; captured mic PCM reaches a test sink at 48 kHz.
13. **Agent surface and capture**. Gate: `audio.capture` matches the offline golden.

### Context to give agents

This doc's How it works, API sketch, and the budget table. For task 9, the physics `SceneQuery::batch_raycast` signature and nothing else from the solver. For task 12, the online-services `VoicePcm` note (48 kHz PCM, speaker, position). Do not give them a Wwise project.

### Invariants to put in every prompt

1. The RT thread does not allocate, lock, call IO, touch the ECS, or panic.
2. Decoding and acoustics run on kernel jobs, never inside the device callback.
3. Gameplay posts `SoundEventId`. It does not pass file paths.
4. NPC hearing reads `GameplayLoudness`, never a tap of the mixed bus.
5. Servers link `euc_audio_types` only.
6. Own-weapon ducking of an enemy cue stays ≤ 3 dB in the competitive snapshot.
7. Voice counts stay inside `snd.max_voices` and the 8,192 virtual cap.
8. `unsafe` only in the decoder and the device backend, each with `// SAFETY:`.

### Known traps for agents

- Decoding Opus inside the callback because the ring was empty. That is an underrun to report, not a place to decode.
- Using `Mutex` around voice state shared with the RT thread.
- Randomising pan on footsteps or gunshots. Competitive cues are deterministic in direction.
- Importing `euc_audio` from a server crate. The types crate exists so this fails CI.
- Updating a golden WAV to silence a real mix change.
- Running physics queries from the audio thread.

### Human review required

The RT callback, any new `unsafe`, the competitive duck and distance-band rules, HRTF licence, and any change to the golden set. A budget relaxation is a human decision.

## Agent surface

`AudioSurface` (`euc_audio`, feature `tools`) is registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the `audio` namespace. It runs a headless engine of the server's own: it opens no device and renders only when a tool asks (`audio_mix`, `audio_capture`), on the calling thread. Banks load from the project as the game client loads them: a bank's events play `<media>.wav` from the bank's folder. Paths are relative to the project root and cannot leave it. Reads need `world.read`; loading banks, posting, stopping, parameters and advancing the mix need `world.write` and are audited; `audio_capture` needs `capture`; `audio_golden_compare` reads project files and needs `asset.read`. Captures are written to `.eucalyptus/captures/audio/` (`AUDIO_CAPTURE_DIR`); a capture renders the next frames of the same mix, so it advances the mix as `audio_mix` does. Durations are in milliseconds (`ms`, at most 60,000).

| Tool | Input | Output | Side effects |
|---|---|---|---|
| `audio_load_bank` | `{bank}` | `{bank, events, media}` | Loads a bank and its WAVs into the engine |
| `audio_post` | `{event, params?}` | `{event, instance, played}` or `{event, played: false, reason}` | Starts an event in 2D |
| `audio_stop` | `{instance, fade_ms?}` | `{instance, fade_ms, stopping}` | Stops one playing instance |
| `audio_set_param` | `{param, value, instance?, interp_ms?}` | `{param, value, interp_ms, instance, scope}` | Instance parameter, or global without `instance` |
| `audio_mix` | `{ms?}` | `{ms, frames, peak, stats}` | Renders and drops the next `ms`, so voices advance and end |
| `audio_list` | — | `{banks, events, buses, voices}` | None |
| `audio_stats` | — | `{real_voices, virtual_voices, instances, max_real_voices, max_virtual_voices, frames_rendered, media_bytes, posts_refused, voices_stolen, voices_dropped}` | None |
| `audio_capture` | `{ms?}` | `{path, ms, frames, channels, sample_rate, bytes, peak, rms}` | Records the next `ms` of the mix to a 16-bit WAV under the capture directory |
| `audio_golden_compare` | `{wav, golden, tolerance_db?}` | `{match, within_tolerance, same_format, wav, golden, frames_compared, differing_samples, first_difference_frame, first_difference_ms, peak_db_error, rms_db_error}` | None. `match` is a bit-compare, meaningful on one platform; across platforms read `peak_db_error` against `tolerance_db` |

Not served yet: `audio_snapshot` (mix snapshots come with AUD-26), a tool for music (AUD-26), `audio_push_voice` (AUD-09, P6), 3D posts at an emitter, posts at a tick, and the engine of a running game or session (the tools reach only the server's own headless engine).

An `audio_invariants` tool exposing the eight invariants above is not served yet.

## Evolution path

Roadmap §4: v1 at P1 (this doc's 2D mixer), 3D at P2, gunshot readability at P3, vehicles and propagation at P4, v2 at P5 (acoustics and adaptive music), voice playback at P6, v3 at P7. The header matches that table. P3 stays the competitive-cue bar; it is not v2.

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1 | Offline and device mixer, events, buses, limiter, 2D, `cpal` allowed | A 3D game (P2) |
| v1.x | P2 | Attenuation, VBAP, Doppler, streaming decode | The P3 mission needs direction under fire |
| cue bar | P3 | HRTF for 64 voices, distance bands, 3 dB duck cap, direct-path occlusion, 30 ms marker. Competitive-cue bar, not roadmap v2 | Driving and interiors need vehicles and doors |
| v1.x | P4 | Vehicle loops from `VehicleTelemetry` parameters, early portal path | City scale needs music and baked tails |
| v2 | P5 | `MusicState`, reverb zones, baked probe descriptors, native `AudioDevice` | Voice playback ships with the P6 sessions |
| v2 voice | P6 | `push_voice`, proximity and radio | Flagship High tier wants propagation beyond portals |
| v3 | P7 | GPU or higher-order baked propagation, still inside the RT cap; personalised HRTF only if a licence and a calibration flow exist | — (10-year target) |

Leaving `cpal` in past P3 is a trigger of its own: any underrun attributed to device change, or a missing real-time priority, moves the device backend onto platform immediately.

## Risks and open questions

- **`cpal` glitches.** Mitigation: offline tests do not use it; the device soak is the gate; platform `AudioDevice` is the replacement and is already accepted there as a primitive.
- **Linux real-time priority** denied in CI containers. Mitigation: same rule as platform. The bare-metal runner fails closed. Other runners record the skip.
- **HRTF data licence.** Mitigation: one MIT set, licence file in-tree, no scraped SOFA files. Personalised HRTF stays an open question for v3.
- **Physics ray cost.** Mitigation: round-robin, 64 rays per frame, halve the count when the job exceeds 0.40 ms. Never query from the RT thread.
- **Server link.** Mitigation: `euc_audio_types` and a CI build that fails if the mixer is linked.
- **MPL crates.** `symphonia` is allowed only in the asset pipeline's importers (deny.toml wrappers). Review rejects it anywhere else, and rejects patched MPL files.
- **Loudness wars versus cues.** Mitigation: the competitive snapshot and `test_cue_sectors`. A mix change that fails that test does not land, golden or not.
- **Open question: long-form codec** (raised by AUD-01; a person decides with APIPE-08). This spec names Opus as the compressed codec (What to build, Data formats, `bench_opus`), while APIPE-08's steps say Ogg Vorbis if a Rust encoder with an allowed licence exists, otherwise QOA. Opus is BSD-3 but C over FFI; Vorbis encoders in Rust bind libvorbis, also C; QOA is hand-written with no dependency at about twice Opus's size for music. Separately, this spec bans `symphonia` (MPL-2.0) while the asset-pipeline spec allows it, and `engine/deny.toml` allows MPL-2.0, so cargo-deny would not catch it. The AUD-01 design review leans to Opus, with QOA as the fallback if a C toolchain is rejected. Whichever is chosen implements `StreamDecoder` and adds a `MediaCodec`.
  - **Resolution (delegated review, 2026-10-25):** Opus. libopus 1.6.1 encodes in the cook and decodes at run time, through the new L0 crate `euc_audio_codec` (`opus` =0.4.0 over `opusic-sys` =0.7.5, BSD-3-Clause, scalar float build, needs cmake). Short sounds stay PCM16 or IMA ADPCM; QOA is not added. `symphonia` is allowed only as the asset pipeline's importer (MPL-2.0 is allowed by README §7.2 and `deny.toml`), and this spec's ban is removed. See `reviews/apipe08-audio-codec-decision.md`. Ollie marks this Decided.
- **Open question**: GPU acoustics (v3) need an rhi feature. This crate should consume a baked blob first. A GPU path is a render feature that writes the same probe struct, not a second propagation model.
- **Proposed**: no new module. `euc_audio_types` and `euc_audio_world` are the sub-crates the header and README §6 already name.
- **Open question: games without libopus** (AUD-12).
  - **Resolution (delegated review, 2026-10-30):** `opus` is a default feature of `euc_audio_codec`, `euc_audio`, `euc_asset_pipeline` and `euc_client`; a game opts out with `default-features = false` and `snd.cook_opus: false`, so dev and packaged cooks agree, and Opus media meeting a build without the feature is an error naming both. `opus` means decode and `encode` means encode, so a later pure-Rust decoder (APIPE-08 follow-up 1) changes no names. See `reviews/2d-engine-recommendations-decision.md`. Ollie marks this Decided.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| AUD-D1 | One RT thread per device, priority above workers | A glitch is not a dropped frame | Mixing on a kernel job |
| AUD-D2 | SPSC queues, no alloc on that thread | Priority inversion and heap locks show up as clicks | `Mutex<Voice>` shared with the callback |
| AUD-D3 | Gameplay posts events, not files | Agents and designers share one schema | `play("gun.wav")` in gameplay |
| AUD-D4 | Virtual voices, 256 real | Thousands of emitters, a few hundred decoders | One voice per emitter |
| AUD-D5 | `euc_audio_types` is what servers link | README §7.1: server builds exclude `euc_audio` | Cfg-stripping the mixer crate |
| AUD-D6 | NPC hearing uses `GameplayLoudness` | Hearing must be deterministic and identical on the server | An FFT of the mixed output |
| AUD-D7 | Competitive cues beat realism; own gun ducks enemy cues by at most 3 dB | Direction under fire is the product | A purely physical mix |
| AUD-D8 | Acoustics run on kernel jobs | The callback cannot wait on a raycast | Rays inside `DspNode::process` |
| AUD-D9 | `cpal` only until platform `AudioDevice` exists | P1 needs a device; P3 needs a thread we control | Writing WASAPI in this crate and bypassing platform |
| AUD-D10 | Propagation tiers (direct, portals, baked) | One model does not fit Low through Ultra, and the RT cap does not move | Always-on ray-traced acoustics |
| AUD-D11 | Opus via libopus for long-form media, one wrapper (`euc_audio_codec`), scalar build | Best quality per bit at the mixer's 48 kHz; one mature implementation for cook, run time and voice | Vorbis (C encoder, stale decoder, worse per bit); QOA (2.4–3.2× larger); pure-Rust Opus today (immature) (delegated review 2026-10-25) |
| AUD-D12 | `symphonia` only in the asset pipeline's importers | MPL-2.0 is allowed; run-time decoding is the engine's own | Banning it outright; linking it at run time (delegated review 2026-10-25) |

