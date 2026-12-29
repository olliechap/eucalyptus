//! The wind sea's cascade (ENV-33): a periodic tile of short waves, summed by a Fourier transform
//! and laid over the Gerstner swell, for a sea with hundreds of waves at the cost of a few.
//!
//! A sea that asks for one ([`OceanCascade`]) gives its waves between four texels and a quarter of
//! the tile to a grid of heights, one a tick. The long swell, whose repeat the eye would catch,
//! stays with the Gerstner waves, and the heights only ever add to them: nothing moves sideways.
//!
//! The grid is a pure function of the sea's settings and the time. The transform is `f64` in IEEE
//! add, subtract and multiply, with the crate's own sine and one rounding to `f32` at the end, so
//! every machine makes the same bits; the tables kept for the last ticks are never visible in an
//! answer.

use std::ops::Deref;
use std::sync::Arc;

use euc_math::{Rng, StreamId, Vec3};

use crate::trig::{sin_cos, wrap_turns};
use crate::waves::{peak_omega, spectrum_density, SurfacePoint, WaveSpectrum, GRAVITY};
use crate::WaterError;

/// Side of the cascade's tile, in metres: the waves in it repeat this often.
pub const CASCADE_TILE_M: f64 = 250.0;
/// The longest wave a cascade carries, a quarter of its tile, in metres.
pub const CASCADE_LONGEST_M: f64 = CASCADE_TILE_M / 4.0;

const TAU: f64 = std::f64::consts::TAU;
const PHASE_STREAM: StreamId = StreamId::from_name("euc_env_water.ocean.cascade");
/// Ticks whose tables are kept: a quarter of a second at 128 a second.
const RING: usize = 32;
/// Texels are held to this many times the grid's rms height.
const HOLD: f64 = 4.0;
/// How far a bicubic may pass its texels: the weights' sizes sum to at most 1.25 a side.
const OVERSHOOT: f64 = 1.5625;
/// Steps of the integral over the spectrum.
const SHARE_STEPS: u32 = 256;

/// A grid of short waves for a wind sea ([`crate::OceanSettings::cascade`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OceanCascade {
    /// Cells a side: 32, 64, 128 or 256. The shortest wave is four of them long, so 64 carries
    /// waves down to 15.6 m and 256 to 3.9 m, at 16 times the work a tick.
    ///
    /// It is part of the sea, as its seed is: server and clients that hold different values
    /// disagree about where the water is. A game reads `r.env.water.cpu_fft_res` once when it
    /// starts and passes it here, and a server sends its own with the sea.
    pub res: u32,
}

impl OceanCascade {
    /// Whether [`OceanCascade::res`] is one of the four sizes.
    pub fn is_valid(&self) -> bool {
        matches!(self.res, 32 | 64 | 128 | 256)
    }

    /// The shortest wave it carries, in metres.
    pub fn shortest_m(&self) -> f64 {
        4.0 * CASCADE_TILE_M / f64::from(self.res)
    }

    /// Whether a wave this long is the cascade's to carry.
    pub(crate) fn carries(&self, wavelength_m: f64) -> bool {
        (self.shortest_m()..=CASCADE_LONGEST_M).contains(&wavelength_m)
    }
}

/// The heights of a sea's cascade at one instant, for a renderer to read as a query does.
#[derive(Clone, PartialEq, Debug)]
pub struct CascadeTable {
    /// `res * res` heights in metres over the sea, x running fastest: texel `(i, j)` stands at
    /// `(i, j) * CASCADE_TILE_M / res` in the world and at every whole tile from there. Between
    /// them the surface is the bicubic Catmull-Rom of the 16 about a point.
    pub heights: Arc<[f32]>,
    pub res: u32,
    /// No point of the surface is farther from 0 than this.
    pub reach_m: f64,
    /// The mean square slope of its waves.
    pub slope_sq: f32,
}

