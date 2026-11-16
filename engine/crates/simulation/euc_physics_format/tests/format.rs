//! The `.mphys` format (PHYS-04 decision, sections 6 and 10): header, canonical form, decode
//! checks, and hostile bytes.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use euc_memory::CountingAllocator;
use euc_physics_format::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Tests that measure allocations run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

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

fn files() -> Vec<Vec<u8>> {
    shapes().iter().map(|s| encode(s, FP).unwrap()).collect()
}

/// Rewrites a file's payload hash after a change to its payload.
fn rehash(bytes: &mut [u8]) {
    let hash = *blake3::hash(&bytes[HEADER_LEN..]).as_bytes();
    bytes[64..96].copy_from_slice(&hash);
}

#[test]
fn header_round_trip() {
    for (shape, bytes) in shapes().iter().zip(files()) {
        let h = read_header(&bytes).unwrap();
        assert_eq!(bytes[..4], *b"MPHS");
        assert_eq!(h.version, FORMAT_VERSION);
        assert_eq!(h.kind, shape.kind());
        assert_eq!(h.codec, Codec::Raw);
        assert_eq!(h.payload_len as usize, bytes.len() - HEADER_LEN);
        assert_eq!(h.cook_fingerprint, FP);
        assert_eq!(
            h.payload_hash,
            *blake3::hash(&bytes[HEADER_LEN..]).as_bytes()
        );
        assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 96);
        assert_eq!((bytes.len() - HEADER_LEN) % 4, 0, "the payload is padded");
    }
    let h = read_header(&files()[0]).unwrap();
    assert_eq!((h.aabb_min, h.aabb_max), ([0.0; 3], [1.0; 3]));
    let h = read_header(&files()[3]).unwrap();
    assert_eq!(h.flags, CELL_HOLES | CELL_MATERIALS);
    // Heights -1 to 4.5, times the vertical scale 2.
    assert_eq!(
        (h.aabb_min, h.aabb_max),
        ([-3.0, -2.0, -2.0], [3.0, 9.0, 2.0])
    );
}

#[test]
fn decode_refuses_bad_magic_version_kind_codec_flags_len() {
    let good = files()[0].clone();
    let refused = |at: usize, value: &[u8], why: &str| {
        let mut bytes = good.clone();
        bytes[at..at + value.len()].copy_from_slice(value);
        assert!(
            matches!(
                decode(&bytes, &DecodeLimits::default()),
                Err(FormatError::Header(_))
            ),
            "{why}"
        );
    };
    refused(0, b"MPHX", "magic");
    refused(4, &2u16.to_le_bytes(), "a newer version");
    refused(4, &0u16.to_le_bytes(), "version 0");
    refused(6, &[0], "kind 0");
    refused(6, &[5], "kind 5");
    refused(7, &[1], "the reserved quantised codec");
    refused(
        8,
        &TRIANGLE_MATERIALS.to_le_bytes(),
        "a mesh flag on a hull",
    );
    refused(8, &(1u32 << 9).to_le_bytes(), "an unknown flag");
    refused(12, &100u32.to_le_bytes(), "header length");
    assert!(matches!(
        decode(&good[..40], &DecodeLimits::default()),
        Err(FormatError::Header(_))
    ));
    let mut long = good.clone();
    long.extend_from_slice(&[0; 4]);
    assert!(matches!(
        decode(&long, &DecodeLimits::default()),
        Err(FormatError::Length { .. })
    ));
}

#[test]
fn encode_decode_is_identity_for_each_kind() {
    for (shape, bytes) in shapes().iter().zip(files()) {
        let (header, decoded) = decode(&bytes, &DecodeLimits::default()).unwrap();
        assert_eq!(header.kind, shape.kind());
        assert_eq!(encode(&decoded, header.cook_fingerprint).unwrap(), bytes);
        assert_eq!(&decoded, &canonical(shape).unwrap());
    }
}

