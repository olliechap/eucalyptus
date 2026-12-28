//! PHYS-13a: statics swapped for compounds, chunks let go, and bodies made, removed, frozen and
//! unfrozen together, in a world without regions and over the edge of a region grid.

use std::collections::BTreeSet;

use euc_ecs::Entity;
use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Rng, StreamId, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_format::{encode, ConvexHull, CookedShape, HeightField};

const DT: f64 = 1.0 / 60.0;
/// Where two regions of a 2,048 m grid meet on x, 150 km out.
const EDGE: f64 = 73.0 * 2048.0;

/// `x` metres past the region edge.
fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(EDGE + x, y, EDGE + 1000.0 + z))
}

fn grid() -> RegionGrid {
    RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap()
}

/// The same place without a grid, and with one whose edge runs through it.
fn worlds() -> [PhysicsWorld; 2] {
    let desc = PhysicsWorldDesc {
        deterministic: true,
        origin: at(0.0, 0.0, 0.0),
        rewind_ticks: 16,
        ..PhysicsWorldDesc::default()
    };
    let on_grid = PhysicsWorldDesc {
        origin: WorldPos::ORIGIN,
        regions: Some(grid()),
        ..desc.clone()
    };
    [desc, on_grid].map(|d| PhysicsWorld::new(d).unwrap())
}

fn block(x: f32, y: f32, z: f32) -> ShapeRef {
    ShapeRef::cuboid(Vec3::new(x, y, z))
}

fn moved(x: f32, y: f32, z: f32) -> Transform {
    Transform {
        translation: Vec3::new(x, y, z),
        ..Transform::IDENTITY
    }
}

fn floor(w: &mut PhysicsWorld) -> BodyHandle {
    let b = w.create_body(&BodyDesc::fixed(at(0.0, -0.5, 0.0))).unwrap();
    w.attach_collider(b, &ColliderDesc::new(block(40.0, 0.5, 40.0)))
        .unwrap();
    b
}

fn ball(w: &mut PhysicsWorld, p: WorldPos) -> BodyHandle {
    let b = w.create_body(&BodyDesc::dynamic(p)).unwrap();
    w.attach_collider(b, &ColliderDesc::new(ShapeRef::Sphere { radius: 0.2 }))
        .unwrap();
    b
}

fn run(w: &mut PhysicsWorld, jobs: &JobSystem, ticks: u32) {
    for _ in 0..ticks {
        w.step(jobs, DT);
    }
}

fn batch(w: &PhysicsWorld, origin: WorldPos, parts: Vec<StaticBatchPart>) -> PreparedStaticBatch {
    let data = StaticBatchData {
        origin: [origin.0.x, origin.0.y, origin.0.z],
        shapes: Vec::new(),
        parts,
    };
    match w.region_grid() {
        Some(g) => PreparedStaticBatch::prepare(&data, Some(g)).unwrap(),
        None => PreparedStaticBatch::prepare_at(&data, w.origin()).unwrap(),
    }
}

/// Each world twice: for a batch as it is, and for one marked destructible (PHYS-56).
fn worlds_twice() -> impl Iterator<Item = (PhysicsWorld, bool)> {
    [false, true]
        .into_iter()
        .flat_map(|marked| worlds().into_iter().map(move |w| (w, marked)))
}

fn part(half: [f32; 3], translation: [f32; 3], material: u16) -> StaticBatchPart {
    StaticBatchPart {
        shape: PartShape::Cuboid(half),
        translation,
        rotation: [0.0, 0.0, 0.0, 1.0],
        material,
        layer: 0,
        user_tag: 7,
    }
}

/// A 4 m by 2 m by 0.4 m wall in `n` by 4 blocks, from the wall's middle, tagged in order.
fn bricks(n: u32) -> Vec<ColliderDesc> {
    let w = 4.0 / n as f32;
    (0..4 * n)
        .map(|i| ColliderDesc {
            local: moved(
                (i % n) as f32 * w + w / 2.0 - 2.0,
                (i / n) as f32 * 0.5 - 0.75,
                0.0,
            ),
            user_tag: 100 + i,
            hit_relevant: true,
            ..ColliderDesc::new(block(w / 2.0, 0.25, 0.2))
        })
        .collect()
}

fn down(x: f64, z: f64) -> Ray {
    Ray::new(at(x, 8.0, z), Vec3::new(0.0, -1.0, 0.0), 20.0)
}

/// Every collider a query of the whole place finds.
fn seen(w: &PhysicsWorld) -> BTreeSet<ColliderHandle> {
    let mut out = Vec::new();
    let q = w.query();
    q.overlap(
        &block(200.0, 200.0, 200.0),
        at(0.0, 0.0, 0.0),
        Quat::IDENTITY,
        &QueryFilter::default(),
        &mut out,
    );
    let names: BTreeSet<ColliderHandle> = out.iter().map(|h| h.collider).collect();
    assert_eq!(names.len(), out.len(), "a collider is found twice");
    names
}

/// Every loose collider there is.
fn loose(w: &PhysicsWorld) -> BTreeSet<ColliderHandle> {
    let all = w.bodies();
    all.into_iter().flat_map(|b| w.colliders_of(b)).collect()
}

#[test]
fn a_part_of_a_batch_becomes_a_compound() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        floor(&mut w);
        // Three walls side by side along x, the middle one over the edge.
        let wall = |x: f32| part([2.0, 1.0, 0.2], [x, 1.0, 0.0], 0);
        let cell = batch(
            &w,
            at(0.0, 0.0, 0.0),
            vec![wall(-5.0), wall(0.5), wall(6.0)],
        );
        w.insert_static_batch(&cell).unwrap();
        let whole = cell.part_collider(1);
        let sleeper = ball(&mut w, at(0.5, 2.21, 0.0));
        run(&mut w, &jobs, 60);
        w.take_geometry_changes();
        let bodies = w.bodies().len();

        let chunks = w.replace_static_with_compound(whole, &bricks(8)).unwrap();
        assert_eq!(chunks.len(), 32);
        assert_eq!(w.bodies().len(), bodies + 1);
        let compound = w.collider_body(chunks[0]).unwrap();
        assert_eq!(w.body_kind(compound), Some(BodyKind::Static));
        let changes = w.take_geometry_changes();
        assert!(!changes.is_empty() && changes.iter().all(|c| c.min.0.x > at(-2.0, 0., 0.).0.x));

        let q = w.query();
        let filter = QueryFilter::default();
        let hit = |x: f64, y: f64| {
            let ray = Ray::new(at(x, y, -5.0), Vec3::new(0.0, 0.0, 1.0), 10.0);
            q.raycast(&ray, &filter).unwrap()
        };
        // Each chunk answers where it is, by its own handle and tag.
        for (i, chunk) in chunks.iter().enumerate() {
            let h = hit(
                0.5 - 2.0 + 0.25 + 0.5 * (i % 8) as f64,
                0.25 + 0.5 * (i / 8) as f64,
            );
            assert_eq!(
                (h.collider, h.user_tag, h.part),
                (*chunk, 100 + i as u32, NO_PART)
            );
            assert!((h.distance - 4.8).abs() < 1e-3);
        }
        // The rest of the batch is as it was.
        assert_eq!(hit(-5.0, 1.0).collider, cell.part_collider(0));
        assert_eq!(hit(6.0, 1.0).part, 2);
        assert!(!seen(&w).contains(&whole));
        // The ball lies on the chunks as it did on the wall.
        run(&mut w, &jobs, 60);
        let y = w.body_pose(sleeper).unwrap().0 .0.y;
        assert!((y - 2.2).abs() < 0.01, "the ball is at {y}");
        // Swapped twice is refused; the batch comes and goes as before.
        assert!(matches!(
            w.replace_static_with_compound(whole, &bricks(8)),
            Err(PhysicsError::StaleHandle(_))
        ));
    }
}

