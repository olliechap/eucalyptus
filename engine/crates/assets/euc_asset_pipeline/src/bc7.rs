//! The multi-mode BC7 encoder (APIPE-14).
//!
//! Every block is first encoded in mode 6 (one subset, 4-bit indices), the encoder `fast`
//! keeps alone. `balanced` and `thorough` then try the other modes and keep whichever block
//! decodes with the least squared error, mode 6 on ties: so a block is never worse than mode 6.
//!
//! - Opaque blocks (every alpha 255) try modes 1 and 3 (two subsets) and 0 and 2 (three), whose
//!   alpha decodes as 255, for blocks with two or three colours or an edge.
//! - Every block tries modes 4 and 5, which rotate one channel into the alpha slot and give it
//!   indices of its own: for channels that vary independently (packed masks, two-channel data,
//!   colour with an unrelated alpha).
//! - Blocks with alpha try mode 7 (two RGBA subsets).
//!
//! A subset is fitted along its principal axis (power iteration on its scatter matrix),
//! quantised with the p-bits its mode allows (each endpoint's closest in `balanced`, every
//! choice in `thorough`), each texel given its best index (a full search of 2-bit palettes; for
//! wider ones the texel's projection on the line and the entries either side of it), then
//! refitted by least squares while the error falls. Partitions are ranked by the squared
//! distance of each subset's texels from the best line through them, which a palette on a line
//! cannot beat; the best few are fitted, and one whose estimate already loses to the best block
//! found is not. Modes 4 and 5 rank their rotations the same way.
//!
//! `balanced` keeps mode 6 without searching where its block error is at most
//! [`GOOD_ENOUGH`], about 45 dB on the block, so smooth content costs what `fast` does.
//!
//! Determinism: integer error sums and moments, and f32 steps in a fixed order, each correctly
//! rounded (no fused multiply-add, no SIMD dispatch, no transcendental functions), ties broken
//! by the earlier candidate. The same texels give the same bytes on every machine and worker
//! count.

use euc_asset_format::bc::{
    bc7_anchor, bc7_decode_block, bc7_subset, bc7_unquantize, bc7_weights, Bc7Block, BC7_MODES,
};

use crate::texture::{bc7_encode_block, round_half_away};

/// How hard the BC7 encoder searches (`cook.bc7_quality`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bc7Quality {
    /// Mode 6 alone: the encoder before APIPE-14, byte for byte.
    Fast,
    /// Every mode where mode 6 misses by more than about 45 dB on the block: the best two
    /// partitions of each partitioned mode and the best rotation of modes 4 and 5, two
    /// refits, each endpoint's p-bit chosen by how close it quantises.
    #[default]
    Balanced,
    /// Every mode on every block not already exact: the best eight partitions and every
    /// rotation, three refits, every p-bit
    /// choice fitted, then
    /// each endpoint channel nudged a step either way while that lowers the error.
    Thorough,
}

impl Bc7Quality {
    pub fn as_str(self) -> &'static str {
        match self {
            Bc7Quality::Fast => "fast",
            Bc7Quality::Balanced => "balanced",
            Bc7Quality::Thorough => "thorough",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "fast" => Some(Bc7Quality::Fast),
            "balanced" => Some(Bc7Quality::Balanced),
            "thorough" => Some(Bc7Quality::Thorough),
            _ => None,
        }
    }

    fn search(self) -> Search {
        let (partitions, rotations, refits, every_pbit, good_enough) = match self {
            Bc7Quality::Fast => (0, 0, 0, false, u32::MAX),
            Bc7Quality::Balanced => (2, 1, 2, false, GOOD_ENOUGH),
            Bc7Quality::Thorough => (8, 4, 3, true, 0),
        };
        Search {
            good_enough,
            partitions,
            rotations,
            refits,
            every_pbit,
            nudge: every_pbit,
        }
    }
}

/// A block error (summed over 16 texels and 4 channels) at or under which `balanced` keeps
/// mode 6 without trying the others: 2 a channel on average, a block PSNR of about 45 dB,
/// past which the other modes' gains are not visible.
const GOOD_ENOUGH: u32 = 128;

/// How far a quality searches.
#[derive(Clone, Copy, Debug)]
struct Search {
    /// Keep mode 6 when its error is at most this.
    good_enough: u32,
    /// Partitions fitted per partitioned mode.
    partitions: usize,
    /// Rotations fitted in modes 4 and 5.
    rotations: usize,
    /// Least-squares refits per subset.
    refits: usize,
    /// Fit with every p-bit choice; otherwise each endpoint takes the p-bit that quantises it
    /// closest.
    every_pbit: bool,
    /// Nudge each stored endpoint channel a step either way after the refits.
    nudge: bool,
}

/// Encodes one 4x4 block (row-major RGBA8) as BC7 at `quality`. `Fast` is
/// [`bc7_encode_block`]'s mode 6.
pub fn bc7_encode_block_with(texels: &[[u8; 4]; 16], quality: Bc7Quality) -> [u8; 16] {
    let base = bc7_encode_block(texels);
    if quality == Bc7Quality::Fast {
        return base;
    }
    let mut best = Best {
        error: block_error(texels, &base),
        bytes: base,
    };
    let search = quality.search();
    if best.error <= search.good_enough {
        return best.bytes;
    }
    let opaque = texels.iter().all(|t| t[3] == 255);

    // Modes 5 and 4, for each index selector of mode 4. A rotation's colour line bounds both
    // modes' error from below; the search tries the rotations with the lowest bounds, best
    // first, while the bound is below the best block's error.
    let rotate = |rotation: u8| {
        let mut rotated = *texels;
        if rotation > 0 {
            for t in &mut rotated {
                t.swap(3, usize::from(rotation - 1));
            }
        }
        rotated
    };
    let mut rotations: [(f32, u8); 4] = std::array::from_fn(|r| {
        let mut colour_line = Moments::default();
        for t in &rotate(r as u8) {
            colour_line.add(&Moments::of(t, 0, 3));
        }
        (colour_line.line_residual(), r as u8)
    });
    rotations.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for &(bound, rotation) in &rotations[..search.rotations] {
        if bound >= best.error as f32 {
            break;
        }
        let rotated = rotate(rotation);
        let all = 0xffff;
        // Mode 5: 7-bit colour and 8-bit alpha, 2-bit indices for each.
        // A fit's error only adds to the block's, so a colour fit already no better than the
        // best block ends the candidate.
        let colour = fit(&rotated, all, &part(0..3, 7, 0, PBits::None, 2), search);
        if colour.error < best.error {
            let scalar = fit(&rotated, all, &part(3..4, 0, 8, PBits::None, 2), search);
            let error = colour.error + scalar.error;
            best.offer(texels, single(5, rotation, 0, &colour, &scalar), error);
        }
        // Mode 4: 5-bit colour and 6-bit alpha; the selector says which takes 3-bit indices.
        for selector in 0..2u8 {
            let (ci, ai) = if selector == 0 { (2, 3) } else { (3, 2) };
            let colour = fit(&rotated, all, &part(0..3, 5, 0, PBits::None, ci), search);
            if colour.error >= best.error {
                continue;
            }
            let scalar = fit(&rotated, all, &part(3..4, 0, 6, PBits::None, ai), search);
            let error = colour.error + scalar.error;
            best.offer(
                texels,
                single(4, rotation, selector, &colour, &scalar),
                error,
            );
        }
    }

    if opaque {
        let ranked2 = Ranking::new(texels, 2, 0..3).best(search.partitions, 64);
        // Mode 1: 6-bit colour with a shared p-bit, 3-bit indices. Mode 3: 7-bit colour with
        // a p-bit an endpoint, 2-bit indices.
        for (mode, p) in [
            (1u8, part(0..3, 6, 0, PBits::Shared, 3)),
            (3, part(0..3, 7, 0, PBits::Endpoint, 2)),
        ] {
            partitioned(texels, &mut best, mode, &ranked2, search, &p);
        }
        let ranking3 = Ranking::new(texels, 3, 0..3);
        // Mode 0: 16 partitions, 4-bit colour with a p-bit an endpoint, 3-bit indices.
        let first16 = ranking3.best(search.partitions, 16);
        let p0 = part(0..3, 4, 0, PBits::Endpoint, 3);
        partitioned(texels, &mut best, 0, &first16, search, &p0);
        // Mode 2: 5-bit colour, 2-bit indices.
        let p2 = part(0..3, 5, 0, PBits::None, 2);
        let ranked3 = ranking3.best(search.partitions, 64);
        partitioned(texels, &mut best, 2, &ranked3, search, &p2);
    } else {
        // Mode 7: two RGBA subsets, 5-bit channels with a p-bit an endpoint, 2-bit indices.
        let ranked = Ranking::new(texels, 2, 0..4).best(search.partitions, 64);
        let p = part(0..4, 5, 5, PBits::Endpoint, 2);
        partitioned(texels, &mut best, 7, &ranked, search, &p);
    }
    best.bytes
}

