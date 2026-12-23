//! Exact planar geometry on a millimetre lattice (PROC-13): points, polygons, predicates,
//! cutting by a line, the convex hull and OBB, segment noding and a doubly connected edge list.
//!
//! Every coordinate is a whole number of millimetres within ±2^31, so every predicate and every
//! area is exact integer arithmetic in `i128`. Constructions (an intersection point, an offset
//! line, an OBB axis) are computed and then rounded to the lattice once; nothing tests geometry
//! in floating point. The module imports nothing else from `euc_procgen`, so it can move into a
//! crate of its own unchanged (the spec's proposed `euc_geom2d`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Largest coordinate magnitude, in millimetres (about 2,147 km).
pub const MAX_COORD_MM: i64 = 1 << 31;

/// A point on the ground plane in whole millimetres: `x` east, `z` north. Points order by `x`,
/// then `z`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct P2 {
    pub x: i64,
    pub z: i64,
}

impl P2 {
    pub const fn new(x: i64, z: i64) -> Self {
        Self { x, z }
    }

    /// Metres to the lattice, rounded half away from zero; `None` for a coordinate that is not
    /// finite or lies beyond [`MAX_COORD_MM`].
    pub fn from_m(x: f64, z: f64) -> Option<Self> {
        Some(Self {
            x: mm(x)?,
            z: mm(z)?,
        })
    }

    /// The point in metres.
    pub fn to_m(self) -> [f64; 2] {
        [self.x as f64 / 1000.0, self.z as f64 / 1000.0]
    }

    fn sub(self, o: P2) -> (i128, i128) {
        (
            i128::from(self.x) - i128::from(o.x),
            i128::from(self.z) - i128::from(o.z),
        )
    }

    /// Squared distance in mm², exact.
    pub fn dist2(self, o: P2) -> i128 {
        let (dx, dz) = self.sub(o);
        dx * dx + dz * dz
    }

    /// Distance in metres.
    pub fn dist_m(self, o: P2) -> f64 {
        (self.dist2(o) as f64).sqrt() / 1000.0
    }
}

/// Metres to whole millimetres, rounded half away from zero, or `None` out of range.
pub fn mm(v: f64) -> Option<i64> {
    let r = (v * 1000.0).round();
    if r.is_finite() && r.abs() <= MAX_COORD_MM as f64 {
        Some(r as i64)
    } else {
        None
    }
}

/// Twice the signed area of triangle `a b c`: positive when `c` lies left of `a → b`
/// (anticlockwise, with x east and z north).
pub fn orient(a: P2, b: P2, c: P2) -> i128 {
    let (bx, bz) = b.sub(a);
    let (cx, cz) = c.sub(a);
    bx * cz - bz * cx
}

/// `n / d` rounded half away from zero (`d` non-zero).
pub fn div_round(n: i128, d: i128) -> i128 {
    let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
    if n >= 0 {
        (2 * n + d) / (2 * d)
    } else {
        -((-2 * n + d) / (2 * d))
    }
}

/// True when `p` lies on the closed segment `a b`.
pub fn on_segment(p: P2, a: P2, b: P2) -> bool {
    orient(a, b, p) == 0
        && p.x >= a.x.min(b.x)
        && p.x <= a.x.max(b.x)
        && p.z >= a.z.min(b.z)
        && p.z <= a.z.max(b.z)
}

fn sign(v: i128) -> i32 {
    match v.cmp(&0) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

/// True when the open segments `a b` and `c d` cross at one point inside both.
pub fn crosses_properly(a: P2, b: P2, c: P2, d: P2) -> bool {
    let (o1, o2) = (sign(orient(a, b, c)), sign(orient(a, b, d)));
    let (o3, o4) = (sign(orient(c, d, a)), sign(orient(c, d, b)));
    o1 * o2 < 0 && o3 * o4 < 0
}

/// The crossing of the lines through `a b` and `c d`, rounded to the lattice; `None` when they
/// are parallel.
pub fn line_intersection(a: P2, b: P2, c: P2, d: P2) -> Option<P2> {
    let (rx, rz) = b.sub(a);
    let (sx, sz) = d.sub(c);
    let denom = rx * sz - rz * sx;
    if denom == 0 {
        return None;
    }
    let (qx, qz) = c.sub(a);
    let tn = qx * sz - qz * sx;
    Some(P2 {
        x: (i128::from(a.x) + div_round(rx * tn, denom)) as i64,
        z: (i128::from(a.z) + div_round(rz * tn, denom)) as i64,
    })
}

/// Twice the signed area of a closed ring (no repeated last vertex); positive anticlockwise.
pub fn twice_area(ring: &[P2]) -> i128 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            i128::from(a.x) * i128::from(b.z) - i128::from(b.x) * i128::from(a.z)
        })
        .sum()
}

/// Where a point lies against a polygon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Containment {
    Inside,
    Boundary,
    Outside,
}

/// A ring of at least three points, closed implicitly. A [`Polygon::new`] polygon is simple and
/// anticlockwise.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Polygon {
    pub points: Vec<P2>,
}

