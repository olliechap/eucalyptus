//! MEM-07: the frame allocator's benches, the module spec's `bench_frame_alloc` (64 B; 2 ns
//! target, 4 ns limit) and `bench_frame_reset` (1 µs, limit 5 µs) rows, on a virtual frame
//! arena and on a virtual `Arena`. Release measurements, not tests:
//! `cargo test -p euc_memory --release --test bench_arena -- --ignored --nocapture --test-threads 1`.
//! They print their numbers and write no `verify/baselines` samples (the qa-lead's). Their
//! targets are for the reference machine; elsewhere the numbers are a before-and-after
//! comparison only.

// A bench measures wall time; nothing here runs on the fixed tick.
#![allow(clippy::disallowed_methods)]

use std::hint::black_box;
use std::time::Instant;

use euc_memory::{Arena, FrameArena, MemTag};

/// Allocations of 64 B a frame in `bench_frame_alloc`: 4 MiB, inside one commit after the first
/// frame.
const ALLOCS: usize = 64 * 1024;
/// Frames measured; the median frame is printed.
const FRAMES: usize = 51;
/// Resets measured, each after one 64 B allocation.
const RESETS: usize = 100_000;
/// A reserve well past a frame, so no frame runs out.
const RESERVE: usize = 64 << 20;

/// The median of `runs` calls of `f`, each returning its own measure.
fn median(runs: usize, mut f: impl FnMut() -> f64) -> f64 {
    let mut values: Vec<f64> = (0..runs).map(|_| f()).collect();
    values.sort_by(f64::total_cmp);
    values[runs / 2]
}

/// The two virtual arenas, behind one interface.
trait Bump {
    fn bump(&self, value: [u8; 64]);
    fn next_frame(&mut self);
}

impl Bump for FrameArena {
    #[inline]
    fn bump(&self, value: [u8; 64]) {
        black_box(self.alloc(value).unwrap());
    }
    fn next_frame(&mut self) {
        self.begin_frame();
    }
}

impl Bump for Arena {
    #[inline]
    fn bump(&self, value: [u8; 64]) {
        black_box(self.alloc(value).unwrap());
    }
    fn next_frame(&mut self) {
        self.reset();
    }
}

fn frame_alloc(name: &str, arena: &mut impl Bump) {
    // One frame first commits the pages, so the measured frames only bump.
    for _ in 0..ALLOCS {
        arena.bump([1; 64]);
    }
    arena.next_frame();
    let ns = median(FRAMES, || {
        let started = Instant::now();
        for n in 0..ALLOCS {
            arena.bump([n as u8; 64]);
        }
        let ns = started.elapsed().as_secs_f64() * 1e9 / ALLOCS as f64;
        arena.next_frame();
        ns
    });
    println!("bench_frame_alloc ({name}): {ns:.2} ns per 64 B allocation (target 2, limit 4)");
}

fn frame_reset(name: &str, arena: &mut impl Bump) {
    arena.bump([1; 64]);
    arena.next_frame();
    let ns = median(FRAMES, || {
        let mut total = 0.0;
        for _ in 0..RESETS / FRAMES {
            arena.bump([2; 64]);
            let started = Instant::now();
            arena.next_frame();
            total += started.elapsed().as_secs_f64() * 1e9;
        }
        total / (RESETS / FRAMES) as f64
    });
    println!(
        "bench_frame_reset ({name}): {:.3} µs per reset (target 1, limit 5)",
        ns / 1e3
    );
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_frame_alloc() {
    let _alone = euc_verify_harness::bench::exclusive();
    frame_alloc(
        "virtual FrameArena",
        &mut FrameArena::virtual_backed(RESERVE, MemTag::Kernel).unwrap(),
    );
    frame_alloc(
        "virtual Arena",
        &mut Arena::virtual_backed(RESERVE, MemTag::Kernel).unwrap(),
    );
}

#[test]
#[ignore = "a release measurement: run it with --ignored --nocapture"]
fn bench_frame_reset() {
    let _alone = euc_verify_harness::bench::exclusive();
    frame_reset(
        "virtual FrameArena",
        &mut FrameArena::virtual_backed(RESERVE, MemTag::Kernel).unwrap(),
    );
    frame_reset(
        "virtual Arena",
        &mut Arena::virtual_backed(RESERVE, MemTag::Kernel).unwrap(),
    );
}
