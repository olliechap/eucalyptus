//! Places at the kerb (POP-25): where a car that is told to stop pulls in, how fast, and how far it
//! has come. A car in the traffic drives forwards only, so a place is three free spots in a row: it
//! swings in over the first, stands in the second and swings out over the third.
//!
//! The way in and the way out are changes of lanes to and from the parking lane. A car begins one only
//! if it is over even if everybody ahead stops at once, and nobody else begins anything that would
//! take that road away. So no street locks for a car at the kerb.

use euc_math::WorldPos;
use euc_nav::{Lane, LaneId, LaneKey};

use crate::parking::{fits, Spot, SpotKey};

/// A car longer than this keeps the first of its spots while it stands. Of two shorter ones in a row
/// the one behind can swing out past the one ahead.
const LONG_M: f32 = 4.51;
/// The road along which a car swings from one lane to the other.
pub(crate) const CURVE_M: f32 = 9.0;
/// So much of its length it goes straight on after the way in.
const STRAIGHT: f32 = 0.6;
/// Its front stands this far before the end of the third spot.
pub(crate) const STANDS_BEFORE_M: f32 = 7.3;
/// The most it goes on its way in and out.
pub(crate) const MOST_MPS: f32 = 3.0;
/// It slows down to that at this, and stops in its place at this.
const SLOWS_MPS2: f32 = 2.0;
const STOPS_MPS2: f32 = 1.5;
/// It stops at this where it may not begin.
const WAITS_MPS2: f32 = 2.5;
/// How far from where it was sent it may stand, along the street.
const WITHIN_M: f32 = 30.0;
/// The least road between a car's back and the beginning of the street where it begins.
const BEHIND_M: f32 = 1.0;
/// A place it could begin to swing into is this far ahead at least: not the one it just gave up.
const LEAST_AHEAD_M: f32 = 1.5;
/// From here on it looks whether it may begin.
pub(crate) const LOOKS_M: f32 = 6.0;
/// It begins no further past the place for it than this.
pub(crate) const BEGINS_WITHIN_M: f32 = 1.0;
/// It stands in its place when it is this near to it.
pub(crate) const THERE_M: f32 = 0.3;
/// How long in all a car waits in its lane to be let in.
pub(crate) const WAITS_S: f32 = 8.0;
/// One that has stood half way over for somebody this long goes once nobody looks.
pub(crate) const SHUT_S: f32 = 20.0;
/// From here on a car looks for a place, and for the lane beside the kerb.
pub(crate) const LOOKS_FOR_PLACE_M: f32 = 150.0;
pub(crate) const LOOKS_FOR_LANE_M: f32 = 300.0;
/// How long until it asks for a place again.
pub(crate) const ASKS_AGAIN_S: f32 = 0.5;
/// The road ahead of its front along the kerb that the way out sweeps: this, and so much of the
/// length of the car.
const SWEEPS_M: f32 = 4.5;
const SWEEPS: f32 = 0.57;

/// Where a car stands at the kerb, and the way there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub car_lane: LaneId,
    pub lane: LaneId,
    key: LaneKey,
    /// The numbers of its spots, in the order in which it drives over them.
    spots: [u32; 3],
    /// Where the front is on the car lane when it begins to swing in.
    pub begins_m: f32,
    /// Where on the parking lane the way in ends, and where the front stands.
    pub ends_m: f32,
    pub stands_m: f32,
    /// Where the front is on the car lane when it is out.
    pub out_m: f32,
    /// Its back stands in the first spot.
    is_long: bool,
}

impl Place {
    /// The place in three spots that follow each other the way the lane goes, for a car of this
    /// length and width. None where it does not fit, where the way in begins before the car's back is
    /// in the street, and where the way out ends less than `out_m` before the end of the car lane.
    pub(crate) fn in_spots(
        (lane_id, lane): (LaneId, &Lane),
        (car_lane_id, car_lane): (LaneId, &Lane),
        spots: [&Spot; 3],
        [length_m, width_m]: [f32; 2],
        out_m: f32,
    ) -> Option<Self> {
        if !spots
            .iter()
            .all(|spot| fits(spot, lane.width_m(), length_m, width_m))
        {
            return None;
        }
        let last = spots[2];
        let end = last.middle.offset(last.forward * (last.length_m / 2.0));
        let stands_m = lane.project(end).0 - STANDS_BEFORE_M;
        let ends_m = stands_m - STRAIGHT * length_m;
        let share = car_lane.length_m() / lane.length_m();
        let begins_m = (ends_m - CURVE_M) * share;
        let is_over_m = (stands_m + CURVE_M + length_m) * share;
        if begins_m < length_m + BEHIND_M || is_over_m > car_lane.length_m() - out_m {
            return None;
        }
        Some(Self {
            car_lane: car_lane_id,
            lane: lane_id,
            key: lane.key(),
            spots: spots.map(|spot| spot.index),
            begins_m,
            ends_m,
            stands_m,
            out_m: is_over_m,
            is_long: length_m > LONG_M,
        })
    }

