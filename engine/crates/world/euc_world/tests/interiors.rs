//! WPART-15's gates on hand-built worlds over a scripted disk: interiors stream through the
//! portal graph by path distance and door state, activate as a diff on their active host, and
//! are counted as pop-ins and holes when they are late.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_ecs::{Component, EntityGuid, World, WorldDesc};
use euc_math::{DAabb, DVec3, Vec3, WorldPos};
use euc_reflect::settings::{Catalogue, ModuleSettings, Resolved, SettingValue, Values};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellPayloadKind, CellState, GridDesc, InteriorConfig, InteriorId,
    InteriorWant, LevelInstance, PartitionRole, PartitionSettings, PayloadRecord, PlannerConfig,
    PlannerSource, PortalId, PortalKind, PortalRecord, PressureInput, ScriptedIo, SourcePriority,
    StreamConfig, WorldError, WorldManifest, WorldPartition, ENTITIES_KIND, INSTANCES_KIND,
    LEVEL_KIND,
};
use euc_world_cook::{
    EntityPayloadBuilder, InstanceDesc, InstanceListBuilder, InteriorDesc, LevelBuilder,
    ManifestBuilder,
};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
}

impl Component for Prop {}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);
const INSTANCES: u64 = payload_kind_hash(INSTANCES_KIND);
const LEVEL: u64 = payload_kind_hash(LEVEL_KIND);
const NAV: u64 = payload_kind_hash("nav");

const SHOP: InteriorId = InteriorId(1);
const BACK: InteriorId = InteriorId(2);
const STREET_DOOR: PortalId = PortalId(10);
const INNER_DOOR: PortalId = PortalId(20);

fn pos(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn bounds(min: [f64; 3], max: [f64; 3]) -> DAabb {
    DAabb {
        min: pos(min[0], min[1], min[2]),
        max: pos(max[0], max[1], max[2]),
    }
}

fn prop_path() -> &'static str {
    Prop::type_info().path
}

/// The guid of entity `index` of interior `room`.
fn room_guid(room: u32, index: u32) -> u64 {
    (u64::from(room) << 32) | u64::from(index + 1)
}

/// The guid of exterior prop `index` of the host.
fn street_guid(index: u32) -> u64 {
    0x7E00_0000_0000 | u64::from(index + 1)
}

fn props(guids: impl Iterator<Item = u64>) -> Vec<u8> {
    let mut builder = EntityPayloadBuilder::new();
    for guid in guids {
        builder.add_value(guid, prop_path(), &Prop { serial: 0 }.to_value());
    }
    builder.finish().unwrap()
}

fn record(kind: u64, asset: AssetId, bytes: &[u8]) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer: None,
        asset,
        level: 0,
        stored_bytes: bytes.len() as u32,
        raw_bytes: bytes.len() as u32,
    }
}

fn door(id: PortalId, from: InteriorId, to: Option<InteriorId>, at: WorldPos) -> PortalRecord {
    PortalRecord {
        id,
        from,
        to,
        kind: PortalKind::Door,
        flags: 0,
        door: Some(EntityGuid(0xD000 + u64::from(id.0))),
        centre: at,
        normal: [1.0, 0.0, 0.0],
        half_extents: [0.6, 1.1],
    }
}

/// A world under construction: interiors with props, portals, and props on every host.
struct Plan {
    builder: ManifestBuilder,
    io: ScriptedIo,
    hosts: BTreeSet<CellId>,
}

impl Plan {
    fn new() -> Self {
        Self {
            builder: ManifestBuilder::new(GridDesc::default()),
            io: ScriptedIo::new(7),
            hosts: BTreeSet::new(),
        }
    }

    fn room(&mut self, id: InteriorId, min: [f64; 3], max: [f64; 3], count: u32) -> &mut Self {
        let b = bounds(min, max);
        self.builder.add_interior(InteriorDesc { id, bounds: b });
        self.hosts.insert(GridDesc::default().assign(b).cell);
        if count > 0 {
            let bytes = props((0..count).map(|i| room_guid(id.0, i)));
            let asset = AssetId(0x1_0000 + u128::from(id.0));
            self.builder
                .add_interior_payload(id, record(ENTITIES, asset, &bytes));
            self.io.insert(asset, 0, bytes);
        }
        self
    }

    fn payload(&mut self, id: InteriorId, kind: u64, asset: AssetId, bytes: Vec<u8>) -> &mut Self {
        self.builder
            .add_interior_payload(id, record(kind, asset, &bytes));
        self.io.insert(asset, 0, bytes);
        self
    }

    fn portal(&mut self, portal: PortalRecord) -> &mut Self {
        self.builder.add_portal(portal);
        self
    }

    fn finish(&mut self) -> (WorldManifest, ScriptedIo) {
        for host in self.hosts.clone() {
            let bytes = props((0..3).map(street_guid));
            let asset = AssetId((1 << 120) | u128::from(host.to_bits()));
            self.builder
                .add_payload(host, record(ENTITIES, asset, &bytes));
            self.io.insert(asset, 0, bytes);
        }
        let manifest = WorldManifest::open(self.builder.finish().unwrap()).unwrap();
        let io = std::mem::replace(&mut self.io, ScriptedIo::new(7));
        (manifest, io)
    }
}

