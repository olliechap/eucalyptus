//! Places to park: the spots of a lane of kind `Parking`, and what stands in one (POP-17). Both
//! follow from the lanes, the seed and the hour alone, so nothing here is kept or saved.

use euc_math::{mix64, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{Lane, LaneKey, LaneKind};

/// The length of a spot along its road.
pub(crate) const SPOT_M: f32 = 6.0;
/// No spot is nearer than this to an end of its lane where no parking lane goes on.
const CLEAR_END_M: f32 = 5.0;
/// The least real length of a spot, for one on the inside of a bend is shorter.
const LEAST_SPOT_M: f32 = 5.4;
/// The most a lane may leave the straight line through a spot.
const BENT_M: f32 = 0.2;
/// What stays free between a spot and another lane.
const CLEAR_LANE_M: f32 = 0.1;
/// A car is this much shorter than its spot, and narrower than its lane.
const SHORTER_M: f32 = 0.8;
const NARROWER_M: f32 = 0.2;
/// What stays free between a car and an end of its spot, and the edge of its lane.
const FREE_END_M: f32 = 0.3;
const FREE_SIDE_M: f32 = 0.05;
/// How far a car stands along its spot from the middle, at most.
const ALONG_M: f32 = 0.25;
/// Road distances are the same within this.
const NEAR_M: f32 = 0.01;

/// A place to park: a lane of kind [`LaneKind::Parking`], and which 6 m of its road.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpotKey {
    pub lane: LaneKey,
    /// Counted along the road from where its distance is 0.
    pub index: u32,
}

/// A spot of a lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    pub index: u32,
    /// On the road, in the middle of the spot.
    pub middle: WorldPos,
    /// The way of the lane.
    pub forward: Vec3,
    pub length_m: f32,
}

/// A piece of the line of a lane that a parked car must keep clear of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Strip {
    pub from: WorldPos,
    pub to: WorldPos,
    pub half_m: f32,
}

/// Half the widest car that fits in a lane.
pub(crate) fn widest_half_m(width_m: f32) -> f32 {
    (width_m - NARROWER_M).max(0.0) / 2.0
}

/// The spots that lie wholly in this road distance: the first, and the one after the last.
pub(crate) fn whole_spots(lane: &Lane) -> (u32, u32) {
    let (from, to) = (lane.s_entry_m(), lane.s_exit_m());
    let first = ((from.min(to) - NEAR_M) / SPOT_M).ceil().max(0.0) as u32;
    let end = ((from.max(to) + NEAR_M) / SPOT_M).floor().max(0.0) as u32;
    (first, end.max(first))
}

/// The spots of a parking lane, in the order of their numbers. `goes_on` says at its entry and at
/// its exit whether a parking lane goes on there.
pub(crate) fn spots_of(lane: &Lane, goes_on: [bool; 2], strips: &[Strip], out: &mut Vec<Spot>) {
    out.clear();
    if lane.kind() != LaneKind::Parking {
        return;
    }
    let (entry, exit, long_m) = (lane.s_entry_m(), lane.s_exit_m(), lane.length_m());
    let clear = goes_on.map(|on| if on { 0.0 } else { CLEAR_END_M });
    let half_m = widest_half_m(lane.width_m());
    let (first, end) = whole_spots(lane);
    for index in first..end {
        // The lane is longer than its road on the outside of a bend.
        let along = |s_m: f32| ((s_m - entry) / (exit - entry)).clamp(0.0, 1.0) * long_m;
        let ends = [index, index + 1].map(|k| along(k as f32 * SPOT_M));
        let (from, to) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
        if from < clear[0] - NEAR_M || to > long_m - clear[1] + NEAR_M {
            continue;
        }
        let rear = lane.point_at(from);
        let ahead = lane.point_at(to).relative_to(rear);
        let length_m = ahead.length();
        if length_m.is_nan() || length_m < LEAST_SPOT_M {
            continue;
        }
        let forward = ahead / length_m;
        let bent = (1..8).any(|k| {
            let at = lane.point_at(from + (to - from) * k as f32 / 8.0);
            let off = at.relative_to(rear);
            (off - forward * off.dot(forward)).length() > BENT_M
        });
        let in_a_lane = |strip: &Strip| {
            let (a, b) = (strip.from.relative_to(rear), strip.to.relative_to(rear));
            // Lanes drawn edge to edge are clear of each other.
            apart_m([Vec3::ZERO, ahead], [a, b]) < half_m + strip.half_m + CLEAR_LANE_M - NEAR_M
        };
        if !bent && !strips.iter().any(in_a_lane) {
            out.push(Spot {
                index,
                middle: rear.offset(ahead * 0.5),
                forward,
                length_m,
            });
        }
    }
}

