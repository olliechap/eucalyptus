//! WPART-40's gates: a source inside sees the exterior through its doors, and what it does not
//! see goes to its HLOD proxies and comes back before it is out. A long hall in the middle of a
//! generated city, over a scripted disk.

use std::collections::BTreeSet;

use euc_asset_db::AssetId;
use euc_ecs::{Component, World, WorldDesc};
use euc_math::{DAabb, DVec3, Vec3, WorldPos};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellState, GridDesc, HlodDesc, InteriorId, MotionModel,
    PartitionRole, PartitionSettings, PayloadRecord, PlannerSource, PortalId, PortalKind,
    PortalRecord, PressureInput, ScriptedIo, SourcePriority, StreamingStats, WorldManifest,
    WorldPartition, ENTITIES_KIND, HLOD_DESC_KIND, HLOD_MESH_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, InteriorDesc, ManifestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
}

impl Component for Prop {}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);
const HALL: InteriorId = InteriorId(1);
/// The hall's gate, at its west end.
const GATE: PortalId = PortalId(1);
/// Leaf cells either side of the origin.
const HALF: u32 = 8;
/// The hall: 180 m from its gate to its far wall, along z = 30.
const GATE_X: f64 = 40.0;
const FAR_X: f64 = 220.0;

fn pos(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 1.0, z))
}

fn asset(cell: CellId, what: u128) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | what)
}

/// Content in every leaf cell of a 2 km city, `top` levels of proxies over it, and the hall.
fn city(top: u8) -> (WorldManifest, ScriptedIo) {
    let grid = GridDesc::default();
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(40);
    io.set_latency(6, 6);
    let record = |kind: u64, asset: AssetId, bytes: usize| PayloadRecord {
        kind,
        layer: None,
        asset,
        level: 0,
        stored_bytes: bytes as u32,
        raw_bytes: bytes as u32,
    };
    let props = |guid: u64| {
        let mut payload = EntityPayloadBuilder::new();
        payload.add_value(guid, Prop::type_info().path, &Prop { serial: 1 }.to_value());
        payload.finish().unwrap()
    };
    let centre = grid.cells_per_side(0) / 2;
    for level in 0..=top {
        let (half, mid) = (HALF >> level, centre >> level);
        for y in mid - half..mid + half {
            for x in mid - half..mid + half {
                let cell = CellId::new(level, x, y, 0).unwrap();
                if level == 0 {
                    let bytes = props((u64::from(y) << 20) | u64::from(x));
                    builder.add_payload(cell, record(ENTITIES, asset(cell, 1), bytes.len()));
                    io.insert(asset(cell, 1), 0, bytes);
                    continue;
                }
                let desc = HlodDesc {
                    cell,
                    mesh: asset(cell, 3),
                    source_count: 4,
                    triangle_count: 12,
                    error_m: 0.5,
                    bounds_min: [-100.0, 0.0, -100.0],
                    bounds_max: [100.0, 30.0, 100.0],
                    materials: vec![AssetId::NONE],
                    impostors: Vec::new(),
                    atlas: AssetId::NONE,
                    atlas_px: 0,
                    emissive_scale: 0.0,
                };
                let bytes = desc.encode().unwrap();
                builder.add_payload(cell, record(HLOD_DESC_KIND, asset(cell, 2), bytes.len()));
                builder.add_payload(cell, record(HLOD_MESH_KIND, asset(cell, 3), 2_000));
                io.insert(asset(cell, 2), 0, bytes);
                io.insert(asset(cell, 3), 0, vec![7u8; 16]);
            }
        }
    }
    builder.add_interior(InteriorDesc {
        id: HALL,
        bounds: DAabb {
            min: pos(GATE_X, 20.0),
            max: WorldPos(DVec3::new(FAR_X, 9.0, 40.0)),
        },
    });
    let bytes = props(1 << 50);
    let hall = AssetId(1 << 120);
    builder.add_interior_payload(HALL, record(ENTITIES, hall, bytes.len()));
    io.insert(hall, 0, bytes);
    builder.add_portal(PortalRecord {
        id: GATE,
        from: HALL,
        to: None,
        kind: PortalKind::Door,
        flags: 0,
        door: None,
        centre: WorldPos(DVec3::new(GATE_X, 2.0, 30.0)),
        normal: [1.0, 0.0, 0.0],
        half_extents: [2.0, 1.5],
    });
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

struct Rig {
    partition: WorldPartition,
    io: ScriptedIo,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(top: u8, role: PartitionRole) -> Self {
        Self::with(top, PartitionSettings::defaults(role))
    }

    fn with(top: u8, settings: PartitionSettings) -> Self {
        let (manifest, io) = city(top);
        let mut partition = WorldPartition::with_settings(manifest, &settings).unwrap();
        partition.set_pressure_input(PressureInput::Fixed(euc_memory::PressureLevel::Ok));
        let mut world = World::new(WorldDesc::default());
        world.register_reflect::<Prop>();
        Self {
            partition,
            io,
            world,
            tick: 0,
        }
    }

    fn step(&mut self, sources: &[PlannerSource]) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.partition
            .update_with_sources(self.tick, sources, &mut self.world, &mut self.io);
        self.check(sources);
    }

    /// Module invariant 2, on every tick once the city is in: whatever is in range of the
    /// source is live or has its proxy on screen.
    fn check(&self, sources: &[PlannerSource]) {
        if self.tick < 60 {
            return;
        }
        for source in sources {
            for cell in self.in_range(source.position) {
                assert!(
                    self.partition
                        .hlod()
                        .is_represented(cell, self.partition.streamer()),
                    "{cell} has nothing on screen at tick {}",
                    self.tick
                );
            }
        }
    }

    fn stand(&mut self, x: f64, ticks: u32) -> StreamingStats {
        for _ in 0..ticks {
            self.step(&[player(x, 0.0)]);
        }
        self.partition.stats()
    }

    /// Walks the hall's middle line from `from` to `to` at `speed`.
    fn walk(&mut self, from: f64, to: f64, speed: f64) -> StreamingStats {
        let step = speed / 60.0 * (to - from).signum();
        for i in 0..((to - from) / step) as u32 {
            self.step(&[player(from + f64::from(i) * step, step * 60.0)]);
        }
        self.partition.stats()
    }

    /// The content cells within the leaf load radius of `at`.
    fn in_range(&self, at: WorldPos) -> BTreeSet<CellId> {
        let grid = *self.partition.manifest().grid();
        let centre = grid.cells_per_side(0) / 2;
        let mut out = BTreeSet::new();
        for y in centre - HALF..centre + HALF {
            for x in centre - HALF..centre + HALF {
                let cell = CellId::new(0, x, y, 0).unwrap();
                let b = cell.loose_bounds(&grid);
                let dx = (b.min.0.x - at.0.x).max(at.0.x - b.max.0.x).max(0.0);
                let dz = (b.min.0.z - at.0.z).max(at.0.z - b.max.0.z).max(0.0);
                if (dx * dx + dz * dz).sqrt() <= 384.0 {
                    out.insert(cell);
                }
            }
        }
        out
    }

    fn live(&self) -> BTreeSet<CellId> {
        self.partition
            .cells_in_state(CellState::Active)
            .filter(|cell| cell.level() == 0)
            .collect()
    }
}

