//! The fit behind [`crate::ltc::LTC_TABLE`]: one isotropic LTC per roughness and view angle,
//! fitted to the specular lobe of the engine's own BRDF (`units::brdf_cos` with metallic 1 and
//! base colour 1, so the diffuse term is 0 and Fresnel is 1). The table therefore follows the
//! engine's GGX (height-correlated Smith, α = roughness² clamped as the BRDF clamps it) and
//! cannot drift from it. Method of Heitz, Dupuy, Hill and Neubelt 2016: the LTC's matrix is
//! `M = [X Y Z] · [[m00, 0, m02], [0, m11, 0], [0, 0, 1]]` around the lobe's mean direction `Z`,
//! and Nelder-Mead minimises the cubed difference to the lobe over samples of both.
//!
//! `examples/fit_ltc.rs` runs [`fit_table`] and writes `src/ltc_table.rs`. Everything here is
//! deterministic, so the table reproduces bit for bit.

use euc_math::Vec3;

use crate::ltc::LTC_SIZE;
use crate::reference::{ggx_pdf, ggx_sample};
use crate::units::{brdf_cos, SurfaceParams};

/// GGX samples per side for a cell's moments.
const MOMENT_SAMPLES: usize = 256;
/// Samples per side from each of the LTC and the lobe for the fit's error.
const ERROR_SAMPLES: usize = 32;
const MAX_ITERATIONS: usize = 200;
const SIMPLEX_STEP: f64 = 0.05;
const SPREAD: f64 = 1e-6;

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn arr(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// The roughness of table column `i`.
pub fn cell_roughness(i: usize) -> f32 {
    i as f32 / (LTC_SIZE - 1) as f32
}

/// The view direction of table row `j`, in the lobe's frame: `x = j / 63`, `cos θ = 1 − x²`.
pub fn cell_view(j: usize) -> Vec3 {
    let x = j as f32 / (LTC_SIZE - 1) as f32;
    let theta = (1.0 - x * x).clamp(-1.0, 1.0).acos().min(1.57);
    Vec3::new(theta.sin(), 0.0, theta.cos())
}

fn alpha(roughness: f32) -> f32 {
    let r = roughness.clamp(0.045, 1.0);
    r * r
}

/// The specular lobe times n·l, Fresnel 1.
fn spec_cos(v: Vec3, l: Vec3, roughness: f32) -> f32 {
    brdf_cos(
        Vec3::Z,
        v,
        l,
        &SurfaceParams {
            base_color: [1.0; 3],
            roughness,
            metallic: 1.0,
        },
    )[0]
}

/// A cell's lobe: its albedo with Fresnel 1 (`norm`), the share Schlick's term weighs
/// (`fres`), and its mean direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moments {
    pub norm: f32,
    pub fres: f32,
    pub avg: Vec3,
}

/// The moments of cell `(i, j)` from stratified GGX samples (Walter et al. 2007).
pub fn moments(i: usize, j: usize) -> Moments {
    let (r, v) = (cell_roughness(i), cell_view(j));
    let a = alpha(r);
    let n = MOMENT_SAMPLES;
    let (mut norm, mut fres, mut avg) = (0.0f64, 0.0f64, [0.0f64; 3]);
    for sa in 0..n {
        for sb in 0..n {
            let u1 = (sa as f32 + 0.5) / n as f32;
            let u2 = (sb as f32 + 0.5) / n as f32;
            let h = v3(ggx_sample([0.0, 0.0, 1.0], a, u1, u2));
            let l = h * (2.0 * v.dot(h)) - v;
            let pdf = ggx_pdf([0.0, 0.0, 1.0], arr(v), arr(l), a);
            if pdf <= 0.0 || !pdf.is_finite() {
                continue;
            }
            let w = (spec_cos(v, l, r) / pdf) as f64;
            norm += w;
            fres += w * ((1.0 - v.dot(h).clamp(0.0, 1.0)) as f64).powi(5);
            for (k, c) in [l.x, l.y, l.z].iter().enumerate() {
                avg[k] += w * *c as f64;
            }
        }
    }
    // A white metal's albedo is at most 1; near a mirror, f32 rounding in the huge D / pdf
    // ratio lifts the estimate a few tenths of a percent past it.
    let count = (n * n) as f64;
    let over = (norm / count).max(1.0);
    let (norm, fres) = (norm / over, fres / over);
    let mean = Vec3::new(avg[0] as f32, 0.0, avg[2] as f32).normalize_or_zero();
    Moments {
        norm: (norm / count) as f32,
        fres: (fres / count) as f32,
        avg: if mean.length() > 0.5 { mean } else { Vec3::Z },
    }
}

