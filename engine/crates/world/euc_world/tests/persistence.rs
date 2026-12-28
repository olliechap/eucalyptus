//! WPART-13's gates: what the player changed in a cell is still there after the cell unloads
//! and loads again, a cell nobody touched leaves nothing, and a delta has one encoding.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, EntityGuid, World, WorldDesc};
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_reflect::{FromReflect, Patch, PatchOp, Path, Reflect, Value, VERSIONED_MAGIC};
use euc_world::{
    payload_kind_hash, Activation, CellDelta, CellDeltas, CellId, CellState, CellStreamer,
    DataLayerId, DataLayerKind, GridDesc, InstanceTransform, LayerState, ManifestLayer,
    PartitionRole, PayloadRecord, PlannerConfig, ScriptedIo, SharedDelta, SourcePriority,
    StreamConfig, StreamingSource, WorldError, WorldManifest, WorldPartition, CELL_DELTA_TYPE_PATH,
    CELL_DELTA_VERSION, ENTITIES_KIND, INSTANCES_KIND, LEVEL_KIND,
};
use euc_world_cook::{
    check_instances, EntityPayloadBuilder, InstanceDesc, InstanceListBuilder, LevelBuilder,
    ManifestBuilder,
};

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

/// Where something is, as a game's transform would hold it: `f64`, in the world.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Pos {
    x: f64,
    y: f64,
    z: f64,
}

impl Component for Pos {}

/// A marker the game adds in play.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Tag {
    note: i32,
}

impl Component for Tag {}

/// Something relative to the local origin, which must never reach a delta.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct LocalCache {
    local_x: f32,
}

impl Component for LocalCache {}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);
const INSTANCES: u64 = payload_kind_hash(INSTANCES_KIND);
const LEVEL: u64 = payload_kind_hash(LEVEL_KIND);
const NIGHT: DataLayerId = DataLayerId(1);
const HUT: AssetId = AssetId(0x1001);

fn prop_path() -> &'static str {
    Prop::type_info().path
}

fn label_path() -> &'static str {
    Label::type_info().path
}

fn pos_path() -> &'static str {
    Pos::type_info().path
}

fn tag_path() -> &'static str {
    Tag::type_info().path
}

fn cache_path() -> &'static str {
    LocalCache::type_info().path
}

fn new_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Prop>();
    world.register_reflect::<Label>();
    world.register_reflect::<Pos>();
    world.register_reflect::<Tag>();
    world.register_reflect::<LocalCache>();
    world
}

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).unwrap()
}

/// Guids of a cell's entities: unique across cells and layers. Layer 0 is base content.
fn guid(c: CellId, layer: u32, index: u32) -> u64 {
    (u64::from(c.y()) << 44)
        | (u64::from(c.x()) << 28)
        | (u64::from(layer) << 20)
        | u64::from(index + 1)
}

fn authored_prop(index: u32) -> Prop {
    Prop {
        serial: index as i32,
        height_m: index as f32 * 0.5,
    }
}

fn authored_label(c: CellId, index: u32) -> Option<String> {
    index.is_multiple_of(3).then(|| format!("{c} #{index}"))
}

/// `count` props for the base content of `c`; every third one also has a label.
fn props(c: CellId, count: u32) -> Vec<u8> {
    let mut builder = EntityPayloadBuilder::new();
    for i in 0..count {
        builder.add_value(guid(c, 0, i), prop_path(), &authored_prop(i).to_value());
        if let Some(text) = authored_label(c, i) {
            builder.add_value(guid(c, 0, i), label_path(), &Label { text }.to_value());
        }
    }
    builder.finish().unwrap()
}

type Payload = (CellId, u64, Option<DataLayerId>, AssetId, Vec<u8>);

fn asset(c: CellId, kind: u64, layer: Option<DataLayerId>) -> AssetId {
    let layer = layer.map_or(0, |l| u128::from(l.0) + 1);
    AssetId((u128::from(kind) << 64) ^ (layer << 60) | (u128::from(c.to_bits()) << 1) | 1)
}

fn entities_of(c: CellId, layer: Option<DataLayerId>, bytes: Vec<u8>) -> Payload {
    (c, ENTITIES, layer, asset(c, ENTITIES, layer), bytes)
}

