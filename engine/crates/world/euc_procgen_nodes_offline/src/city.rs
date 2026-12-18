//! `city.layout@1` (PROC-13): a city's blocks, lots and junctions from its roads and districts.
//!
//! The roads (`Road` splines only) are sampled along the centripetal Catmull-Rom curve terrain
//! draws them on, put on the millimetre lattice, and noded into a planar graph
//! ([`euc_procgen::geom2d`]). A road end within half another road's width of its centreline
//! moves onto it, as terrain's junctions do. The graph's bounded faces are the blocks: each is
//! inset from its roads by half their width plus the sidewalk and split into lots by recursive
//! cuts across its oriented bounding box, every lot keeping a street front. Zoning comes from
//! the district holding a block's or lot's centroid.
//!
//! Every test of geometry is exact integer arithmetic on millimetres; constructions (curve
//! samples, offset lines, cut lines) use `f64` basic operations and `sqrt` and are rounded once.
//! Ids come from geometry and the node's stable id: a block's from its anchor half-edge, a
//! lot's from its block and its split path, a junction's from its point.

use std::collections::BTreeSet;
use std::sync::Arc;

use euc_math::{mix64, Spline, SplineKind, StreamId, Vec3};
use euc_procgen::city::{
    Block, BlockKind, CityLayout, District, Junction, JunctionKind, LandUse, Lot, RoadEdge, Zoning,
};
use euc_procgen::geom2d::{
    cut_ring, node_segments, obb, ring_centroid, ring_is_simple, twice_area, Containment,
    PlanarGraph, Polygon, Seg, P2,
};
use euc_procgen::{
    GenContext, NodeDesc, NodeInputs, NodeOutputs, NodeScope, NodeStableId, NodeTypeName,
    OutputElementId, ParamDesc, ParamValue, Params, PinData, PinDesc, PinType, ProcError, ProcNode,
    SplineClass, SplineSet,
};

/// Deepest a block is split.
pub const MAX_SPLIT_DEPTH: usize = 32;

/// A mitre longer than this many times the offset is cut off square (bevelled).
pub const MITRE_LIMIT: f64 = 4.0;

/// The node's parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct CityParams {
    pub districts: Vec<District>,
    pub sidewalk_m: f64,
    pub split_jitter: f64,
    pub curve_step_m: f64,
    pub max_height_gap_m: f64,
}

fn param_err(reason: String) -> ProcError {
    ProcError::Param {
        name: "districts".into(),
        reason,
    }
}

impl CityParams {
    pub fn read(params: &Params) -> Result<Self, ProcError> {
        let min_lot = params.f64("min_lot_m2")?;
        let max_lot = params.f64("max_lot_m2")?;
        let min_front = params.f64("min_frontage_m")?;
        let mut districts = Vec::new();
        for (i, entry) in params.list("districts")?.iter().enumerate() {
            districts.push(read_district(i, entry, (min_lot, max_lot, min_front))?);
        }
        // No two districts may overlap (sharing an edge is allowed).
        for i in 0..districts.len() {
            for j in i + 1..districts.len() {
                if overlap(&districts[i].polygon, &districts[j].polygon) {
                    return Err(param_err(format!(
                        "district `{}` overlaps district `{}`",
                        districts[j].name, districts[i].name
                    )));
                }
            }
        }
        let out = Self {
            districts,
            sidewalk_m: params.f64("sidewalk_m")?,
            split_jitter: params.f64("split_jitter")?,
            curve_step_m: params.f64("curve_step_m")?,
            max_height_gap_m: params.f64("max_height_gap_m")?,
        };
        let check = |name: &str, v: f64, lo: f64, hi: f64| {
            if v.is_finite() && v >= lo && v <= hi {
                Ok(())
            } else {
                Err(ProcError::Param {
                    name: name.into(),
                    reason: format!("{v} is outside {lo} to {hi}"),
                })
            }
        };
        check("sidewalk_m", out.sidewalk_m, 0.0, 20.0)?;
        check("split_jitter", out.split_jitter, 0.0, 0.4)?;
        check("curve_step_m", out.curve_step_m, 0.5, 50.0)?;
        check("max_height_gap_m", out.max_height_gap_m, 0.0, 100.0)?;
        Ok(out)
    }
}

