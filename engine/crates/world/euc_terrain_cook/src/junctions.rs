//! Junctions: where roads cross or end on one another (TERR-07).
//!
//! A junction is found from the roads' centre lines. It takes the road meshes and the lanes
//! off the roads inside its radius; the junction pad and navigation's connectors fill it.
//! The ground under it needs nothing more: the higher-priority road already wins the conform.

use std::collections::{BTreeMap, BTreeSet};

use euc_math::det::soft;
use euc_math::{DVec3, WorldPos};
use euc_terrain::SplineKind;

use crate::roads::RoadCurve;

/// How junctions are found.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct JunctionParams {
    /// Roads whose surfaces are further apart than this where they cross do not meet: one
    /// passes over the other.
    pub max_height_gap_m: f32,
}

impl Default for JunctionParams {
    fn default() -> Self {
        JunctionParams {
            max_height_gap_m: 1.5,
        }
    }
}

/// One road's mouth at a junction.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct JunctionArm {
    /// Index of the road in the slice the junctions were found in.
    pub road: usize,
    /// Distance along the road of the mouth, where its mesh and lanes stop.
    pub s_m: f32,
    /// True when the road runs away from the junction as its distance grows.
    pub leaves: bool,
    /// Direction from the junction along the arm, anticlockwise from +X towards +Z, in
    /// radians.
    pub angle_rad: f64,
}

/// A stretch of a road that lies inside a junction.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct JunctionSpan {
    pub road: usize,
    pub from_m: f32,
    pub to_m: f32,
}

/// A place where two or more roads meet.
#[derive(Clone, PartialEq, Debug)]
pub struct Junction {
    /// The centre, on the surface of the road that wins there.
    pub pos: WorldPos,
    /// Distance from the centre to the arms' mouths, along each road.
    pub radius_m: f32,
    /// The road that wins at the junction: the greatest priority, then the greatest id.
    pub dominant_road: usize,
    /// Two or more arms, by ascending angle.
    pub arms: Vec<JunctionArm>,
    /// The stretch of each road the junction covers.
    pub spans: Vec<JunctionSpan>,
}

/// Side of the squares the centre-line segments are sorted into, in metres.
const BUCKET_M: f64 = 8.0;

/// One place where two roads touch: each road and the distance along it.
#[derive(Clone, Copy)]
struct Meeting {
    x: f64,
    z: f64,
    a: (usize, f32),
    b: (usize, f32),
}

/// Finds the junctions of `roads`. Only `Road` splines meet; rivers, paths and rail cross
/// roads without one.
///
/// Two roads meet where their centre lines cross, or where one ends within the other's
/// width, unless their surfaces are more than `max_height_gap_m` apart there. Meetings close
/// together become one junction, and junctions whose discs overlap are merged into one
/// (TERR-32), so no two junctions returned overlap unless one passes over the other. The
/// result depends only on `roads` and their order.
pub fn find_junctions(roads: &[RoadCurve], params: &JunctionParams) -> Vec<Junction> {
    let (junctions, passes) = clustered_junctions(roads, params);
    merge_overlapping(roads, params, junctions, passes)
}