#[test]
fn encode_canonicalises() {
    let hull = cube([0.0; 3], 1.0);
    let mut shuffled = hull.clone();
    // Reverse the vertices (renumbering the triangles), rotate and reorder the triangles.
    let n = shuffled.vertices.len() as u16;
    shuffled.vertices.reverse();
    shuffled.triangles = hull
        .triangles
        .iter()
        .rev()
        .map(|t| {
            let t = t.map(|i| n - 1 - i);
            [t[1], t[2], t[0]]
        })
        .collect();
    let a = encode(&CookedShape::Convex(hull.clone()), FP).unwrap();
    let b = encode(&CookedShape::Convex(shuffled.clone()), FP).unwrap();
    assert_eq!(a, b, "vertex and triangle order do not matter");

    let mut negative = hull.clone();
    negative.vertices[0] = [-0.0, -0.0, -0.0];
    assert_eq!(
        encode(&CookedShape::Convex(negative), FP).unwrap(),
        a,
        "-0.0 is +0.0"
    );

    let small = cube([2.0, 0.0, 0.0], 0.5);
    let ab = encode(
        &CookedShape::Compound(vec![hull.clone(), small.clone()]),
        FP,
    )
    .unwrap();
    let ba = encode(&CookedShape::Compound(vec![small, shuffled]), FP).unwrap();
    assert_eq!(ab, ba, "part order does not matter");
}

#[test]
fn payload_hash_mismatch_refused() {
    for bytes in files() {
        let mut bad = bytes.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert_eq!(
            decode(&bad, &DecodeLimits::default()).unwrap_err(),
            FormatError::Hash
        );
    }
}

#[test]
fn aabb_mismatch_refused() {
    for bytes in files() {
        let mut bad = bytes.clone();
        let x = f32::from_le_bytes(bad[52..56].try_into().unwrap()) + 0.25;
        bad[52..56].copy_from_slice(&x.to_le_bytes());
        assert_eq!(
            decode(&bad, &DecodeLimits::default()).unwrap_err(),
            FormatError::Aabb
        );
    }
}

#[test]
fn non_canonical_and_bad_payloads_refused() {
    // Swap two hull vertices in place: valid geometry, not canonical.
    let mut bytes = files()[0].clone();
    let at = HEADER_LEN + 8;
    let (a, b) = (
        bytes[at..at + 12].to_vec(),
        bytes[at + 12..at + 24].to_vec(),
    );
    bytes[at..at + 12].copy_from_slice(&b);
    bytes[at + 12..at + 24].copy_from_slice(&a);
    rehash(&mut bytes);
    assert!(decode(&bytes, &DecodeLimits::default()).is_err());

    // A NaN vertex.
    let mut bytes = files()[2].clone();
    bytes[HEADER_LEN + 8..HEADER_LEN + 12].copy_from_slice(&f32::NAN.to_le_bytes());
    rehash(&mut bytes);
    assert_eq!(
        decode(&bytes, &DecodeLimits::default()).unwrap_err(),
        FormatError::NonFinite("triangle mesh vertices")
    );

    // A triangle index past the vertices.
    let mut bytes = files()[2].clone();
    let tri = HEADER_LEN + 8 + 4 * 12;
    bytes[tri..tri + 4].copy_from_slice(&9u32.to_le_bytes());
    rehash(&mut bytes);
    assert_eq!(
        decode(&bytes, &DecodeLimits::default()).unwrap_err(),
        FormatError::Index("triangle mesh triangles")
    );

    // A hole bit past the last cell.
    let mut bytes = files()[3].clone();
    let holes = HEADER_LEN + 28 + 24;
    bytes[holes..holes + 4].copy_from_slice(&(1u32 << 31).to_le_bytes());
    rehash(&mut bytes);
    assert!(matches!(
        decode(&bytes, &DecodeLimits::default()),
        Err(FormatError::Arrays(_))
    ));

    // Encode refuses what it cannot write.
    let mut two = cube([0.0; 3], 1.0);
    two.vertices.truncate(3);
    assert!(encode(&CookedShape::Convex(two), FP).is_err());
    assert!(encode(&CookedShape::Compound(vec![cube([0.0; 3], 1.0)]), FP).is_err());
}

