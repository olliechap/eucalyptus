//! PHYS-31: a flat-faced shape's contact below `CORE_EXACT_GAP`, and a segment inside a solid
//! or across a sheet (D23 and D30 of `reviews/phys29-plan-review.md`).
//!
//! Above `CORE_EXACT_GAP` the core query is exact (PHYS-29, PHYS-30). Below it the previous
//! rule handed over to parry's whole-capsule query, wrong by up to 90° at an edge or vertex,
//! and with the segment inside a part it could push through the shape. Here, in `f64` in the
//! shape's own axes with the capsule's centre as origin (no large number in any value):
//!
//! - **Outside, below the gap.** Each part whose core is clear of the segment takes the precise
//!   mode's closest point (PHYS-32's GJK on the `f32` inputs in `f64`, `+ − × ÷ sqrt` only):
//!   its unit is the exact difference at an edge or a vertex and the face normal at a face, to
//!   the certificate's chord. A composite takes the nearest part, which is exact for the union.
//! - **A segment inside a solid** (a cuboid, a hull, their round forms, a compound's convex
//!   parts): the separating-axis depth over every part the segment is in at once, along each
//!   part's face normals and the segment's direction crossed with each part's edges. The push
//!   is the axis that clears all of those parts by the least travel; a part the push would move
//!   the segment into joins the set and the axes are taken again. A seam between two parts of
//!   one compound is never an exit.
//! - **A segment across a sheet** (a triangle of a mesh or height field, or a lone triangle):
//!   only the sheet's front (the height field's top; a mesh triangle's wound normal) is an exit.
//!   The segment has crossed the sheet when it pierces one of its triangles (a height field:
//!   or lies under one); then every triangle with part of the segment behind it, within its
//!   own outline, is crossed. The push is the front normal of one that is pierced (or lain under) that clears
//!   the crossed triangles by the least travel. One that is only behind the segment, not pierced, and faces
//!   away from the push is passed over: the underside of a closed mesh, for a foot in its top (PHYS-80). Where
//!   pierced ones face apart and no front clears them all, the nearest front is taken.
//!
//! `None` when a part is not covered (a ball, cylinder or other curved part in a compound,
//! a half-space) or any value is not finite: the caller keeps the previous result.

use rapier3d::math::{Pose, Vector};
use rapier3d::parry::query as pq;
use rapier3d::parry::shape::{Capsule, Shape, Triangle};

use super::composite::{for_each_part, query_box, Part};
use super::{add, cross, d, f, rotate, sub, D3};

/// Rounds of the solid push: each round may add a part the push would move the segment into.
const MAX_ROUNDS: usize = 8;

/// A part the push may move the segment into joins the set when its separation is below this
/// (metres): flush neighbours touch at a separation of rounding size.
const JOIN_TOL: f64 = 1e-9;

pub(crate) mod seam;

fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn scale(a: D3, k: f64) -> D3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn norm(a: D3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: D3) -> Option<D3> {
    let l = norm(a);
    (l > 0.0 && l.is_finite()).then(|| scale(a, 1.0 / l))
}

/// A convex solid part in the query frame: its points, round border, face normals and edge
/// directions. Kept in the thread's scratch between queries, its lists cleared and refilled, so
/// a warm band answer allocates nothing (PHYS-48).
#[derive(Default)]
struct Solid {
    /// The collider and part of a static batch it is of, in a union of several ([`seam`]).
    owner: seam::Owner,
    index: u32,
    pts: Vec<D3>,
    round: f64,
    faces: Vec<D3>,
    edges: Vec<D3>,
}

