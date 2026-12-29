//! Routes and nearest lanes in towns (NAV-27): a planner that is kept, or that searches in parts,
//! gives what a new one gives, and nobody finds a quicker way or a nearer lane.

#[path = "../../euc_population/tests/support/roads.rs"]
mod roads;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{
    ConnectorKind, LaneChunkKey, LaneCost, LaneFollower, LaneGraph, LaneId, LaneKind, LaneKindMask,
    LanePlanner, LaneSettings, NavError, SignalState,
};
use euc_verify_harness::bench;
use roads::*;

fn rng(name: &str) -> Rng {
    Rng::stream(27, StreamId::from_name(name))
}

/// Streets with a bus lane and pavements on both sides.
fn bus_town(side: usize) -> Roads {
    use euc_nav_build::LaneTravel::{Backward, Both, Forward};
    let lanes = [
        Line(-9.0, Both, LaneKind::Sidewalk, 2.0),
        Line(-5.25, Backward, LaneKind::Bus, 3.5),
        Line(-1.75, Backward, LaneKind::Car, 3.0),
        Line(1.75, Forward, LaneKind::Car, 3.5),
        Line(5.25, Forward, LaneKind::Bus, 3.5),
        Line(9.0, Both, LaneKind::Sidewalk, 2.0),
    ];
    let mut r = Roads::default();
    for at in 0..side * side {
        r.junction((at % side) as f32 * 110.0, (at / side) as f32 * 110.0);
    }
    for at in 0..side * side {
        // Not every street is as fast, so the quickest way is not the shortest.
        let limit_mps = if at % 3 == 0 { 8.3 } else { LIMIT_MPS };
        if at % side + 1 < side {
            r.lines(End::At(at), End::At(at + 1), &lanes, limit_mps);
        }
        if at / side + 1 < side {
            r.lines(End::At(at), End::At(at + side), &lanes, LIMIT_MPS);
        }
    }
    r
}

/// Some lanes jammed, some lights red.
fn busy(mut g: LaneGraph, rng: &mut Rng) -> LaneGraph {
    let ids: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
    for id in ids {
        if rng.range_u32(0..8) == 0 {
            g.set_congestion(id, rng.f32() * 40.0);
        }
    }
    let slots: Vec<_> = g.signal_slots().collect();
    for slot in slots {
        if rng.range_u32(0..2) == 0 {
            g.set_signal_state(slot, SignalState::Red);
        }
    }
    g
}

fn towns() -> [LaneGraph; 3] {
    let mut rng = rng("towns");
    [grid(12, 100.0), wide_grid(8, 100.0), bus_town(7)].map(|r| busy(r.graph(), &mut rng))
}

fn cost(rng: &mut Rng) -> LaneCost {
    let kinds = [
        LaneKindMask::of(LaneKind::Car),
        LaneKindMask::of(LaneKind::Car).with(LaneKind::Bus),
        LaneKindMask::of(LaneKind::Sidewalk),
    ];
    let one_of = |rng: &mut Rng, of: [f32; 3]| of[rng.range_u32(0..3) as usize];
    LaneCost {
        kinds: kinds[rng.range_u32(0..3) as usize],
        width_m: one_of(rng, [0.0, 0.0, 3.2]),
        min_turn_radius_m: one_of(rng, [0.0, 0.0, 9.0]),
        congestion_weight: one_of(rng, [1.0, 0.0, 3.0]),
        signal_weight: one_of(rng, [0.0, 0.0, 15.0]),
    }
}

/// A route to ask for: a lane and a place on it at both ends.
type Ends = [(LaneId, f32); 2];