fn player(x: f64, speed: f64) -> PlannerSource {
    PlannerSource {
        velocity_m_s: Vec3::new(speed as f32, 0.0, 0.0),
        motion: MotionModel::Ground {
            max_speed_mps: 90.0,
        },
        ..PlannerSource::new(pos(x, 30.0), SourcePriority::Player)
    }
}

fn leaf(x: f64, z: f64) -> CellId {
    CellId::from_world(pos(x, z), 0, &GridDesc::default())
}

#[test]
fn deep_inside_what_the_gate_does_not_show_drops_to_its_proxies() {
    let mut rig = Rig::new(2, PartitionRole::Client);
    // Just inside the gate everything in range is there, as outside.
    rig.stand(50.0, 60);
    let near = rig.in_range(pos(50.0, 30.0));
    assert!(near.iter().all(|cell| rig.live().contains(cell)));
    assert_eq!(rig.partition.stats().pop_ins_now, 0);
    // 150 m in: what is straight out of the gate, 300 m away, stays in full; what is behind the
    // walls goes.
    rig.walk(50.0, 190.0, 5.0);
    let stats = rig.stand(190.0, 60);
    let live = rig.live();
    let range = rig.in_range(pos(190.0, 30.0));
    let dropped: BTreeSet<CellId> = range.difference(&live).copied().collect();
    assert!(live.contains(&leaf(-100.0, 30.0)), "{live:?}");
    assert!(live.contains(&leaf(190.0, 30.0)));
    assert!(dropped.contains(&leaf(190.0, 400.0)), "{dropped:?}");
    assert!(dropped.contains(&leaf(500.0, 30.0)), "{dropped:?}");
    assert!(dropped.len() * 3 > range.len(), "{dropped:?}");
    // They are not pop-ins: the source does not see them.
    assert_eq!((stats.pop_ins_now, stats.holes_now), (0, 0));
    let planner = rig.partition.planner();
    assert!(dropped.iter().all(|cell| planner.is_out_of_sight(*cell)));
    // A proxy of cells that are all in range is drawn over none that is live, or they would
    // show together. (At the edge of the load radius it is, there as outside.)
    let mut drawn = 0;
    for draw in rig.partition.hlod().shown() {
        assert_eq!(
            draw.cell.level(),
            1,
            "no proxy of a coarser cell is in range"
        );
        let below: Vec<CellId> = draw.cell.children().collect();
        if below.iter().all(|cell| range.contains(cell)) {
            drawn += 1;
            assert!(
                !below.iter().any(|cell| live.contains(cell)),
                "{} is drawn over live cells",
                draw.cell
            );
        }
    }
    assert!(drawn >= 3, "{drawn}");
    assert_eq!(rig.partition.interior_state(HALL), CellState::Active);
}

