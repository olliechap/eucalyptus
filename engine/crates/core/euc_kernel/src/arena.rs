//! The job record arena (KERN-11a): slots that hold a queued job, handed out, claimed and freed
//! without a lock.
//!
//! The arena is a table of chunks of [`CHUNK`] slots. A chunk, once published, never moves or
//! shrinks while the arena lives, so a slot's index stays valid and a [`Token`] can name it.
//! [`Arena::reserve`] adds chunks up front; [`Arena::alloc`] adds one only when every slot is in
//! use, which is the arena's only allocation after its table.
//!
//! A slot is a state word, a free-list link and the record. The state word holds the slot's
//! generation (high 32 bits) and its [`RecordState`] (low bits). The life of a slot is:
//! `Free(g)` → `alloc` writes the record → `Queued(g)` → one `claim` at generation `g` wins (CAS)
//! and reads the record out → `Claimed(g)` → `release` → `Free(g + 1)`. So between `Queued` and
//! `Free` exactly one thread owns the slot, and a token whose generation is stale claims
//! nothing.
//!
//! Free slots are on a shared Treiber list whose head carries a tag that every push and pop
//! bumps, so a pop that read a head which was popped, reused and pushed back in the meantime
//! fails its CAS instead of linking a stale `next` (the ABA case). A worker may also keep a
//! [`LocalFree`] list of its own, which only it reads and writes.

use crate::deque::Token;
use crate::sync::{AtomicPtr, AtomicU32, AtomicU64, Mutex, UnsafeCell};
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

/// Slots in one chunk.
#[cfg(not(loom))]
pub const CHUNK: usize = 256;
/// Slots in one chunk: small under loom, whose objects are costly.
#[cfg(loom)]
pub const CHUNK: usize = 4;

/// The most chunks an arena can have: 1,048,576 records, far past any pool's queue depth.
#[cfg(not(loom))]
const MAX_CHUNKS: usize = 4096;
#[cfg(loom)]
const MAX_CHUNKS: usize = 4;

/// The end of a free list.
const NIL: u32 = u32::MAX;
const STATE_MASK: u64 = 0b11;

/// Where a slot is in its life.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordState {
    /// On a free list, holding nothing.
    Free,
    /// Holding a record no one has claimed.
    Queued,
    /// Claimed: the record has been read out, and the claimer will release the slot.
    Claimed,
}

impl RecordState {
    fn bits(self) -> u64 {
        match self {
            RecordState::Free => 0,
            RecordState::Queued => 1,
            RecordState::Claimed => 2,
        }
    }

    fn from_bits(bits: u64) -> RecordState {
        match bits & STATE_MASK {
            0 => RecordState::Free,
            1 => RecordState::Queued,
            _ => RecordState::Claimed,
        }
    }
}

fn word(generation: u32, state: RecordState) -> u64 {
    u64::from(generation) << 32 | state.bits()
}

struct Slot<T> {
    state: AtomicU64,
    /// The next free slot while this one is on a free list.
    next: AtomicU32,
    record: UnsafeCell<MaybeUninit<T>>,
}

struct Chunk<T> {
    slots: Box<[Slot<T>]>,
}

/// A worker's own free list: slots only it allocates from and releases to, so they cost no
/// atomic beyond each slot's state word.
#[derive(Debug)]
pub struct LocalFree {
    head: u32,
    len: u32,
}

impl LocalFree {
    /// An empty list.
    pub const fn new() -> LocalFree {
        LocalFree { head: NIL, len: 0 }
    }

    /// How many slots the list holds.
    pub fn len(&self) -> usize {
        self.len as usize
    }

    /// Whether the list holds no slot.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Default for LocalFree {
    fn default() -> Self {
        LocalFree::new()
    }
}

/// An arena of records of type `T` (the pool's `Job`), addressed by [`Token`].
pub struct Arena<T> {
    chunks: Box<[AtomicPtr<Chunk<T>>]>,
    /// How many chunks are published. Held only while one is added.
    grow: Mutex<usize>,
    /// The shared free list's head: a tag (high 32 bits) and a slot index (low 32 bits).
    free: AtomicU64,
    _records: PhantomData<T>,
}

