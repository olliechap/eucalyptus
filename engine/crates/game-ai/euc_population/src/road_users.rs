//! What is in the streets beside the traffic's own cars (POP-27): the player, people, vehicles that
//! are not traffic. Each is a box that moves, and a car looks for it along its own way.

use euc_ecs::{Entity, QueryState, Resource, World};
use euc_math::{Vec3, WorldPos};
use euc_nav::{Lane, LaneConnector, LaneGraph};
use euc_vehicles::{vehicle_pose, vehicle_velocity, Vehicle, VehicleDesc};

use crate::parking::Spot;
use crate::traffic::stopping_m;

/// Somebody this much higher or lower than the road is on another one.
const SAME_ROAD_M: f32 = 3.0;
/// Whoever moves across a car's way counts as this far along already, in s.
const AHEAD_S: f32 = 1.0;
/// What stays free to each side of a car.
const FREE_SIDE_M: f32 = 0.3;
/// How far back somebody is looked for who comes up behind.
const BEHIND_M: f32 = 60.0;
/// How far apart the points are at which a connector's curve is looked at.
const CURVE_M: f32 = 2.0;
/// A curve this much as long as it is far from end to end is a straight line.
const STRAIGHT: f32 = 0.9999;
/// Half as wide as somebody on foot is.
const PERSON_M: f32 = 0.3;

/// Something in the streets that traffic must not drive into: a box on the ground that moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadUser {
    /// Its middle, or its feet.
    pub pos: WorldPos,
    /// From its middle to its front, and to its side.
    pub ahead: Vec3,
    pub aside: Vec3,
    pub velocity_mps: Vec3,
}

impl RoadUser {
    /// Somebody on foot: 0.6 m wide and deep.
    pub fn person(pos: WorldPos, velocity_mps: Vec3) -> Self {
        Self {
            pos,
            ahead: Vec3::Z * PERSON_M,
            aside: Vec3::X * PERSON_M,
            velocity_mps,
        }
    }

    /// The box of a vehicle. None without a model or a pose.
    pub(crate) fn vehicle(world: &World, entity: Entity, desc: &VehicleDesc) -> Option<Self> {
        let (pos, rotation) = vehicle_pose(world, entity)?;
        let [half_width, _, half_length] = desc.chassis.half_extents_m;
        Some(Self {
            pos,
            ahead: rotation.rotate(-Vec3::Z) * half_length,
            aside: rotation.rotate(Vec3::X) * half_width,
            velocity_mps: vehicle_velocity(world, entity).unwrap_or(Vec3::ZERO),
        })
    }

    /// How far it reaches to each side of its middle along `way`.
    pub(crate) fn half_m(&self, way: Vec3) -> f32 {
        self.ahead.dot(way).abs() + self.aside.dot(way).abs()
    }

    /// Whether some of it is in a parking spot, where it stands now.
    pub(crate) fn reaches_into(&self, spot: &Spot, lane_width_m: f32) -> bool {
        let off = self.pos.relative_to(spot.middle);
        let right = spot.forward.cross(Vec3::Y).normalize_or_zero();
        let within = |way: Vec3, half_m: f32| off.dot(way).abs() < half_m + self.half_m(way);
        off.y.abs() < SAME_ROAD_M
            && within(spot.forward, spot.length_m / 2.0)
            && within(right, lane_width_m / 2.0)
    }

    /// Where it is along a strip that is `half_m` wide to each side of the straight line from `a` to
    /// `b`, if it is over it now or moves over it soon.
    fn on_strip(&self, a: WorldPos, b: WorldPos, half_m: f32) -> Option<OnStrip> {
        let line = b.relative_to(a);
        let flat = Vec3::new(line.x, 0.0, line.z);
        let long_m = flat.length();
        if long_m <= 0.0 {
            return None;
        }
        let way = flat / long_m;
        let side = way.cross(Vec3::Y);
        let off = self.pos.relative_to(a);
        let along_m = off.dot(way);
        let road_m = line.y * (along_m / long_m).clamp(0.0, 1.0);
        if (off.y - road_m).abs() >= SAME_ROAD_M {
            return None;
        }
        let (across_m, wide_m) = (off.dot(side), self.half_m(side));
        let moves_m = self.velocity_mps.dot(side) * AHEAD_S;
        if across_m - wide_m + moves_m.min(0.0) >= half_m
            || across_m + wide_m + moves_m.max(0.0) <= -half_m
        {
            return None;
        }
        let deep_m = self.half_m(way);
        Some(OnStrip {
            rear_m: along_m - deep_m,
            front_m: along_m + deep_m,
            long_m,
            mps: self.velocity_mps.dot(way).max(0.0),
        })
    }