fn read_district(
    index: usize,
    entry: &ParamValue,
    defaults: (f64, f64, f64),
) -> Result<District, ProcError> {
    let ParamValue::List(parts) = entry else {
        return Err(param_err(format!("entry {index} is not a list")));
    };
    let [ParamValue::Text(name), ParamValue::List(points), ParamValue::List(zoning)] =
        parts.as_slice()
    else {
        return Err(param_err(format!(
            "entry {index} is not [name, polygon, zoning]"
        )));
    };
    let bad = |reason: String| param_err(format!("district `{name}`: {reason}"));
    let mut ring = Vec::new();
    for (k, p) in points.iter().enumerate() {
        let pair = match p {
            ParamValue::List(pair) if pair.len() == 2 => pair,
            _ => return Err(bad(format!("point {k} is not an [x, z] pair"))),
        };
        let (Some(x), Some(z)) = (pair[0].as_f64(), pair[1].as_f64()) else {
            return Err(bad(format!("point {k} is not two numbers")));
        };
        ring.push(P2::from_m(x, z).ok_or_else(|| bad(format!("point {k} is out of range")))?);
    }
    let polygon =
        Polygon::new(ring).ok_or_else(|| bad("its polygon is not simple with an area".into()))?;
    let mut z = Zoning::default();
    let (mut min_lot, mut max_lot, mut min_front) = defaults;
    for kv in zoning {
        let ParamValue::List(pair) = kv else {
            return Err(bad("a zoning entry is not [key, value]".into()));
        };
        let [ParamValue::Text(key), value] = pair.as_slice() else {
            return Err(bad("a zoning entry is not [key, value]".into()));
        };
        let num = || {
            value
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| bad(format!("`{key}` is not a number")))
        };
        let text = || match value {
            ParamValue::Text(t) => Ok(t.clone()),
            _ => Err(bad(format!("`{key}` is not text"))),
        };
        let floors = |v: f64| {
            if (0.0..=255.0).contains(&v) && v.fract() == 0.0 {
                Ok(v as u8)
            } else {
                Err(bad(format!("`{key}` is not a floor count")))
            }
        };
        match key.as_str() {
            "use" => {
                let t = text()?;
                z.use_ = LandUse::parse(&t).ok_or_else(|| bad(format!("unknown use `{t}`")))?;
            }
            "density" => {
                let v = num()?;
                if !(0.0..=1.0).contains(&v) {
                    return Err(bad("`density` is outside 0 to 1".into()));
                }
                z.density = v as f32;
            }
            "floors_min" => z.floors.0 = floors(num()?)?,
            "floors_max" => z.floors.1 = floors(num()?)?,
            "era" => z.era = text()?,
            "style" => z.style = text()?,
            "profile" => z.profile = text()?,
            "min_lot_m2" => min_lot = num()?,
            "max_lot_m2" => max_lot = num()?,
            "min_frontage_m" => min_front = num()?,
            other => return Err(bad(format!("unknown zoning key `{other}`"))),
        }
    }
    if z.floors.0 > z.floors.1 {
        return Err(bad("`floors_min` is above `floors_max`".into()));
    }
    if !(min_lot > 0.0 && max_lot > min_lot && max_lot <= 1.0e7 && min_front >= 0.0) {
        return Err(bad(
            "its lot sizes need 0 < min < max ≤ 1e7 and frontage ≥ 0".into(),
        ));
    }
    Ok(District {
        name: name.clone(),
        polygon,
        zoning: z,
        min_lot_m2: min_lot,
        max_lot_m2: max_lot,
        min_frontage_m: min_front,
    })
}

/// True when two simple polygons' interiors meet (exact).
fn overlap(a: &Polygon, b: &Polygon) -> bool {
    for i in 0..a.len() {
        let (p, q) = a.edge(i);
        for j in 0..b.len() {
            let (r, s) = b.edge(j);
            if euc_procgen::geom2d::crosses_properly(p, q, r, s) {
                return true;
            }
        }
    }
    let inside = |x: &Polygon, y: &Polygon| {
        y.points
            .iter()
            .any(|p| x.contains(*p) == Containment::Inside)
            || x.contains(y.centroid()) == Containment::Inside
                && y.contains(y.centroid()) == Containment::Inside
    };
    inside(a, b) || inside(b, a) || a.canonical() == b.canonical()
}

// ---------- roads ----------

/// One sample of a road: position, width and surface height, metres.
#[derive(Clone, Copy, Debug)]
struct Sample {
    x: f64,
    z: f64,
    width: f64,
    height: f64,
}

/// A road sampled along its curve.
fn sample_road(points: &[euc_procgen::SplineVertex], step_m: f64) -> Option<Vec<Sample>> {
    let anchor = points[0].pos;
    let local: Vec<Vec3> = points
        .iter()
        .map(|p| {
            Vec3::new(
                (p.pos[0] - anchor[0]) as f32,
                (p.pos[1] - anchor[1]) as f32,
                (p.pos[2] - anchor[2]) as f32,
            )
        })
        .collect();
    let spline = Spline::new(SplineKind::CatmullRomCentripetal, local).ok()?;
    let length = spline.length();
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let count = ((f64::from(length) / step_m).ceil() as usize).max(1);
    let segments = spline.segment_count();
    let mut out = Vec::with_capacity(count + 1);
    for k in 0..=count {
        let s = length * (k as f32 / count as f32);
        let t = spline.t_at_distance(s);
        let p = spline.sample(t);
        let scaled = t.clamp(0.0, 1.0) * segments as f32;
        let seg = (scaled as usize).min(segments - 1);
        let u = f64::from(scaled - seg as f32);
        let (a, b) = (&points[seg], &points[seg + 1]);
        out.push(Sample {
            x: anchor[0] + f64::from(p.x),
            z: anchor[2] + f64::from(p.z),
            width: f64::from(a.width_m) + (f64::from(b.width_m) - f64::from(a.width_m)) * u,
            height: a.pos[1] + (b.pos[1] - a.pos[1]) * u,
        });
    }
    Some(out)
}

/// A road on the lattice: its points and, per point, width and height.
#[derive(Clone, Debug)]
struct LatticeRoad {
    id: OutputElementId,
    points: Vec<P2>,
    width: Vec<f64>,
    height: Vec<f64>,
}

