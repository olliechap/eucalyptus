//! PHYS-09d in the step, with the in-house detection: a box slides over the ridge between two terrain tiles
//! as over one field, on one side of a region's edge or on both, and a step, a wall and a lip that are
//! colliders of their own still stop it.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::*;

const DT: f64 = 1.0 / 60.0;
/// Half of the box.
const HALF: f32 = 0.5;

/// A world about `origin` in which nothing has friction, and which tells of impacts over `told`.
fn world(origin: WorldPos, regions: Option<RegionGrid>, told: f32) -> PhysicsWorld {
    let mut materials = MaterialTable::new();
    let ice = PhysicsMaterial {
        dynamic_friction: 0.0,
        friction_combine: CombineMode::Min,
        ..PhysicsMaterial::default()
    };
    assert_eq!(materials.add(ice).unwrap(), PhysicsMaterialId(1));
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: true,
        materials,
        origin,
        regions,
        impact_impulse_threshold: told,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

/// An empty world like `w` on the in-house step, whichever the environment asks for.
fn in_house(w: PhysicsWorld) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        in_house_step: true,
        ..w.desc().clone()
    })
    .unwrap()
}

fn add(w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef) -> BodyHandle {
    let b = w.create_body(body).unwrap();
    let mut collider = ColliderDesc::new(shape);
    collider.material = PhysicsMaterialId(1);
    collider.entity = euc_ecs::Entity::from_bits(1 << 32 | 1);
    w.attach_collider(b, &collider).unwrap();
    b
}

/// Terrain of 1 m cells from `x0` to `x1`, 16 m wide, that rises to a ridge at `x = 0` and falls again.
fn tile(w: &mut PhysicsWorld, origin: WorldPos, x0: i32, x1: i32, slope: f32) {
    let (rows, cols) = (17, (x1 - x0) as u32 + 1);
    let heights = (0..rows * cols)
        .map(|i| -slope * (x0 + (i % cols) as i32).abs() as f32)
        .collect();
    let field = ShapeRef::HeightField {
        rows,
        cols,
        heights,
        scale: Vec3::new((x1 - x0) as f32, 1.0, 16.0),
    };
    let middle = Vec3::new((x0 + x1) as f32 * 0.5, 0.0, 0.0);
    add(w, &BodyDesc::fixed(origin.offset(middle)), field);
}

