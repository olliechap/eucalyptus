//! Shapes made from code (REND-60): a cylinder, a cone, a tube along a path and a rounded box
//! beside [`MeshData::cube`] and [`MeshData::plane`], for games that build their maps, props and
//! markers when a run starts. [`crate::MeshJoiner`] joins many of them into few draws.
//!
//! Every shape is centred on the origin (a tube stays on its path), has outward normals,
//! counter-clockwise triangles, UVs and tangents, and shares no vertex across a hard edge. Sizes
//! below zero count as their absolute value; a size that is not finite counts as zero. A shape
//! with no surface left has no triangles, which [`MeshData::validate`] refuses.

use euc_math::{Quat, Vec3};

use crate::mesh::MeshData;

/// Fewest sides a round shape has.
const MIN_SIDES: u32 = 3;
/// Most sides or edge segments a shape has.
const MAX_SIDES: u32 = 1024;
/// The cosine of half a tube bend past which the joint is not mitred: a corner this sharp would
/// run out to more than four times the radius.
const MIN_MITRE: f32 = 0.25;

fn size(v: f32) -> f32 {
    if v.is_finite() {
        v.abs()
    } else {
        0.0
    }
}

fn arr(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// The angle of side `i` of `sides`, exactly 0 again at `sides` so a seam closes.
fn turn(i: f32, sides: u32) -> (f32, f32) {
    let f = i / sides as f32;
    (std::f32::consts::TAU * if f >= 1.0 { f - 1.0 } else { f }).sin_cos()
}

impl MeshData {
    fn vertex(&mut self, p: Vec3, n: Vec3, uv: [f32; 2], tangent: Vec3, sign: f32) -> u32 {
        self.positions.push(arr(p));
        self.normals.push(arr(n));
        self.uvs.push(uv);
        self.tangents.push([tangent.x, tangent.y, tangent.z, sign]);
        self.positions.len() as u32 - 1
    }

    /// A triangle, left out when two of its corners are the same point.
    fn triangle(&mut self, corners: [u32; 3]) {
        let [a, b, c] = corners.map(|i| self.positions[i as usize]);
        if a != b && b != c && c != a {
            self.indices.extend(corners);
        }
    }

    /// A flat disc at `centre` facing `normal`, its rim the points `rim` (the last one the
    /// first again) in either order, with U along `u`.
    fn disc(&mut self, centre: Vec3, normal: Vec3, u: Vec3, radius: f32, rim: &[Vec3]) {
        // V grows along `u` turned so the picture is not mirrored: `u` × `v` is into the face.
        let v = u.cross(normal) * -1.0;
        let uv = |p: Vec3| {
            let d = (p - centre) * (0.5 / radius.max(f32::MIN_POSITIVE));
            [0.5 + d.dot(u), 0.5 - d.dot(v)]
        };
        let hub = self.vertex(centre, normal, uv(centre), u, 1.0);
        let ring: Vec<u32> = rim
            .iter()
            .map(|&p| self.vertex(p, normal, uv(p), u, 1.0))
            .collect();
        for w in 0..rim.len().saturating_sub(1) {
            let out = (rim[w] - centre).cross(rim[w + 1] - centre).dot(normal);
            let (a, b) = if out >= 0.0 { (w, w + 1) } else { (w + 1, w) };
            self.triangle([hub, ring[a], ring[b]]);
        }
    }

    /// An upright cylinder of `radius`, `half_height` above and below the origin, with `sides`
    /// flat strips shaded round and both ends closed. U goes once round, V down the side.
    pub fn cylinder(radius: f32, half_height: f32, sides: u32) -> Self {
        Self::tapered_cylinder(radius, radius, half_height, sides)
    }

    /// An upright cone: a base of `radius` at `half_height` below the origin and its point as
    /// far above.
    pub fn cone(radius: f32, half_height: f32, sides: u32) -> Self {
        Self::tapered_cylinder(radius, 0.0, half_height, sides)
    }

    /// An upright cylinder whose radius goes from `bottom` to `top`: a tree trunk, a bucket or
    /// a lampshade. An end of radius 0 is a point.
    pub fn tapered_cylinder(bottom: f32, top: f32, half_height: f32, sides: u32) -> Self {
        let (bottom, top, half) = (size(bottom), size(top), size(half_height));
        let sides = sides.clamp(MIN_SIDES, MAX_SIDES);
        let mut mesh = Self::default();
        // The side's normal leans up by the taper.
        let lean = Vec3::new(2.0 * half, bottom - top, 0.0).normalize_or_zero();
        let mut ring = |radius: f32, y: f32, v: f32| -> Vec<Vec3> {
            for i in 0..=sides {
                // A point has a normal per strip, at the strip's middle.
                let at = i as f32 + if radius == 0.0 { 0.5 } else { 0.0 };
                let (s, c) = turn(at, sides);
                let n = Vec3::new(c * lean.x, lean.y, s * lean.x);
                let u = 1.0 - at / sides as f32;
                let p = Vec3::new(c * radius, y, s * radius);
                mesh.vertex(p, n, [u, v], Vec3::new(s, 0.0, -c), 1.0);
            }
            (0..=sides)
                .map(|i| {
                    let (s, c) = turn(i as f32, sides);
                    Vec3::new(c * radius, y, s * radius)
                })
                .collect()
        };
        let low = ring(bottom, -half, 1.0);
        let high = ring(top, half, 0.0);
        if half > 0.0 {
            for i in 0..sides {
                let (b, t) = (i, sides + 1 + i);
                mesh.triangle([b, t, b + 1]);
                mesh.triangle([b + 1, t, t + 1]);
            }
        }
        for (rim, radius, y) in [(&low, bottom, -1.0), (&high, top, 1.0)] {
            if radius > 0.0 {
                mesh.disc(Vec3::Y * (y * half), Vec3::Y * y, Vec3::X, radius, rim);
            }
        }
        mesh
    }

    /// A round tube of `radius` along `path`, `sides` flat strips shaded round: a pipe, a
    /// cable, a rail or a branch. Corners are mitred, so the tube keeps its width round a bend;
    /// a bend whose inside is tighter than the radius folds over itself, so give a curve enough
    /// points. The ends are closed, unless the path ends where it starts: then the tube is a
    /// loop. Repeated points are skipped. U goes once round and V along the tube, one unit for
    /// each circumference, so a texture keeps its shape; V is 0 at the path's end.
    pub fn tube(path: &[Vec3], radius: f32, sides: u32) -> Self {
        let mut mesh = Self::default();
        let radius = size(radius);
        let sides = sides.clamp(MIN_SIDES, MAX_SIDES);
        let mut points: Vec<Vec3> = Vec::with_capacity(path.len());
        for &p in path {
            let finite = p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
            if finite && points.last() != Some(&p) {
                points.push(p);
            }
        }
        if points.len() < 2 || radius == 0.0 {
            return mesh;
        }
        let closed = points.len() > 3 && points.first() == points.last();
        let segments = points.len() - 1;
        let dir = |j: usize| (points[j + 1] - points[j]).normalize_or_zero();
        let total: f32 = (0..segments)
            .map(|j| (points[j + 1] - points[j]).length())
            .sum();

        // Unit offsets of the ring about the current segment, `c` at a quarter turn from `a`
        // so that `a` × `c` points back along the path, as X × Z does for an upright cylinder.
        let first = dir(0);
        let side = if first.y.abs() < 0.9 {
            Vec3::Y
        } else {
            Vec3::X
        };
        let a = first.cross(side).normalize_or_zero();
        let mut frame = a;
        let offsets = |frame: Vec3, d: Vec3| -> Vec<Vec3> {
            let c = frame.cross(d);
            (0..=sides)
                .map(|i| {
                    let (s, co) = turn(i as f32, sides);
                    frame * co + c * s
                })
                .collect()
        };

        // Carry the frame along once first, to share out the twist a closed loop ends with.
        let carry = |frame: Vec3, from: Vec3, to: Vec3| -> Vec3 {
            let turned = rotate_onto(frame, from, to);
            (turned - to * turned.dot(to)).normalize_or_zero()
        };
        let mut twist = 0.0;
        if closed {
            let mut end = a;
            for j in 1..=segments {
                end = carry(end, dir(j - 1), dir(j % segments));
            }
            twist = end.cross(a).dot(first).atan2(end.dot(a));
        }

        let mut along = 0.0;
        let mut rings: Vec<Vec<Vec3>> = Vec::with_capacity(points.len());
        for (j, &point) in points.iter().enumerate() {
            let before = match j {
                0 if closed => dir(segments - 1),
                0 => first,
                _ => dir(j - 1),
            };
            let after = match j {
                j if j == segments && closed => first,
                j if j == segments => before,
                _ => dir(j),
            };
            if j > 0 {
                frame = carry(frame, before, after);
            }
            // The ring in the plane that halves the bend: each offset slides along the tube to
            // it, which keeps the tube's width on both sides.
            let half = (before + after).normalize_or_zero();
            let fits = after.dot(half) >= MIN_MITRE;
            let spun =
                Quat::from_axis_angle(after, twist * j as f32 / segments as f32).rotate(frame);
            let v = (total - along) / (std::f32::consts::TAU * radius);
            let mut ring = Vec::with_capacity(sides as usize + 1);
            for (i, o) in offsets(spun, after).into_iter().enumerate() {
                let slide = if fits {
                    after * (o.dot(half) / after.dot(half))
                } else {
                    Vec3::ZERO
                };
                let normal = (o - half * o.dot(half)).normalize_or_zero();
                let normal = if normal == Vec3::ZERO { o } else { normal };
                // Along the seam's direction of falling angle, square to the normal.
                let tangent = normal.cross(if fits { half } else { after }) * -1.0;
                let p = point + (o - slide) * radius;
                let u = 1.0 - i as f32 / sides as f32;
                mesh.vertex(p, normal, [u, v], tangent.normalize_or_zero(), 1.0);
                ring.push(p);
            }
            rings.push(ring);
            if j < segments {
                along += (points[j + 1] - point).length();
            }
        }
        for j in 0..segments as u32 {
            for i in 0..sides {
                let b = j * (sides + 1) + i;
                let t = b + sides + 1;
                mesh.triangle([b, t, b + 1]);
                mesh.triangle([b + 1, t, t + 1]);
            }
        }
        if !closed {
            let last = dir(segments - 1);
            mesh.disc(points[0], first * -1.0, a, radius, &rings[0]);
            mesh.disc(points[segments], last, frame, radius, &rings[segments]);
        }
        mesh
    }

    /// A box `half` metres either side of the origin on each axis whose edges and corners are
    /// rounded by `radius`, in `segments` steps from one face to the middle of an edge. The
    /// radius is at most the smallest half size, where the box becomes a capsule or, with three
    /// equal sizes, a ball. With no radius or no segments it is a plain box. Each face has the
    /// UV square and tangents [`MeshData::cube`] gives it, its share of the rounding included.
    pub fn rounded_box(half: [f32; 3], radius: f32, segments: u32) -> Self {
        let half = half.map(size);
        let limit = half[0].min(half[1]).min(half[2]);
        let segments = segments.min(MAX_SIDES);
        let radius = if segments == 0 {
            0.0
        } else {
            size(radius).min(limit)
        };
        let mut mesh = Self::default();
        if limit == 0.0 {
            return mesh;
        }
        // Along one axis of a face: which side's rounding the line is on, and its lean.
        let steps = if radius > 0.0 { segments } else { 0 };
        let mut lines: Vec<(f32, f32)> = Vec::with_capacity(2 * steps as usize + 2);
        for i in (0..=steps).rev() {
            let lean = i as f32 / steps.max(1) as f32 * std::f32::consts::FRAC_PI_4;
            // Exactly 1 at an edge's middle, so two faces meet in the same points.
            lines.push((
                -1.0,
                if i > 0 && i == steps {
                    -1.0
                } else {
                    -lean.tan()
                },
            ));
        }
        for k in (0..lines.len()).rev() {
            lines.push((1.0, -lines[k].1));
        }
        // The faces of `MeshData::cube`: normal, U and V axes, with U × V outwards.
        let faces = [
            (0, 1.0, 1, 1.0, 2),
            (0, -1.0, 1, 1.0, 2),
            (1, 1.0, 2, 1.0, 0),
            (1, -1.0, 0, 1.0, 2),
            (2, 1.0, 0, 1.0, 1),
            (2, -1.0, 1, 1.0, 0),
        ];
        let axis = |i: usize, s: f32| {
            let mut v = [0.0; 3];
            v[i] = s;
            Vec3::new(v[0], v[1], v[2])
        };
        for (ni, ns, ui, us, vi) in faces {
            let (n, u) = (axis(ni, ns), axis(ui, us));
            let v = n.cross(u);
            let base = mesh.positions.len() as u32;
            for &(v_side, v_lean) in &lines {
                for &(u_side, u_lean) in &lines {
                    let normal = (n + u * u_lean + v * v_lean).normalize_or_zero();
                    let core = n * (half[ni] - radius)
                        + u * (u_side * (half[ui] - radius))
                        + v * (v_side * (half[vi] - radius));
                    let p = core + normal * radius;
                    let uv = [
                        0.5 + 0.5 * p.dot(u) / half[ui],
                        0.5 + 0.5 * p.dot(v) / half[vi],
                    ];
                    let tangent = (u - normal * u.dot(normal)).normalize_or_zero();
                    mesh.vertex(p, normal, uv, tangent, -1.0);
                }
            }
            let row = lines.len() as u32;
            for y in 0..row - 1 {
                for x in 0..row - 1 {
                    let i = base + y * row + x;
                    mesh.triangle([i, i + 1, i + row + 1]);
                    mesh.triangle([i, i + row + 1, i + row]);
                }
            }
        }
        mesh
    }

    /// The mesh with every vertex coloured `color` (linear RGB, and ambient occlusion in
    /// alpha). Shapes of different colours can then share one white material, and so join into
    /// one mesh. The material must read vertex colours, as every `euc_materials` surface does;
    /// one made with [`crate::GpuScene::add_material`] alone draws its own colour.
    pub fn colored(mut self, color: [f32; 4]) -> Self {
        self.colors = vec![color; self.positions.len()];
        self
    }
}

/// `v` turned by the shortest turn that takes the unit vector `from` to `to`; a half turn, which
/// has no shortest way, leaves `v` as it is.
fn rotate_onto(v: Vec3, from: Vec3, to: Vec3) -> Vec3 {
    let axis = from.cross(to);
    let cos = from.dot(to);
    if cos <= -0.999_999 {
        return v;
    }
    // Rodrigues' formula, with sin² / (1 - cos) = 1 + cos cancelled.
    v * cos + axis.cross(v) + axis * (axis.dot(v) / (1.0 + cos))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn v3(p: [f32; 3]) -> Vec3 {
        Vec3::new(p[0], p[1], p[2])
    }

    /// The mesh is valid; its triangles face their vertices' normals and close a volume (every
    /// edge is met once each way); normals and tangents are unit and square; tangents follow U
    /// and their sign the bitangent. Returns the volume.
    fn check(mesh: &MeshData) -> f32 {
        mesh.validate().unwrap();
        for (n, t) in mesh.normals.iter().zip(&mesh.tangents) {
            let (n, t) = (v3(*n), Vec3::new(t[0], t[1], t[2]));
            assert!((n.length() - 1.0).abs() < 1e-4, "normal {n:?}");
            assert!((t.length() - 1.0).abs() < 1e-4, "tangent {t:?}");
            assert!(n.dot(t).abs() < 1e-3, "{n:?} {t:?}");
        }
        let key = |i: u32| mesh.positions[i as usize].map(|v| (v * 1e4).round() as i64);
        let mut edges: HashMap<_, i32> = HashMap::new();
        let mut volume = 0.0;
        for tri in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|i| v3(mesh.positions[i as usize]));
            let face = (b - a).cross(c - a);
            for &i in tri {
                let n = v3(mesh.normals[i as usize]);
                assert!(
                    face.dot(n) > 0.0,
                    "a triangle faces in: {a:?} {b:?} {c:?} {n:?}"
                );
            }
            for k in 0..3 {
                let (p, q) = (key(tri[k]), key(tri[(k + 1) % 3]));
                *edges.entry((p, q)).or_default() += 1;
                *edges.entry((q, p)).or_default() -= 1;
            }
            // The tangent and the bitangent against the triangle's UV gradient.
            let [ua, ub, uc] = tri.map(|i| mesh.uvs[i as usize]);
            let (d1, d2) = (
                [ub[0] - ua[0], ub[1] - ua[1]],
                [uc[0] - ua[0], uc[1] - ua[1]],
            );
            let det = d1[0] * d2[1] - d1[1] * d2[0];
            assert!(det != 0.0, "a triangle has no UV area");
            let along_u = ((b - a) * d2[1] - (c - a) * d1[1]) * (1.0 / det);
            let along_v = ((c - a) * d1[0] - (b - a) * d2[0]) * (1.0 / det);
            for &i in tri {
                let t = mesh.tangents[i as usize];
                let n = v3(mesh.normals[i as usize]);
                let tangent = Vec3::new(t[0], t[1], t[2]);
                assert!(tangent.dot(along_u) > 0.0, "a tangent runs against U");
                assert!(
                    n.cross(tangent).dot(along_v) * t[3] < 0.0,
                    "a bitangent sign is wrong"
                );
            }
            volume += a.dot(b.cross(c)) / 6.0;
        }
        assert!(edges.values().all(|&n| n == 0), "the surface is open");
        volume
    }

    #[test]
    fn cylinders_and_cones_are_closed_round_and_the_right_size() {
        let tau = std::f32::consts::TAU;
        // A regular 64-sided prism's share of the cylinder it approaches.
        let fill = 64.0 * (tau / 64.0).sin() / tau;
        let v = check(&MeshData::cylinder(0.5, 2.0, 64));
        assert!((v - 0.25 * 4.0 * tau / 2.0 * fill).abs() < 1e-3, "{v}");
        let v = check(&MeshData::cone(0.5, 2.0, 64));
        assert!((v - 0.25 * 4.0 * tau / 6.0 * fill).abs() < 1e-3, "{v}");
        check(&MeshData::tapered_cylinder(0.2, 0.6, 0.5, 5));
        check(&MeshData::tapered_cylinder(0.0, 0.6, 0.5, 5));
        let c = MeshData::cylinder(0.5, 2.0, 12);
        let (centre, radius) = c.bounding_sphere();
        assert!(centre.length() < 1e-5 && (radius - (0.25f32 + 4.0).sqrt()).abs() < 1e-5);
        // Fewer sides than a triangle and more than a round shape needs are clamped.
        assert_eq!(
            MeshData::cylinder(1.0, 1.0, 0),
            MeshData::cylinder(1.0, 1.0, 3)
        );
    }

    #[test]
    fn a_tube_keeps_its_width_round_bends_and_closes_its_ends() {
        let l = [Vec3::ZERO, Vec3::Y * 2.0, Vec3::new(3.0, 2.0, 0.0)];
        let mesh = MeshData::tube(&l, 0.1, 16);
        check(&mesh);
        // Every ring vertex is a radius from the line of a segment it belongs to.
        for p in &mesh.positions[17..34] {
            let from_up = Vec3::new(p[0], 0.0, p[2]).length();
            let from_across = Vec3::new(0.0, p[1] - 2.0, p[2]).length();
            assert!(
                (from_up - 0.1).abs() < 1e-5 && (from_across - 0.1).abs() < 1e-5,
                "{p:?}"
            );
        }
        // One V unit a circumference, 0 at the end.
        let v0 = 5.0 / (std::f32::consts::TAU * 0.1);
        assert!((mesh.uvs[0][1] - v0).abs() < 1e-3 && mesh.uvs[34][1] == 0.0);
        // Straight up it is a cylinder's volume.
        let v = check(&MeshData::tube(&[Vec3::ZERO, Vec3::Y], 0.5, 64));
        let c = check(&MeshData::cylinder(0.5, 0.5, 64));
        assert!((v - c).abs() < 1e-4);
    }

    #[test]
    fn a_tube_whose_path_ends_where_it_starts_is_a_loop_without_a_seam() {
        // A loop out of any plane, so the frame comes back twisted.
        let mut path: Vec<Vec3> = (0..24)
            .map(|i| {
                let a = i as f32 / 24.0 * std::f32::consts::TAU;
                Vec3::new(a.cos() * 2.0, (2.0 * a).sin(), a.sin() * 2.0)
            })
            .collect();
        path.push(path[0]);
        let mesh = MeshData::tube(&path, 0.2, 8);
        check(&mesh);
        assert_eq!(mesh.positions.len(), 25 * 9);
        for k in 0..9 {
            let (a, b) = (v3(mesh.positions[k]), v3(mesh.positions[24 * 9 + k]));
            assert!((a - b).length() < 1e-3, "{k}: {a:?} {b:?}");
        }
    }

    #[test]
    fn a_path_with_no_length_or_a_point_that_is_not_finite_never_breaks_a_tube() {
        assert!(MeshData::tube(&[], 0.1, 8).validate().is_err());
        assert!(MeshData::tube(&[Vec3::X, Vec3::X], 0.1, 8)
            .validate()
            .is_err());
        assert!(MeshData::tube(&[Vec3::ZERO, Vec3::X], 0.0, 8)
            .validate()
            .is_err());
        let nan = Vec3::new(f32::NAN, 0.0, 0.0);
        let path = [Vec3::ZERO, nan, Vec3::X, Vec3::X, Vec3::X * 2.0];
        check(&MeshData::tube(&path, 0.1, 8));
        // Straight back on itself: no mitre, no NaN.
        let back = MeshData::tube(&[Vec3::ZERO, Vec3::X, Vec3::ZERO, Vec3::Y], 0.1, 8);
        back.validate().unwrap();
        assert!(back.normals.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn a_rounded_box_fills_its_size_and_becomes_a_ball() {
        let half = [0.5, 1.0, 2.0];
        let mesh = MeshData::rounded_box(half, 0.2, 4);
        check(&mesh);
        for i in 0..3 {
            let most = mesh.positions.iter().map(|p| p[i]).fold(0.0, f32::max);
            assert!((most - half[i]).abs() < 1e-6);
        }
        // No vertex is outside the rounded surface, and none is inside it.
        for p in &mesh.positions {
            let d: Vec<f32> = (0..3)
                .map(|i| (p[i].abs() - (half[i] - 0.2)).max(0.0))
                .collect();
            let d = Vec3::new(d[0], d[1], d[2]).length();
            assert!((d - 0.2).abs() < 1e-5, "{p:?}");
        }
        let ball = MeshData::rounded_box([1.0; 3], 5.0, 8);
        check(&ball);
        assert!(ball
            .positions
            .iter()
            .all(|p| (v3(*p).length() - 1.0).abs() < 1e-5));
        // Without rounding it is the cube, vertex for vertex.
        let plain = MeshData::rounded_box([0.5; 3], 0.0, 4);
        assert!((check(&plain) - 1.0).abs() < 1e-5);
        let cube = MeshData::cube(0.5);
        assert_eq!(plain.indices.len(), cube.indices.len());
        for (p, (n, uv)) in cube
            .positions
            .iter()
            .zip(cube.normals.iter().zip(&cube.uvs))
        {
            let at = (0..24)
                .find(|&k| plain.positions[k] == *p && plain.normals[k] == *n)
                .expect("a cube corner");
            assert_eq!(plain.uvs[at], *uv);
        }
        assert!(MeshData::rounded_box([0.0, 1.0, 1.0], 0.1, 2)
            .validate()
            .is_err());
    }
}
