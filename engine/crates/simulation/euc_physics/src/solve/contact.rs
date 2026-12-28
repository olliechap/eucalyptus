//! Where two bodies touch, as the caller has it.

use euc_math::Vec3;

/// One point of a [`Manifold`].
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Point {
    /// Halfway between the two surfaces, from the region's origin.
    pub place: Vec3,
    /// How far apart they are there along the normal, negative where they overlap.
    pub gap: f32,
    /// What is round about each body here.
    pub round: [Round; 2],
    /// How hard the bodies push on each other here, in newton seconds a substep: last tick's in and this one's out.
    pub impulse: f32,
    /// All that was pushed here this tick, in newton seconds. Out only.
    pub total: f32,
}

/// Why a contact stays where it is while its body rolls: a ball's stays under its centre, and one on the side or the
/// rim of a cylinder under the axis.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Round {
    /// How far from the surface the point is that turns with the body: the radius of a ball or a capsule, or of a
    /// cylinder on its side or its rim, and 0 for corners, edges and faces.
    pub radius: f32,
    /// The unit direction of a cylinder's axis as the tick begins, or zero for what is round every way.
    pub axis: Vec3,
}

/// A flat patch in which two bodies touch, or may within the tick.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Manifold {
    /// Which of the bodies.
    pub bodies: [u32; 2],
    /// The unit direction from the first to the second.
    pub normal: Vec3,
    pub points: [Point; 4],
    /// How many of `points` there are.
    pub count: usize,
    pub friction: f32,
    /// The share of the speed they meet at that they part with.
    pub restitution: f32,
    /// How much what rolls here is braked, as [`super::Settings::roll_brake`].
    pub roll: f32,
    /// The friction on the second body, in newton seconds a substep, and its twist about the normal. Last
    /// tick's in and this one's out.
    pub drag: Vec3,
    pub twist: f32,
}