/// Where a box is each tick, and how fast, as it slides up to the ridge and down.
fn slide(mut w: PhysicsWorld, origin: WorldPos, z: f32) -> Vec<(Vec3, Vec3)> {
    let jobs = JobSystem::new(0);
    let up = Vec3::new(-0.1, 1.0, 0.0).normalize_or_zero();
    let start = Vec3::new(-6.0, -0.6, z) + up * HALF;
    let body = BodyDesc {
        rotation: Quat::from_axis_angle(Vec3::Z, 0.1f32.atan()),
        linear_velocity: Vec3::new(1.0, 0.1, 0.0).normalize_or_zero() * 6.0,
        ..BodyDesc::dynamic(origin.offset(start))
    };
    let b = add(&mut w, &body, ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
    (0..130)
        .map(|_| {
            w.step(&jobs, DT);
            let at = w.body_pose(b).unwrap().0.relative_to(origin);
            (at, w.body_velocity(b).unwrap().0)
        })
        .collect()
}

#[test]
fn a_box_slides_over_the_ridge_of_two_tiles_as_over_one() {
    let edge = WorldPos(DVec3::new(1_024.0, 0.0, 300.0));
    let grid = RegionGrid::new(WorldPos::ORIGIN, 2_048.0).unwrap();
    for (origin, regions) in [(WorldPos::ORIGIN, None), (edge, Some(grid))] {
        for z in [0.0, 0.3, 0.77] {
            let mut whole = world(origin, regions, 1.0);
            tile(&mut whole, origin, -16, 16, 0.1);
            let whole = slide(whole, origin, z);
            let mut tiles = world(origin, regions, 1.0);
            tile(&mut tiles, origin, -16, 0, 0.1);
            tile(&mut tiles, origin, 0, 16, 0.1);
            let tiles = slide(tiles, origin, z);
            assert!(whole.last().unwrap().0.x > 4.0, "{:?}", whole.last());
            let each = whole.iter().zip(&tiles);
            let off = each.map(|(a, b)| (a.0 - b.0).length()).fold(0.0, f32::max);
            let ends = [&whole, &tiles].map(|t| t.last().unwrap().1);
            let faster = (ends[0] - ends[1]).length();
            println!("{regions:?} z {z}: {off} m from one field, at the end {faster} m/s");
            assert!(off < 0.01 && faster < 0.05, "{off} {faster}");
        }
    }
}

/// How fast a box still goes along `x` that slid at 4 m/s from a slab whose top is at 0 toward a second one of
/// `half` at `middle`.
fn slides_into(half: Vec3, middle: Vec3) -> f32 {
    let mut w = world(WorldPos::ORIGIN, None, 1.0);
    let slab = Vec3::new(5.0, 0.5, 5.0);
    let at = |p: Vec3| WorldPos::ORIGIN.offset(p);
    let floor = BodyDesc::fixed(at(Vec3::new(-5.0, -0.5, 0.0)));
    add(&mut w, &floor, ShapeRef::cuboid(slab));
    add(&mut w, &BodyDesc::fixed(at(middle)), ShapeRef::cuboid(half));
    let body = BodyDesc {
        linear_velocity: Vec3::X * 4.0,
        ..BodyDesc::dynamic(at(Vec3::new(-2.0, HALF, 0.1)))
    };
    let b = add(&mut w, &body, ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
    let jobs = JobSystem::new(0);
    for _ in 0..40 {
        w.step(&jobs, DT);
    }
    w.body_velocity(b).unwrap().0.x
}

#[test]
fn a_step_a_wall_and_a_lip_of_their_own_stop_a_box() {
    let slab = Vec3::new(5.0, 0.5, 5.0);
    // Flush, it goes on.
    let flush = slides_into(slab, Vec3::new(5.0, -0.5, 0.0));
    assert!((flush - 4.0).abs() < 0.01, "{flush}");
    for (name, half, middle) in [
        ("step", slab, Vec3::new(5.0, -0.3, 0.0)),
        ("lip", slab, Vec3::new(5.0, -0.47, 0.0)),
        ("wall", Vec3::new(0.2, 2.0, 5.0), Vec3::new(0.2, 2.0, 0.0)),
    ] {
        let speed = slides_into(half, middle);
        println!("{name}: {speed} m/s");
        assert!(speed < 2.0, "{name}: {speed}");
    }
}

/// A box that slides from one slab to a flush one is not stopped at the seam, whether the slabs stand still or go along
/// together, and a step between them does stop it.
#[test]
fn a_box_slides_over_the_seam_of_moving_slabs() {
    let jobs = JobSystem::new(0);
    let slab = Vec3::new(5.0, 0.5, 5.0);
    for driven in [[false, true], [true, false], [true, true]] {
        for going in [
            Vec3::ZERO,
            Vec3::Z * 2.0,
            Vec3::X * 2.0,
            Vec3::Y,
            Vec3::Y * -1.0,
        ] {
            if driven != [true; 2] && going != Vec3::ZERO {
                continue;
            }
            for step in [0.0, 0.2] {
                let mut w = in_house(world(WorldPos::ORIGIN, None, 1.0));
                let place = |x: f32, y: f32| WorldPos::ORIGIN.offset(Vec3::new(x, y, 0.0));
                let from = [place(-5.0, -0.5), place(5.0, -0.5 + step)];
                let slabs = [0, 1].map(|i| {
                    let body = match driven[i] {
                        true => BodyDesc::kinematic(from[i]),
                        false => BodyDesc::fixed(from[i]),
                    };
                    add(&mut w, &body, ShapeRef::cuboid(slab))
                });
                let body = BodyDesc {
                    linear_velocity: Vec3::X * 4.0 + going,
                    ..BodyDesc::dynamic(place(-2.0, HALF))
                };
                let b = add(&mut w, &body, ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
                for tick in 1..=50 {
                    for i in (0..2).filter(|i| driven[*i]) {
                        let to = from[i].offset(going * (tick as f32 * DT as f32));
                        w.set_kinematic_target(slabs[i], to, Quat::IDENTITY)
                            .unwrap();
                    }
                    w.step(&jobs, DT);
                }
                let speed = w.body_velocity(b).unwrap().0 - going;
                println!("{driven:?} going {going:?} step {step}: {speed:?}");
                if step == 0.0 {
                    assert!((speed - Vec3::X * 4.0).length() < 0.02, "{speed:?}");
                } else {
                    assert!(speed.x < 2.0, "{speed:?}");
                }
            }
        }
    }
}

/// What a floor is laid of, a metre square a piece.
#[derive(Clone, Copy, Debug)]
enum Floor {
    Boxes,
    Meshes,
    Fields,
    /// Boxes of one static batch.
    Batch,
}

/// How a box that was set down on a floor did in the ten seconds after.
#[derive(Clone, Copy, Debug)]
struct Rest {
    is_asleep: bool,
    /// How far it went in the last seven, or 0 if it does not lie flat.
    crept: f32,
    /// The deepest it was under the floor's middle height after the first.
    sunk: f32,
}

/// 200 boxes, or 40 in a debug build, which is slow, set down, a little apart from each other, each on a floor of its own, of pieces up to `step`
/// higher or lower than the next: in the open, by a wall or in a corner of two.
fn rest(in_house: bool, floor: Floor, step: f32, walls: u32) -> Vec<Rest> {
    const BODIES: u64 = if cfg!(debug_assertions) { 40 } else { 200 };
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: in_house,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let solid = |w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef| {
        let b = w.create_body(body).unwrap();
        w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
        b
    };
    let at = |p: Vec3| WorldPos::ORIGIN.offset(p);
    let half_piece = Vec3::new(0.5, 0.5, 0.5);
    let mut bodies = Vec::new();
    for seed in 0..BODIES {
        let mut rng = Rng::stream(seed, StreamId(8));
        let mut r = |a: f32, b: f32| a + (b - a) * rng.f32();
        let home = Vec3::new(
            (seed % 15) as f32 * 9.0 - 63.0,
            0.0,
            (seed / 15) as f32 * 9.0 - 60.0,
        );
        let mut parts = Vec::new();
        for i in 0..36 {
            let (x, z) = ((i % 6) as f32 - 2.5, (i / 6) as f32 - 2.5);
            let top = home + Vec3::new(x, r(-1.0, 1.0) * step, z);
            let (shape, place) = match floor {
                Floor::Batch => {
                    let p = top - Vec3::Y * 0.5;
                    parts.push(StaticBatchPart {
                        shape: PartShape::Cuboid([0.5; 3]),
                        translation: [p.x, p.y, p.z],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        material: 0,
                        layer: 0,
                        user_tag: 0,
                    });
                    continue;
                }
                Floor::Boxes => (ShapeRef::cuboid(half_piece), top - Vec3::Y * 0.5),
                Floor::Meshes => {
                    let corner =
                        |i: u32| Vec3::new((i % 2) as f32 - 0.5, 0.0, (i / 2) as f32 - 0.5);
                    let shape = ShapeRef::TriMesh {
                        vertices: (0..4).map(corner).collect(),
                        indices: vec![[0, 2, 1], [1, 2, 3]],
                    };
                    (shape, top)
                }
                Floor::Fields => {
                    let shape = ShapeRef::HeightField {
                        rows: 3,
                        cols: 3,
                        heights: vec![0.0; 9],
                        scale: Vec3::new(1.0, 1.0, 1.0),
                    };
                    (shape, top)
                }
            };
            solid(&mut w, &BodyDesc::fixed(at(place)), shape);
        }
        // Every other batch has its walls in it.
        let mut wall = |w: &mut PhysicsWorld, middle: Vec3, half: Vec3| {
            if parts.is_empty() || seed % 2 == 0 {
                solid(w, &BodyDesc::fixed(at(middle)), ShapeRef::cuboid(half));
                return;
            }
            parts.push(StaticBatchPart {
                shape: PartShape::Cuboid([half.x, half.y, half.z]),
                translation: [middle.x, middle.y, middle.z],
                ..parts[0]
            });
        };
        if walls > 0 {
            wall(
                &mut w,
                home + Vec3::new(-2.5, 1.0, 0.0),
                Vec3::new(0.5, 2.0, 3.0),
            );
        }
        if walls > 1 {
            wall(
                &mut w,
                home + Vec3::new(0.0, 1.0, -2.5),
                Vec3::new(3.0, 2.0, 0.5),
            );
        }
        if !parts.is_empty() {
            let data = StaticBatchData {
                parts,
                ..StaticBatchData::default()
            };
            let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
            w.insert_static_batch(&batch).unwrap();
        }
        let half = Vec3::new(r(0.2, 0.8), r(0.1, 0.4), r(0.2, 0.8));
        let mut place = Vec3::new(r(-0.5, 0.5), half.y + step, r(-0.5, 0.5));
        let mut turn = r(0.0, 6.0);
        if walls > 0 {
            (turn, place.x) = (0.0, -2.0 + half.x + r(-0.0005, 0.001));
        }
        if walls > 1 {
            place.z = -2.0 + half.z + r(-0.0005, 0.001);
        }
        let body = BodyDesc {
            rotation: Quat::from_axis_angle(Vec3::Y, turn),
            linear_velocity: Vec3::new(r(-1.0, 1.0), 0.0, r(-1.0, 1.0)),
            ..BodyDesc::dynamic(at(home + place))
        };
        bodies.push((solid(&mut w, &body, ShapeRef::cuboid(half)), half.y));
    }
    let jobs = JobSystem::new(0);
    let place = |w: &PhysicsWorld, b| w.body_pose(b).unwrap().0.relative_to(WorldPos::ORIGIN);
    let mut from = Vec::new();
    let mut sunk = vec![0.0f32; bodies.len()];
    for t in 0..600 {
        w.step(&jobs, DT);
        if t == 180 {
            from = bodies.iter().map(|(b, _)| place(&w, *b)).collect();
        }
        if t >= 60 {
            for ((b, half), sunk) in bodies.iter().zip(&mut sunk) {
                *sunk = sunk.max(half - place(&w, *b).y);
            }
        }
    }
    let each = bodies.iter().zip(from).zip(sunk);
    each.map(|(((b, _), from), sunk)| {
        let up = w.body_pose(*b).unwrap().1.rotate(Vec3::Y);
        Rest {
            is_asleep: w.is_sleeping(*b).unwrap(),
            crept: if up.y > 0.999 {
                (place(&w, *b) - from).length()
            } else {
                0.0
            },
            sunk,
        }
    })
    .collect()
}

/// They rest as on the backend's detection, and no lower than without PHYS-09d.
fn comes_to_rest(floor: Floor) {
    for step in [0.0, 1e-5, 5e-5, 1e-4, 2e-4, 4e-4] {
        for walls in 0..3 {
            let backend = rest(false, floor, step, walls);
            let kept = faults::set_seams_kept(true);
            let before = rest(true, floor, step, walls);
            faults::set_seams_kept(false);
            let now = rest(true, floor, step, walls);
            faults::set_seams_kept(kept);
            let asleep = |r: &[Rest]| r.iter().filter(|r| r.is_asleep).count();
            let crept = |r: &[Rest]| r.iter().map(|r| r.crept).fold(0.0, f32::max);
            let sunk = |r: &[Rest]| r.iter().map(|r| r.sunk).fold(0.0, f32::max);
            let row = [&backend, &before, &now].map(|r| (asleep(r), crept(r), sunk(r)));
            println!("{floor:?} step {step:e} walls {walls}: asleep, crept, sunk on the backend, before, now {row:?}");
            assert!(row[2].0 >= row[0].0, "awake");
            assert!(row[2].1 <= row[0].1 + 1e-3, "crept");
            assert!(row[2].2 <= row[1].2 + 1e-3, "sunk");
        }
    }
}

#[test]
fn boxes_come_to_rest_on_a_floor_of_boxes() {
    comes_to_rest(Floor::Boxes);
}

#[test]
fn boxes_come_to_rest_on_a_floor_of_meshes() {
    comes_to_rest(Floor::Meshes);
}

#[test]
fn boxes_come_to_rest_on_a_floor_of_fields() {
    comes_to_rest(Floor::Fields);
}

#[test]
fn boxes_come_to_rest_on_a_floor_in_one_batch() {
    comes_to_rest(Floor::Batch);
}

/// What impacts tell of boxes thrown on a ridge is what the ground gave them: a point that the solver was not
/// given tells nothing of the tick before.
#[test]
fn impacts_on_a_ridge_tell_what_was_given() {
    const MASS: f32 = 800.0;
    let jobs = JobSystem::new(0);
    let origin = WorldPos::ORIGIN;
    let (mut told_of, mut too_much) = (0, 0);
    for run in 0..300 {
        let mut rng = Rng::stream(run, StreamId(9));
        let mut r = |a: f32, b: f32| a + (b - a) * rng.f32();
        let mut w = world(origin, None, 0.0);
        tile(&mut w, origin, -16, 0, 0.05);
        tile(&mut w, origin, 0, 16, 0.05);
        let axis = Vec3::new(r(-1.0, 1.0), r(-1.0, 1.0), r(-1.0, 1.0)).normalize_or_zero();
        let body = BodyDesc {
            can_sleep: false,
            rotation: Quat::from_axis_angle(axis, r(0.0, 3.0)),
            linear_velocity: Vec3::new(r(-2.0, 2.0), r(-2.0, 0.0), r(-1.0, 1.0)),
            angular_velocity: Vec3::new(r(-4.0, 4.0), r(-4.0, 4.0), r(-4.0, 4.0)),
            mass: MassProps::Explicit {
                mass: MASS,
                center_of_mass: Vec3::ZERO,
                inertia: Vec3::new(130.0, 130.0, 130.0),
            },
            ..BodyDesc::dynamic(origin.offset(Vec3::new(r(-0.4, 0.4), 1.2, r(-3.0, 3.0))))
        };
        let b = w.create_body(&body).unwrap();
        let mut collider = ColliderDesc::new(ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
        collider.material = PhysicsMaterialId(1);
        collider.entity = euc_ecs::Entity::from_bits(1 << 32 | 9);
        w.attach_collider(b, &collider).unwrap();
        for _ in 0..180 {
            let was = w.body_velocity(b).unwrap().0;
            w.step(&jobs, DT);
            let now = w.body_velocity(b).unwrap().0;
            let given = (now - was + Vec3::Y * (9.81 * DT as f32)).length() * MASS;
            let told = w.events().iter().map(|e| match e {
                CollisionEvent::Impact { impulse, .. } => *impulse,
                _ => 0.0,
            });
            let told: f32 = told.sum();
            told_of += usize::from(told > 0.0);
            // Pushes off the two slopes add up to a little less than their sizes do.
            too_much += usize::from(told > given * 1.01 + 1.0);
        }
    }
    println!("{told_of} ticks told of, {too_much} too much");
    assert!(told_of > 400 && too_much == 0, "{too_much} of {told_of}");
}

/// A joint turns the contacts of its bodies off, so the slab a box is tied to does not hold it at the edge of
/// the next one: it falls as if only the next one were there.
#[test]
fn ground_a_body_is_tied_to_does_not_hold_it() {
    let at = |p: Vec3| WorldPos::ORIGIN.offset(p);
    for x in [0.05f32, 0.2, 0.35, 0.45] {
        let mut ends = Vec::new();
        for is_there in [false, true] {
            let mut w = world(WorldPos::ORIGIN, None, 1.0);
            let half = Vec3::new(2.0, 0.5, 2.0);
            let place = Vec3::new(-2.0, if is_there { -0.5 } else { -50.0 }, 0.0);
            let tied = add(&mut w, &BodyDesc::fixed(at(place)), ShapeRef::cuboid(half));
            let next = BodyDesc::fixed(at(Vec3::new(2.0, -0.5, 0.0)));
            add(&mut w, &next, ShapeRef::cuboid(half));
            let body = BodyDesc {
                angular_velocity: Vec3::Z * 2.0,
                ..BodyDesc::dynamic(at(Vec3::new(x, HALF, 0.0)))
            };
            let b = add(&mut w, &body, ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
            let joint = JointDesc::new(b, Some(tied), JointKind::Distance { max: 90.0 });
            w.create_joint(&joint).unwrap();
            let jobs = JobSystem::new(0);
            for _ in 0..90 {
                w.step(&jobs, DT);
            }
            ends.push(w.body_pose(b).unwrap().0.relative_to(WorldPos::ORIGIN));
        }
        assert!((ends[0] - ends[1]).length() < 1e-3, "{x}: {ends:?}");
    }
}

/// Ground of 1 m cells, 16 m a side, with a height each metre up to 25 cm either way and a bank round it: in
/// one piece or in tiles of 2 m.
struct Rough(Vec<f32>);

impl Rough {
    const SIDE: usize = 16;

    fn new(rng: &mut Rng) -> Rough {
        let n = Self::SIDE + 1;
        let height = |i: usize| {
            let is_bank = [i % n, i / n].iter().any(|k| k % Self::SIDE == 0);
            rng.f32() * 0.5 - 0.25 + if is_bank { 3.0 } else { 0.0 }
        };
        Rough((0..n * n).map(height).collect())
    }

    fn corner(&self, x: usize, z: usize) -> f32 {
        self.0[z * (Self::SIDE + 1) + x]
    }

    /// How high it is at a place, by whichever way a cell is cut is the lower.
    fn height(&self, x: f32, z: f32) -> f32 {
        let last = Self::SIDE as f32;
        let (x, z) = ((x + last * 0.5).max(0.0), (z + last * 0.5).max(0.0));
        let (i, k) = (
            (x as usize).min(Self::SIDE - 1),
            (z as usize).min(Self::SIDE - 1),
        );
        let (u, w) = (x - i as f32, z - k as f32);
        let [a, b, c, d] = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, z)| self.corner(i + x, k + z));
        let one = match u + w <= 1.0 {
            true => a + (b - a) * u + (c - a) * w,
            false => d + (c - d) * (1.0 - u) + (b - d) * (1.0 - w),
        };
        let two = match u >= w {
            true => a + (b - a) * u + (d - b) * w,
            false => a + (c - a) * w + (d - c) * u,
        };
        one.min(two)
    }

    /// Puts it in `w` as tiles of `cells` cells a side.
    fn lay(&self, w: &mut PhysicsWorld, cells: usize, is_mesh: bool) {
        let n = cells + 1;
        let half = cells as f32 * 0.5;
        for tile in 0..(Self::SIDE / cells).pow(2) {
            let (x, z) = (
                tile % (Self::SIDE / cells) * cells,
                tile / (Self::SIDE / cells) * cells,
            );
            let heights = (0..n * n).map(|i| self.corner(x + i % n, z + i / n));
            let shape = if is_mesh {
                let place = |(i, y)| Vec3::new((i % n) as f32 - half, y, (i / n) as f32 - half);
                let cells = (0..n * cells).filter(|i| i % n != cells);
                let halves = |i: usize| {
                    let (i, n) = (i as u32, n as u32);
                    [[i, i + n, i + 1], [i + 1, i + n, i + n + 1]]
                };
                ShapeRef::TriMesh {
                    vertices: heights.enumerate().map(place).collect(),
                    indices: cells.flat_map(halves).collect(),
                }
            } else {
                ShapeRef::HeightField {
                    rows: n as u32,
                    cols: n as u32,
                    heights: heights.collect(),
                    scale: Vec3::new(cells as f32, 1.0, cells as f32),
                }
            };
            let middle = |k: usize| k as f32 + half - Self::SIDE as f32 * 0.5;
            let at = WorldPos::ORIGIN.offset(Vec3::new(middle(x), 0.0, middle(z)));
            let body = w.create_body(&BodyDesc::fixed(at)).unwrap();
            w.attach_collider(body, &ColliderDesc::new(shape)).unwrap();
        }
    }
}

/// How the boxes come down on the rough ground.
#[derive(Clone, Copy, Debug)]
enum Fall {
    /// Let go at up to 2 m/s.
    Let,
    /// The same with a box of five times their weight let go over each.
    Loaded,
    /// Thrown at 12 m/s along the ground and up to 2 down.
    Thrown,
}

/// How many of twelve boxes that fall on rough ground have a corner over 3 cm in it for 10 ticks or more.
fn boxes_that_sink(seed: u64, cells: usize, is_mesh: bool, fall: Fall) -> usize {
    let jobs = JobSystem::new(0);
    let mut rng = Rng::stream(seed, StreamId(3));
    let ground = Rough::new(&mut rng);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: true,
        in_house_step: !matches!(fall, Fall::Let) || PhysicsWorldDesc::default().in_house_step,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    ground.lay(&mut w, cells, is_mesh);
    let mut within = |a: f32, b: f32| a + (b - a) * rng.f32();
    let mut boxes = Vec::new();
    for i in 0..12 {
        let mut any = |to: f32| Vec3::new(within(-to, to), within(-to, to), within(-to, to));
        let (off, axis, spin) = (any(0.5), any(1.0), any(4.0));
        let mut velocity = any(2.0);
        if matches!(fall, Fall::Thrown) {
            let along = Vec3::new(velocity.x, 0.0, velocity.z).normalize_or_zero() * 12.0;
            (velocity.x, velocity.z) = (along.x, along.z);
        }
        let half = Vec3::new(within(0.2, 0.7), within(0.1, 0.4), within(0.2, 0.7));
        let (x, z) = ((i % 4) as f32 * 3.0 - 4.5, (i / 4) as f32 * 4.0 - 4.0);
        let at = Vec3::new(x + off.x, 1.4, z + off.z);
        let body = BodyDesc {
            linear_velocity: Vec3::new(velocity.x, -velocity.y.abs(), velocity.z),
            angular_velocity: spin,
            rotation: Quat::from_axis_angle(axis.normalize_or_zero(), within(0.0, 6.0)),
            ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(at))
        };
        let body = w.create_body(&body).unwrap();
        w.attach_collider(body, &ColliderDesc::new(ShapeRef::cuboid(half)))
            .unwrap();
        boxes.push((body, half, 0));
        if matches!(fall, Fall::Loaded) {
            let mass = 5.0 * w.mass(body).unwrap();
            let sides = Vec3::new(half.x * half.x, half.y * half.y, half.z * half.z);
            let turns = Vec3::new(sides.y + sides.z, sides.x + sides.z, sides.x + sides.y);
            let load = BodyDesc {
                mass: MassProps::Explicit {
                    mass,
                    center_of_mass: Vec3::ZERO,
                    inertia: turns * (mass / 3.0),
                },
                ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(at + Vec3::Y * 1.2))
            };
            let load = w.create_body(&load).unwrap();
            w.attach_collider(load, &ColliderDesc::new(ShapeRef::cuboid(half)))
                .unwrap();
        }
    }
    for _ in 0..240 {
        w.step(&jobs, DT);
        for (body, half, sunk) in &mut boxes {
            let (at, turn) = w.body_pose(*body).unwrap();
            let at = at.relative_to(WorldPos::ORIGIN);
            // Not up on the bank.
            let is_in = at.x.abs().max(at.z.abs()) < 6.0;
            let is_deep = (0..8).any(|i| {
                let side = |bit: i32| if i & bit == 0 { -1.0 } else { 1.0 };
                let corner = Vec3::new(half.x * side(1), half.y * side(2), half.z * side(4));
                let corner = at + turn.rotate(corner);
                ground.height(corner.x, corner.z) - corner.y > 0.03
            });
            *sunk += usize::from(is_in && is_deep);
        }
    }
    boxes.iter().filter(|b| b.2 >= 10).count()
}

/// The rooms, of twelve boxes each. A debug build is slow, and has some of those where boxes sank in before a
/// deep contact was always made good.
const ROOMS: std::ops::Range<u64> = if cfg!(debug_assertions) {
    100..120
} else {
    0..150
};

/// Boxes let fall on rough ground in tiles sink into it no more than on the same ground in one.
fn boxes_stay_on_rough_tiles(is_mesh: bool, fall: Fall) {
    let sunk = |cells| -> usize {
        let each = ROOMS.map(|i| boxes_that_sink(i, cells, is_mesh, fall));
        each.sum()
    };
    let (whole, tiles) = (sunk(Rough::SIDE), sunk(2));
    println!(
        "of {} boxes {fall:?} {whole} sink in one piece, {tiles} in tiles",
        ROOMS.count() * 12
    );
    // About 1 loaded box in 7,200 sinks, in tiles and in one piece alike (PHYS-73). Of 36,000 thrown boxes 5 sink in
    // tiles and of 36,000 in one piece 4, so in these rooms it is chance where.
    let spared = usize::from(!matches!(fall, Fall::Let));
    assert!(
        tiles <= whole + spared,
        "{tiles} sink in tiles, {whole} in one"
    );
}

#[test]
fn boxes_stay_on_rough_tiles_of_fields() {
    boxes_stay_on_rough_tiles(false, Fall::Let);
}

#[test]
fn boxes_stay_on_rough_tiles_of_meshes() {
    boxes_stay_on_rough_tiles(true, Fall::Let);
}

#[test]
fn boxes_loaded_stay_on_rough_tiles_of_fields() {
    boxes_stay_on_rough_tiles(false, Fall::Loaded);
}

#[test]
fn boxes_loaded_stay_on_rough_tiles_of_meshes() {
    boxes_stay_on_rough_tiles(true, Fall::Loaded);
}

#[test]
fn boxes_thrown_stay_on_rough_tiles_of_fields() {
    boxes_stay_on_rough_tiles(false, Fall::Thrown);
}

#[test]
fn boxes_thrown_stay_on_rough_tiles_of_meshes() {
    boxes_stay_on_rough_tiles(true, Fall::Thrown);
}

/// A floor without friction, 4 m a piece, on the in-house step.
fn ice_floor(is_mesh: bool) -> PhysicsWorld {
    let mut w = in_house(world(WorldPos::ORIGIN, None, 1.0));
    for i in -6..6 {
        let shape = if is_mesh {
            let corner =
                |i: u32| Vec3::new((i % 2) as f32 * 4.0 - 2.0, 0.0, (i / 2) as f32 * 10.0 - 5.0);
            ShapeRef::TriMesh {
                vertices: (0..4).map(corner).collect(),
                indices: vec![[0, 2, 1], [1, 2, 3]],
            }
        } else {
            ShapeRef::cuboid(Vec3::new(2.0, 0.5, 5.0))
        };
        let top = if is_mesh { 0.0 } else { -0.5 };
        let at = WorldPos::ORIGIN.offset(Vec3::new(i as f32 * 4.0 + 2.0, top, 0.0));
        add(&mut w, &BodyDesc::fixed(at), shape);
    }
    w
}

/// A box that turns on the spot over a seam goes on turning, and stays where it is.
#[test]
fn a_box_turns_on_the_spot_over_a_seam() {
    let jobs = JobSystem::new(0);
    for is_mesh in [false, true] {
        for spin in [2.0, 5.0, 10.0, 20.0, 40.0] {
            for from in 0..12 {
                let mut w = ice_floor(is_mesh);
                let at = Vec3::new(-0.75 + 0.03 * from as f32, HALF, 0.0);
                let body = BodyDesc {
                    angular_velocity: Vec3::Y * spin,
                    angular_damping: 0.0,
                    ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(at))
                };
                let b = add(&mut w, &body, ShapeRef::cuboid(Vec3::new(HALF, HALF, HALF)));
                (0..120).for_each(|_| w.step(&jobs, DT));
                let (v, turn) = w.body_velocity(b).unwrap();
                let off = (turn - Vec3::Y * spin).length();
                assert!(
                    off < 0.01 && v.length() < 0.01,
                    "{spin} {from}: {v:?} {turn:?}"
                );
            }
        }
    }
}

