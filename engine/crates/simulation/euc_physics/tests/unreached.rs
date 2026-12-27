//! PHYS-57: a fast body passes over the seams of a road it does not touch, and nothing that
//! stopped a body before lets it through now. The second is asked tick by tick: every step is
//! taken twice from one snapshot, with the contacts that the motion does not reach and without.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;

const DT: f64 = 1.0 / 60.0;
/// Half of a car's box.
const CAR: Vec3 = Vec3::new(0.9, 0.35, 2.2);
const LANES: u32 = 60;
/// The material of the cars that slide.
const ICE: PhysicsMaterialId = PhysicsMaterialId(1);
/// How often each body is thrown at each ground at each speed.
const THROWS: u32 = 6;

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
    /// A static batch each.
    Batches,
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
    if matches!(road, Road::Batch | Road::Batches) {
        let part = |p: Vec3| StaticBatchPart {
            shape: PartShape::Cuboid([half.x, half.y, half.z]),
            translation: [p.x, p.y, p.z],
            rotation: [tilt.x, tilt.y, tilt.z, tilt.w],
            material: 0,
            layer: 0,
            user_tag: 0,
        };
        let parts = middles.map(part);
        for parts in parts.chunks(if road == Road::Batch { 2 } else { 1 }) {
            let data = StaticBatchData {
                origin: [seam.0.x, seam.0.y, seam.0.z],
                parts: parts.to_vec(),
                ..StaticBatchData::default()
            };
            let batch = PreparedStaticBatch::prepare(&data, w.desc().regions.as_ref()).unwrap();
            w.insert_static_batch(&batch).unwrap();
        }
        return;
    }
    for p in middles {
        let (shape, p) = match road {
            Road::Boxes | Road::Batch | Road::Batches => (ShapeRef::cuboid(half), p),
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

    /// The same with the in-house detection, which knows what lies beside a road (PHYS-09d). With `slides`
    /// a car lies on its belly on it, with its weight and no friction.
    fn caught_in_house(self, slides: bool, regions: Option<RegionGrid>, seam: WorldPos) -> u32 {
        let up = Quat::from_axis_angle(Vec3::X, self.degrees.to_radians()).rotate(Vec3::Y);
        let mut materials = MaterialTable::new();
        let ice = PhysicsMaterial {
            dynamic_friction: 0.0,
            friction_combine: CombineMode::Min,
            ..PhysicsMaterial::default()
        };
        assert_eq!(materials.add(ice).unwrap(), ICE);
        let w = PhysicsWorld::new(PhysicsWorldDesc {
            gravity: up * if slides { -9.81 } else { 0.0 },
            deterministic: true,
            in_house_detection: true,
            materials,
            origin: seam,
            regions,
            ..PhysicsWorldDesc::default()
        });
        self.caught_in(w.unwrap(), seam)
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
                let b = w.create_body(&body).unwrap();
                let mut collider = ColliderDesc::new(shape);
                if w.desc().gravity != Vec3::ZERO {
                    collider.material = ICE;
                }
                w.attach_collider(b, &collider).unwrap();
                b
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

/// Whether the step is the in-house one, whose kernel leaves the rule of PHYS-57 less to do: of a batch, a field or a small
/// cell nothing at all.
fn is_in_house() -> bool {
    world(Vec3::ZERO).desc().in_house_step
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
        assert!(
            (before > 0 || is_in_house()) && after == 0,
            "{road:?}: {after} of {all}"
        );
    }
}

/// What PHYS-57 leaves to PHYS-09d: a box so close to the road, or on it, that its motion does reach the
/// side of the next slab.
fn pass_near(road: Road) {
    let heights = [
        (0.0, true),
        (0.0, false),
        (0.005, false),
        (0.01, false),
        (0.019, false),
    ];
    let (mut before, mut after, mut all) = (0, 0, 0);
    for pass in passes(road).step_by(5) {
        for (height, slides) in heights {
            let pass = Pass { height, ..pass };
            let kept = faults::set_seams_kept(true);
            before += pass.caught_in_house(slides, None, WorldPos::ORIGIN);
            faults::set_seams_kept(false);
            let caught = pass.caught_in_house(slides, None, WorldPos::ORIGIN);
            faults::set_seams_kept(kept);
            if caught > 0 {
                println!("{pass:?}, slides {slides}: {caught} of {LANES}");
            }
            after += caught;
            all += LANES;
        }
    }
    println!("{road:?}: {before} caught before, {after} now, of {all}");
    // The kernel knows all of a batch and of a field, and needs nothing beside them.
    let alone = matches!(road, Road::Batch | Road::Fields);
    assert!(after == 0 && (alone || before > 0), "{after} of {all}");
}

#[test]
fn a_fast_box_near_boxes_passes_over_every_seam() {
    pass_near(Road::Boxes);
}

#[test]
fn a_fast_box_near_hulls_passes_over_every_seam() {
    pass_near(Road::Hulls);
}

#[test]
fn a_fast_box_near_meshes_passes_over_every_seam() {
    pass_near(Road::Meshes);
}

#[test]
fn a_fast_box_near_a_batch_passes_over_every_seam() {
    pass_near(Road::Batch);
}

#[test]
fn a_fast_box_near_two_batches_passes_over_every_seam() {
    pass_near(Road::Batches);
}

#[test]
fn a_fast_box_near_fields_passes_over_every_seam() {
    pass_near(Road::Fields);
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

/// The same with the in-house detection, on the road and just over it (PHYS-09d).
#[test]
fn a_seam_on_a_region_edge_is_passed_close_to_too() {
    let edge = WorldPos(DVec3::new(1_024.0, 0.0, 73.0 * 2_048.0));
    let grid = RegionGrid::new(WorldPos::ORIGIN, 2_048.0).unwrap();
    let (mut before, mut after) = (0, 0);
    for road in [Road::Boxes, Road::Batch, Road::Batches, Road::Fields] {
        for (degrees, speed) in [(0.0, 60.0), (6.0, 36.7), (12.0, 80.0)] {
            for (height, slides) in [(0.0, true), (0.0, false), (0.01, false)] {
                let pass = Pass {
                    road,
                    degrees,
                    speed,
                    height,
                    half_length: 30.0,
                };
                let kept = faults::set_seams_kept(true);
                before += pass.caught_in_house(slides, Some(grid), edge);
                faults::set_seams_kept(false);
                let caught = pass.caught_in_house(slides, Some(grid), edge);
                faults::set_seams_kept(kept);
                if caught > 0 {
                    println!("{pass:?}, slides {slides}: {caught} of {LANES}");
                }
                after += caught;
            }
        }
    }
    println!("{before} caught before, {after} now");
    assert!(before > 0 && after == 0, "{after}");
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
    /// Ticks of a thing that sink it over 1 cm further than they did.
    over: u32,
    /// The most that one tick sinks a thing further than it did.
    deeper: f32,
}

/// Takes one tick from the same state with the change and then without, which is how it goes on.
/// `look` at the start, after the tick with the change and after the one without, and whether the
/// two differ at all.
fn twice<T>(
    w: &mut PhysicsWorld,
    step: &dyn Fn(&mut PhysicsWorld),
    look: impl Fn(&PhysicsWorld) -> T,
) -> ([T; 3], bool) {
    let (from, start) = (w.snapshot(), look(w));
    let kept = faults::set_unreached_kept(false);
    step(w);
    let (now, hash) = (look(w), w.state_hash());
    w.restore(&from).unwrap();
    faults::set_unreached_kept(true);
    step(w);
    faults::set_unreached_kept(kept);
    ([start, now, look(w)], hash != w.state_hash())
}

impl Paired {
    fn add(&mut self, [start, now, before]: [Vec<f32>; 3], moved: bool) {
        self.moved += u32::from(moved);
        for ((start, now), before) in start.into_iter().zip(now).zip(before) {
            self.seen += 1;
            if start < 0.02 {
                self.sunk[0] += u32::from(before > 0.02);
                self.sunk[1] += u32::from(now > 0.02);
                let deeper = now.max(0.0) - before.max(0.0);
                self.over += u32::from(deeper > 0.01);
                self.deeper = self.deeper.max(deeper);
            }
        }
    }
}

/// Runs the scene as it was before PHYS-57, and takes every tick from the same state with the
/// change as well.
fn pair(w: &mut PhysicsWorld, ticks: u32, depths: Depths, out: &mut Paired) {
    let jobs = JobSystem::new(0);
    for _ in 0..ticks {
        let (seen, moved) = twice(w, &|w| w.step(&jobs, DT), depths);
        out.add(seen, moved);
    }
}

const ROOM: Vec3 = Vec3::new(6.0, 4.0, 8.0);
/// Half of how thick its walls are when they are boxes.
const THICK: f32 = 0.02;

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

/// How far the body is through the nearest wall's face.
fn in_wall(w: &PhysicsWorld, (body, points, radius): &(BodyHandle, Vec<Vec3>, f32)) -> f32 {
    let (p, q) = w.body_pose(*body).unwrap();
    let p = p.relative_to(WorldPos::ORIGIN);
    let past = |c: &Vec3| past_walls(p + q.rotate(*c));
    points.iter().map(past).fold(f32::MIN, f32::max) + radius
}

fn past_walls(c: Vec3) -> f32 {
    let out = (c.x.abs() - ROOM.x).max(c.y.abs() - ROOM.y);
    out.max(c.z.abs() - ROOM.z)
}

#[test]
fn nothing_goes_deeper_into_a_wall_than_it_did() {
    let mut moved = 0;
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
            let depths = |w: &PhysicsWorld| bodies.iter().map(|b| in_wall(w, b)).collect();
            pair(&mut w, 60, &depths, &mut paired);
        }
        println!("{speed} m/s, {spin} rad/s: {paired:?}");
        assert!(paired.sunk[1] <= paired.sunk[0], "{paired:?}");
        assert!(paired.deeper < 0.01, "{paired:?}");
        moved += paired.moved;
    }
    assert!(moved > 0);
}

/// What `thrown_about` saw: body-ticks without the change and with it whose middle ended past the
/// far side of a wall it had started short of, and the depths.
struct Thrown {
    through: [usize; 2],
    paired: Paired,
}

/// The harness of `reviews/rays-kernel-seams-handling-ruling.md`: the room again, its walls of
/// boxes or a mesh, with velocities set at random every 6 ticks, so bodies are often struck and
/// turned aside in the tick whose contacts were weighed on the way they had. `joined` puts them in
/// pairs on a ball joint, which turns them aside too.
fn thrown_about(slowest: f32, fastest: f32, joined: bool, mesh: bool, seeds: u64) -> Thrown {
    let (mut paired, mut through) = (Paired::default(), [0; 2]);
    let jobs = JobSystem::new(0);
    let far = if mesh { 0.0 } else { 2.0 * THICK };
    // Boxes and meshes take the even and the odd of the seeds the review ran.
    for seed in (0..2 * seeds).filter(|s| (s % 2 == 1) == mesh) {
        let ccd = [Ccd::Speculative, Ccd::Swept][seed as usize / 2 % 2];
        let (mut w, bodies) = room(mesh, ccd, 1.0, 1.0, seed);
        if joined {
            join(&mut w, &bodies);
        }
        let mut rng = Rng(1_000 + seed);
        for tick in 0..60 {
            if tick % 6 == 0 {
                for (body, ..) in &bodies {
                    let speed = slowest + (fastest - slowest) * 0.5 * (rng.unit() + 1.0);
                    let way = rng.vec().normalize_or_zero() * speed;
                    w.set_velocity(*body, way, rng.vec() * 5.0).unwrap();
                }
            }
            let look = |w: &PhysicsWorld| -> (Vec<f32>, Vec<bool>) {
                let past = |(body, ..): &(BodyHandle, Vec<Vec3>, f32)| {
                    let (p, _) = w.body_pose(*body).unwrap();
                    past_walls(p.relative_to(WorldPos::ORIGIN)) > far
                };
                let depths = bodies.iter().map(|b| in_wall(w, b)).collect();
                (depths, bodies.iter().map(past).collect())
            };
            let (seen, moved) = twice(&mut w, &|w| w.step(&jobs, DT), look);
            let [(start, was), (now, is), (before, would)] = seen;
            paired.add([start, now, before], moved);
            for (count, end) in through.iter_mut().zip([&would, &is]) {
                *count += was
                    .iter()
                    .zip(end)
                    .filter(|(was, end)| **end && !**was)
                    .count();
            }
        }
    }
    println!(
        "{slowest} to {fastest} m/s, joined {joined}, mesh {mesh}: through {through:?}, {paired:?}"
    );
    Thrown { through, paired }
}

/// The backend lets fast bodies through a thin wall now and then, and may do so hardly more often. The in-house step lets none
/// through. A loose one is over 1 cm deeper than it was in about 5 ticks of a body in a million at 60 to 90 m/s, so one of the
/// 50,400 here may be.
#[test]
fn a_body_turned_aside_within_a_tick_is_hardly_ever_deeper() {
    for (slowest, fastest, joined, most, in_house) in [
        (3.0, 29.0, false, 0, 0),
        (60.0, 90.0, true, 5, 0),
        (60.0, 90.0, false, 12, 1),
    ] {
        let [boxes, mesh] =
            [false, true].map(|mesh| thrown_about(slowest, fastest, joined, mesh, 35));
        assert!(is_in_house() || (boxes.paired.moved > 0 && mesh.paired.moved > 0));
        assert_eq!(mesh.paired.over, 0);
        let seen = boxes.paired.seen + mesh.paired.seen;
        if is_in_house() {
            assert!(boxes.paired.over <= in_house, "{}", boxes.paired.over);
        } else {
            assert!(boxes.paired.over * 100_000 <= most * seen);
        }
        for Thrown {
            through: [before, now],
            ..
        } in [boxes, mesh]
        {
            assert!(now <= before + (before / 50).max(3), "{before} then {now}");
            assert!(!is_in_house() || now == 0, "{now} through");
        }
    }
}

/// Puts every second body of a room beside the one before it, joined by a ball joint between them.
fn join(w: &mut PhysicsWorld, bodies: &[(BodyHandle, Vec<Vec3>, f32)]) {
    for two in bodies.as_chunks::<2>().0 {
        let (a, b) = (two[0].0, two[1].0);
        let ((p, qa), (_, qb)) = (w.body_pose(a).unwrap(), w.body_pose(b).unwrap());
        let half = Vec3::X * 0.6;
        w.teleport_body(b, p.offset(half * 2.0), qb).unwrap();
        let frame = |translation: Vec3| Transform {
            translation,
            ..Transform::IDENTITY
        };
        w.create_joint(&JointDesc {
            frame_a: frame(qa.inverse().rotate(half)),
            frame_b: frame(qb.inverse().rotate(half * -1.0)),
            ..JointDesc::new(a, Some(b), JointKind::Spherical)
        })
        .unwrap();
    }
}

/// Balls thrown at boxes of 1 m by 0.4 m by 1.6 m, each pair by itself; every box is one of `kind`.
fn thrown_at_boxes(
    kind: BodyKind,
    speed: f32,
    rng: &mut Rng,
) -> (PhysicsWorld, Vec<(BodyHandle, BodyHandle, Vec3)>) {
    let mut w = world(Vec3::ZERO);
    let pairs = (0..100)
        .map(|i| {
            let middle = Vec3::new(20.0 * (i % 10) as f32, 20.0 * (i / 10) as f32, 0.0);
            let toward = rng.vec().normalize_or_zero();
            let ball = BodyDesc {
                linear_velocity: toward * speed,
                ..BodyDesc::dynamic(
                    WorldPos::ORIGIN.offset(middle - toward * 3.0 + rng.vec() * 0.8),
                )
            };
            let ball = add(&mut w, &ball, ShapeRef::sphere(0.2));
            // Any way, but as fast.
            let velocity = rng.vec().normalize_or_zero() * speed;
            let plank = BodyDesc {
                kind,
                rotation: Quat::from_axis_angle(rng.vec().normalize_or_zero(), 3.0 * rng.unit()),
                linear_velocity: velocity,
                ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(middle))
            };
            (ball, add(&mut w, &plank, ShapeRef::cuboid(PLANK)), velocity)
        })
        .collect();
    (w, pairs)
}

