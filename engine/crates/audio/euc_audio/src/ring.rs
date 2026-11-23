//! A bounded single-producer single-consumer ring, the lock-free queue between the game thread
//! and the real-time audio thread.
//!
//! `push` and `pop` never lock and never allocate. The buffer is allocated once in [`channel`].
//! This is the only module in the crate with `unsafe` code.

#![allow(unsafe_code)]

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct Ring<T> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    mask: usize,
    /// Count of items ever popped. Written only by the consumer.
    head: AtomicUsize,
    /// Count of items ever pushed. Written only by the producer.
    tail: AtomicUsize,
}

// SAFETY: a slot is touched by one side at a time. The producer writes slot `tail` only while
// `tail - head < capacity`, so the consumer is not reading it, then publishes it with a Release
// store of `tail`. The consumer reads slot `head` only after an Acquire load shows
// `head < tail`, then hands it back with a Release store of `head`. Values move between threads,
// so `T: Send` is required and enough.
unsafe impl<T: Send> Send for Ring<T> {}
// SAFETY: as above; shared access goes only through `Producer` and `Consumer`, one of each.
unsafe impl<T: Send> Sync for Ring<T> {}

impl<T> Drop for Ring<T> {
    fn drop(&mut self) {
        let head = *self.head.get_mut();
        let tail = *self.tail.get_mut();
        let mut index = head;
        while index != tail {
            let slot = &mut self.slots[index & self.mask];
            // SAFETY: slots in `head..tail` were written by `push` and not yet read by `pop`,
            // and `&mut self` means neither side is running.
            unsafe { slot.get_mut().assume_init_drop() };
            index = index.wrapping_add(1);
        }
    }
}

/// The sending half. Exactly one exists per ring.
pub(crate) struct Producer<T> {
    ring: Arc<Ring<T>>,
}

/// The receiving half. Exactly one exists per ring.
pub(crate) struct Consumer<T> {
    ring: Arc<Ring<T>>,
}

/// The slots [`channel`] allocates for `capacity` items: a power of two, at least 2.
pub(crate) fn ring_slots(capacity: usize) -> usize {
    capacity.max(2).next_power_of_two()
}

/// A ring holding at least `capacity` items (rounded up to a power of two).
pub(crate) fn channel<T: Send>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let capacity = ring_slots(capacity);
    let slots = (0..capacity)
        .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let ring = Arc::new(Ring {
        slots,
        mask: capacity - 1,
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    });
    (
        Producer {
            ring: Arc::clone(&ring),
        },
        Consumer { ring },
    )
}

impl<T: Send> Producer<T> {
    /// The slots the ring allocated.
    #[cfg(test)]
    pub(crate) fn slots(&self) -> usize {
        self.ring.mask + 1
    }

    /// Adds an item, or gives it back when the ring is full.
    pub fn push(&mut self, value: T) -> Result<(), T> {
        let ring = &*self.ring;
        let tail = ring.tail.load(Ordering::Relaxed);
        let head = ring.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) > ring.mask {
            return Err(value);
        }
        let slot = &ring.slots[tail & ring.mask];
        // SAFETY: only this producer writes slots, and slot `tail` is free: the consumer has
        // popped everything below `head`, and `tail - head <= mask` keeps `tail` out of its
        // unread range. `&mut self` rules out a second concurrent push.
        unsafe { (*slot.get()).write(value) };
        ring.tail.store(tail.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    /// Items queued right now. The consumer may take some at any time.
    pub fn len(&self) -> usize {
        let ring = &*self.ring;
        ring.tail
            .load(Ordering::Relaxed)
            .wrapping_sub(ring.head.load(Ordering::Acquire))
    }

    /// Free slots right now. The consumer may free more at any time.
    pub fn free(&self) -> usize {
        let ring = &*self.ring;
        let used = ring
            .tail
            .load(Ordering::Relaxed)
            .wrapping_sub(ring.head.load(Ordering::Acquire));
        ring.mask + 1 - used.min(ring.mask + 1)
    }
}

impl<T: Send + Copy> Producer<T> {
    /// Adds as many of `values` as fit, in order, and returns how many that was.
    pub fn push_slice(&mut self, values: &[T]) -> usize {
        let ring = &*self.ring;
        let tail = ring.tail.load(Ordering::Relaxed);
        let head = ring.head.load(Ordering::Acquire);
        let room = ring.mask + 1 - tail.wrapping_sub(head);
        let n = room.min(values.len());
        for (i, value) in values[..n].iter().enumerate() {
            let slot = &ring.slots[tail.wrapping_add(i) & ring.mask];
            // SAFETY: as in `push`, for each of the `n` free slots from `tail`: `n` is at most
            // the room the consumer has left, so none of them is in its unread range.
            unsafe { (*slot.get()).write(*value) };
        }
        ring.tail.store(tail.wrapping_add(n), Ordering::Release);
        n
    }
}

impl<T: Send + Copy> Consumer<T> {
    /// Moves the oldest items into `out`, as many as are queued and fit, and returns how many.
    pub fn pop_slice(&mut self, out: &mut [T]) -> usize {
        let ring = &*self.ring;
        let head = ring.head.load(Ordering::Relaxed);
        let tail = ring.tail.load(Ordering::Acquire);
        let n = tail.wrapping_sub(head).min(out.len());
        for (i, o) in out[..n].iter_mut().enumerate() {
            let slot = &ring.slots[head.wrapping_add(i) & ring.mask];
            // SAFETY: as in `pop`, for each of the `n` slots from `head`, all below `tail`.
            // `T: Copy`, so reading leaves nothing to drop.
            *o = unsafe { (*slot.get()).assume_init_read() };
        }
        ring.head.store(head.wrapping_add(n), Ordering::Release);
        n
    }
}

impl<T: Send> Consumer<T> {
    /// Items queued right now. The producer may add more at any time.
    pub fn len(&self) -> usize {
        let ring = &*self.ring;
        ring.tail
            .load(Ordering::Acquire)
            .wrapping_sub(ring.head.load(Ordering::Relaxed))
    }

