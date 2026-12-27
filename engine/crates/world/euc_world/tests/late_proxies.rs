//! WPART-49: a proxy in range of a source and not resident is late and counted, whatever stands
//! in for it, and the partition reads proxies ahead of a moving source and with a pinned region
//! so that none is. WPART-50: those reads carry the tick they are needed by, their bytes are
//! counted, and a cinematic that waits without a pin has its proxies.

use euc_asset_db::AssetId;
use euc_diagnostics::Metrics;
use euc_ecs::{Component, World, WorldDesc};
use euc_math::{DAabb, DVec3, Vec3, WorldPos};
use euc_memory::PressureLevel;
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, GridDesc, HlodDesc, IoEvent, MotionModel, PartitionRole,
    PartitionSettings, PayloadRecord, PlannerSource, PressureInput, ScriptedIo, SourcePriority,
    StreamingStats, WorldManifest, WorldPartition, ENTITIES_KIND, HLOD_DESC_KIND, HLOD_MESH_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
}

impl Component for Prop {}

/// Leaf cells either side of the origin: 4 km of city.
const HALF: u32 = 16;
/// How far 256 m proxies are kept: a whole number of them.
const PROXY_RADIUS_M: f32 = 768.0;

fn pos(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn asset(cell: CellId, what: u128) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | what)
}

fn record(kind: u64, asset: AssetId, bytes: usize) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer: None,
        asset,
        level: 0,
        stored_bytes: bytes as u32,
        raw_bytes: bytes as u32,
    }
}

