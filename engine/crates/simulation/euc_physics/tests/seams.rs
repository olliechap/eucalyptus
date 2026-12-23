//! PHYS-06e: bodies that cross region edges, touch across them and are joined across them.
//! Every scene is 150 km from the origin. `x = 0` in a scene is a seam between two regions.

use euc_ecs::{Entity, World, WorldDesc};
use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_format::{PartShape, StaticBatchData, StaticBatchPart};

const FAR: f64 = 150_000.0;
/// How far along the seam a scene is, away from the corner at `z = 0`.
const Z: f64 = 90.0;
const DT: f64 = 1.0 / 60.0;

/// A scene point: metres from the seam corner at 150 km.
fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(FAR + x, y, FAR + z))
}

fn desc(size: Option<f64>, origin: WorldPos) -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        origin,
        regions: size.map(|s| RegionGrid::new(at(0.0, 0.0, 0.0), s).unwrap()),
        ..PhysicsWorldDesc::default()
    }
}

/// A grid of `size` metre regions with a corner at the scene's origin.
fn grid_world(size: f64) -> PhysicsWorld {
    PhysicsWorld::new(desc(Some(size), WorldPos::ORIGIN)).unwrap()
}

/// The same world with no grid, its one frame at the scene's origin.
fn plain_world() -> PhysicsWorld {
    PhysicsWorld::new(desc(None, at(0.0, 0.0, Z))).unwrap()
}

/// SplitMix64.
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
        ((self.next() >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0) * r
    }
}

fn add(w: &mut PhysicsWorld, body: BodyDesc, collider: ColliderDesc) -> BodyHandle {
    let b = w.create_body(&body).unwrap();
    w.attach_collider(b, &collider).unwrap();
    b
}

fn cube(half: f32) -> ColliderDesc {
    ColliderDesc::new(ShapeRef::cuboid(Vec3::new(half, half, half)))
}

/// A floor whose top is `y = 0`, as one loose static body.
fn floor(w: &mut PhysicsWorld, half: f32) -> BodyHandle {
    add(
        w,
        BodyDesc::fixed(at(0.0, -0.5, Z)),
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(half, 0.5, half))),
    )
}

fn pos(w: &PhysicsWorld, b: BodyHandle) -> DVec3 {
    let p = w.body_pose(b).unwrap().0 .0;
    DVec3::new(p.x - FAR, p.y, p.z - FAR)
}