#[test]
fn counts_checked_before_allocation() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let mut cases = Vec::new();
    // A triangle mesh claiming 4 billion vertices and triangles.
    let mut mesh = files()[2].clone();
    mesh[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    mesh[HEADER_LEN + 4..HEADER_LEN + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    cases.push(mesh);
    // A compound claiming 4 billion parts.
    let mut compound = files()[1].clone();
    compound[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    cases.push(compound);
    // A height field of 4,097 x 4,097 with 16 bytes of payload.
    let mut field = files()[3].clone();
    field[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&4097u32.to_le_bytes());
    field[HEADER_LEN + 4..HEADER_LEN + 8].copy_from_slice(&4097u32.to_le_bytes());
    cases.push(field);
    for bytes in cases {
        GLOBAL.reset_largest();
        assert!(decode(&bytes, &DecodeLimits::default()).is_err());
        let largest = GLOBAL.largest_allocation();
        assert!(largest <= 64 * 1024 * 1024, "{largest} bytes at once");
    }
    let tight = DecodeLimits {
        max_vertices: 3,
        ..DecodeLimits::default()
    };
    assert!(matches!(
        decode(&files()[2], &tight),
        Err(FormatError::Limit {
            what: "vertices",
            ..
        })
    ));
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn no_panic(bytes: &[u8], what: &str) {
    GLOBAL.reset_largest();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let _ = decode(bytes, &DecodeLimits::default());
        let _ = read_header(bytes);
    }));
    assert!(outcome.is_ok(), "{what} panicked");
    let largest = GLOBAL.largest_allocation();
    assert!(
        largest <= 64 * 1024 * 1024,
        "{what} allocated {largest} bytes"
    );
}

#[test]
fn random_bytes_never_panic() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let (mut plausible, mut past_header) = (0, 0);
    for seed in 1..=10_000u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let len = rng.below(400);
        let mut bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        if bytes.len() >= HEADER_LEN && rng.below(2) == 0 {
            // A plausible header, so the payload gets read.
            bytes[..4].copy_from_slice(b"MPHS");
            bytes[4..6].copy_from_slice(&1u16.to_le_bytes());
            let kind = 1 + rng.below(4) as u8;
            bytes[6] = kind;
            bytes[7] = 0;
            // Only the flags the kind allows, so the header passes.
            let allowed = match kind {
                3 => TRIANGLE_MATERIALS,
                4 => CELL_HOLES | CELL_MATERIALS,
                _ => 0,
            };
            bytes[8..12].copy_from_slice(&(rng.next() as u32 & allowed).to_le_bytes());
            bytes[12..16].copy_from_slice(&96u32.to_le_bytes());
            let payload = (bytes.len() - HEADER_LEN) as u64;
            bytes[16..24].copy_from_slice(&payload.to_le_bytes());
            rehash(&mut bytes);
            plausible += 1;
            if read_header(&bytes).is_ok() {
                past_header += 1;
            }
        }
        no_panic(&bytes, &format!("seed {seed}"));
    }
    // Every plausible header reaches the payload checks.
    assert!(plausible > 1_000);
    assert_eq!(past_header, plausible);
}

#[test]
fn mutated_valid_files_never_panic() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    for (k, valid) in files().iter().enumerate() {
        for seed in 1..=2_000u64 {
            let mut rng = Rng(seed * 7919 + k as u64);
            let mut bytes = valid.clone();
            for _ in 0..1 + rng.below(4) {
                if bytes.is_empty() {
                    break;
                }
                let at = rng.below(bytes.len());
                match rng.below(4) {
                    0 => bytes[at] ^= 1 << rng.below(8),
                    1 => bytes[at] = rng.next() as u8,
                    2 => {
                        let chunk: Vec<u8> = bytes
                            .iter()
                            .skip(at)
                            .take(1 + rng.below(16))
                            .copied()
                            .collect();
                        bytes.splice(at..at, chunk);
                    }
                    _ => bytes.truncate(at),
                }
            }
            if rng.below(2) == 0 && bytes.len() >= HEADER_LEN {
                // Keep the hash right half the time, so the checks after it run.
                rehash(&mut bytes);
            }
            no_panic(&bytes, &format!("kind {k} seed {seed}"));
        }
    }
}

/// #466's F3: a triangle whose size is not a number is refused, not passed on its finite edges:
/// a NaN vertex, and an out-of-range index (which `check_triangles` reads as NaN).
#[test]
fn a_triangle_with_a_nan_or_missing_vertex_is_refused() {
    let t = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0]];
    assert!(longest_edge(t).is_nan());
    assert!(check_triangle(t, TriangleAt::Mesh(0)).is_err());
    let mesh = |vertices: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>| {
        CookedShape::TriMesh(TriMesh {
            vertices,
            triangles,
            materials: None,
        })
    };
    let ok = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    assert!(check_triangles(&mesh(ok.to_vec(), vec![[0, 1, 2]])).is_ok());
    assert!(check_triangles(&mesh(
        vec![ok[0], ok[1], [f32::NAN, 0.0, 0.0]],
        vec![[0, 1, 2]]
    ))
    .is_err());
    assert!(check_triangles(&mesh(ok.to_vec(), vec![[0, 1, 7]])).is_err());
}
