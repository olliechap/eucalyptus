//! WPART-11's gates: a level cooked once is placed many times, its entities get guids derived
//! from the instance's at every level of nesting, and transforms and overrides are applied.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, EntityGuid, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::{FromReflect, Patch, PatchOp, Path, Reflect, Value};
use euc_world::{
    expand_instances, payload_kind_hash, Activation, CellId, CellPayloadKind, CellState,
    CellStreamer, DataLayerId, DataLayerKind, GridDesc, InstanceList, InstanceTransform,
    LayerState, LevelInstance, ManifestLayer, PartitionRole, PayloadRecord, ScriptedIo,
    StreamConfig, WorldError, WorldManifest, ENTITIES_KIND, INSTANCES_KIND, LEVEL_KIND,
    MAX_EXPANDED_OVERRIDES, MAX_INSTANCE_DEPTH,
};
use euc_world_cook::{
    check_instances, EntityPayloadBuilder, InstanceDesc, InstanceListBuilder, InstanceOverride,
    LevelBuilder, ManifestBuilder,
};

/// A position in the world, as a game's transform component would hold it.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Pos {
    x: f64,
    y: f64,
    z: f64,
}

impl Component for Pos {}

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
    size_m: f32,
}

impl Component for Prop {}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);
const INSTANCES: u64 = payload_kind_hash(INSTANCES_KIND);
const LEVEL: u64 = payload_kind_hash(LEVEL_KIND);

const HUT: AssetId = AssetId(0x1001);
const CAMP: AssetId = AssetId(0x1002);
const NIGHT: DataLayerId = DataLayerId(1);

fn pos_path() -> &'static str {
    Pos::type_info().path
}

fn prop_path() -> &'static str {
    Prop::type_info().path
}

fn new_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Pos>();
    world.register_reflect::<Prop>();
    world
}

/// The placer a game registers for its position component: the level's local position
/// becomes a world position.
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

/// The placer for a component that holds a size.
fn place_prop(value: &mut Value, transform: &InstanceTransform) -> Result<(), String> {
    let mut prop = Prop::from_value(value).map_err(|err| err.to_string())?;
    prop.size_m = transform.length(prop.size_m);
    *value = prop.to_value();
    Ok(())
}

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).unwrap()
}

fn at(x: f64, y: f64, z: f64) -> InstanceTransform {
    InstanceTransform::at(WorldPos(DVec3::new(x, y, z)))
}

fn instance(guid: u64, level: AssetId, transform: InstanceTransform) -> InstanceDesc {
    InstanceDesc {
        guid,
        level,
        transform,
        overrides: Vec::new(),
    }
}

fn add_prop(level: &mut LevelBuilder, local: u64, serial: i32, at: (f64, f64, f64)) {
    level.entities.add_value(
        local,
        prop_path(),
        &Prop {
            serial,
            size_m: 1.0,
        }
        .to_value(),
    );
    level.entities.add_value(
        local,
        pos_path(),
        &Pos {
            x: at.0,
            y: at.1,
            z: at.2,
        }
        .to_value(),
    );
}

/// A hut: three props along local X, with local guids 1 to 3.
fn hut() -> Vec<u8> {
    let mut level = LevelBuilder::new();
    for local in 1..=3u64 {
        add_prop(&mut level, local, local as i32, (local as f64, 0.0, 0.0));
    }
    level.finish().unwrap()
}

/// A camp: one prop at its origin (local guid 1) and two huts (local guids 10 and 11) ten
/// metres either side along local Z, the second turned a quarter turn about Y.
fn camp() -> Vec<u8> {
    let mut level = LevelBuilder::new();
    add_prop(&mut level, 1, 100, (0.0, 0.0, 0.0));
    level.instances.add(instance(10, HUT, at(0.0, 0.0, 10.0)));
    level.instances.add(InstanceDesc {
        transform: InstanceTransform {
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), core::f32::consts::FRAC_PI_2),
            ..at(0.0, 0.0, -10.0)
        },
        ..instance(11, HUT, at(0.0, 0.0, 0.0))
    });
    level.finish().unwrap()
}

type Payload = (CellId, u64, Option<DataLayerId>, AssetId, Vec<u8>);

fn list_asset(c: CellId, layer: Option<DataLayerId>) -> AssetId {
    AssetId((u128::from(c.to_bits()) << 8) | u128::from(layer.map_or(0, |l| l.0 + 1)) | (1 << 100))
}

/// The payloads of a cell that holds `list` and the levels it needs.
fn cell_payloads(
    c: CellId,
    layer: Option<DataLayerId>,
    list: &InstanceListBuilder,
    levels: &BTreeMap<AssetId, Vec<u8>>,
) -> Vec<Payload> {
    let bytes = list.finish().unwrap();
    // The cook lists every level the expansion needs, nested ones included.
    let check = check_instances(&bytes, levels, &[]).unwrap();
    let mut out = vec![(c, INSTANCES, layer, list_asset(c, layer), bytes)];
    for level in check.levels {
        out.push((c, LEVEL, layer, level, levels[&level].clone()));
    }
    out
}

