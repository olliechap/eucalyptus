//! Coarse surface wetness: how wet, puddled, snowy and muddy the ground of each weather
//! region is (WTHR-07).
//!
//! One value set per region, enough for gameplay grip and AI. Rain wets the ground, then
//! fills puddles; sun, wind, warmth and dry air take the water away again; precipitation
//! below freezing lies as snow and melts when it warms. The camera-centred clipmap and the
//! shelter mask that keeps roofs dry come with WTHR-09; until then every place is open sky.
//!
//! All rates are per game hour and all times game seconds: wetness follows the world clock.

use euc_ecs::Resource;
use euc_math::WorldPos;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::grid::WeatherGrid;
use crate::state::{RegionId, WeatherState};

/// The surface at one place.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct SurfaceSample {
    /// `0..=1`: dry to soaked.
    pub wetness: f32,
    /// `0..=1` of the local puddle capacity.
    pub puddle: f32,
    /// Snow depth in metres.
    pub snow_m: f32,
    /// `0..=1`.
    pub mud: f32,
    /// 0 under a roof, 1 under open sky.
    pub exposure: f32,
}

impl Default for SurfaceSample {
    /// Dry ground under open sky.
    fn default() -> Self {
        Self {
            wetness: 0.0,
            puddle: 0.0,
            snow_m: 0.0,
            mud: 0.0,
            exposure: 1.0,
        }
    }
}

/// What dries the ground besides the weather over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WetnessDrivers {
    /// The sun's elevation in degrees; below the horizon it does not dry.
    pub sun_elevation_deg: f32,
    /// The prevailing wind speed in m/s, before each region's weather scales it.
    pub wind_speed_m_s: f32,
}

impl Default for WetnessDrivers {
    /// A mid-morning sun and a light breeze.
    fn default() -> Self {
        Self {
            sun_elevation_deg: 30.0,
            wind_speed_m_s: 3.0,
        }
    }
}

/// The numbers of the wetness model. The defaults suit a temperate world; a game with other
/// ground (desert sand that drinks rain, a city that pools it) sets its own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[serde(default)]
pub struct WetnessModel {
    /// Millimetres of rain that take dry ground to soaked.
    pub saturation_mm: f32,
    /// Millimetres of water a full puddle holds on top of soaked ground.
    pub puddle_capacity_mm: f32,
    /// Millimetres an hour a puddle loses into the ground, whatever the weather.
    pub puddle_drain_mm_per_h: f32,
    /// Millimetres an hour that evaporate in dry, still, warm (20 °C) air under a high sun.
    pub evaporation_mm_per_h: f32,
    /// The share of that evaporation left with no sun at all (night, or deep shade).
    pub shade_evaporation: f32,
    /// At and below this temperature precipitation falls as snow and lying snow keeps.
    pub snow_below_c: f32,
    /// Metres of snow from one millimetre of precipitation (its water equivalent).
    pub snow_m_per_mm: f32,
    /// The deepest snow lies, in metres.
    pub snow_cap_m: f32,
    /// Millimetres of water equivalent that melt an hour for each degree above `snow_below_c`.
    pub melt_mm_per_h_per_c: f32,
    /// Game hours wet ground takes to turn to mud, and mud to firm up once the ground dries.
    pub mud_rise_h: f32,
    pub mud_fall_h: f32,
}

impl Default for WetnessModel {
    fn default() -> Self {
        Self {
            saturation_mm: 2.0,
            puddle_capacity_mm: 10.0,
            puddle_drain_mm_per_h: 0.5,
            evaporation_mm_per_h: 0.6,
            shade_evaporation: 0.25,
            snow_below_c: 0.5,
            snow_m_per_mm: 0.01,
            snow_cap_m: 1.0,
            melt_mm_per_h_per_c: 0.4,
            mud_rise_h: 2.0,
            mud_fall_h: 12.0,
        }
    }
}

impl WetnessModel {
    /// Millimetres an hour that evaporate under `weather` and `drivers` at `exposure`: more
    /// in dry air, under a high sun, in wind and in warmth; a share of it in shade.
    pub fn evaporation_mm_per_h(
        &self,
        weather: &WeatherState,
        wind_speed_m_s: f32,
        sun_elevation_deg: f32,
        exposure: f32,
    ) -> f32 {
        let sun = if sun_elevation_deg > 0.0 {
            euc_math::det::soft::sin(sun_elevation_deg.min(90.0).to_radians())
        } else {
            0.0
        };
        // Cloud keeps the sun off the ground, and so does a roof.
        let lit = sun * (1.0 - 0.8 * unit(weather.cloud_cover)) * unit(exposure);
        let shade = unit(self.shade_evaporation);
        let sunshine = shade + (1.0 - shade) * lit;
        let dry_air = 1.0 - unit(weather.humidity);
        let wind = 1.0 + finite(wind_speed_m_s).clamp(0.0, 40.0) / 6.0;
        let warmth = ((finite(weather.temperature_c) + 5.0) / 25.0).clamp(0.05, 2.0);
        (self.evaporation_mm_per_h * dry_air * sunshine * wind * warmth).max(0.0)
    }