impl Solid {
    /// max over the part of n·p.
    fn support(&self, n: D3) -> f64 {
        self.pts
            .iter()
            .map(|&p| dot(n, p))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// Every candidate axis for the segment along `dir`, each sign.
    fn axes(&self, dir: D3, out: &mut Vec<D3>) {
        let mut push = |a: D3| {
            out.push(a);
            out.push(scale(a, -1.0));
        };
        self.faces.iter().for_each(|&n| push(n));
        for &e in &self.edges {
            let c = cross(dir, e);
            if norm(c) > 1e-9 * norm(dir) * norm(e)
                && let Some(c) = unit(c)
            {
                push(c);
            }
        }
    }

    /// The largest separation of the segment `s` from the part along any axis: positive when they
    /// are apart (a lower bound on their distance), zero or negative when the segment is inside.
    /// `axes` is scratch.
    fn separation(&self, s: [D3; 2], axes: &mut Vec<D3>) -> f64 {
        axes.clear();
        self.axes(sub(s[1], s[0]), axes);
        axes.iter()
            .map(|&n| dot(n, s[0]).min(dot(n, s[1])) - self.support(n))
            .fold(f64::NEG_INFINITY, f64::max)
    }
}

/// A triangle of a sheet in the query frame, its front normal, and whether a segment wholly
/// behind it counts as crossed (a height field's).
struct Sheet {
    index: u32,
    v: [D3; 3],
    n: D3,
    under_counts: bool,
}

impl Sheet {
    /// How far the part of the segment `s` that projects onto the triangle lies behind it, and
    /// whether the segment pierces the triangle there; `None` when no such part is behind it.
    fn depth(&self, s: [D3; 2]) -> Option<(f64, bool)> {
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        let ds = sub(s[1], s[0]);
        for k in 0..3 {
            let (p, q) = (self.v[k], self.v[(k + 1) % 3]);
            // The inward in-plane normal of edge p→q (the triangle is wound about `n`).
            let m = cross(self.n, sub(q, p));
            let (a, b) = (dot(m, sub(s[0], p)), dot(m, ds));
            if b == 0.0 {
                if a < 0.0 {
                    return None;
                }
            } else {
                let t = -a / b;
                if b > 0.0 {
                    t0 = t0.max(t);
                } else {
                    t1 = t1.min(t);
                }
            }
            if t0 > t1 {
                return None;
            }
        }
        let at = |t: f64| dot(self.n, sub(add(s[0], scale(ds, t)), self.v[0]));
        let (d0, d1) = (at(t0), at(t1));
        let deepest = (-d0).max(-d1);
        if deepest.is_nan() || deepest <= 0.0 {
            return None;
        }
        Some((deepest, d0.max(d1) >= 0.0))
    }
}

/// The query frame: the capsule's centre in the shape's axes, `lc`, as origin.
struct Frame {
    lc: D3,
    seg: [D3; 2],
}

impl Frame {
    fn new(at: &Pose, capsule: &Capsule, pose2: &Pose) -> Self {
        let rel = sub(d(at.translation), d(pose2.translation));
        let lc = rotate(pose2.rotation, rel, true);
        let local = |p: Vector| rotate(pose2.rotation, rotate(at.rotation, d(p), false), true);
        Self {
            lc,
            seg: [local(capsule.segment.a), local(capsule.segment.b)],
        }
    }

    /// A point of the shape (its own axes) in the query frame.
    fn point(&self, p: D3) -> D3 {
        sub(p, self.lc)
    }
}

/// A convex part's solid in the query frame, written over `out`; `None` when it is not a cuboid
/// or hull (or their round forms). `child` is a compound part's pose in the compound.
fn solid_of(
    frame: &Frame,
    index: u32,
    shape: &dyn Shape,
    child: Option<&Pose>,
    round: f64,
    out: &mut Solid,
) -> Option<()> {
    if let Some(s) = shape.as_round_cuboid() {
        return solid_of(
            frame,
            index,
            &s.inner_shape,
            child,
            round + f64::from(s.border_radius),
            out,
        );
    }
    if let Some(s) = shape.as_round_convex_polyhedron() {
        return solid_of(
            frame,
            index,
            &s.inner_shape,
            child,
            round + f64::from(s.border_radius),
            out,
        );
    }
    out.index = index;
    out.round = round;
    out.pts.clear();
    out.faces.clear();
    out.edges.clear();
    let place = |p: D3| match child {
        Some(pose) => frame.point(add(rotate(pose.rotation, p, false), d(pose.translation))),
        None => frame.point(p),
    };
    let turn = |n: D3| match child {
        Some(pose) => rotate(pose.rotation, n, false),
        None => n,
    };
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    if let Some(b) = shape.as_cuboid() {
        let h = d(b.half_extents);
        out.pts.extend(
            (0..8).map(|i| place([0, 1, 2].map(|j| if i >> j & 1 == 1 { h[j] } else { -h[j] }))),
        );
        out.faces.extend(axes.iter().map(|&a| turn(a)));
        out.edges.extend(axes.iter().map(|&a| turn(a)));
        return Some(());
    }
    if let Some(h) = shape.as_convex_polyhedron() {
        let own = |i: u32| d(h.points()[i as usize]);
        let adj = h.vertices_adj_to_face();
        for face in h.faces() {
            let first = face.first_vertex_or_edge as usize;
            let n = face.num_vertices_or_edges as usize;
            if n < 3 || first + n > adj.len() {
                return None;
            }
            let p0 = own(adj[first]);
            // Newell's normal over the face's loop: exact for a planar polygon, and a fair mean
            // for one a hull builder left a little off plane.
            let mut sum = [0.0; 3];
            for k in 0..n {
                let a = sub(own(adj[first + k]), p0);
                let b = sub(own(adj[first + (k + 1) % n]), p0);
                sum = add(sum, cross(a, b));
            }
            out.faces.push(turn(unit(sum)?));
        }
        out.edges.extend(h.edges().iter().filter_map(|e| {
            let [a, b] = e.vertices;
            unit(sub(own(b), own(a))).map(turn)
        }));
        out.pts.extend(h.points().iter().map(|&p| place(d(p))));
        return Some(());
    }
    None
}

fn sheet_of(frame: &Frame, index: u32, t: &Triangle, height_field: bool) -> Option<Sheet> {
    let v = [d(t.a), d(t.b), d(t.c)].map(|p| frame.point(p));
    let mut n = unit(cross(sub(v[1], v[0]), sub(v[2], v[0])))?;
    let mut v = v;
    if height_field && n[1] < 0.0 {
        // A height field's front is its top, whatever parry's winding.
        n = scale(n, -1.0);
        v.swap(1, 2);
    }
    Some(Sheet {
        index,
        v,
        n,
        under_counts: height_field,
    })
}

/// What [`parts_of`] found near the segment: solids or sheets, in the scratch's lists.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Parts {
    Solids,
    Sheets,
}

