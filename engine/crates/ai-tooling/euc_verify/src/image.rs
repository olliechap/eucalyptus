//! Images for goldens: 8-bit sRGB RGBA in memory, PNG on disk, and a perceptual compare.
//!
//! [`flip`] is the comparison: a FLIP-like perceptual difference (see that function) written
//! here in safe Rust, with a heatmap image for reviewers.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::VerifyError;

/// An 8-bit sRGB image with straight alpha, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// An image from RGBA bytes; the length must be `width * height * 4`.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, VerifyError> {
        if rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
            return Err(VerifyError::Image(format!(
                "{width}x{height} needs {} bytes of RGBA, got {}",
                u64::from(width) * u64::from(height) * 4,
                rgba.len()
            )));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// One colour everywhere.
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        Self {
            width,
            height,
            rgba: rgba.repeat((width * height) as usize),
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        let i = ((y * self.width + x) * 4) as usize;
        self.rgba[i..i + 4].copy_from_slice(&rgba);
    }

    pub fn decode_png(bytes: &[u8]) -> Result<Self, VerifyError> {
        let decoded = euc_asset_pipeline::decode_png(bytes)
            .map_err(|err| VerifyError::Image(err.to_string()))?;
        Self::new(decoded.width, decoded.height, decoded.rgba)
    }

    pub fn encode_png(&self) -> Result<Vec<u8>, VerifyError> {
        euc_asset_pipeline::encode_png(self.width, self.height, &self.rgba)
            .map_err(|err| VerifyError::Image(err.to_string()))
    }

    pub fn load_png(path: &Path) -> Result<Self, VerifyError> {
        let bytes = std::fs::read(path).map_err(|err| VerifyError::io(path, err))?;
        Self::decode_png(&bytes).map_err(|err| VerifyError::parse(path, err))
    }

    pub fn save_png(&self, path: &Path) -> Result<(), VerifyError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|err| VerifyError::io(dir, err))?;
        }
        std::fs::write(path, self.encode_png()?).map_err(|err| VerifyError::io(path, err))
    }

    /// The pixels inside `rect`, which must lie inside the image.
    pub fn crop(&self, rect: Rect) -> Image {
        let (x, y, w, h) = (
            rect.x as usize,
            rect.y as usize,
            rect.w as usize,
            rect.h as usize,
        );
        let stride = self.width as usize * 4;
        let mut rgba = Vec::with_capacity(w * h * 4);
        for row in y..y + h {
            let start = row * stride + x * 4;
            rgba.extend_from_slice(&self.rgba[start..start + w * 4]);
        }
        Image {
            width: rect.w,
            height: rect.h,
            rgba,
        }
    }

    /// BLAKE3 of the size and pixels, in hex: equal hashes mean equal images.
    pub fn content_hash(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.width.to_le_bytes());
        hasher.update(&self.height.to_le_bytes());
        hasher.update(&self.rgba);
        hasher.finalize().to_hex().to_string()
    }
}

/// A rectangle of pixels left out of a comparison, such as a clock on a HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && y >= self.y && x - self.x < self.w && y - self.y < self.h
    }
}

/// Pixels per degree of visual angle for a 0.7 m wide 3840-pixel monitor seen from 0.7 m,
/// the viewing setup FLIP's paper uses by default.
pub const DEFAULT_PPD: f32 = 67.02;

/// A perceptual difference between two images.
#[derive(Clone, Debug, PartialEq)]
pub struct FlipResult {
    /// Per-pixel difference in 0..=1, row-major; masked pixels are 0.
    pub error: Vec<f32>,
    pub width: u32,
    pub height: u32,
    /// Mean over unmasked pixels.
    pub mean: f32,
    /// 99th percentile over unmasked pixels.
    pub p99: f32,
    pub max: f32,
    /// Pixels the statistics count.
    pub counted: u64,
}

