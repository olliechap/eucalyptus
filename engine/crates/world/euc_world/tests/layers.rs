//! WPART-10's gates: data layers have three states, switch on cells that are already active
//! as a diff of that layer alone, and override in priority order.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, EntityGuid, World, WorldDesc};
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, Activation, CellActivated, CellDeactivated, CellId, CellLayerActivated,
    CellLayerDeactivated, CellPayloadKind, CellState, CellStreamer, DataLayer, DataLayerId,
    DataLayerKind, DataLayerTable, GridDesc, IoEvent, LayerChange, LayerCondition, LayerContext,
    LayerState, LayerStateMsg, ManifestLayer, PartitionRole, PayloadRecord, PlannerConfig,
    ScriptedIo, SourcePriority, StreamConfig, StreamingSource, WorldError, WorldManifest,
    WorldPartition, ENTITIES_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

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
const NAV: u64 = payload_kind_hash("nav");

const NIGHT: DataLayerId = DataLayerId(1);
const MISSION: DataLayerId = DataLayerId(2);
const WINTER: DataLayerId = DataLayerId(3);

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

/// The world's layers: night (priority 10), mission (20, replicated), winter (10).
fn manifest_layers() -> [ManifestLayer; 3] {
    [
        ManifestLayer {
            id: NIGHT,
            kind: DataLayerKind::TimeOfDay,
            priority: 10,
            replicated: false,
        },
        ManifestLayer {
            id: MISSION,
            kind: DataLayerKind::Mission,
            priority: 20,
            replicated: true,
        },
        ManifestLayer {
            id: WINTER,
            kind: DataLayerKind::Seasonal,
            priority: 10,
            replicated: false,
        },
    ]
}

/// Guids of a cell's entities: unique across cells and layers. Layer 0 is base content.
fn guid(c: CellId, layer: u32, index: u32) -> u64 {
    (u64::from(c.y()) << 44)
        | (u64::from(c.x()) << 28)
        | (u64::from(layer) << 20)
        | u64::from(index + 1)
}

/// An entity payload: `(guid, serial)` props, each with a label naming where it came from.
fn props(what: &str, entities: &[(u64, i32)]) -> Vec<u8> {
    props_labelled(what, entities, |_| true)
}

/// [`props`], with a label only on the entities `labelled` picks (WPART-36).
fn props_labelled(what: &str, entities: &[(u64, i32)], labelled: impl Fn(u64) -> bool) -> Vec<u8> {
    let mut builder = EntityPayloadBuilder::new();
    for (guid, serial) in entities {
        let prop = Prop {
            serial: *serial,
            height_m: *serial as f32 * 0.5,
        };
        builder.add_value(*guid, prop_path(), &prop.to_value());
        if !labelled(*guid) {
            continue;
        }
        let label = Label {
            text: what.to_string(),
        };
        builder.add_value(*guid, label_path(), &label.to_value());
    }
    builder.finish().unwrap()
}

/// `count` new props for layer `layer` of `c` (0 for base).
fn layer_props(c: CellId, layer: u32, count: u32) -> Vec<u8> {
    let entities: Vec<(u64, i32)> = (0..count)
        .map(|i| (guid(c, layer, i), (layer * 1000 + i) as i32))
        .collect();
    props(&format!("layer {layer}"), &entities)
}

fn asset(c: CellId, kind: u64, layer: Option<DataLayerId>) -> AssetId {
    let layer = layer.map_or(0, |l| u128::from(l.0) + 1);
    AssetId((u128::from(kind) << 64) ^ (layer << 60) | (u128::from(c.to_bits()) << 1) | 1)
}

type Payload = (CellId, u64, Option<DataLayerId>, Vec<u8>);

/// Builds a manifest (with the three layers) and a scripted IO from payloads.
fn world_of(payloads: &[Payload]) -> (WorldManifest, ScriptedIo) {
    let mut builder = ManifestBuilder::new(GridDesc::default());
    for layer in manifest_layers() {
        builder.add_layer(layer);
    }
    let mut io = ScriptedIo::new(3);
    for (c, kind, layer, bytes) in payloads {
        let id = asset(*c, *kind, *layer);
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
    /// Every cell transition and layer change seen, in order.
    transitions: Vec<(CellId, CellState, CellState)>,
    changes: Vec<LayerChange>,
    /// Events seen, in order.
    layer_on: Vec<CellLayerActivated>,
    layer_off: Vec<CellLayerDeactivated>,
    cells_on: Vec<CellActivated>,
    cells_off: Vec<CellDeactivated>,
}

impl Rig {
    fn new(payloads: &[Payload], slice: u32) -> Self {
        let (manifest, io) = world_of(payloads);
        let mut activation = Activation::new(PartitionRole::Client);
        for layer in manifest.layers() {
            activation.set_layer_priority(layer.id, layer.priority);
        }
        Self {
            streamer: CellStreamer::new(
                manifest,
                StreamConfig {
                    activate_slice_entities: slice,
                    ..StreamConfig::default()
                },
            ),
            io,
            activation,
            world: new_world(),
            tick: 0,
            transitions: Vec::new(),
            changes: Vec::new(),
            layer_on: Vec::new(),
            layer_off: Vec::new(),
            cells_on: Vec::new(),
            cells_off: Vec::new(),
        }
    }

    fn step(&mut self) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        let mut activator = self.activation.with_world(&mut self.world);
        self.streamer
            .update(self.tick, &mut self.io, &mut activator);
        self.transitions.extend(
            self.streamer
                .drain_transitions()
                .map(|t| (t.cell, t.from, t.to)),
        );
        self.changes.extend(self.streamer.drain_layer_changes());
        // Events are read the run after they are sent.
        self.world.run_schedule();
        self.layer_on
            .extend(self.world.read_events::<CellLayerActivated>());
        self.layer_off
            .extend(self.world.read_events::<CellLayerDeactivated>());
        self.cells_on
            .extend(self.world.read_events::<CellActivated>());
        self.cells_off
            .extend(self.world.read_events::<CellDeactivated>());
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// Steps until every cell is at rest and no layer switch is in flight. Panics if that
    /// takes too long.
    fn settle(&mut self) {
        for _ in 0..3_000 {
            self.step();
            let moving = [
                CellState::Requested,
                CellState::Loaded,
                CellState::Activating,
                CellState::Deactivating,
                CellState::Unloading,
            ]
            .into_iter()
            .any(|state| self.streamer.cells_in_state(state).next().is_some());
            if !moving && self.streamer.layers_settled() && self.io.outstanding() == 0 {
                return;
            }
        }
        panic!("the world did not settle");
    }

    fn want(&mut self, c: CellId) {
        assert!(self.streamer.set_wanted(c, true, None));
    }

    fn prop(&self, entity: Entity) -> Prop {
        *self.world.get::<Prop>(entity).unwrap()
    }

    fn label(&self, entity: Entity) -> String {
        self.world.get::<Label>(entity).unwrap().text.clone()
    }

    /// The label, or `None` for an entity without one (WPART-36).
    fn label_or_none(&self, entity: Entity) -> Option<String> {
        self.world
            .get::<Label>(entity)
            .map(|label| label.text.clone())
    }

    /// The data layer of `c` that spawned `entity`, if one did.
    fn layer_of(&self, c: CellId, entity: Entity) -> Option<DataLayerId> {
        [NIGHT, MISSION, WINTER]
            .into_iter()
            .find(|layer| self.activation.layer_entities(c, *layer).contains(&entity))
    }

    fn by_guid(&self, guid: u64) -> Option<Entity> {
        self.world.guid_entity(EntityGuid(guid))
    }

    /// Everything the cells have live: guid to its prop and label.
    fn live(&self) -> BTreeMap<u64, (i32, Option<String>)> {
        let mut out = BTreeMap::new();
        let manifest = self.streamer.manifest();
        for record in manifest.cells() {
            let layers = manifest.layers().map(|l| l.id).collect::<Vec<_>>();
            let lists = std::iter::once(self.activation.entities(record.id)).chain(
                layers
                    .iter()
                    .map(|l| self.activation.layer_entities(record.id, *l)),
            );
            for entity in lists.flatten() {
                let guid = self.world.get::<EntityGuid>(*entity).unwrap().0;
                let was = out.insert(
                    guid,
                    (self.prop(*entity).serial, self.label_or_none(*entity)),
                );
                assert!(was.is_none(), "guid {guid:x} is live twice");
            }
        }
        assert_eq!(out.len(), self.activation.live_entities());
        out
    }

    fn reads_of(&self, id: AssetId) -> usize {
        self.io.requests_for(id)
    }
}

// ---------- The table ----------

fn context(hour: f32, season: u8, flags: &[&str]) -> LayerContext {
    LayerContext {
        hour,
        season,
        flags: flags.iter().map(|f| f.to_string()).collect(),
    }
}

#[test]
fn conditions_hold_by_hour_season_and_flag() {
    let night = LayerCondition::HourRange {
        from: 20.0,
        to: 6.0,
    };
    for (hour, on) in [
        (19.99, false),
        (20.0, true),
        (23.5, true),
        (0.0, true),
        (5.99, true),
        (6.0, false),
        (12.0, false),
        (44.0, true),     // wraps to 20:00
        (-1.0, true),     // wraps to 23:00
        (f32::NAN, true), // reads as midnight
    ] {
        assert_eq!(night.holds(&context(hour, 0, &[])), on, "hour {hour}");
    }
    let office = LayerCondition::HourRange {
        from: 9.0,
        to: 17.0,
    };
    assert!(office.holds(&context(9.0, 0, &[])));
    assert!(!office.holds(&context(17.0, 0, &[])));
    // An empty range is never on.
    let never = LayerCondition::HourRange { from: 3.0, to: 3.0 };
    assert!(!never.holds(&context(3.0, 0, &[])));

    let winter = LayerCondition::Seasons {
        in_season: [false, false, false, true],
    };
    assert!(winter.holds(&context(0.0, 3, &[])));
    assert!(!winter.holds(&context(0.0, 1, &[])));
    assert!(
        !winter.holds(&context(0.0, 9, &[])),
        "an unknown season is off"
    );

    let flag = LayerCondition::Flag("heist".to_string());
    assert!(flag.holds(&context(0.0, 0, &["heist", "rain"])));
    assert!(!flag.holds(&context(0.0, 0, &["rain"])));

    let winter_night = LayerCondition::All(vec![night.clone(), winter.clone()]);
    assert!(winter_night.holds(&context(22.0, 3, &[])));
    assert!(!winter_night.holds(&context(22.0, 2, &[])));
    let either = LayerCondition::Any(vec![flag.clone(), winter]);
    assert!(either.holds(&context(12.0, 0, &["heist"])));
    assert!(!either.holds(&context(12.0, 0, &[])));
    assert!(LayerCondition::Not(Box::new(night)).holds(&context(12.0, 0, &[])));
    assert!(LayerCondition::All(Vec::new()).holds(&context(0.0, 0, &[])));
    assert!(!LayerCondition::Any(Vec::new()).holds(&context(0.0, 0, &[])));
    assert!(LayerCondition::Always.holds(&context(0.0, 0, &[])));
    assert!(!LayerCondition::Manual.holds(&context(0.0, 0, &[])));
}

fn layer(id: DataLayerId, name: &str, priority: i16, condition: LayerCondition) -> DataLayer {
    DataLayer {
        id,
        name: name.to_string(),
        kind: DataLayerKind::Custom,
        priority,
        replicated: false,
        condition,
    }
}

/// The table that matches `manifest_layers`, with names and conditions.
fn table(role: PartitionRole) -> DataLayerTable {
    DataLayerTable::from_ron(
        role,
        r#"[
            (id: (2), name: "heist", kind: Mission, priority: 20, replicated: true,
             condition: Flag("heist")),
            (id: (1), name: "night", kind: TimeOfDay, priority: 10,
             condition: HourRange(from: 20.0, to: 6.0)),
            (id: (3), name: "winter", kind: Seasonal, priority: 10),
        ]"#,
    )
    .unwrap()
}

