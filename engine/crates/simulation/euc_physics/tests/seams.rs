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
/// that holds the body, which the reference works out from its own position alone. Every pose
/// must equal it exactly, and stay within `drift` metres of a position kept in `f64`.
fn ballistic(size: f64, n: usize, ticks: usize, drift: f64) -> Flight {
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
    let substeps = w.desc().substeps_in_tick();
    let h = w.desc().tick_dt() / substeps as f32;
    let g = w.desc().gravity.y;
    let mut out = Flight::default();
    let mut violations = 0;
    for _ in 0..ticks {
        let regions: Vec<_> = bodies.iter().map(|b| w.body_region(b.0)).collect();
        // By where each is and not where it should be, which may be the other side of an edge.
        let places: Vec<_> = bodies.iter().map(|b| w.body_pose(b.0).unwrap().0).collect();
        w.step(&jobs, DT);
        for (((b, r, f, v), was), place) in bodies.iter_mut().zip(regions).zip(places) {
            let region = grid.region_of(place);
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
            violations += u32::from(off != 0.0);
            out.from_reference = out.from_reference.max(off);
            out.from_f64_position = out.from_f64_position.max(apart(now.0, *f));
        }
    }
    let s = w.stats();
    assert_eq!(s.transfers, out.crossings);
    assert_eq!((s.seam_groups, s.beyond_margin), (0, 0));
    println!("ballistic: {n} bodies, {ticks} ticks, {size} m regions: {out:?}");
    if w.desc().in_house_step {
        // It adds a tick's way up before it moves the body, and so is nearer to where that is than the reference.
        assert!(out.from_f64_position <= 0.3 * drift, "{out:?}");
        return out;
    }
    // Every pose at every tick is the reference's, to the last bit.
    assert_eq!(violations, 0, "{out:?}");
    assert_eq!(out.from_reference, 0.0);
    assert!(out.from_f64_position <= drift, "{out:?}");
    out
}

#[test]
fn seam_property_ballistic() {
    let flight = ballistic(256.0, 1_000, 600, 0.02);
    assert!(flight.crossings > 2_000, "{flight:?}");
}

