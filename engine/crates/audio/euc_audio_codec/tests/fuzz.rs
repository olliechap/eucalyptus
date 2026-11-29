//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::sync::Arc;

use euc_audio_codec::{
    decode_adpcm_block, decode_media, encode_media, encode_opus, media_data, media_format,
    MediaCodec, OpusEncodeSettings, OpusInfo, OpusSignal, OpusStream, ADPCM_BLOCK_FRAMES,
};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocBound, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// A tone and a sweep, at most half scale.
fn signal(frames: usize, channels: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|f| {
            let t = f as f32 / 48_000.0;
            (0..channels).map(move |c| {
                let sweep = (std::f32::consts::TAU * (110.0 + 400.0 * t) * t).sin();
                let tone = (std::f32::consts::TAU * (440.0 + 220.0 * c as f32) * t).sin();
                0.3 * tone + 0.2 * sweep
            })
        })
        .collect()
}

/// PCM16 and IMA ADPCM media, mono and stereo, empty and across ADPCM blocks.
fn pcm_media() -> Vec<Vec<u8>> {
    let mut seeds = Vec::new();
    for codec in [MediaCodec::Pcm16, MediaCodec::ImaAdpcm] {
        seeds.push(encode_media(codec, &[], 1, 8_000).unwrap());
        seeds.push(encode_media(codec, &signal(40, 1), 1, 22_050).unwrap());
        seeds.push(encode_media(codec, &signal(ADPCM_BLOCK_FRAMES + 7, 2), 2, 48_000).unwrap());
    }
    seeds
}

/// Opus media: mono and stereo, short, with and without a loop.
fn opus_media() -> Vec<Vec<u8>> {
    let music = OpusEncodeSettings {
        kbps: 64,
        signal: OpusSignal::Music,
        lsb_depth: 16,
    };
    let voice = OpusEncodeSettings {
        kbps: 24,
        signal: OpusSignal::Voice,
        lsb_depth: 16,
    };
    vec![
        encode_opus(&signal(10, 1), 1, None, voice).unwrap(),
        encode_opus(&signal(4_800, 2), 2, None, music).unwrap(),
        encode_opus(&signal(3_000, 1), 1, Some(960), music).unwrap(),
    ]
}

/// What the mixer and the streaming decode do with Opus media (as `fuzz/fuzz_targets/
/// eam_decode.rs`): odd buffer sizes so reads cross packet edges, a bounded number of them, then
/// a seek back and a seek to the loop start.
fn stream_opus(bytes: &[u8]) {
    let Ok(mut stream) = OpusStream::open(Arc::from(bytes)) else {
        return;
    };
    let info = stream.info();
    let mut out = [0.0f32; 1_001];
    for _ in 0..64 {
        match stream.decode(&mut out) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let _ = stream.seek(0);
    let _ = stream.decode(&mut out);
    if let Some(start) = info.loop_start {
        let _ = stream.seek(start);
        let _ = stream.decode(&mut out);
    }
    let _ = stream.seek(u64::MAX);
    let _ = stream.decode(&mut out);
}

#[test]
fn fuzz_decoders() {
    let pcm = pcm_media();
    let opus = opus_media();
    for seed in pcm.iter().chain(&opus) {
        assert!(decode_media(seed).is_ok());
    }
    for seed in &opus {
        assert!(OpusInfo::parse(seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("eam_pcm_adpcm", pcm, |bytes| {
            // Opus has its own target and bound.
            let Ok(format) = media_format(bytes) else {
                return;
            };
            match format.codec {
                MediaCodec::Pcm16 => round_trip(
                    bytes,
                    |b| decode_media(b).map(|(pcm, format)| (pcm, format)),
                    |(pcm, format)| {
                        encode_media(MediaCodec::Pcm16, pcm, format.channels, format.sample_rate)
                            .unwrap()
                    },
                ),
                // Re-encoding ADPCM is lossy, so a second encode need not match the first:
                // decode only, whole and a block at a time as the mixer does.
                MediaCodec::ImaAdpcm => {
                    let _ = decode_media(bytes);
                    let mut block = vec![0.0; ADPCM_BLOCK_FRAMES * format.channels];
                    let blocks = format.frames.div_ceil(ADPCM_BLOCK_FRAMES as u64).min(4);
                    for b in 0..=blocks as usize {
                        let _ = decode_adpcm_block(
                            media_data(bytes),
                            format.channels,
                            format.frames,
                            b,
                            &mut block,
                        );
                    }
                }
                _ => {}
            }
        }))
        .target(
            Target::new("eam_opus", opus, |bytes| {
                // Lossy: no round trip.
                let _ = OpusInfo::parse(bytes);
                if media_format(bytes).is_err() {
                    return;
                }
                let _ = decode_media(bytes);
                stream_opus(bytes);
            })
            // An Opus packet can be 3 bytes (a length and a TOC byte) for 960 frames a channel,
            // so a whole decode legitimately yields 960 * 2 channels * 4 bytes / 3 = 2560 bytes
            // of f32 a byte of input (capped by `MAX_WHOLE_DECODE_SAMPLES`).
            .alloc_bound(AllocBound {
                floor: 1 << 20,
                per_byte: 2_560,
            })
            .max_len(64 * 1024),
        )
        .run_or_panic();
}
