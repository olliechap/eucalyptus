//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.
//!
//! The `EAM1` container itself is fuzzed in `euc_audio_codec`; these are this crate's readers
//! over it (the whole decode and the stream decoders the mixer pulls from) and the sound bank.

use std::cell::RefCell;
use std::sync::Arc;

use euc_audio::{
    decode_media, encode_media, open_decoder, AudioConfig, AudioEngine, MediaCodec, MusicSet,
    SoundBank,
};
use euc_audio_codec::{encode_opus, OpusEncodeSettings, OpusSignal};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocBound, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// An Opus packet can be 3 bytes (a length and a TOC byte) for 960 frames a channel, so decoded
/// media is legitimately up to 960 * 2 channels * 4 bytes / 3 = 2560 bytes of f32 a byte of
/// input (capped by `MAX_WHOLE_DECODE_SAMPLES`). PCM16 is 2 and IMA ADPCM about 8.
const OPUS_BOUND: AllocBound = AllocBound {
    floor: 1 << 20,
    per_byte: 2_560,
};

fn signal(frames: usize, channels: usize) -> Vec<f32> {
    (0..frames * channels)
        .map(|i| 0.4 * (i as f32 * 0.031).sin())
        .collect()
}

fn media() -> Vec<Vec<u8>> {
    let opus = OpusEncodeSettings {
        kbps: 48,
        signal: OpusSignal::Music,
        lsb_depth: 16,
    };
    vec![
        encode_media(MediaCodec::Pcm16, &[], 1, 8_000).unwrap(),
        encode_media(MediaCodec::Pcm16, &signal(37, 2), 2, 44_100).unwrap(),
        encode_media(MediaCodec::ImaAdpcm, &signal(600, 1), 1, 48_000).unwrap(),
        encode_media(MediaCodec::ImaAdpcm, &signal(30, 2), 2, 22_050).unwrap(),
        encode_opus(&signal(2_000, 1), 1, None, opus).unwrap(),
        encode_opus(&signal(2_000, 2), 2, Some(500), opus).unwrap(),
    ]
}

/// What the mixer's stream refills do: odd buffer sizes, a bounded number of reads, seeks.
fn stream(bytes: &[u8]) {
    let Ok(mut decoder) = open_decoder(Arc::from(bytes)) else {
        return;
    };
    let frames = decoder.format().frames;
    let mut out = vec![0.0f32; 777];
    for _ in 0..32 {
        match decoder.decode(&mut out) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
    for at in [0, frames / 2, frames, u64::MAX] {
        if decoder.seek(at).is_ok() {
            let _ = decoder.decode(&mut out[..3]);
            let _ = decoder.decode(&mut out);
        }
    }
}

const BANK: &str = r#"(
    version: 1,
    name: "ui",
    events: [
        (name: "click", root: Sample(media: "tick", volume_db: 0.0, pitch_semitones: 0.0, looping: true), bus: "ui"),
        (name: "hum", root: Sample(media: "tick", volume_db: 0.0, pitch_semitones: 0.0, looping: true), bus: "ui",
         bindings: [(param: "gain", target: VolumeDb, curve: [(0.0, 0.0), (1.0, -60.0)])]),
        (name: "calls", root: Random(children: [
            Sample(media: "a", volume_db: 0.0, pitch_semitones: 0.0, looping: false),
            Sample(media: "b", volume_db: -2.0, pitch_semitones: 1.0, looping: false),
        ], avoid_repeat: true, volume_jitter_db: 1.0, pitch_jitter_semitones: 0.5), bus: "sfx"),
    ],
)"#;

