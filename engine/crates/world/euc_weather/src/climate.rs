//! Climate profiles: what weather a place gets, by season and time of day (WTHR-03).

use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::clock::{Season, SeasonState};
use crate::state::{finite_or, WeatherKind};
use crate::EnvError;

/// The [`ClimateProfile`] format this build reads.
pub const CLIMATE_PROFILE_VERSION: u16 = 1;
/// How many hour buckets a day has in a [`SeasonTable`]: three hours each.
pub const HOUR_BUCKETS: usize = 8;

/// 24 samples, index = hour of the world clock. Linear between hours, wrapping at midnight.
/// Population profiles use the same type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct Curve24h {
    pub samples: [f32; 24],
}

impl Curve24h {
    /// The same value all day.
    pub const fn constant(value: f32) -> Self {
        Self {
            samples: [value; 24],
        }
    }

    /// A day that is `low` at `coldest_hour`, `high` twelve hours later, and a cosine between.
    pub fn day_night(low: f32, high: f32, coldest_hour: f32) -> Self {
        let mut samples = [0.0; 24];
        for (hour, sample) in samples.iter_mut().enumerate() {
            let phase = (hour as f32 - coldest_hour) / 24.0 * core::f32::consts::TAU;
            let unit = 0.5 - 0.5 * euc_math::det::soft::cos(phase);
            *sample = low + (high - low) * unit;
        }
        Self { samples }
    }

    /// The value at `hour` (`[0, 24)`; other values wrap, a non-finite one reads as 0).
    pub fn sample(&self, hour: f32) -> f32 {
        let hour = finite_or(hour, 0.0).rem_euclid(24.0);
        let index = (hour as usize).min(23);
        let t = hour - index as f32;
        let (a, b) = (self.samples[index], self.samples[(index + 1) % 24]);
        a + (b - a) * t
    }
}

/// Eight compass bins, clockwise from north (N, NE, E, SE, S, SW, W, NW): the direction the
/// wind blows *from*, how fast it blows from there, and how often.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct WindRose {
    pub speed_m_s: [f32; 8],
    pub weight: [f32; 8],
}

/// Weather kind weights: `weights[season][hour bucket][kind]`, the seasons in
/// [`Season::ALL`] order, eight three-hour buckets from midnight, the kinds in
/// [`WeatherKind::ALL`] order. A row need not sum to 1; a kind with weight 0 never happens in
/// that season and bucket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct SeasonTable {
    pub weights: [[[f32; WeatherKind::COUNT]; HOUR_BUCKETS]; 4],
}

impl SeasonTable {
    /// The same row in every season and bucket.
    pub const fn uniform(row: [f32; WeatherKind::COUNT]) -> Self {
        Self {
            weights: [[row; HOUR_BUCKETS]; 4],
        }
    }

    /// One row per season, the same all day.
    pub const fn by_season(rows: [[f32; WeatherKind::COUNT]; 4]) -> Self {
        Self {
            weights: [
                [rows[0]; HOUR_BUCKETS],
                [rows[1]; HOUR_BUCKETS],
                [rows[2]; HOUR_BUCKETS],
                [rows[3]; HOUR_BUCKETS],
            ],
        }
    }

    /// The weights for `season` at `hour`.
    pub fn row(&self, season: Season, hour: f32) -> &[f32; WeatherKind::COUNT] {
        let bucket = ((finite_or(hour, 0.0).rem_euclid(24.0) / 3.0) as usize).min(HOUR_BUCKETS - 1);
        &self.weights[season.index()][bucket]
    }
}