fn levels() -> BTreeMap<AssetId, Vec<u8>> {
    BTreeMap::from([(HUT, hut()), (CAMP, camp())])
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[Payload], slice: u32) -> Self {
        let mut builder = ManifestBuilder::new(GridDesc::default());
        builder.add_layer(ManifestLayer {
            id: NIGHT,
            kind: DataLayerKind::TimeOfDay,
            priority: 10,
            replicated: false,
        });
        let mut io = ScriptedIo::new(5);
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
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(PartitionRole::Client);
        activation
            .register_instance_placer(pos_path(), Box::new(place_pos))
            .unwrap();
        activation
            .register_instance_placer(prop_path(), Box::new(place_prop))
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

    fn by_guid(&self, guid: u64) -> Option<Entity> {
        self.world.guid_entity(EntityGuid(guid))
    }

    fn pos(&self, guid: u64) -> Pos {
        *self.world.get::<Pos>(self.by_guid(guid).unwrap()).unwrap()
    }

    fn prop(&self, guid: u64) -> Prop {
        *self.world.get::<Prop>(self.by_guid(guid).unwrap()).unwrap()
    }

    /// The guids of everything the cells have live.
    fn live_guids(&self, c: CellId) -> BTreeSet<u64> {
        self.activation
            .entities(c)
            .iter()
            .chain(self.activation.layer_entities(c, NIGHT))
            .map(|entity| self.world.get::<EntityGuid>(*entity).unwrap().0)
            .collect()
    }
}

fn derive(instance: u64, local: u64) -> u64 {
    EntityGuid::derive(EntityGuid(instance), EntityGuid(local)).0
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

// ---------- Transforms ----------

#[test]
fn transforms_place_and_compose() {
    let quarter = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), core::f32::consts::FRAC_PI_2);
    let outer = InstanceTransform {
        position: WorldPos(DVec3::new(1000.0, 5.0, -2000.0)),
        rotation: quarter,
        scale: 2.0,
    };
    // A quarter turn about Y takes +X to -Z; scaled by 2, then moved.
    let p = outer.point(DVec3::new(3.0, 1.0, 0.0));
    assert!(
        close(p.0.x, 1000.0) && close(p.0.y, 7.0) && close(p.0.z, -2006.0),
        "{p:?}"
    );
    let v = outer.vector(DVec3::new(0.0, 0.0, 1.0));
    assert!(
        close(v.x, 2.0) && close(v.y, 0.0) && close(v.z, 0.0),
        "{v:?}"
    );
    assert_eq!(outer.length(1.5), 3.0);
    assert_eq!(InstanceTransform::default(), InstanceTransform::IDENTITY);
    assert_eq!(
        InstanceTransform::IDENTITY.point(DVec3::new(1.0, 2.0, 3.0)),
        WorldPos(DVec3::new(1.0, 2.0, 3.0))
    );

    // Composition is the same as applying one after the other.
    let inner = InstanceTransform {
        position: WorldPos(DVec3::new(0.0, 0.0, 10.0)),
        rotation: quarter,
        scale: 0.5,
    };
    let both = outer.then(&inner);
    let local = DVec3::new(1.0, 2.0, 3.0);
    let step = outer.point(inner.point(local).0);
    let once = both.point(local);
    assert!(
        close(step.0.x, once.0.x) && close(step.0.y, once.0.y) && close(step.0.z, once.0.z),
        "{step:?} {once:?}"
    );
    assert!((both.scale - 1.0).abs() < 1e-6);
    // Two quarter turns make a half turn: +X goes to -X.
    let turned = both.vector(DVec3::new(1.0, 0.0, 0.0));
    assert!(close(turned.x, -1.0) && close(turned.z, 0.0), "{turned:?}");
    let q = both.orientation(Quat::IDENTITY);
    assert!(q.is_normalized());

    // A level placed 4,000 km out keeps millimetres: the offset is added in f64.
    let far = at(4.0e6, 0.0, -4.0e6);
    let p = far.point(DVec3::new(0.001, 0.0, 0.002));
    assert!((p.0.x - 4_000_000.001).abs() < 1e-6 && (p.0.z + 3_999_999.998).abs() < 1e-6);
}

// ---------- Spawning ----------

