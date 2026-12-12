//! AUD-23: a resident load whose declared decoded size is over what the budget has left is
//! refused before it decodes. Its own binary, so the allocator counts only this load
//! (reviews/p4m-pr1033-review.md C1: beside `whole_decode.rs`'s test, libtest's parallel threads
//! counted each other's allocations).
#![cfg(all(feature = "opus", not(target_arch = "wasm32")))]

mod opus_packets;

use euc_audio::{encode_media, AudioConfig, AudioEngine, AudioError, MediaCodec};
use euc_audio_codec::{media_format, FRAME_SAMPLES, MAX_WHOLE_DECODE_SAMPLES};
use euc_memory::CountingAllocator;
use opus_packets::one_byte_packets;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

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