/// A shop (1, 50 props) whose street door is at x = 20 on the line z = 30, and a back room
/// (2, 20 props) behind an inner door 20 m further in. Both doors start closed.
fn shop() -> Plan {
    let mut plan = Plan::new();
    plan.room(SHOP, [20.0, 0.0, 20.0], [40.0, 5.0, 40.0], 50)
        .room(BACK, [40.0, 0.0, 20.0], [50.0, 5.0, 40.0], 20)
        .portal(door(STREET_DOOR, SHOP, None, pos(20.0, 1.0, 30.0)))
        .portal(door(INNER_DOOR, SHOP, Some(BACK), pos(40.0, 1.0, 30.0)));
    plan
}

fn host() -> CellId {
    GridDesc::default()
        .assign(bounds([20.0, 0.0, 20.0], [40.0, 5.0, 40.0]))
        .cell
}

fn new_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Prop>();
    world
}

/// No exterior cell is wanted for its own sake: only interior hosts stream.
fn planner() -> PlannerConfig {
    PlannerConfig {
        load_radius_m: [-1.0; 16],
        ..PlannerConfig::default()
    }
}

struct Rig {
    partition: WorldPartition,
    io: ScriptedIo,
    world: World,
    tick: u64,
}

impl Rig {
    fn with(plan: &mut Plan, latency: u32, slice: u32, stream: StreamConfig) -> Self {
        let (manifest, mut io) = plan.finish();
        io.set_latency(latency, 0);
        let mut partition = WorldPartition::new(
            manifest,
            PartitionRole::Client,
            planner(),
            StreamConfig {
                activate_slice_entities: slice,
                ..stream
            },
        )
        .with_interiors(InteriorConfig::default());
        partition.set_pressure_input(PressureInput::Fixed(euc_memory::PressureLevel::Ok));
        Self {
            partition,
            io,
            world: new_world(),
            tick: 0,
        }
    }

    fn new(plan: &mut Plan) -> Self {
        Self::with(plan, 2, 2_000, StreamConfig::default())
    }

    fn step(&mut self, sources: &[PlannerSource]) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.partition
            .update_with_sources(self.tick, sources, &mut self.world, &mut self.io);
    }

    fn run(&mut self, sources: &[PlannerSource], ticks: u32) {
        for _ in 0..ticks {
            self.step(sources);
        }
    }

    fn at(&mut self, x: f64, ticks: u32) {
        self.run(&[player(x, 30.0)], ticks);
    }

    fn state(&self, interior: InteriorId) -> CellState {
        self.partition.interior_state(interior)
    }

    fn live(&self, guid: u64) -> bool {
        self.world.guid_entity(EntityGuid(guid)).is_some()
    }
}

fn player(x: f64, z: f64) -> PlannerSource {
    PlannerSource::new(pos(x, 1.0, z), SourcePriority::Player)
}

#[test]
fn loads_inside_the_stream_radius_and_activates_inside_the_activate_radius() {
    let mut rig = Rig::new(&mut shop());
    // 50 m from the street door: nothing.
    rig.at(-30.0, 20);
    assert_eq!(rig.state(SHOP), CellState::Unloaded);
    assert_eq!(rig.partition.cell_state(host()), CellState::Unloaded);
    // 30 m: the shop is staged, nothing of it live; the back room (50 m by the doors) is not.
    rig.at(-10.0, 20);
    assert_eq!(rig.state(SHOP), CellState::Loaded);
    assert_eq!(rig.state(BACK), CellState::Unloaded);
    assert!(!rig.live(room_guid(1, 0)));
    assert_eq!(rig.partition.cell_state(host()), CellState::Active);
    // 10 m: the shop is live and the back room (30 m) staged.
    rig.at(10.0, 20);
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(rig.state(BACK), CellState::Loaded);
    assert!((0..50).all(|i| rig.live(room_guid(1, i))));
    assert!(!rig.live(room_guid(2, 0)));
    // A loaded want is due when the source would reach the activate radius.
    assert!(rig.partition.planner().interior_due_tick(BACK).is_some());
}

#[test]
fn an_open_path_activates_at_the_stream_radius() {
    let mut rig = Rig::new(&mut shop());
    assert!(rig.partition.set_portal_openness(STREET_DOOR, 1.0));
    rig.at(-10.0, 20);
    assert_eq!(
        rig.state(SHOP),
        CellState::Active,
        "30 m through an open door"
    );
    assert_eq!(rig.state(BACK), CellState::Unloaded);
    // Both doors open: the back room, 40 m along open portals, is live too.
    assert!(rig.partition.set_portal_openness(INNER_DOOR, 0.3));
    rig.at(0.0, 20);
    assert_eq!(rig.state(BACK), CellState::Active);
    // The street door closes: 20 m is past the activate radius's margin, so the shop goes
    // back to staged, and the back room, 40 m by a closed door, too.
    assert!(rig.partition.set_portal_openness(STREET_DOOR, 0.0));
    rig.at(0.0, 20);
    assert_eq!(rig.state(SHOP), CellState::Loaded);
    assert_eq!(rig.state(BACK), CellState::Loaded);
    assert!(!rig.live(room_guid(1, 0)));
}

