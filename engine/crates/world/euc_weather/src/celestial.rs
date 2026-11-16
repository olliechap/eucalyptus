//! The celestial model: where the sun, the moon and the stars are (WTHR-02).
//!
//! The sun follows the simplified NOAA solar position equations (the NOAA Solar Calculator's
//! form of Meeus), the moon a low-order series (the Astronomical Almanac's low-precision
//! formulae) with the observer's parallax taken out. Every transcendental goes through
//! [`euc_math::det::soft`], which is built from IEEE basic operations only, so a server and its
//! clients on any platform compute the same bits.
//!
//! # Directions
//!
//! World space is Y-up with north along −Z and east along +X (math spec, the 2D mapping). A
//! body at azimuth `a` (clockwise from north) and elevation `e` is at
//! `(sin a · cos e, sin e, −cos a · cos e)`. Elevations are geometric: refraction near the
//! horizon is the sky renderer's to add.
//!
//! # The game year
//!
//! A game year is 365 days and every year is the same. The sun's orbit is taken from one
//! reference year starting at [`REFERENCE_JULIAN_DAY`], stretched so that 365 game days carry
//! the sun exactly once around (365.2422 days of orbit): the solstices fall on the same game
//! days every year and nothing jumps at the new year. The hour angle comes from the game
//! clock, not from the stretched orbit, so a game day is one turn of the world. The moon runs
//! on unwrapped game time, so its 29.53-day month carries across years.
//! [`celestial_at_julian_day`] is the same model on real dates, with nothing stretched; the
//! golden table tests go through it.

use euc_ecs::Resource;
use euc_math::det::soft::{atan2_64, cos64, sin64};
use euc_math::Vec3;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::clock::{WorldClock, DAYS_PER_YEAR, SECONDS_PER_DAY};
use crate::EnvError;

/// The Julian day (UT) of the game epoch's orbit: 2001-01-01 00:00 UT, the first day of a
/// year that is not a leap year.
pub const REFERENCE_JULIAN_DAY: f64 = 2_451_910.5;
/// Days of orbit a game year covers: one tropical year.
pub const TROPICAL_YEAR_DAYS: f64 = 365.2422;
/// `env.axial_tilt_deg`'s default: Earth's.
pub const DEFAULT_AXIAL_TILT_DEG: f64 = 23.44;
/// The settings the sky's place comes from.
pub const LATITUDE_SETTING: &str = "env.latitude_deg";
pub const LONGITUDE_SETTING: &str = "env.longitude_deg";
pub const AXIAL_TILT_SETTING: &str = "env.axial_tilt_deg";

const J2000: f64 = 2_451_545.0;
const DEG: f64 = core::f64::consts::PI / 180.0;

/// Where the world sits under its sky. One per world: a streamed map a few hundred kilometres
/// across spans about a degree, which the sky does not show.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct CelestialSettings {
    /// Degrees north, negative for south, `-90..=90`.
    pub latitude_deg: f64,
    /// Degrees east, negative for west, `-180..=180`.
    pub longitude_deg: f64,
    /// Tilt of the world's axis, `0..=90`. 0 gives a world with no seasons.
    pub axial_tilt_deg: f64,
    /// Hours the world clock is ahead of universal time. [`Self::new`] sets local mean time,
    /// `longitude / 15`, which puts the sun at its highest within the equation of time (a
    /// quarter of an hour) of 12:00 on the clock. A world on a civil time zone sets its zone.
    pub utc_offset_hours: f64,
}

impl Resource for CelestialSettings {}

impl Default for CelestialSettings {
    /// 45° north on the prime meridian, Earth's tilt: four clear seasons.
    fn default() -> Self {
        Self::new(45.0, 0.0)
    }
}