#[test]
fn the_backend_loses_exactly_the_parts_taken() {
    let jobs = JobSystem::new(0);
    for (mut w, marked) in worlds_twice() {
        // 300 posts of two materials, so each backend compound is cut in pieces; the grid's
        // edge runs through them, and a ball is to land on each.
        let post = |i: u32| {
            let (x, z) = ((i % 20) as f32 - 9.5, (i / 20) as f32 - 7.0);
            part([0.3, 0.5, 0.3], [x, 2.0, z], (i % 2) as u16)
        };
        let mut cell = batch(&w, at(0.0, 0.0, 0.0), (0..300).map(post).collect());
        if marked {
            cell = cell.destructible();
        } else {
            cell.prepare_part_removal();
        }
        let id = w.insert_static_batch(&cell).unwrap();
        let mut rng = Rng::stream(13, StreamId(0));
        let mut left: BTreeSet<u32> = (0..300).collect();
        for n in [1, 1, 30, 1, 60, 57] {
            let gone: Vec<u32> = (0..n)
                .filter_map(|_| {
                    let k = rng.next_u32() as usize % left.len();
                    let i = left.iter().nth(k).copied()?;
                    left.remove(&i).then_some(i)
                })
                .collect();
            let swaps: Vec<(ColliderHandle, &[ColliderDesc])> = gone
                .iter()
                .map(|i| (cell.part_collider(*i), &[][..]))
                .collect();
            w.replace_statics_with_compounds(&swaps).unwrap();
            w.step(&jobs, DT);
            let expected = left.iter().map(|i| cell.part_collider(*i)).collect();
            assert_eq!(seen(&w), expected);
        }
        assert_eq!(left.len(), 150);
        let balls: Vec<BodyHandle> = (0..300)
            .map(|i| {
                let p = post(i).translation;
                ball(&mut w, at(p[0].into(), 2.75, p[2].into()))
            })
            .collect();
        run(&mut w, &jobs, 60);
        for (i, b) in balls.iter().enumerate() {
            let y = w.body_pose(*b).unwrap().0 .0.y;
            let holds = left.contains(&(i as u32));
            assert_eq!(
                (y - 2.7).abs() < 0.02,
                holds,
                "post {i}: the ball is at {y}"
            );
            assert_eq!(y < 1.0, !holds);
        }
        // The cell goes and comes back whole.
        w.remove_static_batch(id).unwrap();
        w.insert_static_batch(&cell).unwrap();
        assert_eq!(
            seen(&w)
                .iter()
                .filter(|c| cell.body().index() == c.index())
                .count(),
            300
        );
    }
}

#[test]
fn a_loose_static_keeps_its_body_and_entity() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        let (wall_e, brick_e) = (
            Entity::from_bits(1 << 32 | 5).unwrap(),
            Entity::from_bits(1 << 32 | 9).unwrap(),
        );
        let turned = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.5);
        let body = w
            .create_body(&BodyDesc {
                rotation: turned,
                entity: Some(wall_e),
                ..BodyDesc::fixed(at(-1.0, 1.0, 0.0))
            })
            .unwrap();
        let post = w
            .attach_collider(
                body,
                &ColliderDesc {
                    local: moved(4.0, 0.0, 0.0),
                    ..ColliderDesc::new(block(0.2, 1.0, 0.2))
                },
            )
            .unwrap();
        let whole = w
            .attach_collider(
                body,
                &ColliderDesc {
                    local: moved(0.0, 0.0, 1.0),
                    ..ColliderDesc::new(block(2.0, 1.0, 0.2))
                },
            )
            .unwrap();
        let mut children = bricks(4);
        children[3].entity = Some(brick_e);
        let before: Vec<Option<f32>> = probes(&w);
        let chunks = w.replace_static_with_compound(whole, &children).unwrap();
        // The same body, whose other collider is still there, and the same surface.
        assert!(chunks.iter().all(|c| w.collider_body(*c) == Some(body)));
        assert_eq!(w.colliders_of(body).len(), 17);
        for (a, b) in before.iter().zip(probes(&w)) {
            assert_eq!(a.is_some(), b.is_some());
            assert!((a.unwrap_or(0.0) - b.unwrap_or(0.0)).abs() < 2e-3);
        }
        let q = w.query();
        let entity = |c| q.collider_info(c).unwrap().entity;
        assert_eq!(entity(post), Some(wall_e));
        assert_eq!(entity(chunks[0]), Some(wall_e));
        assert_eq!(entity(chunks[3]), Some(brick_e));
        // Let go, a chunk names its new body's entity unless it has its own.
        let piece_e = Entity::from_bits(1 << 32 | 11);
        let piece = w
            .detach_children(
                &[chunks[0], chunks[3]],
                &BodyDesc {
                    rotation: turned,
                    entity: piece_e,
                    ..BodyDesc::dynamic(at(-1.0, 1.0, 0.0))
                },
            )
            .unwrap();
        let q = w.query();
        let entity = |c| q.collider_info(c).unwrap().entity;
        assert_eq!(entity(piece.colliders[0]), piece_e);
        assert_eq!(entity(piece.colliders[1]), Some(brick_e));
        // The body stays when its last collider has gone: it is the caller's.
        w.remove_children(&chunks[1..3]).unwrap();
        w.remove_children(&chunks[4..]).unwrap();
        w.remove_children(&[post]).unwrap();
        w.step(&jobs, DT);
        assert!(w.contains_body(body) && w.colliders_of(body).is_empty());
        assert_eq!(seen(&w), piece.colliders.iter().copied().collect());
    }
}

/// Distances to what lies along z and along x through the place.
fn probes(w: &PhysicsWorld) -> Vec<Option<f32>> {
    let q = w.query();
    let mut out = Vec::new();
    for i in 0..60 {
        for y in [0.3, 1.1, 1.9] {
            let k = f64::from(i) * 0.173 - 5.0;
            for ray in [
                Ray::new(at(k, y, -10.0), Vec3::new(0.0, 0.0, 1.0), 20.0),
                Ray::new(at(-10.0, y, k), Vec3::new(1.0, 0.0, 0.0), 20.0),
            ] {
                out.push(q.raycast(&ray, &QueryFilter::default()).map(|h| h.distance));
            }
        }
    }
    out
}

#[test]
fn chunks_let_go_keep_their_place_and_weight() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        floor(&mut w);
        let cell = batch(
            &w,
            at(0.0, 0.0, 0.0),
            vec![part([2.0, 1.0, 0.2], [0.0, 1.0, 0.0], 0)],
        );
        w.insert_static_batch(&cell).unwrap();
        let chunks = w
            .replace_static_with_compound(cell.part_collider(0), &bricks(8))
            .unwrap();
        let compound = w.collider_body(chunks[0]).unwrap();
        let before = probes(&w);
        // The top two rows of the left half, as one body off to the side of them.
        let top: Vec<ColliderHandle> = (16..32).filter(|i| i % 8 < 4).map(|i| chunks[i]).collect();
        let desc = BodyDesc {
            rotation: Quat::from_axis_angle(Vec3::new(0.3, 0.5, 0.1).normalize_or_zero(), 1.0),
            linear_velocity: Vec3::new(0.0, 0.0, 3.0),
            ..BodyDesc::dynamic(at(-3.0, 1.5, 0.5))
        };
        let piece = w.detach_children(&top, &desc).unwrap();
        assert_eq!(piece.colliders.len(), 8);
        for (a, b) in before.iter().zip(probes(&w)) {
            assert_eq!(a.is_some(), b.is_some());
            assert!((a.unwrap_or(0.0) - b.unwrap_or(0.0)).abs() < 1e-3);
        }
        // 2 m by 1 m by 0.4 m of the default material.
        let density = w
            .desc()
            .materials
            .get(PhysicsMaterialId::DEFAULT)
            .density_kg_m3;
        let mass = w.mass(piece.body).unwrap();
        assert!((mass / (0.8 * density) - 1.0).abs() < 1e-4, "{mass} kg");
        assert!(top.iter().all(|c| w.collider_body(*c).is_none()));
        assert_eq!(w.colliders_of(compound).len(), 24);
        let q = w.query();
        assert_eq!(q.collider_info(piece.colliders[0]).unwrap().user_tag, 116);
        // It flies off and comes to rest on the floor, and the rest of the wall stands.
        run(&mut w, &jobs, 240);
        let q = w.query();
        let lows = piece
            .colliders
            .iter()
            .map(|c| q.collider_info(*c).unwrap().min.0);
        let (y, z) = lows.fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.y), a.1.min(p.z)));
        assert!(z > at(0.0, 0.0, 0.5).0.z && y.abs() < 0.02, "{y} {z}");
        assert_eq!(w.is_sleeping(piece.body), Some(true));
        assert!(
            w.query()
                .raycast(&down(1.0, 0.0), &QueryFilter::default())
                .unwrap()
                .distance
                < 6.01
        );
        // The compound's body goes with its last chunk.
        let rest = w.colliders_of(compound);
        w.detach_children(&rest, &BodyDesc::dynamic(at(0.0, 1.0, 0.0)))
            .unwrap();
        assert!(!w.contains_body(compound));
        assert_eq!(seen(&w), loose(&w));
        run(&mut w, &jobs, 2);
        assert_eq!(seen(&w), loose(&w));
    }
}

