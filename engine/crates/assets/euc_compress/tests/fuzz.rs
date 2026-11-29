//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.
//!
//! libzstd allocates through C `malloc`, which the counting allocator does not see; what it does
//! see is the output buffer a caller sizes from the frame header, which these targets cap as
//! `euc_io` does (no `.mpak` block is larger than the window limit).

use euc_compress::{
    compress_zstd, zstd_frame_content_size, BlockDecoder, CompressError, DecoderDict, EncoderDict,
    MAX_WINDOW_LOG,
};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// The largest output a caller allocates for one frame: the window limit, twice the largest
/// `.mpak` block.
const MAX_OUTPUT: u64 = 1 << MAX_WINDOW_LOG;

/// Data that compresses like cooked content: runs, a small alphabet and some noise.
fn sample(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|i| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if (state >> 16).is_multiple_of(4) {
                (state >> 24) as u8
            } else {
                b"euc.mesh vertex "[i % 16]
            }
        })
        .collect()
}

fn compress(src: &[u8], level: u8, dict: Option<&EncoderDict>) -> Vec<u8> {
    let mut out = Vec::new();
    compress_zstd(src, level, dict, &mut out).unwrap();
    out
}

/// What a caller does with a block: read the stated size, refuse one too large, decode.
fn decompress(frame: &[u8], dict: Option<&DecoderDict>) -> Result<Vec<u8>, CompressError> {
    let size = zstd_frame_content_size(frame)?;
    if size > MAX_OUTPUT {
        return Err(CompressError::ContentSize {
            content: Some(size),
            output: MAX_OUTPUT,
        });
    }
    let mut out = vec![0u8; size as usize];
    BlockDecoder::new()?.decompress_zstd(frame, &mut out, dict)?;
    Ok(out)
}

fn frames() -> Vec<Vec<u8>> {
    vec![
        compress(&[], 3, None),
        compress(b"euc", 1, None),
        compress(&sample(300, 1), 3, None),
        compress(&sample(4096, 2), 19, None),
        compress(&[7u8; 2000], 9, None),
    ]
}

fn dictionary() -> Vec<u8> {
    sample(2048, 6)
}

fn dict_frames(encoder: &EncoderDict) -> Vec<Vec<u8>> {
    let dict = dictionary();
    let mut src = dict[100..900].to_vec();
    src.extend(&dict[1000..1400]);
    vec![
        compress(&src, 9, Some(encoder)),
        compress(&dict[..64], 9, Some(encoder)),
        compress(&[], 9, Some(encoder)),
    ]
}

#[test]
fn fuzz_decoders() {
    let encoder = EncoderDict::new(&dictionary(), 9).unwrap();
    let decoder = DecoderDict::new(&dictionary()).unwrap();
    let frames = frames();
    let dict_frames = dict_frames(&encoder);
    for frame in &frames {
        assert!(decompress(frame, None).is_ok());
    }
    for frame in &dict_frames {
        assert!(decompress(frame, Some(&decoder)).is_ok());
    }
    let probe_frame = dict_frames[0].clone();

    Fuzzer::new(Some(PROBE))
        // Re-compressing decoded bytes need not give the input frame back, but it is one-shot
        // and deterministic, so writing a decoded value twice gives the same frame.
        .target(Target::new("compress_zstd_block", frames, |bytes| {
            round_trip(bytes, |b| decompress(b, None), |out| compress(out, 3, None));
        }))
        .target(Target::new("compress_zstd_dict_block", dict_frames, {
            let encoder = EncoderDict::new(&dictionary(), 9).unwrap();
            let decoder = DecoderDict::new(&dictionary()).unwrap();
            move |bytes| {
                round_trip(
                    bytes,
                    |b| decompress(b, Some(&decoder)),
                    |out| compress(out, 9, Some(&encoder)),
                );
            }
        }))
        // A dictionary shipped in a package: prepare it, then decode a block with it.
        .target(
            Target::new(
                "compress_zstd_dictionary",
                vec![dictionary(), dictionary()[..256].to_vec()],
                move |bytes| {
                    if let Ok(dict) = DecoderDict::new(bytes) {
                        let _ = decompress(&probe_frame, Some(&dict));
                    }
                },
            )
            .max_len(64 * 1024),
        )
        .run_or_panic();
}