fn apart(a: DVec3, b: DVec3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

// ------------------------------------------------------------------ free flight

/// What a run of [`ballistic`] measured, in metres.
#[derive(Debug, Default)]
struct Flight {
    crossings: u64,
    /// The farthest any body got from the reference (see [`ballistic`]).
    from_reference: f64,
    /// The farthest any body got from an integration that keeps its position in `f64` too:
    /// what storing a position in an `f32` frame costs, seams or not.
    from_f64_position: f64,
}

/// `n` seeded bodies in free flight over a 3 × 3 block of `size` metre regions, at up to
/// 100 m/s, a quarter of them aimed over the corner.
///
/// The reference follows the world's tick rule from the start, in one go: four substeps, each
/// adding gravity to the velocity and the velocity to the position. Its world position is
/// `f64`; what it adds is rounded where the world rounds, to `f32` in the frame of the region
/// that holds the body, which the reference works out from its own position alone.
fn ballistic(size: f64, n: usize, ticks: usize) -> Flight {
    let jobs = JobSystem::new(2);
    let mut d = desc(Some(size), WorldPos::ORIGIN);
    let grid = d.regions.unwrap();
    let layer = CollisionLayer::new(1).unwrap();
    d.matrix.set(layer, layer, false);
    let mut w = PhysicsWorld::new(d).unwrap();
    let mut rng = Rng(6);
    let mut bodies = Vec::new();
    for i in 0..n {
        let p = at(rng.range(size), rng.range(20.0), rng.range(size));
        let (speed, turn) = (50.0 + rng.range(50.0), rng.range(std::f64::consts::PI));
        let (dx, dz) = if i % 4 == 0 {
            let (x, z) = (p.0.x - FAR, p.0.z - FAR);
            let l = (x * x + z * z).sqrt().max(1.0);
            (-x / l, -z / l)
        } else {
            (turn.cos(), turn.sin())
        };
        let v = Vec3::new(
            (dx * speed) as f32,
            rng.range(10.0) as f32,
            (dz * speed) as f32,
        );
        let b = add(
            &mut w,
            BodyDesc {
                linear_velocity: v,
                can_sleep: false,
                // A mass of 1 makes gravity's force over the mass exactly gravity.
                mass: MassProps::Explicit {
                    mass: 1.0,
                    center_of_mass: Vec3::ZERO,
                    inertia: Vec3::ONE,
                },
                ..BodyDesc::dynamic(p)
            },
            ColliderDesc {
                layer,
                ..ColliderDesc::new(ShapeRef::sphere(0.25))
            },
        );
        let start = w.body_pose(b).unwrap().0;
        bodies.push((b, start, start.0, v));
    }
    let substeps = w.desc().substeps;
    let h = w.desc().tick_dt() / f32::from(substeps);
    let g = w.desc().gravity.y;
    let mut out = Flight::default();
    let mut violations = 0;
    for _ in 0..ticks {
        let regions: Vec<_> = bodies.iter().map(|b| w.body_region(b.0)).collect();
        w.step(&jobs, DT);
        for ((b, r, f, v), was) in bodies.iter_mut().zip(regions) {
            let region = grid.region_of(*r);
            let origin = grid.origin(region);
            let mut local = r.relative_to(origin);
            for _ in 0..substeps {
                v.y += g * h;
                local = Vec3::new(local.x + v.x * h, local.y + v.y * h, local.z + v.z * h);
                f.x += f64::from(v.x) * f64::from(h);
                f.y += f64::from(v.y) * f64::from(h);
                f.z += f64::from(v.z) * f64::from(h);
            }
            *r = origin.offset(local);
            let now = w.body_pose(*b).unwrap().0;
            assert_eq!(w.body_region(*b), Some(region), "region while stepping");
            assert_eq!(w.body_velocity(*b).unwrap().0, *v, "velocity");
            out.crossings += u64::from(was != Some(region));
            let off = apart(now.0, r.0);
            violations += u32::from(off > 1e-5);
            out.from_reference = out.from_reference.max(off);
            out.from_f64_position = out.from_f64_position.max(apart(now.0, *f));
        }
    }
    let s = w.stats();
    assert_eq!(s.transfers, out.crossings);
    assert_eq!((s.seam_groups, s.beyond_margin), (0, 0));
    println!("ballistic: {n} bodies, {ticks} ticks, {size} m regions: {out:?}");
    assert_eq!(violations, 0, "{out:?}");
    out
}

#[test]
fn seam_property_ballistic() {
    let flight = ballistic(256.0, 1_000, 600);
    assert!(flight.crossings > 2_000, "{flight:?}");
}

/// The WP's full size, on the smallest and the default region.
#[test]
#[ignore = "release: 10,000 bodies for 600 ticks, twice"]
fn seam_property_ballistic_at_full_size() {
    for (size, crossings) in [(256.0, 20_000), (2048.0, 2_000)] {
        let flight = ballistic(size, 10_000, 600);
        assert!(flight.crossings > crossings, "{flight:?}");
    }
}

// -------------------------------------------------------------------- sliding

/// One batch: a floor from `x = -60` to `x = 260`, top at `y = 0`.
fn batch_floor(w: &mut PhysicsWorld) {
    let grid = w.region_grid().copied();
    let c = at(100.0, -0.5, Z);
    let data = StaticBatchData {
        origin: [c.0.x, c.0.y, c.0.z],
        shapes: Vec::new(),
        parts: vec![StaticBatchPart {
            shape: PartShape::Cuboid([160.0, 0.5, 10.0]),
            translation: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 0,
            layer: 0,
            user_tag: 0,
        }],
    };
    let batch = PreparedStaticBatch::prepare(&data, grid.as_ref()).unwrap();
    w.insert_static_batch(&batch).unwrap();
}

/// A 1 m box sent over the seam at 55.6 m/s (200 km/h): its position and the contact impulse
/// over its mass, per tick.
fn slide(mut w: PhysicsWorld) -> (Vec<DVec3>, Vec<Vec3>, u64) {
    let jobs = JobSystem::new(0);
    batch_floor(&mut w);
    let b = add(
        &mut w,
        BodyDesc {
            linear_velocity: Vec3::new(55.6, 0.0, 0.0),
            ..BodyDesc::dynamic(at(-55.0, 0.5, Z))
        },
        cube(0.5),
    );
    let fall = w.desc().gravity.y * w.desc().tick_dt();
    let (mut path, mut impulses) = (Vec::new(), Vec::new());
    for _ in 0..150 {
        let v0 = w.body_velocity(b).unwrap().0;
        w.step(&jobs, DT);
        let v1 = w.body_velocity(b).unwrap().0;
        path.push(pos(&w, b));
        impulses.push(Vec3::new(v1.x - v0.x, v1.y - v0.y - fall, v1.z - v0.z));
    }
    (path, impulses, w.stats().transfers)
}

/// Over the seam the box moves as in a one-region world at a local origin: no tunnelling, and
/// each tick's contact impulse within 1%. Its path is within 0.1 mm for 100 ticks, 31 m past the
/// seam, in 256 m regions. In default regions an `f32` a kilometre from its origin is coarser
/// than that: there the bound is what a one-region world gets as far from its own origin, with
/// no seam.
#[test]
fn seam_crossing_at_200_kmh() {
    let (want, push, _) = slide(plain_world());
    assert!(want[99].x > 30.0, "{:?}", want[99]);
    for size in [256.0, 2048.0] {
        let (path, pushes, transfers) = slide(grid_world(size));
        assert_eq!(transfers, 1);
        for (p, q) in pushes.iter().zip(&push) {
            assert!((p.y - q.y).abs() <= 0.01 * q.y.abs(), "{p:?} {q:?}");
            assert!((p.x - q.x).abs() <= 0.01 * q.x.abs(), "{p:?} {q:?}");
        }
        assert!(path.iter().all(|p| p.y > 0.499), "on the floor");
        let far = desc(None, at(-size / 2.0, 0.0, size / 2.0));
        let (control, _, _) = slide(PhysicsWorld::new(far).unwrap());
        let worst = |a: &[DVec3], ticks: usize| {
            a[..ticks]
                .iter()
                .zip(&want)
                .map(|(a, b)| apart(*a, *b))
                .fold(0.0, f64::max)
        };
        let (off, all, no_seam) = (worst(&path, 100), worst(&path, 150), worst(&control, 150));
        println!(
            "slide in {size} m regions: {off} m in 100 ticks, {all} in 150; {no_seam} with no seam"
        );
        if size == 256.0 {
            assert!(off <= 1e-4 && all <= 2e-4, "{off} {all}");
        } else {
            assert!(all <= no_seam, "{all} against {no_seam}");
        }
    }
}

// --------------------------------------------------------------------- stacks

/// A 10-box stack centred on `x`.
#[derive(Debug)]
struct Stack {
    /// The farthest any box went sideways in 10 s, and moved at all after the first second (a
    /// new stack sinks 2.4 cm into itself in that second, wherever it stands).
    sideways: f64,
    after_settling: f64,
    asleep: bool,
    groups: u32,
    splits: u32,
    transfers: u64,
}

fn stack(x: f64) -> Stack {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(2048.0);
    floor(&mut w, 20.0);
    let boxes: Vec<BodyHandle> = (0..10)
        .map(|i| {
            // Alternate boxes' centres either side of the seam.
            let side = if i % 2 == 0 { -0.02 } else { 0.02 };
            add(
                &mut w,
                BodyDesc::dynamic(at(x + side, 0.5 + f64::from(i), Z)),
                cube(0.5),
            )
        })
        .collect();
    let start: Vec<DVec3> = boxes.iter().map(|b| pos(&w, *b)).collect();
    let mut settled = start.clone();
    let (mut sideways, mut after_settling) = (0.0f64, 0.0f64);
    let (mut groups, mut splits) = (0, 0);
    for t in 0..600 {
        w.step(&jobs, DT);
        for (i, b) in boxes.iter().enumerate() {
            let p = pos(&w, *b);
            if t < 60 {
                settled[i] = p;
            }
            sideways = sideways.max(apart(DVec3::new(p.x, start[i].y, p.z), start[i]));
            after_settling = after_settling.max(apart(p, settled[i]));
        }
        let s = w.stats();
        groups = groups.max(s.seam_groups);
        splits = splits.max(s.split_groups);
    }
    Stack {
        sideways,
        after_settling,
        asleep: boxes.iter().all(|b| w.is_sleeping(*b) == Some(true)),
        groups,
        splits,
        transfers: w.stats().transfers,
    }
}

#[test]
fn stack_straddling_a_seam_settles() {
    let (away, across) = (stack(5.0), stack(0.0));
    println!("away {away:?}, across {across:?}");
    for s in [&away, &across] {
        assert!(s.sideways < 0.01 && s.after_settling < 0.01, "{s:?}");
        assert!(s.asleep, "{s:?}");
        assert_eq!(s.splits, 0);
    }
    assert_eq!((away.groups, away.transfers), (0, 0));
    assert_eq!(across.groups, 1, "one group");
    assert_eq!(across.transfers, 5, "half the boxes move, once");
}

// --------------------------------------------------------------------- joints

fn frame(x: f32) -> Transform {
    Transform {
        translation: Vec3::new(x, 0.0, 0.0),
        ..Transform::IDENTITY
    }
}

/// Two boxes hinged 1 m either side of `x`, sent over the seam: the farthest their hinge opened,
/// and the farthest their middle got from a straight fall.
#[test]
fn joint_across_a_seam_keeps_both_bodies_together() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    let send = |w: &mut PhysicsWorld, x: f64| {
        add(
            w,
            BodyDesc {
                linear_velocity: Vec3::new(20.0, 5.0, 0.0),
                ..BodyDesc::dynamic(at(x, 50.0, Z))
            },
            cube(0.4),
        )
    };
    // The first is over the seam already, so the second moves to it when they are joined.
    let a = send(&mut w, 1.0);
    let b = send(&mut w, -1.0);
    assert_ne!(w.body_region(a), w.body_region(b));
    let joint = w
        .create_joint(&JointDesc {
            frame_a: frame(-1.0),
            frame_b: frame(1.0),
            ..JointDesc::new(a, Some(b), JointKind::Fixed)
        })
        .unwrap();
    assert_eq!(w.body_region(a), w.body_region(b));
    // A pair joined on one side crosses the seam the other way, and back over a corner.
    let c = send(&mut w, -8.0);
    let d = send(&mut w, -6.0);
    w.create_joint(&JointDesc {
        frame_a: frame(1.0),
        frame_b: frame(-1.0),
        ..JointDesc::new(c, Some(d), JointKind::Fixed)
    })
    .unwrap();
    // And one hangs from the world itself, dragged over the seam by its rope.
    let bob = add(
        &mut w,
        BodyDesc {
            linear_velocity: Vec3::new(6.0, 0.0, 0.0),
            ..BodyDesc::dynamic(at(-3.0, 40.0, Z + 20.0))
        },
        cube(0.4),
    );
    let hook = at(0.0, 50.0, Z + 20.0);
    let reach = pos(&w, bob);
    let rope = apart(reach, DVec3::new(0.0, 50.0, Z + 20.0));
    w.create_joint(&JointDesc {
        frame_b: Transform {
            translation: hook.relative_to(w.origin()),
            ..Transform::IDENTITY
        },
        ..JointDesc::new(bob, None, JointKind::Distance { max: rope as f32 })
    })
    .unwrap();
    let mut bob_regions = std::collections::BTreeSet::new();
    for _ in 0..240 {
        w.step(&jobs, DT);
        for (p, q) in [(a, b), (c, d)] {
            assert_eq!(w.body_region(p), w.body_region(q));
            let gap = apart(pos(&w, p), pos(&w, q)) - 2.0;
            assert!(gap.abs() < 2e-3, "the joint opened by {gap}");
        }
        bob_regions.insert(w.body_region(bob));
        let out = apart(pos(&w, bob), DVec3::new(0.0, 50.0, Z + 20.0)) - rope;
        assert!(out < 0.02, "the rope stretched by {out}");
    }
    assert!(w.contains_joint(joint));
    assert!(pos(&w, c).x > 60.0, "{:?}", pos(&w, c));
    assert!(bob_regions.len() > 1, "the bob swings over the seam");
    let s = w.stats();
    assert_eq!((s.joints, s.split_groups, s.beyond_margin), (3, 0, 0));
}