impl CelestialSettings {
    /// A world at `latitude_deg`, `longitude_deg` on local mean time with Earth's tilt. Values
    /// out of range are clamped; a non-finite one reads as 0.
    pub fn new(latitude_deg: f64, longitude_deg: f64) -> Self {
        let longitude_deg = finite(longitude_deg).clamp(-180.0, 180.0);
        Self {
            latitude_deg: finite(latitude_deg).clamp(-90.0, 90.0),
            longitude_deg,
            axial_tilt_deg: DEFAULT_AXIAL_TILT_DEG,
            utc_offset_hours: longitude_deg / 15.0,
        }
    }

    /// The same place with another axial tilt, clamped to `0..=90`.
    pub fn with_axial_tilt(mut self, axial_tilt_deg: f64) -> Self {
        self.axial_tilt_deg = finite(axial_tilt_deg).clamp(0.0, 90.0);
        self
    }

    /// The same place on a civil time zone, clamped to `-14..=14` hours.
    pub fn with_utc_offset(mut self, utc_offset_hours: f64) -> Self {
        self.utc_offset_hours = finite(utc_offset_hours).clamp(-14.0, 14.0);
        self
    }

    /// The settings with every field in range, as the model reads them.
    pub fn cleaned(&self) -> Self {
        Self {
            latitude_deg: finite(self.latitude_deg).clamp(-90.0, 90.0),
            longitude_deg: finite(self.longitude_deg).clamp(-180.0, 180.0),
            axial_tilt_deg: finite(self.axial_tilt_deg).clamp(0.0, 90.0),
            utc_offset_hours: finite(self.utc_offset_hours).clamp(-14.0, 14.0),
        }
    }

    /// The sky's place from a game's resolved settings: `env.latitude_deg` and
    /// `env.longitude_deg` (text; empty means "use the climate profile's", which the caller
    /// passes as `profile`, or [`Self::default`]'s when there is none) and
    /// `env.axial_tilt_deg`. The clock is on local mean time. Text that is not a number in
    /// range is an error.
    pub fn from_settings(
        values: &euc_reflect::settings::Resolved,
        profile: Option<(f64, f64)>,
    ) -> Result<Self, EnvError> {
        let fallback = Self::default();
        let (profile_lat, profile_lon) =
            profile.unwrap_or((fallback.latitude_deg, fallback.longitude_deg));
        let latitude = degrees_setting(values, LATITUDE_SETTING, 90.0)?.unwrap_or(profile_lat);
        let longitude = degrees_setting(values, LONGITUDE_SETTING, 180.0)?.unwrap_or(profile_lon);
        let mut settings = Self::new(latitude, longitude);
        if let Some(value) = values.get(AXIAL_TILT_SETTING) {
            match value.as_f64() {
                Some(tilt) if (0.0..=90.0).contains(&tilt) => settings.axial_tilt_deg = tilt,
                _ => {
                    return Err(EnvError::BadSetting {
                        key: AXIAL_TILT_SETTING,
                        value: value.to_json().to_string(),
                    })
                }
            }
        }
        Ok(settings)
    }
}

/// A latitude or longitude setting: text holding a number within `±limit`, or empty for unset.
fn degrees_setting(
    values: &euc_reflect::settings::Resolved,
    key: &'static str,
    limit: f64,
) -> Result<Option<f64>, EnvError> {
    let Some(value) = values.get(key) else {
        return Ok(None);
    };
    let bad = || EnvError::BadSetting {
        key,
        value: value.to_json().to_string(),
    };
    let parsed = match value.as_str() {
        Some(text) if text.trim().is_empty() => return Ok(None),
        Some(text) => text.trim().parse::<f64>().map_err(|_| bad())?,
        None => value.as_f64().ok_or_else(bad)?,
    };
    if parsed.is_finite() && (-limit..=limit).contains(&parsed) {
        Ok(Some(parsed))
    } else {
        Err(bad())
    }
}

/// Where one body is in the sky.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct SkyPosition {
    /// Unit vector from the observer to the body as `[x, y, z]`, world space (Y up, north −Z,
    /// east +X). [`Self::direction`] gives it as a `Vec3`.
    pub to_body: [f32; 3],
    /// Degrees clockwise from north, `[0, 360)`.
    pub azimuth_deg: f32,
    /// Degrees above the horizon, negative below, without refraction.
    pub elevation_deg: f32,
}