/// The band's lists, kept on the thread between queries so a warm answer allocates nothing
/// (PHYS-48). `solids[..live]` are this query's; the rest keep their capacity for the next.
#[derive(Default)]
struct Scratch {
    solids: Vec<Solid>,
    live: usize,
    sheets: Vec<Sheet>,
    axes: Vec<D3>,
    probe: Vec<D3>,
    inside: Vec<usize>,
    joined: Vec<usize>,
    /// A sheet's index in `sheets`, how deep the segment is behind it, and whether it pierces it.
    behind: Vec<(usize, f64, bool)>,
    seams: seam::Seams,
}

impl Scratch {
    fn clear(&mut self) {
        self.live = 0;
        self.sheets.clear();
    }

    /// The next solid to fill: a kept one, its lists cleared by [`solid_of`].
    fn next_solid(&mut self) -> &mut Solid {
        if self.live == self.solids.len() {
            self.solids.push(Solid::default());
        }
        self.live += 1;
        &mut self.solids[self.live - 1]
    }
}

thread_local! {
    static SCRATCH: std::cell::Cell<Scratch> = std::cell::Cell::new(Scratch::default());
}

/// Adds the parts of `shape2` near the segment to `scratch`, or gives `None` when one is not covered.
fn parts_of(
    frame: &Frame,
    capsule: &Capsule,
    shape2: &dyn Shape,
    prediction: f32,
    scratch: &mut Scratch,
) -> Option<Parts> {
    if let Some(t) = shape2.as_triangle() {
        scratch.sheets.push(sheet_of(frame, 0, t, false)?);
        return Some(Parts::Sheets);
    }
    let is_field = shape2.as_heightfield().is_some();
    if shape2.as_trimesh().is_some() || is_field || shape2.as_compound().is_some() {
        let (la, lb) = (add(frame.seg[0], frame.lc), add(frame.seg[1], frame.lc));
        let query = query_box(la, lb, f64::from(capsule.radius + prediction));
        let mut covered = true;
        for_each_part(shape2, &query, &mut |i, part| match part {
            Part::Triangle(t) => match sheet_of(frame, i, &t, is_field) {
                Some(s) => scratch.sheets.push(s),
                None => covered = false,
            },
            Part::Shape { pose, shape } => {
                let out = scratch.next_solid();
                if solid_of(frame, i, shape, Some(pose), 0.0, out).is_none() {
                    covered = false;
                }
            }
        });
        if !covered {
            return None;
        }
        return Some(if shape2.as_compound().is_some() {
            Parts::Solids
        } else {
            Parts::Sheets
        });
    }
    let out = scratch.next_solid();
    solid_of(frame, 0, shape2, None, 0.0, out)?;
    Some(Parts::Solids)
}