    /// Takes the oldest item, if any.
    pub fn pop(&mut self) -> Option<T> {
        let ring = &*self.ring;
        let head = ring.head.load(Ordering::Relaxed);
        let tail = ring.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        let slot = &ring.slots[head & ring.mask];
        // SAFETY: `head < tail`, so the producer wrote this slot and published it with the
        // Release store the Acquire load above saw. Only this consumer reads slots, and
        // `&mut self` rules out a second concurrent pop. The value is moved out once and the
        // slot is handed back below.
        let value = unsafe { (*slot.get()).assume_init_read() };
        ring.head.store(head.wrapping_add(1), Ordering::Release);
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_full_and_empty() {
        let (mut tx, mut rx) = channel::<u32>(3);
        assert_eq!(tx.free(), 4);
        for i in 0..4 {
            tx.push(i).unwrap();
        }
        assert_eq!(tx.push(9), Err(9));
        assert_eq!(rx.pop(), Some(0));
        tx.push(4).unwrap();
        let got: Vec<u32> = std::iter::from_fn(|| rx.pop()).collect();
        assert_eq!(got, vec![1, 2, 3, 4]);
        assert_eq!(rx.pop(), None);
    }

    #[test]
    fn slices_wrap_and_stop_at_full_and_empty() {
        let (mut tx, mut rx) = channel::<f32>(8);
        assert_eq!(tx.push_slice(&[1.0; 6]), 6);
        let mut out = [0.0; 4];
        assert_eq!(rx.pop_slice(&mut out), 4);
        let values: Vec<f32> = (0..10).map(|v| v as f32).collect();
        assert_eq!(tx.push_slice(&values), 6, "two left plus six free");
        assert_eq!((tx.len(), rx.len(), tx.free()), (8, 8, 0));
        let mut all = [0.0; 16];
        assert_eq!(rx.pop_slice(&mut all), 8);
        assert_eq!(all[..8], [1.0, 1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(rx.pop_slice(&mut all), 0);
    }

    #[test]
    fn crosses_threads_in_order_and_drops_leftovers() {
        let (mut tx, mut rx) = channel::<Arc<u64>>(64);
        let shared = Arc::new(7u64);
        let reader = std::thread::spawn(move || {
            let mut next = 0u64;
            while next < 20_000 {
                if let Some(v) = rx.pop() {
                    assert_eq!(*v, next);
                    next += 1;
                } else {
                    std::hint::spin_loop();
                }
            }
            rx
        });
        let mut i = 0u64;
        while i < 20_000 {
            if tx.push(Arc::new(i)).is_ok() {
                i += 1;
            } else {
                std::hint::spin_loop();
            }
        }
        let rx = reader.join().unwrap();
        tx.push(Arc::clone(&shared)).unwrap();
        assert_eq!(Arc::strong_count(&shared), 2);
        drop(tx);
        drop(rx);
        assert_eq!(
            Arc::strong_count(&shared),
            1,
            "a queued item is dropped with the ring"
        );
    }
}
