//! Tagged spans on a build that has none (MEM-24): a browser and `--cfg euc_web_memory` have no
//! address space to reserve, a 32-bit one has too little, and Miri cannot run mimalloc's C code.
//! A small block there has no header and no span, and its free charges the freeing thread's tag.

use crate::MemTag;

pub const BUILT: bool = false;

pub fn tag_of(_ptr: *mut u8) -> Option<MemTag> {
    None
}

pub fn alloc(_tag: MemTag, _size: usize, _align: usize, _zeroed: bool) -> *mut u8 {
    std::ptr::null_mut()
}

pub fn count() -> usize {
    0
}

/// # Safety
///
/// Never called: no block is in a span.
pub unsafe fn free(_ptr: *mut u8) {}

/// # Safety
///
/// Never called: no block is in a span.
pub unsafe fn realloc(_tag: MemTag, _ptr: *mut u8, _size: usize, _align: usize) -> *mut u8 {
    std::ptr::null_mut()
}