/// One input segment of the noding, by road and the index of its first point.
#[derive(Clone, Copy, Debug)]
struct SegInfo {
    road: u32,
    a: P2,
    b: P2,
    wa: f64,
    wb: f64,
    ha: f64,
    hb: f64,
}

impl SegInfo {
    fn width(&self) -> f64 {
        (self.wa + self.wb) * 0.5
    }

    /// The surface height at `p`, linear along the segment.
    fn height_at(&self, p: P2) -> f64 {
        let len2 = self.a.dist2(self.b) as f64;
        if len2 == 0.0 {
            return self.ha;
        }
        let (ax, az) = ((p.x - self.a.x) as f64, (p.z - self.a.z) as f64);
        let (bx, bz) = ((self.b.x - self.a.x) as f64, (self.b.z - self.a.z) as f64);
        let t = ((ax * bx + az * bz) / len2).clamp(0.0, 1.0);
        self.ha + (self.hb - self.ha) * t
    }
}

/// The nearest point of segment `a b` to `p`, rounded, and the fraction along it.
fn nearest_on(p: P2, a: P2, b: P2) -> (P2, f64) {
    let (bx, bz) = ((b.x - a.x) as f64, (b.z - a.z) as f64);
    let len2 = bx * bx + bz * bz;
    if len2 == 0.0 {
        return (a, 0.0);
    }
    let t = ((((p.x - a.x) as f64) * bx + ((p.z - a.z) as f64) * bz) / len2).clamp(0.0, 1.0);
    let q = P2::new(a.x + (bx * t).round() as i64, a.z + (bz * t).round() as i64);
    (q, t)
}

/// Moves each road end that lies within half another road's width of its centreline onto it,
/// inserting the point into that road so the two meet exactly.
fn snap_ends(roads: &mut [LatticeRoad]) {
    for r in 0..roads.len() {
        for end in [0usize, 1] {
            let e = if end == 0 {
                roads[r].points[0]
            } else {
                *roads[r].points.last().expect("two points")
            };
            // Nearest other road within half its width: (dist², road, segment, point, t).
            let mut best: Option<(i128, usize, usize, P2, f64)> = None;
            for (o, other) in roads.iter().enumerate() {
                if o == r {
                    continue;
                }
                for k in 0..other.points.len() - 1 {
                    let (a, b) = (other.points[k], other.points[k + 1]);
                    let half = other.width[k].max(other.width[k + 1]) * 500.0;
                    let reach = half as i64 + 1;
                    if e.x < a.x.min(b.x) - reach
                        || e.x > a.x.max(b.x) + reach
                        || e.z < a.z.min(b.z) - reach
                        || e.z > a.z.max(b.z) + reach
                    {
                        continue;
                    }
                    let (q, t) = nearest_on(e, a, b);
                    let w = other.width[k] + (other.width[k + 1] - other.width[k]) * t;
                    let d2 = e.dist2(q);
                    let lim = w * 500.0;
                    if (d2 as f64) <= lim * lim && best.is_none_or(|(bd, ..)| d2 < bd) {
                        best = Some((d2, o, k, q, t));
                    }
                }
            }
            let Some((d2, o, k, q, t)) = best else {
                continue;
            };
            if d2 == 0 && roads[o].points.contains(&q) {
                continue;
            }
            // Insert `q` into the other road unless it is one of its points already.
            let other = &mut roads[o];
            if q != other.points[k] && q != other.points[k + 1] {
                let w = other.width[k] + (other.width[k + 1] - other.width[k]) * t;
                let h = other.height[k] + (other.height[k + 1] - other.height[k]) * t;
                other.points.insert(k + 1, q);
                other.width.insert(k + 1, w);
                other.height.insert(k + 1, h);
            }
            let road = &mut roads[r];
            if end == 0 {
                road.points[0] = q;
            } else {
                let last = road.points.len() - 1;
                road.points[last] = q;
            }
        }
    }
    for road in roads.iter_mut() {
        // Drop points a snap made equal to their neighbours.
        let mut k = 1;
        while k < road.points.len() {
            if road.points[k] == road.points[k - 1] {
                road.points.remove(k);
                road.width.remove(k);
                road.height.remove(k);
            } else {
                k += 1;
            }
        }
    }
}

/// The road graph: noded, with each edge's road and the points where roads pass over others.
struct Roads {
    graph: PlanarGraph,
    edges: Vec<RoadEdge>,
    overpasses: BTreeSet<P2>,
}

/// The roads on the lattice after their ends are snapped: the points noding starts from. Every
/// one of them is a vertex of the layout's road graph.
pub fn lattice_roads(set: &SplineSet, p: &CityParams) -> Result<Vec<Vec<P2>>, ProcError> {
    let ty = NodeTypeName::new("city.layout", 1).expect("a valid name");
    Ok(snapped_roads(set, p, &ty)?
        .into_iter()
        .map(|r| r.points)
        .collect())
}

