//! TERR-03 on world partition's fake IO: the ground is in physics exactly while its cell is
//! active, on a server as on a client, with workers and without.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, PhysicsWorldDesc, QueryFilter, Ray, RayHit, RegionGrid, SimJobs};
use euc_terrain::{
    register_payload_kinds, register_payload_kinds_with_colliders, StreamedGround, Terrain,
    TerrainColliders, TERRAIN_HLOD_KIND, TERRAIN_KIND,
};
use euc_terrain_cook::{SourceSet, SourceTile};
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, DataLayerId, DataLayerKind,
    GridDesc, ManifestLayer, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const TERRAIN: u64 = payload_kind_hash(TERRAIN_KIND);
const FAR: u64 = payload_kind_hash(TERRAIN_HLOD_KIND);
const FLOOD: DataLayerId = DataLayerId(1);

fn grid() -> GridDesc {
    GridDesc::default()
}

/// Leaf cells from the middle of the default world: the world's origin is cell (512, 512)'s
/// corner.
fn cell(dx: u32, dz: u32) -> CellId {
    CellId::new(0, 512 + dx, 512 + dz, 0).unwrap()
}

fn ground(x: f64, z: f64) -> f32 {
    (15.0 * ((x * 0.01).sin() + (z * 0.013).cos()) + 40.0) as f32
}

/// Four tiles of hills, `up` metres higher.
fn sources(up: f32) -> SourceSet {
    let tile = |dx: u32, dz: u32| {
        SourceTile::from_fn(cell(dx, dz), 129, |i, j| {
            let (x, z) = (dx as usize * 128 + i, dz as usize * 128 + j);
            ground(x as f64, z as f64) + up
        })
    };
    let tiles = vec![tile(0, 0), tile(1, 0), tile(0, 1), tile(1, 1)];
    SourceSet::new(grid(), tiles).unwrap()
}

type Payload = (CellId, u64, Option<DataLayerId>, Vec<u8>);

