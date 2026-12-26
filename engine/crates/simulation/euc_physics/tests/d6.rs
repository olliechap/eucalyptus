//! PHYS-11b: joints whose six ways are each given by themselves, on both steps: springs, motors with a most that they push, ends that
//! give (on the in-house step), and drives that change.

use euc_ecs::{World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;

const DT: f64 = 1.0 / 60.0;
const G: f32 = 9.81;
const FREE: AxisMotion = AxisMotion::Free;
const LOCKED: AxisMotion = AxisMotion::Locked;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x.into(), y.into(), z.into()))
}

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn world(in_house: bool, gravity: f32) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: vec3(0.0, -gravity, 0.0),
        in_house_detection: in_house,
        in_house_step: in_house,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

/// A body of `mass` kilograms, as hard to turn about every axis, that nothing slows and nothing touches.
fn load(w: &mut PhysicsWorld, place: WorldPos, mass: f32, inertia: f32) -> BodyHandle {
    let body = BodyDesc {
        mass: MassProps::Explicit {
            mass,
            center_of_mass: Vec3::ZERO,
            inertia: Vec3::ONE * inertia,
        },
        angular_damping: 0.0,
        ..BodyDesc::dynamic(place)
    };
    let b = w.create_body(&body).unwrap();
    w.attach_collider(b, &ColliderDesc::new(ShapeRef::sphere(0.05)))
        .unwrap();
    b
}

fn spring(stiffness: f32, damping: f32, max_force: Option<f32>) -> AxisDrive {
    AxisDrive {
        stiffness,
        damping,
        max_force,
    }
}

fn six(linear: [AxisMotion; 3], angular: [AxisMotion; 3], drive: Option<JointDrive>) -> JointKind {
    JointKind::D6(Box::new(D6Desc {
        linear,
        angular,
        drive,
    }))
}

/// Up and down only, by `drive`.
fn slider(drive: AxisDrive, to: f32, speed: f32) -> JointKind {
    let drive = JointDrive {
        position: Vec3::Y * to,
        linear_velocity: Vec3::Y * speed,
        linear: [drive; 3],
        ..JointDrive::default()
    };
    six([LOCKED, FREE, LOCKED], [LOCKED; 3], Some(drive))
}

/// Holds `b` to the world where it is.
fn hang(w: &mut PhysicsWorld, b: BodyHandle, kind: JointKind) -> JointHandle {
    let (place, rotation) = w.body_pose(b).unwrap();
    let frame = Transform {
        translation: place.relative_to(WorldPos::ORIGIN),
        rotation,
        ..Transform::IDENTITY
    };
    // The world is the second body, so what is pushed goes the other way: put a fixed one first.
    let post = w.create_body(&BodyDesc::fixed(WorldPos::ORIGIN)).unwrap();
    w.create_joint(&JointDesc {
        frame_a: frame,
        ..JointDesc::new(post, Some(b), kind)
    })
    .unwrap()
}

fn place(w: &PhysicsWorld, b: BodyHandle) -> Vec3 {
    w.body_pose(b).unwrap().0.relative_to(WorldPos::ORIGIN)
}

fn spin(w: &PhysicsWorld, b: BodyHandle) -> Vec3 {
    w.body_velocity(b).unwrap().1
}

fn run(w: &mut PhysicsWorld, ticks: usize) {
    let jobs = JobSystem::new(0);
    (0..ticks).for_each(|_| w.step(&jobs, DT));
}

