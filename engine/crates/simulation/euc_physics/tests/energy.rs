//! What bounces, and what joints hold together, gains no energy from being solved in steps (PHYS-68).

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Rng, StreamId, Transform, Vec3, WorldPos};
use euc_physics::{
    AxisDrive, AxisMotion, BodyDesc, BodyHandle, ColliderDesc, CollisionLayer, CombineMode, D6Desc,
    JointDesc, JointDrive, JointKind, MassProps, PhysicsMaterial, PhysicsWorld, PhysicsWorldDesc,
    ShapeRef,
};

const DT: f64 = 1.0 / 60.0;

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn at(p: Vec3) -> WorldPos {
    WorldPos(DVec3::new(p.x.into(), p.y.into(), p.z.into()))
}

fn within(r: &mut Rng, most: f32) -> Vec3 {
    let mut one = || most * (2.0 * r.f32() - 1.0);
    v(one(), one(), one())
}

/// A way, and never none.
fn way(r: &mut Rng) -> Vec3 {
    (within(r, 1.0) + v(0.0, 0.0, 1e-3)).normalize_or_zero()
}

/// A world of the in-house step, without a pull.
fn floating() -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        gravity: Vec3::ZERO,
        deterministic: true,
        in_house_detection: true,
        in_house_step: true,
        ..PhysicsWorldDesc::default()
    }
}

fn free(place: Vec3, linear: Vec3, angular: Vec3) -> BodyDesc {
    BodyDesc {
        linear_velocity: linear,
        angular_velocity: angular,
        linear_damping: 0.0,
        angular_damping: 0.0,
        ..BodyDesc::dynamic(at(place))
    }
}

/// How much a body moves, for its mass. `inertia` is about each of its own axes, also for its mass.
fn energy(w: &PhysicsWorld, body: BodyHandle, inertia: Vec3) -> f32 {
    let (linear, angular) = w.body_velocity(body).unwrap();
    let own = w.body_pose(body).unwrap().1.inverse().rotate(angular);
    let turning = inertia.x * own.x * own.x + inertia.y * own.y * own.y + inertia.z * own.z * own.z;
    0.5 * (linear.dot(linear) + turning)
}

/// Sixty bodies thrown about a closed room for five seconds, each by itself: what the greatest of their energies and what all
/// of them came to, for what they had.
fn thrown_about(
    shape: &ShapeRef,
    inertia: Vec3,
    bounce: f32,
    friction: f32,
    speed: f32,
) -> (f32, f32) {
    let jobs = JobSystem::new(0);
    let mut r = Rng::stream(20, StreamId(0));
    let mut desc = floating();
    let layer = CollisionLayer::new(1).unwrap();
    desc.matrix.set(layer, layer, false);
    let material = desc.materials.add(PhysicsMaterial {
        dynamic_friction: friction,
        restitution: bounce,
        restitution_combine: CombineMode::Max,
        friction_combine: CombineMode::Min,
        ..PhysicsMaterial::default()
    });
    let mut w = PhysicsWorld::new(desc).unwrap();
    for wall in [Vec3::X, Vec3::Y, Vec3::Z] {
        for side in [-5.01, 5.01] {
            let wall_body = w.create_body(&BodyDesc::fixed(at(wall * side))).unwrap();
            let half = v(5.05, 5.05, 5.05) - wall * 5.04;
            w.attach_collider(wall_body, &ColliderDesc::new(ShapeRef::cuboid(half)))
                .unwrap();
        }
    }
    let mut of = ColliderDesc::new(shape.clone());
    (of.material, of.layer) = (material.unwrap(), layer);
    let bodies: Vec<_> = (0..60)
        .map(|_| {
            let body = free(within(&mut r, 4.0), way(&mut r) * speed, way(&mut r) * 10.0);
            let body = w.create_body(&body).unwrap();
            w.attach_collider(body, &of).unwrap();
            (body, energy(&w, body, inertia))
        })
        .collect();
    let mut most = 0.0f32;
    for _ in 0..300 {
        w.step(&jobs, DT);
        for (body, first) in &bodies {
            most = most.max(energy(&w, *body, inertia) / first);
        }
    }
    let now: f32 = bodies.iter().map(|b| energy(&w, b.0, inertia)).sum();
    (most, now / bodies.iter().map(|b| b.1).sum::<f32>())
}

/// What a box's turning weighs about each axis, for its mass.
fn of_box(half: Vec3) -> Vec3 {
    let [x, y, z] = [half.x, half.y, half.z].map(|h| h * h / 3.0);
    v(y + z, x + z, x + y)
}