impl SkyPosition {
    /// The position at an azimuth and elevation in degrees.
    pub fn from_angles(azimuth_deg: f64, elevation_deg: f64) -> Self {
        let (a, e) = (azimuth_deg * DEG, elevation_deg * DEG);
        Self::from_enu(sin64(a) * cos64(e), cos64(a) * cos64(e), sin64(e))
    }

    fn from_enu(east: f64, north: f64, up: f64) -> Self {
        let length = (east * east + north * north + up * up).sqrt();
        let (east, north, up) = if length > 0.0 {
            (east / length, north / length, up / length)
        } else {
            (0.0, 0.0, 1.0)
        };
        let horizontal = (east * east + north * north).sqrt();
        let azimuth = if horizontal > 1e-12 {
            wrap_degrees(atan2_64(east, north) / DEG)
        } else {
            0.0
        };
        Self {
            to_body: [east as f32, up as f32, -north as f32],
            azimuth_deg: azimuth as f32,
            elevation_deg: (atan2_64(up, horizontal) / DEG) as f32,
        }
    }

    /// Unit vector from the observer to the body, world space.
    pub fn direction(&self) -> Vec3 {
        Vec3::new(self.to_body[0], self.to_body[1], self.to_body[2])
    }

    /// Whether the body is above the geometric horizon.
    pub fn is_up(&self) -> bool {
        self.elevation_deg > 0.0
    }
}

/// The sky at one instant: sun, moon and stars. A resource the plugin refreshes each tick;
/// [`celestial`] computes one without a world.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct CelestialState {
    pub sun: SkyPosition,
    pub moon: SkyPosition,
    /// Where the moon is in its cycle, `[0, 1)`: 0 new, 0.25 first quarter, 0.5 full.
    pub moon_phase: f32,
    /// The lit share of the moon's disc, `0..=1`.
    pub moon_illumination: f32,
    /// Unit vector to the celestial pole the stars turn about (the north one), world space,
    /// as `[x, y, z]`.
    pub celestial_pole: [f32; 3],
    /// Local sidereal time as an angle in radians, `[0, 2π)`: how far the star field has
    /// turned about [`Self::celestial_pole`]. A star of right ascension `ra` is on the
    /// meridian when this equals `ra`.
    pub sidereal_angle_rad: f32,
}

impl Resource for CelestialState {}

impl Default for CelestialState {
    fn default() -> Self {
        celestial(&WorldClock::default(), &CelestialSettings::default())
    }
}

/// The sun's orbit at one instant, in degrees.
struct Sun {
    /// Apparent ecliptic longitude.
    longitude: f64,
    right_ascension: f64,
    declination: f64,
    /// Apparent minus mean solar time, in minutes.
    equation_of_time_min: f64,
}

/// The NOAA solar equations at `t` Julian centuries from J2000, for an axis tilted `tilt`
/// degrees.
fn sun_orbit(t: f64, tilt: f64) -> Sun {
    let mean_longitude = wrap_degrees(280.466_46 + t * (36_000.769_83 + t * 0.000_303_2));
    let mean_anomaly = 357.529_11 + t * (35_999.050_29 - 0.000_153_7 * t);
    let eccentricity = 0.016_708_634 - t * (0.000_042_037 + 0.000_000_126_7 * t);
    let m = mean_anomaly * DEG;
    let centre = sin64(m) * (1.914_602 - t * (0.004_817 + 0.000_014 * t))
        + sin64(2.0 * m) * (0.019_993 - 0.000_101 * t)
        + sin64(3.0 * m) * 0.000_289;
    let true_longitude = mean_longitude + centre;
    let longitude = true_longitude - 0.005_69 - 0.004_78 * sin64((125.04 - 1_934.136 * t) * DEG);
    let (l, eps) = (longitude * DEG, tilt * DEG);
    let declination = asin(sin64(eps) * sin64(l)) / DEG;
    let right_ascension = wrap_degrees(atan2_64(cos64(eps) * sin64(l), cos64(l)) / DEG);
    let half = sin64(eps / 2.0) / cos64(eps / 2.0);
    let y = half * half;
    let l0 = mean_longitude * DEG;
    let equation = y * sin64(2.0 * l0) - 2.0 * eccentricity * sin64(m)
        + 4.0 * eccentricity * y * sin64(m) * cos64(2.0 * l0)
        - 0.5 * y * y * sin64(4.0 * l0)
        - 1.25 * eccentricity * eccentricity * sin64(2.0 * m);
    Sun {
        longitude: wrap_degrees(longitude),
        right_ascension,
        declination,
        equation_of_time_min: 4.0 * equation / DEG,
    }
}

