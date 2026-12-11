//! Opus media of one-byte packets for the whole decode tests (`whole_decode.rs` and
//! `whole_decode_budget.rs`), each its own binary with its own counting allocator.

use euc_audio::MediaCodec;
use euc_audio_codec::{FRAME_SAMPLES, HEADER_BYTES, MAGIC, OPUS_RATE, SEEK_INTERVAL};

/// A one-byte CELT 20 ms packet with no frame data, which decodes as concealment.
const CONCEAL: u8 = 31 << 3;
/// A one-byte code 3 packet: its frame count byte is missing, so libopus refuses it.
const INVALID: u8 = (31 << 3) | 3;

/// Mono Opus media of `packets` one-byte packets, about 3 bytes a packet for 960 frames each,
/// with packet `bad` (if any) one libopus refuses. The header and every length are well formed.
pub fn one_byte_packets(packets: u32, bad: Option<u32>) -> Vec<u8> {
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
