//! Time and weather: the world clock and calendar ([`WorldClock`], [`SeasonCalendar`]), the
//! sun, moon and stars ([`celestial`], [`CelestialState`]), the
//! kernel plugin that moves the clock on the fixed tick ([`WeatherPlugin`]), and the
//! [`WindField`], surface wetness ([`SurfaceWetness`]) with its shelter mask ([`ShelterMap`])
//! and the client's [`WetnessClipmap`]. Seasons blend into each other ([`SeasonState`]), and the
//! weather tells world partition's data layers the hour, the season and whether it is night
//! through the world's `LayerContext` ([`LayerSignals`], [`NIGHT_FLAG`]).
//!
//! The wind is a pure function of world position, height above the ground, game time and a
//! [`WindProfile`]. It has a prevailing direction and speed, a height profile that picks up with
//! height, travelling gusts and a little turbulence, all from seeded value noise. The world clock,
//! weather regions, fronts, channelling, local sources, wetness and the replicated snapshot come in
//! later phases.

#![forbid(unsafe_code)]

use euc_math::{HashRng, Rng, StreamId, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

pub use state::{RegionId, WeatherKind, WeatherState};

#[cfg(feature = "tools")]
mod agent_surface;
mod celestial;
mod climate;
mod clipmap;
mod clock;
mod front;
mod grid;
mod layers;
mod plugin;
mod script_api;
mod shelter;
mod state;
mod wetness;

#[cfg(feature = "tools")]
pub use agent_surface::{EnvSurface, ENV_INVARIANTS};
pub use celestial::{
    celestial, celestial_at_julian_day, CelestialSettings, CelestialState, SkyPosition,
    AXIAL_TILT_SETTING, DEFAULT_AXIAL_TILT_DEG, LATITUDE_SETTING, LONGITUDE_SETTING,
    REFERENCE_JULIAN_DAY, TROPICAL_YEAR_DAYS,
};
pub use climate::{
    ClimateProfile, Curve24h, SeasonTable, WindRose, CLIMATE_PROFILE_VERSION, HOUR_BUCKETS,
};
pub use clipmap::{ClipLevel, WetnessClipmap, CLIPMAP_LEVELS, CLIPMAP_SIDE, CLIPMAP_TEXEL_M};
pub use clock::{
    snapshot_hz, Season, SeasonCalendar, SeasonState, WorldClock, DAYS_PER_YEAR,
    DEFAULT_SNAPSHOT_HZ, DEFAULT_TIME_SCALE, MAX_TIME_SCALE, SECONDS_PER_DAY, SECONDS_PER_YEAR,
    SNAPSHOT_HZ_SETTING, TIME_SCALE_SETTING,
};
pub use front::{
    FrontId, FrontKind, OverrideId, WeatherFront, WeatherOverride, FRONT_FADE_S,
    FRONT_RADIUS_MAX_M, FRONT_RADIUS_MIN_M, MAX_FRONTS, RANK_CINEMATIC, RANK_MATCH, RANK_MISSION,
    RANK_SIM,
};
pub use grid::{
    FrontState, RegionChain, WeatherGrid, WeatherGridDesc, WeatherLook, CATCH_UP_LIMIT_S,
    CELL_SETTING, DEFAULT_CELL_M, DEFAULT_TRANSITION_MAX_S, DEFAULT_TRANSITION_MIN_S, MAX_REGIONS,
    REWIND_TOLERANCE_S, TRANSITION_MAX_SETTING, TRANSITION_MIN_SETTING,
};
pub use layers::{
    LayerSignals, NightHours, LAYER_DEADBAND_S, NIGHT_FLAG, NIGHT_OFF_HOUR_SETTING,
    NIGHT_ON_HOUR_SETTING,
};
pub use plugin::{
    install_weather, tick_weather, wetness_drivers, WeatherPlugin, WEATHER_PLUGIN,
    WEATHER_TICK_ORDER,
};
pub use script_api::{register_script_api, time, wind};
pub use shelter::{
    active_shelter, ShelterKind, ShelterMap, ShelterMask, SHELTER_KIND, SHELTER_MAGIC,
    SHELTER_MAX_SIDE, SHELTER_VERSION,
};
pub use wetness::{
    SurfaceSample, SurfaceWetness, WetnessDrivers, WetnessModel, WetnessSettings, CARRY_STEPS,
    EXPOSURE_CLASSES, SERVER_PRECISE_WETNESS_SETTING, WETNESS_CATCH_UP_LIMIT_S, WETNESS_HZ_SETTING,
    WETNESS_STEP_MAX_S, WETNESS_STEP_MIN_S,
};

/// The [`WindProfile`] format this build reads.
pub const WIND_PROFILE_VERSION: u16 = 1;

/// Errors from loading or checking weather data.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum EnvError {
    /// The data was written by a newer format.
    #[error("weather data version {0} is newer than this build reads")]
    BadVersion(u16),
    /// The text is not valid RON for the type.
    #[error("weather data does not parse: {0}")]
    Parse(String),
    /// A value is out of range.
    #[error("bad wind profile: {0}")]
    BadProfile(String),
    /// A climate profile breaks its rules.
    #[error("bad climate profile: {0}")]
    BadClimate(String),
    /// A weather grid description breaks its rules.
    #[error("bad weather grid: {0}")]
    BadGrid(String),
    /// A front has a value that is not finite.
    #[error("bad weather front: {0}")]
    BadFront(String),
    /// The grid already holds as many fronts as it may.
    #[error("the grid already has {0} fronts")]
    TooManyFronts(usize),
    /// A season calendar breaks its rules.
    #[error("bad season calendar: {0}")]
    BadCalendar(String),
    /// A resolved setting has the wrong type or is out of range.
    #[error("setting {key} has a bad value: {value}")]
    BadSetting { key: &'static str, value: String },
    /// A shelter mask blob or mask breaks the `SHLT` layout's rules or does not fit the grid.
    #[error("bad shelter mask: {0}")]
    BadShelter(String),
    /// A script API function needs a resource the world does not hold.
    #[error("the world has no {0} resource")]
    MissingResource(&'static str),
}

/// Tunable wind for one world. Stored as RON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindProfile {
    pub version: u16,
    /// Direction the wind blows toward on the ground plane, as `[x, z]`. Normalised on load.
    pub direction_xz: [f32; 2],
    /// Mean speed at `reference_height_m`, in m/s.
    pub speed_m_s: f32,
    /// Height the mean speed is quoted at, in metres.
    pub reference_height_m: f32,
    /// `(height_m, factor)` points, sorted by height. The factor multiplies the mean speed and
    /// must not fall as height rises. Linear between points, flat past the ends.
    pub height_profile: Vec<[f32; 2]>,
    /// Gust size as a fraction of the mean speed.
    pub gust_strength: f32,
    /// Time for a gust to build and fade, in seconds.
    pub gust_period_s: f32,
    /// Width of a gust front on the ground, in metres. Gusts travel with the wind.
    pub gust_scale_m: f32,
    /// Turbulence size as a fraction of the mean speed.
    pub turbulence_strength: f32,
    /// Size of a turbulent eddy, in metres.
    pub turbulence_scale_m: f32,
    /// Seed for gusts and turbulence. Same seed, same wind.
    pub seed: u64,
}

impl Default for WindProfile {
    fn default() -> Self {
        // A 1/7 power law about 10 m, written out so no platform maths library is involved.
        Self {
            version: WIND_PROFILE_VERSION,
            direction_xz: [1.0, 0.0],
            speed_m_s: 4.0,
            reference_height_m: 10.0,
            height_profile: vec![
                [0.0, 0.6],
                [1.0, 0.72],
                [2.0, 0.79],
                [5.0, 0.91],
                [10.0, 1.0],
                [20.0, 1.1],
                [40.0, 1.22],
                [80.0, 1.35],
                [160.0, 1.49],
                [320.0, 1.64],
            ],
            gust_strength: 0.35,
            gust_period_s: 6.0,
            gust_scale_m: 80.0,
            turbulence_strength: 0.12,
            turbulence_scale_m: 20.0,
            seed: 0x5eed,
        }
    }
}

impl WindProfile {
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

    /// Checks versions and ranges.
    pub fn validate(&self) -> Result<(), EnvError> {
        if self.version > WIND_PROFILE_VERSION {
            return Err(EnvError::BadVersion(self.version));
        }
        let finite = [
            self.direction_xz[0],
            self.direction_xz[1],
            self.speed_m_s,
            self.reference_height_m,
            self.gust_strength,
            self.gust_period_s,
            self.gust_scale_m,
            self.turbulence_strength,
            self.turbulence_scale_m,
        ];
        if finite.iter().any(|v| !v.is_finite()) {
            return Err(EnvError::BadProfile("values must be finite".into()));
        }
        if self.speed_m_s < 0.0 || self.gust_strength < 0.0 || self.turbulence_strength < 0.0 {
            return Err(EnvError::BadProfile(
                "speed, gust and turbulence must not be negative".into(),
            ));
        }
        if self.gust_period_s <= 0.0 || self.gust_scale_m <= 0.0 || self.turbulence_scale_m <= 0.0 {
            return Err(EnvError::BadProfile(
                "gust period and noise scales must be positive".into(),
            ));
        }
        if self.height_profile.is_empty() {
            return Err(EnvError::BadProfile("height profile is empty".into()));
        }
        let mut last: Option<[f32; 2]> = None;
        for point in &self.height_profile {
            if !point[0].is_finite() || !point[1].is_finite() || point[1] < 0.0 {
                return Err(EnvError::BadProfile(
                    "height profile points must be finite and factors not negative".into(),
                ));
            }
            if let Some(prev) = last {
                if point[0] <= prev[0] {
                    return Err(EnvError::BadProfile(
                        "height profile heights must rise".into(),
                    ));
                }
                if point[1] < prev[1] {
                    return Err(EnvError::BadProfile(
                        "height profile factors must not fall with height".into(),
                    ));
                }
            }
            last = Some(*point);
        }
        Ok(())
    }
}

/// One wind sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindSample {
    /// Wind velocity in m/s, world axes.
    pub velocity_m_s: Vec3,
    /// Gust offset as a fraction of the mean speed: positive in a gust, negative in a lull.
    pub gust: f32,
    /// Speed of the turbulent part, in m/s.
    pub turbulence: f32,
}

