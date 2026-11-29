//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): edit lists
//! (saves and cell deltas) and baked fields (`MVXB`). One test, so the counting allocator measures
//! one input at a time. `cargo test` runs a short smoke; the nightly `xtask fuzz` runs each target
//! for longer with a new seed.

use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use euc_voxel::{
    bake_field, decode_edits, encode_edits, BakedBase, BakedVoxels, ChunkCoord, ChunkLods, EditOp,
    EditShape, HeightField, PixelImage, VoxelChunks, VoxelEdit, VoxelError, VoxelParams,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn edit_lists() -> Vec<Vec<u8>> {
    let heights = [
        VoxelEdit::set(3, 4, Some(7)),
        VoxelEdit::set(0, 0, None),
        VoxelEdit {
            shape: EditShape::Rect { rect: [1, 2, 5, 3] },
            op: EditOp::Raise(-2),
        },
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [6, 6],
                radius: 3,
            },
            op: EditOp::Raise(i16::MAX),
        },
    ];
    let texels = [
        VoxelEdit::paint(2, 2, [10, 20, 30, 255]),
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [4, 1],
                radius: 2,
            },
            op: EditOp::Blend([20, 16, 12, 160]),
        },
    ];
    let mut both = heights.to_vec();
    both.extend(texels);
    vec![
        encode_edits(&[]),
        encode_edits(&heights[..1]),
        encode_edits(&heights),
        encode_edits(&texels),
        encode_edits(&both),
    ]
}

/// Ground with a hole and a step.
fn ground(w: u32, h: u32) -> HeightField {
    HeightField::from_fn(w, h, |x, y| {
        if (x + y) % 7 == 3 {
            None
        } else {
            Some(((x / 3 + y / 2) % 4) as u16)
        }
    })
}

type Build<'a> = dyn Fn(&ChunkCoord) -> Result<ChunkLods, VoxelError> + Sync + 'a;

fn serial(items: &[ChunkCoord], f: &Build<'_>) -> Vec<Result<ChunkLods, VoxelError>> {
    items.iter().map(f).collect()
}

fn baked(w: u32, h: u32, size: u32, levels: u32, bottom: bool) -> Vec<u8> {
    let rgba: Vec<u8> = (0..w * h)
        .flat_map(|i| [i as u8, (i * 3) as u8, (i * 7) as u8, 255])
        .collect();
    let image = PixelImage::new(w, h, &rgba).unwrap();
    let params = VoxelParams {
        voxel_size: 0.25,
        step: 0.5,
        bottom,
        merge_faces: !bottom,
    };
    bake_field(ground(w, h), &image, size, levels, &params, serial)
        .unwrap()
        .encode()
        .unwrap()
}

#[test]
fn fuzz_decoders() {
    let edits = edit_lists();
    for s in &edits {
        decode_edits(s).unwrap();
    }
    let fields = vec![baked(2, 2, 2, 0, false), baked(10, 6, 4, 1, true)];
    for s in &fields {
        BakedVoxels::decode(s).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(Target::new("voxel_edit_list", edits, |bytes| {
            round_trip(bytes, decode_edits, |e| encode_edits(e));
            if let Ok(edits) = decode_edits(bytes) {
                // What a load does next: apply them to a field.
                let mut chunks = VoxelChunks::new(ground(12, 9), 4).unwrap();
                chunks.apply_all(&edits);
                let mut field = ground(5, 5);
                for e in &edits {
                    e.apply(&mut field);
                }
            }
        }))
        .target(Target::new("voxel_baked", fields, |bytes| {
            round_trip(bytes, BakedVoxels::decode, |b| {
                b.encode().expect("a decoded field encodes")
            });
            if let Ok(b) = BakedVoxels::decode(bytes)
                && let Ok(chunks) = b.chunks()
            {
                let _ = b.lod_atlas(&chunks);
            }
            // A server's read of the base (VOX-08c).
            if let Ok(base) = BakedBase::read(bytes) {
                let _ = base.chunks();
            }
        }))
        .run_or_panic();
}