/// One wave of the grid.
#[derive(Clone, Copy, Debug)]
struct Mode {
    /// Its place in the transform's input, the wavenumber along x first.
    at: u32,
    amplitude: f64,
    omega: f64,
    phase: f64,
}

/// A sea's cascade, compiled, and the tables of the ticks prepared.
#[derive(Clone, Debug)]
pub(crate) struct Cascade {
    res: usize,
    texels_per_m: f64,
    modes: Vec<Mode>,
    /// Sine and cosine of the transform's turns.
    turns: Vec<(f64, f64)>,
    rms_m: f64,
    slope_sq: f32,
    ring: Vec<Option<(u64, Arc<[f32]>)>>,
}

/// A tick's heights: kept, or made for one call.
pub(crate) enum Table<'a> {
    Kept(&'a [f32]),
    Made(Arc<[f32]>),
}

impl Deref for Table<'_> {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        match self {
            Table::Kept(heights) => heights,
            Table::Made(heights) => heights,
        }
    }
}

/// The wind sea a cascade is drawn from.
pub(crate) struct CascadeSea {
    pub spectrum: WaveSpectrum,
    pub wind_mps: f64,
    /// Unit.
    pub wind_dir: [f64; 2],
    pub amplitude_scale: f64,
    pub seed: u64,
    /// Height variance of the Gerstner waves the cascade stands in for.
    pub replaced: f64,
}

impl Cascade {
    /// `None` for a sea with no waves in the cascade's band.
    pub fn new(cascade: OceanCascade, sea: &CascadeSea) -> Result<Option<Cascade>, WaterError> {
        if !cascade.is_valid() {
            return Err(WaterError::BadOcean(
                "a cascade's size is not 32, 64, 128 or 256",
            ));
        }
        let res = cascade.res as usize;
        let peak = peak_omega(sea.spectrum, sea.wind_mps);
        let density = |omega: f64| spectrum_density(sea.spectrum, sea.wind_mps, omega, peak);
        let step = TAU / CASCADE_TILE_M;
        // Whole waves a tile: from 4 to a quarter of the grid.
        let most = (res / 4) as i64;
        let mut rng = Rng::stream(sea.seed, PHASE_STREAM);
        let mut modes = Vec::new();
        for mx in -most..=most {
            for mz in -most..=most {
                let m2 = mx * mx + mz * mz;
                if m2 < 16 || m2 > most * most {
                    continue;
                }
                // Drawn for every wave of the ring, so that a wind that turns keeps the phases.
                let phase = rng.f64() * TAU;
                let m = (m2 as f64).sqrt();
                let toward = (mx as f64 * sea.wind_dir[0] + mz as f64 * sea.wind_dir[1]) / m;
                if toward <= 0.0 {
                    continue;
                }
                let k = step * m;
                let omega = (GRAVITY * k).sqrt();
                // The spectrum over wavenumbers, spread by cos^2 about the wind.
                let over_k = density(omega) * GRAVITY / (2.0 * omega) / k;
                let variance = over_k * (2.0 / std::f64::consts::PI) * toward * toward;
                let wrap = |m: i64| m.rem_euclid(res as i64) as u32;
                modes.push(Mode {
                    at: wrap(mx) * res as u32 + wrap(mz),
                    amplitude: (2.0 * variance * step * step).sqrt(),
                    omega,
                    phase,
                });
            }
        }
        let energy =
            |modes: &[Mode]| -> f64 { modes.iter().map(|m| 0.5 * m.amplitude * m.amplitude).sum() };
        let want = if sea.replaced > 0.0 {
            sea.replaced
        } else {
            // The spectrum's own share of the band.
            let omega = |wavelength: f64| (GRAVITY * TAU / wavelength).sqrt();
            let (lo, hi) = (omega(CASCADE_LONGEST_M), omega(cascade.shortest_m()));
            let bin = (hi - lo) / f64::from(SHARE_STEPS);
            let sum: f64 = (0..SHARE_STEPS)
                .map(|i| density(lo + (f64::from(i) + 0.5) * bin))
                .sum();
            sum * bin * sea.amplitude_scale * sea.amplitude_scale
        };
        let have = energy(&modes);
        if !(want > 0.0 && have > 0.0) {
            return Ok(None);
        }
        let scale = (want / have).sqrt();
        let mut slope_sq = 0.0;
        for mode in &mut modes {
            mode.amplitude *= scale;
            let k = mode.omega * mode.omega / GRAVITY;
            slope_sq += 0.5 * (mode.amplitude * k) * (mode.amplitude * k);
        }
        let turns = (0..res / 2)
            .map(|i| sin_cos(TAU * i as f64 / res as f64))
            .collect();
        Ok(Some(Cascade {
            res,
            texels_per_m: res as f64 / CASCADE_TILE_M,
            rms_m: energy(&modes).sqrt(),
            slope_sq: slope_sq as f32,
            modes,
            turns,
            ring: vec![None; RING],
        }))
    }