/// A weight on a spring sags as far as it should and swings as fast.
#[test]
fn a_weight_hangs_on_a_spring() {
    for in_house in [false, true] {
        let mut w = world(in_house, G);
        let still = load(&mut w, at(0.0, 0.0, 0.0), 10.0, 0.1);
        let swings = load(&mut w, at(2.0, 0.0, 0.0), 10.0, 0.1);
        // 2 kN/m under 10 kg: 49 mm, and a swing in 0.444 s.
        hang(&mut w, still, slider(spring(2000.0, 200.0, None), 0.0, 0.0));
        hang(&mut w, swings, slider(spring(2000.0, 1.0, None), 0.0, 0.0));
        let sag = 10.0 * G / 2000.0;
        let (mut low, mut turns, mut was) = (0.0f32, Vec::new(), 0.0);
        for tick in 0..120 {
            run(&mut w, 1);
            let y = place(&w, swings).y;
            low = low.min(y);
            if was > -sag && y <= -sag {
                turns.push(tick as f32 - (y + sag) / (y - was));
            }
            was = y;
        }
        let period = (turns[turns.len() - 1] - turns[0]) / (turns.len() - 1) as f32 * DT as f32;
        let should = std::f32::consts::TAU * (10.0f32 / 2000.0).sqrt();
        let hangs = place(&w, still);
        println!("{in_house}: {hangs:?}, low {low}, {period} s for {should}");
        assert!((hangs.y + sag).abs() < 1e-3 && hangs.x.abs() < 1e-4);
        assert!((period - should).abs() < 0.02 * should);
        assert!(low < -1.7 * sag && low > -2.02 * sag);
    }
}

/// A motor turns a hinge at its speed, round and round, and takes as long to get there as its most lets it.
#[test]
fn a_motor_turns_a_hinge() {
    for in_house in [false, true] {
        let mut w = world(in_house, 0.0);
        let wheel = load(&mut w, at(0.0, 0.0, 0.0), 10.0, 2.0);
        let motor = JointDrive {
            angular_velocity: Vec3::X * 20.0,
            angular: [spring(0.0, 1e4, Some(40.0)); 3],
            ..JointDrive::default()
        };
        let kind = six([LOCKED; 3], [FREE, LOCKED, LOCKED], Some(motor));
        hang(&mut w, wheel, kind);
        // 40 Nm on 2 kg m²: 20 rad/s² for a second.
        run(&mut w, 30);
        let half = spin(&w, wheel);
        run(&mut w, 60);
        let mut least = f32::INFINITY;
        for _ in 0..120 {
            run(&mut w, 1);
            least = least.min(spin(&w, wheel).x);
        }
        let end = spin(&w, wheel);
        println!("{in_house}: {half:?}, {end:?}, at the least {least}");
        assert!((half.x - 10.0).abs() < 0.1, "{half:?}");
        assert!((end - Vec3::X * 20.0).length() < 0.05 && least > 19.9);
        assert!(place(&w, wheel).length() < 1e-4);
    }
}

/// A body that may lean a little turns freely about its third axis, round and round, thrown or by a motor. The backend knows no turn
/// from another past half of one, and has the second case of three jam.
#[test]
fn a_swivel_turns_all_the_way_round() {
    let leans = AxisMotion::Limited {
        lo: -0.3,
        hi: 0.3,
        stiffness_hz: 0.0,
        damping: 0.0,
    };
    let motor = JointDrive {
        angular_velocity: Vec3::Y * 5.0,
        angular: [
            AxisDrive::default(),
            spring(0.0, 10.0, None),
            AxisDrive::default(),
        ],
        ..JointDrive::default()
    };
    for (ways, drive) in [
        ([leans, FREE, leans], None),
        ([leans, FREE, LOCKED], None),
        ([leans, FREE, leans], Some(motor)),
    ] {
        let mut w = world(true, 0.0);
        let b = load(&mut w, at(0.0, 0.0, 0.0), 10.0, 0.1);
        hang(&mut w, b, six([LOCKED; 3], ways, drive));
        let start = vec3(0.4, if drive.is_some() { 0.0 } else { 10.0 }, 0.0);
        w.set_velocity(b, Vec3::ZERO, start).unwrap();
        let (mut turned, mut lean) = (0.0, 0.0f32);
        for _ in 0..600 {
            run(&mut w, 1);
            turned += spin(&w, b).y * DT as f32;
            let up = w.body_pose(b).unwrap().1.rotate(Vec3::Y);
            lean = lean.max(up.cross(Vec3::Y).length());
        }
        let should = if drive.is_some() { 50.0 } else { 100.0 };
        println!("{ways:?}: turned {turned} of {should}, leant {lean}");
        assert!((turned - should).abs() < 0.05 * should, "{turned}");
        assert!(lean < 0.31, "{lean}");
    }
}

