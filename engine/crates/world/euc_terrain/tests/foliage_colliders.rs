//! TERR-44: trees and rocks are solid where they are drawn, at their scale and turn, and a hit
//! names the one it met. On the `"foliage"` kind itself.

mod support;

use std::sync::Arc;

use euc_ecs::World;
use euc_kernel::{JobDesc, JobSystem, TaskPriority};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_memory::MemTag;
use euc_physics::{
    move_and_slide, BodyDesc, CharacterShape, ColliderDesc, CollisionLayer, MoveSettings,
    PhysicsMaterialId, PhysicsWorld, PhysicsWorldDesc, QueryFilter, Ray, RayHit, ShapeRef, SimJobs,
};
use euc_physics_format::{encode, ConvexHull, CookedShape, HeightField};
use euc_terrain::{
    CollisionClass, FoliageCellData, FoliageColliders, FoliageInstance, FoliageInstanceId,
    FoliageInstances, FoliageKey, FoliageKind, FoliageShape, FoliageTier, FoliageType,
    HeightfieldTile, StreamedFoliage, TerrainColliders, TerrainError, TerrainTileKind,
};
use euc_world::{CellId, CellPayloadKind, DataLayerId};
use support::{cell, grid, parts, physics, put, world};

const OAK: u16 = 0;
const BUSH: u16 = 1;
const BALL: u16 = 2;
const HULL: u16 = 3;
const DEFAULT: PhysicsMaterialId = PhysicsMaterialId::DEFAULT;
const TRUNK: FoliageShape = FoliageShape::Trunk {
    radius_m: 0.3,
    height_m: 3.0,
};
const ROCK: FoliageShape = FoliageShape::Ball {
    radius_m: 0.7,
    middle_m: 0.4,
};

fn rng(name: &str) -> Rng {
    Rng::stream(7, StreamId::from_name(name))
}

fn colliders() -> FoliageColliders {
    FoliageColliders::new()
        .with_shape(OAK, TRUNK, DEFAULT)
        .and_then(|c| c.with_shape(BALL, ROCK, DEFAULT))
        .and_then(|c| c.with_shape(HULL, FoliageShape::Hull(Arc::new(lump())), DEFAULT))
        .unwrap()
}

fn kind() -> FoliageKind {
    FoliageKind::new().with_colliders(grid(), colliders())
}

/// A block whose six sides are at six distances from its foot, its top smaller than its base.
fn lump() -> ConvexHull {
    let ring = |y: f32, x: [f32; 2], z: [f32; 2]| {
        [
            [x[0], y, z[0]],
            [x[1], y, z[0]],
            [x[1], y, z[1]],
            [x[0], y, z[1]],
        ]
    };
    let mut vertices = ring(-0.2, [-0.5, 0.9], [-0.7, 0.4]).to_vec();
    vertices.extend(ring(1.1, [-0.3, 0.6], [-0.4, 0.3]));
    let mut triangles = vec![[0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6]];
    for (a, b) in [(0u16, 1u16), (1, 2), (2, 3), (3, 0)] {
        triangles.extend([[a, a + 4, b + 4], [a, b + 4, b]]);
    }
    ConvexHull {
        vertices,
        triangles,
    }
}

/// The world position of `offset` in the first cell.
fn at(offset: Vec3) -> WorldPos {
    let middle = cell(0, 0).bounds(&grid()).center().0;
    let [x, y, z] = [offset.x, offset.y, offset.z].map(f64::from);
    WorldPos(DVec3::new(middle.x + x, y, middle.z + z))
}

fn data(mut instances: Vec<FoliageInstance>) -> FoliageCellData {
    instances.sort_by_key(|i| i.type_index);
    FoliageCellData {
        cell: cell(0, 0),
        instances,
    }
}

fn load(kind: &mut FoliageKind, layer: Option<DataLayerId>, list: &FoliageCellData, w: &mut World) {
    kind.on_loaded(list.cell, layer, &list.encode(), w).unwrap();
}

/// Loads a list and makes it live, as a cell of its own does.
fn plant(kind: &mut FoliageKind, w: &mut World, list: &FoliageCellData) {
    load(kind, None, list, w);
    while !kind.staged_ready(list.cell, None, w).unwrap() {
        std::thread::yield_now();
    }
    kind.on_activate(list.cell, w);
}