    /// The surface after `dt_s` game seconds of `weather`. `surface.exposure` scales what
    /// falls on it and how much sun reaches it. Pure; every output is in range whatever the
    /// input.
    pub fn step(
        &self,
        surface: SurfaceSample,
        weather: &WeatherState,
        wind_speed_m_s: f32,
        sun_elevation_deg: f32,
        dt_s: f32,
    ) -> SurfaceSample {
        let exposure = unit(surface.exposure);
        let hours = if dt_s.is_finite() && dt_s > 0.0 {
            dt_s / 3600.0
        } else {
            return SurfaceSample {
                exposure,
                ..clean(surface, self.snow_cap_m)
            };
        };
        let saturation = self.saturation_mm.max(1e-3);
        let capacity = self.puddle_capacity_mm.max(1e-3);
        let surface = clean(surface, self.snow_cap_m);
        // Work in millimetres of water: on the ground (soak, then puddle) and lying as snow.
        let mut water = surface.wetness * saturation + surface.puddle * capacity;
        let per_mm = self.snow_m_per_mm.max(1e-6);
        let mut snow_mm = surface.snow_m / per_mm;
        let temperature = finite(weather.temperature_c);
        let fall = finite(weather.precip_mm_per_h).max(0.0) * exposure * hours;
        if temperature <= self.snow_below_c {
            snow_mm += fall;
        } else {
            water += fall;
            // Lying snow melts into the ground: faster the warmer it is.
            let melt =
                (self.melt_mm_per_h_per_c.max(0.0) * (temperature - self.snow_below_c) * hours)
                    .min(snow_mm);
            snow_mm -= melt;
            water += melt;
        }
        // Water leaves by evaporation everywhere and, from puddles, into the ground.
        let evaporation =
            self.evaporation_mm_per_h(weather, wind_speed_m_s, sun_elevation_deg, exposure) * hours;
        let pooled = (water - saturation).max(0.0);
        let drain = (self.puddle_drain_mm_per_h.max(0.0) * hours).min(pooled);
        water = (water - drain - evaporation).clamp(0.0, saturation + capacity);
        let wetness = (water / saturation).min(1.0);
        let puddle = ((water - saturation) / capacity).clamp(0.0, 1.0);
        // Mud follows soaked ground slowly, and firms up more slowly still.
        let target = wetness * (0.6 + 0.4 * puddle);
        let time = if target > surface.mud {
            self.mud_rise_h
        } else {
            self.mud_fall_h
        };
        let toward = if time > 0.0 {
            (hours / time).min(1.0)
        } else {
            1.0
        };
        SurfaceSample {
            wetness,
            puddle,
            snow_m: (snow_mm * per_mm).clamp(0.0, self.snow_cap_m.max(0.0)),
            mud: unit(surface.mud + (target - surface.mud) * toward),
            exposure,
        }
    }
}

/// The world's surface wetness: one [`SurfaceSample`] per weather region. A resource; the
/// plugin updates it each tick from the [`WeatherGrid`].
#[derive(Clone, Debug, Default)]
pub struct SurfaceWetness {
    model: WetnessModel,
    cells: Vec<SurfaceSample>,
    /// The grid's layout at the newest update, for sampling by position.
    origin_x_m: f64,
    origin_z_m: f64,
    cell_m: f64,
    width: u32,
    height: u32,
    /// The game time the cells are integrated to.
    at_s: f64,
    started: bool,
}

impl Resource for SurfaceWetness {}

/// The least game seconds between two integrations. Calls closer together than this wait, so
/// a 1:1 clock integrates once a second (the region rate), not every tick.
pub const WETNESS_STEP_MIN_S: f64 = 1.0;
/// The longest single integration step, in game seconds: a longer stretch is split.
pub const WETNESS_STEP_MAX_S: f64 = 300.0;
/// A stretch longer than this (the clock was set, not ticked) is not integrated at all.
pub const WETNESS_CATCH_UP_LIMIT_S: f64 = 7.0 * 86_400.0;

impl SurfaceWetness {
    /// Dry ground with `model`'s numbers.
    pub fn new(model: WetnessModel) -> Self {
        Self {
            model,
            ..Self::default()
        }
    }

    pub fn model(&self) -> &WetnessModel {
        &self.model
    }

    /// The game time the surface is integrated to.
    pub fn at_s(&self) -> f64 {
        self.at_s
    }