/// The WP's full size, on the smallest and the default region.
#[test]
#[ignore = "release: 10,000 bodies for 600 ticks, twice"]
fn seam_property_ballistic_at_full_size() {
    for (size, crossings, drift) in [(256.0, 20_000, 0.02), (2048.0, 2_000, 0.15)] {
        let flight = ballistic(size, 10_000, 600, drift);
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

/// A body can be given any speed that is a number, and the step still ends: the regions that it could reach are looked for among
/// those there are, not at every place on the way.
#[test]
fn a_step_ends_at_any_speed() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    floor(&mut w, 20.0);
    add(&mut w, BodyDesc::kinematic(at(2.0, 0.5, Z)), cube(0.5));
    let fast = add(&mut w, BodyDesc::dynamic(at(-2.0, 0.5, Z)), cube(0.5));
    for speed in [1e6, 1e12, 1e30, 1e38] {
        w.set_velocity(fast, Vec3::new(speed, 0.0, 0.0), Vec3::ZERO)
            .unwrap();
        w.step(&jobs, DT);
    }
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
/// than that: there the bounds are what a one-region world gets as far from its own origin, with
/// no seam, and 0.4 mm; on the in-house step (PHYS-10e) one step of such an `f32` more than that.
#[test]
fn seam_crossing_at_200_kmh() {
    let (want, push, _) = slide(plain_world());
    assert!(want[99].x > 30.0, "{:?}", want[99]);
    for size in [256.0, 2048.0] {
        let world = grid_world(size);
        let rounding = if world.desc().in_house_step {
            1.0 / 16384.0
        } else {
            0.0
        };
        let (path, pushes, transfers) = slide(world);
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
            assert!(
                all <= no_seam + rounding && all <= 4e-4,
                "{all} against {no_seam}"
            );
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

// ------------------------------------- groups larger than a region's margin

/// Static batches side by side, `half` metres from their middles to their edges on x, 20 m deep,
/// with their tops at `y = 0`, from `x = -reach` to `reach`. In a grid each is in a region of its
/// own middle.
fn batch_ground(w: &mut PhysicsWorld, half: f64, reach: f64) -> Vec<StaticBatchId> {
    let n = (reach / half) as i32;
    (0..n)
        .map(|i| {
            let c = at(-reach + half * f64::from(2 * i + 1), -0.5, Z);
            let part = |x: f64, w: f64| StaticBatchPart {
                shape: PartShape::Cuboid([w as f32, 0.5, 10.0]),
                translation: [x as f32, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                material: 0,
                layer: 0,
                user_tag: 0,
            };
            let data = StaticBatchData {
                origin: [c.0.x, c.0.y, c.0.z],
                shapes: Vec::new(),
                parts: vec![part(-half / 2.0, half / 2.0), part(half / 2.0, half / 2.0)],
            };
            let batch = match w.region_grid() {
                Some(g) => PreparedStaticBatch::prepare(&data, Some(g)),
                None => PreparedStaticBatch::prepare_at(&data, w.origin()),
            };
            w.insert_static_batch(&batch.unwrap()).unwrap()
        })
        .collect()
}

/// `n` slabs, 4 m long, 1 m high and 4 m deep, that touch end to end, with the middle one over the seam.
fn row(w: &mut PhysicsWorld, n: u32) -> Vec<BodyHandle> {
    let from = -2.0 * f64::from(n) + 2.1;
    (0..n)
        .map(|i| {
            add(
                w,
                BodyDesc::dynamic(at(from + 4.0 * f64::from(i), 0.5, Z)),
                ColliderDesc::new(ShapeRef::cuboid(Vec3::new(2.0, 0.5, 2.0))),
            )
        })
        .collect()
}

fn regions_of(w: &PhysicsWorld, bodies: &[BodyHandle]) -> std::collections::BTreeSet<RegionId> {
    bodies.iter().map(|b| w.body_region(*b).unwrap()).collect()
}

/// A row of touching slabs 160 m long over a seam is past any one region's margin. It is in one
/// region all the same, whole, and does not move about.
#[test]
fn a_group_past_the_margin_stays_whole() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    batch_ground(&mut w, 60.0, 120.0);
    let slabs = row(&mut w, 40);
    // The first step finds what touches inside each region.
    w.step(&jobs, DT);
    w.step(&jobs, DT);
    let moved = w.stats().transfers;
    assert_eq!(moved, 20, "the half in one region goes to the other");
    for _ in 0..120 {
        w.step(&jobs, DT);
        let s = w.stats();
        assert_eq!((s.split_groups, s.transfers), (0, moved), "{s:?}");
        assert_eq!(regions_of(&w, &slabs).len(), 1);
    }
    assert!(w.stats().beyond_margin > 0);
    for b in &slabs {
        assert!((pos(&w, *b).y - 0.5).abs() < 0.01, "{:?}", pos(&w, *b));
    }
}

/// Crates on a row of slabs that no region's margin holds stand as they do with no regions.
#[test]
fn loads_on_a_group_past_the_margin_stand_as_without_regions() {
    let ([_, two], bodies, crossed) = beside_plain(240, 0.01, |w| {
        floor(w, 120.0);
        let mut all = row(w, 41);
        for x in [-70.0, -3.0, -1.2, -0.4, 1.0, 3.0, 75.0] {
            all.push(add(w, BodyDesc::dynamic(at(x, 1.25, Z)), cube(0.25)));
        }
        all
    });
    assert_eq!(regions_of(&two, &bodies).len(), 1);
    assert!(crossed.iter().all(|n| *n <= 1), "{crossed:?}");
    for b in &bodies[41..] {
        assert!((pos(&two, *b).y - 1.25).abs() < 0.03);
    }
}

/// Long chains slide in all directions through 500 balls, over sixteen regions. No two bodies overlap in two regions,
/// where their contact would be seen and not solved: a ball that a chain's region took and that leaves it again stays while
/// another part of that chain is about to hit it.
#[test]
fn bodies_that_overlap_are_in_one_region() {
    let jobs = JobSystem::new(0);
    let mut met = 0;
    for seed in 0..2u64 {
        let mut w = grid_world(256.0);
        let mut rng = Rng(seed * 104_729 + 11);
        let mut all = Vec::new();
        for x in -3..3 {
            for z in -3..3 {
                let c = at(
                    f64::from(2 * x + 1) * 128.0,
                    -0.5,
                    f64::from(2 * z + 1) * 128.0,
                );
                let tile = ShapeRef::cuboid(Vec3::new(128.0, 0.5, 128.0));
                add(&mut w, BodyDesc::fixed(c), ColliderDesc::new(tile));
            }
        }
        for k in 0..5u32 {
            let (turn, n) = (rng.range(std::f64::consts::PI), 50 + rng.next() % 150);
            let (x, z) = (rng.range(250.0), rng.range(250.0));
            let v = Vec3::new(rng.range(40.0) as f32, 0.0, rng.range(40.0) as f32);
            let mut last = None;
            for i in 0..n {
                let along = 2.0 * i as f64 - n as f64;
                let p = at(
                    x + along * turn.cos(),
                    0.6 + 0.9 * f64::from(k),
                    z + along * turn.sin(),
                );
                let body = BodyDesc {
                    linear_velocity: v,
                    ..BodyDesc::dynamic(p)
                };
                let b = add(&mut w, body, ColliderDesc::new(ShapeRef::sphere(0.4)));
                if let Some(last) = last {
                    let half = Vec3::new(turn.cos() as f32, 0.0, turn.sin() as f32);
                    let end = |by: Vec3| Transform {
                        translation: by,
                        ..Transform::IDENTITY
                    };
                    w.create_joint(&JointDesc {
                        frame_a: end(half),
                        frame_b: end(-half),
                        ..JointDesc::new(last, Some(b), JointKind::Spherical)
                    })
                    .unwrap();
                }
                last = Some(b);
                all.push(b);
            }
        }
        for _ in 0..500 {
            let p = at(
                rng.range(350.0),
                0.4 + rng.range(3.0).abs(),
                rng.range(350.0),
            );
            all.push(add(
                &mut w,
                BodyDesc::dynamic(p),
                ColliderDesc::new(ShapeRef::sphere(0.4)),
            ));
        }
        // The first step finds what overlaps from the start.
        w.step(&jobs, DT);
        for _ in 0..100 {
            w.step(&jobs, DT);
            let mut now: Vec<_> = all.iter().map(|b| (pos(&w, *b), *b)).collect();
            now.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
            for (i, (p, a)) in now.iter().enumerate() {
                for (q, b) in now[i + 1..].iter().take_while(|(q, _)| q.x < p.x + 0.8) {
                    if apart(*p, *q) < 0.795 {
                        met += 1;
                        assert_eq!(
                            w.body_region(*a),
                            w.body_region(*b),
                            "seed {seed}, tick {}: {a:?} and {b:?}",
                            w.tick()
                        );
                    }
                }
            }
        }
    }
    assert!(met > 20, "{met}");
}

/// Crates that stand in the middle of a region, in the way of a chain that another region has: it runs into them and
/// lies on them as it does with no regions. So does a pair of slabs too long to be near an edge when they touch over it.
#[test]
fn a_far_body_meets_what_is_deep_in_another_region() {
    let ([_, two], bodies, _) = beside_plain(60, 0.2, |w| {
        floor(w, 360.0);
        let mut all = chain(w, 120, 1.22);
        // 120 m into the region the chain is not in, from each side, and in the next.
        for x in [-130.0, -120.0, 130.0, -180.0, 160.0] {
            all.push(add(w, BodyDesc::dynamic(at(x, 0.5, Z)), cube(0.5)));
        }
        for x in [-50.0, 50.0] {
            let long = ShapeRef::cuboid(Vec3::new(50.0, 0.5, 2.0));
            let p = at(x + 18.0, 0.5, Z + 20.0);
            all.push(add(w, BodyDesc::dynamic(p), ColliderDesc::new(long)));
        }
        all
    });
    assert_eq!(regions_of(&two, &bodies[..125]).len(), 1);
    assert_eq!(regions_of(&two, &bodies[125..]).len(), 1);
    for (i, b) in bodies[120..125].iter().enumerate() {
        let p = pos(&two, *b);
        assert!((p.y - 0.5).abs() < 0.02, "crate {i}");
        let near = |r: &&BodyHandle| (pos(&two, **r).x - p.x).abs() < 2.1;
        let over = bodies[..120].iter().filter(near);
        let top = over.map(|r| pos(&two, *r).y).fold(0.0, f64::max);
        assert!(top > 0.9, "the chain lies over crate {i}: {top}");
    }
}

/// `n` rods 4 m apart, end to end on ball joints along x, their middles at `y`.
fn chain(w: &mut PhysicsWorld, n: u32, y: f64) -> Vec<BodyHandle> {
    let from = -2.0 * f64::from(n) + 2.1;
    let rods: Vec<BodyHandle> = (0..n)
        .map(|i| {
            add(
                w,
                BodyDesc::dynamic(at(from + 4.0 * f64::from(i), y, Z)),
                ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.8, 0.2, 0.2))),
            )
        })
        .collect();
    for p in rods.windows(2) {
        w.create_joint(&JointDesc {
            frame_a: frame(2.0),
            frame_b: frame(-2.0),
            ..JointDesc::new(p[0], Some(p[1]), JointKind::Spherical)
        })
        .unwrap();
    }
    rods
}

/// A chain 480 m long over three regions falls on the ground and lies on all of it, on one loose
/// floor and on batches of four regions.
#[test]
fn a_chain_longer_than_the_margin_rests_on_the_ground_along_it() {
    for batches in [false, true] {
        let ([_, two], rods, _) = beside_plain(240, 0.02, |w| {
            // The rods first: with no regions a batch takes one of the bodies' handles.
            let rods = chain(w, 120, 0.5);
            if batches {
                batch_ground(w, 60.0, 360.0);
            } else {
                floor(w, 360.0);
            }
            rods
        });
        assert_eq!(regions_of(&two, &rods).len(), 1);
        assert_eq!(two.stats().split_groups, 0);
        for b in &rods {
            assert!((pos(&two, *b).y - 0.2).abs() < 0.02, "{:?}", pos(&two, *b));
        }
    }
}

/// The ground under a chain can change: a part of a batch goes, before the chain's region has a
/// copy of the batch and after, a whole batch goes, and one comes. The chain falls where there is
/// none, however far that is from its region.
#[test]
fn a_far_part_of_a_chain_follows_changes_to_the_ground() {
    let jobs = JobSystem::new(0);
    for early in [true, false] {
        let mut w = grid_world(256.0);
        let ground = batch_ground(&mut w, 30.0, 360.0);
        // 30 m long each; these are under one end of the chain and under the other.
        let part_at = |w: &PhysicsWorld, x: f64| {
            let ray = Ray::new(at(x, 0.3, Z + 5.0), Vec3::new(0.0, -1.0, 0.0), 2.0);
            let hit = w.query().raycast(&ray, &QueryFilter::default());
            hit.map(|h| h.collider)
        };
        let ends = [-225.0, 225.0];
        let cut = |w: &mut PhysicsWorld| {
            for x in ends {
                let part = part_at(w, x).unwrap();
                w.replace_static_with_compound(part, &[]).unwrap();
            }
        };
        if early {
            cut(&mut w);
        }
        let rods = chain(&mut w, 120, 0.3);
        for _ in 0..60 {
            w.step(&jobs, DT);
        }
        if !early {
            cut(&mut w);
            for _ in 0..60 {
                w.step(&jobs, DT);
            }
        }
        let height = |w: &PhysicsWorld, x: f64| {
            let near = |b: &&BodyHandle| (pos(w, **b).x - x).abs() < 6.0;
            let of = rods.iter().filter(near).map(|b| pos(w, *b).y);
            of.fold(f64::INFINITY, f64::min)
        };
        for x in ends {
            assert!(
                height(&w, x) < -0.1,
                "it sags into the gap at {x}: {}",
                height(&w, x)
            );
        }
        for x in [-190.0, -100.0, 0.0, 100.0, 190.0] {
            assert!(
                (height(&w, x) - 0.2).abs() < 0.02,
                "at {x}: {}",
                height(&w, x)
            );
        }
        // The batch from x = -180 to -120 goes, and comes back 20 m deeper as a loose floor.
        w.remove_static_batch(ground[3]).unwrap();
        for _ in 0..60 {
            w.step(&jobs, DT);
        }
        assert!(height(&w, -150.0) < -0.5, "{}", height(&w, -150.0));
        let deep = add(
            &mut w,
            BodyDesc::fixed(at(150.0, -4.0, Z)),
            ColliderDesc::new(ShapeRef::cuboid(Vec3::new(29.0, 0.5, 9.0))),
        );
        w.remove_static_batch(ground[8]).unwrap();
        for _ in 0..240 {
            w.step(&jobs, DT);
        }
        assert!(
            (height(&w, 150.0) + 3.3).abs() < 0.05,
            "{}",
            height(&w, 150.0)
        );
        w.destroy_body(deep).unwrap();
        for _ in 0..60 {
            w.step(&jobs, DT);
        }
        assert!(height(&w, 150.0) < -4.0, "{}", height(&w, 150.0));
    }
}

/// A copy of the ground stays for a while after the last body that needed it, then goes.
#[test]
fn copies_under_far_bodies_go_when_they_have_gone() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    batch_ground(&mut w, 60.0, 360.0);
    let squares = |w: &PhysicsWorld| w.stats().far_squares;
    w.step(&jobs, DT);
    assert_eq!(squares(&w), 0);
    let rods = chain(&mut w, 120, 0.5);
    w.step(&jobs, DT);
    let with = squares(&w);
    assert!((4..=8).contains(&with), "{with}");
    let stays = add(&mut w, BodyDesc::dynamic(at(0.0, 0.5, Z + 4.0)), cube(0.5));
    for b in &rods {
        w.destroy_body(*b).unwrap();
    }
    w.step(&jobs, DT);
    assert_eq!(squares(&w), with, "kept");
    for _ in 0..80 {
        w.step(&jobs, DT);
    }
    assert_eq!(squares(&w), 0);
    assert!((pos(&w, stays).y - 0.5).abs() < 0.01);
}