/// A live cell with these instances, in the order the world numbers them.
fn grown(instances: Vec<FoliageInstance>) -> (World, Vec<FoliageInstance>) {
    let mut w = world(0, PhysicsWorldDesc::default());
    let list = data(instances);
    plant(&mut kind(), &mut w, &list);
    assert_eq!(foliage(&w).refused(), 0);
    (w, list.instances)
}

fn foliage(w: &World) -> &StreamedFoliage {
    w.resource::<StreamedFoliage>().unwrap()
}

fn ray(w: &World, from: Vec3, dir: Vec3) -> Option<RayHit> {
    ray_of(w, from, dir, 6.0)
}

fn ray_of(w: &World, from: Vec3, dir: Vec3, length: f32) -> Option<RayHit> {
    let ray = Ray::new(at(from), dir, length);
    physics(w).query().raycast(&ray, &QueryFilter::default())
}

/// The index of the tree that a hit names.
fn named(w: &World, hit: &RayHit) -> Option<u32> {
    let id = foliage(w).instance_of(hit.body, hit.part)?;
    assert_eq!(id.cell, cell(0, 0));
    Some(id.index)
}

/// A turn about the up axis, then a lean of up to `lean` radians in any direction.
fn turned(rng: &mut Rng, lean: f32) -> Quat {
    let about = std::f32::consts::TAU * rng.f32();
    let side = Vec3::new(euc_math::det::cos(about), 0.0, euc_math::det::sin(about));
    let lean = Quat::from_axis_angle(side, lean * rng.f32());
    lean * Quat::from_axis_angle(Vec3::Y, std::f32::consts::TAU * rng.f32())
}

/// `count` instances on a loose lattice of 8 m, so that none reaches another.
fn lattice(type_index: u16, count: u32, lean: f32, rng: &mut Rng) -> Vec<FoliageInstance> {
    (0..count)
        .map(|n| {
            let mut near = |i: u32| (i as f32 - 7.0) * 8.0 + 2.0 * rng.f32() - 1.0;
            let (x, z) = (near(n % 15), near(n / 15));
            let offset = [x, 40.0 * rng.f32(), z];
            let scale = 0.5 + 1.5 * rng.f32();
            FoliageInstance::new(type_index, offset, turned(rng, lean), scale)
        })
        .collect()
}

#[test]
fn a_trunk_stands_where_it_grows() {
    let mut rng = rng("trunks");
    let (w, trees) = grown(lattice(OAK, 200, 0.5, &mut rng));
    let mut leaning = 0;
    for (index, tree) in trees.iter().enumerate() {
        let (axis, scale) = (tree.rotation().rotate(Vec3::Y), tree.scale());
        let half_way = tree.position() + axis * (1.5 * scale);
        // Level, and at right angles to the trunk, so that it meets it at its radius.
        let across = axis.cross(Vec3::Y);
        let across = if across.length() > 1e-3 {
            leaning += 1;
            across.normalize_or_zero()
        } else {
            Vec3::X
        };
        for dir in [across, across * -1.0] {
            let hit = ray(&w, half_way - dir * 2.0, dir).expect("a trunk");
            let radius = 2.0 - hit.distance;
            assert!(
                (radius - 0.3 * scale).abs() < 1e-3,
                "{index}: {radius} {scale}"
            );
            assert_eq!(named(&w, &hit), Some(index as u32));
        }
    }
    assert!(leaning > 150);
}

#[test]
fn a_trunk_has_its_height() {
    let mut rng = rng("heights");
    let (w, trees) = grown(lattice(OAK, 200, 0.5, &mut rng));
    for tree in &trees {
        let (axis, scale) = (tree.rotation().rotate(Vec3::Y), tree.scale());
        let (foot, top) = (tree.position(), tree.position() + axis * (3.0 * scale));
        let hit = ray(&w, top + axis, axis * -1.0).expect("its top");
        assert!((hit.distance - 1.0).abs() < 1e-3, "{hit:?}");
        // Just above the top there is nothing.
        let side = axis.cross(Vec3::Z).normalize_or_zero();
        assert!(ray(&w, top + axis * 2e-3 - side * 2.0, side).is_none());
        // The round end is under the foot.
        let under = foot - axis * (0.3 * scale + 1.0);
        let hit = ray(&w, under, axis).expect("its foot");
        assert!((hit.distance - 1.0).abs() < 1e-3, "{hit:?}");
    }
}