/// The junctions of the meetings clustered as they are found, before overlapping ones are
/// merged, each with the passes it was made from.
#[allow(clippy::type_complexity)]
fn clustered_junctions(
    roads: &[RoadCurve],
    params: &JunctionParams,
) -> (Vec<Junction>, Vec<Vec<(usize, f32)>>) {
    // Centre-line segments by the squares they touch.
    let mut buckets: BTreeMap<(i64, i64), Vec<(u32, u32)>> = BTreeMap::new();
    let bucket = |v: f64| (v / BUCKET_M).floor() as i64;
    for (r, curve) in roads.iter().enumerate() {
        if curve.road().kind != SplineKind::Road {
            continue;
        }
        for (k, pair) in curve.stations().windows(2).enumerate() {
            let (a, b) = (pair[0].pos.0, pair[1].pos.0);
            for bz in bucket(a.z.min(b.z))..=bucket(a.z.max(b.z)) {
                for bx in bucket(a.x.min(b.x))..=bucket(a.x.max(b.x)) {
                    buckets
                        .entry((bx, bz))
                        .or_default()
                        .push((r as u32, k as u32));
                }
            }
        }
    }

    let mut meetings: Vec<Meeting> = Vec::new();
    let gap_ok = |a: (usize, f32), b: (usize, f32)| {
        let (ya, yb) = (roads[a.0].at(a.1).pos.0.y, roads[b.0].at(b.1).pos.0.y);
        (ya - yb).abs() <= f64::from(params.max_height_gap_m)
    };

    // Crossings: pairs of segments of different roads that share a square.
    let mut seen: BTreeSet<(u32, u32, u32, u32)> = BTreeSet::new();
    for segments in buckets.values() {
        for (at, &(r1, k1)) in segments.iter().enumerate() {
            for &(r2, k2) in &segments[at + 1..] {
                if r1 == r2 {
                    continue;
                }
                let key = if r1 < r2 {
                    (r1, k1, r2, k2)
                } else {
                    (r2, k2, r1, k1)
                };
                seen.insert(key);
            }
        }
    }
    for (r1, k1, r2, k2) in seen {
        let (c1, c2) = (&roads[r1 as usize], &roads[r2 as usize]);
        let (a0, a1) = (&c1.stations()[k1 as usize], &c1.stations()[k1 as usize + 1]);
        let (b0, b1) = (&c2.stations()[k2 as usize], &c2.stations()[k2 as usize + 1]);
        let (ax, az) = (a1.pos.0.x - a0.pos.0.x, a1.pos.0.z - a0.pos.0.z);
        let (bx, bz) = (b1.pos.0.x - b0.pos.0.x, b1.pos.0.z - b0.pos.0.z);
        let cross = ax * bz - az * bx;
        if cross == 0.0 {
            continue;
        }
        let (wx, wz) = (b0.pos.0.x - a0.pos.0.x, b0.pos.0.z - a0.pos.0.z);
        let ua = (wx * bz - wz * bx) / cross;
        let ub = (wx * az - wz * ax) / cross;
        // Half-open, so a crossing at a station is found on one segment only.
        if !((0.0..1.0).contains(&ua) && (0.0..1.0).contains(&ub)) {
            continue;
        }
        let a = (r1 as usize, a0.s_m + (a1.s_m - a0.s_m) * ua as f32);
        let b = (r2 as usize, b0.s_m + (b1.s_m - b0.s_m) * ub as f32);
        if gap_ok(a, b) {
            meetings.push(Meeting {
                x: a0.pos.0.x + ax * ua,
                z: a0.pos.0.z + az * ua,
                a,
                b,
            });
        }
    }

    // Ends: a road that starts or stops within another road's width.
    let widest = roads
        .iter()
        .map(|c| c.max_half_width_m())
        .fold(0.0, f64::max);
    let span = (widest / BUCKET_M).ceil() as i64;
    for (r, curve) in roads.iter().enumerate() {
        if curve.road().kind != SplineKind::Road {
            continue;
        }
        let stations = curve.stations();
        for end in [stations[0], stations[stations.len() - 1]] {
            let (px, pz) = (end.pos.0.x, end.pos.0.z);
            // The nearest point of each other road, if the end is within its width.
            let mut nearest: BTreeMap<u32, (f64, f32, f64, f64)> = BTreeMap::new();
            for bz in bucket(pz) - span..=bucket(pz) + span {
                for bx in bucket(px) - span..=bucket(px) + span {
                    for &(r2, k2) in buckets.get(&(bx, bz)).map_or(&[][..], |v| v) {
                        if r2 as usize == r {
                            continue;
                        }
                        let other = roads[r2 as usize].stations();
                        let (b0, b1) = (&other[k2 as usize], &other[k2 as usize + 1]);
                        let (ex, ez) = (b1.pos.0.x - b0.pos.0.x, b1.pos.0.z - b0.pos.0.z);
                        let len2 = ex * ex + ez * ez;
                        if len2.is_nan() || len2 <= 0.0 {
                            continue;
                        }
                        let u = (((px - b0.pos.0.x) * ex + (pz - b0.pos.0.z) * ez) / len2)
                            .clamp(0.0, 1.0);
                        let (qx, qz) = (b0.pos.0.x + ex * u, b0.pos.0.z + ez * u);
                        let d2 = (px - qx) * (px - qx) + (pz - qz) * (pz - qz);
                        let half = b0.half_width_m + (b1.half_width_m - b0.half_width_m) * u;
                        if d2 > half * half {
                            continue;
                        }
                        let s = b0.s_m + (b1.s_m - b0.s_m) * u as f32;
                        let better = nearest.get(&r2).is_none_or(|found| d2 < found.0);
                        if better {
                            nearest.insert(r2, (d2, s, qx, qz));
                        }
                    }
                }
            }
            for (r2, (_, s, qx, qz)) in nearest {
                let (a, b) = ((r, end.s_m), (r2 as usize, s));
                if gap_ok(a, b) {
                    meetings.push(Meeting { x: qx, z: qz, a, b });
                }
            }
        }
    }

    // Meetings close together are one junction: each joins the first junction within reach.
    struct Draft {
        x: f64,
        z: f64,
        reach: f64,
        passes: Vec<(usize, f32)>,
    }
    let mut drafts: Vec<Draft> = Vec::new();
    for meeting in &meetings {
        let half = |pass: (usize, f32)| roads[pass.0].at(pass.1).half_width_m;
        let reach = 1.5 * half(meeting.a).max(half(meeting.b));
        let found = drafts.iter().position(|d| {
            let (dx, dz) = (d.x - meeting.x, d.z - meeting.z);
            let limit = d.reach.max(reach);
            dx * dx + dz * dz <= limit * limit
        });
        let draft = match found {
            Some(at) => &mut drafts[at],
            None => {
                drafts.push(Draft {
                    x: meeting.x,
                    z: meeting.z,
                    reach,
                    passes: Vec::new(),
                });
                drafts.last_mut().expect("pushed above")
            }
        };
        draft.reach = draft.reach.max(reach);
        for pass in [meeting.a, meeting.b] {
            // One pass per road, unless the road comes back much further along.
            let again = draft.passes.iter().any(|known| {
                known.0 == pass.0 && f64::from((known.1 - pass.1).abs()) <= 4.0 * draft.reach
            });
            if !again {
                draft.passes.push(pass);
            }
        }
    }

    let mut junctions = Vec::new();
    let mut passes = Vec::new();
    for draft in drafts {
        // Each pass gives an arm each way, or one if the road starts or stops here.
        let mut arms: Vec<(usize, f32, bool)> = Vec::new();
        for &(road, s) in &draft.passes {
            let length = roads[road].length_m();
            let near_start = f64::from(s) <= draft.reach;
            let near_end = f64::from(length - s) <= draft.reach;
            if !near_end || near_start {
                arms.push((road, s, true));
            }
            if !near_start || near_end {
                arms.push((road, s, false));
            }
        }
        // A road shorter than the junction is both near its start and its end: one arm each
        // way keeps it attached.
        let mut angled: Vec<(f64, usize, f32, bool)> = arms
            .iter()
            .map(|&(road, s, leaves)| {
                let here = roads[road].at(s);
                let sign = if leaves { 1.0 } else { -1.0 };
                let angle = soft::atan2_64(here.dir_z * sign, here.dir_x * sign);
                (angle, road, s, leaves)
            })
            .collect();
        angled.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.3.cmp(&b.3)));
        if angled.len() < 2 {
            continue;
        }
        // Far enough out that neighbouring arms no longer overlap: the half width over the
        // tangent of half the narrowest gap, between one and six half widths.
        let half_width = draft
            .passes
            .iter()
            .map(|&(road, s)| roads[road].at(s).half_width_m)
            .fold(0.0, f64::max);
        let angles: Vec<f64> = angled.iter().map(|a| a.0).collect();
        let radius = clearance(half_width, &angles);

        let dominant = draft
            .passes
            .iter()
            .copied()
            .max_by_key(|&(road, _)| (roads[road].road().priority, roads[road].road().id))
            .expect("a junction has passes");
        let mut junction = Junction {
            pos: WorldPos(DVec3::new(
                draft.x,
                roads[dominant.0].at(dominant.1).pos.0.y,
                draft.z,
            )),
            radius_m: radius,
            dominant_road: dominant.0,
            arms: Vec::with_capacity(angled.len()),
            spans: Vec::new(),
        };
        for (angle, road, s, leaves) in angled {
            let length = roads[road].length_m();
            let mouth = if leaves { s + radius } else { s - radius }.clamp(0.0, length);
            junction.arms.push(JunctionArm {
                road,
                s_m: mouth,
                leaves,
                angle_rad: angle,
            });
        }
        for &(road, s) in &draft.passes {
            let length = roads[road].length_m();
            let mut from = (s - radius).max(0.0);
            let mut to = (s + radius).min(length);
            // A road that starts or stops here is covered right to its end.
            if f64::from(s) <= draft.reach {
                from = 0.0;
            }
            if f64::from(length - s) <= draft.reach {
                to = length;
            }
            junction.spans.push(JunctionSpan {
                road,
                from_m: from,
                to_m: to,
            });
        }
        junctions.push(junction);
        passes.push(draft.passes);
    }
    (junctions, passes)
}