#[test]
fn an_instance_spawns_its_level_with_derived_guids_at_its_transform() {
    let c = cell(3, 4);
    let mut list = InstanceListBuilder::new();
    list.add(instance(0x700, HUT, at(500.0, 2.0, 600.0)));
    list.add(InstanceDesc {
        transform: InstanceTransform {
            scale: 3.0,
            ..at(-50.0, 0.0, 0.0)
        },
        ..instance(0x701, HUT, at(0.0, 0.0, 0.0))
    });
    let mut rig = Rig::new(&cell_payloads(c, None, &list, &levels()), 2_000);
    rig.streamer.set_wanted(c, true, None);
    rig.run(6);
    assert_eq!(rig.streamer.state(c), CellState::Active);

    // Each instance has its own entity, holding the record's guid.
    for (guid, scale) in [(0x700u64, 1.0f32), (0x701, 3.0)] {
        let entity = rig.by_guid(guid).unwrap();
        let marker = rig.world.get::<LevelInstance>(entity).unwrap();
        assert_eq!(marker.level, HUT);
        assert_eq!(marker.depth, 1);
        assert_eq!(marker.parent, None);
        assert_eq!(marker.transform.scale, scale);
    }
    // Its entities have derived guids, never the level's own, and are placed.
    for local in 1..=3u64 {
        assert!(rig.by_guid(local).is_none(), "local guid {local} is live");
        let a = derive(0x700, local);
        assert_eq!(
            rig.pos(a),
            Pos {
                x: 500.0 + local as f64,
                y: 2.0,
                z: 600.0
            }
        );
        assert_eq!(
            rig.prop(a),
            Prop {
                serial: local as i32,
                size_m: 1.0
            }
        );
        let b = derive(0x701, local);
        assert_eq!(
            rig.pos(b),
            Pos {
                x: -50.0 + 3.0 * local as f64,
                y: 0.0,
                z: 0.0
            }
        );
        assert_eq!(rig.prop(b).size_m, 3.0);
        assert_ne!(a, b);
    }
    assert_eq!(rig.activation.live_entities(), 2 + 6);
    let counters = rig.activation.counters();
    assert_eq!(counters.instances_spawned, 2);
    assert_eq!(counters.entities_spawned, 8);
    assert_eq!(
        counters.unknown_kind_payloads, 0,
        "the built-in kinds are known"
    );

    // What is live is exactly what the cook's check said it would be.
    let check = check_instances(&list.finish().unwrap(), &levels(), &[]).unwrap();
    let expected: BTreeSet<u64> = check
        .instance_guids
        .iter()
        .chain(&check.entity_guids)
        .copied()
        .collect();
    assert_eq!(rig.live_guids(c), expected);

    // Unwanted, everything goes.
    rig.streamer.set_wanted(c, false, None);
    rig.run(6);
    assert_eq!(rig.streamer.state(c), CellState::Unloaded);
    assert_eq!(rig.activation.live_entities(), 0);
    assert_eq!(rig.world.alive_count(), 0);
}

/// The gate: many placements of one level cost one cooked payload. 3,000 huts over two cells
/// read the hut's asset once per cell, and every entity has its own guid.
#[test]
fn three_thousand_instances_share_one_cooked_payload() {
    let cells = [cell(10, 10), cell(11, 10)];
    let mut payloads = Vec::new();
    let mut expected = 0usize;
    for (n, c) in cells.iter().enumerate() {
        let mut list = InstanceListBuilder::new();
        for i in 0..1_500u64 {
            list.add(instance(
                0x10_0000 * (n as u64 + 1) + i,
                HUT,
                at(i as f64 * 10.0, 0.0, n as f64 * 100.0),
            ));
        }
        let bytes = list.finish().unwrap();
        // 72 bytes a placement, against a level of three entities with two components each.
        assert_eq!(bytes.len(), 16 + 1_500 * 72);
        payloads.extend(cell_payloads(*c, None, &list, &levels()));
        expected += 1_500 * 4;
    }
    // One level payload per cell, the same asset in both: cooked once.
    let level_records: Vec<&Payload> = payloads.iter().filter(|p| p.1 == LEVEL).collect();
    assert_eq!(level_records.len(), 2);
    assert!(level_records.iter().all(|p| p.3 == HUT && p.4 == hut()));

    let mut rig = Rig::new(&payloads, 1_000);
    for c in cells {
        rig.streamer.set_wanted(c, true, None);
    }
    for _ in 0..40 {
        rig.step();
    }
    for c in cells {
        assert_eq!(rig.streamer.state(c), CellState::Active);
    }
    assert_eq!(
        rig.io.requests_for(HUT),
        2,
        "one read of the level per cell that needs it"
    );
    assert_eq!(rig.activation.live_entities(), expected);
    assert_eq!(rig.world.alive_count(), expected);
    assert_eq!(rig.activation.counters().instances_spawned, 3_000);
    assert_eq!(rig.activation.counters().guids_already_live, 0);
    // Every entity has a guid of its own.
    let mut guids = rig.live_guids(cells[0]);
    let second = rig.live_guids(cells[1]);
    assert_eq!(guids.len() + second.len(), expected);
    guids.extend(second);
    assert_eq!(guids.len(), expected);
    // And a place of its own.
    let a = rig.pos(derive(0x10_0000 + 7, 2));
    let b = rig.pos(derive(0x20_0000 + 7, 2));
    assert_eq!((a.x, a.z), (72.0, 0.0));
    assert_eq!((b.x, b.z), (72.0, 100.0));
}

