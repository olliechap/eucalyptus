//! PHYS-11c: on the in-house step no body becomes faster than 400 m/s or turns faster than 1,000 rad/s, however it is pushed, and
//! what began faster is slowed without being turned aside or torn from what it hangs on.

#[path = "support/humanoid.rs"]
mod humanoid;

use euc_kernel::JobSystem;
use euc_math::{Quat, Transform, Vec3, WorldPos};
use euc_physics::*;
use humanoid::{humanoid, placed, wp};

const DT: f64 = 1.0 / 60.0;
const FASTEST: f32 = 400.0;
const WHIRL: f32 = 1000.0;

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn world(gravity: f32, regions: Option<f64>) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: vec3(0.0, -gravity, 0.0),
        regions: regions.map(|size| RegionGrid::new(WorldPos::ORIGIN, size).unwrap()),
        in_house_detection: true,
        in_house_step: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

/// A body that nothing slows.
fn thrown(
    w: &mut PhysicsWorld,
    at: WorldPos,
    shape: ShapeRef,
    linear: Vec3,
    angular: Vec3,
) -> BodyHandle {
    let b = w
        .create_body(&BodyDesc {
            linear_velocity: linear,
            angular_velocity: angular,
            linear_damping: 0.0,
            angular_damping: 0.0,
            ..BodyDesc::dynamic(at)
        })
        .unwrap();
    w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
    b
}

fn link() -> ShapeRef {
    ShapeRef::cuboid(vec3(0.1, 0.1, 0.3))
}

/// Links in a row along Z, each on a ball joint half way to the next.
fn chain(
    w: &mut PhysicsWorld,
    x: f64,
    y: f64,
    count: usize,
    speeds: impl Fn(usize) -> Vec3,
) -> Vec<BodyHandle> {
    let end = |z: f32| Transform {
        translation: vec3(0.0, 0.0, z),
        ..Transform::IDENTITY
    };
    let links: Vec<_> = (0..count)
        .map(|i| thrown(w, wp(x, y, i as f64), link(), speeds(i), Vec3::ZERO))
        .collect();
    for two in links.windows(2) {
        w.create_joint(&JointDesc {
            frame_a: end(0.5),
            frame_b: end(-0.5),
            ..JointDesc::new(two[0], Some(two[1]), JointKind::Spherical)
        })
        .unwrap();
    }
    links
}

/// How far the ends that each joint of a [`chain`] holds together are apart, at the most.
fn apart(w: &PhysicsWorld, links: &[BodyHandle]) -> f32 {
    let end = |b: BodyHandle, z: f32| {
        let (at, turn) = w.body_pose(b).unwrap();
        at.offset(turn.rotate(vec3(0.0, 0.0, z)))
    };
    links
        .windows(2)
        .map(|two| end(two[0], 0.5).relative_to(end(two[1], -0.5)).length())
        .fold(0.0, f32::max)
}

/// The most that a body goes and turns at, each as a share of its limit.
fn fastest(w: &PhysicsWorld, bodies: &[BodyHandle]) -> f32 {
    bodies
        .iter()
        .map(|b| {
            let (linear, angular) = w.body_velocity(*b).unwrap();
            assert!(linear.length().is_finite() && angular.length().is_finite());
            (linear.length() / FASTEST).max(angular.length() / WHIRL)
        })
        .fold(0.0, f32::max)
}