/// The contact for a push of the core along `n` (query frame, unit) by `t`, from part `index`
/// whose round border is `round`: `normal2` along the push, `dist` = −t − r − border.
fn pushed(
    at: &Pose,
    pose2: &Pose,
    frame: &Frame,
    r: f64,
    (n, t): (D3, f64),
    round: f64,
    index: u32,
) -> Option<pq::Contact> {
    let (sa, sb) = (frame.seg[0], frame.seg[1]);
    let (da, db) = (dot(n, sa), dot(n, sb));
    // The deepest point of the core along the push; its middle when the core lies across it.
    let deep = if (da - db).abs() <= 1e-12 * (1.0 + norm(sub(sb, sa))) {
        scale(add(sa, sb), 0.5)
    } else if da < db {
        sa
    } else {
        sb
    };
    let normal = rotate(pose2.rotation, n, false);
    let c = d(at.translation);
    let world = |x: D3| add(c, rotate(pose2.rotation, x, false));
    let point2 = world(add(deep, scale(n, t + round)));
    let point1 = world(sub(deep, scale(n, r)));
    let dist = -t - r - round;
    let normal2 = f(normal);
    if !(dist.is_finite() && normal2.is_finite()) {
        return None;
    }
    Some(pq::Contact {
        point1: f(point1),
        point2: f(point2),
        normal1: -normal2,
        normal2,
        dist: dist as f32,
        subshape1: 0,
        subshape2: index,
    })
}

/// The segment moved by `t` along `n`.
fn moved(seg: [D3; 2], n: D3, t: f64) -> [D3; 2] {
    seg.map(|p| add(p, scale(n, t)))
}

/// How far along `n` the segment is to go to clear all of `inside`, below zero if it is clear, and which needs the most.
fn travel(solids: &[Solid], inside: &[usize], seg: [D3; 2], n: D3) -> (D3, f64, usize) {
    let low = dot(n, seg[0]).min(dot(n, seg[1]));
    let (mut need, mut deepest) = (f64::NEG_INFINITY, inside[0]);
    for &i in inside {
        let t = solids[i].support(n) - low;
        if t > need {
            (need, deepest) = (t, i);
        }
    }
    (n, need, deepest)
}

/// The axis that clears all of `inside` with the least travel, that travel, and the one that needs
/// the most of it. `axes` is scratch.
fn least_push(
    solids: &[Solid],
    inside: &[usize],
    seg: [D3; 2],
    axes: &mut Vec<D3>,
) -> Option<(D3, f64, usize)> {
    let dir = sub(seg[1], seg[0]);
    axes.clear();
    for &i in inside {
        solids[i].axes(dir, axes);
    }
    let mut choice: Option<(D3, f64, usize)> = None;
    for &n in axes.iter() {
        let push = travel(solids, inside, seg, n);
        if push.1.is_finite() && choice.is_none_or(|(_, b, _)| push.1 < b) {
            choice = Some((n, push.1.max(0.0), push.2));
        }
    }
    choice
}

/// The union push out of `inside` (and any part it would move the segment into): the axis
/// that clears them all with the least travel. `inside` grows as parts join; `axes`, `probe`
/// and `joined` are scratch.
fn solid_push(
    solids: &[Solid],
    inside: &mut Vec<usize>,
    seg: [D3; 2],
    (axes, probe, joined): (&mut Vec<D3>, &mut Vec<D3>, &mut Vec<usize>),
) -> Option<(D3, f64, usize)> {
    let mut best = None;
    for _ in 0..MAX_ROUNDS {
        let (n, t, deepest) = least_push(solids, inside, seg, axes)?;
        best = Some((n, t, deepest));
        let moved = moved(seg, n, t);
        joined.clear();
        for (i, solid) in solids.iter().enumerate() {
            if !inside.contains(&i) && solid.separation(moved, probe) < -JOIN_TOL {
                joined.push(i);
            }
        }
        if joined.is_empty() {
            return best;
        }
        inside.extend_from_slice(joined);
    }
    best
}

/// The union push out of the crossed sheets: the front normal of one that is pierced (or, for a height field, that the
/// segment is under) that clears every crossed triangle with the least travel. What the segment is behind and has not gone
/// through is passed over where it faces away from the push: the underside of a closed mesh, for a segment in its top
/// (PHYS-80). `crossed` is each crossed sheet's index in `sheets`, its depth and whether it is pierced.
fn sheet_push(sheets: &[Sheet], crossed: &[(usize, f64, bool)]) -> Option<(D3, f64, u32)> {
    let is_out = |&&(s, _, is_pierced): &&(usize, f64, bool)| is_pierced || sheets[s].under_counts;
    let least = |clears_all: bool| {
        let mut choice: Option<(D3, f64, u32)> = None;
        for &(axis, _, _) in crossed.iter().filter(is_out) {
            let axis = &sheets[axis];
            let n = axis.n;
            let mut need = 0.0f64;
            let mut deepest = axis.index;
            let mut ok = true;
            for c @ &(s, depth, _) in crossed {
                let s = &sheets[s];
                let along = dot(s.n, n);
                if along <= 1e-6 {
                    ok &= !(clears_all && is_out(&c));
                    continue;
                }
                let t = depth / along;
                if t > need {
                    (need, deepest) = (t, s.index);
                }
            }
            if ok && choice.is_none_or(|(_, b, _)| need < b) {
                choice = Some((n, need, deepest));
            }
        }
        choice
    };
    // Two that are pierced and face apart, as the sides of a thin closed mesh do: out by the nearer of them.
    least(true).or_else(|| least(false))
}