/// Crates on a row 6.6 km long, just inside what one region's frame holds, stand and go to sleep all along it,
/// though a coordinate is rounded to 0.24 mm at its ends.
#[test]
fn loads_at_the_end_of_a_frame_stand() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    let (mut slabs, mut crates) = (Vec::new(), Vec::new());
    for i in 0..66 {
        let x = -3300.0 + 100.0 * f64::from(i);
        let long = |y| ColliderDesc::new(ShapeRef::cuboid(Vec3::new(50.0, y, 2.0)));
        add(&mut w, BodyDesc::fixed(at(x, -0.5, Z)), long(0.5));
        slabs.push(add(&mut w, BodyDesc::dynamic(at(x, 0.5, Z)), long(0.5)));
        for up in 0..3 {
            let p = at(x + 48.0, 1.25 + 0.5 * f64::from(up), Z);
            crates.push((add(&mut w, BodyDesc::dynamic(p), cube(0.25)), p));
        }
    }
    for _ in 0..300 {
        w.step(&jobs, DT);
    }
    assert_eq!(w.stats().split_groups, 0);
    assert_eq!(regions_of(&w, &slabs).len(), 1);
    for (b, p) in &crates {
        let off = apart(w.body_pose(*b).unwrap().0 .0, p.0);
        assert!(off < 0.03, "{off} m from {p:?}");
        assert_eq!(w.is_sleeping(*b), Some(true), "{p:?}");
    }
}

