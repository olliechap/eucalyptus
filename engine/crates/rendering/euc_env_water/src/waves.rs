//! The ocean's swell: a sum of Gerstner (trochoidal) waves, drawn from a wind-sea spectrum or
//! given by hand. [`crate::kernel`] evaluates it with IEEE operations only, so every machine
//! computes the same surface bit for bit; the direct `f64` sum ENV-02 built stays here as the
//! reference the kernel is tested against.
//!
//! A Gerstner wave moves water horizontally as well as up, so the surface point above a given
//! `(x, z)` is found by inverting the horizontal displacement with a fixed number of Newton
//! steps. The renderer (ENV-07) takes the same [`GerstnerWave`] list ([`crate::OceanSurface`]) and
//! evaluates the same function of `(x, z)` in its shader, which is why both agree.

use euc_math::det::soft::{cos64, exp64, ln64, sin64};

use crate::cascade::{Cascade, CascadeSea, OceanCascade, Table};
use crate::kernel::{Kernel, KernelWave, BLOCK};
#[cfg(test)]
use crate::trig::sin_cos;
use crate::trig::wrap_turns;
use euc_math::{Rng, StreamId, Vec2, Vec3};
use euc_weather::{WeatherState, WindField};

use crate::WaterError;

/// Standard gravity, m/s².
pub const GRAVITY: f64 = 9.806_65;
/// Most waves one ocean may have.
pub const MAX_WAVES: usize = 32;
/// Waves drawn from a spectrum by default.
pub const DEFAULT_WAVE_COUNT: u8 = 12;
/// The largest total steepness (the sum of `k * chop` over the waves) a wave set may have.
/// Below one the surface never folds over itself, so the horizontal displacement can be
/// inverted; the margin keeps Newton's steps converging fast.
pub const MAX_CHOPPINESS: f32 = 0.9;
/// Newton steps that invert the horizontal displacement. Two leave a residual below a
/// millimetre at [`MAX_CHOPPINESS`] (`newton_converges` in the tests).
pub const NEWTON_STEPS: usize = 2;

const TAU: f64 = std::f64::consts::TAU;
const WAVE_STREAM: StreamId = StreamId::from_name("euc_env_water.ocean.waves");

/// One Gerstner wave. Deep-water dispersion sets its speed: `omega = sqrt(g k)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GerstnerWave {
    /// The way the wave travels on the ground plane: `x` is world X and `y` world Z. Made
    /// unit length when the set is built.
    pub direction: Vec2,
    pub wavelength_m: f32,
    /// Vertical amplitude: the crest stands this far above the mean level.
    pub amplitude_m: f32,
    /// Horizontal amplitude: how far water moves toward the crest. Zero is a sine wave; up to
    /// `amplitude_m` sharpens the crests.
    pub chop_m: f32,
    pub phase_rad: f32,
}

/// A wind-sea spectrum the waves are drawn from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WaveSpectrum {
    /// A fully developed sea (Pierson and Moskowitz 1964): open ocean after a long steady wind.
    PiersonMoskowitz,
    /// A fetch-limited sea (Hasselmann et al. 1973): the wind has blown over `fetch_km` of
    /// water. `peak_enhancement` is JONSWAP's gamma, 3.3 for the mean sea.
    Jonswap {
        fetch_km: f32,
        peak_enhancement: f32,
    },
}

/// The wind the sea is raised by, at 10 m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OceanWind {
    /// The way the wind blows toward on the ground plane (`x` world X, `y` world Z).
    pub direction: Vec2,
    pub speed_mps: f32,
}

impl OceanWind {
    /// No wind: a flat sea.
    pub const CALM: OceanWind = OceanWind {
        direction: Vec2::X,
        speed_mps: 0.0,
    };

    /// The prevailing wind of `wind` at game time `t_game_s`, made stronger or weaker by the
    /// weather's kind at its intensity, as the weather grid scales a region's wind. Gusts and
    /// turbulence are left out: the sea answers the mean wind.
    pub fn from_weather(wind: &WindField, weather: &WeatherState, t_game_s: f64) -> OceanWind {
        let (direction, speed) = wind.prevailing(t_game_s);
        let factor = 1.0 + (weather.kind.wind_factor() - 1.0) * weather.intensity.clamp(0.0, 1.0);
        let flat = Vec2::new(direction.x, direction.z);
        let direction = flat.try_normalize().unwrap_or(Vec2::X);
        OceanWind {
            direction,
            speed_mps: (speed * factor).max(0.0),
        }
    }
}

/// The wind a sea's waves are drawn from, for a renderer that adds the waves too short to be queried
/// ([`crate::OceanWaveState::wind_sea`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindSea {
    pub spectrum: WaveSpectrum,
    /// Its direction made unit, and never too slow to raise waves.
    pub wind: OceanWind,
    pub amplitude_scale: f32,
}