#[test]
fn nothing_goes_over_the_limit() {
    let jobs = JobSystem::new(0);
    for regions in [None, Some(256.0)] {
        // Gravity here is an engine that gives 600 m/s a tick, which nothing but the limit stops.
        for gravity in [0.0, 9.81, 36_000.0] {
            let mut w = world(gravity, regions);
            let floor = w.create_body(&BodyDesc::fixed(wp(0.0, -1.0, 0.0))).unwrap();
            let slab = ShapeRef::cuboid(vec3(120.0, 1.0, 120.0));
            w.attach_collider(floor, &ColliderDesc::new(slab)).unwrap();
            let mut bodies = Vec::new();
            let plank = ShapeRef::cuboid(vec3(0.6, 0.1, 0.3));
            for (i, shape) in [ShapeRef::sphere(0.3), plank.clone(), link()]
                .iter()
                .enumerate()
            {
                let x = 4.0 * i as f64;
                for (z, linear, angular) in [
                    (-20.0, vec3(900.0, 0.0, 10.0), vec3(3000.0, 20.0, 5.0)),
                    (-30.0, vec3(0.0, 380.0, 200.0), vec3(5.0, 990.0, 80.0)),
                    (-40.0, vec3(10.0, -1500.0, 0.0), vec3(0.0, 0.0, 1200.0)),
                ] {
                    let at = wp(x, 8.0, z);
                    bodies.push(thrown(&mut w, at, shape.clone(), linear, angular));
                }
            }
            // What stands, and what strikes it.
            let still = thrown(&mut w, wp(20.0, 1.0, 0.0), plank, Vec3::ZERO, Vec3::ZERO);
            let way = vec3(-800.0, -20.0, 0.0);
            let shot = thrown(&mut w, wp(24.0, 1.3, 0.1), link(), way, Vec3::ZERO);
            bodies.extend([still, shot]);
            // One pulled at one end, one of which a link alone begins too fast, and a man who is thrown at the ground.
            let pulled = chain(&mut w, -10.0, 6.0, 5, |_| Vec3::ZERO);
            let one = |i: usize| vec3(if i == 2 { 1200.0 } else { 0.0 }, 0.0, 0.0);
            bodies.extend(chain(&mut w, -20.0, 6.0, 5, one));
            let limbs = humanoid();
            let doll = placed(&limbs, 40.0, 3.0, 20.0, 0.3);
            let doll = w.spawn_ragdoll(&limbs, &doll, &[]).unwrap();
            for b in &doll.bodies {
                let way = vec3(500.0, -300.0, 0.0);
                w.set_velocity(*b, way, Vec3::X * 40.0).unwrap();
            }
            bodies.extend(&pulled);
            bodies.extend(&doll.bodies);
            let mut most = 0.0f32;
            for _ in 0..60 {
                let (at, _) = w.body_pose(pulled[0]).unwrap();
                let mass = w.mass(pulled[0]).unwrap();
                w.apply_impulse(pulled[0], Vec3::X * (mass * 100.0), at)
                    .unwrap();
                w.step(&jobs, DT);
                most = most.max(fastest(&w, &bodies));
            }
            println!("gravity {gravity}, regions {regions:?}: {most} of the limit");
            assert!(most <= 1.001, "gravity {gravity}, {regions:?}: {most}");
            assert!(most > 0.9, "none was near it: {most}");
        }
    }
}

#[test]
fn what_began_faster_goes_on_the_same_way() {
    let jobs = JobSystem::new(0);
    for regions in [None, Some(256.0)] {
        let mut w = world(0.0, regions);
        let way = vec3(2.0, 1.0, -2.0) * (1.0 / 3.0);
        let ball = ShapeRef::sphere(0.3);
        let ball = thrown(&mut w, wp(0.0, 0.0, 0.0), ball, way * 900.0, way * 3000.0);
        // Slower than it may be, and so left alone.
        let slow = vec3(0.0, 399.0, 0.0);
        let other = ShapeRef::sphere(0.3);
        let other = thrown(&mut w, wp(9.0, 0.0, 0.0), other, slow, slow * 2.5);
        for _ in 0..30 {
            w.step(&jobs, DT);
            let (linear, angular) = w.body_velocity(ball).unwrap();
            assert!((linear - way * FASTEST).length() < 0.4, "{linear:?}");
            assert!((angular - way * WHIRL).length() < 1.0, "{angular:?}");
            assert_eq!(w.body_velocity(other).unwrap().0, slow);
        }
        let gone = w.body_pose(ball).unwrap().0;
        let gone = gone.relative_to(WorldPos::ORIGIN);
        assert!((gone - way * (FASTEST * 0.5)).length() < 0.2, "{gone:?}");
    }
}

