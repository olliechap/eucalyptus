//! Coarse surface wetness: how wet, puddled, snowy and muddy the ground of each weather
//! region is (WTHR-07).
//!
//! One value set per region, enough for gameplay grip and AI. Rain wets the ground, then
//! fills puddles; sun, wind, warmth and dry air take the water away again; precipitation
//! below freezing lies as snow and melts when it warms.
//!
//! Shelter (WTHR-09): within a region the weather is the same everywhere, so two spots differ
//! only by how much sky they see. Each region also keeps the surface at the four
//! [`EXPOSURE_CLASSES`] (the coarse value is exposure 1), stepped round-robin a slice of regions
//! a tick at `env.wetness_hz`; [`SurfaceWetness::sample_sheltered`] reads a spot's exposure and
//! puddle capacity from the [`ShelterMap`] and interpolates between the classes.
//!
//! All rates are per game hour and all times game seconds: wetness follows the world clock.

use euc_ecs::Resource;
use euc_math::WorldPos;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::grid::WeatherGrid;
use crate::shelter::ShelterMap;
use crate::state::{RegionId, WeatherState};
use crate::EnvError;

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
    /// Each region's surface at the [`EXPOSURE_CLASSES`], and the game time each region's
    /// classes are integrated to (NaN before their first visit).
    classes: Vec<[SurfaceSample; 4]>,
    class_at_s: Vec<f64>,
    /// The next region the class slice visits, and the fraction of a region carried over
    /// from the last tick's slice.
    class_cursor: u32,
    class_budget: f64,
}

impl Resource for SurfaceWetness {}

/// The least game seconds between two integrations. Calls closer together than this wait, so
/// a 1:1 clock integrates once a second (the region rate), not every tick.
pub const WETNESS_STEP_MIN_S: f64 = 1.0;
/// The longest single integration step, in game seconds: a longer stretch is split.
pub const WETNESS_STEP_MAX_S: f64 = 300.0;
/// The most steps [`SurfaceWetness::set_region_from`] takes for a region, so that a whole grid
/// of them fits in a tick.
pub const CARRY_STEPS: u32 = 4;
/// A stretch longer than this (the clock was set, not ticked) is not integrated at all.
pub const WETNESS_CATCH_UP_LIMIT_S: f64 = 7.0 * 86_400.0;

/// The exposures each region keeps a surface for besides its coarse one, which is exposure 1.
pub const EXPOSURE_CLASSES: [f32; 4] = [0.0, 0.25, 0.5, 0.75];

/// The key of the clipmap's and exposure classes' update rate.
pub const WETNESS_HZ_SETTING: &str = "env.wetness_hz";
/// The key that keeps shelter masks (and so precise puddles) on dedicated servers.
pub const SERVER_PRECISE_WETNESS_SETTING: &str = "env.server_precise_wetness";

/// How often the exposure classes and the clipmap refresh, and whether a dedicated server
/// loads shelter masks. A resource; [`crate::install_weather`] inserts the defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WetnessSettings {
    /// `env.wetness_hz`: each region's classes and each clipmap texel are refreshed this many
    /// times a second of tick time.
    pub refresh_hz: u32,
    /// `env.server_precise_wetness`: a server registers [`crate::ShelterKind`] as
    /// server-relevant and loads masks.
    pub server_precise: bool,
}

impl Default for WetnessSettings {
    fn default() -> Self {
        Self {
            refresh_hz: 2,
            server_precise: false,
        }
    }
}

impl Resource for WetnessSettings {}