#[test]
fn an_open_path_out_of_sight_stays_staged_until_it_is_seen() {
    // The shop with its inner door in the far corner, 12 m off the street door's line.
    let mut plan = Plan::new();
    plan.room(SHOP, [20.0, 0.0, 10.0], [40.0, 5.0, 50.0], 50)
        .room(BACK, [40.0, 0.0, 10.0], [50.0, 5.0, 50.0], 20)
        .portal(door(STREET_DOOR, SHOP, None, pos(20.0, 1.0, 30.0)))
        .portal(door(INNER_DOOR, SHOP, Some(BACK), pos(40.0, 1.0, 42.0)));
    let mut rig = Rig::new(&mut plan);
    for portal in [STREET_DOOR, INNER_DOOR] {
        assert!(rig.partition.set_portal_openness(portal, 1.0));
    }
    // 12 m out on the street door's line: the shop is seen; the back room, 35 m along open
    // doors, is round the corner.
    rig.at(8.0, 30);
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(rig.state(BACK), CellState::Loaded);
    // To the side, in line with both doors: it is seen, at the same distance.
    let aside = [player(9.0, 23.4)];
    rig.run(&aside, 30);
    assert_eq!(rig.state(BACK), CellState::Active);
    // Seen once, it stays while the way to it is open and within the stream radius's margin.
    rig.at(8.0, 30);
    assert_eq!(rig.state(BACK), CellState::Active);
    // A closed door shows nothing.
    assert!(rig.partition.set_portal_openness(INNER_DOOR, 0.0));
    rig.run(&aside, 30);
    assert_eq!(rig.state(BACK), CellState::Loaded);
}

#[test]
fn an_open_room_round_a_corner_is_live_before_the_source_is_near() {
    // Its door is in the shop's south wall, just inside: out of sight from the street, 15 m away
    // by the doors while the source is still outside.
    let mut plan = Plan::new();
    plan.room(SHOP, [20.0, 0.0, 20.0], [60.0, 5.0, 40.0], 50)
        .room(BACK, [20.0, 0.0, 10.0], [60.0, 5.0, 20.0], 20)
        .portal(door(STREET_DOOR, SHOP, None, pos(20.0, 1.0, 30.0)))
        .portal(PortalRecord {
            normal: [0.0, 0.0, 1.0],
            ..door(INNER_DOOR, SHOP, Some(BACK), pos(22.0, 1.0, 20.0))
        });
    let mut rig = Rig::new(&mut plan);
    for portal in [STREET_DOOR, INNER_DOOR] {
        assert!(rig.partition.set_portal_openness(portal, 1.0));
    }
    let mut staged = false;
    // From 50 m out to 5 m inside.
    for i in 0..660 {
        rig.step(&[moving(-30.0 + f64::from(i) * 5.0 / 60.0, 5.0)]);
        staged |= rig.state(BACK) == CellState::Loaded;
    }
    assert!(staged, "out of sight it was only staged");
    assert_eq!(rig.state(BACK), CellState::Active);
    // It takes a tick or two to go live, and that was before the source was near.
    assert_eq!(rig.partition.stats().interior_pop_in_events, 0);
}

#[test]
fn a_sealed_portal_streams_nothing_behind_it() {
    let mut rig = Rig::new(&mut shop());
    assert!(rig.partition.set_portal_sealed(STREET_DOOR, true));
    rig.at(10.0, 30);
    assert_eq!(rig.state(SHOP), CellState::Unloaded);
    assert_eq!(rig.state(BACK), CellState::Unloaded);
    assert_eq!(rig.partition.cell_state(host()), CellState::Unloaded);
    // Unsealed, it streams; the inner door sealed keeps the back room out even from 15 m.
    assert!(rig.partition.set_portal_sealed(STREET_DOOR, false));
    assert!(rig.partition.set_portal_sealed(INNER_DOOR, true));
    rig.at(25.0, 30);
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(rig.state(BACK), CellState::Unloaded);
    assert!(!rig.partition.set_portal_sealed(PortalId(999), true));
}

#[test]
fn distance_runs_through_the_portal_graph() {
    // A back room right behind the shop's wall whose only door is round the far side.
    let back = InteriorId(3);
    let mut plan = Plan::new();
    plan.room(SHOP, [20.0, 0.0, 20.0], [40.0, 5.0, 40.0], 5)
        .room(back, [40.0, 0.0, 20.0], [50.0, 5.0, 40.0], 5)
        .portal(door(STREET_DOOR, SHOP, None, pos(20.0, 1.0, 30.0)))
        .portal(door(PortalId(30), back, None, pos(50.0, 1.0, 38.0)));
    let mut rig = Rig::new(&mut plan);
    // Inside the shop, 5 m from the back room's wall: by the doors it is 15 + 31 m away.
    rig.at(35.0, 30);
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(rig.state(back), CellState::Unloaded);
    let straight = 40.0 - 35.0;
    assert!(straight < 10.0);
}

#[test]
fn the_source_inside_keeps_its_interior_active() {
    let mut rig = Rig::new(&mut shop());
    rig.at(30.0, 10);
    assert_eq!(rig.state(SHOP), CellState::Active);
    // Sealed behind the source: it is inside, so the shop stays.
    rig.partition.set_portal_sealed(STREET_DOOR, true);
    for _ in 0..300 {
        rig.at(30.0, 1);
        assert_eq!(rig.state(SHOP), CellState::Active);
    }
    let occupied: Vec<_> = rig.partition.planner().interiors_occupied().collect();
    assert_eq!(occupied, [SHOP]);
}

