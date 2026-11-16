//! Weather values: what the sky is doing at one place (WTHR-03).

use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// One weather region of the grid: `z * width + x`.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub struct RegionId(pub u32);

/// A weather type.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub enum WeatherKind {
    Clear,
    Cloudy,
    Overcast,
    Rain,
    Storm,
    Fog,
    Snow,
    Sandstorm,
}

impl WeatherKind {
    /// How many kinds there are: the width of a climate table's row.
    pub const COUNT: usize = 8;
    /// Every kind, in table order.
    pub const ALL: [WeatherKind; Self::COUNT] = [
        WeatherKind::Clear,
        WeatherKind::Cloudy,
        WeatherKind::Overcast,
        WeatherKind::Rain,
        WeatherKind::Storm,
        WeatherKind::Fog,
        WeatherKind::Snow,
        WeatherKind::Sandstorm,
    ];

    /// The kind's column in a climate table.
    pub fn index(self) -> usize {
        self as usize
    }

    /// Whether weather may change from `self` straight to `next`. Weather moves between
    /// neighbouring kinds, so a clear sky clouds over before it rains and a storm is never one
    /// step from clear. Every kind may stay as it is; the relation is symmetric.
    pub fn leads_to(self, next: WeatherKind) -> bool {
        use WeatherKind::*;
        if self == next {
            return true;
        }
        let (a, b) = if self.index() < next.index() {
            (self, next)
        } else {
            (next, self)
        };
        matches!(
            (a, b),
            (Clear, Cloudy)
                | (Clear, Fog)
                | (Clear, Sandstorm)
                | (Cloudy, Overcast)
                | (Cloudy, Fog)
                | (Cloudy, Sandstorm)
                | (Overcast, Rain)
                | (Overcast, Fog)
                | (Overcast, Snow)
                | (Rain, Storm)
                | (Rain, Snow)
        )
    }

    /// How much this kind moves the temperature from the climate's curve, in °C at full
    /// intensity.
    pub fn temperature_offset_c(self) -> f32 {
        match self {
            WeatherKind::Clear => 0.0,
            WeatherKind::Cloudy => -0.5,
            WeatherKind::Overcast => -1.5,
            WeatherKind::Rain => -3.0,
            WeatherKind::Storm => -5.0,
            WeatherKind::Fog => -1.0,
            WeatherKind::Snow => -4.0,
            WeatherKind::Sandstorm => 2.0,
        }
    }

    /// How the mean wind speed under this kind compares with the climate's, at full
    /// intensity: a storm blows at more than twice it, fog sits in still air.
    pub fn wind_factor(self) -> f32 {
        match self {
            WeatherKind::Clear => 1.0,
            WeatherKind::Cloudy => 1.1,
            WeatherKind::Overcast => 1.2,
            WeatherKind::Rain => 1.4,
            WeatherKind::Storm => 2.2,
            WeatherKind::Fog => 0.4,
            WeatherKind::Snow => 1.1,
            WeatherKind::Sandstorm => 2.5,
        }
    }

    /// How the gusts and turbulence under this kind compare with the wind profile's, at full
    /// intensity.
    pub fn gust_factor(self) -> f32 {
        match self {
            WeatherKind::Clear => 1.0,
            WeatherKind::Cloudy => 1.1,
            WeatherKind::Overcast => 1.2,
            WeatherKind::Rain => 1.5,
            WeatherKind::Storm => 2.5,
            WeatherKind::Fog => 0.5,
            WeatherKind::Snow => 1.2,
            WeatherKind::Sandstorm => 2.0,
        }
    }

    /// How much this kind raises the humidity over the climate's curve at full intensity.
    pub fn humidity_offset(self) -> f32 {
        match self {
            WeatherKind::Clear => 0.0,
            WeatherKind::Cloudy => 0.05,
            WeatherKind::Overcast => 0.15,
            WeatherKind::Rain => 0.35,
            WeatherKind::Storm => 0.4,
            WeatherKind::Fog => 0.45,
            WeatherKind::Snow => 0.25,
            WeatherKind::Sandstorm => -0.3,
        }
    }
}

/// The weather at one place. Gameplay state: `fog_density` is what players see through, not a
/// graphics quality setting.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct WeatherState {
    pub kind: WeatherKind,
    /// How strong the kind is, `0..=1`.
    pub intensity: f32,
    /// Share of the sky covered, `0..=1`.
    pub cloud_cover: f32,
    /// Rain, or snow as its water equivalent, in millimetres an hour.
    pub precip_mm_per_h: f32,
    /// `0..=1`: fog, or the dust of a sandstorm.
    pub fog_density: f32,
    pub temperature_c: f32,
    /// Relative humidity, `0..=1`.
    pub humidity: f32,
    /// Lightning strikes a minute over the region.
    pub lightning_per_min: f32,
}

impl Default for WeatherState {
    /// A clear, mild day.
    fn default() -> Self {
        Self::of_kind(WeatherKind::Clear, 0.0, 15.0, 0.5)
    }
}