fn snapped_roads(
    set: &SplineSet,
    p: &CityParams,
    node_type: &NodeTypeName,
) -> Result<Vec<LatticeRoad>, ProcError> {
    let failed = |reason: String| ProcError::NodeFailed {
        node: node_type.clone(),
        reason,
    };
    let mut roads = Vec::new();
    for spline in set.splines() {
        if spline.class != SplineClass::Road || spline.points.len() < 2 {
            continue;
        }
        // A road is sampled from its lower end, so a reversed road gives the same samples.
        let mut points = spline.points.clone();
        let forward: Vec<_> = points.iter().map(|v| (v.pos[0], v.pos[2])).collect();
        let backward: Vec<_> = points.iter().rev().map(|v| (v.pos[0], v.pos[2])).collect();
        let reversed_first = backward
            .iter()
            .zip(&forward)
            .find(|(b, f)| b != f)
            .is_some_and(|(b, f)| b.0.total_cmp(&f.0).then(b.1.total_cmp(&f.1)).is_lt());
        if reversed_first {
            points.reverse();
            for v in &mut points {
                v.bank_rad = -v.bank_rad;
            }
        }
        let samples = sample_road(&points, p.curve_step_m)
            .ok_or_else(|| failed(format!("road {:016x} has no curve to sample", spline.id.0)))?;
        let mut road = LatticeRoad {
            id: spline.id,
            points: Vec::new(),
            width: Vec::new(),
            height: Vec::new(),
        };
        for s in samples {
            let q = P2::from_m(s.x, s.z).ok_or_else(|| ProcError::Param {
                name: "roads".into(),
                reason: format!("road {:016x} runs out of range", spline.id.0),
            })?;
            if road.points.last() == Some(&q) {
                continue;
            }
            road.points.push(q);
            road.width.push(s.width);
            road.height.push(s.height);
        }
        if road.points.len() >= 2 {
            roads.push(road);
        }
    }
    snap_ends(&mut roads);
    Ok(roads)
}

fn build_roads(
    set: &SplineSet,
    p: &CityParams,
    node_type: &NodeTypeName,
) -> Result<Roads, ProcError> {
    let failed = |reason: String| ProcError::NodeFailed {
        node: node_type.clone(),
        reason,
    };
    let roads = snapped_roads(set, p, node_type)?;
    let mut infos: Vec<SegInfo> = Vec::new();
    let mut segs: Vec<Seg> = Vec::new();
    for (r, road) in roads.iter().enumerate() {
        for k in 0..road.points.len() - 1 {
            segs.push(Seg {
                a: road.points[k],
                b: road.points[k + 1],
                label: infos.len() as u32,
            });
            infos.push(SegInfo {
                road: r as u32,
                a: road.points[k],
                b: road.points[k + 1],
                wa: road.width[k],
                wb: road.width[k + 1],
                ha: road.height[k],
                hb: road.height[k + 1],
            });
        }
    }
    // Overlapping roads keep the wider; ties go to the lower spline id (the lower road).
    let prefer = |x: u32, y: u32| {
        let (a, b) = (&infos[x as usize], &infos[y as usize]);
        match a.width().total_cmp(&b.width()) {
            std::cmp::Ordering::Greater => x,
            std::cmp::Ordering::Less => y,
            std::cmp::Ordering::Equal => {
                if (a.road, x) <= (b.road, y) {
                    x
                } else {
                    y
                }
            }
        }
    };
    let (noded, crossings) = node_segments(&segs, prefer).map_err(|at| {
        let m = at.to_m();
        failed(format!(
            "the roads near ({:.1}, {:.1}) would not node",
            m[0], m[1]
        ))
    })?;
    let mut overpasses = BTreeSet::new();
    for c in &crossings {
        let (a, b) = (&infos[c.labels.0 as usize], &infos[c.labels.1 as usize]);
        if (a.height_at(c.at) - b.height_at(c.at)).abs() > p.max_height_gap_m {
            overpasses.insert(c.at);
        }
    }
    let mut graph = PlanarGraph::build(&noded);
    let mut edges = Vec::with_capacity(graph.labels.len());
    for (k, label) in graph.labels.iter_mut().enumerate() {
        let info = &infos[*label as usize];
        edges.push(RoadEdge {
            road: roads[info.road as usize].id,
            width_m: info.width() as f32,
        });
        *label = k as u32;
    }
    Ok(Roads {
        graph,
        edges,
        overpasses,
    })
}

// ---------- blocks ----------

/// Why a face has no inset.
#[derive(Debug)]
enum Inset {
    /// The sidewalks leave no ground: the face is narrower than its roads' reach.
    Empty,
    /// The inset exists but cannot be built on, for the reason given.
    Fails(String),
}

