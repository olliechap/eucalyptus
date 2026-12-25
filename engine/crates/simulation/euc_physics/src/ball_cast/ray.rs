//! PHYS-55: a ray cast exactly into the shapes `ball_cast` solves, in closed form in `f64` in the
//! collider's own frame.
//!
//! parry casts a ray into a hull or a round shape by GJK and into the rest in `f32` in the shape's
//! frame, so what it answers on a shape that reaches far from the ray is off by the shape's size.
//!
//! A ray is not a ball of radius 0: two triangles that share an edge would leave a gap of rounding
//! between them. So a triangle is crossed by the signs of its three edges seen from the ray's
//! start. An edge's sign is computed to the same bits, negated, from the triangle on its other side,
//! and a sign within rounding of 0 counts for both, so a ray at a mesh's edge or vertex hits a
//! triangle there. A box and a hull are clipped by their
//! planes, which have no seams.
//!
//! A start inside a solid is a hit at 0 with a zero normal, as `SceneQuery::raycast` gives; a mesh
//! and a height field are hollow and hit from either side.

use super::*;

/// Where a ray meets a shape, in a shape's frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RayTouch {
    pub t: f64,
    /// Out of the shape, against the ray; zero for a start inside a solid.
    pub n: D3,
    /// The triangle of a mesh or height field, or the part of a compound.
    pub sub: u32,
    /// The face hit, numbered as parry numbers it for `RayHit::feature`.
    pub feature: u32,
}

impl RayTouch {
    fn inside() -> Self {
        Self {
            t: 0.0,
            n: [0.0; 3],
            sub: 0,
            feature: 0,
        }
    }

    /// A ball's touch on a shape grown by its border or radius, as the ray's.
    fn round(t: Touch) -> Self {
        if t.pen {
            return Self::inside();
        }
        Self {
            t: t.t,
            n: t.n,
            sub: 0,
            feature: 0,
        }
    }
}

/// What the exact ray found against one collider.
pub(crate) enum RayCast {
    Hit(RayTouch),
    Miss,
    /// A shape this module does not solve: the caller asks parry.
    Unsupported,
}

fn found(t: Option<RayTouch>) -> RayCast {
    t.map_or(RayCast::Miss, RayCast::Hit)
}

fn keep(best: &mut Option<RayTouch>, t: RayTouch) {
    if best.is_none_or(|b| t.t < b.t || (t.t == b.t && t.sub < b.sub)) {
        *best = Some(t);
    }
}

/// The ray from `start` along the unit `dir` (query frame, `f32`) up to `len` against `shape` at
/// `pose`. The touch's normal is in the query frame.
pub(crate) fn cast_ray(
    start: Vector,
    dir: Vector,
    len: f32,
    pose: &Pose,
    shape: &dyn Shape,
) -> RayCast {
    if let Some(field) = shape.as_heightfield() {
        return found(cast_field_ray(start, dir, len, pose, field));
    }
    let Some(v) = unit(d(dir)) else {
        return RayCast::Miss;
    };
    let world = Ray {
        o: d(start),
        v,
        len: f64::from(len),
        r: 0.0,
    };
    match local(&world.in_frame(pose), shape) {
        RayCast::Hit(t) => RayCast::Hit(RayTouch {
            n: rotate(pose.rotation, t.n, false),
            ..t
        }),
        other => other,
    }
}

/// [`cast_ray`] against a height field, which every ray that meets one takes (PHYS-58).
///
/// A ray that starts on the field's top and leaves it, as one bounced off it does, is not stopped
/// there: rounding may have put the start just under the surface, and then the triangle it starts
/// on is passed over ([`height_field_ray`]).
pub(crate) fn cast_field_ray(
    start: Vector,
    dir: Vector,
    len: f32,
    pose: &Pose,
    field: &HeightField,
) -> Option<RayTouch> {
    let world = Ray {
        o: d(start),
        v: unit(d(dir))?,
        len: f64::from(len),
        r: 0.0,
    };
    // Some eight times what is lost in bringing the start into the field's frame: 2 mm at 2 km.
    let far = start.abs().max(pose.translation.abs()).max_element();
    let on_it = 1e-6 * (f64::from(far) + 1.0);
    let hit = height_field_ray(&world.in_frame(pose), field, on_it, lip(field, pose))?;
    Some(RayTouch {
        n: rotate(pose.rotation, hit.n, false),
        ..hit
    })
}

/// How far past its outer edge a height field at `pose` is met, in metres (PHYS-59).
///
/// Two tiles side by side are colliders of their own, and each has the border they share where `f32` puts
/// it: the tile's place is rounded, and so are its corners. That leaves up to a few parts in ten million of
/// the largest coordinate between them, which a ray would slip through.
fn lip(field: &HeightField, pose: &Pose) -> f64 {
    let far = pose.translation.abs().max_element() + 0.5 * field.scale().abs().max_element();
    4e-7 * f64::from(far)
}