// --------------------------------------------------------------------- splits

/// A row of touching boxes 160 m long over the seam cannot sit in one region with its margin:
/// it is cut there, every tick, and each box goes to the region under it.
#[test]
fn group_too_large_for_a_margin_splits_and_is_counted() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    floor(&mut w, 120.0);
    let boxes: Vec<BodyHandle> = (0..40)
        .map(|i| {
            add(
                &mut w,
                BodyDesc::dynamic(at(-78.0 + 4.0 * f64::from(i), 0.5, Z)),
                ColliderDesc::new(ShapeRef::cuboid(Vec3::new(2.0, 0.5, 0.5))),
            )
        })
        .collect();
    // A row of the same boxes short enough stays whole.
    let short: Vec<BodyHandle> = (0..10)
        .map(|i| {
            add(
                &mut w,
                BodyDesc::dynamic(at(-18.0 + 4.0 * f64::from(i), 0.5, Z + 10.0)),
                ColliderDesc::new(ShapeRef::cuboid(Vec3::new(2.0, 0.5, 0.5))),
            )
        })
        .collect();
    // The first step finds what touches inside each region.
    w.step(&jobs, DT);
    let mut splits = 0;
    for _ in 0..30 {
        w.step(&jobs, DT);
        let s = w.stats();
        splits += s.split_groups;
        assert_eq!((s.seam_groups, s.split_groups), (2, 1), "{s:?}");
        assert!(s.ghosts > 0, "{s:?}");
    }
    assert_eq!(splits, 30);
    let grid = *w.region_grid().unwrap();
    for b in &boxes {
        let p = w.body_pose(*b).unwrap().0;
        assert_eq!(w.body_region(*b), Some(grid.region_of(p)));
        assert!((pos(&w, *b).y - 0.5).abs() < 0.01);
    }
    let home = w.body_region(short[0]);
    assert!(short.iter().all(|b| w.body_region(*b) == home));
}