/// Two places: near each other, on one lane, or anywhere. Now and then one of them cannot be used.
fn ends(g: &LaneGraph, lanes: &[LaneId], rng: &mut Rng) -> Ends {
    let place = |rng: &mut Rng, id: LaneId| (id, rng.f32() * g.lane(id).unwrap().length_m());
    let any = |rng: &mut Rng| lanes[rng.range_u32(0..lanes.len() as u32) as usize];
    let from = any(rng);
    let from = place(rng, from);
    let to = match rng.range_u32(0..4) {
        0 => from.0,
        1 => {
            let near = g.lane(from.0).unwrap().point_at(from.1);
            let off = Vec3::new(rng.f32() * 300.0 - 150.0, 0.0, rng.f32() * 300.0 - 150.0);
            let kinds = LaneKindMask::of(g.lane(from.0).unwrap().kind());
            g.nearest_lane(near.offset(off), Vec3::ZERO, kinds)
                .unwrap()
                .0
        }
        _ => any(rng),
    };
    [from, place(rng, to)]
}

/// `each` in every town, `count` in all.
fn pairs(count: u32, mut each: impl FnMut(&LaneGraph, Ends, LaneCost)) {
    let mut rng = rng("pairs");
    for g in &towns() {
        let lanes: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
        for _ in 0..count / 3 {
            let of = ends(g, &lanes, &mut rng);
            let mut cost = cost(&mut rng);
            if rng.range_u32(0..4) > 0 {
                cost.kinds = cost.kinds.with(g.lane(of[0].0).unwrap().kind());
            }
            each(g, of, cost);
        }
    }
}

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// `each` at places in the streets, just between two lanes, at the corners of chunks and far off.
fn places(
    g: &LaneGraph,
    count: u32,
    rng: &mut Rng,
    mut each: impl FnMut(WorldPos, Vec3, LaneKindMask),
) {
    let lanes: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
    for i in 0..count {
        let lane = g
            .lane(lanes[rng.range_u32(0..lanes.len() as u32) as usize])
            .unwrap();
        let on = lane.point_at(rng.f32() * lane.length_m());
        let off = |rng: &mut Rng, m: f32| (rng.f32() - 0.5) * 2.0 * m;
        let pos = match i % 6 {
            0 | 1 => on.offset(Vec3::new(off(rng, 8.0), off(rng, 2.0), off(rng, 8.0))),
            // The ends of lanes, where the next ones begin.
            2 => lane.point_at(lane.length_m()),
            // Half way to the lane beside it: both are as near.
            3 => match lane.left().and_then(|id| g.lane(id)) {
                Some(left) => {
                    let to = left.point_at(left.project(on).0).relative_to(on);
                    on.offset(to * 0.5)
                }
                None => on,
            },
            4 => {
                let cell = |v: f64| (v / f64::from(CELL_M)).round() * f64::from(CELL_M);
                at(cell(on.0.x), cell(on.0.z))
            }
            _ => on.offset(Vec3::new(off(rng, 20_000.0), 0.0, off(rng, 20_000.0))),
        };
        let heading = if i % 2 == 0 {
            Vec3::ZERO
        } else {
            Vec3::new(off(rng, 1.0), 0.0, off(rng, 1.0))
        };
        let kinds = match i / 6 % 4 {
            0 => LaneKindMask::ALL,
            1 => LaneKindMask::of(LaneKind::Bus),
            2 => LaneKindMask::of(LaneKind::Sidewalk),
            _ => LaneKindMask::of(LaneKind::Car),
        };
        each(pos, heading, kinds);
    }
}

/// As a new planner finds it, in one go.
#[test]
fn a_kept_planner_gives_the_same_routes() {
    let mut kept = LanePlanner::new();
    let (mut found, mut none) = (0, 0);
    pairs(3_000, |g, [from, to], cost| {
        let new = g.route(from, to, &cost);
        assert_eq!(
            kept.route(g, from, to, &cost),
            new,
            "{from:?} {to:?} {cost:?}"
        );
        if new.is_ok() {
            found += 1;
        } else {
            none += 1;
        }
    });
    assert!(found > 1_500 && none > 500, "{found} {none}");
}