#[test]
fn a_table_refuses_records_it_cannot_run() {
    let refuse = |layers: Vec<DataLayer>, word: &str| match DataLayerTable::new(
        PartitionRole::Client,
        layers,
    ) {
        Err(WorldError::BadLayers(text)) => assert!(text.contains(word), "{text}"),
        other => panic!("expected BadLayers with {word:?}, got {other:?}"),
    };
    refuse(
        vec![
            layer(NIGHT, "a", 0, LayerCondition::Manual),
            layer(NIGHT, "b", 0, LayerCondition::Manual),
        ],
        "listed twice",
    );
    refuse(
        vec![
            layer(NIGHT, "same", 0, LayerCondition::Manual),
            layer(MISSION, "same", 0, LayerCondition::Manual),
        ],
        "named `same`",
    );
    refuse(
        (0..65)
            .map(|i| layer(DataLayerId(i), "", 0, LayerCondition::Manual))
            .collect(),
        "at most 64",
    );
    refuse(
        vec![layer(
            NIGHT,
            "",
            0,
            LayerCondition::HourRange {
                from: -1.0,
                to: 30.0,
            },
        )],
        "outside 0 to 24",
    );
    refuse(
        vec![layer(
            NIGHT,
            "",
            0,
            LayerCondition::HourRange {
                from: f32::NAN,
                to: 3.0,
            },
        )],
        "outside 0 to 24",
    );
    refuse(
        vec![layer(NIGHT, "", 0, LayerCondition::Flag(String::new()))],
        "empty flag",
    );
    refuse(
        vec![layer(
            NIGHT,
            "",
            0,
            LayerCondition::Not(Box::new(LayerCondition::Manual)),
        )],
        "Manual inside",
    );
    let mut deep = LayerCondition::Always;
    for _ in 0..12 {
        deep = LayerCondition::Not(Box::new(deep));
    }
    refuse(vec![layer(NIGHT, "", 0, deep)], "nests deeper");
    assert!(matches!(
        DataLayerTable::from_ron(PartitionRole::Client, "[(id: (1), kind: Nope)]"),
        Err(WorldError::BadLayers(_))
    ));
    // Unnamed layers may be many.
    let unnamed = DataLayerTable::new(
        PartitionRole::Client,
        vec![
            layer(NIGHT, "", 0, LayerCondition::Manual),
            layer(MISSION, "", 0, LayerCondition::Manual),
        ],
    )
    .unwrap();
    assert_eq!(unnamed.len(), 2);
    assert!(unnamed.by_name("").is_none());
}

#[test]
fn a_table_round_trips_and_is_checked_against_the_manifest() {
    let (manifest, _) = world_of(&[(cell(1, 1), ENTITIES, None, layer_props(cell(1, 1), 0, 1))]);
    let table = table(PartitionRole::Client);
    assert_eq!(table.len(), 3);
    assert!(!table.is_empty());
    // Sorted by id whatever order the file had.
    let ids: Vec<u32> = table.iter().map(|(l, _)| l.id.0).collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(table.by_name("night").unwrap().id, NIGHT);
    assert_eq!(table.get(MISSION).unwrap().name, "heist");
    assert!(table.get(DataLayerId(9)).is_none());
    assert_eq!(table.get(WINTER).unwrap().condition, LayerCondition::Manual);
    table.check_against(&manifest).unwrap();

    let again = DataLayerTable::from_ron(PartitionRole::Client, &table.to_ron().unwrap()).unwrap();
    let records = |t: &DataLayerTable| t.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>();
    assert_eq!(records(&again), records(&table));

    // The manifest's own records pass, unnamed and manual.
    let plain = DataLayerTable::from_manifest(PartitionRole::Client, &manifest);
    plain.check_against(&manifest).unwrap();
    assert_eq!(plain.get(NIGHT).unwrap().priority, 10);
    assert!(plain.get(MISSION).unwrap().replicated);

    let disagree = |edit: fn(&mut Vec<DataLayer>), word: &str| {
        let mut layers = records(&table);
        edit(&mut layers);
        let table = DataLayerTable::new(PartitionRole::Client, layers).unwrap();
        match table.check_against(&manifest) {
            Err(WorldError::BadLayers(text)) => assert!(text.contains(word), "{text}"),
            other => panic!("expected BadLayers with {word:?}, got {other:?}"),
        }
    };
    disagree(|l| l[0].priority = 11, "layer 1 is");
    disagree(|l| l[1].replicated = false, "layer 2 is");
    disagree(|l| l[2].kind = DataLayerKind::Custom, "layer 3 is");
    disagree(
        |l| {
            l.remove(1);
        },
        "the manifest has layer 2",
    );
    disagree(
        |l| l.push(layer(DataLayerId(7), "extra", 0, LayerCondition::Manual)),
        "the table has layer 7",
    );
}

