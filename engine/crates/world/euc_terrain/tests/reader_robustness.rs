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

mod road_data {
    use euc_math::{Rng, StreamId};
    use euc_terrain::{
        JunctionArmRecord, JunctionRecord, LaneDirection, LaneKind, LaneRecord, RoadCellData,
        TerrainError, ROAD_DATA_MAGIC,
    };
    use euc_world::CellId;

    fn random_data(rng: &mut Rng) -> RoadCellData {
        let lanes = (0..rng.range_u32(0..6))
            .map(|_| {
                let start = rng.f32() * 500.0;
                LaneRecord {
                    spline_id: rng.next_u32(),
                    lane: rng.next_u32() as u8,
                    kind: [
                        LaneKind::Car,
                        LaneKind::Bike,
                        LaneKind::Sidewalk,
                        LaneKind::Rail,
                    ][rng.range_u32(0..4) as usize],
                    direction: [
                        LaneDirection::Forward,
                        LaneDirection::Backward,
                        LaneDirection::Both,
                    ][rng.range_u32(0..3) as usize],
                    width_m: 1.0 + rng.f32() * 4.0,
                    speed_limit_mps: rng.f32() * 40.0,
                    s_start_m: start,
                    s_end_m: start + rng.f32() * 100.0,
                    points: (0..rng.range_u32(2..40))
                        .map(|_| [rng.f32() * 128.0 - 64.0, rng.f32() * 50.0, rng.f32()])
                        .collect(),
                }
            })
            .collect();
        let junctions = (0..rng.range_u32(0..3))
            .map(|id| JunctionRecord {
                id,
                pos: [rng.f32(), rng.f32(), rng.f32()],
                radius_m: 1.0 + rng.f32() * 20.0,
                arms: (0..rng.range_u32(2..7))
                    .map(|_| JunctionArmRecord {
                        spline_id: rng.next_u32(),
                        s_m: rng.f32() * 900.0,
                        leaves: rng.chance(0.5),
                    })
                    .collect(),
            })
            .collect();
        RoadCellData {
            cell: CellId::new(0, rng.range_u32(0..1 << 27), rng.range_u32(0..1 << 27), 0).unwrap(),
            lanes,
            junctions,
        }
    }

    /// Decodes; whatever is accepted must encode back to the same bytes.
    fn exercise(bytes: &[u8]) -> bool {
        match RoadCellData::decode(bytes) {
            Ok(data) => {
                assert_eq!(data.encode(), bytes);
                true
            }
            Err(err) => {
                assert!(matches!(err, TerrainError::PayloadDecode(_)), "{err:?}");
                false
            }
        }
    }

    #[test]
    fn random_bytes_never_panic_the_road_data_reader() {
        let mut rng = Rng::stream(0x7E44_0711, StreamId::from_name("reader_robustness"));
        for case in 0..5000 {
            let len = rng.range_u32(0..300) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
            // Most cases get past the magic, version and cell, into the counts and records,
            // with small counts so the records themselves are read.
            if case % 4 != 0 && len >= 24 {
                bytes[..4].copy_from_slice(&ROAD_DATA_MAGIC);
                bytes[4..8].copy_from_slice(&[1, 0, 0, 0]);
                bytes[14..16].copy_from_slice(&[0, 0]);
                bytes[16..24].copy_from_slice(&[rng.range_u32(0..3) as u8, 0, 0, 0, 0, 0, 0, 0]);
            }
            exercise(&bytes);
        }
        // Counts that would ask for gigabytes are refused, not allocated.
        let mut huge = Vec::new();
        huge.extend_from_slice(&ROAD_DATA_MAGIC);
        huge.extend_from_slice(&[1, 0, 0, 0]);
        huge.extend_from_slice(&[0; 8]);
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(!exercise(&huge));
    }

