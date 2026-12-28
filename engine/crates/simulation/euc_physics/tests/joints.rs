//! PHYS-10c: joints of every kind on the backend's step and on the in-house one, and what only the in-house step holds.

#[path = "support/humanoid.rs"]
mod humanoid;

use euc_ecs::Entity;
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Rng, StreamId, Transform, Vec3, WorldPos};
use euc_physics::*;
use humanoid::{humanoid, placed};

const DT: f64 = 1.0 / 60.0;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x.into(), y.into(), z.into()))
}

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn world(in_house: bool) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: in_house,
        in_house_step: in_house,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

/// A box of `mass` kilograms.
fn cube(w: &mut PhysicsWorld, place: WorldPos, half: Vec3, mass: f32) -> BodyHandle {
    let squares = vec3(
        half.y * half.y + half.z * half.z,
        half.z * half.z + half.x * half.x,
        half.x * half.x + half.y * half.y,
    );
    let body = BodyDesc {
        mass: MassProps::Explicit {
            mass,
            center_of_mass: Vec3::ZERO,
            inertia: squares * (mass / 3.0),
        },
        ..BodyDesc::dynamic(place)
    };
    let b = w.create_body(&body).unwrap();
    w.attach_collider(b, &ColliderDesc::new(ShapeRef::cuboid(half)))
        .unwrap();
    b
}

fn floor(w: &mut PhysicsWorld) {
    let b = w.create_body(&BodyDesc::fixed(at(0.0, -0.5, 0.0))).unwrap();
    let slab = ShapeRef::cuboid(vec3(50.0, 0.5, 50.0));
    w.attach_collider(b, &ColliderDesc::new(slab)).unwrap();
}

fn place(w: &PhysicsWorld, b: BodyHandle) -> Vec3 {
    w.body_pose(b).unwrap().0.relative_to(WorldPos::ORIGIN)
}

fn run(w: &mut PhysicsWorld, jobs: &JobSystem, ticks: usize) {
    (0..ticks).for_each(|_| w.step(jobs, DT));
}

fn moved(translation: Vec3) -> Transform {
    Transform {
        translation,
        ..Transform::IDENTITY
    }
}

/// A joint of two bodies at `middle`, as they are now and with neither turned.
fn joint(
    w: &PhysicsWorld,
    a: BodyHandle,
    b: BodyHandle,
    middle: Vec3,
    kind: JointKind,
) -> JointDesc {
    JointDesc {
        frame_a: moved(middle - place(w, a)),
        frame_b: moved(middle - place(w, b)),
        ..JointDesc::new(a, Some(b), kind)
    }
}

/// An arm of each kind of joint, held out level from a heavy block and let go: where it ends up.
#[test]
fn every_kind_holds_what_it_should() {
    let jobs = JobSystem::new(0);
    let kinds = [
        // Stays.
        (JointKind::Fixed, vec3(1.0, 0.0, 0.0)),
        // Hangs.
        (JointKind::Spherical, vec3(0.5, -0.5, 0.0)),
        (
            JointKind::Revolute {
                axis: Vec3::Z,
                limits: None,
            },
            vec3(0.5, -0.5, 0.0),
        ),
        // About the other way it cannot.
        (
            JointKind::Revolute {
                axis: Vec3::Y,
                limits: None,
            },
            vec3(1.0, 0.0, 0.0),
        ),
        // A right angle's third.
        (
            JointKind::Revolute {
                axis: Vec3::Z,
                limits: Some([-std::f32::consts::FRAC_PI_6, 0.0]),
            },
            vec3(0.5 + 0.433_012_7, -0.25, 0.0),
        ),
        (
            JointKind::Prismatic {
                axis: Vec3::Y,
                limits: Some([-0.3, 0.3]),
            },
            vec3(1.0, -0.3, 0.0),
        ),
        (
            JointKind::SphericalLimited {
                twist: [-0.1, 0.1],
                swing_y: [-0.1, 0.1],
                swing_z: [-std::f32::consts::FRAC_PI_6, 0.0],
            },
            vec3(0.5 + 0.433_012_7, -0.25, 0.0),
        ),
    ];
    for in_house in [false, true] {
        for (kind, ends) in &kinds {
            let mut w = world(in_house);
            let block = w.create_body(&BodyDesc::fixed(at(0.0, 5.0, 0.0))).unwrap();
            let arm = BodyDesc {
                // To come to rest.
                angular_damping: 5.0,
                ..BodyDesc::dynamic(at(1.0, 5.0, 0.0))
            };
            let arm = w.create_body(&arm).unwrap();
            let shape = ShapeRef::cuboid(vec3(0.4, 0.05, 0.05));
            w.attach_collider(arm, &ColliderDesc::new(shape)).unwrap();
            let desc = joint(&w, block, arm, vec3(0.5, 5.0, 0.0), kind.clone());
            w.create_joint(&desc).unwrap();
            run(&mut w, &jobs, 600);
            let off = place(&w, arm) - vec3(0.0, 5.0, 0.0) - *ends;
            println!("{in_house} {kind:?}: {} mm off", off.length() * 1e3);
            assert!(off.length() < 0.01, "{in_house} {kind:?}: {off:?}");
        }
    }
}

/// The frames of a hinge and of a slider say which way its axis lies and where 0 is, on both steps, with the arm turned in its body too.
#[test]
fn hinges_and_sliders_lie_as_their_frames_do() {
    let jobs = JobSystem::new(0);
    let third = std::f32::consts::FRAC_PI_6;
    let hinge = |axis, limits| JointKind::Revolute {
        axis,
        limits: Some(limits),
    };
    let slider = JointKind::Prismatic {
        axis: Vec3::X,
        limits: Some([-0.3, 0.1]),
    };
    let quarter = |about| Quat::from_axis_angle(about, std::f32::consts::FRAC_PI_2);
    let hangs = vec3(0.5 + 0.433_012_7, -0.25, 0.0);
    let cases = [
        // With 0 where the arm is level, however its body lies.
        (Quat::IDENTITY, hinge(Vec3::Z, [-third, 0.0]), hangs),
        // About X, which lies back along Z.
        (quarter(Vec3::Y), hinge(Vec3::X, [0.0, third]), hangs),
        // Along X, which points up.
        (quarter(Vec3::Z), slider, vec3(1.0, -0.3, 0.0)),
    ];
    for (in_house, tilt) in [(false, 0.0), (true, 0.0), (false, 0.7), (true, 0.7)] {
        for (lie, kind, ends) in &cases {
            let mut w = world(in_house);
            let block = w.create_body(&BodyDesc::fixed(at(0.0, 5.0, 0.0))).unwrap();
            let turn = Quat::from_axis_angle(vec3(0.6, 0.0, 0.8), tilt);
            let arm = BodyDesc {
                rotation: turn,
                angular_damping: 5.0,
                ..BodyDesc::dynamic(at(1.0, 5.0, 0.0))
            };
            let arm = w.create_body(&arm).unwrap();
            let shape = ShapeRef::cuboid(vec3(0.1, 0.1, 0.1));
            w.attach_collider(arm, &ColliderDesc::new(shape)).unwrap();
            let back = turn.inverse();
            let desc = JointDesc {
                frame_a: Transform {
                    rotation: *lie,
                    ..moved(vec3(0.5, 0.0, 0.0))
                },
                frame_b: Transform {
                    rotation: back * *lie,
                    ..moved(back.rotate(vec3(-0.5, 0.0, 0.0)))
                },
                ..JointDesc::new(block, Some(arm), kind.clone())
            };
            w.create_joint(&desc).unwrap();
            run(&mut w, &jobs, 600);
            let off = place(&w, arm) - vec3(0.0, 5.0, 0.0) - *ends;
            assert!(off.length() < 0.01, "{in_house} {tilt} {kind:?}: {off:?}");
        }
    }
}

