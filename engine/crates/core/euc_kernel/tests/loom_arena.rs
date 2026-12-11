//! Loom models of the job record arena (KERN-11a). Built only with `--cfg loom`:
//! `cargo run -p xtask -- loom`. Loom's `UnsafeCell` checks every read and write of a record
//! against the happens-before order, so a record read before its write is published fails
//! the model as well as a double claim does.
#![cfg(loom)]

use euc_kernel::pool_parts::{Arena, RecordState, Token};
use loom::sync::Arc;
use loom::thread;

/// Two threads claim one token: exactly one wins, and it reads the record written.
#[test]
fn two_claims_of_one_token_one_wins() {
    loom::model(|| {
        let arena = Arc::new(Arena::new());
        let token = arena.alloc(41u64);
        let other = {
            let arena = Arc::clone(&arena);
            thread::spawn(move || arena.claim(token))
        };
        let mine = arena.claim(token);
        let theirs = other.join().unwrap();
        assert!(
            mine.is_some() != theirs.is_some(),
            "{mine:?} and {theirs:?}"
        );
        assert_eq!(mine.or(theirs), Some(41));
        arena.release(token);
    });
}

/// A record allocated on one thread and claimed on another, with the token passed through a
/// relaxed atomic that carries no ordering of its own: a claim that wins sees the record whole,
/// so the arena's own release (in `alloc`) and acquire (in `claim`) carry it. A claim that runs
/// before it can see the `Queued` word gets nothing and retries.
#[test]
fn a_claim_on_another_thread_sees_the_record() {
    use loom::sync::atomic::{AtomicU64, Ordering::Relaxed};
    loom::model(|| {
        let arena = Arc::new(Arena::new());
        arena.reserve(1);
        let channel = Arc::new(AtomicU64::new(u64::MAX));
        let producer = {
            let arena = Arc::clone(&arena);
            let channel = Arc::clone(&channel);
            thread::spawn(move || {
                let token = arena.alloc(vec![1u8, 2, 3]);
                channel.store(token.to_bits(), Relaxed);
            })
        };
        let bits = loop {
            let bits = channel.load(Relaxed);
            if bits != u64::MAX {
                break bits;
            }
            thread::yield_now();
        };
        let token = Token::new(bits as u32, (bits >> 32) as u32);
        let record = loop {
            if let Some(record) = arena.claim(token) {
                break record;
            }
            thread::yield_now();
        };
        assert_eq!(record, [1, 2, 3]);
        arena.release(token);
        producer.join().unwrap();
    });
}

/// A release races a stale claim: the stale claim (a second claim of the same token, which
/// lost) gets nothing whether it runs before or after the release, and a record allocated
/// into the freed slot is not taken by it.
#[test]
fn a_release_racing_a_stale_claim() {
    loom::model(|| {
        let arena = Arc::new(Arena::new());
        let token = arena.alloc(1u32);
        assert_eq!(arena.claim(token), Some(1));
        let stale = {
            let arena = Arc::clone(&arena);
            thread::spawn(move || arena.claim(token))
        };
        arena.release(token);
        let next = arena.alloc(2u32);
        assert_eq!(next.index(), token.index());
        assert_eq!(stale.join().unwrap(), None);
        assert_eq!(arena.state(next), Some(RecordState::Queued));
        assert_eq!(arena.claim(next), Some(2));
        arena.release(next);
    });
}

/// A free from another thread races an alloc on the shared list, with the list's head popped,
/// reused and pushed back in between (the ABA case the tag guards): no slot is handed out
/// twice and none is lost.
#[test]
fn a_cross_thread_free_racing_an_alloc() {
    let mut model = loom::model::Builder::new();
    model.preemption_bound = Some(3);
    model.check(|| {
        let arena = Arc::new(Arena::new());
        // Three slots in use, so the free list holds the chunk's fourth.
        let a = arena.alloc(0u32);
        let b = arena.alloc(1u32);
        let _c = arena.alloc(2u32);
        assert_eq!(arena.claim(a), Some(0));
        assert_eq!(arena.claim(b), Some(1));
        let freer = {
            let arena = Arc::clone(&arena);
            thread::spawn(move || {
                arena.release(a);
                arena.release(b);
            })
        };
        // Two allocs and a free of the first, racing the other thread's frees.
        let x = arena.alloc(10u32);
        let y = arena.alloc(11u32);
        assert_eq!(arena.claim(x), Some(10));
        arena.release(x);
        freer.join().unwrap();
        let z = arena.alloc(12u32);
        assert_ne!(y.index(), z.index(), "one slot handed out twice");
        assert_eq!(arena.claim(y), Some(11));
        assert_eq!(arena.claim(z), Some(12));
        assert_eq!(arena.claim(_c), Some(2));
        arena.release(y);
        arena.release(z);
        arena.release(_c);
    });
}

/// The ABA case on the shared free list: one thread's alloc reads the head `c` and its link
/// `d`, then stalls while another thread allocs `c` and `d` and frees `c` again, so the head is
/// `c` once more but its link is now the end of the list. Without the tag, the stalled CAS
/// would succeed and install `d`, which is in use, so `d` would be handed out twice.
#[test]
fn the_free_lists_tag_guards_the_aba_case() {
    let mut model = loom::model::Builder::new();
    model.preemption_bound = Some(3);
    model.check(|| {
        let arena = Arc::new(Arena::new());
        // Fill the chunk, then free `d` and `c`: the list is `c -> d`.
        let tokens: Vec<_> = (0..4u32).map(|i| arena.alloc(i)).collect();
        for &t in tokens[2..].iter().rev() {
            assert!(arena.claim(t).is_some());
            arena.release(t);
        }
        let stalled = {
            let arena = Arc::clone(&arena);
            thread::spawn(move || arena.alloc(100u32))
        };
        let x = arena.alloc(10u32);
        let y = arena.alloc(11u32);
        assert_eq!(arena.claim(x), Some(10));
        arena.release(x);
        let s = stalled.join().unwrap();
        // Every live token names its own slot.
        let z = arena.alloc(12u32);
        let mut live = vec![s.index(), z.index(), tokens[0].index(), tokens[1].index()];
        live.extend(
            [y].into_iter()
                .filter(|t| arena.state(*t) == Some(RecordState::Queued))
                .map(|t| t.index()),
        );
        let n = live.len();
        live.sort_unstable();
        live.dedup();
        assert_eq!(live.len(), n, "a slot was handed out twice");
        for t in [s, y, z, tokens[0], tokens[1]] {
            if arena.claim(t).is_some() {
                arena.release(t);
            }
        }
    });
}