#[test]
fn a_route_in_parts_is_the_same() {
    let mut kept = LanePlanner::new();
    let mut parted = 0;
    pairs(300, |g, [from, to], cost| {
        let whole = g.route(from, to, &cost);
        let mut uses = Vec::new();
        for part in [u32::MAX, 1, 7, 600] {
            if let Err(e) = kept.begin(g, from, to, &cost) {
                assert_eq!(Err(e), whole);
                return;
            }
            let (mut used, mut parts) = (0u64, 0);
            let route = loop {
                let mut left = part;
                let done = kept.go_on(g, &mut left);
                used += u64::from(part - left);
                parts += 1;
                match done {
                    Some(route) => break route,
                    None => assert_eq!(left, 0),
                }
            };
            assert_eq!(route, whole);
            parted += u32::from(part == 600 && parts > 1);
            uses.push(used);
            // It is done.
            let none = kept.go_on(g, &mut { 1 });
            assert_eq!(none, Some(Err(NavError::NoLaneRoute)));
        }
        assert!(uses.iter().all(|u| *u == uses[0]), "{uses:?}");
    });
    assert!(parted > 10, "{parted}");
}

/// The least time from `from` to `to`, by looking at every way in the order of its time. As a route,
/// it enters no lane twice in the same way. To start on one is not to enter it.
fn plain_search(g: &LaneGraph, from: (LaneId, f32), to: (LaneId, f32)) -> Option<f64> {
    let is_car = |id: LaneId| g.lane(id).is_some_and(|l| l.kind() == LaneKind::Car);
    let speed = |id: LaneId| g.lane(id).unwrap().speed_limit_mps();
    let settings = *g.settings();
    // Time in ns, so that it has an order; the lane, whether it was entered by a change, and where;
    // whether it is the start.
    let ns = |s: f64| (s * 1.0e9).round() as u64;
    let mut open = BTreeSet::from([(0u64, from.0, false, from.1.to_bits(), true)]);
    let mut done = BTreeSet::new();
    let mut best: Option<u64> = None;
    while let Some((t, id, changed, entry, is_start)) = open.pop_first() {
        if best.is_some_and(|best| best <= t) {
            break;
        }
        if !is_start && !done.insert((id, changed)) {
            continue;
        }
        let (lane, v, entry_m) = (g.lane(id).unwrap(), speed(id), f32::from_bits(entry));
        let takes = |m: f32, v: f32| ns(f64::from(m / v));
        if id == to.0 && entry_m <= to.1 + 0.01 {
            let there = t + takes((to.1 - entry_m).max(0.0), v);
            best = Some(best.map_or(there, |best| best.min(there)));
        }
        for c in g.successors(id).iter().filter(|c| is_car(c.to)) {
            let mut step = takes(lane.length_m() - entry_m, v);
            step += takes(c.length_m, v.min(speed(c.to)));
            if c.kind != ConnectorKind::Continue {
                step += ns(f64::from(settings.junction_penalty_s));
            }
            open.insert((t + step, c.to, false, 0, false));
        }
        let sides = [lane.left(), lane.right()].into_iter().flatten();
        for side in sides.filter(|id| !changed && is_car(*id)) {
            let blend_m = settings.change_length_m;
            let length_m = g.lane(side).unwrap().length_m();
            let at_m = (entry_m + blend_m) * (length_m / lane.length_m());
            if at_m <= length_m - 1.0 {
                let step = takes(blend_m, v.min(speed(side)));
                let step = step + ns(f64::from(settings.change_penalty_s));
                open.insert((t + step, side, true, at_m.to_bits(), false));
            }
        }
    }
    best.map(|ns| ns as f64 * 1.0e-9)
}

