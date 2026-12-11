//! The ETC2 RGB8, EAC (8-bit alpha) and EAC R11 block encoders for the `web-client-etc2`
//! target (APIPE-50; reviews/apipe50-encoder-ruling.md C1 and C2). An RGB block searches all
//! five ETC2 modes (individual, differential, T, H and planar) and keeps the one whose decoded
//! texels are nearest the source; the decoders are `euc_asset_format::etc`'s, so what is chosen
//! is what a reader sees. The search uses integer sums and integer rounding only, in a fixed
//! order, so the bytes are the same on every host, CPU and worker count (`Strict`, PIPE-D3).
//!
//! Texels come in row-major (`y * 4 + x`), as the BC encoders take them. A block numbers its
//! texels column by column (`x * 4 + y`), so the encoders work in that order inside.

use euc_asset_format::etc::{
    eac11_decode_block, eac_decode_block, etc2_rgb_decode_block, h_order, EAC_MODIFIERS,
    ETC_DISTANCES, ETC_MODIFIERS,
};

type Rgb = [i32; 3];

/// `n / d` rounded half up, for `d > 0`.
fn div_round(n: i64, d: i64) -> i64 {
    (2 * n + d).div_euclid(2 * d)
}

fn clamp8(v: i32) -> i32 {
    v.clamp(0, 255)
}

fn sq(a: Rgb, b: Rgb) -> u32 {
    let d = |k: usize| (a[k] - b[k]) * (a[k] - b[k]);
    (d(0) + d(1) + d(2)) as u32
}

/// An 8-bit value quantized to `bits` bits, rounded to the nearest.
fn quantize(v: i32, bits: u32) -> i32 {
    let max = (1i64 << bits) - 1;
    div_round(i64::from(v) * max, 255).clamp(0, max) as i32
}

fn extend4(v: i32) -> i32 {
    v << 4 | v
}

fn extend5(v: i32) -> i32 {
    v << 3 | v >> 2
}

fn extend6(v: i32) -> i32 {
    v << 2 | v >> 4
}

fn extend7(v: i32) -> i32 {
    v << 1 | v >> 6
}

/// The source texels in the block's column-major order.
fn column_major(texels: &[[u8; 4]; 16]) -> [Rgb; 16] {
    std::array::from_fn(|i| {
        let (x, y) = (i / 4, i % 4);
        let t = texels[y * 4 + x];
        [i32::from(t[0]), i32::from(t[1]), i32::from(t[2])]
    })
}

/// The squared error of a block's decoded texels against the source.
fn block_error(block: &[u8; 8], texels: &[[u8; 4]; 16]) -> u32 {
    etc2_rgb_decode_block(block)
        .iter()
        .zip(texels)
        .map(|(d, s)| {
            let c = |k: usize| i32::from(d[k]) - i32::from(s[k]);
            (c(0) * c(0) + c(1) * c(1) + c(2) * c(2)) as u32
        })
        .sum()
}

/// One ETC2 RGB8 block (8 bytes) for 16 row-major texels; alpha is ignored.
pub fn etc2_rgb_encode_block(texels: &[[u8; 4]; 16]) -> [u8; 8] {
    let px = column_major(texels);
    // The best block so far and its error. Each mode's search scores its block with the
    // decoder's own arithmetic, so its error is the decoded block's and the block is not
    // decoded again; and each is told the error to beat, so it stops as soon as it cannot,
    // returning `None` (APIPE-52). A block only wins with an error below the best's, as
    // before, so the bytes are those of the full search; tests check both.
    let mut best = (0u64, u32::MAX);
    let consider = |found: Option<(u64, u32)>, best: &mut (u64, u32)| {
        if let Some((block, error)) = found {
            debug_assert_eq!(error, block_error(&block.to_be_bytes(), texels));
            if error < best.1 {
                *best = (block, error);
            }
        }
    };
    for flip in [false, true] {
        consider(individual(&px, flip, best.1), &mut best);
        consider(differential(&px, flip, best.1), &mut best);
    }
    consider(planar(&px, best.1), &mut best);
    if let Some((a, b)) = two_groups(&px) {
        consider(t_mode(&px, a, b, best.1), &mut best);
        consider(h_mode(&px, a, b, best.1), &mut best);
    }
    debug_assert!(best.1 < u32::MAX, "the individual mode always fits");
    best.0.to_be_bytes()
}

// --- Individual and differential modes ---

/// The texels of each half of a block: columns 0-1 and 2-3, or with `flip` rows 0-1 and 2-3.
fn halves(flip: bool) -> [[usize; 8]; 2] {
    let mut out = [[0; 8]; 2];
    let mut n = [0; 2];
    for i in 0..16 {
        let (x, y) = (i / 4, i % 4);
        let h = usize::from(if flip { y >= 2 } else { x >= 2 });
        out[h][n[h]] = i;
        n[h] += 1;
    }
    out
}

/// A half's best table for a base colour (8-bit): the error, the table and each texel's index.
struct HalfFit {
    error: u32,
    table: u32,
    indices: [u32; 8],
}