#[test]
fn wants_are_kept_to_the_margin() {
    let mut rig = Rig::new(&mut shop());
    let want = |rig: &Rig| {
        rig.partition
            .planner()
            .wanted_interiors()
            .find(|(id, _)| *id == SHOP)
            .map(|(_, want)| want)
    };
    rig.at(10.0, 20);
    assert_eq!(want(&rig), Some(InteriorWant::Active));
    // 17 m: past 15, within 18.75.
    rig.at(3.0, 20);
    assert_eq!(want(&rig), Some(InteriorWant::Active));
    assert_eq!(rig.state(SHOP), CellState::Active);
    rig.at(0.0, 20);
    assert_eq!(want(&rig), Some(InteriorWant::Loaded));
    // 45 m: past 40, within 50, and wanted already.
    rig.at(-25.0, 20);
    assert_eq!(want(&rig), Some(InteriorWant::Loaded));
    rig.at(-31.0, 20);
    assert_eq!(want(&rig), None);
    assert_eq!(rig.state(SHOP), CellState::Unloaded);
    // Coming back, 45 m is not enough to want it again.
    rig.at(-25.0, 20);
    assert_eq!(want(&rig), None);
}

#[test]
fn a_wanted_interior_keeps_its_host() {
    let mut rig = Rig::with(&mut shop(), 2, 2_000, StreamConfig::default());
    rig.at(10.0, 20);
    // No load radius wants the host: the interior does, past every budget.
    assert!(rig.partition.planner().wanted().any(|c| c == host()));
    assert_eq!(rig.partition.cell_state(host()), CellState::Active);
    // The same with budgets that would hold back anything else.
    let mut tight = shop();
    let (manifest, mut io) = tight.finish();
    io.set_latency(2, 0);
    let mut partition = WorldPartition::new(
        manifest,
        PartitionRole::Client,
        PlannerConfig {
            max_resident_cells: 1,
            stream_inflight_bytes: 1,
            ..planner()
        },
        StreamConfig::default(),
    );
    partition.set_pressure_input(PressureInput::Fixed(euc_memory::PressureLevel::Ok));
    let mut world = new_world();
    // A pin elsewhere takes the one resident slot.
    partition.pin_region(bounds([5_000.0, 0.0, 5_000.0], [5_001.0, 1.0, 5_001.0]));
    for tick in 1..40 {
        io.set_tick(tick);
        partition.update_with_sources(tick, &[player(30.0, 30.0)], &mut world, &mut io);
    }
    assert_eq!(partition.cell_state(host()), CellState::Active);
    assert_eq!(partition.interior_state(SHOP), CellState::Active);
    // Gone from everywhere: the host goes too.
    rig.at(-500.0, 30);
    assert!(!rig.partition.planner().wanted().any(|c| c == host()));
    assert_eq!(rig.partition.cell_state(host()), CellState::Unloaded);
}

#[test]
fn a_host_takes_its_interiors_down_first() {
    let mut rig = Rig::with(&mut shop(), 2, 10, StreamConfig::default());
    rig.at(30.0, 40);
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(rig.state(BACK), CellState::Active);
    let mut interiors_gone = None;
    let mut host_left = None;
    for tick in 0..200 {
        rig.at(-500.0, 1);
        let gone = [SHOP, BACK]
            .iter()
            .all(|id| rig.state(*id) == CellState::Unloaded);
        if gone && interiors_gone.is_none() {
            interiors_gone = Some(tick);
        }
        if rig.partition.cell_state(host()) != CellState::Active && host_left.is_none() {
            host_left = Some(tick);
            // Nothing of the interiors is live when the host starts to go.
            assert!(gone, "the host left before its interiors");
        }
    }
    assert!(interiors_gone.unwrap() <= host_left.unwrap());
    assert_eq!(rig.partition.cell_state(host()), CellState::Unloaded);
    assert_eq!(rig.partition.activation().live_entities(), 0);
}

#[test]
fn an_interior_activates_as_a_diff() {
    let mut rig = Rig::new(&mut shop());
    rig.at(-10.0, 20);
    assert_eq!(rig.partition.cell_state(host()), CellState::Active);
    let host_entities = rig.partition.activation().entities(host()).to_vec();
    assert_eq!(host_entities.len(), 3);
    let spawned = rig.partition.activation().counters().entities_spawned;
    rig.at(10.0, 20);
    assert_eq!(rig.state(SHOP), CellState::Active);
    // The host's entities are the same entities; the shop's 50 are spawned once.
    assert_eq!(rig.partition.activation().entities(host()), host_entities);
    assert_eq!(
        rig.partition.activation().counters().entities_spawned - spawned,
        50
    );
    assert_eq!(
        rig.partition
            .activation()
            .interior_entities(host(), SHOP)
            .len(),
        50
    );
    let owned = rig.partition.activation().owned_entities().count();
    assert_eq!(owned, 53);
    // Back out: the shop's go, the host's stay.
    rig.at(-10.0, 20);
    assert_eq!(rig.state(SHOP), CellState::Loaded);
    assert_eq!(rig.partition.activation().entities(host()), host_entities);
    assert!(rig
        .partition
        .activation()
        .interior_entities(host(), SHOP)
        .is_empty());
    assert!((0..3).all(|i| rig.live(street_guid(i))));
    assert_eq!(rig.partition.cell_state(host()), CellState::Active);
}

#[test]
fn interior_spawns_share_the_tick_budget() {
    let slice = 7;
    let mut rig = Rig::with(&mut shop(), 2, slice, StreamConfig::default());
    let mut last = rig.partition.activation().counters();
    let mut ticks_spawning = 0;
    for _ in 0..120 {
        rig.at(30.0, 1);
        let now = rig.partition.activation().counters();
        let work = (now.entities_spawned - last.entities_spawned)
            + (now.entities_despawned - last.entities_despawned);
        assert!(work <= u64::from(slice), "{work} in one tick");
        ticks_spawning += u32::from(work > 0);
        last = now;
    }
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(rig.state(BACK), CellState::Active);
    // 3 + 50 + 20 entities at 7 a tick.
    assert!(ticks_spawning >= 73 / 7);
}