#[test]
fn conditions_switch_layers_and_an_override_holds_until_cleared() {
    let mut table = table(PartitionRole::Editor);
    assert!(table.iter().all(|(_, state)| state == LayerState::Inactive));
    let before = table.revision();

    assert_eq!(table.evaluate(1, &context(22.0, 0, &[])), 1);
    assert_eq!(table.state(NIGHT), LayerState::Active);
    assert_eq!(table.state(MISSION), LayerState::Inactive);
    assert!(table.revision() > before);
    // Nothing changed: nothing is counted and the revision stays.
    let revision = table.revision();
    assert_eq!(table.evaluate(2, &context(23.0, 0, &[])), 0);
    assert_eq!(table.revision(), revision);

    assert_eq!(table.evaluate(3, &context(12.0, 0, &["heist"])), 2);
    assert_eq!(table.state(NIGHT), LayerState::Inactive);
    assert_eq!(table.state(MISSION), LayerState::Active);

    // A manual layer is never touched by evaluation.
    table.set_state(WINTER, LayerState::Loaded, 4).unwrap();
    assert!(!table.is_overridden(WINTER));
    table.evaluate(5, &context(12.0, 3, &[]));
    assert_eq!(table.state(WINTER), LayerState::Loaded);

    // Setting a conditioned layer by hand holds against its condition.
    table.set_state(NIGHT, LayerState::Active, 6).unwrap();
    assert!(table.is_overridden(NIGHT));
    table.evaluate(7, &context(12.0, 0, &[]));
    assert_eq!(table.state(NIGHT), LayerState::Active);
    table.clear_override(NIGHT);
    assert!(!table.is_overridden(NIGHT));
    table.evaluate(8, &context(12.0, 0, &[]));
    assert_eq!(table.state(NIGHT), LayerState::Inactive);

    assert!(matches!(
        table.set_state(DataLayerId(40), LayerState::Active, 9),
        Err(WorldError::BadLayers(_))
    ));
    assert_eq!(table.state(DataLayerId(40)), LayerState::Inactive);
    // Only a server queues messages.
    assert_eq!(table.drain_messages().count(), 0);
}

#[test]
fn a_replicated_layer_is_the_servers_to_decide() {
    let mut server = table(PartitionRole::Server);
    let mut client = table(PartitionRole::Client);

    // The server's condition switches the mission layer and queues a message; the night
    // layer is not replicated, so each side evaluates its own.
    server.evaluate(10, &context(22.0, 0, &["heist"]));
    let sent: Vec<LayerStateMsg> = server.drain_messages().collect();
    assert_eq!(
        sent,
        [LayerStateMsg {
            layer: MISSION,
            state: LayerState::Active,
            tick: 10
        }]
    );
    assert_eq!(server.drain_messages().count(), 0);

    // The client's own flags do not switch a replicated layer, and it may not set one.
    client.evaluate(10, &context(22.0, 0, &["heist"]));
    assert_eq!(client.state(NIGHT), LayerState::Active);
    assert_eq!(client.state(MISSION), LayerState::Inactive);
    assert!(matches!(
        client.set_state(MISSION, LayerState::Active, 10),
        Err(WorldError::BadLayers(text)) if text.contains("replicated")
    ));

    assert!(client.apply_message(sent[0]));
    assert_eq!(client.state(MISSION), LayerState::Active);

    // A later change, then the earlier message again, late: the old one is ignored.
    server.set_state(MISSION, LayerState::Loaded, 20).unwrap();
    let later: Vec<LayerStateMsg> = server.drain_messages().collect();
    assert_eq!(later.len(), 1);
    assert!(client.apply_message(later[0]));
    assert!(!client.apply_message(sent[0]));
    assert_eq!(client.state(MISSION), LayerState::Loaded);

    // Messages for a layer that is not replicated, or unknown, are refused.
    for layer in [NIGHT, DataLayerId(99)] {
        assert!(!client.apply_message(LayerStateMsg {
            layer,
            state: LayerState::Active,
            tick: 30
        }));
    }

    // A joining client is sent what is on.
    assert_eq!(
        server.replicated_states(21),
        [LayerStateMsg {
            layer: MISSION,
            state: LayerState::Loaded,
            tick: 21
        }]
    );
    let mut joiner = table(PartitionRole::Client);
    for message in server.replicated_states(21) {
        assert!(joiner.apply_message(message));
    }
    assert_eq!(joiner.state(MISSION), LayerState::Loaded);
}

#[test]
fn the_override_order_is_priority_then_id() {
    let table = table(PartitionRole::Client);
    // night (10, id 1), winter (10, id 3), heist (20, id 2).
    assert_eq!(table.override_order(), [NIGHT, WINTER, MISSION]);
    assert_eq!(table.winner(NIGHT, MISSION), Some(MISSION));
    assert_eq!(table.winner(MISSION, NIGHT), Some(MISSION));
    assert_eq!(table.winner(NIGHT, WINTER), Some(WINTER));
    assert_eq!(table.winner(NIGHT, NIGHT), Some(NIGHT));
    assert_eq!(table.winner(NIGHT, DataLayerId(50)), None);
    assert_eq!(table.priorities()[&MISSION], 20);
}

// ---------- Switching on live cells ----------

/// One cell with base props and a night layer of `night` more.
fn night_cell(c: CellId, base: u32, night: u32) -> Vec<Payload> {
    vec![
        (c, ENTITIES, None, layer_props(c, 0, base)),
        (c, ENTITIES, Some(NIGHT), layer_props(c, 1, night)),
    ]
}

/// The gate: a night layer toggles on an active cell without the base content of the cell
/// being despawned or read again, and the cell never leaves `Active`.
#[test]
fn a_night_layer_toggles_without_the_base_being_despawned_or_read_again() {
    let c = cell(4, 9);
    let mut rig = Rig::new(&night_cell(c, 12, 5), 2_000);
    let base_asset = asset(c, ENTITIES, None);
    let night_asset = asset(c, ENTITIES, Some(NIGHT));
    rig.want(c);
    rig.run(6);
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert!(rig.streamer.layers_settled());
    let base: Vec<Entity> = rig.activation.entities(c).to_vec();
    assert_eq!(base.len(), 12);
    assert_eq!(rig.activation.live_entities(), 12);
    assert_eq!(rig.reads_of(base_asset), 1);
    assert_eq!(
        rig.reads_of(night_asset),
        0,
        "an inactive layer is not read"
    );
    assert_eq!(
        rig.streamer.cell_layer_state(c, NIGHT),
        LayerState::Inactive
    );
    rig.transitions.clear();

    for round in 1..=3usize {
        rig.streamer.set_layer_state(NIGHT, LayerState::Active);
        assert!(!rig.streamer.layers_settled());
        rig.settle();
        assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Active);
        assert_eq!(rig.activation.layer_entities(c, NIGHT).len(), 5);
        assert_eq!(rig.activation.live_entities(), 17);
        for i in 0..5 {
            let entity = rig.by_guid(guid(c, 1, i)).unwrap();
            assert_eq!(rig.prop(entity).serial, 1000 + i as i32);
            assert_eq!(rig.label(entity), "layer 1");
        }
        assert_eq!(
            rig.reads_of(night_asset),
            round,
            "one read of the layer per switch on"
        );

        rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
        rig.settle();
        assert_eq!(
            rig.streamer.cell_layer_state(c, NIGHT),
            LayerState::Inactive
        );
        assert!(rig.activation.layer_entities(c, NIGHT).is_empty());
        for i in 0..5 {
            assert!(rig.by_guid(guid(c, 1, i)).is_none());
        }

        // The base content is the same entities, alive, with their values, and was read once.
        assert_eq!(rig.activation.entities(c), base.as_slice());
        for (i, entity) in base.iter().enumerate() {
            assert!(rig.world.is_alive(*entity));
            assert_eq!(rig.prop(*entity).serial, i as i32);
            assert_eq!(rig.label(*entity), "layer 0");
        }
        assert_eq!(rig.reads_of(base_asset), 1, "the base is never read again");
        assert_eq!(rig.streamer.state(c), CellState::Active);
    }
    // The cell made no transition at all, and no whole-cell event was sent.
    assert!(rig.transitions.is_empty(), "{:?}", rig.transitions);
    assert_eq!(rig.streamer.counters().activated, 1);
    assert_eq!(rig.streamer.counters().deactivated, 0);
    assert_eq!(rig.streamer.counters().requests, 1);
    let layer_counters = rig.streamer.layer_counters();
    assert_eq!(layer_counters.requests, 3);
    assert_eq!(layer_counters.reads_done, 3);
    assert_eq!(layer_counters.activated, 3);
    assert_eq!(layer_counters.deactivated, 3);
    assert_eq!(layer_counters.cancelled, 0);
    assert_eq!(layer_counters.failed, 0);
    let counters = rig.activation.counters();
    assert_eq!(counters.entities_spawned, 12 + 3 * 5);
    assert_eq!(
        counters.entities_despawned,
        3 * 5,
        "only the layer's entities ever went"
    );
    // Each switch was reported on the cell: loaded, active, inactive.
    let states: Vec<LayerState> = rig.changes.iter().map(|change| change.state).collect();
    assert_eq!(
        states,
        [LayerState::Loaded, LayerState::Active, LayerState::Inactive].repeat(3)
    );
    assert!(rig
        .changes
        .iter()
        .all(|ch| ch.cell == c && ch.layer == NIGHT));
    assert_eq!(
        rig.layer_on,
        vec![
            CellLayerActivated {
                cell: c,
                layer: NIGHT
            };
            3
        ]
    );
    assert_eq!(
        rig.layer_off,
        vec![
            CellLayerDeactivated {
                cell: c,
                layer: NIGHT
            };
            3
        ]
    );
    assert!(rig.cells_off.is_empty());
}