/// The squared error of a block's decode against `texels`, over all four channels.
pub(crate) fn block_error(texels: &[[u8; 4]; 16], bytes: &[u8; 16]) -> u32 {
    let decoded = bc7_decode_block(bytes).expect("BC7 decode does not fail");
    texels
        .iter()
        .zip(&decoded)
        .map(|(p, q)| texel_error(p, q, 0..4))
        .sum()
}

fn texel_error(p: &[u8; 4], q: &[u8; 4], chans: std::ops::Range<usize>) -> u32 {
    chans
        .map(|c| {
            let d = i32::from(p[c]) - i32::from(q[c]);
            (d * d) as u32
        })
        .sum()
}

/// The best block so far: replaced only by one with strictly less error.
struct Best {
    error: u32,
    bytes: [u8; 16],
}

impl Best {
    /// Offers `block`, whose decode has squared error `error` against `texels`: the sum of
    /// its fits' errors, which evaluate each texel against the palette the decoder builds
    /// (a channel outside a fit decodes as its texel does: alpha 255 in modes 0 to 3, and the
    /// other fit's channels in modes 4 and 5; orienting the anchors decodes the same texels).
    /// So the block is packed only when it wins. Debug builds check the sum against a decode.
    fn offer(&mut self, texels: &[[u8; 4]; 16], mut block: Bc7Block, error: u32) {
        if cfg!(debug_assertions) {
            let mut check = block;
            orient(&mut check);
            assert_eq!(
                error,
                block_error(texels, &check.pack()),
                "mode {} fit error against its decode",
                block.mode
            );
        }
        if error < self.error {
            orient(&mut block);
            self.error = error;
            self.bytes = block.pack();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PBits {
    None,
    /// One a subset (mode 1).
    Shared,
    /// One an endpoint.
    Endpoint,
}

/// What one fit is asked for: channels `lo..hi`, their stored bits, p-bits and index bits.
#[derive(Clone, Copy, Debug)]
struct Part {
    lo: usize,
    hi: usize,
    color_bits: u8,
    alpha_bits: u8,
    pbits: PBits,
    index_bits: u8,
}

fn part(
    chans: std::ops::Range<usize>,
    color_bits: u8,
    alpha_bits: u8,
    pbits: PBits,
    index_bits: u8,
) -> Part {
    Part {
        lo: chans.start,
        hi: chans.end,
        color_bits,
        alpha_bits,
        pbits,
        index_bits,
    }
}

impl Part {
    fn bits(&self, c: usize) -> u8 {
        if c < 3 {
            self.color_bits
        } else {
            self.alpha_bits
        }
    }

    /// The 8-bit value stored bits `q` with p-bit `p` decode to.
    fn expand(&self, c: usize, q: u8, p: u8) -> u8 {
        match self.pbits {
            PBits::None => bc7_unquantize(q, self.bits(c)),
            _ => bc7_unquantize(q << 1 | p, self.bits(c) + 1),
        }
    }

    /// The stored bits whose decode is nearest `v`, the lower on ties.
    fn quantize(&self, c: usize, v: f32, p: u8) -> u8 {
        let bits = self.bits(c);
        let max = (1i32 << bits) - 1;
        let estimate = match self.pbits {
            PBits::None => round_half_away(v * max as f32 / 255.0),
            _ => round_half_away((v * (2 * max + 1) as f32 / 255.0 - f32::from(p)) / 2.0),
        };
        let estimate = estimate.clamp(0.0, max as f32) as i32;
        let mut best = (u32::MAX, 0u8);
        for q in (estimate - 1).max(0)..=(estimate + 1).min(max) {
            let d = (f32::from(self.expand(c, q as u8, p)) - v).abs();
            // An exact compare of correctly rounded values: the same on every machine.
            let d = d.to_bits();
            if d < best.0 {
                best = (d, q as u8);
            }
        }
        best.1
    }

    fn pbit_choices(&self) -> &'static [[u8; 2]] {
        match self.pbits {
            PBits::None => &[[0, 0]],
            PBits::Shared => &[[0, 0], [1, 1]],
            PBits::Endpoint => &[[0, 0], [0, 1], [1, 0], [1, 1]],
        }
    }
}

/// One subset's fit: the stored endpoint bits (channels outside the part are 0), p-bits, the
/// indices of its texels (others 0) and its squared error over the part's channels.
#[derive(Clone, Copy, Debug)]
struct Fit {
    error: u32,
    ends: [[u8; 4]; 2],
    pbits: [u8; 2],
    indices: [u8; 16],
}

/// A subset's texels: their positions in the block and their values.
#[derive(Clone, Copy)]
struct Points {
    at: [u8; 16],
    v: [[f32; 4]; 16],
    /// The texels with channels outside the part zeroed, for four-channel error loops.
    masked: [[i32; 4]; 16],
    n: usize,
}

impl Points {
    fn of(texels: &[[u8; 4]; 16], members: u16, lo: usize, hi: usize) -> Self {
        let mut out = Points {
            at: [0; 16],
            v: [[0.0; 4]; 16],
            masked: [[0; 4]; 16],
            n: 0,
        };
        for (i, t) in texels.iter().enumerate() {
            if members >> i & 1 == 1 {
                out.at[out.n] = i as u8;
                out.v[out.n] = t.map(f32::from);
                for (m, v) in out.masked[out.n][lo..hi].iter_mut().zip(&t[lo..hi]) {
                    *m = i32::from(*v);
                }
                out.n += 1;
            }
        }
        out
    }

    fn iter(&self) -> impl Iterator<Item = (usize, &[f32; 4])> + '_ {
        self.at[..self.n]
            .iter()
            .zip(&self.v[..self.n])
            .map(|(i, v)| (usize::from(*i), v))
    }
}

/// Integer moments of a set of texels whose channels outside the part are zeroed: their
/// count, sums and sums of products, all exact. Packed in sixteen lanes (the count, four
/// sums, the ten distinct products, a spare) so adding two is a few vector adds.
#[derive(Clone, Copy, Default)]
struct Moments {
    m: [i32; 16],
}

/// The lane of each product `sq(i, j)` in [`Moments::m`].
const SQ: [[usize; 4]; 4] = [
    [5, 6, 7, 8],
    [6, 9, 10, 11],
    [7, 10, 12, 13],
    [8, 11, 13, 14],
];

impl Moments {
    /// One texel, channels outside `lo..hi` zeroed.
    fn of(t: &[u8; 4], lo: usize, hi: usize) -> Self {
        let mut v = [0i32; 4];
        for c in lo..hi {
            v[c] = i32::from(t[c]);
        }
        let mut out = Moments::default();
        out.m[0] = 1;
        out.m[1..5].copy_from_slice(&v);
        for i in 0..4 {
            for j in i..4 {
                out.m[SQ[i][j]] = v[i] * v[j];
            }
        }
        out
    }