    /// Where a parked car stands that is to drive off (POP-31): its front `stands_m` along the parking
    /// lane. It keeps all of its spots until it is out: its own, and those ahead that are free. None
    /// where the way out ends less than `out_m` before the end of the car lane.
    pub(crate) fn to_leave(
        (lane_id, lane): (LaneId, &Lane),
        (car_lane_id, car_lane): (LaneId, &Lane),
        spots: [u32; 3],
        stands_m: f32,
        length_m: f32,
        out_m: f32,
    ) -> Option<Self> {
        let share = car_lane.length_m() / lane.length_m();
        let is_over_m = (stands_m + CURVE_M + length_m) * share;
        let is_whole = stands_m >= length_m && stands_m * share >= length_m;
        (is_whole && is_over_m <= car_lane.length_m() - out_m).then(|| Self {
            car_lane: car_lane_id,
            lane: lane_id,
            key: lane.key(),
            spots,
            begins_m: 0.0,
            ends_m: 0.0,
            stands_m,
            out_m: is_over_m,
            is_long: true,
        })
    }
}

/// How far a car has come.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    /// In its lane, on its way to where it begins. It may begin, as far as it has looked.
    Coming {
        may: bool,
    },
    /// On its way in, which began here on the parking lane.
    In,
    Stands,
    Out,
}

/// A car with a place at the kerb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AtKerb {
    pub place: Place,
    pub step: Step,
    /// It is here for its trip. Else it is to pull out.
    pub stays: bool,
    /// Where on the parking lane its way in began.
    pub came_m: f32,
}

impl AtKerb {
    pub(crate) fn coming(place: Place) -> Self {
        Self {
            place,
            step: Step::Coming { may: true },
            stays: true,
            came_m: 0.0,
        }
    }

    /// A parked car that is to pull out. It has no way in.
    pub(crate) fn leaving(place: Place) -> Self {
        Self {
            place,
            step: Step::Stands,
            stays: false,
            came_m: 0.0,
        }
    }

    /// Where on the parking lane its way in began and ended, if it drove in.
    pub(crate) fn way_in(&self) -> Option<[f32; 2]> {
        let way = [self.came_m, self.place.ends_m];
        (way[1] > way[0]).then_some(way)
    }

    pub(crate) fn is_coming(&self) -> bool {
        matches!(self.step, Step::Coming { .. })
    }

    /// On its way over: in or out.
    pub(crate) fn is_pulling(&self) -> bool {
        matches!(self.step, Step::In | Step::Out)
    }

    /// Its own lane is the parking lane.
    pub(crate) fn is_on_kerb(&self) -> bool {
        matches!(self.step, Step::In | Step::Stands)
    }

    /// The spots nobody else may stand in: the first until it is past it, if it ever is.
    pub(crate) fn holds(&self) -> impl Iterator<Item = SpotKey> + '_ {
        let is_past = matches!(self.step, Step::Stands | Step::Out) && !self.place.is_long;
        let from = usize::from(is_past);
        let lane = self.place.key;
        let spots = self.place.spots[from..].iter();
        spots.map(move |index| SpotKey {
            lane,
            index: *index,
        })
    }

    /// For a hash.
    pub(crate) fn bits(&self) -> u64 {
        let step = match self.step {
            Step::Coming { may } => u64::from(may),
            Step::In => 2,
            Step::Stands => 3,
            Step::Out => 4,
        };
        u64::from(self.place.lane.to_bits()) << 32
            | u64::from(self.place.spots[1]) << 4
            | step << 1
            | u64::from(self.stays)
    }
}

/// A car that looks for a place.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Looks {
    pub lane: LaneId,
    pub s_m: f32,
    /// Where it was sent, and the road to there, less than 0 past it.
    pub to: WorldPos,
    pub goal_m: f32,
    pub speed_mps: f32,
    pub size_m: [f32; 2],
    /// The road it keeps free before the end of the lane when it is out.
    pub out_m: f32,
    /// The road to the first in its lane who may stand there for good.
    pub open_m: f32,
}