/// A joint breaks at the force or torque that it was given, to 5%, on both steps and with any number of substeps.
#[test]
fn joints_break_at_their_strength() {
    let jobs = JobSystem::new(0);
    // 10 kg half a metre out: 98.1 N and 49 Nm. On a rope and on a hinge at its limit as well.
    let hinge = JointKind::Revolute {
        axis: Vec3::Z,
        limits: Some([0.0, 0.0]),
    };
    let rope = JointKind::Distance { max: 0.5 };
    for (kind, force, torque, breaks) in [
        (JointKind::Fixed, Some(103.0), None, false),
        (JointKind::Fixed, Some(93.0), None, true),
        (JointKind::Fixed, None, Some(51.5), false),
        (JointKind::Fixed, None, Some(46.6), true),
        (hinge.clone(), Some(103.0), None, false),
        (hinge.clone(), Some(93.0), None, true),
        (hinge.clone(), None, Some(51.5), false),
        (hinge, None, Some(46.6), true),
        (rope.clone(), Some(103.0), None, false),
        (rope, Some(93.0), None, true),
    ] {
        for (in_house, substeps) in [(true, 4), (false, 1), (false, 2), (false, 4), (false, 8)] {
            let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                deterministic: true,
                in_house_detection: in_house,
                in_house_step: in_house,
                substeps,
                ..PhysicsWorldDesc::default()
            })
            .unwrap();
            // From the start the joint bears what it will, without a swing or a jerk.
            let is_rope = matches!(kind, JointKind::Distance { .. });
            let (from, arm) = if is_rope {
                (at(0.0, 4.5, 0.0), Vec3::ZERO)
            } else {
                (at(0.5, 5.0, 0.0), vec3(-0.5, 0.0, 0.0))
            };
            let weight = cube(&mut w, from, vec3(0.1, 0.1, 0.1), 10.0);
            let entity = Entity::from_bits(1 << 32 | 7).unwrap();
            let held = w
                .create_joint(&JointDesc {
                    frame_a: moved(arm),
                    frame_b: moved(vec3(0.0, 5.0, 0.0)),
                    break_force: force,
                    break_torque: torque,
                    entity: Some(entity),
                    ..JointDesc::new(weight, None, kind.clone())
                })
                .unwrap();
            let mut told = 0;
            for _ in 0..60 {
                w.step(&jobs, DT);
                let broken = CollisionEvent::JointBroken { joint: entity };
                told += w.events().iter().filter(|e| **e == broken).count();
            }
            let case = format!("{kind:?} {force:?} {torque:?} {in_house} {substeps}");
            assert_eq!(w.contains_joint(held), !breaks, "{case}");
            assert_eq!(told, usize::from(breaks), "{case}");
            assert_eq!(place(&w, weight).y < 4.0, breaks, "{case}");
        }
    }
}

/// A lamp that sleeps on a joint ten times as strong as it is heavy stays, however short a tick is.
#[test]
fn what_sleeps_does_not_break() {
    let jobs = JobSystem::new(0);
    let ticks = [0.01, 1e-3, 1e-4, 1e-6];
    for (tick, in_house) in ticks.into_iter().flat_map(|t| [(t, true), (t, false)]) {
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: false,
            in_house_detection: in_house,
            in_house_step: in_house,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let lamp = cube(&mut w, at(0.0, -1.0, 0.0), vec3(0.1, 0.1, 0.1), 5.0);
        let held = w
            .create_joint(&JointDesc {
                frame_a: moved(Vec3::Y),
                break_force: Some(490.0),
                break_torque: Some(50.0),
                ..JointDesc::new(lamp, None, JointKind::Fixed)
            })
            .unwrap();
        run(&mut w, &jobs, 300);
        assert_eq!(w.is_sleeping(lamp), Some(true));
        (0..5).for_each(|_| w.step(&jobs, tick));
        assert!(w.contains_joint(held), "{tick} {in_house}");
    }
}

/// A post at the origin's height `up`, and a weight of 5 kg that `kind` holds to it at the end of a level arm.
fn arm(w: &mut PhysicsWorld, up: f32, length: f32, kind: JointKind) -> BodyHandle {
    let post = w.create_body(&BodyDesc::fixed(at(0.0, up, 0.0))).unwrap();
    let weight = cube(w, at(length, up, 0.0), vec3(0.05, 0.05, 0.05), 5.0);
    w.create_joint(&JointDesc {
        frame_b: moved(vec3(-length, 0.0, 0.0)),
        ..JointDesc::new(post, Some(weight), kind)
    })
    .unwrap();
    weight
}

/// A small weight at the end of a long light arm stops at its limits.
#[test]
fn a_limit_holds_a_weight_on_a_long_arm() {
    let jobs = JobSystem::new(0);
    let limits = [-0.3, 0.3];
    let axis = Vec3::Z;
    for length in [0.2f32, 0.5, 1.0, 3.0, 10.0] {
        for kind in [
            JointKind::Revolute {
                axis,
                limits: Some(limits),
            },
            JointKind::SphericalLimited {
                twist: limits,
                swing_y: limits,
                swing_z: limits,
            },
        ] {
            let mut w = world(true);
            let weight = arm(&mut w, 20.0, length, kind);
            let mut low = 0.0f32;
            for _ in 0..300 {
                w.step(&jobs, DT);
                low = low.max((20.0 - place(&w, weight).y) / length);
            }
            println!("{length} m: down to {:.3} rad", low.min(1.0).asin());
            assert!(low < 0.33f32.sin(), "{length} m: {low}");
        }
    }
}

/// What a joint carries brakes how it turns, but not what goes round it: a weight whirled round a post goes on, and one let
/// go level comes well up at the other side.
#[test]
fn a_brake_is_for_loads_that_hang() {
    let jobs = JobSystem::new(0);
    let hinge = JointKind::Revolute {
        axis: Vec3::Z,
        limits: None,
    };
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        in_house_detection: true,
        in_house_step: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let weight = arm(&mut w, 0.0, 1.0, hinge.clone());
    w.set_velocity(weight, vec3(0.0, 10.0, 0.0), vec3(0.0, 0.0, 10.0))
        .unwrap();
    run(&mut w, &jobs, 240);
    let speed = w.body_velocity(weight).unwrap().0.length();
    println!("whirled at 10 m/s, {speed} after 4 s");
    // What the body loses by itself, as every body does.
    let kept = 10.0 * (-4.0 * BodyDesc::dynamic(WorldPos::ORIGIN).angular_damping).exp();
    assert!(speed > 0.97 * kept.min(10.0), "{speed} of {kept}");

    let mut w = world(true);
    let weight = arm(&mut w, 0.0, 1.0, hinge);
    let mut high = f32::MIN;
    for tick in 0..240 {
        w.step(&jobs, DT);
        if tick >= 120 {
            high = high.max(place(&w, weight).y);
        }
    }
    println!("let go level, up to {high} m");
    assert!(high > -0.3, "{high}");
}