#[test]
fn no_route_is_quicker() {
    let g = grid(6, 100.0).graph();
    let mut rng = rng("quicker");
    let lanes: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
    let mut found = 0;
    for i in 0..400 {
        let [mut from, mut to] = ends(&g, &lanes, &mut rng);
        if i >= 200 {
            // Behind the start, on the same lane.
            let part = 0.1 + 0.8 * rng.f32();
            to = (from.0, from.1 * part);
            from.1 = from.1.max(1.0);
        }
        let route = g.route(from, to, &LaneCost::default());
        let best = plain_search(&g, from, to);
        assert_eq!(route.is_ok(), best.is_some());
        if let (Ok(route), Some(best)) = (route, best) {
            assert!(
                (f64::from(route.cost_s) - best).abs() < 1.0e-3,
                "{from:?} {to:?}: {} against {best}",
                route.cost_s
            );
            found += 1;
        }
    }
    assert!(found > 350, "{found}");
}

/// The place nearest to its beginning at which each lane can be entered from a place, for what may be
/// used, by looking again at a lane as long as that gets earlier: for each lane as entered at its
/// beginning, and by a change.
fn can_be_reached(
    g: &LaneGraph,
    from: (LaneId, f32),
    kinds: LaneKindMask,
) -> BTreeMap<(LaneId, bool), f32> {
    let may = |id: LaneId| g.lane(id).is_some_and(|l| kinds.contains(l.kind()));
    let blend_m = g.settings().change_length_m;
    let mut first: BTreeMap<(LaneId, bool), f32> = BTreeMap::new();
    let mut open = vec![(from.0, false, from.1)];
    while let Some((id, changed, entry_m)) = open.pop() {
        let known = first.entry((id, changed)).or_insert(f32::INFINITY);
        if *known <= entry_m {
            continue;
        }
        *known = entry_m;
        let lane = g.lane(id).unwrap();
        open.extend(
            (g.successors(id).iter())
                .filter(|c| may(c.to))
                .map(|c| (c.to, false, 0.0)),
        );
        let sides = [lane.left(), lane.right()].into_iter().flatten();
        for side in sides.filter(|id| !changed && may(*id)) {
            let length_m = g.lane(side).unwrap().length_m();
            let at_m = (entry_m + blend_m) * (length_m / lane.length_m());
            if at_m <= length_m - 1.0 {
                open.push((side, true, at_m));
            }
        }
    }
    first
}

fn has_a_way(g: &LaneGraph, [from, to]: Ends, kinds: LaneKindMask) -> bool {
    let first = can_be_reached(g, from, kinds);
    [false, true]
        .iter()
        .filter_map(|changed| first.get(&(to.0, *changed)))
        .any(|entry_m| *entry_m <= to.1 + 0.01)
}

#[test]
fn behind_on_its_own_lane() {
    let g = grid(6, 100.0).graph();
    let cost = LaneCost::default();
    let mut planner = LanePlanner::new();
    let (mut round, mut none) = (0, 0);
    for (id, lane) in g.lanes() {
        let from_m = 0.8 * lane.length_m();
        if from_m < 31.0 {
            continue;
        }
        let ends = [(id, from_m), (id, from_m - 30.0)];
        let route = planner.route(&g, ends[0], ends[1], &cost);
        assert_eq!(route.is_ok(), has_a_way(&g, ends, cost.kinds), "{ends:?}");
        let Ok(route) = route else {
            none += 1;
            continue;
        };
        round += 1;
        let (first, last) = (route.steps[0], route.steps.last().unwrap());
        assert!(route.steps.len() > 4 && first.lane == id && last.lane == id);
        assert_eq!((first.from_m, first.to_m), (from_m, lane.length_m()));
        assert_eq!(last.to_m, from_m - 30.0);
        let end = route.points.last().unwrap().pos;
        assert!(end.distance(lane.point_at(from_m - 30.0)) < 0.01);
        // The road has no gap and never goes back.
        for pair in route.points.windows(2) {
            let step_m = pair[1].along_m - pair[0].along_m;
            assert!(step_m > 0.0, "{pair:?}");
            assert!((pair[0].pos.distance(pair[1].pos) - step_m).abs() < 0.01);
        }
        // Whoever follows it comes to its end.
        let mut follower = LaneFollower::new();
        let (mut at_m, mut told_m) = (0.0, 0.0);
        loop {
            let told = follower.target(&g, &route, route.point_at(at_m), 10.0);
            assert!(
                told.along_m >= told_m && (told.along_m - at_m).abs() < 0.5,
                "{told:?} at {at_m}"
            );
            told_m = told.along_m;
            if told.arrived {
                break;
            }
            assert!(at_m < route.length_m);
            at_m += 0.5;
        }
        // Ahead on the same lane there is nothing to go round for.
        let ahead = planner.route(&g, ends[1], ends[0], &cost).unwrap();
        assert_eq!(ahead.steps.len(), 1);
    }
    println!("{round} lanes lead round, {none} do not");
    assert!(round > 100 && round > 9 * none, "{round} {none}");
}