/// What tumbles over flat ground without friction is pushed up by it and never along it, seams or not.
#[test]
fn what_tumbles_over_flat_pieces_is_not_pushed_along_them() {
    let jobs = JobSystem::new(0);
    let runs = if cfg!(debug_assertions) { 10 } else { 60 };
    for (is_mesh, kind) in (0..8).map(|i| (i % 2 == 1, i / 2)) {
        for (speed, spin) in [(0.0, 3.0), (3.0, 8.0), (12.0, 20.0)] {
            for run in 0..runs {
                let mut rng = Rng::stream(run, StreamId(77 + kind));
                let mut r = |a: f32, b: f32| a + (b - a) * rng.f32();
                let mut any = |x: f32, y: f32| Vec3::new(r(-x, x), r(-y, y), r(-x, x));
                let (axis, turn) = (any(1.0, 1.0), any(1.0, 1.0));
                let points = (0..12).map(|_| any(0.6, 0.4)).collect();
                let shape = match kind {
                    0 => ShapeRef::cuboid(Vec3::new(r(0.1, 0.6), r(0.1, 0.6), r(0.1, 0.6))),
                    1 => ShapeRef::Cylinder {
                        half_height: r(0.1, 0.5),
                        radius: r(0.1, 0.5),
                    },
                    2 => ShapeRef::Capsule {
                        half_height: r(0.1, 0.5),
                        radius: r(0.1, 0.4),
                    },
                    _ => ShapeRef::ConvexHull { points },
                };
                let body = BodyDesc {
                    linear_damping: 0.0,
                    angular_damping: 0.0,
                    rotation: Quat::from_axis_angle(axis.normalize_or_zero(), r(0.0, 3.0)),
                    linear_velocity: Vec3::X * speed,
                    angular_velocity: turn.normalize_or_zero() * spin,
                    ..BodyDesc::dynamic(WorldPos::ORIGIN.offset(Vec3::new(
                        r(-2.0, 2.0) - speed * 0.8,
                        0.9,
                        0.0,
                    )))
                };
                let mut w = ice_floor(is_mesh);
                let b = add(&mut w, &body, shape);
                (0..100).for_each(|_| w.step(&jobs, DT));
                let v = w.body_velocity(b).unwrap().0;
                let along = Vec3::new(v.x - speed, 0.0, v.z).length();
                assert!(
                    along < 0.01,
                    "mesh {is_mesh}, kind {kind}, {speed} m/s, run {run}: {along} m/s"
                );
            }
        }
    }
}
