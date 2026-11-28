//! WPART-06's gates: entity payloads become entities a slice at a time, payload kinds get
//! their callbacks in order, and nothing is spawned twice or left behind.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, EntityGuid, World, WorldDesc};
use euc_math::{DAabb, DVec3, Rng, StreamId, WorldPos};
use euc_reflect::{FromReflect, Reflect};
use euc_world::{
    payload_kind_hash, Activation, CellActivated, CellDeactivated, CellId, CellPayloadKind,
    CellState, CellStreamer, DataLayerId, EntityPayload, GridDesc, PartitionRole, PayloadRecord,
    PlannerConfig, ScriptedIo, SourcePriority, StreamConfig, StreamingSource, WorldError,
    WorldManifest, WorldPartition, ENTITIES_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, EntityPayloadError, ManifestBuilder};

/// A reflected component for the tests: a prop with a number and a height.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
    height_m: f32,
}

impl Component for Prop {}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Label {
    text: String,
}

impl Component for Label {}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);
const TERRAIN: u64 = payload_kind_hash("terrain");
const DECALS: u64 = payload_kind_hash("decals");

fn prop_path() -> &'static str {
    Prop::type_info().path
}

fn label_path() -> &'static str {
    Label::type_info().path
}

fn new_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Prop>();
    world.register_reflect::<Label>();
    world
}

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).unwrap()
}

/// Guids of a cell's entities: unique across cells.
fn guid(c: CellId, index: u32) -> u64 {
    (u64::from(c.y()) << 40) | (u64::from(c.x()) << 20) | u64::from(index + 1)
}

/// An entity payload of `count` props for `c`; every third one also has a label.
fn props(c: CellId, count: u32) -> Vec<u8> {
    let mut builder = EntityPayloadBuilder::new();
    for i in 0..count {
        let prop = Prop {
            serial: i as i32,
            height_m: i as f32 * 0.5,
        };
        builder.add_value(guid(c, i), prop_path(), &prop.to_value());
        if i % 3 == 0 {
            let label = Label {
                text: format!("{c} #{i}"),
            };
            builder.add_value(guid(c, i), label_path(), &label.to_value());
        }
    }
    builder.finish().unwrap()
}

fn asset(c: CellId, kind: u64) -> AssetId {
    AssetId((u128::from(kind) << 65) | (u128::from(c.to_bits()) << 1) | 1)
}