/// Two boxes put into each other stay so where their joint says that they do not touch, and part where it does not.
#[test]
fn joined_bodies_touch_when_told_to() {
    let jobs = JobSystem::new(0);
    for in_house in [false, true] {
        for contacts_enabled in [false, true] {
            let mut w = world(in_house);
            floor(&mut w);
            let half = vec3(0.25, 0.25, 0.25);
            let a = cube(&mut w, at(0.0, 0.25, 0.0), half, 10.0);
            let b = cube(&mut w, at(0.3, 0.25, 0.0), half, 10.0);
            w.create_joint(&JointDesc {
                contacts_enabled,
                ..joint(&w, a, b, Vec3::ZERO, JointKind::Distance { max: 3.0 })
            })
            .unwrap();
            run(&mut w, &jobs, 60);
            let apart = place(&w, b).x - place(&w, a).x;
            println!("{in_house} {contacts_enabled}: {apart}");
            let is_apart = apart > 0.45;
            assert_eq!(is_apart, contacts_enabled, "{in_house}: {apart}");
            assert!(is_apart || (apart - 0.3).abs() < 1e-3);
        }
    }
}

/// Bodies wake when they are joined, when their joint goes, and with what they are joined to. They sleep again.
#[test]
fn joined_bodies_wake_and_sleep_together() {
    let jobs = JobSystem::new(0);
    let mut w = world(true);
    floor(&mut w);
    let half = vec3(0.25, 0.25, 0.25);
    let boxes = [0.0, 2.0, 4.0].map(|x| cube(&mut w, at(x, 0.25, 0.0), half, 10.0));
    let asleep = |w: &PhysicsWorld| boxes.map(|b| w.is_sleeping(b) == Some(true));
    run(&mut w, &jobs, 120);
    assert_eq!(asleep(&w), [true; 3]);
    let desc = joint(
        &w,
        boxes[0],
        boxes[1],
        vec3(1.0, 0.25, 0.0),
        JointKind::Fixed,
    );
    let held = w.create_joint(&desc).unwrap();
    run(&mut w, &jobs, 1);
    assert_eq!(asleep(&w), [false, false, true]);
    run(&mut w, &jobs, 120);
    assert_eq!(asleep(&w), [true; 3]);
    // One pushed takes the other along.
    w.wake_up(boxes[1]).unwrap();
    run(&mut w, &jobs, 1);
    assert_eq!(asleep(&w), [false, false, true]);
    run(&mut w, &jobs, 120);
    assert_eq!(asleep(&w), [true; 3]);
    // One put elsewhere pulls at the other.
    let (up, turn) = w.body_pose(boxes[0]).unwrap();
    w.teleport_body(boxes[0], up.offset(Vec3::Y * 0.2), turn)
        .unwrap();
    run(&mut w, &jobs, 2);
    assert!(!asleep(&w)[1]);
    run(&mut w, &jobs, 240);
    assert_eq!(asleep(&w), [true; 3]);
    w.destroy_joint(held).unwrap();
    run(&mut w, &jobs, 1);
    assert_eq!(asleep(&w), [false, false, true]);
}

/// A crate on a rope goes up with the lift that it hangs from, and is never put to sleep on the way.
#[test]
fn a_lift_takes_what_hangs_from_it() {
    let jobs = JobSystem::new(0);
    for in_house in [false, true] {
        let mut w = world(in_house);
        let lift = w
            .create_body(&BodyDesc::kinematic(at(0.0, 5.0, 0.0)))
            .unwrap();
        let hung = cube(&mut w, at(0.0, 4.0, 0.0), vec3(0.2, 0.2, 0.2), 10.0);
        w.create_joint(&JointDesc::new(
            lift,
            Some(hung),
            JointKind::Distance { max: 1.0 },
        ))
        .unwrap();
        run(&mut w, &jobs, 120);
        for t in 1..=300 {
            let to = at(0.0, 5.0 + t as f32 * 0.005, 0.0);
            w.set_kinematic_target(lift, to, Quat::IDENTITY).unwrap();
            w.step(&jobs, DT);
        }
        let y = place(&w, hung).y;
        println!("{in_house}: {y}");
        assert!((y - 5.5).abs() < 0.01, "{in_house}: {y}");
        assert_eq!(w.is_sleeping(hung), Some(false));
    }
}

/// A ball of 100 times a link's mass on a chain of 20 stretches it by less than 1% as it swings.
#[test]
fn a_chain_carries_a_heavy_load() {
    const LINK: f32 = 0.2;
    let jobs = JobSystem::new(0);
    let mut w = world(true);
    let mut last = w.create_body(&BodyDesc::fixed(at(0.0, 9.0, 0.0))).unwrap();
    let mut joints = Vec::new();
    for i in 0..21 {
        let from = vec3(LINK * i as f32, 9.0, 0.0);
        let (half, mass) = match i {
            20 => (vec3(0.2, 0.2, 0.2), 100.0),
            _ => (vec3(LINK * 0.5, 0.02, 0.02), 1.0),
        };
        let middle = from + Vec3::X * half.x;
        let next = cube(&mut w, at(middle.x, middle.y, middle.z), half, mass);
        let desc = joint(&w, last, next, from, JointKind::Spherical);
        w.create_joint(&desc).unwrap();
        joints.push(desc);
        last = next;
    }
    let mut most = 0.0f32;
    // Down and nearly up again.
    for _ in 0..130 {
        w.step(&jobs, DT);
        let end = |b: BodyHandle, frame: &Transform| {
            let (p, turn) = w.body_pose(b).unwrap();
            p.relative_to(WorldPos::ORIGIN) + turn.rotate(frame.translation)
        };
        let apart = joints
            .iter()
            .map(|j| (end(j.body_b.unwrap(), &j.frame_b) - end(j.body_a, &j.frame_a)).length());
        most = most.max(apart.sum::<f32>() / (20.0 * LINK));
    }
    println!("stretched by {most}, the load at {:?}", place(&w, last));
    assert!(most < 0.01, "{most}");
    assert!(place(&w, last).x < -1.0, "it did not swing");
}

