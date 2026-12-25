//! PHYS-06c: cooked static colliders on world partition's fake IO. They are in the physics
//! world exactly while their cell is active, prepared off the tick thread, and nothing of the
//! cell is there before them.

use std::sync::mpsc::{channel, Sender};

use euc_asset_db::AssetId;
use euc_ecs::{EntityGuid, World, WorldDesc};
use euc_kernel::{JobDesc, JobSystem, TaskPriority};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    BodyDesc, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, Ray, RayHit, RegionGrid,
    RegionId, ShapeRef, SimJobs,
};
use euc_physics_cook::{cook_trimesh, CookBudgets, MeshInput};
use euc_reflect::settings::Values;
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, DataLayerId, DataLayerKind,
    GridDesc, ManifestLayer, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig, WorldManifest,
    ENTITIES_KIND,
};
use euc_world_cook::{
    build_static_colliders, physics_region_size_m, ColliderShape, EntityPayloadBuilder,
    ManifestBuilder, StaticColliderObject,
};
use euc_world_physics::{
    align_regions, grid_for, StaticCollidersKind, StreamedColliders, WorldPhysicsError,
    STATIC_COLLIDERS_KIND,
};

const NIGHT: DataLayerId = DataLayerId(1);
const MISSION: DataLayerId = DataLayerId(2);
const WIDEST: f64 = RegionGrid::MAX_SIZE_M;
const WORLD: AssetId = AssetId(0xE0);

/// 128 m leaves, 524 km across, so 150 km out is inside.
fn grid() -> GridDesc {
    GridDesc::new(128.0, 8, 12, 64.0).unwrap()
}

/// The leaf cell `dx`, `dz` cells on from the one 150 km out on both axes.
fn cell(dx: u32, dz: u32) -> CellId {
    let at = CellId::from_world(wp(150_000.0, 0.0, 150_000.0), 0, &grid());
    CellId::new(0, at.x() + dx, at.y() + dz, 0).unwrap()
}

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn centre(c: CellId) -> WorldPos {
    c.bounds(&grid()).center()
}