/// WPART-24: a layer switched on over many ticks has its entity payload parsed once per
/// switch, not once a tick.
#[test]
fn a_layers_entity_payload_is_parsed_once_per_switch_on() {
    let c = cell(5, 9);
    let mut rig = Rig::new(&night_cell(c, 40, 60), 4);
    rig.want(c);
    rig.settle();
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert_eq!(rig.activation.counters().payloads_parsed, 1);
    for round in 1..=2u64 {
        rig.streamer.set_layer_state(NIGHT, LayerState::Active);
        let before = rig.tick;
        rig.settle();
        assert!(
            rig.tick - before >= 60 / 4,
            "the layer spawned over many ticks"
        );
        assert_eq!(rig.activation.layer_entities(c, NIGHT).len(), 60);
        assert_eq!(rig.activation.counters().payloads_parsed, 1 + round);
        rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
        rig.settle();
    }
}

#[test]
fn a_cell_requested_with_the_layer_on_comes_up_with_it_in_one_load() {
    let c = cell(2, 2);
    let mut rig = Rig::new(&night_cell(c, 6, 4), 2_000);
    rig.streamer.set_layer_loaded(NIGHT, true);
    assert_eq!(rig.streamer.layer_state(NIGHT), LayerState::Active);
    assert_eq!(
        rig.streamer.layer_states().collect::<Vec<_>>(),
        [(NIGHT, LayerState::Active)]
    );
    rig.want(c);
    rig.settle();
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Active);
    assert_eq!(rig.activation.entities(c).len(), 6);
    assert_eq!(rig.activation.layer_entities(c, NIGHT).len(), 4);
    // It came with the cell: counted there, with no layer switch.
    assert_eq!(rig.streamer.counters().requests, 2);
    assert_eq!(rig.streamer.layer_counters(), Default::default());
    assert!(rig.changes.is_empty());
    assert!(rig.layer_on.is_empty());

    // Switched off afterwards, it leaves as a diff like any other.
    let base: Vec<Entity> = rig.activation.entities(c).to_vec();
    rig.streamer.set_layer_loaded(NIGHT, false);
    rig.settle();
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert_eq!(rig.activation.entities(c), base.as_slice());
    assert_eq!(rig.activation.live_entities(), 6);
    assert_eq!(rig.streamer.layer_counters().deactivated, 1);
    assert_eq!(rig.reads_of(asset(c, ENTITIES, None)), 1);
}

#[test]
fn a_loaded_layer_is_staged_and_goes_live_without_another_read() {
    let c = cell(3, 3);
    let mut rig = Rig::new(&night_cell(c, 3, 4), 2_000);
    let night_asset = asset(c, ENTITIES, Some(NIGHT));
    rig.want(c);
    rig.settle();

    // Loaded: the bytes are read and nothing is live.
    rig.streamer.set_layer_state(NIGHT, LayerState::Loaded);
    rig.settle();
    assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Loaded);
    assert_eq!(rig.reads_of(night_asset), 1);
    assert_eq!(rig.activation.live_entities(), 3);

    // Active: live, from the staged bytes.
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Active);
    assert_eq!(
        rig.reads_of(night_asset),
        1,
        "no read between loaded and active"
    );
    assert_eq!(rig.activation.live_entities(), 7);

    // Back to loaded: the entities go and the layer's bytes (only) are read again.
    rig.streamer.set_layer_state(NIGHT, LayerState::Loaded);
    rig.settle();
    assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Loaded);
    assert_eq!(rig.activation.live_entities(), 3);
    assert_eq!(rig.reads_of(night_asset), 2);
    assert_eq!(rig.reads_of(asset(c, ENTITIES, None)), 1);

    // Inactive: dropped, with nothing to undo.
    let deactivated = rig.streamer.layer_counters().deactivated;
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    assert_eq!(
        rig.streamer.cell_layer_state(c, NIGHT),
        LayerState::Inactive
    );
    assert_eq!(rig.streamer.layer_counters().deactivated, deactivated);
    assert_eq!(rig.streamer.state(c), CellState::Active);

    // A cell requested while the layer is loaded stages it with the cell.
    let d = cell(8, 8);
    let mut rig = Rig::new(&night_cell(d, 2, 5), 2_000);
    rig.streamer.set_layer_state(NIGHT, LayerState::Loaded);
    rig.want(d);
    rig.settle();
    assert_eq!(rig.streamer.cell_layer_state(d, NIGHT), LayerState::Loaded);
    assert_eq!(rig.activation.live_entities(), 2);
    assert_eq!(rig.reads_of(asset(d, ENTITIES, Some(NIGHT))), 1);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    assert_eq!(rig.activation.live_entities(), 7);
    assert_eq!(rig.reads_of(asset(d, ENTITIES, Some(NIGHT))), 1);
    assert_eq!(rig.streamer.layer_counters().requests, 0);
}

#[test]
fn a_layer_the_cell_has_nothing_in_costs_nothing() {
    let c = cell(1, 1);
    let mut rig = Rig::new(&[(c, ENTITIES, None, layer_props(c, 0, 4))], 2_000);
    rig.want(c);
    rig.settle();
    let log = rig.io.log().len();
    for state in [LayerState::Active, LayerState::Loaded, LayerState::Inactive] {
        rig.streamer.set_layer_state(NIGHT, state);
        // A layer the manifest does not have at all is the same.
        rig.streamer.set_layer_state(DataLayerId(77), state);
        rig.settle();
        assert_eq!(
            rig.streamer.cell_layer_state(c, NIGHT),
            LayerState::Inactive
        );
    }
    assert_eq!(rig.io.log().len(), log);
    assert_eq!(rig.streamer.layer_counters(), Default::default());
    assert_eq!(rig.activation.live_entities(), 4);
}

/// Base props 0..4, and three layers that override prop 1: night (priority 10), winter (10,
/// higher id) and mission (20). Night also adds a prop of its own, which mission overrides.
fn override_cell(c: CellId) -> Vec<Payload> {
    let target = guid(c, 0, 1);
    let night_own = guid(c, 1, 0);
    vec![
        (c, ENTITIES, None, layer_props(c, 0, 4)),
        (
            c,
            ENTITIES,
            Some(NIGHT),
            props("night", &[(target, 100), (night_own, 150)]),
        ),
        (c, ENTITIES, Some(WINTER), props("winter", &[(target, 300)])),
        (
            c,
            ENTITIES,
            Some(MISSION),
            props("mission", &[(target, 200), (night_own, 250)]),
        ),
    ]
}

#[test]
fn an_override_changes_an_entity_of_the_cell_and_is_put_back() {
    let c = cell(6, 6);
    let mut rig = Rig::new(&override_cell(c), 2_000);
    rig.want(c);
    rig.settle();
    let target = rig.by_guid(guid(c, 0, 1)).unwrap();
    assert_eq!(
        (rig.prop(target).serial, rig.label(target).as_str()),
        (1, "layer 0")
    );

    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    // The same entity, with the layer's values; the layer's own prop is new.
    assert_eq!(rig.by_guid(guid(c, 0, 1)), Some(target));
    assert_eq!(
        (rig.prop(target).serial, rig.label(target).as_str()),
        (100, "night")
    );
    assert_eq!(rig.activation.overridden_entities(c), 1);
    assert_eq!(rig.activation.layer_entities(c, NIGHT).len(), 1);
    assert_eq!(rig.activation.live_entities(), 5);
    assert_eq!(rig.activation.counters().overrides_applied, 1);
    assert_eq!(rig.activation.counters().guids_already_live, 0);

    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    assert_eq!(
        (rig.prop(target).serial, rig.label(target).as_str()),
        (1, "layer 0")
    );
    assert_eq!(rig.activation.overridden_entities(c), 0);
    assert_eq!(rig.activation.counters().overrides_restored, 1);
    assert_eq!(rig.activation.live_entities(), 4);
    // The other base props were never touched.
    for i in [0, 2, 3] {
        let entity = rig.by_guid(guid(c, 0, i)).unwrap();
        assert_eq!(rig.prop(entity).serial, i as i32);
    }
}