/// Merges junctions whose discs overlap on the ground plane (TERR-32), until none do.
///
/// Two junctions merge when their centres are closer than the sum of their radii and they are
/// one place: they share a road, or their centres are no more than `max_height_gap_m` apart in
/// height (a junction on a bridge over another does not merge with it). Each round finds the
/// groups of junctions that overlap one another and folds each group in list order into the
/// first: the merged disc is the smallest disc that holds both, widened if its arms need more
/// room. The merged junction takes the first one's place in the list, the others keep their
/// order, and merging stops when a round merges nothing. A junction that overlaps no other is
/// returned unchanged.
fn merge_overlapping(
    roads: &[RoadCurve],
    params: &JunctionParams,
    mut junctions: Vec<Junction>,
    mut passes: Vec<Vec<(usize, f32)>>,
) -> Vec<Junction> {
    loop {
        let groups = overlapping_groups(&junctions, params);
        if groups.iter().all(|g| g.len() < 2) {
            return junctions;
        }
        let mut next = Vec::with_capacity(groups.len());
        let mut next_passes = Vec::with_capacity(groups.len());
        for group in groups {
            let first = group[0];
            if group.len() == 1 {
                next.push(junctions[first].clone());
                next_passes.push(std::mem::take(&mut passes[first]));
                continue;
            }
            let (mut x, mut z) = (junctions[first].pos.0.x, junctions[first].pos.0.z);
            let mut r = f64::from(junctions[first].radius_m);
            let mut merged_passes = std::mem::take(&mut passes[first]);
            for &other in &group[1..] {
                let j = &junctions[other];
                (x, z, r) =
                    enclosing_disc((x, z, r), (j.pos.0.x, j.pos.0.z, f64::from(j.radius_m)));
                merged_passes.append(&mut passes[other]);
            }
            next.push(merged_junction(roads, (x, z), r, &merged_passes));
            next_passes.push(merged_passes);
        }
        junctions = next;
        passes = next_passes;
    }
}

