//! LGT-72: a world's lamps at run time. A row of 16 m cells is streamed through a real
//! `WorldPartition` and `ScriptedIo`; the lamps of the cells' `static_lighting` payloads come and go
//! in lighting with their cell and their room. No device is needed. How they look is tested in
//! `baked_lighting.rs`.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_lighting::{LightDesc, LightingFeature, LightingHandle};
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_world::{
    CellId, CellPayloadKind, CellState, GridDesc, InteriorId, PartitionRole, PayloadRecord,
    PlannerConfig, PlannerSource, PortalId, PortalKind, PortalRecord, ScriptedIo, SourcePriority,
    StaticLight, StaticLightShape, StaticLighting, StreamConfig, WorldManifest, WorldPartition,
    STATIC_LIGHTING_KIND,
};
use euc_world_cook::{InteriorDesc, ManifestBuilder};
use euc_world_render::{world_lamp_key, LampId, WorldLampCounters, WorldLamps};

const FIRST: u32 = 8;
const CELLS: u32 = 6;
/// The cell with a room, two point lamps with a disc between them, and a lamp in the room.
const LIT: u32 = 9;
/// A cell with one lamp.
const FAR: u32 = 12;
const ROOM: InteriorId = InteriorId(3);
/// Where the source stands, in metres along the row: at both [`LIT`] is active, at the second its
/// room too.
const OUTSIDE: f64 = 12.5;
const AT_ROOM: f64 = 29.0;
/// Over [`FAR`]'s middle: [`LIT`] is gone.
const AT_FAR: f64 = 72.0;

fn grid() -> GridDesc {
    GridDesc::new(16.0, 3, 5, 64.0).unwrap()
}

fn leaf(x: u32) -> CellId {
    CellId::new(0, x, 8, 0).unwrap()
}

fn corner(cell: CellId) -> WorldPos {
    let b = cell.bounds(&grid());
    WorldPos(DVec3::new(b.min.0.x, 0.0, b.min.0.z))
}

fn light(position: WorldPos, shape: StaticLightShape, intensity: f32) -> StaticLight {
    StaticLight {
        position,
        shape,
        rotation: Quat::IDENTITY,
        color: [1.2, 0.9, 0.6],
        intensity,
        two_sided: false,
    }
}

/// In the order of the payload: the brightest first.
fn lit_lights() -> Vec<StaticLight> {
    let at = |x: f32, y: f32, z: f32| corner(leaf(LIT)).offset(Vec3::new(x, y, z));
    vec![
        light(at(3.0, 3.0, 3.0), StaticLightShape::Point, 800.0),
        light(
            at(5.0, 3.0, 3.0),
            StaticLightShape::Disc { radius: 0.2 },
            1000.0,
        ),
        light(at(7.0, 3.0, 3.0), StaticLightShape::Point, 200.0),
        light(at(13.0, 2.0, 13.0), StaticLightShape::Point, 100.0),
    ]
}

fn lamp(index: u32) -> LampId {
    LampId {
        cell: leaf(LIT),
        index,
    }
}

struct Rig {
    lighting: LightingHandle,
    partition: WorldPartition,
    lamps: WorldLamps,
    io: ScriptedIo,
    world: World,
    tick: u64,
}

impl Rig {
    fn new() -> Rig {
        Self::over(lit_lights())
    }

    fn over(lit: Vec<StaticLight>) -> Rig {
        let mut manifest = ManifestBuilder::new(grid());
        let mut io = ScriptedIo::new(5);
        io.set_latency(1, 0);
        for x in FIRST..FIRST + CELLS {
            let at = corner(leaf(x)).offset(Vec3::new(8.0, 3.0, 8.0));
            let lights = match x {
                LIT => lit.clone(),
                FAR => vec![light(at, StaticLightShape::Point, 800.0)],
                _ => Vec::new(),
            };
            let bytes = StaticLighting::new(lights, Vec::new()).encode().unwrap();
            let record = PayloadRecord {
                kind: STATIC_LIGHTING_KIND,
                layer: None,
                asset: AssetId(0x10_0000 + u128::from(x)),
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            };
            manifest.add_payload(leaf(x), record);
            manifest.include_height(leaf(x), 0.0, 4.0);
            io.insert(record.asset, 0, bytes);
        }
        let in_room =
            |x: f32, y: f32, z: f32| corner(leaf(LIT)).offset(Vec3::new(11.0 + x, y, 10.5 + z));
        manifest.add_interior(InteriorDesc {
            id: ROOM,
            bounds: DAabb {
                min: in_room(0.0, 0.0, 0.0),
                max: in_room(4.5, 3.0, 5.0),
            },
        });
        manifest.add_portal(PortalRecord {
            id: PortalId(1),
            from: ROOM,
            to: None,
            kind: PortalKind::Door,
            flags: 0,
            door: None,
            centre: in_room(2.0, 1.0, 0.0),
            normal: [0.0, 0.0, -1.0],
            half_extents: [0.5, 1.0],
        });
        let mut planner = PlannerConfig::default();
        planner.load_radius_m[0] = 4.0;
        planner.keep_margin = 0.0;
        planner.lookahead_s = 0.0;
        let mut partition = WorldPartition::new(
            WorldManifest::open(manifest.finish().unwrap()).unwrap(),
            PartitionRole::Client,
            planner,
            StreamConfig::default(),
        );
        let lamps = WorldLamps::new();
        lamps.register(&mut partition).unwrap();
        Rig {
            lighting: LightingFeature::new().handle(),
            partition,
            lamps,
            io,
            world: World::new(WorldDesc::default()),
            tick: 0,
        }
    }

