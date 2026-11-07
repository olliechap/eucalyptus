//! Splines with arc-length parameterisation (module spec item 13): centripetal Catmull-Rom
//! (Yuksel et al. 2011) and cubic Bézier curves over `Vec3`, optionally anchored at a
//! [`WorldPos`], for camera rails, roads and lanes.
//!
//! Each segment is stored as a cubic polynomial. [`Spline::new`] builds an arc-length table of
//! 32 samples per segment with 5-point Gauss-Legendre quadrature, and rotation-minimising frames
//! (double reflection, Wang et al. 2008) at the same samples; evaluation never allocates.
//! Hermite and uniform B-splines, closed curves and closest-point queries are still to do.

use std::fmt;

use crate::{Quat, Transform, Vec3, WorldPos};

/// Arc-length samples per segment.
const SAMPLES: usize = 32;

/// 5-point Gauss-Legendre nodes and weights on [−1, 1].
const GAUSS: [(f32, f32); 5] = [
    (0.0, 0.568_888_9),
    (-0.538_469_3, 0.478_628_67),
    (0.538_469_3, 0.478_628_67),
    (-0.906_179_85, 0.236_926_88),
    (0.906_179_85, 0.236_926_88),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplineKind {
    /// Passes through every point. The ends are extended by mirroring their neighbours.
    CatmullRomCentripetal,
    /// Cubic Bézier segments: points 0, 3, 6, ... are on the curve and the two points between
    /// each pair are its handles, so it takes 3n + 1 points.
    Bezier,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MathError {
    TooFewPoints {
        kind: SplineKind,
        needed: usize,
        got: usize,
    },
    /// A Bézier spline's point count is not 3n + 1.
    BadPointCount {
        got: usize,
    },
    NonFinite(&'static str),
    /// Two neighbouring Catmull-Rom points are the same, so the segment between has no length.
    RepeatedPoint {
        index: usize,
    },
    /// `poisson_disc`'s background grid would need more cells than `max` for its bounds and
    /// distance.
    GridTooLarge {
        cells: u64,
        max: usize,
    },
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MathError::TooFewPoints { kind, needed, got } => {
                write!(
                    f,
                    "spline of kind {kind:?} needs at least {needed} points, got {got}"
                )
            }
            MathError::BadPointCount { got } => {
                write!(f, "a Bézier spline takes 3n + 1 points, got {got}")
            }
            MathError::NonFinite(what) => write!(f, "non-finite input: {what}"),
            MathError::RepeatedPoint { index } => {
                write!(f, "spline points {index} and {} are the same", index + 1)
            }
            MathError::GridTooLarge { cells, max } => {
                write!(f, "a Poisson-disc grid of {cells} cells is more than {max}")
            }
        }
    }
}

impl std::error::Error for MathError {}

/// A curve through or near its control points, parameterised by `t` in [0, 1] over the whole
/// curve or by distance along it in metres.
#[derive(Clone, Debug)]
pub struct Spline {
    kind: SplineKind,
    anchor: WorldPos,
    /// Per segment, `a + b·u + c·u² + d·u³` for `u` in [0, 1].
    segments: Vec<[Vec3; 4]>,
    /// Arc length at each table sample, `segments.len() * SAMPLES + 1` of them from 0.
    lengths: Vec<f32>,
    /// The rotation-minimising normal at each table sample.
    normals: Vec<Vec3>,
}

impl Spline {
    /// `points` are relative to the world origin; see [`with_anchor`](Self::with_anchor).
    pub fn new(kind: SplineKind, points: Vec<Vec3>) -> Result<Self, MathError> {
        if points
            .iter()
            .any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()))
        {
            return Err(MathError::NonFinite("spline point"));
        }
        let segments = match kind {
            SplineKind::CatmullRomCentripetal => catmull_rom(&points)?,
            SplineKind::Bezier => bezier(&points)?,
        };
        let mut spline = Self {
            kind,
            anchor: WorldPos::ORIGIN,
            segments,
            lengths: Vec::new(),
            normals: Vec::new(),
        };
        spline.build_tables();
        Ok(spline)
    }

    /// The same curve with its points relative to `anchor`, for curves kilometres from the
    /// origin.
    pub fn with_anchor(mut self, anchor: WorldPos) -> Self {
        self.anchor = anchor;
        self
    }

    pub fn kind(&self) -> SplineKind {
        self.kind
    }

    pub fn anchor(&self) -> WorldPos {
        self.anchor
    }

    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    /// Position at `t` in [0, 1] (clamped), relative to the anchor. `t` is not uniform in
    /// distance; use [`t_at_distance`](Self::t_at_distance) for that.
    pub fn sample(&self, t: f32) -> Vec3 {
        let (segment, u) = self.locate(t);
        eval(&self.segments[segment], u)
    }

    /// The world position at `t`.
    pub fn sample_world(&self, t: f32) -> WorldPos {
        self.anchor.offset(self.sample(t))
    }

    /// Unit direction of travel at `t`.
    pub fn tangent(&self, t: f32) -> Vec3 {
        let (segment, u) = self.locate(t);
        derivative(&self.segments[segment], u).normalize_or_zero()
    }

    /// Length of the whole curve in metres.
    pub fn length(&self) -> f32 {
        *self.lengths.last().expect("a spline has a segment")
    }

    /// The `t` that lies `d` metres along the curve, `d` clamped to [0, length].
    pub fn t_at_distance(&self, d: f32) -> f32 {
        let (segment, u) = self.segment_at_distance(d);
        (segment as f32 + u) / self.segments.len() as f32
    }

    /// Position, and a rotation-minimising frame, `d` metres along the curve. The frame's
    /// forward (−Z) is the tangent and its up (+Y) is the transported normal, so it does not
    /// twist the way a Frenet frame does on a helix or a straight.
    pub fn frame_at_distance(&self, d: f32) -> Transform {
        let (segment, u) = self.segment_at_distance(d);
        let coeffs = &self.segments[segment];
        let position = eval(coeffs, u);
        let tangent = derivative(coeffs, u).normalize_or_zero();
        // Carry the table frame before this point the short way to it.
        let sample = ((u * SAMPLES as f32) as usize).min(SAMPLES - 1);
        let index = segment * SAMPLES + sample;
        let from_u = sample as f32 / SAMPLES as f32;
        let from = eval(coeffs, from_u);
        let from_tangent = derivative(coeffs, from_u).normalize_or_zero();
        let normal = reflect_frame(from, from_tangent, self.normals[index], position, tangent);
        Transform {
            translation: position,
            rotation: rotation_from(tangent, normal),
            scale: Vec3::ONE,
        }
    }

    /// The segment and its `u` for a whole-curve `t`.
    fn locate(&self, t: f32) -> (usize, f32) {
        let count = self.segments.len();
        let scaled = t.clamp(0.0, 1.0) * count as f32;
        let segment = (scaled as usize).min(count - 1);
        (segment, scaled - segment as f32)
    }

    fn segment_at_distance(&self, d: f32) -> (usize, f32) {
        let d = d.clamp(0.0, self.length());
        // The last table sample at or before `d`.
        let index = self
            .lengths
            .partition_point(|&length| length <= d)
            .saturating_sub(1)
            .min(self.lengths.len() - 2);
        let (segment, sample) = (index / SAMPLES, index % SAMPLES);
        let coeffs = &self.segments[segment];
        let (start, end) = (self.lengths[index], self.lengths[index + 1]);
        let step = 1.0 / SAMPLES as f32;
        let u0 = sample as f32 * step;
        let mut u = if end > start {
            u0 + step * (d - start) / (end - start)
        } else {
            u0
        };
        // One Newton step on the exact arc length from the sample.
        let speed = derivative(coeffs, u).length();
        if speed > f32::EPSILON {
            let error = start + arc_length(coeffs, u0, u) - d;
            u = (u - error / speed).clamp(u0, u0 + step);
        }
        (segment, u)
    }

    fn build_tables(&mut self) {
        let samples = self.segments.len() * SAMPLES;
        self.lengths = Vec::with_capacity(samples + 1);
        self.normals = Vec::with_capacity(samples + 1);
        let mut total = 0.0;
        self.lengths.push(0.0);
        let first = &self.segments[0];
        let mut position = eval(first, 0.0);
        let mut tangent = derivative(first, 0.0).normalize_or_zero();
        self.normals.push(initial_normal(tangent));
        let step = 1.0 / SAMPLES as f32;
        for coeffs in &self.segments {
            for sample in 0..SAMPLES {
                let (u0, u1) = (sample as f32 * step, (sample + 1) as f32 * step);
                total += arc_length(coeffs, u0, u1);
                self.lengths.push(total);
                let next = eval(coeffs, u1);
                let next_tangent = derivative(coeffs, u1).normalize_or_zero();
                let normal = *self.normals.last().expect("pushed above");
                self.normals
                    .push(reflect_frame(position, tangent, normal, next, next_tangent));
                (position, tangent) = (next, next_tangent);
            }
        }
    }
}