// --------------------------------------------------------------- determinism

/// `n` boxes and balls dropped over a 4 × 4 block of 256 m regions, in heaps on its inner edges
/// and corners, sliding and rolling across them.
fn crowd(n: usize) -> (PhysicsWorld, Vec<BodyHandle>) {
    let mut w = grid_world(256.0);
    for x in -2..2 {
        for z in -2..2 {
            let c = at(
                f64::from(x) * 256.0 + 128.0,
                -0.5,
                f64::from(z) * 256.0 + 128.0,
            );
            add(
                &mut w,
                BodyDesc::fixed(c),
                ColliderDesc::new(ShapeRef::cuboid(Vec3::new(128.0, 0.5, 128.0))),
            );
        }
    }
    let mut rng = Rng(11);
    let heaps = n.div_ceil(40).max(1);
    let bodies = (0..n)
        .map(|i| {
            let heap = i % heaps;
            // Heaps along the edges x = 0, z = 0, x = 256 and z = -256, corners among them.
            let along = -500.0 + 1_000.0 * (heap / 4) as f64 / (heaps as f64 / 4.0);
            let (cx, cz) = match heap % 4 {
                0 => (0.0, along),
                1 => (along, 0.0),
                2 => (256.0, along),
                _ => (along, -256.0),
            };
            let up = (i / heaps) as f64;
            let p = at(cx + rng.range(2.5), 0.6 + 0.6 * up, cz + rng.range(2.5));
            let shape = if i % 3 == 0 {
                ShapeRef::sphere(0.45)
            } else {
                ShapeRef::cuboid(Vec3::new(0.5, 0.4, 0.45))
            };
            add(
                &mut w,
                BodyDesc {
                    linear_velocity: Vec3::new(rng.range(6.0) as f32, 0.0, rng.range(6.0) as f32),
                    ..BodyDesc::dynamic(p)
                },
                ColliderDesc {
                    hit_relevant: i % 10 == 0,
                    ..ColliderDesc::new(shape)
                },
            )
        })
        .collect();
    (w, bodies)
}