    fn n(&self) -> i32 {
        self.m[0]
    }

    fn sum(&self, c: usize) -> i32 {
        self.m[1 + c]
    }

    fn sq(&self, i: usize, j: usize) -> i32 {
        self.m[SQ[i][j]]
    }

    fn add(&mut self, o: &Moments) {
        for (a, b) in self.m.iter_mut().zip(&o.m) {
            *a += b;
        }
    }

    fn sub(&mut self, o: &Moments) {
        for (a, b) in self.m.iter_mut().zip(&o.m) {
            *a -= b;
        }
    }

    /// The scatter matrix times the count, `n * sq - sum * sum`, exact before the
    /// conversion to f32 (zero outside the part's channels).
    fn scaled_scatter(&self) -> [[f32; 4]; 4] {
        std::array::from_fn(|i| {
            std::array::from_fn(|j| (self.n() * self.sq(i, j) - self.sum(i) * self.sum(j)) as f32)
        })
    }

    /// The scatter over channels `0..C`, `n * sq - sum * sum`, exact in integers, and its
    /// trace.
    fn scatter<const C: usize>(&self) -> ([[i64; C]; C], i64) {
        let s: [[i64; C]; C] = std::array::from_fn(|i| {
            std::array::from_fn(|j| i64::from(self.n() * self.sq(i, j) - self.sum(i) * self.sum(j)))
        });
        let trace = (0..C).map(|i| s[i][i]).sum();
        (s, trace)
    }

    /// Floors under [`line_residual`](Self::line_residual) over channels `0..C`, without
    /// power iteration: the trace of the scatter `S` less a ceiling on its largest
    /// eigenvalue, over the count. `S` is symmetric and positive semi-definite, so its largest
    /// eigenvalue is at most its Frobenius norm `|S|` (the coarse floor) and at most
    /// `sqrt(|S²|)` (the fine one, never below the coarse). `S` and `|S|²` are exact in
    /// integers and the rest is in f64; each ceiling is raised by 2e-5 of itself, several
    /// times what rounding moves `line_residual`'s f32 steps (its power iteration's
    /// eigenvalue and its trace), so the floors are below the residual as computed, not only
    /// as it is exactly.
    fn line_floor<const C: usize>(&self, fine: bool) -> f32 {
        if self.n() < 2 {
            return 0.0;
        }
        let (s, trace) = self.scatter::<C>();
        let largest = if fine {
            let s = s.map(|row| row.map(|v| v as f64));
            let mut square = 0.0f64;
            for i in 0..C {
                for j in 0..C {
                    let mut v = 0.0f64;
                    for (a, row) in s[i].iter().zip(&s) {
                        v += a * row[j];
                    }
                    square += v * v;
                }
            }
            square.sqrt().sqrt()
        } else {
            let square: i64 = s.iter().flatten().map(|v| v * v).sum();
            (square as f64).sqrt()
        };
        (((trace as f64 - largest * 1.000_02) / f64::from(self.n())).max(0.0)) as f32
    }

    /// The texels' squared distance from their best line: the scatter's trace less its
    /// largest eigenvalue, as far as six steps of power iteration find it.
    fn line_residual(&self) -> f32 {
        if self.n() < 2 {
            return 0.0;
        }
        let m = self.scaled_scatter();
        let (_, largest) = dominant(&m);
        let trace = m[0][0] + m[1][1] + m[2][2] + m[3][3];
        ((trace - largest) / self.n() as f32).max(0.0)
    }
}

/// The dominant eigenvector (unit length) and eigenvalue of a symmetric 4x4 matrix: six steps
/// of power iteration from the row of the largest diagonal entry, then a Rayleigh quotient.
/// The first axis whose diagonal entry is largest, and 0, when the matrix is zero.
fn dominant(m: &[[f32; 4]; 4]) -> ([f32; 4], f32) {
    let mut widest = 0;
    for c in 1..4 {
        if m[c][c] > m[widest][widest] {
            widest = c;
        }
    }
    let mut axis = [0.0f32; 4];
    axis[widest] = 1.0;
    if m[widest][widest] <= 0.0 {
        return (axis, 0.0);
    }
    let times = |v: &[f32; 4]| -> [f32; 4] {
        std::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2] + m[i][3] * v[3])
    };
    let mut v = m[widest];
    for _ in 0..6 {
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2] + v[3] * v[3]).sqrt();
        if len < 1e-12 {
            break;
        }
        axis = v.map(|x| x / len);
        v = times(&axis);
    }
    let mv = times(&axis);
    let lambda = axis[0] * mv[0] + axis[1] * mv[1] + axis[2] * mv[2] + axis[3] * mv[3];
    (axis, lambda)
}

/// Fits the texels in `members` (bit `i` for texel `i`).
fn fit(texels: &[[u8; 4]; 16], members: u16, p: &Part, search: Search) -> Fit {
    let (lo, hi) = (p.lo, p.hi);
    let pts = Points::of(texels, members, lo, hi);
    let mut moments = Moments::default();
    for (i, t) in texels.iter().enumerate() {
        if members >> i & 1 == 1 {
            moments.add(&Moments::of(t, lo, hi));
        }
    }
    let n = moments.n().max(1) as f32;
    let mean: [f32; 4] = std::array::from_fn(|c| moments.sum(c) as f32 / n);
    let (axis, _) = dominant(&moments.scaled_scatter());
    let (mut tmin, mut tmax) = (f32::MAX, f32::MIN);
    for (_, v) in pts.iter() {
        let mut t = 0.0f32;
        for c in lo..hi {
            t += (v[c] - mean[c]) * axis[c];
        }
        tmin = tmin.min(t);
        tmax = tmax.max(t);
    }
    let end =
        |t: f32| -> [f32; 4] { std::array::from_fn(|c| (mean[c] + axis[c] * t).clamp(0.0, 255.0)) };
    let mut best = quantize_fit(&pts, p, end(tmin), end(tmax), search);
    for _ in 0..search.refits {
        if best.error == 0 {
            break;
        }
        let Some((e0, e1)) = least_squares(&pts, p, &best.indices) else {
            break;
        };
        let next = quantize_fit(&pts, p, e0, e1, search);
        if next.error < best.error {
            best = next;
        } else {
            break;
        }
    }
    if search.nudge {
        // Each stored channel a step down or up, in a fixed order, kept when it helps.
        for e in 0..2 {
            for c in lo..hi {
                for up in [false, true] {
                    if best.error == 0 {
                        return best;
                    }
                    let v = best.ends[e][c];
                    let max = ((1u32 << p.bits(c)) - 1) as u8;
                    let Some(v) = (if up {
                        v.checked_add(1).filter(|v| *v <= max)
                    } else {
                        v.checked_sub(1)
                    }) else {
                        continue;
                    };
                    let mut ends = best.ends;
                    ends[e][c] = v;
                    let next = evaluate(&pts, p, ends, best.pbits);
                    if next.error < best.error {
                        best = next;
                    }
                }
            }
        }
    }
    best
}