impl WetnessSettings {
    /// The game's resolved `env.wetness_hz` (1 to 10) and `env.server_precise_wetness`; a
    /// key the game does not set keeps its default, a value out of range is
    /// [`EnvError::BadSetting`].
    pub fn from_settings(values: &euc_reflect::settings::Resolved) -> Result<Self, EnvError> {
        use euc_reflect::settings::SettingValue;
        let mut settings = Self::default();
        match values.get(WETNESS_HZ_SETTING) {
            None => {}
            Some(SettingValue::Int(hz)) if (1..=10).contains(hz) => {
                settings.refresh_hz = *hz as u32
            }
            Some(value) => {
                return Err(EnvError::BadSetting {
                    key: WETNESS_HZ_SETTING,
                    value: value.to_json().to_string(),
                })
            }
        }
        match values.get(SERVER_PRECISE_WETNESS_SETTING) {
            None => {}
            Some(SettingValue::Bool(on)) => settings.server_precise = *on,
            Some(value) => {
                return Err(EnvError::BadSetting {
                    key: SERVER_PRECISE_WETNESS_SETTING,
                    value: value.to_json().to_string(),
                })
            }
        }
        Ok(settings)
    }
}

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
        self.fit(grid);
        let now = grid.now_s();
        let elapsed = now - self.at_s;
        if !self.started || elapsed < 0.0 || elapsed > WETNESS_CATCH_UP_LIMIT_S {
            self.at_s = now;
            self.started = true;
            // The classes restart from the same time.
            self.class_at_s.fill(now);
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

    /// [`Self::set_region`] with a surface of the game time `at_s`, a while ago: it is brought to
    /// the surface's time under the weather the region has now, in at most
    /// [`CARRY_STEPS`] steps.
    pub fn set_region_from(
        &mut self,
        id: RegionId,
        surface: SurfaceSample,
        at_s: f64,
        grid: &WeatherGrid,
        drivers: WetnessDrivers,
    ) {
        let elapsed = self.at_s - at_s;
        let mut surface = surface;
        if elapsed > WETNESS_STEP_MIN_S
            && elapsed <= WETNESS_CATCH_UP_LIMIT_S
            && let Some(weather) = grid.region_state(id)
        {
            let factor = grid.region_wind(id).map_or(1.0, |(speed, _)| speed);
            let wind = drivers.wind_speed_m_s * factor;
            let steps = (elapsed / WETNESS_STEP_MAX_S)
                .ceil()
                .clamp(1.0, f64::from(CARRY_STEPS));
            let dt = (elapsed / steps) as f32;
            for _ in 0..steps as u32 {
                surface = self
                    .model
                    .step(surface, &weather, wind, drivers.sun_elevation_deg, dt);
            }
        }
        self.set_region(id, surface);
    }

    /// Moves the surface to the grid's time without the weather between: for a clock that was
    /// set to its server's, whose surfaces [`Self::set_region`] then takes.
    pub fn skip_to(&mut self, grid: &WeatherGrid) {
        self.fit(grid);
        self.at_s = grid.now_s();
        self.started = true;
        self.class_at_s.fill(self.at_s);
    }

    /// Sizes the per-region values to `grid` (a grid of another size starts dry) and takes
    /// its layout for sampling.
    fn fit(&mut self, grid: &WeatherGrid) {
        let desc = grid.desc();
        let count = grid.region_count() as usize;
        if self.cells.len() != count || self.width != desc.width {
            self.cells.clear();
            self.cells.resize(count, SurfaceSample::default());
            self.classes.clear();
            self.classes
                .resize(count, class_samples(SurfaceSample::default()));
            self.class_at_s.clear();
            self.class_at_s.resize(count, f64::NAN);
            self.class_cursor = 0;
            self.started = false;
        }
        self.origin_x_m = desc.origin_x_m;
        self.origin_z_m = desc.origin_z_m;
        self.cell_m = f64::from(desc.cell_m);
        self.width = desc.width;
        self.height = desc.height;
    }

    /// Brings the exposure classes of the next `regions` regions, round-robin by
    /// [`RegionId`], up to the grid's time, under the rules [`Self::update`] keeps for the
    /// coarse values: nothing until [`WETNESS_STEP_MIN_S`] has passed for the region, steps
    /// of at most [`WETNESS_STEP_MAX_S`], and a jump back or past
    /// [`WETNESS_CATCH_UP_LIMIT_S`] only moves the region's time. The plugin passes
    /// `regions × env.wetness_hz × nominal_tick_dt` a tick, carried by an accumulator, so the
    /// slice does not depend on any camera and is the same on server and client.
    pub fn update_classes(&mut self, grid: &WeatherGrid, drivers: WetnessDrivers, regions: u32) {
        self.fit(grid);
        let count = self.cells.len() as u32;
        if count == 0 {
            return;
        }
        let now = grid.now_s();
        for _ in 0..regions.min(count) {
            let index = self.class_cursor as usize;
            self.class_cursor = (self.class_cursor + 1) % count;
            let at = self.class_at_s[index];
            let elapsed = now - at;
            if at.is_nan() || elapsed < 0.0 || elapsed > WETNESS_CATCH_UP_LIMIT_S {
                self.class_at_s[index] = now;
                continue;
            }
            if elapsed < WETNESS_STEP_MIN_S {
                continue;
            }
            let id = RegionId(index as u32);
            let Some(weather) = grid.region_state(id) else {
                continue;
            };
            let wind =
                drivers.wind_speed_m_s * grid.region_wind(id).map_or(1.0, |(speed, _)| speed);
            let steps = (elapsed / WETNESS_STEP_MAX_S).ceil().max(1.0);
            let dt = (elapsed / steps) as f32;
            for class in self.classes[index].iter_mut() {
                for _ in 0..steps as u32 {
                    *class = self
                        .model
                        .step(*class, &weather, wind, drivers.sun_elevation_deg, dt);
                }
            }
            self.class_at_s[index] = now;
        }
    }

    /// The regions the class slice visits this tick: `region_count × hz × dt` carried over
    /// from tick to tick, at most every region once.
    pub(crate) fn class_slice(&mut self, region_count: u32, hz: u32, dt: f64) -> u32 {
        if !(dt.is_finite() && dt > 0.0) {
            return 0;
        }
        self.class_budget += f64::from(region_count) * f64::from(hz) * dt;
        let whole = self.class_budget.floor();
        self.class_budget -= whole;
        (whole as u32).min(region_count)
    }

    /// A region's surface at the four [`EXPOSURE_CLASSES`]. `None` before the first update
    /// or for an id outside the grid.
    pub fn region_classes(&self, id: RegionId) -> Option<[SurfaceSample; 4]> {
        self.classes.get(id.0 as usize).copied()
    }

    /// A region's surface. `None` before the first update or for an id outside the grid.
    pub fn region(&self, id: RegionId) -> Option<SurfaceSample> {
        self.cells.get(id.0 as usize).copied()
    }

    /// Sets a region's surface (server, editor or a loaded save). Values are cleaned; an id
    /// outside the grid is ignored.
    ///
    /// The region's exposure classes are reset with it: each takes the same values at its own
    /// exposure, integrated from the surface's time on.
    pub fn set_region(&mut self, id: RegionId, surface: SurfaceSample) {
        let index = id.0 as usize;
        if let Some(cell) = self.cells.get_mut(index) {
            let cleaned = clean(surface, self.model.snow_cap_m);
            *cell = SurfaceSample {
                exposure: unit(surface.exposure),
                ..cleaned
            };
            if let Some(classes) = self.classes.get_mut(index) {
                *classes = class_samples(cleaned);
            }
            if let Some(at) = self.class_at_s.get_mut(index) {
                *at = if self.started { self.at_s } else { f64::NAN };
            }
        }
    }

    /// The surface at `pos`: [`Self::sample_coarse`], as WTHR-07 built it. Shelter is read by
    /// [`Self::sample_sheltered`], which needs the world's [`ShelterMap`].
    pub fn sample(&self, pos: WorldPos) -> SurfaceSample {
        self.sample_coarse(pos)
    }

    /// The surface at `pos` under the shelter over it: exposure and puddle capacity from the
    /// nearest 1 m texel of the resident mask; in each of the four nearest regions the two
    /// exposure classes around that exposure interpolated (exposure 1 is the coarse value);
    /// those blended with [`Self::sample_coarse`]'s weights; the puddle scaled by the
    /// capacity. Where no mask is resident this is exactly `sample_coarse`, and so it is, bit
    /// for bit, at exposure and capacity 255. Reads no clipmap and no camera.
    pub fn sample_sheltered(&self, pos: WorldPos, shelter: &ShelterMap) -> SurfaceSample {
        match shelter.bytes_at(pos, 0) {
            None => self.sample_coarse(pos),
            Some(bytes) => self.sample_with(pos, bytes),
        }
    }

    /// The surface at `pos` for shelter `[exposure, capacity]` bytes.
    pub(crate) fn sample_with(
        &self,
        pos: WorldPos,
        [exposure, capacity]: [u8; 2],
    ) -> SurfaceSample {
        let mut sample = self.blend(pos, |index| self.at_exposure(index, exposure));
        if capacity != 255 {
            sample.puddle *= f32::from(capacity) / 255.0;
        }
        sample
    }

    /// Region `index`'s surface at exposure `exposure / 255`, between its classes and its
    /// coarse value.
    fn at_exposure(&self, index: usize, exposure: u8) -> SurfaceSample {
        let coarse = self.cells[index];
        let Some(classes) = self.classes.get(index).filter(|_| exposure != 255) else {
            return coarse;
        };
        let at = f32::from(exposure) / 255.0 * 4.0;
        let lo = (at.floor() as usize).min(3);
        let t = at - lo as f32;
        let a = classes[lo];
        if t <= 0.0 {
            return a;
        }
        let b = if lo == 3 { coarse } else { classes[lo + 1] };
        let lerp = |x: f32, y: f32| x + (y - x) * t;
        SurfaceSample {
            wetness: lerp(a.wetness, b.wetness),
            puddle: lerp(a.puddle, b.puddle),
            snow_m: lerp(a.snow_m, b.snow_m),
            mud: lerp(a.mud, b.mud),
            exposure: lerp(a.exposure, b.exposure),
        }
    }

    /// The surface at `pos` from the per-region values alone, blended between the four
    /// nearest region centres like the weather. Server and gameplay; needs no clipmap. Dry
    /// open ground before the first update.
    pub fn sample_coarse(&self, pos: WorldPos) -> SurfaceSample {
        self.blend(pos, |index| self.cells[index])
    }

    /// The region axis of a position: the two region indices around `value` and the weight
    /// of the second, as [`Self::sample_coarse`] blends them.
    fn axis(&self, value: f64, origin: f64, count: u32) -> (u32, u32, f32) {
        let cells = if value.is_finite() {
            (value - origin) / self.cell_m
        } else {
            0.0
        };
        let c = (cells - 0.5).clamp(0.0, f64::from(count - 1));
        // `c` is not negative (or NaN, which `as` makes 0), so the cast is its floor without
        // a call into the maths library.
        let lo = (c as u32).min(count - 1);
        let hi = (lo + 1).min(count - 1);
        (lo, hi, (c - f64::from(lo)) as f32)
    }

    /// A sampler for a run of positions along x at one z: the clipmap's rows.
    pub(crate) fn row_sampler(&self, z: f64) -> RowSampler<'_> {
        let (z0, z1, tz) = if self.cells.is_empty() || self.width == 0 || self.height == 0 {
            (0, 0, 0.0)
        } else {
            self.axis(z, self.origin_z_m, self.height)
        };
        RowSampler {
            wetness: self,
            z: (z0, z1, tz),
            per_cell: if self.cell_m > 0.0 {
                1.0 / self.cell_m
            } else {
                0.0
            },
            columns: [(u32::MAX, [[0.0; 4]; 5]); 2],
            last: (u32::MAX, u32::MAX, u16::MAX, [0.0; 4], [0.0; 4]),
        }
    }

    /// The four nearest regions' `region(index)` blended between region centres.
    fn blend(&self, pos: WorldPos, region: impl Fn(usize) -> SurfaceSample) -> SurfaceSample {
        if self.cells.is_empty() || self.width == 0 || self.height == 0 {
            return SurfaceSample::default();
        }
        let (x0, x1, tx) = self.axis(pos.0.x, self.origin_x_m, self.width);
        let (z0, z1, tz) = self.axis(pos.0.z, self.origin_z_m, self.height);
        let cell = |x: u32, z: u32| region((z * self.width + x) as usize);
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

/// The fields the clipmap keeps: wetness, puddle, snow, mud.
pub(crate) type Fields = [f32; 4];

fn fields(s: &SurfaceSample) -> Fields {
    [s.wetness, s.puddle, s.snow_m, s.mud]
}

/// [`SurfaceWetness::sample_with`] for a run of positions at one z, as the clipmap fills a
/// row: each region column's four classes and coarse value are blended along z once and
/// kept while the run stays in that column, and the two columns' values at an exposure are
/// kept while the exposure and the columns stay the same. The same sums in another order, so
/// a value differs from `sample_with`'s by float rounding alone. Exposure is left out: the
/// clipmap does not keep it.
pub(crate) struct RowSampler<'a> {
    wetness: &'a SurfaceWetness,
    z: (u32, u32, f32),
    /// Regions a metre.
    per_cell: f64,
    /// Two region columns' z-blended tables: the four classes, then the coarse value.
    columns: [(u32, [Fields; 5]); 2],
    /// The last `(x0, x1, exposure)` and the two columns' values at it.
    last: (u32, u32, u16, Fields, Fields),
}