fn world_of(payloads: &[Payload]) -> (WorldManifest, ScriptedIo) {
    let mut builder = ManifestBuilder::new(GridDesc::default());
    builder.add_layer(ManifestLayer {
        id: NIGHT,
        kind: DataLayerKind::TimeOfDay,
        priority: 10,
        replicated: false,
    });
    let mut io = ScriptedIo::new(3);
    for (c, kind, layer, asset, bytes) in payloads {
        builder.add_payload(
            *c,
            PayloadRecord {
                kind: *kind,
                layer: *layer,
                asset: *asset,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        io.insert(*asset, 0, bytes.clone());
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

/// The placer a game registers for its position: a level's local position becomes a world
/// position.
fn place_pos(value: &mut Value, transform: &InstanceTransform) -> Result<(), String> {
    let local = Pos::from_value(value).map_err(|err| err.to_string())?;
    let world = transform.point(DVec3::new(local.x, local.y, local.z));
    *value = Pos {
        x: world.0.x,
        y: world.0.y,
        z: world.0.z,
    }
    .to_value();
    Ok(())
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    /// A rig with persistence on.
    fn new(payloads: &[Payload], slice: u32) -> Self {
        let mut rig = Self::without_persistence(payloads, slice);
        rig.activation.enable_persistence().unwrap();
        rig
    }

    fn without_persistence(payloads: &[Payload], slice: u32) -> Self {
        let (manifest, io) = world_of(payloads);
        let mut activation = Activation::new(PartitionRole::Client);
        for layer in manifest.layers() {
            activation.set_layer_priority(layer.id, layer.priority);
        }
        activation
            .register_instance_placer(pos_path(), Box::new(place_pos))
            .unwrap();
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

    /// Runs until every cell is `Active` or `Unloaded`, as it is wanted or not.
    fn settle(&mut self, cells: &[CellId]) {
        for _ in 0..400 {
            self.step();
            if cells.iter().all(|c| {
                matches!(
                    self.streamer.state(*c),
                    CellState::Active | CellState::Unloaded
                )
            }) && self.streamer.layers_settled()
            {
                // One more tick, so a cell just asked to change has started.
                self.step();
                if cells.iter().all(|c| {
                    matches!(
                        self.streamer.state(*c),
                        CellState::Active | CellState::Unloaded
                    )
                }) && self.streamer.layers_settled()
                {
                    return;
                }
            }
        }
        panic!("the cells never settled");
    }

    fn load(&mut self, c: CellId) {
        self.streamer.set_wanted(c, true, None);
        self.settle(&[c]);
        assert_eq!(self.streamer.state(c), CellState::Active);
    }

    fn unload(&mut self, c: CellId) {
        self.streamer.set_wanted(c, false, None);
        self.settle(&[c]);
        assert_eq!(self.streamer.state(c), CellState::Unloaded);
    }

    /// Unloads and loads `c` again.
    fn cycle(&mut self, c: CellId) {
        self.unload(c);
        self.load(c);
    }

    fn by_guid(&self, guid: u64) -> Option<Entity> {
        self.world.guid_entity(EntityGuid(guid))
    }

    fn entity(&self, guid: u64) -> Entity {
        self.by_guid(guid).unwrap()
    }

    fn prop(&self, guid: u64) -> Prop {
        *self.world.get::<Prop>(self.entity(guid)).unwrap()
    }

    fn label(&self, guid: u64) -> Option<String> {
        self.world
            .get::<Label>(self.entity(guid))
            .map(|label| label.text.clone())
    }

    fn set_serial(&mut self, guid: u64, serial: i32) {
        let entity = self.entity(guid);
        self.world.get_mut::<Prop>(entity).unwrap().serial = serial;
    }

    fn destroy(&mut self, guid: u64) {
        let entity = self.entity(guid);
        self.world.despawn(entity).unwrap();
    }

    fn deltas(&self) -> CellDeltas {
        self.activation.capture_deltas(&self.world)
    }
}

fn set_field(field: &str, value: Value) -> Patch {
    Patch::new(vec![PatchOp::Set {
        path: Path::root().field(field),
        value,
    }])
}

// ---------- The delta and its bytes ----------

/// A delta with something of everything.
fn sample_delta() -> CellDelta {
    let mut delta = CellDelta::default();
    delta.removed.insert(EntityGuid(0x30));
    delta.removed.insert(EntityGuid(0x07));
    delta.changed.insert(
        EntityGuid(0x21),
        BTreeMap::from([
            (prop_path().to_string(), set_field("serial", Value::I32(77))),
            (
                label_path().to_string(),
                set_field("text", Value::Str("open".into())),
            ),
        ]),
    );
    delta.changed.insert(
        EntityGuid(0x09),
        BTreeMap::from([(
            pos_path().to_string(),
            set_field("x", Value::F64(123_456.789_012_345)),
        )]),
    );
    delta.added.insert(
        EntityGuid(0x8000_0000_0000_0042),
        BTreeMap::from([
            (
                prop_path().to_string(),
                Prop {
                    serial: 5,
                    height_m: 1.5,
                }
                .to_value(),
            ),
            (
                pos_path().to_string(),
                Pos {
                    x: 1.0,
                    y: 2.0,
                    z: -30_000.25,
                }
                .to_value(),
            ),
        ]),
    );
    delta.added.insert(EntityGuid(0x30), BTreeMap::new());
    delta
}

#[test]
fn a_delta_reads_back_what_was_written() {
    let delta = sample_delta();
    assert!(delta.problem().is_none());
    let bytes = delta.encode().unwrap();
    assert_eq!(bytes[..4], VERSIONED_MAGIC);
    assert_eq!(CellDelta::decode(&bytes).unwrap(), delta);
    // The header names the type and its version, which is what a migration keys on.
    let path = CELL_DELTA_TYPE_PATH.as_bytes();
    let at = bytes
        .windows(path.len())
        .position(|window| window == path)
        .unwrap();
    assert_eq!(
        bytes[at + path.len()..at + path.len() + 2],
        CELL_DELTA_VERSION.to_le_bytes()
    );
    // Nothing is something too.
    let empty = CellDelta::default();
    assert!(empty.is_empty());
    assert_eq!(CellDelta::decode(&empty.encode().unwrap()).unwrap(), empty);
    assert!(!delta.is_empty());
}

#[test]
fn the_delta_bytes_do_not_depend_on_the_order_it_was_built_in() {
    let delta = sample_delta();
    // The same content, put in backwards.
    let mut again = CellDelta::default();
    for (guid, values) in delta.added.iter().rev() {
        let mut map = BTreeMap::new();
        for (path, value) in values.iter().rev() {
            map.insert(path.clone(), value.clone());
        }
        again.added.insert(*guid, map);
    }
    for (guid, patches) in delta.changed.iter().rev() {
        let mut map = BTreeMap::new();
        for (path, patch) in patches.iter().rev() {
            map.insert(path.clone(), patch.clone());
        }
        again.changed.insert(*guid, map);
    }
    for guid in delta.removed.iter().rev() {
        again.removed.insert(*guid);
    }
    assert_eq!(again, delta);
    assert_eq!(again.encode().unwrap(), delta.encode().unwrap());
}

#[test]
fn a_malformed_delta_is_refused() {
    let refused = |delta: &CellDelta| {
        assert!(delta.problem().is_some());
        assert!(matches!(delta.encode(), Err(WorldError::BadDelta(_))));
    };
    let mut zero = CellDelta::default();
    zero.removed.insert(EntityGuid(0));
    refused(&zero);

    let mut both = sample_delta();
    both.removed.insert(EntityGuid(0x21));
    refused(&both);

    let mut twice = sample_delta();
    twice.added.insert(EntityGuid(0x09), BTreeMap::new());
    refused(&twice);

    let mut hollow = sample_delta();
    hollow.changed.insert(EntityGuid(0x55), BTreeMap::new());
    refused(&hollow);

    let mut idle = sample_delta();
    idle.changed.insert(
        EntityGuid(0x55),
        BTreeMap::from([(prop_path().to_string(), Patch::default())]),
    );
    refused(&idle);

    let mut nameless = sample_delta();
    nameless.changed.insert(
        EntityGuid(0x55),
        BTreeMap::from([(String::new(), set_field("serial", Value::I32(1)))]),
    );
    refused(&nameless);

    // And the store refuses to load one.
    let mut deltas = CellDeltas::new();
    deltas.set(cell(1, 1), both);
    let mut activation = Activation::new(PartitionRole::Client);
    assert!(matches!(
        activation.load_deltas(deltas),
        Err(WorldError::BadDelta(_))
    ));
    let mut unplaced = CellDeltas::new();
    unplaced.unplaced.insert(EntityGuid(0));
    assert!(activation.load_deltas(unplaced).is_err());
}

/// WPART-36: removed components are part of the delta's one encoding, at version 2, and a
/// delta that removes a component it also patches, or from an entity it removes or adds, is
/// refused.
#[test]
fn removed_components_read_back_and_bad_ones_are_refused() {
    let mut delta = sample_delta();
    delta
        .removed_components
        .insert(EntityGuid(0x21), BTreeSet::from([pos_path().to_string()]));
    delta.removed_components.insert(
        EntityGuid(0x0b),
        BTreeSet::from([label_path().to_string(), prop_path().to_string()]),
    );
    assert!(delta.problem().is_none());
    assert_eq!(CELL_DELTA_VERSION, 2);
    let bytes = delta.encode().unwrap();
    assert_eq!(CellDelta::decode(&bytes).unwrap(), delta);
    let only = CellDelta {
        removed_components: BTreeMap::from([(
            EntityGuid(0x44),
            BTreeSet::from([label_path().to_string()]),
        )]),
        ..CellDelta::default()
    };
    assert!(!only.is_empty());
    assert_eq!(CellDelta::decode(&only.encode().unwrap()).unwrap(), only);

    let refused = |delta: &CellDelta| {
        assert!(delta.problem().is_some(), "{delta:?}");
        assert!(matches!(delta.encode(), Err(WorldError::BadDelta(_))));
    };
    for (guid, path) in [
        // Removed whole.
        (0x30, label_path()),
        // Adopted.
        (0x8000_0000_0000_0042, label_path()),
        // Patched as well.
        (0x21, prop_path()),
        // Guid 0.
        (0, label_path()),
        // No path.
        (0x55, ""),
    ] {
        let mut bad = sample_delta();
        bad.removed_components
            .insert(EntityGuid(guid), BTreeSet::from([path.to_string()]));
        refused(&bad);
    }
    let mut hollow = sample_delta();
    hollow
        .removed_components
        .insert(EntityGuid(0x55), BTreeSet::new());
    refused(&hollow);
}

#[test]
fn a_delta_from_a_newer_build_is_refused() {
    let mut bytes = sample_delta().encode().unwrap();
    let path = CELL_DELTA_TYPE_PATH.as_bytes();
    let at = bytes
        .windows(path.len())
        .position(|window| window == path)
        .unwrap()
        + path.len();
    bytes[at..at + 2].copy_from_slice(&(CELL_DELTA_VERSION + 1).to_le_bytes());
    let err = CellDelta::decode(&bytes).unwrap_err();
    assert_eq!(
        err,
        WorldError::DeltaTooNew {
            found: CELL_DELTA_VERSION + 1,
            supported: CELL_DELTA_VERSION,
        }
    );
    assert!(err.to_string().contains("version"), "{err}");
}

#[test]
fn a_damaged_delta_never_panics_the_reader() {
    let good = sample_delta().encode().unwrap();
    for len in 0..good.len() {
        assert!(CellDelta::decode(&good[..len]).is_err(), "length {len}");
    }
    let mut longer = good.clone();
    longer.push(0);
    assert!(CellDelta::decode(&longer).is_err());
    let mut rng = Rng::stream(0x13D3, StreamId(1));
    let mut refused = 0;
    for case in 0..20_000u32 {
        let mut bytes = good.clone();
        if case % 3 == 0 {
            bytes = (0..rng.range_u32(0..300))
                .map(|_| rng.next_u32() as u8)
                .collect();
            let keep = bytes.len().min(rng.range_u32(0..40) as usize);
            bytes[..keep].copy_from_slice(&good[..keep]);
        } else {
            for _ in 0..rng.range_u32(1..5) {
                let at = rng.range_u32(0..bytes.len() as u32) as usize;
                bytes[at] = rng.next_u32() as u8;
            }
        }
        match CellDelta::decode(&bytes) {
            // What a changed byte still decodes to is a well-formed delta, and at this
            // version the bytes are its one encoding.
            Ok(delta) => {
                assert!(delta.problem().is_none());
                let again = delta.encode().unwrap();
                assert_eq!(CellDelta::decode(&again).unwrap(), delta);
                if bytes[..40] == good[..40] {
                    assert_eq!(again, bytes);
                }
            }
            Err(err) => {
                // A changed version byte reads as a newer build's delta (WPART-37).
                assert!(
                    matches!(err, WorldError::BadDelta(_))
                        || matches!(err, WorldError::DeltaTooNew { found, supported }
                            if found > supported && supported == CELL_DELTA_VERSION),
                    "{err}"
                );
                refused += 1;
            }
        }
    }
    assert!(refused > 10_000, "{refused}");
}

#[test]
fn bytes_that_hold_more_than_a_delta_are_refused() {
    // A value with the right lists and one field too many.
    let mut value = CellDelta::default().to_value();
    if let Value::Struct { fields, .. } = &mut value {
        fields.push(("extra".into(), Value::Bool(true)));
    }
    let good = CellDelta::default().encode().unwrap();
    let body = euc_reflect::to_binary(&CellDelta::default().to_value());
    let mut bytes = good[..good.len() - body.len()].to_vec();
    bytes.extend(euc_reflect::to_binary(&value));
    assert!(CellDelta::decode(&bytes).is_err());
    // Out of order.
    let delta = sample_delta();
    let mut value = delta.to_value();
    if let Value::Struct { fields, .. } = &mut value
        && let Some((_, Value::List(removed))) = fields.first_mut()
    {
        removed.reverse();
    }
    let body = euc_reflect::to_binary(&delta.to_value());
    let good = delta.encode().unwrap();
    let mut bytes = good[..good.len() - body.len()].to_vec();
    bytes.extend(euc_reflect::to_binary(&value));
    let err = CellDelta::decode(&bytes).unwrap_err();
    assert!(err.to_string().contains("out of order"), "{err}");
}

// ---------- Unload and reload ----------

#[test]
fn an_untouched_cell_leaves_no_delta() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 9))], 2_000);
    rig.load(a);
    assert!(rig.deltas().is_empty());
    rig.unload(a);
    assert!(rig.deltas().is_empty());
    assert!(rig.activation.stored_deltas().is_empty());
    rig.load(a);
    assert_eq!(rig.world.alive_count(), 9);
    let counters = rig.activation.persist_counters();
    assert_eq!(counters.entities_captured, 9);
    assert_eq!(counters.removals_recorded, 0);
    assert_eq!(counters.patches_applied, 0);
    assert_eq!(counters.removed_skipped, 0);
}

