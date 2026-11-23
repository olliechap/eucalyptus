//! AUD-17: a whole decode's largest single allocation stays under the 64 MiB one input may
//! cause, at the cap and past it. Its own binary, so the allocator counts only this decode.

use euc_audio_codec::{
    decode_media, media_format, MediaCodec, FRAME_SAMPLES, HEADER_BYTES, MAGIC,
    MAX_WHOLE_DECODE_SAMPLES, OPUS_RATE, SEEK_INTERVAL,
};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// The largest single allocation one input may cause.
const MAX_ALLOCATION: u64 = 64 * 1024 * 1024;

/// Mono Opus media of `packets` one-byte packets (a CELT 20 ms TOC with no frame data, which
/// decodes as concealment): about 3 bytes a packet for 960 frames each.
fn one_byte_packets(packets: u32) -> Vec<u8> {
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
    for _ in 0..packets {
        m.extend(1u16.to_le_bytes());
        m.push(31 << 3);
    }
    m
}

#[test]
#[cfg_attr(miri, ignore)]
fn a_whole_decode_at_the_cap_allocates_under_max_allocation() {
    // The most packets whose frames fit the cap, and two packets past it.
    let at_cap = (MAX_WHOLE_DECODE_SAMPLES / FRAME_SAMPLES) as u32;
    let media = one_byte_packets(at_cap);
    let frames = media_format(&media).unwrap().frames as usize;
    assert!(frames <= MAX_WHOLE_DECODE_SAMPLES);
    assert!(frames + FRAME_SAMPLES > MAX_WHOLE_DECODE_SAMPLES);
    GLOBAL.reset_largest();
    let (pcm, _) = decode_media(&media).unwrap();
    let largest = GLOBAL.largest_allocation();
    assert_eq!(pcm.len(), frames);
    assert!(
        largest <= MAX_ALLOCATION,
        "{largest} bytes at once for {frames} samples"
    );
    drop(pcm);

    let past = one_byte_packets(at_cap + 2);
    GLOBAL.reset_largest();
    assert!(decode_media(&past).is_err());
    assert!(GLOBAL.largest_allocation() <= MAX_ALLOCATION);
}