/// Every tick's state hash, and the last tick's stats.
fn run(w: &mut PhysicsWorld, jobs: &JobSystem, ticks: usize) -> Vec<u64> {
    (0..ticks)
        .map(|_| {
            w.step(jobs, DT);
            w.state_hash()
        })
        .collect()
}

/// The same hashes on 0, 1, 2 and 4 workers, and after a restore of the snapshot at `at`.
fn deterministic(n: usize, ticks: usize, snapshot_at: usize) {
    let reference = {
        let (mut w, _) = crowd(n);
        let hashes = run(&mut w, &JobSystem::new(0), ticks);
        let s = w.stats();
        println!("crowd of {n} for {ticks} ticks: {s:?}");
        assert_eq!(s.dynamic, n);
        assert!(s.regions >= 12 && s.transfers as usize > n / 10, "{s:?}");
        hashes
    };
    let same = |hashes: &[u64], from: usize, what: &str| {
        let first = reference[from..]
            .iter()
            .zip(hashes)
            .position(|(a, b)| a != b);
        assert_eq!(first, None, "{what}: first divergence, ticks from {from}");
    };
    for workers in [1, 2, 4] {
        let jobs = JobSystem::new(workers);
        let (mut w, _) = crowd(n);
        same(&run(&mut w, &jobs, snapshot_at), 0, "workers");
        let snap = w.snapshot();
        same(
            &run(&mut w, &jobs, ticks - snapshot_at),
            snapshot_at,
            "workers",
        );
        let (events, stats) = (w.events().to_vec(), w.stats());
        w.restore(&snap).unwrap();
        assert_eq!(w.state_hash(), reference[snapshot_at - 1]);
        same(
            &run(&mut w, &jobs, ticks - snapshot_at),
            snapshot_at,
            "restored",
        );
        assert_eq!((w.events().to_vec(), w.stats()), (events, stats));
    }
}