#[test]
fn a_changed_component_survives_unload_and_reload_as_a_patch_of_what_changed() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 9))], 2_000);
    rig.load(a);
    rig.set_serial(guid(a, 0, 4), 400);
    let entity = rig.entity(guid(a, 0, 3));
    rig.world.get_mut::<Label>(entity).unwrap().text = "open".into();
    rig.unload(a);
    assert_eq!(rig.world.alive_count(), 0);

    let deltas = rig.deltas();
    assert_eq!(deltas.len(), 1);
    let delta = deltas.get(a).unwrap();
    assert!(delta.removed.is_empty() && delta.added.is_empty());
    assert_eq!(
        delta.changed.keys().copied().collect::<Vec<_>>(),
        [EntityGuid(guid(a, 0, 3)), EntityGuid(guid(a, 0, 4))]
    );
    // Only the component that changed, and only the field that changed in it.
    let changed = &delta.changed[&EntityGuid(guid(a, 0, 4))];
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[prop_path()], set_field("serial", Value::I32(400)));
    let changed = &delta.changed[&EntityGuid(guid(a, 0, 3))];
    assert_eq!(changed.keys().collect::<Vec<_>>(), [label_path()]);

    rig.load(a);
    assert_eq!(
        rig.prop(guid(a, 0, 4)),
        Prop {
            serial: 400,
            ..authored_prop(4)
        }
    );
    assert_eq!(rig.label(guid(a, 0, 3)).as_deref(), Some("open"));
    assert_eq!(rig.prop(guid(a, 0, 3)), authored_prop(3));
    assert_eq!(rig.activation.persist_counters().patches_applied, 2);

    // Unchanged since the reload: the same delta, however often the cell cycles.
    for _ in 0..3 {
        rig.cycle(a);
        assert_eq!(rig.deltas(), deltas);
    }
    // Put back as authored: the delta empties.
    rig.set_serial(guid(a, 0, 4), 4);
    let entity = rig.entity(guid(a, 0, 3));
    rig.world.get_mut::<Label>(entity).unwrap().text = authored_label(a, 3).unwrap();
    rig.cycle(a);
    assert!(rig.deltas().is_empty());
}

#[test]
fn a_destroyed_entity_stays_gone_after_reload() {
    let a = cell(10, 10);
    let b = cell(11, 10);
    let mut rig = Rig::new(
        &[
            entities_of(a, None, props(a, 9)),
            entities_of(b, None, props(b, 9)),
        ],
        2_000,
    );
    rig.load(a);
    rig.load(b);
    rig.set_serial(guid(a, 0, 2), 22);
    rig.destroy(guid(a, 0, 2));
    rig.destroy(guid(a, 0, 7));
    // A save taken now, with the cell still live, already knows.
    let live = rig.deltas();
    assert_eq!(
        live.get(a).unwrap().removed,
        BTreeSet::from([EntityGuid(guid(a, 0, 2)), EntityGuid(guid(a, 0, 7))])
    );
    assert!(live.get(a).unwrap().changed.is_empty());
    assert!(live.get(b).is_none());

    rig.unload(a);
    assert_eq!(rig.deltas(), live);
    assert_eq!(rig.activation.persist_counters().removals_recorded, 2);
    rig.load(a);
    assert_eq!(rig.world.alive_count(), 7 + 9);
    assert!(rig.by_guid(guid(a, 0, 2)).is_none());
    assert!(rig.by_guid(guid(a, 0, 7)).is_none());
    assert_eq!(rig.activation.entities(a).len(), 7);
    assert_eq!(rig.activation.persist_counters().removed_skipped, 2);
    // The neighbour is as cooked.
    rig.cycle(b);
    assert_eq!(rig.world.alive_count(), 7 + 9);
    assert_eq!(rig.deltas(), live);
}

#[test]
fn with_persistence_off_a_cell_comes_back_as_cooked() {
    let a = cell(10, 10);
    let mut rig = Rig::without_persistence(&[entities_of(a, None, props(a, 9))], 2_000);
    assert!(!rig.activation.persistence_enabled());
    rig.load(a);
    rig.set_serial(guid(a, 0, 4), 400);
    rig.destroy(guid(a, 0, 5));
    assert!(rig.deltas().is_empty());
    rig.cycle(a);
    assert_eq!(rig.world.alive_count(), 9);
    assert_eq!(rig.prop(guid(a, 0, 4)), authored_prop(4));
    assert!(rig.deltas().is_empty());
    assert_eq!(
        rig.activation.persist_counters(),
        euc_world::PersistCounters::default()
    );
}

#[test]
fn persistence_is_set_up_before_cells_are_live() {
    let a = cell(10, 10);
    let mut rig = Rig::without_persistence(&[entities_of(a, None, props(a, 3))], 2_000);
    rig.load(a);
    assert!(matches!(
        rig.activation.enable_persistence(),
        Err(WorldError::BadDelta(_))
    ));
    assert!(rig.activation.load_deltas(CellDeltas::new()).is_err());
    rig.unload(a);
    rig.activation.enable_persistence().unwrap();
    // Again is fine, live cells or not.
    rig.load(a);
    rig.activation.enable_persistence().unwrap();
    assert!(rig.activation.load_deltas(CellDeltas::new()).is_err());
}

#[test]
fn a_save_taken_from_live_cells_loads_into_a_fresh_world() {
    let a = cell(10, 10);
    let b = cell(11, 10);
    let payloads = [
        entities_of(a, None, props(a, 9)),
        entities_of(b, None, props(b, 9)),
    ];
    let mut rig = Rig::new(&payloads, 2_000);
    rig.load(a);
    rig.load(b);
    rig.set_serial(guid(a, 0, 1), 111);
    rig.destroy(guid(b, 0, 0));
    rig.unload(b);
    rig.set_serial(guid(a, 0, 8), 888);
    let before = rig.world.alive_count();

    // The save: each cell's bytes, as a save system would write them.
    let deltas = rig.deltas();
    assert_eq!(rig.world.alive_count(), before, "a capture changes nothing");
    let saved: Vec<(u64, Vec<u8>)> = deltas
        .iter()
        .map(|(c, delta)| (c.to_bits(), delta.encode().unwrap()))
        .collect();
    assert_eq!(saved.len(), 2);

    // The load, in another process.
    let mut loaded = CellDeltas::new();
    for (bits, bytes) in &saved {
        loaded.set(CellId::from_bits(*bits), CellDelta::decode(bytes).unwrap());
    }
    assert_eq!(loaded, deltas);
    let mut fresh = Rig::without_persistence(&payloads, 2_000);
    fresh.activation.load_deltas(loaded).unwrap();
    assert!(fresh.activation.persistence_enabled());
    fresh.load(a);
    fresh.load(b);
    assert_eq!(fresh.world.alive_count(), 17);
    assert_eq!(fresh.prop(guid(a, 0, 1)).serial, 111);
    assert_eq!(fresh.prop(guid(a, 0, 8)).serial, 888);
    assert!(fresh.by_guid(guid(b, 0, 0)).is_none());
    assert_eq!(fresh.deltas(), deltas);
}

#[test]
fn the_same_edits_give_the_same_bytes_whatever_order_they_were_made_in() {
    let a = cell(10, 10);
    let payloads = [entities_of(a, None, props(a, 12))];
    let edit = |rig: &mut Rig, step: u32| match step {
        0 => rig.set_serial(guid(a, 0, 1), 10),
        1 => rig.destroy(guid(a, 0, 5)),
        2 => {
            let entity = rig.entity(guid(a, 0, 9));
            rig.world.get_mut::<Label>(entity).unwrap().text = "moved".into();
        }
        3 => rig.destroy(guid(a, 0, 2)),
        4 => {
            let entity = rig.entity(guid(a, 0, 9));
            rig.world.get_mut::<Prop>(entity).unwrap().height_m = 99.0;
        }
        _ => rig.set_serial(guid(a, 0, 11), -3),
    };
    let bytes_after = |order: &[u32]| {
        let mut rig = Rig::new(&payloads, 2_000);
        rig.load(a);
        for step in order {
            edit(&mut rig, *step);
        }
        let live = rig.deltas().get(a).unwrap().encode().unwrap();
        rig.unload(a);
        let stored = rig.deltas().get(a).unwrap().encode().unwrap();
        assert_eq!(live, stored);
        stored
    };
    let forward = bytes_after(&[0, 1, 2, 3, 4, 5]);
    assert_eq!(bytes_after(&[5, 4, 3, 2, 1, 0]), forward);
    assert_eq!(bytes_after(&[3, 0, 5, 1, 4, 2]), forward);
}