#[allow(unsafe_code)]
// SAFETY: the arena never hands out a reference to a record. A record moves in through `alloc`
// and out through `claim`, which the state word's CAS lets happen exactly once, so sharing an
// `&Arena<T>` between threads only moves `T`s from one thread to another, which `T: Send`
// allows (the same argument as `Mutex<T>: Sync` for `T: Send`).
unsafe impl<T: Send> Sync for Arena<T> {}

impl<T> Arena<T> {
    /// An arena with no slots. Allocates only its chunk table.
    pub fn new() -> Arena<T> {
        Arena {
            chunks: (0..MAX_CHUNKS)
                .map(|_| AtomicPtr::new(std::ptr::null_mut()))
                .collect(),
            grow: Mutex::new(0),
            free: AtomicU64::new(u64::from(NIL)),
            _records: PhantomData,
        }
    }

    /// How many slots the arena has.
    pub fn capacity(&self) -> usize {
        *lock(&self.grow) * CHUNK
    }

    /// Grows the arena to at least `records` slots. Never shrinks it.
    pub fn reserve(&self, records: usize) {
        let mut chunks = lock(&self.grow);
        while *chunks * CHUNK < records {
            let first = self.add_chunk(&mut chunks);
            for index in first..first + CHUNK as u32 {
                self.push_free(index);
            }
        }
    }

    /// Puts `record` in a free slot and returns its token, the slot now `Queued`. Allocates
    /// only when every slot is in use.
    pub fn alloc(&self, record: T) -> Token {
        let index = match self.pop_free() {
            Some(index) => index,
            None => self.grow_for_one(),
        };
        self.fill(index, record)
    }

    /// As [`Arena::alloc`], taking a slot from the worker's own list first.
    pub fn alloc_local(&self, local: &mut LocalFree, record: T) -> Token {
        let index = if local.head == NIL {
            match self.pop_free() {
                Some(index) => index,
                None => self.grow_for_one(),
            }
        } else {
            let index = local.head;
            // Only this list's owner reads or writes the links of the slots on it.
            local.head = self.slot(index).next.load(Relaxed);
            local.len -= 1;
            index
        };
        self.fill(index, record)
    }

    /// Takes the record `t` names, if it is still `Queued` at `t`'s generation: the only way a
    /// record leaves the arena. Of any number of threads claiming one token, exactly one gets
    /// the record. The slot is then `Claimed` until [`Arena::release`].
    pub fn claim(&self, t: Token) -> Option<T> {
        let slot = self.try_slot(t.index())?;
        // Acquire: pairs with `fill`'s release store, so the record written there is visible
        // to the read below. No release half: nothing reads this thread's writes through the
        // `Claimed` word (`release` is called by this thread, or by one it synchronised with).
        slot.state
            .compare_exchange(
                word(t.generation(), RecordState::Queued),
                word(t.generation(), RecordState::Claimed),
                Acquire,
                Relaxed,
            )
            .ok()?;
        Some(slot.record.with_mut(|record| {
            #[allow(unsafe_code)]
            // SAFETY: the CAS above moved the slot from `Queued` to `Claimed` at this
            // generation, which only one thread can do, and `fill` initialised the record
            // before its release store of `Queued`, which the CAS acquired. Until `release`
            // no other thread touches the record, and it is read out once (the slot is
            // `Claimed`, so nothing will read or drop it again).
            unsafe {
                (*record).assume_init_read()
            }
        }))
    }

    /// Frees the slot of a token this thread claimed, bumping its generation, and puts it on
    /// the shared free list. A token that is not `Claimed` at its generation panics.
    ///
    /// Call it from the thread that claimed `t`, or from one that synchronised with that
    /// thread after the claim, so the claim's read of the record happens before the slot's
    /// next write.
    pub fn release(&self, t: Token) {
        let index = self.unclaim(t);
        self.push_free(index);
    }