/// Whatever order three overriding layers are switched on and off in, the entity shows the
/// highest one that is on: mission (20), then winter (10, id 3), then night (10, id 1), then
/// its own base value.
#[test]
fn the_highest_active_layer_wins_whatever_the_order_of_switches() {
    let c = cell(6, 7);
    let layers = [NIGHT, WINTER, MISSION];
    let expected = |on: &BTreeSet<DataLayerId>| {
        if on.contains(&MISSION) {
            (200, "mission")
        } else if on.contains(&WINTER) {
            (300, "winter")
        } else if on.contains(&NIGHT) {
            (100, "night")
        } else {
            (1, "layer 0")
        }
    };
    let mut rng = Rng::stream(0x1a7e_0001, StreamId(10));
    for round in 0..40 {
        let mut rig = Rig::new(&override_cell(c), 2_000);
        // Half the rounds start with some layers already on when the cell loads.
        let mut on = BTreeSet::new();
        if round % 2 == 0 {
            for layer in layers {
                if rng.range_u32(0..2) == 0 {
                    rig.streamer.set_layer_state(layer, LayerState::Active);
                    on.insert(layer);
                }
            }
        }
        rig.want(c);
        rig.settle();
        let target = rig.by_guid(guid(c, 0, 1)).unwrap();
        for _ in 0..12 {
            let (serial, label) = expected(&on);
            assert_eq!(
                (rig.prop(target).serial, rig.label(target).as_str()),
                (serial, label),
                "round {round}, on {on:?}"
            );
            // The prop night and mission both hold is there while either is on, and shows
            // mission's values while mission is, whichever came first.
            match rig.by_guid(guid(c, 1, 0)) {
                Some(shared) => {
                    let want = if on.contains(&MISSION) {
                        (250, "mission")
                    } else {
                        assert!(on.contains(&NIGHT), "round {round}, on {on:?}");
                        (150, "night")
                    };
                    assert_eq!(
                        (rig.prop(shared).serial, rig.label(shared).as_str()),
                        want,
                        "round {round}, on {on:?}"
                    );
                }
                None => assert!(
                    !on.contains(&NIGHT) && !on.contains(&MISSION),
                    "round {round}, on {on:?}"
                ),
            }
            let layer = layers[rng.range_u32(0..3) as usize];
            if !on.remove(&layer) {
                on.insert(layer);
            }
            rig.streamer.set_layer_state(
                layer,
                if on.contains(&layer) {
                    LayerState::Active
                } else {
                    LayerState::Inactive
                },
            );
            rig.settle();
        }
        // Everything off again: exactly the base content, as loaded.
        for layer in layers {
            rig.streamer.set_layer_state(layer, LayerState::Inactive);
        }
        rig.settle();
        assert_eq!(rig.activation.overridden_entities(c), 0);
        let live = rig.live();
        assert_eq!(live.len(), 4);
        for i in 0..4u32 {
            assert_eq!(
                live[&guid(c, 0, i)],
                (i as i32, Some("layer 0".to_string()))
            );
        }
        let counters = rig.activation.counters();
        assert_eq!(
            counters.entities_spawned - counters.entities_despawned,
            4,
            "round {round}"
        );
    }
}

/// WPART-36: an override adds a component its entity lacks, and the component goes again
/// when the layer does; with two layers that add it, it stays until the last one goes.
#[test]
fn an_override_adds_a_component_the_entity_lacks_and_takes_it_away() {
    let c = cell(5, 5);
    // A base entity with a prop and no label; the layers override both.
    let target = guid(c, 0, 0);
    let mut base = EntityPayloadBuilder::new();
    base.add_value(
        target,
        prop_path(),
        &Prop {
            serial: 7,
            height_m: 1.0,
        }
        .to_value(),
    );
    let payloads = vec![
        (c, ENTITIES, None, base.finish().unwrap()),
        (c, ENTITIES, Some(NIGHT), props("night", &[(target, 70)])),
        (
            c,
            ENTITIES,
            Some(MISSION),
            props("mission", &[(target, 80)]),
        ),
    ];
    let mut rig = Rig::new(&payloads, 2_000);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.want(c);
    rig.settle();
    let entity = rig.by_guid(target).unwrap();
    assert_eq!(rig.prop(entity).serial, 70);
    assert_eq!(rig.label(entity), "night", "added by the override");
    assert_eq!(rig.activation.counters().override_components_added, 1);

    // A second layer that has it too: the higher one's value, and it stays while either is
    // on, whichever goes first.
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.settle();
    assert_eq!(rig.label(entity), "mission");
    rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
    rig.settle();
    assert_eq!(rig.label(entity), "night");
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    assert_eq!(rig.label(entity), "mission");

    rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
    rig.settle();
    assert_eq!(rig.by_guid(target), Some(entity), "never spawned again");
    assert_eq!(rig.prop(entity).serial, 7);
    assert!(
        rig.world.get::<Label>(entity).is_none(),
        "taken away with the last layer that had it"
    );
    assert_eq!(rig.activation.overridden_entities(c), 0);
}

/// WPART-36: a layer that arrives below an entity's owner owns it from then on, and what
/// only the old owner had is added over it, as a fresh load with both layers gives.
#[test]
fn a_new_owner_below_gets_the_old_owners_extra_components_on_top() {
    let c = cell(5, 7);
    let shared = guid(c, 9, 0);
    // WINTER (priority 10, id 3) sits below MISSION (priority 20); WINTER's entity has no
    // label, MISSION's has one.
    let mut winter = EntityPayloadBuilder::new();
    winter.add_value(
        shared,
        prop_path(),
        &Prop {
            serial: 3,
            height_m: 1.5,
        }
        .to_value(),
    );
    let payloads = vec![
        (c, ENTITIES, None, layer_props(c, 0, 1)),
        (c, ENTITIES, Some(WINTER), winter.finish().unwrap()),
        (
            c,
            ENTITIES,
            Some(MISSION),
            props("mission", &[(shared, 20)]),
        ),
    ];
    let mut rig = Rig::new(&payloads, 2_000);
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.want(c);
    rig.settle();
    assert_eq!(rig.label(rig.by_guid(shared).unwrap()), "mission");
    rig.streamer.set_layer_state(WINTER, LayerState::Active);
    rig.settle();
    let entity = rig.by_guid(shared).unwrap();
    assert_eq!(rig.prop(entity).serial, 20);
    assert_eq!(rig.label(entity), "mission", "the old owner's label on top");
    assert_eq!(rig.layer_of(c, entity), Some(WINTER));

    let mut fresh = Rig::new(&payloads, 2_000);
    fresh.streamer.set_layer_state(MISSION, LayerState::Active);
    fresh.streamer.set_layer_state(WINTER, LayerState::Active);
    fresh.want(c);
    fresh.settle();
    assert_eq!(rig.live(), fresh.live());

    // MISSION goes: WINTER's entity as authored, with no label.
    rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
    rig.settle();
    let entity = rig.by_guid(shared).unwrap();
    assert_eq!(rig.prop(entity).serial, 3);
    assert!(rig.world.get::<Label>(entity).is_none());
    // And WINTER going while MISSION is on spawns MISSION's again, label and all.
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.settle();
    rig.streamer.set_layer_state(WINTER, LayerState::Inactive);
    rig.settle();
    let entity = rig.by_guid(shared).unwrap();
    assert_eq!(rig.prop(entity).serial, 20);
    assert_eq!(rig.label(entity), "mission");
}

#[test]
fn a_layer_does_not_override_an_entity_that_is_not_the_cells() {
    let c = cell(5, 6);
    let mut rig = Rig::new(&override_cell(c), 2_000);
    // The target is already live elsewhere (carried out of its cell, or persistent).
    let carried = rig.world.spawn();
    rig.world
        .assign_guid(carried, EntityGuid(guid(c, 0, 1)))
        .unwrap();
    rig.world
        .insert(
            carried,
            Prop {
                serial: -5,
                height_m: 0.0,
            },
        )
        .unwrap();
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.want(c);
    rig.settle();
    // Base skipped it, and so did the layer: the live one is kept as it is.
    assert_eq!(rig.prop(carried).serial, -5);
    assert_eq!(rig.activation.counters().guids_already_live, 2);
    assert_eq!(rig.activation.overridden_entities(c), 0);
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    assert!(rig.world.is_alive(carried));
    assert_eq!(rig.prop(carried).serial, -5);
}