/// The box a query finds a collider by: the shape's, and round a height field [`lip`] and 1 mm more. The query
/// tree tests boxes in `f32`, whose error grows with the ray's length, and a level field's box has no height
/// to make up for it: with `lip` alone, rays from 1 km away slipped past tiles of 16 m.
pub(crate) fn entry_box(shape: &dyn Shape, pose: &Pose) -> Aabb {
    let own = shape.compute_aabb(pose);
    match shape.as_heightfield() {
        Some(field) => own.loosened(lip(field, pose) as f32 + 1e-3),
        None => own,
    }
}

fn local(ray: &Ray, shape: &dyn Shape) -> RayCast {
    let grown = |by: f32| Ray {
        r: f64::from(by),
        ..*ray
    };
    match shape.as_typed_shape() {
        TypedShape::Cuboid(c) => found(cuboid_ray(ray, d(c.half_extents))),
        TypedShape::RoundCuboid(c) => found(
            cuboid(&grown(c.border_radius), d(c.inner_shape.half_extents), 0).map(RayTouch::round),
        ),
        TypedShape::ConvexPolyhedron(p) => found(hull_ray(ray, p)),
        TypedShape::RoundConvexPolyhedron(p) => {
            found(hull(&grown(p.border_radius), &p.inner_shape, 0).map(RayTouch::round))
        }
        TypedShape::Ball(b) => {
            found(point(ray, [0.0; 3], f64::from(b.radius), 0).map(RayTouch::round))
        }
        TypedShape::Capsule(c) => found(
            segment(ray, d(c.segment.a), d(c.segment.b), f64::from(c.radius), 0)
                .map(RayTouch::round),
        ),
        TypedShape::Triangle(t) => found(triangle_ray(ray, t, 0)),
        TypedShape::TriMesh(m) => {
            let mut best: Option<RayTouch> = None;
            pieces(ray, &m.local_aabb(), &mut |aabb| {
                for i in m.bvh().intersect_aabb(aabb) {
                    if let Some(t) = triangle_ray(ray, &m.triangle(i), i) {
                        keep(&mut best, t);
                    }
                }
                best.map(|t| t.t)
            });
            found(best)
        }
        TypedShape::HeightField(h) => found(height_field_ray(ray, h, -1.0, 0.0)),
        TypedShape::Compound(c) => {
            let swept = swept_aabb(ray, 0.0, ray.len);
            let mut best = None;
            for (i, ((pose, part), bounds)) in c.shapes().iter().zip(c.aabbs()).enumerate() {
                if !bounds.intersects(&swept) {
                    continue;
                }
                match local(&ray.in_frame(pose), &**part) {
                    RayCast::Hit(t) => keep(
                        &mut best,
                        RayTouch {
                            n: rotate(pose.rotation, t.n, false),
                            sub: i as u32,
                            ..t
                        },
                    ),
                    RayCast::Miss => {}
                    RayCast::Unsupported => return RayCast::Unsupported,
                }
            }
            found(best)
        }
        _ => RayCast::Unsupported,
    }
}

/// The ray against a box of half-extents `h` about the origin.
fn cuboid_ray(ray: &Ray, h: D3) -> Option<RayTouch> {
    if (0..3).all(|k| ray.o[k].abs() <= h[k]) {
        return Some(RayTouch::inside());
    }
    let (mut t0, mut t1, mut axis) = (0.0f64, ray.len, None);
    for (k, half) in h.into_iter().enumerate() {
        let (o, v) = (ray.o[k], ray.v[k]);
        if v == 0.0 {
            if o.abs() > half {
                return None;
            }
            continue;
        }
        // In through the side that faces the ray.
        let side = if v > 0.0 { -half } else { half };
        let enter = (side - o) / v;
        if enter > t0 {
            t0 = enter;
            axis = Some(k);
        }
        t1 = t1.min((-side - o) / v);
        if t0 > t1 {
            return None;
        }
    }
    let k = axis?;
    let plus = ray.v[k] < 0.0;
    let mut n = [0.0; 3];
    n[k] = if plus { 1.0 } else { -1.0 };
    Some(RayTouch {
        t: t0,
        n,
        sub: 0,
        feature: k as u32 + if plus { 3 } else { 0 },
    })
}

/// The ray against a convex polyhedron: clipped by its faces' planes.
fn hull_ray(ray: &Ray, poly: &ConvexPolyhedron) -> Option<RayTouch> {
    let (pts, adj) = (poly.points(), poly.vertices_adj_to_face());
    let (mut t0, mut t1, mut normal) = (f64::NEG_INFINITY, ray.len, None);
    for f in poly.faces() {
        let Some(n) = unit(d(f.normal)) else {
            continue;
        };
        let on = d(pts[adj[f.first_vertex_or_edge as usize] as usize]);
        let height = dot(n, sub(ray.o, on));
        let speed = dot(n, ray.v);
        if speed == 0.0 {
            if height > 0.0 {
                return None;
            }
            continue;
        }
        let t = -height / speed;
        if speed > 0.0 {
            t1 = t1.min(t);
        } else if t > t0 {
            t0 = t;
            normal = Some(n);
        }
        if t0 > t1 || t1 < 0.0 {
            return None;
        }
    }
    if t0 < 0.0 {
        return Some(RayTouch::inside());
    }
    Some(RayTouch {
        t: t0,
        n: normal?,
        sub: 0,
        feature: 0,
    })
}

