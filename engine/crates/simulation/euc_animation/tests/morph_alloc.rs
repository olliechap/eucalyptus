//! A cooked clip's morph weights decode within a budget (ANIM-06, done-sweep batch 11 B2).
//!
//! This binary holds one test, so the counting allocator sees only its allocations.

use std::sync::Arc;

use euc_animation::fixture::biped;
use euc_animation::{AnimClip, Skeleton, MAX_MORPH_FLOATS};
use euc_asset_pipeline::anim::{QuantChannel, Track};
use euc_asset_pipeline::ir::AnimPath;
use euc_asset_pipeline::CompressedClip;

#[global_allocator]
static COUNTING: euc_memory::CountingAllocator = euc_memory::CountingAllocator::new();

/// The most a refused clip may allocate at once. The old code decoded the first clip below into
/// 24 MB of weights before anything could refuse it.
const BOUND: u64 = 64 * 1024;

/// A clip of `seconds` at `rate` whose one track drives `weights` morph weights on `node`, every
/// one a constant (0 bits), so the payload holds no bytes a frame.
fn constant_weights(
    node: u32,
    seconds: f32,
    rate: f32,
    frames: u32,
    weights: usize,
) -> CompressedClip {
    let constant = QuantChannel {
        min: 0.25,
        step: 0.0,
        bits: 0,
        data: Vec::new(),
    };
    CompressedClip {
        name: "crafted".into(),
        duration: seconds,
        sample_rate: rate,
        frame_count: frames,
        tracks: vec![Track {
            node,
            path: AnimPath::Weights,
            channels: vec![constant; weights],
        }],
    }
}

#[test]
fn morph_weights_decode_within_the_budget() {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let node = skel.nodes.len() as u32 + 7;
    let largest = |clip: &CompressedClip| {
        COUNTING.reset_largest();
        let result = AnimClip::from_compressed(clip, &skel);
        (result, COUNTING.largest_allocation())
    };

    // 60 s at 1000 Hz, the most an `.mclip` allows, with 100 constant weights: about 1.3 KB
    // encoded, 6 million floats decoded.
    let crafted = constant_weights(node, 60.0, 1000.0, 60_001, 100);
    let bytes = crafted.encode().len();
    println!("crafted payload: {bytes} bytes");
    assert!(bytes < 4096, "the crafted payload is {bytes} bytes");
    let (result, largest_bytes) = largest(&crafted);
    println!("crafted clip: largest allocation {largest_bytes} bytes");
    assert!(
        largest_bytes <= BOUND,
        "the crafted clip allocated {largest_bytes} bytes at once"
    );
    let e = result.unwrap_err().to_string();
    assert!(e.contains("morph weights decode to 6060101 floats"), "{e}");

    // A frame count no `.mclip` would carry, through the public API: refused before any frame.
    let (result, largest_bytes) = largest(&constant_weights(node, 60.0, 1e9, u32::MAX, 1));
    assert!(largest_bytes <= BOUND, "{largest_bytes} bytes at once");
    assert!(result.is_err());

    // Up to the budget a clip still decodes, and its keys stay under it.
    let frames = 60_001;
    let weights = MAX_MORPH_FLOATS / frames as usize - 1;
    let (result, largest_bytes) = largest(&constant_weights(node, 60.0, 1000.0, frames, weights));
    println!("{weights} weights: largest allocation {largest_bytes} bytes");
    assert!(largest_bytes <= (MAX_MORPH_FLOATS * 4) as u64);
    let clip = result.unwrap();
    assert_eq!(clip.morph_nodes().collect::<Vec<_>>(), [(node, weights)]);
    let mut out = vec![0.0; weights];
    assert!(clip.sample_morph_weights(node, 30.0, &mut out));
    assert!(out.iter().all(|&w| w == 0.25));
}