/// 30 ragdolls dropped on each other fall asleep. Of 576 ways of dropping them half sleep within 4.8 s, one in 25 takes over
/// 7 and one in 100 over 12, and it was so before PHYS-76 too. The limits find heaps that all
/// take a second longer, and mostly four times as many that take over 7 s. Twice as many they hardly find. A debug build
/// tries one.
#[test]
fn a_heap_of_ragdolls_sleeps() {
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let seeds = if cfg!(debug_assertions) { 1 } else { 48 };
    let mut times = Vec::new();
    for seed in 0..seeds {
        let mut w = world(true);
        floor(&mut w);
        let tip = Quat::from_axis_angle(Vec3::X, std::f32::consts::FRAC_PI_2);
        let dolls: Vec<_> = (0..30)
            .map(|i| {
                let (column, layer) = ((i % 5) as f64, (i / 5) as f64);
                let yaw = i as f32 * 1.3 + seed as f32 * 0.37;
                let [x, y, z] = [(column - 2.0) * 0.6, 0.3 + layer, (layer - 1.5) * 0.3];
                let poses = placed(&desc, x, y, z, yaw);
                let hips = poses[0].0;
                let lies = |(p, turn): &(WorldPos, Quat)| {
                    let to = tip.rotate(p.relative_to(hips));
                    (hips.offset(to), tip * *turn)
                };
                let poses: Vec<_> = poses.iter().map(lies).collect();
                w.spawn_ragdoll(&desc, &poses, &[]).unwrap()
            })
            .collect();
        let slept = (0..900).find(|_| {
            w.step(&jobs, DT);
            dolls.iter().all(|d| w.ragdoll_asleep(d))
        });
        times.push(slept.map_or(f64::INFINITY, |t| t as f64 * DT));
        for b in dolls.iter().flat_map(|d| &d.bodies) {
            let y = place(&w, *b).y;
            assert!((0.0..3.0).contains(&y), "{y}");
        }
    }
    times.sort_by(f64::total_cmp);
    println!("asleep after {times:.1?} s");
    let over = |s: f64| times.iter().filter(|t| **t > s).count();
    assert!(over(12.0) * 16 <= seeds, "{times:?}");
    if seeds > 1 {
        assert!(over(7.0) * 8 <= seeds, "{times:?}");
        assert!(times[seeds / 2] < 5.5, "{times:?}");
    }
}

/// Ties two bodies at `middle` that do not touch each other.
fn tie(w: &mut PhysicsWorld, [a, b]: [BodyHandle; 2], middle: Vec3, kind: JointKind) {
    let joint = JointDesc {
        contacts_enabled: false,
        ..joint(w, a, b, middle, kind)
    };
    w.create_joint(&joint).unwrap();
}

/// Hinged links held out from a post, bent as far as their limits let them, with a load at the end.
fn loaded_arm(w: &mut PhysicsWorld, mut r: impl FnMut(f32, f32) -> f32) -> Vec<BodyHandle> {
    let links = 2 + r(0.0, 9.0) as usize;
    let (limit, load) = (r(0.03, 0.15), r(1.0, 10.0));
    let hinge = JointKind::Revolute {
        axis: Vec3::X,
        limits: Some([-limit, limit]),
    };
    let post = w.create_body(&BodyDesc::fixed(at(0.0, 6.0, 0.0))).unwrap();
    let mut all = vec![post];
    for i in 0..links {
        let z = 0.2 * i as f32;
        let link = cube(w, at(0.0, 6.0, z + 0.1), vec3(0.02, 0.02, 0.09), 0.3);
        tie(w, [all[i], link], vec3(0.0, 6.0, z), hinge.clone());
        all.push(link);
    }
    let z = 0.2 * links as f32;
    let weight = cube(w, at(0.0, 6.0, z + 0.2), Vec3::ONE * 0.15, 0.3 * load);
    tie(w, [all[links], weight], vec3(0.0, 6.0, z), JointKind::Fixed);
    all.push(weight);
    all.split_off(1)
}

/// A table on four welded legs with a load on it.
fn loaded_table(w: &mut PhysicsWorld, mut r: impl FnMut(f32, f32) -> f32) -> Vec<BodyHandle> {
    let top = cube(w, at(0.0, 0.83, 0.0), vec3(0.5, 0.03, 0.5), 20.0);
    let mut all = vec![top];
    for (x, z) in [(-0.4, -0.4), (0.4, -0.4), (-0.4, 0.4), (0.4, 0.4)] {
        let leg = cube(w, at(x, 0.4, z), vec3(0.04, 0.4, 0.04), 4.0);
        tie(w, [top, leg], vec3(x, 0.8, z), JointKind::Fixed);
        all.push(leg);
    }
    let place = at(r(-0.2, 0.2), 1.07, r(-0.2, 0.2));
    all.push(cube(w, place, Vec3::ONE * 0.2, r(4.0, 400.0)));
    all
}

/// Twelve planks between two walls, the middle one heavy, and the walls nearer than the planks are long by `slack`.
fn deck(w: &mut PhysicsWorld, middle: WorldPos, slack: f32, heavy: f32) -> Vec<BodyHandle> {
    let half = vec3(1.5, 0.05, 0.49);
    let wall = w.create_body(&BodyDesc::fixed(middle)).unwrap();
    let mut all = vec![wall];
    for i in 0..12 {
        let kg = if i == 6 { heavy } else { 60.0 };
        let place = middle.offset(vec3(0.0, 0.0, 5.5 - i as f32));
        all.push(cube(w, place, half, kg));
    }
    let end = 6.0 - slack / 2.0;
    for i in 0..13 {
        let (a, from) = match i {
            0 => (all[0], end),
            _ => (all[i], -0.5),
        };
        let (b, to) = match i {
            12 => (all[0], -end),
            _ => (all[i + 1], 0.5),
        };
        for x in [-1.4, 1.4] {
            let joint = JointDesc {
                frame_a: moved(vec3(x, 0.0, from)),
                frame_b: moved(vec3(x, 0.0, to)),
                contacts_enabled: false,
                ..JointDesc::new(a, Some(b), JointKind::Spherical)
            };
            w.create_joint(&joint).unwrap();
        }
    }
    all.split_off(1)
}

/// How far any of `bodies` goes up and down in five seconds, 15 s on. Each tick `each` comes first.
fn sways(
    w: &mut PhysicsWorld,
    bodies: &[BodyHandle],
    mut each: impl FnMut(&mut PhysicsWorld),
) -> f32 {
    let jobs = JobSystem::new(0);
    let mut seen = vec![(f32::MAX, f32::MIN); bodies.len()];
    for tick in 0..1200 {
        each(w);
        w.step(&jobs, DT);
        if tick < 900 {
            continue;
        }
        for (b, (low, high)) in bodies.iter().zip(&mut seen) {
            let up = place(w, *b).y;
            (*low, *high) = (low.min(up), high.max(up));
        }
    }
    seen.iter()
        .map(|(low, high)| high - low)
        .fold(0.0, f32::max)
}

/// What is off by rounding alone is not pulled together, near the origin or far from it, or a deck that hangs from both ends
/// would sway on by centimetres for ever.
#[test]
fn a_loaded_deck_comes_to_rest() {
    for far in [0.0, 1000.0] {
        for slack in [0.02, 0.1, 0.3] {
            let mut w = world(true);
            let all = deck(&mut w, at(far, 0.0, 0.0), slack, 1350.0);
            let most = sways(&mut w, &all, |_| {});
            println!("{far} m out, {slack} m of slack: {most} m");
            assert!(most < 0.004, "{most}");
        }
    }
}