#[test]
fn nested_instances_derive_again_at_every_level() {
    let c = cell(5, 5);
    let mut list = InstanceListBuilder::new();
    list.add(instance(0x900, CAMP, at(1000.0, 0.0, 1000.0)));
    list.add(instance(0x901, CAMP, at(2000.0, 0.0, 1000.0)));
    let mut rig = Rig::new(&cell_payloads(c, None, &list, &levels()), 2_000);
    rig.streamer.set_wanted(c, true, None);
    rig.run(6);
    assert_eq!(rig.streamer.state(c), CellState::Active);
    // Per camp: itself, its prop, two huts, six hut props.
    assert_eq!(rig.activation.live_entities(), 2 * 10);
    assert_eq!(rig.activation.counters().instances_spawned, 6);

    for (camp, x) in [(0x900u64, 1000.0), (0x901, 2000.0)] {
        assert_eq!(
            rig.pos(derive(camp, 1)),
            Pos {
                x,
                y: 0.0,
                z: 1000.0
            }
        );
        // The nested hut's guid derives from the camp's, and its entities from that.
        let hut_a = derive(camp, 10);
        let hut_b = derive(camp, 11);
        for (hut, local_instance) in [(hut_a, 10u64), (hut_b, 11)] {
            let marker = *rig
                .world
                .get::<LevelInstance>(rig.by_guid(hut).unwrap())
                .unwrap();
            assert_eq!(marker.level, HUT);
            assert_eq!(marker.depth, 2);
            assert_eq!(marker.parent, Some(EntityGuid(camp)));
            let _ = local_instance;
        }
        // Hut A sits 10 m along Z: its props run along X.
        let p = rig.pos(derive(hut_a, 2));
        assert!(close(p.x, x + 2.0) && close(p.z, 1010.0), "{p:?}");
        // Hut B sits 10 m back and is turned a quarter turn: its props run along -Z.
        let p = rig.pos(derive(hut_b, 2));
        assert!(close(p.x, x) && close(p.z, 990.0 - 2.0), "{p:?}");
        // Never the single derivation, and never a local guid.
        assert!(rig.by_guid(derive(camp, 2)).is_none());
        assert!(rig.by_guid(2).is_none());
    }
    // The two camps share every local guid and no derived one.
    assert_eq!(rig.live_guids(c).len(), 20);
}

/// A chain of levels, each placing the next: `depth` levels deep.
fn chain(depth: u128) -> BTreeMap<AssetId, Vec<u8>> {
    let mut all = BTreeMap::new();
    for d in 1..=depth {
        let mut level = LevelBuilder::new();
        add_prop(&mut level, 1, d as i32, (1.0, 0.0, 0.0));
        if d < depth {
            level
                .instances
                .add(instance(9, AssetId(0x2000 + d + 1), at(10.0, 0.0, 0.0)));
        }
        all.insert(AssetId(0x2000 + d), level.finish().unwrap());
    }
    all
}

/// Payloads for a cell that places the first level of `levels`, listing every level by hand
/// (the cook's check would refuse the ones this is used to break).
fn chain_payloads(c: CellId, levels: &BTreeMap<AssetId, Vec<u8>>) -> Vec<Payload> {
    let mut list = InstanceListBuilder::new();
    list.add(instance(0xA00, AssetId(0x2001), at(0.0, 0.0, 0.0)));
    let mut out = vec![(
        c,
        INSTANCES,
        None,
        list_asset(c, None),
        list.finish().unwrap(),
    )];
    for (asset, bytes) in levels {
        out.push((c, LEVEL, None, *asset, bytes.clone()));
    }
    out
}

#[test]
fn nesting_goes_four_deep_and_no_deeper() {
    let c = cell(6, 6);
    let mut rig = Rig::new(&chain_payloads(c, &chain(4)), 2_000);
    rig.streamer.set_wanted(c, true, None);
    rig.run(6);
    assert_eq!(rig.streamer.state(c), CellState::Active);
    // Derivation applied again at each level: instance, then entity.
    let mut guid = 0xA00u64;
    for depth in 1..=4u8 {
        let marker = *rig
            .world
            .get::<LevelInstance>(rig.by_guid(guid).unwrap())
            .unwrap();
        assert_eq!(marker.depth, depth);
        // Each level sits 10 m along X inside the one before; its prop 1 m further.
        let p = rig.pos(derive(guid, 1));
        assert!(
            close(p.x, 10.0 * f64::from(depth - 1) + 1.0),
            "depth {depth}: {p:?}"
        );
        assert_eq!(rig.prop(derive(guid, 1)).serial, i32::from(depth));
        guid = derive(guid, 9);
    }
    assert_eq!(rig.activation.live_entities(), 8);
    assert_eq!(MAX_INSTANCE_DEPTH, 4);

    // Five deep fails the cell, before anything of it is spawned.
    let mut rig = Rig::new(&chain_payloads(c, &chain(5)), 2_000);
    rig.streamer.set_wanted(c, true, None);
    rig.run(10);
    assert_eq!(rig.streamer.state(c), CellState::Unloaded);
    assert_eq!(
        rig.streamer.failure(c),
        Some(WorldError::InstanceDepth(4).to_string().as_str())
    );
    assert_eq!(rig.world.alive_count(), 0);
    assert_eq!(rig.activation.counters().entities_spawned, 0);

    // So does a level that places itself.
    let mut selfish = LevelBuilder::new();
    selfish
        .instances
        .add(instance(1, AssetId(0x2001), at(1.0, 0.0, 0.0)));
    let loops = BTreeMap::from([(AssetId(0x2001), selfish.finish().unwrap())]);
    let mut rig = Rig::new(&chain_payloads(c, &loops), 2_000);
    rig.streamer.set_wanted(c, true, None);
    rig.run(10);
    assert!(rig
        .streamer
        .failure(c)
        .unwrap()
        .contains("nesting exceeds depth 4"));
    assert_eq!(rig.world.alive_count(), 0);
}

