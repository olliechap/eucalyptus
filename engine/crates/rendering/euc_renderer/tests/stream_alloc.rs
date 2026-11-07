//! REND-27: writing a streaming texture every frame allocates nothing after the first frame.
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

use euc_memory::CountingAllocator;
use euc_renderer::Canvas2d;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

fn main() {
    let canvas = Canvas2d::default();
    let (w, h) = (320u32, 180u32);
    let tex = canvas.create_streaming_texture(w, h).unwrap();
    // The game's own frame buffer, reused as a CPU-drawn game would.
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let patch = vec![255u8; 16 * 16 * 4];
    canvas.write_texture(tex, &pixels).unwrap();
    let before = allocations();
    for frame in 0..600u32 {
        let len = pixels.len();
        pixels[(frame as usize * 4) % len] = frame as u8;
        canvas.write_texture(tex, &pixels).unwrap();
        canvas
            .write_rect(tex, [frame % (w - 16), frame % (h - 16), 16, 16], &patch)
            .unwrap();
    }
    let allocated = allocations() - before;
    assert_eq!(
        allocated, 0,
        "600 frames of writes allocated {allocated} times"
    );
    println!("renderer stream alloc: streaming writes allocate nothing");
}