#[test]
fn capture_is_sliced_with_the_despawn() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 40))], 6);
    rig.load(a);
    for i in 0..40 {
        rig.set_serial(guid(a, 0, i), 1_000 + i as i32);
    }
    rig.streamer.set_wanted(a, false, None);
    let mut ticks_with_work = 0;
    while rig.streamer.state(a) != CellState::Unloaded {
        let before = rig.activation.persist_counters().entities_captured;
        rig.step();
        let captured = rig.activation.persist_counters().entities_captured - before;
        assert!(captured <= 6, "{captured} entities read back in one tick");
        ticks_with_work += u32::from(captured > 0);
    }
    assert!(ticks_with_work >= 7, "{ticks_with_work}");
    assert_eq!(rig.deltas().get(a).unwrap().changed.len(), 40);
    // And the way back in is sliced as before, patches included.
    rig.streamer.set_wanted(a, true, None);
    while rig.streamer.state(a) != CellState::Active {
        let before = rig.world.alive_count();
        rig.step();
        assert!(rig.world.alive_count() <= before + 6);
    }
    for i in 0..40 {
        assert_eq!(rig.prop(guid(a, 0, i)).serial, 1_000 + i as i32);
    }
}

#[test]
fn a_cell_unwanted_part_way_in_keeps_its_delta() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 30))], 4);
    rig.load(a);
    rig.set_serial(guid(a, 0, 2), 2_000);
    rig.set_serial(guid(a, 0, 25), 2_500);
    rig.destroy(guid(a, 0, 29));
    rig.unload(a);
    let deltas = rig.deltas();
    // Back in, and out again before the entities at the end were spawned.
    rig.streamer.set_wanted(a, true, None);
    while rig.world.alive_count() < 8 {
        rig.step();
    }
    assert_eq!(rig.streamer.state(a), CellState::Activating);
    assert!(rig.by_guid(guid(a, 0, 25)).is_none());
    rig.unload(a);
    assert_eq!(rig.deltas(), deltas);
    rig.load(a);
    assert_eq!(rig.prop(guid(a, 0, 25)).serial, 2_500);
    assert!(rig.by_guid(guid(a, 0, 29)).is_none());
}

#[test]
fn a_patch_that_no_longer_fits_is_dropped_and_the_cell_still_loads() {
    let a = cell(10, 10);
    let mut rig = Rig::without_persistence(&[entities_of(a, None, props(a, 4))], 2_000);
    let mut delta = CellDelta::default();
    delta.changed.insert(
        EntityGuid(guid(a, 0, 1)),
        BTreeMap::from([
            // A field the component no longer has, a component the world no longer has,
            // and one that still fits.
            (
                prop_path().to_string(),
                set_field("weight_kg", Value::F32(3.0)),
            ),
            ("gone::Component".to_string(), set_field("x", Value::I32(1))),
            (
                label_path().to_string(),
                Patch::new(vec![PatchOp::Replace {
                    path: Path::root(),
                    value: Label {
                        text: "added".into(),
                    }
                    .to_value(),
                }]),
            ),
        ]),
    );
    // An entity the content no longer has.
    delta.changed.insert(
        EntityGuid(0xDEAD_BEEF),
        BTreeMap::from([(prop_path().to_string(), set_field("serial", Value::I32(1)))]),
    );
    let mut deltas = CellDeltas::new();
    deltas.set(a, delta);
    rig.activation.load_deltas(deltas).unwrap();
    rig.load(a);
    assert_eq!(rig.world.alive_count(), 4);
    assert_eq!(rig.prop(guid(a, 0, 1)), authored_prop(1));
    assert_eq!(rig.label(guid(a, 0, 1)).as_deref(), Some("added"));
    let counters = rig.activation.persist_counters();
    assert_eq!(counters.patches_dropped, 2);
    assert_eq!(counters.patches_applied, 1);
}

// ---------- Tombstones from before cells kept their own ----------

#[test]
fn an_unplaced_tombstone_is_taken_by_the_cell_that_authors_it() {
    let a = cell(10, 10);
    let b = cell(11, 10);
    let payloads = [
        entities_of(a, None, props(a, 5)),
        entities_of(b, None, props(b, 5)),
    ];
    let mut rig = Rig::without_persistence(&payloads, 2_000);
    let mut deltas = CellDeltas::new();
    // A save with a global list: two entities of `a`, one of `b`, and one no cell has.
    for g in [guid(a, 0, 1), guid(a, 0, 3), guid(b, 0, 0), 0xDEAD] {
        deltas.unplaced.insert(EntityGuid(g));
    }
    rig.activation.load_deltas(deltas).unwrap();
    rig.load(a);
    assert_eq!(rig.world.alive_count(), 3);
    assert!(rig.by_guid(guid(a, 0, 1)).is_none());
    let now = rig.deltas();
    assert_eq!(
        now.get(a).unwrap().removed,
        BTreeSet::from([EntityGuid(guid(a, 0, 1)), EntityGuid(guid(a, 0, 3))])
    );
    assert_eq!(
        now.unplaced,
        BTreeSet::from([EntityGuid(guid(b, 0, 0)), EntityGuid(0xDEAD)])
    );
    assert_eq!(rig.activation.persist_counters().tombstones_placed, 2);
    rig.load(b);
    rig.unload(a);
    rig.unload(b);
    let now = rig.deltas();
    assert_eq!(now.unplaced, BTreeSet::from([EntityGuid(0xDEAD)]));
    assert_eq!(now.get(b).unwrap().removed.len(), 1);
    // Placed once: the next load skips them from the cell's own delta.
    rig.load(a);
    rig.load(b);
    assert_eq!(rig.world.alive_count(), 3 + 4);
    assert_eq!(rig.activation.persist_counters().tombstones_placed, 3);
    assert_eq!(rig.deltas(), now);
}

// ---------- Entities that leave a cell or join one ----------

#[test]
fn a_released_entity_outlives_its_cell_and_is_not_spawned_again() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 5))], 2_000);
    rig.load(a);
    let car = rig.entity(guid(a, 0, 2));
    rig.set_serial(guid(a, 0, 2), 222);
    assert_eq!(rig.activation.release_entity(&rig.world, car), Some(a));
    assert_eq!(rig.activation.release_entity(&rig.world, car), None);
    assert_eq!(rig.activation.entities(a).len(), 4);
    rig.unload(a);
    // The game's now: still alive, as it was left.
    assert_eq!(rig.world.alive_count(), 1);
    assert_eq!(rig.prop(guid(a, 0, 2)).serial, 222);
    let delta = rig.deltas().get(a).unwrap().clone();
    assert_eq!(delta.removed, BTreeSet::from([EntityGuid(guid(a, 0, 2))]));
    assert!(delta.changed.is_empty());
    rig.load(a);
    assert_eq!(rig.entity(guid(a, 0, 2)), car);
    assert_eq!(rig.world.alive_count(), 5);
    // Destroyed far from home: the authored copy does not come back.
    rig.world.despawn(car).unwrap();
    rig.cycle(a);
    assert_eq!(rig.world.alive_count(), 4);
    assert!(rig.by_guid(guid(a, 0, 2)).is_none());
}

#[test]
fn an_adopted_entity_is_saved_whole_and_comes_back_with_its_cell() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 5))], 3);
    let dropped = rig.world.spawn();
    rig.world
        .insert(
            dropped,
            Prop {
                serial: 9_000,
                height_m: 0.25,
            },
        )
        .unwrap();
    rig.world
        .insert(
            dropped,
            Pos {
                x: 1_280.5,
                y: 2.0,
                z: -70_000.125,
            },
        )
        .unwrap();
    rig.world
        .insert(dropped, LocalCache { local_x: 3.5 })
        .unwrap();
    // Not yet: no guid, and the cell is not active.
    assert!(rig.activation.adopt_entity(&rig.world, a, dropped).is_err());
    let id = EntityGuid(0x8000_0100_0000_0001);
    rig.world.assign_guid(dropped, id).unwrap();
    assert!(rig.activation.adopt_entity(&rig.world, a, dropped).is_err());
    rig.load(a);
    rig.activation.never_persist(cache_path());
    rig.activation.adopt_entity(&rig.world, a, dropped).unwrap();
    assert!(rig.activation.adopt_entity(&rig.world, a, dropped).is_err());
    let authored = rig.entity(guid(a, 0, 0));
    assert!(rig
        .activation
        .adopt_entity(&rig.world, a, authored)
        .is_err());
    assert_eq!(rig.activation.entities(a).len(), 6);

    rig.unload(a);
    assert_eq!(rig.world.alive_count(), 0);
    let delta = rig.deltas().get(a).unwrap().clone();
    assert!(delta.removed.is_empty() && delta.changed.is_empty());
    // Whole, in `f64`, and without the component kept out.
    assert_eq!(
        delta.added[&id].keys().collect::<Vec<_>>(),
        [pos_path(), prop_path()]
    );
    assert_eq!(
        Pos::from_value(&delta.added[&id][pos_path()]).unwrap().z,
        -70_000.125
    );

    // Back with its cell, within the slice.
    rig.streamer.set_wanted(a, true, None);
    while rig.streamer.state(a) != CellState::Active {
        let before = rig.world.alive_count();
        rig.step();
        assert!(rig.world.alive_count() <= before + 3);
    }
    assert_eq!(rig.world.alive_count(), 6);
    let back = rig.world.guid_entity(id).unwrap();
    assert_eq!(rig.world.get::<Prop>(back).unwrap().serial, 9_000);
    assert_eq!(rig.world.get::<Pos>(back).unwrap().x, 1_280.5);
    assert!(rig.world.get::<LocalCache>(back).is_none());
    assert_eq!(rig.activation.persist_counters().added_spawned, 1);

    // It changes like anything else, and when it is destroyed it is simply gone.
    rig.world.get_mut::<Prop>(back).unwrap().serial = 9_001;
    rig.cycle(a);
    let back = rig.world.guid_entity(id).unwrap();
    assert_eq!(rig.world.get::<Prop>(back).unwrap().serial, 9_001);
    rig.world.despawn(back).unwrap();
    rig.cycle(a);
    assert_eq!(rig.world.alive_count(), 5);
    assert!(rig.deltas().is_empty());
}