/// A group that reaches further than a region's frame is still cut, and counted.
#[test]
fn a_group_past_a_frames_range_is_cut() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    let mut bodies = Vec::new();
    for i in 0..45 {
        bodies.push(add(
            &mut w,
            BodyDesc {
                gravity_scale: 0.0,
                ..BodyDesc::dynamic(at(-4400.0 + 200.0 * f64::from(i), 0.5, Z))
            },
            ColliderDesc::new(ShapeRef::cuboid(Vec3::new(100.0, 0.5, 0.5))),
        ));
    }
    w.step(&jobs, DT);
    w.step(&jobs, DT);
    assert_eq!(w.stats().split_groups, 1);
    let grid = *w.region_grid().unwrap();
    for b in &bodies {
        let p = w.body_pose(*b).unwrap().0;
        assert_eq!(w.body_region(*b), Some(grid.region_of(p)));
    }
}

/// A long row asleep is still in one region, so a slab of it that is struck pushes its neighbours in the
/// same tick, whichever side of the seam it is on.
#[test]
fn a_struck_slab_of_a_sleeping_row_moves_its_neighbour() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    floor(&mut w, 120.0);
    let slabs = row(&mut w, 41);
    for _ in 0..300 {
        w.step(&jobs, DT);
    }
    assert!(slabs.iter().all(|b| w.is_sleeping(*b) == Some(true)));
    assert_eq!(regions_of(&w, &slabs).len(), 1);
    // The slab over the seam and the one before it.
    let (a, b) = (slabs[19], slabs[20]);
    let gap = pos(&w, b).x - pos(&w, a).x;
    w.set_velocity(a, Vec3::new(6.0, 0.0, 0.0), Vec3::ZERO)
        .unwrap();
    w.step(&jobs, DT);
    let now = pos(&w, b).x - pos(&w, a).x;
    assert!(now > gap - 0.01, "{gap} to {now}");
    assert!(w.body_velocity(b).unwrap().0.x > 0.1);
}

/// A chain and a loaded row, past their regions' margins, run the same with any number of
/// workers, and from a snapshot.
#[test]
fn groups_past_the_margin_are_deterministic() {
    let scene = || {
        let mut w = grid_world(256.0);
        batch_ground(&mut w, 60.0, 360.0);
        chain(&mut w, 100, 2.5);
        row(&mut w, 41);
        for i in 0..20 {
            let x = -76.0 + 8.0 * f64::from(i);
            add(&mut w, BodyDesc::dynamic(at(x, 1.6, Z + 1.0)), cube(0.25));
        }
        w
    };
    let (one, four) = (JobSystem::new(0), JobSystem::new(4));
    let (mut a, mut b) = (scene(), scene());
    let first = run(&mut a, &one, 60);
    assert_eq!(first, run(&mut b, &four, 60));
    let whole = a.snapshot();
    let then = run(&mut a, &one, 60);
    assert_eq!(then, run(&mut b, &four, 60));
    b.restore(&whole).unwrap();
    assert_eq!(then, run(&mut b, &four, 60));
}

/// On the in-house step a chain past the margin goes back to a body-state snapshot bit for bit, at once and
/// after a second more. A subset step of one end of it leaves the rest where it is.
#[test]
fn a_chain_past_the_margin_rewinds_and_steps_in_part() {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        in_house_detection: true,
        in_house_step: true,
        ..desc(Some(256.0), WorldPos::ORIGIN)
    })
    .unwrap();
    batch_ground(&mut w, 60.0, 360.0);
    let rods = chain(&mut w, 120, 0.4);
    for start in [5, 20] {
        run(&mut w, &jobs, start);
        let snap = w
            .snapshot_filtered(&PhysicsSnapshotFilter::moving())
            .unwrap();
        let first = run(&mut w, &jobs, 20);
        for later in [0, 60] {
            run(&mut w, &jobs, later);
            w.restore(&snap).unwrap();
            assert!(
                first == run(&mut w, &jobs, 20),
                "from {start}, {later} later"
            );
        }
    }
    let still: Vec<DVec3> = rods[..60].iter().map(|b| pos(&w, *b)).collect();
    for b in &rods[100..] {
        w.set_velocity(*b, Vec3::new(0.0, 1.0, 1.0), Vec3::ZERO)
            .unwrap();
    }
    for _ in 0..30 {
        w.step_subset(&jobs, DT, &rods[90..]).unwrap();
    }
    for (b, was) in rods.iter().zip(&still) {
        assert_eq!(pos(&w, *b), *was);
    }
    for b in &rods[90..] {
        assert!(pos(&w, *b).y > 0.18, "{:?}", pos(&w, *b));
    }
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