/// Where a ray meets a ball, by hand.
fn onto_ball(from: Vec3, dir: Vec3, middle: Vec3, radius: f32) -> Option<f32> {
    let to = middle - from;
    let along = to.dot(dir);
    let off = to.dot(to) - along * along;
    (off < radius * radius).then(|| along - (radius * radius - off).sqrt())
}

/// Where a ray meets [`lump`] at `scale` and `turn`, its foot at `foot`: the last of the planes it
/// goes in through, if that is before the first it goes out through.
fn onto_lump(from: Vec3, dir: Vec3, foot: Vec3, turn: Quat, scale: f32) -> Option<f32> {
    let hull = lump();
    let corner = |i: u16| {
        let [x, y, z] = hull.vertices[usize::from(i)];
        foot + turn.rotate(Vec3::new(x, y, z) * scale)
    };
    let (mut enter, mut leave) = (0.0f32, f32::INFINITY);
    for t in &hull.triangles {
        let [a, b, c] = t.map(corner);
        let out = (b - a).cross(c - a).normalize_or_zero();
        let (height, down) = ((from - a).dot(out), -dir.dot(out));
        if down > 0.0 {
            enter = enter.max(height / down);
        } else if height > 0.0 {
            return None;
        } else if down < 0.0 {
            leave = leave.min(height / down);
        }
    }
    (enter < leave).then_some(enter)
}

#[test]
fn a_ball_and_a_hull_have_their_scale() {
    let mut rng = rng("scales");
    let (mut hits, mut misses, mut wrong_way) = (0, 0, 0);
    for (kind, scale) in [0.4, 0.75, 1.0, 1.6, 2.4]
        .into_iter()
        .flat_map(|s| [(BALL, s), (HULL, s)])
    {
        let foot = [10.0 * rng.f32(), 20.0, -30.0 * rng.f32()];
        let rock = FoliageInstance::new(kind, foot, turned(&mut rng, 1.0), scale);
        let (w, _) = grown(vec![rock]);
        let (foot, turn, scale) = (rock.position(), rock.rotation(), rock.scale());
        for _ in 0..100 {
            let mut any = || Vec3::new(rng.f32() - 0.5, rng.f32() - 0.5, rng.f32() - 0.5);
            let from = foot + any().normalize_or_zero() * 5.0;
            let dir = (foot + any() * (1.5 * scale) - from).normalize_or_zero();
            let expected = |turn: Quat| {
                if kind == BALL {
                    let middle = foot + turn.rotate(Vec3::Y) * (0.4 * scale);
                    onto_ball(from, dir, middle, 0.7 * scale)
                } else {
                    onto_lump(from, dir, foot, turn, scale)
                }
            };
            let hit = ray_of(&w, from, dir, 20.0).map(|hit| hit.distance);
            let agrees = |by_hand: Option<f32>| match (hit, by_hand) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-3,
                (None, None) => true,
                _ => false,
            };
            assert!(
                agrees(expected(turn)),
                "{kind} at {scale}: {hit:?} {:?}",
                expected(turn)
            );
            // The same sums with the turn the other way round are not what physics has.
            wrong_way += u32::from(!agrees(expected(turn.inverse())));
            *(if hit.is_some() {
                &mut hits
            } else {
                &mut misses
            }) += 1;
        }
    }
    assert!(hits > 300 && misses > 100, "{hits} {misses}");
    assert!(wrong_way > 300, "{wrong_way}");
}

/// The text of a refusal, which is a foliage collider's.
fn why<T>(result: Result<T, TerrainError>) -> String {
    match result {
        Err(TerrainError::BadFoliageCollider(why)) => why,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("it was taken"),
    }
}