const MUSIC: &str = r#"(
    version: 1,
    name: "music",
    segments: [
        (name: "a", tempo: (bpm: 120.0, beats_per_bar: 3, changes: [(bar: 2, bpm: 90.5)]), bars: 4,
         layers: [(media: "x"), (media: "y", volume_db: -3.0, level: [(0.2, 0.0), (0.8, 1.0)], fade_in_ms: 200)],
         layer_changes: Beat),
        (name: "b", tempo: (bpm: 61.0), layers: [(media: "x")]),
    ],
    states: [
        (name: "calm", segments: ["a", "b"], end: LoopFrom(1)),
        (name: "won", segments: ["b"], end: Then("calm")),
    ],
    transitions: [(to: Some("won"), via: Some("b"), fade_out_ms: 40)],
    stingers: [(name: "s", media: "z", quantise: Bar, duck_db: 6.0)],
)"#;

fn music_text(bytes: &[u8]) -> Result<MusicSet, euc_audio::AudioError> {
    MusicSet::from_ron(&String::from_utf8_lossy(bytes))
}

/// Plays a set the way a game does, over media of no particular length.
fn play_music(engine: &mut AudioEngine, set: &MusicSet) {
    if set.media().len() > 16 {
        return;
    }
    for name in set.media() {
        if engine.media_named(&name).is_none()
            && engine.load_media(&name, &[0.1; 480], 1, 48_000).is_err()
        {
            return;
        }
    }
    if engine.load_music(set).is_ok() {
        for state in &set.states {
            let id = euc_audio::MusicStateId::from_name(&state.name);
            engine.music_mut().request(id, euc_audio::Quantise::Beat);
            for s in &set.stingers {
                let id = euc_audio::StingerId::from_name(&s.name);
                engine.music_mut().stinger(id);
            }
            engine.mix(4096);
            engine.mix(4096);
        }
        engine.unload_music();
        engine.mix(8192);
    }
    for name in set.media() {
        if let Some(id) = engine.media_named(&name) {
            engine.unload_media(id);
        }
    }
    engine.mix(64);
    engine.mix(64);
}

fn bank_text(bytes: &[u8]) -> Result<SoundBank, euc_audio::AudioError> {
    SoundBank::from_ron(&String::from_utf8_lossy(bytes))
}

#[test]
fn fuzz_decoders() {
    let media = media();
    for seed in &media {
        assert!(decode_media(seed).is_ok());
    }
    let banks: Vec<Vec<u8>> = vec![
        br#"(version: 1, name: "empty")"#.to_vec(),
        BANK.as_bytes().to_vec(),
    ];
    for seed in &banks {
        assert!(bank_text(seed).is_ok());
    }
    let sets = vec![
        br#"(version: 1, name: "empty")"#.to_vec(),
        MUSIC.as_bytes().to_vec(),
    ];
    for seed in &sets {
        assert!(music_text(seed).is_ok());
    }
    let player = RefCell::new(AudioEngine::new(AudioConfig::default()).unwrap());
    // One headless engine for every bank: an engine is costly to make, and each bank is
    // unloaded again.
    let engine = RefCell::new(AudioEngine::new(AudioConfig::default()).unwrap());
    Fuzzer::new(Some(PROBE))
        // Lossy codecs: no round trip.
        .target(
            Target::new("audio_decode_media", media.clone(), |bytes| {
                let _ = decode_media(bytes);
            })
            .alloc_bound(OPUS_BOUND)
            .max_len(64 * 1024),
        )
        .target(
            Target::new("audio_stream_decoder", media, stream)
                .alloc_bound(OPUS_BOUND)
                .max_len(64 * 1024),
        )
        .target(Target::new("audio_bank", banks, move |bytes| {
            round_trip(bytes, bank_text, |bank| bank.to_ron().unwrap().into_bytes());
            // A loaded bank is handed to the engine next.
            if let Ok(bank) = bank_text(bytes) {
                let _ = bank.media();
                let mut engine = engine.borrow_mut();
                if let Ok(handle) = engine.load_bank(&bank) {
                    engine.unload_bank(&handle);
                }
            }
        }))
        .target(Target::new("audio_music", sets, move |bytes| {
            round_trip(bytes, music_text, |set| set.to_ron().unwrap().into_bytes());
            if let Ok(set) = music_text(bytes) {
                play_music(&mut player.borrow_mut(), &set);
            }
        }))
        .run_or_panic();
}