fn eval([a, b, c, d]: &[Vec3; 4], u: f32) -> Vec3 {
    *a + (*b + (*c + *d * u) * u) * u
}

fn derivative([_, b, c, d]: &[Vec3; 4], u: f32) -> Vec3 {
    *b + (*c * 2.0 + *d * (3.0 * u)) * u
}

/// Arc length of one segment from `u0` to `u1`, by 5-point Gauss-Legendre.
fn arc_length(coeffs: &[Vec3; 4], u0: f32, u1: f32) -> f32 {
    let (mid, half) = ((u0 + u1) * 0.5, (u1 - u0) * 0.5);
    GAUSS
        .iter()
        .map(|(x, w)| w * derivative(coeffs, mid + half * x).length())
        .sum::<f32>()
        * half
}

/// A normal for the first frame: world up, unless the curve starts nearly vertical.
fn initial_normal(tangent: Vec3) -> Vec3 {
    let up = if tangent.dot(Vec3::UP).abs() > 0.99 {
        Vec3::X
    } else {
        Vec3::UP
    };
    (up - tangent * up.dot(tangent)).normalize_or_zero()
}

/// The double-reflection step: the normal at `(x0, t0)` carried to `(x1, t1)`.
fn reflect_frame(x0: Vec3, t0: Vec3, r0: Vec3, x1: Vec3, t1: Vec3) -> Vec3 {
    let v1 = x1 - x0;
    let c1 = v1.dot(v1);
    if c1 <= f32::EPSILON * f32::EPSILON {
        return (r0 - t1 * r0.dot(t1)).normalize_or_zero();
    }
    let r_l = r0 - v1 * (2.0 / c1 * v1.dot(r0));
    let t_l = t0 - v1 * (2.0 / c1 * v1.dot(t0));
    let v2 = t1 - t_l;
    let c2 = v2.dot(v2);
    let r1 = if c2 <= f32::EPSILON {
        r_l
    } else {
        r_l - v2 * (2.0 / c2 * v2.dot(r_l))
    };
    // Re-orthogonalise against rounding drift over long curves.
    (r1 - t1 * r1.dot(t1)).normalize_or_zero()
}