/// What a game pushes as hard every tick works through the tick, on a body that hangs on joints too, and not as a knock each
/// time. Two planks are pushed down as by the axles of a car.
#[test]
fn a_steady_push_on_what_hangs_is_no_knock() {
    for slack in [0.005, 0.05] {
        let mut w = world(true);
        let all = deck(&mut w, at(0.0, 0.0, 0.0), slack, 60.0);
        let (front, rear) = (all[4], all[7]);
        let most = sways(&mut w, &all, |w| {
            for b in [front, rear] {
                let (place, _) = w.body_pose(b).unwrap();
                w.apply_impulse(b, vec3(0.0, -6600.0 / 60.0, 0.0), place)
                    .unwrap();
            }
        });
        println!("{slack} m of slack: {most} m");
        assert!(most < 0.001, "{most}");
    }
}

/// A body of 10 kg with another of `load` on a ball joint, on a spring that the game works out from where the body is and pushes with each
/// tick. How far the body goes at the most in the first second and in the last.
fn sprung(hertz: f32, damping: f32, load: f32, gravity: f32, seconds: usize) -> [f32; 2] {
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        gravity: vec3(0.0, -gravity, 0.0),
        deterministic: true,
        in_house_detection: true,
        in_house_step: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let jobs = JobSystem::new(0);
    let mass = 10.0;
    let b = cube(&mut w, at(0.0, 0.0, 0.0), Vec3::ONE * 0.2, mass);
    let hung = cube(&mut w, at(0.0, -0.5, 0.0), Vec3::ONE * 0.05, load);
    tie(
        &mut w,
        [b, hung],
        vec3(0.0, -0.3, 0.0),
        JointKind::Spherical,
    );
    w.set_velocity(b, vec3(0.0, 1.0, 0.0), Vec3::ZERO).unwrap();
    w.set_velocity(hung, vec3(0.0, 1.0, 0.0), Vec3::ZERO)
        .unwrap();
    let swing = std::f32::consts::TAU * hertz;
    let mut most = [0.0f32; 2];
    for tick in 0..60 * seconds {
        let up = place(&w, b).y;
        if tick < 60 {
            most[0] = most[0].max(up.abs());
        } else if tick >= 60 * (seconds - 1) {
            most[1] = most[1].max(up.abs());
        }
        let v = w.body_velocity(b).unwrap().0.y;
        let push = -swing * swing * up - 2.0 * damping * swing * v;
        let force = (push + gravity) * (mass + load);
        let (centre, _) = w.body_pose(b).unwrap();
        w.apply_impulse(b, vec3(0.0, force / 60.0, 0.0), centre)
            .unwrap();
        w.step(&jobs, DT);
    }
    most
}

/// A push that changes from tick to tick acts at once, or a spring that a game makes of it would act late and be driven.
#[test]
fn a_games_spring_gains_nothing_on_a_joint() {
    for hertz in [1.0, 2.0, 3.0, 5.0, 8.0] {
        let [first, last] = sprung(hertz, 0.0, 0.1, 0.0, 10);
        println!("{hertz} Hz: {first} m, then {last} m");
        assert!(last < 1.25 * first, "{hertz} Hz: {first}, {last}");
        let [first, last] = sprung(hertz, 0.05, 0.1, 0.0, 10);
        println!("{hertz} Hz, damped: {first} m, then {last} m");
        assert!(last < 0.1 * first, "{hertz} Hz: {first}, {last}");
    }
}

/// Nor one that carries the body and as heavy a load against their weight.
#[test]
fn a_games_spring_that_carries_a_load_gains_nothing() {
    for hertz in [1.0, 2.0, 4.0] {
        let [first, last] = sprung(hertz, 0.02, 10.0, 9.81, 30);
        println!("{hertz} Hz: {first} m, then {last} m");
        assert!(last < 0.1 * first, "{hertz} Hz: {first}, {last}");
    }
}

/// A push that ends while the game still pushes otherwise is let go over about a second: a sled that is drawn on by its velocity,
/// and was pressed to the ground, hardly hops.
#[test]
fn a_push_that_ends_leaves_little() {
    let jobs = JobSystem::new(0);
    let mut w = world(true);
    floor(&mut w);
    let sled = cube(&mut w, at(0.0, 0.1, 0.0), vec3(0.5, 0.1, 0.5), 20.0);
    let hung = cube(&mut w, at(0.0, 0.35, 0.0), Vec3::ONE * 0.05, 1.0);
    let middle = vec3(0.0, 0.2, 0.0);
    tie(&mut w, [sled, hung], middle, JointKind::Fixed);
    let mut hops = [0.0f32; 2];
    for tick in 0..360 {
        let is_pressed = tick < 180;
        let down = if is_pressed { 1.0 } else { 0.0 };
        let (v, spin) = w.body_velocity(sled).unwrap();
        w.set_velocity(sled, vec3(2.0, v.y - down, 0.0), spin)
            .unwrap();
        w.step(&jobs, DT);
        if !is_pressed {
            let hop = &mut hops[usize::from(tick >= 240)];
            *hop = hop.max(place(&w, sled).y - 0.1);
        }
    }
    println!("hops by {} m, and later by {} m", hops[0], hops[1]);
    assert!(hops[0] < 0.01 && hops[1] < 0.002, "{hops:?}");
}

/// How long a push has gone on is in a full snapshot.
#[test]
fn a_pushed_plank_goes_on_bit_for_bit() {
    let jobs = JobSystem::new(0);
    let mut w = world(true);
    let all = deck(&mut w, at(0.0, 0.0, 0.0), 0.05, 60.0);
    let on = |w: &mut PhysicsWorld, ticks: usize| {
        for _ in 0..ticks {
            let (place, _) = w.body_pose(all[4]).unwrap();
            w.apply_impulse(all[4], vec3(3.0, -110.0, 0.0), place)
                .unwrap();
            w.step(&jobs, DT);
        }
        w.snapshot().to_bytes()
    };
    on(&mut w, 40);
    let middle = w.snapshot();
    let first = on(&mut w, 40);
    on(&mut w, 25);
    w.restore(&middle).unwrap();
    assert!(first == on(&mut w, 40));
}

/// An arm that lies on its stops and a table on jointed legs, under up to ten times what each of them weighs, fall asleep within 15 s, and
/// one that does not hardly moves (PHYS-75): of 2,400 tables 21 to 23 are awake, and go up to 1.7 mm. Before that half of them went on for ever, by centimetres.
#[test]
fn what_carries_a_load_on_joints_sleeps() {
    let jobs = JobSystem::new(0);
    let seeds: u64 = if cfg!(debug_assertions) { 8 } else { 240 };
    let sleep = |is_arm: bool| {
        let mut asleep = 0;
        for seed in 0..seeds {
            let mut rng = Rng::stream(77 + seed, StreamId(3));
            let r = |low: f32, high: f32| low + (high - low) * rng.f32();
            let mut w = world(true);
            floor(&mut w);
            let all = match is_arm {
                true => loaded_arm(&mut w, r),
                false => loaded_table(&mut w, r),
            };
            let is_asleep = (0..900).any(|_| {
                w.step(&jobs, DT);
                all.iter().all(|b| w.is_sleeping(*b).unwrap())
            });
            if is_asleep {
                asleep += 1;
                continue;
            }
            let was: Vec<_> = all.iter().map(|b| place(&w, *b)).collect();
            for _ in 0..30 {
                w.step(&jobs, DT);
                for (b, was) in all.iter().zip(&was) {
                    let went = (place(&w, *b) - *was).length();
                    assert!(went < 2e-3, "{seed}, an arm: {is_arm}: {went} m");
                }
            }
        }
        asleep
    };
    let (arms, tables) = (sleep(true), sleep(false));
    println!("asleep of {seeds}: {arms} arms, {tables} tables");
    assert!(
        arms.min(tables) >= seeds * 9 / 10,
        "{arms} arms, {tables} tables"
    );
}