#[test]
fn an_entity_carried_from_one_cell_to_another_lives_in_the_second() {
    let a = cell(10, 10);
    let b = cell(11, 10);
    let mut rig = Rig::new(
        &[
            entities_of(a, None, props(a, 4)),
            entities_of(b, None, props(b, 4)),
        ],
        2_000,
    );
    rig.load(a);
    rig.load(b);
    let g = guid(a, 0, 3);
    let car = rig.entity(g);
    rig.set_serial(g, 333);
    rig.activation.release_entity(&rig.world, car).unwrap();
    rig.activation.adopt_entity(&rig.world, b, car).unwrap();
    rig.unload(a);
    assert!(rig.world.is_alive(car), "it is b's now");
    rig.unload(b);
    assert_eq!(rig.world.alive_count(), 0);
    let deltas = rig.deltas();
    assert!(deltas.get(a).unwrap().removed.contains(&EntityGuid(g)));
    assert!(deltas.get(b).unwrap().added.contains_key(&EntityGuid(g)));
    // Whichever cell comes first, there is one of it, with b.
    rig.load(a);
    assert!(rig.by_guid(g).is_none());
    rig.load(b);
    assert_eq!(rig.world.alive_count(), 3 + 5);
    assert_eq!(rig.prop(g).serial, 333);
    assert!(rig.activation.entities(b).contains(&rig.entity(g)));
    // And home again.
    let car = rig.entity(g);
    rig.activation.release_entity(&rig.world, car).unwrap();
    rig.activation.adopt_entity(&rig.world, a, car).unwrap();
    rig.unload(b);
    rig.unload(a);
    let deltas = rig.deltas();
    assert!(deltas.get(b).is_none());
    assert!(deltas.get(a).unwrap().added.contains_key(&EntityGuid(g)));
    rig.load(a);
    rig.load(b);
    assert_eq!(rig.world.alive_count(), 8);
    assert_eq!(rig.prop(g).serial, 333);
}

#[test]
fn components_are_kept_out_or_kept_whole_by_rule() {
    let a = cell(10, 10);
    let mut builder = EntityPayloadBuilder::new();
    for i in 0..3 {
        builder.add_value(guid(a, 0, i), prop_path(), &authored_prop(i).to_value());
        builder.add_value(
            guid(a, 0, i),
            cache_path(),
            &LocalCache { local_x: 1.0 }.to_value(),
        );
    }
    let mut rig = Rig::new(&[entities_of(a, None, builder.finish().unwrap())], 2_000);
    rig.activation.never_persist(cache_path());
    rig.activation.always_persist(tag_path());
    rig.load(a);
    // A rebase moved the cache; the game tagged one entity and labelled another.
    for i in 0..3 {
        let entity = rig.entity(guid(a, 0, i));
        rig.world.get_mut::<LocalCache>(entity).unwrap().local_x = -2_000.0;
    }
    let tagged = rig.entity(guid(a, 0, 1));
    rig.world.insert(tagged, Tag { note: 5 }).unwrap();
    let labelled = rig.entity(guid(a, 0, 2));
    rig.world
        .insert(
            labelled,
            Label {
                text: "runtime".into(),
            },
        )
        .unwrap();
    rig.unload(a);
    let delta = rig.deltas().get(a).unwrap().clone();
    // Nothing of the cache, the tag whole, and nothing of a component nobody asked for.
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(
        delta.changed[&EntityGuid(guid(a, 0, 1))]
            .keys()
            .collect::<Vec<_>>(),
        [tag_path()]
    );
    rig.load(a);
    for i in 0..3 {
        let entity = rig.entity(guid(a, 0, i));
        assert_eq!(rig.world.get::<LocalCache>(entity).unwrap().local_x, 1.0);
    }
    let tagged = rig.entity(guid(a, 0, 1));
    assert_eq!(rig.world.get::<Tag>(tagged), Some(&Tag { note: 5 }));
    assert!(rig.world.get::<Label>(rig.entity(guid(a, 0, 2))).is_none());
    // The tag changes and stays.
    rig.world.get_mut::<Tag>(tagged).unwrap().note = 6;
    rig.cycle(a);
    let tagged = rig.entity(guid(a, 0, 1));
    assert_eq!(rig.world.get::<Tag>(tagged), Some(&Tag { note: 6 }));
}

// ---------- Data layers and level instances ----------

/// A cell with a lamp in its base content, and a night layer that turns the lamp up (an
/// override of its `Prop`) and adds a moth.
fn lamp_world(a: CellId) -> Vec<Payload> {
    let lamp = guid(a, 0, 0);
    let mut base = EntityPayloadBuilder::new();
    base.add_value(
        lamp,
        prop_path(),
        &Prop {
            serial: 1,
            height_m: 0.5,
        }
        .to_value(),
    );
    base.add_value(
        lamp,
        label_path(),
        &Label {
            text: "lamp".into(),
        }
        .to_value(),
    );
    let mut night = EntityPayloadBuilder::new();
    night.add_value(
        lamp,
        prop_path(),
        &Prop {
            serial: 1,
            height_m: 9.0,
        }
        .to_value(),
    );
    night.add_value(
        guid(a, 1, 0),
        prop_path(),
        &Prop {
            serial: 50,
            height_m: 2.0,
        }
        .to_value(),
    );
    vec![
        entities_of(a, None, base.finish().unwrap()),
        entities_of(a, Some(NIGHT), night.finish().unwrap()),
    ]
}

/// WPART-36: a component the game took away from an authored entity is recorded in the delta
/// and taken away again when the cell loads, in this world and in a fresh one loaded from a
/// save; the entity's other components stay as authored.
#[test]
fn a_removed_component_stays_removed_after_reload_and_in_a_save() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 9))], 2_000);
    rig.load(a);
    // Entity 3 has a label (every third one does); the game takes it away.
    let lamp = guid(a, 0, 3);
    assert!(rig.label(lamp).is_some());
    let entity = rig.entity(lamp);
    rig.world.remove::<Label>(entity).unwrap();
    rig.set_serial(guid(a, 0, 4), 400);

    let save = rig.deltas();
    let delta = save.get(a).unwrap();
    assert_eq!(
        delta.removed_components[&EntityGuid(lamp)],
        BTreeSet::from([label_path().to_string()])
    );
    assert!(!delta.changed.contains_key(&EntityGuid(lamp)));
    let bytes = delta.encode().unwrap();
    assert_eq!(&CellDelta::decode(&bytes).unwrap(), delta);

    rig.cycle(a);
    assert_eq!(rig.label(lamp), None);
    assert_eq!(rig.prop(lamp), authored_prop(3));
    assert_eq!(rig.label(guid(a, 0, 6)), authored_label(a, 6));
    assert_eq!(rig.prop(guid(a, 0, 4)).serial, 400);
    let counters = rig.activation.persist_counters();
    assert_eq!(counters.component_removals_recorded, 1);
    assert_eq!(counters.component_removals_applied, 1);
    // The same delta however often the cell cycles.
    for _ in 0..2 {
        rig.cycle(a);
        assert_eq!(rig.deltas().get(a), Some(delta));
    }

    // A fresh world loaded from the save.
    let mut fresh = Rig::new(&[entities_of(a, None, props(a, 9))], 2_000);
    let mut loaded = CellDeltas::new();
    loaded.set(a, CellDelta::decode(&bytes).unwrap());
    fresh.activation.load_deltas(loaded).unwrap();
    fresh.load(a);
    assert_eq!(fresh.label(lamp), None);
    assert_eq!(fresh.prop(guid(a, 0, 4)).serial, 400);

    // The game puts a label back: it is a change of the authored one now, not a removal.
    let entity = fresh.entity(lamp);
    fresh
        .world
        .insert(
            entity,
            Label {
                text: "back".into(),
            },
        )
        .unwrap();
    let delta = fresh.deltas();
    let delta = delta.get(a).unwrap();
    assert!(!delta.removed_components.contains_key(&EntityGuid(lamp)));
    assert!(delta.changed[&EntityGuid(lamp)].contains_key(label_path()));
}

/// WPART-36: a label a layer gave an entity that had none, taken away again when the layer
/// goes, is the layer's doing, not the player's: nothing is recorded. One the player took
/// away while the layer was on is recorded, and stays away when the layer comes back.
#[test]
fn a_component_a_layer_added_and_took_away_is_not_a_removal() {
    let a = cell(10, 12);
    // Base entity 1 has no label (only every third one does); the night layer gives it one.
    let post = guid(a, 0, 1);
    let mut night = EntityPayloadBuilder::new();
    night.add_value(post, prop_path(), &authored_prop(1).to_value());
    night.add_value(post, label_path(), &Label { text: "lit".into() }.to_value());
    let payloads = [
        entities_of(a, None, props(a, 3)),
        entities_of(a, Some(NIGHT), night.finish().unwrap()),
    ];
    let mut rig = Rig::new(&payloads, 2_000);
    rig.load(a);
    assert_eq!(rig.label(post), None);
    for _ in 0..2 {
        rig.streamer.set_layer_state(NIGHT, LayerState::Active);
        rig.settle(&[a]);
        assert_eq!(rig.label(post).as_deref(), Some("lit"));
        rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
        rig.settle(&[a]);
        assert_eq!(rig.label(post), None);
        assert!(rig.deltas().is_empty(), "{:?}", rig.deltas());
    }

    // The player takes the layer's label away by night.
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    let entity = rig.entity(post);
    rig.world.remove::<Label>(entity).unwrap();
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle(&[a]);
    let delta = rig.deltas();
    assert_eq!(
        delta.get(a).unwrap().removed_components[&EntityGuid(post)],
        BTreeSet::from([label_path().to_string()])
    );
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    assert_eq!(rig.label(post), None, "still the player's removal");
}

