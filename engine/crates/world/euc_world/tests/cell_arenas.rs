//! WPART-22: each live cell's staged data is in an arena of its own, opened as the cell starts
//! activating and released in one call when it is undone or unloaded.

use euc_asset_db::AssetId;
use euc_ecs::{Component, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_memory::{CellArenaConfig, CellMemory, MemTag};
use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, DataLayerId, GridDesc,
    LayerState, ManifestLayer, PartitionRole, PartitionSettings, PayloadRecord, PlannerSource,
    ScriptedIo, SourcePriority, StreamConfig, WorldError, WorldManifest, WorldPartition,
    CELL_ARENA_COMMIT_SETTING, CELL_ARENA_RESERVE_SETTING, ENTITIES_KIND,
    WEB_CELL_ARENA_RESERVE_SETTING,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
}

impl Component for Prop {}

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Unregistered {
    value: i32,
}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);
const NIGHT: DataLayerId = DataLayerId(1);

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).unwrap()
}

fn guid(c: CellId, layer: u32, index: u32) -> u64 {
    (u64::from(c.y()) << 40)
        | (u64::from(c.x()) << 24)
        | (u64::from(layer) << 20)
        | u64::from(index + 1)
}

fn props(c: CellId, layer: u32, count: u32, stranger_at: Option<u32>) -> Vec<u8> {
    let mut builder = EntityPayloadBuilder::new();
    for i in 0..count {
        let g = guid(c, layer, i);
        builder.add_value(
            g,
            Prop::type_info().path,
            &Prop { serial: i as i32 }.to_value(),
        );
        if stranger_at == Some(i) {
            builder.add_value(
                g,
                Unregistered::type_info().path,
                &Unregistered { value: 1 }.to_value(),
            );
        }
    }
    builder.finish().unwrap()
}

type Payload = (CellId, Option<DataLayerId>, Vec<u8>);

fn asset(c: CellId, layer: Option<DataLayerId>) -> AssetId {
    let layer = layer.map_or(0, |l| u128::from(l.0) + 1);
    AssetId((layer << 70) | (u128::from(c.to_bits()) << 1) | 1)
}