/// A lane that was reached by a change is not tried again from further back. How often that hides a
/// way: a look at each lane from as early a place as can be finds at least what the planner does.
#[test]
fn why_there_is_none() {
    let (mut none, mut missed) = (0, 0);
    let mut planner = LanePlanner::new();
    pairs(6_000, |g, of, cost| {
        let cost = LaneCost {
            kinds: cost.kinds,
            ..LaneCost::default()
        };
        let may = |(id, _): (LaneId, f32)| cost.kinds.contains(g.lane(id).unwrap().kind());
        if none == 300 || !of.into_iter().all(may) {
            return;
        }
        let found = planner.route(g, of[0], of[1], &cost).is_ok();
        if found && none % 10 > 0 {
            return;
        }
        let is_there = has_a_way(g, of, cost.kinds);
        assert!(is_there || !found, "{of:?}");
        none += u32::from(!found);
        missed += u32::from(is_there && !found);
    });
    println!("of {none} pairs without a route {missed} have one");
    assert!(none >= 100, "{none}");
}

#[test]
fn chunks_come_and_go() {
    let chunks = grid(6, 100.0).chunks();
    let mut g = graph_of(chunks.clone());
    let mut out = BTreeSet::new();
    let mut rng = rng("chunks");
    let mut kept = LanePlanner::new();
    let cost = LaneCost::default();
    let (mut found, mut ended) = (0, 0);
    for _ in 0..200 {
        let lanes: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
        let [from, to] = ends(&g, &lanes, &mut rng);
        let began = kept.begin(&g, from, to, &cost).is_ok();
        let done = began && kept.go_on(&g, &mut { 5 }).is_some();
        // While it is under way one goes or comes.
        let i = rng.range_u32(0..chunks.len() as u32) as usize;
        if out.remove(&i) {
            g.insert_chunk(chunks[i].clone()).unwrap();
        } else {
            out.insert(i);
            assert!(g.remove_chunk(chunks[i].key));
        }
        if began && !done {
            let end = kept.go_on(&g, &mut { u32::MAX });
            assert_eq!(end, Some(Err(NavError::LanesChanged)));
            ended += 1;
        }
        let lanes: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
        let [from, to] = ends(&g, &lanes, &mut rng);
        let route = kept.route(&g, from, to, &cost);
        assert_eq!(route, g.route(from, to, &cost));
        found += u32::from(route.is_ok());
    }
    assert!(found > 50 && ended > 100, "{found} {ended}");

    // Another graph than the one it began with, also one with as many changes and slots.
    let big = graph_of(chunks.clone());
    let mut other = graph_of(chunks);
    let keys: Vec<LaneChunkKey> = other.chunk_keys().collect();
    let mut same = big.clone();
    assert!(same.remove_chunk(keys[0]) && other.remove_chunk(keys[8]));
    assert_eq!(
        (same.revision(), same.slot_count()),
        (other.revision(), other.slot_count())
    );
    let small = cross(100.0).graph();
    let empty = LaneGraph::new(LaneSettings::default());
    for (begins, goes_on) in [
        (&big, &small),
        (&small, &big),
        (&big, &empty),
        (&same, &other),
        (&other, &same),
    ] {
        let lanes: Vec<LaneId> = begins.lanes().map(|(id, _)| id).collect();
        for _ in 0..50 {
            let [from, to] = ends(begins, &lanes, &mut rng);
            if kept.begin(begins, from, to, &cost).is_err() {
                continue;
            }
            if kept.go_on(begins, &mut { 3 }).is_none() {
                let end = kept.go_on(goes_on, &mut { u32::MAX }).unwrap();
                let may_be = goes_on.revision() == begins.revision();
                assert!(may_be || end == Err(NavError::LanesChanged));
            }
            let route = kept.route(begins, from, to, &cost);
            assert_eq!(route, begins.route(from, to, &cost));
        }
    }
}