/// The moon seen from the world's centre at `t` Julian centuries from J2000: ecliptic
/// longitude and latitude in degrees and distance in world radii (the Astronomical Almanac's
/// low-precision series: about 0.3° in longitude, 0.2° in latitude).
fn moon_orbit(t: f64) -> (f64, f64, f64) {
    let s = |a: f64, b: f64| sin64((a + b * t) * DEG);
    let c = |a: f64, b: f64| cos64((a + b * t) * DEG);
    let longitude = 218.32 + 481_267.881 * t + 6.29 * s(135.0, 477_198.87)
        - 1.27 * s(259.3, -413_335.36)
        + 0.66 * s(235.7, 890_534.22)
        + 0.21 * s(269.9, 954_397.74)
        - 0.19 * s(357.5, 35_999.05)
        - 0.11 * s(186.5, 966_404.03);
    let latitude = 5.13 * s(93.3, 483_202.02) + 0.28 * s(228.2, 960_400.89)
        - 0.28 * s(318.3, 6_003.15)
        - 0.17 * s(217.6, -407_332.21);
    let parallax = 0.950_8
        + 0.051_8 * c(135.0, 477_198.87)
        + 0.009_5 * c(259.3, -413_335.36)
        + 0.007_8 * c(235.7, 890_534.22)
        + 0.002_8 * c(269.9, 954_397.74);
    (
        wrap_degrees(longitude),
        latitude,
        1.0 / sin64(parallax * DEG),
    )
}

/// The shared model. `t_sun` and `t_moon` are Julian centuries from J2000 for each orbit;
/// `ut_minutes` is universal time of day in minutes (any real number; it is wrapped).
fn sky(t_sun: f64, t_moon: f64, ut_minutes: f64, settings: &CelestialSettings) -> CelestialState {
    let place = settings.cleaned();
    let (lat, tilt) = (place.latitude_deg * DEG, place.axial_tilt_deg * DEG);
    let (sin_lat, cos_lat) = (sin64(lat), cos64(lat));
    let sun = sun_orbit(t_sun, place.axial_tilt_deg);

    // True solar time gives the sun's hour angle; the stars follow from it.
    let solar_minutes =
        (ut_minutes + sun.equation_of_time_min + 4.0 * place.longitude_deg).rem_euclid(1440.0);
    let sun_hour_angle = solar_minutes / 4.0 - 180.0;
    let sidereal = wrap_degrees(sun_hour_angle + sun.right_ascension);
    let sun_position = horizontal(
        sun.declination * DEG,
        sun_hour_angle * DEG,
        sin_lat,
        cos_lat,
    );

    // The moon, from the world's centre, then from the observer's place on its surface.
    let (moon_longitude, moon_latitude, distance) = moon_orbit(t_moon);
    let (ml, mb) = (moon_longitude * DEG, moon_latitude * DEG);
    let (x, y_ecl, z_ecl) = (cos64(mb) * cos64(ml), cos64(mb) * sin64(ml), sin64(mb));
    let y = y_ecl * cos64(tilt) - z_ecl * sin64(tilt);
    let z = y_ecl * sin64(tilt) + z_ecl * cos64(tilt);
    let st = sidereal * DEG;
    let (tx, ty, tz) = (
        distance * x - cos_lat * cos64(st),
        distance * y - cos_lat * sin64(st),
        distance * z - sin_lat,
    );
    let moon_ra = atan2_64(ty, tx);
    let moon_dec = atan2_64(tz, (tx * tx + ty * ty).sqrt());
    let moon_position = horizontal(moon_dec, st - moon_ra, sin_lat, cos_lat);

    // Phase from the moon's elongation from the sun along the ecliptic; the lit share from
    // the full angle between them.
    let elongation = wrap_degrees(moon_longitude - sun.longitude);
    let separation = cos64(mb) * cos64(elongation * DEG);
    CelestialState {
        sun: sun_position,
        moon: moon_position,
        moon_phase: ((elongation / 360.0) as f32).min(1.0 - f32::EPSILON),
        moon_illumination: (((1.0 - separation) / 2.0) as f32).clamp(0.0, 1.0),
        // The pole is due north, as high as the latitude.
        celestial_pole: [0.0, sin_lat as f32, -cos_lat as f32],
        sidereal_angle_rad: ((sidereal * DEG) as f32).min(core::f32::consts::TAU.next_down()),
    }
}