#[test]
fn shapes_that_cannot_be_are_refused() {
    let give = |shape| FoliageColliders::new().with_shape(9, shape, DEFAULT);
    let trunk = |radius_m, height_m| FoliageShape::Trunk { radius_m, height_m };
    let ball = |radius_m, middle_m| FoliageShape::Ball { radius_m, middle_m };
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX, 1e-45] {
        assert!(why(give(trunk(bad, 3.0))).contains("type 9"));
        assert!(why(give(trunk(0.3, bad))).contains("trunk"));
        assert!(why(give(ball(bad, 0.4))).contains("ball"));
    }
    assert!(why(give(trunk(1.0, 1.0))).contains("taller"));
    assert!(why(give(trunk(1.0, 0.9))).contains("taller"));
    for bad in [-0.1, f32::NAN, f32::INFINITY] {
        assert!(why(give(ball(0.4, bad))).contains("middle"));
    }
    give(ball(0.4, 0.0)).unwrap();
    let mut open = lump();
    open.triangles.pop();
    let mut inside_out = lump();
    inside_out.triangles.iter_mut().for_each(|t| t.reverse());
    let mut nan = lump();
    nan.vertices[2][1] = f32::NAN;
    for hull in [open, inside_out, nan] {
        why(give(FoliageShape::Hull(Arc::new(hull))));
    }
    assert!(why(colliders().with_shape(BALL, ROCK, DEFAULT)).contains("already"));

    // A cooked file is a hull or nothing.
    let cooked = |shape| encode(&shape, [0; 16]).unwrap();
    let hull = FoliageShape::hull(&cooked(CookedShape::Convex(lump()))).unwrap();
    give(hull).unwrap();
    let field = CookedShape::HeightField(HeightField {
        rows: 2,
        cols: 2,
        scale: [1.0; 3],
        height_min: 0.0,
        height_step: 1.0,
        heights: vec![0; 4],
        holes: None,
        materials: None,
    });
    assert!(why(FoliageShape::hull(&cooked(field))).contains("hull"));
    why(FoliageShape::hull(b"not a shape"));

    // Against the world's types.
    let types = || {
        let mut types = [("oak", OAK), ("bush", BUSH), ("ball", BALL), ("lump", HULL)]
            .map(|(name, id)| FoliageType::new(id, name, FoliageTier::Persistent, 2.0));
        types[1].collision = CollisionClass::Soft;
        types
    };
    colliders().check(&types()).unwrap();
    let less = FoliageColliders::new()
        .with_shape(OAK, TRUNK, DEFAULT)
        .unwrap();
    assert!(why(less.check(&types())).contains("ball"));
    for collision in [CollisionClass::Soft, CollisionClass::None] {
        let mut soft = types();
        soft[0].collision = collision;
        assert!(why(colliders().check(&soft)).contains("oak"));
    }
    let mut grass = types();
    grass[2].tier = FoliageTier::GroundCover;
    assert!(why(colliders().check(&grass)).contains("ball"));
    assert!(why(colliders().check(&types()[..3])).contains("type 3"));
    let mut huge = types();
    huge[3].scale_range = (1.0, 15.9);
    assert!(why(colliders().check(&huge)).contains("lump"));
}

#[test]
fn a_hull_too_large_at_its_scale_is_left_out_alone() {
    let tall = |x, scale| FoliageInstance::new(HULL, [x, 0.0, 0.0], Quat::IDENTITY, scale);
    let mut w = world(0, PhysicsWorldDesc::default());
    // 1.4 m wide at scale 1, so past 20 m wide at 15.
    let list = data(vec![tall(-20.0, 1.0), tall(0.0, 15.0), tall(30.0, 1.0)]);
    plant(&mut kind(), &mut w, &list);
    assert_eq!(foliage(&w).refused(), 1);
    let down = |x| ray(&w, Vec3::new(x, 5.0, 0.0), Vec3::Y * -1.0);
    assert!(down(0.0).is_none());
    // The one after it still has its own name.
    assert_eq!(named(&w, &down(30.0).unwrap()), Some(2));
}

