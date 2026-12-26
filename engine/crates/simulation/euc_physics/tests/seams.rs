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
            violations += u32::from(off != 0.0);
            out.from_reference = out.from_reference.max(off);
            out.from_f64_position = out.from_f64_position.max(apart(now.0, *f));
        }
    }
    let s = w.stats();
    assert_eq!(s.transfers, out.crossings);
    assert_eq!((s.seam_groups, s.beyond_margin), (0, 0));
    println!("ballistic: {n} bodies, {ticks} ticks, {size} m regions: {out:?}");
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

/// What [`loaded_cut`] measured, in metres and m/s.
#[derive(Debug)]
struct Loaded {
    /// How far a crate sank while the row was cut: on a slab of its own region, and on one the
    /// other region holds.
    own: f64,
    across: f64,
    /// Once the row is whole again: the fastest any crate went, and the most one rose above
    /// where it was put.
    speed: f32,
    rise: f64,
    /// The crates over the cut at the end: how high each centre is, and all crates' speed.
    ends: Vec<f64>,
    rest: f32,
}

/// Crates stand on a row of slabs too long for one region, two of them on a slab that the other
/// region holds. After `ticks` the row is made short enough for one region, and runs for 10 s.
fn loaded_cut(ticks: usize) -> Loaded {
    let jobs = JobSystem::new(0);
    let mut w = grid_world(256.0);
    floor(&mut w, 120.0);
    // Slabs 4 m long and 1 m high, one of them centred just over the seam.
    let row: Vec<BodyHandle> = (0..41)
        .map(|i| {
            add(
                &mut w,
                BodyDesc::dynamic(at(-79.9 + 4.0 * f64::from(i), 0.5, Z)),
                ColliderDesc::new(ShapeRef::cuboid(Vec3::new(2.0, 0.5, 2.0))),
            )
        })
        .collect();
    // The slab over the seam spans x = -1.9 to 2.1 and is region (0, 0)'s, as is x >= 0.
    let xs = [-3.0, -1.2, -0.4, 1.0, 3.0];
    let across = |x: f64| x > -1.9 && x < 0.0;
    // One step first: it finds the contacts that make the row one group.
    w.step(&jobs, DT);
    let loads = xs.map(|x| add(&mut w, BodyDesc::dynamic(at(x, 1.25, Z)), cube(0.25)));
    let mut out = Loaded {
        own: 0.0,
        across: 0.0,
        speed: 0.0,
        rise: 0.0,
        ends: Vec::new(),
        rest: 0.0,
    };
    for _ in 0..ticks {
        w.step(&jobs, DT);
        assert_eq!(w.stats().split_groups, 1);
        for (x, b) in xs.iter().zip(&loads) {
            let sunk = 1.25 - pos(&w, *b).y;
            let most = if across(*x) {
                &mut out.across
            } else {
                &mut out.own
            };
            *most = most.max(sunk);
        }
    }
    // Ten slabs from each end leave 84 m, which one region holds.
    for b in row[..10].iter().chain(&row[31..]) {
        w.destroy_body(*b).unwrap();
    }
    for _ in 0..600 {
        w.step(&jobs, DT);
        assert_eq!(w.stats().split_groups, 0);
        out.rest = 0.0;
        for b in &loads {
            let v = w.body_velocity(*b).unwrap().0.length();
            out.speed = out.speed.max(v);
            out.rest = out.rest.max(v);
            out.rise = out.rise.max(pos(&w, *b).y - 1.25);
        }
    }
    out.ends = xs
        .iter()
        .zip(&loads)
        .filter(|(x, _)| across(**x))
        .map(|(_, b)| pos(&w, *b).y)
        .collect();
    out
}

/// The limit PHYS-53 owns: a contact across a cut is not solved, so a crate on a slab the other
/// region holds falls into it while the row is cut. Once the row is whole a crate that is still
/// in the slab's upper part comes back out on top. One that has gone down to the floor's copy
/// stays there and the slab ends up resting on it. Neither is thrown.
#[test]
fn loads_across_a_cut_sink_and_recover_without_being_thrown() {
    let (brief, long) = (loaded_cut(12), loaded_cut(120));
    println!("cut for 12 ticks {brief:?}\ncut for 120 ticks {long:?}");
    for l in [&brief, &long] {
        assert!(l.own < 0.03, "contacts inside a region hold: {l:?}");
        assert!(l.rest < 0.01, "{l:?}");
        assert!(l.speed < 2.0 && l.rise < 0.5, "not thrown: {l:?}");
    }
    assert!(brief.across > 0.15 && brief.across < 0.3, "{brief:?}");
    assert!(
        brief.ends.iter().all(|y| (y - 1.25).abs() < 0.03),
        "{brief:?}"
    );
    // The floor stops them: 1 m down, not through.
    assert!(long.across > 0.95 && long.across < 1.03, "{long:?}");
    assert!(long.ends.iter().all(|y| *y > 0.2), "{long:?}");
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
