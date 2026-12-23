//! PHYS-57: a fast body passes over the seams of a road it does not touch, and nothing that
//! stopped a body before lets it through now. The second is asked tick by tick: every step is
//! taken twice from one snapshot, with the contacts that the motion does not reach and without.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

const DT: f64 = 1.0 / 60.0;
/// Half of a car's box.
const CAR: Vec3 = Vec3::new(0.9, 0.35, 2.2);
const LANES: u32 = 60;

fn world(gravity: Vec3) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        gravity,
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn add(w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef) -> BodyHandle {
    let b = w.create_body(body).unwrap();
    w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
    b
}

fn corners(half: Vec3) -> Vec<Vec3> {
    (0..8)
        .map(|i| {
            let side = |bit: u32, h: f32| if i & bit == 0 { -h } else { h };
            Vec3::new(side(1, half.x), side(2, half.y), side(4, half.z))
        })
        .collect()
}

/// What two slabs laid end to end are made of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Road {
    Boxes,
    Hulls,
    /// A closed mesh each.
    Meshes,
    /// One static batch.
    Batch,
    /// A height field each, 5 m to a cell along the road.
    Fields,
}

fn lane_x(lane: u32) -> f32 {
    lane as f32 * 4.0 - 118.0
}

const WIDE: f32 = 150.0;

fn lay(w: &mut PhysicsWorld, road: Road, seam: WorldPos, tilt: Quat, half_length: f32) {
    let (up, ahead) = (tilt.rotate(Vec3::Y), tilt.rotate(-Vec3::Z));
    let half = Vec3::new(WIDE, 1.0, half_length);
    let middles = [-1.0f32, 1.0].map(|side| ahead * (half_length * side) - up);
    if road == Road::Batch {
        let part = |p: Vec3| StaticBatchPart {
            shape: PartShape::Cuboid([half.x, half.y, half.z]),
            translation: [p.x, p.y, p.z],
            rotation: [tilt.x, tilt.y, tilt.z, tilt.w],
            material: 0,
            layer: 0,
            user_tag: 0,
        };
        let data = StaticBatchData {
            origin: [seam.0.x, seam.0.y, seam.0.z],
            parts: middles.map(part).to_vec(),
            ..StaticBatchData::default()
        };
        let batch = PreparedStaticBatch::prepare(&data, w.desc().regions.as_ref()).unwrap();
        w.insert_static_batch(&batch).unwrap();
        return;
    }
    for p in middles {
        let (shape, p) = match road {
            Road::Boxes | Road::Batch => (ShapeRef::cuboid(half), p),
            Road::Hulls => {
                // One a lane, for the 10 m cap on a hull.
                for lane in 0..LANES {
                    let half = Vec3::new(1.9, 1.0, half_length);
                    let body = BodyDesc {
                        rotation: tilt,
                        ..BodyDesc::fixed(seam.offset(p + Vec3::X * lane_x(lane)))
                    };
                    let points = corners(half);
                    add(w, &body, ShapeRef::ConvexHull { points });
                }
                continue;
            }
            Road::Meshes => {
                // Two triangles a side, wound outwards.
                let sides: [[u32; 4]; 6] = [
                    [0, 4, 6, 2],
                    [1, 3, 7, 5],
                    [0, 1, 5, 4],
                    [2, 6, 7, 3],
                    [0, 2, 3, 1],
                    [4, 5, 7, 6],
                ];
                let indices = sides
                    .iter()
                    .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
                    .collect();
                let vertices = corners(half);
                (ShapeRef::TriMesh { vertices, indices }, p)
            }
            Road::Fields => {
                let rows = (half_length / 2.5) as u32 + 1;
                let field = ShapeRef::HeightField {
                    rows,
                    cols: 2,
                    heights: vec![0.0; rows as usize * 2],
                    scale: Vec3::new(2.0 * WIDE, 1.0, 2.0 * half_length),
                };
                (field, p + up)
            }
        };
        let body = BodyDesc {
            rotation: tilt,
            ..BodyDesc::fixed(seam.offset(p))
        };
        add(w, &body, shape);
    }
}

#[derive(Clone, Copy, Debug)]
struct Pass {
    road: Road,
    degrees: f32,
    speed: f32,
    height: f32,
    half_length: f32,
}

impl Pass {
    /// `LANES` cars side by side glide over the seam, each a part of a tick's way further back;
    /// how many of them it slowed, turned or lifted.
    fn caught(self) -> u32 {
        self.caught_in(world(Vec3::ZERO), WorldPos::ORIGIN)
    }