#[test]
fn a_layer_switch_is_sliced_by_the_activation_budget() {
    let c = cell(7, 7);
    let d = cell(9, 7);
    let mut payloads = night_cell(c, 10, 50);
    payloads.extend(night_cell(d, 10, 50));
    let mut rig = Rig::new(&payloads, 8);
    rig.want(c);
    rig.want(d);
    rig.settle();
    assert_eq!(rig.activation.live_entities(), 20);

    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    let mut last = rig.activation.live_entities();
    let mut ticks = 0;
    while !(rig.streamer.layers_settled() && rig.io.outstanding() == 0) {
        rig.step();
        ticks += 1;
        let now = rig.activation.live_entities();
        assert!(now - last <= 8, "{} entities in one tick", now - last);
        last = now;
        assert!(ticks < 200);
    }
    assert_eq!(last, 120);
    assert!(
        ticks >= 100 / 8,
        "{ticks} ticks for 100 entities at 8 a tick"
    );

    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    while !rig.streamer.layers_settled() {
        rig.step();
        let now = rig.activation.live_entities();
        assert!(last - now <= 8, "{} entities gone in one tick", last - now);
        last = now;
    }
    assert_eq!(last, 20);
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert_eq!(rig.streamer.state(d), CellState::Active);
}

#[test]
fn switching_off_while_the_layer_is_coming_cancels_or_undoes_it() {
    let c = cell(2, 9);
    let mut rig = Rig::new(&night_cell(c, 4, 30), 5);
    let night_asset = asset(c, ENTITIES, Some(NIGHT));
    rig.want(c);
    rig.settle();

    // Off while the read is out: the read is cancelled.
    rig.io.set_latency(20, 0);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.run(3);
    assert_eq!(rig.io.outstanding(), 1);
    assert!(rig.streamer.in_flight_bytes() > 0);
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    assert_eq!(rig.io.outstanding(), 0);
    assert_eq!(rig.streamer.in_flight_bytes(), 0);
    assert_eq!(rig.streamer.layer_counters().cancelled, 1);
    // The ticket that was asked for the layer's asset is the one cancelled.
    let asked = rig.io.log().iter().find_map(|event| match event {
        IoEvent::Requested { ticket, asset, .. } if *asset == night_asset => Some(*ticket),
        _ => None,
    });
    assert!(rig
        .io
        .log()
        .iter()
        .any(|event| matches!(event, IoEvent::Cancelled { ticket, .. } if Some(*ticket) == asked)));
    assert_eq!(rig.activation.live_entities(), 4);

    // Off while it is activating, part done: the part is undone.
    rig.io.set_latency(0, 0);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    for _ in 0..200 {
        rig.step();
        if rig.activation.layer_entities(c, NIGHT).len() >= 10 {
            break;
        }
    }
    let part = rig.activation.layer_entities(c, NIGHT).len();
    assert!((10..30).contains(&part), "{part}");
    assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Loaded);
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    assert_eq!(rig.activation.live_entities(), 4);
    assert_eq!(
        rig.streamer.cell_layer_state(c, NIGHT),
        LayerState::Inactive
    );
    assert!(rig.layer_on.is_empty());
    assert!(rig.layer_off.is_empty());

    // And on again: it comes up whole.
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    assert_eq!(rig.activation.live_entities(), 34);
}

#[test]
fn a_failed_layer_read_is_retried_then_fails_until_switched_off_and_on() {
    let c = cell(3, 8);
    let mut rig = Rig::new(&night_cell(c, 4, 6), 2_000);
    let night_asset = asset(c, ENTITIES, Some(NIGHT));
    rig.want(c);
    rig.settle();

    // Two failures, then it loads: retried with a backoff, the cell untouched.
    rig.io.fail_next(night_asset, 2);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Active);
    assert_eq!(rig.reads_of(night_asset), 3);
    assert_eq!(rig.streamer.layer_counters().read_failures, 2);
    assert_eq!(rig.streamer.layer_counters().failed, 0);
    assert!(
        rig.tick >= 30 + 60,
        "the retries waited 30 then 60 ticks: {}",
        rig.tick
    );
    assert_eq!(rig.streamer.state(c), CellState::Active);

    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();

    // More failures than retries: the layer fails on this cell, and the cell stays.
    rig.io.fail_next(night_asset, 10);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    assert_eq!(
        rig.streamer.cell_layer_state(c, NIGHT),
        LayerState::Inactive
    );
    assert!(rig.streamer.layer_failure(c, NIGHT).is_some());
    assert_eq!(rig.streamer.layer_counters().failed, 1);
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert_eq!(rig.streamer.failure(c), None);
    assert_eq!(rig.activation.live_entities(), 4);
    let reads = rig.reads_of(night_asset);
    rig.run(500);
    assert_eq!(
        rig.reads_of(night_asset),
        reads,
        "a failed layer is not retried for ever"
    );

    // Off and on again tries again.
    rig.io.fail_next(night_asset, 0);
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    assert_eq!(rig.streamer.layer_failure(c, NIGHT), None);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Active);
    assert_eq!(rig.activation.live_entities(), 10);

    // A read that never comes back times out and is retried too.
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    rig.io.set_stalled(night_asset, true);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    let failures = rig.streamer.layer_counters().read_failures;
    rig.run(700);
    assert_eq!(
        rig.streamer.layer_counters().read_failures,
        failures + 1,
        "one timeout after 600 ticks"
    );
    rig.io.set_stalled(night_asset, false);
    rig.settle();
    assert_eq!(rig.streamer.cell_layer_state(c, NIGHT), LayerState::Active);
}

#[test]
fn a_layer_payload_that_does_not_decode_fails_the_layer_not_the_cell() {
    let c = cell(4, 4);
    let payloads = vec![
        (c, ENTITIES, None, layer_props(c, 0, 5)),
        (c, ENTITIES, Some(NIGHT), b"not a payload".to_vec()),
    ];
    let mut rig = Rig::new(&payloads, 2_000);
    rig.want(c);
    rig.settle();
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert_eq!(
        rig.streamer.cell_layer_state(c, NIGHT),
        LayerState::Inactive
    );
    let why = rig.streamer.layer_failure(c, NIGHT).unwrap();
    assert!(why.contains("failed to decode"), "{why}");
    assert_eq!(rig.activation.live_entities(), 5);
    assert_eq!(rig.streamer.layer_counters().failed, 1);
    assert_eq!(rig.streamer.layer_counters().activated, 0);
}

#[test]
fn a_cell_that_goes_takes_its_layers_with_it() {
    let c = cell(6, 2);
    let mut rig = Rig::new(&override_cell(c), 3);
    for layer in [NIGHT, MISSION] {
        rig.streamer.set_layer_state(layer, LayerState::Active);
    }
    rig.want(c);
    rig.settle();
    assert_eq!(rig.activation.live_entities(), 5);
    assert_eq!(rig.activation.overridden_entities(c), 2);

    // A layer arrives after the cell was active, and a read for another is still out.
    rig.streamer.set_layer_state(WINTER, LayerState::Active);
    rig.io.set_latency(50, 0);
    rig.run(2);
    assert_eq!(rig.io.outstanding(), 1);

    rig.streamer.set_wanted(c, false, None);
    for _ in 0..50 {
        rig.step();
    }
    assert_eq!(rig.streamer.state(c), CellState::Unloaded);
    assert_eq!(
        rig.io.outstanding(),
        0,
        "the layer's read went with the cell"
    );
    assert_eq!(rig.activation.live_entities(), 0);
    assert_eq!(rig.activation.overridden_entities(c), 0);
    for g in [guid(c, 0, 0), guid(c, 0, 1), guid(c, 1, 0)] {
        assert!(rig.by_guid(g).is_none());
    }
    let counters = rig.activation.counters();
    assert_eq!(counters.entities_spawned, counters.entities_despawned);
    assert_eq!(rig.cells_off.len(), 1);
    assert_eq!(
        rig.streamer.cell_layer_state(c, NIGHT),
        LayerState::Inactive
    );

    // Wanted again, it comes back with the layers as they are now set.
    rig.io.set_latency(0, 0);
    rig.want(c);
    rig.settle();
    let target = rig.by_guid(guid(c, 0, 1)).unwrap();
    assert_eq!(rig.label(target), "mission");
    assert_eq!(rig.activation.live_entities(), 5);
}

// ---------- Payload kinds ----------

/// A payload kind that records its callbacks.
struct Recorder {
    log: Arc<Mutex<Vec<String>>>,
    layered: bool,
}