/// The same with what the crowd lacks: bodies on static hooks of the next region and crates on a
/// kinematic platform that slides over the seam, on 0 and 2 workers and after a full restore.
#[test]
fn hooks_and_platforms_are_deterministic() {
    let scene = || {
        let mut w = grid_world(256.0);
        let platform = add(
            &mut w,
            BodyDesc::kinematic(at(0.0, -0.5, Z)),
            ColliderDesc::new(ShapeRef::cuboid(Vec3::new(85.0, 0.5, 3.0))),
        );
        for i in 0..20 {
            let x = -10.0 + f64::from(i);
            add(&mut w, BodyDesc::dynamic(at(x, 0.5, Z)), cube(0.45));
            let z = Z + 10.0 + 2.0 * f64::from(i);
            let hook = add(&mut w, BodyDesc::fixed(at(-1.0, 20.0, z)), cube(0.2));
            let bob = add(
                &mut w,
                BodyDesc {
                    linear_velocity: Vec3::new(2.0 + 0.2 * i as f32, 0.0, 0.0),
                    ..BodyDesc::dynamic(at(-1.0, 15.0, z))
                },
                cube(0.3),
            );
            let up = Transform {
                translation: Vec3::new(0.0, 5.0, 0.0),
                ..Transform::IDENTITY
            };
            w.create_joint(&JointDesc {
                frame_b: up,
                ..JointDesc::new(hook, Some(bob), JointKind::Spherical)
            })
            .unwrap();
        }
        (w, platform)
    };
    let run = |w: &mut PhysicsWorld, platform, jobs: &JobSystem, ticks: usize| -> Vec<u64> {
        (0..ticks)
            .map(|_| {
                let x = 6.0 * (w.tick() as f64 * 0.02).sin();
                w.set_kinematic_target(platform, at(x, -0.5, Z), Quat::IDENTITY)
                    .unwrap();
                w.step(jobs, DT);
                w.state_hash()
            })
            .collect()
    };
    let (mut w, platform) = scene();
    let reference = run(&mut w, platform, &JobSystem::new(0), 300);
    assert!(w.stats().transfers > 40, "{:?}", w.stats());
    let jobs = JobSystem::new(2);
    let (mut w, platform) = scene();
    assert!(run(&mut w, platform, &jobs, 100) == reference[..100]);
    let snap = w.snapshot();
    for _ in 0..2 {
        assert!(run(&mut w, platform, &jobs, 200) == reference[100..]);
        w.restore(&snap).unwrap();
    }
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
    // The ball comes down against the pile. On the in-house step (PHYS-10e) one that starts 0.05 mm aside in a world
    // without regions, as far as rounding has it off here, ends 6 mm aside. The next test has other starts.
    let bound = if one.w.desc().in_house_step {
        5e-3
    } else {
        2e-3
    };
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
        assert!(off < bound, "tick {t}: the ball is {off} m apart");
        let all = |s: &Subset| {
            let mut v = s.pile.clone();
            v.extend([s.far, s.awake, s.pusher, s.ball]);
            v
        };
        for (i, (a, b)) in all(&one).into_iter().zip(all(&two)).enumerate() {
            assert!(
                a == one.ball || apart(pos(&one.w, a), pos(&two.w, b)) < 2e-3,
                "body {i}"
            );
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

/// The same ball on the in-house step from 40 starts within 5 mm of each other: half end within 2 mm of where they do in a
/// world without regions, and none is over 10 mm off, wherever it meets the pile.
#[test]
fn a_ball_across_a_seam_ends_where_it_does_in_one_region() {
    let jobs = JobSystem::new(0);
    let mut rng = Rng(9);
    let mut off: Vec<f64> = (0..40)
        .map(|_| {
            let mut aside = || rng.range(5e-3) as f32;
            let by = Vec3::new(aside(), aside(), aside());
            let worlds = [
                desc(None, at(0.0, 0.0, Z)),
                desc(Some(256.0), WorldPos::ORIGIN),
            ];
            let mut worlds = worlds.map(|d| {
                let d = PhysicsWorldDesc {
                    in_house_detection: true,
                    in_house_step: true,
                    ..d
                };
                let mut s = subset_scene(PhysicsWorld::new(d).unwrap());
                let (from, turn) = s.w.body_pose(s.ball).unwrap();
                s.w.teleport_body(s.ball, from.offset(by), turn).unwrap();
                s.w.set_velocity(s.ball, Vec3::X * 12.0, Vec3::ZERO)
                    .unwrap();
                s
            });
            let mut worst = 0.0f64;
            for _ in 0..90 {
                for s in &mut worlds {
                    let listed = [s.ball];
                    s.w.step_subset(&jobs, DT, &listed).unwrap();
                }
                let [one, two] = &worlds;
                worst = worst.max(apart(pos(&one.w, one.ball), pos(&two.w, two.ball)));
            }
            worst
        })
        .collect();
    off.sort_by(f64::total_cmp);
    println!(
        "a ball across a seam: half {} m, most {} m",
        off[20], off[39]
    );
    assert!(off[20] < 2e-3 && off[39] < 1e-2, "{off:?}");
}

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
                    // At 4 speeds of 100 the last two sleep a tick apart. This is none of those.
                    linear_velocity: Vec3::new(8.6, 0.0, 0.0),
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

// ------------------------------------------------------------ joints to statics

/// Runs `scene` in a world with no regions and on a grid, step by step, and checks that the
/// bodies it gives keep within `within` metres of each other. Gives both worlds back, and how
/// often each body changed region.
fn beside_plain(
    ticks: usize,
    within: f64,
    scene: impl Fn(&mut PhysicsWorld) -> Vec<BodyHandle>,
) -> ([PhysicsWorld; 2], Vec<BodyHandle>, Vec<usize>) {
    let jobs = JobSystem::new(0);
    let (mut one, mut two) = (plain_world(), grid_world(256.0));
    let (a, b) = (scene(&mut one), scene(&mut two));
    assert_eq!(a, b, "the two worlds name bodies alike");
    let mut crossed = vec![0; a.len()];
    let mut was: Vec<_> = a.iter().map(|h| two.body_region(*h)).collect();
    for t in 0..ticks {
        one.step(&jobs, DT);
        two.step(&jobs, DT);
        for (i, h) in a.iter().enumerate() {
            let off = apart(pos(&one, *h), pos(&two, *h));
            assert!(off < within, "tick {t}: body {i} is {off} m away");
            let now = two.body_region(*h);
            crossed[i] += usize::from(now != was[i]);
            was[i] = now;
        }
    }
    ([one, two], a, crossed)
}

/// Bodies on joints to static bodies swing over the seam and back: the static stays where it is,
/// whichever side of the joint it is on, and the joint holds as it does without regions.
#[test]
fn a_body_on_a_static_hook_crosses_both_ways() {
    let scene = |w: &mut PhysicsWorld| {
        let mut out = Vec::new();
        for (i, z) in [0.0, 20.0].into_iter().enumerate() {
            let side = if i == 0 { -1.0 } else { 1.0 };
            let hook = add(w, BodyDesc::fixed(at(side, 20.0, Z + z)), cube(0.25));
            let bob = add(
                w,
                BodyDesc {
                    linear_velocity: Vec3::new(4.0, 0.0, 0.0),
                    can_sleep: false,
                    ..BodyDesc::dynamic(at(side, 15.0, Z + z))
                },
                cube(0.4),
            );
            let up = Transform {
                translation: Vec3::new(0.0, 5.0, 0.0),
                ..Transform::IDENTITY
            };
            let (body_a, body_b, frame_a, frame_b) = if i == 0 {
                (bob, hook, up, Transform::IDENTITY)
            } else {
                (hook, bob, Transform::IDENTITY, up)
            };
            w.create_joint(&JointDesc {
                frame_a,
                frame_b,
                ..JointDesc::new(body_a, Some(body_b), JointKind::Spherical)
            })
            .unwrap();
            out.extend([hook, bob]);
        }
        // A door over the seam, overlapping the post it hangs from: the joint turns their
        // contacts off, wherever the door is simulated.
        let post = add(w, BodyDesc::fixed(at(-0.3, 5.0, Z - 20.0)), cube(0.5));
        let door = add(
            w,
            BodyDesc {
                linear_velocity: Vec3::new(0.0, 0.0, -1.5),
                angular_velocity: Vec3::new(0.0, 1.5, 0.0),
                can_sleep: false,
                ..BodyDesc::dynamic(at(0.7, 5.0, Z - 20.0))
            },
            ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 0.4, 0.1))),
        );
        w.create_joint(&JointDesc {
            frame_a: frame(-1.0),
            contacts_enabled: false,
            ..JointDesc::new(
                door,
                Some(post),
                JointKind::Revolute {
                    axis: Vec3::new(0.0, 1.0, 0.0),
                    limits: None,
                },
            )
        })
        .unwrap();
        out.extend([post, door]);
        out
    };
    let ([_, mut w], bodies, crossed) = beside_plain(600, 0.02, scene);
    println!("on a hook: {crossed:?} crossings");
    for (i, n) in crossed.iter().enumerate() {
        assert!(if i % 2 == 0 { *n == 0 } else { *n >= 4 }, "{crossed:?}");
    }
    assert_eq!(w.stats().joints, 3);
    // The bodies' states of another tick, from the other side, go back with their joints.
    let jobs = JobSystem::new(0);
    let snap = w
        .snapshot_filtered(&PhysicsSnapshotFilter::default())
        .unwrap();
    let home = w.body_region(bodies[1]);
    let first = run(&mut w, &jobs, 200);
    while w.body_region(bodies[1]) == home {
        w.step(&jobs, DT);
    }
    w.restore(&snap).unwrap();
    assert_eq!(w.body_region(bodies[1]), home);
    let off = |hashes: Vec<u64>| hashes.iter().zip(&first).filter(|(a, b)| a != b).count();
    println!(
        "{} of 200 ticks differ after a restore",
        off(run(&mut w, &jobs, 200))
    );
    // Without its hook a bob falls, whichever region holds it.
    while w.body_region(bodies[1]) == w.body_region(bodies[0]) {
        w.step(&jobs, DT);
    }
    w.destroy_body(bodies[0]).unwrap();
    assert_eq!(w.stats().joints, 2);
    for _ in 0..60 {
        w.step(&jobs, DT);
    }
    assert!(pos(&w, bodies[1]).y < 12.0, "{:?}", pos(&w, bodies[1]));
}