/// What a motor moves too slowly to keep awake sleeps, and the same drive again does not wake it. A body that may not sleep goes on.
#[test]
fn a_slow_motor_needs_a_body_that_does_not_sleep() {
    for in_house in [false, true] {
        let turned = [true, false].map(|can_sleep| {
            let mut w = world(in_house, 0.0);
            let body = BodyDesc {
                can_sleep,
                angular_damping: 0.0,
                ..BodyDesc::dynamic(at(0.0, 0.0, 0.0))
            };
            let b = w.create_body(&body).unwrap();
            w.attach_collider(b, &ColliderDesc::new(ShapeRef::sphere(0.1)))
                .unwrap();
            let slow = JointDrive {
                angular_velocity: Vec3::Y * 0.3,
                angular: [spring(0.0, 10.0, None); 3],
                ..JointDrive::default()
            };
            let joint = hang(
                &mut w,
                b,
                six([LOCKED; 3], [LOCKED, FREE, LOCKED], Some(slow)),
            );
            let mut turned = 0.0;
            for _ in 0..600 {
                w.set_joint_drive(joint, Some(&slow)).unwrap();
                run(&mut w, 1);
                turned += spin(&w, b).y * DT as f32;
            }
            turned
        });
        println!("{in_house}: {turned:?} rad");
        assert!(
            turned[0] < 1.0 && (turned[1] - 3.0).abs() < 0.05,
            "{turned:?}"
        );
    }
}

/// What a motor cannot carry comes down, only so much slower.
#[test]
fn a_weak_motor_gives_way() {
    for in_house in [false, true] {
        let mut w = world(in_house, G);
        let [strong, weak] = [0.0, 2.0].map(|x| load(&mut w, at(x, 0.0, 0.0), 10.0, 0.1));
        // 98.1 N of weight.
        hang(
            &mut w,
            strong,
            slider(spring(1e5, 1e3, Some(120.0)), 0.5, 0.0),
        );
        hang(&mut w, weak, slider(spring(1e5, 1e3, Some(60.0)), 0.5, 0.0));
        run(&mut w, 60);
        let fell = place(&w, weak).y;
        run(&mut w, 120);
        let up = place(&w, strong).y;
        println!("{in_house}: {fell} and {up}");
        // At 3.81 m/s² for a second.
        assert!((fell + 0.5 * 3.81).abs() < 0.03, "{fell}");
        assert!((up - 0.5).abs() < 2e-3, "{up}");
    }
}

/// What hangs from a motor that gives way stays on its joints, however light the arm between.
#[test]
fn a_spent_motor_keeps_its_joints() {
    for in_house in [false, true] {
        let mut w = world(in_house, G);
        let post = w.create_body(&BodyDesc::fixed(at(0.0, 0.0, 0.0))).unwrap();
        let motor = |to: f32| JointDrive {
            rotation: Quat::from_axis_angle(Vec3::Z, to),
            angular: [spring(5e3, 300.0, Some(12.0)); 3],
            ..JointDrive::default()
        };
        let hinge = |to| six([LOCKED; 3], [LOCKED, LOCKED, FREE], Some(motor(to)));
        let mut last = post;
        let mut joints = Vec::new();
        for i in 0..4 {
            let x = 0.5 * i as f32 + 0.25;
            let mass = if i == 3 { 20.0 } else { 0.5 };
            let link = load(&mut w, at(x, 0.0, 0.0), mass, 0.02 * mass);
            let half = |x: f32| Transform {
                translation: Vec3::X * x,
                ..Transform::IDENTITY
            };
            let desc = JointDesc {
                frame_a: half(if i == 0 { 0.0 } else { 0.25 }),
                frame_b: half(-0.25),
                ..JointDesc::new(last, Some(link), hinge(0.0))
            };
            joints.push((w.create_joint(&desc).unwrap(), last, link, desc));
            last = link;
        }
        let mut worst = 0.0f32;
        for tick in 0..600 {
            for (j, ..) in &joints {
                let to = if tick / 60 % 2 == 0 { 0.8 } else { -0.8 };
                w.set_joint_drive(*j, Some(&motor(to))).unwrap();
            }
            run(&mut w, 1);
            for (_, a, b, desc) in &joints {
                let end = |b: &BodyHandle, f: &Transform| {
                    let (place, turn) = w.body_pose(*b).unwrap();
                    place.relative_to(WorldPos::ORIGIN) + turn.rotate(f.translation)
                };
                let apart = end(a, &desc.frame_a) - end(b, &desc.frame_b);
                worst = worst.max(apart.length());
            }
        }
        println!("{in_house}: {} mm apart at the most", worst * 1e3);
        assert!(worst < 0.01 || !in_house, "{worst}");
    }
}

