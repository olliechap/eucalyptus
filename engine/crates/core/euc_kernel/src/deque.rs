//! A fixed-capacity Chase-Lev work-stealing deque of job tokens (KERN-11a).
//!
//! The owner pushes and pops at the bottom (newest first); any thread steals from the top
//! (oldest first). It is the fixed-size form of the deque in Lê, Pop, Cohen and Zappa Nardelli,
//! "Correct and efficient work-stealing for weak memory models" (PPoPP 2013), figure 1, with
//! that paper's C11 orderings: there is no `resize`, so no buffer is ever freed while a thief
//! reads it, and a full deque refuses the push (the pool sends that job to its injector
//! instead). Slots are `AtomicU64`s holding a [`Token`], so a steal reads a slot with an atomic
//! load and never copies a job, and the deque has no `unsafe` at all.
//!
//! Comments name the paper's lines as `push`, `take` and `steal` in figure 1.

use crate::sync::{fence, AtomicI64, AtomicU64};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release, SeqCst};

/// A job record's index in its arena (low 32 bits) and the slot's generation when the record
/// was queued (high 32 bits). A token whose generation is stale claims nothing.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Token(pub(crate) u64);

impl Token {
    /// The token for `index` at `generation`.
    pub fn new(index: u32, generation: u32) -> Token {
        Token(u64::from(generation) << 32 | u64::from(index))
    }

    /// The record's index in its arena.
    pub fn index(self) -> u32 {
        self.0 as u32
    }

    /// The slot's generation when the record was queued.
    pub fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// The token's bits, as the deque stores them.
    pub fn to_bits(self) -> u64 {
        self.0
    }
}

/// What a [`Deque::steal`] found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Steal {
    /// Nothing to steal.
    Empty,
    /// Another thread took the item first; trying again may find another.
    Retry,
    /// The oldest token, now this thread's.
    Taken(Token),
}

/// A value alone on its cache line, so the owner's `bottom` and the thieves' `top` do not
/// share one.
#[repr(align(64))]
struct Padded<T>(T);

/// A work-stealing deque of [`Token`]s with a fixed power-of-two capacity.
///
/// `push` and `pop` are for the deque's owner only (one thread at a time); `steal` and
/// `len_hint` are for any thread. Breaking the owner rule is not undefined behaviour, since
/// every access is atomic, but it can lose or duplicate tokens.
pub struct Deque {
    /// The next index to steal from. Only ever grows.
    top: Padded<AtomicI64>,
    /// One past the newest item. Only the owner stores it.
    bottom: Padded<AtomicI64>,
    buffer: Box<[AtomicU64]>,
    mask: usize,
}

impl Deque {
    /// A deque that holds up to `cap` tokens, rounded up to a power of two (at least 2). The
    /// only allocation the deque ever makes.
    pub fn with_capacity(cap: usize) -> Deque {
        let cap = cap.max(2).next_power_of_two();
        Deque {
            top: Padded(AtomicI64::new(0)),
            bottom: Padded(AtomicI64::new(0)),
            buffer: (0..cap).map(|_| AtomicU64::new(0)).collect(),
            mask: cap - 1,
        }
    }

    /// How many tokens the deque holds when full.
    pub fn capacity(&self) -> usize {
        self.buffer.len()
    }

    fn slot(&self, index: i64) -> &AtomicU64 {
        // `index` is never negative: `top` starts at 0 and only grows, and every index read
        // is at least `top`. Masking keeps it in the buffer.
        &self.buffer[(index as usize) & self.mask]
    }