/// 200 bodies for 150 ticks: the size `cargo test` runs in debug.
#[test]
fn seam_worlds_are_deterministic() {
    deterministic(200, 150, 45);
}

/// The WP's full size.
#[test]
#[ignore = "release: 2,000 bodies for 1,000 ticks, seven runs"]
fn seam_worlds_are_deterministic_at_full_size() {
    deterministic(2_000, 1_000, 300);
}

// ---------------------------------------------------------------- step_subset

/// What a subset step touches: a listed ball flying over the seam into a sleeping pile, a
/// sleeping box out of reach, an awake unlisted box and a kinematic pusher.
struct Subset {
    w: PhysicsWorld,
    ball: BodyHandle,
    pile: Vec<BodyHandle>,
    far: BodyHandle,
    awake: BodyHandle,
    pusher: BodyHandle,
}

fn subset_scene(mut w: PhysicsWorld) -> Subset {
    let jobs = JobSystem::new(0);
    floor(&mut w, 60.0);
    let mut pile = Vec::new();
    for i in 0..6 {
        pile.push(add(
            &mut w,
            BodyDesc::dynamic(at(0.6 + 1.0 * f64::from(i % 3), 0.5 + f64::from(i / 3), Z)),
            cube(0.5),
        ));
    }
    let far = add(&mut w, BodyDesc::dynamic(at(-4.0, 0.5, Z + 9.0)), cube(0.5));
    let pusher = add(
        &mut w,
        BodyDesc::kinematic(at(-3.0, 0.5, Z - 9.0)),
        cube(0.5),
    );
    for _ in 0..120 {
        w.step(&jobs, DT);
    }
    assert!(pile
        .iter()
        .chain([&far])
        .all(|b| w.is_sleeping(*b) == Some(true)));
    let awake = add(
        &mut w,
        BodyDesc {
            can_sleep: false,
            ..BodyDesc::dynamic(at(1.5, 0.5, Z - 9.0))
        },
        cube(0.5),
    );
    let ball = add(
        &mut w,
        BodyDesc {
            linear_velocity: Vec3::new(12.0, 0.0, 0.0),
            ..BodyDesc::dynamic(at(-4.0, 1.2, Z))
        },
        ColliderDesc::new(ShapeRef::sphere(0.4)),
    );
    Subset {
        w,
        ball,
        pile,
        far,
        awake,
        pusher,
    }
}

#[test]
fn step_subset_across_a_seam_matches_a_one_region_world() {
    let jobs = JobSystem::new(0);
    let mut one = subset_scene(plain_world());
    let mut two = subset_scene(grid_world(256.0));
    let before = two.w.stats().transfers;
    let start: Vec<DVec3> = one.pile.iter().map(|b| pos(&one.w, *b)).collect();
    let mut met = 0;
    for t in 0..90 {
        for s in [&mut one, &mut two] {
            // Over the seam and up to the awake box.
            let x = -3.0 + 0.05 * f64::from(t).min(70.0);
            s.w.set_kinematic_target(s.pusher, at(x, 0.5, Z - 9.0), Quat::IDENTITY)
                .unwrap();
            let listed = [s.ball];
            s.w.step_subset(&jobs, DT, &listed).unwrap();
        }
        let off = apart(pos(&one.w, one.ball), pos(&two.w, two.ball));
        assert!(off < 2e-3, "tick {t}: the ball is {off} m apart");
        let all = |s: &Subset| {
            let mut v = s.pile.clone();
            v.extend([s.far, s.awake, s.pusher, s.ball]);
            v
        };
        for (i, (a, b)) in all(&one).into_iter().zip(all(&two)).enumerate() {
            assert!(apart(pos(&one.w, a), pos(&two.w, b)) < 2e-3, "body {i}");
            assert_eq!(
                one.w.is_sleeping(a),
                two.w.is_sleeping(b),
                "tick {t} body {i}"
            );
        }
        assert_eq!(one.w.tick(), two.w.tick());
        // At the pile, still over the other region's core, it is in the pile's region.
        let x = pos(&two.w, two.ball).x;
        if x > -0.35 && x < 0.0 {
            met += 1;
            assert_eq!(two.w.body_region(two.ball), two.w.body_region(two.pile[0]));
        }
    }
    assert!(met > 0, "the ball reached the pile");
    // Only the ball and the pusher moved.
    for (b, s) in two.pile.iter().zip(&start) {
        assert!(apart(pos(&two.w, *b), *s) < 1e-3);
    }
    assert!(two.w.stats().transfers > before);
    assert_eq!(two.w.is_sleeping(two.far), Some(true));
    // The pile sleeps on in both until something wakes it, and a full step then agrees.
    for _ in 0..30 {
        one.w.step(&jobs, DT);
        two.w.step(&jobs, DT);
    }
    for (a, b) in one.pile.iter().zip(&two.pile) {
        assert!(apart(pos(&one.w, *a), pos(&two.w, *b)) < 5e-3);
        assert_eq!(one.w.is_sleeping(*a), two.w.is_sleeping(*b));
    }
    // Refusals change nothing.
    let hash = two.w.state_hash();
    assert!(matches!(
        two.w.step_subset(&jobs, DT, &[two.pusher]),
        Err(PhysicsError::InvalidValue(_))
    ));
    assert_eq!(two.w.state_hash(), hash);
    two.w.destroy_body(two.far).unwrap();
    assert!(matches!(
        two.w.step_subset(&jobs, DT, &[two.far]),
        Err(PhysicsError::StaleHandle(_))
    ));
}