/// Joining a body to a static of the next region leaves the static, what rests on it, its
/// queries and its snapshots alone; the joint follows a teleport of the static.
#[test]
fn a_joint_never_moves_a_static() {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        rewind_ticks: 8,
        ..desc(Some(256.0), WorldPos::ORIGIN)
    })
    .unwrap();
    // The slab and what rests on it are region (-1, 0)'s; the lamp under it is over the seam.
    let slab = add(
        &mut w,
        BodyDesc::fixed(at(-4.0, 9.5, Z)),
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(6.0, 0.5, 4.0))),
    );
    let crates: Vec<BodyHandle> = (0..3)
        .map(|i| {
            let x = -8.0 + 3.0 * f64::from(i);
            add(&mut w, BodyDesc::dynamic(at(x, 10.5, Z)), cube(0.5))
        })
        .collect();
    let lamp = add(&mut w, BodyDesc::dynamic(at(1.0, 7.0, Z)), cube(0.3));
    for _ in 0..3 {
        w.step(&jobs, DT);
    }
    let before = w
        .snapshot_filtered(&PhysicsSnapshotFilter::default())
        .unwrap();
    let home = w.body_region(slab);
    for (a, b, fa, fb) in [
        (
            lamp,
            slab,
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(5.0, -0.5, 0.0),
        ),
        (
            slab,
            lamp,
            Vec3::new(5.0, -0.5, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
        ),
    ] {
        let t = |translation| Transform {
            translation,
            ..Transform::IDENTITY
        };
        let joint = w
            .create_joint(&JointDesc {
                frame_a: t(fa),
                frame_b: t(fb),
                ..JointDesc::new(a, Some(b), JointKind::Spherical)
            })
            .unwrap();
        assert_eq!(w.body_region(slab), home, "the static stays");
        assert_ne!(w.body_region(lamp), home, "and so does the lamp");
        w.restore(&before).unwrap();
        if a == lamp {
            w.destroy_joint(joint).unwrap();
        }
    }
    let down = |w: &PhysicsWorld, x: f64, y: f64| {
        let ray = Ray::new(at(x, y, Z), Vec3::new(0.0, -1.0, 0.0), 30.0);
        w.query()
            .raycast(&ray, &QueryFilter::default())
            .map(|h| (h.body, h.distance))
    };
    for _ in 0..60 {
        w.step(&jobs, DT);
    }
    for c in &crates {
        assert!((pos(&w, *c).y - 10.5).abs() < 0.01, "{:?}", pos(&w, *c));
    }
    let hung = pos(&w, lamp);
    assert!((hung.y - 7.0).abs() < 0.05, "{hung:?}");
    // The rewind window is over: the slab answers under its own handle.
    let (body, distance) = down(&w, -1.0, 12.0).expect("the slab");
    assert_eq!(body, slab);
    assert!((distance - 2.0).abs() < 1e-3);
    // The slab goes up 1 m, and then into the region the lamp is in and out again.
    for to in [at(-4.0, 10.5, Z), at(80.0, 10.5, Z), at(-4.0, 10.5, Z)] {
        w.teleport_body(slab, to, Quat::IDENTITY).unwrap();
        w.wake_up(lamp).unwrap();
        let hook = DVec3::new(to.0.x - FAR + 5.0, 10.0, Z);
        // The lamp is set under its hook, so only the joint has to hold it there.
        let under = at(hook.x, 8.0, Z);
        w.teleport_body(lamp, under, Quat::IDENTITY).unwrap();
        w.set_velocity(lamp, Vec3::ZERO, Vec3::ZERO).unwrap();
        for _ in 0..60 {
            w.step(&jobs, DT);
        }
        let p = pos(&w, lamp);
        assert!(apart(p, DVec3::new(hook.x, 8.0, Z)) < 0.05, "{p:?}");
        assert_eq!(w.stats().joints, 1);
        assert_eq!(down(&w, hook.x - 1.0, 14.0).map(|h| h.0), Some(slab));
    }
    w.destroy_body(slab).unwrap();
    for _ in 0..60 {
        w.step(&jobs, DT);
    }
    assert_eq!(w.stats().joints, 0);
    assert!(pos(&w, lamp).y < 6.0);
}

