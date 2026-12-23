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
        TypedShape::HeightField(h) => {
            let mut best: Option<RayTouch> = None;
            pieces(ray, h.root_aabb(), &mut |aabb| {
                h.map_elements_in_local_aabb(aabb, &mut |i, tri| {
                    if let Some(t) = triangle_ray(ray, tri, i) {
                        keep(&mut best, t);
                    }
                });
                best.map(|t| t.t)
            });
            found(best)
        }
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

/// The ray against a two-sided triangle, edges included.
fn triangle_ray(ray: &Ray, tri: &Triangle, part: u32) -> Option<RayTouch> {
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
    for (s, p, q) in edges {
        let past = if whole > 0.0 { -s } else { s };
        if past > 0.0 && (past > share || past * past > 1e-24 * dot(p, p) * dot(q, q)) {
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