/// A 2 m cube standing on the ground `x` metres east of its cell's middle.
fn cube(guid: u64, c: CellId, x: f32, layer: Option<DataLayerId>) -> StaticColliderObject<'static> {
    StaticColliderObject {
        guid,
        cell: c,
        layer,
        shape: ColliderShape::Cuboid(Vec3::new(1.0, 1.0, 1.0)),
        position: centre(c).offset(Vec3::new(x, 1.0, 0.0)),
        rotation: Quat::IDENTITY,
        material: 0,
        collision_layer: 0,
        user_tag: guid as u32,
    }
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    /// A world whose cells hold `objects`, and one entity in each of `entities`.
    fn new(objects: &[StaticColliderObject<'_>], entities: &[CellId], workers: usize) -> Rig {
        Rig::with_regions(objects, entities, workers, 2_048.0)
    }

    fn with_regions(
        objects: &[StaticColliderObject<'_>],
        entities: &[CellId],
        workers: usize,
        region_size_m: f64,
    ) -> Rig {
        Rig::build(objects, entities, workers, region_size_m, region_size_m)
    }

    fn cooked_for(objects: &[StaticColliderObject<'_>], cooked_m: f64, region_size_m: f64) -> Rig {
        Rig::build(objects, &[], 0, cooked_m, region_size_m)
    }

    fn build(
        objects: &[StaticColliderObject<'_>],
        entities: &[CellId],
        workers: usize,
        cooked_m: f64,
        region_size_m: f64,
    ) -> Rig {
        let mut world = World::new(WorldDesc::default());
        let mut desc = PhysicsWorldDesc {
            region_size_m,
            ..PhysicsWorldDesc::default()
        };
        align_regions(&mut desc, &grid()).unwrap();
        world.insert_resource(PhysicsWorld::new(desc).unwrap());
        world.insert_resource(SimJobs::new(workers));

        let build = build_static_colliders(&grid(), cooked_m, WORLD, objects).unwrap();
        let mut builder = ManifestBuilder::new(grid());
        for id in [NIGHT, MISSION] {
            builder.add_layer(ManifestLayer {
                id,
                kind: DataLayerKind::Mission,
                priority: 0,
                replicated: false,
            });
        }
        build.add_to_manifest(&mut builder);
        let mut io = ScriptedIo::new(2);
        for payload in &build.payloads {
            io.insert(payload.asset, 0, payload.bytes.clone());
        }
        for c in entities {
            let mut payload = EntityPayloadBuilder::new();
            payload.add_entity(c.to_bits());
            let bytes = payload.finish().unwrap();
            let asset = AssetId::derive(WORLD, &format!("entities/{c}"));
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
        // A server streams colliders as a client does.
        let mut activation = Activation::new(PartitionRole::Server);
        activation
            .register_payload_kind(Box::new(StaticCollidersKind::new(grid())))
            .unwrap();
        Rig {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world,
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
        (0..ticks).for_each(|_| self.step());
    }

    fn want(&mut self, c: CellId, wanted: bool) {
        assert!(self.streamer.set_wanted(c, wanted, None));
    }

    /// Steps until `c` is in `state`. The jobs take what time they take.
    fn until(&mut self, c: CellId, state: CellState) {
        for _ in 0..2_000 {
            if self.streamer.state(c) == state {
                return;
            }
            self.step();
            std::thread::yield_now();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!(
            "{c} is {:?}, not {state:?}: {:?}",
            self.streamer.state(c),
            self.streamer.failure(c)
        );
    }

    fn physics(&self) -> &PhysicsWorld {
        self.world.resource::<PhysicsWorld>().unwrap()
    }

    fn batches(&self) -> usize {
        self.physics().static_batches()
    }

    /// What a ray straight down `x` metres east of `c`'s middle hits.
    fn hit(&self, c: CellId, x: f32) -> Option<RayHit> {
        let from = centre(c).offset(Vec3::new(x, 50.0, 0.0));
        let down = Ray::new(from, Vec3::new(0.0, -1.0, 0.0), 100.0);
        self.physics()
            .query()
            .raycast(&down, &QueryFilter::default())
    }

    fn tag(&self, c: CellId, x: f32) -> Option<u32> {
        self.hit(c, x).map(|hit| {
            assert!((hit.distance - 48.0).abs() < 1.0e-3, "{hit:?}");
            hit.user_tag
        })
    }
}

/// Keeps a pool's only worker busy until told to go on.
fn hold(jobs: &JobSystem) -> Sender<()> {
    let (go, wait) = channel::<()>();
    let (started, up) = channel::<()>();
    let desc = JobDesc {
        name: "test.hold",
        priority: TaskPriority::High,
        tag: euc_memory::MemTag::Untagged,
    };
    let _ = jobs.spawn(desc, move || {
        started.send(()).unwrap();
        let _ = wait.recv();
    });
    up.recv().unwrap();
    go
}

#[test]
fn a_block_of_cells_puts_its_colliders_in_and_takes_them_out() {
    let cells: Vec<CellId> = (0..9).map(|i| cell(i % 3, i / 3)).collect();
    let objects: Vec<_> = (0..18)
        .map(|i| cube(i + 1, cells[i as usize / 2], (i % 2) as f32 * 20.0, None))
        .collect();
    let ends = [0, 2].map(|workers| {
        let mut rig = Rig::new(&objects, &[], workers);
        let empty = rig.physics().state_hash();
        for (n, c) in cells.iter().enumerate() {
            let tags = (2 * n as u32 + 1, 2 * n as u32 + 2);
            assert_eq!(rig.tag(*c, 0.0), None);
            rig.want(*c, true);
            rig.until(*c, CellState::Activating);
            assert_eq!(rig.tag(*c, 0.0), None, "not before the cell is active");
            rig.until(*c, CellState::Active);
            assert_eq!(
                (rig.tag(*c, 0.0), rig.tag(*c, 20.0)),
                (Some(tags.0), Some(tags.1))
            );
            assert_eq!(rig.batches(), n + 1);
            let streamed = rig.world.resource::<StreamedColliders>().unwrap();
            assert_eq!(streamed.batches(*c).len(), 1);
            assert!(streamed.memory_bytes() > 0);
        }
        let full = rig.physics().state_hash();
        for (n, c) in cells.iter().enumerate() {
            rig.want(*c, false);
            rig.until(*c, CellState::Unloaded);
            assert_eq!(rig.tag(*c, 0.0), None);
            assert_eq!(rig.batches(), cells.len() - n - 1);
        }
        let streamed = rig.world.resource::<StreamedColliders>().unwrap();
        assert_eq!((streamed.cells().count(), streamed.refused()), (0, 0));
        assert_eq!(streamed.memory_bytes(), 0);
        assert_eq!(rig.physics().state_hash(), empty);
        full
    });
    assert_eq!(ends[0], ends[1], "the same world with jobs and without");
}

#[test]
fn nothing_of_the_cell_is_there_before_its_colliders() {
    let c = cell(0, 0);
    let mut rig = Rig::new(&[cube(1, c, 0.0, None)], &[c], 1);
    let entity = EntityGuid(c.to_bits());
    let jobs = rig.world.resource::<SimJobs>().unwrap().0.clone();
    let go = hold(&jobs);
    rig.want(c, true);
    rig.until(c, CellState::Activating);
    // The tick thread neither waits for the job nor does its work.
    rig.run(50);
    assert_eq!(rig.streamer.state(c), CellState::Activating);
    assert_eq!((rig.batches(), rig.world.guid_entity(entity)), (0, None));
    go.send(()).unwrap();
    rig.until(c, CellState::Active);
    assert_eq!(rig.batches(), 1);
    assert!(rig.world.guid_entity(entity).is_some());
}

#[test]
fn a_cell_given_up_while_it_prepares_inserts_nothing() {
    let c = cell(0, 0);
    let mut rig = Rig::new(&[cube(1, c, 0.0, None)], &[], 1);
    let jobs = rig.world.resource::<SimJobs>().unwrap().0.clone();
    let go = hold(&jobs);
    rig.want(c, true);
    rig.until(c, CellState::Activating);
    rig.run(3);
    rig.want(c, false);
    rig.until(c, CellState::Unloaded);
    go.send(()).unwrap();
    rig.run(20);
    assert_eq!(rig.batches(), 0);
    assert!(
        rig.world.resource::<StreamedColliders>().is_none(),
        "never activated"
    );
    // It loads as usual the next time.
    rig.want(c, true);
    rig.until(c, CellState::Active);
    assert_eq!(rig.tag(c, 0.0), Some(1));
}

#[test]
fn a_layers_colliders_come_and_go_with_the_layer() {
    let c = cell(0, 0);
    // Both layers hold the same cube 40 m out: the same colliders twice.
    let mut twin = cube(9, c, 40.0, Some(MISSION));
    twin.user_tag = 3;
    let objects = [cube(1, c, 0.0, None), cube(3, c, 40.0, Some(NIGHT)), twin];
    let mut rig = Rig::new(&objects, &[], 2);
    let at = |rig: &Rig| (rig.tag(c, 0.0), rig.tag(c, 40.0), rig.batches());
    let settle = |rig: &mut Rig| {
        for _ in 0..60 {
            rig.step();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    rig.want(c, true);
    rig.until(c, CellState::Active);
    assert_eq!(at(&rig), (Some(1), None, 1));
    rig.streamer.set_layer_loaded(NIGHT, true);
    settle(&mut rig);
    assert_eq!(at(&rig), (Some(1), Some(3), 2));
    // Physics takes identical colliders once. They stay when the layer that brought them goes.
    rig.streamer.set_layer_loaded(MISSION, true);
    settle(&mut rig);
    assert_eq!(at(&rig), (Some(1), Some(3), 2));
    rig.streamer.set_layer_loaded(NIGHT, false);
    settle(&mut rig);
    assert_eq!(at(&rig), (Some(1), Some(3), 2));
    rig.streamer.set_layer_loaded(MISSION, false);
    settle(&mut rig);
    assert_eq!(at(&rig), (Some(1), None, 1));
    // A cell that loads with a layer on has it, and takes it along when it goes.
    rig.want(c, false);
    rig.until(c, CellState::Unloaded);
    rig.streamer.set_layer_loaded(NIGHT, true);
    rig.want(c, true);
    rig.until(c, CellState::Active);
    assert_eq!(at(&rig), (Some(1), Some(3), 2));
    rig.want(c, false);
    rig.until(c, CellState::Unloaded);
    assert_eq!(at(&rig), (None, None, 0));
}

#[test]
fn a_cell_larger_than_a_region_is_split_by_region() {
    // A 4,096 m cell over four regions of 2,048 m, with a collider in each and one 1 m past the
    // middle, and a cooked mesh whose vertices are far from its own origin.
    let c = CellId::from_world(wp(150_000.0, 0.0, 150_000.0), 5, &grid());
    let quad = [
        [900.0, 1.0, 0.0],
        [902.0, 1.0, 0.0],
        [902.0, 1.0, 2.0],
        [900.0, 1.0, 2.0],
    ];
    let cooked = cook_trimesh(
        &MeshInput {
            positions: &quad,
            triangles: &[[0, 2, 1], [0, 3, 2]],
            materials: None,
        },
        &CookBudgets::default(),
    )
    .unwrap();
    let mut objects: Vec<_> = [-1.0f32, 1.0]
        .iter()
        .flat_map(|x| [-1.0f32, 1.0].map(|z| (*x, z)))
        .enumerate()
        .map(|(i, (x, z))| {
            let mut object = cube(i as u64 + 1, c, 1_000.0 * x, None);
            object.position.0.z += f64::from(1_000.0 * z);
            object
        })
        .collect();
    objects.push(cube(5, c, 1.0, None));
    let mut mesh = cube(6, c, -400.0, None);
    mesh.shape = ColliderShape::Cooked(&cooked.bytes);
    objects.push(mesh);
    let mut rig = Rig::new(&objects, &[], 2);
    rig.want(c, true);
    rig.until(c, CellState::Active);
    assert_eq!(rig.batches(), 4);
    let mut regions: Vec<RegionId> = Vec::new();
    for object in &objects[..4] {
        let from = object.position.offset(Vec3::new(0.0, 49.0, 0.0));
        let ray = Ray::new(from, Vec3::new(0.0, -1.0, 0.0), 100.0);
        let physics = rig.physics();
        let hit = physics.query().raycast(&ray, &QueryFilter::default());
        assert_eq!(hit.map(|h| h.user_tag), Some(object.user_tag));
        regions.push(physics.region_grid().unwrap().region_of(object.position));
    }
    regions.dedup();
    assert_eq!(regions.len(), 4);
    assert_eq!(rig.tag(c, 1.5), Some(5));
    // The mesh's triangles are 900 m east of its object, in the next region.
    let ray = Ray::new(
        centre(c).offset(Vec3::new(501.0, 50.0, 1.0)),
        Vec3::new(0.0, -1.0, 0.0),
        100.0,
    );
    let hit = rig.physics().query().raycast(&ray, &QueryFilter::default());
    assert_eq!(hit.map(|h| h.user_tag), Some(6));
    rig.want(c, false);
    rig.until(c, CellState::Unloaded);
    assert_eq!(rig.batches(), 0);
}

#[test]
fn a_bad_payload_fails_its_cell_and_leaves_nothing() {
    for workers in [0, 1] {
        let (a, b) = (cell(0, 0), cell(1, 0));
        let objects = [cube(1, a, 0.0, None), cube(2, b, 0.0, None)];
        let mut rig = Rig::new(&objects, &[], workers);
        let build = build_static_colliders(&grid(), 2_048.0, WORLD, &objects).unwrap();
        let of = |c| build.payload(c, None).unwrap();
        // One cell's bytes in place of another's, then bytes that are not a batch.
        let junk = vec![7; of(a).bytes.len()];
        for (bytes, why) in [(of(b).bytes.clone(), "another cell"), (junk, "")] {
            rig.io.insert(of(a).asset, 0, bytes);
            rig.want(a, true);
            for _ in 0..200 {
                rig.step();
                std::thread::sleep(std::time::Duration::from_millis(1));
                if rig.streamer.failure(a).is_some() {
                    break;
                }
            }
            let failure = rig.streamer.failure(a).expect("it failed").to_string();
            assert!(
                failure.contains(STATIC_COLLIDERS_KIND) && failure.contains(why),
                "{failure}"
            );
            rig.want(a, false);
            rig.run(5);
            assert_eq!(
                (rig.streamer.state(a), rig.batches()),
                (CellState::Unloaded, 0)
            );
        }
        // The other cell never noticed.
        rig.want(b, true);
        rig.until(b, CellState::Active);
        assert_eq!(rig.tag(b, 0.0), Some(2));
    }
}

#[test]
fn every_leaf_cell_lies_in_one_region() {
    let regions = grid_for(&grid(), 2_048.0).unwrap();
    let inside = |c: CellId| {
        let b = c.bounds(&grid());
        let (lo, hi) = regions.bounds(regions.region_of(b.center()));
        b.min.0.x >= lo.0.x && b.max.0.x <= hi.0.x && b.min.0.z >= lo.0.z && b.max.0.z <= hi.0.z
    };
    let last = grid().cells_per_side(0) - 1;
    for i in (0..=last).step_by(7).chain([last]) {
        assert!(inside(CellId::new(0, i, last - i, 0).unwrap()), "{i}");
    }
    // Not a whole number of cells, less than one, and not a number.
    for size in [2_000.0, 64.0, 0.0, f64::NAN] {
        assert!(matches!(
            grid_for(&grid(), size),
            Err(WorldPhysicsError::RegionNotWholeCells { .. })
        ));
    }
    assert!(matches!(
        grid_for(&grid(), WIDEST + 128.0),
        Err(WorldPhysicsError::Physics(_))
    ));
    assert_eq!(grid_for(&grid(), WIDEST).unwrap().size_m, WIDEST);
}

#[test]
fn every_corner_of_the_widest_region_has_its_floor() {
    // The four leaf cells around a corner where four regions meet, each with a collider close
    // enough to the corner to be copied into the other three.
    let regions = grid_for(&grid(), WIDEST).unwrap();
    let (_, corner) = regions.bounds(regions.region_of(centre(cell(0, 0))));
    let (x, z) = (corner.0.x, corner.0.z);
    let mut objects = Vec::new();
    for (i, (dx, dz)) in [(-5.0, -5.0), (-5.0, 5.0), (5.0, -5.0), (5.0, 5.0)]
        .into_iter()
        .enumerate()
    {
        let at = wp(x + dx, 1.0, z + dz);
        let c = CellId::from_world(at, 0, &grid());
        let mut object = cube(i as u64 + 1, c, 0.0, None);
        object.position = at;
        objects.push(object);
    }
    let mut rig = Rig::with_regions(&objects, &[], 2, WIDEST);
    for object in &objects {
        rig.want(object.cell, true);
        rig.until(object.cell, CellState::Active);
        let ray = Ray::new(
            object.position.offset(Vec3::new(0.0, 49.0, 0.0)),
            Vec3::new(0.0, -1.0, 0.0),
            100.0,
        );
        let hit = rig.physics().query().raycast(&ray, &QueryFilter::default());
        assert_eq!(hit.map(|h| h.user_tag), Some(object.user_tag));
    }
    let streamed = rig.world.resource::<StreamedColliders>().unwrap();
    assert_eq!((rig.batches(), streamed.refused()), (4, 0));
}

#[test]
fn a_collider_over_a_regions_edge_is_met_from_both_sides() {
    // The last cell of a region on x: its cube's middle is half a metre into the next one.
    let regions = grid_for(&grid(), 2_048.0).unwrap();
    let mut c = cell(0, 0);
    let region = |c: CellId| regions.region_of(centre(c));
    while region(CellId::new(0, c.x() + 1, c.y(), 0).unwrap()) == region(c) {
        c = CellId::new(0, c.x() + 1, c.y(), 0).unwrap();
    }
    let mut rig = Rig::new(&[cube(1, c, 64.5, None)], &[], 2);
    rig.want(c, true);
    rig.until(c, CellState::Active);
    assert_eq!(rig.batches(), 1);
    assert_eq!((rig.tag(c, 63.7), rig.tag(c, 65.2)), (Some(1), Some(1)));
    assert_eq!((rig.tag(c, 63.3), rig.tag(c, 65.7)), (None, None));
}

#[test]
fn a_job_frees_what_a_cell_leaves_behind() {
    let c = cell(0, 0);
    let mut rig = Rig::new(&[cube(1, c, 0.0, None)], &[], 1);
    rig.want(c, true);
    rig.until(c, CellState::Active);
    let jobs = rig.world.resource::<SimJobs>().unwrap().0.clone();
    let go = hold(&jobs);
    let before = jobs.stats();
    rig.want(c, false);
    rig.until(c, CellState::Unloaded);
    assert_eq!(rig.batches(), 0);
    let after = jobs.stats();
    assert_eq!(
        (after.submitted - before.submitted, after.completed),
        (1, before.completed),
        "the cell is gone and the job that frees its batch has not run"
    );
    go.send(()).unwrap();
}

/// Flat ground `half` metres each way from its middle, in two triangles.
fn ground(half: f32) -> Vec<u8> {
    let positions = [
        [-half, 0.0, -half],
        [-half, 0.0, half],
        [half, 0.0, half],
        [half, 0.0, -half],
    ];
    let mesh = MeshInput {
        positions: &positions,
        triangles: &[[0, 1, 2], [0, 2, 3]],
        materials: None,
    };
    cook_trimesh(&mesh, &CookBudgets::default()).unwrap().bytes
}

#[test]
fn ground_over_a_regions_corner_holds_everywhere() {
    // The cell of 4,096 m over the corner of four regions of 2,048 m, and 300 m of ground on it.
    let c = CellId::from_world(wp(150_000.0, 0.0, 150_000.0), 5, &grid());
    let bytes = ground(150.0);
    let turn = 0.2_f32;
    let mut object = cube(6, c, 0.0, None);
    object.shape = ColliderShape::Cooked(&bytes);
    object.rotation = Quat {
        x: 0.0,
        y: turn.sin(),
        z: 0.0,
        w: turn.cos(),
    };
    let mut rig = Rig::new(&[object], &[], 2);
    rig.want(c, true);
    rig.until(c, CellState::Active);
    assert_eq!(rig.batches(), 4);
    let corner = object.position;
    let falls = |x: f64, z: f64| {
        let from = wp(corner.0.x + x, corner.0.y + 20.0, corner.0.z + z);
        let ray = Ray::new(from, Vec3::new(0.0, -1.0, 0.0), 50.0);
        let hit = rig.physics().query().raycast(&ray, &QueryFilter::default());
        assert_eq!(hit.map(|h| h.user_tag), Some(object.user_tag), "{x}, {z}");
        assert!((hit.unwrap().distance - 20.0).abs() < 1e-3);
    };
    // On the regions' edges, a hair to either side, and out to the ground's rim.
    for along in (-28..=28).map(|i| f64::from(i) * 5.0) {
        for side in [-1.0, -0.001, 0.0, 0.001, 1.0] {
            falls(along, side);
            falls(side, along);
        }
    }

    // Balls dropped at the corner and along an edge come to rest on it.
    let jobs = rig.world.resource::<SimJobs>().unwrap().0.clone();
    let physics = rig.world.resource_mut::<PhysicsWorld>().unwrap();
    let balls: Vec<_> = [(0.0, 0.0), (0.2, 60.0), (-90.0, -0.2), (70.0, 70.0)]
        .into_iter()
        .map(|(x, z)| {
            let at = wp(corner.0.x + x, corner.0.y + 1.0, corner.0.z + z);
            let ball = physics.create_body(&BodyDesc::dynamic(at)).unwrap();
            let shape = ColliderDesc::new(ShapeRef::sphere(0.5));
            physics.attach_collider(ball, &shape).unwrap();
            ball
        })
        .collect();
    for _ in 0..180 {
        physics.step(&jobs, 1.0 / 60.0);
    }
    for ball in balls {
        let (at, _) = rig.physics().body_pose(ball).unwrap();
        assert!((at.0.y - corner.0.y - 0.5).abs() < 0.02, "{at:?}");
    }
}

/// Physics measures each part of a cut mesh from its own region, in `f32`. No ray falls between
/// two of them, wherever the ground stands: at and beside the cuts, with a side of the mesh along
/// one too.
#[test]
fn no_ray_falls_through_a_cut() {
    let c = CellId::from_world(wp(150_000.0, 0.0, 150_000.0), 5, &grid());
    let corner = centre(c).0;
    let bytes = ground(150.0);
    // Four squares that share their sides: along the cuts when it stands on the corner.
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for z in 0..3u32 {
        for x in 0..3u32 {
            positions.push([x as f32 * 150.0 - 150.0, 0.0, z as f32 * 150.0 - 150.0]);
            if x < 2 && z < 2 {
                let i = z * 3 + x;
                triangles.extend([[i, i + 3, i + 1], [i + 1, i + 3, i + 4]]);
            }
        }
    }
    let mesh = MeshInput {
        positions: &positions,
        triangles: &triangles,
        materials: None,
    };
    let squares = cook_trimesh(&mesh, &CookBudgets::default()).unwrap().bytes;
    for (n, (bytes, x, z, turn)) in [
        (&bytes, 0.0, 0.0, 0.2_f32),
        (&bytes, 0.123_456_7, -3.777_77, 0.2),
        (&bytes, -7.3, 11.111_1, 0.0),
        (&bytes, 21.987_654_3, 0.033_3, 1.1),
        (&squares, 0.0, 0.0, 0.0),
        (&squares, 0.000_1, -0.000_1, 0.0),
        (&squares, 0.3, 0.7, 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut object = cube(6, c, 0.0, None);
        object.shape = ColliderShape::Cooked(bytes);
        object.position = wp(corner.x + x, corner.y + 1.3, corner.z + z);
        object.rotation = Quat {
            x: 0.0,
            y: turn.sin(),
            z: 0.0,
            w: turn.cos(),
        };
        let mut rig = Rig::new(&[object], &[], 0);
        rig.want(c, true);
        rig.until(c, CellState::Active);
        assert_eq!(rig.batches(), 4);
        let query = rig.physics().query();
        for i in -400..=400 {
            let along = f64::from(i) * 0.311_7;
            for side in -8..=8 {
                let side = f64::from(side) * 0.000_025;
                for (x, z) in [(along, side), (side, along)] {
                    let from = wp(corner.x + x, corner.y + 21.3, corner.z + z);
                    let ray = Ray::new(from, Vec3::new(0.0, -1.0, 0.0), 50.0);
                    let hit = query.raycast(&ray, &QueryFilter::default());
                    let hit = hit.unwrap_or_else(|| panic!("ground {n}: fell at {x}, {z}"));
                    assert!((hit.distance - 20.0).abs() < 1e-3);
                }
            }
        }
    }
}

/// The cook takes a rotation up to a thousandth off unit length, and physics normalises it: cut
/// ground is where uncut ground would be, and a box the cook lets through loads.
#[test]
fn a_rotation_a_little_off_unit_length_is_as_physics_reads_it() {
    let c = CellId::from_world(wp(150_000.0, 0.0, 150_000.0), 5, &grid());
    let bytes = ground(150.0);
    let (tilt, length) = (0.1_f32, 1.000_9_f32);
    let mut object = cube(6, c, 0.0, None);
    object.shape = ColliderShape::Cooked(&bytes);
    object.rotation = Quat {
        x: 0.0,
        y: 0.0,
        z: tilt.sin() * length,
        w: tilt.cos() * length,
    };
    let mut rig = Rig::new(&[object], &[], 0);
    rig.want(c, true);
    rig.until(c, CellState::Active);
    assert_eq!(rig.batches(), 4);
    for x in [-140.0, -30.0, 30.0, 140.0] {
        let from = object.position.offset(Vec3::new(x, 60.0, 20.0));
        let ray = Ray::new(from, Vec3::new(0.0, -1.0, 0.0), 120.0);
        let hit = rig.physics().query().raycast(&ray, &QueryFilter::default());
        let height = 60.0 - hit.expect("the ground").distance;
        let true_height = x * (2.0 * tilt).tan();
        assert!(
            (height - true_height).abs() < 2e-3,
            "{height} {true_height}"
        );
    }

    // A box about as wide as the margin takes once turned, a hair either way.
    let mut cooked = 0;
    for i in 0..60 {
        let half = 45.2 + i as f32 * 0.002;
        let turn = 0.785_f32 / 2.0;
        let mut object = cube(6, c, 0.0, None);
        object.shape = ColliderShape::Cuboid(Vec3::new(half, 1.0, half));
        object.rotation = Quat {
            x: 0.0,
            y: turn.sin() * 0.999_1,
            z: 0.0,
            w: turn.cos() * 0.999_1,
        };
        if build_static_colliders(&grid(), 2_048.0, WORLD, &[object]).is_err() {
            continue;
        }
        cooked += 1;
        let mut rig = Rig::new(&[object], &[], 0);
        rig.want(c, true);
        rig.until(c, CellState::Active);
    }
    assert!((1..60).contains(&cooked), "{cooked}");
}

#[test]
fn a_world_cooked_for_other_regions_says_so() {
    // 150 m of ground over an edge that only regions of 1,024 m have: not cut for 2,048 m.
    let regions = grid_for(&grid(), 2_048.0).unwrap();
    let c = CellId::from_world(wp(150_000.0, 0.0, 150_000.0), 3, &grid());
    let bytes = ground(75.0);
    let mut object = cube(6, c, 0.0, None);
    object.shape = ColliderShape::Cooked(&bytes);
    let middle = regions.origin(regions.region_of(centre(c))).0;
    object.position.0.x = middle.x;
    object.position.0.z = middle.z;
    object.cell = CellId::from_world(object.position, 3, &grid());
    let c = object.cell;
    let mut rig = Rig::cooked_for(&[object], 2_048.0, 1_024.0);
    rig.want(c, true);
    rig.run(50);
    let failure = rig.streamer.failure(c).expect("it failed");
    assert!(
        failure.contains("regions are 1024 m here") && failure.contains("cooked again"),
        "{failure}"
    );
}

#[test]
fn the_cook_and_physics_agree_on_the_region_size() {
    let default = PhysicsWorldDesc::default().region_size_m;
    assert_eq!(physics_region_size_m(&Values::new()), default);
}