#[test]
fn a_refused_call_changes_nothing() {
    for mut w in worlds() {
        let ground = floor(&mut w);
        let ground_c = w.colliders_of(ground)[0];
        let crate_ = ball(&mut w, at(0.0, 1.0, 0.0));
        let crate_c = w.colliders_of(crate_)[0];
        let lift = w
            .create_body(&BodyDesc::kinematic(at(3.0, 1.0, 0.0)))
            .unwrap();
        let joined = ball(&mut w, at(5.0, 1.0, 0.0));
        w.create_joint(&JointDesc::new(joined, None, JointKind::Fixed))
            .unwrap();
        let cell = batch(
            &w,
            at(0.0, 0.0, 9.0),
            vec![part([1.0, 1.0, 0.2], [0.0, 1.0, 0.0], 0); 2],
        );
        w.insert_static_batch(&cell).unwrap();
        w.take_geometry_changes();
        let (hash, colliders, bodies) = (w.state_hash(), seen(&w), w.bodies());

        let good = ColliderDesc::new(block(0.1, 0.1, 0.1));
        let bad = ColliderDesc::new(ShapeRef::Sphere { radius: -1.0 });
        let part0 = cell.part_collider(0);
        let gone = ColliderHandle::from_bits(u64::from(u32::MAX >> 1));
        let one = std::slice::from_ref(&good);
        let fine = BodyDesc::dynamic(at(0.0, 5.0, 0.0));
        let nowhere = BodyDesc::dynamic(WorldPos(DVec3::new(f64::NAN, 0.0, 0.0)));
        let huge = BodyDesc {
            angular_damping: -1.0,
            ..fine.clone()
        };
        let many = w.desc().max_active_bodies as usize;

        let refusals: Vec<(&str, Result<(), PhysicsError>)> = vec![
            (
                "bad child",
                w.replace_static_with_compound(part0, &[good.clone(), bad.clone()])
                    .map(drop),
            ),
            (
                "second swap bad",
                w.replace_statics_with_compounds(&[(part0, one), (gone, one)])
                    .map(drop),
            ),
            (
                "the same twice",
                w.replace_statics_with_compounds(&[(part0, one), (part0, one)])
                    .map(drop),
            ),
            (
                "a moving body's collider",
                w.replace_static_with_compound(crate_c, one).map(drop),
            ),
            (
                "letting go a part",
                w.detach_children(&[part0], &fine).map(drop),
            ),
            (
                "letting go nothing",
                w.detach_children(&[], &fine).map(drop),
            ),
            (
                "letting go a mover's",
                w.detach_children(&[ground_c, crate_c], &fine).map(drop),
            ),
            (
                "into a static",
                w.detach_children(&[ground_c], &BodyDesc::fixed(at(0.0, 0.0, 0.0)))
                    .map(drop),
            ),
            (
                "second body bad",
                w.detach_groups(&[(&[ground_c], huge.clone())]).map(drop),
            ),
            (
                "to nowhere",
                w.detach_children(&[ground_c], &nowhere).map(drop),
            ),
            (
                "twice",
                w.detach_groups(&[(&[ground_c], fine.clone()), (&[ground_c], fine.clone())])
                    .map(drop),
            ),
            (
                "removing a mover's",
                w.remove_children(&[ground_c, crate_c]),
            ),
            (
                "bad body",
                w.create_bodies(&[(fine.clone(), one), (huge, one)])
                    .map(drop),
            ),
            (
                "bad collider",
                w.create_bodies(&[(fine.clone(), one), (fine.clone(), &[bad])])
                    .map(drop),
            ),
            (
                "too many",
                w.create_bodies(&vec![(fine, one); many]).map(drop),
            ),
            (
                "unknown body",
                w.destroy_bodies(&[crate_, BodyHandle::from_bits(77)]),
            ),
            ("body twice", w.destroy_bodies(&[crate_, crate_])),
            (
                "freezing a lift",
                w.freeze_to_count(&[crate_, lift], 0).map(drop),
            ),
            (
                "freezing a static",
                w.freeze_to_count(&[crate_, ground], 0).map(drop),
            ),
            (
                "freezing a joined one",
                w.freeze_to_count(&[crate_, joined], 0).map(drop),
            ),
            (
                "unfreezing the unknown",
                w.unfreeze_bodies(&[BodyHandle::from_bits(77)], 1).map(drop),
            ),
        ];
        for (what, r) in refusals {
            assert!(r.is_err(), "{what} was not refused");
        }
        assert_eq!(w.state_hash(), hash);
        assert_eq!(seen(&w), colliders);
        assert_eq!(w.bodies(), bodies);
        assert!(w.take_geometry_changes().is_empty());
    }
}

/// A joint to a compound goes with the compound's last chunk, in whatever region holds it.
#[test]
fn a_compounds_joints_go_with_its_last_chunk() {
    let jobs = JobSystem::new(0);
    for (side, let_go) in [(1.5, false), (1.5, true), (-1.5, false), (-1.5, true)] {
        for mut w in worlds() {
            // The compound's own region is the one past the edge.
            let cell = batch(
                &w,
                at(0.0, 0.0, 0.0),
                vec![part([2.0, 1.0, 0.2], [0.5, 1.0, 0.0], 0)],
            );
            w.insert_static_batch(&cell).unwrap();
            let chunks = w
                .replace_static_with_compound(cell.part_collider(0), &bricks(8))
                .unwrap();
            let compound = w.collider_body(chunks[0]).unwrap();
            let hung = ball(&mut w, at(side, 3.0, 0.0));
            if w.region_grid().is_some() {
                let same = w.body_region(hung) == w.body_region(compound);
                assert_eq!(same, side > 0.0);
            }
            let joint = w
                .create_joint(&JointDesc::new(compound, Some(hung), JointKind::Fixed))
                .unwrap();
            run(&mut w, &jobs, 2);
            assert!(w.contains_joint(joint));
            w.remove_children(&chunks[1..]).unwrap();
            assert!(w.contains_joint(joint), "a chunk is left");
            if let_go {
                w.detach_children(&chunks[..1], &BodyDesc::dynamic(at(9.0, 1.0, 0.0)))
                    .unwrap();
            } else {
                w.remove_children(&chunks[..1]).unwrap();
            }
            assert!(!w.contains_body(compound));
            assert!(!w.contains_joint(joint), "the joint outlives its body");
            assert_eq!(w.stats().joints, 0);
            // What hung on it falls, from its own region.
            let y = w.body_pose(hung).unwrap().0 .0.y;
            run(&mut w, &jobs, 30);
            assert!(w.body_pose(hung).unwrap().0 .0.y < y - 0.5);
        }
    }
}

/// A list refused for a later body leaves the entities of the earlier ones with the bodies they
/// have, and takes no handle.
#[test]
fn a_refusal_leaves_an_entity_its_body() {
    for mut w in worlds() {
        let e = Entity::from_bits(1 << 32 | 3).unwrap();
        let ground = floor(&mut w);
        let ground_c = w.colliders_of(ground)[0];
        let named = BodyDesc {
            entity: Some(e),
            ..BodyDesc::dynamic(at(0.0, 5.0, 0.0))
        };
        let owner = w.create_body(&named).unwrap();
        let bad = BodyDesc {
            linear_damping: -1.0,
            ..BodyDesc::dynamic(at(1.0, 5.0, 0.0))
        };
        let far = BodyDesc::dynamic(at(1.0, 9_000.0, 0.0));
        let small = [ColliderDesc::new(block(0.1, 0.1, 0.1))];
        for last in [bad, far] {
            let made = w.create_bodies(&[(named.clone(), &small[..]), (last.clone(), &small[..])]);
            assert!(made.is_err());
            assert_eq!(w.body_of(e), Some(owner));
            // Two groups, so the first body would be made before the second is looked at.
            let other = w.attach_collider(ground, &small[0]).unwrap();
            let made = w.detach_groups(&[(&[ground_c], named.clone()), (&[other], last)]);
            assert!(made.is_err());
            assert_eq!(w.body_of(e), Some(owner));
        }
        // The next body takes the slot after the owner's, never used before.
        let next = w
            .create_body(&BodyDesc::dynamic(at(2.0, 5.0, 0.0)))
            .unwrap();
        assert_eq!(next.index(), owner.index() + 1);
        assert_eq!(next.generation(), owner.generation());
    }
}

/// A batch's part may lie past the range of the world that holds the batch: its compound, which
/// has a body of its own there, is refused before anything changes.
#[test]
fn a_part_past_the_range_is_refused_whole() {
    for mut w in worlds() {
        let cell = batch(
            &w,
            at(0.0, 0.0, 0.0),
            vec![
                part([1.0, 1.0, 0.2], [0.0, 1.0, 0.0], 0),
                part([1.0, 1.0, 0.2], [0.0, 4_200.0, 0.0], 0),
            ],
        );
        w.insert_static_batch(&cell).unwrap();
        w.take_geometry_changes();
        let (hash, there) = (w.state_hash(), seen(&w));
        let two = bricks(2);
        let swaps = [0, 1].map(|i| (cell.part_collider(i), &two[..]));
        assert!(matches!(
            w.replace_statics_with_compounds(&swaps),
            Err(PhysicsError::OutOfRegion { .. })
        ));
        assert_eq!((w.state_hash(), seen(&w)), (hash, there));
        assert!(w.bodies().is_empty() && w.take_geometry_changes().is_empty());
        // Taking it away needs no body.
        w.replace_static_with_compound(cell.part_collider(1), &[])
            .unwrap();
        w.replace_static_with_compound(cell.part_collider(0), &two)
            .unwrap();
    }
}