    /// No point of the surface is farther from 0 than this.
    pub fn reach_m(&self) -> f64 {
        HOLD * OVERSHOOT * self.rms_m
    }

    /// The heights at `t_s`.
    pub fn at_time(&self, t_s: f64) -> Arc<[f32]> {
        let n = self.res;
        let mut re = vec![0.0; n * n];
        let mut im = vec![0.0; n * n];
        for mode in &self.modes {
            let (s, c) = sin_cos(wrap_turns(mode.phase - mode.omega * t_s));
            re[mode.at as usize] = mode.amplitude * c;
            im[mode.at as usize] = mode.amplitude * s;
        }
        // Along x with a row of z's to a wavenumber, then along z with a row of x's.
        self.transform(&mut re, &mut im);
        let mut re = turned(&re, n);
        let mut im = turned(&im, n);
        self.transform(&mut re, &mut im);
        let most = HOLD * self.rms_m;
        re.iter().map(|h| h.clamp(-most, most) as f32).collect()
    }

    /// The sum over the first index `m` of `data[m][..] * e^(i TAU m x / n)`, for each `x` in the
    /// place of `m`: a radix-2 transform with whole rows for its numbers.
    fn transform(&self, re: &mut [f64], im: &mut [f64]) {
        let n = self.res;
        let bits = n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if i < j {
                for c in 0..n {
                    re.swap(i * n + c, j * n + c);
                    im.swap(i * n + c, j * n + c);
                }
            }
        }
        let mut half = 1;
        while half < n {
            let stride = n / (2 * half);
            for first in (0..n).step_by(2 * half) {
                for i in 0..half {
                    let (s, c) = self.turns[i * stride];
                    let (a, b) = ((first + i) * n, (first + i + half) * n);
                    let (re_a, re_b) = re.split_at_mut(b);
                    let (im_a, im_b) = im.split_at_mut(b);
                    let (re_a, re_b) = (&mut re_a[a..a + n], &mut re_b[..n]);
                    let (im_a, im_b) = (&mut im_a[a..a + n], &mut im_b[..n]);
                    for x in 0..n {
                        let r = re_b[x] * c - im_b[x] * s;
                        let q = re_b[x] * s + im_b[x] * c;
                        re_b[x] = re_a[x] - r;
                        im_b[x] = im_a[x] - q;
                        re_a[x] += r;
                        im_a[x] += q;
                    }
                }
            }
            half *= 2;
        }
    }

    /// Makes the table of `tick`, at `t_s`, unless it is kept already.
    pub fn prepare(&mut self, tick: u64, t_s: f64) {
        let slot = (tick % RING as u64) as usize;
        if !matches!(&self.ring[slot], Some((kept, _)) if *kept == tick) {
            self.ring[slot] = Some((tick, self.at_time(t_s)));
        }
    }

    /// The table of `tick`, at `t_s`: kept, or made here to the same bits.
    pub fn table(&self, tick: u64, t_s: f64) -> Table<'_> {
        match &self.ring[(tick % RING as u64) as usize] {
            Some((kept, heights)) if *kept == tick => Table::Kept(heights),
            _ => Table::Made(self.at_time(t_s)),
        }
    }

    /// What a renderer needs at `t_s`, which is `tick`'s own time where `tick` is given.
    pub fn for_renderer(&self, tick: Option<u64>, t_s: f64) -> CascadeTable {
        let kept = tick.and_then(|tick| {
            let slot = self.ring[(tick % RING as u64) as usize].as_ref();
            slot.filter(|(kept, _)| *kept == tick)
                .map(|(_, heights)| heights.clone())
        });
        CascadeTable {
            heights: kept.unwrap_or_else(|| self.at_time(t_s)),
            res: self.res as u32,
            reach_m: self.reach_m(),
            slope_sq: self.slope_sq,
        }
    }

    /// Lays the cascade over the swell at world `(x, z)`: the height and the slope. The swell's normal
    /// may have any length; the one left here is unit.
    #[inline(always)]
    pub fn add(&self, heights: &[f32], x: f64, z: f64, point: &mut SurfacePoint) {
        let n = self.res;
        let texels = self.texels_per_m;
        let (u, v) = (x * texels, z * texels);
        let (iu, iv) = (below(u), below(v));
        let (wx, dx) = weights((u - iu as f64) as f32);
        let (wz, dz) = weights((v - iv as f64) as f32);
        // The grid is a power of two wide, so a mask wraps a negative place as well.
        let place = |i: i64, off: usize| (i as usize).wrapping_add(off).wrapping_sub(1) & (n - 1);
        let columns: [usize; 4] = std::array::from_fn(|i| place(iu, i));
        // Down each of the four columns, then across them.
        let (mut heights_at, mut slopes_at) = ([0.0f32; 4], [0.0f32; 4]);
        for j in 0..4 {
            let row = &heights[place(iv, j) * n..][..n];
            let texel: [f32; 4] = std::array::from_fn(|i| row[columns[i]]);
            for i in 0..4 {
                heights_at[i] += wz[j] * texel[i];
                slopes_at[i] += dz[j] * texel[i];
            }
        }
        let across = |w: &[f32; 4], of: &[f32; 4]| {
            ((w[0] * of[0] + w[1] * of[1]) + w[2] * of[2]) + w[3] * of[3]
        };
        let height = across(&wx, &heights_at);
        let (hx, hz) = (across(&dx, &heights_at), across(&wx, &slopes_at));
        let texels = texels as f32;
        let up = point.normal;
        point.height_m += f64::from(height);
        point.normal = Vec3::new(up.x - hx * texels * up.y, up.y, up.z - hz * texels * up.y)
            .normalize_or_zero();
    }
}

