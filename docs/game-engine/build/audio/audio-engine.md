# Audio engine build spec (`euc_audio`)

| | |
|---|---|
| Module spec | [audio/audio-engine.md](../../modules/audio/audio-engine.md) |
| Crates | `euc_audio` (L2), `euc_audio_chip` (L2), `euc_audio_codec` (L0), `euc_audio_types` (server-safe), `euc_audio_world` (L3 adapter, AUD-05) |
| Level now | v1.x (P2 3D) with most of the P3 cue bar in `cue.rs` |
| Next level | server-safe types and the chip synth split (M0, M1), streaming decode and world acoustics for the 3D slice (P3a), vehicles (P4), v2 (P5), voice (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 7,696 lines, 45 tests. `engine.rs` (events, banks, containers, limits, voices, stealing,
  parameters, buses, `post_at_tick`), `rt.rs` (allocation-free renderer, lock-free queue,
  checked by `tests/rt_alloc.rs`), `spatial.rs` (attenuation, absorption, cones, Doppler, panning to
  stereo, 5.1, 7.1.4, headphones), `cue.rs` (HRTF parameters, distance bands, duck cap,
  occlusion rays, latency markers), `device.rs` (cpal, feature `device`, on by default).
- `euc_audio_chip` holds the Game Boy-style synth and song player a 2D game was built on, moved out
  of `euc_audio` (AUD-03) so the core mixer has no retro-synth code.
- Only `euc_client` and games depend on `euc_audio`; servers send sound events through gameplay
  without the mixer, but there is no server-safe types crate yet.
- **Missing:** vehicle loops, reverb zones and baked acoustics, voice
  chat. Settings: 24 keys, 20 live. (Since built: `euc_audio_types`, ADPCM and Opus with
  streaming (AUD-01, APIPE-08), `euc_audio_world` with an `AcousticQuery` over physics (AUD-05), and music
  that follows the game (AUD-08).)
- AUD-04 (done): `capture.rs` (`capture`, `encode_wav16`), `AudioEngine::voices`, and engine-mcp's
  `audio_*` tools over a headless engine.

## Work packages

### AUD-02 Server-safe audio types

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | — | done |

**Goal.** `euc_audio_types` holds `SoundEventId`, `ParamId`, `SwitchId` and `GameplayLoudness`, with
no mixer or device code, so gameplay and servers name sounds without linking the mixer.

**Read first.** Module spec crate list; `src/event.rs` and `src/lib.rs` for where the ids live now.

**Change.** New crate `engine/crates/audio/euc_audio_types` at L0 or L1 (the lowest layer its
dependencies allow; it needs only `euc_reflect` if anything). `euc_audio` re-exports the types.
Add it to `LAYERS`, the workspace and its `[package.metadata.euc]` side as `shared` (BUILD-01).

**Tests.** Id round trips; `cargo tree -p euc_audio_types` has no `cpal`.

**Done when.** `cargo test -p euc_audio_types -p euc_audio`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- check-server` once BUILD-02 lands; `cargo run -p xtask -- ci`.

**Review.** No behaviour change; ids hash the same as before.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B4, with the architect's sign-off (delegated) for the `("euc_audio_types", 1)` row and the licence-owner's (delegated); record `reviews/done-sweep/AUD-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### AUD-03 Move the chip synth into its own crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** `chip.rs` and `sequencer.rs` move to `euc_audio_chip` (L2), which depends on `euc_audio`
for media loading, so the core mixer has no retro-synth code (RFC-002 "when touched" item).

**Read first.** `src/chip.rs`, `src/sequencer.rs`, `load_chip_song` in `src/engine.rs`.

**Change.** Move the code and tests; `load_chip_song` becomes `euc_audio_chip::load_song(&mut AudioEngine, ..)`.
Add the crate to `LAYERS`, the workspace and the module spec's crate list.

**Tests.** Every moved test passes.

**Done when.** `cargo test -p euc_audio -p euc_audio_chip`;
`cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** No behaviour change: chip render goldens identical.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B5, with the architect's sign-off (delegated) for the `("euc_audio_chip", 2)` row and the `("euc_audio_chip", "euc_audio")` edge, and the licence-owner's (delegated) with the AUD-14 filing; record `reviews/done-sweep/AUD-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### AUD-04 Agent surface and capture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `audio.*` tools (list voices and buses, post an event, read stats) and `audio.capture`,
which records the mix to WAV in headless runs.

**Tests.** Contract tests; `capture_matches_offline_golden`.

**Done when.** `cargo test -p euc_audio -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Capture runs off the real-time thread.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-c.md` C1 (sample, passed), with AUD-18 filed; record `reviews/done-sweep/AUD-04.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### AUD-01 Compressed decoding and streaming

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Media can be ADPCM (decoded in the mixer, cheap), and a codec-agnostic `StreamDecoder`
path (kernel jobs, ring at least 200 ms ahead) streams music and long ambiences instead of keeping
them in memory as PCM. APIPE-08's long-form codec plugs into that path.

**Read first.** Module spec task slicing step 6; `src/ring.rs`.

**Tests.** `adpcm_round_trip_snr`; the soak test keeps the ring ≥ 200 ms ahead; decoder bench row;
the allocation test still passes.

**Done when.** `cargo test -p euc_audio`; `cargo run -p xtask -- ci`.

**Review.** Decoders never run on the device thread except ADPCM.

Accepted deviations (delegated review, `reviews/done-sweep/conformance-ruling-2.md` C1): the codec
comes from the media header; rings are allocated per stream at voice start on the game thread
(capped by `snd.max_streams`), not set aside up front; `stream_min_lead_ms` is one minimum across
streams.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/conformance-ruling-2.md` C1 to C7, with the licence-owner's confirmation (delegated) for the audio codecs, and AUD-15 filed; conformance record `reviews/done-sweep/AUD-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### AUD-05 World acoustics adapter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | AUD-02 | done |

**Goal.** `euc_audio_world` (L3) syncs listener and emitters from the ECS and implements
`AcousticQuery` over physics' `SceneQuery`, so occlusion uses real geometry.

**Read first.** Module spec task slicing step 9; `cue.rs` (`occlusion_rays`, `combine_rays`).

**Tests.** Against a fake physics world first, then the door fixture with real `SceneQuery`.

**Done when.** `cargo test -p euc_audio_world`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Raycasts are batched and gathered outside the mixer.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-a.md` A6, with AUD-16 filed for the review's follow-ups; record `reviews/done-sweep/AUD-05.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### AUD-06 Finish the competitive cue bar

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | AUD-05 | done |

**Goal.** The P3 cue bar holds in the slice: HRTF for the nearest 64 voices, distance bands, 3 dB
duck cap, direct-path occlusion, a 30 ms marker. Gate: the cue-sector test and the duck measurement.

**Tests.** `cue_sector_identified_under_fire` (headless bots); duck measurement.

**Done when.** `cargo test -p euc_audio -p euc_audio_world`; `cargo run -p xtask -- ci`.

**Review.** No setting turns cues off in the competitive profile.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B8 (sample, passed); record `reviews/done-sweep/AUD-06.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### AUD-07 Vehicle engine and tyre loops

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-07 | done |

**Goal.** A game names a bank and hears its vehicles: an engine that rises with its speed and its load through 4 to 12 loops, tyres that roll and
skid by the surface, gears and horn. Today a `ParamBinding` drives a whole event, so an event cannot fade from one loop to the next, and each
game writes the bridge from `VehicleTelemetry` itself.

**Read first.** `euc_audio/src/event.rs`, and `flatten`, `pick`, `mix_for` in `src/engine.rs`; `euc_vehicles/src/telemetry.rs`; the module spec's item 15 and its
integration row for vehicles; `euc_audio_world::AudioEmitter`.

**Change.**

1. **`ContainerNode::Blend { param, children: Vec<(f32, ContainerNode)>, follow_pitch }`** (`euc_audio`). Every child plays, and the two whose places lie on either
   side of the parameter are heard, at equal power; the first and the last hold beyond their ends. With `follow_pitch` a child is also pitched by the parameter over
   its place, so a loop recorded at 3,000 rpm turns at 3,300 as the engine does, between a half and twice. Blends nest: load over rpm. A child that is not heard has no
   audibility, so it is a virtual voice, keeps its place in time and takes none of the 256 real ones. A bank is refused if places are not finite, rising
   and, with `follow_pitch`, positive, or if the event does not declare the parameter.
2. **`SoundSink`** (`euc_audio_types`): `post`, `post_faded`, `set_param`, `set_switch`, `stop`, `is_playing`, by ids only. `AudioEngine` implements it. `EventInstance` and
   `AudioEmitter` move there too, so a server and a test need no mixer.
3. **`VehicleSounds`** (`euc_gameplay`, feature `vehicles`). `VehicleSoundSet` is a RON file of its own, never part of a `VehicleDesc`: the events for the engine, rolling, skidding,
   the horn and a gear change, any of which may be absent, and how far it is heard (150 m). The resource `VehicleSoundSets` holds them by model, and the names of the surfaces.
   `VehicleSounds::update(world, listener, dt, sink)` runs once a frame on the client, before `AudioWorld::update`: it sounds the nearest `gameplay.vehicle_sounds_max` (24) in reach,
   with a margin of 10 % so that two at the edge do not take turns, and gives each an `AudioEmitter`. It sets `vehicle.rpm`, `vehicle.load`, `vehicle.speed`, `vehicle.skid` (the worst
   wheel's sliding speed) and `vehicle.immersed`, each eased over 60 ms; the load is 0 while it shifts. An engine that stands for 0.5 s is quiet. Tyres sound from 0.5 m/s and stop
   under 0.25. The surface under most wheels is the emitter's switch `surface`; after 0.2 s on another one the tyres' loops are posted again over 100 ms, as an event reads its
   switches when it is posted. A loop that was refused or stolen is tried again once a second. The game's `VehicleSoundState` turns the engine off and blows the horn. It works on
   telemetry alone, so it is the same for one's own vehicle, others' and computer drivers'; one on a path has only its tyres. It allocates nothing once its vehicles are known.
4. **Guide.** A section in "Driving", with a bank to copy, and a row in "Audio".

**Tests.**

| What | Bound |
|---|---|
| A sweep of the parameter over 6 loops of noise | the summed power within 1 dB of one loop's at each of 200 steps |
| `follow_pitch` on a loop of a 100 Hz tone placed at 3,000, at 1,500, 3,300 and 6,000 | 50, 110 and 200 Hz, within 0.5 % |
| 12 loops | at most 2 real voices per blend, 4 for load over rpm |
| A loop that comes back after 2 s | in its place in time, no click: no step between samples over the loop's own |
| Bad banks | refused, naming the event |
| 100 vehicles in reach | 24 sound, the nearest; one that crosses the edge to and fro by 1 m does not start and stop |
| A drive in the example car through its gears | rpm and load as telemetry has them; one gear sound a shift; the skid loop only while a wheel slides |
| Another player's car, through `show_vehicle` | rpm as shown, a gear sound for each change of gear |
| Onto gravel | the tyres' loops once more with its switch; a strip crossed in 0.1 s changes nothing |
| Refused, stolen | tried again once a second |
| Another model on the same vehicle | the new one's sounds, no gear sound |
| A gear change overtaken by the next, or its vehicle out of reach | stopped; one is never heard without its vehicle |
| A post that fades in and an eased parameter, with two updates a block, near and at 100 m | half way after about half the time |
| Engine off, a vehicle despawned (in a gear change too), the listener gone | its loops stop; none is left |
| Through the mixer, in the guide's bank | heard, quieter far off, silent with its bus stopped, nothing left when it is gone |
| `VehicleSounds::update` with 400 vehicles | under 0.1 ms, no allocation once warm |

**Not in it.** The portal path, which has nothing to do with vehicles: AUD-34. Granular playback of a recorded sweep: loops come first, and it needs a recording to judge
by (AUD-35). Sounds themselves: the engine has none, and a game brings its bank. Wind, and a hull in water, which a game can bind to `vehicle.speed`.

**Spec.** Item 15; evolution path v1.x (P4).

**Built (2026-12-27).** As above. Measured in a cloud container, release: `bench_select` (2,048 voices, 128 engines whose speed changes each update) 0.18 ms against its 0.20;
`VehicleSounds::update` with 400 vehicles 0.013 ms (`vehicle_sounds_alloc --bench`; no baseline row). Decision Maker's ruling (delegated): `reviews/aud07-ruling.md`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-27) with its five fixes in, for when the merge checks pass.

**Limits.** One listener, so in split screen the vehicles near it. Loops that are copies of each other rise by up to 3 dB half way. Surfaces are named by the game, as
`SurfaceType` is a number. Beyond 50 m a sound starts late, as far as it is away, so the tyres pause for up to 0.3 s when the surface changes there.

### AUD-08 Music that follows the game

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | — | review |

**Goal.** A game says what is happening (a state, an intensity, a one-off event) and the music
follows in time: layers fade in and out, changes wait for the beat or bar, and stingers play over
the top.

This WP was one outline with reverb zones, baked acoustics, mix snapshots and the native device.
None of those is needed for music, and music needs nothing of AUD-07, so they are now AUD-26, which
keeps the dependency (since AUD-07's split, on AUD-34), and AUD-08 is the music alone.

**Read first.** Module spec, Adaptive music and the Music rows of Data formats and Testing;
`engine.rs` (`update_voices`, `try_post`), `rt.rs` (`start`, `render_voice`), `stream.rs`.

**Change.** `euc_audio/src/music.rs` (new), `engine.rs`, `rt.rs`, `stream.rs`; the ids in
`euc_audio_types`; `euc_client/src/audio.rs`; the guide's audio page.

**API.**

```rust
// euc_audio_types
pub struct MusicStateId(pub u32); pub struct StingerId(pub u32); // from_name, as ParamId
// euc_audio
pub enum Quantise { Immediate, Beat, Bar, SegmentEnd }
pub struct MusicSet { version, name, segments, states, transitions, stingers } // RON
impl MusicSet { from_ron, to_ron, media, validate }
impl AudioEngine {
    pub fn load_music(&mut self, set: &MusicSet) -> Result<(), AudioError>;
    pub fn unload_music(&mut self);
    pub fn music(&self) -> &MusicState;
    pub fn music_mut(&mut self) -> &mut MusicState;
}
impl MusicState {
    pub fn request(&mut self, state: MusicStateId, quantise: Quantise) -> bool;
    pub fn request_in(&mut self, state: MusicStateId, seconds: f32, quantise: Quantise) -> bool;
    pub fn stop(&mut self, quantise: Quantise, fade_ms: u32);
    pub fn stinger(&mut self, stinger: StingerId) -> bool;
    pub fn set_intensity(&mut self, intensity: f32);
    pub fn set_intensity_over(&mut self, intensity: f32, seconds: f32);
    pub fn intensity(&self) -> f32;
    pub fn state(&self) -> Option<MusicStateId>;
    pub fn segment(&self) -> Option<&str>;
    pub fn pending(&self) -> Option<Option<MusicStateId>>;
    pub fn position(&self) -> Option<MusicPosition>; // bar, beat, phase
    pub fn seconds_to(&self, quantise: Quantise) -> Option<f32>;
}
// euc_client
impl Audio { pub fn load_music(&mut self, content: &Content, file: &str) -> Result<MusicSet, String>; }
```

**Tests.** `a_change_asked_for_mid_bar_starts_on_the_next_bar` (the gate: 120 BPM, to the sample);
beat, segment-end and immediate changes; segments follow without a gap; intensity fades without a
step, across a loop too; stingers land on the beat and duck; layers stay in phase when streamed,
starved of voices and through stalls; the allocation test plays music; the set's reader is fuzzed.

**Settings.** None.

**Done when.** `cargo test -p euc_audio -p euc_audio_types -p euc_client`;
`cargo run -p xtask -- ci`.

**Review.** The audio thread still never allocates, locks or decodes; a mix without music is bit
for bit what it was; no game's names in the format.

**Built (review).** `euc_audio/src/music.rs` holds the authored `MusicSet` (states of segments, segments of
layers with a tempo map, transitions with an optional segment between, stingers) and `MusicState`,
which plans on the game thread and starts voices on exact frames ahead of time: a change is handed
over 0.2 s before its line, so a game can still change its mind, and the next segment 0.5 s before,
so its streams are open. A game that updates rarely plans further ahead. On the audio thread a
voice gained an optional `Level` (two straight fades worked out from the frame number, the same
struct both threads use) and, with it, a lock to the clock: a music voice that starts late, comes
back from being virtual or whose stream runs dry skips to where it should be, so layers cannot
drift. Music voices are always real, silent layers included. Layers play on `music.score` and
stingers on `music.stinger`, two buses under `music`. Streams of layers that open together ahead
of time take turns at their first fill when there is no job system, one a frame. Tests are in
`music_tests.rs`, `rt_alloc.rs` (`follow_music`), `fuzz.rs` (`audio_music`) and `euc_client`'s
`audio.rs`. Deviations from the module spec's sketch, which is updated: `MusicState` belongs to
the engine rather than being an ECS resource, because `euc_audio` has no ECS sync; a stinger's
quantise is authored with it. Limits: crossfades are straight lines, not equal power; the duck
under a stinger moves with the game's updates; a stream of a layer still counts against
`snd.max_streams`; there is no agent tool for music yet (AUD-26).

**Ruling (Decision Maker, by delegation, 2026-12-23, on `f720972a6`).** (1) The split of AUD-08 and
AUD-26, with AUD-09 on AUD-26: approved. (2) The module spec design (engine-owned `MusicState`,
authored stinger quantise, `MusicSet` RON version 1, the public API): approved with changes to the
guide, made. (3) The real-time change in `rt.rs`, `engine.rs` and `stream.rs`, reviewed as the
spec's human-review item: approved with one change. It does not allocate, lock, decode or panic,
and the mix without music takes the old path. Required before `done`, and made, each with a test:
a layer's fade is not put off by each new intensity (`a_moving_intensity_is_heard_as_it_moves`); a
state's own ending does not block a request (`a_request_replaces_a_state_s_own_ending`); a stinger
shorter than its release still ducks (`a_short_stinger_ducks_too`); a stream's lead counts only
once its voice has started (`streams_opened_ahead_keep_the_lead_figure_honest`). Any further
change to `rt.rs` goes back for review.

### AUD-09 Voice playback and microphone

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | — | review |

**Scope.** `push_voice`, proximity and radio voice, microphone capture at 48 kHz.

**Built (review).** It did not need AUD-26 (the music and snapshot work), so that dependency is gone.
- `euc_audio`: `MicStream` (a device, or `fed`), `SoundSource::lead_ms`, `list_input_devices`, `snd.input_device`;
  `snd.voice_db` is read.
- `euc_audio_codec`: feature `voice`, with a check of a packet's shape before libopus sees it, and that check alone without
  libopus for the server.
- `euc_voice_client`: `VoiceChat`, its jitter buffer and its settings.
- `euc-package --microphone-use` writes `NSMicrophoneUsageDescription`, without which macOS ends the game.

**Changed from the scope.** No `push_voice`: a speaker is a `SoundSource` the mixer pulls from. Proximity voice is a voice
placed at an emitter; who is near is not chosen (ONLN-09). No radio filter.

**Tests.** `euc_audio` (`mic`), `euc_audio_codec` (`voice`), `euc_voice_client`: `playout` and `tests/chat.rs`, which runs
microphones to speakers over a conditioned loopback: a local network heard after 66 ms, one 75 ms away after 216 ms with at
most 8 of 400 pieces of 10 ms silent. By hand: encoding 20 ms takes 0.09 ms, decoding 0.02 ms (cloud machine).

**Found.** A stopped voice whose stream had run dry never ended, and held its place in the mixer: fixed in `rt.rs`, with a test.

**Decided (the Decision Maker).** `reviews/voice-ruling.md`.

**Before `done`.** Speak into a real microphone on Windows and macOS and hear it on another computer; pull the microphone
out while speaking.

**Spec.** Task slicing step 12.

### AUD-10 v3: higher-order propagation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | AUD-09 | todo |

**Scope.** GPU or higher-order baked propagation within the RT cap.

**Spec.** Evolution path v3.

### AUD-11 Move the `audio_*` agent surface into `euc_audio`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Scope.** The `audio_*` tools live in `euc_engine_mcp/src/audio.rs` today. Move them into `euc_audio`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_audio --features tools -p euc_engine_mcp`: `agent_surface::tests::load_post_list_and_capture` and `readers_cannot_post_or_capture` in `euc_audio`, and `every_tool_keeps_its_contract` in `euc_engine_mcp/tests/contract.rs`, unchanged; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B7, with the Done when line added at marking; record `reviews/done-sweep/AUD-11.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### AUD-12 Opus behind a default feature

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | KERN-16 | done |

**Goal.** A game that never plays Opus can build without libopus and CMake, while every game that
does not opt out keeps Opus exactly as today. The codec, the mixer, the cook and the client each
get an `opus` feature, on by default; dev and packaged cooks agree on whether a game ships Opus;
and Opus media meeting a build without the decoder fails with an error that names the feature.
`opus` means the build decodes Opus and `encode` means it encodes Opus; when APIPE-08's follow-up
swaps in a pure-Rust decoder, `opus` stops needing CMake and neither name changes.

**Read first.** The APIPE-08 decision (`reviews/apipe08-audio-codec-decision.md`) and the audio
spec's Data formats and schemas; `euc_audio_codec/src/lib.rs`, `opus_media.rs`, `encode.rs`;
`euc_audio`'s media and streaming code; `euc_asset_pipeline/src/audio_cook.rs`, `content.rs`,
`src/bin/eucalyptus-cook.rs`; `engine/Cargo.toml` (`euc_platform`'s `default-features = false`
is the pattern). Background (optional, outside this repository): the requesting game's notes;
this WP is complete without them.

**Change.** `Cargo.toml` of `euc_audio_codec`, `euc_audio`, `euc_asset_pipeline`, `euc_client`,
and of every workspace crate whose build needs Opus (the cook binary, `euc_engine_mcp`,
`euc_verify` and dev-dependencies that encode); `engine/Cargo.toml` (`default-features = false` on
the three workspace entries); the codec, mixer and cook sources above;
`audio-engine.settings.ron`; the audio and asset-pipeline module specs' Implementation status and
`progress.md` rows 8 and the audio row; `docs/games.md` (BUILD-15) or the client docs, whichever
lands first, gets the opt-out recipe.

**API.**

```toml
# euc_audio_codec
[features]
default = ["opus"]
opus = ["dep:opus", "dep:opusic-sys"]
encode = ["opus", "dep:blake3"]
# euc_audio
default = ["device", "opus"]
opus = ["euc_audio_codec/opus"]
# euc_asset_pipeline (the eucalyptus-cook bin gets required-features = ["opus"])
default = ["opus"]
opus = ["euc_audio_codec/encode"]
# euc_client
default = ["world", "opus"]   # `world` from KERN-16
opus = ["euc_audio/opus", "euc_asset_pipeline/opus"]
```

```rust
// euc_audio_codec
/// Whether this build can decode and encode Opus.
pub const OPUS: bool = cfg!(feature = "opus");
// Without `opus`: PCM16 and IMA ADPCM work as now; `media_info`, `decode_media` and
// `OpusStream::open` on Opus media return `CodecError::Unsupported` with the text
// "Opus media needs the `opus` feature of euc_audio_codec (on by default)".
```

New project setting `snd.cook_opus` (bool, default `true`): when `false`, `Auto` never picks Opus
(long sounds and the long-form categories cook to IMA ADPCM) and an asset whose `codec` is `opus`
is a cook error. A build without the `opus` feature cooks by the same setting, and cooking a sound
that resolves to Opus there is an error that names both the feature and the setting. In dev,
`Content` plays loose WAV files as PCM and only the packaged cook writes Opus, so the setting is
what keeps a game that opted out from shipping media its own build cannot decode.

**Steps.**
1. Gate the Opus code in `euc_audio_codec`; keep the EAM container, PCM16 and ADPCM always on.
   The codec byte for Opus (2) stays reserved and readable in headers either way.
2. Forward the feature through `euc_audio` and `euc_asset_pipeline`; give the cook binary
   `required-features = ["opus"]`; set `default-features = false` on the three workspace entries
   and name the features each internal edge needs, so the engine's own builds, tests and goldens
   are unchanged (the reproducible-Opus goldens still run).
3. Add `snd.cook_opus` and read it in `audio_cook::choose_codec`; mark it `live: true`.
4. `euc_client` forwards `opus` and turns off the defaults of its audio and asset-pipeline edges.
5. Document the opt-out: `euc_client`, `euc_audio` and `euc_asset_pipeline` with
   `default-features = false` (plus `euc_audio`'s `device`), and `snd.cook_opus: false` in the
   game's `config/audio-engine.ron`.

**Tests.** `no_opus_build_names_the_feature` (in `euc_client`'s `tests/client_2d.rs`: the codec
reads an Opus header but refuses to decode it with the message, the mixer refuses it the same way,
and PCM16 and IMA ADPCM still load; it lives in the client because the codec's own tests always
turn `encode` on through its self dev-dependency); `no_opus_build_refuses_opus_cook` (asset
pipeline, `--no-default-features --lib`); `cook_opus_off_picks_adpcm_for_long_sounds`;
`cook_opus_off_rejects_an_opus_asset`; existing Opus and golden tests unchanged with the default
features. Both no-Opus tests first check at compile time that `OPUS` is `false`, so a
dev-dependency that turns Opus back on fails the test build instead of hollowing them out; the
client test also loads the Opus media streamed, the way the client loads cooked Opus, and expects
the same refusal. KERN-16's lean check in `xtask check-server` also forbids `opus` and
`opusic-sys` in the client and the cook built without default features. KERN-16's `clippy 2d client`
step already builds the client without Opus; a pre-merge step `clippy no opus` (`cargo clippy -p
euc_audio_codec -p euc_audio -p euc_asset_pipeline --no-default-features -- -D warnings`) lints
the libraries (not `--all-targets`, whose dev-dependencies turn Opus back on), and `test 2d
client` (`cargo test -p euc_client --no-default-features --test client_2d`) and `test no opus
cook` (`cargo test -p euc_asset_pipeline --no-default-features --lib -- opus`)
run the no-Opus tests.

**Settings.** `snd.cook_opus` (Project scope, live).

**Done when.** `cargo test -p euc_audio_codec -p euc_audio -p euc_asset_pipeline`;
`cargo test -p euc_client --no-default-features --test client_2d`; `cargo test -p
euc_asset_pipeline --no-default-features --lib`; `cargo tree -p euc_client
--no-default-features -e normal | grep -c opusic` prints 0 (with KERN-16's `world` also off);
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** The default build's cooked bytes are unchanged (the Opus goldens pass untouched); no
`opus` type crosses the codec's API in either build; every internal crate that needs Opus asks
for it rather than relying on feature unification. The PR records the stripped release size of a
minimal binary that opens a headless 2D client, with and without `opus`, and the audio spec's
Implementation status quotes it. `engine/ci/pre-merge.ron` is a protected area: qa-lead approves
the new step.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B4, with the licence owner's sign-off (delegated) for the Opus dependencies and the qa-lead's for the `engine/ci/pre-merge.ron` steps cited from `reviews/aud12-pr250-review.md`:145 and :211; record `reviews/done-sweep/AUD-12.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### AUD-13 Chip sound effects, panned 2D play and placed code-made sounds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | AUD-03 | done |

**Goal.** A 2D game makes every effect on the chip at start, with no files, and plays it louder
or quieter by distance and panned toward where it happened, with pitch variation.

**Read first.** AUD-03 above; `euc_audio_chip/src/chip.rs`, `lib.rs`; `euc_audio`'s
`play_media`, banks and `ListenerPose`.

**Change.** `euc_audio_chip` (`ChipSynth::render_frames`, `load_effect`), `euc_audio`
(`PlayOptions`, `play_media_with`, `ListenerPose::overhead`).

**API.**

```rust
// euc_audio_chip
impl ChipSynth {
    pub fn render_frames(&mut self, frames: u32, f: impl FnMut(&mut ChipSynth, u32)) -> Vec<f32>;
}
pub fn load_effect(engine: &mut AudioEngine, name: &str, frames: u32,
    f: impl FnMut(&mut ChipSynth, u32)) -> Result<MediaId, AudioError>;
// euc_audio
pub struct PlayOptions { pub volume: f32, pub pan: f32, pub pitch: f32, pub looping: bool }
impl AudioEngine {
    pub fn play_media_with(&mut self, media: MediaId, bus: BusId, options: &PlayOptions)
        -> Result<EventInstance, AudioError>;
}
impl ListenerPose { pub fn overhead(position: WorldPos, screen_up: Vec3) -> Self; }
```

**Steps.**
1. `render_frames` calls the effect once a sequencer frame (70,224 clocks), before that frame's
   samples, as `ChipPlayer` steps a song, and returns interleaved stereo; `load_effect` renders
   on a fresh chip at the engine's rate and loads it under a name.
2. `play_media_with` plays loaded media 2D with a volume, a pan that balances the front pair
   (the far side fades, the near side keeps its level, so a centred voice is unchanged) and a
   pitch as a rate factor; `play_media` is it with no pan or pitch.
3. Code-made media already load under a name (`load_media`), so a bank event can name them and
   gets variation, limits and a place on an emitter. `ListenerPose::overhead` is a listener for
   a 2D game's ground plane: looking down, with the screen's up given, so a sound to the
   screen's right pans right.

**Tests.** `euc_audio_chip/tests/effects.rs`: `an_effect_writes_its_registers_once_a_frame`;
`a_chip_effect_plays_panned_and_pitched`. `euc_audio` tests:
`code_made_media_plays_as_a_placed_event_under_an_overhead_listener`.

**Settings.** None.

**Done when.** `cargo test -p euc_audio -p euc_audio_chip`; `cargo clippy -p euc_audio
-p euc_audio_chip --all-targets -- -D warnings`; `cargo run -p xtask -- ci`.

**Review.** The device thread is untouched: pan and pitch are a 2D voice's gains and rate,
computed on the game thread like every other voice's. Effects take no chip channels from the
music: each renders on its own chip.

**Built (review).** As above. Tests as listed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B4 (sample, passed; built in b8bdabe1) and the commands outside ci in `ci-logs/done-sweep/extra-b21.log` (exit 0, clean); record `reviews/done-sweep/AUD-13.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### AUD-14 Original fixture data in the chip sequencer tests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | — | done |

**Scope.** The test fixture's wave table in `tests::tune()` (`euc_audio_chip/src/sequencer.rs`:1096
to 1099) is a third-party game's data (all 32 nibbles of a published disassembly's first wave
sample), which came in with an earlier side game's import (e865b081), before AUD-03. Replace it with
an original or computed waveform, keeping what the tests assert. Add a provenance comment to
`NOTE_TABLE` (`sequencer.rs`:35 to 37): equal-tempered pitch registers, 2048 − 131072/f, C2 to B2.
Off the P3b → P4 gate. Filed by the AUD-03 done ruling (`reviews/done-sweep/batch3-ruling-b.md` B5).

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (chip synth, `euc_audio_chip`).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_audio_chip`; `cargo run -p xtask -- ci`.

**Built (review).** The chip sequencer test's wave table is a computed triangle (0 to 15 and back); every test still passes on it. `NOTE_TABLE` carries its provenance (equal-tempered registers, 2048 − 131072 / f, C2 to B2), and `note_table_is_equal_tempered` checks every entry within one of the formula.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B5 (built in 96af1d93), with the Done when line added; record `reviews/done-sweep/AUD-14.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### AUD-15 Stream ring bounds and budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** A streamed voice's ring is bounded and counted. `StreamFeed::open` sizes the ring as
`sample_rate × buffer_ms / 1000` frames (`euc_audio/src/stream.rs`:47 to :49), and `media_format`
accepts any non-zero `u32` rate for PCM16 and ADPCM (`euc_audio_codec/src/lib.rs`:128), so a 20-byte
header with rate `u32::MAX` asks for a 32 GiB ring when its voice opens. No in-tree loader reaches
it (the client streams only Opus, checked to be 48 kHz); a game calling `load_media_streamed` with
package bytes would. Rings are also outside `snd.memory_budget_mb`, although its help says it covers
streaming buffers: about 8 MiB at the defaults, about 256 MiB at the settings' maxima. Off the
P3b → P4 gate. Filed by the AUD-01 done ruling (`reviews/done-sweep/conformance-ruling-2.md` C2, C3).
- `media_format` refuses rates outside `euc_audio_codec`'s `MIN_SOURCE_RATE..=MAX_SOURCE_RATE` (or
  8 to 192 kHz).