const PLANK: Vec3 = Vec3::new(0.5, 0.2, 0.8);

fn in_planks(w: &PhysicsWorld, pairs: &[(BodyHandle, BodyHandle, Vec3)]) -> Vec<f32> {
    let deep = |(ball, plank, _): &(BodyHandle, BodyHandle, Vec3)| {
        let ((p, _), (o, q)) = (w.body_pose(*ball).unwrap(), w.body_pose(*plank).unwrap());
        in_box(q.inverse().rotate(p.relative_to(o)), PLANK, 0.2)
    };
    pairs.iter().map(deep).collect()
}

/// A kinematic body goes to its target whatever it did the tick before: boxes that start, stop,
/// turn back and turn at random while balls fly at them.
#[test]
fn a_ball_goes_no_deeper_into_a_kinematic_box_that_starts_or_stops() {
    let jobs = JobSystem::new(0);
    for speed in [5.0f32, 15.0, 30.0, 45.0] {
        let mut paired = Paired::default();
        for seed in 0..4 {
            let mut rng = Rng(seed);
            let (mut w, pairs) = thrown_at_boxes(BodyKind::Kinematic, speed, &mut rng);
            for _ in 0..(300.0 / speed) as u32 + 2 {
                for (_, plank, velocity) in &pairs {
                    let (p, q) = w.body_pose(*plank).unwrap();
                    let pace = [0.0, 0.0, 1.0, -1.0][(rng.next() % 4) as usize];
                    let turn = rng.vec().normalize_or_zero();
                    let turn = Quat::from_axis_angle(turn, 0.1 * pace * rng.unit());
                    let to = p.offset(*velocity * (pace * DT as f32));
                    w.set_kinematic_target(*plank, to, turn * q).unwrap();
                }
                let (seen, moved) = twice(&mut w, &|w| w.step(&jobs, DT), |w| in_planks(w, &pairs));
                paired.add(seen, moved);
            }
        }
        println!("{speed} m/s: {paired:?}");
        assert!(paired.sunk[1] <= paired.sunk[0], "{paired:?}");
        assert!(paired.deeper < 0.01, "{paired:?}");
        assert!(paired.moved > 0, "{paired:?}");
    }
}