    fn is_sound(&self) -> bool {
        let p = self.pos.0;
        let mut sizes = [self.ahead, self.aside, self.velocity_mps].into_iter();
        [p.x, p.y, p.z].into_iter().all(f64::is_finite) && sizes.all(|v| v.dot(v).is_finite())
    }

    /// The furthest from its middle that it is or soon will be.
    fn reach_m(&self) -> f32 {
        self.ahead.length() + self.aside.length() + self.velocity_mps.length() * AHEAD_S
    }
}

/// Those that are no vehicles: people, animals, a barrier. The game writes them before each tick;
/// vehicles are found without it. A resource, and the world need not have it.
#[derive(Clone, Debug, Default)]
pub struct RoadUsers(pub Vec<RoadUser>);

impl Resource for RoadUsers {}

/// A query for the vehicles of a world, kept from one tick to the next.
pub(crate) struct Vehicles<F: euc_ecs::QueryFilter = ()>(
    Option<QueryState<(Entity, &'static Vehicle), F>>,
);

impl<F: euc_ecs::QueryFilter> Vehicles<F> {
    pub(crate) fn of(
        &mut self,
        world: &mut World,
    ) -> &mut QueryState<(Entity, &'static Vehicle), F> {
        self.0.get_or_insert_with(|| world.query_filtered())
    }
}

impl<F: euc_ecs::QueryFilter> Default for Vehicles<F> {
    fn default() -> Self {
        Self(None)
    }
}

impl<F: euc_ecs::QueryFilter> Clone for Vehicles<F> {
    /// The clone may go to another world.
    fn clone(&self) -> Self {
        Self(None)
    }
}

impl<F: euc_ecs::QueryFilter> std::fmt::Debug for Vehicles<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Vehicles")
    }
}

/// A road user along a straight strip, from where that begins.
#[derive(Clone, Copy, Debug)]
struct OnStrip {
    rear_m: f32,
    front_m: f32,
    long_m: f32,
    mps: f32,
}

/// One in a car's way: the road to it, and how fast it goes along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InWay {
    pub gap_m: f32,
    pub mps: f32,
}

impl InWay {
    /// The road to where it would stand if it stopped now.
    pub(crate) fn stops_m(&self) -> f32 {
        self.gap_m + stopping_m(self.mps)
    }
}

/// Those in a car's way that count: one that drives ahead must not hide one that stands further on.
/// Often both are the same one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InWays {
    pub nearest: InWay,
    /// The one that leaves the least road to stop in.
    pub first_to_stop: InWay,
}

impl InWays {
    pub(crate) fn one(only: InWay) -> Self {
        Self {
            nearest: only,
            first_to_stop: only,
        }
    }

    pub(crate) fn both(&self) -> [InWay; 2] {
        [self.nearest, self.first_to_stop]
    }

    pub(crate) fn join(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        let (Some(mut a), Some(b)) = (a, b) else {
            return a.or(b);
        };
        if b.nearest.gap_m < a.nearest.gap_m {
            a.nearest = b.nearest;
        }
        if b.first_to_stop.stops_m() < a.first_to_stop.stops_m() {
            a.first_to_stop = b.first_to_stop;
        }
        Some(a)
    }

    /// Those of them that are no further off than this.
    pub(crate) fn within(self, most_m: f32) -> Option<Self> {
        if self.nearest.gap_m > most_m {
            None
        } else if self.first_to_stop.gap_m > most_m {
            Some(Self::one(self.nearest))
        } else {
            Some(self)
        }
    }