fn world_of(payloads: &[Payload]) -> (WorldManifest, ScriptedIo) {
    let mut builder = ManifestBuilder::new(GridDesc::default());
    builder.add_layer(ManifestLayer {
        id: NIGHT,
        kind: euc_world::DataLayerKind::Base,
        priority: 0,
        replicated: false,
    });
    let mut io = ScriptedIo::new(2);
    for (c, layer, bytes) in payloads {
        let id = asset(*c, *layer);
        builder.add_payload(
            *c,
            PayloadRecord {
                kind: ENTITIES,
                layer: *layer,
                asset: id,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        io.insert(id, 0, bytes.clone());
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[Payload], slice: u32, arenas: CellArenaConfig) -> Self {
        let (manifest, io) = world_of(payloads);
        let mut world = World::new(WorldDesc::default());
        world.register_reflect::<Prop>();
        Self {
            streamer: CellStreamer::new(
                manifest,
                StreamConfig {
                    activate_slice_entities: slice,
                    ..StreamConfig::default()
                },
            ),
            io,
            activation: Activation::new(PartitionRole::Client).with_cell_arenas(arenas),
            world,
            tick: 0,
        }
    }

    fn step(&mut self) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        let mut activator = self.activation.with_world(&mut self.world);
        self.streamer
            .update(self.tick, &mut self.io, &mut activator);
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn rows(&self) -> Vec<CellMemory> {
        let mut out = Vec::new();
        self.activation.cell_memory(&mut out);
        out
    }

    fn used(&self, c: CellId) -> Option<usize> {
        self.activation
            .cell_arenas()
            .get(c.to_bits())
            .map(|arena| arena.used_bytes())
    }
}

#[test]
fn a_cells_arena_opens_as_it_activates_and_is_released_when_it_unloads() {
    let (a, b) = (cell(10, 10), cell(11, 10));
    let mut rig = Rig::new(
        &[
            (a, None, props(a, 0, 300, None)),
            (b, None, props(b, 0, 40, None)),
        ],
        10,
        CellArenaConfig::default(),
    );
    assert!(rig.activation.cell_arenas().is_empty());
    rig.streamer.set_wanted(a, true, None);
    rig.streamer.set_wanted(b, true, None);
    let mut seen_activating = false;
    for _ in 0..100 {
        rig.step();
        // Once it has started activating, the cell's layouts are staged in its arena: 300
        // entity offsets at least.
        if let (CellState::Activating, Some(used)) = (rig.streamer.state(a), rig.used(a)) {
            seen_activating = true;
            assert!(used >= 300 * 4, "{used}");
        }
        if rig.streamer.state(a) == CellState::Active && rig.streamer.state(b) == CellState::Active
        {
            break;
        }
    }
    assert!(seen_activating);
    assert_eq!(rig.world.alive_count(), 340);
    // Memory by cell: a row per live cell, ascending, under the world tag.
    let rows = rig.rows();
    assert_eq!(
        rows.iter().map(|r| r.cell).collect::<Vec<_>>(),
        vec![a.to_bits(), b.to_bits()]
    );
    assert!(rows.iter().all(|r| r.tag == MemTag::World));
    assert!(rows
        .iter()
        .all(|r| r.committed_bytes >= r.used_bytes && r.used_bytes > 0));
    assert!(rows[0].used_bytes > rows[1].used_bytes);
    // The reserve the build gives a cell: 64 MiB natively, the web cap in a browser build
    // (WPART-38: this file also runs under `--cfg euc_web_memory`).
    assert_eq!(
        rows[0].reserved_bytes,
        euc_memory::cell_arena_reserve(&CellArenaConfig::default()) as u64
    );

    rig.streamer.set_wanted(a, false, None);
    rig.run(60);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    assert_eq!(rig.used(a), None, "released when the cell went");
    assert!(rig.used(b).is_some());
    rig.streamer.set_wanted(b, false, None);
    rig.run(20);
    assert!(rig.activation.cell_arenas().is_empty());
    assert_eq!(rig.world.alive_count(), 0);
}

#[test]
fn a_failed_cell_releases_its_arena() {
    let a = cell(3, 3);
    // Entity 20 has a component the world does not know: the cell fails part way and undoes.
    let mut rig = Rig::new(
        &[(a, None, props(a, 0, 50, Some(20)))],
        5,
        CellArenaConfig::default(),
    );
    rig.streamer.set_wanted(a, true, None);
    let mut opened = false;
    for _ in 0..80 {
        rig.step();
        opened |= rig.used(a).is_some();
        if rig.streamer.failure(a).is_some() && rig.streamer.state(a) == CellState::Unloaded {
            break;
        }
    }
    assert!(opened);
    assert!(rig.streamer.failure(a).is_some());
    assert_eq!(rig.world.alive_count(), 0);
    assert!(rig.activation.cell_arenas().is_empty());
}

#[test]
fn a_layer_toggled_on_and_off_does_not_grow_the_cells_arena() {
    let c = cell(4, 9);
    let mut rig = Rig::new(
        &[
            (c, None, props(c, 0, 12, None)),
            (c, Some(NIGHT), props(c, 1, 30, None)),
        ],
        1_000,
        CellArenaConfig::default(),
    );
    rig.streamer.set_wanted(c, true, None);
    rig.run(10);
    assert_eq!(rig.streamer.state(c), CellState::Active);
    let staged = rig.used(c).unwrap();
    for _ in 0..5 {
        rig.streamer.set_layer_state(NIGHT, LayerState::Active);
        rig.run(10);
        assert_eq!(rig.activation.layer_entities(c, NIGHT).len(), 30);
        rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
        rig.run(10);
        assert!(rig.activation.layer_entities(c, NIGHT).is_empty());
    }
    assert_eq!(
        rig.used(c),
        Some(staged),
        "a later layer stages on the heap"
    );
}

#[test]
fn an_arena_too_small_for_a_cell_fails_it_with_nothing_spawned() {
    let a = cell(6, 6);
    let mut rig = Rig::new(
        &[(a, None, props(a, 0, 5_000, None))],
        100,
        CellArenaConfig {
            tag: MemTag::World,
            reserve_bytes: 8 << 10,
            commit_step_bytes: 0,
            ..CellArenaConfig::default()
        },
    );
    rig.streamer.set_wanted(a, true, None);
    rig.run(10);
    let why = rig.streamer.failure(a).expect("the cell failed");
    assert!(why.contains("arena"), "{why}");
    assert_eq!(rig.world.alive_count(), 0);
    assert!(rig.activation.cell_arenas().is_empty());
    // A small cell fits the same arena.
    let b = cell(7, 6);
    let mut small = Rig::new(
        &[(b, None, props(b, 0, 20, None))],
        100,
        CellArenaConfig {
            tag: MemTag::World,
            reserve_bytes: 8 << 10,
            commit_step_bytes: 0,
            ..CellArenaConfig::default()
        },
    );
    small.streamer.set_wanted(b, true, None);
    small.run(10);
    assert_eq!(small.streamer.state(b), CellState::Active);
}

/// WPART-34: in a browser build (wasm32, or `--cfg euc_web_memory` on any host) a cell's arena
/// reserves `mem.web_cell_arena_reserve_mb`, however large `mem.cell_arena_reserve_mb` is, and
/// a cell that needs more fails its allocation; a native build reserves the full amount.
#[test]
fn a_web_cell_arena_reserves_the_web_cap() {
    let a = cell(8, 6);
    let config = CellArenaConfig {
        tag: MemTag::World,
        reserve_bytes: 64 << 20,
        commit_step_bytes: 0,
        web_reserve_bytes: 8 << 10,
    };
    let mut rig = Rig::new(&[(a, None, props(a, 0, 5_000, None))], 100, config);
    rig.streamer.set_wanted(a, true, None);
    rig.run(400);
    if euc_memory::WEB_CELL_ARENAS {
        let why = rig
            .streamer
            .failure(a)
            .expect("the cell failed at the web cap");
        assert!(why.contains("arena"), "{why}");
        assert_eq!(rig.world.alive_count(), 0);
    } else {
        assert_eq!(rig.streamer.state(a), CellState::Active);
        let mut rows = Vec::new();
        rig.activation.cell_memory(&mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].reserved_bytes, 64 << 20, "the full native reserve");
    }
    assert_eq!(
        euc_memory::cell_arena_reserve(&config),
        if euc_memory::WEB_CELL_ARENAS {
            8 << 10
        } else {
            64 << 20
        }
    );
    // A small cell fits the capped arena, which reserves the cap.
    let b = cell(9, 6);
    let mut small = Rig::new(&[(b, None, props(b, 0, 20, None))], 100, config);
    small.streamer.set_wanted(b, true, None);
    small.run(10);
    assert_eq!(small.streamer.state(b), CellState::Active);
    let mut rows = Vec::new();
    small.activation.cell_memory(&mut rows);
    let expected: u64 = if euc_memory::WEB_CELL_ARENAS {
        8 << 10
    } else {
        64 << 20
    };
    assert_eq!(rows[0].reserved_bytes, expected);
}

#[test]
fn memorys_settings_reach_the_partitions_arenas() {
    let world_ron =
        include_str!("../../../../../docs/game-engine/modules/world/world-partition.settings.ron");
    let memory_ron =
        include_str!("../../../../../docs/game-engine/modules/core/memory.settings.ron");
    let catalogue = Catalogue::new(vec![
        ModuleSettings::from_ron(world_ron).unwrap(),
        ModuleSettings::from_ron(memory_ron).unwrap(),
    ]);
    // The files' defaults are the code's.
    let defaults = catalogue.resolve(&Values::new(), None);
    let settings = PartitionSettings::from_settings(&defaults, PartitionRole::Client, 60).unwrap();
    assert_eq!(settings.cell_arenas, CellArenaConfig::default());
    let mut values = Values::new();
    values.set(CELL_ARENA_RESERVE_SETTING, SettingValue::Int(2));
    values.set(CELL_ARENA_COMMIT_SETTING, SettingValue::Int(0));
    values.set(WEB_CELL_ARENA_RESERVE_SETTING, SettingValue::Int(3));
    let resolved = catalogue.resolve(&values, None);
    let settings = PartitionSettings::from_settings(&resolved, PartitionRole::Client, 60).unwrap();
    assert_eq!(
        settings.cell_arenas,
        CellArenaConfig {
            tag: MemTag::World,
            reserve_bytes: 2 << 20,
            commit_step_bytes: 0,
            web_reserve_bytes: 3 << 20,
        }
    );
    // A value out of range names its key.
    let mut bad = Values::new();
    bad.set(CELL_ARENA_RESERVE_SETTING, SettingValue::Int(0));
    match PartitionSettings::from_settings(
        &catalogue.resolve(&bad, None),
        PartitionRole::Client,
        60,
    ) {
        Err(WorldError::BadSetting { key, .. }) => assert_eq!(key, CELL_ARENA_RESERVE_SETTING),
        // The catalogue may refuse the value itself and keep the default.
        Ok(settings) => assert_eq!(settings.cell_arenas, CellArenaConfig::default()),
        Err(other) => panic!("{other}"),
    }

    // The partition takes them, and its stats and rows agree.
    let c = cell(512, 512);
    let (manifest, mut io) = world_of(&[(c, None, props(c, 0, 25, None))]);
    let mut config = PartitionSettings::defaults(PartitionRole::Client);
    config.cell_arenas.reserve_bytes = 2 << 20;
    config.planner.load_radius_m = [-1.0; 16];
    config.planner.load_radius_m[0] = 50.0;
    let mut partition = WorldPartition::with_settings(manifest, &config).unwrap();
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Prop>();
    let here = PlannerSource::new(
        WorldPos(DVec3::new(30.0, 0.0, 30.0)),
        SourcePriority::Player,
    );
    for tick in 1..=10 {
        io.set_tick(tick);
        partition.update_with_sources(tick, std::slice::from_ref(&here), &mut world, &mut io);
    }
    let stats = partition.stats();
    assert_eq!(stats.cell_arenas, 1);
    let mut rows = Vec::new();
    partition.cell_memory(&mut rows);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reserved_bytes, 2 << 20);
    assert_eq!(stats.cell_arena_used_bytes, rows[0].used_bytes);
    assert_eq!(stats.cell_arena_committed_bytes, rows[0].committed_bytes);
}
