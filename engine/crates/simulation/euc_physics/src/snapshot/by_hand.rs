//! `MPSN` version 3 written out by hand, field by field, as `tests/snapshots.rs` has version 1. A change to a byte of what the
//! step keeps raises [`kept::NUMBER`]; the rest does not change.

use euc_math::{DVec3, Quat, Vec3, WorldPos};

use super::kept::{Kept, KeptBody, KeptJoint, KeptPair, KeptPatch};
use super::{kept, read_into, write_into, BodyMove, BodyState, BodyStates, BLANK};
use crate::narrow::{ContactPoint, FeatureId, Patch, PatchPoint};
use crate::region::RegionId;
use crate::solve::{Held, Manifold, Point, Round};
use crate::types::{BodyHandle, BodyKind, ColliderHandle, JointHandle, PhysicsError};

const FIRST: u64 = 1 << 32 | 3;
const LIFT: u64 = 2 << 32 | 7;
const JOINT: u64 = 5 << 32 | 9;

/// Bytes in the order that they are put in.
#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn u8(&mut self, v: &[u8]) {
        self.0.extend_from_slice(v);
    }

    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: &[u32]) {
        v.iter()
            .for_each(|x| self.0.extend_from_slice(&x.to_le_bytes()));
    }

    fn u64(&mut self, v: &[u64]) {
        v.iter()
            .for_each(|x| self.0.extend_from_slice(&x.to_le_bytes()));
    }

    fn f32(&mut self, v: &[f32]) {
        v.iter()
            .for_each(|x| self.0.extend_from_slice(&x.to_le_bytes()));
    }
}

/// All that comes before what the step keeps: a body that sleeps on a joint and touches a kinematic one, which moved.
fn bodies(is_regioned: bool) -> Vec<u8> {
    let mut b = Bytes::default();
    b.u8(b"MPSN");
    b.u16(3);
    b.u64(&[0xfeed, 42]); // layout, tick
    b.u32(&[2, 1]); // bodies, joints
    b.u8(&[u8::from(is_regioned)]);
    b.u64(&[FIRST, LIFT]);
    b.u8(&[0, 1]); // kinds
    if is_regioned {
        b.u32(&[2, (-1i32) as u32, 2, 0]); // regions, x and z of each
    }
    b.f32(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]); // translations
    b.f32(&[0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0]); // rotations
    b.f32(&[0.5, -0.5, 0.25, 0.0, 0.0, 0.0]); // linear velocities
    b.f32(&[0.1, 0.2, 0.3, 0.0, 0.0, 0.0]); // angular velocities
    b.u8(&[1, 0]); // sleeping
    b.f32(&[1.5, 0.0]); // sleep timers
    b.f32(&[1.0, 2.0, 3.0, 4.5, 5.0, 6.0]); // kinematic targets
    b.f32(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]); // target rotations
    b.u8(&[0, 1]); // move flags
    for c in [4.0f64, 5.0, 6.0, 4.5, 5.0, 6.0] {
        b.u8(&c.to_le_bytes());
    }
    b.f32(&[0.0, 0.0, 0.0, 1.0]); // the move's turn
    b.u64(&[JOINT]);
    b.u32(&[1]); // what hung
    b.u64(&[JOINT, FIRST]);
    b.0
}

/// What the step keeps: the body, its contact with the other and its joint.
fn memory(is_regioned: bool) -> Vec<u8> {
    let mut b = Bytes::default();
    b.f32(&[0.0025]); // the substep
    b.u32(&[1, 1, 2, 1]); // bodies, pairs, patches, joints
                          // The body.
    b.u64(&[FIRST]);
    b.u8(&[0b010]); // changed, settled, roused
    b.f32(&[0.5, -0.5, 0.25, 0.1, 0.2, 0.3]); // its velocity and turning
    b.f32(&[7.0]); // the last push, squared
    b.f32(&[-3.0, 2.0, 1.5, 4.0, 0.0, -1.0]); // what lasts of the pushes, a second
                                              // The pair.
    b.u32(&if is_regioned {
        [2, (-1i32) as u32]
    } else {
        [0, 0]
    });
    b.u64(&[8, 1 << 32 | 9]); // its colliders
    b.u8(&[0b11110]); // two of the backend's handles, touching, solid, asked
    b.f32(&[0.5, 1.5, 2.5]); // where the second was from the first
    b.f32(&[0.0, 0.0, 1.0, 0.0, 0.02]); // how it was turned, and how far ahead was looked
    b.f32(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]); // both centres
    b.u32(&[2]); // its patches
    for is_round in [true, false] {
        patch(&mut b, is_round);
    }
    // The joint.
    b.u64(&[JOINT]);
    b.u8(&[1]);
    (1..=24u8).for_each(|x| b.f32(&[f32::from(x) * 0.5])); // locks, stops, motors, drag, brake
    b.0
}