/// The rotation that takes −Z to `forward` and +Y to `up` (orthonormal).
fn rotation_from(forward: Vec3, up: Vec3) -> Quat {
    let z = forward * -1.0;
    let x = up.cross(z);
    let y = z.cross(x);
    // Shepperd's method on the matrix with columns x, y, z.
    let trace = x.x + y.y + z.z;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        Quat {
            w: 0.25 * s,
            x: (y.z - z.y) / s,
            y: (z.x - x.z) / s,
            z: (x.y - y.x) / s,
        }
    } else if x.x > y.y && x.x > z.z {
        let s = (1.0 + x.x - y.y - z.z).sqrt() * 2.0;
        Quat {
            w: (y.z - z.y) / s,
            x: 0.25 * s,
            y: (y.x + x.y) / s,
            z: (z.x + x.z) / s,
        }
    } else if y.y > z.z {
        let s = (1.0 + y.y - x.x - z.z).sqrt() * 2.0;
        Quat {
            w: (z.x - x.z) / s,
            x: (y.x + x.y) / s,
            y: 0.25 * s,
            z: (z.y + y.z) / s,
        }
    } else {
        let s = (1.0 + z.z - x.x - y.y).sqrt() * 2.0;
        Quat {
            w: (x.y - y.x) / s,
            x: (z.x + x.z) / s,
            y: (z.y + y.z) / s,
            z: 0.25 * s,
        }
    };
    let n = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    Quat {
        x: q.x / n,
        y: q.y / n,
        z: q.z / n,
        w: q.w / n,
    }
}