impl Polygon {
    /// The ring made anticlockwise; `None` unless it is simple with positive area.
    pub fn new(mut points: Vec<P2>) -> Option<Self> {
        points.dedup();
        while points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        if twice_area(&points) < 0 {
            points.reverse();
        }
        let poly = Self { points };
        (poly.points.len() >= 3 && poly.twice_area() > 0 && poly.is_simple()).then_some(poly)
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn twice_area(&self) -> i128 {
        twice_area(&self.points)
    }

    /// Area in m².
    pub fn area_m2(&self) -> f64 {
        self.twice_area() as f64 / 2.0e6
    }

    /// Edge `i`: from point `i` to the next.
    pub fn edge(&self, i: usize) -> (P2, P2) {
        (self.points[i], self.points[(i + 1) % self.points.len()])
    }

    /// Whether `p` is inside, on the boundary of, or outside the polygon (exact).
    pub fn contains(&self, p: P2) -> Containment {
        let n = self.points.len();
        let mut inside = false;
        for i in 0..n {
            let (a, b) = self.edge(i);
            if on_segment(p, a, b) {
                return Containment::Boundary;
            }
            // Crossing number: an edge counts when it straddles the horizontal through `p`
            // (half-open in z) and crosses to the right of `p`.
            if (a.z > p.z) != (b.z > p.z) {
                let o = orient(a, b, p);
                // `p` is left of an upward edge, or right of a downward one: the edge passes
                // to the right of `p`.
                if (b.z > a.z && o > 0) || (b.z < a.z && o < 0) {
                    inside = !inside;
                }
            }
        }
        if inside {
            Containment::Inside
        } else {
            Containment::Outside
        }
    }

    /// True when no two edges meet except neighbours at their shared point, and no point
    /// repeats (exact).
    pub fn is_simple(&self) -> bool {
        ring_is_simple(&self.points)
    }

    /// The area-weighted centroid rounded to the lattice.
    pub fn centroid(&self) -> P2 {
        ring_centroid(&self.points)
    }

    /// The least point and its index.
    pub fn least(&self) -> (usize, P2) {
        let mut best = (0, self.points[0]);
        for (i, &p) in self.points.iter().enumerate() {
            if p < best.1 {
                best = (i, p);
            }
        }
        best
    }

    /// The ring started at its least point.
    pub fn canonical(&self) -> Polygon {
        let (i, _) = self.least();
        let mut points = self.points[i..].to_vec();
        points.extend_from_slice(&self.points[..i]);
        Polygon { points }
    }
}

/// The area-weighted centroid of a ring rounded to the lattice (its first point for a ring of
/// no area).
pub fn ring_centroid(ring: &[P2]) -> P2 {
    let a2 = twice_area(ring);
    if a2 == 0 {
        return ring[0];
    }
    let n = ring.len();
    let o = ring[0];
    let (mut cx, mut cz) = (0i128, 0i128);
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let (ax, az) = a.sub(o);
        let (bx, bz) = b.sub(o);
        let cross = ax * bz - bx * az;
        cx += (ax + bx) * cross;
        cz += (az + bz) * cross;
    }
    P2 {
        x: (i128::from(o.x) + div_round(cx, 3 * a2)) as i64,
        z: (i128::from(o.z) + div_round(cz, 3 * a2)) as i64,
    }
}

/// True when a closed ring is simple: no repeated point, no two edges touching except
/// neighbours at their shared point.
pub fn ring_is_simple(ring: &[P2]) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut seen = BTreeSet::new();
    if !ring.iter().all(|p| seen.insert(*p)) {
        return false;
    }
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        for j in i + 1..n {
            let (c, d) = (ring[j], ring[(j + 1) % n]);
            let next = j == i + 1;
            let prev = i == 0 && j == n - 1;
            if next {
                // Neighbours share `b == c`; they must not fold back over each other.
                if orient(a, b, d) == 0 && on_segment(d, a, b) || on_segment(a, c, d) {
                    return false;
                }
                continue;
            }
            if prev {
                if orient(c, d, b) == 0 && on_segment(b, c, d) || on_segment(c, a, b) {
                    return false;
                }
                continue;
            }
            if crosses_properly(a, b, c, d)
                || on_segment(c, a, b)
                || on_segment(d, a, b)
                || on_segment(a, c, d)
                || on_segment(b, c, d)
            {
                return false;
            }
        }
    }
    true
}