    /// As [`Arena::release`], onto the worker's own list.
    pub fn release_local(&self, local: &mut LocalFree, t: Token) {
        let index = self.unclaim(t);
        // Only this list's owner reads or writes the links of the slots on it.
        self.slot(index).next.store(local.head, Relaxed);
        local.head = index;
        local.len += 1;
    }

    /// The state of the slot `t` names at `t`'s generation, or `None` when the slot does not
    /// exist or has moved past that generation.
    pub fn state(&self, t: Token) -> Option<RecordState> {
        let w = self.try_slot(t.index())?.state.load(Acquire);
        ((w >> 32) as u32 == t.generation()).then(|| RecordState::from_bits(w))
    }

    fn unclaim(&self, t: Token) -> u32 {
        let slot = self.slot(t.index());
        // Relaxed: the slot's next owner takes it from a free list, through `push_free`'s
        // release and `pop_free`'s acquire (or from this thread's own list), which order this
        // store, and the claim's read of the record before it, ahead of the next `fill`. The
        // CAS rather than a store checks the caller's claim.
        let freed = slot.state.compare_exchange(
            word(t.generation(), RecordState::Claimed),
            word(t.generation().wrapping_add(1), RecordState::Free),
            Relaxed,
            Relaxed,
        );
        assert!(
            freed.is_ok(),
            "job arena: release of a token that is not claimed ({t:?})"
        );
        t.index()
    }

    fn fill(&self, index: u32, record: T) -> Token {
        let slot = self.slot(index);
        // Relaxed: the slot came off a free list through an acquire (`pop_free`) or was made
        // by this thread (`grow_for_one`), so its last `Free` word happens before this load.
        let w = slot.state.load(Relaxed);
        debug_assert_eq!(RecordState::from_bits(w), RecordState::Free);
        let generation = (w >> 32) as u32;
        slot.record.with_mut(|cell| {
            #[allow(unsafe_code)]
            // SAFETY: the slot is `Free` and off every free list, so this thread is its only
            // owner: no claim can win (the word is not `Queued`), and no other `alloc` can pop
            // it. Its record is uninitialised (the last claim read it out, or it was never
            // written), so writing it leaks nothing.
            unsafe {
                (*cell).write(record);
            }
        });
        // Release: publishes the record to the claim that acquires `Queued`.
        slot.state
            .store(word(generation, RecordState::Queued), Release);
        Token::new(index, generation)
    }

    fn grow_for_one(&self) -> u32 {
        let mut chunks = lock(&self.grow);
        // Another thread may have grown the arena, or freed a slot, while this one waited.
        if let Some(index) = self.pop_free() {
            return index;
        }
        let first = self.add_chunk(&mut chunks);
        for index in first + 1..first + CHUNK as u32 {
            self.push_free(index);
        }
        first
    }

    /// Publishes a new chunk under the grow lock and returns its first slot's index.
    fn add_chunk(&self, chunks: &mut usize) -> u32 {
        assert!(
            *chunks < MAX_CHUNKS,
            "job arena: more than {} records",
            MAX_CHUNKS * CHUNK
        );
        let slots: Box<[Slot<T>]> = (0..CHUNK)
            .map(|_| Slot {
                state: AtomicU64::new(word(0, RecordState::Free)),
                next: AtomicU32::new(NIL),
                record: UnsafeCell::new(MaybeUninit::uninit()),
            })
            .collect();
        let chunk = Box::into_raw(Box::new(Chunk { slots }));
        // Release: a thread that loads the pointer (acquire, `try_slot`) sees the chunk built.
        self.chunks[*chunks].store(chunk, Release);
        let first = (*chunks * CHUNK) as u32;
        *chunks += 1;
        first
    }

    fn slot(&self, index: u32) -> &Slot<T> {
        self.try_slot(index)
            .expect("job arena: a token names a slot that does not exist")
    }