/// Quantises float endpoints with each p-bit choice (or, unless the search fits every one,
/// with each endpoint's closest) and gives every texel its best index.
fn quantize_fit(pts: &Points, p: &Part, e0: [f32; 4], e1: [f32; 4], search: Search) -> Fit {
    let quantize = |pbits: [u8; 2]| {
        let mut ends = [[0u8; 4]; 2];
        for c in p.lo..p.hi {
            ends[0][c] = p.quantize(c, e0[c], pbits[0]);
            ends[1][c] = p.quantize(c, e1[c], pbits[1]);
        }
        ends
    };
    if !search.every_pbit && p.pbits != PBits::None {
        // Each endpoint quantised with each p-bit, and its squared distance from that.
        let mut q = [[[0u8; 4]; 2]; 2];
        let mut miss = [[0.0f32; 2]; 2];
        for (e, end) in [e0, e1].iter().enumerate() {
            for pbit in 0..2u8 {
                let (q, miss) = (
                    &mut q[e][usize::from(pbit)],
                    &mut miss[e][usize::from(pbit)],
                );
                for c in p.lo..p.hi {
                    q[c] = p.quantize(c, end[c], pbit);
                    let d = f32::from(p.expand(c, q[c], pbit)) - end[c];
                    *miss += d * d;
                }
            }
        }
        let pbits = if p.pbits == PBits::Shared {
            let shared = miss[0][1] + miss[1][1] < miss[0][0] + miss[1][0];
            [u8::from(shared); 2]
        } else {
            [0, 1].map(|e| u8::from(miss[e][1] < miss[e][0]))
        };
        let ends = [0, 1].map(|e| q[e][usize::from(pbits[e])]);
        return evaluate(pts, p, ends, pbits);
    }
    let mut best: Option<Fit> = None;
    for &pbits in p.pbit_choices() {
        let fit = evaluate(pts, p, quantize(pbits), pbits);
        if best.is_none_or(|b| fit.error < b.error) {
            best = Some(fit);
        }
    }
    best.expect("every part has a p-bit choice")
}

/// For each weight 0 to 64, the index of the nearest weight in a table, the lower on ties.
const fn nearest(weights: &[u32]) -> [u8; 65] {
    let mut out = [0u8; 65];
    let mut w = 0;
    while w <= 64 {
        let mut best = 0;
        let mut k = 1;
        while k < weights.len() {
            if weights[k].abs_diff(w) < weights[best].abs_diff(w) {
                best = k;
            }
            k += 1;
        }
        out[w as usize] = best as u8;
        w += 1;
    }
    out
}

const NEAREST3: [u8; 65] = nearest(&euc_asset_format::bc::BC7_WEIGHTS3);
const NEAREST4: [u8; 65] = nearest(&euc_asset_format::bc::BC7_WEIGHTS4);

/// Gives every texel of `pts` its best index between stored endpoints `ends` with `pbits`.
/// Two-bit indices are searched in full; wider ones from the texel's projection on the
/// endpoints' line, in integers, and the entries either side of it.
fn evaluate(pts: &Points, p: &Part, ends: [[u8; 4]; 2], pbits: [u8; 2]) -> Fit {
    let (lo, hi) = (p.lo, p.hi);
    let weights = bc7_weights(p.index_bits);
    let count = weights.len();
    let mut a = [0i32; 4];
    let mut b = [0i32; 4];
    for c in lo..hi {
        a[c] = i32::from(p.expand(c, ends[0][c], pbits[0]));
        b[c] = i32::from(p.expand(c, ends[1][c], pbits[1]));
    }
    // The palette the decoder builds, each entry in 0..=255 (channels outside the part 0).
    let mut pal = [[0i32; 4]; 16];
    for (k, w) in weights.iter().enumerate() {
        let w = *w as i32;
        for c in lo..hi {
            pal[k][c] = ((64 - w) * a[c] + w * b[c] + 32) >> 6;
        }
    }
    let nearest = match p.index_bits {
        3 => &NEAREST3,
        _ => &NEAREST4,
    };
    let mut d = [0i32; 4];
    let mut len2 = 0i32;
    for c in lo..hi {
        d[c] = b[c] - a[c];
        len2 += d[c] * d[c];
    }
    let mut error = 0u32;
    let mut indices = [0u8; 16];
    for j in 0..pts.n {
        let t = &pts.masked[j];
        let range = if count <= 4 || len2 == 0 {
            0..count
        } else {
            // At most 4 * 255 * 255 in magnitude, so 128 times it fits an i32.
            let mut dot = 0i32;
            for c in 0..4 {
                dot += (t[c] - a[c]) * d[c];
            }
            // The nearest weight to 64 * dot / len2, rounded half up, in 0..=64.
            let w = (128 * dot + len2).div_euclid(2 * len2).clamp(0, 64) as usize;
            let k = usize::from(nearest[w]);
            k.saturating_sub(1)..(k + 2).min(count)
        };
        let mut pick = (u32::MAX, 0u8);
        for k in range {
            let q = &pal[k];
            let mut e = 0i32;
            for c in 0..4 {
                let dc = t[c] - q[c];
                e += dc * dc;
            }
            if (e as u32) < pick.0 {
                pick = (e as u32, k as u8);
            }
        }
        indices[usize::from(pts.at[j])] = pick.1;
        error += pick.0;
    }
    Fit {
        error,
        ends,
        pbits,
        indices,
    }
}

/// The endpoints that minimise the squared error for the chosen indices, per channel.
fn least_squares(pts: &Points, p: &Part, indices: &[u8; 16]) -> Option<([f32; 4], [f32; 4])> {
    let weights = bc7_weights(p.index_bits);
    let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
    let mut ax = [0.0f32; 4];
    let mut bx = [0.0f32; 4];
    for (i, v) in pts.iter() {
        let w = weights[usize::from(indices[i])] as f32 / 64.0;
        let u = 1.0 - w;
        aa += u * u;
        ab += u * w;
        bb += w * w;
        for c in p.lo..p.hi {
            ax[c] += u * v[c];
            bx[c] += w * v[c];
        }
    }
    let det = aa * bb - ab * ab;
    if det.abs() < 1e-6 {
        return None;
    }
    let e0 = std::array::from_fn(|c| ((bb * ax[c] - ab * bx[c]) / det).clamp(0.0, 255.0));
    let e1 = std::array::from_fn(|c| ((aa * bx[c] - ab * ax[c]) / det).clamp(0.0, 255.0));
    Some((e0, e1))
}

/// Every partition of a mode ordered by a cheap floor under its estimate, for
/// [`Ranking::best`].
///
/// A partition's estimate is the squared distance of each subset's texels from the best line
/// through them over the ranking's channels, summed over the subsets: a bound no palette on a
/// line beats ([`Moments::line_residual`]). Finding each subset's line takes power iteration,
/// which most of the 64 partitions never need: [`Moments::line_floor`] is below the estimate
/// without it, so partitions are visited in the order of their coarse floors, the visit stops
/// once a coarse floor passes the last estimate kept, and a partition whose fine floor does is
/// passed over.
struct Ranking {
    subsets: u8,
    /// Ranked over channels `0..channels`: 3 or 4.
    channels: usize,
    single: [Moments; 16],
    all: Moments,
    /// `floor.to_bits() << 8 | partition` of every partition's coarse floor, ascending:
    /// floors are never negative, -0 or NaN, so their bits order them as numbers, ties the
    /// lower partition.
    order: [u64; 64],
}

/// `MASKS[subsets - 2][subset][partition]`: bit `i` set when texel `i` is in the subset.
const MASKS: [[[u16; 64]; 3]; 2] = [subset_masks(2), subset_masks(3)];

const fn subset_masks(subsets: u8) -> [[u16; 64]; 3] {
    use euc_asset_format::bc::{BC7_PARTITIONS2, BC7_PARTITIONS3};
    let mut out = [[0u16; 64]; 3];
    let mut p = 0;
    while p < 64 {
        let mut i = 0;
        while i < 16 {
            let s = if subsets == 2 {
                ((BC7_PARTITIONS2[p] >> i) & 1) as usize
            } else {
                ((BC7_PARTITIONS3[p] >> (2 * i)) & 3) as usize
            };
            out[s][p] |= 1 << i;
            i += 1;
        }
        p += 1;
    }
    out
}