/// A half's best table for a base colour (8-bit), where only a fit with an error below `bound`
/// matters: a table stops at the first texel that takes it to `bound`, and with none below it
/// the error is `u32::MAX`. The first table with the least error wins, so a fit below `bound`
/// is the one an unbounded search finds.
fn fit_half_below(px: &[Rgb; 16], members: &[usize; 8], base: Rgb, bound: u32) -> HalfFit {
    let mut best = HalfFit {
        error: u32::MAX,
        table: 0,
        indices: [0; 8],
    };
    // Each texel's squared distance from the base and its summed difference: where no paint
    // clamps, a paint `base + m` is `d2 + 2 m sum + 3 m^2` from it, the same integer `sq` gives.
    let parts: [(i32, i32); 8] = members.map(|i| {
        let d = [0, 1, 2].map(|k| base[k] - px[i][k]);
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2], d[0] + d[1] + d[2])
    });
    let (low, high) = (base.iter().min(), base.iter().max());
    for (table, &[small, large]) in ETC_MODIFIERS.iter().enumerate() {
        let limit = best.error.min(bound);
        let mut error = 0;
        let mut indices = [0; 8];
        if low.is_some_and(|&l| l >= large) && high.is_some_and(|&h| h + large <= 255) {
            for (k, &(d2, sum)) in parts.iter().enumerate() {
                // `e(m) - e(-m) = 4 m sum`: with `sum` at or below 0 the positive modifiers
                // (indices 0 and 1) are at least as near as their negatives, and come first on
                // a tie; above 0 the negatives (2 and 3) are nearer. So the first nearest of
                // the four is the first nearest of that pair.
                let (first, sign) = if sum <= 0 { (0, 1) } else { (2, -1) };
                let e = |m: i32| (d2 + 2 * sign * m * sum + 3 * m * m) as u32;
                let (es, el) = (e(small), e(large));
                let near = if el < es {
                    (first + 1, el)
                } else {
                    (first, es)
                };
                indices[k] = near.0;
                error += near.1;
                if error >= limit {
                    break;
                }
            }
        } else {
            let paints = [small, large, -small, -large].map(|m| base.map(|c| clamp8(c + m)));
            for (k, &i) in members.iter().enumerate() {
                let (index, e) = nearest(&paints, px[i]);
                indices[k] = index;
                error += e;
                if error >= limit {
                    break;
                }
            }
        }
        if error < limit {
            best = HalfFit {
                error,
                table: table as u32,
                indices,
            };
        }
    }
    best
}

/// The paint nearest a texel, the first on a tie, and its error.
fn nearest(paints: &[Rgb; 4], texel: Rgb) -> (u32, u32) {
    let mut best = (0, u32::MAX);
    for (index, &p) in paints.iter().enumerate() {
        let e = sq(p, texel);
        if e < best.1 {
            best = (index as u32, e);
        }
    }
    best
}

fn mean(px: &[Rgb; 16], members: &[usize]) -> Rgb {
    let n = members.len() as i64;
    std::array::from_fn(|k| {
        let sum: i64 = members.iter().map(|&i| i64::from(px[i][k])).sum();
        div_round(sum, n) as i32
    })
}

/// The quantized mean of a half and its neighbours one step brighter and darker.
fn base_candidates(px: &[Rgb; 16], members: &[usize; 8], bits: u32) -> [Rgb; 3] {
    let q = mean(px, members).map(|c| quantize(c, bits));
    let max = (1 << bits) - 1;
    [0, -1, 1].map(|s| q.map(|c| (c + s).clamp(0, max)))
}

/// The index bits of a block: texel `i`'s high bit at `16 + i`, its low bit at `i`.
fn index_bits(index: impl Fn(usize) -> u32) -> u64 {
    (0..16).fold(0u64, |acc, i| {
        let v = u64::from(index(i));
        acc | (v >> 1) << (16 + i) | (v & 1) << i
    })
}

fn put(block: &mut u64, high: u32, count: u32, value: i32) {
    let mask = (1u64 << count) - 1;
    *block |= (value as u64 & mask) << (high + 1 - count);
}

fn half_block(flip: bool, fits: [&HalfFit; 2], header: u64) -> (u64, u32) {
    let members = halves(flip);
    let mut index = [0u32; 16];
    for h in 0..2 {
        for (k, &i) in members[h].iter().enumerate() {
            index[i] = fits[h].indices[k];
        }
    }
    let mut block = header | index_bits(|i| index[i]);
    put(&mut block, 39, 3, fits[0].table as i32);
    put(&mut block, 36, 3, fits[1].table as i32);
    put(&mut block, 32, 1, i32::from(flip));
    (block, fits[0].error + fits[1].error)
}

/// Each half its own 4-bit base colour; `None` when it cannot beat `beat`.
fn individual(px: &[Rgb; 16], flip: bool, beat: u32) -> Option<(u64, u32)> {
    let members = halves(flip);
    // The first candidate with the least error, each later one searched only below it and
    // below `bound`.
    let pick = |h: usize, bound: u32| {
        let mut best: Option<(Rgb, HalfFit)> = None;
        for q in base_candidates(px, &members[h], 4) {
            let below = best.as_ref().map_or(bound, |(_, f)| f.error);
            let fit = fit_half_below(px, &members[h], q.map(extend4), below);
            if fit.error < below {
                best = Some((q, fit));
            }
        }
        best
    };
    let (q0, fit0) = pick(0, beat)?;
    let (q1, fit1) = pick(1, beat - fit0.error)?;
    let mut header = 0;
    for k in 0..3 {
        put(&mut header, 63 - 8 * k as u32, 4, q0[k]);
        put(&mut header, 59 - 8 * k as u32, 4, q1[k]);
    }
    Some(half_block(flip, [&fit0, &fit1], header))
}

