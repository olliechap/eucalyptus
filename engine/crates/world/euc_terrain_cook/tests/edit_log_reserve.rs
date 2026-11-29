//! TERR-30: the `MTED` reader reserves no more than its input holds. A counting allocator
//! watches the largest allocation the reader makes for logs whose counts claim far more edits
//! than their bytes could hold. One test in its own binary, so no other test's allocations
//! land in the measurement.

use euc_memory::CountingAllocator;
use euc_terrain_cook::{decode_edits, encode_edits, TerrainEdit};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// A log header claiming `count` edits, then `body` bytes of `fill`.
fn log(version: u16, count: u32, body: usize, fill: u8) -> Vec<u8> {
    let mut bytes = b"MTED".to_vec();
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.resize(bytes.len() + body, fill);
    bytes
}

/// The largest allocation `decode_edits` makes for `bytes`, and whether it refused them.
fn largest(bytes: &[u8]) -> (u64, bool) {
    GLOBAL.reset_largest();
    let refused = decode_edits(bytes).is_err();
    (GLOBAL.largest_allocation(), refused)
}

#[test]
fn inflated_counts_are_refused_without_reserving_what_they_claim() {
    const BODY: usize = 1 << 20;
    // One edit per byte left: more than the smallest edit (5 bytes) allows, so the count
    // itself is refused before any reservation.
    let one_per_byte = log(1, BODY as u32, BODY, 0xFF);
    let (bytes, refused) = largest(&one_per_byte);
    assert!(refused);
    assert!(
        bytes <= 2 * one_per_byte.len() as u64,
        "reserved {bytes} bytes"
    );

    // A count the bytes could hold at 5 bytes an edit, but whose first tag is unknown: the
    // reader reserves no more than the input's length before the tag fails.
    let fits = log(1, (BODY / 5) as u32, BODY, 0xFF);
    let (bytes, refused) = largest(&fits);
    assert!(refused);
    assert!(bytes <= 2 * fits.len() as u64, "reserved {bytes} bytes");

    // Remove-spline edits (5 bytes each, the smallest) decode as before and grow the vector
    // as they decode.
    let edits: Vec<TerrainEdit> = (0..4096)
        .map(|id| TerrainEdit::RemoveSpline { id })
        .collect();
    let encoded = encode_edits(&edits);
    assert_eq!(encoded.len(), 10 + 5 * edits.len());
    assert_eq!(decode_edits(&encoded).unwrap(), edits);

    // A stroke whose sample count claims a sample per 20 bytes left, followed by garbage.
    let mut stroke = log(1, 1, 0, 0);
    stroke.extend_from_slice(&[0, 0]); // tag stroke, op raise
    for v in [1.0f32, 0.5, 1.0] {
        stroke.extend_from_slice(&v.to_le_bytes());
    }
    stroke.extend_from_slice(&((BODY / 20) as u32).to_le_bytes());
    stroke.resize(stroke.len() + BODY, 0xFF);
    let (bytes, refused) = largest(&stroke);
    assert!(refused);
    assert!(bytes <= 2 * stroke.len() as u64, "reserved {bytes} bytes");
}
