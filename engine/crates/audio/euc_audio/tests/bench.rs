//! Decoder benchmarks (AUD-01). `bench_*` tests are ignored; the perf gate runs them with
//! `--ignored bench_` and judges what they record against `verify/baselines/`.
//! `bench_stream_decode_*` decodes 20 ms of stereo on the calling thread, as a stream job does;
//! `bench_stream_decode_opus` is the spec's Opus decode row (APIPE-08). `bench_adpcm_mix` mixes one
//! 256-frame block of a resident ADPCM voice, the decode the mixer does itself.

use euc_audio::{encode_media, open_decoder, AudioConfig, AudioEngine, MediaCodec};

fn tone(frames: usize) -> Vec<f32> {
    (0..frames * 2)
        .map(|i| (i as f32 * 0.013).sin() * 0.4)
        .collect()
}

fn bench_decode(name: &str, codec: MediaCodec) {
    let bytes: std::sync::Arc<[u8]> = encode_media(codec, &tone(48_000), 2, 48_000)
        .unwrap()
        .into();
    let mut decoder = open_decoder(bytes).unwrap();
    let mut out = vec![0.0; 960 * 2];
    let mut at = 0u64;
    euc_verify_harness::bench::measure(name, || {
        decoder.seek(at).unwrap();
        at = (at + 960) % 47_000;
        decoder.decode(&mut out).unwrap()
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_stream_decode_pcm16() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench_decode("euc_audio::bench_stream_decode_pcm16", MediaCodec::Pcm16);
}

#[test]
#[ignore = "a benchmark"]
fn bench_stream_decode_adpcm() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench_decode("euc_audio::bench_stream_decode_adpcm", MediaCodec::ImaAdpcm);
}

#[test]
#[ignore = "a benchmark"]
fn bench_stream_decode_opus() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // A second of stereo at the music bitrate, decoded 20 ms at a time from seeks, as a stream
    // job refills; the seek pre-roll is part of the cost when a voice starts, not here.
    let bytes = euc_audio_codec::encode_opus(
        &tone(48_000),
        2,
        None,
        euc_audio_codec::OpusEncodeSettings {
            kbps: 128,
            signal: euc_audio_codec::OpusSignal::Music,
            lsb_depth: 24,
        },
    )
    .unwrap();
    let mut decoder = open_decoder(bytes.into()).unwrap();
    let mut out = vec![0.0; 960 * 2];
    euc_verify_harness::bench::measure("euc_audio::bench_stream_decode_opus", || {
        if decoder.decode(&mut out).unwrap() == 0 {
            decoder.seek(0).unwrap();
        }
    });
}

#[test]
#[ignore = "a benchmark"]
fn bench_adpcm_mix() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut audio, mut renderer) = AudioEngine::with_renderer(AudioConfig::default()).unwrap();
    let bytes = encode_media(MediaCodec::ImaAdpcm, &tone(48_000), 2, 48_000).unwrap();
    let media = audio.load_media_encoded("tone", bytes, 0).unwrap();
    let master = audio.master();
    audio.play_media(media, master, 0.5, true).unwrap();
    audio.update();
    let mut out = vec![0.0; 256 * renderer.channels()];
    euc_verify_harness::bench::measure("euc_audio::bench_adpcm_mix", || renderer.process(&mut out));
}

/// The spec's voice selection row: 2,048 virtual voices, 256 real ones, inside one update. They are
/// 128 vehicles, each an engine of load over rpm with 6 loops a side, and 4 loops more.
#[test]
#[ignore = "a benchmark"]
fn bench_select() {
    use euc_audio::{
        ContainerNode, ParamDesc, ParamId, SoundBank, SoundEvent, SoundEventId, BANK_VERSION,
    };
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (mut audio, mut renderer) = AudioEngine::with_renderer(AudioConfig::default()).unwrap();
    audio.load_media("loop", &tone(48_000), 2, 48_000).unwrap();
    let sample = || ContainerNode::Sample {
        media: "loop".into(),
        volume_db: -40.0,
        pitch_semitones: 0.0,
        looping: true,
    };
    let rpm = || ContainerNode::Blend {
        param: "rpm".into(),
        children: (1..=6).map(|i| (i as f32 * 1000.0, sample())).collect(),
        follow_pitch: true,
    };
    let load = ContainerNode::Blend {
        param: "load".into(),
        children: vec![(0.0, rpm()), (1.0, rpm())],
        follow_pitch: false,
    };
    let mut event = SoundEvent::simple("engine", "loop", "sfx");
    event.params = ["rpm", "load"]
        .map(|name| ParamDesc {
            name: name.into(),
            min: 0.0,
            max: 7000.0,
            default: 0.0,
            interp_ms: 0,
        })
        .to_vec();
    event.root = ContainerNode::Layer {
        children: vec![load, sample(), sample(), sample(), sample()],
    };
    let bank = SoundBank {
        version: BANK_VERSION,
        name: "bench".into(),
        events: vec![event],
    };
    audio.load_bank(&bank).unwrap();
    let ids = ["rpm", "load"].map(ParamId::from_name);
    let engines: Vec<_> = (0..128)
        .map(|i| {
            let rpm = 1000.0 + i as f32 * 40.0;
            let event = SoundEventId::from_name("engine");
            audio.post(event, None, &[(ids[0], rpm), (ids[1], 0.5)])
        })
        .collect();
    let mut out = vec![0.0; 256 * renderer.channels()];
    for _ in 0..8 {
        audio.update();
        renderer.process(&mut out);
    }
    let stats = audio.stats();
    assert_eq!((stats.real_voices, audio.voices().len()), (256, 2048));
    let mut frame = 0u32;
    euc_verify_harness::bench::measure("euc_audio::bench_select", || {
        frame += 1;
        for (i, engine) in engines.iter().enumerate() {
            let rpm = 1000.0 + ((frame * 7 + i as u32 * 40) % 5000) as f32;
            audio.set_param(*engine, ids[0], rpm, 60);
        }
        audio.update();
        renderer.process(&mut out[..2]);
    });
}
