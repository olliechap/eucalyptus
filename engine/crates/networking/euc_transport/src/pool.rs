//! Free lists of byte buffers for the send and receive hot path (TRAN-12): after warm-up a
//! datagram, a queued message body or a delivered payload reuses a buffer instead of
//! allocating one. A buffer is cleared when taken ([`FreeList::take`]), so only bytes written
//! since are ever sealed or delivered; a buffer that grew past the list's fixed size, and any
//! beyond the list's cap, is freed instead of kept. The crate forbids `unsafe`, so these are
//! free lists of `Vec<u8>`, not a contiguous ring arena (reviews/tran12-expansion-review.md).
//!
//! A pooled buffer's capacity is at most the list's size and never zero. [`FreeList::take`]
//! makes a new buffer at the full size; [`FreeList::take_for`] makes one of just the bytes
//! asked for and grows a reused one exactly to fit, so a flood of tiny received messages costs
//! their bytes, not a full datagram each.

/// Spare buffers of one fixed capacity, at most `cap` of them. The default keeps none.
#[derive(Debug, Default)]
pub(crate) struct FreeList {
    spare: Vec<Vec<u8>>,
    cap: usize,
    size: usize,
}

impl FreeList {
    /// An empty list keeping at most `cap` spare buffers of `size` bytes.
    pub(crate) fn new(cap: usize, size: usize) -> Self {
        Self {
            spare: Vec::with_capacity(cap),
            cap,
            size,
        }
    }

    /// A list already holding `cap` buffers, so even the first use allocates nothing.
    pub(crate) fn filled(cap: usize, size: usize) -> Self {
        let mut list = Self::new(cap, size);
        list.spare
            .extend((0..cap).map(|_| Vec::with_capacity(size)));
        list
    }

    /// An empty buffer: a spare one, cleared, or a new one of the list's size.
    pub(crate) fn take(&mut self) -> Vec<u8> {
        match self.spare.pop() {
            Some(mut buf) => {
                buf.clear();
                buf
            }
            None => Vec::with_capacity(self.size),
        }
    }

    /// An empty buffer that holds `n` bytes without growing: a spare one, cleared and grown
    /// exactly to `n` if it is smaller, or a new one of `n` bytes.
    pub(crate) fn take_for(&mut self, n: usize) -> Vec<u8> {
        match self.spare.pop() {
            Some(mut buf) => {
                buf.clear();
                buf.reserve_exact(n);
                buf
            }
            None => Vec::with_capacity(n),
        }
    }

    /// Keeps `buf` for reuse, or frees it if the list is full or `buf` is past the list's
    /// size.
    pub(crate) fn give(&mut self, buf: Vec<u8>) {
        if self.spare.len() < self.cap && buf.capacity() > 0 && buf.capacity() <= self.size {
            self.spare.push(buf);
        }
    }

    /// Spare buffers held now.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.spare.len()
    }

    /// Whether no spare buffer is past the list's size.
    #[cfg(test)]
    pub(crate) fn sizes_bounded(&self) -> bool {
        self.spare
            .iter()
            .all(|b| b.capacity() > 0 && b.capacity() <= self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_clears_and_give_keeps_only_fixed_size_buffers_up_to_the_cap() {
        let mut list = FreeList::new(2, 8);
        let mut a = list.take();
        a.extend_from_slice(&[0xAA; 8]);
        list.give(a);
        let b = list.take();
        assert!(b.is_empty());
        assert_eq!(b.capacity(), 8);
        list.give(b);
        let mut grown = Vec::with_capacity(8);
        grown.extend_from_slice(&[1; 20]);
        list.give(grown);
        assert_eq!(list.len(), 1);
        list.give(Vec::with_capacity(8));
        list.give(Vec::with_capacity(8));
        assert_eq!(list.len(), 2);
        assert!(list.sizes_bounded());
        // `take_for` grows a reused buffer exactly, and makes a new one of just `n` bytes.
        let mut small = FreeList::new(1, 1500);
        small.give(Vec::with_capacity(3));
        let b = small.take_for(700);
        assert_eq!(b.capacity(), 700);
        assert_eq!(small.take_for(5).capacity(), 5);
        small.give(Vec::new());
        assert_eq!(small.len(), 0);
    }
}