/// The whole number at or below `v`, without a library call.
#[inline(always)]
fn below(v: f64) -> i64 {
    let whole = v as i64;
    // `as` stops at the least `i64`, which has none below it.
    whole.wrapping_sub(i64::from(whole as f64 > v))
}

fn turned(data: &[f64], n: usize) -> Vec<f64> {
    let mut out = vec![0.0; n * n];
    for (i, row) in data.chunks_exact(n).enumerate() {
        for (j, v) in row.iter().enumerate() {
            out[j * n + i] = *v;
        }
    }
    out
}

/// The Catmull-Rom weights of the four texels about a point `t` past the second, and their rates.
#[inline(always)]
fn weights(t: f32) -> ([f32; 4], [f32; 4]) {
    (
        [
            0.5 * (((2.0 - t) * t - 1.0) * t),
            0.5 * ((3.0 * t - 5.0) * t * t + 2.0),
            0.5 * (((4.0 - 3.0 * t) * t + 1.0) * t),
            0.5 * ((t - 1.0) * t * t),
        ],
        [
            0.5 * ((4.0 - 3.0 * t) * t - 1.0),
            0.5 * ((9.0 * t - 10.0) * t),
            0.5 * ((8.0 - 9.0 * t) * t + 1.0),
            0.5 * ((3.0 * t - 2.0) * t),
        ],
    )
}