/// Insets a face's boundary (anticlockwise, with each edge's offset in metres).
fn inset(ring: &[P2], offsets: &[f64]) -> Result<Vec<P2>, Inset> {
    let origin = ring[0];
    let local = |p: P2| {
        [
            (p.x - origin.x) as f64 / 1000.0,
            (p.z - origin.z) as f64 / 1000.0,
        ]
    };
    // Merge runs of exactly collinear edges with the same offset into one.
    let n = ring.len();
    let mut edges: Vec<([f64; 2], [f64; 2], f64)> = Vec::new();
    let mut keep: Vec<usize> = Vec::new();
    for i in 0..n {
        let prev = (i + n - 1) % n;
        let (a, b, c) = (ring[prev], ring[i], ring[(i + 1) % n]);
        let straight = euc_procgen::geom2d::orient(a, b, c) == 0
            && (i128::from(b.x - a.x) * i128::from(c.x - b.x)
                + i128::from(b.z - a.z) * i128::from(c.z - b.z))
                > 0
            && offsets[prev] == offsets[i];
        if !straight {
            keep.push(i);
        }
    }
    if keep.len() < 2 {
        return Err(Inset::Empty);
    }
    for (k, &i) in keep.iter().enumerate() {
        let j = keep[(k + 1) % keep.len()];
        edges.push((local(ring[i]), local(ring[j]), offsets[i]));
    }
    // Each edge as a unit direction and left normal.
    let dir = |e: &([f64; 2], [f64; 2], f64)| {
        let (dx, dz) = (e.1[0] - e.0[0], e.1[1] - e.0[1]);
        let l = (dx * dx + dz * dz).sqrt();
        [dx / l, dz / l]
    };
    let mut active: Vec<usize> = (0..edges.len()).collect();
    for _ in 0..edges.len() {
        if active.len() < 3 {
            return Err(Inset::Empty);
        }
        // Corner points: for each active edge, its start and end on its offset line.
        let m = active.len();
        let mut corner_pts: Vec<Vec<[f64; 2]>> = Vec::with_capacity(m);
        let mut start: Vec<[f64; 2]> = vec![[0.0; 2]; m];
        let mut end: Vec<[f64; 2]> = vec![[0.0; 2]; m];
        for k in 0..m {
            let (ei, ej) = (&edges[active[k]], &edges[active[(k + 1) % m]]);
            let (ui, uj) = (dir(ei), dir(ej));
            let (ni, nj) = ([-ui[1], ui[0]], [-uj[1], uj[0]]);
            let (di, dj) = (ei.2, ej.2);
            // The ends of the two offset edges at the corner.
            let pi = [ei.1[0] + ni[0] * di, ei.1[1] + ni[1] * di];
            let pj = [ej.0[0] + nj[0] * dj, ej.0[1] + nj[1] * dj];
            let cross = ui[0] * uj[1] - ui[1] * uj[0];
            let dot = ui[0] * uj[0] + ui[1] * uj[1];
            let pts: Vec<[f64; 2]> = if cross.abs() < 1e-9 {
                if dot > 0.0 {
                    vec![pi, pj]
                } else {
                    // A dead end: a square cap beyond it.
                    vec![
                        [pi[0] + ui[0] * di, pi[1] + ui[1] * di],
                        [pj[0] + ui[0] * dj, pj[1] + ui[1] * dj],
                    ]
                }
            } else {
                // Lines pi + s·ui and pj + t·uj meet where s = cross(pj - pi, uj) / cross(ui, uj).
                let (wx, wz) = (pj[0] - pi[0], pj[1] - pi[1]);
                let s = (wx * uj[1] - wz * uj[0]) / cross;
                let x = [pi[0] + ui[0] * s, pi[1] + ui[1] * s];
                let reference = [(ei.1[0] + ej.0[0]) * 0.5, (ei.1[1] + ej.0[1]) * 0.5];
                let (rx, rz) = (x[0] - reference[0], x[1] - reference[1]);
                let far = (rx * rx + rz * rz).sqrt() > MITRE_LIMIT * di.max(dj);
                if cross > 0.0 && far {
                    vec![pi, pj]
                } else {
                    vec![x]
                }
            };
            end[k] = pts[0];
            start[(k + 1) % m] = *pts.last().expect("a point");
            corner_pts.push(pts);
        }
        // An edge whose ends crossed over has collapsed: drop the one that reversed most.
        let mut worst: Option<(f64, usize)> = None;
        for k in 0..m {
            let u = dir(&edges[active[k]]);
            let along = (end[k][0] - start[k][0]) * u[0] + (end[k][1] - start[k][1]) * u[1];
            if along < 0.0 && worst.is_none_or(|(w, _)| along < w) {
                worst = Some((along, k));
            }
        }
        if let Some((_, k)) = worst {
            active.remove(k);
            continue;
        }
        // The ring: each corner's points in order, the corner after edge k ends edge k.
        let mut out: Vec<P2> = Vec::new();
        for k in 0..m {
            // Corner k sits between edge k and edge k + 1; start from corner m - 1 so edge 0
            // comes first.
            let c = (k + m - 1) % m;
            for p in &corner_pts[c] {
                let q = P2::from_m(
                    p[0] + origin.x as f64 / 1000.0,
                    p[1] + origin.z as f64 / 1000.0,
                )
                .ok_or_else(|| Inset::Fails("the inset runs out of range".into()))?;
                if out.last() != Some(&q) {
                    out.push(q);
                }
            }
        }
        while out.len() > 1 && out.first() == out.last() {
            out.pop();
        }
        if out.len() < 3 || twice_area(&out) <= 0 {
            return Err(Inset::Empty);
        }
        if !ring_is_simple(&out) {
            return Err(Inset::Fails("the inset crosses itself".into()));
        }
        return Ok(out);
    }
    Err(Inset::Empty)
}

/// Splitting limits for one block, in exact units.
#[derive(Clone, Copy)]
struct Limits {
    /// Twice the least lot area, mm².
    min2: i128,
    max2: i128,
    min_front_m: f64,
}

impl Limits {
    fn of(d: &District) -> Self {
        Self {
            min2: (d.min_lot_m2 * 2.0e6).ceil() as i128,
            max2: (d.max_lot_m2 * 2.0e6).floor() as i128,
            min_front_m: d.min_frontage_m,
        }
    }
}