/// PHYS-31's contact of the capsule at `at` with `shape2` at `pose2`, for a core within
/// `CORE_EXACT_GAP` of a flat-faced shape or inside it: `Some(None)` beyond `prediction`,
/// `None` when a part is not covered (the caller keeps its own result). Its lists come from the
/// thread's scratch, so once warm it allocates nothing (PHYS-48).
pub(crate) fn band_contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape2: &dyn Shape,
    prediction: f32,
) -> Option<Option<pq::Contact>> {
    let mut scratch = SCRATCH.with(std::cell::Cell::take);
    let answer = band_contact_in(at, capsule, pose2, shape2, prediction, &mut scratch);
    SCRATCH.with(|c| c.set(scratch));
    answer
}

fn band_contact_in(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape2: &dyn Shape,
    prediction: f32,
    scratch: &mut Scratch,
) -> Option<Option<pq::Contact>> {
    let frame = Frame::new(at, capsule, pose2);
    let r = f64::from(capsule.radius);
    scratch.clear();
    let parts = parts_of(&frame, capsule, shape2, prediction, scratch)?;
    let composite = shape2.as_trimesh().is_some()
        || shape2.as_heightfield().is_some()
        || shape2.as_compound().is_some();
    let clear = |index: u32| -> Option<(f64, pq::Contact)> {
        let part = composite.then_some(index);
        let c = super::precise::contact(at, capsule, pose2, shape2, part)?;
        let normal2 = f(c.normal);
        let point2 = f(add(d(at.translation), c.witness_rel));
        let point1 = point2 + normal2 * c.dist;
        Some((
            c.dist64,
            pq::Contact {
                point1,
                point2,
                normal1: -normal2,
                normal2,
                dist: c.dist,
                subshape1: 0,
                subshape2: index,
            },
        ))
    };
    // Ordered by the `f64` gap, the first part on a tie.
    let nearest = |found: &mut Option<(f64, pq::Contact)>, c: (f64, pq::Contact)| {
        if found.is_none_or(|b| c.0 < b.0) {
            *found = Some(c);
        }
    };
    let mut found: Option<(f64, pq::Contact)> = None;
    let Scratch {
        solids,
        live,
        sheets,
        axes,
        probe,
        inside,
        joined,
        behind,
        ..
    } = scratch;
    match parts {
        Parts::Solids => {
            let solids = &solids[..*live];
            inside.clear();
            for (i, s) in solids.iter().enumerate() {
                if s.separation(frame.seg, probe) <= 0.0 {
                    inside.push(i);
                }
            }
            if !inside.is_empty() {
                let (n, t, i) = solid_push(solids, inside, frame.seg, (axes, probe, joined))?;
                let s = &solids[i];
                return Some(pushed(at, pose2, &frame, r, (n, t), s.round, s.index));
            }
            for s in solids {
                nearest(&mut found, clear(s.index)?);
            }
        }
        Parts::Sheets => {
            // The segment has crossed the sheet when it pierces one of its triangles (or, for a
            // height field, lies under one); then every triangle it lies behind is crossed, so
            // the push clears the whole sheet, not only the pierced triangle.
            behind.clear();
            for (k, s) in sheets.iter().enumerate() {
                if let Some((depth, pierced)) = s.depth(frame.seg) {
                    behind.push((k, depth, pierced));
                }
            }
            let crossed = behind
                .iter()
                .any(|&(k, _, pierced)| pierced || sheets[k].under_counts);
            if crossed {
                let (n, t, i) = sheet_push(sheets, behind)?;
                return Some(pushed(at, pose2, &frame, r, (n, t), 0.0, i));
            }
            for s in sheets.iter() {
                nearest(&mut found, clear(s.index)?);
            }
        }
    }
    Some(found.map(|(_, c)| c).filter(|c| c.dist <= prediction))
}