#[test]
fn a_rewound_view_sees_the_wall_that_stood() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        let cell = batch(
            &w,
            at(0.0, 0.0, 0.0),
            vec![part([2.0, 1.0, 0.2], [0.0, 1.0, 0.0], 0)],
        );
        w.insert_static_batch(&cell).unwrap();
        run(&mut w, &jobs, 4);
        let whole = w.tick();
        let chunks = w
            .replace_static_with_compound(cell.part_collider(0), &bricks(8))
            .unwrap();
        run(&mut w, &jobs, 4);
        let broken = w.tick();
        let desc = BodyDesc {
            linear_velocity: Vec3::new(0.0, 0.0, 30.0),
            gravity_scale: 0.0,
            ..BodyDesc::dynamic(at(0.0, 1.0, 0.0))
        };
        let piece = w.detach_children(&chunks[..], &desc).unwrap();
        run(&mut w, &jobs, 4);
        let q = w.query();
        let ray = Ray::new(at(-1.75, 0.25, -5.0), Vec3::new(0.0, 0.0, 1.0), 20.0);
        let filter = QueryFilter::default();
        let hit_at = |tick: u64| {
            let view = w.rewind().unwrap().view_at(&q, TickTime::new(tick, 0.0));
            let view = view.unwrap();
            let mut all = Vec::new();
            view.raycast_all(&ray, &filter, &mut all);
            assert_eq!(all.len(), 1, "tick {tick}");
            (all[0].collider, all[0].distance)
        };
        assert_eq!(hit_at(whole).0, cell.part_collider(0));
        assert_eq!(hit_at(whole + 1).0, chunks[0]);
        assert_eq!(hit_at(broken).0, chunks[0]);
        let (c, d) = hit_at(broken + 4);
        assert_eq!(c, piece.colliders[0]);
        assert!((d - (4.8 + 2.0)).abs() < 0.05, "{d}");
    }
}

/// A wall over the edge, broken into 16 bodies that fly both ways across it.
fn blow_up(w: &mut PhysicsWorld, jobs: &JobSystem, faster: f32) -> Vec<BodyParts> {
    floor(w);
    let cell = batch(
        w,
        at(0.0, 0.0, 0.0),
        vec![part([2.0, 1.0, 0.2], [0.0, 1.0, 0.0], 0)],
    );
    w.insert_static_batch(&cell).unwrap();
    run(w, jobs, 2);
    let chunks = w
        .replace_static_with_compound(cell.part_collider(0), &bricks(8))
        .unwrap();
    let pairs: Vec<Vec<ColliderHandle>> = chunks.chunks(2).map(<[_]>::to_vec).collect();
    let groups: Vec<(&[ColliderHandle], BodyDesc)> = pairs
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (col, row) = ((i % 4) as f64, (i / 4) as f64);
            let out = if i % 2 == 0 { 4.0 } else { -4.0 };
            let desc = BodyDesc {
                linear_velocity: Vec3::new(out + faster, 2.0, (i % 3) as f32),
                ..BodyDesc::dynamic(at(col - 1.5, 0.25 + 0.5 * row, 0.0))
            };
            (&p[..], desc)
        })
        .collect();
    w.detach_groups(&groups).unwrap()
}

#[test]
fn pieces_fly_over_a_region_edge() {
    let jobs = JobSystem::new(0);
    let [mut one, mut two] = worlds();
    let (a, b) = (blow_up(&mut one, &jobs, 0.0), blow_up(&mut two, &jobs, 0.0));
    // They start on both sides, each in the region that holds it.
    let regions: BTreeSet<RegionId> = b.iter().filter_map(|p| two.body_region(p.body)).collect();
    assert_eq!(regions.len(), 2);
    // Before anything collides the two worlds agree closely; at the end every piece lies
    // still in both, whichever side it is on.
    let near = |x: &PhysicsWorld, y: &PhysicsWorld| {
        let gaps = a.iter().zip(&b).map(|(p, q)| {
            let (p, q) = (
                x.body_pose(p.body).unwrap().0,
                y.body_pose(q.body).unwrap().0,
            );
            p.distance(q)
        });
        gaps.fold(0.0, f64::max)
    };
    assert!(near(&one, &two) < 1e-3);
    // The in-house step leaves stacks of four standing, in half of such worlds. The backend's falls over.
    let top = if one.desc().in_house_step { 1.8 } else { 1.3 };
    run(&mut one, &jobs, 300);
    run(&mut two, &jobs, 300);
    for (w, pieces) in [(&one, &a), (&two, &b)] {
        for p in pieces {
            let y = w.body_pose(p.body).unwrap().0 .0.y;
            // On the floor, or the top of a stack.
            assert!((0.15..top).contains(&y), "a piece is at {y}");
            assert_eq!(w.is_sleeping(p.body), Some(true));
        }
        assert_eq!(seen(w), loose(w));
    }
    assert!(two.stats().transfers > 0);
}

/// Away from every edge, a region is the world without a grid about its middle, piece for piece and bit for bit.
#[test]
fn a_wall_in_the_middle_of_a_region_breaks_as_without_a_grid() {
    let jobs = JobSystem::new(0);
    let grid = RegionGrid::new(at(100.0, 0.0, 100.0), 2048.0).unwrap();
    let desc = PhysicsWorldDesc {
        origin: grid.origin(grid.region_of(at(0.0, 0.0, 0.0))),
        ..worlds()[0].desc().clone()
    };
    let on_grid = PhysicsWorldDesc {
        origin: WorldPos::ORIGIN,
        regions: Some(grid),
        ..desc.clone()
    };
    let [alone, in_region] = [desc, on_grid].map(|d| {
        let mut w = PhysicsWorld::new(d).unwrap();
        let pieces = blow_up(&mut w, &jobs, 0.0);
        let ticks = (0..120).map(|_| {
            run(&mut w, &jobs, 1);
            pieces.iter().map(|p| w.body_pose(p.body)).collect()
        });
        ticks.collect::<Vec<Vec<_>>>()
    });
    let first = alone.iter().zip(&in_region).position(|(a, b)| a != b);
    assert_eq!(first, None);
}

/// Whatever they are thrown with, the pieces nearly always sleep within 5 s, stacks of four too: in all but 2 of 400 other worlds, and those
/// in 5.5. Without a brake on what rocks one world in four has some that sway for up to 9 s (PHYS-78).
#[test]
fn pieces_that_land_on_each_other_sleep() {
    let jobs = JobSystem::new(0);
    for i in 0..if cfg!(debug_assertions) { 2 } else { 50 } {
        for mut w in worlds() {
            if !w.desc().in_house_step {
                return;
            }
            let pieces = blow_up(&mut w, &jobs, 0.02 * i as f32);
            run(&mut w, &jobs, 300);
            for p in &pieces {
                assert_eq!(w.is_sleeping(p.body), Some(true), "{i}");
            }
        }
    }
}

#[test]
fn a_piece_of_one_region_rests_on_a_compound_of_the_other() {
    let jobs = JobSystem::new(0);
    let [_, mut w] = worlds();
    // A slab over the edge, held by the region its middle is in.
    let cell = batch(
        &w,
        at(0.0, 0.0, 0.0),
        vec![part([4.0, 0.25, 2.0], [0.5, 1.0, 0.0], 0)],
    );
    w.insert_static_batch(&cell).unwrap();
    let halves = [-2.0, 2.0].map(|x| ColliderDesc {
        local: moved(x, 0.0, 0.0),
        ..ColliderDesc::new(block(2.0, 0.25, 2.0))
    });
    let slabs = w
        .replace_static_with_compound(cell.part_collider(0), &halves)
        .unwrap();
    let boxed = [ColliderDesc::new(block(0.2, 0.2, 0.2))];
    let made = w
        .create_bodies(&[-2.0, 2.0].map(|x| (BodyDesc::dynamic(at(x, 1.46, 0.0)), &boxed[..])))
        .unwrap();
    assert_ne!(w.body_region(made[0].body), w.body_region(made[1].body));
    run(&mut w, &jobs, 90);
    let y = |w: &PhysicsWorld, i: usize| w.body_pose(made[i].body).unwrap().0 .0.y;
    assert!((y(&w, 0) - 1.45).abs() < 0.01 && (y(&w, 1) - 1.45).abs() < 0.01);
    assert_eq!(w.is_sleeping(made[0].body), Some(true));
    // The left half goes: what slept on it, in the other region, falls; the other does not.
    w.remove_children(&slabs[..1]).unwrap();
    run(&mut w, &jobs, 60);
    assert!(y(&w, 0) < 0.0 && (y(&w, 1) - 1.45).abs() < 0.01);
}