/// The ray against a height field: the cells it passes over, nearest first (PHYS-58).
///
/// The cells are walked along the axis the ray crosses more of them on, `along`; within one step
/// of that axis it passes over a cell or two on the other, `across`. Both are taken wider than the
/// ray by more than the `f32` corners are off, so a ray on a line between cells is asked of the
/// cells on both sides. A cell the ray passes above or below costs four heights and no more.
///
/// The triangles are `triangles_at`'s, whose neighbours share their corners to the bit, which is
/// what [`triangle_ray`] closes seams by. `map_elements_in_local_aabb` works a cell's far side out
/// from its near one, and so leaves a gap of `f32` rounding before the next cell.
///
/// A triangle met from below by a ray that starts on the field, no more than `on_it` under that
/// triangle's plane, is passed over; none is with a negative `on_it`.
///
/// The triangles along the field's outer edge go on past it, each in its own plane, for `lip` metres. The
/// edges of holes do not.
fn height_field_ray(ray: &Ray, h: &HeightField, on_it: f64, lip: f64) -> Option<RayTouch> {
    let (start, end) = near(&Ray { r: lip, ..*ray }, h.root_aabb())?;
    let best = walk::<false>(ray, h, (start, end), on_it, 0.0);
    // The field is a rectangle from above, so a ray that is over it, clear of its edge, both where it starts
    // and where it stops is so all along, and meets nothing past that edge.
    let half = [h.scale().x, h.scale().z].map(|extent| 0.5 * f64::from(extent) - 1e-3 - lip);
    let is_clear = |t: f64| {
        (ray.o[0] + ray.v[0] * t).abs() < half[0] && (ray.o[2] + ray.v[2] * t).abs() < half[1]
    };
    let end = best.map_or(end, |b| b.t);
    if lip == 0.0 || (is_clear(start) && is_clear(end)) {
        best
    } else {
        walk_the_edge(ray, h, (start, end), half, on_it, lip, best)
    }
}

/// What the ray meets past the field's outer edge, if that is before `best`. `half` is how far from the
/// field's middle, on x and z, the ray is clear of that edge.
#[inline(never)]
fn walk_the_edge(
    ray: &Ray,
    h: &HeightField,
    (start, end): (f64, f64),
    half: [f64; 2],
    on_it: f64,
    lip: f64,
    mut best: Option<RayTouch>,
) -> Option<RayTouch> {
    // The one stretch of the way that is clear of the edge.
    let (mut from, mut to) = (start, end);
    for (k, half) in [(0, half[0]), (2, half[1])] {
        if ray.v[k] != 0.0 {
            let (x, y) = ((-half - ray.o[k]) / ray.v[k], (half - ray.o[k]) / ray.v[k]);
            from = from.max(x.min(y));
            to = to.min(x.max(y));
        } else if ray.o[k].abs() >= half {
            to = f64::NEG_INFINITY;
        }
    }
    let ways = if from < to {
        [(start, from), (to, end)]
    } else {
        [(start, end), (end, end)]
    };
    for (from, to) in ways {
        if from < to
            && let Some(t) = walk::<true>(ray, h, (from, to), on_it, lip)
        {
            keep(&mut best, t);
        }
    }
    best
}