/// One query for [`WindField::sample_batch`].
#[derive(Clone, Copy, Debug)]
pub struct WindQuery {
    pub pos: WorldPos,
    pub altitude_m: f32,
    pub t_game_s: f64,
}

/// The world's wind. A pure function of its profile, so every machine computes the same wind.
#[derive(Clone, Debug)]
pub struct WindField {
    profile: WindProfile,
    direction: Vec3,
    gust_key: u64,
    turbulence_key: u64,
    gust_boost: f32,
    /// The weather the field follows, if any.
    weather: Option<WindWeather>,
    /// Whether the plugin makes the field follow a grid in the same world.
    auto_follow: bool,
}

/// What a weather-driven field keeps of its [`WeatherGrid`]: where the regions are, the
/// climate's wind rose, and how each region's weather scales the wind now.
#[derive(Clone, Debug, PartialEq)]
struct WindWeather {
    origin_x_m: f64,
    origin_z_m: f64,
    cell_m: f64,
    width: u32,
    height: u32,
    seed: u64,
    rose: WindRose,
    /// `(speed factor, gust factor)` per region.
    cells: Vec<(f32, f32)>,
    /// The prevailing wind of [`DRAWS_CACHED`] epochs from `first_epoch`, drawn when the field
    /// last followed the grid: the epoch before the grid's time, its own and the next two. A
    /// sample in another epoch draws its own; either way the bits are the same.
    first_epoch: i64,
    draws: [(Vec3, f32); DRAWS_CACHED],
}

