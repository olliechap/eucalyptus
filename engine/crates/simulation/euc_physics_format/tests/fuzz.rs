//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_memory::CountingAllocator;
use euc_physics_format::*;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const FP: [u8; 16] = *b"test-fingerprint";

/// A unit cube's hull: 8 vertices, 12 outward triangles.
fn cube(offset: [f32; 3], size: f32) -> ConvexHull {
    let v = |x: f32, y: f32, z: f32| {
        [
            offset[0] + x * size,
            offset[1] + y * size,
            offset[2] + z * size,
        ]
    };
    ConvexHull {
        vertices: vec![
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(1.0, 1.0, 0.0),
            v(0.0, 1.0, 0.0),
            v(0.0, 0.0, 1.0),
            v(1.0, 0.0, 1.0),
            v(1.0, 1.0, 1.0),
            v(0.0, 1.0, 1.0),
        ],
        triangles: vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [2, 3, 7],
            [2, 7, 6],
            [1, 2, 6],
            [1, 6, 5],
            [0, 4, 7],
            [0, 7, 3],
        ],
    }
}

fn shapes() -> Vec<CookedShape> {
    vec![
        CookedShape::Convex(cube([0.0; 3], 1.0)),
        CookedShape::Compound(vec![cube([0.0; 3], 1.0), cube([2.0, 0.0, 0.0], 0.5)]),
        CookedShape::TriMesh(TriMesh {
            vertices: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.5, 1.0],
            ],
            triangles: vec![[0, 2, 1], [1, 2, 3]],
            materials: Some(vec![3, 7]),
        }),
        CookedShape::HeightField(HeightField {
            rows: 3,
            cols: 4,
            scale: [6.0, 2.0, 4.0],
            height_min: -1.0,
            height_step: 0.5,
            heights: vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            holes: Some(vec![0b100001]),
            materials: Some(vec![1, 2, 3, 4, 5, 6]),
        }),
    ]
}

/// Re-seals a mutated file: the payload length (header bytes 16..24) and the payload hash
/// (64..96), so mutations reach the payload checks. The bounding box is left as it is.
fn reseal(bytes: &mut [u8]) {
    if bytes.len() < HEADER_LEN {
        return;
    }
    let len = (bytes.len() - HEADER_LEN) as u64;
    bytes[16..24].copy_from_slice(&len.to_le_bytes());
    let hash = *blake3::hash(&bytes[HEADER_LEN..]).as_bytes();
    bytes[64..96].copy_from_slice(&hash);
}

fn decode_default(bytes: &[u8]) -> Result<(CookedHeader, CookedShape), FormatError> {
    decode(bytes, &DecodeLimits::default())
}

#[test]
fn fuzz_decoders() {
    let mut files: Vec<Vec<u8>> = shapes().iter().map(|s| encode(s, FP).unwrap()).collect();
    files.push(
        encode(
            &CookedShape::TriMesh(TriMesh {
                vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                triangles: vec![[0, 2, 1]],
                materials: None,
            }),
            FP,
        )
        .unwrap(),
    );
    for seed in &files {
        assert!(decode_default(seed).is_ok());
    }
    // Limits a server might set lower than the defaults.
    let tight = DecodeLimits {
        max_bytes: 4096,
        max_vertices: 64,
        max_triangles: 64,
        max_samples: 64,
    };
    Fuzzer::new(Some(PROBE))
        .target(
            Target::new("physics_mphys", files, move |bytes| {
                let _ = read_header(bytes);
                round_trip(bytes, decode_default, |(header, shape)| {
                    encode(shape, header.cook_fingerprint).unwrap()
                });
                let _ = decode(bytes, &tight);
            })
            .fixup(|b| reseal(b)),
        )
        .run_or_panic();
}
