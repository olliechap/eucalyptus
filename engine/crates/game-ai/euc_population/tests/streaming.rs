//! Population payloads on world partition's fake IO (POP-10): a cell's cooked districts and
//! spawn capacity arrive in the world's `DistrictMap` and `CapacityMap` with the cell, a data
//! layer's payloads stand in for the cell's while it is on, everything leaves with its cell,
//! and the density field follows.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_population::{
    ArchetypeId, ArchetypeRole, CapacityCellData, CapacityCellKind, CapacityMap, DensityCurve,
    DensityField, DensityInputs, DensitySource, DistrictCellData, DistrictCellKind, DistrictId,
    DistrictMap, DistrictPolygon, DistrictRaster, DistrictRules, PopulationProfile,
    PopulationTables, SpawnTile, TileCapacity, WeightedArchetype, CAPACITY_KIND, DISTRICT_KIND,
    POPULATION_PROFILE_VERSION,
};
use euc_weather::WeatherKind;
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, DataLayerId, DataLayerKind,
    GridDesc, LayerState, ManifestLayer, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig,
    WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const NIGHT: DataLayerId = DataLayerId(1);
const MISSION: DataLayerId = DataLayerId(2);
const FALLBACK: DistrictId = DistrictId(0);
const DOWNTOWN: DistrictId = DistrictId(1);
const PARK: DistrictId = DistrictId(2);
const MARKET: DistrictId = DistrictId(3);

fn grid() -> GridDesc {
    // 16 leaf cells of 64 m a side; cell (8, 8) starts at the world origin. Spawn tiles 16 m.
    GridDesc::new(64.0, 3, 4, 64.0).unwrap()
}

/// The cell `dx` cells east of the one at the world origin.
fn cell(dx: u32) -> CellId {
    CellId::new(0, 8 + dx, 8, 0).unwrap()
}

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A cell painted `district`, with a polygon of `over` across the middle of cells 0 and 1.
fn districts(c: CellId, district: DistrictId, over: DistrictId) -> Vec<u8> {
    let polygon = DistrictPolygon {
        district: over,
        priority: 0,
        points: vec![[40.0, 20.0], [90.0, 20.0], [90.0, 40.0], [40.0, 40.0]],
    };
    DistrictCellData::cook(&grid(), c, DistrictRaster::filled(district), &[polygon])
        .unwrap()
        .encode()
}

/// A cell whose every spawn tile has `lane_m` of lanes and `sidewalk_m2` of sidewalk.
fn capacity(c: CellId, sidewalk_m2: f32, lane_m: f32) -> Vec<u8> {
    let measured = [TileCapacity {
        sidewalk_m2,
        lane_m,
    }; 16];
    CapacityCellData::cook(&grid(), c, &measured)
        .unwrap()
        .encode()
}