/// Epochs whose prevailing wind a following field keeps drawn.
const DRAWS_CACHED: usize = 4;

/// Game seconds the prevailing wind holds one draw from the wind rose.
pub const WIND_EPOCH_S: f64 = 6.0 * 3600.0;
/// The last share of an epoch over which the wind turns to the next epoch's.
pub const WIND_TURN_SHARE: f64 = 0.25;
/// How much faster than the prevailing wind a front travels (the wind aloft).
pub const FRONT_WIND_FACTOR: f32 = 1.5;

const ROSE_BIN_STREAM: StreamId = StreamId::from_name("euc_weather.wind.rose.bin");
const ROSE_ANGLE_STREAM: StreamId = StreamId::from_name("euc_weather.wind.rose.angle");
const ROSE_SPEED_STREAM: StreamId = StreamId::from_name("euc_weather.wind.rose.speed");

impl euc_ecs::Resource for WindField {}

impl Default for WindField {
    fn default() -> Self {
        Self::build(WindProfile::default())
    }
}

impl WindField {
    /// Builds a field from a checked profile.
    pub fn new(profile: WindProfile) -> Result<Self, EnvError> {
        profile.validate()?;
        Ok(Self::build(profile))
    }

    /// Builds a field from profile RON.
    pub fn from_ron(text: &str) -> Result<Self, EnvError> {
        Ok(Self::build(WindProfile::from_ron(text)?))
    }

    /// No wind anywhere.
    pub fn calm() -> Self {
        Self::build(WindProfile {
            speed_m_s: 0.0,
            ..WindProfile::default()
        })
    }

    fn build(profile: WindProfile) -> Self {
        let dir = Vec3::new(profile.direction_xz[0], 0.0, profile.direction_xz[1]);
        let direction = if dir.length() > 0.0 {
            dir.normalize_or_zero()
        } else {
            Vec3::X
        };
        let mut rng = Rng::stream(profile.seed, StreamId::from_name("euc_weather.wind"));
        let gust_key = rng.next_u64();
        let turbulence_key = rng.next_u64();
        Self {
            profile,
            direction,
            gust_key,
            turbulence_key,
            gust_boost: 0.0,
            weather: None,
            auto_follow: true,
        }
    }

    /// The profile this field was built from.
    pub fn profile(&self) -> &WindProfile {
        &self.profile
    }

    /// Adds a gust on top of the field's own, as a share of the mean speed, everywhere at once.
    /// A game or script drives it from a gust schedule; every reader of the field then feels the
    /// same gust. 0 (the default) turns it off; negative and non-finite values read as 0.
    pub fn set_gust_boost(&mut self, boost: f32) {
        self.gust_boost = if boost.is_finite() {
            boost.max(0.0)
        } else {
            0.0
        };
    }

    /// The gust set by [`WindField::set_gust_boost`].
    pub fn gust_boost(&self) -> f32 {
        self.gust_boost
    }

    /// Unit vector the prevailing wind blows toward.
    pub fn direction(&self) -> Vec3 {
        self.direction
    }

    /// Mean wind speed at a height above the ground, without gusts or turbulence.
    pub fn mean_speed_at(&self, altitude_m: f32) -> f32 {
        self.profile.speed_m_s * self.height_factor(altitude_m)
    }