#[test]
fn a_chain_that_began_faster_stays_whole() {
    let jobs = JobSystem::new(0);
    // Along itself, across, and with one end faster than the other, so that it turns as it flies.
    let ways: [(Vec3, Vec3); 3] = [
        (Vec3::Z * 600.0, Vec3::ZERO),
        (vec3(360.0, 480.0, 0.0), Vec3::ZERO),
        (vec3(360.0, 480.0, 0.0), Vec3::X * 2.0),
    ];
    for (way, more) in ways {
        let mut w = world(0.0, None);
        let links = chain(&mut w, 0.0, 0.0, 5, |i| way + more * i as f32);
        let mut most = 0.0f32;
        for _ in 0..120 {
            w.step(&jobs, DT);
            most = most.max(apart(&w, &links));
            assert!(fastest(&w, &links) <= 1.001);
        }
        println!("{way:?}, {more:?}: joints {} mm apart", most * 1000.0);
        assert!(most < 0.002, "{way:?}, {more:?}: {most} m apart");
        let mean = links
            .iter()
            .fold(Vec3::ZERO, |v, b| v + w.body_velocity(*b).unwrap().0)
            * 0.2;
        assert!((mean.length() - FASTEST).abs() < 4.0, "{mean:?}");
        let aside = mean.normalize_or_zero().cross(way.normalize_or_zero());
        assert!(aside.length() < 0.01, "{mean:?}");
    }
}

/// What the game moves goes as fast as it is told.
#[test]
fn a_kinematic_body_has_no_limit() {
    let jobs = JobSystem::new(0);
    let mut w = world(9.81, None);
    let lift = w
        .create_body(&BodyDesc::kinematic(wp(0.0, 0.0, 0.0)))
        .unwrap();
    w.attach_collider(lift, &ColliderDesc::new(link())).unwrap();
    for i in 1..=5 {
        let at = wp(10.0 * f64::from(i), 0.0, 0.0);
        w.set_kinematic_target(lift, at, Quat::IDENTITY).unwrap();
        w.step(&jobs, DT);
        assert_eq!(w.body_pose(lift).unwrap().0, at);
    }
}

/// A wheel that a motor or the ground would turn faster than it may stays on its axle, and the car goes on.
#[test]
fn a_wheel_at_the_limit_stays_on() {
    let jobs = JobSystem::new(0);
    let about = |axle: AxisMotion| [AxisMotion::Locked, AxisMotion::Locked, axle];
    // On the ground with wheels of 2 cm, and in the air with wheels of 30; `None` for no motor.
    for (radius, height, speed, motor) in [
        (0.02f32, 0.0f32, 30.0f32, None),
        (0.02, 0.0, 0.0, Some((3000.0f32, 0.02f32))),
        (0.3, 50.0, 0.0, Some((1050.0, 5e4))),
        (0.3, 50.0, 0.0, Some((1e4, 5e4))),
        (0.3, 50.0, 0.0, Some((1e5, 1e9))),
    ] {
        let mut w = world(if height > 0.0 { 0.0 } else { 9.81 }, None);
        let floor = w.create_body(&BodyDesc::fixed(wp(0.0, -1.0, 0.0))).unwrap();
        let slab = ShapeRef::cuboid(vec3(400.0, 1.0, 400.0));
        w.attach_collider(floor, &ColliderDesc::new(slab)).unwrap();
        let place = |v: Vec3| wp(v.x.into(), (height + v.y).into(), v.z.into());
        let (way, half) = (Vec3::X * speed, vec3(5.0, 0.5, 2.0) * radius);
        let at = place(Vec3::Y * (1.5 * radius));
        let car = thrown(&mut w, at, ShapeRef::cuboid(half), way, Vec3::ZERO);
        let mut wheels = Vec::new();
        for (x, z) in [(4.0, 3.0), (4.0, -3.0), (-4.0, 3.0), (-4.0, -3.0)] {
            let axle = vec3(x, -0.5, z) * radius;
            let at = place(axle + Vec3::Y * (1.5 * radius));
            let wheel = ShapeRef::sphere(radius);
            let wheel = thrown(&mut w, at, wheel, way, Vec3::Z * (-speed / radius));
            let drive = motor.map(|(turn, most)| JointDrive {
                angular_velocity: Vec3::Z * -turn,
                angular: [AxisDrive {
                    stiffness: 0.0,
                    damping: most * 50.0,
                    max_force: Some(most),
                }; 3],
                ..JointDrive::default()
            });
            let kind = JointKind::D6(Box::new(D6Desc {
                linear: [AxisMotion::Locked; 3],
                angular: about(AxisMotion::Free),
                drive,
            }));
            w.create_joint(&JointDesc {
                frame_a: Transform {
                    translation: axle,
                    ..Transform::IDENTITY
                },
                ..JointDesc::new(car, Some(wheel), kind)
            })
            .unwrap();
            wheels.push((wheel, axle));
        }
        let (mut off, mut most) = (0.0f32, 0.0f32);
        for _ in 0..600 {
            w.step(&jobs, DT);
            let (at, turn) = w.body_pose(car).unwrap();
            for (wheel, axle) in &wheels {
                let axle = at.offset(turn.rotate(*axle));
                off = off.max(w.body_pose(*wheel).unwrap().0.relative_to(axle).length());
                most = most.max(fastest(&w, &[*wheel]));
            }
        }
        let goes = w.body_velocity(car).unwrap().0.length();
        println!(
            "{radius} m, {motor:?}: {} mm off, {most} of the limit, {goes} m/s",
            off * 1e3
        );
        assert!(most > 0.95 && most <= 1.001, "{most} of the limit");
        assert!(off < 0.02 * radius, "{off} m off its axle");
        assert!(height > 0.0 || goes > 19.0, "{goes} m/s");
    }
}