/// Builds a manifest and a scripted IO from `(cell, kind, layer, bytes)` payloads.
fn world_of(
    payloads: &[(CellId, u64, Option<DataLayerId>, Vec<u8>)],
) -> (WorldManifest, ScriptedIo) {
    let mut builder = ManifestBuilder::new(GridDesc::default());
    let mut io = ScriptedIo::new(3);
    for (c, kind, layer, bytes) in payloads {
        let id = asset(*c, *kind);
        builder.add_payload(
            *c,
            PayloadRecord {
                kind: *kind,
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
    fn new(payloads: &[(CellId, u64, Option<DataLayerId>, Vec<u8>)], slice: u32) -> Self {
        let (manifest, io) = world_of(payloads);
        Self {
            streamer: CellStreamer::new(
                manifest,
                StreamConfig {
                    activate_slice_entities: slice,
                    ..StreamConfig::default()
                },
            ),
            io,
            activation: Activation::new(PartitionRole::Client),
            world: new_world(),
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
}

// ---------- The entity payload ----------

#[test]
fn an_entity_payload_reads_back_what_was_written() {
    let c = cell(5, 6);
    let bytes = props(c, 7);
    let payload = EntityPayload::parse(&bytes).unwrap();
    assert_eq!(payload.len(), 7);
    assert!(!payload.is_empty());
    let mut types = vec![prop_path(), label_path()];
    types.sort_unstable();
    assert_eq!(payload.types().collect::<Vec<_>>(), types);
    for i in 0..7usize {
        assert_eq!(payload.guid(i), Some(guid(c, i as u32)));
        let components: Vec<_> = payload.components(i).collect();
        assert_eq!(components.len(), if i % 3 == 0 { 2 } else { 1 });
        // Components come in type-path order.
        let paths: Vec<&str> = components.iter().map(|c| c.type_path).collect();
        let mut sorted = paths.clone();
        sorted.sort_unstable();
        assert_eq!(paths, sorted);
        let prop = components
            .iter()
            .find(|c| c.type_path == prop_path())
            .unwrap();
        let value = euc_reflect::from_binary(prop.value).unwrap();
        assert_eq!(
            Prop::from_value(&value).unwrap(),
            Prop {
                serial: i as i32,
                height_m: i as f32 * 0.5
            }
        );
    }
    assert_eq!(payload.guid(7), None);
    assert_eq!(payload.components(7).count(), 0);
    // An empty payload is the header alone.
    let empty = EntityPayloadBuilder::new().finish().unwrap();
    assert_eq!(empty.len(), 16);
    assert!(EntityPayload::parse(&empty).unwrap().is_empty());
}

#[test]
fn the_payload_bytes_do_not_depend_on_the_order_of_the_cook() {
    let mut forward = EntityPayloadBuilder::new();
    let mut backward = EntityPayloadBuilder::new();
    let items: Vec<(u64, &str, Vec<u8>)> = (1..40u64)
        .flat_map(|g| {
            [
                (g * 7, "b.Second", vec![g as u8; (g % 5) as usize]),
                (g * 7, "a.First", vec![1, g as u8]),
            ]
        })
        .collect();
    for (g, path, value) in &items {
        forward.add_component(*g, path, value);
    }
    for (g, path, value) in items.iter().rev() {
        backward.add_component(*g, path, value);
        // The same component again changes nothing.
        backward.add_component(*g, path, value);
    }
    forward.add_entity(3);
    backward.add_entity(3);
    assert_eq!(forward.len(), 40);
    assert_eq!(forward.finish().unwrap(), backward.finish().unwrap());
}

#[test]
fn bad_entity_content_is_refused() {
    let mut zero = EntityPayloadBuilder::new();
    zero.add_entity(0);
    assert_eq!(zero.finish(), Err(EntityPayloadError::ZeroGuid));
    let mut unnamed = EntityPayloadBuilder::new();
    unnamed.add_component(9, "", &[1]);
    assert_eq!(unnamed.finish(), Err(EntityPayloadError::EmptyTypePath(9)));
    let mut clash = EntityPayloadBuilder::new();
    clash.add_component(9, "a.T", &[1]);
    clash.add_component(4, "a.T", &[1]);
    clash.add_component(9, "a.T", &[2]);
    clash.add_component(4, "a.T", &[3]);
    assert_eq!(
        clash.finish(),
        Err(EntityPayloadError::ComponentConflict {
            guid: 4,
            type_path: "a.T".to_string()
        })
    );
}

#[test]
fn a_damaged_entity_payload_never_panics_the_reader() {
    let good = props(cell(1, 1), 12);
    for len in 0..good.len() {
        assert!(EntityPayload::parse(&good[..len]).is_err(), "length {len}");
    }
    let mut longer = good.clone();
    longer.push(0);
    assert!(EntityPayload::parse(&longer).is_err());
    let mut rng = Rng::stream(0xAC71, StreamId(1));
    let mut refused = 0;
    for case in 0..30_000u32 {
        let mut bytes = good.clone();
        if case % 3 == 0 {
            bytes = (0..rng.range_u32(0..200))
                .map(|_| rng.next_u32() as u8)
                .collect();
            let keep = bytes.len().min(rng.range_u32(0..17) as usize);
            bytes[..keep].copy_from_slice(&good[..keep]);
        } else {
            for _ in 0..rng.range_u32(1..6) {
                let at = rng.range_u32(0..bytes.len() as u32) as usize;
                bytes[at] = rng.next_u32() as u8;
            }
        }
        match EntityPayload::parse(&bytes) {
            Ok(payload) => {
                for i in 0..payload.len() {
                    let _ = payload.guid(i);
                    for component in payload.components(i) {
                        // A changed value may not decode; it must not panic.
                        let _ = euc_reflect::from_binary(component.value);
                    }
                }
            }
            Err(why) => {
                assert!(!why.is_empty());
                refused += 1;
            }
        }
    }
    assert!(refused > 10_000, "{refused}");
}

// ---------- Activation ----------

fn prop_of(world: &World, entity: Entity) -> Prop {
    *world.get::<Prop>(entity).unwrap()
}

#[test]
fn a_cells_entities_are_spawned_with_their_guids_and_components() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, ENTITIES, None, props(a, 7))], 2_000);
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    assert_eq!(rig.streamer.state(a), CellState::Active);
    assert_eq!(rig.world.alive_count(), 7);
    assert_eq!(rig.activation.entities(a).len(), 7);
    assert_eq!(rig.activation.live_entities(), 7);
    for i in 0..7u32 {
        let entity = rig.world.guid_entity(EntityGuid(guid(a, i))).unwrap();
        assert!(rig.activation.entities(a).contains(&entity));
        assert_eq!(
            prop_of(&rig.world, entity),
            Prop {
                serial: i as i32,
                height_m: i as f32 * 0.5
            }
        );
        let label = rig.world.get::<Label>(entity);
        assert_eq!(label.is_some(), i % 3 == 0);
        if let Some(label) = label {
            assert_eq!(label.text, format!("{a} #{i}"));
        }
    }
    // Events are read the run after they are sent.
    rig.world.run_schedule();
    assert_eq!(
        rig.world.read_events::<CellActivated>(),
        [CellActivated { cell: a }]
    );
    assert_eq!(rig.activation.counters().entities_spawned, 7);

    rig.streamer.set_wanted(a, false, None);
    rig.run(4);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    assert_eq!(rig.world.alive_count(), 0);
    assert_eq!(rig.activation.live_entities(), 0);
    assert!(rig.world.guid_entity(EntityGuid(guid(a, 0))).is_none());
    // Events are read the run after they are sent.
    rig.world.run_schedule();
    assert_eq!(
        rig.world.read_events::<CellDeactivated>(),
        [CellDeactivated { cell: a }]
    );
    assert_eq!(rig.activation.counters().entities_despawned, 7);
}

#[test]
fn spawning_and_despawning_never_exceed_the_slice_in_a_tick() {
    let a = cell(10, 10);
    let b = cell(11, 10);
    let mut rig = Rig::new(
        &[
            (a, ENTITIES, None, props(a, 250)),
            (b, ENTITIES, None, props(b, 130)),
        ],
        100,
    );
    rig.streamer.set_wanted(a, true, None);
    rig.streamer.set_wanted(b, true, None);
    let mut counts = Vec::new();
    for _ in 0..12 {
        let before = rig.world.alive_count();
        rig.step();
        counts.push(rig.world.alive_count() - before);
    }
    assert!(counts.iter().all(|c| *c <= 100), "{counts:?}");
    assert_eq!(counts.iter().sum::<usize>(), 380);
    // Four ticks of spawning for 380 entities at 100 a tick.
    assert_eq!(counts.iter().filter(|c| **c > 0).count(), 4);
    assert_eq!(rig.streamer.state(a), CellState::Active);
    assert_eq!(rig.streamer.state(b), CellState::Active);
    // The event is sent when the cell's last entity is in, not before.
    // Events are read the run after they are sent.
    rig.world.run_schedule();
    assert_eq!(rig.world.read_events::<CellActivated>().len(), 2);

    rig.streamer.set_wanted(a, false, None);
    rig.streamer.set_wanted(b, false, None);
    let mut drops = Vec::new();
    for _ in 0..12 {
        let before = rig.world.alive_count();
        rig.step();
        drops.push(before - rig.world.alive_count());
    }
    assert!(drops.iter().all(|c| *c <= 100), "{drops:?}");
    assert_eq!(rig.world.alive_count(), 0);
}

/// WPART-24: a cell spawned over many ticks has each entity payload parsed once, not once a
/// tick.
#[test]
fn each_entity_payload_is_parsed_once_however_many_ticks_it_spawns_over() {
    let a = cell(10, 10);
    let b = cell(11, 10);
    let mut rig = Rig::new(
        &[
            (a, ENTITIES, None, props(a, 250)),
            (b, ENTITIES, None, props(b, 130)),
        ],
        10,
    );
    rig.streamer.set_wanted(a, true, None);
    rig.streamer.set_wanted(b, true, None);
    let mut ticks = 0;
    while rig.streamer.state(a) != CellState::Active || rig.streamer.state(b) != CellState::Active {
        rig.step();
        ticks += 1;
        assert!(ticks < 200);
    }
    assert!(ticks >= 38, "380 entities at 10 a tick took {ticks} ticks");
    assert_eq!(rig.world.alive_count(), 380);
    assert_eq!(rig.activation.counters().payloads_parsed, 2);
    // Once more when the cell comes back: a new activation.
    rig.streamer.set_wanted(a, false, None);
    rig.run(60);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    rig.streamer.set_wanted(a, true, None);
    rig.run(60);
    assert_eq!(rig.streamer.state(a), CellState::Active);
    assert_eq!(rig.activation.counters().payloads_parsed, 3);
}

#[test]
fn an_entity_whose_guid_is_already_live_is_not_spawned_again() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, ENTITIES, None, props(a, 5))], 2_000);
    // Entity 2 of the cell is already in the world: carried out of the cell earlier, changed
    // since, and not the cell's to remove.
    let carried = rig.world.spawn();
    rig.world
        .assign_guid(carried, EntityGuid(guid(a, 2)))
        .unwrap();
    let changed = Prop {
        serial: 999,
        height_m: -1.0,
    };
    rig.world.insert(carried, changed).unwrap();
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    assert_eq!(rig.streamer.state(a), CellState::Active);
    assert_eq!(rig.world.alive_count(), 5);
    assert_eq!(rig.activation.entities(a).len(), 4);
    assert_eq!(rig.activation.counters().guids_already_live, 1);
    assert_eq!(prop_of(&rig.world, carried), changed);
    rig.streamer.set_wanted(a, false, None);
    rig.run(4);
    // The cell takes away what it spawned and leaves the carried entity alone.
    assert_eq!(rig.world.alive_count(), 1);
    assert!(rig.world.is_alive(carried));
}

