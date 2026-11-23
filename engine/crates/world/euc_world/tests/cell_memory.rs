//! WPART-22: the cell arenas are charged to `MemTag::World` while their cells live and give it
//! all back when they go. The charge is process-wide, so this test has its own binary.

use euc_asset_db::AssetId;
use euc_ecs::{Component, World, WorldDesc};
use euc_memory::{CellArenaConfig, MemTag, MemorySystem};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, GridDesc, PartitionRole,
    PayloadRecord, ScriptedIo, StreamConfig, WorldManifest, ENTITIES_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
}

impl Component for Prop {}

#[test]
fn the_world_tag_is_charged_while_cells_live_and_given_back_when_they_go() {
    let cells: Vec<CellId> = (0..6)
        .map(|x| CellId::new(0, 100 + x, 7, 0).unwrap())
        .collect();
    let mut builder = ManifestBuilder::new(GridDesc::default());
    let mut io = ScriptedIo::new(1);
    for (i, c) in cells.iter().enumerate() {
        let mut payload = EntityPayloadBuilder::new();
        for n in 0..2_000u64 {
            payload.add_value(
                ((i as u64 + 1) << 32) | (n + 1),
                Prop::type_info().path,
                &Prop { serial: n as i32 }.to_value(),
            );
        }
        let bytes = payload.finish().unwrap();
        let asset = AssetId(u128::from(c.to_bits()) << 1 | 1);
        builder.add_payload(
            *c,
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
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    let mut streamer = CellStreamer::new(
        manifest,
        StreamConfig {
            activate_slice_entities: 4_000,
            ..StreamConfig::default()
        },
    );
    let mut activation = Activation::new(PartitionRole::Client).with_cell_arenas(CellArenaConfig {
        commit_step_bytes: 0,
        ..CellArenaConfig::default()
    });
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Prop>();
    let before = MemorySystem::reserved_bytes(MemTag::World);
    for c in &cells {
        streamer.set_wanted(*c, true, None);
    }
    let mut tick = 0;
    let mut step = |streamer: &mut CellStreamer, activation: &mut Activation, ticks: u32| {
        for _ in 0..ticks {
            tick += 1;
            io.set_tick(tick);
            let mut activator = activation.with_world(&mut world);
            streamer.update(tick, &mut io, &mut activator);
        }
    };
    step(&mut streamer, &mut activation, 20);
    assert!(cells
        .iter()
        .all(|c| streamer.state(*c) == CellState::Active));
    let committed = activation.cell_arenas().committed_bytes();
    // 2,000 entity offsets in each of six cells.
    assert!(committed >= 6 * 2_000 * 4, "{committed}");
    assert_eq!(
        MemorySystem::reserved_bytes(MemTag::World),
        before + committed,
        "every committed byte is charged to the tag"
    );
    for c in &cells {
        streamer.set_wanted(*c, false, None);
    }
    step(&mut streamer, &mut activation, 30);
    assert!(activation.cell_arenas().is_empty());
    assert_eq!(MemorySystem::reserved_bytes(MemTag::World), before);
}
