//! The lane cook (NAV-06): road lane runs and junctions, per cell, into `euc_nav` lane chunks.
//!
//! The input is plain data in the shape terrain's road cook writes (each lane's run through a
//! cell, the junctions centred in it); whoever owns the roads copies them in, so navigation and
//! terrain never name each other. A junction's curves join lanes that may lie in the cells
//! around it, so the cook reads every cell at once ([`cook_lane_chunks`]) or one cell with the
//! cells around it ([`cook_lane_cell`], the world's per-cell cook step, NAV-16).
//!
//! Output depends only on the input's content: cells, runs and junctions may come in any order.

use std::collections::{BTreeMap, BTreeSet};

use euc_math::{Vec3, WorldPos};
use euc_nav::{
    ChunkConnector, ChunkJunction, ChunkLane, JunctionId, LaneChunk, LaneChunkKey, LaneKey,
    LaneKind, LaneSettings, NavError,
};

/// Which way traffic runs on a lane run, relative to the way its road was drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum LaneTravel {
    Forward,
    Backward,
    Both,
}

/// One lane's run through one cell.
#[derive(Clone, PartialEq, Debug)]
pub struct LaneRunInput {
    /// The road spline's id in its world.
    pub road: u32,
    /// The lane's index on its road.
    pub lane: u8,
    pub kind: LaneKind,
    pub travel: LaneTravel,
    pub width_m: f32,
    pub speed_limit_mps: f32,
    /// Road distance where the run starts and ends, in the way the road was drawn.
    pub s_start_m: f32,
    pub s_end_m: f32,
    /// The lane's centre line from `s_start_m` to `s_end_m`, as offsets from the cell's
    /// origin; at least two points.
    pub points: Vec<Vec3>,
}

/// One road's mouth at a junction.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct JunctionArmInput {
    pub road: u32,
    /// Road distance of the mouth, where the road's lanes stop.
    pub s_m: f32,
}

/// A place where roads meet, centred in the cell.
#[derive(Clone, PartialEq, Debug)]
pub struct JunctionInput {
    pub id: u32,
    /// Its centre, as an offset from the cell's origin.
    pub pos: Vec3,
    pub radius_m: f32,
    /// The arms; an arm's index is its signal slot's.
    pub arms: Vec<JunctionArmInput>,
}

/// One cell's road data.
#[derive(Clone, PartialEq, Debug)]
pub struct LaneCellInput {
    pub chunk: LaneChunkKey,
    /// The position the cell's offsets are from.
    pub origin: WorldPos,
    pub runs: Vec<LaneRunInput>,
    pub junctions: Vec<JunctionInput>,
}

/// Lane ends this close along their road (centimetres) are the same place, as in the graph.
const JOIN_TOLERANCE_CM: i64 = 5;
/// Parallel lanes whose gap is within this of touching may change into each other.
const ADJACENT_SLACK_M: f32 = 0.5;
/// The radius recorded for a straight connector.
const STRAIGHT_RADIUS_M: f32 = 10_000.0;
/// Samples used to measure a connector's length and tightest radius.
const MEASURE_SAMPLES: usize = 64;

fn s_cm(s_m: f32) -> i64 {
    (f64::from(s_m) * 100.0).round() as i64
}