#[test]
fn freezing_goes_by_count_and_holds_weight() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        floor(&mut w);
        let boxed = [ColliderDesc {
            hit_relevant: true,
            ..ColliderDesc::new(block(0.25, 0.25, 0.25))
        }];
        // Six crates in a row over the edge, the last two still falling.
        let row: Vec<(BodyDesc, &[ColliderDesc])> = (0..6)
            .map(|i| {
                let y = if i < 4 { 0.25 } else { 9.0 };
                (
                    BodyDesc::dynamic(at(f64::from(i) - 2.5, y, 0.0)),
                    &boxed[..],
                )
            })
            .collect();
        let crates: Vec<BodyHandle> = (w.create_bodies(&row).unwrap().iter())
            .map(|p| p.body)
            .collect();
        run(&mut w, &jobs, 45);
        let asleep = |w: &PhysicsWorld, i: usize| w.is_sleeping(crates[i]) == Some(true);
        assert!(asleep(&w, 0) && !asleep(&w, 5));
        // Least important first is the falling pair, but sleepers go before it.
        let order: Vec<BodyHandle> = crates.iter().rev().copied().collect();
        assert_eq!(w.freeze_to_count(&order, 6).unwrap(), []);
        let first = w.freeze_to_count(&order, 4).unwrap();
        assert_eq!(first, [crates[3], crates[2]]);
        assert!(w.is_frozen(crates[2]) && w.body_kind(crates[2]) == Some(BodyKind::Static));
        assert!(matches!(
            w.teleport_body(crates[2], at(0.0, 4.0, 0.0), Quat::IDENTITY),
            Err(PhysicsError::InvalidValue(_))
        ));
        // Frozen ones no longer count, so two more go for a count of two.
        assert_eq!(
            w.freeze_to_count(&order, 2).unwrap(),
            [crates[1], crates[0]]
        );
        // One in the air stops there, and what falls on a frozen crate stays on it.
        let y = |w: &PhysicsWorld, b: BodyHandle| w.body_pose(b).unwrap().0 .0.y;
        let high = y(&w, crates[4]);
        assert_eq!(w.freeze_to_count(&crates, 1).unwrap(), [crates[4]]);
        let riders: Vec<BodyHandle> = [-0.5, 0.5].map(|x| ball(&mut w, at(x, 0.9, 0.0))).to_vec();
        run(&mut w, &jobs, 90);
        assert_eq!(y(&w, crates[4]), high);
        for r in &riders {
            assert!((y(&w, *r) - 0.7).abs() < 0.01, "a ball is at {}", y(&w, *r));
        }
        assert_eq!(w.stats().dynamic, 3);
        assert_eq!(seen(&w), loose(&w));
        // Broken in two while frozen, a crate weighs what it did once it is let go.
        let weight = w.mass(crates[3]).unwrap();
        let halves = [-0.125, 0.125].map(|x| ColliderDesc {
            local: moved(x, 0.0, 0.0),
            ..ColliderDesc::new(block(0.125, 0.25, 0.25))
        });
        let whole = w.colliders_of(crates[3])[0];
        w.replace_static_with_compound(whole, &halves).unwrap();
        assert!(w.is_frozen(crates[3]));
        // Let go by count, in order; the one in the air falls, at rest from where it was.
        let freed = w
            .unfreeze_bodies(&[crates[5], crates[4], crates[3]], 1)
            .unwrap();
        assert_eq!(freed, [crates[4]]);
        assert_eq!(w.body_velocity(crates[4]).unwrap().0, Vec3::ZERO);
        run(&mut w, &jobs, 120);
        assert!((y(&w, crates[4]) - 0.25).abs() < 0.01);
        assert!(w.is_frozen(crates[3]) && !w.is_frozen(crates[4]));
        assert_eq!(w.unfreeze_bodies(&crates, 9).unwrap(), crates[..4]);
        assert!((w.mass(crates[3]).unwrap() / weight - 1.0).abs() < 1e-4);
        run(&mut w, &jobs, 60);
        assert_eq!(w.stats().dynamic, 8);
        assert!((y(&w, riders[0]) - 0.7).abs() < 0.02);
    }
}

#[test]
fn a_rewound_view_sees_a_crate_through_its_freeze() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        let shape = [ColliderDesc {
            hit_relevant: true,
            ..ColliderDesc::new(block(0.25, 0.25, 0.25))
        }];
        let desc = BodyDesc {
            linear_velocity: Vec3::new(0.0, 0.0, 6.0),
            gravity_scale: 0.0,
            linear_damping: 0.0,
            ..BodyDesc::dynamic(at(0.5, 1.0, 0.0))
        };
        let c = w.create_bodies(&[(desc, &shape[..])]).unwrap().remove(0);
        run(&mut w, &jobs, 5);
        let frozen_at = w.tick();
        w.freeze_to_count(&[c.body], 0).unwrap();
        run(&mut w, &jobs, 3);
        w.unfreeze_bodies(&[c.body], 1).unwrap();
        w.set_velocity(c.body, Vec3::new(0.0, 0.0, 6.0), Vec3::ZERO)
            .unwrap();
        run(&mut w, &jobs, 3);
        let q = w.query();
        let ray = Ray::new(at(0.5, 1.0, -5.0), Vec3::new(0.0, 0.0, 1.0), 20.0);
        for tick in 1..=w.tick() {
            let view = w
                .rewind()
                .unwrap()
                .view_at(&q, TickTime::new(tick, 0.0))
                .unwrap();
            let mut all = Vec::new();
            view.raycast_all(&ray, &QueryFilter::default(), &mut all);
            assert_eq!(all.len(), 1, "tick {tick}");
            assert_eq!(all[0].collider, c.colliders[0]);
            let moved = tick.min(frozen_at) + tick.saturating_sub(frozen_at + 3);
            let z = 4.75 + 0.1 * moved as f32;
            assert!(
                (all[0].distance - z).abs() < 2e-3,
                "tick {tick}: {}",
                all[0].distance
            );
        }
    }
}

#[test]
fn many_at_once_is_the_same_as_one_by_one() {
    let jobs = JobSystem::new(0);
    for (mut bulk, mut single) in worlds().into_iter().zip(worlds()) {
        let descs: Vec<(BodyDesc, Vec<ColliderDesc>)> = (0..60)
            .map(|i| {
                let (x, y) = (f64::from(i % 6) * 0.6 - 1.7, f64::from(i / 6) * 0.6 + 0.4);
                let two = [-0.12, 0.12].map(|x| ColliderDesc {
                    local: moved(x, 0.0, 0.0),
                    ..ColliderDesc::new(block(0.12, 0.2, 0.2))
                });
                (BodyDesc::dynamic(at(x, y, 0.0)), two.to_vec())
            })
            .collect();
        for w in [&mut bulk, &mut single] {
            floor(w);
        }
        let list: Vec<(BodyDesc, &[ColliderDesc])> =
            descs.iter().map(|(b, c)| (b.clone(), &c[..])).collect();
        let made = bulk.create_bodies(&list).unwrap();
        for ((desc, colliders), parts) in descs.iter().zip(&made) {
            let b = single.create_body(desc).unwrap();
            for c in colliders {
                single.attach_collider(b, c).unwrap();
            }
            assert_eq!(single.body_region(b), bulk.body_region(parts.body));
        }
        run(&mut bulk, &jobs, 90);
        run(&mut single, &jobs, 90);
        assert_eq!(bulk.state_hash(), single.state_hash());
        let some: Vec<BodyHandle> = bulk.bodies().into_iter().skip(1).step_by(3).collect();
        bulk.destroy_bodies(&some).unwrap();
        for b in &some {
            single.destroy_body(*b).unwrap();
        }
        assert_eq!(seen(&bulk), seen(&single));
        run(&mut bulk, &jobs, 60);
        run(&mut single, &jobs, 60);
        assert_eq!(bulk.bodies(), single.bodies());
        assert_eq!(bulk.stats().colliders, single.stats().colliders);
        for b in bulk.bodies() {
            let (p, q) = (bulk.body_pose(b).unwrap().0, single.body_pose(b).unwrap().0);
            assert!(p.distance(q) < 1e-3, "{b:?}: {}", p.distance(q));
        }
    }
}

#[test]
fn slots_come_back_to_the_pool() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        let shape = [ColliderDesc::new(ShapeRef::Sphere { radius: 0.1 })];
        let list: Vec<(BodyDesc, &[ColliderDesc])> = (0..200)
            .map(|i| {
                let (x, z) = (f64::from(i % 20) - 9.5, f64::from(i / 20));
                (BodyDesc::dynamic(at(x, 5.0, z)), &shape[..])
            })
            .collect();
        for _ in 0..30 {
            let made = w.create_bodies(&list).unwrap();
            assert!(made.iter().all(|p| p.body.index() < 200));
            assert!(made.iter().all(|p| p.colliders[0].index() < 200));
            w.step(&jobs, DT);
            let bodies: Vec<BodyHandle> = made.iter().map(|p| p.body).collect();
            w.destroy_bodies(&bodies).unwrap();
            w.step(&jobs, DT);
        }
        assert_eq!(w.stats().colliders, 0);
    }
}

#[test]
fn destroying_joined_bodies_takes_their_joints() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        let [a, b, c] = [-1.0, 0.5, 2.0].map(|x| ball(&mut w, at(x, 3.0, 0.0)));
        let joint = w
            .create_joint(&JointDesc::new(a, Some(b), JointKind::Fixed))
            .unwrap();
        w.step(&jobs, DT);
        w.destroy_bodies(&[a, c]).unwrap();
        assert!(!w.contains_joint(joint));
        w.step(&jobs, DT);
        assert_eq!(w.bodies(), [b]);
        assert_eq!(w.stats().joints, 0);
    }
}