#[cfg(test)]
mod tests {
    use euc_math::{DVec3, Vec2, WorldPos};

    use super::*;
    use crate::{
        OceanSettings, OceanWind, WaterBody, WaterBodyId, WaterQuery, WaterShape, WaterWorld,
    };

    fn sea(seed: u64, res: u32, speed_mps: f32) -> OceanSettings {
        let wind = OceanWind {
            direction: Vec2::new(0.8, 0.6),
            speed_mps,
        };
        OceanSettings {
            cascade: Some(OceanCascade { res }),
            ..OceanSettings::wind_sea(0.0, seed, wind)
        }
    }

    fn compiled(seed: u64, res: u32, speed_mps: f32) -> Cascade {
        let set = crate::waves::WaveSet::new(&sea(seed, res, speed_mps)).unwrap();
        set.cascade.expect("a cascade")
    }

    fn variance(heights: &[f32]) -> f64 {
        let sum: f64 = heights.iter().map(|h| f64::from(*h).powi(2)).sum();
        sum / heights.len() as f64
    }

    #[test]
    fn the_transform_is_the_direct_sum() {
        for res in [32, 64, 128, 256] {
            let cascade = compiled(3, res, 10.0);
            let (n, t) = (res as usize, 1_234.5);
            let table = cascade.at_time(t);
            for at in (0..n * n).step_by(n * n / 37) {
                let (x, z) = ((at % n) as f64, (at / n) as f64);
                let direct: f64 = (cascade.modes.iter())
                    .map(|m| {
                        let (mx, mz) = ((m.at as usize / n) as f64, (m.at as usize % n) as f64);
                        let along = TAU * (mx * x + mz * z) / n as f64;
                        m.amplitude * (along - m.omega * t + m.phase).cos()
                    })
                    .sum();
                let hold = HOLD * cascade.rms_m;
                let off = (f64::from(table[at]) - direct.clamp(-hold, hold)).abs();
                assert!(off <= 1e-6 * hold, "{res}: {off} at {at}");
            }
        }
        // Half the ring between 4 and 16 whole waves a tile.
        assert!((350..400).contains(&compiled(3, 64, 10.0).modes.len()));
    }

    /// It carries the height variance of the waves it stands in for, whatever the wind, and none of
    /// its texels passes the hold, nor the surface between them the reach.
    #[test]
    fn its_energy_is_what_it_replaces() {
        let mut lost = 0.0f64;
        for seed in 0..40 {
            for speed in [6.0, 10.0, 15.0] {
                let settings = sea(seed, 64, speed);
                let all = OceanSettings {
                    cascade: None,
                    ..settings.clone()
                };
                let energy = |settings: &OceanSettings| -> f64 {
                    let waves = settings.waves().unwrap();
                    (waves.iter().map(|w| 0.5 * f64::from(w.amplitude_m).powi(2))).sum()
                };
                let replaced = energy(&all) - energy(&settings);
                let cascade = compiled(seed, 64, speed);
                assert!((cascade.rms_m.powi(2) / replaced - 1.0).abs() < 1e-6);
                let table = cascade.at_time(60.0 * seed as f64);
                lost = lost.max(1.0 - variance(&table) / replaced);
                let most = table.iter().fold(0.0f32, |m, h| m.max(h.abs()));
                assert!(f64::from(most) <= HOLD * cascade.rms_m * (1.0 + 1e-6));
                let point = SurfacePoint::FLAT;
                for i in 0..200 {
                    let mut p = point;
                    let (x, z) = (f64::from(i) * 1.31 - 100.0, f64::from(i * i % 97) * 2.7);
                    cascade.add(&table, x, z, &mut p);
                    assert!(p.height_m.abs() <= cascade.reach_m());
                }
            }
        }
        println!("the hold takes at most {lost:.4} of the variance");
        assert!(lost < 0.02, "{lost}");
        // A sea with no Gerstner wave of its lengths has the spectrum's own share.
        let settings = OceanSettings {
            waves: match sea(1, 64, 10.0).waves {
                crate::OceanWaves::Spectrum {
                    spectrum,
                    wind,
                    spread,
                    choppiness,
                    ..
                } => crate::OceanWaves::Spectrum {
                    spectrum,
                    wind,
                    count: 0,
                    spread,
                    choppiness,
                    amplitude_scale: 1.0,
                },
                other => other,
            },
            ..sea(1, 64, 10.0)
        };
        let own = crate::waves::WaveSet::new(&settings).unwrap();
        assert!(own.waves.is_empty());
        let share = own.cascade.unwrap().rms_m / compiled(1, 64, 10.0).rms_m;
        assert!((0.8..1.25).contains(&share), "{share}");
    }