/// The climate of one authored region set. Stored as RON (`.mclimate`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[serde(default)]
pub struct ClimateProfile {
    pub version: u16,
    pub name: String,
    /// Where the climate is, for the sun's path when the game's settings do not say.
    pub latitude_deg: f32,
    pub longitude_deg: f32,
    /// Weather kind weights by season and hour bucket.
    pub probabilities: SeasonTable,
    /// Air temperature through the day, before the season's offset and the weather's.
    pub temperature_c: Curve24h,
    /// Added to `temperature_c` in each season, in [`Season::ALL`] order.
    pub season_temperature_offset_c: [f32; 4],
    /// Relative humidity through the day, `0..=1`, before the weather's own.
    pub humidity: Curve24h,
    pub wind_rose: WindRose,
    /// The least and most game seconds a region keeps a weather kind before it may change.
    pub dwell_min_s: f32,
    pub dwell_max_s: f32,
}

impl Default for ClimateProfile {
    fn default() -> Self {
        Self::temperate()
    }
}

impl ClimateProfile {
    /// A mild mid-latitude climate: mostly fair, showers in spring and autumn, summer
    /// storms, winter snow, morning fog. The engine's default and its test fixture; a game
    /// ships its own.
    pub fn temperate() -> Self {
        //             Clear Cloudy Overc Rain Storm Fog  Snow Sand
        let spring = [4.0, 3.0, 2.0, 2.0, 0.3, 0.4, 0.1, 0.0];
        let summer = [6.0, 3.0, 1.0, 1.0, 0.8, 0.1, 0.0, 0.0];
        let autumn = [3.0, 3.0, 3.0, 2.5, 0.3, 0.8, 0.1, 0.0];
        let winter = [3.0, 3.0, 3.0, 1.0, 0.0, 0.8, 2.0, 0.0];
        let mut probabilities = SeasonTable::by_season([spring, summer, autumn, winter]);
        // Fog belongs to the night and the early morning: none from 09:00 to 18:00.
        for season in &mut probabilities.weights {
            for bucket in &mut season[3..6] {
                bucket[WeatherKind::Fog.index()] = 0.0;
            }
        }
        Self {
            version: CLIMATE_PROFILE_VERSION,
            name: "temperate".into(),
            latitude_deg: 45.0,
            longitude_deg: 0.0,
            probabilities,
            temperature_c: Curve24h::day_night(8.0, 18.0, 4.0),
            season_temperature_offset_c: [0.0, 8.0, 0.0, -10.0],
            humidity: Curve24h::day_night(0.75, 0.45, 15.0),
            wind_rose: WindRose {
                // Westerlies: most often and strongest from the west and south-west.
                speed_m_s: [3.0, 3.0, 2.5, 2.5, 3.5, 5.0, 6.0, 4.0],
                weight: [0.5, 0.5, 0.5, 0.5, 1.0, 2.5, 3.0, 1.5],
            },
            dwell_min_s: 2.0 * 3600.0,
            dwell_max_s: 6.0 * 3600.0,
        }
    }

    /// Parses a profile and checks it.
    pub fn from_ron(text: &str) -> Result<Self, EnvError> {
        let profile: Self =
            euc_reflect::from_ron(text).map_err(|err| EnvError::Parse(err.to_string()))?;
        profile.validate()?;
        Ok(profile)
    }

    /// The profile as RON.
    pub fn to_ron(&self) -> Result<String, EnvError> {
        euc_reflect::to_ron(self).map_err(|err| EnvError::Parse(err.to_string()))
    }

