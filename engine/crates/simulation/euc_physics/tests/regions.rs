//! PHYS-06a: the region grid. A world built with a [`RegionGrid`] keeps each region's bodies in
//! that region's own backend world and `f32` frame; a world built without one is the world it
//! was before regions, bit for bit.

use euc_kernel::{JobMode, JobSystem};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// FNV-1a over bytes.
fn fnv(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A seeded generator for test points (SplitMix64).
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
    fn range(&mut self, r: f64) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64 * 2.0 * r - r
    }
}

/// The determinism test's pile: boxes and balls on a floor, a plank hinged to the world and a
/// kinematic sweeper.
fn pile() -> (PhysicsWorld, BodyHandle) {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        // The backend's step, whose bits these are.
        in_house_detection: false,
        in_house_step: false,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let ground = world
        .create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0)))
        .unwrap();
    world
        .attach_collider(
            ground,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(30.0, 0.5, 30.0))),
        )
        .unwrap();
    for i in 0..40u32 {
        let x = f64::from(i % 5) * 1.05 - 2.0;
        let y = 0.6 + f64::from(i / 5) * 1.1;
        let z = f64::from(i % 3) * 0.3;
        let body = world
            .create_body(&BodyDesc {
                rotation: Quat::from_axis_angle(Vec3::Y, i as f32 * 0.1),
                ..BodyDesc::dynamic(wp(x, y, z))
            })
            .unwrap();
        let shape = match i % 4 {
            0 => ShapeRef::sphere(0.45),
            1 => ShapeRef::capsule(0.2, 0.3),
            _ => ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5)),
        };
        world
            .attach_collider(body, &ColliderDesc::new(shape))
            .unwrap();
    }
    let plank = world
        .create_body(&BodyDesc::dynamic(wp(6.0, 2.0, 0.0)))
        .unwrap();
    world
        .attach_collider(
            plank,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.5, 0.1, 0.4))),
        )
        .unwrap();
    world
        .create_joint(&JointDesc {
            frame_a: Transform {
                translation: Vec3::new(-1.5, 0.0, 0.0),
                ..Transform::IDENTITY
            },
            frame_b: Transform {
                translation: Vec3::new(4.5, 2.0, 0.0),
                ..Transform::IDENTITY
            },
            ..JointDesc::new(
                plank,
                None,
                JointKind::Revolute {
                    axis: Vec3::Z,
                    limits: None,
                },
            )
        })
        .unwrap();
    let mover = world
        .create_body(&BodyDesc::kinematic(wp(-8.0, 0.6, 0.0)))
        .unwrap();
    world
        .attach_collider(mover, &ColliderDesc::new(ShapeRef::capsule(0.5, 0.5)))
        .unwrap();
    (world, mover)
}

/// What a run of the pile came to: the state hashes of 200 ticks folded, the last state hash, and
/// the length and hash of the MPSN bytes of a full snapshot and of a moving-bodies snapshot.
type PileRun = (u64, u64, (usize, u64), (usize, u64));

/// This scene on the code before PHYS-06a (main at 34833eb).
const BEFORE_PHYS_57: PileRun = (
    0x415a_fc10_59ca_6776,
    0x2d35_6141_1334_837b,
    (4179, 0xaeb2_d5dd_b103_d364),
    (4084, 0xac53_49be_edbd_f669),
);

/// And since PHYS-57, which drops some contacts between boxes and balls that fall past each
/// other's edges at more than 1.2 m/s. With that one change off the step still gives the values
/// above, so nothing else has moved.
const NOW: PileRun = (
    0x4a40_3712_f15b_7cf1,
    0x15fb_f1c5_7110_b079,
    (4179, 0x872f_82ad_11a4_2a52),
    (4084, 0xa13a_61b3_aead_99ff),
);

#[test]
fn no_grid_world_is_unchanged() {
    for (kept, golden) in [(true, BEFORE_PHYS_57), (false, NOW)] {
        let was = faults::set_unreached_kept(kept);
        let run = pile_run();
        faults::set_unreached_kept(was);
        assert_eq!(run, golden, "with every speculative contact kept: {kept}");
    }
}