    #[test]
    fn damaged_road_data_is_refused_or_read_back_the_same() {
        let mut rng = Rng::stream(0x7E44_0712, StreamId::from_name("reader_robustness"));
        let (mut accepted, mut refused) = (0, 0);
        for _ in 0..200 {
            let good = random_data(&mut rng).encode();
            assert!(exercise(&good));
            for case in 0..8 {
                let mut bytes = good.clone();
                match case % 4 {
                    0 => {
                        let at = rng.range_u32(0..bytes.len() as u32) as usize;
                        bytes[at] ^= 1 << rng.range_u32(0..8);
                    }
                    1 => {
                        let at = rng.range_u32(0..bytes.len() as u32) as usize;
                        let run = (rng.range_u32(1..16) as usize).min(bytes.len() - at);
                        for b in &mut bytes[at..at + run] {
                            *b = rng.next_u32() as u8;
                        }
                    }
                    2 => bytes.truncate(rng.range_u32(0..bytes.len() as u32) as usize),
                    _ => bytes.extend((0..rng.range_u32(1..9)).map(|_| 0x5A)),
                }
                if exercise(&bytes) {
                    accepted += 1;
                } else {
                    refused += 1;
                }
            }
        }
        assert!(accepted > 100, "{accepted}");
        assert!(refused > 800, "{refused}");
    }
}

mod foliage {
    use euc_math::{Quat, Rng, StreamId};
    use euc_terrain::{FoliageCellData, FoliageInstance, TerrainError, FOLIAGE_MAGIC};
    use euc_world::CellId;

    fn exercise(bytes: &[u8]) -> bool {
        match FoliageCellData::decode(bytes) {
            Ok(data) => {
                assert_eq!(data.encode(), bytes);
                for instance in &data.instances {
                    assert!(instance.scale() > 0.0);
                    let r = instance.rotation();
                    assert!(r.x.is_finite() && r.w.is_finite());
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
    fn random_and_damaged_bytes_never_panic_the_foliage_reader() {
        let mut rng = Rng::stream(0x7E44_0201, StreamId::from_name("reader_robustness"));
        let good = FoliageCellData {
            cell: CellId::new(0, 9, 9, 0).unwrap(),
            instances: (0..40u16)
                .map(|i| {
                    FoliageInstance::new(
                        i / 8,
                        [
                            rng.f32() * 128.0 - 64.0,
                            rng.f32() * 90.0,
                            rng.f32() * 128.0 - 64.0,
                        ],
                        Quat::IDENTITY,
                        0.5 + rng.f32(),
                    )
                })
                .collect(),
        }
        .encode();
        assert!(exercise(&good));
        let (mut accepted, mut refused) = (0, 0);
        for case in 0..6000 {
            let mut bytes = good.clone();
            match case % 5 {
                // Random bytes, most of them past the magic and version.
                0 => {
                    bytes = (0..rng.range_u32(0..200))
                        .map(|_| rng.next_u32() as u8)
                        .collect();
                    if bytes.len() >= 8 && case % 10 == 0 {
                        bytes[..4].copy_from_slice(&FOLIAGE_MAGIC);
                        bytes[4..8].copy_from_slice(&[1, 0, 0, 0]);
                    }
                }
                1 => {
                    let at = rng.range_u32(0..bytes.len() as u32) as usize;
                    bytes[at] ^= 1 << rng.range_u32(0..8);
                }
                2 => {
                    let at = rng.range_u32(0..bytes.len() as u32) as usize;
                    let run = (rng.range_u32(1..24) as usize).min(bytes.len() - at);
                    for b in &mut bytes[at..at + run] {
                        *b = rng.next_u32() as u8;
                    }
                }
                3 => bytes.truncate(rng.range_u32(0..bytes.len() as u32) as usize),
                _ => bytes.extend((0..rng.range_u32(1..30)).map(|_| 0x33)),
            }
            if exercise(&bytes) {
                accepted += 1;
            } else {
                refused += 1;
            }
        }
        // Damage to rotations, scales and flags still reads; damage to lengths, the header,
        // the type order or an offset's bits mostly does not.
        assert!(accepted > 300, "{accepted}");
        assert!(refused > 3000, "{refused}");
    }
}