impl CellPayloadKind for Recorder {
    fn name(&self) -> &'static str {
        "nav"
    }

    fn server_relevant(&self) -> bool {
        true
    }

    fn on_loaded(
        &mut self,
        _cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        self.log.lock().unwrap().push(format!(
            "loaded {:?} {}",
            layer.map(|l| l.0),
            String::from_utf8_lossy(bytes)
        ));
        Ok(())
    }

    fn on_activate(&mut self, _cell: CellId, _world: &mut World) {
        self.log.lock().unwrap().push("activate".to_string());
    }

    fn on_deactivate(&mut self, _cell: CellId, _world: &mut World) {
        self.log.lock().unwrap().push("deactivate".to_string());
    }

    fn on_unloaded(&mut self, _cell: CellId, _world: &mut World) {
        self.log.lock().unwrap().push("unloaded".to_string());
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        if self.layered {
            self.log
                .lock()
                .unwrap()
                .push(format!("layer activate {}", layer.0));
        } else {
            self.on_activate(cell, world);
        }
    }

    fn on_layer_deactivate(&mut self, _cell: CellId, layer: DataLayerId, _world: &mut World) {
        if self.layered {
            self.log
                .lock()
                .unwrap()
                .push(format!("layer deactivate {}", layer.0));
        }
    }

    fn on_layer_unloaded(&mut self, _cell: CellId, layer: DataLayerId, _world: &mut World) {
        if self.layered {
            self.log
                .lock()
                .unwrap()
                .push(format!("layer unloaded {}", layer.0));
        }
    }
}

#[test]
fn a_payload_kind_is_told_when_a_layer_comes_and_goes_on_a_live_cell() {
    let c = cell(1, 5);
    let payloads = vec![
        (c, NAV, None, b"base".to_vec()),
        (c, ENTITIES, None, layer_props(c, 0, 2)),
        (c, NAV, Some(NIGHT), b"night".to_vec()),
        (c, ENTITIES, Some(NIGHT), layer_props(c, 1, 2)),
    ];
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut rig = Rig::new(&payloads, 2_000);
    rig.activation
        .register_payload_kind(Box::new(Recorder {
            log: log.clone(),
            layered: true,
        }))
        .unwrap();
    rig.want(c);
    rig.settle();
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    rig.streamer.set_wanted(c, false, None);
    rig.run(20);
    assert_eq!(
        *log.lock().unwrap(),
        [
            "loaded None base",
            "activate",
            "loaded Some(1) night",
            "layer activate 1",
            "layer deactivate 1",
            "layer unloaded 1",
            "loaded Some(1) night",
            "layer activate 1",
            // The whole cell goes: the cell callbacks cover its layers.
            "deactivate",
            "unloaded",
        ]
    );

    // A layer that comes with the cell is staged and activated with it, and still leaves
    // through the layer callbacks.
    log.lock().unwrap().clear();
    let mut rig = Rig::new(&payloads, 2_000);
    rig.activation
        .register_payload_kind(Box::new(Recorder {
            log: log.clone(),
            layered: true,
        }))
        .unwrap();
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.want(c);
    rig.settle();
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "loaded None base",
            "loaded Some(1) night",
            "activate",
            "layer deactivate 1",
            "layer unloaded 1",
        ]
    );

    // A kind that does not implement the layer callbacks gets `on_activate` for the new data.
    log.lock().unwrap().clear();
    let mut rig = Rig::new(&payloads, 2_000);
    rig.activation
        .register_payload_kind(Box::new(Recorder {
            log: log.clone(),
            layered: false,
        }))
        .unwrap();
    rig.want(c);
    rig.settle();
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "loaded None base",
            "activate",
            "loaded Some(1) night",
            "activate"
        ]
    );
}

// ---------- A diff gives what a load gives ----------

/// The content of the soak: `cells` cells, each with base props and props in each layer;
/// each layer overrides a base prop of its cell and shares one prop with the other layers.
fn soak_payloads(cells: &[CellId]) -> Vec<Payload> {
    let mut payloads = Vec::new();
    for (n, c) in cells.iter().enumerate() {
        let base = 3 + (n as u32 % 4);
        // Base prop 0 has no label, and no WINTER entity has one, so overrides add labels and
        // take them away again (WPART-36).
        let base_entities: Vec<(u64, i32)> =
            (0..base).map(|i| (guid(*c, 0, i), i as i32)).collect();
        let unlabelled = guid(*c, 0, 0);
        payloads.push((
            *c,
            ENTITIES,
            None,
            props_labelled("layer 0", &base_entities, |g| g != unlabelled),
        ));
        for (l, layer) in [NIGHT, MISSION, WINTER].into_iter().enumerate() {
            // Not every cell has every layer.
            if (n + l) % 3 == 2 {
                continue;
            }
            let mut entities: Vec<(u64, i32)> = (0..2 + l as u32)
                .map(|i| (guid(*c, layer.0, i), (layer.0 * 1000 + i) as i32))
                .collect();
            // An override of base prop `l`.
            entities.push((guid(*c, 0, l as u32), (layer.0 * 1000 + 900) as i32));
            // A prop every layer of the cell holds: it exists while any of them is on and
            // shows the highest one's values.
            entities.push((guid(*c, 9, 0), (layer.0 * 1000 + 800) as i32));
            payloads.push((
                *c,
                ENTITIES,
                Some(layer),
                props_labelled(&format!("layer {}", layer.0), &entities, |_| {
                    layer != WINTER
                }),
            ));
        }
    }
    payloads
}

/// Property: after any sequence of cells coming and going and layers switching between all
/// three states, on slow, jittery, failing IO with a small activation slice, what is live is
/// exactly what a fresh load of the same cells with the same layer states gives. A cell that
/// stays wanted never leaves `Active` because a layer changed.
#[test]
fn random_layer_switches_end_where_a_fresh_load_does() {
    let cells: Vec<CellId> = (0..9).map(|i| cell(10 + i % 3, 20 + i / 3)).collect();
    let payloads = soak_payloads(&cells);
    let layers = [NIGHT, MISSION, WINTER];
    let states = [LayerState::Inactive, LayerState::Loaded, LayerState::Active];
    // What the runs did, summed, so the property is known not to be vacuous.
    let mut done = [0u64; 7];
    for seed in 0..60u64 {
        let mut rng = Rng::stream(0x1a7e_5000 + seed, StreamId(11));
        let mut rig = Rig::new(&payloads, 4 + (seed % 5) as u32);
        rig.io.set_latency(1 + (seed % 4) as u32, 6);
        let mut wanted: BTreeSet<CellId> = BTreeSet::new();
        let mut set: BTreeMap<DataLayerId, LayerState> = BTreeMap::new();
        for step in 0..150 {
            match rng.range_u32(0..10) {
                0..=2 => {
                    let c = cells[rng.range_u32(0..cells.len() as u32) as usize];
                    let want = !wanted.remove(&c);
                    if want {
                        wanted.insert(c);
                    }
                    rig.streamer.set_wanted(c, want, None);
                }
                3..=6 => {
                    let layer = layers[rng.range_u32(0..3) as usize];
                    let state = states[rng.range_u32(0..3) as usize];
                    set.insert(layer, state);
                    rig.streamer.set_layer_state(layer, state);
                }
                7 => {
                    let (c, kind, layer, _) =
                        &payloads[rng.range_u32(0..payloads.len() as u32) as usize];
                    rig.io.fail_next(asset(*c, *kind, *layer), 1);
                }
                _ => {}
            }
            let before: BTreeSet<CellId> = rig.streamer.cells_in_state(CellState::Active).collect();
            let mark = rig.transitions.len();
            rig.step();
            // A cell that was active and is still wanted is still active: layer work never
            // sends a cell round its lifecycle.
            for (c, from, _) in &rig.transitions[mark..] {
                if *from == CellState::Active {
                    assert!(before.contains(c));
                    assert!(!rig.streamer.is_wanted(*c), "seed {seed} step {step}");
                }
            }
            // No guid is live twice at any tick.
            rig.live();
        }
        // Let everything finish.
        rig.io.set_latency(0, 0);
        for _ in 0..3_000 {
            rig.step();
            let resting = rig.streamer.layers_settled()
                && rig.io.outstanding() == 0
                && cells.iter().all(|c| {
                    rig.streamer.state(*c)
                        == if wanted.contains(c) {
                            CellState::Active
                        } else {
                            CellState::Unloaded
                        }
                });
            if resting {
                break;
            }
        }
        for c in &cells {
            assert_eq!(
                rig.streamer.state(*c) == CellState::Active,
                wanted.contains(c),
                "seed {seed}"
            );
        }

        // The same end state, loaded fresh.
        let mut fresh = Rig::new(&payloads, 2_000);
        for (layer, state) in &set {
            fresh.streamer.set_layer_state(*layer, *state);
        }
        for c in &wanted {
            fresh.want(*c);
        }
        fresh.settle();
        assert_eq!(rig.live(), fresh.live(), "seed {seed}");
        for c in &wanted {
            for layer in layers {
                assert_eq!(
                    rig.streamer.cell_layer_state(*c, layer),
                    fresh.streamer.cell_layer_state(*c, layer),
                    "seed {seed} {c} layer {}",
                    layer.0
                );
            }
            assert_eq!(
                rig.activation.overridden_entities(*c),
                fresh.activation.overridden_entities(*c)
            );
        }
        // Nothing leaked: what was spawned and is not live was despawned.
        let counters = rig.activation.counters();
        assert_eq!(
            counters.entities_spawned - counters.entities_despawned,
            rig.activation.live_entities() as u64
        );
        let layer_counters = rig.streamer.layer_counters();
        for (sum, value) in done.iter_mut().zip([
            layer_counters.activated,
            layer_counters.deactivated,
            layer_counters.cancelled,
            layer_counters.read_failures,
            counters.overrides_applied,
            counters.overrides_restored,
            counters.override_components_added,
        ]) {
            *sum += value;
        }
    }
    eprintln!("soak totals: {done:?}");
    assert!(done.iter().all(|count| *count > 50), "{done:?}");
}