/// A 5-bit base colour and a 3-bit signed difference to the second; `None` when no pair of
/// the candidates is within reach of each other, or none beats `beat`.
fn differential(px: &[Rgb; 16], flip: bool, beat: u32) -> Option<(u64, u32)> {
    let members = halves(flip);
    // A fit at or over `beat` cannot be half of a pair under it, so each searches below it.
    let fits = |h: usize| {
        base_candidates(px, &members[h], 5)
            .map(|q| (q, fit_half_below(px, &members[h], q.map(extend5), beat)))
    };
    let (first, second) = (fits(0), fits(1));
    let mut best: Option<(u32, usize, usize)> = None;
    for (a, (qa, fa)) in first.iter().enumerate() {
        for (b, (qb, fb)) in second.iter().enumerate() {
            if (0..3).all(|k| (-4..=3).contains(&(qb[k] - qa[k]))) {
                let error = fa.error.saturating_add(fb.error);
                if best.is_none_or(|(e, _, _)| error < e) {
                    best = Some((error, a, b));
                }
            }
        }
    }
    let (error, a, b) = best?;
    if error >= beat {
        return None;
    }
    let ((q0, fit0), (q1, fit1)) = (&first[a], &second[b]);
    let mut header = 1u64 << 33;
    for k in 0..3 {
        put(&mut header, 63 - 8 * k as u32, 5, q0[k]);
        put(&mut header, 58 - 8 * k as u32, 3, q1[k] - q0[k]);
    }
    Some(half_block(flip, [fit0, fit1], header))
}

// --- T and H modes ---

/// Splits the texels in two groups around their two most distant texels, refined twice;
/// `None` when every texel is the same colour.
fn two_groups(px: &[Rgb; 16]) -> Option<(Rgb, Rgb)> {
    let mut far = (0, 0, 0);
    for i in 0..16 {
        for j in i + 1..16 {
            let d = sq(px[i], px[j]);
            if d > far.0 {
                far = (d, i, j);
            }
        }
    }
    if far.0 == 0 {
        return None;
    }
    let (mut a, mut b) = (px[far.1], px[far.2]);
    for _ in 0..2 {
        let (mut ga, mut gb) = (Vec::with_capacity(16), Vec::with_capacity(16));
        for (i, &p) in px.iter().enumerate() {
            if sq(p, a) <= sq(p, b) {
                ga.push(i);
            } else {
                gb.push(i);
            }
        }
        if ga.is_empty() || gb.is_empty() {
            break;
        }
        (a, b) = (mean(px, &ga), mean(px, &gb));
    }
    Some((a, b))
}

/// Every texel's nearest paint, and the total error; it stops at the first texel that takes
/// the error to `bound`, whose callers keep only a fit below it.
fn paint_fit(px: &[Rgb; 16], paints: [[u8; 3]; 4], bound: u32) -> (u32, [u32; 16]) {
    let paints = paints.map(|p| p.map(i32::from));
    let mut index = [0; 16];
    let mut error = 0;
    for i in 0..16 {
        let (k, e) = nearest(&paints, px[i]);
        index[i] = k;
        error += e;
        if error >= bound {
            break;
        }
    }
    (error, index)
}

/// Each texel's squared distance from `colour` and its summed difference, so the distance from
/// `colour + m` with no channel clamped is `d2 + 2 m sum + 3 m^2` (APIPE-52).
fn offset_parts(px: &[Rgb; 16], colour: Rgb) -> [(i32, i32); 16] {
    px.map(|t| {
        let d = [colour[0] - t[0], colour[1] - t[1], colour[2] - t[2]];
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2], d[0] + d[1] + d[2])
    })
}

/// [`paint_fit`] for paints `colours[slot] + m`, each given as `(slot, m)`, with `parts` each
/// colour's [`offset_parts`]: in closed form when no paint clamps, which gives `sq`'s integers,
/// else through the clamped paints.
fn offset_paint_fit(
    px: &[Rgb; 16],
    colours: [Rgb; 2],
    parts: [&[(i32, i32); 16]; 2],
    paints: [(usize, i32); 4],
    bound: u32,
) -> (u32, [u32; 16]) {
    let unclamped = paints
        .iter()
        .all(|&(slot, m)| colours[slot].iter().all(|&c| (0..=255).contains(&(c + m))));
    if !unclamped {
        let clamped = paints.map(|(slot, m)| colours[slot].map(|c| clamp8(c + m) as u8));
        return paint_fit(px, clamped, bound);
    }
    let mut index = [0; 16];
    let mut error = 0;
    for i in 0..16 {
        let mut near = (0, u32::MAX);
        for (k, &(slot, m)) in paints.iter().enumerate() {
            let (d2, sum) = parts[slot][i];
            let e = (d2 + 2 * m * sum + 3 * m * m) as u32;
            if e < near.1 {
                near = (k as u32, e);
            }
        }
        index[i] = near.0;
        error += near.1;
        if error >= bound {
            break;
        }
    }
    (error, index)
}

/// The colour that, moved by each texel's paint offset, best matches the texels given them.
fn offset_mean(px: &[Rgb; 16], index: &[u32; 16], offsets: [Option<i32>; 4]) -> Option<Rgb> {
    let members: Vec<(usize, i32)> = (0..16)
        .filter_map(|i| offsets[index[i] as usize].map(|o| (i, o)))
        .collect();
    if members.is_empty() {
        return None;
    }
    let n = members.len() as i64;
    Some(std::array::from_fn(|k| {
        let sum: i64 = members.iter().map(|&(i, o)| i64::from(px[i][k] - o)).sum();
        clamp8(div_round(sum, n) as i32)
    }))
}