/// An end that gives sags as its frequency says and throws back what comes at it, less for its damping. The backend's does not give.
#[test]
fn an_end_gives_as_it_is_told() {
    let limited = |damping: f32| AxisMotion::Limited {
        lo: -0.2,
        hi: 0.2,
        stiffness_hz: 2.0,
        damping,
    };
    let omega = std::f32::consts::TAU * 2.0;
    for damping in [0.0, 0.3, 1.0] {
        let kind = six([LOCKED, limited(damping), LOCKED], [LOCKED; 3], None);
        let mut w = world(true, 0.0);
        // Twice as far when it is not to be slowed: at 1 m/s to 1/ω past the end.
        for (i, up) in [1.0, -1.0].into_iter().enumerate() {
            let b = load(&mut w, at(i as f32, 0.0, 0.0), 10.0, 0.1);
            hang(&mut w, b, kind.clone());
            w.set_velocity(b, Vec3::Y * up, Vec3::ZERO).unwrap();
            let mut far = 0.0f32;
            let mut back = 0.0f32;
            for _ in 0..45 {
                run(&mut w, 1);
                far = far.max(place(&w, b).y * up);
                back = back.min(w.body_velocity(b).unwrap().0.y * up);
            }
            // Of a damped swing from the middle: how far at the most, and how fast it is back.
            let (most, returns) = swing(omega, damping);
            println!(
                "{damping}: {} mm past of {}, back at {back} of {returns}",
                (far - 0.2) * 1e3,
                most * 1e3
            );
            assert!((far - 0.2 - most).abs() < 0.04 * most, "{far} {most}");
            assert!((back - returns).abs() < 0.06, "{back} {returns}");
        }
    }
    // Under its weight.
    for in_house in [false, true] {
        let mut w = world(in_house, G);
        let b = load(&mut w, at(0.0, 0.0, 0.0), 10.0, 0.1);
        hang(
            &mut w,
            b,
            six([LOCKED, limited(1.0), LOCKED], [LOCKED; 3], None),
        );
        run(&mut w, 300);
        let sag = -0.2 - place(&w, b).y;
        let should = if in_house { G / (omega * omega) } else { 0.0 };
        println!("{in_house}: sags {sag} of {should}");
        assert!((sag - should).abs() < 2e-3, "{in_house}: {sag}");
    }
}