/// A cell that places level 1 once, where levels 1 and 2 each place the next 16 times and
/// level 3 places an empty level 16 times, each of those placements with `per` overrides:
/// 4,096 × `per` overrides once expanded.
fn repeated_overrides(per: u64) -> (Vec<u8>, BTreeMap<AssetId, Vec<u8>>) {
    let asset = |n: u128| AssetId(0x4000 + n);
    let mut levels = BTreeMap::from([(asset(4), LevelBuilder::new().finish().unwrap())]);
    for n in 1..=3u128 {
        let mut level = LevelBuilder::new();
        for guid in 1..=16u64 {
            let mut placed = instance(guid, asset(n + 1), at(guid as f64, 0.0, 0.0));
            if n == 3 {
                placed.overrides = (1..=per)
                    .map(|local| InstanceOverride {
                        path: vec![local],
                        type_path: prop_path().to_string(),
                        patch: set_serial(local as i32),
                    })
                    .collect();
            }
            level.instances.add(placed);
        }
        levels.insert(asset(n), level.finish().unwrap());
    }
    let mut list = InstanceListBuilder::new();
    list.add(instance(0xA00, asset(1), at(0.0, 0.0, 0.0)));
    (list.finish().unwrap(), levels)
}

#[test]
fn overrides_repeated_past_the_cap_are_refused() {
    assert_eq!(MAX_EXPANDED_OVERRIDES, 262_144);
    let expand = |per| {
        let (list, levels) = repeated_overrides(per);
        let parsed = InstanceList::parse(&list).unwrap();
        let lookup = |asset: AssetId| levels.get(&asset).map(Vec::as_slice);
        expand_instances(&parsed, &lookup)
            .map(|expansion| expansion.overrides.values().map(Vec::len).sum::<usize>())
    };
    // 64 a placement is the cap exactly; 65 is over it, and the list is refused, not expanded.
    assert_eq!(expand(64).unwrap(), MAX_EXPANDED_OVERRIDES);
    assert_eq!(
        expand(65).unwrap_err(),
        WorldError::Budget(format!(
            "a cell's level instances expand to more than {MAX_EXPANDED_OVERRIDES} overrides"
        ))
    );
}

fn set_serial(value: i32) -> Patch {
    Patch::new(vec![PatchOp::Set {
        path: Path::root().field("serial"),
        value: Value::I32(value),
    }])
}

#[test]
fn overrides_patch_components_and_the_outermost_placement_wins() {
    // A village places a camp and overrides, inside it, a prop of the camp and a prop of one
    // of the camp's huts. The camp level itself overrides the same hut prop, and another.
    let mut camp = LevelBuilder::new();
    add_prop(&mut camp, 1, 100, (0.0, 0.0, 0.0));
    camp.instances.add(InstanceDesc {
        overrides: vec![
            InstanceOverride {
                path: vec![2],
                type_path: prop_path().to_string(),
                patch: set_serial(20),
            },
            InstanceOverride {
                path: vec![3],
                type_path: prop_path().to_string(),
                patch: set_serial(30),
            },
        ],
        ..instance(10, HUT, at(0.0, 0.0, 10.0))
    });
    let levels = BTreeMap::from([(HUT, hut()), (CAMP, camp.finish().unwrap())]);

    let c = cell(7, 7);
    let mut list = InstanceListBuilder::new();
    list.add(InstanceDesc {
        overrides: vec![
            InstanceOverride {
                path: vec![1],
                type_path: prop_path().to_string(),
                patch: set_serial(111),
            },
            InstanceOverride {
                path: vec![10, 2],
                type_path: prop_path().to_string(),
                patch: set_serial(222),
            },
            // A position override is in the level's space: it is placed, then patched, so
            // the patch sets the world value.
            InstanceOverride {
                path: vec![10, 1],
                type_path: pos_path().to_string(),
                patch: Patch::new(vec![PatchOp::Set {
                    path: Path::root().field("y"),
                    value: Value::F64(9.5),
                }]),
            },
        ],
        ..instance(0xB00, CAMP, at(100.0, 0.0, 0.0))
    });
    // A second camp with no overrides shows the level is untouched.
    list.add(instance(0xB01, CAMP, at(200.0, 0.0, 0.0)));
    let mut rig = Rig::new(&cell_payloads(c, None, &list, &levels), 2_000);
    rig.streamer.set_wanted(c, true, None);
    rig.run(6);
    assert_eq!(rig.streamer.state(c), CellState::Active);

    let hut = derive(0xB00, 10);
    assert_eq!(rig.prop(derive(0xB00, 1)).serial, 111);
    // Both the camp and the village override hut prop 2: the village, outermost, wins.
    assert_eq!(rig.prop(derive(hut, 2)).serial, 222);
    // Only the camp overrides hut prop 3.
    assert_eq!(rig.prop(derive(hut, 3)).serial, 30);
    assert_eq!(rig.prop(derive(hut, 1)).serial, 1);
    // The size the override did not name is kept.
    assert_eq!(rig.prop(derive(hut, 2)).size_m, 1.0);
    let p = rig.pos(derive(hut, 1));
    assert!(
        close(p.x, 101.0) && close(p.y, 9.5) && close(p.z, 10.0),
        "{p:?}"
    );

    // The other camp has the camp level's own overrides and none of the village's.
    let other = derive(0xB01, 10);
    assert_eq!(rig.prop(derive(0xB01, 1)).serial, 100);
    assert_eq!(rig.prop(derive(other, 2)).serial, 20);
    assert_eq!(rig.prop(derive(other, 3)).serial, 30);
    assert_eq!(rig.pos(derive(other, 1)).y, 0.0);
    // 3 of the village's, and the camp's 2 in each of two camps.
    assert_eq!(
        rig.activation.counters().instance_overrides_applied,
        3 + 2 * 2
    );
}