#[test]
fn an_entity_despawned_by_the_game_is_not_missed_at_deactivation() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, ENTITIES, None, props(a, 6))], 2_000);
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    let gone = rig.world.guid_entity(EntityGuid(guid(a, 1))).unwrap();
    rig.world.despawn(gone).unwrap();
    rig.streamer.set_wanted(a, false, None);
    rig.run(4);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    assert_eq!(rig.world.alive_count(), 0);
    assert_eq!(rig.activation.counters().entities_despawned, 5);
}

#[test]
fn a_damaged_entity_payload_fails_the_cell_before_anything_is_spawned() {
    let a = cell(10, 10);
    let mut bytes = props(a, 5);
    bytes.truncate(bytes.len() - 3);
    let mut rig = Rig::new(&[(a, ENTITIES, None, bytes)], 2_000);
    rig.streamer.set_wanted(a, true, None);
    rig.run(8);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    let why = rig.streamer.failure(a).unwrap();
    assert!(
        why.contains("entities") && why.contains("failed to decode"),
        "{why}"
    );
    assert_eq!(rig.world.alive_count(), 0);
    assert_eq!(rig.activation.counters().entities_spawned, 0);
    // Events are read the run after they are sent.
    rig.world.run_schedule();
    assert!(rig.world.read_events::<CellActivated>().is_empty());
    assert!(rig.world.read_events::<CellDeactivated>().is_empty());
}