    /// The same with `m` of road before them.
    pub(crate) fn after(self, m: f32) -> Self {
        let after = |one: InWay| InWay {
            gap_m: one.gap_m + m,
            ..one
        };
        Self {
            nearest: after(self.nearest),
            first_to_stop: after(self.first_to_stop),
        }
    }

    /// Whether nobody `m` ahead or further can count.
    pub(crate) fn end_by(&self, m: f32) -> bool {
        self.first_to_stop.stops_m() <= m
    }
}

/// The road users of a tick, by their places.
#[derive(Clone, Debug, Default)]
pub(crate) struct Crowd {
    /// Ascending by x.
    users: Vec<RoadUser>,
    /// The furthest that one of them reaches.
    reach_m: f32,
}

/// Half the width of the strip that a car needs.
pub(crate) fn strip_half_m(width_m: f32) -> f32 {
    width_m / 2.0 + FREE_SIDE_M
}

impl Crowd {
    pub(crate) fn set(&mut self, users: &[RoadUser]) {
        self.users.clear();
        let sound = users.iter().filter(|user| user.is_sound());
        self.users.extend(sound.copied());
        self.users.sort_unstable_by(|a, b| {
            let (a, b) = (a.pos.0, b.pos.0);
            a.x.total_cmp(&b.x)
                .then(a.z.total_cmp(&b.z))
                .then(a.y.total_cmp(&b.y))
        });
        let reach = self.users.iter().map(RoadUser::reach_m);
        self.reach_m = reach.fold(0.0, f32::max);
    }