type M3 = [[f64; 3]; 3];

fn mat_mul(a: &M3, b: &M3) -> M3 {
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, value) in row.iter_mut().enumerate() {
            *value = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    out
}

fn mat_vec(m: &M3, v: Vec3) -> [f64; 3] {
    let x = [v.x as f64, v.y as f64, v.z as f64];
    [0, 1, 2].map(|r| m[r][0] * x[0] + m[r][1] * x[1] + m[r][2] * x[2])
}

fn det(m: &M3) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

fn inverse(m: &M3) -> M3 {
    let d = det(m);
    let c =
        |r0: usize, c0: usize, r1: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    [
        [c(1, 1, 2, 2) / d, -c(0, 1, 2, 2) / d, c(0, 1, 1, 2) / d],
        [-c(1, 0, 2, 2) / d, c(0, 0, 2, 2) / d, -c(0, 0, 1, 2) / d],
        [c(1, 0, 2, 1) / d, -c(0, 0, 2, 1) / d, c(0, 0, 1, 1) / d],
    ]
}

/// The frame `[X Y Z]` around the mean direction (columns, as rows of the matrix).
fn frame(avg: Vec3) -> M3 {
    let (x, z) = (avg.x as f64, avg.z as f64);
    [[z, 0.0, x], [0.0, 1.0, 0.0], [-x, 0.0, z]]
}

/// The LTC's matrix `M` for parameters `(m00, m11, m02)` around `avg`.
fn ltc_matrix(avg: Vec3, p: [f64; 3]) -> M3 {
    mat_mul(
        &frame(avg),
        &[[p[0], 0.0, p[2]], [0.0, p[1], 0.0], [0.0, 0.0, 1.0]],
    )
}

/// One cell's fitting problem.
struct Target {
    v: Vec3,
    roughness: f32,
    alpha: f32,
    norm: f64,
    avg: Vec3,
    /// GGX samples: direction, lobe value and its density.
    lobe: Vec<(Vec3, f64, f64)>,
}

impl Target {
    fn new(i: usize, j: usize, m: &Moments) -> Self {
        let (roughness, v) = (cell_roughness(i), cell_view(j));
        let a = alpha(roughness);
        let n = ERROR_SAMPLES;
        let mut lobe = Vec::with_capacity(n * n);
        for sa in 0..n {
            for sb in 0..n {
                let u1 = (sa as f32 + 0.5) / n as f32;
                let u2 = (sb as f32 + 0.5) / n as f32;
                let h = v3(ggx_sample([0.0, 0.0, 1.0], a, u1, u2));
                let l = h * (2.0 * v.dot(h)) - v;
                let pdf = ggx_pdf([0.0, 0.0, 1.0], arr(v), arr(l), a) as f64;
                lobe.push((l, spec_cos(v, l, roughness) as f64, pdf));
            }
        }
        Self {
            v,
            roughness,
            alpha: a,
            norm: m.norm as f64,
            avg: m.avg,
            lobe,
        }
    }