#[test]
fn a_component_the_world_does_not_know_fails_the_cell_and_undoes_the_part_done() {
    let a = cell(10, 10);
    let mut builder = EntityPayloadBuilder::new();
    for i in 0..4u32 {
        let prop = Prop {
            serial: i as i32,
            height_m: 0.0,
        };
        builder.add_value(guid(a, i), prop_path(), &prop.to_value());
    }
    // The third entity has a component of a type nobody registered.
    builder.add_value(guid(a, 2), "game.Unknown", &euc_reflect::Value::I32(1));
    let mut rig = Rig::new(&[(a, ENTITIES, None, builder.finish().unwrap())], 2_000);
    rig.streamer.set_wanted(a, true, None);
    rig.run(8);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    let why = rig.streamer.failure(a).unwrap();
    assert!(why.contains("game.Unknown"), "{why}");
    // The entities spawned before the fault are gone again.
    assert_eq!(rig.world.alive_count(), 0);
    assert_eq!(rig.activation.live_entities(), 0);
    // Events are read the run after they are sent.
    rig.world.run_schedule();
    assert!(rig.world.read_events::<CellActivated>().is_empty());
}

// ---------- Payload kinds ----------

type Calls = Arc<Mutex<Vec<String>>>;

/// A payload kind that writes down every call, with how many entities were alive then.
struct Recorder {
    name: &'static str,
    server: bool,
    refuse: bool,
    calls: Calls,
}