    /// One tick with the source at `x` metres along the row.
    fn step(&mut self, x: f64) {
        let at = corner(leaf(FIRST)).offset(Vec3::new(x as f32, 1.0, 8.0));
        let source = [PlannerSource::new(at, SourcePriority::Player)];
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.partition
            .update_with_sources(self.tick, &source, &mut self.world, &mut self.io);
        self.lamps.sync(&self.partition, &self.lighting);
        // Whatever the tick brought: no lamp is on without its cell or its room. A cell that is
        // on its way out keeps its content till it is told, and its lamps with it.
        let cell = self.partition.cell_state(leaf(LIT));
        let room = self.partition.interior_state(ROOM) == CellState::Active;
        if cell != CellState::Deactivating {
            assert_eq!(self.on(0), cell == CellState::Active, "{cell:?}");
        }
        assert_eq!(self.on(3), self.on(0) && room);
        assert_eq!(self.set(1), None);
    }

    fn run(&mut self, x: f64, ticks: u32) {
        for _ in 0..ticks {
            self.step(x);
        }
    }

    /// What lighting has under a lamp of [`LIT`].
    fn set(&self, index: u32) -> Option<LightDesc> {
        self.lighting.light(world_lamp_key(lamp(index)))
    }

    fn on(&self, index: u32) -> bool {
        self.set(index).is_some()
    }
}

#[test]
fn lamps_come_and_go_with_their_cell() {
    let mut rig = Rig::new();
    let far = world_lamp_key(LampId {
        cell: leaf(FAR),
        index: 0,
    });
    rig.run(OUTSIDE, 12);
    let first = rig.set(0).unwrap();
    assert_eq!(first.position, lit_lights()[0].position);
    assert_eq!(first.color, [1.2, 0.9, 0.6]);
    assert!((first.intensity - 63.66).abs() < 0.01 && (first.range_m - 11.28).abs() < 0.01);
    assert!(first.casts_shadows && first.contact_shadows);
    assert!(rig.lighting.light(far).is_none());
    rig.run(AT_FAR, 12);
    assert!(!rig.on(0) && !rig.on(2));
    assert!(rig.lighting.light(far).is_some());
    assert_eq!(rig.lamps.counters().set, 1);
    assert_eq!(rig.lamps.nearest(lit_lights()[0].position, 1.0), None);
    rig.run(OUTSIDE, 12);
    assert_eq!(rig.set(0), Some(first));
    assert!(rig.lighting.light(far).is_none());
}

/// The partition takes a cell from loaded to active in one tick here, so the kind is called by hand.
#[test]
fn a_loaded_cells_lamps_wait_until_it_is_active() {
    let mut rig = Rig::new();
    let mut kind = rig.lamps.payload_kind();
    let cell = leaf(LIT);
    let bytes = StaticLighting::new(lit_lights(), Vec::new())
        .encode()
        .unwrap();
    let counts = |rig: &Rig| {
        rig.lamps.sync(&rig.partition, &rig.lighting);
        let counters = rig.lamps.counters();
        (counters.staged, counters.known, counters.set)
    };
    kind.on_loaded(cell, None, &bytes, &mut rig.world).unwrap();
    assert_eq!(counts(&rig), (1, 3, 0));
    kind.on_activate(cell, &mut rig.world);
    assert_eq!(counts(&rig), (1, 3, 2));
    kind.on_deactivate(cell, &mut rig.world);
    assert_eq!(counts(&rig), (1, 3, 0));
    kind.on_unloaded(cell, &mut rig.world);
    assert_eq!(counts(&rig), (0, 0, 0));
    // Gone and back with another lamp between two syncs: the new one is set.
    kind.on_loaded(cell, None, &bytes, &mut rig.world).unwrap();
    kind.on_activate(cell, &mut rig.world);
    assert_eq!(counts(&rig), (1, 3, 2));
    kind.on_unloaded(cell, &mut rig.world);
    let other = StaticLighting::new(lit_lights()[2..].to_vec(), Vec::new());
    let other = other.encode().unwrap();
    kind.on_loaded(cell, None, &other, &mut rig.world).unwrap();
    kind.on_activate(cell, &mut rig.world);
    assert_eq!(counts(&rig), (1, 2, 1));
    assert_eq!(rig.set(0).unwrap().position, lit_lights()[2].position);
    assert!(!rig.on(2));
    let cut = &bytes[..bytes.len() - 1];
    assert!(kind.on_loaded(cell, None, cut, &mut rig.world).is_err());
}