// ---------------------------------------------------------------------- events

/// A ball rolls over the seam on a loose floor, through a sensor that stands on the seam, into a
/// box on the far side: the same events, in the same ticks, as without regions, each once.
#[test]
fn events_across_a_seam_are_those_of_one_region() {
    let run = |mut w: PhysicsWorld| {
        let jobs = JobSystem::new(0);
        let mut ecs = World::new(WorldDesc::default());
        let e: Vec<Entity> = (0..5).map(|_| ecs.spawn()).collect();
        let named = |body: BodyDesc, entity: Entity| BodyDesc {
            entity: Some(entity),
            ..body
        };
        add(
            &mut w,
            named(BodyDesc::fixed(at(-5.0, -0.5, Z)), e[0]),
            ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 5.0))),
        );
        let ball = add(
            &mut w,
            named(
                BodyDesc {
                    linear_velocity: Vec3::new(9.0, 0.0, 0.0),
                    ..BodyDesc::dynamic(at(-3.0, 0.5, Z))
                },
                e[1],
            ),
            ColliderDesc::new(ShapeRef::sphere(0.5)),
        );
        let target = add(
            &mut w,
            named(BodyDesc::dynamic(at(4.0, 0.5, Z)), e[2]),
            cube(0.5),
        );
        add(
            &mut w,
            named(BodyDesc::fixed(at(0.0, 0.5, Z)), e[3]),
            ColliderDesc {
                sensor: true,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 0.5, 1.0)))
            },
        );
        // A kinematic sensor on the far side, which the ball enters from the near one.
        add(
            &mut w,
            named(BodyDesc::kinematic(at(0.9, 0.5, Z)), e[4]),
            ColliderDesc {
                sensor: true,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 0.5, 1.0)))
            },
        );
        let mut out = Vec::new();
        for t in 0..240 {
            w.step(&jobs, DT);
            for ev in w.events() {
                out.push((
                    t,
                    match ev {
                        CollisionEvent::Impact { a, b, .. } => format!("Impact {a:?} {b:?}"),
                        other => format!("{other:?}"),
                    },
                ));
            }
        }
        assert!(pos(&w, target).x > 4.0, "the ball hit the box");
        assert!(pos(&w, ball).x > 0.5);
        (out, w.stats().transfers)
    };
    let (want, _) = run(plain_world());
    let (got, transfers) = run(grid_world(256.0));
    assert!(transfers >= 1);
    assert_eq!(got, want);
    let enters = want.iter().filter(|e| e.1.starts_with("TriggerEnter"));
    // The ball into both, and the sensors into each other and the floor.
    assert_eq!(enters.count(), 4);
}