/// The convex hull, anticlockwise from the least point, without collinear points.
pub fn convex_hull(points: &[P2]) -> Vec<P2> {
    let mut pts: Vec<P2> = points.to_vec();
    pts.sort();
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let mut lower: Vec<P2> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && orient(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<P2> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && orient(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// An oriented bounding box: the centre, the unit long axis and the half lengths along the long
/// and the short axis (metres, a construction in `f64`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Obb {
    pub center: [f64; 2],
    pub long_axis: [f64; 2],
    pub half_long: f64,
    pub half_short: f64,
}

impl Obb {
    /// The short axis: the long one turned a quarter anticlockwise.
    pub fn short_axis(&self) -> [f64; 2] {
        [-self.long_axis[1], self.long_axis[0]]
    }
}

/// The least-area box around `points` with a side on a hull edge (rotating calipers). Ties go
/// to the earlier hull edge from the least point, so the result is fixed by the point set.
pub fn obb(points: &[P2]) -> Option<Obb> {
    let hull = convex_hull(points);
    if hull.len() < 2 {
        return None;
    }
    let o = hull[0].to_m();
    let local: Vec<[f64; 2]> = hull
        .iter()
        .map(|p| {
            let m = p.to_m();
            [m[0] - o[0], m[1] - o[1]]
        })
        .collect();
    let mut best: Option<(f64, Obb)> = None;
    let n = local.len();
    for i in 0..n {
        let (a, b) = (local[i], local[(i + 1) % n]);
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dz * dz).sqrt();
        if len == 0.0 {
            continue;
        }
        let u = [dx / len, dz / len];
        let v = [-u[1], u[0]];
        let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for p in &local {
            let pu = p[0] * u[0] + p[1] * u[1];
            let pv = p[0] * v[0] + p[1] * v[1];
            u0 = u0.min(pu);
            u1 = u1.max(pu);
            v0 = v0.min(pv);
            v1 = v1.max(pv);
        }
        let area = (u1 - u0) * (v1 - v0);
        let (cu, cv) = ((u0 + u1) * 0.5, (v0 + v1) * 0.5);
        let center = [o[0] + cu * u[0] + cv * v[0], o[1] + cu * u[1] + cv * v[1]];
        let (hu, hv) = ((u1 - u0) * 0.5, (v1 - v0) * 0.5);
        let candidate = if hu >= hv {
            Obb {
                center,
                long_axis: u,
                half_long: hu,
                half_short: hv,
            }
        } else {
            Obb {
                center,
                long_axis: v,
                half_long: hv,
                half_short: hu,
            }
        };
        if best.as_ref().is_none_or(|(a, _)| area < *a) {
            best = Some((area, candidate));
        }
    }
    best.map(|(_, b)| b)
}

/// The pieces a line through `p0` and `p1` cuts a simple anticlockwise ring into, each
/// anticlockwise, with a flag per edge carried from the edge it lies on (`true` stays with
/// every part of a flagged edge; the cut's own edges get `false`). Points where the line
/// crosses an edge are rounded to the lattice and inserted into the edge.
///
/// Returns `None` when the line passes through a vertex of the ring or does not cross it
/// (the caller moves the line). The rounded points are returned too, by the edge they split
/// (`(i, point)`, edge `i` running from point `i`), so a caller can insert them into
/// neighbouring rings that share the edge.
#[allow(clippy::type_complexity)]
pub fn cut_ring(
    ring: &[P2],
    flags: &[bool],
    p0: P2,
    p1: P2,
) -> Option<(Vec<(Vec<P2>, Vec<bool>)>, Vec<(usize, P2)>)> {
    let n = ring.len();
    let side: Vec<i32> = ring.iter().map(|&p| sign(orient(p0, p1, p))).collect();
    if side.contains(&0) {
        return None;
    }
    // Crossings: (edge, rounded point, exact position along the line as a fraction).
    let (dx, dz) = p1.sub(p0);
    let mut cuts: Vec<(usize, P2, (i128, i128))> = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        if side[i] != side[j] {
            let (a, b) = (ring[i], ring[j]);
            let q = line_intersection(a, b, p0, p1)?;
            // Position of the exact crossing along p0 → p1: t = cross(a - p0, b - a) / cross(d, b - a).
            let (ex, ez) = b.sub(a);
            let (ax, az) = a.sub(p0);
            let num = ax * ez - az * ex;
            let den = dx * ez - dz * ex;
            let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
            cuts.push((i, q, (num, den)));
        }
    }
    if cuts.is_empty() {
        return None;
    }
    // A rounded point that lands on an existing vertex would give a degenerate edge.
    if cuts
        .iter()
        .any(|(i, q, _)| *q == ring[*i] || *q == ring[(*i + 1) % n])
    {
        return None;
    }
    // Insert the points.
    let mut points: Vec<P2> = Vec::with_capacity(n + cuts.len());
    let mut fl: Vec<bool> = Vec::with_capacity(n + cuts.len());
    let mut at_cut: Vec<usize> = Vec::with_capacity(cuts.len());
    let mut c = 0;
    for i in 0..n {
        points.push(ring[i]);
        fl.push(flags[i]);
        while c < cuts.len() && cuts[c].0 == i {
            at_cut.push(points.len());
            points.push(cuts[c].1);
            fl.push(flags[i]);
            c += 1;
        }
    }
    // Pair the crossings along the line: (0,1), (2,3), ...; between each pair the line runs
    // inside the ring.
    let mut order: Vec<usize> = (0..cuts.len()).collect();
    order.sort_by(|&x, &y| {
        let (nx, dx_) = cuts[x].2;
        let (ny, dy_) = cuts[y].2;
        (nx * dy_).cmp(&(ny * dx_))
    });
    if !order.len().is_multiple_of(2) {
        return None;
    }
    // Chords between vertex indices in `points`.
    let chords: Vec<(P2, P2)> = order
        .chunks(2)
        .map(|pair| (points[at_cut[pair[0]]], points[at_cut[pair[1]]]))
        .collect();
    let mut pieces: Vec<(Vec<P2>, Vec<bool>)> = vec![(points, fl)];
    for (qa, qb) in chords {
        let k = pieces
            .iter()
            .position(|(p, _)| p.contains(&qa) && p.contains(&qb))?;
        let (p, f) = pieces.swap_remove(k);
        let ia = p.iter().position(|x| *x == qa)?;
        let ib = p.iter().position(|x| *x == qb)?;
        let (i, j) = (ia.min(ib), ia.max(ib));
        // Piece one: i..=j, closed by the chord j → i. Piece two: j.., ..=i, closed by i → j.
        let mut one: Vec<P2> = p[i..=j].to_vec();
        let mut one_f: Vec<bool> = f[i..j].to_vec();
        one_f.push(false);
        let mut two: Vec<P2> = p[j..].to_vec();
        two.extend_from_slice(&p[..=i]);
        let mut two_f: Vec<bool> = f[j..].to_vec();
        two_f.extend_from_slice(&f[..i]);
        two_f.push(false);
        if one.len() < 3 || two.len() < 3 {
            return None;
        }
        one.shrink_to_fit();
        pieces.push((one, one_f));
        pieces.push((two, two_f));
    }
    let splits = cuts.iter().map(|(i, q, _)| (*i, *q)).collect();
    Some((pieces, splits))
}

