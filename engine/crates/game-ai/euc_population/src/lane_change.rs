//! How a car changes lanes (POP-15): how long it takes, the line it drives, which lane it needs
//! and whether another one is quicker.
//!
//! These are the parts [`TrafficFlow`](crate::TrafficFlow) decides with. They hold no state.

use euc_nav::{ConnectorKind, LaneGraph, LaneId, LaneKind};

/// Pieces of road along which the end of a lane is looked for.
const LOOK_PIECES: usize = 8;
/// The least length of a change is this and the body: the way over from standing.
const LEAST_M: f32 = 12.0;
/// At speed a change takes this long.
const TAKES_S: f32 = 3.5;
/// So much of a change is done before the car is past the back of one ahead on its old lane. At
/// 0.8 a lorry would be 4 cm from another one in lanes of 3 m.
pub(crate) const PAST: f32 = 0.9;
/// Road to spare in front of the last place where a change still fits.
pub(crate) const SPARE_M: f32 = 1.0;
/// No change for a gain this soon after the last one, or cars would weave.
pub(crate) const PAUSE_S: f32 = 6.0;
/// How long a car stands at the end of its lane before it asks to be let in.
pub(crate) const ASKS_AFTER_S: f32 = 2.0;
/// A car that was let in this long and did not go is given up, so that a lane that goes on never
/// waits for ever.
pub(crate) const GIVEN_UP_S: f32 = 10.0;
/// Each car looks for another lane this many times a second.
pub(crate) const LOOKS_HZ: u32 = 4;
/// What the car behind may have to brake for a change that is needed, and for one that pays.
pub(crate) const NEEDED_MPS2: f32 = 3.0;
pub(crate) const PAYS_MPS2: f32 = 2.0;
/// A driver lets one in if this is enough to stay behind it, and goes on while
/// [`NEEDED_MPS2`] is.
pub(crate) const LETS_IN_MPS2: f32 = 2.0;

/// The length of a change that begins at this speed. It is a length and not a time, so that a
/// car that stops also stops moving sideways.
pub(crate) fn change_m(length_m: f32, speed_mps: f32) -> f32 {
    (LEAST_M + length_m).max(TAKES_S * speed_mps)
}

/// The road from which `count` changes, one after the other, still fit. Between two of them the
/// back comes over.
pub(crate) fn changes_m(count: u8, length_m: f32) -> f32 {
    let count = f32::from(count);
    count * change_m(length_m, 0.0) + (count - 1.0) * length_m
}