/// The same tables rest on a floor that goes along, as on a ferry: what is slow is told by what a load lies on (PHYS-75).
#[test]
fn a_loaded_table_rests_on_a_floor_that_goes_along() {
    let jobs = JobSystem::new(0);
    for seed in 0..8u64 {
        let mut rng = Rng::stream(77 + seed, StreamId(3));
        let r = |low: f32, high: f32| low + (high - low) * rng.f32();
        let mut w = world(true);
        let desc = BodyDesc::new(BodyKind::Kinematic, at(0.0, -0.5, 0.0));
        let ferry = w.create_body(&desc).unwrap();
        let slab = ShapeRef::cuboid(vec3(50.0, 0.5, 50.0));
        w.attach_collider(ferry, &ColliderDesc::new(slab)).unwrap();
        let all = loaded_table(&mut w, r);
        for b in &all {
            w.set_velocity(*b, vec3(2.0, 0.0, 0.0), Vec3::ZERO).unwrap();
        }
        let on = |w: &PhysicsWorld, b: BodyHandle| place(w, b) - place(w, ferry);
        let mut was = Vec::new();
        for tick in 1..=930 {
            let to = at(tick as f32 / 30.0, -0.5, 0.0);
            w.set_kinematic_target(ferry, to, Quat::IDENTITY).unwrap();
            w.step(&jobs, DT);
            if tick == 900 {
                was = all.iter().map(|b| on(&w, *b)).collect();
            }
            for (b, was) in all.iter().zip(&was) {
                let went = (on(&w, *b) - *was).length();
                assert!(went < 3e-3, "{seed}: {went} m");
            }
        }
    }
}

/// A chain holds in whatever order its joints were made, for a game makes them as it likes.
#[test]
fn joints_hold_in_whatever_order_they_were_made() {
    const LINKS: usize = 12;
    let jobs = JobSystem::new(0);
    for turn in 0..12u64 {
        let mut order: Vec<usize> = (0..LINKS).collect();
        if turn == 1 {
            order.reverse();
        } else if turn > 1 {
            let mut rng = Rng::stream(turn, StreamId(5));
            for i in (1..LINKS).rev() {
                order.swap(i, (rng.f32() * (i + 1) as f32) as usize);
            }
        }
        let mut w = world(true);
        let mut all = vec![w.create_body(&BodyDesc::fixed(at(0.0, 9.0, 0.0))).unwrap()];
        for i in 0..LINKS {
            let z = 0.2 * i as f32 + 0.1;
            all.push(cube(&mut w, at(0.0, 9.0, z), vec3(0.02, 0.02, 0.09), 0.3));
        }
        let kind = JointKind::Revolute {
            axis: Vec3::X,
            limits: Some([-0.1, 0.1]),
        };
        for i in order {
            let middle = vec3(0.0, 9.0, 0.2 * i as f32);
            tie(&mut w, [all[i], all[i + 1]], middle, kind.clone());
        }
        let mut most = 0.0f32;
        for _ in 0..180 {
            w.step(&jobs, DT);
            for i in 1..LINKS {
                let [a, b] = [(all[i], 0.1), (all[i + 1], -0.1)].map(|(b, z)| {
                    let turn = w.body_pose(b).unwrap().1;
                    place(&w, b) + turn.rotate(vec3(0.0, 0.0, z))
                });
                most = most.max((b - a).length());
            }
        }
        println!("order {turn}: {most} m apart");
        assert!(most < 0.02, "order {turn}: {most} m");
    }
}

/// What the joints push is in a full snapshot, so what is restored goes on bit for bit.
#[test]
fn joints_go_on_bit_for_bit() {
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let mut w = world(true);
    floor(&mut w);
    for i in 0..4 {
        let poses = placed(&desc, 0.1 * i as f64, 0.2 + 1.9 * i as f64, 0.0, i as f32);
        w.spawn_ragdoll(&desc, &poses, &[]).unwrap();
    }
    run(&mut w, &jobs, 50);
    let snapshot = w.snapshot();
    let hashes = |w: &mut PhysicsWorld| -> Vec<u64> {
        let step = |_| {
            w.step(&jobs, DT);
            w.state_hash()
        };
        (0..60).map(step).collect()
    };
    let then = hashes(&mut w);
    w.restore(&snapshot).unwrap();
    assert_eq!(hashes(&mut w), then);
}

/// Heaps, ragdolls and a moving platform come out the same on any number of workers, in a warm world and in a new one.
#[test]
fn any_number_of_workers_gives_the_same_bits() {
    let desc = humanoid();
    let hashes = |workers: usize| -> Vec<u64> {
        let jobs = JobSystem::new(workers);
        let mut w = world(true);
        floor(&mut w);
        for i in 0..240 {
            let (heap, level) = (i / 6, (i % 6) as f32);
            let (x, z) = ((heap % 8) as f32 * 2.0, (heap / 8) as f32 * 2.0);
            let place = at(x + 0.05 * level, 0.3 + 0.55 * level, z);
            cube(&mut w, place, vec3(0.3, 0.25, 0.3), 10.0);
        }
        for i in 0..6 {
            let poses = placed(&desc, 0.5 * i as f64, 0.2 + 0.4 * i as f64, -3.0, i as f32);
            w.spawn_ragdoll(&desc, &poses, &[]).unwrap();
        }
        let lift = BodyDesc {
            kind: BodyKind::Kinematic,
            ..BodyDesc::dynamic(at(4.0, -0.2, 4.0))
        };
        let lift = w.create_body(&lift).unwrap();
        let slab = ColliderDesc::new(ShapeRef::cuboid(vec3(5.0, 0.25, 5.0)));
        w.attach_collider(lift, &slab).unwrap();
        let step = |tick| {
            let up = at(4.0, -0.2 + 0.005 * tick as f32, 4.0);
            w.set_kinematic_target(lift, up, Quat::IDENTITY).unwrap();
            w.step(&jobs, DT);
            w.state_hash()
        };
        (0..if cfg!(debug_assertions) { 40 } else { 200 })
            .map(step)
            .collect()
    };
    let alone = hashes(0);
    for workers in [1, 2, 4] {
        assert_eq!(hashes(workers), alone, "{workers} workers");
    }
}