fn patch(b: &mut Bytes, is_round: bool) {
    // As it was found.
    b.f32(&[0.0, 1.0, 0.0]);
    b.u8(&[2]);
    for x in [0.25, 0.75] {
        b.f32(&[x, 0.0, 0.5, x, -0.01, 0.5, -0.01]); // on both, and the gap
        b.u32(&[1 << 24 | 5, 3 << 24 | 2, 11, 12]); // features, parts
    }
    // As it was solved.
    b.f32(&[0.0, 1.0, 0.0]);
    b.f32(&[0.6, 0.1, 0.03]); // friction, restitution, twist
    b.f32(&[0.4, 0.0, 0.2]); // the friction's push
    b.u8(&[1]);
    b.u8(&[1]); // which of the points
    b.f32(&[0.75, -0.005, 0.5, -0.01, 3.5]); // its place, gap and impulse
    b.u8(&[u8::from(is_round)]);
    if is_round {
        b.f32(&[0.5, 0.0, 0.0, 0.0]); // a ball's radius, no axis
        b.f32(&[0.3, 1.0, 0.0, 0.0]); // a cylinder's
    }
}

fn whole(number: u16, length: usize, is_regioned: bool) -> Vec<u8> {
    let mut b = Bytes(bodies(is_regioned));
    b.u16(number);
    b.u32(&[length as u32]);
    b.u8(&memory(is_regioned));
    b.0
}