type Payload = (CellId, &'static str, Option<DataLayerId>, Vec<u8>);

fn base_world() -> Vec<Payload> {
    let mut payloads = Vec::new();
    for dx in 0..2 {
        payloads.push((
            cell(dx),
            DISTRICT_KIND,
            None,
            districts(cell(dx), DOWNTOWN, PARK),
        ));
        payloads.push((
            cell(dx),
            CAPACITY_KIND,
            None,
            capacity(cell(dx), 100.0, 32.0),
        ));
    }
    payloads
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[Payload], role: PartitionRole) -> Rig {
        let grid = grid();
        let mut builder = ManifestBuilder::new(grid);
        let layers = [
            (NIGHT, DataLayerKind::TimeOfDay, 10),
            (MISSION, DataLayerKind::Mission, 20),
        ];
        for (id, kind, priority) in layers {
            builder.add_layer(ManifestLayer {
                id,
                kind,
                priority,
                replicated: false,
            });
        }
        let mut io = ScriptedIo::new(3);
        for (i, (c, kind, layer, bytes)) in payloads.iter().enumerate() {
            let id = AssetId((i as u128 + 1) << 64 | u128::from(c.to_bits()));
            builder.add_payload(
                *c,
                PayloadRecord {
                    kind: payload_kind_hash(kind),
                    layer: *layer,
                    asset: id,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(id, 0, bytes.clone());
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(role);
        let mut district = DistrictCellKind::new(grid, FALLBACK);
        let mut capacity = CapacityCellKind::new(grid, TileCapacity::default()).unwrap();
        for layer in manifest.layers() {
            activation.set_layer_priority(layer.id, layer.priority);
            district.set_layer_priority(layer.id, layer.priority);
            capacity.set_layer_priority(layer.id, layer.priority);
        }
        activation
            .register_payload_kind(Box::new(district))
            .unwrap();
        activation
            .register_payload_kind(Box::new(capacity))
            .unwrap();
        Rig {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: World::new(WorldDesc::default()),
            tick: 0,
        }
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            let mut activator = self.activation.with_world(&mut self.world);
            self.streamer
                .update(self.tick, &mut self.io, &mut activator);
        }
    }

    fn want(&mut self, cells: &[u32], wanted: bool) {
        for dx in cells {
            self.streamer.set_wanted(cell(*dx), wanted, None);
        }
        self.run(12);
    }

    fn layer(&mut self, layer: DataLayerId, on: bool) {
        let state = if on {
            LayerState::Active
        } else {
            LayerState::Inactive
        };
        self.streamer.set_layer_state(layer, state);
        self.run(12);
        assert!(self.streamer.layers_settled());
    }

    fn district(&self, x: f64, z: f64) -> DistrictId {
        self.world
            .resource::<DistrictMap>()
            .map_or(FALLBACK, |map| map.district_at(at(x, z)))
    }

    fn lanes(&self, x: f64, z: f64) -> f32 {
        self.world.resource::<CapacityMap>().map_or(0.0, |map| {
            map.tile(SpawnTile::from_world(at(x, z), &grid())).lane_m
        })
    }
}

#[test]
fn districts_and_capacity_arrive_with_their_cell_and_leave_with_it() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Client);
    let mut kinds: Vec<_> = rig.activation.payload_kinds().collect();
    kinds.sort_unstable();
    assert_eq!(kinds, vec!["district", "spawn_capacity"]);
    rig.want(&[0], true);
    assert_eq!(rig.streamer.state(cell(0)), CellState::Active);
    assert_eq!(rig.district(10.0, 10.0), DOWNTOWN);
    // The polygon over both cells reads in the cell that is here, and not in the one that is
    // not.
    assert_eq!(rig.district(50.0, 30.0), PARK);
    assert_eq!(rig.district(80.0, 30.0), FALLBACK);
    assert_eq!(rig.lanes(10.0, 10.0), 32.0);
    assert_eq!(rig.lanes(80.0, 10.0), 0.0);

    rig.want(&[1], true);
    assert_eq!(rig.district(80.0, 30.0), PARK);
    assert_eq!(rig.district(80.0, 50.0), DOWNTOWN);
    assert_eq!(rig.lanes(80.0, 10.0), 32.0);

    rig.want(&[0], false);
    assert_eq!(rig.streamer.state(cell(0)), CellState::Unloaded);
    assert_eq!(rig.district(10.0, 10.0), FALLBACK);
    assert_eq!(rig.district(50.0, 30.0), FALLBACK);
    assert_eq!(rig.lanes(10.0, 10.0), 0.0);
    assert_eq!(rig.district(80.0, 30.0), PARK);

    rig.want(&[1], false);
    let map = rig.world.resource::<DistrictMap>().unwrap();
    assert_eq!(map.raster_count(), 0);
    assert_eq!(map.cell_polygons(cell(1)).count(), 0);
    assert_eq!(rig.lanes(80.0, 10.0), 0.0);
    assert_eq!(rig.activation.counters().unknown_kind_payloads, 0);
}

fn tables() -> PopulationTables {
    let profile = |name: &str, vehicles: f32| PopulationProfile {
        version: POPULATION_PROFILE_VERSION,
        name: name.into(),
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
        pedestrians: DensityCurve::flat(10.0),
        vehicles: DensityCurve::flat(vehicles),
        parked: DensityCurve::flat(0.0),
        parked_leave_per_h: 0.0,
        weather: Vec::new(),
        weekday: [1.0; 7],
    };
    PopulationTables::new(
        vec![profile("city", 20.0), profile("green", 0.0)],
        vec![
            DistrictRules::new(DOWNTOWN, "downtown", "city"),
            DistrictRules::new(PARK, "park", "green"),
            DistrictRules::new(MARKET, "market", "city"),
        ],
    )
    .unwrap()
}

#[test]
fn the_density_field_follows_streamed_cells() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Client);
    let tables = tables();
    let inputs = DensityInputs {
        hour: 12.0,
        weekday: 0,
        weather: WeatherKind::Clear,
        scale: 1.0,
    };
    let source = [DensitySource {
        pos: at(8.0, 8.0),
        radius_m: 4.0,
    }];
    let vehicles = |rig: &Rig| {
        let mut field = DensityField::new();
        let empty_map = DistrictMap::new(grid(), FALLBACK);
        let empty_capacity = CapacityMap::new(grid(), TileCapacity::default()).unwrap();
        let map = rig.world.resource::<DistrictMap>().unwrap_or(&empty_map);
        let capacity = rig
            .world
            .resource::<CapacityMap>()
            .unwrap_or(&empty_capacity);
        field.update(&source, &inputs, &tables, map, capacity);
        field.stats().vehicles
    };
    assert_eq!(vehicles(&rig), 0.0, "nothing streamed");
    rig.want(&[0], true);
    // One 16 m tile, downtown: 20 vehicles per km of lane times 32 m of lane.
    let streamed = vehicles(&rig);
    assert!((streamed - 0.64).abs() < 1e-5, "{streamed}");
    rig.want(&[0], false);
    assert_eq!(vehicles(&rig), 0.0, "the cell left");
}

