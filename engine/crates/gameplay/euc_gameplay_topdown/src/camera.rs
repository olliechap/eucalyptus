use euc_math::Vec2;

/// Works in any unit: metres for a top-down view, or screen pixels for a projected (isometric)
/// view, with `center`, `dead_zone`, `view`, `bounds` and the target all in that unit.
///
/// Cosmetic: steps on the frame clock, never the tick, and nothing reads it back into
/// simulation. Setting `center` directly is a cut (after a respawn or teleport).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FollowCamera2d {
    pub center: Vec2,
    /// Half size, metres, of the box the target moves in without the camera following.
    pub dead_zone: Vec2,
    /// Exponential smoothing rate a second; 0 snaps.
    pub smoothing: f32,
    /// The view's size in metres, and the map's bounds the view stays inside.
    pub view: Vec2,
    pub bounds: Option<(Vec2, Vec2)>,
}

impl FollowCamera2d {
    /// `target` is the position as presented: interpolated by the caller between the last two
    /// ticks with `TickClock::alpha`. The raw tick position judders when frames outnumber
    /// ticks. A `dt` that is not positive and finite changes nothing.
    pub fn update(&mut self, target: Vec2, dt: f64) {
        if !(dt > 0.0 && dt.is_finite()) || !target.x.is_finite() || !target.y.is_finite() {
            return;
        }
        let follow = |center: f32, target: f32, zone: f32| {
            let zone = if zone.is_finite() { zone.abs() } else { 0.0 };
            let off = target - center;
            if off > zone {
                center + off - zone
            } else if off < -zone {
                center + off + zone
            } else {
                center
            }
        };
        let wanted = Vec2::new(
            follow(self.center.x, target.x, self.dead_zone.x),
            follow(self.center.y, target.y, self.dead_zone.y),
        );
        // Frame clock and cosmetic, so the platform's `exp` is fine here.
        let t = if self.smoothing.is_finite() && self.smoothing > 0.0 {
            (1.0 - euc_math::det::exp_f64(-f64::from(self.smoothing) * dt)) as f32
        } else {
            1.0
        };
        self.center = self.center.lerp(wanted, t);
        if let Some((lo, hi)) = self.bounds {
            let fit = |c: f32, lo: f32, hi: f32, view: f32| {
                let half = view.abs() * 0.5;
                if hi - lo <= 2.0 * half {
                    (lo + hi) * 0.5
                } else {
                    c.clamp(lo + half, hi - half)
                }
            };
            self.center = Vec2::new(
                fit(self.center.x, lo.x, hi.x, self.view.x),
                fit(self.center.y, lo.y, hi.y, self.view.y),
            );
        }
    }

    /// The view's top-left corner in whole pixels, for the canvas (floored, also below zero).
    pub fn origin_px(&self, pixels_per_metre: f32) -> [i32; 2] {
        world_to_px(self.center - self.view * 0.5, pixels_per_metre)
    }
}

/// A world position in whole pixels by the same floor rule as `origin_px`, so sprites,
/// particles and the camera snap alike.
pub fn world_to_px(pos: Vec2, pixels_per_metre: f32) -> [i32; 2] {
    [
        (pos.x * pixels_per_metre).floor() as i32,
        (pos.y * pixels_per_metre).floor() as i32,
    ]
}
