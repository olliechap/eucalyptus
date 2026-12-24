//! Reciprocal avoidance for spheres in the air: ORCA (van den Berg et al. 2011) in three
//! dimensions, written from the paper (NAV-26).
//!
//! Each neighbour gives a plane in velocity space with the velocities that miss it for a while on
//! one side. The velocity chosen is the nearest to the preferred one on the right side of every
//! plane and no faster than the flyer goes, found by Dykstra's alternating projections, which
//! need no memory and settle on a fair compromise when a crush leaves no such velocity.

use euc_math::Vec3;

/// Planes one flyer avoids at most.
pub(crate) const MAX_PLANES: usize = 32;
const ROUNDS: usize = 24;

/// Velocities `v` with `(v - point) . normal >= 0` are allowed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HalfSpace {
    pub point: Vec3,
    pub normal: Vec3,
}

impl HalfSpace {
    fn depth(&self, v: Vec3) -> f32 {
        (self.point - v).dot(self.normal)
    }
}

/// One of the pair seen from the other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Encounter {
    /// Where the neighbour is from here, and how it moves.
    pub to: Vec3,
    pub their_vel: Vec3,
    pub my_vel: Vec3,
    /// Both radii.
    pub radii: f32,
    /// How much of the correction is this flyer's to make, from 0 to 1.
    pub share: f32,
    /// This flyer's id is the lower: parts two in exactly the same place.
    pub first: bool,
}

/// A direction square to `p` that is the opposite one for `-p`, so that two flyers head on to
/// each other turn opposite ways.
fn sideways(p: Vec3) -> Vec3 {
    let side = Vec3::UP.cross(p).normalize_or_zero();
    if side == Vec3::ZERO {
        Vec3::X.cross(p).normalize_or_zero()
    } else {
        side
    }
}

/// The plane that keeps the pair apart for `horizon` seconds, or parts them within `dt` when
/// they overlap.
pub(crate) fn plane(e: &Encounter, horizon: f32, dt: f32) -> HalfSpace {
    let rel = e.my_vel - e.their_vel;
    let gap2 = e.to.dot(e.to);
    let r = e.radii;
    // The nearest way out of the velocities that hit: `normal` outwards, `by` how far.
    let from_ball = |time: f32| {
        let w = rel - e.to * (1.0 / time);
        let len = w.length();
        let normal = if len > 1e-5 {
            w * (1.0 / len)
        } else if gap2 > 1e-10 {
            e.to.normalize_or_zero() * -1.0
        } else {
            Vec3::X * if e.first { -1.0 } else { 1.0 }
        };
        (normal, r / time - len)
    };
    let (normal, by) = if gap2 <= r * r {
        from_ball(dt)
    } else {
        let gap = gap2.sqrt();
        let ahead = e.to * (1.0 / gap);
        let (sin, cos) = (r / gap, (1.0 - r * r / gap2).max(0.0).sqrt());
        let along = rel.dot(ahead);
        let across = rel - ahead * along;
        let off = across.length();
        // Past the ball at the horizon, the cone's side is the nearest edge.
        let ball = e.to * (1.0 / horizon);
        if (rel - ball).dot(ahead) < -sin * (rel - ball).length() {
            from_ball(horizon)
        } else {
            let side = if off > 1e-4 {
                across * (1.0 / off)
            } else {
                sideways(e.to)
            };
            (side * cos - ahead * sin, along * sin - off * cos)
        }
    };
    HalfSpace {
        point: e.my_vel + normal * (by * e.share),
        normal,
    }
}

fn within(v: Vec3, max: f32) -> Vec3 {
    let len = v.length();
    if len > max {
        v * (max / len)
    } else {
        v
    }
}