#[test]
fn instance_spawning_is_sliced_and_undone_part_way() {
    let c = cell(8, 8);
    let mut list = InstanceListBuilder::new();
    for i in 0..10u64 {
        list.add(instance(0xC00 + i, CAMP, at(i as f64 * 100.0, 0.0, 0.0)));
    }
    let mut rig = Rig::new(&cell_payloads(c, None, &list, &levels()), 7);
    rig.streamer.set_wanted(c, true, None);
    let mut last = 0usize;
    let mut ticks = 0;
    while rig.streamer.state(c) != CellState::Active {
        rig.step();
        ticks += 1;
        let now = rig.activation.live_entities();
        assert!(now - last <= 7, "{} entities in one tick", now - last);
        last = now;
        assert!(ticks < 100);
    }
    assert_eq!(last, 100);
    assert!(ticks >= 100 / 7);

    // Unwanted part way through coming back: what was spawned is despawned, sliced too.
    rig.streamer.set_wanted(c, false, None);
    while rig.streamer.state(c) != CellState::Unloaded {
        rig.step();
        let now = rig.activation.live_entities();
        assert!(last - now <= 7);
        last = now;
    }
    assert_eq!(rig.world.alive_count(), 0);
    rig.streamer.set_wanted(c, true, None);
    for _ in 0..200 {
        rig.step();
        if rig.activation.live_entities() >= 40 {
            break;
        }
    }
    assert_eq!(rig.streamer.state(c), CellState::Activating);
    rig.streamer.set_wanted(c, false, None);
    rig.run(40);
    assert_eq!(rig.streamer.state(c), CellState::Unloaded);
    assert_eq!(rig.world.alive_count(), 0);
    let counters = rig.activation.counters();
    assert_eq!(counters.entities_spawned, counters.entities_despawned);
}

/// WPART-24: every level is parsed once when the cell is staged, not again for each
/// instance of it on each tick.
#[test]
fn each_level_is_parsed_once_however_many_instances_and_ticks() {
    let c = cell(8, 9);
    let mut list = InstanceListBuilder::new();
    for i in 0..10u64 {
        list.add(instance(0xD00 + i, CAMP, at(i as f64 * 100.0, 0.0, 0.0)));
    }
    let payloads = cell_payloads(c, None, &list, &levels());
    let level_payloads = payloads.iter().filter(|p| p.1 == LEVEL).count() as u64;
    assert!(level_payloads >= 1);
    let mut rig = Rig::new(&payloads, 3);
    rig.streamer.set_wanted(c, true, None);
    let mut ticks = 0;
    while rig.streamer.state(c) != CellState::Active {
        rig.step();
        ticks += 1;
        assert!(ticks < 200);
    }
    assert_eq!(rig.activation.live_entities(), 100);
    assert!(ticks >= 100 / 3);
    assert_eq!(rig.activation.counters().payloads_parsed, level_payloads);
}