/// Centripetal Catmull-Rom through every point, as Hermite segments (Yuksel et al. 2011).
fn catmull_rom(points: &[Vec3]) -> Result<Vec<[Vec3; 4]>, MathError> {
    if points.len() < 2 {
        return Err(MathError::TooFewPoints {
            kind: SplineKind::CatmullRomCentripetal,
            needed: 2,
            got: points.len(),
        });
    }
    if let Some(index) = points.windows(2).position(|pair| pair[0] == pair[1]) {
        return Err(MathError::RepeatedPoint { index });
    }
    let n = points.len();
    let at = |i: isize| -> Vec3 {
        if i < 0 {
            points[0] * 2.0 - points[1]
        } else if i as usize >= n {
            points[n - 1] * 2.0 - points[n - 2]
        } else {
            points[i as usize]
        }
    };
    let knot = |a: Vec3, b: Vec3| (b - a).length().sqrt();
    let mut segments = Vec::with_capacity(n - 1);
    for i in 0..n as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let (d0, d1, d2) = (knot(p0, p1), knot(p1, p2), knot(p2, p3));
        let m1 =
            ((p1 - p0) * (1.0 / d0) - (p2 - p0) * (1.0 / (d0 + d1)) + (p2 - p1) * (1.0 / d1)) * d1;
        let m2 =
            ((p2 - p1) * (1.0 / d1) - (p3 - p1) * (1.0 / (d1 + d2)) + (p3 - p2) * (1.0 / d2)) * d1;
        segments.push([
            p1,
            m1,
            (p2 - p1) * 3.0 - m1 * 2.0 - m2,
            (p1 - p2) * 2.0 + m1 + m2,
        ]);
    }
    Ok(segments)
}