    fn caught_in(self, mut w: PhysicsWorld, seam: WorldPos) -> u32 {
        let tilt = Quat::from_axis_angle(Vec3::X, self.degrees.to_radians());
        let (up, ahead) = (tilt.rotate(Vec3::Y), tilt.rotate(-Vec3::Z));
        lay(&mut w, self.road, seam, tilt, self.half_length);
        let tick = self.speed / 60.0;
        let cars: Vec<_> = (0..LANES)
            .map(|i| {
                let back = CAR.z + 1.5 + tick * i as f32 / LANES as f32;
                let p = Vec3::X * lane_x(i) + up * (self.height + CAR.y) - ahead * back;
                let body = BodyDesc {
                    rotation: tilt,
                    linear_velocity: ahead * self.speed,
                    ..BodyDesc::dynamic(seam.offset(p))
                };
                let shape = if i % 2 == 0 {
                    ShapeRef::cuboid(CAR)
                } else {
                    ShapeRef::ConvexHull {
                        points: corners(CAR),
                    }
                };
                add(&mut w, &body, shape)
            })
            .collect();
        let jobs = JobSystem::new(0);
        for _ in 0..(8.0 / tick) as u32 + 2 {
            w.step(&jobs, DT);
        }
        let changed = |car: &&BodyHandle| {
            let (v, turn) = w.body_velocity(**car).unwrap();
            (v - ahead * self.speed).length() > 1e-3 * self.speed || turn.length() > 1e-3
        };
        cars.iter().filter(changed).count() as u32
    }
}

fn passes(road: Road) -> impl Iterator<Item = Pass> {
    let half_length = if road == Road::Hulls { 10.0 } else { 50.0 };
    let degrees = [0.0f32, 3.0, 6.0, 12.0, 20.0].into_iter();
    let speeds = [20.0f32, 36.7, 60.0, 80.0];
    let heights = [0.021f32, 0.05, 0.1, 0.28, 0.45];
    let rows = degrees.flat_map(move |d| speeds.map(|s| (d, s)));
    rows.flat_map(move |(degrees, speed)| {
        heights.map(|height| Pass {
            road,
            degrees,
            speed,
            height,
            half_length,
        })
    })
}

#[test]
fn a_fast_box_passes_over_every_seam() {
    use Road::*;
    for road in [Boxes, Hulls, Meshes, Batch, Fields] {
        let (mut before, mut after, mut all) = (0, 0, 0);
        for pass in passes(road) {
            let kept = faults::set_unreached_kept(true);
            before += pass.caught();
            faults::set_unreached_kept(false);
            let caught = pass.caught();
            faults::set_unreached_kept(kept);
            if caught > 0 {
                println!("{pass:?}: {caught} of {LANES}");
            }
            after += caught;
            all += LANES;
        }
        println!("{road:?}: {before} caught before, {after} now, of {all}");
        assert!(before > 0 && after == 0, "{road:?}: {after} of {all}");
    }
}

/// The proof is on the slabs' support points, whose numbers are as long as the slabs.
#[test]
fn a_slab_may_be_kilometres_long() {
    for half_length in [1_000.0, 4_000.0] {
        for height in [0.03, 0.28] {
            let pass = Pass {
                road: Road::Boxes,
                degrees: 6.0,
                speed: 36.7,
                height,
                half_length,
            };
            assert_eq!(pass.caught(), 0, "{pass:?}");
        }
    }
}

/// The seam on the edge of two regions, so each slab is the other region's and the car crosses.
#[test]
fn a_seam_on_a_region_edge_is_passed_too() {
    let edge = WorldPos(DVec3::new(1_024.0, 0.0, 73.0 * 2_048.0));
    for road in [Road::Boxes, Road::Batch] {
        for (degrees, speed) in [(0.0, 60.0), (6.0, 36.7), (12.0, 80.0)] {
            let w = PhysicsWorld::new(PhysicsWorldDesc {
                gravity: Vec3::ZERO,
                deterministic: true,
                origin: edge,
                regions: Some(RegionGrid::new(WorldPos::ORIGIN, 2_048.0).unwrap()),
                ..PhysicsWorldDesc::default()
            });
            let pass = Pass {
                road,
                degrees,
                speed,
                height: 0.28,
                half_length: 30.0,
            };
            assert_eq!(pass.caught_in(w.unwrap(), edge), 0, "{pass:?}");
        }
    }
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

    /// Uniform in `[-1, 1)`.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
    }

    fn vec(&mut self) -> Vec3 {
        Vec3::new(self.unit(), self.unit(), self.unit())
    }
}