impl Recorder {
    fn note(&self, what: &str, cell: CellId, world: &World) {
        self.calls.lock().unwrap().push(format!(
            "{} {what} {cell} alive={}",
            self.name,
            world.alive_count()
        ));
    }
}

impl CellPayloadKind for Recorder {
    fn name(&self) -> &'static str {
        self.name
    }

    fn server_relevant(&self) -> bool {
        self.server
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        world: &mut World,
    ) -> Result<(), WorldError> {
        self.note(
            &format!("loaded({} B, {layer:?})", bytes.len()),
            cell,
            world,
        );
        if self.refuse {
            return Err(WorldError::PayloadDecode {
                cell,
                kind: self.name,
                reason: "refused by the test".to_string(),
            });
        }
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        self.note("activate", cell, world);
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        self.note("deactivate", cell, world);
    }

    fn on_unloaded(&mut self, cell: CellId, world: &mut World) {
        self.note("unloaded", cell, world);
    }
}

fn recorder(name: &'static str, server: bool, calls: &Calls) -> Box<Recorder> {
    Box::new(Recorder {
        name,
        server,
        refuse: false,
        calls: Arc::clone(calls),
    })
}

fn kinds_world(a: CellId) -> Vec<(CellId, u64, Option<DataLayerId>, Vec<u8>)> {
    vec![
        (a, ENTITIES, None, props(a, 3)),
        (a, TERRAIN, None, vec![7; 40]),
        (a, DECALS, None, vec![9; 10]),
        (a, payload_kind_hash("nobody"), None, vec![1]),
    ]
}

#[test]
fn payload_kinds_get_their_callbacks_in_order_around_the_entities() {
    let a = cell(10, 10);
    let calls: Calls = Calls::default();
    let mut rig = Rig::new(&kinds_world(a), 2_000);
    // Registration order, not name or hash order, decides the call order.
    rig.activation
        .register_payload_kind(recorder("terrain", true, &calls))
        .unwrap();
    rig.activation
        .register_payload_kind(recorder("decals", false, &calls))
        .unwrap();
    assert_eq!(
        rig.activation.payload_kinds().collect::<Vec<_>>(),
        ["terrain", "decals"]
    );
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    rig.streamer.set_wanted(a, false, None);
    rig.run(4);
    let log = calls.lock().unwrap().clone();
    // Loaded before any entity exists (in the manifest's payload order: by kind hash),
    // activated after all three, deactivated before they go, unloaded after, in reverse.
    let mut loaded = [
        (DECALS, "decals loaded(10 B, None) L0:10,10 alive=0"),
        (TERRAIN, "terrain loaded(40 B, None) L0:10,10 alive=0"),
    ];
    loaded.sort();
    let expected = [
        loaded[0].1,
        loaded[1].1,
        "terrain activate L0:10,10 alive=3",
        "decals activate L0:10,10 alive=3",
        "decals deactivate L0:10,10 alive=3",
        "terrain deactivate L0:10,10 alive=3",
        "decals unloaded L0:10,10 alive=0",
        "terrain unloaded L0:10,10 alive=0",
    ];
    assert_eq!(log, expected);
    // The payload nobody registered a kind for was skipped and counted.
    assert_eq!(rig.activation.counters().unknown_kind_payloads, 1);
}