/// The nearest triangle the ray meets between two travels. Only `PAST` meets the field past its outer edge:
/// asking every ray's every cell whether it is on that edge costs a tenth more.
#[inline(always)]
fn walk<const PAST: bool>(
    ray: &Ray,
    h: &HeightField,
    (start, end): (f64, f64),
    on_it: f64,
    lip: f64,
) -> Option<RayTouch> {
    let (heights, scale) = (h.heights(), h.scale());
    let cells = [h.ncols(), h.nrows()];
    // The ray in cells on x and z: where it starts and how fast it goes; and the slack.
    let axis = |k: usize, extent: f32| {
        let (extent, n) = (f64::from(extent), cells[k] as f64);
        let per = n / extent;
        let (o, v) = (ray.o[2 * k] * per + 0.5 * n, ray.v[2 * k] * per);
        (o, v, (1e-3 + 1e-6 * extent + lip) * per)
    };
    let axes = [axis(0, scale.x), axis(1, scale.z)];
    let along = usize::from(axes[1].1.abs() > axes[0].1.abs());
    let across = 1 - along;
    // The cells between two travels on one axis, the slack included.
    let span = |k: usize, from: f64, to: f64| {
        let (o, v, slack) = axes[k];
        let (p, q) = (o + v * from, o + v * to);
        let last = cells[k] as f64 - 1.0;
        let (lo, hi) = ((p.min(q) - slack).floor(), (p.max(q) + slack).floor());
        (lo <= last && hi >= 0.0).then(|| (lo.max(0.0) as usize, hi.min(last) as usize))
    };
    let (first, last) = span(along, start, end)?;
    let (o, v, slack) = axes[along];
    let mut best: Option<RayTouch> = None;

    for step in 0..=last - first {
        let c = if v < 0.0 { last - step } else { first + step };
        let (mut from, mut to) = (start, end);
        if v != 0.0 {
            let (x, y) = ((c as f64 - slack - o) / v, (c as f64 + 1.0 + slack - o) / v);
            from = from.max(x.min(y));
            to = to.min(x.max(y));
        }
        if best.is_some_and(|b| b.t < from) {
            break;
        }
        let Some((lo, hi)) = (from <= to).then(|| span(across, from, to)).flatten() else {
            continue;
        };
        let (y0, y1) = (ray.o[1] + ray.v[1] * from, ray.o[1] + ray.v[1] * to);
        let (low, high) = (y0.min(y1) - 1e-3, y0.max(y1) + 1e-3);
        for other in lo..=hi {
            let (i, j) = if along == 0 { (other, c) } else { (c, other) };
            let corners = [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)]
                .map(|at| f64::from(heights[at] * scale.y));
            if PAST && (i == 0 || j == 0 || i + 1 == cells[1] || j + 1 == cells[0]) {
                for t in outer_cell(ray, h, (i, j), lip, on_it).into_iter().flatten() {
                    keep(&mut best, t);
                }
                continue;
            }
            if corners.iter().all(|y| *y < low) || corners.iter().all(|y| *y > high) {
                continue;
            }
            // Numbered as parry numbers them.
            let id = (j * cells[1] + i) as u32;
            let (left, right) = h.triangles_at(i, j);
            let right_id = id + (cells[0] * cells[1]) as u32;
            for (tri, id) in [(left, id), (right, right_id)] {
                let Some(t) = tri.and_then(|tri| triangle_ray(ray, &tri, id)) else {
                    continue;
                };
                if !leaves(ray, h, &t, on_it) {
                    keep(&mut best, t);
                }
            }
        }
    }
    best
}

/// Whether the ray met a triangle from below because it starts on the field and leaves it.
#[inline(always)]
fn leaves(ray: &Ray, h: &HeightField, t: &RayTouch, on_it: f64) -> bool {
    t.feature != 0 && -dot(t.n, ray.v) * t.t <= on_it && on_field(h, ray.o, on_it)
}

/// The ray against a cell on the field's outer edge, past which its triangles go on for `lip` metres. Out of
/// line, so that the cells inside cost no more for it.
#[cold]
#[inline(never)]
fn outer_cell(
    ray: &Ray,
    h: &HeightField,
    (i, j): (usize, usize),
    lip: f64,
    on_it: f64,
) -> [Option<RayTouch>; 2] {
    let sides = Sides::new(h, lip);
    let (left, right) = h.triangles_at(i, j);
    let id = (j * h.nrows() + i) as u32;
    let right_id = id + (h.ncols() * h.nrows()) as u32;
    [(left, id), (right, right_id)].map(|(tri, id)| {
        let tri = tri?;
        triangle_ray_past(ray, &tri, id, sides.past(&tri))
            .filter(|t| sides.reach(ray.at(t.t)) && !leaves(ray, h, t, on_it))
    })
}

/// A height field's outer edge, and how far past it a ray still meets the field.
struct Sides {
    /// The least and the greatest `x`, then `z`, of its corners.
    at: [[f32; 2]; 2],
    lip: f64,
    /// `lip` as a share of a cell's width, then its depth.
    share: [f64; 2],
}

impl Sides {
    fn new(h: &HeightField, lip: f64) -> Self {
        let (scale, cells) = (h.scale(), [h.ncols(), h.nrows()]);
        let share = |extent: f32, n: usize| lip * n as f64 / f64::from(extent);
        Self {
            at: [[h.x_at(0), h.x_at(cells[0])], [h.z_at(0), h.z_at(cells[1])]],
            lip,
            share: [share(scale.x, cells[0]), share(scale.z, cells[1])],
        }
    }

    /// Whether a place is over the field or no more than `lip` past its sides. A long thin cell's triangle
    /// goes on further than that at the field's corner.
    fn reach(&self, p: D3) -> bool {
        // As much more as the edges of a triangle allow for rounding.
        let most = self.lip + 1e-6;
        let is_near = |k: usize| {
            let [low, high] = self.at[k].map(f64::from);
            (low - most..=high + most).contains(&p[2 * k])
        };
        is_near(0) && is_near(1)
    }

    /// For each edge of a triangle, `ab`, `bc` and `ca`, how far past it the triangle goes on, as a share
    /// of the way from the edge to the corner across: nothing for an edge inside the field.
    fn past(&self, t: &Triangle) -> [f64; 3] {
        [(t.a, t.b), (t.b, t.c), (t.c, t.a)].map(|(p, q)| {
            let is_on = |k: usize, p: f32, q: f32| p == q && self.at[k].contains(&p);
            if is_on(0, p.x, q.x) {
                self.share[0]
            } else if is_on(1, p.z, q.z) {
                self.share[1]
            } else {
                0.0
            }
        })
    }
}