impl Ranking {
    /// The floors of every partition of a `subsets`-subset mode over `chans`.
    fn new(texels: &[[u8; 4]; 16], subsets: u8, chans: std::ops::Range<usize>) -> Self {
        let (lo, hi) = (chans.start, chans.end);
        let single: [Moments; 16] = std::array::from_fn(|i| Moments::of(&texels[i], lo, hi));
        let mut all = Moments::default();
        for m in &single {
            all.add(m);
        }
        let mut ranking = Ranking {
            subsets,
            channels: hi,
            single,
            all,
            order: [0; 64],
        };
        assert!(lo == 0 && (3..=4).contains(&hi), "ranked over RGB or RGBA");
        for partition in 0..64u8 {
            let floor = ranking.floor(partition, false);
            ranking.order[usize::from(partition)] =
                u64::from(floor.to_bits()) << 8 | u64::from(partition);
        }
        ranking.order.sort_unstable();
        ranking
    }

    /// The coarse or fine floor under `partition`'s estimate: its subsets' floors summed in
    /// the order the estimate sums their residuals, so a floor under each residual gives one
    /// under the estimate.
    fn floor(&self, partition: u8, fine: bool) -> f32 {
        let floor = if self.channels == 4 {
            Moments::line_floor::<4>
        } else {
            Moments::line_floor::<3>
        };
        self.moments(partition)[..usize::from(self.subsets)]
            .iter()
            .map(|m| floor(m, fine))
            .sum()
    }

    /// The moments of each subset of `partition`: subsets 1 and 2 summed texel by texel,
    /// subset 0 as what is left (exact integers, so the order does not matter).
    fn moments(&self, partition: u8) -> [Moments; 3] {
        let masks = &MASKS[usize::from(self.subsets - 2)];
        let mut m = [self.all, Moments::default(), Moments::default()];
        for s in 1..usize::from(self.subsets) {
            let mut bits = masks[s][usize::from(partition)];
            while bits != 0 {
                m[s].add(&self.single[bits.trailing_zeros() as usize]);
                bits &= bits - 1;
            }
            let subset = m[s];
            m[0].sub(&subset);
        }
        m
    }

    /// The `keep` partitions below `count` with the lowest estimates, `(estimate, partition)`
    /// lowest first, ties the lower partition: the first `keep` of every partition below
    /// `count` ranked by its estimate, without estimating most of them.
    fn best(&self, keep: usize, count: u8) -> Vec<(f32, u8)> {
        let mut top: Vec<(f32, u8)> = Vec::with_capacity(keep + 1);
        if keep == 0 {
            return top;
        }
        for key in self.order {
            let (floor, partition) = (f32::from_bits((key >> 8) as u32), key as u8);
            if partition >= count {
                continue;
            }
            // Every later partition's estimate is at least its floor, so it ranks after the
            // last one kept once its floor does. Estimates are never negative, -0 or NaN
            // either, so `total_cmp` orders them as numbers.
            let after = |floor: f32, last: (f32, u8)| {
                floor
                    .total_cmp(&last.0)
                    .then(partition.cmp(&last.1))
                    .is_gt()
            };
            if top.len() == keep {
                let last = top[keep - 1];
                if after(floor, last) {
                    break;
                }
                // Visits stay in coarse order; a partition whose fine floor already ranks
                // after the last one kept is passed over.
                if after(self.floor(partition, true), last) {
                    continue;
                }
            }
            let estimate: f32 = self.moments(partition)[..usize::from(self.subsets)]
                .iter()
                .map(Moments::line_residual)
                .sum();
            let entry = (estimate, partition);
            let at =
                top.partition_point(|t| t.0.total_cmp(&entry.0).then(t.1.cmp(&entry.1)).is_lt());
            if at < keep {
                top.insert(at, entry);
                top.truncate(keep);
            }
        }
        top
    }
}

/// Partitions of a `subsets`-subset mode, best first, by their estimates: every one estimated,
/// as before [`Ranking`]; the test that [`Ranking::best`] gives its first entries.
#[cfg(test)]
fn rank(
    texels: &[[u8; 4]; 16],
    subsets: u8,
    chans: std::ops::Range<usize>,
    count: u8,
) -> Vec<(f32, u8)> {
    let (lo, hi) = (chans.start, chans.end);
    let single: [Moments; 16] = std::array::from_fn(|i| Moments::of(&texels[i], lo, hi));
    let mut all = Moments::default();
    for m in &single {
        all.add(m);
    }
    let mut out: Vec<(f32, u8)> = (0..count)
        .map(|partition| {
            let mut moments = [all, Moments::default(), Moments::default()];
            for (i, m) in single.iter().enumerate() {
                let s = bc7_subset(subsets, partition, i);
                if s > 0 {
                    moments[s].add(m);
                }
            }
            let (first, rest) = moments.split_at_mut(1);
            for m in &rest[..usize::from(subsets) - 1] {
                first[0].sub(m);
            }
            let total: f32 = moments[..usize::from(subsets)]
                .iter()
                .map(Moments::line_residual)
                .sum();
            (total, partition)
        })
        .collect();
    out.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    out
}

/// Fits the best `partitions` of `ranked` in `mode` and offers each block. A block whose
/// subsets fitted so far already lose to the best block is not fitted further: the rest only
/// add error.
fn partitioned(
    texels: &[[u8; 4]; 16],
    best: &mut Best,
    mode: u8,
    ranked: &[(f32, u8)],
    search: Search,
    p: &Part,
) {
    let subsets = BC7_MODES[usize::from(mode)].subsets;
    let masks = &MASKS[usize::from(subsets - 2)];
    'partitions: for &(estimate, partition) in ranked.iter().take(search.partitions) {
        if estimate >= best.error as f32 {
            break;
        }
        let mut block = Bc7Block {
            mode,
            partition,
            ..Bc7Block::default()
        };
        let mut error = 0;
        for (s, subset) in masks.iter().enumerate().take(usize::from(subsets)) {
            let members = subset[usize::from(partition)];
            let f = fit(texels, members, p, search);
            error += f.error;
            if error >= best.error {
                continue 'partitions;
            }
            block.endpoints[s] = f.ends;
            block.pbits[s] = f.pbits;
            for i in 0..16 {
                if members >> i & 1 == 1 {
                    block.indices[i] = f.indices[i];
                }
            }
        }
        best.offer(texels, block, error);
    }
}

/// A mode 4 or 5 block from a colour fit (channels 0 to 2) and a scalar fit (channel 3), in
/// rotated space.
fn single(mode: u8, rotation: u8, selector: u8, colour: &Fit, scalar: &Fit) -> Bc7Block {
    let mut block = Bc7Block {
        mode,
        rotation,
        selector,
        ..Bc7Block::default()
    };
    for e in 0..2 {
        block.endpoints[0][e] = [
            colour.ends[e][0],
            colour.ends[e][1],
            colour.ends[e][2],
            scalar.ends[e][3],
        ];
    }
    if selector == 0 {
        block.indices = colour.indices;
        block.indices2 = scalar.indices;
    } else {
        block.indices = scalar.indices;
        block.indices2 = colour.indices;
    }
    block
}