    /// The height profile factor at `altitude_m`.
    pub fn height_factor(&self, altitude_m: f32) -> f32 {
        let points = &self.profile.height_profile;
        let h = if altitude_m.is_finite() {
            altitude_m
        } else {
            0.0
        };
        let first = points[0];
        if h <= first[0] {
            return first[1];
        }
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if h <= b[0] {
                let t = (h - a[0]) / (b[0] - a[0]);
                return a[1] + (b[1] - a[1]) * t;
            }
        }
        points[points.len() - 1][1]
    }

    /// Wind at `pos`, `altitude_m` above the ground, at game time `t_game_s`.
    ///
    /// Ground callers pass `0.0`. There is no terrain here, so height comes from `altitude_m`
    /// alone. Gusts and turbulence share one pattern at every height and scale with the height
    /// profile, so the speed at a point never falls as height rises.
    ///
    /// Pure: the result depends only on the arguments and the field's state, which is its
    /// profile and, for a field that [follows the weather](Self::follow), the grid's seed,
    /// wind rose and region weather. Machines that agree on those compute the same bits.
    pub fn sample(&self, pos: WorldPos, altitude_m: f32, t_game_s: f64) -> WindSample {
        let p = &self.profile;
        let t = if t_game_s.is_finite() { t_game_s } else { 0.0 };
        let (x, z) = (finite_or_zero(pos.0.x), finite_or_zero(pos.0.z));
        let Some(weather) = &self.weather else {
            return self.flow(
                self.direction,
                p.speed_m_s,
                0,
                t,
                t,
                (x, z),
                altitude_m,
                1.0,
            );
        };
        let (speed_factor, gust_factor) = weather.factors_at(x, z);
        let epoch = (t / WIND_EPOCH_S).floor();
        let share = t / WIND_EPOCH_S - epoch;
        let at_epoch = |epoch: f64| {
            let index = epoch as i64;
            let (direction, speed) = weather.drawn(index);
            self.flow(
                direction,
                speed * speed_factor,
                index as u64,
                t - epoch * WIND_EPOCH_S,
                t,
                (x, z),
                altitude_m,
                gust_factor,
            )
        };
        let now = at_epoch(epoch);
        let turn = ((share - (1.0 - WIND_TURN_SHARE)) / WIND_TURN_SHARE) as f32;
        if turn <= 0.0 {
            return now;
        }
        // The wind turns to the next epoch's draw: the two flows cross-fade.
        let next = at_epoch(epoch + 1.0);
        let w = turn * turn * (3.0 - 2.0 * turn);
        WindSample {
            velocity_m_s: now.velocity_m_s + (next.velocity_m_s - now.velocity_m_s) * w,
            gust: now.gust + (next.gust - now.gust) * w,
            turbulence: now.turbulence + (next.turbulence - now.turbulence) * w,
        }
    }

    /// One steady flow: wind toward `direction` at `speed_m_s` at the reference height, with
    /// the profile's gusts and turbulence scaled by `gust_factor`. The gust pattern is keyed
    /// by `salt` and has travelled with the wind for `travel_s`; it changes with `t`.
    #[allow(clippy::too_many_arguments)]
    fn flow(
        &self,
        direction: Vec3,
        speed_m_s: f32,
        salt: u64,
        travel_s: f64,
        t: f64,
        (x, z): (f64, f64),
        altitude_m: f32,
        gust_factor: f32,
    ) -> WindSample {
        let p = &self.profile;
        let mean = speed_m_s * self.height_factor(altitude_m);
        if mean <= 0.0 {
            return WindSample::default();
        }
        // Gusts: a pattern carried along by the reference wind, changing over the gust period.
        let travel = f64::from(speed_m_s) * travel_s;
        let gx = (x - f64::from(direction.x) * travel) / f64::from(p.gust_scale_m);
        let gz = (z - f64::from(direction.z) * travel) / f64::from(p.gust_scale_m);
        let gt = t / f64::from(p.gust_period_s);
        let (gust_noise, _) = value_noise(self.gust_key ^ salt, gx, gz, gt);
        let gust = p.gust_strength * gust_factor * gust_noise + self.gust_boost;
        // Turbulence: a finer pattern that pushes across and up the wind.
        let tx = gx * f64::from(p.gust_scale_m) / f64::from(p.turbulence_scale_m);
        let tz = gz * f64::from(p.gust_scale_m) / f64::from(p.turbulence_scale_m);
        let (side, up) = value_noise(self.turbulence_key ^ salt, tx, tz, gt * 2.0);
        let across = Vec3::new(-direction.z, 0.0, direction.x);
        let turbulent =
            (across * side + Vec3::Y * (up * 0.5)) * (p.turbulence_strength * gust_factor * mean);
        let along = direction * (mean * (1.0 + gust).max(0.0));
        WindSample {
            velocity_m_s: along + turbulent,
            gust,
            turbulence: turbulent.length(),
        }
    }

    /// Makes the field follow `grid`'s weather, and reads how each region scales the wind
    /// now. From then on the profile's own direction and speed are not used: the prevailing
    /// wind is drawn from the climate's wind rose, one draw every [`WIND_EPOCH_S`], and each
    /// region's weather (fronts and overrides included) scales its speed and its gusts,
    /// blended between region centres like the weather itself. The plugin calls this each
    /// tick for a world that has both resources; the cost is one pass over the regions.
    pub fn follow(&mut self, grid: &WeatherGrid) {
        let desc = grid.desc();
        let mut weather = self.weather.take().unwrap_or_else(|| WindWeather {
            origin_x_m: 0.0,
            origin_z_m: 0.0,
            cell_m: 1.0,
            width: 0,
            height: 0,
            seed: 0,
            rose: grid.climate().wind_rose.clone(),
            cells: Vec::new(),
            first_epoch: i64::MIN,
            draws: [(Vec3::ZERO, 0.0); DRAWS_CACHED],
        });
        let stale = weather.seed != desc.seed || weather.rose != grid.climate().wind_rose;
        weather.origin_x_m = desc.origin_x_m;
        weather.origin_z_m = desc.origin_z_m;
        weather.cell_m = f64::from(desc.cell_m);
        weather.width = desc.width;
        weather.height = desc.height;
        weather.seed = desc.seed;
        if weather.rose != grid.climate().wind_rose {
            weather.rose = grid.climate().wind_rose.clone();
        }
        weather.cells.clear();
        weather.cells.extend(
            (0..grid.region_count()).map(|i| grid.region_wind(RegionId(i)).unwrap_or((1.0, 1.0))),
        );
        // The draws around the grid's time, redrawn only when the epoch, seed or rose moves:
        // a draw is a seeded closed form with a software sine, the most a sample spent.
        let now = grid.now_s();
        let first = if now.is_finite() {
            (now / WIND_EPOCH_S).floor() as i64 - 1
        } else {
            i64::MIN
        };
        if stale || first != weather.first_epoch {
            weather.first_epoch = first;
            for k in 0..DRAWS_CACHED {
                weather.draws[k] = weather.draw(first.wrapping_add(k as i64));
            }
        }
        self.weather = Some(weather);
    }

    /// Stops following the weather: the field is its profile's steady wind again. The plugin
    /// follows a grid again at its next tick unless [`Self::set_auto_follow`] is off.
    pub fn unfollow(&mut self) {
        self.weather = None;
    }

    /// Whether the plugin makes this field follow a [`WeatherGrid`] in the same world (the
    /// default). Turn it off for a field that keeps its profile's steady wind, a wind tunnel
    /// or a test course, in a world that has weather.
    pub fn set_auto_follow(&mut self, on: bool) {
        self.auto_follow = on;
    }

    /// See [`Self::set_auto_follow`].
    pub fn auto_follow(&self) -> bool {
        self.auto_follow
    }

    /// Whether the field follows a weather grid.
    pub fn follows_weather(&self) -> bool {
        self.weather.is_some()
    }

    /// The prevailing wind at game time `t_game_s`, before any region's weather scales it:
    /// the unit direction it blows toward and its speed at the reference height. For a field
    /// that does not follow the weather, the profile's.
    pub fn prevailing(&self, t_game_s: f64) -> (Vec3, f32) {
        let Some(weather) = &self.weather else {
            return (self.direction, self.profile.speed_m_s);
        };
        let t = if t_game_s.is_finite() { t_game_s } else { 0.0 };
        let epoch = (t / WIND_EPOCH_S).floor();
        let share = t / WIND_EPOCH_S - epoch;
        let (direction, speed) = weather.drawn(epoch as i64);
        let turn = ((share - (1.0 - WIND_TURN_SHARE)) / WIND_TURN_SHARE) as f32;
        if turn <= 0.0 {
            return (direction, speed);
        }
        let (next_direction, next_speed) = weather.drawn(epoch as i64 + 1);
        let w = turn * turn * (3.0 - 2.0 * turn);
        let velocity = direction * speed + (next_direction * next_speed - direction * speed) * w;
        let length = velocity.length();
        if length > 0.0 {
            (velocity * (1.0 / length), length)
        } else {
            (direction, 0.0)
        }
    }

    /// The velocity a front spawned at `t_game_s` travels at: the prevailing wind times
    /// [`FRONT_WIND_FACTOR`], the wind aloft.
    pub fn front_velocity(&self, t_game_s: f64) -> Vec3 {
        let (direction, speed) = self.prevailing(t_game_s);
        direction * (speed * FRONT_WIND_FACTOR)
    }

    /// Samples many points. Fills `out` up to the shorter of the two slices.
    pub fn sample_batch(&self, queries: &[WindQuery], out: &mut [WindSample]) {
        for (query, slot) in queries.iter().zip(out.iter_mut()) {
            *slot = self.sample(query.pos, query.altitude_m, query.t_game_s);
        }
    }

    /// What [`Self::sample`] reads at game time `t_game_s`, as plain data: the prevailing
    /// flows (this epoch's and, in a turn, the next one's), the gust and turbulence keys, the
    /// boost and the regions' factors. For evaluators elsewhere, such as environment's GPU
    /// wind pass; [`Self::sample_in`] evaluates a frame on the CPU, bit for bit as `sample`.
    pub fn frame(&self, t_game_s: f64) -> WindFrame {
        let p = &self.profile;
        let t = if t_game_s.is_finite() { t_game_s } else { 0.0 };
        let steady = WindFlow {
            direction: self.direction,
            speed_m_s: p.speed_m_s,
            salt: 0,
            travel_s: t,
        };
        let mut frame = WindFrame {
            t_game_s: t,
            flows: [steady, steady],
            turn: 0.0,
            gust_key: self.gust_key,
            turbulence_key: self.turbulence_key,
            gust_boost: self.gust_boost,
            regions: None,
        };
        let Some(weather) = &self.weather else {
            return frame;
        };
        let epoch = (t / WIND_EPOCH_S).floor();
        let share = t / WIND_EPOCH_S - epoch;
        let flow = |epoch: f64| {
            let index = epoch as i64;
            let (direction, speed_m_s) = weather.drawn(index);
            WindFlow {
                direction,
                speed_m_s,
                salt: index as u64,
                travel_s: t - epoch * WIND_EPOCH_S,
            }
        };
        frame.flows = [flow(epoch), flow(epoch + 1.0)];
        frame.turn = ((share - (1.0 - WIND_TURN_SHARE)) / WIND_TURN_SHARE) as f32;
        frame.regions = Some(WindRegions {
            origin_x_m: weather.origin_x_m,
            origin_z_m: weather.origin_z_m,
            cell_m: weather.cell_m,
            width: weather.width,
            height: weather.height,
            factors: weather.cells.clone(),
        });
        frame
    }

    /// [`Self::sample`] evaluated from a [`WindFrame`] this field made: the same bits.
    pub fn sample_in(&self, frame: &WindFrame, pos: WorldPos, altitude_m: f32) -> WindSample {
        let t = frame.t_game_s;
        let (x, z) = (finite_or_zero(pos.0.x), finite_or_zero(pos.0.z));
        let (speed_factor, gust_factor) = match &frame.regions {
            Some(regions) => regions.factors_at(x, z),
            None => {
                let f = frame.flows[0];
                return self.flow(
                    f.direction,
                    f.speed_m_s,
                    f.salt,
                    f.travel_s,
                    t,
                    (x, z),
                    altitude_m,
                    1.0,
                );
            }
        };
        let at = |f: WindFlow| {
            self.flow(
                f.direction,
                f.speed_m_s * speed_factor,
                f.salt,
                f.travel_s,
                t,
                (x, z),
                altitude_m,
                gust_factor,
            )
        };
        let now = at(frame.flows[0]);
        let turn = frame.turn;
        if turn <= 0.0 {
            return now;
        }
        let next = at(frame.flows[1]);
        let w = turn * turn * (3.0 - 2.0 * turn);
        WindSample {
            velocity_m_s: now.velocity_m_s + (next.velocity_m_s - now.velocity_m_s) * w,
            gust: now.gust + (next.gust - now.gust) * w,
            turbulence: now.turbulence + (next.turbulence - now.turbulence) * w,
        }
    }
}

