//! PHYS-06b: static collider batches. A batch answers queries as its parts attached one by one
//! would, goes in and out of a world without work in its parts or in the batches already
//! loaded, and is seen from either side of a region seam.

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_format::{
    encode, encode_static_batch, ConvexHull, CookedShape, HeightField, BATCH_HEADER_LEN,
};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A seeded generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `[-r, r)`.
    fn range(&mut self, r: f32) -> f32 {
        ((self.next() >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * r
    }
}

fn tetra() -> Vec<u8> {
    let hull = CookedShape::Convex(ConvexHull {
        vertices: vec![
            [0.0, 0.0, 0.0],
            [1.5, 0.0, 0.0],
            [0.0, 1.5, 0.0],
            [0.0, 0.0, 1.5],
        ],
        triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    });
    encode(&hull, [0; 16]).unwrap()
}

fn field(n: u32) -> Vec<u8> {
    let mut heights = Vec::new();
    for r in 0..n {
        for c in 0..n {
            heights.push(((r * 37 + c * 11) % 200) as u16 * 40);
        }
    }
    let f = CookedShape::HeightField(HeightField {
        rows: n,
        cols: n,
        scale: [64.0, 1.0, 64.0],
        height_min: -2.0,
        height_step: 0.001,
        heights,
        holes: None,
        materials: None,
    });
    encode(&f, [0; 16]).unwrap()
}

fn unit_rotation(rng: &mut Rng) -> [f32; 4] {
    let q = [
        rng.range(1.0),
        rng.range(1.0),
        rng.range(1.0),
        rng.range(1.0) + 1.5,
    ];
    let n = (q.iter().map(|v| v * v).sum::<f32>()).sqrt();
    [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
}

/// `n` mixed parts (cuboids, capsules, balls, cylinders and hulls) spread over `spread` m.
fn mixed(origin: [f64; 3], n: usize, spread: f32, seed: u64) -> StaticBatchData {
    let mut rng = Rng(seed);
    let parts = (0..n)
        .map(|i| {
            let shape = match i % 5 {
                0 => PartShape::Cuboid([
                    0.2 + rng.range(0.1).abs() * 5.0,
                    0.2 + rng.range(0.1).abs() * 5.0,
                    0.2 + rng.range(0.1).abs() * 5.0,
                ]),
                1 => PartShape::Capsule {
                    half_height: 0.5,
                    radius: 0.3,
                },
                2 => PartShape::Ball(0.4),
                3 => PartShape::Cylinder {
                    half_height: 0.6,
                    radius: 0.35,
                },
                _ => PartShape::Cooked(0),
            };
            StaticBatchPart {
                shape,
                translation: [rng.range(spread), rng.range(4.0), rng.range(spread)],
                rotation: unit_rotation(&mut rng),
                material: (i % 3) as u16,
                layer: (i % 2) as u8,
                user_tag: 1000 + i as u32,
            }
        })
        .collect();
    StaticBatchData {
        origin,
        shapes: vec![tetra()],
        parts,
    }
}

fn world(origin: WorldPos) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        origin,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

/// The batch's parts attached one by one to a fixed body at the batch origin, in part order.
fn attach_loose(world: &mut PhysicsWorld, data: &StaticBatchData) -> Vec<ColliderHandle> {
    let [x, y, z] = data.origin;
    let body = world.create_body(&BodyDesc::fixed(wp(x, y, z))).unwrap();
    let shapes: Vec<CookedShapeRef> = data
        .shapes
        .iter()
        .map(|s| CookedShapeRef::decode(s).unwrap())
        .collect();
    data.parts
        .iter()
        .map(|p| {
            let shape = match p.shape {
                PartShape::Ball(r) => ShapeRef::Sphere { radius: r },
                PartShape::Cuboid([a, b, c]) => ShapeRef::cuboid(Vec3::new(a, b, c)),
                PartShape::Capsule {
                    half_height,
                    radius,
                } => ShapeRef::capsule(half_height, radius),
                PartShape::Cylinder {
                    half_height,
                    radius,
                } => ShapeRef::Cylinder {
                    half_height,
                    radius,
                },
                PartShape::Cooked(i) => ShapeRef::Cooked(shapes[i as usize].clone()),
            };
            let [qx, qy, qz, qw] = p.rotation;
            let [tx, ty, tz] = p.translation;
            let mut desc = ColliderDesc::new(shape);
            desc.local.translation = Vec3::new(tx, ty, tz);
            desc.local.rotation = Quat {
                x: qx,
                y: qy,
                z: qz,
                w: qw,
            };
            desc.material = PhysicsMaterialId(p.material);
            desc.layer = CollisionLayer::new(p.layer).unwrap();
            desc.user_tag = p.user_tag;
            world.attach_collider(body, &desc).unwrap()
        })
        .collect()
}

fn rays(seed: u64, n: usize, center: WorldPos, reach: f32) -> Vec<Ray> {
    let mut rng = Rng(seed);
    (0..n)
        .map(|_| {
            let from = center.offset(Vec3::new(
                rng.range(reach),
                rng.range(10.0) + 2.0,
                rng.range(reach),
            ));
            let to = center.offset(Vec3::new(
                rng.range(reach),
                rng.range(4.0),
                rng.range(reach),
            ));
            let d = to.relative_to(from);
            let len = d.length();
            Ray::new(from, d * (1.0 / len), len * 2.0)
        })
        .collect()
}

#[test]
fn batch_ray_hits_match_loose_colliders() {
    let data = mixed([10.0, 0.0, -5.0], 400, 40.0, 1);
    let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
    let mut a = world(WorldPos::ORIGIN);
    a.insert_static_batch(&batch).unwrap();
    let mut b = world(WorldPos::ORIGIN);
    let loose = attach_loose(&mut b, &data);
    let (qa, qb) = (a.query(), b.query());
    let filter = QueryFilter::default();
    let mut hits = 0;
    for ray in rays(2, 2_000, wp(10.0, 0.0, -5.0), 40.0) {
        let (ha, hb) = (qa.raycast(&ray, &filter), qb.raycast(&ray, &filter));
        match (ha, hb) {
            (None, None) => {}
            (Some(ha), Some(hb)) => {
                hits += 1;
                assert_ne!(ha.part, NO_PART);
                assert_eq!(hb.part, NO_PART);
                assert_eq!(loose[ha.part as usize], hb.collider, "{ray:?}");
                assert!((ha.distance - hb.distance).abs() < 1e-5, "{ha:?} {hb:?}");
                assert_eq!(ha.material, hb.material);
                assert_eq!(ha.user_tag, hb.user_tag);
                assert_eq!(ha.feature, hb.feature);
                assert_eq!(ha.entity, None);
                assert_eq!(ha.body, batch.body());
                assert_eq!(ha.collider, batch.part_collider(ha.part));
            }
            other => panic!("{ray:?}: {other:?}"),
        }
    }
    assert!(hits > 300, "{hits} hits");
    // A layer filter sees the same parts.
    let one = QueryFilter::default().layers(LayerMask::NONE.with(CollisionLayer::new(1).unwrap()));
    for ray in rays(3, 300, wp(10.0, 0.0, -5.0), 40.0) {
        let ha = qa.raycast(&ray, &one).map(|h| loose[h.part as usize]);
        let hb = qb.raycast(&ray, &one).map(|h| h.collider);
        assert_eq!(ha, hb);
    }
    // Overlaps and info name the batch's parts.
    let mut out = Vec::new();
    qa.overlap(
        &ShapeRef::Sphere { radius: 30.0 },
        wp(10.0, 0.0, -5.0),
        Quat::IDENTITY,
        &filter,
        &mut out,
    );
    assert!(out.len() > 50);
    assert!(out
        .iter()
        .all(|h| h.part != NO_PART && h.body == batch.body()));
    let info = qa.collider_info(batch.part_collider(7)).unwrap();
    assert_eq!(info.user_tag, 1007);
}

#[test]
fn insert_cost_does_not_grow_with_loaded_batches() {
    // The world's origin, and the one the batches are prepared for.
    let leaves_for = |loaded: usize, origin: WorldPos, prepared_at: WorldPos| {
        let mut w = world(origin);
        let near = |x: f64, z: f64| [origin.0.x + x, origin.0.y, origin.0.z + z];
        for i in 0..loaded {
            let b = PreparedStaticBatch::prepare_at(
                &mixed(near(i as f64 * 3.0, 0.0), 8, 1.0, i as u64),
                prepared_at,
            )
            .unwrap();
            w.insert_static_batch(&b).unwrap();
        }
        let q = w.query();
        let next =
            PreparedStaticBatch::prepare_at(&mixed(near(0.0, 50.0), 5_000, 60.0, 99), prepared_at)
                .unwrap();
        let before = euc_physics::faults::tree_leaves_built();
        let id = w.insert_static_batch(&next).unwrap();
        let after_query = w.query();
        let built = euc_physics::faults::tree_leaves_built() - before;
        assert!(!Arc::ptr_eq(&q, &after_query));
        let before = euc_physics::faults::tree_leaves_built();
        w.remove_static_batch(id).unwrap();
        w.query();
        (built, euc_physics::faults::tree_leaves_built() - before)
    };
    // A world without a grid at the default origin, and one off it (PHYS-51).
    for origin in [WorldPos::ORIGIN, wp(4_000.5, -20.25, 9_000.125)] {
        let one = leaves_for(1, origin, origin);
        let many = leaves_for(500, origin, origin);
        assert_eq!(one, many, "{origin:?}");
        // One leaf for the batch; the remove builds none.
        assert_eq!(one, (1, 0), "{origin:?}");
    }
    // Prepared for another origin, the batch's 5,000 parts are moved on insert.
    let moved = leaves_for(1, wp(4_000.5, -20.25, 9_000.125), WorldPos::ORIGIN);
    assert_eq!(moved, (5_001, 0));
}

/// PHYS-51: a batch prepared for a world's origin answers as its parts attached one by one do,
/// names them by the same handles as a batch prepared for the default origin, and goes into a
/// world at any origin.
#[test]
fn a_batch_prepared_for_a_far_origin_matches_loose_colliders() {
    let origin = wp(1_500.5, -20.25, 3_000.125);
    let at = wp(1_510.0, -20.0, 2_995.0);
    let data = mixed([at.0.x, at.0.y, at.0.z], 400, 40.0, 1);
    let batch = PreparedStaticBatch::prepare_at(&data, origin).unwrap();
    let default = PreparedStaticBatch::prepare(&data, None).unwrap();
    assert_eq!(batch.body(), default.body());
    assert_eq!(batch.part_collider(7), default.part_collider(7));
    let ((lo, hi), (dlo, dhi)) = (batch.bounds(), default.bounds());
    // The default origin is 3.4 km away, where an `f32` step is about 0.25 mm.
    assert!(lo.relative_to(dlo).length() < 1e-3 && hi.relative_to(dhi).length() < 1e-3);

    let mut a = world(origin);
    a.insert_static_batch(&batch).unwrap();
    assert!(
        a.insert_static_batch(&default).is_err(),
        "the same parts twice"
    );
    let mut b = world(origin);
    let loose = attach_loose(&mut b, &data);
    // Prepared for the default origin: moved, so it answers to within the coarser steps.
    let mut c = world(origin);
    c.insert_static_batch(&default).unwrap();
    // And the other way about: prepared for the far origin, in a world at the default one.
    let mut d = world(WorldPos::ORIGIN);
    d.insert_static_batch(&batch).unwrap();
    let (qa, qb, qc, qd) = (a.query(), b.query(), c.query(), d.query());
    let filter = QueryFilter::default();
    let (mut hits, mut moved_apart) = (0, 0);
    for ray in rays(2, 2_000, at, 40.0) {
        let (ha, hb) = (qa.raycast(&ray, &filter), qb.raycast(&ray, &filter));
        match (&ha, &hb) {
            (None, None) => {}
            (Some(ha), Some(hb)) => {
                hits += 1;
                assert_eq!(loose[ha.part as usize], hb.collider, "{ray:?}");
                assert!((ha.distance - hb.distance).abs() < 1e-5, "{ha:?} {hb:?}");
            }
            other => panic!("{ray:?}: {other:?}"),
        }
        // The coarser steps turn a few grazing rays; the rest hit the same part.
        for other in [qc.raycast(&ray, &filter), qd.raycast(&ray, &filter)] {
            if other.map(|h| h.part) != ha.map(|h| h.part) {
                moved_apart += 1;
            }
        }
    }
    assert!(hits > 300, "{hits} hits");
    assert!(moved_apart < 20, "{moved_apart} of 4,000 rays");
    let nowhere = WorldPos(DVec3::new(f64::NAN, 0.0, 0.0));
    assert!(PreparedStaticBatch::prepare_at(&data, nowhere).is_err());
}

#[test]
fn remove_restores_the_world() {
    let mut w = world(WorldPos::ORIGIN);
    let floor = w.create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0))).unwrap();
    w.attach_collider(
        floor,
        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(50.0, 0.5, 50.0))),
    )
    .unwrap();
    let ball = w
        .create_body(&BodyDesc::dynamic(wp(0.0, 3.0, 0.0)))
        .unwrap();
    w.attach_collider(ball, &ColliderDesc::new(ShapeRef::Sphere { radius: 0.5 }))
        .unwrap();
    let filter = QueryFilter::default();
    let all = |w: &PhysicsWorld| {
        let q = w.query();
        rays(5, 500, WorldPos::ORIGIN, 30.0)
            .iter()
            .map(|r| q.raycast(r, &filter))
            .collect::<Vec<_>>()
    };
    w.take_geometry_changes();
    let hash = w.state_hash();
    let before = all(&w);
    let batch = PreparedStaticBatch::prepare(&mixed([0.0, 0.0, 0.0], 300, 25.0, 4), None).unwrap();
    let id = w.insert_static_batch(&batch).unwrap();
    assert_eq!(w.static_batches(), 1);
    assert_ne!(all(&w), before);
    let changes = w.take_geometry_changes();
    assert_eq!(changes.len(), 1);
    w.remove_static_batch(id).unwrap();
    assert_eq!(w.static_batches(), 0);
    assert_eq!(w.state_hash(), hash);
    assert_eq!(all(&w), before);
    assert_eq!(w.take_geometry_changes().len(), 1);
    assert!(w.remove_static_batch(id).is_err());
    // The same batch twice is refused.
    w.insert_static_batch(&batch).unwrap();
    assert!(w.insert_static_batch(&batch).is_err());
}

