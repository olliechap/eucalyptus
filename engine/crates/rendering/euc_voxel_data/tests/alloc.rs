//! The `MVCE` decoder against damaged and hostile bytes (VOX-08b, the ruling's V11): it never
//! panics, refuses every case the ruling lists, re-encodes whatever it accepts to the same
//! bytes, and reserves no more than its input holds. Its own test binary without libtest's
//! harness, so nothing else allocates on another thread while the counting allocator counts (as
//! `euc_replication/tests/alloc.rs`).

mod common;

use common::*;
use euc_memory::CountingAllocator;
use euc_voxel_data::{
    decode_chunk_edits, encode_chunk_edits, ChunkEdits, ChunkRegion, VoxelChunks, VoxelEdit,
    VoxelError,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// The largest single allocation a decode may make: an entry list sized by a chunk count, at
/// 64 bytes an entry for at least 18 bytes of input, or a texel list at 20 bytes for 6; plus
/// what a refusal's message takes.
fn largest_bound(len: usize) -> u64 {
    4 * len as u64 + 256
}

/// What a decode may hold when it returns: every list together, at most 84 bytes for the 18
/// bytes of an entry with one texel.
fn held_bound(len: usize) -> u64 {
    5 * len as u64 + 256
}

/// Decodes `bytes` for `region`, checking the decode's largest allocation and what its result
/// holds against the bounds; when accepted, the entries re-encode to the same bytes.
fn decode_checked(bytes: &[u8], region: &ChunkRegion, what: &str) -> Option<Vec<ChunkEdits>> {
    GLOBAL.reset_largest();
    let before = GLOBAL.report().live_bytes;
    let out = decode_chunk_edits(bytes, region);
    let held = GLOBAL.report().live_bytes.saturating_sub(before);
    let largest = GLOBAL.largest_allocation();
    assert!(
        largest <= largest_bound(bytes.len()),
        "{what}: one allocation of {largest} bytes for {} bytes",
        bytes.len()
    );
    assert!(
        held <= held_bound(bytes.len()),
        "{what}: {held} bytes held for {} bytes",
        bytes.len()
    );
    let edits = out.ok()?;
    assert_eq!(
        encode_chunk_edits(region, &edits).unwrap(),
        bytes,
        "{what}: re-encodes"
    );
    Some(edits)
}

fn main() {
    damaged_mvce_never_panics_and_reserves_no_more_than_it_holds();
    println!("damaged_mvce_never_panics_and_reserves_no_more_than_it_holds ... ok");
    mvce_seeded_damage_is_refused_or_reencodes_identically();
    println!("mvce_seeded_damage_is_refused_or_reencodes_identically ... ok");
}

/// A header: magic, version, chunk size, chunk count.
fn header(version: u16, chunk_size: u32, count: u16) -> Vec<u8> {
    let mut out = b"MVCE".to_vec();
    out.extend(version.to_le_bytes());
    out.extend(chunk_size.to_le_bytes());
    out.extend(count.to_le_bytes());
    out
}

/// One entry: a chunk, its columns and its texels, with the counts given (which may lie).
fn entry(
    chunk: [u16; 2],
    column_count: u32,
    columns: &[(u16, i32)],
    texel_count: u32,
    texels: &[(u16, [u8; 4])],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(chunk[0].to_le_bytes());
    out.extend(chunk[1].to_le_bytes());
    out.extend(column_count.to_le_bytes());
    for &(i, h) in columns {
        out.extend(i.to_le_bytes());
        out.extend(h.to_le_bytes());
    }
    out.extend(texel_count.to_le_bytes());
    for &(i, rgba) in texels {
        out.extend(i.to_le_bytes());
        out.extend(rgba);
    }
    out
}

fn concat(parts: &[Vec<u8>]) -> Vec<u8> {
    parts.concat()
}

/// The ruling's cases, one by one, each refused within the bounds and changing nothing a
/// client holds; then every truncation and every trailing byte of good inputs.
fn damaged_mvce_never_panics_and_reserves_no_more_than_it_holds() {
    let with = chunks(true);
    let bare = chunks(false);
    // The corner region: chunks (4..6, 2..4), areas 16, 8, 4 and 2.
    let corner = with.region([16, 8, 6, 5]).unwrap();
    let corner_bare = bare.region([16, 8, 6, 5]).unwrap();
    let first = with.region([0, 0, 8, 8]).unwrap();

    // Good inputs these cases damage, accepted as they are.
    let good_corner = concat(&[
        header(1, 4, 2),
        entry([4, 2], 1, &[(3, 7)], 1, &[(15, [1, 2, 3, 4])]),
        entry([5, 3], 2, &[(0, -1), (1, 65_535)], 0, &[]),
    ]);
    assert_eq!(
        decode_checked(&good_corner, &corner, "good").unwrap().len(),
        2
    );
    let pad = vec![0u8; 4096];

    let big = |n: u32| (0..n).map(|i| (i as u16, 1)).collect::<Vec<_>>();
    let cases: Vec<(&str, &ChunkRegion, Vec<u8>)> = vec![
        (
            "no magic",
            &corner,
            concat(&[b"MVCD".to_vec(), good_corner[4..].to_vec()]),
        ),
        ("version 2", &corner, concat(&[header(2, 4, 0)])),
        ("version 0", &corner, concat(&[header(0, 4, 0)])),
        ("chunk size 0", &corner, concat(&[header(1, 0, 0)])),
        ("another chunk size", &corner, concat(&[header(1, 8, 0)])),
        (
            "u16::MAX chunks",
            &corner,
            concat(&[header(1, 4, u16::MAX), pad.clone()]),
        ),
        (
            "more chunks than the region's",
            &corner,
            concat(&[header(1, 4, 5), pad.clone()]),
        ),
        (
            "chunks past the bytes",
            &corner,
            concat(&[header(1, 4, 2), entry([4, 2], 1, &[(0, 1)], 0, &[])]),
        ),
        (
            "u32::MAX columns",
            &corner,
            concat(&[
                header(1, 4, 1),
                entry([4, 2], u32::MAX, &[], 0, &[]),
                pad.clone(),
            ]),
        ),
        (
            "u32::MAX texels",
            &corner,
            concat(&[
                header(1, 4, 1),
                entry([4, 2], 0, &[], u32::MAX, &[]),
                pad.clone(),
            ]),
        ),
        (
            "columns past the bytes",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 3, &[(0, 1)], 0, &[])]),
        ),
        (
            "a count above the chunk's area",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 17, &big(17), 0, &[])]),
        ),
        (
            "a count above a narrow chunk's area",
            &corner,
            concat(&[header(1, 4, 1), entry([5, 3], 3, &big(3), 0, &[])]),
        ),
        (
            "texels above a narrow chunk's area",
            &corner,
            concat(&[header(1, 4, 1), entry([5, 2], 0, &[], 9, &[(0, [0; 4]); 9])]),
        ),
        (
            "a chunk past the rect",
            &corner,
            concat(&[header(1, 4, 1), entry([3, 2], 1, &[(0, 1)], 0, &[])]),
        ),
        (
            "a chunk past the field",
            &corner,
            concat(&[header(1, 4, 1), entry([6, 2], 1, &[(0, 1)], 0, &[])]),
        ),
        (
            "a chunk far past the field",
            &corner,
            concat(&[
                header(1, 4, 1),
                entry([u16::MAX, u16::MAX], 1, &[(0, 1)], 0, &[]),
            ]),
        ),
        (
            "a duplicate chunk",
            &corner,
            concat(&[
                header(1, 4, 2),
                entry([4, 2], 1, &[(0, 1)], 0, &[]),
                entry([4, 2], 1, &[(1, 1)], 0, &[]),
            ]),
        ),
        (
            "unordered chunks",
            &corner,
            concat(&[
                header(1, 4, 2),
                entry([4, 3], 1, &[(0, 1)], 0, &[]),
                entry([5, 2], 1, &[(0, 1)], 0, &[]),
            ]),
        ),
        (
            "unordered columns",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 2, &[(2, 1), (1, 1)], 0, &[])]),
        ),
        (
            "a repeated index",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 2, &[(2, 1), (2, 1)], 0, &[])]),
        ),
        (
            "unordered texels",
            &corner,
            concat(&[
                header(1, 4, 1),
                entry([4, 2], 0, &[], 2, &[(5, [0; 4]), (4, [0; 4])]),
            ]),
        ),
        (
            "an index at the chunk's area",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 1, &[(16, 1)], 0, &[])]),
        ),
        (
            "an edge-chunk index past its area",
            &corner,
            concat(&[header(1, 4, 1), entry([5, 3], 1, &[(2, 1)], 0, &[])]),
        ),
        (
            "an edge-chunk texel past its area",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 3], 0, &[], 1, &[(4, [0; 4])])]),
        ),
        (
            "height -2",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 1, &[(0, -2)], 0, &[])]),
        ),
        (
            "height 65,536",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 1, &[(0, 65_536)], 0, &[])]),
        ),
        (
            "height i32::MIN",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 1, &[(0, i32::MIN)], 0, &[])]),
        ),
        (
            "texels on a field with none",
            &corner_bare,
            concat(&[header(1, 4, 1), entry([4, 2], 0, &[], 1, &[(0, [1; 4])])]),
        ),
        (
            "a chunk with no edit",
            &corner,
            concat(&[header(1, 4, 1), entry([4, 2], 0, &[], 0, &[])]),
        ),
        (
            "a trailing byte",
            &corner,
            concat(&[good_corner.clone(), vec![0]]),
        ),
        (
            "an empty list's trailing bytes",
            &first,
            concat(&[header(1, 4, 0), vec![0; 18]]),
        ),
    ];
    for (what, region, bytes) in &cases {
        assert!(
            decode_checked(bytes, region, what).is_none(),
            "{what} is accepted"
        );
        let mut client = if region.holds_texels() {
            chunks(true)
        } else {
            chunks(false)
        };
        let before = client.clone();
        if let Ok(edits) = decode_chunk_edits(bytes, region) {
            client.load_region_edits(region, &edits).unwrap();
        }
        assert_eq!(client, before, "{what}");
    }
    // The texel count refused on a field with none is a refusal, not a short read.
    let (_, _, painted) = cases
        .iter()
        .find(|(what, _, _)| *what == "texels on a field with none")
        .unwrap();
    let err = decode_chunk_edits(painted, &corner_bare).unwrap_err();
    assert!(
        matches!(&err, VoxelError::Params(m) if m.contains("holds none")),
        "{err:?}"
    );
    // A chunk size that differs from the field's: the region refuses another.
    let other = VoxelChunks::new(ground(), 8).unwrap();
    let region8 = other.region([0, 0, 16, 8]).unwrap();
    assert!(decode_checked(&good_corner, &region8, "chunk size 4 for 8").is_none());

    // Every truncation and every trailing byte of good inputs, seeded and full ones.
    let mut goods = vec![(corner, good_corner.clone())];
    for seed in 1..=6 {
        let mut c = chunks(true);
        let mut rng = Rng(seed);
        for _ in 0..25 {
            c.apply(&random_edit(&mut rng, true));
        }
        for rect in regions() {
            let region = c.region(rect).unwrap();
            let bytes = encode_chunk_edits(&region, &c.region_edits(&region)).unwrap();
            goods.push((region, bytes));
        }
    }
    let mut full = chunks(true);
    for y in 0..8 {
        for x in 0..8 {
            full.apply(&VoxelEdit::set(x, y, Some(99)));
            full.apply(&VoxelEdit::paint(x, y, [9; 4]));
        }
    }
    let full_bytes = encode_chunk_edits(&first, &full.region_edits(&first)).unwrap();
    assert_eq!(full_bytes.len(), first.max_encoded_len());
    goods.push((first, full_bytes));
    for (region, bytes) in &goods {
        assert!(decode_checked(bytes, region, "good").is_some());
        for cut in 0..bytes.len() {
            assert!(
                decode_checked(&bytes[..cut], region, "truncated").is_none(),
                "cut {cut}"
            );
        }
        for tail in [0u8, 1, 0xff] {
            let mut long = bytes.clone();
            long.push(tail);
            assert!(decode_checked(&long, region, "trailing").is_none());
        }
    }
}