/// LGT-37: a deferred kind's payloads are never read with their cell, so the cell activates
/// without them; the other kinds are read as before.
#[test]
fn a_deferred_kind_is_not_read_with_its_cell() {
    let a = cell(10, 10);
    let payloads = kinds_world(a);
    let calls: Calls = Calls::default();
    let mut rig = Rig::new(&payloads, 2_000);
    rig.activation
        .register_payload_kind(recorder("terrain", true, &calls))
        .unwrap();
    rig.streamer.defer_kind(DECALS);
    assert!(rig.streamer.is_deferred(DECALS) && !rig.streamer.is_deferred(TERRAIN));
    rig.streamer.set_wanted(a, true, None);
    rig.run(8);
    assert_eq!(rig.streamer.state(a), euc_world::CellState::Active);
    assert_eq!(rig.io.requests_for(asset(a, DECALS)), 0);
    assert_eq!(rig.io.requests_for(asset(a, TERRAIN)), 1);
    let log = calls.lock().unwrap().clone();
    assert!(
        log.iter().any(|l| l.starts_with("terrain activate")),
        "{log:?}"
    );
    // The payload nobody registered is still read (and skipped); the deferred one is not.
    assert_eq!(rig.activation.counters().unknown_kind_payloads, 1);
}

#[test]
fn a_server_skips_kinds_that_are_not_server_relevant() {
    let a = cell(10, 10);
    let calls: Calls = Calls::default();
    let (manifest, io) = world_of(&kinds_world(a));
    let mut rig = Rig {
        streamer: CellStreamer::new(manifest, StreamConfig::default()),
        io,
        activation: Activation::new(PartitionRole::Server),
        world: new_world(),
        tick: 0,
    };
    rig.activation
        .register_payload_kind(recorder("terrain", true, &calls))
        .unwrap();
    rig.activation
        .register_payload_kind(recorder("decals", false, &calls))
        .unwrap();
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    rig.streamer.set_wanted(a, false, None);
    rig.run(4);
    let log = calls.lock().unwrap().clone();
    assert_eq!(log.len(), 4, "{log:?}");
    assert!(log.iter().all(|line| line.starts_with("terrain ")));
    assert_eq!(rig.activation.counters().client_only_payloads, 1);
    // Entities are gameplay state: a server spawns them.
    assert_eq!(rig.activation.counters().entities_spawned, 3);
}

#[test]
fn a_kind_is_registered_once_and_never_as_entities() {
    let calls: Calls = Calls::default();
    let mut activation = Activation::new(PartitionRole::Client);
    activation
        .register_payload_kind(recorder("terrain", true, &calls))
        .unwrap();
    assert!(activation
        .register_payload_kind(recorder("terrain", true, &calls))
        .is_err());
    assert!(activation
        .register_payload_kind(recorder(ENTITIES_KIND, true, &calls))
        .is_err());
    assert_eq!(activation.payload_kinds().count(), 1);
}