fn pile_run() -> PileRun {
    let (mut world, mover) = pile();
    let jobs = JobSystem::new(0);
    let mut fold = 0u64;
    for t in 0..200u32 {
        world
            .set_kinematic_target(
                mover,
                wp(-8.0 + f64::from(t) * 0.05, 0.6, 0.0),
                Quat::IDENTITY,
            )
            .unwrap();
        world.step(&jobs, 1.0 / 60.0);
        fold = fold.rotate_left(7) ^ world.state_hash();
    }
    let full = world.snapshot().to_bytes();
    assert_eq!(
        u16::from_le_bytes([full[4], full[5]]),
        1,
        "written as version 1"
    );
    let moving = world
        .snapshot_filtered(&PhysicsSnapshotFilter::moving())
        .unwrap()
        .to_bytes();
    assert_eq!(world.region_grid(), None);
    assert_eq!(world.regions().collect::<Vec<_>>(), [RegionId::ZERO]);
    assert_eq!(world.body_region(mover), Some(RegionId::ZERO));
    let stats = world.stats();
    assert_eq!((stats.regions, stats.beyond_margin), (1, 0));
    let sized = |bytes: &[u8]| (bytes.len(), fnv(bytes));
    (fold, world.state_hash(), sized(&full), sized(&moving))
}

#[test]
fn region_of_and_origin_round_trip() {
    let grid = RegionGrid::new(wp(-1000.0, 12.0, 512.0), 2048.0).unwrap();
    let inside = |p: WorldPos, r: RegionId| {
        let (min, max) = grid.bounds(r);
        min.0.x <= p.0.x && p.0.x < max.0.x && min.0.z <= p.0.z && p.0.z < max.0.z
    };
    let mut rng = Rng(7);
    let mut points: Vec<WorldPos> = (0..10_000)
        .map(|_| wp(rng.range(200_000.0), rng.range(500.0), rng.range(200_000.0)))
        .collect();
    // Edges and corners, and the doubles either side of them.
    for i in -100..100 {
        let edge_x = -1000.0 + f64::from(i) * 2048.0;
        let edge_z = 512.0 + f64::from(i) * 2048.0;
        for dx in [edge_x.next_down(), edge_x, edge_x.next_up()] {
            for dz in [edge_z.next_down(), edge_z, edge_z.next_up()] {
                points.push(wp(dx, 0.0, dz));
            }
        }
    }
    for p in points {
        let r = grid.region_of(p);
        assert!(inside(p, r), "{p:?} is outside its region {r:?}");
        assert_eq!(grid.region_of(grid.origin(r)), r);
        let o = grid.origin(r);
        assert_eq!(o.0.y, 12.0);
        assert_eq!(o.0.x.fract(), 0.0, "a whole-metre origin");
    }
    // A point on an edge goes to the region on its +x and +z side.
    assert_eq!(
        grid.region_of(wp(-1000.0 + 2048.0, 0.0, 512.0)),
        RegionId { x: 1, z: 0 }
    );
    assert_eq!(grid.region_of(wp(-1000.0, 0.0, 512.0)), RegionId::ZERO);
    assert_eq!(
        grid.region_of(wp(-1000.5, 0.0, 511.0)),
        RegionId { x: -1, z: -1 }
    );
}

#[test]
fn grid_refuses_bad_sizes() {
    for size in [
        2048.5,
        0.5,
        0.0,
        -2048.0,
        f64::NAN,
        f64::INFINITY,
        2817.0,
        8064.0,
        16_384.0,
    ] {
        assert!(
            matches!(
                RegionGrid::new(WorldPos::ORIGIN, size),
                Err(PhysicsError::InvalidDesc(_))
            ),
            "size {size}"
        );
    }
    assert!(RegionGrid::new(WorldPos::ORIGIN, RegionGrid::MAX_SIZE_M).is_ok());
    assert!(RegionGrid::new(wp(f64::NAN, 0.0, 0.0), 2048.0).is_err());
    // A description holding a bad grid is refused too.
    let desc = PhysicsWorldDesc {
        regions: Some(RegionGrid {
            anchor: WorldPos::ORIGIN,
            size_m: 100.5,
        }),
        ..PhysicsWorldDesc::default()
    };
    assert!(PhysicsWorld::new(desc).is_err());
    // The setting's size gives a grid.
    let desc = PhysicsWorldDesc::default();
    assert_eq!(desc.grid_at(WorldPos::ORIGIN).unwrap().size_m, 2048.0);
}