#[test]
fn an_instance_entity_that_is_already_live_is_skipped_not_failed() {
    let c = cell(9, 9);
    let mut list = InstanceListBuilder::new();
    list.add(instance(0xD00, HUT, at(0.0, 0.0, 0.0)));
    let mut rig = Rig::new(&cell_payloads(c, None, &list, &levels()), 2_000);
    // One of the instance's entities is already live (carried out of the cell, or
    // persistent), and so is the instance's own entity.
    let carried = rig.world.spawn();
    rig.world
        .assign_guid(carried, EntityGuid(derive(0xD00, 2)))
        .unwrap();
    rig.world
        .insert(
            carried,
            Prop {
                serial: -9,
                size_m: 0.0,
            },
        )
        .unwrap();
    let holder = rig.world.spawn();
    rig.world.assign_guid(holder, EntityGuid(0xD00)).unwrap();

    rig.streamer.set_wanted(c, true, None);
    rig.run(6);
    // The cell is active, the live ones were kept, and the rest spawned.
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert_eq!(rig.streamer.failure(c), None);
    assert_eq!(rig.by_guid(derive(0xD00, 2)), Some(carried));
    assert_eq!(rig.world.get::<Prop>(carried).unwrap().serial, -9);
    assert_eq!(rig.by_guid(0xD00), Some(holder));
    assert!(rig.world.get::<LevelInstance>(holder).is_none());
    assert_eq!(rig.activation.counters().guids_already_live, 2);
    assert_eq!(rig.activation.live_entities(), 2);
    assert_eq!(rig.prop(derive(0xD00, 1)).serial, 1);

    // The cell going leaves the ones it did not spawn.
    rig.streamer.set_wanted(c, false, None);
    rig.run(6);
    assert!(rig.world.is_alive(carried) && rig.world.is_alive(holder));
    assert_eq!(rig.world.alive_count(), 2);
}

#[test]
fn a_cell_whose_instances_do_not_expand_fails_before_anything_spawns() {
    let c = cell(2, 2);
    let mut list = InstanceListBuilder::new();
    list.add(instance(0xE00, CAMP, at(0.0, 0.0, 0.0)));
    let list_bytes = list.finish().unwrap();
    let mut base = EntityPayloadBuilder::new();
    base.add_value(
        42,
        prop_path(),
        &Prop {
            serial: 1,
            size_m: 1.0,
        }
        .to_value(),
    );
    let base = (c, ENTITIES, None, AssetId(0x4242), base.finish().unwrap());
    let list_payload = (c, INSTANCES, None, list_asset(c, None), list_bytes);

    let failure = |extra: Vec<Payload>| {
        let mut payloads = vec![base.clone(), list_payload.clone()];
        payloads.extend(extra);
        let mut rig = Rig::new(&payloads, 2_000);
        rig.streamer.set_wanted(c, true, None);
        rig.run(10);
        assert_eq!(rig.streamer.state(c), CellState::Unloaded);
        // Not even the cell's ordinary entities were spawned.
        assert_eq!(rig.world.alive_count(), 0);
        assert_eq!(rig.activation.counters().entities_spawned, 0);
        rig.streamer.failure(c).unwrap().to_string()
    };
    // The camp's level is not among the payloads.
    assert!(failure(vec![]).contains("not among the payloads"));
    // The camp is there and the hut nested in it is not.
    assert!(failure(vec![(c, LEVEL, None, CAMP, camp())]).contains("not among the payloads"));
    // A level that does not read.
    let why = failure(vec![
        (c, LEVEL, None, CAMP, camp()),
        (c, LEVEL, None, HUT, b"junk".to_vec()),
    ]);
    assert!(why.contains("level"), "{why}");
    // A list that does not read.
    let mut rig = Rig::new(
        &[(
            c,
            INSTANCES,
            None,
            list_asset(c, None),
            b"MLINjunk".to_vec(),
        )],
        2_000,
    );
    rig.streamer.set_wanted(c, true, None);
    rig.run(10);
    assert!(rig
        .streamer
        .failure(c)
        .unwrap()
        .contains("failed to decode"));

    // A placer that refuses a value fails the cell, and what was spawned is undone.
    let mut rig = Rig::new(
        &[
            base.clone(),
            list_payload.clone(),
            (c, LEVEL, None, CAMP, camp()),
            (c, LEVEL, None, HUT, hut()),
        ],
        2_000,
    );
    rig.activation = Activation::new(PartitionRole::Client);
    rig.activation
        .register_instance_placer(
            pos_path(),
            Box::new(|_: &mut Value, _: &InstanceTransform| Err("no room".to_string())),
        )
        .unwrap();
    rig.streamer.set_wanted(c, true, None);
    rig.run(10);
    assert!(rig.streamer.failure(c).unwrap().contains("no room"));
    assert_eq!(rig.world.alive_count(), 0);
}