- Each ring's bytes are charged to `memory_budget_bytes` when its stream opens and returned when it
  closes; a stream that does not fit stays virtual. `snd.memory_budget_mb`'s help then holds.
- The `StreamDecoder` trait doc says: "`decode` must return the same frames however `out` is sized;
  the soak's bit-identical guarantee depends on it" (C4).

**Tests.** `a_streamed_header_with_an_absurd_rate_is_refused`, `rings_count_against_the_audio_budget`.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (streaming).

**Built.** `MIN_SOURCE_RATE` and `MAX_SOURCE_RATE` (8 and 192 kHz) moved to the crate root of `euc_audio_codec`, outside the `encode` feature; `media_format` and `encode_media` refuse rates outside them. `StreamFeed::bytes_for` counts a stream's ring at the power-of-two slot count `channel` allocates (`ring_slots`) and its decode scratch; a streamed voice is promoted only when `media_bytes` plus open rings plus its ring fit `memory_budget_bytes` (otherwise it stays virtual), and resident loads count open rings too. `AudioStats::stream_bytes` reports them. `StreamDecoder::decode`'s doc states the same-frames rule. The cook (`audio_cook.rs`) therefore refuses a PCM or ADPCM WAV outside 8 to 192 kHz, naming the rate, where it once cooked it. Tests: `a_streamed_header_with_an_absurd_rate_is_refused` (`euc_audio_codec`), `stream::tests::a_feeds_bytes_are_its_real_allocation` (the charge equals the ring's real slots plus the scratch at five rates and leads), and `rings_count_against_the_audio_budget` (`euc_audio/tests/streaming.rs`, 65,536 slots plus the scratch for 500 ms of 48 kHz stereo).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row AUD-15; record `reviews/done-sweep/AUD-15.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### AUD-16 Acoustic ray budget, `bench_occlusion` and the adapter's notes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | AUD-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the AUD-05 done ruling (`reviews/done-sweep/batch8-ruling-a.md` A6) for
`reviews/aud05-pr185-review.md`'s follow-ups.
- Round-robin casting under a 64-ray budget, halved the next frame when the job passes 0.40 ms
  (module spec :188, :570).
- `bench_occlusion` against the module spec's row (0.20 / 0.40 ms), with its baseline row
  (qa-lead).
- Re-cast past a triangle-mesh hit skipped inside the 2 cm skin, or document the limit.
- Document that `AcousticRay::emitter: None` lets the emitter's own body occlude
  (`euc_audio/src/cue.rs`:152), and that a game should limit `AudioWorld::filter` to
  world-geometry layers (`euc_audio_world/src/lib.rs`:266).

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (occlusion).

**Built.**
- Budget: `engine::RayBudget` (64 rays, halved after a round over `OCCLUSION_HARD_LIMIT_S`, never below 5, doubled back after one within `OCCLUSION_TARGET_S`); `update_occlusion` casts the budget's emitters from a round-robin cursor and times `occlusion_batch` by the wall clock, the spec's safety valve, or by a timer `AudioEngine::set_occlusion_timer` gives (added for the PR 710 review's B1, so tests and replays do not depend on the machine; the plan's kernel stopwatch is a wall clock too and could not be injected). Tests `the_ray_budget_halves_and_recovers` (`RayBudget` alone), `occlusion_rounds_stay_in_the_budget_and_take_turns` (30 emitters under a timer that never moves: exactly 60 rays a round, every emitter cast in three rounds; before this change a round cast 150) and `a_slow_round_halves_the_ray_budget_and_a_fast_one_restores_it` (the engine under a 1 ms-a-round timer casts 60, 30, 15, 5, 5 rays, then under a free one 5, 10, 20, 40, 60). The door fixture on jobs (`euc_audio_world/tests/door.rs`) runs under a timer that never moves, so every round casts all nine emitters' 45 rays and the jobs path is always taken.
- Bench: `euc_audio_world/tests/bench.rs` `bench_occlusion`, recorded as `euc_audio::bench_occlusion` in ms: 64 rays over a 12 × 12 city block, most of them crossing a building. A stamped release run here gives a median of 0.017 ms on a 4-vCPU cloud host (`ci-logs/p4m/aud16-bench-occlusion.log`). The baseline row already exists with no samples; samples come from the reference runner, a person's check.
- The 2 cm skin: documented as a limit on `CONTACT_SKIN_M` rather than re-cast, since physics reports one hit per collider; the two notes are on `AcousticRay::emitter` and `AudioWorld::filter`.

Still open:
- Person check: record `bench_occlusion` samples on the reference runner. Carried to VER-20 (batch-m1-ruling.md P3).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row AUD-16; MARK WITH CARRY, the bench samples carried to VER-20 (P3); record `reviews/done-sweep/AUD-16.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### AUD-17 Bounded whole decodes of encoded media

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the ADB-03 done ruling (`reviews/done-sweep/batch8-ruling-b.md` B11, where it was proposed as
AUD-16; renumbered because `reviews/done-sweep/batch8-ruling-a.md` A6 took that id). `euc_audio_codec::decode_media` (`lib.rs`:207 to
:244) allocates `frames × channels` before decoding any packet, and an Opus packet can be 3 bytes for
960 frames, so a crafted file can ask for about 2,560 times its size. The runtime reaches it through
`euc_audio/src/rt.rs`:84 and `Content::sounds` → `into_pcm`.
- Refuse a whole decode longer than a stated cap (longer media streams), and grow the output as
  packets decode rather than allocating the declared length first.

**Tests.** An `EAM1` Opus header of many 1-byte packets is refused or decoded within the cap,
checked against `MAX_ALLOCATION`.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (codecs).

**Built.** `decode_media` (in `euc_audio_codec` and `euc_audio`) refuses media of more than `MAX_WHOLE_DECODE_SAMPLES` (48,000 × 256 samples, a little over two minutes of 48 kHz stereo, 49 MB of `f32`) with "too long to decode at once; stream it", and Opus output grows as packets decode, a second at a time, its capacity doubling but never past the declared length, instead of being sized by the header up front. So a whole decode's largest allocation is at most the cap's 49 MB, under the 64 MiB `MAX_ALLOCATION`. Tests: `a_whole_decode_of_tiny_opus_packets_is_bounded` (one-byte packets past the cap are refused; 120 decode to the declared length) and `tests/whole_decode.rs::a_whole_decode_at_the_cap_allocates_under_max_allocation` (`CountingAllocator`: the largest allocation at the cap, and past it, is at most 64 MiB).

Filed as AUD-21 (batch-m1-ruling.md F1): as AUD-17 built it, the runtime path (`euc_audio::decode_media`) still allocated the declared length up front, bounded only by `MAX_WHOLE_DECODE_SAMPLES`, so the growth above held for `euc_audio_codec` alone. AUD-21 (done) makes the runtime path grow the same way, for every codec.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row AUD-17; MARK WITH FILING, filed AUD-21 (F1); record `reviews/done-sweep/AUD-17.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### AUD-21 The runtime's whole decode grows as it decodes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | AUD-17 | done |

**Goal.** Filed by AUD-17's done ruling (`reviews/done-sweep/batch-m1-ruling.md`, F1). `euc_audio::decode_media` (`codec.rs`:54)
allocates the declared length up front, bounded only by `MAX_WHOLE_DECODE_SAMPLES`: a crafted
file of one-byte Opus packets near the cap still makes the runtime allocate about 49 MB. Grow the
output as packets decode, as `euc_audio_codec::decode_media` does (or route one through the
other), and correct AUD-17's Built paragraph.

**Tests.** Tiny Opus packets near the cap allocate in proportion to the decoded output, through
`rt.rs`'s path; the existing decode tests and goldens are unchanged.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (codecs).

**Built.** `euc_audio::decode_media`, which `rt.rs` calls for resident media at load,
no longer sizes its output by the header. It decodes through the stream decoder into a buffer
of a second of frames and grows the output by what decodes, its capacity doubling but never
past the declared length, as `euc_audio_codec::decode_media` does for Opus. Media that ends
before its declared length is now refused ("media ended before its declared length") rather
than padded with silence; a well-formed file never does. Tests: `euc_audio`
`tests/whole_decode.rs::a_whole_decode_allocates_for_what_decodes`, its own binary with
`CountingAllocator`, loads through `AudioEngine::load_media_encoded`. Media declared at the cap
(46.9 MiB of `f32`) with a packet libopus refuses at packet 100 fails having allocated at most
1 MiB at once; before this change it allocated the whole 46.9 MiB. The same media without the
bad packet loads with no allocation larger than its decoded samples. `euc_audio`'s and
`euc_audio_codec`'s other tests pass unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 3: MARK; record `reviews/done-sweep/AUD-21.md`; built in #971 (065eb210); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### AUD-18 The rest of the audio agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | AUD-04, AUD-11 | done |

**Goal.** Off the P3b → P4 gate. Filed by the AUD-04 done ruling (`reviews/done-sweep/batch15-ruling-c.md` C1). What to build item 21
asks for setting parameters, golden audio compare and mix snapshots, and no WP owns them: add
`audio_stop`, `audio_set_param` and `audio_golden_compare` over the headless engine, (`audio_snapshot` moved to AUD-08, now AUD-26). Rewrite the module spec's Agent surface table to
the built `audio_*` names, the `ms` input and the capture directory.

**Tests.** Each tool through a `Registry`, with its permissions; the contract test covers the new
tools.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (Agent surface).

**Built.** In `euc_audio`'s `AudioSurface` (`tools` feature) and `capture.rs`; `euc_engine_mcp` is unchanged apart from its doc table, and `catalogue.json` is regenerated.

- `audio_stop {instance, fade_ms?}` and `audio_set_param {param, value, instance?, interp_ms?}` (`world.write`) call `AudioEngine::stop`, `set_param` and `set_global_param_over`. An instance that has ended or never played is `not_found`, since the engine's own calls ignore it silently and an agent would not learn its call did nothing. Milliseconds are capped at 65,535, the engine's `u16`.
- `audio_golden_compare {wav, golden, tolerance_db?}` reads two project WAVs (no `..`, at most 24 MiB each) and compares them with the new library function `compare_pcm`, so a game's own tests can use the same compare without the tool. `match` is true only for the same rate, channels and length with every sample equal (the module spec's "bit-compare on the same platform"); it also returns `same_format`, `differing_samples`, `first_difference_frame` and `_ms`, `peak_db_error` and `rms_db_error` (null when identical), and `within_tolerance` when `tolerance_db` is given.
- `audio_golden_compare` needs `asset.read`, not the spec's `world.read`: it reads project files and touches no engine, as the `asset_*` reads do.
- `audio_mix` calls `update` after its render, so voices that ended in it are gone from the stats it returns and from a following `audio_list` or `audio_stop`. Before this a voice's end showed one call late. The mix is the same samples.
- The module spec's Agent surface table now lists the nine built `audio_*` tools with their real inputs (`ms`, `bank`, project-relative paths) and outputs, the capture directory, and what is not served.

