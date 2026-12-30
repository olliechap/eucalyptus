//! The ocean's evaluator (ENV-20): the Gerstner sum of [`crate::waves`] laid out a wave per
//! `f32` lane, so a sample costs a few hundred floating-point operations and a block of
//! samples vectorises.
//!
//! Each wave's phase at the asked point is formed and reduced by whole turns in `f64` (the
//! anchor), so a point 90 km out keeps its precision. Everything after that is `f32`: the
//! Newton steps move the point by metres, which adds at most tens of radians to an anchor.
//! Sine and cosine are polynomials on a quarter turn with the quadrant picked by bit masks,
//! so there is no branch to mispredict and no library call.
//!
//! Two kernels compute the same thing. [`Kernel::eval`] takes one point and runs across the
//! waves; [`Kernel::eval_block`] takes [`BLOCK`] points and runs across them, wave after wave.
//! Every point sees the same operations in the same order in both, each sum over the waves
//! running in wave order, so a batch gives the single sample's bits. Rust contracts no
//! `a * b + c` into a fused multiply-add and reorders no floating-point sum, and vectorising
//! elementwise IEEE operations changes no result, so every machine computes the same bits.

use euc_math::Vec3;

use crate::waves::{SurfacePoint, MAX_WAVES, NEWTON_STEPS};

/// Points [`Kernel::eval_block`] takes at once.
pub(crate) const BLOCK: usize = 16;

/// 1.5 * 2^52: adding and subtracting it rounds a double below 2^51 to the nearest integer.
const ROUND64: f64 = 6_755_399_441_055_744.0;
/// 1.5 * 2^23: the same for a float below 2^22; the integer's low bits land in the mantissa.
const ROUND32: f32 = 12_582_912.0;
const TAU: f64 = std::f64::consts::TAU;
const FRAC_2_PI: f32 = std::f32::consts::FRAC_2_PI;
// Cody-Waite split of pi/2 in `f32`: the high part has eight significant bits, so `k * HI` is
// exact for every quadrant count up to 2^16, far past what a reduced anchor plus a Newton
// step reaches.
const PIO2_HI: f32 = 1.570_312_5;
const PIO2_LO: f32 = 4.838_268e-4;

/// The sums a Newton step needs: the horizontal displacement (`chop * d`, per unit sine) and
/// its Jacobian (`chop * k * d d^T`, per unit cosine).
const STEP: usize = 5;
const STEP_SINES: usize = 2;
const PX: usize = 0;
const PZ: usize = 1;
const SXX: usize = 2;
const SXZ: usize = 3;
const SZZ: usize = 4;

/// The sums the surface needs: the height's gradient (`amplitude * k * d`) and the vertical
/// orbital velocity (`amplitude * omega`), per unit sine; the height (`amplitude`), the
/// displacement's Jacobian and the horizontal orbital velocity (`chop * omega * d`), per unit
/// cosine.
const FINISH: usize = 9;
const FINISH_SINES: usize = 3;
const HX: usize = 0;
const HZ: usize = 1;
const VY: usize = 2;
const H: usize = 3;
const FXX: usize = 4;
const FXZ: usize = 5;
const FZZ: usize = 6;
const VX: usize = 7;
const VZ: usize = 8;

/// The waves, a lane each, padded with silent waves to a multiple of four.
#[derive(Clone, Debug)]
pub(crate) struct Kernel {
    /// Lanes in use: the wave count rounded up to a multiple of four.
    n: usize,
    /// Wavenumber along world X and Z, `k * direction`, for the `f64` anchor.
    kx: [f64; MAX_WAVES],
    kz: [f64; MAX_WAVES],
    /// The same in `f32`, for the Newton steps' offsets.
    kxf: [f32; MAX_WAVES],
    kzf: [f32; MAX_WAVES],
    step: [[f32; MAX_WAVES]; STEP],
    finish: [[f32; MAX_WAVES]; FINISH],
}