/// How deep things are in one another, by the scene's own measure, a number per thing.
type Depths<'a> = &'a dyn Fn(&PhysicsWorld) -> Vec<f32>;

/// What a scene's ticks showed.
#[derive(Debug, Default)]
struct Paired {
    /// Things times ticks.
    seen: u32,
    /// Ticks that the change moved.
    moved: u32,
    /// Deeper than 2 cm after a tick that began less deep: before, and now.
    sunk: [u32; 2],
    /// The most that one tick sinks a thing further than it did.
    deeper: f32,
}

/// Runs the scene as it was before PHYS-57, and takes every tick from the same state with the
/// change as well.
fn pair(w: &mut PhysicsWorld, ticks: u32, depths: Depths, out: &mut Paired) {
    let jobs = JobSystem::new(0);
    for _ in 0..ticks {
        let (from, start) = (w.snapshot(), depths(w));
        let kept = faults::set_unreached_kept(false);
        w.step(&jobs, DT);
        let (now, hash) = (depths(w), w.state_hash());
        w.restore(&from).unwrap();
        faults::set_unreached_kept(true);
        w.step(&jobs, DT);
        faults::set_unreached_kept(kept);
        out.moved += u32::from(hash != w.state_hash());
        for ((start, now), before) in start.into_iter().zip(now).zip(depths(w)) {
            out.seen += 1;
            if start < 0.02 {
                out.sunk[0] += u32::from(before > 0.02);
                out.sunk[1] += u32::from(now > 0.02);
                out.deeper = out.deeper.max(now.max(0.0) - before.max(0.0));
            }
        }
    }
}

const ROOM: Vec3 = Vec3::new(6.0, 4.0, 8.0);

/// A closed room whose six walls are four slabs each, 4 cm thick, or all one mesh, and in it 24
/// bodies of every shape that bounce off the walls and pass through each other. Each comes with
/// the points and the radius of its solid.
fn room(
    mesh: bool,
    ccd: Ccd,
    speed: f32,
    spin: f32,
    seed: u64,
) -> (PhysicsWorld, Vec<(BodyHandle, Vec<Vec3>, f32)>) {
    const THICK: f32 = 0.02;
    let layer = CollisionLayer::new(1).unwrap();
    let mut desc = PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    };
    desc.matrix.set(layer, layer, false);
    let bouncy = PhysicsMaterial {
        dynamic_friction: 0.2,
        restitution: 1.0,
        restitution_combine: CombineMode::Max,
        ..PhysicsMaterial::default()
    };
    let material = desc.materials.add(bouncy).unwrap();
    let mut w = PhysicsWorld::new(desc).unwrap();
    let size = [ROOM.x, ROOM.y, ROOM.z];
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for (axis, side, quarter) in
        (0..24).map(|i| (i / 8, if i % 8 < 4 { -1.0f32 } else { 1.0 }, i % 4))
    {
        let (mut at, mut half) = ([0.0f32; 3], [THICK; 3]);
        at[axis] = side * (size[axis] + THICK);
        for (j, sign) in [
            ((axis + 1) % 3, quarter & 1),
            ((axis + 2) % 3, quarter >> 1),
        ] {
            half[j] = size[j] / 2.0;
            at[j] = (sign as f32 - 0.5) * size[j];
        }
        let p = WorldPos::ORIGIN.offset(Vec3::new(at[0], at[1], at[2]));
        if mesh {
            let first = vertices.len() as u32;
            let face = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            vertices.extend(face.map(|(a, b)| {
                let mut c = at;
                c[axis] = side * size[axis];
                c[(axis + 1) % 3] += a * half[(axis + 1) % 3];
                c[(axis + 2) % 3] += b * half[(axis + 2) % 3];
                Vec3::new(c[0], c[1], c[2])
            }));
            // Wound to face into the room.
            for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
                let (b, c) = if side < 0.0 { (b, c) } else { (c, b) };
                indices.push([first + a, first + b, first + c]);
            }
        } else {
            let half = Vec3::new(half[0], half[1], half[2]);
            add(&mut w, &BodyDesc::fixed(p), ShapeRef::cuboid(half));
        }
    }
    if mesh {
        let walls = ShapeRef::TriMesh { vertices, indices };
        add(&mut w, &BodyDesc::fixed(WorldPos::ORIGIN), walls);
    }
    let mut rng = Rng(seed);
    let bodies = (0..24)
        .map(|i| {
            let (x, y, z) = (rng.unit(), rng.unit(), rng.unit());
            let half = Vec3::new(0.3 + 0.2 * x, 0.15 + 0.1 * y, 0.45 + 0.3 * z);
            let (shape, points, radius) = match i % 4 {
                0 => (ShapeRef::cuboid(half), corners(half), 0.0),
                1 => {
                    let points = corners(half);
                    (ShapeRef::ConvexHull { points }, corners(half), 0.0)
                }
                2 => (ShapeRef::sphere(0.2), vec![Vec3::ZERO], 0.2),
                _ => {
                    let ends = vec![Vec3::Y * 0.3, Vec3::Y * -0.3];
                    (ShapeRef::capsule(0.3, 0.15), ends, 0.15)
                }
            };
            let cell = |n: i32| n as f32;
            let p = Vec3::new(
                cell(i % 4) * 2.6 - 3.9,
                cell(i / 12) * 3.0 - 1.5,
                cell(i / 4 % 3) * 4.0 - 4.0,
            );
            let body = BodyDesc {
                rotation: Quat::from_axis_angle(rng.vec().normalize_or_zero(), rng.unit() * 3.0),
                linear_velocity: rng.vec().normalize_or_zero() * speed,
                angular_velocity: rng.vec() * spin,
                ccd,
                ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(p))
            };
            let handle = w.create_body(&body).unwrap();
            let collider = ColliderDesc {
                layer,
                material,
                ..ColliderDesc::new(shape)
            };
            w.attach_collider(handle, &collider).unwrap();
            (handle, points, radius)
        })
        .collect();
    (w, bodies)
}