struct PaintFit {
    error: u32,
    c0: Rgb,
    c1: Rgb,
    d: usize,
    index: [u32; 16],
}

/// T mode: one colour alone, and a second with a distance either side of it; `None` when it
/// cannot beat `beat`.
fn t_mode(px: &[Rgb; 16], a: Rgb, b: Rgb, beat: u32) -> Option<(u64, u32)> {
    let search = |c0: Rgb, c1: Rgb| -> PaintFit {
        let (q0, q1) = (c0.map(|c| quantize(c, 4)), c1.map(|c| quantize(c, 4)));
        let mut best = PaintFit {
            error: u32::MAX,
            c0: q0,
            c1: q1,
            d: 0,
            index: [0; 16],
        };
        // `t_paint`'s colours: the first alone, the second and a distance either side.
        let colours = [q0.map(extend4), q1.map(extend4)];
        let parts = colours.map(|c| offset_parts(px, c));
        for (d, &dist) in ETC_DISTANCES.iter().enumerate() {
            let paints = [(0, 0), (1, dist), (1, 0), (1, -dist)];
            let (error, index) =
                offset_paint_fit(px, colours, [&parts[0], &parts[1]], paints, best.error);
            if error < best.error {
                best = PaintFit {
                    error,
                    c0: q0,
                    c1: q1,
                    d,
                    index,
                };
            }
        }
        best
    };
    let mut best = [search(a, b), search(b, a)]
        .into_iter()
        .min_by_key(|f| f.error)?;
    // Refine once: each colour from the texels that chose it.
    let dist = ETC_DISTANCES[best.d];
    let c0 = offset_mean(px, &best.index, [Some(0), None, None, None]);
    let c1 = offset_mean(px, &best.index, [None, Some(dist), Some(0), Some(-dist)]);
    let refined = search(
        c0.unwrap_or(best.c0.map(extend4)),
        c1.unwrap_or(best.c1.map(extend4)),
    );
    if refined.error < best.error {
        best = refined;
    }
    if best.error >= beat {
        return None;
    }
    let f = best;
    let mut block = 1u64 << 33 | index_bits(|i| f.index[i]);
    put(&mut block, 60, 2, f.c0[0] >> 2);
    put(&mut block, 57, 2, f.c0[0] & 3);
    put(&mut block, 55, 4, f.c0[1]);
    put(&mut block, 51, 4, f.c0[2]);
    put(&mut block, 47, 4, f.c1[0]);
    put(&mut block, 43, 4, f.c1[1]);
    put(&mut block, 39, 4, f.c1[2]);
    put(&mut block, 35, 2, f.d as i32 >> 1);
    put(&mut block, 32, 1, f.d as i32 & 1);
    // Bits 63-61 and 58 are free: set them so the red difference overflows, which marks T.
    free_bits(block, &[63, 62, 61, 58], Mode::T).map(|b| (b, f.error))
}

/// H mode: two colours, each with a distance either side; `None` when it cannot beat `beat`.
fn h_mode(px: &[Rgb; 16], a: Rgb, b: Rgb, beat: u32) -> Option<(u64, u32)> {
    let search = |c0: Rgb, c1: Rgb| -> Option<PaintFit> {
        let (q0, q1) = (c0.map(|c| quantize(c, 4)), c1.map(|c| quantize(c, 4)));
        let mut best: Option<PaintFit> = None;
        let colours = [q0.map(extend4), q1.map(extend4)];
        let parts = colours.map(|c| offset_parts(px, c));
        for (d, &dist) in ETC_DISTANCES.iter().enumerate() {
            // The distance's low bit is which colour orders first, so the pair is stored in
            // the order that gives it; equal colours give only odd distances.
            let (e0, e1) = (q0.map(extend4), q1.map(extend4));
            let low = d & 1 == 1;
            let ((s0, s1), first) = if (h_order(e0) >= h_order(e1)) == low {
                ((q0, q1), 0)
            } else if h_order(e0) != h_order(e1) {
                ((q1, q0), 1)
            } else {
                continue;
            };
            let bound = best.as_ref().map_or(u32::MAX, |b| b.error);
            // `h_paint`'s colours: each stored colour a distance either side.
            let second = 1 - first;
            let paints = [
                (first, dist),
                (first, -dist),
                (second, dist),
                (second, -dist),
            ];
            let (error, index) =
                offset_paint_fit(px, colours, [&parts[0], &parts[1]], paints, bound);
            if best.as_ref().is_none_or(|b| error < b.error) {
                best = Some(PaintFit {
                    error,
                    c0: s0,
                    c1: s1,
                    d,
                    index,
                });
            }
        }
        best
    };
    let mut best = search(a, b)?;
    let dist = ETC_DISTANCES[best.d];
    let c0 = offset_mean(px, &best.index, [Some(dist), Some(-dist), None, None]);
    let c1 = offset_mean(px, &best.index, [None, None, Some(dist), Some(-dist)]);
    if let (Some(c0), Some(c1)) = (c0, c1)
        && let Some(refined) = search(c0, c1)
        && refined.error < best.error
    {
        best = refined;
    }
    if best.error >= beat {
        return None;
    }
    let f = best;
    let mut block = 1u64 << 33 | index_bits(|i| f.index[i]);
    put(&mut block, 62, 4, f.c0[0]);
    put(&mut block, 58, 3, f.c0[1] >> 1);
    put(&mut block, 52, 1, f.c0[1] & 1);
    put(&mut block, 51, 1, f.c0[2] >> 3);
    put(&mut block, 49, 3, f.c0[2] & 7);
    put(&mut block, 46, 4, f.c1[0]);
    put(&mut block, 42, 4, f.c1[1]);
    put(&mut block, 38, 4, f.c1[2]);
    put(&mut block, 34, 1, f.d as i32 >> 2);
    put(&mut block, 32, 1, f.d as i32 >> 1 & 1);
    // Bits 63, 55-53 and 50 are free: red must not overflow, green must.
    free_bits(block, &[63, 55, 54, 53, 50], Mode::H).map(|b| (b, f.error))
}