/// Bodies in the corners of the widest region, out to the margin and 3,400 m up and down, are
/// made, moved, restored and found by a query (PHYS-62).
#[test]
fn bodies_reach_every_corner_of_the_widest_region() {
    let mut world = PhysicsWorld::new(grid_desc(RegionGrid::MAX_SIZE_M)).unwrap();
    let grid = *world.region_grid().unwrap();
    let home = grid.region_of(wp(150_000.0, 0.0, -150_000.0));
    let origin = grid.origin(home);
    let half = RegionGrid::MAX_SIZE_M / 2.0;
    for (sx, sz) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
        for y in [-3_400.0, 0.0, 3_400.0] {
            let at = |out: f64| {
                wp(
                    origin.0.x + sx * (half + out),
                    origin.0.y + y,
                    origin.0.z + sz * (half + out),
                )
            };
            let desc = BodyDesc {
                kind: BodyKind::Kinematic,
                ..BodyDesc::dynamic(at(-1.0))
            };
            let body = world.create_body(&desc).unwrap();
            world
                .attach_collider(body, &ColliderDesc::new(ShapeRef::sphere(0.5)))
                .unwrap();
            assert_eq!(world.body_region(body), Some(home));
            world
                .set_kinematic_target(body, at(63.0), Quat::IDENTITY)
                .unwrap();
            let bytes = world.snapshot();
            world.restore(&bytes).unwrap();
            let above = at(-1.0).offset(Vec3::new(0.0, 10.0, 0.0));
            let ray = Ray::new(above, Vec3::new(0.0, -1.0, 0.0), 20.0);
            let hit = world.query().raycast(&ray, &QueryFilter::default());
            assert!((hit.unwrap().distance - 9.5).abs() < 1e-2);
            world.destroy_body(body).unwrap();
        }
    }
}

fn grid_desc(size: f64) -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        regions: Some(RegionGrid::new(WorldPos::ORIGIN, size).unwrap()),
        ..PhysicsWorldDesc::default()
    }
}

#[test]
fn bodies_go_to_the_region_holding_them() {
    let mut world = PhysicsWorld::new(grid_desc(2048.0)).unwrap();
    let grid = *world.region_grid().unwrap();
    let mut placed = Vec::new();
    for dx in -1..=1 {
        for dz in -1..=1 {
            let p = wp(
                150_000.123_456_789 + f64::from(dx) * 2048.0,
                3.25,
                -150_000.987_654_321 + f64::from(dz) * 2048.0,
            );
            let body = world.create_body(&BodyDesc::dynamic(p)).unwrap();
            world
                .attach_collider(body, &ColliderDesc::new(ShapeRef::sphere(0.5)))
                .unwrap();
            placed.push((body, p));
        }
    }
    assert_eq!(world.regions().count(), 9);
    let ids: Vec<RegionId> = world.regions().collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "ascending");
    for (body, p) in placed {
        let r = world.body_region(body).unwrap();
        assert_eq!(r, grid.region_of(p));
        let origin = grid.origin(r);
        let (pose, _) = world.body_pose(body).unwrap();
        // Exactly the f32 offset from the region's origin, back in f64.
        assert_eq!(pose, origin.offset(p.relative_to(origin)));
        assert!((pose.0.x - p.0.x).abs() < 1e-3 && (pose.0.z - p.0.z).abs() < 1e-3);
    }
    let stats = world.stats();
    assert_eq!(
        (stats.regions, stats.dynamic, stats.beyond_margin),
        (9, 9, 0)
    );
    // A joint brings its second body into the first's region (PHYS-06e).
    let bodies = world.bodies();
    let home = world.body_region(bodies[0]);
    assert_ne!(home, world.body_region(bodies[1]));
    world
        .create_joint(&JointDesc::new(
            bodies[0],
            Some(bodies[1]),
            JointKind::Distance { max: 5_000.0 },
        ))
        .unwrap();
    assert_eq!(world.body_region(bodies[1]), home);
}