impl FlipResult {
    /// The difference as a heatmap: black for none, through purple and orange, to pale yellow
    /// for the most (a magma-like ramp, as FLIP's reference viewer shows it).
    pub fn heatmap(&self) -> Image {
        let mut rgba = Vec::with_capacity(self.error.len() * 4);
        for &e in &self.error {
            let [r, g, b] = magma(e);
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        Image {
            width: self.width,
            height: self.height,
            rgba,
        }
    }
}

/// Key colours of a magma-like ramp, evenly spaced from 0 to 1.
const MAGMA: [[f32; 3]; 9] = [
    [0.0, 0.0, 0.016],
    [0.11, 0.063, 0.267],
    [0.31, 0.071, 0.482],
    [0.506, 0.145, 0.506],
    [0.71, 0.212, 0.478],
    [0.898, 0.314, 0.392],
    [0.984, 0.529, 0.38],
    [0.996, 0.761, 0.529],
    [0.988, 0.992, 0.749],
];

fn magma(value: f32) -> [u8; 3] {
    let t = value.clamp(0.0, 1.0) * (MAGMA.len() - 1) as f32;
    let i = (t.floor() as usize).min(MAGMA.len() - 2);
    let f = t - i as f32;
    let mut out = [0u8; 3];
    for c in 0..3 {
        let v = MAGMA[i][c] + (MAGMA[i + 1][c] - MAGMA[i][c]) * f;
        out[c] = (v * 255.0 + 0.5) as u8;
    }
    out
}

// ---------------------------------------------------------------------------------------------
// FLIP-like perceptual difference.

const QC: f32 = 0.7;
const PC: f32 = 0.4;
const PT: f32 = 0.95;
/// Feature detection scale, in degrees.
const FEATURE_W: f32 = 0.082;

/// Contrast sensitivity of one opponent channel as a sum of two Gaussians: `(a1, b1, a2, b2)`.
const CSF: [(f32, f32, f32, f32); 3] = [
    (1.0, 0.0047, 0.0, 1e-5),  // achromatic
    (1.0, 0.0053, 0.0, 1e-5),  // red-green
    (34.1, 0.04, 13.5, 0.025), // blue-yellow
];

/// D65 white in XYZ, the XYZ of linear RGB (1, 1, 1).
const WHITE: [f32; 3] = [0.950_47, 1.0, 1.088_83];

/// A FLIP-like perceptual difference of `test` against `reference`, in 0..=1 per pixel.
///
/// It follows the published LDR-FLIP pipeline (Andersson et al. 2020, "FLIP: A Difference
/// Evaluator for Alternating Images"), written here from the paper rather than taken from
/// NVIDIA's code, so values are close to the reference tool's but not bit-identical:
///
/// 1. Colour: both images go to the linear opponent space YCxCz, each channel is blurred by
///    its contrast-sensitivity filter for `ppd` pixels per degree, and the result goes back to
///    linear RGB, then to L\*a\*b\* with the Hunt adjustment. The HyAB distance between the two
///    is raised to 0.7 and remapped so that 0.4 of the largest possible distance maps to 0.95.
/// 2. Features: edges (first Gaussian derivative) and points (second derivative) of the
///    luminance at 0.082 degrees. The larger change of the two, over √2, raised to 0.5, is the
///    feature difference.
/// 3. The pixel's difference is the colour difference raised to `1 - feature difference`.
///
/// Pixels inside `masks` count as equal and are left out of the statistics. Images of
/// different sizes are an error.
pub fn flip(
    reference: &Image,
    test: &Image,
    ppd: f32,
    masks: &[Rect],
) -> Result<FlipResult, VerifyError> {
    if reference.width != test.width || reference.height != test.height {
        return Err(VerifyError::Image(format!(
            "sizes differ: the golden is {}x{}, the image is {}x{}",
            reference.width, reference.height, test.width, test.height
        )));
    }
    let (w, h) = (reference.width as usize, reference.height as usize);
    let ppd = if ppd.is_finite() && ppd > 0.0 {
        ppd
    } else {
        DEFAULT_PPD
    };
    let kernels = Kernels::new(ppd);
    let mut error = vec![0.0f32; w * h];
    // A pixel's difference depends only on pixels within the kernels' reach, so outside the
    // changed pixels' bounding box grown by twice the reach it is exactly zero. Only that
    // window is computed; clamping at its inner edges cannot reach a pixel that could differ.
    if let Some(window) = changed_window(reference, test, 2 * kernels.reach) {
        let part = flip_window(&reference.crop(window), &test.crop(window), &kernels);
        let (x0, y0, ww) = (window.x as usize, window.y as usize, window.w as usize);
        for (row, values) in part.chunks(ww.max(1)).enumerate() {
            let start = (y0 + row) * w + x0;
            error[start..start + ww].copy_from_slice(values);
        }
    }
    let masked = |i: usize| {
        masks
            .iter()
            .any(|m| m.contains((i % w.max(1)) as u32, (i / w.max(1)) as u32))
    };
    if !masks.is_empty() {
        for (i, value) in error.iter_mut().enumerate() {
            if masked(i) {
                *value = 0.0;
            }
        }
    }
    let mut counted: Vec<f32> = if masks.is_empty() {
        error.clone()
    } else {
        error
            .iter()
            .enumerate()
            .filter(|(i, _)| !masked(*i))
            .map(|(_, v)| *v)
            .collect()
    };
    let n = counted.len();
    let mean = if n == 0 {
        0.0
    } else {
        (counted.iter().map(|v| f64::from(*v)).sum::<f64>() / n as f64) as f32
    };
    let max = counted.iter().copied().fold(0.0f32, f32::max);
    let p99 = percentile(&mut counted, 0.99);
    Ok(FlipResult {
        error,
        width: w as u32,
        height: h as u32,
        mean,
        p99,
        max,
        counted: n as u64,
    })
}

/// The bounding box of the pixels that differ, grown by `margin` and clipped to the image.
fn changed_window(a: &Image, b: &Image, margin: usize) -> Option<Rect> {
    let (w, h) = (a.width as usize, a.height as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (y, (row_a, row_b)) in a
        .rgba
        .chunks(w.max(1) * 4)
        .zip(b.rgba.chunks(w.max(1) * 4))
        .enumerate()
    {
        if row_a == row_b {
            continue;
        }
        let first = row_a
            .chunks(4)
            .zip(row_b.chunks(4))
            .position(|(p, q)| p != q)
            .unwrap_or(0);
        let last = w
            - 1
            - row_a
                .chunks(4)
                .rev()
                .zip(row_b.chunks(4).rev())
                .position(|(p, q)| p != q)
                .unwrap_or(0);
        x0 = x0.min(first);
        x1 = x1.max(last);
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    if x0 == usize::MAX {
        return None;
    }
    let (x0, y0) = (x0.saturating_sub(margin), y0.saturating_sub(margin));
    let (x1, y1) = ((x1 + margin).min(w - 1), (y1 + margin).min(h - 1));
    Some(Rect {
        x: x0 as u32,
        y: y0 as u32,
        w: (x1 - x0 + 1) as u32,
        h: (y1 - y0 + 1) as u32,
    })
}

/// The `q` quantile (0..=1) by nearest rank. Reorders `values`.
fn percentile(values: &mut [f32], q: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let rank = ((q * values.len() as f32).ceil() as usize).clamp(1, values.len());
    *values.select_nth_unstable_by(rank - 1, f32::total_cmp).1
}

/// One separable filter: `row` across, then `col` down, from plane `input`, added into plane
/// `output`.
struct Pass {
    input: usize,
    output: usize,
    row: Vec<f32>,
    col: Vec<f32>,
}

/// The filters for one pixels-per-degree.
struct Kernels {
    /// Contrast sensitivity, from the Y, Cx and Cz planes into their filtered planes.
    csf: Vec<Pass>,
    /// Edges and points of the luminance: x and y edge, then x and y point.
    features: Vec<Pass>,
    /// The widest radius of any of them.
    reach: usize,
}

impl Kernels {
    fn new(ppd: f32) -> Self {
        let pi = std::f32::consts::PI;
        let mut csf = Vec::new();
        for (channel, (a1, b1, a2, b2)) in CSF.into_iter().enumerate() {
            let widest = if a2 > 0.0 { b1.max(b2) } else { b1 };
            let radius = ((3.0 * (widest / (2.0 * pi * pi)).sqrt() * ppd).ceil() as i32).max(1);
            let term = |b: f32| -> Vec<f32> {
                (-radius..=radius)
                    .map(|x| {
                        let d = x as f32 / ppd;
                        (-pi * pi * d * d / b).exp()
                    })
                    .collect()
            };
            let mut terms = vec![(a1 * (pi / b1).sqrt(), term(b1))];
            if a2 > 0.0 {
                terms.push((a2 * (pi / b2).sqrt(), term(b2)));
            }
            // The 2D kernel is the weighted sum of the terms' outer products; it sums to one.
            let total: f32 = terms
                .iter()
                .map(|(weight, kernel)| weight * kernel.iter().sum::<f32>().powi(2))
                .sum();
            for (weight, kernel) in terms {
                csf.push(Pass {
                    input: channel,
                    output: channel,
                    row: kernel.iter().map(|k| k * weight / total).collect(),
                    col: kernel,
                });
            }
        }

        let sd = 0.5 * FEATURE_W * ppd;
        let radius = (3.0 * sd).ceil() as i32;
        let taps: Vec<f32> = (-radius..=radius).map(|x| x as f32).collect();
        let gauss: Vec<f32> = taps
            .iter()
            .map(|x| (-(x * x) / (2.0 * sd * sd)).exp())
            .collect();
        let gauss_sum: f32 = gauss.iter().sum();
        let smooth: Vec<f32> = gauss.iter().map(|g| g / gauss_sum).collect();
        // Derivative kernels with positive weights summing to 1 and negative ones to -1.
        let signed = |raw: Vec<f32>| -> Vec<f32> {
            let positive: f32 = raw.iter().filter(|v| **v > 0.0).sum();
            let negative: f32 = -raw.iter().filter(|v| **v < 0.0).sum::<f32>();
            raw.into_iter()
                .map(|v| {
                    if v > 0.0 {
                        v / positive
                    } else if v < 0.0 {
                        v / negative
                    } else {
                        0.0
                    }
                })
                .collect()
        };
        let edge = signed(taps.iter().zip(&gauss).map(|(x, g)| -x * g).collect());
        let point = signed(
            taps.iter()
                .zip(&gauss)
                .map(|(x, g)| (x * x / (sd * sd) - 1.0) * g)
                .collect(),
        );
        // The Y plane holds 116·Y/Yn − 16 and features want Y/Yn. Each pass has a derivative
        // kernel, which sums to zero and so drops the offset; the 1/116 goes on the other one.
        let scaled: Vec<f32> = smooth.iter().map(|v| v / 116.0).collect();
        let feature = |output: usize, row: &Vec<f32>, col: &Vec<f32>| Pass {
            input: 0,
            output,
            row: row.clone(),
            col: col.clone(),
        };
        let features = vec![
            feature(0, &edge, &scaled),
            feature(1, &scaled, &edge),
            feature(2, &point, &scaled),
            feature(3, &scaled, &point),
        ];
        let reach = csf
            .iter()
            .chain(&features)
            .map(|pass| pass.row.len().max(pass.col.len()) / 2)
            .max()
            .unwrap_or(0);
        Self {
            csf,
            features,
            reach,
        }
    }
}

/// FLIP over a whole (cropped) image pair.
fn flip_window(reference: &Image, test: &Image, kernels: &Kernels) -> Vec<f32> {
    let (w, h) = (reference.width as usize, reference.height as usize);
    let reference = opponent_planes(reference);
    let test = opponent_planes(test);
    let colour_ref = separable(&reference, w, h, &kernels.csf, 3);
    let colour_test = separable(&test, w, h, &kernels.csf, 3);
    let features_ref = separable(&reference, w, h, &kernels.features, 4);
    let features_test = separable(&test, w, h, &kernels.features, 4);
    let cmax = hyab(
        hunt(lab_of_linear([0.0, 1.0, 0.0])),
        hunt(lab_of_linear([0.0, 0.0, 1.0])),
    )
    .powf(QC);
    par_rows(w, h, |y, dst| {
        for (x, out) in dst.iter_mut().enumerate() {
            let i = y * w + x;
            let length =
                |f: &[Vec<f32>], a: usize| (f[a][i] * f[a][i] + f[a + 1][i] * f[a + 1][i]).sqrt();
            let edge = (length(&features_ref, 0) - length(&features_test, 0)).abs();
            let point = (length(&features_ref, 2) - length(&features_test, 2)).abs();
            // The feature exponent is 0.5.
            let feature = (edge.max(point) / std::f32::consts::SQRT_2).sqrt();
            let same = (0..3).all(|c| colour_ref[c][i] == colour_test[c][i]);
            let colour = if same {
                0.0
            } else {
                let distance = hyab(hunt_lab(&colour_ref, i), hunt_lab(&colour_test, i)).powf(QC);
                if distance < PC * cmax {
                    PT / PC * distance / cmax
                } else {
                    PT + (distance - PC * cmax) / (cmax - PC * cmax) * (1.0 - PT)
                }
            };
            let value = colour.clamp(0.0, 1.0).powf(1.0 - feature.clamp(0.0, 1.0));
            *out = if value.is_finite() { value } else { 1.0 };
        }
    })
}

/// Linear YCxCz planes: Y as 116·Y/Yn − 16, Cx, Cz.
fn opponent_planes(image: &Image) -> Vec<Vec<f32>> {
    let (w, h) = (image.width as usize, image.height as usize);
    let table: Vec<f32> = (0..256).map(|v| srgb_to_linear(v as f32 / 255.0)).collect();
    par_planes(3, w, h, |y0, y1, block| {
        for y in y0..y1 {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let p = &image.rgba[i..i + 4];
                // Alpha is composited over black, as a screen shows it.
                let alpha = f32::from(p[3]) / 255.0;
                let rgb = [
                    table[p[0] as usize] * alpha,
                    table[p[1] as usize] * alpha,
                    table[p[2] as usize] * alpha,
                ];
                let [cx, cy, cz] = xyz_of_linear(rgb);
                let (xn, yn, zn) = (cx / WHITE[0], cy / WHITE[1], cz / WHITE[2]);
                let o = (y - y0) * w + x;
                block[0][o] = 116.0 * yn - 16.0;
                block[1][o] = 500.0 * (xn - yn);
                block[2][o] = 200.0 * (yn - zn);
            }
        }
    })
}

/// Filtered YCxCz at pixel `i` back in linear RGB, clamped, then L*a*b* with the Hunt effect.
fn hunt_lab(planes: &[Vec<f32>], i: usize) -> [f32; 3] {
    let yn = (planes[0][i] + 16.0) / 116.0;
    let xn = planes[1][i] / 500.0 + yn;
    let zn = yn - planes[2][i] / 200.0;
    let rgb =
        linear_of_xyz([xn * WHITE[0], yn * WHITE[1], zn * WHITE[2]]).map(|c| c.clamp(0.0, 1.0));
    hunt(lab_of_linear(rgb))
}

/// Runs separable `passes` over `inputs`, clamping at the edges, into `outputs` planes.
fn separable(
    inputs: &[Vec<f32>],
    w: usize,
    h: usize,
    passes: &[Pass],
    outputs: usize,
) -> Vec<Vec<f32>> {
    let reach_y = passes.iter().map(|p| p.col.len() / 2).max().unwrap_or(0);
    let reach_x = passes.iter().map(|p| p.row.len() / 2).max().unwrap_or(0);
    par_planes(outputs, w, h, |y0, y1, block| {
        let top = y0.saturating_sub(reach_y);
        let bottom = (y1 + reach_y).min(h);
        let mut rows = vec![0.0f32; (bottom - top) * w];
        let mut padded = Vec::with_capacity(w + 2 * reach_x);
        for pass in passes {
            let input = &inputs[pass.input];
            // Across: every source row this block's output rows read.
            let r = pass.row.len() / 2;
            for (sy, dst) in (top..bottom).zip(rows.chunks_mut(w)) {
                let src = &input[sy * w..(sy + 1) * w];
                padded.clear();
                padded.extend(std::iter::repeat_n(src[0], r));
                padded.extend_from_slice(src);
                padded.extend(std::iter::repeat_n(src[w - 1], r));
                dst.fill(0.0);
                for (k, weight) in pass.row.iter().enumerate() {
                    for (d, s) in dst.iter_mut().zip(&padded[k..k + w]) {
                        *d += weight * s;
                    }
                }
            }
            // Down.
            let r = pass.col.len() / 2;
            let out = &mut block[pass.output];
            for y in y0..y1 {
                let dst = &mut out[(y - y0) * w..(y - y0 + 1) * w];
                for (k, weight) in pass.col.iter().enumerate() {
                    let sy = (y + k).saturating_sub(r).min(h - 1);
                    let src = &rows[(sy - top) * w..(sy - top + 1) * w];
                    for (d, s) in dst.iter_mut().zip(src) {
                        *d += weight * s;
                    }
                }
            }
        }
    })
}

/// Builds `planes` planes of `w` by `h` in blocks of rows, one block per core.
/// `fill(y0, y1, block)` fills rows `y0..y1` of every plane (`block[p]` starts at row `y0`).
/// Each row depends only on its index, so the result does not depend on the thread count.
fn par_planes(
    planes: usize,
    w: usize,
    h: usize,
    fill: impl Fn(usize, usize, &mut [&mut [f32]]) + Sync,
) -> Vec<Vec<f32>> {
    let mut out: Vec<Vec<f32>> = (0..planes).map(|_| vec![0.0f32; w * h]).collect();
    if w == 0 || h == 0 || planes == 0 {
        return out;
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16);
    let rows_per_block = if threads <= 1 || w * h < 1 << 16 {
        h
    } else {
        h.div_ceil(threads)
    };
    // Blocks of rows, each holding its slice of every plane.
    let mut chunks: Vec<_> = out
        .iter_mut()
        .map(|plane| plane.chunks_mut(rows_per_block * w))
        .collect();
    let mut blocks: Vec<Vec<&mut [f32]>> = Vec::new();
    'blocks: loop {
        let mut block = Vec::with_capacity(planes);
        for chunk in chunks.iter_mut() {
            match chunk.next() {
                Some(slice) => block.push(slice),
                None => break 'blocks,
            }
        }
        blocks.push(block);
    }
    let fill = &fill;
    std::thread::scope(|scope| {
        let mut blocks = blocks.into_iter().enumerate();
        // The calling thread takes the first block itself.
        let first = blocks.next();
        for (index, mut block) in blocks {
            scope.spawn(move || {
                let y0 = index * rows_per_block;
                let y1 = y0 + block[0].len() / w;
                fill(y0, y1, &mut block);
            });
        }
        if let Some((_, mut block)) = first {
            let y1 = block[0].len() / w;
            fill(0, y1, &mut block);
        }
    });
    out
}

/// One plane, row by row in parallel: see [`par_planes`].
fn par_rows(w: usize, h: usize, row: impl Fn(usize, &mut [f32]) + Sync) -> Vec<f32> {
    par_planes(1, w, h, |y0, y1, block| {
        for (y, dst) in (y0..y1).zip(block[0].chunks_mut(w)) {
            row(y, dst);
        }
    })
    .pop()
    .unwrap_or_default()
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn xyz_of_linear([r, g, b]: [f32; 3]) -> [f32; 3] {
    [
        0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b,
        0.212_672_9 * r + 0.715_152_2 * g + 0.072_175 * b,
        0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b,
    ]
}

fn linear_of_xyz([x, y, z]: [f32; 3]) -> [f32; 3] {
    [
        3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z,
        -0.969_266 * x + 1.876_010_8 * y + 0.041_556 * z,
        0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z,
    ]
}

fn lab_of_linear(rgb: [f32; 3]) -> [f32; 3] {
    let [x, y, z] = xyz_of_linear(rgb);
    let f = |t: f32| {
        let delta: f32 = 6.0 / 29.0;
        if t > delta.powi(3) {
            t.cbrt()
        } else {
            t / (3.0 * delta * delta) + 4.0 / 29.0
        }
    };
    let (fx, fy, fz) = (f(x / WHITE[0]), f(y / WHITE[1]), f(z / WHITE[2]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// The Hunt effect: chroma scales with lightness.
fn hunt([l, a, b]: [f32; 3]) -> [f32; 3] {
    [l, 0.01 * l * a, 0.01 * l * b]
}

/// HyAB: lightness difference plus Euclidean chroma difference.
fn hyab(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).abs() + ((a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> Image {
        let mut image = Image::filled(w, h, [0, 0, 0, 255]);
        for y in 0..h {
            for x in 0..w {
                let v = (x * 255 / (w - 1)) as u8;
                image.set_pixel(x, y, [v, (y * 255 / (h - 1)) as u8, 128, 255]);
            }
        }
        image
    }

    #[test]
    fn identical_images_have_no_difference() {
        let image = gradient(48, 32);
        let result = flip(&image, &image, DEFAULT_PPD, &[]).unwrap();
        assert_eq!(result.counted, 48 * 32);
        assert!(result.mean < 1e-6 && result.max < 1e-6, "{result:?}");
    }

    #[test]
    fn a_changed_patch_shows_where_it_changed_and_masks_hide_it() {
        let reference = gradient(64, 64);
        let mut test = reference.clone();
        for y in 20..30 {
            for x in 20..30 {
                test.set_pixel(x, y, [255, 0, 255, 255]);
            }
        }
        let result = flip(&reference, &test, DEFAULT_PPD, &[]).unwrap();
        let inside = result.error[25 * 64 + 25];
        let far = result.error[60 * 64 + 2];
        assert!(
            inside > 0.5,
            "magenta on a gradient is a large difference: {inside}"
        );
        assert!(far < 0.01, "far from the patch nothing changed: {far}");
        assert!(
            result.p99 > 0.3 && result.mean > 0.01,
            "{} {}",
            result.p99,
            result.mean
        );
        let mask = Rect {
            x: 10,
            y: 10,
            w: 30,
            h: 30,
        };
        let masked = flip(&reference, &test, DEFAULT_PPD, &[mask]).unwrap();
        assert!(
            masked.mean < 0.01,
            "the mask covers the change: {}",
            masked.mean
        );
        assert_eq!(masked.counted, 64 * 64 - 900);
        let heatmap = result.heatmap();
        assert_eq!(heatmap.pixel(2, 60)[..3], magma(far)[..]);
        assert!(heatmap.pixel(25, 25)[0] > 200, "hot pixels are bright");
    }

    #[test]
    fn sparse_one_level_noise_passes_the_default_thresholds_and_sizes_must_match() {
        // Rasteriser noise: one pixel in eight off by one level.
        let reference = gradient(40, 40);
        let mut test = reference.clone();
        for (i, byte) in test.rgba.iter_mut().enumerate().step_by(4) {
            if (i / 4) % 8 == 3 {
                *byte = byte.saturating_add(1);
            }
        }
        let result = flip(&reference, &test, DEFAULT_PPD, &[]).unwrap();
        assert!(result.mean > 0.0, "a change is never exactly zero");
        assert!(
            result.mean <= 0.01 && result.p99 <= 0.1,
            "{} {}",
            result.mean,
            result.p99
        );
        assert!(flip(&reference, &gradient(40, 41), DEFAULT_PPD, &[]).is_err());
    }

    #[test]
    fn parallel_rows_cover_every_row_once_in_order() {
        let (w, h) = (300, 301);
        let planes = par_planes(2, w, h, |y0, y1, block| {
            for y in y0..y1 {
                for x in 0..w {
                    block[0][(y - y0) * w + x] = (y * w + x) as f32;
                    block[1][(y - y0) * w + x] += 1.0;
                }
            }
        });
        assert!(planes[0].iter().enumerate().all(|(i, v)| *v == i as f32));
        assert!(planes[1].iter().all(|v| *v == 1.0));
        let pass = Pass {
            input: 0,
            output: 0,
            row: vec![0.25, 0.5, 0.25],
            col: vec![1.0],
        };
        let blurred = separable(&planes[..1], w, h, &[pass], 1);
        assert_eq!(blurred[0][w + 5], (w + 5) as f32);
        assert_eq!(blurred[0][w], 0.75 * w as f32 + 0.25 * (w + 1) as f32);
    }

    #[test]
    fn the_changed_window_gives_the_same_difference_as_the_whole_image() {
        let reference = gradient(200, 120);
        let mut test = reference.clone();
        for y in 50..54 {
            for x in 90..97 {
                test.set_pixel(x, y, [255, 255, 0, 255]);
            }
        }
        let fast = flip(&reference, &test, DEFAULT_PPD, &[]).unwrap();
        let kernels = Kernels::new(DEFAULT_PPD);
        let whole = flip_window(&reference, &test, &kernels);
        let worst = fast
            .error
            .iter()
            .zip(&whole)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-5, "{worst}");
        assert!(changed_window(&reference, &reference, 4).is_none());
        let window = changed_window(&reference, &test, 4).unwrap();
        assert_eq!((window.x, window.y, window.w, window.h), (86, 46, 15, 12));
    }

    #[test]
    fn png_round_trips() {
        let image = gradient(9, 7);
        let back = Image::decode_png(&image.encode_png().unwrap()).unwrap();
        assert_eq!(back, image);
        assert_eq!(back.content_hash(), image.content_hash());
        assert!(Image::new(2, 2, vec![0; 3]).is_err());
    }
}
