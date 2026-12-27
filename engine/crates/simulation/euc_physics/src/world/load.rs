//! What a joint of the backend's step bears.
//!
//! The backend says for each way that a joint holds, limits or drives an impulse, but not one that can be read as the load
//! along that way. Before it solves, it takes out of each way what the ways before it do already, so that they can be
//! solved one after another, and the impulse is that of what is left. A hinge at its limit with 98 N on it says 3 N. So the
//! ways are made here as the backend makes them (rapier3d 0.36, `joint_constraint_helper.rs`), and what they did
//! together is summed.
//!
//! It keeps the impulses of a tick's last substep only, so the tick's are taken for that times the substeps.

use euc_math::{Quat, Vec3};
use rapier3d::prelude as rp;

use crate::convert::{m3, mquat, v3};

/// One way in which two bodies are held: what an impulse of 1 pushes along and how it turns each of them.
#[derive(Clone, Copy)]
struct Way {
    along: Vec3,
    turns: [Vec3; 2],
    impulse: f32,
    /// Whether the backend takes it out of those after it: only what is always held.
    is_taken_out: bool,
}

/// How the bodies give way to a push and to a turn.
struct Give {
    /// Of both together.
    inverse_mass: rapier3d::math::Vector,
    inverse_inertia: [rapier3d::math::AngularInertia; 2],
}

impl Give {
    fn between(&self, a: &Way, b: &Way) -> f32 {
        let turned = |i: usize| m3(self.inverse_inertia[i] * v3(a.turns[i])).dot(b.turns[i]);
        m3(self.inverse_mass * v3(a.along)).dot(b.along) + turned(0) + turned(1)
    }
}

/// How the vector part of the turn from `a` to `b` changes as `b` turns: a row for each of its three numbers.
fn turn_rows(a: Quat, b: Quat) -> [Vec3; 3] {
    let back = Quat {
        x: -a.x,
        y: -a.y,
        z: -a.z,
        w: a.w,
    };
    let sign = if a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w < 0.0 {
        -0.5
    } else {
        0.5
    };
    let [x, y, z] = [Vec3::X, Vec3::Y, Vec3::Z].map(|e| {
        let q =
            back * Quat {
                x: e.x,
                y: e.y,
                z: e.z,
                w: 0.0,
            } * b;
        Vec3::new(q.x, q.y, q.z) * sign
    });
    [
        Vec3::new(x.x, y.x, z.x),
        Vec3::new(x.y, y.y, z.y),
        Vec3::new(x.z, y.z, z.z),
    ]
}