#[test]
fn level_instance_interiors_spawn_derived_guids() {
    // One cooked room placed in two interiors.
    let room = AssetId(0x5_0000);
    let mut level = LevelBuilder::new();
    for local in 1..=4u64 {
        level.entities.add_value(
            local,
            prop_path(),
            &Prop {
                serial: local as i32,
            }
            .to_value(),
        );
    }
    let level = level.finish().unwrap();
    let mut plan = Plan::new();
    let other = InteriorId(4);
    plan.room(SHOP, [20.0, 0.0, 20.0], [40.0, 5.0, 40.0], 0)
        .room(other, [20.0, 0.0, 40.0], [40.0, 5.0, 60.0], 0)
        .portal(door(STREET_DOOR, SHOP, None, pos(20.0, 1.0, 30.0)))
        .portal(door(PortalId(40), other, None, pos(20.0, 1.0, 50.0)));
    for (id, guid) in [(SHOP, 0x900u64), (other, 0x901)] {
        let mut list = InstanceListBuilder::new();
        list.add(InstanceDesc {
            guid,
            level: room,
            transform: euc_world::InstanceTransform::at(pos(30.0, 0.0, 30.0)),
            overrides: Vec::new(),
        });
        plan.payload(
            id,
            INSTANCES,
            AssetId(0x6_0000 + u128::from(id.0)),
            list.finish().unwrap(),
        );
        plan.payload(id, LEVEL, room, level.clone());
    }
    let mut rig = Rig::new(&mut plan);
    // About 10 m from both street doors.
    rig.run(&[player(18.0, 40.0)], 30);
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(rig.state(other), CellState::Active);
    for instance in [0x900u64, 0x901] {
        let root = rig.world.guid_entity(EntityGuid(instance)).unwrap();
        assert_eq!(rig.world.get::<LevelInstance>(root).unwrap().level, room);
        for local in 1..=4u64 {
            let derived = EntityGuid::derive(EntityGuid(instance), EntityGuid(local));
            assert!(rig.world.guid_entity(derived).is_some());
            assert!(!rig.live(local), "the level's own guid is never live");
        }
    }
    assert_eq!(
        rig.partition
            .activation()
            .interior_entities(host(), SHOP)
            .len(),
        5
    );
    assert_eq!(rig.partition.activation().counters().instances_spawned, 2);
}

#[test]
fn interior_reads_retry_and_fail_like_cells() {
    let stream = StreamConfig {
        retry_backoff_ticks: 2,
        max_retries: 3,
        ..StreamConfig::default()
    };
    let shop_asset = AssetId(0x1_0000 + u128::from(SHOP.0));
    // Two failures, then it loads.
    let mut rig = Rig::with(&mut shop(), 2, 2_000, stream);
    rig.io.fail_next(shop_asset, 2);
    rig.at(10.0, 60);
    assert_eq!(rig.state(SHOP), CellState::Active);
    let counters = rig.partition.streamer().interior_counters();
    assert_eq!(counters.read_failures, 2);
    assert_eq!(counters.failed, 0);
    // Out of retries: the shop fails, and its host does not.
    let mut rig = Rig::with(&mut shop(), 2, 2_000, stream);
    rig.io.fail_next(shop_asset, 100);
    rig.at(10.0, 120);
    assert_eq!(rig.state(SHOP), CellState::Unloaded);
    assert!(rig.partition.streamer().interior_failure(SHOP).is_some());
    assert_eq!(rig.partition.streamer().interior_counters().failed, 1);
    assert_eq!(rig.partition.cell_state(host()), CellState::Active);
    assert!(rig.partition.streamer().failure(host()).is_none());
    // Let go and wanted again, it tries again.
    rig.at(-300.0, 30);
    assert!(rig.partition.streamer().interior_failure(SHOP).is_none());
}

/// A payload kind that records its calls; `interiors` says whether it supports interiors.
struct Recorder {
    interiors: bool,
    calls: Arc<Mutex<Vec<String>>>,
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
        _: CellId,
        _: Option<euc_world::DataLayerId>,
        _: &[u8],
        _: &mut World,
    ) -> Result<(), WorldError> {
        Ok(())
    }
    fn on_activate(&mut self, _: CellId, _: &mut World) {}
    fn on_deactivate(&mut self, _: CellId, _: &mut World) {}
    fn on_unloaded(&mut self, _: CellId, _: &mut World) {}
    fn supports_interiors(&self) -> bool {
        self.interiors
    }
    fn on_interior_loaded(
        &mut self,
        _: CellId,
        interior: InteriorId,
        bytes: &[u8],
        _: &mut World,
    ) -> Result<(), WorldError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("loaded {} {}", interior.0, bytes.len()));
        Ok(())
    }
    fn on_interior_activate(&mut self, _: CellId, interior: InteriorId, _: &mut World) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("activate {}", interior.0));
    }
    fn on_interior_deactivate(&mut self, _: CellId, interior: InteriorId, _: &mut World) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("deactivate {}", interior.0));
    }
    fn on_interior_unloaded(&mut self, _: CellId, interior: InteriorId, _: &mut World) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("unloaded {}", interior.0));
    }
}

