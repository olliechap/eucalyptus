//! Module invariant 4: no allocation on the per-tick density path. Once the field's vectors
//! have grown, an update over no more tiles than before allocates nothing. Its own test binary
//! without libtest's harness, so nothing else allocates while the counting allocator counts.

use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_population::{
    ArchetypeId, ArchetypeRole, CapacityMap, DensityCurve, DensityField, DensityInputs,
    DensitySource, DistrictId, DistrictMap, DistrictPolygon, DistrictRaster, DistrictRules,
    PopulationProfile, PopulationTables, TileCapacity, WeightedArchetype,
    POPULATION_PROFILE_VERSION,
};
use euc_weather::WeatherKind;
use euc_world::GridDesc;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn main() {
    let grid = GridDesc::default();
    let profile = PopulationProfile {
        version: POPULATION_PROFILE_VERSION,
        name: "core".into(),
        archetypes: vec![
            WeightedArchetype {
                archetype: ArchetypeId(1),
                role: ArchetypeRole::Pedestrian,
                weight: 1.0,
            },
            WeightedArchetype {
                archetype: ArchetypeId(2),
                role: ArchetypeRole::Vehicle,
                weight: 1.0,
            },
        ],
        pedestrians: DensityCurve::flat(20.0),
        vehicles: DensityCurve::flat(30.0),
        ..PopulationProfile::default()
    };
    let tables = PopulationTables::new(
        vec![profile],
        vec![
            DistrictRules::new(DistrictId(1), "a", "core"),
            DistrictRules::new(DistrictId(2), "b", "core"),
        ],
    )
    .unwrap();
    let mut map = DistrictMap::new(grid, DistrictId(1));
    for cell in grid.cell_range(
        0,
        euc_math::DAabb {
            min: at(-500.0, -500.0),
            max: at(500.0, 500.0),
        },
    ) {
        map.set_raster(cell, DistrictRaster::filled(DistrictId(2)))
            .unwrap();
    }
    map.add_polygon(DistrictPolygon {
        district: DistrictId(1),
        priority: 0,
        points: vec![[-100.0, -100.0], [300.0, -50.0], [0.0, 250.0]],
    })
    .unwrap();
    let capacity = CapacityMap::new(
        grid,
        TileCapacity {
            sidewalk_m2: 400.0,
            lane_m: 64.0,
        },
    )
    .unwrap();
    let inputs = |hour: f32| DensityInputs {
        hour,
        weekday: 3,
        weather: WeatherKind::Rain,
        scale: 1.0,
    };
    let sources = |dx: f64| {
        [
            DensitySource {
                pos: at(dx, 0.0),
                radius_m: 400.0,
            },
            DensitySource {
                pos: at(dx + 250.0, 100.0),
                radius_m: 400.0,
            },
        ]
    };

    let mut field = DensityField::new();
    // The sources move about within a tile while the clock runs. One pass warms the field's
    // vectors up to the largest set of tiles the pass sees; the second pass is counted.
    let pass = |field: &mut DensityField| {
        for step in 0..200u16 {
            let dx = f64::from(step % 8) * 0.5;
            field.update(
                &sources(dx),
                &inputs(f32::from(step) * 0.1),
                &tables,
                &map,
                &capacity,
            );
        }
    };
    pass(&mut field);
    let tiles = field.targets().len();
    let before = GLOBAL.report();
    pass(&mut field);
    let after = GLOBAL.report();
    let allocations = after.allocations - before.allocations;
    assert!(tiles > 500, "only {tiles} tiles");
    assert_eq!(
        allocations, 0,
        "200 warm density updates allocated {allocations} times"
    );
    println!("density_alloc: ok, 200 updates over about {tiles} tiles, 0 allocations");
}