// --- Planar mode ---

/// Planar mode: a least-squares plane per channel, quantized, then each of its three corner
/// values tried one step either way; `None` when it cannot beat `beat`.
fn planar(px: &[Rgb; 16], beat: u32) -> Option<(u64, u32)> {
    let mut corners = [[0i32; 3]; 3]; // [o, h, v] per channel
    let mut total = 0;
    for k in 0..3 {
        let (bits, ext): (u32, fn(i32) -> i32) = if k == 1 { (7, extend7) } else { (6, extend6) };
        let (mut s, mut sx, mut sy) = (0i64, 0i64, 0i64);
        for (i, p) in px.iter().enumerate() {
            let (x, y) = ((i / 4) as i64, (i % 4) as i64);
            let c = i64::from(p[k]);
            s += c;
            sx += (2 * x - 3) * c;
            sy += (2 * y - 3) * c;
        }
        // The plane a + b x + c y through the texels, at x = 0, 4 and y = 4, times 80.
        let fit = [
            5 * s - 3 * sx - 3 * sy,
            5 * s + 5 * sx - 3 * sy,
            5 * s - 3 * sx + 5 * sy,
        ];
        let max = (1i64 << bits) - 1;
        let q = fit.map(|v| div_round(v * max, 80 * 255).clamp(0, max) as i32);
        // This channel's error must stay below what the others leave of `beat`; each trial
        // stops at the texel that takes it there, so the first least error still wins.
        let bound = beat - total;
        let mut best = (u32::MAX, q);
        for d0 in [0, -1, 1] {
            for d1 in [0, -1, 1] {
                for d2 in [0, -1, 1] {
                    let c = [q[0] + d0, q[1] + d1, q[2] + d2].map(|v| v.clamp(0, max as i32));
                    let [o, h, v] = c.map(ext);
                    let limit = best.0.min(bound);
                    let mut error = 0u32;
                    for (i, p) in px.iter().enumerate() {
                        let (x, y) = ((i / 4) as i32, (i % 4) as i32);
                        let value = clamp8((x * (h - o) + y * (v - o) + 4 * o + 2) >> 2);
                        let e = value - p[k];
                        error += (e * e) as u32;
                        if error >= limit {
                            break;
                        }
                    }
                    if error < limit {
                        best = (error, c);
                    }
                }
            }
        }
        if best.0 >= bound {
            return None;
        }
        for (corner, value) in corners.iter_mut().zip(best.1) {
            corner[k] = value;
        }
        total += best.0;
    }
    let [o, h, v] = corners;
    let mut block = 1u64 << 33;
    put(&mut block, 62, 6, o[0]);
    put(&mut block, 56, 1, o[1] >> 6);
    put(&mut block, 54, 6, o[1]);
    put(&mut block, 48, 1, o[2] >> 5);
    put(&mut block, 44, 2, o[2] >> 3);
    put(&mut block, 41, 3, o[2]);
    put(&mut block, 38, 5, h[0] >> 1);
    put(&mut block, 32, 1, h[0]);
    put(&mut block, 31, 7, h[1]);
    put(&mut block, 24, 6, h[2]);
    put(&mut block, 18, 6, v[0]);
    put(&mut block, 12, 7, v[1]);
    put(&mut block, 5, 6, v[2]);
    // Bits 63, 55, 47-45 and 42 are free: red and green must not overflow, blue must.
    let block = free_bits(block, &[63, 55, 47, 46, 45, 42], Mode::Planar)
        .expect("planar mode can always be marked");
    Some((block, total))
}

// --- Mode marking ---

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Individual,
    Differential,
    T,
    H,
    Planar,
}

/// The mode a decoder reads from a block.
fn mode_of(block: u64) -> Mode {
    let bits = |high: u32, count: u32| ((block >> (high + 1 - count)) & ((1 << count) - 1)) as i32;
    if bits(33, 1) == 0 {
        return Mode::Individual;
    }
    let signed3 = |v: i32| (v << 29) >> 29;
    let over = |high: u32| !(0..32).contains(&(bits(high, 5) + signed3(bits(high - 5, 3))));
    if over(63) {
        Mode::T
    } else if over(55) {
        Mode::H
    } else if over(47) {
        Mode::Planar
    } else {
        Mode::Differential
    }
}

/// The block with its free bits set, the lowest pattern first, so a decoder reads `mode`.
fn free_bits(block: u64, free: &[u32], mode: Mode) -> Option<u64> {
    (0..1u64 << free.len()).find_map(|pattern| {
        let b = free
            .iter()
            .enumerate()
            .fold(block, |b, (k, &bit)| b | (pattern >> k & 1) << bit);
        (mode_of(b) == mode).then_some(b)
    })
}