#[test]
fn a_kind_without_interiors_fails_the_interior_only() {
    for supports in [false, true] {
        let mut plan = shop();
        plan.payload(SHOP, NAV, AssetId(0x8_0001), vec![1, 2, 3]);
        let mut rig = Rig::new(&mut plan);
        let calls = Arc::new(Mutex::new(Vec::new()));
        rig.partition
            .register_payload_kind(Box::new(Recorder {
                interiors: supports,
                calls: calls.clone(),
            }))
            .unwrap();
        rig.at(10.0, 30);
        if supports {
            assert_eq!(rig.state(SHOP), CellState::Active);
            rig.at(-10.0, 30);
            assert_eq!(
                *calls.lock().unwrap(),
                ["loaded 1 3", "activate 1", "deactivate 1", "unloaded 1"]
            );
        } else {
            assert_eq!(rig.state(SHOP), CellState::Unloaded);
            let why = rig.partition.streamer().interior_failure(SHOP).unwrap();
            assert!(why.contains("does not support interiors"), "{why}");
            // Nothing of the shop is left, and the host is whole.
            assert!(!rig.live(room_guid(1, 0)));
            assert_eq!(rig.partition.cell_state(host()), CellState::Active);
            assert!((0..3).all(|i| rig.live(street_guid(i))));
            assert!(calls.lock().unwrap().is_empty());
            // The back room has no such payload and is staged as usual.
            assert_eq!(rig.state(BACK), CellState::Loaded);
        }
    }
}

#[test]
fn changes_inside_an_interior_survive_its_unload() {
    let mut rig = Rig::new(&mut shop());
    rig.partition.enable_persistence().unwrap();
    rig.at(10.0, 20);
    let guid = room_guid(1, 7);
    let entity = rig.world.guid_entity(EntityGuid(guid)).unwrap();
    assert!(rig
        .partition
        .activation()
        .owned_entities()
        .any(|(cell, e)| cell == host() && e == entity));
    rig.world.get_mut::<Prop>(entity).unwrap().serial = 99;
    // The shop goes and comes back while its host stays: the change is kept.
    rig.at(-10.0, 20);
    assert!(!rig.live(guid));
    rig.at(10.0, 20);
    let entity = rig.world.guid_entity(EntityGuid(guid)).unwrap();
    assert_eq!(rig.world.get::<Prop>(entity).unwrap().serial, 99);
    // A shop entity destroyed stays destroyed.
    let gone = rig.world.guid_entity(EntityGuid(room_guid(1, 8))).unwrap();
    rig.world.despawn(gone).unwrap();
    // The host goes: the change is in the host's delta.
    rig.at(-500.0, 40);
    assert_eq!(rig.partition.cell_state(host()), CellState::Unloaded);
    let deltas = rig.partition.activation().stored_deltas();
    let delta = deltas.get(host()).unwrap();
    assert!(delta.changed.contains_key(&EntityGuid(guid)));
    assert!(delta.removed.contains(&EntityGuid(room_guid(1, 8))));
    // Back again, from the delta.
    rig.at(10.0, 30);
    let entity = rig.world.guid_entity(EntityGuid(guid)).unwrap();
    assert_eq!(rig.world.get::<Prop>(entity).unwrap().serial, 99);
    assert!(!rig.live(room_guid(1, 8)));
}

#[test]
fn a_pinned_region_brings_its_interiors() {
    let mut rig = Rig::new(&mut shop());
    let landing = bounds([29.0, 0.0, 29.0], [31.0, 2.0, 31.0]);
    assert!(!rig.partition.is_region_ready(landing));
    let pin = rig.partition.pin_region(landing);
    rig.run(&[], 1);
    assert!(!rig.partition.is_region_ready(landing));
    rig.run(&[], 30);
    assert!(rig.partition.is_region_ready(landing));
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(
        rig.state(BACK),
        CellState::Unloaded,
        "the pin does not touch it"
    );
    assert!(rig.partition.unpin(pin));
    rig.run(&[], 30);
    assert_eq!(rig.state(SHOP), CellState::Unloaded);
}

/// Walks a source at 5 m/s from 60 m out, through the open street door, to the shop's middle.
fn walk(latency: u32) -> euc_world::StreamingStats {
    let mut rig = Rig::with(&mut shop(), latency, 2_000, StreamConfig::default());
    rig.partition.set_portal_openness(STREET_DOOR, 1.0);
    let mut x = -40.0;
    while x < 30.0 {
        let mut source = player(x, 30.0);
        source.velocity_m_s = Vec3::new(5.0, 0.0, 0.0);
        rig.run(&[source], 1);
        x += 5.0 / 60.0;
    }
    rig.at(30.0, 60);
    rig.partition.stats()
}

#[test]
fn pop_ins_and_holes_are_counted() {
    let normal = walk(6);
    assert_eq!(normal.interior_pop_in_events, 0);
    assert_eq!(normal.interior_pop_in_ticks, 0);
    assert_eq!(normal.interior_hole_ticks, 0);
    // A disk that takes 20 s a read: the shop is late, seen through the door and stood in.
    let slow = walk(1_200);
    assert!(slow.interior_pop_in_events >= 1);
    assert!(slow.interior_pop_in_ticks > 0);
    assert!(slow.interior_hole_ticks > 0);
    // Published under their names.
    let metrics = euc_diagnostics::Metrics::new();
    slow.publish(&Default::default(), &metrics);
    assert_eq!(
        metrics.get("euc.world.interior_hole"),
        slow.interior_hole_ticks
    );
    assert_eq!(
        metrics.get("euc.world.interior_pop_in"),
        slow.interior_pop_in_events
    );
}

/// A source on the shop's line, `x` along it, moving in at `speed` m/s.
fn moving(x: f64, speed: f32) -> PlannerSource {
    PlannerSource {
        velocity_m_s: Vec3::new(speed, 0.0, 0.0),
        ..player(x, 30.0)
    }
}