#[test]
fn walking_out_finds_the_exterior_back_in_time() {
    let run = |latency: u32| {
        let mut rig = Rig::new(2, PartitionRole::Client);
        rig.stand(190.0, 120);
        rig.io.set_latency(latency, 0);
        let before = rig.partition.stats();
        assert!(rig.live().len() * 3 < rig.in_range(pos(190.0, 30.0)).len() * 2);
        rig.walk(190.0, 41.0, 5.0);
        rig.partition.set_portal_openness(GATE, 1.0);
        let after = rig.walk(41.0, 20.0, 5.0);
        let live = rig.live();
        let all_there = rig
            .in_range(pos(20.2, 30.0))
            .iter()
            .all(|cell| live.contains(cell));
        (
            all_there,
            after.pop_in_events - before.pop_in_events,
            after.deadlines_met - before.deadlines_met,
            after.deadlines_missed - before.deadlines_missed,
        )
    };
    let (there, pop_ins, met, missed) = run(12);
    assert!(there);
    assert_eq!((pop_ins, missed), (0, 0));
    assert!(met >= 15, "{met}");
    // They come back 8 s before the walker is out. A disk that takes 10 s is late.
    let (_, pop_ins, _, missed) = run(600);
    assert!(
        pop_ins > 0 && missed > 0,
        "{pop_ins} pop-ins, {missed} missed"
    );
}

/// 300 km/h, in metres a second.
const FAST: f64 = 300.0 / 3.6;

#[test]
fn a_fast_way_out_finds_the_exterior_back_in_time() {
    // A launch from the far end that is at 300 km/h when it is at the gate, 160 m on. The stream
    // radius alone would leave half a second, and the disk takes 0.6 s.
    let mut rig = Rig::new(2, PartitionRole::Client);
    rig.stand(200.0, 120);
    assert!(rig.live().len() * 3 < rig.in_range(pos(200.0, 30.0)).len() * 2);
    rig.io.set_latency(36, 0);
    rig.partition.set_portal_openness(GATE, 1.0);
    let before = rig.partition.stats();
    let launch = FAST * FAST / (2.0 * (200.0 - GATE_X));
    let (mut x, mut speed) = (200.0, 0.0);
    while x > -60.0 {
        let gain = if speed < FAST { launch } else { 0.0 };
        rig.step(&[PlannerSource {
            acceleration_m_s2: Vec3::new(-gain as f32, 0.0, 0.0),
            ..player(x, -speed)
        }]);
        speed = (speed + gain / 60.0).min(FAST);
        x -= speed / 60.0;
    }
    let after = rig.partition.stats();
    assert_eq!(after.pop_in_events, before.pop_in_events);
    assert_eq!(after.deadlines_missed, before.deadlines_missed);
    assert!(after.deadlines_met >= before.deadlines_met + 15);
    let live = rig.live();
    let there = rig.in_range(pos(x, 30.0));
    assert!(there.iter().all(|cell| live.contains(cell)));
}

#[test]
fn a_fast_source_drops_nothing_unless_there_is_no_way_out() {
    // Further in than the stream radius all the way, and always within 4 s of the gate.
    let dropped = |sealed: bool, speed: f64| {
        let mut rig = Rig::new(2, PartitionRole::Client);
        rig.partition.set_portal_sealed(GATE, sealed);
        rig.stand(50.0, 60);
        let mut dropped = 0;
        for (from, to) in [(100.0, 215.0), (215.0, 100.0)] {
            rig.walk(from, to, speed);
            let planner = rig.partition.planner();
            let range = rig.in_range(pos(to, 30.0));
            dropped += range
                .iter()
                .filter(|c| planner.is_out_of_sight(**c))
                .count();
        }
        dropped
    };
    assert_eq!(dropped(false, FAST), 0);
    assert!(dropped(false, 5.0) > 0);
    assert!(dropped(true, FAST) > 0);
}