    /// Brings every region's surface up to the grid's time, under the grid's weather as it
    /// is now. The first call, a grid of another size, a clock that went back, and a jump of
    /// more than [`WETNESS_CATCH_UP_LIMIT_S`] only move the time; a grid of another size
    /// also starts dry.
    pub fn update(&mut self, grid: &WeatherGrid, drivers: WetnessDrivers) {
        let desc = grid.desc();
        let count = grid.region_count() as usize;
        if self.cells.len() != count || self.width != desc.width {
            self.cells.clear();
            self.cells.resize(count, SurfaceSample::default());
            self.started = false;
        }
        self.origin_x_m = desc.origin_x_m;
        self.origin_z_m = desc.origin_z_m;
        self.cell_m = f64::from(desc.cell_m);
        self.width = desc.width;
        self.height = desc.height;
        let now = grid.now_s();
        let elapsed = now - self.at_s;
        if !self.started || elapsed < 0.0 || elapsed > WETNESS_CATCH_UP_LIMIT_S {
            self.at_s = now;
            self.started = true;
            return;
        }
        if elapsed < WETNESS_STEP_MIN_S {
            return;
        }
        let steps = (elapsed / WETNESS_STEP_MAX_S).ceil().max(1.0);
        let dt = (elapsed / steps) as f32;
        for (index, cell) in self.cells.iter_mut().enumerate() {
            let id = RegionId(index as u32);
            let Some(weather) = grid.region_state(id) else {
                continue;
            };
            let wind =
                drivers.wind_speed_m_s * grid.region_wind(id).map_or(1.0, |(speed, _)| speed);
            for _ in 0..steps as u32 {
                *cell = self
                    .model
                    .step(*cell, &weather, wind, drivers.sun_elevation_deg, dt);
            }
        }
        self.at_s = now;
    }

    /// A region's surface. `None` before the first update or for an id outside the grid.
    pub fn region(&self, id: RegionId) -> Option<SurfaceSample> {
        self.cells.get(id.0 as usize).copied()
    }

    /// Sets a region's surface (server, editor or a loaded save). Values are cleaned; an id
    /// outside the grid is ignored.
    pub fn set_region(&mut self, id: RegionId, surface: SurfaceSample) {
        if let Some(cell) = self.cells.get_mut(id.0 as usize) {
            *cell = SurfaceSample {
                exposure: unit(surface.exposure),
                ..clean(surface, self.model.snow_cap_m)
            };
        }
    }

    /// The surface at `pos`. Until the clipmap (WTHR-09) this is [`Self::sample_coarse`].
    pub fn sample(&self, pos: WorldPos) -> SurfaceSample {
        self.sample_coarse(pos)
    }

    /// The surface at `pos` from the per-region values alone, blended between the four
    /// nearest region centres like the weather. Server and gameplay; needs no clipmap. Dry
    /// open ground before the first update.
    pub fn sample_coarse(&self, pos: WorldPos) -> SurfaceSample {
        if self.cells.is_empty() || self.width == 0 || self.height == 0 {
            return SurfaceSample::default();
        }
        let axis = |value: f64, origin: f64, count: u32| {
            let cells = if value.is_finite() {
                (value - origin) / self.cell_m
            } else {
                0.0
            };
            let c = (cells - 0.5).clamp(0.0, f64::from(count - 1));
            let lo = (c.floor() as u32).min(count - 1);
            let hi = (lo + 1).min(count - 1);
            (lo, hi, (c - f64::from(lo)) as f32)
        };
        let (x0, x1, tx) = axis(pos.0.x, self.origin_x_m, self.width);
        let (z0, z1, tz) = axis(pos.0.z, self.origin_z_m, self.height);
        let cell = |x: u32, z: u32| self.cells[(z * self.width + x) as usize];
        let (a, b, c, d) = (cell(x0, z0), cell(x1, z0), cell(x0, z1), cell(x1, z1));
        let mix = |get: fn(&SurfaceSample) -> f32| {
            let top = get(&a) + (get(&b) - get(&a)) * tx;
            let bottom = get(&c) + (get(&d) - get(&c)) * tx;
            top + (bottom - top) * tz
        };
        SurfaceSample {
            wetness: mix(|s| s.wetness),
            puddle: mix(|s| s.puddle),
            snow_m: mix(|s| s.snow_m),
            mud: mix(|s| s.mud),
            exposure: mix(|s| s.exposure),
        }
    }
}

/// `surface` with every value finite and in range and no puddle on ground that is not soaked;
/// exposure is left to the caller.
fn clean(surface: SurfaceSample, snow_cap_m: f32) -> SurfaceSample {
    let wetness = unit(surface.wetness);
    SurfaceSample {
        wetness,
        // A puddle stands only on soaked ground.
        puddle: if wetness >= 1.0 {
            unit(surface.puddle)
        } else {
            0.0
        },
        snow_m: finite(surface.snow_m).clamp(0.0, snow_cap_m.max(0.0)),
        mud: unit(surface.mud),
        exposure: surface.exposure,
    }
}

fn unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn finite(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}