// ------------------------------------------------------- filters in rewound views

/// Naming a body in a filter works in a view from before it crossed, however often it has: a
/// body that went to the next region and came back has had two handles in its first region.
#[test]
fn filters_name_a_crossed_body_in_a_rewound_view() {
    let jobs = JobSystem::new(0);
    let hit = |shape| ColliderDesc {
        hit_relevant: true,
        ..ColliderDesc::new(shape)
    };
    let mut w = grid_world(256.0);
    let mover = add(
        &mut w,
        BodyDesc {
            can_sleep: false,
            gravity_scale: 0.0,
            ..BodyDesc::dynamic(at(-0.5, 5.0, Z))
        },
        hit(ShapeRef::sphere(0.5)),
    );
    // Behind the mover, seen from above, and never moving.
    let other = add(
        &mut w,
        BodyDesc::kinematic(at(0.0, 2.0, Z)),
        hit(ShapeRef::cuboid(Vec3::new(3.0, 0.5, 3.0))),
    );
    let mut regions = Vec::new();
    for t in 0..12 {
        // Out for four ticks, back for four, out again.
        let v = if (t / 4) % 2 == 0 { 15.0 } else { -15.0 };
        w.set_velocity(mover, Vec3::new(v, 0.0, 0.0), Vec3::ZERO)
            .unwrap();
        w.step(&jobs, DT);
        regions.push(w.body_region(mover).unwrap());
    }
    regions.dedup();
    assert_eq!(regions.len(), 4, "out, back and out: {regions:?}");
    let query = w.query();
    let rewind = w.rewind().unwrap();
    let c = w.colliders_of(mover)[0];
    let down = Vec3::new(0.0, -1.0, 0.0);
    let check = |q: &SceneQuery, p: WorldPos, what: &str| {
        let from = p.offset(Vec3::new(0.0, 3.0, 0.0));
        let ray = Ray::new(from, down, 10.0);
        let all = QueryFilter::default();
        let seen = |f: &QueryFilter| q.raycast(&ray, f).map(|h| h.body);
        assert_eq!(seen(&all), Some(mover), "{what}");
        assert_eq!(
            seen(&all.exclude_body(mover)),
            Some(other),
            "{what}: exclude"
        );
        assert_eq!(
            seen(&all.exclude_body(other)),
            Some(mover),
            "{what}: exclude"
        );
        let only = |b| {
            let mut f = all;
            f.only = Some(b);
            f
        };
        assert_eq!(seen(&only(mover)), Some(mover), "{what}: only");
        assert_eq!(seen(&only(other)), Some(other), "{what}: only");
        // A sweep that starts inside the mover's own hitbox, as a shot does.
        let shot = Projectile {
            from: p,
            velocity: down * 600.0,
            radius: 0.05,
            dt: DT as f32,
        };
        let own = q.sweep_projectile(&shot, &all.exclude_body(mover));
        assert_eq!(own.map(|h| h.body), Some(other), "{what}: sweep");
        let mut near = Vec::new();
        q.overlap(
            &ShapeRef::sphere(1.0),
            p,
            Quat::IDENTITY,
            &only(mover),
            &mut near,
        );
        assert_eq!(near.len(), 1, "{what}: overlap");
    };
    for tick in 1..12 {
        for f in [0.0, 0.5] {
            let t = TickTime::new(tick, f);
            let view = rewind.view_at(&query, t).unwrap();
            check(
                &view,
                rewind.pose_at(c, t).unwrap().0,
                &format!("{tick}+{f}"),
            );
        }
    }
    check(&query, w.body_pose(mover).unwrap().0, "live");
    // Gone since, it can still be named.
    w.destroy_body(mover).unwrap();
    let query = w.query();
    let rewind = w.rewind().unwrap();
    for tick in 1..12 {
        let t = TickTime::new(tick, 0.0);
        let view = rewind.view_at(&query, t).unwrap();
        check(
            &view,
            rewind.pose_at(c, t).unwrap().0,
            &format!("gone, {tick}"),
        );
    }
}

// ------------------------------------------------------------ kinematic bodies

