//! Sight-blocking volumes: the one model of a smoke volume that gameplay's line of sight, bots'
//! perception and VFX's competitive smoke all share (VFX-11).

use crate::{Quat, Vec3, WorldPos};

/// The most sight-blocking volumes that may exist at once (VFX-25): one cap for gameplay's
/// sight and for VFX's smoke composite, which reads at most this many occluders a pixel.
/// Gameplay refuses a spawn past it, so every client draws exactly the smoke that blocks sight.
pub const MAX_LIVE_SIGHT_BLOCKERS: usize = 64;

/// A sight-blocking volume in world space: a uniform medium inside a sphere or an oriented box.
/// Gameplay owns it; VFX draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SightVolume {
    pub centre: WorldPos,
    pub shape: SightShape,
    /// Optical depth along the core line: a sphere's diameter, a box's shortest axis through
    /// its centre. Opacity along a line is 1 − exp(−depth).
    pub core_depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SightShape {
    Sphere {
        radius: f32,
    },
    /// An oriented box. `rotation` is a unit quaternion: a non-unit one scales the box, and
    /// [`SightVolume::is_valid`] refuses it.
    Box {
        half_extents: Vec3,
        rotation: Quat,
    },
}

impl SightShape {
    /// The length of the core line: a sphere's diameter, a box's shortest full axis.
    pub fn core_length(&self) -> f32 {
        match *self {
            SightShape::Sphere { radius } => 2.0 * radius,
            SightShape::Box { half_extents, .. } => {
                2.0 * half_extents.x.min(half_extents.y).min(half_extents.z)
            }
        }
    }
}

/// How far a box's rotation may be from unit length, as |x² + y² + z² + w² − 1|, and still be
/// a valid [`SightVolume`].
pub const SIGHT_ROTATION_TOLERANCE: f32 = 1e-3;

/// The largest size or `core_depth` a valid [`SightVolume`] may have: 100 km. Far past any
/// smoke, and far below where a size squared overflows `f32` (about 1.8e19), so the
/// intersection maths of a valid volume never meets an infinity or NaN.
pub const SIGHT_MAX_SIZE: f32 = 1.0e5;

impl SightVolume {
    /// The one validity rule for a sight-blocking volume, shared by gameplay's spawns, their
    /// replication and VFX (GAME-47): a finite centre, a size and `core_depth` from 0 to
    /// [`SIGHT_MAX_SIZE`], and a box rotation of unit length within
    /// [`SIGHT_ROTATION_TOLERANCE`]. A volume that fails it neither blocks sight nor draws.
    pub fn is_valid(&self) -> bool {
        let c = self.centre.0;
        // NaN fails both comparisons.
        let size_ok = |v: f32| (0.0..=SIGHT_MAX_SIZE).contains(&v);
        let shape_ok = match self.shape {
            SightShape::Sphere { radius } => size_ok(radius),
            SightShape::Box {
                half_extents: h,
                rotation: q,
            } => {
                let len2 = q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w;
                size_ok(h.x)
                    && size_ok(h.y)
                    && size_ok(h.z)
                    && (len2 - 1.0).abs() <= SIGHT_ROTATION_TOLERANCE
            }
        };
        c.x.is_finite()
            && c.y.is_finite()
            && c.z.is_finite()
            && size_ok(self.core_depth)
            && shape_ok
    }

    /// Extinction per metre: `core_depth` over the core line's length; 0 for an empty shape.
    pub fn extinction(&self) -> f32 {
        let core = self.shape.core_length();
        if core > 0.0 && self.core_depth > 0.0 {
            self.core_depth / core
        } else {
            0.0
        }
    }

    /// Optical depth of the segment `from` → `to` inside the volume: extinction × the length of
    /// the segment inside the shape. Uses only + − × ÷ and sqrt, so it is bit-identical on every
    /// target; 0 for a segment that misses. The endpoints are put in a fixed order first, so
    /// `to` → `from` gives the same bits.
    pub fn optical_depth(&self, from: WorldPos, to: WorldPos) -> f32 {
        let extinction = self.extinction();
        if extinction == 0.0 {
            return 0.0;
        }
        let (p, q) = if lex_le(from, to) {
            (from, to)
        } else {
            (to, from)
        };
        let a = p.relative_to(self.centre);
        let b = q.relative_to(self.centre);
        extinction * inside_length(self.shape, a, b)
    }
}

fn lex_le(a: WorldPos, b: WorldPos) -> bool {
    let (a, b) = (a.0, b.0);
    (a.x, a.y, a.z) <= (b.x, b.y, b.z)
}