/// The four tiles and the far one over them.
fn payloads() -> Vec<Payload> {
    let set = sources(0.0);
    let tiles = set.cook_all().unwrap();
    let far = set.cook_far(1).unwrap();
    let tiles = tiles.iter().map(|t| (t.cell(), TERRAIN, None, t.encode()));
    let far = far.iter().map(|t| (t.cell(), FAR, None, t.encode()));
    tiles.chain(far).collect()
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[Payload], role: PartitionRole, colliders: bool) -> Rig {
        let mut builder = ManifestBuilder::new(grid());
        builder.add_layer(ManifestLayer {
            id: FLOOD,
            kind: DataLayerKind::Mission,
            priority: 0,
            replicated: false,
        });
        let mut io = ScriptedIo::new(3);
        for (n, (c, kind, layer, bytes)) in payloads.iter().enumerate() {
            let asset = AssetId(n as u128 + 1);
            builder.add_payload(
                *c,
                PayloadRecord {
                    kind: *kind,
                    layer: *layer,
                    asset,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(asset, 0, bytes.clone());
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(role);
        if colliders {
            let colliders = TerrainColliders::new();
            register_payload_kinds_with_colliders(&mut activation, grid(), colliders).unwrap();
        } else {
            register_payload_kinds(&mut activation, grid()).unwrap();
        }
        Rig {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: World::new(WorldDesc::default()),
            tick: 0,
        }
    }

    /// Gives the world physics, on regions of whole cells, and `workers` job threads.
    fn with_physics(mut self, workers: usize) -> Rig {
        let mut anchor = grid().world_bounds().min;
        anchor.0.y = 0.0;
        let desc = PhysicsWorldDesc {
            regions: Some(RegionGrid::new(anchor, 2_048.0).unwrap()),
            ..PhysicsWorldDesc::default()
        };
        self.world.insert_resource(PhysicsWorld::new(desc).unwrap());
        self.world.insert_resource(SimJobs::new(workers));
        self
    }

    fn step(&mut self) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        let mut activator = self.activation.with_world(&mut self.world);
        self.streamer
            .update(self.tick, &mut self.io, &mut activator);
    }

    fn want(&mut self, c: CellId, wanted: bool) {
        assert!(self.streamer.set_wanted(c, wanted, None));
    }

    /// Steps until `done`, looking at the rig after every step.
    fn until(&mut self, what: &str, mut done: impl FnMut(&Rig) -> bool) {
        for _ in 0..2_000 {
            self.step();
            if done(self) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("never {what}");
    }

    fn physics(&self) -> &PhysicsWorld {
        self.world.resource::<PhysicsWorld>().unwrap()
    }

    /// What a ray straight down onto the ground at `(x, z)` hits.
    fn hit(&self, x: f64, z: f64) -> Option<RayHit> {
        let from = WorldPos(DVec3::new(x, 200.0, z));
        let ray = Ray::new(from, Vec3::new(0.0, -1.0, 0.0), 500.0);
        self.physics()
            .query()
            .raycast(&ray, &QueryFilter::default())
    }

    /// That the hit is on the ground the terrain samples.
    fn stands(&self, x: f64, z: f64) -> RayHit {
        let hit = self.hit(x, z).expect("ground");
        let terrain = self.world.resource::<Terrain>().unwrap();
        let height = terrain.sample(WorldPos(DVec3::new(x, 0.0, z))).height_m;
        assert!((hit.position.0.y - height).abs() < 1e-3, "{hit:?} {height}");
        hit
    }
}

#[test]
fn the_ground_comes_and_goes_with_its_cell() {
    let [on_the_spot, on_jobs] = [0, 2].map(|workers| {
        let mut rig = Rig::new(&payloads(), PartitionRole::Client, true).with_physics(workers);
        let empty = rig.physics().state_hash();
        let mut hits = Vec::new();
        for (dx, dz) in [(0, 0), (1, 1)] {
            let c = cell(dx, dz);
            let (x, z) = (f64::from(dx) * 128.0 + 30.2, f64::from(dz) * 128.0 + 41.7);
            assert!(rig.hit(x, z).is_none());
            rig.want(c, true);
            rig.until("active", |rig| {
                let is_active = rig.streamer.state(c) == CellState::Active;
                assert_eq!(rig.hit(x, z).is_some(), is_active, "in the tick it is");
                is_active
            });
            hits.push(rig.stands(x, z));
            let ground = rig.world.resource::<StreamedGround>().unwrap();
            assert_eq!(ground.cells().collect::<Vec<_>>(), [c]);
            assert!(ground.batch(c).is_some() && ground.memory_bytes() > 0);
            rig.want(c, false);
            rig.until("gone", |rig| rig.streamer.state(c) == CellState::Unloaded);
            assert!(rig.hit(x, z).is_none());
            assert_eq!(rig.physics().state_hash(), empty);
        }
        let ground = rig.world.resource::<StreamedGround>().unwrap();
        assert_eq!((ground.cells().count(), ground.refused()), (0, 0));
        assert_eq!(ground.memory_bytes(), 0);
        hits
    });
    assert_eq!(on_the_spot, on_jobs);
}

#[test]
fn a_server_has_the_ground_and_far_tiles_have_none() {
    let far = CellId::new(1, 256, 256, 0).unwrap();
    for (role, far_tiles) in [(PartitionRole::Server, 0), (PartitionRole::Client, 1)] {
        let mut rig = Rig::new(&payloads(), role, true).with_physics(0);
        rig.want(far, true);
        rig.until("active", |rig| rig.streamer.state(far) == CellState::Active);
        let terrain = rig.world.resource::<Terrain>();
        let count = terrain.map_or(0, |t| t.far_cells().count());
        assert_eq!(count, far_tiles);
        assert_eq!(rig.physics().static_batches(), 0);
        let c = cell(0, 0);
        rig.want(c, true);
        rig.until("active", |rig| rig.streamer.state(c) == CellState::Active);
        rig.stands(64.3, 64.9);
        assert_eq!(rig.physics().static_batches(), 1);
    }
}

#[test]
fn a_cell_without_a_physics_world_fails() {
    let c = cell(0, 0);
    let mut rig = Rig::new(&payloads(), PartitionRole::Server, true);
    rig.want(c, true);
    rig.until("refused", |rig| rig.streamer.failure(c).is_some());
    let why = rig.streamer.failure(c).unwrap_or_default();
    assert!(why.contains("PhysicsWorld"), "{why}");
    // Without colliders the feature changes nothing.
    let mut rig = Rig::new(&payloads(), PartitionRole::Server, false);
    rig.want(c, true);
    rig.until("active", |rig| rig.streamer.state(c) == CellState::Active);
    assert!(rig.world.resource::<StreamedGround>().is_none());
}

#[test]
fn a_layers_tile_replaces_the_base_tiles_collider() {
    let c = cell(0, 0);
    let higher = sources(3.0).cook(c).unwrap();
    let mut all = payloads();
    all.push((c, TERRAIN, Some(FLOOD), higher.encode()));
    for workers in [0, 2] {
        let mut rig = Rig::new(&all, PartitionRole::Client, true).with_physics(workers);
        rig.want(c, true);
        rig.until("active", |rig| rig.streamer.state(c) == CellState::Active);
        let before = rig.stands(50.0, 50.0).position.0.y;
        rig.streamer.set_layer_loaded(FLOOD, true);
        rig.until("higher", |rig| {
            rig.stands(50.0, 50.0).position.0.y > before + 2.9
        });
        assert_eq!(rig.physics().static_batches(), 1);
        rig.want(c, false);
        rig.until("gone", |rig| rig.streamer.state(c) == CellState::Unloaded);
        assert_eq!(rig.physics().static_batches(), 0);
    }
}

#[test]
fn unloading_while_the_job_waits_leaves_nothing() {
    let c = cell(0, 0);
    let mut rig = Rig::new(&payloads(), PartitionRole::Client, true).with_physics(1);
    let jobs = rig.world.resource::<SimJobs>().unwrap().0.clone();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let (started, up) = std::sync::mpsc::channel::<()>();
    let desc = euc_kernel::JobDesc {
        name: "test.hold",
        priority: euc_kernel::TaskPriority::High,
        tag: euc_memory::MemTag::Untagged,
    };
    let _ = jobs.spawn(desc, move || {
        started.send(()).unwrap();
        let _ = wait.recv();
    });
    up.recv().unwrap();
    rig.want(c, true);
    rig.until("loading", |rig| {
        rig.streamer.state(c) == CellState::Activating
    });
    (0..5).for_each(|_| rig.step());
    assert_eq!(rig.streamer.state(c), CellState::Activating, "it waits");
    rig.want(c, false);
    rig.until("gone", |rig| rig.streamer.state(c) == CellState::Unloaded);
    go.send(()).unwrap();
    (0..20).for_each(|_| rig.step());
    assert_eq!(rig.physics().static_batches(), 0);
    assert!(rig.world.resource::<StreamedGround>().is_none());
    // It loads as usual the next time.
    rig.want(c, true);
    rig.until("active", |rig| rig.streamer.state(c) == CellState::Active);
    rig.stands(64.0, 64.0);
}