impl WindSea {
    /// The height variance the wind gives waves of angular frequency `omega`, in m² s, the amplitude
    /// scale included.
    pub fn density(&self, omega: f64) -> f64 {
        let wind_mps = f64::from(self.wind.speed_mps);
        let scale = f64::from(self.amplitude_scale);
        let peak = peak_omega(self.spectrum, wind_mps);
        spectrum_density(self.spectrum, wind_mps, omega, peak) * scale * scale
    }
}

/// Where an ocean's waves come from.
#[derive(Clone, Debug, PartialEq)]
pub enum OceanWaves {
    /// Drawn from `spectrum` under `wind`: `count` waves between 0.7 and 2.7 times the peak
    /// frequency, spread `spread` of a quarter turn either side of the wind (0 is a single
    /// direction, 1 is up to 90 degrees), with seeded phases.
    Spectrum {
        spectrum: WaveSpectrum,
        wind: OceanWind,
        count: u8,
        spread: f32,
        /// `0..=MAX_CHOPPINESS`: how sharp the crests are.
        choppiness: f32,
        /// Scales every amplitude: below one for a gentler sea than the wind would raise.
        amplitude_scale: f32,
    },
    /// The game's own waves.
    Waves(Vec<GerstnerWave>),
}

/// The world's ocean: its level and its waves.
#[derive(Clone, Debug, PartialEq)]
pub struct OceanSettings {
    pub sea_level_m: f64,
    /// Seeds the drawn waves' frequencies, directions and phases.
    pub seed: u64,
    pub waves: OceanWaves,
    /// A grid for the sea's short waves, in place of the Gerstner waves of their lengths: hundreds
    /// of waves for the cost of a few. `None`, as first, sums every wave directly. It needs
    /// [`OceanWaves::Spectrum`], carries the height variance of the waves it stands in for, and
    /// spreads them about the wind by `cos^2`, whatever `spread` says. The flow a query gives is
    /// the swell's alone. Call [`crate::WaterWorld::prepare`] once a tick with one.
    pub cascade: Option<OceanCascade>,
    /// The depth reported where no bed is known (see [`crate::WaterBed`]).
    /// `f32::INFINITY` is open ocean.
    pub depth_m: f32,
}

impl OceanSettings {
    /// A flat sea at `sea_level_m`.
    pub fn calm(sea_level_m: f64) -> OceanSettings {
        OceanSettings {
            sea_level_m,
            seed: 0,
            waves: OceanWaves::Waves(Vec::new()),
            cascade: None,
            depth_m: f32::INFINITY,
        }
    }

    /// A fully developed sea under `wind`, with the default count, spread and choppiness.
    pub fn wind_sea(sea_level_m: f64, seed: u64, wind: OceanWind) -> OceanSettings {
        OceanSettings {
            sea_level_m,
            seed,
            waves: OceanWaves::Spectrum {
                spectrum: WaveSpectrum::PiersonMoskowitz,
                wind,
                count: DEFAULT_WAVE_COUNT,
                spread: 0.5,
                choppiness: 0.6,
                amplitude_scale: 1.0,
            },
            cascade: None,
            depth_m: f32::INFINITY,
        }
    }

    /// The Gerstner waves the ocean is made of, as both evaluators use them: drawn and normalised,
    /// with unit directions, less those a [cascade](OceanSettings::cascade) carries. The renderer
    /// uploads this list.
    pub fn waves(&self) -> Result<Vec<GerstnerWave>, WaterError> {
        self.compile().map(|(waves, _)| waves)
    }

    /// The wind these settings' waves are drawn from, unless it raises none or they are the game's own.
    fn raised_by(&self) -> Option<WindSea> {
        let OceanWaves::Spectrum {
            spectrum,
            wind,
            count,
            amplitude_scale,
            ..
        } = &self.waves
        else {
            return None;
        };
        // A grid's waves are there whatever the sum holds.
        let any = *count > 0 || self.cascade.is_some();
        let raised = any && f64::from(wind.speed_mps) >= LEAST_WIND_MPS && *amplitude_scale > 0.0;
        let direction = wind.direction.try_normalize().filter(|_| raised)?;
        Some(WindSea {
            spectrum: *spectrum,
            wind: OceanWind { direction, ..*wind },
            amplitude_scale: *amplitude_scale,
        })
    }