Tests: `stop_and_set_param` (an instance parameter bound to volume takes the voice to -60 dB and back over a ramp, a global parameter reaches an instance without its own, a faded stop ends the voice, ended and unknown instances and an over-long fade are refused), `golden_compare_matches_a_capture` (a capture against its copy matches; one sample 512 LSB off gives frame 100, -36 dB, within -30 dB and not -60 dB; a different length and a non-WAV are refused or never match; `..` is refused), `readers_cannot_post_or_capture` (every write tool and the compare are `permission_denied` for a `world.read` grant), `compare_pcm_reports_differences`, and the engine MCP contract and catalogue tests over the new tools.

`audio_snapshot` moved to AUD-08, now AUD-26, which makes mix snapshots first; AUD-18 does not wait on it.

Still open:
- `audio_snapshot`, with AUD-26.
- Posting in 3D at an emitter position or at a tick, and reaching the engine of a running session or game rather than the server's own: neither is asked for by this WP.
- `audio_invariants` from the spec's table footnote is not served.

Person check:
- `audio_golden_compare` needs `asset.read` rather than the spec's `world.read`.
- `audio_stop` and `audio_set_param` refuse an ended instance (`not_found`) where the engine ignores it.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B1; record `reviews/done-sweep/AUD-18.md`.