#[test]
fn nothing_goes_deeper_into_a_wall_than_it_did() {
    for (speed, spin) in [
        (5.0, 2.0),
        (20.0, 5.0),
        (29.0, 20.0),
        (60.0, 5.0),
        (90.0, 10.0),
    ] {
        let mut paired = Paired::default();
        for seed in 0..16 {
            let ccd = [Ccd::Speculative, Ccd::Swept][seed as usize / 2 % 2];
            let (mut w, bodies) = room(seed % 2 == 1, ccd, speed, spin, seed);
            let depths = |w: &PhysicsWorld| {
                let deep = |(body, points, radius): &(BodyHandle, Vec<Vec3>, f32)| {
                    let (p, q) = w.body_pose(*body).unwrap();
                    let p = p.relative_to(WorldPos::ORIGIN);
                    let out = |c: &Vec3| {
                        let c = p + q.rotate(*c);
                        let out = (c.x.abs() - ROOM.x).max(c.y.abs() - ROOM.y);
                        out.max(c.z.abs() - ROOM.z)
                    };
                    points.iter().map(out).fold(f32::MIN, f32::max) + radius
                };
                bodies.iter().map(deep).collect()
            };
            pair(&mut w, 60, &depths, &mut paired);
        }
        println!("{speed} m/s, {spin} rad/s: {paired:?}");
        assert!(paired.sunk[1] <= paired.sunk[0], "{paired:?}");
        assert!(paired.deeper < 0.01, "{paired:?}");
        assert!(paired.moved > 0, "{paired:?}");
    }
}

/// How deep a ball is in a box, both given in the box's frame.
fn in_box(p: Vec3, half: Vec3, radius: f32) -> f32 {
    let out = Vec3::new(p.x.abs() - half.x, p.y.abs() - half.y, p.z.abs() - half.z);
    let outside = Vec3::new(out.x.max(0.0), out.y.max(0.0), out.z.max(0.0)).length();
    radius - outside - out.x.max(out.y).max(out.z).min(0.0)
}