#[test]
fn a_players_change_survives_layer_switches_and_an_override_is_not_a_change() {
    let a = cell(10, 10);
    let lamp = guid(a, 0, 0);
    let moth = guid(a, 1, 0);
    let mut rig = Rig::new(&lamp_world(a), 2_000);
    rig.load(a);
    // Night falls on an untouched cell: the override is the layer's doing, not the
    // player's, so there is still nothing to save.
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    assert_eq!(rig.prop(lamp).height_m, 9.0);
    assert!(rig.by_guid(moth).is_some());
    assert!(rig.deltas().is_empty());
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle(&[a]);
    assert!(rig.deltas().is_empty());

    // The player renumbers the lamp and renames it, by day.
    rig.set_serial(lamp, 7);
    let entity = rig.entity(lamp);
    rig.world.get_mut::<Label>(entity).unwrap().text = "mine".into();
    // Night: the layer's height, the player's serial.
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    assert_eq!(
        rig.prop(lamp),
        Prop {
            serial: 7,
            height_m: 9.0
        }
    );
    // Day: the authored height, and still the player's serial.
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle(&[a]);
    assert_eq!(
        rig.prop(lamp),
        Prop {
            serial: 7,
            height_m: 0.5
        }
    );
    // Night again; the moth is changed, then the layer goes and comes back.
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    rig.set_serial(moth, 51);
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle(&[a]);
    assert!(rig.by_guid(moth).is_none());
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    assert_eq!(rig.prop(moth).serial, 51);

    // The delta holds the player's fields only: not the height the layer set.
    let expect = |delta: &CellDelta| {
        assert!(delta.removed.is_empty() && delta.added.is_empty());
        assert_eq!(
            delta.changed[&EntityGuid(lamp)][prop_path()],
            set_field("serial", Value::I32(7))
        );
        assert_eq!(
            delta.changed[&EntityGuid(lamp)][label_path()],
            set_field("text", Value::Str("mine".into()))
        );
        assert_eq!(
            delta.changed[&EntityGuid(moth)][prop_path()],
            set_field("serial", Value::I32(51))
        );
    };
    expect(rig.deltas().get(a).unwrap());
    // Unloaded by night, loaded by night.
    rig.cycle(a);
    expect(rig.deltas().get(a).unwrap());
    assert_eq!(
        rig.prop(lamp),
        Prop {
            serial: 7,
            height_m: 9.0
        }
    );
    assert_eq!(rig.label(lamp).as_deref(), Some("mine"));
    assert_eq!(rig.prop(moth).serial, 51);
    // Unloaded by night, loaded by day: the moth's change waits for its layer.
    rig.unload(a);
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.load(a);
    assert_eq!(
        rig.prop(lamp),
        Prop {
            serial: 7,
            height_m: 0.5
        }
    );
    assert!(rig.by_guid(moth).is_none());
    expect(rig.deltas().get(a).unwrap());
    rig.cycle(a);
    expect(rig.deltas().get(a).unwrap());
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    assert_eq!(rig.prop(moth).serial, 51);
}

#[test]
fn a_destroyed_entity_comes_back_from_no_layer() {
    let a = cell(10, 10);
    let lamp = guid(a, 0, 0);
    let moth = guid(a, 1, 0);
    let mut rig = Rig::new(&lamp_world(a), 2_000);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.load(a);
    assert_eq!(rig.world.alive_count(), 2);
    rig.destroy(lamp);
    rig.destroy(moth);
    // The layer goes while the cell stays: the moth is known to be destroyed at once.
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.settle(&[a]);
    assert!(rig
        .deltas()
        .get(a)
        .unwrap()
        .removed
        .contains(&EntityGuid(moth)));
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    // The night layer holds the lamp too, and must not bring it back as its own.
    assert_eq!(rig.world.alive_count(), 0);
    rig.cycle(a);
    assert_eq!(rig.world.alive_count(), 0);
    assert_eq!(
        rig.deltas().get(a).unwrap().removed,
        BTreeSet::from([EntityGuid(lamp), EntityGuid(moth)])
    );
    assert!(rig.deltas().get(a).unwrap().changed.is_empty());
}

fn derive(instance: u64, local: u64) -> u64 {
    EntityGuid::derive(EntityGuid(instance), EntityGuid(local)).0
}

#[test]
fn the_entities_of_a_level_instance_keep_their_changes() {
    let a = cell(10, 10);
    // A hut: three props along local X, local guids 1 to 3.
    let mut level = LevelBuilder::new();
    for local in 1..=3u64 {
        level.entities.add_value(
            local,
            prop_path(),
            &Prop {
                serial: local as i32,
                height_m: 1.0,
            }
            .to_value(),
        );
        level.entities.add_value(
            local,
            pos_path(),
            &Pos {
                x: local as f64,
                y: 0.0,
                z: 0.0,
            }
            .to_value(),
        );
    }
    let levels = BTreeMap::from([(HUT, level.finish().unwrap())]);
    let mut list = InstanceListBuilder::new();
    for (instance, x) in [(0x500u64, 100_000.0), (0x501, 200_000.0)] {
        list.add(InstanceDesc {
            guid: instance,
            level: HUT,
            transform: InstanceTransform::at(WorldPos(DVec3::new(x, 0.0, 0.0))),
            overrides: Vec::new(),
        });
    }
    let bytes = list.finish().unwrap();
    let check = check_instances(&bytes, &levels, &[]).unwrap();
    let mut payloads = vec![(a, INSTANCES, None, AssetId(0x9001), bytes)];
    for level in check.levels {
        payloads.push((a, LEVEL, None, level, levels[&level].clone()));
    }
    let mut rig = Rig::new(&payloads, 2_000);
    rig.load(a);
    assert_eq!(rig.world.alive_count(), 2 + 6);
    assert!(rig.deltas().is_empty(), "placing is not a change");

    // In the first hut one prop is pushed along and one destroyed; the second hut's own
    // entity is destroyed, which leaves its props alone.
    let pushed = derive(0x500, 2);
    let entity = rig.entity(pushed);
    assert_eq!(rig.world.get::<Pos>(entity).unwrap().x, 100_002.0);
    rig.world.get_mut::<Pos>(entity).unwrap().x = 100_002.000_000_5;
    rig.destroy(derive(0x500, 3));
    rig.destroy(0x501);
    rig.cycle(a);
    assert_eq!(rig.world.alive_count(), 1 + 2 + 3);
    let entity = rig.entity(pushed);
    // The whole `f64`, and the same instance of the same level elsewhere is untouched.
    assert_eq!(rig.world.get::<Pos>(entity).unwrap().x, 100_002.000_000_5);
    assert_eq!(
        rig.world
            .get::<Pos>(rig.entity(derive(0x501, 2)))
            .unwrap()
            .x,
        200_002.0
    );
    assert!(rig.by_guid(derive(0x500, 3)).is_none());
    assert!(rig.by_guid(0x501).is_none());
    let delta = rig.deltas().get(a).unwrap().clone();
    assert_eq!(
        delta.removed,
        BTreeSet::from([EntityGuid(0x501), EntityGuid(derive(0x500, 3))])
    );
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(
        delta.changed[&EntityGuid(pushed)][pos_path()],
        set_field("x", Value::F64(100_002.000_000_5))
    );
}

// ---------- The property: any edits, any number of cycles ----------

/// What the test expects of one authored entity: `None` once destroyed.
type Expected = Option<(Prop, Option<String>)>;

fn check_against(rig: &Rig, cells: &[CellId], model: &BTreeMap<u64, Expected>, per_cell: u32) {
    let mut alive = 0;
    for c in cells {
        if rig.streamer.state(*c) != CellState::Active {
            continue;
        }
        for i in 0..per_cell {
            let g = guid(*c, 0, i);
            match &model[&g] {
                None => assert!(rig.by_guid(g).is_none(), "{g:x} is back"),
                Some((prop, label)) => {
                    alive += 1;
                    assert_eq!(rig.prop(g), *prop, "{g:x}");
                    assert_eq!(rig.label(g), *label, "{g:x}");
                }
            }
        }
    }
    assert_eq!(rig.world.alive_count(), alive);
}

/// The deltas say exactly what the model says differs from the cook, and nothing more.
fn check_minimal(rig: &Rig, cells: &[CellId], model: &BTreeMap<u64, Expected>, per_cell: u32) {
    let deltas = rig.deltas();
    assert!(deltas.unplaced.is_empty());
    for c in cells {
        let mut removed = BTreeSet::new();
        let mut changed = BTreeSet::new();
        for i in 0..per_cell {
            let g = guid(*c, 0, i);
            match &model[&g] {
                None => {
                    removed.insert(EntityGuid(g));
                }
                Some(now) => {
                    if *now != (authored_prop(i), authored_label(*c, i)) {
                        changed.insert(EntityGuid(g));
                    }
                }
            }
        }
        match deltas.get(*c) {
            None => assert!(
                removed.is_empty() && changed.is_empty(),
                "{c} lost its delta"
            ),
            Some(delta) => {
                assert!(!delta.is_empty());
                assert!(delta.added.is_empty());
                assert_eq!(delta.removed, removed, "{c}");
                assert_eq!(
                    delta.changed.keys().copied().collect::<BTreeSet<_>>(),
                    changed,
                    "{c}"
                );
                assert_eq!(CellDelta::decode(&delta.encode().unwrap()).unwrap(), *delta);
            }
        }
    }
}

