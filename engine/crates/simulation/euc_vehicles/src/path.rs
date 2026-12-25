//! The path a Kinematic vehicle follows.

use euc_ecs::Component;
use euc_math::{DVec3, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::VehicleError;

/// The least that two points in a row lie apart along the ground, and the steepest a path climbs.
const LEAST_STEP_M: f32 = 0.01;
const STEEPEST: f32 = 2.0;

/// A line on the road's surface that a [`crate::Fidelity::Kinematic`] vehicle follows with its
/// front and rear axles, and how far along it is. Traffic builds it from its lanes.
///
/// A vehicle with a body does not follow it, and does not move [`Self::travelled_m`]:
/// [`crate::VehicleLod`] finds the vehicle's place on the path again when it gives the body up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Stored")]
pub struct KinematicPath {
    /// The speed along the path. It may change on any tick.
    pub speed_mps: f32,
    points: Vec<[f64; 3]>,
    /// The length of the whole path, and from its first point to the front axle.
    length_m: f32,
    travelled_m: f32,
    /// The segment the front axle is on, and the length of the path before it.
    segment: u32,
    before_m: f32,
}

impl Component for KinematicPath {}

/// A path as it was written, from which a [`KinematicPath`] is made once it makes sense.
#[derive(Deserialize)]
#[serde(rename = "KinematicPath")]
struct Stored {
    speed_mps: f32,
    points: Vec<[f64; 3]>,
    length_m: f32,
    travelled_m: f32,
    segment: u32,
    before_m: f32,
}

impl TryFrom<Stored> for KinematicPath {
    type Error = VehicleError;

    fn try_from(stored: Stored) -> Result<Self, VehicleError> {
        let points: Vec<WorldPos> = stored.points.iter().map(|p| world(*p)).collect();
        // The speed is anyone's to set, so what it was does not make the path wrong.
        Self::new(&points, 0.0)?;
        // They are sums that were rounded on the way, so they are not worked out again.
        let sums = [stored.length_m, stored.travelled_m, stored.before_m];
        if !sums.iter().all(|x| x.is_finite())
            || !(0.0..=stored.length_m).contains(&stored.travelled_m)
            || stored.segment as usize + 1 >= points.len()
        {
            return Err(VehicleError::InvalidPath("its place on it is not one"));
        }
        Ok(Self {
            speed_mps: stored.speed_mps,
            points: stored.points,
            length_m: stored.length_m,
            travelled_m: stored.travelled_m,
            segment: stored.segment,
            before_m: stored.before_m,
        })
    }
}

impl KinematicPath {
    /// A path along `points`, with the front axle on the first. Refuses fewer than two points, one
    /// that is not a number, two in a row less than a centimetre apart on the map, a climb steeper
    /// than 2 in 1, and a speed that is negative or not a number.
    pub fn new(points: &[WorldPos], speed_mps: f32) -> Result<Self, VehicleError> {
        if points.len() < 2 {
            return Err(VehicleError::InvalidPath("it has fewer than two points"));
        }
        if !(speed_mps >= 0.0 && speed_mps.is_finite()) {
            return Err(VehicleError::InvalidPath("its speed is not one"));
        }
        let mut path = Self {
            speed_mps,
            points: Vec::with_capacity(points.len()),
            length_m: 0.0,
            travelled_m: 0.0,
            segment: 0,
            before_m: 0.0,
        };
        path.extend(points)?;
        Ok(path)
    }

    /// The same path with the front axle `travelled_m` along it, held to its ends. One that is
    /// not a number leaves it where it is.
    pub fn starting_at(mut self, travelled_m: f32) -> Self {
        self.place(travelled_m);
        self
    }

    /// Adds points to the end. The vehicle does not move. Refuses all of them for what
    /// [`Self::new`] refuses.
    pub fn extend(&mut self, points: &[WorldPos]) -> Result<(), VehicleError> {
        let mut last = self.points.last().copied();
        let mut length = self.length_m;
        for point in points {
            let p = point.0;
            if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                return Err(VehicleError::InvalidPath("a point is not a number"));
            }
            if let Some(last) = last {
                let step = point.relative_to(world(last));
                let flat = (step.x * step.x + step.z * step.z).sqrt();
                if !flat.is_finite() || flat < LEAST_STEP_M || step.y.abs() > STEEPEST * flat {
                    return Err(VehicleError::InvalidPath(
                        "two points in a row are too close or too steep",
                    ));
                }
                length += step.length();
            }
            last = Some([p.x, p.y, p.z]);
        }
        self.points
            .extend(points.iter().map(|p| [p.0.x, p.0.y, p.0.z]));
        self.length_m = length;
        Ok(())
    }

    /// Drops the points that lie more than `keep_m` behind the front axle. The vehicle does not
    /// move, and [`Self::travelled_m`] counts from the new first point. Keep the vehicle's wheelbase
    /// at least: its rear axle is on the path too.
    pub fn drop_passed(&mut self, keep_m: f32) {
        let (mut dropped, mut length) = (0, 0.0);
        while dropped < self.segment as usize {
            let next = length + self.segment_m(dropped);
            if self.travelled_m - next < keep_m.max(0.0) {
                break;
            }
            length = next;
            dropped += 1;
        }
        self.points.drain(..dropped);
        self.segment -= dropped as u32;
        self.length_m -= length;
        self.travelled_m -= length;
        self.before_m -= length;
    }

    pub fn points(&self) -> impl ExactSizeIterator<Item = WorldPos> + '_ {
        self.points.iter().map(|p| world(*p))
    }

    /// How far along the path the front axle is.
    pub fn travelled_m(&self) -> f32 {
        self.travelled_m
    }

    /// How much of the path is left ahead of the front axle. At 0 the vehicle stands.
    pub fn left_m(&self) -> f32 {
        (self.length_m - self.travelled_m).max(0.0)
    }

    fn segment_m(&self, segment: usize) -> f32 {
        let (from, to) = (self.points[segment], self.points[segment + 1]);
        world(to).relative_to(world(from)).length()
    }

    /// Moves the front axle to `travelled_m`, from the segment it is on.
    pub(crate) fn place(&mut self, travelled_m: f32) {
        if travelled_m.is_finite() {
            self.travelled_m = travelled_m.min(self.length_m).max(0.0);
        }
        while self.segment > 0 && self.travelled_m < self.before_m {
            self.segment -= 1;
            self.before_m -= self.segment_m(self.segment as usize);
        }
        while (self.segment as usize) + 2 < self.points.len() {
            let after = self.before_m + self.segment_m(self.segment as usize);
            if self.travelled_m < after {
                break;
            }
            self.segment += 1;
            self.before_m = after;
        }
    }

    /// The point `behind_m` behind the front axle, and the path's direction there. Before its first
    /// point the path goes straight back.
    pub(crate) fn behind(&self, behind_m: f32) -> (WorldPos, Vec3) {
        let at = self.travelled_m - behind_m;
        let (mut segment, mut before) = (self.segment as usize, self.before_m);
        while segment > 0 && at < before {
            segment -= 1;
            before -= self.segment_m(segment);
        }
        let from = world(self.points[segment]);
        let along = world(self.points[segment + 1])
            .relative_to(from)
            .normalize_or_zero();
        (from.offset(along * (at - before)), along)
    }

    /// The place `ahead_m` in front of the front axle. Past its last point the path goes on as it
    /// went.
    pub(crate) fn ahead(&self, ahead_m: f32) -> WorldPos {
        let at = self.travelled_m + ahead_m;
        let (mut segment, mut before) = (self.segment as usize, self.before_m);
        while segment + 2 < self.points.len() && at > before + self.segment_m(segment) {
            before += self.segment_m(segment);
            segment += 1;
        }
        let from = world(self.points[segment]);
        let along = world(self.points[segment + 1])
            .relative_to(from)
            .normalize_or_zero();
        from.offset(along * (at - before))
    }

    /// Puts the front axle where the path is nearest to `front`, of the parts that go no more than
    /// `turn` (its cosine) off `heading`, and says how far away that is.
    pub(crate) fn nearest(&self, front: WorldPos, heading: Vec3, turn: f32) -> Option<(f32, f32)> {
        let mut best: Option<(f32, f32)> = None;
        let mut before = 0.0;
        for pair in self.points.windows(2) {
            let along = world(pair[1]).relative_to(world(pair[0]));
            let length = along.length();
            let along = along * (1.0 / length);
            if along.dot(heading) >= turn {
                let to = front.relative_to(world(pair[0]));
                let on = to.dot(along).clamp(0.0, length);
                let off = (to - along * on).length();
                if best.is_none_or(|(least, _)| off < least) {
                    best = Some((off, before + on));
                }
            }
            before += length;
        }
        best
    }
}

fn world(p: [f64; 3]) -> WorldPos {
    WorldPos(DVec3::new(p[0], p[1], p[2]))
}
