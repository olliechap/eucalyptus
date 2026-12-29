//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_population::{
    ArchetypeId, ArchetypeRole, CapacityCellData, CapacityMap, DensityCurve, DistrictCellData,
    DistrictId, DistrictMap, DistrictPolygon, DistrictRaster, DistrictRules, DistrictTable,
    PopulationProfile, TileCapacity, WeightedArchetype, DISTRICT_TABLE_VERSION,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use euc_world::{CellId, GridDesc};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn grid() -> GridDesc {
    GridDesc::default()
}

fn leaf() -> CellId {
    CellId::from_world(WorldPos(DVec3::new(10.0, 0.0, 20.0)), 0, &grid())
}

fn district_cells() -> Vec<Vec<u8>> {
    let cell = leaf();
    let bounds = cell.bounds(&grid());
    let (x0, z0) = (bounds.min.0.x, bounds.min.0.z);
    let mut raster = DistrictRaster::filled(DistrictId(1));
    raster.set(3, 4, DistrictId(2));
    let polygons = [
        DistrictPolygon {
            district: DistrictId(5),
            priority: 2,
            points: vec![
                [x0 + 1.0, z0 + 1.0],
                [x0 + 30.0, z0 + 2.0],
                [x0 + 10.0, z0 + 25.0],
            ],
        },
        DistrictPolygon {
            district: DistrictId(6),
            priority: -1,
            points: vec![
                [x0 - 50.0, z0 - 50.0],
                [x0 + 5.0, z0 - 50.0],
                [x0 + 5.0, z0 + 5.0],
                [x0 - 50.0, z0 + 5.0],
            ],
        },
    ];
    [
        DistrictCellData::cook(&grid(), cell, DistrictRaster::filled(DistrictId(0)), &[]),
        DistrictCellData::cook(&grid(), cell, raster, &polygons),
    ]
    .into_iter()
    .map(|data| data.unwrap().encode())
    .collect()
}

fn capacity_cells() -> Vec<Vec<u8>> {
    let measured: Vec<TileCapacity> = (0..16)
        .map(|i| TileCapacity {
            sidewalk_m2: i as f32 * 10.0,
            lane_m: i as f32 * 2.5,
        })
        .collect();
    [vec![TileCapacity::default(); 16], measured]
        .iter()
        .map(|m| CapacityCellData::cook(&grid(), leaf(), m).unwrap().encode())
        .collect()
}

fn district_tables() -> Vec<Vec<u8>> {
    let mut core = DistrictRules::new(DistrictId(2), "core", "downtown");
    core.driver.aggression = 0.8;
    core.density_scale = 1.5;
    let tables = [
        DistrictTable {
            version: DISTRICT_TABLE_VERSION,
            districts: Vec::new(),
        },
        DistrictTable {
            version: DISTRICT_TABLE_VERSION,
            districts: vec![core, DistrictRules::new(DistrictId(7), "park", "quiet")],
        },
    ];
    tables
        .iter()
        .map(|t| t.to_ron().unwrap().into_bytes())
        .collect()
}

fn profiles() -> Vec<Vec<u8>> {
    let rich = PopulationProfile {
        name: "downtown".into(),
        archetypes: vec![
            WeightedArchetype {
                archetype: ArchetypeId(1),
                role: ArchetypeRole::Pedestrian,
                weight: 3.0,
            },
            WeightedArchetype {
                archetype: ArchetypeId(10),
                role: ArchetypeRole::Vehicle,
                weight: 1.0,
            },
        ],
        pedestrians: DensityCurve::flat(20.0),
        vehicles: DensityCurve::flat(30.0),
        weekday: [1.0, 1.0, 1.0, 1.0, 1.0, 1.5, 0.5],
        parked: DensityCurve::flat(0.5),
        ..PopulationProfile::default()
    };
    let quiet = PopulationProfile {
        name: "quiet".into(),
        ..PopulationProfile::default()
    };
    [quiet, rich]
        .iter()
        .map(|p| p.to_ron().unwrap().into_bytes())
        .collect()
}

/// Text through a reader: bytes that are not UTF-8 are refused before it.
fn text<T, E: std::fmt::Display>(
    bytes: &[u8],
    read: impl Fn(&str) -> Result<T, E>,
) -> Result<T, String> {
    let text = std::str::from_utf8(bytes).map_err(|err| err.to_string())?;
    read(text).map_err(|err| err.to_string())
}

#[test]
fn fuzz_decoders() {
    let districts = district_cells();
    let capacities = capacity_cells();
    let tables = district_tables();
    let profile_seeds = profiles();
    for seed in &districts {
        assert!(DistrictCellData::decode(seed).is_ok());
    }
    for seed in &capacities {
        assert!(CapacityCellData::decode(seed).is_ok());
    }
    for seed in &tables {
        assert!(text(seed, DistrictTable::from_ron).is_ok());
    }
    for seed in &profile_seeds {
        text(seed, PopulationProfile::from_ron).unwrap();
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("pop_district_cell", districts, |bytes| {
            round_trip(bytes, DistrictCellData::decode, DistrictCellData::encode);
            // What the payload kind does next: hands the raster and polygons to the map, which
            // lookups then read.
            if let Ok(data) = DistrictCellData::decode(bytes) {
                let mut map = DistrictMap::new(grid(), DistrictId(0));
                let _ = map.set_raster(data.cell, data.raster);
                if map.set_cell_polygons(data.cell, data.polygons).is_ok() && map.raster_count() > 0
                {
                    let bounds = data.cell.bounds(&grid());
                    for t in [0.0, 0.3, 0.999] {
                        let x = bounds.min.0.x + (bounds.max.0.x - bounds.min.0.x) * t;
                        let z = bounds.min.0.z + (bounds.max.0.z - bounds.min.0.z) * (1.0 - t);
                        let _ = map.district_at(WorldPos(DVec3::new(x, 0.0, z)));
                    }
                }
            }
        }))
        .target(Target::new("pop_capacity_cell", capacities, |bytes| {
            round_trip(bytes, CapacityCellData::decode, CapacityCellData::encode);
            if let Ok(data) = CapacityCellData::decode(bytes)
                && let Ok(mut map) = CapacityMap::new(grid(), TileCapacity::default())
            {
                let _ = map.set_cell(data.cell, data.capacity);
            }
        }))
        .target(Target::new("pop_district_table", tables, |bytes| {
            round_trip(
                bytes,
                |b| text(b, DistrictTable::from_ron),
                |t| t.to_ron().expect("a read table writes").into_bytes(),
            );
        }))
        .target(Target::new("pop_profile", profile_seeds, |bytes| {
            round_trip(
                bytes,
                |b| text(b, PopulationProfile::from_ron),
                |p| p.to_ron().expect("a read profile writes").into_bytes(),
            );
        }))
        .run_or_panic();
}