/// 60 cars, each yawed and turning, at a 10 cm pole of its own that it hits or just misses.
#[test]
fn a_fast_box_goes_no_deeper_into_a_pole_than_it_did() {
    for speed in [20.0f32, 36.7, 60.0, 80.0] {
        let mut paired = Paired::default();
        for seed in 0..4 {
            let mut rng = Rng(seed);
            let mut w = world(Vec3::ZERO);
            let lanes: Vec<_> = (0..60)
                .map(|i| {
                    let lane = Vec3::X * (12.0 * i as f32 - 354.0);
                    let pole = ShapeRef::Cylinder {
                        half_height: 1.5,
                        radius: 0.05,
                    };
                    add(
                        &mut w,
                        &BodyDesc::fixed(WorldPos::ORIGIN.offset(lane)),
                        pole,
                    );
                    let back = 4.0 + rng.unit() * speed / 60.0;
                    let at = lane + Vec3::new(1.2 * rng.unit(), 0.0, back);
                    let yaw = 0.3 * rng.unit();
                    let car = BodyDesc {
                        rotation: Quat::from_axis_angle(Vec3::Y, yaw),
                        linear_velocity: Vec3::Z * -speed,
                        angular_velocity: Vec3::Y * (3.0 * rng.unit()),
                        ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(at))
                    };
                    (add(&mut w, &car, ShapeRef::cuboid(CAR)), lane)
                })
                .collect();
            let depths = |w: &PhysicsWorld| {
                let deep = |(car, lane): &(BodyHandle, Vec3)| {
                    let (p, q) = w.body_pose(*car).unwrap();
                    let from = *lane - p.relative_to(WorldPos::ORIGIN);
                    let on_pole = |k: i32| from + Vec3::Y * (0.05 * k as f32);
                    let deep = |k| in_box(q.inverse().rotate(on_pole(k)), CAR, 0.05);
                    (-29..30).map(deep).fold(f32::MIN, f32::max)
                };
                lanes.iter().map(deep).collect()
            };
            pair(
                &mut w,
                (8.0 * 60.0 / speed) as u32 + 2,
                &depths,
                &mut paired,
            );
        }
        println!("{speed} m/s: {paired:?}");
        assert!(paired.sunk[1] <= paired.sunk[0], "{paired:?}");
        assert!(paired.deeper < 0.01, "{paired:?}");
    }
}

/// Balls and spinning boxes thrown past and at each other, each pair by itself.
#[test]
fn two_fast_bodies_go_no_deeper_into_each_other_than_they_did() {
    let half = Vec3::new(0.5, 0.2, 0.8);
    for speed in [5.0f32, 15.0, 30.0, 45.0] {
        let mut paired = Paired::default();
        for seed in 0..4 {
            let mut rng = Rng(seed);
            let mut w = world(Vec3::ZERO);
            let pairs: Vec<_> = (0..100)
                .map(|i| {
                    let middle = Vec3::new(20.0 * (i % 10) as f32, 20.0 * (i / 10) as f32, 0.0);
                    let toward = rng.vec().normalize_or_zero();
                    let thrown = |side: f32, miss: Vec3, turn: Vec3| BodyDesc {
                        linear_velocity: toward * (speed * side),
                        angular_velocity: turn,
                        ..BodyDesc::dynamic(
                            WorldPos::ORIGIN.offset(middle - toward * (3.0 * side) + miss),
                        )
                    };
                    let ball = thrown(1.0, rng.vec() * 0.8, Vec3::ZERO);
                    let plank = thrown(-1.0, Vec3::ZERO, rng.vec() * 5.0);
                    (
                        add(&mut w, &ball, ShapeRef::sphere(0.2)),
                        add(&mut w, &plank, ShapeRef::cuboid(half)),
                    )
                })
                .collect();
            let depths = |w: &PhysicsWorld| {
                let deep = |(ball, plank): &(BodyHandle, BodyHandle)| {
                    let ((p, _), (o, q)) =
                        (w.body_pose(*ball).unwrap(), w.body_pose(*plank).unwrap());
                    in_box(q.inverse().rotate(p.relative_to(o)), half, 0.2)
                };
                pairs.iter().map(deep).collect()
            };
            pair(
                &mut w,
                (5.0 * 60.0 / speed) as u32 + 2,
                &depths,
                &mut paired,
            );
        }
        println!("{speed} m/s: {paired:?}");
        assert!(paired.sunk[1] <= paired.sunk[0], "{paired:?}");
        assert!(paired.deeper < 0.01, "{paired:?}");
    }
}