#[test]
fn the_same_seed_gives_the_same_layer_changes() {
    let cells: Vec<CellId> = (0..6).map(|i| cell(30 + i, 30)).collect();
    let payloads = soak_payloads(&cells);
    let run = || {
        let mut rig = Rig::new(&payloads, 3);
        rig.io.set_latency(2, 5);
        let mut rng = Rng::stream(0x1a7e_7777, StreamId(12));
        for c in &cells {
            rig.want(*c);
        }
        for _ in 0..200 {
            if rng.range_u32(0..4) == 0 {
                let layer = [NIGHT, MISSION, WINTER][rng.range_u32(0..3) as usize];
                let state = [LayerState::Inactive, LayerState::Loaded, LayerState::Active]
                    [rng.range_u32(0..3) as usize];
                rig.streamer.set_layer_state(layer, state);
            }
            rig.step();
        }
        (rig.changes.clone(), rig.live())
    };
    let (changes, live) = run();
    assert!(changes.len() > 20, "{} changes", changes.len());
    assert_eq!(run(), (changes, live));
}

// ---------- The partition ----------

#[test]
fn the_partition_switches_layers_by_condition_around_a_source() {
    let c = cell(40, 40);
    let (manifest, mut io) = world_of(&night_cell(c, 8, 3));
    let centre = c.bounds(manifest.grid()).center();
    let mut partition = WorldPartition::new(
        manifest,
        PartitionRole::Client,
        PlannerConfig::default(),
        StreamConfig::default(),
    );
    // A table for another world is refused; the right one is taken.
    let wrong = DataLayerTable::new(
        PartitionRole::Client,
        vec![layer(NIGHT, "night", 0, LayerCondition::Manual)],
    )
    .unwrap();
    assert!(matches!(
        partition.set_layer_table(wrong),
        Err(WorldError::BadLayers(_))
    ));
    partition
        .set_layer_table(table(PartitionRole::Client))
        .unwrap();
    assert_eq!(partition.layers().by_name("night").unwrap().id, NIGHT);

    let mut world = new_world();
    let source = world.spawn();
    world
        .insert(
            source,
            StreamingSource::new(
                WorldPos(DVec3::new(centre.0.x, 0.0, centre.0.z)),
                SourcePriority::Player,
            ),
        )
        .unwrap();

    let mut tick = 0u64;
    let mut run = |partition: &mut WorldPartition, world: &mut World, hour: f32, ticks: u32| {
        for _ in 0..ticks {
            tick += 1;
            io.set_tick(tick);
            partition.evaluate_layers(tick, &context(hour, 0, &[]));
            partition.update(tick, world, &mut io);
        }
    };

    // Noon: the cell is active with its base content.
    run(&mut partition, &mut world, 12.0, 20);
    assert_eq!(partition.cell_state(c), CellState::Active);
    assert!(partition.layers_settled());
    assert_eq!(partition.layer_state(NIGHT), LayerState::Inactive);
    assert_eq!(partition.activation().live_entities(), 8);
    let base: Vec<Entity> = partition.activation().entities(c).to_vec();

    // Night falls: the layer arrives on the active cell.
    run(&mut partition, &mut world, 21.0, 1);
    assert_eq!(partition.layer_state(NIGHT), LayerState::Active);
    run(&mut partition, &mut world, 21.0, 20);
    assert!(partition.layers_settled());
    assert_eq!(partition.activation().live_entities(), 11);
    assert_eq!(
        partition.streamer().cell_layer_state(c, NIGHT),
        LayerState::Active
    );

    // Morning: it leaves, and the base is the same entities.
    run(&mut partition, &mut world, 7.0, 20);
    assert!(partition.layers_settled());
    assert_eq!(partition.activation().live_entities(), 8);
    assert_eq!(partition.activation().entities(c), base.as_slice());
    assert_eq!(partition.streamer().counters().activated, 1);
    assert_eq!(partition.streamer().counters().deactivated, 0);

    // By hand, against the condition, until the override is cleared.
    partition
        .set_layer_state(NIGHT, LayerState::Active, 1_000)
        .unwrap();
    run(&mut partition, &mut world, 12.0, 20);
    assert_eq!(partition.activation().live_entities(), 11);
    partition.layers_mut().clear_override(NIGHT);
    run(&mut partition, &mut world, 12.0, 20);
    assert_eq!(partition.activation().live_entities(), 8);

    // The mission layer is replicated: only the server's message switches it on a client.
    assert!(partition
        .set_layer_state(MISSION, LayerState::Active, 1_000)
        .is_err());
    assert!(partition.layers_mut().apply_message(LayerStateMsg {
        layer: MISSION,
        state: LayerState::Active,
        tick: 1_000,
    }));
    run(&mut partition, &mut world, 12.0, 5);
    assert_eq!(
        partition.streamer().layer_state(MISSION),
        LayerState::Active
    );
}

// ---------- The kernel plugin (WTHR-15) ----------

#[test]
fn the_plugin_evaluates_layers_from_the_worlds_context() {
    use euc_kernel::{App, AppDesc, AppMode};
    use euc_world::{CellIo, WorldPartitionPlugin};

    let (manifest, io) = world_of(&[]);
    let mut partition = WorldPartition::new(
        manifest,
        PartitionRole::Server,
        PlannerConfig::default(),
        StreamConfig::default(),
    );
    partition
        .set_layer_table(table(PartitionRole::Server))
        .unwrap();
    let partition = Arc::new(Mutex::new(partition));
    let world = Arc::new(Mutex::new(new_world()));
    let io: Arc<Mutex<dyn CellIo + Send>> = Arc::new(Mutex::new(io));
    let mut app = App::new(AppDesc {
        mode: AppMode::Test,
        workers: Some(1),
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(&WorldPartitionPlugin::new(
        Arc::clone(&world),
        Arc::clone(&partition),
        io,
    ))
    .unwrap();
    let states = |partition: &Arc<Mutex<WorldPartition>>| {
        let partition = partition.lock().unwrap();
        [NIGHT, MISSION].map(|layer| partition.layer_state(layer))
    };

    // No context in the world: the conditions are not evaluated and nothing changes.
    app.step_ticks(3);
    assert_eq!(states(&partition), [LayerState::Inactive; 2]);
    let revision = partition.lock().unwrap().layers().revision();

    // A context at 22:00 with a mission flag: both layers come on in the next tick.
    world
        .lock()
        .unwrap()
        .insert_resource(context(22.0, 0, &["heist"]));
    app.step_ticks(1);
    assert_eq!(states(&partition), [LayerState::Active; 2]);
    assert!(partition.lock().unwrap().layers().revision() > revision);
    // The partition's streamer has the new states from the same tick's update.
    assert_eq!(
        partition.lock().unwrap().streamer().layer_state(NIGHT),
        LayerState::Active
    );

    // The context changes in place: the layers follow on the next tick.
    world
        .lock()
        .unwrap()
        .resource_mut::<LayerContext>()
        .unwrap()
        .hour = 12.0;
    app.step_ticks(1);
    assert_eq!(
        states(&partition),
        [LayerState::Inactive, LayerState::Active]
    );

    // The context is taken away: the layers stay as they were left.
    world.lock().unwrap().remove_resource::<LayerContext>();
    let revision = partition.lock().unwrap().layers().revision();
    app.step_ticks(3);
    assert_eq!(
        states(&partition),
        [LayerState::Inactive, LayerState::Active]
    );
    assert_eq!(partition.lock().unwrap().layers().revision(), revision);
}