    /// Checks the version and every range.
    pub fn validate(&self) -> Result<(), EnvError> {
        if self.version > CLIMATE_PROFILE_VERSION {
            return Err(EnvError::BadVersion(self.version));
        }
        let bad = |why: &str| Err(EnvError::BadClimate(why.into()));
        if !(-90.0..=90.0).contains(&self.latitude_deg)
            || !(-180.0..=180.0).contains(&self.longitude_deg)
        {
            return bad("latitude must be in -90..=90 and longitude in -180..=180");
        }
        for season in &self.probabilities.weights {
            for row in season {
                if row.iter().any(|w| !w.is_finite() || *w < 0.0) {
                    return bad("weather weights must be finite and not negative");
                }
                if row.iter().sum::<f32>() <= 0.0 {
                    return bad("every season and hour bucket needs a weather kind with weight");
                }
            }
        }
        if self
            .temperature_c
            .samples
            .iter()
            .chain(&self.season_temperature_offset_c)
            .any(|t| !t.is_finite() || t.abs() > 100.0)
        {
            return bad("temperatures must be finite and within ±100 °C");
        }
        if self
            .humidity
            .samples
            .iter()
            .any(|h| !(0.0..=1.0).contains(h))
        {
            return bad("humidity must be in 0..=1");
        }
        let rose = &self.wind_rose;
        if rose
            .speed_m_s
            .iter()
            .chain(&rose.weight)
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            return bad("wind rose speeds and weights must be finite and not negative");
        }
        if rose.weight.iter().sum::<f32>() <= 0.0 {
            return bad("the wind rose needs a direction with weight");
        }
        if !(self.dwell_min_s.is_finite() && self.dwell_max_s.is_finite())
            || self.dwell_min_s < 60.0
            || self.dwell_max_s < self.dwell_min_s
        {
            return bad("dwell times must be finite, at least 60 s, and min not above max");
        }
        Ok(())
    }

    /// Air temperature at `hour` in `season`, before the weather's own offset.
    pub fn base_temperature_c(&self, season: Season, hour: f32) -> f32 {
        self.temperature_c.sample(hour) + self.season_temperature_offset_c[season.index()]
    }

    /// Air temperature at `hour` in the season `s` is in, before the weather's own offset,
    /// with the season's offset lerped toward the next season's by `s.blend` (WTHR-15), so it
    /// has no jump at a season's start. At blend 0 it is [`Self::base_temperature_c`] to the
    /// bit.
    pub fn seasonal_temperature_c(&self, s: &SeasonState, hour: f32) -> f32 {
        let blend = finite_or(s.blend, 0.0).clamp(0.0, 1.0);
        if blend == 0.0 {
            return self.base_temperature_c(s.season, hour);
        }
        let from = self.season_temperature_offset_c[s.season.index()];
        let to = self.season_temperature_offset_c[s.next.index()];
        self.temperature_c.sample(hour) + (from + (to - from) * blend)
    }

    /// The chance of each kind following `from` in `season` at `hour`: the table's weights
    /// over the kinds `from` [leads to](WeatherKind::leads_to), normalised to sum to 1. When
    /// none of those has weight, the weather stays as it is.
    pub fn transition_row(
        &self,
        season: Season,
        hour: f32,
        from: WeatherKind,
    ) -> [f32; WeatherKind::COUNT] {
        let weights = self.probabilities.row(season, hour);
        let mut row = [0.0f32; WeatherKind::COUNT];
        let mut total = 0.0f32;
        for kind in WeatherKind::ALL {
            if from.leads_to(kind) {
                let w = weights[kind.index()].max(0.0);
                row[kind.index()] = w;
                total += w;
            }
        }
        if total > 0.0 {
            for p in &mut row {
                *p /= total;
            }
        } else {
            row = [0.0; WeatherKind::COUNT];
            row[from.index()] = 1.0;
        }
        row
    }
}

/// The kind at the point `u` (`[0, 1)`) of a row of weights; `fallback` when no weight is
/// positive.
pub(crate) fn pick(row: &[f32; WeatherKind::COUNT], u: f32, fallback: WeatherKind) -> WeatherKind {
    let total: f32 = row.iter().map(|w| w.max(0.0)).sum();
    if total.is_nan() || total <= 0.0 {
        return fallback;
    }
    let mut at = u.clamp(0.0, 1.0) * total;
    let mut last = fallback;
    for kind in WeatherKind::ALL {
        let w = row[kind.index()].max(0.0);
        if w > 0.0 {
            if at < w {
                return kind;
            }
            at -= w;
            last = kind;
        }
    }
    last
}