/// Crates ride a kinematic platform 170 m long that lies over the seam, too long for one region:
/// each stands on it in its own region, as without regions.
#[test]
fn crates_ride_a_long_platform_over_a_seam() {
    let jobs = JobSystem::new(0);
    let place = |w: &mut PhysicsWorld| {
        let platform = add(
            w,
            BodyDesc::kinematic(at(0.0, -0.5, Z)),
            ColliderDesc::new(ShapeRef::cuboid(Vec3::new(85.0, 0.5, 3.0))),
        );
        let crates: Vec<BodyHandle> = [-80.0, -30.0, -0.2, 1.5, 30.0, 80.0]
            .into_iter()
            .map(|x| add(w, BodyDesc::dynamic(at(x, 0.5, Z)), cube(0.5)))
            .collect();
        (platform, crates)
    };
    let (mut one, mut two) = (plain_world(), grid_world(256.0));
    let (platform, crates) = place(&mut one);
    assert_eq!(place(&mut two), (platform, crates.clone()));
    let grid = *two.region_grid().unwrap();
    let mut x = 0.0;
    let mut move_both = |one: &mut PhysicsWorld, two: &mut PhysicsWorld, dx: f64, y: f64| {
        x += dx;
        for w in [&mut *one, &mut *two] {
            w.set_kinematic_target(platform, at(x, y - 0.5, Z), Quat::IDENTITY)
                .unwrap();
            w.step(&jobs, DT);
        }
        for (i, c) in crates.iter().enumerate() {
            let (a, b) = (pos(one, *c), pos(two, *c));
            assert!(apart(a, b) < 0.02, "crate {i}: {a:?} {b:?}");
            assert!(b.y - y > 0.45, "crate {i} at {b:?} on {y}");
        }
        assert_eq!(two.stats().split_groups, 0);
    };
    // 3 m/s to the right for 2 s, which takes a crate over the seam, then to a stop.
    for t in 0..150 {
        move_both(
            &mut one,
            &mut two,
            (0.05 * (150.0 - f64::from(t)) / 30.0).min(0.05),
            0.0,
        );
    }
    assert!(two.stats().transfers > 0);
    for c in &crates {
        let p = two.body_pose(*c).unwrap().0;
        assert_eq!(two.body_region(*c), Some(grid.region_of(p)));
    }
    for _ in 0..240 {
        move_both(&mut one, &mut two, 0.0, 0.0);
    }
    for c in &crates {
        assert_eq!(two.is_sleeping(*c), Some(true), "asleep on the platform");
    }
    // It lifts them from their sleep, and they fall when it goes.
    for t in 1..=30 {
        move_both(&mut one, &mut two, 0.0, 0.02 * f64::from(t));
    }
    for _ in 0..240 {
        move_both(&mut one, &mut two, 0.0, 0.6);
    }
    assert!(crates.iter().all(|c| two.is_sleeping(*c) == Some(true)));
    for w in [&mut one, &mut two] {
        w.destroy_body(platform).unwrap();
        for _ in 0..30 {
            w.step(&jobs, DT);
        }
        for c in &crates {
            assert!(pos(w, *c).y < 0.5, "{:?}", pos(w, *c));
        }
    }
}

/// A kinematic body of one region runs into a crate asleep in the next, in a full step and in a
/// subset step that does not list the crate.
#[test]
fn a_pusher_wakes_a_sleeping_crate_of_the_next_region() {
    let jobs = JobSystem::new(0);
    for subset in [false, true] {
        let mut ends = Vec::new();
        for mut w in [plain_world(), grid_world(256.0)] {
            floor(&mut w, 20.0);
            let c = add(&mut w, BodyDesc::dynamic(at(0.6, 0.5, Z)), cube(0.5));
            let pusher = add(&mut w, BodyDesc::kinematic(at(-6.0, 0.5, Z)), cube(0.5));
            for _ in 0..120 {
                w.step(&jobs, DT);
            }
            assert_eq!(w.is_sleeping(c), Some(true));
            for t in 1..=60 {
                // It meets the crate between two ticks, not at one.
                let x = -6.03 + 0.1 * f64::from(t);
                w.set_kinematic_target(pusher, at(x, 0.5, Z), Quat::IDENTITY)
                    .unwrap();
                if subset {
                    w.step_subset(&jobs, DT, &[]).unwrap();
                } else {
                    w.step(&jobs, DT);
                }
            }
            ends.push(pos(&w, c));
        }
        assert!(apart(ends[0], ends[1]) < 0.01, "{subset}: {ends:?}");
        let moved = ends[1].x > 0.8;
        assert_eq!(moved, !subset, "{ends:?}");
    }
}

// ------------------------------------------------------------ which region holds a group

/// A row that only the region of a later member can hold goes there whole.
#[test]
fn a_group_goes_to_whichever_members_region_fits() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    floor(&mut w, 100.0);
    // From x = 60 back to x = -68: the region right of the seam reaches x = -64 only.
    let row: Vec<BodyHandle> = (0..17)
        .map(|i| {
            add(
                &mut w,
                BodyDesc::dynamic(at(60.0 - 8.0 * f64::from(i), 0.5, Z)),
                ColliderDesc::new(ShapeRef::cuboid(Vec3::new(4.0, 0.5, 0.5))),
            )
        })
        .collect();
    let (first, last) = (w.body_region(row[0]), w.body_region(row[16]));
    assert_ne!(first, last);
    w.step(&jobs, DT);
    for _ in 0..30 {
        w.step(&jobs, DT);
        let s = w.stats();
        assert_eq!((s.seam_groups, s.split_groups), (1, 0), "{s:?}");
    }
    for b in &row {
        assert_eq!(w.body_region(*b), last);
    }
}

// ------------------------------------------------------------ restores

/// Restoring every body's state, statics included, leaves a sleeping pile on a static's copy
/// asleep.
#[test]
fn a_restore_leaves_a_pile_asleep_on_a_static_of_the_next_region() {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    let slab = add(
        &mut w,
        BodyDesc::fixed(at(-5.0, -0.5, Z)),
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 5.0))),
    );
    let pile: Vec<BodyHandle> = (0..4)
        .map(|i| {
            let (x, y) = (5.0 + f64::from(i % 2), 0.5 + f64::from(i / 2));
            add(&mut w, BodyDesc::dynamic(at(x, y, Z)), cube(0.5))
        })
        .collect();
    assert_ne!(w.body_region(slab), w.body_region(pile[0]));
    for _ in 0..240 {
        w.step(&jobs, DT);
    }
    let asleep = |w: &PhysicsWorld| pile.iter().all(|b| w.is_sleeping(*b) == Some(true));
    assert!(asleep(&w));
    let snap = w
        .snapshot_filtered(&PhysicsSnapshotFilter {
            bodies: BodySelection::All,
        })
        .unwrap();
    for _ in 0..5 {
        w.restore(&snap).unwrap();
        w.step(&jobs, DT);
        assert!(asleep(&w), "the restore woke the pile");
    }
    // A static that had moved goes back, and its copy with it.
    w.teleport_body(slab, at(-5.0, -20.5, Z), Quat::IDENTITY)
        .unwrap();
    for _ in 0..20 {
        w.step(&jobs, DT);
    }
    assert!(pos(&w, pile[0]).y < 0.2);
    w.restore(&snap).unwrap();
    for _ in 0..60 {
        w.step(&jobs, DT);
    }
    assert!((pos(&w, pile[0]).y - 0.5).abs() < 0.01);
}
