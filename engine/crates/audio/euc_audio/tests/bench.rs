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