// ---------- noding ----------

/// A segment with the caller's label.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Seg {
    pub a: P2,
    pub b: P2,
    pub label: u32,
}

/// Where two segments crossed properly while noding: the rounded point and both labels.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Crossing {
    pub at: P2,
    pub labels: (u32, u32),
}

/// Side of the grid squares segments are sorted into while noding, in millimetres.
pub const NODE_CELL_MM: i64 = 64_000;

/// Most noding passes before [`node_segments`] gives up.
pub const NODE_PASSES: usize = 8;

/// Splits segments wherever they cross, touch or overlap so that no two meet except at shared
/// end points. A proper crossing is rounded to the lattice and split in both; a point lying
/// inside another segment splits it there; collinear overlaps become one segment, labelled by
/// `prefer(a, b)`. Passes repeat until none finds anything, at most [`NODE_PASSES`]; `Err`
/// names a place that would not settle. Output is sorted by `(a, b)` with `a < b`.
pub fn node_segments(
    segs: &[Seg],
    prefer: impl Fn(u32, u32) -> u32,
) -> Result<(Vec<Seg>, Vec<Crossing>), P2> {
    let mut cur: Vec<Seg> = normalise(segs, &prefer);
    let mut crossings: BTreeSet<Crossing> = BTreeSet::new();
    for _ in 0..NODE_PASSES {
        // Candidate pairs from the grid.
        let mut cells: BTreeMap<(i64, i64), Vec<u32>> = BTreeMap::new();
        for (k, s) in cur.iter().enumerate() {
            let cx0 = s.a.x.min(s.b.x).div_euclid(NODE_CELL_MM);
            let cx1 = s.a.x.max(s.b.x).div_euclid(NODE_CELL_MM);
            let cz0 = s.a.z.min(s.b.z).div_euclid(NODE_CELL_MM);
            let cz1 = s.a.z.max(s.b.z).div_euclid(NODE_CELL_MM);
            for cx in cx0..=cx1 {
                for cz in cz0..=cz1 {
                    cells.entry((cx, cz)).or_default().push(k as u32);
                }
            }
        }
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        for list in cells.values() {
            for (i, &x) in list.iter().enumerate() {
                for &y in &list[i + 1..] {
                    pairs.push((x.min(y), x.max(y)));
                }
            }
        }
        pairs.sort_unstable();
        pairs.dedup();
        let mut splits: BTreeMap<u32, BTreeSet<P2>> = BTreeMap::new();
        for (i, j) in pairs {
            let (s, t) = (cur[i as usize], cur[j as usize]);
            if s.a.x.max(s.b.x) < t.a.x.min(t.b.x)
                || t.a.x.max(t.b.x) < s.a.x.min(s.b.x)
                || s.a.z.max(s.b.z) < t.a.z.min(t.b.z)
                || t.a.z.max(t.b.z) < s.a.z.min(s.b.z)
            {
                continue;
            }
            if crosses_properly(s.a, s.b, t.a, t.b) {
                let q = line_intersection(s.a, s.b, t.a, t.b).ok_or(s.a)?;
                crossings.insert(Crossing {
                    at: q,
                    labels: (s.label.min(t.label), s.label.max(t.label)),
                });
                splits.entry(i).or_default().insert(q);
                splits.entry(j).or_default().insert(q);
                continue;
            }
            for (x, y, k) in [(s, t, j), (t, s, i)] {
                // An end of `x` inside `y` splits `y` there.
                for p in [x.a, x.b] {
                    if p != y.a && p != y.b && on_segment(p, y.a, y.b) {
                        splits.entry(k).or_default().insert(p);
                    }
                }
            }
        }
        if splits.is_empty() {
            return Ok((cur, crossings.into_iter().collect()));
        }
        let mut next: Vec<Seg> = Vec::with_capacity(cur.len() + splits.len());
        for (k, s) in cur.iter().enumerate() {
            match splits.get(&(k as u32)) {
                None => next.push(*s),
                Some(points) => {
                    let mut along: Vec<P2> = points
                        .iter()
                        .copied()
                        .filter(|p| *p != s.a && *p != s.b)
                        .collect();
                    along.sort_by_key(|p| p.dist2(s.a));
                    let mut from = s.a;
                    for p in along {
                        next.push(Seg {
                            a: from,
                            b: p,
                            label: s.label,
                        });
                        from = p;
                    }
                    next.push(Seg {
                        a: from,
                        b: s.b,
                        label: s.label,
                    });
                }
            }
        }
        cur = normalise(&next, &prefer);
    }
    Err(cur.first().map_or(P2::default(), |s| s.a))
}