/// About an axis too, with what lies out on an arm, about each axis for itself: against the world, and between two bodies that fold
/// up together.
#[test]
fn an_arm_counts_in_how_an_end_gives() {
    let ends = |damping: f32| AxisMotion::Limited {
        lo: -0.05,
        hi: 0.05,
        stiffness_hz: 2.0,
        damping,
    };
    let omega = std::f32::consts::TAU * 2.0;
    // From each body to the joint, which is at the origin, with the masses and inertias. Two alike that fold up together have no
    // arm to count, and a hinge need not be level with what hangs on it.
    let (x, y, corner) = (Vec3::X, Vec3::Y, vec3(-1.0, 0.0, -1.0));
    for (axis, [arm_a, arm_b], [a, b]) in [
        (2, [-x, Vec3::ZERO], [(10.0, 1.0), (0.0, 0.0)]),
        (0, [-x, Vec3::ZERO], [(10.0, 1.0), (0.0, 0.0)]),
        (2, [corner, Vec3::ZERO], [(10.0, 1.0), (0.0, 0.0)]),
        (2, [x * -0.5, x * 0.5], [(10.0, 1.0), (10.0, 1.0)]),
        (2, [x * -0.5, x * 0.5], [(10.0, 1.0), (40.0, 8.0)]),
        (2, [x, y], [(10.0, 0.1), (10.0, 0.1)]),
    ] {
        for damping in [0.0, 0.3] {
            let mut w = world(true, 0.0);
            let round = [Vec3::X, Vec3::Y, Vec3::Z][axis];
            let mut angular = [LOCKED; 3];
            angular[axis] = ends(damping);
            let ((kg_a, turn_a), (kg_b, turn_b)) = (a, b);
            let mut make = |arm: Vec3, kg: f32, inertia: f32| {
                load(&mut w, at(-arm.x, -arm.y, -arm.z), kg, inertia)
            };
            let a = make(arm_a, kg_a, turn_a);
            let b = (kg_b > 0.0).then(|| make(arm_b, kg_b, turn_b));
            let [frame_a, frame_b] = [arm_a, arm_b].map(|translation| Transform {
                translation,
                ..Transform::IDENTITY
            });
            w.create_joint(&JointDesc {
                frame_a,
                frame_b,
                ..JointDesc::new(a, b, six([LOCKED; 3], angular, None))
            })
            .unwrap();
            // At 1 rad/s apart, with no speed and no turn of the two together about their middle.
            match b {
                None => w.set_velocity(a, -round.cross(arm_a), round).unwrap(),
                Some(b) => {
                    let all = kg_a + kg_b;
                    let between = (arm_a - arm_b) * (kg_a * kg_b / all);
                    let of_a = turn_a + between.dot(arm_a);
                    let of_b = turn_b - between.dot(arm_b);
                    let [turn_a, turn_b] = [of_b, -of_a].map(|of| round * (of / (of_a + of_b)));
                    let apart = turn_a.cross(arm_a) - turn_b.cross(arm_b);
                    w.set_velocity(a, apart * (-kg_b / all), turn_a).unwrap();
                    w.set_velocity(b, apart * (kg_a / all), turn_b).unwrap();
                }
            }
            let angle = |w: &PhysicsWorld| {
                let of = |b| w.body_pose(b).unwrap().1;
                let turn = b.map_or(Quat::IDENTITY, of).inverse() * of(a);
                2.0 * vec3(turn.x, turn.y, turn.z).dot(round) * turn.w.signum()
            };
            let mut far = 0.0f32;
            for _ in 0..45 {
                run(&mut w, 1);
                far = far.max(angle(&w).abs());
            }
            let most = swing(omega, damping).0;
            println!(
                "{axis} {arm_a:?} {arm_b:?} {damping}: {} mrad past of {}",
                (far - 0.05) * 1e3,
                most * 1e3
            );
            assert!((far - 0.05 - most).abs() < 0.04 * most, "{far} {most}");
        }
    }
}

/// How far a body goes past an end that it meets at 1 m/s, and with what speed it goes back at the most, worked out in small steps.
fn swing(omega: f32, damping: f32) -> (f32, f32) {
    let (mut x, mut v, mut most, mut back) = (0.0f32, 1.0f32, 0.0f32, 0.0f32);
    let h = 1e-5;
    for _ in 0..60_000 {
        if x >= 0.0 {
            v -= h * (omega * omega * x + 2.0 * damping * omega * v);
        }
        x += v * h;
        most = most.max(x);
        back = back.min(v);
    }
    (most, back)
}

/// With every way free the drive alone brings a body to its place and turn, and keeps it there.
#[test]
fn a_drive_alone_holds_a_body() {
    for in_house in [false, true] {
        let mut w = world(in_house, 0.0);
        let b = load(&mut w, at(3.0, 1.0, -2.0), 10.0, 1.0);
        let target = Quat::from_axis_angle(vec3(0.6, 0.0, 0.8), 2.0);
        let drive = JointDrive {
            position: vec3(0.5, 1.0, -0.7),
            rotation: target,
            linear: [spring(1000.0, 200.0, None); 3],
            angular: [spring(100.0, 20.0, None); 3],
            ..JointDrive::default()
        };
        hang(&mut w, b, six([FREE; 3], [FREE; 3], Some(drive)));
        run(&mut w, 300);
        let off = place(&w, b) - vec3(3.5, 2.0, -2.7);
        let turn = target.inverse() * w.body_pose(b).unwrap().1;
        let askew = 2.0 * vec3(turn.x, turn.y, turn.z).length();
        println!("{in_house}: {} mm and {askew} rad off", off.length() * 1e3);
        // The backend turns about axes that are not those it measures by.
        assert!(off.length() < 1e-3 && askew < if in_house { 2e-3 } else { 0.01 });
    }
}

