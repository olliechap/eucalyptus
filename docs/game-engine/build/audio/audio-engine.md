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
- **Missing:** vehicle loops, music state, reverb zones and baked acoustics, voice
  chat. Settings: 24 keys, 20 live. (Since built: `euc_audio_types`, ADPCM and Opus with
  streaming (AUD-01, APIPE-08), and `euc_audio_world` with an `AcousticQuery` over physics (AUD-05).)
- AUD-04 (review): `capture.rs` (`capture`, `encode_wav16`), `AudioEngine::voices`, and engine-mcp's
  `audio_*` tools over a headless engine.

## Work packages

### AUD-02 Server-safe audio types

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | — | review |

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

### AUD-03 Move the chip synth into its own crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** `chip.rs` and `sequencer.rs` move to `euc_audio_chip` (L2), which depends on `euc_audio`
for media loading, so the core mixer has no retro-synth code (RFC-002 "when touched" item).

**Read first.** `src/chip.rs`, `src/sequencer.rs`, `load_chip_song` in `src/engine.rs`.

**Change.** Move the code and tests; `load_chip_song` becomes `euc_audio_chip::load_song(&mut AudioEngine, ..)`.
Add the crate to `LAYERS`, the workspace and the module spec's crate list.

**Tests.** Every moved test passes.

**Done when.** `cargo test -p euc_audio -p euc_audio_chip`;
`cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** No behaviour change: chip render goldens identical.

### AUD-04 Agent surface and capture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** `audio.*` tools (list voices and buses, post an event, read stats) and `audio.capture`,
which records the mix to WAV in headless runs.

**Tests.** Contract tests; `capture_matches_offline_golden`.

**Done when.** `cargo test -p euc_audio -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Capture runs off the real-time thread.

### AUD-01 Compressed decoding and streaming

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** Media can be ADPCM (decoded in the mixer, cheap), and a codec-agnostic `StreamDecoder`
path (kernel jobs, ring at least 200 ms ahead) streams music and long ambiences instead of keeping
them in memory as PCM. APIPE-08's long-form codec plugs into that path.

**Read first.** Module spec task slicing step 6; `src/ring.rs`.

**Tests.** `adpcm_round_trip_snr`; the soak test keeps the ring ≥ 200 ms ahead; decoder bench row;
the allocation test still passes.

**Done when.** `cargo test -p euc_audio`; `cargo run -p xtask -- ci`.

**Review.** Decoders never run on the device thread except ADPCM.

### AUD-05 World acoustics adapter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | AUD-02 | review |

**Goal.** `euc_audio_world` (L3) syncs listener and emitters from the ECS and implements
`AcousticQuery` over physics' `SceneQuery`, so occlusion uses real geometry.

**Read first.** Module spec task slicing step 9; `cue.rs` (`occlusion_rays`, `combine_rays`).

**Tests.** Against a fake physics world first, then the door fixture with real `SceneQuery`.

**Done when.** `cargo test -p euc_audio_world`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Raycasts are batched and gathered outside the mixer.

### AUD-06 Finish the competitive cue bar

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | AUD-05 | review |

**Goal.** The P3 cue bar holds in the slice: HRTF for the nearest 64 voices, distance bands, 3 dB
duck cap, direct-path occlusion, a 30 ms marker. Gate: the cue-sector test and the duck measurement.

**Tests.** `cue_sector_identified_under_fire` (headless bots); duck measurement.

**Done when.** `cargo test -p euc_audio -p euc_audio_world`; `cargo run -p xtask -- ci`.

**Review.** No setting turns cues off in the competitive profile.

### AUD-07 Vehicle loops and the early portal path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-07 | todo |

**Scope.** Engine and tyre loops driven by vehicle telemetry parameters; portal-path propagation for
doors and interiors.

**Spec.** Evolution path v1.x (P4).

### AUD-08 Music state, reverb zones and baked acoustics

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | AUD-07 | todo |

**Scope.** `MusicState` with bar-quantised transitions, reverb zones, baked probe descriptors, a native
`AudioDevice` on platform. Gate: bar-quantised transition test.

**Spec.** Task slicing step 11; Evolution path v2.

### AUD-09 Voice playback and microphone

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | AUD-08 | todo |

**Scope.** `push_voice`, proximity and radio voice, microphone capture at 48 kHz.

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
| P3a | S | — | review |

**Scope.** The `audio_*` tools live in `euc_engine_mcp/src/audio.rs` today. Move them into `euc_audio`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

## Module rules for implementers

1. The device thread never allocates, frees or locks; `tests/rt_alloc.rs` guards it.
2. Servers never link the mixer or a device; they use `euc_audio_types`.
3. Game music and sounds are game content.