/// A weight that goes round on a rope keeps its speed, and one on a slider keeps the turning of the two, though neither
/// body turns.
#[test]
fn what_moves_along_a_joint_is_seen_in_every_substep() {
    let jobs = JobSystem::new(0);
    for (rope, speed) in [(0.3f32, 3.0f32), (1.0, 5.0), (1.0, 20.0), (3.0, 10.0)] {
        let mut w = world(0.0, None);
        let post = w.create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0))).unwrap();
        let at = wp(0.0, -f64::from(rope), 0.0);
        let shape = ShapeRef::cuboid(Vec3::ONE * 0.05);
        let weight = thrown(&mut w, at, shape, Vec3::X * speed, Vec3::ZERO);
        let kind = JointKind::Distance { max: rope };
        w.create_joint(&JointDesc::new(post, Some(weight), kind))
            .unwrap();
        let mut far = 0.0f32;
        for _ in 0..300 {
            w.step(&jobs, DT);
            let at = w.body_pose(weight).unwrap().0;
            far = far.max(at.relative_to(wp(0.0, 0.0, 0.0)).length() - rope);
        }
        let kept = w.body_velocity(weight).unwrap().0.length() / speed;
        println!(
            "{rope} m at {speed} m/s: {} mm over, {kept} of its speed",
            far * 1e3
        );
        assert!(kept > 0.98 && kept < 1.001, "{kept} of its speed");
        let turn = speed / rope * DT as f32 / 6.0;
        assert!(far < rope * turn * turn * 2.5, "{far} m over");
    }
    let mut w = world(0.0, None);
    let shape = |half: f32| ShapeRef::cuboid(Vec3::ONE * half);
    let (still, spin) = (wp(0.0, 0.0, 0.0), Vec3::Z * 0.5);
    let carrier = thrown(&mut w, still, shape(0.5), Vec3::ZERO, spin);
    let above = wp(0.0, 2.0, 0.0);
    let slides = thrown(&mut w, above, shape(0.3), Vec3::X * 20.0, Vec3::ZERO);
    w.create_joint(&JointDesc {
        frame_a: Transform {
            translation: Vec3::Y * 2.0,
            ..Transform::IDENTITY
        },
        ..JointDesc::new(
            carrier,
            Some(slides),
            JointKind::Prismatic {
                axis: Vec3::X,
                limits: None,
            },
        )
    })
    .unwrap();
    let turning = |w: &PhysicsWorld| {
        [(carrier, 0.5f32), (slides, 0.3)]
            .map(|(b, half)| {
                let mass = w.mass(b).unwrap();
                let at = w.body_pose(b).unwrap().0.relative_to(still);
                let (linear, angular) = w.body_velocity(b).unwrap();
                (at.cross(linear) * mass + angular * (mass * half * half * 2.0 / 3.0)).z
            })
            .iter()
            .sum::<f32>()
    };
    let was = turning(&w);
    (0..60).for_each(|_| w.step(&jobs, DT));
    let off = turning(&w) / was - 1.0;
    println!("the slider's turning is off by {off}");
    assert!(off.abs() < 1e-4, "{off}");
}
