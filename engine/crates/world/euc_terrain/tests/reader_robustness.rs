//! The cooked tile reader on bytes it did not write (TERR-01): random bytes, and valid
//! payloads with random damage. `decode` must return, never panic, and whatever it accepts
//! must sample safely and encode back to the same bytes.

use euc_math::{OctNormal16, Rng, StreamId};
use euc_terrain::{
    payload_len, HeightfieldTile, TerrainError, TerrainLayerId, TileParts, TILE_MAGIC,
};
use euc_world::CellId;

fn random_tile(rng: &mut Rng, resolution: u16) -> HeightfieldTile {
    let n = usize::from(resolution);
    let q = n - 1;
    let layers = rng.range_u32(0..9) as usize;
    HeightfieldTile::new(TileParts {
        cell: CellId::new(0, rng.range_u32(0..1 << 27), rng.range_u32(0..1 << 27), 0).unwrap(),
        resolution,
        spacing_m: 128.0 / q as f32,
        height_scale_log2: -(rng.range_u32(0..11) as i8),
        height_offset_steps: rng.next_u32() as i32,
        heights: (0..n * n).map(|_| rng.next_u32() as u16).collect(),
        normals: (0..n * n)
            .map(|_| OctNormal16(rng.next_u32() as u16))
            .collect(),
        weights: (0..2 * n * n)
            .map(|_| rng.next_u32().to_le_bytes())
            .collect(),
        layer_ids: (0..layers).map(|l| TerrainLayerId(l as u16 * 3)).collect(),
        holes: (0..q * q / 8).map(|_| rng.next_u32() as u8).collect(),
        quad_material: (0..q * q)
            .map(|_| rng.range_u32(0..layers.max(1) as u32) as u8)
            .collect(),
    })
    .unwrap()
}

/// Decodes, and uses whatever was accepted.
fn exercise(bytes: &[u8], rng: &mut Rng) -> bool {
    match HeightfieldTile::decode(bytes) {
        Ok(tile) => {
            assert_eq!(tile.encode(), bytes);
            for _ in 0..64 {
                let (gx, gz) = (rng.f64() * 600.0 - 40.0, rng.f64() * 600.0 - 40.0);
                let sample = tile.sample_grid(gx, gz);
                assert!(sample.height_m.is_finite());
                assert!(sample.normal.y > 0.0);
                let _ = tile.quad_layer(sample.quad_x, sample.quad_z);
                let _ = tile.is_hole(sample.quad_x, sample.quad_z);
            }
            true
        }
        Err(err) => {
            assert!(matches!(err, TerrainError::PayloadDecode(_)), "{err:?}");
            false
        }
    }
}

#[test]
fn random_bytes_never_panic_the_reader() {
    let mut rng = Rng::stream(0x7E44_0101, StreamId::from_name("reader_robustness"));
    let full = payload_len(129).unwrap();
    for case in 0..3000 {
        // Lengths around the header and, now and then, a full payload's length.
        let len = match case % 50 {
            0 => full,
            1 => full + 1,
            2 => full - 1,
            _ => rng.range_u32(0..200) as usize,
        };
        let mut bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
        // Half the cases get past the magic, a quarter past the version and resolution too.
        if case % 2 == 0 && len >= 8 {
            bytes[..4].copy_from_slice(&TILE_MAGIC);
            if case % 4 == 0 {
                bytes[4..8].copy_from_slice(&[1, 0, 129, 0]);
            }
        }
        // Random bytes are a valid tile only by a chance too small to see.
        assert!(!exercise(&bytes, &mut rng));
    }
}

#[test]
fn damaged_payloads_are_refused_or_read_safely() {
    let mut rng = Rng::stream(0x7E44_0102, StreamId::from_name("reader_robustness"));
    let mut accepted = 0;
    let mut refused = 0;
    for resolution in [129u16, 513] {
        let good = random_tile(&mut rng, resolution).encode();
        assert!(exercise(&good, &mut rng));
        let cases = if resolution == 129 { 600 } else { 40 };
        for case in 0..cases {
            let mut bytes = good.clone();
            match case % 4 {
                // Flip bits in the header.
                0 => {
                    for _ in 0..rng.range_u32(1..4) {
                        bytes[rng.range_u32(0..44) as usize] ^= 1 << rng.range_u32(0..8);
                    }
                }
                // Overwrite a run anywhere.
                1 => {
                    let at = rng.range_u32(0..bytes.len() as u32) as usize;
                    let run = (rng.range_u32(1..64) as usize).min(bytes.len() - at);
                    for b in &mut bytes[at..at + run] {
                        *b = rng.next_u32() as u8;
                    }
                }
                // Cut it short.
                2 => bytes.truncate(rng.range_u32(0..bytes.len() as u32) as usize),
                // Add to it.
                _ => bytes.extend((0..rng.range_u32(1..9)).map(|_| 0xA5)),
            }
            if exercise(&bytes, &mut rng) {
                accepted += 1;
            } else {
                refused += 1;
            }
        }
    }
    // Damage to heights, normals, weights and holes still makes a valid tile; damage to the
    // length or the header mostly does not. Both paths must have run.
    assert!(accepted > 50, "{accepted}");
    assert!(refused > 300, "{refused}");
}