fn bad(reason: String) -> NavError {
    NavError::BadGeometry(reason)
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn check(cell: &LaneCellInput) -> Result<(), NavError> {
    let o = cell.origin.0;
    if !(o.x.is_finite() && o.y.is_finite() && o.z.is_finite()) {
        return Err(bad(format!(
            "lane cell {:#x}: origin is not a number",
            cell.chunk.0
        )));
    }
    for run in &cell.runs {
        let name = format!(
            "lane cell {:#x} road {} lane {}",
            cell.chunk.0, run.road, run.lane
        );
        if run.points.len() < 2 || !run.points.iter().all(|p| finite(*p)) {
            return Err(bad(format!(
                "{name}: fewer than two points, or one is not a number"
            )));
        }
        if !(run.width_m > 0.0
            && run.width_m.is_finite()
            && run.speed_limit_mps >= 0.0
            && run.speed_limit_mps.is_finite()
            && run.s_start_m >= 0.0
            && run.s_end_m > run.s_start_m
            && run.s_end_m.is_finite())
        {
            return Err(bad(format!("{name}: bad width, speed limit or span")));
        }
    }
    for j in &cell.junctions {
        if !finite(j.pos) || !(j.radius_m > 0.0 && j.radius_m.is_finite()) {
            return Err(bad(format!("junction {}: bad centre or radius", j.id)));
        }
        if j.arms.len() > usize::from(u8::MAX) + 1 {
            return Err(bad(format!("junction {}: more than 256 arms", j.id)));
        }
        if j.arms.iter().any(|a| !(a.s_m >= 0.0 && a.s_m.is_finite())) {
            return Err(bad(format!("junction {}: an arm has a bad distance", j.id)));
        }
    }
    Ok(())
}

fn dedupe(points: impl Iterator<Item = Vec3>) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::new();
    for p in points {
        if out.last().is_none_or(|q| (p - *q).length() > 1e-4) {
            out.push(p);
        }
    }
    out
}