/// What `joint` pushed and turned its second body in the last tick of `substeps`, in newton seconds and newton metre
/// seconds, the turn about where the joint is. 0 while its bodies sleep, and for a joint that is off.
pub(super) fn load(
    joint: &rp::ImpulseJoint,
    bodies: &rp::RigidBodySet,
    substeps: usize,
) -> [Vec3; 2] {
    let none = [Vec3::ZERO; 2];
    let (Some(first), Some(second)) = (bodies.get(joint.body1()), bodies.get(joint.body2())) else {
        return none;
    };
    let is_awake = |b: &rp::RigidBody| b.is_dynamic() && !b.is_sleeping();
    if !joint.data.is_enabled() || !(is_awake(first) || is_awake(second)) {
        return none;
    }
    let props = [first, second].map(|b| b.mass_properties());
    let give = Give {
        inverse_mass: props[0].effective_inv_mass + props[1].effective_inv_mass,
        inverse_inertia: props.map(|p| p.effective_world_inv_inertia),
    };
    let data = &joint.data;
    let frames = [
        *first.position() * data.local_frame1,
        *second.position() * data.local_frame2,
    ];
    let [q1, q2] = frames.map(|f| mquat(f.rotation));
    let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| q1.rotate(a));
    let apart = m3(frames[1].translation - frames[0].translation);
    let (locked, coupled) = (data.locked_axes.bits(), data.coupled_axes.bits());
    let has = |mask: u8, way: usize| mask & (1 << way) != 0;
    // The first body is pushed where the second has the joint, but for how far they are apart along what is locked.
    let slack: Vec3 = (0..3)
        .filter(|i| has(locked, *i))
        .map(|i| axes[i] * axes[i].dot(apart))
        .fold(Vec3::ZERO, |a, b| a + b);
    let at = m3(frames[1].translation);
    let arms = [
        at - slack - m3(props[0].world_com),
        at - m3(props[1].world_com),
    ];
    let push = |along: Vec3, impulse: f32, is_taken_out: bool| Way {
        along,
        turns: arms.map(|arm| arm.cross(along)),
        impulse,
        is_taken_out,
    };
    let twist = |about: Vec3, impulse: f32, is_taken_out: bool| Way {
        along: Vec3::ZERO,
        turns: [about; 2],
        impulse,
        is_taken_out,
    };

    let mut sum = none;
    let mut add = |way: &Way| {
        let push = way.along * way.impulse;
        sum[0] += push;
        sum[1] += way.turns[1] * way.impulse - arms[1].cross(push);
    };
    // Drives are apart from the rest, and none is taken out of another: each has a greatest push.
    let driven = data.motor_axes.bits() & !locked;
    for i in (0..3).filter(|i| has(driven, *i)) {
        add(&push(axes[i], data.motors[i].impulse, false));
    }
    for i in (3..6).filter(|i| has(driven, *i)) {
        add(&twist(axes[i - 3], data.motors[i].impulse, false));
    }

    // In the backend's order: what is locked, then the limits, of angles before those of places.
    let mut ways = [push(Vec3::ZERO, 0.0, false); 12];
    let mut count = 0;
    let mut put = |way: Way| {
        ways[count] = way;
        count += 1;
    };
    let rows = turn_rows(q1, q2);
    for i in (3..6).filter(|i| has(locked, *i)) {
        put(twist(rows[i - 3], joint.impulses[i], true));
    }
    for i in (0..3).filter(|i| has(locked, *i)) {
        put(push(axes[i], joint.impulses[i], true));
    }
    let limited = data.limit_axes.bits() & !locked & !coupled;
    for i in (3..6).filter(|i| has(limited, *i)) {
        put(twist(axes[i - 3], data.limits[i].impulse, false));
    }
    for i in (0..3).filter(|i| has(limited, *i)) {
        put(push(axes[i], data.limits[i].impulse, false));
    }
    // A rope: all three ways as one, along the line between its ends.
    if has(coupled & data.limit_axes.bits(), 0) {
        put(push(
            apart.normalize_or_zero(),
            data.limits[0].impulse,
            false,
        ));
    }

    let ways = &mut ways[..count];
    for i in 0..ways.len() {
        let (before, after) = ways.split_at_mut(i + 1);
        let way = &before[i];
        let own = give.between(way, way);
        if way.is_taken_out && own > 0.0 {
            for other in after {
                let part = give.between(way, other) / own;
                other.along -= way.along * part;
                other.turns[0] -= way.turns[0] * part;
                other.turns[1] -= way.turns[1] * part;
            }
        }
        add(way);
    }
    // The backend's impulses are those on the first body.
    sum.map(|v| -v * substeps as f32)
}

#[cfg(test)]
mod tests {
    use euc_kernel::JobSystem;
    use euc_math::{DVec3, Rng, StreamId, Transform, WorldPos};

    use super::super::*;
    use super::load;
    use crate::types::{AxisDrive, AxisMotion, D6Desc};

