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

/// A ring holding at least `capacity` items (rounded up to a power of two).
pub(crate) fn channel<T: Send>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let capacity = capacity.max(2).next_power_of_two();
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

    /// Free slots right now. The consumer may free more at any time.
    #[allow(dead_code)]
    pub fn free(&self) -> usize {
        let ring = &*self.ring;
        let used = ring
            .tail
            .load(Ordering::Relaxed)
            .wrapping_sub(ring.head.load(Ordering::Acquire));
        ring.mask + 1 - used.min(ring.mask + 1)
    }
}

impl<T: Send> Consumer<T> {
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