#[test]
fn snapshot_restore_brings_batches_back() {
    let mut w = world(WorldPos::ORIGIN);
    let filter = QueryFilter::default();
    let snap = w.snapshot();
    let batch = PreparedStaticBatch::prepare(&mixed([0.0, 0.0, 0.0], 50, 10.0, 6), None).unwrap();
    w.insert_static_batch(&batch).unwrap();
    let ray = Ray::new(wp(0.0, 30.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 100.0);
    let with = w.query().raycast(&ray, &filter);
    let full = w.snapshot();
    w.restore(&snap).unwrap();
    assert_eq!(w.static_batches(), 0);
    assert_eq!(w.query().raycast(&ray, &filter), None);
    w.restore(&full).unwrap();
    assert_eq!(w.static_batches(), 1);
    assert_eq!(w.query().raycast(&ray, &filter), with);
}

#[test]
fn heightfield_tile_batch_matches_attached_heightfield() {
    let bytes = field(64);
    let data = StaticBatchData {
        origin: [100.0, 0.0, 100.0],
        shapes: vec![bytes.clone()],
        parts: vec![StaticBatchPart {
            shape: PartShape::Cooked(0),
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 2,
            layer: 0,
            user_tag: 7,
        }],
    };
    let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
    let mut a = world(WorldPos::ORIGIN);
    a.insert_static_batch(&batch).unwrap();
    let mut b = world(WorldPos::ORIGIN);
    attach_loose(&mut b, &data);
    let (qa, qb) = (a.query(), b.query());
    let filter = QueryFilter::default();
    let mut rng = Rng(8);
    for _ in 0..1_000 {
        let from = wp(
            100.0 + f64::from(rng.range(24.0)),
            20.0,
            100.0 + f64::from(rng.range(24.0)),
        );
        let ray = Ray::new(from, Vec3::new(rng.range(0.3), -1.0, rng.range(0.3)), 60.0);
        let (ha, hb) = (qa.raycast(&ray, &filter), qb.raycast(&ray, &filter));
        let (Some(ha), Some(hb)) = (ha, hb) else {
            panic!("{ray:?}: {ha:?} {hb:?}");
        };
        assert!((ha.distance - hb.distance).abs() < 1e-5);
        assert_eq!(ha.feature, hb.feature);
        assert_eq!(
            (ha.material, ha.user_tag, ha.part),
            (hb.material, hb.user_tag, 0)
        );
    }
    // A ball dropped on the tile rests on it.
    let ball = a
        .create_body(&BodyDesc::dynamic(wp(100.0, 5.0, 100.0)))
        .unwrap();
    a.attach_collider(ball, &ColliderDesc::new(ShapeRef::Sphere { radius: 0.5 }))
        .unwrap();
    let jobs = JobSystem::new(0);
    for _ in 0..240 {
        a.step(&jobs, 1.0 / 60.0);
    }
    let (at, _) = a.body_pose(ball).unwrap();
    assert!(at.0.y > -3.0 && at.0.y < 3.0, "{at:?}");
}

/// A batch measured from its region's origin, at a corner where four of the widest regions
/// meet, goes into all four, and stops a ray that starts in each (PHYS-62).
#[test]
fn a_batch_in_the_widest_regions_corner_goes_in() {
    let size = RegionGrid::MAX_SIZE_M;
    let grid = RegionGrid::new(WorldPos::ORIGIN, size).unwrap();
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        regions: Some(grid),
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let origin = grid.origin(grid.region_of(wp(1.0, 0.0, 1.0))).0;
    let near = (size / 2.0 - 10.0) as f32;
    let data = StaticBatchData {
        origin: [origin.x, origin.y, origin.z],
        shapes: Vec::new(),
        parts: vec![StaticBatchPart {
            shape: PartShape::Cuboid([5.0, 5.0, 5.0]),
            translation: [near, 0.0, near],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 0,
            layer: 0,
            user_tag: 7,
        }],
    };
    let batch = PreparedStaticBatch::prepare(&data, Some(&grid)).unwrap();
    w.insert_static_batch(&batch).unwrap();
    assert_eq!(w.regions().count(), 4);
    let middle = wp(size - 10.0, 0.0, size - 10.0);
    for (x, z) in [(-40.0, -40.0), (-40.0, 40.0), (40.0, -40.0), (40.0, 40.0)] {
        let from = wp(middle.0.x + x, 0.0, middle.0.z + z);
        let dir = middle.relative_to(from).normalize_or_zero();
        let hit = w
            .query()
            .raycast(&Ray::new(from, dir, 100.0), &QueryFilter::default());
        assert_eq!(hit.map(|h| h.user_tag), Some(7), "from {x}, {z}");
    }
}

#[test]
fn seam_batch_is_seen_from_the_neighbour() {
    let grid = RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap();
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        regions: Some(grid),
        gravity: Vec3::ZERO,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    // A wall from x = 250 to x = 262: home region (0, 0), 6 m into region (1, 0).
    let data = StaticBatchData {
        origin: [250.0, 1.0, 100.0],
        shapes: Vec::new(),
        parts: vec![StaticBatchPart {
            shape: PartShape::Cuboid([6.0, 5.0, 20.0]),
            translation: [6.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 0,
            layer: 0,
            user_tag: 0,
        }],
    };
    let batch = PreparedStaticBatch::prepare(&data, Some(&grid)).unwrap();
    assert!(PreparedStaticBatch::prepare(&data, None)
        .and_then(|b| w.insert_static_batch(&b))
        .is_err());
    w.insert_static_batch(&batch).unwrap();
    assert_eq!(w.static_batches(), 1);
    let filter = QueryFilter::default();
    let q = w.query();
    let from_east = q
        .raycast(
            &Ray::new(wp(300.0, 1.0, 100.0), Vec3::new(-1.0, 0.0, 0.0), 100.0),
            &filter,
        )
        .unwrap();
    assert!(
        (from_east.position.0.x - 262.0).abs() < 1e-3,
        "{from_east:?}"
    );
    assert_eq!(from_east.body, batch.body());
    let from_west = q
        .raycast(
            &Ray::new(wp(200.0, 1.0, 100.0), Vec3::new(1.0, 0.0, 0.0), 100.0),
            &filter,
        )
        .unwrap();
    assert!(
        (from_west.position.0.x - 250.0).abs() < 1e-3,
        "{from_west:?}"
    );
    // Bodies on both sides of the seam are stopped by it.
    let east = w
        .create_body(&BodyDesc::dynamic(wp(270.0, 1.0, 100.0)))
        .unwrap();
    w.attach_collider(east, &ColliderDesc::new(ShapeRef::Sphere { radius: 0.5 }))
        .unwrap();
    w.set_velocity(east, Vec3::new(-8.0, 0.0, 0.0), Vec3::ZERO)
        .unwrap();
    let west = w
        .create_body(&BodyDesc::dynamic(wp(240.0, 1.0, 100.0)))
        .unwrap();
    w.attach_collider(west, &ColliderDesc::new(ShapeRef::Sphere { radius: 0.5 }))
        .unwrap();
    w.set_velocity(west, Vec3::new(8.0, 0.0, 0.0), Vec3::ZERO)
        .unwrap();
    let jobs = JobSystem::new(0);
    for _ in 0..120 {
        w.step(&jobs, 1.0 / 60.0);
    }
    let (e, _) = w.body_pose(east).unwrap();
    let (wb, _) = w.body_pose(west).unwrap();
    assert!(e.0.x > 262.0, "{e:?}");
    assert!(wb.0.x < 250.0, "{wb:?}");
    // A batch past its home region's margin is refused.
    let far = StaticBatchData {
        origin: [100.0, 0.0, 100.0],
        parts: vec![StaticBatchPart {
            translation: [250.0, 0.0, 0.0],
            ..data.parts[0]
        }],
        shapes: Vec::new(),
    };
    assert!(PreparedStaticBatch::prepare(&far, Some(&grid)).is_err());
}

#[test]
fn prepare_is_deterministic() {
    let data = mixed([5.0, 0.0, 5.0], 2_000, 50.0, 11);
    let key = |b: &PreparedStaticBatch| {
        let w = {
            let mut w = world(WorldPos::ORIGIN);
            w.insert_static_batch(b).unwrap();
            w
        };
        let q = w.query();
        let filter = QueryFilter::default();
        let hits: Vec<_> = rays(12, 300, wp(5.0, 0.0, 5.0), 50.0)
            .iter()
            .map(|r| q.raycast(r, &filter))
            .collect();
        (b.body(), b.bounds(), b.memory_bytes(), format!("{hits:?}"))
    };
    let here = key(&PreparedStaticBatch::prepare(&data, None).unwrap());
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let data = data.clone();
            std::thread::spawn(move || PreparedStaticBatch::prepare(&data, None).unwrap())
        })
        .collect();
    for t in threads {
        assert_eq!(key(&t.join().unwrap()), here);
    }
}

