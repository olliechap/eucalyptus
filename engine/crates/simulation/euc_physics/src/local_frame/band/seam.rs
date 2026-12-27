//! PHYS-48: a capsule's core inside a static solid that stands flush with another.
//!
//! Each collider's own answer is the least push out of it alone, which at a seam may lead into its neighbour.
//! Here a push that does takes the neighbour in, and the axis that clears both by the least travel is found, until
//! nothing is in the way. As for the parts of one compound, all is in `f64` with the capsule's centre as origin.
//!
//! One that is in the way is one that begins where the push ends, or that the core is in there and goes deeper into
//! if it is pushed on. Two that are flush may be a rounding apart, with the core in the gap. A floor that the core is in as well as in a wall is not: each is left by its own short push, where no single axis
//! clears both by less than the height of the wall. So one collider alone, and colliders that are not in each other's way, keep
//! their own answers, bit for bit. Sheets, and solids that the band does not cover, are left out (PHYS-50).

use rapier3d::math::{Pose, Vector};
use rapier3d::parry::shape::{Capsule, Shape};

use super::{
    dot, least_push, moved, parts_of, pushed, rotate, scale, Frame, Parts, Scratch, Solid,
    MAX_ROUNDS, SCRATCH,
};
use crate::ColliderHandle;

/// A collider, and which part of it in a static batch.
pub(crate) type Owner = Option<(ColliderHandle, u32)>;

/// How far apart two colliders may be and still be flush (metres): 500 m out a pose is rounded to 0.03 mm.
pub(crate) const FLUSH: f64 = 1e-4;

/// How much farther a push is tried, to see whether it goes on into a neighbour (metres).
const FARTHER: f64 = 1e-3;

/// What was found, kept in the band's scratch between queries.
#[derive(Default)]
pub(crate) struct Seams {
    /// The surface distance and normal out of several colliders at once, and the deepest of them.
    pub pushes: Vec<(f32, Vector, ColliderHandle)>,
    /// Those that the pushes are out of.
    pub taken: Vec<Owner>,
}

/// The pushes out of the static colliders that the core is in and that are in each other's way. The caller gives the lists
/// back with [`Seams::keep`], for what it does between them asks the band again.
pub(crate) fn pushes<'a>(
    at: &Pose,
    capsule: &Capsule,
    prediction: f32,
    statics: impl Iterator<Item = ((ColliderHandle, u32), &'a Pose, &'a dyn Shape)>,
) -> Seams {
    let mut scratch = SCRATCH.with(std::cell::Cell::take);
    find(at, capsule, prediction, statics, &mut scratch);
    let seams = std::mem::take(&mut scratch.seams);
    SCRATCH.with(|c| c.set(scratch));
    seams
}

impl Seams {
    /// Puts the lists back in the thread's scratch, so that the next ones need no memory.
    pub(crate) fn keep(self) {
        let mut scratch = SCRATCH.with(std::cell::Cell::take);
        scratch.seams = self;
        SCRATCH.with(|c| c.set(scratch));
    }
}