/// 100,000 seeded mutations of good inputs, through the `mvce_decode` fuzz target's own entry:
/// each is refused, or decodes, re-encodes to the same bytes and loads as a catch-up; no decode
/// allocates past its bounds.
fn mvce_seeded_damage_is_refused_or_reencodes_identically() {
    let mut seeds: Vec<Vec<u8>> = Vec::new();
    for seed in 1..=8 {
        for flags in 0..12u8 {
            let mut c = chunks(flags & 1 != 0);
            let mut rng = Rng(seed * 31 + u64::from(flags));
            for _ in 0..12 {
                c.apply(&random_edit(&mut rng, flags & 1 != 0));
            }
            let rects = regions();
            let rect = rects[usize::from(flags >> 1) % rects.len()];
            let region = c.region(rect).unwrap();
            let bytes = encode_chunk_edits(&region, &c.region_edits(&region)).unwrap();
            seeds.push(mvce_input(flags, &bytes));
        }
    }
    for s in &seeds {
        assert!(mvce_target(s).is_some());
    }
    let regions_for = |flags: u8| {
        let rects = regions();
        let rect = rects[usize::from(flags >> 1) % rects.len()];
        chunks(flags & 1 != 0).region(rect).unwrap()
    };
    let mut rng = Rng(0x0b0b);
    let (mut accepted, mut refused) = (0u32, 0u32);
    for i in 0..100_000 {
        let mut input = seeds[rng.below(seeds.len() as u64) as usize].clone();
        for _ in 0..=rng.below(3) {
            let at = rng.below(input.len() as u64) as usize;
            match rng.below(6) {
                0 => input[at] ^= 1 << rng.below(8),
                1 => input[at] = rng.next_u64() as u8,
                2 => input.truncate(at.max(1)),
                3 => input.insert(at.max(1), rng.next_u64() as u8),
                4 if input.len() > 2 => {
                    input.remove(at.max(1).min(input.len() - 1));
                }
                _ => {
                    // A count-sized field overwritten with a large value.
                    let v = [u32::MAX, 0x0001_0000, 17, 65_535][rng.below(4) as usize];
                    let at = at.max(1);
                    for (k, b) in v.to_le_bytes().into_iter().enumerate() {
                        if let Some(slot) = input.get_mut(at + k) {
                            *slot = b;
                        }
                    }
                }
            }
        }
        let region = regions_for(input[0]);
        let what = format!("mutation {i}");
        let decoded = decode_checked(&input[1..], &region, &what);
        let through_target = mvce_target(&input);
        assert_eq!(decoded.map(|e| e.len()), through_target, "{what}");
        if through_target.is_some() {
            accepted += 1;
        } else {
            refused += 1;
        }
    }
    assert!(accepted > 1_000 && refused > 10_000, "{accepted} {refused}");
    println!("  {accepted} accepted and re-encoded, {refused} refused");
}