#[test]
fn hostile_batch_bytes_are_an_error() {
    let data = mixed([0.0, 0.0, 0.0], 20, 5.0, 13);
    let bytes = encode_static_batch(&data).unwrap();
    for cut in [0, 10, BATCH_HEADER_LEN, bytes.len() - 1] {
        assert!(euc_physics_format::decode_static_batch(&bytes[..cut]).is_err());
    }
    let mut wrong = bytes.clone();
    *wrong.last_mut().unwrap() ^= 1;
    assert!(euc_physics_format::decode_static_batch(&wrong).is_err());
    // A shape index past the table, a bad layer and a zero rotation are refused at prepare.
    let mut bad = data.clone();
    bad.parts[0].shape = PartShape::Cooked(9);
    assert!(PreparedStaticBatch::prepare(&bad, None).is_err());
    let mut bad = data.clone();
    bad.parts[0].rotation = [0.0; 4];
    assert!(PreparedStaticBatch::prepare(&bad, None).is_err());
    let mut bad = data.clone();
    bad.shapes[0] = vec![1, 2, 3];
    assert!(PreparedStaticBatch::prepare(&bad, None).is_err());
    let mut bad = data;
    bad.origin[0] = f64::NAN;
    assert!(PreparedStaticBatch::prepare(&bad, None).is_err());
}