/// The longest run of consecutive street edges of a ring, in metres.
fn frontage_m(ring: &[P2], flags: &[bool]) -> f64 {
    let n = ring.len();
    let len = |i: usize| ring[i].dist_m(ring[(i + 1) % n]);
    if flags.iter().all(|f| *f) {
        return (0..n).map(len).sum();
    }
    // Start just after a non-street edge so no run wraps.
    let first = flags
        .iter()
        .position(|f| !*f)
        .expect("one edge is not a street");
    let (mut best, mut run) = (0.0f64, 0.0f64);
    for k in 1..=n {
        let i = (first + k) % n;
        if flags[i] {
            run += len(i);
            best = best.max(run);
        } else {
            run = 0.0;
        }
    }
    best
}

#[derive(Clone, Debug)]
struct Piece {
    ring: Vec<P2>,
    flags: Vec<bool>,
    path: Vec<u8>,
}

/// Inserts `q` between `a` and `b` (in either order) wherever they are neighbours in `ring`.
fn insert_between(ring: &mut Vec<P2>, flags: &mut Vec<bool>, a: P2, b: P2, q: P2) -> bool {
    let n = ring.len();
    for i in 0..n {
        let j = (i + 1) % n;
        if (ring[i] == a && ring[j] == b) || (ring[i] == b && ring[j] == a) {
            ring.insert(i + 1, q);
            let f = flags[i];
            flags.insert(i + 1, f);
            return true;
        }
    }
    false
}

/// The lattice line across `obb` perpendicular to `axis` at fraction `t` of its length,
/// moved `shift` millimetres along the axis.
fn cut_line(b: &euc_procgen::geom2d::Obb, long: bool, t: f64, shift: i64) -> Option<(P2, P2)> {
    let (axis, half) = if long {
        (b.long_axis, b.half_long)
    } else {
        (b.short_axis(), b.half_short)
    };
    let along = (t - 0.5) * 2.0 * half + shift as f64 / 1000.0;
    let c = [b.center[0] + axis[0] * along, b.center[1] + axis[1] * along];
    let v = [-axis[1], axis[0]];
    let reach = 2.0 * (b.half_long + b.half_short) + 10.0;
    Some((
        P2::from_m(c[0] - v[0] * reach, c[1] - v[1] * reach)?,
        P2::from_m(c[0] + v[0] * reach, c[1] + v[1] * reach)?,
    ))
}

/// Splits a block's ground into lots. Returns the outline with the cut points added and the
/// lots' rings, flags and split paths.
fn subdivide(
    outline: Vec<P2>,
    limits: Limits,
    jitter: f64,
    rng: euc_math::HashRng,
    block_id: OutputElementId,
) -> (Vec<P2>, Vec<bool>, Vec<Piece>) {
    let mut out_ring = outline;
    let mut out_flags = vec![true; out_ring.len()];
    let mut pieces: Vec<Piece> = vec![Piece {
        ring: out_ring.clone(),
        flags: out_flags.clone(),
        path: Vec::new(),
    }];
    let mut todo: Vec<usize> = vec![0];
    let stream = StreamId::from_name("city.split");
    while let Some(at) = todo.pop() {
        let piece = pieces[at].clone();
        if twice_area(&piece.ring) <= limits.max2 || piece.path.len() >= MAX_SPLIT_DEPTH {
            continue;
        }
        let Some(b) = obb(&piece.ring) else {
            continue;
        };
        let path_key = piece
            .path
            .iter()
            .fold(1u64, |h, k| mix64(h ^ u64::from(*k).wrapping_add(0x9e37)));
        let j = (f64::from(rng.f32(block_id.0, path_key, stream)) * 2.0 - 1.0) * jitter;
        let candidates = [(true, 0.5 + j), (true, 0.5), (false, 0.5 + j), (false, 0.5)];
        'cands: for (long, t) in candidates {
            for shift in [0i64, 1, -1, 2] {
                let Some((p0, p1)) = cut_line(&b, long, t, shift) else {
                    continue 'cands;
                };
                let Some((cut, splits)) = cut_ring(&piece.ring, &piece.flags, p0, p1) else {
                    continue;
                };
                // Every new piece must be simple, large enough and face a street.
                let ok = cut.iter().all(|(r, f)| {
                    let a2 = twice_area(r);
                    a2 > 0
                        && a2 >= limits.min2
                        && ring_is_simple(r)
                        && frontage_m(r, f) >= limits.min_front_m
                });
                if !ok {
                    continue 'cands;
                }
                // Put the cut points into the neighbours and the outline.
                let mut trial = pieces.clone();
                let mut ring2 = out_ring.clone();
                let mut flags2 = out_flags.clone();
                let n = piece.ring.len();
                let mut touched: BTreeSet<usize> = BTreeSet::new();
                for &(i, q) in &splits {
                    let (a, c) = (piece.ring[i], piece.ring[(i + 1) % n]);
                    for (k, other) in trial.iter_mut().enumerate() {
                        if k != at && insert_between(&mut other.ring, &mut other.flags, a, c, q) {
                            touched.insert(k);
                        }
                    }
                    insert_between(&mut ring2, &mut flags2, a, c, q);
                }
                let neighbours_ok = touched.iter().all(|&k| {
                    let r = &trial[k].ring;
                    let a2 = twice_area(r);
                    a2 >= limits.min2.min(twice_area(&pieces[k].ring))
                        && ring_is_simple(r)
                        && frontage_m(r, &trial[k].flags) + 1e-9
                            >= limits
                                .min_front_m
                                .min(frontage_m(&pieces[k].ring, &pieces[k].flags))
                });
                if !neighbours_ok || !ring_is_simple(&ring2) {
                    continue 'cands;
                }
                // Children in a fixed order: by their least point.
                let mut children: Vec<(Vec<P2>, Vec<bool>)> = cut;
                children.sort_by_key(|(r, _)| *r.iter().min().expect("a point"));
                pieces = trial;
                out_ring = ring2;
                out_flags = flags2;
                let mut first = true;
                let mut new_ids = Vec::new();
                for (k, (r, f)) in children.into_iter().enumerate() {
                    let mut path = piece.path.clone();
                    path.push(k as u8);
                    let child = Piece {
                        ring: r,
                        flags: f,
                        path,
                    };
                    if first {
                        pieces[at] = child;
                        new_ids.push(at);
                        first = false;
                    } else {
                        pieces.push(child);
                        new_ids.push(pieces.len() - 1);
                    }
                }
                // Depth first, in child order.
                todo.extend(new_ids.into_iter().rev());
                break 'cands;
            }
        }
    }
    (out_ring, out_flags, pieces)
}