    /// Pushes `t` at the bottom. Owner only. Returns `Err(t)` when the deque is full; nothing
    /// changes then.
    pub fn push(&self, t: Token) -> Result<(), Token> {
        // push: `b = load_relaxed(bottom)`. Only the owner stores `bottom`.
        let b = self.bottom.0.load(Relaxed);
        // push: `t = load_acquire(top)`. Acquire pairs with a thief's successful CAS of `top`,
        // so a slot a thief has finished reading is the one this push may overwrite.
        let top = self.top.0.load(Acquire);
        // push: `if (b - t > size - 1)`, where the paper resizes; this deque refuses.
        if b - top >= self.buffer.len() as i64 {
            return Err(t);
        }
        // push: `store_relaxed(&a->buffer[b % a->size], x)`.
        self.slot(b).store(t.0, Relaxed);
        // push: `thread_fence(memory_order_release)`: the slot's store is visible to any thread
        // that sees the new `bottom` through its acquire load in `steal`.
        fence(Release);
        // push: `store_relaxed(&q->bottom, b + 1)`.
        self.bottom.0.store(b + 1, Relaxed);
        Ok(())
    }

    /// Pops the newest token. Owner only.
    pub fn pop(&self) -> Option<Token> {
        // take: `b = load_relaxed(&q->bottom) - 1; store_relaxed(&q->bottom, b)`.
        let b = self.bottom.0.load(Relaxed) - 1;
        self.bottom.0.store(b, Relaxed);
        // take: `thread_fence(memory_order_seq_cst)`. The store-load order between this
        // `bottom` store and the `top` load below is what keeps a pop and a steal from both
        // taking the last item; only a sequentially consistent fence orders a store before a
        // later load, so this is the paper's SeqCst, not a stand-in for a weaker one.
        fence(SeqCst);
        // take: `t = load_relaxed(&q->top)`.
        let top = self.top.0.load(Relaxed);
        if top <= b {
            // take: `x = load_relaxed(&a->buffer[b % a->size])`.
            let x = Token(self.slot(b).load(Relaxed));
            if top == b {
                // take: the last item, raced with thieves through the CAS on `top`
                // (`compare_exchange_strong_explicit(..., seq_cst, relaxed)`): the paper's
                // SeqCst success order, which takes part in the same total order as the
                // fences on both sides.
                let won = self
                    .top
                    .0
                    .compare_exchange(top, top + 1, SeqCst, Relaxed)
                    .is_ok();
                // take: `store_relaxed(&q->bottom, b + 1)`.
                self.bottom.0.store(b + 1, Relaxed);
                return won.then_some(x);
            }
            Some(x)
        } else {
            // take: empty; `store_relaxed(&q->bottom, b + 1)`.
            self.bottom.0.store(b + 1, Relaxed);
            None
        }
    }

    /// Steals the oldest token. Any thread.
    pub fn steal(&self) -> Steal {
        // steal: `t = load_acquire(&q->top)`.
        let top = self.top.0.load(Acquire);
        // steal: `thread_fence(memory_order_seq_cst)`, the counterpart of the fence in `pop`
        // (store-load order between the two sides; the paper's SeqCst).
        fence(SeqCst);
        // steal: `b = load_acquire(&q->bottom)`. Acquire pairs with the release fence in
        // `push`, so the slot at `top` holds the pushed token.
        let b = self.bottom.0.load(Acquire);
        if top < b {
            // steal: `x = load_consume(&a->buffer[t % a->size])` in the paper, for the buffer
            // pointer; this buffer never moves, so the slot's load is relaxed (as the paper's
            // own load of the element is).
            let x = Token(self.slot(top).load(Relaxed));
            // steal: `compare_exchange_strong_explicit(&q->top, &t, t + 1, seq_cst, relaxed)`;
            // losing means a pop or another steal took it.
            if self
                .top
                .0
                .compare_exchange(top, top + 1, SeqCst, Relaxed)
                .is_err()
            {
                return Steal::Retry;
            }
            return Steal::Taken(x);
        }
        Steal::Empty
    }

    /// About how many tokens the deque holds: exact only when no thread is using it.
    pub fn len_hint(&self) -> usize {
        let b = self.bottom.0.load(Relaxed);
        let top = self.top.0.load(Relaxed);
        usize::try_from(b - top).unwrap_or(0)
    }
}