/// The same with everything over the borders of rough tiles, where the ground beside a contact is weighed too, and with the
/// world cut in regions. The events are the same as well.
#[test]
fn any_number_of_workers_gives_the_same_bits_on_tiles() {
    const TILES: usize = 6;
    const POINTS: usize = 9;
    const WIDE: f32 = 4.0;
    let doll = humanoid();
    let middle = |i: usize| (i as f32 - (TILES - 1) as f32 * 0.5) * WIDE;
    let run = |workers: usize, regions: Option<RegionGrid>| -> Vec<(u64, String)> {
        let jobs = JobSystem::new(workers);
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            in_house_detection: true,
            in_house_step: true,
            regions,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        // Only what has an entity is told of.
        let mut entities = (1..).map(|i| Entity::from_bits(1 << 32 | i));
        let mut add = |w: &mut PhysicsWorld, body: &BodyDesc, shape: ShapeRef| {
            let entity = entities.next().unwrap();
            let b = w.create_body(&BodyDesc { entity, ..*body }).unwrap();
            w.attach_collider(b, &ColliderDesc::new(shape)).unwrap();
            b
        };
        for (i, k) in (0..TILES).flat_map(|i| (0..TILES).map(move |k| (i, k))) {
            // As high on both sides of a border.
            let height = |n: usize| {
                let x = (i * (POINTS - 1) + n % POINTS) as f32;
                let z = (k * (POINTS - 1) + n / POINTS) as f32;
                0.12 * ((x * 1.7).sin() + (z * 2.3).cos())
            };
            let field = ShapeRef::HeightField {
                rows: POINTS as u32,
                cols: POINTS as u32,
                heights: (0..POINTS * POINTS).map(height).collect(),
                scale: vec3(WIDE, 1.0, WIDE),
            };
            add(
                &mut w,
                &BodyDesc::fixed(at(middle(i), 0.0, middle(k))),
                field,
            );
        }
        let mut rng = Rng::stream(1, StreamId(5));
        for i in 0..240 {
            let mut some = |low: f32, high: f32| low + (high - low) * rng.f32();
            let place = at(some(-9.0, 9.0), some(0.6, 3.0), some(-9.0, 9.0));
            let shape = match i % 5 {
                0 => ShapeRef::sphere(some(0.1, 0.4)),
                1 => ShapeRef::capsule(some(0.1, 0.4), some(0.1, 0.3)),
                2 => ShapeRef::Cylinder {
                    half_height: some(0.1, 0.5),
                    radius: some(0.1, 0.4),
                },
                _ => ShapeRef::cuboid(vec3(some(0.1, 0.5), some(0.1, 0.5), some(0.1, 0.5))),
            };
            let body = BodyDesc {
                linear_velocity: vec3(some(-6.0, 6.0), some(-3.0, 3.0), some(-6.0, 6.0)),
                angular_velocity: vec3(some(-9.0, 9.0), some(-9.0, 9.0), some(-9.0, 9.0)),
                ..BodyDesc::dynamic(place)
            };
            add(&mut w, &body, shape);
        }
        for i in 0..4 {
            let poses = placed(&doll, 2.0 * i as f64 - 4.0, 1.5, -3.0, i as f32);
            w.spawn_ragdoll(&doll, &poses, &[]).unwrap();
        }
        let lift = BodyDesc {
            kind: BodyKind::Kinematic,
            ..BodyDesc::dynamic(at(4.0, 0.0, 4.0))
        };
        let slab = ShapeRef::cuboid(vec3(3.0, 0.3, 3.0));
        let lift = add(&mut w, &lift, slab);
        let step = |tick| {
            let up = at(4.0, 0.004 * tick as f32, 4.0);
            w.set_kinematic_target(lift, up, Quat::IDENTITY).unwrap();
            w.step(&jobs, DT);
            (w.state_hash(), format!("{:?}", w.events()))
        };
        (0..if cfg!(debug_assertions) { 40 } else { 200 })
            .map(step)
            .collect()
    };
    let grid = RegionGrid::new(at(-64.0, 0.0, -64.0), 64.0).unwrap();
    for regions in [None, Some(grid)] {
        let alone = run(0, regions);
        assert!(alone.iter().any(|(_, events)| events.len() > 100));
        for workers in [1, 2, 4] {
            let same = run(workers, regions) == alone;
            assert!(same, "{workers} workers, regions {regions:?}");
        }
    }
}

/// Two bodies on a joint are held by turns, as a client holds what it predicts anew. A body whose partner is held falls as if
/// there were no joint, on both steps (PHYS-64).
#[test]
fn a_held_body_holds_nothing() {
    let jobs = JobSystem::new(0);
    for in_house in [false, true] {
        // Which are held in each of three steps, a bit for each.
        for held in 0..64u32 {
            let mut w = world(in_house);
            let bodies = [0.0, 1.0].map(|x| cube(&mut w, at(x, 5.0, 0.0), Vec3::ONE * 0.2, 1.0));
            let [a, b] = bodies;
            let ball = JointDesc {
                frame_a: moved(vec3(1.0, 0.0, 0.0)),
                ..JointDesc::new(a, Some(b), JointKind::Spherical)
            };
            w.create_joint(&ball).unwrap();
            w.step(&jobs, DT);
            let mut speeds = bodies.map(|b| w.body_velocity(b).unwrap().0.y);
            for step in 0..3 {
                let is_held = [0, 1].map(|i| held >> (2 * step + i) & 1 == 1);
                for i in 0..2 {
                    if is_held[i] {
                        w.hold_body(bodies[i]);
                    } else {
                        speeds[i] -= 9.81 * DT as f32;
                    }
                }
                w.step(&jobs, DT);
                if is_held == [false; 2] {
                    // The joint shares out what they have.
                    speeds = bodies.map(|b| w.body_velocity(b).unwrap().0.y);
                    continue;
                }
                for i in 0..2 {
                    let speed = w.body_velocity(bodies[i]).unwrap().0.y;
                    let off = (speed - speeds[i]).abs();
                    assert!(
                        off < 1e-3,
                        "{in_house} {held:06b} {step}: {speed} for {speeds:?}"
                    );
                }
            }
        }
    }
}

/// A full snapshot from before a hold, restored before the step, ends the hold, and the joint is there again.
#[test]
fn a_restore_ends_a_hold() {
    let jobs = JobSystem::new(0);
    for (in_house, on_regions) in [(false, false), (false, true), (true, false), (true, true)] {
        let grid = RegionGrid::new(at(-128.0, 0.0, 0.0), 256.0).unwrap();
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            in_house_detection: in_house,
            in_house_step: in_house,
            regions: on_regions.then_some(grid),
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let weight = cube(&mut w, at(1.0, 5.0, 0.0), Vec3::ONE * 0.2, 1.0);
        let ball = JointDesc {
            frame_a: moved(vec3(-1.0, 0.0, 0.0)),
            frame_b: moved(vec3(0.0, 5.0, 0.0)),
            ..JointDesc::new(weight, None, JointKind::Spherical)
        };
        w.create_joint(&ball).unwrap();
        w.step(&jobs, DT);
        let before = w.snapshot();
        w.hold_body(weight);
        w.restore(&before).unwrap();
        run(&mut w, &jobs, 60);
        let off = (place(&w, weight) - vec3(0.0, 5.0, 0.0)).length() - 1.0;
        assert!(off.abs() < 0.01, "{in_house} {on_regions}: {off}");
    }
}