impl WeatherState {
    /// What `kind` looks like at `intensity` (clamped to `0..=1`), given the temperature and
    /// humidity the climate has without it. The kind's own offsets are added, scaled by the
    /// intensity; snow never reads above freezing.
    pub fn of_kind(
        kind: WeatherKind,
        intensity: f32,
        base_temperature_c: f32,
        base_humidity: f32,
    ) -> Self {
        let i = clean_unit(intensity);
        // (cloud at 0, cloud at 1, precip at 1, fog at 1, lightning at 1)
        let (cloud0, cloud1, precip, fog, lightning) = match kind {
            WeatherKind::Clear => (0.0, 0.15, 0.0, 0.0, 0.0),
            WeatherKind::Cloudy => (0.3, 0.7, 0.0, 0.0, 0.0),
            WeatherKind::Overcast => (0.85, 1.0, 0.0, 0.05, 0.0),
            WeatherKind::Rain => (0.8, 1.0, 12.0, 0.15, 0.0),
            WeatherKind::Storm => (0.95, 1.0, 40.0, 0.25, 6.0),
            WeatherKind::Fog => (0.4, 0.8, 0.0, 0.9, 0.0),
            WeatherKind::Snow => (0.85, 1.0, 4.0, 0.3, 0.0),
            WeatherKind::Sandstorm => (0.1, 0.3, 0.0, 0.95, 0.0),
        };
        let mut temperature = finite_or(base_temperature_c, 15.0) + kind.temperature_offset_c() * i;
        if kind == WeatherKind::Snow {
            temperature = temperature.min(0.0);
        }
        Self {
            kind,
            intensity: i,
            cloud_cover: cloud0 + (cloud1 - cloud0) * i,
            precip_mm_per_h: precip * i,
            fog_density: fog * i,
            temperature_c: temperature,
            humidity: clean_unit(finite_or(base_humidity, 0.5) + kind.humidity_offset() * i),
            lightning_per_min: lightning * i,
        }
    }

    /// The state with every value finite and in range: unit values clamped to `0..=1`, rates
    /// not negative, a non-finite value replaced by the default's.
    pub fn cleaned(&self) -> Self {
        Self {
            kind: self.kind,
            intensity: clean_unit(self.intensity),
            cloud_cover: clean_unit(self.cloud_cover),
            precip_mm_per_h: finite_or(self.precip_mm_per_h, 0.0).max(0.0),
            fog_density: clean_unit(self.fog_density),
            temperature_c: finite_or(self.temperature_c, 15.0).clamp(-100.0, 100.0),
            humidity: clean_unit(self.humidity),
            lightning_per_min: finite_or(self.lightning_per_min, 0.0).max(0.0),
        }
    }

    /// `self` moved toward `other` by `t` (`0..=1`). Numbers blend; the kind is the nearer
    /// side's, `other`'s from the half-way point.
    pub fn lerp(&self, other: &WeatherState, t: f32) -> Self {
        let t = clean_unit(t);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            kind: if t < 0.5 { self.kind } else { other.kind },
            intensity: mix(self.intensity, other.intensity),
            cloud_cover: mix(self.cloud_cover, other.cloud_cover),
            precip_mm_per_h: mix(self.precip_mm_per_h, other.precip_mm_per_h),
            fog_density: mix(self.fog_density, other.fog_density),
            temperature_c: mix(self.temperature_c, other.temperature_c),
            humidity: mix(self.humidity, other.humidity),
            lightning_per_min: mix(self.lightning_per_min, other.lightning_per_min),
        }
    }

    /// The weighted mean of `parts`, in order. Numbers blend by weight; the kind is that of
    /// the heaviest part, the earliest on a tie. Weights that are not positive are skipped; if
    /// none is left the result is the first part's state, or the default with no parts.
    pub fn blend(parts: &[(WeatherState, f32)]) -> Self {
        let mut total = 0.0f32;
        let mut heaviest: Option<(f32, WeatherKind)> = None;
        let mut sum = [0.0f32; 7];
        for (state, weight) in parts {
            let w = *weight;
            if !(w.is_finite() && w > 0.0) {
                continue;
            }
            total += w;
            if heaviest.is_none_or(|(best, _)| w > best) {
                heaviest = Some((w, state.kind));
            }
            let values = [
                state.intensity,
                state.cloud_cover,
                state.precip_mm_per_h,
                state.fog_density,
                state.temperature_c,
                state.humidity,
                state.lightning_per_min,
            ];
            for (acc, value) in sum.iter_mut().zip(values) {
                *acc += value * w;
            }
        }
        let Some((_, kind)) = heaviest else {
            return parts.first().map(|(state, _)| *state).unwrap_or_default();
        };
        Self {
            kind,
            intensity: sum[0] / total,
            cloud_cover: sum[1] / total,
            precip_mm_per_h: sum[2] / total,
            fog_density: sum[3] / total,
            temperature_c: sum[4] / total,
            humidity: sum[5] / total,
            lightning_per_min: sum[6] / total,
        }
    }
}

pub(crate) fn clean_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub(crate) fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}