/// 16 regions, 150 km out: a floor and a stack of `per_region` boxes and balls per region, and
/// a kinematic paddle in every other one. With 61 a region it is 1,000 bodies.
fn crowd(per_region: u32) -> (PhysicsWorld, Vec<BodyHandle>) {
    let mut world = PhysicsWorld::new(grid_desc(512.0)).unwrap();
    let mut paddles = Vec::new();
    for rx in 0..4 {
        for rz in 0..4 {
            let cx = 150_000.0 + f64::from(rx) * 512.0 + 256.0;
            let cz = 150_000.0 + f64::from(rz) * 512.0 + 256.0;
            let floor = world
                .create_body(&BodyDesc::fixed(wp(cx, -0.5, cz)))
                .unwrap();
            world
                .attach_collider(
                    floor,
                    &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0))),
                )
                .unwrap();
            for i in 0..per_region {
                let p = wp(
                    cx + f64::from(i % 4) * 1.1 - 1.6,
                    0.6 + f64::from(i / 8) * 1.05,
                    cz + f64::from((i / 4) % 2) * 1.1,
                );
                let body = world
                    .create_body(&BodyDesc {
                        rotation: Quat::from_axis_angle(Vec3::Y, i as f32 * 0.07),
                        ..BodyDesc::dynamic(p)
                    })
                    .unwrap();
                let shape = if i % 3 == 0 {
                    ShapeRef::sphere(0.45)
                } else {
                    ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5))
                };
                world
                    .attach_collider(body, &ColliderDesc::new(shape))
                    .unwrap();
            }
            if (rx + rz) % 2 == 0 {
                let paddle = world
                    .create_body(&BodyDesc::kinematic(wp(cx - 6.0, 0.6, cz)))
                    .unwrap();
                world
                    .attach_collider(
                        paddle,
                        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.3, 0.6, 2.0))),
                    )
                    .unwrap();
                paddles.push(paddle);
            }
        }
    }
    (world, paddles)
}

fn run_crowd(jobs: &JobSystem, per_region: u32, ticks: u32) -> Vec<u64> {
    let (mut world, paddles) = crowd(per_region);
    assert_eq!(world.regions().count(), 16);
    let mut hashes = Vec::new();
    for t in 0..ticks {
        for p in &paddles {
            let (pose, rot) = world.body_pose(*p).unwrap();
            world
                .set_kinematic_target(*p, pose.offset(Vec3::new(0.03, 0.0, 0.0)), rot)
                .unwrap();
        }
        world.step(jobs, 1.0 / 60.0);
        if t % 20 == 19 {
            hashes.push(world.state_hash());
        }
    }
    assert_eq!(
        world.stats().regions_active,
        16,
        "every region has something awake"
    );
    hashes
}

/// The same state hashes on 0, 1, 2 and 4 workers as on a pool that runs one job at a time.
fn same_on_any_worker_count(per_region: u32, ticks: u32) {
    let reference = run_crowd(
        &JobSystem::with_mode(
            0,
            JobMode::Deterministic {
                single_thread: true,
            },
        ),
        per_region,
        ticks,
    );
    assert_ne!(
        reference[0],
        reference[reference.len() - 1],
        "the crowd moves"
    );
    for workers in [0, 1, 2, 4] {
        let hashes = run_crowd(&JobSystem::new(workers), per_region, ticks);
        let first = reference.iter().zip(&hashes).position(|(a, b)| a != b);
        assert_eq!(
            first, None,
            "workers {workers}: first divergence at {first:?}"
        );
    }
}

/// 160 bodies for 120 ticks: the size `cargo test` runs in debug.
#[test]
fn regions_step_the_same_on_any_worker_count() {
    same_on_any_worker_count(9, 120);
}