/// Whether `p` lies within `reach` of the plane of a triangle in a cell it is over, `reach` past
/// the cell's sides included. Out of line, and asked anew each time, since anything it leaves in
/// the walk's loop makes every ray cost three times as much.
#[cold]
#[inline(never)]
fn on_field(h: &HeightField, p: D3, reach: f64) -> bool {
    let (scale, cells) = (h.scale(), [h.ncols(), h.nrows()]);
    let span = |k: usize, extent: f32| {
        let (n, extent) = (cells[k] as f64, f64::from(extent));
        let at = |x: f64| (x / extent + 0.5) * n;
        let slack = reach + 1e-6 * extent;
        let (lo, hi) = (at(p[2 * k] - slack).floor(), at(p[2 * k] + slack).floor());
        (lo <= n - 1.0 && hi >= 0.0).then(|| lo.max(0.0) as usize..=hi.min(n - 1.0) as usize)
    };
    let (Some(columns), Some(rows)) = (span(0, scale.x), span(1, scale.z)) else {
        return false;
    };
    rows.into_iter().any(|i| {
        columns.clone().any(|j| {
            let (left, right) = h.triangles_at(i, j);
            [left, right].into_iter().flatten().any(|t| {
                let a = d(t.a);
                unit(cross(sub(d(t.b), a), sub(d(t.c), a)))
                    .is_some_and(|n| dot(n, sub(p, a)).abs() <= reach)
            })
        })
    })
}

/// The ray against a two-sided triangle, edges included.
#[inline]
fn triangle_ray(ray: &Ray, tri: &Triangle, part: u32) -> Option<RayTouch> {
    crossed::<false>(ray, tri, part, [0.0; 3])
}

/// [`triangle_ray`] against a triangle that goes on in its plane past its edges `ab`, `bc` and `ca`, by
/// these shares of the way from each to the corner across.
fn triangle_ray_past(ray: &Ray, tri: &Triangle, part: u32, more: [f64; 3]) -> Option<RayTouch> {
    crossed::<true>(ray, tri, part, more)
}