/// A body of declination `dec` at hour angle `hour_angle` (radians, positive after it has
/// crossed the meridian), seen from a latitude.
fn horizontal(dec: f64, hour_angle: f64, sin_lat: f64, cos_lat: f64) -> SkyPosition {
    let (sin_dec, cos_dec) = (sin64(dec), cos64(dec));
    let (sin_h, cos_h) = (sin64(hour_angle), cos64(hour_angle));
    SkyPosition::from_enu(
        -cos_dec * sin_h,
        sin_dec * cos_lat - cos_dec * sin_lat * cos_h,
        sin_dec * sin_lat + cos_dec * cos_lat * cos_h,
    )
}

/// The sky for a game clock. A pure function: the same clock and settings give the same bits
/// on every machine. See the module docs for how the 365-day game year maps onto the orbit.
pub fn celestial(clock: &WorldClock, settings: &CelestialSettings) -> CelestialState {
    let offset_hours = settings.cleaned().utc_offset_hours;
    // Universal time in days since the epoch; slightly negative at the epoch east of Greenwich.
    let ut_days = clock.seconds() / SECONDS_PER_DAY - offset_hours / 24.0;
    let year = f64::from(DAYS_PER_YEAR);
    let year_fraction = ut_days.rem_euclid(year) / year;
    let t_sun = (REFERENCE_JULIAN_DAY + year_fraction * TROPICAL_YEAR_DAYS - J2000) / 36_525.0;
    let t_moon = (REFERENCE_JULIAN_DAY + ut_days - J2000) / 36_525.0;
    let ut_minutes = clock.seconds_of_day() / 60.0 - offset_hours * 60.0;
    sky(t_sun, t_moon, ut_minutes, settings)
}

/// The sky on a real date: `julian_day_ut` is a Julian day in universal time. The same model
/// as [`celestial`] with nothing stretched, for a game set on real dates and for the golden
/// tables. `utc_offset_hours` is not used: the instant is already universal.
pub fn celestial_at_julian_day(julian_day_ut: f64, settings: &CelestialSettings) -> CelestialState {
    let jd = finite(julian_day_ut);
    let t = (jd - J2000) / 36_525.0;
    let ut_minutes = (jd + 0.5).rem_euclid(1.0) * 1440.0;
    sky(t, t, ut_minutes, settings)
}

fn asin(x: f64) -> f64 {
    let x = x.clamp(-1.0, 1.0);
    atan2_64(x, (1.0 - x * x).sqrt())
}

fn wrap_degrees(degrees: f64) -> f64 {
    let wrapped = degrees.rem_euclid(360.0);
    if wrapped < 360.0 {
        wrapped
    } else {
        0.0
    }
}

fn finite(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}