/// The first lane by slot of those that are nearest.
fn looked_at_all(
    g: &LaneGraph,
    pos: WorldPos,
    heading: Vec3,
    kinds: LaneKindMask,
) -> Option<(LaneId, f32)> {
    let mut best: Option<(LaneId, f32, f32)> = None;
    for (id, lane) in g.lanes().filter(|(_, l)| kinds.contains(l.kind())) {
        let points: Vec<WorldPos> = lane.points().collect();
        let mut along_m = 0.0;
        for w in points.windows(2) {
            let way = w[1].relative_to(w[0]);
            let to = pos.relative_to(w[0]);
            let t = (to.dot(way) / way.dot(way)).clamp(0.0, 1.0);
            let off_m = (to - way * t).length();
            let goes = Vec3::new(way.x, 0.0, way.z).dot(heading) >= 0.0;
            if goes && best.is_none_or(|b| off_m < b.2) {
                best = Some((id, along_m + t * way.length(), off_m));
            }
            along_m += way.length();
        }
    }
    best.map(|(id, _, off_m)| (id, off_m))
}

#[test]
fn the_nearest_lane_is_the_same() {
    let mut rng = rng("nearest");
    let mut found = 0;
    for roads in [grid(12, 100.0), wide_grid(8, 100.0), bus_town(7)] {
        let chunks = roads.chunks();
        let mut g = graph_of(chunks.clone());
        for round in 0..3 {
            places(&g, 560, &mut rng, |pos, heading, kinds| {
                let asked = g.nearest_lane(pos, heading, kinds);
                let best = looked_at_all(&g, pos, heading, kinds);
                assert_eq!(asked.map(|a| a.0), best.map(|b| b.0), "{pos:?}");
                let (Some((id, at_m)), Some((_, off_m))) = (asked, best) else {
                    return;
                };
                let off = g.lane(id).unwrap().point_at(at_m).distance(pos);
                let most = 1.0e-3 + off * 1.0e-6;
                assert!((off - f64::from(off_m)).abs() < most, "{pos:?}: {off}");
                found += 1;
            });
            // Some go and come again, so that the slots are in another order than the chunks. In the
            // last round some are missing.
            let some: Vec<_> = chunks.iter().skip(round).step_by(3).collect();
            for chunk in &some {
                assert!(g.remove_chunk(chunk.key));
            }
            if round == 0 {
                for chunk in some.into_iter().rev() {
                    g.insert_chunk(chunk.clone()).unwrap();
                }
            }
        }
    }
    assert!(found > 3_000, "{found}");
}

fn spread(name: &str, ms: &mut [f64]) {
    ms.sort_unstable_by(f64::total_cmp);
    let of = |share: usize| ms[(ms.len() - 1) * share / 100];
    println!(
        "{name}: median {:.4} ms, p95 {:.4}, worst {:.4}",
        of(50),
        of(95),
        of(100)
    );
}