/// The work a break does on query trees rests on what breaks, not on what is loaded.
#[test]
fn a_break_builds_no_tree_over_the_other_statics() {
    let leaves = |others: u32, w: &mut PhysicsWorld| -> [u64; 4] {
        for i in 0..others {
            let (x, z) = (f64::from(i % 40) - 20.0, 5.0 + f64::from(i / 40));
            let b = w.create_body(&BodyDesc::fixed(at(x, 0.0, z))).unwrap();
            w.attach_collider(b, &ColliderDesc::new(block(0.2, 0.2, 0.2)))
                .unwrap();
        }
        let wall = |x: f32| part([2.0, 1.0, 0.2], [x, 1.0, 0.0], 0);
        let cell = batch(
            w,
            at(0.0, 0.0, 0.0),
            (0..others).map(|i| wall(i as f32 * 0.05 - 5.0)).collect(),
        );
        w.insert_static_batch(&cell).unwrap();
        std::hint::black_box(w.query());
        let mut count = |f: &mut dyn FnMut(&mut PhysicsWorld)| {
            let before = faults::tree_leaves_built();
            f(w);
            std::hint::black_box(w.query());
            faults::tree_leaves_built() - before
        };
        let mut chunks = Vec::new();
        let swapped = count(&mut |w| {
            chunks = w
                .replace_static_with_compound(cell.part_collider(3), &bricks(8))
                .unwrap();
        });
        let mut body = None;
        let detached = count(&mut |w| {
            let made = w.detach_children(&chunks[..4], &BodyDesc::dynamic(at(0.0, 1.0, 0.0)));
            body = Some(made.unwrap().body);
        });
        let frozen = count(&mut |w| {
            w.freeze_to_count(&[body.unwrap()], 0).unwrap();
        });
        let gone = count(&mut |w| w.destroy_bodies(&[body.unwrap()]).unwrap());
        [swapped, detached, frozen, gone]
    };
    for ((mut a, mut b), on_grid) in worlds().into_iter().zip(worlds()).zip([false, true]) {
        let few = leaves(5, &mut a);
        assert_eq!(few, leaves(300, &mut b), "on a grid: {on_grid}");
        // The compound's 32 chunks and its leaf; four colliders that move; four at rest and
        // their leaf; nothing.
        assert_eq!(few, [33, 4, 5, 0]);
    }
}

/// Random calls, bulk and single, on one world: queries see exactly the colliders there are, a
/// world restored from a snapshot answers the same, and it goes on the same bit for bit on any
/// worker count, in its bodies and in what queries find and how far off.
#[test]
fn any_order_of_calls_replays_and_leaves_queries_right() {
    // The bodies' hash, which holds nothing of the static batch or of the query trees, every
    // collider a query finds, and the bits of how far the probes reach.
    type Turn = (u64, BTreeSet<ColliderHandle>, Vec<Option<u32>>);
    let turn_bits = |w: &PhysicsWorld| -> Turn {
        let reached = probes(w).into_iter().map(|d| d.map(f32::to_bits));
        (w.state_hash(), seen(w), reached.collect())
    };
    let bits = |w: &mut PhysicsWorld, jobs: &JobSystem, seed: u64| -> Vec<Turn> {
        let mut rng = Rng::stream(seed, StreamId(0));
        let mut turns = Vec::new();
        floor(w);
        let posts = (0..150)
            .map(|i| {
                let (x, z) = ((i % 15) as f32 * 1.2 - 8.4, (i / 15) as f32 * 1.2 - 6.0);
                part([0.4, 0.5, 0.4], [x, 0.5, z], (i % 2) as u16)
            })
            .collect();
        let mut cell = batch(w, at(0.0, 0.0, 0.0), posts);
        if seed >= 6 {
            cell = cell.destructible();
        }
        w.insert_static_batch(&cell).unwrap();
        let mut parts: BTreeSet<ColliderHandle> = (0..150).map(|i| cell.part_collider(i)).collect();
        let quarters: Vec<ColliderDesc> = (0..4)
            .map(|i| ColliderDesc {
                local: moved((i % 2) as f32 * 0.4 - 0.2, 0.0, (i / 2) as f32 * 0.4 - 0.2),
                hit_relevant: i == 0,
                ..ColliderDesc::new(block(0.2, 0.5, 0.2))
            })
            .collect();
        let small = [ColliderDesc::new(block(0.15, 0.15, 0.15))];
        for turn in 0..120 {
            let mut pick = |n: usize| rng.next_u32() as usize % n.max(1);
            let of_kind = |w: &PhysicsWorld, k: BodyKind| -> Vec<BodyHandle> {
                let all = w.bodies().into_iter().skip(1);
                all.filter(|b| w.body_kind(*b) == Some(k) && !w.is_frozen(*b))
                    .collect()
            };
            let movers = of_kind(w, BodyKind::Dynamic);
            let stills: Vec<BodyHandle> = of_kind(w, BodyKind::Static)
                .into_iter()
                .filter(|b| !w.colliders_of(*b).is_empty())
                .collect();
            let frozen: Vec<BodyHandle> = (w.bodies().into_iter())
                .filter(|b| w.is_frozen(*b))
                .collect();
            match pick(11) {
                0..=2 => {
                    let gone: Vec<ColliderHandle> = parts
                        .iter()
                        .skip(pick(parts.len()))
                        .take(3)
                        .copied()
                        .collect();
                    let swaps: Vec<_> = gone.iter().map(|c| (*c, &quarters[..])).collect();
                    w.replace_statics_with_compounds(&swaps).unwrap();
                    parts.retain(|p| !gone.contains(p));
                }
                3 | 4 if !stills.is_empty() => {
                    let from = stills[pick(stills.len())];
                    let mine = w.colliders_of(from);
                    let (p, _) = w.body_pose(from).unwrap();
                    let n = 1 + pick(mine.len());
                    let desc = BodyDesc {
                        linear_velocity: Vec3::new(3.0, 3.0, -1.0),
                        ..BodyDesc::dynamic(p)
                    };
                    w.detach_children(&mine[..n], &desc).unwrap();
                }
                5 if !stills.is_empty() => {
                    let mine = w.colliders_of(stills[pick(stills.len())]);
                    w.remove_children(&mine[..1]).unwrap();
                }
                6 => {
                    let x = pick(12) as f64 - 6.0;
                    let two =
                        [0.0, 0.7].map(|d| (BodyDesc::dynamic(at(x + d, 3.0, d)), &small[..]));
                    w.create_bodies(&two).unwrap();
                }
                7 => {
                    let keep = movers.len() / 2;
                    w.freeze_to_count(&movers, keep).unwrap();
                }
                8 => {
                    w.unfreeze_bodies(&frozen, 1 + pick(3)).unwrap();
                }
                9 => {
                    let mut some: Vec<BodyHandle> = movers.iter().take(2).copied().collect();
                    some.extend(frozen.first());
                    some.extend(stills.first());
                    w.destroy_bodies(&some).unwrap();
                }
                _ if !stills.is_empty() => {
                    // The single calls on a compound.
                    let b = stills[pick(stills.len())];
                    let extra = w.attach_collider(b, &small[0]).unwrap();
                    let (p, r) = w.body_pose(b).unwrap();
                    w.teleport_body(b, p.offset(Vec3::new(0.0, 0.0, 0.1)), r)
                        .unwrap();
                    if pick(2) == 0 {
                        w.detach_collider(extra).unwrap();
                    }
                    if pick(3) == 0 {
                        w.destroy_body(b).unwrap();
                    }
                }
                _ => {}
            }
            let there: BTreeSet<ColliderHandle> = loose(w).union(&parts).copied().collect();
            assert_eq!(seen(w), there, "seed {seed}, turn {turn}");
            if turn % 3 == 0 {
                run(w, jobs, 2);
            }
            if turn == 60 {
                // A world made from the snapshot builds its trees and pieces from it.
                let mut other = PhysicsWorld::new(w.desc().clone()).unwrap();
                other.restore(&w.snapshot()).unwrap();
                assert_eq!(probes(&other), probes(w));
                assert_eq!(seen(&other), there);
                *w = other;
            }
            turns.push(turn_bits(w));
        }
        run(w, jobs, 30);
        turns.push(turn_bits(w));
        turns
    };
    for seed in 0..9 {
        let mut first = [const { Vec::new() }; 2];
        for workers in [0, 1, 3] {
            let jobs = JobSystem::new(workers);
            for (w, first) in worlds().iter_mut().zip(&mut first) {
                let got = bits(w, &jobs, seed);
                if workers == 0 {
                    *first = got;
                } else {
                    assert_eq!(first.len(), got.len());
                    let differs = first.iter().zip(&got).position(|(a, b)| a != b);
                    assert_eq!(
                        differs, None,
                        "seed {seed}, {workers} workers: the first turn"
                    );
                }
            }
        }
    }
}