    /// The slope is the height's own rate, across texels and over the tile's edge.
    #[test]
    fn the_slope_is_the_heights_rate() {
        let cascade = compiled(5, 64, 12.0);
        let table = cascade.at_time(77.0);
        let at = |x: f64, z: f64| {
            let mut p = SurfacePoint::FLAT;
            cascade.add(&table, x, z, &mut p);
            p
        };
        for i in 0..2_000 {
            let (x, z) = (f64::from(i) * 0.37 - 400.0, 248.0 + f64::from(i % 41) * 0.1);
            let step = 0.01;
            let hx = (at(x + step, z).height_m - at(x - step, z).height_m) / (2.0 * step);
            let hz = (at(x, z + step).height_m - at(x, z - step).height_m) / (2.0 * step);
            let want = Vec3::new(-hx as f32, 1.0, -hz as f32).normalize_or_zero();
            let got = at(x, z);
            assert!(
                (got.normal - want).length() < 2e-3,
                "{:?} {want:?}",
                got.normal
            );
            let tile = at(x + 250.0, z - 500.0);
            assert!((tile.height_m - got.height_m).abs() < 1e-5);
        }
    }

    /// The tables and what is read from them have these bits on every machine, a browser's too.
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_family = "wasm"), test)]
    fn the_seas_bits_are_the_same_everywhere() {
        // FNV-1a.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut add = |bits: u64| {
            hash = (hash ^ bits).wrapping_mul(0x0000_0100_0000_01b3);
        };
        for (res, speed) in [(32, 6.0), (64, 10.0), (128, 17.0)] {
            for height in compiled(9, res, speed).at_time(3_601.25).iter() {
                add(u64::from(height.to_bits()));
            }
        }
        let mut world = WaterWorld::new(60).unwrap();
        world.set_ocean(sea(9, 64, 10.0), 0, 0).unwrap();
        world.set_ocean(sea(4, 32, 14.0), 500, 300).unwrap();
        let ocean = WaterBody::new(WaterShape::Ocean);
        world.insert(WaterBodyId(1), ocean).unwrap();
        for i in 0..1_024u32 {
            let i = f64::from(i);
            let place = WorldPos(DVec3::new(i * 7.31 - 900.0, 0.0, 90_000.0 - i * i * 0.11));
            // Before, in and after the change.
            let tick = [100, 650, 900][i as usize % 3];
            let s = world.sample(place, tick).unwrap();
            add(s.surface_height_m.to_bits());
            for lane in [s.normal.x, s.normal.y, s.normal.z, s.flow_mps.y] {
                add(u64::from(lane.to_bits()));
            }
        }
        assert_eq!(hash, 0x79cd_c746_a43c_caf8, "{hash:#018x}");
    }
}