fn find<'a>(
    at: &Pose,
    capsule: &Capsule,
    prediction: f32,
    statics: impl Iterator<Item = ((ColliderHandle, u32), &'a Pose, &'a dyn Shape)>,
    scratch: &mut Scratch,
) {
    scratch.clear();
    scratch.seams.pushes.clear();
    scratch.seams.taken.clear();
    for (owner, pose, shape) in statics {
        if shape.as_trimesh().is_some()
            || shape.as_heightfield().is_some()
            || shape.as_triangle().is_some()
        {
            continue;
        }
        let first = scratch.live;
        let frame = Frame::new(at, capsule, pose);
        if parts_of(&frame, capsule, shape, prediction, scratch) != Some(Parts::Solids) {
            scratch.live = first;
            continue;
        }
        // From the shape's axes to the world's.
        for solid in &mut scratch.solids[first..scratch.live] {
            solid.owner = Some(owner);
            let lists = [&mut solid.pts, &mut solid.faces, &mut solid.edges];
            for v in lists.into_iter().flatten() {
                *v = rotate(pose.rotation, *v, false);
            }
        }
    }
    let Scratch {
        solids,
        live,
        axes,
        probe,
        inside,
        joined,
        seams,
        ..
    } = scratch;
    let solids = &mut solids[..*live];
    // The tree gives them in an order of its own.
    solids.sort_unstable_by_key(|s| (s.owner, s.index));
    let solids = &*solids;
    let here = Pose::from_translation(at.translation);
    let world = Frame::new(at, capsule, &Pose::IDENTITY);
    let mut next = 0;
    while next < solids.len() {
        let owner = solids[next].owner;
        let own = next..next
            + solids[next..]
                .iter()
                .take_while(|s| s.owner == owner)
                .count();
        next = own.end;
        if seams.taken.contains(&owner) {
            continue;
        }
        inside.clear();
        inside.extend(own.filter(|i| solids[*i].separation(world.seg, probe) < FLUSH));
        if inside.is_empty() {
            continue;
        }
        let mut best = None;
        for _ in 0..MAX_ROUNDS {
            best = least_push(solids, inside, world.seg, axes);
            let Some((n, t, deepest)) = best else {
                break;
            };
            joined.clear();
            let front = dot(n, world.seg[0]).max(dot(n, world.seg[1]));
            let border = solids[deepest].round;
            let mut is_in_the_way = |s: &Solid| {
                // Two round ones touch with their borders.
                let t = t + border + s.round;
                let [near, far] =
                    [t, t + FARTHER].map(|t| s.separation(moved(world.seg, n, t), probe));
                let begins = -s.support(scale(n, -1.0));
                let is_entered = far < near - 0.5 * FARTHER || begins > front + t - FLUSH;
                near.max(far) < FLUSH && is_entered
            };
            joined.extend(
                (0..solids.len()).filter(|i| !inside.contains(i) && is_in_the_way(&solids[*i])),
            );
            if joined.is_empty() {
                break;
            }
            inside.extend_from_slice(joined);
        }
        let is_alone = inside.iter().all(|i| solids[*i].owner == owner);
        let Some((n, t, deepest)) = best.filter(|_| !is_alone) else {
            continue;
        };
        let deepest = &solids[deepest];
        let r = f64::from(capsule.radius);
        let push = pushed(
            &here,
            &Pose::IDENTITY,
            &world,
            r,
            (n, t),
            deepest.round,
            deepest.index,
        );
        if let (Some(push), Some((collider, _))) = (push, deepest.owner) {
            seams.pushes.push((push.dist, push.normal2, collider));
            for i in inside.iter() {
                if !seams.taken.contains(&solids[*i].owner) {
                    seams.taken.push(solids[*i].owner);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_kernel::JobSystem;
    use euc_math::{DVec3, Quat, Vec3, WorldPos};

    use rapier3d::parry::shape::SharedShape;

    use super::*;
    use crate::query::PushSource;
    use crate::{
        move_and_slide, BodyDesc, CharacterShape, ColliderDesc, MoveSettings, PhysicsWorld,
        PhysicsWorldDesc, PreparedStaticBatch, QueryFilter, ShapeRef,
    };

    const SHAPE: CharacterShape = CharacterShape {
        radius: 0.35,
        half_height: 0.55,
        skin: 0.02,
    };
    /// How deep the core is, in metres.
    const SUNK: [f32; 5] = [1e-5, 1e-3, 0.01, 0.05, 0.165];
    /// How far from the seam it stands.
    const ASIDE: [f32; 7] = [-0.02, -1e-3, -1e-5, 0.0, 1e-5, 1e-3, 0.02];

    type Found = Vec<(f32, Vector, ColliderHandle, PushSource)>;

    /// Boxes about a place `far` out, turned about it by `yaw`: where each is from there, half its size, and whether it is kinematic.
    struct Yard {
        world: PhysicsWorld,
        far: f64,
        turn: Quat,
        boxes: Vec<ColliderHandle>,
    }

    impl Yard {
        fn new(far: f64, yaw: f32, boxes: &[([f32; 3], [f32; 3], bool)]) -> Yard {
            Yard::of(far, yaw, boxes, false)
        }

        /// Every other one is a hull of its corners if `has_hulls`.
        fn of(far: f64, yaw: f32, boxes: &[([f32; 3], [f32; 3], bool)], has_hulls: bool) -> Yard {
            let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
            let turn = Quat::from_axis_angle(Vec3::Y, yaw);
            let mut yard = Yard {
                far,
                turn,
                boxes: Vec::new(),
                world: PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap(),
            };
            for (place, half, is_kinematic) in boxes {
                let at = yard.at(*place);
                let desc = match is_kinematic {
                    true => BodyDesc::kinematic(at),
                    false => BodyDesc::fixed(at),
                };
                let body = BodyDesc {
                    rotation: turn,
                    ..desc
                };
                let b = world.create_body(&body).unwrap();
                let [x, y, z] = *half;
                let shape = if yard.boxes.len() % 2 == 1 && has_hulls {
                    let side = |i: u32, h: f32| if i == 0 { -h } else { h };
                    let corner = |i: u32| Vec3::new(side(i & 1, x), side(i & 2, y), side(i & 4, z));
                    ShapeRef::ConvexHull {
                        points: (0..8).map(corner).collect(),
                    }
                } else {
                    ShapeRef::cuboid(Vec3::new(x, y, z))
                };
                yard.boxes
                    .push(world.attach_collider(b, &ColliderDesc::new(shape)).unwrap());
            }
            world.step(&JobSystem::new(0), 1.0 / 60.0);
            yard.world = world;
            yard
        }

        fn at(&self, place: [f32; 3]) -> WorldPos {
            let out = WorldPos(DVec3::new(self.far, 0.0, self.far));
            out.offset(self.turn.rotate(Vec3::new(place[0], place[1], place[2])))
        }

        /// What depenetration finds with the foot of the core at `foot`, normals as the boxes have them.
        fn contacts(&self, foot: [f32; 3]) -> Found {
            let [x, y, z] = foot;
            let query = self.world.query();
            let at = Pose::from_translation(query.local(self.at([x, y + SHAPE.half_height, z])));
            let mut out = Vec::new();
            let inner = Capsule::new_y(SHAPE.half_height, SHAPE.radius - SHAPE.skin);
            query.contacts_local(&inner, &at, 0.04, &QueryFilter::default(), &mut out);
            for c in &mut out {
                c.1 = crate::convert::v3(self.turn.inverse().rotate(crate::convert::m3(c.1)));
            }
            out
        }

        /// How far one with the foot of its core there goes, as the boxes have it, in a few ticks in which it stands still.
        fn leaves(&self, foot: [f32; 3]) -> Vec3 {
            let start = self.at([foot[0], foot[1] - SHAPE.radius, foot[2]]);
            let mut at = start;
            for _ in 0..4 {
                let query = self.world.query();
                let filter = QueryFilter::default();
                let settings = MoveSettings::default();
                at = move_and_slide(&query, &SHAPE, at, Vec3::ZERO, &settings, &filter).position;
            }
            self.turn.inverse().rotate(at.relative_to(start))
        }
    }

    /// Two slabs beside each other along x, and the same along z.
    fn slabs(is_along_z: bool, is_kinematic: bool) -> [([f32; 3], [f32; 3], bool); 2] {
        [-2.0, 2.0].map(|x| {
            let place = if is_along_z {
                [0.0, -0.5, x]
            } else {
                [x, -0.5, 0.0]
            };
            (place, [2.0, 0.5, 2.0], is_kinematic && x > 0.0)
        })
    }

    /// D31: a core that has sunk in where two boxes meet leaves by their tops, never into the one beside.
    #[test]
    fn two_flush_boxes_are_left_by_their_top() {
        for (far, yaw) in [(0.0, 0.0), (500.0, 0.0), (0.0, 0.3), (500.0, 0.3)] {
            for is_along_z in [false, true] {
                let yard = Yard::new(far, yaw, &slabs(is_along_z, false));
                for (sunk, aside) in SUNK.iter().flat_map(|s| ASIDE.map(|a| (*s, a))) {
                    let foot = match is_along_z {
                        true => [0.3, -sunk, aside],
                        false => [aside, -sunk, 0.3],
                    };
                    let what = format!("{far} {yaw} {is_along_z} {sunk} {aside}");
                    let found = yard.contacts(foot);
                    assert!(found[0].1.y > 0.9999, "{what}: {found:?}");
                    let off = found[0].0 + sunk + 0.33;
                    assert!(off.abs() < 1e-5 + far as f32 * 1e-7, "{what}: {off}");
                    let went = yard.leaves(foot);
                    let is_up = (went.y - sunk - 0.35).abs() < 0.03 && went.x.hypot(went.z) < 1e-3;
                    assert!(is_up, "{what}: {went:?}");
                }
            }
        }
    }

    /// Only one of the two has the core in it, and its own push goes into the other.
    #[test]
    fn a_push_into_the_next_box_takes_both() {
        for far in [0.0, 500.0] {
            for is_along_z in [false, true] {
                let yard = Yard::new(far, 0.0, &slabs(is_along_z, false));
                let foot = match is_along_z {
                    true => [0.3, -0.1, -0.01],
                    false => [-0.01, -0.1, 0.3],
                };
                let found = yard.contacts(foot);
                assert_eq!(found.len(), 1, "{far}: {found:?}");
                assert!(found[0].1.y > 0.9999 && (found[0].0 + 0.43).abs() < 1e-4);
            }
        }
    }

    /// One slab, and two that share its end and each other's side: all three meet in the core.
    #[test]
    fn where_three_boxes_meet_the_top_is_left_too() {
        for far in [0.0, 500.0] {
            let yard = Yard::new(
                far,
                0.0,
                &[
                    ([-2.0, -0.5, 0.0], [2.0, 0.5, 4.0], false),
                    ([2.0, -0.5, 2.0], [2.0, 0.5, 2.0], false),
                    ([2.0, -0.5, -2.0], [2.0, 0.5, 2.0], false),
                ],
            );
            for (x, z) in ASIDE.iter().flat_map(|x| ASIDE.map(|z| (*x, z))) {
                for sunk in SUNK {
                    let went = yard.leaves([x, -sunk, z]);
                    let is_up = (went.y - sunk - 0.35).abs() < 0.03 && went.x.hypot(went.z) < 1e-3;
                    assert!(is_up, "{far} {sunk} {x} {z}: {went:?}");
                }
            }
        }
    }

    /// Two lengths of one wall, 3 m high, whose ends meet: the core leaves by the side that it is nearer to.
    #[test]
    fn a_wall_of_two_is_left_by_its_side() {
        let half = [2.0, 1.5, 0.2];
        for far in [0.0, 500.0] {
            let yard = Yard::new(
                far,
                0.4,
                &[
                    ([-2.0, 1.5, 0.0], half, false),
                    ([2.0, 1.5, 0.0], half, false),
                ],
            );
            for (x, z) in ASIDE
                .iter()
                .flat_map(|x| [-0.19, -0.05, 0.05, 0.19].map(|z| (*x, z)))
            {
                let went = yard.leaves([x, 0.8, z]);
                let is_out = (z + went.z) * z.signum() > 0.54;
                assert!(is_out && went.x.abs() < 1e-3, "{far} {x} {z}: {went:?}");
            }
        }
    }

    /// What is not in the way of another's push keeps the answer that it gives alone, bit for bit: one box, a wall on a floor,
    /// and a kinematic box beside a static one.
    #[test]
    fn what_is_not_in_the_way_keeps_its_answer() {
        let slab = ([0.0, -0.5, 0.0], [2.0, 0.5, 2.0], false);
        let wall = ([1.0, 1.0, 0.0], [0.5, 1.5, 2.0], false);
        let [here, moving] = slabs(false, true);
        for (boxes, foot) in [
            (vec![slab], [0.1, -0.1, 0.1]),
            (vec![slab, wall], [0.51, -0.01, 0.1]),
            (vec![slab, wall], [0.6, -0.15, 0.1]),
            (vec![here, moving], [-0.01, -0.1, 0.3]),
            (vec![here, moving], [0.01, -0.1, 0.3]),
        ] {
            for far in [0.0, 500.0] {
                let both = Yard::new(far, 0.0, &boxes);
                let mut each: Vec<_> = boxes
                    .iter()
                    .flat_map(|b| Yard::new(far, 0.0, &[*b]).contacts(foot))
                    .map(|c| (c.0, c.1))
                    .collect();
                each.sort_by(|a, b| a.0.total_cmp(&b.0));
                let found: Vec<_> = both.contacts(foot).iter().map(|c| (c.0, c.1)).collect();
                assert_eq!(found, each, "{far} {foot:?}");
            }
        }
        // The wall and the floor are both left, by a push each.
        let went = Yard::new(0.0, 0.0, &[slab, wall]).leaves([0.51, -0.01, 0.1]);
        assert!(
            (went.x + 0.36).abs() < 0.03 && (went.y - 0.36).abs() < 0.03,
            "{went:?}"
        );
    }

    /// Floors of 9 boxes and hulls of boxes, of random sizes and turned at random, each beside the next: a core that is
    /// nearer to the top than to the outer edge leaves by the top.
    #[test]
    fn floors_of_random_tiles_are_left_by_their_top() {
        let mut state = 1u64;
        let mut dice = |lo: f32, hi: f32| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            lo + (hi - lo) * ((state >> 40) as f32 / (1u64 << 24) as f32)
        };
        let count = if cfg!(debug_assertions) { 20 } else { 400 };
        for floor in 0..count {
            let far = [0.0, 500.0][floor % 2];
            let lines = [0, 1].map(|_| {
                let mut at = -dice(1.0, 2.0);
                [0; 4].map(|_| {
                    let line = at;
                    at += dice(0.3, 1.5);
                    line
                })
            });
            let boxes: Vec<_> = (0..9)
                .map(|i| {
                    let [x, z] =
                        [(0, i / 3), (1, i % 3)].map(|(k, i)| [lines[k][i], lines[k][i + 1]]);
                    let middle = |a: [f32; 2]| (a[0] + a[1]) * 0.5;
                    let half = |a: [f32; 2]| (a[1] - a[0]) * 0.5;
                    ([middle(x), -0.5, middle(z)], [half(x), 0.5, half(z)], false)
                })
                .collect();
            let yard = Yard::of(far, dice(0.0, 6.0), &boxes, true);
            for _ in 0..50 {
                let [x, z] = [0, 1].map(|k| {
                    let at =
                        lines[k][1 + dice(0.0, 2.0) as usize] + dice(-0.02, 0.02) * dice(0.0, 1.0);
                    at.clamp(lines[k][0] + 0.2, lines[k][3] - 0.2)
                });
                let sunk = 0.165 * dice(0.0, 1.0).powi(3);
                let went = yard.leaves([x, -sunk, z]);
                let is_up = (went.y - sunk - 0.35).abs() < 0.03 && went.x.hypot(went.z) < 1e-3;
                assert!(is_up, "{floor} {x} {z} {sunk}: {went:?}");
            }
        }
    }

    /// Boxes with round edges touch with their borders, and the core is between what they are round about.
    #[test]
    fn round_boxes_that_touch_are_left_by_their_top() {
        let shape = SharedShape::round_cuboid(1.9, 0.4, 1.9, 0.1);
        let capsule = Capsule::new_y(0.55, 0.33);
        for (x, sunk) in [-0.13, -0.101, 0.101, 0.13]
            .iter()
            .flat_map(|x| [0.1, 0.16].map(|s| (*x, s)))
        {
            let at = Pose::from_translation(Vector::new(x, 0.45 - sunk, 0.3));
            let poses = [-2.0, 2.0].map(|x| Pose::from_translation(Vector::new(x, -0.5, 0.0)));
            let owner = |i: usize| (ColliderHandle::from_bits(i as u64), 0);
            let statics = [0, 1].map(|i| (owner(i), &poses[i], &*shape));
            let found = pushes(&at, &capsule, 0.04, statics.into_iter());
            assert_eq!(found.taken.len(), 2);
            let found = found.pushes;
            assert!(
                matches!(found[..], [(_, n, _)] if n.y > 0.9999),
                "{x} {sunk}: {found:?}"
            );
        }
    }

    /// The parts of a static batch are colliders apart, though they have one handle.
    #[test]
    fn parts_of_a_batch_are_left_together() {
        let part = |x: f32| crate::StaticBatchPart {
            shape: crate::PartShape::Cuboid([2.0, 0.5, 2.0]),
            translation: [x, -0.5, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 0,
            layer: 0,
            user_tag: 0,
        };
        let data = crate::StaticBatchData {
            origin: [0.0; 3],
            shapes: Vec::new(),
            parts: vec![part(-2.0), part(2.0)],
        };
        let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
        let mut yard = Yard::new(0.0, 0.0, &[]);
        yard.world.insert_static_batch(&batch).unwrap();
        for x in ASIDE {
            let went = yard.leaves([x, -0.1, 0.3]);
            assert!(went.y > 0.44 && went.x.abs() < 1e-3, "{x}: {went:?}");
        }
    }
}