#[cfg(all(test, not(loom)))]
mod tests {
    use super::*;

    #[test]
    fn deque_pop_is_lifo_and_steal_is_fifo() {
        let d = Deque::with_capacity(8);
        for i in 0..4 {
            d.push(Token::new(i, 7)).unwrap();
        }
        assert_eq!(d.len_hint(), 4);
        assert_eq!(d.steal(), Steal::Taken(Token::new(0, 7)));
        assert_eq!(d.steal(), Steal::Taken(Token::new(1, 7)));
        assert_eq!(d.pop(), Some(Token::new(3, 7)));
        assert_eq!(d.pop(), Some(Token::new(2, 7)));
        assert_eq!(d.pop(), None);
        assert_eq!(d.steal(), Steal::Empty);
        assert_eq!(d.len_hint(), 0);
    }

    #[test]
    fn deque_push_reports_full() {
        let d = Deque::with_capacity(3);
        assert_eq!(d.capacity(), 4);
        for i in 0..4 {
            d.push(Token::new(i, 0)).unwrap();
        }
        assert_eq!(d.push(Token::new(9, 0)), Err(Token::new(9, 0)));
        // A steal frees the oldest slot, and the push that follows reuses it.
        assert_eq!(d.steal(), Steal::Taken(Token::new(0, 0)));
        d.push(Token::new(9, 0)).unwrap();
        let mut rest = Vec::new();
        while let Some(t) = d.pop() {
            rest.push(t.index());
        }
        assert_eq!(rest, [9, 3, 2, 1]);
    }

    #[test]
    fn token_packs_index_and_generation() {
        let t = Token::new(0xdead_beef, 0x1234_5678);
        assert_eq!(t.index(), 0xdead_beef);
        assert_eq!(t.generation(), 0x1234_5678);
        assert_eq!(t.to_bits(), 0x1234_5678_dead_beef);
    }

    /// The stress test: one owner pushing and popping 100,000 tokens a thread's worth while
    /// seven thieves steal; the multiset taken equals the multiset pushed.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "100,000 tokens through 8 threads is too slow under Miri"
    )]
    fn deque_stress_one_owner_seven_thieves() {
        use std::sync::atomic::{AtomicBool, Ordering};
        const TOKENS: u32 = 8 * 100_000;
        let d = Deque::with_capacity(256);
        let done = AtomicBool::new(false);
        let (owned, stolen) = std::thread::scope(|s| {
            let thieves: Vec<_> = (0..7)
                .map(|_| {
                    s.spawn(|| {
                        let mut got = Vec::new();
                        loop {
                            match d.steal() {
                                Steal::Taken(t) => got.push(t.index()),
                                Steal::Retry => {}
                                Steal::Empty if done.load(Ordering::Acquire) => break,
                                Steal::Empty => std::thread::yield_now(),
                            }
                        }
                        got
                    })
                })
                .collect();
            let mut owned = Vec::new();
            for i in 0..TOKENS {
                let mut t = Token::new(i, 0);
                while let Err(back) = d.push(t) {
                    t = back;
                    if let Some(p) = d.pop() {
                        owned.push(p.index());
                    }
                }
                if i % 3 == 0
                    && let Some(p) = d.pop()
                {
                    owned.push(p.index());
                }
            }
            while let Some(p) = d.pop() {
                owned.push(p.index());
            }
            done.store(true, Ordering::Release);
            let stolen: Vec<u32> = thieves
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect();
            (owned, stolen)
        });
        let mut all: Vec<u32> = owned.into_iter().chain(stolen).collect();
        all.sort_unstable();
        assert_eq!(
            all.len(),
            TOKENS as usize,
            "a token was lost or taken twice"
        );
        assert!(all.iter().copied().eq(0..TOKENS), "a token was taken twice");
    }
}
