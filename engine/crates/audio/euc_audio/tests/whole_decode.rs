//! AUD-21: the runtime's whole decode (resident encoded media, decoded once at load through
//! `rt.rs`) allocates in proportion to what decodes, not to the length the header declares. Its
//! own binary, so the allocator counts only this load.
#![cfg(all(feature = "opus", not(target_arch = "wasm32")))]

mod opus_packets;

use euc_audio::{AudioConfig, AudioEngine};
use euc_audio_codec::{media_format, FRAME_SAMPLES, MAX_WHOLE_DECODE_SAMPLES};
use euc_memory::CountingAllocator;
use opus_packets::one_byte_packets;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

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