/// One steady flow of a [`WindFrame`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindFlow {
    /// Unit direction the wind blows toward.
    pub direction: Vec3,
    /// Speed at the reference height, before a region's factor.
    pub speed_m_s: f32,
    /// Keys the gust and turbulence patterns (the epoch's index; 0 for a steady field).
    pub salt: u64,
    /// How long the gust pattern has travelled with this flow, in seconds.
    pub travel_s: f64,
}

/// The regions' `(speed factor, gust factor)` grid of a following field, blended between
/// region centres.
#[derive(Clone, Debug, PartialEq)]
pub struct WindRegions {
    pub origin_x_m: f64,
    pub origin_z_m: f64,
    pub cell_m: f64,
    pub width: u32,
    pub height: u32,
    /// Row-major, `width × height`.
    pub factors: Vec<(f32, f32)>,
}

impl WindRegions {
    /// The blended factors at a point, as [`WindField::sample`] has them.
    pub fn factors_at(&self, x: f64, z: f64) -> (f32, f32) {
        if self.factors.is_empty() {
            return (1.0, 1.0);
        }
        let axis = |value: f64, origin: f64, count: u32| {
            let c = ((value - origin) / self.cell_m - 0.5).clamp(0.0, f64::from(count - 1));
            let lo = (c.floor() as u32).min(count - 1);
            let hi = (lo + 1).min(count - 1);
            (lo, hi, (c - f64::from(lo)) as f32)
        };
        let (x0, x1, tx) = axis(x, self.origin_x_m, self.width);
        let (z0, z1, tz) = axis(z, self.origin_z_m, self.height);
        let cell = |x: u32, z: u32| self.factors[(z * self.width + x) as usize];
        let (a, b, c, d) = (cell(x0, z0), cell(x1, z0), cell(x0, z1), cell(x1, z1));
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        (
            mix(mix(a.0, b.0, tx), mix(c.0, d.0, tx), tz),
            mix(mix(a.1, b.1, tx), mix(c.1, d.1, tx), tz),
        )
    }
}

