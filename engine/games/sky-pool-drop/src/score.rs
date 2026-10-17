//! The deck's score out of ten: line, speed and tilt.

use mer_math::{Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::scene::Piece;
use crate::tuning::Score;

/// The pool's centre line, along its long side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoolLine {
    /// True when the long side runs along x.
    pub along_x: bool,
    /// The line's position across the pool (z when `along_x`).
    pub centre: f64,
    pub half_width: f64,
    /// Top of the water.
    pub surface_y: f64,
}

impl PoolLine {
    /// The centre line of a water box.
    pub fn from_piece(water: &Piece) -> Option<Self> {
        let (min, max) = water.box_bounds()?;
        let (dx, dz) = (max.0.x - min.0.x, max.0.z - min.0.z);
        let along_x = dx >= dz;
        Some(Self {
            along_x,
            centre: if along_x {
                (min.0.z + max.0.z) * 0.5
            } else {
                (min.0.x + max.0.x) * 0.5
            },
            half_width: if along_x { dz * 0.5 } else { dx * 0.5 },
            surface_y: max.0.y,
        })
    }

    /// Distance of `p` from the centre line, metres.
    pub fn offset(&self, p: WorldPos) -> f64 {
        let across = if self.along_x { p.0.z } else { p.0.x };
        (across - self.centre).abs()
    }
}

/// A water landing's score and why.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScoreCard {
    /// Out of ten, to one decimal.
    pub score: f32,
    pub line_loss: f32,
    pub speed_loss: f32,
    pub tilt_loss: f32,
    /// 9.5 and up shows as a ten.
    pub ten: bool,
    pub offset_m: f32,
    pub speed_m_s: f32,
    pub tilt_deg: f32,
}

impl ScoreCard {
    /// The number the card shows: 10 for a ten, else the score.
    pub fn shown(&self) -> f32 {
        if self.ten {
            10.0
        } else {
            self.score
        }
    }
}

/// Scores an entry at `at` with `velocity` and a lean of `tilt_deg`.
pub fn score_landing(
    at: WorldPos,
    velocity: Vec3,
    tilt_deg: f32,
    pool: &PoolLine,
    s: &Score,
) -> ScoreCard {
    let ratio = |v: f32, full: f32| {
        if full > 0.0 {
            (v / full).clamp(0.0, 1.0)
        } else {
            1.0
        }
    };
    let offset = pool.offset(at) as f32;
    let speed = Vec3::new(velocity.x, 0.0, velocity.z).length();
    let tilt = tilt_deg.abs();
    let line_loss = s.line_loss * ratio(offset, pool.half_width as f32);
    let speed_loss = s.speed_loss * ratio(speed, s.speed_full_m_s);
    let tilt_loss = s.tilt_loss * ratio(tilt, s.tilt_full_deg);
    let raw = (s.out_of - line_loss - speed_loss - tilt_loss).max(0.0);
    let score = (raw * 10.0).round() / 10.0;
    ScoreCard {
        score,
        line_loss,
        speed_loss,
        tilt_loss,
        ten: score >= s.ten_at,
        offset_m: offset,
        speed_m_s: speed,
        tilt_deg: tilt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{pos, SceneFile, SKELETON_ROW};

    fn pool() -> PoolLine {
        let scene = SceneFile::from_ron(SKELETON_ROW).unwrap();
        PoolLine::from_piece(scene.piece("pool.water").unwrap()).unwrap()
    }

    #[test]
    fn the_pool_line_runs_down_the_long_side() {
        let p = pool();
        assert!(p.along_x);
        assert_eq!((p.centre, p.half_width), (0.0, 2.5));
        assert!((p.surface_y - 127.7).abs() < 1e-9);
    }

    #[test]
    fn scoring_cases() {
        let s = Score::default();
        let p = pool();
        let still = Vec3::ZERO;
        // A clean entry on the line is a ten.
        let clean = score_landing(pos([32.0, 127.7, 0.0]), still, 0.0, &p, &s);
        assert_eq!(clean.score, 10.0);
        assert!(clean.ten);
        // Halfway to the edge loses 2; 3.5 m/s loses 1.5; 15 degrees loses 1.
        let mixed = score_landing(
            pos([30.0, 127.7, 1.25]),
            Vec3::new(3.5, -20.0, 0.0),
            15.0,
            &p,
            &s,
        );
        assert!((mixed.line_loss - 2.0).abs() < 1e-5);
        assert!((mixed.speed_loss - 1.5).abs() < 1e-5);
        assert!((mixed.tilt_loss - 1.0).abs() < 1e-5);
        assert_eq!(mixed.score, 5.5);
        assert!(!mixed.ten);
        // Losses stop at their full marks: the floor is 0.
        let worst = score_landing(
            pos([26.5, 127.7, -2.4 - 5.0]),
            Vec3::new(9.0, -30.0, 9.0),
            80.0,
            &p,
            &s,
        );
        assert_eq!(worst.score, 0.0);
        // 9.5 shows as a ten; 9.4 does not. Vertical speed does not count.
        let near = score_landing(pos([32.0, 127.7, 0.3125]), still, 0.0, &p, &s);
        assert_eq!(near.score, 9.5);
        assert!(near.ten && near.shown() == 10.0);
        let below = score_landing(
            pos([32.0, 127.7, 0.0]),
            Vec3::new(0.0, -40.0, 1.4),
            0.0,
            &p,
            &s,
        );
        assert_eq!(below.score, 9.4);
        assert!(!below.ten && below.shown() == 9.4);
    }
}