    /// The fit's error for parameters `p`: `|lobe − norm · LTC|³ / (pdf_ltc + pdf_lobe)` over
    /// samples of both.
    fn error(&self, p: [f64; 3]) -> f64 {
        if !(p[0] > 1e-7 && p[1] > 1e-7) || p.iter().any(|x| !x.is_finite()) {
            return f64::MAX;
        }
        let m = ltc_matrix(self.avg, p);
        let minv = inverse(&m);
        let det_inv = det(&minv).abs();
        let density = |w: Vec3| -> f64 {
            let o = mat_vec(&minv, w);
            let len = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
            if len <= 0.0 {
                return 0.0;
            }
            (o[2] / len).max(0.0) / std::f64::consts::PI * det_inv / (len * len * len)
        };
        let mut sum = 0.0;
        let mut count = 0usize;
        let mut add = |lobe: f64, d: f64, pdf_lobe: f64| {
            let total = d + pdf_lobe;
            if total > 0.0 && total.is_finite() {
                sum += (lobe - self.norm * d).abs().powi(3) / total;
            }
            count += 1;
        };
        for (l, value, pdf) in &self.lobe {
            add(*value, density(*l), *pdf);
        }
        let n = ERROR_SAMPLES;
        for sa in 0..n {
            for sb in 0..n {
                let u1 = (sa as f64 + 0.5) / n as f64;
                let u2 = (sb as f64 + 0.5) / n as f64;
                let r = u1.sqrt();
                let phi = std::f64::consts::TAU * u2;
                let local = [r * phi.cos(), r * phi.sin(), (1.0 - u1).max(0.0).sqrt()];
                let w = [0, 1, 2].map(|k| (0..3).map(|c| m[k][c] * local[c]).sum::<f64>());
                let len = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
                let l = Vec3::new(
                    (w[0] / len) as f32,
                    (w[1] / len) as f32,
                    (w[2] / len) as f32,
                );
                let pdf = ggx_pdf([0.0, 0.0, 1.0], arr(self.v), arr(l), self.alpha) as f64;
                add(spec_cos(self.v, l, self.roughness) as f64, density(l), pdf);
            }
        }
        sum / count as f64
    }
}

/// Nelder-Mead from `start` with steps of [`SIMPLEX_STEP`]: reflection 1, expansion 2,
/// contraction 0.5, shrink 0.5, until the error spread is under [`SPREAD`] of the best or
/// [`MAX_ITERATIONS`].
fn nelder_mead<const N: usize>(f: impl Fn([f64; N]) -> f64, start: [f64; N]) -> [f64; N] {
    let mut simplex: Vec<([f64; N], f64)> = (0..=N)
        .map(|k| {
            let mut x = start;
            if k > 0 {
                x[k - 1] += SIMPLEX_STEP;
            }
            (x, f(x))
        })
        .collect();
    let along = |a: [f64; N], b: [f64; N], t: f64| {
        let mut out = a;
        for k in 0..N {
            out[k] = a[k] + t * (b[k] - a[k]);
        }
        out
    };
    for _ in 0..MAX_ITERATIONS {
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (best, worst) = (simplex[0].1, simplex[N].1);
        if worst - best <= SPREAD * best.abs() {
            break;
        }
        let mut c = [0.0; N];
        for (x, _) in &simplex[..N] {
            for k in 0..N {
                c[k] += x[k] / N as f64;
            }
        }
        let xw = simplex[N].0;
        let xr = along(c, xw, -1.0);
        let fr = f(xr);
        if fr < best {
            let xe = along(c, xw, -2.0);
            let fe = f(xe);
            simplex[N] = if fe < fr { (xe, fe) } else { (xr, fr) };
        } else if fr < simplex[N - 1].1 {
            simplex[N] = (xr, fr);
        } else {
            let xc = along(c, xw, 0.5);
            let fc = f(xc);
            if fc < worst {
                simplex[N] = (xc, fc);
            } else {
                let x0 = simplex[0].0;
                for point in simplex.iter_mut().skip(1) {
                    let x = along(x0, point.0, 0.5);
                    *point = (x, f(x));
                }
            }
        }
    }
    simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
    simplex[0].0
}

/// One fitted cell: the fit's parameters, which start its neighbour's fit, and the table entry
/// `[a, b, c, d, norm − fres, fres]` with M⁻¹ = [[a, 0, b], [0, 1, 0], [c, 0, d]].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitCell {
    pub params: [f64; 3],
    pub cell: [f32; 6],
}