#[test]
fn a_hit_names_its_tree() {
    let mut rng = rng("names");
    let mut all = lattice(OAK, 225, 0.2, &mut rng);
    // Bushes between, by their number, so that a part and an index differ.
    all.extend(lattice(BUSH, 175, 0.2, &mut rng));
    for (n, tree) in lattice(BALL, 100, 0.2, &mut rng).into_iter().enumerate() {
        let mut rock = tree;
        // In the gaps of the trunks' lattice.
        rock.offset[0] = ((n % 14) as f32 - 6.5) * 8.0;
        rock.offset[2] = ((n / 14) as f32 - 6.5) * 8.0;
        all.push(rock);
    }
    let (mut w, trees) = grown(all);
    assert_eq!(trees.len(), 500);
    let mut tiles = TerrainTileKind::tiles(grid()).with_colliders(TerrainColliders::new());
    let level = HeightfieldTile::new(parts(cell(0, 0), 129, 0, -10, |_, _| 0)).unwrap();
    put(&mut tiles, &mut w, &level);
    let loose = {
        let physics = w.resource_mut::<PhysicsWorld>().unwrap();
        let body = BodyDesc::dynamic(at(Vec3::new(0.0, 60.0, 0.0)));
        let body = physics.create_body(&body).unwrap();
        let ball = ColliderDesc::new(ShapeRef::sphere(0.5));
        physics.attach_collider(body, &ball).unwrap();
        body
    };
    let query = physics(&w).query();
    let any = QueryFilter::default();
    let mut found = Vec::new();
    let mut solid = 0;
    for (index, tree) in trees.iter().enumerate() {
        let id = FoliageInstanceId {
            cell: cell(0, 0),
            index: index as u32,
        };
        // Its own middle, or just inside a trunk's top.
        let axis = tree.rotation().rotate(Vec3::Y);
        let up = if tree.type_index == OAK { 2.8 } else { 0.4 };
        let middle = tree.position() + axis * (up * tree.scale());
        let above = middle + axis * 3.0;
        let ball = ShapeRef::sphere(0.05);
        query.overlap(&ball, at(middle), Quat::IDENTITY, &any, &mut found);
        if tree.type_index == BUSH {
            continue;
        }
        solid += 1;
        let hit = ray(&w, above, axis * -1.0).unwrap();
        assert_eq!(foliage(&w).instance_of(hit.body, hit.part), Some(id));
        let hit = query.sweep_ball(0.05, at(above), axis * -1.0, 6.0, &any);
        let hit = hit.unwrap();
        assert_eq!(foliage(&w).instance_of(hit.body, hit.part), Some(id));
        assert_eq!(found.len(), 1);
        let hit = found[0];
        assert_eq!(foliage(&w).instance_of(hit.body, hit.part), Some(id));
    }
    assert_eq!(solid, 325);
    // The ground, and something loose, are no tree.
    let from = Vec3::new(4.0, -5.0, 62.0);
    let ground = ray(&w, from, Vec3::Y * -1.0).expect("the ground");
    assert_eq!(foliage(&w).instance_of(ground.body, ground.part), None);
    let hit = ray(&w, Vec3::new(0.0, 63.0, 0.0), Vec3::Y * -1.0).unwrap();
    assert_eq!(hit.body, loose);
    assert_eq!(foliage(&w).instance_of(hit.body, hit.part), None);
    assert_eq!(foliage(&w).instance_of(loose, 0), None);
}

#[test]
fn hits_have_the_material_the_layer_and_the_tag() {
    let mut kind = FoliageKind::new().with_colliders(
        grid(),
        FoliageColliders::new()
            .on_layer(CollisionLayer::new(3).unwrap())
            .with_user_tag(77)
            .with_shape(OAK, TRUNK, PhysicsMaterialId(4))
            .unwrap(),
    );
    let mut w = world(0, PhysicsWorldDesc::default());
    let oak = FoliageInstance::new(OAK, [0.0; 3], Quat::IDENTITY, 1.0);
    plant(&mut kind, &mut w, &data(vec![oak]));
    let hit = ray(&w, Vec3::new(0.0, 5.0, 0.0), Vec3::Y * -1.0).unwrap();
    assert_eq!((hit.material, hit.user_tag), (PhysicsMaterialId(4), 77));
    let info = physics(&w).query();
    let mut on_three = QueryFilter::default();
    on_three.layers = euc_physics::LayerMask::NONE.with(CollisionLayer::new(3).unwrap());
    let down = Ray::new(at(Vec3::new(0.0, 5.0, 0.0)), Vec3::Y * -1.0, 6.0);
    assert!(info.raycast(&down, &on_three).is_some());
    on_three.layers = euc_physics::LayerMask::NONE.with(CollisionLayer::DEFAULT);
    assert!(info.raycast(&down, &on_three).is_none());
}