impl RowSampler<'_> {
    #[inline]
    fn column(&mut self, slot: usize, x: u32) -> &[Fields; 5] {
        if self.columns[slot].0 != x {
            let w = self.wetness;
            let (z0, z1, tz) = self.z;
            let table = |z: u32| {
                let index = (z * w.width + x) as usize;
                let mut out = [[0.0; 4]; 5];
                if let Some(classes) = w.classes.get(index) {
                    for (o, c) in out.iter_mut().zip(classes) {
                        *o = fields(c);
                    }
                }
                out[4] = fields(&w.cells[index]);
                out
            };
            let (a, b) = (table(z0), table(z1));
            let mut out = a;
            for (o, b) in out.iter_mut().zip(b) {
                for (v, b) in o.iter_mut().zip(b) {
                    *v += (b - *v) * tz;
                }
            }
            self.columns[slot] = (x, out);
        }
        &self.columns[slot].1
    }

    /// A column's values at exposure byte `exposure`.
    #[inline]
    fn at_exposure(&mut self, slot: usize, x: u32, exposure: u8) -> Fields {
        let table = self.column(slot, x);
        if exposure == 255 {
            return table[4];
        }
        let at = f32::from(exposure) / 255.0 * 4.0;
        let lo = (at as usize).min(3);
        let t = at - lo as f32;
        let (a, b) = (table[lo], table[lo + 1]);
        if t <= 0.0 {
            return a;
        }
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ]
    }

    /// `[wetness, puddle, snow_m, mud]` at `x` on the row under shelter `bytes` (`None`:
    /// none); the puddle is scaled by the capacity.
    #[inline]
    pub(crate) fn sample(&mut self, x: f64, bytes: Option<[u8; 2]>) -> Fields {
        let w = self.wetness;
        if w.cells.is_empty() || w.width == 0 || w.height == 0 {
            return [0.0; 4];
        }
        // `axis` with a product for the division: the row's many texels pay for no divide.
        let last = f64::from(w.width - 1);
        let c = if x.is_finite() {
            ((x - w.origin_x_m) * self.per_cell - 0.5).clamp(0.0, last)
        } else {
            0.0
        };
        let x0 = (c as u32).min(w.width - 1);
        let x1 = (x0 + 1).min(w.width - 1);
        let tx = (c - f64::from(x0)) as f32;
        let [exposure, capacity] = bytes.unwrap_or([255, 255]);
        let (l0, l1, le, _, _) = self.last;
        if (l0, l1, le) != (x0, x1, u16::from(exposure)) {
            let left = self.at_exposure(0, x0, exposure);
            let right = self.at_exposure(1, x1, exposure);
            self.last = (x0, x1, u16::from(exposure), left, right);
        }
        let (.., l, r) = self.last;
        let mut v = [
            l[0] + (r[0] - l[0]) * tx,
            l[1] + (r[1] - l[1]) * tx,
            l[2] + (r[2] - l[2]) * tx,
            l[3] + (r[3] - l[3]) * tx,
        ];
        if capacity != 255 {
            v[1] *= f32::from(capacity) / 255.0;
        }
        v
    }
}

/// `surface` at each of the [`EXPOSURE_CLASSES`].
fn class_samples(surface: SurfaceSample) -> [SurfaceSample; 4] {
    EXPOSURE_CLASSES.map(|exposure| SurfaceSample {
        exposure,
        ..surface
    })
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