    fn try_slot(&self, index: u32) -> Option<&Slot<T>> {
        let index = index as usize;
        let chunk = self.chunks.get(index / CHUNK)?.load(Acquire);
        if chunk.is_null() {
            return None;
        }
        #[allow(unsafe_code)]
        // SAFETY: a non-null entry points at a chunk `add_chunk` made with `Box::into_raw` and
        // published with a release store, which the acquire load above pairs with, so it is
        // fully built. Chunks are freed only in `drop`, which takes `&mut self`, so the chunk
        // outlives the `&self` this reference borrows from, and it is never moved.
        let chunk = unsafe { &*chunk };
        Some(&chunk.slots[index % CHUNK])
    }

    fn pop_free(&self) -> Option<u32> {
        // Acquire: pairs with the release CAS of the push that made this the head, so the link
        // read below is the one that push stored. With a relaxed load the CAS could succeed on
        // a current head while having read a link older than it, and install that stale link
        // (`the_free_lists_tag_guards_the_aba_case` and `a_cross_thread_free_racing_an_alloc`
        // fail so).
        let mut head = self.free.load(Acquire);
        loop {
            let index = head as u32;
            if index == NIL {
                return None;
            }
            // Relaxed: the acquire that read `head` (above, or the failed CAS's below) makes this
            // the link the push that made `index` the head stored. If `head` is stale by now,
            // the link may be too, and the tag makes the CAS fail (the ABA case), so a stale
            // link is never installed.
            let next = self.slot(index).next.load(Relaxed);
            let tag = (head >> 32).wrapping_add(1) << 32;
            // Relaxed on success: it succeeds only on the very value (tags make each one unique)
            // that the acquire load above, or the failed CAS's below, read, so this thread
            // already synchronised with the push that put `index` here: the slot's `Free` word,
            // and the last claim's read of its record, happen before this thread writes it.
            // Acquire on failure, for the same reason as the first load: `now` is the next
            // `head`.
            match self
                .free
                .compare_exchange(head, tag | u64::from(next), Relaxed, Acquire)
            {
                Ok(_) => return Some(index),
                Err(now) => head = now,
            }
        }
    }

    fn push_free(&self, index: u32) {
        let slot = self.slot(index);
        let mut head = self.free.load(Relaxed);
        loop {
            slot.next.store(head as u32, Relaxed);
            let tag = (head >> 32).wrapping_add(1) << 32;
            // Release: publishes the link above, and the slot's `Free` word, to the pop that
            // acquires this head.
            match self
                .free
                .compare_exchange(head, tag | u64::from(index), Release, Relaxed)
            {
                Ok(_) => return,
                Err(now) => head = now,
            }
        }
    }
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Arena::new()
    }
}