#[test]
fn a_restore_brings_a_broken_batch_back() {
    let jobs = JobSystem::new(0);
    for (mut w, marked) in worlds_twice() {
        let mut cell = batch(
            &w,
            at(0.0, 0.0, 0.0),
            (0..100)
                .map(|i| {
                    part(
                        [0.4, 0.5, 0.4],
                        [(i % 10) as f32 - 4.5, 0.5, (i / 10) as f32],
                        0,
                    )
                })
                .collect(),
        );
        if marked {
            cell = cell.destructible();
        }
        w.insert_static_batch(&cell).unwrap();
        w.replace_static_with_compound(cell.part_collider(44), &[])
            .unwrap();
        w.step(&jobs, DT);
        let snap = w.snapshot();
        let there = seen(&w);
        assert_eq!(there.len(), 99);
        let drop = |w: &mut PhysicsWorld| {
            let b = ball(w, at(-0.5, 2.0, 4.0));
            let c = ball(w, at(0.5, 2.0, 4.0));
            run(w, &jobs, 60);
            let mut ys = Vec::new();
            for b in [b, c] {
                ys.push(w.body_pose(b).unwrap().0 .0.y.to_bits());
            }
            ys
        };
        let first = drop(&mut w);
        assert!(f64::from_bits(first[0]) < 0.0 && f64::from_bits(first[1]) > 1.1);
        w.replace_static_with_compound(cell.part_collider(45), &[])
            .unwrap();
        run(&mut w, &jobs, 2);
        w.restore(&snap).unwrap();
        assert_eq!(seen(&w), there);
        assert_eq!(drop(&mut w), first);
    }
}

/// A batch marked destructible is the same to queries, takes the same parts and leaves nothing behind when it
/// goes, whether or not any were taken.
#[test]
fn a_destructible_batch_comes_and_goes() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        let post = |i: u32| {
            let (x, z) = ((i % 20) as f32 - 9.5, (i / 20) as f32 - 7.0);
            part([0.3, 0.5, 0.3], [x, 2.0, z], (i % 2) as u16)
        };
        let plain = batch(&w, at(0.0, 0.0, 0.0), (0..300).map(post).collect());
        let cell = plain.clone().destructible();
        assert!(cell.is_destructible() && !plain.is_destructible());
        assert_eq!(cell.body(), plain.body());
        let id = w.insert_static_batch(&plain).unwrap();
        let (there, reached) = (seen(&w), probes(&w));
        assert!(
            w.insert_static_batch(&cell).is_err(),
            "they share their handles"
        );
        w.remove_static_batch(id).unwrap();
        for taken in [false, true] {
            let id = w.insert_static_batch(&cell).unwrap();
            assert_eq!((seen(&w), probes(&w)), (there.clone(), reached.clone()));
            if taken {
                w.replace_static_with_compound(cell.part_collider(7), &[])
                    .unwrap();
            }
            w.remove_static_batch(id).unwrap();
            assert!(seen(&w).is_empty());
            // Nothing is left to land on.
            let p = post(8).translation;
            let b = ball(&mut w, at(p[0].into(), 2.75, p[2].into()));
            run(&mut w, &jobs, 60);
            assert!(w.body_pose(b).unwrap().0 .0.y < 1.0);
            w.destroy_body(b).unwrap();
        }
    }
}

/// Parts that are backend colliders of their own (a height field), and a decomposition of two
/// hulls that is one part: taken, the backend and queries lose the whole part and no other.
#[test]
fn cooked_parts_can_be_taken() {
    let jobs = JobSystem::new(0);
    let tower = |x: f32| {
        let c = |i: u32, k: f32| if i & (1 << k as u32) == 0 { -0.3 } else { 0.3 };
        ConvexHull {
            vertices: (0..8u32)
                .map(|i| [x + c(i, 0.0), c(i, 1.0), c(i, 2.0)])
                .collect(),
            triangles: vec![
                [0, 2, 1],
                [1, 2, 3],
                [4, 5, 6],
                [5, 7, 6],
                [0, 1, 4],
                [1, 5, 4],
                [2, 6, 3],
                [3, 6, 7],
                [0, 4, 2],
                [2, 4, 6],
                [1, 3, 5],
                [3, 7, 5],
            ],
        }
    };
    let pair = CookedShape::Compound(vec![tower(-1.0), tower(1.0)]);
    let field = CookedShape::HeightField(HeightField {
        rows: 5,
        cols: 5,
        scale: [6.0, 1.0, 6.0],
        height_min: 0.0,
        height_step: 0.01,
        heights: vec![0; 25],
        holes: None,
        materials: None,
    });
    for (mut w, marked) in worlds_twice() {
        let cooked = |i, x, y| StaticBatchPart {
            shape: PartShape::Cooked(i),
            ..part([0.0; 3], [x, y, 0.0], 0)
        };
        let data = StaticBatchData {
            origin: [EDGE, 0.0, EDGE + 1000.0],
            shapes: [&pair, &field]
                .map(|s| encode(s, [0; 16]).unwrap())
                .to_vec(),
            parts: vec![
                cooked(0, -4.0, 1.0),
                cooked(0, 0.0, 1.0),
                cooked(0, 4.0, 1.0),
                cooked(1, -4.0, 0.0),
                cooked(1, 4.0, 0.0),
            ],
        };
        let mut cell = match w.region_grid() {
            Some(g) => PreparedStaticBatch::prepare(&data, Some(g)).unwrap(),
            None => PreparedStaticBatch::prepare_at(&data, w.origin()).unwrap(),
        };
        if marked {
            cell = cell.destructible();
        }
        w.insert_static_batch(&cell).unwrap();
        w.replace_static_with_compound(cell.part_collider(1), &[])
            .unwrap();
        w.replace_static_with_compound(cell.part_collider(4), &[])
            .unwrap();
        let left = [0, 2, 3].map(|i| cell.part_collider(i));
        assert_eq!(seen(&w), left.into_iter().collect());
        // Balls over both hulls of each tower, and beside them.
        let rests = [
            (-5.0, 1.5),
            (-3.0, 1.5),
            (-4.0, 0.2),
            (-0.7, -9.0),
            (1.3, -9.0),
            (3.0, 1.5),
            (5.0, 1.5),
            (6.5, -9.0),
        ];
        let balls = rests.map(|(x, _)| ball(&mut w, at(x, 1.7, 0.0)));
        run(&mut w, &jobs, 90);
        for (b, (x, y)) in balls.iter().zip(rests) {
            let got = w.body_pose(*b).unwrap().0 .0.y;
            let holds = (got - y).abs() < 0.02 || (y < -1.0 && got < -1.0);
            assert!(holds, "the ball over {x} is at {got}");
        }
    }
}

/// After a batch's first cut, or from the first in one marked destructible, a break wakes what lies by it and
/// nothing further off, and a world that slept steps what it woke.
#[test]
fn a_later_break_wakes_only_what_is_near() {
    let jobs = JobSystem::new(0);
    for (mut w, marked) in worlds_twice() {
        let tiles = (0..400)
            .map(|i| {
                let (x, z) = ((i % 20) as f32 - 9.5, (i / 20) as f32 - 9.5);
                part([0.5, 0.25, 0.5], [x, 0.0, z], 0)
            })
            .collect();
        let mut cell = batch(&w, at(0.0, 0.0, 0.0), tiles);
        if marked {
            cell = cell.destructible();
        }
        w.insert_static_batch(&cell).unwrap();
        if !marked {
            w.replace_static_with_compound(cell.part_collider(399), &[])
                .unwrap();
        }
        let (near, far) = (
            ball(&mut w, at(-9.5, 0.46, -9.5)),
            ball(&mut w, at(8.5, 0.46, 8.5)),
        );
        run(&mut w, &jobs, 90);
        assert_eq!(w.stats().sleeping, 2);
        w.replace_static_with_compound(cell.part_collider(0), &[])
            .unwrap();
        w.step(&jobs, DT);
        assert_eq!(w.is_sleeping(near), Some(false));
        assert_eq!(w.is_sleeping(far), Some(true));
        run(&mut w, &jobs, 30);
        assert!(w.body_pose(near).unwrap().0 .0.y < -0.5);
    }
}