#[test]
fn mover_and_sweeps_match_loose_colliders() {
    let data = mixed([0.0, 0.0, 0.0], 300, 20.0, 21);
    let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
    let mut a = world(WorldPos::ORIGIN);
    a.insert_static_batch(&batch).unwrap();
    let mut b = world(WorldPos::ORIGIN);
    let loose = attach_loose(&mut b, &data);
    let (qa, qb) = (a.query(), b.query());
    let filter = QueryFilter::default();
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let mut rng = Rng(22);
    let mut hits = 0;
    for _ in 0..200 {
        let from = wp(f64::from(rng.range(18.0)), 6.0, f64::from(rng.range(18.0)));
        let step = Vec3::new(rng.range(2.0), -3.0, rng.range(2.0));
        let ma = move_and_slide(&qa, &shape, from, step, &settings, &filter);
        let mb = move_and_slide(&qb, &shape, from, step, &settings, &filter);
        assert!(ma.position.distance(mb.position) < 1e-4, "{ma:?} {mb:?}");
        let s = ShapeRef::Sphere { radius: 0.3 };
        let sa = qa.sweep(
            &s,
            from,
            Quat::IDENTITY,
            Vec3::new(0.0, -1.0, 0.0),
            20.0,
            &filter,
        );
        let sb = qb.sweep(
            &s,
            from,
            Quat::IDENTITY,
            Vec3::new(0.0, -1.0, 0.0),
            20.0,
            &filter,
        );
        match (sa, sb) {
            (Some(sa), Some(sb)) => {
                hits += 1;
                assert_eq!(loose[sa.part as usize], sb.collider);
                assert!((sa.distance - sb.distance).abs() < 1e-4, "{sa:?} {sb:?}");
            }
            (None, None) => {}
            other => panic!("{other:?}"),
        }
    }
    assert!(hits > 20, "{hits} sweep hits");
}