#[test]
fn a_layer_repaints_a_cell_and_gives_the_base_back() {
    let mut payloads = base_world();
    // The mission makes cell 0 a market with no polygon over it and no traffic; night makes
    // it a park with half the traffic.
    let none: [DistrictPolygon; 0] = [];
    let market = DistrictCellData::cook(&grid(), cell(0), DistrictRaster::filled(MARKET), &none)
        .unwrap()
        .encode();
    payloads.push((cell(0), DISTRICT_KIND, Some(MISSION), market));
    payloads.push((
        cell(0),
        CAPACITY_KIND,
        Some(MISSION),
        capacity(cell(0), 100.0, 0.0),
    ));
    payloads.push((
        cell(0),
        DISTRICT_KIND,
        Some(NIGHT),
        districts(cell(0), PARK, PARK),
    ));
    payloads.push((
        cell(0),
        CAPACITY_KIND,
        Some(NIGHT),
        capacity(cell(0), 100.0, 16.0),
    ));

    for order in [[NIGHT, MISSION], [MISSION, NIGHT]] {
        let mut rig = Rig::new(&payloads, PartitionRole::Client);
        rig.want(&[0, 1], true);
        for layer in order {
            rig.layer(layer, true);
        }
        assert_eq!(rig.district(10.0, 10.0), MARKET, "{order:?}");
        assert_eq!(
            rig.district(50.0, 30.0),
            MARKET,
            "the mission has no polygon"
        );
        assert_eq!(rig.district(80.0, 30.0), PARK, "cell 1 keeps its own");
        assert_eq!(rig.lanes(10.0, 10.0), 0.0);
        rig.layer(MISSION, false);
        assert_eq!(rig.district(10.0, 10.0), PARK, "{order:?}");
        assert_eq!(rig.lanes(10.0, 10.0), 16.0);
        rig.layer(NIGHT, false);
        assert_eq!(rig.district(10.0, 10.0), DOWNTOWN, "{order:?}");
        assert_eq!(rig.district(50.0, 30.0), PARK);
        assert_eq!(rig.lanes(10.0, 10.0), 32.0);
        assert_eq!(rig.streamer.counters().deactivated, 0);
    }

    // With the layer on before the cell loads, and the cell leaving with the layer on.
    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.want(&[0], true);
    assert_eq!(rig.district(10.0, 10.0), MARKET);
    rig.want(&[0], false);
    assert_eq!(rig.district(10.0, 10.0), FALLBACK);
    assert_eq!(rig.lanes(10.0, 10.0), 0.0);
    assert_eq!(
        rig.world.resource::<DistrictMap>().unwrap().raster_count(),
        0
    );
}

#[test]
fn a_bad_payload_fails_its_cell_and_leaves_nothing() {
    let good = districts(cell(0), DOWNTOWN, PARK);
    let mut damaged = good.clone();
    damaged[0] = b'X';
    let mut newer = capacity(cell(3), 1.0, 1.0);
    newer[4] = 9;
    // More sidewalk than a tile has ground, written past the cook's cap.
    let mut crowded = capacity(cell(4), 1.0, 1.0);
    crowded[16..20].copy_from_slice(&1.0e6f32.to_le_bytes());
    let cases: Vec<(CellId, &'static str, Vec<u8>, &str)> = vec![
        (cell(0), DISTRICT_KIND, damaged, "wrong magic"),
        (cell(1), DISTRICT_KIND, good.clone(), "another cell"),
        (cell(2), DISTRICT_KIND, good[..40].to_vec(), "ends early"),
        (cell(3), CAPACITY_KIND, newer, "version 9"),
        (cell(4), CAPACITY_KIND, crowded, "sidewalk must be"),
    ];
    let payloads: Vec<Payload> = cases
        .iter()
        .map(|(c, kind, bytes, _)| (*c, *kind, None, bytes.clone()))
        .collect();
    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    rig.want(&[0, 1, 2, 3, 4], true);
    for (c, _, _, why) in &cases {
        assert_eq!(rig.streamer.state(*c), CellState::Unloaded, "{c}");
        let failure = rig.streamer.failure(*c).unwrap_or_default();
        assert!(failure.contains(why), "{c}: {failure}");
    }
    assert!(rig
        .world
        .resource::<DistrictMap>()
        .is_none_or(|map| map.raster_count() == 0));
}

#[test]
fn a_server_loads_population_payloads() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Server);
    rig.want(&[0], true);
    assert_eq!(rig.streamer.state(cell(0)), CellState::Active);
    assert_eq!(rig.district(10.0, 10.0), DOWNTOWN);
    assert_eq!(rig.lanes(10.0, 10.0), 32.0);
    assert_eq!(rig.activation.counters().client_only_payloads, 0);
}