/// Six stacks of ten, dropped 1 cm a box: nothing in them is fast enough for its contacts to be
/// asked about.
#[test]
fn stacks_are_bit_for_bit_what_they_were() {
    let run = |kept: bool| {
        let was = faults::set_unreached_kept(kept);
        let mut w = world(Vec3::new(0.0, -9.81, 0.0));
        let floor = BodyDesc::fixed(WorldPos::ORIGIN.offset(Vec3::Y * -0.5));
        add(&mut w, &floor, ShapeRef::cuboid(Vec3::new(30.0, 0.5, 30.0)));
        let half = Vec3::new(0.5, 0.5, 0.5);
        for i in 0..60 {
            let (stack, up) = ((i / 10) as f32, (i % 10) as f32);
            let p = Vec3::new(
                3.0 * stack - 7.5,
                0.51 + 1.01 * up,
                0.01 * stack * (up % 2.0),
            );
            let body = BodyDesc::dynamic(WorldPos::ORIGIN.offset(p));
            add(&mut w, &body, ShapeRef::cuboid(half));
        }
        let jobs = JobSystem::new(0);
        let hashes: Vec<u64> = (0..300)
            .map(|_| {
                w.step(&jobs, DT);
                w.state_hash()
            })
            .collect();
        faults::set_unreached_kept(was);
        hashes
    };
    let (before, now) = (run(true), run(false));
    let differs = before.iter().zip(&now).position(|(a, b)| a != b);
    assert_eq!(differs, None);
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// What the proofs cost a step: each scene stepped with and without them in turn.
#[test]
#[ignore = "a benchmark"]
fn bench_unreached_contacts() {
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(0);
    // 40 cars 0.28 m over two slabs, at 40 m/s in lanes of their own.
    let cars = |road: Road| {
        let mut w = world(Vec3::ZERO);
        let tilt = Quat::from_axis_angle(Vec3::X, 0.1);
        lay(&mut w, road, WorldPos::ORIGIN, tilt, 50.0);
        let ahead = tilt.rotate(-Vec3::Z);
        for i in 0..40 {
            let up = tilt.rotate(Vec3::Y) * (0.28 + CAR.y);
            let at = Vec3::X * lane_x(i) + up - ahead * (30.0 + 0.1 * i as f32);
            let body = BodyDesc {
                rotation: tilt,
                linear_velocity: ahead * 40.0,
                ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(at))
            };
            add(&mut w, &body, ShapeRef::cuboid(CAR));
        }
        w
    };
    // 1,000 boxes that fall into a pile and against each other.
    let pile = || {
        let mut w = world(Vec3::new(0.0, -9.81, 0.0));
        let floor = BodyDesc::fixed(WorldPos::ORIGIN.offset(Vec3::Y * -0.5));
        add(&mut w, &floor, ShapeRef::cuboid(Vec3::new(60.0, 0.5, 60.0)));
        let mut rng = Rng(7);
        for i in 0..1_000 {
            let (x, z) = ((i % 10) as f32, (i / 10 % 10) as f32);
            let at = Vec3::new(1.1 * x, 1.0 + 1.2 * (i / 100) as f32, 1.1 * z) + rng.vec() * 0.1;
            let body = BodyDesc::dynamic(WorldPos::ORIGIN.offset(at));
            add(&mut w, &body, ShapeRef::cuboid(Vec3::new(0.4, 0.4, 0.4)));
        }
        w
    };
    type Scene<'a> = (&'a str, Box<dyn Fn() -> PhysicsWorld + 'a>, usize);
    let scenes: [Scene; 4] = [
        ("40 cars on boxes", Box::new(|| cars(Road::Boxes)), 80),
        ("40 cars on meshes", Box::new(|| cars(Road::Meshes)), 80),
        ("40 cars on fields", Box::new(|| cars(Road::Fields)), 80),
        ("pile of 1,000", Box::new(pile), 120),
    ];
    for (name, scene, ticks) in &scenes {
        let mut ms = [Vec::new(), Vec::new()];
        let mut most = [Vec::new(), Vec::new()];
        for round in 0..11 {
            for k in 0..2 {
                let k = (k + round) % 2;
                let was = faults::set_unreached_kept(k == 0);
                let mut w = scene();
                let mut each = Vec::new();
                for _ in 0..*ticks {
                    // Wall time measures the step; it never steers the simulation.
                    #[allow(clippy::disallowed_methods)]
                    let started = std::time::Instant::now();
                    w.step(&jobs, DT);
                    // The same measurement.
                    #[allow(clippy::disallowed_methods)]
                    each.push(started.elapsed().as_secs_f64() * 1000.0);
                }
                faults::set_unreached_kept(was);
                ms[k].push(each.iter().sum::<f64>() / each.len() as f64);
                most[k].push(each.iter().fold(0.0, |a: f64, b| a.max(*b)));
            }
        }
        let [before, now] = ms.map(median);
        let [worst_before, worst_now] = most.map(median);
        println!(
            "ROW {name}: {before:.4} ms a step before, {now:.4} now; \
             the longest {worst_before:.4}, {worst_now:.4}"
        );
    }
}