#[test]
fn a_walker_and_a_car_stop_at_a_tree() {
    for solid in [true, false] {
        let oak = FoliageInstance::new(OAK, [0.0; 3], Quat::IDENTITY, 1.0);
        let mut w = world(0, PhysicsWorldDesc::default());
        let mut kind = if solid { kind() } else { FoliageKind::new() };
        plant(&mut kind, &mut w, &data(vec![oak]));

        // A walker, in the air so that only the trunk is in the way.
        let shape = CharacterShape::default();
        let walk = |z: f32, ticks: u32| {
            let query = physics(&w).query();
            let mut p = at(Vec3::new(-3.0, 0.5, z));
            for _ in 0..ticks {
                let step = Vec3::new(0.05, 0.0, 0.0);
                let settings = MoveSettings::default();
                let moved =
                    move_and_slide(&query, &shape, p, step, &settings, &QueryFilter::default());
                p = moved.position;
                let (x, z) = (p.0.x - at(Vec3::ZERO).0.x, p.0.z - at(Vec3::ZERO).0.z);
                let gap = x.hypot(z) - 0.3 - f64::from(shape.radius);
                assert!(!solid || gap > -1e-3, "{gap} at {x}, {z}");
            }
            p.0.x - at(Vec3::ZERO).0.x
        };
        assert_eq!(walk(0.0, 60) < -0.5, solid, "straight on");
        assert!(walk(0.3, 180) > 1.0, "off the middle it slides past");

        // A box as heavy as a car, at 20 m/s and at the height of its middle.
        let physics = w.resource_mut::<PhysicsWorld>().unwrap();
        let car = BodyDesc {
            linear_velocity: Vec3::new(20.0, 0.0, 0.0),
            gravity_scale: 0.0,
            ..BodyDesc::dynamic(at(Vec3::new(-8.0, 1.5, 0.0)))
        };
        let car = physics.create_body(&car).unwrap();
        let chassis = ColliderDesc::new(ShapeRef::Box {
            half_extents: Vec3::new(2.0, 0.6, 0.9),
        });
        physics.attach_collider(car, &chassis).unwrap();
        let jobs = JobSystem::new(0);
        let mut furthest = f64::NEG_INFINITY;
        for _ in 0..60 {
            physics.step(&jobs, 1.0 / 60.0);
            let front = physics.body_pose(car).unwrap().0 .0.x + 2.0 - at(Vec3::ZERO).0.x;
            furthest = furthest.max(front);
        }
        if solid {
            assert!((-0.4..0.0).contains(&furthest), "{furthest}");
        } else {
            assert!(furthest > 10.0, "{furthest}");
        }
    }
}

/// Keeps a pool's workers busy until the sender is dropped.
fn hold(w: &World) -> Vec<std::sync::mpsc::Sender<()>> {
    let jobs = &w.resource::<SimJobs>().unwrap().0;
    (0..jobs.worker_count())
        .map(|_| {
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let (started, up) = std::sync::mpsc::channel::<()>();
            let desc = JobDesc {
                name: "test.hold",
                priority: TaskPriority::High,
                tag: MemTag::Untagged,
            };
            let _ = jobs.spawn(desc, move || {
                started.send(()).unwrap();
                let _ = wait.recv();
            });
            up.recv().unwrap();
            go
        })
        .collect()
}