/// One wave as the kernel takes it, in `f64`.
pub(crate) struct KernelWave {
    pub dx: f64,
    pub dz: f64,
    pub k: f64,
    pub omega: f64,
    pub amplitude: f64,
    pub chop: f64,
}

impl Kernel {
    /// At most [`MAX_WAVES`] waves; the rest are dropped.
    pub fn new(waves: impl ExactSizeIterator<Item = KernelWave>) -> Kernel {
        let mut kernel = Kernel {
            n: waves.len().min(MAX_WAVES).div_ceil(4) * 4,
            kx: [0.0; MAX_WAVES],
            kz: [0.0; MAX_WAVES],
            kxf: [0.0; MAX_WAVES],
            kzf: [0.0; MAX_WAVES],
            step: [[0.0; MAX_WAVES]; STEP],
            finish: [[0.0; MAX_WAVES]; FINISH],
        };
        for (i, w) in waves.enumerate().take(MAX_WAVES) {
            kernel.kx[i] = w.k * w.dx;
            kernel.kz[i] = w.k * w.dz;
            kernel.kxf[i] = (w.k * w.dx) as f32;
            kernel.kzf[i] = (w.k * w.dz) as f32;
            let kc = w.chop * w.k;
            let jacobian = [kc * w.dx * w.dx, kc * w.dx * w.dz, kc * w.dz * w.dz];
            let step = &mut kernel.step;
            step[PX][i] = (w.chop * w.dx) as f32;
            step[PZ][i] = (w.chop * w.dz) as f32;
            step[SXX][i] = jacobian[0] as f32;
            step[SXZ][i] = jacobian[1] as f32;
            step[SZZ][i] = jacobian[2] as f32;
            let finish = &mut kernel.finish;
            finish[HX][i] = (w.amplitude * w.k * w.dx) as f32;
            finish[HZ][i] = (w.amplitude * w.k * w.dz) as f32;
            finish[VY][i] = (w.amplitude * w.omega) as f32;
            finish[H][i] = w.amplitude as f32;
            finish[FXX][i] = jacobian[0] as f32;
            finish[FXZ][i] = jacobian[1] as f32;
            finish[FZZ][i] = jacobian[2] as f32;
            finish[VX][i] = (w.chop * w.omega * w.dx) as f32;
            finish[VZ][i] = (w.chop * w.omega * w.dz) as f32;
        }
        kernel
    }

    /// The surface above world `(x, z)`, `base` holding each wave's phase at the instant. Its normal
    /// is made unit where `UNIT`; what is laid over it (ENV-33) does that itself.
    #[inline(always)]
    pub fn eval<const UNIT: bool>(&self, base: &[f64; MAX_WAVES], x: f64, z: f64) -> SurfacePoint {
        let n = self.n.min(MAX_WAVES);
        let mut anchors = [0.0_f32; MAX_WAVES];
        for i in 0..n {
            anchors[i] = anchor(self.kx[i], self.kz[i], base[i], x, z);
        }
        let mut s = [0.0_f32; MAX_WAVES];
        let mut c = [0.0_f32; MAX_WAVES];
        let mut at = (0.0_f32, 0.0_f32);
        for _ in 0..NEWTON_STEPS {
            self.sin_cos_at(&anchors, at, &mut s, &mut c);
            at = newton(&self.sums::<STEP, STEP_SINES>(&self.step, &s, &c), at);
        }
        self.sin_cos_at(&anchors, at, &mut s, &mut c);
        finish::<UNIT>(&self.sums::<FINISH, FINISH_SINES>(&self.finish, &s, &c))
    }

    #[inline(always)]
    fn sin_cos_at(
        &self,
        anchors: &[f32; MAX_WAVES],
        (dx, dz): (f32, f32),
        s: &mut [f32; MAX_WAVES],
        c: &mut [f32; MAX_WAVES],
    ) {
        for i in 0..self.n.min(MAX_WAVES) {
            (s[i], c[i]) = sin_cos(theta(anchors[i], self.kxf[i], self.kzf[i], dx, dz));
        }
    }

