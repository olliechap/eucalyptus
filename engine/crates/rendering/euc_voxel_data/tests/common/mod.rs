//! The fixture `euc_voxel_data`'s replication tests and the `mvce_decode` fuzz target in
//! `engine/fuzz` share (VOX-08b), compiled from this one file in both, so a seed opens there
//! exactly as it does here.

#![allow(dead_code)]

use euc_voxel_data::{
    decode_chunk_edits, encode_chunk_edits, EditOp, EditShape, HeightField, PixelImage,
    VoxelChunks, VoxelEdit,
};

/// The fixture field's width and height: 22 by 13 at 4-pixel chunks, so the last column of
/// chunks is 2 pixels wide and the last row 1 pixel tall.
pub const FIELD: [u32; 2] = [22, 13];
/// The fixture's chunk size.
pub const CHUNK: u32 = 4;
/// The fixture's region side in pixels: 2 by 2 chunks.
pub const REGION: u32 = 8;

/// Ground with holes and steps.
pub fn ground() -> HeightField {
    HeightField::from_fn(FIELD[0], FIELD[1], |x, y| {
        if (x * 5 + y * 3) % 11 == 4 {
            None
        } else {
            Some(((x / 3 + y / 2) % 5) as u16 + 1)
        }
    })
}

/// The fixture's texels.
pub fn texels() -> Vec<u8> {
    (0..FIELD[0] * FIELD[1])
        .flat_map(|i| [i as u8, (i * 3) as u8, (i * 7) as u8, 255])
        .collect()
}

/// The fixture's chunks, holding texels when `with_texels` is true.
pub fn chunks(with_texels: bool) -> VoxelChunks {
    let chunks = VoxelChunks::new(ground(), CHUNK).unwrap();
    let mut chunks = if with_texels {
        let rgba = texels();
        let image = PixelImage::new(FIELD[0], FIELD[1], &rgba).unwrap();
        chunks.with_texels(&image).unwrap()
    } else {
        chunks
    };
    chunks.clear_dirty();
    chunks
}

/// The regions that tile the fixture field, row by row; the last ones are narrow.
pub fn regions() -> Vec<[u32; 4]> {
    let mut out = Vec::new();
    for y in (0..FIELD[1]).step_by(REGION as usize) {
        for x in (0..FIELD[0]).step_by(REGION as usize) {
            out.push([x, y, REGION.min(FIELD[0] - x), REGION.min(FIELD[1] - y)]);
        }
    }
    out
}

/// The `mvce_decode` fuzz target's input: a flags byte (bit 0: the chunks hold texels; bits 1
/// to 7: which of [`regions`], modulo their count), then the `MVCE` bytes.
pub fn mvce_input(flags: u8, bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![flags];
    out.extend_from_slice(bytes);
    out
}

/// The `mvce_decode` fuzz target: decodes the input's bytes for its region of the fixture, and
/// for an accepted input checks that it re-encodes to the same bytes and loads as a catch-up,
/// twice with the same result. The decoded entry count, or `None` when refused.
pub fn mvce_target(input: &[u8]) -> Option<usize> {
    let (&flags, bytes) = input.split_first()?;
    let mut chunks = chunks(flags & 1 != 0);
    let rects = regions();
    let rect = rects[usize::from(flags >> 1) % rects.len()];
    let region = chunks
        .region(rect)
        .expect("the fixture's regions are whole chunks");
    let edits = decode_chunk_edits(bytes, &region).ok()?;
    let again = encode_chunk_edits(&region, &edits).expect("decoded edits encode");
    assert_eq!(
        again, bytes,
        "an accepted input re-encodes to the same bytes"
    );
    chunks
        .load_region_edits(&region, &edits)
        .expect("decoded edits load");
    let once = chunks.clone();
    chunks
        .load_region_edits(&region, &edits)
        .expect("decoded edits load again");
    assert!(
        same_state(&once, &chunks),
        "a catch-up loaded twice is loaded once"
    );
    Some(edits.len())
}

/// Whether two chunks hold the same heights, texels and edits against their base (their dirty
/// sets aside).
pub fn same_state(a: &VoxelChunks, b: &VoxelChunks) -> bool {
    a.field() == b.field()
        && a.texels().map(|t| t.rgba) == b.texels().map(|t| t.rgba)
        && a.chunks().all(|c| a.chunk_edits(c) == b.chunk_edits(c))
}

/// A small seeded generator (xorshift64*), so the tests need no RNG crate.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }
}

/// A seeded edit over the fixture field: every shape, every op, some reaching past the field.
pub fn random_edit(rng: &mut Rng, texel_ops: bool) -> VoxelEdit {
    let [w, h] = FIELD.map(u64::from);
    let shape = match rng.below(3) {
        0 => EditShape::Pixel {
            x: rng.below(w + 2) as u32,
            y: rng.below(h + 2) as u32,
        },
        1 => EditShape::Rect {
            rect: [
                rng.below(w) as u32,
                rng.below(h) as u32,
                rng.below(12) as u32 + 1,
                rng.below(12) as u32 + 1,
            ],
        },
        _ => EditShape::Disc {
            centre: [rng.below(w + 4) as u32, rng.below(h + 4) as u32],
            radius: rng.below(7) as u32,
        },
    };
    let ops = if texel_ops { 6 } else { 4 };
    let op = match rng.below(ops) {
        0 => EditOp::Set(Some(rng.below(9) as u16)),
        1 => EditOp::Set(None),
        2 => EditOp::Raise(rng.below(9) as i16 - 4),
        3 => EditOp::Raise(if rng.below(2) == 0 {
            i16::MAX
        } else {
            i16::MIN
        }),
        4 => EditOp::Paint([
            rng.next_u64() as u8,
            rng.next_u64() as u8,
            rng.next_u64() as u8,
            255,
        ]),
        _ => EditOp::Blend([
            rng.next_u64() as u8,
            rng.next_u64() as u8,
            rng.next_u64() as u8,
            160,
        ]),
    };
    VoxelEdit { shape, op }
}