/// The interior deadlines met and missed so far.
fn interior_deadlines(rig: &Rig) -> (u64, u64) {
    let stats = rig.partition.stats();
    (
        stats.interior_deadlines_met,
        stats.interior_deadlines_missed,
    )
}

/// The same of the one cell of these worlds, the host, which is wanted for its interiors alone:
/// the rest of the totals.
fn host_deadlines(rig: &Rig) -> (u64, u64) {
    let stats = rig.partition.stats();
    let (met, missed) = interior_deadlines(rig);
    (stats.deadlines_met - met, stats.deadlines_missed - missed)
}

#[test]
fn an_interior_deadline_is_when_the_source_reaches_the_activate_radius() {
    let walk = |latency: u32| {
        let mut rig = Rig::with(&mut shop(), latency, 2_000, StreamConfig::default());
        // From 60 m out to the street door at 5 m/s. The shop is wanted 40 m away and needed
        // 25 m on, 300 ticks later; the back room, 20 m further in, just the same.
        for i in 0..720 {
            rig.step(&[moving(-40.0 + f64::from(i) * 5.0 / 60.0, 5.0)]);
        }
        rig.at(20.0, 2 * latency);
        assert_eq!(rig.state(SHOP), CellState::Active);
        assert_eq!(rig.state(BACK), CellState::Loaded);
        // The host is needed when its first interior is (WPART-48): 300 ticks after it is wanted.
        let host = if latency < 300 { (1, 0) } else { (0, 1) };
        assert_eq!(host_deadlines(&rig), host);
        interior_deadlines(&rig)
    };
    assert_eq!(walk(6), (2, 0));
    // The host is read first, so the shop has the time of two reads to spare, the back room of
    // one: 200 ticks a read makes only the shop late.
    assert_eq!(walk(200), (1, 1));
    assert_eq!(walk(310), (0, 2));
}

#[test]
fn an_interior_wanted_from_inside_the_activate_radius_is_due_at_once() {
    let mut rig = Rig::new(&mut shop());
    rig.at(10.0, 30);
    // The shop, 10 m away, could not be there; the back room, 30 m away, is needed in 15 s.
    assert_eq!(interior_deadlines(&rig), (1, 1));
    // Nor could the host: it is needed with the shop.
    assert_eq!(host_deadlines(&rig), (0, 1));
}

#[test]
fn an_interior_seen_from_afar_is_still_due_at_the_activate_radius() {
    let mut rig = Rig::new(&mut shop());
    assert!(rig.partition.set_portal_openness(STREET_DOOR, 1.0));
    // Wanted live at once, through the open door, but 15 s from needed.
    rig.at(-10.0, 30);
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(interior_deadlines(&rig), (1, 0));
}

#[test]
fn each_interior_want_is_judged_once() {
    let mut rig = Rig::new(&mut shop());
    rig.at(-10.0, 30);
    assert_eq!(interior_deadlines(&rig), (1, 0));
    // Staged already, so going live and staying so says nothing more of the shop; the back
    // room is wanted now.
    rig.at(10.0, 60);
    assert_eq!(rig.state(SHOP), CellState::Active);
    assert_eq!(interior_deadlines(&rig), (2, 0));
    // Back out past the margin: the shop is read again to be staged, which is a want of its own.
    rig.at(-10.0, 60);
    assert_eq!(rig.state(SHOP), CellState::Loaded);
    assert_eq!(interior_deadlines(&rig), (3, 0));
    // Let go before it is staged and before it is needed, a want is not judged.
    rig.at(-60.0, 10);
    rig.at(-10.0, 1);
    rig.at(-60.0, 60);
    assert_eq!(rig.state(SHOP), CellState::Unloaded);
    assert_eq!(interior_deadlines(&rig), (3, 0));
    // Asked for 10 m away, it was needed at once: let go before it is staged, it is a miss
    // (WPART-49), and so is its host. The back room, 30 m away, is not needed for 15 s.
    let host = host_deadlines(&rig);
    rig.at(10.0, 1);
    rig.at(-60.0, 60);
    assert_eq!(rig.state(SHOP), CellState::Unloaded);
    assert_eq!(interior_deadlines(&rig), (3, 1));
    assert_eq!(host_deadlines(&rig), (host.0, host.1 + 1));
}

#[test]
fn a_source_that_speeds_up_brings_the_interior_deadline_forward() {
    let run = |speed: f32| {
        let mut rig = Rig::with(&mut shop(), 60, 2_000, StreamConfig::default());
        // 30 m away and still: needed in 15 s. Then, for a moment, on its way at `speed`.
        rig.at(-10.0, 10);
        rig.run(&[moving(-10.0, speed)], 5);
        rig.at(-10.0, 200);
        assert_eq!(rig.state(SHOP), CellState::Loaded);
        interior_deadlines(&rig)
    };
    assert_eq!(run(0.0), (1, 0));
    // At 15 m/s it is a second away, and two reads take longer.
    assert_eq!(run(15.0), (0, 1));
}

#[test]
fn a_pinned_interior_has_no_deadline() {
    let mut rig = Rig::new(&mut shop());
    rig.partition
        .pin_region(bounds([25.0, 0.0, 25.0], [30.0, 5.0, 30.0]));
    rig.run(&[], 30);
    assert_eq!(rig.state(SHOP), CellState::Active);
    let stats = rig.partition.stats();
    assert_eq!(
        (
            stats.interior_deadlines_met,
            stats.interior_deadlines_missed
        ),
        (0, 0)
    );
    // Nor has the host it brings.
    assert_eq!(rig.partition.cell_state(host()), CellState::Active);
    assert_eq!(host_deadlines(&rig), (0, 0));
}

