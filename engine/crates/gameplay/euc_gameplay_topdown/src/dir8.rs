use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI};

use euc_math::Vec2;
use serde::{Deserialize, Serialize};

/// tan 22.5°: the slope between a cardinal facing and a diagonal one.
const TAN_22_5: f32 = 0.414_213_57;

/// Eight facings, clockwise on screen from east (y down: `S` is +y).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Dir8 {
    E,
    SE,
    S,
    SW,
    W,
    NW,
    N,
    NE,
}

impl Dir8 {
    /// E first, clockwise.
    pub const ALL: [Dir8; 8] = [
        Dir8::E,
        Dir8::SE,
        Dir8::S,
        Dir8::SW,
        Dir8::W,
        Dir8::NW,
        Dir8::N,
        Dir8::NE,
    ];

    /// The nearest facing, by comparisons against tan 22.5° (no `atan2`); `None` for zero or a
    /// vector that is not finite. A vector exactly on a boundary goes to the cardinal.
    pub fn from_vector(v: Vec2) -> Option<Dir8> {
        if !v.x.is_finite() || !v.y.is_finite() || (v.x == 0.0 && v.y == 0.0) {
            return None;
        }
        let (ax, ay) = (v.x.abs(), v.y.abs());
        Some(if ay <= ax * TAN_22_5 {
            if v.x > 0.0 {
                Dir8::E
            } else {
                Dir8::W
            }
        } else if ax <= ay * TAN_22_5 {
            if v.y > 0.0 {
                Dir8::S
            } else {
                Dir8::N
            }
        } else {
            match (v.x > 0.0, v.y > 0.0) {
                (true, true) => Dir8::SE,
                (false, true) => Dir8::SW,
                (false, false) => Dir8::NW,
                (true, false) => Dir8::NE,
            }
        })
    }

    /// The facing nearest a heading in radians from +x toward +y (any finite angle), through
    /// `det::{sin, cos}`; a heading that is not finite gives `E`.
    pub fn from_heading(angle: f32) -> Dir8 {
        if !angle.is_finite() {
            return Dir8::E;
        }
        let v = Vec2::new(euc_math::det::cos(angle), euc_math::det::sin(angle));
        Dir8::from_vector(v).unwrap_or(Dir8::E)
    }

    /// Unit length.
    pub fn vector(self) -> Vec2 {
        let d = FRAC_1_SQRT_2;
        match self {
            Dir8::E => Vec2::new(1.0, 0.0),
            Dir8::SE => Vec2::new(d, d),
            Dir8::S => Vec2::new(0.0, 1.0),
            Dir8::SW => Vec2::new(-d, d),
            Dir8::W => Vec2::new(-1.0, 0.0),
            Dir8::NW => Vec2::new(-d, -d),
            Dir8::N => Vec2::new(0.0, -1.0),
            Dir8::NE => Vec2::new(d, -d),
        }
    }

    /// E 0, S π/2, W π, N -π/2: radians from +x toward +y, in (-π, π].
    pub fn heading(self) -> f32 {
        match self {
            Dir8::E => 0.0,
            Dir8::SE => FRAC_PI_4,
            Dir8::S => FRAC_PI_2,
            Dir8::SW => 3.0 * FRAC_PI_4,
            Dir8::W => PI,
            Dir8::NW => -3.0 * FRAC_PI_4,
            Dir8::N => -FRAC_PI_2,
            Dir8::NE => -FRAC_PI_4,
        }
    }
}
