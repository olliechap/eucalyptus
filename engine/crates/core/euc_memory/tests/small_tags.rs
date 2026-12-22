//! MEM-24 with `EucAllocator` installed, in a binary of its own: each block is charged once, to
//! the tag that made it, whichever thread or tag frees or resizes it. One test, so no other
//! thread allocates while it reads the totals.
#![cfg(not(any(
    miri,
    target_arch = "wasm32",
    euc_web_memory,
    not(target_pointer_width = "64")
)))]

use std::cell::RefCell;

use euc_memory::{flush_thread_counters, tag_stats, with_tag, EucAllocator, MemTag, TagStats};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

/// A fixed tag for each owner in the model.
const TAGS: [MemTag; 4] = [MemTag::Ecs, MemTag::Physics, MemTag::Audio, MemTag::Script];
/// Every fixed tag: the totals are summed over them.
const NAMES: [&str; 25] = [
    "Untagged",
    "Kernel",
    "Ecs",
    "Reflect",
    "Platform",
    "Diagnostics",
    "Editor",
    "Tools",
    "World",
    "Streaming",
    "Assets",
    "Renderer",
    "Renderer.Textures",
    "Renderer.Geometry",
    "GpuStaging",
    "Physics",
    "Animation",
    "Audio",
    "Ai",
    "Network",
    "Gameplay",
    "Script",
    "Ui",
    "World.Terrain",
    "World.Nav",
];

fn total(tags: &[MemTag; NAMES.len()]) -> TagStats {
    flush_thread_counters();
    tags.iter().fold(TagStats::default(), |sum, tag| {
        let tag = tag_stats(*tag);
        TagStats {
            live_bytes: sum.live_bytes + tag.live_bytes,
            allocations: sum.allocations + tag.allocations,
            frees: sum.frees + tag.frees,
        }
    })
}

/// A small fixed generator: the crate has no `Rng`.
fn next(state: &mut u64) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state as usize
}

/// A block and the owner in [`TAGS`] whose tag made it.
type Owned = (usize, Vec<u8>);

/// Makes, grows, shrinks and frees blocks under changing tags, and returns the blocks left and
/// each owner's bytes made minus freed.
fn churn(seed: u64, mut held: Vec<Owned>) -> (Vec<Owned>, [i64; TAGS.len()]) {
    let mut state = seed;
    let mut bytes = [0i64; TAGS.len()];
    for _ in 0..4_000 {
        let (owner, under) = (next(&mut state) % TAGS.len(), next(&mut state) % TAGS.len());
        // Mostly small, now and then past the header threshold.
        let size = match next(&mut state) % 20 {
            0 => 60_000 + next(&mut state) % 20_000,
            _ => 1 + next(&mut state) % 3_000,
        };
        match next(&mut state) % 4 {
            0 | 1 => {
                let block = with_tag(TAGS[owner], || Vec::with_capacity(size));
                bytes[owner] += size as i64;
                held.push((owner, block));
            }
            2 if !held.is_empty() => {
                let at = next(&mut state) % held.len();
                let (owner, block) = &mut held[at];
                let before = block.capacity();
                with_tag(TAGS[under], || {
                    if size > before {
                        block.reserve_exact(size);
                    } else {
                        block.shrink_to(size);
                    }
                });
                bytes[*owner] += block.capacity() as i64 - before as i64;
            }
            _ if !held.is_empty() => {
                let (owner, block) = held.swap_remove(next(&mut state) % held.len());
                bytes[owner] -= block.capacity() as i64;
                with_tag(TAGS[under], || drop(block));
            }
            _ => {}
        }
    }
    flush_thread_counters();
    (held, bytes)
}

struct AtExit(RefCell<Vec<Vec<u8>>>);

impl Drop for AtExit {
    fn drop(&mut self) {
        // As the thread ends: a free, and a block under a tag this thread never used.
        drop(self.0.take());
        with_tag(MemTag::Ui, || drop(std::hint::black_box(vec![1u8; 500])));
        flush_thread_counters();
    }
}

thread_local! {
    static AT_EXIT: AtExit = const { AtExit(RefCell::new(Vec::new())) };
}

#[test]
fn every_block_is_charged_once_to_the_tag_that_made_it() {
    let tags = NAMES.map(|name| MemTag::by_name(name).unwrap());
    // A tag's first block makes its span and heap. The totals see that block alone, so making
    // them called this allocator for nothing.
    for tag in [MemTag::Ui, MemTag::Ai, MemTag::Network] {
        let before = total(&tags);
        let block = with_tag(tag, || Box::new([7u8; 100]));
        let after = total(&tags);
        assert_eq!(after.allocations, before.allocations + 1, "{}", tag.name());
        assert_eq!(after.live_bytes, before.live_bytes + 100, "{}", tag.name());
        drop(block);
        assert_eq!(total(&tags).live_bytes, before.live_bytes);
    }

    // Four threads churn; each round's blocks pass to a thread of the next round.
    let start = TAGS.map(|tag| tag_stats(tag).live_bytes);
    let mut made = [0i64; TAGS.len()];
    let mut held: Vec<Vec<Owned>> = (0..4).map(|_| Vec::new()).collect();
    for round in 0..6u64 {
        held.rotate_left(1);
        let runs: Vec<_> = std::thread::scope(|s| {
            let runs: Vec<_> = held
                .drain(..)
                .enumerate()
                .map(|(n, blocks)| s.spawn(move || churn(round * 4 + n as u64 + 1, blocks)))
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        for (blocks, bytes) in runs {
            held.push(blocks);
            for (sum, bytes) in made.iter_mut().zip(bytes) {
                *sum += bytes;
            }
        }
        flush_thread_counters();
        for ((tag, start), made) in TAGS.iter().zip(start).zip(made) {
            let live = tag_stats(*tag).live_bytes - start;
            assert_eq!(live, made, "{} after round {round}", tag.name());
        }
    }
    held.clear();
    flush_thread_counters();
    for (tag, start) in TAGS.iter().zip(start) {
        assert_eq!(tag_stats(*tag).live_bytes, start, "{}", tag.name());
    }

    // Blocks made and freed by a thread's destructors as it ends.
    let ui = tag_stats(MemTag::Ui).live_bytes;
    for _ in 0..8 {
        std::thread::spawn(|| {
            AT_EXIT.with(|at| {
                with_tag(MemTag::Ui, || at.0.borrow_mut().push(vec![2u8; 700]));
            });
        })
        .join()
        .unwrap();
    }
    flush_thread_counters();
    assert_eq!(tag_stats(MemTag::Ui).live_bytes, ui);
}
