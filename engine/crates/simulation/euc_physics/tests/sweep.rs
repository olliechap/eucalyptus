//! PHYS-11a: on the in-house step a fast body does not pass through what is thin. How the sweeps leave alone what the
//! contacts stopped is for `step.rs` to say, whose bodies roll, spin and tip.

use euc_ecs::{Entity, World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Rng, StreamId, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_format::{PartShape, StaticBatchData, StaticBatchPart};
use euc_verify_harness::bench::{exclusive, measure};

const DT: f64 = 1.0 / 60.0;
/// Bodies to a scene, in rows of 8 with 4 m between them.
const LANES: usize = 64;

fn at(p: Vec3) -> WorldPos {
    WorldPos(DVec3::new(p.x.into(), p.y.into(), p.z.into()))
}

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn between(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * rng.f32()
}

fn direction(rng: &mut Rng) -> Vec3 {
    let mut b = || between(rng, -1.0, 1.0);
    (vec3(b(), b(), b()) + Vec3::Y * 0.01).normalize_or_zero()
}

/// Nothing falls.
fn desc() -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        gravity: Vec3::ZERO,
        deterministic: true,
        in_house_detection: true,
        in_house_step: true,
        ..PhysicsWorldDesc::default()
    }
}

fn world() -> PhysicsWorld {
    PhysicsWorld::new(desc()).unwrap()
}

fn add(w: &mut PhysicsWorld, body: &BodyDesc, collider: &ColliderDesc) -> BodyHandle {
    let b = w.create_body(body).unwrap();
    w.attach_collider(b, collider).unwrap();
    b
}

fn place(w: &PhysicsWorld, b: BodyHandle) -> Vec3 {
    w.body_pose(b).unwrap().0.relative_to(WorldPos::ORIGIN)
}

fn lane(i: usize) -> Vec3 {
    vec3(
        4.0 * (i % 8) as f32 - 14.0,
        0.0,
        4.0 * (i / 8) as f32 - 14.0,
    )
}

#[derive(Clone, Copy, Debug)]
enum Sheet {
    Box,
    Mesh,
    Field,
    Batch,
}

const SHEETS: [Sheet; 4] = [Sheet::Box, Sheet::Mesh, Sheet::Field, Sheet::Batch];

/// A sheet 200 m wide whose upper face is at a height of zero, 1 cm thick if it has any thickness.
fn sheet(w: &mut PhysicsWorld, sheet: Sheet) {
    let half = vec3(100.0, 0.005, 100.0);
    let shape = match sheet {
        Sheet::Box => ShapeRef::cuboid(half),
        Sheet::Mesh => ShapeRef::TriMesh {
            vertices: [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)]
                .map(|(x, z)| vec3(100.0 * x, 0.0, 100.0 * z))
                .to_vec(),
            indices: vec![[0, 1, 2], [0, 2, 3]],
        },
        Sheet::Field => ShapeRef::HeightField {
            rows: 21,
            cols: 21,
            heights: vec![0.0; 21 * 21],
            scale: vec3(200.0, 1.0, 200.0),
        },
        Sheet::Batch => {
            let data = StaticBatchData {
                parts: vec![StaticBatchPart {
                    shape: PartShape::Cuboid([half.x, half.y, half.z]),
                    translation: [0.0, -half.y, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    material: 0,
                    layer: 0,
                    user_tag: 0,
                }],
                ..StaticBatchData::default()
            };
            let batch = PreparedStaticBatch::prepare(&data, w.desc().regions.as_ref()).unwrap();
            w.insert_static_batch(&batch).unwrap();
            return;
        }
    };
    let down = if matches!(sheet, Sheet::Box) {
        half.y
    } else {
        0.0
    };
    let body = BodyDesc::fixed(at(Vec3::Y * -down));
    add(w, &body, &ColliderDesc::new(shape));
}