#[test]
fn planning_cost_follows_nearby_portals() {
    let examined = |far: u32| {
        let mut plan = shop();
        for i in 0..far {
            let id = InteriorId(1_000 + i);
            let (x, z) = (
                10_000.0 + f64::from(i % 100) * 8.0,
                10_000.0 + f64::from(i / 100) * 8.0,
            );
            plan.room(id, [x, 0.0, z], [x + 4.0, 3.0, z + 4.0], 0)
                .portal(door(PortalId(1_000 + i), id, None, pos(x, 1.0, z + 2.0)));
        }
        let mut rig = Rig::new(&mut plan);
        rig.at(10.0, 1);
        rig.partition.interior_plan_stats().portals_examined
    };
    let none = examined(0);
    let many = examined(10_000);
    assert!(none > 0);
    assert!(
        many <= none,
        "{many} portals looked at with 10,000 far interiors, {none} without"
    );
}

#[test]
fn the_same_walk_gives_the_same_interior_timeline() {
    let city = || {
        let mut plan = Plan::new();
        for b in 0..6u32 {
            let x0 = f64::from(b) * 30.0;
            let shop = InteriorId(10 + b * 2);
            let back = InteriorId(11 + b * 2);
            plan.room(shop, [x0, 0.0, 20.0], [x0 + 15.0, 5.0, 35.0], 12)
                .room(back, [x0, 0.0, 35.0], [x0 + 15.0, 5.0, 45.0], 6)
                .portal(door(
                    PortalId(100 + b * 2),
                    shop,
                    None,
                    pos(x0 + 7.0, 1.0, 20.0),
                ))
                .portal(door(
                    PortalId(101 + b * 2),
                    shop,
                    Some(back),
                    pos(x0 + 7.0, 1.0, 35.0),
                ));
        }
        plan
    };
    let run = |reverse: bool| {
        let mut rig = Rig::with(&mut city(), 3, 25, StreamConfig::default());
        rig.partition.set_portal_openness(PortalId(102), 1.0);
        rig.partition.set_portal_openness(PortalId(107), 0.5);
        let mut timeline = Vec::new();
        let ids: Vec<InteriorId> = rig.partition.portal_graph().interiors().collect();
        let mut last = vec![CellState::Unloaded; ids.len()];
        for t in 0..900u32 {
            let walker = player(-20.0 + f64::from(t) * 0.25, 10.0);
            let other = player(200.0 - f64::from(t) * 0.2, 25.0);
            let sources = if reverse {
                [other.clone(), walker]
            } else {
                [walker, other]
            };
            rig.run(&sources, 1);
            for (at, id) in ids.iter().enumerate() {
                let state = rig.state(*id);
                if state != last[at] {
                    timeline.push((rig.tick, *id, state));
                    last[at] = state;
                }
            }
        }
        (timeline, rig.partition.stats())
    };
    let (a, stats_a) = run(false);
    let (b, stats_b) = run(false);
    let (c, stats_c) = run(true);
    assert!(a.len() > 20);
    assert_eq!(a, b);
    assert_eq!(a, c);
    assert_eq!(stats_a, stats_b);
    assert_eq!(stats_a, stats_c);
}

/// The game's resolved settings from the module's own file, with `saved` on top.
fn resolved(saved: &[(&str, SettingValue)]) -> Resolved {
    let text =
        include_str!("../../../../../docs/game-engine/modules/world/world-partition.settings.ron");
    let module = ModuleSettings::from_ron(text).unwrap();
    let mut values = Values::new();
    for (key, value) in saved {
        values.set(*key, value.clone());
    }
    Catalogue::new(vec![module]).resolve(&values, None)
}

#[test]
fn interior_radii_come_from_settings() {
    let defaults =
        PartitionSettings::from_settings(&resolved(&[]), PartitionRole::Client, 60).unwrap();
    assert_eq!(defaults.interiors, InteriorConfig::default());
    let set = PartitionSettings::from_settings(
        &resolved(&[
            ("world.interior_stream_radius_m", SettingValue::Int(60)),
            ("world.interior_activate_radius_m", SettingValue::Int(20)),
        ]),
        PartitionRole::Server,
        60,
    )
    .unwrap();
    assert_eq!(set.interiors.stream_radius_m, 60.0);
    assert_eq!(set.interiors.activate_radius_m, 20.0);
    assert_eq!(set.interiors.view_margin_m, 4.0);
    let margin = PartitionSettings::from_settings(
        &resolved(&[("world.portal_view_margin_m", SettingValue::Int(9))]),
        PartitionRole::Client,
        60,
    )
    .unwrap();
    assert_eq!(margin.interiors.view_margin_m, 9.0);
    // The activate radius may not pass the stream radius.
    let err = PartitionSettings::from_settings(
        &resolved(&[
            ("world.interior_stream_radius_m", SettingValue::Int(10)),
            ("world.interior_activate_radius_m", SettingValue::Int(20)),
        ]),
        PartitionRole::Client,
        60,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        WorldError::BadSetting {
            key: "world.interior_activate_radius_m",
            ..
        }
    ));
    // The partition takes them.
    let (manifest, _) = shop().finish();
    let partition = WorldPartition::with_settings(manifest, &set).unwrap();
    assert_eq!(partition.interior_config().stream_radius_m, 60.0);
}