// --- EAC ---

/// One EAC block for 16 row-major 8-bit values (ETC2 RGBA8's alpha).
pub fn eac_encode_block(values: &[u8; 16]) -> [u8; 8] {
    let v: [i32; 16] = std::array::from_fn(|i| i32::from(values[(i % 4) * 4 + i / 4]));
    let block = eac_search(&v, Eac::Alpha);
    debug_assert_eq!(eac_decode_block(&block.to_be_bytes()).len(), 16);
    block.to_be_bytes()
}

/// One EAC R11 block for 16 row-major unsigned 11-bit values (0 to 2047; more is 2047).
pub fn eac11_encode_block(values: &[u16; 16]) -> [u8; 8] {
    let v: [i32; 16] = std::array::from_fn(|i| i32::from(values[(i % 4) * 4 + i / 4].min(2047)));
    let block = eac_search(&v, Eac::R11);
    debug_assert_eq!(eac11_decode_block(&block.to_be_bytes()).len(), 16);
    block.to_be_bytes()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Eac {
    /// 8-bit: `base + modifier * mult`, mult 1 to 15.
    Alpha,
    /// 11-bit: `base * 8 + 4 + modifier * mult * 8`, or `modifier` alone at mult 0.
    R11,
}

impl Eac {
    fn step(self, mult: i32) -> i32 {
        match self {
            Eac::Alpha => mult,
            Eac::R11 if mult == 0 => 1,
            Eac::R11 => mult * 8,
        }
    }

    fn decode(self, base: i32, mult: i32, modifier: i32) -> i32 {
        match self {
            Eac::Alpha => clamp8(base + modifier * mult),
            Eac::R11 => (base * 8 + 4 + modifier * self.step(mult)).clamp(0, 2047),
        }
    }

    /// The base that puts the table's ends on the values' range: from the sum of the range's
    /// ends and of the table's.
    fn base(self, ends: i32, mult: i32, table_ends: i32) -> i32 {
        let spread = i64::from(self.step(mult)) * i64::from(table_ends);
        match self {
            Eac::Alpha => div_round(i64::from(ends) - spread, 2) as i32,
            Eac::R11 => div_round(i64::from(ends) - 8 - spread, 16) as i32,
        }
    }
}

/// The EAC search: for each table, the multipliers that span the values' range and the bases
/// that centre it, one step either way; each texel takes its nearest entry, the first on a
/// tie. Values are column-major.
fn eac_search(v: &[i32; 16], eac: Eac) -> u64 {
    let (lo, hi) = (*v.iter().min().unwrap(), *v.iter().max().unwrap());
    let (unit, least) = match eac {
        Eac::Alpha => (1, 1),
        Eac::R11 => (8, 0),
    };
    let mut best = (u64::MAX, 0u64);
    for (table, entries) in EAC_MODIFIERS.iter().enumerate() {
        let span = i64::from(entries[3].abs() + entries[7]);
        let centre = div_round(i64::from(hi - lo), span * unit) as i32;
        let mut tried = [None; 4];
        for (n, mult) in [centre, centre - 1, centre + 1, least]
            .into_iter()
            .enumerate()
        {
            let mult = mult.clamp(least, 15);
            if tried.contains(&Some(mult)) {
                continue;
            }
            tried[n] = Some(mult);
            let b = eac.base(lo + hi, mult, entries[3] + entries[7]);
            for base in [b, b - 1, b + 1] {
                let base = base.clamp(0, 255);
                let decoded = entries.map(|m| eac.decode(base, mult, m));
                let mut error = 0u64;
                let mut index = 0u64;
                for &value in v {
                    let mut pick = (0u64, u64::MAX);
                    for (m, &d) in decoded.iter().enumerate() {
                        let e = u64::from((d - value).unsigned_abs()).pow(2);
                        if e < pick.1 {
                            pick = (m as u64, e);
                        }
                    }
                    error += pick.1;
                    index = index << 3 | pick.0;
                }
                if error < best.0 {
                    best = (
                        error,
                        (base as u64) << 56 | (mult as u64) << 52 | (table as u64) << 48 | index,
                    );
                }
            }
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(seed: u64) -> impl FnMut() -> u32 {
        let mut s = seed;
        move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 16) as u32
        }
    }

    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
        })
    }

    /// Flat, gradient, two-colour, three-colour and noisy blocks.
    fn blocks(count: usize) -> Vec<[[u8; 4]; 16]> {
        let mut next = rng(0xe7c2_5eed);
        (0..count)
            .map(|n| {
                let mut colour = || [next() as u8, next() as u8, next() as u8, next() as u8];
                let (a, b, c) = (colour(), colour(), colour());
                let mut noise = rng(n as u64 + 1);
                std::array::from_fn(|i| match n % 5 {
                    0 => a,
                    1 => std::array::from_fn(|ch| {
                        let t = (i % 4 + i / 4) as u32;
                        ((u32::from(a[ch]) * (6 - t) + u32::from(b[ch]) * t) / 6) as u8
                    }),
                    2 => {
                        if i % 4 < 2 {
                            a
                        } else {
                            b
                        }
                    }
                    3 => [a, b, c][i % 3],
                    _ => std::array::from_fn(|ch| a[ch].wrapping_add(noise() as u8 % 24)),
                })
            })
            .collect()
    }

    fn rgb_error(block: &[u8; 8], texels: &[[u8; 4]; 16]) -> u32 {
        block_error(block, texels)
    }

    #[test]
    fn a_flat_block_is_exact_where_a_base_reaches_it() {
        for v in [0u8, 17, 34, 136, 255] {
            let t = [[v, v, v, 255]; 16];
            assert_eq!(rgb_error(&etc2_rgb_encode_block(&t), &t), 0, "{v}");
        }
    }

    #[test]
    fn every_mode_is_marked_as_itself() {
        let mut next = rng(7);
        for _ in 0..2000 {
            let block = u64::from(next()) << 32 | u64::from(next());
            let mode = mode_of(block);
            for target in [Mode::T, Mode::H, Mode::Planar] {
                let cleared = match target {
                    Mode::T => [63u32, 62, 61, 58]
                        .iter()
                        .fold(block, |b, &k| b & !(1 << k)),
                    Mode::H => [63u32, 55, 54, 53, 50]
                        .iter()
                        .fold(block, |b, &k| b & !(1 << k)),
                    _ => [63u32, 55, 47, 46, 45, 42]
                        .iter()
                        .fold(block, |b, &k| b & !(1 << k)),
                } | 1 << 33;
                let free: &[u32] = match target {
                    Mode::T => &[63, 62, 61, 58],
                    Mode::H => &[63, 55, 54, 53, 50],
                    _ => &[63, 55, 47, 46, 45, 42],
                };
                let marked = free_bits(cleared, free, target)
                    .unwrap_or_else(|| panic!("{target:?} from {block:016x} ({mode:?})"));
                assert_eq!(mode_of(marked), target);
                // Only the free bits changed.
                let mask = free.iter().fold(0u64, |m, &k| m | 1 << k);
                assert_eq!(marked & !mask, cleared & !mask);
            }
        }
    }

    /// Each mode's encoder, tried alone, is read back as its own mode, and its own error sum
    /// is the decoder's: the bit layout of every mode matches the format crate's decoder.
    #[test]
    fn each_mode_round_trips_through_the_decoder() {
        let mut seen = std::collections::BTreeSet::new();
        for texels in blocks(400) {
            let px = column_major(&texels);
            let all = u32::MAX;
            let mut candidates = vec![];
            for flip in [false, true] {
                candidates.extend(individual(&px, flip, all).map(|c| (Mode::Individual, c)));
                candidates.extend(differential(&px, flip, all).map(|c| (Mode::Differential, c)));
            }
            candidates.extend(planar(&px, all).map(|c| (Mode::Planar, c)));
            if let Some((a, b)) = two_groups(&px) {
                candidates.extend(t_mode(&px, a, b, all).map(|c| (Mode::T, c)));
                candidates.extend(h_mode(&px, a, b, all).map(|c| (Mode::H, c)));
            }
            for (mode, (block, error)) in candidates {
                assert_eq!(mode_of(block), mode, "{block:016x}");
                assert_eq!(
                    block_error(&block.to_be_bytes(), &texels),
                    error,
                    "{mode:?}"
                );
                seen.insert(format!("{mode:?}"));
            }
        }
        assert_eq!(seen.len(), 5, "{seen:?}");
    }

    /// A mode told the error to beat (APIPE-52) gives the block its full search gives when
    /// that beats it, and `None` when it does not, so pruning never changes a block's bytes.
    #[test]
    fn a_bounded_mode_is_its_full_search_or_nothing() {
        type Search = fn(&[Rgb; 16], u32) -> Option<(u64, u32)>;
        let modes: [(&str, Search); 7] = [
            ("individual", |px, beat| individual(px, false, beat)),
            ("individual flipped", |px, beat| individual(px, true, beat)),
            ("differential", |px, beat| differential(px, false, beat)),
            ("differential flipped", |px, beat| {
                differential(px, true, beat)
            }),
            ("planar", planar),
            ("t", |px, beat| {
                two_groups(px).and_then(|(a, b)| t_mode(px, a, b, beat))
            }),
            ("h", |px, beat| {
                two_groups(px).and_then(|(a, b)| h_mode(px, a, b, beat))
            }),
        ];
        let mut pruned = 0;
        for texels in blocks(400) {
            let px = column_major(&texels);
            for (name, search) in modes {
                let Some(full) = search(&px, u32::MAX) else {
                    continue;
                };
                let e = full.1;
                for beat in [0, e / 2, e, e + 1, e + 1000] {
                    let want = (e < beat).then_some(full);
                    assert_eq!(
                        search(&px, beat),
                        want,
                        "{name}: beat {beat}, full error {e}"
                    );
                    pruned += usize::from(want.is_none());
                }
            }
        }
        assert!(pruned > 0);
    }

    /// The closed-form paint fit gives `t_paint`'s and `h_paint`'s fit exactly, clamped
    /// paints included (APIPE-52).
    #[test]
    fn offset_paints_fit_as_the_decoders_paints() {
        use euc_asset_format::etc::{h_paint, t_paint};
        let mut next = rng(0x7a11);
        for texels in blocks(200) {
            let px = column_major(&texels);
            for _ in 0..4 {
                let colours = [0, 1].map(|_| [0, 1, 2].map(|_| extend4((next() % 16) as i32)));
                let parts = colours.map(|c| offset_parts(&px, c));
                for &dist in &ETC_DISTANCES {
                    let fit = |paints| {
                        offset_paint_fit(&px, colours, [&parts[0], &parts[1]], paints, u32::MAX)
                    };
                    let t = [(0, 0), (1, dist), (1, 0), (1, -dist)];
                    let want = paint_fit(&px, t_paint(colours[0], colours[1], dist), u32::MAX);
                    assert_eq!(fit(t), want);
                    let h = [(0, dist), (0, -dist), (1, dist), (1, -dist)];
                    let want = paint_fit(&px, h_paint(colours[0], colours[1], dist), u32::MAX);
                    assert_eq!(fit(h), want);
                }
            }
        }
    }

    #[test]
    fn a_two_colour_block_and_a_gradient_are_close() {
        for (n, texels) in blocks(500).into_iter().enumerate() {
            let error = rgb_error(&etc2_rgb_encode_block(&texels), &texels);
            let per_texel = f64::from(error) / 48.0;
            match n % 5 {
                // Flat: within the 4-bit and 5-bit grids' half step and a modifier.
                0 => assert!(per_texel <= 25.0, "flat {n}: {per_texel}"),
                // A gradient is planar mode's.
                1 => assert!(per_texel <= 16.0, "gradient {n}: {per_texel}"),
                2 => assert!(per_texel <= 200.0, "two colours {n}: {per_texel}"),
                _ => {}
            }
        }
    }

    #[test]
    fn eac_keeps_flat_and_two_level_alpha() {
        for v in [0u8, 1, 128, 254, 255] {
            let values = [v; 16];
            assert_eq!(eac_decode_block(&eac_encode_block(&values)), values, "{v}");
        }
        let two: [u8; 16] = std::array::from_fn(|i| if i % 2 == 0 { 0 } else { 255 });
        let got = eac_decode_block(&eac_encode_block(&two));
        for (g, w) in got.iter().zip(two) {
            assert!(g.abs_diff(w) <= 3, "{got:?}");
        }
        let mut next = rng(3);
        for _ in 0..200 {
            let base = next() as u8;
            let values: [u8; 16] = std::array::from_fn(|_| base.saturating_add(next() as u8 % 32));
            let got = eac_decode_block(&eac_encode_block(&values));
            let error: u32 = got
                .iter()
                .zip(values)
                .map(|(g, w)| u32::from(g.abs_diff(w)).pow(2))
                .sum();
            assert!(error <= 16 * 9, "{values:?} -> {got:?}");
        }
    }

    #[test]
    fn eac11_keeps_flat_values_and_ramps() {
        for v in [0u16, 4, 1023, 2043, 2047] {
            let values = [v; 16];
            let got = eac11_decode_block(&eac11_encode_block(&values));
            for g in got {
                assert!(g.abs_diff(v) <= 1, "{v}: {got:?}");
            }
        }
        let ramp: [u16; 16] = std::array::from_fn(|i| 600 + 40 * i as u16);
        let got = eac11_decode_block(&eac11_encode_block(&ramp));
        for (g, w) in got.iter().zip(ramp) {
            assert!(g.abs_diff(w) <= 48, "{got:?}");
        }
    }

    /// The same blocks give the same bytes on any number of threads, and the bytes are
    /// pinned: a change here changes cooked textures in `web-client-etc2`.
    #[test]
    fn etc2_encode_is_deterministic() {
        let blocks = blocks(250);
        let one: Vec<u8> = blocks.iter().flat_map(etc2_rgb_encode_block).collect();
        let threads: Vec<u8> = std::thread::scope(|scope| {
            let handles: Vec<_> = blocks
                .chunks(25)
                .map(|chunk| {
                    scope.spawn(move || {
                        chunk
                            .iter()
                            .flat_map(etc2_rgb_encode_block)
                            .collect::<Vec<u8>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().expect("encode thread"))
                .collect()
        });
        assert_eq!(one, threads);
        assert_eq!(fnv(&one), ETC2_GOLDEN, "{BYTES_CHANGED} ({:#x})", fnv(&one));
    }

    #[test]
    fn eac_encode_is_deterministic() {
        let blocks = blocks(250);
        let alpha: Vec<u8> = blocks
            .iter()
            .flat_map(|b| eac_encode_block(&b.map(|t| t[3])))
            .collect();
        let r11: Vec<u8> = blocks
            .iter()
            .flat_map(|b| {
                eac11_encode_block(&b.map(|t| u16::from(t[0]) * 8 + u16::from(t[1] >> 5)))
            })
            .collect();
        assert_eq!(
            (fnv(&alpha), fnv(&r11)),
            EAC_GOLDEN,
            "{BYTES_CHANGED} ({:#x}, {:#x})",
            fnv(&alpha),
            fnv(&r11)
        );
    }

    /// `TEXTURE_PROCESSOR_VERSION` does not move for an ETC2-only change (APIPE-50 C5), so a
    /// change to these bytes must add an input to the source key under `Compression::Etc2`
    /// only, as `bc7-quality` is added under `Block`, or `web-client-etc2` serves stale cache.
    const BYTES_CHANGED: &str = "ETC2/EAC encoder bytes changed: add an Etc2-only source key \
                                 input (see BYTES_CHANGED) so web-client-etc2 recooks";

    const ETC2_GOLDEN: u64 = 0x70a5_4fd0_2140_4359;
    const EAC_GOLDEN: (u64, u64) = (0x20fc_6a57_0104_0213, 0xc4f4_46ab_bdc7_a9b5);
}