/// Shut and limited as a weld, a ball or a limb is, it is that joint, to the bit.
#[test]
fn it_is_the_joints_that_there_were() {
    let swing = |lo: f32, hi: f32| AxisMotion::Limited {
        lo,
        hi,
        stiffness_hz: 0.0,
        damping: 0.0,
    };
    let pairs = [
        (JointKind::Fixed, six([LOCKED; 3], [LOCKED; 3], None)),
        (JointKind::Spherical, six([LOCKED; 3], [FREE; 3], None)),
        (
            JointKind::SphericalLimited {
                twist: [-0.1, 0.2],
                swing_y: [-0.3, 0.1],
                swing_z: [-0.2, 0.4],
            },
            six(
                [LOCKED; 3],
                [swing(-0.1, 0.2), swing(-0.3, 0.1), swing(-0.2, 0.4)],
                None,
            ),
        ),
        (
            JointKind::Prismatic {
                axis: Vec3::X,
                limits: Some([-0.1, 0.3]),
            },
            six([swing(-0.1, 0.3), LOCKED, LOCKED], [LOCKED; 3], None),
        ),
        (
            JointKind::Revolute {
                axis: Vec3::X,
                limits: Some([-0.1, 0.3]),
            },
            six([LOCKED; 3], [swing(-0.1, 0.3), LOCKED, LOCKED], None),
        ),
    ];
    for in_house in [false, true] {
        for (old, new) in &pairs {
            let ends = [old, new].map(|kind| {
                let mut w = world(in_house, G);
                let a = load(&mut w, at(0.0, 0.0, 0.0), 10.0, 0.4);
                let b = load(&mut w, at(0.5, 0.3, 0.1), 3.0, 0.1);
                w.set_velocity(a, vec3(1.0, 5.0, 0.0), vec3(1.0, 2.0, 3.0))
                    .unwrap();
                w.create_joint(&JointDesc {
                    frame_a: Transform {
                        translation: vec3(0.5, 0.3, 0.1),
                        ..Transform::IDENTITY
                    },
                    ..JointDesc::new(a, Some(b), kind.clone())
                })
                .unwrap();
                run(&mut w, 90);
                w.state_hash()
            });
            assert_eq!(ends[0], ends[1], "{in_house} {old:?}");
        }
    }
}

/// A drive that changes wakes what sleeps, the same one does not, and only kinds that have one take one. In regions as well.
#[test]
fn a_new_drive_wakes_its_bodies() {
    for in_house in [false, true] {
        for has_regions in [false, true] {
            let near = PhysicsWorldDesc::default();
            let grid = near.grid_at(at(100.0, 0.0, 0.0)).unwrap();
            let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                deterministic: true,
                in_house_detection: in_house,
                in_house_step: in_house,
                regions: has_regions.then_some(grid),
                ..near
            })
            .unwrap();
            let b = load(&mut w, at(100.0, 0.0, 0.0), 10.0, 0.1);
            let to = |y: f32| JointDrive {
                position: Vec3::Y * y,
                linear: [spring(1e4, 1e3, None); 3],
                ..JointDrive::default()
            };
            let kind = six([LOCKED, FREE, LOCKED], [LOCKED; 3], Some(to(0.0)));
            let joint = hang(&mut w, b, kind);
            run(&mut w, 240);
            assert!(w.is_sleeping(b).unwrap());
            w.set_joint_drive(joint, Some(&to(0.0))).unwrap();
            assert!(w.is_sleeping(b).unwrap());
            w.set_joint_drive(joint, Some(&to(0.4))).unwrap();
            run(&mut w, 120);
            let y = place(&w, b).y;
            assert!((y - 0.39).abs() < 1e-3, "{in_house} {has_regions}: {y}");
            w.set_joint_drive(joint, None).unwrap();
            run(&mut w, 60);
            assert!(place(&w, b).y < -4.0);

            let other = load(&mut w, at(102.0, 0.0, 0.0), 10.0, 0.1);
            let weld = hang(&mut w, other, JointKind::Fixed);
            let refused = w.set_joint_drive(weld, Some(&to(1.0)));
            assert!(matches!(refused, Err(PhysicsError::InvalidJoint(_))));
            w.destroy_joint(joint).unwrap();
            let gone = w.set_joint_drive(joint, None);
            assert!(matches!(gone, Err(PhysicsError::StaleHandle(_))));
        }
    }
}