#[test]
fn what_bounces_gains_nothing() {
    let cube = v(0.2, 0.2, 0.2);
    let plank = v(0.4, 0.05, 0.2);
    for (name, shape, inertia) in [
        (
            "ball",
            ShapeRef::sphere(0.15),
            Vec3::ONE * (0.4 * 0.15 * 0.15),
        ),
        ("cube", ShapeRef::cuboid(cube), of_box(cube)),
        ("plank", ShapeRef::cuboid(plank), of_box(plank)),
    ] {
        for bounce in [0.8, 0.95, 1.0] {
            for friction in [0.0, 0.3, 1.0] {
                for speed in [5.0, 20.0, 120.0] {
                    let (most, end) = thrown_about(&shape, inertia, bounce, friction, speed);
                    println!("{name}, {bounce}, rubs {friction}, {speed} m/s: {most:.4} at the most, {end:.4} at the end");
                    assert!(most < 1.01, "{name}, {bounce}, {friction}, {speed}: {most}");
                    // What bounces fully and rubs on nothing keeps what it had, but for a fast corner that turns into a wall.
                    if bounce == 1.0 && friction == 0.0 && (speed < 100.0 || name == "ball") {
                        assert!(end > 0.95, "{name}, {speed}: {end}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_chain_thrown_at_a_floor_gains_nothing() {
    let jobs = JobSystem::new(0);
    let inertia = {
        // A capsule's, near enough: a rod's with round ends.
        let (h, r) = (0.18f32, 0.06f32);
        let (rod, ends) = (2.0 * h, 4.0 / 3.0 * r);
        let all = rod + ends;
        let along = (rod * 0.5 + ends * 0.4) * r * r / all;
        let across =
            (rod * (h * h / 3.0 + r * r / 4.0) + ends * (0.4 * r * r + h * h + 0.75 * h * r)) / all;
        v(across, along, across)
    };
    for speed in [5.0, 15.0, 40.0, 90.0, 150.0] {
        let mut r = Rng::stream(5, StreamId(0));
        let (mut apart, mut gain, mut left) = (0.0f32, 0.0f32, Vec::new());
        for _ in 0..12 {
            let mut w = PhysicsWorld::new(floating()).unwrap();
            let floor = w
                .create_body(&BodyDesc::fixed(at(v(0.0, -0.5, 0.0))))
                .unwrap();
            w.attach_collider(
                floor,
                &ColliderDesc::new(ShapeRef::cuboid(v(200.0, 0.5, 200.0))),
            )
            .unwrap();
            let up = 6.0 + 3.0 * r.f32();
            let turn = Quat::from_axis_angle(way(&mut r), 3.0 * r.f32());
            let step = turn.rotate(Vec3::Y) * 0.5;
            let down = (v(0.0, -1.0, 0.0) + within(&mut r, 0.3)).normalize_or_zero() * speed;
            let links: Vec<_> = (0..8)
                .map(|i| {
                    let place = v(0.0, up, 0.0) + step * (i as f32 - 3.5);
                    let body = BodyDesc {
                        rotation: turn,
                        ..free(place, down, Vec3::ZERO)
                    };
                    let body = w.create_body(&body).unwrap();
                    w.attach_collider(body, &ColliderDesc::new(ShapeRef::capsule(0.18, 0.06)))
                        .unwrap();
                    body
                })
                .collect();
            let end = |up: f32| Transform {
                translation: v(0.0, up, 0.0),
                ..Transform::IDENTITY
            };
            for two in links.windows(2) {
                let mut joint = JointDesc::new(two[0], Some(two[1]), JointKind::Spherical);
                (joint.frame_a, joint.frame_b) = (end(0.25), end(-0.25));
                w.create_joint(&joint).unwrap();
            }
            let all = |w: &PhysicsWorld| links.iter().map(|b| energy(w, *b, inertia)).sum::<f32>();
            let first = all(&w);
            let mut last = first;
            for _ in 0..(600.0 / speed) as u32 + 60 {
                w.step(&jobs, DT);
                let now = all(&w);
                gain = gain.max((now - last) / first);
                last = now;
                for two in links.windows(2) {
                    let [a, b] = [(two[0], 0.25), (two[1], -0.25)].map(|(b, up)| {
                        let (place, turn) = w.body_pose(b).unwrap();
                        place.relative_to(WorldPos::ORIGIN) + turn.rotate(v(0.0, up, 0.0))
                    });
                    apart = apart.max((a - b).length());
                }
            }
            left.push(last / first);
        }
        left.sort_by(|a, b| b.total_cmp(a));
        let (second, left) = (left[1], left[0]);
        // At 5 m/s 2 of 200 starts have over 0.3 left, 0.35 at the most, so of 12 one may.
        let most = if speed == 5.0 { 0.5 } else { 0.3 };
        println!("chain, {speed} m/s: {apart:.3} m apart, gains {gain:.4} in a tick, {left:.3} left at the most");
        assert!(gain < 0.01, "{speed}: {gain}");
        assert!(left < most && second < 0.3, "{speed}: {left}, {second}");
        assert!(apart < 0.75, "{speed}: {apart}");
    }
}

/// 100 kg on a post's joint.
fn hung(w: &mut PhysicsWorld, down: Vec3, kind: JointKind) -> BodyHandle {
    let post = w.create_body(&BodyDesc::fixed(at(Vec3::ZERO))).unwrap();
    let half = v(0.2, 0.2, 0.2);
    let body = BodyDesc {
        mass: MassProps::Explicit {
            mass: 100.0,
            center_of_mass: Vec3::ZERO,
            inertia: of_box(half) * 100.0,
        },
        ..free(down, Vec3::ZERO, Vec3::ZERO)
    };
    let body = w.create_body(&body).unwrap();
    let of = ColliderDesc::new(ShapeRef::cuboid(half));
    w.attach_collider(body, &of).unwrap();
    let mut joint = JointDesc::new(post, Some(body), kind);
    joint.frame_b.translation = -down;
    w.create_joint(&joint).unwrap();
    body
}

/// The load on a joint is no brake to what drives it, nor to what turns about the line that it hangs along.
#[test]
fn a_load_brakes_no_motor_and_no_swivel() {
    let jobs = JobSystem::new(0);
    let pulled = || PhysicsWorldDesc {
        gravity: v(0.0, -9.81, 0.0),
        ..floating()
    };

    // An upright axle that the weight hangs beside, so that nothing but the motor turns it.
    let mut w = PhysicsWorld::new(pulled()).unwrap();
    let drive = AxisDrive {
        stiffness: 0.0,
        damping: 1e4,
        max_force: Some(30.0),
    };
    let hinge = JointKind::D6(Box::new(D6Desc {
        linear: [AxisMotion::Locked; 3],
        angular: [AxisMotion::Locked, AxisMotion::Free, AxisMotion::Locked],
        drive: Some(JointDrive {
            angular_velocity: v(0.0, 6.0, 0.0),
            angular: [drive; 3],
            ..JointDrive::default()
        }),
    }));
    let weight = hung(&mut w, v(1.0, -1.0, 0.0), hinge);
    for _ in 0..1500 {
        w.step(&jobs, DT);
    }
    let speed = w.body_velocity(weight).unwrap().1.y;
    println!("driven to {speed} rad/s of 6");
    assert!((speed - 6.0).abs() < 0.1, "{speed}");

    let mut w = PhysicsWorld::new(pulled()).unwrap();
    let weight = hung(&mut w, v(0.0, -1.0, 0.0), JointKind::Spherical);
    w.set_velocity(weight, Vec3::ZERO, v(0.0, 3.0, 0.0))
        .unwrap();
    for _ in 0..600 {
        w.step(&jobs, DT);
    }
    let speed = w.body_velocity(weight).unwrap().1.y;
    println!("a swivel at {speed} rad/s of 3 after 10 s");
    assert!(speed > 2.9, "{speed}");
}

/// A box that bounces fully, under a plate that comes down on it slowly and stops a little into it, stays where it is.
#[test]
fn a_bouncy_box_under_a_plate_goes_nowhere() {
    let jobs = JobSystem::new(0);
    let mut desc = PhysicsWorldDesc {
        gravity: v(0.0, -9.81, 0.0),
        ..floating()
    };
    let material = desc.materials.add(PhysicsMaterial {
        dynamic_friction: 0.3,
        restitution: 1.0,
        restitution_combine: CombineMode::Max,
        ..PhysicsMaterial::default()
    });
    let mut w = PhysicsWorld::new(desc).unwrap();
    let slab = |up| ColliderDesc::new(ShapeRef::cuboid(v(2.0, up, 2.0)));
    let floor = BodyDesc::fixed(at(v(0.0, -0.5, 0.0)));
    let floor = w.create_body(&floor).unwrap();
    w.attach_collider(floor, &slab(0.5)).unwrap();
    let half = v(0.2, 0.2, 0.2);
    let body = BodyDesc {
        mass: MassProps::Explicit {
            mass: 1.0,
            center_of_mass: Vec3::ZERO,
            inertia: of_box(half),
        },
        ..free(v(0.0, 0.2, 0.0), Vec3::ZERO, Vec3::ZERO)
    };
    let body = w.create_body(&body).unwrap();
    let of = ColliderDesc {
        material: material.unwrap(),
        ..ColliderDesc::new(ShapeRef::cuboid(half))
    };
    w.attach_collider(body, &of).unwrap();
    let mut up = 0.6;
    let plate = BodyDesc::kinematic(at(v(0.0, up, 0.0)));
    let plate = w.create_body(&plate).unwrap();
    w.attach_collider(plate, &slab(0.05)).unwrap();
    let mut fastest = 0.0f32;
    for _ in 0..300 {
        up = (up - 0.5 * DT as f32).max(0.44);
        w.set_kinematic_target(plate, at(v(0.0, up, 0.0)), Quat::IDENTITY)
            .unwrap();
        w.step(&jobs, DT);
        fastest = fastest.max(w.body_velocity(body).unwrap().0.length());
    }
    println!("under a plate, {fastest} m/s at the most");
    assert!(fastest < 1.0, "{fastest}");
}