#[test]
fn a_rooms_lamp_waits_for_the_room() {
    let mut rig = Rig::new();
    let state = |rig: &Rig| {
        let lamps = rig.lamps.lamps();
        let lamp = lamps.iter().find(|l| l.id == lamp(3)).unwrap();
        assert_eq!(lamp.room, Some(ROOM));
        assert_eq!(lamp.live, rig.on(3));
        lamp.live
    };
    rig.run(OUTSIDE, 12);
    assert!(rig.on(0) && !state(&rig));
    rig.run(AT_ROOM, 12);
    assert!(rig.on(0) && state(&rig));
    rig.run(OUTSIDE, 12);
    assert!(rig.on(0) && !state(&rig));
}

#[test]
fn an_area_lamp_is_left_to_the_bake() {
    let mut rig = Rig::new();
    rig.run(OUTSIDE, 12);
    let listed = lit_lights();
    let ids: Vec<LampId> = rig.lamps.lamps().iter().map(|l| l.id).collect();
    assert_eq!(ids, [lamp(0), lamp(2), lamp(3)]);
    assert_eq!(rig.set(2).unwrap().position, listed[2].position);
    assert_eq!(rig.lamps.nearest(listed[1].position, 5.0), Some(lamp(0)));
    assert_eq!(rig.lamps.nearest(listed[2].position, 0.1), Some(lamp(2)));
    assert_eq!(rig.lamps.nearest(listed[1].position, 1.9), None);
    let counters = rig.lamps.counters();
    let want = WorldLampCounters {
        staged: counters.staged,
        known: 3,
        set: 2,
        area: 1,
    };
    assert_eq!(counters, want);
}

#[test]
fn a_lamp_keeps_its_scale() {
    let mut rig = Rig::new();
    rig.run(OUTSIDE, 12);
    let listed = rig.set(0).unwrap();
    let scaled = |scale: f32| {
        let mut desc = listed;
        desc.intensity *= scale;
        desc
    };
    assert!(rig.lamps.set_scale(lamp(0), 0.5));
    rig.step(OUTSIDE);
    assert_eq!(rig.set(0), Some(scaled(0.5)));
    for refused in [f32::NAN, f32::INFINITY, -1.0] {
        assert!(!rig.lamps.set_scale(lamp(0), refused));
    }
    assert_eq!(rig.lamps.scale(lamp(0)), 0.5);
    // Out, away and back: still out.
    assert!(rig.lamps.set_scale(lamp(2), 0.0));
    rig.run(OUTSIDE, 1);
    assert!(rig.on(0) && !rig.on(2));
    rig.run(AT_FAR, 12);
    assert!(!rig.on(0));
    rig.run(OUTSIDE, 12);
    assert_eq!(rig.set(0), Some(scaled(0.5)));
    assert!(!rig.on(2));
    let out = rig.lamps.lamps()[1];
    assert_eq!((out.id, out.live, out.scale), (lamp(2), true, 0.0));
    assert!(rig.lamps.set_scale(lamp(0), 1.0) && rig.lamps.set_scale(lamp(2), 1.0));
    rig.step(OUTSIDE);
    assert_eq!(rig.set(0), Some(listed));
    assert_eq!(rig.set(2).unwrap().range_m, listed.range_m / 2.0);
}

#[test]
fn lamps_come_back_after_clear_lights() {
    let mut rig = Rig::new();
    rig.run(OUTSIDE, 12);
    let before = rig.set(0);
    assert!(before.is_some());
    rig.lighting.clear_lights();
    assert!(!rig.on(0));
    rig.step(OUTSIDE);
    assert_eq!(rig.set(0), before);
    assert!(rig.on(2));
}

/// The aim is below 0.1 ms on the test machine.
#[test]
#[ignore = "a measurement"]
fn measure_the_sync_of_a_thousand_lamps() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mut lights = lit_lights();
    let at = |i: u32| {
        Vec3::new(
            1.0 + 0.4 * (i % 20) as f32,
            3.0,
            0.1 + 0.15 * (i / 20) as f32,
        )
    };
    lights.extend((0..996).map(|i| {
        light(
            corner(leaf(LIT)).offset(at(i)),
            StaticLightShape::Point,
            50.0,
        )
    }));
    let mut rig = Rig::over(lights);
    rig.run(OUTSIDE, 12);
    assert_eq!(rig.lamps.counters().known, 999);
    let mut times: Vec<f64> = (0..200)
        .map(|_| {
            let start = std::time::Instant::now();
            rig.lamps.sync(&rig.partition, &rig.lighting);
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("measure: sync of 999 lamps: median {:.4} ms", times[100]);
}
