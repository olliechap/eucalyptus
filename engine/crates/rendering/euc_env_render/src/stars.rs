//! The star field (ENV-03): a catalogue of stars by right ascension, declination, magnitude and
//! colour index, and where each one stands in the world's sky for a
//! [`euc_weather::CelestialState`].
//!
//! The engine ships no catalogue. [`StarCatalogue::procedural`] makes a field with the counts
//! by magnitude of the naked-eye sky from a seed, which is what the sky draws until a game
//! gives its own with [`StarCatalogue::from_bytes`] (a real catalogue, or an invented sky).

use euc_math::{Rng, StreamId, Vec3};

/// One star.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Star {
    /// Right ascension in radians, `[0, 2 pi)`.
    pub ra_rad: f32,
    /// Declination in radians, `-pi/2..=pi/2`, positive toward the celestial pole.
    pub dec_rad: f32,
    /// Apparent visual magnitude: lower is brighter.
    pub magnitude: f32,
    /// The B-V colour index: about -0.3 for blue stars, 0.65 for the sun, 1.5 and up for red.
    pub bv: f32,
}

/// Why star catalogue bytes were refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StarError {
    #[error("not a star catalogue: bad magic")]
    BadMagic,
    #[error("star catalogue version {0} is newer than this build reads")]
    BadVersion(u16),
    #[error("star catalogue is {got} bytes, but its header needs {want}")]
    BadLength { want: usize, got: usize },
    #[error("star {0} has a value that is not finite or is out of range")]
    BadStar(u32),
}

/// A set of stars. Binary form: `EUST`, a `u16` version, two zero bytes, a `u32` count, then
/// four little-endian `f32`s a star (right ascension, declination, magnitude, B-V).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StarCatalogue {
    stars: Vec<Star>,
}

const MAGIC: &[u8; 4] = b"EUST";
const HEADER: usize = 12;
const RECORD: usize = 16;

impl StarCatalogue {
    /// The format version [`Self::to_bytes`] writes.
    pub const VERSION: u16 = 1;
    /// Stars in the naked-eye sky, to magnitude 6.5: the default count.
    pub const NAKED_EYE_COUNT: u32 = 9_110;
    /// The faintest magnitude [`Self::procedural`] makes.
    pub const FAINTEST_MAGNITUDE: f32 = 6.5;
    /// The most stars a catalogue may hold.
    pub const MAX_STARS: u32 = 1 << 20;

    /// A catalogue of `stars`. Stars with a value that is not finite are dropped.
    pub fn new(stars: Vec<Star>) -> Self {
        let mut stars: Vec<Star> = stars.into_iter().filter(valid).collect();
        stars.truncate(Self::MAX_STARS as usize);
        Self { stars }
    }