/// Fits cell `(i, j)` from `start` (`m00, m11, m02`). Row 0 (normal view) is isotropic: one
/// parameter, `m00 = m11` and `m02 = 0`.
pub fn fit_cell(i: usize, j: usize, start: [f64; 3]) -> FitCell {
    let m = moments(i, j);
    let target = Target::new(i, j, &m);
    let params = if j == 0 {
        let [s] = nelder_mead(|p: [f64; 1]| target.error([p[0], p[0], 0.0]), [start[0]]);
        [s, s, 0.0]
    } else {
        nelder_mead(|p| target.error(p), start)
    };
    let minv = inverse(&ltc_matrix(m.avg, params));
    let s = minv[1][1];
    FitCell {
        params,
        cell: [
            (minv[0][0] / s) as f32,
            (minv[0][2] / s) as f32,
            (minv[2][0] / s) as f32,
            (minv[2][2] / s) as f32,
            m.norm - m.fres,
            m.fres,
        ],
    }
}

/// The parameters that give a table entry's matrix around cell `(i, j)`'s mean direction: what
/// [`fit_cell`] found there, to rounding. LTCs do not change with the matrix's scale.
pub fn params_of(i: usize, j: usize, cell: [f32; 6]) -> [f64; 3] {
    let [a, b, c, d, ..] = cell.map(|x| x as f64);
    let m = inverse(&[[a, 0.0, b], [0.0, 1.0, 0.0], [c, 0.0, d]]);
    let r = frame(moments(i, j).avg);
    let rt = [0, 1, 2].map(|row| [0, 1, 2].map(|col| r[col][row]));
    let k = mat_mul(&rt, &m);
    let s = k[2][2];
    [k[0][0] / s, k[1][1] / s, k[0][2] / s]
}

/// Where cell `(i, j)`'s fit starts: its neighbour at the previous view angle, or at normal
/// view the next rougher cell, or the plain cosine at the roughest.
pub fn start_cell(i: usize, j: usize) -> Option<(usize, usize)> {
    if j > 0 {
        Some((i, j - 1))
    } else if i + 1 < LTC_SIZE {
        Some((i + 1, 0))
    } else {
        None
    }
}