/// The velocity nearest to `want` that keeps to the planes and to `max_speed`. Planes come
/// nearest neighbour first; when they cannot all be kept, the nearest are kept best.
pub(crate) fn choose(planes: &[HalfSpace], want: Vec3, max_speed: f32) -> Vec3 {
    let planes = &planes[..planes.len().min(MAX_PLANES)];
    let start = within(want, max_speed);
    if planes.iter().all(|p| p.depth(start) <= 0.0) {
        return start;
    }
    let mut v = want;
    let mut owed = [Vec3::ZERO; MAX_PLANES + 1];
    for _ in 0..ROUNDS {
        let before = v;
        let y = v + owed[MAX_PLANES];
        v = within(y, max_speed);
        owed[MAX_PLANES] = y - v;
        for (p, owed) in planes.iter().zip(&mut owed).rev() {
            let y = v + *owed;
            v = y + p.normal * p.depth(y).max(0.0);
            *owed = y - v;
        }
        let moved = v - before;
        if moved.dot(moved) < 1e-8 {
            break;
        }
    }
    let v = within(v, max_speed);
    if v.x.is_finite() && v.y.is_finite() && v.z.is_finite() {
        v
    } else {
        Vec3::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3, by: f32) -> bool {
        (a - b).length() < by
    }

    #[test]
    fn choose_finds_the_nearest_allowed_velocity() {
        let plane = |point, normal| HalfSpace { point, normal };
        let want = Vec3::new(3.0, 0.0, 0.0);
        assert_eq!(choose(&[], want, 2.0), Vec3::new(2.0, 0.0, 0.0));
        // One plane: its projection. Two: their edge. All three: their corner.
        let x = plane(Vec3::X, Vec3::X * -1.0);
        assert!(close(choose(&[x], want, 5.0), Vec3::X, 1e-3));
        let y = plane(Vec3::Y, Vec3::Y);
        assert!(close(
            choose(&[x, y], want, 5.0),
            Vec3::new(1.0, 1.0, 0.0),
            1e-3
        ));
        let s = 0.5f32.sqrt();
        let slant = plane(Vec3::ZERO, Vec3::new(-s, 0.0, s));
        let v = choose(&[x, y, slant], want, 5.0);
        // On the slant z >= x, the nearest to x = 3 has x = z = 1 at the x plane.
        assert!(close(v, Vec3::new(1.0, 1.0, 1.0), 2e-2), "{v:?}");
        // A plane and the speed limit together.
        let v = choose(&[y], Vec3::new(9.0, 0.0, 0.0), 2.0);
        assert!(close(v, Vec3::new(3f32.sqrt(), 1.0, 0.0), 2e-2), "{v:?}");
    }

    #[test]
    fn two_head_on_miss_each_other() {
        for to in [Vec3::X * 6.0, Vec3::Y * 6.0, Vec3::new(3.0, -4.0, 2.0)] {
            let way = to.normalize_or_zero();
            let (a, b) = (way * 4.0, way * -4.0);
            let see = |to, my_vel, their_vel, first| Encounter {
                to,
                my_vel,
                their_vel,
                radii: 1.0,
                share: 0.5,
                first,
            };
            let va = choose(&[plane(&see(to, a, b, true), 2.0, 0.016)], a, 4.0);
            let vb = choose(&[plane(&see(to * -1.0, b, a, false), 2.0, 0.016)], b, 4.0);
            // Closest approach over the horizon is no nearer than their radii.
            let rel = va - vb;
            let t = (to.dot(rel) / rel.dot(rel)).clamp(0.0, 2.0);
            assert!((to - rel * t).length() > 0.98, "{to:?}: {va:?} {vb:?}");
        }
    }

    #[test]
    fn two_in_one_place_part() {
        let e = |first| Encounter {
            to: Vec3::ZERO,
            my_vel: Vec3::ZERO,
            their_vel: Vec3::ZERO,
            radii: 0.8,
            share: 0.5,
            first,
        };
        let a = choose(&[plane(&e(true), 2.0, 0.016)], Vec3::ZERO, 3.0);
        let b = choose(&[plane(&e(false), 2.0, 0.016)], Vec3::ZERO, 3.0);
        assert!(a.x < -1.0 && b.x > 1.0, "{a:?} {b:?}");
    }
}