/// The WP's full size, 1,000 bodies for 600 ticks: about nine minutes in debug on a loaded
/// cloud container and nine seconds in release, so it runs in release (`cargo test --release -p euc_physics --test regions
/// -- --ignored`).
#[test]
#[ignore = "release: 1,000 bodies for 600 ticks, five runs"]
fn regions_step_the_same_on_any_worker_count_at_full_size() {
    let (world, _) = crowd(61);
    let s = world.stats();
    assert!(s.dynamic + s.kinematic + s.statics >= 1000);
    same_on_any_worker_count(61, 600);
}

#[test]
fn empty_regions_are_dropped() {
    let mut world = PhysicsWorld::new(grid_desc(2048.0)).unwrap();
    let jobs = JobSystem::new(0);
    let a = world
        .create_body(&BodyDesc::fixed(wp(10.0, 0.0, 10.0)))
        .unwrap();
    let b = world
        .create_body(&BodyDesc::dynamic(wp(5_000.0, 0.0, 10.0)))
        .unwrap();
    world
        .attach_collider(b, &ColliderDesc::new(ShapeRef::sphere(0.5)))
        .unwrap();
    world.step(&jobs, 1.0 / 60.0);
    assert_eq!(world.stats().regions, 2);
    assert_eq!(
        world.stats().regions_active,
        1,
        "the region with only a static skips"
    );
    world.destroy_body(b).unwrap();
    assert!(!world.contains_body(b));
    assert_eq!(
        world.regions().count(),
        2,
        "dropped at the end of the next step"
    );
    world.step(&jobs, 1.0 / 60.0);
    assert_eq!(
        world.regions().collect::<Vec<_>>(),
        [RegionId::ZERO],
        "the emptied region is gone"
    );
    // Something landing there makes it again, at the world's tick.
    let c = world
        .create_body(&BodyDesc::dynamic(wp(5_000.0, 0.0, 10.0)))
        .unwrap();
    assert_eq!(world.regions().count(), 2);
    assert_ne!(c, b, "a destroyed body's handle is not reused");
    world.step(&jobs, 1.0 / 60.0);
    assert_eq!(world.tick(), 3);
    assert!(world.contains_body(a) && world.contains_body(c));
}

#[test]
fn full_snapshot_restores_the_region_set() {
    let mut world = PhysicsWorld::new(grid_desc(2048.0)).unwrap();
    let jobs = JobSystem::new(2);
    let mut balls = Vec::new();
    for (i, x) in [10.0, 3_000.0, 7_000.0].into_iter().enumerate() {
        let floor = world
            .create_body(&BodyDesc::fixed(wp(x, -0.5, 0.0)))
            .unwrap();
        world
            .attach_collider(
                floor,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(10.0, 0.5, 10.0))),
            )
            .unwrap();
        for k in 0..5 {
            let ball = world
                .create_body(&BodyDesc::dynamic(wp(
                    x + f64::from(k) * 0.3,
                    1.0 + f64::from(k) + i as f64,
                    0.0,
                )))
                .unwrap();
            world
                .attach_collider(ball, &ColliderDesc::new(ShapeRef::sphere(0.4)))
                .unwrap();
            balls.push(ball);
        }
    }
    for _ in 0..10 {
        world.step(&jobs, 1.0 / 60.0);
    }
    let snapshot = world.snapshot();
    assert!(snapshot.is_full());
    let regions: Vec<RegionId> = world.regions().collect();
    let at = world.state_hash();
    let run = |world: &mut PhysicsWorld| {
        (0..30)
            .map(|_| {
                world.step(&jobs, 1.0 / 60.0);
                world.state_hash()
            })
            .collect::<Vec<_>>()
    };
    let first = run(&mut world);
    // Change the region set: empty the third region and fill a new one.
    for b in world.bodies() {
        if world.body_region(b) == Some(regions[2]) {
            world.destroy_body(b).unwrap();
        }
    }
    world
        .create_body(&BodyDesc::dynamic(wp(-9_000.0, 0.0, 0.0)))
        .unwrap();
    world.step(&jobs, 1.0 / 60.0);
    assert_ne!(world.regions().collect::<Vec<_>>(), regions);
    world.restore(&snapshot).unwrap();
    assert_eq!(world.regions().collect::<Vec<_>>(), regions);
    assert_eq!(world.state_hash(), at);
    assert_eq!(run(&mut world), first, "bit for bit after a full restore");

    // A body-state snapshot round-trips through MPSN version 2, or 3 on the in-house step, and restores.
    let states = world
        .snapshot_filtered(&PhysicsSnapshotFilter::moving())
        .unwrap();
    let bytes = states.to_bytes();
    let version = 2 + u16::from(world.desc().in_house_step);
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), version);
    let read = PhysicsSnapshot::from_bytes(&bytes).unwrap();
    assert_eq!(read.bodies(), states.bodies());
    let before = world.state_hash();
    world.step(&jobs, 1.0 / 60.0);
    world.restore(&read).unwrap();
    assert_eq!(world.state_hash(), before);
    // The full snapshot's bytes are body states too.
    let full_bytes = snapshot.to_bytes();
    let full_read = PhysicsSnapshot::from_bytes(&full_bytes).unwrap();
    assert_eq!(full_read.bodies(), snapshot.bodies());
    assert_eq!(snapshot.bodies().len(), 18);
    // A world without the grid refuses a grid world's snapshot.
    let mut flat = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    assert_eq!(flat.restore(&snapshot), Err(PhysicsError::SnapshotMismatch));
}