/// A proxy on every 256 m cell of the city and content in every leaf cell, on a disk that takes
/// 6 ticks.
fn city() -> (WorldManifest, ScriptedIo) {
    let grid = GridDesc::default();
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(49);
    io.set_latency(6, 0);
    let centre = grid.cells_per_side(0) / 2;
    for level in 0..=1u8 {
        let (half, mid) = (HALF >> level, centre >> level);
        for y in mid - half..mid + half {
            for x in mid - half..mid + half {
                let cell = CellId::new(level, x, y, 0).unwrap();
                if level == 0 {
                    let mut payload = EntityPayloadBuilder::new();
                    let guid = (u64::from(y) << 20) | u64::from(x);
                    let prop = Prop { serial: 1 }.to_value();
                    payload.add_value(guid, Prop::type_info().path, &prop);
                    let bytes = payload.finish().unwrap();
                    let kind = payload_kind_hash(ENTITIES_KIND);
                    builder.add_payload(cell, record(kind, asset(cell, 1), bytes.len()));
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
                builder.add_payload(cell, record(HLOD_MESH_KIND, asset(cell, 3), 16));
                io.insert(asset(cell, 2), 0, bytes);
                io.insert(asset(cell, 3), 0, vec![7u8; 16]);
            }
        }
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

struct Rig {
    partition: WorldPartition,
    io: ScriptedIo,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(lookahead_s: f32) -> Self {
        let (manifest, io) = city();
        let mut settings = PartitionSettings::defaults(PartitionRole::Client);
        settings.planner.load_radius_m = [-1.0; 16];
        settings.planner.load_radius_m[0] = 200.0;
        settings.planner.lookahead_s = lookahead_s;
        settings.hlod.radius_m = [-1.0; 16];
        settings.hlod.radius_m[1] = PROXY_RADIUS_M;
        let mut partition = WorldPartition::with_settings(manifest, &settings).unwrap();
        partition.set_pressure_input(PressureInput::Fixed(PressureLevel::Ok));
        let mut world = World::new(WorldDesc::default());
        world.register_reflect::<Prop>();
        Self {
            partition,
            io,
            world,
            tick: 0,
        }
    }

    fn step(&mut self, sources: &[PlannerSource]) -> StreamingStats {
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.partition
            .update_with_sources(self.tick, sources, &mut self.world, &mut self.io);
        self.partition.stats()
    }

    fn run(&mut self, sources: &[PlannerSource], ticks: u32) -> StreamingStats {
        for _ in 0..ticks {
            self.step(sources);
        }
        self.partition.stats()
    }

    fn resident(&self, x: f64, z: f64) -> bool {
        self.partition.hlod().is_resident(proxy(x, z))
    }
}

/// The 256 m cell at a place.
fn proxy(x: f64, z: f64) -> CellId {
    CellId::from_world(pos(x, z), 1, &GridDesc::default())
}

fn moving(x: f64, z: f64, vx: f32, vz: f32) -> PlannerSource {
    PlannerSource {
        velocity_m_s: Vec3::new(vx, 0.0, vz),
        motion: MotionModel::Ground {
            max_speed_mps: 90.0,
        },
        ..PlannerSource::new(pos(x, z), SourcePriority::Player)
    }
}

fn still(x: f64, z: f64) -> PlannerSource {
    PlannerSource::new(pos(x, z), SourcePriority::Player)
}

#[test]
fn a_proxy_exactly_at_its_radius_is_found_on_either_side() {
    let mut rig = Rig::new(4.0);
    // The source is on the corner of four cells, and three more reach exactly to the radius each
    // way: the ones past them start or end on it.
    rig.run(&[still(0.0, 0.0)], 10);
    let r = f64::from(PROXY_RADIUS_M);
    for (x, z) in [(1.0_f64, 0.0_f64), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let (past, side) = (r + 100.0, 10.0);
        for side in [side, -side] {
            let (px, pz) = (x * past + z.abs() * side, z * past + x.abs() * side);
            assert!(rig.resident(px, pz), "{px} {pz}");
        }
    }
    // A hair further off it is not in range.
    let mut rig = Rig::new(4.0);
    rig.run(&[still(0.01, 0.0)], 10);
    assert!(rig.resident(r + 100.0, 10.0) && !rig.resident(-r - 100.0, 10.0));
}

/// Drives north-east from the city's middle with a right-angled turn every 5 s, and gives the
/// stats at the first turn and at the end.
fn drive(lookahead_s: f32) -> (StreamingStats, StreamingStats) {
    let mut rig = Rig::new(lookahead_s);
    let (mut x, mut z) = (-900.0, -900.0);
    rig.run(&[still(x, z)], 30);
    let mut first = StreamingStats::default();
    for i in 0..1_500u32 {
        if i == 300 {
            first = rig.partition.stats();
        }
        let east = (i / 300) % 2 == 0;
        let (vx, vz) = if east { (60.0, 0.0) } else { (0.0, 60.0) };
        x += f64::from(vx) / 60.0;
        z += f64::from(vz) / 60.0;
        rig.step(&[moving(x, z, vx, vz)]);
    }
    (first, rig.partition.stats())
}

#[test]
fn proxies_are_read_ahead_of_a_moving_source_and_round_turns() {
    let (before, after) = drive(4.0);
    assert_eq!(after.late_proxy_ticks, before.late_proxy_ticks);
    assert_eq!(after.late_proxy_events, before.late_proxy_events);
    // With no look-ahead each is asked for once it is in range, and a disk with a latency makes
    // it late, though the cells round the source are live.
    let (before, after) = drive(0.0);
    let events = after.late_proxy_events - before.late_proxy_events;
    assert!(events > 20, "{events}");
    // Six ticks each, but for the few that a turn takes out of range again first.
    let ticks = after.late_proxy_ticks - before.late_proxy_ticks;
    assert!(ticks > events * 5 && ticks <= events * 6, "{ticks}");
}

#[test]
fn a_turn_finds_the_proxies_beside_the_road_there() {
    // East along a road with a row of proxies 3 m out of range to the north, then north: they
    // are in range 3 ticks later, on a disk that takes 6, and no motion showed it.
    let mut rig = Rig::new(4.0);
    rig.run(&[still(-300.0, -3.0)], 20);
    for i in 0..120 {
        rig.step(&[moving(-300.0 + f64::from(i), -3.0, 60.0, 0.0)]);
    }
    let before = rig.partition.stats();
    for i in 0..60 {
        rig.step(&[moving(-180.0, -3.0 + f64::from(i), 0.0, 60.0)]);
    }
    assert!(rig.resident(-180.0, 780.0));
    let after = rig.partition.stats();
    assert_eq!(after.late_proxy_events, before.late_proxy_events);
}

#[test]
fn a_cut_finds_its_proxies_there_and_none_of_those_between() {
    let mut rig = Rig::new(4.0);
    let camera = |to: Option<WorldPos>| PlannerSource {
        motion: MotionModel::Scripted,
        future: to.map(|to| (2.0, to)).into_iter().collect(),
        ..PlannerSource::new(pos(-1_500.0, -1_500.0), SourcePriority::Cinematic)
    };
    rig.run(&[camera(None)], 20);
    let before = rig.partition.stats();
    rig.run(&[camera(Some(pos(1_500.0, 1_500.0)))], 20);
    assert!(rig.resident(1_500.0, 1_500.0));
    assert!(!rig.resident(0.0, 0.0));
    let after = rig.run(&[still(1_500.0, 1_500.0)], 20);
    assert_eq!(after.late_proxy_events, before.late_proxy_events);
}

#[test]
fn late_proxies_are_counted_and_published() {
    let mut rig = Rig::new(0.0);
    let source = [still(10.0, 10.0)];
    let first = rig.step(&source);
    // Every proxy in range on the first tick.
    assert!(first.late_proxies_now > 30, "{first:?}");
    assert_eq!(first.late_proxy_events, u64::from(first.late_proxies_now));
    assert_eq!(
        rig.partition.hlod().late_proxies().count(),
        first.late_proxies_now as usize
    );
    let settled = rig.run(&source, 20);
    assert_eq!(settled.late_proxies_now, 0);
    assert_eq!(settled.late_proxy_events, first.late_proxy_events);
    assert_eq!(settled.late_proxy_ticks, first.late_proxy_events * 6);
    let metrics = Metrics::new();
    settled.publish(&first, &metrics);
    assert_eq!(
        metrics.get("euc.world.late_proxy"),
        settled.late_proxy_ticks - first.late_proxy_ticks
    );
}

fn landing() -> DAabb {
    DAabb {
        min: pos(900.0, 900.0),
        max: pos(1_300.0, 1_300.0),
    }
}

#[test]
fn a_pinned_region_is_ready_with_the_proxies_a_source_in_it_has_in_range() {
    let from = [still(-1_500.0, -1_500.0)];
    let to = [still(1_100.0, 1_100.0)];
    // A jump with nothing said beforehand finds them late.
    let mut rig = Rig::new(4.0);
    let before = rig.run(&from, 30);
    let after = rig.run(&to, 30);
    assert!(after.late_proxy_events > before.late_proxy_events + 20);
    // One proxy in range of the landing is slow: the content is in, and the region waits.
    let mut rig = Rig::new(4.0);
    let slow = proxy(500.0, 1_100.0);
    rig.io.set_stalled(asset(slow, 2), true);
    let before = rig.run(&from, 30);
    let pin = rig.partition.pin_region(landing());
    rig.run(&from, 60);
    assert!(rig.resident(1_100.0, 1_100.0) && rig.resident(500.0, 1_300.0));
    assert!(!rig.partition.hlod().is_resident(slow));
    assert!(!rig.partition.is_region_ready(landing()));
    // Read, but not shown: no source has them in range.
    assert!(rig.partition.hlod().shown().iter().all(|draw| draw
        .cell
        .bounds(&GridDesc::default())
        .center()
        .0
        .x
        < 0.0));
    rig.io.set_stalled(asset(slow, 2), false);
    rig.run(&from, 2);
    assert!(rig.partition.is_region_ready(landing()));
    // Landing, none is late, and the source keeps them once the pin is gone.
    rig.step(&to);
    rig.partition.unpin(pin);
    let after = rig.run(&to, 30);
    assert_eq!(after.late_proxy_events, before.late_proxy_events);
    // Pinned and let go again with nobody there, they go.
    let pin = rig.partition.pin_region(DAabb {
        min: pos(-1_500.0, -1_500.0),
        max: pos(-1_400.0, -1_400.0),
    });
    rig.run(&to, 30);
    assert!(rig.resident(-1_450.0, -1_450.0));
    rig.partition.unpin(pin);
    rig.step(&to);
    assert!(!rig.resident(-1_450.0, -1_450.0));
}

#[test]
fn a_proxy_that_fails_to_load_does_not_hold_a_region_back() {
    let mut rig = Rig::new(4.0);
    rig.io.fail_next(asset(proxy(1_100.0, 1_100.0), 2), 1_000);
    rig.partition.pin_region(landing());
    rig.run(&[], 30);
    assert!(!rig.resident(1_100.0, 1_100.0));
    assert!(rig.partition.is_region_ready(landing()));
    // A source there finds it late all the same.
    assert!(rig.run(&[still(1_100.0, 1_100.0)], 5).late_proxies_now > 0);
}

#[test]
fn a_proxy_read_that_never_returns_is_given_up_and_tried_again() {
    let mut rig = Rig::new(4.0);
    let stuck = proxy(1_100.0, 1_100.0);
    rig.io.set_stalled(asset(stuck, 2), true);
    rig.partition.pin_region(landing());
    // The region waits as long as a cell's read may take, and no longer.
    let timeout = rig.partition.streamer().config().request_timeout_ticks;
    rig.run(&[], timeout);
    assert!(!rig.partition.is_region_ready(landing()));
    assert_eq!(rig.partition.hlod().counters().failures, 0);
    rig.run(&[], 2);
    assert!(rig.partition.is_region_ready(landing()));
    assert_eq!(rig.partition.hlod().counters().failures, 1);
    assert_eq!(rig.io.outstanding(), 0, "the stuck read is cancelled");
    // It is asked for again, and comes once the disk is back.
    rig.io.set_stalled(asset(stuck, 2), false);
    rig.run(&[], 60);
    assert!(rig.partition.hlod().is_resident(stuck));
    assert_eq!(rig.io.requests_for(asset(stuck, 2)), 2);
}

#[test]
fn memory_pressure_halts_the_look_ahead_for_proxies() {
    let ahead = |level: PressureLevel| {
        let mut rig = Rig::new(4.0);
        rig.run(&[still(0.0, 0.0)], 10);
        rig.partition
            .set_pressure_input(PressureInput::Fixed(level));
        rig.run(&[moving(0.0, 0.0, 80.0, 0.0)], 10);
        // Out of range, and in range 320 m on.
        rig.resident(1_100.0, 10.0)
    };
    assert!(ahead(PressureLevel::Ok));
    assert!(!ahead(PressureLevel::Hard));
}

/// Every proxy descriptor asked for since the log was `from` long: its cell, when, and by when.
fn proxy_requests(rig: &Rig, from: usize) -> Vec<(CellId, u64, Option<u64>)> {
    let events = rig.io.log()[from..].iter();
    events
        .filter_map(|event| match event {
            IoEvent::Requested {
                cell,
                asset: read,
                tick,
                due_tick,
                ..
            } if *read == asset(*cell, 2) => Some((*cell, *tick, *due_tick)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_proxy_read_ahead_is_due_when_the_source_brings_it_into_range() {
    let mut rig = Rig::new(4.0);
    rig.run(&[still(-1_000.0, 10.0)], 20);
    let from = rig.io.log().len();
    let mut came = std::collections::BTreeMap::new();
    let was: Vec<CellId> = rig.partition.hlod().late_proxies().collect();
    assert!(was.is_empty());
    let grid = GridDesc::default();
    for i in 1..=900u32 {
        let x = -1_000.0 + f64::from(i);
        rig.step(&[moving(x, 10.0, 60.0, 0.0)]);
        // 256 m cells whose near edge is within the radius straight ahead of the source.
        for (cell, ..) in proxy_requests(&rig, from) {
            let b = cell.bounds(&grid);
            let dx = (b.min.0.x - x).max(x - b.max.0.x).max(0.0);
            let dz = (b.min.0.z - 10.0).max(10.0 - b.max.0.z).max(0.0);
            if (dx * dx + dz * dz).sqrt() <= f64::from(PROXY_RADIUS_M) {
                came.entry(cell).or_insert(rig.tick);
            }
        }
    }
    let mut judged = 0;
    for (cell, asked, due) in proxy_requests(&rig, from) {
        let due = due.expect("a read for a source has a due tick");
        assert!(due > asked, "{cell}: asked at {asked}, due at {due}");
        let Some(&came) = came.get(&cell) else {
            continue;
        };
        assert!(due <= came, "{cell}: due {due}, came {came}");
        // One off to the side is due when a turn could bring it in, which is sooner. One straight
        // ahead is due within a few ticks of when it comes.
        let b = cell.bounds(&grid);
        if !(b.min.0.z..b.max.0.z).contains(&10.0) {
            continue;
        }
        assert!(due + 3 >= came, "{cell}: due {due}, came {came}");
        // Four seconds of look-ahead; the first ones came with the source's first motion.
        assert!(came - asked <= 241, "{cell}: {asked}, came {came}");
        judged += 1;
    }
    assert!(judged >= 3, "{judged}");
}

#[test]
fn a_turn_margin_read_is_due_when_the_source_could_be_there() {
    // The row of proxies 3 m out of range to the north of the road: 3 ticks at 60 m/s.
    let mut rig = Rig::new(4.0);
    rig.run(&[still(-300.0, -3.0)], 20);
    let from = rig.io.log().len();
    rig.step(&[moving(-300.0, -3.0, 60.0, 0.0)]);
    let beside = proxy(-300.0, 780.0);
    let asked = proxy_requests(&rig, from);
    let found = asked.iter().find(|(cell, ..)| *cell == beside);
    let (_, tick, due) = found.expect("read for the turn");
    assert!((2..=3).contains(&(due.unwrap() - tick)), "{tick} {due:?}");
}

#[test]
fn a_proxy_in_range_is_due_after_the_cells_needed_now_and_a_pinned_one_at_no_tick() {
    let mut rig = Rig::new(4.0);
    rig.step(&[still(10.0, 10.0)]);
    let asked = proxy_requests(&rig, 0);
    assert!(asked.len() > 30);
    assert!(asked.iter().all(|(_, tick, due)| *due == Some(tick + 1)));
    let cells = rig.io.log().iter().filter_map(|event| match event {
        IoEvent::Requested { cell, due_tick, .. } if cell.level() == 0 => Some(*due_tick),
        _ => None,
    });
    let cells: Vec<Option<u64>> = cells.collect();
    assert!(!cells.is_empty() && cells.iter().all(|due| *due == Some(1)));
    let mut rig = Rig::new(4.0);
    rig.partition.pin_region(landing());
    rig.step(&[]);
    let asked = proxy_requests(&rig, 0);
    assert!(asked.len() > 30);
    assert!(asked.iter().all(|(.., due)| due.is_none()));
}

#[test]
fn the_bytes_of_proxies_are_counted_in_flight_and_resident() {
    let mut rig = Rig::new(4.0);
    let source = [still(10.0, 10.0)];
    let first = rig.step(&source);
    let grid = GridDesc::default();
    let stored: u64 = proxy_requests(&rig, 0)
        .iter()
        .map(|(cell, ..)| {
            assert_eq!(cell.level(), 1, "{:?}", cell.bounds(&grid));
            let manifest = rig.partition.manifest();
            let record = manifest.find(*cell).unwrap();
            let bytes = manifest
                .payloads(&record)
                .map(|p| u64::from(p.stored_bytes));
            bytes.sum::<u64>()
        })
        .sum();
    assert!(stored > 0);
    assert_eq!(first.proxy_in_flight_bytes, stored);
    assert_eq!(first.proxy_resident_bytes, 0);
    // The cells' bytes are counted apart, as before.
    assert!(first.in_flight_bytes > 0);
    let settled = rig.run(&source, 20);
    assert_eq!(settled.proxy_in_flight_bytes, 0);
    // A mesh of 16 bytes each; a descriptor's bytes are not kept.
    let resident = u64::from(settled.proxies_resident);
    assert!(resident > 30);
    assert_eq!(settled.proxy_resident_bytes, resident * 16);
    let metrics = Metrics::new();
    first.publish(&StreamingStats::default(), &metrics);
    assert_eq!(
        metrics.gauge("euc.world.proxy_inflight_bytes"),
        stored as i64
    );
    settled.publish(&first, &metrics);
    assert_eq!(metrics.gauge("euc.world.proxy_inflight_bytes"), 0);
    assert_eq!(
        metrics.gauge("euc.world.proxy_resident_bytes"),
        (resident * 16) as i64
    );
    // With nobody there they go, and their bytes with them.
    assert_eq!(rig.run(&[], 30).proxy_resident_bytes, 0);
}

#[test]
fn a_cinematic_that_waits_without_a_pin_waits_for_its_proxies() {
    let around = |x: f64, z: f64| DAabb {
        min: pos(x - 50.0, z - 50.0),
        max: pos(x + 50.0, z + 50.0),
    };
    // The opening shot, and a cut 2 s later to the other side of the city.
    let camera = [PlannerSource {
        motion: MotionModel::Scripted,
        future: vec![(2.0, pos(1_100.0, 1_100.0))],
        ..PlannerSource::new(pos(-1_100.0, -1_100.0), SourcePriority::Cinematic)
    }];
    let (opening, cut) = (around(-1_100.0, -1_100.0), around(1_100.0, 1_100.0));
    let (near_opening, near_cut) = (proxy(-500.0, -1_100.0), proxy(500.0, 1_100.0));
    let mut rig = Rig::new(4.0);
    for slow in [near_opening, near_cut] {
        rig.io.set_stalled(asset(slow, 2), true);
    }
    rig.run(&camera, 60);
    // Everything but one proxy each is in.
    assert!(rig.resident(-1_100.0, -1_100.0) && rig.resident(1_100.0, 1_100.0));
    assert!(!rig.partition.is_region_ready(opening));
    assert!(!rig.partition.is_region_ready(cut));
    rig.io.set_stalled(asset(near_opening, 2), false);
    rig.run(&camera, 2);
    assert!(rig.partition.is_region_ready(opening));
    assert!(!rig.partition.is_region_ready(cut));
    rig.io.set_stalled(asset(near_cut, 2), false);
    let before = rig.run(&camera, 2);
    assert!(rig.partition.is_region_ready(cut));
    // The cut finds none late.
    let after = rig.run(&[still(1_100.0, 1_100.0)], 20);
    assert_eq!(after.late_proxy_events, before.late_proxy_events);
}

#[test]
fn a_cinematic_does_not_wait_for_what_nothing_reads_or_has_failed() {
    let place = DAabb {
        min: pos(1_050.0, 1_050.0),
        max: pos(1_150.0, 1_150.0),
    };
    // One proxy in range fails every time.
    let mut rig = Rig::new(4.0);
    rig.io.fail_next(asset(proxy(500.0, 1_100.0), 2), 1_000);
    rig.run(&[still(1_100.0, 1_100.0)], 30);
    assert!(rig.partition.stats().late_proxies_now > 0);
    assert!(rig.partition.is_region_ready(place));
    // Pressure holds back the far side of a cut: nothing reads it, so nobody waits for its
    // proxies.
    let mut rig = Rig::new(4.0);
    rig.partition
        .set_pressure_input(PressureInput::Fixed(PressureLevel::Hard));
    let camera = [PlannerSource {
        motion: MotionModel::Scripted,
        future: vec![(2.0, pos(2_550.0, 2_550.0))],
        ..PlannerSource::new(pos(-1_100.0, -1_100.0), SourcePriority::Cinematic)
    }];
    // Off the end of the city: no cells there, and the proxy of its corner in range.
    let bare = DAabb {
        min: pos(2_500.0, 2_500.0),
        max: pos(2_600.0, 2_600.0),
    };
    let corner = asset(proxy(1_950.0, 1_950.0), 2);
    rig.io.set_stalled(corner, true);
    rig.run(&camera, 30);
    assert!(!rig.resident(1_950.0, 1_950.0));
    assert!(rig.partition.is_region_ready(bare));
    // Without the pressure it is read, and waited for.
    rig.partition
        .set_pressure_input(PressureInput::Fixed(PressureLevel::Ok));
    rig.run(&camera, 30);
    assert!(!rig.partition.is_region_ready(bare));
    rig.io.set_stalled(corner, false);
    rig.run(&camera, 10);
    assert!(rig.resident(1_950.0, 1_950.0));
    assert!(rig.partition.is_region_ready(bare));
}