/// Metres of the segment `a` → `b` (relative to the shape's centre) inside the shape.
fn inside_length(shape: SightShape, a: Vec3, b: Vec3) -> f32 {
    let d = b - a;
    let len2 = d.dot(d);
    if len2 == 0.0 {
        return 0.0;
    }
    let span = match shape {
        SightShape::Sphere { radius } => {
            // |a + t d|² = r²: t² (d·d) + 2t (a·d) + (a·a − r²) = 0.
            let half_b = a.dot(d);
            let c = a.dot(a) - radius * radius;
            let disc = half_b * half_b - len2 * c;
            if disc <= 0.0 {
                return 0.0;
            }
            let root = disc.sqrt();
            Some(((-half_b - root) / len2, (-half_b + root) / len2))
        }
        SightShape::Box {
            half_extents,
            rotation,
        } => {
            let inv = rotation.inverse();
            let a = inv.rotate(a);
            let d = inv.rotate(d);
            let mut t0 = f32::NEG_INFINITY;
            let mut t1 = f32::INFINITY;
            for (o, v, h) in [
                (a.x, d.x, half_extents.x),
                (a.y, d.y, half_extents.y),
                (a.z, d.z, half_extents.z),
            ] {
                if v == 0.0 {
                    if o < -h || o > h {
                        return 0.0;
                    }
                    continue;
                }
                let (mut lo, mut hi) = ((-h - o) / v, (h - o) / v);
                if lo > hi {
                    std::mem::swap(&mut lo, &mut hi);
                }
                t0 = t0.max(lo);
                t1 = t1.min(hi);
            }
            Some((t0, t1))
        }
    };
    let Some((t0, t1)) = span else {
        return 0.0;
    };
    let (t0, t1) = (t0.max(0.0), t1.min(1.0));
    if t1 <= t0 {
        return 0.0;
    }
    (t1 - t0) * len2.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DVec3;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn sphere() -> SightVolume {
        SightVolume {
            centre: at(100.0, 2.0, -50.0),
            shape: SightShape::Sphere { radius: 4.0 },
            core_depth: 3.0,
        }
    }

    #[test]
    fn sight_volume_optical_depth() {
        let s = sphere();
        let close = |a: f32, b: f32| (a - b).abs() <= 1e-5 * b.abs().max(1.0);
        // Through the centre: the core depth.
        let through = s.optical_depth(at(90.0, 2.0, -50.0), at(110.0, 2.0, -50.0));
        assert!(close(through, 3.0), "{through}");
        // Tangent and missing segments.
        assert_eq!(
            s.optical_depth(at(90.0, 6.0, -50.0), at(110.0, 6.0, -50.0)),
            0.0
        );
        assert_eq!(
            s.optical_depth(at(90.0, 9.0, -50.0), at(110.0, 9.0, -50.0)),
            0.0
        );
        assert_eq!(
            s.optical_depth(at(90.0, 2.0, -50.0), at(95.0, 2.0, -50.0)),
            0.0
        );
        // Ending at the centre: half.
        let half = s.optical_depth(at(90.0, 2.0, -50.0), at(100.0, 2.0, -50.0));
        assert!(close(half, 1.5), "{half}");
        // From inside: a camera at the centre looking out.
        let out = s.optical_depth(at(100.0, 2.0, -50.0), at(100.0, 2.0, -20.0));
        assert!(close(out, 1.5), "{out}");
        // Reversed endpoints and repeated calls give the same bits.
        let (p, q) = (at(91.3, 0.7, -52.1), at(108.2, 3.9, -47.4));
        assert_eq!(
            s.optical_depth(p, q).to_bits(),
            s.optical_depth(q, p).to_bits()
        );
        assert_eq!(
            s.optical_depth(p, q).to_bits(),
            s.optical_depth(p, q).to_bits()
        );

        // A box: its shortest axis through the centre gives the core depth.
        let flat = SightVolume {
            centre: at(0.0, 0.0, 0.0),
            shape: SightShape::Box {
                half_extents: Vec3::new(5.0, 1.0, 3.0),
                rotation: Quat::IDENTITY,
            },
            core_depth: 2.0,
        };
        let short = flat.optical_depth(at(0.0, -10.0, 0.0), at(0.0, 10.0, 0.0));
        assert!(close(short, 2.0), "{short}");
        let long = flat.optical_depth(at(-10.0, 0.0, 0.0), at(10.0, 0.0, 0.0));
        assert!(close(long, 10.0), "{long}");
        // A rotated box agrees with the unrotated one in its own frame.
        let rotation = Quat::from_axis_angle(Vec3::new(0.3, 1.0, -0.2).normalize_or_zero(), 0.9);
        let turned = SightVolume {
            shape: SightShape::Box {
                half_extents: Vec3::new(5.0, 1.0, 3.0),
                rotation,
            },
            ..flat
        };
        for (p, q) in [
            (Vec3::new(-7.0, 0.2, 0.5), Vec3::new(6.0, -0.4, 1.0)),
            (Vec3::new(0.0, -3.0, 0.0), Vec3::new(0.5, 3.0, 0.1)),
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(9.0, 0.5, 2.5)),
        ] {
            let local = flat.optical_depth(WorldPos::ORIGIN.offset(p), WorldPos::ORIGIN.offset(q));
            let world = turned.optical_depth(
                WorldPos::ORIGIN.offset(rotation.rotate(p)),
                WorldPos::ORIGIN.offset(rotation.rotate(q)),
            );
            assert!(close(local, world), "{local} vs {world}");
        }
        // A segment parallel to a face and outside it misses.
        assert_eq!(
            flat.optical_depth(at(-9.0, 2.0, 0.0), at(9.0, 2.0, 0.0)),
            0.0
        );
        // An empty volume blocks nothing.
        let empty = SightVolume {
            core_depth: 0.0,
            ..sphere()
        };
        assert_eq!(
            empty.optical_depth(at(90.0, 2.0, -50.0), at(110.0, 2.0, -50.0)),
            0.0
        );
    }
}