    /// The Gerstner waves and the cascade.
    fn compile(&self) -> Result<(Vec<GerstnerWave>, Option<Cascade>), WaterError> {
        if !self.sea_level_m.is_finite() {
            return Err(WaterError::BadOcean("sea level is not finite"));
        }
        if self.depth_m.is_nan() || self.depth_m < 0.0 {
            return Err(WaterError::BadOcean("depth is negative"));
        }
        let mut waves = match &self.waves {
            OceanWaves::Spectrum {
                spectrum,
                wind,
                count,
                spread,
                choppiness,
                amplitude_scale,
            } => draw_waves(
                self.seed,
                *spectrum,
                *wind,
                *count,
                *spread,
                *choppiness,
                *amplitude_scale,
            )?,
            OceanWaves::Waves(waves) => {
                let mut out = Vec::with_capacity(waves.len());
                for wave in waves {
                    let direction = wave
                        .direction
                        .try_normalize()
                        .ok_or(WaterError::BadOcean("a wave has no direction"))?;
                    if !(wave.wavelength_m.is_finite() && wave.wavelength_m > 0.0) {
                        return Err(WaterError::BadOcean("a wavelength is not positive"));
                    }
                    if !(wave.amplitude_m.is_finite() && wave.amplitude_m >= 0.0) {
                        return Err(WaterError::BadOcean("an amplitude is negative"));
                    }
                    if !(wave.chop_m.is_finite() && wave.chop_m >= 0.0) {
                        return Err(WaterError::BadOcean("a chop is negative"));
                    }
                    if !wave.phase_rad.is_finite() {
                        return Err(WaterError::BadOcean("a phase is not finite"));
                    }
                    out.push(GerstnerWave { direction, ..*wave });
                }
                out
            }
        };
        if waves.len() > MAX_WAVES {
            return Err(WaterError::BadOcean("more than 32 waves"));
        }
        let steepness: f64 = waves
            .iter()
            .map(|w| TAU / f64::from(w.wavelength_m) * f64::from(w.chop_m))
            .sum();
        if steepness > f64::from(MAX_CHOPPINESS) + 1e-6 {
            return Err(WaterError::BadOcean(
                "the waves' chop folds the surface (sum of k * chop over 0.9)",
            ));
        }
        let Some(cascade) = self.cascade else {
            return Ok((waves, None));
        };
        let OceanWaves::Spectrum {
            spectrum,
            wind,
            amplitude_scale,
            ..
        } = &self.waves
        else {
            return Err(WaterError::BadOcean(
                "a cascade needs waves drawn from a spectrum",
            ));
        };
        let mut replaced = 0.0;
        waves.retain(|w| {
            let carried = cascade.carries(f64::from(w.wavelength_m));
            if carried {
                let a = f64::from(w.amplitude_m);
                replaced += 0.5 * a * a;
            }
            !carried
        });
        // `draw_waves` found the wind sound.
        let dir = wind.direction.try_normalize().unwrap_or(Vec2::X);
        let sea = CascadeSea {
            spectrum: *spectrum,
            wind_mps: f64::from(wind.speed_mps).max(LEAST_WIND_MPS),
            wind_dir: [f64::from(dir.x), f64::from(dir.y)],
            amplitude_scale: if f64::from(wind.speed_mps) < LEAST_WIND_MPS {
                0.0
            } else {
                f64::from(*amplitude_scale)
            },
            seed: self.seed,
            replaced,
        };
        Ok((waves, Cascade::new(cascade, &sea)?))
    }
}

/// Under a breath of wind the sea is flat; below this the spectrum's peak runs off to
/// wavelengths of kilometres.
const LEAST_WIND_MPS: f64 = 0.5;

/// Pierson-Moskowitz or JONSWAP spectral density at `omega`, in m² s.
pub(crate) fn spectrum_density(
    spectrum: WaveSpectrum,
    wind_mps: f64,
    omega: f64,
    peak: f64,
) -> f64 {
    let g = GRAVITY;
    let pm = |alpha: f64| {
        let r = peak / omega;
        let o2 = omega * omega;
        alpha * g * g / (o2 * o2 * omega) * exp64(-1.25 * r * r * r * r)
    };
    match spectrum {
        WaveSpectrum::PiersonMoskowitz => pm(0.0081),
        WaveSpectrum::Jonswap {
            fetch_km,
            peak_enhancement,
        } => {
            let fetch_m = f64::from(fetch_km) * 1000.0;
            let alpha = 0.076 * pow(wind_mps * wind_mps / (fetch_m * g), 0.22);
            let sigma = if omega <= peak { 0.07 } else { 0.09 };
            let d = (omega - peak) / (sigma * peak);
            let r = exp64(-0.5 * d * d);
            pm(alpha) * pow(f64::from(peak_enhancement), r)
        }
    }
}

/// `x^y` for positive `x`, from the deterministic `exp` and `ln`.
fn pow(x: f64, y: f64) -> f64 {
    exp64(y * ln64(x))
}

/// The spectrum's peak angular frequency, rad/s.
pub(crate) fn peak_omega(spectrum: WaveSpectrum, wind_mps: f64) -> f64 {
    let g = GRAVITY;
    match spectrum {
        WaveSpectrum::PiersonMoskowitz => 0.855 * g / wind_mps,
        WaveSpectrum::Jonswap { fetch_km, .. } => {
            let fetch_m = f64::from(fetch_km) * 1000.0;
            // 22 (g² / (U F))^(1/3), never below the fully developed sea's peak.
            let jonswap = 22.0 * pow(g * g / (wind_mps * fetch_m), 1.0 / 3.0);
            jonswap.max(0.855 * g / wind_mps)
        }
    }
}