impl Looks {
    /// Whether a place is near enough to where it was sent, along its street, and it can still slow
    /// down for it. `to_lane_m` is the road from its front to the beginning of the place's car lane.
    pub(crate) fn may_take(&self, place: &Place, to_lane_m: f32) -> bool {
        let slows_m = (self.speed_mps * self.speed_mps - MOST_MPS * MOST_MPS) / (2.0 * SLOWS_MPS2);
        let off_m = (to_lane_m + place.stands_m - self.goal_m).abs();
        let begins_m = to_lane_m + place.begins_m;
        off_m <= WITHIN_M && begins_m >= slows_m.max(LEAST_AHEAD_M) && begins_m <= self.open_m
    }

    /// No place begins further ahead than this.
    pub(crate) fn most_m(&self) -> f32 {
        self.goal_m + WITHIN_M
    }
}

/// Whether a car that stands at the kerb is where it is sent.
pub(crate) fn is_near(front: WorldPos, to: WorldPos) -> bool {
    front.distance(to) <= f64::from(WITHIN_M)
}

/// The most a car does `left_m` before it begins to swing in.
pub(crate) fn slows_mps(left_m: f32, may: bool) -> f32 {
    let left_m = left_m.max(0.0);
    let slows = (MOST_MPS * MOST_MPS + 2.0 * SLOWS_MPS2 * left_m).sqrt();
    if may {
        slows
    } else {
        slows.min((2.0 * WAITS_MPS2 * left_m).sqrt())
    }
}

/// The most it does `left_m` before its front stands.
pub(crate) fn stops_mps(left_m: f32) -> f32 {
    (2.0 * STOPS_MPS2 * left_m.max(0.0)).sqrt().min(MOST_MPS)
}

/// The road along the kerb ahead of a car's front that must be free for its way out.
pub(crate) fn sweeps_m(length_m: f32) -> f32 {
    SWEEPS_M + SWEEPS * length_m
}

#[cfg(test)]
mod tests {
    use euc_math::{DVec3, Vec3};
    use euc_nav::{ChunkLane, LaneChunk, LaneChunkKey, LaneGraph, LaneKind, LaneSettings};

    use super::*;

    const CAR_M: [f32; 2] = [4.5, 1.8];
    const OUT_M: f32 = 3.0;

    /// The places in a street from `from_m` to `to_m`, in spots of 6 m that begin at multiples of 6.
    fn places(from_m: f32, to_m: f32, size_m: [f32; 2]) -> Vec<Place> {
        let mut graph = LaneGraph::new(LaneSettings::default());
        let lane = |lane, z, kind, width_m| ChunkLane {
            key: LaneKey {
                road: 1,
                lane,
                reverse: false,
            },
            kind,
            width_m,
            speed_limit_mps: 13.9,
            s_entry_m: from_m,
            s_exit_m: to_m,
            points: vec![Vec3::new(from_m, 0.0, z), Vec3::new(to_m, 0.0, z)],
            left: None,
            right: None,
        };
        graph
            .insert_chunk(LaneChunk {
                key: LaneChunkKey(1),
                origin: WorldPos(DVec3::new(0.0, 0.0, 0.0)),
                lanes: vec![
                    lane(0, 0.0, LaneKind::Car, 3.5),
                    lane(1, 2.9, LaneKind::Parking, 2.3),
                ],
                connectors: Vec::new(),
                junctions: Vec::new(),
            })
            .unwrap();
        let lanes: Vec<(LaneId, &Lane)> = graph.lanes().collect();
        let of = |kind| *lanes.iter().find(|l| l.1.kind() == kind).unwrap();
        let first = (from_m / 6.0).ceil() as u32;
        let end = (to_m / 6.0).floor() as u32;
        let spots: Vec<Spot> = (first..end)
            .map(|index| Spot {
                index,
                middle: WorldPos(DVec3::new(f64::from(index * 6 + 3), 0.0, 2.9)),
                forward: Vec3::new(1.0, 0.0, 0.0),
                length_m: 6.0,
            })
            .collect();
        let threes = spots.windows(3);
        let places = threes.filter_map(|s| {
            let spots = [&s[0], &s[1], &s[2]];
            Place::in_spots(
                of(LaneKind::Parking),
                of(LaneKind::Car),
                spots,
                size_m,
                OUT_M,
            )
        });
        places.collect()
    }