#[test]
fn teleport_moves_a_body_to_another_region() {
    let mut world = PhysicsWorld::new(grid_desc(2048.0)).unwrap();
    let jobs = JobSystem::new(0);
    let ball = world
        .create_body(&BodyDesc::dynamic(wp(10.0, 5.0, 10.0)))
        .unwrap();
    let collider = world
        .attach_collider(ball, &ColliderDesc::new(ShapeRef::sphere(0.5)))
        .unwrap();
    world
        .set_velocity(ball, Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO)
        .unwrap();
    // Inside the margin it stays where it is.
    world
        .teleport_body(ball, wp(1_024.0 + 30.0, 5.0, 10.0), Quat::IDENTITY)
        .unwrap();
    assert_eq!(world.body_region(ball), Some(RegionId::ZERO));
    // Past it, it moves region, with its handles, collider and velocity.
    let far = wp(40_000.0, 5.0, -3_000.0);
    world.teleport_body(ball, far, Quat::IDENTITY).unwrap();
    let grid = *world.region_grid().unwrap();
    assert_eq!(world.body_region(ball), Some(grid.region_of(far)));
    assert_eq!(world.colliders_of(ball), [collider]);
    assert_eq!(world.collider_body(collider), Some(ball));
    assert_eq!(
        world.body_velocity(ball).unwrap().0,
        Vec3::new(1.0, 0.0, 0.0)
    );
    let (pose, _) = world.body_pose(ball).unwrap();
    assert!(pose.distance(far) < 1e-3);
    world.step(&jobs, 1.0 / 60.0);
    assert_eq!(
        world.regions().count(),
        1,
        "the old region emptied and went"
    );
}

/// VEH-08: a region answers which step a body is held out of, as a world without a grid does.
#[test]
fn a_region_says_which_step_a_body_is_held_out_of() {
    let mut w = PhysicsWorld::new(grid_desc(2048.0)).unwrap();
    let body = w
        .create_body(&BodyDesc::dynamic(wp(3000.0, 10.0, 100.0)))
        .unwrap();
    w.attach_collider(body, &ColliderDesc::new(ShapeRef::sphere(0.2)))
        .unwrap();
    let jobs = JobSystem::new(0);
    let state = |w: &PhysicsWorld| {
        let height = w.body_pose(body).unwrap().0 .0.y;
        (w.is_held(body), w.is_held_from_next_step(body), height)
    };
    assert_eq!(state(&w), (false, false, 10.0));
    w.hold_body(body);
    assert_eq!(state(&w), (true, true, 10.0));
    w.step(&jobs, 1.0 / 60.0);
    assert_eq!(state(&w), (true, false, 10.0), "left out of that step only");
    w.step(&jobs, 1.0 / 60.0);
    let (held, next, height) = state(&w);
    assert!(!held && !next && height < 10.0);
}