fn draw_waves(
    seed: u64,
    spectrum: WaveSpectrum,
    wind: OceanWind,
    count: u8,
    spread: f32,
    choppiness: f32,
    amplitude_scale: f32,
) -> Result<Vec<GerstnerWave>, WaterError> {
    if !(wind.speed_mps.is_finite() && wind.speed_mps >= 0.0) {
        return Err(WaterError::BadOcean("wind speed is negative"));
    }
    if !(0.0..=1.0).contains(&spread) {
        return Err(WaterError::BadOcean("spread is outside 0 to 1"));
    }
    if !(0.0..=MAX_CHOPPINESS).contains(&choppiness) {
        return Err(WaterError::BadOcean("choppiness is outside 0 to 0.9"));
    }
    if !(amplitude_scale.is_finite() && amplitude_scale >= 0.0) {
        return Err(WaterError::BadOcean("amplitude scale is negative"));
    }
    if usize::from(count) > MAX_WAVES {
        return Err(WaterError::BadOcean("more than 32 waves"));
    }
    if let WaveSpectrum::Jonswap {
        fetch_km,
        peak_enhancement,
    } = spectrum
    {
        if !(fetch_km.is_finite() && fetch_km > 0.0) {
            return Err(WaterError::BadOcean("fetch is not positive"));
        }
        if !(peak_enhancement.is_finite() && peak_enhancement >= 1.0) {
            return Err(WaterError::BadOcean("peak enhancement is below 1"));
        }
    }
    let wind_dir = wind
        .direction
        .try_normalize()
        .ok_or(WaterError::BadOcean("wind has no direction"))?;
    if count == 0 || f64::from(wind.speed_mps) < LEAST_WIND_MPS || amplitude_scale == 0.0 {
        return Ok(Vec::new());
    }
    let u = f64::from(wind.speed_mps);
    let peak = peak_omega(spectrum, u);
    let lo = 0.7 * peak;
    let hi = 2.7 * peak;
    let n = usize::from(count);
    let bin = (hi - lo) / n as f64;
    let mut rng = Rng::stream(seed, WAVE_STREAM);
    let wind_angle = euc_math::det::soft::atan2_64(f64::from(wind_dir.y), f64::from(wind_dir.x));
    let mut drawn = Vec::with_capacity(n);
    for i in 0..n {
        // One frequency in each bin, jittered inside it, so the set never repeats exactly.
        let omega = lo + bin * (i as f64 + 0.25 + 0.5 * rng.f64());
        let amplitude = (2.0 * spectrum_density(spectrum, u, omega, peak) * bin).sqrt()
            * f64::from(amplitude_scale);
        let angle = wind_angle + (rng.f64() * 2.0 - 1.0) * f64::from(spread) * TAU / 4.0;
        let phase = rng.f64() * TAU;
        let k = omega * omega / GRAVITY;
        drawn.push((k, amplitude, angle, phase));
    }
    // Chop each wave in proportion to its amplitude so the set's steepness is `choppiness`,
    // and no wave's chop exceeds its amplitude.
    let steepness: f64 = drawn.iter().map(|(k, a, _, _)| k * a).sum();
    let q = if steepness > 0.0 {
        (f64::from(choppiness) / steepness).min(1.0)
    } else {
        0.0
    };
    Ok(drawn
        .into_iter()
        .map(|(k, amplitude, angle, phase)| {
            let direction = Vec2::new(cos64(angle) as f32, sin64(angle) as f32);
            GerstnerWave {
                direction: direction.try_normalize().unwrap_or(Vec2::X),
                wavelength_m: (TAU / k) as f32,
                amplitude_m: amplitude as f32,
                // Rounded down so `f32` rounding never pushes the set past `choppiness`.
                chop_m: ((q * amplitude) * (1.0 - 1e-6)) as f32,
                phase_rad: phase as f32,
            }
        })
        .collect())
}

/// One wave ready to evaluate, in `f64`.
#[derive(Clone, Copy, Debug)]
struct Term {
    dx: f64,
    dz: f64,
    k: f64,
    omega: f64,
    amplitude: f64,
    chop: f64,
    phase: f64,
}

/// The surface of an ocean at one place and time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfacePoint {
    /// Above the sea level.
    pub height_m: f64,
    pub normal: Vec3,
    /// The water's velocity at the surface: the waves' orbital motion.
    pub velocity: Vec3,
}

impl SurfacePoint {
    /// A calm sea's surface.
    pub const FLAT: SurfacePoint = SurfacePoint {
        height_m: 0.0,
        normal: Vec3::Y,
        velocity: Vec3::ZERO,
    };
}

/// An ocean's waves, compiled for evaluation.
#[derive(Clone, Debug)]
pub(crate) struct WaveSet {
    /// The list the set was built from, for a renderer ([`crate::OceanSurface`]).
    pub waves: Vec<GerstnerWave>,
    /// The wind they were drawn from, if they were and it raises any.
    pub wind_sea: Option<WindSea>,
    terms: Vec<Term>,
    kernel: Kernel,
    pub sea_level_m: f64,
    pub depth_m: f32,
    /// The short waves laid over them.
    pub cascade: Option<Cascade>,
    /// The sum of the amplitudes and the cascade's reach: no crest stands higher above the sea level, and no trough
    /// lies deeper below it.
    pub max_amplitude_m: f64,
}