#[test]
fn what_makes_no_sense_is_refused() {
    let mut w = world(false, G);
    let b = load(&mut w, at(0.0, 0.0, 0.0), 10.0, 0.1);
    let limited = |lo, hi, stiffness_hz, damping| AxisMotion::Limited {
        lo,
        hi,
        stiffness_hz,
        damping,
    };
    let driven = |way: AxisDrive| slider(way, 0.0, 0.0);
    let turned = JointDrive {
        rotation: Quat {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 0.0,
        },
        ..JointDrive::default()
    };
    for kind in [
        six([limited(0.2, 0.1, 0.0, 0.0); 3], [FREE; 3], None),
        six([limited(0.0, f32::NAN, 0.0, 0.0); 3], [FREE; 3], None),
        six([limited(0.0, 0.1, -1.0, 0.0); 3], [FREE; 3], None),
        six([limited(0.0, 0.1, 1.0, f32::INFINITY); 3], [FREE; 3], None),
        driven(spring(-1.0, 0.0, None)),
        driven(spring(1.0, f32::NAN, None)),
        driven(spring(1.0, 1.0, Some(0.0))),
        slider(spring(1.0, 1.0, None), f32::NAN, 0.0),
        slider(spring(1.0, 1.0, None), 0.0, f32::INFINITY),
        six([FREE; 3], [FREE; 3], Some(turned)),
    ] {
        let made = w.create_joint(&JointDesc::new(b, None, kind.clone()));
        assert!(made.is_err(), "{kind:?}");
    }
    assert_eq!(w.stats().joints, 0);
}

/// Driven, limited and at its most, a machine goes on bit for bit after both kinds of restore, and on any number of workers.
#[test]
fn it_goes_on_bit_for_bit() {
    let make = || {
        let mut w = world(true, G);
        let mut all = Vec::new();
        for i in 0..12 {
            let x = i as f32 * 3.0;
            let [a, b] = [0.0, 0.6].map(|d| load(&mut w, at(x + d, 0.0, 0.0), 5.0, 0.2));
            let give = AxisMotion::Limited {
                lo: -0.1,
                hi: 0.05,
                stiffness_hz: 3.0,
                damping: 0.2,
            };
            let drive = JointDrive {
                angular_velocity: Vec3::Z * 9.0,
                linear: [spring(500.0, 5.0, Some(30.0)); 3],
                angular: [spring(0.0, 4.0, Some(3.0)); 3],
                ..JointDrive::default()
            };
            hang(
                &mut w,
                a,
                six([LOCKED, give, LOCKED], [LOCKED, LOCKED, FREE], Some(drive)),
            );
            w.create_joint(&JointDesc {
                frame_a: Transform {
                    translation: Vec3::X * 0.6,
                    ..Transform::IDENTITY
                },
                ..JointDesc::new(a, Some(b), six([give; 3], [give; 3], Some(drive)))
            })
            .unwrap();
            all.extend([a, b]);
        }
        (w, all)
    };
    let go = |w: &mut PhysicsWorld, workers: usize, ticks: usize| {
        let jobs = JobSystem::new(workers);
        (0..ticks).for_each(|_| w.step(&jobs, DT));
        w.state_hash()
    };
    let (mut w, _) = make();
    go(&mut w, 0, 40);
    let whole = w.snapshot();
    let bodies = w.snapshot_filtered(&PhysicsSnapshotFilter::all()).unwrap();
    let end = go(&mut w, 0, 60);
    w.restore(&whole).unwrap();
    assert_eq!(go(&mut w, 3, 60), end);
    let (mut other, _) = make();
    go(&mut other, 0, 40);
    go(&mut other, 0, 7);
    other.restore(&bodies).unwrap();
    assert_eq!(go(&mut other, 0, 60), end);
}