#[inline(always)]
fn crossed<const PAST: bool>(
    ray: &Ray,
    tri: &Triangle,
    part: u32,
    more: [f64; 3],
) -> Option<RayTouch> {
    let [a, b, c] = [tri.a, tri.b, tri.c].map(|p| sub(d(p), ray.o));
    // Which side of each edge the ray passes. `cross(p, q)` and `cross(q, p)` are the same bits
    // negated, so the triangle across a shared edge sees exactly the other side.
    let edges = [(a, b), (b, c), (c, a)].map(|(p, q)| (dot(ray.v, cross(p, q)), p, q));
    // In proportion to how squarely the ray meets the triangle and to its area; the signs over it
    // are where it is met, as shares of the triangle.
    let whole = edges[0].0 + edges[1].0 + edges[2].0;
    // On an edge or a vertex the signs are rounding alone, and round a vertex they need not agree
    // on any triangle. So one counts as on the edge within ten thousand times `f64`'s rounding of
    // the two corners' distances: past the edge by up to `1e-12 · |p| · |q| / |q − p|`, which for
    // an edge of 1 m is 1e-8 m a hundred metres off and 1e-10 m ten metres off. It is never past a
    // millionth of the triangle, so that a ray nearly in its plane meets nothing beside it.
    let share = 1e-6 * whole.abs();
    for ((s, p, q), more) in edges.into_iter().zip(more) {
        let past = if whole > 0.0 { -s } else { s };
        if past > 0.0
            && (past > share || past * past > 1e-24 * dot(p, p) * dot(q, q))
            && !(PAST && past <= more * whole.abs())
        {
            return None;
        }
    }
    let n = unit(cross(sub(b, a), sub(c, a)))?;
    let speed = dot(n, ray.v);
    if speed == 0.0 {
        return None;
    }
    let t = dot(n, a) / speed;
    // The start's height over the plane, against the way the ray goes, may round a start on the
    // face to just behind it; that is a miss, as from any other point behind.
    (0.0..=ray.len).contains(&t).then(|| RayTouch {
        t,
        n: if speed > 0.0 { mul(n, -1.0) } else { n },
        sub: part,
        feature: u32::from(speed > 0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rapier3d::math::Rotation;
    use rapier3d::parry::query::Ray as PRay;
    use rapier3d::parry::shape::{
        Compound, Cuboid, RoundConvexPolyhedron, RoundCuboid, SharedShape, TriMesh,
    };

    fn rng(seed: u64) -> impl FnMut() -> f64 {
        let mut s = seed;
        move || {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (s >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        }
    }

    fn hit(cast: RayCast) -> Option<RayTouch> {
        match cast {
            RayCast::Hit(t) => Some(t),
            RayCast::Miss => None,
            RayCast::Unsupported => panic!("a shape this module solves"),
        }
    }

    #[test]
    fn a_ray_into_a_box_a_hull_and_a_compound_agree() {
        let half = Vector::new(1.0, 2.0, 3.0);
        let mut pts = Vec::new();
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    pts.push(Vector::new(x * half.x, y * half.y, z * half.z));
                }
            }
        }
        let hull = ConvexPolyhedron::from_convex_hull(&pts).unwrap();
        // The box's two halves, one turned half way round.
        let part = |x: f32, turn: f32| {
            let pose = Pose::from_parts(
                Vector::new(x, 0.0, 0.0),
                Rotation::from_axis_angle(Vector::Y, turn),
            );
            (pose, SharedShape::cuboid(0.5, 2.0, 3.0))
        };
        let halves = Compound::new(vec![part(-0.5, 0.0), part(0.5, std::f32::consts::PI)]);
        let mut rnd = rng(55);
        let (mut hits, mut inside, mut parts) = (0, 0, [0; 2]);
        for _ in 0..4000 {
            let ray = Ray {
                o: [4.0 * rnd(), 4.0 * rnd(), 4.0 * rnd()],
                v: unit([rnd(), rnd(), rnd()]).unwrap(),
                len: 6.0,
                r: 0.0,
            };
            let want = hit(local(&ray, &Cuboid::new(half)));
            let split = hit(local(&ray, &halves));
            for got in [hit(local(&ray, &hull)), split] {
                match (got, want) {
                    (None, None) => {}
                    (Some(g), Some(w)) => {
                        // The turned half is off by its `f32` rotation.
                        assert!((g.t - w.t).abs() < 1e-4, "{g:?} {w:?}");
                        assert!(w.t == 0.0 || dot(g.n, w.n) > 1.0 - 1e-6, "{g:?} {w:?}");
                    }
                    // Within rounding of an edge.
                    (g, w) => assert!(split.is_some() != want.is_some(), "{g:?} {w:?}"),
                }
            }
            if let Some(w) = want {
                hits += 1;
                inside += usize::from(w.t == 0.0);
                parts[split.map_or(0, |s| s.sub as usize)] += 1;
            }
        }
        assert!(
            hits > 900 && inside > 100 && parts.iter().all(|&p| p > 300),
            "{hits} {inside} {parts:?}"
        );
    }

    /// The walk finds what every triangle asked alone finds, on fields with holes in them and cells
    /// from 7 mm to 80 m, for rays anywhere and rays along the lines.
    #[test]
    fn a_height_field_by_cells_equals_every_triangle() {
        use rapier3d::parry::shape::HeightFieldCellStatus as Status;
        use rapier3d::parry::utils::Array2;
        let mut rnd = rng(58);
        let (mut hits, mut misses, mut lipped) = (0, 0, 0);
        for (rows, cols, x, z, tall) in [
            (2, 2, 1.0f32, 1.0f32, 0.1),
            (9, 6, 3.0, 7.0, 0.5),
            (17, 17, 16.0, 16.0, 0.0),
            (23, 40, 0.3, 0.27, 0.02),
            (30, 12, 900.0, 900.0, 60.0),
            (11, 60, 3.0, 400.0, 2.0),
        ] {
            let heights = (0..rows * cols).map(|_| (tall * rnd()) as f32).collect();
            let heights = Array2::new(rows, cols, heights);
            let mut h = HeightField::new(heights, Vector::new(x, 1.0, z));
            for k in (0..(rows - 1) * (cols - 1)).step_by(7) {
                let status = [
                    Status::CELL_REMOVED,
                    Status::LEFT_TRIANGLE_REMOVED,
                    Status::ZIGZAG_SUBDIVISION,
                ][k % 3];
                h.set_cell_status(k / (cols - 1), k % (cols - 1), status);
            }
            let half = (rows - 1) * (cols - 1);
            for k in 0..1500 {
                let size = d(Vector::new(x, 0.0, z));
                let y = 2.0 * tall + 0.2;
                let mut p = |on: bool| {
                    let i = ((rnd() + 1.0) * 0.5 * rows as f64) as usize;
                    let j = ((rnd() + 1.0) * 0.5 * cols as f64) as usize;
                    if on {
                        [f64::from(h.x_at(j)), y * rnd(), f64::from(h.z_at(i))]
                    } else {
                        [0.6 * size[0] * rnd(), y * rnd(), 0.6 * size[2] * rnd()]
                    }
                };
                let (o, mut to) = (p(k % 2 == 0), p(k % 2 == 0));
                match k % 8 {
                    0 => to = [o[0], -o[1], o[2]],
                    1 | 2 => to[0] = o[0],
                    3 | 4 => to[2] = o[2],
                    _ => {}
                }
                let Some(v) = unit(sub(to, o)) else {
                    continue;
                };
                let len = [1e30, dot(sub(to, o), v)][k % 2];
                let ray = Ray { o, v, len, r: 0.0 };
                let mut want = None;
                for c in 0..half {
                    let (i, j) = (c % (rows - 1), c / (rows - 1));
                    let (left, right) = h.triangles_at(i, j);
                    for (tri, id) in [(left, c), (right, c + half)] {
                        assert_eq!(h.triangle_at_id(id as u32), tri);
                        if let Some(t) = tri.and_then(|t| triangle_ray(&ray, &t, id as u32)) {
                            keep(&mut want, t);
                        }
                    }
                }
                let got = height_field_ray(&ray, &h, -1.0, 0.0);
                // Met past its outer edge as well, it is the same but for what is met there (PHYS-59): no
                // more than the lip away from it, and never at a hole.
                let lip = 0.05 * f64::from(x.min(z));
                let past = height_field_ray(&ray, &h, -1.0, lip);
                let same = |a: Option<RayTouch>, b: Option<RayTouch>| {
                    let name =
                        |t: RayTouch| (t.t.to_bits(), t.n.map(f64::to_bits), t.sub, t.feature);
                    a.map(name) == b.map(name)
                };
                if !same(got, past) {
                    let at = ray.at(past.expect("a hit is not lost").t);
                    let over = |k: usize| at[k].abs() - 0.5 * size[k];
                    let over = over(0).max(over(2));
                    assert!(over > -1e-9 && over < 1.001 * lip, "{over}");
                    lipped += 1;
                }
                let same = |t: RayTouch| (t.t, t.n, t.sub, t.feature);
                assert_eq!(
                    got.map(same),
                    want.map(same),
                    "{rows}x{cols}: {o:?} {v:?} {len}"
                );
                hits += u32::from(got.is_some());
                misses += u32::from(got.is_none());
            }
        }
        assert!(hits > 2000 && misses > 1000, "{hits} {misses}");
        assert!(lipped > 50, "{lipped}");
    }

    /// Past its outer edge too, the walk finds what every triangle asked alone finds (PHYS-59).
    #[test]
    fn a_walk_past_the_outer_edge_equals_every_triangle() {
        use rapier3d::parry::shape::HeightFieldCellStatus as Status;
        use rapier3d::parry::utils::Array2;
        let mut rnd = rng(59);
        let mut lipped = 0;
        for (rows, cols, x, z, tall) in [
            (2usize, 2usize, 1.0f32, 1.0f32, 0.1),
            (9, 6, 3.0, 7.0, 0.5),
            (30, 12, 900.0, 900.0, 60.0),
            (3, 60, 400.0, 3.0, 2.0),
        ] {
            let heights = (0..rows * cols).map(|_| (tall * rnd()) as f32).collect();
            let mut h = HeightField::new(Array2::new(rows, cols, heights), Vector::new(x, 1.0, z));
            let (nr, nc) = (rows - 1, cols - 1);
            for k in (3..nr * nc).step_by(5) {
                let st = [Status::CELL_REMOVED, Status::ZIGZAG_SUBDIVISION][k % 2];
                h.set_cell_status(k / nc, k % nc, st);
            }
            for k in 0..4000 {
                let lip = [1e-5, 8e-4][k % 2];
                let size = [f64::from(x), f64::from(z)];
                let mut p = |past: usize| {
                    let mut at = [0, 1].map(|a| 0.7 * size[a] * rnd());
                    for a in 0..2 {
                        if past & (1 << a) != 0 {
                            at[a] = (0.5 * size[a] + lip * 1.5 * rnd()).copysign(at[a]);
                        }
                    }
                    [at[0], (2.0 * tall + 0.2) * rnd(), at[1]]
                };
                let (o, to) = (p(k / 2 % 4), p(k / 8 % 4));
                let Some(v) = unit(sub(to, o)) else { continue };
                let ray = Ray {
                    o,
                    v,
                    len: [1e30, dot(sub(to, o), v)][k / 32 % 2],
                    r: 0.0,
                };
                let mut want = None;
                for c in 0..nr * nc {
                    let (i, j) = (c % nr, c / nr);
                    if i == 0 || j == 0 || i + 1 == nr || j + 1 == nc {
                        outer_cell(&ray, &h, (i, j), lip, -1.0)
                            .into_iter()
                            .flatten()
                            .for_each(|t| keep(&mut want, t));
                    }
                    let (l, r) = h.triangles_at(i, j);
                    for (tri, id) in [(l, c), (r, c + nr * nc)] {
                        if let Some(t) = tri.and_then(|t| triangle_ray(&ray, &t, id as u32)) {
                            keep(&mut want, t);
                        }
                    }
                }
                let got = height_field_ray(&ray, &h, -1.0, lip);
                let name = |t: RayTouch| (t.t, t.n, t.sub, t.feature);
                assert_eq!(got.map(name), want.map(name), "{rows}x{cols}: {o:?} {v:?}");
                if let Some(t) = want {
                    let a = ray.at(t.t);
                    lipped += u32::from(a[0].abs() > 0.5 * size[0] || a[2].abs() > 0.5 * size[1]);
                }
            }
        }
        assert!(lipped > 200, "{lipped}");
    }

    /// No `ShapeRef` makes a rounded shape, so `tests/entry_points.rs` cannot ask for one: a round
    /// box and the same as a round hull, on the surface the shape has by its definition and where
    /// parry finds it, which is up to 0.1 mm off that surface.
    #[test]
    fn a_ray_into_a_rounded_shape_meets_its_surface() {
        let half = Vector::new(0.9, 0.5, 0.7);
        let mut pts = Vec::new();
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    pts.push(Vector::new(x * half.x, y * half.y, z * half.z));
                }
            }
        }
        let border_radius = 0.3;
        let boxed = RoundCuboid {
            inner_shape: Cuboid::new(half),
            border_radius,
        };
        let hull = RoundConvexPolyhedron {
            inner_shape: ConvexPolyhedron::from_convex_hull(&pts).unwrap(),
            border_radius,
        };
        let mut rnd = rng(9);
        for (shape, name) in [(&boxed as &dyn Shape, "box"), (&hull, "hull")] {
            let (mut hits, mut inside, mut edges) = (0, 0, 0);
            for _ in 0..4000 {
                let mut p = |k: f64| Vector::from_array([0, 1, 2].map(|_| (k * rnd()) as f32));
                let (from, aim) = (p(3.0), p(1.0));
                let dir = (aim - from).normalize();
                let theirs = shape.cast_local_ray_and_get_normal(&PRay::new(from, dir), 4.0, true);
                let ours = hit(cast_ray(from, dir, 4.0, &Pose::IDENTITY, shape));
                let (Some(theirs), Some(ours)) = (theirs, ours) else {
                    edges += u32::from(theirs.is_some() != ours.is_some());
                    continue;
                };
                if theirs.time_of_impact == 0.0 {
                    inside += 1;
                    assert_eq!((ours.t, ours.n), (0.0, [0.0; 3]), "{name}");
                    continue;
                }
                hits += 1;
                // From the point met to the nearest point of the box within: the border long, and
                // the normal.
                let at = [0, 1, 2].map(|k| f64::from(from[k]) + ours.t * f64::from(dir[k]));
                let out = [0, 1, 2].map(|k| at[k] - at[k].clamp(-d(half)[k], d(half)[k]));
                let gap = dot(out, out).sqrt() - f64::from(border_radius);
                assert!(gap.abs() < 1e-6, "{name}: {gap}");
                assert!(dot(ours.n, unit(out).unwrap()) > 1.0 - 1e-9, "{name}");
                // The way along the ray that parry's 0.1 mm makes grows as the ray grazes.
                let off = (ours.t - f64::from(theirs.time_of_impact)).abs();
                edges += u32::from(off * -dot(ours.n, d(dir)) > 2e-4);
            }
            println!("round {name}: {hits} hits, {inside} from inside, {edges} differ");
            assert!(hits > 1500 && inside > 20 && edges <= 8, "{name}");
        }
    }

    /// Rays aimed at every vertex and along every edge of an uneven mesh: none slips through, and
    /// each finds the triangle that every triangle asked alone finds.
    #[test]
    fn no_ray_slips_between_triangles() {
        let (n, edge) = (40u32, 0.7f64);
        let mut rnd = rng(5);
        let mut vertices = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                let at = |k: u32, off: f64| (f64::from(k) - 20.0) * edge + 0.2 * off;
                vertices.push(Vector::new(
                    at(j, rnd()) as f32,
                    (0.1 * rnd()) as f32,
                    at(i, rnd()) as f32,
                ));
            }
        }
        let id = |i: u32, j: u32| i * (n + 1) + j;
        let mut indices = Vec::new();
        for i in 0..n {
            for j in 0..n {
                indices.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                indices.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            }
        }
        let mesh = TriMesh::new(vertices.clone(), indices).unwrap();
        for i in 1..n {
            for j in 1..n {
                for (di, dj) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let (a, b) = (
                        vertices[id(i, j) as usize],
                        vertices[id(i + di, j + dj) as usize],
                    );
                    let s = 0.5 * (rnd() + 1.0);
                    let aim = add(d(a), mul(sub(d(b), d(a)), s));
                    let side = if (i + j) % 2 == 0 { 1.0 } else { -1.0 };
                    let o = add(aim, [0.8 * rnd(), side * (1.0 + 0.5 * rnd()), 0.8 * rnd()]);
                    let ray = Ray {
                        o,
                        v: unit(sub(aim, o)).unwrap(),
                        len: 4.0,
                        r: 0.0,
                    };
                    let Some(got) = hit(local(&ray, &mesh)) else {
                        panic!("a ray at {aim:?} went through");
                    };
                    assert!(dot(got.n, ray.v) < 0.0, "the normal is against the ray");
                    let off = sub(ray.at(got.t), aim);
                    assert!(got.t < dot(sub(aim, o), ray.v) + 1e-9 && dot(off, off) < 1.0);
                    if j % 8 != 0 {
                        continue;
                    }
                    let mut want = None;
                    for k in 0..mesh.num_triangles() as u32 {
                        if let Some(t) = triangle_ray(&ray, &mesh.triangle(k), k) {
                            keep(&mut want, t);
                        }
                    }
                    let want = want.unwrap();
                    assert_eq!((got.t, got.sub), (want.t, want.sub));
                }
            }
        }
    }
}