/// Counts the warnings logged on a thread.
struct Warnings(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl tracing::Subscriber for Warnings {
    fn enabled(&self, m: &tracing::Metadata<'_>) -> bool {
        *m.level() == tracing::Level::WARN
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// A development build says once when a batch that nothing prepared is cut on the tick.
#[test]
fn an_unprepared_first_cut_is_logged_in_development() {
    let logged = |f: &mut dyn FnMut()| {
        let count = std::sync::Arc::default();
        tracing::subscriber::with_default(Warnings(std::sync::Arc::clone(&count)), f);
        count.load(std::sync::atomic::Ordering::Relaxed)
    };
    for prepared in [false, true] {
        for mut w in worlds() {
            // Over the edge, so on a grid two regions hold it.
            let tile = |x: f32| part([0.5, 0.25, 0.5], [x, 0.0, 0.0], 0);
            let cell = batch(
                &w,
                at(0.0, 0.0, 0.0),
                (-4..4).map(|x| tile(x as f32)).collect(),
            );
            if prepared {
                cell.prepare_part_removal();
            }
            w.insert_static_batch(&cell).unwrap();
            let mut cut = |i: u32| {
                logged(&mut || {
                    w.replace_static_with_compound(cell.part_collider(i), &[])
                        .unwrap();
                })
            };
            assert_eq!(cut(0), usize::from(cfg!(debug_assertions) && !prepared));
            assert_eq!(cut(1), 0);
        }
    }
}

/// Contacts begin and end by entity through a swap, a break and a freeze.
#[test]
fn contact_events_follow_the_chunks() {
    let jobs = JobSystem::new(0);
    for mut w in worlds() {
        let e = |i: u64| Entity::from_bits(1 << 32 | i).unwrap();
        let slab = w
            .create_body(&BodyDesc {
                entity: Some(e(1)),
                ..BodyDesc::fixed(at(0.0, 0.0, 0.0))
            })
            .unwrap();
        let whole = w
            .attach_collider(slab, &ColliderDesc::new(block(1.0, 0.25, 1.0)))
            .unwrap();
        let body = BodyDesc {
            entity: Some(e(2)),
            ..BodyDesc::dynamic(at(0.5, 0.45, 0.0))
        };
        let shape = [ColliderDesc::new(ShapeRef::Sphere { radius: 0.2 })];
        let on_top = w.create_bodies(&[(body, &shape[..])]).unwrap()[0].body;
        // How many more begins than ends the pair has had.
        let touching = |w: &mut PhysicsWorld, ticks: u32| {
            let mut n = 0;
            for _ in 0..ticks {
                w.step(&jobs, DT);
                for ev in w.events() {
                    n += match ev {
                        CollisionEvent::ContactBegin { .. } => 1,
                        CollisionEvent::ContactEnd { .. } => -1,
                        _ => 0,
                    };
                }
            }
            n
        };
        assert_eq!(touching(&mut w, 60), 1);
        let halves = [-0.5, 0.5].map(|x| ColliderDesc {
            local: moved(x, 0.0, 0.0),
            ..ColliderDesc::new(block(0.5, 0.25, 1.0))
        });
        let chunks = w.replace_static_with_compound(whole, &halves).unwrap();
        assert_eq!(touching(&mut w, 60), 0, "still touching after the swap");
        w.freeze_to_count(&[on_top], 0).unwrap();
        // Two statics do not touch: the contact ends with the freeze and is back after it.
        let frozen = touching(&mut w, 10);
        w.unfreeze_bodies(&[on_top], 1).unwrap();
        assert_eq!(frozen + touching(&mut w, 60), 0);
        w.remove_children(&chunks[1..]).unwrap();
        assert_eq!(touching(&mut w, 10), -1);
    }
}

/// The step passes over what lies between frozen bodies (PHYS-13b), and every bit and event is as if it looked at all of it, whatever is
/// frozen, let go, struck, given another collider or taken away.
#[cfg(feature = "test-faults")]
#[test]
fn what_lies_frozen_is_passed_over_without_a_trace() {
    let jobs = JobSystem::new(0);
    let play = |w: &mut PhysicsWorld, seed: u64| -> Vec<(u64, String)> {
        let mut rng = Rng::stream(seed, StreamId(13));
        let mut any = |n: usize| ((rng.f32() * n as f32) as usize).min(n - 1);
        floor(w);
        let mut all: Vec<BodyHandle> = Vec::new();
        for i in 0..90 {
            let [x, y, z] = [i % 6, i / 36, i / 6 % 6].map(|n| n as f64);
            let desc = BodyDesc {
                entity: Entity::from_bits(1 << 32 | (i as u64 + 1)),
                ..BodyDesc::dynamic(at(x * 0.55 - 1.5, 0.3 + y * 0.6, z * 0.55 - 1.5))
            };
            let b = w.create_body(&desc).unwrap();
            w.attach_collider(b, &ColliderDesc::new(block(0.25, 0.25, 0.25)))
                .unwrap();
            all.push(b);
        }
        let mut turns = Vec::new();
        for tick in 0..240 {
            if tick % 6 == 5 {
                let one = any(all.len());
                match any(5) {
                    0 => drop(w.freeze_to_count(&all, any(all.len())).unwrap()),
                    1 => drop(w.unfreeze_bodies(&all[one..], any(20)).unwrap()),
                    2 => w.destroy_body(all.swap_remove(one)).unwrap(),
                    3 => {
                        let top = ColliderDesc {
                            local: moved(0.0, 0.3, 0.0),
                            ..ColliderDesc::new(block(0.1, 0.1, 0.1))
                        };
                        w.attach_collider(all[one], &top).unwrap();
                    }
                    _ if !w.is_frozen(all[one]) => {
                        w.set_velocity(all[one], Vec3::new(4.0, 3.0, 1.0), Vec3::ZERO)
                            .unwrap();
                    }
                    _ => {}
                }
            }
            w.step(&jobs, DT);
            turns.push((w.state_hash(), format!("{:?}", w.events())));
        }
        turns
    };
    let mut told = 0;
    for seed in 0..12 {
        for (mut now, mut whole) in worlds().into_iter().zip(worlds()) {
            let now = play(&mut now, seed);
            let was = faults::set_all_pairs(true);
            let whole = play(&mut whole, seed);
            faults::set_all_pairs(was);
            let first = now.iter().zip(&whole).position(|(a, b)| a != b);
            assert_eq!(first, None, "seed {seed}");
            told += now.iter().filter(|(_, events)| events.len() > 2).count();
        }
    }
    assert!(told > 100, "{told}");
}

/// A joined train 200 m long goes over sills that hang up to 50 m from the middle of the static bodies they are on, turned any way, most of
/// them another region's. It looks only at those by the squares it comes to (PHYS-13b), and rides as if it looked at all.
#[cfg(feature = "test-faults")]
#[test]
fn a_long_group_finds_statics_that_reach_its_new_ground() {
    let jobs = JobSystem::new(0);
    let play = |seed: u64| -> Vec<(u64, String)> {
        let mut rng = Rng::stream(seed, StreamId(14));
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            regions: Some(RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap()),
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let on = |x: f64, y: f64, z: f64| WorldPos(DVec3::new(x, y, z));
        let ground = w
            .create_body(&BodyDesc::fixed(on(200.0, -0.5, 32.0)))
            .unwrap();
        w.attach_collider(ground, &ColliderDesc::new(block(500.0, 0.5, 8.0)))
            .unwrap();
        for i in 0..150 {
            let turn = Quat::from_axis_angle(Vec3::Y, std::f32::consts::TAU * rng.f32());
            let to = turn.rotate(Vec3::X);
            let arm = 10.0 + 40.0 * rng.f32();
            // The sill lies on the way, wherever its body does.
            let (x, z) = (-60.0 + 4.0 * f64::from(i), 32.0);
            let body = BodyDesc {
                rotation: turn,
                ..BodyDesc::fixed(on(
                    x - f64::from(arm * to.x),
                    0.0,
                    z - f64::from(arm * to.z),
                ))
            };
            let b = w.create_body(&body).unwrap();
            let sill = ColliderDesc {
                local: moved(arm, 0.0, 0.0),
                ..ColliderDesc::new(block(0.4, 0.05 + 0.1 * rng.f32(), 0.4))
            };
            w.attach_collider(b, &sill).unwrap();
        }
        let cars: Vec<BodyHandle> = (0..40)
            .map(|i| {
                let car = BodyDesc {
                    entity: Entity::from_bits(1 << 32 | (i + 1)),
                    ..BodyDesc::dynamic(on(-280.0 + 5.0 * i as f64, 0.5, 32.0))
                };
                let car = w.create_body(&car).unwrap();
                w.attach_collider(car, &ColliderDesc::new(ShapeRef::sphere(0.5)))
                    .unwrap();
                car
            })
            .collect();
        for two in cars.windows(2) {
            w.create_joint(&JointDesc {
                frame_a: moved(2.5, 0.0, 0.0),
                frame_b: moved(-2.5, 0.0, 0.0),
                ..JointDesc::new(two[0], Some(two[1]), JointKind::Spherical)
            })
            .unwrap();
        }
        let mut squares = BTreeSet::new();
        let turns = (0..500)
            .map(|_| {
                for car in &cars {
                    let down = w.body_velocity(*car).unwrap().0.y;
                    w.set_velocity(*car, Vec3::new(40.0, down, 0.0), Vec3::ZERO)
                        .unwrap();
                }
                w.step(&jobs, DT);
                squares.insert(w.stats().far_squares);
                (w.state_hash(), format!("{:?}", w.events()))
            })
            .collect();
        assert!(squares.len() > 1, "it never came to new ground");
        turns
    };
    for seed in 0..4 {
        let now = play(seed);
        let was = faults::set_all_pairs(true);
        let whole = play(seed);
        faults::set_all_pairs(was);
        let first = now.iter().zip(&whole).position(|(a, b)| a != b);
        assert_eq!(first, None, "seed {seed}");
    }
}