#[test]
fn random_edits_and_destroys_survive_any_number_of_cycles() {
    const PER_CELL: u32 = 12;
    for seed in 0..24u64 {
        let mut rng = Rng::stream(0x9E57 + seed, StreamId(13));
        let cells: Vec<CellId> = (0..5).map(|i| cell(20 + i, 30)).collect();
        // The last cell is never touched.
        let untouched = cells[4];
        let payloads: Vec<Payload> = cells
            .iter()
            .map(|c| entities_of(*c, None, props(*c, PER_CELL)))
            .collect();
        let slice = [3, 7, 2_000][seed as usize % 3];
        let mut rig = Rig::new(&payloads, slice);
        rig.io.set_latency(1, (seed % 4) as u32);
        let mut model: BTreeMap<u64, Expected> = BTreeMap::new();
        for c in &cells {
            for i in 0..PER_CELL {
                model.insert(
                    guid(*c, 0, i),
                    Some((authored_prop(i), authored_label(*c, i))),
                );
            }
        }
        for c in &cells {
            rig.streamer.set_wanted(*c, true, None);
        }
        rig.settle(&cells);

        for round in 0..14 {
            // Edits, on whatever is live.
            for _ in 0..rng.range_u32(0..10) {
                let c = cells[rng.range_u32(0..4) as usize];
                if rig.streamer.state(c) != CellState::Active {
                    continue;
                }
                let i = rng.range_u32(0..PER_CELL);
                let g = guid(c, 0, i);
                let Some(Some((prop, label))) = model.get_mut(&g) else {
                    continue;
                };
                let entity = rig.entity(g);
                match rng.range_u32(0..8) {
                    0 => {
                        rig.world.despawn(entity).unwrap();
                        model.insert(g, None);
                    }
                    1 | 2 => {
                        prop.serial = rng.next_u32() as i32;
                        rig.world.get_mut::<Prop>(entity).unwrap().serial = prop.serial;
                    }
                    3 => {
                        prop.height_m = rng.range_u32(0..1_000) as f32 * 0.125;
                        rig.world.get_mut::<Prop>(entity).unwrap().height_m = prop.height_m;
                    }
                    4 | 5 => {
                        if let Some(text) = label {
                            *text = format!("edit {}", rng.range_u32(0..50));
                            rig.world.get_mut::<Label>(entity).unwrap().text = text.clone();
                        }
                    }
                    // Put back exactly as cooked.
                    _ => {
                        *prop = authored_prop(i);
                        *rig.world.get_mut::<Prop>(entity).unwrap() = *prop;
                        if let Some(text) = label {
                            *text = authored_label(c, i).unwrap();
                            rig.world.get_mut::<Label>(entity).unwrap().text = text.clone();
                        }
                    }
                }
            }
            check_minimal(&rig, &cells, &model, PER_CELL);

            // Some cells go, some come back; sometimes mid-way through the other.
            for c in &cells {
                if rng.range_u32(0..3) == 0 {
                    let wanted = rig.streamer.state(*c) != CellState::Active;
                    rig.streamer.set_wanted(*c, wanted, None);
                }
            }
            if rng.range_u32(0..4) == 0 {
                rig.run(rng.range_u32(1..4));
                let c = cells[rng.range_u32(0..5) as usize];
                let wanted = rng.range_u32(0..2) == 0;
                rig.streamer.set_wanted(c, wanted, None);
            }
            rig.settle(&cells);
            check_against(&rig, &cells, &model, PER_CELL);
            check_minimal(&rig, &cells, &model, PER_CELL);
            assert!(
                rig.deltas().get(untouched).is_none(),
                "seed {seed} round {round}"
            );

            // Now and then the whole game is saved and loaded into a fresh world.
            if round % 5 == 4 {
                let deltas = rig.deltas();
                let saved: Vec<(CellId, Vec<u8>)> = deltas
                    .iter()
                    .map(|(c, delta)| (c, delta.encode().unwrap()))
                    .collect();
                let mut loaded = CellDeltas::new();
                for (c, bytes) in &saved {
                    loaded.set(*c, CellDelta::decode(bytes).unwrap());
                }
                let mut fresh = Rig::without_persistence(&payloads, slice);
                fresh.activation.load_deltas(loaded).unwrap();
                for c in &cells {
                    fresh.streamer.set_wanted(*c, true, None);
                }
                fresh.settle(&cells);
                check_against(&fresh, &cells, &model, PER_CELL);
                assert_eq!(fresh.deltas(), deltas);
                rig = fresh;
            }
        }
    }
}

// ---------- The whole partition ----------

#[test]
fn a_player_who_leaves_and_comes_back_finds_the_changes() {
    let mut payloads = Vec::new();
    let mut cells = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            let c = cell(508 + x, 508 + y);
            payloads.push(entities_of(c, None, props(c, 10)));
            cells.push(c);
        }
    }
    let mut load_radius_m = [-1.0f32; 16];
    load_radius_m[0] = 200.0;
    let planner = PlannerConfig {
        load_radius_m,
        ..PlannerConfig::default()
    };
    let stream = StreamConfig {
        activate_slice_entities: 40,
        ..StreamConfig::default()
    };
    let (manifest, mut io) = world_of(&payloads);
    io.set_latency(2, 3);
    let mut partition = WorldPartition::new(manifest, PartitionRole::Client, planner, stream);
    partition.enable_persistence().unwrap();
    let mut world = new_world();
    let here = WorldPos(DVec3::new(10.0, 0.0, 10.0));
    let away = WorldPos(DVec3::new(-400.0, 0.0, -400.0));
    let player = world.spawn();
    world
        .insert(player, StreamingSource::new(here, SourcePriority::Player))
        .unwrap();
    let mut tick = 0u64;
    let mut run = |partition: &mut WorldPartition, world: &mut World, io: &mut ScriptedIo| {
        for _ in 0..60 {
            tick += 1;
            io.set_tick(tick);
            partition.update(tick, world, io);
        }
    };
    run(&mut partition, &mut world, &mut io);
    let home = cell(512, 512);
    assert_eq!(partition.cell_state(home), CellState::Active);
    let door = world.guid_entity(EntityGuid(guid(home, 0, 3))).unwrap();
    world.get_mut::<Label>(door).unwrap().text = "open".into();
    let crate_ = world.guid_entity(EntityGuid(guid(home, 0, 5))).unwrap();
    world.despawn(crate_).unwrap();
    let car = world.guid_entity(EntityGuid(guid(home, 0, 7))).unwrap();
    assert_eq!(partition.release_entity(&world, car), Some(home));

    world.get_mut::<StreamingSource>(player).unwrap().position = away;
    run(&mut partition, &mut world, &mut io);
    assert_eq!(partition.cell_state(home), CellState::Unloaded);
    assert!(world.is_alive(car));
    let deltas = partition.capture_deltas(&world);
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas.get(home).unwrap().removed.len(), 2);
    assert_eq!(deltas.get(home).unwrap().changed.len(), 1);
    // The car is parked where the player now is.
    let parked = partition.cells_in_state(CellState::Active).next().unwrap();
    partition.adopt_entity(&world, parked, car).unwrap();

    world.get_mut::<StreamingSource>(player).unwrap().position = here;
    run(&mut partition, &mut world, &mut io);
    assert_eq!(partition.cell_state(home), CellState::Active);
    assert_eq!(partition.cell_state(parked), CellState::Unloaded);
    let door = world.guid_entity(EntityGuid(guid(home, 0, 3))).unwrap();
    assert_eq!(world.get::<Label>(door).unwrap().text, "open");
    assert!(world.guid_entity(EntityGuid(guid(home, 0, 5))).is_none());
    assert!(world.guid_entity(EntityGuid(guid(home, 0, 7))).is_none());
    let active = partition.cells_in_state(CellState::Active).count();
    assert_eq!(world.alive_count(), active * 10 - 2 + 1);

    // Saved here, loaded into a new world, and walked back to the car.
    let deltas = partition.capture_deltas(&world);
    let (manifest, mut io) = world_of(&payloads);
    let mut partition = WorldPartition::new(manifest, PartitionRole::Client, planner, stream);
    partition.load_deltas(deltas.clone()).unwrap();
    let mut world = new_world();
    let player = world.spawn();
    world
        .insert(player, StreamingSource::new(away, SourcePriority::Player))
        .unwrap();
    run(&mut partition, &mut world, &mut io);
    assert_eq!(partition.cell_state(parked), CellState::Active);
    let car = world.guid_entity(EntityGuid(guid(home, 0, 7))).unwrap();
    assert!(partition.activation().entities(parked).contains(&car));
    assert_eq!(*world.get::<Prop>(car).unwrap(), authored_prop(7));
    assert_eq!(partition.capture_deltas(&world), deltas);
}