/// Bodies of one kind: the colliders of each, and where on it they are.
fn forms() -> [(&'static str, Vec<(ShapeRef, Vec3)>); 8] {
    let points = (0..8).map(|i| {
        let side = |bit: i32, half: f32| if i & bit == 0 { -half } else { half };
        // Wider at one end.
        vec3(
            side(1, 0.2),
            side(2, 0.1),
            side(4, if i & 2 == 0 { 0.4 } else { 0.2 }),
        )
    });
    let one = |shape: ShapeRef| vec![(shape, Vec3::ZERO)];
    [
        ("ball", one(ShapeRef::sphere(0.1))),
        ("small ball", one(ShapeRef::sphere(0.004))),
        (
            "small box",
            one(ShapeRef::cuboid(vec3(0.006, 0.006, 0.006))),
        ),
        ("box", one(ShapeRef::cuboid(vec3(0.4, 0.05, 0.2)))),
        ("capsule", one(ShapeRef::capsule(0.3, 0.05))),
        (
            "cylinder",
            one(ShapeRef::Cylinder {
                half_height: 0.05,
                radius: 0.3,
            }),
        ),
        (
            "hull",
            one(ShapeRef::ConvexHull {
                points: points.collect(),
            }),
        ),
        (
            "two balls",
            [-0.3f32, 0.3]
                .map(|x| (ShapeRef::sphere(0.08), Vec3::X * x))
                .to_vec(),
        ),
    ]
}

/// Throws one body down each lane, from heights that put its landing anywhere in a tick.
fn throw(
    w: &mut PhysicsWorld,
    form: &[(ShapeRef, Vec3)],
    ccd: Ccd,
    speed: f32,
    rng: &mut Rng,
) -> Vec<BodyHandle> {
    (0..LANES)
        .map(|i| {
            let aside = vec3(between(rng, -0.3, 0.3), -1.0, between(rng, -0.3, 0.3));
            let body = BodyDesc {
                ccd,
                rotation: Quat::from_axis_angle(direction(rng), between(rng, 0.0, 3.0)),
                linear_velocity: aside.normalize_or_zero() * speed,
                angular_velocity: direction(rng) * between(rng, 0.0, 20.0),
                ..BodyDesc::dynamic(at(lane(i) + Vec3::Y * between(rng, 1.0, 6.0)))
            };
            let b = w.create_body(&body).unwrap();
            for (shape, offset) in form {
                let collider = ColliderDesc {
                    local: Transform {
                        translation: *offset,
                        ..Transform::IDENTITY
                    },
                    ..ColliderDesc::new(shape.clone())
                };
                w.attach_collider(b, &collider).unwrap();
            }
            b
        })
        .collect()
}

#[test]
fn nothing_passes_through_a_thin_sheet() {
    let jobs = JobSystem::new(0);
    let mut through = Vec::new();
    let mut rng = Rng::stream(1, StreamId(0));
    for on in SHEETS {
        for (name, form) in forms() {
            for speed in [40.0, 90.0, 250.0, 400.0] {
                for ccd in [Ccd::Speculative, Ccd::Swept] {
                    let mut w = world();
                    sheet(&mut w, on);
                    let bodies = throw(&mut w, &form, ccd, speed, &mut rng);
                    for _ in 0..60 {
                        w.step(&jobs, DT);
                    }
                    let is_through = |b: &&BodyHandle| place(&w, **b).y < 0.0;
                    let gone = bodies.iter().filter(is_through).count();
                    through
                        .extend((0..gone).map(|_| format!("{name}, {speed} m/s, {on:?}, {ccd:?}")));
                    let stopped = bodies.iter().filter(|b| {
                        let (v, _) = w.body_velocity(**b).unwrap();
                        v.y > -1.0
                    });
                    // None is held in the sheet for good.
                    assert!(
                        stopped.count() >= LANES - 1,
                        "{name} at {speed} m/s, {on:?}"
                    );
                }
            }
        }
    }
    // Of 16,384. What is left over is two balls on one body, one on each side, that turn more than once in a tick.
    assert!(through.len() <= 2, "{through:?}");
}

/// A thin rod that lands with one end stops there, and its other end swings at the wall from hardly any way off. It is not to come out
/// behind, but for a few.
#[test]
fn the_ends_of_rods_stay_before_a_thin_wall() {
    let jobs = JobSystem::new(0);
    let round = ShapeRef::Cylinder {
        half_height: 1.0,
        radius: 0.03,
    };
    let square = ShapeRef::cuboid(vec3(0.03, 1.0, 0.03));
    let half = 0.01;
    for (name, shape) in [("round", round), ("square", square)] {
        let mut out = 0;
        for speed in [3.0, 10.0, 40.0, 90.0, 250.0] {
            for spin in [0.0, 20.0, 60.0, 100.0] {
                let mut w = world();
                let wall = ColliderDesc::new(ShapeRef::cuboid(vec3(half, 60.0, 60.0)));
                add(&mut w, &BodyDesc::fixed(WorldPos::ORIGIN), &wall);
                let mut rng = Rng::stream(3, StreamId(1));
                let bodies: Vec<_> = (0..100)
                    .map(|i| {
                        let place = vec3(
                            between(&mut rng, -2.9, -2.1),
                            (i % 10 - 5) as f32 * 5.0,
                            (i / 10 - 5) as f32 * 5.0,
                        );
                        let aside = between(&mut rng, -0.2, 0.2);
                        let body = BodyDesc {
                            rotation: Quat::from_axis_angle(
                                direction(&mut rng),
                                between(&mut rng, -3.0, 3.0),
                            ),
                            linear_velocity: vec3(1.0, aside, 0.0) * speed,
                            angular_velocity: direction(&mut rng) * spin,
                            ..BodyDesc::dynamic(at(place))
                        };
                        add(&mut w, &body, &ColliderDesc::new(shape.clone()))
                    })
                    .collect();
                let mut was = [f32::MIN; 100];
                for _ in 0..60 {
                    w.step(&jobs, DT);
                    for (b, was) in bodies.iter().zip(&mut was) {
                        let (_, turn) = w.body_pose(*b).unwrap();
                        let end = place(&w, *b).x + turn.rotate(Vec3::Y).x.abs();
                        out += usize::from(end > half && *was <= half);
                        *was = end;
                    }
                }
                let is_before = |b: &BodyHandle| place(&w, *b).x < 0.0;
                assert!(bodies.iter().all(is_before), "{name}, {speed}, {spin}");
            }
        }
        println!("{name}: an end comes out {out} times");
        assert!(out <= 200, "{name}: {out}");
    }
}

/// Flat ground of pieces 2 m long. What slides on it goes as far as its speed says: no edge between two of them puts it
/// back, which its speed would not tell.
#[test]
fn nothing_is_held_up_on_flat_ground() {
    const PIECES: i32 = 80;
    let jobs = JobSystem::new(0);
    let long = 2.0 * PIECES as f32;
    let ground = |w: &mut PhysicsWorld, on: Sheet| {
        let half = vec3(1.0, 0.5, 40.0);
        let middles = (0..PIECES).map(|i| vec3((2 * i + 1) as f32 - long / 2.0, -0.5, 0.0));
        let side = PIECES as u32 + 1;
        let shape = match on {
            Sheet::Box => {
                for p in middles {
                    let piece = ColliderDesc::new(ShapeRef::cuboid(half));
                    add(w, &BodyDesc::fixed(at(p)), &piece);
                }
                return;
            }
            Sheet::Batch => {
                let part = |p: Vec3| StaticBatchPart {
                    shape: PartShape::Cuboid([half.x, half.y, half.z]),
                    translation: [p.x, p.y, p.z],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    material: 0,
                    layer: 0,
                    user_tag: 0,
                };
                let data = StaticBatchData {
                    parts: middles.map(part).collect(),
                    ..StaticBatchData::default()
                };
                let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
                w.insert_static_batch(&batch).unwrap();
                return;
            }
            Sheet::Mesh => ShapeRef::TriMesh {
                vertices: (0..side * side)
                    .map(|i| {
                        let [x, z] = [i % side, i / side].map(|i| 2.0 * i as f32 - long / 2.0);
                        vec3(x, 0.0, z)
                    })
                    .collect(),
                indices: (0..side * (side - 1))
                    .filter(|i| i % side != side - 1)
                    .flat_map(|i| [[i, i + side, i + 1], [i + 1, i + side, i + side + 1]])
                    .collect(),
            },
            Sheet::Field => ShapeRef::HeightField {
                rows: side,
                cols: side,
                heights: vec![0.0; (side * side) as usize],
                scale: vec3(long, 1.0, long),
            },
        };
        let body = BodyDesc::fixed(WorldPos::ORIGIN);
        add(w, &body, &ColliderDesc::new(shape));
    };
    let disc = ShapeRef::Cylinder {
        half_height: 0.1,
        radius: 0.3,
    };
    let shapes = [
        (ShapeRef::cuboid(vec3(0.3, 0.1, 0.2)), 0.1),
        (ShapeRef::cuboid(vec3(0.9, 0.05, 0.5)), 0.05),
        (ShapeRef::sphere(0.15), 0.15),
        (disc, 0.1),
    ];
    for on in SHEETS {
        // Loaded with five times its weight, or not.
        for load in [0.0, 5.0] {
            for speed in [15.0, 30.0, 60.0] {
                let mut d = desc();
                d.gravity = Vec3::Y * -9.81;
                let ice = PhysicsMaterial {
                    dynamic_friction: 0.0,
                    friction_combine: CombineMode::Min,
                    ..PhysicsMaterial::default()
                };
                let material = d.materials.add(ice).unwrap();
                let mut w = PhysicsWorld::new(d).unwrap();
                ground(&mut w, on);
                let mut bodies = Vec::new();
                for (i, (shape, up)) in shapes.iter().enumerate() {
                    for k in 0..4u8 {
                        let k = f32::from(k);
                        let start = vec3(-70.0 + 0.37 * k, *up, 6.0 * i as f32 + k - 10.0);
                        let body = BodyDesc {
                            linear_velocity: vec3(speed, 0.0, 0.0),
                            linear_damping: 0.0,
                            ..BodyDesc::dynamic(at(start))
                        };
                        let collider = ColliderDesc {
                            material,
                            ..ColliderDesc::new(shape.clone())
                        };
                        bodies.push((add(&mut w, &body, &collider), start.x));
                    }
                }
                let far = 120.0;
                for _ in 0..(far / speed * 60.0) as u32 {
                    for (b, _) in &bodies {
                        let push = -load * 9.81 * w.mass(*b).unwrap() * DT as f32;
                        let p = w.body_pose(*b).unwrap().0;
                        w.apply_impulse(*b, Vec3::Y * push, p).unwrap();
                    }
                    w.step(&jobs, DT);
                }
                let least = bodies.iter().map(|(b, x)| place(&w, *b).x - x);
                let least = least.fold(f32::MAX, f32::min);
                assert!(least > far - 2.0, "{on:?}, {load}, {speed} m/s: {least} m");
            }
        }
    }
}

/// A wall that a game moves toward what is thrown at it.
#[test]
fn nothing_passes_through_a_wall_that_comes_at_it() {
    let jobs = JobSystem::new(0);
    let mut rng = Rng::stream(6, StreamId(0));
    // One smaller than the wall's way in a tick may be left behind it once it has stopped.
    for (name, form) in forms().into_iter().filter(|f| !f.0.starts_with("small")) {
        for (speed, ccd) in [35.0, 90.0, 200.0]
            .map(|s| [(s, Ccd::Speculative), (s, Ccd::Swept)])
            .concat()
        {
            let mut w = world();
            let wall = BodyDesc {
                kind: BodyKind::Kinematic,
                ..BodyDesc::fixed(WorldPos::ORIGIN)
            };
            let thin = ColliderDesc::new(ShapeRef::cuboid(vec3(40.0, 0.01, 40.0)));
            let wall = add(&mut w, &wall, &thin);
            let bodies = throw(&mut w, &form, ccd, speed, &mut rng);
            let mut y = 0.0;
            for _ in 0..30 {
                y += 5.0 * DT as f32;
                w.set_kinematic_target(wall, at(Vec3::Y * y), Quat::IDENTITY)
                    .unwrap();
                w.step(&jobs, DT);
            }
            let through = bodies.iter().filter(|b| place(&w, **b).y < y).count();
            assert_eq!(through, 0, "{name} at {speed} m/s");
        }
    }
}

/// A ball at 60 m/s and a sheet that drifts. Only one that asks to be swept against what moves is.
#[test]
fn a_swept_ball_does_not_pass_through_a_loose_sheet() {
    let jobs = JobSystem::new(0);
    for i in 0..20u8 {
        let mut w = world();
        let sheet = BodyDesc {
            linear_velocity: vec3(0.0, 1.0, 0.0),
            ..BodyDesc::dynamic(WorldPos::ORIGIN)
        };
        let thin = ShapeRef::cuboid(vec3(2.0, 0.005, 2.0));
        let sheet = add(&mut w, &sheet, &ColliderDesc::new(thin));
        let ball = BodyDesc {
            ccd: Ccd::Swept,
            linear_velocity: vec3(0.0, -60.0, 0.0),
            ..BodyDesc::dynamic(at(vec3(0.0, 3.0 + 0.05 * f32::from(i), 0.0)))
        };
        let ball = add(&mut w, &ball, &ColliderDesc::new(ShapeRef::sphere(0.05)));
        for _ in 0..30 {
            w.step(&jobs, DT);
            let (ball, sheet) = (place(&w, ball), place(&w, sheet));
            assert!(ball.y > sheet.y, "{ball:?} is under {sheet:?}");
        }
    }
}

/// Layers that do not meet, and a joint with contacts off.
#[test]
fn what_does_not_meet_does_not_stop_a_body() {
    let jobs = JobSystem::new(0);
    let layer = CollisionLayer::new(1).unwrap();
    let mut d = desc();
    d.matrix.set(layer, CollisionLayer::DEFAULT, false);
    for joined in [false, true] {
        let mut w = PhysicsWorld::new(d.clone()).unwrap();
        let thin = ColliderDesc {
            layer: if joined {
                CollisionLayer::DEFAULT
            } else {
                layer
            },
            ..ColliderDesc::new(ShapeRef::cuboid(vec3(2.0, 0.005, 2.0)))
        };
        let sheet = add(&mut w, &BodyDesc::fixed(WorldPos::ORIGIN), &thin);
        let ball = BodyDesc {
            linear_velocity: vec3(0.0, -90.0, 0.0),
            linear_damping: 0.0,
            ..BodyDesc::dynamic(at(vec3(0.0, 3.0, 0.0)))
        };
        let ball = add(&mut w, &ball, &ColliderDesc::new(ShapeRef::sphere(0.05)));
        if joined {
            // It slides along the joint's axis as if there were none.
            let kind = JointKind::Prismatic {
                axis: Vec3::Y,
                limits: None,
            };
            let mut joint = JointDesc::new(sheet, Some(ball), kind);
            joint.frame_b.translation = vec3(0.0, -3.0, 0.0);
            joint.contacts_enabled = false;
            w.create_joint(&joint).unwrap();
        }
        for _ in 0..6 {
            w.step(&jobs, DT);
        }
        let y = place(&w, ball).y;
        assert!((y + 6.0).abs() < 0.05, "joined {joined}: {y}");
    }
}

/// A body is told of once as entering and once as leaving a sensor that it passes through within a tick, but not one
/// behind the wall that stopped it.
#[test]
fn a_sensor_passed_within_a_tick_is_told_of() {
    let jobs = JobSystem::new(0);
    let mut ecs = World::new(WorldDesc::default());
    for ccd in [Ccd::Speculative, Ccd::Swept] {
        for i in 0..20u8 {
            let mut w = world();
            sheet(&mut w, Sheet::Box);
            let mut gate = |w: &mut PhysicsWorld, y: f32| {
                let entity = ecs.spawn();
                let body = BodyDesc {
                    entity: Some(entity),
                    ..BodyDesc::fixed(at(Vec3::Y * y))
                };
                let sensor = ColliderDesc {
                    sensor: true,
                    ..ColliderDesc::new(ShapeRef::cuboid(vec3(1.0, 0.01, 1.0)))
                };
                add(w, &body, &sensor);
                entity
            };
            let (before, behind) = (gate(&mut w, 1.0), gate(&mut w, -0.2));
            let mine = ecs.spawn();
            let ball = BodyDesc {
                ccd,
                entity: Some(mine),
                linear_velocity: vec3(0.0, -90.0, 0.0),
                ..BodyDesc::dynamic(at(vec3(0.0, 4.0 + 0.075 * f32::from(i), 0.0)))
            };
            add(&mut w, &ball, &ColliderDesc::new(ShapeRef::sphere(0.05)));
            let mut told = [[0; 2]; 2];
            for _ in 0..12 {
                w.step(&jobs, DT);
                for event in w.events() {
                    let (sensor, way): (&Entity, usize) = match event {
                        CollisionEvent::TriggerEnter { sensor, .. } => (sensor, 0),
                        CollisionEvent::TriggerExit { sensor, .. } => (sensor, 1),
                        _ => continue,
                    };
                    told[usize::from(*sensor == behind)][way] += 1;
                    assert!([before, behind].contains(sensor));
                }
            }
            // A ball that bounces comes back through it slowly.
            assert_eq!(told, [[1, 1], [0, 0]], "{ccd:?}, start {i}");
        }
    }
}

/// What spins by within a centimetre of a sensor is not told of.
#[test]
fn a_sensor_that_is_only_neared_is_not_told_of() {
    let jobs = JobSystem::new(0);
    let mut ecs = World::new(WorldDesc::default());
    for i in 0..40u8 {
        let mut w = world();
        let gate = BodyDesc {
            entity: Some(ecs.spawn()),
            ..BodyDesc::fixed(WorldPos::ORIGIN)
        };
        let sensor = ColliderDesc {
            sensor: true,
            ..ColliderDesc::new(ShapeRef::cuboid(vec3(0.1, 0.01, 0.1)))
        };
        add(&mut w, &gate, &sensor);
        // A rod that lies level and turns about the upright, 2 to 10 mm above. Within 1 mm it touches.
        let gap = 0.002 + 0.002 * f32::from(i % 5);
        let rod = BodyDesc {
            entity: Some(ecs.spawn()),
            rotation: Quat::from_axis_angle(Vec3::X, std::f32::consts::FRAC_PI_2),
            linear_velocity: Vec3::X * 90.0,
            angular_velocity: Vec3::Y * 60.0,
            ..BodyDesc::dynamic(at(vec3(-4.0 - 0.04 * f32::from(i), 0.04 + gap, 0.0)))
        };
        let shape = ShapeRef::Cylinder {
            half_height: 1.0,
            radius: 0.03,
        };
        add(&mut w, &rod, &ColliderDesc::new(shape));
        for _ in 0..8 {
            w.step(&jobs, DT);
            assert!(w.events().is_empty(), "start {i}: {:?}", w.events());
        }
    }
}

/// The same with threads and without, and from a snapshot.
#[test]
fn sweeps_are_the_same_every_time() {
    let run = |workers: usize, restores: bool, subset: bool| {
        let jobs = JobSystem::new(workers);
        let mut rng = Rng::stream(3, StreamId(0));
        let mut w = world();
        sheet(&mut w, Sheet::Batch);
        let forms = forms();
        let bodies = throw(&mut w, &forms[3].1, Ccd::Swept, 90.0, &mut rng);
        let others = throw(&mut w, &forms[5].1, Ccd::Speculative, 60.0, &mut rng);
        let all = [bodies, others].concat();
        for tick in 0..20 {
            if restores && tick == 3 {
                let kept = w.snapshot();
                w.step(&jobs, DT);
                w.restore(&kept).unwrap();
            }
            if subset {
                w.step_subset(&jobs, DT, &all).unwrap();
            } else {
                w.step(&jobs, DT);
            }
        }
        assert!(all.iter().all(|b| place(&w, *b).y > 0.0));
        let bits = |b: &BodyHandle| {
            let (p, v) = (place(&w, *b), w.body_velocity(*b).unwrap());
            [p, v.0, v.1].map(|v| [v.x, v.y, v.z].map(f32::to_bits))
        };
        all.iter().map(bits).collect::<Vec<_>>()
    };
    let first = run(0, false, false);
    assert!(first == run(3, false, false), "with threads");
    assert!(first == run(0, true, false), "after a restore");
    // A subset's step starts its contacts anew, so it only keeps them out.
    run(0, false, true);
}

/// A sheet along the edge of two regions, which bodies are thrown at from either side.
#[test]
fn nothing_passes_through_a_sheet_on_a_region_edge() {
    let jobs = JobSystem::new(0);
    let mut rng = Rng::stream(4, StreamId(0));
    let grid = PhysicsWorldDesc {
        regions: Some(RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap()),
        ..desc()
    };
    for (_, form) in forms() {
        let mut w = PhysicsWorld::new(grid.clone()).unwrap();
        let thin = ShapeRef::cuboid(vec3(0.005, 40.0, 40.0));
        let middle = vec3(0.0, 128.0, 128.0);
        add(
            &mut w,
            &BodyDesc::fixed(at(middle)),
            &ColliderDesc::new(thin),
        );
        let mut bodies = throw(&mut w, &form, Ccd::Swept, 90.0, &mut rng);
        for (i, b) in bodies.iter_mut().enumerate() {
            let side = if i % 2 == 0 { -1.0 } else { 1.0 };
            let (p, v) = (place(&w, *b), w.body_velocity(*b).unwrap());
            let from = middle + vec3(side * p.y, p.x, p.z);
            w.teleport_body(*b, at(from), Quat::IDENTITY).unwrap();
            w.set_velocity(*b, vec3(side * v.0.y, v.0.x, v.0.z), v.1)
                .unwrap();
        }
        for _ in 0..20 {
            w.step(&jobs, DT);
        }
        for (i, b) in bodies.iter().enumerate() {
            let x = place(&w, *b).x;
            assert!((x < 0.0) == (i % 2 == 0), "{i}: {x}");
        }
    }
}

/// Below a height field is the inside of the ground, which a body leaves upwards at any speed, no faster than it came. Down it does
/// not go again.
#[test]
fn a_body_leaves_the_ground_of_a_height_field_upwards() {
    let jobs = JobSystem::new(0);
    for (name, parts) in forms() {
        for speed in [2.0, 10.0, 60.0, 250.0] {
            let mut rng = Rng::stream(7, StreamId(speed as u64));
            let mut w = world();
            sheet(&mut w, Sheet::Field);
            let bodies: Vec<_> = (0..LANES)
                .map(|i| {
                    let body = BodyDesc {
                        linear_velocity: Vec3::Y * speed,
                        rotation: Quat::from_axis_angle(direction(&mut rng), 1.0),
                        ..BodyDesc::dynamic(at(lane(i) - Vec3::Y * between(&mut rng, 1.0, 2.0)))
                    };
                    let b = w.create_body(&body).unwrap();
                    for (shape, offset) in &parts {
                        let part = ColliderDesc {
                            local: Transform {
                                translation: *offset,
                                ..Transform::IDENTITY
                            },
                            ..ColliderDesc::new(shape.clone())
                        };
                        w.attach_collider(b, &part).unwrap();
                    }
                    b
                })
                .collect();
            let mut most = 0.0f32;
            for tick in 0..260 {
                if tick == 120 {
                    for b in &bodies {
                        assert!(place(&w, *b).y > 0.0, "{name} {speed}");
                        w.set_velocity(*b, Vec3::Y * -speed, Vec3::ZERO).unwrap();
                    }
                }
                w.step(&jobs, DT);
                if tick < 120 {
                    most = bodies
                        .iter()
                        .map(|b| w.body_velocity(*b).unwrap().0.length())
                        .fold(most, f32::max);
                }
            }
            assert!(most < 1.001 * speed, "{name} {speed}: {most}");
            assert!(
                bodies.iter().all(|b| place(&w, *b).y > 0.0),
                "{name} {speed}"
            );
        }
    }
}

/// What 1,024 boxes cost while they fly over a field at 90 m/s, each swept in every tick, on both steps.
#[test]
#[ignore = "a benchmark"]
fn bench_fast_boxes() {
    let _alone = exclusive();
    let jobs = JobSystem::new(0);
    for in_house in [false, true] {
        let mut rng = Rng::stream(5, StreamId(0));
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            in_house_detection: in_house,
            in_house_step: in_house,
            ..desc()
        })
        .unwrap();
        let field = ShapeRef::HeightField {
            rows: 257,
            cols: 257,
            heights: vec![0.0; 257 * 257],
            scale: vec3(256.0, 1.0, 256.0),
        };
        let ground = BodyDesc::fixed(WorldPos::ORIGIN);
        add(&mut w, &ground, &ColliderDesc::new(field));
        let small = ColliderDesc::new(ShapeRef::cuboid(vec3(0.4, 0.05, 0.2)));
        for i in 0..1_024u16 {
            let (x, z) = (
                f32::from(i % 32) * 4.0 - 120.0,
                f32::from(i / 32) * 4.0 - 64.0,
            );
            let body = BodyDesc {
                linear_velocity: vec3(90.0, 0.0, 0.0),
                angular_velocity: direction(&mut rng) * 5.0,
                linear_damping: 0.0,
                ..BodyDesc::dynamic(at(vec3(x, 0.6, z)))
            };
            add(&mut w, &body, &small);
        }
        w.step(&jobs, DT);
        // Four steps to a sample, so that all still fly over the field in the last.
        let name = if in_house { "in_house" } else { "backend" };
        measure(&format!("euc_physics::bench_fast_boxes_{name}"), || {
            (0..4).for_each(|_| w.step(&jobs, DT));
        });
    }
}
