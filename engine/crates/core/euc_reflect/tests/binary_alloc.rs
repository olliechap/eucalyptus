//! REFL-13: `from_binary` reserves a bounded amount up front, however many items a damaged input
//! declares. Its own test binary without libtest's harness, so nothing else allocates on another
//! thread while the counting allocator counts.

use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Structs nested `levels` deep, each declaring `u32::MAX` fields, then `pad` bytes of zeros so
/// the reader sees a large number of bytes left at every level.
fn nested_structs(levels: usize, pad: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..levels {
        bytes.push(6); // struct
        bytes.extend_from_slice(&0u32.to_le_bytes()); // empty type name
        bytes.extend_from_slice(&u32::MAX.to_le_bytes()); // field count
        bytes.extend_from_slice(&0u32.to_le_bytes()); // empty field name
    }
    bytes.push(0xff); // an unknown tag ends the read with an error
    bytes.resize(bytes.len() + pad, 0);
    bytes
}

fn nested_structs_declaring_u32_max_fields_stay_under_an_allocation_bound() {
    const INPUT: u64 = 1 << 20;
    const LEVELS: u64 = 60;
    let bytes = nested_structs(LEVELS as usize, INPUT as usize);
    let live = GLOBAL.report().live_bytes;
    GLOBAL.reset_largest();
    assert!(euc_reflect::from_binary(&bytes).is_err());
    let largest = GLOBAL.largest_allocation();
    // Without the cap, each level reserves about 1 MiB × 72 bytes (about 4.5 GB over 60 levels).
    // With it, each reserves at most 1,024 items, and the levels together stay under the input.
    assert!(
        largest * LEVELS <= INPUT * 8,
        "one reservation was {largest} bytes on a {} byte input",
        bytes.len()
    );
    assert_eq!(
        GLOBAL.report().live_bytes,
        live,
        "the failed read freed everything"
    );
}

fn main() {
    println!("running 1 test (harness = false)");
    nested_structs_declaring_u32_max_fields_stay_under_an_allocation_bound();
    println!("test nested_structs_declaring_u32_max_fields_stay_under_an_allocation_bound ... ok");
}