### AUD-19 Web Audio starts on the first gesture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | PLAT-24, VER-31 | done |

**Goal.** In a browser the mixer's output starts silently suspended and resumes on the player's
first key press, click or touch, as Chrome's autoplay policy requires. The starter's first
browser run logged "The AudioContext was not allowed to start" on every frame it tried; after
this the console stays clean and sound plays after the first input.

**Read first.** The module spec's Implementation status; `euc_audio/src/device.rs`,
`engine.rs` (`Backend`, `mix_into`), `ring.rs`; cpal 0.18's Web Audio host
(`src/host/webaudio/mod.rs`: `build_output_stream_raw` makes the `AudioContext`, `play` resumes
it); `euc_client/src/audio.rs`, `client.rs` (`push_input`, `end_frame`), `run.rs`
(`window_event`); `xtask/src/web.rs` (`smoke`); [web-play.md](../../web-play.md) ("Sound",
"Checking it").

**Change.** `euc_audio`: `device.rs`, `engine.rs`, `Cargo.toml` (`web-sys` on wasm32 for the
context's state); `euc_client`: `audio.rs`, `client.rs` (`push_input`), `run.rs` (touch);
`xtask/src/web.rs` (the smoke's check); the module spec's Implementation status and the audio
row of `progress.md`.

**API.**

```rust
// euc_audio
impl AudioEngine {
    /// Whether the output waits for the player's first gesture (a browser's autoplay
    /// policy). Until then the engine mixes on the game thread into nothing, as a headless
    /// engine does, so voices play on silently and end.
    pub fn output_waiting(&self) -> bool;
    /// The player pressed a key, clicked or touched: opens and starts an output that waited
    /// for it, or resumes a browser output the page left suspended. Does nothing otherwise,
    /// so a client can call it for every gesture. On an error the output keeps waiting and
    /// the next gesture tries again.
    pub fn user_gesture(&mut self) -> Result<(), AudioError>;
}
// euc_client
impl Audio {
    /// Notes a gesture; the output starts at the end of the frame ([`Audio::idle`]).
    pub fn gesture(&mut self);
}
```

**Steps.**
1. Chrome logs the warning when an `AudioContext` is made before the page's first gesture, and
   again each time one is resumed or a source starts on it then, and cpal makes the context when
   it builds the stream. So on wasm32 `open_device` chooses the device and its configuration as
   now but builds no stream: the engine holds its renderer (a new `Backend::Held`) and
   `output_device` already reports the chosen output. While held, `mix_into` renders on the
   calling thread as a headless engine does.
2. `user_gesture` on a held engine builds the cpal stream and plays it. The stream's callback
   gets the renderer through a one-slot ring of the crate's lock-free queue after the stream
   opened and plays silence until it arrives, so a stream that fails to open leaves the
   renderer held for the next gesture and the device thread still never locks or allocates.
   Native `open_device` is unchanged.
3. On wasm32 a later `user_gesture` calls `play` again while the context is not `running`, so
   a gesture the browser did not count is retried by the next (needs `web-sys`'s
   `AudioContext` and `AudioContextState`, which cpal already enables).
4. `euc_client`: `Client::push_input` calls `Audio::gesture` for a key press (not a repeat,
   Escape or a modifier, which Chrome does not count as activation) and a mouse button press;
   `run.rs` does it for a touch's end. `Audio::idle`, called at the end of every frame, starts
   a waiting output once a gesture came (after the event, so the page's activation has
   landed), reports a failure as the client's other sound errors are, and mixes while the
   output waits.
5. The smoke (VER-31) fails on the autoplay warning, and for the fixture asks Chromium's
   `WebAudio` domain for the page's contexts and fails unless one is `running` after the key
   press. The fixture already opens sound (`ClientDesc` is not silent).

**Tests.** `euc_audio` `src/tests.rs`: `a_held_output_waits_for_a_gesture_then_plays` (a held
engine mixes a posted voice on the game thread with the opener not called, `output_waiting` is
true; after `user_gesture` the opener ran once, `output_waiting` is false, the device side
renders the next voice's samples, `mix_into` refuses with `NotHeadless`, and a second gesture
opens nothing), `a_failed_open_keeps_the_output_waiting` (an opener that fails leaves the engine
held and mixing; the next gesture opens it), `user_gesture_without_a_held_output_does_nothing`
(headless). `euc_client` `audio.rs`: `only_activating_input_is_a_gesture` (key presses but not
repeats, releases, Escape or modifiers; mouse presses but not releases or motion).
`xtask` `web.rs`: `the_autoplay_warning_fails_the_smoke`, `a_fixture_needs_a_running_audio_context`.
The browser smoke itself: no autoplay warning and a running context.

**Settings.** None.

**Done when.** `cargo test -p euc_audio -p euc_client --lib`; `cargo test -p xtask web`;
`cargo clippy -p euc_audio -p euc_client --all-targets -- -D warnings`; `cargo clippy -p
euc_audio --no-default-features --features device --target wasm32-unknown-unknown -- -D
warnings` (corrected by `reviews/done-sweep/batch30-ruling.md` row 12: with the default features libopus does not build for wasm32,
`ci-logs/done-sweep/extra-b30.log` L6 to L48); `cargo clippy -p euc_client
--no-default-features --target wasm32-unknown-unknown -- -D warnings`; `cargo run -p xtask -- web
--smoke` passes with no AudioContext warning; `cargo run -p xtask -- ci`.

**Review.** The device thread stays allocation- and lock-free (`tests/rt_alloc.rs` passes);
native output starts as before; no context is made before the first gesture, so the page logs
no autoplay warning at all.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (output device).

**Built (review).** As the Steps say. `euc_audio`: `Backend::Held` with `HeldOutput` and
`RendererHandoff` (`engine.rs`); `open_device` on wasm32 holds the renderer and opens the stream in
`user_gesture`, native unchanged (`device.rs`, whose `build_stream` now takes the render closure);
`DeviceStream::resume` plays a wasm32 context again while it is not `running`; `web-sys`
(`AudioContext`, `AudioContextState`, already in the lock through cpal) on wasm32 under `device`.
`euc_client`: `Audio::gesture`, `is_gesture`, `Audio::idle` starting a waiting output and mixing
while it waits, `Client::push_input` and `run.rs` (a touch's end) reporting gestures. The smoke
enables DevTools' `WebAudio` domain and fails through `check_audio` (an extension of VER-31's
smoke). Tests: `a_held_output_waits_for_a_gesture_then_plays`,
`a_failed_open_keeps_the_output_waiting`, `user_gesture_without_a_held_output_does_nothing`
(`euc_audio`), `only_activating_input_is_a_gesture` (`euc_client`),
`the_autoplay_warning_fails_the_smoke`, `a_fixture_needs_a_running_audio_context` (`xtask`).
Run on Windows: `cargo test -p euc_audio` (with `rt_alloc`: no allocations), `cargo test -p
euc_client --lib` and `--no-default-features --lib`, `cargo test -p xtask web`, clippy of
`euc_audio` and `euc_client` (all targets, only the four known `euc_platform` `dead_code` items)
and `xtask`, both wasm32 clippy lines, `check-plan`, `check-settings`, `check-deps`,
`check-server`: all pass. `cargo run -p xtask -- web --smoke` with Playwright's Chromium 1248:
`web smoke ok`, no AudioContext warning (before this the one warning besides SwiftShader's), and
the fixture's context running after the key press. Not run here: `xtask ci` (Windows cannot run
it whole). Provisional on: BUILD-30, VER-31, PLAT-24.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Sound plays after the first click or key press in desktop Chrome on real
  hardware, and a touch's end starts it on a phone (headless Chromium has neither speakers nor
  touch).
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch30-ruling.md Q4 (tail L904, test L15531). The smoke's running-context check holds on the Linux gate's headless Chromium,
  which may have no audio device (Chromium then uses a fake output, which should still run).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 12; the gate's running-context check met (Q4: tail L904, test L15531); the wasm32 clippy line corrected from `ci-logs/done-sweep/extra-b30.log`; carry: desktop Chrome, Android and iOS Safari to VER-23 (P1); record `reviews/done-sweep/AUD-19.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### AUD-20 Opus in a browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | AUD-19 | done |

**Scope.** libopus needs a C toolchain and libc that `wasm32-unknown-unknown` lacks. Decode the
cooked Opus packets with the browser's WebCodecs `AudioDecoder` (Chrome has it), behind
`euc_audio_codec`'s decode interface, since Opus is used only through that crate. The decoded
samples go into the same stream ring the native decoder fills, so a game keeps one sound format.
WebCodecs decodes asynchronously, so decoding runs at least the stream ring's length ahead of the
mixer, and short sounds are decoded whole at load. An underrun plays silence for that stream and
counts in the stream stats, as a slow native refill does. A browser without WebCodecs takes the
path a build without Opus takes today (`NO_OPUS`): Opus sounds are refused, the rest plays, and
the console says why.

**Done when.** With the `opus` feature, a browser build decodes cooked Opus through WebCodecs
into the same stream ring as native; a stream's decoder runs at least its ring ahead; resident
Opus is decoded whole at load and a voice posted before then waits and starts from its
beginning; a stream whose decode falls behind plays silence and counts an underrun without ending;
a browser without WebCodecs refuses Opus with a reason, plays everything else and says why on the
console; and in Chrome the decode matches libopus within the floor below, seeks included.

**Tests.** Natively, through `HeldOpus` (libopus answering later): the paced walk is bit for bit
libopus for any pacing and read size, with seeks and loop entries; the lead is kept; a resident
sound waits then sounds like libopus; a stalled stream under-runs, counts and does not end
(`euc_audio_codec` tests, `euc_audio`'s `tests/streaming.rs`). In `xtask wasm-test` (node, no
WebCodecs): `a_page_without_webcodecs_refuses_opus` (REQUIRED). In Chrome, by hand:
`webcodecs_decodes_the_cooked_packets_as_libopus_does`, exact frame count and at least 120 dB
against libopus for the whole fixture and for seeks to 0, 1, 961 and 5,000 frames; carried to
VER-23 for other browsers and as a guard.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (decoding); [web-play.md](../../web-play.md) ("Sound").

**Built.**
- `euc_audio_codec`'s `opus` feature means libopus natively and WebCodecs on wasm32, so a game
  turns on one feature for every platform. On wasm32 `OpusStream` is `AsyncOpus<WebCodecs>`:
  `AsyncOpus` walks the same `EAM1` packets as the libopus stream (pre-skip, 16-packet seek
  pre-roll, prepared loop entries), checks each packet's table of contents without libopus
  (`packet_shape`), and keeps the decoder fed `set_lead` frames ahead of what has been read.
  `decode` returning no frames while `waiting()` means "not decoded yet", not the end.
  `WebCodecs` reaches `AudioDecoder` and `EncodedAudioChunk` by name through `js_sys`, so no
  unstable `web-sys` API is needed. Its output callback copies each `AudioData`, plane by plane, into an
  inbox, and a seek starts a fresh decoder so late outputs are never read. The JS objects stay in
  a per-thread table, so the stream stays `Send`.
- `StreamDecoder` gained `waiting` and `set_lead`. A stream sets its ring's length as the lead, so
  WebCodecs decodes a ring ahead of the mixer. A refill that finds nothing decoded yet returns
  without ending the stream; a looping stream still seeks only at the real end. The audio thread
  counts an underrun only once a stream has played a frame, so the first frames arriving a frame
  after the voice starts is a start, not an underrun.
- Resident Opus in a browser is decoded whole at load: `load_media_encoded` submits every packet,
  charges the decoded size to the budget, and `update` attaches the media once it is in
  (`pending_decodes`, `AudioStats::pending_decodes` and `decode_failures`,
  `last_decode_error`). A voice posted before then waits, silent and not ended, and starts from its
  beginning.
- A browser without `AudioDecoder` refuses Opus with `NO_WEBCODECS` (`opus_decodes`,
  `no_opus_reason`), as a build without the feature refuses it with `NO_OPUS`. `euc_client`'s
  `Audio::open` reports it to the console once. The asset pipeline's Opus encoder is native only
  (`cfg(opus_encode)`), so a 3D client with `opus` now builds for wasm32.
- Tests. Natively, `HeldOpus` (libopus answering only as a test releases packets, and the engine's
  doc-hidden `answer_opus_later`) shows the paced walk gives libopus's samples bit for bit for
  any pacing and read size, with seeks and the loop entry. It also shows the lead is kept, a
  resident sound waits then plays exactly as libopus's, a looping stream matches libopus's stream
  for ten seconds with no underrun, and a decoder that stops answering under-runs the stream
  without ending it. On wasm32 (`xtask wasm-test`, in node, which has no WebCodecs) Opus is
  refused with `NO_WEBCODECS`. In Chrome 158, the same `web_tests` run by `wasm-bindgen-test-runner`
  (`WASM_BINDGEN_USE_BROWSER=1 NO_HEADLESS=1`, opened by Playwright) decode the fixture
  `tests/fixtures/webcodecs.eam` to its libopus samples at 141.6 dB, worst sample 1.2e-7, and
  seeks to 0, 1, 961 and 5,000 frames at 141 dB or more (`ci-logs/p4w/aud20-chrome.log`).
  The test's floor was 60 dB in that run and is 120 dB since review (`reviews/p4w-pr953-review.md`
  N5); the measured values clear both.