    /// Each channel's sum over the waves in wave order, the first `SINES` channels weighting
    /// the sines and the rest the cosines.
    #[inline(always)]
    fn sums<const CH: usize, const SINES: usize>(
        &self,
        coef: &[[f32; MAX_WAVES]; CH],
        s: &[f32; MAX_WAVES],
        c: &[f32; MAX_WAVES],
    ) -> [f32; CH] {
        let n = self.n.min(MAX_WAVES);
        std::array::from_fn(|ch| {
            let trig = if ch < SINES { s } else { c };
            let mut sum = 0.0_f32;
            for i in 0..n {
                sum += coef[ch][i] * trig[i];
            }
            sum
        })
    }

    /// [`Kernel::eval`] at [`BLOCK`] points at once: the same bits, point for point. The
    /// innermost loops run across the points, so each is a plain loop over arrays that the
    /// compiler vectorises.
    pub fn eval_block<const UNIT: bool>(
        &self,
        base: &[f64; MAX_WAVES],
        x: &[f64; BLOCK],
        z: &[f64; BLOCK],
        out: &mut [SurfacePoint; BLOCK],
    ) {
        let n = self.n.min(MAX_WAVES);
        let mut anchors = [[0.0_f32; BLOCK]; MAX_WAVES];
        for (i, a) in anchors[..n].iter_mut().enumerate() {
            let (kx, kz, b) = (self.kx[i], self.kz[i], base[i]);
            for p in 0..BLOCK {
                a[p] = anchor(kx, kz, b, x[p], z[p]);
            }
        }
        let mut dx = [0.0_f32; BLOCK];
        let mut dz = [0.0_f32; BLOCK];
        for _ in 0..NEWTON_STEPS {
            let sums = self.block_sums::<STEP, STEP_SINES>(&self.step, &anchors, &dx, &dz);
            for p in 0..BLOCK {
                (dx[p], dz[p]) = newton(&sums.map(|ch| ch[p]), (dx[p], dz[p]));
            }
        }
        let sums = self.block_sums::<FINISH, FINISH_SINES>(&self.finish, &anchors, &dx, &dz);
        for (p, out) in out.iter_mut().enumerate() {
            *out = finish::<UNIT>(&sums.map(|ch| ch[p]));
        }
    }

    /// [`Kernel::sums`] for every point of a block, the points moved by `(dx, dz)` from
    /// their anchors.
    #[inline(always)]
    fn block_sums<const CH: usize, const SINES: usize>(
        &self,
        coef: &[[f32; MAX_WAVES]; CH],
        anchors: &[[f32; BLOCK]; MAX_WAVES],
        dx: &[f32; BLOCK],
        dz: &[f32; BLOCK],
    ) -> [[f32; BLOCK]; CH] {
        let n = self.n.min(MAX_WAVES);
        let mut sums = [[0.0_f32; BLOCK]; CH];
        for i in 0..n {
            let (a, kx, kz) = (&anchors[i], self.kxf[i], self.kzf[i]);
            let coef: [f32; CH] = std::array::from_fn(|ch| coef[ch][i]);
            for p in 0..BLOCK {
                let (s, c) = sin_cos(theta(a[p], kx, kz, dx[p], dz[p]));
                for ch in 0..CH {
                    sums[ch][p] += coef[ch] * if ch < SINES { s } else { c };
                }
            }
        }
        sums
    }
}

/// A wave's phase at `(x, z)` less whole turns: in `[-pi, pi]` up to rounding.
#[inline(always)]
fn anchor(kx: f64, kz: f64, base: f64, x: f64, z: f64) -> f32 {
    let theta = kx * x + kz * z + base;
    let turns = (theta * (1.0 / TAU) + ROUND64) - ROUND64;
    (theta - turns * TAU) as f32
}

/// The phase after the point moved by `(dx, dz)` from where its anchor was taken.
#[inline(always)]
fn theta(anchor: f32, kx: f32, kz: f32, dx: f32, dz: f32) -> f32 {
    anchor + kx * dx + kz * dz
}

