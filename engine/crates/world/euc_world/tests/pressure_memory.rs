//! WPART-30: with `PressureInput::Memory` (the default) the partition reads the process's
//! memory. Its own binary, since budgets are process-wide.

use std::collections::BTreeSet;

use euc_asset_db::AssetId;
use euc_ecs::{Component, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_memory::{MemTag, MemoryBudget, MemorySystem, PressureLevel};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellState, GridDesc, PartitionRole, PartitionSettings,
    PayloadRecord, PlannerSource, PressureInput, ScriptedIo, SourcePriority, WorldManifest,
    WorldPartition, ENTITIES_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
}

impl Component for Prop {}

const LOAD_R: f64 = 200.0;

fn town(half_cells: u32) -> (WorldManifest, ScriptedIo) {
    let grid = GridDesc::default();
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(5);
    let centre = grid.cells_per_side(0) / 2;
    for y in centre - half_cells..centre + half_cells {
        for x in centre - half_cells..centre + half_cells {
            let cell = CellId::new(0, x, y, 0).unwrap();
            let asset = AssetId((u128::from(cell.to_bits()) << 1) | 1);
            let mut payload = EntityPayloadBuilder::new();
            let guid = (u64::from(y) << 40) | (u64::from(x) << 20) | 1;
            payload.add_value(guid, Prop::type_info().path, &Prop { serial: 1 }.to_value());
            let bytes = payload.finish().unwrap();
            builder.add_payload(
                cell,
                PayloadRecord {
                    kind: payload_kind_hash(ENTITIES_KIND),
                    layer: None,
                    asset,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(asset, 0, bytes);
        }
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

#[test]
fn a_world_budget_the_cells_reach_sheds_the_margin_and_the_charge_falls() {
    let mut settings = PartitionSettings::defaults(PartitionRole::Client);
    settings.planner.load_radius_m = [-1.0; 16];
    settings.planner.load_radius_m[0] = LOAD_R as f32;
    settings.planner.keep_margin = 0.5;
    settings.planner.lookahead_s = 0.0;
    settings.hlod.radius_m = [-1.0; 16];
    let (manifest, mut io) = town(8);
    let mut partition = WorldPartition::with_settings(manifest, &settings).unwrap();
    assert_eq!(partition.pressure_input(), PressureInput::Memory);
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Prop>();
    let mut tick = 0;
    let mut run = |partition: &mut WorldPartition, x: f64, ticks: u32| {
        for _ in 0..ticks {
            tick += 1;
            io.set_tick(tick);
            let source =
                PlannerSource::new(WorldPos(DVec3::new(x, 0.0, 64.0)), SourcePriority::Player);
            partition.update_with_sources(tick, &[source], &mut world, &mut io);
        }
        partition.stats()
    };
    run(&mut partition, 64.0, 20);
    let settled = run(&mut partition, 134.0, 20);
    assert_eq!(settled.pressure, PressureLevel::Ok);
    let charged = MemorySystem::reserved_bytes(MemTag::World);
    assert_eq!(charged, settled.cell_arena_committed_bytes);
    let active_before: BTreeSet<CellId> = partition.cells_in_state(CellState::Active).collect();

    // The world's budget is now exactly what its cells hold: the tag reads Hard.
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::World,
        soft_bytes: 0,
        hard_bytes: charged,
    }]);
    let shed = run(&mut partition, 134.0, 1);
    assert_eq!(shed.pressure, PressureLevel::Hard);
    let after = run(&mut partition, 134.0, 10);
    assert!(after.cells_shed_on_pressure > 0);
    let active_after: BTreeSet<CellId> = partition.cells_in_state(CellState::Active).collect();
    assert!(active_after.is_subset(&active_before));
    assert_eq!(
        active_before.len() - active_after.len(),
        after.cells_shed_on_pressure as usize
    );
    // The arenas of the cells let go went back to the tag, and the level fell with them.
    assert!(MemorySystem::reserved_bytes(MemTag::World) < charged);
    assert_eq!(after.pressure, PressureLevel::Ok);

    // A host that fixes the level is not moved by memory.
    partition.set_pressure_input(PressureInput::Fixed(PressureLevel::Ok));
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::World,
        soft_bytes: 0,
        hard_bytes: 1,
    }]);
    assert!(MemorySystem::pressure() >= PressureLevel::Hard);
    let fixed = run(&mut partition, 134.0, 3);
    assert_eq!(fixed.pressure, PressureLevel::Ok);
    MemorySystem::init(Vec::new());
}