    #[test]
    fn a_place_keeps_clear_of_both_ends_of_the_street() {
        let (from_m, to_m) = (100.0, 172.0);
        let all = places(from_m, to_m, CAR_M);
        // The spots begin at 102 m: 11 of them, so 9 times three in a row.
        assert_eq!(all.len(), 7);
        for place in &all {
            // Its back is in the street when it begins, and it is over well before the line.
            assert!(place.begins_m >= CAR_M[0] + BEHIND_M, "{place:?}");
            assert!(place.out_m <= to_m - from_m - OUT_M, "{place:?}");
            assert!((place.stands_m - place.begins_m - CURVE_M - 2.7).abs() < 0.01);
            assert!((place.out_m - place.stands_m - CURVE_M - CAR_M[0]).abs() < 0.01);
        }
        // Nobody can stand 10 m before the line, nor 10 m into the street.
        let stands = |place: &Place| place.stands_m;
        let last = all.iter().map(stands).fold(0.0, f32::max);
        let first = all.iter().map(stands).fold(f32::INFINITY, f32::min);
        assert!(last < 72.0 - 10.0 && first > 10.0, "{first} {last}");
        // The same street in two pieces, as at the edge of a cell: none over the edge.
        let halves = [places(100.0, 136.0, CAR_M), places(136.0, 172.0, CAR_M)];
        assert_eq!(halves.map(|half| half.len()), [1, 1]);
        // Too short for any, and too long or too wide a car.
        assert!(places(100.0, 126.0, CAR_M).is_empty());
        assert!(places(from_m, to_m, [6.5, 1.8]).is_empty());
        assert!(places(from_m, to_m, [4.5, 2.2]).is_empty());
    }

    #[test]
    fn it_takes_one_near_its_goal_that_it_can_still_slow_down_for() {
        let place = places(100.0, 172.0, CAR_M)[3];
        let mut looks = Looks {
            lane: place.car_lane,
            s_m: 0.0,
            to: WorldPos(DVec3::new(0.0, 0.0, 0.0)),
            goal_m: place.stands_m,
            speed_mps: 13.9,
            size_m: CAR_M,
            out_m: OUT_M,
            open_m: f32::INFINITY,
        };
        // From 13.9 to 3 m/s at 2 m/s² takes 46 m.
        let far_m = 46.1 - place.begins_m;
        looks.goal_m += far_m;
        assert!(looks.may_take(&place, far_m));
        assert!(!looks.may_take(&place, far_m - 0.2));
        // Not the one that it stands in front of, and none further than 30 m from its goal.
        looks.speed_mps = 0.0;
        looks.goal_m = place.stands_m - place.begins_m + 1.0;
        assert!(!looks.may_take(&place, 1.0 - place.begins_m));
        assert!(looks.may_take(&place, 1.6 - place.begins_m));
        assert!(!looks.may_take(&place, 32.0 - place.begins_m));
        // Nor one behind somebody who stands in the lane.
        looks.open_m = 1.0;
        assert!(!looks.may_take(&place, 1.6 - place.begins_m));
    }

    #[test]
    fn it_slows_down_to_its_way_in_and_stops_in_its_place() {
        assert_eq!(slows_mps(0.0, true), MOST_MPS);
        assert_eq!(slows_mps(-0.5, false), 0.0);
        // In steps of a tick it brakes at 2, 2.5 and 1.5 m/s² at most.
        for (most_mps2, mps) in [
            (SLOWS_MPS2, (|m| slows_mps(m, true)) as fn(f32) -> f32),
            (WAITS_MPS2, |m| slows_mps(m, false)),
            (STOPS_MPS2, stops_mps),
        ] {
            let mut left_m = 60.0;
            for _ in 0..1_500 {
                let v = mps(left_m);
                let next = mps(left_m - v / 60.0);
                if left_m > 0.1 {
                    assert!((v - next) * 60.0 <= most_mps2 * 1.1, "{left_m} {v} {next}");
                }
                left_m = (left_m - v / 60.0).max(0.0);
            }
            assert!(left_m < 0.1, "{left_m}");
        }
    }

    #[test]
    fn the_first_spot_is_free_once_it_stands() {
        let mut kerb = AtKerb::coming(places(100.0, 172.0, CAR_M)[0]);
        let mut held = |step| {
            kerb.step = step;
            kerb.holds().map(|spot| spot.index).collect::<Vec<_>>()
        };
        let all = held(Step::Coming { may: false });
        assert_eq!((all.len(), all[2] - all[0]), (3, 2));
        assert_eq!(held(Step::In), all);
        assert_eq!(held(Step::Stands), all[1..]);
        assert_eq!(held(Step::Out), all[1..]);
        // Unless its back is in it.
        let mut kerb = AtKerb::coming(places(100.0, 172.0, [5.2, 2.1])[0]);
        for step in [Step::In, Step::Stands, Step::Out] {
            kerb.step = step;
            assert_eq!(kerb.holds().count(), 3);
        }
    }
}