/// Drops empty segments, orders each `a < b`, sorts, and merges duplicates by `prefer`.
fn normalise(segs: &[Seg], prefer: &impl Fn(u32, u32) -> u32) -> Vec<Seg> {
    let mut by_key: BTreeMap<(P2, P2), u32> = BTreeMap::new();
    for s in segs {
        if s.a == s.b {
            continue;
        }
        let key = if s.a < s.b { (s.a, s.b) } else { (s.b, s.a) };
        by_key
            .entry(key)
            .and_modify(|l| *l = prefer(*l, s.label))
            .or_insert(s.label);
    }
    by_key
        .into_iter()
        .map(|((a, b), label)| Seg { a, b, label })
        .collect()
}

// ---------- the doubly connected edge list ----------

pub const NONE: u32 = u32::MAX;

/// One directed half of an edge. Half-edges `2k` and `2k + 1` are twins; a half-edge's face
/// lies on its left.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HalfEdge {
    pub origin: u32,
    pub next: u32,
    pub prev: u32,
    pub face: u32,
}

/// A face: one half-edge of its outer boundary (`NONE` for the unbounded face) and one of each
/// hole's boundary.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Face {
    pub outer: u32,
    pub holes: Vec<u32>,
}

/// A planar straight-line graph as a doubly connected edge list. Face 0 is the unbounded face.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PlanarGraph {
    pub vertices: Vec<P2>,
    pub half_edges: Vec<HalfEdge>,
    /// The label of each edge (half-edge `h` has edge `h / 2`).
    pub labels: Vec<u32>,
    pub faces: Vec<Face>,
}

/// Compares directions by angle anticlockwise from +x, exactly.
fn angle_cmp(a: (i128, i128), b: (i128, i128)) -> Ordering {
    let half = |(x, z): (i128, i128)| if z > 0 || (z == 0 && x > 0) { 0 } else { 1 };
    half(a)
        .cmp(&half(b))
        .then_with(|| 0.cmp(&(a.0 * b.1 - a.1 * b.0)))
}

impl PlanarGraph {
    /// Builds the graph from noded segments (no two meeting except at shared end points, as
    /// [`node_segments`] leaves them). Vertices are sorted by point; edges keep the input
    /// order, each from its lower to its higher point.
    pub fn build(segs: &[Seg]) -> Self {
        let mut points: Vec<P2> = segs.iter().flat_map(|s| [s.a, s.b]).collect();
        points.sort_unstable();
        points.dedup();
        let index = |p: P2| points.binary_search(&p).expect("a segment end") as u32;
        let mut half_edges: Vec<HalfEdge> = Vec::with_capacity(segs.len() * 2);
        let mut labels = Vec::with_capacity(segs.len());
        for s in segs {
            let (a, b) = if s.a < s.b { (s.a, s.b) } else { (s.b, s.a) };
            for o in [index(a), index(b)] {
                half_edges.push(HalfEdge {
                    origin: o,
                    next: NONE,
                    prev: NONE,
                    face: NONE,
                });
            }
            labels.push(s.label);
        }
        // Outgoing half-edges by vertex, anticlockwise.
        let mut out: Vec<Vec<u32>> = vec![Vec::new(); points.len()];
        for (h, e) in half_edges.iter().enumerate() {
            out[e.origin as usize].push(h as u32);
        }
        let dest = |h: u32| half_edges[(h ^ 1) as usize].origin;
        for (v, list) in out.iter_mut().enumerate() {
            let o = points[v];
            list.sort_by(|&x, &y| {
                angle_cmp(
                    points[dest(x) as usize].sub(o),
                    points[dest(y) as usize].sub(o),
                )
            });
        }
        // next(h) for h = u → v: the outgoing half-edge at v just clockwise of twin(h).
        let mut pos = vec![0usize; half_edges.len()];
        for list in &out {
            for (i, &h) in list.iter().enumerate() {
                pos[h as usize] = i;
            }
        }
        for h in 0..half_edges.len() as u32 {
            let t = h ^ 1;
            let v = half_edges[t as usize].origin as usize;
            let list = &out[v];
            let i = pos[t as usize];
            let n = list[(i + list.len() - 1) % list.len()];
            half_edges[h as usize].next = n;
            half_edges[n as usize].prev = h;
        }
        let mut graph = Self {
            vertices: points,
            half_edges,
            labels,
            faces: vec![Face {
                outer: NONE,
                holes: Vec::new(),
            }],
        };
        graph.make_faces();
        graph
    }