/// The time part of every wave's phase at one instant, so a batch works it out once.
pub(crate) struct Phases {
    base: [f64; MAX_WAVES],
}

/// A wave set at one instant.
pub(crate) struct SetAt<'a> {
    pub set: &'a WaveSet,
    phases: Phases,
    table: Option<(&'a Cascade, Table<'a>)>,
}

impl SetAt<'_> {
    /// The surface above world `(x, z)`.
    #[inline(always)]
    pub fn eval(&self, x: f64, z: f64) -> SurfacePoint {
        let (kernel, base) = (&self.set.kernel, &self.phases.base);
        match &self.table {
            None => kernel.eval::<true>(base, x, z),
            Some((cascade, heights)) => {
                let mut point = kernel.eval::<false>(base, x, z);
                cascade.add(heights, x, z, &mut point);
                point
            }
        }
    }

    /// [`SetAt::eval`] at a block of points: the same bits, point for point.
    pub fn eval_block(&self, x: &[f64; BLOCK], z: &[f64; BLOCK], out: &mut [SurfacePoint; BLOCK]) {
        let (kernel, base) = (&self.set.kernel, &self.phases.base);
        match &self.table {
            None => kernel.eval_block::<true>(base, x, z, out),
            Some((cascade, heights)) => {
                kernel.eval_block::<false>(base, x, z, out);
                for (i, point) in out.iter_mut().enumerate() {
                    cascade.add(heights, x[i], z[i], point);
                }
            }
        }
    }
}

impl WaveSet {
    pub fn new(settings: &OceanSettings) -> Result<WaveSet, WaterError> {
        let (waves, cascade) = settings.compile()?;
        let mut set = WaveSet::from_waves(waves, settings.sea_level_m, settings.depth_m);
        if let Some(cascade) = &cascade {
            set.max_amplitude_m += cascade.reach_m();
        }
        set.cascade = cascade;
        set.wind_sea = settings.raised_by();
        Ok(set)
    }

    /// From a checked list whose directions are unit ([`OceanSettings::waves`]).
    pub fn from_waves(waves: Vec<GerstnerWave>, sea_level_m: f64, depth_m: f32) -> WaveSet {
        let terms: Vec<Term> = waves
            .iter()
            .map(|w| {
                let k = TAU / f64::from(w.wavelength_m);
                Term {
                    dx: f64::from(w.direction.x),
                    dz: f64::from(w.direction.y),
                    k,
                    omega: (GRAVITY * k).sqrt(),
                    amplitude: f64::from(w.amplitude_m),
                    chop: f64::from(w.chop_m),
                    phase: f64::from(w.phase_rad),
                }
            })
            .collect();
        let max_amplitude_m = terms.iter().map(|t| t.amplitude).sum();
        let kernel = Kernel::new(terms.iter().map(|t| KernelWave {
            dx: t.dx,
            dz: t.dz,
            k: t.k,
            omega: t.omega,
            amplitude: t.amplitude,
            chop: t.chop,
        }));
        WaveSet {
            waves,
            wind_sea: None,
            terms,
            kernel,
            cascade: None,
            sea_level_m,
            depth_m,
            max_amplitude_m,
        }
    }

    #[inline(always)]
    pub fn phases(&self, t_s: f64) -> Phases {
        let mut base = [0.0; MAX_WAVES];
        for (b, term) in base.iter_mut().zip(&self.terms) {
            // Reduced here so the spatial phase added later stays small for small `t`.
            *b = wrap_turns(term.phase - term.omega * t_s);
        }
        Phases { base }
    }

    /// The Gerstner waves' surface above world `(x, z)`.
    #[cfg(test)]
    pub fn eval(&self, phases: &Phases, x: f64, z: f64) -> SurfacePoint {
        self.kernel.eval::<true>(&phases.base, x, z)
    }