#[test]
fn a_kind_that_refuses_its_payload_fails_the_cell_and_is_told_to_unload() {
    let a = cell(10, 10);
    let calls: Calls = Calls::default();
    let mut rig = Rig::new(&kinds_world(a), 2_000);
    rig.activation
        .register_payload_kind(Box::new(Recorder {
            name: "terrain",
            server: true,
            refuse: true,
            calls: Arc::clone(&calls),
        }))
        .unwrap();
    rig.streamer.set_wanted(a, true, None);
    rig.run(8);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    assert!(rig
        .streamer
        .failure(a)
        .unwrap()
        .contains("refused by the test"));
    assert_eq!(rig.world.alive_count(), 0);
    let log = calls.lock().unwrap().clone();
    // Never activated, so never deactivated; unloaded once.
    assert_eq!(
        log,
        [
            "terrain loaded(40 B, None) L0:10,10 alive=0",
            "terrain unloaded L0:10,10 alive=0"
        ]
    );
}

// ---------- The whole partition ----------

/// A square of `side × side` leaf cells around the origin, `per_cell` props each.
fn town(side: u32, per_cell: u32) -> (WorldManifest, ScriptedIo, Vec<CellId>) {
    let first = 512 - side / 2;
    let mut payloads = Vec::new();
    let mut cells = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let c = cell(first + x, first + y);
            payloads.push((c, ENTITIES, None, props(c, per_cell)));
            cells.push(c);
        }
    }
    let (manifest, io) = world_of(&payloads);
    (manifest, io, cells)
}

fn leaf_only(radius: f32) -> PlannerConfig {
    let mut load_radius_m = [-1.0f32; 16];
    load_radius_m[0] = radius;
    PlannerConfig {
        load_radius_m,
        ..PlannerConfig::default()
    }
}

#[test]
fn a_source_in_the_world_streams_entities_in_and_out() {
    let (manifest, mut io, cells) = town(16, 20);
    let mut partition = WorldPartition::new(
        manifest,
        PartitionRole::Client,
        leaf_only(200.0),
        StreamConfig {
            activate_slice_entities: 150,
            ..StreamConfig::default()
        },
    );
    let mut world = new_world();
    let player = world.spawn();
    world
        .insert(
            player,
            StreamingSource::new(
                WorldPos(DVec3::new(10.0, 0.0, 10.0)),
                SourcePriority::Player,
            ),
        )
        .unwrap();
    let here = DAabb::from_center_half_extents(
        WorldPos(DVec3::new(10.0, 0.0, 10.0)),
        DVec3::new(100.0, 50.0, 100.0),
    );
    assert!(!partition.is_region_ready(here));
    let mut tick = 0u64;
    let mut run = |partition: &mut WorldPartition, world: &mut World, ticks: u32| {
        for _ in 0..ticks {
            tick += 1;
            io.set_tick(tick);
            let before = world.alive_count();
            partition.update(tick, world, &mut io);
            assert!(world.alive_count() <= before + 150);
        }
    };
    run(&mut partition, &mut world, 30);
    assert!(partition.is_region_ready(here));
    let active: Vec<CellId> = partition.cells_in_state(CellState::Active).collect();
    assert!(active.len() >= 16, "{}", active.len());
    assert_eq!(partition.planner().wanted().len(), active.len());
    // 20 props a cell, plus the player.
    assert_eq!(world.alive_count(), active.len() * 20 + 1);
    assert_eq!(partition.activation().live_entities(), active.len() * 20);
    assert_eq!(partition.cell_state(active[0]), CellState::Active);
    assert_eq!(partition.manifest().cell_count() as usize, cells.len());

    // The player crosses to the far corner: the old cells empty out, new ones fill.
    world.get_mut::<StreamingSource>(player).unwrap().position =
        WorldPos(DVec3::new(-700.0, 0.0, -700.0));
    run(&mut partition, &mut world, 40);
    let now: BTreeSet<CellId> = partition.cells_in_state(CellState::Active).collect();
    assert!(now.is_disjoint(&active.iter().copied().collect()));
    assert_eq!(world.alive_count(), now.len() * 20 + 1);
    assert!(!partition.is_region_ready(here));
    for c in &active {
        assert!(partition.activation().entities(*c).is_empty());
        assert!(world.guid_entity(EntityGuid(guid(*c, 0))).is_none());
    }
    // A region with no content is ready.
    let nowhere = DAabb::from_center_half_extents(
        WorldPos(DVec3::new(30_000.0, 0.0, 30_000.0)),
        DVec3::new(10.0, 10.0, 10.0),
    );
    assert!(partition.is_region_ready(nowhere));
    // Without a source everything goes.
    world.despawn(player).unwrap();
    run(&mut partition, &mut world, 20);
    assert_eq!(world.alive_count(), 0);
    // Every cell that went in came out: the log ends with each cell back at Unloaded.
    let log: Vec<_> = partition.timeline().collect();
    let mut last = std::collections::BTreeMap::new();
    for transition in &log {
        last.insert(transition.cell, transition.to);
    }
    assert!(!last.is_empty());
    assert!(last.values().all(|state| *state == CellState::Unloaded));
}

