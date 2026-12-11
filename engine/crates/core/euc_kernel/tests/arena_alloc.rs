//! A reserved job arena and a deque allocate nothing (KERN-11a): once `Arena::reserve` has
//! made the slots, allocating, claiming and releasing records, through the shared free list
//! and a worker's own, and pushing, popping and stealing tokens, make no heap allocation.
//! Exactly one test in its own binary with `harness = false` (`common::alone`); it counts only
//! its own thread's allocations (`CountingAllocator::measure`).

mod common;

use euc_kernel::pool_parts::{Arena, Deque, LocalFree, Steal};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    common::alone::run(
        "reserved_arena_allocates_nothing",
        reserved_arena_allocates_nothing,
    );
}

fn reserved_arena_allocates_nothing() {
    const RECORDS: usize = 1024;
    let arena: Arena<[u64; 16]> = Arena::new();
    arena.reserve(RECORDS);
    let deque = Deque::with_capacity(RECORDS);
    let mut local = LocalFree::new();
    let ((), allocations) = GLOBAL.measure(|| {
        for round in 0..100u64 {
            // Fill the deque from both free lists, then empty it from both ends.
            for i in 0..RECORDS as u64 {
                let record = [round ^ i; 16];
                let token = if i % 2 == 0 {
                    arena.alloc(record)
                } else {
                    arena.alloc_local(&mut local, record)
                };
                deque.push(token).expect("the deque holds the reserve");
            }
            loop {
                let token = match deque.steal() {
                    Steal::Taken(token) => token,
                    Steal::Retry => continue,
                    Steal::Empty => break,
                };
                let record = arena.claim(token).expect("a queued record");
                assert_eq!(record[0] & !0x3ff, round & !0x3ff);
                arena.release(token);
                if let Some(token) = deque.pop() {
                    arena.claim(token).expect("a queued record");
                    arena.release_local(&mut local, token);
                }
            }
        }
    });
    assert_eq!(arena.capacity(), RECORDS, "the arena grew past its reserve");
    assert_eq!(allocations, 0, "a reserved arena and deque allocated");
}