#[test]
fn a_layers_list_and_its_colliders_go_live_together() {
    const A: DataLayerId = DataLayerId(1);
    const B: DataLayerId = DataLayerId(2);
    let c: CellId = cell(0, 0);
    let oak = |x: f32| {
        data(vec![FoliageInstance::new(
            OAK,
            [x, 0.0, 0.0],
            Quat::IDENTITY,
            1.0,
        )])
    };
    let mut w = world(2, PhysicsWorldDesc::default());
    let mut kind = kind();
    plant(&mut kind, &mut w, &oak(0.0));
    // Where the one tree is, for the list and for physics alike.
    let stands = |w: &World| {
        let list = w.resource::<FoliageInstances>().unwrap().cell(c);
        assert_eq!(list.len(), 1);
        let x = list[0].offset[0];
        let hit = |x| ray(w, Vec3::new(x, 5.0, 0.0), Vec3::Y * -1.0).is_some();
        assert_eq!(
            [0.0, 10.0, 20.0].map(hit),
            [0.0, 10.0, 20.0].map(|at| at == x)
        );
        assert_eq!(physics(w).static_batches(), 1);
        x
    };
    assert_eq!(stands(&w), 0.0);

    // One given up while its job waits leaves the base's.
    let go = hold(&w);
    load(&mut kind, Some(A), &oak(10.0), &mut w);
    assert!(!kind.staged_ready(c, Some(A), &mut w).unwrap());
    kind.on_layer_unloaded(c, A, &mut w);
    assert_eq!(kind.staged(), 0);
    drop(go);
    kind.on_layer_activate(c, A, &mut w);
    assert_eq!(stands(&w), 0.0);

    // B's is ready when A's is loaded over it: B's activation does not take A's.
    let until = |kind: &mut FoliageKind, layer, w: &mut World| {
        while !kind.staged_ready(c, Some(layer), w).unwrap() {
            std::thread::yield_now();
        }
    };
    load(&mut kind, Some(B), &oak(10.0), &mut w);
    until(&mut kind, B, &mut w);
    let go = hold(&w);
    load(&mut kind, Some(A), &oak(20.0), &mut w);
    assert!(kind.staged_ready(c, Some(B), &mut w).unwrap());
    kind.on_layer_activate(c, B, &mut w);
    assert_eq!(stands(&w), 0.0);
    drop(go);
    until(&mut kind, A, &mut w);
    kind.on_layer_activate(c, A, &mut w);
    assert_eq!(stands(&w), 20.0);

    // One with nothing solid takes the base's colliders away with its list.
    let bush = data(vec![FoliageInstance::new(
        BUSH,
        [0.0; 3],
        Quat::IDENTITY,
        1.0,
    )]);
    load(&mut kind, Some(B), &bush, &mut w);
    until(&mut kind, B, &mut w);
    kind.on_layer_activate(c, B, &mut w);
    assert_eq!(physics(&w).static_batches(), 0);
    assert_eq!(foliage(&w).cells().count(), 0);
    kind.on_deactivate(c, &mut w);
    kind.on_unloaded(c, &mut w);
    assert_eq!((foliage(&w).memory_bytes(), foliage(&w).refused()), (0, 0));
}

#[test]
fn a_list_put_in_by_a_tool_does_not_fell_the_old_ones_trees() {
    use euc_terrain::{apply_foliage_removals, foliage_removals_guid, FoliageRemovals};
    let c = cell(0, 0);
    let oak = |x: f32| FoliageInstance::new(OAK, [x, 0.0, 0.0], Quat::IDENTITY, 1.0);
    let (mut w, _) = grown(vec![oak(0.0), oak(10.0)]);
    // The new list has one more tree first, so number 1 is now the old number 0.
    let list = data(vec![oak(-10.0), oak(0.0), oak(10.0)]);
    let key = FoliageKey::of(&list.instances[1]);
    let instances = w.resource_mut::<FoliageInstances>().unwrap();
    instances.insert(list);
    w.register_reflect::<FoliageRemovals>();
    let entity = w.spawn();
    w.assign_guid(entity, foliage_removals_guid(c)).unwrap();
    let removals = FoliageRemovals {
        cell_x: c.x(),
        cell_y: c.y(),
        keys: vec![key],
    };
    w.insert(entity, removals).unwrap();
    assert_eq!(apply_foliage_removals(&mut w, c), 1);
    // The batch is still the old list's, all of it, and the count says so.
    for x in [0.0, 10.0] {
        assert!(ray(&w, Vec3::new(x, 5.0, 0.0), Vec3::Y * -1.0).is_some());
    }
    assert_eq!(foliage(&w).refused(), 1);
    // Again there is nothing to take out, and so nothing that did not come out.
    assert_eq!(apply_foliage_removals(&mut w, c), 0);
    assert_eq!(foliage(&w).refused(), 1);
}