/// What a body rests on may be a loose static body of the next region, and a body asleep there
/// falls when it goes.
#[test]
fn a_loose_floor_holds_bodies_of_the_next_region() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    // The floor is region (-1, 0)'s; the box stands on it in region (0, 0).
    let slab = add(
        &mut w,
        BodyDesc::fixed(at(-5.0, -0.5, Z)),
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 5.0))),
    );
    let b = add(&mut w, BodyDesc::dynamic(at(6.0, 0.5, Z)), cube(0.5));
    assert_ne!(w.body_region(slab), w.body_region(b));
    for _ in 0..120 {
        w.step(&jobs, DT);
    }
    assert!((pos(&w, b).y - 0.5).abs() < 0.01);
    assert_eq!(w.is_sleeping(b), Some(true));
    w.teleport_body(slab, at(-5.0, -3.5, Z), Quat::IDENTITY)
        .unwrap();
    for _ in 0..120 {
        w.step(&jobs, DT);
    }
    assert!((pos(&w, b).y + 2.5).abs() < 0.01, "{:?}", pos(&w, b));
    w.destroy_body(slab).unwrap();
    for _ in 0..60 {
        w.step(&jobs, DT);
    }
    assert!(pos(&w, b).y < -4.0, "{:?}", pos(&w, b));
}

// ---------------------------------------------------------- rewind and restore

/// A rewound view across the tick a body changes region has it once, between its two poses, as
/// in a world with no regions.
#[test]
fn a_crossing_body_rewinds_without_a_jump() {
    let jobs = JobSystem::new(0);
    let run = |mut w: PhysicsWorld| {
        let b = w
            .create_body(&BodyDesc {
                linear_velocity: Vec3::new(30.0, 4.0, 0.0),
                ..BodyDesc::dynamic(at(-3.2, 5.0, Z))
            })
            .unwrap();
        let c = w
            .attach_collider(
                b,
                &ColliderDesc {
                    hit_relevant: true,
                    ..ColliderDesc::new(ShapeRef::sphere(0.5))
                },
            )
            .unwrap();
        for _ in 0..20 {
            w.step(&jobs, DT);
        }
        (w, c)
    };
    let ((one, c1), (two, c2)) = (run(plain_world()), run(grid_world(256.0)));
    assert_eq!(two.stats().transfers, 1);
    let (q1, q2) = (one.query(), two.query());
    let (r1, r2) = (one.rewind().unwrap(), two.rewind().unwrap());
    let filter = QueryFilter::default();
    for tick in 1..20 {
        for f in [0.0, 0.25, 0.5, 0.75] {
            let t = TickTime::new(tick, f);
            let (a, b) = (r1.pose_at(c1, t).unwrap().0, r2.pose_at(c2, t).unwrap().0);
            assert!(a.distance(b) < 1e-3, "tick {tick}+{f}: {a:?} {b:?}");
            let (v1, v2) = (r1.view_at(&q1, t).unwrap(), r2.view_at(&q2, t).unwrap());
            assert_eq!(v1.collider_count(), v2.collider_count(), "tick {tick}+{f}");
            let ray = Ray::new(
                a.offset(Vec3::new(0.0, 5.0, 0.0)),
                Vec3::new(0.0, -1.0, 0.0),
                10.0,
            );
            let mut hits = Vec::new();
            v2.raycast_all(&ray, &filter, &mut hits);
            assert_eq!(hits.len(), 1, "tick {tick}+{f}");
            assert_eq!(hits[0].collider, c2);
            assert_eq!(
                v2.collider_info(c2).map(|i| i.body),
                v2.collider_info(hits[0].collider).map(|i| i.body)
            );
            assert!((hits[0].distance - v1.raycast(&ray, &filter).unwrap().distance).abs() < 1e-3);
        }
    }
}

/// A body-state snapshot taken before a body crossed puts it back in the region it was in, and
/// the flight repeats bit for bit.
#[test]
fn a_body_state_restore_undoes_a_crossing() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    let b = add(
        &mut w,
        BodyDesc {
            linear_velocity: Vec3::new(-30.0, 4.0, 0.0),
            angular_velocity: Vec3::new(1.0, 2.0, 3.0),
            ..BodyDesc::dynamic(at(1.0, 50.0, Z))
        },
        cube(0.5),
    );
    let snap = w
        .snapshot_filtered(&PhysicsSnapshotFilter::default())
        .unwrap();
    let home = w.body_region(b);
    let first = run(&mut w, &jobs, 10);
    assert_ne!(w.body_region(b), home);
    let mut kept = PhysicsSnapshot::default();
    assert_eq!(w.restore_present(&snap, &mut kept).unwrap(), 0);
    assert_eq!(w.body_region(b), home);
    assert_eq!(run(&mut w, &jobs, 10), first);
}