    /// Makes `near` those of these that are within `m` of `at`, or may soon be.
    pub(crate) fn gather(&self, at: WorldPos, m: f32, near: &mut Self) {
        near.users.clear();
        near.users.reserve(self.users.len());
        near.reach_m = 0.0;
        for user in self.between(at.0.x, at.0.x, m) {
            let (off, reach_m) = (user.pos.relative_to(at), user.reach_m());
            if off.dot(off) <= (m + reach_m) * (m + reach_m) {
                near.reach_m = near.reach_m.max(reach_m);
                near.users.push(*user);
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.users.is_empty()
    }

    /// Those that may reach to between `from` and `to` on x.
    fn between(&self, from: f64, to: f64, more_m: f32) -> &[RoadUser] {
        let more = f64::from(self.reach_m + more_m);
        let first = self.users.partition_point(|u| u.pos.0.x < from - more);
        let users = &self.users[first..];
        let count = users.partition_point(|u| u.pos.0.x <= to + more);
        &users[..count]
    }

    /// Whether anybody is within `m` of `at`, or may soon be.
    pub(crate) fn is_near(&self, at: WorldPos, m: f32) -> bool {
        let far = m + self.reach_m;
        self.between(at.0.x, at.0.x, m).iter().any(|u| {
            let off = u.pos.relative_to(at);
            off.dot(off) <= far * far
        })
    }

    /// Those on the way of a car from `a` straight to `b`.
    fn on_piece(&self, a: WorldPos, b: WorldPos, half_m: f32) -> Option<InWays> {
        let mut found: Option<InWays> = None;
        for user in self.between(a.0.x.min(b.0.x), a.0.x.max(b.0.x), half_m) {
            let Some(at) = user.on_strip(a, b, half_m) else {
                continue;
            };
            if at.front_m > 0.0 && at.rear_m < at.long_m {
                let here = InWay {
                    gap_m: at.rear_m.max(0.0),
                    mps: at.mps,
                };
                found = InWays::join(found, Some(InWays::one(here)));
            }
        }
        found
    }

    /// Those on the way of a car along a lane from `s_m` on. Nobody further on than `most_m` is looked
    /// for.
    pub(crate) fn on_lane(
        &self,
        lane: &Lane,
        s_m: f32,
        half_m: f32,
        most_m: f32,
    ) -> Option<InWays> {
        let mut found: Option<InWays> = None;
        let mut begins_m = 0.0;
        let mut last: Option<WorldPos> = None;
        for point in lane.points() {
            if let Some(last) = last {
                let step = point.relative_to(last);
                let long_m = step.length();
                let ends_m = begins_m + long_m;
                if ends_m > s_m {
                    let skips_m = (s_m - begins_m).max(0.0);
                    let from_m = begins_m + skips_m - s_m;
                    if from_m > most_m || found.is_some_and(|f| f.end_by(from_m)) {
                        return found;
                    }
                    let from = last.offset(step * (skips_m / long_m));
                    let on = self.on_piece(from, point, half_m);
                    found = InWays::join(found, on.map(|on| on.after(from_m)));
                }
                begins_m = ends_m;
            }
            last = Some(point);
        }
        found
    }

    /// The same along a connector.
    pub(crate) fn on_connector(
        &self,
        lanes: &LaneGraph,
        connector: &LaneConnector,
        s_m: f32,
        half_m: f32,
    ) -> Option<InWays> {
        let left_m = connector.length_m - s_m;
        let (mut last, _) = lanes
            .connector_at(connector, s_m)
            .filter(|_| left_m > 0.0)?;
        if !self.is_near(last, left_m + half_m) {
            return None;
        }
        // Most go straight over the junction: one piece.
        let (end, _) = lanes.connector_at(connector, connector.length_m)?;
        if end.relative_to(last).length() > STRAIGHT * left_m {
            return self.on_piece(last, end, half_m);
        }
        let steps = (left_m / CURVE_M).ceil().max(1.0) as u32;
        let mut found: Option<InWays> = None;
        for k in 1..=steps {
            let at_m = |k: u32| left_m * k as f32 / steps as f32;
            if found.is_some_and(|f| f.end_by(at_m(k - 1))) {
                break;
            }
            let (point, _) = lanes.connector_at(connector, s_m + at_m(k))?;
            let on = self.on_piece(last, point, half_m);
            found = InWays::join(found, on.map(|on| on.after(at_m(k - 1))));
            last = point;
        }
        found
    }

    /// Those that come up behind a car of this length whose front is at `front` and that goes
    /// `forward`: the road from the front of each to the car's back, less than 0 for one beside the
    /// car.
    pub(crate) fn behind(
        &self,
        front: WorldPos,
        forward: Vec3,
        length_m: f32,
        half_m: f32,
    ) -> impl Iterator<Item = InWay> + '_ {
        let from = front.offset(forward * -(length_m + BEHIND_M));
        let users = self.between(from.0.x.min(front.0.x), from.0.x.max(front.0.x), half_m);
        let on = users
            .iter()
            .filter_map(move |u| u.on_strip(from, front, half_m));
        on.filter(|at| at.front_m > 0.0 && at.rear_m < at.long_m)
            .map(move |at| InWay {
                gap_m: at.long_m - length_m - at.front_m,
                mps: at.mps,
            })
    }
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;

    use super::*;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn crowd(users: &[RoadUser]) -> Crowd {
        let mut crowd = Crowd::default();
        crowd.set(users);
        crowd
    }

    /// 100 m along x, and a strip of 1.2 m to each side.
    fn meets(user: RoadUser) -> Option<InWay> {
        let found = crowd(&[user]).on_piece(at(0.0, 0.0, 0.0), at(100.0, 0.0, 0.0), 1.2);
        found.map(|found| found.nearest)
    }

    #[test]
    fn one_that_drives_does_not_hide_one_that_stands() {
        let users = [
            person(20.0, 0.0, Vec3::X * 20.0),
            person(30.0, 0.0, Vec3::X * 2.0),
            person(35.0, 0.0, Vec3::ZERO),
            person(60.0, 0.0, Vec3::ZERO),
        ];
        let found = crowd(&users).on_piece(at(0.0, 0.0, 0.0), at(100.0, 0.0, 0.0), 1.2);
        let [near, stops] = found.unwrap().both();
        assert_eq!((near.gap_m, near.mps), (19.7, 20.0));
        // 30 m and 2 m/s stand before 35 m.
        assert_eq!((stops.gap_m, stops.mps), (29.7, 2.0));
    }

    fn person(x: f64, z: f64, v: Vec3) -> RoadUser {
        RoadUser::person(at(x, 0.0, z), v)
    }

    #[test]
    fn a_box_is_in_the_way_if_it_reaches_into_the_strip() {
        let gap = |user| meets(user).map(|found| found.gap_m);
        assert_eq!(gap(person(50.0, 0.0, Vec3::ZERO)), Some(49.7));
        assert!(gap(person(50.0, 1.49, Vec3::ZERO)).is_some());
        assert!(gap(person(50.0, 1.51, Vec3::ZERO)).is_none());
        assert!(gap(person(50.0, -1.49, Vec3::ZERO)).is_some());
        assert!(gap(person(50.0, -1.51, Vec3::ZERO)).is_none());
        // Behind, half past the beginning, and past the end.
        assert_eq!(gap(person(-0.31, 0.0, Vec3::ZERO)), None);
        assert_eq!(gap(person(-0.2, 0.0, Vec3::ZERO)), Some(0.0));
        assert_eq!(gap(person(100.4, 0.0, Vec3::ZERO)), None);
        // A car across the road.
        let across = RoadUser {
            pos: at(50.0, 0.0, 3.0),
            ahead: Vec3::Z * 2.0,
            aside: Vec3::X,
            velocity_mps: Vec3::ZERO,
        };
        assert_eq!(gap(across), Some(49.0));
        let along = RoadUser {
            ahead: Vec3::X * 2.0,
            aside: Vec3::Z,
            ..across
        };
        assert_eq!(gap(along), None);
    }

    #[test]
    fn only_movement_across_is_looked_ahead() {
        let walks = |z: f64, v: Vec3| meets(person(50.0, z, v));
        assert!(walks(2.8, Vec3::Z * -1.4).is_some());
        assert!(walks(3.0, Vec3::Z * -1.4).is_none());
        assert!(walks(-2.8, Vec3::Z * 1.4).is_some());
        assert!(walks(2.8, Vec3::Z * 1.4).is_none());
        // Along the way it is the speed to follow; against it none.
        let found = walks(0.0, Vec3::X * 5.0).unwrap();
        assert_eq!((found.gap_m, found.mps), (49.7, 5.0));
        let found = walks(0.0, Vec3::X * -5.0).unwrap();
        assert_eq!((found.gap_m, found.mps), (49.7, 0.0));
    }

    #[test]
    fn another_road_and_what_is_not_a_number_do_not_count() {
        let over = |y: f64| RoadUser {
            pos: at(50.0, y, 0.0),
            ..person(0.0, 0.0, Vec3::ZERO)
        };
        assert!(meets(over(2.9)).is_some());
        assert!(meets(over(3.0)).is_none());
        assert!(meets(over(-3.0)).is_none());
        // On a road that climbs.
        let climbs = |y: f64| {
            let to = at(100.0, 20.0, 0.0);
            crowd(&[over(y)]).on_piece(at(0.0, 0.0, 0.0), to, 1.2)
        };
        assert!(climbs(10.0).is_some() && climbs(6.0).is_none());
        let bad = [
            RoadUser::person(at(f64::NAN, 0.0, 0.0), Vec3::ZERO),
            person(0.0, 0.0, Vec3::X * f32::INFINITY),
        ];
        assert!(crowd(&bad).is_empty());
    }

    #[test]
    fn behind_is_from_the_back_of_the_car() {
        let from = |x: f64, z: f64, mps: f32| {
            let crowd = crowd(&[person(x, z, Vec3::X * mps)]);
            crowd.behind(at(100.0, 0.0, 0.0), Vec3::X, 4.5, 1.2).next()
        };
        let found = from(80.0, 0.0, 20.0).unwrap();
        assert!((found.gap_m - 15.2).abs() < 1.0e-3 && found.mps == 20.0);
        assert!(from(97.0, 0.0, 0.0).unwrap().gap_m < 0.0);
        assert!(from(80.0, 3.0, 20.0).is_none());
        assert!(from(30.0, 0.0, 20.0).is_none());
        assert!(from(101.0, 0.0, 0.0).is_none());
    }
}