/// Hex, possibly over several lines, as bytes.
fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// REFL-14 golden: `sample_delta` as `main` wrote it before REFL-14 (header format 1), not
/// regenerated. It reads back as the same delta.
#[test]
fn a_delta_written_before_refl14_reads_the_same() {
    let bytes = unhex(include_str!("goldens/cell_delta_pre_refl14.hex"));
    assert_eq!(bytes[4], 1, "written in header format 1");
    assert_eq!(CellDelta::decode(&bytes).unwrap(), sample_delta());
    // Written again, it is the same delta in today's header.
    let again = sample_delta().encode().unwrap();
    assert_eq!(CellDelta::decode(&again).unwrap(), sample_delta());
}

/// The type version a delta's bytes were written at: the two bytes after its type path.
fn delta_version_at(bytes: &[u8]) -> (usize, u16) {
    let path = CELL_DELTA_TYPE_PATH.as_bytes();
    let at = bytes
        .windows(path.len())
        .position(|window| window == path)
        .unwrap()
        + path.len();
    (at, u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

/// WPART-36 (reviews/p4-batch957-965-architect.md, C2): `sample_delta` as main wrote it at
/// `CellDelta` version 1, before WPART-36 (main 64c7ba2b, today's header format), not
/// regenerated. It decodes through the migration to the same delta with no removed
/// components, and writes again at version 2.
#[test]
fn a_version_1_delta_reads_through_the_migration() {
    let v1 = unhex(include_str!("goldens/cell_delta_v1.hex"));
    let (at, version) = delta_version_at(&v1);
    assert_eq!(version, 1, "written before WPART-36");
    let delta = CellDelta::decode(&v1).unwrap();
    assert_eq!(delta, sample_delta());
    assert!(delta.removed_components.is_empty());
    let again = delta.encode().unwrap();
    assert_eq!(delta_version_at(&again), (at, CELL_DELTA_VERSION));
    assert_ne!(again, v1);
    assert_eq!(CellDelta::decode(&again).unwrap(), delta);
}

/// WPART-36 (C2): bytes that say version 1 but already hold `removed_components` are refused
/// by the migration step, not read as a version 2 delta.
#[test]
fn a_version_1_delta_that_already_removes_components_is_refused() {
    let mut delta = sample_delta();
    delta
        .removed_components
        .insert(EntityGuid(0x0b), BTreeSet::from([label_path().to_string()]));
    let mut bytes = delta.encode().unwrap();
    let (at, version) = delta_version_at(&bytes);
    assert_eq!(version, CELL_DELTA_VERSION);
    bytes[at..at + 2].copy_from_slice(&1u16.to_le_bytes());
    let err = CellDelta::decode(&bytes).unwrap_err();
    assert!(matches!(err, WorldError::BadDelta(_)), "{err}");
    assert!(err.to_string().contains("removed_components"), "{err}");
}

// ---------- A capture in two parts (GAME-83) ----------

/// The bytes of a stored delta, by their address, encoding them if nobody has.
fn stored_bytes(rig: &Rig, c: CellId) -> *const u8 {
    let mut stored = rig.activation.stored_deltas().iter_shared();
    let (_, delta) = stored.find(|(at, _)| *at == c).unwrap();
    delta.encoded().unwrap().as_ptr()
}

#[test]
fn a_read_finished_later_is_the_world_of_its_tick() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 4))], 2_000);
    rig.load(a);
    rig.set_serial(guid(a, 0, 0), 100);
    rig.destroy(guid(a, 0, 1));
    let then = rig.deltas();
    let read = rig.activation.read_deltas(&rig.world);

    rig.set_serial(guid(a, 0, 0), 200);
    rig.set_serial(guid(a, 0, 2), 300);
    rig.destroy(guid(a, 0, 3));
    let now = rig.activation.read_deltas(&rig.world);
    rig.unload(a);
    drop(rig.activation);
    // On a thread of its own, with the partition gone.
    let read = std::thread::spawn(move || read.finish()).join().unwrap();
    assert_eq!(read, then);
    let now = now.finish();
    assert_ne!(now, then, "a later read has what came later");
    assert_eq!(now.get(a).unwrap().removed.len(), 2);
}

#[test]
fn a_cell_that_activates_under_a_save_does_not_change_it() {
    // A stored delta, whose cell comes back and is changed.
    let a = cell(10, 10);
    let mut rig = Rig::new(&[entities_of(a, None, props(a, 4))], 2_000);
    rig.load(a);
    rig.set_serial(guid(a, 0, 0), 100);
    rig.unload(a);
    let then = rig.deltas();
    let read = rig.activation.read_deltas(&rig.world);
    rig.load(a);
    rig.set_serial(guid(a, 0, 0), 200);
    rig.unload(a);
    assert_ne!(rig.deltas(), then);
    assert_eq!(read.finish(), then);

    // A live cell, whose baseline a layer writes over.
    let lamp = guid(a, 0, 0);
    let mut rig = Rig::new(&lamp_world(a), 2_000);
    rig.load(a);
    rig.set_serial(lamp, 7);
    let then = rig.deltas();
    let read = rig.activation.read_deltas(&rig.world);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.settle(&[a]);
    assert_eq!(rig.prop(lamp).height_m, 9.0);
    assert_eq!(read.finish(), then);
}

#[test]
fn a_stored_cell_is_encoded_once() {
    let [a, b] = [cell(10, 10), cell(20, 20)];
    let payloads = [a, b].map(|c| entities_of(c, None, props(c, 4)));
    let mut rig = Rig::new(&payloads, 2_000);
    for c in [a, b] {
        rig.load(c);
        rig.set_serial(guid(c, 0, 0), 100);
        rig.unload(c);
    }
    let encoded = |rig: &Rig| {
        let stored = rig.activation.stored_deltas().iter_shared();
        stored.map(|(_, d)| d.is_encoded()).collect::<Vec<_>>()
    };
    assert_eq!(encoded(&rig), [false, false], "unloading encodes nothing");
    let read = rig.activation.read_deltas(&rig.world);
    assert_eq!(encoded(&rig), [false, false], "nor does the read");
    // The save's own handle on the delta fills the one that is stored.
    let finished = read.finish();
    let first: Vec<_> = finished
        .iter_shared()
        .map(|(_, d)| d.encoded().unwrap().as_ptr())
        .collect();
    assert_eq!(encoded(&rig), [true, true]);
    assert_eq!([stored_bytes(&rig, a), stored_bytes(&rig, b)][..], first);

    // With the save done, nobody but the store holds them.
    let was = finished.get(a).unwrap().clone();
    drop(finished);

    // The cell that was visited is encoded again, and the other is not.
    rig.load(a);
    rig.set_serial(guid(a, 0, 0), 200);
    rig.unload(a);
    assert_eq!(encoded(&rig), [false, true]);
    assert_eq!(stored_bytes(&rig, b), first[1]);
    let delta = rig.activation.stored_deltas().get(a).unwrap();
    let shared = SharedDelta::new(delta.clone());
    assert_eq!(shared.encoded().unwrap(), delta.encode().unwrap());
    assert_ne!(*delta, was);
}

#[test]
fn a_decoded_delta_keeps_only_bytes_of_this_version() {
    let bytes = sample_delta().encode().unwrap();
    let current = SharedDelta::decode(&bytes).unwrap();
    assert!(current.is_encoded());
    assert_eq!(current.encoded().unwrap(), bytes);
    assert_eq!(*current, sample_delta());

    // An older header, and an older layout.
    for old in [
        include_str!("goldens/cell_delta_pre_refl14.hex"),
        include_str!("goldens/cell_delta_v1.hex"),
    ] {
        let older = SharedDelta::decode(&unhex(old)).unwrap();
        assert!(!older.is_encoded());
        assert_eq!(older.encoded().unwrap(), bytes);
    }

    // A delta that does not encode says so each time.
    let mut bad = CellDelta::default();
    bad.removed.insert(EntityGuid(0));
    let bad = SharedDelta::new(bad);
    for _ in 0..2 {
        assert!(matches!(bad.encoded(), Err(WorldError::BadDelta(_))));
        assert!(!bad.is_encoded());
    }
}

/// What a read gives is what the store holds once every cell has unloaded.
#[test]
fn an_unload_and_a_read_agree() {
    let cells = [cell(10, 10), cell(11, 10), cell(12, 10)];
    let payloads = cells.map(|c| entities_of(c, None, props(c, 6)));
    let mut changed = 0;
    for seed in 0..200 {
        let mut rng = Rng::stream(seed, StreamId::from_name("game83.agree"));
        let mut rig = Rig::new(&payloads, 1 + rng.range_u32(0..9));
        rig.activation.always_persist(tag_path());
        for c in cells {
            rig.load(c);
        }
        for step in 0..12 {
            let c = cells[rng.range_u32(0..3) as usize];
            let g = guid(c, 0, rng.range_u32(0..6));
            let Some(e) = rig.by_guid(g) else { continue };
            match rng.range_u32(0..6) {
                0 => rig.destroy(g),
                1 => rig.world.insert(e, Tag { note: step }).unwrap(),
                2 => {
                    let _ = rig.world.remove::<Label>(e);
                }
                3 => {
                    rig.activation.release_entity(&rig.world, e);
                    let to = cells[rng.range_u32(0..3) as usize];
                    let _ = rig.activation.adopt_entity(&rig.world, to, e);
                }
                4 => rig.cycle(c),
                _ => rig.world.get_mut::<Prop>(e).unwrap().serial = step + 100,
            }
        }
        let read = rig.activation.read_deltas(&rig.world);
        for c in cells {
            rig.unload(c);
        }
        let read = read.finish();
        assert_eq!(&read, rig.activation.stored_deltas(), "seed {seed}");
        changed += read.len();
    }
    assert!(changed > 400, "{changed} changed cells");
}