fn bezier(points: &[Vec3]) -> Result<Vec<[Vec3; 4]>, MathError> {
    if points.len() < 4 {
        return Err(MathError::TooFewPoints {
            kind: SplineKind::Bezier,
            needed: 4,
            got: points.len(),
        });
    }
    if !(points.len() - 1).is_multiple_of(3) {
        return Err(MathError::BadPointCount { got: points.len() });
    }
    Ok(points
        .windows(4)
        .step_by(3)
        .map(|w| {
            let [p0, p1, p2, p3] = [w[0], w[1], w[2], w[3]];
            [
                p0,
                (p1 - p0) * 3.0,
                (p0 - p1 * 2.0 + p2) * 3.0,
                p3 - p0 + (p1 - p2) * 3.0,
            ]
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DVec3;

    fn close(a: Vec3, b: Vec3, tolerance: f32) -> bool {
        (a - b).length() <= tolerance
    }

    /// A helix of radius 10 m rising 4 m a turn, three turns through 25 points.
    fn helix() -> Vec<Vec3> {
        (0..=24)
            .map(|n| {
                let angle = n as f32 * std::f32::consts::FRAC_PI_4;
                Vec3::new(10.0 * angle.cos(), n as f32 * 0.5, 10.0 * angle.sin())
            })
            .collect()
    }

    fn road() -> Vec<Vec3> {
        vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(30.0, 1.0, 5.0),
            Vec3::new(55.0, 4.0, -20.0),
            Vec3::new(60.0, 2.0, -70.0),
            Vec3::new(100.0, 0.0, -90.0),
        ]
    }

    /// Polyline length and cumulative lengths over `n` uniform steps of `t`.
    fn dense(spline: &Spline, n: usize) -> Vec<(f32, f64)> {
        let mut out = vec![(0.0, 0.0)];
        let mut last = spline.sample(0.0);
        let mut total = 0.0_f64;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let p = spline.sample(t);
            total += f64::from((p - last).length());
            out.push((t, total));
            last = p;
        }
        out
    }

    #[test]
    fn arc_length_error_under_point_one_percent() {
        for (kind, points) in [
            (SplineKind::CatmullRomCentripetal, road()),
            (SplineKind::CatmullRomCentripetal, helix()),
            (
                SplineKind::Bezier,
                vec![
                    Vec3::ZERO,
                    Vec3::new(0.0, 0.0, -40.0),
                    Vec3::new(40.0, 0.0, -40.0),
                    Vec3::new(40.0, 10.0, 0.0),
                    Vec3::new(40.0, 20.0, 40.0),
                    Vec3::new(-20.0, 0.0, 10.0),
                    Vec3::new(-5.0, 0.0, 0.0),
                ],
            ),
        ] {
            let spline = Spline::new(kind, points).unwrap();
            let reference = dense(&spline, 200_000);
            let total = reference.last().unwrap().1 as f32;
            let error = (spline.length() - total).abs() / total;
            assert!(
                error < 0.001,
                "{kind:?}: length {} vs {total}",
                spline.length()
            );
            // Walking by distance lands where the dense polyline says that distance is.
            for &(t, along) in reference.iter().step_by(9_973) {
                let found = spline.sample(spline.t_at_distance(along as f32));
                let want = spline.sample(t);
                assert!(
                    close(found, want, total * 0.001),
                    "{kind:?} at {along} m: {found:?} vs {want:?}"
                );
            }
        }
    }

    #[test]
    fn catmull_rom_passes_through_its_points() {
        let points = road();
        let spline = Spline::new(SplineKind::CatmullRomCentripetal, points.clone()).unwrap();
        assert_eq!(spline.segment_count(), points.len() - 1);
        for (n, point) in points.iter().enumerate() {
            let t = n as f32 / (points.len() - 1) as f32;
            assert!(close(spline.sample(t), *point, 1e-4), "point {n}");
        }
    }

    #[test]
    fn bezier_hits_endpoints() {
        let points = vec![
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(5.0, 2.0, 3.0),
            Vec3::new(5.0, 8.0, 3.0),
            Vec3::new(9.0, 8.0, -1.0),
        ];
        let spline = Spline::new(SplineKind::Bezier, points.clone()).unwrap();
        assert!(close(spline.sample(0.0), points[0], 1e-6));
        assert!(close(spline.sample(1.0), points[3], 1e-5));
        // The end tangents point along the handles.
        assert!(close(spline.tangent(0.0), Vec3::X, 1e-6));
        let out = (points[3] - points[2]).normalize_or_zero();
        assert!(close(spline.tangent(1.0), out, 1e-5));
    }

    #[test]
    fn frames_are_continuous() {
        let spline = Spline::new(SplineKind::CatmullRomCentripetal, helix()).unwrap();
        let steps = 4_000;
        let mut last: Option<Transform> = None;
        for i in 0..=steps {
            let d = spline.length() * i as f32 / steps as f32;
            let frame = spline.frame_at_distance(d);
            assert!(frame.rotation.is_normalized());
            let forward = frame.rotation.rotate(Vec3::FORWARD);
            let up = frame.rotation.rotate(Vec3::UP);
            let tangent = spline.tangent(spline.t_at_distance(d));
            assert!(
                close(forward, tangent, 1e-3),
                "forward is the tangent at {d}"
            );
            assert!(up.dot(forward).abs() < 1e-3);
            if let Some(last) = last {
                let last_up = last.rotation.rotate(Vec3::UP);
                // Steps are about 5 cm on a 10 m radius: the up vector turns by well under 1°.
                assert!(
                    up.dot(last_up) > 0.9998,
                    "no flip at {d}: {}",
                    up.dot(last_up)
                );
            }
            last = Some(frame);
        }
        // A rotation-minimising frame turns against a helix's Frenet frame at its torsion,
        // c / (r² + c²) with c the rise per radian: up starts along the binormal (nearly +Y)
        // and has turned by torsion × length at the end.
        let (r, c) = (10.0_f32, 0.5 / std::f32::consts::FRAC_PI_4);
        let binormal_y = r / (r * r + c * c).sqrt();
        let turned = c / (r * r + c * c) * spline.length();
        let start = spline.frame_at_distance(0.0).rotation.rotate(Vec3::UP);
        let end = spline
            .frame_at_distance(spline.length())
            .rotation
            .rotate(Vec3::UP);
        assert!((start.y - binormal_y).abs() < 0.01, "start {start:?}");
        assert!(
            (end.y - binormal_y * turned.cos()).abs() < 0.05,
            "end {end:?}, expected y {}",
            binormal_y * turned.cos()
        );
    }

    #[test]
    fn anchored_splines_sample_in_world_space() {
        let anchor = WorldPos(DVec3::new(250_000.0, 0.0, -1_000_000.0));
        let spline = Spline::new(SplineKind::CatmullRomCentripetal, road())
            .unwrap()
            .with_anchor(anchor);
        let world = spline.sample_world(1.0);
        assert_eq!(world, anchor.offset(Vec3::new(100.0, 0.0, -90.0)));
    }

    #[test]
    fn bad_inputs_are_refused() {
        let one = vec![Vec3::ZERO];
        assert_eq!(
            Spline::new(SplineKind::CatmullRomCentripetal, one).unwrap_err(),
            MathError::TooFewPoints {
                kind: SplineKind::CatmullRomCentripetal,
                needed: 2,
                got: 1
            }
        );
        let five = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z, Vec3::ONE];
        assert_eq!(
            Spline::new(SplineKind::Bezier, five).unwrap_err(),
            MathError::BadPointCount { got: 5 }
        );
        let repeated = vec![Vec3::ZERO, Vec3::X, Vec3::X];
        assert_eq!(
            Spline::new(SplineKind::CatmullRomCentripetal, repeated).unwrap_err(),
            MathError::RepeatedPoint { index: 1 }
        );
        let nan = vec![Vec3::ZERO, Vec3::new(f32::NAN, 0.0, 0.0)];
        assert!(Spline::new(SplineKind::CatmullRomCentripetal, nan).is_err());
    }
}