/// `step_subset` holds a body it does not step where it is, whatever its velocity says.
#[test]
fn a_ball_goes_no_deeper_into_a_box_that_a_subset_step_holds() {
    let jobs = JobSystem::new(0);
    for speed in [5.0f32, 15.0, 30.0, 45.0] {
        let mut paired = Paired::default();
        for seed in 0..4 {
            let mut rng = Rng(seed);
            let (mut w, pairs) = thrown_at_boxes(BodyKind::Dynamic, speed, &mut rng);
            let balls: Vec<_> = pairs.iter().map(|(ball, ..)| *ball).collect();
            for _ in 0..(300.0 / speed) as u32 + 2 {
                let step = |w: &mut PhysicsWorld| w.step_subset(&jobs, DT, &balls).unwrap();
                let (seen, moved) = twice(&mut w, &step, |w| in_planks(w, &pairs));
                paired.add(seen, moved);
            }
        }
        println!("{speed} m/s: {paired:?}");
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

/// Ground in small cells, whose triangles the backend's clusters merge before the hook sees them.
struct Cells {
    cell: f32,
    rows: u32,
    cols: u32,
    heights: Vec<f32>,
}

impl Cells {
    /// 64 m by 16 m, each corner up to `rough` up or down.
    fn new(cell: f32, rough: f32, rng: &mut Rng) -> Self {
        let (rows, cols) = ((64.0 / cell) as u32 + 1, (16.0 / cell) as u32 + 1);
        let heights = (0..rows * cols).map(|_| rough * rng.unit()).collect();
        Self {
            cell,
            rows,
            cols,
            heights,
        }
    }

    fn corner(&self, row: u32, col: u32) -> Vec3 {
        let line = |k: u32, n: u32| (k as f32 - (n - 1) as f32 / 2.0) * self.cell;
        let height = self.heights[(row * self.cols + col) as usize];
        Vec3::new(line(col, self.cols), height, line(row, self.rows))
    }

    fn shape(&self, mesh: bool) -> ShapeRef {
        if !mesh {
            return ShapeRef::HeightField {
                rows: self.rows,
                cols: self.cols,
                heights: self.heights.clone(),
                scale: Vec3::new(16.0, 1.0, 64.0),
            };
        }
        let cells = (0..self.rows - 1).flat_map(|i| (0..self.cols - 1).map(move |j| (i, j)));
        ShapeRef::TriMesh {
            vertices: (0..self.rows * self.cols)
                .map(|k| self.corner(k / self.cols, k % self.cols))
                .collect(),
            // The diagonal joins (i + 1, j) and (i, j + 1), as a height field's does.
            indices: cells
                .flat_map(|(i, j)| {
                    let a = i * self.cols + j;
                    let (b, c, d) = (a + self.cols, a + 1, a + self.cols + 1);
                    [[a, b, c], [b, d, c]]
                })
                .collect(),
        }
    }

    /// How deep a ball is below the triangle over or under its middle; none beside the ground.
    fn below(&self, p: Vec3, radius: f32) -> f32 {
        let (x, z) = ((p.x + 8.0) / self.cell, (p.z + 32.0) / self.cell);
        if x < 0.0 || z < 0.0 || x >= (self.cols - 1) as f32 || z >= (self.rows - 1) as f32 {
            return f32::MIN;
        }
        let (i, j) = (z as u32, x as u32);
        let (b, c) = (self.corner(i + 1, j), self.corner(i, j + 1));
        let near = x.fract() + z.fract() < 1.0;
        let a = if near {
            self.corner(i, j)
        } else {
            self.corner(i + 1, j + 1)
        };
        let up = (b - a).cross(c - a).normalize_or_zero();
        let up = if up.y < 0.0 { up * -1.0 } else { up };
        radius - (p - a).dot(up)
    }

    /// The corners within `reach` of `p` along the ground.
    fn corners_near(&self, p: Vec3, reach: f32) -> impl Iterator<Item = Vec3> + '_ {
        let span = |at: f32, half: f32, n: u32| {
            let line = |v: f32| ((v + half) / self.cell).clamp(0.0, (n - 1) as f32) as u32;
            line(at - reach)..=line(at + reach)
        };
        let cols = span(p.x, 8.0, self.cols);
        span(p.z, 32.0, self.rows).flat_map(move |i| cols.clone().map(move |j| self.corner(i, j)))
    }
}

/// The backend merges the contacts of triangles that face within 5 degrees of each other and
/// keeps the deepest alone of those over 2 cm off, so the one asked about stands for others. One
/// body to a world: the backend solves a world's contacts in an order that all of them settle, and
/// with a hundred to a body another body's dropped contact moves it by centimetres.
#[test]
fn nothing_goes_deeper_into_ground_in_small_cells_than_it_did() {
    let small = Vec3::new(0.5, 0.2, 0.7);
    let points = corners(small);
    // Half of the box of the body's points, and the radius about them.
    let thrown = [
        (ShapeRef::cuboid(CAR), CAR, 0.0),
        (ShapeRef::ConvexHull { points }, small, 0.0),
        (ShapeRef::cuboid(small), small, 0.0),
        (ShapeRef::capsule(0.3, 0.15), Vec3::Y * 0.3, 0.15),
    ];
    let speeds = [5.0f32, 15.0, 29.0, 60.0, 90.0];
    for (rough, mesh) in [0.0f32, 0.01, 0.04]
        .map(|r| [(r, false), (r, true)])
        .concat()
    {
        let mut rows = speeds.map(|_| Paired::default());
        for cell in [0.25, 0.5] {
            let mut rng = Rng(7);
            let cells = Cells::new(cell, rough, &mut rng);
            for (shape, half, radius) in &thrown {
                let mut w = world(Vec3::Y * -9.81);
                let ground = BodyDesc::fixed(WorldPos::ORIGIN);
                add(&mut w, &ground, cells.shape(mesh));
                let first = BodyDesc::dynamic(WorldPos::ORIGIN.offset(Vec3::Y * 3.0));
                let body = add(&mut w, &first, shape.clone());
                let depths = |w: &PhysicsWorld| {
                    let (p, q) = w.body_pose(body).unwrap();
                    let p = p.relative_to(WorldPos::ORIGIN);
                    let own = corners(*half);
                    let own = own.iter().map(|c| cells.below(p + q.rotate(*c), *radius));
                    let ground = cells.corners_near(p, half.length() + radius);
                    let theirs = ground.map(|c| in_box(q.inverse().rotate(c - p), *half, *radius));
                    vec![own.chain(theirs).fold(f32::MIN, f32::max)]
                };
                for (speed, row) in speeds.iter().zip(&mut rows) {
                    for _ in 0..THROWS {
                        // From just over the ground: along it, down at it, and turning.
                        let steep = [0.02f32, 0.1, 0.3, 1.0][(rng.next() % 4) as usize];
                        let way = Vec3::new(0.2 * rng.unit(), -steep, -1.0).normalize_or_zero();
                        let tilt = rng.vec().normalize_or_zero();
                        let up = half.y + radius + 0.35 + 0.3 * rng.unit();
                        let at = Vec3::new(4.0 * rng.unit(), up, 24.0 + 4.0 * rng.unit());
                        let tilt = Quat::from_axis_angle(tilt, 0.2 * rng.unit());
                        w.teleport_body(body, WorldPos::ORIGIN.offset(at), tilt)
                            .unwrap();
                        w.set_velocity(body, way * *speed, rng.vec() * 4.0).unwrap();
                        pair(&mut w, 16, &depths, row);
                    }
                }
            }
        }
        for (speed, paired) in speeds.iter().zip(rows) {
            let row = format!("{speed} m/s, rough by {rough} m, mesh {mesh}: {paired:?}");
            println!("{row}");
            assert!(paired.sunk[1] <= paired.sunk[0], "{row}");
            assert!(paired.deeper < 0.01, "{row}");
            assert!(paired.moved > 0 || is_in_house(), "{row}");
        }
    }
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
    // The same cars over ground of 0.25 m cells.
    let over_cells = |mesh: bool| {
        let layer = CollisionLayer::new(1).unwrap();
        let mut desc = PhysicsWorldDesc {
            gravity: Vec3::ZERO,
            deterministic: true,
            ..PhysicsWorldDesc::default()
        };
        desc.matrix.set(layer, layer, false);
        let mut w = PhysicsWorld::new(desc).unwrap();
        let mut cells = Cells::new(0.25, 0.04, &mut Rng(1));
        // The cars are in the ground's box, or the backend would look at none of it.
        cells.heights[0] = 2.0;
        add(
            &mut w,
            &BodyDesc::fixed(WorldPos::ORIGIN),
            cells.shape(mesh),
        );
        for i in 0..40 {
            let at = Vec3::new(4.0 * (i % 4) as f32 - 6.0, 0.7, 28.0 - 0.1 * i as f32);
            let body = BodyDesc {
                linear_velocity: Vec3::Z * -40.0,
                ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(at))
            };
            let car = w.create_body(&body).unwrap();
            let collider = ColliderDesc {
                layer,
                ..ColliderDesc::new(ShapeRef::cuboid(CAR))
            };
            w.attach_collider(car, &collider).unwrap();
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
    let scenes: [Scene; 6] = [
        ("40 cars on boxes", Box::new(|| cars(Road::Boxes)), 80),
        ("40 cars on meshes", Box::new(|| cars(Road::Meshes)), 80),
        ("40 cars on fields", Box::new(|| cars(Road::Fields)), 80),
        (
            "40 cars on a mesh of 0.25 m cells",
            Box::new(|| over_cells(true)),
            60,
        ),
        (
            "40 cars on a field of 0.25 m cells",
            Box::new(|| over_cells(false)),
            60,
        ),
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

/// At the most that a body may go at (PHYS-11c): not one ends behind a wall that it was before.
#[test]
fn at_the_speed_limit_none_goes_through() {
    if !is_in_house() {
        return;
    }
    // `xtask test-physics-step` runs it in release too.
    let seeds = if cfg!(debug_assertions) { 5 } else { 35 };
    for joined in [false, true] {
        for mesh in [false, true] {
            let thrown = thrown_about(390.0, 400.0, joined, mesh, seeds);
            assert_eq!(thrown.through[1], 0, "joined {joined}, mesh {mesh}");
        }
    }
}