/// The ring started at its least point, with its flags turned the same way.
fn canonical(ring: &[P2], flags: &[bool]) -> (Vec<P2>, Vec<bool>) {
    let i = (0..ring.len()).min_by_key(|&i| ring[i]).expect("a point");
    let mut r = ring[i..].to_vec();
    r.extend_from_slice(&ring[..i]);
    let mut f = flags[i..].to_vec();
    f.extend_from_slice(&flags[..i]);
    (r, f)
}

/// The district holding `p` (boundary counts inside), the lowest index on a tie.
fn district_of(districts: &[District], p: P2) -> Option<u16> {
    districts
        .iter()
        .position(|d| d.polygon.contains(p) != Containment::Outside)
        .map(|i| i as u16)
}

/// Builds the layout.
pub fn layout(
    node: NodeStableId,
    node_type: &NodeTypeName,
    rng: euc_math::HashRng,
    roads: &SplineSet,
    p: &CityParams,
) -> Result<CityLayout, ProcError> {
    let built = build_roads(roads, p, node_type)?;
    let g = &built.graph;
    // Junctions.
    let degrees = g.degrees();
    let mut junctions = Vec::new();
    for (v, &d) in degrees.iter().enumerate() {
        let at = g.vertices[v];
        let kind = if built.overpasses.contains(&at) {
            JunctionKind::Overpass
        } else {
            match d {
                1 => JunctionKind::DeadEnd,
                2 => continue,
                3 => JunctionKind::T,
                4 => JunctionKind::Cross,
                n => JunctionKind::NWay(n.min(255) as u8),
            }
        };
        let mut ids: Vec<OutputElementId> = g
            .half_edges
            .iter()
            .enumerate()
            .filter(|(_, h)| h.origin as usize == v)
            .map(|(h, _)| built.edges[g.labels[h / 2] as usize].road)
            .collect();
        ids.sort();
        ids.dedup();
        junctions.push(Junction {
            id: OutputElementId::keyed(node, &[0x6a75_6e63, at.x as u64, at.z as u64]),
            vertex: v as u32,
            kind,
            roads: ids,
        });
    }
    junctions.sort_by_key(|j| j.id);

    // Blocks.
    let mut blocks: Vec<(Block, Vec<Piece>)> = Vec::new();
    for (f, face) in g.faces.iter().enumerate().skip(1) {
        let cycle = g.cycle(face.outer);
        let ring = g.cycle_points(face.outer);
        let a = g.vertices[g.half_edges[face.outer as usize].origin as usize];
        let b = g.vertices[g.dest(face.outer) as usize];
        let id = OutputElementId::keyed(
            node,
            &[0x626c_6f63, a.x as u64, a.z as u64, b.x as u64, b.z as u64],
        );
        let district = district_of(&p.districts, ring_centroid(&ring));
        let mut block = Block {
            id,
            face: f as u32,
            polygon: ring.clone(),
            frontage: vec![true; ring.len()],
            kind: BlockKind::Outside,
            district,
            lots: (0, 0),
        };
        if !face.holes.is_empty() {
            block.kind = BlockKind::Irregular;
            blocks.push((block, Vec::new()));
            continue;
        }
        let Some(d) = district else {
            blocks.push((block, Vec::new()));
            continue;
        };
        let dist = &p.districts[d as usize];
        let offsets: Vec<f64> = cycle
            .iter()
            .map(|&h| {
                f64::from(built.edges[g.labels[(h / 2) as usize] as usize].width_m) * 0.5
                    + p.sidewalk_m
            })
            .collect();
        let ground = match inset(&ring, &offsets) {
            Ok(r) => r,
            // Nothing is left inside the sidewalks: no ground at all is less than any lot.
            Err(Inset::Empty) => {
                block.kind = BlockKind::Small;
                blocks.push((block, Vec::new()));
                continue;
            }
            Err(Inset::Fails(reason)) => {
                block.kind = BlockKind::Unbuildable(reason);
                blocks.push((block, Vec::new()));
                continue;
            }
        };
        let limits = Limits::of(dist);
        block.frontage = vec![true; ground.len()];
        block.polygon = ground.clone();
        if dist.zoning.use_ == LandUse::Park {
            block.kind = BlockKind::Park;
            let piece = Piece {
                ring: ground.clone(),
                flags: vec![true; ground.len()],
                path: Vec::new(),
            };
            blocks.push((block, vec![piece]));
            continue;
        }
        if twice_area(&ground) < limits.min2 {
            block.kind = BlockKind::Small;
            blocks.push((block, Vec::new()));
            continue;
        }
        if frontage_m(&ground, &block.frontage) < limits.min_front_m {
            block.kind = BlockKind::Unbuildable("too little street front".into());
            blocks.push((block, Vec::new()));
            continue;
        }
        let (outline, flags, pieces) = subdivide(ground, limits, p.split_jitter, rng, id);
        block.polygon = outline;
        block.frontage = flags;
        block.kind = BlockKind::Subdivided;
        blocks.push((block, pieces));
    }
    blocks.sort_by_key(|(b, _)| b.id);

    let mut out_blocks = Vec::with_capacity(blocks.len());
    let mut lots = Vec::new();
    let seed_stream = StreamId::from_name("city.lot_seed");
    for (bi, (mut block, pieces)) in blocks.into_iter().enumerate() {
        let first = lots.len() as u32;
        let mut mine = Vec::with_capacity(pieces.len());
        if let Some(d) = block.district {
            let dist = &p.districts[d as usize];
            let limits = Limits::of(dist);
            for piece in pieces {
                let (ring, flags) = canonical(&piece.ring, &piece.flags);
                let mut key = vec![0x006c_6f74u64, block.id.0, piece.path.len() as u64];
                key.extend(piece.path.chunks(8).map(|c| {
                    c.iter()
                        .enumerate()
                        .fold(0u64, |w, (i, k)| w | (u64::from(*k) << (8 * i)))
                }));
                let id = OutputElementId::keyed(node, &key);
                let lot_district = district_of(&p.districts, ring_centroid(&ring)).unwrap_or(d);
                let a2 = twice_area(&ring);
                mine.push(Lot {
                    id,
                    block: bi as u32,
                    frontage_m: frontage_m(&ring, &flags) as f32,
                    polygon: ring,
                    frontage: flags,
                    district: lot_district,
                    zoning: p.districts[lot_district as usize].zoning.clone(),
                    oversize: block.kind == BlockKind::Subdivided && a2 > limits.max2,
                    seed: rng.u64(id.0, 0, seed_stream),
                });
            }
        }
        mine.sort_by_key(|l: &Lot| l.id);
        lots.extend(mine);
        block.lots = (first, lots.len() as u32);
        out_blocks.push(block);
    }
    let mut graph = built.graph;
    // The faces keep their meaning; nothing else of the graph changes.
    graph.labels.shrink_to_fit();
    Ok(CityLayout {
        districts: p.districts.clone(),
        road_graph: graph,
        edges: built.edges,
        blocks: out_blocks,
        lots,
        junctions,
    })
}