fn length(points: &[Vec3]) -> f32 {
    points.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// The point half way along a polyline and the direction there.
fn midpoint(points: &[Vec3]) -> (Vec3, Vec3) {
    let half = length(points) * 0.5;
    let mut d = 0.0;
    for w in points.windows(2) {
        let seg = (w[1] - w[0]).length();
        if d + seg >= half && seg > 0.0 {
            let t = (half - d) / seg;
            return (w[0].lerp(w[1], t), (w[1] - w[0]).normalize_or_zero());
        }
        d += seg;
    }
    let n = points.len();
    (
        points[n - 1],
        (points[n - 1] - points[n - 2]).normalize_or_zero(),
    )
}

/// Right of travel, flat, with y up.
fn right_of(dir: Vec3) -> Vec3 {
    Vec3::new(-dir.z, 0.0, dir.x).normalize_or_zero()
}

fn nearest_on(points: &[Vec3], p: Vec3) -> Vec3 {
    let mut best = (points[0], f32::INFINITY);
    for w in points.windows(2) {
        let ab = w[1] - w[0];
        let len2 = ab.dot(ab);
        let t = if len2 > 0.0 {
            ((p - w[0]).dot(ab) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = w[0] + ab * t;
        let d = (p - q).length();
        if d < best.1 {
            best = (q, d);
        }
    }
    best.0
}

fn end_dir(points: &[Vec3]) -> Vec3 {
    let n = points.len();
    (points[n - 1] - points[n - 2]).normalize_or_zero()
}

fn start_dir(points: &[Vec3]) -> Vec3 {
    (points[1] - points[0]).normalize_or_zero()
}

/// The directed lanes of one cell, sorted by key and entry.
fn cell_lanes(cell: &LaneCellInput) -> Result<Vec<ChunkLane>, NavError> {
    let mut lanes = Vec::new();
    for run in &cell.runs {
        let points = dedupe(run.points.iter().copied());
        if points.len() < 2 {
            continue;
        }
        let mut make = |reverse: bool| {
            let (s_entry_m, s_exit_m, points) = if reverse {
                (
                    run.s_end_m,
                    run.s_start_m,
                    points.iter().rev().copied().collect(),
                )
            } else {
                (run.s_start_m, run.s_end_m, points.clone())
            };
            lanes.push(ChunkLane {
                key: LaneKey {
                    road: run.road,
                    lane: run.lane,
                    reverse,
                },
                kind: run.kind,
                width_m: run.width_m,
                speed_limit_mps: run.speed_limit_mps,
                s_entry_m,
                s_exit_m,
                points,
                left: None,
                right: None,
            });
        };
        if run.travel != LaneTravel::Backward {
            make(false);
        }
        if run.travel != LaneTravel::Forward {
            make(true);
        }
    }
    lanes.sort_by(|a, b| {
        (a.key, s_cm(a.s_entry_m))
            .cmp(&(b.key, s_cm(b.s_entry_m)))
            .then_with(|| a.s_entry_m.total_cmp(&b.s_entry_m))
    });
    for w in lanes.windows(2) {
        if (w[0].key, s_cm(w[0].s_entry_m)) == (w[1].key, s_cm(w[1].s_entry_m)) {
            return Err(bad(format!(
                "lane cell {:#x}: road {} lane {} has two runs from one place",
                cell.chunk.0, w[0].key.road, w[0].key.lane
            )));
        }
    }
    if lanes.len() > usize::from(u16::MAX) {
        return Err(bad(format!(
            "lane cell {:#x}: more than 65,535 lanes",
            cell.chunk.0
        )));
    }
    Ok(lanes)
}

/// Marks which lanes of a run may change into which: same road, way and span, kinds that share
/// a road, side by side.
fn link_neighbours(lanes: &mut [ChunkLane]) {
    let mut groups: BTreeMap<(u32, bool, i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, l) in lanes.iter().enumerate() {
        if l.kind.road_group().is_some() {
            groups
                .entry((
                    l.key.road,
                    l.key.reverse,
                    s_cm(l.s_entry_m),
                    s_cm(l.s_exit_m),
                ))
                .or_default()
                .push(i);
        }
    }
    let mut sides = vec![(None, None); lanes.len()];
    for members in groups.values() {
        for &a in members {
            let (p, dir) = midpoint(&lanes[a].points);
            let right = right_of(dir);
            let mut left_best: Option<(f32, usize)> = None;
            let mut right_best: Option<(f32, usize)> = None;
            for &b in members {
                if a == b || lanes[a].kind.road_group() != lanes[b].kind.road_group() {
                    continue;
                }
                let d = (nearest_on(&lanes[b].points, p) - p).dot(right);
                if d > 0.0 && right_best.is_none_or(|x| d < x.0) {
                    right_best = Some((d, b));
                }
                if d < 0.0 && left_best.is_none_or(|x| d > x.0) {
                    left_best = Some((d, b));
                }
            }
            let touching = |best: Option<(f32, usize)>| {
                best.filter(|(d, b)| {
                    let gap = (lanes[a].width_m + lanes[*b].width_m) * 0.5;
                    (d.abs() - gap).abs() <= ADJACENT_SLACK_M
                })
                .map(|(_, b)| b as u16)
            };
            sides[a] = (touching(left_best), touching(right_best));
        }
    }
    for (lane, (left, right)) in lanes.iter_mut().zip(sides) {
        lane.left = left;
        lane.right = right;
    }
}

fn bezier(p: [Vec3; 4], t: f32) -> Vec3 {
    let u = 1.0 - t;
    p[0] * (u * u * u) + p[1] * (3.0 * u * u * t) + p[2] * (3.0 * u * t * t) + p[3] * (t * t * t)
}

/// The tightest horizontal radius of a cubic Bezier, sampled.
fn min_radius(p: [Vec3; 4]) -> f32 {
    let mut best = STRAIGHT_RADIUS_M;
    for k in 0..=MEASURE_SAMPLES {
        let t = k as f32 / MEASURE_SAMPLES as f32;
        let u = 1.0 - t;
        let d1 = (p[1] - p[0]) * (3.0 * u * u)
            + (p[2] - p[1]) * (6.0 * u * t)
            + (p[3] - p[2]) * (3.0 * t * t);
        let d2 = (p[2] - p[1] * 2.0 + p[0]) * (6.0 * u) + (p[3] - p[2] * 2.0 + p[1]) * (6.0 * t);
        let speed2 = d1.x * d1.x + d1.z * d1.z;
        let cross = (d1.x * d2.z - d1.z * d2.x).abs();
        if speed2 > 1e-8 && cross > 1e-8 {
            best = best.min(speed2 * speed2.sqrt() / cross);
        }
    }
    best
}

/// A junction curve from `p0` heading `d0` to `p3` heading `d3`, sampled every `step_m`.
fn curve(p0: Vec3, d0: Vec3, p3: Vec3, d3: Vec3, step_m: f32) -> (Vec<Vec3>, f32) {
    let k = (p3 - p0).length() * 0.4;
    let ctrl = [p0, p0 + d0 * k, p3 - d3 * k, p3];
    let fine: Vec<Vec3> = (0..=MEASURE_SAMPLES)
        .map(|i| bezier(ctrl, i as f32 / MEASURE_SAMPLES as f32))
        .collect();
    let n = ((length(&fine) / step_m).ceil() as usize).max(1);
    let points = (0..=n).map(|i| bezier(ctrl, i as f32 / n as f32)).collect();
    (points, min_radius(ctrl))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Turn {
    Straight,
    Left,
    Right,
    Back,
}

/// Which way a vehicle turns from heading `d_in` to heading `d_out`: more than 30 degrees
/// either way is a turn, and a U-turn turns left (from the inside lane) whichever side the
/// traffic keeps to.
fn turn(d_in: Vec3, d_out: Vec3) -> Turn {
    let flat = |d: Vec3| Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
    let (a, b) = (flat(d_in), flat(d_out));
    let side = b.dot(right_of(a));
    if a.dot(b) < -0.7 {
        Turn::Back
    } else if side > 0.5 {
        Turn::Right
    } else if side < -0.5 {
        Turn::Left
    } else {
        Turn::Straight
    }
}

/// Exits whose roads leave closer than this cosine (30 degrees) are a fork (TERR-32).
const FORK_COS: f32 = 0.866_025_4;

fn flat_dir(d: Vec3) -> Vec3 {
    Vec3::new(d.x, 0.0, d.z).normalize_or_zero()
}

/// A number that grows with the angle from heading `d_in` round to `d`, sharpest left to
/// sharpest right, without trigonometry: the sideways part ahead, folded out past the sides.
fn heading_order(d_in: Vec3, d: Vec3) -> f32 {
    let (a, b) = (flat_dir(d_in), flat_dir(d));
    let side = b.dot(right_of(a));
    if a.dot(b) >= 0.0 {
        side
    } else if side >= 0.0 {
        2.0 - side
    } else {
        -2.0 - side
    }
}

/// `n` incoming lanes from `first` spread over `m` outgoing lanes in order: every lane on
/// each side is joined, and no two pairs cross.
fn spread(first: usize, n: usize, m: usize) -> BTreeSet<(usize, usize)> {
    let mut pairs = BTreeSet::new();
    for i in 0..n {
        pairs.insert((first + i, i * m / n));
    }
    for k in 0..m {
        pairs.insert((first + k * n / m, k));
    }
    pairs
}

/// A lane by its chunk and index in it.
type LaneAt = (usize, usize);

/// Every lane, world-wide, by `(key, s in cm)` of one of its ends: (cell, lane).
type EndIndex = BTreeMap<(LaneKey, i64), (usize, usize)>;

fn ends_at(index: &EndIndex, road: u32, s_m: f32) -> Vec<(usize, usize)> {
    let lo = LaneKey {
        road,
        lane: 0,
        reverse: false,
    };
    let hi = LaneKey {
        road,
        lane: u8::MAX,
        reverse: true,
    };
    let at = s_cm(s_m);
    index
        .range((lo, i64::MIN)..=(hi, i64::MAX))
        .filter(|((_, s), _)| (s - at).abs() <= JOIN_TOLERANCE_CM)
        .map(|(_, v)| *v)
        .collect()
}

/// Cooks every cell's lane chunk, in chunk key order. Cells may come in any order; a chunk key
/// given twice is an error.
pub fn cook_lane_chunks(
    cells: &[LaneCellInput],
    settings: &LaneSettings,
) -> Result<Vec<LaneChunk>, NavError> {
    cook(cells.iter().collect(), None, settings)
}

/// Cooks one cell's chunk, reading the lanes of the cells in `around` (NAV-16). A junction's
/// curves join lanes that may lie in the cells beside it, so a cell cannot be cooked from its
/// own road data alone. The result is the chunk [`cook_lane_chunks`] gives for `cell` over the
/// whole world whenever `around` holds every cell a lane at one of `cell`'s junction arms lies
/// in: the cell and the eight around it, for junctions smaller than a cell. Only `cell`'s
/// junctions are cooked; the other cells' lanes are cut and checked as the whole cook does. A
/// cell given twice, or `cell` itself in `around`, is an error.
pub fn cook_lane_cell(
    cell: &LaneCellInput,
    around: &[LaneCellInput],
    settings: &LaneSettings,
) -> Result<LaneChunk, NavError> {
    let cells = std::iter::once(cell).chain(around).collect();
    let mut chunks = cook(cells, Some(cell.chunk), settings)?;
    let at = chunks
        .iter()
        .position(|c| c.key == cell.chunk)
        .ok_or_else(|| bad(format!("lane cell {:#x} was not cooked", cell.chunk.0)))?;
    Ok(chunks.swap_remove(at))
}

/// The cook: every cell's lanes, and the junctions of every cell (`only` is `None`) or of one.
fn cook(
    mut order: Vec<&LaneCellInput>,
    only: Option<LaneChunkKey>,
    settings: &LaneSettings,
) -> Result<Vec<LaneChunk>, NavError> {
    let step_m = settings.connector_step_m.max(0.05);
    order.sort_by_key(|c| c.chunk);
    if let Some(w) = order.windows(2).find(|w| w[0].chunk == w[1].chunk) {
        return Err(bad(format!("lane cell {:#x} is given twice", w[0].chunk.0)));
    }
    let mut chunks = Vec::with_capacity(order.len());
    for cell in &order {
        check(cell)?;
        let mut lanes = cell_lanes(cell)?;
        link_neighbours(&mut lanes);
        chunks.push(LaneChunk {
            key: cell.chunk,
            origin: cell.origin,
            lanes,
            connectors: Vec::new(),
            junctions: Vec::new(),
        });
    }
    let (mut entries, mut exits) = (EndIndex::new(), EndIndex::new());
    for (ci, chunk) in chunks.iter().enumerate() {
        for (li, lane) in chunk.lanes.iter().enumerate() {
            if lane.kind.road_group().is_some() {
                entries.insert((lane.key, s_cm(lane.s_entry_m)), (ci, li));
                exits.insert((lane.key, s_cm(lane.s_exit_m)), (ci, li));
            }
        }
    }
    // A lane's world-space end point and direction.
    let world_end = |(ci, li): (usize, usize), exit: bool| {
        let chunk: &LaneChunk = &chunks[ci];
        let pts = &chunk.lanes[li].points;
        let (p, d) = if exit {
            (pts[pts.len() - 1], end_dir(pts))
        } else {
            (pts[0], start_dir(pts))
        };
        (chunk.origin.offset(p), d)
    };
    let mut cooked: Vec<(Vec<ChunkConnector>, Vec<ChunkJunction>)> =
        vec![(Vec::new(), Vec::new()); chunks.len()];
    for (ci, cell) in order.iter().enumerate() {
        if only.is_some_and(|key| key != cell.chunk) {
            continue;
        }
        let mut junctions: Vec<&JunctionInput> = cell.junctions.iter().collect();
        junctions.sort_by_key(|j| j.id);
        if let Some(w) = junctions.windows(2).find(|w| w[0].id == w[1].id) {
            return Err(bad(format!("junction {} is given twice", w[0].id)));
        }
        for j in junctions {
            let centre = j.pos;
            // Each arm's lanes in and out, left to right, as (rank key, lane).
            let side = |lanes: Vec<(usize, usize)>, exit: bool| {
                let mut ranked: Vec<(f32, LaneKey, (usize, usize))> = lanes
                    .into_iter()
                    .map(|at| {
                        let (p, d) = world_end(at, exit);
                        let local = p.relative_to(cell.origin);
                        let lateral = (local - centre).dot(right_of(d));
                        (lateral, chunks[at.0].lanes[at.1].key, at)
                    })
                    .collect();
                ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                ranked.into_iter().map(|(_, _, at)| at).collect::<Vec<_>>()
            };
            let arms: Vec<(Vec<LaneAt>, Vec<LaneAt>)> = j
                .arms
                .iter()
                .map(|a| {
                    (
                        side(ends_at(&exits, a.road, a.s_m), true),
                        side(ends_at(&entries, a.road, a.s_m), false),
                    )
                })
                .collect();
            let mut signal_arms = BTreeSet::new();
            let mut connectors = Vec::new();
            for (ai, (incoming, _)) in arms.iter().enumerate() {
                for (bi, (_, outgoing)) in arms.iter().enumerate() {
                    if ai == bi && !settings.u_turns {
                        continue;
                    }
                    let of = |v: &[(usize, usize)], k: LaneKind| -> Vec<(usize, usize)> {
                        v.iter()
                            .copied()
                            .filter(|(c, l)| chunks[*c].lanes[*l].kind == k)
                            .collect()
                    };
                    // Buses and bikes join the car lanes where the road ahead has none of
                    // theirs (NAV-19).
                    let falls_back = |k: LaneKind| {
                        matches!(k, LaneKind::Bus | LaneKind::Bike) && of(outgoing, k).is_empty()
                    };
                    for kind in LaneKind::ALL {
                        if kind.road_group().is_none() {
                            continue;
                        }
                        // Each kind joins lanes of its own kind. A lane that falls back is
                        // ranked with every lane joining the car lanes (the car lanes and the
                        // other lanes falling back), so it turns only from its own side of
                        // them; only the pairs from its own kind are kept.
                        let fallback = falls_back(kind);
                        let inc: Vec<(usize, usize)> = if fallback {
                            incoming
                                .iter()
                                .copied()
                                .filter(|(c, l)| {
                                    let k = chunks[*c].lanes[*l].kind;
                                    k == LaneKind::Car || falls_back(k)
                                })
                                .collect()
                        } else {
                            of(incoming, kind)
                        };
                        let out = of(outgoing, if fallback { LaneKind::Car } else { kind });
                        if !inc.iter().any(|(c, l)| chunks[*c].lanes[*l].kind == kind) {
                            continue;
                        }
                        let (n, m) = (inc.len(), out.len());
                        if m == 0 {
                            continue;
                        }
                        let (p_in, d_in) = world_end(inc[0], true);
                        let d_out = world_end(out[0], false).1;
                        let class = turn(d_in, d_out);
                        // The lanes the turn takes from, as a range of `inc`.
                        let mut hairpin_right = false;
                        let (lo, hi) = match class {
                            Turn::Straight => (0, n),
                            Turn::Left => (0, n.min(m)),
                            Turn::Right => (n - n.min(m), n),
                            // A U-turn sweeps across the arm's other lanes, so only the
                            // leftmost lane makes it, into the leftmost lane back (NAV-19).
                            // A hairpin into another arm on the right is made from the
                            // rightmost lane into the rightmost lane (TERR-32).
                            Turn::Back => {
                                let p = world_end(out[0], false).0.relative_to(cell.origin);
                                let right = (p - p_in.relative_to(cell.origin)).dot(right_of(d_in));
                                hairpin_right = ai != bi && right > 0.0;
                                if hairpin_right {
                                    (n - 1, n)
                                } else {
                                    (0, 1)
                                }
                            }
                        };
                        // Arms whose roads leave within 30 degrees of one another are a fork:
                        // they split the lanes the turn takes from, left to right, so a left
                        // lane never crosses a right one's way (TERR-32). U-turns and hairpins
                        // are not forks.
                        let (e, q) = if class == Turn::Back {
                            (0, 1)
                        } else {
                            let mut exits: Vec<(f32, Vec3, usize)> = (0..arms.len())
                                .filter(|&ci| ci != ai)
                                .filter_map(|ci| {
                                    let out_c = &arms[ci].1;
                                    // The lanes this kind joins on that arm.
                                    let k = if matches!(kind, LaneKind::Bus | LaneKind::Bike)
                                        && of(out_c, kind).is_empty()
                                    {
                                        LaneKind::Car
                                    } else {
                                        kind
                                    };
                                    let d = world_end(*of(out_c, k).first()?, false).1;
                                    (turn(d_in, d) != Turn::Back)
                                        .then(|| (heading_order(d_in, d), d, ci))
                                })
                                .collect();
                            exits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
                            let at = exits.iter().position(|x| x.2 == bi).unwrap_or(0);
                            let near = |a: &(f32, Vec3, usize), b: &(f32, Vec3, usize)| {
                                flat_dir(a.1).dot(flat_dir(b.1)) > FORK_COS
                            };
                            let mut first = at;
                            while first > 0 && near(&exits[first - 1], &exits[first]) {
                                first -= 1;
                            }
                            let mut last = at;
                            while last + 1 < exits.len() && near(&exits[last], &exits[last + 1]) {
                                last += 1;
                            }
                            (at - first, last - first + 1)
                        };
                        let pairs: BTreeSet<(usize, usize)> = if q > 1 {
                            let len = hi - lo;
                            let from = (lo + e * len / q).min(hi - 1);
                            let to = (lo + (e + 1) * len / q).clamp(from + 1, hi);
                            spread(from, to - from, m)
                        } else {
                            match class {
                                Turn::Straight => spread(0, n, m),
                                // Turns come from the lanes on their own side, leftmost to
                                // leftmost or rightmost to rightmost, so turning lanes never
                                // cross.
                                Turn::Left => (0..n.min(m)).map(|i| (i, i)).collect(),
                                Turn::Back if hairpin_right => BTreeSet::from([(n - 1, m - 1)]),
                                Turn::Back => BTreeSet::from([(0, 0)]),
                                Turn::Right => {
                                    let k = n.min(m);
                                    (0..k).map(|i| (n - k + i, m - k + i)).collect()
                                }
                            }
                        };
                        let pairs = pairs
                            .into_iter()
                            .filter(|(i, _)| chunks[inc[*i].0].lanes[inc[*i].1].kind == kind);
                        for (i, k) in pairs {
                            let (from, to) = (inc[i], out[k]);
                            if from == to {
                                continue;
                            }
                            let (p0, d0) = world_end(from, true);
                            let (p3, d3) = world_end(to, false);
                            let (points, min_radius_m) = curve(
                                p0.relative_to(cell.origin),
                                d0,
                                p3.relative_to(cell.origin),
                                d3,
                                step_m,
                            );
                            let (fl, tl) =
                                (&chunks[from.0].lanes[from.1], &chunks[to.0].lanes[to.1]);
                            connectors.push(ChunkConnector {
                                from: fl.key,
                                from_s_m: fl.s_exit_m,
                                to: tl.key,
                                to_s_m: tl.s_entry_m,
                                junction: JunctionId(j.id),
                                arm_in: ai as u8,
                                min_radius_m,
                                points,
                            });
                            signal_arms.insert(ai as u8);
                        }
                    }
                }
            }
            cooked[ci].0.extend(connectors);
            cooked[ci].1.push(ChunkJunction {
                id: JunctionId(j.id),
                pos: centre,
                radius_m: j.radius_m,
                signal_arms: signal_arms.into_iter().collect(),
            });
        }
    }
    for (chunk, (connectors, junctions)) in chunks.iter_mut().zip(cooked) {
        chunk.connectors = connectors;
        chunk.junctions = junctions;
        chunk.validate()?;
    }
    Ok(chunks)
}

/// Two connectors of one junction arm whose curves cross: indices into the chunk's
/// connectors, `a < b` (NAV-19).
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub struct ConnectorCrossing {
    pub chunk: LaneChunkKey,
    pub a: usize,
    pub b: usize,
}

/// Connectors that end this close to a place they share (a lane both leave or both join) only
/// meet there, as merging traffic does.
const SHARED_END_SLACK_M: f32 = 0.25;

/// The connectors that break the junction cook's promise (NAV-19): two connectors from one arm
/// that join lanes of the same kind never cross on the ground plane. A bus or bike lane that
/// joins the car lanes ahead counts with the car lanes. Connectors joining different kinds may
/// cross, as a car turning across a bus lane that goes on does. Curves that only meet where
/// they leave or join the same place are not crossing. A connector whose lane ahead is not in
/// `chunks` is skipped. Ascending.
pub fn crossing_connectors(chunks: &[LaneChunk]) -> Vec<ConnectorCrossing> {
    let mut kinds: BTreeMap<(LaneKey, i64), LaneKind> = BTreeMap::new();
    for c in chunks {
        for l in &c.lanes {
            kinds.insert((l.key, s_cm(l.s_entry_m)), l.kind);
        }
    }
    let flat = |p: Vec3| (p.x, p.z);
    let mut out = Vec::new();
    for c in chunks {
        let joins: Vec<Option<LaneKind>> = c
            .connectors
            .iter()
            .map(|x| kinds.get(&(x.to, s_cm(x.to_s_m))).copied())
            .collect();
        for (a, xa) in c.connectors.iter().enumerate() {
            for (b, xb) in c.connectors.iter().enumerate().skip(a + 1) {
                if xa.junction != xb.junction
                    || xa.arm_in != xb.arm_in
                    || joins[a].is_none()
                    || joins[a] != joins[b]
                {
                    continue;
                }
                let mut shared = Vec::new();
                let near = |p: Vec3, q: Vec3| (p - q).length() <= 0.01;
                if let (Some(p), Some(q)) = (xa.points.first(), xb.points.first())
                    && near(*p, *q)
                {
                    shared.push(flat(*p));
                }
                if let (Some(p), Some(q)) = (xa.points.last(), xb.points.last())
                    && near(*p, *q)
                {
                    shared.push(flat(*p));
                }
                if polylines_cross(&xa.points, &xb.points, &shared) {
                    out.push(ConnectorCrossing { chunk: c.key, a, b });
                }
            }
        }
    }
    out
}

/// Whether two polylines cross properly on the ground plane away from the `shared` points.
fn polylines_cross(a: &[Vec3], b: &[Vec3], shared: &[(f32, f32)]) -> bool {
    let flat = |p: Vec3| (p.x, p.z);
    let cross = |o: (f32, f32), p: (f32, f32), q: (f32, f32)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    for sa in a.windows(2) {
        let (p0, p1) = (flat(sa[0]), flat(sa[1]));
        for sb in b.windows(2) {
            let (q0, q1) = (flat(sb[0]), flat(sb[1]));
            let (d1, d2) = (cross(p0, p1, q0), cross(p0, p1, q1));
            let (d3, d4) = (cross(q0, q1, p0), cross(q0, q1, p1));
            if !(d1 * d2 < 0.0 && d3 * d4 < 0.0) {
                continue;
            }
            let t = d3 / (d3 - d4);
            let at = (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t);
            let by_shared = shared.iter().any(|s| {
                ((at.0 - s.0) * (at.0 - s.0) + (at.1 - s.1) * (at.1 - s.1)).sqrt()
                    <= SHARED_END_SLACK_M
            });
            if !by_shared {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_curve_has_the_straight_radius_and_a_quarter_turn_a_round_one() {
        let (pts, r) = curve(Vec3::ZERO, Vec3::X, Vec3::new(10.0, 0.0, 0.0), Vec3::X, 1.0);
        assert_eq!(r, STRAIGHT_RADIUS_M);
        assert_eq!(pts.len(), 11);
        let (_, r) = curve(
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(10.0, 0.0, 10.0),
            Vec3::Z,
            1.0,
        );
        assert!(r > 6.0 && r < 10.0, "radius {r}");
    }

    #[test]
    fn polylines_cross_unless_they_only_meet_where_they_share_an_end() {
        let v = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let a = [v(0.0, 0.0), v(10.0, 10.0)];
        let b = [v(0.0, 10.0), v(10.0, 0.0)];
        assert!(polylines_cross(&a, &b, &[]));
        // Two curves merging into one lane meet at its start only.
        let c = [v(0.0, 2.0), v(5.0, 2.0), v(10.0, 10.0)];
        let d = [v(0.0, 0.0), v(9.0, 1.0), v(10.0, 10.0)];
        assert!(!polylines_cross(&c, &d, &[(10.0, 10.0)]));
        // Side by side, they never meet.
        let e = [v(0.0, 1.0), v(10.0, 11.0)];
        assert!(!polylines_cross(&a, &e, &[]));
    }
}