#[test]
fn instances_in_a_layer_come_and_go_with_it() {
    let c = cell(4, 4);
    let mut base = InstanceListBuilder::new();
    base.add(instance(0xF00, HUT, at(0.0, 0.0, 0.0)));
    let mut night = InstanceListBuilder::new();
    night.add(instance(0xF10, CAMP, at(50.0, 0.0, 0.0)));
    let mut payloads = cell_payloads(c, None, &base, &levels());
    payloads.extend(cell_payloads(c, Some(NIGHT), &night, &levels()));
    let mut rig = Rig::new(&payloads, 2_000);
    rig.streamer.set_wanted(c, true, None);
    rig.run(6);
    assert_eq!(rig.streamer.state(c), CellState::Active);
    assert_eq!(rig.activation.live_entities(), 4);
    let base_entities: Vec<Entity> = rig.activation.entities(c).to_vec();

    for _ in 0..3 {
        rig.streamer.set_layer_state(NIGHT, LayerState::Active);
        rig.run(8);
        assert!(rig.streamer.layers_settled());
        assert_eq!(rig.activation.layer_entities(c, NIGHT).len(), 10);
        assert_eq!(rig.activation.live_entities(), 14);
        let p = rig.pos(derive(derive(0xF10, 10), 3));
        assert!(close(p.x, 53.0) && close(p.z, 10.0), "{p:?}");

        rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
        rig.run(8);
        assert!(rig.streamer.layers_settled());
        assert_eq!(rig.activation.live_entities(), 4);
        assert!(rig.by_guid(0xF10).is_none());
        // The base hut is the same entities throughout.
        assert_eq!(rig.activation.entities(c), base_entities.as_slice());
        assert_eq!(rig.streamer.state(c), CellState::Active);
    }
    assert_eq!(rig.streamer.counters().deactivated, 0);

    // With the layer on when the cell loads, both lists come up in the one load.
    let mut rig = Rig::new(&payloads, 2_000);
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.streamer.set_wanted(c, true, None);
    rig.run(6);
    assert_eq!(rig.activation.entities(c).len(), 4);
    assert_eq!(rig.activation.layer_entities(c, NIGHT).len(), 10);
    rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
    rig.run(8);
    assert_eq!(rig.activation.live_entities(), 4);
}

/// A payload kind, to show the instance kinds cannot be taken.
struct Named(&'static str);

impl CellPayloadKind for Named {
    fn name(&self) -> &'static str {
        self.0
    }
    fn server_relevant(&self) -> bool {
        true
    }
    fn on_loaded(
        &mut self,
        _cell: CellId,
        _layer: Option<DataLayerId>,
        _bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        Ok(())
    }
    fn on_activate(&mut self, _cell: CellId, _world: &mut World) {}
    fn on_deactivate(&mut self, _cell: CellId, _world: &mut World) {}
    fn on_unloaded(&mut self, _cell: CellId, _world: &mut World) {}
}

#[test]
fn the_instance_kinds_and_placers_are_registered_once() {
    let mut activation = Activation::new(PartitionRole::Server);
    for name in [INSTANCES_KIND, LEVEL_KIND, ENTITIES_KIND] {
        assert!(activation
            .register_payload_kind(Box::new(Named(name)))
            .is_err());
    }
    activation
        .register_payload_kind(Box::new(Named("nav")))
        .unwrap();
    activation
        .register_instance_placer(pos_path(), Box::new(place_pos))
        .unwrap();
    assert!(matches!(
        activation.register_instance_placer(pos_path(), Box::new(place_pos)),
        Err(WorldError::BadInstances(_))
    ));

    // A server spawns instances like a client: they are gameplay content.
    let c = cell(1, 1);
    let mut list = InstanceListBuilder::new();
    list.add(instance(0x111, HUT, at(7.0, 0.0, 0.0)));
    let mut rig = Rig::new(&cell_payloads(c, None, &list, &levels()), 2_000);
    rig.activation = activation;
    rig.streamer.set_wanted(c, true, None);
    rig.run(6);
    assert_eq!(rig.activation.live_entities(), 4);
    // Position placed; the size has no placer on this pipeline and is as authored.
    assert_eq!(rig.pos(derive(0x111, 1)).x, 8.0);
}

/// Two runs give the same entities in the same order, whatever order the cook was fed.
#[test]
fn the_same_content_spawns_the_same_way() {
    let c = cell(12, 3);
    let descs: Vec<InstanceDesc> = (0..12u64)
        .map(|i| {
            instance(
                0x5000 + i * 7,
                if i % 3 == 0 { CAMP } else { HUT },
                at(i as f64, 0.0, 0.0),
            )
        })
        .collect();
    let spawn = |descs: &mut dyn Iterator<Item = &InstanceDesc>| {
        let mut list = InstanceListBuilder::new();
        for desc in descs {
            list.add(desc.clone());
        }
        let mut rig = Rig::new(&cell_payloads(c, None, &list, &levels()), 9);
        rig.streamer.set_wanted(c, true, None);
        rig.run(40);
        assert_eq!(rig.streamer.state(c), CellState::Active);
        rig.activation
            .entities(c)
            .iter()
            .map(|entity| {
                (
                    *entity,
                    rig.world.get::<EntityGuid>(*entity).unwrap().0,
                    rig.world.get::<Pos>(*entity).copied(),
                )
            })
            .collect::<Vec<_>>()
    };
    let forward = spawn(&mut descs.iter());
    let backward = spawn(&mut descs.iter().rev());
    assert_eq!(forward.len(), 4 * 10 + 8 * 4);
    assert_eq!(forward, backward);
}