    /// The set at `tick`, which is at `t_s`: what every point of a call shares.
    #[inline(always)]
    pub fn at(&self, tick: u64, t_s: f64) -> SetAt<'_> {
        SetAt {
            set: self,
            phases: self.phases(t_s),
            table: self.cascade.as_ref().map(|c| (c, c.table(tick, t_s))),
        }
    }

    /// [`WaveSet::eval`] at a block of points: the same bits, point for point.
    #[cfg(test)]
    pub fn eval_block(
        &self,
        phases: &Phases,
        x: &[f64; BLOCK],
        z: &[f64; BLOCK],
        out: &mut [SurfacePoint; BLOCK],
    ) {
        self.kernel.eval_block::<true>(&phases.base, x, z, out);
    }

    /// The surface above world `(x, z)` summed directly in `f64`, as ENV-02 built it: the
    /// reference [`WaveSet::eval`] is held to.
    #[cfg(test)]
    pub fn reference(&self, phases: &Phases, x: f64, z: f64) -> SurfacePoint {
        if self.terms.is_empty() {
            return SurfacePoint {
                height_m: 0.0,
                normal: Vec3::Y,
                velocity: Vec3::ZERO,
            };
        }
        // Find the undisplaced point (x0, z0) whose water moved to (x, z).
        let (mut x0, mut z0) = (x, z);
        for _ in 0..NEWTON_STEPS {
            let mut px = x0;
            let mut pz = z0;
            let (mut j11, mut j12, mut j22) = (1.0, 0.0, 1.0);
            for (term, base) in self.terms.iter().zip(&phases.base) {
                let theta = term.k * (term.dx * x0 + term.dz * z0) + base;
                let (s, c) = sin_cos(theta);
                px -= term.chop * term.dx * s;
                pz -= term.chop * term.dz * s;
                let kc = term.chop * term.k * c;
                j11 -= kc * term.dx * term.dx;
                j12 -= kc * term.dx * term.dz;
                j22 -= kc * term.dz * term.dz;
            }
            let fx = px - x;
            let fz = pz - z;
            let det = j11 * j22 - j12 * j12;
            x0 -= (j22 * fx - j12 * fz) / det;
            z0 -= (j11 * fz - j12 * fx) / det;
        }
        let mut height = 0.0;
        let (mut j11, mut j12, mut j22) = (1.0, 0.0, 1.0);
        let (mut hx, mut hz) = (0.0, 0.0);
        let (mut vx, mut vy, mut vz) = (0.0, 0.0, 0.0);
        for (term, base) in self.terms.iter().zip(&phases.base) {
            let theta = term.k * (term.dx * x0 + term.dz * z0) + base;
            let (s, c) = sin_cos(theta);
            height += term.amplitude * c;
            let kc = term.chop * term.k * c;
            j11 -= kc * term.dx * term.dx;
            j12 -= kc * term.dx * term.dz;
            j22 -= kc * term.dz * term.dz;
            let ks = term.amplitude * term.k * s;
            hx -= ks * term.dx;
            hz -= ks * term.dz;
            let wc = term.chop * term.omega * c;
            vx += wc * term.dx;
            vz += wc * term.dz;
            vy += term.amplitude * term.omega * s;
        }
        // The surface's tangents along x0 and z0; their cross product is the normal.
        let tx = (j11, hx, j12);
        let tz = (j12, hz, j22);
        let n = (
            tz.1 * tx.2 - tz.2 * tx.1,
            tz.2 * tx.0 - tz.0 * tx.2,
            tz.0 * tx.1 - tz.1 * tx.0,
        );
        let len = (n.0 * n.0 + n.1 * n.1 + n.2 * n.2).sqrt();
        SurfacePoint {
            height_m: height,
            normal: Vec3::new((n.0 / len) as f32, (n.1 / len) as f32, (n.2 / len) as f32),
            velocity: Vec3::new(vx as f32, vy as f32, vz as f32),
        }
    }

    /// Where the water of undisplaced point `(x0, z0)` is at the instant of `phases`: the
    /// forward evaluation the renderer's grid does. The tests check `eval` inverts it.
    #[cfg(test)]
    pub fn forward(&self, phases: &Phases, x0: f64, z0: f64) -> (f64, f64, f64) {
        let (mut x, mut y, mut z) = (x0, 0.0, z0);
        for (term, base) in self.terms.iter().zip(&phases.base) {
            let theta = term.k * (term.dx * x0 + term.dz * z0) + base;
            let (s, c) = sin_cos(theta);
            x -= term.chop * term.dx * s;
            z -= term.chop * term.dz * s;
            y += term.amplitude * c;
        }
        (x, y, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sea(speed: f32, choppiness: f32) -> OceanSettings {
        OceanSettings {
            waves: OceanWaves::Spectrum {
                spectrum: WaveSpectrum::PiersonMoskowitz,
                wind: OceanWind {
                    direction: Vec2::new(1.0, 0.5),
                    speed_mps: speed,
                },
                count: 16,
                spread: 0.6,
                choppiness,
                amplitude_scale: 1.0,
            },
            ..OceanSettings::wind_sea(0.0, 7, OceanWind::CALM)
        }
    }

    #[test]
    fn a_single_wave_matches_its_closed_form() {
        // A sine wave (no chop) travelling along +X: h = A cos(k x - w t + phase).
        let settings = OceanSettings {
            waves: OceanWaves::Waves(vec![GerstnerWave {
                direction: Vec2::X,
                wavelength_m: 40.0,
                amplitude_m: 1.5,
                chop_m: 0.0,
                phase_rad: 0.3,
            }]),
            ..OceanSettings::calm(0.0)
        };
        let set = WaveSet::new(&settings).unwrap();
        let k = TAU / 40.0;
        let w = (GRAVITY * k).sqrt();
        for (x, t) in [(0.0, 0.0), (7.5, 1.25), (-123.0, 30.0), (9_000.0, 4_000.5)] {
            let phases = set.phases(t);
            let theta = k * x - w * t + f64::from(0.3_f32);
            // The slope along X is -A k sin(theta).
            let slope = -1.5 * k * theta.sin();
            let expect = Vec3::new(-slope as f32, 1.0, 0.0).normalize_or_zero();
            // The f64 reference to its rounding; the kernel within its bound (below).
            let p = set.reference(&phases, x, 3.0);
            assert!((p.height_m - 1.5 * theta.cos()).abs() < 1e-9, "{x} {t}");
            assert!((p.normal - expect).length() < 1e-5);
            assert!((f64::from(p.velocity.y) - 1.5 * w * theta.sin()).abs() < 1e-5);
            let p = set.eval(&phases, x, 3.0);
            assert!((p.height_m - 1.5 * theta.cos()).abs() < 2e-6, "{x} {t}");
            assert!((p.normal - expect).length() < 1e-5);
            assert!((f64::from(p.velocity.y) - 1.5 * w * theta.sin()).abs() < 1e-5);
        }
    }

    /// Every wave of a hand-made sea of 32: wavelengths from half a metre to 2 km, from every
    /// direction, chopped to the steepest sea allowed.
    fn wide_sea() -> OceanSettings {
        let mut rng = Rng::stream(5, StreamId::from_name("test.wide"));
        let mut waves: Vec<GerstnerWave> = (0..MAX_WAVES)
            .map(|i| {
                let wavelength = 0.5 * 4_000.0_f64.powf(i as f64 / 31.0);
                let angle = rng.f64() * TAU;
                GerstnerWave {
                    direction: Vec2::new(angle.cos() as f32, angle.sin() as f32),
                    wavelength_m: wavelength as f32,
                    amplitude_m: (wavelength * 0.02) as f32,
                    chop_m: 0.0,
                    phase_rad: (rng.f64() * TAU) as f32,
                }
            })
            .collect();
        // Chop every wave alike so the sum of k * chop is 0.9 less a hair.
        let steepness: f64 = waves
            .iter()
            .map(|w| TAU / f64::from(w.wavelength_m) * f64::from(w.amplitude_m))
            .sum();
        for w in &mut waves {
            w.chop_m = (f64::from(w.amplitude_m) * 0.899 / steepness) as f32;
        }
        OceanSettings {
            waves: OceanWaves::Waves(waves),
            ..OceanSettings::calm(0.0)
        }
    }

    #[test]
    fn the_kernel_holds_the_f64_reference() {
        // The bound the module states, anywhere within 100 km of the origin and 1e7 s of tick
        // zero: the height within 1e-6 of (1 m + the sum of the amplitudes A); the normal
        // within 1e-6 of (1 + the sum of A k^2 times (1 m + the sum of the chops)), the f32
        // rounding of a point displaced that far times the surface's curvature; the flow
        // within 1e-6 of (1 m/s + the sum of omega * (A + chop)). Measured on these seas: a
        // quarter of it or less.
        let mut rng = Rng::stream(3, StreamId::from_name("test"));
        let seas = [
            sea(4.0, 0.3),
            sea(12.0, 0.6),
            sea(18.0, MAX_CHOPPINESS),
            sea(30.0, MAX_CHOPPINESS),
            wide_sea(),
        ];
        for settings in &seas {
            let set = WaveSet::new(settings).unwrap();
            let amplitudes: f64 = set.terms.iter().map(|t| t.amplitude).sum();
            let speeds: f64 = set
                .terms
                .iter()
                .map(|t| t.omega * (t.amplitude + t.chop))
                .sum();
            let curvature: f64 = set.terms.iter().map(|t| t.amplitude * t.k * t.k).sum();
            let reach: f64 = 1.0 + set.terms.iter().map(|t| t.chop).sum::<f64>();
            let height_tol = 1e-6 * (1.0 + amplitudes);
            let normal_tol = 1e-6 * (1.0 + curvature * reach);
            let flow_tol = 1e-6 * (1.0 + speeds);
            for _ in 0..20_000 {
                let t = rng.f64() * 1.0e7;
                let x = (rng.f64() * 2.0 - 1.0) * 100_000.0;
                let z = (rng.f64() * 2.0 - 1.0) * 100_000.0;
                let phases = set.phases(t);
                let want = set.reference(&phases, x, z);
                let got = set.eval(&phases, x, z);
                assert!(
                    (want.height_m - got.height_m).abs() <= height_tol,
                    "height {} {} at {x} {z} {t}",
                    want.height_m,
                    got.height_m
                );
                assert!(f64::from((want.normal - got.normal).length()) <= normal_tol);
                assert!(f64::from((want.velocity - got.velocity).length()) <= flow_tol);
            }
        }
    }

    #[test]
    fn a_block_is_the_single_kernel_bit_for_bit() {
        let mut rng = Rng::stream(4, StreamId::from_name("test"));
        for settings in [sea(14.0, 0.8), wide_sea(), OceanSettings::calm(0.0)] {
            let set = WaveSet::new(&settings).unwrap();
            let phases = set.phases(rng.f64() * 1.0e5);
            let x: [f64; BLOCK] = std::array::from_fn(|_| (rng.f64() * 2.0 - 1.0) * 90_000.0);
            let z: [f64; BLOCK] = std::array::from_fn(|_| (rng.f64() * 2.0 - 1.0) * 90_000.0);
            let mut out = [SurfacePoint::FLAT; BLOCK];
            set.eval_block(&phases, &x, &z, &mut out);
            for p in 0..BLOCK {
                let (a, b) = (out[p], set.eval(&phases, x[p], z[p]));
                assert_eq!(a.height_m.to_bits(), b.height_m.to_bits());
                let bits = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
                assert_eq!(bits(a.normal), bits(b.normal));
                assert_eq!(bits(a.velocity), bits(b.velocity));
            }
        }
    }

    #[test]
    fn newton_converges() {
        // At the steepest allowed sea, eval's point is where the forward map puts its water.
        let set = WaveSet::new(&sea(14.0, MAX_CHOPPINESS)).unwrap();
        let phases = set.phases(123.4);
        let mut rng = Rng::stream(1, StreamId::from_name("test"));
        for _ in 0..2_000 {
            let x0 = rng.f64() * 400.0 - 200.0;
            let z0 = rng.f64() * 400.0 - 200.0;
            let (x, y, z) = set.forward(&phases, x0, z0);
            for p in [set.reference(&phases, x, z), set.eval(&phases, x, z)] {
                assert!((p.height_m - y).abs() < 1e-3, "residual {}", p.height_m - y);
            }
        }
    }

    #[test]
    fn the_spectrum_raises_the_textbook_sea() {
        // A fully developed sea's significant wave height is about 0.21 U² / g; four times
        // the standard deviation of the drawn waves' heights lands near it.
        for speed in [5.0_f32, 10.0, 15.0] {
            let waves = sea(speed, 0.0).waves().unwrap();
            let variance: f64 = waves
                .iter()
                .map(|w| 0.5 * f64::from(w.amplitude_m).powi(2))
                .sum();
            let hs = 4.0 * variance.sqrt();
            let expect = 0.21 * f64::from(speed).powi(2) / GRAVITY;
            assert!(
                (hs / expect - 1.0).abs() < 0.35,
                "U {speed}: Hs {hs}, expected about {expect}"
            );
        }
        // Stronger wind, longer waves.
        let longest = |s| {
            sea(s, 0.5)
                .waves()
                .unwrap()
                .iter()
                .map(|w| w.wavelength_m)
                .fold(0.0, f32::max)
        };
        assert!(longest(15.0) > longest(5.0) * 4.0);
    }

    #[test]
    fn a_short_fetch_raises_a_smaller_sea() {
        let mut short = sea(15.0, 0.5);
        if let OceanWaves::Spectrum { spectrum, .. } = &mut short.waves {
            *spectrum = WaveSpectrum::Jonswap {
                fetch_km: 5.0,
                peak_enhancement: 3.3,
            };
        }
        let energy = |s: &OceanSettings| -> f64 {
            s.waves()
                .unwrap()
                .iter()
                .map(|w| f64::from(w.amplitude_m).powi(2))
                .sum()
        };
        assert!(energy(&short) < energy(&sea(15.0, 0.5)) * 0.5);
    }

    #[test]
    fn choppiness_is_held_and_bad_waves_are_refused() {
        let waves = sea(12.0, 0.7).waves().unwrap();
        let steepness: f64 = waves
            .iter()
            .map(|w| TAU / f64::from(w.wavelength_m) * f64::from(w.chop_m))
            .sum();
        assert!(steepness <= 0.7, "{steepness}");
        assert!(waves.iter().all(|w| w.chop_m <= w.amplitude_m));
        // A gentle sea cannot reach the choppiness asked for: every wave is chopped fully.
        let full = |w: &GerstnerWave| w.chop_m >= w.amplitude_m * 0.999;
        assert!(steepness > 0.69 || waves.iter().all(full));
        // A steep one reaches it.
        let steep = sea(25.0, 0.3).waves().unwrap();
        let s: f64 = steep
            .iter()
            .map(|w| TAU / f64::from(w.wavelength_m) * f64::from(w.chop_m))
            .sum();
        assert!(s <= 0.3 && s > 0.299, "{s}");
        // Too steep by hand.
        let folded = OceanSettings {
            waves: OceanWaves::Waves(vec![GerstnerWave {
                direction: Vec2::Y,
                wavelength_m: 6.0,
                amplitude_m: 1.0,
                chop_m: 1.0,
                phase_rad: 0.0,
            }]),
            ..OceanSettings::calm(0.0)
        };
        assert!(matches!(folded.waves(), Err(WaterError::BadOcean(_))));
        assert!(sea(10.0, 0.95).waves().is_err());
        assert!(sea(-1.0, 0.5).waves().is_err());
    }

    #[test]
    fn the_drawn_waves_are_a_pure_function_of_the_seed() {
        let a = sea(11.0, 0.5).waves().unwrap();
        assert_eq!(a, sea(11.0, 0.5).waves().unwrap());
        let mut other = sea(11.0, 0.5);
        other.seed = 8;
        assert_ne!(a, other.waves().unwrap());
        // Calm air and a zero count make a flat sea.
        assert!(sea(0.2, 0.5).waves().unwrap().is_empty());
    }
}