/// What [`WindField::sample`] reads at one game time ([`WindField::frame`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WindFrame {
    pub t_game_s: f64,
    /// This epoch's flow and the next one's (the same steady flow twice for a field that
    /// follows no weather).
    pub flows: [WindFlow; 2],
    /// Progress through the turn to the next epoch's flow, `(0, 1]` inside it; at or below 0
    /// the next flow is not used. Its weight is `turn² (3 − 2 turn)`.
    pub turn: f32,
    pub gust_key: u64,
    pub turbulence_key: u64,
    pub gust_boost: f32,
    /// The regions' factors of a field that follows a weather grid.
    pub regions: Option<WindRegions>,
}

impl WindWeather {
    /// [`Self::draw`], from the cache when `epoch` is in it.
    fn drawn(&self, epoch: i64) -> (Vec3, f32) {
        match epoch.checked_sub(self.first_epoch) {
            Some(k) if (0..DRAWS_CACHED as i64).contains(&k) => self.draws[k as usize],
            _ => self.draw(epoch),
        }
    }

    /// The prevailing wind of one epoch: a compass bin drawn by the rose's weights, a
    /// direction within that bin, and the bin's speed give or take a quarter. Returns the unit
    /// direction the wind blows toward and its speed.
    fn draw(&self, epoch: i64) -> (Vec3, f32) {
        let rng = HashRng::new(self.seed);
        let e = epoch as u64;
        let total: f32 = self.rose.weight.iter().map(|w| w.max(0.0)).sum();
        let mut at = rng.f32(e, 0, ROSE_BIN_STREAM) * total;
        let mut bin = 0;
        for (index, weight) in self.rose.weight.iter().enumerate() {
            let weight = weight.max(0.0);
            if weight > 0.0 {
                bin = index;
                if at < weight {
                    break;
                }
                at -= weight;
            }
        }
        // The rose names where the wind comes from, clockwise from north; north is -Z.
        let from =
            (bin as f32 + rng.f32(e, 0, ROSE_ANGLE_STREAM) - 0.5) * (core::f32::consts::TAU / 8.0);
        let (sin, cos) = (
            euc_math::det::soft::sin(from),
            euc_math::det::soft::cos(from),
        );
        let speed =
            self.rose.speed_m_s[bin].max(0.0) * (0.75 + 0.5 * rng.f32(e, 0, ROSE_SPEED_STREAM));
        (Vec3::new(-sin, 0.0, cos), speed)
    }

