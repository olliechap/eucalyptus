//! TERR-44 on world partition's fake IO: trees and rocks are in physics exactly while their cell
//! is active, a felled one is out in the tick it is felled, and stays out when its cell or a save
//! loads again.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    BodyDesc, BodyHandle, ColliderDesc, PhysicsMaterialId, PhysicsWorld, PhysicsWorldDesc,
    QueryFilter, Ray, RayHit, RegionGrid, ShapeRef, SimJobs,
};
use euc_terrain::{
    foliage_removals_guid, register_payload_kinds, register_payload_kinds_with_colliders,
    remove_foliage, ConvexHull, FoliageCellData, FoliageColliders, FoliageInstance,
    FoliageInstanceId, FoliageInstances, FoliageKey, FoliageKind, FoliageRemoval, FoliageRemovals,
    FoliageRemoved, FoliageShape, StreamedFoliage, TerrainColliders, TerrainTileKind, FOLIAGE_KIND,
};
use euc_terrain_cook::forest::{forest_dense, BROADLEAF, BUSH, CONIFER, FERN, ROCK};
use euc_terrain_cook::{SourceSet, SourceTile};
use euc_world::{
    payload_kind_hash, Activation, CellDeltas, CellId, CellPayloadKind, CellState, CellStreamer,
    DataLayerId, DataLayerKind, GridDesc, ManifestLayer, PartitionRole, PayloadRecord, ScriptedIo,
    StreamConfig, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const FOLIAGE: u64 = payload_kind_hash(FOLIAGE_KIND);
const BURNT: DataLayerId = DataLayerId(1);
const OAK: u16 = 0;
const SHRUB: u16 = 1;
const BLOCK: u16 = 2;

fn grid() -> GridDesc {
    GridDesc::default()
}

fn cell(dx: u32, dz: u32) -> CellId {
    CellId::new(0, 512 + dx, 512 + dz, 0).unwrap()
}

/// A rock of 20 points: a block with a flat top and every edge cut, its foot in its middle.
fn block() -> FoliageShape {
    let mut vertices = Vec::new();
    // Rings of five, bottom to top.
    let rings = [(-0.3, 0.5), (0.0, 0.8), (0.5, 0.7), (0.8, 0.45)];
    for (y, r) in rings {
        for k in 0..5 {
            let about = std::f32::consts::TAU * k as f32 / 5.0;
            let (s, c) = (euc_math::det::sin(about), euc_math::det::cos(about));
            vertices.push([r * c, y, r * s]);
        }
    }
    let mut triangles = Vec::new();
    for ring in 0..3u16 {
        for k in 0..5u16 {
            let (a, b) = (ring * 5 + k, ring * 5 + (k + 1) % 5);
            triangles.extend([[a, a + 5, b + 5], [a, b + 5, b]]);
        }
    }
    for k in 1..4u16 {
        triangles.push([0, k, k + 1]);
        triangles.push([15, 15 + k + 1, 15 + k]);
    }
    FoliageShape::Hull(Arc::new(ConvexHull {
        vertices,
        triangles,
    }))
}

fn colliders() -> FoliageColliders {
    let trunk = FoliageShape::Trunk {
        radius_m: 0.3,
        height_m: 4.0,
    };
    let material = PhysicsMaterialId::DEFAULT;
    FoliageColliders::new()
        .with_shape(OAK, trunk, material)
        .and_then(|c| c.with_shape(BLOCK, block(), material))
        .unwrap()
}

/// An upright instance at `(x, z)` metres from its cell's middle, its foot 40 m up.
fn at(type_index: u16, x: f32, z: f32) -> FoliageInstance {
    FoliageInstance::new(type_index, [x, 40.0, z], Quat::IDENTITY, 1.0)
}

/// Rows of oaks 6 m apart, shrubs between them, and a few rocks.
fn list(c: CellId) -> FoliageCellData {
    let row = |n: u32| ((n % 10) as f32 * 6.0 - 27.0, (n / 10) as f32 * 6.0 - 27.0);
    let oaks = (0..60).map(row).map(|(x, z)| at(OAK, x, z));
    let shrubs = (0..60).map(row).map(|(x, z)| at(SHRUB, x + 3.0, z));
    let rocks = (60..80).map(row).map(|(x, z)| at(BLOCK, x, z + 6.0));
    FoliageCellData {
        cell: c,
        instances: oaks.chain(shrubs).chain(rocks).collect(),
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
    /// A world of `lists`, the second of a cell in the [`BURNT`] layer, with persistence, physics
    /// on regions of whole cells, and `workers` job threads.
    fn new(lists: &[FoliageCellData], workers: usize) -> Rig {
        let mut rig = Rig::without_physics(lists, Some(colliders()));
        let mut anchor = grid().world_bounds().min;
        anchor.0.y = 0.0;
        let desc = PhysicsWorldDesc {
            regions: Some(RegionGrid::new(anchor, 2_048.0).unwrap()),
            ..PhysicsWorldDesc::default()
        };
        rig.world.insert_resource(PhysicsWorld::new(desc).unwrap());
        rig.world.insert_resource(SimJobs::new(workers));
        rig
    }

    fn without_physics(lists: &[FoliageCellData], solid: Option<FoliageColliders>) -> Rig {
        let mut builder = ManifestBuilder::new(grid());
        builder.add_layer(ManifestLayer {
            id: BURNT,
            kind: DataLayerKind::Mission,
            priority: 0,
            replicated: false,
        });
        let mut io = ScriptedIo::new(3);
        for (n, data) in lists.iter().enumerate() {
            let bytes = data.encode();
            let asset = AssetId(n as u128 + 1);
            let again = lists[..n].iter().any(|before| before.cell == data.cell);
            builder.add_payload(
                data.cell,
                PayloadRecord {
                    kind: FOLIAGE,
                    layer: again.then_some(BURNT),
                    asset,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(asset, 0, bytes);
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(PartitionRole::Server);
        match solid {
            Some(trees) => {
                let colliders = TerrainColliders::new().with_foliage(trees);
                register_payload_kinds_with_colliders(&mut activation, grid(), colliders)
            }
            None => register_payload_kinds(&mut activation, grid()),
        }
        .unwrap();
        activation.enable_persistence().unwrap();
        Rig {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: World::new(WorldDesc::default()),
            tick: 0,
        }
    }

    /// A rig whose cell is active, from what was saved.
    fn active(lists: &[FoliageCellData], saved: Option<CellDeltas>) -> Rig {
        let mut rig = Rig::new(lists, 0);
        if let Some(saved) = saved {
            rig.activation.load_deltas(saved).unwrap();
        }
        rig.to(lists[0].cell, CellState::Active);
        rig
    }

    fn step(&mut self) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        let mut activator = self.activation.with_world(&mut self.world);
        self.streamer
            .update(self.tick, &mut self.io, &mut activator);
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

    fn to(&mut self, c: CellId, state: CellState) {
        assert!((self.streamer).set_wanted(c, state == CellState::Active, None));
        self.until("there", |rig| rig.streamer.state(c) == state);
    }

    fn physics(&self) -> &PhysicsWorld {
        self.world.resource().unwrap()
    }

    fn foliage(&self) -> &StreamedFoliage {
        self.world.resource().unwrap()
    }

    fn instances(&self) -> &FoliageInstances {
        self.world.resource().unwrap()
    }

    fn ray(&self, from: WorldPos, dir: Vec3, length: f32) -> Option<RayHit> {
        let ray = Ray::new(from, dir, length);
        (self.physics().query()).raycast(&ray, &QueryFilter::default())
    }

    /// The tree a ray from above meets at the foot of the instance `tree` of `c`.
    fn above(&self, c: CellId, tree: &FoliageInstance) -> Option<FoliageInstanceId> {
        let hit = self.ray(place(c, tree, 60.0), Vec3::Y * -1.0, 200.0)?;
        self.foliage().instance_of(hit.body, hit.part)
    }

    /// Which of `c`'s instances a ray from above meets.
    fn solid(&self, c: CellId) -> Vec<u32> {
        let list = self.instances().cell(c).to_vec();
        let met = |(index, tree): (u32, &FoliageInstance)| {
            let met = self.above(c, tree)?;
            assert_eq!(met, FoliageInstanceId { cell: c, index });
            Some(index)
        };
        (0..).zip(&list).filter_map(met).collect()
    }

    fn event(&self, c: CellId, index: u32) -> FoliageRemoved {
        let id = FoliageInstanceId { cell: c, index };
        self.instances().removal(id).expect("resident")
    }

    fn fell(&mut self, c: CellId, index: u32) {
        let event = self.event(c, index);
        let done = remove_foliage(&mut self.world, &mut self.activation, event);
        assert_eq!(done.unwrap(), FoliageRemoval::Removed(1));
    }
}

/// `up` metres over the foot of an instance.
fn place(c: CellId, tree: &FoliageInstance, up: f64) -> WorldPos {
    let middle = c.bounds(&grid()).center().0;
    let [x, y, z] = tree.offset.map(f64::from);
    WorldPos(DVec3::new(middle.x + x, y + up, middle.z + z))
}

fn solid_ones() -> Vec<u32> {
    (0..60).chain(120..140).collect()
}

#[test]
fn trees_come_and_go_with_their_cell() {
    let c = cell(0, 0);
    let [on_the_spot, on_jobs] = [0, 2].map(|workers| {
        let mut rig = Rig::new(&[list(c)], workers);
        let empty = rig.physics().state_hash();
        assert!(rig.streamer.set_wanted(c, true, None));
        let mut hits = Vec::new();
        rig.until("active", |rig| {
            let from = place(c, &list(c).instances[7], 60.0);
            let hit = rig.ray(from, Vec3::Y * -1.0, 200.0);
            let is_active = rig.streamer.state(c) == CellState::Active;
            assert_eq!(hit.is_some(), is_active, "in the tick it is");
            hits.extend(hit);
            is_active
        });
        assert_eq!(rig.solid(c), solid_ones());
        assert_eq!(rig.foliage().cells().collect::<Vec<_>>(), [c]);
        assert!(rig.foliage().batch(c).is_some() && rig.foliage().memory_bytes() > 0);
        rig.to(c, CellState::Unloaded);
        assert_eq!(rig.physics().state_hash(), empty);
        assert_eq!(rig.physics().static_batches(), 0);
        assert_eq!(rig.foliage().cells().count(), 0);
        assert_eq!(rig.foliage().refused(), 0);
        hits
    });
    assert_eq!(on_the_spot.len(), 1);
    assert_eq!(on_the_spot, on_jobs);
}

#[test]
fn a_felled_tree_is_out_in_the_same_tick() {
    let c = cell(0, 0);
    let mut rig = Rig::active(&[list(c)], None);
    // Along a row, at the height of a chest.
    let trees = list(c).instances;
    let from = place(c, &at(OAK, -30.0, -27.0), 1.5);
    let along = |rig: &Rig| rig.ray(from, Vec3::X, 100.0).unwrap();
    let hit = along(&rig);
    let id = rig.foliage().instance_of(hit.body, hit.part).unwrap();
    assert_eq!(id.index, 0);
    let event = rig.instances().removal(id).unwrap();
    remove_foliage(&mut rig.world, &mut rig.activation, event).unwrap();
    let hit = along(&rig);
    assert_eq!(
        (rig.foliage().instance_of(hit.body, hit.part).unwrap()).index,
        1
    );
    assert_eq!(rig.solid(c), solid_ones()[1..]);

    // 40 in one tick, and nothing else.
    let felled: Vec<u32> = (1..41).collect();
    for index in &felled {
        rig.fell(c, *index);
    }
    assert_eq!(rig.solid(c), solid_ones()[41..]);
    assert_eq!(rig.foliage().refused(), 0);

    // A crate asleep on a rock falls when the rock goes, and one on another rock does not.
    let crates: [BodyHandle; 2] = [120, 121].map(|rock: usize| {
        let physics = rig.world.resource_mut::<PhysicsWorld>().unwrap();
        let body = BodyDesc::dynamic(place(c, &trees[rock], 1.06));
        let body = physics.create_body(&body).unwrap();
        let shape = ColliderDesc::new(ShapeRef::Box {
            half_extents: Vec3::new(0.2, 0.25, 0.2),
        });
        physics.attach_collider(body, &shape).unwrap();
        body
    });
    let jobs = JobSystem::new(0);
    let settle = |rig: &mut Rig, ticks| {
        let physics = rig.world.resource_mut::<PhysicsWorld>().unwrap();
        (0..ticks).for_each(|_| physics.step(&jobs, 1.0 / 60.0));
        crates.map(|body| {
            let at = physics.body_pose(body).unwrap().0;
            (at.0.y - 41.05, physics.is_sleeping(body) == Some(true))
        })
    };
    for (height, is_asleep) in settle(&mut rig, 300) {
        assert!(height.abs() < 0.02 && is_asleep, "{height}");
    }
    rig.fell(c, 120);
    let [(fell, _), (stayed, _)] = settle(&mut rig, 60);
    assert!(fell < -3.0 && stayed.abs() < 0.02, "{fell} {stayed}");
}

#[test]
fn a_felled_tree_is_out_when_its_cell_loads_again() {
    let c = cell(0, 0);
    for workers in [0, 2] {
        let mut rig = Rig::new(&[list(c)], workers);
        rig.to(c, CellState::Active);
        for index in [3, 59, 121] {
            rig.fell(c, index);
        }
        let left = rig.solid(c);
        assert_eq!(left.len(), 77);
        rig.to(c, CellState::Unloaded);
        assert!(rig.streamer.set_wanted(c, true, None));
        rig.until("active", |rig| {
            let is_active = rig.streamer.state(c) == CellState::Active;
            if is_active {
                assert_eq!(rig.solid(c), left, "in the tick it is");
            }
            is_active
        });
        assert_eq!(rig.foliage().refused(), 0);
    }
}

#[test]
fn a_felled_tree_is_out_when_its_cell_loads_from_a_save() {
    let c = cell(0, 0);
    let mut rig = Rig::active(&[list(c)], None);
    rig.fell(c, 3);
    rig.fell(c, 121);
    let saved = rig.activation.capture_deltas(&rig.world);
    let left: Vec<u32> = solid_ones()
        .into_iter()
        .filter(|i| ![3, 121].contains(i))
        .collect();
    let next = Rig::active(&[list(c)], Some(saved.clone()));
    assert_eq!(next.solid(c), left);
    // A re-cook grows a tree first, so that every number is one more.
    let mut recooked = list(c);
    recooked.instances.insert(0, at(OAK, -50.0, -50.0));
    let next = Rig::active(&[recooked], Some(saved));
    let mut renumbered = vec![0];
    renumbered.extend(left.iter().map(|i| i + 1));
    assert_eq!(next.solid(c), renumbered);
}

#[test]
fn who_joins_late_has_the_same_handles() {
    let c = cell(0, 0);
    let mut there = Rig::active(&[list(c)], None);
    for index in [5, 40, 130] {
        there.fell(c, index);
    }
    let saved = there.activation.capture_deltas(&there.world);
    let late = Rig::active(&[list(c)], Some(saved));
    let mut hits = 0;
    for tree in list(c).instances {
        for turn in 0..4 {
            let about = 0.4 + turn as f32;
            let dir = Vec3::new(euc_math::det::cos(about), 0.0, euc_math::det::sin(about));
            let mut from = place(c, &tree, 0.4);
            from = from.offset(dir * -2.0);
            let [a, b] = [&there, &late].map(|rig| rig.ray(from, dir, 80.0));
            assert_eq!(a, b);
            hits += u32::from(a.is_some());
        }
    }
    assert!(hits >= 200, "{hits}");
    // All of physics is the same, not only what a ray meets.
    let [a, b] = [&there, &late].map(|rig| rig.physics().state_hash());
    assert_eq!(a, b);
}

#[test]
fn a_layers_trees_replace_the_base() {
    let c = cell(0, 0);
    // After the fire only one oak stands, where none did.
    let mut burnt = list(c);
    burnt.instances = vec![at(OAK, 50.0, 50.0)];
    for workers in [0, 2] {
        let mut rig = Rig::new(&[list(c), burnt.clone()], workers);
        rig.to(c, CellState::Active);
        assert_eq!(rig.solid(c), solid_ones());
        rig.streamer.set_layer_loaded(BURNT, true);
        rig.until("burnt", |rig| {
            // The list and the colliders are never of two layers.
            let is_burnt = rig.instances().cell(c).len() == 1;
            let expected = if is_burnt { vec![0] } else { solid_ones() };
            assert_eq!(rig.solid(c), expected);
            assert_eq!(rig.physics().static_batches(), 1);
            is_burnt
        });
        assert!(rig.above(c, &list(c).instances[0]).is_none());
        rig.to(c, CellState::Unloaded);
        assert_eq!(rig.physics().static_batches(), 0);
    }
}

#[test]
fn a_cell_without_a_physics_world_fails() {
    let c = cell(0, 0);
    let mut shrubs = list(c);
    shrubs.instances.retain(|tree| tree.type_index == SHRUB);
    let mut rig = Rig::without_physics(&[list(c)], Some(colliders()));
    assert!(rig.streamer.set_wanted(c, true, None));
    rig.until("refused", |rig| rig.streamer.failure(c).is_some());
    let why = rig.streamer.failure(c).unwrap_or_default();
    assert!(why.contains("PhysicsWorld"), "{why}");
    // One with nothing solid in it needs none, and neither does a game without colliders.
    for (list, solid) in [(shrubs, Some(colliders())), (list(c), None)] {
        let mut rig = Rig::without_physics(&[list], solid);
        rig.to(c, CellState::Active);
        assert!(!rig.instances().is_empty());
        assert!(rig.world.resource::<StreamedFoliage>().is_none());
    }
}

#[test]
fn unloading_while_the_job_waits_leaves_nothing() {
    let c = cell(0, 0);
    let mut rig = Rig::new(&[list(c)], 1);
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
    assert!(rig.streamer.set_wanted(c, true, None));
    rig.until("loading", |rig| {
        rig.streamer.state(c) == CellState::Activating
    });
    (0..5).for_each(|_| rig.step());
    assert_eq!(rig.streamer.state(c), CellState::Activating, "it waits");
    rig.to(c, CellState::Unloaded);
    go.send(()).unwrap();
    (0..20).for_each(|_| rig.step());
    assert_eq!(rig.physics().static_batches(), 0);
    assert!(rig.world.resource::<StreamedFoliage>().is_none());
    rig.to(c, CellState::Active);
    assert_eq!(rig.solid(c), solid_ones());
}

/// Shapes for the forest's solid types, held against its table.
fn forest_colliders() -> FoliageColliders {
    let trunk = |radius_m, height_m| FoliageShape::Trunk { radius_m, height_m };
    let material = PhysicsMaterialId::DEFAULT;
    FoliageColliders::new()
        .with_shape(CONIFER, trunk(0.25, 12.0), material)
        .and_then(|c| c.with_shape(BROADLEAF, trunk(0.35, 9.0), material))
        .and_then(|c| c.with_shape(ROCK, block(), material))
        .unwrap()
}

/// The middle cell of a forest of nine.
fn forest_cell() -> FoliageCellData {
    let forest = forest_dense(3);
    (forest_colliders().check(forest.scatter.types())).unwrap();
    let mut cells = forest.cook_foliage().unwrap().into_iter();
    cells.find(|data| data.cell == cell(1, 1)).unwrap()
}

#[test]
fn the_forest_is_solid() {
    let c = cell(1, 1);
    let middle = forest_cell();
    let mut rig = Rig::new(&[], 0);
    let mut kind = FoliageKind::new().with_colliders(grid(), forest_colliders());
    kind.on_loaded(c, None, &middle.encode(), &mut rig.world)
        .unwrap();
    kind.on_activate(c, &mut rig.world);
    assert_eq!(rig.foliage().refused(), 0);
    let (mut solid, mut soft, mut under) = (0, 0, 0);
    for (index, tree) in (0..).zip(&middle.instances) {
        let met = rig.above(c, tree);
        if [BUSH, FERN].contains(&tree.type_index) {
            soft += 1;
            under += u32::from(met.is_some());
            continue;
        }
        solid += 1;
        assert_eq!(met, Some(FoliageInstanceId { cell: c, index }));
    }
    // A bush can grow against a rock, and then the ray meets the rock.
    assert!(solid > 50 && soft > 3_000, "{solid} {soft}");
    assert!(under * 20 < soft, "{under} of {soft}");
}

/// A forest's cell with 1,500 solid instances in it, 900 trunks and 600 rocks in `sizes` sizes, all
/// north of a clearing, and as many bushes and ferns as the forest's own has.
fn thick(c: CellId, forest: &FoliageCellData, sizes: u32) -> FoliageCellData {
    let place = |n: u32| {
        let (column, row) = (n % 50, n / 50);
        [column as f32 * 2.5 - 61.0, 40.0, row as f32 * 3.4 - 38.0]
    };
    let solid = (0..1_500).map(|n| {
        let kind = if n % 5 < 3 { CONIFER } else { ROCK };
        // Two of every five are rocks. 75 sizes are from 0.4 to 2.0.
        let rock = n / 5 * 2 + n % 5 % 3;
        FoliageInstance {
            scale_code: 85 + (rock % sizes) as u8,
            ..FoliageInstance::new(kind, place(n), Quat::IDENTITY, 1.0)
        }
    });
    let soft = (forest.instances.iter().copied()).filter(|i| [BUSH, FERN].contains(&i.type_index));
    let mut instances: Vec<_> = solid.chain(soft).collect();
    instances.sort_by_key(|i| i.type_index);
    FoliageCellData { cell: c, instances }
}

/// The figures that `reviews/next4-ruling.md` asks for: what trees and rocks cost beside the same
/// cell without colliders. By hand: `cargo test --release -p euc_terrain_cook --test
/// foliage_colliders -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement: run it with --release -- --ignored"]
// It measures wall time.
#[allow(clippy::disallowed_methods)]
fn measure_foliage_colliders() {
    use std::time::Instant;
    let _alone = euc_verify_harness::bench::exclusive();
    let median = |mut all: Vec<f64>| {
        all.sort_by(f64::total_cmp);
        all[all.len() / 2]
    };
    let ms = |from: Instant| from.elapsed().as_secs_f64() * 1e3;
    let c = cell(1, 1);
    let forest = forest_cell();
    for (name, list) in [
        ("forest_dense(3)", forest.clone()),
        ("thick", thick(c, &forest, 16)),
        ("thick, rocks of every size", thick(c, &forest, 75)),
    ] {
        let is_hull = |i: &&FoliageInstance| i.type_index == ROCK;
        let sizes: std::collections::BTreeSet<u8> =
            (list.instances.iter().filter(is_hull).map(|i| i.scale_code)).collect();
        let bytes = list.encode();
        let solid: Vec<u32> = (0..)
            .zip(&list.instances)
            .filter(|(_, i)| ![BUSH, FERN].contains(&i.type_index))
            .map(|(index, _)| index)
            .collect();
        let hundred = solid.iter().step_by((solid.len() / 100).max(1)).take(100);
        let mut keys: Vec<FoliageKey> = hundred
            .map(|i| FoliageKey::of(&list.instances[*i as usize]))
            .collect();
        // One is left to fell by itself.
        let last = keys.pop().unwrap();
        keys.sort();
        println!(
            "{name}: {} instances, {} parts, {} sizes of hull",
            list.instances.len(),
            solid.len(),
            sizes.len()
        );
        // Medians in ms of the load, the activation, and one tree felled after it.
        let mut memory = 0;
        let mut run = |workers: usize, colliders: bool, felled: bool| {
            let mut rig = Rig::new(&[], workers);
            let mut kind = FoliageKind::new();
            if colliders {
                kind = kind.with_colliders(grid(), forest_colliders());
            }
            let world = &mut rig.world;
            let (mut load, mut live, mut one) = (Vec::new(), Vec::new(), Vec::new());
            for _ in 0..41 {
                let from = Instant::now();
                kind.on_loaded(c, None, &bytes, world).unwrap();
                load.push(ms(from));
                while !kind.staged_ready(c, None, world).unwrap() {
                    std::thread::yield_now();
                }
                let entity = world.spawn();
                world.assign_guid(entity, foliage_removals_guid(c)).unwrap();
                let removals = FoliageRemovals {
                    cell_x: c.x(),
                    cell_y: c.y(),
                    keys: if felled { keys.clone() } else { Vec::new() },
                };
                world.insert(entity, removals).unwrap();
                let from = Instant::now();
                kind.on_activate(c, world);
                live.push(ms(from));
                if let Some(foliage) = world.resource::<StreamedFoliage>() {
                    assert_eq!(foliage.refused(), 0);
                    memory = foliage.memory_bytes();
                }
                let event = FoliageRemoved::new(c, last).unwrap();
                let mut activation = Activation::new(PartitionRole::Server);
                let from = Instant::now();
                remove_foliage(world, &mut activation, event).unwrap();
                one.push(ms(from));
                let removed = world.resource::<FoliageInstances>().unwrap().removed_len();
                assert_eq!(removed, if felled { keys.len() + 1 } else { 1 });
                world.despawn(entity).unwrap();
                kind.on_deactivate(c, world);
                kind.on_unloaded(c, world);
            }
            [load, live, one].map(median)
        };
        let (bare, with, spot) = (
            run(2, false, false),
            run(2, true, false),
            run(0, true, false),
        );
        let (bare_felled, felled) = (run(2, false, true), run(2, true, true));
        println!("  the job: {:.3} ms", spot[0] - with[0]);
        println!("  the scan and the copy: {:.4} ms", with[0] - bare[0]);
        println!("  the insert: {:.4} ms", with[1] - bare[1]);
        let [a, b] = [felled[1], bare_felled[1]];
        println!(
            "  a cell that loads with {} felled: {a:.3} ms, {b:.3} without colliders",
            keys.len()
        );
        let [a, b] = [with[2], bare[2]];
        println!("  one felled: {a:.4} ms, {b:.4} without colliders");
        println!("  memory: {} KB", memory / 1024);
    }

    // 25 cells of level ground, a hundred boxes awake in the clearings, trees or none.
    let cells: Vec<CellId> = (0..25).map(|n| cell(n % 5, n / 5)).collect();
    let level = (cells.iter()).map(|c| SourceTile::from_fn(*c, 129, |_, _| 40.0));
    let tiles = SourceSet::new(grid(), level.collect()).unwrap();
    let tiles = tiles.cook_all().unwrap();
    let mut rigs = [false, true].map(|trees| {
        let mut rig = Rig::new(&[], 0);
        let world = &mut rig.world;
        let mut ground = TerrainTileKind::tiles(grid()).with_colliders(TerrainColliders::new());
        let mut kind = FoliageKind::new().with_colliders(grid(), forest_colliders());
        for tile in &tiles {
            let c = tile.cell();
            ground.on_loaded(c, None, &tile.encode(), world).unwrap();
            ground.on_activate(c, world);
            if trees {
                let list = thick(c, &forest, 16).encode();
                kind.on_loaded(c, None, &list, world).unwrap();
                kind.on_activate(c, world);
            }
        }
        let physics = world.resource_mut::<PhysicsWorld>().unwrap();
        for n in 0..100 {
            let x = (n / 25) as f32 * 20.0 - 30.0;
            let body = BodyDesc {
                can_sleep: false,
                ..BodyDesc::dynamic(place(cells[n % 25], &at(OAK, x, -54.0), 0.5))
            };
            let body = physics.create_body(&body).unwrap();
            let shape = ColliderDesc::new(ShapeRef::Box {
                half_extents: Vec3::new(0.5, 0.5, 0.5),
            });
            physics.attach_collider(body, &shape).unwrap();
        }
        rig
    });
    let jobs = JobSystem::new(0);
    let mut times = [Vec::new(), Vec::new()];
    // Turn about, so that whatever else the machine does falls on both.
    for tick in 0..400 {
        for (rig, times) in rigs.iter_mut().zip(&mut times) {
            let physics = rig.world.resource_mut::<PhysicsWorld>().unwrap();
            let from = Instant::now();
            physics.step(&jobs, 1.0 / 60.0);
            if tick >= 100 {
                times.push(ms(from));
            }
        }
    }
    let [without, with] = times.map(median);
    let more = 100.0 * (with / without - 1.0);
    println!("a step of 100 boxes: {without:.3} ms, {with:.3} with 37,500 parts, {more:+.1} %");
}
