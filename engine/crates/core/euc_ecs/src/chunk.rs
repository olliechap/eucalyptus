//! One column chunk: up to `cap` values of `T` in a 64-byte aligned block from `euc_memory`,
//! charged to the `Ecs` tag so budgets see table memory (ECS-05).
//!
//! This is the crate's only `unsafe`. The block is raw bytes; the chunk keeps `len` initialised
//! values at its start and never more than `cap`.

#![allow(unsafe_code)]

use std::marker::PhantomData;

use euc_memory::{AlignedBlock, MemTag};

/// Column chunks start on a cache line.
pub(crate) const CHUNK_ALIGN: usize = 64;

pub(crate) struct Chunk<T> {
    block: AlignedBlock,
    len: usize,
    cap: usize,
    /// The chunk owns `T`s: drop check and auto traits follow `T`.
    _values: PhantomData<T>,
}

impl<T> Chunk<T> {
    /// Panics when the `Ecs` tag's hard budget refuses the block, like a failed `Vec`
    /// allocation would.
    pub(crate) fn with_capacity(cap: usize) -> Self {
        let cap = cap.max(1);
        let bytes = std::mem::size_of::<T>()
            .checked_mul(cap)
            .expect("a chunk's size fits in usize")
            // A block cannot be empty; zero-sized values still get one line.
            .max(CHUNK_ALIGN);
        let align = CHUNK_ALIGN.max(std::mem::align_of::<T>());
        let block = AlignedBlock::new_zeroed(bytes, align, MemTag::Ecs)
            .unwrap_or_else(|err| panic!("ecs chunk of {bytes} bytes: {err}"));
        Self {
            block,
            len: 0,
            cap,
            _values: PhantomData,
        }
    }

    fn base(&self) -> *mut T {
        self.block.as_ptr().cast::<T>()
    }

    /// Panics when the chunk is full.
    pub(crate) fn push(&mut self, value: T) {
        assert!(self.len < self.cap, "chunk full");
        // SAFETY: `len < cap`, so slot `len` lies inside the block, which holds `cap` values of
        // `T` and is aligned for `T`. The slot holds no value yet (only the first `len` do),
        // so writing does not leak or double-drop one.
        unsafe { self.base().add(self.len).write(value) };
        self.len += 1;
    }

    pub(crate) fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        // SAFETY: slot `len` (the old last) holds an initialised value. Lowering `len` first
        // means the chunk no longer counts it, so it is read out exactly once.
        Some(unsafe { self.base().add(self.len).read() })
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        // SAFETY: the first `len` slots hold initialised values; the pointer is non-null and
        // aligned for `T`, and the borrow of `self` keeps the block alive and unwritten.
        unsafe { std::slice::from_raw_parts(self.base(), self.len) }
    }

    pub(crate) fn as_mut_slice(&mut self) -> &mut [T] {
        // SAFETY: as in `as_slice`; `&mut self` makes this the only borrow of the values.
        unsafe { std::slice::from_raw_parts_mut(self.base(), self.len) }
    }

    /// The address of the first value, for alignment checks.
    #[cfg(test)]
    pub(crate) fn addr(&self) -> usize {
        self.block.as_ptr() as usize
    }
}

impl<T> Drop for Chunk<T> {
    fn drop(&mut self) {
        // SAFETY: the first `len` slots hold initialised values that nothing else owns; they
        // are dropped once here, before the block frees itself.
        unsafe { std::ptr::drop_in_place(self.as_mut_slice() as *mut [T]) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct Counted(Arc<AtomicUsize>);

    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn push_pop_and_drop_each_value_once() {
        let drops = Arc::new(AtomicUsize::new(0));
        let mut chunk = Chunk::with_capacity(4);
        for _ in 0..4 {
            chunk.push(Counted(Arc::clone(&drops)));
        }
        assert_eq!(chunk.len(), 4);
        drop(chunk.pop());
        assert_eq!(drops.load(Ordering::Relaxed), 1);
        assert_eq!(chunk.as_slice().len(), 3);
        drop(chunk);
        assert_eq!(
            drops.load(Ordering::Relaxed),
            4,
            "the three left drop with the chunk"
        );
    }

    #[test]
    fn values_read_back_and_zero_sized_values_fit() {
        let mut chunk = Chunk::with_capacity(3);
        chunk.push(String::from("a"));
        chunk.push(String::from("b"));
        chunk.as_mut_slice()[0].push('!');
        assert_eq!(chunk.as_slice(), ["a!", "b"]);
        assert_eq!(chunk.addr() % CHUNK_ALIGN, 0);
        assert_eq!(chunk.pop().as_deref(), Some("b"));

        let mut units = Chunk::with_capacity(1024);
        for _ in 0..1024 {
            units.push(());
        }
        assert_eq!(units.as_slice().len(), 1024);
        assert!(units.pop().is_some());
    }

    #[test]
    #[should_panic(expected = "chunk full")]
    fn pushing_past_capacity_panics() {
        let mut chunk = Chunk::with_capacity(1);
        chunk.push(1u8);
        chunk.push(2u8);
    }

    #[test]
    fn over_aligned_values_keep_their_alignment() {
        #[repr(align(128))]
        struct Wide(u8);
        let mut chunk = Chunk::with_capacity(2);
        chunk.push(Wide(1));
        chunk.push(Wide(2));
        assert_eq!(chunk.addr() % 128, 0);
        assert_eq!(chunk.as_slice()[1].0, 2);
    }
}