/// The integration gate: a source wandering over slow, jittery IO with a small activation
/// slice. Every tick, each live guid is held by exactly one entity, a cell's entities exist
/// only while the cell is past `Loaded`, and an active cell has all of them.
#[test]
fn wandering_over_slow_io_never_double_spawns_or_leaks() {
    for seed in 0..40u64 {
        let (manifest, mut io, cells) = town(12, 9);
        io.set_latency(2, 20);
        let mut rng = Rng::stream(seed, StreamId(6));
        for c in &cells {
            if rng.range_u32(0..10) == 0 {
                io.fail_next(asset(*c, ENTITIES), 1);
            }
        }
        let mut partition = WorldPartition::new(
            manifest,
            PartitionRole::Client,
            leaf_only(180.0),
            StreamConfig {
                activate_slice_entities: 25,
                retry_backoff_ticks: 2,
                ..StreamConfig::default()
            },
        );
        let mut world = new_world();
        let player = world.spawn();
        let mut at = (0.0f64, 0.0f64);
        world
            .insert(
                player,
                StreamingSource::new(WorldPos(DVec3::new(0.0, 0.0, 0.0)), SourcePriority::Player),
            )
            .unwrap();
        for tick in 1..=500u64 {
            let stride = if rng.range_u32(0..50) == 0 {
                600.0
            } else {
                12.0
            };
            at.0 = (at.0 + (rng.f64() - 0.5) * 2.0 * stride).clamp(-760.0, 760.0);
            at.1 = (at.1 + (rng.f64() - 0.5) * 2.0 * stride).clamp(-760.0, 760.0);
            world.get_mut::<StreamingSource>(player).unwrap().position =
                WorldPos(DVec3::new(at.0, 0.0, at.1));
            io.set_tick(tick);
            let before = world.alive_count();
            partition.update(tick, &mut world, &mut io);
            assert!(
                world.alive_count() <= before + 25,
                "seed {seed} tick {tick}"
            );
            let mut live = 0usize;
            for c in &cells {
                let entities = partition.activation().entities(*c);
                live += entities.len();
                match partition.cell_state(*c) {
                    CellState::Active => assert_eq!(entities.len(), 9, "seed {seed} {c}"),
                    CellState::Unloaded | CellState::Requested | CellState::Loaded => {
                        assert!(entities.is_empty(), "seed {seed} tick {tick} {c}");
                    }
                    _ => assert!(entities.len() <= 9),
                }
                for (i, entity) in entities.iter().enumerate() {
                    // In guid order, each guid on the entity the cell spawned for it.
                    assert_eq!(
                        world.guid_entity(EntityGuid(guid(*c, i as u32))),
                        Some(*entity)
                    );
                }
            }
            assert_eq!(world.alive_count(), live + 1, "seed {seed} tick {tick}");
        }
        world.despawn(player).unwrap();
        for tick in 501..=600u64 {
            io.set_tick(tick);
            partition.update(tick, &mut world, &mut io);
        }
        assert_eq!(world.alive_count(), 0, "seed {seed}");
        assert_eq!(io.outstanding(), 0);
        let counters = partition.activation().counters();
        assert_eq!(counters.entities_spawned, counters.entities_despawned);
        assert!(counters.entities_spawned > 100, "seed {seed}");
    }
}
