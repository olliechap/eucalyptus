//! Each round's wind: a `mer_weather::WindField` built from the mechanics table, plus the gust
//! schedule's gusts (raised by `content/scripts/wind.mgraph`) as the field's gust boost.

use mer_math::{Vec3, WorldPos};
use mer_weather::{EnvError, WindField, WindProfile};

use crate::round::Round;
use crate::tuning::Tuning;

/// The wind profile for `round`: the shared height profile, scaled so the mean at the round's
/// walk height is the table's base speed.
pub fn round_profile(tuning: &Tuning, round: Round, seed: u64) -> Result<WindProfile, EnvError> {
    let rw = tuning.rounds_wind()[round.index()];
    let shape = WindField::new(WindProfile {
        height_profile: tuning.wind.height_profile.clone(),
        ..WindProfile::default()
    })?;
    let walk = round.spec().walk_height as f32;
    let factor = shape.height_factor(walk).max(1e-3);
    let (s, c) = rw.toward_deg.to_radians().sin_cos();
    let profile = WindProfile {
        direction_xz: [c, s],
        speed_m_s: rw.base_m_s / factor,
        reference_height_m: walk,
        height_profile: tuning.wind.height_profile.clone(),
        gust_strength: tuning.wind.noise_gust,
        turbulence_strength: tuning.wind.noise_turbulence,
        seed: seed ^ (round.index() as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15),
        ..WindProfile::default()
    };
    profile.validate()?;
    Ok(profile)
}

pub fn round_field(tuning: &Tuning, round: Round, seed: u64) -> Result<WindField, EnvError> {
    WindField::new(round_profile(tuning, round, seed)?)
}

/// One scheduled gust: the whistle at `warn_s`, the push from `start_s`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gust {
    pub warn_s: f64,
    pub start_s: f64,
    /// Peak, as a share of the mean speed.
    pub level: f32,
}

/// What changed this tick, for sound and the view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GustNews {
    /// A gust was scheduled: the whistle starts now.
    pub warned: bool,
    /// A gust started pushing.
    pub started: bool,
}

/// The gusts raised by the schedule.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gusts {
    gusts: Vec<Gust>,
    news: GustNews,
}

impl Gusts {
    /// Schedules a gust of `level` that pushes after the warning.
    pub fn raise(&mut self, now_s: f64, level: f32, tuning: &Tuning) {
        let level = if level.is_finite() {
            level.max(0.0)
        } else {
            0.0
        };
        self.gusts.push(Gust {
            warn_s: now_s,
            start_s: now_s + f64::from(tuning.wind.gust_warning_s),
            level,
        });
        self.news.warned = true;
    }

    pub fn clear(&mut self) {
        self.gusts.clear();
        self.news = GustNews::default();
    }

    fn length(tuning: &Tuning) -> f64 {
        let w = &tuning.wind;
        f64::from(w.gust_rise_s + w.gust_hold_s + w.gust_fall_s)
    }

    /// The gust boost at `now_s`: rise, hold, fall.
    pub fn boost(&self, now_s: f64, tuning: &Tuning) -> f32 {
        let w = &tuning.wind;
        let mut total = 0.0f32;
        for g in &self.gusts {
            let t = (now_s - g.start_s) as f32;
            if t < 0.0 {
                continue;
            }
            let k = if t < w.gust_rise_s {
                t / w.gust_rise_s.max(1e-3)
            } else if t < w.gust_rise_s + w.gust_hold_s {
                1.0
            } else {
                let f = t - w.gust_rise_s - w.gust_hold_s;
                (1.0 - f / w.gust_fall_s.max(1e-3)).max(0.0)
            };
            total = total.max(g.level * k);
        }
        total
    }

    /// Advances to `now_s` and applies the boost to `field`. Returns what happened.
    pub fn update(
        &mut self,
        now_s: f64,
        prev_s: f64,
        field: &mut WindField,
        tuning: &Tuning,
    ) -> GustNews {
        let mut news = std::mem::take(&mut self.news);
        news.started |= self
            .gusts
            .iter()
            .any(|g| g.start_s > prev_s && g.start_s <= now_s);
        let end = Self::length(tuning);
        self.gusts.retain(|g| now_s - g.start_s <= end);
        field.set_gust_boost(self.boost(now_s, tuning));
        news
    }

    /// Seconds until the next gust pushes, if one is warned.
    pub fn next_push_in(&self, now_s: f64) -> Option<f32> {
        self.gusts
            .iter()
            .filter(|g| g.start_s > now_s)
            .map(|g| (g.start_s - now_s) as f32)
            .reduce(f32::min)
    }
}

/// Wind at a point, with altitude from the street.
pub fn wind_at(field: &WindField, p: WorldPos, t_s: f64) -> Vec3 {
    field.sample(p, p.0.y.max(0.0) as f32, t_s).velocity_m_s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::pos;

    #[test]
    fn each_round_has_its_base_wind_at_the_walk() {
        let t = Tuning::default();
        for round in Round::ALL {
            let field = round_field(&t, round, 7).unwrap();
            let walk = round.spec().walk_height as f32;
            let want = t.rounds_wind()[round.index()].base_m_s;
            assert!((field.mean_speed_at(walk) - want).abs() < 1e-3, "{round:?}");
        }
        let field = round_field(&t, Round::TierTwo, 7).unwrap();
        assert!(field.direction().z < -0.99);
    }

    #[test]
    fn gusts_warn_then_push_then_fade() {
        let t = Tuning::default();
        let mut field = round_field(&t, Round::TierThree, 1).unwrap();
        let mut gusts = Gusts::default();
        gusts.raise(10.0, 0.6, &t);
        let n = gusts.update(10.0, 9.99, &mut field, &t);
        assert!(n.warned && !n.started);
        assert_eq!(field.gust_boost(), 0.0);
        assert!((gusts.next_push_in(10.0).unwrap() - 0.5).abs() < 1e-6);
        let n = gusts.update(10.5, 10.4, &mut field, &t);
        assert!(n.started);
        gusts.update(12.0, 11.9, &mut field, &t);
        assert!((field.gust_boost() - 0.6).abs() < 1e-6);
        let calm = wind_at(&field, pos([20.0, 171.0, 0.0]), 12.0).length();
        gusts.update(14.0, 13.9, &mut field, &t);
        assert_eq!(field.gust_boost(), 0.0);
        let after = wind_at(&field, pos([20.0, 171.0, 0.0]), 12.0).length();
        assert!(calm > after * 1.4, "{calm} vs {after}");
    }
}