/// One Newton step on the horizontal displacement. `(dx, dz)` is the offset from the asked
/// point of the undisplaced point tried; its water sits at `asked + d - p`, so the residual
/// is `d - p`. Returns the next offset.
#[inline(always)]
fn newton(sums: &[f32; STEP], (dx, dz): (f32, f32)) -> (f32, f32) {
    let fx = dx - sums[PX];
    let fz = dz - sums[PZ];
    let j11 = 1.0 - sums[SXX];
    let j12 = -sums[SXZ];
    let j22 = 1.0 - sums[SZZ];
    let det = j11 * j22 - j12 * j12;
    (
        dx - (j22 * fx - j12 * fz) / det,
        dz - (j11 * fz - j12 * fx) / det,
    )
}

/// The surface from its sums at the undisplaced point.
#[inline(always)]
fn finish<const UNIT: bool>(sums: &[f32; FINISH]) -> SurfacePoint {
    // The surface's tangents along the undisplaced x0 and z0; their cross product is the
    // normal.
    let tx = Vec3::new(1.0 - sums[FXX], -sums[HX], -sums[FXZ]);
    let tz = Vec3::new(-sums[FXZ], -sums[HZ], 1.0 - sums[FZZ]);
    let up = tz.cross(tx);
    SurfacePoint {
        height_m: f64::from(sums[H]),
        normal: if UNIT { up.normalize_or_zero() } else { up },
        velocity: Vec3::new(sums[VX], sums[VY], sums[VZ]),
    }
}

/// `(sin x, cos x)` for `|x|` below 2^21, IEEE operations only.
#[inline(always)]
pub(crate) fn sin_cos(x: f32) -> (f32, f32) {
    let t = x * FRAC_2_PI + ROUND32;
    let q = t.to_bits();
    let k = t - ROUND32;
    let r = (x - k * PIO2_HI) - k * PIO2_LO;
    // Taylor to r^9 for the sine and r^10 for the cosine on [-pi/4, pi/4], below f32's
    // rounding, each split into a low and a high half (Estrin) to shorten the chain.
    let r2 = r * r;
    let r4 = r2 * r2;
    let r6 = r4 * r2;
    let sin_lo = r2 * -1.666_666_7e-1 + r4 * 8.333_333e-3;
    let sin_hi = r6 * (r2 * 2.755_731_9e-6 - 1.984_127e-4);
    let sin_r = r + r * (sin_lo + sin_hi);
    let cos_lo = r2 * -0.5 + r4 * 4.166_666_6e-2;
    let cos_hi = r6 * ((r2 * 2.480_158_7e-5 - 1.388_888_9e-3) + r4 * -2.755_732e-7);
    let cos_r = 1.0 + (cos_lo + cos_hi);
    // Quadrant q: odd swaps sine and cosine; the sine flips in quadrants 2 and 3, the cosine
    // in 1 and 2.
    let swap = 0_u32.wrapping_sub(q & 1);
    let (sb, cb) = (sin_r.to_bits(), cos_r.to_bits());
    let s = (sb & !swap) | (cb & swap);
    let c = (cb & !swap) | (sb & swap);
    (
        f32::from_bits(s ^ ((q & 2) << 30)),
        f32::from_bits(c ^ ((q.wrapping_add(1) & 2) << 30)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sin_cos_matches_std_in_every_quadrant() {
        let mut x = -2_000.0_f32;
        let mut worst = 0.0_f64;
        while x < 2_000.0 {
            let (s, c) = sin_cos(x);
            let (es, ec) = f64::from(x).sin_cos();
            worst = worst
                .max((f64::from(s) - es).abs())
                .max((f64::from(c) - ec).abs());
            x += 0.001_234_5;
        }
        // f32's rounding of a reduced argument and of the polynomials: a few ulps of one.
        assert!(worst < 1.0e-6, "{worst}");
        assert_eq!(sin_cos(0.0), (0.0, 1.0));
    }
}