    pub fn dest(&self, h: u32) -> u32 {
        self.half_edges[(h ^ 1) as usize].origin
    }

    /// The half-edges of the cycle through `h`, from `h`.
    pub fn cycle(&self, h: u32) -> Vec<u32> {
        let mut out = vec![h];
        let mut x = self.half_edges[h as usize].next;
        while x != h {
            out.push(x);
            x = self.half_edges[x as usize].next;
        }
        out
    }

    /// The points of the cycle through `h`.
    pub fn cycle_points(&self, h: u32) -> Vec<P2> {
        self.cycle(h)
            .into_iter()
            .map(|x| self.vertices[self.half_edges[x as usize].origin as usize])
            .collect()
    }

    /// Assigns faces: each anticlockwise cycle (positive area) is a bounded face; every other
    /// cycle is the outer boundary of a connected piece and becomes a hole of the smallest
    /// bounded face containing it, or of the unbounded face.
    fn make_faces(&mut self) {
        let n = self.half_edges.len() as u32;
        let mut cycle_of = vec![NONE; n as usize];
        let mut cycles: Vec<(u32, i128)> = Vec::new();
        for h in 0..n {
            if cycle_of[h as usize] != NONE {
                continue;
            }
            let c = cycles.len() as u32;
            let mut start = h;
            for x in self.cycle(h) {
                cycle_of[x as usize] = c;
                // Start each cycle at its least (origin, destination) half-edge.
                let key = |e: u32| {
                    (
                        self.vertices[self.half_edges[e as usize].origin as usize],
                        self.vertices[self.dest(e) as usize],
                    )
                };
                if key(x) < key(start) {
                    start = x;
                }
            }
            let area = twice_area(&self.cycle_points(start));
            cycles.push((start, area));
        }
        // Bounded faces, in the order of their start half-edges' keys.
        let mut bounded: Vec<usize> = (0..cycles.len()).filter(|&c| cycles[c].1 > 0).collect();
        let key = |g: &Self, e: u32| {
            (
                g.vertices[g.half_edges[e as usize].origin as usize],
                g.vertices[g.dest(e) as usize],
            )
        };
        bounded.sort_by_key(|&c| key(self, cycles[c].0));
        let mut face_of_cycle = vec![NONE; cycles.len()];
        let rings: Vec<Vec<P2>> = bounded
            .iter()
            .map(|&c| self.cycle_points(cycles[c].0))
            .collect();
        for (k, &c) in bounded.iter().enumerate() {
            face_of_cycle[c] = self.faces.len() as u32;
            self.faces.push(Face {
                outer: cycles[c].0,
                holes: Vec::new(),
            });
            let _ = k;
        }
        let mut holes: Vec<usize> = (0..cycles.len()).filter(|&c| cycles[c].1 <= 0).collect();
        holes.sort_by_key(|&c| key(self, cycles[c].0));
        for c in holes {
            let p = self.vertices[self.half_edges[cycles[c].0 as usize].origin as usize];
            let mut best: Option<(i128, usize)> = None;
            for (k, ring) in rings.iter().enumerate() {
                let poly = Polygon {
                    points: ring.clone(),
                };
                if poly.contains(p) == Containment::Inside {
                    let a = cycles[bounded[k]].1;
                    if best.is_none_or(|(b, _)| a < b) {
                        best = Some((a, k));
                    }
                }
            }
            let face = best.map_or(0, |(_, k)| face_of_cycle[bounded[k]]);
            face_of_cycle[c] = face;
            self.faces[face as usize].holes.push(cycles[c].0);
        }
        for h in 0..n {
            self.half_edges[h as usize].face = face_of_cycle[cycle_of[h as usize] as usize];
        }
    }

    /// Edges at each vertex.
    pub fn degrees(&self) -> Vec<u32> {
        let mut d = vec![0u32; self.vertices.len()];
        for e in &self.half_edges {
            d[e.origin as usize] += 1;
        }
        d
    }