    /// Over a short tick of one substep a joint's load is what its second body's momentum changed by, for every kind of joint,
    /// at rest and awhirl, at its limits, driven, and between two that move.
    #[test]
    fn a_load_is_what_moves_the_body() {
        const DT: f64 = 1.0 / 600.0;
        let jobs = JobSystem::new(0);
        let mut rng = Rng::stream(63, StreamId(1));
        let mut any = |most: f32| {
            let mut one = || (rng.f32() * 2.0 - 1.0) * most;
            Vec3::new(one(), one(), one())
        };
        let mut felt = [0; 8];
        for round in 0..240 {
            let which = round % 8;
            let axis = any(1.0).normalize_or_zero();
            let swing = [-0.2, 0.3];
            let kind = match which {
                0 => JointKind::Fixed,
                1 => JointKind::Revolute { axis, limits: None },
                2 => JointKind::Revolute {
                    axis,
                    limits: Some(swing),
                },
                3 => JointKind::Prismatic {
                    axis,
                    limits: Some([-0.05, 0.05]),
                },
                4 => JointKind::Spherical,
                5 => JointKind::SphericalLimited {
                    twist: swing,
                    swing_y: swing,
                    swing_z: swing,
                },
                6 => JointKind::Distance { max: 0.1 },
                _ => {
                    let limited = AxisMotion::Limited {
                        lo: -0.02,
                        hi: 0.03,
                        stiffness_hz: 0.0,
                        damping: 0.0,
                    };
                    let spring = AxisDrive {
                        stiffness: 300.0,
                        damping: 20.0,
                        max_force: Some(15.0),
                    };
                    JointKind::D6(Box::new(D6Desc {
                        linear: [limited, AxisMotion::Locked, AxisMotion::Free],
                        angular: [AxisMotion::Free, AxisMotion::Locked, AxisMotion::Locked],
                        drive: Some(JointDrive {
                            linear: [spring; 3],
                            angular: [spring; 3],
                            angular_velocity: Vec3::X * 3.0,
                            ..JointDrive::default()
                        }),
                    }))
                }
            };
            let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                deterministic: false,
                substeps: 1,
                // It is the backend's load that is read.
                in_house_detection: false,
                in_house_step: false,
                ..PhysicsWorldDesc::default()
            })
            .unwrap();
            let mut body = |w: &mut PhysicsWorld, place: Vec3, mass: f32| {
                let p = WorldPos(DVec3::new(place.x.into(), place.y.into(), place.z.into()));
                // A hinge's and a slider's axis is the same in both bodies' own frames.
                let turn = if (1..=3).contains(&which) {
                    Vec3::ZERO
                } else {
                    any(1.0)
                };
                let b = w
                    .create_body(&BodyDesc {
                        rotation: Quat::from_axis_angle(turn.normalize_or_zero(), turn.length()),
                        linear_velocity: any(1.0),
                        angular_velocity: any(4.0),
                        mass: MassProps::Explicit {
                            mass,
                            center_of_mass: Vec3::ZERO,
                            inertia: Vec3::ONE * (0.1 * mass),
                        },
                        ..BodyDesc::dynamic(p)
                    })
                    .unwrap();
                w.attach_collider(b, &ColliderDesc::new(ShapeRef::sphere(0.01)))
                    .unwrap();
                b
            };
            let first = body(&mut w, Vec3::ZERO, 3.0);
            let second = body(&mut w, Vec3::X, 2.0);
            // Of one and the same place and turn in both.
            let turn = |w: &PhysicsWorld, b| w.body_pose(b).unwrap().1;
            let frame = |w: &PhysicsWorld, b, from: Vec3| {
                let back = turn(w, b).inverse();
                Transform {
                    translation: back.rotate(Vec3::new(0.5, 0.2, -0.1) - from),
                    rotation: back,
                    ..Transform::IDENTITY
                }
            };
            let joint = w
                .create_joint(&JointDesc {
                    frame_a: frame(&w, first, Vec3::ZERO),
                    frame_b: frame(&w, second, Vec3::X),
                    ..JointDesc::new(first, Some(second), kind)
                })
                .unwrap();
            if which == 4 {
                let spring = AxisDrive {
                    stiffness: 40.0,
                    damping: 2.0,
                    max_force: None,
                };
                let drive = JointDrive {
                    angular: [spring; 3],
                    ..JointDrive::default()
                };
                w.set_joint_drive(joint, Some(&drive)).unwrap();
            }
            for tick in 0..160 {
                let before = w.body_velocity(second).unwrap();
                w.step(&jobs, DT);
                let after = w.body_velocity(second).unwrap();
                let joint = w.state.impulse_joints.get(raw_joint(joint)).unwrap();
                let [push, twist] = load(joint, &w.state.bodies, 1);
                let gave = (after.0 - before.0 + Vec3::Y * (9.81 * DT as f32)) * 2.0;
                let rb = w.state.bodies.get(raw_body(second)).unwrap();
                let arm = m3(rb.position().rotation * joint.data.local_frame2.translation);
                let turned = (after.1 - before.1) * 0.2;
                let off = [push - gave, twist + arm.cross(push) - turned].map(Vec3::length);
                // The ways are made of where the bodies are after the tick, the backend's of where they were before.
                let near = 1e-3 + 0.04 * (gave.length() + turned.length());
                assert!(
                    off[0] < near && off[1] < near,
                    "{round} {tick}: {off:?} of {gave:?} {turned:?}"
                );
                felt[which] += usize::from(gave.length() > 0.005);
            }
        }
        assert!(felt.iter().all(|n| *n > 100), "{felt:?}");
    }
}