/// In a world of entities a drive is set by its `Joint`: it moves the body, and a joint that broke is not made again for it.
#[test]
fn an_entity_is_driven_by_its_joint() {
    for in_house in [false, true] {
        let mut ecs = World::new(WorldDesc::default());
        let desc = PhysicsWorldDesc {
            deterministic: true,
            in_house_detection: in_house,
            in_house_step: in_house,
            ..PhysicsWorldDesc::default()
        };
        PhysicsPlugin::new(desc).install(&mut ecs).unwrap();
        let [post, lift] = [0.0f32, 1.0].map(|x| {
            let e = ecs.spawn();
            ecs.insert(e, WorldTransform::at(at(x, 0.0, 0.0))).unwrap();
            let shape = Collider::new(ShapeRef::sphere(0.1));
            ecs.insert(e, shape).unwrap();
            e
        });
        ecs.insert(lift, RigidBody::dynamic()).unwrap();
        let to = |y: f32, break_force: Option<f32>| Joint {
            body_a: post,
            body_b: Some(lift),
            frame_a: Transform {
                translation: Vec3::X,
                ..Transform::IDENTITY
            },
            frame_b: Transform::IDENTITY,
            kind: slider(spring(5e3, 500.0, None), y, 0.0),
            break_force,
            break_torque: None,
        };
        let joint = ecs.spawn();
        let height = |ecs: &World| {
            let place = ecs.get::<WorldTransform>(lift).unwrap().position;
            place.relative_to(WorldPos::ORIGIN).y
        };
        ecs.insert(joint, to(0.0, None)).unwrap();
        (0..30).for_each(|_| ecs.run_schedule());
        ecs.insert(joint, to(0.5, None)).unwrap();
        (0..180).for_each(|_| ecs.run_schedule());
        let y = height(&ecs);
        assert!((y - 0.5).abs() < 0.02, "{in_house}: {y}");
        // One that makes no sense changes nothing.
        ecs.insert(joint, to(f32::NAN, None)).unwrap();
        (0..30).for_each(|_| ecs.run_schedule());
        assert!((height(&ecs) - y).abs() < 1e-3, "{in_house}");
        // Its weight is far more than this.
        ecs.insert(joint, to(0.5, Some(0.5))).unwrap();
        (0..30).for_each(|_| ecs.run_schedule());
        let y = height(&ecs);
        assert!(y < 0.4, "{in_house}: {y}");
        ecs.insert(joint, to(1.0, Some(0.5))).unwrap();
        (0..30).for_each(|_| ecs.run_schedule());
        assert!(height(&ecs) < y - 1.0, "{in_house}");
    }
}

/// A file says only what it means.
#[test]
fn it_is_read_from_a_file() {
    let short = "D6((
        linear: (Locked, Limited(lo: -0.1, hi: 0.2, stiffness_hz: 8.0, damping: 0.5), Free),
        angular: (Free, Limited(lo: -1.0, hi: 1.0), Locked),
        drive: Some((linear: ((), (stiffness: 9.0, max_force: Some(4.0)), ()))),
    ))";
    let kind: JointKind = euc_reflect::from_ron(short).unwrap();
    let JointKind::D6(d6) = &kind else {
        panic!("{kind:?}");
    };
    let drive = d6.drive.unwrap();
    assert_eq!(drive.linear[1], spring(9.0, 0.0, Some(4.0)));
    assert_eq!(drive.linear[0], AxisDrive::default());
    assert_eq!(drive.rotation, Quat::IDENTITY);
    let text = euc_reflect::to_ron(&kind).unwrap();
    assert_eq!(euc_reflect::from_ron::<JointKind>(&text).unwrap(), kind);
}