- Review (`reviews/p4w-pr953-review.md`): browser decode is not bit-identical to native (see the
  module spec); N1 to N3 are filed as AUD-22; the Chrome comparison carries to VER-23 (N4).
- Gate (C1, ruled by the Decision Maker, 2026-12-09): at `16a49cb3`, `ci-logs/p4w/aud20-ci-16a49cb3-head.log`
  is the full `xtask ci`, every step passing through the build plan check before the provenance
  check stopped on a shallow clone; after `git fetch --unshallow`,
  `ci-logs/p4w/aud20-ci-16a49cb3-tail.log` runs `ci/pre-merge.ron`'s steps from the provenance
  check to cargo deny verbatim (`ci-logs/p4w/tail.ron`) and ends in `ci ok`. Same head, tree and
  porcelain 0: together one full `xtask ci`. Main `7b1b145a` (#961) was merged in after it, under
  a targeted re-gate at the merged head (`ci-logs/p4w/aud20-regate.log`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 1: MARK WITH CARRY (VER-23: other browsers and a browser-decode guard, already in its list); built in #953 (`2b9fd9dbc`), reviewed in `reviews/p4w-pr953-review.md` (its conditions met); its gate C1 the segmented gate at `16a49cb3` ruled 2026-12-09; the Chrome decode at the 120 dB floor in `ci-logs/p4w/aud20-chrome-120db.log`; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### AUD-22 Browser Opus decoder hardening

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | AUD-20 | done |

**Goal.** Filed by AUD-20's review (`reviews/p4w-pr953-review.md`, N1 to N3). Three items in the
WebCodecs path:
- `WebCodecs::reset` closes the old decoder before it builds the new one, so if building fails
  the stream keeps a removed id and later calls report "used off the thread" instead of the real
  failure. Build the new decoder first and swap it in, or keep the error.
- Opus stream refills must stay on the thread that opened the stream, because the stream's JS
  objects live in that thread's table. Today's web build is single-threaded; a threaded browser
  build (KERN-33) must keep these refills there. Say so in the module spec's web section and in
  KERN-33.
- During a whole decode, the JS-side chunk queue and the inbox together briefly hold up to about
  twice the decoded size, which is not charged to the audio budget. Charge it, or state it in the
  spec's memory section.

**Tests.** A reset whose new decoder fails reports that failure on every later call; the memory
item is either charged (a budget test) or written down.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (decoding, memory).

**Built.** Provisional on: AUD-20 (`done`).
- `WebCodecs::reset` (`euc_audio_codec` `webcodecs.rs`) checks the stream, then builds the new
  decoder before it touches the old one. On success the new one is swapped in and the old one
  closed; on failure the old one is closed and the failure is kept, so `submit`, `collect` and
  `reset` all report it from then on.
- The threading rule (an Opus stream's refills stay on the thread that opened it) is in the
  module spec's web section and in KERN-33 ("From AUD-22").
- The uncharged JS-side chunk queue and inbox of a whole WebCodecs decode are written down in
  the spec's memory section, with their bound (`MAX_WHOLE_DECODE_SAMPLES`).
- Test: `web_tests::a_reset_whose_new_decoder_fails_reports_that_failure_after`, on a stand-in
  `AudioDecoder` in node through `xtask wasm-test`. With AUD-20's `reset` put back it fails
  ("used off the thread that made it").
- Gate: `ci-logs/p4w-large/rend50-aud22-gate.log`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 2: MARK WITH CARRY (VER-23: AUD-20's browser seeks now also cover this reset); built in #1001 (`263d2f6c7`), reviewed in `reviews/p4w-pr1001-review.md` (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### AUD-23 The runtime's whole decode: wasm callers and the budget first

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | AUD-21 | done |

**Goal.** Filed by AUD-21's review (`reviews/p4m-pr971-review.md`, N1 and N2). Two things are
still open in `euc_audio::decode_media`'s whole decode:
- On a wasm build with WebCodecs, a game that calls the public `euc_audio::decode_media`
  directly gets a decoder that answers later. Its first `Ok(0)` while `waiting()` is refused
  as "media ended before its declared length", which is misleading. Check
  `decoder.waiting()` and refuse with a message that Opus in a browser decodes at load through
  the engine (AUD-20), or document that the function is native-only for Opus.
- On the native resident path the budget is checked only in `attach` (`engine.rs`), after the
  whole decode. The browser path (`start_whole_decode`) checks the declared size before it
  decodes. A 37 KB file of valid concealment packets therefore still makes the runtime decode
  and allocate its full 46.9 MiB under any budget before refusing it. Check the declared
  `total * 4` against the remaining budget in `load_media_encoded` before the decode.

**Tests.** A resident load whose declared size is over the remaining budget is refused before
anything is decoded (a `CountingAllocator` bound, as AUD-21's test); the wasm refusal names
the browser path (a wasm test, or the documentation line).

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md) (codecs, memory).

**Built.** Both, in code and in the documentation. `load_encoded` (behind
`load_media_encoded`) checks a resident PCM16 or Opus load's declared decoded size
(`frames × channels × 4`, when within `MAX_WHOLE_DECODE_SAMPLES`; longer media is left to the
decode's own "stream it" refusal) against `memory_budget_bytes` less the media and stream bytes
already held, and refuses `BudgetExceeded` before `Media::encoded` decodes or allocates anything;
`attach` still checks the decoded media. ADPCM stays encoded and streamed media is not decoded at
load, so neither is pre-checked. `decode_media` now goes through `decode_media_held` (a test gate
for Opus that answers later, as `open_decoder_held` has), and an `Ok(0)` while the decoder is
`waiting()` is refused with `WHOLE_DECODE_WAITING`: Opus decodes later in a browser, so load it
with `AudioEngine::load_media_encoded` or stream it. `decode_media`'s doc says it is native-only
for Opus in a browser build. Tests: `tests/whole_decode_budget.rs`'s
`a_resident_load_over_the_remaining_budget_is_refused_before_it_decodes` (its own binary with its
own `CountingAllocator`, as `whole_decode.rs`'s test has, so neither counts the other's
allocations: the #1033 review's C1; the review's 46.9 MiB
concealment media over a budget a 1 MiB sound has used: refused with no allocation over 64 KiB,
then loaded once that sound is unloaded; without the check the largest allocation is 49,150,752
bytes) and `codec::tests::a_whole_decode_of_opus_that_answers_later_names_the_browser_path` (a
held decoder with nothing let out gets the browser message, not "ended before its declared
length").

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-e-1033-ruling.md` row 3: MARK; built in #1033 (`fd4d204c1`), reviewed in `reviews/p4m-pr1033-review.md` (its conditions met: C1 in its own test binary, C4 the base below); each whole-decode binary run directly 30 times in the marking's check log; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### AUD-24 An echo on a bus

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** A bus can carry an echo (a delay with feedback and a low-pass in the loop), so a game's
music and sounds share one space. Asked for by a game whose style puts everything through one
echo (0.3 s, feedback 0.35, low-pass at 2.2 kHz), which found no delay in the engine.

**Read first.** The audio module spec's mixer and bus sections; `euc_audio/src/lib.rs` (`Bus`),
`rt.rs` (the mixer).

**Change.** `euc_audio/src/lib.rs`, `rt.rs`.

**API.**

```rust
pub struct Echo { pub delay_s: f32, pub feedback: f32, pub lowpass_hz: f32, pub wet: f32 }
impl Echo { pub fn clamped(self) -> Option<Echo>; }
pub const MAX_ECHO_DELAY_S: f32 = 2.0;
pub const MAX_ECHO_FEEDBACK: f32 = 0.95;
// Bus gains `pub echo: Option<Echo>`, which the engine reports through `buses()`.
impl AudioEngine {
    pub fn set_bus_echo(&mut self, bus: BusId, echo: Option<Echo>) -> Result<(), AudioError>;
}
```

**Steps.** A delay line per output channel, allocated on the game thread when the bus gets an
echo (at most 2 s) and sent to the audio thread, a one-pole low-pass inside the feedback loop,
`feedback` clamped to at most 0.95. No allocation on the audio thread. A bus without an echo
mixes as before.

**Tests.** `an_impulse_repeats_at_the_delay_and_decays_by_the_feedback`;
`the_loop_darkens_each_repeat`; `no_echo_is_bit_identical`; `the_mixer_allocates_nothing`.

**Settings.** None.

**Done when.** `cargo test -p euc_audio`, clippy and fmt.

**Review.** Real-time safe: no lock or allocation in the callback.

**Built.** `Echo` (serde, so a game can keep it in RON) and `AudioEngine::set_bus_echo`
in `euc_audio`; `Bus::echo` reports what a bus has. The echo sits after the bus's low-pass and
before its volume, so the bus volume scales the tail too, and every bus under it shares it:
a game puts its music and sounds under one bus with an echo, or puts an echo on the master.
Chip music goes through it like any media: `load_song`, then `play_media` on the echo bus (or on
a bus of its own under `music`, so the player's music volume still applies;
`euc_audio_chip` test `chip_music_plays_through_an_echo_bus`). The output is the dry signal
plus `wet` times the loop's output, so the first repeat is `wet` and each later one `feedback`
quieter and once more low-passed. Fields are clamped (delay to 2 s, feedback to 0.95, wet to 1);
a field that is not finite is refused. Tests: the four listed (`tests.rs`; the allocation check
is `the_mixer_allocates_nothing` in `tests/rt_alloc.rs`, which grows, shrinks, turns off and
on echoes on the music bus and the master while music plays), plus
`an_echo_is_clamped_regrown_and_refused_when_not_finite`. Deviations: the WP's
`Bus::with_echo(self, echo) -> Self` became `AudioEngine::set_bus_echo(bus, Option<Echo>)`,
because games never build a `Bus` value (the engine makes buses through `add_bus` and
`add_named_bus`), and an echo can then be changed or taken off while the game runs. The delay
line is not sized at bus creation (32 buses of 2 s would hold 24 MiB for nothing): the game
thread allocates it when the echo is set or its delay outgrows the line, sends it through the
command ring and frees the replaced one when the audio thread hands it back. The line has one
column per output channel rather than being stereo, so 5.1 and 7.1.4 outputs echo on every
channel. Turning an echo off cuts its tail; turning it on again starts from silence.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 10: MARK; built in #1045 (`e7c870d2f`); the audio review of the mixer's real-time path given in the ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### AUD-25 Soft voices for chip songs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** Chip songs can use soft voices beside the pulse, wave and noise channels: a sine with
glide and vibrato, a saw through a resonant low-pass, a triangle and a short woodblock, so a
gentle style's music is written in the same song format.

**Read first.** `euc_audio_chip` (`chip.rs`, `sequencer.rs`), the audio module spec's chip
section.

**Change.** `euc_audio_chip/src/` (a `soft.rs`), the song format's version.

**API.**

```rust
pub enum SoftVoice { Sine, SawLowpass { cutoff_hz: f32, resonance: f32 }, Triangle, Woodblock }
impl SoftVoice { pub fn is_finite(&self) -> bool; }
pub enum ChipEvent { /* as now */ Voice(Option<SoftVoice>) } // None: the chip sound again
impl ChipSynth {
    pub fn set_soft_voice(&mut self, channel: ChipChannel, voice: Option<SoftVoice>);
    pub fn soft_voice(&self, channel: ChipChannel) -> Option<SoftVoice>;
}
pub const CHIP_SONG_VERSION: u32 = 2; // the loader reads 1..=2
```

**Steps.** A song may give a channel a soft voice; the sequencer's notes, vibrato, volume and
the existing `PitchSlide` (the glide) drive it as they drive the pulse channel. The song format's
version goes up by one, and the loader, which today refuses any version but the current one
(`sequencer.rs`), accepts every version up to it, so older songs load unchanged. The style's
echo comes from AUD-24 on the music bus, not from the chip.

**Tests.** `each_voice_has_its_pitch` (zero crossings); `glide_reaches_the_target`;
`old_songs_render_the_same` (hash).

**Settings.** None.

**Done when.** `cargo test -p euc_audio_chip`, clippy and fmt.

**Review.** No game's tunes in tests; tests write their own songs.

**Built.** `euc_audio_chip/src/soft.rs`: `SoftVoice` and the oscillators. A channel
given a soft voice (`ChipEvent::Voice(Some(..))` in a song, or `ChipSynth::set_soft_voice` for
an effect made in code) plays it in place of its chip sound, driven by the same registers:
triggers and frequency writes set its pitch (131,072 / (2048 - f) Hz, or 65,536 on the wave
channel, so a song keeps its notes when it changes voice), the envelope register its level, and
panning, master volume and the output high-pass apply. Notes, `NoteType`'s volume and fade,
vibrato and `PitchSlide` (the glide) drive it on every channel as on a pulse channel, so the
wave and noise channels take notes with a soft voice too (a game puts the sine whistle and the
saw on the pulse channels, a triangle bass on the wave channel and the woodblock on the noise
channel). Pitch and level follow the frame-rate register steps over 4 ms and 2 ms, so glides,
vibrato and envelope steps do not click. The saw is band-limited (polyBLEP) through a
topology-preserving state-variable low-pass; the woodblock is a body and an octave overtone
that decay in about 30 and 12 ms and stop after 0.3 s, whatever the note's length.
`CHIP_SONG_VERSION` is 2; `validate` accepts 1 to 2 and refuses a soft voice in a version 1
song or one that is not finite. Tests (`tests/soft.rs`): `each_voice_has_its_pitch`,
`glide_reaches_the_target`, `the_woodblock_is_short_and_the_others_hold`,
`vibrato_and_volume_drive_a_soft_voice`, `a_track_goes_back_to_its_chip_sound`,
`every_version_up_to_the_current_one_loads`; `old_songs_render_the_same` (`sequencer.rs`) loads
two version 1 songs from RON (every event kind but the new one) and matches a hash recorded on
the build before this change. Echo: the music is played on a bus with an AUD-24 echo
(`chip_music_plays_through_an_echo_bus`). Deviations: `ChipEvent::Voice` takes an
`Option<SoftVoice>`, so a track can go back to its chip sound; the synth gained
`set_soft_voice` and `soft_voice` so effects made in code can use the voices too. The soft voices
are floating-point oscillators: the same on one platform every time, but unlike the chip's
integer channels not promised bit for bit across platforms. On the noise channel with a soft
voice, raw noise notes and drums play the soft voice at its current pitch, not noise.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 11: MARK; built in #1045 (`e7c870d2f`); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### AUD-26 Reverb zones, baked acoustics and mix snapshots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | AUD-34 | todo |

**Scope.** Split from AUD-08. Reverb zones, baked probe descriptors, a native `AudioDevice` on
platform. Mix snapshots bring the `audio_snapshot` tool (`{asset, blend_ms}`, `world.write`) that
AUD-18 left for them, and the agent surface gains a tool to load and drive music (AUD-08).

**Spec.** Evolution path v2.

### AUD-34 Early portal path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | AUD-05 | todo |

**Scope.** Split from AUD-07. Portal-path propagation for doors and interiors: an occluded emitter is heard from the last of up to three
portals on the shortest path, with the path's length and the doors' openness. It reads `PortalGraph`, which WPART-15 (P5, done) built.

**Spec.** Items 11 and 12, Medium tier; evolution path v1.x.

### AUD-35 Granular engine sweeps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | AUD-07 | todo |

**Scope.** Split from AUD-07. Grains from a recorded sweep of an engine, picked by its speed, beside or in place of AUD-07's loops.

**Spec.** Item 15.

## Module rules for implementers

1. The device thread never allocates, frees or locks; `tests/rt_alloc.rs` guards it.
2. Servers never link the mixer or a device; they use `euc_audio_types`.
3. Game music and sounds are game content.

### AUD-27 Sound a game makes itself

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | AUD-08 | review |

**Goal.** From a game's feedback list, entry 18. A game that makes its sound as it plays had to make all of it first, and could not bring a decoder of its own.

**Built (review).**
- `AudioEngine::load_live_sound(name, channels, rate, room_ms)` gives a `LiveSound`. The game pushes samples
  into it from any one thread; `queued()` says how far ahead it is. When it runs dry it is silent, not
  stopped, until `close()`.
- `AudioEngine::load_sound_source(name, format, open)` plays a `SoundSource`, a small trait that gives
  samples and can seek. It is decoded off the audio thread, as a long file is. A decoder for another file
  format goes here.
- Both are played, mixed and placed like any other sound.
- Sound made whole was there before: `AudioEngine::load_media(name, samples, channels, rate)`.

**Tests.** `euc_audio`'s tests of `source.rs`: samples pushed are the samples heard, across a dry spell and
after a seek.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md).

### AUD-28 Cook sound from FLAC, Ogg and MP3

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | AUD-12, APIPE-08 | review |

**Goal.** From a game's feedback list, entry 18: music came as Ogg and MP3 files, and the cook read WAV only.

**Built (review).**
- `.flac`, `.ogg` (Vorbis) and `.mp3` files are sounds wherever `.wav` files are: the cook, the asset database, the
  `asset_*` tools and a client that plays loose sources. Every importer setting works as it does for a WAV.
- `symphonia` 0.6 reads them, unmodified and only in `euc_asset_pipeline`, behind its `sounds` feature: on by default
  there, on in `eucalyptus-cook` and the engine's MCP server, and off in `euc_client`, whose players get the cooked
  package. Without the feature the error names it.
- The silence an encoder adds at each end is cut where the file says how long it is, so loops stay loops.
- A file that is cut short, damaged or fails its checksum is a cook error that names it. Some files give no
  way to tell: an MP3 without its encoder's length note or a FLAC without its length and checksum can be cut short
  unnoticed, and most MP3 frames have no checksum, so a damaged one may be heard.
- Banks and music sets take the first that exists of `.wav`, `.flac`, `.ogg` and `.mp3` for each sound they name.
- The cache key holds the decoder's version, and the kind of host for Vorbis and MP3, whose decoders use
  floating-point maths. WAV keys did not change.

**Limits.** At most 2^28 samples in a file, about 46 minutes of 48 kHz stereo. Ogg files that hold Opus are refused
by name, and AIFF is not read. An MP3 without its encoder's length note keeps its padding. Cooking an Ogg or MP3 to
Opus loses a little quality twice, so cook from FLAC or WAV where there is one.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-7-ruling.md`.

**Tests.** `sound_import.rs`'s unit tests against one sound in all four formats,
`every_sound_format_cooks_and_loads_loose`, and `tests/robustness.rs`.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md).

### AUD-29 The sounds a frame plays reach the device

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | AUD-01 | review |

**Goal.** From a game's feedback list, entry 21. A 3D or 2D game's sounds were silent on a real sound device, and heard
only with no device.

**Cause.** `AudioEngine::update` sends the device what the game played. The client called it only while it mixed a
silent output itself, so with a device nothing was ever sent.

**Built (review).** The client ends each frame's sound with `Audio::idle`, which calls `update` on a device and
mixes where nothing else does. `AudioEngine::mixes_here` says which.

**Tests.** `a_sound_played_in_a_frame_is_heard_on_a_device` in `euc_client`, over a stand-in output whose samples the
test pulls. It is silent without the fix.

**Before `done`.** Someone hears a game on a computer with speakers. The build machines have no sound device.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md).

### AUD-30 Any number of speakers, and a new device when one goes away

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | AUD-29 | review |

**Goal.** Entry 22. A device without stereo gave no sound, and unplugging headphones ended the sound until the next
start.

**Built (review).**
- `OutputHost` finds a device and starts a stream; `AudioEngine::open_device` uses the system's, and
  `AudioEngine::open_host` takes a game's own or a test's.
- A device opens with the speakers and the sample rate it has. The mixer keeps its own, and the feed between them
  changes the rate with a cubic curve and puts stereo on the front pair, or its mean on a single speaker.
- When a device goes away the engine takes its renderer back and opens the next one the system names, looking once a
  second. Sounds go on from where they were, and advance silently while there is none.

**Tests.** `euc_audio`'s: devices with one to eight speakers, another rate, a device unplugged with and without
another to follow. All over a stand-in.

**Before `done`.** On a real computer: a mono headset, a surround set, and headphones pulled out and put back.

**Limits.** A surround set plays stereo on its front pair; nothing is mixed for the other speakers. Looking for a
device off the game's thread, and a game that starts with none, are AUD-32.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md).

### AUD-31 Music plays on through slow frames

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | AUD-29 | review |

**Goal.** Entry 23. Music and long sounds stopped when a frame took longer than their buffer, such as while a level
loads.

**Cause.** A streamed sound was refilled only by `AudioEngine::update`, once a frame.

**Built (review).** While a device plays, a thread of the engine's own looks at the streams five times in the time each
keeps ready (`AudioConfig::stream_buffer_ms`) and refills them. A `SoundSource` a game wrote may therefore be read on
that thread. Headless runs refill in the frame as before, so what they mix does not depend on timing. A page has no
such thread, so there a long frame can still cut music.

A job never refills while that thread runs: one waiting behind a long loading job would keep the thread out.

**Tests.** `euc_audio`'s: a stream plays for longer than its buffer with no `update`, and with every worker of the job
pool busy.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md).

### AUD-32 Sound when a device appears after the start

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | AUD-30 | review |

**Goal.** What entry 22 still asked for: a game started with no output stayed silent until it was started again, and
looking for one ran on the game's thread.

**Built (review).**
- `AudioEngine::wait_for_device` starts without a device; the client uses it when `open_device` finds none. Sounds advance
  silently and the first device that appears plays them from where they are.
- A thread of the engine's own closes the device that went away, looks for the next and opens it: after one second at
  first, then up to every four.
- A Linux computer with neither a sound card nor a sound server is looked at without asking ALSA, which would write a
  page of errors each time.

**Limits.** A page has no such thread and looks as before. Closing the engine waits for that thread, so a sound
driver that hangs in a search holds the exit too.

**Tests.** `euc_audio`'s, over a stand-in: a device that appears after the start, and that the
search and the close run on another thread than the game's.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-8-ruling.md`.

**Before `done`.** With AUD-30's: start a game with no output on a real computer, then plug one in.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md).

### AUD-33 A short sound is heard whole when a frame is slow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | AUD-29 | review |

**Goal.** From a game's feedback list, entry 31. A sound's clock ran from the moment the game asked for it, but it
started at the end of the frame. At 10 frames a second every shot lost its first tenth of a second, which was most of it.

**Built (review).**
- A voice nobody has heard yet starts from its first sample at the first `update` that can start it.
- When it takes the place of another voice it also waits, for up to a quarter of a second, while that one fades out.
- A voice left silent, out of range or over the limit, keeps time from its first `update` and ends when it should.
- Music is as before: it stays on its clock.

**Limits.** A sound still starts at the end of the frame that asked for it, so a slow frame delays it. A game that
called `engine.update()` itself after each sound no longer has to.

**Tests.** `euc_audio`'s, over a stand-in device: a shot and a very short sound in a slow frame, a silent sound that
ends in time, and one that takes a voice. All three fail without the change.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-9-ruling.md`.

**Before `done`.** Hear short sounds in slow frames on a real device.

**Spec.** [audio-engine.md](../../modules/audio/audio-engine.md).