/// In the middle of a town of 2,025 junctions: 300 places in the streets, and others so far from them.
fn far_apart(rng: &mut Rng, m: f64) -> Vec<[WorldPos; 2]> {
    let one = |_| {
        let mut middle = || 1_200.0 + 2_000.0 * rng.f64();
        let from = at(middle(), middle());
        let (sin, cos) = (rng.f64() * std::f64::consts::TAU).sin_cos();
        [from, at(from.0.x + cos * m, from.0.z + sin * m)]
    };
    (0..300).map(one).collect()
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)] // Times a call; asserts nothing on it.
fn bench_nearest_lane() {
    let _alone = bench::exclusive();
    let g = grid(45, 100.0).graph();
    let places = far_apart(&mut rng("bench"), 800.0);
    let cars = LaneKindMask::of(LaneKind::Car);
    let mut calls = Vec::new();
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let start = calls.len();
            for [pos, _] in &places {
                let begun = Instant::now();
                std::hint::black_box(g.nearest_lane(*pos, Vec3::ZERO, cars));
                calls.push(begun.elapsed().as_secs_f64() * 1_000.0);
            }
            calls[start..].iter().sum::<f64>() / places.len() as f64
        })
        .collect();
    bench::record("euc_nav::bench_nearest_lane", "ms", &samples);
    spread("one call", &mut calls);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)] // Times a call; asserts nothing on it.
fn bench_lane_route() {
    let _alone = bench::exclusive();
    let g = grid(45, 100.0).graph();
    let cost = LaneCost::default();
    let mut kept = LanePlanner::new();
    for m in [200.0, 2_000.0, 800.0] {
        let near = |pos| g.nearest_lane(pos, Vec3::ZERO, cost.kinds).unwrap();
        let pairs = far_apart(&mut rng("bench"), m);
        let pairs: Vec<Ends> = pairs.into_iter().map(|of| of.map(near)).collect();
        let (mut calls, mut nodes) = (Vec::new(), 0u64);
        let samples: Vec<f64> = (0..bench::sample_count())
            .map(|_| {
                let start = calls.len();
                for [from, to] in &pairs {
                    let mut left = u32::MAX;
                    let begun = Instant::now();
                    kept.begin(&g, *from, *to, &cost).unwrap();
                    let _ = std::hint::black_box(kept.go_on(&g, &mut left));
                    calls.push(begun.elapsed().as_secs_f64() * 1_000.0);
                    nodes += u64::from(u32::MAX - left);
                }
                calls[start..].iter().sum::<f64>() / pairs.len() as f64
            })
            .collect();
        if m == 800.0 {
            bench::record("euc_nav::bench_lane_route", "ms", &samples);
        }
        let us = calls.iter().sum::<f64>() * 1_000.0 / nodes as f64;
        spread(&format!("{m} m, {us:.3} us a node"), &mut calls);
    }

    // Round the block, to 30 m behind the start; and to a street that no way leads to, which takes a
    // look at every lane there is.
    let mut roads = grid(45, 100.0);
    roads.street(End::Open(0.0, -300.0), End::Open(300.0, -300.0), TWO_WAY);
    let g = roads.graph();
    let near = |pos| g.nearest_lane(pos, Vec3::ZERO, cost.kinds).unwrap();
    let apart = near(at(150.0, -300.0));
    let mut calls = [Vec::new(), Vec::new()];
    for [pos, _] in far_apart(&mut rng("bench"), 800.0) {
        let (id, at_m) = near(pos);
        let from = (id, at_m.max(31.0).min(g.lane(id).unwrap().length_m()));
        let behind = (id, (from.1 - 30.0).max(0.0));
        for (to, calls) in [behind, apart].into_iter().zip(&mut calls) {
            let begun = Instant::now();
            let route = std::hint::black_box(kept.route(&g, from, to, &cost));
            calls.push(begun.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(route.is_ok(), to.0 == id);
        }
    }
    spread("30 m behind the start", &mut calls[0]);
    spread("no way", &mut calls[1]);
}
