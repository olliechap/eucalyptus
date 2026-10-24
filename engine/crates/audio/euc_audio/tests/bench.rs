//! Decoder benchmarks (AUD-01). `bench_*` tests are ignored; the perf gate runs them with
//! `--ignored bench_` and judges what they record against `verify/baselines/`.
//! `bench_stream_decode_*` decodes 20 ms of stereo on the calling thread, as a stream job does;
//! APIPE-08 adds its codec's row beside the spec's `bench_opus`. `bench_adpcm_mix` mixes one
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
    bench_decode("euc_audio::bench_stream_decode_pcm16", MediaCodec::Pcm16);
}

#[test]
#[ignore = "a benchmark"]
fn bench_stream_decode_adpcm() {
    bench_decode("euc_audio::bench_stream_decode_adpcm", MediaCodec::ImaAdpcm);
}

#[test]
#[ignore = "a benchmark"]
fn bench_adpcm_mix() {
    let (mut audio, mut renderer) = AudioEngine::with_renderer(AudioConfig::default()).unwrap();
    let bytes = encode_media(MediaCodec::ImaAdpcm, &tone(48_000), 2, 48_000).unwrap();
    let media = audio.load_media_encoded("tone", bytes, 0).unwrap();
    let master = audio.master();
    audio.play_media(media, master, 0.5, true).unwrap();
    audio.update();
    let mut out = vec![0.0; 256 * renderer.channels()];
    euc_verify_harness::bench::measure("euc_audio::bench_adpcm_mix", || renderer.process(&mut out));
}