/// Gives every subset's anchor texel an index with its top bit clear, which the format does
/// not store: where it is set, the subset's endpoints (the channels that index set reads) swap
/// and its indices mirror, which decodes to the same texels.
fn orient(block: &mut Bc7Block) {
    let m = *block.layout();
    let primary = if m.index2_bits == 0 {
        0..4
    } else if block.selector == 0 {
        0..3
    } else {
        3..4
    };
    let top = (1u8 << m.index_bits) - 1;
    for s in 0..usize::from(m.subsets) {
        let anchor = bc7_anchor(m.subsets, block.partition, s);
        if block.indices[anchor] > top >> 1 {
            for c in primary.clone() {
                let [a, b] = block.endpoints[s].map(|e| e[c]);
                block.endpoints[s][0][c] = b;
                block.endpoints[s][1][c] = a;
            }
            block.pbits[s].swap(0, 1);
            for i in 0..16 {
                if bc7_subset(m.subsets, block.partition, i) == s {
                    block.indices[i] = top - block.indices[i];
                }
            }
        }
    }
    if m.index2_bits > 0 {
        let top = (1u8 << m.index2_bits) - 1;
        if block.indices2[0] > top >> 1 {
            let secondary = if block.selector == 0 { 3..4 } else { 0..3 };
            for c in secondary {
                let [a, b] = block.endpoints[0].map(|e| e[c]);
                block.endpoints[0][0][c] = b;
                block.endpoints[0][1][c] = a;
            }
            for i in &mut block.indices2 {
                *i = top - *i;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A xorshift stream: the same numbers on every machine.
    fn rng(mut seed: u64) -> impl FnMut() -> u64 {
        move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        }
    }

    const SIDE: usize = 64;

    /// A triangle wave over 0..=255 with period `period`, from integers only.
    fn tri(v: usize, period: usize) -> u8 {
        let p = v % period;
        let half = period / 2;
        let up = if p < half { p } else { period - p };
        (up * 255 / half) as u8
    }

    /// The generated test images, each 64 x 64 RGBA8, from integer arithmetic (and one
    /// correctly rounded square root), so the same on every machine.
    fn images() -> Vec<(&'static str, Vec<[u8; 4]>)> {
        let mut next = rng(0xbc7_1a6e);
        let mut noise = move |n: u64| (next() % (2 * n + 1)) as i32 - n as i32;
        let at = |f: &mut dyn FnMut(usize, usize) -> [u8; 4]| -> Vec<[u8; 4]> {
            (0..SIDE * SIDE).map(|i| f(i % SIDE, i / SIDE)).collect()
        };
        let clamp = |v: i32| v.clamp(0, 255) as u8;
        let mut out = Vec::new();
        // Smooth colour gradients with a little noise: one colour line a block.
        out.push((
            "gradient",
            at(&mut |x, y| {
                let t = (x * 3 + y * 2) as i32;
                let n = noise(2);
                [
                    clamp(30 + t + n),
                    clamp(60 + t * 3 / 4 + n),
                    clamp(200 - t / 2 + n),
                    255,
                ]
            }),
        ));
        // Three opaque channels varying independently, as packed masks (occlusion, roughness,
        // metalness) do: the worst case for one line a block.
        out.push((
            "independent",
            at(&mut |x, y| {
                [
                    tri(x * 9, 64),
                    tri(y * 7 + x, 96),
                    tri(x * 5 + y * 11, 80),
                    255,
                ]
            }),
        ));
        // Hard-edged shapes in two and three colours over a shaded background.
        out.push((
            "shapes",
            at(&mut |x, y| {
                let (dx, dy) = (x as i32 - 24, y as i32 - 28);
                let shade = (x + y) as i32 / 4;
                if dx * dx + dy * dy < 15 * 15 {
                    [clamp(220 - shade), clamp(40 + shade), 50, 255]
                } else if (x / 5 + y / 7) % 3 == 0 && x > 36 {
                    [30, clamp(90 + shade), 210, 255]
                } else if (x * 3 + y * 5) % 23 < 6 {
                    [250, 230, clamp(20 + shade), 255]
                } else {
                    [clamp(70 + shade), clamp(70 + shade), clamp(60 + shade), 255]
                }
            }),
        ));
        // Colour with an alpha that has nothing to do with it: a hard cutout and a soft ramp.
        out.push((
            "cutout",
            at(&mut |x, y| {
                let (dx, dy) = (x as i32 - 32, y as i32 - 32);
                let alpha = if dx * dx + dy * dy < 20 * 20 {
                    255
                } else if x < 12 {
                    (x * 21) as u8
                } else {
                    0
                };
                [
                    clamp(40 + (x * 3) as i32),
                    clamp(200 - (y * 2) as i32),
                    tri(x + y, 50),
                    alpha,
                ]
            }),
        ));
        // Four channels of linear data varying independently.
        out.push((
            "mask",
            at(&mut |x, y| {
                let metal = if (x / 8 + y / 8) % 2 == 0 { 255 } else { 0 };
                [
                    tri(x * 3 + y, 70),
                    tri(y * 13, 128),
                    metal,
                    tri(x * 7 + y * 5, 90),
                ]
            }),
        ));
        // A normal map of round bumps, X, Y and Z in RGB.
        out.push((
            "normals",
            at(&mut |x, y| {
                let (fx, fy) = ((x % 16) as f32 - 7.5, (y % 16) as f32 - 7.5);
                let (nx, ny) = (fx * 0.1, fy * 0.1);
                let nz = (1.0 - (nx * nx + ny * ny).min(1.0)).sqrt();
                let enc = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
                [enc(nx), enc(ny), enc(nz), 255]
            }),
        ));
        out
    }

    /// The 4x4 blocks of a square image.
    fn blocks(image: &[[u8; 4]]) -> Vec<[[u8; 4]; 16]> {
        let side = (1..=SIDE).find(|s| s * s == image.len()).expect("square");
        let mut out = Vec::new();
        for by in 0..side / 4 {
            for bx in 0..side / 4 {
                out.push(std::array::from_fn(|i| {
                    image[(by * 4 + i / 4) * side + bx * 4 + i % 4]
                }));
            }
        }
        out
    }

    /// RGB PSNR, alpha PSNR and the largest alpha error of an image's encode.
    struct Measure {
        rgb_db: f64,
        alpha_db: f64,
        alpha_max: u8,
        modes: [u32; 8],
    }

    fn measure(image: &[[u8; 4]], quality: Bc7Quality) -> Measure {
        let (mut rgb, mut alpha, mut alpha_max) = (0u64, 0u64, 0u8);
        let mut modes = [0u32; 8];
        for block in blocks(image) {
            let bytes = bc7_encode_block_with(&block, quality);
            modes[bytes[0].trailing_zeros() as usize] += 1;
            for (p, q) in block.iter().zip(bc7_decode_block(&bytes).unwrap()) {
                rgb += u64::from(texel_error(p, &q, 0..3));
                alpha += u64::from(texel_error(p, &q, 3..4));
                alpha_max = alpha_max.max(p[3].abs_diff(q[3]));
            }
        }
        let db = |sum: u64, n: usize| {
            if sum == 0 {
                f64::INFINITY
            } else {
                10.0 * (255.0f64 * 255.0 * n as f64 / sum as f64).log10()
            }
        };
        Measure {
            rgb_db: db(rgb, image.len() * 3),
            alpha_db: db(alpha, image.len()),
            alpha_max,
            modes,
        }
    }

    /// Every image's 32 x 32 corner, for `thorough`, which is slow in debug builds.
    fn corner(image: &[[u8; 4]]) -> Vec<[u8; 4]> {
        (0..32 * 32)
            .map(|i| image[(i / 32) * SIDE + i % 32])
            .collect()
    }

    fn print(name: &str, quality: Bc7Quality, m: &Measure) -> String {
        format!(
            "{name} {}: RGB {:.3} dB, alpha {:.3} dB (worst {}), modes {:?}",
            quality.as_str(),
            m.rgb_db,
            m.alpha_db,
            m.alpha_max,
            m.modes
        )
    }

    /// APIPE-14's quality record: the RGB and alpha PSNR of each generated image at each
    /// quality, pinned just under the measured values (fast is mode 6 alone, the encoder before
    /// APIPE-14). `thorough` is measured on each image's 32 x 32 corner.
    #[test]
    fn bc7_multi_mode_quality() {
        // (image, fast RGB, fast alpha, balanced RGB, balanced alpha, worst alpha balanced)
        let pinned: [(&str, f64, f64, f64, f64, u8); 6] = [
            ("gradient", 47.36, 58.00, 47.36, 58.00, 1),
            ("independent", 17.83, 51.67, 26.17, f64::INFINITY, 0),
            ("shapes", 25.87, 51.50, 51.64, 52.74, 1),
            ("cutout", 36.85, 40.77, 42.11, 50.34, 4),
            ("mask", 23.43, 21.29, 30.92, 29.08, 33),
            ("normals", 29.82, 55.98, 38.34, f64::INFINITY, 0),
        ];
        // (image, thorough RGB, thorough alpha) on the corner.
        let corner_pinned: [(&str, f64, f64); 6] = [
            ("gradient", 48.80, f64::INFINITY),
            ("independent", 26.22, f64::INFINITY),
            ("shapes", 62.32, f64::INFINITY),
            ("cutout", 42.41, 48.99),
            ("mask", 30.95, 29.20),
            ("normals", 38.73, f64::INFINITY),
        ];
        let at_least = |got: f64, want: f64| got == want || got >= want - 0.01;
        for ((name, image), pin) in images().into_iter().zip(pinned) {
            assert_eq!(name, pin.0);
            let fast = measure(&image, Bc7Quality::Fast);
            let balanced = measure(&image, Bc7Quality::Balanced);
            eprintln!("{}", print(name, Bc7Quality::Fast, &fast));
            eprintln!("{}", print(name, Bc7Quality::Balanced, &balanced));
            assert!(
                at_least(fast.rgb_db, pin.1) && at_least(fast.alpha_db, pin.2),
                "{}",
                print(name, Bc7Quality::Fast, &fast)
            );
            assert_eq!(fast.modes[6], 256, "fast is mode 6 alone");
            assert!(
                at_least(balanced.rgb_db, pin.3)
                    && at_least(balanced.alpha_db, pin.4)
                    && balanced.alpha_max <= pin.5,
                "{}",
                print(name, Bc7Quality::Balanced, &balanced)
            );
            let corner = corner(&image);
            let thorough = measure(&corner, Bc7Quality::Thorough);
            let corner_balanced = measure(&corner, Bc7Quality::Balanced);
            eprintln!(
                "{} (corner)",
                print(name, Bc7Quality::Balanced, &corner_balanced)
            );
            eprintln!("{} (corner)", print(name, Bc7Quality::Thorough, &thorough));
            let pin = corner_pinned.iter().find(|p| p.0 == name).unwrap();
            assert!(
                at_least(thorough.rgb_db, pin.1) && at_least(thorough.alpha_db, pin.2),
                "{} (corner)",
                print(name, Bc7Quality::Thorough, &thorough)
            );
        }
    }

    /// Generated blocks of every kind the encoder meets: flat, smooth, two- and three-colour
    /// edges, noise, an unrelated alpha, all from integer arithmetic.
    fn random_blocks(count: usize) -> Vec<[[u8; 4]; 16]> {
        let mut next = rng(0x0bc7_5eed);
        (0..count)
            .map(|n| {
                let mut colour = || [next() as u8, next() as u8, next() as u8, 255];
                let (a, b, c) = (colour(), colour(), colour());
                let kind = n % 6;
                let mut block: [[u8; 4]; 16] = std::array::from_fn(|i| match kind {
                    0 => a,
                    1 => std::array::from_fn(|ch| {
                        (u32::from(a[ch]) + (u32::from(b[ch]) * i as u32) / 16).min(255) as u8
                    }),
                    2 => {
                        if i % 4 < 2 {
                            a
                        } else {
                            b
                        }
                    }
                    3 => [a, b, c][(i * 7 / 16) % 3],
                    _ => a,
                });
                for t in &mut block {
                    if kind >= 4 {
                        for v in &mut t[..3] {
                            *v = v.saturating_add((next() % 24) as u8);
                        }
                    }
                    if kind == 5 {
                        t[3] = next() as u8;
                    }
                }
                block
            })
            .collect()
    }

    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
        })
    }

    /// The same blocks give the same bytes on any number of threads, and the bytes of every
    /// quality are pinned: a change here changes cooked textures, so it bumps
    /// `TEXTURE_PROCESSOR_VERSION`.
    #[test]
    fn bc7_encode_is_deterministic() {
        let blocks = random_blocks(240);
        let pinned = [
            (Bc7Quality::Fast, 0x5d31_8af9_ef25_051cu64),
            (Bc7Quality::Balanced, 0xf6b7_b809_3a94_9acf),
            (Bc7Quality::Thorough, 0x1acc_03fb_4922_02c2),
        ];
        let mut got = Vec::new();
        for (quality, want) in pinned {
            let one: Vec<u8> = blocks
                .iter()
                .flat_map(|b| bc7_encode_block_with(b, quality))
                .collect();
            let threads: Vec<u8> = std::thread::scope(|scope| {
                let handles: Vec<_> = blocks
                    .chunks(30)
                    .map(|chunk| {
                        scope.spawn(move || {
                            chunk
                                .iter()
                                .flat_map(|b| bc7_encode_block_with(b, quality))
                                .collect::<Vec<u8>>()
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .flat_map(|h| h.join().expect("encode thread"))
                    .collect()
            });
            assert_eq!(one, threads, "{quality:?} on eight threads");
            got.push((quality, fnv(&one), want));
        }
        for (quality, hash, want) in &got {
            assert_eq!(
                hash, want,
                "BC7 {quality:?} bytes changed ({got:x?}); bump TEXTURE_PROCESSOR_VERSION"
            );
        }
        // `fast` is the mode 6 encoder byte for byte.
        for b in &blocks {
            assert_eq!(
                bc7_encode_block_with(b, Bc7Quality::Fast),
                bc7_encode_block(b)
            );
        }
    }

    /// Every block decodes with no more error than mode 6 alone gives it, at every quality;
    /// every mode the encoder writes decodes; blocks mode 6 holds exactly stay mode 6.
    #[test]
    fn bc7_multi_mode_never_does_worse_than_mode6() {
        let blocks = random_blocks(240);
        let mut modes = [0u32; 8];
        for b in &blocks {
            let fast = block_error(b, &bc7_encode_block(b));
            for quality in [Bc7Quality::Balanced, Bc7Quality::Thorough] {
                let bytes = bc7_encode_block_with(b, quality);
                let error = block_error(b, &bytes);
                assert!(
                    error <= fast,
                    "{quality:?}: {error} against mode 6's {fast}"
                );
                let block = Bc7Block::unpack(&bytes).expect("not the reserved mode");
                assert_eq!(block.pack(), bytes, "fields within their widths");
                modes[usize::from(block.mode)] += 1;
                if fast == 0 {
                    assert_eq!(block.mode, 6);
                }
            }
        }
        // Mode 2 is rare; every other mode is written.
        for mode in [0, 1, 3, 4, 5, 6, 7] {
            assert!(modes[mode] > 0, "mode {mode} written: {modes:?}");
        }
    }

    /// [`Ranking::best`] gives the first entries of the full ranking, bit for bit, for every
    /// partition count and kept count the encoder asks for, on every kind of block.
    #[test]
    fn ranking_keeps_the_full_rankings_best() {
        let mut all = random_blocks(240);
        for (_, image) in images() {
            all.extend(blocks(&image).into_iter().step_by(3));
        }
        let bits = |v: &[(f32, u8)]| -> Vec<(u32, u8)> {
            v.iter().map(|(e, p)| (e.to_bits(), *p)).collect()
        };
        for b in &all {
            for (subsets, chans) in [(2, 0..3), (3, 0..3), (2, 0..4)] {
                let ranking = Ranking::new(b, subsets, chans.clone());
                for count in [16u8, 64] {
                    let full = rank(b, subsets, chans.clone(), count);
                    for keep in [1, 2, 8] {
                        assert_eq!(
                            bits(&ranking.best(keep, count)),
                            bits(&full[..keep]),
                            "{subsets} subsets over {chans:?}, best {keep} of {count}"
                        );
                    }
                }
            }
        }
    }

    /// `round_half_away` is `f32::round` (up to the sign of a zero) on every half point and
    /// its neighbours in the range the encoders round, and on a million values below 2^31.
    #[test]
    fn round_matches_the_library() {
        let same = |v: f32| {
            let (got, want) = (round_half_away(v), v.round());
            assert!(got == want, "{v:e}: {got} against {want}");
        };
        for i in -140_000i32..140_000 {
            let half = i as f32 * 0.5;
            for v in [half, half.next_down(), half.next_up()] {
                same(v);
            }
        }
        let mut next = rng(0x0005_eed5);
        for _ in 0..1_000_000 {
            let v = f32::from_bits(next() as u32);
            if v.is_finite() && v.abs() < 2_147_483_648.0 {
                same(v);
            }
        }
    }

    #[test]
    fn bc7_quality_names_round_trip() {
        for q in [Bc7Quality::Fast, Bc7Quality::Balanced, Bc7Quality::Thorough] {
            assert_eq!(Bc7Quality::parse(q.as_str()), Some(q));
        }
        assert_eq!(Bc7Quality::parse("best"), None);
        assert_eq!(Bc7Quality::default(), Bc7Quality::Balanced);
    }

    /// APIPE-50's quality record against BC7 (C9): ETC2 RGB8 (with EAC alpha where the image
    /// has alpha) beside BC7 `balanced` on each APIPE-14 image, and EAC RG11 beside BC5 on the
    /// normal map. The ETC2 floors sit just under the measure; ETC2 is a smaller format (half
    /// BC7's bytes when opaque), so it is expected below BC7 on most images.
    #[test]
    fn etc2_quality_beside_bc7_balanced() {
        use crate::etc2::{eac11_encode_block, eac_encode_block, etc2_rgb_encode_block};
        use euc_asset_format::bc::bc4_decode_block;
        use euc_asset_format::etc::{eac11_decode_block, eac_decode_block, etc2_rgb_decode_block};
        let db = |sum: f64, n: usize| 10.0 * (255.0f64 * 255.0 * n as f64 / sum).log10();
        // (image, ETC2 RGB floor, ETC2 alpha floor). Measured beside BC7 balanced's RGB:
        // gradient 45.01 / 47.36, independent 19.95 / 26.17, shapes 23.88 / 51.64 (ETC2 has
        // at most two base colours a block, so hard multi-colour edges suffer), cutout 42.70 /
        // 42.11, mask 28.02 / 30.92, normals 41.40 / 38.34; EAC alpha is exact on all but mask
        // (32.87 against 29.08).
        let floors: [(&str, f64, f64); 6] = [
            ("gradient", 44.99, f64::INFINITY),
            ("independent", 19.94, f64::INFINITY),
            ("shapes", 23.87, f64::INFINITY),
            ("cutout", 42.69, f64::INFINITY),
            ("mask", 28.01, 32.86),
            ("normals", 41.39, f64::INFINITY),
        ];
        for ((name, image), floor) in images().into_iter().zip(floors) {
            assert_eq!(name, floor.0);
            let (mut rgb, mut alpha) = (0f64, 0f64);
            for block in blocks(&image) {
                let colour = etc2_rgb_decode_block(&etc2_rgb_encode_block(&block));
                let a = eac_decode_block(&eac_encode_block(&block.map(|t| t[3])));
                for i in 0..16 {
                    rgb += f64::from(texel_error(&block[i], &colour[i], 0..3));
                    alpha += f64::from(block[i][3].abs_diff(a[i])).powi(2);
                }
            }
            let (rgb, alpha) = (db(rgb, image.len() * 3), db(alpha, image.len()));
            let bc7 = measure(&image, Bc7Quality::Balanced);
            eprintln!(
                "{name}: ETC2 RGB {rgb:.2} dB, EAC alpha {alpha:.2} dB; BC7 balanced RGB {:.2} dB, \
                 alpha {:.2} dB",
                bc7.rgb_db, bc7.alpha_db
            );
            let at_least = |got: f64, want: f64| got == want || got >= want;
            assert!(
                at_least(rgb, floor.1) && at_least(alpha, floor.2),
                "{name}: {rgb:.2} {alpha:.2}"
            );
        }
        // The normal map's two channels: EAC RG11 (eleven bits) against BC5, as the mean and
        // largest angle between the source normal and the one rebuilt from the decoded pair.
        let normals = images().into_iter().find(|i| i.0 == "normals").unwrap().1;
        let unit = |x: f64, y: f64| {
            let (x, y) = (x * 2.0 - 1.0, y * 2.0 - 1.0);
            [x, y, (1.0 - (x * x + y * y).min(1.0)).sqrt()]
        };
        let angle = |a: [f64; 3], b: [f64; 3]| {
            let len = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let dot = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / (len(a) * len(b));
            dot.clamp(-1.0, 1.0).acos().to_degrees()
        };
        let (mut eac_sum, mut eac_max, mut bc5_sum, mut bc5_max) = (0f64, 0f64, 0f64, 0f64);
        for block in blocks(&normals) {
            let to11 = |c: usize| block.map(|t| ((u32::from(t[c]) * 2047 + 127) / 255) as u16);
            let (r11, g11) = (
                eac11_decode_block(&eac11_encode_block(&to11(0))),
                eac11_decode_block(&eac11_encode_block(&to11(1))),
            );
            let (r5, g5) = (
                bc4_decode_block(&crate::texture::bc4_encode_block(&block.map(|t| t[0]))),
                bc4_decode_block(&crate::texture::bc4_encode_block(&block.map(|t| t[1]))),
            );
            for i in 0..16 {
                let src = unit(
                    f64::from(block[i][0]) / 255.0,
                    f64::from(block[i][1]) / 255.0,
                );
                let eac = angle(
                    src,
                    unit(f64::from(r11[i]) / 2047.0, f64::from(g11[i]) / 2047.0),
                );
                let bc5 = angle(
                    src,
                    unit(f64::from(r5[i]) / 255.0, f64::from(g5[i]) / 255.0),
                );
                (eac_sum, eac_max) = (eac_sum + eac, eac_max.max(eac));
                (bc5_sum, bc5_max) = (bc5_sum + bc5, bc5_max.max(bc5));
            }
        }
        let n = normals.len() as f64;
        eprintln!(
            "normals: EAC RG11 mean {:.3} deg, worst {eac_max:.3} deg; BC5 mean {:.3} deg, \
             worst {bc5_max:.3} deg",
            eac_sum / n,
            bc5_sum / n
        );
        // Measured 0.444 and 1.255 degrees for RG11, 1.150 and 8.216 for BC5.
        assert!(eac_sum / n < 0.45 && eac_max < 1.26, "RG11 {eac_max:.3}");
        assert!(eac_sum < bc5_sum && eac_max < bc5_max);
    }
}