/// `city.layout@1`.
pub struct CityLayoutNode;

impl ProcNode for CityLayoutNode {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: NodeTypeName::new("city.layout", 1).expect("a valid name"),
            category: "city".into(),
            inputs: vec![PinDesc::new("roads", PinType::SplineSet)],
            outputs: vec![PinDesc::new("city", PinType::CityLayout)],
            params: vec![
                ParamDesc::new(
                    "districts",
                    ParamValue::List(Vec::new()),
                    "Districts: [name, [[x, z], ...], [[key, value], ...]] with keys use, density, floors_min, floors_max, era, style, profile, min_lot_m2, max_lot_m2, min_frontage_m",
                ),
                ParamDesc::new("sidewalk_m", ParamValue::Float(3.0), "Sidewalk width beside every road")
                    .range(0.0, 20.0)
                    .unit("m"),
                ParamDesc::new("min_lot_m2", ParamValue::Float(300.0), "Smallest lot a cut may leave")
                    .range(1.0, 1.0e6)
                    .unit("m²"),
                ParamDesc::new("max_lot_m2", ParamValue::Float(2000.0), "Lots larger than this are cut")
                    .range(1.0, 1.0e7)
                    .unit("m²"),
                ParamDesc::new("min_frontage_m", ParamValue::Float(8.0), "Least street front a lot keeps")
                    .range(0.0, 1000.0)
                    .unit("m"),
                ParamDesc::new("split_jitter", ParamValue::Float(0.1), "How far from the middle a cut may move, as a fraction of the lot")
                    .range(0.0, 0.4),
                ParamDesc::new("curve_step_m", ParamValue::Float(4.0), "Longest chord when sampling a road's curve")
                    .range(0.5, 50.0)
                    .unit("m"),
                ParamDesc::new("max_height_gap_m", ParamValue::Float(1.5), "Roads crossing further apart in height than this pass over each other")
                    .range(0.0, 100.0)
                    .unit("m"),
            ],
        }
    }

    fn scope(&self) -> NodeScope {
        NodeScope::Global
    }

    fn runtime_allowed(&self) -> bool {
        false
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let p = CityParams::read(params)?;
        let roads = inputs.splines("roads")?;
        let city = layout(ctx.node, &self.desc().name, ctx.hash_rng(), roads, &p)?;
        Ok(NodeOutputs::new().with("city", PinData::CityLayout(Arc::new(city))))
    }
}
