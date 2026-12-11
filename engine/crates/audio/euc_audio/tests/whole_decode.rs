//! AUD-21: the runtime's whole decode (resident encoded media, decoded once at load through
//! `rt.rs`) allocates in proportion to what decodes, not to the length the header declares. Its
//! own binary, so the allocator counts only this load.
#![cfg(all(feature = "opus", not(target_arch = "wasm32")))]

use euc_audio::{encode_media, AudioConfig, AudioEngine, AudioError, MediaCodec};
use euc_audio_codec::{
    media_format, FRAME_SAMPLES, HEADER_BYTES, MAGIC, MAX_WHOLE_DECODE_SAMPLES, OPUS_RATE,
    SEEK_INTERVAL,
};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// A one-byte CELT 20 ms packet with no frame data, which decodes as concealment.
const CONCEAL: u8 = 31 << 3;
/// A one-byte code 3 packet: its frame count byte is missing, so libopus refuses it.
const INVALID: u8 = (31 << 3) | 3;

/// Mono Opus media of `packets` one-byte packets, about 3 bytes a packet for 960 frames each,
/// with packet `bad` (if any) one libopus refuses. The header and every length are well formed.
fn one_byte_packets(packets: u32, bad: Option<u32>) -> Vec<u8> {
    let pre_skip = 312u16;
    let frames = u64::from(packets) * FRAME_SAMPLES as u64 - u64::from(pre_skip);
    let index_count = packets.div_ceil(u32::from(SEEK_INTERVAL));
    let mut m = Vec::with_capacity(HEADER_BYTES);
    m.extend(MAGIC);
    m.push(MediaCodec::Opus.id());
    m.push(1);
    m.extend([0, 0]);
    m.extend(OPUS_RATE.to_le_bytes());
    m.extend(frames.to_le_bytes());
    m.extend(pre_skip.to_le_bytes());
    m.extend((FRAME_SAMPLES as u16).to_le_bytes());
    m.extend(SEEK_INTERVAL.to_le_bytes());
    m.extend(0u16.to_le_bytes());
    m.extend(packets.to_le_bytes());
    m.extend(index_count.to_le_bytes());
    m.extend(u64::MAX.to_le_bytes());
    m.extend(0u64.to_le_bytes());
    for k in 0..index_count {
        m.extend((k * u32::from(SEEK_INTERVAL) * 3).to_le_bytes());
    }
    for k in 0..packets {
        m.extend(1u16.to_le_bytes());
        m.push(if Some(k) == bad { INVALID } else { CONCEAL });
    }
    m
}

fn engine() -> AudioEngine {
    let config = AudioConfig {
        memory_budget_bytes: 256 * 1024 * 1024,
        ..AudioConfig::default()
    };
    AudioEngine::with_renderer(config).unwrap().0
}

#[test]
#[cfg_attr(miri, ignore)]
fn a_whole_decode_allocates_for_what_decodes() {
    let at_cap = (MAX_WHOLE_DECODE_SAMPLES / FRAME_SAMPLES) as u32;
    let mut audio = engine();

    // Declared at the cap, refused at packet 100: the load fails having decoded about two
    // seconds, so nothing near the declared 49 MB (46.9 MiB) is allocated.
    let refused = one_byte_packets(at_cap, Some(100));
    let declared = media_format(&refused).unwrap().frames as u64 * 4;
    assert!(declared > 40 * 1024 * 1024, "{declared}");
    GLOBAL.reset_largest();
    assert!(audio.load_media_encoded("refused", refused, 0).is_err());
    let largest = GLOBAL.largest_allocation();
    assert!(
        largest <= 1024 * 1024,
        "{largest} bytes at once for media refused at packet 100 of {at_cap}"
    );

    // The same media whole decodes to its declared length, and no allocation is larger than
    // the decoded samples.
    let whole = one_byte_packets(at_cap, None);
    let frames = media_format(&whole).unwrap().frames;
    GLOBAL.reset_largest();
    let id = audio.load_media_encoded("whole", whole, 0).unwrap();
    let largest = GLOBAL.largest_allocation();
    assert_eq!(audio.media_named("whole"), Some(id));
    assert!(
        largest <= frames * 4,
        "{largest} bytes at once for {frames} decoded samples"
    );
}

/// AUD-23 (the AUD-21 review's N2): a resident load whose declared decoded size is over what
/// the budget has left is refused before anything is decoded, as the browser's path refuses it,
/// so a small file of concealment packets cannot make the load allocate its declared size first.
#[test]
#[cfg_attr(miri, ignore)]
fn a_resident_load_over_the_remaining_budget_is_refused_before_it_decodes() {
    let at_cap = (MAX_WHOLE_DECODE_SAMPLES / FRAME_SAMPLES) as u32;
    let media = one_byte_packets(at_cap, None);
    let declared = media_format(&media).unwrap().frames * 4;
    assert!(declared > 40 * 1024 * 1024, "{declared}");
    // Room for the declared size, until a 1 MiB sound takes some of it.
    let config = AudioConfig {
        memory_budget_bytes: declared + 512 * 1024,
        ..AudioConfig::default()
    };
    let mut audio = AudioEngine::with_renderer(config).unwrap().0;
    let sound = encode_media(MediaCodec::Pcm16, &vec![0.25; 256 * 1024], 1, 48_000).unwrap();
    let first = audio.load_media_encoded("first", sound, 0).unwrap();

    GLOBAL.reset_largest();
    let refused = audio.load_media_encoded("over", media.clone(), 0);
    let largest = GLOBAL.largest_allocation();
    assert!(
        matches!(refused, Err(AudioError::BudgetExceeded)),
        "{refused:?}"
    );
    assert!(
        largest <= 64 * 1024,
        "{largest} bytes at once for media refused by the budget before decoding"
    );
    assert_eq!(audio.media_named("over"), None);

    // With the first sound gone the same media fits, and decodes.
    audio.unload_media(first);
    audio.load_media_encoded("over", media, 0).unwrap();
}