    /// `(speed factor, gust factor)` at a point: the four nearest regions' blended by the
    /// distance to their centres, as the weather is.
    fn factors_at(&self, x: f64, z: f64) -> (f32, f32) {
        if self.cells.is_empty() {
            return (1.0, 1.0);
        }
        let axis = |value: f64, origin: f64, count: u32| {
            let c = ((value - origin) / self.cell_m - 0.5).clamp(0.0, f64::from(count - 1));
            let lo = (c.floor() as u32).min(count - 1);
            let hi = (lo + 1).min(count - 1);
            (lo, hi, (c - f64::from(lo)) as f32)
        };
        let (x0, x1, tx) = axis(x, self.origin_x_m, self.width);
        let (z0, z1, tz) = axis(z, self.origin_z_m, self.height);
        let cell = |x: u32, z: u32| self.cells[(z * self.width + x) as usize];
        let (a, b, c, d) = (cell(x0, z0), cell(x1, z0), cell(x0, z1), cell(x1, z1));
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        (
            mix(mix(a.0, b.0, tx), mix(c.0, d.0, tx), tz),
            mix(mix(a.1, b.1, tx), mix(c.1, d.1, tx), tz),
        )
    }
}

fn finite_or_zero(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

const HASH_X: u64 = 0x9e37_79b9_7f4a_7c15;
const HASH_Z: u64 = 0xc2b2_ae3d_27d4_eb4f;
const HASH_T: u64 = 0x1656_67b1_9e37_79f9;

/// Mixes a lattice point into 64 well-spread bits (SplitMix64 finaliser).
#[cfg(test)]
fn hash(key: u64, x: i64, z: i64, t: i64) -> u64 {
    finalise(
        key ^ (x as u64).wrapping_mul(HASH_X)
            ^ (z as u64).wrapping_mul(HASH_Z)
            ^ (t as u64).wrapping_mul(HASH_T),
    )
}

/// The SplitMix64 finaliser.
#[inline]
fn finalise(mut h: u64) -> u64 {
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// Two channels of smooth value noise in `[-1, 1]` on a 3D lattice.
fn value_noise(key: u64, x: f64, z: f64, t: f64) -> (f32, f32) {
    let (x0, z0, t0) = (x.floor(), z.floor(), t.floor());
    let (fx, fz, ft) = (
        smooth((x - x0) as f32),
        smooth((z - z0) as f32),
        smooth((t - t0) as f32),
    );
    let (ix, iz, it) = (x0 as i64, z0 as i64, t0 as i64);
    // `hash` mixes each axis by its own product, so the corners share six of them.
    let axis = |i: i64, m: u64| {
        [
            (i as u64).wrapping_mul(m),
            (i.wrapping_add(1) as u64).wrapping_mul(m),
        ]
    };
    let (hx, hz, ht) = (axis(ix, HASH_X), axis(iz, HASH_Z), axis(it, HASH_T));
    let mut a = [0.0f32; 8];
    let mut b = [0.0f32; 8];
    for corner in 0..8usize {
        let h = finalise(key ^ hx[corner & 1] ^ hz[(corner >> 1) & 1] ^ ht[(corner >> 2) & 1]);
        a[corner] = unit(h as u32);
        b[corner] = unit((h >> 32) as u32);
    }
    (trilerp(&a, fx, fz, ft), trilerp(&b, fx, fz, ft))
}

fn unit(bits: u32) -> f32 {
    (bits >> 8) as f32 / ((1u32 << 23) as f32) - 1.0
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn trilerp(c: &[f32; 8], fx: f32, fz: f32, ft: f32) -> f32 {
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(c[0], c[1], fx);
    let x10 = lerp(c[2], c[3], fx);
    let x01 = lerp(c[4], c[5], fx);
    let x11 = lerp(c[6], c[7], fx);
    lerp(lerp(x00, x10, fz), lerp(x01, x11, fz), ft)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, z))
    }

    #[test]
    fn speed_rises_with_height_everywhere() {
        let field = WindField::default();
        for i in 0..200 {
            let pos = at(i as f64 * 7.3 - 300.0, i as f64 * -3.1);
            let t = i as f64 * 0.37;
            let mut last = -1.0f32;
            for step in 0..40 {
                let h = step as f32 * 8.0;
                let speed = field.sample(pos, h, t).velocity_m_s.length();
                assert!(speed >= last, "speed fell at {h} m: {speed} < {last}");
                last = speed;
            }
        }
        assert!(field.mean_speed_at(60.0) > field.mean_speed_at(2.0) * 1.5);
    }

    #[test]
    fn sample_is_pure_and_seeded() {
        let a = WindField::default();
        let b = WindField::new(WindProfile::default()).unwrap();
        let other = WindField::new(WindProfile {
            seed: 7,
            ..WindProfile::default()
        })
        .unwrap();
        let mut differs = false;
        for i in 0..10_000 {
            let pos = at(i as f64 * 1.7, i as f64 * 0.9);
            let h = (i % 50) as f32;
            let t = i as f64 * 0.05;
            let sa = a.sample(pos, h, t);
            let sb = b.sample(pos, h, t);
            assert_eq!(sa.velocity_m_s.x.to_bits(), sb.velocity_m_s.x.to_bits());
            assert_eq!(sa.velocity_m_s.y.to_bits(), sb.velocity_m_s.y.to_bits());
            assert_eq!(sa.velocity_m_s.z.to_bits(), sb.velocity_m_s.z.to_bits());
            differs |= other.sample(pos, h, t).velocity_m_s != sa.velocity_m_s;
        }
        assert!(differs, "a different seed should give different gusts");
    }

    #[test]
    fn gusts_change_over_time_and_stay_bounded() {
        let field = WindField::default();
        let pos = at(12.0, -4.0);
        let mut min = f32::MAX;
        let mut max = f32::MIN;
        for i in 0..2_000 {
            let s = field.sample(pos, 30.0, i as f64 * 0.1);
            min = min.min(s.gust);
            max = max.max(s.gust);
            assert!(s.gust.abs() <= field.profile().gust_strength + 1e-6);
            assert!(s.velocity_m_s.dot(field.direction()) > 0.0);
        }
        assert!(max - min > 0.2, "gusts should come and go: {min}..{max}");
    }

    #[test]
    fn gust_boost_adds_a_gust_everywhere() {
        let mut field = WindField::new(WindProfile {
            turbulence_strength: 0.0,
            ..WindProfile::default()
        })
        .unwrap();
        let calm = field.sample(at(3.0, 4.0), 50.0, 2.0);
        field.set_gust_boost(0.5);
        assert_eq!(field.gust_boost(), 0.5);
        let gusting = field.sample(at(3.0, 4.0), 50.0, 2.0);
        assert!((gusting.gust - calm.gust - 0.5).abs() < 1e-6);
        let mean = field.mean_speed_at(50.0);
        let gained = gusting.velocity_m_s.length() - calm.velocity_m_s.length();
        assert!(
            (gained - mean * 0.5).abs() < 1e-3,
            "{gained} vs {}",
            mean * 0.5
        );
        field.set_gust_boost(f32::NAN);
        assert_eq!(field.gust_boost(), 0.0);
        field.set_gust_boost(-2.0);
        assert_eq!(field.sample(at(3.0, 4.0), 50.0, 2.0), calm);
    }

    #[test]
    fn noise_corners_are_the_lattice_hash() {
        // value_noise shares each axis's product between corners; it must be `hash` exactly.
        for k in 0..500i64 {
            let (x, z, t) = (
                k as f64 * 0.37 - 90.0,
                k as f64 * -1.13 + 7.0,
                k as f64 * 0.05,
            );
            let key = (k as u64).wrapping_mul(0x9e37_79b9);
            let (x0, z0, t0) = (x.floor(), z.floor(), t.floor());
            let (fx, fz, ft) = (
                smooth((x - x0) as f32),
                smooth((z - z0) as f32),
                smooth((t - t0) as f32),
            );
            let (mut a, mut b) = ([0.0f32; 8], [0.0f32; 8]);
            for corner in 0..8usize {
                let h = hash(
                    key,
                    x0 as i64 + (corner & 1) as i64,
                    z0 as i64 + ((corner >> 1) & 1) as i64,
                    t0 as i64 + ((corner >> 2) & 1) as i64,
                );
                a[corner] = unit(h as u32);
                b[corner] = unit((h >> 32) as u32);
            }
            let want = (trilerp(&a, fx, fz, ft), trilerp(&b, fx, fz, ft));
            let got = value_noise(key, x, z, t);
            assert_eq!(
                (got.0.to_bits(), got.1.to_bits()),
                (want.0.to_bits(), want.1.to_bits())
            );
        }
    }

    #[test]
    fn batch_matches_single_samples() {
        let field = WindField::default();
        let queries: Vec<WindQuery> = (0..64)
            .map(|i| WindQuery {
                pos: at(i as f64, 3.0 * i as f64),
                altitude_m: i as f32,
                t_game_s: i as f64 * 0.25,
            })
            .collect();
        let mut out = vec![WindSample::default(); 64];
        field.sample_batch(&queries, &mut out);
        for (q, s) in queries.iter().zip(&out) {
            assert_eq!(*s, field.sample(q.pos, q.altitude_m, q.t_game_s));
        }
        let mut short = vec![WindSample::default(); 3];
        field.sample_batch(&queries, &mut short);
        assert_eq!(short[2], out[2]);
    }

    #[test]
    fn profile_round_trips_and_rejects_bad_data() {
        let profile = WindProfile {
            speed_m_s: 9.0,
            direction_xz: [0.0, 2.0],
            ..WindProfile::default()
        };
        let text = profile.to_ron().unwrap();
        let field = WindField::from_ron(&text).unwrap();
        assert_eq!(field.profile(), &profile);
        assert!((field.direction().z - 1.0).abs() < 1e-6);
        assert!(matches!(
            WindProfile::from_ron("(version: 9)"),
            Err(EnvError::BadVersion(9))
        ));
        assert!(matches!(
            WindProfile::from_ron("(height_profile: [(0.0, 1.0), (5.0, 0.5)])"),
            Err(EnvError::BadProfile(_))
        ));
        assert!(matches!(
            WindProfile::from_ron("(speed_m_s: -1.0)"),
            Err(EnvError::BadProfile(_))
        ));
        assert!(matches!(
            WindProfile::from_ron("not ron"),
            Err(EnvError::Parse(_))
        ));
    }

    #[test]
    fn odd_inputs_do_not_panic() {
        let field = WindField::default();
        let s = field.sample(
            WorldPos(DVec3::new(f64::NAN, 0.0, 1e300)),
            f32::NAN,
            f64::NAN,
        );
        assert!(s.velocity_m_s.length().is_finite());
        assert_eq!(
            WindField::calm().sample(at(1.0, 2.0), 50.0, 3.0),
            WindSample::default()
        );
        let far = field.sample(at(4.0e9, -4.0e9), 1.0e6, 1.0e9);
        assert!(far.velocity_m_s.length().is_finite());
    }
}