/// A full snapshot knows who is held and who was held last: a world that it is restored into goes on as the one it was taken from.
#[test]
fn a_restore_goes_back_into_a_hold() {
    let jobs = JobSystem::new(0);
    for (in_house, on_regions) in [(false, false), (false, true), (true, false), (true, true)] {
        let grid = RegionGrid::new(at(-128.0, 0.0, 0.0), 256.0).unwrap();
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            in_house_detection: in_house,
            in_house_step: in_house,
            regions: on_regions.then_some(grid),
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let weight = cube(&mut w, at(1.0, 5.0, 0.0), Vec3::ONE * 0.2, 1.0);
        let ball = JointDesc {
            frame_a: moved(vec3(-1.0, 0.0, 0.0)),
            frame_b: moved(vec3(0.0, 5.0, 0.0)),
            ..JointDesc::new(weight, None, JointKind::Spherical)
        };
        w.create_joint(&ball).unwrap();
        w.step(&jobs, DT);
        w.hold_body(weight);
        let held = w.snapshot();
        w.step(&jobs, DT);
        let rested = w.snapshot();
        let is_held = |w: &PhysicsWorld| (w.is_held(weight), w.is_held_from_next_step(weight));
        assert_eq!(is_held(&w), (true, false));
        run(&mut w, &jobs, 60);
        assert_eq!(is_held(&w), (false, false));
        let went_on = w.state_hash();

        w.restore(&held).unwrap();
        assert_eq!(is_held(&w), (true, true), "{in_house} {on_regions}");
        run(&mut w, &jobs, 61);
        assert_eq!(w.state_hash(), went_on, "{in_house} {on_regions}");
        w.restore(&rested).unwrap();
        assert_eq!(is_held(&w), (true, false), "{in_house} {on_regions}");
        run(&mut w, &jobs, 60);
        assert_eq!(w.state_hash(), went_on, "{in_house} {on_regions}");
        assert!((place(&w, weight) - vec3(1.0, 5.0, 0.0)).length() > 0.1);
    }
}

/// What slept on a joint that has gone since falls after a restore, whatever the joint held it to.
#[test]
fn what_slept_on_a_joint_that_is_gone_falls_after_a_restore() {
    let jobs = JobSystem::new(0);
    for (in_house, on_regions) in [(false, false), (false, true), (true, false), (true, true)] {
        // To the world, to a static, to a kinematic body; and the static itself goes.
        for (hook, is_hook_gone) in [(0, false), (1, false), (1, true), (2, false)] {
            for steps in [0, 1, 40] {
                let grid = RegionGrid::new(at(-128.0, 0.0, 0.0), 256.0).unwrap();
                let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                    deterministic: true,
                    in_house_detection: in_house,
                    in_house_step: in_house,
                    regions: on_regions.then_some(grid),
                    ..PhysicsWorldDesc::default()
                })
                .unwrap();
                let what = format!("{in_house} {on_regions} {hook} {is_hook_gone} {steps}");
                let to = match hook {
                    0 => None,
                    1 => Some(BodyDesc::fixed(at(0.0, 5.0, 0.0))),
                    _ => Some(BodyDesc::kinematic(at(0.0, 5.0, 0.0))),
                }
                .map(|desc| w.create_body(&desc).unwrap());
                // Two, one under the other: the lower one has to be woken too.
                let hung = [4.0, 3.0].map(|y| cube(&mut w, at(0.0, y, 0.0), Vec3::ONE * 0.2, 1.0));
                let frame_b = if to.is_some() {
                    Vec3::ZERO
                } else {
                    Vec3::Y * 5.0
                };
                let top = w.create_joint(&JointDesc {
                    frame_a: moved(Vec3::Y),
                    frame_b: moved(frame_b),
                    ..JointDesc::new(hung[0], to, JointKind::Spherical)
                });
                w.create_joint(&JointDesc {
                    frame_a: moved(Vec3::Y),
                    ..JointDesc::new(hung[1], Some(hung[0]), JointKind::Spherical)
                })
                .unwrap();
                run(&mut w, &jobs, 240);
                assert!(hung.iter().all(|b| w.is_sleeping(*b).unwrap()), "{what}");
                let before = w
                    .snapshot_filtered(&PhysicsSnapshotFilter::moving())
                    .unwrap();
                // Its bytes tell it too, but for the older kinds that the backend's step writes.
                let before = if in_house {
                    PhysicsSnapshot::from_bytes(&before.to_bytes()).unwrap()
                } else {
                    before
                };
                if is_hook_gone {
                    w.destroy_body(to.unwrap()).unwrap();
                } else {
                    w.destroy_joint(top.unwrap()).unwrap();
                }
                run(&mut w, &jobs, steps);
                let mut present = PhysicsSnapshot::default();
                w.restore_present(&before, &mut present).unwrap();
                // What was restored is a snapshot as good as the first.
                for _ in 0..2 {
                    run(&mut w, &jobs, 60);
                    for (b, y) in hung.iter().zip([4.0, 3.0]) {
                        let fell = y - place(&w, *b).y;
                        assert!((fell - 4.98).abs() < 0.15, "{what}: {fell}");
                    }
                    w.restore(&present).unwrap();
                }
            }
        }
    }
}

/// What is held as a step puts the two in another region first holds nothing either.
#[test]
fn a_body_held_as_it_goes_to_another_region_holds_nothing() {
    let jobs = JobSystem::new(0);
    for in_house in [false, true] {
        for held in 0..2 {
            let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                deterministic: true,
                in_house_detection: in_house,
                in_house_step: in_house,
                regions: Some(RegionGrid::new(at(-128.0, 0.0, 0.0), 256.0).unwrap()),
                ..PhysicsWorldDesc::default()
            })
            .unwrap();
            let bodies = [0.0, 1.0].map(|x| cube(&mut w, at(x, 5.0, 0.0), Vec3::ONE * 0.2, 1.0));
            let ball = JointDesc {
                frame_a: moved(vec3(1.0, 0.0, 0.0)),
                ..JointDesc::new(bodies[0], Some(bodies[1]), JointKind::Spherical)
            };
            w.create_joint(&ball).unwrap();
            w.step(&jobs, DT);
            for (b, x) in bodies.into_iter().zip([200.0, 201.0]) {
                w.teleport_body(b, at(x, 5.0, 0.0), Quat::IDENTITY).unwrap();
            }
            w.hold_body(bodies[held]);
            let speed = |w: &PhysicsWorld| w.body_velocity(bodies[1 - held]).unwrap().0;
            let before = speed(&w);
            w.step(&jobs, DT);
            let off = speed(&w) - before + Vec3::Y * (9.81 * DT as f32);
            assert!(off.length() < 1e-3, "{in_house} {held}: {off:?}");
            w.step(&jobs, DT);
            let apart = place(&w, bodies[1]) - place(&w, bodies[0]);
            assert!((apart.length() - 1.0).abs() < 0.01, "{apart:?}");
        }
    }
}