/// The whole table, cell `(i, j)` at `j · 64 + i`. Rows go from the roughest down, view angles
/// up from normal; each fit starts from [`start_cell`]'s stored entry, through [`params_of`], so
/// a re-fit from the table starts exactly where the table's fit did (sharp lobes have several
/// minima close together). The view-angle rows of different
/// roughnesses are independent once their first cells are fitted, so they run on several
/// threads; the result does not depend on how many.
pub fn fit_table() -> Vec<[f32; 6]> {
    let mut first = vec![[1.0, 1.0, 0.0]; LTC_SIZE];
    let mut table = vec![[0.0f32; 6]; LTC_SIZE * LTC_SIZE];
    for i in (0..LTC_SIZE).rev() {
        let start = if i + 1 < LTC_SIZE {
            first[i + 1]
        } else {
            [1.0, 1.0, 0.0]
        };
        let fit = fit_cell(i, 0, start);
        first[i] = params_of(i, 0, fit.cell);
        table[i] = fit.cell;
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let rows: Vec<(usize, Vec<[f32; 6]>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let first = &first;
                scope.spawn(move || {
                    let mut out = Vec::new();
                    for i in (t..LTC_SIZE).step_by(threads) {
                        let mut params = first[i];
                        let mut cells = Vec::with_capacity(LTC_SIZE - 1);
                        for j in 1..LTC_SIZE {
                            let fit = fit_cell(i, j, params);
                            params = params_of(i, j, fit.cell);
                            cells.push(fit.cell);
                        }
                        out.push((i, cells));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("fit thread"))
            .collect()
    });
    for (i, cells) in rows {
        for (k, cell) in cells.into_iter().enumerate() {
            table[(k + 1) * LTC_SIZE + i] = cell;
        }
    }
    table
}

/// The source of `src/ltc_table.rs` for `table`.
pub fn table_source(table: &[[f32; 6]]) -> String {
    let mut out = String::new();
    out.push_str(
        "//! The LTC table: M⁻¹ = [[a, 0, b], [0, 1, 0], [c, 0, d]] and the Fresnel weights\n\
         //! (norm − fres, fres) per roughness (`i / 63`, across) and view angle\n\
         //! (`cos θ = 1 − (j / 63)²`, down), fitted to the specular lobe of `units::brdf_cos`\n\
         //! (metallic 1, base colour 1) by `ltc_fit`. Cell `(i, j)` is entry `j · 64 + i`.\n\
         //!\n\
         //! Generated: do not edit by hand. From `engine/`:\n\
         //! `cargo run -p euc_lighting --release --example fit_ltc -- crates/rendering/euc_lighting/src/ltc_table.rs`\n\n",
    );
    out.push_str("pub const LTC_SIZE: usize = 64;\n\n#[rustfmt::skip]\npub static LTC_TABLE: [[f32; 6]; 4096] = [\n");
    for cell in table {
        out.push_str(&format!(
            "    [{:?}, {:?}, {:?}, {:?}, {:?}, {:?}],\n",
            cell[0], cell[1], cell[2], cell[3], cell[4], cell[5]
        ));
    }
    out.push_str("];\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ltc::{polygon_integral, LtcLobe, LTC_TABLE};

    #[test]
    fn ltc_table_reproduces_from_the_fit() {
        let polygons = [
            [
                Vec3::new(-0.5, -0.5, 1.0),
                Vec3::new(0.5, -0.5, 1.0),
                Vec3::new(0.5, 0.5, 1.0),
                Vec3::new(-0.5, 0.5, 1.0),
            ],
            [
                Vec3::new(0.2, -0.4, 0.6),
                Vec3::new(1.2, -0.4, 0.9),
                Vec3::new(1.2, 0.6, 0.9),
                Vec3::new(0.2, 0.6, 0.6),
            ],
            [
                Vec3::new(-1.0, -1.0, 0.5),
                Vec3::new(1.0, -1.0, 0.5),
                Vec3::new(1.0, 1.0, -0.5),
                Vec3::new(-1.0, 1.0, -0.5),
            ],
            [
                Vec3::new(-0.8, 0.1, 0.3),
                Vec3::new(-0.2, 0.1, 0.3),
                Vec3::new(-0.2, 0.7, 1.0),
                Vec3::new(-0.8, 0.7, 1.0),
            ],
        ];
        for (i, j) in [(63, 0), (63, 40), (32, 20), (16, 50), (8, 10), (3, 63)] {
            let stored = LTC_TABLE[j * LTC_SIZE + i];
            let m = moments(i, j);
            assert!(
                (m.norm - m.fres - stored[4]).abs() <= 1e-5,
                "({i}, {j}) norm"
            );
            assert!((m.fres - stored[5]).abs() <= 1e-5, "({i}, {j}) fres");
            let start = match start_cell(i, j) {
                Some((si, sj)) => params_of(si, sj, LTC_TABLE[sj * LTC_SIZE + si]),
                None => [1.0, 1.0, 0.0],
            };
            let refit = LtcLobe::from_cell(fit_cell(i, j, start).cell);
            let table = LtcLobe::from_cell(stored);
            for (k, polygon) in polygons.iter().enumerate() {
                let a = polygon_integral(&polygon.map(|v| refit.apply(v)));
                let b = polygon_integral(&polygon.map(|v| table.apply(v)));
                // A lobe integrates to 1 over the sphere, so an absolute 0.001 bounds the tails
                // the fit barely constrains (the far side of a sharp, grazing lobe).
                assert!(
                    (a - b).abs() <= (0.01 * b).max(1e-3),
                    "({i}, {j}) polygon {k}: refit {a} table {b}"
                );
            }
        }
    }

    #[test]
    fn cells_cover_roughness_and_view() {
        assert_eq!(cell_roughness(63), 1.0);
        assert_eq!(cell_view(0), Vec3::new(0.0, 0.0, 1.0));
        let grazing = cell_view(63);
        assert!((grazing.z - 1.57f32.cos()).abs() < 1e-6);
    }
}