#[test]
fn a_sealed_gate_shows_nothing_and_a_closed_one_what_it_would() {
    let mut rig = Rig::new(2, PartitionRole::Client);
    let street = leaf(-150.0, 30.0);
    rig.stand(190.0, 120);
    // Closed, but it may open at any time.
    assert_eq!(
        rig.partition.portal_graph().portal_openness(GATE),
        Some(0.0)
    );
    assert_eq!(rig.partition.cell_state(street), CellState::Active);
    let events = rig.partition.stats().pop_in_events;
    rig.partition.set_portal_openness(GATE, 1.0);
    rig.stand(190.0, 30);
    assert_eq!(rig.partition.stats().pop_in_events, events);
    // Sealed, it goes, and to a proxy.
    rig.partition.set_portal_sealed(GATE, true);
    rig.stand(190.0, 60);
    assert_eq!(rig.partition.cell_state(street), CellState::Unloaded);
    assert_eq!(rig.partition.stats().pop_ins_now, 0);
    // The cells round the source and its host stay.
    assert_eq!(
        rig.partition.cell_state(leaf(190.0, 30.0)),
        CellState::Active
    );
}

#[test]
fn nothing_drops_without_a_proxy_to_stand_for_it() {
    for (top, role) in [(0, PartitionRole::Client), (2, PartitionRole::Server)] {
        let mut rig = Rig::new(top, role);
        rig.stand(190.0, 120);
        let live = rig.live();
        assert!(rig
            .in_range(pos(190.0, 30.0))
            .iter()
            .all(|cell| live.contains(cell)));
    }
}

#[test]
fn nothing_drops_to_a_proxy_that_is_in_but_out_of_range() {
    // Proxies out to 200 m only, less than the load radius of the cells.
    let mut settings = PartitionSettings::defaults(PartitionRole::Client);
    settings.hlod.radius_m = [-1.0; 16];
    settings.hlod.radius_m[1] = 200.0;
    let mut rig = Rig::with(1, settings);
    rig.stand(190.0, 90);
    // A region pinned to the east brings the proxy over this cell in. No source has it in range,
    // so it is not shown, and the cell stays (`check` looks on every tick).
    let far = leaf(570.0, 30.0);
    let over = far.parent().unwrap();
    assert!(!rig.partition.hlod().is_resident(over));
    let at = pos(700.0, 30.0);
    rig.partition.pin_region(DAabb { min: at, max: at });
    rig.stand(190.0, 90);
    assert!(rig.partition.hlod().is_resident(over));
    assert_eq!(rig.partition.hlod().opacity(over), 0.0);
    assert!(rig.live().contains(&far));
}

#[test]
fn a_source_outside_keeps_what_one_inside_would_drop() {
    let mut rig = Rig::new(2, PartitionRole::Client);
    let outside = PlannerSource::new(pos(190.0, 90.0), SourcePriority::Player);
    for sources in [
        [player(190.0, 0.0), outside.clone()],
        [outside.clone(), player(190.0, 0.0)],
    ] {
        for _ in 0..120 {
            rig.step(&sources);
        }
        let live = rig.live();
        assert!(rig
            .in_range(outside.position)
            .iter()
            .all(|cell| live.contains(cell)));
        assert_eq!(rig.partition.stats().pop_ins_now, 0);
        assert!(!rig.partition.planner().is_out_of_sight(leaf(190.0, 400.0)));
    }
}

#[test]
fn pacing_inside_moves_no_cell_in_or_out() {
    let mut rig = Rig::new(2, PartitionRole::Client);
    rig.stand(190.0, 120);
    rig.walk(190.0, 187.0, 3.0);
    let before = rig.partition.stats();
    for _ in 0..10 {
        rig.walk(187.0, 190.0, 3.0);
        rig.walk(190.0, 187.0, 3.0);
    }
    let after = rig.partition.stats();
    assert_eq!(after.cells_activated, before.cells_activated);
    assert_eq!(after.cells_deactivated, before.cells_deactivated);
}

#[test]
fn the_same_visit_gives_the_same_timeline() {
    let run = || {
        let mut rig = Rig::new(2, PartitionRole::Client);
        rig.walk(20.0, 200.0, 8.0);
        rig.walk(200.0, 20.0, 8.0);
        let timeline: Vec<_> = rig.partition.timeline().collect();
        (timeline, rig.partition.stats())
    };
    let first = run();
    assert!(first.1.cells_deactivated > 10, "{:?}", first.1);
    assert_eq!(first, run());
}