/// The part of the way across at `p`, 0 to 1, and how fast it grows there.
pub(crate) fn across(p: f32) -> (f32, f32) {
    let p = p.clamp(0.0, 1.0);
    (p * p * (3.0 - 2.0 * p), 6.0 * p * (1.0 - p))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

/// The car lane beside this one, if a car may change into it.
pub(crate) fn beside(lanes: &LaneGraph, lane: LaneId, side: Side) -> Option<LaneId> {
    let l = lanes.lane(lane)?;
    let to = match side {
        Side::Left => l.left(),
        Side::Right => l.right(),
    }?;
    let is_car = lanes.lane(to)?.kind() == LaneKind::Car;
    is_car.then_some(to)
}

/// The same lane in the next cell.
pub(crate) fn next_piece(lanes: &LaneGraph, lane: LaneId) -> Option<LaneId> {
    let on = lanes.successors(lane).iter();
    let mut on = on.filter(|c| c.kind == ConnectorKind::Continue && is_car(lanes, c.to));
    on.next().map(|c| c.to)
}

fn is_car(lanes: &LaneGraph, lane: LaneId) -> bool {
    lanes.lane(lane).is_some_and(|l| l.kind() == LaneKind::Car)
}

/// The road from the start of a lane to where it ends for good. None for a lane that leads on.
/// One that has not ended after [`LOOK_PIECES`] leads on.
pub(crate) fn ends_after_m(lanes: &LaneGraph, lane: LaneId) -> Option<f32> {
    let (mut id, mut end_m) = (lane, 0.0);
    for _ in 0..LOOK_PIECES {
        let ways = lanes.successors(id).iter();
        let through = |c: &euc_nav::LaneConnector| c.kind != ConnectorKind::Continue;
        if ways.clone().any(|c| through(c) && is_car(lanes, c.to)) {
            return None;
        }
        end_m += lanes.lane(id)?.length_m();
        match next_piece(lanes, id) {
            Some(next) => id = next,
            None => return Some(end_m),
        }
    }
    None
}

/// The side to go to and how many lanes, for a car in a lane that leads nowhere: to the nearest
/// one that leads on, and to the left if two are as near. None for a lane that leads on, and
/// where none does.
pub(crate) fn needs(lanes: &LaneGraph, lane: LaneId) -> Option<(Side, u8)> {
    ends_after_m(lanes, lane)?;
    let mut at = [Some(lane); 2];
    for count in 1..=u8::MAX {
        for (at, side) in at.iter_mut().zip([Side::Left, Side::Right]) {
            *at = at.and_then(|id| beside(lanes, id, side));
            if at.is_some_and(|id| ends_after_m(lanes, id).is_none()) {
                return Some((side, count));
            }
        }
        if at == [None; 2] {
            break;
        }
    }
    None
}

/// What a change brings, in m/s² (MOBIL): the car's own gain, and `politeness` times that of the
/// car behind it on the new lane and the one behind it on the old. Each is before and after.
pub(crate) fn gain(own: [f32; 2], others: [[f32; 2]; 2], politeness: f32) -> f32 {
    let more = |[before, after]: [f32; 2]| after - before;
    more(own) + politeness * (more(others[0]) + more(others[1]))
}

#[cfg(test)]
mod tests {
    use euc_nav::LaneSettings;

    use super::*;
    use crate::roads::*;

    #[test]
    fn a_change_is_as_long_as_it_must_be() {
        for (length_m, speed_mps, want_m) in [
            (4.5, 0.0, 16.5),
            (4.5, 8.0, 28.0),
            (4.5, 33.0, 115.5),
            (12.0, 0.0, 24.0),
            (12.0, 8.0, 28.0),
            (12.0, 33.0, 115.5),
            (25.0, 0.0, 37.0),
            (25.0, 8.0, 37.0),
            (25.0, 33.0, 115.5),
        ] {
            assert_eq!(
                change_m(length_m, speed_mps),
                want_m,
                "{length_m} {speed_mps}"
            );
        }
        assert_eq!(changes_m(1, 4.5), 16.5);
        assert_eq!(changes_m(2, 4.5), 37.5);
    }

    #[test]
    fn the_way_across_begins_and_ends_straight() {
        assert_eq!(across(0.0), (0.0, 0.0));
        assert_eq!(across(0.5), (0.5, 1.5));
        assert_eq!(across(1.0), (1.0, 0.0));
        assert_eq!(across(1.5), across(1.0));
        assert_eq!(across(-1.0), across(0.0));
        for k in 1..100 {
            let p = k as f32 / 100.0;
            let slope = (across(p + 0.005).0 - across(p - 0.005).0) / 0.01;
            assert!((slope - across(p).1).abs() < 0.01, "{p}");
        }
    }

    /// `lanes` one way from x -`long_m` to a junction, from which `out` lanes go to the left.
    fn street(lanes: Lanes, long_m: f32, out: Lanes) -> Roads {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-long_m, 0.0), End::At(j), lanes);
        r.street(End::At(j), End::Open(0.0, -100.0), out);
        r
    }

    fn need_at(g: &LaneGraph, x: f32, z: f32) -> Option<(Side, u8)> {
        needs(g, lane_at(g, x, z, 1.0, 0.0).0)
    }

    #[test]
    fn a_lane_that_ends_needs_the_one_beside_it() {
        // Over two cell edges, at -160 and -320.
        let g = street(TWO_ONE_WAY, 400.0, ONE_WAY).graph();
        for x in [-20.0, -200.0, -380.0] {
            assert_eq!(need_at(&g, x, -1.75), None, "{x}");
            assert_eq!(need_at(&g, x, 1.75), Some((Side::Left, 1)), "{x}");
        }
        // The nearest of the lanes that go on, and the left one of two as near.
        let g = street(THREE_ONE_WAY, 100.0, ONE_WAY).graph();
        let three = [-3.5, 0.0, 3.5].map(|z| need_at(&g, -20.0, z));
        assert_eq!(three, [None, Some((Side::Left, 1)), Some((Side::Left, 2))]);
        let g = street(THREE_ONE_WAY, 100.0, TWO_ONE_WAY).graph();
        let three = [-3.5, 0.0, 3.5].map(|z| need_at(&g, -20.0, z));
        assert_eq!(three, [None, None, Some((Side::Left, 1))]);
    }

    #[test]
    fn where_every_lane_ends_none_is_better() {
        let mut r = Roads::default();
        r.street(End::Open(0.0, 0.0), End::Open(100.0, 0.0), TWO_ONE_WAY);
        let g = r.graph();
        assert_eq!([-1.75, 1.75].map(|z| need_at(&g, 50.0, z)), [None; 2]);
        let end_m = ends_after_m(&g, lane_at(&g, 50.0, 1.75, 1.0, 0.0).0);
        assert!((end_m.unwrap() - 100.0).abs() < 0.01);
    }

    #[test]
    fn a_lane_that_is_not_for_cars_is_no_way_out() {
        let mut chunks = street(THREE_ONE_WAY, 100.0, ONE_WAY).chunks();
        let mut kinds = |kind| {
            for lane in chunks.iter_mut().flat_map(|c| &mut c.lanes) {
                if lane.key.road == 0 && lane.key.lane == 1 {
                    lane.kind = kind;
                }
            }
            let mut g = LaneGraph::new(LaneSettings::default());
            for c in &chunks {
                g.insert_chunk(c.clone()).unwrap();
            }
            need_at(&g, -20.0, 3.5)
        };
        assert_eq!(kinds(LaneKind::Bus), None);
        assert_eq!(kinds(LaneKind::Car), Some((Side::Left, 2)));
    }

    #[test]
    fn a_gain_weighs_the_others() {
        // It gains 1, the one it goes before loses 2 and the one it leaves gains 0.5.
        let of = |politeness| gain([0.0, 1.0], [[1.0, -1.0], [0.0, 0.5]], politeness);
        assert_eq!(of(0.0), 1.0);
        assert_eq!(of(0.5), 0.25);
        assert_eq!(of(1.0), -0.5);
    }
}