impl<T> Drop for Arena<T> {
    /// Drops the records still `Queued`, frees the chunks, then asserts no record was left
    /// `Queued`: the pool claims and runs every queued job before its arena drops.
    fn drop(&mut self) {
        let mut queued = 0;
        for entry in self.chunks.iter() {
            let chunk = entry.load(Acquire);
            if chunk.is_null() {
                break;
            }
            #[allow(unsafe_code)]
            // SAFETY: `add_chunk` made this pointer with `Box::into_raw` and no other code
            // frees it; `&mut self` means no thread holds a reference into the chunk.
            let chunk = unsafe { Box::from_raw(chunk) };
            for slot in chunk.slots.iter() {
                if RecordState::from_bits(slot.state.load(Relaxed)) == RecordState::Queued {
                    queued += 1;
                    slot.record.with_mut(|record| {
                        #[allow(unsafe_code)]
                        // SAFETY: a `Queued` slot holds a record `fill` initialised and no
                        // claim has read out; dropping it here is its only drop.
                        unsafe {
                            (*record).assume_init_drop();
                        }
                    });
                }
            }
        }
        if !std::thread::panicking() {
            assert_eq!(queued, 0, "job arena dropped with {queued} queued records");
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> impl std::ops::DerefMut<Target = T> + '_ {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(all(test, not(loom)))]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn arena_reuses_slots_with_a_new_generation() {
        let arena = Arena::new();
        arena.reserve(1);
        assert_eq!(arena.capacity(), CHUNK);
        let a = arena.alloc(String::from("a"));
        assert_eq!(arena.state(a), Some(RecordState::Queued));
        assert_eq!(arena.claim(a).as_deref(), Some("a"));
        assert_eq!(arena.state(a), Some(RecordState::Claimed));
        arena.release(a);
        assert_eq!(arena.state(a), None, "the old generation is gone");
        // The freed slot is the shared list's head, so the next alloc takes it.
        let b = arena.alloc(String::from("b"));
        assert_eq!(b.index(), a.index());
        assert_eq!(b.generation(), a.generation() + 1);
        assert_eq!(arena.claim(b).as_deref(), Some("b"));
        arena.release(b);
    }

    #[test]
    fn a_stale_token_claims_nothing() {
        let arena = Arena::new();
        let a = arena.alloc(1u32);
        assert_eq!(arena.claim(a), Some(1));
        assert_eq!(arena.claim(a), None, "claimed twice");
        arena.release(a);
        let b = arena.alloc(2u32);
        assert_eq!(b.index(), a.index());
        assert_eq!(arena.claim(a), None, "a stale token claimed a newer record");
        assert_eq!(arena.claim(Token::new(9_999_999, 0)), None);
        assert_eq!(arena.claim(b), Some(2));
        arena.release(b);
    }

    #[test]
    fn local_lists_reuse_their_own_slots() {
        let arena = Arena::new();
        let mut local = LocalFree::new();
        let a = arena.alloc_local(&mut local, 1u8);
        let b = arena.alloc_local(&mut local, 2u8);
        assert_eq!(arena.claim(a), Some(1));
        arena.release_local(&mut local, a);
        assert_eq!(local.len(), 1);
        let c = arena.alloc_local(&mut local, 3u8);
        assert_eq!((c.index(), c.generation()), (a.index(), a.generation() + 1));
        assert!(local.is_empty());
        assert_eq!(arena.claim(b), Some(2));
        assert_eq!(arena.claim(c), Some(3));
        arena.release(b);
        arena.release(c);
    }

    #[test]
    fn the_arena_grows_past_its_reserve() {
        let arena = Arena::new();
        let tokens: Vec<_> = (0..3 * CHUNK as u32).map(|i| arena.alloc(i)).collect();
        assert_eq!(arena.capacity(), 3 * CHUNK);
        for (i, t) in tokens.into_iter().enumerate() {
            assert_eq!(arena.claim(t), Some(i as u32));
            arena.release(t);
        }
    }

    #[test]
    #[should_panic(expected = "not claimed")]
    fn releasing_an_unclaimed_token_panics() {
        let arena = Arena::new();
        let a = arena.alloc(0u8);
        arena.release(a);
    }

    #[test]
    #[should_panic(expected = "1 queued records")]
    fn an_arena_dropped_with_a_queued_record_asserts() {
        let arena = Arena::new();
        let _ = arena.alloc(Arc::new(0u8));
    }

    #[test]
    fn a_queued_record_is_dropped_with_the_arena() {
        let witness = Arc::new(());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let arena = Arena::new();
            let _ = arena.alloc(Arc::clone(&witness));
        }));
        assert!(result.is_err());
        assert_eq!(Arc::strong_count(&witness), 1, "the queued record leaked");
    }

    /// Four threads allocate, claim and release through one arena; every claim gets back the
    /// value its own alloc wrote.
    #[test]
    #[cfg_attr(miri, ignore = "slow under Miri; the loom models cover the races")]
    fn threads_share_one_arena() {
        let arena = Arena::new();
        arena.reserve(64);
        std::thread::scope(|s| {
            for t in 0..4u64 {
                let arena = &arena;
                s.spawn(move || {
                    for i in 0..20_000u64 {
                        let v = t << 32 | i;
                        let token = arena.alloc(v);
                        assert_eq!(arena.claim(token), Some(v));
                        arena.release(token);
                    }
                });
            }
        });
    }
}