/// `query_statics` (PHYS-88) answers for loose statics and batches as `query` does with no body
/// in the way, sees no body that moves, and is kept while only bodies move, with or without
/// regions. `query` builds one tree of the bodies for each change it is asked after.
#[test]
fn the_statics_snapshot_leaves_out_bodies_and_outlives_their_moves() {
    let data = mixed([10.0, 0.0, -5.0], 300, 30.0, 7);
    for regions in [None, Some(RegionGrid::new(WorldPos::ORIGIN, 64.0).unwrap())] {
        let batch = PreparedStaticBatch::prepare(&data, regions.as_ref()).unwrap();
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            regions,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let id = w.insert_static_batch(&batch).unwrap();
        let wall = w.create_body(&BodyDesc::fixed(wp(0.0, 1.0, 40.0))).unwrap();
        let shape = ColliderDesc::new(ShapeRef::cuboid(Vec3::new(3.0, 3.0, 0.1)));
        w.attach_collider(wall, &shape).unwrap();
        let filter = QueryFilter::default();
        let rays = rays(3, 500, wp(10.0, 0.0, -5.0), 30.0);
        let level = |q: &SceneQuery| -> Vec<Option<RayHit>> {
            rays.iter().map(|r| q.raycast(r, &filter)).collect()
        };
        // With no body about, both answer alike.
        let statics = w.query_statics();
        let all = level(&w.query());
        assert!(all.iter().flatten().count() > 20, "the rays meet the level");
        assert_eq!(level(&statics), all);
        // A body in front of the wall: `query` meets it, this meets the wall.
        let body = w
            .create_body(&BodyDesc::kinematic(wp(0.0, 1.0, 42.0)))
            .unwrap();
        let ball = ColliderDesc::new(ShapeRef::sphere(0.5));
        let ball = w.attach_collider(body, &ball).unwrap();
        let ray = Ray::new(wp(0.0, 1.0, 45.0), Vec3::new(0.0, 0.0, -1.0), 10.0);
        let met = |q: &SceneQuery| q.raycast(&ray, &filter).map(|h| h.collider);
        assert_eq!(met(&w.query()), Some(ball));
        let kept = w.query_statics();
        assert!(met(&kept).is_some_and(|c| c != ball));
        let before = w.body_tree_builds();
        for i in 0..10 {
            let to = wp(0.1 * f64::from(i), 1.0, 42.0);
            w.teleport_body(body, to, Quat::IDENTITY).unwrap();
            assert_eq!(level(&w.query_statics()), all);
        }
        assert_eq!(w.body_tree_builds(), before, "no tree of bodies for these");
        w.query();
        w.query();
        assert_eq!(w.body_tree_builds(), before + 1, "one for the last move");
        // The level changes: the wall goes, then the batch.
        w.destroy_body(wall).unwrap();
        assert_eq!(met(&w.query_statics()), None);
        assert!(met(&kept).is_some(), "a snapshot keeps what it saw");
        w.remove_static_batch(id).unwrap();
        assert!(level(&w.query_statics()).iter().all(Option::is_none));
    }
}