fn states(is_regioned: bool) -> BodyStates {
    let (first, lift, joint) = (
        BodyHandle::from_bits(FIRST),
        BodyHandle::from_bits(LIFT),
        JointHandle::from_bits(JOINT),
    );
    let region = |x, z| match is_regioned {
        true => RegionId { x, z },
        false => RegionId::ZERO,
    };
    let half_turn = Quat {
        x: 0.0,
        y: 1.0,
        z: 0.0,
        w: 0.0,
    };
    let at = |x: f64| WorldPos(DVec3::new(x, 5.0, 6.0));
    let v = Vec3::new;
    let point = |x: f32| PatchPoint {
        point: ContactPoint {
            on_a: v(x, 0.0, 0.5),
            on_b: v(x, -0.01, 0.5),
            gap: -0.01,
            feature: [FeatureId::vertex(5), FeatureId::face(2)],
        },
        parts: [11, 12],
    };
    let mut manifold = Manifold {
        normal: Vec3::Y,
        count: 1,
        friction: 0.6,
        restitution: 0.1,
        twist: 0.03,
        drag: v(0.4, 0.0, 0.2),
        ..Manifold::default()
    };
    manifold.points[0] = Point {
        place: v(0.75, -0.005, 0.5),
        gap: -0.01,
        impulse: 3.5,
        round: [
            Round {
                radius: 0.5,
                axis: Vec3::ZERO,
            },
            Round {
                radius: 0.3,
                axis: Vec3::X,
            },
        ],
        ..Point::default()
    };
    let mut rounds = Vec::new();
    let patch = Patch::new(Vec3::Y, &[point(0.25), point(0.75)]);
    let mut kept = |m: &Manifold| KeptPatch::new(&patch, m, [1, 0, 0, 0], &mut rounds);
    let round = kept(&manifold);
    manifold.points[0].round = Default::default();
    let patches = vec![round, kept(&manifold)];
    let held = |from: u8| std::array::from_fn(|i| f32::from(from + i as u8) * 0.5);
    BodyStates {
        bodies: vec![
            BodyState {
                handle: first,
                translation: v(1.0, 2.0, 3.0),
                linvel: v(0.5, -0.5, 0.25),
                angvel: v(0.1, 0.2, 0.3),
                sleeping: true,
                time_since_can_sleep: 1.5,
                next_translation: v(1.0, 2.0, 3.0),
                region: region(2, -1),
                ..BLANK
            },
            BodyState {
                handle: lift,
                kind: BodyKind::Kinematic,
                translation: v(4.0, 5.0, 6.0),
                rotation: half_turn,
                next_translation: v(4.5, 5.0, 6.0),
                moved: Some(BodyMove {
                    from: at(4.0),
                    to: at(4.5),
                    turn: Quat::IDENTITY,
                }),
                region: region(2, 0),
                ..BLANK
            },
        ],
        joints: vec![joint],
        hung: vec![(joint, first)],
        regioned: is_regioned,
        kept: Some(Kept {
            substep: 0.0025,
            bodies: vec![KeptBody {
                body: first,
                is_changed: false,
                is_settled: true,
                is_roused: false,
                speed: [v(0.5, -0.5, 0.25), v(0.1, 0.2, 0.3)],
                kicked: 7.0,
                steady: [v(-3.0, 2.0, 1.5), v(4.0, 0.0, -1.0)],
            }],
            pairs: vec![KeptPair {
                region: region(2, -1),
                colliders: [8, 1 << 32 | 9].map(ColliderHandle::from_bits),
                is_inner: [false, true],
                is_touching: true,
                is_solid: true,
                asked: Some((
                    [0.5, 1.5, 2.5],
                    Quat {
                        x: 0.0,
                        y: 0.0,
                        z: 1.0,
                        w: 0.0,
                    },
                    0.02,
                )),
                centres: [v(1.0, 2.0, 3.0), v(4.0, 5.0, 6.0)],
                patches: 2,
            }],
            patches,
            rounds,
            joints: vec![KeptJoint {
                joint,
                hold: Some(Held {
                    locks: held(1),
                    stops: held(7),
                    motors: held(13),
                    drag: v(9.5, 10.0, 10.5),
                    brake: v(11.0, 11.5, 12.0),
                }),
            }],
        }),
    }
}

/// If this fails, what the step keeps is laid out otherwise: raise [`kept::NUMBER`] and write the new layout here.
#[test]
fn version_3_is_unchanged() {
    assert_eq!(kept::NUMBER, 3);
    for is_regioned in [false, true] {
        let bytes = whole(3, memory(is_regioned).len(), is_regioned);
        let states = states(is_regioned);
        let mut written = vec![0xaa];
        write_into(0xfeed, 42, &states, &mut written);
        assert_eq!(written[1..], bytes);
        let mut read = BodyStates::default();
        let header = read_into(&bytes, &mut read).unwrap();
        assert_eq!((header.layout, header.tick), (0xfeed, 42));
        assert_eq!(read, states);
        // Every cut is refused, never a panic.
        for cut in 0..bytes.len() {
            assert!(read_into(&bytes[..cut], &mut read).is_err());
        }
    }
}

#[test]
fn another_memory_of_the_step_is_refused() {
    let length = memory(true).len();
    let read = |bytes: &[u8]| read_into(bytes, &mut BodyStates::default()).map(|h| h.tick);
    for number in [0, 1, 2, 4, u16::MAX] {
        let refused = read(&whole(number, length, true));
        assert!(matches!(refused, Err(PhysicsError::SnapshotMismatch)));
    }
    for wrong in [0, length - 1, length + 1, u32::MAX as usize] {
        let refused = read(&whole(3, wrong, true));
        assert!(matches!(refused, Err(PhysicsError::SnapshotCorrupt(_))));
    }
    let mut longer = whole(3, length + 1, true);
    longer.push(0);
    let refused = read(&longer);
    assert!(matches!(refused, Err(PhysicsError::SnapshotCorrupt(_))));
}