    /// A made-up sky: `count` stars spread evenly over the sphere, with the naked-eye sky's
    /// counts by magnitude (three times as many stars for each magnitude fainter, down to
    /// 6.5) and its spread of colours. The same seed gives the same sky on every machine.
    pub fn procedural(seed: u64, count: u32) -> Self {
        let mut rng = Rng::stream(seed, StreamId::from_name("env.stars"));
        let count = count.min(Self::MAX_STARS);
        let mut stars = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let ra_rad = rng.f32() * std::f32::consts::TAU;
            let dec_rad = (rng.f32() * 2.0 - 1.0).clamp(-1.0, 1.0).asin();
            // The share of stars brighter than m grows as 10^(0.51 m).
            let u = rng.f32().max(1e-6);
            let magnitude = (Self::FAINTEST_MAGNITUDE + u.log10() / 0.51).max(-1.5);
            let bv = -0.2 + 1.6 * (rng.f32() + rng.f32() + rng.f32()) / 3.0;
            stars.push(Star {
                ra_rad,
                dec_rad,
                magnitude,
                bv,
            });
        }
        Self { stars }
    }

    pub fn stars(&self) -> &[Star] {
        &self.stars
    }

    pub fn len(&self) -> usize {
        self.stars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stars.is_empty()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + self.stars.len() * RECORD);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&Self::VERSION.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&(self.stars.len() as u32).to_le_bytes());
        for s in &self.stars {
            for v in [s.ra_rad, s.dec_rad, s.magnitude, s.bv] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, StarError> {
        if bytes.len() < HEADER || &bytes[..4] != MAGIC {
            return Err(StarError::BadMagic);
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version > Self::VERSION {
            return Err(StarError::BadVersion(version));
        }
        let count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let want = HEADER + (count.min(Self::MAX_STARS) as usize) * RECORD;
        if count > Self::MAX_STARS || bytes.len() != want {
            return Err(StarError::BadLength {
                want,
                got: bytes.len(),
            });
        }
        let mut stars = Vec::with_capacity(count as usize);
        for (i, record) in bytes[HEADER..].as_chunks::<RECORD>().0.iter().enumerate() {
            let f = |k: usize| {
                f32::from_le_bytes([
                    record[k * 4],
                    record[k * 4 + 1],
                    record[k * 4 + 2],
                    record[k * 4 + 3],
                ])
            };
            let star = Star {
                ra_rad: f(0),
                dec_rad: f(1),
                magnitude: f(2),
                bv: f(3),
            };
            if !valid(&star) {
                return Err(StarError::BadStar(i as u32));
            }
            stars.push(star);
        }
        Ok(Self { stars })
    }

    /// The stars as the GPU reads them: eight `f32`s each, a unit direction in the equatorial
    /// frame (`z` toward the pole, `x` toward right ascension 0) then linear colour times
    /// illuminance in lux.
    pub(crate) fn to_gpu(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.stars.len() * 32);
        for s in &self.stars {
            let (sin_d, cos_d) = s.dec_rad.sin_cos();
            let (sin_a, cos_a) = s.ra_rad.sin_cos();
            let lux = star_illuminance_lux(s.magnitude);
            let c = star_color(s.bv);
            for v in [
                cos_d * cos_a,
                cos_d * sin_a,
                sin_d,
                0.0,
                c[0] * lux,
                c[1] * lux,
                c[2] * lux,
                0.0,
            ] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }
}

fn valid(s: &Star) -> bool {
    s.ra_rad.is_finite()
        && s.dec_rad.is_finite()
        && s.dec_rad.abs() <= std::f32::consts::FRAC_PI_2 + 1e-4
        && s.magnitude.is_finite()
        && (-30.0..=30.0).contains(&s.magnitude)
        && s.bv.is_finite()
}

/// Illuminance a star of `magnitude` gives outside the atmosphere, in lux: 2.54 microlux at
/// magnitude 0, a hundred times less every five magnitudes.
pub fn star_illuminance_lux(magnitude: f32) -> f32 {
    2.54e-6 * 10f32.powf(-0.4 * magnitude)
}

/// Linear colour at luminance 1 for a B-V colour index: the star's temperature by
/// Ballesteros' formula, then a black body at three wavelengths against one at 6500 K.
pub fn star_color(bv: f32) -> [f32; 3] {
    let bv = if bv.is_finite() {
        bv.clamp(-0.4, 2.0)
    } else {
        0.65
    };
    let kelvin = 4_600.0 * (1.0 / (0.92 * bv + 1.7) + 1.0 / (0.92 * bv + 0.62));
    // Planck's law without its constant, in nanometres; hc / k is 1.4388e7 nm K.
    let planck = |nm: f32, t: f32| 1.0 / (nm.powi(5) * ((1.4388e7 / (nm * t)).exp() - 1.0));
    let c = [610.0f32, 550.0, 465.0].map(|nm| planck(nm, kelvin) / planck(nm, 6_500.0));
    let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    c.map(|v| v / luma.max(1e-12))
}

/// The equatorial frame's axes in world space for a sky whose pole is at `celestial_pole`
/// and whose stars have turned `sidereal_angle_rad` about it: where right ascension 0 on the
/// celestial equator is, where right ascension six hours is, and the pole. A star on the
/// meridian has the sidereal angle as its right ascension; later the turn carries it west.
pub fn star_basis(celestial_pole: Vec3, sidereal_angle_rad: f32) -> [Vec3; 3] {
    let pole = if celestial_pole.length() < 1e-6 {
        Vec3::Y
    } else {
        celestial_pole.normalize_or_zero()
    };
    // East is pole x up; at a pole of the world any level direction serves.
    let east = pole.cross(Vec3::Y);
    let west = if east.length() < 1e-5 {
        Vec3::new(-1.0, 0.0, 0.0)
    } else {
        -east.normalize_or_zero()
    };
    // Where the celestial equator crosses the meridian.
    let meridian = pole.cross(west);
    let (sin, cos) = sidereal_angle_rad.sin_cos();
    [
        meridian * cos + west * sin,
        meridian * sin - west * cos,
        pole,
    ]
}

/// The unit direction to a star, world space.
pub fn star_direction(basis: &[Vec3; 3], ra_rad: f32, dec_rad: f32) -> Vec3 {
    let (sin_d, cos_d) = dec_rad.sin_cos();
    let (sin_a, cos_a) = ra_rad.sin_cos();
    (basis[0] * (cos_d * cos_a) + basis[1] * (cos_d * sin_a) + basis[2] * sin_d).normalize_or_zero()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-5
    }

    #[test]
    fn stars_turn_about_the_pole() {
        // Latitude 45 north: the pole is due north (-Z), 45 degrees up.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let pole = Vec3::new(0.0, s, -s);
        let theta = 1.2;
        let basis = star_basis(pole, theta);
        for i in 0..3 {
            assert!((basis[i].length() - 1.0).abs() < 1e-5);
            assert!(basis[i].dot(basis[(i + 1) % 3]).abs() < 1e-5);
        }
        // A star at declination 90 is the pole, whatever its right ascension.
        assert!(close(
            star_direction(&basis, 2.0, std::f32::consts::FRAC_PI_2),
            pole
        ));
        // A star whose right ascension is the sidereal angle is on the meridian: due south
        // for the equator's stars, at 90 - 45 degrees; overhead at declination 45.
        let on_equator = star_direction(&basis, theta, 0.0);
        assert!(close(on_equator, Vec3::new(0.0, s, s)), "{on_equator:?}");
        let overhead = star_direction(&basis, theta, std::f32::consts::FRAC_PI_4);
        assert!(close(overhead, Vec3::Y), "{overhead:?}");
        // Six hours past the meridian an equator star is due west (-X), on the horizon.
        let setting = star_direction(&basis, theta - std::f32::consts::FRAC_PI_2, 0.0);
        assert!(close(setting, Vec3::new(-1.0, 0.0, 0.0)), "{setting:?}");
        // Six hours before, due east.
        let rising = star_direction(&basis, theta + std::f32::consts::FRAC_PI_2, 0.0);
        assert!(close(rising, Vec3::new(1.0, 0.0, 0.0)), "{rising:?}");
        // As the sky turns a star keeps its distance from the pole.
        let star = (0.7, 0.3);
        let before = star_direction(&basis, star.0, star.1);
        let after = star_direction(&star_basis(pole, theta + 0.5), star.0, star.1);
        assert!((before.dot(pole) - after.dot(pole)).abs() < 1e-5 && !close(before, after));
        // At the world's pole, and with no pole at all, the frame is still a frame.
        for odd in [Vec3::Y, Vec3::ZERO, -Vec3::Y] {
            let b = star_basis(odd, 0.3);
            assert!(b.iter().all(|v| (v.length() - 1.0).abs() < 1e-5));
        }
    }

    #[test]
    fn the_sky_agrees_with_time_weather() {
        use euc_weather::{celestial, CelestialSettings, WorldClock};
        let settings = CelestialSettings::new(-33.0, 151.0);
        let state = celestial(&WorldClock::at(0, 80, 22.0), &settings);
        let p = state.celestial_pole;
        let basis = star_basis(Vec3::new(p[0], p[1], p[2]), state.sidereal_angle_rad);
        // The north celestial pole is 33 degrees below a southern observer's horizon.
        let pole = star_direction(&basis, 0.0, std::f32::consts::FRAC_PI_2);
        assert!((pole.y.asin().to_degrees() + 33.0).abs() < 0.01, "{pole:?}");
        // A star on the meridian is due north or south, never east or west.
        let meridian = star_direction(&basis, state.sidereal_angle_rad, 0.2);
        assert!(meridian.x.abs() < 1e-4, "{meridian:?}");
    }

    #[test]
    fn procedural_sky_has_the_naked_eye_counts() {
        let sky = StarCatalogue::procedural(7, StarCatalogue::NAKED_EYE_COUNT);
        assert_eq!(sky.len(), 9_110);
        assert_eq!(sky, StarCatalogue::procedural(7, 9_110));
        assert_ne!(sky, StarCatalogue::procedural(8, 9_110));
        let brighter = |m: f32| sky.stars().iter().filter(|s| s.magnitude < m).count();
        // The real sky has about 50 stars brighter than magnitude 2 and 500 brighter than 4.
        let (two, four) = (brighter(2.0), brighter(4.0));
        assert!((25..=90).contains(&two), "{two}");
        assert!((350..=650).contains(&four), "{four}");
        assert!(sky
            .stars()
            .iter()
            .all(|s| s.magnitude >= -1.5 && s.magnitude <= 6.5));
        // Even over the sphere: half the stars in each hemisphere, within noise.
        let north = sky.stars().iter().filter(|s| s.dec_rad > 0.0).count();
        assert!((4_300..=4_800).contains(&north), "{north}");
        // The fixed seed's first star, so a change to the generator shows.
        let first = sky.stars()[0];
        assert!(first.ra_rad >= 0.0 && first.ra_rad < std::f32::consts::TAU);
        assert_eq!(StarCatalogue::procedural(7, 1).stars()[0], first);
    }

    #[test]
    fn catalogue_bytes_round_trip_and_bad_bytes_are_refused() {
        let sky = StarCatalogue::procedural(3, 100);
        let bytes = sky.to_bytes();
        assert_eq!(bytes.len(), 12 + 100 * 16);
        assert_eq!(StarCatalogue::from_bytes(&bytes).unwrap(), sky);
        assert_eq!(StarCatalogue::from_bytes(b"nope"), Err(StarError::BadMagic));
        let mut newer = bytes.clone();
        newer[4] = 9;
        assert_eq!(
            StarCatalogue::from_bytes(&newer),
            Err(StarError::BadVersion(9))
        );
        assert!(matches!(
            StarCatalogue::from_bytes(&bytes[..bytes.len() - 1]),
            Err(StarError::BadLength { .. })
        ));
        let mut huge = bytes.clone();
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            StarCatalogue::from_bytes(&huge),
            Err(StarError::BadLength { .. })
        ));
        let mut nan = bytes.clone();
        nan[12 + 16 * 5..12 + 16 * 5 + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(StarCatalogue::from_bytes(&nan), Err(StarError::BadStar(5)));
        assert_eq!(
            StarCatalogue::new(vec![Star {
                ra_rad: f32::NAN,
                dec_rad: 0.0,
                magnitude: 1.0,
                bv: 0.0
            }])
            .len(),
            0
        );
        assert_eq!(sky.to_gpu().len(), 100 * 32);
    }

    #[test]
    fn brightness_and_colour_follow_magnitude_and_index() {
        assert!((star_illuminance_lux(0.0) - 2.54e-6).abs() < 1e-9);
        let ratio = star_illuminance_lux(1.0) / star_illuminance_lux(6.0);
        assert!((ratio - 100.0).abs() < 0.01);
        let (blue, sun, red) = (star_color(-0.3), star_color(0.65), star_color(1.6));
        for c in [blue, sun, red] {
            let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            assert!((luma - 1.0).abs() < 1e-4);
        }
        assert!(blue[2] > blue[0] && red[0] > red[2] * 2.0);
        // A sun-like star is near white, a little warm.
        assert!(sun[0] > sun[2] && sun[0] / sun[2] < 1.6, "{sun:?}");
        assert!(star_color(f32::NAN) == sun);
    }
}