    /// The number of connected pieces.
    pub fn components(&self) -> usize {
        let mut parent: Vec<u32> = (0..self.vertices.len() as u32).collect();
        fn find(p: &mut [u32], mut x: u32) -> u32 {
            while p[x as usize] != x {
                p[x as usize] = p[p[x as usize] as usize];
                x = p[x as usize];
            }
            x
        }
        for e in 0..self.labels.len() as u32 {
            let a = find(&mut parent, self.half_edges[(2 * e) as usize].origin);
            let b = find(&mut parent, self.half_edges[(2 * e + 1) as usize].origin);
            if a != b {
                parent[a.max(b) as usize] = a.min(b);
            }
        }
        (0..self.vertices.len() as u32)
            .filter(|&v| find(&mut parent, v) == v)
            .count()
    }

    /// Checks the structure: twins, next and prev agree, faces close, and V − E + F = 1 + C.
    pub fn check(&self) -> Result<(), String> {
        let n = self.half_edges.len() as u32;
        for h in 0..n {
            let e = self.half_edges[h as usize];
            if self.half_edges[e.prev as usize].next != h {
                return Err(format!("half-edge {h}: next(prev) is not itself"));
            }
            if self.half_edges[e.next as usize].origin != self.dest(h) {
                return Err(format!("half-edge {h}: next does not start where it ends"));
            }
            if self.half_edges[e.next as usize].face != e.face {
                return Err(format!("half-edge {h}: next is on another face"));
            }
        }
        let v = self.vertices.len() as i64;
        let e = self.labels.len() as i64;
        let f = self.faces.len() as i64;
        let c = self.components() as i64;
        if v - e + f != 1 + c {
            return Err(format!("Euler: V {v} - E {e} + F {f} != 1 + C {c}"));
        }
        for (i, face) in self.faces.iter().enumerate().skip(1) {
            if twice_area(&self.cycle_points(face.outer)) <= 0 {
                return Err(format!("face {i} has no area"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i64, z: i64) -> P2 {
        P2::new(x, z)
    }

    #[test]
    fn orientation_and_rounding() {
        assert!(orient(p(0, 0), p(10, 0), p(5, 1)) > 0);
        assert!(orient(p(0, 0), p(10, 0), p(5, -1)) < 0);
        assert_eq!(orient(p(0, 0), p(10, 0), p(20, 0)), 0);
        assert_eq!(div_round(5, 2), 3);
        assert_eq!(div_round(-5, 2), -3);
        assert_eq!(div_round(4, 3), 1);
        assert_eq!(div_round(-4, -3), 1);
        assert_eq!(P2::from_m(1.0005, -1.0005), Some(p(1001, -1001)));
        assert_eq!(P2::from_m(3.0e6, 0.0), None);
        assert_eq!(
            line_intersection(p(0, 0), p(10, 10), p(0, 10), p(10, 0)),
            Some(p(5, 5))
        );
        // 1/3 rounds down, 2/3 up.
        assert_eq!(
            line_intersection(p(0, 0), p(3, 0), p(1, -1), p(1, 1)),
            Some(p(1, 0))
        );
    }

    #[test]
    fn points_on_edges_and_vertices_count_as_boundary() {
        let sq = Polygon::new(vec![p(0, 0), p(10, 0), p(10, 10), p(0, 10)]).unwrap();
        assert_eq!(sq.contains(p(5, 5)), Containment::Inside);
        assert_eq!(sq.contains(p(10, 5)), Containment::Boundary);
        assert_eq!(sq.contains(p(0, 0)), Containment::Boundary);
        assert_eq!(sq.contains(p(11, 5)), Containment::Outside);
        assert_eq!(sq.contains(p(5, 10)), Containment::Boundary);
        assert_eq!(sq.contains(p(-1, 10)), Containment::Outside);
        // A ring given clockwise is turned.
        let cw = Polygon::new(vec![p(0, 0), p(0, 10), p(10, 10), p(10, 0)]).unwrap();
        assert!(cw.twice_area() > 0);
        assert_eq!(sq.centroid(), p(5, 5));
    }

    #[test]
    fn the_simple_check() {
        let bow = vec![p(0, 0), p(10, 10), p(10, 0), p(0, 10)];
        assert!(!ring_is_simple(&bow));
        let touch = vec![p(0, 0), p(10, 0), p(5, 0), p(5, 5)];
        assert!(!ring_is_simple(&touch));
        let l = vec![p(0, 0), p(10, 0), p(10, 5), p(5, 5), p(5, 10), p(0, 10)];
        assert!(ring_is_simple(&l));
        let pinch = vec![p(0, 0), p(10, 0), p(5, 5), p(10, 10), p(0, 10), p(5, 5)];
        assert!(!ring_is_simple(&pinch));
    }

    #[test]
    fn a_line_cut_tiles_a_non_convex_polygon_exactly() {
        // A U shape cut across both arms gives three pieces.
        let u = vec![
            p(0, 0),
            p(30_000, 0),
            p(30_000, 20_000),
            p(20_000, 20_000),
            p(20_000, 7_000),
            p(10_000, 7_000),
            p(10_000, 20_000),
            p(0, 20_000),
        ];
        let flags = vec![true; u.len()];
        let (pieces, splits) = cut_ring(&u, &flags, p(-1_000, 13_333), p(40_000, 13_334)).unwrap();
        assert_eq!(pieces.len(), 3);
        assert_eq!(splits.len(), 4);
        let total: i128 = pieces.iter().map(|(r, _)| twice_area(r)).sum();
        // Inserted points sit off the original edges by under a millimetre: the pieces tile the
        // ring with the points inserted.
        let mut refined = u.clone();
        let mut ins = splits.clone();
        ins.sort_by_key(|e| std::cmp::Reverse(e.0));
        for (i, q) in ins {
            refined.insert(i + 1, q);
        }
        assert_eq!(total, twice_area(&refined));
        for (r, f) in &pieces {
            assert!(ring_is_simple(r));
            assert!(twice_area(r) > 0);
            assert_eq!(r.len(), f.len());
        }
        // A line through a vertex is refused.
        assert!(cut_ring(&u, &flags, p(0, 0), p(1, 1)).is_none());
    }

    #[test]
    fn the_obb_of_a_rotated_rectangle() {
        // A 40 × 10 m rectangle turned by the 3-4-5 angle.
        let (ux, uz) = (0.8, 0.6);
        let corner =
            |a: f64, b: f64| P2::from_m(a * ux - b * uz + 100.0, a * uz + b * ux - 50.0).unwrap();
        let pts = vec![
            corner(0.0, 0.0),
            corner(40.0, 0.0),
            corner(40.0, 10.0),
            corner(0.0, 10.0),
        ];
        let b = obb(&pts).unwrap();
        assert!((b.half_long - 20.0).abs() < 1e-3, "{b:?}");
        assert!((b.half_short - 5.0).abs() < 1e-3, "{b:?}");
        assert!((b.long_axis[0].abs() - 0.8).abs() < 1e-4, "{b:?}");
    }

    #[test]
    fn eight_lines_through_one_point_meet_at_one_vertex() {
        let c = p(1_000, 1_000);
        let mut segs = Vec::new();
        for (k, (dx, dz)) in [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (3, 1),
            (1, 3),
            (-3, 1),
            (2, -5),
        ]
        .into_iter()
        .enumerate()
        {
            segs.push(Seg {
                a: p(c.x - dx * 500, c.z - dz * 500),
                b: p(c.x + dx * 500, c.z + dz * 500),
                label: k as u32,
            });
        }
        let (noded, _) = node_segments(&segs, |a, b| a.min(b)).unwrap();
        let g = PlanarGraph::build(&noded);
        g.check().unwrap();
        let deg = g.degrees();
        let at = g.vertices.binary_search(&c).unwrap();
        assert_eq!(deg[at], 16);
        assert_eq!(g.faces.len(), 1, "a star has no bounded face");
    }

    #[test]
    fn a_collinear_overlap_is_merged() {
        let segs = vec![
            Seg {
                a: p(0, 0),
                b: p(10_000, 0),
                label: 1,
            },
            Seg {
                a: p(4_000, 0),
                b: p(20_000, 0),
                label: 2,
            },
        ];
        let (noded, _) = node_segments(&segs, |a, b| a.max(b)).unwrap();
        assert_eq!(
            noded,
            vec![
                Seg {
                    a: p(0, 0),
                    b: p(4_000, 0),
                    label: 1
                },
                Seg {
                    a: p(4_000, 0),
                    b: p(10_000, 0),
                    label: 2
                },
                Seg {
                    a: p(10_000, 0),
                    b: p(20_000, 0),
                    label: 2
                },
            ]
        );
    }

    #[test]
    fn a_three_by_three_grid_has_nine_faces() {
        let mut segs = Vec::new();
        for k in 0..4 {
            let at = k * 10_000;
            segs.push(Seg {
                a: p(at, 0),
                b: p(at, 30_000),
                label: k as u32,
            });
            segs.push(Seg {
                a: p(0, at),
                b: p(30_000, at),
                label: 10 + k as u32,
            });
        }
        let (noded, crossings) = node_segments(&segs, |a, b| a.min(b)).unwrap();
        assert_eq!(crossings.len(), 4, "the inner crossings are proper");
        let g = PlanarGraph::build(&noded);
        g.check().unwrap();
        assert_eq!(g.faces.len(), 10);
        for f in &g.faces[1..] {
            assert_eq!(twice_area(&g.cycle_points(f.outer)), 2 * 100_000_000);
            assert!(f.holes.is_empty());
        }
        // A ring inside one cell is a hole of that face.
        let mut more = noded.clone();
        let ring = [
            p(14_000, 14_000),
            p(16_000, 14_000),
            p(16_000, 16_000),
            p(14_000, 16_000),
        ];
        for i in 0..4 {
            more.push(Seg {
                a: ring[i],
                b: ring[(i + 1) % 4],
                label: 99,
            });
        }
        let g = PlanarGraph::build(&more);
        g.check().unwrap();
        assert_eq!(g.faces.len(), 11);
        assert_eq!(g.faces.iter().filter(|f| !f.holes.is_empty()).count(), 2);
    }
}