/// The groups of junctions joined by overlaps, each ascending, by their first junction.
fn overlapping_groups(junctions: &[Junction], params: &JunctionParams) -> Vec<Vec<usize>> {
    // Union-find over the overlapping pairs; the root of a set is its smallest index.
    let mut parent: Vec<usize> = (0..junctions.len()).collect();
    fn root(parent: &mut [usize], mut at: usize) -> usize {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    }
    // A sweep along x: only discs whose x extents overlap are compared.
    let mut order: Vec<usize> = (0..junctions.len()).collect();
    let low = |j: &Junction| j.pos.0.x - f64::from(j.radius_m);
    order.sort_by(|&a, &b| {
        low(&junctions[a])
            .total_cmp(&low(&junctions[b]))
            .then(a.cmp(&b))
    });
    for (at, &a) in order.iter().enumerate() {
        let ja = &junctions[a];
        let high = ja.pos.0.x + f64::from(ja.radius_m);
        for &b in &order[at + 1..] {
            let jb = &junctions[b];
            if low(jb) >= high {
                break;
            }
            if !overlap(ja, jb, params) {
                continue;
            }
            let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
            if ra != rb {
                let (keep, join) = if ra < rb { (ra, rb) } else { (rb, ra) };
                parent[join] = keep;
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for at in 0..junctions.len() {
        let r = root(&mut parent, at);
        groups.entry(r).or_default().push(at);
    }
    groups.into_values().collect()
}

/// True when `a` and `b` are one place: their discs overlap on the ground plane and they share
/// a road or lie within the height gap of one another.
fn overlap(a: &Junction, b: &Junction, params: &JunctionParams) -> bool {
    let (dx, dz) = (a.pos.0.x - b.pos.0.x, a.pos.0.z - b.pos.0.z);
    let reach = f64::from(a.radius_m) + f64::from(b.radius_m);
    if dx * dx + dz * dz >= reach * reach {
        return false;
    }
    let shared = a
        .spans
        .iter()
        .any(|sa| b.spans.iter().any(|sb| sa.road == sb.road));
    shared || (a.pos.0.y - b.pos.0.y).abs() <= f64::from(params.max_height_gap_m)
}

/// The smallest disc holding the discs `a` and `b`, each `(x, z, radius)`.
fn enclosing_disc(a: (f64, f64, f64), b: (f64, f64, f64)) -> (f64, f64, f64) {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let d = (dx * dx + dz * dz).sqrt();
    if d + b.2 <= a.2 {
        return a;
    }
    if d + a.2 <= b.2 {
        return b;
    }
    let r = (d + a.2 + b.2) * 0.5;
    // d > 0 here: equal centres would have one disc inside the other.
    let t = (r - a.2) / d;
    (a.0 + dx * t, a.1 + dz * t, r)
}

/// The junction of the merged `passes` with its centre at `centre` and at least `radius`.
///
/// Each road's passes that lie within the disc's diameter of one another are one stretch of
/// that road; it is anchored at its station nearest the centre, and its mouths are where it
/// leaves the disc, one each way, or none where the road ends inside. Arms go by their bearing
/// from the centre. The radius grows to the arms' clearance (as for any junction) if that is
/// more, and the mouths are found again.
fn merged_junction(
    roads: &[RoadCurve],
    centre: (f64, f64),
    radius: f64,
    passes: &[(usize, f32)],
) -> Junction {
    // One anchor per stretch of road: (road, s nearest the centre, lowest pass, highest pass).
    let mut sorted: Vec<(usize, f32)> = passes.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut stretches: Vec<(usize, f32, f32)> = Vec::new();
    for (road, s) in sorted {
        match stretches.last_mut() {
            Some(last) if last.0 == road && f64::from(s - last.2) <= 2.0 * radius => {
                last.2 = s;
            }
            _ => stretches.push((road, s, s)),
        }
    }
    let anchors: Vec<(usize, f32)> = stretches
        .iter()
        .map(|&(road, low, high)| (road, nearest_s(&roads[road], centre, low, high, radius)))
        .collect();

    let half_width = anchors
        .iter()
        .map(|&(road, s)| roads[road].at(s).half_width_m)
        .fold(0.0, f64::max);
    let mut radius = radius;
    let mut arms = merged_arms(roads, centre, radius, &anchors);
    let angles: Vec<f64> = arms.iter().map(|a| a.angle_rad).collect();
    let clear = f64::from(clearance(half_width, &angles));
    if clear > radius {
        radius = clear;
        arms = merged_arms(roads, centre, radius, &anchors);
    }

    let &(dominant, dominant_s) = anchors
        .iter()
        .max_by_key(|&&(road, _)| (roads[road].road().priority, roads[road].road().id))
        .expect("a merged junction has passes");
    let radius_m = radius as f32;
    let mut junction = Junction {
        pos: WorldPos(DVec3::new(
            centre.0,
            roads[dominant].at(dominant_s).pos.0.y,
            centre.1,
        )),
        radius_m,
        dominant_road: dominant,
        arms: Vec::with_capacity(arms.len()),
        spans: Vec::with_capacity(anchors.len()),
    };
    for &(road, s) in &anchors {
        let length = roads[road].length_m();
        let from = exit(&roads[road], centre, radius, s, false).unwrap_or(0.0);
        let to = exit(&roads[road], centre, radius, s, true).unwrap_or(length);
        junction.spans.push(JunctionSpan {
            road,
            from_m: from,
            to_m: to,
        });
    }
    junction.arms = arms;
    junction
}

/// The arms of a merged junction, by ascending bearing from the centre, then road, then way.
fn merged_arms(
    roads: &[RoadCurve],
    centre: (f64, f64),
    radius: f64,
    anchors: &[(usize, f32)],
) -> Vec<JunctionArm> {
    let mut arms = Vec::new();
    for &(road, s) in anchors {
        for leaves in [true, false] {
            if let Some(mouth) = exit(&roads[road], centre, radius, s, leaves) {
                let at = roads[road].at(mouth).pos.0;
                let angle = soft::atan2_64(at.z - centre.1, at.x - centre.0);
                arms.push(JunctionArm {
                    road,
                    s_m: mouth,
                    leaves,
                    angle_rad: angle,
                });
            }
        }
    }
    arms.sort_by(|a, b| {
        a.angle_rad
            .total_cmp(&b.angle_rad)
            .then(a.road.cmp(&b.road))
            .then(a.leaves.cmp(&b.leaves))
    });
    arms
}

/// The radius at which neighbouring arms, at `angles` ascending, no longer overlap: the half
/// width over the tangent of half the narrowest gap between them, between one and six half
/// widths, plus 0.5 m.
fn clearance(half_width: f64, angles: &[f64]) -> f32 {
    let mut gap = std::f64::consts::TAU;
    for (at, &angle) in angles.iter().enumerate() {
        let next = angles[(at + 1) % angles.len()];
        let turn = if at + 1 == angles.len() {
            next + std::f64::consts::TAU - angle
        } else {
            next - angle
        };
        gap = gap.min(turn);
    }
    let half_gap = (gap * 0.5).clamp(0.0, std::f64::consts::FRAC_PI_2);
    let (sin, cos) = (soft::sin64(half_gap), soft::cos64(half_gap));
    let clear = if sin > 0.0 {
        (half_width * cos / sin).clamp(half_width, 6.0 * half_width)
    } else {
        6.0 * half_width
    };
    (clear + 0.5) as f32
}

/// The distance along `curve` of its station nearest `centre` on the ground plane, among those
/// from `low - reach` to `high + reach`; the lowest such station on a tie.
fn nearest_s(curve: &RoadCurve, centre: (f64, f64), low: f32, high: f32, reach: f64) -> f32 {
    let (from, to) = (f64::from(low) - reach, f64::from(high) + reach);
    let mut best: Option<(f64, f32)> = None;
    for station in curve.stations() {
        let s = f64::from(station.s_m);
        if s < from || s > to {
            continue;
        }
        let (dx, dz) = (station.pos.0.x - centre.0, station.pos.0.z - centre.1);
        let d2 = dx * dx + dz * dz;
        if best.is_none_or(|(found, _)| d2 < found) {
            best = Some((d2, station.s_m));
        }
    }
    best.map_or(low, |(_, s)| s)
}

/// Where `curve`, followed from `s_m` forward (`leaves`) or back, first reaches `radius` from
/// `centre` on the ground plane; `None` when the road ends first. Linear between stations.
fn exit(curve: &RoadCurve, centre: (f64, f64), radius: f64, s_m: f32, leaves: bool) -> Option<f32> {
    let stations = curve.stations();
    let r2 = radius * radius;
    let d2 = |p: DVec3| {
        let (dx, dz) = (p.x - centre.0, p.z - centre.1);
        dx * dx + dz * dz
    };
    let here = curve.at(s_m);
    let (mut prev, mut prev_s) = (here.pos.0, here.s_m);
    let ahead: Box<dyn Iterator<Item = usize>> = if leaves {
        Box::new(stations.partition_point(|st| st.s_m <= s_m)..stations.len())
    } else {
        Box::new((0..stations.partition_point(|st| st.s_m < s_m)).rev())
    };
    for at in ahead {
        let (next, next_s) = (stations[at].pos.0, stations[at].s_m);
        if d2(next) >= r2 {
            // Solve |prev + t (next - prev) - centre| = radius for t in [0, 1].
            let (ax, az) = (prev.x - centre.0, prev.z - centre.1);
            let (ex, ez) = (next.x - prev.x, next.z - prev.z);
            let qa = ex * ex + ez * ez;
            let qb = 2.0 * (ax * ex + az * ez);
            let qc = d2(prev) - r2;
            let t = if qa > 0.0 && qc < 0.0 {
                ((-qb + (qb * qb - 4.0 * qa * qc).sqrt()) / (2.0 * qa)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return Some(prev_s + (next_s - prev_s) * t as f32);
        }
        (prev, prev_s) = (next, next_s);
    }
    None
}

/// The stretches of road `road` outside every junction, in order: where its mesh and lanes
/// run. Stretches shorter than a centimetre are dropped.
pub fn open_spans(road: usize, length_m: f32, junctions: &[Junction]) -> Vec<(f32, f32)> {
    let mut covered: Vec<(f32, f32)> = junctions
        .iter()
        .flat_map(|j| j.spans.iter())
        .filter(|span| span.road == road)
        .map(|span| (span.from_m, span.to_m))
        .collect();
    covered.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut open = Vec::new();
    let mut at = 0.0f32;
    for (from, to) in covered {
        if from - at > 0.01 {
            open.push((at, from));
        }
        at = at.max(to);
    }
    if length_m - at > 0.01 {
        open.push((at, length_m));
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roads::tests::{point, road};

    fn curve(id: u32, from: (f64, f64, f64), to: (f64, f64, f64), width: f32) -> RoadCurve {
        RoadCurve::new(road(
            id,
            vec![
                point(from.0, from.1, from.2, width),
                point(to.0, to.1, to.2, width),
            ],
        ))
        .unwrap()
    }

    #[test]
    fn two_roads_that_cross_make_one_junction_with_four_arms() {
        let roads = [
            curve(1, (0.0, 3.0, 50.0), (100.0, 3.0, 50.0), 8.0),
            curve(2, (40.0, 3.0, 0.0), (40.0, 3.0, 100.0), 6.0),
        ];
        let junctions = find_junctions(&roads, &JunctionParams::default());
        assert_eq!(junctions.len(), 1);
        let j = &junctions[0];
        assert!((j.pos.0.x - 40.0).abs() < 1e-3 && (j.pos.0.z - 50.0).abs() < 1e-3);
        assert!((j.pos.0.y - 3.0).abs() < 1e-4);
        // A square crossing: the mouths are half the wider road out, plus the margin.
        assert!((j.radius_m - 4.5).abs() < 1e-3, "{}", j.radius_m);
        // Equal priority: the greater id wins.
        assert_eq!(j.dominant_road, 1);
        let arms: Vec<(usize, bool, i32)> = j
            .arms
            .iter()
            .map(|a| (a.road, a.leaves, a.angle_rad.to_degrees().round() as i32))
            .collect();
        // Ascending angle: -180 (road 1 backwards, -X), -90 (road 2 backwards, -Z), 0, 90.
        assert_eq!(
            arms,
            vec![
                (0, false, -180),
                (1, false, -90),
                (0, true, 0),
                (1, true, 90)
            ]
        );
        assert!((j.arms[0].s_m - 35.5).abs() < 1e-3);
        assert!((j.arms[2].s_m - 44.5).abs() < 1e-3);
        assert!((j.arms[1].s_m - 45.5).abs() < 1e-3);
        assert!((j.arms[3].s_m - 54.5).abs() < 1e-3);
        let open = open_spans(0, roads[0].length_m(), &junctions);
        assert_eq!(open.len(), 2);
        assert!((open[0].1 - 35.5).abs() < 1e-3 && (open[1].0 - 44.5).abs() < 1e-3);
        assert_eq!(open[0].0, 0.0);
        assert_eq!(open[1].1, roads[0].length_m());
    }

    #[test]
    fn a_road_that_ends_on_another_makes_a_tee() {
        let roads = [
            curve(1, (0.0, 0.0, 50.0), (100.0, 0.0, 50.0), 8.0),
            // Stops 2 m short of the centre line, inside the first road's width.
            curve(2, (60.0, 0.0, 0.0), (60.0, 0.0, 48.0), 6.0),
        ];
        let junctions = find_junctions(&roads, &JunctionParams::default());
        assert_eq!(junctions.len(), 1);
        let j = &junctions[0];
        assert!((j.pos.0.x - 60.0).abs() < 1e-3 && (j.pos.0.z - 50.0).abs() < 1e-3);
        let arms: Vec<(usize, bool)> = j.arms.iter().map(|a| (a.road, a.leaves)).collect();
        assert_eq!(arms, vec![(0, false), (1, false), (0, true)]);
        // The side road's lanes stop one radius before its end; nothing is left open after.
        let side = open_spans(1, roads[1].length_m(), &junctions);
        assert_eq!(side.len(), 1);
        assert_eq!(side[0].0, 0.0);
        assert!((side[0].1 - (48.0 - j.radius_m)).abs() < 1e-3);
    }

    #[test]
    fn roads_at_different_heights_pass_without_meeting() {
        let roads = [
            curve(1, (0.0, 0.0, 50.0), (100.0, 0.0, 50.0), 8.0),
            curve(2, (40.0, 6.0, 0.0), (40.0, 6.0, 100.0), 6.0),
        ];
        assert!(find_junctions(&roads, &JunctionParams::default()).is_empty());
        let loose = JunctionParams {
            max_height_gap_m: 10.0,
        };
        assert_eq!(find_junctions(&roads, &loose).len(), 1);
        assert_eq!(
            open_spans(0, roads[0].length_m(), &[]),
            vec![(0.0, roads[0].length_m())]
        );
    }

    #[test]
    fn parallel_roads_and_other_kinds_do_not_meet() {
        let mut river = road(
            3,
            vec![point(40.0, 0.0, 0.0, 6.0), point(40.0, 0.0, 100.0, 6.0)],
        );
        river.kind = SplineKind::River;
        let roads = [
            curve(1, (0.0, 0.0, 50.0), (100.0, 0.0, 50.0), 8.0),
            curve(2, (0.0, 0.0, 70.0), (100.0, 0.0, 70.0), 8.0),
            RoadCurve::new(river).unwrap(),
        ];
        assert!(find_junctions(&roads, &JunctionParams::default()).is_empty());
    }

    #[test]
    fn a_skew_crossing_sets_its_mouths_further_out() {
        let roads = [
            curve(1, (0.0, 0.0, 50.0), (200.0, 0.0, 50.0), 8.0),
            // 45 degrees to the first.
            curve(2, (50.0, 0.0, 0.0), (150.0, 0.0, 100.0), 8.0),
        ];
        let junctions = find_junctions(&roads, &JunctionParams::default());
        assert_eq!(junctions.len(), 1);
        // 4 / tan(22.5 degrees) + 0.5.
        assert!(
            (junctions[0].radius_m - 10.157).abs() < 0.01,
            "{}",
            junctions[0].radius_m
        );
        assert_eq!(junctions[0].arms.len(), 4);
    }

    #[test]
    fn three_roads_through_one_point_share_a_junction() {
        let roads = [
            curve(1, (0.0, 0.0, 50.0), (100.0, 0.0, 50.0), 6.0),
            curve(2, (50.0, 0.0, 0.0), (50.0, 0.0, 100.0), 6.0),
            curve(3, (10.0, 0.0, 10.5), (90.0, 0.0, 89.5), 6.0),
        ];
        let junctions = find_junctions(&roads, &JunctionParams::default());
        assert_eq!(junctions.len(), 1);
        assert_eq!(junctions[0].arms.len(), 6);
        assert_eq!(junctions[0].spans.len(), 3);
        let mut angles: Vec<f64> = junctions[0].arms.iter().map(|a| a.angle_rad).collect();
        let sorted = angles.clone();
        angles.sort_by(f64::total_cmp);
        assert_eq!(angles, sorted);
    }

    #[test]
    fn two_junctions_whose_discs_overlap_merge_into_one() {
        let roads = [
            curve(1, (0.0, 0.0, 50.0), (200.0, 0.0, 50.0), 8.0),
            curve(2, (100.0, 0.0, 0.0), (100.0, 0.0, 100.0), 8.0),
            // 7 m on: too far to share the first crossing's junction (6 m), but the two discs
            // of 4.5 m overlap.
            curve(3, (107.0, 0.0, 0.0), (107.0, 0.0, 100.0), 8.0),
        ];
        let params = JunctionParams::default();
        let (raw, _) = clustered_junctions(&roads, &params);
        assert_eq!(raw.len(), 2);
        let junctions = find_junctions(&roads, &params);
        assert_eq!(junctions.len(), 1);
        let j = &junctions[0];
        // The smallest disc holding both: halfway, (7 + 4.5 + 4.5) / 2 = 8 m, widened so the
        // six arms clear one another.
        assert!((j.pos.0.x - 103.5).abs() < 1e-9 && (j.pos.0.z - 50.0).abs() < 1e-9);
        assert!(j.radius_m >= 8.0 && j.radius_m < 9.0, "{}", j.radius_m);
        assert_eq!(j.arms.len(), 6);
        assert_eq!(j.spans.len(), 3);
        let mut angles: Vec<f64> = j.arms.iter().map(|a| a.angle_rad).collect();
        let sorted = angles.clone();
        angles.sort_by(f64::total_cmp);
        assert_eq!(angles, sorted);
        // Every mouth is on the disc's edge, and the main road's span covers both crossings.
        for arm in &j.arms {
            let at = roads[arm.road].at(arm.s_m).pos.0;
            let d = ((at.x - j.pos.0.x).powi(2) + (at.z - j.pos.0.z).powi(2)).sqrt();
            assert!((d - f64::from(j.radius_m)).abs() < 0.01, "{arm:?} at {d}");
        }
        let open = open_spans(0, roads[0].length_m(), &junctions);
        assert_eq!(open.len(), 2);
        assert!(open[0].1 < 95.5 && open[1].0 > 111.5, "{open:?}");
        // The pad and the lanes still cook.
        let grid = crate::roads::tests::grid();
        let chunks =
            crate::extrude_roads(&grid, &roads, &junctions, &crate::RoadMeshParams::default());
        assert!(chunks.iter().any(|c| !c.indices.is_empty()));
        let data =
            crate::cook_road_data(&grid, &roads, &junctions, &crate::RoadMeshParams::default());
        let records: Vec<_> = data.iter().flat_map(|c| c.junctions.iter()).collect();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].arms.len(), 6);
    }

    #[test]
    fn junctions_whose_discs_do_not_overlap_stay_apart() {
        let roads = [
            curve(1, (0.0, 0.0, 50.0), (200.0, 0.0, 50.0), 8.0),
            curve(2, (100.0, 0.0, 0.0), (100.0, 0.0, 100.0), 8.0),
            // 9 m on: the discs of 4.5 m only touch.
            curve(3, (109.0, 0.0, 0.0), (109.0, 0.0, 100.0), 8.0),
        ];
        let params = JunctionParams::default();
        let (raw, _) = clustered_junctions(&roads, &params);
        let junctions = find_junctions(&roads, &params);
        assert_eq!(junctions.len(), 2);
        assert_eq!(junctions, raw);
    }

    #[test]
    fn a_junction_above_another_does_not_merge_with_it() {
        let roads = [
            curve(1, (0.0, 0.0, 50.0), (200.0, 0.0, 50.0), 8.0),
            curve(2, (100.0, 0.0, 0.0), (100.0, 0.0, 100.0), 8.0),
            // A crossing 6 m up, 7.2 m from the first: the discs overlap but no road is shared.
            curve(3, (0.0, 6.0, 56.0), (200.0, 6.0, 56.0), 8.0),
            curve(4, (104.0, 6.0, 0.0), (104.0, 6.0, 100.0), 8.0),
        ];
        let junctions = find_junctions(&roads, &JunctionParams::default());
        assert_eq!(junctions.len(), 2);
        // With the height gap opened up every road meets every other, and the crossings are one
        // junction. (The two parallel roads now also meet where they end inside one another.)
        let loose = JunctionParams {
            max_height_gap_m: 10.0,
        };
        let junctions = find_junctions(&roads, &loose);
        let crossing: Vec<&Junction> = junctions
            .iter()
            .filter(|j| (j.pos.0.z - 53.0).abs() < 10.0)
            .collect();
        assert_eq!(crossing.len(), 1);
        assert_eq!(crossing[0].spans.len(), 4);
    }

    /// A seeded generator, so the test needs no RNG crate.
    fn next(seed: &mut u64) -> f64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    #[test]
    fn random_road_networks_give_no_overlapping_junctions() {
        let params = JunctionParams::default();
        let grid = crate::roads::tests::grid();
        let (mut merged, mut overlapping_before) = (0, 0);
        for case in 0..64u64 {
            let mut seed = 0x9E37_79B9_7F4A_7C15 ^ (case + 1);
            let count = 3 + (next(&mut seed) * 5.0) as u32;
            let mut roads = Vec::new();
            for id in 0..count {
                let width = 6.0 + (next(&mut seed) * 6.0) as f32;
                let points: Vec<_> = (0..2 + (next(&mut seed) * 2.0) as usize)
                    .map(|_| {
                        let (x, z) = (
                            20.0 + next(&mut seed) * 200.0,
                            20.0 + next(&mut seed) * 200.0,
                        );
                        point(x, 0.0, z, width)
                    })
                    .collect();
                if let Ok(curve) = RoadCurve::new(road(id, points)) {
                    roads.push(curve);
                }
            }
            let (raw, _) = clustered_junctions(&roads, &params);
            let junctions = find_junctions(&roads, &params);
            // The same roads give the same junctions, to the bit.
            assert_eq!(
                format!("{junctions:?}"),
                format!("{:?}", find_junctions(&roads, &params))
            );
            let overlaps = |list: &[Junction]| {
                let mut found = 0;
                for (at, a) in list.iter().enumerate() {
                    for b in &list[at + 1..] {
                        let (dx, dz) = (a.pos.0.x - b.pos.0.x, a.pos.0.z - b.pos.0.z);
                        let reach = f64::from(a.radius_m) + f64::from(b.radius_m);
                        if dx * dx + dz * dz < reach * reach {
                            found += 1;
                        }
                    }
                }
                found
            };
            assert_eq!(overlaps(&junctions), 0, "case {case}: {junctions:?}");
            overlapping_before += overlaps(&raw);
            merged += raw.len() - junctions.len();
            // Junctions no merge touched come back unchanged and in their order.
            let kept: Vec<usize> = junctions
                .iter()
                .filter_map(|j| raw.iter().position(|r| r == j))
                .collect();
            assert!(kept.windows(2).all(|w| w[0] < w[1]), "case {case}");
            for j in &junctions {
                for arm in &j.arms {
                    let length = roads[arm.road].length_m();
                    assert!(arm.s_m >= 0.0 && arm.s_m <= length, "case {case}: {arm:?}");
                    assert!(j.spans.iter().any(|s| s.road == arm.road), "case {case}");
                }
            }
            // Every junction still cooks into a pad and a road data record.
            crate::extrude_roads(&grid, &roads, &junctions, &crate::RoadMeshParams::default());
            let data =
                crate::cook_road_data(&grid, &roads, &junctions, &crate::RoadMeshParams::default());
            let records: usize = data.iter().map(|c| c.junctions.len()).sum();
            assert_eq!(records, junctions.len(), "case {case}");
        }
        // The networks are dense enough that merging is exercised.
        assert!(
            overlapping_before > 0 && merged > 0,
            "{overlapping_before} {merged}"
        );
    }
}
