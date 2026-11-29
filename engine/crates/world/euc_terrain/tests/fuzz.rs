//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_math::{OctNormal16, Quat, Vec3};
use euc_memory::CountingAllocator;
use euc_terrain::{
    FoliageCellData, FoliageInstance, FoliageKey, FoliageRemoved, HeightfieldTile,
    JunctionArmRecord, JunctionRecord, LaneDirection, LaneKind, LaneRecord, RoadCellData,
    TerrainLayerId, TileParts, TILE_RESOLUTION,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use euc_world::CellId;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// A 129² tile with `layers` layers and a simple pattern in every plane.
fn tile(layers: usize, salt: u32) -> Vec<u8> {
    let n = usize::from(TILE_RESOLUTION);
    let q = n - 1;
    HeightfieldTile::new(TileParts {
        cell: CellId::new(0, 3 + salt, 9, 0).unwrap(),
        resolution: TILE_RESOLUTION,
        spacing_m: 1.0,
        height_scale_log2: -4,
        height_offset_steps: -1000 * salt as i32,
        heights: (0..n * n).map(|i| (i as u32 * 7 + salt) as u16).collect(),
        normals: (0..n * n)
            .map(|i| OctNormal16(0x8080 ^ (i as u16 & 0x0303)))
            .collect(),
        weights: (0..2 * n * n).map(|i| [i as u8, 0, 255, 0]).collect(),
        layer_ids: (0..layers).map(|l| TerrainLayerId(l as u16 * 3)).collect(),
        holes: (0..q * q / 8)
            .map(|i| if i % 97 == 0 { 0x81 } else { 0 })
            .collect(),
        quad_material: (0..q * q).map(|i| (i % layers.max(1)) as u8).collect(),
    })
    .unwrap()
    .encode()
}

fn foliage() -> Vec<Vec<u8>> {
    let cell = CellId::new(0, 12, 34, 0).unwrap();
    let instances = vec![
        FoliageInstance::new(0, [1.0, 2.0, 3.0], Quat::IDENTITY, 1.0),
        FoliageInstance::new(
            0,
            [-5.0, 0.0, 60.0],
            Quat::from_axis_angle(Vec3::Y, 1.0),
            0.5,
        ),
        FoliageInstance::new(
            4,
            [10.0, 7.5, -3.0],
            Quat::from_axis_angle(Vec3::Y, -2.0),
            2.0,
        ),
    ];
    vec![
        FoliageCellData {
            cell,
            instances: Vec::new(),
        }
        .encode(),
        FoliageCellData { cell, instances }.encode(),
    ]
}

fn road() -> Vec<Vec<u8>> {
    let cell = CellId::new(0, 40, 41, 0).unwrap();
    let lane = |spline_id, kind, direction, points: Vec<[f32; 3]>| LaneRecord {
        spline_id,
        lane: 0,
        kind,
        direction,
        width_m: 3.5,
        speed_limit_mps: 13.9,
        s_start_m: 2.0,
        s_end_m: 40.5,
        points,
    };
    let full = RoadCellData {
        cell,
        lanes: vec![
            lane(
                7,
                LaneKind::Car,
                LaneDirection::Forward,
                vec![[0.0, 5.0, 1.0], [10.0, 5.5, 2.0], [28.0, 6.0, 9.0]],
            ),
            lane(
                9,
                LaneKind::Sidewalk,
                LaneDirection::Both,
                vec![[-1.0, 0.0, -1.0], [-4.0, 0.0, -1.0]],
            ),
        ],
        junctions: vec![JunctionRecord {
            id: 2,
            pos: [3.0, 5.0, -8.0],
            radius_m: 6.5,
            arms: vec![
                JunctionArmRecord {
                    spline_id: 7,
                    s_m: 40.5,
                    leaves: false,
                },
                JunctionArmRecord {
                    spline_id: 9,
                    s_m: 6.5,
                    leaves: true,
                },
            ],
        }],
    };
    let empty = RoadCellData {
        cell,
        lanes: Vec::new(),
        junctions: Vec::new(),
    };
    vec![empty.encode(), full.encode()]
}

fn removals() -> Vec<Vec<u8>> {
    let removed = |x, y, type_index, px: f32, pz: f32| {
        FoliageRemoved::new(
            CellId::new(0, x, y, 0).unwrap(),
            FoliageKey {
                type_index,
                x_bits: px.to_bits(),
                z_bits: pz.to_bits(),
            },
        )
        .unwrap()
        .encode()
        .to_vec()
    };
    vec![
        removed(0, 0, 0, 0.0, 0.0),
        removed(77, 1 << 20, 9, -12.5, 64.0),
    ]
}

#[test]
fn fuzz_decoders() {
    let tiles = vec![tile(0, 0), tile(3, 1)];
    for seed in &tiles {
        assert!(HeightfieldTile::decode(seed).is_ok());
    }
    for seed in foliage() {
        assert!(FoliageCellData::decode(&seed).is_ok());
    }
    for seed in road() {
        assert!(RoadCellData::decode(&seed).is_ok());
    }
    for seed in removals() {
        assert!(FoliageRemoved::decode(&seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("terrain_tile", tiles, |bytes| {
            // The format promises `encode(decode(b)) == b` for every `b` it accepts, a stronger
            // check than `round_trip` and one decode of 218 KB instead of three.
            if let Ok(tile) = HeightfieldTile::decode(bytes) {
                assert!(
                    tile.encode() == bytes,
                    "a decoded tile does not encode back"
                );
                // A consumer samples a tile it was handed: every sample must be safe and finite.
                for (gx, gz) in [
                    (-3.0, -3.0),
                    (0.0, 0.0),
                    (64.5, 17.25),
                    (128.0, 128.0),
                    (900.0, 1.0),
                ] {
                    let sample = tile.sample_grid(gx, gz);
                    assert!(sample.height_m.is_finite());
                    let _ = tile.quad_layer(sample.quad_x, sample.quad_z);
                    let _ = tile.is_hole(sample.quad_x, sample.quad_z);
                }
            }
        }))
        .target(Target::new("terrain_foliage", foliage(), |bytes| {
            round_trip(bytes, FoliageCellData::decode, FoliageCellData::encode);
            if let Ok(data) = FoliageCellData::decode(bytes) {
                for instance in &data.instances {
                    let _ = (instance.rotation(), instance.scale(), instance.position());
                    let _ = FoliageKey::of(instance);
                }
            }
        }))
        .target(Target::new("terrain_road", road(), |bytes| {
            round_trip(bytes, RoadCellData::decode, RoadCellData::encode);
        }))
        .target(Target::new(
            "terrain_foliage_removal",
            removals(),
            |bytes| {
                round_trip(bytes, FoliageRemoved::decode, |r| r.encode().to_vec());
                if let Ok(removed) = FoliageRemoved::decode(bytes) {
                    let _ = removed.cell();
                }
            },
        ))
        .run_or_panic();
}