/// The least distance between two straight pieces.
pub(crate) fn apart_m(a: [Vec3; 2], b: [Vec3; 2]) -> f32 {
    let (u, v, w) = (a[1] - a[0], b[1] - b[0], a[0] - b[0]);
    let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
    let (uw, vw) = (u.dot(w), v.dot(w));
    let share = |top: f32, under: f32| {
        if under > 1.0e-9 {
            (top / under).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let mut s = share(uv * vw - vv * uw, uu * vv - uv * uv);
    let t = share(uv * s + vw, vv);
    s = share(uv * t - uw, uu);
    let first = (w + u * s - v * t).length();
    // Of two that run side by side the first guess may lie past an end.
    let ends = [(a[0], b), (a[1], b), (b[0], a), (b[1], a)].map(|(p, [from, to])| {
        let way = to - from;
        (p - from - way * share((p - from).dot(way), way.dot(way))).length()
    });
    ends.into_iter().fold(first, f32::min)
}

/// What the dice say of a spot, before anything is known of its district.
#[derive(Clone, Debug)]
pub(crate) struct Draw {
    /// There is a car if this is below the share of spots that are taken.
    pub taken: f32,
    /// Which model, from 0 to 1.
    pub model: f32,
    /// Where in the spot, along and across, from -1 to 1.
    pub place: [f32; 2],
    pub appearance_seed: u64,
}

pub(crate) fn draw(world_seed: u64, spot: SpotKey) -> Draw {
    let lane = u64::from(spot.lane.road) << 32
        | u64::from(spot.lane.lane) << 1
        | u64::from(spot.lane.reverse);
    let seed = mix64(mix64(world_seed ^ 0x7061_726b_6564_5f63) ^ lane);
    let mut rng = Rng::stream(seed, StreamId(u64::from(spot.index)));
    Draw {
        taken: rng.f32(),
        model: rng.f32(),
        place: [rng.f32(), rng.f32()].map(|unit| 2.0 * unit - 1.0),
        appearance_seed: rng.next_u64(),
    }
}

/// The dice of the car that stands in a spot after `times` others drove off from there. Whether the
/// spot is taken stays as it was.
pub(crate) fn draw_after(world_seed: u64, spot: SpotKey, times: u32) -> Draw {
    let first = draw(world_seed, spot);
    if times == 0 {
        return first;
    }
    Draw {
        taken: first.taken,
        ..draw(
            mix64(world_seed ^ 0x6c65_6674 ^ u64::from(times) << 32),
            spot,
        )
    }
}

/// Whether a car of this length and width fits in a spot of a lane this wide.
pub(crate) fn fits(spot: &Spot, lane_width_m: f32, length_m: f32, width_m: f32) -> bool {
    length_m <= spot.length_m - SHORTER_M && width_m <= lane_width_m - NARROWER_M
}

/// Where on the road the middle of a car that fits stands.
pub(crate) fn place_in(
    spot: &Spot,
    lane_width_m: f32,
    length_m: f32,
    width_m: f32,
    draw: [f32; 2],
) -> WorldPos {
    let along = ((spot.length_m - length_m) / 2.0 - FREE_END_M).clamp(0.0, ALONG_M);
    let across = ((lane_width_m - width_m) / 2.0 - FREE_SIDE_M).max(0.0);
    let right = spot.forward.cross(Vec3::Y).normalize_or_zero();
    spot.middle
        .offset(spot.forward * (along * draw[0]) + right * (across * draw[1]))
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;
    use euc_nav::{ChunkLane, LaneChunk, LaneChunkKey, LaneGraph, LaneSettings};

    use super::*;

    /// A lane over these points, for the road from `s` to `s`.
    fn lane(points: Vec<Vec3>, s: [f32; 2], width_m: f32) -> Lane {
        let mut graph = LaneGraph::new(LaneSettings::default());
        graph
            .insert_chunk(LaneChunk {
                key: LaneChunkKey(1),
                origin: WorldPos(DVec3::new(0.0, 0.0, 0.0)),
                lanes: vec![ChunkLane {
                    key: LaneKey {
                        road: 1,
                        lane: 0,
                        reverse: s[1] < s[0],
                    },
                    kind: LaneKind::Parking,
                    width_m,
                    speed_limit_mps: 5.0,
                    s_entry_m: s[0],
                    s_exit_m: s[1],
                    points,
                    left: None,
                    right: None,
                }],
                connectors: Vec::new(),
                junctions: Vec::new(),
            })
            .unwrap();
        let (_, lane) = graph.lanes().next().unwrap();
        lane.clone()
    }

    fn straight(s: [f32; 2]) -> Lane {
        let x = |s| Vec3::new(s, 0.0, 0.0);
        lane(vec![x(s[0]), x(s[1])], s, 2.3)
    }

    fn numbers(lane: &Lane, goes_on: [bool; 2], strips: &[Strip]) -> Vec<u32> {
        let mut out = Vec::new();
        spots_of(lane, goes_on, strips, &mut out);
        out.iter().map(|spot| spot.index).collect()
    }

    #[test]
    fn spots_are_counted_along_the_road() {
        // 14 to 50 m: whole spots from 18 m to 48 m. An end that goes nowhere takes 5 m.
        let ahead = straight([14.0, 50.0]);
        assert_eq!(numbers(&ahead, [true; 2], &[]), [3, 4, 5, 6, 7]);
        assert_eq!(numbers(&ahead, [false, true], &[]), [4, 5, 6, 7]);
        assert_eq!(numbers(&ahead, [true, false], &[]), [3, 4, 5, 6]);
        // The other way the same places have the same numbers.
        let back = straight([50.0, 14.0]);
        assert_eq!(numbers(&back, [true; 2], &[]), [3, 4, 5, 6, 7]);
        assert_eq!(numbers(&back, [false, true], &[]), [3, 4, 5, 6]);
        let mut out = Vec::new();
        for (lane, way) in [(&ahead, 1.0), (&back, -1.0)] {
            spots_of(lane, [true; 2], &[], &mut out);
            assert!((out[0].middle.0.x - 21.0).abs() < 1e-3);
            assert!((out[0].forward.x - way).abs() < 1e-6);
            assert!((out[0].length_m - SPOT_M).abs() < 1e-3);
        }
        // One that ends on a spot's edge has that spot.
        assert_eq!(numbers(&straight([0.0, 12.0]), [true; 2], &[]), [0, 1]);
        assert_eq!(whole_spots(&straight([13.0, 17.0])), (3, 3));
    }

    #[test]
    fn a_bend_has_only_the_spots_a_car_can_use() {
        let arc = |radius_m: f32, road_m: f32| {
            let points = (0..=60).map(|k| {
                let (sin, cos) = (std::f32::consts::FRAC_PI_2 * k as f32 / 60.0).sin_cos();
                Vec3::new(radius_m * sin, 0.0, radius_m * cos)
            });
            lane(points.collect(), [0.0, road_m], 2.3)
        };
        // 6 m of a circle leave its chord by 4.5 m² over the radius.
        assert!(numbers(&arc(15.0, 23.5), [true; 2], &[]).is_empty());
        assert_eq!(numbers(&arc(30.0, 47.0), [true; 2], &[]).len(), 7);
        // On the inside of its road a spot is 0.85 times as long.
        assert!(numbers(&arc(34.0, 62.8), [true; 2], &[]).is_empty());
    }

    #[test]
    fn a_spot_keeps_clear_of_other_lanes() {
        let parking = straight([0.0, 36.0]);
        let along = |z: f32, y: f32| Strip {
            from: WorldPos(DVec3::new(-50.0, f64::from(y), f64::from(z))),
            to: WorldPos(DVec3::new(90.0, f64::from(y), f64::from(z))),
            half_m: 1.75,
        };
        // Half a car is 1.05 m, half the lane 1.75 m, and 0.1 m stays free.
        assert_eq!(numbers(&parking, [true; 2], &[along(2.95, 0.0)]).len(), 6);
        assert!(numbers(&parking, [true; 2], &[along(2.85, 0.0)]).is_empty());
        // A bridge over it takes nothing.
        assert_eq!(numbers(&parking, [true; 2], &[along(0.0, 5.0)]).len(), 6);
        // One that crosses takes the spots it runs through.
        let across = Strip {
            from: WorldPos(DVec3::new(15.0, 0.0, -20.0)),
            to: WorldPos(DVec3::new(15.0, 0.0, 20.0)),
            half_m: 1.75,
        };
        assert_eq!(numbers(&parking, [true; 2], &[across]), [0, 1, 3, 4, 5]);
    }

    #[test]
    fn pieces_are_apart_by_their_nearest_points() {
        let v = Vec3::new;
        for (a, b, m) in [
            (
                [v(0., 0., 0.), v(6., 0., 0.)],
                [v(3., 0., -5.), v(3., 0., 5.)],
                0.0,
            ),
            (
                [v(0., 0., 0.), v(6., 0., 0.)],
                [v(3., 2., -5.), v(3., 2., 5.)],
                2.0,
            ),
            (
                [v(0., 0., 0.), v(6., 0., 0.)],
                [v(0., 0., 3.), v(9., 0., 3.)],
                3.0,
            ),
            (
                [v(0., 0., 0.), v(6., 0., 0.)],
                [v(9., 0., 4.), v(20., 0., 4.)],
                5.0,
            ),
            (
                [v(0., 0., 0.), v(6., 0., 0.)],
                [v(20., 0., 4.), v(9., 0., 4.)],
                5.0,
            ),
            (
                [v(0., 0., 0.), v(6., 0., 0.)],
                [v(8., 0., 0.), v(8., 0., 0.)],
                2.0,
            ),
        ] {
            for (a, b) in [(a, b), (b, a), ([a[1], a[0]], b)] {
                assert!((apart_m(a, b) - m).abs() < 1e-5, "{a:?} {b:?}: {m}");
            }
        }
    }

    #[test]
    fn the_dice_are_even_and_each_spot_has_its_own() {
        let key = |road, lane, reverse, index| SpotKey {
            lane: LaneKey {
                road,
                lane,
                reverse,
            },
            index,
        };
        let one = draw(7, key(3, 1, false, 12));
        assert_eq!(one.taken, draw(7, key(3, 1, false, 12)).taken);
        for other in [
            draw(8, key(3, 1, false, 12)),
            draw(7, key(4, 1, false, 12)),
            draw(7, key(3, 2, false, 12)),
            draw(7, key(3, 1, true, 12)),
            draw(7, key(3, 1, false, 13)),
        ] {
            assert_ne!(one.appearance_seed, other.appearance_seed);
        }
        let draws: Vec<Draw> = (0..100)
            .flat_map(|road| (0..100).map(move |i| draw(1, key(road, 0, false, i))))
            .collect();
        for of in [
            (|d| d.taken) as fn(&Draw) -> f32,
            |d| d.model,
            |d| d.place[0] / 2.0 + 0.5,
            |d| d.place[1] / 2.0 + 0.5,
        ] {
            for share in [0.1, 0.5, 0.9] {
                let below = draws.iter().filter(|d| of(d) < share).count() as f32 / 1e4;
                assert!((below - share).abs() < 0.02, "{below} below {share}");
            }
        }
    }

    #[test]
    fn after_one_that_left_there_is_another() {
        let spot = SpotKey {
            lane: LaneKey {
                road: 3,
                lane: 1,
                reverse: false,
            },
            index: 12,
        };
        let first = draw(7, spot);
        let same = draw_after(7, spot, 0);
        assert_eq!(first.appearance_seed, same.appearance_seed);
        let mut seeds = vec![first.appearance_seed];
        for times in 1..50 {
            let other = draw_after(7, spot, times);
            assert_eq!(other.taken, first.taken);
            assert!(!seeds.contains(&other.appearance_seed));
            seeds.push(other.appearance_seed);
        }
    }

    #[test]
    fn a_car_stays_in_its_spot() {
        let mut out = Vec::new();
        spots_of(&straight([0.0, 6.0]), [true; 2], &[], &mut out);
        let spot = out[0];
        assert!(fits(&spot, 2.3, 5.2, 2.1));
        assert!(!fits(&spot, 2.3, 5.21, 2.0));
        assert!(!fits(&spot, 2.3, 4.0, 2.11));
        for (length, width) in [(5.2, 2.1), (4.0, 1.7)] {
            for draw in [[1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]] {
                let off = place_in(&spot, 2.3, length, width, draw).relative_to(spot.middle);
                assert!(off.x.abs() + length / 2.0 <= 3.0 - FREE_END_M + 1e-4);
                assert!(off.z.abs() + width / 2.0 <= 1.15 - FREE_SIDE_M + 1e-4);
                assert!(off.x.abs() <= ALONG_M);
                // To the right of the way it faces.
                assert_eq!(off.z > 0.0, draw[1] > 0.0);
            }
        }
    }
}
